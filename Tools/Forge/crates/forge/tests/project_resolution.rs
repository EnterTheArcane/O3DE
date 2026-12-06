// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use forge::Result;
use serde_json::{Value, json};

fn descriptor(root: &Path, file: &str, value: Value) -> Result<()> {
    fs::create_dir_all(root)?;
    if matches!(file, "engine.json" | "project.json") {
        fs::write(root.join(".forgeconfig"), "")?;
    }
    Ok(fs::write(root.join(file), serde_json::to_vec(&value)?)?)
}

fn library(root: &Path, name: &str) -> Result<()> {
    Ok(fs::write(
        root.join("FORGE"),
        format!(
            "lib = new Library {{ namespace = \"AZ\"; name = \"{name}\"; linkage = Linkage.INTERFACE }}\n"
        ),
    )?)
}

fn targets(root: &Path, home: &Path, args: &[&str]) -> Result<Output> {
    Ok(Command::new(env!("CARGO_BIN_EXE_Forge"))
        .current_dir(root)
        .env("USERPROFILE", home)
        .env("HOME", home)
        .arg("targets")
        .args(args)
        .output()?)
}

#[test]
fn a_gem_uses_its_local_restricted_tree_unless_an_ancestor_names_a_registration() -> Result<()> {
    let fixture = tempfile::tempdir()?;
    let engine = fixture.path().join("Engine");
    let gem = engine.join("Gems/Example");
    let registered = fixture.path().join("Registered");
    descriptor(&gem, "gem.json", json!({"gem_name":"Example"}))?;
    descriptor(
        &registered,
        "restricted.json",
        json!({"restricted_name":"FixturePAL"}),
    )?;
    descriptor(
        &fixture.path().join(".o3de"),
        "o3de_manifest.json",
        json!({"restricted":[registered]}),
    )?;
    fs::write(
        gem.join("FORGE"),
        r#"
first = new Library {
    name = "First"
    linkage = Linkage.INTERFACE
}

second = new Library {
    name = "Second"
    linkage = Linkage.INTERFACE
}
"#,
    )?;
    for (directory, name) in [
        (gem.join("restricted/ExampleConsole"), "First"),
        (registered.join("ExampleConsole/Gems/Example"), "Second"),
    ] {
        fs::create_dir_all(&directory)?;
        fs::write(
            directory.join("FORGE"),
            format!(
                r#"extension = new TargetExtension {{
    name = "{name}"

    compatibility {{
        requires {{
            false
        }}
    }}
}}
"#
            ),
        )?;
    }
    for (config, expected) in [
        (json!({"engine_name":"Engine"}), "Second"),
        (
            json!({"engine_name":"Engine","restricted":"FixturePAL"}),
            "First",
        ),
    ] {
        descriptor(&engine, "engine.json", config)?;
        let result = targets(&engine, fixture.path(), &["--platform", "ExampleConsole"])?;
        assert!(result.status.success(), "{result:?}");
        assert_eq!(String::from_utf8(result.stdout)?.trim(), expected);
    }
    Ok(())
}

#[test]
fn discovers_instantiated_targets_without_loading_template_sources() -> Result<()> {
    let fixture = tempfile::tempdir()?;
    let project = fixture.path().join("Project");
    let template = project.join("Templates/AddTests");
    descriptor(&project, "project.json", json!({"project_name": "Demo"}))?;
    descriptor(
        &template,
        "template.json",
        json!({"template_name": "AddTests"}),
    )?;
    let source = template.join("Template/Gem/Tests");
    fs::create_dir_all(&source)?;
    library(&source, "${Name}.Tests")?;
    let instantiated = project.join("Gem/Tests");
    fs::create_dir_all(&instantiated)?;
    library(&instantiated, "Demo.Tests")?;

    let output = targets(&project, fixture.path(), &[])?;
    assert!(output.status.success(), "{output:?}");
    assert_eq!(String::from_utf8(output.stdout)?.trim(), "AZ/Demo.Tests");
    Ok(())
}

#[test]
fn targetless_code_gem_requires_an_explicit_gem_root_definition() -> Result<()> {
    let fixture = tempfile::tempdir()?;
    let engine = fixture.path().join("Engine");
    let project = fixture.path().join("Project");
    let home = fixture.path().join("home");
    descriptor(&engine, "engine.json", json!({"engine_name": "Engine"}))?;
    descriptor(
        &project,
        "project.json",
        json!({"project_name": "Demo", "gem_names": ["Targetless"], "external_subdirectories": ["Targetless"]}),
    )?;
    let gem = project.join("Targetless");
    descriptor(
        &gem,
        "gem.json",
        json!({"gem_name": "Targetless", "type": "Code"}),
    )?;
    fs::create_dir_all(gem.join("Code"))?;
    fs::write(gem.join("Code/FORGE"), "// No targets in this directory.\n")?;
    fs::write(
        engine.join("FORGE"),
        r#"
launcher = new Library { name = "Launcher.Static"; namespace = "AZ"; linkage = Linkage.INTERFACE }
game = new Library { name = "Launcher.Game.Static"; namespace = "AZ"; linkage = Linkage.INTERFACE }
cry = new Library { name = "CrySystem"; namespace = "Legacy"; linkage = Linkage.INTERFACE }
"#,
    )?;
    let launcher = engine.join("Code/LauncherUnified/LauncherProject.cpp");
    fs::create_dir_all(launcher.parent().unwrap())?;
    fs::write(launcher, "")?;
    let check = || {
        Command::new(env!("CARGO_BIN_EXE_Forge"))
            .current_dir(&engine)
            .env("USERPROFILE", &home)
            .env("HOME", &home)
            .arg("check")
            .arg("--project")
            .arg(&project)
            .args(["--target", "AZ/Demo.GameLauncher"])
            .output()
    };
    let missing = check()?;
    assert!(!missing.status.success());
    assert!(String::from_utf8(missing.stderr)?.contains("enabled code Gems Targetless"));
    fs::write(
        gem.join("FORGE"),
        "// This Gem has no targets on this platform.\n",
    )?;
    let available = check()?;
    assert!(available.status.success(), "{available:?}");
    Ok(())
}

#[test]
fn engine_build_number_follows_the_descriptor_and_install_override() -> Result<()> {
    let fixture = tempfile::tempdir()?;
    let root = fixture.path();
    fs::write(
        root.join("FORGE"),
        r#"lib = new Library { name = "Version\(build.engine_build_version)"; linkage = Linkage.INTERFACE }"#,
    )?;
    for (number, override_value, expected) in [
        (None, None, "Version0"),
        (Some(27), None, "Version27"),
        (Some(28), None, "Version28"),
        (Some(28), Some("42"), "Version42"),
    ] {
        let mut engine = json!({"engine_name":"TestEngine"});
        if let Some(number) = number {
            engine["build"] = json!(number);
        }
        descriptor(root, "engine.json", engine)?;
        let mut command = Command::new(env!("CARGO_BIN_EXE_Forge"));
        command
            .current_dir(root)
            .env("USERPROFILE", root)
            .env("HOME", root)
            .env_remove("O3DE_INSTALL_BUILD_VERSION");
        if let Some(value) = override_value {
            command.env("O3DE_INSTALL_BUILD_VERSION", value);
        }
        let output = command.arg("targets").output()?;
        assert!(output.status.success(), "{output:?}");
        assert_eq!(String::from_utf8(output.stdout)?.trim(), expected);
    }
    Ok(())
}

#[test]
fn registered_project_selects_compatible_transitive_gems_and_engine() -> Result<()> {
    let fixture = tempfile::tempdir()?;
    let root = fixture.path();
    let engine = root.join("Engine");
    let project = root.join("Project Files");
    let home = root.join("home");
    let external = root.join("External");
    descriptor(
        &engine,
        "engine.json",
        json!({
            "engine_name": "Engine", "version": "2.1", "api_versions": {"physics": "2.2"},
            "external_subdirectories": ["Older", "Newer", "Disabled"]
        }),
    )?;
    fs::write(
        engine.join("FORGE"),
        r#"lib = new Library { namespace = "AZ"; name = "Engine"; linkage = Linkage.INTERFACE; dependencies { interface { "AZ/Disabled.API" } } }"#,
    )?;
    descriptor(
        &engine.join("Disabled"),
        "gem.json",
        json!({"gem_name":"Disabled"}),
    )?;
    library(&engine.join("Disabled"), "Disabled.API")?;
    let unused = root.join("UserGem");
    descriptor(&unused, "gem.json", json!({"gem_name":"UserGem"}))?;
    library(&unused, "UserGem")?;
    for (dir, ver, needed) in [
        ("Older", "1.5", "Backend~=2.0"),
        ("Newer", "2.4", "Backend>=3"),
    ] {
        let path = engine.join(dir);
        descriptor(
            &path,
            "gem.json",
            json!({"gem_name":"Feature","version":ver,"dependencies":[needed]}),
        )?;
        library(&path, dir)?;
    }
    descriptor(
        &external,
        "gem.json",
        json!({
            "gem_name":"RealBackend", "gem_alt_name":"Backend", "version":"2.2.1",
            "compatible_engines":["Other"], "engine_api_dependencies":["physics>=2"]
        }),
    )?;
    library(&external, "Backend")?;
    descriptor(
        &project,
        "project.json",
        json!({
            "project_name":"Demo", "engine":"Engine>=2.0",
            "gem_names":[{"name":"MissingOptional","optional":true}]
        }),
    )?;
    fs::create_dir_all(project.join("Gem/Code"))?;
    fs::write(
        project.join("Gem/Code/enabled_gems.cmake"),
        "set(ENABLED_GEMS\n  \"Feature>=1\"\n)\n",
    )?;
    descriptor(
        &home.join(".o3de"),
        "o3de_manifest.json",
        json!({
            "engines":[{"path":engine}], "projects":[project], "external_subdirectories":[external, unused]
        }),
    )?;
    for (directory, args) in [(&engine, &["--project", "Demo"][..]), (&project, &[][..])] {
        let output = targets(directory, &home, args)?;
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let list = String::from_utf8(output.stdout)?;
        for name in ["AZ/Engine", "AZ/Older", "AZ/Backend", "AZ/Disabled.API"] {
            assert!(list.lines().any(|line| line == name), "{list}");
        }
        for name in ["AZ/Newer", "AZ/UserGem"] {
            assert!(!list.lines().any(|line| line == name), "{list}");
        }
    }
    descriptor(
        &project,
        "project.json",
        json!({"project_name":"Demo","engine":"Engine","gem_names":["Feature>=2"]}),
    )?;
    fs::remove_file(project.join("Gem/Code/enabled_gems.cmake"))?;
    let failed = targets(&project, &home, &[])?;
    assert!(!failed.status.success());
    let diagnostic = String::from_utf8_lossy(&failed.stderr);
    assert!(
        diagnostic.contains("Feature requires Backend>=3"),
        "{diagnostic}"
    );
    Ok(())
}

#[test]
fn launcher_registers_and_installs_transitive_gem_modules_in_dependency_order() -> Result<()> {
    let fixture = tempfile::tempdir()?;
    let engine = fixture.path().join("Engine");
    let project = fixture.path().join("Project");
    let home = fixture.path().join("home");
    descriptor(
        &engine,
        "engine.json",
        json!({"engine_name":"Engine", "external_subdirectories":["Leaf","Bridge","Game","Builder","Art","BuilderArt"]}),
    )?;
    descriptor(
        &project,
        "project.json",
        json!({"project_name":"Demo","gem_names":["Game", "Builder"]}),
    )?;
    fs::write(
        engine.join("FORGE"),
        r#"
launcher = new Library { name = "Launcher.Static"; namespace = "AZ"; linkage = Linkage.INTERFACE }
game = new Library { name = "Launcher.Game.Static"; namespace = "AZ"; linkage = Linkage.INTERFACE }
cry = new Library { name = "CrySystem"; namespace = "Legacy"; linkage = Linkage.INTERFACE }
payload = new Library { name = "Payload"; linkage = Linkage.MODULE; sources {
        new {
            files {
                "payload.cpp"
            }
        }
    } }
tool = new Application {
    name = "FixtureBuilder"
    compatibility {
        monolithic = false
    }
    output_subdirectory = "Tools"

    sources {
        new {
            files {
                "tool.cpp"
            }
        }
    }
}

tool_gem_loading = new GemLoading {
    application = tool
    role = "custom_builder"
}

asset_tool = new Application {
    name = "FixtureAssetTool"

    compatibility {
        monolithic = false
    }

    sources {
        new {
            files {
                "tool.cpp"
            }
        }
    }
}

asset_tool_gem_loading = new GemLoading {
    application = asset_tool
    role = TOOL
}

standalone = new Application {
    name = "FixtureStandalone"
    compatibility {
        monolithic = false
    }

    sources {
        new {
            files {
                "tool.cpp"
            }
        }
    }
}

standalone_gem_loading = new GemLoading {
    application = standalone

    modules {
        "Gem/Bridge.Runtime"
    }
}
"#,
    )?;
    fs::write(engine.join("tool.cpp"), "int main() {}\n")?;
    let module_source = r#"
#ifdef _WIN32
__declspec(dllexport)
#endif
void fixture_module() {}
"#;
    fs::write(engine.join("payload.cpp"), module_source)?;
    for name in ["Art", "BuilderArt"] {
        let art = engine.join(name);
        descriptor(
            &art,
            "gem.json",
            json!({"gem_name":name,"version":"1.0.0","type":"Asset"}),
        )?;
        fs::create_dir_all(art.join("Assets"))?;
        fs::write(art.join("Assets/fixture.txt"), "asset scan fixture")?;
    }
    let launchers = engine.join("Code/LauncherUnified");
    fs::create_dir_all(&launchers)?;
    fs::write(
        launchers.join("LauncherProject.cpp"),
        r#"
#ifdef _WIN32
extern "C" int __stdcall WinMain(void*, void*, char*, int)
#else
int main()
#endif
{ return 0; }
"#,
    )?;
    for (name, dependencies, settings, registration) in [
        (
            "Leaf",
            json!([]),
            r#"output_name = "RenamedLeaf""#,
            "modules { runtime }",
        ),
        (
            "Bridge",
            json!(["Leaf"]),
            r#"runtime_dependencies { "Gem/Leaf.Runtime" }"#,
            "modules { runtime }",
        ),
        (
            "Game",
            json!(["Bridge", "BuilderArt"]),
            r#"
    runtime_dependencies { "Gem/Bridge.Runtime"; "Payload"; "Gem/Leaf.Runtime" }
    asset_scan_gems_by_role {
        ["custom_builder"] {
            "BuilderArt"
        }
    }
"#,
            "modules { [runtime] { roles { CLIENT } } }",
        ),
        (
            "Builder",
            json!(["Bridge", "Art"]),
            r#"runtime_dependencies { "Gem/Bridge.Runtime" }; asset_scan_gems { "Art" }"#,
            r#"modules { [runtime] { roles { BUILDER; "custom_builder" } } }"#,
        ),
    ] {
        let directory = engine.join(name);
        descriptor(
            &directory,
            "gem.json",
            json!({"gem_name":name,"version":"1.0.0","dependencies":dependencies}),
        )?;
        fs::create_dir_all(directory.join("Registry"))?;
        fs::write(directory.join("Registry/module.setreg"), "{}")?;
        fs::write(
            directory.join("FORGE"),
            format!(
                r#"
runtime = new Library {{
    name = "{name}.Runtime"
    namespace = "Gem"
    sources {{
        new {{
            files {{
                "module.cpp"
            }}
        }}
    }}
    {settings}
}}

gem = new Gem {{
    name = "{name}"
    {registration}
}}
"#
            ),
        )?;
        fs::write(directory.join("module.cpp"), module_source)?;
    }
    let select = |operation: &str, target: &str| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_Forge"));
        cmd.current_dir(&engine)
            .env("USERPROFILE", &home)
            .env("HOME", &home)
            .arg(operation)
            .arg("--project")
            .arg(&project)
            .args(["--offline", "--target", target]);
        cmd
    };
    let stage = fixture.path().join("Installed");
    let result = select("install", "AZ/Demo.GameLauncher")
        .arg("--output")
        .arg(&stage)
        .output()?;
    assert!(result.status.success(), "{result:?}");
    let registry = fs::read_to_string(
        stage.join("Project/bin/Profile/Registry/ModuleDependencies.Demo_GameLauncher.setreg"),
    )?;
    let gems = &serde_json::from_str::<Value>(&registry)?["O3DE"]["Gems"];
    let mut previous = None;
    for (gem, binary) in [
        ("Leaf", "RenamedLeaf"),
        ("Bridge", "Bridge.Runtime"),
        ("Game", "Game.Runtime"),
    ] {
        let module = &gems[gem]["Targets"][format!("{gem}.Runtime")]["Modules"][0];
        let filename = format!(
            "{}{binary}{}",
            std::env::consts::DLL_PREFIX,
            std::env::consts::DLL_SUFFIX
        );
        assert_eq!(module.as_str(), Some(filename.as_str()), "{registry}");
        assert!(stage.join("Project/bin/Profile").join(filename).is_file());
        assert!(stage.join("Gems").join(gem).join("gem.json").is_file());
        assert!(
            stage
                .join("Gems")
                .join(gem)
                .join("Registry/module.setreg")
                .is_file()
        );
        let position = registry.find(&format!("\"{gem}\"")).unwrap();
        assert!(previous.is_none_or(|before| before < position));
        previous = Some(position);
    }
    assert_eq!(gems.as_object().unwrap().len(), 3);
    assert!(
        stage
            .join("Project/bin/Profile")
            .join(format!(
                "{}Payload{}",
                std::env::consts::DLL_PREFIX,
                std::env::consts::DLL_SUFFIX
            ))
            .is_file()
    );
    let tool_stage = fixture.path().join("Tool");
    let result = select("install", "FixtureBuilder")
        .arg("--output")
        .arg(&tool_stage)
        .output()?;
    assert!(result.status.success(), "{result:?}");
    let registry = fs::read_to_string(
        tool_stage.join("bin/Profile/Tools/Registry/ModuleDependencies.FixtureBuilder.setreg"),
    )?;
    let gems = &serde_json::from_str::<Value>(&registry)?["O3DE"]["Gems"];
    assert_eq!(gems.as_object().unwrap().len(), 5);
    assert!(registry.find("\"Art\"").unwrap() < registry.find("\"Builder\"").unwrap());
    let installed_engine: Value =
        serde_json::from_slice(&fs::read(tool_stage.join("engine.json"))?)?;
    for name in ["Art", "BuilderArt"] {
        assert_eq!(gems[name]["Targets"][format!("{name}.Builders")], json!({}));
        let asset_root = format!("Gems/{name}");
        assert!(tool_stage.join(&asset_root).join("gem.json").is_file());
        assert!(
            installed_engine["external_subdirectories"]
                .as_array()
                .unwrap()
                .contains(&json!(asset_root))
        );
        assert_eq!(
            fs::read_to_string(tool_stage.join(&asset_root).join("Assets/fixture.txt"))?,
            "asset scan fixture"
        );
        assert!(!stage.join(asset_root).exists());
    }
    assert!(gems.get("Game").is_none(), "{registry}");
    let mut previous = None;
    for (gem, binary) in [
        ("Leaf", "RenamedLeaf"),
        ("Bridge", "Bridge.Runtime"),
        ("Builder", "Builder.Runtime"),
    ] {
        let filename = format!(
            "{}{binary}{}",
            std::env::consts::DLL_PREFIX,
            std::env::consts::DLL_SUFFIX
        );
        assert_eq!(
            gems[gem]["Targets"][format!("{gem}.Runtime")]["Modules"][0],
            filename
        );
        assert!(tool_stage.join("bin/Profile").join(filename).is_file());
        let position = registry.find(&format!("\"{gem}\"")).unwrap();
        assert!(previous.is_none_or(|before| before < position));
        previous = Some(position);
    }
    let standalone_stage = fixture.path().join("Standalone");
    let result = select("install", "FixtureStandalone")
        .arg("--output")
        .arg(&standalone_stage)
        .output()?;
    assert!(result.status.success(), "{result:?}");
    let registry = fs::read_to_string(
        standalone_stage.join("bin/Profile/Registry/ModuleDependencies.FixtureStandalone.setreg"),
    )?;
    let gems = &serde_json::from_str::<Value>(&registry)?["O3DE"]["Gems"];
    assert_eq!(gems.as_object().unwrap().len(), 2, "{registry}");
    assert!(registry.find("\"Leaf\"").unwrap() < registry.find("\"Bridge\"").unwrap());
    let leaf = format!(
        "{}RenamedLeaf{}",
        std::env::consts::DLL_PREFIX,
        std::env::consts::DLL_SUFFIX
    );
    assert_eq!(gems["Leaf"]["Targets"]["Leaf.Runtime"]["Modules"][0], leaf);
    assert!(standalone_stage.join("bin/Profile").join(leaf).is_file());

    let assets_stage = fixture.path().join("AssetTool");
    let result = select("install", "FixtureAssetTool")
        .arg("--output")
        .arg(&assets_stage)
        .output()?;
    assert!(result.status.success(), "{result:?}");
    let registry: Value = serde_json::from_slice(&fs::read(
        assets_stage.join("bin/Profile/Registry/ModuleDependencies.FixtureAssetTool.setreg"),
    )?)?;
    let gems = &registry["O3DE"]["Gems"];
    assert_eq!(gems.as_object().map(|gems| gems.len()), Some(2));
    let installed_engine: Value =
        serde_json::from_slice(&fs::read(assets_stage.join("engine.json"))?)?;
    assert_eq!(
        installed_engine["external_subdirectories"],
        json!(["Art", "BuilderArt"])
    );
    for name in ["Art", "BuilderArt"] {
        assert_eq!(gems[name]["Targets"][format!("{name}.Builders")], json!({}));
        assert_eq!(
            fs::read_to_string(assets_stage.join(name).join("Assets/fixture.txt"))?,
            "asset scan fixture"
        );
    }

    let result = select("configure", "AZ/Demo.GameLauncher")
        .arg("--monolithic")
        .output()?;
    assert!(result.status.success(), "{result:?}");
    let build = glob::Pattern::escape(engine.to_str().unwrap());
    let header = glob::glob(&format!(
        "{build}/Build/Native/*/*Monolithic/Generated/*/StaticModules.inl"
    ))?
    .next()
    .ok_or("missing monolithic module list")??;
    let header = fs::read_to_string(header)?;
    let calls: Vec<_> = header
        .lines()
        .filter(|line| line.contains("modulesOut.push_back("))
        .map(str::trim)
        .collect();
    assert_eq!(
        calls,
        [
            "modulesOut.push_back(CreateModuleClass_Gem_Leaf_Runtime());",
            "modulesOut.push_back(CreateModuleClass_Gem_Bridge_Runtime());",
            "modulesOut.push_back(CreateModuleClass_Gem_Game_Runtime());",
        ]
    );
    Ok(())
}
