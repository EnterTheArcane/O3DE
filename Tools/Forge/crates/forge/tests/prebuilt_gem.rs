// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use forge::Result;

fn run(root: &Path, arguments: &[&str]) -> Result<()> {
    let output = Command::new(env!("CARGO_BIN_EXE_Forge"))
        .current_dir(root)
        .arg(arguments[0])
        .arg("--offline")
        .args(&arguments[1..])
        .output()?;
    assert!(output.status.success(), "{arguments:?}: {output:?}");
    Ok(())
}

fn product(root: &Path, pattern: &str) -> Result<PathBuf> {
    let pattern = format!(
        "{}/Build/Native/{pattern}",
        glob::Pattern::escape(root.to_str().unwrap())
    );
    Ok(glob::glob(&pattern)?
        .next()
        .ok_or(format!("missing {pattern}"))??)
}

#[test]
fn supplied_module_is_staged_and_monolithic_launcher_calls_the_supplied_factory() -> Result<()> {
    let fixture = tempfile::tempdir()?;
    let producer = fixture.path().join("Producer");
    let project = fixture.path().join("Demo");
    let engine = fixture.path().join("Engine");
    let gem = project.join("Supplied");
    let platform = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => "Windows",
        ("linux", "x86_64") => "Linux",
        ("macos", "aarch64") => "Mac",
        _ => return Ok(()),
    };
    let module_name = format!(
        "{}Supplied{}",
        std::env::consts::DLL_PREFIX,
        std::env::consts::DLL_SUFFIX
    );
    let archive_name = if cfg!(windows) {
        "Supplied.lib"
    } else {
        "libSupplied.a"
    };
    fs::create_dir_all(&producer)?;
    fs::write(producer.join(".forgeconfig"), "")?;
    fs::write(
        producer.join("project.json"),
        r#"{"project_name":"Producer"}"#,
    )?;
    fs::write(
        producer.join("FORGE"),
        r#"
dynamic = new Library { name = "Dynamic"; linkage = Linkage.MODULE; sources {
        new {
            files {
                "module.cpp"
            }
        }
    } }
archive = new Library { name = "Archive"; linkage = Linkage.STATIC; sources {
        new {
            files {
                "module.cpp"
            }
        }
    } }
"#,
    )?;
    fs::write(
        producer.join("module.cpp"),
        r#"
#include <fstream>
namespace AZ { class Module {}; }
extern "C"
#ifdef _WIN32
__declspec(dllexport)
#endif
AZ::Module* CreateModuleClass_Gem_Supplied()
{
    std::ofstream marker{"factory-called"};
    static AZ::Module module;
    return &module;
}
"#,
    )?;
    run(&producer, &["build"])?;
    let binary = product(
        &producer,
        &format!(
            "*/*/bin/Profile/{}Dynamic{}",
            std::env::consts::DLL_PREFIX,
            std::env::consts::DLL_SUFFIX
        ),
    )?;
    let archive = product(
        &producer,
        &format!(
            "*/*/Intermediate/*/{}",
            archive_name.replace("Supplied", "Archive")
        ),
    )?;

    let module_dir = gem.join(format!("bin/{platform}/Default/release"));
    let archive_dir = gem.join(format!("lib/{platform}/Monolithic/release"));
    fs::create_dir_all(&module_dir)?;
    fs::create_dir_all(&archive_dir)?;
    fs::copy(&binary, module_dir.join(&module_name))?;
    fs::copy(archive, archive_dir.join(archive_name))?;
    fs::create_dir_all(gem.join("Code/Include/Supplied"))?;
    fs::write(gem.join("Code/Include/Supplied/SuppliedInterface.h"), "")?;
    fs::write(
        gem.join("gem.json"),
        r#"{"gem_name":"Supplied","type":"Code"}"#,
    )?;
    fs::write(
        gem.join("FORGE"),
        include_str!("../../../../../Templates/PrebuiltGem/Template/FORGE")
            .replace("${Name}", "Supplied"),
    )?;
    fs::write(project.join(".forgeconfig"), "")?;
    fs::write(
        project.join("project.json"),
        r#"{"project_name":"Demo","external_subdirectories":["Supplied"],"gem_names":["Supplied"]}"#,
    )?;
    fs::create_dir_all(engine.join("Code/LauncherUnified"))?;
    fs::create_dir_all(engine.join("Include/AzCore/std/containers"))?;
    fs::write(
        engine.join("Include/AzCore/std/containers/vector.h"),
        "#include <vector>\nnamespace AZStd { using std::vector; }\n",
    )?;
    fs::write(engine.join(".forgeconfig"), "")?;
    fs::write(engine.join("engine.json"), r#"{"engine_name":"Engine"}"#)?;
    fs::write(
        engine.join("FORGE"),
        r#"
launcher = new Library { name = "Launcher.Static"; namespace = "AZ"; linkage = Linkage.INTERFACE; includes { interface { "Include" } } }
game = new Library { name = "Launcher.Game.Static"; namespace = "AZ"; linkage = Linkage.INTERFACE }
cry = new Library { name = "CrySystem"; namespace = "Legacy"; linkage = Linkage.INTERFACE }
core = new Library { name = "AzCore"; namespace = "AZ"; linkage = Linkage.INTERFACE }
tools = new Library { name = "AzToolsFramework"; namespace = "AZ"; linkage = Linkage.INTERFACE }
runner = new Application { name = "AzTestRunner"; namespace = "AZ"; sources {
        new {
            files {
                "runner.cpp"
            }
        }
    } }
"#,
    )?;
    fs::write(engine.join("runner.cpp"), "int main() { return 0; }\n")?;
    fs::write(
        engine.join("Code/LauncherUnified/LauncherProject.cpp"),
        r#"
#ifdef AZ_MONOLITHIC_BUILD
#include "StaticModules.inl"
#endif
#ifdef _WIN32
extern "C" int __stdcall WinMain(void*, void*, char*, int)
#else
int main()
#endif
{
#ifdef AZ_MONOLITHIC_BUILD
    AZStd::vector<AZ::Module*> modules;
    CreateStaticModules(modules);
    if (modules.size() != 1 || !modules.front()) { return 1; }
#endif
    return 0;
}
"#,
    )?;
    let select = [
        "build",
        "--project",
        project.to_str().unwrap(),
        "--target",
        "AZ/Demo.GameLauncher",
    ];
    let missing_debug = Command::new(env!("CARGO_BIN_EXE_Forge"))
        .current_dir(&engine)
        .args(select)
        .args(["--offline", "--config", "debug"])
        .output()?;
    assert!(!missing_debug.status.success());
    let diagnostic = String::from_utf8(missing_debug.stderr)?.replace('\\', "/");
    assert!(
        diagnostic.contains(&format!("Default/debug/{module_name}")),
        "{diagnostic}"
    );
    run(&engine, &select)?;
    let deployed = product(&engine, &format!("*/*/bin/Profile/{module_name}"))?;
    assert_eq!(fs::read(&deployed)?, fs::read(binary)?);
    let registry: serde_json::Value = serde_json::from_slice(&fs::read(
        deployed
            .parent()
            .unwrap()
            .join("Registry/ModuleDependencies.Demo_GameLauncher.setreg"),
    )?)?;
    assert_eq!(
        registry["O3DE"]["Gems"]["Supplied"]["Targets"]["Supplied"]["Modules"][0],
        module_name
    );
    run(&engine, &[&select[..], &["--monolithic"]].concat())?;
    let launcher = product(
        &engine,
        &format!(
            "*/*Monolithic/bin/Profile/Demo.GameLauncher{}",
            std::env::consts::EXE_SUFFIX
        ),
    )?;
    assert!(
        Command::new(launcher)
            .current_dir(fixture.path())
            .status()?
            .success()
    );
    assert!(fixture.path().join("factory-called").is_file());
    Ok(())
}
