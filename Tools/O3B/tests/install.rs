// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::fs;
use std::process::Command;

use o3b::Result;

#[test]
fn stages_a_relocatable_runtime_closure_with_its_licenses() -> Result<()> {
    let temporary = tempfile::tempdir()?;
    let root = temporary.path().join("source");
    fs::create_dir(&root)?;
    for (filename, contents) in [
        ("project.json", r#"{"project_name":"InstallProof"}"#),
        ("LICENSE.txt", "Fixture MIT attribution\n"),
        ("data.txt", "payload"),
        ("provider.cpp", "int provider() { return 42; }\n"),
        ("other.cpp", "int main() { return 0; }\n"),
        (
            "shared.cpp",
            r#"
#ifdef _WIN32
#define EXPORT __declspec(dllexport)
#else
#define EXPORT __attribute__((visibility("default")))
#endif
int provider();
extern "C" EXPORT int answer() { return provider(); }
"#,
        ),
        (
            "main.cpp",
            r#"
#include <fstream>
#include <string>
extern "C" int answer();
int main()
{
    std::ifstream file("Data/runtime.txt");
    std::string value;
    file >> value;
    if (answer() != 42 || value != "payload")
    {
        return 1;
    }
    return 0;
}
"#,
        ),
        (
            "O3B",
            r#"
provider = new Library {
    name = "Provider"
    namespace = "3rdParty"
    linkage = "static"

    sources {
        "provider.cpp"
    }

    attribution {
        name = "Install Fixture Provider"
        license = "MIT"
        license_files {
            "LICENSE.txt"
        }
    }
}

shared = new Library {
    name = "Shared"
    linkage = "shared"

    sources {
        "shared.cpp"
    }

    dependencies {
        private {
            "3rdParty/Provider"
        }
    }

    runtime_data {
        new {
            input = "data.txt"
            destination = "Data/runtime.txt"
        }
    }
}

application = new Application {
    name = "InstallProof"

    sources {
        "main.cpp"
    }

    dependencies {
        private {
            "Facade"
        }
    }
}

facade = new Library {
    name = "Facade"
    linkage = "interface"

    dependencies {
        interface {
            "Shared"
        }
    }
}

other = new Application {
    name = "Other"

    sources {
        "other.cpp"
    }
}
"#,
        ),
    ] {
        fs::write(root.join(filename), contents)?;
    }

    let command = || {
        let mut command = Command::new(env!("CARGO_BIN_EXE_O3B"));
        command.current_dir(&root).arg("--offline");
        command
    };
    let result = command().args(["build", "--target", "Other"]).output()?;
    assert!(result.status.success(), "{result:?}");
    let destination = temporary.path().join("published runtime");
    let install = || {
        command()
            .args(["install", "--target", "InstallProof", "--output"])
            .arg(&destination)
            .output()
    };
    let result = install()?;
    assert!(result.status.success(), "{result:?}");
    let result = install()?;
    assert!(!result.status.success(), "{result:?}");
    assert!(String::from_utf8_lossy(&result.stderr).contains("install destination already exists"));

    let relocated = temporary.path().join("relocated runtime");
    fs::rename(destination, &relocated)?;
    let bin = relocated.join("bin/Profile");
    let run = Command::new(bin.join(format!("InstallProof{}", std::env::consts::EXE_SUFFIX)))
        .current_dir(&bin)
        .status()?;
    assert!(run.success());
    assert!(
        !bin.join(format!("Other{}", std::env::consts::EXE_SUFFIX))
            .exists()
    );
    assert_eq!(fs::read_to_string(bin.join("Data/runtime.txt"))?, "payload");
    let attribution: serde_json::Value =
        serde_json::from_slice(&fs::read(relocated.join("licenses.spdx.json"))?)?;
    assert_eq!(attribution["packages"].as_array().unwrap().len(), 1);
    assert_eq!(
        attribution["packages"][0]["name"],
        "Install Fixture Provider"
    );

    fs::write(root.join("LICENSE.txt"), "")?;
    let failed = temporary.path().join("failed install");
    let result = command()
        .args(["install", "--target", "InstallProof", "--output"])
        .arg(&failed)
        .output()?;
    assert!(!result.status.success(), "{result:?}");
    assert!(String::from_utf8_lossy(&result.stderr).contains("license file is empty"));
    assert!(!failed.exists());
    Ok(())
}
