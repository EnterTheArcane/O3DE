// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::BTreeSet;
use std::fmt::Write;
use std::fs;
use std::path::{Path, PathBuf};

use crate::Result;
use crate::install::copy_into;
use crate::model::{Kind, Target, Workspace, definition_arguments};
use crate::ninja::{BuildDirectory, BuildPlan, Configuration, Operation, reparse_point};
use crate::toolchain::Architecture;

pub(crate) fn stage(
    workspace: &Workspace,
    plan: &BuildPlan,
    build: &BuildDirectory,
    config: Configuration,
    architecture: Architecture,
    target: &str,
    stage: &Path,
) -> Result<()> {
    if workspace.targets[target].kind != Kind::Shared {
        return Err(format!("{target}: a developer SDK requires a shared library").into());
    }
    let mut names = BTreeSet::new();
    let mut pending = vec![target];
    while let Some(name) = pending.pop() {
        if names.insert(name) {
            let decl = &workspace.targets[name];
            if name != target
                && (!matches!(decl.kind, Kind::Interface | Kind::Static)
                    || decl.runtime_targets().next().is_some()
                    || !decl.runtime_files.is_empty()
                    || !decl.runtime_data.is_empty())
            {
                return Err(format!("{name}: SDK public dependencies currently require interface or static libraries without runtime dependencies").into());
            }
            if decl.kind == Kind::Static && !decl.dependencies.private.is_empty() {
                return Err(format!(
                    "{name}: SDK export of private static link dependencies is unsupported"
                )
                .into());
            }
            if decl.qt_tools_directory.is_some() {
                return Err(format!("{name}: SDK export of Qt host tools is unsupported").into());
            }
            pending.extend(decl.dependencies.exported().map(String::as_str));
        }
    }

    let platform = match std::env::consts::OS {
        "windows" => "Windows",
        "linux" => "Linux",
        "macos" => "Mac",
        other => return Err(format!("unsupported SDK platform {other}").into()),
    };
    let mut catalog = format!(
        "local compatible = !build.monolithic && build.target_platform == \"{platform}\" && build.architecture == \"{}\" && build.configuration == \"{}\"\n",
        architecture.name(),
        config.name()
    );
    for (index, name) in names.into_iter().enumerate() {
        let decl = &workspace.targets[name];
        let class = if decl.kind == Kind::Interface {
            "Library"
        } else {
            "ImportedLibrary"
        };
        writeln!(catalog, "\nsdk{index} = new {class} {{")?;
        let (namespace, short) = name.rsplit_once('/').unwrap_or(("", name));
        writeln!(
            catalog,
            "    name = {}\n    available = compatible",
            string(short)?
        )?;
        if !namespace.is_empty() {
            writeln!(catalog, "    namespace = {}", string(namespace)?)?;
        }
        let provenance = PathBuf::from(format!("sdk/attribution/{index}.json"));
        if crate::spdx::export_manifest(workspace, name, &stage.join(&provenance))? {
            writeln!(
                catalog,
                "    attribution_manifest = {}",
                path_string(&provenance)?
            )?;
        }
        if decl.kind == Kind::Interface {
            writeln!(catalog, "    linkage = \"interface\"")?;
        } else {
            let artifact = plan
                .actions
                .iter()
                .find(|action| {
                    action.owner == name
                        && matches!(action.operation, Operation::Link | Operation::Archive)
                })
                .ok_or_else(|| format!("no SDK link artifact for {name}"))?;
            let library = if decl.kind == Kind::Shared && cfg!(windows) {
                artifact
                    .outputs
                    .iter()
                    .find(|path| path.extension().is_some_and(|ext| ext == "lib"))
                    .ok_or_else(|| format!("no SDK import library for {name}"))?
            } else {
                &artifact.outputs[0]
            };
            let staged = if decl.kind == Kind::Shared && !cfg!(windows) {
                library.clone()
            } else {
                let relative = PathBuf::from(format!("sdk/lib/{index}"))
                    .join(library.file_name().ok_or("missing SDK library filename")?);
                copy_into(&build.checked(library)?, stage, &relative)?;
                relative
            };
            writeln!(catalog, "    library_file = {}", path_string(&staged)?)?;
        }
        let (mut includes, mut system) = stage_headers(decl, stage, index)?;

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
                path.starts_with("generated") && (header(path) || copied_headers.contains(path))
            })
            .collect();
        for path in &generated_headers {
            copy_into(&build.checked(path)?, stage, &Path::new("sdk").join(path))?;
        }
        for path in &plan.include_directories[name] {
            if path.starts_with("generated")
                && generated_headers.iter().any(|file| file.starts_with(path))
            {
                let entry = Path::new("sdk").join(path);
                if path.ends_with("system") {
                    system.push(entry);
                } else {
                    includes.push(entry);
                }
            }
        }
        list(
            &mut catalog,
            "include_directories",
            includes.iter().map(|p| path_string(p)),
        )?;
        list(
            &mut catalog,
            "system_include_directories",
            system.iter().map(|p| path_string(p)),
        )?;
        list(
            &mut catalog,
            "dependencies",
            decl.dependencies.exported().map(|v| string(v)),
        )?;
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
        let libraries: Vec<_> = if decl.kind == Kind::Static {
            decl.system_libraries.all().collect()
        } else {
            decl.system_libraries.exported().collect()
        };
        list(
            &mut catalog,
            "system_libraries",
            libraries.into_iter().map(|v| string(v)),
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
        if name == target {
            let bin = Path::new("bin").join(config.name());
            writeln!(catalog, "    runtime_data {{")?;
            for relative in files(&stage.join(&bin))? {
                writeln!(
                    catalog,
                    "        new {{\n            input = {}\n            destination = {}\n        }}",
                    path_string(&bin.join(&relative))?,
                    path_string(&relative)?
                )?;
            }
            writeln!(catalog, "    }}")?;
        }
        writeln!(catalog, "}}")?;
    }
    fs::write(stage.join("O3B"), catalog)?;
    Ok(())
}

fn stage_headers(
    decl: &Target,
    stage: &Path,
    index: usize,
) -> Result<(Vec<PathBuf>, Vec<PathBuf>)> {
    let roots: BTreeSet<_> = decl
        .include_directories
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
    let prefix = PathBuf::from(format!("sdk/include/{index}"));
    let installed =
        |root: &PathBuf| -> Result<PathBuf> { Ok(prefix.join(root.strip_prefix(base)?)) };
    for root in &roots {
        if stage.starts_with(fs::canonicalize(root)?) {
            return Err(format!(
                "SDK destination is inside public include directory {}",
                root.display()
            )
            .into());
        }
        let relative = prefix.join(root.strip_prefix(base)?);
        fs::create_dir_all(stage.join(&relative))?;
        if root
            .ancestors()
            .skip(1)
            .any(|parent| roots.contains(parent))
        {
            continue;
        }
        for file in files(root)? {
            if header(&file) {
                copy_into(&root.join(&file), stage, &relative.join(file))?;
            }
        }
    }
    Ok((
        decl.include_directories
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
    matches!(
        path.extension().and_then(|ext| ext.to_str()),
        Some("h" | "hpp" | "hxx" | "inl" | "jinja")
    )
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
    let values: Vec<_> = values.collect::<Result<_>>()?;
    if !values.is_empty() {
        writeln!(catalog, "    {field} {{\n        interface {{")?;
        for value in values {
            writeln!(catalog, "            {value}")?;
        }
        writeln!(catalog, "        }}\n    }}")?;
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

fn string(value: &str) -> Result<String> {
    if value.chars().any(char::is_control) {
        return Err("SDK catalog values must not contain control characters".into());
    }
    Ok(serde_json::to_string(value)?)
}
