// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::HashSet;
use std::path::Path;
use std::time::Duration;

use bazel_remote_apis::google::bytestream::{
    QueryWriteStatusRequest, ReadRequest, WriteRequest, byte_stream_client::ByteStreamClient,
};
use bazel_remote_apis::google::longrunning::{
    GetOperationRequest, Operation, operation, operations_client::OperationsClient,
    operations_server::OperationsServer,
};
use forge_reapi::{Client, InputTree};
use prost::Message;
use reapi::action_cache_client::ActionCacheClient;
use reapi::capabilities_client::CapabilitiesClient;
use reapi::content_addressable_storage_client::ContentAddressableStorageClient;
use reapi::execution_client::ExecutionClient;
use tokio::sync::{oneshot, watch};
use tokio::task::JoinHandle;
use tokio_stream::StreamExt;
use tonic::{
    Code,
    transport::{Channel, Endpoint},
};

use crate::reapi::{self, *};
use crate::store::{BATCH_BYTES, Blob};
use crate::{
    Cache, Coordinator, Execution, Result, TcpListenerStream, client_services, worker_services,
};

const INSTANCE: &str = "test/windows";
const BLOCK: usize = crate::disk_limit::ACCOUNTING_BLOCK as usize;

pub(crate) struct CoordinatorFixture {
    address: std::net::SocketAddr,
    pub(crate) channel: Channel,
    shutdown: oneshot::Sender<()>,
    task: JoinHandle<std::result::Result<(), tonic::transport::Error>>,
    pub(crate) cache: Cache,
}

impl CoordinatorFixture {
    pub(crate) async fn start(directory: &Path, name: &str) -> Result<Self> {
        let cache = Cache::open(directory, name.to_owned(), 32 * 1024 * 1024, None)?;
        let server = client_services(cache.clone(), None, None)?;
        Self::serve(cache, server).await
    }

    async fn serve(cache: Cache, server: tonic::transport::server::Router) -> Result<Self> {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let address = listener.local_addr()?;
        let (shutdown, stopped) = oneshot::channel();
        let task = tokio::spawn(server.serve_with_incoming_shutdown(
            TcpListenerStream::new(listener),
            async {
                let _ = stopped.await;
            },
        ));
        let channel = Endpoint::from_shared(format!("http://{address}"))?
            .connect()
            .await?;
        Ok(Self {
            address,
            channel,
            shutdown,
            task,
            cache,
        })
    }

    pub(crate) async fn stop(self) -> Result<()> {
        drop(self.channel);
        self.shutdown.send(()).expect("coordinator already exited");
        self.task.await??;
        Ok(())
    }
}

#[tokio::test]
async fn bounded_cache_evicts_cold_entries_and_resumable_uploads() -> Result<()> {
    let scratch = tempfile::tempdir()?;
    let cache = Cache::open(
        scratch.path(),
        INSTANCE.into(),
        2 * 1024 * 1024,
        Some(3 * BLOCK as u64),
    )?;
    let service =
        CoordinatorFixture::serve(cache.clone(), client_services(cache.clone(), None, None)?)
            .await?;
    let client = Client::new(service.channel.clone(), INSTANCE.into());
    let hot = Blob::of(&vec![1; BLOCK]);
    let cold = Blob::of(&vec![2; BLOCK]);
    client
        .put_batch(vec![
            (hot.clone(), vec![1; BLOCK]),
            (cold.clone(), vec![2; BLOCK]),
        ])
        .await?;

    let pending = Blob::of(&vec![3; 2 * BLOCK]);
    let resource = format!(
        "{INSTANCE}/uploads/interrupted/blobs/{}/{}",
        pending.hash(),
        pending.size()
    );
    let request = WriteRequest {
        resource_name: resource.clone(),
        write_offset: 0,
        finish_write: false,
        data: vec![3; BLOCK],
    };
    let mut bytes = ByteStreamClient::new(service.channel.clone());
    assert!(client.missing(std::slice::from_ref(&hot)).await?.is_empty());
    assert_eq!(
        bytes
            .write(tokio_stream::iter([request]))
            .await
            .unwrap_err()
            .code(),
        Code::InvalidArgument
    );
    assert_eq!(
        bytes
            .query_write_status(QueryWriteStatusRequest {
                resource_name: resource.clone()
            })
            .await?
            .into_inner()
            .committed_size,
        BLOCK as i64
    );
    assert_eq!(
        client
            .missing(&[cold.clone(), hot.clone(), pending.clone()])
            .await?,
        HashSet::from([cold, pending])
    );

    let replacement = vec![4; 2 * BLOCK];
    client.blobs().put_bytes(replacement).await?;
    assert_eq!(
        bytes
            .query_write_status(QueryWriteStatusRequest {
                resource_name: resource
            })
            .await
            .unwrap_err()
            .code(),
        Code::NotFound
    );
    assert!(client.missing(std::slice::from_ref(&hot)).await?.is_empty());
    let capabilities = client.capabilities().await?.cache_capabilities.unwrap();
    assert_eq!(capabilities.max_cas_blob_size_bytes, (3 * BLOCK) as i64);
    drop((client, bytes));
    service.stop().await
}

#[tokio::test]
async fn bounded_execution_holds_nested_inputs_and_worker_outputs_through_completion() -> Result<()>
{
    use crate::wire::{Completion, LeaseRequest, workers_client::WorkersClient};

    let scratch = tempfile::tempdir()?;
    let cache = Cache::open(
        scratch.path(),
        INSTANCE.into(),
        2 * 1024 * 1024,
        Some(11 * BLOCK as u64),
    )?;
    let execution = Execution::new(cache.clone());
    let client_service = CoordinatorFixture::serve(
        cache.clone(),
        client_services(cache.clone(), None, Some(execution.clone()))?,
    )
    .await?;
    let workers = CoordinatorFixture::serve(
        cache.clone(),
        worker_services(cache.clone(), None, execution)?,
    )
    .await?;
    let source = Blob::required(Some(seed(&cache, vec![1; 3 * BLOCK]).await?))?;
    let nested = seed(
        &cache,
        Directory {
            files: vec![FileNode {
                name: "source.cpp".into(),
                digest: Some(source.digest().clone()),
                ..Default::default()
            }],
            ..Default::default()
        }
        .encode_to_vec(),
    )
    .await?;
    let request = seed_action(
        &cache,
        Command::default(),
        Directory {
            directories: vec![DirectoryNode {
                name: "src".into(),
                digest: Some(nested),
            }],
            ..Default::default()
        },
    )
    .await?;
    let action = Blob::required(request.action_digest.clone())?;
    let mut submit = ExecutionClient::new(client_service.channel.clone());
    let operations = submit.execute(request).await?.into_inner();
    let mut worker = WorkersClient::new(workers.channel.clone());
    let lease = worker
        .lease(LeaseRequest {
            platform: [("OSFamily".into(), std::env::consts::OS.into())].into(),
        })
        .await?
        .into_inner()
        .lease
        .unwrap();
    let worker = Client::new(workers.channel.clone(), INSTANCE.into());
    let mut uploads = worker.blobs().with_worker_lease(&lease.token)?;
    let output = Blob::required(Some(uploads.put_bytes(vec![2; 2 * BLOCK]).await?))?;
    let client = Client::new(client_service.channel.clone(), INSTANCE.into());
    let noise = Blob::required(Some(client.blobs().put_bytes(vec![3; 2 * BLOCK]).await?))?;
    // Only the unrelated two-block upload can be evicted while this job holds its inputs and outputs.
    let pressure = client
        .blobs()
        .put_bytes(vec![4; 4 * BLOCK])
        .await
        .unwrap_err();
    assert_eq!(pressure.code(), Code::ResourceExhausted);
    assert!(
        client
            .missing(&[source, output.clone(), noise])
            .await?
            .is_empty()
    );

    let result = ActionResult {
        output_files: vec![OutputFile {
            path: "object.o".into(),
            digest: Some(output.digest().clone()),
            ..Default::default()
        }],
        ..Default::default()
    };
    let mut control = WorkersClient::new(workers.channel.clone());
    control
        .complete(Completion {
            lease: Some(lease),
            execute_response: ExecuteResponse {
                result: Some(result.clone()),
                ..Default::default()
            }
            .encode_to_vec(),
        })
        .await?;
    assert_eq!(finish(operations).await?.result, Some(result.clone()));
    assert_eq!(client.cached(&action).await?, Some(result));
    assert_eq!(
        uploads.put_bytes(vec![5; BLOCK]).await.unwrap_err().code(),
        Code::NotFound
    );
    client.blobs().put_bytes(vec![6; 11 * BLOCK]).await?;
    assert!(client.cached(&action).await?.is_none());
    assert_eq!(
        client.missing(std::slice::from_ref(&output)).await?,
        HashSet::from([output])
    );
    drop((submit, client, control, worker, uploads));
    workers.stop().await?;
    client_service.stop().await
}

#[derive(Clone)]
struct InterruptExecutionStream(Execution);

#[tonic::async_trait]
impl reapi::execution_server::Execution for InterruptExecutionStream {
    type ExecuteStream = crate::Responses<Operation>;
    type WaitExecutionStream = crate::Responses<Operation>;

    async fn execute(
        &self,
        request: tonic::Request<ExecuteRequest>,
    ) -> std::result::Result<tonic::Response<Self::ExecuteStream>, tonic::Status> {
        let response = self.0.execute(request).await?;
        Ok(tonic::Response::new(Box::pin(
            response.into_inner().take(1),
        )))
    }

    async fn wait_execution(
        &self,
        request: tonic::Request<WaitExecutionRequest>,
    ) -> std::result::Result<tonic::Response<Self::WaitExecutionStream>, tonic::Status> {
        self.0.wait_execution(request).await
    }
}

#[tokio::test]
async fn reapi_client_reconnects_and_reuses_a_portable_action() -> Result<()> {
    let scratch = tempfile::tempdir()?;
    let cache = Cache::open(scratch.path(), INSTANCE.into(), 32 * 1024 * 1024, None)?;
    let execution = Execution::new(cache.clone());
    let router = client_services(cache.clone(), None, None)?
        .add_service(reapi::execution_server::ExecutionServer::new(
            InterruptExecutionStream(execution.clone()),
        ))
        .add_service(OperationsServer::new(execution.clone()));
    let service = CoordinatorFixture::serve(cache.clone(), router).await?;
    let workers =
        CoordinatorFixture::serve(cache.clone(), worker_services(cache, None, execution)?).await?;
    let endpoint = format!("http://{}", service.address);
    let client = Client::connect(endpoint.clone(), INSTANCE.into(), None).await?;
    let first = tempfile::tempdir()?;
    let second = tempfile::tempdir()?;
    let bytes = vec![b'R'; 3 * 1024 * 1024];
    let assemble = |directory: std::path::PathBuf| {
        let bytes = &bytes;
        async move {
            let file = directory.join("input.txt");
            tokio::fs::write(&file, bytes).await?;
            let digest = Blob::read(tokio::fs::File::open(file).await?).await?;
            let mut inputs = InputTree::default();
            inputs.file("project/input.txt", digest.clone(), false)?;
            let merkle = inputs.finish();
            #[cfg(windows)]
            let arguments = vec!["test-tool", "/d", "/c", "copy /b input.txt result.txt"];
            #[cfg(unix)]
            let arguments = vec!["test-tool", "-c", "/bin/cat input.txt > result.txt"];
            let command = Command {
                arguments: arguments.into_iter().map(str::to_owned).collect(),
                working_directory: "project".into(),
                output_paths: vec!["result.txt".into()],
                ..Default::default()
            }
            .encode_to_vec();
            let command_digest = Blob::of(&command);
            let action = Action {
                command_digest: Some(command_digest.clone().into_digest()),
                input_root_digest: Some(merkle.root.into_digest()),
                ..Default::default()
            }
            .encode_to_vec();
            let action_digest = Blob::of(&action);
            let mut metadata = merkle.directories;
            metadata.extend([(command_digest, command), (action_digest.clone(), action)]);
            Ok::<_, Box<dyn std::error::Error + Send + Sync>>((action_digest, digest, metadata))
        }
    };
    let (action, input, metadata) = assemble(first.path().into()).await?;
    let ids = metadata
        .iter()
        .map(|(blob, _)| blob.clone())
        .chain([input.clone()])
        .collect::<Vec<_>>();
    let absent = client.missing(&ids).await?;
    assert_eq!(absent.len(), ids.len());
    client.put_batch(metadata).await?;
    client
        .blobs()
        .upload(
            &input,
            tokio::fs::File::open(first.path().join("input.txt")).await?,
        )
        .await?;
    assert!(client.missing(&ids).await?.is_empty());
    assert!(client.cached(&action).await?.is_none());

    #[cfg(windows)]
    let tool = std::env::var_os("COMSPEC")
        .ok_or("COMSPEC is absent")?
        .into();
    #[cfg(unix)]
    let tool = "/bin/sh".into();
    let (named, first_update) = oneshot::channel();
    let execution = tokio::spawn({
        let client = client.clone();
        let action = action.clone();
        async move {
            let mut named = Some(named);
            let mut updates = 0;
            let response = client
                .execute(
                    &action,
                    false,
                    |operation| {
                        updates += 1;
                        if let Some(named) = named.take() {
                            let _ = named.send(operation.done);
                        }
                    },
                    std::future::pending(),
                )
                .await?;
            Ok::<_, tonic::Status>((response, updates))
        }
    });
    assert!(!tokio::time::timeout(Duration::from_secs(10), first_update).await??);
    let (stop_worker, stopping) = watch::channel(false);
    let worker = tokio::spawn(crate::worker::test_slot(
        workers.channel.clone(),
        scratch.path().to_owned(),
        tool,
        stopping,
    ));
    let (execution, updates) = tokio::time::timeout(Duration::from_secs(20), execution).await???;
    assert_eq!(
        execution.status.as_ref().map_or(0, |status| status.code),
        0,
        "{execution:?}"
    );
    assert!(!execution.cached_result);
    assert!(
        updates >= 2,
        "execution should outlast the interrupted stream"
    );
    let result = execution.result.unwrap();
    assert_eq!(result.exit_code, 0, "{result:?}");
    let output = Blob::required(result.output_files[0].digest.clone())?;
    assert_eq!(output, input);
    stop_worker.send_replace(true);
    worker.await??;
    workers.stop().await?;

    let independent = Client::connect(endpoint, INSTANCE.into(), None).await?;
    let (same_action, _, _) = assemble(second.path().into()).await?;
    assert_eq!(same_action, action);
    assert_eq!(independent.cached(&same_action).await?, Some(result));
    let downloaded = second.path().join("result.txt");
    independent.blobs().new_file(&output, &downloaded).await?;
    assert_eq!(tokio::fs::read(downloaded).await?, bytes);
    let corrupt = Blob::of(b"good");
    service.cache.store.put(&corrupt, b"good".to_vec()).await?;
    tokio::fs::write(service.cache.store.blob_path(&corrupt), b"evil").await?;
    let failed_download = second.path().join("corrupt.txt");
    let error = independent
        .blobs()
        .new_file(&corrupt, &failed_download)
        .await
        .unwrap_err();
    assert_eq!(error.code(), Code::DataLoss);
    assert!(!failed_download.exists());

    let (cancel, cancelled) = oneshot::channel();
    let mut cancel = Some(cancel);
    let mut name = String::new();
    let error = independent
        .execute(
            &same_action,
            true,
            |operation| {
                if let Some(cancel) = cancel.take() {
                    name.clone_from(&operation.name);
                    let _ = cancel.send(());
                }
            },
            async {
                let _ = cancelled.await;
            },
        )
        .await
        .unwrap_err();
    assert_eq!(error.code(), Code::Cancelled);
    let completed = OperationsClient::new(service.channel.clone())
        .get_operation(GetOperationRequest { name })
        .await?
        .into_inner();
    assert!(completed.done);
    let Some(operation::Result::Response(response)) = completed.result else {
        return Err("cancelled operation did not carry ExecuteResponse".into());
    };
    let status = ExecuteResponse::decode(response.value.as_slice())?
        .status
        .unwrap();
    assert_eq!(status.code, Code::Cancelled as i32);
    drop((client, independent));
    service.stop().await?;
    Ok(())
}

async fn seed(cache: &Cache, data: Vec<u8>) -> Result<Digest> {
    let blob = Blob::of(&data);
    if !cache.store.contains(&blob).await? {
        cache.store.put(&blob, data).await?;
    }
    Ok(blob.into_digest())
}

async fn seed_action(cache: &Cache, command: Command, input: Directory) -> Result<ExecuteRequest> {
    let input_root_digest = Some(seed(cache, input.encode_to_vec()).await?);
    let command_digest = Some(seed(cache, command.encode_to_vec()).await?);
    let action_digest = Some(
        seed(
            cache,
            Action {
                command_digest,
                input_root_digest,
                platform: Some(Platform {
                    properties: vec![platform::Property {
                        name: "OSFamily".into(),
                        value: std::env::consts::OS.into(),
                    }],
                }),
                ..Default::default()
            }
            .encode_to_vec(),
        )
        .await?,
    );
    Ok(ExecuteRequest {
        instance_name: INSTANCE.into(),
        action_digest,
        ..Default::default()
    })
}

async fn finish(mut operations: tonic::Streaming<Operation>) -> Result<ExecuteResponse> {
    loop {
        let next = tokio::time::timeout(Duration::from_secs(20), operations.message())
            .await??
            .ok_or("execution stream ended before completion")?;
        if next.done {
            let Some(operation::Result::Response(result)) = next.result else {
                return Err("completed operation did not carry ExecuteResponse".into());
            };
            return Ok(ExecuteResponse::decode(result.value.as_slice())?);
        }
    }
}

#[tokio::test]
async fn worker_executes_from_cas_and_publishes_outputs_for_another_client() -> Result<()> {
    let scratch = tempfile::tempdir()?;
    let cache = Cache::open(scratch.path(), INSTANCE.into(), 32 * 1024 * 1024, None)?;
    let execution = Execution::new(cache.clone());
    let client = CoordinatorFixture::serve(
        cache.clone(),
        client_services(cache.clone(), None, Some(execution.clone()))?,
    )
    .await?;
    let workers = CoordinatorFixture::serve(
        cache.clone(),
        worker_services(cache.clone(), None, execution)?,
    )
    .await?;
    #[cfg(windows)]
    let (program, args) = (
        std::env::var_os("COMSPEC")
            .ok_or("COMSPEC is absent")?
            .into(),
        vec![
            "/d",
            "/c",
            r"type input.txt > out\result.txt && mkdir tree && type input.txt > tree\copy.txt && echo worker",
        ],
    );
    #[cfg(unix)]
    let (program, args) = (
        "/bin/sh".into(),
        vec![
            "-c",
            r#"test -z "$HOME" && /bin/cat input.txt > out/result.txt && /bin/mkdir tree && /bin/cat input.txt > tree/copy.txt && printf worker"#,
        ],
    );
    let contents = b"input fetched from the coordinator\n".to_vec();
    let input = Directory {
        files: vec![FileNode {
            name: "input.txt".into(),
            digest: Some(seed(&cache, contents.clone()).await?),
            ..Default::default()
        }],
        ..Default::default()
    };
    let request = seed_action(
        &cache,
        Command {
            arguments: std::iter::once("test-tool")
                .chain(args)
                .map(str::to_owned)
                .collect(),
            output_paths: vec!["out/result.txt".into(), "tree".into()],
            ..Default::default()
        },
        input,
    )
    .await?;

    let (stop, stopping) = watch::channel(false);
    let slot = tokio::spawn(crate::worker::test_slot(
        workers.channel.clone(),
        scratch.path().to_owned(),
        program,
        stopping,
    ));
    let mut submit = ExecutionClient::new(client.channel.clone());
    let response = finish(submit.execute(request.clone()).await?.into_inner()).await?;
    assert!(!response.cached_result);
    assert_eq!(
        response.status.as_ref().map_or(0, |status| status.code),
        0,
        "{response:?}"
    );
    let result = response.result.unwrap();
    if result.exit_code != 0 {
        let stderr = Blob::required(result.stderr_digest)?;
        let stderr = cache.store.read(&stderr, BATCH_BYTES).await?;
        return Err(format!(
            "worker exited with {}: {}",
            result.exit_code,
            String::from_utf8_lossy(&stderr)
        )
        .into());
    }
    assert_eq!(result.output_files.len(), 1);
    assert_eq!(result.output_files[0].path, "out/result.txt");
    let output = Blob::required(result.output_files[0].digest.clone())?;
    assert_eq!(cache.store.read(&output, BATCH_BYTES).await?, contents);
    let tree = Blob::required(result.output_directories[0].tree_digest.clone())?;
    let tree = Tree::decode(cache.store.read(&tree, BATCH_BYTES).await?.as_slice())?;
    assert_eq!(
        tree.root.unwrap().files[0].digest.as_ref(),
        result.output_files[0].digest.as_ref()
    );
    let stdout = Blob::required(result.stdout_digest.clone())?;
    assert!(
        cache
            .store
            .read(&stdout, BATCH_BYTES)
            .await?
            .starts_with(b"worker")
    );
    stop.send_replace(true);
    slot.await??;
    workers.stop().await?;

    let mut independent = ExecutionClient::new(client.channel.clone());
    let cached = finish(independent.execute(request).await?.into_inner()).await?;
    assert!(cached.cached_result);
    assert_eq!(cached.result, Some(result));
    drop((submit, independent));
    client.stop().await?;
    Ok(())
}

#[cfg(windows)]
#[tokio::test]
#[ignore = "requires Visual Studio X64 and ARM64 compilers"]
async fn windows_worker_compiles_x64_and_a64_objects() -> Result<()> {
    let compilers = std::path::PathBuf::from(
        std::env::var_os("FORGE_TEST_MSVC_BIN")
            .ok_or("set FORGE_TEST_MSVC_BIN to the bin/Hostx64 directory")?,
    );
    let scratch = tempfile::tempdir()?;
    let cache = Cache::open(scratch.path(), INSTANCE.into(), 32 * 1024 * 1024, None)?;
    let execution = Execution::new(cache.clone());
    let client = CoordinatorFixture::serve(
        cache.clone(),
        client_services(cache.clone(), None, Some(execution.clone()))?,
    )
    .await?;
    let workers = CoordinatorFixture::serve(
        cache.clone(),
        worker_services(cache.clone(), None, execution)?,
    )
    .await?;
    let mut submit = ExecutionClient::new(client.channel.clone());
    let source = seed(&cache, b"int worker_probe(void) { return 43; }\n".to_vec()).await?;
    for (architecture, machine) in [("x64", 0x8664u16), ("arm64", 0xaa64u16)] {
        let output = format!("obj/{architecture}.obj");
        let request = seed_action(
            &cache,
            Command {
                arguments: vec![
                    "test-tool".into(),
                    "/nologo".into(),
                    "/c".into(),
                    "/Tcprobe.c".into(),
                    format!("/Fo{output}"),
                ],
                output_paths: vec![output],
                ..Default::default()
            },
            Directory {
                files: vec![FileNode {
                    name: "probe.c".into(),
                    digest: Some(source.clone()),
                    ..Default::default()
                }],
                ..Default::default()
            },
        )
        .await?;
        let (stop, stopping) = watch::channel(false);
        let slot = tokio::spawn(crate::worker::test_slot(
            workers.channel.clone(),
            scratch.path().to_owned(),
            compilers.join(architecture).join("cl.exe"),
            stopping,
        ));
        let response = finish(submit.execute(request).await?.into_inner()).await?;
        stop.send_replace(true);
        slot.await??;
        assert_eq!(
            response.status.as_ref().map_or(0, |status| status.code),
            0,
            "{response:?}"
        );
        let result = response.result.unwrap();
        if result.exit_code != 0 {
            for log in [result.stdout_digest, result.stderr_digest]
                .into_iter()
                .flatten()
            {
                let log = cache
                    .store
                    .read(&Blob::required(Some(log))?, BATCH_BYTES)
                    .await?;
                println!("{}", String::from_utf8_lossy(&log));
            }
            return Err(format!("MSVC {architecture} exited with {}", result.exit_code).into());
        }
        let object = Blob::required(result.output_files[0].digest.clone())?;
        let object = cache.store.read(&object, BATCH_BYTES).await?;
        assert_eq!(object.get(..2), Some(machine.to_le_bytes().as_slice()));
    }
    drop(submit);
    workers.stop().await?;
    client.stop().await?;
    Ok(())
}

#[tokio::test]
async fn expired_lease_is_retried_and_cannot_publish() -> Result<()> {
    use crate::wire::{Acknowledgement, Completion, LeaseRequest, workers_client::WorkersClient};
    use bazel_remote_apis::google::longrunning::CancelOperationRequest;

    let scratch = tempfile::tempdir()?;
    let cache = Cache::open(scratch.path(), INSTANCE.into(), 32 * 1024 * 1024, None)?;
    let execution = Execution::new(cache.clone());
    let client = CoordinatorFixture::serve(
        cache.clone(),
        client_services(cache.clone(), None, Some(execution.clone()))?,
    )
    .await?;
    let workers = CoordinatorFixture::serve(
        cache.clone(),
        worker_services(cache.clone(), None, execution.clone())?,
    )
    .await?;
    let mut submit = ExecutionClient::new(client.channel.clone());
    let mut operation_api = OperationsClient::new(client.channel.clone());
    let request = seed_action(&cache, Command::default(), Directory::default()).await?;
    let mut operations = submit.execute(request).await?.into_inner();
    let name = operations.message().await?.unwrap().name;
    drop(operations);

    let mut worker = WorkersClient::new(workers.channel.clone());
    let wrong_platform = LeaseRequest {
        platform: [("OSFamily".into(), "incompatible".into())].into(),
    };
    assert!(
        tokio::time::timeout(Duration::from_millis(100), worker.lease(wrong_platform))
            .await
            .is_err()
    );
    let platform = LeaseRequest {
        platform: [("OSFamily".into(), std::env::consts::OS.into())].into(),
    };
    let stale = worker
        .lease(platform.clone())
        .await?
        .into_inner()
        .lease
        .unwrap();
    execution.expire_leases_for_test();
    let current = worker.lease(platform).await?.into_inner().lease.unwrap();
    assert_eq!(stale.operation, current.operation);
    assert_ne!(stale.token, current.token);
    let result = Completion {
        lease: Some(stale),
        execute_response: ExecuteResponse {
            result: Some(ActionResult::default()),
            ..Default::default()
        }
        .encode_to_vec(),
    };
    let error = worker.complete(result).await.unwrap_err();
    assert_eq!(error.code(), Code::NotFound);
    operation_api
        .cancel_operation(CancelOperationRequest { name: name.clone() })
        .await?;
    let renewed: std::result::Result<tonic::Response<Acknowledgement>, _> =
        worker.renew(current).await;
    assert_eq!(renewed.unwrap_err().code(), Code::NotFound);
    let cancelled = finish(
        submit
            .wait_execution(WaitExecutionRequest { name })
            .await?
            .into_inner(),
    )
    .await?;
    assert_eq!(cancelled.status.unwrap().code, Code::Cancelled as i32);
    drop((worker, submit, operation_api));
    workers.stop().await?;
    client.stop().await?;
    Ok(())
}

#[tokio::test]
async fn batches_verify_integrity_and_do_not_cross_instances() -> Result<()> {
    let root = tempfile::tempdir()?;
    let windows = CoordinatorFixture::start(root.path(), INSTANCE).await?;
    let linux = CoordinatorFixture::start(root.path(), "test/linux").await?;
    let mut client = ContentAddressableStorageClient::new(windows.channel.clone());
    let mut capabilities = CapabilitiesClient::new(windows.channel.clone());
    let response = capabilities
        .get_capabilities(GetCapabilitiesRequest {
            instance_name: INSTANCE.into(),
        })
        .await?
        .into_inner();
    assert!(response.execution_capabilities.is_none());
    assert_eq!(
        response
            .cache_capabilities
            .unwrap()
            .max_batch_total_size_bytes,
        BATCH_BYTES as i64
    );
    let data = b"object from an isolated checkout".to_vec();
    let digest = Blob::of(&data).into_digest();
    let response = client
        .batch_update_blobs(BatchUpdateBlobsRequest {
            instance_name: INSTANCE.into(),
            requests: vec![batch_update_blobs_request::Request {
                digest: Some(digest.clone()),
                data: b"bad bytes".to_vec(),
                ..Default::default()
            }],
            ..Default::default()
        })
        .await?
        .into_inner();
    assert_eq!(
        response.responses[0].status.as_ref().unwrap().code,
        Code::InvalidArgument as i32
    );
    let request = FindMissingBlobsRequest {
        instance_name: INSTANCE.into(),
        blob_digests: vec![digest.clone()],
        ..Default::default()
    };
    assert_eq!(
        client
            .find_missing_blobs(request.clone())
            .await?
            .into_inner()
            .missing_blob_digests,
        [digest.clone()]
    );
    let response = client
        .batch_update_blobs(BatchUpdateBlobsRequest {
            instance_name: INSTANCE.into(),
            requests: vec![batch_update_blobs_request::Request {
                digest: Some(digest.clone()),
                data: data.clone(),
                ..Default::default()
            }],
            ..Default::default()
        })
        .await?
        .into_inner();
    assert_eq!(
        response.responses[0].status.as_ref().unwrap().code,
        Code::Ok as i32
    );
    assert!(
        client
            .find_missing_blobs(request.clone())
            .await?
            .into_inner()
            .missing_blob_digests
            .is_empty()
    );
    let response = client
        .batch_read_blobs(BatchReadBlobsRequest {
            instance_name: INSTANCE.into(),
            digests: vec![digest.clone()],
            ..Default::default()
        })
        .await?
        .into_inner();
    assert_eq!(response.responses[0].data, data);
    let mut isolated = ContentAddressableStorageClient::new(linux.channel.clone());
    assert_eq!(
        isolated
            .find_missing_blobs(request.clone())
            .await
            .unwrap_err()
            .code(),
        Code::NotFound
    );
    let other_instance = FindMissingBlobsRequest {
        instance_name: "test/linux".into(),
        ..request
    };
    assert_eq!(
        isolated
            .find_missing_blobs(other_instance)
            .await?
            .into_inner()
            .missing_blob_digests,
        [digest]
    );
    drop((client, capabilities, isolated));
    windows.stop().await?;
    linux.stop().await
}

#[tokio::test]
async fn bytestream_resumes_after_coordinator_restart() -> Result<()> {
    let root = tempfile::tempdir()?;
    let coordinator = CoordinatorFixture::start(root.path(), INSTANCE).await?;
    let mut stream = ByteStreamClient::new(coordinator.channel.clone());
    let data: Vec<u8> = (0..3 * 1024 * 1024).map(|i| (i % 251) as u8).collect();
    let digest = Blob::of(&data).into_digest();
    let blob = format!("{INSTANCE}/blobs/{}/{}", digest.hash, digest.size_bytes);
    let upload = format!(
        "{INSTANCE}/uploads/Transfer-01/blobs/{}/{}",
        digest.hash, digest.size_bytes
    );
    let prefix = 256 * 1024;
    let incomplete = WriteRequest {
        resource_name: upload.clone(),
        data: data[..prefix].to_vec(),
        ..Default::default()
    };
    assert_eq!(
        stream
            .write(tokio_stream::iter([incomplete]))
            .await
            .unwrap_err()
            .code(),
        Code::InvalidArgument
    );
    drop(stream);
    coordinator.stop().await?;

    let coordinator = CoordinatorFixture::start(root.path(), INSTANCE).await?;
    let mut stream = ByteStreamClient::new(coordinator.channel.clone());
    let query = QueryWriteStatusRequest {
        resource_name: upload.clone(),
    };
    let status = stream.query_write_status(query.clone()).await?.into_inner();
    assert_eq!(status.committed_size, prefix as i64);
    assert!(!status.complete);
    let incorrect = WriteRequest {
        resource_name: upload.clone(),
        data: vec![1],
        ..Default::default()
    };
    assert_eq!(
        stream
            .write(tokio_stream::iter([incorrect]))
            .await
            .unwrap_err()
            .code(),
        Code::OutOfRange
    );
    let rest = WriteRequest {
        resource_name: upload,
        write_offset: prefix as i64,
        data: data[prefix..].to_vec(),
        finish_write: true,
    };
    assert_eq!(
        stream
            .write(tokio_stream::iter([rest]))
            .await?
            .into_inner()
            .committed_size,
        data.len() as i64
    );
    assert!(
        stream
            .query_write_status(query)
            .await?
            .into_inner()
            .complete
    );
    let offset = (prefix - 25) as i64;
    let limit = 600_000i64;
    let mut read = stream
        .read(ReadRequest {
            resource_name: blob,
            read_offset: offset,
            read_limit: limit,
        })
        .await?
        .into_inner();
    let mut received = Vec::new();
    let mut frames = 0;
    while let Some(chunk) = read.message().await? {
        frames += 1;
        received.extend(chunk.data);
    }
    assert!(frames > 1);
    assert_eq!(received, data[offset as usize..(offset + limit) as usize]);
    drop((read, stream));
    coordinator.stop().await
}

#[tokio::test]
async fn paginated_trees_and_action_results_share_one_store() -> Result<()> {
    let root = tempfile::tempdir()?;
    let server = CoordinatorFixture::start(root.path(), INSTANCE).await?;
    let mut client = ContentAddressableStorageClient::new(server.channel.clone());
    let mut actions = ActionCacheClient::new(server.channel.clone());
    let output = b"compiled".to_vec();
    let output_id = Blob::of(&output);
    server.cache.store.put(&output_id, output.clone()).await?;
    let child = Directory {
        files: vec![FileNode {
            name: "object.o".into(),
            digest: Some(output_id.clone().into_digest()),
            ..Default::default()
        }],
        ..Default::default()
    };
    let child_bytes = child.encode_to_vec();
    let child_id = Blob::of(&child_bytes);
    server.cache.store.put(&child_id, child_bytes).await?;
    let directory = Directory {
        directories: vec![DirectoryNode {
            name: "objects".into(),
            digest: Some(child_id.into_digest()),
        }],
        ..Default::default()
    };
    let directory_bytes = directory.encode_to_vec();
    let directory_id = Blob::of(&directory_bytes);
    server
        .cache
        .store
        .put(&directory_id, directory_bytes)
        .await?;
    let mut get = GetTreeRequest {
        instance_name: INSTANCE.into(),
        root_digest: Some(directory_id.clone().into_digest()),
        page_size: 1,
        ..Default::default()
    };
    let mut tree = client.get_tree(get.clone()).await?.into_inner();
    let page = tree.message().await?.unwrap();
    assert_eq!(page.directories, [directory.clone()]);
    assert!(!page.next_page_token.is_empty());
    get.page_token = page.next_page_token;
    drop(tree);
    let mut resumed = client.get_tree(get).await?.into_inner();
    assert_eq!(
        resumed.message().await?.unwrap().directories,
        [child.clone()]
    );
    assert!(resumed.message().await?.is_none());

    let key = Blob::of(b"hermetic action key").into_digest();
    let mut result = ActionResult {
        stdout_raw: b"compilation diagnostics".to_vec(),
        output_files: vec![OutputFile {
            path: "object.o".into(),
            digest: Some(output_id.clone().into_digest()),
            ..Default::default()
        }],
        output_directories: vec![OutputDirectory {
            path: "debug".into(),
            root_directory_digest: Some(directory_id.into_digest()),
            ..Default::default()
        }],
        ..Default::default()
    };
    let update = |action_result| UpdateActionResultRequest {
        instance_name: INSTANCE.into(),
        action_digest: Some(key.clone()),
        action_result: Some(action_result),
        ..Default::default()
    };
    actions.update_action_result(update(result.clone())).await?;
    let incomplete_tree = Tree {
        root: Some(directory.clone()),
        children: vec![],
    }
    .encode_to_vec();
    let incomplete_id = Blob::of(&incomplete_tree);
    server
        .cache
        .store
        .put(&incomplete_id, incomplete_tree)
        .await?;
    let mut tree_result = result.clone();
    tree_result.output_directories[0].root_directory_digest = None;
    tree_result.output_directories[0].tree_digest = Some(incomplete_id.into_digest());
    assert_eq!(
        actions
            .update_action_result(update(tree_result.clone()))
            .await
            .unwrap_err()
            .code(),
        Code::InvalidArgument
    );
    let complete_tree = Tree {
        root: Some(directory),
        children: vec![child],
    }
    .encode_to_vec();
    let complete_id = Blob::of(&complete_tree);
    server.cache.store.put(&complete_id, complete_tree).await?;
    tree_result.output_directories[0].tree_digest = Some(complete_id.into_digest());
    actions.update_action_result(update(tree_result)).await?;
    let fetch = GetActionResultRequest {
        instance_name: INSTANCE.into(),
        action_digest: Some(key.clone()),
        inline_stdout: true,
        inline_output_files: vec!["object.o".into()],
        ..Default::default()
    };
    let hit = actions.get_action_result(fetch.clone()).await?.into_inner();
    assert_eq!(hit.stdout_raw, result.stdout_raw);
    assert_eq!(hit.output_files[0].contents, output);
    result.output_files[0].path = "../outside".into();
    assert_eq!(
        actions
            .update_action_result(update(result))
            .await
            .unwrap_err()
            .code(),
        Code::InvalidArgument
    );
    tokio::fs::remove_file(server.cache.store.blob_path(&output_id)).await?;
    assert_eq!(
        actions.get_action_result(fetch).await.unwrap_err().code(),
        Code::NotFound
    );
    drop((resumed, actions, client));
    server.stop().await
}

#[tokio::test]
async fn non_loopback_listener_requires_client_authentication() -> Result<()> {
    let root = tempfile::tempdir()?;
    let options = Coordinator {
        listen: "0.0.0.0:0".parse()?,
        storage: root.path().into(),
        instance: "".into(),
        max_blob_bytes: 1,
        max_cache_bytes: None,
        tls_cert: None,
        tls_key: None,
        client_ca: None,
        worker_listen: None,
        worker_ca: None,
        pool_config: None,
    };
    assert!(options.run().await.is_err());
    assert!(std::fs::read_dir(root.path())?.next().is_none());
    Ok(())
}
