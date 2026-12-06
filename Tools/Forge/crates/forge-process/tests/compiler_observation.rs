// SPDX-License-Identifier: Apache-2.0 OR MIT

#![cfg(windows)]

use std::fs;
use std::path::PathBuf;
use std::process::Command;

use forge_process::{Cancellation, Environment};

#[test]
#[ignore = "requires a provisioned cl.exe and the forge-compiler-observer DLL"]
fn observes_msvc_source_and_headers_without_changing_compiler_output() {
    let tool = std::env::var_os("FORGE_TEST_CL_EXE").expect("set FORGE_TEST_CL_EXE");
    let observer = std::env::var_os("FORGE_TEST_COMPILER_OBSERVER")
        .map(PathBuf::from)
        .expect("set FORGE_TEST_COMPILER_OBSERVER");
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path();
    fs::create_dir(root.join("Headers")).unwrap();
    fs::write(root.join("Forced.h"), "#define FORCE 7\n").unwrap();
    fs::write(root.join("Headers/Value.h"), "#define VALUE 4\n").unwrap();
    fs::write(
        root.join("Source.cpp"),
        "#include \"Value.h\"\nint result() { return FORCE + VALUE; }\n",
    )
    .unwrap();
    let command = || {
        let mut command = Command::new(&tool);
        command.current_dir(root).args([
            "/nologo",
            "/c",
            "/Brepro",
            "/showIncludes",
            "/IHeaders",
            "/FIForced.h",
            "/FoResult.obj",
            "Source.cpp",
        ]);
        command
    };
    let runner = Cancellation::default();
    let baseline = runner
        .output(command(), root, Environment::Inherit)
        .unwrap();
    assert!(baseline.status.success(), "{baseline:?}");
    let baseline_object = fs::read(root.join("Result.obj")).unwrap();
    fs::remove_file(root.join("Result.obj")).unwrap();
    let (observed, files) = runner
        .output_observing_msvc(command(), root, Environment::Inherit, &observer)
        .unwrap();
    assert!(observed.status.success(), "{observed:?}");
    assert_eq!(observed.stdout, baseline.stdout);
    assert_eq!(observed.stderr, baseline.stderr);
    assert_eq!(fs::read(root.join("Result.obj")).unwrap(), baseline_object);
    for input in ["Source.cpp", "Forced.h", "Headers/Value.h"] {
        assert!(
            files.iter().any(|path| path.ends_with(input)),
            "{input} is missing from {files:?}"
        );
    }
}
