// SPDX-License-Identifier: Apache-2.0 OR MIT

mod msbuild;
mod xcode;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::Result;
use crate::model::{Kind, TestInvocation, Workspace};
use crate::ninja::{BuildPlan, Configuration, native_path};
use crate::toolchain::{Architecture, Toolchain};

#[derive(Clone, Copy, Default, clap::ValueEnum)]
pub enum Generator {
    #[default]
    #[value(name = "msbuild")]
    MsBuild,
    Xcode,
}

pub struct Project {
    pub(crate) entry: &'static str,
    pub(crate) manifest: &'static str,
    pub(crate) files: BTreeMap<PathBuf, String>,
}

#[derive(Clone, Copy)]
pub struct Arguments<'a> {
    pub common: &'a [String],
    pub build: &'a [String],
}

impl Generator {
    pub fn validate_platform(self, platform: &str) -> Result<()> {
        if matches!(self, Self::Xcode) && platform != "Mac" {
            return Err("the Xcode generator requires a Mac target".into());
        }
        Ok(())
    }

    pub fn architectures(self, tools: &Toolchain, primary: Architecture) -> Vec<Architecture> {
        match self {
            Self::MsBuild => tools.supported_architectures(),
            Self::Xcode => vec![primary],
        }
    }

    #[tracing::instrument(name = "ide.render", skip_all, fields(variants = variants.len()))]
    pub fn generate(
        self,
        variants: &[Variant],
        architectures: Vec<Architecture>,
        executable: &Path,
        arguments: Arguments<'_>,
    ) -> Result<Project> {
        let (entry, manifest, files) = match self {
            Self::MsBuild => (
                "Workspace.slnx",
                "Workspace.slnx",
                msbuild::generate(variants, architectures, executable, arguments)?,
            ),
            Self::Xcode => (
                xcode::PROJECT,
                xcode::MANIFEST,
                xcode::generate(variants, executable, arguments)?,
            ),
        };
        Ok(Project {
            entry,
            manifest,
            files,
        })
    }
}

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
