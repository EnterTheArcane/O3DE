// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};

use super::{Action, BuildPlan, GENERATED_DIRECTORY, Operation, digest, path_text, write_changed};
use crate::Result;
use crate::toolchain::{Compiler, Family};

// Clang reports an overlay's external filename in its depfile, even for __has_include.
const PROBE: &str = "GeneratedHeaderProbe.h";

#[derive(Serialize, Deserialize)]
struct Scan {
    compiler: PathBuf,
    arguments: Vec<String>,
    object: PathBuf,
    header_order: PathBuf,
}

impl Action {
    pub(super) fn require_generated_headers(
        &mut self,
        names: &[String],
        candidates: &[PathBuf],
    ) -> Result<()> {
        for name in names {
            let path = select_generated(&self.owner, name, candidates)?;
            self.order_only.retain(|candidate| candidate != path);
            if !self.implicit.iter().any(|input| input == path) {
                self.implicit.push(path.to_owned());
            }
        }
        Ok(())
    }
}

impl BuildPlan {
    pub(super) fn track_header_membership(
        &mut self,
        owner: &str,
        intermediate: &Path,
        first: usize,
        headers: &[PathBuf],
    ) -> Result<()> {
        let mut compiles = self.actions[first..]
            .iter_mut()
            .filter(|action| {
                action.operation.is_compilation()
                    || matches!(
                        action.operation,
                        Operation::WindowsResource | Operation::Moc
                    )
            })
            .peekable();
        if compiles.peek().is_none() {
            return Ok(());
        }
        // An include lookup that failed previously (including __has_include) is absent from
        // compiler depfiles. A changed set of visible generated paths can change its result.
        let inventory = intermediate.join("GeneratedIncludes.json");
        let mut paths: Vec<_> = headers.iter().collect();
        paths.sort_unstable();
        paths.dedup();
        self.files
            .insert(inventory.clone(), serde_json::to_vec(&paths)?);
        self.artifacts
            .entry(owner.into())
            .or_default()
            .insert(inventory.clone());
        for action in compiles {
            action.implicit.push(inventory.clone());
        }
        Ok(())
    }

    pub(super) fn order_generated_headers(
        &mut self,
        executable: &Path,
        family: Family,
        compilers: [Option<Compiler>; 2],
    ) -> Result<()> {
        if family != Family::Unix
            || !compilers
                .iter()
                .any(|compiler| matches!(compiler, Some(Compiler::Clang)))
        {
            return Ok(());
        }
        let producers: HashMap<_, _> = self
            .actions
            .iter()
            .enumerate()
            .flat_map(|(index, action)| {
                action
                    .outputs
                    .iter()
                    .filter(|path| path.starts_with(GENERATED_DIRECTORY))
                    .map(move |path| (path.clone(), (index, action.operation)))
            })
            .collect();
        let mut scopes = BTreeMap::<Vec<PathBuf>, (PathBuf, PathBuf)>::new();
        let actions = std::mem::take(&mut self.actions);
        self.actions.reserve(actions.len());
        for mut action in actions {
            if eligible_for_scan(&action, family, compilers) {
                let required: HashSet<_> = action
                    .inputs
                    .iter()
                    .chain(&action.implicit)
                    .filter_map(|path| producers.get(path).map(|(producer, _)| producer))
                    .collect();
                let mut candidates = Vec::new();
                action.order_only.retain(|path| match producers.get(path) {
                    // The generator of an explicit input also produces all of its sibling outputs.
                    Some((producer, _)) if required.contains(producer) => false,
                    // The scanner can follow real includes through cheap staged copies.
                    None | Some((_, Operation::Copy)) => true,
                    Some(_) => {
                        candidates.push(path.clone());
                        false
                    }
                });
                candidates.sort_unstable();
                candidates.dedup();
                if !candidates.is_empty() {
                    let scope = match scopes.get(&candidates) {
                        Some(scope) => scope.clone(),
                        None => {
                            let scope = self.header_scan_scope(&candidates)?;
                            scopes.insert(candidates, scope.clone());
                            scope
                        }
                    };
                    self.add_header_scan(executable, &mut action, &scope.0, &scope.1)?;
                }
            }
            self.actions.push(action);
        }
        Ok(())
    }

    fn header_scan_scope(&mut self, headers: &[PathBuf]) -> Result<(PathBuf, PathBuf)> {
        let key = digest(&serde_json::to_vec(headers)?);
        let base =
            Path::new(super::INTERMEDIATE_DIRECTORY).join(format!("HeaderOrder_{}", &key[..20]));
        let overlay = base.with_extension("json");
        let probe = Path::new(super::INTERMEDIATE_DIRECTORY).join(PROBE);
        self.files.entry(probe.clone()).or_default();
        self.artifacts
            .entry(String::new())
            .or_default()
            .extend([probe.clone(), overlay.clone()]);
        let roots: Vec<_> = headers.iter().map(|path| {
            serde_json::json!({"type": "file", "name": path, "external-contents": probe})
        }).collect();
        self.files.insert(
            overlay.clone(),
            // A case-insensitive probe also covers case-insensitive mounts on Unix hosts.
            // A false positive only selects conservative ordering.
            serde_json::to_vec(
                &serde_json::json!({"version": 0, "case-sensitive": false, "roots": roots}),
            )?,
        );
        self.header_orders.insert(base.clone(), headers.to_owned());
        Ok((overlay, base))
    }

    fn add_header_scan(
        &mut self,
        executable: &Path,
        action: &mut Action,
        overlay: &Path,
        order: &Path,
    ) -> Result<()> {
        let object = action
            .outputs
            .first()
            .ok_or_else(|| format!("{}: compile action has no output", action.owner))?;
        let dyndep = object.with_added_extension("dd");
        let manifest = dyndep.with_extension("Scan.json");
        let mut arguments: Vec<_> = action.arguments.iter().cloned().collect();
        // The driver emits these before user options. Remove its object and depfile destinations.
        for option in ["-o", "-MF"] {
            let index = arguments
                .iter()
                .position(|flag| flag == option)
                .ok_or_else(|| {
                    format!("{}: missing {option} in compile command", object.display())
                })?;
            arguments.drain(index..index + 2);
        }
        arguments.retain(|flag| !matches!(flag.as_str(), "-c" | "-MD"));
        arguments.extend([
            "-M".into(),
            "-MF".into(),
            path_text(&dyndep.with_added_extension("d"))?.into(),
            "-MQ".into(),
            path_text(&dyndep)?.into(),
            "-ivfsoverlay".into(),
            path_text(overlay)?.into(),
        ]);
        let scan = Scan {
            compiler: action.program.clone(),
            arguments,
            object: object.clone(),
            header_order: order.to_owned(),
        };
        self.files
            .insert(manifest.clone(), serde_json::to_vec(&scan)?);
        self.artifacts
            .entry(action.owner.clone())
            .or_default()
            .insert(manifest.clone());
        let mut implicit: Vec<_> = action
            .implicit
            .iter()
            .filter(|path| !path.is_absolute())
            .cloned()
            .collect();
        implicit.extend([
            manifest.clone(),
            overlay.to_owned(),
            Path::new(super::INTERMEDIATE_DIRECTORY).join(PROBE),
            executable.to_owned(),
        ]);
        self.actions.push(Action {
            owner: action.owner.clone(),
            operation: Operation::Scan,
            description: action.description.clone(),
            program: executable.to_owned(),
            arguments: vec!["internal-scan".into(), path_text(&manifest)?.into()].into(),
            // Existing external source files enter the scan depfile. Generated source files must
            // have a static producer path the first time the scanner opens them.
            outputs: vec![dyndep.clone()],
            inputs: action
                .inputs
                .iter()
                .filter(|path| path.is_relative())
                .cloned()
                .collect(),
            implicit,
            order_only: action.order_only.clone(),
        });
        self.dyndeps.insert(object.clone(), dyndep);
        Ok(())
    }
}

fn eligible_for_scan(action: &Action, family: Family, compilers: [Option<Compiler>; 2]) -> bool {
    !action.order_only.is_empty()
        && family == Family::Unix
        && matches!(
            action.operation,
            Operation::C | Operation::Cxx | Operation::ObjectiveC | Operation::ObjectiveCxx
        )
        && matches!(
            compilers[usize::from(action.operation.is_cpp())],
            Some(Compiler::Clang)
        )
        && !action.arguments.iter().any(|arg| {
            // Keep precompiled state, external driver configuration, and options with
            // secondary output files on the conservative path.
            arg.ends_with("-header")
                || [
                    "-include-pch",
                    "-fmodule",
                    "-ivfsoverlay",
                    "-Xclang",
                    "-Xpreprocessor",
                    "-Wp,",
                    "--config",
                    "-MJ",
                    "-save-temps",
                    "-serialize-diagnostics",
                    "@",
                ]
                .iter()
                .any(|option| arg.starts_with(option))
        })
}

fn select_generated<'a>(owner: &str, name: &str, candidates: &'a [PathBuf]) -> Result<&'a Path> {
    let name = Path::new(name);
    super::validate_owned(name)?;
    let mut found = candidates.iter().filter(|path| path.ends_with(name));
    let first = found.next().ok_or_else(|| {
        format!(
            "{owner}: no visible generated header matches {}",
            name.display()
        )
    })?;
    if let Some(other) = found.find(|path| *path != first) {
        return Err(format!(
            "{owner}: {} matches both {} and {}",
            name.display(),
            first.display(),
            other.display()
        )
        .into());
    }
    Ok(first)
}

pub fn scan_generated_headers(manifest: &Path) -> Result<()> {
    let scan: Scan = serde_json::from_slice(&fs::read(manifest)?)?;
    let dyndep = scan.object.with_added_extension("dd");
    let depfile = dyndep.with_added_extension("d");
    let conservative = scan.object.is_file() && materialized_headers(&scan.header_order)?;
    let used = if !conservative && preprocess(&scan, &dyndep)? {
        super::depfile::inputs(&fs::read(&depfile)?).map_or(true, |inputs| {
            inputs.iter().any(|path| {
                path.rsplit(|byte| matches!(byte, b'/' | b'\\')).next() == Some(PROBE.as_bytes())
            })
        })
    } else {
        // An unopened generated header may define a macro needed by later directives.
        // Also use ordering once every candidate has materialized on an incremental build.
        // Subsequent source edits only need the ordinary compiler depfile.
        let target = path_text(&dyndep)?
            .replace('\\', "/")
            .replace('$', "$$")
            .replace(' ', "\\ ")
            .replace('#', "\\#");
        fs::write(&depfile, format!("{target}:\n"))?;
        true
    };
    let mut line = format!(
        "ninja_dyndep_version = 1\nbuild {}: dyndep",
        super::emit::tokens(&[scan.object])?[0]
    );
    if used {
        line.push_str(" | ");
        line.push_str(&super::emit::tokens(&[scan.header_order])?[0]);
    }
    line.push('\n');
    write_changed(&dyndep, line.as_bytes())
}

fn materialized_headers(order: &Path) -> Result<bool> {
    #[derive(Deserialize)]
    struct Files {
        roots: Vec<Entry>,
    }
    #[derive(Deserialize)]
    struct Entry {
        name: PathBuf,
    }
    let files: Files = serde_json::from_reader(fs::File::open(order.with_extension("json"))?)?;
    Ok(files.roots.iter().all(|entry| entry.name.is_file()))
}

fn preprocess(scan: &Scan, dyndep: &Path) -> Result<bool> {
    let mut response = tempfile::NamedTempFile::new_in(dyndep.parent().unwrap())?;
    response.write_all(
        super::execution::response_arguments(scan.arguments.iter(), Family::Unix)?.as_bytes(),
    )?;
    let mut argument = std::ffi::OsString::from("@");
    argument.push(response.path());
    Ok(Command::new(&scan.compiler)
        .arg(argument)
        .output()?
        .status
        .success())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_header_uses_an_unambiguous_visible_suffix() {
        let files = [
            PathBuf::from("Generated/a/x.h"),
            PathBuf::from("Generated/b/x.h"),
        ];
        assert_eq!(
            select_generated("Example", "a/x.h", &files).unwrap(),
            files[0]
        );
        assert!(select_generated("Example", "x.h", &files).is_err());
        assert!(select_generated("Example", "y.h", &files).is_err());
    }
}
