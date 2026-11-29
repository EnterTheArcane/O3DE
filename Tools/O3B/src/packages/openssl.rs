// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};

use super::{ResolveFiles, SourceContext, SourceStep, relative_path};
use crate::Result;
use crate::toolchain::find_program;

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ConfigureOpenSsl {
    configuration: String,
}

impl ConfigureOpenSsl {
    fn compiler_name(&self) -> Result<&'static str> {
        match self.configuration.as_str() {
            "VC-WIN64A" => Ok("cl"),
            "linux-x86_64" | "darwin64-arm64-cc" => Ok("cc"),
            configuration => {
                Err(format!("unsupported OpenSSL configuration {configuration}").into())
            }
        }
    }
}

#[derive(Deserialize)]
struct TemplateInputs {
    generate: BTreeMap<PathBuf, Vec<String>>,
    depends: BTreeMap<PathBuf, Vec<String>>,
    build_file: String,
}

#[typetag::serde(name = "configure_open_ssl")]
impl SourceStep for ConfigureOpenSsl {
    fn resolve(&mut self, _: &mut ResolveFiles<'_>) -> Result<String> {
        self.compiler_name()?;
        Ok("openssl-templates-v2".into())
    }

    fn apply(&self, context: &SourceContext<'_>) -> Result<()> {
        let perl = find_program("perl")?;
        let perl_command = || {
            let mut command = Command::new(&perl);
            command
                .current_dir(context.source)
                .env("LC_ALL", "C")
                .env("SOURCE_DATE_EPOCH", "0");
            command
        };
        perl_output(perl_command().args([
            "Configure",
            &self.configuration,
            "no-asm",
            "no-shared",
            "no-tests",
        ]))?;

        // Read the upstream template declarations without running its build.
        let inputs: TemplateInputs = serde_json::from_slice(&perl_output(perl_command().args([
            "-I.",
            "-Mconfigdata",
            "-MJSON::PP",
            "-e",
            "print encode_json({generate => $unified_info{generate}, depends => $unified_info{depends}, build_file => $target{build_file}})",
        ]))?)?;
        let build_info = relative_path(Path::new("crypto/buildinf.h"), context.source)?;
        fs::write(
            build_info,
            perl_output(perl_command().args([
                "util/mkbuildinf.pl",
                self.compiler_name()?,
                &self.configuration,
            ]))?,
        )?;
        for (path, generator) in inputs.generate {
            if !matches!(
                path.extension().and_then(|ext| ext.to_str()),
                Some("c" | "h" | "inc")
            ) || !["crypto", "include", "providers", "ssl"]
                .iter()
                .any(|dir| path.starts_with(dir))
                || !generator
                    .first()
                    .is_some_and(|template| template.ends_with(".in"))
            {
                continue;
            }
            let mut render = perl_command();
            render.args(["-I.", "-Mconfigdata"]);
            for dependency in inputs.depends.get(&path).into_iter().flatten() {
                let Some(module_file) = dependency.strip_suffix(".pm") else {
                    continue;
                };
                if let Some((directory, module)) = module_file.split_once('|') {
                    relative_path(Path::new(directory), context.source)?;
                    render.args([
                        format!("-I{directory}"),
                        format!("-M{}", module.replace('/', "::")),
                    ]);
                } else {
                    let module_path = Path::new(module_file);
                    relative_path(module_path, context.source)?;
                    if let Some(directory) = module_path
                        .parent()
                        .filter(|dir| !dir.as_os_str().is_empty())
                    {
                        render.arg(format!("-I{}", directory.display()));
                    }
                    render.arg(format!(
                        "-M{}",
                        module_path.file_name().unwrap().to_string_lossy()
                    ));
                }
            }
            render
                .arg("util/dofile.pl")
                .arg(format!("-o{}", inputs.build_file))
                .args(generator);
            let output = relative_path(&path, context.source)?;
            fs::create_dir_all(output.parent().unwrap())?;
            fs::write(output, perl_output(&mut render)?)?;
        }
        Ok(())
    }
}

fn perl_output(command: &mut Command) -> Result<Vec<u8>> {
    let result = command.output()?;
    if !result.status.success() {
        return Err(format!(
            "OpenSSL source preparation failed running {command:?}\n{}\n{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr),
        )
        .into());
    }
    Ok(result.stdout)
}
