// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use o3b::Result;
use serde_json::{Value, json};

fn descriptor(root: &Path, file: &str, value: Value) -> Result<()> {
    fs::create_dir_all(root)?;
    Ok(fs::write(root.join(file), serde_json::to_vec(&value)?)?)
}

fn library(root: &Path, name: &str) -> Result<()> {
    Ok(fs::write(
        root.join("O3B"),
        format!(
            "lib = new Library {{ namespace = \"AZ\"; name = \"{name}\"; linkage = \"interface\" }}\n"
        ),
    )?)
}

fn targets(root: &Path, home: &Path, args: &[&str]) -> Result<Output> {
    Ok(Command::new(env!("CARGO_BIN_EXE_O3B"))
        .current_dir(root)
        .env("USERPROFILE", home)
        .env("HOME", home)
        .args(args)
        .arg("targets")
        .output()?)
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
        engine.join("O3B"),
        r#"lib = new Library { namespace = "AZ"; name = "Engine"; linkage = "interface"; dependencies { interface { "AZ/Disabled.API" } } }"#,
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
