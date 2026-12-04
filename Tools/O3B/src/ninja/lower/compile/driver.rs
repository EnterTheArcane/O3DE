// SPDX-License-Identifier: Apache-2.0 OR MIT

use crate::{
    Result,
    model::{CompileUsage, Optimization, SourceOptions, Target},
    ninja::{Configuration, Operation, path_text},
    toolchain::Toolchain,
};
use std::path::Path;

pub(super) trait CompilerDriver {
    const PCH_EXTENSION: &'static str = "pch";
    const PCH_PRODUCES_OBJECT: bool = false;
    const WARNINGS_OFF: &'static str = "-w";
    const DEFINE: &'static str = "-D";

    fn use_pch(
        arguments: &mut Vec<String>,
        header: &str,
        wrapper: &Path,
        pch: String,
    ) -> Result<()>;

    fn optimization(value: Optimization) -> &'static str {
        match value {
            Optimization::None => "-O0",
            Optimization::Size => "-Os",
            Optimization::Speed => "-O2",
        }
    }

    fn includes(
        args: &mut Vec<String>,
        tools: &Toolchain,
        usage: &CompileUsage,
        options: &SourceOptions,
    ) -> Result<()> {
        for path in usage.includes_for(options).chain(&tools.includes) {
            args.push(format!("-I{}", path_text(path)?));
        }
        for path in usage.system_includes_for(options) {
            args.extend(["-isystem".into(), path_text(path)?.into()]);
        }
        Ok(())
    }

    fn command(
        configuration: Configuration,
        operation: Operation,
        source: &Path,
        output: &Path,
        default_optimization: Option<Optimization>,
        options: Vec<String>,
    ) -> Result<Vec<String>> {
        let inferred = super::native_operation(source);
        let mut args = vec!["-c".into()];
        if inferred != Some(operation) {
            let language = match operation {
                Operation::C => "c",
                Operation::Cxx => "c++",
                Operation::ObjectiveC => "objective-c",
                Operation::ObjectiveCxx => "objective-c++",
                _ => {
                    return Err(
                        format!("unsupported language override for {}", source.display()).into(),
                    );
                }
            };
            args.extend(["-x".into(), language.into()]);
        }
        let source = path_text(source)?;
        let output = path_text(output)?;
        args.extend([
            "-o".into(),
            output.into(),
            "-MD".into(),
            "-MF".into(),
            format!("{output}.d"),
            "-fPIC".into(),
        ]);
        if configuration != Configuration::Release {
            args.push("-g".into());
        }
        if operation != Operation::Assembly {
            args.push("-fvisibility=hidden".into());
        }
        if operation.is_cpp() {
            args.extend(["-std=c++20".into(), "-fvisibility-inlines-hidden".into()]);
        }
        if let Some(value) = default_optimization {
            args.push(Self::optimization(value).into());
        }
        args.extend(options);
        // Unix drivers apply -x to the input files that follow it.
        args.push(source.into());
        Ok(args)
    }

    fn options(
        tools: &Toolchain,
        target: &Target,
        usage: &CompileUsage,
        options: &SourceOptions,
        cpp: bool,
    ) -> Result<Vec<String>> {
        let mut arguments = tools
            .android
            .as_ref()
            .map(|android| android.compile_arguments(cpp))
            .unwrap_or_default();
        if let Some(apple) = tools.apple_target() {
            arguments.extend(apple.arguments()?);
        }
        if options
            .warnings_disabled
            .unwrap_or(target.warnings_disabled)
        {
            arguments.push(Self::WARNINGS_OFF.into());
        }
        Self::includes(&mut arguments, tools, usage, options)?;
        for definition in options.definitions(&usage.definitions)? {
            arguments.push(format!("{}{definition}", Self::DEFINE));
        }
        arguments.extend(usage.options.iter().cloned());
        arguments.extend(options.compile_options.iter().cloned());
        if let Some(optimization) = options.optimization.or(target.optimization) {
            arguments.push(Self::optimization(optimization).into());
        }
        Ok(arguments)
    }
}

pub(super) struct Msvc;
pub(super) struct Gcc;
pub(super) struct Clang;

impl CompilerDriver for Gcc {
    const PCH_EXTENSION: &'static str = "h.gch";

    fn use_pch(arguments: &mut Vec<String>, _: &str, wrapper: &Path, _: String) -> Result<()> {
        arguments.extend([
            "-include".into(),
            path_text(wrapper)?.into(),
            "-Werror=invalid-pch".into(),
        ]);
        Ok(())
    }
}

impl CompilerDriver for Clang {
    fn use_pch(arguments: &mut Vec<String>, _: &str, _: &Path, pch: String) -> Result<()> {
        arguments.extend(["-include-pch".into(), pch]);
        Ok(())
    }
}

impl CompilerDriver for Msvc {
    const PCH_PRODUCES_OBJECT: bool = true;
    const WARNINGS_OFF: &'static str = "/w";
    const DEFINE: &'static str = "/D";

    fn use_pch(arguments: &mut Vec<String>, header: &str, _: &Path, pch: String) -> Result<()> {
        arguments.extend([
            format!("/FI{header}"),
            format!("/Yu{header}"),
            format!("/Fp{pch}"),
        ]);
        Ok(())
    }

    fn optimization(value: Optimization) -> &'static str {
        match value {
            Optimization::None => "/Od",
            Optimization::Size => "/O1",
            Optimization::Speed => "/O2",
        }
    }

    fn includes(
        args: &mut Vec<String>,
        tools: &Toolchain,
        usage: &CompileUsage,
        options: &SourceOptions,
    ) -> Result<()> {
        for path in usage.includes_for(options) {
            args.push(format!("/I{}", path_text(path)?));
        }
        // A package's external headers take precedence over overlapping Windows SDK headers.
        let mut external = usage
            .system_includes_for(options)
            .chain(&tools.includes)
            .peekable();
        if external.peek().is_some() {
            args.push("/external:W0".into());
        }
        for path in external {
            args.push(format!("/external:I{}", path_text(path)?));
        }
        Ok(())
    }

    fn command(
        configuration: Configuration,
        operation: Operation,
        source: &Path,
        output: &Path,
        default_optimization: Option<Optimization>,
        options: Vec<String>,
    ) -> Result<Vec<String>> {
        if operation == Operation::Assembly {
            return Err(format!(
                "preprocessed assembly requires a GCC-compatible compiler: {}",
                source.display()
            )
            .into());
        }
        if matches!(operation, Operation::ObjectiveC | Operation::ObjectiveCxx) {
            return Err(format!(
                "Objective-C and Objective-C++ require a compatible compiler: {}",
                source.display()
            )
            .into());
        }
        let source = path_text(source)?;
        let output = path_text(output)?;
        let language = if operation == Operation::C {
            "/TC"
        } else {
            "/TP"
        };
        let mut args = vec![
            "/nologo".into(),
            "/c".into(),
            "/showIncludes".into(),
            "/utf-8".into(),
            language.into(),
            source.into(),
            format!("/Fo{output}"),
            "/Z7".into(),
            match configuration {
                Configuration::Debug => "/MDd".into(),
                Configuration::Profile | Configuration::Release => "/MD".into(),
            },
        ];
        if operation.is_cpp() {
            args.extend([
                "/std:c++20".into(),
                "/Zc:__cplusplus".into(),
                "/EHsc".into(),
            ]);
        }
        if let Some(value) = default_optimization {
            args.push(Self::optimization(value).into());
        }
        args.extend(options);
        Ok(args)
    }
}

pub(super) fn default_optimization(
    configuration: Configuration,
    explicit: Option<Optimization>,
) -> Option<Optimization> {
    if explicit.is_some() {
        return None;
    }
    Some(match configuration {
        Configuration::Debug => Optimization::None,
        _ => Optimization::Speed,
    })
}
