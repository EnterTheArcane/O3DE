// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::fs;
use std::path::{Path, PathBuf};

use crate::Result;
use crate::frontend::PlatformInfo;
use crate::install::{copy_into, imported_shared_filename, runtime_files};
use crate::model::{Dependency, Kind, Target, Workspace, definition_arguments};
use crate::ninja::{BuildDirectory, BuildPlan, Configuration, Operation, reparse_point};
use crate::toolchain::ANDROID_CXX_RUNTIME;

pub(crate) const TARGETS_FILE: &str = "SdkTargets.pkl";

#[tracing::instrument(name = "sdk.stage", skip_all)]
pub(crate) fn stage(
    workspace: &Workspace,
    plan: &BuildPlan,
    build: &BuildDirectory,
    config: Configuration,
    platform: &PlatformInfo<'_>,
    monolithic: bool,
    target: &str,
    stage: &Path,
) -> Result<()> {
    let mut names = BTreeSet::new();
    let mut pending = vec![target];
    while let Some(name) = pending.pop() {
        if names.insert(name) {
            let decl = &workspace.targets[name];
            if !decl.kind.supports_sdk_export() {
                return Err(format!("{name}: SDK dependencies require libraries").into());
            }
            pending.extend(decl.dependencies.exported().filter_map(Dependency::target));
            if decl.is_static_library() {
                pending.extend(
                    decl.dependencies
                        .private
                        .iter()
                        .filter_map(Dependency::target),
                );
            }
        }
    }

    let mut catalog = format!(
        "local sdk_compatibility: Compatibility = new {{\n    platforms {{\n        {}\n    }}\n\n    architectures {{\n        \"{}\"\n    }}\n\n    configurations {{\n        \"{}\"\n    }}\n\n    monolithic = {monolithic}\n",
        string(platform.platform)?,
        platform.architecture.name(),
        config.name()
    );
    if let Some(api) = platform.android_api {
        writeln!(
            catalog,
            "\n    requires {{\n        (build.target.android_api ?? 0) >= {api}\n    }}"
        )?;
    }
    catalog.push_str("}\n");
    let bin = Path::new("bin").join(config.name());
    let android_runtime = (platform.platform == "Android").then(|| bin.join(ANDROID_CXX_RUNTIME));
    let mut include_bases = BTreeMap::new();
    crate::spdx::write_sdk(workspace, &names, stage)?;
    for (index, name) in names.into_iter().enumerate() {
        let decl = &workspace.targets[name];
        let interface = decl.kind == Kind::Interface && decl.qt_tools_directory.is_none();
        let class = if interface {
            "Library"
        } else {
            "ImportedLibrary"
        };
        writeln!(catalog, "\nsdk{index} = new {class} {{")?;
        let (namespace, short) = name.rsplit_once('/').unwrap_or(("", name));
        writeln!(catalog, "    name = {}", string(short)?)?;
        if !namespace.is_empty() {
            writeln!(catalog, "    namespace = {}", string(namespace)?)?;
        }
        if interface {
            writeln!(catalog, "    linkage = Linkage.INTERFACE")?;
        }
        writeln!(catalog, "\n    compatibility = sdk_compatibility\n")?;
        let library_dir = PathBuf::from(format!("sdk/lib/{index}"));
        if decl.kind == Kind::Imported {
            if let Some(library) = &decl.library_file {
                let staged = if let Some(filename) = imported_shared_filename(library) {
                    bin.join(filename)
                } else {
                    stage_library(library, stage, &library_dir)?
                };
                writeln!(catalog, "    library_file = {}", path_string(&staged)?)?;
            } else {
                writeln!(catalog, "    static_archives {{")?;
                for (archive_index, library) in decl.static_archives.iter().enumerate() {
                    let directory = library_dir.join(archive_index.to_string());
                    let staged = stage_library(library, stage, &directory)?;
                    writeln!(catalog, "        {}", path_string(&staged)?)?;
                }
                writeln!(catalog, "    }}")?;
            }
        } else if decl.kind != Kind::Interface {
            let artifact = plan
                .actions
                .iter()
                .find(|action| {
                    action.owner == name
                        && matches!(
                            action.operation,
                            Operation::Link | Operation::Archive | Operation::PrebuiltArchive
                        )
                })
                .ok_or_else(|| format!("no SDK link artifact for {name}"))?;
            let needs_import_library = decl.kind == Kind::Shared && platform.platform == "Windows";
            let library = if needs_import_library {
                artifact
                    .outputs
                    .iter()
                    .find(|path| path.extension().is_some_and(|ext| ext == "lib"))
                    .ok_or_else(|| format!("no SDK import library for {name}"))?
            } else {
                &artifact.outputs[0]
            };
            let staged = if decl.kind == Kind::Shared && !needs_import_library {
                library.clone()
            } else {
                stage_library(&build.checked(library)?, stage, &library_dir)?
            };
            let staged = path_string(&staged)?;
            if decl.kind == Kind::Static {
                writeln!(catalog, "    static_archives {{\n        {staged}\n    }}")?;
            } else {
                writeln!(catalog, "    library_file = {staged}")?;
            }
        }
        if let Some(tools) = &decl.qt_tools_directory {
            let staged = stage_qt_tools(tools, stage, index)?;
            writeln!(
                catalog,
                "    qt_tools_directory = {}",
                path_string(&staged)?
            )?;
        }
        let installed_sdk = workspace
            .origins
            .get(name)
            .filter(|definition| definition.ends_with(TARGETS_FILE))
            .and_then(|definition| definition.parent())
            .map(|root| crate::ninja::native_path(root.join("sdk")));
        let (mut includes, mut system) = stage_headers(
            decl,
            stage,
            index,
            &mut include_bases,
            installed_sdk.as_deref(),
        )?;

        // A consumer sees generated include roots only for producers in its exported dependency graph.
        let explicit_headers: BTreeSet<_> = decl
            .generated_headers
            .iter()
            .map(|header| &header.input)
            .chain(decl.system_headers.iter())
            .collect();
        let copied_headers: BTreeSet<_> = plan
            .actions
            .iter()
            .filter(|action| {
                action.owner == name
                    && action.operation == Operation::Copy
                    && action
                        .inputs
                        .first()
                        .is_some_and(|input| explicit_headers.contains(input))
            })
            .flat_map(|action| &action.outputs)
            .collect();
        let generated_headers: Vec<_> = plan.artifacts[name]
            .iter()
            .filter(|path| {
                path.starts_with(crate::ninja::GENERATED_DIRECTORY)
                    && (header(path) || copied_headers.contains(path))
            })
            .collect();
        for path in &generated_headers {
            copy_into(&build.checked(path)?, stage, &Path::new("sdk").join(path))?;
        }
        for path in &plan.includes[name] {
            if path.starts_with(crate::ninja::GENERATED_DIRECTORY)
                && generated_headers.iter().any(|file| file.starts_with(path))
            {
                let entry = Path::new("sdk").join(path);
                if path.ends_with("SystemHeaders") {
                    system.push(entry);
                } else {
                    includes.push(entry);
                }
            }
        }
        list(
            &mut catalog,
            "includes",
            includes.iter().map(|p| path_string(p)),
        )?;
        list(
            &mut catalog,
            "system_include_directories",
            system.iter().map(|p| path_string(p)),
        )?;
        let mut dependencies = String::new();
        list_scope(
            &mut dependencies,
            "interface",
            decl.dependencies.exported().map(dependency_literal),
        )?;
        if decl.is_static_library() {
            list_scope(
                &mut dependencies,
                "private",
                decl.dependencies.private.iter().map(dependency_literal),
            )?;
        }
        if !dependencies.is_empty() {
            writeln!(catalog, "    dependencies {{\n{dependencies}    }}")?;
        }
        list(
            &mut catalog,
            "compile_options",
            decl.compile_options.exported().map(|v| string(v)),
        )?;
        list(
            &mut catalog,
            "link_options",
            decl.link_options.exported().map(|v| string(v)),
        )?;
        if decl.compile_definitions.exported().next().is_some() {
            writeln!(catalog, "    compile_definitions {{\n        interface {{")?;
            for definition in definition_arguments(decl.compile_definitions.exported())? {
                if let Some((key, value)) = definition.split_once('=') {
                    writeln!(
                        catalog,
                        "            [{}] = raw_tokens({})",
                        string(key)?,
                        string(value)?
                    )?;
                } else {
                    writeln!(catalog, "            {}", string(&definition)?)?;
                }
            }
            writeln!(catalog, "        }}\n    }}")?;
        }
        let closure = workspace.deployment_closure(name, true);
        let mut runtime = runtime_files(workspace, plan, name, &closure, &bin)?;
        if let Some(path) = &android_runtime {
            // The consumer's NDK stages its own C++ runtime.
            runtime.remove(path);
        }
        if !runtime.is_empty() {
            writeln!(catalog, "    runtime_data {{")?;
            for path in runtime.into_keys() {
                writeln!(
                    catalog,
                    "        new {{\n            input = {}\n            destination = {}\n        }}",
                    path_string(&path)?,
                    path_string(path.strip_prefix(&bin)?)?
                )?;
            }
            writeln!(catalog, "    }}")?;
        }
        writeln!(catalog, "}}")?;
    }
    fs::write(stage.join(TARGETS_FILE), catalog)?;
    fs::write(stage.join(crate::discovery::WORKSPACE_CONFIG), "")?;
    Ok(())
}

fn stage_library(library: &Path, stage: &Path, directory: &Path) -> Result<PathBuf> {
    let relative = directory.join(library.file_name().ok_or("missing SDK library filename")?);
    copy_into(library, stage, &relative)?;
    Ok(relative)
}

fn stage_qt_tools(directory: &Path, stage: &Path, index: usize) -> Result<PathBuf> {
    let (tool_directory, runtime) = match std::env::consts::OS {
        "windows" => ("bin", "bin/Qt6Core.dll"),
        "linux" => ("libexec", "lib/libQt6Core.so.6"),
        "macos" => ("libexec", "lib/QtCore.framework/Versions/A/QtCore"),
        other => return Err(format!("Qt SDK host tools are unavailable on {other}").into()),
    };
    let toolkit = fs::canonicalize(directory.parent().ok_or("missing Qt toolkit directory")?)?;
    let prefix = PathBuf::from(format!("sdk/qt/{index}"));
    let mut files = Vec::new();
    for name in ["moc", "uic", "rcc"] {
        let filename = format!("{name}{}", std::env::consts::EXE_SUFFIX);
        files.push((
            directory.join(&filename),
            Path::new(tool_directory).join(filename),
        ));
    }
    let runtime_input = if cfg!(windows) {
        directory.join("Qt6Core.dll")
    } else {
        toolkit.join(runtime)
    };
    files.push((runtime_input, PathBuf::from(runtime)));
    for (input, relative) in files {
        let source = fs::canonicalize(&input)
            .map_err(|error| format!("inspect Qt SDK input {}: {error}", input.display()))?;
        if !source.starts_with(&toolkit) {
            return Err(format!("Qt SDK input escapes its toolkit: {}", input.display()).into());
        }
        copy_into(&source, stage, &prefix.join(relative))?;
    }
    Ok(prefix.join(tool_directory))
}

fn stage_headers(
    decl: &Target,
    stage: &Path,
    index: usize,
    include_bases: &mut BTreeMap<PathBuf, PathBuf>,
    installed_sdk: Option<&Path>,
) -> Result<(Vec<PathBuf>, Vec<PathBuf>)> {
    let roots: BTreeSet<_> = decl
        .includes
        .exported()
        .chain(decl.system_include_directories.exported())
        .map(PathBuf::as_path)
        .collect();
    let Some(first) = roots.first() else {
        return Ok((Vec::new(), Vec::new()));
    };
    // Platform headers refer to sibling directories, so preserve the relative layout of all include roots.
    let base = first
        .ancestors()
        .find(|base| roots.iter().all(|root| root.starts_with(base)))
        .ok_or("SDK include roots do not share a filesystem")?;
    let existing = include_bases.get(base);
    let prefix = existing
        .cloned()
        .unwrap_or_else(|| PathBuf::from(format!("sdk/include/{index}")));
    let installed =
        |root: &PathBuf| -> Result<PathBuf> { Ok(prefix.join(root.strip_prefix(base)?)) };
    for root in &roots {
        if existing.is_none() && stage.starts_with(fs::canonicalize(root)?) {
            return Err(format!(
                "SDK destination is inside public include directory {}",
                root.display()
            )
            .into());
        }
        let relative = prefix.join(root.strip_prefix(base)?);
        fs::create_dir_all(stage.join(&relative))?;
        if existing.is_some()
            || root
                .ancestors()
                .skip(1)
                .any(|parent| roots.contains(parent))
        {
            continue;
        }
        // The first export already selected the files in these installed include trees.
        let exported = installed_sdk.is_some_and(|sdk| {
            root.strip_prefix(sdk).is_ok_and(|relative| {
                relative.starts_with("include")
                    || relative.starts_with(crate::ninja::GENERATED_DIRECTORY)
            })
        });
        for file in files(root)? {
            let source = root.join(&file);
            if exported || header(&source) {
                copy_into(&source, stage, &relative.join(file))?;
            }
        }
    }
    if existing.is_none() && roots.contains(base) {
        include_bases.insert(base.to_owned(), prefix.clone());
    }
    Ok((
        decl.includes
            .exported()
            .map(installed)
            .collect::<Result<_>>()?,
        decl.system_include_directories
            .exported()
            .map(installed)
            .collect::<Result<_>>()?,
    ))
}

fn header(path: &Path) -> bool {
    if matches!(
        path.extension().and_then(|ext| ext.to_str()),
        Some("h" | "hh" | "hpp" | "hxx" | "inc" | "inl" | "jinja")
    ) {
        return true;
    }
    path.extension().is_none()
        && path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with('Q'))
        && path
            .parent()
            .and_then(Path::file_name)
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("Qt"))
}

fn files(root: &Path) -> Result<Vec<PathBuf>> {
    let mut result = Vec::new();
    let mut pending = vec![PathBuf::new()];
    while let Some(relative) = pending.pop() {
        let path = root.join(&relative);
        let metadata = fs::symlink_metadata(&path)?;
        if reparse_point(&metadata) {
            return Err(format!(
                "SDK traversal encountered a symbolic link: {}",
                path.display()
            )
            .into());
        }
        if metadata.is_dir() {
            for entry in fs::read_dir(path)? {
                pending.push(relative.join(entry?.file_name()));
            }
        } else if metadata.is_file() {
            result.push(relative);
        }
    }
    result.sort();
    Ok(result)
}

fn list(
    catalog: &mut String,
    field: &str,
    values: impl Iterator<Item = Result<String>>,
) -> Result<()> {
    let mut body = String::new();
    list_scope(&mut body, "interface", values)?;
    if !body.is_empty() {
        writeln!(catalog, "    {field} {{\n{body}    }}")?;
    }
    Ok(())
}

fn list_scope(
    catalog: &mut String,
    scope: &str,
    values: impl Iterator<Item = Result<String>>,
) -> Result<()> {
    let values: Vec<_> = values.collect::<Result<_>>()?;
    if !values.is_empty() {
        writeln!(catalog, "        {scope} {{")?;
        for value in values {
            writeln!(catalog, "            {value}")?;
        }
        writeln!(catalog, "        }}")?;
    }
    Ok(())
}

fn path_string(path: &Path) -> Result<String> {
    string(
        &path
            .to_str()
            .ok_or("SDK catalog requires UTF-8 paths")?
            .replace(std::path::MAIN_SEPARATOR, "/"),
    )
}

fn dependency_literal(dependency: &Dependency) -> Result<String> {
    match dependency {
        Dependency::Target(name) => string(name),
        Dependency::System(name) => Ok(format!("system({})", string(name)?)),
        Dependency::Framework(name) => Ok(format!("framework({})", string(name)?)),
    }
}

fn string(value: &str) -> Result<String> {
    if value.chars().any(char::is_control) {
        return Err("SDK catalog values must not contain control characters".into());
    }
    Ok(serde_json::to_string(value)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frontend::{BuildContext, evaluate};
    use crate::install::Destination;
    use crate::ninja::Action;
    use crate::toolchain::Architecture;

    #[test]
    fn cross_compiled_sdk_uses_the_target_platform_and_android_api_floor() -> Result<()> {
        let fixture = tempfile::tempdir()?;
        let build = BuildDirectory::open(&fixture.path().join("build"))?;
        let output = fixture.path().join("sdk");
        let library = PathBuf::from("bin/Profile/libProbe.so");
        let binary = build.checked(&library)?;
        fs::create_dir_all(binary.parent().unwrap())?;
        fs::write(binary, b"shared library")?;
        let runtime = library.with_file_name(ANDROID_CXX_RUNTIME);
        fs::write(build.checked(&runtime)?, b"NDK C++ runtime")?;

        let mut workspace = Workspace::default();
        workspace.targets.insert(
            "Probe".into(),
            Target {
                kind: Kind::Shared,
                ..Target::default()
            },
        );
        let mut plan = BuildPlan::default();
        plan.targets
            .insert("Probe".into(), vec![library.clone(), runtime.clone()]);
        plan.includes.insert("Probe".into(), Vec::new());
        plan.artifacts.insert("Probe".into(), BTreeSet::new());
        plan.artifacts
            .insert(String::new(), BTreeSet::from([runtime.clone()]));
        plan.actions.push(Action {
            owner: "Probe".into(),
            operation: Operation::Link,
            description: String::new(),
            program: PathBuf::new(),
            arguments: Default::default(),
            outputs: vec![library.clone()],
            inputs: Vec::new(),
            implicit: Vec::new(),
            order_only: Vec::new(),
        });
        let mut android = PlatformInfo::new("Android", Architecture::A64);
        android.android_api = Some(26);
        crate::install::runtime(
            &workspace,
            &plan,
            &build,
            Configuration::Profile,
            "Probe",
            Destination::Directory(&output),
            &android,
            Some(false),
        )?;

        assert_eq!(fs::read(output.join(&library))?, b"shared library");
        assert_eq!(fs::read(output.join(&runtime))?, b"NDK C++ runtime");
        let catalog = output.join(TARGETS_FILE);
        let source = fs::read_to_string(&catalog)?;
        let mut context = BuildContext {
            host: PlatformInfo::new("Windows", Architecture::X64),
            target: android,
            toolchain: Default::default(),
            configuration: "Profile",
            monolithic: false,
            features: BTreeSet::new(),
            engine_build_version: 0,
        };
        for (api, compatible) in [(24, false), (26, true), (28, true)] {
            context.target.android_api = Some(api);
            let declarations = evaluate(&catalog, &source, &context)?;
            let probe = &declarations.targets["Probe"];
            assert_eq!(probe.compatibility.platforms, ["Android"]);
            assert_eq!(probe.compatibility.architectures, [Architecture::A64]);
            assert_eq!(probe.compatibility.requires, [compatible]);
            assert!(
                probe
                    .target
                    .runtime_data
                    .iter()
                    .all(|entry| entry.input != runtime)
            );
            assert_eq!(
                probe.target.library_file.as_deref(),
                Some(library.as_path())
            );
        }
        Ok(())
    }

    #[test]
    fn exports_extensionless_qt_headers_with_one_shared_include_tree() -> Result<()> {
        let workspace = tempfile::tempdir()?;
        let stage = tempfile::tempdir()?;
        let includes = workspace.path().join("include");
        let core = includes.join("QtCore");
        let widgets = includes.join("QtWidgets");
        fs::create_dir_all(&core)?;
        fs::create_dir_all(&widgets)?;
        fs::write(core.join("QString"), b"#include \"qstring.h\"")?;
        fs::write(core.join("FORGE"), b"build definition")?;

        let mut bases = BTreeMap::new();
        let mut target = Target::default();
        target.system_include_directories.interface = vec![includes.clone(), core];
        let (_, first) = stage_headers(&target, stage.path(), 0, &mut bases, None)?;
        target.system_include_directories.interface = vec![widgets, includes];
        let (_, second) = stage_headers(&target, stage.path(), 1, &mut bases, None)?;

        assert_eq!(first[0], second[1]);
        assert!(stage.path().join(&first[1]).join("QString").is_file());
        assert!(!stage.path().join(&first[1]).join("FORGE").exists());
        assert!(stage.path().join(&second[0]).is_dir());
        Ok(())
    }
}
