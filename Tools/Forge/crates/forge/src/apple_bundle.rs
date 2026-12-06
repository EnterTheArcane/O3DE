// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use crate::Result;
use crate::files::FileIndex;
use crate::model::{AppleBundle, Kind, Workspace};
use crate::ninja::{Action, BuildPlan, Operation, path_text, validate_owned};
use crate::toolchain::apple::AppleTarget;

const CODESIGN: &str = "/usr/bin/codesign";
const INSTALL_NAME_TOOL: &str = "/usr/bin/install_name_tool";
const PLUTIL: &str = "/usr/bin/plutil";

impl AppleBundle {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn lower(
        &self,
        plan: &mut BuildPlan,
        workspace: &Workspace,
        owner: &str,
        bin: &Path,
        forge: &Path,
        identity: &str,
        apple: &AppleTarget,
    ) -> Result<()> {
        let raw = plan
            .linked_output(owner)
            .ok_or("bundle has no executable")?
            .to_owned();
        let name = raw.file_name().ok_or("missing application name")?;
        let intermediate = raw.parent().ok_or("missing application build directory")?;
        let app = bin.join(format!("{}.app", path_text(Path::new(name))?));
        let contents = app.join("Contents");
        let info_plist = match &self.info_plist {
            Some(path) => path.clone(),
            None => {
                let path = intermediate.join("Info.plist");
                plan.files.insert(
                    path.clone(),
                    default_info_plist(owner, path_text(Path::new(name))?),
                );
                plan.artifacts
                    .entry(owner.into())
                    .or_default()
                    .insert(path.clone());
                path
            }
        };
        let mut files = BTreeMap::new();
        let mut nested_code = BTreeSet::new();
        let mut frameworks = BTreeMap::new();
        let mut uses_qt = false;
        let mut add = |directory: &str, destination: &Path, input: &Path| -> Result<()> {
            validate_owned(destination)?;
            let output = contents.join(directory).join(destination);
            if let Some(previous) = files.insert(output.clone(), input.to_owned())
                && previous != input
            {
                return Err(format!(
                    "{owner}: conflicting bundle inputs for {}",
                    output.display()
                )
                .into());
            }
            Ok(())
        };
        if self.asset_catalog.is_none() {
            add("", Path::new("Info.plist"), &info_plist)?;
        }
        if let Some(modules) = workspace
            .module_loads
            .get(owner)
            .filter(|modules| !modules.monolithic)
        {
            let registry = modules.registry_path();
            add("Resources", &registry, &intermediate.join(&registry))?;
        }
        for resource in &self.resources {
            add("Resources", &resource.destination, &resource.input)?;
        }

        for dependency in workspace.bundle_closure(owner) {
            let target = &workspace.targets[dependency];
            if dependency != owner && target.apple_bundle.is_some() {
                continue;
            }
            let qt = dependency.starts_with("3rdParty/Qt/");
            uses_qt |= qt;
            if dependency != owner
                && target.kind == Kind::Executable
                && let Some(executable) = plan.linked_output(dependency)
            {
                let destination = target
                    .output_subdirectory
                    .as_deref()
                    .unwrap_or(Path::new(""))
                    .join(executable.file_name().unwrap());
                nested_code.insert(contents.join("MacOS").join(&destination));
                add("MacOS", &destination, executable)?;
                if let Some(modules) = workspace
                    .module_loads
                    .get(dependency)
                    .filter(|modules| !modules.monolithic)
                {
                    let registry = modules.registry_path();
                    let input = executable.parent().unwrap().join(&registry);
                    add("Resources", &registry, &input)?;
                }
            }
            let dylib = match target.kind {
                Kind::Shared | Kind::Module => plan.linked_output(dependency),
                Kind::Imported => target.library_file.as_deref().filter(|p| is_dylib(p)),
                _ => None,
            };
            if let Some(dylib) = dylib {
                let filename = Path::new(dylib.file_name().unwrap());
                nested_code.insert(contents.join("Frameworks").join(filename));
                add("Frameworks", filename, dylib)?;
            }
            for (input, destination, relocated) in target
                .runtime_data
                .iter()
                .map(|r| {
                    (
                        r.input.as_path(),
                        r.destination.as_path(),
                        r.relocate_apple_rpath.is_some(),
                    )
                })
                .chain(
                    target
                        .runtime_files
                        .iter()
                        .map(|p| (p.as_path(), Path::new(p.file_name().unwrap()), false)),
                )
            {
                validate_owned(destination)?;
                if relocated {
                    nested_code.insert(contents.join("MacOS").join(destination));
                    add("MacOS", destination, &bin.join(destination))?;
                } else if let Some((name, version, file)) = framework_runtime_path(destination) {
                    let framework = contents.join("Frameworks").join(name);
                    let selected = frameworks
                        .entry(framework)
                        .or_insert_with(|| version.map(Path::to_owned));
                    if selected.as_deref() != version {
                        return Err(format!(
                            "{owner}: conflicting layouts for {} in the bundle",
                            name.display()
                        )
                        .into());
                    }
                    if !file.starts_with("_CodeSignature") {
                        add("Frameworks", destination, input)?;
                    }
                } else if let Ok(resource) = destination.strip_prefix("Resources")
                    && !resource.as_os_str().is_empty()
                {
                    add("Resources", resource, input)?;
                } else if is_dylib(input) {
                    let directory = if destination.components().count() == 1 {
                        "Frameworks"
                    } else if qt {
                        "PlugIns"
                    } else {
                        "MacOS"
                    };
                    nested_code.insert(contents.join(directory).join(destination));
                    add(directory, destination, input)?;
                } else if qt && destination.starts_with("translations") {
                    add("Resources", destination, input)?;
                } else {
                    add("MacOS", destination, input)?;
                }
            }
        }

        if uses_qt {
            files.entry(contents.join("Resources/qt.conf")).or_insert_with(|| {
                let config = intermediate.join("qt.conf");
                plan.files.insert(
                    config.clone(),
                    b"[Paths]\nPrefix = .\nPlugins = PlugIns\nTranslations = Resources/translations\n".to_vec(),
                );
                plan.artifacts
                    .entry(owner.into())
                    .or_default()
                    .insert(config.clone());
                config
            });
        }
        let mut seal_inputs = vec![raw.clone()];
        if let Some(catalog) = &self.asset_catalog {
            let outputs = asset_catalog_outputs(&catalog.icon).map(|path| contents.join(path));
            let mut inputs = BTreeSet::from([info_plist.clone(), catalog.directory.clone()]);
            for file in FileIndex::default().files(&catalog.directory, false, true)? {
                // Directory timestamps catch membership changes as well as edits to existing files.
                inputs.extend(file.ancestors().map(|path| catalog.directory.join(path)));
            }
            seal_inputs.extend(outputs.iter().cloned());
            plan.actions.push(Action {
                owner: owner.into(),
                operation: Operation::Actool,
                program: forge.into(),
                arguments: vec![
                    "internal-mac-asset-catalog".into(),
                    path_text(&catalog.directory)?.into(),
                    path_text(&info_plist)?.into(),
                    path_text(&contents)?.into(),
                    format!("--app-icon={}", catalog.icon),
                    format!("--developer-dir={}", path_text(&apple.developer_dir)?),
                    format!("--sdk={}", path_text(&apple.sdk)?),
                    format!("--deployment-target={}", apple.deployment),
                ]
                .into(),
                description: path_text(&catalog.directory)?.into(),
                outputs: outputs.into(),
                inputs: inputs.into_iter().collect(),
                implicit: vec![
                    forge.into(),
                    apple.developer_dir.join("usr/bin/actool"),
                    PLUTIL.into(),
                    "Toolchain.stamp".into(),
                ],
                order_only: vec![],
            });
        }
        for (framework, version) in frameworks {
            let version = version.as_deref();
            let payload = framework_payload(&framework, version);
            // codesign rewrites the bundled binary.
            let binary = framework_binary(&framework, &payload)?;
            let source = files.remove(&binary).ok_or_else(|| {
                format!("{owner}: missing runtime input for {}", binary.display())
            })?;
            let mut inputs = vec![source.clone()];
            inputs.extend(
                files
                    .range(framework.clone()..)
                    .take_while(|(path, _)| path.starts_with(&framework))
                    .map(|(path, _)| path.clone()),
            );
            let manifest = intermediate
                .join("FrameworkSigningInputs")
                .join(framework.file_name().unwrap())
                .with_extension("txt");
            let inputs = track_signing_inputs(plan, owner, manifest, inputs)?;
            let mut outputs = vec![binary, payload.join("_CodeSignature/CodeResources")];
            if let Some(version) = version {
                outputs.extend(framework_aliases(&framework, version)?.map(|(alias, _)| alias));
            }
            seal_inputs.extend(outputs.iter().cloned());
            let mut arguments = vec![
                "internal-mac-sign-framework".into(),
                path_text(&source)?.into(),
                path_text(&framework)?.into(),
                format!("--apple-sign-identity={identity}"),
            ];
            if let Some(version) = version {
                arguments.push(path_text(version)?.into());
            }
            if self.hardened_runtime {
                arguments.push("--hardened-runtime".into());
            }
            plan.actions.push(Action {
                owner: owner.into(),
                operation: Operation::Sign,
                program: forge.into(),
                arguments: arguments.into(),
                description: path_text(&framework)?.into(),
                outputs,
                inputs,
                implicit: vec![forge.into(), CODESIGN.into()],
                order_only: vec![],
            });
        }
        for (output, input) in files {
            let sign = nested_code.contains(&output);
            seal_inputs.push(output.clone());
            let mut arguments = vec![path_text(&input)?.into(), path_text(&output)?.into()];
            let (operation, program, implicit) = if sign {
                arguments.insert(0, "internal-mac-sign".into());
                arguments.push(format!("--apple-sign-identity={identity}"));
                if self.hardened_runtime {
                    arguments.push("--hardened-runtime".into());
                }
                (
                    Operation::Sign,
                    forge.to_owned(),
                    vec![forge.to_owned(), CODESIGN.into()],
                )
            } else {
                (Operation::Copy, PathBuf::from("/bin/cp"), vec![])
            };
            plan.actions.push(Action {
                owner: owner.into(),
                operation,
                program,
                arguments: arguments.into(),
                description: path_text(&output)?.into(),
                outputs: vec![output],
                inputs: vec![input],
                implicit,
                order_only: vec![],
            });
        }
        let main = contents.join("MacOS").join(name);
        let mut arguments = vec![
            "internal-mac-sign".into(),
            path_text(&raw)?.into(),
            path_text(&main)?.into(),
            "--bundle".into(),
            format!("--apple-sign-identity={identity}"),
        ];
        if self.hardened_runtime {
            arguments.push("--hardened-runtime".into());
        }
        if let Some(path) = &self.entitlements {
            seal_inputs.push(path.clone());
            arguments.extend(["--entitlements".into(), path_text(path)?.into()]);
        }
        let seal_inputs = track_signing_inputs(
            plan,
            owner,
            intermediate.join("BundleSigningInputs.txt"),
            seal_inputs,
        )?;
        let outputs = vec![main, contents.join("_CodeSignature/CodeResources")];
        plan.targets.get_mut(owner).unwrap().extend(outputs.clone());
        plan.actions.push(Action {
            owner: owner.into(),
            operation: Operation::Bundle,
            description: path_text(&app)?.into(),
            program: forge.into(),
            arguments: arguments.into(),
            outputs,
            inputs: seal_inputs,
            implicit: vec![forge.into(), CODESIGN.into()],
            order_only: vec![],
        });
        Ok(())
    }
}

fn default_info_plist(owner: &str, name: &str) -> Vec<u8> {
    let identifier: String = owner
        .chars()
        .map(|part| match part {
            '/' => '.',
            'a'..='z' | 'A'..='Z' | '0'..='9' | '.' | '-' => part.to_ascii_lowercase(),
            _ => '-',
        })
        .collect();
    let name = quick_xml::escape::escape(name);
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <plist version=\"1.0\"><dict>\n\
         <key>CFBundlePackageType</key><string>APPL</string>\n\
         <key>CFBundleIdentifier</key><string>local.build.{identifier}</string>\n\
         <key>CFBundleExecutable</key><string>{name}</string>\n\
         <key>CFBundleName</key><string>{name}</string>\n\
         <key>CFBundleVersion</key><string>1</string>\n\
         </dict></plist>\n"
    )
    .into_bytes()
}

// Ninja sees content changes to this input even when another input disappears.
fn track_signing_inputs(
    plan: &mut BuildPlan,
    owner: &str,
    manifest: PathBuf,
    mut inputs: Vec<PathBuf>,
) -> Result<Vec<PathBuf>> {
    let mut content = Vec::new();
    for path in &inputs {
        content.extend_from_slice(path_text(path)?.as_bytes());
        content.push(b'\n');
    }
    plan.files.insert(manifest.clone(), content);
    plan.artifacts
        .entry(owner.into())
        .or_default()
        .insert(manifest.clone());
    inputs.push(manifest);
    Ok(inputs)
}

fn is_dylib(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension == "dylib")
}

fn framework_runtime_path(path: &Path) -> Option<(&Path, Option<&Path>, &Path)> {
    let mut parts = path.components();
    let name = Path::new(parts.next()?.as_os_str());
    if name.extension()? != "framework" {
        return None;
    }
    let relative = parts.as_path();
    let (version, file) = if parts.next()?.as_os_str() == "Versions" {
        let version = Path::new(parts.next()?.as_os_str());
        if !is_framework_version(version) {
            return None;
        }
        (Some(version), parts.as_path())
    } else {
        (None, relative)
    };
    (!file.as_os_str().is_empty()).then_some((name, version, file))
}

fn embedded_framework_name(framework: &Path) -> Option<&std::ffi::OsStr> {
    let frameworks = framework.parent()?;
    let contents = frameworks.parent()?;
    let app = contents.parent()?;
    if framework.extension()? != "framework"
        || frameworks.file_name()? != "Frameworks"
        || contents.file_name()? != "Contents"
        || app.extension()? != "app"
    {
        return None;
    }
    framework.file_stem()
}

fn framework_payload(framework: &Path, version: Option<&Path>) -> PathBuf {
    if let Some(version) = version {
        framework.join("Versions").join(version)
    } else {
        framework.to_owned()
    }
}

fn framework_binary(framework: &Path, payload: &Path) -> Result<PathBuf> {
    let name = embedded_framework_name(framework).ok_or("invalid embedded framework path")?;
    Ok(payload.join(name))
}

fn is_framework_version(version: &Path) -> bool {
    let mut parts = version.components();
    matches!(parts.next(), Some(Component::Normal(name)) if !name.eq_ignore_ascii_case("Current"))
        && parts.next().is_none()
}

fn framework_aliases(framework: &Path, version: &Path) -> Result<[(PathBuf, PathBuf); 3]> {
    let name = embedded_framework_name(framework).ok_or("invalid embedded framework path")?;
    if !is_framework_version(version) {
        return Err("expected a version directory name for the embedded framework".into());
    }
    let current = Path::new("Versions/Current");
    Ok([
        (framework.join(current), version.into()),
        (framework.join(name), current.join(name)),
        (framework.join("Resources"), current.join("Resources")),
    ])
}

pub(crate) fn is_framework_alias(path: &Path) -> bool {
    cfg!(target_os = "macos")
        && fs::read_link(path).is_ok_and(|target| matches_framework_alias(path, &target))
}

pub(crate) fn matches_framework_alias(path: &Path, target: &Path) -> bool {
    let Some(framework) = path
        .ancestors()
        .skip(1)
        .find(|p| embedded_framework_name(p).is_some())
    else {
        return false;
    };
    let relative = path.strip_prefix(framework).unwrap();
    let current = Path::new("Versions/Current");
    if relative == current {
        return is_framework_version(target);
    }
    let name = embedded_framework_name(framework).unwrap();
    (relative == Path::new(name) || relative == Path::new("Resources"))
        && target == current.join(relative)
}

fn signing_command(identity: &str, hardened: bool) -> Command {
    let mut command = Command::new(CODESIGN);
    command.args(["--force", "--sign", identity]);
    if identity == "-" {
        command.arg("--timestamp=none");
    } else {
        command.arg("--timestamp");
    }
    if hardened {
        command.args(["--options", "runtime"]);
    }
    command
}

pub(crate) fn relocate_rpath_action(
    owner: &str,
    forge: &Path,
    source: &Path,
    output: PathBuf,
    original: &str,
) -> Result<Action> {
    Ok(Action {
        owner: owner.into(),
        operation: Operation::Runpath,
        description: path_text(&output)?.into(),
        program: forge.into(),
        arguments: vec![
            "internal-mac-relocate-rpath".into(),
            path_text(source)?.into(),
            path_text(&output)?.into(),
            original.into(),
        ]
        .into(),
        inputs: vec![source.into()],
        outputs: vec![output],
        implicit: vec![forge.into(), INSTALL_NAME_TOOL.into(), CODESIGN.into()],
        order_only: vec![],
    })
}

#[tracing::instrument(name = "macos.relocate_rpath", skip_all)]
pub fn relocate_rpath(source: &Path, destination: &Path, original: &str) -> Result<()> {
    if !cfg!(target_os = "macos") {
        return Err("relocating an Apple rpath requires macOS".into());
    }
    validate_owned(destination)?;
    let directory = destination
        .parent()
        .ok_or("missing runtime output directory")?;
    let filename = destination
        .file_name()
        .ok_or("missing runtime output filename")?;
    fs::create_dir_all(directory)?;
    let stage = tempfile::tempdir_in(directory)?;
    let staged = stage.path().join(filename);
    fs::copy(source, &staged)?;
    if !Command::new(INSTALL_NAME_TOOL)
        .args([
            "-rpath",
            original,
            "@loader_path",
            "-add_rpath",
            "@loader_path/../Frameworks",
        ])
        .arg(&staged)
        .status()?
        .success()
    {
        return Err(format!("could not relocate the rpath for {}", source.display()).into());
    }
    if !signing_command("-", false).arg(&staged).status()?.success() {
        return Err(format!("could not sign the relocated {}", source.display()).into());
    }
    fs::rename(staged, destination)?;
    Ok(())
}

#[tracing::instrument(name = "macos.sign_framework", skip_all)]
pub fn sign_framework(
    source: &Path,
    framework: &Path,
    version: Option<&Path>,
    identity: &str,
    hardened: bool,
) -> Result<()> {
    if !cfg!(target_os = "macos") {
        return Err("framework signing requires macOS".into());
    }
    validate_owned(framework)?;
    let aliases = version
        .map(|version| framework_aliases(framework, version))
        .transpose()?;
    let payload = framework_payload(framework, version);
    let versions = framework.join("Versions");
    let resources = payload.join("Resources");
    let mut directories = vec![framework, &resources];
    if version.is_some() {
        directories.extend([versions.as_path(), payload.as_path()]);
    }
    for directory in directories {
        if !fs::symlink_metadata(directory)?.is_dir() {
            return Err(format!("invalid framework directory {}", directory.display()).into());
        }
    }
    let binary = framework_binary(framework, &payload)?;
    if !fs::symlink_metadata(source)?.is_file()
        || fs::symlink_metadata(&binary).is_ok_and(|metadata| !metadata.is_file())
    {
        return Err(format!("invalid framework binary {}", binary.display()).into());
    }
    let signature = payload.join("_CodeSignature/CodeResources");
    match fs::symlink_metadata(signature.parent().unwrap()) {
        Ok(metadata) if !metadata.is_dir() => {
            return Err("invalid framework signature directory".into());
        }
        Ok(_) => fs::remove_file(&signature).or_else(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                Ok(())
            } else {
                Err(error)
            }
        })?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    let bundle_parent = framework
        .ancestors()
        .nth(4)
        .ok_or("missing bundle directory")?;
    let staged = tempfile::NamedTempFile::new_in(bundle_parent)?;
    fs::copy(source, staged.path())?;
    staged.persist(&binary)?;
    #[cfg(unix)]
    for (alias, target) in aliases.into_iter().flatten() {
        match fs::read_link(&alias) {
            Ok(existing) if existing == target => continue,
            Ok(_) if is_framework_alias(&alias) => fs::remove_file(&alias)?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            _ => return Err(format!("unexpected framework alias {}", alias.display()).into()),
        }
        std::os::unix::fs::symlink(target, alias)?;
    }
    #[cfg(not(unix))]
    let _ = aliases;
    if !signing_command(identity, hardened)
        .arg(framework)
        .status()?
        .success()
    {
        return Err(format!("codesign failed for {}", framework.display()).into());
    }
    Ok(())
}

fn asset_catalog_outputs(app_icon: &str) -> [PathBuf; 3] {
    [
        "Resources/Assets.car".into(),
        Path::new("Resources").join(format!("{app_icon}.icns")),
        "Info.plist".into(),
    ]
}

#[tracing::instrument(name = "macos.compile_asset_catalog", skip_all)]
pub fn compile_asset_catalog(
    catalog: &Path,
    info_plist: &Path,
    contents: &Path,
    app_icon: &str,
    developer_dir: &Path,
    sdk: &Path,
    deployment_target: &str,
) -> Result<()> {
    if !cfg!(target_os = "macos") {
        return Err("asset catalog compilation requires macOS".into());
    }
    validate_owned(contents)?;
    validate_owned(Path::new(app_icon))?;
    let app = contents.parent().ok_or("missing application bundle")?;
    if !contents.ends_with("Contents")
        || app.extension() != Some("app".as_ref())
        || app_icon.contains(['/', '\\'])
    {
        return Err(format!(
            "invalid asset catalog output: {} ({app_icon})",
            contents.display()
        )
        .into());
    }

    let stage = tempfile::tempdir_in(app.parent().ok_or("missing bundle directory")?)?;
    let resources = stage.path().join("Resources");
    let partial = stage.path().join("IconInfo.plist");
    let plist = stage.path().join("Info.plist");
    fs::create_dir(&resources)?;
    let actool = developer_dir.join("usr/bin/actool");
    let compiled = Command::new(&actool)
        .env("DEVELOPER_DIR", developer_dir)
        .env("SDKROOT", sdk)
        .arg("--compile")
        .arg(&resources)
        .args([
            "--platform",
            "macosx",
            "--minimum-deployment-target",
            deployment_target,
            "--app-icon",
            app_icon,
        ])
        .arg("--output-partial-info-plist")
        .arg(&partial)
        .arg(catalog)
        .status()
        .map_err(|e| format!("{}: {e}", actool.display()))?;
    if !compiled.success() {
        return Err(format!("actool failed for {}", catalog.display()).into());
    }

    fs::copy(info_plist, &plist)?;
    for key in ["CFBundleIconFile", "CFBundleIconName"] {
        let value = Command::new(PLUTIL)
            .args(["-extract", key, "raw", "-o", "-"])
            .arg(&partial)
            .output()?;
        if !value.status.success() {
            return Err(format!("{}: missing {key}", partial.display()).into());
        }
        let value = std::str::from_utf8(&value.stdout)?.trim_end_matches(['\r', '\n']);
        if !Command::new(PLUTIL)
            .args(["-replace", key, "-string", value])
            .arg(&plist)
            .status()?
            .success()
        {
            return Err(format!("{}: could not set {key}", info_plist.display()).into());
        }
    }

    let outputs = asset_catalog_outputs(app_icon);
    for output in &outputs {
        if !stage.path().join(output).is_file() {
            return Err(format!("{}: missing {}", catalog.display(), output.display()).into());
        }
    }
    for output in outputs {
        fs::rename(stage.path().join(&output), contents.join(output))?;
    }
    Ok(())
}

#[tracing::instrument(name = "macos.sign", skip_all)]
pub fn sign(
    source: &Path,
    destination: &Path,
    bundle: bool,
    identity: &str,
    hardened: bool,
    entitlements: Option<&Path>,
) -> Result<()> {
    if !cfg!(target_os = "macos") {
        return Err("application signing requires macOS".into());
    }
    validate_owned(destination)?;
    let directory = destination
        .parent()
        .ok_or("missing signing output directory")?;
    let filename = destination
        .file_name()
        .ok_or("missing signing output filename")?;
    let contents = directory
        .ancestors()
        .find(|path| {
            path.ends_with("Contents")
                && path.parent().and_then(Path::extension) == Some("app".as_ref())
        })
        .ok_or("missing bundle Contents")?;
    let app = contents.parent().unwrap();
    let relative = directory.strip_prefix(contents)?;
    if (bundle && relative != Path::new("MacOS"))
        || (!bundle
            && !["MacOS", "Frameworks", "PlugIns"]
                .iter()
                .any(|dir| relative.starts_with(dir)))
    {
        return Err(format!("invalid bundle signing output: {}", destination.display()).into());
    }
    // The temporary copy must not become a resource sealed into the app.
    let stage = tempfile::tempdir_in(app.parent().ok_or("missing bundle directory")?)?;
    let staged = stage.path().join(filename);
    fs::copy(source, &staged)?;
    let mut command = signing_command(identity, hardened);
    if let Some(file) = entitlements {
        command.arg("--entitlements").arg(file);
    }
    if bundle {
        // A failed signing attempt must leave a missing output so Ninja retries.
        if let Err(error) = fs::remove_file(contents.join("_CodeSignature/CodeResources"))
            && error.kind() != std::io::ErrorKind::NotFound
        {
            return Err(error.into());
        }
        let plist = contents.join("Info.plist");
        for (key, expected) in [
            ("CFBundlePackageType", "APPL"),
            ("CFBundleExecutable", path_text(Path::new(filename))?),
        ] {
            let value = Command::new(PLUTIL)
                .args(["-extract", key, "raw", "-o", "-"])
                .arg(&plist)
                .output()?;
            if !value.status.success() || std::str::from_utf8(&value.stdout)?.trim() != expected {
                return Err(
                    format!("{}: expected {key} to be {expected:?}", plist.display()).into(),
                );
            }
        }
        fs::rename(&staged, destination)?;
        if !command.arg(app).status()?.success() {
            fs::remove_file(destination)?;
            return Err(format!("codesign failed for {}", app.display()).into());
        }
    } else {
        if !command.arg(&staged).status()?.success() {
            return Err(format!("codesign failed for {}", destination.display()).into());
        }
        fs::rename(staged, destination)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{MacOSAssetCatalog, RuntimeFile, Target};

    #[test]
    fn framework_aliases_accept_only_standard_relative_targets() {
        let root = Path::new("bin/Profile/Probe.app/Contents/Frameworks/Probe.framework");
        let current = root.join("Versions/Current");
        assert!(matches_framework_alias(&current, Path::new("A")));
        for target in ["Current", "current", "../A", "/tmp/A", "A/Foo"] {
            assert!(!matches_framework_alias(&current, Path::new(target)));
        }
        assert!(matches_framework_alias(
            &root.join("Probe"),
            Path::new("Versions/Current/Probe")
        ));
        assert!(!matches_framework_alias(
            &root.join("Probe"),
            Path::new("Versions/Current/Resources")
        ));
    }

    #[test]
    fn bundle_seals_runtime_and_link_dependencies_after_signing_nested_code() -> Result<()> {
        let mut workspace = Workspace::default();
        let mut plan = BuildPlan::default();
        for (name, kind, output) in [
            ("Probe", Kind::Executable, "Intermediate/Probe"),
            ("Library", Kind::Shared, "bin/Profile/libLibrary.dylib"),
            ("Plugin", Kind::Module, "bin/Profile/libPlugin.dylib"),
        ] {
            workspace.targets.insert(
                name.into(),
                Target {
                    kind,
                    ..Default::default()
                },
            );
            plan.actions.push(Action {
                owner: name.into(),
                operation: Operation::Link,
                description: name.into(),
                program: "clang".into(),
                arguments: Default::default(),
                inputs: vec![],
                outputs: vec![output.into()],
                implicit: vec![],
                order_only: vec![],
            });
        }
        workspace
            .targets
            .get_mut("Probe")
            .unwrap()
            .dependencies
            .private
            .push(crate::model::Dependency::Target("Library".into()));
        workspace
            .targets
            .get_mut("Library")
            .unwrap()
            .runtime_dependencies
            .push("Plugin".into());
        workspace
            .targets
            .get_mut("Plugin")
            .unwrap()
            .runtime_data
            .push(RuntimeFile {
                input: "qt/plugins/platforms/libqcocoa.dylib".into(),
                destination: "platforms/libqcocoa.dylib".into(),
                elf_runpath: None,
                relocate_apple_rpath: None,
            });
        plan.targets.insert("Probe".into(), vec![]);
        let contents = Path::new("bin/Profile/Probe.app/Contents");
        let project = tempfile::tempdir()?;
        let catalog = project.path().join("Images.xcassets");
        let icon_set = catalog.join("ProbeAppIcon.appiconset");
        fs::create_dir_all(&icon_set)?;
        let image = icon_set.join("probe.png");
        fs::write(&image, [])?;
        let mut bundle = AppleBundle {
            info_plist: Some("Info.plist".into()),
            asset_catalog: Some(MacOSAssetCatalog {
                directory: catalog.clone(),
                icon: "ProbeAppIcon".into(),
            }),
            entitlements: Some("app.entitlements".into()),
            hardened_runtime: true,
            resources: vec![RuntimeFile {
                input: "logo".into(),
                destination: "icons/logo".into(),
                elf_runpath: None,
                relocate_apple_rpath: None,
            }],
        };
        let apple = AppleTarget {
            developer_dir: "/Developer".into(),
            sdk: "/SDKs/Mac.sdk".into(),
            deployment: "15.0".to_owned().try_into()?,
            triple: "arm64-apple-macos15.0".into(),
            supported_architectures: vec![crate::toolchain::Architecture::A64],
        };
        bundle.lower(
            &mut plan,
            &workspace,
            "Probe",
            Path::new("bin/Profile"),
            Path::new("Forge"),
            "Example signing identity",
            &apple,
        )?;
        let outer = plan.actions.last().unwrap();
        assert_eq!(outer.operation, Operation::Bundle);
        assert_eq!(
            outer.outputs,
            [
                contents.join("MacOS/Probe"),
                contents.join("_CodeSignature/CodeResources")
            ]
        );
        assert_eq!(
            plan.linked_output("Probe"),
            Some(contents.join("MacOS/Probe").as_path())
        );
        for nested in [
            "Frameworks/libLibrary.dylib",
            "Frameworks/libPlugin.dylib",
            "MacOS/platforms/libqcocoa.dylib",
        ] {
            let nested = contents.join(nested);
            assert!(
                plan.actions
                    .iter()
                    .any(|action| action.operation == Operation::Sign
                        && action.outputs.contains(&nested))
            );
            assert!(outer.inputs.contains(&nested));
        }
        assert!(
            outer
                .inputs
                .contains(&contents.join("Resources/icons/logo"))
        );
        assert!(outer.inputs.contains(&PathBuf::from("app.entitlements")));
        let icon_action = plan
            .actions
            .iter()
            .find(|action| action.operation == Operation::Actool)
            .unwrap();
        for selected in [
            "--sdk=/SDKs/Mac.sdk",
            "--deployment-target=15.0",
            "--developer-dir=/Developer",
        ] {
            assert!(
                icon_action
                    .arguments
                    .iter()
                    .any(|argument| argument == selected)
            );
        }
        assert_eq!(
            icon_action.outputs,
            [
                contents.join("Resources/Assets.car"),
                contents.join("Resources/ProbeAppIcon.icns"),
                contents.join("Info.plist"),
            ]
        );
        for input in [catalog, icon_set, image, "Info.plist".into()] {
            assert!(icon_action.inputs.contains(&input));
        }
        assert!(
            icon_action
                .outputs
                .iter()
                .all(|path| outer.inputs.contains(path))
        );
        assert!(
            outer
                .arguments
                .iter()
                .any(|arg| arg == "--hardened-runtime")
        );
        bundle.resources[0].destination = "../escaped".into();
        assert!(
            bundle
                .lower(
                    &mut plan,
                    &workspace,
                    "Probe",
                    Path::new("bin/Profile"),
                    Path::new("Forge"),
                    "-",
                    &apple,
                )
                .is_err()
        );
        Ok(())
    }
}
