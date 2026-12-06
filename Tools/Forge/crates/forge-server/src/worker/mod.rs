// SPDX-License-Identifier: Apache-2.0 OR MIT

mod files;
#[cfg(windows)]
mod inputs;
#[cfg(windows)]
mod msvc;

use std::collections::BTreeMap;
use std::net::IpAddr;
use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use forge_process::{Cancellation, Environment};
use forge_reapi::Blobs;
#[cfg(windows)]
use forge_reapi::{MSVC_PATH_MAP_PROPERTY, is_msvc_tool};
use prost::Message;
use tokio::sync::watch;
use tokio::task::JoinSet;
use tonic::transport::{Certificate, Channel, ClientTlsConfig, Endpoint, Identity};
use tonic::{Code, Status};

use crate::execution::{failure, missing_blob};
use crate::reapi::{self, ExecuteResponse};
use crate::store::{BATCH_BYTES, Blob, storage_error};
use crate::wire::{self, workers_client::WorkersClient};
use crate::{Result, shutdown};

#[derive(clap::Args)]
pub(crate) struct Worker {
    #[arg(long)]
    coordinator: String,
    #[arg(long)]
    work_directory: PathBuf,
    #[arg(long, default_value = "1")]
    jobs: NonZeroUsize,
    #[arg(long, value_name = "NAME=VALUE")]
    platform: Vec<String>,
    #[arg(long, value_name = "NAME=PATH")]
    tool: Vec<String>,
    #[cfg(windows)]
    /// Observe successful MSVC file opens with the provisioned compiler observer DLL.
    #[arg(long, value_name = "DLL")]
    compiler_observer: Option<PathBuf>,
    #[cfg(windows)]
    /// Fetch CAS input bytes when the provisioned MSVC compiler opens them.
    #[arg(long, requires = "compiler_observer")]
    on_demand_inputs: bool,
    #[arg(long)]
    server_ca: Option<PathBuf>,
    #[arg(long)]
    tls_cert: Option<PathBuf>,
    #[arg(long)]
    tls_key: Option<PathBuf>,
}

struct Agent {
    channel: Channel,
    platform: BTreeMap<String, String>,
    tools: BTreeMap<String, PathBuf>,
    work_directory: PathBuf,
    #[cfg(windows)]
    compiler_observer: Option<PathBuf>,
    #[cfg(windows)]
    on_demand_inputs: bool,
}

impl Worker {
    pub(crate) async fn run(self) -> Result<()> {
        let mut endpoint = Endpoint::from_shared(self.coordinator.clone())?
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(30));
        let host = endpoint
            .uri()
            .host()
            .unwrap_or_default()
            .trim_matches(['[', ']']);
        let loopback =
            host == "localhost" || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback());
        match (endpoint.uri().scheme_str(), &self.server_ca, &self.tls_cert, &self.tls_key) {
            (Some("https"), Some(ca), Some(cert), Some(key)) => {
                endpoint = endpoint.tls_config(ClientTlsConfig::new()
                    .ca_certificate(Certificate::from_pem(tokio::fs::read(ca).await?))
                    .identity(Identity::from_pem(tokio::fs::read(cert).await?, tokio::fs::read(key).await?)))?;
            }
            (Some("http"), None, None, None) if loopback => {},
            _ => return Err("worker connections require HTTPS, --server-ca, --tls-cert and --tls-key outside loopback".into()),
        }
        let mut platform = pairs(self.platform)?;
        platform
            .entry("OSFamily".into())
            .or_insert_with(|| std::env::consts::OS.into());
        platform
            .entry("Arch".into())
            .or_insert_with(|| std::env::consts::ARCH.into());
        let mut tools = BTreeMap::new();
        for (name, path) in pairs(self.tool)? {
            let path = std::fs::canonicalize(path)?;
            if !path.is_file() {
                return Err(format!(
                    "worker tool {} must name an executable file",
                    path.display()
                )
                .into());
            }
            let digest = forge_reapi::tool_digest(&name, &path).await?;
            if platform
                .insert(format!("ToolDigest.{name}"), digest.hash().into())
                .is_some()
            {
                return Err(format!(
                    "ToolDigest.{name} is derived from the provisioned executable"
                )
                .into());
            }
            tools.insert(name, path);
        }
        #[cfg(windows)]
        if tools.keys().any(|name| is_msvc_tool(name)) {
            platform.insert(MSVC_PATH_MAP_PROPERTY.into(), "1".into());
        }
        #[cfg(windows)]
        let compiler_observer = self
            .compiler_observer
            .map(dunce::canonicalize)
            .transpose()?;
        std::fs::create_dir_all(&self.work_directory)?;
        Cancellation::reap_orphaned_children()?;
        let agent = Arc::new(Agent {
            channel: endpoint.connect_lazy(),
            platform,
            tools,
            work_directory: self.work_directory,
            #[cfg(windows)]
            compiler_observer,
            #[cfg(windows)]
            on_demand_inputs: self.on_demand_inputs,
        });
        let (stop, receiver) = watch::channel(false);
        let mut slots = JoinSet::new();
        for _ in 0..self.jobs.get() {
            let agent = agent.clone();
            let receiver = receiver.clone();
            slots.spawn(async move { agent.slot(receiver).await });
        }
        let result = tokio::select! {
            _ = shutdown() => Ok(()),
            result = slots.join_next() => result.expect("at least one worker slot")?,
        };
        stop.send_replace(true);
        while let Some(result) = slots.join_next().await {
            result??;
        }
        result
    }
}

fn pairs(values: Vec<String>) -> Result<BTreeMap<String, String>> {
    let mut parsed = BTreeMap::new();
    for value in values {
        let (name, value) = value
            .split_once('=')
            .filter(|(name, value)| !name.is_empty() && !value.is_empty())
            .ok_or("worker option requires NAME=VALUE")?;
        if parsed.insert(name.to_owned(), value.to_owned()).is_some() {
            return Err(format!("duplicate worker option {name}").into());
        }
    }
    Ok(parsed)
}

impl Agent {
    async fn slot(&self, mut stop: watch::Receiver<bool>) -> Result<()> {
        let mut client = WorkersClient::new(self.channel.clone());
        loop {
            let lease = tokio::select! {
                _ = stopping(&mut stop) => return Ok(()),
                lease = client.lease(wire::LeaseRequest { platform: self.platform.clone() }) => lease,
            };
            let work = match lease {
                Ok(work) => work.into_inner(),
                Err(error)
                    if matches!(
                        error.code(),
                        Code::Unavailable | Code::DeadlineExceeded | Code::Cancelled
                    ) =>
                {
                    tracing::warn!(%error, "worker lease request failed");
                    tokio::select! {
                        _ = stopping(&mut stop) => return Ok(()),
                        _ = tokio::time::sleep(Duration::from_secs(1)) => {},
                    }
                    continue;
                }
                Err(error) => return Err(error.into()),
            };
            let Some(lease) = work.lease else {
                continue;
            };
            tracing::info!(operation = %lease.operation, "worker accepted action");
            let cancellation = Arc::new(Cancellation::default());
            let run = self.execute(
                work.instance_name,
                work.action_digest,
                &lease.token,
                cancellation.clone(),
            );
            let deadline = tokio::time::sleep(Duration::from_millis(work.timeout_millis));
            let mut heartbeat = tokio::time::interval(Duration::from_secs(2));
            tokio::pin!(run, deadline);
            let result = loop {
                tokio::select! {
                    output = &mut run => break Some(output.unwrap_or_else(failure)),
                    _ = &mut deadline => {
                        cancellation.request();
                        break Some(failure(Status::deadline_exceeded("worker action timed out")));
                    }
                    _ = stopping(&mut stop) => {
                        cancellation.request();
                        let _ = client.release(lease.clone()).await;
                        return Ok(());
                    }
                    _ = heartbeat.tick() => {
                        let mut renew = tonic::Request::new(lease.clone());
                        renew.set_timeout(Duration::from_secs(3));
                        if let Err(error) = client.renew(renew).await {
                            cancellation.request();
                            tracing::info!(operation = %lease.operation, %error, "worker lost action lease");
                            break None;
                        }
                    }
                }
            };
            if let Some(result) = result {
                let completed = client
                    .complete(wire::Completion {
                        lease: Some(lease.clone()),
                        execute_response: result.encode_to_vec(),
                    })
                    .await;
                if let Err(error) = completed {
                    tracing::warn!(%error, "coordinator did not acknowledge action result");
                }
            }
        }
    }

    async fn execute(
        &self,
        instance: String,
        digest: Vec<u8>,
        token: &str,
        cancellation: Arc<Cancellation>,
    ) -> std::result::Result<ExecuteResponse, Status> {
        let blob = Blob::required(Some(
            reapi::Digest::decode(digest.as_slice())
                .map_err(|_| Status::invalid_argument("invalid leased action digest"))?,
        ))?;
        let mut blobs = Blobs::new(self.channel.clone(), instance).with_worker_lease(token)?;
        let action: reapi::Action = metadata(&mut blobs, &blob).await?;
        let command: reapi::Command =
            metadata(&mut blobs, &Blob::required(action.command_digest)?).await?;
        let (program, arguments) = command
            .arguments
            .split_first()
            .ok_or_else(|| Status::invalid_argument("action has no executable"))?;
        #[cfg(windows)]
        let mapped_msvc = is_msvc_tool(program) && self.tools.contains_key(program);
        #[cfg(windows)]
        let mut guarded = (mapped_msvc && self.on_demand_inputs).then(inputs::GuardedInputs::new);
        let work = Arc::new(tempfile::tempdir_in(&self.work_directory).map_err(storage_error)?);
        let root = work.path().join("Root");
        tokio::fs::create_dir(&root).await.map_err(storage_error)?;
        let root = tokio::fs::canonicalize(root).await.map_err(storage_error)?;
        files::materialize(
            &mut blobs,
            Blob::required(action.input_root_digest)?,
            &root,
            #[cfg(windows)]
            guarded.as_mut(),
        )
        .await?;
        let cwd = files::working_directory(&root, &command.working_directory).await?;
        let outputs = files::prepare_outputs(&cwd, &command).await?;
        #[cfg(windows)]
        if let Some(inputs) = &mut guarded {
            inputs
                .prepare_outputs(&cwd, &outputs, &mut blobs, &cancellation)
                .await?;
        }
        let program = match self.tools.get(program) {
            Some(path) => path.clone(),
            None => files::program(&root, &cwd, program).await?,
        };
        #[cfg(windows)]
        if program.extension().is_some_and(|extension| {
            extension.eq_ignore_ascii_case("cmd") || extension.eq_ignore_ascii_case("bat")
        }) {
            return Err(Status::invalid_argument(
                "pass a batch script to an explicitly provisioned command interpreter",
            ));
        }
        let mut invocation = Command::new(program);
        #[cfg(windows)]
        let process_directory = dunce::simplified(&cwd);
        #[cfg(not(windows))]
        let process_directory = &cwd;
        invocation.current_dir(process_directory).args(arguments);
        #[cfg(windows)]
        if mapped_msvc {
            msvc::map_paths(&mut invocation, &root)?;
        }
        let scratch = root.with_file_name("Scratch");
        tokio::fs::create_dir(&scratch)
            .await
            .map_err(storage_error)?;
        #[cfg(windows)]
        {
            invocation
                .env("TMP", dunce::simplified(&scratch))
                .env("TEMP", dunce::simplified(&scratch));
            if let Some(system_root) = std::env::var_os("SystemRoot") {
                invocation.env("SystemRoot", system_root);
            }
        }
        #[cfg(not(windows))]
        invocation.env("TMPDIR", &scratch);
        let mut names = std::collections::HashSet::new();
        for variable in command.environment_variables {
            let key = if cfg!(windows) {
                variable.name.to_ascii_uppercase()
            } else {
                variable.name.clone()
            };
            if variable.name.is_empty()
                || variable.name.contains(['=', '\0'])
                || variable.value.contains('\0')
                || !names.insert(key)
            {
                return Err(Status::invalid_argument(
                    "invalid or duplicate command environment variable",
                ));
            }
            invocation.env(variable.name, variable.value);
        }
        let action_work = work.clone();
        #[cfg(windows)]
        let observation = self
            .compiler_observer
            .as_ref()
            .filter(|_| mapped_msvc)
            .map(|observer| (observer.clone(), root.clone()));
        #[cfg(windows)]
        let guarded = guarded
            .filter(|inputs| inputs.len() > 0)
            .map(|inputs| (inputs, blobs.clone()));
        let output = tokio::task::spawn_blocking(move || {
            let process_error =
                |error| Status::failed_precondition(format!("could not run action: {error}"));
            #[cfg(windows)]
            if let Some((observer, root)) = observation {
                let observed = if let Some((mut inputs, mut input_blobs)) = guarded {
                    let runtime = tokio::runtime::Handle::current();
                    let mut fault = None;
                    let result = cancellation.output_materializing_msvc(
                        invocation,
                        action_work.path(),
                        Environment::Explicit,
                        &observer,
                        |path| match runtime.block_on(inputs.materialize(
                            path,
                            &mut input_blobs,
                            &cancellation,
                        )) {
                            Ok(found) => Ok(found),
                            Err(status) => {
                                fault = Some(status);
                                Err(std::io::Error::other("compiler input fetch failed"))
                            }
                        },
                    );
                    if let Some(status) = fault {
                        return Err(status);
                    }
                    tracing::info!(
                        declared_files = inputs.len(),
                        fetched_files = inputs.fetched_files,
                        fetched_bytes = inputs.fetched_bytes,
                        "served on-demand compiler inputs"
                    );
                    result
                } else {
                    cancellation.output_observing_msvc(
                        invocation,
                        action_work.path(),
                        Environment::Explicit,
                        &observer,
                    )
                };
                let (output, paths) = observed.map_err(process_error)?;
                tracing::info!(
                    opened_files = paths.len(),
                    action_files = paths.iter().filter(|path| path.starts_with(&root)).count(),
                    "observed MSVC file opens"
                );
                return Ok(output);
            }
            cancellation
                .output(invocation, action_work.path(), Environment::Explicit)
                .map_err(process_error)
        })
        .await
        .map_err(|_| Status::internal("worker process runner failed"))??;
        #[cfg(windows)]
        let output = if mapped_msvc {
            let mut output = output;
            msvc::verify_reads(&mut output.stdout, &root, &cwd)?;
            msvc::verify_reads(&mut output.stderr, &root, &cwd)?;
            output
        } else {
            output
        };
        let mut result = reapi::ActionResult {
            exit_code: output.status.code().unwrap_or(1),
            ..Default::default()
        };
        if !output.stdout.is_empty() {
            result.stdout_digest = Some(blobs.put_bytes(output.stdout).await?);
        }
        if !output.stderr.is_empty() {
            result.stderr_digest = Some(blobs.put_bytes(output.stderr).await?);
        }
        files::capture_outputs(&mut blobs, &root, &cwd, outputs, &mut result).await?;
        Ok(ExecuteResponse {
            result: Some(result),
            ..Default::default()
        })
    }
}

async fn stopping(stop: &mut watch::Receiver<bool>) {
    let _ = stop.wait_for(|stop| *stop).await;
}

async fn metadata<T: Message + Default>(
    blobs: &mut Blobs,
    blob: &Blob,
) -> std::result::Result<T, Status> {
    let bytes = blobs.bytes(blob, BATCH_BYTES).await.map_err(|status| {
        if status.code() == Code::NotFound {
            missing_blob(blob)
        } else {
            status
        }
    })?;
    T::decode(bytes.as_slice()).map_err(|_| Status::invalid_argument("invalid action metadata"))
}

#[cfg(test)]
pub(crate) async fn test_slot(
    channel: Channel,
    work_directory: PathBuf,
    executable: PathBuf,
    stop: watch::Receiver<bool>,
) -> Result<()> {
    Agent {
        channel,
        work_directory,
        platform: BTreeMap::from([("OSFamily".into(), std::env::consts::OS.into())]),
        tools: BTreeMap::from([("test-tool".into(), executable)]),
        #[cfg(windows)]
        compiler_observer: None,
        #[cfg(windows)]
        on_demand_inputs: false,
    }
    .slot(stop)
    .await
}
