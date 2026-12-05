// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::BTreeMap;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::Output;
use std::sync::mpsc;
use std::time::{Instant, SystemTime};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::artifacts::ActionGraph;
use super::execution::{CompilerLauncher, DependencyDiscovery, JobClass, response_arguments};
use super::{
    Action, BuildDirectory, BuildPlan, JobPools, Operation, depfile, native_path, write_changed,
};
use crate::Result;
use crate::toolchain::{Family, Toolchain};

const STATE_FILE: &str = "ActionState.json";

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
struct FileStamp {
    modified: SystemTime,
    size: u64,
}

#[derive(Serialize, Deserialize)]
struct ActionRecord {
    command: [u8; 32],
    discovered: Vec<PathBuf>,
    inputs: Vec<Option<FileStamp>>,
    outputs: Vec<Option<FileStamp>>,
}

type Records = BTreeMap<PathBuf, ActionRecord>;

struct Completed {
    process: Output,
    record: Option<ActionRecord>,
}

impl BuildDirectory {
    #[tracing::instrument(name = "native.run", skip_all, fields(jobs))]
    pub fn build_native(
        &self,
        plan: &BuildPlan,
        tools: &Toolchain,
        targets: &[&str],
        jobs: Option<usize>,
        pools: JobPools,
        verbose: bool,
    ) -> Result<bool> {
        let graph = ActionGraph::new(plan);
        let selected = graph.selected_actions(targets);
        let mut ready = graph.ready_selected(&selected)?;
        self.publish_outputs(plan)?;
        self.publish_compilation_database(plan)?;
        let directory = native_path(self.path.clone());
        let state = self.checked(Path::new(STATE_FILE))?;
        let mut records: Records = match std::fs::read(&state) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|error| {
                eprintln!(
                    "Forge: ignoring unreadable action state at {}: {error}",
                    state.display()
                );
                Records::new()
            }),
            Err(error) if error.kind() == ErrorKind::NotFound => Records::new(),
            Err(error) => return Err(error.into()),
        };
        records.retain(|path, _| graph.producer(path).is_some());

        let jobs = jobs
            .unwrap_or_else(|| std::thread::available_parallelism().map_or(1, |count| count.get()));
        let limits = [
            pools.compile.map_or(jobs, |limit| limit.get()),
            pools.link.map_or(jobs, |limit| limit.get()),
            jobs,
        ];
        let environment = environment_digest(&directory);
        let mut executed = 0;
        let success = std::thread::scope(|scope| -> Result<bool> {
            let (sender, receiver) = mpsc::channel();
            let mut busy = [0; 3];
            let mut running = 0;
            let mut finished = 0;
            let mut failure = false;
            while finished < selected.len() {
                let mut deferred = Vec::new();
                while !failure && running < jobs {
                    let Some(index) = ready.take_ready() else {
                        break;
                    };
                    let action = &plan.actions[index];
                    let class = pool(action.operation.job_class());
                    if busy[class] == limits[class] {
                        deferred.push(index);
                        continue;
                    }
                    let launcher = plan
                        .compiler_launcher
                        .as_ref()
                        .filter(|launcher| launcher.applies(action));
                    let command = command_digest(action, launcher, tools.family, &environment);
                    let output = &action.outputs[0];
                    let declared = graph
                        .content_inputs(index)
                        .chain(launcher.map(|launcher| &launcher.path))
                        .chain(action.program.is_absolute().then_some(&action.program));
                    let current = file_stamps(&directory, action.outputs.iter())?;
                    if let Some(previous) = records.get(output)
                        && previous.command == command
                        && current.iter().all(Option::is_some)
                        && current == previous.outputs
                    {
                        let mut inputs = file_stamps(&directory, declared.clone())?;
                        inputs.extend(file_stamps(&directory, previous.discovered.iter())?);
                        if inputs.iter().all(Option::is_some) && inputs == previous.inputs {
                            ready.finish(index);
                            finished += 1;
                            continue;
                        }
                    }
                    records.remove(output);
                    let inputs = file_stamps(&directory, declared.clone())?;
                    executed += 1;
                    println!(
                        "[{executed}] {:<8}  {}  {}",
                        action.operation.label(),
                        action.owner,
                        action.description
                    );
                    if verbose {
                        println!(
                            "  {:?} {:?}",
                            action.program,
                            action.arguments.iter().collect::<Vec<_>>()
                        );
                    }
                    busy[class] += 1;
                    running += 1;
                    let directory = &directory;
                    let sender = sender.clone();
                    scope.spawn(move || {
                        let completed = std::panic::catch_unwind(|| {
                            execute_action(directory, tools, action, launcher, command, inputs)
                        })
                        .unwrap_or_else(|_| Err("native action worker panicked".into()));
                        let _ = sender.send((index, class, completed));
                    });
                }
                ready.defer(deferred.into_iter().rev());
                if running == 0 {
                    if failure || finished == selected.len() {
                        break;
                    }
                    return Err(
                        "native executor has blocked actions with no running producers".into(),
                    );
                }
                let (index, class, result) = receiver.recv()?;
                running -= 1;
                busy[class] -= 1;
                let action = &plan.actions[index];
                match result {
                    Ok(completed) => {
                        std::io::stdout().write_all(&completed.process.stdout)?;
                        std::io::stderr().write_all(&completed.process.stderr)?;
                        if completed.process.status.success() {
                            if let Some(record) = completed.record {
                                records.insert(action.outputs[0].clone(), record);
                            }
                            ready.finish(index);
                            finished += 1;
                        } else {
                            eprintln!(
                                "Forge: {} {} failed with {}",
                                action.owner, action.description, completed.process.status
                            );
                            failure = true;
                            finished += 1;
                        }
                    }
                    Err(error) => {
                        eprintln!("Forge: {} {}: {error}", action.owner, action.description);
                        failure = true;
                        finished += 1;
                    }
                }
            }
            Ok(!failure)
        })?;
        write_changed(&state, &serde_json::to_vec(&records)?)?;
        if executed == 0 {
            println!("Forge: no work to do.");
        }
        Ok(success)
    }
}

fn execute_action(
    directory: &Path,
    tools: &Toolchain,
    action: &Action,
    launcher: Option<&CompilerLauncher>,
    command: [u8; 32],
    mut inputs: Vec<Option<FileStamp>>,
) -> Result<Completed> {
    let started = SystemTime::now();
    let (process, discovered) = run_action(directory, tools, action, launcher)?;
    if !process.status.success() {
        return Ok(Completed {
            process,
            record: None,
        });
    }
    let outputs = file_stamps(directory, &action.outputs)?;
    for (path, stamp) in action.outputs.iter().zip(&outputs) {
        if stamp.is_none() {
            return Err(format!("did not produce {}", path.display()).into());
        }
    }
    let stamps = file_stamps(directory, &discovered)?;
    // A dependency edited during compilation may have changed after the tool read it.
    let stable = stamps
        .iter()
        .flatten()
        .all(|stamp| stamp.modified <= started);
    let record = stable.then(|| {
        inputs.extend(stamps);
        ActionRecord {
            command,
            discovered,
            inputs,
            outputs,
        }
    });
    Ok(Completed { process, record })
}

fn pool(class: JobClass) -> usize {
    match class {
        JobClass::Compile => 0,
        JobClass::Link => 1,
        JobClass::Other => 2,
    }
}

fn file_stamps<'a>(
    directory: &Path,
    files: impl IntoIterator<Item = &'a PathBuf>,
) -> Result<Vec<Option<FileStamp>>> {
    files
        .into_iter()
        .map(|file| match std::fs::metadata(directory.join(file)) {
            Ok(metadata) => Ok(Some(FileStamp {
                modified: metadata.modified()?,
                size: metadata.len(),
            })),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        })
        .collect()
}

fn hash_value(hash: &mut Sha256, value: &[u8]) {
    hash.update(value.len().to_le_bytes());
    hash.update(value);
}

fn environment_digest(directory: &Path) -> [u8; 32] {
    let mut variables: Vec<_> = std::env::vars_os().collect();
    variables.sort_unstable();
    let mut hash = Sha256::new();
    hash_value(&mut hash, directory.as_os_str().as_encoded_bytes());
    for (name, value) in variables {
        hash_value(&mut hash, name.as_encoded_bytes());
        hash_value(&mut hash, value.as_encoded_bytes());
    }
    hash.finalize().into()
}

fn command_digest(
    action: &Action,
    launcher: Option<&CompilerLauncher>,
    family: Family,
    environment: &[u8; 32],
) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update(b"forge-native-command-v1");
    hash.update(environment);
    hash.update([u8::from(family == Family::Msvc)]);
    hash_value(&mut hash, action.operation.label().as_bytes());
    hash_value(&mut hash, action.program.as_os_str().as_encoded_bytes());
    hash.update([u8::from(launcher.is_some())]);
    if let Some(launcher) = launcher {
        hash_value(&mut hash, launcher.path.as_os_str().as_encoded_bytes());
    }
    hash.update(action.arguments.len().to_le_bytes());
    for argument in action.arguments.iter() {
        hash_value(&mut hash, argument.as_bytes());
    }
    for paths in [&action.inputs, &action.implicit, &action.outputs] {
        hash.update(paths.len().to_le_bytes());
        for file in paths {
            hash_value(&mut hash, file.as_os_str().as_encoded_bytes());
        }
    }
    hash.finalize().into()
}

#[tracing::instrument(name = "native.action", skip_all, fields(target = %action.owner, operation = action.operation.label()))]
fn run_action(
    directory: &Path,
    tools: &Toolchain,
    action: &Action,
    launcher: Option<&CompilerLauncher>,
) -> Result<(Output, Vec<PathBuf>)> {
    let mut command = tools.command(launcher.map_or(&action.program, |launcher| &launcher.path));
    command.current_dir(directory);
    if launcher.is_some() {
        command.arg(&action.program);
    }
    let primary = directory.join(&action.outputs[0]);
    for path in &action.outputs {
        std::fs::create_dir_all(
            directory
                .join(path)
                .parent()
                .expect("validated output path"),
        )?;
    }
    let discovery = action.operation.dependency_discovery(tools.family);
    let depfile = discovery.depfile(&primary);
    if let Some(path) = &depfile {
        match std::fs::remove_file(path) {
            Ok(()) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
    let archive = action.operation == Operation::Archive && tools.family == Family::Unix;
    let shared = cfg!(target_os = "linux")
        && tools.family == Family::Unix
        && action.operation == Operation::Link
        && action.outputs.len() == 1
        && action.arguments.iter().any(|arg| arg == "-shared");
    let temporary = (archive || shared)
        .then(|| tempfile::tempdir_in(primary.parent().unwrap()))
        .transpose()?;
    let staged = temporary
        .as_ref()
        .map(|temporary| temporary.path().join("product"));
    let mut extra = Vec::new();
    if let Some(staged) = &staged {
        let path = staged
            .to_str()
            .ok_or("temporary output path is not UTF-8")?;
        if archive {
            command.arg("rcs").arg(staged);
        } else {
            extra.extend(["-o".into(), path.into()]);
        }
    }
    let arguments = action
        .arguments
        .iter()
        .skip(if archive { 2 } else { 0 })
        .chain(extra.iter());
    let _response = if action.operation.uses_response_file() {
        let arguments = response_arguments(arguments, tools.family)?;
        let mut response = tempfile::Builder::new()
            .suffix(".rsp")
            .tempfile_in(primary.parent().unwrap())?;
        if tools.family == Family::Msvc && !arguments.is_ascii() {
            let bytes: Vec<_> = std::iter::once(0xfeff)
                .chain(arguments.encode_utf16())
                .flat_map(u16::to_le_bytes)
                .collect();
            response.write_all(&bytes)?;
        } else {
            response.write_all(arguments.as_bytes())?;
        }
        // The MSVC linker needs to reopen the file without an active writer.
        let response = response.into_temp_path();
        let mut reference = std::ffi::OsString::from("@");
        reference.push(response.as_os_str());
        command.arg(reference);
        Some(response)
    } else {
        command.args(arguments);
        None
    };
    let start = Instant::now();
    let mut output = command.output()?;
    tracing::debug!(duration = ?start.elapsed(), "Local action exited");
    let mut discovered = Vec::new();
    if discovery == DependencyDiscovery::MsvcIncludes {
        filter_msvc_includes(&mut output.stdout, &mut discovered)?;
        filter_msvc_includes(&mut output.stderr, &mut discovered)?;
    }
    if output.status.success() {
        if let Some(path) = &depfile {
            for dependency in depfile::inputs(&std::fs::read(path)?)? {
                discovered.push(discovered_path(dependency)?);
            }
        }
        if let Some(staged) = staged {
            std::fs::rename(staged, primary)?;
        }
    }
    discovered.sort_unstable();
    discovered.dedup();
    Ok((output, discovered))
}

fn filter_msvc_includes(output: &mut Vec<u8>, paths: &mut Vec<PathBuf>) -> Result<()> {
    const PREFIX: &[u8] = b"Note: including file:";
    let mut diagnostics = Vec::with_capacity(output.len());
    for line in output.split_inclusive(|&byte| byte == b'\n') {
        if let Some(path) = line.strip_prefix(PREFIX) {
            paths.push(discovered_path(path.trim_ascii().to_vec())?);
        } else {
            diagnostics.extend_from_slice(line);
        }
    }
    *output = diagnostics;
    Ok(())
}

fn discovered_path(bytes: Vec<u8>) -> Result<PathBuf> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        Ok(std::ffi::OsString::from_vec(bytes).into())
    }
    #[cfg(not(unix))]
    {
        Ok(PathBuf::from(String::from_utf8(bytes)?))
    }
}
