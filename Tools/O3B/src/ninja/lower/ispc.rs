// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

use super::{CompileInputs, Planner, TargetBuild};
use crate::Result;
use crate::ispc::Outputs;
use crate::model::{Kind, SourceOptions};
use crate::ninja::{Action, Operation, native_path, path_text};

#[derive(Default)]
pub(super) struct Kernels {
    units: Vec<(PathBuf, Outputs)>,
    headers: BTreeSet<PathBuf>,
}

impl<'a> Planner<'a> {
    // Consumers need the generated header paths before any compiler arguments are resolved.
    pub(super) fn ispc_sources(
        &mut self,
        build: &TargetBuild<'a>,
        inputs: &CompileInputs<'_>,
    ) -> Result<Kernels> {
        let mut kernels = Kernels::default();
        let target = build.target;
        for (original, settings) in &target.sources.ispc {
            let source = inputs
                .staged
                .iter()
                .find_map(|(staged, &path)| (path == original).then_some(staged))
                .unwrap_or(original);
            if matches!(target.kind, Kind::Interface | Kind::Imported) {
                return Err(format!(
                    "{}: target has no compilation product for {}",
                    build.name,
                    source.display()
                )
                .into());
            }
            let outputs = settings.outputs(
                source,
                &build.intermediate,
                &build.generated_dir.join("ISPC"),
                self.tools.family.object_extension(),
            )?;
            for header in &outputs.headers {
                if !kernels.headers.insert(header.clone()) {
                    return Err(format!(
                        "{}: multiple ISPC inputs generate {}",
                        build.name,
                        header.display()
                    )
                    .into());
                }
            }
            kernels.units.push((source.clone(), outputs));
        }
        if !kernels.headers.is_empty() {
            self.generated_outputs
                .entry(build.name)
                .or_default()
                .extend(kernels.headers.iter().cloned());
        }
        Ok(kernels)
    }

    pub(super) fn compile_kernels(
        &mut self,
        build: &TargetBuild<'_>,
        inputs: &CompileInputs<'_>,
        kernels: Kernels,
    ) -> Result<Vec<PathBuf>> {
        let mut objects = Vec::new();
        let inherited = SourceOptions::default();
        for (source, outputs) in kernels.units {
            let original = inputs.staged.get(&source).copied().unwrap_or(&source);
            let options = build
                .target
                .sources
                .options
                .get(original)
                .unwrap_or(&inherited);
            let includes = inputs
                .usage
                .includes_for(options)
                .chain(inputs.usage.system_includes_for(options));
            let arguments = build.target.sources.ispc[original].arguments(
                &source,
                &outputs,
                self.configuration,
                self.tools,
                build.target,
                options,
                includes,
                options.definitions(&inputs.usage.definitions)?,
            )?;
            let compiler = self
                .ispc
                .get_or_init(|| {
                    crate::toolchain::find_program("ispc")
                        .ok()
                        .map(|path| fs::canonicalize(path).map(native_path))
                        .transpose()
                })
                .as_ref()
                .map_err(|error| format!("{}: resolve ISPC compiler: {error}", build.name))?;
            let order_only = inputs
                .generated
                .iter()
                .filter(|path| !kernels.headers.contains(*path))
                .cloned()
                .collect();
            objects.extend(outputs.objects.iter().cloned());
            self.plan.actions.push(Action {
                owner: build.name.into(),
                operation: Operation::Ispc,
                description: path_text(original)?.into(),
                program: compiler.clone().unwrap_or_else(|| "ispc".into()),
                arguments: arguments.into(),
                outputs: outputs.objects.into_iter().chain(outputs.headers).collect(),
                inputs: vec![source],
                implicit: compiler.iter().cloned().collect(),
                order_only,
            });
        }
        Ok(objects)
    }
}
