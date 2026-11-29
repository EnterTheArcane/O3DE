// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use serde::Deserialize;

use crate::Result;
use crate::files::{FileIndex, FileList, FileSelection};
use crate::frontend::{self, BuildContext, Module};
use crate::model::{
    CompileDefinition, GemProducts, Kind, Target, Visibility, Workspace, source_glob,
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
    if build.target_platform.is_empty()
        || !build
            .target_platform
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte))
    {
        return Err(format!("invalid target platform {:?}", build.target_platform).into());
    }
    let resolution = crate::project::resolve(root, project)?;
    let roots = &resolution.roots;
    let mut packages = BTreeSet::new();
    let mut overlays = BTreeSet::<PathBuf>::new();
    let mut visited = resolution.excluded.clone();
    let mut files = FileIndex::excluding(resolution.excluded.clone());
    for directory in roots {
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
    let mut workspace = Workspace {
        engine_root: resolution.engine.clone(),
        ..Workspace::default()
    };
    let mut origins = BTreeMap::<String, PathBuf>::new();
    let mut declared_gems = BTreeSet::new();
    let mut installed_packages = None;
    let mut implementation_dependencies = BTreeMap::new();
    let mut frontend = frontend::Session::default();
    for definition in packages {
        let base = definition.parent().unwrap();
        let mut targets = frontend.load(&definition, build, cache)?;
        let gem_root = base.ancestors().find(|parent| {
            roots.iter().any(|root| parent.starts_with(root)) && parent.join("gem.json").is_file()
        });
        if let Some(gem_root) = gem_root
            && !targets.is_empty()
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
        let proposed = base
            .join("Platform")
            .join(build.target_platform)
            .join("O3B");
        let outside = restricted_overlay(base, build.target_platform)?;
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
            let extensions = frontend.load(overlay, build, cache)?;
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
                if let Some(available) = extension.available {
                    receiver.available = Some(available);
                }
            }
            extensions
        } else {
            BTreeMap::new()
        };
        targets.retain(|_, target| target.available != Some(false));
        for (name, target) in &mut targets {
            if let Some(source) = target.source.take() {
                let source = PreparedSource::resolve(
                    source,
                    base.file_name().and_then(|name| name.to_str()),
                    |selection| {
                        selection
                            .select(&mut files, base, true)?
                            .into_iter()
                            .map(|path| {
                                let resolved = resolve_source(&path, base, roots)?;
                                Ok((path, resolved))
                            })
                            .collect()
                    },
                )
                .map_err(|error| format!("{}: {name}: {error}", definition.display()))?;
                let source_path = source.source_path(root);
                if !target.target.qt.is_empty()
                    || !target.target.auto_packets.inputs.is_empty()
                    || target.target.file_selections.keys().any(|list| {
                        matches!(
                            list,
                            FileList::QtMetaObjects
                                | FileList::QtUserInterfaces
                                | FileList::QtResources
                                | FileList::AutoPackets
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
                resolve_attribution(&mut target.target, base, roots)?;
                if let Some(selectors) = target
                    .target
                    .file_selections
                    .remove(&FileList::LicenseFiles)
                {
                    *FileList::LicenseFiles.paths(&mut target.target)? =
                        select_files(&selectors, &mut files, base, true, |path| {
                            resolve_source(path, base, roots)
                        })?;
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
                resolve_installed(&mut target.target, &directory, &mut files)?;
            } else {
                resolve_paths(&mut target.target, base, roots, &mut files)
                    .map_err(|error| format!("{}: {name}: {error}", definition.display()))?;
            }
        }
        if let Some(overlay) = &overlay {
            let mut allowed_roots = roots.clone();
            allowed_roots.extend(allowed);
            for (name, mut extension) in extensions {
                if let Some(receiver) = targets.get_mut(&name) {
                    resolve_paths(
                        &mut extension.target,
                        overlay.parent().unwrap(),
                        &allowed_roots,
                        &mut files,
                    )?;
                    merge(&mut receiver.target, extension.target, &name, overlay)?;
                }
            }
        }
        for (name, mut target) in targets {
            if !target.gem_implementations.is_empty() {
                implementation_dependencies.insert(name.clone(), target.gem_implementations);
            }
            if target.automatic_linkage {
                target.target.kind = library_linkage(&name, &target.target, build);
            }
            if let Some(module) = target.module {
                let gem_root = gem_root
                    .ok_or_else(|| format!("{}: {name} requires gem.json", definition.display()))?;
                let gem_info: GemDescriptor =
                    serde_json::from_slice(&fs::read(gem_root.join("gem.json"))?)?;
                let mut artifacts = GemArtifacts {
                    workspace: &mut workspace,
                    origins: &mut origins,
                    base,
                    roots,
                    definition: &definition,
                    gem: &gem_info,
                    gem_root,
                    monolithic: build.monolithic,
                };
                let runtime =
                    artifacts.add(&name, target.target, module, None, false, &mut files)?;
                if let Some((mut editor, module)) = target.editor
                    && build.host_platform == build.target_platform
                    && !build.monolithic
                {
                    resolve_paths(&mut editor, base, roots, &mut files)?;
                    artifacts.add(
                        &format!("{name}.Editor"),
                        editor,
                        module,
                        runtime,
                        true,
                        &mut files,
                    )?;
                }
            } else {
                insert_target(
                    &mut workspace,
                    &mut origins,
                    name,
                    target.target,
                    &definition,
                )?;
            }
        }
    }
    for (name, gems) in implementation_dependencies {
        let mut dependencies = Vec::new();
        for gem in gems {
            let implementation = gem_implementation_name(&gem);
            if !workspace.hidden.contains(&implementation) {
                return Err(format!("{name}: {gem} has no linkable implementation").into());
            }
            dependencies.push(implementation);
        }
        workspace
            .targets
            .get_mut(&name)
            .unwrap()
            .dependencies
            .private
            .extend(dependencies);
    }
    crate::launcher::add_launchers(
        &mut workspace,
        &resolution,
        &declared_gems,
        build.target_platform,
        build.monolithic,
    )?;
    if build.monolithic {
        let definition = CompileDefinition::new("AZ_MONOLITHIC_BUILD", None)?;
        for target in workspace.targets.values_mut() {
            if !matches!(target.kind, Kind::Interface | Kind::Imported) {
                target.compile_definitions.private.push(definition.clone());
            }
        }
    }
    resolve_prepared_files(&mut workspace, root, &mut files)?;
    workspace.order()?;
    workspace.origins = origins;
    Ok(workspace)
}

fn library_linkage(name: &str, target: &Target, build: &BuildContext<'_>) -> Kind {
    if target.tests.values().any(|test| test.runner.is_some()) {
        return Kind::Module;
    }
    if build.monolithic
        || build.target_platform == "Emscripten"
        || name.starts_with("3rdParty/")
        || target.source.is_some()
    {
        return Kind::Static;
    }
    Kind::Shared
}

fn gem_implementation_name(name: &str) -> String {
    format!("{name}/implementation")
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

struct GemArtifacts<'a> {
    workspace: &'a mut Workspace,
    origins: &'a mut BTreeMap<String, PathBuf>,
    base: &'a Path,
    roots: &'a BTreeSet<PathBuf>,
    definition: &'a Path,
    gem: &'a GemDescriptor,
    gem_root: &'a Path,
    monolithic: bool,
}

impl GemArtifacts<'_> {
    fn add(
        &mut self,
        name: &str,
        mut target: Target,
        mut module: Module,
        runtime: Option<String>,
        editor: bool,
        files: &mut FileIndex,
    ) -> Result<Option<String>> {
        target.compile_definitions.private.extend([
            CompileDefinition::new("O3DE_GEM_NAME", Some(self.gem.gem_name.clone()))?,
            CompileDefinition::new("O3DE_GEM_VERSION", Some(self.gem.version.clone()))?,
        ]);
        if self.monolithic {
            target.kind = Kind::Static;
        }
        let mut default_includes = Vec::new();
        for (path, publicly) in [("Code/Include", true), ("Code/Source", false)] {
            if self.base.join(path).is_dir() {
                let include = resolve_source(Path::new(path), self.base, self.roots)?;
                if publicly {
                    target.include_directories.public.push(include.clone());
                } else {
                    target.include_directories.private.push(include.clone());
                }
                default_includes.push(include);
            }
        }
        let implementation = if !module.implementation.sources.is_empty()
            || module
                .implementation
                .file_selections
                .contains_key(&FileList::Sources)
            || module.uses_runtime_implementation
        {
            resolve_paths(&mut module.implementation, self.base, self.roots, files)?;
            if module.implementation.sources.is_empty() {
                module.implementation.kind = Kind::Interface;
            }
            module
                .implementation
                .include_directories
                .private
                .extend(default_includes);
            if module.uses_runtime_implementation {
                module
                    .implementation
                    .dependencies
                    .public
                    .push(runtime.ok_or_else(|| {
                        format!("{name}: editor requested a runtime implementation block")
                    })?);
            }
            let implementation = gem_implementation_name(name);
            insert_target(
                self.workspace,
                self.origins,
                implementation.clone(),
                module.implementation,
                self.definition,
            )?;
            self.workspace.hidden.insert(implementation.clone());
            target.dependencies.private.push(implementation.clone());
            Some(implementation)
        } else {
            None
        };
        insert_target(
            self.workspace,
            self.origins,
            name.into(),
            target,
            self.definition,
        )?;
        if editor {
            self.workspace.hidden.insert(name.into());
        }
        let products = self
            .workspace
            .gem_products
            .entry(self.gem_root.to_owned())
            .or_insert_with(|| GemProducts {
                name: self.gem.gem_name.clone(),
                roles: BTreeMap::new(),
            });
        for role in module.roles {
            products.roles.entry(role).or_default().push(name.into());
        }
        Ok(implementation)
    }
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
    if root != directory && marker(directory).is_some() {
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
        } else if entry.directory {
            if ignored_directory_name(Path::new(&entry.name)) {
                continue;
            }
            walk(root, &path, visited, packages, overlays, files)?;
        }
    }
    Ok(())
}

pub(crate) fn ignored_directory_name(path: &Path) -> bool {
    path.to_str().is_some_and(|name| {
        name.starts_with('.')
            || [
                "assets",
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

fn restricted_overlay(package: &Path, platform: &str) -> Result<Option<(PathBuf, PathBuf)>> {
    if matches!(
        platform,
        "Windows" | "Linux" | "Mac" | "Android" | "iOS" | "Emscripten"
    ) {
        return Ok(None);
    }
    for owner in package.ancestors() {
        let Some(descriptor_path) = descriptor(owner) else {
            continue;
        };
        let config: Descriptor = serde_json::from_slice(&fs::read(&descriptor_path)?)?;
        let Some(restricted) = config.restricted else {
            continue;
        };
        let mut root = owner.join("restricted");
        let profile = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
        if let Some(profile) = profile {
            let path = PathBuf::from(profile).join(".o3de/o3de_manifest.json");
            if let Some(manifest) = optional_json::<Manifest>(&path)? {
                for directory in manifest.restricted {
                    if optional_json::<Restricted>(&directory.join("restricted.json"))?
                        .is_some_and(|marker| marker.restricted_name == restricted)
                    {
                        root = directory;
                        break;
                    }
                }
            }
        }
        let path = root
            .join(platform)
            .join(package.strip_prefix(owner)?)
            .join("O3B");
        if path.is_file() {
            let root = fs::canonicalize(root)?;
            let path = fs::canonicalize(path)?;
            if !path.starts_with(&root) {
                return Err(format!(
                    "restricted extension escapes registration: {}",
                    path.display()
                )
                .into());
            }
            return Ok(Some((path, root)));
        }
        break;
    }
    Ok(None)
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
    for path in target
        .sources
        .iter_mut()
        .chain(&mut target.include_directories.private)
        .chain(&mut target.include_directories.public)
        .chain(&mut target.include_directories.interface)
        .chain(&mut target.system_include_directories.private)
        .chain(&mut target.system_include_directories.public)
        .chain(&mut target.system_include_directories.interface)
        .chain(&mut target.runtime_files)
        .chain(target.runtime_data.iter_mut().map(|entry| &mut entry.input))
        .chain(&mut target.system_headers)
        .chain(&mut target.staged_sources)
        .chain(&mut target.windows_resource_inputs)
        .chain(&mut target.attribution_manifest)
        .chain(&mut target.unity.excluded_sources)
        .chain(&mut target.qt.meta_objects)
        .chain(&mut target.qt.user_interfaces)
        .chain(&mut target.qt.resources)
        .chain(&mut target.auto_packets.inputs)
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
    if let Some(header) = &mut target.precompiled_header.file {
        *header = resolve(header)?;
    }
    if let Some(bundle) = &mut target.macos_bundle {
        bundle.info_plist = resolve(&bundle.info_plist)?;
        for input in bundle
            .resources
            .iter_mut()
            .map(|resource| &mut resource.input)
            .chain(&mut bundle.entitlements)
        {
            *input = resolve(input)?;
        }
    }
    for group in &mut target.source_options {
        group.file_root = crate::ninja::native_path(base.to_owned());
        for selector in &mut group.files {
            if let FileSelection::Literal(path) = selector {
                if source_glob(path).is_none() {
                    *path = resolve(path)?;
                } else if let Ok(resolved) = resolve(path)
                    && resolved.is_file()
                {
                    *path = resolved;
                }
            }
        }
        for path in group
            .include_directories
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
    resolve: impl Fn(&Path) -> Result<PathBuf>,
) -> Result<Vec<PathBuf>> {
    let mut seen = BTreeSet::new();
    let mut selected = Vec::new();
    for selection in selections {
        for path in selection.select(files, root, project)? {
            let path = resolve(&path)?;
            if !path.is_file() {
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

fn resolve_file_lists(
    target: &mut Target,
    files: &mut FileIndex,
    root: &Path,
    project: bool,
    resolve: impl Fn(&Path) -> Result<PathBuf>,
) -> Result<()> {
    for (list, selections) in std::mem::take(&mut target.file_selections) {
        let mut selected = select_files(&selections, files, root, project, &resolve)?;
        let paths = list.paths(target)?;
        selected.append(paths);
        let mut seen = BTreeSet::new();
        selected.retain(|path| seen.insert(path.clone()));
        *paths = selected;
    }
    Ok(())
}

pub fn resolve_acquired_files(workspace: &mut Workspace, root: &Path) -> Result<()> {
    resolve_prepared_files(workspace, root, &mut FileIndex::default())
}

fn resolve_prepared_files(
    workspace: &mut Workspace,
    root: &Path,
    files: &mut FileIndex,
) -> Result<()> {
    for (name, target) in &mut workspace.targets {
        if target.file_selections.is_empty() {
            continue;
        }
        if let Some(source) = &target.source {
            let directory = source.source_path(root);
            if directory.is_dir() {
                resolve_file_lists(target, files, &directory, false, |path| {
                    crate::packages::relative_path(path, &directory)
                })
                .map_err(|error| format!("{name}: {error}"))?;
            }
        }
    }
    Ok(())
}

fn resolve_paths(
    target: &mut Target,
    base: &Path,
    allowed: &BTreeSet<PathBuf>,
    files: &mut FileIndex,
) -> Result<()> {
    let resolve = |path: &Path| resolve_source(path, base, allowed);
    resolve_path_fields(target, base, resolve)?;
    resolve_attribution(target, base, allowed)?;
    resolve_file_lists(target, files, base, true, resolve)?;
    for collection in &target.qt.resources {
        let mut inputs = Vec::new();
        for path in crate::generators::resource_files(collection)? {
            let path = fs::canonicalize(&path).map_err(|error| {
                format!(
                    "{}: Qt resource {}: {error}",
                    collection.display(),
                    path.display()
                )
            })?;
            if !allowed.iter().any(|root| path.starts_with(root)) {
                return Err(
                    format!("Qt resource escapes all admitted roots: {}", path.display()).into(),
                );
            }
            inputs.push(crate::ninja::native_path(path));
        }
        target.qt.resource_inputs.insert(collection.clone(), inputs);
    }
    if let Some(path) = &mut target.library_file {
        *path = resolve(path)?;
        if !path.is_file() {
            return Err(format!("imported library is not a file: {}", path.display()).into());
        }
    }
    if !target.auto_packets.inputs.is_empty() {
        target.auto_packets.template_directory = resolve(&target.auto_packets.template_directory)?;
        target.auto_packets.package = crate::ninja::native_path(base.into());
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
    if let Some(library) = &mut target.library_file {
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
    }
    Ok(())
}

pub fn validate_installed(workspace: &Workspace, target: Option<&str>) -> Result<()> {
    let mut selected = BTreeMap::<&str, Vec<&PathBuf>>::new();
    for name in workspace.order_for(target)? {
        let target = &workspace.targets[name];
        if let Some(package) = &target.installed_package {
            selected
                .entry(package)
                .or_default()
                .extend(&target.library_file);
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

fn resolve_source(path: &Path, base: &Path, allowed: &BTreeSet<PathBuf>) -> Result<PathBuf> {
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
    let path = fs::canonicalize(base.join(path))
        .map_err(|error| format!("{}: {error}", base.join(path).display()))?;
    if !allowed.iter().any(|root| path.starts_with(root)) {
        return Err(format!("source path escapes all admitted roots: {}", path.display()).into());
    }
    Ok(crate::ninja::native_path(path))
}

fn resolve_attribution(
    target: &mut Target,
    base: &Path,
    allowed: &BTreeSet<PathBuf>,
) -> Result<()> {
    if let Some(attribution) = &mut target.attribution {
        for file in &mut attribution.license_files {
            *file = resolve_source(file, base, allowed)?;
        }
    }
    Ok(())
}

fn merge(base: &mut Target, extension: Target, name: &str, path: &Path) -> Result<()> {
    if extension.output_name.is_some() {
        base.output_name = extension.output_name;
    }
    if extension.system_header_directory.is_some() {
        base.system_header_directory = extension.system_header_directory;
    }
    if extension.attribution_manifest.is_some() {
        base.attribution_manifest = extension.attribution_manifest;
    }
    if extension.attribution.is_some() {
        base.attribution = extension.attribution;
    }
    for source in extension.sources {
        if base.sources.contains(&source) {
            return Err(format!(
                "{}: {name} repeats source {}",
                path.display(),
                source.display()
            )
            .into());
        }
        base.sources.push(source);
    }
    fn append<T>(base: &mut Visibility<T>, extension: Visibility<T>) {
        base.private.extend(extension.private);
        base.public.extend(extension.public);
        base.interface.extend(extension.interface);
    }
    append(&mut base.dependencies, extension.dependencies);
    append(&mut base.include_directories, extension.include_directories);
    append(
        &mut base.system_include_directories,
        extension.system_include_directories,
    );
    append(&mut base.system_libraries, extension.system_libraries);
    append(&mut base.link_options, extension.link_options);
    append(&mut base.compile_definitions, extension.compile_definitions);
    append(&mut base.compile_options, extension.compile_options);
    base.compile_c_as_cpp |= extension.compile_c_as_cpp;
    base.runtime_files.extend(extension.runtime_files);
    base.runtime_data.extend(extension.runtime_data);
    if let Some(bundle) = extension.macos_bundle {
        if base.macos_bundle.replace(bundle).is_some() {
            return Err(format!(
                "{}: {name} has two macos_bundle declarations",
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
    base.qt.user_interfaces.extend(extension.qt.user_interfaces);
    base.qt.resources.extend(extension.qt.resources);
    if extension.qt.ui_include_root.is_some() {
        base.qt.ui_include_root = extension.qt.ui_include_root;
    }
    base.wayland_protocols.extend(extension.wayland_protocols);
    base.qt.resource_inputs.extend(extension.qt.resource_inputs);
    if !extension.auto_packets.inputs.is_empty() {
        if !base.auto_packets.inputs.is_empty() {
            return Err(format!(
                "{}: {name} has two auto_packets declarations",
                path.display()
            )
            .into());
        }
        base.auto_packets = extension.auto_packets;
    }
    base.unity
        .excluded_sources
        .extend(extension.unity.excluded_sources);
    base.unity.enabled &= extension.unity.enabled;
    base.source_options.extend(extension.source_options);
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
    fn automatic_library_linkage_follows_mode_platform_and_target_intent() {
        let mut build = BuildContext {
            host_platform: "Windows",
            target_platform: "Windows",
            architecture: Architecture::X64,
            configuration: "Profile",
            monolithic: false,
            direct3d12_available: true,
            linux_window_manager: Default::default(),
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
        build.target_platform = "Emscripten";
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
        build.target_platform = "Windows";
        assert_eq!(library_linkage("AZ/Tests", &tests, &build), Kind::Module);
    }
}
