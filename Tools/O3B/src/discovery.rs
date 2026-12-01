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
use crate::files::{FileIndex, FileList, FileSelection};
use crate::frontend::{self, BuildContext, Declaration, Declarations};
use crate::model::{
    Compatibility, CompileDefinition, GemProducts, Kind, RuntimeFile, SourceOptions, Target,
    Visibility, Workspace,
};
use crate::packages::PreparedSource;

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
    let mut session = Session::scan(root, project, frontend::Session::default())?;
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
    pub fn for_variants(root: &'a Path, project: Option<&Path>) -> Result<Self> {
        let mut session = Self::scan(root, project, frontend::Session::for_variants())?;
        let workers = std::thread::available_parallelism()
            .map_or(1, |n| n.get().min(3))
            .min(session.packages.len().div_ceil(32))
            .max(1);
        session
            .frontends
            .resize_with(workers, frontend::Session::for_variants);
        Ok(session)
    }

    #[tracing::instrument(name = "workspace.discover", skip_all)]
    fn scan(root: &'a Path, project: Option<&Path>, frontend: frontend::Session) -> Result<Self> {
        let resolution = crate::project::resolve(root, project)?;
        let mut packages = BTreeSet::new();
        let mut overlays = BTreeSet::new();
        let mut visited = resolution.excluded.clone();
        let mut files = FileIndex::excluding(resolution.excluded.clone());
        for directory in &resolution.roots {
            let _scan =
                tracing::debug_span!("workspace.scan_definitions", root = %directory.display())
                    .entered();
            walk(
                directory,
                directory,
                &mut visited,
                &mut packages,
                &mut overlays,
                &mut files,
            )?;
        }
        for overlay in &overlays {
            if !overlay
                .ancestors()
                .nth(3)
                .is_some_and(|package| packages.contains(&package.join("O3B")))
            {
                return Err(format!(
                    "{}: platform contribution has no base O3B",
                    overlay.display()
                )
                .into());
            }
        }
        Ok(Self {
            root,
            resolution,
            packages: packages.into_iter().collect(),
            overlays,
            files,
            paths: SourcePaths::default(),
            frontends: vec![frontend],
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
            gem,
            gem_loading: bindings,
        } = match prepared.next() {
            Some(result) => result?,
            None => frontend.load(definition, build, cache)?,
        };
        let gem_root = base.ancestors().find(|parent| {
            roots.iter().any(|root| parent.starts_with(root)) && parent.join("gem.json").is_file()
        });
        // A Gem-root definition can explicitly declare no targets for this platform.
        if let Some(gem_root) = gem_root
            && (base == gem_root || gem.is_some() || !targets.is_empty())
        {
            declared_gems.insert(gem_root.to_owned());
        }
        if targets.values().any(|target| target.extension) {
            return Err(format!(
                "{}: TargetExtension belongs under Platform/<platform>/O3B",
                definition.display()
            )
            .into());
        }
        if definition
            .file_name()
            .is_some_and(|name| name == crate::sdk::TARGETS_FILE)
            && files
                .entries(base)?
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
            .join("O3B");
        let outside = restricted_overlay(base, build.target.platform)?;
        let (overlay, allowed) = if overlays.contains(&proposed) {
            if let Some((shadowed, _)) = &outside {
                eprintln!(
                    "o3b: {} takes precedence over {}",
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
                gem,
                gem_loading,
            } = frontend.load(overlay, build, cache)?;
            if gem.is_some() || !gem_loading.is_empty() {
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
                if !target.target.qt.is_empty()
                    || target.target.autogen().next().is_some()
                    || target.target.file_selections.keys().any(|list| {
                        matches!(
                            list,
                            FileList::QtMetaObjects
                                | FileList::QtUserInterfaces
                                | FileList::QtResources
                                | FileList::AutoPackets
                                | FileList::AutoComponents
                                | FileList::ScriptCanvas
                        )
                    })
                {
                    return Err(format!(
                        "{}: source archive targets currently support native compilation and file staging",
                        definition.display()
                    ).into());
                }
                resolve_path_fields(&mut target.target, &source_path, |path| {
                    crate::packages::relative_path(path, &source_path)
                })?;
                resolve_source_sets(&mut target.target, files, &source_path, false, |path| {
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
    let script_canvas_templates = workspace
        .targets
        .get("Gem/ScriptCanvas.API")
        .map(|provider| &provider.script_canvas.template_directory)
        .filter(|path| path.is_absolute())
        .cloned();
    for (name, target) in &mut workspace.targets {
        let generation = &mut target.script_canvas;
        if target.incompatibility.is_none()
            && !generation.inputs.is_empty()
            && generation.template_directory.as_os_str().is_empty()
        {
            generation.template_directory = script_canvas_templates.clone().ok_or_else(|| {
                format!("{name}: set script_canvas.template_directory or provide the templates through Gem/ScriptCanvas.API")
            })?;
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

fn marker(path: &Path) -> Option<PathBuf> {
    ["project.json", "engine.json"]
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

fn walk(
    root: &Path,
    directory: &Path,
    visited: &mut BTreeSet<PathBuf>,
    packages: &mut BTreeSet<PathBuf>,
    overlays: &mut BTreeSet<PathBuf>,
    files: &mut FileIndex,
) -> Result<()> {
    if root != directory
        && (marker(directory).is_some() || directory.join("template.json").is_file())
    {
        return Ok(());
    }
    if !visited.insert(directory.into()) {
        return Ok(());
    }
    for entry in files.entries(directory)?.iter() {
        let path = directory.join(&entry.name);
        if entry.name == "O3B" && !entry.directory {
            if directory
                .parent()
                .and_then(Path::file_name)
                .is_some_and(|name| name == "Platform")
            {
                overlays.insert(path);
            } else {
                packages.insert(path);
            }
        } else if entry.name == crate::sdk::TARGETS_FILE && !entry.directory {
            packages.insert(path);
        } else if entry.directory {
            if ignored_directory_name(Path::new(&entry.name), false) {
                continue;
            }
            walk(root, &path, visited, packages, overlays, files)?;
        }
    }
    Ok(())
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
        .join("O3B");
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
        .chain(&mut target.staged_sources)
        .chain(&mut target.windows_resource_inputs)
        .chain(&mut target.export_file)
        .chain(&mut target.unity.excluded_sources)
        .chain(&mut target.qt.meta_objects)
        .chain(&mut target.qt.user_interfaces)
        .chain(&mut target.qt.resources)
        .chain(&mut target.auto_packets.inputs)
        .chain(&mut target.auto_components.inputs)
        .chain(&mut target.script_canvas.inputs)
        .chain(&mut target.qt.ui_include_root)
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
    for group in target
        .source_sets
        .iter_mut()
        .filter_map(|set| set.options.as_mut())
    {
        for path in group
            .includes
            .iter_mut()
            .chain(&mut group.system_include_directories)
            .chain(&mut group.precompiled_header.file)
        {
            *path = resolve(path)?;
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
fn resolve_source_sets(
    target: &mut Target,
    files: &mut FileIndex,
    root: &Path,
    project: bool,
    resolve: impl Fn(&Path) -> Result<PathBuf>,
) -> Result<()> {
    if target.source_sets.is_empty() {
        return Ok(());
    }
    let available = project || root.is_dir();
    if !available
        && target
            .source_sets
            .iter()
            .flat_map(|set| &set.files)
            .any(|file| matches!(file, FileSelection::Glob(_)))
    {
        return Ok(());
    }
    // Each source set already contains unique paths. Only combined lists can overlap.
    let combine = target.source_sets.len() > 1
        || !target.sources.is_empty()
        || !target.staged_sources.is_empty();
    let mut sources = Vec::new();
    let mut options = BTreeMap::<PathBuf, SourceOptions>::new();
    for set in std::mem::take(&mut target.source_sets) {
        let paths = select_files(&set.files, files, root, project, available, &resolve)?;
        if let Some(settings) = &set.options {
            for path in &paths {
                options.entry(path.clone()).or_default().merge(settings);
            }
        }
        sources.extend(paths);
    }
    // A deferred base recipe precedes already-resolved platform extensions.
    sources.append(&mut target.sources);
    target.sources = sources;
    for (path, overlay) in std::mem::take(&mut target.source_options) {
        options.entry(path).or_default().merge(&overlay);
    }
    target.source_options = options;
    if combine {
        deduplicate_sources(target);
    }
    Ok(())
}

fn deduplicate_sources(target: &mut Target) {
    let mut seen = HashSet::new();
    target
        .staged_sources
        .retain(|path| seen.insert(path.clone()));
    target.sources.retain(|path| seen.insert(path.clone()));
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
    resolve_source_sets(target, files, root, project, &resolve)?;
    if !target.staged_sources.is_empty() {
        deduplicate_sources(target);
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
    for (name, target) in &mut workspace.targets {
        if target.incompatibility.is_some() {
            continue;
        }
        let has_source_licenses = target
            .attribution
            .as_ref()
            .is_some_and(|attribution| !attribution.source_license_files.is_empty());
        if has_source_licenses && target.source.is_none() {
            return Err(format!("{name}: source_license_files requires a source").into());
        }
        if target.source_sets.is_empty()
            && target.file_selections.is_empty()
            && target
                .python_scripts
                .iter()
                .all(|script| script.inputs.is_empty())
            && target.runtime_data.is_empty()
            && !has_source_licenses
        {
            continue;
        }
        if let Some(source) = &target.source {
            let directory = source.source_path(root);
            if directory.is_dir() {
                resolve_file_lists(target, files, &directory, false, |path| {
                    crate::packages::relative_path(path, &directory)
                })
                .map_err(|error| format!("{name}: {error}"))?;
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
    }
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
    for collection in &target.qt.resources {
        let _resource = tracing::debug_span!("workspace.qt_resource_inputs").entered();
        let mut inputs = Vec::new();
        for path in crate::generators::resource_files(collection)? {
            let path = paths
                .canonicalize(path)
                .map_err(|error| format!("{}: Qt resource {error}", collection.display()))?;
            if !allowed.iter().any(|root| path.starts_with(root)) {
                return Err(
                    format!("Qt resource escapes all admitted roots: {}", path.display()).into(),
                );
            }
            inputs.push(crate::ninja::native_path(path));
        }
        target.qt.resource_inputs.insert(collection.clone(), inputs);
    }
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
    let inherit_script_canvas_templates = !target.script_canvas.inputs.is_empty()
        && target
            .script_canvas
            .template_directory
            .as_os_str()
            .is_empty()
        && target
            .dependencies
            .own()
            .any(|dependency| dependency.target() == Some("Gem/ScriptCanvas.API"));
    for (generation, inherit_templates) in [
        (&mut target.auto_packets, false),
        (&mut target.auto_components, false),
        (&mut target.script_canvas, inherit_script_canvas_templates),
    ] {
        if !generation.inputs.is_empty() {
            if !inherit_templates {
                generation.template_directory = resolve(&generation.template_directory)?;
            }
            generation.package = generation
                .source_root
                .as_deref()
                .map(resolve)
                .transpose()?
                .unwrap_or_else(|| crate::ninja::native_path(base.into()));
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
    } else {
        resolve_source_sets(target, files, directory, false, resolve)?;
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
struct SourcePaths(RefCell<HashMap<OsString, PathBuf>>);

impl SourcePaths {
    fn canonicalize(&self, input: PathBuf) -> Result<PathBuf> {
        // Keep the spelling intact because path separators can affect filesystem resolution.
        let mut paths = self.0.borrow_mut();
        let canonical = match paths.entry(input.into_os_string()) {
            std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::hash_map::Entry::Vacant(entry) => {
                let path = Path::new(entry.key());
                let canonical = fs::canonicalize(path)
                    .map_err(|error| format!("{}: {error}", path.display()))?;
                entry.insert(canonical)
            }
        };
        Ok(canonical.clone())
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
    base.sources.extend(extension.sources);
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
    base.compile_c_as_cpp |= extension.compile_c_as_cpp;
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
    base.staged_sources.extend(extension.staged_sources);
    base.windows_resource_inputs
        .extend(extension.windows_resource_inputs);
    if !extension.ispc.instruction_sets.is_empty() {
        base.ispc.instruction_sets = extension.ispc.instruction_sets;
    }
    base.ispc
        .compile_options
        .extend(extension.ispc.compile_options);
    base.qt.meta_objects.extend(extension.qt.meta_objects);
    base.qt.standalone_moc |= extension.qt.standalone_moc;
    base.qt.user_interfaces.extend(extension.qt.user_interfaces);
    base.qt.resources.extend(extension.qt.resources);
    if extension.qt.ui_include_root.is_some() {
        base.qt.ui_include_root = extension.qt.ui_include_root;
    }
    base.wayland_protocols.extend(extension.wayland_protocols);
    base.qt.resource_inputs.extend(extension.qt.resource_inputs);
    for (field, base, overlay) in [
        (
            "auto_packets",
            &mut base.auto_packets,
            extension.auto_packets,
        ),
        (
            "script_canvas",
            &mut base.script_canvas,
            extension.script_canvas,
        ),
        (
            "auto_components",
            &mut base.auto_components,
            extension.auto_components,
        ),
    ] {
        if !overlay.inputs.is_empty() {
            if !base.inputs.is_empty() {
                return Err(
                    format!("{}: {name} has two {field} declarations", path.display()).into(),
                );
            }
            *base = overlay;
        }
    }
    base.unity
        .excluded_sources
        .extend(extension.unity.excluded_sources);
    base.unity.enabled &= extension.unity.enabled;
    deduplicate_sources(base);
    for (path, settings) in extension.source_options {
        base.source_options
            .entry(path)
            .or_default()
            .merge(&settings);
    }
    base.precompiled_header.merge(&extension.precompiled_header);
    base.optimization = extension.optimization.or(base.optimization);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::TestInvocation;
    use crate::toolchain::Architecture;

    #[test]
    fn opt_in_rhi_profilers_match_the_registered_runtime_dependencies() -> Result<()> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Gems/Atom/RHI/O3B");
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
            target.qt.resources.push("resources.qrc".into());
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
            admitted.qt.resource_inputs.values().next().unwrap(),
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
    fn runtime_directory_applies_runpath_to_shared_objects() -> Result<()> {
        let fixture = tempfile::tempdir()?;
        for name in ["binding.abi3.so", "binding.abi3.so.debug", "__init__.py"] {
            fs::write(fixture.path().join(name), [])?;
        }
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
            false,
            |path| Ok(path.to_path_buf()),
        )?;
        assert_eq!(target.runtime_data.len(), 3);
        for file in target.runtime_data {
            let shared_object = file.destination == Path::new("package/binding.abi3.so");
            assert_eq!(
                file.elf_runpath.as_deref(),
                shared_object.then_some("$ORIGIN/..")
            );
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
                arguments: Vec::new(),
                timeout_seconds: 60,
            },
        );
        build.target.platform = "Windows";
        assert_eq!(library_linkage("AZ/Tests", &tests, &build), Kind::Module);
    }
}
