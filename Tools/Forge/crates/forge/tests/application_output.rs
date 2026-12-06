// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::fs;
use std::process::Command;

use forge::Result;

#[test]
fn installs_and_runs_a_tool_in_its_output_subdirectory() -> Result<()> {
    let fixture = tempfile::tempdir()?;
    let root = fixture.path();
    fs::write(root.join(".forgeconfig"), "")?;
    fs::write(root.join("project.json"), r#"{"project_name":"Tools"}"#)?;
    fs::write(root.join("tool.c"), "int main(void) { return 0; }\n")?;
    let definition = r#"
tool = new Application {
    name = "NestedTool"
    output_subdirectory = "Builders/Compiler"
    sources {
        new {
            files {
                "tool.c"
            }
        }
    }
}
"#;
    fs::write(root.join("FORGE"), definition)?;
    let command = || {
        let mut command = Command::new(env!("CARGO_BIN_EXE_Forge"));
        command.current_dir(root);
        command
    };
    let stage = root.join("published");
    let result = command()
        .args(["install", "--offline", "--target", "NestedTool", "--output"])
        .arg(&stage)
        .output()?;
    assert!(result.status.success(), "{result:?}");
    let tool = stage
        .join("bin/Profile/Builders/Compiler")
        .join(format!("NestedTool{}", std::env::consts::EXE_SUFFIX));
    assert!(Command::new(tool).status()?.success());

    fs::write(
        root.join("FORGE"),
        definition.replace("Builders/Compiler", "../outside"),
    )?;
    let rejected = command()
        .args(["configure", "--offline", "--target", "NestedTool"])
        .output()?;
    assert!(!rejected.status.success());
    assert!(
        String::from_utf8_lossy(&rejected.stderr).contains("../outside"),
        "{rejected:?}"
    );
    Ok(())
}
