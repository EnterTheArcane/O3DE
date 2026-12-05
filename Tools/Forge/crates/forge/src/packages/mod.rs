// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, ExitStatus};

use bzip2::read::MultiBzDecoder;
use flate2::read::GzDecoder;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use xz2::read::XzDecoder;

use crate::Result;
#[cfg(target_os = "linux")]
use crate::files::KnownFiles;
use crate::files::{FileIndex, FileSelection, publish_directory};
use crate::frontend::BuildContext;
use crate::model::{Target, Workspace};
use crate::ninja::{BUILD_ROOT, BuildDirectory, digest, native_path};
use crate::toolchain::find_program;

mod oci;

pub type SourcePipeline = Vec<Box<dyn SourceStep>>;
pub type ResolveFiles<'a> = dyn FnMut(&FileSelection) -> Result<Vec<(PathBuf, PathBuf)>> + 'a;

#[typetag::serde(tag = "kind")]
pub trait SourceStep: std::fmt::Debug + Send + Sync {
    // An acquisition identifies its upstream for SPDX. Transformations have no upstream.
    fn provenance(&self) -> Option<(String, Option<&str>, String)> {
        None
    }

    fn resolve(
        &mut self,
        _build: &BuildContext<'_>,
        _resolve_files: &mut ResolveFiles<'_>,
    ) -> Result<String> {
        Ok(String::new())
    }

    fn cache_directory(&self) -> Option<String> {
        None
    }

    fn apply(&self, context: &SourceContext<'_>) -> Result<()>;
}

pub struct SourceContext<'a> {
    pub stage: &'a Path,
    pub source: &'a Path,
    pub offline: bool,
    pub package: Option<&'a str>,
}

#[derive(Debug)]
pub struct PreparedSource {
    steps: SourcePipeline,
    cache_key: PathBuf,
    package: Option<String>,
}

impl PreparedSource {
    pub(crate) fn resolve(
        mut steps: SourcePipeline,
        build: &BuildContext<'_>,
        package: Option<&str>,
        mut resolve_files: impl FnMut(&FileSelection) -> Result<Vec<(PathBuf, PathBuf)>>,
    ) -> Result<Self> {
        if steps.first().is_none_or(|step| step.provenance().is_none())
            || steps.iter().skip(1).any(|step| step.provenance().is_some())
        {
            return Err("source pipeline must start with exactly one acquisition step".into());
        }

        let mut inputs = Vec::new();
        for step in &mut steps {
            inputs.push(step.resolve(build, &mut resolve_files)?);
        }
        let directory = if steps.len() == 1 {
            steps[0].cache_directory()
        } else {
            None
        };
        let directory = match directory {
            Some(directory) => directory,
            None => format!(
                "pipeline-v1-{}",
                digest(&serde_json::to_vec(&(&steps, inputs))?)
            ),
        };

        Ok(Self {
            steps,
            cache_key: Path::new(BUILD_ROOT).join("Packages").join(directory),
            package: package.map(str::to_owned),
        })
    }

    pub(crate) fn source_path(&self, workspace: &Path) -> PathBuf {
        native_path(workspace.join(&self.cache_key).join("source"))
    }

    pub(crate) fn provenance(&self) -> (String, Option<&str>, String) {
        let (location, checksum, mut description) = self.steps[0].provenance().unwrap();
        if self.steps.len() > 1 {
            if !description.is_empty() {
                description.push(' ');
            }
            description.push_str("Build applies local transformations to the upstream source.");
        }
        (location, checksum, description)
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Archive {
    url: String,
    sha256: String,
    #[serde(
        default = "strip_top_directory_by_default",
        skip_serializing_if = "is_true"
    )]
    strip_top_directory: bool,
}

fn strip_top_directory_by_default() -> bool {
    true
}

fn is_true(value: &bool) -> bool {
    *value
}

#[typetag::serde(name = "archive")]
impl SourceStep for Archive {
    fn provenance(&self) -> Option<(String, Option<&str>, String)> {
        Some((self.url.clone(), Some(&self.sha256), String::new()))
    }

    fn resolve(&mut self, _: &BuildContext<'_>, _: &mut ResolveFiles<'_>) -> Result<String> {
        if self
            .url
            .strip_prefix("https://")
            .or_else(|| self.url.strip_prefix("http://"))
            .is_none_or(str::is_empty)
        {
            return Err("source archive URL must use HTTP or HTTPS".into());
        }
        validate_sha256(&self.sha256)?;
        Ok(String::new())
    }

    fn cache_directory(&self) -> Option<String> {
        // Preserve verified archive caches from before source pipelines.
        let format = if self.is_zip() {
            "zip"
        } else if self.is_xz() {
            "tar-xz"
        } else if self.is_bzip2() {
            "tar-bz2"
        } else {
            "tar-gz"
        };
        let mut name = format!("{format}-v1-{}", self.sha256);
        if !self.strip_top_directory {
            name.push_str("-flat");
        }
        Some(name)
    }

    fn apply(&self, context: &SourceContext<'_>) -> Result<()> {
        let archive = context.stage.join("archive");
        if let Some(legacy) = self
            .legacy_download(context.package)
            .filter(|path| path.is_file())
        {
            fs::copy(&legacy, &archive)?;
            if file_hash(&archive)? != self.sha256 {
                return Err(format!("mismatched SHA-256 at {}", legacy.display()).into());
            }
        } else {
            if context.offline {
                return Err(format!(
                    "no verified archive cached for SHA-256 {} while offline",
                    self.sha256
                )
                .into());
            }
            let status = download_http(&self.url, &archive)?;
            if !status.success() {
                return Err(format!("archive download failed with {status}: {}", self.url).into());
            }
            if file_hash(&archive)? != self.sha256 {
                return Err(format!("archive SHA-256 mismatch, expected {}", self.sha256).into());
            }
        }
        let mut output = ArchiveOutput::new(context.source);
        output.strip_top_directory = self.strip_top_directory;
        if self.is_zip() {
            extract_zip(&archive, output)
        } else if self.is_xz() {
            extract_tar(XzDecoder::new(File::open(&archive)?), output, None)
        } else if self.is_bzip2() {
            extract_tar(MultiBzDecoder::new(File::open(&archive)?), output, None)
        } else {
            extract_tar(GzDecoder::new(File::open(&archive)?), output, None)
        }
        .map_err(|error| format!("extract source archive: {error}").into())
    }
}

impl Archive {
    fn filename(&self) -> Option<&str> {
        let (_, location) = self.url.split_once("://")?;
        let path = location.split(['?', '#']).next()?;
        let (_, filename) = path.rsplit_once('/')?;
        Some(filename)
    }

    fn is_zip(&self) -> bool {
        self.filename()
            .and_then(|name| name.rsplit_once('.'))
            .is_some_and(|(_, extension)| {
                ["zip", "whl", "nupkg"]
                    .iter()
                    .any(|format| extension.eq_ignore_ascii_case(format))
            })
    }

    fn is_xz(&self) -> bool {
        self.filename()
            .is_some_and(|filename| filename.ends_with(".tar.xz"))
    }

    fn is_bzip2(&self) -> bool {
        self.filename()
            .is_some_and(|filename| filename.ends_with(".tar.bz2"))
    }

    fn legacy_download(&self, package: Option<&str>) -> Option<PathBuf> {
        let filename = self.filename()?;
        if !(filename.ends_with(".tar.gz") || self.is_zip() || self.is_xz() || self.is_bzip2())
            || !filename
                .bytes()
                .all(|ch| ch.is_ascii_alphanumeric() || b"._-".contains(&ch))
        {
            return None;
        }
        cached_download(package?, &self.sha256, filename)
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Git {
    url: String,
    revision: String,
}

#[typetag::serde(name = "git")]
impl SourceStep for Git {
    fn provenance(&self) -> Option<(String, Option<&str>, String)> {
        Some((
            self.url.clone(),
            None,
            format!("Git commit {}.", self.revision),
        ))
    }

    fn resolve(&mut self, _: &BuildContext<'_>, _: &mut ResolveFiles<'_>) -> Result<String> {
        validate_revision(&self.revision)?;
        if !["https://", "ssh://", "file://"].iter().any(|scheme| {
            self.url
                .strip_prefix(scheme)
                .is_some_and(|rest| !rest.is_empty())
        }) {
            return Err("Git repository must use HTTPS, SSH, or a file URL".into());
        }
        Ok(String::new())
    }

    fn cache_directory(&self) -> Option<String> {
        Some(format!("git-v1-{}", self.revision))
    }

    fn apply(&self, context: &SourceContext<'_>) -> Result<()> {
        if context.offline {
            return Err(format!(
                "no Git source cached for commit {} while offline",
                self.revision
            )
            .into());
        }
        acquire_git(self, context)
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct GitHub {
    repository: String,
    revision: String,
}

#[typetag::serde(name = "github")]
impl SourceStep for GitHub {
    fn provenance(&self) -> Option<(String, Option<&str>, String)> {
        Some((
            format!(
                "https://github.com/{}/archive/{}.tar.gz",
                self.repository, self.revision
            ),
            None,
            format!("Git commit {} from GitHub.", self.revision),
        ))
    }

    fn resolve(&mut self, _: &BuildContext<'_>, _: &mut ResolveFiles<'_>) -> Result<String> {
        let Some((owner, repository)) = self.repository.split_once('/') else {
            return Err("GitHub repository must use owner/repository form".into());
        };
        for component in [owner, repository] {
            if !valid_component(component)
                || !component
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
            {
                return Err("GitHub repository must use owner/repository form".into());
            }
        }
        validate_revision(&self.revision)?;
        Ok(String::new())
    }

    fn apply(&self, context: &SourceContext<'_>) -> Result<()> {
        let repository = format!("https://github.com/{}", self.repository);
        acquire_github(
            &format!(
                "https://codeload.github.com/{}/tar.gz/{}",
                self.repository, self.revision
            ),
            &Git {
                url: repository,
                revision: self.revision.clone(),
            },
            context,
        )
    }
}

fn acquire_github(url: &str, git: &Git, context: &SourceContext<'_>) -> Result<()> {
    if context.offline {
        return Err(format!(
            "no GitHub source cached for commit {} while offline",
            git.revision
        )
        .into());
    }
    let archive = context.stage.join("archive.tar.gz");
    let status = download_http(url, &archive)?;
    if status.success() {
        extract_gzip(&archive, context.source, Some(&git.revision))
    } else if matches!(status.code(), Some(5 | 6 | 7 | 18 | 22 | 28 | 52 | 55 | 56)) {
        eprintln!(
            "Forge: archive download failed with {status}. Trying pinned Git commit {}.",
            git.revision
        );
        acquire_git(git, context)
    } else {
        Err(format!("GitHub archive download failed with {status}: {url}").into())
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Patch {
    file: FileSelection,
    #[serde(skip)]
    patches: Vec<(PathBuf, Vec<u8>)>,
}

#[typetag::serde(name = "patch")]
impl SourceStep for Patch {
    fn resolve(
        &mut self,
        _: &BuildContext<'_>,
        resolve_files: &mut ResolveFiles<'_>,
    ) -> Result<String> {
        let mut paths = resolve_files(&self.file)?;
        paths.sort_by(|(left, _), (right, _)| left.cmp(right));
        self.patches.clear();
        let mut inputs = Vec::new();
        for (relative, absolute) in paths {
            let bytes =
                fs::read(&absolute).map_err(|error| format!("{}: {error}", absolute.display()))?;
            let name = relative
                .to_str()
                .ok_or_else(|| format!("patch path must use UTF-8: {}", relative.display()))?;
            inputs.push((name.replace(std::path::MAIN_SEPARATOR, "/"), digest(&bytes)));
            self.patches.push((relative, bytes));
        }
        if matches!(self.file, FileSelection::Literal(_))
            && let [(_, hash)] = inputs.as_slice()
        {
            return Ok(hash.clone());
        }
        Ok(digest(&serde_json::to_vec(&inputs)?))
    }

    fn apply(&self, context: &SourceContext<'_>) -> Result<()> {
        for (name, bytes) in &self.patches {
            apply_patch(context.stage, context.source, name, bytes)?;
        }
        Ok(())
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Move {
    from: FileSelection,
    to: PathBuf,
}

#[typetag::serde(name = "move")]
impl SourceStep for Move {
    fn resolve(&mut self, _: &BuildContext<'_>, _: &mut ResolveFiles<'_>) -> Result<String> {
        validate_move_path(&self.to)?;
        match &self.from {
            FileSelection::Literal(from) => {
                validate_move_path(from)?;
                if self.to.starts_with(from) {
                    return Err("a source move cannot place a path inside itself".into());
                }
                Ok(String::new())
            }
            FileSelection::Glob(glob) => {
                glob.matcher()?;
                // Staged file selection and destination name collisions depend on the host.
                Ok(format!("move-glob-v1-{}", std::env::consts::OS))
            }
        }
    }

    fn apply(&self, context: &SourceContext<'_>) -> Result<()> {
        let to = context.source.join(&self.to);
        match &self.from {
            FileSelection::Literal(from) => {
                if to.try_exists()? {
                    return Err(format!(
                        "source move destination already exists: {}",
                        self.to.display()
                    )
                    .into());
                }
                fs::create_dir_all(to.parent().unwrap())?;
                move_path(&context.source.join(from), &to)
            }
            FileSelection::Glob(_) => {
                let files = self
                    .from
                    .select(&mut FileIndex::default(), context.source, false)?;
                fs::create_dir_all(&to)?;
                // Reserve every basename before moving inputs. The staging filesystem decides name equivalence.
                for from in &files {
                    let destination = to.join(from.file_name().unwrap());
                    File::create_new(&destination).map_err(|error| {
                        format!(
                            "reserve source move destination {}: {error}",
                            destination.display()
                        )
                    })?;
                }
                for from in files {
                    move_path(
                        &context.source.join(&from),
                        &to.join(from.file_name().unwrap()),
                    )?;
                }
                Ok(())
            }
        }
    }
}

fn validate_move_path(path: &Path) -> Result<()> {
    if !path
        .to_str()
        .is_some_and(|path| path.split('/').all(valid_component))
    {
        return Err(format!("invalid source move path {}", path.display()).into());
    }
    Ok(())
}

fn move_path(from: &Path, to: &Path) -> Result<()> {
    fs::rename(from, to)
        .map_err(|error| format!("move {} to {}: {error}", from.display(), to.display()).into())
}

fn validate_revision(revision: &str) -> Result<()> {
    if revision.len() != 40 || !lowercase_hex(revision) {
        return Err("Git source requires a full lowercase commit ID".into());
    }
    Ok(())
}

fn validate_sha256(sha256: &str) -> Result<()> {
    if sha256.len() != 64 || !lowercase_hex(sha256) {
        return Err("source requires a lowercase SHA-256 digest".into());
    }
    Ok(())
}

fn lowercase_hex(value: &str) -> bool {
    value
        .bytes()
        .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

pub(crate) fn relative_path(path: &Path, source: &Path) -> Result<PathBuf> {
    if path.as_os_str().is_empty()
        || path
            .components()
            .any(|part| !matches!(part, Component::Normal(_) | Component::CurDir))
    {
        return Err(format!(
            "expected a path inside the source archive, got {}",
            path.display()
        )
        .into());
    }
    let mut resolved = source.to_path_buf();
    resolved.extend(
        path.components()
            .filter(|part| matches!(part, Component::Normal(_))),
    );
    Ok(resolved)
}

/// Reuse completed acquisitions and input checks across variants of one invocation.
#[derive(Default)]
pub struct Preparation {
    #[cfg(target_os = "linux")]
    pub(crate) files: KnownFiles,
    pub(crate) acquired: std::sync::Mutex<BTreeSet<PathBuf>>,
}

pub fn prepare(workspace: &Path, graph: &Workspace, targets: &[&str], offline: bool) -> Result<()> {
    Preparation::default().prepare(workspace, graph, targets, offline)
}

impl Preparation {
    #[tracing::instrument(name = "packages.prepare", skip_all, fields(targets = targets.len(), offline = offline))]
    pub fn prepare(
        &self,
        workspace: &Path,
        graph: &Workspace,
        targets: &[&str],
        offline: bool,
    ) -> Result<()> {
        let mut packaged_targets = Vec::new();
        let acquisition = targets.iter().try_for_each(|&name| {
            let target = &graph.targets[name];
            let Some(source) = &target.source else {
                return Ok(());
            };
            let directory = workspace.join(&source.cache_key);
            let acquired = self.acquired.lock().unwrap().contains(&directory);
            if !acquired {
                acquire(workspace, source, offline).map_err(|error| format!("{name}: {error}"))?;
                self.acquired.lock().unwrap().insert(directory);
            }
            packaged_targets.push((name, target));
            Ok(())
        });
        // Earlier targets can have invalid inputs even if a later acquisition fails.
        let _validation =
            tracing::info_span!("packages.validate_inputs", targets = packaged_targets.len())
                .entered();
        crate::parallel_batches(&packaged_targets, 16, |batch| {
            for &(name, target) in batch {
                validate_inputs(name, target, self)?;
            }
            Ok(())
        })?;
        acquisition
    }
}

fn validate_inputs(name: &str, target: &Target, preparation: &Preparation) -> Result<()> {
    let options = target.sources.options.values().chain(
        target
            .source_groups
            .iter()
            .filter_map(crate::model::Sources::cxx_options),
    );
    let source_files = target
        .sources
        .code_files()
        .chain(target.sources.supporting_files())
        .chain(
            target
                .python_scripts
                .iter()
                .flat_map(|script| script.files()),
        )
        .chain(&target.library_file)
        .chain(&target.static_archives)
        .chain(&target.export_file)
        .chain(&target.runtime_files)
        .chain(&target.system_headers)
        .chain(target.generated_headers.iter().map(|entry| &entry.input))
        .chain(&target.precompiled_header.file)
        .chain(
            options
                .clone()
                .filter_map(|options| options.precompiled_header.file.as_ref()),
        );
    validate_source_files(name, source_files, preparation)?;
    for entry in &target.runtime_data {
        #[cfg(target_os = "linux")]
        if preparation.files.contains(entry.input.as_os_str()) {
            continue;
        }
        if !entry
            .input
            .metadata()
            .is_ok_and(|metadata| metadata.is_file() || metadata.is_dir())
        {
            return Err(format!(
                "{name}: archive runtime data is missing {}",
                entry.input.display()
            )
            .into());
        }
    }
    for directory in target
        .includes
        .all()
        .chain(target.system_include_directories.all())
        .chain(options.flat_map(|options| {
            options
                .includes
                .iter()
                .chain(&options.system_include_directories)
        }))
    {
        if !directory.is_dir() {
            return Err(format!(
                "{name}: archive is missing include directory {}",
                directory.display()
            )
            .into());
        }
    }
    Ok(())
}

fn validate_source_files<'a>(
    name: &str,
    files: impl Iterator<Item = &'a PathBuf>,
    _preparation: &Preparation,
) -> Result<()> {
    #[cfg(target_os = "linux")]
    let (files, mut index) = {
        let files: Vec<_> = files.collect();
        let mut parents = std::collections::BTreeMap::<_, BTreeSet<_>>::new();
        for file in &files {
            if !_preparation.files.contains(file.as_os_str())
                && let Some((parent, name)) = file.parent().zip(file.file_name())
            {
                parents.entry(parent).or_default().insert(name);
            }
        }
        let mut index = FileIndex::default();
        index.known_files = _preparation.files.clone();
        for (directory, names) in parents {
            if names.len() < 4 {
                continue;
            }
            if let Ok(entries) = fs::read_dir(directory) {
                for entry in entries.filter_map(io::Result::ok) {
                    if names.contains(entry.file_name().as_os_str())
                        && entry.file_type().is_ok_and(|kind| kind.is_file())
                    {
                        index.known_files.remember(&entry.path());
                    }
                }
            }
        }
        (files, index)
    };
    for file in files {
        #[cfg(target_os = "linux")]
        let exists = index.is_file(file);
        #[cfg(not(target_os = "linux"))]
        let exists = file.is_file();
        if !exists {
            return Err(format!("{name}: archive sources are missing {}", file.display()).into());
        }
    }
    Ok(())
}

#[tracing::instrument(name = "packages.prepare_licenses", skip_all, fields(targets = targets.len(), offline = offline))]
pub fn prepare_licenses(
    workspace: &Path,
    graph: &Workspace,
    targets: &[&str],
    offline: bool,
) -> Result<()> {
    for &name in targets {
        let target = &graph.targets[name];
        if let Some(attribution) = &target.attribution
            && !attribution.source_license_files.is_empty()
        {
            let source = target
                .source
                .as_ref()
                .ok_or("source_license_files requires a source")?;
            acquire(workspace, source, offline).map_err(|error| format!("{name}: {error}"))?;
        }
    }
    Ok(())
}

#[tracing::instrument(
    name = "packages.acquire",
    level = "debug",
    skip_all,
    fields(package = pipeline.package.as_deref())
)]
fn acquire(workspace: &Path, pipeline: &PreparedSource, offline: bool) -> Result<()> {
    let cache = BuildDirectory::open_workspace(workspace, &pipeline.cache_key)
        .map_err(|error| format!("open package cache: {error}"))?;
    let installed = cache.checked(Path::new("source"))?;
    if installed.is_dir() {
        tracing::trace!("Prepared package cache hit");
        return Ok(());
    }
    if installed.exists() {
        return Err(format!("invalid package cache entry {}", installed.display()).into());
    }

    let stage = tempfile::tempdir_in(cache.path())
        .map_err(|error| format!("stage archive in {}: {error}", cache.path().display()))?;
    let extracted = stage.path().join("source");
    fs::create_dir(&extracted)?;
    let context = SourceContext {
        stage: stage.path(),
        source: &extracted,
        offline,
        package: pipeline.package.as_deref(),
    };
    let preparation = tracing::info_span!("packages.prepare_source").entered();
    for step in &pipeline.steps {
        step.apply(&context)?;
    }
    drop(preparation);
    publish_directory(&extracted, &installed).map_err(|error| {
        format!(
            "publish extracted archive to {}: {error}",
            installed.display()
        )
    })?;
    Ok(())
}

fn apply_patch(stage: &Path, source: &Path, name: &Path, bytes: &[u8]) -> Result<()> {
    let git = find_program("git")?;
    let stage = native_path(stage.into());
    let directory = format!(
        "--directory={}",
        source.file_name().unwrap().to_string_lossy()
    );
    fs::write(stage.join("package.patch"), bytes)?;
    let status = Command::new(&git)
        .current_dir(&stage)
        .env("GIT_CEILING_DIRECTORIES", stage.parent().unwrap())
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .args([
            "apply",
            "--no-index",
            "--whitespace=nowarn",
            &directory,
            "package.patch",
        ])
        .status()?;
    if !status.success() {
        return Err(format!("apply patch {}: Git exited with {status}", name.display()).into());
    }
    validate_patched_tree(source)
}

fn validate_patched_tree(directory: &Path) -> Result<()> {
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let name = entry.file_name();
        if !name.to_str().is_some_and(valid_component) {
            return Err(format!("unsupported patched path {}", entry.path().display()).into());
        }
        let kind = entry.file_type()?;
        if kind.is_dir() {
            validate_patched_tree(&entry.path())?;
        } else if !kind.is_file() {
            return Err(format!(
                "unsupported patched file type at {}",
                entry.path().display()
            )
            .into());
        }
    }
    Ok(())
}

#[tracing::instrument(name = "packages.download_http", skip_all)]
fn download_http(url: &str, download: &Path) -> Result<ExitStatus> {
    let curl = find_program("curl")?;
    let protocols = if url.starts_with("https://") {
        "=https"
    } else {
        "=http,https"
    };
    let status = Command::new(curl)
        .args([
            "-q",
            "--fail",
            "--silent",
            "--show-error",
            "--location",
            "--globoff",
            "--proto",
            protocols,
            "--proto-redir",
            protocols,
            "--max-redirs",
            "5",
            "--connect-timeout",
            "15",
            "--max-time",
            "300",
            "--retry",
            "2",
            "--output",
        ])
        .arg(download)
        .arg("--")
        .arg(url)
        .status()?;
    Ok(status)
}

fn extract_gzip(archive: &Path, source: &Path, revision: Option<&str>) -> Result<()> {
    extract_tar(
        GzDecoder::new(File::open(archive)?),
        ArchiveOutput::new(source),
        revision,
    )
    .map_err(|error| format!("extract source archive: {error}").into())
}

fn extract_tar(input: impl Read, output: ArchiveOutput<'_>, revision: Option<&str>) -> Result<()> {
    let mut input = extract(input, output, revision)?;
    io::copy(&mut input, &mut io::sink())?;
    Ok(())
}

fn acquire_git(source: &Git, context: &SourceContext<'_>) -> Result<()> {
    let revision = source.revision.as_str();
    let git = find_program("git")?;
    let stage = native_path(context.stage.into());
    let repo = stage.join("repository");
    let status = Command::new(&git)
        .current_dir(&stage)
        .args([
            "init",
            "--bare",
            "--quiet",
            "--template=",
            "--object-format=sha1",
        ])
        .arg("repository")
        .status()?;
    if !status.success() {
        return Err(format!("initializing Git source repository failed with {status}").into());
    }
    let status = Command::new(&git)
        .current_dir(&repo)
        .env("GIT_TERMINAL_PROMPT", "0")
        .args([
            "-c",
            "protocol.allow=never",
            "-c",
            "protocol.https.allow=always",
            "-c",
            "protocol.ssh.allow=always",
            "-c",
            "protocol.file.allow=always",
            "-c",
            "fetch.fsckObjects=true",
            "fetch",
            "--quiet",
            "--depth=1",
            "--no-tags",
            "--no-recurse-submodules",
            "--",
            &source.url,
            revision,
        ])
        .status()?;
    if !status.success() {
        return Err(format!("fetching Git commit {revision} failed with {status}").into());
    }
    let head = Command::new(&git)
        .current_dir(&repo)
        .args(["rev-parse", "--verify", "FETCH_HEAD^{commit}"])
        .output()?;
    if !head.status.success() || std::str::from_utf8(&head.stdout)?.trim() != revision {
        return Err(format!("Git did not fetch the pinned commit {revision}").into());
    }
    let status = Command::new(&git)
        .current_dir(&repo)
        .env("GIT_ATTR_NOSYSTEM", "1")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env(
            "GIT_CONFIG_GLOBAL",
            if cfg!(windows) { "NUL" } else { "/dev/null" },
        )
        .args([
            "-c",
            "core.attributesFile=",
            "-c",
            "core.autocrlf=false",
            "-c",
            "core.eol=lf",
        ])
        .args(["archive", "--format=tar", "--prefix=source/", "--output"])
        .arg("../source.tar")
        .arg(revision)
        .status()?;
    if !status.success() {
        return Err(format!("archiving Git commit {revision} failed with {status}").into());
    }
    extract(
        File::open(stage.join("source.tar"))?,
        ArchiveOutput::new(context.source),
        Some(revision),
    )?;
    Ok(())
}

fn cached_download(package: &str, digest: &str, filename: &str) -> Option<PathBuf> {
    if package.is_empty()
        || matches!(package, "." | "..")
        || !package
            .bytes()
            .all(|ch| ch.is_ascii_alphanumeric() || b"._-".contains(&ch))
    {
        return None;
    }
    let legacy_cache = std::env::var_os("LY_PACKAGE_DOWNLOAD_CACHE_LOCATION")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("LY_3RDPARTY_PATH")
                .map(|root| PathBuf::from(root).join("downloaded_packages"))
        })
        .or_else(|| {
            std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
                .map(|root| PathBuf::from(root).join(".o3de/3rdParty/downloaded_packages"))
        })?;
    let pinned_filename = format!("{digest}-{filename}");
    let name = legacy_cache.join(package).join(&pinned_filename);
    let flat = legacy_cache.join(filename);
    let python = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(|root| {
        PathBuf::from(root)
            .join(".o3de/Python/downloaded_packages")
            .join(filename)
    });
    [Some(name), Some(flat), python]
        .into_iter()
        .flatten()
        .find(|path| path.is_file())
        .or_else(|| {
            // CMake package names can differ from the directory containing Forge.
            fs::read_dir(legacy_cache)
                .ok()?
                .filter_map(std::result::Result::ok)
                .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
                .map(|entry| entry.path().join(&pinned_filename))
                .filter(|path| path.is_file())
                .min()
        })
}

pub(crate) fn file_hash(path: &Path) -> Result<String> {
    let mut hash = Sha256::new();
    let mut file = File::open(path)?;
    let mut buffer = [0; 64 * 1024];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hash.update(&buffer[..count]);
    }
    Ok(hash
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

fn extract<Input: Read>(
    input: Input,
    mut output: ArchiveOutput<'_>,
    revision: Option<&str>,
) -> Result<Input> {
    let mut archive = tar::Archive::new(input);
    let mut commit_verified = false;
    for entry in archive.entries()? {
        let mut entry = entry?;
        let kind = entry.header().entry_type();
        if kind.is_pax_global_extensions() {
            if let Some(extensions) = entry.pax_extensions()? {
                for extension in extensions {
                    let extension = extension?;
                    if extension.key_bytes() != b"comment" {
                        return Err("unsupported global archive metadata".into());
                    }
                    if let Some(expected) = revision {
                        if commit_verified || extension.value_bytes() != expected.as_bytes() {
                            return Err(
                                format!("archive commit ID mismatch, expected {expected}").into()
                            );
                        }
                        commit_verified = true;
                    }
                }
            }
            continue;
        }
        let bytes = entry.path_bytes().into_owned();
        let path = std::str::from_utf8(&bytes)?;
        if kind.is_symlink() {
            let target = entry
                .link_name_bytes()
                .ok_or("archive link has no target")?;
            output.write(
                path,
                ArchiveMember::Symlink(std::str::from_utf8(&target)?),
                &mut io::empty(),
            )?;
            continue;
        }
        let kind = if kind.is_dir() {
            ArchiveMember::Directory
        } else if kind.is_file() {
            ArchiveMember::File(entry.header().mode()? & 0o111 != 0)
        } else {
            ArchiveMember::Unsupported
        };
        output.write(path, kind, &mut entry)?;
    }
    if let Some(expected) = revision
        && !commit_verified
    {
        return Err(format!("archive is missing pinned commit ID {expected}").into());
    }
    output.finish()?;
    Ok(archive.into_inner())
}

fn extract_zip(archive: &Path, mut output: ArchiveOutput<'_>) -> Result<()> {
    let mut archive = zip::ZipArchive::new(File::open(archive)?)?;
    if archive.has_duplicate_names() {
        return Err("source archive has duplicate member paths".into());
    }
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index)?;
        let path = entry.name()?.into_owned();
        let mode = entry.unix_mode().unwrap_or_default();
        let mut link_target = String::new();
        let kind = match (entry.is_dir(), mode & 0o170000) {
            (false, 0o120000) => {
                entry.by_ref().take(4097).read_to_string(&mut link_target)?;
                if link_target.len() > 4096 {
                    return Err(format!("archive link target is too long at {path:?}").into());
                }
                ArchiveMember::Symlink(&link_target)
            }
            (true, 0 | 0o040000) => ArchiveMember::Directory,
            (false, 0 | 0o100000) => ArchiveMember::File(mode & 0o111 != 0),
            _ => ArchiveMember::Unsupported,
        };
        output.write(&path, kind, &mut entry)?;
    }
    output.finish()
}

enum ArchiveMember<'a> {
    Directory,
    Symlink(&'a str),
    File(bool),
    Unsupported,
}

struct ArchiveOutput<'a> {
    destination: &'a Path,
    root: Option<String>,
    has_files: bool,
    strip_top_directory: bool,
}

impl<'a> ArchiveOutput<'a> {
    fn new(destination: &'a Path) -> Self {
        Self {
            destination,
            root: None,
            has_files: false,
            strip_top_directory: true,
        }
    }

    fn write(&mut self, path: &str, kind: ArchiveMember<'_>, input: &mut impl Read) -> Result<()> {
        let path = path.trim_end_matches('/');
        let mut parts = path.split('/');
        if self.strip_top_directory {
            let prefix = parts.next().unwrap_or_default();
            if !valid_component(prefix) || self.root.as_deref().is_some_and(|root| root != prefix) {
                return Err(
                    format!("archive must have one enclosing directory, got {path:?}").into(),
                );
            }
            self.root.get_or_insert_with(|| prefix.to_owned());
        }
        let mut member = PathBuf::new();
        for component in parts {
            if !valid_component(component) {
                return Err(format!("unsupported archive member path {path:?}").into());
            }
            member.push(component);
        }
        let output = self.destination.join(&member);
        match kind {
            ArchiveMember::Directory => fs::create_dir_all(output)?,
            ArchiveMember::Symlink(target) => {
                // Omit upstream aliases. Reject links that would escape the extracted root.
                let mut depth = member
                    .parent()
                    .ok_or("invalid archive link path")?
                    .components()
                    .count();
                for component in target.split('/') {
                    match component {
                        "." => {}
                        ".." if depth > 0 => depth -= 1,
                        name if valid_component(name) => depth += 1,
                        _ => {
                            return Err(format!(
                                "unsafe archive link target {target:?} at {path:?}"
                            )
                            .into());
                        }
                    }
                }
            }
            ArchiveMember::File(executable) if output != self.destination => {
                fs::create_dir_all(output.parent().unwrap())?;
                let mut file = File::options()
                    .write(true)
                    .create_new(true)
                    .open(&output)
                    .map_err(|error| format!("{}: {error}", output.display()))?;
                io::copy(input, &mut file)
                    .map_err(|error| format!("{}: {error}", output.display()))?;
                if executable {
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        file.set_permissions(fs::Permissions::from_mode(0o755))?;
                    }
                }
                self.has_files = true;
            }
            _ => return Err(format!("unsupported archive member type at {path:?}").into()),
        }
        Ok(())
    }

    fn finish(self) -> Result<()> {
        if !self.has_files {
            return Err("source archive contains no files".into());
        }
        Ok(())
    }
}

fn valid_component(value: &str) -> bool {
    let valid = !value.is_empty()
        && !matches!(value, "." | "..")
        && !value.ends_with(['.', ' '])
        && !value.contains(['\\', ':', '\0']);
    if !valid || !cfg!(windows) {
        return valid;
    }
    let stem = value.split('.').next().unwrap().to_ascii_uppercase();
    !matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        && !stem
            .strip_prefix("COM")
            .or_else(|| stem.strip_prefix("LPT"))
            .is_some_and(|suffix| {
                matches!(
                    suffix,
                    "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::TcpListener;
    use std::time::Duration;

    #[cfg(target_os = "linux")]
    #[test]
    fn package_validation_reuses_regular_files_only_within_preparation() -> Result<()> {
        let fixture = tempfile::tempdir()?;
        let files = ["source.cpp", "other.cpp", "header.h", "options.ini"]
            .map(|name| fixture.path().join(name));
        let link = fixture.path().join("linked.cpp");
        let unrelated = fixture.path().join("unrelated.cpp");
        for file in files.iter().chain([&unrelated]) {
            fs::write(file, "")?;
        }
        std::os::unix::fs::symlink(&files[0], &link)?;

        let preparation = Preparation::default();
        validate_source_files("Profile", files.iter().chain([&link]), &preparation)?;
        assert!(
            files
                .iter()
                .all(|file| preparation.files.contains(file.as_os_str()))
        );
        assert!(!preparation.files.contains(link.as_os_str()));
        assert!(!preparation.files.contains(unrelated.as_os_str()));

        fs::remove_file(&files[0])?;
        let error = validate_source_files("Debug", [&link].into_iter(), &preparation)
            .unwrap_err()
            .to_string();
        assert!(error.contains("Debug: archive sources are missing"));
        assert!(
            validate_source_files("Release", [&files[0]].into_iter(), &Preparation::default())
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn package_file_resolution_retains_only_unacquired_targets() -> Result<()> {
        let fixture = tempfile::tempdir()?;
        let root = fixture.path();
        let mut workspace = Workspace::default();
        for name in ["Warm", "Pending"] {
            let source = std::sync::Arc::new(PreparedSource {
                steps: Vec::new(),
                cache_key: Path::new(BUILD_ROOT).join("Packages").join(name),
                package: None,
            });
            workspace.targets.insert(
                name.into(),
                Target {
                    runtime_data: vec![crate::model::RuntimeFile {
                        input: source.source_path(root).join("data"),
                        destination: "Assets".into(),
                        elf_runpath: None,
                        relocate_apple_rpath: None,
                    }],
                    source: Some(source),
                    ..Target::default()
                },
            );
        }
        let warm = &workspace.targets["Warm"].runtime_data[0].input;
        fs::create_dir_all(warm)?;
        fs::write(warm.join("asset.bin"), "warm asset")?;
        crate::discovery::resolve_acquired_files(&mut workspace, root)?;
        assert_eq!(
            workspace.pending_package_files,
            Some(BTreeSet::from(["Pending".into()]))
        );
        assert_eq!(
            workspace.targets["Warm"].runtime_data[0].destination,
            Path::new("Assets/asset.bin")
        );

        let pending = &workspace.targets["Pending"].runtime_data[0].input;
        fs::create_dir_all(pending)?;
        fs::write(pending.join("asset.bin"), "acquired asset")?;
        crate::discovery::resolve_acquired_files(&mut workspace, root)?;
        assert_eq!(workspace.pending_package_files, Some(BTreeSet::new()));
        assert_eq!(
            workspace.targets["Pending"].runtime_data[0].destination,
            Path::new("Assets/asset.bin")
        );
        Ok(())
    }

    #[test]
    fn variants_reuse_acquisitions_and_validate_their_own_inputs() -> Result<()> {
        let fixture = tempfile::tempdir()?;
        let root = fixture.path();
        let source = std::sync::Arc::new(PreparedSource {
            steps: Vec::new(),
            cache_key: Path::new(BUILD_ROOT).join("Packages/fixture"),
            package: None,
        });
        let directory = source.source_path(root);
        fs::create_dir_all(&directory)?;
        let mut graph = Workspace::default();
        graph.targets.insert(
            "Library".into(),
            Target {
                source: Some(source.clone()),
                ..Target::default()
            },
        );
        let preparation = Preparation::default();
        preparation.prepare(root, &graph, &["Library"], true)?;

        // A later acquisition would try to open the cache lock again.
        let lock = root.join(&source.cache_key).join(".BuildLock");
        fs::remove_file(&lock)?;
        fs::create_dir(&lock)?;
        preparation.prepare(root, &graph, &["Library"], true)?;
        assert!(prepare(root, &graph, &["Library"], true).is_err());

        graph.targets.get_mut("Library").unwrap().library_file = Some(directory.join("missing.a"));
        let error = preparation
            .prepare(root, &graph, &["Library"], true)
            .unwrap_err()
            .to_string();
        assert!(error.contains("archive sources are missing") && error.contains("missing.a"));
        Ok(())
    }

    #[test]
    fn cached_packages_report_the_earliest_invalid_target() -> Result<()> {
        let fixture = tempfile::tempdir()?;
        let root = fixture.path();
        let source = std::sync::Arc::new(PreparedSource {
            steps: Vec::new(),
            cache_key: Path::new(BUILD_ROOT).join("Packages/fixture"),
            package: None,
        });
        let directory = source.source_path(root);
        fs::create_dir_all(&directory)?;
        let archives: Vec<_> = (0..4)
            .map(|index| directory.join(format!("installed{index}.a")))
            .collect();
        for archive in &archives {
            fs::write(archive, [])?;
        }

        let mut graph = Workspace::default();
        let names: Vec<_> = (0..32).map(|index| format!("Library{index:02}")).collect();
        for name in &names {
            graph.targets.insert(
                name.clone(),
                Target {
                    source: Some(source.clone()),
                    static_archives: archives.clone(),
                    ..Target::default()
                },
            );
        }
        let targets: Vec<_> = names.iter().map(String::as_str).collect();
        prepare(root, &graph, &targets, true)?;

        let last = *targets.last().unwrap();
        let first = targets[0];
        let missing = directory.join("missing.a");
        graph.targets.get_mut(last).unwrap().static_archives[3] = missing.clone();
        let error = prepare(root, &graph, &targets, true)
            .unwrap_err()
            .to_string();
        assert!(
            error.starts_with(last) && error.contains("missing.a"),
            "{error}"
        );
        graph.targets.get_mut(first).unwrap().static_archives[3] = missing;
        let error = prepare(root, &graph, &targets, true)
            .unwrap_err()
            .to_string();
        assert!(
            error.starts_with(first) && error.contains("missing.a"),
            "{error}"
        );

        let invalid_cache = source.cache_key.join("invalid");
        fs::write(root.join(&invalid_cache), [])?;
        graph.targets.get_mut(last).unwrap().source = Some(std::sync::Arc::new(PreparedSource {
            steps: Vec::new(),
            cache_key: invalid_cache,
            package: None,
        }));
        let error = prepare(root, &graph, &targets, true)
            .unwrap_err()
            .to_string();
        assert!(
            error.starts_with(first) && error.contains("missing.a"),
            "{error}"
        );
        Ok(())
    }

    #[test]
    fn zip_archives_extract_all_directories_and_reject_unsafe_members() -> Result<()> {
        let fixture = tempfile::tempdir()?;
        let archive = fixture.path().join("source.zip");
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        let mut zip = zip::ZipWriter::new(File::create(&archive)?);
        zip.add_symlink("wrapped/docs/current", "../src/value.h", options)?;
        for name in ["wrapped/src/value.h", "wrapped/docs/readme.txt"] {
            zip.start_file(name, options)?;
            zip.write_all(b"contents")?;
        }
        zip.finish()?;
        let destination = fixture.path().join("source");
        extract_zip(&archive, ArchiveOutput::new(&destination))?;
        assert_eq!(fs::read(destination.join("src/value.h"))?, b"contents");
        assert_eq!(fs::read(destination.join("docs/readme.txt"))?, b"contents");
        assert!(fs::symlink_metadata(destination.join("docs/current")).is_err());

        let mut zip = zip::ZipWriter::new(File::create(&archive)?);
        zip.add_symlink("wrapped/link", "../outside", options)?;
        zip.finish()?;
        let error = extract_zip(&archive, ArchiveOutput::new(&destination)).unwrap_err();
        assert!(error.to_string().contains("unsafe archive link target"));
        assert!(!destination.join("link").exists());
        Ok(())
    }

    #[test]
    fn zip_archives_reject_duplicate_member_paths() -> Result<()> {
        let fixture = tempfile::tempdir()?;
        let archive = fixture.path().join("source.zip");
        let mut zip = zip::ZipWriter::new(io::Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default();
        for name in ["wrapped/one", "wrapped/two"] {
            zip.start_file(name, options)?;
            zip.write_all(b"contents")?;
        }
        let mut bytes = zip.finish()?.into_inner();
        let member = b"wrapped/two";
        let offsets: Vec<_> = bytes
            .windows(member.len())
            .enumerate()
            .filter_map(|(index, bytes)| (bytes == member).then_some(index))
            .collect();
        assert_eq!(offsets.len(), 2);
        for offset in offsets {
            bytes[offset..offset + member.len()].copy_from_slice(b"wrapped/one");
        }
        fs::write(&archive, bytes)?;

        let destination = fixture.path().join("source");
        let error = extract_zip(&archive, ArchiveOutput::new(&destination)).unwrap_err();
        assert!(error.to_string().contains("duplicate member paths"));
        assert!(!destination.exists());
        Ok(())
    }

    #[test]
    fn github_fallback_preserves_the_export_and_rejects_integrity_errors() -> Result<()> {
        let fixture = tempfile::tempdir()?;
        let repository = fixture.path().join("upstream");
        fs::create_dir(&repository)?;
        let git_command = |args: &[&str]| -> Result<String> {
            let result = Command::new(find_program("git")?)
                .current_dir(&repository)
                .args([
                    "-c",
                    "user.name=Forge Test",
                    "-c",
                    "user.email=forge@example.invalid",
                ])
                .args(args)
                .output()?;
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            Ok(String::from_utf8(result.stdout)?.trim().into())
        };
        git_command(&["init", "--quiet", "--template=", "--object-format=sha1"])?;
        fs::create_dir(repository.join("include"))?;
        fs::write(repository.join("include/file.h"), "#define VALUE 19\n")?;
        fs::write(repository.join(".gitattributes"), "ignored export-ignore\n")?;
        fs::write(repository.join("ignored"), "out of export")?;
        git_command(&["add", "."])?;
        git_command(&["commit", "--quiet", "--no-gpg-sign", "-m", "initial"])?;
        let revision = git_command(&["rev-parse", "HEAD"])?;
        git_command(&[
            "archive",
            "--format=tar.gz",
            "--prefix=wrapped/",
            "-o",
            "../archive.tar.gz",
            "HEAD",
        ])?;
        let pinned = fs::read(fixture.path().join("archive.tar.gz"))?;

        fs::write(repository.join("include/file.h"), "#define VALUE 99\n")?;
        git_command(&["commit", "--quiet", "--no-gpg-sign", "-am", "later"])?;
        git_command(&[
            "archive",
            "--format=tar.gz",
            "--prefix=wrapped/",
            "-o",
            "../archive.tar.gz",
            "HEAD",
        ])?;
        let wrong_commit = fs::read(fixture.path().join("archive.tar.gz"))?;

        let repository = repository.to_str().unwrap().replace('\\', "/");
        let scheme = if cfg!(windows) { "file:///" } else { "file://" };
        let git = Git {
            url: format!("{scheme}{repository}"),
            revision,
        };
        for (response, bytes, expected_error) in [
            ("200 OK", pinned.as_slice(), None),
            ("404 Not Found", &[][..], None),
            (
                "200 OK",
                wrong_commit.as_slice(),
                Some("archive commit ID mismatch"),
            ),
            (
                "200 OK",
                b"invalid archive".as_slice(),
                Some("extract source archive"),
            ),
        ] {
            let listener = TcpListener::bind("127.0.0.1:0")?;
            let address = listener.local_addr()?;
            let stage = tempfile::tempdir_in(fixture.path())?;
            let source = stage.path().join("source");
            fs::create_dir(&source)?;
            let context = SourceContext {
                stage: stage.path(),
                source: &source,
                offline: false,
                package: None,
            };
            std::thread::scope(|scope| -> Result<()> {
                let server = scope.spawn(move || -> Result<()> {
                    listener.set_nonblocking(true)?;
                    let deadline = std::time::Instant::now() + Duration::from_secs(5);
                    let mut client = loop {
                        match listener.accept() {
                            Ok((client, _)) => break client,
                            Err(error)
                                if error.kind() == io::ErrorKind::WouldBlock
                                    && std::time::Instant::now() < deadline =>
                            {
                                std::thread::sleep(Duration::from_millis(10));
                            }
                            Err(error) => return Err(error.into()),
                        }
                    };
                    client.set_nonblocking(false)?;
                    client.set_read_timeout(Some(Duration::from_secs(5)))?;
                    let mut request = Vec::new();
                    while !request.ends_with(b"\r\n\r\n") && request.len() < 8192 {
                        let mut byte = [0];
                        client.read_exact(&mut byte)?;
                        request.push(byte[0]);
                    }
                    write!(
                        client,
                        "HTTP/1.1 {response}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        bytes.len()
                    )?;
                    client.write_all(bytes)?;
                    Ok(())
                });
                let result = acquire_github(&format!("http://{address}/archive"), &git, &context);
                server.join().expect("HTTP fixture panicked")?;
                if let Some(error) = expected_error {
                    let diagnostic = result.unwrap_err().to_string();
                    assert!(diagnostic.contains(error), "{diagnostic}");
                } else {
                    result?;
                    assert_eq!(
                        fs::read(source.join("include/file.h"))?,
                        b"#define VALUE 19\n"
                    );
                    assert!(source.join(".gitattributes").is_file());
                    assert!(!source.join("ignored").exists());
                }
                Ok(())
            })?;
        }
        Ok(())
    }
}
