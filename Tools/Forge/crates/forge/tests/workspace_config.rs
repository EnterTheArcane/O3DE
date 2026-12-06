// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use forge::Result;

fn targets(directory: &Path, arguments: &[&str]) -> Result<Output> {
    Ok(Command::new(env!("CARGO_BIN_EXE_Forge"))
        .current_dir(directory)
        .arg("targets")
        .args(arguments)
        .output()?)
}

fn successful_targets(directory: &Path, arguments: &[&str]) -> Result<String> {
    let output = targets(directory, arguments)?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(String::from_utf8(output.stdout)?)
}

#[test]
fn finds_the_nearest_workspace_config_and_ignores_json_as_a_root_marker() -> Result<()> {
    let fixture = tempfile::tempdir()?;
    let root = fixture.path();
    let nested = root.join("Nested");
    let subdirectory = nested.join("Source");
    fs::create_dir_all(&subdirectory)?;
    fs::write(root.join("engine.json"), "{}")?;
    fs::write(nested.join("project.json"), "{}")?;
    fs::write(subdirectory.join("gem.json"), "{}")?;
    let missing = targets(&subdirectory, &[])?;
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("no .forgeconfig workspace"));

    fs::write(root.join(".forgeconfig"), "")?;
    fs::write(
        root.join("FORGE"),
        "library = new Library {\n    name = \"Outer\"\n    linkage = Linkage.INTERFACE\n}\n",
    )?;
    fs::write(
        nested.join("FORGE"),
        "library = new Library {\n    name = \"Inner\"\n    linkage = Linkage.INTERFACE\n}\n",
    )?;
    assert_eq!(successful_targets(&subdirectory, &[])?, "Inner\nOuter\n");

    fs::write(nested.join(".forgeconfig"), "")?;
    assert_eq!(successful_targets(&subdirectory, &[])?, "Inner\n");
    assert_eq!(
        successful_targets(&subdirectory, &["--workspace", root.to_str().unwrap()])?,
        "Outer\n"
    );
    Ok(())
}

#[test]
fn evaluates_project_defaults_and_applies_cli_overrides() -> Result<()> {
    let fixture = tempfile::tempdir()?;
    let root = fixture.path();
    for project in ["DefaultProject", "OtherProject"] {
        let directory = root.join(project);
        fs::create_dir(&directory)?;
        fs::write(directory.join(".forgeconfig"), "")?;
        fs::write(directory.join("project.json"), "{}")?;
        fs::write(
            directory.join("FORGE"),
            format!(
                "library = new Library {{\n    name = \"{project}\"\n    linkage = Linkage.INTERFACE\n}}\n"
            ),
        )?;
    }
    fs::write(
        root.join("FORGE"),
        r#"
library = new Library {
    name = "Configured"
    linkage = Linkage.INTERFACE

    compatibility {
        requires {
            build.features.contains("workspace")
        }
    }
}

debug = new Library {
    name = "DebugOnly"
    linkage = Linkage.INTERFACE

    compatibility {
        configurations {
            Configuration.DEBUG
        }
    }
}

extra = new Library {
    name = "Extra"
    linkage = Linkage.INTERFACE

    compatibility {
        requires {
            build.features.contains("cli")
        }
    }
}
"#,
    )?;
    let config = root.join(".forgeconfig");
    let settings = r#"
local configuration_name = "Debug"

project = "DefaultProject"

build {
    configuration = configuration_name

    features {
        "workspace"
    }
}
"#;
    fs::write(&config, settings)?;
    assert_eq!(
        successful_targets(root, &[])?,
        "Configured\nDebugOnly\nDefaultProject\n"
    );
    assert_eq!(
        successful_targets(
            root,
            &[
                "--project",
                "OtherProject",
                "--config",
                "rElEaSe",
                "--feature",
                "cli"
            ]
        )?,
        "Configured\nExtra\nOtherProject\n"
    );
    fs::write(&config, settings.replace("Debug", "Release"))?;
    assert_eq!(
        successful_targets(root, &[])?,
        "Configured\nDefaultProject\n"
    );
    Ok(())
}

#[test]
fn invalid_workspace_config_reports_its_path() -> Result<()> {
    let fixture = tempfile::tempdir()?;
    let root = fixture.path();
    for (source, diagnostic) in [
        ("build { config = \"Debug\" }", "unknown field `config`"),
        ("build { configuration = 42 }", "invalid type"),
        (
            "project = read(\"env:HOME\")",
            "outside the Forge definition profile",
        ),
    ] {
        fs::write(root.join(".forgeconfig"), source)?;
        let output = targets(root, &[])?;
        let error = String::from_utf8(output.stderr)?;
        assert!(
            !output.status.success()
                && error.contains(".forgeconfig")
                && error.contains(diagnostic),
            "{error}"
        );
    }
    Ok(())
}
