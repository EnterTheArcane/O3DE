// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::fs::File;
use std::io;
use std::os::unix::process::CommandExt;
use std::process::{Command, ExitStatus, Stdio};

use crate::Environment;

pub(super) struct Group(libc::pid_t);

impl Group {
    pub(super) fn terminate(&self) -> io::Result<()> {
        // The group leader remains unreaped until the group has been signalled.
        if unsafe { libc::kill(-self.0, libc::SIGKILL) } == 0 {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        if error.raw_os_error() == Some(libc::ESRCH) {
            return Ok(());
        }
        Err(error)
    }

    pub(super) fn wait_until_empty(&self) -> io::Result<()> {
        // On Linux the executable opts in to reaping orphaned group members.
        loop {
            if unsafe { libc::waitpid(-self.0, std::ptr::null_mut(), 0) } >= 0 {
                continue;
            }
            let error = io::Error::last_os_error();
            match error.raw_os_error() {
                Some(libc::ECHILD) => return Ok(()),
                Some(libc::EINTR) => continue,
                _ => return Err(error),
            }
        }
    }
}

pub(super) struct Child(std::process::Child);

impl Child {
    pub(super) fn id(&self) -> u32 {
        self.0.id()
    }

    pub(super) fn wait_for_exit(&mut self) -> io::Result<()> {
        let mut info = std::mem::MaybeUninit::uninit();
        loop {
            // Observe exit without releasing the PID, which is also the process group ID.
            if unsafe {
                libc::waitid(
                    libc::P_PID,
                    self.id() as libc::id_t,
                    info.as_mut_ptr(),
                    libc::WEXITED | libc::WNOWAIT,
                )
            } == 0
            {
                return Ok(());
            }
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::Interrupted {
                return Err(error);
            }
        }
    }

    pub(super) fn reap(&mut self) -> io::Result<ExitStatus> {
        self.0.wait()
    }
}

pub(super) fn spawn(
    mut command: Command,
    stdout: File,
    stderr: File,
    environment: Environment,
) -> io::Result<(Child, Group)> {
    if let Environment::Explicit = environment {
        let variables: Vec<_> = command
            .get_envs()
            .filter_map(|(name, value)| Some((name.to_owned(), value?.to_owned())))
            .collect();
        command.env_clear().envs(variables);
    }
    let child = command
        .stdin(Stdio::null())
        .stdout(stdout)
        .stderr(stderr)
        .process_group(0)
        .spawn()?;
    let group = Group(child.id() as libc::pid_t);
    Ok((Child(child), group))
}
