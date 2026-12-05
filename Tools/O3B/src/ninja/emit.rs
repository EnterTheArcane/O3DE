// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use ninja_writer::{
    BuildVariables, Ninja, PoolRef, RuleRef, RuleVariables, Variables, build::Build, escape,
    escape_build, rule::Rule,
};

use super::{Action, BuildPlan, JobPools, Operation, alias, check_text, digest, path_text};
use crate::Result;
use crate::ispc;
use crate::toolchain::Family;

impl BuildPlan {
    #[tracing::instrument(name = "ninja.emit", skip_all, fields(actions = self.actions.len()))]
    pub fn emit(&self, family: Family, pools: JobPools) -> Result<String> {
        let ninja = Ninja::new();
        let rules = Rules::declare(&ninja, family, pools, self.archive_helper.as_deref())?;
        let compiler_launcher = self
            .compiler_launcher
            .as_deref()
            .map(|path| -> Result<_> {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                Ok(CompilerLauncher {
                    input: token(path)?,
                    command: command_argument(path_text(path)?),
                    cache: matches!(
                        name.to_ascii_lowercase().as_str(),
                        "ccache" | "ccache.exe" | "sccache" | "sccache.exe"
                    ),
                })
            })
            .transpose()?;
        for (order, headers) in &self.header_orders {
            ninja
                .phony(tokens(std::slice::from_ref(order))?)
                .with_order_only(tokens(headers)?);
        }
        let mut manifest = ninja.to_string();
        let mut has_builds = !self.header_orders.is_empty();
        // Format detached edges so their arguments do not accumulate beside the manifest.
        for action in &self.actions {
            let output = action.outputs.first().ok_or_else(|| {
                format!(
                    "{}: action {} has no output",
                    action.owner, action.description
                )
            })?;
            rules.emit_action(
                &mut manifest,
                action,
                self.dyndeps.get(output),
                compiler_launcher.as_ref(),
                !has_builds,
            )?;
            has_builds = true;
        }
        let targets = Ninja::new();
        let mut defaults = Vec::with_capacity(self.targets.len());
        for (name, paths) in &self.targets {
            let target = alias(name);
            targets
                .phony(tokens(std::slice::from_ref(&target))?)
                .with(tokens(paths)?);
            defaults.push(target);
        }
        if !defaults.is_empty() {
            targets.defaults(tokens(&defaults)?);
            let targets = targets.to_string();
            manifest.push_str(if has_builds {
                targets.trim_start_matches('\n')
            } else {
                &targets
            });
        }
        Ok(manifest)
    }
}

struct CompilerLauncher {
    input: String,
    command: String,
    cache: bool,
}

struct Rules {
    family: Family,
    compile_pool: Option<PoolRef>,
    link_pool: Option<PoolRef>,
    compile: RuleRef,
    run: RuleRef,
    fresh_archive: Option<RuleRef>,
    elf_shared_link: Option<RuleRef>,
    unicode_compile: RuleRef,
    unicode_run: RuleRef,
    copy: RuleRef,
    tracked: RuleRef,
    ispc: RuleRef,
}

impl Rules {
    fn declare(
        ninja: &Ninja,
        family: Family,
        pools: JobPools,
        archive_helper: Option<&Path>,
    ) -> Result<Self> {
        for depth in [pools.compile, pools.link].into_iter().flatten() {
            i32::try_from(depth.get())
                .map_err(|_| format!("Ninja pool depth {depth} exceeds {}", i32::MAX))?;
        }
        ninja.comment("Generated build graph. Regenerate from the build definitions.");
        ninja.variable("ninja_required_version", "1.10");
        let compile_pool = pools
            .compile
            .map(|depth| ninja.pool("Compile", depth.get()));
        let link_pool = pools.link.map(|depth| ninja.pool("Link", depth.get()));
        let rule = |name, command| ninja.rule(name, command).description("$description");
        let response_rule = |name, command| rule(name, command).rspfile("$response", "$arguments");
        let compile = response_rule("compile", "$program @$response");
        let compile = if family == Family::Msvc {
            compile.deps_msvc()
        } else {
            compile.deps_gcc().depfile("$out.d")
        };
        let run = response_rule("run", "$program @$response");
        let fresh_archive = if let Some(helper) = archive_helper {
            ninja.variable(
                "archive_helper",
                escape_dollars(command_argument(path_text(helper)?)),
            );
            Some(response_rule(
                "fresh_archive",
                "$archive_helper internal-archive $program $archive_output \"$response\"",
            ))
        } else {
            None
        };
        let elf_shared_link = (cfg!(target_os = "linux") && family == Family::Unix).then(|| {
            // Preserve the SONAME and linker-created permissions. Only publish a complete ELF.
            response_rule(
                "elf_shared_link",
                concat!(
                    "dir=$$(mktemp -d -- \"$$(dirname -- $out)/.Link_XXXXXX\") && ",
                    "trap 'rm -f -- \"$$dir/product\"; rmdir -- \"$$dir\"' EXIT && ",
                    "$program @$response -o \"$$dir/product\" && mv -fT -- \"$$dir/product\" $out",
                ),
            )
        });
        let unicode_compile = rule("compile_unicode", "$program @$response").deps_msvc();
        let unicode_run = rule("run_unicode", "$program @$response");
        let copy = rule("copy", "$program $arguments").restat();
        let tracked = rule("tracked", "$program $arguments")
            .depfile("$depfile")
            .deps_gcc()
            .restat();
        let ispc = rule("ispc", "$program $arguments")
            .depfile("$depfile")
            .deps_gcc();

        Ok(Self {
            family,
            compile_pool,
            link_pool,
            compile,
            run,
            fresh_archive,
            elf_shared_link,
            unicode_compile,
            unicode_run,
            copy,
            tracked,
            ispc,
        })
    }

    fn pool(&self, edge: Build, operation: Operation) -> Build {
        let pool = match operation {
            Operation::Link | Operation::Archive => &self.link_pool,
            Operation::WindowsResource | Operation::Scan => &self.compile_pool,
            operation if operation.is_compilation() => &self.compile_pool,
            _ => return edge,
        };
        match pool {
            Some(pool) => edge.pool(pool),
            None => edge,
        }
    }

    fn rule(&self, action: &Action, unicode: bool) -> &RuleRef {
        match action.operation {
            Operation::C | Operation::Cxx if unicode => &self.unicode_compile,
            Operation::C
            | Operation::Cxx
            | Operation::ObjectiveC
            | Operation::ObjectiveCxx
            | Operation::Assembly => &self.compile,
            Operation::Archive | Operation::Link if unicode => &self.unicode_run,
            Operation::Archive => self.fresh_archive.as_ref().unwrap_or(&self.run),
            Operation::Link
                if action.outputs.len() == 1
                    && action.arguments.iter().any(|arg| arg == "-shared") =>
            {
                self.elf_shared_link.as_ref().unwrap_or(&self.run)
            }
            Operation::Link => &self.run,
            Operation::Moc | Operation::Scan | Operation::AutoGen => &self.tracked,
            Operation::Ispc => &self.ispc,
            Operation::Copy
            | Operation::PrebuiltArchive
            | Operation::PrebuiltModule
            | Operation::Runpath
            | Operation::WindowsResource
            | Operation::Python
            | Operation::Rcc
            | Operation::Uic
            | Operation::WaylandScanner
            | Operation::Actool
            | Operation::Sign
            | Operation::Bundle => &self.copy,
        }
    }

    fn emit_action(
        &self,
        manifest: &mut String,
        action: &Action,
        dyndep: Option<&PathBuf>,
        compiler_launcher: Option<&CompilerLauncher>,
        separate: bool,
    ) -> Result<()> {
        if action.operation == Operation::Archive
            && self.family == Family::Unix
            && self.fresh_archive.is_none()
        {
            return self.emit_unix_archive(manifest, action, dyndep);
        }
        let unicode = unicode_response(action, self.family)?;
        let rule = self.rule(action, unicode.is_some());
        let program = command_argument(path_text(&action.program)?);
        let launcher = compiler_launcher.filter(|launcher| {
            matches!(
                action.operation,
                Operation::C | Operation::Cxx | Operation::ObjectiveC | Operation::ObjectiveCxx
            ) && (!launcher.cache
                // A cache can replay stale objects when the contents of a referenced PCH change.
                || !action.outputs.iter().chain(&action.implicit).any(|path| {
                    matches!(path.extension().and_then(std::ffi::OsStr::to_str), Some("pch" | "gch"))
                }))
        });
        let program = match launcher {
            Some(launcher) => format!("{} {program}", launcher.command),
            None => program,
        };
        let edge = self
            .build_edge(
                rule,
                action,
                dyndep,
                launcher.map(|launcher| launcher.input.as_str()),
            )?
            .variable("description", description(action)?)
            .variable("program", escape_dollars(program));
        let edge = self.bind_arguments(edge, action, unicode.as_deref())?;
        if separate {
            manifest.push('\n');
        }
        write!(manifest, "{edge}")?;
        Ok(())
    }

    fn build_edge(
        &self,
        rule: &Rule,
        action: &Action,
        dyndep: Option<&PathBuf>,
        launcher: Option<&str>,
    ) -> Result<Build> {
        let mut order = tokens(&action.order_only)?;
        let mut implicit = tokens(&action.implicit)?;
        if let Some(launcher) = launcher {
            implicit.push(launcher.to_owned());
        }
        let mut edge = self
            .pool(Build::new(rule, tokens(&action.outputs)?), action.operation)
            .with(tokens(&action.inputs)?)
            .with_implicit(implicit);
        if let Some(file) = dyndep {
            edge = edge.variable("dyndep", escape_dollars(path_text(file)?.to_owned()));
            if !action.order_only.contains(file) {
                order.extend(tokens(std::slice::from_ref(file))?);
            }
        }
        Ok(edge.with_order_only(order))
    }

    fn bind_arguments(
        &self,
        mut edge: Build,
        action: &Action,
        unicode: Option<&Path>,
    ) -> Result<Build> {
        let arguments = if action.operation == Operation::Archive && self.fresh_archive.is_some() {
            edge = edge.variable(
                "archive_output",
                escape_dollars(command_argument(path_text(&action.outputs[0])?)),
            );
            joined_arguments(action.arguments.iter().skip(2), write_windows_argument)?
        } else {
            arguments(action, self.family)?
        };
        edge = edge.variable("arguments", escape_dollars(arguments));
        if self.family == Family::Msvc
            && action.operation == Operation::Link
            && action.outputs.len() > 1
        {
            // MSVC can keep the existing import library when the exports are unchanged.
            edge = edge.variable("restat", "1");
        }
        if matches!(
            action.operation,
            Operation::Moc | Operation::Scan | Operation::AutoGen
        ) {
            edge = edge.variable(
                "depfile",
                escape_dollars(path_text(&action.outputs[0].with_added_extension("d"))?.to_owned()),
            );
        } else if action.operation == Operation::Ispc {
            edge = edge.variable(
                "depfile",
                path_text(&ispc::depfile(&action.outputs[0]))?.to_owned(),
            );
        } else if let Some(response) = unicode {
            edge = edge.variable("response", path_text(response)?);
        } else if action.operation.uses_response_file() {
            edge = edge.variable(
                "response",
                format!("{}.rsp", path_text(&action.outputs[0])?),
            );
        }

        Ok(edge)
    }

    fn emit_unix_archive(
        &self,
        manifest: &mut String,
        action: &Action,
        dyndep: Option<&PathBuf>,
    ) -> Result<()> {
        let output = path_text(&action.outputs[0])?;
        let rule = Rule::new(format!("archive_{}", digest(output.as_bytes())), "$command")
            .description("$description");
        let mut command = String::from("rm -f -- ");
        write_unix_argument(&mut command, output);
        command.push_str(" && ");
        write_unix_argument(&mut command, path_text(&action.program)?);
        for argument in action.arguments.iter() {
            command.push(' ');
            write_unix_argument(&mut command, argument);
        }
        let edge = self
            .build_edge(&rule, action, dyndep, None)?
            .variable("command", escape(&command).into_owned())
            .variable("description", description(action)?);
        write!(manifest, "\n{rule}\n{edge}")?;
        Ok(())
    }
}

fn escape_dollars(value: String) -> String {
    if value.contains('$') {
        value.replace('$', "$$")
    } else {
        value
    }
}

pub(super) fn unicode_response(action: &Action, family: Family) -> Result<Option<PathBuf>> {
    if family == Family::Msvc
        && action.operation.uses_response_file()
        && action.arguments.iter().any(|arg| !arg.is_ascii())
    {
        return Ok(Some(PathBuf::from(format!(
            "{}.utf16.rsp",
            path_text(&action.outputs[0])?
        ))));
    }
    Ok(None)
}

fn description(action: &Action) -> Result<String> {
    let description = format!(
        "{:<8}  {}  {}",
        action.operation.label(),
        action.owner,
        action.description
    );
    check_text(&description)?;
    Ok(escape_dollars(description))
}

pub(super) fn arguments(action: &Action, family: Family) -> Result<String> {
    match (action.operation.uses_response_file(), family) {
        (true, Family::Unix) => {
            joined_arguments(action.arguments.iter(), write_unix_response_argument)
        }
        (false, _) if !cfg!(windows) => {
            joined_arguments(action.arguments.iter(), write_unix_argument)
        }
        _ => joined_arguments(action.arguments.iter(), write_windows_argument),
    }
}

pub(super) fn unix_response_arguments(arguments: &[String]) -> Result<String> {
    joined_arguments(arguments.iter(), write_unix_response_argument)
}

fn joined_arguments<'a>(
    arguments: impl Iterator<Item = &'a String> + Clone,
    quote: impl Fn(&mut String, &str),
) -> Result<String> {
    let capacity = arguments.clone().map(|arg| arg.len() + 3).sum();
    let mut result = String::with_capacity(capacity);
    for argument in arguments {
        check_text(argument)?;
        if !result.is_empty() {
            result.push(' ');
        }
        quote(&mut result, argument);
    }
    Ok(result)
}

pub(crate) fn command_argument(value: &str) -> String {
    let mut output = String::with_capacity(value.len() + 2);
    if cfg!(windows) {
        write_windows_argument(&mut output, value);
    } else {
        write_unix_argument(&mut output, value);
    }
    output
}

fn write_unix_argument(output: &mut String, mut value: &str) {
    output.push('\'');
    while let Some((before, after)) = value.split_once('\'') {
        output.push_str(before);
        output.push_str("'\\''");
        value = after;
    }
    output.push_str(value);
    output.push('\'');
}

fn write_unix_response_argument(output: &mut String, mut value: &str) {
    output.push('"');
    while let Some(index) = value.find(['\\', '"']) {
        output.push_str(&value[..index]);
        output.push('\\');
        output.push(char::from(value.as_bytes()[index]));
        value = &value[index + 1..];
    }
    output.push_str(value);
    output.push('"');
}

fn write_windows_argument(output: &mut String, mut value: &str) {
    output.push('"');
    // Only backslashes immediately before an embedded or closing quote need doubling.
    while let Some((before, after)) = value.split_once('"') {
        output.push_str(before);
        let backslashes = before.len() - before.trim_end_matches('\\').len();
        output.extend(std::iter::repeat_n('\\', backslashes + 1));
        output.push('"');
        value = after;
    }
    output.push_str(value);
    if value.ends_with('\\') {
        output.extend(std::iter::repeat_n(
            '\\',
            value.len() - value.trim_end_matches('\\').len(),
        ));
    }
    output.push('"');
}

#[test]
fn ninja_paths_and_windows_arguments_preserve_special_characters() -> Result<()> {
    for value in ["", "a", "C:/café.cpp", "a:b:c", "two words", "a$ b:c"] {
        assert_eq!(tokens(&[value.into()])?, [escape_build(value).as_ref()]);
    }
    for invalid in ["line\nbreak", "a|b"] {
        assert!(tokens(&[invalid.into()]).is_err());
    }
    for (value, expected) in [
        ("", "\"\""),
        (r"C:\two words\café\", r#""C:\two words\café\\""#),
        (r#"x\"y"#, r#""x\\\"y""#),
        (r#""""#, r#""\"\"""#),
        (r#"/DTITLE="day""#, r#""/DTITLE=\"day\"""#),
    ] {
        let mut quoted = String::new();
        write_windows_argument(&mut quoted, value);
        assert_eq!(quoted, expected);
    }
    Ok(())
}

pub(super) fn tokens(paths: &[PathBuf]) -> Result<Vec<String>> {
    paths.iter().map(|path| token(path)).collect()
}

fn token(path: &Path) -> Result<String> {
    let text = path_text(path)?;
    if text.contains('|') {
        return Err(format!("Ninja path contains a pipe: {text}").into());
    }
    // Most build paths only need a Windows drive colon escaped.
    if text.contains('$') || text.contains(' ') {
        Ok(escape_build(text).into_owned())
    } else {
        Ok(text.replace(':', "$:"))
    }
}

#[test]
fn unix_shell_and_response_files_use_their_own_quoting() -> Result<()> {
    let values = ["", "a b", r#"don't \"quote\$cafe"#].map(String::from);
    assert_eq!(
        joined_arguments(values.iter(), write_unix_argument)?,
        r#"'' 'a b' 'don'\''t \"quote\$cafe'"#
    );
    assert_eq!(
        joined_arguments(values.iter(), write_unix_response_argument)?,
        r#""" "a b" "don't \\\"quote\\$cafe""#
    );
    Ok(())
}
