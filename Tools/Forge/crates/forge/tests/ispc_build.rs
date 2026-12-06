// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use forge::Result;

fn build(root: &Path) -> Result<String> {
    let output = Command::new(env!("CARGO_BIN_EXE_Forge"))
        .current_dir(root)
        .args(["build", "--target", "IspcProbe"])
        .output()?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{stdout}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(stdout.into_owned())
}

fn artifact(root: &Path, pattern: &str) -> Result<PathBuf> {
    let root = glob::Pattern::escape(root.to_str().unwrap());
    let paths = glob::glob(&format!("{root}/Build/Native/{pattern}"))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    assert_eq!(paths.len(), 1, "expected one {pattern}, found {paths:?}");
    Ok(paths.into_iter().next().unwrap())
}

#[test]
#[ignore = "requires ISPC 1.32+ and a native C++ toolchain"]
fn native_ispc_library_tracks_transitive_headers_and_dispatch_objects() -> Result<()> {
    let fixture = tempfile::Builder::new().prefix("forge ispc ").tempdir()?;
    let root = fixture.path();
    fs::write(root.join(".forgeconfig"), "")?;
    fs::write(root.join("project.json"), r#"{"project_name":"IspcProbe"}"#)?;
    fs::write(
        root.join("FORGE"),
        r#"kernel = new Library {
    name = "Kernel"
    linkage = Linkage.STATIC
    sources {
        new IspcSources {
            files {
                "kernel.ispc"
            }

            instruction_sets {
                when (build.target.architecture == Architecture.X64) {
                    "sse2-i32x4"
                    "avx2-i32x8"
                }
                when (build.target.architecture == Architecture.A64) {
                    "neon-i32x4"
                }
            }
            compile_options {
                "-DISPC_OFFSET=2"
            }
        }
        new IspcSources {
            files {
                "independent.ispc"
            }
            compile_options {
                "-DSECOND_KERNEL"
            }
        }

    }
}

probe = new Application {
    name = "IspcProbe"
    sources {
        new {
            files {
                "main.cpp"
            }
        }
    }
    precompiled_header {
        file = "common.h"
    }
    dependencies {
        private {
            "Kernel"
        }
    }
}
"#,
    )?;
    fs::write(
        root.join("kernel.ispc"),
        "#include \"input.isph\"\nexport uniform int probe_value() { return VALUE + ISPC_OFFSET; }\n",
    )?;
    fs::write(
        root.join("independent.ispc"),
        "#if defined(ISPC_OFFSET) || !defined(SECOND_KERNEL)\n#error wrong source group\n#endif\nexport uniform int independent_value() { return 1; }\n",
    )?;
    fs::write(
        root.join("input.isph"),
        "#include \"nested inputs/value.isph\"\n",
    )?;
    fs::create_dir(root.join("nested inputs"))?;
    let header = root.join("nested inputs/value.isph");
    fs::write(&header, "#define VALUE 17\n")?;
    fs::write(
        root.join("common.h"),
        "#pragma once\n#include \"kernel_ispc.h\"\n",
    )?;
    fs::write(
        root.join("main.cpp"),
        "#include \"common.h\"\n#ifdef ISPC_OFFSET\n#error ISPC compile option leaked into C++\n#endif\nint main() { return ispc::probe_value(); }\n",
    )?;

    build(root)?;
    let executable = artifact(
        root,
        &format!("*/*/bin/Profile/IspcProbe{}", std::env::consts::EXE_SUFFIX),
    )?;
    assert_eq!(Command::new(&executable).status()?.code(), Some(19));
    let unchanged = build(root)?;
    assert!(unchanged.contains("no work to do"), "{unchanged}");

    fs::write(&header, "#define VALUE 23\n")?;
    build(root)?;
    assert_eq!(Command::new(&executable).status()?.code(), Some(25));
    if cfg!(target_arch = "x86_64") {
        let extension = if cfg!(windows) { "obj" } else { "o" };
        let secondary = artifact(root, &format!("**/*_avx2.{extension}"))?;
        fs::remove_file(&secondary)?;
        build(root)?;
        assert!(secondary.is_file(), "missing {}", secondary.display());
        assert_eq!(Command::new(&executable).status()?.code(), Some(25));
    }
    let unchanged = build(root)?;
    assert!(unchanged.contains("no work to do"), "{unchanged}");
    Ok(())
}
