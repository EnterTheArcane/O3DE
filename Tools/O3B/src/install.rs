// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::Result;
use crate::files::publish_directory;
use crate::frontend::PlatformInfo;
use crate::model::{Kind, Workspace};
use crate::ninja::{
    BuildDirectory, BuildPlan, Configuration, Operation, path_text, reparse_point, validate_owned,
};

#[derive(Clone, Copy)]
pub enum Destination<'a> {
    Directory(&'a Path),
    Zip(&'a Path),
    TarGz(&'a Path),
}

impl<'a> Destination<'a> {
    pub fn archive(path: &'a Path) -> Result<Self> {
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("");
        if name.ends_with(".zip") {
            Ok(Self::Zip(path))
        } else if name.ends_with(".tar.gz") {
            Ok(Self::TarGz(path))
        } else {
            Err("install --archive requires an output ending in .zip or .tar.gz".into())
        }
    }

    fn path(self) -> &'a Path {
        match self {
            Self::Directory(path) | Self::Zip(path) | Self::TarGz(path) => path,
        }
    }
}

#[tracing::instrument(name = "install.runtime", skip_all)]
pub fn runtime(
    workspace: &Workspace,
    plan: &BuildPlan,
    build: &BuildDirectory,
    config: Configuration,
    target: &str,
    output: Destination<'_>,
    platform: &PlatformInfo<'_>,
    sdk_monolithic: Option<bool>,
) -> Result<()> {
    if sdk_monolithic.is_none() && plan.linked_output(target).is_none() {
        return Err(format!("{target}: no runtime product").into());
    }
    let bin = PathBuf::from("bin").join(config.name());
    let closure = workspace.deployment_closure(target, sdk_monolithic.is_some());
    let files = runtime_files(workspace, plan, target, &closure, &bin)?;
    let project = workspace
        .module_loads
        .get(target)
        .and_then(|launcher| launcher.project.as_deref());

    let destination = std::path::absolute(output.path())?;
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
        .prefix(".Install_")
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
    stage_descriptors(workspace, &closure, project, platform.platform, &stage_root)
        .map_err(|error| format!("stage descriptors for {target}: {error}"))?;
    if let Some(monolithic) = sdk_monolithic {
        crate::sdk::stage(
            workspace,
            plan,
            build,
            config,
            platform,
            monolithic,
            target,
            &stage_root,
        )
        .map_err(|error| format!("stage SDK for {target}: {error}"))?;
    }
    crate::spdx::write_for(workspace, Some(target), closure, &stage_root)
        .map_err(|error| format!("write install attribution for {target}: {error}"))?;
    match output {
        Destination::Directory(_) => {
            publish_directory(stage.path(), &destination).map_err(Into::into)
        }
        Destination::Zip(_) => publish_archive(&stage_root, &destination, zip_install),
        Destination::TarGz(_) => publish_archive(&stage_root, &destination, tar_install),
    }
    .map_err(|error| format!("publish install to {}: {error}", destination.display()))?;
    Ok(())
}

fn publish_archive(
    stage: &Path,
    destination: &Path,
    write: fn(&Path, &mut fs::File) -> Result<()>,
) -> Result<()> {
    let mut archive = tempfile::NamedTempFile::new_in(destination.parent().unwrap())?;
    write(stage, archive.as_file_mut())?;
    archive.persist_noclobber(destination)?;
    Ok(())
}

fn visit_archive(
    stage: &Path,
    relative: &Path,
    append: &mut impl FnMut(&Path, &Path, &fs::Metadata) -> Result<()>,
) -> Result<()> {
    let mut entries = fs::read_dir(stage.join(relative))?.collect::<io::Result<Vec<_>>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let name = entry.file_name();
        let source = entry.path();
        if !name
            .to_str()
            .is_some_and(|name| !name.contains(['\\', ':']))
        {
            return Err(format!("unsupported archive path {}", source.display()).into());
        }
        let path = relative.join(name);
        let metadata = fs::symlink_metadata(&source)?;
        let regular = !reparse_point(&metadata) && (metadata.is_file() || metadata.is_dir());
        if !regular && !crate::apple_bundle::is_framework_alias(&source) {
            return Err(format!("expected a regular archive input: {}", source.display()).into());
        }
        append(&source, &path, &metadata)?;
        if metadata.is_dir() {
            visit_archive(stage, &path, append)?;
        }
    }
    Ok(())
}

fn tar_install(stage: &Path, output: &mut fs::File) -> Result<()> {
    let encoder = flate2::write::GzEncoder::new(output, flate2::Compression::default());
    let mut archive = tar::Builder::new(encoder);
    archive.mode(tar::HeaderMode::Deterministic);
    archive.follow_symlinks(false);
    // WSL-mounted files can report zero allocated blocks despite containing data.
    archive.sparse(false);
    visit_archive(stage, Path::new(""), &mut |source, name, _| {
        archive.append_path_with_name(source, name)?;
        Ok(())
    })?;
    archive.into_inner()?.finish()?;
    Ok(())
}

fn zip_install(stage: &Path, output: &mut fs::File) -> Result<()> {
    let mut archive = zip::ZipWriter::new(output);
    visit_archive(stage, Path::new(""), &mut |source, path, metadata| {
        let name = path.to_str().unwrap().replace('\\', "/");
        #[cfg(unix)]
        let permissions = std::os::unix::fs::PermissionsExt::mode(&metadata.permissions());
        #[cfg(not(unix))]
        let permissions = if metadata.is_dir() { 0o755 } else { 0o644 };
        let options = zip::write::SimpleFileOptions::default()
            .last_modified_time(zip::DateTime::default())
            .unix_permissions(permissions);
        if metadata.file_type().is_symlink() {
            let target = fs::read_link(source)?;
            archive.add_symlink(name, crate::ninja::path_text(&target)?, options)?;
        } else if metadata.is_dir() {
            archive.add_directory(name, options)?;
        } else {
            archive.start_file(
                name,
                options
                    .compression_method(zip::CompressionMethod::Deflated)
                    .large_file(metadata.len() >= i32::MAX as u64),
            )?;
            io::copy(&mut fs::File::open(source)?, &mut archive)?;
        }
        Ok(())
    })?;
    archive.finish()?;
    Ok(())
}

pub(crate) fn runtime_files(
    workspace: &Workspace,
    plan: &BuildPlan,
    target: &str,
    closure: &BTreeSet<&str>,
    bin: &Path,
) -> Result<BTreeMap<PathBuf, PathBuf>> {
    let bundle_path = |name| {
        plan.linked_output(name).and_then(|output| {
            output
                .ancestors()
                .find(|path| path.extension().is_some_and(|ext| ext == "app"))
        })
    };
    if bundle_path(target).is_some() {
        let mut files = BTreeMap::new();
        for name in closure {
            if let Some(bundle) = bundle_path(name) {
                files.extend(
                    plan.artifacts[*name]
                        .iter()
                        .filter(|path| path.starts_with(bundle))
                        .map(|path| (path.clone(), path.clone())),
                );
            }
        }
        return Ok(files);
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
            && let Some(filename) = imported_shared_filename(input)
        {
            let path = bin.join(filename);
            if let Some(previous) = files.get(&path) {
                let same_deployment = previous == &path
                    && plan.actions.iter().any(|action| {
                        matches!(action.operation, Operation::Copy | Operation::Runpath)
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

pub(crate) fn imported_shared_filename(library: &Path) -> Option<&str> {
    library.file_name()?.to_str().filter(|filename| {
        filename.ends_with(".dylib") || filename.ends_with(".so") || filename.contains(".so.")
    })
}

fn stage_descriptors(
    workspace: &Workspace,
    closure: &BTreeSet<&str>,
    project: Option<&Path>,
    platform: &str,
    stage: &Path,
) -> Result<()> {
    let Some(engine) = &workspace.engine_root else {
        return Ok(());
    };
    let scans_assets = closure
        .iter()
        .filter_map(|target| workspace.module_loads.get(*target))
        .any(|modules| modules.scans_assets);
    let source_engine = scans_assets.then(|| fs::canonicalize(engine)).transpose()?;
    let mut installed_gems = Vec::new();
    let mut selected_gems = BTreeMap::new();
    for (directory, gem) in &workspace.gem_products {
        if gem
            .modules
            .iter()
            .any(|target| closure.contains(target.as_str()))
        {
            selected_gems.insert(directory, (gem.name.as_str(), scans_assets));
        }
    }
    for target in closure {
        if let Some(modules) = workspace.module_loads.get(*target) {
            for (gem, directory) in modules.asset_scan_roots.values().flatten() {
                selected_gems.insert(directory, (gem.as_str(), true));
            }
        }
    }
    for (directory, (gem, scan_assets)) in selected_gems {
        let name = Path::new(gem);
        validate_owned(name)?;
        if name.components().count() != 1 {
            return Err(format!("invalid install Gem name {gem:?}").into());
        }
        // Asset imports can walk between Gems using their original relative paths.
        let relative = source_engine
            .as_ref()
            .and_then(|root| directory.strip_prefix(root).ok())
            .filter(|path| !path.as_os_str().is_empty())
            .map_or_else(|| Path::new("Gems").join(name), Path::to_path_buf);
        let descriptor = relative.join("gem.json");
        if stage.join(&descriptor).try_exists()? {
            return Err(format!("multiple install sources for {}", descriptor.display()).into());
        }
        copy_into(&directory.join("gem.json"), stage, &descriptor)?;
        copy_tree(
            &directory.join("Registry"),
            stage,
            &relative.join("Registry"),
        )?;
        if scan_assets {
            copy_tree(&directory.join("Assets"), stage, &relative.join("Assets"))?;
            let scripts = "Editor/Scripts";
            copy_tree_filtered(
                &directory.join(scripts),
                stage,
                &relative.join(scripts),
                |name| name != "__pycache__",
            )?;
        }
        installed_gems.push(path_text(&relative)?.replace(std::path::MAIN_SEPARATOR, "/"));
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
    if scans_assets {
        copy_tree(&engine.join("Assets"), stage, Path::new("Assets"))?;
    } else {
        for file in [
            "Assets/Engine/exclude.filetag",
            "Assets/Engine/include.filetag",
        ] {
            if engine.join(file).is_file() {
                copy_into(&engine.join(file), stage, Path::new(file))?;
            }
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
        let assets = if platform == "Windows" {
            "pc".into()
        } else {
            platform.to_ascii_lowercase()
        };
        let cache = Path::new("Cache").join(assets);
        copy_tree(&project.join(&cache), &project_output, &cache)?;
    }
    Ok(())
}

fn copy_tree(source: &Path, stage: &Path, relative: &Path) -> Result<()> {
    copy_tree_filtered(source, stage, relative, |_| true)
}

fn copy_tree_filtered(
    source: &Path,
    stage: &Path,
    relative: &Path,
    include: fn(&std::ffi::OsStr) -> bool,
) -> Result<()> {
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
        let name = entry.file_name();
        if !include(&name) {
            continue;
        }
        let output = relative.join(name);
        if entry.file_type()?.is_dir() {
            copy_tree_filtered(&entry.path(), stage, &output, include)?;
        } else {
            copy_into(&entry.path(), stage, &output)?;
        }
    }
    Ok(())
}

pub(crate) fn copy_into(source: &Path, stage: &Path, relative: &Path) -> Result<()> {
    validate_owned(relative)?;
    let metadata = fs::symlink_metadata(source)
        .map_err(|error| format!("inspect install source {}: {error}", source.display()))?;
    let framework_alias =
        metadata.file_type().is_symlink() && crate::apple_bundle::is_framework_alias(source);
    if (!metadata.is_file() || reparse_point(&metadata)) && !framework_alias {
        return Err(format!("expected a regular install file: {}", source.display()).into());
    }
    let destination = stage.join(relative);
    if destination.symlink_metadata().is_ok() {
        return Err(format!("conflicting install files for {}", relative.display()).into());
    }
    fs::create_dir_all(destination.parent().unwrap()).map_err(|error| {
        format!(
            "create install directory for {}: {error}",
            destination.display()
        )
    })?;
    #[cfg(target_os = "macos")]
    if framework_alias {
        let target = fs::read_link(source)?;
        if !crate::apple_bundle::matches_framework_alias(relative, &target) {
            return Err(format!(
                "invalid install location for framework alias {}",
                relative.display()
            )
            .into());
        }
        std::os::unix::fs::symlink(target, &destination)?;
        return Ok(());
    }
    fs::copy(source, &destination).map_err(|error| {
        format!(
            "copy {} to {}: {error}",
            source.display(),
            destination.display()
        )
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[test]
    fn tar_install_writes_file_contents_as_regular_entries() -> Result<()> {
        let stage = tempfile::tempdir()?;
        let mut payload = fs::File::create(stage.path().join("payload"))?;
        payload.write_all(b"marker")?;
        payload.set_len(64 * 1024)?;
        payload.sync_all()?;

        let mut output = tempfile::tempfile()?;
        tar_install(stage.path(), &mut output)?;
        io::Seek::rewind(&mut output)?;

        let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(output));
        let mut entries = archive.entries()?;
        let mut entry = entries.next().ok_or("missing payload")??;
        assert_eq!(entry.path()?.as_ref(), Path::new("payload"));
        assert!(entry.header().entry_type().is_file());
        let mut contents = Vec::new();
        entry.read_to_end(&mut contents)?;
        assert_eq!(contents.len(), 64 * 1024);
        assert_eq!(&contents[..6], b"marker");
        assert!(contents[6..].iter().all(|byte| *byte == 0));
        Ok(())
    }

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
    fn staging_includes_module_assets_when_the_package_scans_sources() -> Result<()> {
        use crate::launcher::{GemLoading, add_tool_registries};
        use crate::model::{GemProducts, Target};
        use crate::project::Resolution;

        let fixture = tempfile::tempdir()?;
        let engine = fixture.path().join("Engine");
        let gem = engine.join("Gems/Rendering/Renderer");
        fs::create_dir_all(engine.join("Assets/Engine"))?;
        fs::create_dir_all(gem.join("Assets/Shaders"))?;
        fs::create_dir_all(gem.join("Editor/Scripts/scene_api/__pycache__"))?;
        let gem = fs::canonicalize(gem)?;
        fs::write(engine.join("engine.json"), "{}")?;
        fs::write(engine.join("Assets/Engine/include.filetag"), "filter")?;
        fs::write(engine.join("Assets/Engine/common.asset"), "engine source")?;
        fs::write(gem.join("gem.json"), "{}")?;
        fs::write(gem.join("Assets/Shaders/Scene.azshader"), "gem source")?;
        fs::write(
            gem.join("Editor/Scripts/scene_api/scene_data.py"),
            "manifest = {}",
        )?;
        fs::write(
            gem.join("Editor/Scripts/scene_api/__pycache__/scene_data.pyc"),
            "local cache",
        )?;

        let mut workspace = Workspace {
            engine_root: Some(engine.clone()),
            targets: BTreeMap::from([
                ("Gem/Renderer".into(), Target::default()),
                ("AssetProcessor".into(), Target::default()),
                (
                    "Game".into(),
                    Target {
                        runtime_dependencies: vec!["Gem/Renderer".into()],
                        ..Target::default()
                    },
                ),
            ]),
            gem_products: BTreeMap::from([(
                gem.clone(),
                GemProducts {
                    name: "Renderer".into(),
                    modules: vec!["Gem/Renderer".into()],
                    roles: BTreeMap::from([("builder".into(), vec!["Gem/Renderer".into()])]),
                },
            )]),
            ..Workspace::default()
        };
        add_tool_registries(
            &mut workspace,
            &Resolution {
                project: None,
                engine: Some(engine),
                engine_build_version: 0,
                roots: BTreeSet::new(),
                enabled_gems: BTreeMap::from([("Renderer".into(), gem.clone())]),
                ordered_gems: vec![gem],
                asset_gems: Vec::new(),
                launcher_code_gems: BTreeMap::new(),
                excluded: BTreeSet::new(),
            },
            false,
            BTreeMap::from([(
                "AssetProcessor".into(),
                GemLoading {
                    role: Some("builder".into()),
                    modules: Vec::new(),
                },
            )]),
        )?;

        for (target, scans_assets, gem_path) in [
            ("AssetProcessor", true, "Gems/Rendering/Renderer"),
            ("Game", false, "Gems/Renderer"),
        ] {
            let stage = fixture.path().join(target);
            fs::create_dir(&stage)?;
            stage_descriptors(
                &workspace,
                &workspace.runtime_closure(target),
                None,
                "Linux",
                &stage,
            )?;
            assert!(stage.join(gem_path).join("gem.json").is_file());
            let engine: Value = serde_json::from_slice(&fs::read(stage.join("engine.json"))?)?;
            assert_eq!(engine["external_subdirectories"], json!([gem_path]));
            assert!(stage.join("Assets/Engine/include.filetag").is_file());
            assert_eq!(
                stage.join("Assets/Engine/common.asset").is_file(),
                scans_assets
            );
            assert_eq!(
                stage
                    .join(gem_path)
                    .join("Assets/Shaders/Scene.azshader")
                    .is_file(),
                scans_assets
            );
            let scripts = stage.join(gem_path).join("Editor/Scripts/scene_api");
            assert_eq!(scripts.join("scene_data.py").is_file(), scans_assets);
            assert!(!scripts.join("__pycache__").exists());
        }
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
        for platform in ["android", "pc", "linux"] {
            let cache = project.join("Cache").join(platform);
            fs::create_dir_all(&cache)?;
            fs::write(cache.join("asset"), platform)?;
        }
        stage_descriptors(
            &workspace,
            &BTreeSet::new(),
            Some(&project),
            "Android",
            &stage,
        )?;
        assert_eq!(
            fs::read_to_string(stage.join("Registry/bootstrap.setreg"))?,
            "engine"
        );
        assert_eq!(
            fs::read_to_string(stage.join("Project/Registry/bootstrap.setreg"))?,
            "project"
        );
        assert_eq!(
            fs::read_to_string(stage.join("Project/Cache/android/asset"))?,
            "android"
        );
        assert!(!stage.join("Project/Cache/pc").exists());
        assert!(!stage.join("Project/Cache/linux").exists());
        Ok(())
    }
}
