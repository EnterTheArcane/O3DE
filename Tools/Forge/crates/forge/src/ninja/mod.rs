// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::num::NonZeroUsize;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, ExitStatus};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::Result;
use crate::toolchain::{Family, Toolchain};

mod artifacts;
mod dependencies;
mod depfile;
mod dyndep;
mod emit;
mod execution;
mod lower;
mod native;
pub use dependencies::scan_generated_headers;
pub(crate) use emit::command_argument;
pub use native::{NativeOptions, RemoteConfig};

pub const BUILD_ROOT: &str = "Build/Native";
pub(crate) const GENERATED_DIRECTORY: &str = "Generated";
const INTERMEDIATE_DIRECTORY: &str = "Intermediate";
const OUTPUT_MANIFEST: &str = "BuildOutputs.json";
type OutputOwnership = BTreeMap<String, BTreeSet<PathBuf>>;

#[derive(Clone, Copy, Default)]
pub struct JobPools {
    pub compile: Option<NonZeroUsize>,
    pub link: Option<NonZeroUsize>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize, clap::ValueEnum)]
#[value(rename_all = "PascalCase")]
pub enum Configuration {
    Debug,
    #[default]
    Profile,
    Release,
}

impl Configuration {
    pub const ALL: [Self; 3] = [Self::Debug, Self::Profile, Self::Release];

    pub fn name(self) -> &'static str {
        match self {
            Self::Debug => "Debug",
            Self::Profile => "Profile",
            Self::Release => "Release",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Operation {
    Actool,
    Archive,
    Assembly,
    AutoGen,
    Bundle,
    C,
    Copy,
    Cxx,
    Scan,
    Runpath,
    Ispc,
    Link,
    Moc,
    ObjectiveC,
    ObjectiveCxx,
    PrebuiltArchive,
    PrebuiltModule,
    Python,
    Rcc,
    Sign,
    Uic,
    WaylandScanner,
    WindowsResource,
}

impl Operation {
    fn label(self) -> &'static str {
        match self {
            Self::Actool => "ACTOOL",
            Self::Archive => "ARCHIVE",
            Self::Assembly => "ASM",
            Self::AutoGen => "AUTOGEN",
            Self::C => "C",
            Self::Copy => "COPY",
            Self::Cxx => "CXX",
            Self::Scan => "SCAN",
            Self::Runpath => "RUNPATH",
            Self::Ispc => "ISPC",
            Self::Link => "LINK",
            Self::Moc => "MOC",
            Self::Python => "PYTHON",
            Self::ObjectiveC => "OBJC",
            Self::ObjectiveCxx => "OBJCXX",
            Self::PrebuiltArchive | Self::PrebuiltModule => "PREBUILT",
            Self::Rcc => "RCC",
            Self::Sign | Self::Bundle => "SIGN",
            Self::Uic => "UIC",
            Self::WaylandScanner => "WAYLAND",
            Self::WindowsResource => "RC",
        }
    }

    fn uses_response_file(self) -> bool {
        matches!(
            self,
            Self::C
                | Self::Cxx
                | Self::ObjectiveC
                | Self::ObjectiveCxx
                | Self::Assembly
                | Self::Archive
                | Self::Link
        )
    }

    fn is_compilation(self) -> bool {
        matches!(
            self,
            Self::C
                | Self::Cxx
                | Self::ObjectiveC
                | Self::ObjectiveCxx
                | Self::Assembly
                | Self::Ispc
        )
    }

    pub(crate) fn has_linked_output(self) -> bool {
        matches!(self, Self::Link | Self::Bundle | Self::PrebuiltModule)
    }

    fn is_cpp(self) -> bool {
        matches!(self, Self::Cxx | Self::ObjectiveCxx)
    }
}

pub struct Action {
    pub owner: String,
    pub operation: Operation,
    pub description: String,
    pub program: PathBuf,
    pub arguments: Arguments,
    pub outputs: Vec<PathBuf>,
    pub inputs: Vec<PathBuf>,
    pub implicit: Vec<PathBuf>,
    pub order_only: Vec<PathBuf>,
}

#[derive(Clone, Default)]
pub struct Arguments {
    owned: Vec<String>,
    shared: Option<Arc<[String]>>,
    shared_offset: usize,
}

impl Arguments {
    fn shared(flags: Arc<[String]>) -> Self {
        Self {
            shared: Some(flags),
            ..Self::default()
        }
    }

    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &String> + Clone {
        let (prefix, suffix) = self.owned.split_at(self.shared_offset);
        prefix
            .iter()
            .chain(self.shared.as_deref().unwrap_or_default())
            .chain(suffix)
    }

    fn len(&self) -> usize {
        self.owned.len() + self.shared.as_ref().map_or(0, |flags| flags.len())
    }

    fn with_prefix(mut self, mut prefix: Vec<String>) -> Self {
        self.shared_offset += prefix.len();
        prefix.append(&mut self.owned);
        self.owned = prefix;
        self
    }
}

#[test]
fn shared_compiler_arguments_preserve_order_and_flat_serialization() -> Result<()> {
    let common = Arc::from(["-Ipath with spaces".to_owned(), "-DENABLED=1".to_owned()]);
    let mut arguments = Arguments::shared(common);
    arguments.extend(["-include-pch".into(), "header.pch".into()]);
    let mut arguments = arguments.with_prefix(vec!["-c".into()]);
    arguments.extend(["main.cpp".into()]);
    let expected = [
        "-c",
        "-Ipath with spaces",
        "-DENABLED=1",
        "-include-pch",
        "header.pch",
        "main.cpp",
    ];
    assert_eq!(
        arguments.iter().map(String::as_str).collect::<Vec<_>>(),
        expected
    );
    assert_eq!(
        serde_json::to_vec(&arguments)?,
        serde_json::to_vec(&expected)?
    );
    Ok(())
}

impl From<Vec<String>> for Arguments {
    fn from(owned: Vec<String>) -> Self {
        Self {
            owned,
            ..Self::default()
        }
    }
}

impl Extend<String> for Arguments {
    fn extend<T: IntoIterator<Item = String>>(&mut self, iter: T) {
        self.owned.extend(iter);
    }
}

impl serde::Serialize for Arguments {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        serializer.collect_seq(self.iter())
    }
}

#[derive(Default)]
pub struct BuildPlan {
    pub actions: Vec<Action>,
    pub files: BTreeMap<PathBuf, Vec<u8>>,
    pub targets: BTreeMap<String, Vec<PathBuf>>,
    pub artifacts: BTreeMap<String, BTreeSet<PathBuf>>,
    pub includes: BTreeMap<String, Vec<PathBuf>>,
    pub compile_definitions: BTreeMap<String, Vec<String>>,
    /// Ninja dyndep file for each consuming action's primary output.
    pub dyndeps: BTreeMap<PathBuf, PathBuf>,
    header_orders: BTreeMap<PathBuf, Vec<PathBuf>>,
    archive_helper: Option<PathBuf>,
    compiler_launcher: Option<execution::CompilerLauncher>,
}

impl BuildPlan {
    pub fn with_compiler_launcher(mut self, executable: Option<PathBuf>) -> Self {
        self.compiler_launcher = executable.map(execution::CompilerLauncher::new);
        self
    }

    pub fn linked_output(&self, name: &str) -> Option<&Path> {
        self.actions
            .iter()
            .rev()
            .find(|action| action.owner == name && action.operation.has_linked_output())
            .map(|action| action.outputs[0].as_path())
    }
}

fn header_directory(mut system: PathBuf, directory: Option<&str>) -> Result<PathBuf> {
    if let Some(directory) = directory {
        validate_leaf(directory)?;
        system.push(directory);
    }
    Ok(system)
}

fn staged_filename(path: &Path) -> Result<&str> {
    let name = path
        .file_name()
        .and_then(OsStr::to_str)
        .ok_or("cannot stage a file without a name")?;
    validate_leaf(name)?;
    Ok(name)
}

pub fn alias(name: &str) -> PathBuf {
    PathBuf::from(format!("Target_{}", &digest(name.as_bytes())[..20]))
}

fn copy_action(owner: &str, executable: &Path, input: &Path, output: PathBuf) -> Result<Action> {
    Ok(Action {
        owner: owner.into(),
        operation: Operation::Copy,
        description: output.display().to_string(),
        program: executable.into(),
        arguments: vec![
            "internal-copy".into(),
            path_text(input)?.into(),
            path_text(&output)?.into(),
        ]
        .into(),
        outputs: vec![output],
        inputs: vec![input.into()],
        implicit: vec![executable.into()],
        order_only: vec![],
    })
}

pub fn fresh_archive(archiver: &Path, destination: &Path, response: &Path) -> Result<()> {
    let parent = destination.parent().ok_or("archive must have a parent")?;
    let temporary = tempfile::tempdir_in(parent)?;
    let archive = temporary.path().join("archive.a");
    let mut response_argument = std::ffi::OsString::from("@");
    response_argument.push(response);
    let status = std::process::Command::new(archiver)
        .arg("rcs")
        .arg(&archive)
        .arg(response_argument)
        .status()?;
    if !status.success() {
        return Err(format!("archiving {} failed with {status}", destination.display()).into());
    }
    fs::rename(archive, destination)?;
    Ok(())
}

fn fingerprint(tools: &Toolchain) -> Result<Vec<u8>> {
    let mut stamp = format!("{tools:?}\n");
    if let Some(apple) = tools.apple_target() {
        apple.append_sdk_stamp(&mut stamp)?;
    }
    for tool in [&tools.c, &tools.cpp, &tools.linker, &tools.librarian]
        .into_iter()
        .chain(&tools.resource_compiler)
    {
        let metadata = fs::metadata(tool)?;
        stamp.push_str(&format!("{} {:?}\n", metadata.len(), metadata.modified()?));
    }
    // Unix drivers can find their linker or assembler through PATH. The first occurrence sets its priority.
    // MSVC tool paths and their file metadata are already in this stamp.
    if tools.family != Family::Msvc {
        let search_path = std::env::var_os("PATH").map(|path| {
            let entries: Vec<_> = std::env::split_paths(&path).collect();
            let mut seen = HashSet::new();
            let unique: Vec<_> = entries
                .iter()
                .map(|entry| entry.as_os_str())
                .filter(|entry| seen.insert(*entry))
                .collect();
            if unique.len() == entries.len() {
                path
            } else {
                std::env::join_paths(unique).unwrap_or(path)
            }
        });
        stamp.push_str(&format!("PATH={search_path:?}\n"));
    }
    for variable in [
        "CPATH",
        "C_INCLUDE_PATH",
        "CPLUS_INCLUDE_PATH",
        "LIBRARY_PATH",
        "SDKROOT",
        "DEVELOPER_DIR",
    ] {
        stamp.push_str(&format!("{variable}={:?}\n", std::env::var_os(variable)));
    }
    Ok(stamp.into_bytes())
}

fn check_text(text: &str) -> Result<()> {
    // Single-byte searches avoid decoding every character in compiler arguments.
    if text.contains('\r') || text.contains('\n') || text.contains('\t') || text.contains('\0') {
        return Err(format!("unsupported characters in Ninja input {text:?}").into());
    }
    Ok(())
}

pub(crate) fn path_text(path: &Path) -> Result<&str> {
    let text = path
        .to_str()
        .ok_or_else(|| format!("Ninja requires a UTF-8 path: {}", path.display()))?;
    check_text(text)?;
    Ok(text)
}

fn text_paths(paths: &[PathBuf]) -> Result<Vec<String>> {
    paths
        .iter()
        .map(|path| Ok(path_text(path)?.into()))
        .collect()
}

pub(crate) fn validate_leaf(value: &str) -> Result<()> {
    if value.contains(['/', '\\', ':'])
        || !matches!(
            Path::new(value).components().collect::<Vec<_>>().as_slice(),
            [Component::Normal(_)]
        )
    {
        return Err(format!("expected a single output filename, got {value:?}").into());
    }
    Ok(())
}

pub(crate) fn digest(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut text = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        text.push(char::from(HEX[usize::from(byte >> 4)]));
        text.push(char::from(HEX[usize::from(byte & 15)]));
    }
    text
}

fn ownership_key(path: &Path) -> Result<String> {
    let key = path_text(path)?.replace('\\', "/");
    Ok(if cfg!(windows) {
        key.to_lowercase()
    } else {
        key
    })
}

pub(crate) fn validate_owned(path: &Path) -> Result<()> {
    if path.as_os_str().is_empty()
        || path
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
    {
        return Err(format!("unsafe build output path {}", path.display()).into());
    }
    Ok(())
}

fn validate_artifact(path: &Path) -> Result<()> {
    validate_owned(path)?;
    let mut components = path.components();
    if !components.next().is_some_and(|part| {
        [INTERMEDIATE_DIRECTORY, GENERATED_DIRECTORY, "bin"]
            .iter()
            .any(|root| part.as_os_str() == *root)
    }) || components.next().is_none()
    {
        return Err(format!(
            "path is outside the artifact directories: {}",
            path.display()
        )
        .into());
    }
    Ok(())
}

pub fn write_changed(path: &Path, contents: &[u8]) -> Result<()> {
    if contents_match(path, contents).unwrap_or(false) {
        return Ok(());
    }
    let parent = path.parent().ok_or("output must have a parent")?;
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    temporary.write_all(contents)?;
    temporary.persist(path)?;
    Ok(())
}

fn contents_match(path: &Path, contents: &[u8]) -> io::Result<bool> {
    let mut file = File::open(path)?;
    let mut buffer = [0; 64 * 1024];
    for expected in contents.chunks(buffer.len()) {
        let chunk = &mut buffer[..expected.len()];
        file.read_exact(chunk)?;
        if chunk != expected {
            return Ok(false);
        }
    }
    Ok(file.read(&mut buffer[..1])? == 0)
}

#[test]
fn write_changed_compares_large_files_without_replacing_identical_contents() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("manifest");
    let mut contents = vec![b'a'; 128 * 1024 + 1];
    write_changed(&path, &contents)?;
    File::options()
        .write(true)
        .open(&path)?
        .set_times(fs::FileTimes::new().set_modified(std::time::UNIX_EPOCH))?;
    let modified = fs::metadata(&path)?.modified()?;
    write_changed(&path, &contents)?;
    assert_eq!(fs::metadata(&path)?.modified()?, modified);

    *contents.last_mut().unwrap() = b'b';
    write_changed(&path, &contents)?;
    assert_eq!(fs::read(&path)?, contents);

    // A matching prefix still has to replace the longer file.
    contents.pop();
    write_changed(&path, &contents)?;
    assert_eq!(fs::read(&path)?, contents);
    Ok(())
}

pub struct BuildDirectory {
    path: PathBuf,
    _lock: File,
}

#[test]
fn checking_sibling_outputs_remembers_missing_parents_until_publication() -> Result<()> {
    let root = tempfile::tempdir()?;
    let build = BuildDirectory::open(root.path())?;
    let mut directories = HashSet::new();
    let mut missing = HashSet::new();
    for file in ["bin/Profile/tool", "bin/Profile/other"] {
        let relative = Path::new(file);
        assert_eq!(
            build.checked_with_directories(relative, Some(&mut directories), Some(&mut missing))?,
            build.path.join(relative)
        );
    }
    assert_eq!(missing, HashSet::from([build.path.join("bin")]));
    let relative = PathBuf::from("bin/Profile/tool");
    build.write_checked_files(
        &BTreeMap::from([(relative.clone(), b"tool")]),
        &mut directories,
    )?;
    assert_eq!(fs::read(build.checked(&relative)?)?, b"tool");
    Ok(())
}

#[test]
fn compilation_database_preserves_each_argument_when_command_lengths_change() -> Result<()> {
    let temporary = tempfile::tempdir()?;
    let directory = BuildDirectory::open(temporary.path())?;
    let mut plan = BuildPlan::default();
    assert_eq!(directory.compilation_database(&plan)?, b"[]");
    let definition = r#"-DTITLE="café""#;
    let include = r#"-IC:\Program Files\Headers"#;
    let commands: &[&[&str]] = &[
        &[definition, "", include],
        &[definition, "two\nlines", include, "-g"],
        &[],
        &[include, "", definition],
        &[include],
    ];
    for command in commands {
        plan.actions.push(Action {
            owner: "Example".into(),
            operation: Operation::Cxx,
            description: String::new(),
            program: "compiler".into(),
            arguments: command
                .iter()
                .map(|arg| (*arg).to_owned())
                .collect::<Vec<_>>()
                .into(),
            outputs: vec!["example.o".into()],
            inputs: vec!["source file.cpp".into()],
            implicit: vec![],
            order_only: vec![],
        });
    }
    let rows: Vec<serde_json::Value> =
        serde_json::from_slice(&directory.compilation_database(&plan)?)?;
    assert_eq!(rows.len(), commands.len());
    for (row, command) in rows.iter().zip(commands) {
        let expected: Vec<_> = std::iter::once("compiler")
            .chain(command.iter().copied())
            .collect();
        assert_eq!(row["arguments"], serde_json::json!(expected));
    }
    Ok(())
}

#[test]
fn ide_publication_keeps_the_previous_solution_if_a_project_write_fails() -> Result<()> {
    let root = tempfile::tempdir()?;
    let directory = BuildDirectory::open(root.path())?;
    let mut files: BTreeMap<_, _> = (0..256)
        .map(|i| (PathBuf::from(format!("Project{i}.vcxproj")), i.to_string()))
        .collect();
    let solution = PathBuf::from("Workspace.slnx");
    files.insert(solution.clone(), "first".into());
    let project = |files| crate::ide::Project {
        entry: "Workspace.slnx",
        manifest: "Workspace.slnx",
        files,
    };
    let published = directory.write_ide(project(files.clone()))?;
    for (relative, content) in &files {
        assert_eq!(
            fs::read_to_string(root.path().join("IDE").join(relative))?,
            *content
        );
    }
    fs::create_dir(root.path().join("IDE/Blocked.vcxproj"))?;
    files.insert("Blocked.vcxproj".into(), "project".into());
    files.insert(solution, "second".into());
    assert!(directory.write_ide(project(files)).is_err());
    assert_eq!(fs::read_to_string(published)?, "first");
    Ok(())
}

#[cfg(unix)]
#[test]
fn output_validation_rejects_links_before_publishing() -> Result<()> {
    let root = tempfile::tempdir()?;
    let directory = BuildDirectory::open(root.path())?;
    let mut plan = BuildPlan::default();
    directory.publish(&plan, Family::Unix, JobPools::default())?;
    let manifest = directory.path().join("build.ninja");
    let previous = fs::read(&manifest)?;

    let output = directory.path().join("Intermediate");
    fs::create_dir(&output)?;
    let outside = tempfile::tempdir()?;
    std::os::unix::fs::symlink(outside.path(), output.join("Linked"))?;
    let mut outputs: Vec<_> = (0..1024)
        .map(|index| PathBuf::from(format!("Intermediate/Object{index}")))
        .collect();
    outputs.push(PathBuf::from("Intermediate/Linked/Product"));
    let generated = PathBuf::from("Intermediate/Generated.cpp");
    plan.files
        .insert(generated.clone(), b"generated\n".to_vec());
    plan.actions.push(Action {
        owner: "Probe".into(),
        operation: Operation::Copy,
        description: "outputs".into(),
        program: PathBuf::from("unused"),
        arguments: Default::default(),
        outputs,
        inputs: vec![],
        implicit: vec![],
        order_only: vec![],
    });
    let error = directory
        .publish(&plan, Family::Unix, JobPools::default())
        .unwrap_err();
    assert!(error.to_string().contains("build output crosses a link"));
    assert_eq!(fs::read(manifest)?, previous);
    assert!(!directory.path().join(generated).exists());
    assert!(fs::read_dir(outside.path())?.next().is_none());
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn publication_checks_symlinks_listed_with_generated_files() -> Result<()> {
    let root = tempfile::tempdir()?;
    let directory = BuildDirectory::open(root.path())?;
    let generated = root.path().join("Generated");
    fs::create_dir(&generated)?;
    let destination = root.path().join("elsewhere.cpp");
    fs::write(&destination, b"original")?;
    std::os::unix::fs::symlink(&destination, generated.join("Linked.cpp"))?;

    let mut plan = BuildPlan::default();
    for name in ["A.cpp", "B.cpp", "C.cpp", "Linked.cpp"] {
        plan.files
            .insert(Path::new("Generated").join(name), b"generated".to_vec());
    }
    let error = directory
        .publish(&plan, Family::Unix, JobPools::default())
        .unwrap_err();
    assert!(error.to_string().contains("build output crosses a link"));
    assert_eq!(fs::read(destination)?, b"original");
    assert!(!generated.join("A.cpp").exists());
    Ok(())
}

impl BuildDirectory {
    pub fn path(&self) -> &Path {
        &self.path
    }

    #[tracing::instrument(name = "ide.write", skip_all, fields(count = project.files.len()))]
    pub fn write_ide(&self, project: crate::ide::Project) -> Result<PathBuf> {
        let root = Path::new("IDE");
        let directory = self.checked(root)?;
        fs::create_dir_all(&directory)?;
        let mut files = project.files;
        let manifest = files
            .remove(Path::new(project.manifest))
            .ok_or("IDE project has no manifest")?;
        let files = files
            .into_iter()
            .map(|(path, contents)| (root.join(path), contents))
            .collect::<BTreeMap<_, _>>();
        let paths: Vec<_> = files.keys().map(PathBuf::as_path).collect();
        let mut directories = self.check_paths(&paths)?;
        self.write_checked_files(&files, &mut directories)?;
        let path = self.checked(&root.join(project.manifest))?;
        write_changed(&path, manifest.as_bytes())?;
        self.checked(&root.join(project.entry))
    }

    fn write_checked_files(
        &self,
        files: &BTreeMap<PathBuf, impl AsRef<[u8]>>,
        directories: &mut HashSet<PathBuf>,
    ) -> Result<()> {
        let mut writes = Vec::with_capacity(files.len());
        for (relative, contents) in files {
            let path = self.path.join(relative);
            let parent = path.parent().unwrap();
            if !directories.contains(parent) {
                fs::create_dir_all(parent)?;
                directories.insert(parent.into());
            }
            writes.push((path, contents.as_ref()));
        }
        crate::parallel_batches(&writes, 128, |batch| {
            for (path, contents) in batch {
                write_changed(path, contents)?;
            }
            Ok(())
        })?;
        Ok(())
    }

    pub fn open(path: &Path) -> Result<Self> {
        fs::create_dir_all(path)?;
        let path = fs::canonicalize(path)?;
        let lock = path.join(".BuildLock");
        if let Ok(metadata) = fs::symlink_metadata(&lock)
            && (reparse_point(&metadata) || !metadata.is_file())
        {
            return Err("invalid build directory lock file".into());
        }
        let lock = File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(lock)?;
        tracing::debug_span!("build_directory.wait_for_lock", path = %path.display())
            .in_scope(|| lock.lock())?;
        let directory = Self { path, _lock: lock };
        directory.recover_native_actions()?;
        Ok(directory)
    }

    #[tracing::instrument(name = "build_directory.open", level = "debug", skip_all)]
    pub fn open_workspace(workspace: &Path, relative: &Path) -> Result<Self> {
        Self::open(&Self::prepare_workspace_directory(workspace, relative)?)
    }

    pub fn prepare_workspace_directory(workspace: &Path, relative: &Path) -> Result<PathBuf> {
        validate_owned(relative)?;
        let mut path = fs::canonicalize(workspace)?;
        for component in relative.components() {
            path.push(component);
            match fs::symlink_metadata(&path) {
                Ok(metadata) if reparse_point(&metadata) || !metadata.is_dir() => {
                    return Err(format!("invalid build directory {}", path.display()).into());
                }
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => fs::create_dir_all(&path)?,
                Err(error) => return Err(error.into()),
            }
        }
        Ok(path)
    }

    fn check_paths(&self, paths: &[&Path]) -> Result<HashSet<PathBuf>> {
        let mut by_parent = BTreeMap::<&Path, Vec<&Path>>::new();
        for &path in paths {
            validate_owned(path)?;
            by_parent
                .entry(path.parent().unwrap())
                .or_default()
                .push(path);
        }
        let groups: Vec<_> = by_parent.into_iter().collect();
        let batches = crate::parallel_batches(&groups, 8, |batch| {
            let mut directories = HashSet::from([self.path.clone()]);
            let mut missing = HashSet::new();
            for (parent, paths) in batch {
                let [first, rest @ ..] = paths.as_slice() else {
                    continue;
                };
                self.checked_with_directories(first, Some(&mut directories), Some(&mut missing))?;
                let directory = self.path.join(parent);
                if cfg!(target_os = "linux") && rest.len() >= 3 && directories.contains(&directory)
                {
                    let mut names: BTreeSet<_> =
                        rest.iter().map(|path| path.file_name().unwrap()).collect();
                    if let Ok(entries) = fs::read_dir(directory) {
                        for entry in entries.filter_map(io::Result::ok) {
                            let name = entry.file_name();
                            if names.contains(name.as_os_str())
                                && entry.file_type().is_ok_and(|kind| !kind.is_symlink())
                            {
                                names.remove(name.as_os_str());
                            }
                        }
                    }
                    // A name absent from the listing can still resolve on a case-insensitive mount.
                    for name in names {
                        self.checked_with_directories(
                            &parent.join(name),
                            Some(&mut directories),
                            Some(&mut missing),
                        )?;
                    }
                } else {
                    for path in rest {
                        self.checked_with_directories(
                            path,
                            Some(&mut directories),
                            Some(&mut missing),
                        )?;
                    }
                }
            }
            Ok(directories)
        })?;
        Ok(batches.into_iter().flatten().collect())
    }

    pub(crate) fn checked(&self, relative: &Path) -> Result<PathBuf> {
        self.checked_with_directories(relative, None, None)
    }

    fn checked_with_directories(
        &self,
        relative: &Path,
        mut directories: Option<&mut HashSet<PathBuf>>,
        mut missing: Option<&mut HashSet<PathBuf>>,
    ) -> Result<PathBuf> {
        validate_owned(relative)?;
        let mut path = self.path.clone();
        let mut components = relative.components().peekable();
        while let Some(component) = components.next() {
            path.push(component);
            let ancestor = components.peek().is_some();
            if ancestor && directories.as_ref().is_some_and(|set| set.contains(&path)) {
                continue;
            }
            if ancestor && missing.as_ref().is_some_and(|set| set.contains(&path)) {
                path.extend(components);
                break;
            }
            match fs::symlink_metadata(&path) {
                Ok(metadata)
                    if !ancestor
                        && reparse_point(&metadata)
                        && crate::apple_bundle::is_framework_alias(&path) => {}
                Ok(metadata) if reparse_point(&metadata) => {
                    return Err(format!(
                        "build output crosses a link or junction: {}",
                        path.display()
                    )
                    .into());
                }
                Ok(metadata) => {
                    if ancestor
                        && metadata.is_dir()
                        && let Some(set) = directories.as_mut()
                    {
                        set.insert(path.clone());
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    if ancestor && let Some(set) = missing.as_mut() {
                        set.insert(path.clone());
                    }
                    path.extend(components);
                    break;
                }
                Err(error) => return Err(error.into()),
            }
        }
        Ok(path)
    }

    #[tracing::instrument(name = "ninja.read_output_ownership", skip_all)]
    fn ownership(
        &self,
        mut directories: Option<&mut HashSet<PathBuf>>,
        verified: &HashSet<&Path>,
    ) -> Result<OutputOwnership> {
        let manifest = self.checked(Path::new(OUTPUT_MANIFEST))?;
        match fs::read(&manifest) {
            Ok(bytes) => {
                let ownership: OutputOwnership = serde_json::from_slice(&bytes)?;
                for artifact in ownership.values().flatten() {
                    validate_artifact(artifact)?;
                    if !verified.contains(artifact.as_path()) {
                        self.checked_with_directories(artifact, directories.as_deref_mut(), None)?;
                    }
                }
                Ok(ownership)
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(BTreeMap::new()),
            Err(error) => Err(error.into()),
        }
    }

    fn remove(&self, input: &Path) -> Result<()> {
        let path = self.checked(input)?;
        let result = if path.is_dir() && !path.is_symlink() {
            // Old manifests can claim a directory whose children have independent ownership.
            match fs::remove_dir(&path) {
                Err(error) if error.kind() == io::ErrorKind::DirectoryNotEmpty => return Ok(()),
                result => result,
            }
        } else {
            fs::remove_file(&path)
        };
        if let Err(error) = result
            && error.kind() != io::ErrorKind::NotFound
        {
            return Err(format!("cannot remove {}: {error}", input.display()).into());
        }
        if let Some(bundle) = input.ancestors().find(|ancestor| {
            ancestor.extension().is_some_and(|ext| ext == "app")
                && input.starts_with(ancestor.join("Contents"))
        }) {
            let bundle = self.path.join(bundle);
            for directory in path
                .ancestors()
                .skip(1)
                .take_while(|dir| dir.starts_with(&bundle))
            {
                match fs::remove_dir(directory) {
                    Ok(()) => {}
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                    Err(error) if error.kind() == io::ErrorKind::DirectoryNotEmpty => break,
                    Err(error) => return Err(error.into()),
                }
            }
        }
        Ok(())
    }

    #[tracing::instrument(name = "ninja.clean", skip_all, fields(target = target))]
    pub fn clean(&self, target: Option<&str>) -> Result<()> {
        let ownership = self.ownership(None, &HashSet::new())?;
        if ownership.is_empty() {
            return Ok(());
        }
        if let Some(target) = target {
            let outputs = ownership
                .get(target)
                .ok_or_else(|| format!("no recorded outputs for {target}"))?;
            for output in outputs {
                self.remove(output)?;
            }
        } else {
            for output in ownership.values().flatten() {
                self.remove(output)?;
            }
        }
        Ok(())
    }

    #[tracing::instrument(name = "ninja.publish", skip_all, fields(actions = plan.actions.len()))]
    pub fn publish(&self, plan: &BuildPlan, family: Family, pools: JobPools) -> Result<()> {
        let manifest = plan.emit(family, pools)?;
        self.publish_outputs(plan)?;
        write_changed(
            &self.checked(Path::new("build.ninja"))?,
            manifest.as_bytes(),
        )?;
        drop(manifest);
        self.publish_compilation_database(plan)
    }

    fn publish_outputs(&self, plan: &BuildPlan) -> Result<()> {
        self.publish_owned_outputs(plan, &plan.artifacts)
    }

    fn publish_owned_outputs(&self, plan: &BuildPlan, ownership: &OutputOwnership) -> Result<()> {
        let outputs = tracing::info_span!("ninja.validate_outputs").entered();
        let action_outputs: Vec<_> = plan.actions.iter().flat_map(|edge| &edge.outputs).collect();
        for output in &action_outputs {
            validate_artifact(output)?;
        }
        let paths: Vec<_> = action_outputs
            .iter()
            .copied()
            .chain(plan.files.keys())
            .map(PathBuf::as_path)
            .collect();
        let mut checked_directories = self.check_paths(&paths)?;
        drop(outputs);
        let files = tracing::info_span!("ninja.write_generated_files").entered();
        self.write_checked_files(&plan.files, &mut checked_directories)?;
        drop(files);
        let verified: HashSet<_> = action_outputs
            .into_iter()
            .chain(plan.files.keys())
            .map(PathBuf::as_path)
            .collect();
        self.reconcile_ownership(ownership, Some(&mut checked_directories), &verified)
    }

    fn reconcile_ownership(
        &self,
        ownership: &OutputOwnership,
        checked_directories: Option<&mut HashSet<PathBuf>>,
        verified: &HashSet<&Path>,
    ) -> Result<()> {
        let current: BTreeSet<_> = ownership.values().flatten().collect();
        for output in self
            .ownership(checked_directories, verified)?
            .values()
            .flatten()
        {
            if !current.contains(output) {
                self.remove(output)?;
            }
        }
        let recorded = self.checked(Path::new(OUTPUT_MANIFEST))?;
        write_changed(&recorded, &serde_json::to_vec(ownership)?)?;
        Ok(())
    }

    fn publish_compilation_database(&self, plan: &BuildPlan) -> Result<()> {
        write_changed(
            &self.checked(Path::new("compile_commands.json"))?,
            &self.compilation_database(plan)?,
        )
    }

    #[tracing::instrument(name = "ninja.render_compilation_database", skip_all)]
    fn compilation_database(&self, plan: &BuildPlan) -> Result<Vec<u8>> {
        let mut actions = plan
            .actions
            .iter()
            .filter(|action| action.operation.is_compilation())
            .peekable();
        if actions.peek().is_none() {
            return Ok(b"[]".to_vec());
        }
        let directory = native_path(self.path.clone());
        let encoded_directory = serde_json::to_vec(&directory)?;
        let mut bytes = Vec::with_capacity(4096);
        bytes.push(b'[');
        let mut previous: Vec<Option<(&str, std::ops::Range<usize>)>> = Vec::new();
        for (index, action) in actions.enumerate() {
            if index != 0 {
                bytes.push(b',');
            }
            bytes.extend_from_slice(b"\n  {\n    \"directory\": ");
            bytes.extend_from_slice(&encoded_directory);
            bytes.extend_from_slice(b",\n    \"file\": ");
            serde_json::to_writer(&mut bytes, &directory.join(&action.inputs[0]))?;
            bytes.extend_from_slice(b",\n    \"output\": ");
            serde_json::to_writer(&mut bytes, &directory.join(&action.outputs[0]))?;
            bytes.extend_from_slice(b",\n    \"arguments\": [\n      ");
            serde_json::to_writer(&mut bytes, path_text(&action.program)?)?;

            // Adjacent commands usually keep definitions and include paths at the same positions.
            previous.resize(action.arguments.len(), None);
            for (argument, slot) in action.arguments.iter().zip(&mut previous) {
                if let Some((text, encoded)) = slot
                    && *text == argument
                {
                    bytes.extend_from_within(encoded.clone());
                } else {
                    let start = bytes.len();
                    bytes.extend_from_slice(b",\n      ");
                    serde_json::to_writer(&mut bytes, argument)?;
                    *slot = Some((argument, start..bytes.len()));
                }
            }
            bytes.extend_from_slice(b"\n    ]\n  }");
        }
        bytes.extend_from_slice(b"\n]");
        Ok(bytes)
    }

    #[tracing::instrument(name = "ninja.run", skip_all, fields(jobs = jobs))]
    pub fn build<'a>(
        &self,
        ninja: &Path,
        tools: &Toolchain,
        targets: impl IntoIterator<Item = &'a str>,
        jobs: Option<usize>,
        verbose: bool,
    ) -> Result<ExitStatus> {
        let mut command: Command = tools.command(ninja);
        command.current_dir(&self.path);
        if let Some(jobs) = jobs {
            command.arg("-j").arg(jobs.to_string());
        }
        if verbose {
            command.arg("-v");
        }
        command.args(targets.into_iter().map(alias));
        Ok(command.status()?)
    }
}

pub fn native_path(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    if let Some(text) = path.to_str() {
        if let Some(unc) = text.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{unc}"));
        }
        if let Some(drive) = text.strip_prefix(r"\\?\") {
            return PathBuf::from(drive);
        }
    }
    path
}

pub(crate) fn reparse_point(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}
