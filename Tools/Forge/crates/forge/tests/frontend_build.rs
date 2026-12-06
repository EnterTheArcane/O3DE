// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::fs;
use std::path::Path;
use std::process::{Command, Output};
use std::time::{Duration, Instant};

use forge::Result;
use forge::frontend::{BuildContext, PlatformInfo, evaluate};
use forge::model::{Dependency, Kind};
use forge::ninja::Configuration;
use forge::toolchain::{Architecture, Compiler, ToolchainInfo};

const CONTEXT: BuildContext<'static> = BuildContext {
    host: PlatformInfo::new("Windows", Architecture::X64),
    target: PlatformInfo {
        platform: "Windows",
        architecture: Architecture::X64,
        android_api: None,
        environment: None,
        linux_window_manager: forge::frontend::LinuxWindowManager::Xcb,
        direct3d12_available: true,
    },
    toolchain: ToolchainInfo {
        compiler: Compiler::Msvc,
        compiler_version: None,
    },
    configuration: "Profile",
    monolithic: false,
    features: std::collections::BTreeSet::new(),
    engine_build_version: 0,
};

#[test]
fn monolithic_pix_consumers_stage_the_selected_architectures_runtime() -> Result<()> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../Code/3rdParty/pix/FORGE");
    let source = fs::read_to_string(&path)?;
    for (architecture, directory) in [
        (Architecture::X64, "bin/x64"),
        (Architecture::A64, "bin/ARM64"),
    ] {
        let build = BuildContext {
            target: PlatformInfo::new("Windows", architecture),
            monolithic: true,
            configuration: "Release",
            features: ["pix".to_owned()].into(),
            ..CONTEXT
        };
        let recipe = evaluate(&path, &source, &build)?;
        let pix = &recipe.targets["3rdParty/pix"].target;
        let directory = Path::new(directory);
        assert_eq!(
            pix.library_file,
            Some(directory.join("WinPixEventRuntime.lib"))
        );
        assert_eq!(
            pix.runtime_files,
            [directory.join("WinPixEventRuntime.dll")]
        );
    }
    Ok(())
}

#[test]
fn google_test_suites_preserve_the_runner_filters_and_reports() -> Result<()> {
    let source = r#"
module_tests = new Library {
    name = "Example.Tests"
    namespace = "Gem"

    tests {
        ...google_tests(List("main", "sandbox"))
        ["benchmark"] = google_benchmark("Example.Benchmarks.json")
    }
}

single = new Library {
    name = "Single"

    tests = google_tests("main")
}

standalone = new Application {
    name = "Standalone.Tests"

    tests {
        ["main"] {
            arguments {
                "--unittest"
                ...google_test_arguments(name, "main")
            }
        }
    }
}
"#;
    let result = evaluate(Path::new("FORGE"), source, &CONTEXT)?;
    let suites = &result.targets["Gem/Example.Tests"].target.tests;
    assert_eq!(suites.len(), 3);
    let main = &suites["main"];
    assert_eq!(main.runner.as_deref(), Some("AZ/AzTestRunner"));
    let filter = "--gtest_filter=-*SUITE_smoke*:*SUITE_periodic*:*SUITE_benchmark*:*SUITE_sandbox*:*SUITE_awsi*";
    assert_eq!(
        main.arguments,
        [
            "AzRunUnitTests",
            filter,
            "--gtest_output=xml:Example.Tests.main.xml"
        ]
    );
    assert_eq!(
        suites["sandbox"].arguments,
        [
            "AzRunUnitTests",
            "--gtest_filter=*SUITE_sandbox*",
            "--gtest_output=xml:Example.Tests.sandbox.xml"
        ]
    );
    let benchmark = &suites["benchmark"];
    assert_eq!(benchmark.runner.as_deref(), Some("AZ/AzTestRunner"));
    assert_eq!(
        benchmark.arguments,
        [
            "AzRunBenchmarks",
            "--benchmark_out_format=json",
            "--benchmark_out=Example.Benchmarks.json"
        ]
    );
    assert_eq!(
        result.targets["Single"].target.tests["main"].arguments[2],
        "--gtest_output=xml:Single.main.xml"
    );
    let direct = &result.targets["Standalone.Tests"].target.tests["main"];
    assert!(direct.runner.is_none());
    assert_eq!(
        direct.arguments,
        [
            "--unittest",
            filter,
            "--gtest_output=xml:Standalone.Tests.main.xml"
        ]
    );
    let linux = BuildContext {
        target: PlatformInfo::new("Linux", Architecture::X64),
        ..CONTEXT
    };
    let result = evaluate(Path::new("FORGE"), source, &linux)?;
    assert_eq!(
        &result.targets["Standalone.Tests"].target.tests["main"].arguments[3..],
        ["--platform", "minimal"]
    );
    assert_eq!(
        &result.targets["Gem/Example.Tests"].target.tests["benchmark"].arguments[3..],
        ["--platform", "minimal"]
    );
    Ok(())
}

#[test]
fn exposes_typed_platform_traits_and_toolchain_metadata() -> Result<()> {
    let source = r#"
library = new Library {
    name = "PlatformProbe"
    linkage = Linkage.INTERFACE

    compatibility {
        requires {
            build.toolchain.compiler == Compiler.MSVC
            build.toolchain.compiler_version == "19.50.1"
            build.host.platform == Platform.WINDOWS
            build.host.architecture == Architecture.X64
            build.target.architecture == Architecture.A64
            build.cross_compiling
            build.target.traits.desktop
            build.target.traits.mobile
            build.target.traits.console
            build.target.traits.unix
            build.target.traits.posix
            build.target.traits.apple
            build.target.traits.direct3d12
            build.target.traits.xcb
            build.target.traits.wayland
        }
    }
}

"#;
    for (platform, expected) in [
        (
            "Windows",
            [true, false, false, false, false, false, true, false, false],
        ),
        (
            "Linux",
            [true, false, false, true, true, false, false, true, false],
        ),
        (
            "Mac",
            [true, false, false, true, true, true, false, false, false],
        ),
        (
            "Android",
            [false, true, false, true, true, false, false, false, false],
        ),
        (
            "iOS",
            [false, true, false, true, true, true, false, false, false],
        ),
        (
            "Emscripten",
            [
                false, false, false, false, false, false, false, false, false,
            ],
        ),
        (
            "Provo",
            [false, false, true, false, false, false, false, false, false],
        ),
    ] {
        let build = BuildContext {
            target: PlatformInfo {
                direct3d12_available: true,
                ..PlatformInfo::new(platform, Architecture::A64)
            },
            toolchain: ToolchainInfo {
                compiler: Compiler::Msvc,
                compiler_version: Some("19.50.1".into()),
            },
            ..CONTEXT
        };
        let result = evaluate(Path::new("FORGE"), source, &build)?;
        let values = &result.targets["PlatformProbe"].compatibility.requires;
        assert_eq!(&values[..6], &[true; 6], "{platform}");
        assert_eq!(&values[6..], &expected, "{platform}");
    }
    let amended = source.replace(
        "build.target.traits.desktop\n",
        "((build.target.traits) { desktop = false }).desktop\n",
    );
    let error = evaluate(Path::new("FORGE"), &amended, &CONTEXT)
        .err()
        .unwrap();
    assert!(error.to_string().contains("fixed property"), "{error}");
    Ok(())
}

#[test]
fn android_api_is_available_to_recipes_and_part_of_the_definition_cache_key() -> Result<()> {
    let fixture = tempfile::tempdir()?;
    let root = fixture.path();
    fs::write(root.join(".forgeconfig"), "")?;
    fs::write(
        root.join("project.json"),
        r#"{"project_name":"AndroidApiProbe"}"#,
    )?;
    fs::write(
        root.join("FORGE"),
        r#"
probe = new Library {
    name = if (build.host.android_api == null && (build.target.android_api ?? 0) >= 26)
        "CurrentApi" else "EarlierApi"
    linkage = Linkage.INTERFACE
}
"#,
    )?;
    for (api, expected) in [
        ("24", "EarlierApi"),
        ("26", "CurrentApi"),
        ("24", "EarlierApi"),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_Forge"))
            .current_dir(root)
            .args(["targets", "--platform", "Android", "--set"])
            .arg(format!("android.api={api}"))
            .arg("--set")
            .arg(format!(
                "android.ndk_directory={}",
                root.join("missing-ndk").display()
            ))
            .output()?;
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(String::from_utf8(output.stdout)?.trim(), expected);
    }
    Ok(())
}

#[test]
fn evaluation_cache_distinguishes_target_abi_and_compiler_version() -> Result<()> {
    let source = r#"
library = new Library {
    name = if (!build.cross_compiling) "Native" else
        if (build.toolchain.compiler_version == "20.1") "CrossCurrent" else "CrossPrevious"
    linkage = Linkage.INTERFACE
}
"#;
    let mut linux = PlatformInfo::new("Linux", Architecture::X64);
    linux.environment = Some("gnu".into());
    let mut build = BuildContext {
        host: linux.clone(),
        target: linux,
        toolchain: ToolchainInfo {
            compiler: Compiler::Clang,
            compiler_version: Some("19.1".into()),
        },
        ..CONTEXT
    };
    let targets = |context: &BuildContext<'_>| -> Result<_> {
        Ok(evaluate(Path::new("FORGE"), source, context)?.targets)
    };
    assert!(targets(&build)?.contains_key("Native"));
    let native = serde_json::to_vec(&build)?;
    build.target.environment = Some("musl".into());
    assert!(targets(&build)?.contains_key("CrossPrevious"));
    let cross = serde_json::to_vec(&build)?;
    assert_ne!(native, cross);
    build.toolchain.compiler_version = Some("20.1".into());
    assert!(targets(&build)?.contains_key("CrossCurrent"));
    assert_ne!(cross, serde_json::to_vec(&build)?);
    Ok(())
}

#[test]
fn host_tool_build_uses_the_host_configuration_in_a_cross_platform_workspace() -> Result<()> {
    let fixture = tempfile::tempdir()?;
    let root = fixture.path();
    fs::write(root.join(".forgeconfig"), "")?;
    fs::write(root.join("project.json"), r#"{"project_name":"HostTools"}"#)?;
    fs::write(root.join("tool.cpp"), "int main() { return 0; }\n")?;
    fs::write(
        root.join("FORGE"),
        r#"
product = new Library {
    name = "Product"
    linkage = Linkage.INTERFACE

    compatibility {
        requires {
            build.cross_compiling
            build.target.platform == Platform.EMSCRIPTEN
            build.target.architecture == Architecture.W32
        }
    }
}

tool = new Application {
    name = "HostTool"

    compatibility {
        requires {
            !build.cross_compiling
            build.target.platform == build.host.platform
            build.target.architecture == build.host.architecture
            build.target.traits.desktop
            build.toolchain.compiler_version != null
        }
    }

    sources {
        new {
            files {
                "tool.cpp"
            }
        }
    }
}
"#,
    )?;
    run(
        root,
        &[
            "check",
            "--platform",
            "Emscripten",
            "--arch",
            "W32",
            "--target",
            "Product",
        ],
    );
    run(root, &["build", "--offline", "--target", "HostTool"]);
    Ok(())
}

fn run(workspace: &Path, args: &[&str]) -> Output {
    let output = Command::new(env!("CARGO_BIN_EXE_Forge"))
        .current_dir(workspace)
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

#[test]
fn lists_registered_tests_for_the_configured_target_without_building() -> Result<()> {
    let root = tempfile::tempdir()?;
    let root = root.path();
    fs::write(root.join(".forgeconfig"), "")?;
    fs::write(root.join("project.json"), r#"{"project_name":"TestList"}"#)?;
    fs::write(
        root.join("FORGE"),
        r#"
runner = new Application {
    name = "Runner"

    tests {
        ["main"] {}
        ["periodic"] {}
    }
}

other = new Application {
    name = "Other"

    compatibility {
        platforms {
            Platform.WINDOWS
        }
    }

    tests {
        ["periodic"] {}
    }
}
"#,
    )?;

    let list = |args: &[&str]| {
        let mut command = vec!["test", "--list", "--offline"];
        command.extend(args);
        run(root, &command).stdout
    };
    assert_eq!(
        list(&["--platform", "Windows"]),
        b"Other\tperiodic\nRunner\tmain\nRunner\tperiodic\n"
    );
    assert_eq!(
        list(&["--platform", "Linux"]),
        b"Runner\tmain\nRunner\tperiodic\n"
    );
    assert_eq!(
        list(&["--platform=Windows", "--target=Runner", "--suite=periodic"]),
        b"Runner\tperiodic\n"
    );
    assert!(list(&["--suite", "missing"]).is_empty());
    assert_eq!(fs::read_dir(root.join("Build/Native"))?.count(), 1);
    assert!(root.join("Build/Native/Definitions").is_dir());
    Ok(())
}

#[test]
fn pytest_uses_the_same_selection_with_or_without_build_dependencies() -> Result<()> {
    let fixture = tempfile::tempdir()?;
    let root = fixture.path();
    fs::write(root.join(".forgeconfig"), "")?;
    fs::write(
        root.join("project.json"),
        r#"{"project_name":"PytestProbe"}"#,
    )?;
    fs::write(root.join("main.cpp"), "int main() { return 0; }\n")?;
    fs::write(root.join("test input.py"), "# Test input\n")?;
    fs::write(
        root.join("pytest.py"),
        r#"
from pathlib import Path
import sys

args = sys.argv[1:]
assert any(Path(arg).name == "test input.py" and Path(arg).is_file() for arg in args)
assert "--extra=with spaces" in args
report = Path(args[args.index("--junitxml") + 1])
assert report.name == "smoke.xml"
assert Path("ActionState.json").is_file() == (report.parent.name == "WithDependency")
if report.parent.name == "WithDependency":
    assert list(Path("bin/Profile").glob("Tool*"))
report.write_text("<testsuite/>")
"#,
    )?;
    fs::write(
        root.join("FORGE"),
        r#"
tool = new Application {
    name = "Tool"

    compatibility {
        monolithic = false
    }

    sources {
        new {
            files {
                "main.cpp"
            }
        }
    }
}

pure = new Pytest {
    name = "Pure"
    namespace = "Tests"
    suite = "smoke"
    path = "test input.py"
}

dependent = new Pytest {
    name = "WithDependency"
    namespace = "Tests"
    suite = "smoke"
    path = "test input.py"

    dependencies {
        "Tool"
    }

    requirements {
        "gpu"
    }
}
"#,
    )?;

    let rules = run(root, &["test", "--list", "--suite", "smoke"]);
    assert_eq!(
        rules.stdout,
        b"Tests/Pure\tsmoke\nTests/WithDependency\tsmoke\n"
    );
    let filtered = run(
        root,
        &[
            "test",
            "--list",
            "--suite",
            "smoke",
            "--exclude-requirement",
            "gpu",
        ],
    );
    assert_eq!(filtered.stdout, b"Tests/Pure\tsmoke\n");
    let monolithic = run(
        root,
        &["test", "--list", "--suite", "smoke", "--monolithic"],
    );
    assert_eq!(monolithic.stdout, b"Tests/Pure\tsmoke\n");
    for selection in [
        ["--exclude-requirement", "gpu"],
        ["--target", "Tests/WithDependency"],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_Forge"))
            .current_dir(root)
            .env("PYTHONPATH", root)
            .args(["test", "--offline", "--suite", "smoke"])
            .args(selection)
            .args(["--", "--extra=with spaces"])
            .output()?;
        assert!(output.status.success(), "{output:?}");
    }
    Ok(())
}

#[test]
fn pytest_prepares_project_assets_once_before_consumer_tests() -> Result<()> {
    let fixture = tempfile::tempdir()?;
    let root = fixture.path().join("Project with spaces");
    fs::create_dir(&root)?;
    fs::write(root.join(".forgeconfig"), "")?;
    fs::write(
        root.join("project.json"),
        r#"{"project_name":"AssetProbe"}"#,
    )?;
    fs::write(root.join("test input.py"), "# Test input\n")?;
    fs::write(
        root.join("batch.cpp"),
        r#"
#include <cstdlib>
#include <fstream>

int main(int argc, char** argv)
{
    if (std::getenv("FORGE_FIXTURE_FAIL_COOK"))
    {
        return 23;
    }
    std::ofstream log("cook.log", std::ios::app);
    for (int index = 1; index < argc; ++index)
    {
        log << argv[index] << '\n';
    }
    return 0;
}
"#,
    )?;
    fs::write(
        root.join("pytest.py"),
        r#"
from pathlib import Path
import os
import sys

project = Path(os.environ["FORGE_FIXTURE_PROJECT"])
arguments = Path("bin/Profile/cook.log").read_text().splitlines()
platform = {"win32": "pc", "linux": "linux", "darwin": "mac"}[sys.platform]
assert arguments[:2] == ["--zeroAnalysisMode", "--platforms=" + platform], arguments
assert len(arguments) == 3, arguments
option, _, directory = arguments[2].partition("=")
assert option == "--project-path" and Path(directory).samefile(project), arguments
assert (project / "user/AssetProcessorTemp/project_assets.lock").exists()
report = Path(sys.argv[sys.argv.index("--junitxml") + 1])
report.write_text("<testsuite/>")
"#,
    )?;
    fs::write(
        root.join("FORGE"),
        r#"
batch = new Application {
    name = "AssetProcessorBatch"
    namespace = "AZ"

    sources {
        new {
            files {
                "batch.cpp"
            }
        }
    }
}

first = new Pytest {
    name = "First"
    path = "test input.py"

    dependencies {
        new ProjectAssets {}
    }
}

second = new Pytest {
    name = "Second"
    path = "test input.py"

    dependencies {
        new ProjectAssets {}
    }
}
"#,
    )?;

    let command = || {
        let mut command = Command::new(env!("CARGO_BIN_EXE_Forge"));
        command
            .current_dir(&root)
            .env("PYTHONPATH", &root)
            .env("FORGE_FIXTURE_PROJECT", &root)
            .args(["test", "--offline"]);
        command
    };
    let output = command().output()?;
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8(output.stdout)?;
    assert_eq!(stdout.matches("[ASSETS]").count(), 1);
    assert_eq!(stdout.matches("[TEST]").count(), 2);
    assert!(stdout.find("[ASSETS]") < stdout.find("[TEST]"));

    let failed = command().env("FORGE_FIXTURE_FAIL_COOK", "1").output()?;
    assert!(!failed.status.success());
    assert!(String::from_utf8(failed.stderr)?.contains("AssetProcessorBatch exited with"));
    assert!(!String::from_utf8(failed.stdout)?.contains("[TEST]"));
    Ok(())
}

#[test]
fn local_function_does_not_hide_the_next_target() -> Result<()> {
    let root = tempfile::tempdir()?;
    fs::write(root.path().join(".forgeconfig"), "")?;
    fs::write(
        root.path().join("project.json"),
        r#"{"project_name":"LocalFunction"}"#,
    )?;
    fs::write(
        root.path().join("FORGE"),
        r#"
local function archive(config: String): String = "Sdk\(config)"
sdk = new Library {
    name = archive(build.configuration)
    linkage = Linkage.INTERFACE
}
"#,
    )?;
    let result = run(root.path(), &["targets"]);
    assert_eq!(String::from_utf8(result.stdout)?.trim(), "SdkProfile");
    Ok(())
}

#[test]
fn architecture_aliases_expose_only_canonical_names_to_pkl() -> Result<()> {
    let root = tempfile::tempdir()?;
    fs::write(root.path().join(".forgeconfig"), "")?;
    fs::write(
        root.path().join("project.json"),
        r#"{"project_name":"Architectures"}"#,
    )?;
    fs::write(
        root.path().join("FORGE"),
        r#"
library = new Library {
    name = build.target.architecture
    linkage = Linkage.INTERFACE
}
"#,
    )?;
    let default = run(root.path(), &["targets"]);
    assert_eq!(
        String::from_utf8(default.stdout)?.trim(),
        Architecture::host()?.name()
    );

    for (input, name) in [
        ("x64", "X64"),
        ("x86_64", "X64"),
        ("AMD64", "X64"),
        ("a64", "A64"),
        ("aarch64", "A64"),
        ("ARM64", "A64"),
        ("w32", "W32"),
        ("wasm32", "W32"),
        ("w64", "W64"),
        ("wasm64", "W64"),
    ] {
        let output = run(root.path(), &["targets", "--arch", input]);
        assert_eq!(String::from_utf8(output.stdout)?.trim(), name, "{input}");
    }
    let invalid = Command::new(env!("CARGO_BIN_EXE_Forge"))
        .current_dir(root.path())
        .args(["targets", "--arch", "invalid"])
        .output()?;
    assert!(!invalid.status.success());
    assert!(String::from_utf8(invalid.stderr)?.contains("X64, A64, W32, W64"));
    Ok(())
}

#[test]
fn named_targets_and_conditions() -> Result<()> {
    let targets = evaluate(
        Path::new("FORGE"),
        r#"local base = "shared.cpp"
framework = new Library {
  name = "Example"
  namespace = "AZ/Framework"
  dependencies {
    private {
        "AZ/Internal"
        system("same")
        framework("same")
        "same"
    }
    public { "AZ/Public" }
  }
  sources {
      new {
          files {
              base
              when (build.target.platform == "Windows") { "windows.cpp" }
          }
      }
  }
}
// Final comment has no newline"#,
        &CONTEXT,
    )?
    .targets;
    let target = &targets["AZ/Framework/Example"].target;
    assert!(!targets.contains_key("framework"));
    assert!(targets["AZ/Framework/Example"].automatic_linkage);
    assert!(targets["AZ/Framework/Example"].source.is_none());
    assert!(target.attribution.is_none());
    assert_eq!(
        target.dependencies.private,
        [
            Dependency::Target("AZ/Internal".into()),
            Dependency::System("same".into()),
            Dependency::Framework("same".into()),
            Dependency::Target("same".into()),
        ]
    );
    assert_eq!(
        target.dependencies.public,
        [Dependency::Target("AZ/Public".into())]
    );
    assert_eq!(
        serde_json::to_value(&target.source_groups[0].files)?,
        serde_json::json!(["shared.cpp", "windows.cpp"])
    );
    Ok(())
}

#[test]
fn scoped_constants_preserve_native_enum_values() -> Result<()> {
    let source = r#"
library = new Library {
    name = "Support"
    linkage = Linkage.STATIC
    optimization = Optimization.SPEED

    sources {
        when (build.target.architecture == Architecture.X64 && build.configuration == Configuration.PROFILE) {
            new {
                files {
                    "support.cpp"
                }
                optimization = Optimization.SIZE
            }
        }
    }
}

runtime = new Library {
    name = "Example"
    sources {
        new {
            files {
                "Example.cpp"
            }
        }
    }
}

gem = new Gem {
    name = "Example"
    modules {
        [runtime] {
            roles {
                HEADLESS_SERVER
                when (build.configuration == Configuration.PROFILE) {
                    "custom"
                }
            }
        }
    }
}
"#;
    let declarations = evaluate(Path::new("FORGE"), source, &CONTEXT)?;
    assert!(!declarations.targets["Support"].automatic_linkage);
    assert_eq!(declarations.targets["Support"].target.kind, Kind::Static);
    assert_eq!(
        declarations.targets["Support"].target.source_groups.len(),
        1
    );
    assert_eq!(declarations.targets.len(), 2);
    let descriptor = &serde_json::to_value(&declarations)?["gem"];
    assert_eq!(
        descriptor["roles"]["headless_server"],
        serde_json::json!(["Example"])
    );
    assert_eq!(
        descriptor["roles"]["custom"],
        serde_json::json!(["Example"])
    );
    assert_eq!(descriptor["modules"], serde_json::json!(["Example"]));

    let literal_source = source
        .replace("Linkage.STATIC", "\"Static\"")
        .replace("Optimization.SPEED", "\"Speed\"")
        .replace("Optimization.SIZE", "\"Size\"")
        .replace("Architecture.X64", "\"X64\"")
        .replace("Configuration.PROFILE", "\"Profile\"")
        .replace("HEADLESS_SERVER", "\"headless_server\"");
    assert_eq!(
        serde_json::to_value(&declarations)?,
        serde_json::to_value(evaluate(Path::new("FORGE"), &literal_source, &CONTEXT)?)?
    );
    for invalid in ["Linkage.UNKNOWN", "\"unknown\"", "Optimization.NONE"] {
        assert!(
            evaluate(
                Path::new("FORGE"),
                &source.replace("Linkage.STATIC", invalid),
                &CONTEXT,
            )
            .is_err(),
            "unexpectedly accepted linkage = {invalid}"
        );
    }
    for (reference, expected) in [
        ("\"Example\"", "Expected value of type"),
        (
            "new Library { name = \"Missing\" }",
            "must be a Library declared in the same FORGE file",
        ),
    ] {
        let invalid = source.replace("[runtime]", &format!("[{reference}]"));
        let error = evaluate(Path::new("FORGE"), &invalid, &CONTEXT)
            .err()
            .unwrap();
        assert!(error.to_string().contains(expected), "{error}");
    }
    let invalid = source.replace("\"custom\"", "\" \"");
    let error = evaluate(Path::new("FORGE"), &invalid, &CONTEXT)
        .err()
        .unwrap();
    assert!(error.to_string().contains("invalid Gem role"), "{error}");
    let duplicate = source.replace("        [runtime]", "        runtime\n        [runtime]");
    let error = evaluate(Path::new("FORGE"), &duplicate, &CONTEXT)
        .err()
        .unwrap();
    assert!(
        error.to_string().contains("duplicate Gem module Example"),
        "{error}"
    );
    Ok(())
}

#[test]
fn structured_compatibility_resolves_in_the_build_graph() -> Result<()> {
    let root = tempfile::tempdir()?;
    fs::write(root.path().join(".forgeconfig"), "")?;
    fs::write(
        root.path().join("engine.json"),
        r#"{"engine_name":"Compatibility"}"#,
    )?;
    let source = r#"
app = new Application {
    name = "Probe"

    sources {
        new {
            files {
                "main.cpp"
            }
        }
    }
}

limited = new Library {
    name = "Limited"
    linkage = Linkage.INTERFACE

    compatibility {
        platforms {
            Platform.WINDOWS
            Platform.LINUX
        }

        architectures {
            Architecture.A64
            Architecture.X64
        }

        configurations {
            Configuration.DEBUG
            Configuration.PROFILE
        }

        monolithic = false

        requires {
            build.toolchain.compiler != Compiler.GCC
            build.target.architecture != Architecture.W32
        }
    }
}

excluded = new Library {
    name = "Excluded"

    compatibility {
        requires {
            true
            false
        }
    }

    sources {
        new {
            files {
                "missing.cpp"
            }
        }
    }

    attribution {
        name = "Excluded"
        license = "MIT"

        source_license_files {
            "missing-license.txt"
        }
    }
}
"#;
    fs::write(root.path().join("main.cpp"), "int main() { return 0; }\n")?;
    fs::write(root.path().join("FORGE"), source)?;
    let parsed = evaluate(Path::new("FORGE"), source, &CONTEXT)?;
    assert_eq!(
        parsed.targets["Limited"].compatibility.requires,
        [true, true]
    );
    let gcc = BuildContext {
        toolchain: ToolchainInfo {
            compiler: Compiler::Gcc,
            compiler_version: None,
        },
        ..CONTEXT
    };
    let parsed = evaluate(Path::new("FORGE"), source, &gcc)?;
    assert_eq!(
        parsed.targets["Limited"].compatibility.requires,
        [false, true]
    );
    let malformed = source.replace("Platform.WINDOWS", "42");
    assert!(evaluate(Path::new("FORGE"), &malformed, &CONTEXT).is_err());

    let output = run(root.path(), &["build", "--offline"]);
    assert!(!String::from_utf8_lossy(&output.stdout).contains("Excluded"));
    let command = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_Forge"))
            .current_dir(root.path())
            .args(args)
            .output()
    };
    let expect_error = |args: &[&str], message: &str| -> Result<()> {
        let output = command(args)?;
        assert!(!output.status.success(), "{output:?}");
        let diagnostic = String::from_utf8_lossy(&output.stderr);
        assert!(diagnostic.contains(message), "{diagnostic}");
        Ok(())
    };
    expect_error(
        &["check", "--target", "Excluded"],
        "target Excluded is incompatible: compatibility.requires condition 2",
    )?;
    expect_error(
        &["check", "--target", "Limited", "--platform", "Mac"],
        "platform Mac is outside [Windows, Linux]",
    )?;
    expect_error(
        &[
            "check",
            "--target",
            "Limited",
            "--arch",
            "w32",
            "--platform",
            "Windows",
        ],
        "architecture W32 is outside [A64, X64]",
    )?;
    expect_error(
        &[
            "check",
            "--target",
            "Limited",
            "--config",
            "Release",
            "--platform",
            "Windows",
            "--arch",
            "x64",
        ],
        "configuration Release is outside [Debug, Profile]",
    )?;
    expect_error(
        &[
            "check",
            "--target",
            "Limited",
            "--monolithic",
            "--platform",
            "Windows",
            "--arch",
            "x64",
        ],
        "requires monolithic = false",
    )?;

    let dependent = source.replace(
        "    name = \"Probe\"",
        "    name = \"Probe\"\n\n    dependencies {\n        private {\n            \"Excluded\"\n        }\n    }",
    );
    fs::write(root.path().join("FORGE"), dependent)?;
    expect_error(
        &["check"],
        "target Excluded required by Probe is incompatible",
    )?;
    Ok(())
}

#[test]
#[cfg(unix)]
fn cached_compatibility_uses_the_selected_compiler_version_and_environment() -> Result<()> {
    use std::os::unix::fs::PermissionsExt;

    let root = tempfile::tempdir()?;
    fs::write(root.path().join(".forgeconfig"), "")?;
    fs::write(
        root.path().join("engine.json"),
        r#"{"engine_name":"CompilerContext"}"#,
    )?;
    fs::write(
        root.path().join("FORGE"),
        r#"
library = new Library {
    name = "Probe"
    linkage = Linkage.INTERFACE

    compatibility {
        requires {
            build.toolchain.compiler == Compiler.CLANG
            build.toolchain.compiler_version == "20"
            !build.cross_compiling
        }
    }
}
"#,
    )?;
    let compiler = root.path().join("compiler");
    let (native, foreign) = if cfg!(target_env = "musl") {
        ("musl", "gnu")
    } else {
        ("gnu", "musl")
    };
    let cross_environment = if cfg!(target_os = "linux") { 3 } else { 0 };
    for (banner, environment, failure) in [
        ("clang version 20", native, 0),
        ("g++ (GCC) 15", native, 1),
        ("clang version 19", native, 2),
        ("clang version 20", foreign, cross_environment),
        ("clang version 20", native, 0),
    ] {
        let architecture = std::env::consts::ARCH;
        fs::write(
            &compiler,
            format!(
                "#!/bin/sh\nif [ \"$1\" = -dumpmachine ]; then\n    echo '{architecture}-linux-{environment}'\nelse\n    echo '{banner}'\nfi\n"
            ),
        )?;
        fs::set_permissions(&compiler, fs::Permissions::from_mode(0o755))?;
        let result = Command::new(env!("CARGO_BIN_EXE_Forge"))
            .current_dir(root.path())
            .env("CC", &compiler)
            .env("CXX", &compiler)
            .args(["check", "--target", "Probe"])
            .output()?;
        assert_eq!(result.status.success(), failure == 0, "{result:?}");
        if failure != 0 {
            let diagnostic = String::from_utf8_lossy(&result.stderr);
            assert!(
                diagnostic.contains(&format!("requires condition {failure}")),
                "{diagnostic}"
            );
        }
    }
    Ok(())
}

#[test]
fn gem_loading_binds_scoped_roles_to_declared_applications() -> Result<()> {
    let source = r#"
tool = new Application {
    name = "Tool"
    namespace = "AZ"
}

gem_loading = new GemLoading {
    application = tool
    role = BUILDER

    modules {
        "Gem/Extra"
    }
}
"#;
    let declarations = evaluate(Path::new("FORGE"), source, &CONTEXT)?;
    assert_eq!(declarations.targets.len(), 1);
    let declarations = serde_json::to_value(declarations)?;
    assert_eq!(
        declarations["gem_loading"]["AZ/Tool"],
        serde_json::json!({"role": "builder", "modules": ["Gem/Extra"]})
    );
    for (source, expected) in [
        (
            source.replace("application = tool", "application = \"AZ/Tool\""),
            "Expected value of type",
        ),
        (
            source.replace(
                "application = tool",
                "application = new Application { name = \"Missing\" }",
            ),
            "must be an Application declared in the same FORGE file",
        ),
        (
            format!("{source}\nduplicate = new GemLoading {{ application = tool; role = TOOL }}"),
            "duplicate GemLoading for AZ/Tool",
        ),
    ] {
        let error = evaluate(Path::new("FORGE"), &source, &CONTEXT)
            .err()
            .unwrap();
        assert!(error.to_string().contains(expected), "{error}");
    }
    Ok(())
}

#[test]
fn duplicate_and_invalid_canonical_names_are_rejected() {
    for (source, expected) in [
        (
            r#"
runtime = new Library { name = "Same"; namespace = "AZ" }
support = new Library { name = "Same"; namespace = "AZ" }
"#,
            "duplicate target AZ/Same",
        ),
        (
            r#"runtime = new Library { name = "AZ/EmbeddedNamespace" }"#,
            "invalid target name",
        ),
        (
            r#"runtime = new Library { name = "Runtime"; namespace = "AZ//Framework" }"#,
            "invalid target namespace",
        ),
    ] {
        let diagnostic = evaluate(Path::new("FORGE"), source, &CONTEXT)
            .err()
            .unwrap();
        assert!(diagnostic.to_string().contains(expected), "{diagnostic}");
    }
}

#[test]
fn typed_sources_compose_and_round_trip_through_the_worker_format() -> Result<()> {
    let declarations = evaluate(
        Path::new("FORGE"),
        r#"
local upstream: SourcePipeline = new {
    github("mmikk/MikkTSpace", "3e895b49d05ea07e4c2133156cfa94369e19e409")
}

runtime = new Library {
    name = "Runtime"
    source = upstream
}

support = new Library {
    name = "Support"
    source = (upstream) {
        new Patch {
            file = "Patches/example.patch"
        }
        move("mikktspace.h", "include/mikktspace.h")
    }
}

tests = new Library {
    name = "Tests"
    source {
        new GitHub {
            repository = "mmikk/MikkTSpace"
            revision = "3e895b49d05ea07e4c2133156cfa94369e19e409"
        }
        new Move {
            from = "mikktspace.h"
            to = "include/mikktspace.h"
        }
    }
    attribution {
        name = "MikkTSpace"
        license = "Zlib"
    }
}
"#,
        &CONTEXT,
    )?;
    let encoded = serde_json::to_value(&declarations)?;
    let targets = &encoded["targets"];
    assert_eq!(targets["Runtime"]["source"].as_array().unwrap().len(), 1);
    assert_eq!(targets["Support"]["source"][0]["kind"], "github");
    assert_eq!(targets["Support"]["source"][1]["kind"], "patch");
    assert_eq!(targets["Support"]["source"][2]["kind"], "move");
    assert_eq!(targets["Tests"]["source"][1]["to"], "include/mikktspace.h");
    assert_eq!(targets["Tests"]["target"]["attribution"]["license"], "Zlib");
    let decoded: forge::frontend::Declarations = serde_json::from_value(encoded.clone())?;
    assert_eq!(serde_json::to_value(decoded)?, encoded);
    assert!(
        serde_json::from_str::<forge::packages::SourcePipeline>(r#"[{"kind":"unregistered"}]"#)
            .is_err()
    );
    assert!(
        serde_json::from_str::<forge::packages::SourcePipeline>(r#"[{"kind":"move","from":"a"}]"#)
            .is_err()
    );
    Ok(())
}

#[test]
fn native_library_linkage_follows_build_mode_and_explicit_overrides() -> Result<()> {
    let root = tempfile::tempdir()?;
    fs::write(root.path().join(".forgeconfig"), "")?;
    fs::write(
        root.path().join("project.json"),
        r#"{"project_name":"LinkagePolicy"}"#,
    )?;
    fs::write(
        root.path().join("FORGE"),
        r#"
runtime = new Library {
  name = "Runtime"
  sources {
      new {
          files {
              "probe.cpp"
          }
      }
  }
  compile_definitions {
    private {
      when (build.monolithic) { "EXPECT_MONOLITHIC" }
    }
  }
}
support = new Library {
  name = "Support"
  linkage = Linkage.STATIC
  sources {
      new {
          files {
              "support.cpp"
          }
      }
  }
}
plugin = new Library {
  name = "Plugin"
  linkage = Linkage.SHARED
  sources {
      new {
          files {
              "support.cpp"
          }
      }
  }
}
"#,
    )?;
    let export = "#ifdef _WIN32\n__declspec(dllexport)\n#endif\nint probe() { return 0; }\n";
    fs::write(root.path().join("support.cpp"), export)?;
    fs::write(
        root.path().join("probe.cpp"),
        format!(
            "#if defined(AZ_MONOLITHIC_BUILD) != defined(EXPECT_MONOLITHIC)\n#error unexpected monolithic mode\n#endif\n{export}"
        ),
    )?;

    for (args, runtime_step) in [
        (&["build"][..], "LINK"),
        (&["build", "--monolithic"][..], "ARCHIVE"),
    ] {
        let output = String::from_utf8(run(root.path(), args).stdout)?;
        for (label, step) in [
            ("Runtime", runtime_step),
            ("Support", "ARCHIVE"),
            ("Plugin", "LINK"),
        ] {
            assert!(
                output.lines().any(|line| {
                    let mut fields = line.split_whitespace();
                    fields.nth(1) == Some(step) && fields.next() == Some(label)
                }),
                "{label}: expected {step}\n{output}"
            );
        }
    }

    fs::write(
        root.path().join("support.cpp"),
        export.replace("return 0", "return 1"),
    )?;
    let relink = String::from_utf8(run(root.path(), &["build"]).stdout)?;
    assert!(
        relink
            .lines()
            .any(|line| line.contains("LINK") && line.contains("Plugin "))
    );
    let unchanged = String::from_utf8(run(root.path(), &["build"]).stdout)?;
    assert!(unchanged.contains("no work to do"), "{unchanged}");
    Ok(())
}

#[test]
fn compile_definitions_normalize_mixed_members_and_preserve_visibility() -> Result<()> {
    let source = r#"
library = new Library {
  name = "Definitions"
  compile_definitions {
    private {
      "PRIVATE_FLAG"
      "LEGACY=7"
      when (build.configuration == Configuration.DEBUG) {
        _DEBUG = 7
      }
      when (build.configuration == Configuration.RELEASE) {
        NDEBUG = 7
      }
    }
    public {
      "PUBLIC_FLAG"
      BUILD_CONFIGURATION = build.configuration
      ["COUNT"] = -7
      ENABLED = true
      DISABLED = false
      EXPRESSION = raw_tokens("(COUNT + 10)")
      when (build.configuration != "Release") {
        "TRACING"
        ["TRACE_LEVEL"] = 3
      }
    }
    interface {
      "INTERFACE_FLAG"
    }
  }
}

application = new Application {
  name = "Probe"
  dependencies { private { "Definitions" } }
}
"#;
    for config in Configuration::ALL {
        let configuration = config.name();
        let context = BuildContext {
            configuration,
            ..CONTEXT
        };
        let mut workspace = forge::model::Workspace::default();
        let declarations = evaluate(Path::new("FORGE"), source, &context)?;
        workspace.targets = declarations
            .targets
            .into_iter()
            .map(|(name, declaration)| (name, declaration.target))
            .collect();
        let own = workspace
            .compile_usage_for("Definitions", config)?
            .definitions;
        let consumer = workspace.compile_usage_for("Probe", config)?.definitions;
        assert_eq!(
            own.contains(&"_DEBUG=7".into()),
            config == Configuration::Debug
        );
        assert_eq!(
            consumer.contains(&"_DEBUG".into()),
            config == Configuration::Debug
        );
        assert!(!own.contains(&"_DEBUG".into()));
        assert_eq!(
            own.contains(&"NDEBUG".into()),
            config == Configuration::Profile
        );
        assert_eq!(
            own.contains(&"NDEBUG=7".into()),
            config == Configuration::Release
        );
        assert_eq!(
            consumer.contains(&"NDEBUG".into()),
            config != Configuration::Debug
        );
        assert!(own.contains(&"PRIVATE_FLAG".into()));
        assert!(own.contains(&"LEGACY=7".into()));
        assert!(!own.contains(&"INTERFACE_FLAG".into()));
        assert!(consumer.contains(&"INTERFACE_FLAG".into()));
        assert!(!consumer.contains(&"PRIVATE_FLAG".into()));
        for definitions in [&own, &consumer] {
            for expected in [
                "PUBLIC_FLAG".into(),
                format!("BUILD_CONFIGURATION=\"{configuration}\""),
                "COUNT=-7".into(),
                "ENABLED=1".into(),
                "DISABLED=0".into(),
                "EXPRESSION=(COUNT + 10)".into(),
            ] {
                assert!(definitions.contains(&expected), "{definitions:?}");
            }
            assert_eq!(
                definitions.contains(&"TRACING".into()),
                config != Configuration::Release
            );
            assert_eq!(
                definitions.contains(&"TRACE_LEVEL=3".into()),
                config != Configuration::Release
            );
        }
    }
    Ok(())
}

#[test]
fn compile_definitions_reject_invalid_members_and_conflicts() {
    for (definitions, expected) in [
        (r#"private { "9FLAG" }"#, "invalid compile definition name"),
        (
            r#"private { ["NOT-A-MACRO"] = 1 }"#,
            "invalid compile definition name",
        ),
        (r#"private { [3] = 1 }"#, "invalid compile definition name"),
        (
            r#"private { 3 }"#,
            "unkeyed compile definitions must be strings",
        ),
        (
            r#"private { VERSION = 1.5 }"#,
            "compile definition VERSION requires",
        ),
        (
            r#"private { VERSION = null }"#,
            "compile definition VERSION requires",
        ),
        (
            r#"private { VERSION = new { text = "1" } }"#,
            "compile definition VERSION requires",
        ),
        (
            r#"private { VALUE = raw_tokens("across\nlines") }"#,
            "newline in its raw tokens",
        ),
        (
            r#"private { "FLAG"; FLAG = false }"#,
            "conflicting compile definitions for FLAG",
        ),
        (
            r#"private { FLAG = 1 }; public { FLAG = 0 }"#,
            "conflicting compile definitions for FLAG",
        ),
        (
            r#"public { FLAG = 1 }; interface { FLAG = 0 }"#,
            "conflicting compile definitions for FLAG",
        ),
        (
            r#"private { FLAG = 1; when (true) { FLAG = 2 } }"#,
            "Duplicate definition",
        ),
    ] {
        let source = format!(
            "library = new Library {{ name = \"Definitions\"; compile_definitions {{ {definitions} }} }}"
        );
        let diagnostic = evaluate(Path::new("FORGE"), &source, &CONTEXT)
            .err()
            .expect(definitions)
            .to_string();
        assert!(diagnostic.contains(expected), "{definitions}: {diagnostic}");
    }
}

#[test]
fn compiler_receives_exact_definition_values() -> Result<()> {
    let root = tempfile::tempdir()?;
    fs::write(root.path().join(".forgeconfig"), "")?;
    fs::write(
        root.path().join("project.json"),
        r#"{"project_name":"MacroProbe"}"#,
    )?;
    fs::write(
        root.path().join("FORGE"),
        r#"
application = new Application {
    name = "MacroProbe"
    sources {
        new {
            files {
                "probe.cpp"
            }
        }
    }
    compile_definitions {
        private {
            "FLAG"
            FLAG = true
            FALSE_VALUE = false
            NUMBER = -7
            ["RAW_EXPRESSION"] = raw_tokens("(NUMBER + 10)")
            TEXT = "C:\\sdk path\\\"quoted\"; $value & ??/\\"
            BYTES = "\u{E9}\n\t\r\u{0}2"
            EMPTY_STRING = ""
            when (build.configuration != "Release") {
                "PROFILE_FLAG"
                MINIMUM = -9223372036854775807 - 1
            }
        }
    }
    tests {
        ["main"] {}
    }
}
"#,
    )?;
    fs::write(
        root.path().join("probe.cpp"),
        r#"
#include <cstring>
#include <limits>

#if FLAG != 1 || FALSE_VALUE != 0 || RAW_EXPRESSION != 3 || PROFILE_FLAG != 1
#error Unexpected preprocessor value
#endif

int main()
{
    static_assert(MINIMUM == std::numeric_limits<long long>::min());
    static_assert(sizeof(EMPTY_STRING) == 1);
    static_assert(sizeof(TEXT) == sizeof("C:\\sdk path\\\"quoted\"; $value & \?\?/\\"));
    static_assert(sizeof(BYTES) == sizeof("\303\251\n\t\r\0002"));
    if (std::memcmp(TEXT, "C:\\sdk path\\\"quoted\"; $value & \?\?/\\", sizeof(TEXT)) != 0)
    {
        return 1;
    }
    return std::memcmp(BYTES, "\303\251\n\t\r\0002", sizeof(BYTES));
}
"#,
    )?;
    run(root.path(), &["test", "--target", "MacroProbe"]);
    Ok(())
}

#[test]
fn check_rejects_conflicting_definitions_inherited_from_dependencies() -> Result<()> {
    let root = tempfile::tempdir()?;
    fs::write(root.path().join(".forgeconfig"), "")?;
    fs::write(
        root.path().join("project.json"),
        r#"{"project_name":"MacroConflict"}"#,
    )?;
    fs::write(
        root.path().join("FORGE"),
        r#"
library = new Library {
  name = "Upstream"
  linkage = Linkage.INTERFACE
  compile_definitions { interface { VALUE = 1 } }
}
application = new Application {
  name = "Probe"
  compile_definitions { private { VALUE = 0 } }
  dependencies { private { "Upstream" } }
}
"#,
    )?;
    let output = Command::new(env!("CARGO_BIN_EXE_Forge"))
        .current_dir(root.path())
        .arg("check")
        .output()?;
    assert!(!output.status.success());
    let diagnostic = String::from_utf8(output.stderr)?;
    assert!(
        diagnostic.contains("Probe: conflicting compile definitions for VALUE"),
        "{diagnostic}"
    );
    Ok(())
}

#[test]
fn source_groups_merge_without_leaking_into_unity_batches_or_precompiled_headers() -> Result<()> {
    let root = tempfile::Builder::new()
        .prefix("forge source options ")
        .tempdir()?;
    fs::write(root.path().join(".forgeconfig"), "")?;
    fs::write(
        root.path().join("project.json"),
        r#"{"project_name":"SourceOptionsProbe"}"#,
    )?;
    fs::write(
        root.path().join("FORGE"),
        r#"
application = new Application {
    name = "SourceOptionsProbe"
    optimization = Optimization.SPEED
    sources {
        new {
            files {
                "main.cpp"
                "plain.cpp"
                "src/special.cpp"
            }
        }

        new {
            files {
                glob("src/**/*.cpp")
                "src/special.cpp"
            }
            compile_definitions {
                VALUE = 2
            }
            includes {
                "extra"
            }
            compile_options {
                if (build.target.platform == "Windows") "/DOPTION_FLAG=7" else "-DOPTION_FLAG=7"
            }
            when (build.configuration == "Debug") {
                optimization = Optimization.NONE
            }
        }

        when (build.configuration == "Debug") {
            new CxxSources {
                files {
                    "src/special.cpp"
                }
                compile_definitions {
                    VALUE = 4
                    "DEBUG_OPTION"
                }
                precompiled_header {
                    file = "alternate.h"
                }
            }
        }

        new {
            files {
                "plain.cpp"
            }
            unity = build.configuration == "Debug"
        }

        new {
            files {
                "staged.c"
            }
            language = SourceLanguage.CXX
            precompiled_header {
                disabled = true
            }
        }

        new StagedSources {
            files {
                "staged.c"
            }
        }
    }
    precompiled_header {
        file = "common.h"
    }
    compile_definitions {
        private {
            VALUE = 1
            INHERITED = 19
        }
    }
    tests {
        ["main"] {}
    }
}
"#,
    )?;
    fs::create_dir_all(root.path().join("src/nested"))?;
    fs::create_dir(root.path().join("extra"))?;
    for (file, text) in [
        (
            "common.h",
            "#pragma once\n#define HAVE_PCH 1\nconstexpr int captured = VALUE;\n",
        ),
        (
            "alternate.h",
            "#pragma once\n#define HAVE_PCH 2\nconstexpr int captured = VALUE;\n",
        ),
        ("extra/extra.h", "#define EXTRA 23\n"),
        (
            "plain.cpp",
            "static_assert(captured == 1 && INHERITED == 19);\nint plain() { return 1; }\n",
        ),
        (
            "src/special.cpp",
            "#include <extra.h>\n#ifdef DEBUG_OPTION\nstatic_assert(captured == 4 && HAVE_PCH == 2);\n#else\nstatic_assert(captured == 2 && HAVE_PCH == 1);\n#endif\nstatic_assert(INHERITED == 19 && OPTION_FLAG == 7 && EXTRA == 23 && captured == VALUE);\nint special() { return 1; }\n",
        ),
        (
            "src/nested/other.cpp",
            "#include <extra.h>\nstatic_assert(captured == 2 && INHERITED == 19 && OPTION_FLAG == 7 && EXTRA == 23);\nint other() { return 1; }\n",
        ),
        (
            "staged.c",
            "#ifdef HAVE_PCH\n#error per-file PCH disable was ignored\n#endif\nconstexpr int result = 1;\nint staged() { return result; }\n",
        ),
        (
            "main.cpp",
            "int plain();\nint special();\nint other();\nint staged();\nstatic_assert(captured == 1 && INHERITED == 19);\nint main() { return 4 - (plain() + special() + other() + staged()); }\n",
        ),
    ] {
        fs::write(root.path().join(file), text)?;
    }

    for (configuration, cli_config) in [("Profile", "pRoFiLe"), ("Debug", "dEbUg")] {
        let debug = configuration == "Debug";
        let output = String::from_utf8(run(root.path(), &["test", "--config", cli_config]).stdout)?;
        assert!(output.contains("Unity_0.cpp"), "{output}");
        assert!(
            output.replace('\\', "/").contains("src/special.cpp"),
            "{output}"
        );
        assert_eq!(output.contains("plain.cpp"), !debug, "{output}");
        assert_eq!(
            output.matches("  precompile ").count(),
            if debug { 3 } else { 2 },
            "{output}"
        );
        let architecture = Architecture::host()?.name();
        let directory = fs::read_dir(root.path().join("Build/Native"))?
            .filter_map(std::result::Result::ok)
            .flat_map(|entry| fs::read_dir(entry.path()).into_iter().flatten().flatten())
            .map(|entry| entry.path())
            .find(|path| {
                path.to_string_lossy()
                    .ends_with(&format!("_{architecture}_{configuration}_Unity"))
            })
            .expect("configuration build directory");
        let commands: Vec<serde_json::Value> =
            serde_json::from_slice(&fs::read(directory.join("compile_commands.json"))?)?;
        let special = commands
            .iter()
            .find(|entry| {
                entry["file"]
                    .as_str()
                    .is_some_and(|file| file.replace('\\', "/").ends_with("/src/special.cpp"))
            })
            .expect("individual compile command");
        let arguments = special["arguments"].as_array().unwrap();
        let (no_optimization, optimize) = if cfg!(windows) {
            ("/Od", "/O2")
        } else {
            ("-O0", "-O2")
        };
        assert_eq!(
            arguments.iter().any(|arg| arg == no_optimization),
            debug,
            "{arguments:?}"
        );
        assert_eq!(
            arguments.iter().any(|arg| arg == optimize),
            !debug,
            "{arguments:?}"
        );
    }
    Ok(())
}

#[test]
fn source_groups_reject_missing_files() -> Result<()> {
    let root = tempfile::tempdir()?;
    fs::write(root.path().join(".forgeconfig"), "")?;
    fs::write(
        root.path().join("project.json"),
        r#"{"project_name":"SourceSelection"}"#,
    )?;
    fs::write(
        root.path().join("FORGE"),
        r#"
application = new Application {
    name = "SourceSelection"
    sources {
        new {
            files {
                "unlisted.cpp"
            }
            optimization = Optimization.NONE
        }
    }
}
"#,
    )?;
    let output = Command::new(env!("CARGO_BIN_EXE_Forge"))
        .current_dir(root.path())
        .arg("check")
        .output()?;
    let diagnostic = String::from_utf8(output.stderr)?;
    assert!(!output.status.success());
    assert!(diagnostic.contains("unlisted.cpp"), "{diagnostic}");
    Ok(())
}

#[test]
fn rejects_external_reads_in_interpolation() {
    let error = evaluate(
        Path::new("FORGE"),
        r#"example = new Library { name = "Example"; namespace = "AZ"; sources {
        new {
            files {
                "\(read?("env:PATH"))"
            }
        }
    } }"#,
        &CONTEXT,
    )
    .err()
    .expect("resource access must be rejected");
    assert!(
        error
            .to_string()
            .contains("outside the Forge definition profile")
    );
}

#[test]
fn cli_discovers_platform_extensions_and_rebuilds() -> Result<()> {
    let root = tempfile::Builder::new()
        .prefix("forge frontend fixture ")
        .tempdir()?;
    fs::write(root.path().join(".forgeconfig"), "")?;
    fs::write(
        root.path().join("project.json"),
        r#"{"project_name":"Fixture"}"#,
    )?;
    fs::write(
        root.path().join("FORGE"),
        r#"
fixture = new Application {
    name = "Fixture"
    namespace = "AZ"
    sources {
        new {
            files { "main.cpp" }
            compile_definitions {
                SOURCE_VALUE = 1
                FROM_BASE = 7
            }
        }
    }
}
"#,
    )?;
    let platform = match std::env::consts::OS {
        "windows" => "Windows",
        "macos" => "Mac",
        _ => "Linux",
    };
    let platform = root.path().join("Platform").join(platform);
    fs::create_dir_all(&platform)?;
    fs::write(
        platform.join("FORGE"),
        r#"
extension = new TargetExtension {
    name = "Fixture"
    namespace = "AZ"
    sources {
        new {
            files {
                "platform.cpp"
            }
        }

        new {
            files { "../../main.cpp" }
            compile_definitions {
                SOURCE_VALUE = 2
            }
        }
    }
}
"#,
    )?;
    fs::write(
        root.path().join("main.cpp"),
        "static_assert(SOURCE_VALUE == 2 && FROM_BASE == 7);\nint value();\nint main() { return value(); }\n",
    )?;
    fs::write(
        platform.join("platform.cpp"),
        "#ifdef SOURCE_VALUE\n#error source options leaked from main.cpp\n#endif\nint value() { return 0; }\n",
    )?;
    assert_eq!(
        String::from_utf8_lossy(&run(&platform, &["targets"]).stdout).trim(),
        "AZ/Fixture"
    );
    run(root.path(), &["build", "--target", "AZ/Fixture"]);
    let second = run(root.path(), &["build", "--target", "AZ/Fixture"]);
    assert!(String::from_utf8_lossy(&second.stdout).contains("no work to do"));
    run(root.path(), &["rebuild", "--target", "AZ/Fixture"]);
    let ide = run(root.path(), &["generate"]);
    let solution = String::from_utf8(ide.stdout)?;
    let solution = Path::new(solution.trim());
    let contents = fs::read_to_string(solution)?;
    assert!(contents.contains("Workspace.vcxproj"));
    assert_eq!(contents.matches("<Build Project=\"false\"").count(), 1);
    let before = fs::metadata(solution)?.modified()?;
    let user = solution.with_file_name("Workspace.vcxproj.user");
    fs::write(&user, "local customization")?;
    run(root.path(), &["generate"]);
    assert_eq!(before, fs::metadata(solution)?.modified()?);
    assert_eq!(fs::read_to_string(user)?, "local customization");

    let new = root.path().join("empty");
    fs::create_dir(&new)?;
    run(root.path(), &["check"]);
    fs::write(
        new.join("FORGE"),
        "added = new Library { name = \"Added\"; namespace = \"AZ\"; linkage = Linkage.INTERFACE }\n",
    )?;
    assert!(String::from_utf8_lossy(&run(root.path(), &["targets"]).stdout).contains("AZ/Added"));
    Ok(())
}

#[test]
fn workspace_features_survive_ide_generation_and_keep_variants_separate() -> Result<()> {
    let root = tempfile::tempdir()?;
    let root = root.path();
    fs::write(root.join(".forgeconfig"), "")?;
    fs::write(
        root.join("project.json"),
        r#"{"project_name":"FeatureProbe"}"#,
    )?;
    fs::write(root.join("main.c"), "int main(void) { return 0; }\n")?;
    fs::write(
        root.join("FORGE"),
        r#"
base = new Application {
    name = "Base"
    sources {
        new {
            files {
                "main.c"
            }
        }
    }
}

standalone = new Application {
    name = "Standalone"

    compatibility {
        requires {
            build.features == List("alpha", "standalone")
        }
    }

    sources {
        new {
            files {
                "main.c"
            }
        }
    }
}
"#,
    )?;

    assert_eq!(
        String::from_utf8(run(root, &["targets"]).stdout)?.trim(),
        "Base"
    );
    let default_solution = String::from_utf8(run(root, &["generate"]).stdout)?;
    let enabled = [
        "--feature=standalone",
        "--feature=alpha",
        "--feature=standalone",
    ];
    let selected = run(root, &[&["targets"][..], &enabled].concat());
    assert_eq!(
        String::from_utf8(selected.stdout)?.trim(),
        "Base\nStandalone"
    );

    let solution = String::from_utf8(run(root, &[&["generate"][..], &enabled].concat()).stdout)?;
    assert_ne!(solution, default_solution);
    let workspace = Path::new(solution.trim()).with_file_name("Workspace.vcxproj");
    let commands = fs::read_to_string(workspace)?;
    assert!(commands.contains("--feature=alpha"));
    assert!(commands.contains("--feature=standalone"));
    let reordered = run(
        root,
        &["generate", "--feature=alpha", "--feature=standalone"],
    );
    assert_eq!(String::from_utf8(reordered.stdout)?, solution);
    assert_eq!(
        String::from_utf8(run(root, &["targets"]).stdout)?.trim(),
        "Base"
    );
    Ok(())
}

fn packet_manifest(workspace: &Path) -> Result<std::path::PathBuf> {
    let path = glob::Pattern::escape(&workspace.to_string_lossy().replace('\\', "/"));
    let mut matches = glob::glob(&format!(
        "{path}/Build/Native/*/*/Generated/*/PacketInputs_*.json"
    ))?;
    let manifest = matches
        .next()
        .expect("generated AutoPackets input manifest")?;
    assert!(matches.next().is_none());
    Ok(manifest)
}

#[test]
fn native_auto_packets_regenerates_after_xml_and_template_edits() -> Result<()> {
    let fixture = tempfile::Builder::new()
        .prefix("forge packets fixture ")
        .tempdir()?;
    let root = fixture.path();
    fs::write(root.join(".forgeconfig"), "")?;
    fs::write(
        root.join("project.json"),
        r#"{"project_name":"PacketFixture"}"#,
    )?;
    fs::write(
        root.join("FORGE"),
        r#"
packets = new Application {
    name = "Packets"
    sources {
        new {
            files {
                "main.cpp"
            }
        }

        new AutoPacketsSources {
            dispatcher = true
            files { glob("data/*.AutoPackets.xml") }
            template_directory = "templates"
        }
    }
    tests { ["main"] {} }
}
"#,
    )?;
    fs::create_dir(root.join("data"))?;
    let xml = root.join("data/Test.AutoPackets.xml");
    fs::write(&xml, r#"<PacketGroup Value="&#55;"/>"#)?;
    let templates = root.join("templates");
    fs::create_dir(&templates)?;
    fs::write(
        templates.join("AutoPackets_Header.jinja"),
        "#pragma once\nint packets();\n",
    )?;
    fs::write(
        templates.join("AutoPackets_Inline.jinja"),
        "// Packet inline methods\n",
    )?;
    fs::write(
        templates.join("AutoPackets_Source.jinja"),
        "int {{ dataFiles[0].attrib['Function']|default('packets') }}() { return {% include 'value.jinja' %}; }\n",
    )?;
    fs::write(
        templates.join("AutoPacketDispatcher_Header.jinja"),
        "#pragma once\n#include \"{{ (outputFile|basename).replace('.h', '.inl') }}\"\n",
    )?;
    fs::write(
        templates.join("AutoPacketDispatcher_Inline.jinja"),
        "{% if 'true'|booleanTrue %}inline int dispatch() { return {% include 'value.jinja' %}; }{% endif %}\n",
    )?;
    let value_template = templates.join("value.jinja");
    fs::write(&value_template, "{{ dataFiles[0].attrib['Value'] }}")?;
    fs::write(
        root.join("main.cpp"),
        "#include \"data/Test.AutoPackets.h\"\n#include \"data/Test.AutoPacketDispatcher.h\"\n#include <cstdlib>\nint main(int argc, char** argv) { return argc != 2 || packets() != std::atoi(argv[1]) || dispatch() != packets(); }\n",
    )?;
    let check = |value| run(root, &["test", "--target", "Packets", "--", value]);

    let first = check("7");
    assert!(String::from_utf8_lossy(&first.stdout).contains("AUTOGEN"));
    assert!(String::from_utf8_lossy(&check("7").stdout).contains("no work to do"));
    let outputs = packet_manifest(root)?
        .parent()
        .unwrap()
        .join("Packets/data");
    let header = outputs.join("Test.AutoPackets.h");
    let header_modified = header.metadata()?.modified()?;

    fs::write(&xml, r#"<PacketGroup Value="13"/>"#)?;
    let changed_xml = check("13");
    assert!(String::from_utf8_lossy(&changed_xml.stdout).contains("AUTOGEN"));
    assert_eq!(header.metadata()?.modified()?, header_modified);

    fs::write(&value_template, "{{ dataFiles[0].attrib['Value'] }} + 1")?;
    let changed_template = check("14");
    assert!(String::from_utf8_lossy(&changed_template.stdout).contains("AUTOGEN"));

    let inline = outputs.join("Test.AutoPacketDispatcher.inl");
    fs::remove_file(&inline)?;
    let restored = check("14");
    assert!(String::from_utf8_lossy(&restored.stdout).contains("AUTOGEN"));
    assert!(fs::read_to_string(inline)?.contains("inline int dispatch()"));

    let extra = root.join("data/Extra.AutoPackets.xml");
    fs::write(
        &extra,
        r#"<PacketGroup Value="9" Function="extra_packets"/>"#,
    )?;
    let added = check("14");
    let stdout = String::from_utf8(added.stdout)?;
    assert!(
        stdout
            .lines()
            .any(|line| line.contains("AUTOGEN") && line.contains("Extra.AutoPackets.xml")),
        "{stdout}"
    );
    assert!(
        !stdout
            .lines()
            .any(|line| line.contains("AUTOGEN") && line.contains("Test.AutoPackets.xml")),
        "{stdout}"
    );
    assert!(
        stdout
            .lines()
            .any(|line| line.contains("CXX") && line.contains("Extra.AutoPackets.cpp")),
        "{stdout}"
    );
    fs::remove_file(extra)?;
    check("14");
    assert!(!outputs.join("Extra.AutoPackets.cpp").exists());

    let definition = root.join("FORGE");
    let defaults = fs::read_to_string(&definition)?.replace("        dispatcher = true\n", "");
    fs::write(definition, defaults)?;
    run(root, &["configure", "--target", "Packets"]);
    assert!(!outputs.join("Test.AutoPacketDispatcher.h").exists());
    assert!(!outputs.join("Test.AutoPacketDispatcher.inl").exists());
    assert!(header.is_file());
    Ok(())
}

#[test]
fn target_generated_headers_take_precedence_over_dependencies() -> Result<()> {
    let fixture = tempfile::tempdir()?;
    let root = fixture.path();
    fs::write(root.join(".forgeconfig"), "")?;
    fs::write(root.join("project.json"), r#"{"project_name":"Headers"}"#)?;
    fs::write(
        root.join("FORGE"),
        r#"
dependency = new Library {
    name = "Dependency"
    linkage = Linkage.INTERFACE

    generated_headers {
        new {
            input = "dependency.in"
            name = "SharedName.h"
        }
    }
}

application = new Application {
    name = "Consumer"

    sources {
        new {
            files {
                "main.cpp"
            }
        }
    }

    dependencies {
        private {
            "Dependency"
        }
    }

    generated_headers {
        new {
            input = "consumer.in"
            name = "SharedName.h"
        }
    }
}
"#,
    )?;
    fs::write(
        root.join("dependency.in"),
        "constexpr int Dependency = 1;\n",
    )?;
    fs::write(root.join("consumer.in"), "constexpr int Consumer = 0;\n")?;
    fs::write(
        root.join("main.cpp"),
        "#include <SharedName.h>\nint main() { return Consumer; }\n",
    )?;
    run(root, &["build", "--target", "Consumer"]);
    Ok(())
}

#[test]
fn script_canvas_generated_sources_build_together_and_rebuild_after_an_input_edit() -> Result<()> {
    let fixture = tempfile::tempdir()?;
    let root = fixture.path();
    fs::write(root.join(".forgeconfig"), "")?;
    fs::write(root.join("project.json"), r#"{"project_name":"Canvas"}"#)?;
    fs::write(
        root.join("FORGE"),
        r#"
app = new Application {
    name = "Canvas"
    sources {
        new {
            files { "main.cpp" }
        }
        new ScriptCanvasSources {
            files { "First.ScriptCanvasFunction.xml" }
            template_directory = "Templates"
        }
        new ScriptCanvasSources {
            files { "Second.ScriptCanvasFunction.xml" }
            template_directory = "OtherTemplates"
        }
    }
    tests { ["main"] {} }
}
"#,
    )?;
    fs::create_dir(root.join("Templates"))?;
    fs::write(
        root.join("Templates/ScriptCanvasFunction_Header.jinja"),
        "#pragma once\nint {{ dataFiles[0].attrib['Name'] }}();\n",
    )?;
    fs::write(
        root.join("Templates/ScriptCanvasFunction_Source.jinja"),
        "int {{ dataFiles[0].attrib['Name'] }}() { return {{ dataFiles[0].attrib['Value'] }}; }\n",
    )?;
    fs::create_dir(root.join("OtherTemplates"))?;
    for filename in [
        "ScriptCanvasFunction_Header.jinja",
        "ScriptCanvasFunction_Source.jinja",
    ] {
        fs::copy(
            root.join("Templates").join(filename),
            root.join("OtherTemplates").join(filename),
        )?;
    }
    fs::write(
        root.join("main.cpp"),
        "#include <First.generated.h>\n#include <Second.generated.h>\n#include <cstdlib>\nint main(int argc, char** argv) { return argc != 2 || First() + Second() != std::atoi(argv[1]); }\n",
    )?;
    let first = root.join("First.ScriptCanvasFunction.xml");
    fs::write(&first, r#"<ScriptCanvas Name="First" Value="1"/>"#)?;
    fs::write(
        root.join("Second.ScriptCanvasFunction.xml"),
        r#"<ScriptCanvas Name="Second" Value="2"/>"#,
    )?;

    let check = |value| String::from_utf8(run(root, &["test", "--", value]).stdout);
    let unity = "ScriptCanvasUnity_0.cpp (2 sources)";
    assert!(check("3")?.contains(unity));
    assert!(check("3")?.contains("no work to do"));

    fs::write(&first, r#"<ScriptCanvas Name="First" Value="3"/>"#)?;
    let changed = check("5")?;
    assert_eq!(changed.matches("AUTOGEN").count(), 1, "{changed}");
    assert!(changed.contains(unity), "{changed}");

    let separate = String::from_utf8(run(root, &["test", "--no-unity", "--", "5"]).stdout)?;
    assert!(
        separate
            .lines()
            .any(|line| line.contains("CXX") && line.contains("First.generated.cpp"))
    );
    assert!(
        separate
            .lines()
            .any(|line| line.contains("CXX") && line.contains("Second.generated.cpp"))
    );
    Ok(())
}

#[test]
fn external_project_uses_multiplayer_component_templates() -> Result<()> {
    let fixture = tempfile::tempdir()?;
    let engine = fs::canonicalize(fixture.path())?.join("Engine");
    let project = engine.with_file_name("Project");
    let templates = engine.join("Templates");
    fs::create_dir_all(&templates)?;
    fs::create_dir(&project)?;
    for name in [
        "AutoComponent_Header.jinja",
        "AutoComponent_Source.jinja",
        "AutoComponentTypes_Header.jinja",
        "AutoComponentTypes_Source.jinja",
    ] {
        fs::write(templates.join(name), "")?;
    }

    fs::write(engine.join(".forgeconfig"), "")?;
    fs::write(engine.join("engine.json"), r#"{"engine_name":"Engine"}"#)?;
    fs::write(project.join(".forgeconfig"), "")?;
    fs::write(
        project.join("project.json"),
        r#"{"project_name":"Project"}"#,
    )?;
    fs::write(engine.join("System.AutoComponent.xml"), "<Component/>")?;
    fs::write(project.join("Player.AutoComponent.xml"), "<Component/>")?;
    fs::write(
        engine.join("FORGE"),
        r#"
library = new Library {
name = "Multiplayer.Unified.Static"
namespace = "Gem"

sources {
    new AutoComponentsSources {
        files {
            "System.AutoComponent.xml"
        }

        template_directory = "Templates"
    }
}
}
"#,
    )?;
    fs::write(
        project.join("FORGE"),
        r#"
library = new Library {
name = "Game"

sources {
    new AutoComponentsSources {
        files {
            "Player.AutoComponent.xml"
        }
    }
}

dependencies {
    private {
        "Gem/Multiplayer.Unified.Static"
    }
}
}
"#,
    )?;

    run(
        &engine,
        &[
            "configure",
            "--project",
            project.to_str().unwrap(),
            "--target",
            "Game",
        ],
    );

    let pattern = format!(
        "{}/Engine/Build/**/ComponentInputs_*.json",
        fixture.path().display()
    );
    for path in glob::glob(&pattern)? {
        let job: serde_json::Value = serde_json::from_slice(&fs::read(path?)?)?;
        if job["target"] == "Game" {
            let input = fs::canonicalize(job["inputs"][0].as_str().unwrap())?;
            assert_eq!(input, project.join("Player.AutoComponent.xml"));
            let template = fs::canonicalize(
                job["templates"]["AutoComponent_Header.jinja"]
                    .as_str()
                    .unwrap(),
            )?;
            assert_eq!(template, templates.join("AutoComponent_Header.jinja"));
            return Ok(());
        }
    }
    Err("missing component generator for the external project".into())
}

#[test]
fn script_canvas_node_template_uses_its_api_dependency_templates() -> Result<()> {
    let fixture = tempfile::tempdir()?;
    let root = fs::canonicalize(fixture.path())?;
    fs::write(root.join(".forgeconfig"), "")?;
    fs::write(root.join("project.json"), r#"{"project_name":"Canvas"}"#)?;
    let provider = root.join("Provider");
    let templates = provider.join("templates");
    fs::create_dir_all(&templates)?;
    for family in ["Function", "Nodeable"] {
        for part in ["Header", "Source"] {
            fs::write(
                templates.join(format!("ScriptCanvas{family}_{part}.jinja")),
                "",
            )?;
        }
    }
    fs::write(
        provider.join("Api.ScriptCanvasFunction.xml"),
        "<ScriptCanvas/>",
    )?;
    fs::write(
        provider.join("FORGE"),
        r#"
core = new Library { name = "AzCore"; namespace = "AZ"; linkage = Linkage.INTERFACE }
framework = new Library { name = "AzFramework"; namespace = "AZ"; linkage = Linkage.INTERFACE }
extensions = new Library { name = "ScriptCanvas.Extensions"; namespace = "Gem"; linkage = Linkage.INTERFACE }
api = new Library {
    name = "ScriptCanvas.API"
    namespace = "Gem"
    sources {
        new ScriptCanvasSources {
            files { "Api.ScriptCanvasFunction.xml" }
            template_directory = "templates"
        }
    }
}
"#,
    )?;
    let template =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../Templates/ScriptCanvasNode");
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(template.join("template.json"))?)?;
    let node = root.join("ExternalGem/Code/Source/MyNode");
    for entry in manifest["copyFiles"].as_array().unwrap() {
        let relative = entry["file"].as_str().unwrap();
        let destination = node.join(relative.replace("${Name}", "MyNode"));
        fs::create_dir_all(destination.parent().unwrap())?;
        let mut text = fs::read_to_string(template.join("Template").join(relative))?;
        if entry["isTemplated"] == true {
            text = text
                .replace("${Name}", "MyNode")
                .replace("${SanitizedCppName}", "MyNode");
        }
        fs::write(destination, text)?;
    }
    run(
        fixture.path(),
        &["configure", "--target", "ScriptCanvasNodes/MyNode"],
    );
    let pattern = format!(
        "{}/Build/**/ScriptCanvasInputs_*.json",
        fixture.path().display()
    );
    for manifest in glob::glob(&pattern)? {
        let job: serde_json::Value = serde_json::from_slice(&fs::read(manifest?)?)?;
        if job["target"] == "ScriptCanvasNodes/MyNode" {
            let header = "ScriptCanvasNodeable_Header.jinja";
            assert_eq!(
                fs::canonicalize(job["templates"][header].as_str().unwrap())?,
                templates.join(header)
            );
            assert_eq!(
                fs::canonicalize(job["inputs"][0].as_str().unwrap())?,
                node.join("Source/MyNode.ScriptCanvasNodeable.xml")
            );
            return Ok(());
        }
    }
    Err("missing generator for the instantiated Script Canvas node".into())
}

#[test]
fn script_canvas_generation_is_available_to_consumers_and_rebuilds_on_template_edits() -> Result<()>
{
    let fixture = tempfile::tempdir()?;
    let root = fixture.path();
    fs::write(root.join(".forgeconfig"), "")?;
    fs::write(root.join("project.json"), r#"{"project_name":"Canvas"}"#)?;
    fs::write(
        root.join("FORGE"),
        r#"
support = new Library {
    name = "Canvas"
    linkage = Linkage.STATIC
    sources {
        new ScriptCanvasSources {
            files { glob("Code/Include/*.xml") }
            source_root = "Code"
            template_directory = "templates"
        }
    }
}

application = new Application {
    name = "Consumer"
    sources {
        new {
            files {
                "main.cpp"
            }
        }
    }
    dependencies { private { "Canvas" } }
    tests { ["main"] {} }
}
"#,
    )?;
    let include = root.join("Code/Include");
    let templates = root.join("templates");
    fs::create_dir_all(&include)?;
    fs::create_dir(&templates)?;
    for family in ["Grammar", "Nodeable", "Function"] {
        fs::write(
            include.join(format!("{family}.ScriptCanvas{family}.xml")),
            format!(r#"<Node Name="{family}"/>"#),
        )?;
        fs::write(
            templates.join(format!("ScriptCanvas{family}_Header.jinja")),
            "#pragma once\nint {{ dataFiles[0].attrib.Name }}();\n",
        )?;
        fs::write(
            templates.join(format!("ScriptCanvas{family}_Source.jinja")),
            "int {{ dataFiles[0].attrib.Name }}() { return {% include 'value.jinja' %}; }\n",
        )?;
    }
    let value = templates.join("value.jinja");
    fs::write(&value, "7")?;
    fs::write(
        root.join("main.cpp"),
        r#"#include "Include/Grammar.generated.h"
#include "Include/Nodeable.generated.h"
#include "Include/Function.generated.h"
#include <cstdlib>
int main(int argc, char** argv) {
    return argc != 2 || Grammar() + Nodeable() + Function() != std::atoi(argv[1]);
}
"#,
    )?;
    let check = |sum| run(root, &["test", "--target", "Consumer", "--", sum]);
    assert!(String::from_utf8_lossy(&check("21").stdout).contains("AUTOGEN"));
    assert!(String::from_utf8_lossy(&check("21").stdout).contains("no work to do"));
    fs::write(&value, "11")?;
    assert!(String::from_utf8_lossy(&check("33").stdout).contains("AUTOGEN"));
    Ok(())
}

#[test]
fn renders_shipped_aznetworking_packet_templates() -> Result<()> {
    let fixture = tempfile::tempdir()?;
    let root = fixture.path();
    fs::write(root.join(".forgeconfig"), "")?;
    fs::write(
        root.join("project.json"),
        r#"{"project_name":"PacketTemplates"}"#,
    )?;
    let shipped = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../Code/Framework/AzNetworking/AzNetworking/AutoGen");
    let inputs = root.join("AzNetworking/AutoGen");
    fs::create_dir_all(&inputs)?;
    for file in [
        "CorePackets.AutoPackets.xml",
        "AutoPackets_Header.jinja",
        "AutoPackets_Inline.jinja",
        "AutoPackets_Source.jinja",
    ] {
        fs::copy(shipped.join(file), inputs.join(file))?;
    }
    fs::write(
        root.join("FORGE"),
        r#"
library = new Library {
    name = "NetworkingPackets"
    linkage = Linkage.STATIC
    sources {
        new AutoPacketsSources {
            files { "AzNetworking/AutoGen/CorePackets.AutoPackets.xml" }
            template_directory = "AzNetworking/AutoGen"
        }
    }
}
"#,
    )?;
    run(root, &["configure"]);
    let manifest = packet_manifest(root)?;
    let target_directory = manifest.parent().unwrap();
    let build = target_directory.parent().unwrap().parent().unwrap();
    let output = target_directory.join("Packets/AzNetworking/AutoGen");
    let header = output.join("CorePackets.AutoPackets.h");
    // Build the generated header's Ninja edge without compiling the whole networking library.
    let generation = Command::new(forge::toolchain::find_program("ninja")?)
        .current_dir(build)
        .arg(header.strip_prefix(build)?)
        .output()?;
    assert!(
        generation.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&generation.stdout),
        String::from_utf8_lossy(&generation.stderr)
    );

    let header = fs::read_to_string(header)?;
    assert!(header.contains("namespace CorePackets"));
    assert!(header.contains("class HeartbeatPacket final"));
    assert!(header.contains("#include \"CorePackets.AutoPackets.inl\""));
    let inline = fs::read_to_string(output.join("CorePackets.AutoPackets.inl"))?;
    assert!(inline.contains("HeartbeatPacket::SetRequestResponse(const bool& value)"));
    let source = fs::read_to_string(output.join("CorePackets.AutoPackets.cpp"))?;
    assert!(source.contains("#include \"CorePackets.AutoPackets.h\""));
    assert!(source.contains("serializer.Serialize(m_handshakeBuffer, \"handshakeBuffer\")"));
    Ok(())
}

#[test]
fn gem_owns_runtime_and_editor_products() -> Result<()> {
    let root = tempfile::Builder::new()
        .prefix("forge gem fixture ")
        .tempdir()?;
    fs::write(root.path().join(".forgeconfig"), "")?;
    fs::write(
        root.path().join("project.json"),
        r#"{"project_name":"Fixture"}"#,
    )?;
    fs::write(
        root.path().join("gem.json"),
        r#"{"gem_name":"Fixture","version":"1.0.0"}"#,
    )?;
    fs::write(
        root.path().join("FORGE"),
        r#"
unavailable = new Library {
    name = "Unavailable"
    namespace = "Gem"
    compatibility {
        requires {
            false
        }
    }
    sources {
        new {
            files {
                "missing.cpp"
            }
        }
    }
}

implementation = new Library {
    name = "Fixture.Implementation"
    namespace = "Gem"
    linkage = Linkage.STATIC
    sources {
        new {
            files {
                "implementation.cpp"
            }
        }
    }
}

fixture = new Library {
    name = "Fixture"
    namespace = "Gem"
    sources {
        new {
            files {
                "runtime.cpp"
                "metadata.cpp"
            }
        }
    }
    dependencies {
        private {
            "Gem/Fixture.Implementation"
        }
    }
}

editor = new Library {
    name = "Fixture.Editor"
    namespace = "Gem"
    compatibility {
        monolithic = false

        requires {
            build.host.platform == build.target.platform
        }
    }
    sources {
        new {
            files {
                "editor.cpp"
            }
        }
    }
    dependencies {
        private {
            "Gem/Fixture.Implementation"
        }
    }
}

gem = new Gem {
    name = "Fixture"
    modules {
        [fixture] {
            roles {
                CLIENT
                SERVER
            }
        }

        unavailable

        [editor] {
            roles {
                TOOL
                BUILDER
            }
        }
    }
}

support = new Library {
    name = "FixtureTestSupport"
    namespace = "AZ"
    linkage = Linkage.SHARED
    sources {
        new {
            files {
                "support.cpp"
            }
        }
    }
    dependencies {
        private {
            if (build.monolithic) "Gem/Fixture" else "Gem/Fixture.Implementation"
        }
    }
}
"#,
    )?;
    let outside_module = "
#if defined(O3DE_GEM_NAME) || defined(O3DE_GEM_VERSION)
#error Gem metadata must stay private to its module
#endif
";
    fs::write(
        root.path().join("implementation.cpp"),
        format!("{outside_module}int implementation() {{ return 7; }}\n"),
    )?;
    let metadata = r#"
#include <string_view>
#define STRINGIFY_IMPL(value) #value
#define STRINGIFY(value) STRINGIFY_IMPL(value)
static_assert(std::string_view(STRINGIFY(O3DE_GEM_NAME)) == "Fixture");
static_assert(std::string_view(STRINGIFY(O3DE_GEM_VERSION)) == "1.0.0");
"#;
    let entry = "
#ifdef _WIN32
#define EXPORT __declspec(dllexport)
#else
#define EXPORT
#endif
int implementation();
extern \"C\" EXPORT int fixture_entry() { return implementation(); }
";
    for source in ["runtime.cpp", "editor.cpp"] {
        fs::write(root.path().join(source), format!("{metadata}{entry}"))?;
    }
    fs::write(root.path().join("metadata.cpp"), metadata)?;
    fs::write(
        root.path().join("support.cpp"),
        format!(
            "{outside_module}#ifdef _WIN32\n__declspec(dllexport)\n#endif\nint test_support();\nint implementation();\nint test_support() {{ return implementation(); }}\n"
        ),
    )?;
    let targets = run(root.path(), &["targets"]);
    assert_eq!(
        String::from_utf8_lossy(&targets.stdout).trim(),
        "AZ/FixtureTestSupport\nGem/Fixture\nGem/Fixture.Editor\nGem/Fixture.Implementation"
    );
    let editor = run(
        root.path(),
        &["build", "--no-unity", "--target", "Gem/Fixture.Editor"],
    );
    assert!(
        String::from_utf8_lossy(&editor.stdout)
            .lines()
            .any(|line| line.contains("LINK") && line.contains("Gem/Fixture.Editor "))
    );
    let build = run(root.path(), &["build", "--no-unity"]);
    let output = String::from_utf8_lossy(&build.stdout);
    assert!(
        output
            .lines()
            .any(|line| line.contains("LINK") && line.contains("Gem/Fixture "))
    );
    assert!(
        output
            .lines()
            .any(|line| line.contains("LINK") && line.contains("AZ/FixtureTestSupport "))
    );
    run(root.path(), &["build", "--monolithic"]);
    Ok(())
}

#[test]
fn restricted_contribution_extends_the_same_target() -> Result<()> {
    let root = tempfile::Builder::new()
        .prefix("forge restricted fixture ")
        .tempdir()?;
    fs::write(root.path().join(".forgeconfig"), "")?;
    fs::write(
        root.path().join("engine.json"),
        r#"{"engine_name":"Fixture","restricted":"forge-synthetic-fixture"}"#,
    )?;
    fs::create_dir(root.path().join("Code"))?;
    fs::write(
        root.path().join("Code/FORGE"),
        r#"
optional = new Library { name = "Optional"; namespace = "AZ"; linkage = Linkage.INTERFACE }
unavailable = new Library { name = "Unavailable"; namespace = "AZ"; compatibility { requires { false } }; sources {
        new {
            files {
                "missing.cpp"
            }
        }
    } }
always = new Library { name = "Always"; namespace = "AZ"; linkage = Linkage.INTERFACE }
"#,
    )?;
    let private = root.path().join("restricted/ExampleConsole/Code");
    fs::create_dir_all(&private)?;
    fs::write(
        private.join("FORGE"),
        r#"
extension = new TargetExtension { name = "Optional"; namespace = "AZ"; compatibility { requires { false } } }
"#,
    )?;
    let result = run(root.path(), &["targets", "--platform", "ExampleConsole"]);
    assert_eq!(String::from_utf8(result.stdout)?.trim(), "AZ/Always");

    fs::write(root.path().join(".forgeconfig"), "")?;
    fs::write(
        root.path().join("engine.json"),
        r#"{"engine_name":"Fixture"}"#,
    )?;
    let result = run(root.path(), &["targets", "--platform", "ExampleConsole"]);
    assert_eq!(String::from_utf8(result.stdout)?.trim(), "AZ/Always");

    let public = root.path().join("Code/Platform/ExampleConsole");
    fs::create_dir_all(&public)?;
    fs::write(
        public.join("FORGE"),
        "extension = new TargetExtension { name = \"Optional\"; namespace = \"AZ\"; compatibility { platforms { \"ExampleConsole\" } } }\n",
    )?;
    let result = run(root.path(), &["targets", "--platform", "ExampleConsole"]);
    assert_eq!(
        String::from_utf8(result.stdout)?.trim(),
        "AZ/Always\nAZ/Optional"
    );
    assert!(String::from_utf8(result.stderr)?.contains("takes precedence"));
    Ok(())
}

#[test]
fn check_does_not_wait_for_build_or_definition_cache_locks() -> Result<()> {
    let root = tempfile::tempdir()?;
    fs::write(root.path().join(".forgeconfig"), "")?;
    fs::write(
        root.path().join("project.json"),
        r#"{"project_name":"LockScope"}"#,
    )?;
    fs::write(
        root.path().join("FORGE"),
        r#"
library = new Library {
    name = "Headers"
    linkage = Linkage.INTERFACE
}
"#,
    )?;
    run(root.path(), &["configure", "--offline"]);
    let project_dir = fs::read_dir(root.path().join("Build/Native"))?
        .collect::<std::io::Result<Vec<_>>>()?
        .into_iter()
        .find(|entry| entry.file_name() != "Definitions")
        .ok_or("missing project build directory")?;
    let build_dir = fs::read_dir(project_dir.path())?
        .next()
        .ok_or("missing native build directory")??;
    let lock = forge::ninja::BuildDirectory::open(&build_dir.path())?;
    let cache_lock =
        forge::ninja::BuildDirectory::open(&root.path().join("Build/Native/Definitions"))?;

    let (done, result) = std::sync::mpsc::channel();
    std::thread::scope(|scope| -> Result<()> {
        scope.spawn(|| {
            let output = Command::new(env!("CARGO_BIN_EXE_Forge"))
                .current_dir(root.path())
                .arg("check")
                .output();
            let _ = done.send(output);
        });
        let output = result.recv_timeout(Duration::from_secs(5));
        drop(lock);
        drop(cache_lock);
        let output = output.map_err(|_| "check waited for a build or definition-cache lock")??;
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(())
    })
}

#[cfg(windows)]
#[test]
fn configure_reuses_evaluated_definitions_when_a_cache_file_is_locked() -> Result<()> {
    use std::os::windows::fs::OpenOptionsExt;

    let root = tempfile::tempdir()?;
    fs::write(root.path().join(".forgeconfig"), "")?;
    fs::write(
        root.path().join("project.json"),
        r#"{"project_name":"LockedDefinitions"}"#,
    )?;
    fs::write(
        root.path().join("FORGE"),
        r#"library = new Library { name = "Headers"; linkage = Linkage.INTERFACE }"#,
    )?;
    run(root.path(), &["configure", "--offline"]);
    let entry = fs::read_dir(root.path().join("Build/Native/Definitions"))?
        .next()
        .ok_or("missing cached definition")??;
    let _locked = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(entry.path())?;

    run(
        root.path(),
        &["configure", "--offline", "--target", "Headers"],
    );
    Ok(())
}

#[test]
fn watch_updates_definitions_without_compiling() -> Result<()> {
    let root = tempfile::Builder::new()
        .prefix(".forge watch fixture ")
        .tempdir()?;
    fs::write(root.path().join(".forgeconfig"), "")?;
    fs::write(
        root.path().join("project.json"),
        r#"{"project_name":"Fixture"}"#,
    )?;
    let definition = root.path().join("FORGE");
    fs::write(
        &definition,
        "application = new Application { name = \"Original\"; namespace = \"AZ\"; sources {\n        new {\n            files {\n                \"main.cpp\"\n            }\n        }\n    } }\n",
    )?;
    fs::write(root.path().join("main.cpp"), "int main() { return 0; }\n")?;
    let mut watcher = Command::new(env!("CARGO_BIN_EXE_Forge"))
        .current_dir(root.path())
        .arg("watch")
        .spawn()?;
    let cache = root.path().join("Build/Native/Definitions");
    let count = || {
        fs::read_dir(&cache)
            .ok()
            .into_iter()
            .flatten()
            .flatten()
            .filter(|entry| {
                entry
                    .path()
                    .extension()
                    .is_some_and(|extension| extension == "json")
            })
            .count()
    };
    let wait_for = |desired| {
        let deadline = Instant::now() + Duration::from_secs(5);
        while count() < desired && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(25));
        }
        count() == desired
    };
    let result = (|| -> Result<()> {
        if !wait_for(1) {
            return Err("watch did not index the initial definition".into());
        }
        forge::ninja::write_changed(
                &definition,
                b"application = new Application { name = \"Updated\"; namespace = \"AZ\"; sources {\n        new {\n            files {\n                \"main.cpp\"\n            }\n        }\n    } }\n",
            )?;
        if !wait_for(2) {
            return Err("watch did not index the atomically replaced definition".into());
        }
        for tuple in fs::read_dir(root.path().join("Build/Native"))? {
            let tuple = tuple?;
            if tuple.file_name() != "Definitions" {
                assert!(
                    fs::read_dir(tuple.path())?.all(|directory| {
                        !directory.unwrap().path().join("build.ninja").exists()
                    })
                );
            }
        }
        Ok(())
    })();
    watcher.kill()?;
    watcher.wait()?;
    result
}

#[test]
fn multiplayer_components_generate_rpc_code_and_one_shared_registry() -> Result<()> {
    let fixture = tempfile::tempdir()?;
    let root = fixture.path();
    fs::write(root.join(".forgeconfig"), "")?;
    fs::write(
        root.join("project.json"),
        r#"{"project_name":"MultiplayerFixture"}"#,
    )?;
    fs::write(
        root.join("FORGE"),
        r#"
components = new Library {
    name = "MultiplayerFixture"
    linkage = Linkage.STATIC
    sources {
        new AutoComponentsSources {
            source_root = "Code"
            files { glob("Code/**/*.AutoComponent.xml") }
            template_directory = "templates"
        }
    }
}
"#,
    )?;
    let multiplayer =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../Gems/Multiplayer/Code");
    let templates = root.join("templates");
    fs::create_dir(&templates)?;
    for template in fs::read_dir(multiplayer.join("Include/Multiplayer/AutoGen"))? {
        let template = template?;
        fs::copy(template.path(), templates.join(template.file_name()))?;
    }
    for (subdirectory, component) in [
        ("First", "RpcUnitTesterComponent"),
        ("Second", "TestMultiplayerComponent"),
    ] {
        let directory = root.join("Code").join(subdirectory);
        fs::create_dir_all(&directory)?;
        let file = format!("{component}.AutoComponent.xml");
        fs::copy(
            multiplayer.join("Tests/AutoGen").join(&file),
            directory.join(file),
        )?;
    }
    run(root, &["configure", "--offline"]);
    let path = glob::Pattern::escape(&root.to_string_lossy().replace('\\', "/"));
    let manifest = glob::glob(&format!(
        "{path}/Build/Native/*/*/Generated/*/ComponentInputs_*.json"
    ))?
    .next()
    .expect("generated AutoComponents manifest")?;
    let target = manifest.parent().unwrap();
    let build = target.parent().unwrap().parent().unwrap();
    let components = target.join("Components");
    let registry = components.join("AutoComponentTypes.cpp");
    let generate = || {
        Command::new(forge::toolchain::find_program("ninja").unwrap())
            .current_dir(build)
            .arg(registry.strip_prefix(build).unwrap())
            .arg(
                components
                    .join("First/RpcUnitTesterComponent.AutoComponent.cpp")
                    .strip_prefix(build)
                    .unwrap(),
            )
            .output()
    };
    let initial = generate()?;
    assert!(initial.status.success(), "{initial:?}");
    let source =
        fs::read_to_string(components.join("First/RpcUnitTesterComponent.AutoComponent.cpp"))?;
    assert!(source.contains("AZ::HashValue64{ 0xdc6b5eae854db873 }"));
    assert!(source.contains("m_controller->HandleRPC_ServerToAuthority(invokingConnection);"));
    let registration = fs::read_to_string(&registry)?;
    let rpc = registration
        .find("RpcUnitTesterComponent::CreateDescriptor()")
        .unwrap();
    let test = registration
        .find("TestMultiplayerComponent::CreateDescriptor()")
        .unwrap();
    assert!(rpc < test);
    assert!(String::from_utf8_lossy(&generate()?.stdout).contains("no work to do"));
    Ok(())
}
