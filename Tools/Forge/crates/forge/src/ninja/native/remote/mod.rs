// SPDX-License-Identifier: Apache-2.0 OR MIT

mod action;
mod artifact;
mod gcc;
#[cfg(windows)]
mod msvc;

use std::collections::HashMap;
use std::io::{BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use forge_reapi::{Blob, Client, IdentityFiles, reapi};
use tokio::runtime::Runtime;
use tokio::sync::{Mutex as AsyncMutex, OnceCell};

use super::{ActionContext, Executed, discovered_path};
use crate::Result;
use crate::ninja::{Action, Operation, depfile};
use crate::process::{Cancellation, Environment};
use crate::toolchain::{Compiler, Family, Toolchain};
use action::{RemoteInput, RemoteJob, progress};
use artifact::verified_file;
pub(super) use artifact::{ExpiredArtifacts, RemoteArtifact};

pub(super) struct DeferredInput<'a> {
    pub(super) artifact: RemoteArtifact,
    #[cfg_attr(not(windows), allow(dead_code))]
    pub(super) producer: &'a Action,
}

pub struct RemoteConfig {
    pub endpoint: String,
    pub instance: String,
    pub toolchain: String,
    pub workspace: PathBuf,
    pub identity: Option<IdentityFiles>,
    pub defer_outputs: bool,
}

pub(super) struct RemoteExecutor {
    config: RemoteConfig,
    runtime: Runtime,
    client: OnceCell<Client>,
    compilers: HashMap<PathBuf, OnceLock<std::io::Result<Blob>>>,
    archiver: Option<Blob>,
    materializing: Mutex<HashMap<PathBuf, Arc<AsyncMutex<()>>>>,
}

impl RemoteExecutor {
    pub(super) fn new(mut config: RemoteConfig, tools: &Toolchain) -> Result<Self> {
        if !(cfg!(target_os = "linux") && tools.family == Family::Unix && tools.android.is_none()
            || cfg!(windows) && tools.family == Family::Msvc)
        {
            return Err("remote compilation requires a Linux GCC or Windows MSVC toolchain".into());
        }
        config.workspace = config.workspace.canonicalize()?;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?;
        let mut compilers = HashMap::new();
        for program in [&tools.c, &tools.cpp] {
            if !compilers.contains_key(program)
                && matches!(tools.compiler_for(program), Compiler::Gcc | Compiler::Msvc)
            {
                compilers.insert(program.clone(), OnceLock::new());
            }
        }
        if compilers.is_empty() {
            return Err("remote compilation requires GCC or MSVC for C or C++".into());
        }
        let archiver = if config.defer_outputs && tools.family == Family::Unix {
            Some(runtime.block_on(async {
                Blob::read(tokio::fs::File::open(&tools.librarian).await?).await
            })?)
        } else {
            None
        };
        Ok(Self {
            config,
            runtime,
            client: OnceCell::new(),
            compilers,
            archiver,
            materializing: Mutex::default(),
        })
    }

    pub(super) fn config(&self) -> &RemoteConfig {
        &self.config
    }

    #[tracing::instrument(name = "native.remote_compile", skip_all, fields(target = %action.owner))]
    pub(super) fn compile(
        &self,
        context: ActionContext<'_>,
        action: &Action,
        defer: bool,
    ) -> Result<Option<Executed>> {
        let Some(digest) = self.compilers.get(&action.program) else {
            return Ok(None);
        };
        let program = if context.tools.family == Family::Msvc {
            match context.tools.architecture {
                crate::toolchain::Architecture::X64 => "msvc-x64",
                crate::toolchain::Architecture::A64 => "msvc-a64",
                _ => return Ok(None),
            }
        } else if action.operation == Operation::C {
            "gcc"
        } else if action.operation == Operation::Cxx {
            "g++"
        } else {
            return Ok(None);
        };
        let signature = digest
            .get_or_init(|| {
                self.runtime
                    .block_on(forge_reapi::tool_digest(program, &action.program))
            })
            .as_ref()
            .map_err(|error| format!("fingerprinting {}: {error}", action.program.display()))?;
        #[cfg(windows)]
        if context.tools.family == Family::Msvc {
            return self.compile_msvc(context, action, program, signature, defer);
        }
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
            return Ok(Some(Executed::local(process, Vec::new())));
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
        let language = if action.operation == Operation::C {
            "cpp-output"
        } else {
            "c++-cpp-output"
        };
        let input = self
            .runtime
            .block_on(async { Blob::read(tokio::fs::File::open(&source).await?).await })?;
        let job = RemoteJob {
            program,
            signature,
            directory: context.directory,
            arguments: compiler
                .compile
                .into_iter()
                .chain(["-x", language, "-c", "Source.i", "-o", "Result.o"].map(str::to_owned))
                .collect(),
            inputs: vec![RemoteInput {
                name: "Source.i".into(),
                path: source,
                blob: input,
            }],
            directories: Vec::new(),
            environment: Vec::new(),
            output: "Result.o",
            salt: b"Forge.Gcc.Preprocessed.v1",
            staging: (!defer).then_some(staging.as_path()),
        };
        let result = self
            .runtime
            .block_on(self.execute(job, context.cancellation))?;
        process.status = result.process.status;
        process.stdout.extend(result.process.stdout);
        process.stderr.extend(result.process.stderr);
        if process.status.success() {
            ensure_running(context.cancellation)?;
            std::fs::rename(dependencies, output.with_added_extension("d"))?;
            if defer {
                match std::fs::remove_file(&output) {
                    Ok(()) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => return Err(error.into()),
                }
            } else {
                std::fs::rename(staging, output)?;
            }
            progress(action, result.cached, defer);
        }
        Ok(Some(Executed {
            process,
            discovered: inputs,
            deferred: result.deferred,
        }))
    }

    pub(super) fn archive(
        &self,
        context: ActionContext<'_>,
        action: &Action,
        inputs: &HashMap<PathBuf, DeferredInput<'_>>,
    ) -> Result<Option<Executed>> {
        let Some(signature) = &self.archiver else {
            return Ok(None);
        };
        let mut arguments = action.arguments.iter().map(String::as_str);
        if action.operation != Operation::Archive
            || action.inputs.is_empty()
            || action.outputs.len() != 1
            || arguments.next() != Some("rcs")
            || arguments.next() != action.outputs[0].to_str()
            || !arguments
                .map(Some)
                .eq(action.inputs.iter().map(|path| path.to_str()))
            || !action.inputs.iter().all(|path| inputs.contains_key(path))
        {
            return Ok(None);
        }
        let files = action
            .inputs
            .iter()
            .enumerate()
            .map(|(index, path)| {
                Ok(RemoteInput {
                    name: format!("Object_{index}.o"),
                    path: path.clone(),
                    blob: inputs[path].artifact.blob()?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let output = context.directory.join(&action.outputs[0]);
        let scratch = tempfile::tempdir_in(output.parent().expect("validated archive path"))?;
        let staging = scratch.path().join("Result.a");
        let job = RemoteJob {
            program: "ar",
            signature,
            directory: context.directory,
            arguments: ["rcsD".into(), "Result.a".into()]
                .into_iter()
                .chain(files.iter().map(|file| file.name.clone()))
                .collect(),
            inputs: files,
            directories: Vec::new(),
            environment: Vec::new(),
            output: "Result.a",
            salt: b"Forge.Ar.Deterministic.v1",
            staging: Some(&staging),
        };
        let result = self
            .runtime
            .block_on(self.execute(job, context.cancellation))?;
        if result.process.status.success() {
            ensure_running(context.cancellation)?;
            std::fs::rename(staging, output)?;
            progress(action, result.cached, false);
        }
        Ok(Some(Executed::local(result.process, Vec::new())))
    }

    pub(super) fn materialize_inputs(
        &self,
        context: ActionContext<'_>,
        inputs: &HashMap<PathBuf, DeferredInput<'_>>,
    ) -> Result<()> {
        for (relative, input) in inputs {
            let path = context.directory.join(relative);
            let blob = input.artifact.blob()?;
            let lock = self
                .materializing
                .lock()
                .unwrap()
                .entry(relative.clone())
                .or_default()
                .clone();
            self.runtime.block_on(async {
                let _guard = lock.lock().await;
                if input.is_materialized(&path, &blob).await? {
                    return Ok(());
                }
                let parent = path.parent().expect("validated artifact path");
                let scratch = tempfile::tempdir_in(parent)?;
                let staging = scratch.path().join("Artifact");
                let mut blobs = self.connect().await?.blobs();
                let transfer = tokio::select! {
                    _ = interrupted(context.cancellation) => return ensure_running(context.cancellation),
                    transfer = blobs.new_file(&blob, &staging) => transfer,
                };
                match transfer {
                    Err(status) if status.code() == tonic::Code::NotFound => {
                        return Err(ExpiredArtifacts(vec![relative.clone()]).into());
                    }
                    Err(status) => return Err(status.into()),
                    Ok(()) => {}
                }
                ensure_running(context.cancellation)?;
                #[cfg(windows)]
                if let Some(recipe) = &input.artifact.codeview_recipe {
                    msvc::localize_object(&staging, context.directory, input.producer, Some((&blob, recipe)))?;
                }
                std::fs::rename(staging, &path)?;
                Ok(())
            })?;
        }
        Ok(())
    }

    async fn connect(&self) -> Result<&Client> {
        tokio::time::timeout(Duration::from_secs(20), self.client())
            .await
            .map_err(|_| "timed out connecting to the REAPI service")?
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
}

impl DeferredInput<'_> {
    async fn is_materialized(&self, path: &Path, blob: &Blob) -> Result<bool> {
        #[cfg(windows)]
        if let Some(recipe) = &self.artifact.codeview_recipe {
            return msvc::is_localized(path, recipe, blob).await;
        }
        Ok(verified_file(path, blob).await?.is_some())
    }
}

async fn interrupted(cancellation: &Cancellation) {
    while !cancellation.is_requested() {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

fn ensure_running(cancellation: &Cancellation) -> Result<()> {
    if cancellation.is_requested() {
        return Err(std::io::Error::from(std::io::ErrorKind::Interrupted).into());
    }
    Ok(())
}
