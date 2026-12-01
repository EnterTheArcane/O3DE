// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::num::NonZeroUsize;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, ExitStatus};

use ninja_writer::{BuildVariables, Ninja, RuleVariables, Variables, escape, escape_build};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::Result;
use crate::ispc;
use crate::model::{Dependency, Kind, Optimization, SourceOptions, Workspace};
use crate::toolchain::{Family, Toolchain};

pub const BUILD_ROOT: &str = "Build/Native";
pub(crate) const GENERATED_DIRECTORY: &str = "Generated";
const INTERMEDIATE_DIRECTORY: &str = "Intermediate";
const OUTPUT_MANIFEST: &str = "BuildOutputs.json";

#[derive(Clone, Copy, Default)]
pub struct JobPools {
    pub compile: Option<NonZeroUsize>,
    pub link: Option<NonZeroUsize>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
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
    Runpath,
    Ispc,
    Link,
    Moc,
    ObjectiveCxx,
    PrebuiltArchive,
    PrebuiltModule,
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
            Self::Runpath => "RUNPATH",
            Self::Ispc => "ISPC",
            Self::Link => "LINK",
            Self::Moc => "MOC",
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
        (self.is_compilation() && self != Self::Ispc) || matches!(self, Self::Archive | Self::Link)
    }

    fn is_compilation(self) -> bool {
        matches!(
            self,
            Self::C | Self::Cxx | Self::ObjectiveCxx | Self::Assembly | Self::Ispc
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
    pub arguments: Vec<String>,
    pub outputs: Vec<PathBuf>,
    pub inputs: Vec<PathBuf>,
    pub implicit: Vec<PathBuf>,
    pub order_only: Vec<PathBuf>,
}

#[derive(Default)]
pub struct BuildPlan {
    pub actions: Vec<Action>,
    pub files: BTreeMap<PathBuf, Vec<u8>>,
    pub targets: BTreeMap<String, Vec<PathBuf>>,
    pub artifacts: BTreeMap<String, BTreeSet<PathBuf>>,
    pub includes: BTreeMap<String, Vec<PathBuf>>,
    pub compile_definitions: BTreeMap<String, Vec<String>>,
    archive_helper: Option<PathBuf>,
}

#[derive(Default)]
struct Product {
    outputs: Vec<PathBuf>,
    objects: Vec<PathBuf>,
    link_input: Option<PathBuf>,
}

#[derive(Clone, Copy)]
enum LinkInput<'a> {
    File(&'a PathBuf),
    System(&'a str),
    Framework(&'a str),
}

#[derive(Clone, Copy)]
enum HeaderCompiler {
    Msvc,
    Gcc,
    Clang,
}

impl BuildPlan {
    #[tracing::instrument(
        name = "ninja.lower",
        skip_all,
        fields(architecture = %tools.architecture.name(), configuration = %configuration.name())
    )]
    pub fn lower(
        workspace: &Workspace,
        tools: &Toolchain,
        configuration: Configuration,
        unity: bool,
        executable: &Path,
        mac_sign_identity: Option<&str>,
    ) -> Result<Self> {
        let mut plan = Self::default();
        let mut products = BTreeMap::<&str, Product>::new();
        let mut deployment = BTreeMap::new();
        let patchelf = std::cell::LazyCell::new(|| crate::toolchain::find_program("patchelf").ok());
        let ispc_compiler = std::cell::LazyCell::new(|| {
            crate::toolchain::find_program("ispc")
                .ok()
                .map(|path| fs::canonicalize(path).map(native_path))
                .transpose()
        });
        let mut generated_outputs = BTreeMap::<String, Vec<PathBuf>>::new();
        let bin = PathBuf::from("bin").join(configuration.name());
        let msvc = tools.family == Family::Msvc;
        let apple_target = tools.apple_target().is_some();
        #[cfg(target_os = "linux")]
        let lld = tools.linux_lld();
        // GNU ld needs an explicit group to resolve references to earlier archives.
        let group_libraries = !msvc && !apple_target && tools.android.is_none();
        if cfg!(windows) && !msvc {
            plan.archive_helper = Some(executable.to_owned());
        }
        let mut header_compilers = BTreeMap::<PathBuf, HeaderCompiler>::new();
        let order = workspace.order()?;
        plan.files
            .insert("Toolchain.stamp".into(), fingerprint(tools)?);

        for name in order {
            let _target = tracing::debug_span!("ninja.lower_target", target = %name).entered();
            let target = &workspace.targets[name];
            let source_options = &target.source_options;
            let inherited_options = SourceOptions::default();
            let stem = target
                .output_name
                .as_deref()
                .unwrap_or_else(|| name.rsplit('/').next().unwrap());
            if stem.is_empty()
                || !stem
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
                || matches!(stem, "." | "..")
            {
                return Err(format!("invalid artifact name for {name}").into());
            }
            let identity = digest(name.as_bytes());
            let intermediate =
                PathBuf::from(INTERMEDIATE_DIRECTORY).join(format!("{stem}_{}", &identity[..12]));
            let mut product = Product::default();
            let usage = workspace.compile_usage_for(name, configuration)?;
            let mut includes = usage.includes;
            let mut system_includes = usage.system_includes;
            let mut generated = Vec::new();
            if let Some(revision) = &target.spirv_tools_revision {
                let tools_source = target
                    .source
                    .as_ref()
                    .ok_or("SPIRV-Tools tables require an acquired tools source")?;
                let header_source = target
                    .dependencies
                    .own()
                    .filter_map(Dependency::target)
                    .find(|name| *name == "3rdParty/spirv-headers")
                    .and_then(|name| workspace.targets[name].source.as_ref())
                    .ok_or(
                        "SPIRV-Tools tables require an acquired 3rdParty/spirv-headers dependency",
                    )?;
                let directory = PathBuf::from(GENERATED_DIRECTORY)
                    .join(&identity[..16])
                    .join("SPIRV");
                let action = crate::spirv_tools::action(
                    name,
                    executable,
                    &tools_source.source_path(&workspace.source_workspace),
                    &header_source
                        .source_path(&workspace.source_workspace)
                        .join("include"),
                    &directory,
                    revision,
                )?;
                includes.push(directory);
                generated.extend(action.outputs.iter().cloned());
                plan.actions.push(action);
            }
            let modules = workspace.module_loads.get(name);
            if let Some(modules) = modules.filter(|modules| modules.monolithic) {
                let directory = PathBuf::from(GENERATED_DIRECTORY).join(&identity[..16]);
                let header = directory.join("StaticModules.inl");
                plan.files.insert(header.clone(), modules.static_header()?);
                plan.artifacts
                    .entry(name.into())
                    .or_default()
                    .insert(header.clone());
                includes.push(directory);
                generated.push(header);
            }
            let mut individual = Vec::new();
            let mut staged_inputs = BTreeMap::new();
            let stage = PathBuf::from(GENERATED_DIRECTORY)
                .join(&identity[..16])
                .join("Sources");
            for original in &target.staged_sources {
                let source = stage.join(staged_filename(original)?);
                plan.actions
                    .push(copy_action(name, executable, original, source.clone())?);
                let options = source_options.get(original).unwrap_or(&inherited_options);
                if let Some(operation) = translation_unit(
                    name,
                    &source,
                    options.compile_c_as_cpp.unwrap_or(target.compile_c_as_cpp),
                )? {
                    individual.push((
                        source.clone(),
                        operation,
                        Vec::new(),
                        path_text(original)?.into(),
                    ));
                } else {
                    generated.push(source.clone());
                }
                staged_inputs.insert(source, original);
            }

            for (family, generation) in target.autogen() {
                let root = PathBuf::from(GENERATED_DIRECTORY).join(&identity[..16]);
                let (action, inputs, contents) =
                    generation.action_for(family, name, &root, executable)?;
                plan.files.insert(inputs.clone(), contents);
                plan.artifacts
                    .entry(name.into())
                    .or_default()
                    .insert(inputs);
                for source in action
                    .outputs
                    .iter()
                    .filter(|path| path.extension().is_some_and(|ext| ext == "cpp"))
                {
                    individual.push((
                        source.clone(),
                        Operation::Cxx,
                        Vec::new(),
                        path_text(source)?.to_owned(),
                    ));
                }
                generated_outputs
                    .entry(name.into())
                    .or_default()
                    .extend(action.outputs.iter().cloned());
                plan.actions.push(action);
            }
            if !target.wayland_protocols.is_empty() {
                let root = PathBuf::from(GENERATED_DIRECTORY)
                    .join(&identity[..16])
                    .join("Wayland");
                for action in
                    crate::generators::wayland_actions(name, &target.wayland_protocols, &root)?
                {
                    let output = &action.outputs[0];
                    if output.extension().is_some_and(|ext| ext == "c") {
                        individual.push((
                            output.clone(),
                            Operation::C,
                            Vec::new(),
                            path_text(output)?.to_owned(),
                        ));
                    } else {
                        generated_outputs
                            .entry(name.into())
                            .or_default()
                            .push(output.clone());
                    }
                    plan.actions.push(action);
                }
            }
            if !target.qt.is_empty() {
                let root = PathBuf::from(GENERATED_DIRECTORY)
                    .join(&identity[..16])
                    .join("Qt");
                if usage.qt_tools.len() > 1 {
                    return Err(format!(
                        "{name}: dependencies provide conflicting Qt tool directories"
                    )
                    .into());
                }
                for action in target.qt.actions(
                    name,
                    &root,
                    &includes,
                    &system_includes,
                    &usage.definitions,
                    usage.qt_tools.first().map(PathBuf::as_path),
                )? {
                    let source = &action.outputs[0];
                    if source.extension().is_some_and(|ext| ext == "cpp") {
                        individual.push((
                            source.clone(),
                            Operation::Cxx,
                            Vec::new(),
                            path_text(source)?.to_owned(),
                        ));
                    }
                    generated_outputs
                        .entry(name.into())
                        .or_default()
                        .push(source.clone());
                    plan.actions.push(action);
                }
            }

            let mut ispc_units = Vec::new();
            let mut ispc_headers = BTreeSet::new();
            for source in target
                .sources
                .iter()
                .chain(staged_inputs.keys())
                .filter(|path| ispc::is_source(path))
            {
                if matches!(target.kind, Kind::Interface | Kind::Imported) {
                    return Err(format!(
                        "{name}: target has no compilation product for {}",
                        source.display()
                    )
                    .into());
                }
                let headers = PathBuf::from(GENERATED_DIRECTORY)
                    .join(&identity[..16])
                    .join("ISPC");
                let outputs = target.ispc.outputs(
                    source,
                    &intermediate,
                    &headers,
                    if msvc { "obj" } else { "o" },
                )?;
                for header in &outputs.headers {
                    if !ispc_headers.insert(header.clone()) {
                        return Err(format!(
                            "{name}: multiple ISPC inputs generate {}",
                            header.display()
                        )
                        .into());
                    }
                }
                ispc_units.push((source, outputs));
            }
            if !ispc_headers.is_empty() {
                generated_outputs
                    .entry(name.into())
                    .or_default()
                    .extend(ispc_headers.iter().cloned());
            }
            for generator_owner in usage.generated_by {
                let generator_digest = digest(generator_owner.as_bytes());
                let include = PathBuf::from(GENERATED_DIRECTORY).join(&generator_digest[..16]);
                includes.push(include.clone());
                if let Some(outputs) = generated_outputs.get(&generator_owner) {
                    let target = &workspace.targets[&generator_owner];
                    for (family, _) in target.autogen() {
                        includes.push(include.join(family.output_directory()));
                    }
                    if !target.qt.is_empty() {
                        let qt = include.join("Qt");
                        includes.push(qt.clone());
                        if let Some(base) = &target.qt.ui_include_root {
                            // Mirror visible source include roots that contain generated UI headers.
                            let ui_includes: Vec<_> = includes
                                .iter()
                                .filter(|directory| {
                                    target
                                        .qt
                                        .user_interfaces
                                        .iter()
                                        .any(|ui| ui.starts_with(directory))
                                })
                                .filter_map(|directory| directory.strip_prefix(base).ok())
                                .filter(|relative| !relative.as_os_str().is_empty())
                                .map(|relative| qt.join(relative))
                                .collect();
                            includes.extend(ui_includes);
                        }
                    }
                    if !target.wayland_protocols.is_empty() {
                        includes.push(include.join("Wayland"));
                    }
                    if target.has_ispc_sources() {
                        includes.push(include.join("ISPC"));
                    }
                    generated.extend(
                        outputs
                            .iter()
                            .filter(|path| path.extension().is_some_and(|ext| ext != "cpp"))
                            .cloned(),
                    );
                }
                let generator = &workspace.targets[&generator_owner];
                for header in &generator.generated_headers {
                    validate_leaf(&header.name)?;
                    let output = include.join(&header.name);
                    generated.push(output.clone());
                    if generator_owner == name {
                        plan.actions
                            .push(copy_action(name, executable, &header.input, output)?);
                    }
                }
                if !generator.system_headers.is_empty() {
                    let system = include.join("SystemHeaders");
                    let directory = header_directory(
                        system.clone(),
                        generator.system_header_directory.as_deref(),
                    )?;
                    for header in &generator.system_headers {
                        let output = directory.join(staged_filename(header)?);
                        generated.push(output.clone());
                        if generator_owner == name {
                            plan.actions
                                .push(copy_action(name, executable, header, output)?);
                        }
                    }
                    system_includes.push(system);
                }
            }

            for (source, outputs) in ispc_units {
                let original = staged_inputs.get(source).copied().unwrap_or(source);
                let options = source_options.get(original).unwrap_or(&inherited_options);
                let include_paths = includes
                    .iter()
                    .chain(&options.includes)
                    .chain(&system_includes)
                    .chain(&options.system_include_directories);
                let arguments = target.ispc.arguments(
                    source,
                    &outputs,
                    configuration,
                    tools.architecture,
                    target,
                    options,
                    include_paths,
                    options.definitions(&usage.definitions)?,
                )?;
                let compiler = ispc_compiler
                    .as_ref()
                    .map_err(|error| format!("{name}: resolve ISPC compiler: {error}"))?;
                let mut implicit: Vec<_> = generated
                    .iter()
                    .filter(|path| !ispc_headers.contains(*path))
                    .cloned()
                    .collect();
                implicit.extend(compiler.iter().cloned());
                product.objects.extend(outputs.objects.iter().cloned());
                plan.actions.push(Action {
                    owner: name.into(),
                    operation: Operation::Ispc,
                    description: path_text(original)?.into(),
                    program: compiler.clone().unwrap_or_else(|| PathBuf::from("ispc")),
                    arguments,
                    outputs: outputs.objects.into_iter().chain(outputs.headers).collect(),
                    inputs: vec![source.clone()],
                    implicit,
                    order_only: Vec::new(),
                });
            }

            let mut batches = [Vec::new(), Vec::new()];
            for source in &target.sources {
                let options = source_options.get(source).unwrap_or(&inherited_options);
                let Some(operation) = translation_unit(
                    name,
                    source,
                    options.compile_c_as_cpp.unwrap_or(target.compile_c_as_cpp),
                )?
                else {
                    continue;
                };
                let unity_enabled = options.unity.unwrap_or_else(|| {
                    target.unity.enabled && !target.unity.excluded_sources.contains(source)
                });
                if unity
                    && matches!(operation, Operation::C | Operation::Cxx)
                    && unity_enabled
                    && !options.changes_compilation()
                {
                    batches[usize::from(operation == Operation::Cxx)].push(source);
                } else {
                    individual.push((
                        source.clone(),
                        operation,
                        Vec::new(),
                        path_text(source)?.to_owned(),
                    ));
                }
            }
            for (index, sources) in batches.into_iter().enumerate() {
                let (language, operation) = [("c", Operation::C), ("cpp", Operation::Cxx)][index];
                for (batch, members) in sources.chunks(8).enumerate() {
                    let source = intermediate.join(format!("Unity_{batch}.{language}"));
                    let mut contents = String::new();
                    for member in members {
                        let path = path_text(member)?.replace('\\', "/");
                        if path.contains('"') {
                            return Err(
                                format!("unity source cannot contain a quote: {path}").into()
                            );
                        }
                        contents.push_str(&format!("#include \"{path}\"\n"));
                    }
                    plan.files.insert(source.clone(), contents.into_bytes());
                    plan.artifacts
                        .entry(name.into())
                        .or_default()
                        .insert(source.clone());
                    let description = format!(
                        "{} ({} sources)",
                        source.file_name().unwrap().to_string_lossy(),
                        members.len()
                    );
                    individual.push((
                        source,
                        operation,
                        members.iter().map(|path| (*path).clone()).collect(),
                        description,
                    ));
                }
            }

            for (source, operation, members, description) in individual {
                if matches!(target.kind, Kind::Interface | Kind::Imported) {
                    return Err(format!(
                        "{name}: target has no compilation product for {}",
                        source.display()
                    )
                    .into());
                }
                let key = digest(path_text(&source)?.as_bytes());
                let output =
                    intermediate
                        .join(&key[..20])
                        .with_extension(if msvc { "obj" } else { "o" });
                let original = staged_inputs.get(&source).copied().unwrap_or(&source);
                let options = source_options.get(original).unwrap_or(&inherited_options);
                let definitions = options.definitions(&usage.definitions)?;
                if operation == Operation::WindowsResource {
                    let program = tools.resource_compiler.as_ref().ok_or_else(|| {
                        format!(
                            "{name}: {} requires the Windows SDK resource compiler",
                            source.display()
                        )
                    })?;
                    let output = output.with_extension("res");
                    let mut arguments = vec!["/nologo".into(), "/x".into()];
                    // rc.exe resolves embedded asset filenames through its include path.
                    if let Some(directory) = original.parent() {
                        arguments.push(format!("/I{}", path_text(directory)?));
                    }
                    for directory in includes
                        .iter()
                        .chain(&options.includes)
                        .chain(&system_includes)
                        .chain(&options.system_include_directories)
                        .chain(&tools.includes)
                    {
                        arguments.push(format!("/I{}", path_text(directory)?));
                    }
                    for definition in definitions {
                        arguments.push(format!("/D{definition}"));
                    }
                    arguments.extend([
                        format!("/fo{}", path_text(&output)?),
                        path_text(&source)?.to_owned(),
                    ]);
                    let mut implicit = generated.clone();
                    implicit.push("Toolchain.stamp".into());
                    implicit.extend(target.windows_resource_inputs.iter().cloned());
                    plan.actions.push(Action {
                        owner: name.into(),
                        operation,
                        description,
                        program: program.clone(),
                        arguments,
                        outputs: vec![output.clone()],
                        inputs: vec![source],
                        implicit,
                        order_only: Vec::new(),
                    });
                    product.objects.push(output);
                    continue;
                }
                let optimization = options.optimization.or(target.optimization);
                let mut arguments = tools
                    .android
                    .as_ref()
                    .map(|android| android.compile_arguments(operation.is_cpp()))
                    .unwrap_or_default();
                if let Some(apple) = tools.apple_target() {
                    arguments.extend(apple.arguments()?);
                }
                if options
                    .warnings_disabled
                    .unwrap_or(target.warnings_disabled)
                {
                    arguments.push(if msvc { "/w" } else { "-w" }.into());
                }
                for include in includes
                    .iter()
                    .chain(&options.includes)
                    .chain(tools.includes.iter().filter(|_| !msvc))
                {
                    arguments.push(format!(
                        "{}{}",
                        if msvc { "/I" } else { "-I" },
                        path_text(include)?
                    ));
                }
                // Package system headers must precede overlapping Windows SDK headers.
                let external_includes = system_includes
                    .iter()
                    .chain(&options.system_include_directories)
                    .chain(tools.includes.iter().filter(|_| msvc));
                if msvc && external_includes.clone().next().is_some() {
                    arguments.push("/external:W0".into());
                }
                for include in external_includes {
                    let path = path_text(include)?;
                    if msvc {
                        arguments.push(format!("/external:I{path}"));
                    } else {
                        arguments.extend(["-isystem".into(), path.into()]);
                    }
                }
                for definition in definitions {
                    arguments.push(format!("{}{}", if msvc { "/D" } else { "-D" }, definition));
                }
                arguments.extend(usage.options.iter().cloned());
                arguments.extend(options.compile_options.iter().cloned());
                if let Some(optimization) = optimization {
                    arguments.push(optimization_argument(tools.family, optimization).into());
                }
                let mut implicit = generated.clone();
                implicit.push("Toolchain.stamp".into());
                let program = if operation.is_cpp() {
                    &tools.cpp
                } else {
                    &tools.c
                };
                let mut action = Action {
                    owner: name.into(),
                    operation,
                    description,
                    program: program.clone(),
                    arguments,
                    outputs: vec![output.clone()],
                    inputs: vec![source],
                    implicit,
                    order_only: Vec::new(),
                };
                let mut precompiled_header = target.precompiled_header.clone();
                precompiled_header.merge(&options.precompiled_header);
                if let Some(header) = precompiled_header
                    .active()
                    .filter(|_| operation != Operation::Assembly)
                {
                    let compiler = match header_compilers.entry(program.clone()) {
                        std::collections::btree_map::Entry::Occupied(entry) => *entry.get(),
                        std::collections::btree_map::Entry::Vacant(entry) => {
                            *entry.insert(header_compiler(tools.family, program)?)
                        }
                    };
                    if let Some(object) = plan.use_precompiled_header(
                        &mut action,
                        header,
                        &intermediate,
                        compiler,
                        configuration,
                        optimization,
                    )? {
                        product.objects.push(object);
                    }
                }
                action.arguments = compile_arguments(
                    tools.family,
                    configuration,
                    operation,
                    &action.inputs[0],
                    &output,
                    optimization.is_none(),
                    action.arguments,
                )?;
                action.implicit.extend(members);
                plan.actions.push(action);
                product.objects.push(output);
            }

            let dependencies = workspace.link_dependencies(name);
            let mut link_inputs: Vec<_> = product.objects.iter().map(LinkInput::File).collect();
            let mut included_objects = BTreeSet::new();
            let mut order_only = Vec::new();
            for (dependency, include_objects) in &dependencies {
                let name = match dependency {
                    Dependency::System(name) => {
                        link_inputs.push(LinkInput::System(name));
                        continue;
                    }
                    Dependency::Framework(name) => {
                        link_inputs.push(LinkInput::Framework(name));
                        continue;
                    }
                    Dependency::Target(name) => name.as_str(),
                };
                let archives = &workspace.targets[name].static_archives;
                let dependency = &products[name];
                if !archives.is_empty() {
                    link_inputs.extend(archives.iter().map(LinkInput::File));
                } else if let Some(input) = &dependency.link_input {
                    link_inputs.push(LinkInput::File(input));
                } else if dependency.outputs.is_empty() && *include_objects {
                    for object in &dependency.objects {
                        if included_objects.insert(object.clone()) {
                            link_inputs.push(LinkInput::File(object));
                        }
                    }
                } else {
                    order_only.extend(dependency.outputs.clone());
                }
            }

            if let Some(source) = &target.prebuilt_file {
                if !product.objects.is_empty() {
                    return Err(
                        format!("{name}: a prebuilt artifact cannot compile sources").into(),
                    );
                }
                let filename = staged_filename(source)?;
                let (operation, output) = match target.kind {
                    Kind::Static => (Operation::PrebuiltArchive, intermediate.join(filename)),
                    Kind::Module => (Operation::PrebuiltModule, bin.join(filename)),
                    _ => return Err(format!("{name}: unsupported prebuilt target kind").into()),
                };
                let mut action = copy_action(name, executable, source, output.clone())?;
                action.operation = operation;
                if target.kind == Kind::Static {
                    product.link_input = Some(output.clone());
                }
                product.outputs.push(output);
                plan.actions.push(action);
            } else if target.kind == Kind::Imported {
                if target.library_file.is_none() && target.static_archives.is_empty() {
                    return Err(format!(
                        "{name}: imported library requires library_file or static_archives"
                    )
                    .into());
                }
                product.link_input = target.library_file.clone();
            } else if !matches!(target.kind, Kind::Interface | Kind::Object) {
                let mut implicit = vec!["Toolchain.stamp".into()];
                let (operation, program, arguments, outputs, link_input, inputs) = match target.kind
                {
                    Kind::Static => {
                        let archive = if msvc {
                            format!("{stem}.lib")
                        } else {
                            format!("lib{stem}.a")
                        };
                        let output = intermediate.join(archive);
                        let mut args = if msvc {
                            vec!["/nologo".into(), format!("/OUT:{}", path_text(&output)?)]
                        } else {
                            vec!["rcs".into(), path_text(&output)?.into()]
                        };
                        let mut inputs = product.objects.clone();
                        inputs.extend(included_objects);
                        args.extend(text_paths(&inputs)?);
                        (
                            Operation::Archive,
                            tools.librarian.clone(),
                            args,
                            vec![output.clone()],
                            Some(output),
                            inputs,
                        )
                    }
                    _ => {
                        let bundled = apple_target && target.apple_bundle.is_some();
                        let mut output_dir = if bundled {
                            intermediate.clone()
                        } else {
                            bin.clone()
                        };
                        if let Some(directory) = &target.output_subdirectory {
                            validate_owned(directory)?;
                            if !bundled {
                                output_dir.push(directory);
                            }
                        }
                        let android_activity =
                            tools.android.is_some() && target.android_native_activity;
                        let output_kind = if android_activity {
                            Kind::Module
                        } else {
                            target.kind
                        };
                        let (outputs, mut args, link_input) =
                            link_outputs(tools, configuration, output_kind, &output_dir, stem)?;
                        #[cfg(target_os = "linux")]
                        if let Some(lld) = &lld {
                            args.push("-fuse-ld=lld".into());
                            implicit.push(lld.clone());
                        }
                        if android_activity {
                            args.push("-Wl,-u,ANativeActivity_onCreate".into());
                        }
                        if apple_target && target.kind == Kind::Executable {
                            // Nested helpers share the binary directory or the bundle's Frameworks.
                            let depth = target
                                .output_subdirectory
                                .as_ref()
                                .filter(|_| !bundled)
                                .map_or(0, |directory| directory.components().count());
                            let parents = "../".repeat(depth);
                            if depth != 0 {
                                args.push(format!(
                                    "-Wl,-rpath,@executable_path/{}",
                                    parents.trim_end_matches('/')
                                ));
                            }
                            args.push(format!(
                                "-Wl,-rpath,@executable_path/{parents}../Frameworks"
                            ));
                        }
                        if !msvc {
                            // Resolve explicitly linked archives before dylibs that export the same symbols.
                            let direct_archives = target
                                .dependencies
                                .own()
                                .filter_map(Dependency::target)
                                .filter_map(|name| products[name].link_input.as_ref())
                                .filter(|path| {
                                    path.extension().is_some_and(|extension| extension == "a")
                                })
                                .map(LinkInput::File);
                            let first_library = product.objects.len();
                            link_inputs.splice(first_library..first_library, direct_archives);
                        }
                        args.extend(target.link_options.own().cloned());
                        if let Some(file) = &target.export_file {
                            let path = path_text(file)?;
                            if msvc {
                                args.push(format!("/DEF:{path}"));
                            } else {
                                let option = if apple_target {
                                    "-exported_symbols_list"
                                } else {
                                    "--version-script"
                                };
                                args.extend([
                                    "-Xlinker".into(),
                                    option.into(),
                                    "-Xlinker".into(),
                                    path.into(),
                                ]);
                            }
                            implicit.push(file.clone());
                        }
                        let mut inputs = Vec::new();
                        let mut seen = BTreeSet::new();
                        let mut seen_libraries = BTreeSet::new();
                        let mut seen_frameworks = BTreeSet::new();
                        let grouped = group_libraries && link_inputs.len() > product.objects.len();
                        for (index, input) in link_inputs.into_iter().enumerate() {
                            if grouped && index == product.objects.len() {
                                args.push("-Wl,--start-group".into());
                            }
                            match input {
                                LinkInput::System(library) => {
                                    if seen_libraries.insert(library) {
                                        args.push(if msvc {
                                            format!("{library}.lib")
                                        } else {
                                            format!("-l{library}")
                                        });
                                    }
                                }
                                LinkInput::Framework(framework) => {
                                    if !apple_target {
                                        return Err(format!("{name}: framework {framework:?} requires an Apple linker").into());
                                    }
                                    if seen_frameworks.insert(framework) {
                                        args.extend(["-framework".into(), framework.into()]);
                                    }
                                }
                                LinkInput::File(path) => {
                                    if seen.insert(path) {
                                        args.push(path_text(path)?.into());
                                        inputs.push(path.clone());
                                    }
                                }
                            }
                        }
                        if grouped {
                            args.push("-Wl,--end-group".into());
                        }
                        for dependency in dependencies.iter().filter_map(|(dep, _)| dep.target()) {
                            args.extend(
                                workspace.targets[dependency]
                                    .link_options
                                    .exported()
                                    .cloned(),
                            );
                        }
                        (
                            Operation::Link,
                            tools.linker.clone(),
                            args,
                            outputs,
                            link_input,
                            inputs,
                        )
                    }
                };
                plan.actions.push(Action {
                    owner: name.into(),
                    operation,
                    description: outputs[0]
                        .file_name()
                        .unwrap()
                        .to_string_lossy()
                        .into_owned(),
                    program,
                    arguments,
                    outputs: outputs.clone(),
                    inputs,
                    implicit,
                    order_only,
                });
                product.outputs = outputs;
                product.link_input = link_input;
            }

            let mut selected = product.outputs.clone();
            if let Some(modules) = modules.filter(|modules| !modules.monolithic) {
                let directory = if apple_target && target.apple_bundle.is_some() {
                    intermediate
                } else {
                    bin.join(
                        target
                            .output_subdirectory
                            .as_deref()
                            .unwrap_or(Path::new("")),
                    )
                };
                let output = directory.join(modules.registry_path());
                let contents = modules.registry(|module| {
                    products.get(module)?.outputs.first().map(PathBuf::as_path)
                })?;
                if plan.files.insert(output.clone(), contents).is_some() {
                    return Err(
                        format!("{name}: duplicate Gem registry {}", output.display()).into(),
                    );
                }
                plan.artifacts
                    .entry(name.into())
                    .or_default()
                    .insert(output.clone());
                selected.push(output);
            }
            selected.extend(staged_inputs.into_keys());
            let system_headers = header_directory(
                PathBuf::from(GENERATED_DIRECTORY)
                    .join(&identity[..16])
                    .join("SystemHeaders"),
                target.system_header_directory.as_deref(),
            )?;
            for header in &target.system_headers {
                selected.push(system_headers.join(staged_filename(header)?));
            }
            if let Some(outputs) = generated_outputs.get(name) {
                selected.extend(outputs.iter().cloned());
            }
            if target.kind == Kind::Imported {
                selected.extend(product.link_input.iter().cloned());
                selected.extend(target.static_archives.iter().cloned());
            }
            // Each dependency alias builds its own prerequisites. Its interface
            // prerequisites belong to the consumer, including their runtime files.
            let mut pending: Vec<_> = target
                .dependencies
                .own()
                .filter_map(Dependency::target)
                .chain(target.runtime_targets().map(String::as_str))
                .collect();
            let mut dependencies = BTreeSet::new();
            while let Some(dependency) = pending.pop() {
                if dependencies.insert(dependency) {
                    pending.extend(
                        workspace.targets[dependency]
                            .dependencies
                            .interface
                            .iter()
                            .filter_map(Dependency::target),
                    );
                }
            }
            selected.extend(dependencies.into_iter().map(|dependency| alias(dependency)));
            if target.kind == Kind::Object {
                selected.extend(product.objects.clone());
            }
            let generated_root = PathBuf::from(GENERATED_DIRECTORY).join(&identity[..16]);
            selected.extend(
                target
                    .generated_headers
                    .iter()
                    .map(|header| generated_root.join(&header.name)),
            );
            let mut runtime_files = Vec::new();
            let android_runtime = tools
                .android
                .as_ref()
                .filter(|_| matches!(target.kind, Kind::Shared | Kind::Module | Kind::Executable));
            for source in target
                .runtime_files
                .iter()
                .chain(android_runtime.map(|android| &android.runtime))
            {
                let filename = source.file_name().ok_or("runtime file has no filename")?;
                runtime_files.push((source, bin.join(filename), None, None));
            }
            for entry in &target.runtime_data {
                validate_owned(&entry.destination)?;
                runtime_files.push((
                    &entry.input,
                    bin.join(&entry.destination),
                    entry.elf_runpath.as_deref(),
                    entry.relocate_apple_rpath.as_deref(),
                ));
            }
            for (source, output, elf_runpath, apple_rpath) in runtime_files {
                if let Some(previous) = deployment.get(&output) {
                    if previous != &(source, elf_runpath, apple_rpath) {
                        return Err(
                            format!("conflicting files deployed to {}", output.display()).into(),
                        );
                    }
                } else {
                    let action = if let Some(rpath) = apple_rpath {
                        if !apple_target
                            || elf_runpath.is_some()
                            || !(rpath == "@loader_path"
                                || rpath.starts_with("@loader_path/")
                                || rpath.starts_with("@executable_path/"))
                            || output.parent() != Some(bin.as_path())
                        {
                            return Err(format!(
                                "{name}: relocate_apple_rpath requires an Apple runtime file at the root of the binary directory and an existing loader-relative rpath"
                            ).into());
                        }
                        crate::apple_bundle::relocate_rpath_action(
                            name,
                            executable,
                            source,
                            output.clone(),
                            rpath,
                        )?
                    } else if let Some(runpath) = elf_runpath {
                        if !cfg!(target_os = "linux")
                            || runpath.is_empty()
                            || runpath.starts_with('@')
                        {
                            return Err(format!(
                                "{name}: elf_runpath requires a literal Linux RUNPATH"
                            )
                            .into());
                        }
                        Action {
                            owner: name.into(),
                            operation: Operation::Runpath,
                            description: output.display().to_string(),
                            program: patchelf.clone().unwrap_or_else(|| "patchelf".into()),
                            arguments: vec![
                                "--set-rpath".into(),
                                runpath.into(),
                                "--output".into(),
                                path_text(&output)?.into(),
                                path_text(source)?.into(),
                            ],
                            inputs: vec![source.clone()],
                            outputs: vec![output.clone()],
                            implicit: patchelf.iter().cloned().collect(),
                            order_only: vec![],
                        }
                    } else {
                        copy_action(name, executable, source, output.clone())?
                    };
                    plan.actions.push(action);
                    deployment.insert(output.clone(), (source, elf_runpath, apple_rpath));
                }
                selected.push(output);
            }
            if msvc {
                includes.extend(system_includes);
                includes.extend(tools.includes.iter().cloned());
            } else {
                includes.extend(tools.includes.iter().cloned());
                includes.extend(system_includes);
            }
            plan.includes.insert(name.into(), includes);
            plan.compile_definitions
                .insert(name.into(), usage.definitions);
            plan.targets.insert(name.into(), selected);
            plan.artifacts.entry(name.into()).or_default();
            products.insert(name, product);
        }

        if let Some(apple) = tools.apple_target() {
            for (name, target) in workspace.compatible_targets() {
                if let Some(bundle) = &target.apple_bundle {
                    bundle.lower(
                        &mut plan,
                        workspace,
                        name,
                        &bin.join(
                            target
                                .output_subdirectory
                                .as_deref()
                                .unwrap_or(Path::new("")),
                        ),
                        executable,
                        mac_sign_identity.unwrap_or("-"),
                        apple,
                    )?;
                }
            }
        }
        let mut owners = BTreeMap::new();
        for action in &mut plan.actions {
            if let Some(response) = unicode_response(action, tools.family)? {
                let contents: Vec<u8> = std::iter::once(0xfeff)
                    .chain(arguments(action, tools.family)?.encode_utf16())
                    .flat_map(u16::to_le_bytes)
                    .collect();
                plan.files.insert(response.clone(), contents);
                plan.artifacts
                    .entry(action.owner.clone())
                    .or_default()
                    .insert(response.clone());
                action.implicit.push(response);
            }
            for path in &action.outputs {
                validate_owned(path)?;
                let key = ownership_key(path)?;
                if let Some(previous) = owners.insert(key, &action.owner) {
                    return Err(format!(
                        "output {} produced by {previous} and {}",
                        path.display(),
                        action.owner
                    )
                    .into());
                }
                if !deployment.contains_key(path) {
                    plan.artifacts
                        .entry(action.owner.clone())
                        .or_default()
                        .insert(path.clone());
                }
            }
        }
        plan.artifacts
            .insert(String::new(), deployment.into_keys().collect());
        Ok(plan)
    }

    pub fn linked_output(&self, name: &str) -> Option<&Path> {
        self.actions
            .iter()
            .rev()
            .find(|action| action.owner == name && action.operation.has_linked_output())
            .map(|action| action.outputs[0].as_path())
    }

    fn use_precompiled_header(
        &mut self,
        compilation: &mut Action,
        header: &Path,
        intermediate: &Path,
        compiler: HeaderCompiler,
        configuration: Configuration,
        optimization: Option<Optimization>,
    ) -> Result<Option<PathBuf>> {
        let header_name = path_text(header)?.replace('\\', "/");
        if header_name.contains('"') {
            return Err(
                format!("precompiled header path cannot contain a quote: {header_name}").into(),
            );
        }
        let key = digest(&serde_json::to_vec(&(
            &header_name,
            compilation.operation.label(),
            &compilation.arguments,
            optimization,
        ))?);
        let stem = intermediate.join(format!("pch-{}", &key[..20]));
        let msvc = matches!(compiler, HeaderCompiler::Msvc);
        let wrapper = if msvc {
            stem.with_extension(if compilation.operation == Operation::C {
                "c"
            } else {
                "cpp"
            })
        } else {
            stem.with_extension("h")
        };
        let pch = match compiler {
            HeaderCompiler::Msvc | HeaderCompiler::Clang => stem.with_extension("pch"),
            HeaderCompiler::Gcc => stem.with_extension("h.gch"),
        };
        let pch_name = path_text(&pch)?.to_owned();
        let mut companion = None;
        if let std::collections::btree_map::Entry::Vacant(entry) = self.files.entry(wrapper.clone())
        {
            entry.insert(format!("#include \"{header_name}\"\n").into_bytes());
            self.artifacts
                .entry(compilation.owner.clone())
                .or_default()
                .insert(wrapper.clone());
            let mut outputs = vec![pch.clone()];
            if msvc {
                let object = stem.with_extension("obj");
                outputs.insert(0, object.clone());
                companion = Some(object);
            }
            let mut options = compilation.arguments.clone();
            if !msvc {
                // The PCH must use the same language as the translation unit that includes it.
                let default = match compilation.operation {
                    Operation::C => "c",
                    Operation::Cxx => "c++",
                    Operation::ObjectiveCxx => "objective-c++",
                    _ => unreachable!(),
                };
                let mut language = default;
                let mut flags = compilation.arguments.iter().map(String::as_str);
                while let Some(flag) = flags.next() {
                    if let Some(value) = flag.strip_prefix("-x") {
                        let value = if value.is_empty() {
                            flags.next().ok_or("missing compiler language after -x")?
                        } else {
                            value
                        };
                        language = if value == "none" { default } else { value };
                    }
                }
                options.extend(["-x".into(), format!("{language}-header")]);
            }
            let mut arguments = compile_arguments(
                if msvc { Family::Msvc } else { Family::Unix },
                configuration,
                compilation.operation,
                &wrapper,
                &outputs[0],
                optimization.is_none(),
                options,
            )?;
            if msvc {
                arguments.extend([format!("/Yc{header_name}"), format!("/Fp{pch_name}")]);
            }
            self.actions.push(Action {
                owner: compilation.owner.clone(),
                operation: compilation.operation,
                description: format!("precompile {}", header.display()),
                program: compilation.program.clone(),
                arguments,
                outputs,
                inputs: vec![wrapper.clone(), header.to_path_buf()],
                implicit: compilation.implicit.clone(),
                order_only: Vec::new(),
            });
        }
        match compiler {
            HeaderCompiler::Msvc => compilation.arguments.extend([
                format!("/FI{header_name}"),
                format!("/Yu{header_name}"),
                format!("/Fp{pch_name}"),
            ]),
            HeaderCompiler::Clang => compilation
                .arguments
                .extend(["-include-pch".into(), pch_name]),
            HeaderCompiler::Gcc => compilation.arguments.extend([
                "-include".into(),
                path_text(&wrapper)?.into(),
                "-Werror=invalid-pch".into(),
            ]),
        }
        compilation.implicit.push(pch);
        Ok(companion)
    }

    #[tracing::instrument(name = "ninja.emit", skip_all, fields(actions = self.actions.len()))]
    pub fn emit(&self, family: Family, pools: JobPools) -> Result<String> {
        for depth in [pools.compile, pools.link].into_iter().flatten() {
            i32::try_from(depth.get())
                .map_err(|_| format!("Ninja pool depth {depth} exceeds {}", i32::MAX))?;
        }
        let ninja = Ninja::new();
        ninja.comment("Generated build graph. Regenerate from the build definitions.");
        ninja.variable("ninja_required_version", "1.10");
        let compile_pool = pools
            .compile
            .map(|depth| ninja.pool("Compile", depth.get()));
        let link_pool = pools.link.map(|depth| ninja.pool("Link", depth.get()));
        let assign_pool = |edge: ninja_writer::BuildRef, operation: Operation| {
            let pool = match operation {
                Operation::Link | Operation::Archive => link_pool.as_ref(),
                Operation::WindowsResource => compile_pool.as_ref(),
                operation if operation.is_compilation() => compile_pool.as_ref(),
                _ => None,
            };
            match pool {
                Some(pool) => edge.pool(pool),
                None => edge,
            }
        };
        let compile = ninja
            .rule("compile", "$program @$response")
            .description("$description")
            .rspfile("$response", "$arguments");
        let compile = if family == Family::Msvc {
            compile.deps_msvc()
        } else {
            compile.deps_gcc().depfile("$out.d")
        };
        let run = ninja
            .rule("run", "$program @$response")
            .description("$description")
            .rspfile("$response", "$arguments");
        let fresh_archive = if let Some(helper) = &self.archive_helper {
            ninja.variable(
                "archive_helper",
                escape(&command_argument(path_text(helper)?)).into_owned(),
            );
            Some(
                ninja
                    .rule(
                        "fresh_archive",
                        "$archive_helper internal-archive $program $archive_output \"$response\"",
                    )
                    .description("$description")
                    .rspfile("$response", "$arguments"),
            )
        } else {
            None
        };
        let elf_shared_link = (cfg!(target_os = "linux") && family == Family::Unix).then(|| {
            // Preserve the SONAME and linker-created permissions. Only publish a complete ELF.
            ninja.rule(
                "elf_shared_link",
                concat!(
                    "dir=$$(mktemp -d -- \"$$(dirname -- $out)/.Link_XXXXXX\") && ",
                    "trap 'rm -f -- \"$$dir/product\"; rmdir -- \"$$dir\"' EXIT && ",
                    "$program @$response -o \"$$dir/product\" && mv -fT -- \"$$dir/product\" $out",
                ),
            )
            .description("$description")
            .rspfile("$response", "$arguments")
        });
        let unicode_compile = ninja
            .rule("compile_unicode", "$program @$response")
            .description("$description")
            .deps_msvc();
        let unicode_run = ninja
            .rule("run_unicode", "$program @$response")
            .description("$description");
        let copy = ninja
            .rule("copy", "$program $arguments")
            .description("$description")
            .restat();
        let moc = ninja
            .rule("moc", "$program $arguments")
            .description("$description")
            .depfile("$out.d")
            .deps_gcc()
            .restat();
        let ispc = ninja
            .rule("ispc", "$program $arguments")
            .description("$description")
            .depfile("$depfile")
            .deps_gcc();
        for action in &self.actions {
            let unicode = unicode_response(action, family)?;
            let rule = match action.operation {
                Operation::C | Operation::Cxx if unicode.is_some() => &unicode_compile,
                Operation::Archive | Operation::Link if unicode.is_some() => &unicode_run,
                Operation::C | Operation::Cxx | Operation::ObjectiveCxx | Operation::Assembly => {
                    &compile
                }
                Operation::Moc => &moc,
                Operation::Ispc => &ispc,
                Operation::Copy
                | Operation::PrebuiltArchive
                | Operation::PrebuiltModule
                | Operation::Runpath
                | Operation::WindowsResource
                | Operation::AutoGen
                | Operation::Rcc
                | Operation::Uic
                | Operation::WaylandScanner => &copy,
                Operation::Actool | Operation::Sign | Operation::Bundle => &copy,
                Operation::Archive if fresh_archive.is_some() => fresh_archive.as_ref().unwrap(),
                Operation::Archive if family == Family::Unix => {
                    let rule = ninja
                        .rule(
                            format!(
                                "archive_{}",
                                digest(path_text(&action.outputs[0])?.as_bytes())
                            ),
                            "$command",
                        )
                        .description("$description");
                    let output = path_text(&action.outputs[0])?;
                    let mut command = format!(
                        "rm -f -- {} && {}",
                        quote_unix(output),
                        quote_unix(path_text(&action.program)?)
                    );
                    for arg in &action.arguments {
                        command.push(' ');
                        command.push_str(&quote_unix(arg));
                    }
                    assign_pool(rule.build(tokens(&action.outputs)?), action.operation)
                        .with(tokens(&action.inputs)?)
                        .with_implicit(tokens(&action.implicit)?)
                        .variable("command", escape(&command).into_owned())
                        .variable("description", description(action)?);
                    continue;
                }
                Operation::Link
                    if action.arguments.iter().any(|arg| arg == "-shared")
                        && action.outputs.len() == 1 =>
                {
                    elf_shared_link.as_ref().unwrap_or(&run)
                }
                Operation::Archive | Operation::Link => &run,
            };
            let mut edge = assign_pool(rule.build(tokens(&action.outputs)?), action.operation)
                .with(tokens(&action.inputs)?)
                .with_implicit(tokens(&action.implicit)?)
                .with_order_only(tokens(&action.order_only)?)
                .variable("description", description(action)?)
                .variable(
                    "program",
                    command_argument(path_text(&action.program)?).replace('$', "$$"),
                );
            let arguments = if action.operation == Operation::Archive && fresh_archive.is_some() {
                edge = edge.variable(
                    "archive_output",
                    escape(&command_argument(path_text(&action.outputs[0])?)).into_owned(),
                );
                action
                    .arguments
                    .iter()
                    .skip(2)
                    .map(|argument| quote_windows(argument))
                    .collect::<Vec<_>>()
                    .join(" ")
            } else {
                arguments(action, family)?
            };
            // Argument validation rules out line breaks, leaving only dollars to escape.
            let arguments = if arguments.contains('$') {
                arguments.replace('$', "$$")
            } else {
                arguments
            };
            edge = edge.variable("arguments", arguments);
            if family == Family::Msvc
                && action.operation == Operation::Link
                && action.outputs.len() > 1
            {
                // MSVC can keep the existing import library when the exports are unchanged.
                edge = edge.variable("restat", "1");
            }
            if action.operation == Operation::Ispc {
                edge.variable(
                    "depfile",
                    path_text(&ispc::depfile(&action.outputs[0]))?.to_owned(),
                );
            } else if let Some(response) = unicode {
                edge.variable("response", path_text(&response)?);
            } else if action.operation.uses_response_file() {
                edge.variable(
                    "response",
                    format!("{}.rsp", path_text(&action.outputs[0])?),
                );
            }
        }
        let mut defaults = Vec::new();
        for (name, paths) in &self.targets {
            let target = alias(name);
            ninja
                .phony(tokens(std::slice::from_ref(&target))?)
                .with(tokens(paths)?);
            defaults.push(target);
        }
        if !defaults.is_empty() {
            ninja.defaults(tokens(&defaults)?);
        }
        Ok(ninja.to_string())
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

fn translation_unit(
    owner: &str,
    source: &Path,
    compile_c_as_cpp: bool,
) -> Result<Option<Operation>> {
    let extension = source.extension().and_then(OsStr::to_str).unwrap_or("");
    match extension {
        "c" if compile_c_as_cpp => Ok(Some(Operation::Cxx)),
        "c" => Ok(Some(Operation::C)),
        "cpp" | "cxx" | "cc" | "C" => Ok(Some(Operation::Cxx)),
        "mm" => Ok(Some(Operation::ObjectiveCxx)),
        "S" => Ok(Some(Operation::Assembly)),
        ext if ext.eq_ignore_ascii_case("rc") => Ok(Some(Operation::WindowsResource)),
        ext if ext.eq_ignore_ascii_case("ispc") || ext.eq_ignore_ascii_case("isph") => Ok(None),
        "h" | "hpp" | "hxx" | "hh" | "inl" | "inc" | "ipp" | "natvis" | "natstepfilter"
        | "natjmc" | "jinja" | "json" | "xml" | "xsd" | "ui" | "qrc" | "txt" => Ok(None),
        ext if crate::files::is_asset_extension(ext) => Ok(None),
        _ => Err(format!(
            "{owner}: unsupported source extension {extension:?} in {}",
            source.display()
        )
        .into()),
    }
}

fn unicode_response(action: &Action, family: Family) -> Result<Option<PathBuf>> {
    if family == Family::Msvc
        && action.operation.uses_response_file()
        && action.arguments.iter().any(|arg| !arg.is_ascii())
    {
        return Ok(Some(PathBuf::from(format!(
            "{}.utf16.rsp",
            path_text(&action.outputs[0])?
        ))));
    }
    Ok(None)
}

fn description(action: &Action) -> Result<String> {
    let description = format!(
        "{:<8}  {}  {}",
        action.operation.label(),
        action.owner,
        action.description
    );
    check_text(&description)?;
    Ok(description.replace('$', "$$"))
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
        ],
        outputs: vec![output],
        inputs: vec![input.into()],
        implicit: vec![executable.into()],
        order_only: vec![],
    })
}

fn header_compiler(family: Family, program: &Path) -> Result<HeaderCompiler> {
    if family == Family::Msvc {
        return Ok(HeaderCompiler::Msvc);
    }
    let version = Command::new(program).arg("--version").output()?;
    if !version.status.success() {
        return Err(format!(
            "could not identify the precompiled-header compiler {}",
            program.display()
        )
        .into());
    }
    if String::from_utf8_lossy(&version.stdout)
        .to_ascii_lowercase()
        .contains("clang")
    {
        Ok(HeaderCompiler::Clang)
    } else {
        Ok(HeaderCompiler::Gcc)
    }
}

fn compile_arguments(
    family: Family,
    configuration: Configuration,
    operation: Operation,
    source: &Path,
    output: &Path,
    use_default_optimization: bool,
    options: Vec<String>,
) -> Result<Vec<String>> {
    if family == Family::Msvc && operation == Operation::Assembly {
        return Err(format!(
            "preprocessed assembly requires a GCC-compatible compiler: {}",
            source.display()
        )
        .into());
    }
    if family == Family::Msvc && operation == Operation::ObjectiveCxx {
        return Err(format!(
            "Objective-C++ requires a compatible compiler: {}",
            source.display()
        )
        .into());
    }
    let force_cpp = operation == Operation::Cxx && source.extension().is_some_and(|ext| ext == "c");
    let source = path_text(source)?;
    let output = path_text(output)?;
    let default_optimization = match configuration {
        Configuration::Debug => Optimization::None,
        _ => Optimization::Speed,
    };
    let mut args = if family == Family::Msvc {
        let language = if operation == Operation::C {
            "/TC"
        } else {
            "/TP"
        };
        let mut args = vec![
            "/nologo".into(),
            "/c".into(),
            "/showIncludes".into(),
            "/utf-8".into(),
            language.into(),
            source.into(),
            format!("/Fo{output}"),
            "/Z7".into(),
            match configuration {
                Configuration::Debug => "/MDd".into(),
                Configuration::Profile | Configuration::Release => "/MD".into(),
            },
        ];
        if operation.is_cpp() {
            args.extend([
                "/std:c++20".into(),
                "/Zc:__cplusplus".into(),
                "/EHsc".into(),
            ]);
        }
        if use_default_optimization {
            args.push(optimization_argument(family, default_optimization).into());
        }
        args
    } else {
        let mut args = vec!["-c".into()];
        if force_cpp {
            args.extend(["-x".into(), "c++".into()]);
        }
        args.extend([
            "-o".into(),
            output.into(),
            "-MD".into(),
            "-MF".into(),
            format!("{output}.d"),
            "-fPIC".into(),
            "-g".into(),
        ]);
        if operation != Operation::Assembly {
            args.push("-fvisibility=hidden".into());
        }
        if operation.is_cpp() {
            args.extend(["-std=c++20".into(), "-fvisibility-inlines-hidden".into()]);
        }
        if use_default_optimization {
            args.push(optimization_argument(family, default_optimization).into());
        }
        args
    };
    args.extend(options);
    // Unix drivers apply -x to the input files that follow it.
    if family == Family::Unix {
        args.push(source.into());
    }
    Ok(args)
}

fn optimization_argument(family: Family, optimization: Optimization) -> &'static str {
    match (family, optimization) {
        (Family::Msvc, Optimization::None) => "/Od",
        (Family::Msvc, Optimization::Size) => "/O1",
        (Family::Msvc, Optimization::Speed) => "/O2",
        (Family::Unix, Optimization::None) => "-O0",
        (Family::Unix, Optimization::Size) => "-Os",
        (Family::Unix, Optimization::Speed) => "-O2",
    }
}

#[test]
fn msvc_runtime_and_linker_optimizations_match_the_configuration() -> Result<()> {
    #[cfg(windows)]
    let tools = Toolchain::discover()?;
    for (configuration, expected) in [
        (Configuration::Debug, "/MDd"),
        (Configuration::Profile, "/MD"),
        (Configuration::Release, "/MD"),
    ] {
        let flags = compile_arguments(
            Family::Msvc,
            configuration,
            Operation::Cxx,
            Path::new("probe.cpp"),
            Path::new("probe.obj"),
            true,
            Vec::new(),
        )?;
        let crt: Vec<_> = flags
            .iter()
            .map(String::as_str)
            .filter(|flag| flag.starts_with("/MD"))
            .collect();
        assert_eq!(crt, [expected]);
        #[cfg(windows)]
        {
            let (_, flags, _) = link_outputs(
                &tools,
                configuration,
                Kind::Module,
                Path::new("bin"),
                "probe",
            )?;
            for option in ["/OPT:REF", "/OPT:ICF"] {
                assert_eq!(
                    flags.iter().any(|flag| flag == option),
                    configuration != Configuration::Debug,
                );
            }
        }
    }
    Ok(())
}

fn link_outputs(
    tools: &Toolchain,
    configuration: Configuration,
    kind: Kind,
    bin: &Path,
    stem: &str,
) -> Result<(Vec<PathBuf>, Vec<String>, Option<PathBuf>)> {
    let shared = matches!(kind, Kind::Shared | Kind::Module);
    let msvc = tools.family == Family::Msvc;
    let filename = if shared && msvc {
        format!("{stem}.dll")
    } else if shared {
        let extension = if tools.apple_target().is_some() {
            "dylib"
        } else {
            "so"
        };
        format!("lib{stem}.{extension}")
    } else if msvc {
        format!("{stem}.exe")
    } else {
        stem.into()
    };
    let output = bin.join(&filename);
    let mut outputs = vec![output.clone()];
    let mut link_input = None;
    let mut args = if msvc {
        let mut args = vec![
            "/NOLOGO".into(),
            "/INCREMENTAL:NO".into(),
            format!("/OUT:{}", path_text(&output)?),
        ];
        if !matches!(configuration, Configuration::Release) {
            let pdb = output.with_extension("pdb");
            args.extend(["/DEBUG".into(), format!("/PDB:{}", path_text(&pdb)?)]);
            outputs.push(pdb);
        }
        if shared {
            args.push("/DLL".into());
            if kind == Kind::Shared {
                let import = output.with_extension("lib");
                args.push(format!("/IMPLIB:{}", path_text(&import)?));
                outputs.push(import.with_extension("exp"));
                outputs.push(import.clone());
                link_input = Some(import);
            } else {
                let import = output.with_extension("lib");
                args.push(format!("/IMPLIB:{}", path_text(&import)?));
                // O3DE modules export their registration entrypoint.
                outputs.extend([import.with_extension("exp"), import]);
            }
        }
        for path in &tools.libraries {
            args.push(format!("/LIBPATH:{}", path_text(path)?));
        }
        args
    } else {
        let mut args = vec!["-o".into(), path_text(&output)?.into()];
        if let Some(apple) = tools.apple_target() {
            args.extend(apple.arguments()?);
        }
        let macos = tools.apple_target().is_some();
        if let Some(android) = &tools.android {
            args.extend([
                android.target_argument(),
                "-Wl,--no-undefined".into(),
                "-Wl,--build-id".into(),
                "-Wl,-z,max-page-size=16384".into(),
            ]);
        } else {
            args.push(
                if macos {
                    "-Wl,-rpath,@loader_path"
                } else {
                    "-Wl,-rpath,$ORIGIN"
                }
                .into(),
            );
        }
        if shared {
            if macos && kind == Kind::Module {
                args.push("-bundle".into());
            } else if macos {
                args.extend([
                    "-dynamiclib".into(),
                    format!("-Wl,-install_name,@rpath/{filename}"),
                ]);
            } else {
                args.extend(["-shared".into(), format!("-Wl,-soname,{filename}")]);
            }
            if kind == Kind::Shared {
                link_input = Some(output);
            }
        }
        args
    };
    if msvc && configuration != Configuration::Debug {
        args.extend(["/OPT:REF".into(), "/OPT:ICF".into()]);
    }
    Ok((outputs, args, link_input))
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

fn arguments(action: &Action, family: Family) -> Result<String> {
    let response = action.operation.uses_response_file();
    let windows = if response {
        family == Family::Msvc
    } else {
        cfg!(windows)
    };
    let mut result = String::new();
    for (index, argument) in action.arguments.iter().enumerate() {
        check_text(argument)?;
        if index != 0 {
            result.push(' ');
        }
        if windows {
            write_windows_argument(&mut result, argument);
        } else if response {
            result.push_str(&quote_unix_response(argument));
        } else {
            result.push_str(&quote_unix(argument));
        }
    }
    Ok(result)
}

pub(crate) fn command_argument(value: &str) -> String {
    if cfg!(windows) {
        quote_windows(value)
    } else {
        quote_unix(value)
    }
}

fn quote_unix(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn quote_unix_response(value: &str) -> String {
    format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
}

fn quote_windows(value: &str) -> String {
    let mut output = String::with_capacity(value.len() + 2);
    write_windows_argument(&mut output, value);
    output
}

fn write_windows_argument(output: &mut String, mut value: &str) {
    output.push('"');
    // Only backslashes immediately before an embedded or closing quote need doubling.
    while let Some((before, after)) = value.split_once('"') {
        output.push_str(before);
        let backslashes = before.len() - before.trim_end_matches('\\').len();
        output.extend(std::iter::repeat_n('\\', backslashes + 1));
        output.push('"');
        value = after;
    }
    output.push_str(value);
    if value.ends_with('\\') {
        output.extend(std::iter::repeat_n(
            '\\',
            value.len() - value.trim_end_matches('\\').len(),
        ));
    }
    output.push('"');
}

#[test]
fn ninja_paths_and_windows_arguments_preserve_special_characters() -> Result<()> {
    for value in ["", "a", "C:/café.cpp", "a:b:c", "two words", "a$ b:c"] {
        assert_eq!(tokens(&[value.into()])?, [escape_build(value).as_ref()]);
    }
    for invalid in ["line\nbreak", "a|b"] {
        assert!(tokens(&[invalid.into()]).is_err());
    }
    for (value, expected) in [
        ("", "\"\""),
        (r"C:\two words\café\", r#""C:\two words\café\\""#),
        (r#"x\"y"#, r#""x\\\"y""#),
        (r#""""#, r#""\"\"""#),
        (r#"/DTITLE="day""#, r#""/DTITLE=\"day\"""#),
    ] {
        assert_eq!(quote_windows(value), expected);
    }
    Ok(())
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

fn tokens(paths: &[PathBuf]) -> Result<Vec<String>> {
    paths
        .iter()
        .map(|path| {
            let text = path_text(path)?;
            if text.contains('|') {
                return Err(format!("Ninja path contains a pipe: {text}").into());
            }
            // Most build paths only need a Windows drive colon escaped.
            if text.contains('$') || text.contains(' ') {
                Ok(escape_build(text).into_owned())
            } else {
                Ok(text.replace(':', "$:"))
            }
        })
        .collect()
}

fn text_paths(paths: &[PathBuf]) -> Result<Vec<String>> {
    paths
        .iter()
        .map(|path| Ok(path_text(path)?.into()))
        .collect()
}

fn validate_leaf(value: &str) -> Result<()> {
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
    if file.metadata()?.len() != contents.len() as u64 {
        return Ok(false);
    }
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
    Ok(())
}

pub struct BuildDirectory {
    path: PathBuf,
    _lock: File,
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
            arguments: command.iter().map(|arg| (*arg).to_owned()).collect(),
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
    let published = directory.write_ide(files.clone())?;
    for (relative, content) in &files {
        assert_eq!(
            fs::read_to_string(root.path().join("IDE").join(relative))?,
            *content
        );
    }
    fs::create_dir(root.path().join("IDE/Blocked.vcxproj"))?;
    files.insert("Blocked.vcxproj".into(), "project".into());
    files.insert(solution, "second".into());
    assert!(directory.write_ide(files).is_err());
    assert_eq!(fs::read_to_string(published)?, "first");
    Ok(())
}

impl BuildDirectory {
    pub fn path(&self) -> &Path {
        &self.path
    }

    #[tracing::instrument(name = "ide.write", skip_all, fields(count = files.len()))]
    pub fn write_ide(&self, mut files: BTreeMap<PathBuf, String>) -> Result<PathBuf> {
        let directory = self.checked(Path::new("IDE"))?;
        fs::create_dir_all(&directory)?;
        let solution = files.remove(Path::new("Workspace.slnx"));
        self.write_files(Path::new("IDE"), &files, &mut HashSet::new())?;
        let path = self.checked(Path::new("IDE/Workspace.slnx"))?;
        if let Some(contents) = solution {
            write_changed(&path, contents.as_bytes())?;
        }
        Ok(path)
    }

    fn write_files(
        &self,
        prefix: &Path,
        files: &BTreeMap<PathBuf, impl AsRef<[u8]>>,
        directories: &mut HashSet<PathBuf>,
    ) -> Result<()> {
        let mut writes = Vec::with_capacity(files.len());
        for (relative, contents) in files {
            let path = self.checked_with_directories(&prefix.join(relative), Some(directories))?;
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
        Ok(Self { path, _lock: lock })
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

    pub(crate) fn checked(&self, relative: &Path) -> Result<PathBuf> {
        self.checked_with_directories(relative, None)
    }

    fn checked_with_directories(
        &self,
        relative: &Path,
        mut directories: Option<&mut HashSet<PathBuf>>,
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
    ) -> Result<BTreeMap<String, BTreeSet<PathBuf>>> {
        let manifest = self.checked(Path::new(OUTPUT_MANIFEST))?;
        match fs::read(&manifest) {
            Ok(bytes) => {
                let ownership: BTreeMap<String, BTreeSet<PathBuf>> =
                    serde_json::from_slice(&bytes)?;
                for artifact in ownership.values().flatten() {
                    validate_artifact(artifact)?;
                    if !verified.contains(artifact.as_path()) {
                        self.checked_with_directories(artifact, directories.as_deref_mut())?;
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
        let outputs = tracing::info_span!("ninja.validate_outputs").entered();
        let mut checked_directories = HashSet::new();
        let mut checked_outputs = HashSet::new();
        for output in plan.actions.iter().flat_map(|edge| &edge.outputs) {
            validate_artifact(output)?;
            self.checked_with_directories(output, Some(&mut checked_directories))?;
            checked_outputs.insert(output.as_path());
        }
        drop(outputs);
        let files = tracing::info_span!("ninja.write_generated_files").entered();
        self.write_files(Path::new(""), &plan.files, &mut checked_directories)?;
        drop(files);
        let current: BTreeSet<_> = plan.artifacts.values().flatten().collect();
        for output in self
            .ownership(Some(&mut checked_directories), &checked_outputs)?
            .values()
            .flatten()
        {
            if !current.contains(output) {
                self.remove(output)?;
            }
        }
        let recorded = self.checked(Path::new(OUTPUT_MANIFEST))?;
        write_changed(&recorded, &serde_json::to_vec(&plan.artifacts)?)?;
        write_changed(
            &self.checked(Path::new("build.ninja"))?,
            manifest.as_bytes(),
        )?;
        drop(manifest);
        write_changed(
            &self.checked(Path::new("compile_commands.json"))?,
            &self.compilation_database(plan)?,
        )?;
        Ok(())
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
