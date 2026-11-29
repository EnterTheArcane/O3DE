// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::fs;
use std::path::Path;
use std::process::{Command, Output};
use std::time::{Duration, Instant};

use o3b::Result;
use o3b::frontend::{BuildContext, evaluate};
use o3b::model::{Kind, Role};
use o3b::toolchain::Architecture;

const CONTEXT: BuildContext<'static> = BuildContext {
    host_platform: "Windows",
    target_platform: "Windows",
    architecture: Architecture::X64,
    configuration: "Profile",
    monolithic: false,
    direct3d12_available: true,
    linux_window_manager: o3b::frontend::LinuxWindowManager::Xcb,
};

fn run(workspace: &Path, args: &[&str]) -> Output {
    let output = Command::new(env!("CARGO_BIN_EXE_O3B"))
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
fn architecture_aliases_expose_only_canonical_names_to_pkl() -> Result<()> {
    let root = tempfile::tempdir()?;
    fs::write(
        root.path().join("project.json"),
        r#"{"project_name":"Architectures"}"#,
    )?;
    fs::write(
        root.path().join("O3B"),
        r#"
library = new Library {
    name = build.architecture
    linkage = "interface"
}
"#,
    )?;
    let default = run(root.path(), &["targets"]);
    assert_eq!(
        String::from_utf8(default.stdout)?.trim(),
        Architecture::host()?.name()
    );

    for (input, name) in [
        ("x64", "x64"),
        ("x86_64", "x64"),
        ("AMD64", "x64"),
        ("a64", "a64"),
        ("aarch64", "a64"),
        ("ARM64", "a64"),
        ("w32", "w32"),
        ("wasm32", "w32"),
        ("w64", "w64"),
        ("wasm64", "w64"),
    ] {
        let output = run(root.path(), &["targets", "--arch", input]);
        assert_eq!(String::from_utf8(output.stdout)?.trim(), name, "{input}");
    }
    let invalid = Command::new(env!("CARGO_BIN_EXE_O3B"))
        .current_dir(root.path())
        .args(["targets", "--arch", "invalid"])
        .output()?;
    assert!(!invalid.status.success());
    assert!(String::from_utf8(invalid.stderr)?.contains("x64, a64, w32, w64"));
    Ok(())
}

#[test]
fn named_targets_and_conditions() -> Result<()> {
    let targets = evaluate(
        Path::new("O3B"),
        r#"local base = "shared.cpp"
example = new Library {
  name = "Example"
  namespace = "AZ/Framework"
  dependencies {
    private { "AZ/Internal" }
    public { "AZ/Public" }
  }
  sources {
    base
    when (build.target_platform == "Windows") { "windows.cpp" }
  }
}
// Final comment has no newline"#,
        &CONTEXT,
    )?;
    let target = &targets["AZ/Framework/Example"].target;
    assert!(!targets.contains_key("example"));
    assert!(targets["AZ/Framework/Example"].automatic_linkage);
    assert!(targets["AZ/Framework/Example"].source.is_none());
    assert!(target.attribution.is_none());
    assert_eq!(target.dependencies.private, ["AZ/Internal"]);
    assert_eq!(target.dependencies.public, ["AZ/Public"]);
    assert_eq!(
        target.sources,
        [Path::new("shared.cpp"), Path::new("windows.cpp")]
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

    source_options {
        when (build.architecture == Architecture.X64 && build.configuration == Configuration.PROFILE) {
            new {
                files {
                    "support.cpp"
                }
                optimization = Optimization.SIZE
            }
        }
    }
}

gem = new Gem {
    name = "Example"
    sources {
        "Example.cpp"
    }
    roles {
        GemRole.HEADLESS_SERVER
    }
}
"#;
    let declarations = evaluate(Path::new("O3B"), source, &CONTEXT)?;
    assert!(!declarations["Support"].automatic_linkage);
    assert_eq!(declarations["Support"].target.kind, Kind::Static);
    assert_eq!(declarations["Support"].target.source_options.len(), 1);
    assert_eq!(
        declarations["Example"].module.as_ref().unwrap().roles,
        [Role::HeadlessServer]
    );

    let literal_source = source
        .replace("Linkage.STATIC", "\"static\"")
        .replace("Optimization.SPEED", "\"speed\"")
        .replace("Optimization.SIZE", "\"size\"")
        .replace("Architecture.X64", "\"x64\"")
        .replace("Configuration.PROFILE", "\"Profile\"")
        .replace("GemRole.HEADLESS_SERVER", "\"headless_server\"");
    assert_eq!(
        serde_json::to_value(&declarations)?,
        serde_json::to_value(evaluate(Path::new("O3B"), &literal_source, &CONTEXT)?)?
    );
    for invalid in ["Linkage.UNKNOWN", "\"unknown\"", "Optimization.NONE"] {
        assert!(
            evaluate(
                Path::new("O3B"),
                &source.replace("Linkage.STATIC", invalid),
                &CONTEXT,
            )
            .is_err(),
            "unexpectedly accepted linkage = {invalid}"
        );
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
        let diagnostic = evaluate(Path::new("O3B"), source, &CONTEXT).err().unwrap();
        assert!(diagnostic.to_string().contains(expected), "{diagnostic}");
    }
}

#[test]
fn typed_sources_compose_and_round_trip_through_the_worker_format() -> Result<()> {
    let declarations = evaluate(
        Path::new("O3B"),
        r#"
local upstream: Source = new {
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
    assert_eq!(encoded["Runtime"]["source"].as_array().unwrap().len(), 1);
    assert_eq!(encoded["Support"]["source"][0]["kind"], "github");
    assert_eq!(encoded["Support"]["source"][1]["kind"], "patch");
    assert_eq!(encoded["Support"]["source"][2]["kind"], "move");
    assert_eq!(encoded["Tests"]["source"][1]["to"], "include/mikktspace.h");
    assert_eq!(encoded["Tests"]["target"]["attribution"]["license"], "Zlib");
    let decoded: std::collections::BTreeMap<String, o3b::frontend::Declaration> =
        serde_json::from_value(encoded.clone())?;
    assert_eq!(serde_json::to_value(decoded)?, encoded);
    assert!(serde_json::from_str::<o3b::packages::Source>(r#"[{"kind":"unregistered"}]"#).is_err());
    assert!(
        serde_json::from_str::<o3b::packages::Source>(r#"[{"kind":"move","from":"a"}]"#).is_err()
    );
    Ok(())
}

#[test]
fn native_library_linkage_follows_build_mode_and_explicit_overrides() -> Result<()> {
    let root = tempfile::tempdir()?;
    fs::write(
        root.path().join("project.json"),
        r#"{"project_name":"LinkagePolicy"}"#,
    )?;
    fs::write(
        root.path().join("O3B"),
        r#"
runtime = new Library {
  name = "Runtime"
  sources { "probe.cpp" }
  compile_definitions {
    private {
      when (build.monolithic) { "EXPECT_MONOLITHIC" }
    }
  }
}
support = new Library {
  name = "Support"
  linkage = Linkage.STATIC
  sources { "support.cpp" }
}
plugin = new Library {
  name = "Plugin"
  linkage = Linkage.SHARED
  sources { "support.cpp" }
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
    for configuration in ["Profile", "Release"] {
        let context = BuildContext {
            configuration,
            ..CONTEXT
        };
        let mut workspace = o3b::model::Workspace::default();
        let declarations = evaluate(Path::new("O3B"), source, &context)?;
        workspace.targets = declarations
            .into_iter()
            .map(|(name, declaration)| (name, declaration.target))
            .collect();
        let own = workspace.compile_usage("Definitions")?.definitions;
        let consumer = workspace.compile_usage("Probe")?.definitions;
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
                configuration == "Profile"
            );
            assert_eq!(
                definitions.contains(&"TRACE_LEVEL=3".into()),
                configuration == "Profile"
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
        let diagnostic = evaluate(Path::new("O3B"), &source, &CONTEXT)
            .err()
            .expect(definitions)
            .to_string();
        assert!(diagnostic.contains(expected), "{definitions}: {diagnostic}");
    }
}

#[test]
fn compiler_receives_exact_definition_values() -> Result<()> {
    let root = tempfile::tempdir()?;
    fs::write(
        root.path().join("project.json"),
        r#"{"project_name":"MacroProbe"}"#,
    )?;
    fs::write(
        root.path().join("O3B"),
        r#"
application = new Application {
    name = "MacroProbe"
    sources {
        "probe.cpp"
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
    fs::write(
        root.path().join("project.json"),
        r#"{"project_name":"MacroConflict"}"#,
    )?;
    fs::write(
        root.path().join("O3B"),
        r#"
library = new Library {
  name = "Upstream"
  linkage = "interface"
  compile_definitions { interface { VALUE = 1 } }
}
application = new Application {
  name = "Probe"
  compile_definitions { private { VALUE = 0 } }
  dependencies { private { "Upstream" } }
}
"#,
    )?;
    let output = Command::new(env!("CARGO_BIN_EXE_O3B"))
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
fn source_options_merge_without_leaking_into_unity_batches_or_precompiled_headers() -> Result<()> {
    let root = tempfile::Builder::new()
        .prefix("o3b source options ")
        .tempdir()?;
    fs::write(
        root.path().join("project.json"),
        r#"{"project_name":"SourceOptionsProbe"}"#,
    )?;
    fs::write(
        root.path().join("O3B"),
        r#"
application = new Application {
    name = "SourceOptionsProbe"
    optimization = "speed"
    sources {
        "main.cpp"
        "plain.cpp"
        "src/special.cpp"
        "src/nested/other.cpp"
    }
    staged_sources {
        "staged.c"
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
    source_options {
        new {
            files {
                "src/**/*.cpp"
                "src/special.cpp"
            }
            compile_definitions {
                VALUE = 2
            }
            include_directories {
                "extra"
            }
            compile_options {
                if (build.target_platform == "Windows") "/DOPTION_FLAG=7" else "-DOPTION_FLAG=7"
            }
            when (build.configuration == "Debug") {
                optimization = "none"
            }
        }
        when (build.configuration == "Debug") {
            new {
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
            unity {
            enabled = build.configuration == "Debug"
            }
        }
        new {
            files {
                "staged.c"
            }
            compile_c_as_cpp = true
            precompiled_header {
                disabled = true
            }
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
        assert!(output.contains("unity_0.cpp"), "{output}");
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
        let directory = fs::read_dir(root.path().join("build/o3b"))?
            .filter_map(std::result::Result::ok)
            .flat_map(|entry| fs::read_dir(entry.path()).into_iter().flatten().flatten())
            .map(|entry| entry.path())
            .find(|path| {
                path.to_string_lossy()
                    .ends_with(&format!("-{configuration}-unity"))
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
fn source_options_reject_a_file_outside_the_target_sources() -> Result<()> {
    let root = tempfile::tempdir()?;
    fs::write(
        root.path().join("project.json"),
        r#"{"project_name":"SourceSelection"}"#,
    )?;
    fs::write(root.path().join("unlisted.cpp"), "")?;
    fs::write(
        root.path().join("O3B"),
        r#"
application = new Application {
    name = "SourceSelection"
    source_options {
        new {
            files {
                "unlisted.cpp"
            }
            optimization = "none"
        }
    }
}
"#,
    )?;
    let output = Command::new(env!("CARGO_BIN_EXE_O3B"))
        .current_dir(root.path())
        .arg("check")
        .output()?;
    let diagnostic = String::from_utf8(output.stderr)?;
    assert!(!output.status.success());
    assert!(
        diagnostic.contains("source_options selects a file outside the target sources"),
        "{diagnostic}"
    );
    Ok(())
}

#[test]
fn rejects_external_reads_in_interpolation() {
    let error = evaluate(
        Path::new("O3B"),
        r#"example = new Library { name = "Example"; namespace = "AZ"; sources { "\(read?("env:PATH"))" } }"#,
        &CONTEXT,
    )
    .err()
    .expect("resource access must be rejected");
    assert!(
        error
            .to_string()
            .contains("outside the O3B definition profile")
    );
}

#[test]
fn cli_discovers_platform_extensions_and_rebuilds() -> Result<()> {
    let root = tempfile::Builder::new()
        .prefix("o3b frontend fixture ")
        .tempdir()?;
    fs::write(
        root.path().join("project.json"),
        r#"{"project_name":"Fixture"}"#,
    )?;
    fs::write(
        root.path().join("O3B"),
        r#"
fixture = new Application {
    name = "Fixture"
    namespace = "AZ"
    sources { "main.cpp" }
    source_options {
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
        platform.join("O3B"),
        r#"
extension = new TargetExtension {
    name = "Fixture"
    namespace = "AZ"
    sources { "platform.cpp" }
    source_options {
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
        new.join("O3B"),
        "added = new Library { name = \"Added\"; namespace = \"AZ\"; linkage = \"interface\" }\n",
    )?;
    assert!(String::from_utf8_lossy(&run(root.path(), &["targets"]).stdout).contains("AZ/Added"));
    Ok(())
}

fn packet_manifest(workspace: &Path) -> Result<std::path::PathBuf> {
    let path = glob::Pattern::escape(&workspace.to_string_lossy().replace('\\', "/"));
    let mut matches = glob::glob(&format!(
        "{path}/build/o3b/*/*/generated/*/packet_inputs.json"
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
        .prefix("o3b packets fixture ")
        .tempdir()?;
    let root = fixture.path();
    fs::write(
        root.join("project.json"),
        r#"{"project_name":"PacketFixture"}"#,
    )?;
    fs::write(
        root.join("O3B"),
        r#"
packets = new Application {
    name = "Packets"
    sources { "main.cpp" }
    auto_packets {
        inputs { glob("data/*.AutoPackets.xml") }
        template_directory = "templates"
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
        "int packets() { return {% include 'value.jinja' %}; }\n",
    )?;
    let value_template = templates.join("value.jinja");
    fs::write(&value_template, "{{ dataFiles[0].attrib['Value'] }}")?;
    fs::write(
        root.join("main.cpp"),
        "#include \"data/Test.AutoPackets.h\"\n#include <cstdlib>\nint main(int argc, char** argv) { return argc != 2 || packets() != std::atoi(argv[1]); }\n",
    )?;
    let check = |value| run(root, &["test", "--target", "Packets", "--", value]);

    let first = check("7");
    assert!(String::from_utf8_lossy(&first.stdout).contains("AUTOGEN"));
    assert!(String::from_utf8_lossy(&check("7").stdout).contains("no work to do"));
    let outputs = packet_manifest(root)?
        .parent()
        .unwrap()
        .join("packets/data");
    let header = outputs.join("Test.AutoPackets.h");
    let header_modified = header.metadata()?.modified()?;

    fs::write(&xml, r#"<PacketGroup Value="13"/>"#)?;
    let changed_xml = check("13");
    assert!(String::from_utf8_lossy(&changed_xml.stdout).contains("AUTOGEN"));
    assert_eq!(header.metadata()?.modified()?, header_modified);

    fs::write(&value_template, "{{ dataFiles[0].attrib['Value'] }} + 1")?;
    let changed_template = check("14");
    assert!(String::from_utf8_lossy(&changed_template.stdout).contains("AUTOGEN"));

    let inline = outputs.join("Test.AutoPackets.inl");
    fs::remove_file(&inline)?;
    let restored = check("14");
    assert!(String::from_utf8_lossy(&restored.stdout).contains("AUTOGEN"));
    assert!(fs::read_to_string(inline)?.contains("Packet inline methods"));
    Ok(())
}

#[test]
fn renders_shipped_aznetworking_packet_templates() -> Result<()> {
    let fixture = tempfile::tempdir()?;
    let root = fixture.path();
    fs::write(
        root.join("project.json"),
        r#"{"project_name":"PacketTemplates"}"#,
    )?;
    let shipped = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../Code/Framework/AzNetworking/AzNetworking/AutoGen");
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
        root.join("O3B"),
        r#"
library = new Library {
    name = "NetworkingPackets"
    linkage = "static"
    auto_packets {
        inputs { "AzNetworking/AutoGen/CorePackets.AutoPackets.xml" }
        template_directory = "AzNetworking/AutoGen"
    }
}
"#,
    )?;
    run(root, &["configure"]);
    let manifest = packet_manifest(root)?;
    let target_directory = manifest.parent().unwrap();
    let build = target_directory.parent().unwrap().parent().unwrap();
    let output = target_directory.join("packets/AzNetworking/AutoGen");
    let header = output.join("CorePackets.AutoPackets.h");
    // Build the generated header's Ninja edge without compiling the whole networking library.
    let generation = Command::new(o3b::toolchain::find_program("ninja")?)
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
        .prefix("o3b gem fixture ")
        .tempdir()?;
    fs::write(
        root.path().join("project.json"),
        r#"{"project_name":"Fixture"}"#,
    )?;
    fs::write(
        root.path().join("gem.json"),
        r#"{"gem_name":"Fixture","version":"1.0.0"}"#,
    )?;
    fs::write(
        root.path().join("O3B"),
        r#"
unavailable = new Gem {
    name = "Unavailable"
    namespace = "Gem"
    available = false
    sources {
        "missing.cpp"
    }
    implementation {
        sources {
            "missing_implementation.cpp"
        }
    }
}

fixture = new Gem {
    name = "Fixture"
    namespace = "Gem"
    roles {
        GemRole.CLIENT
        GemRole.SERVER
    }
    sources {
        "runtime.cpp"
        "metadata.cpp"
    }
    implementation {
        sources {
            "implementation.cpp"
        }
    }
    editor = new {
        roles {
            GemRole.TOOL
            GemRole.BUILDER
        }
        sources {
            "editor.cpp"
        }
        uses_runtime_implementation = true
    }
}

support = new Library {
    name = "FixtureTestSupport"
    namespace = "AZ"
    linkage = Linkage.SHARED
    sources {
        "support.cpp"
    }
    when (build.monolithic) {
        dependencies {
            private {
                "Gem/Fixture"
            }
        }
    } else {
        gem_implementations {
            "Gem/Fixture"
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
        "AZ/FixtureTestSupport\nGem/Fixture"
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
            .any(|line| line.contains("LINK") && line.contains("Gem/Fixture.Editor "))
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
        .prefix("o3b restricted fixture ")
        .tempdir()?;
    fs::write(
        root.path().join("engine.json"),
        r#"{"engine_name":"Fixture","restricted":"o3b-synthetic-fixture"}"#,
    )?;
    fs::create_dir(root.path().join("Code"))?;
    fs::write(
        root.path().join("Code/O3B"),
        r#"
optional = new Library { name = "Optional"; namespace = "AZ"; linkage = "interface"; available = false }
unavailable = new Library { name = "Unavailable"; namespace = "AZ"; available = false; sources { "missing.cpp" } }
always = new Library { name = "Always"; namespace = "AZ"; linkage = "interface" }
"#,
    )?;
    let private = root.path().join("restricted/ExampleConsole/Code");
    fs::create_dir_all(&private)?;
    fs::write(
        private.join("O3B"),
        r#"
extension = new TargetExtension { name = "Optional"; namespace = "AZ"; available = false }
"#,
    )?;
    let result = run(root.path(), &["targets", "--platform", "ExampleConsole"]);
    assert_eq!(String::from_utf8(result.stdout)?.trim(), "AZ/Always");

    let public = root.path().join("Code/Platform/ExampleConsole");
    fs::create_dir_all(&public)?;
    fs::write(
        public.join("O3B"),
        "extension = new TargetExtension { name = \"Optional\"; namespace = \"AZ\"; available = true }\n",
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
fn watch_updates_definitions_without_compiling() -> Result<()> {
    let root = tempfile::Builder::new()
        .prefix(".o3b watch fixture ")
        .tempdir()?;
    fs::write(
        root.path().join("project.json"),
        r#"{"project_name":"Fixture"}"#,
    )?;
    let definition = root.path().join("O3B");
    fs::write(
        &definition,
        "application = new Application { name = \"Original\"; namespace = \"AZ\"; sources { \"main.cpp\" } }\n",
    )?;
    fs::write(root.path().join("main.cpp"), "int main() { return 0; }\n")?;
    let mut watcher = Command::new(env!("CARGO_BIN_EXE_O3B"))
        .current_dir(root.path())
        .arg("watch")
        .spawn()?;
    let cache = root.path().join("build/o3b/definitions");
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
        o3b::ninja::write_changed(
                &definition,
                b"application = new Application { name = \"Updated\"; namespace = \"AZ\"; sources { \"main.cpp\" } }\n",
            )?;
        if !wait_for(2) {
            return Err("watch did not index the atomically replaced definition".into());
        }
        for tuple in fs::read_dir(root.path().join("build/o3b"))? {
            let tuple = tuple?;
            if tuple.file_name() != "definitions" {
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
