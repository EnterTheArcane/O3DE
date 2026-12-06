// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::fs;
use std::path::Path;
use std::process::Command;

use forge::Result;

#[test]
fn stages_a_relocatable_runtime_closure_with_its_licenses() -> Result<()> {
    let temporary = tempfile::tempdir()?;
    let root = temporary.path().join("source");
    fs::create_dir(&root)?;
    for (filename, contents) in [
        (".forgeconfig", ""),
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
            "FORGE",
            r#"
provider = new Library {
    name = "Provider"
    namespace = "3rdParty"
    linkage = Linkage.STATIC

    sources {
        new {
            files {
                "provider.cpp"
            }
        }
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
    linkage = Linkage.SHARED

    sources {
        new {
            files {
                "shared.cpp"
            }
        }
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
        new {
            files {
                "main.cpp"
            }
        }
    }

    dependencies {
        private {
            "Facade"
        }
    }
}

facade = new Library {
    name = "Facade"
    linkage = Linkage.INTERFACE

    dependencies {
        interface {
            "Shared"
        }
    }
}

other = new Application {
    name = "Other"

    sources {
        new {
            files {
                "other.cpp"
            }
        }
    }
}
"#,
        ),
    ] {
        fs::write(root.join(filename), contents)?;
    }

    let command = || {
        let mut command = Command::new(env!("CARGO_BIN_EXE_Forge"));
        command.current_dir(&root).env("SOURCE_DATE_EPOCH", "0");
        command
    };
    let result = command()
        .args(["build", "--offline", "--target", "Other"])
        .output()?;
    assert!(result.status.success(), "{result:?}");
    let destination = temporary.path().join("published runtime");
    let install = || {
        command()
            .args([
                "install",
                "--offline",
                "--target",
                "InstallProof",
                "--output",
            ])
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
    let verify = |directory: &Path| -> Result<()> {
        let bin = directory.join("bin/Profile");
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
            serde_json::from_slice(&fs::read(directory.join("Licenses.spdx.json"))?)?;
        assert_eq!(attribution["packages"].as_array().unwrap().len(), 1);
        assert_eq!(
            attribution["packages"][0]["name"],
            "Install Fixture Provider"
        );
        assert!(
            fs::read_to_string(directory.join("THIRD-PARTY-NOTICES.txt"))?
                .contains("Fixture MIT attribution")
        );
        Ok(())
    };
    verify(&relocated)?;

    let package = |path: &Path| {
        command()
            .args([
                "install",
                "--target",
                "InstallProof",
                "--archive",
                "--output",
            ])
            .arg(path)
            .output()
    };
    for extension in ["zip", "tar.gz"] {
        let published = temporary.path().join(format!("runtime.{extension}"));
        let saved = temporary.path().join(format!("moved runtime.{extension}"));
        let extracted = temporary.path().join(format!("extracted {extension}"));
        let result = package(&published)?;
        assert!(result.status.success(), "{result:?}");
        fs::rename(&published, &saved)?;
        let result = package(&published)?;
        assert!(result.status.success(), "{result:?}");
        assert_eq!(fs::read(&published)?, fs::read(&saved)?);
        let result = package(&saved)?;
        assert!(!result.status.success(), "{result:?}");
        assert_eq!(fs::read(&published)?, fs::read(&saved)?);
        if extension == "zip" {
            zip::ZipArchive::new(fs::File::open(saved)?)?.extract(&extracted)?;
        } else {
            let decoder = flate2::read::GzDecoder::new(fs::File::open(saved)?);
            tar::Archive::new(decoder).unpack(&extracted)?;
        }
        verify(&extracted)?;
    }
    let unsupported = temporary.path().join("runtime.7z");
    let result = package(&unsupported)?;
    assert!(!result.status.success(), "{result:?}");
    assert!(String::from_utf8_lossy(&result.stderr).contains("requires an output ending in"));
    assert!(!unsupported.exists());

    fs::write(root.join("LICENSE.txt"), "")?;
    let failed_dir = temporary.path().join("failed install");
    let failed_package = temporary.path().join("failed install.tar.gz");
    let failed_results = [
        (
            &failed_dir,
            command()
                .args(["install", "--target", "InstallProof", "--output"])
                .arg(&failed_dir)
                .output()?,
        ),
        (&failed_package, package(&failed_package)?),
    ];
    for (path, result) in failed_results {
        assert!(!result.status.success(), "{result:?}");
        assert!(String::from_utf8_lossy(&result.stderr).contains("license file is empty"));
        assert!(!path.exists());
    }
    Ok(())
}
