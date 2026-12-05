// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

use forge::Result;
use forge::ninja::{Action, BuildDirectory, BuildPlan, NativeOptions, Operation};
use forge::process::Cancellation;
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

    let command = |executor| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_Forge"));
        command.args(["build", "--workspace"]).arg(root).args([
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
        ]);
        command
    };
    let build = |executor| command(executor).output();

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
    #[cfg(windows)]
    {
        let launcher = root.join("Compiler wrapper.cmd");
        fs::write(
            &launcher,
            "@echo off\r\necho used > \"%~dp0LauncherRan\"\r\n%*\r\nexit /b %errorlevel%\r\n",
        )?;
        output(
            command("native")
                .arg("--compiler-launcher")
                .arg(launcher)
                .output()?,
        );
        assert!(root.join("LauncherRan").is_file());
        assert_eq!(run(&program)?, Some(41));
    }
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
    let build = || recovery_command(root);
    let pause = root.join("Pause");
    fs::write(&pause, b"")?;
    fs::write(root.join("Source"), b"stable output")?;
    let mut interrupted = build()?.spawn()?;
    wait_until(|| Ok(root.join("Ready").is_file() || interrupted.try_wait()?.is_some()))?;
    assert!(
        root.join("Ready").is_file(),
        "fixture stopped before writing outputs"
    );

    #[cfg(windows)]
    let children = running_fixture(root)?;
    interrupted.kill()?;
    interrupted.wait()?;
    #[cfg(windows)]
    for child in children {
        child.expect_exit()?;
    }
    fs::remove_file(&pause)?;
    #[cfg(unix)]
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

    let retry = output(build()?.output()?);
    assert!(
        retry.contains("write both products") && !retry.contains("copy the stable input"),
        "{retry}"
    );
    assert_eq!(fs::read(&product)?, b"complete");
    assert_eq!(fs::read(&secondary)?, b"complete");
    assert!(output(build()?.output()?).contains("no work to do"));

    let fail = root.join("Fail");
    fs::write(&fail, b"")?;
    fs::remove_file(&secondary)?;
    let failed = build()?.output()?;
    assert!(!failed.status.success());
    assert!(String::from_utf8_lossy(&failed.stdout).contains("write both products"));
    assert!(stable.is_file());
    assert!(!product.exists());
    assert!(!secondary.exists());
    assert!(!journal.exists());
    fs::remove_file(&fail)?;
    output(build()?.output()?);
    assert_eq!(fs::read(&secondary)?, b"complete");
    Ok(())
}

#[test]
fn native_cancellation_stops_descendants_before_cleaning_outputs() -> Result<()> {
    let fixture = tempfile::tempdir()?;
    let root = fixture.path();
    fs::write(root.join("Pause"), b"")?;
    fs::write(root.join("CancelMode"), b"")?;
    fs::write(root.join("Source"), b"stable output")?;
    let mut build = recovery_command(root)?.spawn()?;
    wait_until(|| Ok(root.join("Ready").is_file() || build.try_wait()?.is_some()))?;
    let children = running_fixture(root)?;
    #[cfg(windows)]
    fs::write(root.join("Cancel"), b"")?;
    #[cfg(unix)]
    assert_eq!(
        unsafe { libc::kill(build.id() as libc::pid_t, libc::SIGINT) },
        0
    );
    wait_until(|| Ok(build.try_wait()?.is_some()))?;
    assert!(build.wait()?.success());
    for child in children {
        child.expect_exit()?;
    }
    let outputs = root.join("Build/Intermediate");
    assert!(outputs.join("Stable").is_file());
    assert!(!outputs.join("Product").exists());
    assert!(!outputs.join("Secondary").exists());
    assert!(!outputs.join("Final").exists());
    assert!(!root.join("Build/ActionJournal.jsonl").exists());
    Ok(())
}

fn recovery_command(fixture: &Path) -> Result<Command> {
    let mut command = Command::new(std::env::current_exe()?);
    command
        .args(["--exact", "native_recovery_driver", "--nocapture"])
        .env("FORGE_RECOVERY_FIXTURE", fixture);
    Ok(command)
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
    let final_output = PathBuf::from("Intermediate/Final");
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
    plan.actions.push(Action {
        owner: "Fixture".into(),
        operation: Operation::Copy,
        description: "consume the completed product".into(),
        program: env!("CARGO_BIN_EXE_Forge").into(),
        arguments: vec![
            "internal-copy".into(),
            product.display().to_string(),
            final_output.display().to_string(),
        ]
        .into(),
        outputs: vec![final_output.clone()],
        inputs: vec![product.clone()],
        implicit: vec![],
        order_only: vec![],
    });
    plan.targets
        .insert("Fixture".into(), vec![final_output.clone()]);
    plan.artifacts.insert(
        "Fixture".into(),
        [stable, product, secondary, final_output].into(),
    );
    plan.validate_artifacts()?;
    Cancellation::reap_orphaned_children()?;
    let cancellation = std::sync::Arc::new(Cancellation::default());
    let cancel_mode = fixture.join("CancelMode").is_file();
    #[cfg(unix)]
    if cancel_mode {
        let cancellation = cancellation.clone();
        ctrlc::set_handler(move || cancellation.request())?;
    }
    std::thread::scope(|_scope| -> Result<()> {
        #[cfg(windows)]
        let trigger = cancel_mode.then(|| {
            _scope.spawn(|| -> Result<()> {
                wait_until(|| Ok(fixture.join("Cancel").is_file()))?;
                cancellation.request();
                Ok(())
            })
        });
        let success = directory.build_native(
            &plan,
            &tools,
            &["Fixture"],
            NativeOptions {
                jobs: Some(2),
                cancellation: Some(&cancellation),
                ..Default::default()
            },
        )?;
        #[cfg(windows)]
        if let Some(trigger) = trigger {
            trigger.join().expect("cancellation monitor panicked")?;
        }
        assert_eq!(success, !cancel_mode);
        Ok(())
    })?;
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
        let mut child = Command::new(std::env::current_exe()?)
            .args(["--exact", "native_recovery_descendant"])
            .spawn()?;
        wait_until(|| Ok(fixture.join("DescendantReady").is_file()))?;
        let ready = fixture.join("Ready");
        fs::write(
            ready.with_extension("tmp"),
            format!("{} {}", std::process::id(), child.id()),
        )?;
        fs::rename(ready.with_extension("tmp"), ready)?;
        assert!(child.wait()?.success());
        fs::write(fixture.join("Released"), b"")?;
    }
    Ok(())
}

#[test]
fn native_recovery_descendant() -> Result<()> {
    let Some(fixture) = std::env::var_os("FORGE_RECOVERY_FIXTURE").map(PathBuf::from) else {
        return Ok(());
    };
    let mut file = fs::OpenOptions::new();
    file.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        file.share_mode(0);
    }
    let _held_output = file.open("Intermediate/Secondary")?;
    fs::write(fixture.join("DescendantReady"), b"")?;
    wait_until(|| Ok(!fixture.join("Pause").exists()))?;
    Ok(())
}

fn running_fixture(path: &Path) -> Result<Vec<WatchedProcess>> {
    let ids = fs::read_to_string(path.join("Ready"))?;
    assert_eq!(ids.split_whitespace().count(), 2);
    ids.split_whitespace()
        .map(|id| WatchedProcess::open(id.parse()?))
        .collect()
}

#[cfg(windows)]
struct WatchedProcess(std::os::windows::io::OwnedHandle);

#[cfg(windows)]
impl WatchedProcess {
    fn open(id: u32) -> Result<Self> {
        use std::os::windows::io::FromRawHandle;
        use windows::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE};
        let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, id) }?;
        Ok(Self(unsafe {
            std::os::windows::io::OwnedHandle::from_raw_handle(handle.0)
        }))
    }

    fn expect_exit(&self) -> Result<()> {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
        use windows::Win32::System::Threading::WaitForSingleObject;
        let result = unsafe { WaitForSingleObject(HANDLE(self.0.as_raw_handle()), 5_000) };
        assert_eq!(result, WAIT_OBJECT_0, "tool survived cancellation");
        Ok(())
    }
}

#[cfg(unix)]
struct WatchedProcess(libc::pid_t);

#[cfg(unix)]
impl WatchedProcess {
    fn open(id: u32) -> Result<Self> {
        Ok(Self(id.try_into()?))
    }

    fn expect_exit(&self) -> Result<()> {
        wait_until(|| {
            Ok(unsafe { libc::kill(self.0, 0) } == -1
                && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH))
        })
    }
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
