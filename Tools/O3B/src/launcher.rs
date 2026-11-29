// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize, Serializer};
use serde_json::{Value, json};

use crate::Result;
use crate::model::{CompileDefinition, Kind, Role, SourceOptions, Target, Workspace};
use crate::project::Resolution;

pub(crate) struct Modules {
    pub specialization: String,
    pub monolithic: bool,
    pub project: Option<PathBuf>,
    products: Vec<(String, String)>,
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
    if !workspace.targets.contains_key("AZ/Launcher.Static")
        || !workspace.targets.contains_key("Legacy/CrySystem")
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
        "O3DE".to_owned()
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
            Role::Client,
            "AZ/Launcher.Game.Static",
            "AZ/Launcher.Static",
        ),
        (
            "ServerLauncher",
            Role::Server,
            "AZ/Launcher.Server.Static",
            "AZ/Launcher.Static",
        ),
        (
            "HeadlessServerLauncher",
            Role::HeadlessServer,
            "AZ/Launcher.Server.Static",
            "AZ/Launcher.Headless.Static",
        ),
        (
            "UnifiedLauncher",
            Role::Unified,
            "AZ/Launcher.Unified.Static",
            "AZ/Launcher.Static",
        ),
    ] {
        if !workspace.targets.contains_key(launcher)
            || !workspace.targets.contains_key(platform_support)
        {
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
        };
        if !workspace.unported_launcher_gems.is_empty() {
            workspace.launchers.insert(name, modules);
            continue;
        }
        let mut target = Target {
            kind: Kind::Executable,
            sources: vec![source.clone()],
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
            let subsystem = if role == Role::HeadlessServer {
                "/SUBSYSTEM:CONSOLE"
            } else {
                "/SUBSYSTEM:WINDOWS"
            };
            target.link_options.private.push(subsystem.into());
            windows_resources(&mut target, &engine, resolution.project.as_deref())?;
        }
        target
            .dependencies
            .private
            .extend([platform_support.into(), launcher.into()]);
        if resolution.project.is_some() {
            for directory in &resolution.ordered_gems {
                for product in workspace.products_for(directory, role) {
                    let gem = workspace.gem_products[directory].name.clone();
                    modules.products.push((gem, product.clone()));
                }
            }
        }
        let link_products = if monolithic {
            &mut target.dependencies.private
        } else {
            &mut target.runtime_dependencies
        };
        link_products.push("Legacy/CrySystem".into());
        link_products.extend(modules.products.iter().map(|(_, product)| product.clone()));
        workspace.targets.insert(name.clone(), target);
        workspace.launchers.insert(name, modules);
    }
    Ok(())
}

impl Workspace {
    pub fn validate_launcher_selection(&self, target: Option<&str>) -> Result<()> {
        if !self.unported_launcher_gems.is_empty()
            && target.map_or(!self.launchers.is_empty(), |name| {
                self.launchers.contains_key(name)
            })
        {
            let name = target.unwrap_or("Project launchers");
            return Err(format!(
                "{name} requires O3B declarations for enabled code Gems {}",
                self.unported_launcher_gems.join(", ")
            )
            .into());
        }
        Ok(())
    }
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
    for (name, path) in [("O3B_LAUNCHER_ICON", icon), ("O3B_LAUNCHER_SPLASH", splash)] {
        if let Some(path) = path {
            let tokens =
                serde_json::to_string(&crate::ninja::path_text(&path)?.replace('\\', "/"))?;
            definitions.push(CompileDefinition::new(name, Some(tokens))?);
            target.windows_resource_inputs.push(path);
        }
    }
    if !definitions.is_empty() {
        let script = engine.join("Code/LauncherUnified/Platform/Windows/LauncherResources.rc");
        target.sources.push(script.clone());
        target.windows_resource_inputs.push(
            engine.join(
                "Code/Framework/AzFramework/Platform/Windows/AzFramework/Windowing/Resources.h",
            ),
        );
        target.source_options.push(SourceOptions {
            files: vec![script.into()],
            compile_definitions: definitions,
            ..SourceOptions::default()
        });
    }
    Ok(())
}

impl Modules {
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

    pub fn registry<'a>(&self, output: impl Fn(&str) -> Option<&'a Path>) -> Result<Vec<u8>> {
        // The engine loads modules in registry traversal order.
        let mut gems = Vec::<(&str, Vec<(&str, Value)>)>::new();
        for (gem, product) in &self.products {
            let filename = output(product)
                .and_then(Path::file_name)
                .and_then(|path| path.to_str())
                .ok_or_else(|| format!("{product}: expected a loadable Gem module"))?;
            let index = gems
                .iter()
                .position(|(name, _)| *name == gem)
                .unwrap_or_else(|| {
                    let index = gems.len();
                    gems.push((gem, Vec::new()));
                    index
                });
            let targets = &mut gems[index].1;
            let leaf = target_leaf(product);
            if targets.iter().any(|(name, _)| *name == leaf) {
                return Err(format!("{gem}: duplicate Gem registry target {product}").into());
            }
            targets.push((leaf, json!({ "Modules": [filename] })));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_uses_linked_filenames_and_static_factories_follow_dependency_order() -> Result<()> {
        let modules = Modules {
            specialization: "Project_GameLauncher".into(),
            monolithic: true,
            project: None,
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
