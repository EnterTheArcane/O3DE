// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use quick_xml::Reader;
use quick_xml::events::Event;
use serde::{Deserialize, Serialize};

use crate::Result;
use crate::ninja::{Action, Operation, path_text};
use crate::toolchain::find_program;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Qt {
    pub standalone_moc: bool,
    pub ui_include_root: Option<PathBuf>,
    pub meta_objects: Vec<PathBuf>,
    pub user_interfaces: Vec<PathBuf>,
    pub resources: Vec<PathBuf>,
    #[serde(skip)]
    pub resource_inputs: BTreeMap<PathBuf, Vec<PathBuf>>,
}

impl Qt {
    pub fn is_empty(&self) -> bool {
        self.meta_objects.is_empty() && self.user_interfaces.is_empty() && self.resources.is_empty()
    }

    pub(crate) fn ui_header(&self, root: &Path, source: &Path) -> Result<PathBuf> {
        let stem = source
            .file_stem()
            .and_then(|part| part.to_str())
            .ok_or("invalid Qt UI filename")?;
        let directory = match &self.ui_include_root {
            Some(base) => root.join(
                source
                    .strip_prefix(base)
                    .map_err(|_| {
                        format!(
                            "{}: Qt UI must be under {}",
                            source.display(),
                            base.display()
                        )
                    })?
                    .parent()
                    .unwrap(),
            ),
            None => root.to_owned(),
        };
        Ok(directory.join(format!("ui_{stem}.h")))
    }

    pub fn actions(
        &self,
        owner: &str,
        root: &Path,
        includes: &[PathBuf],
        system_includes: &[PathBuf],
        definitions: &[String],
        tools_directory: Option<&Path>,
    ) -> Result<Vec<Action>> {
        let mut actions = Vec::new();
        for (operation, name, sources, prefix, suffix) in [
            (Operation::Moc, "moc", &self.meta_objects, "moc_", "cpp"),
            (Operation::Uic, "uic", &self.user_interfaces, "ui_", "h"),
            (Operation::Rcc, "rcc", &self.resources, "qrc_", "cpp"),
        ] {
            if sources.is_empty() {
                continue;
            }
            let program = match tools_directory {
                Some(directory) => {
                    directory.join(format!("{name}{}", std::env::consts::EXE_SUFFIX))
                }
                None => find_program(name)?,
            };
            for source in sources {
                let stem = source
                    .file_stem()
                    .and_then(|part| part.to_str())
                    .ok_or("invalid Qt input name")?;
                if operation == Operation::Moc
                    && !source.extension().is_some_and(|extension| {
                        extension == "h" || extension == "hpp" || extension == "hxx"
                    })
                {
                    return Err(format!(
                        "{}: Qt meta_objects currently requires a header",
                        source.display()
                    )
                    .into());
                }
                let output = if operation == Operation::Uic {
                    self.ui_header(root, source)?
                } else {
                    root.join(format!("{prefix}{stem}.{suffix}"))
                };
                let mut arguments = Vec::new();
                if operation == Operation::Moc {
                    arguments.push("--output-dep-file".into());
                    if !self.standalone_moc {
                        for path in includes.iter().chain(system_includes) {
                            arguments.push(format!("-I{}", path_text(path)?));
                        }
                        for definition in definitions {
                            arguments.push(format!("-D{definition}"));
                        }
                    }
                }
                if operation == Operation::Rcc {
                    arguments.extend(["--name".into(), stem.to_owned()]);
                }
                arguments.extend([
                    "-o".into(),
                    path_text(&output)?.into(),
                    path_text(source)?.into(),
                ]);
                let mut implicit = vec![program.clone()];
                if let Some(inputs) = self.resource_inputs.get(source) {
                    implicit.extend(inputs.iter().cloned());
                }
                actions.push(Action {
                    owner: owner.into(),
                    operation,
                    description: source.file_name().unwrap().to_string_lossy().into_owned(),
                    program: program.clone(),
                    arguments: arguments.into(),
                    outputs: vec![output],
                    inputs: vec![source.clone()],
                    implicit,
                    order_only: vec![],
                });
            }
        }
        Ok(actions)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standalone_moc_keeps_its_depfile_without_target_compile_settings() -> Result<()> {
        for standalone_moc in [false, true] {
            let qt = Qt {
                standalone_moc,
                meta_objects: vec!["Widget.h".into()],
                ..Qt::default()
            };
            let actions = qt.actions(
                "Example",
                Path::new("generated"),
                &["source".into()],
                &["headers".into()],
                &["EXAMPLE".into()],
                Some(Path::new("qt")),
            )?;
            let arguments = &actions[0].arguments;
            assert!(arguments.iter().any(|arg| arg == "--output-dep-file"));
            for flag in ["-Isource", "-Iheaders", "-DEXAMPLE"] {
                assert_eq!(
                    arguments.iter().any(|arg| arg == flag),
                    !standalone_moc,
                    "{flag}"
                );
            }
        }
        Ok(())
    }
}

pub(crate) fn wayland_directory() -> Result<PathBuf> {
    let query = Command::new(find_program("pkg-config")?)
        .args(["--variable=pkgdatadir", "wayland-protocols"])
        .output()?;
    let directory = Path::new(std::str::from_utf8(&query.stdout)?.trim());
    if !query.status.success() || !directory.is_absolute() || !directory.is_dir() {
        return Err(format!(
            "pkg-config could not locate the wayland-protocols data directory: {}",
            String::from_utf8_lossy(&query.stderr).trim()
        )
        .into());
    }
    Ok(directory.to_owned())
}

pub(crate) fn wayland_actions(
    owner: &str,
    protocols: &[PathBuf],
    output: &Path,
) -> Result<Vec<Action>> {
    let scanner = find_program("wayland-scanner")?;
    let directory = wayland_directory()?;
    let mut actions = Vec::new();
    for protocol in protocols {
        if protocol.extension() != Some("xml".as_ref()) {
            return Err(format!(
                "{owner}: expected a Wayland protocol XML file: {}",
                protocol.display()
            )
            .into());
        }
        let input = crate::packages::relative_path(protocol, &directory)?;
        if !input.is_file() {
            return Err(format!("{owner}: missing Wayland protocol {}", input.display()).into());
        }
        let stem = path_text(protocol.file_stem().unwrap().as_ref())?;
        for (mode, extension) in [("client-header", "h"), ("private-code", "c")] {
            let file = output.join(format!("{stem}-client-protocol.{extension}"));
            actions.push(Action {
                owner: owner.to_owned(),
                operation: Operation::WaylandScanner,
                description: format!("{mode} {}", protocol.display()),
                program: scanner.clone(),
                arguments: vec![
                    mode.into(),
                    path_text(&input)?.into(),
                    path_text(&file)?.into(),
                ]
                .into(),
                outputs: vec![file],
                inputs: vec![input.clone()],
                implicit: vec![scanner.clone()],
                order_only: vec![],
            });
        }
    }
    Ok(actions)
}

pub(crate) fn resource_files(path: &Path) -> Result<Vec<PathBuf>> {
    let xml = std::fs::read_to_string(path)?;
    let mut reader = Reader::from_str(&xml);
    let mut files = Vec::new();
    loop {
        match reader.read_event()? {
            Event::Start(element) if element.name().as_ref() == "file" => {
                let text = reader.read_text(element.name())?;
                let text = quick_xml::escape::unescape(text.trim())?;
                files.push(path.parent().unwrap().join(text.as_ref()));
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(files)
}
