// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::Result;
use crate::model::{Kind, MacOSBundle, Workspace};
use crate::ninja::{Action, BuildPlan, Operation, path_text, validate_owned};

const CODESIGN: &str = "/usr/bin/codesign";

impl MacOSBundle {
    pub(crate) fn lower(
        &self,
        plan: &mut BuildPlan,
        workspace: &Workspace,
        owner: &str,
        bin: &Path,
        o3b: &Path,
        identity: &str,
    ) -> Result<()> {
        let raw = plan
            .linked_output(owner)
            .ok_or("bundle has no executable")?
            .to_owned();
        let name = raw.file_name().ok_or("missing application name")?;
        let app = bin.join(format!("{}.app", path_text(Path::new(name))?));
        let contents = app.join("Contents");
        let mut files = BTreeMap::new();
        let mut add = |directory: &str, destination: &Path, input: &Path| -> Result<()> {
            validate_owned(destination)?;
            let output = contents.join(directory).join(destination);
            if let Some(previous) = files.insert(output.clone(), input.to_owned())
                && previous != input
            {
                return Err(format!(
                    "{owner}: conflicting bundle inputs for {}",
                    output.display()
                )
                .into());
            }
            Ok(())
        };
        add("", Path::new("Info.plist"), &self.info_plist)?;
        for resource in &self.resources {
            add("Resources", &resource.destination, &resource.input)?;
        }

        for dependency in workspace.runtime_closure(owner) {
            let target = &workspace.targets[dependency];
            let dylib = match target.kind {
                Kind::Shared | Kind::Module => plan.linked_output(dependency),
                Kind::Imported => target.library_file.as_deref().filter(|p| is_dylib(p)),
                _ => None,
            };
            if let Some(dylib) = dylib {
                add("Frameworks", Path::new(dylib.file_name().unwrap()), dylib)?;
            }
            for (input, destination) in target
                .runtime_data
                .iter()
                .map(|r| (r.input.as_path(), r.destination.as_path()))
                .chain(
                    target
                        .runtime_files
                        .iter()
                        .map(|p| (p.as_path(), Path::new(p.file_name().unwrap()))),
                )
            {
                validate_owned(destination)?;
                if is_dylib(input) {
                    add(
                        "Frameworks",
                        Path::new(destination.file_name().unwrap()),
                        input,
                    )?;
                } else {
                    add("MacOS", destination, input)?;
                }
            }
        }

        let mut seal_inputs = vec![raw.clone()];
        for (output, input) in files {
            let library = output.starts_with(contents.join("Frameworks"));
            seal_inputs.push(output.clone());
            let mut arguments = vec![path_text(&input)?.into(), path_text(&output)?.into()];
            let (operation, program, implicit) = if library {
                arguments.insert(0, "internal-mac-sign".into());
                arguments.push(format!("--mac-sign-identity={identity}"));
                if self.hardened_runtime {
                    arguments.push("--hardened-runtime".into());
                }
                (
                    Operation::Sign,
                    o3b.to_owned(),
                    vec![o3b.to_owned(), CODESIGN.into()],
                )
            } else {
                (Operation::Copy, PathBuf::from("/bin/cp"), vec![])
            };
            plan.actions.push(Action {
                owner: owner.into(),
                operation,
                program,
                arguments,
                description: path_text(&output)?.into(),
                outputs: vec![output],
                inputs: vec![input],
                implicit,
                order_only: vec![],
            });
        }
        let main = contents.join("MacOS").join(name);
        let mut arguments = vec![
            "internal-mac-sign".into(),
            path_text(&raw)?.into(),
            path_text(&main)?.into(),
            "--bundle".into(),
            format!("--mac-sign-identity={identity}"),
        ];
        if self.hardened_runtime {
            arguments.push("--hardened-runtime".into());
        }
        if let Some(path) = &self.entitlements {
            seal_inputs.push(path.clone());
            arguments.extend(["--entitlements".into(), path_text(path)?.into()]);
        }
        let outputs = vec![main, contents.join("_CodeSignature/CodeResources")];
        plan.targets.get_mut(owner).unwrap().extend(outputs.clone());
        plan.actions.push(Action {
            owner: owner.into(),
            operation: Operation::Bundle,
            description: path_text(&app)?.into(),
            program: o3b.into(),
            arguments,
            outputs,
            inputs: seal_inputs,
            implicit: vec![o3b.into(), CODESIGN.into()],
            order_only: vec![],
        });
        Ok(())
    }
}

fn is_dylib(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension == "dylib")
}

pub fn sign(
    source: &Path,
    destination: &Path,
    bundle: bool,
    identity: &str,
    hardened: bool,
    entitlements: Option<&Path>,
) -> Result<()> {
    if !cfg!(target_os = "macos") {
        return Err("application signing requires macOS".into());
    }
    validate_owned(destination)?;
    let directory = destination
        .parent()
        .ok_or("missing signing output directory")?;
    let filename = destination
        .file_name()
        .ok_or("missing signing output filename")?;
    let contents = directory.parent().ok_or("missing bundle Contents")?;
    let app = contents.parent().ok_or("missing application bundle")?;
    let expected = if bundle { "MacOS" } else { "Frameworks" };
    if !contents.ends_with("Contents")
        || !directory.ends_with(expected)
        || app.extension() != Some("app".as_ref())
    {
        return Err(format!("invalid bundle signing output: {}", destination.display()).into());
    }
    // The temporary copy must not become a resource sealed into the app.
    let stage = tempfile::tempdir_in(app.parent().ok_or("missing bundle directory")?)?;
    let staged = stage.path().join(filename);
    fs::copy(source, &staged)?;
    let mut command = Command::new(CODESIGN);
    command.args(["--force", "--sign", identity]);
    if identity == "-" {
        command.arg("--timestamp=none");
    } else {
        command.arg("--timestamp");
    }
    if hardened {
        command.args(["--options", "runtime"]);
    }
    if let Some(file) = entitlements {
        command.arg("--entitlements").arg(file);
    }
    if bundle {
        // A failed signing attempt must leave a missing output so Ninja retries.
        if let Err(error) = fs::remove_file(contents.join("_CodeSignature/CodeResources"))
            && error.kind() != std::io::ErrorKind::NotFound
        {
            return Err(error.into());
        }
        let plist = contents.join("Info.plist");
        for (key, expected) in [
            ("CFBundlePackageType", "APPL"),
            ("CFBundleExecutable", path_text(Path::new(filename))?),
        ] {
            let value = Command::new("/usr/bin/plutil")
                .args(["-extract", key, "raw", "-o", "-"])
                .arg(&plist)
                .output()?;
            if !value.status.success() || std::str::from_utf8(&value.stdout)?.trim() != expected {
                return Err(
                    format!("{}: expected {key} to be {expected:?}", plist.display()).into(),
                );
            }
        }
        fs::rename(&staged, destination)?;
        if !command.arg(app).status()?.success() {
            fs::remove_file(destination)?;
            return Err(format!("codesign failed for {}", app.display()).into());
        }
    } else {
        if !command.arg(&staged).status()?.success() {
            return Err(format!("codesign failed for {}", destination.display()).into());
        }
        fs::rename(staged, destination)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{RuntimeFile, Target};

    #[test]
    fn bundle_seals_runtime_and_link_dependencies_after_signing_nested_code() -> Result<()> {
        let mut workspace = Workspace::default();
        let mut plan = BuildPlan::default();
        for (name, kind, output) in [
            ("Probe", Kind::Executable, "obj/Probe"),
            ("Library", Kind::Shared, "bin/Profile/libLibrary.dylib"),
            ("Plugin", Kind::Module, "bin/Profile/libPlugin.dylib"),
        ] {
            workspace.targets.insert(
                name.into(),
                Target {
                    kind,
                    ..Default::default()
                },
            );
            plan.actions.push(Action {
                owner: name.into(),
                operation: Operation::Link,
                description: name.into(),
                program: "clang".into(),
                arguments: vec![],
                inputs: vec![],
                outputs: vec![output.into()],
                implicit: vec![],
                order_only: vec![],
            });
        }
        workspace
            .targets
            .get_mut("Probe")
            .unwrap()
            .dependencies
            .private
            .push("Library".into());
        workspace
            .targets
            .get_mut("Library")
            .unwrap()
            .runtime_dependencies
            .push("Plugin".into());
        plan.targets.insert("Probe".into(), vec![]);
        let mut bundle = MacOSBundle {
            info_plist: "Info.plist".into(),
            entitlements: Some("app.entitlements".into()),
            hardened_runtime: true,
            resources: vec![RuntimeFile {
                input: "logo".into(),
                destination: "icons/logo".into(),
                elf_runpath: None,
            }],
        };
        bundle.lower(
            &mut plan,
            &workspace,
            "Probe",
            Path::new("bin/Profile"),
            Path::new("o3b"),
            "Example signing identity",
        )?;
        let contents = Path::new("bin/Profile/Probe.app/Contents");
        let outer = plan.actions.last().unwrap();
        assert_eq!(outer.operation, Operation::Bundle);
        assert_eq!(
            outer.outputs,
            [
                contents.join("MacOS/Probe"),
                contents.join("_CodeSignature/CodeResources")
            ]
        );
        assert_eq!(
            plan.linked_output("Probe"),
            Some(contents.join("MacOS/Probe").as_path())
        );
        for nested in ["Frameworks/libLibrary.dylib", "Frameworks/libPlugin.dylib"] {
            let nested = contents.join(nested);
            assert!(
                plan.actions
                    .iter()
                    .any(|action| action.operation == Operation::Sign
                        && action.outputs.contains(&nested))
            );
            assert!(outer.inputs.contains(&nested));
        }
        assert!(
            outer
                .inputs
                .contains(&contents.join("Resources/icons/logo"))
        );
        assert!(outer.inputs.contains(&PathBuf::from("app.entitlements")));
        assert!(
            outer
                .arguments
                .iter()
                .any(|arg| arg == "--hardened-runtime")
        );
        bundle.resources[0].destination = "../escaped".into();
        assert!(
            bundle
                .lower(
                    &mut plan,
                    &workspace,
                    "Probe",
                    Path::new("bin/Profile"),
                    Path::new("o3b"),
                    "-"
                )
                .is_err()
        );
        Ok(())
    }
}
