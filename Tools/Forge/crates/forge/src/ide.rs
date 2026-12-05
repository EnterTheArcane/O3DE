// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

use quick_xml::escape::escape;

use crate::Result;
use crate::model::{Kind, TestInvocation, Workspace};
use crate::ninja::{BuildPlan, Configuration, alias, command_argument, digest, native_path};
use crate::toolchain::Architecture;

const MSBUILD: &str = "http://schemas.microsoft.com/developer/msbuild/2003";
const OPERATIONS: [(&str, &str); 3] = [
    ("Build", "Build"),
    ("Clean", "Clean"),
    ("Rebuild", "ReBuild"),
];

pub struct Variant {
    architecture: Architecture,
    configuration: Configuration,
    targets: BTreeMap<String, ProjectTarget>,
    directory: PathBuf,
    generated: BTreeMap<String, Vec<PathBuf>>,
    includes: BTreeMap<String, Vec<PathBuf>>,
    compile_definitions: BTreeMap<String, Vec<String>>,
    linked_outputs: BTreeMap<String, PathBuf>,
}

struct ProjectTarget {
    kind: Kind,
    test: Option<TestInvocation>,
    launcher_project: Option<PathBuf>,
    origin: Option<PathBuf>,
    sources: Vec<PathBuf>,
    resources: Vec<PathBuf>,
}

impl Variant {
    pub fn new(
        architecture: Architecture,
        configuration: Configuration,
        workspace: Workspace,
        plan: &mut BuildPlan,
        directory: PathBuf,
    ) -> Self {
        let Workspace {
            targets,
            mut origins,
            mut module_loads,
            ..
        } = workspace;
        let targets = targets
            .into_iter()
            .filter(|(_, target)| target.incompatibility.is_none())
            .map(|(name, mut target)| {
                let project = ProjectTarget {
                    kind: target.kind,
                    test: target.tests.remove("main"),
                    launcher_project: module_loads
                        .remove(&name)
                        .and_then(|modules| modules.project),
                    origin: origins.remove(&name),
                    sources: target
                        .sources
                        .code_files()
                        .cloned()
                        .chain(target.system_headers)
                        .collect(),
                    resources: target.sources.supporting_files().cloned().collect(),
                };
                (name, project)
            })
            .collect();
        let generated = plan
            .targets
            .iter()
            .map(|(name, paths)| {
                let generated =
                    |path: &&PathBuf| path.starts_with(crate::ninja::GENERATED_DIRECTORY);
                let paths = paths
                    .iter()
                    .filter(generated)
                    .chain(
                        plan.artifacts
                            .get(name)
                            .into_iter()
                            .flatten()
                            .filter(generated)
                            .filter(|path| {
                                matches!(
                                    path.extension().and_then(|extension| extension.to_str()),
                                    Some("c" | "cc" | "cpp" | "cxx" | "inl")
                                )
                            }),
                    )
                    .cloned()
                    .collect();
                (name.clone(), paths)
            })
            .collect();
        // Later bundle actions can replace the executable as the launch product.
        let mut linked_outputs = BTreeMap::new();
        for action in &plan.actions {
            if action.operation.has_linked_output()
                && let Some(output) = action.outputs.first()
            {
                linked_outputs.insert(action.owner.clone(), output.clone());
            }
        }
        Self {
            architecture,
            configuration,
            targets,
            directory,
            generated,
            includes: std::mem::take(&mut plan.includes),
            compile_definitions: std::mem::take(&mut plan.compile_definitions),
            linked_outputs,
        }
    }
}

fn project_platform(architecture: Architecture) -> &'static str {
    match architecture {
        Architecture::X64 => "x64",
        Architecture::A64 => "ARM64",
        _ => unreachable!("unsupported IDE platform"),
    }
}

#[tracing::instrument(name = "ide.render", skip_all, fields(variants = variants.len()))]
pub fn generate(
    variants: &[Variant],
    mut architectures: Vec<Architecture>,
    executable: &Path,
    arguments: &[String],
) -> Result<BTreeMap<PathBuf, String>> {
    let primary = &variants[0];
    // Some solution readers use the first declared combination as their default.
    let mut configurations = Configuration::ALL;
    configurations.sort_by_key(|configuration| *configuration != primary.configuration);
    architectures.sort_by_key(|architecture| *architecture != primary.architecture);
    let mut files = BTreeMap::new();
    let mut solution = String::from("<Solution>\n  <Configurations>\n");
    for configuration in configurations {
        writeln!(
            solution,
            "    <BuildType Name=\"{}\" />",
            configuration.name()
        )?;
    }
    for architecture in &architectures {
        writeln!(
            solution,
            "    <Platform Name=\"{}\" />",
            architecture.name()
        )?;
    }
    writeln!(solution, "  </Configurations>")?;
    let mut folders = BTreeMap::<&str, String>::new();
    let targets: BTreeSet<_> = variants
        .iter()
        .flat_map(|variant| variant.targets.keys().map(String::as_str))
        .collect();
    let selections: Vec<_> = std::iter::once(None)
        .chain(targets.into_iter().map(Some))
        .collect();
    for batch in crate::parallel_batches(&selections, 32, |batch| {
        render_projects(
            batch,
            variants,
            &architectures,
            &configurations,
            executable,
            arguments,
        )
    })? {
        files.extend(batch.files);
        for (namespace, entries) in batch.folders {
            folders.entry(namespace).or_default().push_str(&entries);
        }
    }
    for (namespace, projects) in folders {
        if namespace.is_empty() {
            solution.push_str(&projects);
        } else {
            writeln!(solution, "  <Folder Name=\"/{}/\">", escape(namespace))?;
            solution.push_str(&projects);
            writeln!(solution, "  </Folder>")?;
        }
    }
    writeln!(solution, "</Solution>")?;
    files.insert("Workspace.slnx".into(), solution);
    Ok(files)
}

#[derive(Default)]
struct ProjectFiles<'a> {
    files: BTreeMap<PathBuf, String>,
    folders: BTreeMap<&'a str, String>,
}

#[derive(Default)]
struct ProjectItem {
    link: PathBuf,
    source: bool,
    resource: bool,
    variant: Option<(&'static str, &'static str)>,
}

fn render_projects<'a>(
    selections: &[Option<&'a str>],
    variants: &[Variant],
    architectures: &[Architecture],
    configurations: &[Configuration],
    executable: &Path,
    arguments: &[String],
) -> Result<ProjectFiles<'a>> {
    let primary = &variants[0];
    let variants_by_combination = |configuration, architecture| {
        variants.iter().find(|variant| {
            variant.configuration == configuration && variant.architecture == architecture
        })
    };
    let mut output = ProjectFiles::default();
    for &selection in selections {
        let name = selection.unwrap_or("Build Workspace");
        let _project = tracing::debug_span!("ide.render_project", target = %name).entered();
        let (namespace, short_name) = name.rsplit_once('/').unwrap_or(("", name));
        let project_file = if selection.is_some() {
            alias(name).with_extension("vcxproj")
        } else {
            PathBuf::from("Workspace.vcxproj")
        };
        let guid = guid(name);
        let file_name = project_file.to_str().ok_or("invalid IDE project name")?;
        let indent = if namespace.is_empty() { "  " } else { "    " };
        let entries = output.folders.entry(namespace).or_default();
        writeln!(
            entries,
            "{indent}<Project Path=\"{file_name}\" Id=\"{guid}\">"
        )?;
        for &architecture in architectures {
            writeln!(
                entries,
                "{indent}  <Platform Solution=\"*|{}\" Project=\"{}\" />",
                architecture.name(),
                project_platform(architecture)
            )?;
        }
        if selection.is_some() {
            writeln!(entries, "{indent}  <Build Project=\"false\" />")?;
        }
        writeln!(entries, "{indent}</Project>")?;
        let mut project = format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<Project DefaultTargets=\"Build\" xmlns=\"{MSBUILD}\">\n"
        );
        writeln!(
            project,
            "  <PropertyGroup>\n    <Configuration Condition=\"'$(Configuration)' == ''\">{}</Configuration>\n    <Platform Condition=\"'$(Platform)' == ''\">{}</Platform>\n  </PropertyGroup>\n  <ItemGroup Label=\"ProjectConfigurations\">",
            primary.configuration.name(),
            project_platform(primary.architecture)
        )?;
        for configuration in configurations.iter().copied().map(Configuration::name) {
            for &architecture in architectures {
                let platform = project_platform(architecture);
                writeln!(
                    project,
                    "    <ProjectConfiguration Include=\"{configuration}|{platform}\">\n      <Configuration>{configuration}</Configuration>\n      <Platform>{platform}</Platform>\n    </ProjectConfiguration>"
                )?;
            }
        }
        writeln!(project, "  </ItemGroup>")?;
        writeln!(
            project,
            "  <PropertyGroup Label=\"Globals\">\n    <ProjectGuid>{{{guid}}}</ProjectGuid>\n    <ProjectName>{}</ProjectName>\n    <Keyword>MakeFileProj</Keyword>\n    <DisableFastUpToDateCheck>true</DisableFastUpToDateCheck>\n  </PropertyGroup>",
            escape(short_name)
        )?;
        if cfg!(windows) {
            writeln!(
                project,
                "  <Import Project=\"$(VCTargetsPath)\\Microsoft.Cpp.Default.props\" />\n  <PropertyGroup Label=\"Configuration\">\n    <ConfigurationType>Makefile</ConfigurationType>\n  </PropertyGroup>\n  <Import Project=\"$(VCTargetsPath)\\Microsoft.Cpp.props\" />"
            )?;
        }
        writeln!(project, "  <PropertyGroup>")?;
        if cfg!(windows) {
            writeln!(
                project,
                "    <TargetName>$(MSBuildProjectName)</TargetName>\n    <OutDir>$(MSBuildProjectDirectory)\\MSBuild\\$(MSBuildProjectName)\\Output\\</OutDir>\n    <IntDir>$(MSBuildProjectDirectory)\\MSBuild\\$(MSBuildProjectName)\\Intermediate\\</IntDir>"
            )?;
        }
        writeln!(project, "  </PropertyGroup>")?;
        let mut items = HashMap::<Cow<'_, Path>, ProjectItem>::new();
        for &configuration in configurations {
            for &architecture in architectures {
                let platform = project_platform(architecture);
                writeln!(
                    project,
                    "  <PropertyGroup Condition=\"'$(Configuration)|$(Platform)' == '{}|{platform}'\">",
                    configuration.name()
                )?;
                for (operation, property) in OPERATIONS {
                    let mut tokens = vec![display_path(executable)?];
                    tokens.push(operation.to_ascii_lowercase());
                    tokens.extend(arguments.iter().cloned());
                    tokens.extend([
                        "--config".into(),
                        configuration.name().into(),
                        "--arch".into(),
                        architecture.name().into(),
                    ]);
                    if let Some(target) = selection {
                        tokens.extend(["--target".into(), target.into()]);
                    }
                    let command = tokens
                        .iter()
                        .map(|token| command_argument(token))
                        .collect::<Vec<_>>()
                        .join(" ");
                    writeln!(
                        project,
                        "    <NMake{property}CommandLine>{}</NMake{property}CommandLine>",
                        escape(msbuild_literal(command))
                    )?;
                }
                if let Some(target) = selection
                    && let Some(variant) = variants_by_combination(configuration, architecture)
                    && let Some(declaration) = variant.targets.get(target)
                {
                    let directory = &variant.directory;
                    let include_dirs = variant.includes[target]
                        .iter()
                        .map(|path| display_path(&directory.join(path)).map(msbuild_literal))
                        .collect::<Result<Vec<_>>>()?;
                    let definitions: Vec<_> = variant.compile_definitions[target]
                        .iter()
                        .map(msbuild_literal)
                        .collect();
                    writeln!(
                        project,
                        "    <NMakeIncludeSearchPath>{}</NMakeIncludeSearchPath>\n    <NMakePreprocessorDefinitions>{}</NMakePreprocessorDefinitions>",
                        escape(include_dirs.join(";")),
                        escape(definitions.join(";"))
                    )?;
                    let language = if cfg!(windows) {
                        "/std:c++20"
                    } else {
                        "-std=c++20"
                    };
                    writeln!(
                        project,
                        "    <AdditionalOptions>{language}</AdditionalOptions>"
                    )?;
                    let linked_output =
                        |name: &str| variant.linked_outputs.get(name).map(PathBuf::as_path);
                    if let Some(output) = linked_output(target) {
                        let path = directory.join(output);
                        writeln!(
                            project,
                            "    <NMakeOutput>{}</NMakeOutput>",
                            escape(msbuild_literal(display_path(&path)?))
                        )?;
                        let test = declaration.test.as_ref();
                        if declaration.kind == Kind::Executable || test.is_some() {
                            let mut launch = crate::testing::launch_command(
                                linked_output,
                                directory,
                                target,
                                test,
                            )?;
                            if let Some(path) = declaration.launcher_project.as_deref() {
                                launch.arg(format!("--project-path={}", display_path(path)?));
                            }
                            write_debugger(&mut project, &launch)?;
                        }
                    }
                    for (path, is_source) in declaration
                        .sources
                        .iter()
                        .map(|p| (p, true))
                        .chain(declaration.resources.iter().map(|p| (p, false)))
                    {
                        let item =
                            items
                                .entry(Cow::Borrowed(path.as_path()))
                                .or_insert_with(|| ProjectItem {
                                    link: authored_link(declaration.origin.as_deref(), path),
                                    ..ProjectItem::default()
                                });
                        item.source |= is_source;
                        item.resource |= !is_source;
                    }
                    // Include generated translation units and configure-time inline headers as well as selected products.
                    for relative in &variant.generated[target] {
                        let path = directory.join(relative);
                        let relative = relative.strip_prefix(crate::ninja::GENERATED_DIRECTORY)?;
                        let item = items.entry(Cow::Owned(path)).or_insert_with(|| {
                            let mut components = relative.components();
                            components.next();
                            let tail = components.as_path();
                            ProjectItem {
                                link: Path::new("Generated").join(if tail.as_os_str().is_empty() {
                                    relative
                                } else {
                                    tail
                                }),
                                ..ProjectItem::default()
                            }
                        });
                        item.source = true;
                        item.variant = Some((configuration.name(), platform));
                    }
                }
                writeln!(project, "  </PropertyGroup>")?;
            }
        }
        let mut filters = format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<Project xmlns=\"{MSBUILD}\">\n  <ItemGroup>"
        );
        let directories: BTreeSet<_> = items
            .values()
            .flat_map(|item| item.link.ancestors().skip(1))
            .filter(|path| !path.as_os_str().is_empty())
            .collect();
        for directory in directories {
            writeln!(
                filters,
                "\n    <Filter Include=\"{}\" />",
                escape(msbuild_literal(filter_path(directory)?))
            )?;
        }
        writeln!(filters, "\n  </ItemGroup>")?;
        let mut groups = BTreeMap::<_, Vec<_>>::new();
        for (path, item) in items {
            groups.entry(item.variant).or_default().push((path, item));
        }
        for (variant, mut items) in groups {
            items.sort_unstable_by(|left, right| left.0.cmp(&right.0));
            let condition = variant.map_or_else(String::new, |(configuration, platform)| {
                format!(
                    " Condition=\"'$(Configuration)|$(Platform)' == '{configuration}|{platform}'\""
                )
            });
            writeln!(project, "  <ItemGroup{condition}>")?;
            writeln!(filters, "  <ItemGroup{condition}>")?;
            for (source, item) in items {
                let kind = match source.extension().and_then(|value| value.to_str()) {
                    Some("c" | "cpp" | "cxx" | "cc" | "C") if item.source => "ClCompile",
                    Some("h" | "hh" | "hpp" | "hxx" | "inl") if item.source => "ClInclude",
                    Some(ext) if crate::files::is_asset_extension(ext) => "None",
                    _ if item.resource => "None",
                    _ => "ClInclude",
                };
                let path = escape(msbuild_literal(display_path(&source)?));
                let link = &item.link;
                let linked = escape(msbuild_literal(filter_path(link)?));
                writeln!(
                    project,
                    "    <{kind} Include=\"{path}\"><Link>{linked}</Link></{kind}>"
                )?;
                if let Some(folder) = link.parent().filter(|path| !path.as_os_str().is_empty()) {
                    let filter = escape(msbuild_literal(filter_path(folder)?));
                    writeln!(
                        filters,
                        "    <{kind} Include=\"{path}\"><Filter>{filter}</Filter></{kind}>"
                    )?;
                } else {
                    writeln!(filters, "    <{kind} Include=\"{path}\" />")?;
                }
            }
            writeln!(project, "  </ItemGroup>")?;
            writeln!(filters, "  </ItemGroup>")?;
        }
        if cfg!(windows) {
            writeln!(
                project,
                "  <Import Project=\"$(VCTargetsPath)\\Microsoft.Cpp.targets\" />"
            )?;
        } else {
            for (operation, property) in OPERATIONS {
                writeln!(
                    project,
                    "  <Target Name=\"{operation}\"><Exec Command=\"$(NMake{property}CommandLine)\" /></Target>"
                )?;
            }
        }
        writeln!(project, "</Project>")?;
        writeln!(filters, "</Project>")?;
        output
            .files
            .insert(project_file.with_extension("vcxproj.filters"), filters);
        output.files.insert(project_file, project);
    }
    Ok(output)
}

fn authored_link(origin: Option<&Path>, source: &Path) -> PathBuf {
    let source = native_path(source.into());
    if let Some(origin) = origin.and_then(Path::parent)
        && let Ok(relative) = source.strip_prefix(native_path(origin.into()))
    {
        return relative.to_owned();
    }
    let relative: PathBuf = source
        .components()
        .filter_map(|part| match part {
            std::path::Component::Normal(name) => Some(name),
            _ => None,
        })
        .collect();
    Path::new("External").join(relative)
}

fn filter_path(path: &Path) -> Result<String> {
    Ok(path
        .to_str()
        .ok_or("invalid IDE filter path")?
        .replace('/', "\\"))
}

// MSBuild expands references, wildcards and item separators before passing literals to consumers.
fn msbuild_literal<'a>(value: impl Into<Cow<'a, str>>) -> Cow<'a, str> {
    let mut value = value.into();
    // Escape existing percent signs before introducing percent escapes.
    for (character, replacement) in [
        ('%', "%25"),
        ('$', "%24"),
        ('@', "%40"),
        (';', "%3B"),
        ('*', "%2A"),
        ('?', "%3F"),
    ] {
        if value.contains(character) {
            value = Cow::Owned(value.replace(character, replacement));
        }
    }
    value
}

fn write_debugger(project: &mut String, command: &Command) -> Result<()> {
    let directory = command
        .get_current_dir()
        .ok_or("missing launch directory")?;
    writeln!(
        project,
        "    <LocalDebuggerCommand>{}</LocalDebuggerCommand>\n    <LocalDebuggerWorkingDirectory>{}</LocalDebuggerWorkingDirectory>",
        escape(msbuild_literal(display_path(Path::new(
            command.get_program()
        ))?)),
        escape(msbuild_literal(display_path(directory)?))
    )?;
    let mut arguments = Vec::new();
    for argument in command.get_args() {
        let text = argument.to_str().ok_or("IDE requires UTF-8 arguments")?;
        arguments.push(command_argument(text));
    }
    if !arguments.is_empty() {
        writeln!(
            project,
            "    <LocalDebuggerCommandArguments>{}</LocalDebuggerCommandArguments>",
            escape(msbuild_literal(arguments.join(" ")))
        )?;
    }
    Ok(())
}

fn guid(value: &str) -> String {
    let hash = digest(value.as_bytes());
    format!(
        "{}-{}-{}-{}-{}",
        &hash[..8],
        &hash[8..12],
        &hash[12..16],
        &hash[16..20],
        &hash[20..32]
    )
}

fn display_path(path: &Path) -> Result<String> {
    let path = native_path(path.into())
        .into_os_string()
        .into_string()
        .map_err(|_| "IDE requires a UTF-8 path")?;
    if path.contains('\r')
        || path.contains('\n')
        || path.contains('\0')
        || (cfg!(windows) && (path.contains('%') || path.contains('!')))
    {
        return Err(format!("unsupported IDE path {path:?}").into());
    }
    Ok(path)
}
