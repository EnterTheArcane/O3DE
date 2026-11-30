// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::Result;
use crate::autogen::{AutoGen, AutogenFamily};
use crate::files::{FileList, FileSelection, Glob};
use crate::generators::Qt;
use crate::ispc::{self, Ispc};
use crate::ninja::Configuration;
use crate::packages::PreparedSource;
use crate::toolchain::Architecture;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    #[default]
    Static,
    Shared,
    Module,
    Object,
    Interface,
    Imported,
    Executable,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Dependency {
    System(String),
    Framework(String),
    #[serde(untagged)]
    Target(String),
}

impl Dependency {
    pub(crate) fn target(&self) -> Option<&str> {
        match self {
            Self::Target(name) => Some(name),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Visibility<T> {
    pub private: Vec<T>,
    pub public: Vec<T>,
    pub interface: Vec<T>,
}

impl<T> Default for Visibility<T> {
    fn default() -> Self {
        Self {
            private: Vec::new(),
            public: Vec::new(),
            interface: Vec::new(),
        }
    }
}

impl<T> Visibility<T> {
    pub fn own(&self) -> impl Iterator<Item = &T> {
        self.private.iter().chain(&self.public)
    }

    pub fn exported(&self) -> impl Iterator<Item = &T> {
        self.public.iter().chain(&self.interface)
    }

    pub fn all(&self) -> impl Iterator<Item = &T> {
        self.own().chain(&self.interface)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CompileDefinition {
    name: String,
    tokens: Option<String>,
}

impl CompileDefinition {
    pub fn new(name: impl Into<String>, tokens: Option<String>) -> Result<Self> {
        let name = name.into();
        if !name.as_bytes().split_first().is_some_and(|(first, rest)| {
            (first.is_ascii_alphabetic() || *first == b'_')
                && rest
                    .iter()
                    .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
        }) {
            return Err(format!("invalid compile definition name {name:?}").into());
        }
        if tokens
            .as_ref()
            .is_some_and(|tokens| tokens.contains(['\0', '\r', '\n']))
        {
            return Err(format!(
                "compile definition {name} contains a null or newline in its raw tokens"
            )
            .into());
        }
        Ok(Self { name, tokens })
    }

    pub fn name(&self) -> &str {
        &self.name
    }
}

pub(crate) fn definition_arguments<'a>(
    definitions: impl IntoIterator<Item = &'a CompileDefinition>,
) -> Result<Vec<String>> {
    let mut seen = BTreeMap::new();
    let mut arguments = Vec::new();
    for definition in definitions {
        let name = definition.name();
        let tokens = definition.tokens.as_deref().unwrap_or("1");
        if let Some(previous) = seen.insert(name, tokens) {
            if previous != tokens {
                return Err(format!(
                    "conflicting compile definitions for {name}: {previous:?} and {tokens:?}"
                )
                .into());
            }
        } else if let Some(tokens) = &definition.tokens {
            arguments.push(format!("{name}={tokens}"));
        } else {
            arguments.push(name.to_owned());
        }
    }
    Ok(arguments)
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Compatibility {
    pub platforms: Vec<String>,
    pub architectures: Vec<Architecture>,
    pub configurations: Vec<Configuration>,
    pub monolithic: Option<bool>,
    pub requires: Vec<bool>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Target {
    pub kind: Kind,
    #[serde(skip)]
    pub incompatibility: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prebuilt_file: Option<PathBuf>,
    pub output_name: Option<String>,
    pub output_subdirectory: Option<PathBuf>,
    pub attribution: Option<Attribution>,
    pub attribution_manifest: Option<PathBuf>,
    pub sources: Vec<PathBuf>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub file_selections: BTreeMap<FileList, Vec<FileSelection>>,
    pub dependencies: Visibility<Dependency>,
    pub include_directories: Visibility<PathBuf>,
    pub system_include_directories: Visibility<PathBuf>,
    pub compile_definitions: Visibility<CompileDefinition>,
    pub compile_options: Visibility<String>,
    pub compile_c_as_cpp: bool,
    pub link_options: Visibility<String>,
    pub export_file: Option<PathBuf>,
    pub unity: Unity,
    pub generated_headers: Vec<GeneratedHeader>,
    pub system_headers: Vec<PathBuf>,
    pub system_header_directory: Option<String>,
    pub staged_sources: Vec<PathBuf>,
    pub windows_resource_inputs: Vec<PathBuf>,
    pub source_options: Vec<SourceOptions>,
    pub precompiled_header: PrecompiledHeader,
    pub optimization: Option<Optimization>,
    pub runtime_files: Vec<PathBuf>,
    pub runtime_data: Vec<RuntimeFile>,
    pub apple_bundle: Option<AppleBundle>,
    pub runtime_dependencies: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub asset_scan_gems: Vec<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub asset_scan_gems_by_role: BTreeMap<String, Vec<String>>,
    pub tests: BTreeMap<String, TestInvocation>,
    pub warnings_disabled: bool,
    pub spirv_tools_revision: Option<String>,
    pub auto_packets: AutoGen,
    pub auto_components: AutoGen,
    pub script_canvas: AutoGen,
    pub ispc: Ispc,
    pub library_file: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub static_archives: Vec<PathBuf>,
    pub installed_package: Option<String>,
    pub qt_tools_directory: Option<PathBuf>,
    pub qt: Qt,
    pub wayland_protocols: Vec<PathBuf>,
    #[serde(skip)]
    pub source: Option<Arc<PreparedSource>>,
}

impl Target {
    pub(crate) fn is_static_library(&self) -> bool {
        self.kind == Kind::Static || !self.static_archives.is_empty()
    }

    pub(crate) fn autogen(&self) -> impl Iterator<Item = (AutogenFamily, &AutoGen)> {
        [
            (AutogenFamily::AutoPackets, &self.auto_packets),
            (AutogenFamily::AutoComponents, &self.auto_components),
            (AutogenFamily::ScriptCanvas, &self.script_canvas),
        ]
        .into_iter()
        .filter(|(_, generation)| !generation.inputs.is_empty())
    }

    pub(crate) fn has_ispc_sources(&self) -> bool {
        self.sources
            .iter()
            .chain(&self.staged_sources)
            .any(|path| ispc::is_source(path))
    }

    pub fn resolve_source_options(&self, name: &str) -> Result<BTreeMap<PathBuf, SourceOptions>> {
        if self.source_options.is_empty()
            || self.file_selections.contains_key(&FileList::Sources)
            || self.file_selections.contains_key(&FileList::StagedSources)
        {
            return Ok(BTreeMap::new());
        }
        let sources: BTreeSet<_> = self
            .sources
            .iter()
            .chain(&self.staged_sources)
            .map(PathBuf::as_path)
            .collect();
        let mut resolved = BTreeMap::<PathBuf, SourceOptions>::new();
        for group in &self.source_options {
            let mut matches = BTreeSet::new();
            for selector in &group.files {
                let legacy;
                let glob = match selector {
                    FileSelection::Glob(glob) => glob,
                    FileSelection::Literal(path) => {
                        if let Some(source) = sources.get(path.as_path()) {
                            matches.insert(*source);
                            continue;
                        }
                        if let Some(source) = sources.get(group.file_root.join(path).as_path()) {
                            matches.insert(*source);
                            continue;
                        }
                        let Some(pattern) = source_glob(path) else {
                            return Err(format!(
                                "{name}: source_options selects a file outside the target sources: {}",
                                path.display()
                            ).into());
                        };
                        let pattern = if cfg!(windows) {
                            pattern.replace('\\', "/")
                        } else {
                            pattern.into()
                        };
                        legacy = Glob {
                            include: vec![pattern],
                            exclude: Vec::new(),
                        };
                        &legacy
                    }
                };
                let matcher = glob
                    .matcher()
                    .map_err(|error| format!("{name}: source_options: {error}"))?;
                matches.extend(sources.iter().copied().filter(|source| {
                    source
                        .strip_prefix(&group.file_root)
                        .is_ok_and(|relative| matcher.matches(relative))
                }));
            }
            for source in matches {
                resolved
                    .entry(source.to_path_buf())
                    .or_default()
                    .merge(group);
            }
        }
        Ok(resolved)
    }

    pub fn runtime_targets(&self) -> impl Iterator<Item = &String> {
        self.runtime_dependencies
            .iter()
            .chain(self.tests.values().filter_map(|test| test.runner.as_ref()))
    }
}

pub(crate) fn source_glob(path: &Path) -> Option<&str> {
    path.to_str().filter(|path| path.contains(['*', '?', '[']))
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Optimization {
    None,
    Size,
    Speed,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct PrecompiledHeader {
    pub file: Option<PathBuf>,
    pub disabled: Option<bool>,
}

impl PrecompiledHeader {
    pub(crate) fn merge(&mut self, other: &Self) {
        if let Some(file) = &other.file {
            self.file = Some(file.clone());
        }
        self.disabled = other.disabled.or(self.disabled);
    }

    pub(crate) fn active(&self) -> Option<&Path> {
        if self.disabled == Some(true) {
            return None;
        }
        self.file.as_deref()
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct SourceUnity {
    pub enabled: Option<bool>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct SourceOptions {
    pub files: Vec<FileSelection>,
    #[serde(skip)]
    pub file_root: PathBuf,
    pub compile_definitions: Vec<CompileDefinition>,
    pub compile_options: Vec<String>,
    pub include_directories: Vec<PathBuf>,
    pub system_include_directories: Vec<PathBuf>,
    pub optimization: Option<Optimization>,
    pub warnings_disabled: Option<bool>,
    pub compile_c_as_cpp: Option<bool>,
    pub unity: SourceUnity,
    pub precompiled_header: PrecompiledHeader,
}

impl SourceOptions {
    pub(crate) fn definitions(&self, inherited: &[String]) -> Result<Vec<String>> {
        let mut definitions: Vec<_> = inherited
            .iter()
            .filter(|definition| {
                let name = definition.split('=').next().unwrap();
                !self
                    .compile_definitions
                    .iter()
                    .any(|item| item.name() == name)
            })
            .cloned()
            .collect();
        definitions.extend(definition_arguments(&self.compile_definitions)?);
        Ok(definitions)
    }

    fn merge(&mut self, group: &Self) {
        for definition in &group.compile_definitions {
            if let Some(previous) = self
                .compile_definitions
                .iter_mut()
                .find(|item| item.name() == definition.name())
            {
                *previous = definition.clone();
            } else {
                self.compile_definitions.push(definition.clone());
            }
        }
        self.compile_options
            .extend(group.compile_options.iter().cloned());
        self.include_directories
            .extend(group.include_directories.iter().cloned());
        self.system_include_directories
            .extend(group.system_include_directories.iter().cloned());
        self.optimization = group.optimization.or(self.optimization);
        self.warnings_disabled = group.warnings_disabled.or(self.warnings_disabled);
        self.compile_c_as_cpp = group.compile_c_as_cpp.or(self.compile_c_as_cpp);
        self.unity.enabled = group.unity.enabled.or(self.unity.enabled);
        self.precompiled_header.merge(&group.precompiled_header);
    }

    pub(crate) fn changes_compilation(&self) -> bool {
        !self.compile_definitions.is_empty()
            || !self.compile_options.is_empty()
            || !self.include_directories.is_empty()
            || !self.system_include_directories.is_empty()
            || self.optimization.is_some()
            || self.warnings_disabled.is_some()
            || self.compile_c_as_cpp.is_some()
            || self.precompiled_header.file.is_some()
            || self.precompiled_header.disabled.is_some()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeFile {
    pub input: PathBuf,
    pub destination: PathBuf,
    pub elf_runpath: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppleBundle {
    pub info_plist: PathBuf,
    #[serde(skip)]
    pub asset_catalog: Option<MacOSAssetCatalog>,
    #[serde(default)]
    pub resources: Vec<RuntimeFile>,
    pub entitlements: Option<PathBuf>,
    #[serde(default)]
    pub hardened_runtime: bool,
}

#[derive(Clone, Debug)]
pub struct MacOSAssetCatalog {
    pub directory: PathBuf,
    pub icon: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TestInvocation {
    pub runner: Option<String>,
    pub arguments: Vec<String>,
    pub timeout_seconds: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Attribution {
    pub name: String,
    pub version: Option<String>,
    pub license: String,
    pub license_files: Vec<PathBuf>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub source_license_files: Vec<FileSelection>,
    pub source_url: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Unity {
    pub enabled: bool,
    pub excluded_sources: Vec<PathBuf>,
}

impl Default for Unity {
    fn default() -> Self {
        Self {
            enabled: true,
            excluded_sources: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GeneratedHeader {
    pub input: PathBuf,
    pub name: String,
}

#[derive(Default)]
pub struct Workspace {
    pub targets: BTreeMap<String, Target>,
    pub(crate) source_workspace: PathBuf,
    pub(crate) engine_root: Option<PathBuf>,
    pub(crate) origins: BTreeMap<String, PathBuf>,
    pub(crate) gem_products: BTreeMap<PathBuf, GemProducts>,
    pub(crate) module_loads: BTreeMap<String, crate::launcher::Modules>,
    pub(crate) unported_launcher_gems: Vec<String>,
}

#[derive(Deserialize, Serialize)]
pub(crate) struct GemProducts {
    pub name: String,
    pub modules: Vec<String>,
    pub roles: BTreeMap<String, Vec<String>>,
}

impl Workspace {
    pub fn compatible_targets(&self) -> impl Iterator<Item = (&String, &Target)> {
        self.targets
            .iter()
            .filter(|(_, target)| target.incompatibility.is_none())
    }

    pub(crate) fn products_for(&self, gem: &Path, role: &str) -> &[String] {
        let Some(products) = self.gem_products.get(gem) else {
            return &[];
        };
        products
            .roles
            .get(role)
            .or_else(|| {
                if role == "headless_server" {
                    products.roles.get("server")
                } else {
                    None
                }
            })
            .map_or(&[], Vec::as_slice)
    }
}

#[derive(Default)]
pub struct CompileUsage {
    pub qt_tools: BTreeSet<PathBuf>,
    pub includes: Vec<PathBuf>,
    pub system_includes: Vec<PathBuf>,
    pub definitions: Vec<String>,
    pub options: Vec<String>,
    pub generated_by: Vec<String>,
}

impl Workspace {
    pub fn runtime_closure<'a>(&'a self, owner: &'a str) -> BTreeSet<&'a str> {
        self.deployment_closure(owner, false)
    }

    pub fn deployment_closure<'a>(
        &'a self,
        owner: &'a str,
        include_owner_interface: bool,
    ) -> BTreeSet<&'a str> {
        let mut closure = BTreeSet::new();
        let mut pending = vec![owner];
        while let Some(name) = pending.pop() {
            if !closure.insert(name) {
                continue;
            }
            let target = &self.targets[name];
            pending.extend(
                target
                    .dependencies
                    .own()
                    .filter_map(Dependency::target)
                    .chain(target.runtime_dependencies.iter().map(String::as_str)),
            );
            if name != owner || include_owner_interface {
                pending.extend(
                    target
                        .dependencies
                        .interface
                        .iter()
                        .filter_map(Dependency::target),
                );
            }
        }
        closure
    }

    pub fn order(&self) -> Result<Vec<&str>> {
        self.order_for(None)
    }

    pub fn order_for(&self, target: Option<&str>) -> Result<Vec<&str>> {
        let mut path = Vec::new();
        let mut visited = BTreeSet::new();
        let mut ordered = Vec::new();
        if let Some(target) = target {
            let (name, _) = self
                .targets
                .get_key_value(target)
                .ok_or_else(|| format!("missing target {target}"))?;
            self.visit(name, &mut path, &mut visited, &mut ordered)?;
        } else {
            for (name, _) in self.compatible_targets() {
                self.visit(name, &mut path, &mut visited, &mut ordered)?;
            }
        }
        Ok(ordered)
    }

    fn visit<'a>(
        &'a self,
        name: &'a str,
        path: &mut Vec<&'a str>,
        visited: &mut BTreeSet<&'a str>,
        ordered: &mut Vec<&'a str>,
    ) -> Result<()> {
        if visited.contains(name) {
            return Ok(());
        }
        if let Some(index) = path.iter().position(|item| *item == name) {
            let mut cycle = path[index..].to_vec();
            cycle.push(name);
            return Err(format!("dependency cycle: {}", cycle.join(" -> ")).into());
        }
        let target = self.targets.get(name).ok_or_else(|| {
            format!(
                "missing target {name}{}",
                path.last()
                    .map_or(String::new(), |parent| { format!(" required by {parent}") })
            )
        })?;
        if let Some(reason) = &target.incompatibility {
            let consumer = path
                .last()
                .map_or(String::new(), |parent| format!(" required by {parent}"));
            return Err(format!("target {name}{consumer} is incompatible: {reason}").into());
        }
        path.push(name);
        if target.prebuilt_file.is_some() && !matches!(target.kind, Kind::Static | Kind::Module) {
            return Err(format!(
                "{name}: prebuilt_file requires a static library or loadable module"
            )
            .into());
        }
        if target.apple_bundle.is_some() && target.kind != Kind::Executable {
            return Err(format!("{name}: apple_bundle requires an application").into());
        }
        if target.export_file.is_some()
            && !matches!(target.kind, Kind::Shared | Kind::Module | Kind::Executable)
        {
            return Err(
                format!("{name}: export_file requires an executable or loadable library").into(),
            );
        }
        for dependency in target.dependencies.all() {
            match dependency {
                Dependency::Target(target) => self.visit(target, path, visited, ordered)?,
                Dependency::System(library) | Dependency::Framework(library) => {
                    if library.is_empty()
                        || library.starts_with(['-', '@'])
                        || library.contains(['/', '\\', ':'])
                        || library.chars().any(char::is_control)
                    {
                        return Err(format!("{name}: invalid link dependency {library:?}").into());
                    }
                }
            }
        }
        for dependency in target.runtime_targets() {
            self.visit(dependency, path, visited, ordered)?;
        }
        for (suite, test) in &target.tests {
            if let Some(runner) = &test.runner {
                if !matches!(target.kind, Kind::Module | Kind::Shared) {
                    return Err(
                        format!("{name}: the {suite} suite requires a loadable library").into(),
                    );
                }
                if self.targets[runner].kind != Kind::Executable {
                    return Err(format!(
                        "{name}: the {suite} suite runner {runner} must be an application"
                    )
                    .into());
                }
            } else if target.kind != Kind::Executable {
                return Err(
                    format!("{name}: the {suite} suite needs an executable or a runner").into(),
                );
            }
            if test.timeout_seconds == 0 {
                return Err(
                    format!("{name}: the {suite} suite must have a positive timeout").into(),
                );
            }
        }
        path.pop();
        visited.insert(name);
        ordered.push(name);
        Ok(())
    }

    pub fn compile_usage(&self, name: &str) -> Result<CompileUsage> {
        let declared = &self.targets[name].compile_definitions;
        if !declared.interface.is_empty() {
            definition_arguments(declared.exported())
                .map_err(|error| format!("{name}: {error}"))?;
        }
        let mut usage = CompileUsage::default();
        let mut definitions = Vec::new();
        self.collect_usage(
            name,
            false,
            &mut BTreeSet::new(),
            &mut usage,
            &mut definitions,
        );
        usage.definitions =
            definition_arguments(definitions).map_err(|error| format!("{name}: {error}"))?;
        Ok(usage)
    }

    #[tracing::instrument(
        name = "graph.compile_usage",
        level = "trace",
        skip_all,
        fields(target = %name, configuration = %configuration.name())
    )]
    pub fn compile_usage_for(
        &self,
        name: &str,
        configuration: Configuration,
    ) -> Result<CompileUsage> {
        let mut usage = self.compile_usage(name)?;
        let assertion_macro = if configuration == Configuration::Debug {
            "_DEBUG"
        } else {
            "NDEBUG"
        };
        if !usage
            .definitions
            .iter()
            .any(|definition| definition.split('=').next() == Some(assertion_macro))
        {
            usage.definitions.push(assertion_macro.into());
        }
        Ok(usage)
    }

    fn collect_usage<'a>(
        &'a self,
        name: &'a str,
        exported: bool,
        seen: &mut BTreeSet<&'a str>,
        usage: &mut CompileUsage,
        definitions: &mut Vec<&'a CompileDefinition>,
    ) {
        if !seen.insert(name) {
            return;
        }
        let target = &self.targets[name];
        // Targets can generate headers with the same include path as their dependencies.
        if !target.generated_headers.is_empty()
            || !target.system_headers.is_empty()
            || target.autogen().next().is_some()
            || target.has_ispc_sources()
            || !target.qt.is_empty()
            || !target.wayland_protocols.is_empty()
        {
            usage.generated_by.push(name.to_string());
        }
        if exported {
            usage
                .qt_tools
                .extend(target.qt_tools_directory.iter().cloned());
            usage
                .system_includes
                .extend(target.system_include_directories.exported().cloned());
            usage
                .includes
                .extend(target.include_directories.exported().cloned());
            definitions.extend(target.compile_definitions.exported());
            usage
                .options
                .extend(target.compile_options.exported().cloned());
            for dependency in target
                .dependencies
                .exported()
                .filter_map(Dependency::target)
            {
                self.collect_usage(dependency, true, seen, usage, definitions);
            }
        } else {
            usage
                .system_includes
                .extend(target.system_include_directories.own().cloned());
            usage
                .includes
                .extend(target.include_directories.own().cloned());
            definitions.extend(target.compile_definitions.own());
            usage.options.extend(target.compile_options.own().cloned());
            for dependency in target.dependencies.own().filter_map(Dependency::target) {
                self.collect_usage(dependency, true, seen, usage, definitions);
            }
        }
    }

    // Keep repeated archives and declaration order for linkers that scan left to right.
    pub fn link_dependencies(&self, name: &str) -> Vec<(&Dependency, bool)> {
        let mut ordered = Vec::new();
        for dependency in self.targets[name].dependencies.own() {
            self.collect_link(dependency, true, &mut ordered);
        }
        ordered
    }

    fn collect_link<'a>(
        &'a self,
        dependency: &'a Dependency,
        include_objects: bool,
        ordered: &mut Vec<(&'a Dependency, bool)>,
    ) {
        ordered.push((dependency, include_objects));
        let Some(name) = dependency.target() else {
            return;
        };
        let target = &self.targets[name];
        let static_library = target.is_static_library();
        let include_objects = include_objects && !static_library;
        if static_library || target.kind == Kind::Object {
            for dependency in &target.dependencies.private {
                self.collect_link(dependency, include_objects, ordered);
            }
        }
        for dependency in target.dependencies.exported() {
            self.collect_link(dependency, include_objects, ordered);
        }
    }
}
