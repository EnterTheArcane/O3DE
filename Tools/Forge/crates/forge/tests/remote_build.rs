// SPDX-License-Identifier: Apache-2.0 OR MIT

#![cfg(target_os = "linux")]

use std::fs;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use forge::Result;
use forge::toolchain::find_program;

struct ChildProcess(Child);

impl Drop for ChildProcess {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
#[ignore = "requires forge-server and a native GCC toolchain"]
fn native_cli_dispatches_real_compiles_and_reuses_them_from_another_checkout() -> Result<()> {
    let server =
        std::env::var_os("FORGE_TEST_SERVER").ok_or("set FORGE_TEST_SERVER to forge-server")?;
    let gcc = find_program("gcc")?;
    let gxx = find_program("g++")?;
    let scratch = tempfile::tempdir()?;
    let sockets = [
        TcpListener::bind("127.0.0.1:0")?,
        TcpListener::bind("127.0.0.1:0")?,
    ];
    let [client, worker] = sockets.each_ref().map(TcpListener::local_addr);
    let (client, worker) = (client?, worker?);
    drop(sockets);
    let coordinator = ChildProcess(
        Command::new(&server)
            .args([
                "coordinator",
                "--listen",
                &client.to_string(),
                "--worker-listen",
                &worker.to_string(),
            ])
            .arg("--storage")
            .arg(scratch.path().join("Cache"))
            .stdout(Stdio::null())
            .spawn()?,
    );
    wait_until_ready(client)?;
    let worker = ChildProcess(
        Command::new(&server)
            .args([
                "worker",
                "--coordinator",
                &format!("http://{worker}"),
                "--platform",
                "Toolchain=GccTest",
                "--jobs",
                "2",
            ])
            .arg("--work-directory")
            .arg(scratch.path().join("Worker"))
            .arg("--tool")
            .arg(format!("gcc={}", gcc.display()))
            .arg("--tool")
            .arg(format!("g++={}", gxx.display()))
            .spawn()?,
    );

    let first = scratch.path().join("First Checkout");
    let second = scratch.path().join("Second Checkout");
    workspace(&first)?;
    workspace(&second)?;
    let run = |checkout: &Path| -> Result<String> {
        let run = Command::new(env!("CARGO_BIN_EXE_Forge"))
            .current_dir(checkout)
            .env("CC", &gcc)
            .env("CXX", &gxx)
            .args([
                "build",
                "--offline",
                "--executor",
                "native",
                "--target",
                "Runner",
                "--remote-executor",
                &format!("http://{client}"),
                "--remote-toolchain",
                "GccTest",
            ])
            .output()?;
        let stdout = String::from_utf8(run.stdout)?;
        assert!(
            run.status.success(),
            "{stdout}\n{}",
            String::from_utf8_lossy(&run.stderr)
        );
        Ok(stdout)
    };
    let output = run(&first)?;
    assert_eq!(output.matches("[remote]").count(), 2, "{output}");
    let output = run(&second)?;
    assert_eq!(output.matches("[remote cache hit]").count(), 2, "{output}");
    let first_runner = runner(&first)?;
    let second_runner = runner(&second)?;
    assert_eq!(Command::new(&first_runner).status()?.code(), Some(12));
    assert_eq!(Command::new(&second_runner).status()?.code(), Some(12));

    fs::write(second.join("switch.h"), "#define VALUE 20\n")?;
    let output = run(&second)?;
    assert_eq!(output.matches("[remote]").count(), 1, "{output}");
    assert_eq!(output.matches("[remote cache hit]").count(), 0, "{output}");
    assert_eq!(Command::new(&second_runner).status()?.code(), Some(22));

    fs::create_dir(second.join("Restricted"))?;
    fs::write(second.join("Restricted/setting.h"), "#define FORCED 5\n")?;
    fs::write(
        second.join("forced.h"),
        "#include \"Restricted/setting.h\"\n",
    )?;
    let output = run(&second)?;
    assert_eq!(output.matches("[remote").count(), 0, "{output}");
    assert_eq!(Command::new(&second_runner).status()?.code(), Some(25));

    drop(worker);
    drop(coordinator);
    let output = run(&second)?;
    assert!(output.contains("no work to do"), "{output}");
    Ok(())
}

fn workspace(path: &Path) -> Result<()> {
    fs::create_dir(path)?;
    fs::write(path.join("project.json"), r#"{"project_name":"RemoteCpp"}"#)?;
    fs::write(path.join("switch.h"), "#define VALUE 10\n")?;
    fs::write(path.join("forced.h"), "#define FORCED 2\n")?;
    fs::write(
        path.join("core.c"),
        "#include \"switch.h\"\nconst char* source_file = __FILE__;\nint result(void) { return VALUE + FORCED; }\n",
    )?;
    fs::write(
        path.join("main.cpp"),
        "extern \"C\" int result();\nint main() { return result(); }\n",
    )?;
    fs::write(
        path.join("FORGE"),
        r#"
library = new Library {
    name = "Core"
    linkage = Linkage.STATIC

    sources {
        new {
            files {
                "core.c"
            }
        }
    }

    includes {
        private {
            "."
        }
    }

    compile_options {
        private {
            "-include"
            "forced.h"
        }
    }
}

application = new Application {
    name = "Runner"

    sources {
        new {
            files {
                "main.cpp"
            }
        }
    }

    dependencies {
        private {
            "Core"
        }
    }
}
"#,
    )?;
    Ok(())
}

fn runner(root: &Path) -> Result<PathBuf> {
    for variant in fs::read_dir(root.join("Build/Native"))? {
        let variant = variant?;
        let path = variant
            .path()
            .join("Linux_X64_Profile_Unity/bin/Profile/Runner");
        if path.is_file() {
            return Ok(path);
        }
    }
    Err("Forge did not link the runner".into())
}

fn wait_until_ready(address: SocketAddr) -> Result<()> {
    let until = Instant::now() + Duration::from_secs(5);
    while Instant::now() < until {
        if TcpStream::connect_timeout(&address, Duration::from_millis(100)).is_ok() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    Err("test coordinator did not start".into())
}
