// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::{fs, process::Command};

use forge::Result;

#[test]
#[ignore = "requires host Python 3 and a native toolchain"]
fn python_outputs_track_script_arguments_helpers_and_failures() -> Result<()> {
    let project = tempfile::Builder::new()
        .prefix("Python generator ")
        .tempdir()?;
    let root = project.path();
    std::fs::write(root.join(".forgeconfig"), "")?;
    fs::write(root.join("project.json"), r#"{"project_name":"Generator"}"#)?;
    fs::write(root.join("value.txt"), "39")?;
    fs::write(root.join("helper.py"), "offset = 3\n")?;
    fs::write(
        root.join("generate code.py"),
        r#"import os, sys
from pathlib import Path
from helper import offset

assert sys.argv[1] == 'one $ "argument"'
assert os.environ['PROBE'] == 'a=b c'
value = int(Path(sys.argv[2]).read_text()) + offset
if value not in (42, 44):
    sys.exit(7)
Path(sys.argv[3]).write_text('int main() { return 0; } // value: %d\n' % value)
"#,
    )?;
    fs::write(
        root.join("FORGE"),
        r#"
app = new Application {
    name = "Generator"

    sources {
        new PythonScript {
            script = "generate code.py"

            files {
                glob("help*.py")
            }

            arguments {
                "one $ \"argument\""
                input_file("value.txt")
                output_file("nested/generated main.cpp")
            }

            environment {
                ["PROBE"] = "a=b c"
            }
        }
    }

    tests {
        ["main"] {}
    }
}
"#,
    )?;
    let run = || {
        Command::new(env!("CARGO_BIN_EXE_Forge"))
            .current_dir(root)
            .args(["test", "--target", "Generator", "--offline"])
            .output()
    };
    let first = run()?;
    assert!(first.status.success(), "{first:?}");
    assert!(!root.join("__pycache__").exists());
    let warm = run()?;
    assert!(warm.status.success(), "{warm:?}");
    assert!(String::from_utf8_lossy(&warm.stdout).contains("no work to do"));
    let helper = root.join("helper.py");
    fs::write(
        &helper,
        format!(
            "{}\n# same generated output\n",
            fs::read_to_string(&helper)?
        ),
    )?;
    let identical = run()?;
    assert!(identical.status.success(), "{identical:?}");
    let log = String::from_utf8(identical.stdout)?;
    assert!(
        log.contains("PYTHON") && !log.contains("CXX") && !log.contains("LINK"),
        "{log}"
    );
    fs::write(root.join("helper.py"), "offset = 4\n")?;
    let failed = run()?;
    assert!(!failed.status.success(), "{failed:?}");
    assert!(
        format!(
            "{}{}",
            String::from_utf8_lossy(&failed.stdout),
            String::from_utf8_lossy(&failed.stderr)
        )
        .contains("exited with"),
        "{failed:?}"
    );
    fs::write(root.join("value.txt"), "40")?;
    let recovered = run()?;
    assert!(recovered.status.success(), "{recovered:?}");
    let log = String::from_utf8(recovered.stdout)?;
    assert!(
        log.contains("PYTHON") && log.contains("CXX") && log.contains("LINK"),
        "{log}"
    );
    Ok(())
}
