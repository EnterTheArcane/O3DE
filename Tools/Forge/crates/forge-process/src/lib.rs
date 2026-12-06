// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read, Seek};
use std::path::Path;
use std::process::{Command, Output};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(windows)]
#[doc(hidden)]
pub mod file_observation;
#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;
#[cfg(unix)]
use unix as platform;
#[cfg(windows)]
use windows as platform;

#[derive(Clone, Copy)]
pub enum Environment {
    Inherit,
    Explicit,
}

#[derive(Default)]
pub struct Cancellation {
    requested: AtomicBool,
    running: Mutex<HashMap<u32, platform::Group>>,
}

impl Cancellation {
    pub fn reap_orphaned_children() -> io::Result<()> {
        #[cfg(target_os = "linux")]
        // The Forge CLI owns its actions and can wait for adopted grandchildren.
        if unsafe { libc::prctl(libc::PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    pub fn is_requested(&self) -> bool {
        self.requested.load(Ordering::Acquire)
    }

    pub fn request(&self) {
        self.requested.store(true, Ordering::Release);
        for group in self.running.lock().unwrap().values() {
            if let Err(error) = group.terminate() {
                tracing::warn!(%error, "could not stop action process group");
            }
        }
    }

    pub fn output(
        &self,
        command: Command,
        scratch: &Path,
        environment: Environment,
    ) -> io::Result<Output> {
        self.run(
            command,
            scratch,
            environment,
            #[cfg(windows)]
            None,
        )
    }

    fn run(
        &self,
        command: Command,
        scratch: &Path,
        environment: Environment,
        #[cfg(windows)] observation: Option<file_observation::Observation<'_>>,
    ) -> io::Result<Output> {
        if self.is_requested() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let mut stdout = tempfile::tempfile_in(scratch)?;
        let mut stderr = tempfile::tempfile_in(scratch)?;
        let (mut child, group) = platform::spawn(
            command,
            stdout.try_clone()?,
            stderr.try_clone()?,
            environment,
            #[cfg(windows)]
            observation,
        )?;
        let id = child.id();
        let cancellation = {
            let mut running = self.running.lock().unwrap();
            let stop = if self.is_requested() {
                group.terminate()
            } else {
                Ok(())
            };
            running.insert(id, group);
            stop
        };

        let exited = child.wait_for_exit();
        let group = self.running.lock().unwrap().remove(&id).unwrap();
        let stopped = group.terminate();
        let status = child.reap();
        group.wait_until_empty()?;
        cancellation?;
        exited?;
        stopped?;
        Ok(Output {
            status: status?,
            stdout: read_output(&mut stdout)?,
            stderr: read_output(&mut stderr)?,
        })
    }

    pub fn output_from_external_server(&self, mut command: Command) -> io::Result<Output> {
        if self.is_requested() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        #[cfg(windows)]
        {
            use ::windows::Win32::System::Threading::CREATE_NEW_PROCESS_GROUP;
            use std::os::windows::process::CommandExt;
            command.creation_flags(CREATE_NEW_PROCESS_GROUP.0);
        }
        command.output()
    }
}

fn read_output(file: &mut File) -> io::Result<Vec<u8>> {
    file.rewind()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(bytes)
}
