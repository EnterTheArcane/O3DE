// SPDX-License-Identifier: Apache-2.0 OR MIT

#![cfg(all(windows, target_arch = "x86_64"))]

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use forge::Result;

#[path = "support/msvc_worker.rs"]
mod worker;
use worker::MsvcWorker;

#[test]
#[ignore = "requires an activated Live++ 2.11.5 installation on Windows"]
fn livepp_patches_the_running_process_after_ninja_and_native_builds() -> Result<()> {
    let (sdk, runner) = fixture_inputs()?;
    for executor in ["ninja", "native"] {
        let workspace = tempfile::Builder::new().prefix("Forge LivePP ").tempdir()?;
        let root = workspace.path();
        workspace_files(root, &runner, false)?;
        build(root, executor, &[])?;
        verify_reload(root, &sdk, executor, "Patch.cpp")?;
    }
    Ok(())
}

#[test]
#[ignore = "requires activated Live++ 2.11.5, forge-server, and MSVC X64"]
fn livepp_patches_fresh_and_cached_msvc_worker_objects() -> Result<()> {
    let (sdk, runner) = fixture_inputs()?;
    let scratch = tempfile::tempdir()?;
    let worker = MsvcWorker::start(scratch.path(), 16 * 1024 * 1024, false)?;
    let endpoint = format!("http://{}", worker.client());
    let remote = [
        "--remote-executor",
        &endpoint,
        "--remote-toolchain",
        "MsvcTest",
    ];
    let first = scratch.path().join("First Checkout");
    let cached = scratch.path().join("Cached Checkout");
    workspace_files(&first, &runner, true)?;
    workspace_files(&cached, &runner, true)?;
    let fresh = build(&first, "native", &remote)?;
    assert_eq!(fresh.matches("[remote]").count(), 1, "{fresh}");
    let mut deferred = remote.to_vec();
    deferred.push("--defer-remote-outputs");
    let reused = build(&cached, "native", &deferred)?;
    assert_eq!(reused.matches("[remote cache hit]").count(), 1, "{reused}");
    assert!(reused.contains("(deferred)"), "{reused}");
    verify_reload(&first, &sdk, "worker", "Patch.cpp")?;
    verify_reload(&cached, &sdk, "shared-cache", "Forced.h")?;
    Ok(())
}

fn fixture_inputs() -> Result<(PathBuf, String)> {
    let sdk = std::env::var_os("FORGE_TEST_LIVEPP").ok_or("set FORGE_TEST_LIVEPP to LivePP")?;
    let sdk = dunce::canonicalize(sdk)?;
    let api = sdk.join("API/x64/LPP_API_x64_CPP.h");
    assert!(api.is_file(), "missing Live++ API at {}", api.display());
    let api = api.to_str().ok_or("Live++ API path must be UTF-8")?;
    let runner = include_str!("fixtures/livepp/Runner.cpp")
        .replace("LIVEPP_API_HEADER", &api.replace('\\', "/"));

    Ok((sdk, runner))
}

fn workspace_files(root: &Path, runner: &str, forced_include: bool) -> Result<()> {
    fs::create_dir_all(root)?;
    fs::write(root.join("project.json"), r#"{"project_name":"Livepp"}"#)?;
    let project = if forced_include {
        fs::write(root.join("Forced.h"), "#define PATCH_BASE 8\n")?;
        PROJECT.replace(
            "            unity = false",
            concat!(
                "            unity = false\n",
                "            compile_options {\n",
                "                \"/FIForced.h\"\n",
                "            }\n",
                "            includes {\n",
                "                \".\"\n",
                "            }"
            ),
        )
    } else {
        PROJECT.into()
    };
    fs::write(root.join("FORGE"), project)?;
    fs::write(root.join("Runner.cpp"), runner)?;
    let expected = if forced_include {
        "PATCH_BASE + 9"
    } else {
        "17"
    };
    write_patch(&root.join("Patch.cpp"), expected)?;
    Ok(())
}

fn build(root: &Path, executor: &str, extra: &[&str]) -> Result<String> {
    let result = Command::new(env!("CARGO_BIN_EXE_Forge"))
        .args([
            "build",
            "--offline",
            "--executor",
            executor,
            "--target",
            "Livepp",
        ])
        .args(extra)
        .current_dir(root)
        .output()?;
    let stdout = String::from_utf8(result.stdout)?;
    assert!(
        result.status.success(),
        "{executor}: {stdout}\n{}",
        String::from_utf8_lossy(&result.stderr)
    );
    Ok(stdout)
}

fn verify_reload(root: &Path, sdk: &Path, executor: &str, patch: &str) -> Result<()> {
    let executable = product(root)?;
    let original = fs::read(&executable)?;
    let log = root.join("Reload.log");
    let mut command = Command::new(&executable);
    if patch == "Forced.h" {
        let build = executable
            .ancestors()
            .nth(3)
            .expect("fixture build directory");
        command.env(
            "FORGE_TEST_LIVEPP_PATH_MAP",
            format!(
                r"X:\Forge\Workspace>{};X:\Forge\Build>{}",
                root.display(),
                build.display()
            ),
        );
    }
    let mut running = Running(
        command
            .arg(sdk)
            .current_dir(root)
            .stdout(Stdio::from(File::create(&log)?))
            .spawn()?,
    );
    let pid = running.0.id();
    let ready = format!("before pid={pid} value=17");
    let start = Instant::now();
    while !fs::read_to_string(&log)?.contains(&ready) {
        assert!(
            start.elapsed() < Duration::from_secs(15) && running.0.try_wait()?.is_none(),
            "{executor}: Live++ did not become ready\n{}",
            fs::read_to_string(&log)?,
        );
        thread::sleep(Duration::from_millis(50));
    }
    // Enabling the module queues work in the Live++ broker.
    thread::sleep(Duration::from_secs(1));
    if patch == "Forced.h" {
        fs::write(root.join(patch), "#define PATCH_BASE 22\n")?;
    } else {
        let value = if root.join("Forced.h").exists() {
            "PATCH_BASE + 23"
        } else {
            "31"
        };
        write_patch(&root.join(patch), value)?;
    }
    File::create(root.join("TriggerReload"))?;

    let start = Instant::now();
    let status = loop {
        if let Some(status) = running.0.try_wait()? {
            break status;
        }
        assert!(
            start.elapsed() < Duration::from_secs(35),
            "{executor}: reload timed out"
        );
        thread::sleep(Duration::from_millis(50));
    };
    let events = fs::read_to_string(log)?;
    assert!(status.success(), "{executor}: {status}\n{events}");
    assert!(
        events.contains(&format!("after pid={pid} value=31")),
        "{executor}: {events}"
    );
    assert_eq!(
        original,
        fs::read(executable)?,
        "{executor}: base image changed"
    );
    println!("{executor}: {events}");
    Ok(())
}

fn product(root: &Path) -> Result<PathBuf> {
    for directory in fs::read_dir(root.join("Build/Native"))? {
        let executable = directory?
            .path()
            .join("Windows_X64_Profile_Unity/bin/Profile/Livepp.exe");
        if executable.is_file() {
            return Ok(executable);
        }
    }
    Err("Live++ fixture executable was not built".into())
}

fn write_patch(path: &Path, value: &str) -> Result<()> {
    fs::write(
        path,
        format!("__declspec(noinline) int PatchValue() {{ return {value}; }}\n"),
    )?;
    Ok(())
}

struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

const PROJECT: &str = r#"
application = new Application {
    name = "Livepp"

    sources {
        new {
            files {
                "Runner.cpp"
                "Patch.cpp"
            }

            unity = false
        }
    }

    link_options {
        private {
            "/FUNCTIONPADMIN"
            "/OPT:NOREF"
            "/OPT:NOICF"
            "/DEBUG:FULL"
        }
    }
}
"#;
