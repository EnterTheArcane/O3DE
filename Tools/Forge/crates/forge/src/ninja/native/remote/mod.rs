// SPDX-License-Identifier: Apache-2.0 OR MIT

mod gcc;

use std::collections::HashMap;
use std::io::{BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Output};
use std::time::Duration;

use forge_reapi::{Blob, Client, IdentityFiles, InputTree, reapi};
use tokio::runtime::Runtime;
use tokio::sync::OnceCell;

use super::{ActionContext, discovered_path};
use crate::Result;
use crate::ninja::{Action, Operation, depfile};
use crate::process::{Cancellation, Environment};
use crate::toolchain::{Compiler, Family, Toolchain};

pub struct RemoteConfig {
    pub endpoint: String,
    pub instance: String,
    pub toolchain: String,
    pub workspace: PathBuf,
    pub identity: Option<IdentityFiles>,
}

pub(super) struct RemoteExecutor {
    config: RemoteConfig,
    runtime: Runtime,
    client: OnceCell<Client>,
    compilers: HashMap<PathBuf, Blob>,
}

impl RemoteExecutor {
    pub(super) fn new(mut config: RemoteConfig, tools: &Toolchain) -> Result<Self> {
        if !cfg!(target_os = "linux") || tools.family != Family::Unix || tools.android.is_some() {
            return Err(
                "remote compilation currently requires a native Linux GCC toolchain".into(),
            );
        }
        config.workspace = config.workspace.canonicalize()?;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?;
        let mut compilers = HashMap::new();
        for program in [&tools.c, &tools.cpp] {
            if !compilers.contains_key(program)
                && matches!(tools.compiler_for(program), Compiler::Gcc)
            {
                let signature = runtime
                    .block_on(async { Blob::read(tokio::fs::File::open(program).await?).await })?;
                compilers.insert(program.clone(), signature);
            }
        }
        if compilers.is_empty() {
            return Err("remote compilation currently requires GCC for C or C++".into());
        }
        Ok(Self {
            config,
            runtime,
            client: OnceCell::new(),
            compilers,
        })
    }

    pub(super) fn toolchain(&self) -> &str {
        &self.config.toolchain
    }

    #[tracing::instrument(name = "native.remote_compile", skip_all, fields(target = %action.owner))]
    pub(super) fn compile(
        &self,
        context: ActionContext<'_>,
        action: &Action,
    ) -> Result<Option<(Output, Vec<PathBuf>)>> {
        let Some(signature) = self.compilers.get(&action.program) else {
            return Ok(None);
        };
        let Some(compiler) = gcc::Arguments::from_action(action) else {
            return Ok(None);
        };
        let output = context.directory.join(&action.outputs[0]);
        let scratch = tempfile::tempdir_in(output.parent().expect("validated output path"))?;
        let preprocessed = scratch.path().join("Source.i");
        let dependencies = scratch.path().join("Dependencies.d");
        let Some(paths) = gcc::Paths::new(&self.config.workspace, context.directory) else {
            return Ok(None);
        };
        let mut invocation = context.tools.command(&action.program);
        invocation
            .current_dir(context.directory)
            .args(compiler.preprocess)
            .args(["-E", "-fworking-directory", "-MD", "-MF"])
            .arg(&dependencies)
            .arg("-MT")
            .arg(&action.outputs[0])
            .arg("-o")
            .arg(&preprocessed);
        paths.add_macro_maps(&mut invocation);
        let mut process =
            context
                .cancellation
                .output(invocation, scratch.path(), Environment::Inherit)?;
        if !process.status.success() {
            return Ok(Some((process, Vec::new())));
        }

        let mut inputs = depfile::inputs(&std::fs::read(&dependencies)?)?
            .into_iter()
            .map(discovered_path)
            .collect::<Result<Vec<_>>>()?;
        inputs.sort_unstable();
        inputs.dedup();
        for input in &inputs {
            if !paths.input_allowed(input)? {
                tracing::debug!(path = %input.display(), "compile input cannot be sent to this worker");
                return Ok(None);
            }
        }
        let source = scratch.path().join("Normalized.i");
        let mut normalized = BufWriter::new(std::fs::File::create(&source)?);
        if !paths.normalize(
            BufReader::new(std::fs::File::open(preprocessed)?),
            &mut normalized,
        )? {
            tracing::debug!("compile input requires the local compiler");
            return Ok(None);
        }
        normalized.flush()?;
        drop(normalized);
        let staging = scratch.path().join("Result.o");
        let (result, cached) = self.runtime.block_on(self.execute(
            action.operation,
            compiler.compile,
            &source,
            signature,
            &staging,
            context.cancellation,
        ))?;
        process.status = result.status;
        process.stdout.extend(result.stdout);
        process.stderr.extend(result.stderr);
        if process.status.success() && !context.cancellation.is_requested() {
            std::fs::rename(dependencies, output.with_added_extension("d"))?;
            std::fs::rename(staging, output)?;
            let label = if cached { "remote cache hit" } else { "remote" };
            println!("  [{label}] {}", action.description);
        }
        Ok(Some((process, inputs)))
    }

    #[allow(deprecated)]
    async fn client(&self) -> Result<&Client> {
        self.client
            .get_or_try_init(|| async {
                let connection = Client::connect(
                    self.config.endpoint.clone(),
                    self.config.instance.clone(),
                    self.config.identity.as_ref(),
                )
                .await?;
                let capabilities = connection.capabilities().await?;
                let sha256 = reapi::digest_function::Value::Sha256 as i32;
                let available = capabilities
                    .execution_capabilities
                    .is_some_and(|execution| {
                        execution.exec_enabled
                            && (execution.digest_function == sha256
                                || execution.digest_functions.contains(&sha256))
                    });
                if !available {
                    return Err("configured REAPI endpoint does not execute SHA-256 actions".into());
                }
                Ok(connection)
            })
            .await
    }

    async fn execute(
        &self,
        operation: Operation,
        flags: Vec<String>,
        source: &Path,
        signature: &Blob,
        staging: &Path,
        cancellation: &Cancellation,
    ) -> Result<(Output, bool)> {
        let client = tokio::time::timeout(Duration::from_secs(20), self.client())
            .await
            .map_err(|_| "timed out connecting to the REAPI service")??;
        let (program, language) = if operation == Operation::C {
            ("gcc", "cpp-output")
        } else {
            ("g++", "c++-cpp-output")
        };
        let input = Blob::read(tokio::fs::File::open(source).await?).await?;
        let mut tree = InputTree::default();
        tree.file("Source.i", input.clone(), false)?;
        let tree = tree.finish();
        let command = reapi::Command {
            arguments: std::iter::once(program.to_owned())
                .chain(flags)
                .chain(["-x", language, "-c", "Source.i", "-o", "Result.o"].map(str::to_owned))
                .collect(),
            output_paths: vec!["Result.o".into()],
            ..Default::default()
        };
        let (command_digest, command) = encode(&command);
        let tool_property = format!("ToolDigest.{program}");
        let (action, action_data) = encode(&reapi::Action {
            command_digest: Some(command_digest.clone().into_digest()),
            input_root_digest: Some(tree.root.into_digest()),
            platform: Some(reapi::Platform {
                properties: [
                    ("Arch", std::env::consts::ARCH),
                    ("OSFamily", std::env::consts::OS),
                    (&tool_property, signature.hash()),
                    ("Toolchain", self.config.toolchain.as_str()),
                ]
                .into_iter()
                .map(|(name, value)| reapi::platform::Property {
                    name: name.into(),
                    value: value.into(),
                })
                .collect(),
            }),
            salt: b"Forge.Gcc.Preprocessed.v1".to_vec(),
            ..Default::default()
        });
        let mut blobs = client.blobs();
        let cached = client.cached(&action).await?;
        let (result, cached) = if let Some(cached) = cached {
            (cached, true)
        } else {
            let mut metadata = tree.directories;
            metadata.extend([(command_digest, command), (action.clone(), action_data)]);
            let digests = metadata
                .iter()
                .map(|(blob, _)| blob.clone())
                .chain([input.clone()])
                .collect::<Vec<_>>();
            let missing = client.missing(&digests).await?;
            metadata.retain(|(blob, _)| missing.contains(blob));
            client.put_batch(metadata).await?;
            if missing.contains(&input) {
                tokio::select! {
                    _ = interrupted(cancellation) => return Err(std::io::Error::from(std::io::ErrorKind::Interrupted).into()),
                    transfer = blobs.upload(&input, tokio::fs::File::open(source).await?) => transfer?,
                }
            }
            let response = client
                .execute(&action, false, |_| {}, interrupted(cancellation))
                .await?;
            if let Some(status) = response.status.filter(|status| status.code != 0) {
                return Err(format!(
                    "remote compiler execution failed ({}): {}",
                    status.code, status.message
                )
                .into());
            }
            (
                response
                    .result
                    .ok_or("remote execution did not return an action result")?,
                response.cached_result,
            )
        };
        let status = exit_status(result.exit_code)?;
        if status.success() {
            let [file] = result.output_files.as_slice() else {
                return Err("remote compilation did not return its declared object file".into());
            };
            if file.path != "Result.o"
                || file.is_executable
                || !result.output_directories.is_empty()
                || !result.output_symlinks.is_empty()
            {
                return Err("unexpected artifacts in remote compile result".into());
            }
            let output = Blob::required(file.digest.clone())?;
            tokio::select! {
                _ = interrupted(cancellation) => return Err(std::io::Error::from(std::io::ErrorKind::Interrupted).into()),
                transfer = blobs.new_file(&output, staging) => transfer?,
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
        Ok((
            Output {
                status,
                stdout,
                stderr,
            },
            cached,
        ))
    }
}

async fn interrupted(cancellation: &Cancellation) {
    while !cancellation.is_requested() {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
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
