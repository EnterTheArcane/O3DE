// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::{CompileDefinition, Optimization, PrecompiledHeader, definition_arguments};
use crate::Result;
use crate::autogen::{AutoGen, AutogenFamily};
use crate::files::FileSelection;
use crate::generators::Qt;
use crate::ispc::Ispc;

#[derive(Clone, Debug, Default)]
pub struct ResolvedSources {
    pub cxx: Vec<PathBuf>,
    pub options: BTreeMap<PathBuf, SourceOptions>,
    pub ispc: BTreeMap<PathBuf, Ispc>,
    pub autogen: Vec<(AutogenFamily, AutoGen)>,
    pub qt: Vec<Qt>,
    pub wayland: Vec<PathBuf>,
    pub windows_resources: BTreeMap<PathBuf, BTreeSet<PathBuf>>,
    pub staged: Vec<PathBuf>,
    pub python: Vec<crate::python::PythonScript>,
}

impl ResolvedSources {
    pub(crate) fn code_files(&self) -> impl Iterator<Item = &PathBuf> {
        self.cxx
            .iter()
            .chain(self.windows_resources.keys())
            .chain(self.ispc.keys())
            .chain(&self.staged)
            .chain(self.qt.iter().flat_map(|qt| &qt.meta_objects))
    }

    /// Inputs owned by the package. Wayland protocol names resolve against the host SDK.
    pub(crate) fn supporting_files(&self) -> impl Iterator<Item = &PathBuf> {
        self.qt
            .iter()
            .flat_map(|qt| {
                qt.user_interfaces
                    .iter()
                    .chain(&qt.resources)
                    .chain(qt.resource_inputs.values().flatten())
            })
            .chain(self.windows_resources.values().flatten())
            .chain(self.autogen.iter().flat_map(|(_, group)| &group.inputs))
            .chain(self.python.iter().flat_map(|script| script.files()))
    }

    pub(crate) fn add(
        &mut self,
        kind: SourceKind,
        paths: Vec<PathBuf>,
        select_inputs: impl FnOnce(&[FileSelection]) -> Result<Vec<PathBuf>>,
    ) -> Result<()> {
        match kind {
            SourceKind::Cxx(settings) => {
                if settings.changes_compilation()
                    || settings.unity.is_some()
                    || !settings.generated_dependencies.is_empty()
                {
                    for path in &paths {
                        self.options
                            .entry(path.clone())
                            .or_default()
                            .merge(&settings);
                    }
                }
                self.cxx.extend(paths);
            }
            SourceKind::Ispc(settings) => {
                for path in paths {
                    if !crate::ispc::is_source(&path) {
                        return Err(format!(
                            "IspcSources requires a .ispc input: {}",
                            path.display()
                        )
                        .into());
                    }
                    self.ispc.entry(path).or_default().merge(&settings);
                }
            }
            SourceKind::AutoPackets(generation) => {
                self.add_autogen(AutogenFamily::AutoPackets, generation, paths)
            }
            SourceKind::AutoComponents(generation) => {
                self.add_autogen(AutogenFamily::AutoComponents, generation, paths)
            }
            SourceKind::ScriptCanvas(generation) => {
                self.add_autogen(AutogenFamily::ScriptCanvas, generation, paths)
            }
            SourceKind::QtMetaObjects { standalone_moc } => self.qt.push(Qt {
                meta_objects: paths,
                standalone_moc,
                ..Default::default()
            }),
            SourceKind::QtUserInterfaces { ui_include_root } => self.qt.push(Qt {
                user_interfaces: paths,
                ui_include_root,
                ..Default::default()
            }),
            SourceKind::QtResources => self.qt.push(Qt {
                resources: paths,
                ..Default::default()
            }),
            SourceKind::Staged => self.staged.extend(paths),
            SourceKind::Wayland => self.wayland.extend(paths),
            SourceKind::WindowsResource { inputs } => {
                let inputs = select_inputs(&inputs)?;
                for script in paths {
                    if script
                        .extension()
                        .is_none_or(|ext| !ext.eq_ignore_ascii_case("rc"))
                    {
                        return Err(format!(
                            "WindowsResourceSources requires a .rc script: {}",
                            script.display()
                        )
                        .into());
                    }
                    self.windows_resources
                        .entry(script)
                        .or_default()
                        .extend(inputs.iter().cloned());
                }
            }
            SourceKind::Python(mut script) => {
                script.input_files = paths;
                self.python.push(script);
            }
        }
        Ok(())
    }

    fn add_autogen(&mut self, family: AutogenFamily, mut generation: AutoGen, paths: Vec<PathBuf>) {
        generation.inputs = paths;
        self.autogen.push((family, generation));
    }

    pub(crate) fn merge(&mut self, overlay: Self) {
        self.cxx.extend(overlay.cxx);
        for (path, options) in overlay.options {
            self.options.entry(path).or_default().merge(&options);
        }
        for (path, settings) in overlay.ispc {
            self.ispc.entry(path).or_default().merge(&settings);
        }
        self.staged.extend(overlay.staged);
        self.wayland.extend(overlay.wayland);
        for (script, inputs) in overlay.windows_resources {
            self.windows_resources
                .entry(script)
                .or_default()
                .extend(inputs);
        }
        self.python.extend(overlay.python);
        self.qt.extend(overlay.qt);
        self.qt.retain(|qt| !qt.is_empty());
        self.autogen.extend(overlay.autogen);
    }

    pub(crate) fn deduplicate(&mut self) {
        let mut seen = std::collections::HashSet::new();
        self.staged.retain(|path| seen.insert(path.clone()));
        self.cxx
            .retain(|path| !self.windows_resources.contains_key(path) && seen.insert(path.clone()));
        seen.clear();
        self.wayland.retain(|path| seen.insert(path.clone()));
        // For a repeated generator input the last declaration supplies its settings.
        let mut qt_inputs: [std::collections::HashSet<PathBuf>; 3] = Default::default();
        for qt in self.qt.iter_mut().rev() {
            for (paths, seen) in [
                &mut qt.meta_objects,
                &mut qt.user_interfaces,
                &mut qt.resources,
            ]
            .into_iter()
            .zip(&mut qt_inputs)
            {
                paths.retain(|path| seen.insert(path.clone()));
            }
        }
        self.qt.retain(|qt| !qt.is_empty());
        let mut xml = std::collections::HashSet::new();
        for (family, generation) in self.autogen.iter_mut().rev() {
            generation
                .inputs
                .retain(|path| xml.insert((*family, path.clone())));
        }
        // One registration table covers components generated with the same source and template roots.
        let groups = std::mem::take(&mut self.autogen);
        for (family, mut group) in groups {
            if let Some((_, existing)) = self.autogen.iter_mut().find(|(kind, existing)| {
                *kind == family
                    && existing.package == group.package
                    && existing.template_directory == group.template_directory
                    && existing.dispatcher == group.dispatcher
            }) {
                existing.inputs.append(&mut group.inputs);
            } else {
                self.autogen.push((family, group));
            }
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Sources {
    #[serde(default)]
    pub files: Vec<FileSelection>,
    #[serde(flatten)]
    pub processing: SourceKind,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SourceKind {
    Cxx(SourceOptions),
    Ispc(Ispc),
    AutoPackets(AutoGen),
    AutoComponents(AutoGen),
    ScriptCanvas(AutoGen),
    QtMetaObjects { standalone_moc: bool },
    QtUserInterfaces { ui_include_root: Option<PathBuf> },
    QtResources,
    Wayland,
    WindowsResource { inputs: Vec<FileSelection> },
    Staged,
    Python(crate::python::PythonScript),
}

impl Sources {
    pub(crate) fn cxx_options(&self) -> Option<&SourceOptions> {
        match &self.processing {
            SourceKind::Cxx(options) => Some(options),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub enum SourceLanguage {
    C,
    Cxx,
    ObjectiveC,
    ObjectiveCxx,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct SourceOptions {
    pub generated_dependencies: Vec<String>,
    pub compile_definitions: Vec<CompileDefinition>,
    pub compile_options: Vec<String>,
    pub includes: Vec<PathBuf>,
    pub system_include_directories: Vec<PathBuf>,
    pub optimization: Option<Optimization>,
    pub warnings_disabled: Option<bool>,
    pub language: Option<SourceLanguage>,
    pub unity: Option<bool>,
    pub precompiled_header: PrecompiledHeader,
}

impl SourceOptions {
    pub(crate) fn definitions(&self, inherited: &[String]) -> Result<Vec<String>> {
        let mut definitions: Vec<_> = inherited
            .iter()
            .filter(|definition| {
                let name = definition.split('=').next().unwrap();
                !self
                    .compile_definitions
                    .iter()
                    .any(|item| item.name() == name)
            })
            .cloned()
            .collect();
        definitions.extend(definition_arguments(&self.compile_definitions)?);
        Ok(definitions)
    }

    pub(crate) fn merge(&mut self, group: &Self) {
        self.generated_dependencies
            .extend_from_slice(&group.generated_dependencies);
        for definition in &group.compile_definitions {
            if let Some(previous) = self
                .compile_definitions
                .iter_mut()
                .find(|item| item.name() == definition.name())
            {
                *previous = definition.clone();
            } else {
                self.compile_definitions.push(definition.clone());
            }
        }
        self.compile_options
            .extend(group.compile_options.iter().cloned());
        self.includes.extend(group.includes.iter().cloned());
        self.system_include_directories
            .extend(group.system_include_directories.iter().cloned());
        self.optimization = group.optimization.or(self.optimization);
        self.warnings_disabled = group.warnings_disabled.or(self.warnings_disabled);
        self.language = group.language.or(self.language);
        self.unity = group.unity.or(self.unity);
        self.precompiled_header.merge(&group.precompiled_header);
    }

    pub(crate) fn changes_compilation(&self) -> bool {
        !self.compile_definitions.is_empty()
            || !self.compile_options.is_empty()
            || !self.includes.is_empty()
            || !self.system_include_directories.is_empty()
            || self.optimization.is_some()
            || self.warnings_disabled.is_some()
            || self.language.is_some()
            || self.precompiled_header.file.is_some()
            || self.precompiled_header.disabled.is_some()
    }
}
