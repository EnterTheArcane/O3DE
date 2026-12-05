// SPDX-License-Identifier: Apache-2.0 OR MIT

use super::{Planner, Product, TargetBuild};
use crate::Result;
use crate::model::{Dependency, Kind, Workspace};
use crate::ninja::{
    Action, Configuration, Operation, copy_action, path_text, staged_filename, text_paths,
    validate_owned,
};
use crate::toolchain::{Family, Toolchain};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy)]
enum LinkInput<'a> {
    File(&'a PathBuf),
    System(&'a str),
    Framework(&'a str),
}

struct LinkDependencies<'a> {
    inputs: Vec<LinkInput<'a>>,
    included_objects: BTreeSet<&'a PathBuf>,
    order_only: Vec<PathBuf>,
}

impl<'a> LinkDependencies<'a> {
    fn resolve(
        workspace: &'a Workspace,
        products: &'a BTreeMap<&str, Product>,
        dependencies: &[(&'a Dependency, bool)],
    ) -> Self {
        let mut link_inputs = Vec::new();
        let mut included_objects = BTreeSet::new();
        let mut order_only = Vec::new();
        for (dependency, include_objects) in dependencies {
            let name = match dependency {
                Dependency::System(name) => {
                    link_inputs.push(LinkInput::System(name));
                    continue;
                }
                Dependency::Framework(name) => {
                    link_inputs.push(LinkInput::Framework(name));
                    continue;
                }
                Dependency::Target(name) => name.as_str(),
            };
            let archives = &workspace.targets[name].static_archives;
            let dependency = &products[name];
            if !archives.is_empty() {
                link_inputs.extend(archives.iter().map(LinkInput::File));
            } else if let Some(input) = &dependency.link_input {
                link_inputs.push(LinkInput::File(input));
            } else if dependency.outputs.is_empty() && *include_objects {
                for object in &dependency.objects {
                    if included_objects.insert(object) {
                        link_inputs.push(LinkInput::File(object));
                    }
                }
            } else {
                order_only.extend(dependency.outputs.clone());
            }
        }
        Self {
            inputs: link_inputs,
            included_objects,
            order_only,
        }
    }
}

impl Planner<'_> {
    pub(super) fn link_product(
        &mut self,
        build: &TargetBuild<'_>,
        objects: Vec<PathBuf>,
    ) -> Result<Product> {
        let target = build.target;
        let name = build.name;
        let mut product = Product {
            objects,
            ..Default::default()
        };
        if let Some(source) = &target.prebuilt_file {
            if !product.objects.is_empty() {
                return Err(format!("{name}: a prebuilt artifact cannot compile sources").into());
            }
            let filename = staged_filename(source)?;
            let (operation, output) = match target.kind {
                Kind::Static => (
                    Operation::PrebuiltArchive,
                    build.intermediate.join(filename),
                ),
                Kind::Module => (Operation::PrebuiltModule, self.bin.join(filename)),
                _ => return Err(format!("{name}: unsupported prebuilt target kind").into()),
            };
            let mut action = copy_action(name, self.executable, source, output.clone())?;
            action.operation = operation;
            if target.kind == Kind::Static {
                product.link_input = Some(output.clone());
            }
            product.outputs.push(output);
            self.plan.actions.push(action);
        } else if target.kind == Kind::Imported {
            if target.library_file.is_none() && target.static_archives.is_empty() {
                return Err(format!(
                    "{name}: imported library requires library_file or static_archives"
                )
                .into());
            }
            product.link_input = target.library_file.clone();
        } else if !matches!(target.kind, Kind::Interface | Kind::Object) {
            let ordered = self.workspace.link_dependencies(name);
            let dependencies = LinkDependencies::resolve(self.workspace, &self.products, &ordered);
            let (action, library) = if target.kind == Kind::Static {
                archive_action(build, self.tools, &product.objects, dependencies)?
            } else {
                self.link_action(build, &product.objects, &ordered, dependencies)?
            };
            product.outputs = action.outputs.clone();
            product.link_input = library;
            self.plan.actions.push(action);
        }
        Ok(product)
    }

    fn link_action(
        &self,
        build: &TargetBuild<'_>,
        objects: &[PathBuf],
        ordered: &[(&Dependency, bool)],
        dependencies: LinkDependencies<'_>,
    ) -> Result<(Action, Option<PathBuf>)> {
        let target = build.target;
        let tools = self.tools;
        let apple_target = tools.apple_target().is_some();
        let bundled = apple_target && target.apple_bundle.is_some();
        let mut directory = if bundled {
            build.intermediate.clone()
        } else {
            self.bin.clone()
        };
        if let Some(subdirectory) = &target.output_subdirectory {
            validate_owned(subdirectory)?;
            if !bundled {
                directory.push(subdirectory);
            }
        }
        let android_activity = tools.android.is_some() && target.android_native_activity;
        let kind = if android_activity {
            Kind::Module
        } else {
            target.kind
        };
        let LinkOutput {
            files: outputs,
            arguments: mut args,
            library,
        } = LinkOutput::for_target(tools, self.configuration, kind, &directory, build.stem)?;
        let mut implicit = vec!["Toolchain.stamp".into()];
        #[cfg(target_os = "linux")]
        if let Some(lld) = &self.lld {
            args.push("-fuse-ld=lld".into());
            implicit.push(lld.clone());
        }
        if android_activity {
            args.push("-Wl,-u,ANativeActivity_onCreate".into());
        }
        if apple_target && target.kind == Kind::Executable {
            // Nested helpers share the binary directory or the bundle's Frameworks.
            let depth = target
                .output_subdirectory
                .as_ref()
                .filter(|_| !bundled)
                .map_or(0, |directory| directory.components().count());
            let parents = "../".repeat(depth);
            if depth != 0 {
                args.push(format!(
                    "-Wl,-rpath,@executable_path/{}",
                    parents.trim_end_matches('/')
                ));
            }
            args.push(format!(
                "-Wl,-rpath,@executable_path/{parents}../Frameworks"
            ));
        }
        args.extend(target.link_options.own().cloned());
        if let Some(file) = &target.export_file {
            export_file(tools, file, &mut args)?;
            implicit.push(file.clone());
        }
        // Resolve direct archives before shared libraries that might export the same symbols.
        let direct_archives = (tools.family == Family::Unix)
            .then_some(&target.dependencies)
            .into_iter()
            .flat_map(|dependencies| dependencies.own())
            .filter_map(Dependency::target)
            .filter_map(|name| self.products[name].link_input.as_ref())
            .filter(|path| path.extension().is_some_and(|ext| ext == "a"))
            .map(LinkInput::File);
        let inputs = append_link_inputs(
            build.name,
            tools,
            objects,
            direct_archives.chain(dependencies.inputs),
            &mut args,
        )?;
        for dependency in ordered.iter().filter_map(|(dep, _)| dep.target()) {
            args.extend(
                self.workspace.targets[dependency]
                    .link_options
                    .exported()
                    .cloned(),
            );
        }
        Ok((
            Action {
                owner: build.name.into(),
                operation: Operation::Link,
                description: staged_filename(&outputs[0])?.into(),
                program: tools.linker.clone(),
                arguments: args.into(),
                outputs,
                inputs,
                implicit,
                order_only: dependencies.order_only,
            },
            library,
        ))
    }
}

fn archive_action(
    build: &TargetBuild<'_>,
    tools: &Toolchain,
    objects: &[PathBuf],
    dependencies: LinkDependencies<'_>,
) -> Result<(Action, Option<PathBuf>)> {
    let stem = build.stem;
    let archive = match tools.family {
        Family::Msvc => format!("{stem}.lib"),
        Family::Unix => format!("lib{stem}.a"),
    };
    let output = build.intermediate.join(&archive);
    let mut arguments = match tools.family {
        Family::Msvc => vec!["/nologo".into(), format!("/OUT:{}", path_text(&output)?)],
        Family::Unix => vec!["rcs".into(), path_text(&output)?.into()],
    };
    let mut inputs = objects.to_vec();
    inputs.extend(dependencies.included_objects.into_iter().cloned());
    arguments.extend(text_paths(&inputs)?);
    Ok((
        Action {
            owner: build.name.into(),
            operation: Operation::Archive,
            description: archive,
            program: tools.librarian.clone(),
            arguments: arguments.into(),
            inputs,
            outputs: vec![output.clone()],
            implicit: vec!["Toolchain.stamp".into()],
            order_only: dependencies.order_only,
        },
        Some(output),
    ))
}

fn export_file(tools: &Toolchain, file: &Path, args: &mut Vec<String>) -> Result<()> {
    let path = path_text(file)?;
    if tools.family == Family::Msvc {
        args.push(format!("/DEF:{path}"));
    } else {
        let option = if tools.apple_target().is_some() {
            "-exported_symbols_list"
        } else {
            "--version-script"
        };
        args.extend([
            "-Xlinker".into(),
            option.into(),
            "-Xlinker".into(),
            path.into(),
        ]);
    }
    Ok(())
}

fn append_link_inputs<'a>(
    name: &str,
    tools: &Toolchain,
    objects: &'a [PathBuf],
    libraries: impl Iterator<Item = LinkInput<'a>>,
    args: &mut Vec<String>,
) -> Result<Vec<PathBuf>> {
    let msvc = tools.family == Family::Msvc;
    let apple_target = tools.apple_target().is_some();
    // GNU ld needs an explicit group to resolve references to earlier archives.
    let mut libraries = libraries.peekable();
    let grouped = !msvc && !apple_target && tools.android.is_none() && libraries.peek().is_some();
    let mut inputs = Vec::new();
    let mut seen = BTreeSet::new();
    let mut seen_libraries = BTreeSet::new();
    let mut seen_frameworks = BTreeSet::new();
    for (index, input) in objects
        .iter()
        .map(LinkInput::File)
        .chain(libraries)
        .enumerate()
    {
        if grouped && index == objects.len() {
            args.push("-Wl,--start-group".into());
        }
        match input {
            LinkInput::System(library) => {
                if seen_libraries.insert(library) {
                    args.push(if msvc {
                        format!("{library}.lib")
                    } else {
                        format!("-l{library}")
                    });
                }
            }
            LinkInput::Framework(framework) => {
                if !apple_target {
                    return Err(format!(
                        "{name}: framework {framework:?} requires an Apple linker"
                    )
                    .into());
                }
                if seen_frameworks.insert(framework) {
                    args.extend(["-framework".into(), framework.into()]);
                }
            }
            LinkInput::File(path) => {
                if seen.insert(path) {
                    args.push(path_text(path)?.into());
                    inputs.push(path.clone());
                }
            }
        }
    }
    if grouped {
        args.push("-Wl,--end-group".into());
    }
    Ok(inputs)
}

pub(super) struct LinkOutput {
    files: Vec<PathBuf>,
    pub(super) arguments: Vec<String>,
    library: Option<PathBuf>,
}

impl LinkOutput {
    pub(super) fn for_target(
        tools: &Toolchain,
        configuration: Configuration,
        kind: Kind,
        bin: &Path,
        stem: &str,
    ) -> Result<Self> {
        match tools.family {
            Family::Msvc => Self::msvc(tools, configuration, kind, bin, stem),
            Family::Unix => Self::unix(tools, kind, bin, stem),
        }
    }

    fn msvc(
        tools: &Toolchain,
        configuration: Configuration,
        kind: Kind,
        bin: &Path,
        stem: &str,
    ) -> Result<Self> {
        let shared = matches!(kind, Kind::Shared | Kind::Module);
        let extension = if shared { "dll" } else { "exe" };
        let output = bin.join(format!("{stem}.{extension}"));
        let mut outputs = vec![output.clone()];
        let mut library = None;
        let mut args = vec![
            "/NOLOGO".into(),
            "/INCREMENTAL:NO".into(),
            format!("/OUT:{}", path_text(&output)?),
        ];
        if !matches!(configuration, Configuration::Release) {
            let pdb = output.with_extension("pdb");
            args.extend(["/DEBUG".into(), format!("/PDB:{}", path_text(&pdb)?)]);
            outputs.push(pdb);
        }
        if shared {
            let import = output.with_extension("lib");
            args.extend(["/DLL".into(), format!("/IMPLIB:{}", path_text(&import)?)]);
            outputs.push(import.with_extension("exp"));
            if kind == Kind::Shared {
                library = Some(import.clone());
            }
            outputs.push(import);
        }
        for path in &tools.libraries {
            args.push(format!("/LIBPATH:{}", path_text(path)?));
        }
        if configuration != Configuration::Debug {
            args.extend(["/OPT:REF".into(), "/OPT:ICF".into()]);
        }
        Ok(Self {
            files: outputs,
            arguments: args,
            library,
        })
    }

    fn unix(tools: &Toolchain, kind: Kind, bin: &Path, stem: &str) -> Result<Self> {
        let shared = matches!(kind, Kind::Shared | Kind::Module);
        let macos = tools.apple_target().is_some();
        let filename = if shared {
            let extension = if macos { "dylib" } else { "so" };
            format!("lib{stem}.{extension}")
        } else {
            stem.into()
        };
        let output = bin.join(&filename);
        let mut args = vec!["-o".into(), path_text(&output)?.into()];
        if let Some(apple) = tools.apple_target() {
            args.extend(apple.arguments()?);
        }
        if let Some(android) = &tools.android {
            args.extend([
                android.target_argument(),
                "-Wl,--no-undefined".into(),
                "-Wl,--build-id".into(),
                "-Wl,-z,max-page-size=16384".into(),
            ]);
        } else {
            args.push(
                if macos {
                    "-Wl,-rpath,@loader_path"
                } else {
                    "-Wl,-rpath,$ORIGIN"
                }
                .into(),
            );
        }
        if shared {
            if macos && kind == Kind::Module {
                args.push("-bundle".into());
            } else if macos {
                args.extend([
                    "-dynamiclib".into(),
                    format!("-Wl,-install_name,@rpath/{filename}"),
                ]);
            } else {
                args.extend(["-shared".into(), format!("-Wl,-soname,{filename}")]);
            }
        }
        let library = (kind == Kind::Shared).then(|| output.clone());
        Ok(Self {
            files: vec![output],
            arguments: args,
            library,
        })
    }
}
