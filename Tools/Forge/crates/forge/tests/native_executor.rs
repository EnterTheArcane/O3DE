// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

use forge::Result;
use forge::ninja::{Action, BuildDirectory, BuildPlan, Operation};
use forge::toolchain::Toolchain;

#[test]
fn native_build_tracks_headers_recovers_from_failure_and_switches_backends() -> Result<()> {
    let workspace = tempfile::Builder::new().prefix("Forge native ").tempdir()?;
    let root = workspace.path();
    fs::write(
        root.join("project.json"),
        r#"{"project_name":"LocalExecution"}"#,
    )?;
    fs::write(
        root.join("FORGE"),
        r#"
application = new Application {
    name = "NativeProbe"
    namespace = "Test"

    sources {
        new {
            files {
                "main.cpp"
                "other.cpp"
            }
        }
    }
}

"#,
    )?;
    fs::write(
        root.join("main.cpp"),
        "#include \"value.h\"\nint Other();\nint main() { return VALUE + Other(); }\n",
    )?;
    fs::write(root.join("other.cpp"), "int Other() { return 1; }\n")?;
    let header = root.join("value.h");
    fs::write(&header, "#define VALUE 6\n")?;

    let build = |executor| {
        Command::new(env!("CARGO_BIN_EXE_Forge"))
            .args(["build", "--workspace"])
            .arg(root)
            .args([
                "--executor",
                executor,
                "--target",
                "Test/NativeProbe",
                "--no-unity",
                "--offline",
                "--jobs",
                "2",
                "--compile-jobs",
                "1",
            ])
            .output()
    };

    let initial = output(build("native")?);
    assert!(
        initial.contains("main.cpp") && initial.contains("other.cpp"),
        "{initial}"
    );
    let mut variants = Vec::new();
    for directory in fs::read_dir(root.join("Build/Native"))? {
        let directory = directory?;
        if directory.file_type()?.is_dir() {
            for entry in fs::read_dir(directory.path())? {
                let path = entry?.path();
                if path.join("ActionState.json").is_file() {
                    variants.push(path);
                }
            }
        }
    }
    assert_eq!(variants.len(), 1);
    let bin = forge::ninja::native_path(variants.pop().unwrap());
    assert!(!bin.join("build.ninja").exists());
    let program = bin
        .join("bin/Profile")
        .join(format!("NativeProbe{}", std::env::consts::EXE_SUFFIX));
    assert_eq!(run(&program)?, Some(7));
    assert!(output(build("native")?).contains("no work to do"));

    fs::write(&header, "#define VALUE 20\n")?;
    let edited = output(build("native")?);
    assert!(
        edited.contains("main.cpp") && !edited.contains("other.cpp"),
        "{edited}"
    );
    assert_eq!(run(&program)?, Some(21));
    assert!(output(build("native")?).contains("no work to do"));

    fs::write(&header, "#error NativeFailureProbe\n")?;
    let failure = build("native")?;
    assert!(!failure.status.success());
    let diagnostics = [failure.stdout.as_slice(), failure.stderr.as_slice()].concat();
    assert!(String::from_utf8_lossy(&diagnostics).contains("NativeFailureProbe"));
    assert_eq!(run(&program)?, Some(21));

    fs::write(&header, "#define VALUE 30\n")?;
    output(build("native")?);
    assert_eq!(run(&program)?, Some(31));
    fs::write(&header, "#define VALUE 40\n")?;
    output(build("ninja")?);
    assert_eq!(run(&program)?, Some(41));
    assert!(bin.join("build.ninja").is_file());
    output(build("native")?);
    assert!(output(build("native")?).contains("no work to do"));
    assert_eq!(run(&program)?, Some(41));
    Ok(())
}

fn run(program: &Path) -> Result<Option<i32>> {
    Ok(Command::new(program).status()?.code())
}

fn output(result: Output) -> String {
    assert!(
        result.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8_lossy(&result.stdout).into_owned()
}

#[test]
fn native_build_recovers_completed_actions_after_abrupt_exit() -> Result<()> {
    let workspace = tempfile::tempdir()?;
    let root = workspace.path();
    let executable = std::env::current_exe()?;
    let build = |fixture: &Path| {
        let mut command = Command::new(&executable);
        command
            .args(["--exact", "native_recovery_driver", "--nocapture"])
            .env("FORGE_RECOVERY_FIXTURE", fixture);
        command
    };
    let pause = root.join("Pause");
    fs::write(&pause, b"")?;
    fs::write(root.join("Source"), b"stable output")?;
    let mut interrupted = build(root).spawn()?;
    wait_until(|| Ok(root.join("Ready").is_file() || interrupted.try_wait()?.is_some()))?;
    assert!(
        root.join("Ready").is_file(),
        "fixture stopped before writing outputs"
    );

    interrupted.kill()?;
    interrupted.wait()?;
    fs::remove_file(&pause)?;
    wait_until(|| Ok(root.join("Released").is_file()))?;

    let build_dir = root.join("Build");
    let stable = build_dir.join("Intermediate/Stable");
    let product = build_dir.join("Intermediate/Product");
    let secondary = build_dir.join("Intermediate/Secondary");
    let journal = build_dir.join("ActionJournal.jsonl");
    assert_eq!(fs::read(&stable)?, b"stable output");
    assert_eq!(fs::read(&product)?, b"partial");
    assert_eq!(fs::read(&secondary)?, b"partial");
    // A partial final entry must not prevent replaying the earlier entries.
    fs::OpenOptions::new()
        .append(true)
        .open(&journal)?
        .write_all(b"{\"Finish\":")?;

    let recovered = BuildDirectory::open(&build_dir)?;
    assert!(stable.is_file());
    assert!(!product.exists());
    assert!(!secondary.exists());
    assert!(!journal.exists());
    drop(recovered);

    let retry = output(build(root).output()?);
    assert!(
        retry.contains("write both products") && !retry.contains("copy the stable input"),
        "{retry}"
    );
    assert_eq!(fs::read(&product)?, b"complete");
    assert_eq!(fs::read(&secondary)?, b"complete");
    assert!(output(build(root).output()?).contains("no work to do"));

    let fail = root.join("Fail");
    fs::write(&fail, b"")?;
    fs::remove_file(&secondary)?;
    let failed = build(root).output()?;
    assert!(!failed.status.success());
    assert!(String::from_utf8_lossy(&failed.stdout).contains("write both products"));
    assert!(stable.is_file());
    assert!(!product.exists());
    assert!(!secondary.exists());
    assert!(!journal.exists());
    fs::remove_file(&fail)?;
    output(build(root).output()?);
    assert_eq!(fs::read(&secondary)?, b"complete");
    Ok(())
}

#[test]
fn native_recovery_driver() -> Result<()> {
    let Some(fixture) = std::env::var_os("FORGE_RECOVERY_FIXTURE").map(PathBuf::from) else {
        return Ok(());
    };
    let directory = BuildDirectory::open(&fixture.join("Build"))?;
    let tools = Toolchain::discover()?;
    let input = fixture.join("Source");
    let stable = PathBuf::from("Intermediate/Stable");
    let product = PathBuf::from("Intermediate/Product");
    let secondary = PathBuf::from("Intermediate/Secondary");
    let mut plan = BuildPlan::default();
    plan.actions.push(Action {
        owner: "Fixture".into(),
        operation: Operation::Copy,
        description: "copy the stable input".into(),
        program: env!("CARGO_BIN_EXE_Forge").into(),
        arguments: vec![
            "internal-copy".into(),
            input.display().to_string(),
            stable.display().to_string(),
        ]
        .into(),
        outputs: vec![stable.clone()],
        inputs: vec![input],
        implicit: vec![],
        order_only: vec![],
    });
    plan.actions.push(Action {
        owner: "Fixture".into(),
        operation: Operation::Copy,
        description: "write both products".into(),
        program: std::env::current_exe()?,
        arguments: vec!["--exact".into(), "native_recovery_action".into()].into(),
        outputs: vec![product.clone(), secondary.clone()],
        inputs: vec![stable.clone()],
        implicit: vec![],
        order_only: vec![],
    });
    plan.targets.insert("Fixture".into(), vec![product.clone()]);
    plan.artifacts
        .insert("Fixture".into(), [stable, product, secondary].into());
    plan.validate_artifacts()?;
    assert!(directory.build_native(
        &plan,
        &tools,
        &["Fixture"],
        Some(2),
        Default::default(),
        false
    )?);
    Ok(())
}

#[test]
fn native_recovery_action() -> Result<()> {
    let Some(fixture) = std::env::var_os("FORGE_RECOVERY_FIXTURE").map(PathBuf::from) else {
        return Ok(());
    };
    let pause = fixture.join("Pause");
    let waiting = pause.is_file();
    let fail = fixture.join("Fail").is_file();
    let content: &[u8] = if waiting || fail {
        b"partial"
    } else {
        b"complete"
    };
    fs::write("Intermediate/Product", content)?;
    fs::write("Intermediate/Secondary", content)?;
    if fail {
        return Err("fixture action failed after writing its outputs".into());
    }
    if waiting {
        fs::write(fixture.join("Ready"), b"")?;
        wait_until(|| Ok(!pause.exists()))?;
        fs::write(fixture.join("Released"), b"")?;
    }
    Ok(())
}

fn wait_until(mut ready: impl FnMut() -> Result<bool>) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !ready()? {
        assert!(
            Instant::now() < deadline,
            "fixture did not finish within 20 seconds"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}
