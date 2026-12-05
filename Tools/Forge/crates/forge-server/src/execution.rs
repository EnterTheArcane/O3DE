// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bazel_remote_apis::google::{longrunning as lro, protobuf, rpc};
use prost::Message;
use tokio::sync::{Notify, watch};
use tokio::time::Instant;
use tonic::{Code, Request, Response, Status};
use uuid::Uuid;

use crate::Responses;
use crate::cache::{Cache, sha256_only};
use crate::reapi::{self, action_cache_server::ActionCache, execution_stage::Value as Stage};
use crate::store::{BATCH_BYTES, Blob, BlobPins, LeaseOutputs};
use crate::wire::{self, workers_server::Workers};

const LEASE_LIFETIME: Duration = Duration::from_secs(15);
const QUEUE_LIFETIME: Duration = Duration::from_secs(300);
const MAX_TIMEOUT: Duration = Duration::from_secs(3600);
const COMPLETED_LIFETIME: Duration = Duration::from_secs(300);
const MAX_ATTEMPTS: usize = 3;

type Rpc<T> = Result<T, Status>;

#[derive(Clone)]
pub(crate) struct Execution {
    cache: Cache,
    queue: Arc<Mutex<Queue>>,
    available: Arc<Notify>,
}

#[derive(Default)]
struct Queue {
    jobs: HashMap<String, Job>,
    ready: VecDeque<String>,
}

struct Job {
    digest: Blob,
    platform: BTreeMap<String, String>,
    timeout: Duration,
    do_not_cache: bool,
    queued_at: Instant,
    attempts: usize,
    inputs: Option<BlobPins>,
    state: State,
    updates: watch::Sender<lro::Operation>,
}

enum State {
    Queued,
    Leased {
        token: String,
        expiry: Instant,
        deadline: Instant,
        outputs: LeaseOutputs,
    },
    Publishing,
    Completed(Instant),
}

impl Job {
    fn advance(&mut self, stage: Stage) {
        let mut operation = self.updates.borrow().clone();
        operation.metadata = Some(metadata(&self.digest, stage));
        self.updates.send_replace(operation);
    }

    fn finish(&mut self, response: reapi::ExecuteResponse) {
        let name = self.updates.borrow().name.clone();
        self.state = State::Completed(Instant::now() + COMPLETED_LIFETIME);
        self.inputs.take();
        self.updates.send_replace(operation(
            name,
            &self.digest,
            Stage::Completed,
            Some(response),
        ));
    }

    fn check_lease(&mut self, token: &str, now: Instant) -> Rpc<&mut Instant> {
        match &mut self.state {
            State::Leased {
                token: current,
                expiry,
                deadline,
                ..
            } if current == token && now < *expiry && now < *deadline => Ok(expiry),
            _ => Err(Status::not_found("work lease is no longer active")),
        }
    }
}

impl Execution {
    pub(crate) fn new(cache: Cache) -> Self {
        Self {
            cache,
            queue: Arc::default(),
            available: Arc::default(),
        }
    }

    pub(crate) async fn maintain(self) {
        let mut interval = tokio::time::interval(Duration::from_secs(1));
        loop {
            interval.tick().await;
            self.reap(Instant::now());
        }
    }

    #[cfg(test)]
    pub(crate) fn expire_leases_for_test(&self) {
        self.reap(Instant::now() + LEASE_LIFETIME);
    }

    fn reap(&self, now: Instant) {
        let mut queue = self.queue.lock().unwrap();
        let mut requeue = Vec::new();
        queue.jobs.retain(|name, job| {
            match &job.state {
                State::Completed(expiry) => return now < *expiry,
                State::Queued if now >= job.queued_at + QUEUE_LIFETIME => {
                    job.finish(failure(Status::unavailable(
                        "no compatible worker accepted the action",
                    )));
                }
                State::Leased { deadline, .. } if now >= *deadline => {
                    job.finish(failure(Status::deadline_exceeded("action timed out")));
                }
                State::Leased { expiry, .. } if now >= *expiry => {
                    if job.attempts == MAX_ATTEMPTS {
                        job.finish(failure(Status::unavailable(
                            "workers repeatedly lost the action lease",
                        )));
                    } else {
                        job.state = State::Queued;
                        job.queued_at = now;
                        job.advance(Stage::Queued);
                        requeue.push(name.clone());
                    }
                }
                _ => {}
            }
            true
        });
        if !requeue.is_empty() {
            queue.ready.extend(requeue);
            self.available.notify_waiters();
        }
    }

    fn claim(&self, platform: &BTreeMap<String, String>, now: Instant) -> Option<wire::Work> {
        let mut queue = self.queue.lock().unwrap();
        let Queue { jobs, ready } = &mut *queue;
        ready.retain(|id| {
            jobs.get(id)
                .is_some_and(|job| matches!(job.state, State::Queued))
        });
        let index = ready.iter().position(|id| {
            jobs[id]
                .platform
                .iter()
                .all(|(key, value)| platform.get(key) == Some(value))
        })?;
        let operation = ready.remove(index).unwrap();
        let job = jobs.get_mut(&operation).unwrap();
        let token = Uuid::new_v4().to_string();
        job.attempts += 1;
        job.state = State::Leased {
            outputs: self.cache.store.lease_outputs(&token),
            token: token.clone(),
            expiry: now + LEASE_LIFETIME,
            deadline: now + job.timeout,
        };
        job.advance(Stage::Executing);
        Some(wire::Work {
            lease: Some(wire::LeaseToken { operation, token }),
            instance_name: self.cache.name.to_string(),
            action_digest: job.digest.clone().into_digest().encode_to_vec(),
            timeout_millis: job.timeout.as_millis() as u64,
        })
    }

    fn updates(&self, name: &str) -> Rpc<watch::Receiver<lro::Operation>> {
        self.queue
            .lock()
            .unwrap()
            .jobs
            .get(name)
            .map(|job| job.updates.subscribe())
            .ok_or_else(|| Status::not_found("operation is absent"))
    }

    fn insert(
        &self,
        digest: Blob,
        platform: BTreeMap<String, String>,
        timeout: Duration,
        do_not_cache: bool,
        cached: Option<reapi::ExecuteResponse>,
        inputs: Option<BlobPins>,
    ) -> Rpc<Responses<lro::Operation>> {
        let mut queue = self.queue.lock().unwrap();
        if queue.jobs.len() >= 10_000 {
            return Err(Status::resource_exhausted("execution queue is full"));
        }
        let name = format!("operations/{}", Uuid::new_v4());
        let now = Instant::now();
        let (stage, state) = if cached.is_some() {
            (Stage::Completed, State::Completed(now + COMPLETED_LIFETIME))
        } else {
            queue.ready.push_back(name.clone());
            (Stage::Queued, State::Queued)
        };
        let (updates, receiver) = watch::channel(operation(name.clone(), &digest, stage, cached));
        queue.jobs.insert(
            name,
            Job {
                digest,
                platform,
                timeout,
                do_not_cache,
                queued_at: now,
                attempts: 0,
                inputs,
                state,
                updates,
            },
        );
        if stage == Stage::Queued {
            self.available.notify_waiters();
        }
        Ok(watch_operations(receiver))
    }

    async fn metadata_blob<T: Message + Default>(&self, blob: &Blob) -> Rpc<T> {
        let bytes = self
            .cache
            .store
            .read(blob, BATCH_BYTES)
            .await
            .map_err(|status| {
                if status.code() == Code::NotFound {
                    missing_blob(blob)
                } else {
                    status
                }
            })?;
        T::decode(bytes.as_slice())
            .map_err(|_| Status::invalid_argument("invalid action metadata in CAS"))
    }

    async fn pin_inputs(&self, action: &Blob, command: &Blob, root: Blob) -> Rpc<Option<BlobPins>> {
        let Some(mut pins) = self.cache.store.pins() else {
            return Ok(None);
        };
        pin(&mut pins, action)?;
        pin(&mut pins, command)?;
        let mut pending = vec![root];
        let mut visited = HashSet::new();
        let mut remaining = 100_000usize;
        while let Some(blob) = pending.pop() {
            if !visited.insert(blob.clone()) {
                continue;
            }
            pin(&mut pins, &blob)?;
            let directory: reapi::Directory = self.metadata_blob(&blob).await?;
            let nodes =
                directory.files.len() + directory.directories.len() + directory.symlinks.len();
            remaining = remaining
                .checked_sub(nodes)
                .ok_or_else(|| Status::resource_exhausted("input tree has too many entries"))?;
            for file in directory.files {
                pin(&mut pins, &Blob::required(file.digest)?)?;
            }
            for directory in directory.directories {
                pending.push(Blob::required(directory.digest)?);
            }
        }
        Ok(Some(pins))
    }
}

fn pin(pins: &mut BlobPins, blob: &Blob) -> Rpc<()> {
    pins.add(blob).map_err(|status| {
        if status.code() == Code::NotFound {
            missing_blob(blob)
        } else {
            status
        }
    })
}

pub(crate) fn missing_blob(blob: &Blob) -> Status {
    let violations = vec![Violation {
        r#type: "MISSING".into(),
        subject: format!("blobs/{}/{}", blob.hash(), blob.size()),
        description: "required input is absent from the CAS".into(),
    }];
    let message = "required input is absent from the CAS";
    let details = rpc::Status {
        code: Code::FailedPrecondition as i32,
        message: message.into(),
        details: vec![any(
            "google.rpc.PreconditionFailure",
            PreconditionFailure { violations },
        )],
    };
    Status::with_details(
        Code::FailedPrecondition,
        message,
        details.encode_to_vec().into(),
    )
}

// google/rpc/error_details.proto is absent from the REAPI binding crate.
#[derive(Message)]
struct PreconditionFailure {
    #[prost(message, repeated, tag = "1")]
    violations: Vec<Violation>,
}

#[derive(Message)]
struct Violation {
    #[prost(string, tag = "1")]
    r#type: String,
    #[prost(string, tag = "2")]
    subject: String,
    #[prost(string, tag = "3")]
    description: String,
}

fn any(name: &str, message: impl Message) -> protobuf::Any {
    protobuf::Any {
        type_url: format!("type.googleapis.com/{name}"),
        value: message.encode_to_vec(),
    }
}

fn metadata(digest: &Blob, stage: Stage) -> protobuf::Any {
    any(
        "build.bazel.remote.execution.v2.ExecuteOperationMetadata",
        reapi::ExecuteOperationMetadata {
            stage: stage as i32,
            action_digest: Some(digest.clone().into_digest()),
            digest_function: reapi::digest_function::Value::Sha256 as i32,
            ..Default::default()
        },
    )
}

fn operation(
    name: String,
    digest: &Blob,
    stage: Stage,
    response: Option<reapi::ExecuteResponse>,
) -> lro::Operation {
    lro::Operation {
        name,
        metadata: Some(metadata(digest, stage)),
        done: response.is_some(),
        result: response.map(|value| {
            lro::operation::Result::Response(any(
                "build.bazel.remote.execution.v2.ExecuteResponse",
                value,
            ))
        }),
    }
}

pub(crate) fn failure(status: Status) -> reapi::ExecuteResponse {
    let details = if status.details().is_empty() {
        vec![]
    } else {
        rpc::Status::decode(status.details())
            .map(|status| status.details)
            .unwrap_or_default()
    };
    reapi::ExecuteResponse {
        status: Some(rpc::Status {
            code: status.code() as i32,
            message: status.message().into(),
            details,
        }),
        ..Default::default()
    }
}

fn watch_operations(mut receiver: watch::Receiver<lro::Operation>) -> Responses<lro::Operation> {
    Box::pin(async_stream::try_stream! {
        loop {
            let operation = receiver.borrow_and_update().clone();
            let done = operation.done;
            yield operation;
            if done || receiver.changed().await.is_err() { break; }
        }
    })
}

pub(crate) fn properties(platform: Option<reapi::Platform>) -> Rpc<BTreeMap<String, String>> {
    let mut values = BTreeMap::new();
    for property in platform.unwrap_or_default().properties {
        if property.name.is_empty() || values.insert(property.name, property.value).is_some() {
            return Err(Status::invalid_argument(
                "invalid or duplicate platform property",
            ));
        }
    }
    Ok(values)
}

fn timeout(value: Option<protobuf::Duration>) -> Rpc<Duration> {
    let Some(value) = value else {
        return Ok(Duration::from_secs(600));
    };
    let duration = duration(value)?;
    if duration.is_zero() || duration > MAX_TIMEOUT {
        return Err(Status::invalid_argument(
            "action timeout must be positive and at most one hour",
        ));
    }
    Ok(duration)
}

fn duration(value: protobuf::Duration) -> Rpc<Duration> {
    if value.seconds < 0 || !(0..1_000_000_000).contains(&value.nanos) {
        return Err(Status::invalid_argument("invalid duration"));
    }
    Ok(Duration::new(value.seconds as u64, value.nanos as u32))
}

#[tonic::async_trait]
impl reapi::execution_server::Execution for Execution {
    type ExecuteStream = Responses<lro::Operation>;
    type WaitExecutionStream = Responses<lro::Operation>;

    #[allow(deprecated)]
    async fn execute(
        &self,
        request: Request<reapi::ExecuteRequest>,
    ) -> Rpc<Response<Self::ExecuteStream>> {
        let request = request.into_inner();
        self.cache.instance(&request.instance_name)?;
        sha256_only(request.digest_function)?;
        let digest = Blob::required(request.action_digest)?;
        let action: reapi::Action = self.metadata_blob(&digest).await?;
        let deadline = timeout(action.timeout)?;
        if !request.skip_cache_lookup && !action.do_not_cache {
            let cached = self
                .cache
                .get_action_result(Request::new(reapi::GetActionResultRequest {
                    instance_name: request.instance_name,
                    action_digest: Some(digest.clone().into_digest()),
                    digest_function: request.digest_function,
                    inline_stdout: request.inline_stdout,
                    inline_stderr: request.inline_stderr,
                    inline_output_files: request.inline_output_files,
                }))
                .await;
            match cached {
                Ok(hit) => {
                    return Ok(Response::new(self.insert(
                        digest,
                        BTreeMap::new(),
                        deadline,
                        false,
                        Some(reapi::ExecuteResponse {
                            cached_result: true,
                            result: Some(hit.into_inner()),
                            ..Default::default()
                        }),
                        None,
                    )?));
                }
                Err(status) if status.code() == Code::NotFound => {}
                Err(status) => return Err(status),
            }
        }
        let command_digest = Blob::required(action.command_digest)?;
        let command: reapi::Command = self.metadata_blob(&command_digest).await?;
        let input = Blob::required(action.input_root_digest)?;
        if !self.cache.store.contains(&input).await? {
            return Err(missing_blob(&input));
        }
        let pins = self.pin_inputs(&digest, &command_digest, input).await?;
        let platform = properties(action.platform.or(command.platform))?;
        Ok(Response::new(self.insert(
            digest,
            platform,
            deadline,
            action.do_not_cache,
            None,
            pins,
        )?))
    }

    async fn wait_execution(
        &self,
        request: Request<reapi::WaitExecutionRequest>,
    ) -> Rpc<Response<Self::WaitExecutionStream>> {
        Ok(Response::new(watch_operations(
            self.updates(&request.into_inner().name)?,
        )))
    }
}

#[tonic::async_trait]
impl lro::operations_server::Operations for Execution {
    async fn get_operation(
        &self,
        request: Request<lro::GetOperationRequest>,
    ) -> Rpc<Response<lro::Operation>> {
        Ok(Response::new(
            self.updates(&request.into_inner().name)?.borrow().clone(),
        ))
    }

    async fn cancel_operation(
        &self,
        request: Request<lro::CancelOperationRequest>,
    ) -> Rpc<Response<protobuf::Empty>> {
        let mut queue = self.queue.lock().unwrap();
        let job = queue
            .jobs
            .get_mut(&request.into_inner().name)
            .ok_or_else(|| Status::not_found("operation is absent"))?;
        if matches!(job.state, State::Queued | State::Leased { .. }) {
            job.finish(failure(Status::cancelled("action cancelled")));
        }
        Ok(Response::new(protobuf::Empty {}))
    }

    async fn delete_operation(
        &self,
        request: Request<lro::DeleteOperationRequest>,
    ) -> Rpc<Response<protobuf::Empty>> {
        let name = request.into_inner().name;
        let mut queue = self.queue.lock().unwrap();
        match queue.jobs.get(&name).map(|job| &job.state) {
            Some(State::Completed(_)) => {
                queue.jobs.remove(&name);
                Ok(Response::new(protobuf::Empty {}))
            }
            Some(_) => Err(Status::failed_precondition("operation is still active")),
            None => Err(Status::not_found("operation is absent")),
        }
    }

    async fn list_operations(
        &self,
        _: Request<lro::ListOperationsRequest>,
    ) -> Rpc<Response<lro::ListOperationsResponse>> {
        Err(Status::unimplemented("listing operations is unavailable"))
    }

    async fn wait_operation(
        &self,
        request: Request<lro::WaitOperationRequest>,
    ) -> Rpc<Response<lro::Operation>> {
        let request = request.into_inner();
        let mut receiver = self.updates(&request.name)?;
        if let Some(timeout) = request.timeout {
            let _ = tokio::time::timeout(
                duration(timeout)?,
                receiver.wait_for(|operation| operation.done),
            )
            .await;
        } else {
            let _ = receiver.wait_for(|operation| operation.done).await;
        }
        Ok(Response::new(receiver.borrow().clone()))
    }
}

#[tonic::async_trait]
impl Workers for Execution {
    async fn lease(&self, request: Request<wire::LeaseRequest>) -> Rpc<Response<wire::Work>> {
        let platform = request.into_inner().platform;
        let until = Instant::now() + Duration::from_secs(10);
        loop {
            let notified = self.available.notified();
            if let Some(work) = self.claim(&platform, Instant::now()) {
                return Ok(Response::new(work));
            }
            if tokio::time::timeout_at(until, notified).await.is_err() {
                return Ok(Response::new(wire::Work::default()));
            }
        }
    }

    async fn renew(
        &self,
        request: Request<wire::LeaseToken>,
    ) -> Rpc<Response<wire::Acknowledgement>> {
        let lease = request.into_inner();
        let mut queue = self.queue.lock().unwrap();
        let job = queue
            .jobs
            .get_mut(&lease.operation)
            .ok_or_else(|| Status::not_found("operation is absent"))?;
        let now = Instant::now();
        *job.check_lease(&lease.token, now)? = now + LEASE_LIFETIME;
        Ok(Response::new(wire::Acknowledgement {}))
    }

    async fn release(
        &self,
        request: Request<wire::LeaseToken>,
    ) -> Rpc<Response<wire::Acknowledgement>> {
        let lease = request.into_inner();
        let mut queue = self.queue.lock().unwrap();
        let job = queue
            .jobs
            .get_mut(&lease.operation)
            .ok_or_else(|| Status::not_found("operation is absent"))?;
        let now = Instant::now();
        job.check_lease(&lease.token, now)?;
        if job.attempts == MAX_ATTEMPTS {
            job.finish(failure(Status::unavailable(
                "workers repeatedly released the action lease",
            )));
        } else {
            job.state = State::Queued;
            job.queued_at = now;
            job.advance(Stage::Queued);
            queue.ready.push_back(lease.operation);
            self.available.notify_waiters();
        }
        Ok(Response::new(wire::Acknowledgement {}))
    }

    async fn complete(
        &self,
        request: Request<wire::Completion>,
    ) -> Rpc<Response<wire::Acknowledgement>> {
        let request = request.into_inner();
        let lease = request
            .lease
            .ok_or_else(|| Status::invalid_argument("missing work lease"))?;
        let mut response = reapi::ExecuteResponse::decode(request.execute_response.as_slice())
            .map_err(|_| Status::invalid_argument("invalid execution response"))?;
        response.cached_result = false;
        let (digest, do_not_cache, outputs) = {
            let mut queue = self.queue.lock().unwrap();
            let job = queue
                .jobs
                .get_mut(&lease.operation)
                .ok_or_else(|| Status::not_found("operation is absent"))?;
            job.check_lease(&lease.token, Instant::now())?;
            let State::Leased { outputs, .. } =
                std::mem::replace(&mut job.state, State::Publishing)
            else {
                unreachable!("a checked work lease is leased");
            };
            job.inputs.take();
            (job.digest.clone(), job.do_not_cache, outputs)
        };
        let execution = self.clone();
        let publish = tokio::spawn(async move {
            let _outputs = outputs;
            if response
                .status
                .as_ref()
                .is_none_or(|status| status.code == 0)
            {
                response = match response.result.take() {
                    Some(result) => {
                        let result = if result.exit_code == 0 && !do_not_cache {
                            execution.cache.save_result(&digest, result, false).await
                        } else {
                            execution
                                .cache
                                .verify_result(&result)
                                .await
                                .map(|()| result)
                        };
                        match result {
                            Ok(result) => reapi::ExecuteResponse {
                                result: Some(result),
                                ..response
                            },
                            Err(status) => failure(status),
                        }
                    }
                    None => failure(Status::internal("worker returned no action result")),
                };
            }
            execution
                .queue
                .lock()
                .unwrap()
                .jobs
                .get_mut(&lease.operation)
                .unwrap()
                .finish(response);
        });
        publish
            .await
            .map_err(|_| Status::internal("action result publisher failed"))?;
        Ok(Response::new(wire::Acknowledgement {}))
    }
}
