// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::Result;
use crate::model::{Kind, Workspace};
use crate::ninja::{
    BuildDirectory, BuildPlan, Configuration, Operation, reparse_point, validate_owned,
};
use crate::toolchain::Architecture;

pub fn runtime(
    workspace: &Workspace,
    plan: &BuildPlan,
    build: &BuildDirectory,
    config: Configuration,
    architecture: Architecture,
    target: &str,
    destination: &Path,
    export_sdk: bool,
) -> Result<()> {
    let output = plan
        .linked_output(target)
        .ok_or_else(|| format!("{target}: no runtime product"))?;
    let bin = PathBuf::from("bin").join(config.name());
    let closure = workspace.deployment_closure(target, export_sdk);
    let files = runtime_files(workspace, plan, target, &closure, &bin, output)?;
    let project = workspace
        .launchers
        .get(target)
        .and_then(|launcher| launcher.project.as_deref());

    let destination = std::path::absolute(destination)?;
    match fs::symlink_metadata(&destination) {
        Ok(_) => {
            return Err(format!(
                "install destination already exists: {}",
                destination.display()
            )
            .into());
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    let parent = destination
        .parent()
        .ok_or("install destination requires a parent directory")?;
    fs::create_dir_all(parent)?;
    let stage = tempfile::Builder::new()
        .prefix(".o3b-install-")
        .tempdir_in(parent)?;
    let stage_root = fs::canonicalize(stage.path())?;
    let prefix = if project.is_some() {
        Path::new("Project")
    } else {
        Path::new("")
    };
    for (path, source) in files {
        let source = if source.is_absolute() {
            source
        } else {
            build.checked(&source)?
        };
        copy_into(&source, &stage_root, &prefix.join(path))?;
    }
    stage_descriptors(workspace, &closure, project, &stage_root)?;
    if export_sdk {
        crate::sdk::stage(
            workspace,
            plan,
            build,
            config,
            architecture,
            target,
            &stage_root,
        )?;
    }
    crate::spdx::write_for(workspace, Some(target), closure, &stage_root)?;
    fs::rename(stage.path(), &destination)?;
    Ok(())
}

fn runtime_files(
    workspace: &Workspace,
    plan: &BuildPlan,
    target: &str,
    closure: &BTreeSet<&str>,
    bin: &Path,
    output: &Path,
) -> Result<BTreeMap<PathBuf, PathBuf>> {
    if let Some(bundle) = output
        .ancestors()
        .find(|path| path.extension().is_some_and(|ext| ext == "app"))
    {
        return Ok(plan.artifacts[target]
            .iter()
            .filter(|path| path.starts_with(bundle))
            .map(|path| (path.clone(), path.clone()))
            .collect());
    }
    let deployed = &plan.artifacts[""];
    let mut files = BTreeMap::new();
    for name in closure {
        for path in &plan.targets[*name] {
            if path.starts_with(bin) && (deployed.contains(path) || plan.files.contains_key(path)) {
                files.insert(path.clone(), path.clone());
            }
        }
        if let Some(output) = plan.linked_output(name) {
            files.insert(output.to_owned(), output.to_owned());
        }
    }
    for name in closure {
        let decl = &workspace.targets[*name];
        if decl.kind == Kind::Imported
            && let Some(input) = &decl.library_file
            && let Some(filename) = input.file_name().and_then(|filename| filename.to_str())
            && (filename.ends_with(".dylib")
                || filename.ends_with(".so")
                || filename.contains(".so."))
        {
            let path = bin.join(filename);
            if let Some(previous) = files.get(&path) {
                let same_deployment = previous == &path
                    && plan.actions.iter().any(|action| {
                        matches!(action.operation, Operation::Copy | Operation::ElfRunpath)
                            && action.outputs.contains(&path)
                            && action.inputs.first() == Some(input)
                    });
                if previous != input && !same_deployment {
                    return Err(format!("conflicting install files for {}", path.display()).into());
                }
            } else {
                files.insert(path, input.clone());
            }
        }
    }
    Ok(files)
}

fn stage_descriptors(
    workspace: &Workspace,
    closure: &BTreeSet<&str>,
    project: Option<&Path>,
    stage: &Path,
) -> Result<()> {
    let Some(engine) = &workspace.engine_root else {
        return Ok(());
    };
    let mut installed_gems = Vec::new();
    for (directory, gem) in &workspace.gem_products {
        if gem
            .roles
            .values()
            .flatten()
            .any(|target| closure.contains(target.as_str()))
        {
            let name = Path::new(&gem.name);
            validate_owned(name)?;
            if name.components().count() != 1 {
                return Err(format!("invalid install Gem name {:?}", gem.name).into());
            }
            let relative = Path::new("Gems").join(name);
            copy_into(
                &directory.join("gem.json"),
                stage,
                &relative.join("gem.json"),
            )?;
            copy_tree(
                &directory.join("Registry"),
                stage,
                &relative.join("Registry"),
            )?;
            installed_gems.push(format!("Gems/{}", gem.name));
        }
    }
    let mut marker: Value = serde_json::from_slice(&fs::read(engine.join("engine.json"))?)?;
    let engine_fields = marker
        .as_object_mut()
        .ok_or("engine.json must be an object")?;
    engine_fields.remove("projects");
    engine_fields.insert("external_subdirectories".into(), json!(installed_gems));
    fs::write(
        stage.join("engine.json"),
        serde_json::to_vec_pretty(&marker)?,
    )?;
    copy_tree(&engine.join("Registry"), stage, Path::new("Registry"))?;
    for file in [
        "Assets/Engine/exclude.filetag",
        "Assets/Engine/include.filetag",
    ] {
        if engine.join(file).is_file() {
            copy_into(&engine.join(file), stage, Path::new(file))?;
        }
    }
    if engine.join("LICENSE.txt").is_file() {
        copy_into(&engine.join("LICENSE.txt"), stage, Path::new("LICENSE.txt"))?;
    }

    if let Some(project) = project {
        let project_output = stage.join("Project");
        let mut marker: Value = serde_json::from_slice(&fs::read(project.join("project.json"))?)?;
        let fields = marker
            .as_object_mut()
            .ok_or("project.json must be an object")?;
        for key in ["engine", "engine_path", "external_subdirectories"] {
            fields.remove(key);
        }
        fs::write(
            project_output.join("project.json"),
            serde_json::to_vec_pretty(&marker)?,
        )?;
        copy_tree(
            &project.join("Registry"),
            &project_output,
            Path::new("Registry"),
        )?;
        let assets = match std::env::consts::OS {
            "windows" => "pc",
            "macos" => "mac",
            _ => "linux",
        };
        let cache = Path::new("Cache").join(assets);
        copy_tree(&project.join(&cache), &project_output, &cache)?;
    }
    Ok(())
}

fn copy_tree(source: &Path, stage: &Path, relative: &Path) -> Result<()> {
    if stage.starts_with(source) {
        return Err(format!(
            "install destination is inside copied inputs: {}",
            source.display()
        )
        .into());
    }
    let metadata = match fs::symlink_metadata(source) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    if !metadata.is_dir() || reparse_point(&metadata) {
        return Err(format!("expected a regular install directory: {}", source.display()).into());
    }
    validate_owned(relative)?;
    fs::create_dir_all(stage.join(relative))?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let output = relative.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_tree(&entry.path(), stage, &output)?;
        } else {
            copy_into(&entry.path(), stage, &output)?;
        }
    }
    Ok(())
}

pub(crate) fn copy_into(source: &Path, stage: &Path, relative: &Path) -> Result<()> {
    validate_owned(relative)?;
    let metadata = fs::symlink_metadata(source)?;
    if !metadata.is_file() || reparse_point(&metadata) {
        return Err(format!("expected a regular install file: {}", source.display()).into());
    }
    let destination = stage.join(relative);
    if destination.exists() {
        return Err(format!("conflicting install files for {}", relative.display()).into());
    }
    fs::create_dir_all(destination.parent().unwrap())?;
    fs::copy(source, destination)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn staging_does_not_recursively_copy_its_own_directory() -> Result<()> {
        let source = tempfile::tempdir()?;
        let stage = tempfile::tempdir_in(source.path())?;
        let result = copy_tree(
            &fs::canonicalize(source.path())?,
            &fs::canonicalize(stage.path())?,
            Path::new("Registry"),
        );
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("inside copied inputs")
        );
        Ok(())
    }

    #[test]
    fn engine_and_project_registries_keep_separate_search_roots() -> Result<()> {
        let fixture = tempfile::tempdir()?;
        let engine = fixture.path().join("engine");
        let project = fixture.path().join("project");
        let stage = fixture.path().join("install");
        fs::create_dir_all(engine.join("Registry"))?;
        fs::create_dir_all(project.join("Registry"))?;
        fs::create_dir_all(stage.join("Project"))?;
        fs::write(engine.join("engine.json"), "{}")?;
        fs::write(project.join("project.json"), "{}")?;
        fs::write(engine.join("Registry/bootstrap.setreg"), "engine")?;
        fs::write(project.join("Registry/bootstrap.setreg"), "project")?;
        let workspace = Workspace {
            engine_root: Some(engine),
            ..Workspace::default()
        };
        stage_descriptors(&workspace, &BTreeSet::new(), Some(&project), &stage)?;
        assert_eq!(
            fs::read_to_string(stage.join("Registry/bootstrap.setreg"))?,
            "engine"
        );
        assert_eq!(
            fs::read_to_string(stage.join("Project/Registry/bootstrap.setreg"))?,
            "project"
        );
        Ok(())
    }
}
