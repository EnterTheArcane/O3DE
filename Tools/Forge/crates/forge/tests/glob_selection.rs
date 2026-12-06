// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::SystemTime;

use forge::Result;

fn write(root: &Path, name: &str, contents: &str) -> Result<()> {
    let path = root.join(name);
    fs::create_dir_all(path.parent().unwrap())?;
    fs::write(path, contents)?;
    Ok(())
}

fn forge(root: &Path, args: &[&str]) -> Result<Output> {
    Ok(Command::new(env!("CARGO_BIN_EXE_Forge"))
        .current_dir(root)
        .args(args)
        .output()?)
}

fn build(root: &Path) -> Result<String> {
    let result = forge(root, &["build", "--target", "GlobProbe", "--no-unity"])?;
    assert!(
        result.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    Ok(String::from_utf8(result.stdout)?)
}

fn definition_cache(root: &Path) -> Result<BTreeMap<OsString, SystemTime>> {
    let mut entries = BTreeMap::new();
    for entry in fs::read_dir(root.join("Build/Native/Definitions"))? {
        let entry = entry?;
        if entry.path().extension().is_some_and(|ext| ext == "json") {
            entries.insert(entry.file_name(), entry.metadata()?.modified()?);
        }
    }
    assert!(!entries.is_empty());
    Ok(entries)
}

fn executable(root: &Path) -> Result<PathBuf> {
    let pattern = format!(
        "{}/Build/Native/*/*/bin/Profile/GlobProbe{}",
        glob::Pattern::escape(root.to_str().unwrap()),
        std::env::consts::EXE_SUFFIX
    );
    let matches = glob::glob(&pattern)?.collect::<std::result::Result<Vec<_>, _>>()?;
    assert_eq!(matches.len(), 1, "{matches:?}");
    Ok(matches.into_iter().next().unwrap())
}

#[test]
fn globs_rebuild_on_membership_changes_with_an_unchanged_definition_cache() -> Result<()> {
    let fixture = tempfile::Builder::new().prefix("forge glob ").tempdir()?;
    let root = fixture.path();
    fs::write(root.join(".forgeconfig"), "")?;
    write(root, "project.json", r#"{"project_name":"GlobProbe"}"#)?;
    write(
        root,
        "FORGE",
        r#"app = new Application {
    name = "GlobProbe"

    sources {
        new {
            files {
                "main.cpp"
                "Source/one.cpp"
                glob("Extras/entry?[12].cpp")
                glob("Source/one.cpp")
                glob("**/global.cpp")
                glob("./Assets/Rendering/**/*.cpp")
                glob("Extras/Editor/Assets/**/*.cpp")
                when (build.target.platform == build.host.platform) {
                    glob("Optional/*.cpp")
                }
                when (build.target.platform != build.host.platform) {
                    glob("Unavailable/*.cpp")
                }
            }
        }

        new {
            files {
                new Glob {
                    include {
                        "Source/**/*.{cpp,cxx}"
                    }
                    exclude {
                        "Source/Ignore/**"
                        "Source/**/omit*.cpp"
                    }
                }
            }
            compile_definitions {
                MARKED = 1
            }
        }
    }
}
"#,
    )?;
    let host = match std::env::consts::OS {
        "windows" => "Windows",
        "macos" => "Mac",
        _ => "Linux",
    };
    write(
        root,
        &format!("Platform/{host}/FORGE"),
        r#"app = new TargetExtension {
    name = "GlobProbe"

    sources {
        new {
            files {
                glob("Native/*.cpp")
            }
        }
    }
}
"#,
    )?;
    write(
        root,
        "Source/Owned/FORGE",
        "child = new Library {\n    name = \"Child\"\n    linkage = Linkage.INTERFACE\n}\n",
    )?;
    write(root, "Source/SeparateWorkspace/.forgeconfig", "")?;
    write(
        root,
        "Source/SeparateWorkspace/outside.cpp",
        "#error nested workspace\n",
    )?;
    write(
        root,
        "main.cpp",
        "#ifdef MARKED\n#error options leaked\n#endif\nint count = 0;\nint main() { return count; }\n",
    )?;
    let registration = "extern int count;\nnamespace { const int registered = ++count; }\n";
    let selected = format!("static_assert(MARKED == 1);\n{registration}");
    let unmarked = format!("#ifdef MARKED\n#error options leaked\n#endif\n{registration}");
    write(root, "Source/one.cpp", &selected)?;
    write(root, "Source/nested/two.cxx", &selected)?;
    write(root, "Source/global.cpp", &selected)?;
    write(root, "Assets/Rendering/Assets/selected.cpp", &unmarked)?;
    write(root, "Assets/Rendering/Owned/FORGE", "")?;
    write(root, "Extras/Editor/Assets/selected.cpp", &unmarked)?;
    write(root, "Extras/entryx1.cpp", &unmarked)?;
    write(root, "Optional/feature.cpp", &unmarked)?;
    write(root, &format!("Platform/{host}/Native/host.cpp"), &unmarked)?;
    for excluded in [
        "Extras/entryx3.cpp",
        "Extras/entryxx1.cpp",
        "Source/Ignore/unused.cpp",
        "Source/nested/omit_me.cpp",
        "Source/Owned/unrelated.cpp",
        "Assets/global.cpp",
        "Assets/Rendering/Owned/unrelated.cpp",
    ] {
        write(root, excluded, "#error this file must never be compiled\n")?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        symlink(
            root.join("Source/Ignore"),
            root.join("Source/link-directory"),
        )?;
        symlink(
            root.join("Source/Ignore/unused.cpp"),
            root.join("Source/link.cpp"),
        )?;
    }

    build(root)?;
    let probe = executable(root)?;
    assert_eq!(Command::new(&probe).status()?.code(), Some(8));
    let cache = definition_cache(root)?;

    write(root, "Source/nested/added.cpp", &selected)?;
    build(root)?;
    assert_eq!(Command::new(&probe).status()?.code(), Some(9));
    fs::rename(
        root.join("Source/nested/added.cpp"),
        root.join("Source/nested/added.txt"),
    )?;
    build(root)?;
    assert_eq!(Command::new(&probe).status()?.code(), Some(8));
    write(root, "Assets/Rendering/added.cpp", &unmarked)?;
    build(root)?;
    assert_eq!(Command::new(&probe).status()?.code(), Some(9));
    fs::remove_file(root.join("Assets/Rendering/added.cpp"))?;
    build(root)?;
    assert_eq!(Command::new(&probe).status()?.code(), Some(8));
    assert_eq!(definition_cache(root)?, cache);
    let noop = build(root)?;
    assert!(noop.contains("no work to do"), "{noop}");
    Ok(())
}

#[test]
fn invalid_patterns_missing_literals_and_empty_selections_report_errors() -> Result<()> {
    let fixture = tempfile::tempdir()?;
    let root = fixture.path();
    fs::write(root.join(".forgeconfig"), "")?;
    write(root, "project.json", r#"{"project_name":"BadGlob"}"#)?;
    write(root, "Source/existing.cpp", "")?;
    for (selection, context) in [
        (r#"glob("Source/[broken.cpp")"#, "[broken.cpp"),
        (r#"glob("Source/no_match*.cpp")"#, "no_match"),
        (r#""Source/missing.cpp""#, "missing.cpp"),
        ("new Glob {}", "glob"),
    ] {
        write(
            root,
            "FORGE",
            &format!(
                "app = new Application {{\n    name = \"BadGlob\"\n    sources {{\n        new {{\n            files {{\n                {selection}\n            }}\n        }}\n    }}\n}}\n"
            ),
        )?;
        let result = forge(root, &["check", "--target", "BadGlob"])?;
        let diagnostic = String::from_utf8(result.stderr)?.to_lowercase();
        assert!(!result.status.success(), "accepted {selection}");
        assert!(diagnostic.contains(context), "{selection}: {diagnostic}");
    }
    Ok(())
}
