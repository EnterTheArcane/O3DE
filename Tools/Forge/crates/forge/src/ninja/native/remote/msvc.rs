// SPDX-License-Identifier: Apache-2.0 OR MIT

mod codeview;

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use forge_reapi::{Blob, reapi};
use serde::Deserialize;

use super::super::{ActionContext, Executed};
use super::{RemoteExecutor, RemoteInput, RemoteJob, ensure_running, progress};
use crate::Result;
use crate::ninja::execution::{response_arguments, response_bytes};
use crate::ninja::{Action, Operation};
use crate::process::Environment;
use crate::toolchain::Family;

impl RemoteExecutor {
    pub(super) fn compile_msvc(
        &self,
        context: ActionContext<'_>,
        action: &Action,
        program: &str,
        signature: &Blob,
        defer: bool,
    ) -> Result<Option<Executed>> {
        let Some(source) = action.inputs.first() else {
            return Ok(None);
        };
        if !matches!(action.operation, Operation::C | Operation::Cxx) || action.outputs.len() != 1 {
            return Ok(None);
        }
        let roots = Roots::new(context, self)?;
        let mut directories = BTreeSet::new();
        let Some(arguments) = Arguments::prepare(action, &roots, &mut directories)? else {
            return Ok(None);
        };
        let output = context.directory.join(&action.outputs[0]);
        let temporary = tempfile::tempdir_in(output.parent().expect("validated compile output"))?;
        let scratch = dunce::canonicalize(temporary.path())?;
        let report = scratch.join("Dependencies.json");
        let scan_arguments = scratch.join("Scan.rsp");
        let mut scan = arguments.scan;
        scan.extend([
            "/Zs".into(),
            "/sourceDependencies".into(),
            file_text(&report)?.into(),
        ]);
        write_response(&scan_arguments, &scan)?;
        let mut command = context.tools.command(&action.program);
        let mut reference = OsString::from("@");
        reference.push(&scan_arguments);
        command
            .current_dir(dunce::simplified(context.directory))
            .arg(reference);
        let scan_output = context
            .cancellation
            .output(command, &scratch, Environment::Inherit)?;
        if !scan_output.status.success() {
            return Ok(Some(Executed::local(scan_output, Vec::new())));
        }
        let report = match std::fs::read(report) {
            Ok(report) => serde_json::from_slice::<DependencyReport>(&report)?.data,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        if report.pch.is_some()
            || !report.imported_modules.is_empty()
            || !report.imported_header_units.is_empty()
            || !report.provided_module.is_empty()
        {
            return Ok(None);
        }
        let mut files = report.includes;
        files.push(report.source);
        files.sort_unstable();
        files.dedup();
        let unity = if is_unity_source(source) {
            let Some(contents) = unity_source(&roots, source)? else {
                return Ok(None);
            };
            Some(contents)
        } else {
            None
        };
        let normalized_unity = scratch.join("Unity.cpp");
        if let Some(unity) = &unity {
            std::fs::write(&normalized_unity, unity)?;
        }
        let source_name = roots
            .file(source)?
            .ok_or("MSVC source is outside its execution roots")?;
        let mut inputs = Vec::with_capacity(files.len() + 1);
        for input in &files {
            let physical = dunce::canonicalize(input)?;
            let Some(name) = roots.mapped(input, &physical) else {
                tracing::debug!(path = %input.display(), "MSVC input cannot be sent to this worker");
                return Ok(None);
            };
            let path = if unity.is_some() && name.eq_ignore_ascii_case(&source_name) {
                normalized_unity.clone()
            } else {
                physical
            };
            let blob = self
                .runtime
                .block_on(async { Blob::read(tokio::fs::File::open(&path).await?).await })?;
            inputs.push(RemoteInput { name, path, blob });
        }
        let response_path = scratch.join("Arguments.rsp");
        write_response(&response_path, &arguments.compile)?;
        let response_blob = self
            .runtime
            .block_on(async { Blob::read(tokio::fs::File::open(&response_path).await?).await })?;
        inputs.push(RemoteInput {
            name: "Arguments.rsp".into(),
            path: response_path,
            blob: response_blob,
        });
        let staging = scratch.join("Result.obj");
        let job = RemoteJob {
            program,
            signature,
            directory: context.directory,
            arguments: vec!["@Arguments.rsp".into()],
            inputs,
            directories: directories.into_iter().collect(),
            environment: vec![reapi::command::EnvironmentVariable {
                name: "VSLANG".into(),
                value: "1033".into(),
            }],
            output: "Result.obj",
            salt: b"Forge.Msvc.OriginalSource.v1",
            staging: (!defer).then_some(staging.as_path()),
        };
        let mut result = self
            .runtime
            .block_on(self.execute(job, context.cancellation))?;
        if result.process.status.success() {
            ensure_running(context.cancellation)?;
            if defer {
                let artifact = result
                    .deferred
                    .as_mut()
                    .ok_or("missing deferred MSVC object")?;
                let wire = artifact.blob()?;
                let recipe = codeview::identity(&local_build_info(context.directory, action)?);
                let keep = self
                    .runtime
                    .block_on(is_localized(&output, &recipe, &wire))?;
                artifact.codeview_recipe = Some(recipe);
                if !keep {
                    match std::fs::remove_file(&output) {
                        Ok(()) => {}
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                        Err(error) => return Err(error.into()),
                    }
                }
            } else {
                localize_object(&staging, context.directory, action, None)?;
                std::fs::rename(&staging, output)?;
            }
            progress(action, result.cached, defer);
        }
        Ok(Some(Executed {
            process: result.process,
            discovered: files,
            deferred: result.deferred,
        }))
    }
}

pub(super) fn localize_object(
    path: &Path,
    directory: &Path,
    action: &Action,
    wire: Option<(&Blob, &str)>,
) -> Result<()> {
    let values = local_build_info(directory, action)?;
    if let Some((_, recipe)) = wire
        && codeview::identity(&values) != recipe
    {
        return Err("MSVC object was built with a different local command".into());
    }
    codeview::localize(path, &values, wire)
        .map_err(|error| format!("restoring local CodeView for {}: {error}", values[2]).into())
}

pub(super) async fn is_localized(path: &Path, recipe: &str, blob: &Blob) -> Result<bool> {
    codeview::is_localized(path, recipe, blob).await
}

fn local_build_info(directory: &Path, action: &Action) -> Result<[String; 5]> {
    let source = &action.inputs[0];
    let source_arg = file_text(source)?;
    let arguments = response_arguments(
        action.arguments.iter().filter(|argument| {
            argument.as_str() != source_arg
                && !argument.starts_with("/Fo")
                && argument.as_str() != "/showIncludes"
        }),
        Family::Msvc,
    )?;
    let directory = dunce::simplified(directory);
    let source = directory.join(source);
    Ok([
        file_text(directory)?.into(),
        file_text(dunce::simplified(&action.program))?.into(),
        file_text(dunce::simplified(&source))?.into(),
        String::new(),
        arguments,
    ])
}

struct Roots<'a> {
    directory: PathBuf,
    roots: Vec<(PathBuf, String)>,
    executor: &'a RemoteExecutor,
}

impl<'a> Roots<'a> {
    fn new(context: ActionContext<'_>, executor: &'a RemoteExecutor) -> Result<Self> {
        let directory = dunce::canonicalize(context.directory)?;
        let workspace = dunce::canonicalize(&executor.config().workspace)?;
        let mut roots = vec![
            (directory.clone(), "Build".into()),
            (workspace, "Workspace".into()),
        ];
        for (index, path) in context.tools.includes.iter().enumerate() {
            if let Ok(path) = dunce::canonicalize(path) {
                roots.push((path, format!("Sdk/{index}")));
            }
        }
        for (index, path) in executor.extra_input_roots().iter().enumerate() {
            roots.push((path.clone(), format!("Restricted/{index}")));
        }
        Ok(Self {
            directory,
            roots,
            executor,
        })
    }

    fn file(&self, path: &Path) -> Result<Option<String>> {
        let logical = self.directory.join(path);
        let local = dunce::canonicalize(&logical)?;
        Ok(self.mapped(&logical, &local))
    }

    fn mapped(&self, logical: &Path, local: &Path) -> Option<String> {
        if !self.executor.permits_input(logical, local) {
            return None;
        }
        self.roots.iter().find_map(|(root, remote)| {
            let suffix = relative_path(root, local)?;
            if suffix.is_empty() {
                Some(remote.clone())
            } else {
                Some(format!("{remote}/{suffix}"))
            }
        })
    }
}

fn relative_path(root: &Path, path: &Path) -> Option<String> {
    let mut path = path.components();
    for base in root.components() {
        if !base
            .as_os_str()
            .eq_ignore_ascii_case(path.next()?.as_os_str())
        {
            return None;
        }
    }
    let parts = path
        .map(|component| component.as_os_str().to_str())
        .collect::<Option<Vec<_>>>()?;
    Some(parts.join("/"))
}

struct Arguments {
    scan: Vec<String>,
    compile: Vec<String>,
}

impl Arguments {
    fn prepare(
        action: &Action,
        roots: &Roots<'_>,
        directories: &mut BTreeSet<String>,
    ) -> Result<Option<Self>> {
        let source = &action.inputs[0];
        let output = &action.outputs[0];
        let Some(mapped_source) = roots.file(source)? else {
            return Ok(None);
        };
        let mut scan = Vec::new();
        let mut compile = Vec::new();
        let mut arguments = action
            .arguments
            .iter()
            .take(portable_argument_count(action))
            .map(String::as_str);
        let mut source_seen = false;
        let mut output_seen = false;
        while let Some(argument) = arguments.next() {
            if argument == file_text(source)? {
                if source_seen {
                    return Ok(None);
                }
                source_seen = true;
                scan.push(argument.into());
                compile.push(windows_path(&mapped_source));
            } else if matches!(argument, "/c" | "/showIncludes") {
                compile.push(argument.into());
            } else if let Some(path) = argument.strip_prefix("/Fo") {
                if path != file_text(output)? || output_seen {
                    return Ok(None);
                }
                output_seen = true;
                compile.push("/FoResult.obj".into());
            } else if let Some((prefix, value)) = ["/external:I", "/FI", "/I"]
                .into_iter()
                .find_map(|prefix| argument.strip_prefix(prefix).map(|value| (prefix, value)))
            {
                let value = if value.is_empty() {
                    let Some(value) = arguments.next() else {
                        return Ok(None);
                    };
                    value
                } else {
                    value
                };
                scan.push(format!("{prefix}{value}"));
                let path = Path::new(value);
                if prefix == "/FI" && path.is_relative() {
                    compile.push(format!("{prefix}{value}"));
                    continue;
                }
                let present = roots.directory.join(path).exists();
                if !present {
                    if prefix == "/FI" {
                        return Ok(None);
                    }
                    continue;
                }
                let Some(mapped) = roots.file(path)? else {
                    return Ok(None);
                };
                let mapped = if prefix == "/FI" {
                    // MSVC resolves a quoted forced include from the translation unit's directory.
                    let parents = "../".repeat(mapped_source.split('/').count() - 1);
                    format!("{parents}{mapped}")
                } else {
                    directories.insert(mapped.clone());
                    mapped
                };
                compile.push(format!("{prefix}{}", windows_path(&mapped)));
            } else if supported_flag(argument) {
                scan.push(argument.into());
                compile.push(argument.into());
            } else {
                return Ok(None);
            }
        }
        Ok((source_seen && output_seen).then_some(Self { scan, compile }))
    }
}

fn portable_argument_count(action: &Action) -> usize {
    let count = action.arguments.len();
    let mut tail = action.arguments.iter().rev();
    let (Some(binary), Some(use_pch), Some(include)) = (tail.next(), tail.next(), tail.next())
    else {
        return count;
    };
    let Some(header) = use_pch
        .strip_prefix("/Yu")
        .filter(|header| !header.is_empty())
    else {
        return count;
    };
    let Some(binary) = binary.strip_prefix("/Fp").map(Path::new) else {
        return count;
    };
    if include.strip_prefix("/FI") == Some(header)
        && action.implicit.iter().any(|input| input == binary)
    {
        // Keep the forced header. A binary PCH is tied to the machine that built it.
        return count - 2;
    }
    count
}

fn supported_flag(option: &str) -> bool {
    if option.starts_with("/D") {
        return option.len() > 2;
    }
    matches!(
        option,
        "/nologo"
            | "/utf-8"
            | "/TC"
            | "/TP"
            | "/Z7"
            | "/Zl"
            | "/MD"
            | "/MDd"
            | "/MT"
            | "/MTd"
            | "/std:c++20"
            | "/std:c++17"
            | "/std:c++latest"
            | "/Zc:__cplusplus"
            | "/EHsc"
            | "/Od"
            | "/O1"
            | "/O2"
            | "/Ox"
            | "/Ob0"
            | "/Ob1"
            | "/Ob2"
            | "/Oi"
            | "/Oy-"
            | "/w"
            | "/W0"
            | "/W1"
            | "/W2"
            | "/W3"
            | "/W4"
            | "/Wall"
            | "/WX"
            | "/WX-"
            | "/external:W0"
            | "/GR"
            | "/GR-"
            | "/permissive-"
            | "/bigobj"
            | "/Gy"
            | "/Gw"
            | "/GF"
            | "/GS"
            | "/GS-"
            | "/Zc:wchar_t"
            | "/Zc:inline"
            | "/FS"
            | "/RTC1"
            | "/fp:precise"
            | "/fp:fast"
            | "/volatile:iso"
    ) || ["/wd", "/we"].iter().any(|prefix| {
        option.strip_prefix(prefix).is_some_and(|value| {
            value.len() == 4 && value.bytes().all(|byte| byte.is_ascii_digit())
        })
    })
}

fn is_unity_source(source: &Path) -> bool {
    source.is_relative()
        && source.starts_with("Intermediate")
        && source
            .file_stem()
            .and_then(|name| name.to_str())
            .is_some_and(|stem| {
                stem.starts_with("Unity_") || stem.starts_with("ScriptCanvasUnity_")
            })
}

fn unity_source(roots: &Roots<'_>, source: &Path) -> Result<Option<Vec<u8>>> {
    let virtual_source = roots.file(source)?.ok_or("cannot map unity source")?;
    let parents = "../".repeat(virtual_source.split('/').count() - 1);
    let physical = roots.directory.join(source);
    let directory = physical.parent().expect("unity file has a parent");
    let generated = std::fs::read_to_string(&physical)?;
    let mut contents = String::new();
    for line in generated.lines() {
        let Some(include) = line
            .strip_prefix("#include \"")
            .and_then(|line| line.strip_suffix('"'))
        else {
            return Ok(None);
        };
        let Some(member) = roots.file(&directory.join(include))? else {
            return Ok(None);
        };
        if member.contains('"') {
            return Ok(None);
        }
        contents.push_str(&format!("#include \"{parents}{member}\"\n"));
    }
    Ok((!contents.is_empty()).then(|| contents.into_bytes()))
}

fn write_response(path: &Path, arguments: &[String]) -> Result<()> {
    let text = response_arguments(arguments.iter(), Family::Msvc)?;
    std::fs::write(path, response_bytes(text, Family::Msvc))?;
    Ok(())
}

fn windows_path(path: &str) -> String {
    path.replace('/', "\\")
}

fn file_text(path: &Path) -> Result<&str> {
    path.to_str()
        .ok_or_else(|| "MSVC path must be UTF-8".into())
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct DependencyReport {
    data: Dependencies,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Dependencies {
    source: PathBuf,
    includes: Vec<PathBuf>,
    #[serde(default)]
    provided_module: String,
    #[serde(default)]
    imported_modules: Vec<serde_json::Value>,
    #[serde(default)]
    imported_header_units: Vec<serde_json::Value>,
    #[serde(rename = "PCH")]
    pch: Option<PathBuf>,
}
