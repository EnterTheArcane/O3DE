// SPDX-License-Identifier: Apache-2.0 OR MIT

#![cfg(all(windows, target_arch = "x86_64"))]

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use forge::Result;

#[test]
#[ignore = "requires an activated Live++ 2.11.5 installation on Windows"]
fn livepp_patches_the_running_process_after_ninja_and_native_builds() -> Result<()> {
    let sdk = std::env::var_os("FORGE_TEST_LIVEPP").ok_or("set FORGE_TEST_LIVEPP to LivePP")?;
    let sdk = dunce::canonicalize(sdk)?;
    let api = sdk.join("API/x64/LPP_API_x64_CPP.h");
    assert!(api.is_file(), "missing Live++ API at {}", api.display());
    let api = api.to_str().ok_or("Live++ API path must be UTF-8")?;
    let runner = include_str!("fixtures/livepp/Runner.cpp")
        .replace("LIVEPP_API_HEADER", &api.replace('\\', "/"));

    for executor in ["ninja", "native"] {
        let workspace = tempfile::Builder::new().prefix("Forge LivePP ").tempdir()?;
        let root = workspace.path();
        fs::write(root.join("project.json"), r#"{"project_name":"Livepp"}"#)?;
        fs::write(root.join("FORGE"), PROJECT)?;
        fs::write(root.join("Runner.cpp"), &runner)?;
        let source = root.join("Patch.cpp");
        write_patch(&source, 17)?;
        let build = Command::new(env!("CARGO_BIN_EXE_Forge"))
            .args([
                "build",
                "--offline",
                "--executor",
                executor,
                "--target",
                "Livepp",
            ])
            .current_dir(root)
            .output()?;
        assert!(
            build.status.success(),
            "{executor}: {}\n{}",
            String::from_utf8_lossy(&build.stdout),
            String::from_utf8_lossy(&build.stderr),
        );

        let executable = product(root)?;
        let original = fs::read(&executable)?;
        let log = root.join("Reload.log");
        let mut running = Running(
            Command::new(&executable)
                .arg(&sdk)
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
        write_patch(&source, 31)?;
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
    }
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

fn write_patch(path: &Path, value: i32) -> Result<()> {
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
