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

#[test]
fn layers_user_settings_profiles_and_cli_overrides() -> Result<()> {
    let fixture = tempfile::tempdir()?;
    let root = fixture.path();
    fs::write(
        root.join("FORGE"),
        r#"
linux = new Library {
    name = "Configured"
    linkage = Linkage.INTERFACE

    compatibility {
        requires {
            build.target.traits.wayland
            build.features.contains("workspace")
        }
    }
}

configuration = new Library {
    name = build.configuration
    linkage = Linkage.INTERFACE
}
"#,
    )?;
    fs::write(
        root.join(".forgeconfig"),
        "build {\n    configuration = \"Debug\"\n    features { \"workspace\" }\n}\n",
    )?;
    fs::write(
        root.join(".forgeconfig.user"),
        "linux {\n    window_manager = \"wayland\"\n}\n",
    )?;
    fs::write(
        root.join("Local.pkl"),
        "build {\n    configuration = \"Release\"\n}\n",
    )?;
    assert_eq!(
        successful_targets(root, &["--platform", "Linux"])?,
        "Configured\nDebug\n"
    );
    let profile = ["--platform", "Linux", "--profile", "Local.pkl"];
    assert_eq!(successful_targets(root, &profile)?, "Configured\nRelease\n");
    assert_eq!(
        successful_targets(
            root,
            &[
                &profile[..],
                &[
                    "--set",
                    "build.configuration=Profile",
                    "--set:linux.window-manager=wayland",
                    "--set=linux.window-manager=xcb",
                ],
            ]
            .concat(),
        )?,
        "Profile\n"
    );
    assert_eq!(
        successful_targets(
            root,
            &[
                &profile[..],
                &[
                    "--set",
                    "linux.window_manager=xcb",
                    "--set:linux.window-manager=both",
                    "--set",
                    "build.configuration=Debug",
                    "--config",
                    "Profile",
                ],
            ]
            .concat(),
        )?,
        "Configured\nProfile\n"
    );
    assert_eq!(
        successful_targets(
            root,
            &[
                "--platform",
                "Linux",
                "--set",
                "build.features=[]",
                "--set",
                "build.configuration=null"
            ],
        )?,
        "Profile\n"
    );
    for (setting, key, diagnostic) in [
        (
            "--set=linux.backend=xcb",
            "linux.backend",
            "unknown setting",
        ),
        (
            "--set:linux.window-manager=unknown",
            "linux.window_manager",
            "unknown variant",
        ),
    ] {
        let output = targets(root, &["--platform", "Linux", setting])?;
        let error = String::from_utf8(output.stderr)?;
        assert!(
            !output.status.success() && error.contains(key) && error.contains(diagnostic),
            "{error}"
        );
    }
    Ok(())
}

#[test]
fn clean_selects_a_build_without_probing_the_toolchain() -> Result<()> {
    let fixture = tempfile::tempdir()?;
    let root = fixture.path();
    fs::write(
        root.join(".forgeconfig"),
        "android {\n    ndk_directory = \"missing-ndk\"\n}\n",
    )?;
    let run = |arguments: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_Forge"))
            .current_dir(root)
            .args(["clean", "--platform", "Android"])
            .args(arguments)
            .output()
    };
    let output = run(&[])?;
    assert!(output.status.success(), "{output:?}");
    for (arguments, diagnostic) in [
        (&["--compile-jobs", "2"][..], "unexpected argument"),
        (&["--offline"][..], "unexpected argument"),
        (
            &["--set", "android.ndk_directory=missing-ndk"][..],
            "does not apply to clean",
        ),
    ] {
        let output = run(arguments)?;
        let error = String::from_utf8(output.stderr)?;
        assert!(
            !output.status.success() && error.contains(diagnostic),
            "{error}"
        );
    }
    Ok(())
}

#[test]
fn help_lists_options_for_each_command() -> Result<()> {
    for (command, shown, hidden) in [
        (
            &[][..],
            &["toolchain", "--trace", "--timings"][..],
            &[
                "--workspace",
                "--monolithic",
                "--no-unity",
                "--target",
                "--offline",
                "--verbose",
                "apple-sdks",
            ][..],
        ),
        (
            &["clean"][..],
            &["--workspace", "--monolithic", "--no-unity", "--target"][..],
            &["--offline", "--verbose", "--executor"][..],
        ),
        (
            &["check"][..],
            &["--monolithic", "--target"][..],
            &["--no-unity", "--offline"][..],
        ),
        (
            &["targets"][..],
            &["--config", "--monolithic"][..],
            &["--target", "--no-unity", "--offline"][..],
        ),
        (
            &["fetch"][..],
            &["--target", "--offline"][..],
            &["--no-unity", "--verbose"][..],
        ),
        (
            &["watch", "build"][..],
            &[
                "--monolithic",
                "--no-unity",
                "--target",
                "--offline",
                "--verbose",
                "--set",
            ][..],
            &[][..],
        ),
        (
            &["toolchain"][..],
            &["apple-sdks"][..],
            &["--sdk", "--target"][..],
        ),
        (
            &["toolchain", "apple-sdks"][..],
            &["--trace", "--sdk", "--variant"][..],
            &["--workspace", "--config", "--target", "--set"][..],
        ),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_Forge"))
            .args(command)
            .arg("--help")
            .env_remove("CLICOLOR_FORCE")
            .env("NO_COLOR", "1")
            .output()?;
        assert!(output.status.success(), "{command:?}: {output:?}");
        let help = String::from_utf8(output.stdout)?;
        if command.is_empty() {
            let commands: Vec<_> = help
                .lines()
                .skip_while(|line| *line != "Commands:")
                .skip(1)
                .take_while(|line| !line.is_empty())
                .filter_map(|line| line.split_whitespace().next())
                .collect();
            assert_eq!(
                commands,
                [
                    "build",
                    "test",
                    "generate",
                    "rebuild",
                    "clean",
                    "check",
                    "targets",
                    "watch",
                    "configure",
                    "fetch",
                    "install",
                    "licenses",
                    "toolchain",
                    "help",
                ]
            );
        }
        for flag in shown {
            assert!(help.contains(flag), "{command:?} help is missing {flag}");
        }
        for flag in hidden {
            assert!(!help.contains(flag), "{command:?} help includes {flag}");
        }
    }
    Ok(())
}
