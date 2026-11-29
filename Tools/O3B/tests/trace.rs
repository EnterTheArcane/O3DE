// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::fs::{self, File};
use std::process::Command;

use o3b::Result;
use serde_json::Value;

#[test]
fn traces_commands_and_flushes_when_a_command_fails() -> Result<()> {
    let workspace = tempfile::tempdir()?;
    let root = workspace.path();
    fs::write(
        root.join("project.json"),
        r#"{"project_name":"TraceFixture"}"#,
    )?;
    fs::write(root.join("main.cpp"), "int main() { return 0; }\n")?;
    fs::write(
        root.join("O3B"),
        r#"
application = new Application {
    name = "TraceFixture"

    sources {
        "main.cpp"
    }
}
"#,
    )?;

    for (command, target, phase) in [
        ("check", "TraceFixture", "graph.validate"),
        ("fetch", "TraceFixture", "packages.prepare"),
        ("build", "TraceFixture", "ninja.run"),
        ("generate", "TraceFixture", "ide.render"),
        ("check", "Missing", "workspace.load"),
    ] {
        let trace = root.join("trace.json");
        let mut runner = Command::new(env!("CARGO_BIN_EXE_O3B"));
        runner
            .current_dir(root)
            .args(["--offline", "--trace"])
            .arg(&trace)
            .args([command, "--target", target]);
        if command == "generate" {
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
            events
                .iter()
                .any(|event| { event["name"] == "o3b" && event["args"]["command"] == command }),
            "{command} did not include the top-level command span"
        );
        assert!(
            events.iter().any(|event| event["name"] == phase),
            "{command} did not include phase {phase}"
        );
        if command == "check" && target == "TraceFixture" {
            let mut worker_events = Vec::new();
            for entry in fs::read_dir(root)? {
                let entry = entry?;
                if entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("trace.json.pkl-")
                {
                    let events: Vec<Value> = serde_json::from_reader(File::open(entry.path())?)?;
                    worker_events.extend(events);
                }
            }
            for phase in [
                "pkl.lex",
                "pkl.parse",
                "pkl.eval_source",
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
    let timed = Command::new(env!("CARGO_BIN_EXE_O3B"))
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
