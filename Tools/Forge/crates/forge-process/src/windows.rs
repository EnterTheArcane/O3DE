// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::fs::File;
use std::io;
use std::os::windows::io::{AsHandle, AsRawHandle};
use std::path::Path;
use std::process::{Command, ExitStatus};
use std::time::Duration;

use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::JobObjects::{
    JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JobObjectBasicAccountingInformation,
    QueryInformationJobObject,
};
use windows_spawn::{CreationFlags, Job, SpawnOptions, Stdio};

use crate::Environment;
use crate::file_observation;

pub(super) struct Group(Job);

impl Group {
    fn active_processes(&self) -> io::Result<u32> {
        let mut accounting = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
        // The buffer has the layout required for this job information class.
        unsafe {
            QueryInformationJobObject(
                Some(HANDLE(self.0.as_handle().as_raw_handle())),
                JobObjectBasicAccountingInformation,
                (&mut accounting as *mut JOBOBJECT_BASIC_ACCOUNTING_INFORMATION).cast(),
                size_of_val(&accounting) as u32,
                None,
            )
        }
        .map_err(io::Error::other)?;
        Ok(accounting.ActiveProcesses)
    }

    pub(super) fn terminate(&self) -> io::Result<()> {
        if self.active_processes()? != 0 {
            self.0.terminate(130)?;
        }
        Ok(())
    }

    pub(super) fn wait_until_empty(&self) -> io::Result<()> {
        while self.active_processes()? != 0 {
            std::thread::sleep(Duration::from_millis(2));
        }
        Ok(())
    }
}

pub(super) struct Child(windows_spawn::Child);

impl Child {
    pub(super) fn id(&self) -> u32 {
        self.0.id()
    }

    pub(super) fn wait_for_exit(&mut self) -> io::Result<()> {
        self.0.wait().map(|_| ())
    }

    pub(super) fn reap(&mut self) -> io::Result<ExitStatus> {
        self.0.wait()
    }
}

pub(super) fn spawn(
    command: Command,
    stdout: File,
    stderr: File,
    environment: Environment,
    observation: Option<(&Path, &File)>,
) -> io::Result<(Child, Group)> {
    let job = Job::create()?;
    job.set_kill_on_close(true)?;
    let program = command.get_program();
    let batch = Path::new(program).extension().is_some_and(|extension| {
        extension.eq_ignore_ascii_case("bat") || extension.eq_ignore_ascii_case("cmd")
    });
    let mut child = if batch {
        // Let std::process apply Windows' batch argument rules inside the job.
        let mut dispatcher = windows_spawn::Command::new(std::env::current_exe()?);
        dispatcher.arg("internal-run-batch").arg(program).arg("--");
        dispatcher
    } else {
        windows_spawn::Command::new(program)
    };
    if let Environment::Explicit = environment {
        child.env_clear();
    }
    child.args(command.get_args());
    if let Some(directory) = command.get_current_dir() {
        child.current_dir(directory);
    }
    for (name, value) in command.get_envs() {
        match value {
            Some(value) => child.env(name, value),
            None => child.env_remove(name),
        };
    }
    child
        .stdin(Stdio::null())
        .stdout(Stdio::from(stdout))
        .stderr(Stdio::from(stderr));
    let options = SpawnOptions::new()
        .job(&job)
        .creation_flags(CreationFlags::NEW_PROCESS_GROUP);
    let child = if let Some((dll, journal)) = observation {
        let suspended = child.spawn_suspended_with(options)?;
        file_observation::attach(&suspended, dll, journal)?;
        suspended.resume()?
    } else {
        child.spawn_with(options)?
    };
    Ok((Child(child), Group(job)))
}
