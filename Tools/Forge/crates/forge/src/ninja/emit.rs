// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use ninja_writer::{
    BuildVariables, Ninja, PoolRef, RuleRef, RuleVariables, Variables, build::Build, escape,
    escape_build, rule::Rule,
};

use super::execution::{
    CompilerLauncher, DependencyDiscovery, JobClass, joined_arguments, response_arguments,
    write_windows_argument,
};
use super::{Action, BuildPlan, JobPools, Operation, alias, check_text, digest, path_text};
use crate::Result;
use crate::toolchain::Family;

impl BuildPlan {
    #[tracing::instrument(name = "ninja.emit", skip_all, fields(actions = self.actions.len()))]
    pub fn emit(&self, family: Family, pools: JobPools) -> Result<String> {
        let ninja = Ninja::new();
        let rules = Rules::declare(&ninja, family, pools, self.archive_helper.as_deref())?;
        let compiler_launcher = self
            .compiler_launcher
            .as_ref()
            .map(|launcher| -> Result<_> {
                Ok(LauncherBinding {
                    launcher,
                    input: token(&launcher.path)?,
                    command: command_argument(path_text(&launcher.path)?),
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

struct LauncherBinding<'a> {
    launcher: &'a CompilerLauncher,
    input: String,
    command: String,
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
        let compile =
            if Operation::C.dependency_discovery(family) == DependencyDiscovery::MsvcIncludes {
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
        let pool = match operation.job_class() {
            JobClass::Link => &self.link_pool,
            JobClass::Compile => &self.compile_pool,
            JobClass::Other => return edge,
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
        compiler_launcher: Option<&LauncherBinding<'_>>,
        separate: bool,
    ) -> Result<()> {
        if action.operation == Operation::Archive
            && self.family == Family::Unix
            && self.fresh_archive.is_none()
        {
            return self.emit_unix_archive(manifest, action, dyndep);
        }
        let unicode = action.unicode_response(self.family);
        let rule = self.rule(action, unicode.is_some());
        let program = command_argument(path_text(&action.program)?);
        let launcher = compiler_launcher.filter(|binding| binding.launcher.applies(action));
        let program = match launcher {
            Some(binding) => format!("{} {program}", binding.command),
            None => program,
        };
        let edge = self
            .build_edge(
                rule,
                action,
                dyndep,
                launcher.map(|binding| binding.input.as_str()),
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
        if action.retain_unchanged_import_library(self.family) {
            // MSVC can keep the existing import library when the exports are unchanged.
            edge = edge.variable("restat", "1");
        }
        let dependencies = action.operation.dependency_discovery(self.family);
        if matches!(
            dependencies,
            DependencyDiscovery::GeneratorDepfile | DependencyDiscovery::IspcDepfile
        ) {
            let depfile = dependencies
                .depfile(&action.outputs[0])
                .expect("tracked rule has a depfile");
            let path = path_text(&depfile)?.to_owned();
            let path = match dependencies {
                DependencyDiscovery::GeneratorDepfile => escape_dollars(path),
                _ => path,
            };
            edge = edge.variable("depfile", path);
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

fn arguments(action: &Action, family: Family) -> Result<String> {
    if action.operation.uses_response_file() {
        return response_arguments(action.arguments.iter(), family);
    }
    if cfg!(windows) {
        joined_arguments(action.arguments.iter(), write_windows_argument)
    } else {
        joined_arguments(action.arguments.iter(), write_unix_argument)
    }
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
        response_arguments(values.iter(), Family::Unix)?,
        r#""" "a b" "don't \\\"quote\\$cafe""#
    );
    Ok(())
}
