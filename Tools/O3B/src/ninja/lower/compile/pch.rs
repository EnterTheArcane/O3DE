// SPDX-License-Identifier: Apache-2.0 OR MIT

use super::driver::{CompilerDriver, default_optimization};
use super::{Planner, TargetBuild};
use crate::Result;
use crate::model::{Optimization, SourceOptions};
use crate::ninja::{Action, BuildPlan, Configuration, Operation, digest, path_text};
use crate::toolchain::Family;
use std::collections::btree_map::Entry;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;

#[derive(Clone, Copy)]
pub(in crate::ninja::lower) enum HeaderCompiler {
    Msvc,
    Gcc,
    Clang,
}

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
            let compiler = match self.header_compilers.entry(action.program.clone()) {
                Entry::Occupied(entry) => *entry.get(),
                Entry::Vacant(entry) => {
                    *entry.insert(header_compiler(self.tools.family, &action.program)?)
                }
            };
            if let Some(object) = self.plan.use_precompiled_header::<D>(
                action,
                header,
                &build.intermediate,
                compiler,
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
        compiler: HeaderCompiler,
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
        let msvc = matches!(compiler, HeaderCompiler::Msvc);
        let wrapper = if msvc {
            stem.with_extension(if compilation.operation == Operation::C {
                "c"
            } else {
                "cpp"
            })
        } else {
            stem.with_extension("h")
        };
        let pch = match compiler {
            HeaderCompiler::Msvc | HeaderCompiler::Clang => stem.with_extension("pch"),
            HeaderCompiler::Gcc => stem.with_extension("h.gch"),
        };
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
            if msvc {
                let object = stem.with_extension("obj");
                outputs.insert(0, object.clone());
                companion = Some(object);
            }
            let mut options = compilation.arguments.clone();
            if !msvc {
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
            if msvc {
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
                order_only: Vec::new(),
            });
        }
        match compiler {
            HeaderCompiler::Msvc => compilation.arguments.extend([
                format!("/FI{header_name}"),
                format!("/Yu{header_name}"),
                format!("/Fp{pch_name}"),
            ]),
            HeaderCompiler::Clang => compilation
                .arguments
                .extend(["-include-pch".into(), pch_name]),
            HeaderCompiler::Gcc => compilation.arguments.extend([
                "-include".into(),
                path_text(&wrapper)?.into(),
                "-Werror=invalid-pch".into(),
            ]),
        }
        compilation.implicit.push(pch);
        Ok(companion)
    }
}

fn header_language(compilation: &Action) -> Result<&str> {
    // The PCH must use the same language as the translation unit that includes it.
    let default = match compilation.operation {
        Operation::C => "c",
        Operation::Cxx => "c++",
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

fn header_compiler(family: Family, program: &Path) -> Result<HeaderCompiler> {
    if family == Family::Msvc {
        return Ok(HeaderCompiler::Msvc);
    }
    let version = Command::new(program).arg("--version").output()?;
    if !version.status.success() {
        return Err(format!(
            "could not identify the precompiled-header compiler {}",
            program.display()
        )
        .into());
    }
    if String::from_utf8_lossy(&version.stdout)
        .to_ascii_lowercase()
        .contains("clang")
    {
        Ok(HeaderCompiler::Clang)
    } else {
        Ok(HeaderCompiler::Gcc)
    }
}
