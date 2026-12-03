// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};
use std::time::{Duration, Instant};

use crate::Result;
use crate::model::{TestInvocation, Workspace};
use crate::ninja::{BuildPlan, native_path};

pub(crate) fn apply_platform_defaults(workspace: &mut Workspace, platform: &str) {
    if platform != "Linux" {
        return;
    }
    for test in workspace
        .targets
        .values_mut()
        .flat_map(|target| target.tests.values_mut())
    {
        // Match the Linux CMake test wrapper for suites that initialize Qt from argv.
        if test.runner.as_deref() == Some("AZ/AzTestRunner")
            && test
                .arguments
                .first()
                .is_some_and(|hook| matches!(hook.as_str(), "AzRunUnitTests" | "AzRunBenchmarks"))
            && !test.arguments.iter().any(|argument| {
                matches!(argument.split('=').next(), Some("-platform" | "--platform"))
            })
        {
            test.arguments
                .extend(["--platform".into(), "minimal".into()]);
        }
    }
}

pub fn registrations(workspace: &Workspace) -> impl Iterator<Item = (&str, &str, &TestInvocation)> {
    workspace.compatible_targets().flat_map(|(name, target)| {
        target
            .tests
            .iter()
            .map(move |(suite, test)| (name.as_str(), suite.as_str(), test))
    })
}

pub fn select<'a>(
    workspace: &'a Workspace,
    target: Option<&str>,
    suite: &str,
) -> Result<Vec<(&'a str, &'a TestInvocation)>> {
    let tests: Vec<_> = registrations(workspace)
        .filter(|(name, registered_suite, _)| {
            *registered_suite == suite && target.is_none_or(|target| *name == target)
        })
        .map(|(name, _, test)| (name, test))
        .collect();
    if tests.is_empty() {
        return Err(match target {
            Some(target) => format!("{target} has no {suite} test suite"),
            None => format!("no targets register the {suite} test suite"),
        }
        .into());
    }
    Ok(tests)
}

pub(crate) fn launch_command<'a>(
    linked_output: impl Fn(&str) -> Option<&'a Path>,
    build: &Path,
    name: &str,
    test: Option<&TestInvocation>,
) -> Result<Command> {
    let binary = |name| -> Result<PathBuf> {
        let path = linked_output(name).ok_or_else(|| format!("{name} has no linked output"))?;
        Ok(native_path(build.join(path)))
    };
    let product = binary(name)?;
    let mut command = if let Some(runner) = test.and_then(|test| test.runner.as_deref()) {
        let mut command = Command::new(binary(runner)?);
        command.arg(&product);
        command
    } else {
        Command::new(&product)
    };
    command.current_dir(product.parent().ok_or("linked product has no directory")?);
    if let Some(test) = test {
        command.args(&test.arguments);
    }
    Ok(command)
}

#[tracing::instrument(name = "tests.run", skip_all)]
pub fn run(
    plan: &BuildPlan,
    build: &Path,
    tests: &[(&str, &TestInvocation)],
    suite: &str,
    arguments: &[String],
) -> Result<bool> {
    let mut all_passed = true;
    for (name, test) in tests {
        let mut command = launch_command(|name| plan.linked_output(name), build, name, Some(test))?;
        command.args(arguments);
        println!("[TEST] {name} ({suite})");
        match run_with_timeout(&mut command, test.timeout_seconds) {
            Ok(status) if status.success() => {}
            Ok(status) => {
                eprintln!("[FAIL] {name} ({suite}) exited with {status}");
                all_passed = false;
            }
            Err(error) => {
                eprintln!("[FAIL] {name} ({suite}) {error}");
                all_passed = false;
            }
        }
    }
    Ok(all_passed)
}

fn run_with_timeout(command: &mut Command, timeout: u64) -> Result<ExitStatus> {
    let mut child = command.spawn()?;
    let start = Instant::now();
    let limit = Duration::from_secs(timeout);
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        let remaining = limit.saturating_sub(start.elapsed());
        if remaining.is_zero() {
            let _ = child.kill();
            child.wait()?;
            return Err(format!("exceeded the {timeout}-second timeout").into());
        }
        std::thread::sleep(remaining.min(Duration::from_millis(50)));
    }
}
