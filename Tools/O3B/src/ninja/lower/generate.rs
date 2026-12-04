// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::path::{Path, PathBuf};

use super::{
    CompileInputs, Planner, TargetBuild, TranslationUnit,
    compile::{native_operation, translation_unit},
};
use crate::Result;
use crate::autogen::AutogenFamily;
use crate::model::Target;
use crate::ninja::{
    GENERATED_DIRECTORY, Operation, copy_action, digest, header_directory, staged_filename,
    validate_leaf,
};

impl<'a> Planner<'a> {
    pub(super) fn generate_sources(
        &mut self,
        build: &TargetBuild<'a>,
        inputs: &mut CompileInputs<'a>,
    ) -> Result<()> {
        self.python_scripts(build, inputs)?;
        if let Some(modules) = self
            .workspace
            .module_loads
            .get(build.name)
            .filter(|modules| modules.monolithic)
        {
            let header = build.generated_dir.join("StaticModules.inl");
            self.plan
                .files
                .insert(header.clone(), modules.static_header()?);
            self.plan
                .artifacts
                .entry(build.name.into())
                .or_default()
                .insert(header.clone());
            inputs.usage.includes.push(build.generated_dir.clone());
            inputs.generated.push(header);
        }
        self.stage_sources(build, inputs)?;
        self.autogen_sources(build, inputs)?;
        self.wayland_sources(build, inputs)?;
        if !build.target.sources.qt.is_empty() {
            let outputs = self.generated_outputs.entry(build.name).or_default();
            for qt in &build.target.sources.qt {
                for ui in &qt.user_interfaces {
                    outputs.push(qt.ui_header(&build.generated_dir.join("Qt"), ui)?);
                }
            }
        }
        Ok(())
    }

    fn python_scripts(
        &mut self,
        build: &TargetBuild<'a>,
        inputs: &mut CompileInputs<'a>,
    ) -> Result<()> {
        if build.target.python_scripts.is_empty() && build.target.sources.python.is_empty() {
            return Ok(());
        }
        let directory = build.generated_dir.join("Python");
        if !build.target.sources.python.is_empty() {
            inputs.usage.includes.push(directory.clone());
        }
        for (script, generates_sources) in build
            .target
            .sources
            .python
            .iter()
            .map(|script| (script, true))
            .chain(
                build
                    .target
                    .python_scripts
                    .iter()
                    .map(|script| (script, false)),
            )
        {
            let action = script.action(self.workspace, build.name, &directory, self.executable)?;
            for output in action.outputs.iter().filter(|_| generates_sources) {
                if let Some(operation) = native_operation(output) {
                    inputs
                        .units
                        .push(TranslationUnit::single(output, operation, output)?);
                } else {
                    inputs.generated.push(output.clone());
                }
            }
            inputs
                .private_outputs
                .extend(action.outputs.iter().cloned());
            self.plan.actions.push(action);
        }
        Ok(())
    }

    fn stage_sources(
        &mut self,
        build: &TargetBuild<'a>,
        inputs: &mut CompileInputs<'a>,
    ) -> Result<()> {
        let stage = build.generated_dir.join("Sources");
        let target = build.target;
        for original in &target.sources.staged {
            let source = stage.join(staged_filename(original)?);
            self.plan.actions.push(copy_action(
                build.name,
                self.executable,
                original,
                source.clone(),
            )?);
            let language = target
                .sources
                .options
                .get(original)
                .and_then(|options| options.language);
            if let Some(operation) = translation_unit(build.name, &source, language)? {
                inputs
                    .units
                    .push(TranslationUnit::single(&source, operation, original)?);
            } else {
                inputs.generated.push(source.clone());
            }
            inputs.staged.insert(source, original);
        }
        Ok(())
    }

    fn autogen_sources(
        &mut self,
        build: &TargetBuild<'a>,
        inputs: &mut CompileInputs<'a>,
    ) -> Result<()> {
        let mut unity_sources = Vec::new();
        for (family, generation) in build.target.autogen() {
            // CMake already builds the Script Canvas templates in unity batches.
            let unity =
                family == AutogenFamily::ScriptCanvas && self.unity && build.target.unity.enabled;
            for (action, manifest, bytes) in
                generation.actions(family, build.name, &build.generated_dir, self.executable)?
            {
                self.plan.files.insert(manifest.clone(), bytes);
                self.plan
                    .artifacts
                    .entry(build.name.into())
                    .or_default()
                    .insert(manifest);
                for source in action
                    .outputs
                    .iter()
                    .filter(|path| path.extension().is_some_and(|ext| ext == "cpp"))
                {
                    if unity {
                        unity_sources.push(source.clone());
                    } else {
                        inputs
                            .units
                            .push(TranslationUnit::single(source, Operation::Cxx, source)?);
                    }
                }
                self.generated_outputs
                    .entry(build.name)
                    .or_default()
                    .extend(action.outputs.iter().cloned());
                self.plan.actions.push(action);
            }
        }
        self.add_unity_units(
            build,
            inputs,
            &unity_sources,
            "ScriptCanvasUnity",
            ("cpp", Operation::Cxx),
        )
    }

    fn wayland_sources(
        &mut self,
        build: &TargetBuild<'a>,
        inputs: &mut CompileInputs<'a>,
    ) -> Result<()> {
        if !build.target.sources.wayland.is_empty() {
            let root = build.generated_dir.join("Wayland");
            for action in crate::generators::wayland_actions(
                build.name,
                &build.target.sources.wayland,
                &root,
            )? {
                let output = &action.outputs[0];
                if output.extension().is_some_and(|ext| ext == "c") {
                    inputs
                        .units
                        .push(TranslationUnit::single(output, Operation::C, output)?);
                } else {
                    self.generated_outputs
                        .entry(build.name)
                        .or_default()
                        .push(output.clone());
                }
                self.plan.actions.push(action);
            }
        }
        Ok(())
    }

    pub(super) fn qt_sources(
        &mut self,
        build: &TargetBuild<'a>,
        inputs: &mut CompileInputs<'a>,
    ) -> Result<()> {
        if build.target.sources.qt.is_empty() {
            return Ok(());
        }
        let usage = &inputs.usage;
        if usage.qt_tools.len() > 1 {
            return Err(format!(
                "{}: dependencies provide conflicting Qt tool directories",
                build.name
            )
            .into());
        }
        for qt in &build.target.sources.qt {
            for mut action in qt.actions(
                build.name,
                &build.generated_dir.join("Qt"),
                &usage.includes,
                &usage.system_includes,
                &usage.definitions,
                usage.qt_tools.first().map(PathBuf::as_path),
            )? {
                if action.operation == Operation::Moc && !qt.standalone_moc {
                    action.order_only.extend_from_slice(&inputs.generated);
                }
                let output = &action.outputs[0];
                if output.extension().is_some_and(|ext| ext == "cpp") {
                    inputs
                        .units
                        .push(TranslationUnit::single(output, Operation::Cxx, output)?);
                    self.generated_outputs
                        .entry(build.name)
                        .or_default()
                        .push(output.clone());
                }
                self.plan.actions.push(action);
            }
        }
        Ok(())
    }

    pub(super) fn generated_headers(
        &mut self,
        build: &TargetBuild<'_>,
        inputs: &mut CompileInputs<'_>,
    ) -> Result<()> {
        for owner in &inputs.usage.generated_by {
            let generator = &self.workspace.targets[owner];
            let include = Path::new(GENERATED_DIRECTORY).join(&digest(owner.as_bytes())[..16]);
            inputs.usage.includes.push(include.clone());
            if let Some(outputs) = self.generated_outputs.get(owner.as_str()) {
                generated_include_paths(generator, &include, &mut inputs.usage.includes);
                inputs.generated.extend(
                    outputs
                        .iter()
                        .filter(|path| path.extension().is_some_and(|ext| ext != "cpp"))
                        .cloned(),
                );
            }
            for header in &generator.generated_headers {
                validate_leaf(&header.name)?;
                let output = include.join(&header.name);
                inputs.generated.push(output.clone());
                if owner == build.name {
                    self.plan.actions.push(copy_action(
                        build.name,
                        self.executable,
                        &header.input,
                        output,
                    )?);
                }
            }
            if !generator.system_headers.is_empty() {
                let system = include.join("SystemHeaders");
                let directory =
                    header_directory(system.clone(), generator.system_header_directory.as_deref())?;
                for header in &generator.system_headers {
                    let output = directory.join(staged_filename(header)?);
                    inputs.generated.push(output.clone());
                    if owner == build.name {
                        self.plan.actions.push(copy_action(
                            build.name,
                            self.executable,
                            header,
                            output,
                        )?);
                    }
                }
                inputs.usage.system_includes.push(system);
            }
        }
        Ok(())
    }
}

fn generated_include_paths(target: &Target, include: &Path, includes: &mut Vec<PathBuf>) {
    for (family, _) in target.autogen() {
        let directory = include.join(family.output_directory());
        if !includes.contains(&directory) {
            includes.push(directory);
        }
    }
    let qt = include.join("Qt");
    if !target.sources.qt.is_empty() {
        includes.push(qt.clone());
    }
    for group in &target.sources.qt {
        if let Some(base) = &group.ui_include_root {
            // Mirror visible source include roots that contain generated UI headers.
            let ui_includes: Vec<_> = includes
                .iter()
                .filter(|directory| {
                    group
                        .user_interfaces
                        .iter()
                        .any(|ui| ui.starts_with(directory))
                })
                .filter_map(|directory| directory.strip_prefix(base).ok())
                .filter(|relative| !relative.as_os_str().is_empty())
                .map(|relative| qt.join(relative))
                .collect();
            includes.extend(ui_includes);
        }
    }
    if !target.sources.wayland.is_empty() {
        includes.push(include.join("Wayland"));
    }
    if target.has_ispc_sources() {
        includes.push(include.join("ISPC"));
    }
}
