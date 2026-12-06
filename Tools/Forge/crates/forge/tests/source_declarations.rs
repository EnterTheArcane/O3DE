// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::path::Path;

use forge::Result;
use forge::frontend::{BuildContext, PlatformInfo, evaluate};
use forge::model::{SourceKind, Sources};
use forge::toolchain::{Architecture, Compiler, ToolchainInfo};

#[test]
fn listing_default_preserves_specialized_sources_and_type_checks_files() -> Result<()> {
    let windows = PlatformInfo::new("Windows", Architecture::X64);
    let context = BuildContext {
        host: windows.clone(),
        target: windows,
        toolchain: ToolchainInfo {
            compiler: Compiler::Msvc,
            compiler_version: None,
        },
        configuration: "Debug",
        monolithic: false,
        features: Default::default(),
        engine_build_version: 0,
    };
    let input = r#"
local reusable: CxxSources = new {
    files {
        "portable.c"
    }
}
library = new Library {
    name = "Mixed"
    sources {
        reusable
        when (build.configuration == Configuration.DEBUG) {
            new {
                files {
                    glob("src/**/*.{cpp,h}")
                }
                compile_definitions {
                    PRODUCT = name
                }
                unity = false
            }
        }
        new IspcSources {
            files {
                "kernel.ispc"
            }
            instruction_sets {
                "sse2-i32x4"
            }
        }
    }
}
"#;
    let path = Path::new("FORGE");
    let module = evaluate(path, input, &context)?;
    let groups = &module.targets["Mixed"].target.source_groups;
    assert!(
        matches!(&groups[..], [Sources { processing: SourceKind::Cxx(_), .. },
        Sources { processing: SourceKind::Cxx(settings), .. },
        Sources { processing: SourceKind::Ispc(kernel), .. }]
        if settings.unity == Some(false) && settings.compile_definitions.iter().any(|definition| definition.name() == "PRODUCT") && kernel.instruction_sets == ["sse2-i32x4"])
    );
    let error = evaluate(
        path,
        &input.replace("reusable\n        when", "\"portable.c\"\n        when"),
        &context,
    )
    .err()
    .expect("sources must contain Sources objects");
    assert!(error.to_string().contains("Sources"), "{error}");
    assert!(
        evaluate(
            path,
            &input.replace("\"portable.c\"", "new IspcSources {}"),
            &context
        )
        .is_err()
    );
    Ok(())
}

#[test]
fn native_sources_round_trip_without_the_evaluator() -> Result<()> {
    let groups: Vec<Sources> = serde_json::from_value(serde_json::json!([
        {"kind":"cxx", "files":["main.m"], "language":"ObjectiveC"},
        {"kind":"auto_packets", "files":[{"include":["protocol/*.xml"]}], "dispatcher":true},
        {"kind":"ispc", "files":["math.ispc"], "compile_options":["--woff"]}
    ]))?;
    let native: Vec<Sources> = serde_json::from_slice(&serde_json::to_vec(&groups)?)?;
    assert_eq!(native.len(), 3);
    assert!(matches!(&native[1].processing, SourceKind::AutoPackets(g) if g.dispatcher));
    assert!(serde_json::from_str::<Sources>(r#"{"kind":"missing","files":[]}"#).is_err());
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn clang_builds_c_cpp_and_both_objective_languages_with_separate_unity_and_pch() -> Result<()> {
    use std::{fs, process::Command};

    let root = tempfile::tempdir()?;
    std::fs::write(root.path().join(".forgeconfig"), "")?;
    fs::write(
        root.path().join("project.json"),
        r#"{"project_name":"Languages"}"#,
    )?;
    fs::write(
        root.path().join("Common.h"),
        "#pragma once\n#define COMMON 1\n",
    )?;
    for (file, expect) in [
        ("plain.c", "!defined(__OBJC__) && !defined(__cplusplus)"),
        ("plain.cpp", "!defined(__OBJC__) && defined(__cplusplus)"),
        ("objc.m", "defined(__OBJC__) && !defined(__cplusplus)"),
        ("objcxx.mm", "defined(__OBJC__) && defined(__cplusplus)"),
        ("override.c", "defined(__OBJC__) && defined(__cplusplus)"),
    ] {
        let symbol = file.replace('.', "_");
        fs::write(
            root.path().join(file),
            format!(
                "#if !({expect})\n#error wrong frontend\n#endif\nint {symbol}(void) {{ return COMMON; }}\n"
            ),
        )?;
    }
    fs::write(
        root.path().join("FORGE"),
        r#"
library = new Library {
    name = "Languages"
    linkage = Linkage.STATIC

    sources {
        new {
            files {
                glob("*.{c,cpp,m,mm}")
            }
        }

        new {
            files {
                "override.c"
            }
            language = SourceLanguage.OBJECTIVE_CXX
        }
    }

    precompiled_header {
        file = "Common.h"
    }
}
"#,
    )?;
    let build = || {
        Command::new(env!("CARGO_BIN_EXE_Forge"))
            .current_dir(root.path())
            .env("CC", "clang")
            .env("CXX", "clang++")
            .args(["build", "--target", "Languages", "--offline", "-j", "8"])
            .output()
    };
    let result = build()?;
    let log = String::from_utf8_lossy(&result.stdout);
    assert!(
        result.status.success(),
        "{log}\n{}",
        String::from_utf8_lossy(&result.stderr)
    );
    for file in [
        "Unity_0.c ",
        "Unity_0.cpp ",
        "Unity_0.m ",
        "Unity_0.mm ",
        "override.c",
    ] {
        assert!(log.contains(file), "{file}\n{log}");
    }
    let warm = build()?;
    assert!(warm.status.success());
    assert!(String::from_utf8_lossy(&warm.stdout).contains("no work to do"));
    Ok(())
}
