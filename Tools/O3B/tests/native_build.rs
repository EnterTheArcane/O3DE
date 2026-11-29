// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::fs;
use std::path::Path;
use std::process::Command;

use o3b::Result;
use o3b::model::{
    CompileDefinition, GeneratedHeader, Kind, SourceOptions, Target, Visibility, Workspace,
};
use o3b::ninja::{BuildDirectory, BuildPlan, Configuration, Operation};
use o3b::toolchain::{Toolchain, find_program};

#[test]
fn graph_rejects_missing_targets_and_cycles() {
    let mut workspace = Workspace::default();
    workspace.targets.insert(
        "AZ/A".into(),
        Target {
            dependencies: Visibility {
                private: vec!["AZ/B".into()],
                ..Visibility::default()
            },
            ..Target::default()
        },
    );
    assert!(
        workspace
            .order()
            .unwrap_err()
            .to_string()
            .contains("missing target AZ/B required by AZ/A")
    );
    workspace.targets.insert(
        "AZ/B".into(),
        Target {
            dependencies: Visibility {
                public: vec!["AZ/A".into()],
                ..Visibility::default()
            },
            ..Target::default()
        },
    );
    assert!(
        workspace
            .order()
            .unwrap_err()
            .to_string()
            .contains("AZ/A -> AZ/B -> AZ/A")
    );
}

#[test]
fn test_command_stages_runtime_data_and_reports_failure() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let workspace = directory.path();
    fs::write(
        workspace.join("project.json"),
        r#"{"project_name":"TestDeployment"}"#,
    )?;
    fs::write(workspace.join("fixture.txt"), "expected\n")?;
    fs::write(
        workspace.join("main.cpp"),
        r#"
#include <chrono>
#include <fstream>
#include <string>
#include <thread>
int main(int argc, char** argv)
{
    if (argc == 2 && std::string(argv[1]) == "wait")
    {
        std::this_thread::sleep_for(std::chrono::seconds(5));
        return 0;
    }
    if (argc != 3)
    {
        return 2;
    }
    std::ifstream stream(argv[1]);
    std::string value;
    std::getline(stream, value);
    return value != argv[2];
}
"#,
    )?;
    fs::write(
        workspace.join("O3B"),
        r#"
reader = new Application {
    name = "Reader"
    sources {
        "main.cpp"
    }
    runtime_data {
        new {
            input = "fixture.txt"
            destination = "assets/nested/fixture.txt"
        }
    }
    tests {
        ["main"] {
            arguments {
                "assets/nested/fixture.txt"
            }
        }
        ["timeout"] {
            arguments {
                "wait"
            }
            timeout_seconds = 1
        }
    }
}
"#,
    )?;
    let run = |expected| {
        Command::new(env!("CARGO_BIN_EXE_O3B"))
            .current_dir(workspace)
            .args(["test", "--target", "Reader", "--", expected])
            .output()
    };
    let passed = run("expected")?;
    assert!(
        passed.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&passed.stdout),
        String::from_utf8_lossy(&passed.stderr)
    );
    let failed = run("incorrect")?;
    assert!(!failed.status.success());
    assert!(String::from_utf8_lossy(&failed.stderr).contains("[FAIL] Reader (main)"));
    assert!(String::from_utf8_lossy(&failed.stdout).contains("no work to do"));
    let timeout = Command::new(env!("CARGO_BIN_EXE_O3B"))
        .current_dir(workspace)
        .args(["test", "--target", "Reader", "--suite", "timeout"])
        .output()?;
    assert!(!timeout.status.success());
    assert!(String::from_utf8_lossy(&timeout.stderr).contains("exceeded the 1-second timeout"));
    Ok(())
}

#[cfg(not(windows))]
#[test]
fn loads_a_sibling_shared_library_from_another_working_directory() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let workspace = directory.path();
    fs::write(
        workspace.join("project.json"),
        r#"{"project_name":"SharedProbe"}"#,
    )?;
    fs::write(
        workspace.join("library.cpp"),
        r#"
extern "C" int internal_c();
extern "C" int internal_cpp() { return 2; }
extern "C" __attribute__((visibility("default"))) int provider_value() { return 3; }
extern "C" __attribute__((visibility("default"))) int library_value()
{
    return internal_cpp() + internal_c();
}
"#,
    )?;
    fs::write(
        workspace.join("internal.c"),
        "int internal_c(void) { return 40; }\n",
    )?;
    fs::write(
        workspace.join("override.c"),
        "int exported_c(void) { return 1; }\n",
    )?;
    fs::write(
        workspace.join("primary.c"),
        "int provider_value(void) { return 4; }\n",
    )?;
    fs::write(
        workspace.join("main.cpp"),
        r#"
#include <dlfcn.h>

extern "C" int library_value();
extern "C" int exported_c();
extern "C" int provider_value();

int main()
{
    if (provider_value() != 4)
    {
        return 1;
    }
    return library_value() != 42 || exported_c() != 1
        || dlsym(RTLD_DEFAULT, "internal_cpp") != nullptr
        || dlsym(RTLD_DEFAULT, "internal_c") != nullptr;
}
"#,
    )?;
    fs::write(
        workspace.join("O3B"),
        r#"
library = new Library {
    name = "Sibling"
    linkage = "shared"
    sources {
        "library.cpp"
        "internal.c"
        "override.c"
    }
    source_options {
        new {
            files {
                "override.c"
            }
            compile_options {
                "-fvisibility=default"
            }
        }
    }
}

primary = new Library {
    name = "Primary"
    linkage = "static"
    sources {
        "primary.c"
    }
}

application = new Application {
    name = "SharedProbe"
    sources {
        "main.cpp"
    }
    dependencies {
        private {
            "Sibling"
        }
        public {
            "Primary"
        }
    }
    system_libraries {
        private {
            when (build.target_platform == "Linux") {
                "dl"
            }
        }
    }
}
"#,
    )?;
    let output = Command::new(env!("CARGO_BIN_EXE_O3B"))
        .current_dir(workspace)
        .args(["build", "--target", "SharedProbe"])
        .output()?;
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let configurations =
        fs::read_dir(workspace.join("build/o3b"))?.collect::<std::io::Result<Vec<_>>>()?;
    for configuration in configurations {
        if !configuration.file_type()?.is_dir() {
            continue;
        }
        for entry in fs::read_dir(configuration.path())? {
            let binary = entry?.path().join("bin/Profile/SharedProbe");
            if binary.is_file() {
                assert!(
                    Command::new(binary)
                        .current_dir(workspace)
                        .status()?
                        .success()
                );
                return Ok(());
            }
        }
    }
    Err("missing SharedProbe executable".into())
}

#[test]
fn native_unity_build_and_incremental_header() -> Result<()> {
    let root = tempfile::Builder::new()
        .prefix("o3b native fixture ")
        .tempdir()?;
    let source = root.path().join("source");
    let build = root.path().join("build");
    fs::create_dir(&source)?;
    let main = source.join("main.cpp");
    let header = source.join("value.txt");
    fs::write(
        &main,
        "#include \"generated.h\"\nint archive();\nint main() { return archive() == VALUE ? 0 : 1; }\n",
    )?;
    fs::write(&header, "#define VALUE 42\n")?;
    let function = source.join("library.cpp");
    fs::write(
        &function,
        "extern \"C\" int part(void);\nint archive() { return part(); }\n",
    )?;
    let part = source.join("part.c");
    fs::write(&part, "int part(void) { return 42; }\n")?;

    let mut workspace = Workspace::default();
    workspace.targets.insert(
        "AZ/Object".into(),
        Target {
            kind: Kind::Object,
            sources: vec![part],
            ..Target::default()
        },
    );
    workspace.targets.insert(
        "AZ/Archive".into(),
        Target {
            sources: vec![function],
            dependencies: Visibility {
                private: vec!["AZ/Object".into()],
                ..Visibility::default()
            },
            ..Target::default()
        },
    );
    let mut target = Target {
        kind: Kind::Executable,
        sources: vec![main],
        dependencies: Visibility {
            private: vec!["AZ/Archive".into()],
            ..Visibility::default()
        },
        generated_headers: vec![GeneratedHeader {
            input: header.clone(),
            name: "generated.h".into(),
        }],
        ..Target::default()
    };
    for index in 0..9 {
        let path = source.join(format!("extra_{index}.cpp"));
        fs::write(
            &path,
            format!("int value_{index}() {{ return {index}; }}\n"),
        )?;
        target.sources.push(path);
    }
    for index in 0..2 {
        let path = source.join(format!("excluded_{index}.cpp"));
        fs::write(
            &path,
            format!(
                "namespace {{ int duplicate = {index}; }}\nint excluded_{index}() {{ return duplicate; }}\n"
            ),
        )?;
        target.sources.push(path.clone());
        target.unity.excluded_sources.push(path);
    }
    let defined = source.join("with_definition.cpp");
    fs::write(
        &defined,
        "#if SPECIFIC != 19\n#error bad per-file flags\n#endif\n",
    )?;
    target.source_options.push(SourceOptions {
        files: vec![defined.clone().into()],
        compile_definitions: vec![CompileDefinition::new("SPECIFIC", Some("19".into()))?],
        ..SourceOptions::default()
    });
    target.sources.push(defined);
    let unicode = source.join("source 文.cpp");
    fs::write(&unicode, "int unicode_path() { return 42; }\n")?;
    target.unity.excluded_sources.push(unicode.clone());
    target.sources.push(unicode);
    workspace.targets.insert("AZ/Example".into(), target);

    let tools = Toolchain::discover()?;
    let ninja = find_program("ninja")?;
    let plan = BuildPlan::lower(
        &workspace,
        &tools,
        Configuration::Profile,
        true,
        Path::new(env!("CARGO_BIN_EXE_O3B")),
        None,
    )?;
    let dir = BuildDirectory::open(&build)?;
    dir.publish(&plan, tools.family)?;
    assert!(
        dir.build(&ninja, &tools, Some("AZ/Example"), Some(4), false)?
            .success()
    );
    let output = build.join(if cfg!(windows) {
        "bin/Profile/Example.exe"
    } else {
        "bin/Profile/Example"
    });
    assert!(Command::new(&output).status()?.success());
    let before = fs::metadata(&output)?.modified()?;
    dir.publish(&plan, tools.family)?;
    assert!(
        dir.build(&ninja, &tools, Some("AZ/Example"), Some(4), false)?
            .success()
    );
    assert_eq!(before, fs::metadata(&output)?.modified()?);
    fs::write(&header, "#define VALUE 43\n")?;
    assert!(
        dir.build(&ninja, &tools, Some("AZ/Example"), Some(4), false)?
            .success()
    );
    assert_eq!(Command::new(&output).status()?.code(), Some(1));
    dir.clean(Some("AZ/Example"))?;
    assert!(!output.exists());
    assert!(header.is_file());
    let prebuilt = plan
        .actions
        .iter()
        .find(|action| action.owner == "AZ/Archive" && action.operation == Operation::Archive)
        .expect("archive action");
    let archive = build.join(&prebuilt.outputs[0]);
    workspace.targets.insert(
        "3rdParty/Prebuilt".into(),
        Target {
            kind: Kind::Imported,
            library_file: Some(archive.clone()),
            ..Target::default()
        },
    );
    workspace.targets.remove("AZ/Archive");
    workspace.targets.remove("AZ/Object");
    workspace
        .targets
        .get_mut("AZ/Example")
        .unwrap()
        .dependencies
        .private = vec!["3rdParty/Prebuilt".into()];
    let consumer = BuildDirectory::open(&root.path().join("consumer"))?;
    let plan = BuildPlan::lower(
        &workspace,
        &tools,
        Configuration::Profile,
        false,
        Path::new(env!("CARGO_BIN_EXE_O3B")),
        None,
    )?;
    consumer.publish(&plan, tools.family)?;
    assert!(
        consumer
            .build(&ninja, &tools, Some("AZ/Example"), Some(4), false)?
            .success()
    );
    consumer.clean(None)?;
    assert!(archive.is_file());
    Ok(())
}

#[cfg(windows)]
#[test]
fn windows_resource_compilation_tracks_local_headers_and_assets() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let workspace = directory.path();
    fs::write(
        workspace.join("project.json"),
        r#"{"project_name":"ResourceTest"}"#,
    )?;
    fs::create_dir(workspace.join("resource headers"))?;
    fs::create_dir(workspace.join("media"))?;
    let header = workspace.join("resource headers/ids.h");
    let asset = workspace.join("media/payload.bin");
    fs::write(&header, "#define RESOURCE_NUMBER 41\n")?;
    fs::write(&asset, b"a")?;
    fs::write(
        workspace.join("media/data.rc"),
        r#"
#include "ids.h"
#if ENABLE_PAYLOAD != 1
#error Missing resource compile definition
#endif
RESOURCE_NUMBER RCDATA "payload.bin"
"#,
    )?;
    fs::write(
        workspace.join("main.cpp"),
        r#"
#include <windows.h>
#include <cstdlib>

int main(int argc, char** argv)
{
    if (argc != 3)
    {
        return 1;
    }
    HMODULE module = GetModuleHandleW(nullptr);
    HRSRC resource = FindResourceW(module, MAKEINTRESOURCEW(std::atoi(argv[1])), MAKEINTRESOURCEW(10));
    if (!resource || SizeofResource(module, resource) != 1)
    {
        return 2;
    }
    const char* data = static_cast<const char*>(LockResource(LoadResource(module, resource)));
    return !data || *data != argv[2][0];
}
"#,
    )?;
    fs::write(
        workspace.join("O3B"),
        r#"
app = new Application {
    name = "ResourceReader"
    sources { "main.cpp"; "media/data.rc" }
    include_directories { private { "resource headers" } }
    compile_definitions { private { ENABLE_PAYLOAD = 1 } }
    windows_resource_inputs {
        "resource headers/ids.h"
        "media/payload.bin"
    }
    tests { ["main"] {} }
}
"#,
    )?;
    let run = |id: &str, expected: &str| -> Result<String> {
        let output = Command::new(env!("CARGO_BIN_EXE_O3B"))
            .current_dir(workspace)
            .args(["test", "--target", "ResourceReader", "--", id, expected])
            .output()?;
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(String::from_utf8(output.stdout)?)
    };
    run("41", "a")?;
    assert!(run("41", "a")?.contains("no work to do"));
    fs::write(asset, b"b")?;
    run("41", "b")?;
    fs::write(header, "#define RESOURCE_NUMBER 42\n")?;
    run("42", "b")?;
    Ok(())
}
