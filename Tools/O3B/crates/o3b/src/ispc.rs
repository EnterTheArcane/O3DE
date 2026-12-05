// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::Result;
use crate::model::{Optimization, SourceOptions, Target};
use crate::ninja::{Configuration, digest, path_text};
use crate::toolchain::{Architecture, Toolchain};

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Ispc {
    pub instruction_sets: Vec<String>,
    pub compile_options: Vec<String>,
}

pub(crate) struct Outputs {
    pub objects: Vec<PathBuf>,
    pub headers: Vec<PathBuf>,
}

pub(crate) fn is_source(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("ispc"))
}

fn ispc_target(architecture: Architecture) -> Result<(&'static str, &'static str)> {
    match architecture {
        Architecture::X64 => Ok(("x86-64", "sse2-i32x4")),
        Architecture::A64 => Ok(("aarch64", "neon-i32x4")),
        architecture => Err(format!("ISPC is unsupported on {}", architecture.name()).into()),
    }
}

pub(crate) fn depfile(object: &Path) -> PathBuf {
    object.with_extension("ispc.d")
}

fn compiler_path(path: &Path) -> Result<String> {
    Ok(path_text(path)?.replace(std::path::MAIN_SEPARATOR, "/"))
}

impl Ispc {
    pub(crate) fn merge(&mut self, other: &Self) {
        if !other.instruction_sets.is_empty() {
            self.instruction_sets.clone_from(&other.instruction_sets);
        }
        self.compile_options
            .extend_from_slice(&other.compile_options);
    }

    pub(crate) fn outputs(
        &self,
        source: &Path,
        objects: &Path,
        headers: &Path,
        object_extension: &str,
    ) -> Result<Outputs> {
        let key = digest(path_text(source)?.as_bytes());
        let name = source
            .file_stem()
            .and_then(|stem| stem.to_str())
            .ok_or("invalid ISPC source filename")?;
        let mut outputs = Outputs {
            objects: vec![objects.join(format!("{}.{object_extension}", &key[..20]))],
            headers: vec![headers.join(format!("{name}_ispc.h"))],
        };
        let mut suffixes = BTreeSet::new();
        for instruction_set in &self.instruction_sets {
            if instruction_set.is_empty()
                || !instruction_set.bytes().all(|byte| {
                    byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"-._".contains(&byte)
                })
            {
                return Err(format!("invalid ISPC instruction set {instruction_set:?}").into());
            }
            if self.instruction_sets.len() == 1 {
                continue;
            }
            // ISPC names dispatch outputs by ISA and drops the lane width.
            let isa = instruction_set.split('-').next().unwrap();
            let suffix = match isa {
                "sse4.1" | "sse4.2" => "sse4",
                "avx1" => "avx",
                "avx10.2dmr" => "avx10_2dmr",
                "avx10.2nvl" => "avx10_2nvl",
                _ => isa,
            };
            if !suffixes.insert(suffix) {
                return Err(
                    format!("ISPC instruction sets use the same dispatch ISA {suffix:?}").into(),
                );
            }
            outputs
                .objects
                .push(objects.join(format!("{}_{suffix}.{object_extension}", &key[..20])));
            outputs
                .headers
                .push(headers.join(format!("{name}_ispc_{suffix}.h")));
        }
        Ok(outputs)
    }

    pub(crate) fn arguments<'a>(
        &self,
        source: &Path,
        outputs: &Outputs,
        configuration: Configuration,
        tools: &Toolchain,
        target: &Target,
        options: &SourceOptions,
        includes: impl Iterator<Item = &'a PathBuf>,
        definitions: Vec<String>,
    ) -> Result<Vec<String>> {
        let (architecture, baseline) = ispc_target(tools.architecture)?;
        let target_os = if tools.android.is_some() {
            "android"
        } else {
            std::env::consts::OS
        };
        let instruction_sets = if self.instruction_sets.is_empty() {
            baseline.into()
        } else {
            self.instruction_sets.join(",")
        };
        let mut arguments = vec![
            format!("--arch={architecture}"),
            format!("--target-os={target_os}"),
            format!("--target={instruction_sets}"),
            match options.optimization.or(target.optimization) {
                Some(Optimization::None) => "-O0",
                Some(Optimization::Size) => "-O1",
                Some(Optimization::Speed) => "-O2",
                None if matches!(configuration, Configuration::Debug) => "-O0",
                None => "-O2",
            }
            .into(),
        ];
        if !matches!(configuration, Configuration::Release) {
            arguments.push("-g".into());
        }
        if target_os != "windows" {
            arguments.push("--pic".into());
        }
        if options
            .warnings_disabled
            .unwrap_or(target.warnings_disabled)
        {
            arguments.push("--woff".into());
        }
        for include in includes {
            arguments.extend(["-I".into(), compiler_path(include)?]);
        }
        arguments.extend(
            definitions
                .into_iter()
                .map(|definition| format!("-D{definition}")),
        );
        arguments.extend(self.compile_options.iter().cloned());
        arguments.extend(options.compile_options.iter().cloned());
        let object = compiler_path(&outputs.objects[0])?;
        arguments.extend([
            "-M".into(),
            "-MF".into(),
            compiler_path(&depfile(&outputs.objects[0]))?,
            "-MQ".into(),
            object.clone(),
            "-o".into(),
            object,
            "-h".into(),
            compiler_path(&outputs.headers[0])?,
            compiler_path(source)?,
        ]);
        Ok(arguments)
    }
}
