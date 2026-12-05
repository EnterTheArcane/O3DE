// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use forge::Result;

#[test]
fn native_build_tracks_headers_recovers_from_failure_and_switches_backends() -> Result<()> {
    let workspace = tempfile::Builder::new().prefix("Forge native ").tempdir()?;
    let root = workspace.path();
    fs::write(
        root.join("project.json"),
        r#"{"project_name":"LocalExecution"}"#,
    )?;
    fs::write(
        root.join("FORGE"),
        r#"
application = new Application {
    name = "NativeProbe"
    namespace = "Test"

    sources {
        new {
            files {
                "main.cpp"
                "other.cpp"
            }
        }
    }
}
"#,
    )?;
    fs::write(
        root.join("main.cpp"),
        "#include \"value.h\"\nint Other();\nint main() { return VALUE + Other(); }\n",
    )?;
    fs::write(root.join("other.cpp"), "int Other() { return 1; }\n")?;
    let header = root.join("value.h");
    fs::write(&header, "#define VALUE 6\n")?;

    let build = |executor| {
        Command::new(env!("CARGO_BIN_EXE_Forge"))
            .args(["build", "--workspace"])
            .arg(root)
            .args([
                "--executor",
                executor,
                "--target",
                "Test/NativeProbe",
                "--no-unity",
                "--offline",
                "--jobs",
                "2",
                "--compile-jobs",
                "1",
            ])
            .output()
    };

    let initial = output(build("native")?);
    assert!(
        initial.contains("main.cpp") && initial.contains("other.cpp"),
        "{initial}"
    );
    let mut variants = Vec::new();
    for directory in fs::read_dir(root.join("Build/Native"))? {
        let directory = directory?;
        if directory.file_type()?.is_dir() {
            for entry in fs::read_dir(directory.path())? {
                let path = entry?.path();
                if path.join("ActionState.json").is_file() {
                    variants.push(path);
                }
            }
        }
    }
    assert_eq!(variants.len(), 1);
    let bin = forge::ninja::native_path(variants.pop().unwrap());
    assert!(!bin.join("build.ninja").exists());
    let program = bin
        .join("bin/Profile")
        .join(format!("NativeProbe{}", std::env::consts::EXE_SUFFIX));
    assert_eq!(run(&program)?, Some(7));
    assert!(output(build("native")?).contains("no work to do"));

    fs::write(&header, "#define VALUE 20\n")?;
    let edited = output(build("native")?);
    assert!(
        edited.contains("main.cpp") && !edited.contains("other.cpp"),
        "{edited}"
    );
    assert_eq!(run(&program)?, Some(21));
    assert!(output(build("native")?).contains("no work to do"));

    fs::write(&header, "#error NativeFailureProbe\n")?;
    let failure = build("native")?;
    assert!(!failure.status.success());
    let diagnostics = [failure.stdout.as_slice(), failure.stderr.as_slice()].concat();
    assert!(String::from_utf8_lossy(&diagnostics).contains("NativeFailureProbe"));
    assert_eq!(run(&program)?, Some(21));

    fs::write(&header, "#define VALUE 30\n")?;
    output(build("native")?);
    assert_eq!(run(&program)?, Some(31));
    fs::write(&header, "#define VALUE 40\n")?;
    output(build("ninja")?);
    assert_eq!(run(&program)?, Some(41));
    assert!(bin.join("build.ninja").is_file());
    output(build("native")?);
    assert!(output(build("native")?).contains("no work to do"));
    assert_eq!(run(&program)?, Some(41));
    Ok(())
}

fn run(program: &Path) -> Result<Option<i32>> {
    Ok(Command::new(program).status()?.code())
}

fn output(result: Output) -> String {
    assert!(
        result.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8_lossy(&result.stdout).into_owned()
}
