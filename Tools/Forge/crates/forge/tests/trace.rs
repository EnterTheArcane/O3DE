// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::path::Path;
use std::process::Command;

use forge::Result;
use serde_json::Value;

fn worker_events(trace: &Path) -> Result<Vec<Value>> {
    let prefix = format!("{}.pkl-", trace.file_name().unwrap().to_string_lossy());
    let mut events = Vec::new();
    for entry in fs::read_dir(trace.parent().unwrap())? {
        let entry = entry?;
        if entry.file_name().to_string_lossy().starts_with(&prefix) {
            let worker: Vec<Value> = serde_json::from_reader(File::open(entry.path())?)?;
            events.extend(worker);
        }
    }
    Ok(events)
}

fn span_count(events: &[Value], name: &str) -> usize {
    events
        .iter()
        .filter(|event| event["ph"] == "B" && event["name"] == name)
        .count()
}

#[test]
fn traces_commands_and_flushes_when_a_command_fails() -> Result<()> {
    let workspace = tempfile::tempdir()?;
    let root = workspace.path();
    fs::write(root.join(".forgeconfig"), "")?;
    fs::write(
        root.join("project.json"),
        r#"{"project_name":"TraceFixture"}"#,
    )?;
    fs::write(root.join("main.cpp"), "int main() { return 0; }\n")?;
    fs::write(
        root.join("FORGE"),
        r#"
application = new Application {
    name = "TraceFixture"

    sources {
        new {
            files {
                "main.cpp"
            }
        }
    }
}
"#,
    )?;

    for (command, target, phase, executor) in [
        ("check", "TraceFixture", "graph.validate", None),
        ("fetch", "TraceFixture", "packages.prepare", None),
        ("build", "TraceFixture", "native.run", None),
        ("build", "TraceFixture", "ninja.run", Some("ninja")),
        ("generate", "TraceFixture", "ide.render", None),
        ("check", "Missing", "workspace.load", None),
    ] {
        let trace = root.join("trace.json");
        let mut runner = Command::new(env!("CARGO_BIN_EXE_Forge"));
        runner
            .current_dir(root)
            .arg("--trace")
            .arg(&trace)
            .args([command, "--target", target]);
        if command != "check" {
            runner.arg("--offline");
        }
        if let Some(executor) = executor {
            runner.args(["--executor", executor]);
        }
        if command == "generate" || (command == "check" && target == "TraceFixture") {
            runner.arg("--timings");
        }
        let output = runner.output()?;
        assert_eq!(
            output.status.success(),
            target != "Missing",
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let events: Vec<Value> = serde_json::from_reader(File::open(&trace)?)?;
        assert!(
            events.iter().any(|event| {
                event["name"] == "cli.invocation" && event["args"]["command"] == command
            }),
            "{command} did not include the top-level command span"
        );
        assert!(
            events.iter().any(|event| event["name"] == phase),
            "{command} did not include phase {phase}"
        );
        if command == "check" && target == "TraceFixture" {
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(stderr.contains("graph.validate"), "{stderr}");
            assert!(!stderr.contains("pkl.lex"), "{stderr}");
            assert!(span_count(&events, "pkl.lex") > 0);
            let worker_events = worker_events(&trace)?;
            for phase in [
                "pkl.lex",
                "pkl.parse",
                "pkl.eval_prepared",
                "pkl.eval_module",
                "pkl.to_json",
            ] {
                assert!(
                    worker_events.iter().any(|event| event["name"] == phase),
                    "evaluator trace did not include phase {phase}"
                );
            }
        }
        if command == "generate" {
            assert!(String::from_utf8_lossy(&output.stderr).contains("time.busy"));
            let stdout = String::from_utf8(output.stdout)?;
            assert_eq!(stdout.lines().count(), 1, "{stdout}");
            assert!(stdout.trim().ends_with("Workspace.slnx"), "{stdout}");
        }
    }
    let timed = Command::new(env!("CARGO_BIN_EXE_Forge"))
        .current_dir(root)
        .args(["check", "--timings"])
        .output()?;
    assert!(timed.status.success());
    assert!(timed.stdout.is_empty());
    let stderr = String::from_utf8_lossy(&timed.stderr);
    assert!(stderr.contains("graph.validate"));
    assert!(stderr.contains("time.busy"));
    Ok(())
}

#[test]
fn aggregate_tests_prepare_only_the_selected_dependency_graph_once() -> Result<()> {
    let workspace = tempfile::tempdir()?;
    let root = workspace.path();
    fs::write(root.join(".forgeconfig"), "")?;
    fs::write(root.join("project.json"), r#"{"project_name":"Suites"}"#)?;
    fs::write(root.join("main.cpp"), "int main() { return 0; }\n")?;
    fs::write(
        root.join("FORGE"),
        r#"
shared = new Library {
    name = "Shared"
    linkage = Linkage.INTERFACE
}

first = new Application {
    name = "First"

    sources {
        new {
            files {
                "main.cpp"
            }
        }
    }

    dependencies {
        private {
            "Shared"
        }
    }

    tests {
        ["main"] {}
    }
}

second = new Application {
    name = "Second"
    sources = first.sources
    dependencies = first.dependencies
    tests = first.tests
}

unselected = new Library {
    name = "Uninstalled"
    linkage = Linkage.STATIC
    prebuilt_file = "missing.a"
}
"#,
    )?;
    let trace = root.join("suites.json");
    let output = Command::new(env!("CARGO_BIN_EXE_Forge"))
        .current_dir(root)
        .args(["test", "--offline", "--trace"])
        .arg(&trace)
        .output()?;
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8(output.stdout)?;
    for test in ["First", "Second"] {
        assert!(
            stdout.contains(&format!("[TEST] {test} (main)")),
            "{stdout}"
        );
    }
    let events: Vec<Value> = serde_json::from_reader(File::open(trace)?)?;
    assert_eq!(span_count(&events, "packages.prepare"), 1);
    assert_eq!(span_count(&events, "workspace.validate_installed"), 1);
    Ok(())
}

#[test]
fn generate_reads_and_prepares_a_recipe_once_across_variants() -> Result<()> {
    let workspace = tempfile::tempdir()?;
    let root = workspace.path();
    fs::write(root.join(".forgeconfig"), "")?;
    fs::write(
        root.join("project.json"),
        r#"{"project_name":"VariantFixture"}"#,
    )?;
    fs::write(root.join("main.cpp"), "int main() { return 0; }\n")?;
    fs::write(
        root.join("FORGE"),
        r#"
application = new Application {
    name = "VariantFixture"

    sources {
        new {
            files {
                "main.cpp"
            }
        }
    }

    compile_definitions {
        private {
            CONFIGURATION_NAME = "\(build.configuration)"
        }
    }
}
"#,
    )?;
    fs::create_dir(root.join("PlatformSupport"))?;
    fs::write(
        root.join("PlatformSupport/FORGE"),
        r#"
library = new Library {
    name = "PlatformSupport"
    linkage = Linkage.INTERFACE

    compatibility {
        requires {
            build.target.traits.desktop
        }
    }
}
"#,
    )?;
    fs::create_dir(root.join("ContextAlias"))?;
    fs::write(
        root.join("ContextAlias/FORGE"),
        r#"
local context = build

library = new Library {
    name = "ContextAlias" + context.configuration
    linkage = Linkage.INTERFACE
}
"#,
    )?;
    for index in 0..32 {
        let directory = root.join(format!("Package{index:02}"));
        fs::create_dir(&directory)?;
        fs::write(
            directory.join("FORGE"),
            format!(
                r#"
library = new Library {{
    name = "Package{index:02}"
    linkage = Linkage.INTERFACE
}}
"#
            ),
        )?;
    }
    let trace = root.join("generate.json");
    let output = Command::new(env!("CARGO_BIN_EXE_Forge"))
        .current_dir(root)
        .args(["generate", "--offline", "--trace"])
        .arg(&trace)
        .output()?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let events: Vec<Value> = serde_json::from_reader(File::open(&trace)?)?;
    let evaluations = span_count(&events, "pkl.evaluate_worker");
    let variants = span_count(&events, "workspace.load");
    assert!(variants >= 3, "expected all build configurations");
    // Each constant package evaluates once, each configuration and aliased context separately.
    assert_eq!(evaluations, 36 + variants);
    assert_eq!(span_count(&events, "workspace.scan_definitions"), 1);
    assert_eq!(span_count(&events, "pkl.read_source"), 35);
    let workers = std::thread::available_parallelism()?.get().min(2);
    assert_eq!(span_count(&events, "pkl.start_worker"), workers);
    let worker = worker_events(&trace)?;
    assert_eq!(span_count(&worker, "pkl.prepare_module"), 35);
    assert_eq!(span_count(&worker, "pkl.eval_prepared"), evaluations);

    let stdout = String::from_utf8(output.stdout)?;
    let variants = Path::new(stdout.trim()).ancestors().nth(3).unwrap();
    let mut compilers = BTreeSet::new();
    for configuration in ["Debug", "Profile", "Release"] {
        let marker = format!("_{configuration}_");
        let mut found = false;
        for entry in fs::read_dir(variants)? {
            let entry = entry?;
            if !entry.file_name().to_string_lossy().contains(&marker) {
                continue;
            }
            let commands: Vec<Value> =
                serde_json::from_reader(File::open(entry.path().join("compile_commands.json"))?)?;
            compilers.insert(commands[0]["arguments"][0].as_str().unwrap().to_owned());
            let expected = format!("CONFIGURATION_NAME=\"{configuration}\"");
            assert!(
                commands[0]["arguments"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|arg| { arg.as_str().is_some_and(|arg| arg.ends_with(&expected)) })
            );
            found = true;
        }
        assert!(found, "missing {configuration} compile commands");
    }
    assert_eq!(
        span_count(&events, "toolchain.compiler_version"),
        compilers.len()
    );
    fs::write(
        root.join("FORGE"),
        r#"
application = new Application {
    name = "MissingSource"

    sources {
        new {
            files {
                "missing_source.cpp"
            }
        }
    }
}
"#,
    )?;
    fs::write(root.join("Package31/FORGE"), "invalid = new MissingType {}")?;
    let failed = Command::new(env!("CARGO_BIN_EXE_Forge"))
        .current_dir(root)
        .args(["generate", "--offline"])
        .output()?;
    assert!(!failed.status.success());
    let diagnostic = String::from_utf8(failed.stderr)?;
    assert!(diagnostic.contains("missing_source.cpp"), "{diagnostic}");
    Ok(())
}
