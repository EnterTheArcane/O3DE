// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::{BTreeMap, BTreeSet, btree_map::Entry};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, LazyLock, OnceLock};
use std::time::{Duration, Instant};

use pkl::lexer::{StringPart, Token, TokenKind, lex_named};
use pkl::value::{ObjectMap, Value as PklValue};
use pkl::{EvalCapabilities, Evaluator, PreparedModule};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::Result;
use crate::files::{FileList, FileSelection};
use crate::launcher::GemLoading;
use crate::model::{
    Compatibility, CompileDefinition, GemProducts, Kind, Sources, Target, Visibility,
    definition_arguments,
};
use crate::ninja::{Configuration, digest, write_changed};
use crate::packages::SourcePipeline;
use crate::toolchain::{Architecture, ToolchainInfo};

const SCHEMA: &str = include_str!("schema.pkl");
const BUILD_INPUT: &str = "__forge_build_input";
const MAX_DEFINITION_BYTES: u64 = 1024 * 1024;
const WORKER_MEMORY_BYTES: usize = 512 * 1024 * 1024;
const EVALUATION_TIMEOUT: Duration = Duration::from_secs(10);
static SCHEMA_NAMES: LazyLock<BTreeMap<String, TokenKind>> = LazyLock::new(|| {
    let tokens = lex_named(SCHEMA, "Forge schema").expect("Forge schema must tokenize");
    tokens
        .windows(2)
        .filter_map(|pair| match (&pair[0].kind, &pair[1].kind) {
            (
                TokenKind::KwClass
                | TokenKind::KwTypeAlias
                | TokenKind::KwFunction
                | TokenKind::KwConst,
                TokenKind::Ident(name),
            ) => Some((name.clone(), pair[0].kind.clone())),
            _ => None,
        })
        .collect()
});

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum LinuxWindowManager {
    #[default]
    Xcb,
    Wayland,
    Both,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct PlatformInfo<'a> {
    pub platform: &'a str,
    pub architecture: Architecture,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub android_api: Option<u32>,
    #[serde(default)]
    pub environment: Option<String>,
    #[serde(default)]
    pub linux_window_manager: LinuxWindowManager,
    #[serde(default)]
    pub direct3d12_available: bool,
}

impl<'a> PlatformInfo<'a> {
    pub const fn new(platform: &'a str, architecture: Architecture) -> Self {
        Self {
            platform,
            architecture,
            android_api: None,
            environment: None,
            linux_window_manager: LinuxWindowManager::Xcb,
            direct3d12_available: false,
        }
    }

    fn traits(&self) -> [(&'static str, bool); 9] {
        let platform = self.platform;
        let linux = platform == "Linux";
        [
            ("desktop", matches!(platform, "Windows" | "Linux" | "Mac")),
            ("mobile", matches!(platform, "Android" | "iOS")),
            ("console", matches!(platform, "Jasper" | "Provo" | "Salem")),
            (
                "unix",
                matches!(platform, "Linux" | "Mac" | "Android" | "iOS"),
            ),
            (
                "posix",
                matches!(platform, "Linux" | "Mac" | "Android" | "iOS"),
            ),
            ("apple", matches!(platform, "Mac" | "iOS")),
            (
                "direct3d12",
                platform == "Windows" && self.direct3d12_available,
            ),
            (
                "xcb",
                linux && !matches!(self.linux_window_manager, LinuxWindowManager::Wayland),
            ),
            (
                "wayland",
                linux && !matches!(self.linux_window_manager, LinuxWindowManager::Xcb),
            ),
        ]
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct BuildContext<'a> {
    #[serde(borrow)]
    pub host: PlatformInfo<'a>,
    #[serde(borrow)]
    pub target: PlatformInfo<'a>,
    #[serde(default)]
    pub toolchain: ToolchainInfo,
    pub configuration: &'a str,
    pub monolithic: bool,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub features: BTreeSet<String>,
    #[serde(default)]
    pub engine_build_version: i64,
}

impl BuildContext<'_> {
    pub fn cross_compiling(&self) -> bool {
        self.host.platform != self.target.platform
            || self.host.architecture != self.target.architecture
            || self
                .host
                .environment
                .as_ref()
                .zip(self.target.environment.as_ref())
                .is_some_and(|(host, target)| host != target)
    }
}

#[derive(Deserialize, Serialize)]
pub struct Declarations {
    pub targets: BTreeMap<String, Declaration>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) pytests: BTreeMap<String, PytestDeclaration>,
    pub(crate) gem: Option<GemProducts>,
    pub(crate) gem_loading: BTreeMap<String, GemLoading>,
}

#[derive(Deserialize, Serialize)]
pub(crate) struct PytestDeclaration {
    pub(crate) test: crate::testing::Pytest,
    pub(crate) compatibility: Compatibility,
}

#[derive(Deserialize, Serialize)]
pub struct Declaration {
    pub target: Target,
    pub extension: bool,
    pub compatibility: Compatibility,
    pub source: Option<SourcePipeline>,
    pub automatic_linkage: bool,
}

#[derive(Default)]
pub struct Session {
    worker: Option<Worker>,
    sources: Option<BTreeMap<PathBuf, RecipeSource>>,
}

impl Session {
    pub fn for_variants() -> Self {
        Self {
            worker: None,
            sources: Some(BTreeMap::new()),
        }
    }

    #[tracing::instrument(name = "pkl.load", level = "debug", skip_all, fields(path = %path.display()))]
    pub fn load(
        &mut self,
        path: &Path,
        context: &BuildContext<'_>,
        cache: Option<&Path>,
    ) -> Result<Declarations> {
        let multiple_variants = self.sources.is_some();
        let transient;
        let source = if let Some(sources) = &mut self.sources {
            match sources.entry(path.to_owned()) {
                Entry::Occupied(entry) => entry.into_mut(),
                Entry::Vacant(entry) => entry.insert(read_definition(path)?),
            }
        } else {
            transient = read_definition(path)?;
            &transient
        };
        let lookup = tracing::trace_span!("pkl.cache_lookup").entered();
        let cache_file = cache
            .map(|root| {
                let context = source.axes.cache_context(context);
                let mut key = b"forge-frontend-20\0pkl-a04dce9c\0".to_vec();
                key.extend_from_slice(SCHEMA.as_bytes());
                serde_json::to_writer(&mut key, &context)?;
                key.extend_from_slice(path.as_os_str().as_encoded_bytes());
                key.push(0);
                key.extend_from_slice(source.contents.as_bytes());
                Ok::<_, serde_json::Error>(root.join(format!("{}.json", digest(&key))))
            })
            .transpose()?;
        if let Some(path) = &cache_file
            && let Ok(bytes) = fs::read(path)
            && let Ok(value) = serde_json::from_slice(&bytes)
        {
            tracing::trace!("Pkl definition cache hit");
            return Ok(value);
        }
        drop(lookup);

        // A variant-independent result can serve the remaining IDE variants from the definition cache.
        let retain_prepared =
            multiple_variants && (cache.is_none() || source.axes.varies_between_ide_variants());
        if self.worker.is_none() {
            self.worker = Some(Worker::start()?);
        }
        let evaluated = tracing::debug_span!("pkl.evaluate_worker").in_scope(|| {
            self.worker
                .as_ref()
                .unwrap()
                .evaluate(path, &source.contents, context, retain_prepared)
        });
        if evaluated.is_err() {
            self.worker = None;
        }
        let declarations = evaluated?;
        if let Some(cache_file) = cache_file
            && fs::create_dir_all(cache_file.parent().unwrap()).is_ok()
        {
            // A shared cache entry can be temporarily locked by another configure.
            let _ = write_changed(&cache_file, &serde_json::to_vec(&declarations)?);
        }
        Ok(declarations)
    }
}

struct RecipeSource {
    contents: String,
    axes: ContextAxes,
}

/// Keep each package on the same evaluator across variants so its parse tree stays reusable.
pub(crate) fn load_batches(
    sessions: &mut [Session],
    packages: &[PathBuf],
    context: &BuildContext<'_>,
    cache: Option<&Path>,
) -> Vec<Vec<Result<Declarations>>> {
    if sessions.len() < 2 {
        return Vec::new();
    }
    let batch_size = packages.len().div_ceil(sessions.len());
    let parent = tracing::Span::current();
    std::thread::scope(|scope| {
        let tasks: Vec<_> = packages
            .chunks(batch_size)
            .zip(sessions)
            .map(|(batch, session)| {
                let span = tracing::debug_span!(parent: &parent, "pkl.definition_batch", definitions = batch.len());
                scope.spawn(move || {
                    let _batch = span.entered();
                    let mut results = Vec::with_capacity(batch.len());
                    for path in batch {
                        let declaration = session.load(path, context, cache);
                        let failed = declaration.is_err();
                        results.push(declaration);
                        if failed {
                            break;
                        }
                    }
                    results
                })
            })
            .collect();
        tasks
            .into_iter()
            .map(|task| task.join().expect("definition worker panicked"))
            .collect()
    })
}

#[derive(Default)]
struct ContextAxes {
    configuration: bool,
    architecture: bool,
    features: bool,
    toolchain: bool,
}

impl ContextAxes {
    const ALL: Self = Self {
        configuration: true,
        architecture: true,
        features: true,
        toolchain: true,
    };

    fn varies_between_ide_variants(&self) -> bool {
        self.configuration || self.architecture || self.features || self.toolchain
    }

    fn for_source(source: &str, path: &Path) -> Self {
        let source = source.strip_prefix('\u{feff}').unwrap_or(source);
        let mut axes = Self::default();
        if let Ok(tokens) = lex_named(source, &path.display().to_string())
            && axes.observe(&tokens).is_some()
        {
            return axes;
        }
        Self::ALL
    }

    // Only direct reads from the lexical build binding can omit a variant axis.
    fn observe(&mut self, tokens: &[Token]) -> Option<()> {
        for (index, token) in tokens.iter().enumerate() {
            match &token.kind {
                TokenKind::KwThis | TokenKind::KwSuper | TokenKind::KwModule => return None,
                TokenKind::Ident(name)
                    if matches!(
                        name.as_str(),
                        "this"
                            | "super"
                            | "module"
                            | "outer"
                            | "getProperty"
                            | "getPropertyOrNull"
                            | "hasProperty"
                    ) =>
                {
                    return None;
                }
                TokenKind::InterpolatedString(parts) => {
                    for part in parts {
                        if let StringPart::Tokens(tokens) = part {
                            self.observe(tokens)?;
                        }
                    }
                }
                TokenKind::Ident(name) if name == "build" => {
                    let member = |offset: usize| match (
                        &tokens.get(index + offset)?.kind,
                        &tokens.get(index + offset + 1)?.kind,
                    ) {
                        (TokenKind::Dot, TokenKind::Ident(name)) => Some(name.as_str()),
                        _ => None,
                    };
                    match member(1)? {
                        "configuration" => self.configuration = true,
                        "cross_compiling" => self.architecture = true,
                        "features" => self.features = true,
                        "target" => {
                            if !matches!(member(3), Some("platform" | "traits")) {
                                self.architecture = true;
                            }
                        }
                        "toolchain" => self.toolchain = true,
                        "host" | "monolithic" | "engine_build_version" => {}
                        _ => return None,
                    }
                }
                _ => {}
            }
        }
        Some(())
    }

    fn cache_context<'a>(&self, context: &BuildContext<'a>) -> BuildContext<'a> {
        let mut key = context.clone();
        if !self.configuration
            && Configuration::ALL
                .iter()
                .any(|configuration| configuration.name() == key.configuration)
        {
            key.configuration = Configuration::Profile.name();
        }
        if !self.architecture {
            key.target.architecture = Architecture::X64;
        }
        if !self.features {
            key.features.clear();
        }
        key
    }
}

fn read_source(path: &Path) -> Result<String> {
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(MAX_DEFINITION_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_DEFINITION_BYTES {
        return Err(format!("{}: definition exceeds 1 MiB", path.display()).into());
    }
    Ok(String::from_utf8(bytes)?)
}

#[tracing::instrument(name = "pkl.read_source", level = "trace", skip_all)]
fn read_definition(path: &Path) -> Result<RecipeSource> {
    let contents = read_source(path)?;
    let axes = ContextAxes::for_source(&contents, path);
    Ok(RecipeSource { contents, axes })
}

#[derive(Serialize, Deserialize)]
struct Evaluation<'a> {
    path: PathBuf,
    #[serde(borrow)]
    context: Option<BuildContext<'a>>,
    source: std::borrow::Cow<'a, str>,
    #[serde(default)]
    retain_prepared: bool,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct WorkspaceSettings {
    pub project: Option<PathBuf>,
    pub build: WorkspaceBuildSettings,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct WorkspaceBuildSettings {
    pub configuration: Option<Configuration>,
    pub features: BTreeSet<String>,
}

#[tracing::instrument(name = "workspace.settings", level = "debug", skip_all)]
pub fn workspace_settings(root: &Path) -> Result<WorkspaceSettings> {
    let path = root.join(crate::discovery::WORKSPACE_CONFIG);
    let source = read_source(&path).map_err(|error| format!("{}: {error}", path.display()))?;
    let source = source.strip_prefix('\u{feff}').unwrap_or(&source);
    if source.trim().is_empty() {
        return Ok(WorkspaceSettings::default());
    }
    Worker::start()?.request(Evaluation {
        path,
        source: source.into(),
        context: None,
        retain_prepared: false,
    })
}

static WORKER_TRACE: OnceLock<PathBuf> = OnceLock::new();

#[doc(hidden)]
pub fn trace_workers(path: PathBuf) {
    WORKER_TRACE.get_or_init(|| path);
}

struct Worker {
    child: Child,
    requests: Option<Sender<Vec<u8>>>,
    responses: Receiver<Result<Vec<u8>>>,
    tracing: bool,
}

impl Worker {
    #[tracing::instrument(name = "pkl.start_worker", skip_all)]
    fn start() -> Result<Self> {
        // Keep the evaluator on the running image if a rebuild replaces Forge on disk.
        #[cfg(target_os = "linux")]
        let executable = Path::new("/proc/self/exe");
        #[cfg(not(target_os = "linux"))]
        let executable = std::env::current_exe()?;
        let mut command = Command::new(executable.as_os_str());
        let trace = WORKER_TRACE.get();
        if let Some(path) = trace {
            static SEQUENCE: AtomicUsize = AtomicUsize::new(0);
            let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let mut trace = std::ffi::OsString::from("--trace=");
            trace.push(path);
            trace.push(format!(".pkl-{}-{sequence}.json", std::process::id()));
            command.arg(trace);
        }
        let mut child = command
            .arg("internal-evaluate")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|error| {
                format!(
                    "could not start evaluator {}: {error}",
                    executable.display()
                )
            })?;
        let mut input = child.stdin.take().unwrap();
        let mut output = BufReader::new(child.stdout.take().unwrap());
        let (requests, pending) = mpsc::channel::<Vec<u8>>();
        let (replies, responses) = mpsc::channel();
        std::thread::spawn(move || {
            for request in pending {
                let result = (|| -> Result<Vec<u8>> {
                    input.write_all(&request)?;
                    input.write_all(b"\n")?;
                    let mut line = Vec::new();
                    output
                        .by_ref()
                        .take(32 * MAX_DEFINITION_BYTES)
                        .read_until(b'\n', &mut line)?;
                    if line.last() != Some(&b'\n') {
                        return Err("evaluator stopped or exceeded its response limit".into());
                    }
                    Ok(line)
                })();
                let failed = result.is_err();
                if replies.send(result).is_err() || failed {
                    break;
                }
            }
        });
        Ok(Self {
            child,
            requests: Some(requests),
            responses,
            tracing: trace.is_some(),
        })
    }

    fn evaluate(
        &self,
        path: &Path,
        source: &str,
        context: &BuildContext<'_>,
        retain_prepared: bool,
    ) -> Result<Declarations> {
        self.request(Evaluation {
            path: path.into(),
            context: Some(context.clone()),
            source: source.into(),
            retain_prepared,
        })
    }

    fn request<T: serde::de::DeserializeOwned>(&self, request: Evaluation<'_>) -> Result<T> {
        self.requests
            .as_ref()
            .unwrap()
            .send(serde_json::to_vec(&request)?)?;
        let response = self
            .receive()
            .map_err(|error| format!("{}: evaluator response: {error}", request.path.display()))?;
        let result: std::result::Result<T, String> = serde_json::from_slice(&response)?;
        result.map_err(Into::into)
    }

    #[cfg(not(target_os = "macos"))]
    fn receive(&self) -> Result<Vec<u8>> {
        self.responses.recv_timeout(EVALUATION_TIMEOUT)?
    }

    #[cfg(target_os = "macos")]
    fn receive(&self) -> Result<Vec<u8>> {
        use std::sync::mpsc::RecvTimeoutError;

        // shortcut: poll the kernel's peak footprint because Darwin can reserve more virtual address space than the memory budget at startup.
        let deadline = Instant::now() + EVALUATION_TIMEOUT;
        loop {
            let waiting = deadline.saturating_duration_since(Instant::now());
            match self
                .responses
                .recv_timeout(waiting.min(Duration::from_millis(50)))
            {
                Ok(response) => {
                    let response = response?;
                    self.check_memory()?;
                    return Ok(response);
                }
                Err(RecvTimeoutError::Timeout) if Instant::now() < deadline => {
                    self.check_memory()?
                }
                Err(error) => return Err(error.into()),
            }
        }
    }

    #[cfg(target_os = "macos")]
    fn check_memory(&self) -> Result<()> {
        let mut usage = std::mem::MaybeUninit::<libc::rusage_info_v4>::uninit();
        // RUSAGE_INFO_V4 writes the matching structure for the evaluator child.
        let result = unsafe {
            libc::proc_pid_rusage(
                self.child.id().try_into()?,
                libc::RUSAGE_INFO_V4,
                usage.as_mut_ptr().cast(),
            )
        };
        if result != 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        if unsafe { usage.assume_init() }.ri_lifetime_max_phys_footprint
            > WORKER_MEMORY_BYTES as u64
        {
            return Err("evaluator exceeded 512 MiB of physical memory".into());
        }
        Ok(())
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        if self.tracing {
            // Close stdin so the child can exit and flush its trace.
            drop(self.requests.take());
            let deadline = Instant::now() + Duration::from_secs(1);
            while Instant::now() < deadline {
                match self.child.try_wait() {
                    Ok(Some(_)) => return,
                    Ok(None) => std::thread::sleep(Duration::from_millis(5)),
                    Err(_) => break,
                }
            }
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[doc(hidden)]
pub fn worker() -> Result<()> {
    #[cfg(not(target_os = "macos"))]
    limit_worker()?;
    let mut input = std::io::stdin().lock();
    let mut output = std::io::stdout().lock();
    let mut buffer = Vec::new();
    let mut evaluator = configured_evaluator();
    let mut recipes = BTreeMap::<PathBuf, (String, PreparedRecipe)>::new();
    loop {
        buffer.clear();
        if input
            .by_ref()
            .take(8 * MAX_DEFINITION_BYTES)
            .read_until(b'\n', &mut buffer)?
            == 0
        {
            return Ok(());
        }
        if buffer.last() != Some(&b'\n') {
            return Err("evaluator request exceeds its size limit".into());
        }
        let entry: Evaluation<'_> = serde_json::from_slice(&buffer)?;
        let Some(context) = entry.context else {
            let result = evaluate_workspace_settings(&mut evaluator, &entry.path, &entry.source)
                .map_err(|error| format!("{}: {error}", entry.path.display()));
            serde_json::to_writer(&mut output, &result)?;
            output.write_all(b"\n")?;
            output.flush()?;
            continue;
        };
        let result = (|| -> Result<Declarations> {
            let transient;
            let recipe = if entry.retain_prepared {
                if recipes
                    .get(&entry.path)
                    .is_none_or(|(source, _)| source != entry.source.as_ref())
                {
                    let recipe = PreparedRecipe::parse(&entry.path, &entry.source)?;
                    recipes.insert(entry.path.clone(), (entry.source.into_owned(), recipe));
                }
                &recipes[&entry.path].1
            } else {
                transient = PreparedRecipe::parse(&entry.path, &entry.source)?;
                &transient
            };
            evaluate_with(&mut evaluator, &entry.path, recipe, &context)
        })()
        .map_err(|error| error.to_string());
        serde_json::to_writer(&mut output, &result)?;
        output.write_all(b"\n")?;
        output.flush()?;
    }
}

#[cfg(windows)]
fn limit_worker() -> Result<()> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_PROCESS_MEMORY,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject,
    };
    use windows::Win32::System::Threading::GetCurrentProcess;
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_PROCESS_MEMORY;
    limits.ProcessMemoryLimit = WORKER_MEMORY_BYTES;
    // The limits apply to this process before it receives any definition bytes.
    unsafe {
        let job = CreateJobObjectW(None, None)?;
        let result = SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size_of_val(&limits) as u32,
        )
        .and_then(|()| AssignProcessToJobObject(job, GetCurrentProcess()));
        CloseHandle(job)?;
        result?;
    }
    Ok(())
}

#[cfg(all(unix, not(target_os = "macos")))]
fn limit_worker() -> Result<()> {
    let mut limits = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // Honor a stricter limit inherited from the parent process.
    unsafe {
        if libc::getrlimit(libc::RLIMIT_AS, &mut limits) != 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        limits.rlim_cur = limits.rlim_cur.min(WORKER_MEMORY_BYTES as libc::rlim_t);
        if libc::setrlimit(libc::RLIMIT_AS, &limits) != 0 {
            return Err(std::io::Error::last_os_error().into());
        }
    }
    Ok(())
}

pub fn evaluate(path: &Path, source: &str, context: &BuildContext<'_>) -> Result<Declarations> {
    let recipe = PreparedRecipe::parse(path, source)?;
    evaluate_with(&mut configured_evaluator(), path, &recipe, context)
}

fn evaluate_workspace_settings(
    evaluator: &mut Evaluator,
    path: &Path,
    source: &str,
) -> Result<WorkspaceSettings> {
    validate_tokens(path, &lex_named(source, &path.display().to_string())?)?;
    let settings: WorkspaceSettings = serde_json::from_value(
        evaluator
            .eval_source(source, &crate::ninja::native_path(path.into()))?
            .try_to_json()?,
    )?;
    if settings
        .project
        .as_ref()
        .is_some_and(|path| path.as_os_str().is_empty())
    {
        return Err("project must be a path or registered project name".into());
    }
    for feature in &settings.build.features {
        if feature.is_empty() || pkl_string(feature).is_err() {
            return Err(format!("invalid build feature {feature:?}").into());
        }
    }
    Ok(settings)
}

fn configured_evaluator() -> Evaluator {
    let mut evaluator = Evaluator::with_capabilities(NoIo);
    // The entry module has a file URI; NoIo still denies opening any file.
    evaluator.set_allowed_modules(vec!["file:.*".into()]);
    evaluator.set_allowed_resources(Vec::new());
    evaluator.set_offline(true);
    evaluator.set_max_depth(100);
    evaluator
}

fn pkl_map(members: impl IntoIterator<Item = (&'static str, PklValue)>) -> PklValue {
    let members = members
        .into_iter()
        .map(|(key, value)| (key.into(), value))
        .collect();
    PklValue::Object(Arc::new(members), None)
}

fn build_inputs(context: &BuildContext<'_>) -> Result<ObjectMap> {
    let platform = |info: &PlatformInfo<'_>| -> Result<PklValue> {
        let traits = pkl_map(
            info.traits()
                .map(|(name, value)| (name, PklValue::Bool(value))),
        );
        Ok(pkl_map([
            ("platform", pkl_string(info.platform)?),
            ("architecture", pkl_string(info.architecture.name())?),
            (
                "android_api",
                info.android_api
                    .map(|api| PklValue::Int(api.into()))
                    .unwrap_or(PklValue::Null),
            ),
            ("traits", traits),
        ]))
    };
    let version = context
        .toolchain
        .compiler_version
        .as_deref()
        .map(pkl_string)
        .transpose()?
        .unwrap_or(PklValue::Null);
    let features = context
        .features
        .iter()
        .map(|name| pkl_string(name))
        .collect::<Result<Vec<_>>>()?;
    let input = pkl_map([
        ("host", platform(&context.host)?),
        ("target", platform(&context.target)?),
        (
            "toolchain",
            pkl_map([
                ("compiler", pkl_string(context.toolchain.compiler.name())?),
                ("compiler_version", version),
            ]),
        ),
        ("configuration", pkl_string(context.configuration)?),
        ("monolithic", PklValue::Bool(context.monolithic)),
        ("features", PklValue::List(features.into())),
        ("cross_compiling", PklValue::Bool(context.cross_compiling())),
        (
            "engine_build_version",
            PklValue::Int(context.engine_build_version),
        ),
    ]);
    Ok([(BUILD_INPUT.into(), input)].into_iter().collect())
}

struct PreparedRecipe {
    constructors: BTreeMap<String, String>,
    module: PreparedModule,
}

impl PreparedRecipe {
    #[tracing::instrument(name = "pkl.prepare_recipe", level = "debug", skip_all, fields(path = %path.display()))]
    fn parse(path: &Path, source: &str) -> Result<Self> {
        let source = source.strip_prefix('\u{feff}').unwrap_or(source);
        let name = path.display().to_string();
        let tokens = lex_named(source, &name)?;
        validate_tokens(path, &tokens)?;
        let constructors = constructors(path, &tokens)?;
        let module = PreparedModule::parse(&format!("{source}\n{SCHEMA}"), &name)?;
        Ok(Self {
            constructors,
            module,
        })
    }
}

#[tracing::instrument(name = "pkl.evaluate", skip_all, fields(path = %path.display()))]
fn evaluate_with(
    evaluator: &mut Evaluator,
    path: &Path,
    recipe: &PreparedRecipe,
    context: &BuildContext<'_>,
) -> Result<Declarations> {
    let inputs = build_inputs(context)?;
    let mut module = tracing::debug_span!("pkl.interpret").in_scope(|| {
        evaluator
            .eval_prepared(
                &recipe.module,
                &crate::ninja::native_path(path.into()),
                &inputs,
            )
            .and_then(|value| value.try_to_json())
            .map_err(|error| format!("{}: {error}", path.display()))
    })?;
    let mut targets = BTreeMap::new();
    let mut libraries = BTreeSet::new();
    let mut pytests = BTreeMap::new();
    let mut gem = None;
    let mut bindings = BTreeMap::new();
    for (name, constructor) in &recipe.constructors {
        let mut value = module
            .get_mut(name)
            .map(Value::take)
            .ok_or_else(|| format!("{}: {name} did not evaluate", path.display()))?;
        if constructor == "Gem" {
            if gem.is_some() {
                return Err(format!("{}: expected one Gem descriptor", path.display()).into());
            }
            gem = Some(
                gem_products(value)
                    .map_err(|error| format!("{}: {name}: {error}", path.display()))?,
            );
            continue;
        }
        if constructor == "GemLoading" {
            let (application, binding) = gem_loading(value)
                .map_err(|error| format!("{}: {name}: {error}", path.display()))?;
            if bindings.insert(application.clone(), binding).is_some() {
                return Err(
                    format!("{}: duplicate GemLoading for {application}", path.display()).into(),
                );
            }
            continue;
        }
        if constructor == "Pytest" {
            let declaration = || -> Result<_> {
                let fields = value.as_object_mut().ok_or("expected Pytest settings")?;
                let canonical = target_identity(fields)?;
                let compatibility = serde_json::from_value(
                    fields
                        .remove("compatibility")
                        .ok_or("missing compatibility settings")?,
                )?;
                let test: crate::testing::Pytest = serde_json::from_value(value)?;
                crate::ninja::validate_leaf(&test.suite)?;
                if test.timeout_seconds == 0 {
                    return Err("test suite must have a positive timeout".into());
                }
                Ok((
                    canonical,
                    PytestDeclaration {
                        test,
                        compatibility,
                    },
                ))
            };
            let (canonical, test) =
                declaration().map_err(|error| format!("{}: {name}: {error}", path.display()))?;
            if pytests.insert(canonical.clone(), test).is_some() {
                return Err(format!("{}: duplicate Pytest {canonical}", path.display()).into());
            }
            continue;
        }
        let source_groups = lower_target_settings(&mut value)
            .map_err(|error| format!("{}: {name}: {error}", path.display()))?;
        let fields = value
            .as_object_mut()
            .ok_or("target must evaluate to an object")?;
        let canonical = target_identity(fields)
            .map_err(|error| format!("{}: {name}: {error}", path.display()))?;
        let extension = constructor == "TargetExtension";
        let compatibility = serde_json::from_value(
            fields
                .remove("compatibility")
                .ok_or("missing compatibility settings")?,
        )
        .map_err(|error| format!("{}: {canonical}: {error}", path.display()))?;
        let source = fields
            .remove("source")
            .filter(|value| !value.is_null())
            .map(serde_json::from_value)
            .transpose()
            .map_err(|error| format!("{}: {canonical}: {error}", path.display()))?;
        let mut automatic_linkage = false;
        let kind = match constructor.as_str() {
            "Library" => {
                libraries.insert(canonical.clone());
                let linkage = fields
                    .remove("linkage")
                    .ok_or("library is missing linkage")?;
                automatic_linkage = linkage == "Automatic";
                if automatic_linkage {
                    Kind::Static
                } else {
                    serde_json::from_value(linkage)?
                }
            }
            "Application" => Kind::Executable,
            "ImportedLibrary"
                if fields.get("library_file").is_some_and(Value::is_string)
                    || fields
                        .get("static_archives")
                        .and_then(Value::as_array)
                        .is_some_and(|files| !files.is_empty()) =>
            {
                Kind::Imported
            }
            "ImportedLibrary" => Kind::Interface,
            "TargetExtension" => Kind::Static,
            _ => unreachable!(),
        };
        let mut target: Target = serde_json::from_value(value)
            .map_err(|error| format!("{}: {name}: {error}", path.display()))?;
        target.source_groups = source_groups;
        for role in target.asset_scan_gems_by_role.keys() {
            validate_role(role)
                .map_err(|error| format!("{}: {canonical}: {error}", path.display()))?;
        }
        if constructor == "ImportedLibrary" {
            if !target.static_archives.is_empty() {
                if target.library_file.is_some() {
                    return Err(
                        format!("{canonical}: choose library_file or static_archives").into(),
                    );
                }
                for path in &target.static_archives {
                    if !path
                        .extension()
                        .and_then(|ext| ext.to_str())
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("lib") || ext == "a")
                    {
                        return Err(format!(
                            "{canonical}: expected a static archive: {}",
                            path.display()
                        )
                        .into());
                    }
                }
            }
            if source.is_some() && target.installed_package.is_some() {
                return Err(format!("{canonical}: choose source or installed_package").into());
            }
            if source.is_none()
                && target.installed_package.is_none()
                && target.library_file.is_none()
                && target.static_archives.is_empty()
                && target.qt_tools_directory.is_none()
            {
                return Err(format!("{canonical}: imported library requires a source, installed package, library file or Qt tool directory").into());
            }
        }
        target.kind = kind;
        let previous = targets.insert(
            canonical.clone(),
            Declaration {
                target,
                extension,
                compatibility,
                source,
                automatic_linkage,
            },
        );
        if previous.is_some() {
            return Err(format!("{}: duplicate target {canonical}", path.display()).into());
        }
    }
    if let Some(gem) = &gem {
        for module in &gem.modules {
            if !libraries.contains(module) {
                return Err(format!(
                    "{}: Gem {} references {module}, which must be a Library declared in the same FORGE file",
                    path.display(),
                    gem.name
                ).into());
            }
        }
    }
    for application in bindings.keys() {
        if !targets
            .get(application)
            .is_some_and(|declaration| declaration.target.kind == Kind::Executable)
        {
            return Err(format!(
                "{}: GemLoading references {application}, which must be an Application declared in the same FORGE file",
                path.display()
            ).into());
        }
    }
    Ok(Declarations {
        targets,
        pytests,
        gem,
        gem_loading: bindings,
    })
}

#[derive(Deserialize)]
struct DefinitionBinding {
    name: String,
    raw: bool,
    replacement: Value,
}

fn lower_target_settings(target: &mut Value) -> Result<Vec<Sources>> {
    let fields = target.as_object_mut().ok_or("expected target settings")?;
    let scopes: Visibility<DefinitionBinding> = serde_json::from_value(
        fields
            .remove("compile_definition_scopes")
            .ok_or("missing compile definition scopes")?,
    )?;
    let definitions = Visibility {
        private: compile_definitions(scopes.private)?,
        public: compile_definitions(scopes.public)?,
        interface: compile_definitions(scopes.interface)?,
    };
    definition_arguments(definitions.own())?;
    definition_arguments(definitions.exported())?;
    fields.insert(
        "compile_definitions".into(),
        serde_json::to_value(definitions)?,
    );
    let entries: Vec<Value> =
        serde_json::from_value(fields.remove("sources").ok_or("missing sources")?)?;
    let mut groups = Vec::with_capacity(entries.len());
    for mut entry in entries {
        if entry.get("kind").and_then(Value::as_str) == Some("cxx") {
            let group = entry.as_object_mut().unwrap();
            let members = group
                .remove("compile_definition_members")
                .ok_or("missing CxxSources definitions")?;
            let definitions = compile_definitions(serde_json::from_value(members)?)?;
            definition_arguments(&definitions)?;
            group.insert(
                "compile_definitions".into(),
                serde_json::to_value(definitions)?,
            );
        }
        groups.push(serde_json::from_value(entry)?);
    }
    // A standalone script is a tracked action. Only scripts in sources feed compilation.
    if let Some(scripts) = fields
        .get_mut("python_scripts")
        .and_then(Value::as_array_mut)
    {
        for script in scripts {
            let fields = script.as_object_mut().ok_or("expected PythonScript")?;
            fields.remove("kind");
        }
    }
    let mut selections = BTreeMap::new();
    for &(list, path) in FileList::FIELDS {
        let Some(mut value) = fields.get_mut(path[0]) else {
            continue;
        };
        if let Some(&nested) = path.get(1) {
            let Some(member) = value.get_mut(nested) else {
                continue;
            };
            value = member;
        }
        if value
            .as_array()
            .is_some_and(|entries| entries.iter().any(Value::is_object))
        {
            let entries: Vec<FileSelection> = serde_json::from_value(value.take())?;
            *value = Value::Array(Vec::new());
            selections.insert(list, entries);
        }
    }
    if !selections.is_empty() {
        fields.insert("file_selections".into(), serde_json::to_value(selections)?);
    }
    Ok(groups)
}

fn compile_definitions(bindings: Vec<DefinitionBinding>) -> Result<Vec<CompileDefinition>> {
    let mut definitions = Vec::with_capacity(bindings.len());
    for binding in bindings {
        if binding.replacement.is_null() {
            let (name, tokens) = binding
                .name
                .split_once('=')
                .map_or((binding.name.as_str(), None), |(name, tokens)| {
                    (name, Some(tokens.to_owned()))
                });
            definitions.push(CompileDefinition::new(name, tokens)?);
            continue;
        }
        let tokens =
            match binding.replacement {
                Value::String(tokens) if binding.raw => tokens,
                Value::String(value) => c_string_literal(&value),
                Value::Number(value) if value.as_i64() == Some(i64::MIN) => {
                    "(-9223372036854775807LL - 1LL)".into()
                }
                Value::Number(value) if value.is_i64() => value.to_string(),
                Value::Bool(value) => u8::from(value).to_string(),
                _ => return Err(format!(
                    "compile definition {} requires a string, integer, boolean, or raw_tokens()",
                    binding.name
                )
                .into()),
            };
        definitions.push(CompileDefinition::new(binding.name, Some(tokens))?);
    }
    Ok(definitions)
}

fn c_string_literal(value: &str) -> String {
    let mut literal = String::from("\"");
    for byte in value.bytes() {
        match byte {
            b'"' => literal.push_str("\\\""),
            b'\\' => literal.push_str("\\\\"),
            b'?' => literal.push_str("\\?"),
            b'\n' => literal.push_str("\\n"),
            b'\r' => literal.push_str("\\r"),
            b'\t' => literal.push_str("\\t"),
            b' '..=b'~' => literal.push(char::from(byte)),
            _ => literal.push_str(&format!("\\{byte:03o}")),
        }
    }
    literal.push('"');
    literal
}

fn target_identity(fields: &mut serde_json::Map<String, Value>) -> Result<String> {
    fn component(field: &str, value: &str) -> Result<()> {
        if value.is_empty()
            || !value
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"_.+-".contains(&byte))
            || matches!(value, "." | "..")
        {
            return Err(format!("invalid target {field} {value:?}").into());
        }
        Ok(())
    }
    let name: String = serde_json::from_value(fields.remove("name").ok_or("name is required")?)?;
    component("name", &name)?;
    if let Some(value) = fields.remove("namespace").filter(|value| !value.is_null()) {
        let namespace: String = serde_json::from_value(value)?;
        for part in namespace.split('/') {
            component("namespace", part)?;
        }
        return Ok(format!("{namespace}/{name}"));
    }
    Ok(name)
}

fn gem_loading(value: Value) -> Result<(String, GemLoading)> {
    #[derive(Deserialize)]
    struct Binding {
        application: serde_json::Map<String, Value>,
        #[serde(flatten)]
        loading: GemLoading,
    }

    let mut binding: Binding = serde_json::from_value(value)?;
    if let Some(role) = &binding.loading.role {
        validate_role(role)?;
    }
    Ok((target_identity(&mut binding.application)?, binding.loading))
}

fn gem_products(value: Value) -> Result<GemProducts> {
    #[derive(Deserialize)]
    struct ModuleReference {
        #[serde(flatten)]
        target: serde_json::Map<String, Value>,
        roles: BTreeSet<String>,
    }

    #[derive(Deserialize)]
    struct Descriptor {
        name: String,
        module_references: Vec<ModuleReference>,
    }

    let descriptor: Descriptor = serde_json::from_value(value)?;
    let mut modules = BTreeSet::new();
    let mut roles = BTreeMap::<_, Vec<_>>::new();
    for mut reference in descriptor.module_references {
        let identity = target_identity(&mut reference.target)?;
        if !modules.insert(identity.clone()) {
            return Err(format!("duplicate Gem module {identity}").into());
        }
        for role in reference.roles {
            validate_role(&role)?;
            roles.entry(role).or_default().push(identity.clone());
        }
    }
    Ok(GemProducts {
        name: descriptor.name,
        modules: modules.into_iter().collect(),
        roles,
    })
}

fn validate_role(role: &str) -> Result<()> {
    if role.is_empty() || role.trim() != role || role.chars().any(char::is_control) {
        return Err(format!("invalid Gem role {role:?}").into());
    }
    Ok(())
}

fn pkl_string(value: &str) -> Result<PklValue> {
    if !value
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.'))
    {
        return Err(format!("invalid build context value {value:?}").into());
    }
    Ok(PklValue::String(value.into()))
}

fn validate_tokens(path: &Path, tokens: &[Token]) -> Result<()> {
    for token in tokens {
        match &token.kind {
            TokenKind::Ident(name) if name == BUILD_INPUT => {
                return Err(format!(
                    "{}:{}:{}: {name} is reserved",
                    path.display(),
                    token.line,
                    token.col
                )
                .into());
            }
            TokenKind::KwImport
            | TokenKind::KwImportStar
            | TokenKind::KwAmends
            | TokenKind::KwExtends
            | TokenKind::KwModule
            | TokenKind::KwRead
            | TokenKind::KwReadOrNull
            | TokenKind::KwReadGlob
            | TokenKind::KwExternal
            | TokenKind::KwClass
            | TokenKind::KwTypeAlias
            | TokenKind::KwTrace => {
                return Err(format!(
                    "{}:{}:{}: construct is outside the Forge definition profile",
                    path.display(),
                    token.line,
                    token.col
                )
                .into());
            }
            TokenKind::InterpolatedString(parts) => {
                for part in parts {
                    if let StringPart::Tokens(tokens) = part {
                        validate_tokens(path, tokens)?;
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn constructors(path: &Path, tokens: &[Token]) -> Result<BTreeMap<String, String>> {
    let mut depth: usize = 0;
    let mut targets = BTreeMap::new();
    let mut local = false;
    let mut properties = BTreeSet::new();
    for (index, token) in tokens.iter().enumerate() {
        match &token.kind {
            TokenKind::LBrace | TokenKind::LParen | TokenKind::LBracket => depth += 1,
            TokenKind::RBrace | TokenKind::RParen | TokenKind::RBracket => {
                depth = depth.saturating_sub(1)
            }
            TokenKind::KwLocal if depth == 0 => local = true,
            TokenKind::KwFunction if depth == 0 => local = false,
            TokenKind::Ident(name) if depth == 0 => {
                let is_function =
                    index > 0 && matches!(tokens[index - 1].kind, TokenKind::KwFunction);
                if index > 0 && matches!(tokens[index - 1].kind, TokenKind::Colon) {
                    continue;
                }
                let tail = &tokens[index + 1..];
                if !is_function
                    && !matches!(
                        tail.first().map(|token| &token.kind),
                        Some(TokenKind::Equals | TokenKind::Colon)
                    )
                {
                    continue;
                }
                if (!is_function && !properties.insert(name))
                    || matches!(name.as_str(), "build" | "output")
                    || SCHEMA_NAMES
                        .get(name)
                        .is_some_and(|kind| matches!(kind, TokenKind::KwFunction) == is_function)
                {
                    return Err(format!(
                        "{}:{}:{}: reserved or duplicate declaration {name}",
                        path.display(),
                        token.line,
                        token.col
                    )
                    .into());
                }
                if is_function {
                    continue;
                }
                if !local {
                    if let [
                        Token {
                            kind: TokenKind::Equals,
                            ..
                        },
                        Token {
                            kind: TokenKind::KwNew,
                            ..
                        },
                        Token {
                            kind: TokenKind::Ident(constructor),
                            ..
                        },
                        ..,
                    ] = tail
                        && matches!(
                            constructor.as_str(),
                            "Library"
                                | "Application"
                                | "TargetExtension"
                                | "Gem"
                                | "GemLoading"
                                | "ImportedLibrary"
                                | "Pytest"
                        )
                    {
                        targets.insert(name.clone(), constructor.clone());
                    } else {
                        return Err(format!(
                            "{}:{}:{}: {name} must declare a supported named target",
                            path.display(),
                            token.line,
                            token.col
                        )
                        .into());
                    }
                }
                local = false;
            }
            _ => {}
        }
    }
    Ok(targets)
}

struct NoIo;

fn denied<T>() -> pkl::Result<T> {
    Err(pkl::Error::Eval(
        "external access is unavailable in Forge".into(),
    ))
}

impl EvalCapabilities for NoIo {
    fn read_to_string(&mut self, _: &Path) -> pkl::Result<String> {
        denied()
    }
    fn path_exists(&mut self, _: &Path) -> pkl::Result<bool> {
        Ok(false)
    }
    fn canonicalize(&mut self, path: &Path) -> pkl::Result<PathBuf> {
        Ok(path.into())
    }
    fn read_bytes(&mut self, _: &Path) -> pkl::Result<Vec<u8>> {
        denied()
    }
    fn create_dir_all(&mut self, _: &Path) -> pkl::Result<()> {
        denied()
    }
    fn write_atomic(&mut self, _: &Path, _: &[u8]) -> pkl::Result<()> {
        denied()
    }
    fn remove_file(&mut self, _: &Path) -> pkl::Result<()> {
        denied()
    }
    fn read_env(&mut self, _: &str) -> pkl::Result<Option<String>> {
        denied()
    }
    fn fetch_text(&mut self, _: &str) -> pkl::Result<String> {
        denied()
    }
    fn fetch_bytes(&mut self, _: &str) -> pkl::Result<Vec<u8>> {
        denied()
    }
    fn temp_dir(&mut self, _: &str) -> pkl::Result<PathBuf> {
        denied()
    }
}
