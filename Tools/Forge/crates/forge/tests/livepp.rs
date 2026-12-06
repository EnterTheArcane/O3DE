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
        workspace_files(root, &runner, "17")?;
        build(root, executor, &[])?;
        verify_reload(
            root,
            &sdk,
            executor,
            false,
            "Patch.cpp",
            &patch_source("31"),
        )?;

        let pch = workspace.path().join("Precompiled Checkout");
        workspace_files(&pch, &runner, "PATCH_BASE + 9")?;
        let output = build(&pch, executor, &["--feature", "precompiled"])?;
        assert!(output.contains("precompile"), "{output}");
        verify_reload(
            &pch,
            &sdk,
            executor,
            false,
            "Patch.cpp",
            &patch_source("PATCH_BASE + 23"),
        )?;
    }
    Ok(())
}

#[test]
#[ignore = "requires a Forge-built Windows Profile Editor and an activated Live++ 2.11.5 installation"]
fn livepp_patches_a_gem_loaded_by_the_running_editor() -> Result<()> {
    let (sdk, runner) = fixture_inputs()?;
    let editor = dunce::canonicalize(
        std::env::var_os("FORGE_TEST_EDITOR").ok_or("set FORGE_TEST_EDITOR to Editor.exe")?,
    )?;
    let engine = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(4)
        .expect("Forge engine checkout");
    let engine_descriptor: serde_json::Value =
        serde_json::from_slice(&fs::read(engine.join("engine.json"))?)?;
    let scratch = tempfile::Builder::new()
        .prefix("ForgeEditorPatch")
        .tempdir()?;
    let root = scratch.path();
    let name = root.file_name().and_then(|name| name.to_str()).unwrap();
    let gem = root.join("Gem");
    fs::create_dir(&gem)?;
    fs::write(root.join(".forgeconfig"), "")?;
    fs::write(
        root.join("project.json"),
        serde_json::to_vec(&serde_json::json!({
            "project_name": name,
            "project_id": "{56749355-6FFF-4D0E-B35D-B0695B43C5C3}",
            "engine": engine_descriptor["engine_name"],
            "version": "1.0.0",
            "external_subdirectories": ["Gem"],
            "gem_names": [name, "Atom", "LmbrCentral", "EditorPythonBindings"]
        }))?,
    )?;
    fs::write(
        gem.join("gem.json"),
        serde_json::to_vec(&serde_json::json!({
            "gem_name": name,
            "version": "1.0.0",
            "type": "Code"
        }))?,
    )?;
    fs::write(
        gem.join("FORGE"),
        include_str!("fixtures/livepp/Editor.FORGE").replace("PROBE_NAME", name),
    )?;
    fs::write(gem.join("Runner.cpp"), runner)?;
    let patch = gem.join("Patch.cpp");
    fs::write(&patch, patch_source("17"))?;
    let target = format!("{name}.Editor");
    let build = Command::new(env!("CARGO_BIN_EXE_Forge"))
        .current_dir(engine)
        .args(["build", "--offline", "--executor", "native", "--project"])
        .arg(root)
        .args(["--target", &format!("Gem/{target}")])
        .output()?;
    assert!(
        build.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr),
    );
    let module = product(engine, &format!("{target}.dll"))?;
    let original = fs::read(&module)?;
    let registry = root.join("EditorProbe.setreg");
    fs::write(
        &registry,
        serde_json::to_vec(&serde_json::json!({
            "O3DE": {"Gems": {(name): {"Targets": {(target): {"Modules": [module]}}}}}
        }))?,
    )?;
    let report = root.join("Reload.log");
    let trigger = root.join("TriggerReload");
    let mut running = Running(
        Command::new(editor)
            .current_dir(engine)
            .arg(format!("--engine-path={}", engine.display()))
            .arg(format!("--project-path={}", root.display()))
            .arg(format!("--regset-file={}", registry.display()))
            .args([
                "-BatchMode",
                "-autotest_mode",
                "-NullRenderer",
                "-skipWelcomeScreenDialog",
            ])
            .env("FORGE_TEST_LIVEPP", &sdk)
            .env("FORGE_EDITOR_TEST_REPORT", &report)
            .env("FORGE_EDITOR_TEST_TRIGGER", &trigger)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?,
    );
    let pid = running.0.id();
    let events = wait_for_editor_report(
        &mut running,
        &report,
        &format!("before pid={pid} value=17"),
        75,
    )?;
    assert!(
        events.contains(&format!("loaded pid={pid} value=0")),
        "{events}"
    );
    // Enabling the module queues work in the Live++ broker.
    thread::sleep(Duration::from_secs(1));
    fs::write(patch, patch_source("31"))?;
    File::create(trigger)?;
    let events = wait_for_editor_report(
        &mut running,
        &report,
        &format!("after pid={pid} value=31"),
        45,
    )?;
    assert_eq!(
        original,
        fs::read(module)?,
        "Editor Gem image changed on disk"
    );
    println!("{events}");
    Ok(())
}

fn wait_for_editor_report(
    editor: &mut Running,
    report: &Path,
    expected: &str,
    seconds: u64,
) -> Result<String> {
    let until = Instant::now() + Duration::from_secs(seconds);
    loop {
        let events = match fs::read_to_string(report) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            contents => contents?,
        };
        if events.contains(expected) {
            return Ok(events);
        }
        let exit = editor.0.try_wait()?;
        assert!(
            exit.is_none() && Instant::now() < until,
            "Editor did not report {expected}. Exit status {exit:?}\n{events}"
        );
        thread::sleep(Duration::from_millis(100));
    }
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
        "--feature",
        "forced_include",
    ];
    let first = scratch.path().join("First Checkout");
    let cached = scratch.path().join("Cached Checkout");
    workspace_files(&first, &runner, "PATCH_BASE + 9")?;
    workspace_files(&cached, &runner, "PATCH_BASE + 9")?;
    let fresh = build(&first, "native", &remote)?;
    assert_eq!(fresh.matches("[remote]").count(), 1, "{fresh}");
    let mut deferred = remote.to_vec();
    deferred.push("--defer-remote-outputs");
    let reused = build(&cached, "native", &deferred)?;
    assert_eq!(reused.matches("[remote cache hit]").count(), 1, "{reused}");
    assert!(reused.contains("(deferred)"), "{reused}");
    verify_reload(
        &first,
        &sdk,
        "worker",
        false,
        "Patch.cpp",
        &patch_source("PATCH_BASE + 23"),
    )?;
    verify_reload(
        &cached,
        &sdk,
        "shared-cache",
        true,
        "Forced.h",
        "#define PATCH_BASE 22\n",
    )?;

    let unity = scratch.path().join("Unity Checkout");
    workspace_files(&unity, &runner, "StableValue() + 10")?;
    let output = build(
        &unity,
        "native",
        &[
            "--remote-executor",
            &endpoint,
            "--remote-toolchain",
            "MsvcTest",
            "--feature",
            "unity_fixture",
        ],
    )?;
    assert!(
        output
            .lines()
            .any(|line| line.contains("[remote]") && line.contains("Unity_")),
        "{output}"
    );
    verify_reload(
        &unity,
        &sdk,
        "worker unity",
        true,
        "Patch.cpp",
        &patch_source("StableValue() + 24"),
    )?;

    let precompiled = scratch.path().join("Worker PCH Checkout");
    let cached_precompiled = scratch.path().join("Cached PCH Checkout");
    let pch_options = [
        "--remote-executor",
        &endpoint,
        "--remote-toolchain",
        "MsvcTest",
        "--defer-remote-outputs",
        "--feature",
        "precompiled",
    ];
    for (root, status) in [
        (&precompiled, "[remote]"),
        (&cached_precompiled, "[remote cache hit]"),
    ] {
        workspace_files(root, &runner, "PATCH_BASE + 9")?;
        let output = build(root, "native", &pch_options)?;
        assert!(output.contains("precompile"), "{output}");
        assert!(
            output
                .lines()
                .any(|line| line.contains(status) && line.contains("Patch.cpp")),
            "{output}"
        );
        verify_reload(
            root,
            &sdk,
            status,
            false,
            "Patch.cpp",
            &patch_source("PATCH_BASE + 23"),
        )?;
    }
    Ok(())
}

#[test]
#[ignore = "requires activated Live++ 2.11.5 and a provisioned MSVC Wine worker"]
fn livepp_patches_an_image_built_by_a_wine_worker() -> Result<()> {
    let endpoint = std::env::var("FORGE_TEST_WINE_ENDPOINT")?;
    let (sdk, runner) = fixture_inputs()?;
    let scratch = tempfile::tempdir()?;
    let id = scratch
        .path()
        .file_name()
        .expect("fixture id")
        .to_string_lossy();
    for (name, status) in [
        ("Wine Checkout", "[remote]"),
        ("Cached Wine Checkout", "[remote cache hit]"),
    ] {
        let checkout = scratch.path().join(name);
        workspace_files(&checkout, &runner, "PATCH_BASE + 9")?;
        fs::write(
            checkout.join("Patch.cpp"),
            format!("// {id}\n{}", patch_source("PATCH_BASE + 9")),
        )?;
        let output = build(
            &checkout,
            "native",
            &[
                "--remote-executor",
                &endpoint,
                "--remote-toolchain",
                "MsvcWine",
                "--defer-remote-outputs",
                "--feature",
                "precompiled",
            ],
        )?;
        assert!(
            output
                .lines()
                .any(|line| line.contains(status) && line.contains("Patch.cpp")),
            "{output}"
        );
        verify_reload(
            &checkout,
            &sdk,
            name,
            false,
            "Patch.cpp",
            &patch_source("PATCH_BASE + 23"),
        )?;
    }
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

fn workspace_files(root: &Path, runner: &str, value: &str) -> Result<()> {
    fs::create_dir_all(root)?;
    fs::write(root.join(".forgeconfig"), "")?;
    fs::write(root.join("project.json"), r#"{"project_name":"Livepp"}"#)?;
    fs::write(root.join("FORGE"), PROJECT)?;
    fs::write(root.join("Runner.cpp"), runner)?;
    fs::write(root.join("Patch.cpp"), patch_source(value))?;
    fs::write(root.join("Forced.h"), "#define PATCH_BASE 8\n")?;
    fs::write(
        root.join("Precompiled.h"),
        "#pragma once\n#include \"Forced.h\"\n",
    )?;
    fs::write(
        root.join("Stable.cpp"),
        "__declspec(noinline) int StableValue() { return 7; }\n",
    )?;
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

fn verify_reload(
    root: &Path,
    sdk: &Path,
    executor: &str,
    remote_paths: bool,
    patch: &str,
    contents: &str,
) -> Result<()> {
    let executable = product(root, "Livepp.exe")?;
    let original = fs::read(&executable)?;
    let log = root.join("Reload.log");
    let mut command = Command::new(&executable);
    if remote_paths {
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
    fs::write(root.join(patch), contents)?;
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

fn product(root: &Path, filename: &str) -> Result<PathBuf> {
    for directory in fs::read_dir(root.join("Build/Native"))? {
        let path = directory?
            .path()
            .join("Windows_X64_Profile_Unity/bin/Profile")
            .join(filename);
        if path.is_file() {
            return Ok(path);
        }
    }
    Err(format!("Live++ fixture output {filename} was not built").into())
}

fn patch_source(value: &str) -> String {
    format!("int StableValue();\n__declspec(noinline) int PatchValue() {{ return {value}; }}\n")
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
            }

            unity = false
        }

        new {
            files {
                "Patch.cpp"

                when (build.features.contains("unity_fixture")) {
                    "Stable.cpp"
                }
            }

            unity = build.features.contains("unity_fixture")

            when (build.features.contains("forced_include")) {
                compile_options {
                    "/FIForced.h"
                }

                includes {
                    "."
                }
            }

            when (build.features.contains("precompiled")) {
                precompiled_header {
                    file = "Precompiled.h"
                }
            }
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
