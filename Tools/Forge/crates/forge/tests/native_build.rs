// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::fs;
use std::path::Path;
use std::process::Command;

use forge::Result;
use forge::model::Dependency;
use forge::model::{
    CompileDefinition, GeneratedHeader, Kind, SourceOptions, Target, Visibility, Workspace,
};
use forge::ninja::{BuildDirectory, BuildPlan, Configuration, Operation};
use forge::toolchain::{Toolchain, find_program};

#[test]
fn execution_options_follow_ninja_and_ide_commands() -> Result<()> {
    let fixture = tempfile::tempdir()?;
    let root = fixture.path();
    fs::write(root.join(".forgeconfig"), "")?;
    fs::write(root.join("project.json"), r#"{"project_name":"Pools"}"#)?;
    fs::write(root.join("lib.c"), "int value(void) { return 0; }\n")?;
    fs::write(
        root.join("main.cpp"),
        "extern \"C\" int value();\nint main() { return value(); }\n",
    )?;
    fs::write(root.join("data.txt"), "fixture")?;
    fs::write(root.join("pch.h"), "#define PCH_VALUE 1\n")?;
    fs::write(
        root.join("uses_pch.cpp"),
        "int pch_value() { return PCH_VALUE; }\n",
    )?;
    fs::write(
        root.join("FORGE"),
        r#"
library = new Library {
    name = "Core"
    linkage = Linkage.STATIC

    sources {
        new {
            files {
                "lib.c"
            }
        }
    }
}

application = new Application {
    name = "Runner"

    sources {
        new {
            files {
                "main.cpp"
            }
        }

        new {
            files {
                "uses_pch.cpp"
            }

            unity = false

            precompiled_header {
                file = "pch.h"
            }
        }
    }

    dependencies {
        private {
            "Core"
        }
    }

    runtime_data {
        new {
            input = "data.txt"
            destination = "data.txt"
        }
    }
}
"#,
    )?;
    let cache_directory = root.join("compiler cache");
    fs::create_dir(&cache_directory)?;
    fs::write(
        cache_directory.join(format!("sccache{}", std::env::consts::EXE_SUFFIX)),
        b"",
    )?;
    let custom_launcher = format!("./compiler cache/custom{}", std::env::consts::EXE_SUFFIX);
    fs::write(
        root.join(&custom_launcher),
        "#!/bin/sh\nprintf '%s\\n' \"$1\" >> compiler-launches.log\nexec \"$@\"\n",
    )?;
    let path = std::env::var_os("PATH").unwrap_or_default();
    let path =
        std::env::join_paths(std::iter::once(cache_directory).chain(std::env::split_paths(&path)))?;
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_Forge"))
            .current_dir(root)
            .env("PATH", &path)
            .arg(args[0])
            .args(["--offline", "--target", "Runner"])
            .args(&args[1..])
            .output()
    };
    let generated = run(&[
        "generate",
        "--generator=msbuild",
        "--executor=ninja",
        "--jobs=5",
        "--compile-jobs=3",
        "--link-jobs=1",
        "--compiler-launcher=sccache",
    ])?;
    assert!(generated.status.success(), "{generated:?}");
    let stdout = String::from_utf8(generated.stdout)?;
    let ide = Path::new(stdout.lines().last().unwrap()).parent().unwrap();
    let project = fs::read_to_string(
        ide.join(forge::ninja::alias("Runner"))
            .with_extension("vcxproj"),
    )?;
    let commands: Vec<_> = project
        .lines()
        .filter(|line| line.contains("CommandLine>") && line.contains("<NMake"))
        .collect();
    assert!(commands.len() >= 3);
    for line in commands {
        let clean = line.contains("<NMakeCleanCommandLine>");
        assert!(
            line.contains("--config") && line.contains("--arch"),
            "{line}"
        );
        for flag in [
            "--executor=ninja",
            "--jobs=5",
            "--compile-jobs=3",
            "--link-jobs=1",
            "--compiler-launcher=sccache",
        ] {
            assert_eq!(line.contains(flag), !clean, "{line}");
        }
    }
    let manifest = ide.parent().unwrap().join("build.ninja");
    let database = manifest.with_file_name("compile_commands.json");
    let compiler_commands = fs::read(&database)?;
    let graph = fs::read_to_string(&manifest)?;
    let edges: Vec<_> = graph.split("\nbuild ").collect();
    for description in ["precompile ", "uses_pch.cpp"] {
        let edge = edges
            .iter()
            .find(|edge| {
                edge.lines().any(|line| {
                    line.trim().starts_with("description = CXX ") && line.contains(description)
                })
            })
            .unwrap();
        assert!(!edge.contains("compiler cache"), "{edge}");
    }
    for (pool, depth) in [("Compile", 3), ("Link", 1)] {
        assert!(
            graph.contains(&format!("pool {pool}\n  depth = {depth}\n")),
            "{graph}"
        );
    }
    for (operation, pool) in [
        ("C", Some("Compile")),
        ("CXX", Some("Compile")),
        ("ARCHIVE", Some("Link")),
        ("LINK", Some("Link")),
        ("COPY", None),
    ] {
        let edge = edges
            .iter()
            .find(|edge| {
                edge.contains(&format!("description = {operation} "))
                    && !edge.contains("precompile ")
                    && !edge.contains("uses_pch.cpp")
            })
            .unwrap();
        assert_eq!(
            edge.lines()
                .find_map(|line| line.trim().strip_prefix("pool = ")),
            pool,
            "{edge}"
        );
        let invocation = edge
            .lines()
            .find_map(|line| {
                let line = line.trim();
                line.strip_prefix("program = ")
                    .or_else(|| line.strip_prefix("command = "))
            })
            .unwrap_or_else(|| panic!("missing command for {operation}: {edge}"));
        assert_eq!(
            invocation.contains("compiler cache"),
            matches!(operation, "C" | "CXX"),
            "{edge}"
        );
    }
    let generated = run(&["generate", "--compiler-launcher", &custom_launcher])?;
    assert!(generated.status.success(), "{generated:?}");
    let project = fs::read_to_string(
        ide.join(forge::ninja::alias("Runner"))
            .with_extension("vcxproj"),
    )?;
    assert!(project.lines().any(|line| {
        line.contains("--compiler-launcher=")
            && line.contains("compiler cache")
            && line.contains("custom")
            && !line.contains(&custom_launcher)
    }));
    let graph = fs::read_to_string(&manifest)?;
    for description in ["precompile ", "uses_pch.cpp"] {
        let edge = graph
            .split("\nbuild ")
            .find(|edge| {
                edge.lines().any(|line| {
                    line.trim().starts_with("description = CXX ") && line.contains(description)
                })
            })
            .unwrap();
        assert!(
            edge.lines()
                .any(|line| line.starts_with("  program = ") && line.contains("custom")),
            "{edge}"
        );
        assert!(edge.lines().next().unwrap().contains("custom"), "{edge}");
    }
    assert_eq!(fs::read(&database)?, compiler_commands);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        let launcher = root.join(&custom_launcher);
        fs::set_permissions(&launcher, fs::Permissions::from_mode(0o755))?;
        let args = [
            "build",
            "--executor=ninja",
            "--compiler-launcher",
            &custom_launcher,
        ];
        let built = run(&args)?;
        assert!(built.status.success(), "{built:?}");
        let executions = manifest.with_file_name("compiler-launches.log");
        let initial = fs::read_to_string(&executions)?.lines().count();
        assert!(initial >= 4);
        let unchanged = run(&args)?;
        assert!(unchanged.status.success(), "{unchanged:?}");
        assert!(String::from_utf8(unchanged.stdout)?.contains("no work to do"));
        std::fs::OpenOptions::new()
            .append(true)
            .open(launcher)
            .and_then(|mut file| std::io::Write::write_all(&mut file, b"# changed\n"))?;
        let rebuilt = run(&args)?;
        assert!(rebuilt.status.success(), "{rebuilt:?}");
        assert_eq!(
            fs::read_to_string(&executions)?.lines().count(),
            2 * initial
        );
    }
    let initial = run(&[
        "build",
        "--executor=ninja",
        "--compile-jobs=3",
        "--link-jobs=1",
    ])?;
    assert!(initial.status.success(), "{initial:?}");
    assert_eq!(fs::read(&database)?, compiler_commands);
    let repeated = run(&["build", "--executor=ninja", "--link-jobs=2"])?;
    assert!(repeated.status.success(), "{repeated:?}");
    assert!(String::from_utf8(repeated.stdout)?.contains("no work to do"));
    let graph = fs::read_to_string(manifest)?;
    assert!(!graph.contains("pool Compile"));
    assert!(graph.contains("pool Link\n  depth = 2\n"));
    assert!(!run(&["build", "--link-jobs=0"])?.status.success());
    let missing = run(&["configure", "--compiler-launcher=./missing-launcher"])?;
    assert!(!missing.status.success());
    assert!(String::from_utf8(missing.stderr)?.contains("compiler launcher ./missing-launcher"));
    let oversized = run(&["generate", "--compile-jobs=2147483648"])?;
    assert!(!oversized.status.success());
    assert!(String::from_utf8(oversized.stderr)?.contains("exceeds 2147483647"));
    Ok(())
}

#[test]
fn compiler_outputs_follow_tool_search_order_and_ignore_repeated_directories() -> Result<()> {
    let fixture = tempfile::tempdir()?;
    let root = fixture.path();
    fs::write(root.join(".forgeconfig"), "")?;
    fs::write(root.join("project.json"), r#"{"project_name":"PathProbe"}"#)?;
    fs::write(
        root.join("FORGE"),
        r#"
probe = new Application {
    name = "Probe"

    sources {
        new {
            files {
                "main.cpp"
            }
        }
    }
}
"#,
    )?;
    fs::write(root.join("main.cpp"), "int main() { return 0; }\n")?;
    let first = root.join("first");
    let second = root.join("second");
    fs::create_dir(&first)?;
    fs::create_dir(&second)?;
    let path = std::env::var_os("PATH").unwrap();
    let cases: &[(&[&Path], bool)] = &[
        (&[], true),
        (&[&first, &second], cfg!(unix)),
        (&[&first, &second, &first, &second], false),
        (&[&second, &first], cfg!(unix)),
    ];
    for &(prefix, rebuild) in cases {
        let environment = std::env::join_paths(
            prefix
                .iter()
                .map(|p| p.to_path_buf())
                .chain(std::env::split_paths(&path)),
        )?;
        let result = Command::new(env!("CARGO_BIN_EXE_Forge"))
            .current_dir(root)
            .env("PATH", environment)
            .args([
                "build",
                "--offline",
                "--target",
                "Probe",
                "--executor=ninja",
            ])
            .output()?;
        assert!(result.status.success(), "{result:?}");
        let stdout = String::from_utf8(result.stdout)?;
        assert_eq!(stdout.contains("CXX"), rebuild, "{prefix:?}: {stdout}");
        assert_eq!(stdout.contains("LINK"), rebuild, "{prefix:?}: {stdout}");
    }
    Ok(())
}

#[test]
fn replacing_the_selected_compiler_invalidates_the_toolchain_stamp() -> Result<()> {
    let fixture = tempfile::tempdir()?;
    let mut tools = Toolchain::discover()?;
    tools.cpp = fixture.path().join("compiler");
    let stamp = || -> Result<Vec<u8>> {
        let plan = BuildPlan::lower(
            &Workspace::default(),
            &tools,
            Configuration::Profile,
            false,
            Path::new(env!("CARGO_BIN_EXE_Forge")),
            None,
        )?;
        Ok(plan.files[Path::new("Toolchain.stamp")].clone())
    };
    fs::write(&tools.cpp, "first")?;
    let initial = stamp()?;
    fs::write(&tools.cpp, "second")?;
    assert_ne!(stamp()?, initial);
    Ok(())
}

#[test]
fn uic_headers_follow_the_visibility_of_nested_include_directories() -> Result<()> {
    let fixture = tempfile::tempdir()?;
    let root = fixture.path();
    let native = root.join("native");
    let form = native.join("ui/window.ui");
    fs::create_dir_all(form.parent().unwrap())?;
    fs::write(&form, "")?;
    let widget = native.join("Widget.hpp");
    fs::write(&widget, "#include <ui/ui_window.h>\n")?;
    let mut workspace = Workspace::default();
    let library = root.join("qt.lib");
    fs::write(&library, "")?;
    workspace.targets.insert(
        "Qt".into(),
        Target {
            kind: Kind::Imported,
            library_file: Some(library),
            qt_tools_directory: Some(root.into()),
            ..Target::default()
        },
    );
    workspace.targets.insert(
        "Widgets".into(),
        Target {
            kind: Kind::Static,
            includes: Visibility {
                public: vec![root.into()],
                private: vec![native],
                ..Default::default()
            },
            dependencies: Visibility {
                private: vec![Dependency::Target("Qt".into())],
                ..Default::default()
            },
            sources: forge::model::ResolvedSources {
                qt: vec![
                    forge::generators::Qt {
                        meta_objects: vec![widget],
                        ..Default::default()
                    },
                    forge::generators::Qt {
                        ui_include_root: Some(root.into()),
                        user_interfaces: vec![form],
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
            ..Target::default()
        },
    );
    workspace.targets.insert(
        "Consumer".into(),
        Target {
            kind: Kind::Executable,
            dependencies: Visibility {
                private: vec![Dependency::Target("Widgets".into())],
                ..Default::default()
            },
            ..Target::default()
        },
    );
    let plan = BuildPlan::lower(
        &workspace,
        &Toolchain::discover()?,
        Configuration::Profile,
        false,
        Path::new(env!("CARGO_BIN_EXE_Forge")),
        None,
    )?;
    let generated = &plan
        .actions
        .iter()
        .find(|a| a.operation == Operation::Uic)
        .unwrap()
        .outputs[0];
    let moc = plan
        .actions
        .iter()
        .find(|action| action.operation == Operation::Moc)
        .unwrap();
    assert!(moc.order_only.contains(generated));
    assert!(
        moc.arguments
            .iter()
            .filter_map(|arg| arg.strip_prefix("-I"))
            .any(|dir| Path::new(dir).join("ui/ui_window.h") == *generated)
    );
    let resolves = |target: &str, header: &str| {
        plan.includes[target]
            .iter()
            .any(|directory| directory.join(header) == *generated)
    };
    assert!(resolves("Widgets", "native/ui/ui_window.h"));
    assert!(resolves("Widgets", "ui/ui_window.h"));
    assert!(resolves("Consumer", "native/ui/ui_window.h"));
    assert!(!resolves("Consumer", "ui/ui_window.h"));
    Ok(())
}

#[test]
fn editing_a_library_export_file_relinks_its_consumer() -> Result<()> {
    let fixture = tempfile::tempdir()?;
    let root = fixture.path();
    fs::write(root.join(".forgeconfig"), "")?;
    fs::write(
        root.join("project.json"),
        r#"{"project_name":"ExportProbe"}"#,
    )?;
    fs::write(
        root.join("symbols.c"),
        "int first_export(void) { return 0; }\nint second_export(void) { return 1; }\n",
    )?;
    fs::write(
        root.join("main.c"),
        "int first_export(void);\nint main(void) { return first_export(); }\n",
    )?;
    fs::write(
        root.join("FORGE"),
        r#"
library = new Library {
    name = "Symbols"
    linkage = Linkage.SHARED
    sources {
        new {
            files {
                "symbols.c"
            }
        }
    }
    export_file = "exports, list"
    compile_options {
        private { when (build.target.platform != "Windows") { "-fvisibility=default" } }
    }
}
probe = new Application {
    name = "ExportProbe"
    sources {
        new {
            files {
                "main.c"
            }
        }
    }
    dependencies { private { "Symbols" } }
}
"#,
    )?;
    let export = |symbol: &str| {
        if cfg!(windows) {
            format!("EXPORTS\n    {symbol}\n")
        } else if cfg!(target_os = "macos") {
            format!("_{symbol}\n")
        } else {
            format!("{{ global: {symbol}; local: *; }};\n")
        }
    };
    let build = || {
        Command::new(env!("CARGO_BIN_EXE_Forge"))
            .current_dir(root)
            .args(["build", "--offline", "--target", "ExportProbe"])
            .output()
    };
    let file = root.join("exports, list");
    fs::write(&file, export("first_export"))?;
    let initial = build()?;
    assert!(initial.status.success(), "{initial:?}");
    fs::write(&file, export("second_export"))?;
    let changed = build()?;
    assert!(!changed.status.success(), "{changed:?}");
    assert!(
        String::from_utf8_lossy(&changed.stdout).contains("first_export")
            || String::from_utf8_lossy(&changed.stderr).contains("first_export"),
        "{changed:?}"
    );
    Ok(())
}

#[test]
fn imported_static_archives_resolve_cycles_and_track_each_archive() -> Result<()> {
    let fixture = tempfile::tempdir()?;
    let producer = fixture.path().join("producer");
    let consumer = fixture.path().join("consumer");
    for directory in [&producer, &consumer] {
        fs::create_dir(directory)?;
        fs::write(directory.join(".forgeconfig"), "")?;
        fs::write(
            directory.join("project.json"),
            r#"{"project_name":"ArchiveProbe"}"#,
        )?;
    }
    fs::write(
        producer.join("entry.c"),
        "int bridge(void); int entry(void) { return bridge(); }",
    )?;
    fs::write(producer.join("late.c"), "int late(void) { return 17; }")?;
    fs::write(
        producer.join("bridge.c"),
        "int late(void); int bridge(void) { return late(); }",
    )?;
    fs::write(
        producer.join("FORGE"),
        r#"
first = new Library { name = "First"; linkage = Linkage.STATIC; sources {
        new {
            files {
                "entry.c"; "late.c"
            }
        }
    }; unity { enabled = false } }
second = new Library { name = "Second"; linkage = Linkage.STATIC; sources {
        new {
            files {
                "bridge.c"
            }
        }
    } }
"#,
    )?;
    let run = |directory: &Path, args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_Forge"))
            .current_dir(directory)
            .arg(args[0])
            .arg("--offline")
            .args(&args[1..])
            .output()
    };
    let built = run(&producer, &["build"])?;
    assert!(built.status.success(), "{built:?}");
    let root = glob::Pattern::escape(&producer.to_string_lossy().replace('\\', "/"));
    let mut archives = Vec::new();
    for name in ["First", "Second"] {
        let filename = if cfg!(windows) {
            format!("{name}.lib")
        } else {
            format!("lib{name}.a")
        };
        let file = glob::glob(&format!(
            "{root}/Build/Native/*/*/Intermediate/{name}_*/{filename}"
        ))?
        .next()
        .ok_or("missing fixture archive")??;
        fs::copy(file, consumer.join(&filename))?;
        archives.push(filename);
    }
    fs::write(
        consumer.join("main.c"),
        "int entry(void); int main(void) { return entry() != 17; }",
    )?;
    fs::write(
        consumer.join("FORGE"),
        format!(
            r#"
sdk = new ImportedLibrary {{
    name = "Pair"
    static_archives {{ "{}"; "{}" }}
    dependencies {{
        private {{
            when (build.target.platform == Platform.WINDOWS) {{
                system("version")
            }} else {{
                system("m")
            }}
            when (build.target.platform == Platform.MAC) {{
                framework("Cocoa")
            }}
        }}
    }}
}}
wrapper = new Library {{
    name = "Wrapper"
    linkage = Linkage.INTERFACE
    dependencies {{ interface {{ "Pair" }} }}
}}
probe = new Application {{
    name = "Probe"
    sources {{
        new {{
            files {{
                "main.c"
            }}
        }}
    }}
    dependencies {{ private {{ "Pair"; "Wrapper" }} }}
    tests {{ ["main"] {{}} }}
}}
"#,
            archives[0], archives[1]
        ),
    )?;
    let passed = run(
        &consumer,
        &["test", "--executor=ninja", "--target", "Probe"],
    )?;
    assert!(passed.status.success(), "{passed:?}");
    let root = glob::Pattern::escape(&consumer.to_string_lossy().replace('\\', "/"));
    let manifest = glob::glob(&format!("{root}/Build/Native/*/*/build.ninja"))?
        .next()
        .ok_or("missing consumer manifest")??;
    let manifest = fs::read_to_string(manifest)?;
    let arguments = manifest
        .lines()
        .find(|line| line.trim_start().starts_with("arguments = ") && line.contains(&archives[1]))
        .ok_or("missing Probe link arguments")?;
    let system_library = if cfg!(windows) { "version.lib" } else { "-lm" };
    for operand in [archives[0].as_str(), archives[1].as_str(), system_library] {
        assert_eq!(arguments.matches(operand).count(), 1, "{arguments}");
    }
    if cfg!(target_os = "linux") {
        assert_eq!(arguments.matches("--start-group").count(), 1, "{arguments}");
        assert_eq!(arguments.matches("--end-group").count(), 1, "{arguments}");
    }
    let exported = fixture.path().join("archive SDK");
    let installed = run(
        &consumer,
        &[
            "install",
            "--sdk",
            "--target",
            "Pair",
            "--output",
            exported.to_str().unwrap(),
        ],
    )?;
    assert!(installed.status.success(), "{installed:?}");
    let catalog = fs::read_to_string(exported.join("SdkTargets.pkl"))?;
    let system = if cfg!(windows) {
        r#"system("version")"#
    } else {
        r#"system("m")"#
    };
    assert!(catalog.contains(system), "{catalog}");
    if cfg!(target_os = "macos") {
        assert!(catalog.contains(r#"framework("Cocoa")"#), "{catalog}");
        assert_eq!(arguments.matches("-framework").count(), 1, "{arguments}");
    }

    fs::write(
        consumer.join(&archives[1]),
        fs::read(consumer.join(&archives[0]))?,
    )?;
    let relink = run(&consumer, &["build", "--target", "Probe"])?;
    assert!(!relink.status.success(), "{relink:?}");
    assert!(
        String::from_utf8_lossy(&relink.stdout).contains("bridge")
            || String::from_utf8_lossy(&relink.stderr).contains("bridge"),
        "{relink:?}"
    );
    fs::rename(&exported, fixture.path().join("relocated archive SDK"))?;
    fs::rename(&consumer, fixture.path().join("original consumer"))?;
    fs::create_dir(&consumer)?;
    fs::write(consumer.join(".forgeconfig"), "")?;
    fs::write(
        consumer.join("project.json"),
        r#"{"project_name":"Detached","external_subdirectories":["../relocated archive SDK"]}"#,
    )?;
    fs::write(
        consumer.join("main.c"),
        "int entry(void); int main(void) { return entry() != 17; }",
    )?;
    fs::write(
        consumer.join("FORGE"),
        r#"
probe = new Application {
    name = "Probe"

    sources {
        new {
            files {
                "main.c"
            }
        }
    }
    dependencies {
        private {
            "Pair"
        }
    }
    tests {
        ["main"] {}
    }
}
"#,
    )?;
    let passed = run(&consumer, &["test", "--target", "Probe"])?;
    assert!(passed.status.success(), "{passed:?}");
    Ok(())
}

#[cfg(windows)]
#[test]
fn package_system_header_precedes_windows_sdk_headers() -> Result<()> {
    let fixture = tempfile::tempdir()?;
    let root = fixture.path();
    let package = root.join("package");
    let sdk = root.join("sdk");
    fs::create_dir(&package)?;
    fs::create_dir(&sdk)?;
    fs::write(package.join("precedence.h"), "#define PRECEDENCE 43\n")?;
    fs::write(
        sdk.join("precedence.h"),
        "#error SDK header shadowed the package\n",
    )?;
    let source = root.join("main.cpp");
    fs::write(
        &source,
        "#include <precedence.h>\nstatic_assert(PRECEDENCE == 43);\nint main() { return 0; }\n",
    )?;

    let mut workspace = Workspace::default();
    workspace.targets.insert(
        "HeaderOrder".into(),
        Target {
            kind: Kind::Executable,
            sources: forge::model::ResolvedSources {
                cxx: vec![source],
                ..Default::default()
            },
            system_include_directories: Visibility {
                private: vec![package],
                ..Visibility::default()
            },
            ..Target::default()
        },
    );
    let mut tools = Toolchain::discover()?;
    tools.includes.insert(0, sdk);
    let plan = BuildPlan::lower(
        &workspace,
        &tools,
        Configuration::Profile,
        false,
        Path::new(env!("CARGO_BIN_EXE_Forge")),
        None,
    )?;
    let output = BuildDirectory::open(&root.join("output"))?;
    output.publish(&plan, tools.family, Default::default())?;
    let ninja = find_program("ninja")?;
    assert!(
        output
            .build(&ninja, &tools, ["HeaderOrder"], Some(2), false)?
            .success()
    );
    assert!(
        Command::new(
            output
                .path()
                .join(plan.linked_output("HeaderOrder").unwrap())
        )
        .status()?
        .success()
    );
    Ok(())
}

#[test]
fn graph_rejects_missing_targets_and_cycles() {
    let mut workspace = Workspace::default();
    workspace.targets.insert(
        "AZ/A".into(),
        Target {
            dependencies: Visibility {
                private: vec![Dependency::Target("AZ/B".into())],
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
                public: vec![Dependency::Target("AZ/A".into())],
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
    fs::write(workspace.join(".forgeconfig"), "")?;
    fs::write(
        workspace.join("project.json"),
        r#"{"project_name":"TestDeployment"}"#,
    )?;
    let literal_argument = "--set:build.configuration=Release";
    fs::write(
        workspace.join("fixture.txt"),
        format!("{literal_argument}\n"),
    )?;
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
        workspace.join("FORGE"),
        r#"
reader = new Application {
    name = "Reader"
    sources {
        new {
            files {
                "main.cpp"
            }
        }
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
        Command::new(env!("CARGO_BIN_EXE_Forge"))
            .current_dir(workspace)
            .args([
                "test",
                "--target",
                "Reader",
                "--set:build.configuration=Profile",
                "--",
                expected,
            ])
            .output()
    };
    let passed = run(literal_argument)?;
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
    let timeout = Command::new(env!("CARGO_BIN_EXE_Forge"))
        .current_dir(workspace)
        .args(["test", "--target", "Reader", "--suite", "timeout"])
        .output()?;
    assert!(!timeout.status.success());
    assert!(String::from_utf8_lossy(&timeout.stderr).contains("exceeded the 1-second timeout"));
    Ok(())
}

#[cfg(not(windows))]
#[test]
fn unix_compiler_applies_target_language_before_the_source_operand() -> Result<()> {
    let fixture = tempfile::tempdir()?;
    let root = fixture.path();
    fs::write(root.join(".forgeconfig"), "")?;
    fs::write(
        root.join("project.json"),
        r#"{"project_name":"LanguageProbe"}"#,
    )?;
    fs::write(
        root.join("probe.hpp"),
        "template<class T> T zero() { return T{}; }\n",
    )?;
    fs::write(root.join("probe.c"), "int main() { return zero<int>(); }\n")?;
    fs::write(
        root.join("FORGE"),
        r#"
probe = new Application {
    name = "LanguageProbe"
    sources {
        new {
            files {
                "probe.c"
            }
        }
    }
    precompiled_header { file = "probe.hpp" }
    compile_options {
        private { "-xc++" }
    }
    tests { ["main"] {} }
}
"#,
    )?;
    let result = Command::new(env!("CARGO_BIN_EXE_Forge"))
        .current_dir(root)
        .args(["test", "--target", "LanguageProbe", "--offline"])
        .output()?;
    assert!(result.status.success(), "{result:?}");
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires both GCC and Clang"]
fn mixed_compilers_use_their_own_pch_and_clang_frontend_options() -> Result<()> {
    use std::os::unix::fs::PermissionsExt;

    let fixture = tempfile::tempdir()?;
    let root = fixture.path();
    let wrapper = root.join("cxx");
    fs::write(
        &wrapper,
        r#"#!/bin/sh
if [ "$1" = --version ]; then
    echo 'local compiler wrapper'
    exit 0
fi
exec clang++ "$@"
"#,
    )?;
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755))?;
    fs::write(root.join(".forgeconfig"), "")?;
    fs::write(root.join("project.json"), r#"{"project_name":"Mixed"}"#)?;
    fs::write(
        root.join("common.h"),
        "#include <stddef.h>\n#define ANSWER 42\n",
    )?;
    fs::write(root.join("value.c"), "int value(void) { return ANSWER; }\n")?;
    fs::write(
        root.join("main.cpp"),
        r#"
#include <array>
extern "C" int value();
int main() {
    std::array<int, 1> expected{FRONTEND_VALUE};
    return value() != expected[0];
}
"#,
    )?;
    fs::write(
        root.join("FORGE"),
        r#"
probe = new Application {
    name = "Mixed"

    sources {
        new {
            files {
                "value.c"
            }
        }

        new {
            files {
                "main.cpp"
            }

            compile_options {
                when (build.toolchain.compiler == Compiler.CLANG) {
                    "-Xclang"
                    "-DFRONTEND_VALUE=42"
                }
            }
        }
    }

    precompiled_header {
        file = "common.h"
    }

    tests {
        ["main"] {}
    }
}
"#,
    )?;
    let result = Command::new(env!("CARGO_BIN_EXE_Forge"))
        .current_dir(root)
        .env("CC", find_program("gcc")?)
        .env("CXX", wrapper)
        .args(["test", "--target", "Mixed", "--offline"])
        .output()?;
    assert!(result.status.success(), "{result:?}");
    Ok(())
}

#[cfg(not(windows))]
#[test]
fn loads_a_sibling_shared_library_from_another_working_directory() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let workspace = directory.path();
    fs::write(workspace.join(".forgeconfig"), "")?;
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
        workspace.join("FORGE"),
        r#"
library = new Library {
    name = "Sibling"
    linkage = Linkage.SHARED
    sources {
        new {
            files {
                "library.cpp"
                "internal.c"
            }
        }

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
    linkage = Linkage.STATIC
    sources {
        new {
            files {
                "primary.c"
            }
        }
    }
}

application = new Application {
    name = "SharedProbe"
    sources {
        new {
            files {
                "main.cpp"
            }
        }
    }
    dependencies {
        private {
            "Sibling"
            when (build.target.platform == Platform.LINUX) {
                system("dl")
            }
        }
        public {
            "Primary"
        }
    }
}
"#,
    )?;
    let output = Command::new(env!("CARGO_BIN_EXE_Forge"))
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
        fs::read_dir(workspace.join("Build/Native"))?.collect::<std::io::Result<Vec<_>>>()?;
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
        .prefix("forge native fixture ")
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
            sources: forge::model::ResolvedSources {
                cxx: vec![part],
                ..Default::default()
            },
            ..Target::default()
        },
    );
    workspace.targets.insert(
        "AZ/Archive".into(),
        Target {
            sources: forge::model::ResolvedSources {
                cxx: vec![function],
                ..Default::default()
            },
            dependencies: Visibility {
                private: vec![Dependency::Target("AZ/Object".into())],
                ..Visibility::default()
            },
            ..Target::default()
        },
    );
    let mut target = Target {
        kind: Kind::Executable,
        sources: forge::model::ResolvedSources {
            cxx: vec![main],
            ..Default::default()
        },
        dependencies: Visibility {
            private: vec![Dependency::Target("AZ/Archive".into())],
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
        target.sources.cxx.push(path);
    }
    for index in 0..2 {
        let path = source.join(format!("excluded_{index}.cpp"));
        fs::write(
            &path,
            format!(
                "namespace {{ int duplicate = {index}; }}\nint excluded_{index}() {{ return duplicate; }}\n"
            ),
        )?;
        target.sources.cxx.push(path.clone());
        target.unity.excluded_sources.push(path);
    }
    let defined = source.join("with_definition.cpp");
    fs::write(
        &defined,
        "#if SPECIFIC != 19\n#error bad per-file flags\n#endif\n",
    )?;
    target.sources.options.insert(
        defined.clone(),
        SourceOptions {
            compile_definitions: vec![CompileDefinition::new("SPECIFIC", Some("19".into()))?],
            ..SourceOptions::default()
        },
    );
    target.sources.cxx.push(defined);
    let unicode = source.join("source æ–‡.cpp");
    fs::write(&unicode, "int unicode_path() { return 42; }\n")?;
    target.unity.excluded_sources.push(unicode.clone());
    target.sources.cxx.push(unicode);
    workspace.targets.insert("AZ/Example".into(), target);

    let tools = Toolchain::discover()?;
    let ninja = find_program("ninja")?;
    let plan = BuildPlan::lower(
        &workspace,
        &tools,
        Configuration::Profile,
        true,
        Path::new(env!("CARGO_BIN_EXE_Forge")),
        None,
    )?;
    let dir = BuildDirectory::open(&build)?;
    dir.publish(&plan, tools.family, Default::default())?;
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
    dir.publish(&plan, tools.family, Default::default())?;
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
        .private = vec![Dependency::Target("3rdParty/Prebuilt".into())];
    let consumer = BuildDirectory::open(&root.path().join("consumer"))?;
    let plan = BuildPlan::lower(
        &workspace,
        &tools,
        Configuration::Profile,
        false,
        Path::new(env!("CARGO_BIN_EXE_Forge")),
        None,
    )?;
    consumer.publish(&plan, tools.family, Default::default())?;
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
    fs::write(workspace.join(".forgeconfig"), "")?;
    fs::write(
        workspace.join("project.json"),
        r#"{"project_name":"ResourceTest"}"#,
    )?;
    fs::create_dir(workspace.join("resource headers"))?;
    fs::create_dir(workspace.join("media"))?;
    let header = workspace.join("resource headers/ids.h");
    let asset = workspace.join("media/payload.bin");
    let other_asset = workspace.join("media/other.bin");
    fs::write(&header, "#define RESOURCE_NUMBER 41\n")?;
    fs::write(&asset, b"a")?;
    fs::write(&other_asset, b"z")?;
    fs::write(
        workspace.join("media/other.rc"),
        "43 RCDATA \"other.bin\"\n",
    )?;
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
        workspace.join("FORGE"),
        r#"
app = new Application {
    name = "ResourceReader"

    sources {
        new {
            files {
                "main.cpp"
            }
        }

        new {
            files {
                "media/data.rc"
            }

            includes {
                "resource headers"
            }

            compile_definitions {
                ENABLE_PAYLOAD = 1
            }
        }

        new WindowsResourceSources {
            files {
                "media/data.rc"
            }

            inputs {
                glob("resource headers/*.h")
                "media/payload.bin"
            }
        }

        new WindowsResourceSources {
            files {
                "media/other.rc"
            }

            inputs {
                "media/other.bin"
            }
        }
    }

    tests {
        ["main"] {}
    }
}
"#,
    )?;
    let run = |id: &str, expected: &str| -> Result<String> {
        let output = Command::new(env!("CARGO_BIN_EXE_Forge"))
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
    assert!(run("43", "z")?.contains("no work to do"));
    fs::write(asset, b"b")?;
    let log = run("41", "b")?;
    assert!(
        log.contains("data.rc") && !log.contains("other.rc"),
        "{log}"
    );
    fs::write(other_asset, b"y")?;
    let log = run("43", "y")?;
    assert!(
        log.contains("other.rc") && !log.contains("data.rc"),
        "{log}"
    );
    fs::write(header, "#define RESOURCE_NUMBER 42\n")?;
    let log = run("42", "b")?;
    assert!(
        log.contains("data.rc") && !log.contains("other.rc"),
        "{log}"
    );
    Ok(())
}
