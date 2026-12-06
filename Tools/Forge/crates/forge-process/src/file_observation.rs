// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::BTreeSet;
use std::ffi::{CString, OsString};
use std::fs::File;
use std::io::{self, Read, Seek};
use std::os::windows::ffi::OsStringExt;
use std::os::windows::io::{AsHandle, AsRawHandle};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use windows_sys::Win32::Foundation::{DUPLICATE_SAME_ACCESS, DuplicateHandle};
use windows_sys::Win32::System::Threading::GetCurrentProcess;
use windows_sys::core::GUID;

use crate::{Cancellation, Environment};

pub const JOURNAL_HANDLE: GUID = GUID::from_u128(0x21c3_f93e_a499_4576_aac3_d1c1c5252329);

impl Cancellation {
    pub fn output_observing_msvc(
        &self,
        command: Command,
        scratch: &Path,
        environment: Environment,
        observer: &Path,
    ) -> io::Result<(Output, BTreeSet<PathBuf>)> {
        if !Path::new(command.get_program())
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case("cl.exe"))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the file observer requires a provisioned MSVC compiler",
            ));
        }
        let mut journal = tempfile::tempfile_in(scratch)?;
        let output = self.run(command, scratch, environment, Some((observer, &journal)))?;
        journal.rewind()?;
        const MAX_JOURNAL_SIZE: u64 = 16 * 1024 * 1024;
        let mut bytes = Vec::new();
        journal.take(MAX_JOURNAL_SIZE + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_JOURNAL_SIZE
            || bytes.len() % 2 != 0
            || !bytes.starts_with(&[0, 0])
            || !bytes.ends_with(&[0, 0])
        {
            return Err(io::Error::other(format!(
                "compiler observer produced an invalid journal (compiler exit status {})",
                output.status
            )));
        }
        let paths: Vec<_> = bytes[2..]
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        let paths = paths
            .split(|unit| *unit == 0)
            .filter(|path| !path.is_empty())
            .map(|path| OsString::from_wide(path).into())
            .collect();
        Ok((output, paths))
    }
}

pub(super) fn attach(
    child: &windows_spawn::SuspendedChild,
    dll: &Path,
    journal: &File,
) -> io::Result<()> {
    // Detours takes an ANSI path for the DLL import. Provision the observer at an ASCII path.
    let path = dll.as_os_str().as_encoded_bytes();
    if !dll.is_absolute() || !path.is_ascii() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the compiler observer requires an absolute ASCII DLL path",
        ));
    }
    let dll = CString::new(path)?;
    let process = child.as_handle().as_raw_handle();
    let mut remote_journal = std::ptr::null_mut();
    // The process is our suspended child. Its copy of the handle belongs to that process.
    let copied = unsafe {
        DuplicateHandle(
            GetCurrentProcess(),
            journal.as_raw_handle(),
            process,
            &mut remote_journal,
            0,
            0,
            DUPLICATE_SAME_ACCESS,
        )
    };
    if copied == 0 {
        return Err(io::Error::last_os_error());
    }
    let handle = (remote_journal as usize as u64).to_le_bytes();
    // A failed setup drops the suspended child and closes its copy of the handle.
    unsafe {
        windows_detours::copy_payload_to_process(process, &JOURNAL_HANDLE, &handle)
            .and_then(|()| windows_detours::update_process_with_dll(process, &[&dll]))
    }
    .map_err(io::Error::other)
}
