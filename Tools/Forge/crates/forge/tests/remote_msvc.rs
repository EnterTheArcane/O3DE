// SPDX-License-Identifier: Apache-2.0 OR MIT

#![cfg(windows)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use forge::Result;
use forge_reapi::{Blob, Client, reapi};
use prost::Message;

#[path = "support/msvc_worker.rs"]
mod worker;
use worker::MsvcWorker;

const CACHE_CAPACITY: usize = 2 * 1024 * 1024;

#[test]
#[ignore = "requires MSVC, forge-server, and FORGE_TEST_COMPILER_OBSERVER on a sparse-file filesystem"]
fn windows_worker_fetches_only_requested_cas_inputs() -> Result<()> {
    const UNUSED_BYTES: usize = 16 * 1024 * 1024;
    let scratch = match std::env::var_os("FORGE_TEST_NATIVE_SCRATCH") {
        Some(directory) => tempfile::tempdir_in(directory)?,
        None => tempfile::tempdir()?,
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let mut digests = Vec::new();
    for (label, on_demand) in [("Eager", false), ("OnDemand", true)] {
        let root = scratch.path().join(label);
        fs::create_dir(&root)?;
        let worker = MsvcWorker::start_with_inputs(&root, 64 * 1024 * 1024, false, on_demand)?;
        let result = runtime.block_on(async {
            let client =
                Client::connect(format!("http://{}", worker.client()), String::new(), None).await?;
            let mut blobs = client.blobs();
            let mut files = Vec::new();
            for (name, data) in [
                ("Forced.h", b"#define FORCED 7\n".to_vec()),
                (
                    "Presence.h",
                    b"#error This file should only be probed\n".to_vec(),
                ),
                (
                    "Source.cpp",
                    br#"#include "value.h"
#if !__has_include("Presence.h")
#error The declared file must be visible before it is read
#endif
int compile_probe() { return FORCED + VALUE; }
"#
                    .to_vec(),
                ),
                ("Unused.bin", vec![42; UNUSED_BYTES]),
                ("Value.h", b"#define VALUE 12\n".to_vec()),
            ] {
                files.push(reapi::FileNode {
                    name: name.into(),
                    digest: Some(blobs.put_bytes(data).await?),
                    ..Default::default()
                });
            }
            let retained = blobs
                .put_bytes(b"unmodified output directory input".to_vec())
                .await?;
            let retained_tree = blobs
                .put_bytes(
                    reapi::Directory {
                        files: vec![reapi::FileNode {
                            name: "Existing.txt".into(),
                            digest: Some(retained),
                            ..Default::default()
                        }],
                        ..Default::default()
                    }
                    .encode_to_vec(),
                )
                .await?;
            let inputs = blobs
                .put_bytes(
                    reapi::Directory {
                        files,
                        directories: vec![reapi::DirectoryNode {
                            name: "Retained".into(),
                            digest: Some(retained_tree),
                        }],
                        ..Default::default()
                    }
                    .encode_to_vec(),
                )
                .await?;
            let command = blobs
                .put_bytes(
                    reapi::Command {
                        arguments: [
                            "msvc-x64",
                            "/nologo",
                            "/c",
                            "/FIForced.h",
                            "/Foprobe.obj",
                            "Source.cpp",
                        ]
                        .map(String::from)
                        .to_vec(),
                        output_paths: vec!["retained".into(), "probe.obj".into()],
                        ..Default::default()
                    }
                    .encode_to_vec(),
                )
                .await?;
            let action = Blob::required(Some(
                blobs
                    .put_bytes(
                        reapi::Action {
                            input_root_digest: Some(inputs),
                            command_digest: Some(command),
                            ..Default::default()
                        }
                        .encode_to_vec(),
                    )
                    .await?,
            ))?;
            let response = client
                .execute(
                    &action,
                    false,
                    |_| {},
                    tokio::time::sleep(std::time::Duration::from_secs(30)),
                )
                .await?;
            assert_eq!(
                response.status.as_ref().map_or(0, |status| status.code),
                0,
                "{response:?}"
            );
            let result = response.result.expect("compile action result");
            assert_eq!(result.exit_code, 0, "{result:?}");
            Ok::<_, tonic::Status>(result)
        })?;
        digests.push((
            result.output_files[0].digest.clone(),
            result.output_directories[0].tree_digest.clone(),
        ));
        if on_demand {
            let log = fs::read_to_string(root.join("Worker.log"))?;
            let summary = log
                .lines()
                .find(|line| line.contains("served on-demand compiler inputs"))
                .unwrap_or_else(|| panic!("the worker did not use on-demand staging\n{log}"));
            let fetched: usize = summary
                .split_whitespace()
                .find_map(|field| field.strip_prefix("fetched_bytes="))
                .unwrap()
                .parse()?;
            assert!(summary.contains("declared_files=6"), "{summary}");
            assert!(fetched > 0 && fetched < UNUSED_BYTES, "{summary}");
            println!("{summary}");
        }
    }
    assert_eq!(
        digests[0], digests[1],
        "on-demand staging changed the compiler or retained outputs"
    );
    Ok(())
}

#[test]
#[ignore = "requires forge-server and installed MSVC X64 and ARM64 toolchains"]
fn windows_cli_builds_x64_and_a64_and_reuses_original_source_actions() -> Result<()> {
    let scratch = tempfile::tempdir()?;
    let worker = MsvcWorker::start(scratch.path(), CACHE_CAPACITY, true)?;
    let client = worker.client();

    let first = scratch.path().join("First Checkout");
    let second = scratch.path().join("Second Checkout");
    workspace(&first)?;
    workspace(&second)?;
    let endpoint = format!("http://{client}");
    let run =
        |checkout: &Path, arch: &str| build_with_worker(checkout, arch, &endpoint, "MsvcTest");
    for (arch, machine) in [("X64", 0x8664u16), ("A64", 0xaa64u16)] {
        let cold = run(&first, arch)?;
        assert_eq!(cold.matches("[remote]").count(), 2, "{cold}");
        let warm = run(&second, arch)?;
        assert_eq!(warm.matches("[remote cache hit]").count(), 2, "{warm}");
        let first = build_directory(&first, arch)?;
        let second = build_directory(&second, arch)?;
        let first_object = fs::read(object(&first, "Core")?)?;
        let second_object = fs::read(object(&second, "Core")?)?;
        assert_eq!(&first_object[..2], &machine.to_le_bytes());
        assert_eq!(wire_object(&first, "Core")?, wire_object(&second, "Core")?);
        assert_ne!(first_object, second_object);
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
    let first_x64 = build_directory(&first, "X64")?;
    let wire = wire_object(&first_x64, "Core")?;
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let client = Client::connect(format!("http://{client}"), String::new(), None).await?;
            client.blobs().put_bytes(vec![39; CACHE_CAPACITY]).await?;
            Ok::<_, tonic::Status>(())
        })?;
    let project = first.join("FORGE");
    let updated = fs::read_to_string(&project)?.replace(
        "    name = \"Runner\"",
        "    name = \"Runner\"\n\n    link_options {\n        private {\n            \"/OPT:NOICF\"\n        }\n    }",
    );
    fs::write(project, updated)?;
    let relink = run(&first, "X64")?;
    assert!(relink.contains("LINK"), "{relink}");
    assert!(!relink.contains("[remote"), "{relink}");
    let compiled_again = run(&replay, "X64")?;
    assert_eq!(
        compiled_again.matches("[remote]").count(),
        2,
        "{compiled_again}"
    );
    assert_eq!(
        wire,
        wire_object(&build_directory(&replay, "X64")?, "Core")?
    );

    fs::write(second.join("Include/Leaf.h"), "#define LEAF 20\n")?;
    let output = run(&second, "X64")?;
    assert_eq!(output.matches("[remote]").count(), 1, "{output}");
    let product = build_directory(&second, "X64")?.join("bin/Profile/Runner.exe");
    assert_eq!(Command::new(product).status()?.code(), Some(33));

    fs::create_dir(second.join("Restricted"))?;
    fs::write(second.join("Restricted/Input.h"), "#define LEAF 25\n")?;
    let project = second.join("FORGE");
    let definition = fs::read_to_string(&project)?.replace(
        "    name = \"Core\"",
        concat!(
            "    name = \"Core\"\n\n",
            "    generated_headers {\n",
            "        new {\n",
            "            input = \"Restricted/Input.h\"\n",
            "            name = \"GeneratedLeaf.h\"\n",
            "        }\n",
            "    }"
        ),
    );
    fs::write(project, definition)?;
    let source = second.join("Core.c");
    fs::write(
        &source,
        fs::read_to_string(&source)?.replace("\"Leaf.h\"", "\"GeneratedLeaf.h\""),
    )?;
    let output = run(&second, "X64")?;
    assert!(output.contains("COPY"), "{output}");
    let build = build_directory(&second, "X64")?;
    assert!(
        wire_object(&build, "Core").is_err(),
        "a generated copy of a restricted header was sent to a worker\n{output}"
    );
    assert_eq!(
        Command::new(build.join("bin/Profile/Runner.exe"))
            .status()?
            .code(),
        Some(38)
    );
    Ok(())
}

#[test]
#[ignore = "requires a provisioned MSVC Wine worker and local MSVC X64 and ARM64 toolchains"]
fn wine_worker_builds_x64_and_a64_for_the_windows_client() -> Result<()> {
    let endpoint = std::env::var("FORGE_TEST_WINE_ENDPOINT")?;
    let scratch = tempfile::tempdir()?;
    let id = scratch
        .path()
        .file_name()
        .expect("fixture id")
        .to_string_lossy();
    let checkout = scratch.path().join("Wine Checkout");
    workspace(&checkout)?;
    for source in ["Core.c", "Main.cpp"] {
        let source = checkout.join(source);
        let mut text = fs::read_to_string(&source)?;
        text.push_str(&format!("\n// {id}\n"));
        fs::write(source, text)?;
    }

    for (arch, machine) in [("X64", 0x8664u16), ("A64", 0xaa64u16)] {
        let output = build_with_worker(&checkout, arch, &endpoint, "MsvcWine")?;
        assert_eq!(output.matches("[remote]").count(), 2, "{output}");
        let build = build_directory(&checkout, arch)?;
        let object = fs::read(object(&build, "Core")?)?;
        assert_eq!(&object[..2], &machine.to_le_bytes());
        if arch == "X64" {
            assert_eq!(
                Command::new(build.join("bin/Profile/Runner.exe"))
                    .status()?
                    .code(),
                Some(17)
            );
        }
    }
    Ok(())
}

fn build_with_worker(
    checkout: &Path,
    arch: &str,
    endpoint: &str,
    toolchain: &str,
) -> Result<String> {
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
            endpoint,
            "--remote-toolchain",
            toolchain,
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
}

fn workspace(root: &Path) -> Result<()> {
    fs::create_dir_all(root.join("Include"))?;
    fs::write(root.join(".forgeconfig"), "")?;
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

fn wire_object(directory: &Path, target: &str) -> Result<forge_reapi::Blob> {
    let object = object(directory, target)?;
    let relative = object
        .strip_prefix(directory)?
        .to_str()
        .expect("UTF-8 fixture path");
    let state: serde_json::Value =
        serde_json::from_slice(&fs::read(directory.join("ActionState.json"))?)?;
    let artifact = &state["records"][relative]["outputs"][0]["artifact"];
    let hash = artifact["hash"]
        .as_str()
        .ok_or("missing wire object digest")?;
    let size = artifact["size_bytes"]
        .as_i64()
        .ok_or("missing wire object size")?;
    Ok(forge_reapi::Blob::new(hash.into(), size)?)
}

fn object(directory: &Path, target: &str) -> Result<PathBuf> {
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
                    return Ok(object);
                }
            }
        }
    }
    Err(format!("missing object file for {target}").into())
}
