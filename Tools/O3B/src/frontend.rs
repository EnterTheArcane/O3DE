// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::LazyLock;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

use pklr::lexer::{StringPart, Token, TokenKind, lex_named};
use pklr::{EvalCapabilities, Evaluator};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::Result;
use crate::files::{FileList, FileSelection};
use crate::model::{CompileDefinition, Kind, Role, Target, Visibility, definition_arguments};
use crate::ninja::{digest, write_changed};
use crate::packages::Source;
use crate::toolchain::Architecture;

const SCHEMA: &str = include_str!("schema.pkl");
const MAX_DEFINITION_BYTES: u64 = 1024 * 1024;
const WORKER_MEMORY_BYTES: usize = 512 * 1024 * 1024;
const EVALUATION_TIMEOUT: Duration = Duration::from_secs(10);
static SCHEMA_NAMES: LazyLock<BTreeSet<String>> = LazyLock::new(|| {
    let tokens = lex_named(SCHEMA, "O3B schema").expect("O3B schema must tokenize");
    tokens
        .windows(2)
        .filter_map(|pair| match (&pair[0].kind, &pair[1].kind) {
            (
                TokenKind::KwClass
                | TokenKind::KwTypeAlias
                | TokenKind::KwFunction
                | TokenKind::KwConst,
                TokenKind::Ident(name),
            ) => Some(name.clone()),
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
pub struct BuildContext<'a> {
    pub host_platform: &'a str,
    pub target_platform: &'a str,
    pub architecture: Architecture,
    pub configuration: &'a str,
    pub monolithic: bool,
    pub direct3d12_available: bool,
    pub linux_window_manager: LinuxWindowManager,
}

#[derive(Deserialize, Serialize)]
pub struct Declaration {
    pub target: Target,
    pub extension: bool,
    pub available: Option<bool>,
    pub source: Option<Source>,
    pub automatic_linkage: bool,
    pub gem_implementations: Vec<String>,
    pub module: Option<Module>,
    pub editor: Option<(Target, Module)>,
}

#[derive(Deserialize, Serialize)]
pub struct Module {
    pub roles: Vec<Role>,
    pub implementation: Target,
    pub uses_runtime_implementation: bool,
}

#[derive(Default)]
pub struct Session {
    worker: Option<Worker>,
}

impl Session {
    pub fn load(
        &mut self,
        path: &Path,
        context: &BuildContext<'_>,
        cache: Option<&Path>,
    ) -> Result<BTreeMap<String, Declaration>> {
        if fs::metadata(path)?.len() > MAX_DEFINITION_BYTES {
            return Err(format!("{}: definition exceeds 1 MiB", path.display()).into());
        }
        let mut bytes = Vec::new();
        fs::File::open(path)?
            .take(MAX_DEFINITION_BYTES + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_DEFINITION_BYTES {
            return Err(format!("{}: definition exceeds 1 MiB", path.display()).into());
        }
        let context_bytes = serde_json::to_vec(context)?;
        let cache_file = cache.map(|root| {
            let mut key = b"o3b-frontend-11\0pklr-6.1.0\0".to_vec();
            key.extend_from_slice(SCHEMA.as_bytes());
            key.extend_from_slice(&context_bytes);
            key.extend_from_slice(path.as_os_str().as_encoded_bytes());
            key.push(0);
            key.extend_from_slice(&bytes);
            root.join(format!("{}.json", digest(&key)))
        });
        if let Some(path) = &cache_file
            && let Ok(bytes) = fs::read(path)
            && let Ok(value) = serde_json::from_slice(&bytes)
        {
            return Ok(value);
        }

        let source = std::str::from_utf8(&bytes)?;
        if self.worker.is_none() {
            self.worker = Some(Worker::start()?);
        }
        let evaluated = self
            .worker
            .as_ref()
            .unwrap()
            .evaluate(path, source, context);
        if evaluated.is_err() {
            self.worker = None;
        }
        let declarations = evaluated?;
        if let Some(cache_file) = cache_file {
            fs::create_dir_all(cache_file.parent().unwrap())?;
            write_changed(&cache_file, &serde_json::to_vec(&declarations)?)
                .map_err(|error| format!("{}: {error}", cache_file.display()))?;
        }
        Ok(declarations)
    }
}

#[derive(Serialize, Deserialize)]
struct Evaluation<'a> {
    path: PathBuf,
    #[serde(borrow)]
    context: BuildContext<'a>,
    source: std::borrow::Cow<'a, str>,
}

type EvaluationResult = std::result::Result<BTreeMap<String, Declaration>, String>;

struct Worker {
    child: Child,
    requests: Sender<Vec<u8>>,
    responses: Receiver<Result<Vec<u8>>>,
}

impl Worker {
    fn start() -> Result<Self> {
        let mut child = Command::new(std::env::current_exe()?)
            .arg("internal-evaluate")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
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
            requests,
            responses,
        })
    }

    fn evaluate(
        &self,
        path: &Path,
        source: &str,
        context: &BuildContext<'_>,
    ) -> Result<BTreeMap<String, Declaration>> {
        let request = serde_json::to_vec(&Evaluation {
            path: path.into(),
            context: context.clone(),
            source: source.into(),
        })?;
        self.requests.send(request)?;
        let response = self
            .receive()
            .map_err(|error| format!("{}: evaluator response: {error}", path.display()))?;
        let result: EvaluationResult = serde_json::from_slice(&response)?;
        result.map_err(Into::into)
    }

    #[cfg(not(target_os = "macos"))]
    fn receive(&self) -> Result<Vec<u8>> {
        self.responses.recv_timeout(EVALUATION_TIMEOUT)?
    }

    #[cfg(target_os = "macos")]
    fn receive(&self) -> Result<Vec<u8>> {
        use std::sync::mpsc::RecvTimeoutError;
        use std::time::Instant;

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
        let result: EvaluationResult =
            evaluate_with(&mut evaluator, &entry.path, &entry.source, &entry.context)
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

pub fn evaluate(
    path: &Path,
    source: &str,
    context: &BuildContext<'_>,
) -> Result<BTreeMap<String, Declaration>> {
    evaluate_with(&mut configured_evaluator(), path, source, context)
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

fn evaluate_with(
    evaluator: &mut Evaluator,
    path: &Path,
    source: &str,
    context: &BuildContext<'_>,
) -> Result<BTreeMap<String, Declaration>> {
    let source = source.strip_prefix('\u{feff}').unwrap_or(source);
    let tokens = lex_named(source, &path.display().to_string())?;
    validate_tokens(path, &tokens)?;
    let names = constructors(path, &tokens)?;
    let composed = format!(
        "{source}\n{SCHEMA}\nlocal build = new Dynamic {{ host_platform = {}; target_platform = {}; architecture = {} as ArchitectureValue; configuration = {} as ConfigurationValue; monolithic = {}; direct3d12_available = {}; linux_xcb = {}; linux_wayland = {} }}\n",
        pkl_string(context.host_platform)?,
        pkl_string(context.target_platform)?,
        pkl_string(context.architecture.name())?,
        pkl_string(context.configuration)?,
        context.monolithic,
        context.direct3d12_available,
        context.target_platform == "Linux"
            && !matches!(context.linux_window_manager, LinuxWindowManager::Wayland),
        context.target_platform == "Linux"
            && !matches!(context.linux_window_manager, LinuxWindowManager::Xcb),
    );
    let module = evaluator
        .eval_source(&composed, &crate::ninja::native_path(path.into()))
        .and_then(|value| value.try_to_json())
        .map_err(|error| format!("{}: {error}", path.display()))?;
    let mut output = BTreeMap::new();
    for (name, constructor) in names {
        let mut value = module
            .get(&name)
            .cloned()
            .ok_or_else(|| format!("{}: target {name} did not evaluate", path.display()))?;
        lower_target_settings(&mut value)
            .map_err(|error| format!("{}: {name}: {error}", path.display()))?;
        let fields = value
            .as_object_mut()
            .ok_or("target must evaluate to an object")?;
        let canonical = target_identity(fields)
            .map_err(|error| format!("{}: {name}: {error}", path.display()))?;
        let extension = constructor == "TargetExtension";
        let available = fields.remove("available").and_then(|value| value.as_bool());
        let gem_implementations = fields
            .remove("gem_implementations")
            .map(serde_json::from_value)
            .transpose()?
            .unwrap_or_default();
        let source = fields
            .remove("source")
            .filter(|value| !value.is_null())
            .map(serde_json::from_value)
            .transpose()
            .map_err(|error| format!("{}: {canonical}: {error}", path.display()))?;
        let mut automatic_linkage = false;
        let mut module = None;
        let mut editor = None;
        let kind = match constructor.as_str() {
            "Library" => {
                let linkage = fields
                    .remove("linkage")
                    .ok_or("library is missing linkage")?;
                automatic_linkage = linkage == "automatic";
                if automatic_linkage {
                    Kind::Static
                } else {
                    serde_json::from_value(linkage)?
                }
            }
            "Application" => Kind::Executable,
            "ImportedLibrary" => Kind::Imported,
            "Gem" => {
                if let Some(value) = fields.remove("editor").filter(|value| !value.is_null()) {
                    editor = Some(module_settings(value)?);
                }
                let mut body = std::mem::take(fields);
                module = Some(remove_module_fields(&mut body)?);
                *fields = body;
                Kind::Module
            }
            "TargetExtension" => Kind::Static,
            _ => unreachable!(),
        };
        let mut target: Target = serde_json::from_value(value)
            .map_err(|error| format!("{}: {name}: {error}", path.display()))?;
        target.kind = kind;
        let previous = output.insert(
            canonical.clone(),
            Declaration {
                target,
                extension,
                available,
                source,
                automatic_linkage,
                gem_implementations,
                module,
                editor,
            },
        );
        if previous.is_some() {
            return Err(format!("{}: duplicate target {canonical}", path.display()).into());
        }
    }
    Ok(output)
}

#[derive(Deserialize)]
struct DefinitionBinding {
    name: String,
    raw: bool,
    replacement: Value,
}

fn lower_target_settings(target: &mut Value) -> Result<()> {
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
    if let Some(groups) = fields
        .get_mut("source_options")
        .and_then(Value::as_array_mut)
    {
        for group in groups {
            let group = group
                .as_object_mut()
                .ok_or("expected a source_options group")?;
            let members = group
                .remove("compile_definition_members")
                .ok_or("missing source_options definitions")?;
            let definitions = compile_definitions(serde_json::from_value(members)?)?;
            definition_arguments(&definitions)?;
            group.insert(
                "compile_definitions".into(),
                serde_json::to_value(definitions)?,
            );
        }
    }
    for key in ["implementation", "editor"] {
        if let Some(nested) = fields.get_mut(key).filter(|value| !value.is_null()) {
            lower_target_settings(nested)?;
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
    Ok(())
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

fn module_settings(mut value: Value) -> Result<(Target, Module)> {
    let fields = value.as_object_mut().ok_or("expected an editor object")?;
    let module = remove_module_fields(fields)?;
    let mut target: Target = serde_json::from_value(value)?;
    target.kind = Kind::Module;
    Ok((target, module))
}

fn remove_module_fields(fields: &mut serde_json::Map<String, Value>) -> Result<Module> {
    let roles = fields.remove("roles").unwrap_or(Value::Array(vec![]));
    let implementation = fields
        .remove("implementation")
        .unwrap_or(Value::Object(Default::default()));
    Ok(Module {
        roles: serde_json::from_value(roles)?,
        implementation: serde_json::from_value(implementation)?,
        uses_runtime_implementation: fields
            .remove("uses_runtime_implementation")
            .and_then(|value| value.as_bool())
            .unwrap_or(false),
    })
}

fn pkl_string(value: &str) -> Result<String> {
    if !value
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-'))
    {
        return Err(format!("invalid build context value {value:?}").into());
    }
    Ok(serde_json::to_string(value)?)
}

fn validate_tokens(path: &Path, tokens: &[Token]) -> Result<()> {
    for token in tokens {
        match &token.kind {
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
                    "{}:{}:{}: construct is outside the O3B definition profile",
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
            TokenKind::Ident(name) if depth == 0 => {
                if index > 0 && matches!(tokens[index - 1].kind, TokenKind::Colon) {
                    continue;
                }
                let tail = &tokens[index + 1..];
                if !matches!(
                    tail.first().map(|token| &token.kind),
                    Some(TokenKind::Equals | TokenKind::Colon)
                ) {
                    continue;
                }
                if !properties.insert(name)
                    || matches!(name.as_str(), "build" | "output")
                    || SCHEMA_NAMES.contains(name)
                {
                    return Err(format!(
                        "{}:{}:{}: reserved or duplicate declaration {name}",
                        path.display(),
                        token.line,
                        token.col
                    )
                    .into());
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
                                | "ImportedLibrary"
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

fn denied<T>() -> pklr::Result<T> {
    Err(pklr::Error::Eval(
        "external access is unavailable in O3B".into(),
    ))
}

impl EvalCapabilities for NoIo {
    fn read_to_string(&mut self, _: &Path) -> pklr::Result<String> {
        denied()
    }
    fn path_exists(&mut self, _: &Path) -> pklr::Result<bool> {
        Ok(false)
    }
    fn canonicalize(&mut self, path: &Path) -> pklr::Result<PathBuf> {
        Ok(path.into())
    }
    fn read_bytes(&mut self, _: &Path) -> pklr::Result<Vec<u8>> {
        denied()
    }
    fn create_dir_all(&mut self, _: &Path) -> pklr::Result<()> {
        denied()
    }
    fn write_atomic(&mut self, _: &Path, _: &[u8]) -> pklr::Result<()> {
        denied()
    }
    fn remove_file(&mut self, _: &Path) -> pklr::Result<()> {
        denied()
    }
    fn read_env(&mut self, _: &str) -> pklr::Result<Option<String>> {
        denied()
    }
    fn fetch_text(&mut self, _: &str) -> pklr::Result<String> {
        denied()
    }
    fn fetch_bytes(&mut self, _: &str) -> pklr::Result<Vec<u8>> {
        denied()
    }
    fn temp_dir(&mut self, _: &str) -> pklr::Result<PathBuf> {
        denied()
    }
}
