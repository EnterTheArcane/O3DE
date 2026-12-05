// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize, Serializer};
use serde_json::{Value, json};

use crate::Result;
use crate::model::{
    AppleBundle, CompileDefinition, Dependency, Kind, MacOSAssetCatalog, SourceOptions, Target,
    Workspace,
};
use crate::project::Resolution;

#[derive(Deserialize, Serialize)]
pub(crate) struct GemLoading {
    pub role: Option<String>,
    pub modules: Vec<String>,
}

pub(crate) struct Modules {
    pub specialization: String,
    pub monolithic: bool,
    pub project: Option<PathBuf>,
    products: Vec<(String, String)>,
    pub(crate) asset_scan_roots: BTreeMap<String, Vec<(String, PathBuf)>>,
    pub(crate) scans_assets: bool,
}

#[derive(Deserialize)]
struct Project {
    project_name: String,
}

struct RegistryObject<Key, Entry>(Vec<(Key, Entry)>);

impl<Key: Serialize, Entry: Serialize> Serialize for RegistryObject<Key, Entry> {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        serializer.collect_map(self.0.iter().map(|(key, entry)| (key, entry)))
    }
}

pub(crate) fn add_tool_registries(
    workspace: &mut Workspace,
    resolution: &Resolution,
    monolithic: bool,
    bindings: BTreeMap<String, GemLoading>,
) -> Result<()> {
    for (name, binding) in bindings {
        if binding.role.is_none() && binding.modules.is_empty() {
            continue;
        }
        if monolithic {
            return Err(format!("{name}: Gem selection requires a modular application").into());
        }
        let mut modules = Modules {
            specialization: target_leaf(&name).into(),
            monolithic: false,
            project: None,
            products: Vec::new(),
            asset_scan_roots: BTreeMap::new(),
            scans_assets: false,
        };
        modules.select(
            workspace,
            resolution,
            binding.role.as_deref(),
            &binding.modules,
        )?;
        workspace
            .targets
            .get_mut(&name)
            .unwrap()
            .runtime_dependencies
            .extend(modules.products.iter().map(|(_, product)| product.clone()));
        workspace.module_loads.insert(name, modules);
    }
    Ok(())
}

pub(crate) fn add_launchers(
    workspace: &mut Workspace,
    resolution: &Resolution,
    declared_gems: &BTreeSet<PathBuf>,
    platform: &str,
    monolithic: bool,
) -> Result<()> {
    let Some(engine) = &resolution.engine else {
        return Ok(());
    };
    let compatible = |workspace: &Workspace, name: &str| {
        workspace
            .targets
            .get(name)
            .is_some_and(|target| target.incompatibility.is_none())
    };
    if !compatible(workspace, "AZ/Launcher.Static")
        || !compatible(workspace, "Legacy/CrySystem")
        || (monolithic && resolution.project.is_none())
    {
        return Ok(());
    }
    let engine = crate::ninja::native_path(engine.clone());
    let source = engine.join("Code/LauncherUnified/LauncherProject.cpp");
    if !source.is_file() {
        return Err(format!("missing launcher source {}", source.display()).into());
    }
    let project = if let Some(project) = &resolution.project {
        let marker = project.join("project.json");
        serde_json::from_slice::<Project>(&fs::read(&marker)?)?.project_name
    } else {
        "Engine".to_owned()
    };
    if project.is_empty()
        || !project
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_-".contains(&byte))
    {
        return Err(format!("invalid launcher project name {project:?}").into());
    }
    if resolution.project.is_some() {
        workspace.unported_launcher_gems = resolution
            .launcher_code_gems
            .iter()
            .filter(|(_, path)| !declared_gems.contains(*path))
            .map(|(name, _)| name.clone())
            .collect();
    }
    for (variant, role, launcher, platform_support) in [
        (
            "GameLauncher",
            "client",
            "AZ/Launcher.Game.Static",
            "AZ/Launcher.Static",
        ),
        (
            "ServerLauncher",
            "server",
            "AZ/Launcher.Server.Static",
            "AZ/Launcher.Static",
        ),
        (
            "HeadlessServerLauncher",
            "headless_server",
            "AZ/Launcher.Server.Static",
            "AZ/Launcher.Headless.Static",
        ),
        (
            "UnifiedLauncher",
            "unified",
            "AZ/Launcher.Unified.Static",
            "AZ/Launcher.Static",
        ),
    ] {
        if !compatible(workspace, launcher) || !compatible(workspace, platform_support) {
            continue;
        }
        let name = format!("AZ/{project}.{variant}");
        let specialization = format!("{project}_{variant}");
        if workspace.targets.contains_key(&name) {
            return Err(format!("{name} conflicts with a generated project launcher").into());
        }
        let mut modules = Modules {
            specialization: specialization.clone(),
            monolithic,
            project: resolution.project.clone(),
            products: Vec::new(),
            asset_scan_roots: BTreeMap::new(),
            scans_assets: false,
        };
        if !workspace.unported_launcher_gems.is_empty() {
            workspace.module_loads.insert(name, modules);
            continue;
        }
        let mut target = Target {
            kind: if platform == "Android" {
                Kind::Module
            } else {
                Kind::Executable
            },
            sources: crate::model::ResolvedSources {
                cxx: vec![source.clone()],
                ..Default::default()
            },
            android_native_activity: platform == "Android",
            ..Target::default()
        };
        target.compile_definitions.private.extend([
            CompileDefinition::new("LY_PROJECT_NAME", Some(format!("\"{project}\"")))?,
            CompileDefinition::new("LY_CMAKE_TARGET", Some(format!("\"{specialization}\"")))?,
        ]);
        if resolution.project.is_none() {
            target
                .compile_definitions
                .private
                .push(CompileDefinition::new("O3DE_IS_GENERIC_LAUNCHER", None)?);
        }
        if platform == "Windows" {
            let subsystem = if role == "headless_server" {
                "/SUBSYSTEM:CONSOLE"
            } else {
                "/SUBSYSTEM:WINDOWS"
            };
            target.link_options.private.push(subsystem.into());
            windows_resources(&mut target, &engine, resolution.project.as_deref())?;
        } else if platform == "Mac" && role == "client" {
            target.apple_bundle = resolution
                .project
                .as_deref()
                .and_then(|root| macos_resources(root, &project));
        }
        target
            .dependencies
            .private
            .extend([platform_support, launcher].map(|name| Dependency::Target(name.into())));
        if resolution.project.is_some() {
            modules.select(workspace, resolution, Some(role), &[])?;
        }
        let products = std::iter::once("Legacy/CrySystem".to_owned())
            .chain(modules.products.iter().map(|(_, product)| product.clone()));
        if monolithic {
            target
                .dependencies
                .private
                .extend(products.map(Dependency::Target));
        } else {
            target.runtime_dependencies.extend(products);
        }
        workspace.targets.insert(name.clone(), target);
        workspace.module_loads.insert(name, modules);
    }
    Ok(())
}

impl Workspace {
    pub fn validate_launcher_selection(&self, target: Option<&str>) -> Result<()> {
        if !self.unported_launcher_gems.is_empty()
            && target.map_or(!self.module_loads.is_empty(), |name| {
                self.module_loads.contains_key(name)
            })
        {
            let name = target.unwrap_or("Project launchers");
            return Err(format!(
                "{name} requires FORGE declarations for enabled code Gems {}",
                self.unported_launcher_gems.join(", ")
            )
            .into());
        }
        Ok(())
    }
}

fn macos_resources(project: &Path, name: &str) -> Option<AppleBundle> {
    let info_plist = [
        "Resources/Platform/Mac/Info.plist",
        "Gem/Resources/Platform/Mac/Info.plist",
        "Gem/Resources/MacLauncher/Info.plist",
    ]
    .into_iter()
    .map(|path| crate::ninja::native_path(project.join(path)))
    .find(|path| path.is_file())?;
    let directory = info_plist.with_file_name("Images.xcassets");
    let icon = format!("{name}AppIcon");
    let asset_catalog = directory
        .join(format!("{icon}.appiconset"))
        .is_dir()
        .then_some(MacOSAssetCatalog { directory, icon });
    Some(AppleBundle {
        info_plist: Some(info_plist),
        asset_catalog,
        resources: Vec::new(),
        entitlements: None,
        hardened_runtime: false,
    })
}

fn windows_resources(target: &mut Target, engine: &Path, project: Option<&Path>) -> Result<()> {
    let project_file = |candidates: &[&str]| {
        project.and_then(|root| {
            candidates
                .iter()
                .map(|file| crate::ninja::native_path(root.join(file)))
                .find(|path| path.is_file())
        })
    };
    let fallback = engine.join("Code/LauncherUnified/Resources/GameSDK.ico");
    let icon = project_file(&["Gem/Resources/GameSDK.ico", "Resources/GameSDK.ico"])
        .or_else(|| fallback.is_file().then_some(fallback));
    let splash = project_file(&[
        "Resources/Splash.bmp",
        "Gem/Resources/Splash.bmp",
        "Resources/LegacyLogoLauncher.bmp",
        "Gem/Resources/LegacyLogoLauncher.bmp",
    ]);
    let mut definitions = Vec::new();
    let mut inputs = BTreeSet::new();
    for (name, path) in [
        ("LAUNCHER_ICON_PATH", icon),
        ("LAUNCHER_SPLASH_PATH", splash),
    ] {
        if let Some(path) = path {
            let tokens =
                serde_json::to_string(&crate::ninja::path_text(&path)?.replace('\\', "/"))?;
            definitions.push(CompileDefinition::new(name, Some(tokens))?);
            inputs.insert(path);
        }
    }
    if !definitions.is_empty() {
        let script = engine.join("Code/LauncherUnified/Platform/Windows/LauncherResources.rc");
        inputs.insert(
            engine.join(
                "Code/Framework/AzFramework/Platform/Windows/AzFramework/Windowing/Resources.h",
            ),
        );
        target
            .sources
            .windows_resources
            .entry(script.clone())
            .or_default()
            .extend(inputs);
        target
            .sources
            .options
            .entry(script)
            .or_default()
            .merge(&SourceOptions {
                compile_definitions: definitions,
                ..SourceOptions::default()
            });
    }
    Ok(())
}

impl Modules {
    fn select(
        &mut self,
        workspace: &Workspace,
        resolution: &Resolution,
        role: Option<&str>,
        required: &[String],
    ) -> Result<()> {
        let owners: BTreeMap<_, _> = workspace
            .gem_products
            .values()
            .flat_map(|gem| {
                gem.modules
                    .iter()
                    .map(|module| (module.as_str(), gem.name.as_str()))
            })
            .collect();
        let mut visited = BTreeSet::new();
        if let Some(role) = role {
            for directory in &resolution.ordered_gems {
                for product in workspace.products_for(directory, role) {
                    self.collect_product(workspace, &owners, product, &mut visited);
                }
                if let Some(gem) = workspace.gem_products.get(directory) {
                    for product in &gem.modules {
                        if let Some(assets) =
                            workspace.targets[product].asset_scan_gems_by_role.get(role)
                        {
                            add_asset_scan_roots(
                                &mut self.asset_scan_roots,
                                resolution,
                                product,
                                assets,
                            )?;
                        }
                    }
                }
            }
        }
        for product in required {
            if let Some(reason) = workspace
                .targets
                .get(product)
                .and_then(|target| target.incompatibility.as_deref())
            {
                return Err(format!(
                    "{}: Gem module {product} is incompatible: {reason}",
                    self.specialization
                )
                .into());
            }
            let Some((&product, _)) = owners.get_key_value(product.as_str()) else {
                return Err(format!(
                    "{}: {product} is not an available Gem module",
                    self.specialization
                )
                .into());
            };
            self.collect_product(workspace, &owners, product, &mut visited);
        }
        for (_, product) in &self.products {
            add_asset_scan_roots(
                &mut self.asset_scan_roots,
                resolution,
                product,
                &workspace.targets[product].asset_scan_gems,
            )?;
        }
        if matches!(role, Some("builder" | "tool")) {
            self.scans_assets = true;
            add_asset_scan_roots(
                &mut self.asset_scan_roots,
                resolution,
                &self.specialization,
                &resolution.asset_gems,
            )?;
        }
        Ok(())
    }

    fn collect_product<'a>(
        &mut self,
        workspace: &'a Workspace,
        owners: &BTreeMap<&str, &str>,
        product: &'a str,
        visited: &mut BTreeSet<&'a str>,
    ) {
        let Some(&gem) = owners.get(product) else {
            return;
        };
        if !visited.insert(product) {
            return;
        }
        for dependency in &workspace.targets[product].runtime_dependencies {
            self.collect_product(workspace, owners, dependency, visited);
        }
        self.products.push((gem.to_owned(), product.to_owned()));
    }

    pub fn static_header(&self) -> Result<Vec<u8>> {
        let mut header = String::from(
            "#pragma once\n#include <AzCore/std/containers/vector.h>\n\nnamespace AZ { class Module; }\n\n",
        );
        let mut factories = BTreeSet::new();
        let mut invocations = String::new();
        for (_, product) in &self.products {
            let module = target_leaf(product).replace('.', "_");
            if !module
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
            {
                return Err(format!("{product}: invalid monolithic module entry point").into());
            }
            if !factories.insert(module.clone()) {
                return Err(format!("{product}: duplicate monolithic module entry point").into());
            }
            writeln!(
                header,
                "extern \"C\" AZ::Module* CreateModuleClass_Gem_{module}();"
            )?;
            writeln!(
                invocations,
                "    modulesOut.push_back(CreateModuleClass_Gem_{module}());"
            )?;
        }
        write!(
            header,
            "\nextern \"C\" void CreateStaticModules([[maybe_unused]] AZStd::vector<AZ::Module*>& modulesOut)\n{{\n{invocations}}}\n"
        )?;
        Ok(header.into_bytes())
    }

    pub(crate) fn registry_path(&self) -> PathBuf {
        Path::new("Registry").join(format!("ModuleDependencies.{}.setreg", self.specialization))
    }

    pub fn registry<'a>(&self, output: impl Fn(&str) -> Option<&'a Path>) -> Result<Vec<u8>> {
        // The engine loads modules in registry traversal order.
        let mut entries = Vec::new();
        let mut scan_gems = BTreeSet::new();
        let loaded = self
            .products
            .iter()
            .map(|(gem, product)| (Some(gem), product));
        let scan_only = self
            .asset_scan_roots
            .keys()
            .filter(|owner| !self.products.iter().any(|(_, product)| product == *owner))
            .map(|owner| (None, owner));
        for (gem, product) in loaded.chain(scan_only) {
            for (asset, _) in self.asset_scan_roots.get(product).into_iter().flatten() {
                if scan_gems.insert(asset) {
                    let alias = format!("{asset}.Builders");
                    if !self
                        .products
                        .iter()
                        .any(|(owner, target)| owner == asset && target_leaf(target) == alias)
                    {
                        entries.push((asset.as_str(), alias, json!({})));
                    }
                }
            }
            if let Some(gem) = gem {
                let filename = output(product)
                    .and_then(Path::file_name)
                    .and_then(|path| path.to_str())
                    .ok_or_else(|| format!("{product}: expected a loadable Gem module"))?;
                entries.push((
                    gem.as_str(),
                    target_leaf(product).to_owned(),
                    json!({ "Modules": [filename] }),
                ));
            }
        }
        let mut gems = Vec::<(&str, Vec<(String, Value)>)>::new();
        for (gem, leaf, data) in entries {
            let index = gems
                .iter()
                .position(|(name, _)| *name == gem)
                .unwrap_or_else(|| {
                    let index = gems.len();
                    gems.push((gem, Vec::new()));
                    index
                });
            let targets = &mut gems[index].1;
            if targets.iter().any(|(name, _)| *name == leaf) {
                return Err(format!("{gem}: duplicate Gem registry target {leaf}").into());
            }
            targets.push((leaf, data));
        }
        let gems = RegistryObject(
            gems.into_iter()
                .map(|(name, targets)| {
                    (
                        name,
                        RegistryObject(vec![("Targets", RegistryObject(targets))]),
                    )
                })
                .collect(),
        );
        let document = RegistryObject(vec![("O3DE", RegistryObject(vec![("Gems", gems)]))]);
        let mut contents = serde_json::to_vec_pretty(&document)?;
        contents.push(b'\n');
        Ok(contents)
    }
}

fn target_leaf(target: &str) -> &str {
    target.rsplit('/').next().unwrap()
}

fn add_asset_scan_roots(
    scan_roots: &mut BTreeMap<String, Vec<(String, PathBuf)>>,
    resolution: &Resolution,
    product: &str,
    assets: &[String],
) -> Result<()> {
    for asset in assets {
        let directory = resolution
            .enabled_gems
            .get(asset)
            .ok_or_else(|| format!("{product}: asset scan requires enabled Gem {asset}"))?;
        scan_roots
            .entry(product.to_owned())
            .or_default()
            .push((asset.clone(), directory.clone()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_uses_linked_filenames_and_static_factories_follow_dependency_order() -> Result<()> {
        let modules = Modules {
            specialization: "Project_GameLauncher".into(),
            monolithic: true,
            project: None,
            asset_scan_roots: BTreeMap::new(),
            scans_assets: false,
            products: vec![
                ("SharedGem".into(), "Gem/Common.Runtime".into()),
                ("GameGem".into(), "Gem/Game".into()),
            ],
        };
        let registry = String::from_utf8(modules.registry(|name| match name {
            "Gem/Common.Runtime" => Some(Path::new("bin/Profile/libCommonOverride.so")),
            "Gem/Game" => Some(Path::new("bin/Profile/libGame.so")),
            _ => None,
        })?)?;
        assert!(registry.find("\"SharedGem\"").unwrap() < registry.find("\"GameGem\"").unwrap());
        let registry: Value = serde_json::from_str(&registry)?;
        assert_eq!(
            registry["O3DE"]["Gems"]["SharedGem"]["Targets"]["Common.Runtime"]["Modules"][0],
            "libCommonOverride.so"
        );
        let header = String::from_utf8(modules.static_header()?)?;
        let dependency =
            header.find("modulesOut.push_back(CreateModuleClass_Gem_Common_Runtime())");
        let dependent = header.find("modulesOut.push_back(CreateModuleClass_Gem_Game())");
        assert!(matches!((dependency, dependent), (Some(before), Some(after)) if before < after));
        Ok(())
    }
}
