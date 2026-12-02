// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::Result;
use crate::files::FileSelection;
use crate::model::{Dependency, Workspace};
use crate::ninja::{Action, Operation, path_text, validate_owned};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PythonScript {
    pub script: PathBuf,
    #[serde(default)]
    arguments: Vec<Argument>,
    #[serde(default, rename = "files", skip_serializing_if = "Vec::is_empty")]
    pub inputs: Vec<FileSelection>,
    #[serde(skip)]
    pub input_files: Vec<PathBuf>,
    #[serde(default)]
    environment: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(untagged, deny_unknown_fields)]
enum Argument {
    Text(String),
    Input {
        input: PathBuf,
        from_target: Option<String>,
        #[serde(default)]
        prefix: String,
    },
    Output {
        output: PathBuf,
    },
}

impl PythonScript {
    pub(crate) fn files(&self) -> impl Iterator<Item = &PathBuf> {
        std::iter::once(&self.script).chain(&self.input_files)
    }

    pub(crate) fn resolve_paths(
        &mut self,
        resolve: impl Fn(&Path) -> Result<PathBuf>,
    ) -> Result<()> {
        self.script = resolve(&self.script)?;
        for argument in &mut self.arguments {
            if let Argument::Input {
                input,
                from_target: None,
                ..
            } = argument
            {
                *input = resolve(input)?;
            }
        }
        Ok(())
    }

    pub(crate) fn action(
        &self,
        workspace: &Workspace,
        owner: &str,
        directory: &Path,
        executable: &Path,
    ) -> Result<Action> {
        let mut args = vec!["internal-python".to_owned()];
        let mut implicit = vec![executable.to_owned()];
        if let Some(python) = host_interpreter() {
            args.extend(["--interpreter".into(), path_text(python)?.into()]);
            implicit.push(python.into());
        }
        for (key, value) in &self.environment {
            if key.is_empty() || key.contains(['=', '\0']) || value.contains('\0') {
                return Err(format!("{owner}: invalid environment variable {key:?}").into());
            }
            args.extend(["--env".into(), format!("{key}={value}")]);
        }
        let mut script_args = vec!["--".into(), path_text(&self.script)?.into()];
        let mut inputs: Vec<_> = self.files().cloned().collect();
        let mut outputs = Vec::new();
        for argument in &self.arguments {
            let value = match argument {
                Argument::Text(text) => text.clone(),
                Argument::Input {
                    input,
                    from_target,
                    prefix,
                } => {
                    let path = if let Some(dependency) = from_target {
                        dependency_input(workspace, owner, dependency, input)?
                    } else {
                        input.clone()
                    };
                    let value = format!("{prefix}{}", path_text(&path)?);
                    inputs.push(path);
                    value
                }
                Argument::Output { output } => {
                    validate_owned(output)?;
                    let path = directory.join(output);
                    let value = path_text(&path)?.to_owned();
                    if !outputs.contains(&path) {
                        args.extend(["--output".into(), value.clone()]);
                        outputs.push(path);
                    }
                    value
                }
            };
            script_args.push(value);
        }
        if outputs.is_empty() {
            return Err(format!(
                "{owner}: Python script {} needs an output_file",
                self.script.display()
            )
            .into());
        }
        args.extend(script_args);
        Ok(Action {
            owner: owner.into(),
            operation: Operation::Python,
            description: self
                .script
                .file_name()
                .ok_or("missing Python script filename")?
                .to_string_lossy()
                .into_owned(),
            program: executable.into(),
            arguments: args,
            inputs,
            outputs,
            implicit,
            order_only: Vec::new(),
        })
    }
}

fn dependency_input(
    workspace: &Workspace,
    owner: &str,
    dependency: &str,
    file: &Path,
) -> Result<PathBuf> {
    let source = workspace.targets[owner].dependencies.own()
        .filter_map(Dependency::target)
        .find(|name| *name == dependency)
        .and_then(|name| workspace.targets.get(name)?.source.as_ref())
        .ok_or_else(|| format!("{owner}: Python input requires an acquired source from direct dependency {dependency}"))?;
    crate::packages::relative_path(file, &source.source_path(&workspace.source_workspace))
}

fn host_interpreter() -> Option<&'static Path> {
    static PYTHON: OnceLock<Option<PathBuf>> = OnceLock::new();
    PYTHON.get_or_init(discover_interpreter).as_deref()
}

fn discover_interpreter() -> Option<PathBuf> {
    let probe = |program: &std::ffi::OsStr, options: &[&str]| {
        let query = "import sys\nif sys.version_info[0] != 3: sys.exit(1)\nsys.stdout.buffer.write(sys.executable.encode('utf-8'))";
        let output = Command::new(program)
            .args(options)
            .args(["-E", "-s", "-S", "-c", query])
            .output()
            .ok()?;
        let path = PathBuf::from(String::from_utf8(output.stdout).ok()?);
        (output.status.success() && path.is_absolute() && path.is_file()).then_some(path)
    };
    if let Some(program) = std::env::var_os("O3B_PYTHON") {
        return probe(&program, &[]);
    }
    if cfg!(windows) {
        probe("python".as_ref(), &[])
            .or_else(|| probe("py".as_ref(), &["-3"]))
            .or_else(|| probe("python3".as_ref(), &[]))
    } else {
        probe("python3".as_ref(), &[]).or_else(|| probe("python".as_ref(), &[]))
    }
}

pub fn run(
    interpreter: Option<&Path>,
    env: &[String],
    script: &Path,
    args: &[String],
    outputs: &[PathBuf],
) -> Result<()> {
    let python = interpreter
        .or_else(|| host_interpreter())
        .ok_or("could not find host Python 3. Set O3B_PYTHON to its executable")?;
    let mut command = Command::new(python);
    for entry in env {
        let (key, value) = entry.split_once('=').ok_or("expected --env NAME=VALUE")?;
        command.env(key, value);
    }
    let mut previous = BTreeMap::new();
    for path in outputs {
        validate_owned(path)?;
        if path.try_exists()? {
            let metadata = std::fs::metadata(path)?;
            previous.insert(
                path,
                (
                    metadata.modified()?,
                    metadata.len(),
                    crate::packages::file_hash(path)?,
                ),
            );
        }
    }
    // Keep upstream scripts from writing __pycache__ into the shared source cache.
    let status = command
        .arg("-B")
        .arg(script)
        .args(args)
        .status()
        .map_err(|err| {
            format!(
                "unable to run {} with {}: {err}",
                script.display(),
                python.display()
            )
        })?;
    if !status.success() {
        return Err(format!("Python script {} exited with {status}", script.display()).into());
    }
    for path in outputs {
        let metadata = std::fs::metadata(path).map_err(|error| {
            format!(
                "{} did not produce {}: {error}",
                script.display(),
                path.display()
            )
        })?;
        if !metadata.is_file() {
            return Err(format!(
                "{} did not produce a regular file at {}",
                script.display(),
                path.display()
            )
            .into());
        }
        // Preserve Ninja restat when upstream rewrites an identical generated source.
        if let Some((time, size, hash)) = previous.get(path) {
            let unchanged = *size == metadata.len() && crate::packages::file_hash(path)? == *hash;
            let modified = metadata.modified()?;
            if unchanged && modified != *time {
                std::fs::File::options()
                    .write(true)
                    .open(path)?
                    .set_modified(*time)?;
            } else if !unchanged && modified == *time {
                std::fs::File::options()
                    .write(true)
                    .open(path)?
                    .set_modified(std::time::SystemTime::now())?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_outputs_stay_in_the_target_generated_directory() -> Result<()> {
        let workspace = Workspace::default();
        for (arguments, expected) in [
            (serde_json::json!([]), "needs an output_file"),
            (
                serde_json::json!([{ "output": "../outside" }]),
                "unsafe build output",
            ),
        ] {
            let script: PythonScript = serde_json::from_value(serde_json::json!({
                "script": "generate.py",
                "arguments": arguments,
            }))?;
            let error = script
                .action(
                    &workspace,
                    "Probe",
                    Path::new("Generated/Probe"),
                    Path::new("O3B"),
                )
                .err()
                .expect("invalid output declaration was accepted");
            assert!(error.to_string().contains(expected), "{error}");
        }
        Ok(())
    }
}
