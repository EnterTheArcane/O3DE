// SPDX-License-Identifier: Apache-2.0 OR MIT

use super::{CompileInputs, Planner, TargetBuild, TranslationUnit};
use crate::Result;
use crate::model::{Kind, SourceLanguage, SourceOptions};
use crate::ninja::{Action, Arguments, Operation, digest, path_text};
use crate::toolchain::{Compiler, Toolchain};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

mod driver;
mod pch;
use driver::{Clang, CompilerDriver, Gcc, Msvc, default_optimization};

impl Planner<'_> {
    pub(super) fn collect_translation_units(
        &mut self,
        build: &TargetBuild<'_>,
        inputs: &mut CompileInputs<'_>,
    ) -> Result<()> {
        let target = build.target;
        let inherited_options = SourceOptions::default();
        let languages = [
            ("c", Operation::C),
            ("cpp", Operation::Cxx),
            ("m", Operation::ObjectiveC),
            ("mm", Operation::ObjectiveCxx),
        ];
        let mut batches: [Vec<_>; 4] = Default::default();
        let scripts = target
            .sources
            .windows_resources
            .keys()
            .filter(|path| !target.sources.staged.contains(path));
        for source in target.sources.cxx.iter().chain(scripts) {
            if crate::ispc::is_source(source) && !target.sources.ispc.contains_key(source) {
                return Err(format!(
                    "{}: declare {} with IspcSources",
                    build.name,
                    source.display()
                )
                .into());
            }
            let options = target
                .sources
                .options
                .get(source)
                .unwrap_or(&inherited_options);
            let Some(operation) = translation_unit(build.name, source, options.language)? else {
                continue;
            };
            let unity_enabled = options.unity.unwrap_or_else(|| {
                target.unity.enabled && !target.unity.excluded_sources.contains(source)
            });
            if self.unity
                && unity_enabled
                && !options.changes_compilation()
                && let Some(batch) = languages.iter().position(|(_, op)| *op == operation)
            {
                batches[batch].push(source);
            } else {
                inputs
                    .units
                    .push(TranslationUnit::single(source, operation, source)?);
            }
        }
        for (sources, language) in batches.into_iter().zip(languages) {
            self.add_unity_units(build, inputs, &sources, "Unity", language)?;
        }
        Ok(())
    }

    pub(super) fn add_unity_units(
        &mut self,
        build: &TargetBuild<'_>,
        inputs: &mut CompileInputs<'_>,
        sources: &[impl AsRef<Path>],
        prefix: &str,
        (extension, operation): (&str, Operation),
    ) -> Result<()> {
        if sources.is_empty() {
            return Ok(());
        }
        let build_root = "../".repeat(build.intermediate.components().count());
        for (batch, members) in sources.chunks(8).enumerate() {
            let filename = format!("{prefix}_{batch}.{extension}");
            let source = build.intermediate.join(&filename);
            let mut contents = String::new();
            for member in members {
                let member = member.as_ref();
                let path = path_text(member)?.replace('\\', "/");
                if path.contains('"') {
                    return Err(format!("unity source cannot contain a quote: {path}").into());
                }
                contents.push_str("#include \"");
                if member.is_relative() {
                    contents.push_str(&build_root);
                }
                contents.push_str(&path);
                contents.push_str("\"\n");
            }
            self.plan
                .files
                .insert(source.clone(), contents.into_bytes());
            self.plan
                .artifacts
                .entry(build.name.into())
                .or_default()
                .insert(source.clone());
            inputs.units.push(TranslationUnit {
                source,
                operation,
                members: members
                    .iter()
                    .map(|path| path.as_ref().to_owned())
                    .collect(),
                description: format!("{filename} ({} sources)", members.len()),
            });
        }
        Ok(())
    }

    pub(super) fn compile_units(
        &mut self,
        build: &TargetBuild<'_>,
        inputs: &mut CompileInputs<'_>,
        objects: &mut Vec<PathBuf>,
    ) -> Result<()> {
        let target = build.target;
        let tools = self.tools;
        let inherited = SourceOptions::default();
        let mut default_arguments: [Option<Arc<[String]>>; 2] = Default::default();
        let share_arguments = inputs.units.len() > 1;
        for unit in std::mem::take(&mut inputs.units) {
            if matches!(target.kind, Kind::Interface | Kind::Imported) {
                return Err(format!(
                    "{}: target has no compilation product for {}",
                    build.name,
                    unit.source.display()
                )
                .into());
            }
            let key = digest(path_text(&unit.source)?.as_bytes());
            let stem = build.intermediate.join(&key[..20]);
            let original = inputs
                .staged
                .get(&unit.source)
                .copied()
                .unwrap_or(&unit.source);
            let settings = target.sources.options.get(original);
            let options = settings.unwrap_or(&inherited);
            if unit.operation == Operation::WindowsResource {
                let mut action = resource_action(
                    build,
                    tools,
                    inputs,
                    options,
                    original,
                    &unit,
                    stem.with_extension("res"),
                )?;
                action.require_generated_headers(
                    &options.generated_dependencies,
                    &inputs.generated,
                )?;
                objects.push(action.outputs[0].clone());
                self.plan.actions.push(action);
                continue;
            }
            let cpp = unit.operation.is_cpp();
            let output = stem.with_extension(tools.family.object_extension());
            let program = if cpp { &tools.cpp } else { &tools.c };
            let mut action = Action {
                owner: build.name.into(),
                operation: unit.operation,
                description: unit.description,
                program: program.clone(),
                arguments: Default::default(),
                outputs: vec![output.clone()],
                inputs: vec![unit.source],
                implicit: vec!["Toolchain.stamp".into()],
                order_only: inputs.generated.clone(),
            };
            let compiler = *self.compilers[usize::from(cpp)]
                .get_or_insert_with(|| tools.compiler_for(program));
            let cached = (share_arguments && settings.is_none())
                .then_some(&mut default_arguments[usize::from(cpp)]);
            let compile = match compiler {
                Compiler::Clang => Self::compile_unit::<Clang>,
                Compiler::Gcc => Self::compile_unit::<Gcc>,
                Compiler::Msvc => Self::compile_unit::<Msvc>,
                Compiler::Unknown => {
                    return Err(
                        format!("could not identify C/C++ compiler {}", program.display()).into(),
                    );
                }
            };
            compile(
                self,
                build,
                &inputs.usage,
                options,
                cached,
                &mut action,
                objects,
            )?;
            action.require_generated_headers(&options.generated_dependencies, &inputs.generated)?;
            for settings in unit
                .members
                .iter()
                .filter_map(|member| target.sources.options.get(member))
            {
                action.require_generated_headers(
                    &settings.generated_dependencies,
                    &inputs.generated,
                )?;
            }
            action.implicit.extend(unit.members);
            self.plan.actions.push(action);
            objects.push(output);
        }
        Ok(())
    }

    fn compile_unit<D: CompilerDriver>(
        &mut self,
        build: &TargetBuild<'_>,
        usage: &crate::model::CompileUsage,
        options: &SourceOptions,
        cached: Option<&mut Option<Arc<[String]>>>,
        action: &mut Action,
        objects: &mut Vec<PathBuf>,
    ) -> Result<()> {
        let flags = || {
            D::options(
                self.tools,
                build.target,
                usage,
                options,
                action.operation.is_cpp(),
            )
        };
        action.arguments = match cached {
            Some(slot) => Arguments::shared(match slot {
                Some(arguments) => arguments.clone(),
                None => slot.insert(flags()?.into()).clone(),
            }),
            None => flags()?.into(),
        };
        self.precompile::<D>(build, options, action, objects)?;
        action.arguments = D::command(
            self.configuration,
            action.operation,
            &action.inputs[0],
            &action.outputs[0],
            default_optimization(
                self.configuration,
                options.optimization.or(build.target.optimization),
            ),
            std::mem::take(&mut action.arguments),
        )?;
        Ok(())
    }
}

fn resource_action(
    build: &TargetBuild<'_>,
    tools: &Toolchain,
    inputs: &CompileInputs<'_>,
    options: &SourceOptions,
    original: &Path,
    unit: &TranslationUnit,
    output: PathBuf,
) -> Result<Action> {
    let name = build.name;
    let source = &unit.source;
    let includes = &inputs.usage.includes;
    let system_includes = &inputs.usage.system_includes;
    let definitions = options.definitions(&inputs.usage.definitions)?;
    let program = tools.resource_compiler.as_ref().ok_or_else(|| {
        format!(
            "{name}: {} requires the Windows SDK resource compiler",
            source.display()
        )
    })?;
    let mut arguments = vec!["/nologo".into(), "/x".into()];
    // rc.exe resolves embedded asset filenames through its include path.
    if let Some(directory) = original.parent() {
        arguments.push(format!("/I{}", path_text(directory)?));
    }
    for directory in includes
        .iter()
        .chain(&options.includes)
        .chain(system_includes)
        .chain(&options.system_include_directories)
        .chain(&tools.includes)
    {
        arguments.push(format!("/I{}", path_text(directory)?));
    }
    for definition in definitions {
        arguments.push(format!("/D{definition}"));
    }
    arguments.extend([
        format!("/fo{}", path_text(&output)?),
        path_text(&source)?.to_owned(),
    ]);
    let mut implicit = inputs.generated.clone();
    implicit.push("Toolchain.stamp".into());
    if let Some(files) = build.target.sources.windows_resources.get(original) {
        implicit.extend(files.iter().cloned());
    }
    Ok(Action {
        owner: name.into(),
        operation: Operation::WindowsResource,
        description: unit.description.clone(),
        program: program.clone(),
        arguments: arguments.into(),
        outputs: vec![output],
        inputs: vec![source.clone()],
        implicit,
        order_only: Vec::new(),
    })
}

pub(super) fn native_operation(source: &Path) -> Option<Operation> {
    match source.extension()?.to_str()? {
        "c" => Some(Operation::C),
        "cpp" | "cxx" | "cc" | "C" => Some(Operation::Cxx),
        "m" => Some(Operation::ObjectiveC),
        "mm" => Some(Operation::ObjectiveCxx),
        "S" => Some(Operation::Assembly),
        ext if ext.eq_ignore_ascii_case("rc") => Some(Operation::WindowsResource),
        _ => None,
    }
}

pub(super) fn translation_unit(
    owner: &str,
    source: &Path,
    language: Option<SourceLanguage>,
) -> Result<Option<Operation>> {
    if let Some(op) = native_operation(source) {
        let op = match (op, language) {
            (Operation::Assembly | Operation::WindowsResource, _) | (_, None) => op,
            (_, Some(SourceLanguage::C)) => Operation::C,
            (_, Some(SourceLanguage::Cxx)) => Operation::Cxx,
            (_, Some(SourceLanguage::ObjectiveC)) => Operation::ObjectiveC,
            (_, Some(SourceLanguage::ObjectiveCxx)) => Operation::ObjectiveCxx,
        };
        return Ok(Some(op));
    }
    let extension = source.extension().and_then(OsStr::to_str).unwrap_or("");
    match extension {
        ext if ext.eq_ignore_ascii_case("ispc") || ext.eq_ignore_ascii_case("isph") => Ok(None),
        "h" | "hpp" | "hxx" | "hh" | "inl" | "inc" | "ipp" | "natvis" | "natstepfilter"
        | "natjmc" | "jinja" | "json" | "xml" | "xsd" | "ui" | "qrc" | "txt" => Ok(None),
        ext if crate::files::is_asset_extension(ext) => Ok(None),
        _ => Err(format!(
            "{owner}: unsupported source extension {extension:?} in {}",
            source.display()
        )
        .into()),
    }
}

#[test]
fn unix_debug_information_defaults_to_development_configurations() -> Result<()> {
    use crate::ninja::Configuration;

    for (configuration, options, debug_information) in [
        (Configuration::Debug, vec![], true),
        (Configuration::Profile, vec![], true),
        (Configuration::Release, vec![], false),
        (Configuration::Release, vec!["-g".into()], true),
    ] {
        let flags = Clang::command(
            configuration,
            Operation::Cxx,
            Path::new("probe.cpp"),
            Path::new("probe.o"),
            default_optimization(configuration, None),
            options.into(),
        )?;
        assert_eq!(flags.iter().any(|flag| flag == "-g"), debug_information);
    }
    Ok(())
}

#[test]
fn msvc_runtime_and_linker_optimizations_match_the_configuration() -> Result<()> {
    use crate::ninja::Configuration;
    #[cfg(windows)]
    let tools = Toolchain::discover()?;
    for (configuration, expected) in [
        (Configuration::Debug, "/MDd"),
        (Configuration::Profile, "/MD"),
        (Configuration::Release, "/MD"),
    ] {
        let flags = Msvc::command(
            configuration,
            Operation::Cxx,
            Path::new("probe.cpp"),
            Path::new("probe.obj"),
            default_optimization(configuration, None),
            Default::default(),
        )?;
        let crt: Vec<_> = flags
            .iter()
            .map(String::as_str)
            .filter(|flag| flag.starts_with("/MD"))
            .collect();
        assert_eq!(crt, [expected]);
        #[cfg(windows)]
        {
            let output = super::link::LinkOutput::for_target(
                &tools,
                configuration,
                Kind::Module,
                Path::new("bin"),
                "probe",
            )?;
            for option in ["/OPT:REF", "/OPT:ICF"] {
                assert_eq!(
                    output.arguments.iter().any(|flag| flag == option),
                    configuration != Configuration::Debug,
                );
            }
        }
    }
    Ok(())
}
