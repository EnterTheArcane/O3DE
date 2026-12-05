// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Output};

use forge_reapi::{Blob, Client, InputTree, MSVC_PATH_MAP_PROPERTY, is_msvc_tool, reapi};
use tonic::Code;

use super::{
    ExpiredArtifacts, RemoteArtifact, RemoteExecutor, ensure_running, interrupted, verified_file,
};
use crate::Result;
use crate::ninja::Action;
use crate::process::Cancellation;

pub(super) struct RemoteInput {
    pub(super) name: String,
    pub(super) path: PathBuf,
    pub(super) blob: Blob,
}

pub(super) struct RemoteJob<'a> {
    pub(super) program: &'a str,
    pub(super) signature: &'a Blob,
    pub(super) directory: &'a Path,
    pub(super) arguments: Vec<String>,
    pub(super) inputs: Vec<RemoteInput>,
    pub(super) directories: Vec<String>,
    pub(super) environment: Vec<reapi::command::EnvironmentVariable>,
    pub(super) output: &'a str,
    pub(super) salt: &'a [u8],
    pub(super) staging: Option<&'a Path>,
}

pub(super) struct RemoteResult {
    pub(super) process: Output,
    pub(super) deferred: Option<RemoteArtifact>,
    pub(super) cached: bool,
}

impl RemoteExecutor {
    pub(super) async fn execute(
        &self,
        job: RemoteJob<'_>,
        cancellation: &Cancellation,
    ) -> Result<RemoteResult> {
        let client = self.connect().await?;
        let mut tree = InputTree::default();
        for directory in &job.directories {
            tree.directory(directory)?;
        }
        for input in &job.inputs {
            tree.file(&input.name, input.blob.clone(), false)?;
        }
        let tree = tree.finish();
        let command = reapi::Command {
            arguments: std::iter::once(job.program.to_owned())
                .chain(job.arguments)
                .collect(),
            output_paths: vec![job.output.into()],
            environment_variables: job.environment,
            ..Default::default()
        };
        let (command_digest, command) = encode(&command);
        let tool_property = format!("ToolDigest.{}", job.program);
        let mut properties = vec![
            ("Arch", std::env::consts::ARCH),
            ("OSFamily", std::env::consts::OS),
            (&tool_property, job.signature.hash()),
            ("Toolchain", self.config().toolchain.as_str()),
        ];
        if is_msvc_tool(job.program) {
            properties.push((MSVC_PATH_MAP_PROPERTY, "1"));
        }
        properties.sort_unstable_by_key(|property| property.0);
        let (action, action_data) = encode(&reapi::Action {
            command_digest: Some(command_digest.digest().clone()),
            input_root_digest: Some(tree.root.into_digest()),
            platform: Some(reapi::Platform {
                properties: properties
                    .into_iter()
                    .map(|(name, value)| reapi::platform::Property {
                        name: name.into(),
                        value: value.into(),
                    })
                    .collect(),
            }),
            salt: job.salt.to_vec(),
            ..Default::default()
        });
        let mut result = client.cached(&action).await?;
        let mut cached = result.is_some();
        let mut bypass_cache = false;
        let mut retried_inputs = false;
        let mut metadata = tree.directories;
        metadata.extend([(command_digest, command), (action.clone(), action_data)]);
        let digests = metadata
            .iter()
            .map(|(blob, _)| blob.clone())
            .chain(job.inputs.iter().map(|entry| entry.blob.clone()))
            .collect::<Vec<_>>();
        loop {
            ensure_running(cancellation)?;
            let result = if let Some(result) = result.take() {
                result
            } else {
                let missing = client.missing(&digests).await?;
                client
                    .put_batch(
                        metadata
                            .iter()
                            .filter(|(blob, _)| missing.contains(blob))
                            .cloned()
                            .collect(),
                    )
                    .await?;
                let mut expired = Vec::new();
                let mut uploaded = std::collections::HashSet::new();
                for input in job
                    .inputs
                    .iter()
                    .filter(|entry| missing.contains(&entry.blob))
                {
                    if uploaded.insert(&input.blob) {
                        let file = if input.path.is_absolute() {
                            Some(tokio::fs::File::open(&input.path).await?)
                        } else {
                            verified_file(&job.directory.join(&input.path), &input.blob).await?
                        };
                        if let Some(file) = file {
                            let mut blobs = client.blobs();
                            tokio::select! {
                                _ = interrupted(cancellation) => return Err(std::io::Error::from(std::io::ErrorKind::Interrupted).into()),
                                transfer = blobs.upload(&input.blob, file) => transfer?,
                            }
                        } else {
                            expired.push(input.path.clone());
                        }
                    }
                }
                if !expired.is_empty() {
                    return Err(ExpiredArtifacts(expired).into());
                }
                let response = client
                    .execute(&action, bypass_cache, |_| {}, interrupted(cancellation))
                    .await;
                let response = match response {
                    Ok(response) => response,
                    Err(status)
                        if status.code() == Code::FailedPrecondition
                            && !retried_inputs
                            && check_expired(client, &job.inputs, &digests).await? =>
                    {
                        retried_inputs = true;
                        continue;
                    }
                    Err(status) => return Err(status.into()),
                };
                cached = response.cached_result;
                if let Some(status) = response.status.filter(|status| status.code != 0) {
                    if status.code == Code::FailedPrecondition as i32
                        && !retried_inputs
                        && check_expired(client, &job.inputs, &digests).await?
                    {
                        retried_inputs = true;
                        continue;
                    }
                    return Err(format!(
                        "remote {} failed ({}): {}",
                        job.program, status.code, status.message
                    )
                    .into());
                }
                response
                    .result
                    .ok_or("remote execution did not return an action result")?
            };
            let status = exit_status(result.exit_code)?;
            let mut deferred = None;
            if status.success() {
                let [file] = result.output_files.as_slice() else {
                    return Err("remote action did not return its declared output".into());
                };
                if file.path != job.output
                    || file.is_executable
                    || !result.output_directories.is_empty()
                    || !result.output_symlinks.is_empty()
                {
                    return Err("unexpected artifacts in remote action result".into());
                }
                let output = Blob::required(file.digest.clone())?;
                if let Some(staging) = job.staging {
                    let mut blobs = client.blobs();
                    let transferred = tokio::select! {
                        _ = interrupted(cancellation) => return Err(std::io::Error::from(std::io::ErrorKind::Interrupted).into()),
                        transfer = blobs.new_file(&output, staging) => transfer,
                    };
                    if transferred
                        .as_ref()
                        .is_err_and(|status| status.code() == Code::NotFound)
                        && !bypass_cache
                    {
                        cached = false;
                        bypass_cache = true;
                        continue;
                    }
                    transferred?;
                } else {
                    deferred = Some(output.into());
                }
            }
            let diagnostics = |raw: Vec<u8>, digest| async move {
                if raw.is_empty()
                    && let Some(digest) = digest
                {
                    return client
                        .blobs()
                        .bytes(&Blob::required(Some(digest))?, 16 * 1024 * 1024)
                        .await;
                }
                Ok(raw)
            };
            let stdout = diagnostics(result.stdout_raw, result.stdout_digest).await?;
            let stderr = diagnostics(result.stderr_raw, result.stderr_digest).await?;
            return Ok(RemoteResult {
                process: Output {
                    status,
                    stdout,
                    stderr,
                },
                deferred,
                cached,
            });
        }
    }
}

async fn check_expired(client: &Client, inputs: &[RemoteInput], digests: &[Blob]) -> Result<bool> {
    let expired = client.missing(digests).await?;
    let paths = inputs
        .iter()
        .filter(|entry| entry.path.is_relative() && expired.contains(&entry.blob))
        .map(|entry| entry.path.clone())
        .collect::<Vec<_>>();
    if !paths.is_empty() {
        return Err(ExpiredArtifacts(paths).into());
    }
    Ok(!expired.is_empty())
}

pub(super) fn progress(action: &Action, cached: bool, deferred: bool) {
    let label = if cached { "remote cache hit" } else { "remote" };
    let suffix = if deferred { " (deferred)" } else { "" };
    println!("  [{label}] {}{suffix}", action.description);
}

fn encode(message: &impl prost::Message) -> (Blob, Vec<u8>) {
    let data = message.encode_to_vec();
    (Blob::of(&data), data)
}

fn exit_status(code: i32) -> Result<ExitStatus> {
    let code = u8::try_from(code)?;
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        Ok(ExitStatus::from_raw(i32::from(code) << 8))
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::ExitStatusExt;
        Ok(ExitStatus::from_raw(u32::from(code)))
    }
}
