// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;

use pep440_rs::{Operator, Version, VersionSpecifiers};
use serde::Deserialize;

use crate::Result;
use crate::discovery::optional_json;

#[derive(Default, Deserialize)]
#[serde(default)]
struct Manifest {
    default_third_party_folder: Option<PathBuf>,
    engines: Vec<Registration>,
    projects: Vec<Registration>,
    external_subdirectories: Vec<PathBuf>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Registration {
    Directory(PathBuf),
    Legacy { path: PathBuf },
}

impl Registration {
    fn path(&self) -> &Path {
        match self {
            Self::Directory(path) | Self::Legacy { path } => path,
        }
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Descriptor {
    project_name: String,
    engine_name: String,
    build: serde_json::Value,
    gem_name: String,
    gem_alt_name: String,
    #[serde(rename = "type")]
    gem_type: Option<String>,
    version: String,
    engine: String,
    engine_path: Option<PathBuf>,
    api_versions: BTreeMap<String, String>,
    projects: Vec<PathBuf>,
    external_subdirectories: Vec<PathBuf>,
    gem_names: Vec<Entry>,
    dependencies: Vec<Entry>,
    compatible_engines: Vec<String>,
    engine_api_dependencies: Vec<String>,
    provided_unique_service: Option<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Entry {
    Required(String),
    Detail {
        name: String,
        #[serde(default)]
        optional: bool,
    },
}

impl Entry {
    fn active(&self, include_optional: bool) -> Option<&str> {
        match self {
            Self::Required(name) => Some(name),
            Self::Detail { name, optional } if !optional || include_optional => Some(name),
            _ => None,
        }
    }
}

struct Requirement<'a> {
    name: &'a str,
    versions: VersionSpecifiers,
}

impl<'a> Requirement<'a> {
    fn parse(text: &'a str) -> Result<Self> {
        let split = text.find(['~', '=', '!', '<', '>']).unwrap_or(text.len());
        let (name, versions) = text.split_at(split);
        let name = name.trim();
        if name.is_empty() {
            return Err(format!("empty name in version requirement {text:?}").into());
        }
        Ok(Self {
            name,
            versions: versions
                .parse()
                .map_err(|error| format!("{text}: {error}"))?,
        })
    }

    fn accepts(&self, version: &Version) -> bool {
        if self.versions.is_empty() {
            return true;
        }
        // Python's SpecifierSet excludes prereleases unless a positive specifier opts in.
        let prereleases = self.versions.iter().any(|spec| {
            matches!(
                spec.operator(),
                Operator::Equal
                    | Operator::ExactEqual
                    | Operator::GreaterThanEqual
                    | Operator::LessThanEqual
                    | Operator::TildeEqual
            ) && spec.version().any_prerelease()
        });
        (!version.any_prerelease() || prereleases) && self.versions.contains(version)
    }
}

fn version(text: &str) -> Result<Version> {
    if text.is_empty() || text.starts_with('$') {
        return Ok("0.0.0".parse()?);
    }
    Ok(text.parse()?)
}

pub(crate) fn manifest_path() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(|home| PathBuf::from(home).join(".o3de/o3de_manifest.json"))
}

fn manifest() -> Result<Manifest> {
    match manifest_path() {
        Some(path) => Ok(optional_json(&path)?.unwrap_or_default()),
        None => Ok(Manifest::default()),
    }
}

pub(crate) fn installed_packages_root() -> Result<PathBuf> {
    let registered = manifest()?.default_third_party_folder;
    let directory = registered
        .or_else(|| std::env::home_dir().map(|home| home.join(".o3de/3rdParty")))
        .ok_or("cannot locate the O3DE third-party package directory")?;
    if !directory.is_absolute() {
        return Err("default_third_party_folder must be an absolute path".into());
    }
    Ok(directory.join("packages"))
}

pub fn path(root: &Path, requested: Option<&Path>) -> Result<Option<PathBuf>> {
    let Some(requested) = requested else {
        return Ok(root.join("project.json").is_file().then(|| root.to_owned()));
    };
    let directory = root.join(requested);
    if directory.join("project.json").is_file() {
        return Ok(Some(fs::canonicalize(directory)?));
    }
    if requested.components().count() != 1
        || !matches!(requested.components().next(), Some(Component::Normal(_)))
    {
        return Err(format!("no project.json at {}", directory.display()).into());
    }
    let name = requested
        .to_str()
        .ok_or("registered project name must use UTF-8")?;
    let request = Requirement::parse(name)?;
    let manifest = manifest()?;
    let engine: Descriptor = optional_json(&root.join("engine.json"))?.unwrap_or_default();
    let projects = manifest
        .projects
        .iter()
        .map(|p| p.path().to_owned())
        .chain(engine.projects.iter().map(|p| root.join(p)));
    let mut selected = None;
    for directory in projects {
        let Some(project) = optional_json::<Descriptor>(&directory.join("project.json"))? else {
            continue;
        };
        if project.project_name == request.name {
            let version = version(&project.version)?;
            if request.accepts(&version)
                && selected.as_ref().is_none_or(|(best, _)| version > *best)
            {
                selected = Some((version, fs::canonicalize(directory)?));
            }
        }
    }
    Ok(Some(
        selected
            .ok_or_else(|| format!("no registered project matches {name}"))?
            .1,
    ))
}

fn project_engine(
    project: &Path,
    config: &Descriptor,
    manifest: &Manifest,
) -> Result<Option<PathBuf>> {
    let user = optional_json::<Descriptor>(&project.join("user/project.json"))?;
    if let Some(path) = user.as_ref().and_then(|user| user.engine_path.as_ref()) {
        let path = fs::canonicalize(project.join(path))?;
        if !path.join("engine.json").is_file() {
            return Err(format!("no engine.json at {}", path.display()).into());
        }
        return Ok(Some(path));
    }
    let engine = user
        .as_ref()
        .map(|user| &user.engine)
        .filter(|name| !name.is_empty())
        .unwrap_or(&config.engine);
    let ancestor = project
        .ancestors()
        .skip(1)
        .find(|p| p.join("engine.json").is_file());
    if !engine.is_empty() {
        let request = Requirement::parse(engine)?;
        let mut selected = None;
        for registered in &manifest.engines {
            let directory = registered.path();
            let Some(config) = optional_json::<Descriptor>(&directory.join("engine.json"))? else {
                continue;
            };
            if config.engine_name != request.name {
                continue;
            }
            let version = version(&config.version)?;
            if !request.accepts(&version) {
                continue;
            }
            let directory = fs::canonicalize(directory)?;
            if project.starts_with(&directory) {
                return Ok(Some(directory));
            }
            if selected.as_ref().is_none_or(|(best, _)| version > *best) {
                selected = Some((version, directory));
            }
        }
        if let Some((_, directory)) = selected {
            return Ok(Some(directory));
        }
    }
    if let Some(directory) = ancestor {
        let config: Descriptor = optional_json(&directory.join("engine.json"))?.unwrap_or_default();
        if config
            .projects
            .iter()
            .any(|p| fs::canonicalize(directory.join(p)).is_ok_and(|p| p == project))
        {
            return Ok(Some(directory.into()));
        }
    }
    if !engine.is_empty() {
        return Err(format!(
            "no registered engine matches {engine} for {}",
            project.display()
        )
        .into());
    }
    Ok(None)
}

struct Candidate {
    path: PathBuf,
    version: Version,
    config: Descriptor,
}

#[derive(Default)]
struct Catalog {
    visited: BTreeSet<PathBuf>,
    children: BTreeMap<PathBuf, Vec<PathBuf>>,
    gems: BTreeMap<String, Vec<Rc<Candidate>>>,
}

impl Catalog {
    fn register(&mut self, path: &Path) -> Result<()> {
        let directory =
            fs::canonicalize(path).map_err(|error| format!("{}: {error}", path.display()))?;
        if directory.parent().is_none() || !directory.is_dir() {
            return Err(format!("invalid workspace source root {}", directory.display()).into());
        }
        if !self.visited.insert(directory.clone()) {
            return Ok(());
        }
        let mut config = None;
        for filename in ["gem.json", "project.json", "engine.json"] {
            config = optional_json::<Descriptor>(&directory.join(filename))?;
            if config.is_some() {
                break;
            }
        }
        let Some(config) = config else { return Ok(()) };
        let mut children = Vec::new();
        for child in &config.external_subdirectories {
            children.push(self.child(&directory, child)?);
        }
        self.children.insert(directory.clone(), children);
        if config.gem_name.is_empty() {
            return Ok(());
        }
        let candidate = Rc::new(Candidate {
            version: version(&config.version)?,
            path: directory,
            config,
        });
        if !candidate.config.gem_alt_name.is_empty()
            && candidate.config.gem_alt_name != candidate.config.gem_name
        {
            self.gems
                .entry(candidate.config.gem_alt_name.clone())
                .or_default()
                .push(candidate.clone());
        }
        self.gems
            .entry(candidate.config.gem_name.clone())
            .or_default()
            .push(candidate);
        Ok(())
    }

    fn child(&mut self, parent: &Path, relative: &Path) -> Result<PathBuf> {
        let child = fs::canonicalize(parent.join(relative))
            .map_err(|error| format!("{}: {error}", parent.join(relative).display()))?;
        if parent.starts_with(&child) {
            return Err(format!(
                "external directory {} is an ancestor of {}",
                child.display(),
                parent.display()
            )
            .into());
        }
        self.register(&child)?;
        Ok(child)
    }

    fn admitted(
        &self,
        mut pending: Vec<PathBuf>,
        excluded: &BTreeSet<PathBuf>,
    ) -> BTreeSet<PathBuf> {
        let mut result = BTreeSet::new();
        while let Some(path) = pending.pop() {
            if !excluded.contains(&path)
                && result.insert(path.clone())
                && let Some(children) = self.children.get(&path)
            {
                pending.extend(children.iter().cloned());
            }
        }
        result
    }
}

fn compatible(config: &Descriptor, engine: Option<&Descriptor>) -> Result<bool> {
    if config.compatible_engines.is_empty() && config.engine_api_dependencies.is_empty() {
        return Ok(true);
    }
    let Some(engine) = engine else {
        return Ok(false);
    };
    for text in &config.compatible_engines {
        let req = Requirement::parse(text)?;
        if req.name == engine.engine_name
            && (engine.version.is_empty() || req.accepts(&version(&engine.version)?))
        {
            return Ok(true);
        }
    }
    for text in &config.engine_api_dependencies {
        let req = Requirement::parse(text)?;
        let Some(value) = engine.api_versions.get(req.name) else {
            return Ok(false);
        };
        if !req.accepts(&version(value)?) {
            return Ok(false);
        }
    }
    Ok(!config.engine_api_dependencies.is_empty())
}

type Chosen<'a> = BTreeMap<&'a str, &'a Candidate>;

fn choose<'a>(
    catalog: &'a Catalog,
    engine: Option<&Descriptor>,
    mut pending: Vec<(&'a str, &'a str)>,
    mut chosen: Chosen<'a>,
    optional: bool,
    remaining: &mut usize,
) -> Result<Chosen<'a>> {
    'requirements: while let Some((text, parent)) = pending.pop() {
        *remaining = remaining
            .checked_sub(1)
            .ok_or("Gem dependency resolution exceeded its search limit")?;
        let req = Requirement::parse(text)?;
        let mut failure = format!("{parent} requires {text}, no compatible registered Gem");
        if let Some(candidate) = chosen.get(req.name) {
            if req.accepts(&candidate.version) {
                continue;
            }
            return Err(format!(
                "{parent} requires {text}, selected {}=={}",
                req.name, candidate.version
            )
            .into());
        }
        let candidates = catalog
            .gems
            .get(req.name)
            .map(Vec::as_slice)
            .unwrap_or_default();
        for (index, candidate) in candidates.iter().enumerate() {
            if !req.accepts(&candidate.version) || !compatible(&candidate.config, engine)? {
                continue;
            }
            if chosen
                .get(candidate.config.gem_name.as_str())
                .is_some_and(|other| other.path != candidate.path)
            {
                continue;
            }
            let dependencies = candidate
                .config
                .dependencies
                .iter()
                .filter_map(|dep| dep.active(optional))
                .map(|dep| (dep, req.name));
            if index + 1 == candidates.len() {
                chosen.insert(req.name, candidate);
                chosen.insert(&candidate.config.gem_name, candidate);
                pending.extend(dependencies);
                continue 'requirements;
            }
            let mut branch = chosen.clone();
            branch.insert(req.name, candidate);
            branch.insert(&candidate.config.gem_name, candidate);
            let mut rest = pending.clone();
            rest.extend(dependencies);
            match choose(catalog, engine, rest, branch, optional, remaining) {
                Ok(chosen) => return Ok(chosen),
                Err(error) => failure = error.to_string(),
            }
        }
        return Err(failure.into());
    }
    Ok(chosen)
}

fn resolve_enabled<'a>(
    entries: &'a [Entry],
    catalog: &'a Catalog,
    engine: Option<&Descriptor>,
    optional: bool,
) -> Result<Chosen<'a>> {
    let direct: BTreeSet<_> = entries
        .iter()
        .filter_map(|entry| entry.active(optional))
        .collect();
    // O3DE checks unique service providers among the explicitly enabled Gem requirements.
    let mut services = BTreeMap::new();
    for text in &direct {
        let name = Requirement::parse(text)?.name;
        for candidate in catalog.gems.get(name).into_iter().flatten() {
            if let Some(service) = candidate
                .config
                .provided_unique_service
                .as_deref()
                .filter(|s| !s.is_empty())
                && let Some(other) = services.insert(service, name)
            {
                return Err(format!(
                    "Gems {name} and {other} both provide unique service {service}"
                )
                .into());
            }
        }
    }
    let mut remaining = 2_000_000;
    choose(
        catalog,
        engine,
        direct
            .into_iter()
            .map(|entry| (entry, "workspace"))
            .collect(),
        BTreeMap::new(),
        optional,
        &mut remaining,
    )
}

fn dependency_order(chosen: &Chosen<'_>, optional: bool) -> Result<Vec<PathBuf>> {
    fn visit<'a>(
        candidate: &'a Candidate,
        chosen: &Chosen<'a>,
        optional: bool,
        seen: &mut BTreeSet<&'a Path>,
        result: &mut Vec<PathBuf>,
    ) -> Result<()> {
        if !seen.insert(&candidate.path) {
            return Ok(());
        }
        for entry in &candidate.config.dependencies {
            if let Some(text) = entry.active(optional) {
                visit(
                    chosen[Requirement::parse(text)?.name],
                    chosen,
                    optional,
                    seen,
                    result,
                )?;
            }
        }
        result.push(candidate.path.clone());
        Ok(())
    }
    let mut seen = BTreeSet::new();
    let mut result = Vec::new();
    for gem in chosen.values() {
        visit(gem, chosen, optional, &mut seen, &mut result)?;
    }
    Ok(result)
}

fn legacy_enabled(project: &Path, entries: &mut Vec<Entry>) -> Result<()> {
    for dir in ["Gem", "Gem/Code", "Code"] {
        let path = project.join(dir).join("enabled_gems.cmake");
        if !path.is_file() {
            continue;
        }
        let mut active = false;
        for line in fs::read_to_string(path)?.lines() {
            let mut line = line.split('#').next().unwrap_or_default().trim();
            if let Some(rest) = line.strip_prefix("set(ENABLED_GEMS") {
                active = true;
                line = rest;
            }
            if active {
                if let Some(rest) = line.strip_suffix(')') {
                    active = false;
                    line = rest;
                }
                entries.extend(
                    line.split_whitespace()
                        .map(|name| Entry::Required(name.trim_matches('"').to_owned())),
                );
            }
        }
        break;
    }
    Ok(())
}

pub struct Resolution {
    pub project: Option<PathBuf>,
    pub engine: Option<PathBuf>,
    pub(crate) engine_build_version: i64,
    pub roots: BTreeSet<PathBuf>,
    pub enabled_gems: BTreeMap<String, PathBuf>,
    pub ordered_gems: Vec<PathBuf>,
    pub(crate) asset_gems: Vec<String>,
    pub(crate) launcher_code_gems: BTreeMap<String, PathBuf>,
    pub(crate) excluded: BTreeSet<PathBuf>,
}

fn build_version(engine: Option<&Descriptor>) -> Result<i64> {
    let value = match std::env::var("O3DE_INSTALL_BUILD_VERSION") {
        Ok(value) if !value.is_empty() => value,
        _ => match engine.map(|engine| &engine.build) {
            Some(serde_json::Value::String(value)) => value.clone(),
            Some(value) if !value.is_null() => value.to_string(),
            _ => return Ok(0),
        },
    };
    Ok(value
        .parse()
        .map_err(|_| format!("invalid engine build number {value:?}"))?)
}

#[tracing::instrument(name = "project.resolve", skip_all)]
pub fn resolve(root: &Path, requested: Option<&Path>) -> Result<Resolution> {
    let project = path(root, requested)?;
    let manifest = manifest()?;
    let mut project_data = project
        .as_ref()
        .map(|path| optional_json::<Descriptor>(&path.join("project.json")))
        .transpose()?
        .flatten();
    let engine = if root.join("engine.json").is_file() {
        Some(root.to_owned())
    } else if let Some((directory, data)) = project.as_ref().zip(project_data.as_ref()) {
        project_engine(directory, data, &manifest)?
    } else {
        None
    };
    let engine_data = engine
        .as_ref()
        .map(|path| optional_json::<Descriptor>(&path.join("engine.json")))
        .transpose()?
        .flatten();
    let mut catalog = Catalog::default();
    // Equal-version candidates preserve Python's manifest, project, engine registration order.
    for directory in &manifest.external_subdirectories {
        if directory.join("gem.json").is_file() {
            catalog.register(directory)?;
        }
    }
    let root = fs::canonicalize(root)?;
    if root.parent().is_none() {
        return Err(format!("invalid workspace source root {}", root.display()).into());
    }
    let mut roots = BTreeSet::from([root]);
    let mut owned = BTreeSet::new();
    for (directory, descriptor) in [
        project.as_ref().zip(project_data.as_ref()),
        engine.as_ref().zip(engine_data.as_ref()),
    ]
    .into_iter()
    .flatten()
    {
        let directory = fs::canonicalize(directory)?;
        roots.insert(directory.clone());
        for rel in &descriptor.external_subdirectories {
            owned.insert(catalog.child(&directory, rel)?);
        }
    }
    let entries = if let Some((path, data)) = project.as_ref().zip(project_data.as_mut()) {
        legacy_enabled(path, &mut data.gem_names)?;
        data.gem_names.as_slice()
    } else {
        engine_data
            .as_ref()
            .map_or(&[][..], |engine| engine.gem_names.as_slice())
    };
    for candidates in catalog.gems.values_mut() {
        candidates.sort_by(|a, b| b.version.cmp(&a.version));
    }
    let (chosen, optional) = match resolve_enabled(entries, &catalog, engine_data.as_ref(), true) {
        Ok(chosen) => (chosen, true),
        Err(_) => (
            resolve_enabled(entries, &catalog, engine_data.as_ref(), false)?,
            false,
        ),
    };
    let ordered_gems = dependency_order(&chosen, optional)?;
    let enabled_gems: BTreeMap<_, _> = chosen
        .values()
        .map(|gem| (gem.config.gem_name.clone(), gem.path.clone()))
        .collect();
    let asset_gems = chosen
        .values()
        .filter(|gem| gem.config.gem_type.as_deref() == Some("Asset"))
        .map(|gem| gem.config.gem_name.clone())
        .collect();
    let launcher_code_gems = chosen
        .values()
        .filter(|gem| match gem.config.gem_type.as_deref() {
            Some("Code") => true,
            None => gem.path.join("Code").is_dir(),
            _ => false,
        })
        .map(|gem| (gem.config.gem_name.clone(), gem.path.clone()))
        .collect();
    // Engine and project targets can link APIs from Gems they do not load at runtime.
    let mut owned: Vec<_> = owned.into_iter().collect();
    let declared = catalog.admitted(owned.clone(), &BTreeSet::new());
    let mut excluded = BTreeSet::new();
    for (name, gems) in &catalog.gems {
        let selected = chosen.get(name.as_str()).copied().or_else(|| {
            gems.iter()
                .find(|gem| declared.contains(&gem.path))
                .map(Rc::as_ref)
        });
        for gem in gems {
            if enabled_gems.get(&gem.config.gem_name) != Some(&gem.path)
                && selected.is_none_or(|candidate| candidate.path != gem.path)
            {
                excluded.insert(gem.path.clone());
            }
        }
    }
    owned.extend(ordered_gems.iter().cloned());
    roots.extend(catalog.admitted(owned, &excluded));
    Ok(Resolution {
        project,
        engine,
        engine_build_version: build_version(engine_data.as_ref())?,
        roots,
        enabled_gems,
        ordered_gems,
        asset_gems,
        launcher_code_gems,
        excluded,
    })
}
