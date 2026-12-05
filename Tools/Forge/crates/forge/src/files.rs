// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::ffi::OsString;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
#[cfg(target_os = "linux")]
use std::sync::Mutex;

use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use serde::{Deserialize, Serialize};

use crate::Result;
use crate::model::Target;

pub(crate) fn publish_directory(source: &Path, destination: &Path) -> std::io::Result<()> {
    // Windows can briefly deny the rename after files inside the staging tree are closed.
    for delay in [15, 30, 60, 120, 240, 480, 960, 1920, 3840] {
        match fs::rename(source, destination) {
            Err(error) if cfg!(windows) && matches!(error.raw_os_error(), Some(5 | 32 | 33)) => {
                std::thread::sleep(std::time::Duration::from_millis(delay));
            }
            result => return result,
        }
    }
    fs::rename(source, destination)
}

pub(crate) fn is_asset_extension(extension: &str) -> bool {
    matches!(
        extension,
        "azsl"
            | "azsli"
            | "azasset"
            | "shader"
            | "lua"
            | "materialtype"
            | "pass"
            | "py"
            | "md"
            | "qss"
            | "svg"
            | "ts"
            | "bmp"
            | "cur"
            | "ico"
            | "rc2"
            | "png"
            | "ini"
            | "setreg"
            | "g4"
            | "tpl"
            | "ps1"
    )
}

/// File lists stay as selectors until their source root is available.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FileList {
    SystemHeaders,
    RuntimeFiles,
    UnityExclusions,
    LicenseFiles,
}

impl FileList {
    pub(crate) const FIELDS: &[(Self, &[&str])] = &[
        (Self::SystemHeaders, &["system_headers"]),
        (Self::RuntimeFiles, &["runtime_files"]),
        (Self::UnityExclusions, &["unity", "excluded_sources"]),
        (Self::LicenseFiles, &["attribution", "license_files"]),
    ];

    pub(crate) fn paths(self, target: &mut Target) -> Result<&mut Vec<PathBuf>> {
        Ok(match self {
            Self::SystemHeaders => &mut target.system_headers,
            Self::RuntimeFiles => &mut target.runtime_files,
            Self::UnityExclusions => &mut target.unity.excluded_sources,
            Self::LicenseFiles => {
                &mut target
                    .attribution
                    .as_mut()
                    .ok_or("license files require attribution")?
                    .license_files
            }
        })
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(untagged)]
pub enum FileSelection {
    Literal(PathBuf),
    Glob(Glob),
}

impl FileSelection {
    pub(crate) fn select(
        &self,
        index: &mut FileIndex,
        root: &Path,
        project: bool,
    ) -> Result<Vec<PathBuf>> {
        match self {
            Self::Literal(path) => Ok(vec![path.clone()]),
            Self::Glob(glob) => index.expand_glob(root, project, glob),
        }
    }
}

impl From<PathBuf> for FileSelection {
    fn from(path: PathBuf) -> Self {
        Self::Literal(path)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Glob {
    pub include: Vec<String>,
    #[serde(default)]
    pub exclude: Vec<String>,
}

impl Glob {
    pub(crate) fn matcher(&self) -> Result<FileMatcher> {
        if self.include.is_empty() {
            return Err("glob requires at least one include pattern".into());
        }
        Ok(FileMatcher {
            include: pattern_set(&self.include)?,
            exclude: pattern_set(&self.exclude)?,
        })
    }

    fn literal_directories(&self) -> Vec<PathBuf> {
        // Windows globs match case-insensitively, while directory spellings are read as-is.
        if cfg!(windows) {
            return vec![PathBuf::new()];
        }
        let directories = self.include.iter().map(|pattern| {
            pattern
                .trim_start_matches("./")
                .rsplit_once('/')
                .map_or("", |(directories, _)| directories)
                .split('/')
                .take_while(|part| {
                    !matches!(*part, "" | "." | "..")
                        && !part.contains(['*', '?', '[', ']', '{', '}', '\\'])
                })
                .collect::<PathBuf>()
        });
        let mut roots = Vec::new();
        for directory in directories.collect::<BTreeSet<_>>() {
            if !roots.iter().any(|root| directory.starts_with(root)) {
                roots.push(directory);
            }
        }
        roots
    }
}

pub(crate) struct FileMatcher {
    include: GlobSet,
    exclude: GlobSet,
}

impl FileMatcher {
    pub(crate) fn matches(&self, path: &Path) -> bool {
        self.include.is_match(path) && !self.exclude.is_match(path)
    }
}

fn pattern_set(patterns: &[String]) -> Result<GlobSet> {
    let mut builder = GlobSetBuilder::new();
    for pattern in patterns {
        let relative = pattern.trim_start_matches("./");
        if relative.is_empty()
            || Path::new(relative).components().any(|component| {
                matches!(
                    component,
                    Component::Prefix(_) | Component::RootDir | Component::ParentDir
                )
            })
        {
            return Err(
                format!("invalid glob {pattern:?}: expected a source-relative pattern").into(),
            );
        }
        builder.add(
            GlobBuilder::new(relative)
                .literal_separator(true)
                .backslash_escape(true)
                .case_insensitive(cfg!(windows))
                .build()
                .map_err(|error| format!("invalid glob {pattern:?}: {error}"))?,
        );
    }
    Ok(builder.build()?)
}

pub(crate) struct Entry {
    pub(crate) name: OsString,
    pub(crate) directory: bool,
}

#[derive(Default)]
pub(crate) struct DirectoryEntries {
    pub(crate) children: Vec<Entry>,
    pub(crate) workspace_boundary: bool,
    gem_descriptor: bool,
}

#[derive(Default)]
pub(crate) struct FileIndex {
    directories: BTreeMap<PathBuf, Arc<DirectoryEntries>>,
    trees: BTreeMap<(PathBuf, PathBuf, bool, bool), Vec<PathBuf>>,
    matches: BTreeMap<(PathBuf, bool, Glob), Vec<PathBuf>>,
    excluded: BTreeSet<PathBuf>,
    #[cfg(target_os = "linux")]
    pub(crate) known_files: KnownFiles,
    #[cfg(not(target_os = "linux"))]
    known_files: HashSet<OsString>,
}

#[cfg(target_os = "linux")]
#[derive(Clone, Default)]
// Canonicalization reuses these entries, so symlinks must stay out of the index.
pub(crate) struct KnownFiles(Arc<Mutex<HashSet<OsString>>>);

#[cfg(target_os = "linux")]
impl KnownFiles {
    pub(crate) fn remember(&self, path: &Path) {
        self.0.lock().unwrap().insert(path.as_os_str().to_owned());
    }

    pub(crate) fn contains(&self, name: &std::ffi::OsStr) -> bool {
        self.0.lock().unwrap().contains(name)
    }
}

impl FileIndex {
    pub(crate) fn excluding(excluded: BTreeSet<PathBuf>) -> Self {
        Self {
            excluded,
            ..Self::default()
        }
    }

    pub(crate) fn append_entries(&mut self, mut scanned: Self) {
        self.directories.append(&mut scanned.directories);
        #[cfg(target_os = "linux")]
        self.known_files
            .0
            .lock()
            .unwrap()
            .extend(scanned.known_files.0.lock().unwrap().drain());
    }

    pub(crate) fn is_file(&mut self, path: &Path) -> bool {
        if self.known_files.contains(path.as_os_str()) {
            return true;
        }
        #[cfg(target_os = "linux")]
        {
            fs::symlink_metadata(path).is_ok_and(|metadata| {
                if metadata.is_file() {
                    self.known_files.remember(path);
                    true
                } else {
                    metadata.is_symlink() && path.is_file()
                }
            })
        }
        #[cfg(not(target_os = "linux"))]
        {
            if !path.is_file() {
                return false;
            }
            self.known_files.insert(path.as_os_str().to_owned());
            true
        }
    }

    pub(crate) fn has_gem_descriptor(&self, directory: &Path) -> bool {
        self.directories.get(directory).map_or_else(
            || directory.join("gem.json").is_file(),
            |entries| entries.gem_descriptor,
        )
    }

    pub(crate) fn entries(&mut self, directory: &Path) -> Result<Arc<DirectoryEntries>> {
        if let Some(entries) = self.directories.get(directory) {
            return Ok(entries.clone());
        }
        let mut entries = DirectoryEntries::default();
        for entry in
            fs::read_dir(directory).map_err(|error| format!("{}: {error}", directory.display()))?
        {
            let entry = entry?;
            let name = entry.file_name();
            if !entries.gem_descriptor && name.as_encoded_bytes().eq_ignore_ascii_case(b"gem.json")
            {
                entries.gem_descriptor = directory.join("gem.json").is_file();
            }
            // A linked descriptor can mark a nested workspace even though links are never traversed.
            if !entries.workspace_boundary {
                entries.workspace_boundary = crate::discovery::WORKSPACE_MARKERS
                    .into_iter()
                    .chain([crate::discovery::TEMPLATE_MARKER])
                    .any(|marker| {
                        name.as_encoded_bytes()
                            .eq_ignore_ascii_case(marker.as_bytes())
                            && directory.join(marker).is_file()
                    });
            }
            #[cfg(windows)]
            let kind = {
                let metadata = entry.metadata()?;
                if crate::ninja::reparse_point(&metadata) {
                    continue;
                }
                metadata.file_type()
            };
            #[cfg(not(windows))]
            let kind = entry.file_type()?;
            #[cfg(target_os = "linux")]
            if kind.is_file() {
                self.known_files.remember(&directory.join(&name));
            }
            if kind.is_file() || kind.is_dir() {
                entries.children.push(Entry {
                    name,
                    directory: kind.is_dir(),
                });
            }
        }
        let entries = Arc::new(entries);
        self.directories
            .insert(directory.to_owned(), entries.clone());
        Ok(entries)
    }

    #[tracing::instrument(name = "files.expand_glob", level = "debug", skip_all)]
    fn expand_glob(&mut self, root: &Path, project: bool, glob: &Glob) -> Result<Vec<PathBuf>> {
        let key = (root.to_owned(), project, glob.clone());
        if let Some(matches) = self.matches.get(&key) {
            return Ok(matches.clone());
        }
        let matcher = glob.matcher()?;
        let include_assets = project
            && glob.include.iter().any(|pattern| {
                pattern
                    .split('/')
                    .take_while(|part| !part.contains(['*', '?', '[', '{']))
                    .any(|directory| directory.eq_ignore_ascii_case("assets"))
            });
        let directories = glob.literal_directories();
        let mut matches = Vec::new();
        for directory in &directories {
            matches.extend(
                self.files_under(root, directory, project, include_assets)?
                    .iter()
                    .filter(|path| matcher.matches(path))
                    .cloned(),
            );
        }
        if directories.len() > 1 {
            matches.sort_unstable();
        }
        if matches.is_empty() {
            return Err(format!(
                "glob matched no files in {}: include {:?}, exclude {:?}",
                root.display(),
                glob.include,
                glob.exclude
            )
            .into());
        }
        self.matches.insert(key, matches.clone());
        Ok(matches)
    }

    pub(crate) fn files(
        &mut self,
        root: &Path,
        project: bool,
        include_assets: bool,
    ) -> Result<&[PathBuf]> {
        self.files_under(root, Path::new(""), project, include_assets)
    }

    fn files_under(
        &mut self,
        root: &Path,
        prefix: &Path,
        project: bool,
        include_assets: bool,
    ) -> Result<&[PathBuf]> {
        let key = (root.to_owned(), prefix.to_owned(), project, include_assets);
        if !self.trees.contains_key(&key) {
            let _scan = tracing::debug_span!(
                "files.scan_tree",
                root = %root.display(),
                prefix = %prefix.display(),
            )
            .entered();
            let mut files = Vec::new();
            self.collect(
                root,
                Path::new(""),
                prefix,
                project,
                include_assets,
                &mut files,
            )?;
            files.sort();
            self.trees.insert(key.clone(), files);
        }
        Ok(&self.trees[&key])
    }

    fn collect(
        &mut self,
        root: &Path,
        relative: &Path,
        prefix: &Path,
        project: bool,
        include_assets: bool,
        files: &mut Vec<PathBuf>,
    ) -> Result<()> {
        let directory = root.join(relative);
        if project && self.excluded.contains(&directory) {
            return Ok(());
        }
        let entries = self.entries(&directory)?;
        if project
            && !relative.as_os_str().is_empty()
            && entries.children.iter().any(|entry| {
                !entry.directory
                    && (entry.name == "FORGE"
                        || entry.name == crate::sdk::TARGETS_FILE
                        || entry.name == "project.json"
                        || entry.name == "engine.json")
            })
        {
            return Ok(());
        }
        let required_directory = prefix
            .strip_prefix(relative)
            .ok()
            .and_then(|remaining| remaining.components().next());
        for entry in &entries.children {
            if required_directory
                .is_some_and(|required| !entry.directory || required.as_os_str() != entry.name)
            {
                continue;
            }
            let path = relative.join(&entry.name);
            if entry.directory {
                if !project
                    || !crate::discovery::ignored_directory_name(
                        Path::new(&entry.name),
                        include_assets,
                    )
                {
                    self.collect(root, &path, prefix, project, include_assets, files)?;
                }
            } else {
                files.push(path);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scanned_gem_descriptors_follow_filesystem_lookup_rules() -> Result<()> {
        let fixture = tempfile::tempdir()?;
        let root = fixture.path();
        for file in ["exact/gem.json", "uppercase/GEM.JSON"] {
            let path = root.join(file);
            fs::create_dir(path.parent().unwrap())?;
            fs::write(path, "{}")?;
        }
        #[cfg(unix)]
        {
            fs::create_dir(root.join("linked"))?;
            std::os::unix::fs::symlink("../exact/gem.json", root.join("linked/gem.json"))?;
        }
        let mut index = FileIndex::default();
        for directory in fs::read_dir(root)? {
            let directory = directory?.path();
            let expected = directory.join("gem.json").is_file();
            index.entries(&directory)?;
            assert_eq!(index.has_gem_descriptor(&directory), expected);
        }
        Ok(())
    }

    #[cfg(not(windows))]
    #[test]
    fn glob_walks_only_literal_directories_and_still_checks_package_boundaries() -> Result<()> {
        let fixture = tempfile::tempdir()?;
        let root = fixture.path();
        for file in [
            "src/a/first.cpp",
            "src/unused/never.cpp",
            "vendor/b/second.cpp",
            "vendor/b/ignored.cpp",
            "vendor/nested/FORGE",
            "vendor/nested/hidden.cpp",
            "unrelated/never.cpp",
        ] {
            let path = root.join(file);
            fs::create_dir_all(path.parent().unwrap())?;
            fs::write(path, "")?;
        }
        let mut index = FileIndex::default();
        let glob = Glob {
            include: vec![
                "./src/a/**/*.cpp".into(),
                "vendor/{b,nested}/*.cpp".into(),
                "src/a/first.cpp".into(),
            ],
            exclude: vec!["**/ignored.cpp".into()],
        };
        assert_eq!(
            index.expand_glob(root, true, &glob)?,
            [
                PathBuf::from("src/a/first.cpp"),
                PathBuf::from("vendor/b/second.cpp")
            ]
        );
        assert!(!index.directories.contains_key(&root.join("src/unused")));
        assert!(!index.directories.contains_key(&root.join("unrelated")));

        let nested = Glob {
            include: vec!["vendor/nested/*.cpp".into()],
            exclude: Vec::new(),
        };
        assert!(index.expand_glob(root, true, &nested).is_err());
        assert_eq!(
            index.expand_glob(root, false, &nested)?,
            [PathBuf::from("vendor/nested/hidden.cpp")]
        );
        Ok(())
    }

    #[test]
    fn glob_results_are_specific_to_the_root_and_search_mode() -> Result<()> {
        let fixture = tempfile::tempdir()?;
        let root = fixture.path();
        let nested = root.join("nested");
        fs::create_dir(&nested)?;
        fs::write(root.join("a.cpp"), "")?;
        fs::write(nested.join("FORGE"), "")?;
        fs::write(nested.join("z.cpp"), "")?;

        let mut index = FileIndex::default();
        let mut glob = Glob {
            include: vec!["**/*.cpp".into()],
            exclude: Vec::new(),
        };
        let own = [PathBuf::from("a.cpp")];
        assert_eq!(index.expand_glob(root, true, &glob)?, own);
        assert_eq!(
            index.expand_glob(root, false, &glob)?,
            [PathBuf::from("a.cpp"), PathBuf::from("nested/z.cpp")]
        );
        assert_eq!(index.expand_glob(root, true, &glob)?, own);
        assert_eq!(
            index.expand_glob(&nested, true, &glob)?,
            [PathBuf::from("z.cpp")]
        );
        glob.exclude.push("nested/**".into());
        assert_eq!(index.expand_glob(root, false, &glob)?, own);
        Ok(())
    }
}
