// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use forge::Result;
use forge::autogen::{AutoGen, AutogenFamily};
use forge::model::{
    Dependency, GeneratedHeader, Kind, SourceOptions, Target, Visibility, Workspace,
};
use forge::ninja::{Action, BuildDirectory, BuildPlan, Configuration, NativeOptions, Operation};
use forge::toolchain::{Family, Toolchain, find_program};

#[test]
fn dyndep_attaches_implicit_outputs_to_existing_actions_in_any_order() -> Result<()> {
    let fixture = tempfile::tempdir()?;
    let root = fixture.path();
    let source = root.join("input.c");
    fs::write(&source, "int value(void) { return 3; }\n")?;
    let primary = PathBuf::from("Intermediate/primary.o");
    let discovered = PathBuf::from("Intermediate/headers.d");
    let consumed = PathBuf::from("Intermediate/copied.d");
    let dyndep = PathBuf::from("Intermediate/edges.dd");
    let mut plan = BuildPlan::default();
    plan.files.insert(
        dyndep.clone(),
        concat!(
            "ninja_dyndep_version = 1\n",
            "build Intermediate/primary.o | Intermediate/headers.d: dyndep\n",
            "build Intermediate/copied.d: dyndep | Intermediate/headers.d\n",
        )
        .as_bytes()
        .to_owned(),
    );
    plan.dyndeps.insert(primary.clone(), dyndep.clone());
    plan.dyndeps.insert(consumed.clone(), dyndep.clone());
    plan.actions.push(Action {
        owner: "Consumer".into(),
        operation: Operation::Copy,
        description: "consume discovered output".into(),
        program: env!("CARGO_BIN_EXE_Forge").into(),
        arguments: vec![
            "internal-copy".into(),
            discovered.display().to_string(),
            consumed.display().to_string(),
        ]
        .into(),
        inputs: Vec::new(),
        outputs: vec![consumed.clone()],
        implicit: Vec::new(),
        order_only: Vec::new(),
    });
    plan.actions.push(Action {
        owner: "Producer".into(),
        operation: Operation::Copy,
        description: "produce object and dependencies".into(),
        program: find_program("clang")?,
        arguments: vec![
            "-c".into(),
            source.display().to_string(),
            "-o".into(),
            primary.display().to_string(),
            "-MD".into(),
            "-MF".into(),
            discovered.display().to_string(),
        ]
        .into(),
        inputs: vec![source],
        outputs: vec![primary.clone()],
        implicit: Vec::new(),
        order_only: Vec::new(),
    });
    plan.targets
        .insert("Consumer".into(), vec![consumed.clone()]);
    plan.artifacts
        .insert("Consumer".into(), [consumed.clone()].into());
    plan.artifacts
        .insert("Producer".into(), [primary.clone()].into());
    plan.validate_artifacts()?;
    let mut tools = Toolchain::discover()?;
    tools.family = Family::Unix;
    let native = BuildDirectory::open(&root.join("native"))?;
    let run_native = || -> Result<()> {
        assert!(native.build_native(
            &plan,
            &tools,
            &["Consumer"],
            NativeOptions {
                jobs: Some(2),
                ..Default::default()
            }
        )?);
        assert_eq!(
            fs::read(native.path().join(&consumed))?,
            fs::read(native.path().join(&discovered))?,
        );
        Ok(())
    };
    run_native()?;
    let unchanged = fs::read(native.path().join("ActionState.json"))?;
    run_native()?;
    assert_eq!(unchanged, fs::read(native.path().join("ActionState.json"))?);
    fs::remove_file(native.path().join(&discovered))?;
    run_native()?;
    native.clean(Some("Producer"))?;
    assert!(!native.path().join(&discovered).exists());
    assert!(!native.path().join(&primary).exists());
    assert!(native.path().join(&consumed).exists());
    run_native()?;
    let cyclic = concat!(
        "ninja_dyndep_version = 1\n",
        "build Intermediate/primary.o | Intermediate/headers.d: dyndep | Intermediate/copied.d\n",
        "build Intermediate/copied.d: dyndep | Intermediate/headers.d\n",
    );
    let valid_report = plan
        .files
        .insert(dyndep.clone(), cyclic.as_bytes().to_owned())
        .unwrap();
    let rejected = BuildDirectory::open(&root.join("cycle"))?;
    let error = rejected
        .build_native(
            &plan,
            &tools,
            &["Consumer"],
            NativeOptions {
                jobs: Some(2),
                ..Default::default()
            },
        )
        .unwrap_err();
    assert!(error.to_string().contains("dependency cycle"), "{error}");
    let changed_report =
        String::from_utf8(valid_report.clone())?.replace("headers.d", "new-headers.d");
    plan.files
        .insert(dyndep.clone(), changed_report.into_bytes());
    let mut previous_arguments = Vec::new();
    for action in &mut plan.actions {
        let revised = action
            .arguments
            .iter()
            .map(|arg| arg.replace("headers.d", "new-headers.d"))
            .collect::<Vec<_>>();
        previous_arguments.push(std::mem::replace(&mut action.arguments, revised.into()));
    }
    assert!(native.build_native(
        &plan,
        &tools,
        &["Consumer"],
        NativeOptions {
            jobs: Some(2),
            ..Default::default()
        }
    )?);
    assert!(!native.path().join(&discovered).exists());
    assert_eq!(
        fs::read(native.path().join(&consumed))?,
        fs::read(native.path().join("Intermediate/new-headers.d"))?
    );
    for (action, previous) in plan.actions.iter_mut().zip(previous_arguments) {
        action.arguments = previous;
    }
    plan.files.insert(dyndep, valid_report);
    let output = BuildDirectory::open(&root.join("build"))?;
    output.publish(&plan, Family::Unix, Default::default())?;
    let run = || -> Result<()> {
        let process = Command::new(find_program("ninja")?)
            .current_dir(output.path())
            .arg(&consumed)
            .output()?;
        assert!(process.status.success(), "{process:?}");
        assert_eq!(
            fs::read(output.path().join(&consumed))?,
            fs::read(output.path().join(&discovered))?
        );
        Ok(())
    };
    run()?;
    assert!(fs::read_to_string(output.path().join(&discovered))?.contains("input.c"));
    fs::remove_file(output.path().join(&discovered))?;
    run()
}

#[test]
fn clang_schedules_new_transitive_generated_includes_on_clean_and_incremental_builds() -> Result<()>
{
    let fixture = tempfile::Builder::new()
        .prefix("Header dependencies ")
        .tempdir()?;
    let root = fixture.path();
    let templates = root.join("Templates");
    fs::create_dir(&templates)?;
    let header_template = templates.join("AutoPackets_Header.jinja");
    fs::write(&header_template, "#define PACKET_VALUE 1\n")?;
    fs::write(templates.join("AutoPackets_Inline.jinja"), "")?;
    fs::write(
        templates.join("AutoPackets_Source.jinja"),
        "int generated() { return 42; }\n",
    )?;
    let xml = root.join("Data.AutoPackets.xml");
    fs::write(&xml, "<Packets/>")?;
    let indirect = root.join("condition.h");
    fs::write(&indirect, "#define RESULT 0\n")?;
    let consumer = root.join("consumer.cpp");
    fs::write(
        &consumer,
        "#include \"condition.h\"\nint value() { return RESULT; }\n",
    )?;
    let independent = root.join("independent.cpp");
    fs::write(&independent, "int independent() { return 3; }\n")?;
    let explicit = root.join("explicit.cpp");
    fs::write(
        &explicit,
        "#include <Data.AutoPackets.h>\nint direct() { return PACKET_VALUE; }\n",
    )?;
    let mut workspace = Workspace::default();
    workspace.targets.insert(
        "Packets".into(),
        Target {
            kind: Kind::Static,
            sources: forge::model::ResolvedSources {
                autogen: vec![(
                    AutogenFamily::AutoPackets,
                    AutoGen {
                        package: root.to_owned(),
                        inputs: vec![xml.clone()],
                        template_directory: templates,
                        ..Default::default()
                    },
                )],
                ..Default::default()
            },
            ..Default::default()
        },
    );
    workspace.targets.insert(
        "Bridge".into(),
        Target {
            kind: Kind::Interface,
            dependencies: Visibility {
                interface: vec![Dependency::Target("Packets".into())],
                ..Default::default()
            },
            ..Default::default()
        },
    );
    let mut settings = std::collections::BTreeMap::new();
    settings.insert(
        explicit.clone(),
        SourceOptions {
            generated_dependencies: vec!["Data.AutoPackets.h".into()],
            ..Default::default()
        },
    );
    workspace.targets.insert(
        "App".into(),
        Target {
            kind: Kind::Static,
            sources: forge::model::ResolvedSources {
                cxx: vec![consumer.clone(), independent.clone(), explicit.clone()],
                options: settings,
                ..Default::default()
            },
            dependencies: Visibility {
                private: vec![Dependency::Target("Bridge".into())],
                ..Default::default()
            },
            compile_options: Visibility {
                private: if cfg!(windows) {
                    vec!["--target=x86_64-unknown-linux-gnu".into()]
                } else {
                    Vec::new()
                },
                ..Default::default()
            },
            ..Default::default()
        },
    );
    // Only compile the objects. This also exercises the Unix-style Clang driver on Windows.
    let mut tools = Toolchain::discover()?;
    tools.family = Family::Unix;
    tools.c = find_program("clang")?;
    tools.cpp = find_program("clang++")?;
    tools.includes.clear();
    let mut plan = BuildPlan::lower(
        &workspace,
        &tools,
        Configuration::Profile,
        false,
        Path::new(env!("CARGO_BIN_EXE_Forge")),
        None,
    )?;
    let directory = BuildDirectory::open(&root.join("build"))?;
    directory.publish(&plan, tools.family, Default::default())?;
    let compile = |path: &Path| -> &PathBuf {
        &plan
            .actions
            .iter()
            .find(|a| a.operation == Operation::Cxx && a.inputs[0] == path)
            .unwrap()
            .outputs[0]
    };
    let header = &plan
        .actions
        .iter()
        .find(|a| a.operation == Operation::AutoGen)
        .unwrap()
        .outputs[0];
    let ninja = find_program("ninja")?;
    let run = |flags: &[&str], outputs: &[&Path]| -> Result<String> {
        let output = Command::new(&ninja)
            .current_dir(directory.path())
            .args(flags)
            .args(outputs)
            .output()?;
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(output.status.success(), "{text}");
        Ok(text)
    };
    let independent_object = compile(&independent);
    let consumer_object = compile(&consumer);
    let direct_object = compile(&explicit);
    plan.targets
        .insert("NativeConsumer".into(), vec![consumer_object.clone()]);
    plan.targets
        .insert("NativeIndependent".into(), vec![independent_object.clone()]);
    let native = BuildDirectory::open(&root.join("native"))?;
    let native_build = |targets: &[&str]| -> Result<()> {
        assert!(native.build_native(
            &plan,
            &tools,
            targets,
            NativeOptions {
                jobs: Some(8),
                ..Default::default()
            }
        )?);
        Ok(())
    };
    let original = fs::read(&indirect)?;
    native_build(&["NativeIndependent", "NativeConsumer"])?;
    assert!(
        !native.path().join(header).exists(),
        "native scheduling ran an unrelated generator"
    );
    let unchanged = fs::read(native.path().join("ActionState.json"))?;
    native_build(&["NativeIndependent", "NativeConsumer"])?;
    assert_eq!(unchanged, fs::read(native.path().join("ActionState.json"))?);
    let independent_stamp = fs::metadata(native.path().join(independent_object))?.modified()?;
    fs::write(
        &indirect,
        "#if __has_include(<Data.AutoPackets.h>)\n#define RESULT 1\n#else\n#define RESULT 0\n#endif\n",
    )?;
    native_build(&["NativeConsumer"])?;
    assert!(
        native.path().join(header).is_file(),
        "native scan missed a conditional lookup"
    );
    fs::write(
        &indirect,
        "#include <Data.AutoPackets.h>\n#define RESULT PACKET_VALUE\n",
    )?;
    native_build(&["NativeIndependent", "NativeConsumer"])?;
    assert!(native.path().join(header).is_file());
    let updated = fs::read(native.path().join(consumer_object))?;
    fs::write(&header_template, "#define PACKET_VALUE 9\n")?;
    native_build(&["NativeIndependent", "NativeConsumer"])?;
    assert_ne!(updated, fs::read(native.path().join(consumer_object))?);
    assert_eq!(
        independent_stamp,
        fs::metadata(native.path().join(independent_object))?.modified()?
    );
    let xml_original = fs::read(&xml)?;
    let consumer_stamp = fs::metadata(native.path().join(consumer_object))?.modified()?;
    fs::write(&xml, "<Packets changed=\"yes\"/>")?;
    native_build(&["NativeIndependent", "NativeConsumer"])?;
    assert_eq!(
        consumer_stamp,
        fs::metadata(native.path().join(consumer_object))?.modified()?
    );
    fs::write(&xml, xml_original)?;
    fs::write(&header_template, "#define PACKET_VALUE 1\n")?;
    fs::write(&indirect, original)?;
    let log = run(&["-j", "8"], &[independent_object, consumer_object])?;
    assert!(log.contains("SCAN") && log.contains("CXX"), "{log}");
    assert!(
        !directory.path().join(header).exists(),
        "unrelated compilation ran the generator"
    );
    let no_op = run(&[], &[independent_object, consumer_object])?;
    assert!(no_op.contains("no work to do"), "{no_op}");
    fs::write(
        &indirect,
        concat!(
            "#if __has_include(<Data.AutoPackets.h>)\n",
            "#define RESULT 1\n#else\n#define RESULT 0\n#endif\n",
        ),
    )?;
    let log = run(&["-j", "8"], &[consumer_object])?;
    assert!(
        log.contains("SCAN") && log.contains("AUTOGEN") && log.contains("CXX"),
        "{log}"
    );
    // The query above must materialize the file even when no directive includes it.
    fs::write(
        &indirect,
        "#include <Data.AutoPackets.h>\n#define RESULT PACKET_VALUE\n",
    )?;
    run(&[], &[consumer_object])?;
    let updated = fs::read(directory.path().join(consumer_object))?;
    let unrelated_mtime = fs::metadata(directory.path().join(independent_object))?.modified()?;
    fs::write(&header_template, "#define PACKET_VALUE 7\n")?;
    let log = run(
        &["-j", "8"],
        &[consumer_object, independent_object, direct_object],
    )?;
    assert!(log.contains("AUTOGEN") && log.contains("CXX"), "{log}");
    assert_ne!(updated, fs::read(directory.path().join(consumer_object))?);
    assert_eq!(
        unrelated_mtime,
        fs::metadata(directory.path().join(independent_object))?.modified()?
    );
    fs::write(&xml, "<Packets changed=\"yes\"/>")?;
    let log = run(&[], &[consumer_object, direct_object])?;
    assert!(log.contains("AUTOGEN") && !log.contains("CXX"), "{log}");
    let log = run(&["-t", "missingdeps"], &[direct_object])?;
    assert!(log.contains("No missing dependencies"), "{log}");
    // missingdeps only walks manifest edges. Query also loads the consumer's dyndep file.
    let log = run(&["-t", "query"], &[consumer_object])?;
    assert!(log.contains("HeaderOrder_"), "{log}");
    fs::write(
        &indirect,
        "#include <Data.AutoPackets.h>\n#define RESULT (PACKET_VALUE + 1)\n",
    )?;
    let log = run(&[], &[consumer_object])?;
    assert!(log.contains("CXX") && !log.contains("SCAN"), "{log}");

    // A new output under the same include directory changes a previously negative lookup.
    fs::write(
        &independent,
        concat!(
            "#if __has_include(<Optional.h>)\nint optional() { return 7; }\n",
            "#else\nint optional() { return 1; }\n#endif\n",
        ),
    )?;
    run(&[], &[independent_object])?;
    let absent = fs::read(directory.path().join(independent_object))?;
    let optional = root.join("optional-input.txt");
    fs::write(&optional, "#pragma once\n")?;
    let publish = |workspace: &Workspace| -> Result<()> {
        let updated = BuildPlan::lower(
            workspace,
            &tools,
            Configuration::Profile,
            false,
            Path::new(env!("CARGO_BIN_EXE_Forge")),
            None,
        )?;
        directory.publish(&updated, tools.family, Default::default())
    };
    workspace
        .targets
        .get_mut("Packets")
        .unwrap()
        .generated_headers
        .push(GeneratedHeader {
            input: optional,
            name: "Optional.h".into(),
        });
    publish(&workspace)?;
    assert!(run(&[], &[independent_object])?.contains("CXX"));
    assert_ne!(absent, fs::read(directory.path().join(independent_object))?);
    workspace
        .targets
        .get_mut("Packets")
        .unwrap()
        .generated_headers
        .clear();
    publish(&workspace)?;
    assert!(run(&[], &[independent_object])?.contains("CXX"));
    assert_eq!(absent, fs::read(directory.path().join(independent_object))?);
    let unity = BuildPlan::lower(
        &workspace,
        &tools,
        Configuration::Profile,
        true,
        Path::new(env!("CARGO_BIN_EXE_Forge")),
        None,
    )?;
    let mut units = unity
        .actions
        .iter()
        .filter(|action| action.owner == "App" && action.operation == Operation::Cxx);
    let unit = units.next().ok_or("expected a unity compilation")?;
    assert!(
        units.next().is_none(),
        "explicit ordering split a unity batch"
    );
    assert!(unit.inputs[0].ends_with("Unity_0.cpp"));
    assert!(unit.implicit.contains(header));
    directory.publish(&unity, tools.family, Default::default())?;
    run(&["-j", "8"], &[&unit.outputs[0]])?;
    assert!(run(&["-t", "missingdeps"], &[&unit.outputs[0]])?.contains("No missing dependencies"));
    Ok(())
}
