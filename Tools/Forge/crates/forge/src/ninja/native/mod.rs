// SPDX-License-Identifier: Apache-2.0 OR MIT

mod journal;
mod remote;
pub use remote::RemoteConfig;
use remote::{DeferredInput, ExpiredArtifacts, RemoteArtifact, RemoteExecutor};

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::Output;
use std::sync::mpsc;
use std::time::{Instant, SystemTime};

use clap::builder::styling::{AnsiColor, Style};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use self::journal::{ActionJournal, PendingAction};
use super::artifacts::{ActionGraph, ReadyActions};
use super::dyndep::{self, DiscoveredArtifacts};
use super::execution::{CompilerLauncher, DependencyDiscovery, JobClass, response_arguments};
use super::{
    Action, BuildDirectory, BuildPlan, JobPools, Operation, OutputOwnership, depfile, native_path,
    ownership_key, validate_artifact, write_changed,
};
use crate::Result;
use crate::process::{Cancellation, Environment};
use crate::toolchain::{Family, Toolchain};

const STATE_FILE: &str = "ActionState.json";
static NO_DISCOVERY: DiscoveredArtifacts = DiscoveredArtifacts {
    inputs: Vec::new(),
    outputs: Vec::new(),
};

struct DynamicDependencies<'a> {
    reports: HashMap<&'a Path, Vec<usize>>,
    artifacts: HashMap<usize, DiscoveredArtifacts>,
    producers: HashMap<PathBuf, usize>,
    output_keys: Option<HashSet<String>>,
    resolved: HashSet<usize>,
}

impl<'a> DynamicDependencies<'a> {
    fn new(plan: &'a BuildPlan, graph: &ActionGraph<'a>) -> Result<Self> {
        let mut reports = HashMap::<&Path, Vec<_>>::new();
        for (output, report) in &plan.dyndeps {
            let index = graph
                .producer(output)
                .filter(|&index| plan.actions[index].outputs.first() == Some(output))
                .ok_or_else(|| {
                    format!(
                        "{} has no consuming action for {}",
                        report.display(),
                        output.display()
                    )
                })?;
            reports.entry(report).or_default().push(index);
        }
        Ok(Self {
            reports,
            artifacts: HashMap::new(),
            producers: HashMap::new(),
            output_keys: None,
            resolved: HashSet::new(),
        })
    }

    fn resolve(
        &mut self,
        directory: &BuildDirectory,
        plan: &BuildPlan,
        graph: &ActionGraph<'_>,
        ready: &mut ReadyActions,
        index: usize,
    ) -> Result<Vec<usize>> {
        let action = &plan.actions[index];
        let Some(report) = plan.dyndeps.get(&action.outputs[0]) else {
            return Ok(Vec::new());
        };
        let mut loaded = Vec::new();
        if let Some(indices) = self.reports.remove(report.as_path()) {
            let file = directory.path().join(report);
            let mut rows = dyndep::parse(&std::fs::read_to_string(&file)?)
                .map_err(|error| format!("{}: {error}", file.display()))?;
            for producer in indices {
                let output = &plan.actions[producer].outputs[0];
                let artifacts = rows.remove(output).ok_or_else(|| {
                    format!(
                        "{}: missing dynamic dependency entry for {}",
                        report.display(),
                        output.display()
                    )
                })?;
                for path in &artifacts.outputs {
                    validate_artifact(path)?;
                    directory.checked(path)?;
                    if self.output_keys.is_none() {
                        let keys = plan
                            .files
                            .keys()
                            .chain(plan.actions.iter().flat_map(|action| &action.outputs))
                            .map(|path| ownership_key(path))
                            .collect::<Result<_>>()?;
                        self.output_keys = Some(keys);
                    }
                    if !self
                        .output_keys
                        .as_mut()
                        .unwrap()
                        .insert(ownership_key(path)?)
                    {
                        return Err(format!(
                            "{}: multiple producers for {}",
                            report.display(),
                            path.display()
                        )
                        .into());
                    }
                    self.producers.insert(path.clone(), producer);
                }
                self.artifacts.insert(producer, artifacts);
                loaded.push(producer);
            }
            if let Some(extra) = rows.keys().min() {
                return Err(format!(
                    "{}: unexpected dynamic dependency entry for {}",
                    report.display(),
                    extra.display()
                )
                .into());
            }
        }
        if self.resolved.insert(index) {
            let inputs = &self.artifacts[&index].inputs;
            for path in inputs {
                if graph.producer(path).is_none()
                    && graph.alias_inputs(path).is_none()
                    && !self.producers.contains_key(path)
                    && !plan.files.contains_key(path)
                    && (validate_artifact(path).is_ok() || !directory.path().join(path).is_file())
                {
                    return Err(format!(
                        "{}: {} needs discovered input {} which has no producer",
                        report.display(),
                        action.outputs[0].display(),
                        path.display()
                    )
                    .into());
                }
            }
            graph.add_dynamic_inputs(ready, index, inputs, &self.producers);
        }
        Ok(loaded)
    }

    fn artifacts(&self, index: usize) -> &DiscoveredArtifacts {
        self.artifacts.get(&index).unwrap_or(&NO_DISCOVERY)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
enum FileStamp {
    Local { modified: SystemTime, size: u64 },
    Remote { artifact: RemoteArtifact },
}

#[derive(Serialize, Deserialize)]
struct ActionRecord {
    command: [u8; 32],
    discovered: Vec<PathBuf>,
    inputs: Vec<Option<FileStamp>>,
    outputs: Vec<Option<FileStamp>>,
}

type Records = BTreeMap<PathBuf, ActionRecord>;

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct NativeState {
    records: Records,
    output_claims: BTreeMap<PathBuf, Vec<PathBuf>>,
}

impl NativeState {
    fn deferred(&self, path: &Path) -> Option<&RemoteArtifact> {
        match self.records.get(path)?.outputs.first()?.as_ref()? {
            FileStamp::Remote { artifact } => Some(artifact),
            FileStamp::Local { .. } => None,
        }
    }

    fn input_stamps<'a>(
        &self,
        directory: &Path,
        paths: impl IntoIterator<Item = &'a PathBuf>,
    ) -> Result<Vec<Option<FileStamp>>> {
        paths
            .into_iter()
            .map(|path| {
                if let Some(artifact) = self.deferred(path) {
                    return Ok(Some(FileStamp::Remote {
                        artifact: artifact.clone(),
                    }));
                }
                file_stamp(&directory.join(path))
            })
            .collect()
    }

    fn read(path: &Path) -> Result<Self> {
        match std::fs::read(path) {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes).unwrap_or_else(|error| {
                eprintln!(
                    "Forge: ignoring unreadable action state at {}: {error}",
                    path.display()
                );
                Self::default()
            })),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error.into()),
        }
    }

    fn prune(&mut self, plan: &BuildPlan, graph: &ActionGraph<'_>) -> Result<()> {
        self.records
            .retain(|path, _| graph.producer(path).is_some());
        self.output_claims
            .retain(|primary, _| plan.dyndeps.contains_key(primary));
        if !self.output_claims.is_empty() {
            let mut occupied: HashSet<_> = plan
                .files
                .keys()
                .chain(plan.actions.iter().flat_map(|action| &action.outputs))
                .map(|path| ownership_key(path))
                .collect::<Result<_>>()?;
            for outputs in self.output_claims.values_mut() {
                for output in std::mem::take(outputs) {
                    validate_artifact(&output)?;
                    if occupied.insert(ownership_key(&output)?) {
                        outputs.push(output);
                    }
                }
            }
            self.output_claims.retain(|_, paths| !paths.is_empty());
        }
        Ok(())
    }

    fn ownership<'a>(
        &self,
        plan: &'a BuildPlan,
        graph: &ActionGraph<'_>,
    ) -> Cow<'a, OutputOwnership> {
        if self.output_claims.is_empty() {
            return Cow::Borrowed(&plan.artifacts);
        }
        let mut ownership = plan.artifacts.clone();
        for (primary, outputs) in &self.output_claims {
            if let Some(index) = graph.producer(primary) {
                ownership
                    .entry(plan.actions[index].owner.clone())
                    .or_default()
                    .extend(outputs.iter().cloned());
            }
        }
        Cow::Owned(ownership)
    }

    fn update_claims(
        &mut self,
        plan: &BuildPlan,
        dynamic: &DynamicDependencies<'_>,
        loaded: Vec<usize>,
    ) -> Result<bool> {
        let mut changed = false;
        let mut current_owners = HashMap::new();
        for index in loaded {
            let primary = &plan.actions[index].outputs[0];
            let outputs = &dynamic.artifacts(index).outputs;
            if outputs.is_empty() {
                changed |= self.output_claims.remove(primary).is_some();
            } else {
                for output in outputs {
                    current_owners.insert(ownership_key(output)?, primary);
                }
                if self.output_claims.get(primary) != Some(outputs) {
                    self.output_claims.insert(primary.clone(), outputs.clone());
                    changed = true;
                }
            }
        }
        if !current_owners.is_empty() {
            for (primary, outputs) in &mut self.output_claims {
                for output in std::mem::take(outputs) {
                    if current_owners
                        .get(&ownership_key(&output)?)
                        .is_some_and(|owner| *owner != primary)
                    {
                        changed = true;
                    } else {
                        outputs.push(output);
                    }
                }
            }
            self.output_claims.retain(|_, paths| !paths.is_empty());
        }
        Ok(changed)
    }
}

struct Completed {
    process: Output,
    record: Option<ActionRecord>,
}

struct Executed {
    process: Output,
    discovered: Vec<PathBuf>,
    deferred: Option<RemoteArtifact>,
}

impl Executed {
    fn local(process: Output, discovered: Vec<PathBuf>) -> Self {
        Self {
            process,
            discovered,
            deferred: None,
        }
    }
}

#[derive(Default)]
pub struct NativeOptions<'a> {
    pub jobs: Option<usize>,
    pub pools: JobPools,
    pub verbose: bool,
    pub cancellation: Option<&'a Cancellation>,
    pub remote: Option<RemoteConfig>,
}

#[derive(Clone, Copy)]
struct ActionContext<'a> {
    directory: &'a Path,
    tools: &'a Toolchain,
    cancellation: &'a Cancellation,
    remote: Option<&'a RemoteExecutor>,
}

struct CancelOnError<'a>(Option<&'a Cancellation>);

impl Drop for CancelOnError<'_> {
    fn drop(&mut self) {
        if let Some(cancellation) = self.0 {
            cancellation.request();
        }
    }
}

impl BuildDirectory {
    pub(super) fn recover_native_actions(&self) -> Result<()> {
        ActionJournal::recover(self)
    }

    #[tracing::instrument(name = "native.run", skip_all, fields(jobs = ?options.jobs))]
    pub fn build_native(
        &self,
        plan: &BuildPlan,
        tools: &Toolchain,
        targets: &[&str],
        options: NativeOptions<'_>,
    ) -> Result<bool> {
        let graph = ActionGraph::new(plan);
        let directory = native_path(self.path.clone());
        let state = self.checked(Path::new(STATE_FILE))?;
        let mut native = NativeState::read(&state)?;
        native.prune(plan, &graph)?;
        self.publish_owned_outputs(plan, &native.ownership(plan, &graph))?;
        self.publish_compilation_database(plan)?;

        let jobs = options
            .jobs
            .unwrap_or_else(|| std::thread::available_parallelism().map_or(1, |count| count.get()));
        let limits = [
            options.pools.compile.map_or(jobs, |limit| limit.get()),
            options.pools.link.map_or(jobs, |limit| limit.get()),
            jobs,
        ];
        let local_cancellation = Cancellation::default();
        let cancellation = options.cancellation.unwrap_or(&local_cancellation);
        let remote = options
            .remote
            .map(|config| RemoteExecutor::new(config, tools, &directory, plan, &graph))
            .transpose()?;
        let context = ActionContext {
            directory: &directory,
            tools,
            cancellation,
            remote: remote.as_ref(),
        };
        let config = remote.as_ref().map(RemoteExecutor::config);
        let products: HashSet<_> = config
            .is_some_and(|config| config.defer_outputs)
            .then(|| plan.targets.values().flatten().collect())
            .unwrap_or_default();
        let environment = environment_digest(&directory);
        let mut executed = 0;
        for attempt in 0..2 {
            let mut ready = graph.ready_selected(graph.selected_actions(targets));
            let mut dynamic = DynamicDependencies::new(plan, &graph)?;
            let mut journal = ActionJournal::new(self)?;
            let mut expired = HashSet::new();
            let success = std::thread::scope(|scope| -> Result<bool> {
                let mut cancel_on_error = CancelOnError(Some(cancellation));
                let (sender, receiver) = mpsc::channel();
                let mut busy = [0; 3];
                let mut running = 0;
                let mut failure = false;
                while !ready.is_empty() || running != 0 {
                    let mut deferred = Vec::new();
                    while !failure
                        && expired.is_empty()
                        && !cancellation.is_requested()
                        && running < jobs
                    {
                        let Some(index) = ready.take_ready() else {
                            break;
                        };
                        let action = &plan.actions[index];
                        let job_class = action.operation.job_class();
                        let class = pool(job_class);
                        if busy[class] == limits[class] {
                            deferred.push(index);
                            continue;
                        }
                        let loaded = dynamic.resolve(self, plan, &graph, &mut ready, index)?;
                        if native.update_claims(plan, &dynamic, loaded)? {
                            self.reconcile_ownership(
                                &native.ownership(plan, &graph),
                                None,
                                &HashSet::new(),
                            )?;
                        }
                        if !ready.is_ready(index) {
                            continue;
                        }
                        let artifacts = dynamic.artifacts(index);
                        let launcher = plan
                            .compiler_launcher
                            .as_ref()
                            .filter(|launcher| launcher.applies(action));
                        let output = &action.outputs[0];
                        let defer_output = config.is_some_and(|config| config.defer_outputs)
                            && !products.contains(output)
                            && artifacts.outputs.is_empty();
                        let command = command_digest(
                            action,
                            artifacts,
                            launcher,
                            tools.family,
                            &environment,
                            config,
                            defer_output,
                        );
                        let declared = graph
                            .content_inputs(index)
                            .chain(launcher.map(|launcher| &launcher.path))
                            .chain(action.program.is_absolute().then_some(&action.program));
                        let discovered = artifacts
                            .inputs
                            .iter()
                            .filter(|path| graph.alias_inputs(path).is_none());
                        let input_stamps = || -> Result<_> {
                            let mut inputs = native.input_stamps(&directory, declared.clone())?;
                            inputs.extend(native.input_stamps(&directory, discovered.clone())?);
                            Ok(inputs)
                        };
                        let outputs = action.outputs.iter().chain(&artifacts.outputs);
                        let current = if defer_output {
                            native.input_stamps(&directory, outputs)?
                        } else {
                            file_stamps(&directory, outputs)?
                        };
                        if let Some(previous) = native.records.get(output)
                            && previous.command == command
                            && current.iter().all(Option::is_some)
                            && current == previous.outputs
                        {
                            let mut inputs = input_stamps()?;
                            inputs.extend(
                                native.input_stamps(&directory, previous.discovered.iter())?,
                            );
                            if inputs.iter().all(Option::is_some) && inputs == previous.inputs {
                                ready.finish(index);
                                continue;
                            }
                        }
                        let inputs = input_stamps()?;
                        let deferred_input = |path: &PathBuf| {
                            let artifact = native.deferred(path)?.clone();
                            let producer = &plan.actions[graph.producer(path)?];
                            Some((path.clone(), DeferredInput { artifact, producer }))
                        };
                        let mut remote_inputs = declared
                            .filter_map(deferred_input)
                            .collect::<HashMap<_, _>>();
                        remote_inputs.extend(discovered.filter_map(deferred_input));
                        executed += 1;
                        print_progress(executed, job_class, action);
                        if options.verbose {
                            println!(
                                "  {:?} {:?}",
                                action.program,
                                action.arguments.iter().collect::<Vec<_>>()
                            );
                        }
                        busy[class] += 1;
                        running += 1;
                        let sender = sender.clone();
                        let additional_outputs = artifacts.outputs.clone();
                        journal.start(
                            PendingAction {
                                outputs: action.outputs.clone(),
                                stages_primary: stages_product(action, tools.family),
                                additional_outputs: additional_outputs.clone(),
                                depfile: action
                                    .operation
                                    .dependency_discovery(tools.family)
                                    .depfile(output),
                            },
                            &mut native,
                        )?;
                        scope.spawn(move || {
                            let completed =
                                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                    execute_action(
                                        context,
                                        action,
                                        launcher,
                                        command,
                                        inputs,
                                        &additional_outputs,
                                        &remote_inputs,
                                        defer_output,
                                    )
                                }))
                                .unwrap_or_else(|_| Err("native action worker panicked".into()));
                            let _ = sender.send((index, class, completed));
                        });
                    }
                    ready.defer(deferred.into_iter().rev());
                    if running == 0 {
                        if failure
                            || !expired.is_empty()
                            || cancellation.is_requested()
                            || ready.is_empty()
                        {
                            break;
                        }
                        if let Some(index) = ready.first_blocked() {
                            return Err(format!(
                                "native action dependency cycle at {}",
                                plan.actions[index].outputs[0].display()
                            )
                            .into());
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
                                journal.finish(
                                    &action.outputs[0],
                                    completed.record,
                                    &mut native,
                                )?;
                                ready.finish(index);
                            } else if !cancellation.is_requested() {
                                eprintln!(
                                    "Forge: {} {} failed with {}",
                                    action.owner, action.description, completed.process.status
                                );
                                failure = true;
                            }
                        }
                        Err(error) if attempt == 0 && error.is::<ExpiredArtifacts>() => {
                            expired.extend(error.downcast::<ExpiredArtifacts>().unwrap().0);
                        }
                        Err(error) if !cancellation.is_requested() => {
                            eprintln!("Forge: {} {}: {error}", action.owner, action.description);
                            failure = true;
                        }
                        Err(_) => {}
                    }
                }
                cancel_on_error.0 = None;
                Ok(!failure && !cancellation.is_requested())
            });
            if !expired.is_empty() && matches!(success, Ok(true)) {
                println!(
                    "Forge: rebuilding {} expired remote artifacts.",
                    expired.len()
                );
                for path in expired {
                    native.records.remove(&path);
                }
                journal.commit(self, &state, &native)?;
                continue;
            }
            journal.commit(self, &state, &native)?;
            let success = success?;
            if executed == 0 && success {
                println!("Forge: no work to do.");
            }
            return Ok(success);
        }
        unreachable!("the second attempt cannot retry")
    }
}

fn execute_action(
    context: ActionContext<'_>,
    action: &Action,
    launcher: Option<&CompilerLauncher>,
    command: [u8; 32],
    mut inputs: Vec<Option<FileStamp>>,
    additional_outputs: &[PathBuf],
    remote_inputs: &HashMap<PathBuf, DeferredInput<'_>>,
    defer_output: bool,
) -> Result<Completed> {
    let started = SystemTime::now();
    let Executed {
        process,
        discovered,
        deferred,
    } = run_action(
        context,
        action,
        launcher,
        additional_outputs,
        remote_inputs,
        defer_output,
    )?;
    let directory = context.directory;
    if !process.status.success() {
        return Ok(Completed {
            process,
            record: None,
        });
    }
    let paths = action.outputs.iter().chain(additional_outputs);
    let mut outputs = file_stamps(directory, paths.clone())?;
    if let Some(artifact) = deferred {
        outputs[0] = Some(FileStamp::Remote { artifact });
    }
    for (path, stamp) in paths.zip(&outputs) {
        if stamp.is_none() {
            return Err(format!("did not produce {}", path.display()).into());
        }
    }
    let stamps = file_stamps(directory, &discovered)?;
    // A dependency edited during compilation may have changed after the tool read it.
    let stable = stamps.iter().flatten().all(|stamp| match stamp {
        FileStamp::Local { modified, .. } => *modified <= started,
        FileStamp::Remote { .. } => true,
    });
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

fn print_progress(executed: usize, class: JobClass, action: &Action) {
    let color = match class {
        JobClass::Compile => AnsiColor::Cyan,
        JobClass::Link => AnsiColor::Green,
        JobClass::Other => AnsiColor::Yellow,
    };
    let style = Style::new().fg_color(Some(color.into()));
    anstream::println!(
        "[{executed}] {style}{:<8}{style:#}  {}  {}",
        action.operation.label(),
        action.owner,
        action.description
    );
}

fn stages_product(action: &Action, family: Family) -> bool {
    if family != Family::Unix {
        return false;
    }
    action.operation == Operation::Archive
        || (cfg!(target_os = "linux")
            && action.operation == Operation::Link
            && action.outputs.len() == 1
            && action.arguments.iter().any(|arg| arg == "-shared"))
}

fn file_stamps<'a>(
    directory: &Path,
    files: impl IntoIterator<Item = &'a PathBuf>,
) -> Result<Vec<Option<FileStamp>>> {
    files
        .into_iter()
        .map(|file| file_stamp(&directory.join(file)))
        .collect()
}

fn file_stamp(path: &Path) -> Result<Option<FileStamp>> {
    match std::fs::metadata(path) {
        Ok(metadata) => Ok(Some(FileStamp::Local {
            modified: metadata.modified()?,
            size: metadata.len(),
        })),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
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
    artifacts: &DiscoveredArtifacts,
    launcher: Option<&CompilerLauncher>,
    family: Family,
    environment: &[u8; 32],
    remote_config: Option<&RemoteConfig>,
    defer_output: bool,
) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update(b"forge-native-command-v1");
    hash.update(environment);
    if let Some(config) = remote_config {
        for setting in [&config.endpoint, &config.instance, &config.toolchain] {
            hash_value(&mut hash, setting.as_bytes());
        }
        hash.update([u8::from(config.defer_outputs), u8::from(defer_output)]);
        if config.restricted {
            hash.update(b"restricted-reapi-pool");
        }
        if family == Family::Msvc && matches!(action.operation, Operation::C | Operation::Cxx) {
            hash.update(b"local-codeview-v1");
        }
    }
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
    for paths in [
        &action.inputs,
        &action.implicit,
        &action.outputs,
        &artifacts.inputs,
        &artifacts.outputs,
    ] {
        hash.update(paths.len().to_le_bytes());
        for file in paths {
            hash_value(&mut hash, file.as_os_str().as_encoded_bytes());
        }
    }
    hash.finalize().into()
}

#[tracing::instrument(name = "native.action", skip_all, fields(target = %action.owner, operation = action.operation.label()))]
fn run_action(
    context: ActionContext<'_>,
    action: &Action,
    launcher: Option<&CompilerLauncher>,
    additional_outputs: &[PathBuf],
    remote_inputs: &HashMap<PathBuf, DeferredInput<'_>>,
    defer_output: bool,
) -> Result<Executed> {
    let ActionContext {
        directory,
        tools,
        cancellation,
        remote,
    } = context;
    if cancellation.is_requested() {
        return Err(std::io::Error::from(ErrorKind::Interrupted).into());
    }
    let mut command = tools.command(launcher.map_or(&action.program, |launcher| &launcher.path));
    command.current_dir(directory);
    if launcher.is_some() {
        command.arg(&action.program);
    }
    let primary = directory.join(&action.outputs[0]);
    for path in action.outputs.iter().chain(additional_outputs) {
        std::fs::create_dir_all(
            directory
                .join(path)
                .parent()
                .expect("validated output path"),
        )?;
    }
    if let Some(remote) = remote {
        if additional_outputs.is_empty()
            && let Some(result) = remote.archive(context, action, remote_inputs)?
        {
            return Ok(result);
        }
        remote.materialize_inputs(context, remote_inputs)?;
        if launcher.is_none()
            && additional_outputs.is_empty()
            && let Some(result) = remote.compile(context, action, defer_output)?
        {
            return Ok(result);
        }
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
    let temporary = stages_product(action, tools.family)
        .then(|| tempfile::tempdir_in(primary.parent().unwrap()))
        .transpose()?;
    let staged = temporary
        .as_ref()
        .map(|temporary| temporary.path().join("product"));
    let archive = staged.is_some() && action.operation == Operation::Archive;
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
        response.write_all(&super::execution::response_bytes(arguments, tools.family))?;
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
    let mut output = if launcher.is_some_and(CompilerLauncher::uses_external_server) {
        // An existing sccache server can still write outputs after its client is killed.
        cancellation.output_from_external_server(command)?
    } else {
        cancellation.output(command, primary.parent().unwrap(), Environment::Inherit)?
    };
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
    Ok(Executed::local(output, discovered))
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
