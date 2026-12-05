// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::Result;
use crate::model::{TestInvocation, Workspace};
use crate::ninja::{BuildPlan, native_path};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Pytest {
    pub(crate) suite: String,
    pub(crate) path: PathBuf,
    arguments: Vec<String>,
    dependencies: Vec<TestDependency>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    requirements: Vec<String>,
    pub(crate) timeout_seconds: u64,
    #[serde(skip)]
    pub incompatibility: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(untagged, deny_unknown_fields)]
enum TestDependency {
    Target(String),
    ProjectAssets {},
}

impl TestDependency {
    fn target(&self) -> &str {
        match self {
            Self::Target(name) => name,
            Self::ProjectAssets {} => crate::assets::PROCESSOR,
        }
    }
}

impl Pytest {
    pub(crate) fn requires_assets(&self) -> bool {
        self.dependencies
            .iter()
            .any(|dependency| matches!(dependency, TestDependency::ProjectAssets {}))
    }

    pub(crate) fn build_dependencies(&self) -> impl Iterator<Item = &str> {
        self.dependencies.iter().map(TestDependency::target)
    }
}

#[derive(Clone, Copy)]
pub enum Test<'a> {
    Native(&'a TestInvocation),
    Pytest(&'a Pytest),
}

impl<'a> Test<'a> {
    pub fn build_targets(self, name: &'a str) -> impl Iterator<Item = &'a str> {
        let (target, dependencies) = match self {
            Self::Native(_) => (Some(name), [].as_slice()),
            Self::Pytest(test) => (None, test.dependencies.as_slice()),
        };
        target
            .into_iter()
            .chain(dependencies.iter().map(TestDependency::target))
    }
}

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

pub fn registrations<'a>(
    workspace: &'a Workspace,
    excluded_requirements: &[String],
) -> impl Iterator<Item = (&'a str, &'a str, Test<'a>)> {
    let native = workspace.compatible_targets().flat_map(|(name, target)| {
        target
            .tests
            .iter()
            .map(move |(suite, test)| (name.as_str(), suite.as_str(), Test::Native(test)))
    });
    native.chain(
        workspace
            .pytests
            .iter()
            .filter(move |(_, test)| {
                test.incompatibility.is_none()
                    && !test
                        .requirements
                        .iter()
                        .any(|requirement| excluded_requirements.contains(requirement))
            })
            .map(|(name, test)| (name.as_str(), test.suite.as_str(), Test::Pytest(test))),
    )
}

pub fn select<'a>(
    workspace: &'a Workspace,
    target: Option<&str>,
    suite: &str,
    excluded_requirements: &[String],
) -> Result<Vec<(&'a str, Test<'a>)>> {
    let tests: Vec<_> = registrations(workspace, excluded_requirements)
        .filter(|(name, registered_suite, _)| {
            *registered_suite == suite && target.is_none_or(|target| *name == target)
        })
        .map(|(name, _, test)| (name, test))
        .collect();
    if tests.is_empty() {
        if !excluded_requirements.is_empty() {
            return Err(format!("no {suite} tests match the requested selection").into());
        }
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

impl Pytest {
    fn command(
        &self,
        name: &str,
        workspace: &Workspace,
        build: &Path,
        config: &str,
    ) -> Result<Command> {
        let python = crate::python::host_interpreter().ok_or(
            "could not find host Python 3. Set FORGE_PYTHON to an interpreter with pytest installed",
        )?;
        let reports = build.join("Testing/Pytest").join(name);
        std::fs::create_dir_all(&reports)?;
        let report = native_path(reports.join(format!("{}.xml", self.suite)));
        let mut command = Command::new(python);
        command.current_dir(native_path(build.into()));
        command.args([
            "-s",
            "-B",
            "-m",
            "pytest",
            "-v",
            "--tb=short",
            "--show-capture=stdout",
        ]);
        if let Some(engine) = &workspace.engine_root {
            command
                .arg("-c")
                .arg(native_path(engine.join("pytest.ini")));
            command
                .arg("--build-directory")
                .arg(native_path(build.join("bin").join(config)));
            command.arg("--output-path").arg(native_path(
                build.join("Testing/Artifacts").join(name).join(&self.suite),
            ));
        }
        command
            .arg(native_path(self.path.clone()))
            .args(&self.arguments);
        command.arg("--junitxml").arg(report);
        Ok(command)
    }
}

#[tracing::instrument(name = "tests.run", skip_all)]
pub fn run(
    workspace: &Workspace,
    plan: Option<&BuildPlan>,
    build: &Path,
    configuration: &str,
    tests: &[(&str, Test<'_>)],
    suite: &str,
    arguments: &[String],
) -> Result<bool> {
    let mut all_passed = true;
    let mut assets_prepared = false;
    for (name, test) in tests {
        let (mut command, timeout) = match test {
            Test::Native(test) => (
                launch_command(
                    |name| plan.and_then(|plan| plan.linked_output(name)),
                    build,
                    name,
                    Some(test),
                )?,
                test.timeout_seconds,
            ),
            Test::Pytest(test) => {
                if test.requires_assets() && !assets_prepared {
                    let processor = plan
                        .and_then(|plan| plan.linked_output(crate::assets::PROCESSOR))
                        .ok_or("AssetProcessorBatch has no linked output")?;
                    crate::assets::prepare(workspace, &build.join(processor))?;
                    assets_prepared = true;
                }
                (
                    test.command(name, workspace, build, configuration)?,
                    test.timeout_seconds,
                )
            }
        };
        command.args(arguments);
        println!("[TEST] {name} ({suite})");
        match run_with_timeout(&mut command, timeout) {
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
