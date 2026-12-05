// SPDX-License-Identifier: Apache-2.0 OR MIT

use super::{CompileInputs, Planner, Product, TargetBuild};
use crate::Result;
use crate::model::{Dependency, Kind, Target};
use crate::ninja::{
    Action, Operation, alias, copy_action, header_directory, path_text, staged_filename,
    validate_owned,
};
use crate::toolchain::Family;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq)]
pub(super) struct RuntimeInput<'a> {
    file: &'a PathBuf,
    elf_runpath: Option<&'a str>,
    apple_rpath: Option<&'a str>,
}

impl<'a> Planner<'a> {
    pub(super) fn register_target(
        &mut self,
        build: &TargetBuild<'a>,
        inputs: CompileInputs<'a>,
        product: &Product,
    ) -> Result<()> {
        let target = build.target;
        let name = build.name;
        let mut selected = product.outputs.clone();
        selected.extend(inputs.private_outputs);
        if let Some(registry) = self.module_registry(build)? {
            selected.push(registry);
        }
        selected.extend(inputs.staged.into_keys());
        let system_headers = header_directory(
            build.generated_dir.join("SystemHeaders"),
            target.system_header_directory.as_deref(),
        )?;
        for header in &target.system_headers {
            selected.push(system_headers.join(staged_filename(header)?));
        }
        if let Some(outputs) = self.generated_outputs.get(name) {
            selected.extend(outputs.iter().cloned());
        }
        if target.kind == Kind::Imported {
            selected.extend(product.link_input.iter().cloned());
            selected.extend(target.static_archives.iter().cloned());
        }
        self.append_dependency_aliases(target, &mut selected);
        if target.kind == Kind::Object {
            selected.extend_from_slice(&product.objects);
        }
        selected.extend(
            target
                .generated_headers
                .iter()
                .map(|header| build.generated_dir.join(&header.name)),
        );
        self.stage_runtime_files(build, &mut selected)?;
        self.plan.targets.insert(name.into(), selected);
        self.plan.artifacts.entry(name.into()).or_default();

        let mut includes = inputs.usage.includes;
        if self.tools.family == Family::Msvc {
            includes.extend(inputs.usage.system_includes);
            includes.extend(self.tools.includes.iter().cloned());
        } else {
            includes.extend(self.tools.includes.iter().cloned());
            includes.extend(inputs.usage.system_includes);
        }
        self.plan.includes.insert(name.into(), includes);
        self.plan
            .compile_definitions
            .insert(name.into(), inputs.usage.definitions);
        Ok(())
    }

    fn module_registry(&mut self, build: &TargetBuild<'_>) -> Result<Option<PathBuf>> {
        let name = build.name;
        let Some(modules) = self
            .workspace
            .module_loads
            .get(name)
            .filter(|modules| !modules.monolithic)
        else {
            return Ok(None);
        };
        let directory =
            if self.tools.apple_target().is_some() && build.target.apple_bundle.is_some() {
                build.intermediate.clone()
            } else {
                self.bin.join(
                    build
                        .target
                        .output_subdirectory
                        .as_deref()
                        .unwrap_or(Path::new("")),
                )
            };
        let output = directory.join(modules.registry_path());
        let contents = modules.registry(|module| {
            self.products
                .get(module)?
                .outputs
                .first()
                .map(PathBuf::as_path)
        })?;
        if self.plan.files.insert(output.clone(), contents).is_some() {
            return Err(format!("{name}: duplicate Gem registry {}", output.display()).into());
        }
        self.plan
            .artifacts
            .entry(name.into())
            .or_default()
            .insert(output.clone());
        Ok(Some(output))
    }

    fn append_dependency_aliases(&self, target: &Target, selected: &mut Vec<PathBuf>) {
        // Each dependency alias builds its own prerequisites. Its interface
        // prerequisites belong to the consumer, including their runtime files.
        let mut pending: Vec<_> = target
            .dependencies
            .own()
            .filter_map(Dependency::target)
            .chain(target.runtime_targets().map(String::as_str))
            .collect();
        let mut dependencies = BTreeSet::new();
        while let Some(dependency) = pending.pop() {
            if dependencies.insert(dependency) {
                pending.extend(
                    self.workspace.targets[dependency]
                        .dependencies
                        .interface
                        .iter()
                        .filter_map(Dependency::target),
                );
            }
        }
        selected.extend(dependencies.into_iter().map(alias));
    }

    fn stage_runtime_files(
        &mut self,
        build: &TargetBuild<'a>,
        selected: &mut Vec<PathBuf>,
    ) -> Result<()> {
        let target = build.target;
        let android_runtime = self
            .tools
            .android
            .as_ref()
            .filter(|_| matches!(target.kind, Kind::Shared | Kind::Module | Kind::Executable));
        for source in target
            .runtime_files
            .iter()
            .chain(android_runtime.map(|android| &android.runtime))
        {
            let filename = source.file_name().ok_or("runtime file has no filename")?;
            self.stage_file(
                build.name,
                self.bin.join(filename),
                RuntimeInput {
                    file: source,
                    elf_runpath: None,
                    apple_rpath: None,
                },
                selected,
            )?;
        }
        for entry in &target.runtime_data {
            validate_owned(&entry.destination)?;
            self.stage_file(
                build.name,
                self.bin.join(&entry.destination),
                RuntimeInput {
                    file: &entry.input,
                    elf_runpath: entry.elf_runpath.as_deref(),
                    apple_rpath: entry.relocate_apple_rpath.as_deref(),
                },
                selected,
            )?;
        }
        Ok(())
    }

    fn stage_file(
        &mut self,
        name: &str,
        output: PathBuf,
        input: RuntimeInput<'a>,
        selected: &mut Vec<PathBuf>,
    ) -> Result<()> {
        use std::collections::btree_map::Entry;
        match self.deployed.entry(output.clone()) {
            Entry::Occupied(previous) if *previous.get() != input => {
                return Err(format!("conflicting files deployed to {}", output.display()).into());
            }
            Entry::Occupied(_) => {}
            Entry::Vacant(entry) => {
                let source = input.file;
                let action = if let Some(rpath) = input.apple_rpath {
                    if self.tools.apple_target().is_none()
                        || input.elf_runpath.is_some()
                        || !(rpath == "@loader_path"
                            || rpath.starts_with("@loader_path/")
                            || rpath.starts_with("@executable_path/"))
                        || output.parent() != Some(self.bin.as_path())
                    {
                        return Err(format!(
                                "{name}: relocate_apple_rpath requires an Apple runtime file at the root of the binary directory and an existing loader-relative rpath"
                            ).into());
                    }
                    crate::apple_bundle::relocate_rpath_action(
                        name,
                        self.executable,
                        source,
                        output.clone(),
                        rpath,
                    )?
                } else if let Some(runpath) = input.elf_runpath {
                    if !cfg!(target_os = "linux") || runpath.is_empty() || runpath.starts_with('@')
                    {
                        return Err(format!(
                            "{name}: elf_runpath requires a literal Linux RUNPATH"
                        )
                        .into());
                    }
                    let patchelf = self
                        .patchelf
                        .get_or_init(|| crate::toolchain::find_program("patchelf").ok());
                    Action {
                        owner: name.into(),
                        operation: Operation::Runpath,
                        description: output.display().to_string(),
                        program: patchelf.clone().unwrap_or_else(|| "patchelf".into()),
                        arguments: vec![
                            "--set-rpath".into(),
                            runpath.into(),
                            "--output".into(),
                            path_text(&output)?.into(),
                            path_text(source)?.into(),
                        ]
                        .into(),
                        inputs: vec![source.clone()],
                        outputs: vec![output.clone()],
                        implicit: patchelf.iter().cloned().collect(),
                        order_only: vec![],
                    }
                } else {
                    copy_action(name, self.executable, source, output.clone())?
                };
                self.plan.actions.push(action);
                entry.insert(input);
            }
        }
        selected.push(output);
        Ok(())
    }
}
