// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::fs;
use std::process::Command;

use forge::Result;

#[test]
fn selected_import_checks_the_registered_package_identity() -> Result<()> {
    let fixture = tempfile::tempdir()?;
    let root = fixture.path();
    let workspace = root.join("workspace");
    let home = root.join("home");
    let cache = root.join("third party");
    let package = cache.join("packages/sdk-2");
    fs::create_dir_all(&workspace)?;
    fs::create_dir_all(home.join(".o3de"))?;
    fs::create_dir_all(&package)?;
    fs::write(
        home.join(".o3de/o3de_manifest.json"),
        serde_json::to_vec(&serde_json::json!({"default_third_party_folder": cache}))?,
    )?;
    fs::write(workspace.join(".forgeconfig"), "")?;
    fs::write(
        workspace.join("project.json"),
        r#"{"project_name":"Probe"}"#,
    )?;
    fs::write(
        workspace.join("FORGE"),
        r#"
plain = new Library { name = "Plain"; linkage = Linkage.INTERFACE }
sdk = new ImportedLibrary {
    name = "Core"
    namespace = "3rdParty/Test"
    installed_package = "sdk-2"
    library_file = "lib/core"
}
"#,
    )?;
    let run = |target: &str| {
        Command::new(env!("CARGO_BIN_EXE_Forge"))
            .current_dir(&workspace)
            .env(if cfg!(windows) { "USERPROFILE" } else { "HOME" }, &home)
            .args(["fetch", "--offline", "--target", target])
            .output()
    };
    assert!(run("Plain")?.status.success());
    let required = "3rdParty/Test/Core";
    assert!(String::from_utf8_lossy(&run(required)?.stderr).contains("install O3DE package sdk-2"));
    fs::write(
        package.join("PackageInfo.json"),
        r#"{"PackageName":"sdk-1"}"#,
    )?;
    assert!(String::from_utf8_lossy(&run(required)?.stderr).contains("expected sdk-2"));
    fs::write(
        package.join("PackageInfo.json"),
        r#"{"PackageName":"sdk-2"}"#,
    )?;
    assert!(String::from_utf8_lossy(&run(required)?.stderr).contains("missing imported library"));
    fs::create_dir_all(package.join("lib"))?;
    fs::write(package.join("lib/core"), "fixture")?;
    assert!(run(required)?.status.success());
    Ok(())
}
