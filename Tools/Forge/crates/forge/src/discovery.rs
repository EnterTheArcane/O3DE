// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use serde::Deserialize;

use crate::Result;
use crate::autogen::AutogenFamily;
use crate::files::{FileIndex, FileList, FileSelection};
use crate::frontend::{self, BuildContext, Declaration, Declarations};
use crate::model::{
    Compatibility, CompileDefinition, GemProducts, Kind, RuntimeFile, SourceKind, Target,
    Visibility, Workspace,
};
use crate::packages::PreparedSource;

const MULTIPLAYER_TEMPLATE_PROVIDER: &str = "Gem/Multiplayer.Unified.Static";
const SCRIPT_CANVAS_TEMPLATE_PROVIDER: &str = "Gem/ScriptCanvas.API";

#[derive(Default, Deserialize)]
struct Descriptor {
    restricted: Option<String>,
}

#[derive(Default, Deserialize)]
struct Manifest {
    #[serde(default)]
    restricted: Vec<PathBuf>,
}

#[derive(Deserialize)]
struct Restricted {
    restricted_name: String,
}

#[derive(Deserialize)]
struct GemDescriptor {
    gem_name: String,
    #[serde(default)]
    version: String,
}

#[tracing::instrument(name = "workspace.find_root", skip_all)]
pub fn root(current: &Path, requested: Option<&Path>) -> Result<PathBuf> {
    let current = fs::canonicalize(requested.unwrap_or(current))?;
    if requested.is_some() {
        if marker(&current).is_some() {
            return Ok(current);
        }
    } else if let Some(directory) = current.ancestors().find(|path| marker(path).is_some()) {
        return Ok(directory.into());
    }
    Err(format!(
        "no engine.json or project.json workspace at {}",
        current.display()
    )
    .into())
}

pub fn source_roots(root: &Path, project: Option<&Path>) -> Result<BTreeSet<PathBuf>> {
    Ok(crate::project::resolve(root, project)?.roots)
}

pub fn load(
    root: &Path,
    project: Option<&Path>,
    build: &BuildContext<'_>,
    cache: Option<&Path>,
) -> Result<Workspace> {
    let mut session = Session::scan(root, project, frontend::Session::default)?;
    load_with_session(build, cache, &mut session)
}

pub struct Session<'a> {
    root: &'a Path,
    resolution: crate::project::Resolution,
    packages: Vec<PathBuf>,
    overlays: BTreeSet<PathBuf>,
    files: FileIndex,
    paths: SourcePaths,
    frontends: Vec<frontend::Session>,
}

impl<'a> Session<'a> {
    /// Use the same regular-file snapshot for discovery and package validation.
    pub fn package_preparation(&self) -> crate::packages::Preparation {
        crate::packages::Preparation {
            #[cfg(target_os = "linux")]
            files: self.files.known_files.clone(),
            ..Default::default()
        }
    }

    pub fn for_variants(root: &'a Path, project: Option<&Path>) -> Result<Self> {
        Self::scan(root, project, frontend::Session::for_variants)
    }

    #[tracing::instrument(name = "workspace.discover", skip_all)]
    fn scan(
        root: &'a Path,
        project: Option<&Path>,
        frontend: fn() -> frontend::Session,
    ) -> Result<Self> {
        let resolution = crate::project::resolve(root, project)?;
        let SourceScan {
            packages,
            overlays,
            files,
            #[cfg(target_os = "linux")]
            directories,
        } = SourceScan::collect(&resolution.roots, &resolution.excluded)?;
        for overlay in &overlays {
            if !overlay
                .ancestors()
                .nth(3)
                .is_some_and(|package| packages.contains(&package.join("FORGE")))
            {
                return Err(format!(
                    "{}: platform contribution has no base FORGE",
                    overlay.display()
                )
                .into());
            }
        }
        let paths = SourcePaths {
            #[cfg(target_os = "linux")]
            known_files: files.known_files.clone(),
            #[cfg(target_os = "linux")]
            known_directories: directories,
            ..SourcePaths::default()
        };
        let workers = std::thread::available_parallelism()
            .map_or(1, |n| n.get().min(3))
            .min(packages.len().div_ceil(32))
            .max(1);
        Ok(Self {
            root,
            resolution,
            packages: packages.into_iter().collect(),
            overlays,
            files,
            paths,
            frontends: std::iter::repeat_with(frontend).take(workers).collect(),
        })
    }
}

#[tracing::instrument(
    name = "workspace.load",
    skip_all,
    fields(platform = %build.target.platform, architecture = %build.target.architecture.name(), configuration = %build.configuration)
)]
pub fn load_with_session(
    build: &BuildContext<'_>,
    cache: Option<&Path>,
    session: &mut Session<'_>,
) -> Result<Workspace> {
    if build.target.platform.is_empty()
        || !build
            .target
            .platform
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte))
    {
        return Err(format!("invalid target platform {:?}", build.target.platform).into());
    }
    let Session {
        root,
        resolution,
        packages,
        overlays,
        files,
        paths,
        frontends,
    } = session;
    let root = *root;
    let resolved_build = BuildContext {
        engine_build_version: resolution.engine_build_version,
        ..build.clone()
    };
    let build = &resolved_build;
    let roots = &resolution.roots;
    let mut workspace = Workspace {
        source_workspace: root.to_owned(),
        engine_root: resolution.engine.clone(),
        project_root: resolution.project.clone(),
        ..Workspace::default()
    };
    let mut origins = BTreeMap::<String, PathBuf>::new();
    let mut declared_gems = BTreeSet::new();
    let mut installed_packages = None;
    let mut gem_loading = BTreeMap::new();
    let mut prepared = frontend::load_batches(frontends, packages, build, cache)
        .into_iter()
        .flatten();
    let frontend = &mut frontends[0];
    for definition in packages.iter() {
        let _definition =
            tracing::debug_span!("workspace.definition", path = %definition.display()).entered();
        let base = definition.parent().unwrap();
        let resolve = |path: &Path| paths.resolve(path, base, roots);
        let Declarations {
            mut targets,
            pytests,
            gem,
            gem_loading: bindings,
        } = match prepared.next() {
            Some(result) => result?,
            None => frontend.load(definition, build, cache)?,
        };
        for (name, declaration) in pytests {
            let mut test = declaration.test;
            test.incompatibility = incompatibility(&declaration.compatibility, build);
            if test.incompatibility.is_none()
                && test.requires_assets()
                && workspace.project_root.is_none()
            {
                test.incompatibility = Some("requires a configured project".into());
            }
            if test.incompatibility.is_none() {
                test.path = resolve(&test.path)
                    .map_err(|error| format!("{}: {name}: {error}", definition.display()))?;
                if !test.path.exists() {
                    return Err(format!(
                        "{name}: test path {} does not exist",
                        test.path.display()
                    )
                    .into());
                }
            }
            if workspace.pytests.insert(name.clone(), test).is_some() {
                return Err(format!("{}: duplicate Pytest {name}", definition.display()).into());
            }
        }
        let gem_root = base.ancestors().find(|parent| {
            roots.iter().any(|root| parent.starts_with(root)) && files.has_gem_descriptor(parent)
        });
        // A Gem-root definition can explicitly declare no targets for this platform.
        if let Some(gem_root) = gem_root
            && (base == gem_root || gem.is_some() || !targets.is_empty())
        {
            declared_gems.insert(gem_root.to_owned());
        }
        if targets.values().any(|target| target.extension) {
            return Err(format!(
                "{}: TargetExtension belongs under Platform/<platform>/FORGE",
                definition.display()
            )
            .into());
        }
        if definition
            .file_name()
            .is_some_and(|name| name == crate::sdk::TARGETS_FILE)
            && files
                .entries(base)?
                .children
                .iter()
                .any(|entry| !entry.directory && entry.name == crate::spdx::SDK_ATTRIBUTION_FILE)
        {
            let path = base.join(crate::spdx::SDK_ATTRIBUTION_FILE);
            let data = fs::read(&path).map_err(|error| format!("{}: {error}", path.display()))?;
            let attribution: crate::spdx::SdkAttribution = serde_json::from_slice(&data)
                .map_err(|error| format!("{}: {error}", path.display()))?;
            if let Some(name) = attribution.keys().find(|name| !targets.contains_key(*name)) {
                return Err(format!("{}: unknown SDK target {name}", path.display()).into());
            }
            workspace.sdk_attribution.extend(attribution);
        }
        for target in targets.values_mut() {
            target.target.incompatibility = incompatibility(&target.compatibility, build);
        }
        let proposed = base
            .join("Platform")
            .join(build.target.platform)
            .join("FORGE");
        let outside = restricted_overlay(base, build.target.platform)?;
        let (overlay, allowed) = if overlays.contains(&proposed) {
            if let Some((shadowed, _)) = &outside {
                eprintln!(
                    "Forge: {} takes precedence over {}",
                    proposed.display(),
                    shadowed.display()
                );
            }
            (Some(proposed), None)
        } else if let Some((path, root)) = outside {
            (Some(path), Some(root))
        } else {
            (None, None)
        };
        let extensions = if let Some(overlay) = &overlay {
            let Declarations {
                targets: extensions,
                pytests,
                gem,
                gem_loading,
            } = frontend.load(overlay, build, cache)?;
            if gem.is_some() || !gem_loading.is_empty() || !pytests.is_empty() {
                return Err(format!(
                    "{}: a platform contribution must use TargetExtension",
                    overlay.display()
                )
                .into());
            }
            for (name, extension) in &extensions {
                if !extension.extension {
                    return Err(
                        format!("{}: {name} must use TargetExtension", overlay.display()).into(),
                    );
                }
                let receiver = targets.get_mut(name).ok_or_else(|| {
                    format!(
                        "{}: {name} has no declaration in {}",
                        overlay.display(),
                        definition.display()
                    )
                })?;
                if receiver.target.incompatibility.is_none()
                    && let Some(reason) = incompatibility(&extension.compatibility, build)
                {
                    receiver.target.incompatibility =
                        Some(format!("{}: {reason}", overlay.display()));
                }
            }
            extensions
        } else {
            BTreeMap::new()
        };
        gem_loading.extend(
            bindings
                .into_iter()
                .filter(|(app, _)| targets[app].target.incompatibility.is_none()),
        );
        for (name, target) in &mut targets {
            if target.target.incompatibility.is_some() {
                continue;
            }
            if let Some(source) = target.source.take() {
                let source = PreparedSource::resolve(
                    source,
                    build,
                    base.file_name().and_then(|name| name.to_str()),
                    |selection| {
                        selection
                            .select(files, base, true)?
                            .into_iter()
                            .map(|path| {
                                let resolved = resolve(&path)?;
                                Ok((path, resolved))
                            })
                            .collect()
                    },
                )
                .map_err(|error| format!("{}: {name}: {error}", definition.display()))?;
                let source_path = source.source_path(root);
                resolve_path_fields(&mut target.target, &source_path, |path| {
                    crate::packages::relative_path(path, &source_path)
                })?;
                resolve_source_groups(&mut target.target, files, &source_path, false, |path| {
                    crate::packages::relative_path(path, &source_path)
                })?;
                for library in target
                    .target
                    .library_file
                    .iter_mut()
                    .chain(&mut target.target.static_archives)
                {
                    *library = crate::packages::relative_path(library, &source_path)?;
                }
                resolve_attribution(&mut target.target, resolve)?;
                if let Some(selectors) = target
                    .target
                    .file_selections
                    .remove(&FileList::LicenseFiles)
                {
                    *FileList::LicenseFiles.paths(&mut target.target)? =
                        select_files(&selectors, files, base, true, true, resolve)?;
                }
                target.target.source = Some(Arc::new(source));
            } else if let Some(package) = &target.target.installed_package {
                if package.is_empty()
                    || !package
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
                    || matches!(package.as_str(), "." | "..")
                {
                    return Err(
                        format!("{name}: invalid installed package name {package:?}").into(),
                    );
                }
                if installed_packages.is_none() {
                    installed_packages = Some(crate::project::installed_packages_root()?);
                }
                let directory = installed_packages.as_ref().unwrap().join(package);
                resolve_installed(&mut target.target, &directory, files)?;
            } else {
                resolve_paths(&mut target.target, base, roots, files, paths)
                    .map_err(|error| format!("{}: {name}: {error}", definition.display()))?;
            }
        }
        if let Some(overlay) = &overlay {
            let mut allowed_roots = roots.clone();
            allowed_roots.extend(allowed);
            for (name, mut extension) in extensions {
                if let Some(receiver) = targets.get_mut(&name)
                    && receiver.target.incompatibility.is_none()
                {
                    resolve_paths(
                        &mut extension.target,
                        overlay.parent().unwrap(),
                        &allowed_roots,
                        files,
                        paths,
                    )?;
                    merge(&mut receiver.target, extension.target, &name, overlay)?;
                }
            }
        }
        if let Some(gem) = gem {
            let gem_root = gem_root.ok_or_else(|| {
                format!(
                    "{}: Gem {} requires gem.json",
                    definition.display(),
                    gem.name
                )
            })?;
            configure_gem(
                gem,
                gem_root,
                base,
                resolve,
                build.monolithic,
                &mut targets,
                &mut workspace,
            )?;
        }
        for (name, mut target) in targets {
            if target.automatic_linkage {
                target.target.kind = library_linkage(&name, &target.target, build);
            }
            insert_target(
                &mut workspace,
                &mut origins,
                name,
                target.target,
                definition,
            )?;
        }
    }
    for (kind, provider) in [
        (AutogenFamily::AutoComponents, MULTIPLAYER_TEMPLATE_PROVIDER),
        (AutogenFamily::ScriptCanvas, SCRIPT_CANVAS_TEMPLATE_PROVIDER),
    ] {
        let templates = workspace
            .targets
            .get(provider)
            .and_then(|target| {
                target.autogen().find(|(family, generation)| {
                    *family == kind && !generation.template_directory.as_os_str().is_empty()
                })
            })
            .map(|(_, generation)| generation.template_directory.clone());
        for (name, target) in &mut workspace.targets {
            for (family, generation) in &mut target.sources.autogen {
                if *family == kind
                    && !generation.inputs.is_empty()
                    && generation.template_directory.as_os_str().is_empty()
                {
                    generation.template_directory = templates.clone().ok_or_else(|| {
                        format!("{name}: {provider} does not supply {kind:?} templates")
                    })?;
                }
            }
        }
    }
    crate::launcher::add_launchers(
        &mut workspace,
        resolution,
        &declared_gems,
        build.target.platform,
        build.monolithic,
    )?;
    crate::launcher::add_tool_registries(
        &mut workspace,
        resolution,
        build.monolithic,
        gem_loading,
    )?;
    if build.monolithic {
        let definition = CompileDefinition::new("AZ_MONOLITHIC_BUILD", None)?;
        for target in workspace.targets.values_mut() {
            if target.incompatibility.is_none()
                && !matches!(target.kind, Kind::Interface | Kind::Imported)
            {
                target.compile_definitions.private.push(definition.clone());
            }
        }
    }
    crate::testing::apply_platform_defaults(&mut workspace, build.target.platform);
    resolve_prepared_files(&mut workspace, root, files)?;
    workspace.order()?;
    for (name, test) in &mut workspace.pytests {
        if workspace.targets.contains_key(name) {
            return Err(format!("{name}: Pytest uses the same name as a build target").into());
        }
        if test.incompatibility.is_some() {
            continue;
        }
        let mut unavailable = None;
        for dependency in test.build_dependencies() {
            let target = workspace
                .targets
                .get(dependency)
                .ok_or_else(|| format!("{name}: unknown test dependency {dependency}"))?;
            if let Some(reason) = &target.incompatibility {
                unavailable.get_or_insert_with(|| format!("requires {dependency}: {reason}"));
            }
        }
        test.incompatibility = unavailable;
    }
    workspace.origins = origins;
    Ok(workspace)
}

fn incompatibility(compatibility: &Compatibility, build: &BuildContext<'_>) -> Option<String> {
    if !compatibility.platforms.is_empty()
        && !compatibility
            .platforms
            .iter()
            .any(|platform| platform == build.target.platform)
    {
        return Some(format!(
            "platform {} is outside [{}]",
            build.target.platform,
            compatibility.platforms.join(", ")
        ));
    }
    if !compatibility.architectures.is_empty()
        && !compatibility
            .architectures
            .contains(&build.target.architecture)
    {
        let allowed: Vec<_> = compatibility
            .architectures
            .iter()
            .map(|arch| arch.name())
            .collect();
        return Some(format!(
            "architecture {} is outside [{}]",
            build.target.architecture.name(),
            allowed.join(", ")
        ));
    }
    if !compatibility.configurations.is_empty()
        && !compatibility
            .configurations
            .iter()
            .any(|config| config.name() == build.configuration)
    {
        let allowed: Vec<_> = compatibility
            .configurations
            .iter()
            .map(|config| config.name())
            .collect();
        return Some(format!(
            "configuration {} is outside [{}]",
            build.configuration,
            allowed.join(", ")
        ));
    }
    if let Some(monolithic) = compatibility.monolithic
        && monolithic != build.monolithic
    {
        return Some(format!(
            "requires monolithic = {monolithic}, current value is {}",
            build.monolithic
        ));
    }
    compatibility
        .requires
        .iter()
        .position(|condition| !condition)
        .map(|index| {
            format!(
                "compatibility.requires condition {} evaluated to false",
                index + 1
            )
        })
}

fn library_linkage(name: &str, target: &Target, build: &BuildContext<'_>) -> Kind {
    if target.tests.values().any(|test| test.runner.is_some()) {
        return Kind::Module;
    }
    if build.monolithic
        || build.target.platform == "Emscripten"
        || name.starts_with("3rdParty/")
        || target.source.is_some()
    {
        return Kind::Static;
    }
    Kind::Shared
}

fn insert_target(
    workspace: &mut Workspace,
    origins: &mut BTreeMap<String, PathBuf>,
    name: String,
    target: Target,
    definition: &Path,
) -> Result<()> {
    record_origin(origins, &name, definition)?;
    workspace.targets.insert(name, target);
    Ok(())
}

fn record_origin(
    origins: &mut BTreeMap<String, PathBuf>,
    name: &str,
    definition: &Path,
) -> Result<()> {
    if let Some(previous) = origins.insert(name.into(), definition.into()) {
        return Err(format!(
            "{name} was declared in {} and {}",
            previous.display(),
            definition.display()
        )
        .into());
    }
    Ok(())
}

fn configure_gem(
    mut products: GemProducts,
    gem_root: &Path,
    base: &Path,
    resolve: impl Fn(&Path) -> Result<PathBuf>,
    monolithic: bool,
    targets: &mut BTreeMap<String, Declaration>,
    workspace: &mut Workspace,
) -> Result<()> {
    let descriptor = gem_root.join("gem.json");
    let gem: GemDescriptor = serde_json::from_slice(&fs::read(&descriptor)?)?;
    if products.name != gem.gem_name {
        return Err(format!(
            "{}: Gem name {:?} must match gem_name {:?}",
            descriptor.display(),
            products.name,
            gem.gem_name
        )
        .into());
    }
    products
        .modules
        .retain(|name| targets[name].target.incompatibility.is_none());
    for name in &products.modules {
        let declaration = targets.get_mut(name).unwrap();
        let target = &mut declaration.target;
        let kind = if monolithic {
            Kind::Static
        } else {
            Kind::Module
        };
        if declaration.automatic_linkage {
            target.kind = kind;
            declaration.automatic_linkage = false;
        } else if target.kind != kind {
            return Err(
                format!("{name}: Gem module requires {kind:?} linkage for this build").into(),
            );
        }
        target.compile_definitions.private.extend([
            CompileDefinition::new("O3DE_GEM_NAME", Some(gem.gem_name.clone()))?,
            CompileDefinition::new("O3DE_GEM_VERSION", Some(gem.version.clone()))?,
        ]);
        for (path, publicly) in [("Code/Include", true), ("Code/Source", false)] {
            if target.prebuilt_file.is_none() && base.join(path).is_dir() {
                let include = resolve(Path::new(path))?;
                if publicly {
                    target.includes.public.push(include);
                } else {
                    target.includes.private.push(include);
                }
            }
        }
    }
    products.roles.retain(|_, modules| {
        modules.retain(|name| targets[name].target.incompatibility.is_none());
        !modules.is_empty()
    });
    let gem = workspace
        .gem_products
        .entry(gem_root.to_owned())
        .or_insert_with(|| GemProducts {
            name: products.name,
            modules: Vec::new(),
            roles: BTreeMap::new(),
        });
    gem.modules.extend(products.modules);
    for (role, modules) in products.roles {
        gem.roles.entry(role).or_default().extend(modules);
    }
    Ok(())
}

pub(crate) const WORKSPACE_MARKERS: [&str; 2] = ["project.json", "engine.json"];
pub(crate) const TEMPLATE_MARKER: &str = "template.json";

fn marker(path: &Path) -> Option<PathBuf> {
    WORKSPACE_MARKERS
        .iter()
        .map(|name| path.join(name))
        .find(|path| path.is_file())
}

fn descriptor(path: &Path) -> Option<PathBuf> {
    marker(path).or_else(|| {
        let candidate = path.join("gem.json");
        candidate.is_file().then_some(candidate)
    })
}

#[derive(Default)]
struct SourceScan {
    packages: BTreeSet<PathBuf>,
    overlays: BTreeSet<PathBuf>,
    files: FileIndex,
    #[cfg(target_os = "linux")]
    directories: BTreeSet<PathBuf>,
}

impl SourceScan {
    fn collect(roots: &BTreeSet<PathBuf>, excluded: &BTreeSet<PathBuf>) -> Result<Self> {
        let mut scan = Self {
            files: FileIndex::excluding(excluded.clone()),
            ..Self::default()
        };
        let mut subtrees = Vec::new();
        for root in roots {
            let nested_roots = roots
                .range(root.clone()..)
                .nth(1)
                .is_some_and(|next| next.starts_with(root));
            if nested_roots {
                // Split container roots such as the engine so they do not occupy one worker.
                scan.visit(root, root, roots, excluded, |scan, child| {
                    scan.visit(root, &child, roots, excluded, |_, descendant| {
                        subtrees.push((root, descendant));
                        Ok(())
                    })
                })?;
            } else {
                subtrees.push((root, root.clone()));
            }
        }
        subtrees.sort_unstable();
        let group_count = subtrees.len().div_ceil(8).clamp(1, 4);
        let mut groups = [const { Vec::new() }; 4];
        for (index, subtree) in subtrees.into_iter().enumerate() {
            groups[index % group_count].push(subtree);
        }
        let batches = crate::parallel_batches(&groups[..group_count], 1, |batch| {
            let mut scan = Self::default();
            for (root, directory) in batch.iter().flatten() {
                let _scan =
                    tracing::debug_span!("workspace.scan_definitions", root = %directory.display())
                        .entered();
                scan.walk(root, directory, roots, excluded)?;
            }
            Ok(scan)
        })?;
        for mut batch in batches {
            scan.packages.append(&mut batch.packages);
            scan.overlays.append(&mut batch.overlays);
            scan.files.append_entries(batch.files);
            #[cfg(target_os = "linux")]
            scan.directories.append(&mut batch.directories);
        }
        Ok(scan)
    }

    fn walk(
        &mut self,
        root: &Path,
        directory: &Path,
        roots: &BTreeSet<PathBuf>,
        excluded: &BTreeSet<PathBuf>,
    ) -> Result<()> {
        self.visit(root, directory, roots, excluded, |scan, path| {
            scan.walk(root, &path, roots, excluded)
        })
    }

    fn visit(
        &mut self,
        root: &Path,
        directory: &Path,
        roots: &BTreeSet<PathBuf>,
        excluded: &BTreeSet<PathBuf>,
        mut descend: impl FnMut(&mut Self, PathBuf) -> Result<()>,
    ) -> Result<()> {
        if excluded.contains(directory) || (root != directory && roots.contains(directory)) {
            return Ok(());
        }
        let entries = match self.files.entries(directory) {
            Ok(entries) => entries,
            Err(_)
                if root != directory
                    && (marker(directory).is_some()
                        || directory.join(TEMPLATE_MARKER).is_file()) =>
            {
                return Ok(());
            }
            Err(error) => return Err(error),
        };
        if root != directory && entries.workspace_boundary {
            return Ok(());
        }
        #[cfg(target_os = "linux")]
        self.directories.insert(directory.into());
        for entry in &entries.children {
            if entry.name == "FORGE" && !entry.directory {
                let path = directory.join(&entry.name);
                if directory
                    .parent()
                    .and_then(Path::file_name)
                    .is_some_and(|name| name == "Platform")
                {
                    self.overlays.insert(path);
                } else {
                    self.packages.insert(path);
                }
            } else if entry.name == crate::sdk::TARGETS_FILE && !entry.directory {
                self.packages.insert(directory.join(&entry.name));
            } else if entry.directory && !ignored_directory_name(Path::new(&entry.name), false) {
                descend(self, directory.join(&entry.name))?;
            }
        }
        Ok(())
    }
}

pub(crate) fn ignored_directory_name(path: &Path, include_assets: bool) -> bool {
    path.to_str().is_some_and(|name| {
        name.starts_with('.')
            || (!include_assets && name.eq_ignore_ascii_case("assets"))
            || [
                "build",
                "cache",
                "cachedownloads",
                "target",
                "user",
                "restricted",
            ]
            .iter()
            .any(|skip| name.eq_ignore_ascii_case(skip))
    })
}

pub(crate) fn restricted_platform(platform: &str) -> Result<Option<&str>> {
    if matches!(
        platform,
        "Windows" | "Linux" | "Mac" | "Android" | "iOS" | "Emscripten"
    ) {
        return Ok(None);
    }
    if Path::new(platform).file_name() != Some(platform.as_ref()) {
        return Err(format!("expected a single directory name for platform {platform:?}").into());
    }
    Ok(Some(platform))
}

pub(crate) fn restricted_registrations() -> Result<Vec<PathBuf>> {
    let Some(path) = crate::project::manifest_path() else {
        return Ok(Vec::new());
    };
    Ok(optional_json::<Manifest>(&path)?
        .unwrap_or_default()
        .restricted)
}

fn restricted_overlay(package: &Path, platform: &str) -> Result<Option<(PathBuf, PathBuf)>> {
    let Some(platform) = restricted_platform(platform)? else {
        return Ok(None);
    };
    let mut location = None;
    for owner in package.ancestors() {
        let Some(descriptor_path) = descriptor(owner) else {
            continue;
        };
        let config: Descriptor = serde_json::from_slice(&fs::read(&descriptor_path)?)?;
        if let Some(name) = config.restricted.filter(|name| !name.is_empty()) {
            location = Some((owner, Some(name)));
            break;
        }
        // An explicit ancestor registration takes precedence over the nearest object's local tree.
        location.get_or_insert((owner, None));
    }
    let Some((owner, name)) = location else {
        return Ok(None);
    };
    let mut root = owner.join("restricted");
    if let Some(name) = name {
        for directory in restricted_registrations()? {
            if optional_json::<Restricted>(&directory.join("restricted.json"))?
                .is_some_and(|marker| marker.restricted_name == name)
            {
                root = directory;
                break;
            }
        }
    }
    let path = root
        .join(platform)
        .join(package.strip_prefix(owner)?)
        .join("FORGE");
    if !path.is_file() {
        return Ok(None);
    }
    let root = fs::canonicalize(root)?;
    let path = fs::canonicalize(path)?;
    if !path.starts_with(&root) {
        return Err(format!(
            "restricted extension escapes registration: {}",
            path.display()
        )
        .into());
    }
    Ok(Some((path, root)))
}

pub(crate) fn optional_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(
            serde_json::from_slice(&bytes)
                .map_err(|error| format!("{}: {error}", path.display()))?,
        )),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn resolve_path_fields(
    target: &mut Target,
    base: &Path,
    resolve: impl Fn(&Path) -> Result<PathBuf>,
) -> Result<()> {
    for script in &mut target.python_scripts {
        script.resolve_paths(&resolve)?;
    }
    if let Some(file) = &mut target.prebuilt_file {
        let candidate = crate::packages::relative_path(file, base)?;
        // A package can supply just the roles and configurations selected for its product.
        *file = if candidate.exists() {
            let path = resolve(file)?;
            if !path.is_file() {
                return Err(format!("expected a prebuilt file: {}", path.display()).into());
            }
            path
        } else {
            candidate
        };
    }
    for path in target
        .sources
        .cxx
        .iter_mut()
        .chain(&mut target.includes.private)
        .chain(&mut target.includes.public)
        .chain(&mut target.includes.interface)
        .chain(&mut target.system_include_directories.private)
        .chain(&mut target.system_include_directories.public)
        .chain(&mut target.system_include_directories.interface)
        .chain(&mut target.runtime_files)
        .chain(target.runtime_data.iter_mut().map(|entry| &mut entry.input))
        .chain(&mut target.system_headers)
        .chain(&mut target.sources.staged)
        .chain(&mut target.export_file)
        .chain(&mut target.unity.excluded_sources)
        .chain(&mut target.qt_tools_directory)
        .chain(
            target
                .generated_headers
                .iter_mut()
                .map(|header| &mut header.input),
        )
    {
        *path = resolve(path)?;
    }
    if let Some(file) = &target.export_file
        && file.is_dir()
    {
        return Err(format!("export_file is a directory: {}", file.display()).into());
    }
    if let Some(header) = &mut target.precompiled_header.file {
        *header = resolve(header)?;
    }
    if let Some(bundle) = &mut target.apple_bundle {
        if let Some(plist) = &mut bundle.info_plist {
            *plist = resolve(plist)?;
        }
        if let Some(catalog) = &mut bundle.asset_catalog {
            catalog.directory = resolve(&catalog.directory)?;
            let icon = Path::new(&catalog.icon);
            crate::ninja::validate_owned(icon)?;
            if icon.components().count() != 1 {
                return Err("asset_catalog.icon must be an icon set name".into());
            }
            let icon_set = catalog
                .directory
                .join(format!("{}.appiconset", catalog.icon));
            if !icon_set.is_dir() {
                return Err(
                    format!("missing asset catalog icon set: {}", icon_set.display()).into(),
                );
            }
        }
        for input in bundle
            .resources
            .iter_mut()
            .map(|resource| &mut resource.input)
            .chain(&mut bundle.entitlements)
        {
            *input = resolve(input)?;
        }
    }
    for group in &mut target.source_groups {
        let template_provider = match group.processing {
            SourceKind::AutoComponents(_) => Some(MULTIPLAYER_TEMPLATE_PROVIDER),
            SourceKind::ScriptCanvas(_) => Some(SCRIPT_CANVAS_TEMPLATE_PROVIDER),
            _ => None,
        };
        match &mut group.processing {
            SourceKind::Cxx(options) => {
                for path in options
                    .includes
                    .iter_mut()
                    .chain(&mut options.system_include_directories)
                    .chain(&mut options.precompiled_header.file)
                {
                    *path = resolve(path)?;
                }
            }
            SourceKind::Python(script) => script.resolve_paths(&resolve)?,
            SourceKind::QtUserInterfaces {
                ui_include_root: Some(path),
            } => *path = resolve(path)?,
            SourceKind::AutoComponents(g)
            | SourceKind::AutoPackets(g)
            | SourceKind::ScriptCanvas(g) => {
                g.package = if let Some(path) = &g.source_root {
                    resolve(path)?
                } else {
                    crate::ninja::native_path(base.into())
                };
                if !g.template_directory.as_os_str().is_empty() {
                    g.template_directory = resolve(&g.template_directory)?;
                } else if !template_provider.is_some_and(|provider| {
                    target
                        .dependencies
                        .own()
                        .any(|dependency| dependency.target() == Some(provider))
                }) {
                    g.template_directory = crate::ninja::native_path(base.into());
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn select_files(
    selections: &[FileSelection],
    files: &mut FileIndex,
    root: &Path,
    project: bool,
    require_file: bool,
    resolve: impl Fn(&Path) -> Result<PathBuf>,
) -> Result<Vec<PathBuf>> {
    let mut seen = HashSet::new();
    let mut selected = Vec::new();
    for selection in selections {
        for path in selection.select(files, root, project)? {
            let path = resolve(&path)?;
            if require_file && !files.is_file(&path) {
                return Err(format!(
                    "selected file is missing or is not a file: {}",
                    path.display()
                )
                .into());
            }
            if seen.insert(path.clone()) {
                selected.push(path);
            }
        }
    }
    Ok(selected)
}

// Defer glob expansion until an acquired package exists. Literal-only recipes can
// still expose their source paths to IDE generation before the first fetch.
fn resolve_source_groups(
    target: &mut Target,
    files: &mut FileIndex,
    root: &Path,
    project: bool,
    resolve: impl Fn(&Path) -> Result<PathBuf>,
) -> Result<()> {
    if target.source_groups.is_empty() {
        return Ok(());
    }
    let available = project || root.is_dir();
    if !available
        && target
            .source_groups
            .iter()
            .flat_map(|set| {
                let inputs: &[FileSelection] = match &set.processing {
                    SourceKind::WindowsResource { inputs } => inputs,
                    _ => &[],
                };
                set.files.iter().chain(inputs)
            })
            .any(|file| matches!(file, FileSelection::Glob(_)))
    {
        return Ok(());
    }
    // Each source set already contains unique paths. Only combined lists can overlap.
    let combine = target.source_groups.len() > 1
        || !target.sources.cxx.is_empty()
        || !target.sources.windows_resources.is_empty()
        || !target.sources.staged.is_empty();
    let overlay = std::mem::take(&mut target.sources);
    for group in std::mem::take(&mut target.source_groups) {
        let selected = if matches!(group.processing, SourceKind::Wayland) {
            // Literal SDK-relative names remain available to cross-platform project queries.
            if group
                .files
                .iter()
                .any(|file| matches!(file, FileSelection::Glob(_)))
            {
                let protocols = crate::generators::wayland_directory()?;
                select_files(&group.files, files, &protocols, false, true, |path| {
                    crate::packages::relative_path(path, &protocols)
                })?
                .into_iter()
                .map(|path| Ok(path.strip_prefix(&protocols)?.to_owned()))
                .collect::<Result<_>>()?
            } else {
                group
                    .files
                    .into_iter()
                    .map(|file| match file {
                        FileSelection::Literal(path) => {
                            crate::ninja::validate_owned(&path)?;
                            Ok(path)
                        }
                        FileSelection::Glob(_) => unreachable!(),
                    })
                    .collect::<Result<_>>()?
            }
        } else {
            select_files(&group.files, files, root, project, available, &resolve)?
        };
        target.sources.add(group.processing, selected, |inputs| {
            select_files(inputs, files, root, project, available, &resolve)
        })?;
    }
    // A deferred base recipe precedes already-resolved platform extensions.
    target.sources.merge(overlay);
    if combine {
        target.sources.deduplicate();
    }
    Ok(())
}

fn resolve_file_lists(
    target: &mut Target,
    files: &mut FileIndex,
    root: &Path,
    project: bool,
    resolve: impl Fn(&Path) -> Result<PathBuf>,
) -> Result<()> {
    for script in &mut target.python_scripts {
        if !script.inputs.is_empty() {
            script.input_files =
                select_files(&script.inputs, files, root, project, true, &resolve)?;
            script.inputs.clear();
        }
    }
    for (list, selections) in std::mem::take(&mut target.file_selections) {
        let mut selected = select_files(&selections, files, root, project, true, &resolve)?;
        let paths = list.paths(target)?;
        if !paths.is_empty() {
            selected.append(paths);
            let mut seen = HashSet::new();
            selected.retain(|path| seen.insert(path.clone()));
        }
        *paths = selected;
    }
    resolve_source_groups(target, files, root, project, &resolve)?;
    if !target.sources.staged.is_empty() {
        target.sources.deduplicate();
    }
    for entry in std::mem::take(&mut target.runtime_data) {
        if !entry.input.is_dir() {
            target.runtime_data.push(entry);
            continue;
        }
        if entry.relocate_apple_rpath.is_some() {
            return Err("relocate_apple_rpath requires a single runtime file".into());
        }
        for path in files.files(&entry.input, false, true)? {
            // Running Python in the workspace can populate caches beside authored modules.
            if project
                && path
                    .components()
                    .any(|part| part.as_os_str() == "__pycache__")
            {
                continue;
            }
            let elf_runpath = entry
                .elf_runpath
                .as_ref()
                .filter(|_| path.extension().is_some_and(|extension| extension == "so"));
            target.runtime_data.push(RuntimeFile {
                input: entry.input.join(path),
                destination: entry.destination.join(path),
                elf_runpath: elf_runpath.cloned(),
                relocate_apple_rpath: None,
            });
        }
    }
    Ok(())
}

#[tracing::instrument(name = "workspace.resolve_acquired_files", skip_all)]
pub fn resolve_acquired_files(workspace: &mut Workspace, root: &Path) -> Result<()> {
    resolve_prepared_files(workspace, root, &mut FileIndex::default())
}

fn resolve_prepared_files(
    workspace: &mut Workspace,
    root: &Path,
    files: &mut FileIndex,
) -> Result<()> {
    let mut pending = BTreeSet::new();
    for (name, target) in &mut workspace.targets {
        if target.incompatibility.is_some()
            || workspace
                .pending_package_files
                .as_ref()
                .is_some_and(|files| !files.contains(name))
        {
            continue;
        }
        let has_source_licenses = target
            .attribution
            .as_ref()
            .is_some_and(|attribution| !attribution.source_license_files.is_empty());
        if has_source_licenses && target.source.is_none() {
            return Err(format!("{name}: source_license_files requires a source").into());
        }
        if target.source_groups.is_empty()
            && target.file_selections.is_empty()
            && target
                .python_scripts
                .iter()
                .all(|script| script.inputs.is_empty())
            && target.runtime_data.is_empty()
            && target.sources.qt.iter().all(|qt| {
                qt.resources
                    .iter()
                    .all(|qrc| qt.resource_inputs.contains_key(qrc))
            })
            && !has_source_licenses
        {
            continue;
        }
        if let Some(source) = &target.source {
            let directory = source.source_path(root);
            if !directory.is_dir() {
                pending.insert(name.clone());
                continue;
            }
            resolve_file_lists(target, files, &directory, false, |path| {
                crate::packages::relative_path(path, &directory)
            })
            .map_err(|error| format!("{name}: {error}"))?;
            if !target.sources.qt.is_empty() {
                resolve_qt_resources(
                    target,
                    &[fs::canonicalize(&directory)?].into(),
                    &SourcePaths::default(),
                )?;
            }
            if let Some(attribution) = &mut target.attribution {
                let selected = select_files(
                    &attribution.source_license_files,
                    files,
                    &directory,
                    false,
                    true,
                    |path| crate::packages::relative_path(path, &directory),
                )
                .map_err(|error| format!("{name}: source_license_files: {error}"))?;
                attribution.license_files.extend(selected);
                attribution.source_license_files.clear();
            }
        }
    }
    workspace.pending_package_files = Some(pending);
    Ok(())
}

#[tracing::instrument(name = "workspace.resolve_paths", level = "debug", skip_all)]
fn resolve_paths(
    target: &mut Target,
    base: &Path,
    allowed: &BTreeSet<PathBuf>,
    files: &mut FileIndex,
    paths: &SourcePaths,
) -> Result<()> {
    let resolve = |path: &Path| paths.resolve(path, base, allowed);
    resolve_path_fields(target, base, resolve)?;
    resolve_attribution(target, resolve)?;
    resolve_file_lists(target, files, base, true, resolve)?;
    resolve_qt_resources(target, allowed, paths)?;
    for path in target
        .library_file
        .iter_mut()
        .chain(&mut target.static_archives)
    {
        *path = resolve(path)?;
        if !path.is_file() {
            return Err(format!("imported library is not a file: {}", path.display()).into());
        }
    }
    Ok(())
}

fn resolve_qt_resources(
    target: &mut Target,
    allowed: &BTreeSet<PathBuf>,
    paths: &SourcePaths,
) -> Result<()> {
    for qt in &mut target.sources.qt {
        for collection in &qt.resources {
            if qt.resource_inputs.contains_key(collection) {
                continue;
            }
            let _resource = tracing::debug_span!("workspace.qt_resource_inputs").entered();
            let mut inputs = Vec::new();
            for path in crate::generators::resource_files(collection)? {
                let path = paths
                    .canonicalize(path)
                    .map_err(|error| format!("{}: Qt resource {error}", collection.display()))?;
                if !allowed.iter().any(|root| path.starts_with(root)) {
                    return Err(format!(
                        "Qt resource escapes all admitted roots: {}",
                        path.display()
                    )
                    .into());
                }
                inputs.push(crate::ninja::native_path(path));
            }
            qt.resource_inputs.insert(collection.clone(), inputs);
        }
    }
    Ok(())
}

fn resolve_installed(target: &mut Target, directory: &Path, files: &mut FileIndex) -> Result<()> {
    let resolve = |path: &Path| -> Result<PathBuf> {
        let input = crate::packages::relative_path(path, directory)?;
        if input.try_exists()? {
            let input = fs::canonicalize(&input)?;
            if !input.starts_with(fs::canonicalize(directory)?) {
                return Err(format!(
                    "installed package path escapes {}: {}",
                    directory.display(),
                    input.display()
                )
                .into());
            }
            return Ok(crate::ninja::native_path(input));
        }
        Ok(input)
    };
    resolve_path_fields(target, directory, resolve)?;
    for library in target
        .library_file
        .iter_mut()
        .chain(&mut target.static_archives)
    {
        *library = resolve(library)?;
    }
    if let Some(attribution) = &mut target.attribution {
        for file in &mut attribution.license_files {
            *file = resolve(file)?;
        }
    }
    if directory.is_dir() {
        let root = fs::canonicalize(directory)?;
        resolve_file_lists(target, files, &root, false, resolve)?;
        resolve_qt_resources(target, &[root].into(), &SourcePaths::default())?;
    } else {
        resolve_source_groups(target, files, directory, false, resolve)?;
    }
    Ok(())
}

#[tracing::instrument(name = "workspace.validate_installed", skip_all, fields(targets = targets.len()))]
pub fn validate_installed(workspace: &Workspace, targets: &[&str]) -> Result<()> {
    let mut selected = BTreeMap::<&str, Vec<&PathBuf>>::new();
    for &name in targets {
        let target = &workspace.targets[name];
        if let Some(file) = &target.prebuilt_file
            && target.source.is_none()
            && !file.is_file()
        {
            return Err(format!("{name}: missing prebuilt file {}", file.display()).into());
        }
        if let Some(package) = &target.installed_package {
            selected
                .entry(package)
                .or_default()
                .extend(target.library_file.iter().chain(&target.static_archives));
        }
    }
    if selected.is_empty() {
        return Ok(());
    }
    let root = crate::project::installed_packages_root()?;
    #[derive(Deserialize)]
    struct PackageInfo {
        #[serde(rename = "PackageName")]
        name: String,
    }
    for (package, libraries) in selected {
        let directory = root.join(package);
        let info: PackageInfo = optional_json(&directory.join("PackageInfo.json"))?
            .ok_or_else(|| format!("install O3DE package {package} in {}", directory.display()))?;
        if info.name != package {
            return Err(format!(
                "{} contains package {:?}, expected {package}",
                directory.display(),
                info.name
            )
            .into());
        }
        for library in libraries {
            if !library.is_file() {
                return Err(
                    format!("{package}: missing imported library {}", library.display()).into(),
                );
            }
        }
    }
    Ok(())
}

#[derive(Default)]
struct SourcePaths {
    canonical: RefCell<HashMap<OsString, PathBuf>>,
    #[cfg(target_os = "linux")]
    known_files: crate::files::KnownFiles,
    #[cfg(target_os = "linux")]
    known_directories: BTreeSet<PathBuf>,
}

impl SourcePaths {
    fn canonicalize(&self, input: PathBuf) -> Result<PathBuf> {
        self.cached(&input, |path| self.canonicalize_uncached(path))
            .map_err(|error| format!("{}: {error}", input.display()).into())
    }

    fn cached(
        &self,
        path: &Path,
        canonicalize: impl FnOnce(&Path) -> std::io::Result<PathBuf>,
    ) -> std::io::Result<PathBuf> {
        // Keep the spelling intact because path separators can affect filesystem resolution.
        if let Some(canonical) = self.canonical.borrow().get(path.as_os_str()) {
            return Ok(canonical.clone());
        }
        // Discovery starts from canonical roots and does not descend through symlinks.
        #[cfg(target_os = "linux")]
        if let Some(directory) = self.known_directories.get(path) {
            return Ok(directory.clone());
        }
        let canonical = canonicalize(path)?;
        self.canonical
            .borrow_mut()
            .insert(path.as_os_str().to_owned(), canonical.clone());
        Ok(canonical)
    }

    fn canonicalize_uncached(&self, path: &Path) -> std::io::Result<PathBuf> {
        // On Linux canonicalizing each sibling repeats the filesystem lookups for all ancestors.
        #[cfg(target_os = "linux")]
        if path.is_absolute()
            && let (Some(parent), Some(name)) = (path.parent(), path.file_name())
            && path
                .as_os_str()
                .as_encoded_bytes()
                .rsplit(|byte| *byte == b'/')
                .next()
                == Some(name.as_encoded_bytes())
            && let Ok(parent) = self.cached(parent, |parent| fs::canonicalize(parent))
        {
            let candidate = parent.join(name);
            if self.known_files.contains(candidate.as_os_str()) {
                return Ok(candidate);
            }
            if let Ok(metadata) = fs::symlink_metadata(&candidate)
                && !metadata.is_symlink()
            {
                // File selection can reuse the type established during canonicalization.
                if metadata.is_file() {
                    self.known_files.remember(&candidate);
                }
                return Ok(candidate);
            }
        }
        fs::canonicalize(path)
    }

    fn resolve(&self, path: &Path, base: &Path, allowed: &BTreeSet<PathBuf>) -> Result<PathBuf> {
        if path.is_absolute()
            || matches!(
                path.components().next(),
                Some(Component::Prefix(_) | Component::RootDir)
            )
        {
            return Err(format!(
                "use a package-relative path in {}: {}",
                base.display(),
                path.display()
            )
            .into());
        }
        let canonical = self.canonicalize(base.join(path))?;
        if !allowed.iter().any(|root| canonical.starts_with(root)) {
            return Err(format!(
                "source path escapes all admitted roots: {}",
                canonical.display()
            )
            .into());
        }
        Ok(crate::ninja::native_path(canonical))
    }
}

fn resolve_attribution(
    target: &mut Target,
    resolve: impl Fn(&Path) -> Result<PathBuf>,
) -> Result<()> {
    if let Some(attribution) = &mut target.attribution {
        for file in &mut attribution.license_files {
            *file = resolve(file)?;
        }
    }
    Ok(())
}

fn merge(base: &mut Target, extension: Target, name: &str, path: &Path) -> Result<()> {
    if extension.export_file.is_some() {
        base.export_file = extension.export_file;
    }
    if extension.output_name.is_some() {
        base.output_name = extension.output_name;
    }
    if extension.system_header_directory.is_some() {
        base.system_header_directory = extension.system_header_directory;
    }
    if extension.attribution.is_some() {
        base.attribution = extension.attribution;
    }
    base.sources.merge(extension.sources);
    fn append<T>(base: &mut Visibility<T>, extension: Visibility<T>) {
        base.private.extend(extension.private);
        base.public.extend(extension.public);
        base.interface.extend(extension.interface);
    }
    append(&mut base.dependencies, extension.dependencies);
    append(&mut base.includes, extension.includes);
    append(
        &mut base.system_include_directories,
        extension.system_include_directories,
    );
    append(&mut base.link_options, extension.link_options);
    append(&mut base.compile_definitions, extension.compile_definitions);
    append(&mut base.compile_options, extension.compile_options);
    base.runtime_files.extend(extension.runtime_files);
    base.runtime_data.extend(extension.runtime_data);
    if let Some(bundle) = extension.apple_bundle {
        if base.apple_bundle.replace(bundle).is_some() {
            return Err(format!(
                "{}: {name} has two apple_bundle declarations",
                path.display()
            )
            .into());
        }
    }
    base.runtime_dependencies
        .extend(extension.runtime_dependencies);
    for (suite, test) in extension.tests {
        if base.tests.insert(suite.clone(), test).is_some() {
            return Err(format!("{}: {name} repeats test suite {suite}", path.display()).into());
        }
    }
    base.warnings_disabled |= extension.warnings_disabled;
    base.generated_headers.extend(extension.generated_headers);
    base.system_headers.extend(extension.system_headers);
    base.python_scripts.extend(extension.python_scripts);
    base.unity
        .excluded_sources
        .extend(extension.unity.excluded_sources);
    base.unity.enabled &= extension.unity.enabled;
    base.sources.deduplicate();
    base.precompiled_header.merge(&extension.precompiled_header);
    base.optimization = extension.optimization.or(base.optimization);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::TestInvocation;
    use crate::toolchain::Architecture;

    #[cfg(target_os = "linux")]
    #[test]
    fn cached_parent_paths_preserve_linux_canonicalization() -> Result<()> {
        let fixture = tempfile::tempdir()?;
        let root = fixture.path();
        fs::create_dir_all(root.join("physical/subdirectory"))?;
        fs::write(root.join("physical/file"), "")?;
        std::os::unix::fs::symlink("physical/subdirectory", root.join("linked_directory"))?;
        std::os::unix::fs::symlink("physical/file", root.join("linked_file"))?;
        let root = fs::canonicalize(root)?;
        let regular = root.join("physical/file");
        let linked = root.join("linked_file");
        let SourceScan {
            mut files,
            directories: known_directories,
            ..
        } = SourceScan::collect(&BTreeSet::from([root.clone()]), &BTreeSet::new())?;
        assert!(known_directories.contains(&root.join("physical/subdirectory")));
        assert!(!known_directories.contains(&root.join("linked_directory")));
        assert!(files.known_files.contains(regular.as_os_str()));
        assert!(files.is_file(&linked));
        assert!(!files.known_files.contains(linked.as_os_str()));
        let paths = SourcePaths {
            known_files: files.known_files.clone(),
            known_directories,
            ..SourcePaths::default()
        };
        for relative in [
            "physical/file",
            "physical/./file",
            "physical//file",
            "physical//subdirectory/.",
            "linked_directory/../file",
            "linked_file",
            "linked_directory/.",
        ] {
            let path = root.join(relative);
            assert_eq!(paths.canonicalize(path.clone())?, fs::canonicalize(path)?);
        }
        for relative in ["physical/missing", "physical/file/.", "linked_file/"] {
            assert!(
                paths.canonicalize(root.join(relative)).is_err(),
                "{relative}"
            );
        }
        let file = fs::canonicalize(root.join("physical/file"))?;
        fs::remove_file(&file)?;
        assert!(
            files.is_file(&file),
            "resolution must populate the file cache"
        );
        assert!(!files.is_file(&root.join("physical")));
        Ok(())
    }

    #[test]
    fn nested_workspace_markers_stop_discovery_without_hiding_registered_roots() -> Result<()> {
        let fixture = tempfile::tempdir()?;
        let root = fixture.path();
        for (directory, marker) in [
            ("project", "project.json"),
            ("engine", "engine.json"),
            ("template", "template.json"),
        ] {
            fs::create_dir(root.join(directory))?;
            fs::write(root.join(directory).join(marker), "")?;
            fs::write(root.join(directory).join("FORGE"), "")?;
        }
        fs::create_dir_all(root.join("ordinary/project.json"))?;
        fs::create_dir_all(root.join("ordinary/deep/package"))?;
        fs::write(root.join("ordinary/FORGE"), "")?;
        fs::write(root.join("ordinary/deep/package/FORGE"), "")?;
        fs::create_dir(root.join("different_case"))?;
        fs::write(root.join("different_case/PROJECT.JSON"), "")?;
        fs::write(root.join("different_case/FORGE"), "")?;
        #[cfg(unix)]
        {
            fs::create_dir(root.join("linked"))?;
            fs::write(root.join("linked/FORGE"), "")?;
            std::os::unix::fs::symlink(
                "../project/project.json",
                root.join("linked/project.json"),
            )?;
        }
        let scan = SourceScan::collect(&BTreeSet::from([root.to_owned()]), &BTreeSet::new())?;
        let mut expected = BTreeSet::from([
            root.join("ordinary/FORGE"),
            root.join("ordinary/deep/package/FORGE"),
        ]);
        if !root.join("different_case/project.json").is_file() {
            expected.insert(root.join("different_case/FORGE"));
        }
        assert_eq!(scan.packages, expected);

        let project = root.join("project");
        let excluded = project.join("Excluded");
        fs::create_dir(&excluded)?;
        fs::write(excluded.join("FORGE"), "")?;
        let mut roots = BTreeSet::from([root.to_owned(), project.clone()]);
        let mut overlays = BTreeSet::new();
        expected.insert(project.join("FORGE"));
        for index in 0..16 {
            let registered = project.join(format!("Gem{index:02}"));
            let platform = registered.join("Platform/Linux");
            fs::create_dir_all(&platform)?;
            fs::write(registered.join("FORGE"), "")?;
            fs::write(platform.join("FORGE"), "")?;
            expected.insert(registered.join("FORGE"));
            overlays.insert(platform.join("FORGE"));
            roots.insert(registered);
        }
        let scan = SourceScan::collect(&roots, &BTreeSet::from([excluded]))?;
        assert_eq!(scan.packages, expected);
        assert_eq!(scan.overlays, overlays);
        Ok(())
    }

    #[test]
    fn opt_in_rhi_profilers_match_the_registered_runtime_dependencies() -> Result<()> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../Gems/Atom/RHI/FORGE");
        let source = fs::read_to_string(&path)?;
        for (platform, monolithic, features, pix, renderdoc) in [
            ("Windows", false, &[][..], false, false),
            ("Windows", false, &["pix"], true, false),
            ("Windows", false, &["renderdoc"], false, true),
            ("Windows", false, &["pix", "renderdoc"], true, true),
            ("Windows", true, &["pix", "renderdoc"], true, false),
            ("Linux", false, &["pix", "renderdoc"], false, true),
            ("Android", true, &["renderdoc"], false, true),
            ("Mac", false, &["pix", "renderdoc"], false, false),
        ] {
            let build = BuildContext {
                host: frontend::PlatformInfo::new("Windows", Architecture::X64),
                target: frontend::PlatformInfo::new(platform, Architecture::X64),
                toolchain: Default::default(),
                configuration: "Profile",
                monolithic,
                features: features.iter().map(|name| String::from(*name)).collect(),
                engine_build_version: 0,
            };
            let recipe = frontend::evaluate(&path, &source, &build)?;
            let dependencies = &recipe.targets["Gem/Atom_RHI.Private"]
                .target
                .runtime_dependencies;
            let gem = recipe.gem.unwrap();
            for (name, enabled) in [("PIX", pix), ("RenderDoc", renderdoc)] {
                let id = format!("Gem/Atom_RHI.Profiler.{name}");
                let compatible =
                    incompatibility(&recipe.targets[&id].compatibility, &build).is_none();
                assert_eq!(compatible, enabled, "{id} on {platform}");
                assert_eq!(dependencies.contains(&id), enabled, "{id} on {platform}");
                assert_eq!(gem.modules.contains(&id), enabled, "{id} on {platform}");
            }
        }
        Ok(())
    }

    #[test]
    fn acquired_windows_resource_inputs_resolve_within_the_prepared_source() -> Result<()> {
        let fixture = tempfile::tempdir()?;
        let package = fixture.path().join("package");
        let target = |script: &str, input| Target {
            source_groups: vec![crate::model::Sources {
                files: vec![FileSelection::Literal(script.into())],
                processing: SourceKind::WindowsResource {
                    inputs: vec![input],
                },
            }],
            ..Target::default()
        };
        let resolve = |target: &mut Target| {
            resolve_source_groups(target, &mut FileIndex::default(), &package, false, |file| {
                crate::packages::relative_path(file, &package)
            })
        };
        let mut deferred = target(
            "display.rc",
            FileSelection::Glob(crate::files::Glob {
                include: vec!["*.ico".into()],
                exclude: vec![],
            }),
        );
        resolve(&mut deferred)?;
        assert_eq!(deferred.source_groups.len(), 1);
        fs::create_dir(&package)?;
        fs::write(package.join("display.rc"), [])?;
        fs::write(package.join("icon.ico"), [])?;
        resolve(&mut deferred)?;
        assert_eq!(
            deferred.sources.windows_resources[&package.join("display.rc")],
            [package.join("icon.ico")].into()
        );
        let mut escaping = target("display.rc", FileSelection::Literal("../other.ico".into()));
        assert!(
            resolve(&mut escaping)
                .unwrap_err()
                .to_string()
                .contains("inside the source archive")
        );
        let mut invalid = target("icon.ico", FileSelection::Literal("display.rc".into()));
        assert!(
            resolve(&mut invalid)
                .unwrap_err()
                .to_string()
                .contains("requires a .rc script")
        );
        Ok(())
    }

    #[test]
    fn cached_qt_resources_are_checked_against_each_packages_roots() -> Result<()> {
        let fixture = tempfile::tempdir()?;
        let root = fs::canonicalize(fixture.path())?;
        let package = root.join("package");
        fs::create_dir(&package)?;
        fs::write(root.join("asset.txt"), "resource")?;
        fs::write(
            package.join("resources.qrc"),
            "<RCC><qresource><file>../asset.txt</file></qresource></RCC>",
        )?;
        let target = || {
            let mut target = Target::default();
            target.source_groups.push(crate::model::Sources {
                files: vec![FileSelection::Literal("resources.qrc".into())],
                processing: SourceKind::QtResources,
            });
            target
        };
        let paths = SourcePaths::default();
        let mut files = FileIndex::default();
        let mut admitted = target();
        resolve_paths(
            &mut admitted,
            &package,
            &[root.clone()].into_iter().collect(),
            &mut files,
            &paths,
        )?;
        assert_eq!(
            admitted.sources.qt[0]
                .resource_inputs
                .values()
                .next()
                .unwrap(),
            &[crate::ninja::native_path(root.join("asset.txt"))],
        );
        let error = resolve_paths(
            &mut target(),
            &package,
            &[package.clone()].into_iter().collect(),
            &mut files,
            &paths,
        )
        .unwrap_err();
        assert!(
            error
                .to_string()
                .contains("Qt resource escapes all admitted roots")
        );
        Ok(())
    }

    #[test]
    fn runtime_directory_filters_workspace_bytecode_and_applies_runpath() -> Result<()> {
        let fixture = tempfile::tempdir()?;
        for name in ["binding.abi3.so", "binding.abi3.so.debug", "__init__.py"] {
            fs::write(fixture.path().join(name), [])?;
        }
        let bytecode = Path::new("ui/__pycache__/panel.cpython-310.pyc");
        fs::create_dir_all(fixture.path().join(bytecode.parent().unwrap()))?;
        fs::write(fixture.path().join(bytecode), [])?;
        for (project, expected_files) in [(true, 3), (false, 4)] {
            let mut target = Target {
                runtime_data: vec![RuntimeFile {
                    input: fixture.path().to_path_buf(),
                    destination: PathBuf::from("package"),
                    elf_runpath: Some("$ORIGIN/..".into()),
                    relocate_apple_rpath: None,
                }],
                ..Target::default()
            };
            resolve_file_lists(
                &mut target,
                &mut FileIndex::default(),
                fixture.path(),
                project,
                |path| Ok(path.to_path_buf()),
            )?;
            assert_eq!(target.runtime_data.len(), expected_files);
            assert_eq!(
                target
                    .runtime_data
                    .iter()
                    .any(|file| file.input.ends_with(bytecode)),
                !project
            );
            for file in target.runtime_data {
                let shared_object = file.destination == Path::new("package/binding.abi3.so");
                assert_eq!(
                    file.elf_runpath.as_deref(),
                    shared_object.then_some("$ORIGIN/..")
                );
            }
        }
        Ok(())
    }

    #[test]
    fn automatic_library_linkage_follows_mode_platform_and_target_intent() {
        let mut build = BuildContext {
            host: crate::frontend::PlatformInfo::new("Windows", Architecture::X64),
            target: crate::frontend::PlatformInfo::new("Windows", Architecture::X64),
            toolchain: Default::default(),
            configuration: "Profile",
            monolithic: false,
            features: Default::default(),
            engine_build_version: 0,
        };
        let target = Target::default();
        assert_eq!(library_linkage("AZ/Core", &target, &build), Kind::Shared);
        assert_eq!(
            library_linkage("3rdParty/Vendor", &target, &build),
            Kind::Static
        );
        build.monolithic = true;
        assert_eq!(library_linkage("AZ/Core", &target, &build), Kind::Static);
        build.monolithic = false;
        build.target.platform = "Emscripten";
        assert_eq!(library_linkage("AZ/Core", &target, &build), Kind::Static);

        let mut tests = Target::default();
        tests.tests.insert(
            "main".into(),
            TestInvocation {
                runner: Some("AZ/Runner".into()),
                arguments: Default::default(),
                timeout_seconds: 60,
            },
        );
        build.target.platform = "Windows";
        assert_eq!(library_linkage("AZ/Tests", &tests, &build), Kind::Module);
    }
}
