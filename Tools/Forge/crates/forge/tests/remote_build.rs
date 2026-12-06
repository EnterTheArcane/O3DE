// SPDX-License-Identifier: Apache-2.0 OR MIT

#![cfg(target_os = "linux")]

use std::fs;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use forge::Result;
use forge::toolchain::find_program;
use forge_reapi::{Blob, Client};

const CACHE_CAPACITY: usize = 512 * 1024;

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
    let ar = find_program("ar")?;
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
                "--max-cache-bytes",
                &CACHE_CAPACITY.to_string(),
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
            .arg("--tool")
            .arg(format!("ar={}", ar.display()))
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
                "--defer-remote-outputs",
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
    assert_eq!(output.matches("[remote]").count(), 3, "{output}");
    let output = run(&second)?;
    assert_eq!(output.matches("[remote cache hit]").count(), 3, "{output}");
    let first_runner = runner(&first)?;
    let second_runner = runner(&second)?;
    assert_eq!(Command::new(&first_runner).status()?.code(), Some(12));
    assert_eq!(Command::new(&second_runner).status()?.code(), Some(12));

    let build = second_runner.ancestors().nth(3).ok_or("test build path")?;
    let (core, core_digest) = deferred_object(build, "Core")?;
    let (main, main_digest) = deferred_object(build, "Runner")?;
    assert!(
        !core.exists(),
        "a remote archive should not download object files"
    );
    assert!(
        main.is_file(),
        "a local link requires its standalone object"
    );
    let archive = fs::read_dir(core.parent().unwrap())?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .find(|path| path.extension().is_some_and(|extension| extension == "a"))
        .ok_or("missing archive for the local link")?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let remote = runtime.block_on(Client::connect(
        format!("http://{client}"),
        String::new(),
        None,
    ))?;
    let evict = |byte, blob: Blob| -> Result<()> {
        runtime.block_on(async {
            remote.blobs().put_bytes(vec![byte; CACHE_CAPACITY]).await?;
            assert!(
                remote
                    .missing(std::slice::from_ref(&blob))
                    .await?
                    .contains(&blob)
            );
            Ok(())
        })
    };
    evict(51, core_digest)?;
    fs::remove_file(&archive)?;
    let output = run(&second)?;
    assert!(
        output.contains("rebuilding 1 expired remote artifacts"),
        "{output}"
    );
    assert_eq!(output.matches("[remote]").count(), 2, "{output}");
    assert!(
        !core.exists(),
        "archive recovery should leave its object deferred"
    );
    assert_eq!(Command::new(&second_runner).status()?.code(), Some(12));

    evict(52, main_digest)?;
    fs::remove_file(&main)?;
    fs::remove_file(&second_runner)?;
    let output = run(&second)?;
    assert!(
        output.contains("rebuilding 1 expired remote artifacts"),
        "{output}"
    );
    assert_eq!(output.matches("[remote]").count(), 1, "{output}");
    assert!(main.is_file());
    assert_eq!(Command::new(&second_runner).status()?.code(), Some(12));

    fs::write(second.join("switch.h"), "#define VALUE 20\n")?;
    let output = run(&second)?;
    assert_eq!(output.matches("[remote]").count(), 2, "{output}");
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

fn deferred_object(build: &Path, target: &str) -> Result<(PathBuf, Blob)> {
    let state: serde_json::Value =
        serde_json::from_slice(&fs::read(build.join("ActionState.json"))?)?;
    let prefix = format!("Intermediate/{target}_");
    let (path, record) = state["records"]
        .as_object()
        .ok_or("missing action records")?
        .iter()
        .find(|(path, _)| path.starts_with(&prefix) && path.ends_with(".o"))
        .ok_or_else(|| format!("missing object record for {target}"))?;
    let artifact = &record["outputs"][0]["artifact"];
    let hash = artifact["hash"]
        .as_str()
        .ok_or_else(|| format!("object for {target} was not deferred"))?;
    let size = artifact["size_bytes"]
        .as_i64()
        .ok_or("missing deferred object size")?;
    Ok((build.join(path), Blob::new(hash.into(), size)?))
}

fn workspace(path: &Path) -> Result<()> {
    fs::create_dir(path)?;
    fs::write(path.join(".forgeconfig"), "")?;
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
