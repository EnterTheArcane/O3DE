// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use crate::Result;
use crate::model::Workspace;
use crate::ninja::native_path;

pub(crate) const PROCESSOR: &str = "AZ/AssetProcessorBatch";

#[tracing::instrument(name = "tests.assets", skip_all)]
pub(crate) fn prepare(workspace: &Workspace, processor: &Path) -> Result<()> {
    let project = workspace
        .project_root
        .as_ref()
        .ok_or("asset processing requires a project")?;
    let platform = match std::env::consts::OS {
        "windows" => "pc",
        "linux" => "linux",
        "macos" => "mac",
        host => return Err(format!("asset processing is unsupported on {host}").into()),
    };
    let processor = native_path(processor.into());
    let mut command = Command::new(&processor);
    command.current_dir(
        processor
            .parent()
            .ok_or("AssetProcessorBatch has no directory")?,
    );
    command.args(["--zeroAnalysisMode", &format!("--platforms={platform}")]);
    let mut project_argument = std::ffi::OsString::from("--project-path=");
    project_argument.push(native_path(project.clone()));
    command.arg(project_argument);
    if let Some(engine) = &workspace.engine_root {
        let mut engine_argument = std::ffi::OsString::from("--engine-path=");
        engine_argument.push(native_path(engine.clone()));
        command.arg(engine_argument);
    }

    let _lock = lock_project(project)?;
    println!("[ASSETS] {}", project.display());
    let status = command
        .status()
        .map_err(|error| format!("unable to run {}: {error}", processor.display()))?;
    if !status.success() {
        return Err(format!(
            "AssetProcessorBatch exited with {status} for {}",
            project.display()
        )
        .into());
    }
    Ok(())
}

fn lock_project(project: &Path) -> Result<File> {
    let directory = project.join("user/AssetProcessorTemp");
    fs::create_dir_all(&directory)?;
    let path = directory.join("project_assets.lock");
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)?;
    let start = Instant::now();
    loop {
        if try_lock(&file)? {
            return Ok(file);
        }
        if start.elapsed() >= Duration::from_secs(1200) {
            return Err(format!("timed out waiting for {}", path.display()).into());
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

#[cfg(unix)]
fn try_lock(file: &File) -> io::Result<bool> {
    use std::os::fd::AsRawFd;

    // CMake uses POSIX record locks for this file, which do not share Unix flock locks.
    // SAFETY: flock is a C struct of integers, including zero for the whole-file range.
    let mut lock: libc::flock = unsafe { std::mem::zeroed() };
    lock.l_type = libc::F_WRLCK as libc::c_short;
    lock.l_whence = libc::SEEK_SET as libc::c_short;
    // SAFETY: file owns the descriptor and lock is initialized for F_SETLK.
    if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_SETLK, &lock) } == 0 {
        return Ok(true);
    }
    let error = io::Error::last_os_error();
    match error.raw_os_error() {
        Some(libc::EACCES | libc::EAGAIN | libc::EINTR) => Ok(false),
        _ => Err(error),
    }
}

#[cfg(windows)]
fn try_lock(file: &File) -> io::Result<bool> {
    match file.try_lock() {
        Ok(()) => Ok(true),
        Err(fs::TryLockError::WouldBlock) => Ok(false),
        Err(fs::TryLockError::Error(error)) => Err(error),
    }
}
