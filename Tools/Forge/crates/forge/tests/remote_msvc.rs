// SPDX-License-Identifier: Apache-2.0 OR MIT

#![cfg(windows)]

use std::fs;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use forge::Result;
use forge::toolchain::{Architecture, Toolchain};
use forge_reapi::Client;

const CACHE_CAPACITY: usize = 2 * 1024 * 1024;

struct ChildProcess(Child);

impl Drop for ChildProcess {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
#[ignore = "requires forge-server and installed MSVC X64 and ARM64 toolchains"]
fn windows_cli_builds_x64_and_a64_and_reuses_original_source_actions() -> Result<()> {
    let server =
        std::env::var_os("FORGE_TEST_SERVER").ok_or("set FORGE_TEST_SERVER to forge-server")?;
    let x64 = Toolchain::for_architecture(Architecture::X64)?;
    let a64 = Toolchain::for_architecture(Architecture::A64)?;
    let scratch = tempfile::tempdir()?;
    let sockets = [
        TcpListener::bind("127.0.0.1:0")?,
        TcpListener::bind("127.0.0.1:0")?,
    ];
    let [client, worker] = sockets.each_ref().map(TcpListener::local_addr);
    let (client, worker) = (client?, worker?);
    drop(sockets);
    let _coordinator = ChildProcess(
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
    let _worker = ChildProcess(
        Command::new(&server)
            .args([
                "worker",
                "--coordinator",
                &format!("http://{worker}"),
                "--platform",
                "Toolchain=MsvcTest",
                "--jobs",
                "2",
            ])
            .arg("--work-directory")
            .arg(scratch.path().join("Worker"))
            .arg("--tool")
            .arg(format!("msvc-x64={}", x64.cpp.display()))
            .arg("--tool")
            .arg(format!("msvc-a64={}", a64.cpp.display()))
            .spawn()?,
    );

    let first = scratch.path().join("First Checkout");
    let second = scratch.path().join("Second Checkout");
    workspace(&first)?;
    workspace(&second)?;
    let run = |checkout: &Path, arch: &str| -> Result<String> {
        let output = Command::new(env!("CARGO_BIN_EXE_Forge"))
            .current_dir(checkout)
            .args([
                "build",
                "--offline",
                "--executor",
                "native",
                "--target",
                "Runner",
                "--arch",
                arch,
                "--remote-executor",
                &format!("http://{client}"),
                "--remote-toolchain",
                "MsvcTest",
                "--defer-remote-outputs",
            ])
            .output()?;
        let stdout = String::from_utf8(output.stdout)?;
        assert!(
            output.status.success(),
            "{stdout}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(stdout)
    };
    for (arch, machine) in [("X64", 0x8664u16), ("A64", 0xaa64u16)] {
        let cold = run(&first, arch)?;
        assert_eq!(cold.matches("[remote]").count(), 2, "{cold}");
        let warm = run(&second, arch)?;
        assert_eq!(warm.matches("[remote cache hit]").count(), 2, "{warm}");
        let first = build_directory(&first, arch)?;
        let second = build_directory(&second, arch)?;
        let first_object = object(&first, "Core")?;
        let second_object = object(&second, "Core")?;
        assert_eq!(&first_object[..2], &machine.to_le_bytes());
        assert_eq!(first_object, second_object);
        let debug_prefix = br"X:\Forge\Workspace";
        assert!(
            second_object
                .windows(debug_prefix.len())
                .any(|bytes| bytes == debug_prefix)
        );
        if arch == "X64" {
            assert_eq!(
                Command::new(second.join("bin/Profile/Runner.exe"))
                    .status()?
                    .code(),
                Some(17)
            );
        } else {
            assert!(second.join("bin/Profile/Runner.exe").is_file());
        }
    }
    let replay = scratch.path().join("Recompiled Checkout");
    workspace(&replay)?;
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let client = Client::connect(format!("http://{client}"), String::new(), None).await?;
            client.blobs().put_bytes(vec![39; CACHE_CAPACITY]).await?;
            Ok::<_, tonic::Status>(())
        })?;
    let compiled_again = run(&replay, "X64")?;
    assert_eq!(
        compiled_again.matches("[remote]").count(),
        2,
        "{compiled_again}"
    );
    assert_eq!(
        object(&build_directory(&first, "X64")?, "Core")?,
        object(&build_directory(&replay, "X64")?, "Core")?
    );

    fs::write(second.join("Include/Leaf.h"), "#define LEAF 20\n")?;
    let output = run(&second, "X64")?;
    assert_eq!(output.matches("[remote]").count(), 1, "{output}");
    let product = build_directory(&second, "X64")?.join("bin/Profile/Runner.exe");
    assert_eq!(Command::new(product).status()?.code(), Some(33));
    Ok(())
}

fn workspace(root: &Path) -> Result<()> {
    fs::create_dir_all(root.join("Include"))?;
    fs::write(
        root.join("project.json"),
        r#"{"project_name":"RemoteMsvc"}"#,
    )?;
    fs::write(root.join("Include/Forced.h"), "#define FORCE 13\n")?;
    fs::write(root.join("Include/Leaf.h"), "#define LEAF 4\n")?;
    fs::write(
        root.join("Core.c"),
        "#include <stdint.h>\n#include \"Leaf.h\"\nint result(void) { int32_t v = LEAF + FORCE; return v; }\n",
    )?;
    fs::write(
        root.join("Main.cpp"),
        "extern \"C\" int result();\nint main() { return result(); }\n",
    )?;
    fs::write(
        root.join("FORGE"),
        r#"
library = new Library {
    name = "Core"
    linkage = Linkage.STATIC

    sources {
        new {
            files {
                "Core.c"
            }
        }
    }

    includes {
        private {
            "Include"
        }
    }

    compile_options {
        private {
            "/FIForced.h"
        }
    }
}

application = new Application {
    name = "Runner"

    sources {
        new {
            files {
                "Main.cpp"
            }

            unity = false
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

fn build_directory(root: &Path, architecture: &str) -> Result<PathBuf> {
    let variant = format!("Windows_{architecture}_Profile_Unity");
    for named in fs::read_dir(root.join("Build/Native"))? {
        let named = named?.path().join(&variant);
        if named.join("bin/Profile/Runner.exe").is_file() {
            return Ok(named);
        }
    }
    Err(format!("missing Forge build directory for {architecture}").into())
}

fn object(directory: &Path, target: &str) -> Result<Vec<u8>> {
    let prefix = format!("{target}_");
    for path in fs::read_dir(directory.join("Intermediate"))? {
        let path = path?;
        if path.file_name().to_string_lossy().starts_with(&prefix) && path.file_type()?.is_dir() {
            for object in fs::read_dir(path.path())? {
                let object = object?.path();
                if object
                    .extension()
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("obj"))
                {
                    return Ok(fs::read(object)?);
                }
            }
        }
    }
    Err(format!("missing object file for {target}").into())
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
