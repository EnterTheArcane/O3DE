// SPDX-License-Identifier: Apache-2.0 OR MIT

use super::driver::{CompilerDriver, default_optimization};
use super::{Planner, TargetBuild};
use crate::Result;
use crate::model::{Optimization, SourceOptions};
use crate::ninja::{Action, BuildPlan, Configuration, Operation, digest, path_text};
use std::path::{Path, PathBuf};

impl Planner<'_> {
    pub(super) fn precompile<D: CompilerDriver>(
        &mut self,
        build: &TargetBuild<'_>,
        options: &SourceOptions,
        action: &mut Action,
        objects: &mut Vec<PathBuf>,
    ) -> Result<()> {
        let mut precompiled = build.target.precompiled_header.clone();
        precompiled.merge(&options.precompiled_header);
        if let Some(header) = precompiled
            .active()
            .filter(|_| action.operation != Operation::Assembly)
        {
            if let Some(object) = self.plan.use_precompiled_header::<D>(
                action,
                header,
                &build.intermediate,
                self.configuration,
                options.optimization.or(build.target.optimization),
            )? {
                objects.push(object);
            }
        }
        Ok(())
    }
}

impl BuildPlan {
    fn use_precompiled_header<D: CompilerDriver>(
        &mut self,
        compilation: &mut Action,
        header: &Path,
        intermediate: &Path,
        configuration: Configuration,
        optimization: Option<Optimization>,
    ) -> Result<Option<PathBuf>> {
        let header_name = path_text(header)?.replace('\\', "/");
        if header_name.contains('"') {
            return Err(
                format!("precompiled header path cannot contain a quote: {header_name}").into(),
            );
        }
        let key = digest(&serde_json::to_vec(&(
            &header_name,
            compilation.operation.label(),
            &compilation.arguments,
            optimization,
        ))?);
        let stem = intermediate.join(format!("pch-{}", &key[..20]));
        let wrapper = if D::PCH_PRODUCES_OBJECT {
            stem.with_extension(if compilation.operation == Operation::C {
                "c"
            } else {
                "cpp"
            })
        } else {
            stem.with_extension("h")
        };
        let pch = stem.with_extension(D::PCH_EXTENSION);
        let pch_name = path_text(&pch)?.to_owned();
        let mut companion = None;
        if let std::collections::btree_map::Entry::Vacant(entry) = self.files.entry(wrapper.clone())
        {
            entry.insert(format!("#include \"{header_name}\"\n").into_bytes());
            self.artifacts
                .entry(compilation.owner.clone())
                .or_default()
                .insert(wrapper.clone());
            let mut outputs = vec![pch.clone()];
            if D::PCH_PRODUCES_OBJECT {
                let object = stem.with_extension("obj");
                outputs.insert(0, object.clone());
                companion = Some(object);
            }
            let mut options = compilation.arguments.clone();
            if !D::PCH_PRODUCES_OBJECT {
                options.extend([
                    "-x".into(),
                    format!("{}-header", header_language(compilation)?),
                ]);
            }
            let mut arguments = D::command(
                configuration,
                compilation.operation,
                &wrapper,
                &outputs[0],
                default_optimization(configuration, optimization),
                options,
            )?;
            if D::PCH_PRODUCES_OBJECT {
                arguments.extend([format!("/Yc{header_name}"), format!("/Fp{pch_name}")]);
            }
            self.actions.push(Action {
                owner: compilation.owner.clone(),
                operation: compilation.operation,
                description: format!("precompile {}", header.display()),
                program: compilation.program.clone(),
                arguments,
                outputs,
                inputs: vec![wrapper.clone(), header.to_path_buf()],
                implicit: compilation.implicit.clone(),
                order_only: compilation.order_only.clone(),
            });
        }
        D::use_pch(&mut compilation.arguments, &header_name, &wrapper, pch_name)?;
        compilation.implicit.push(pch);
        Ok(companion)
    }
}

fn header_language(compilation: &Action) -> Result<&str> {
    // The PCH must use the same language as the translation unit that includes it.
    let default = match compilation.operation {
        Operation::C => "c",
        Operation::Cxx => "c++",
        Operation::ObjectiveC => "objective-c",
        Operation::ObjectiveCxx => "objective-c++",
        _ => unreachable!(),
    };
    let mut language = default;
    let mut flags = compilation.arguments.iter().map(String::as_str);
    while let Some(flag) = flags.next() {
        if let Some(value) = flag.strip_prefix("-x") {
            let value = if value.is_empty() {
                flags.next().ok_or("missing compiler language after -x")?
            } else {
                value
            };
            language = if value == "none" { default } else { value };
        }
    }
    Ok(language)
}
