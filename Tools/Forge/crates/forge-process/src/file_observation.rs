// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::BTreeSet;
use std::ffi::{CString, OsString};
use std::fs::File;
use std::io::{self, Read, Seek, Write};
use std::os::windows::ffi::OsStringExt;
use std::os::windows::io::{AsHandle, AsRawHandle, BorrowedHandle};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use windows_sys::Win32::Foundation::{DUPLICATE_SAME_ACCESS, DuplicateHandle};
use windows_sys::Win32::System::Threading::GetCurrentProcess;
use windows_sys::core::GUID;

use crate::{Cancellation, Environment};

pub const JOURNAL_HANDLE: GUID = GUID::from_u128(0x21c3_f93e_a499_4576_aac3_d1c1c5252329);

pub(super) struct Observation<'a> {
    dll: &'a Path,
    journal: &'a File,
    input_pipes: Option<[BorrowedHandle<'a>; 2]>,
}

impl Cancellation {
    pub fn output_observing_msvc(
        &self,
        command: Command,
        scratch: &Path,
        environment: Environment,
        observer: &Path,
    ) -> io::Result<(Output, BTreeSet<PathBuf>)> {
        self.run_observed(command, scratch, environment, observer, None)
    }

    pub fn output_materializing_msvc(
        &self,
        command: Command,
        scratch: &Path,
        environment: Environment,
        observer: &Path,
        materialize: impl FnMut(&Path) -> io::Result<bool> + Send,
    ) -> io::Result<(Output, BTreeSet<PathBuf>)> {
        let (requests, send_request) = io::pipe()?;
        let (receive_reply, replies) = io::pipe()?;
        std::thread::scope(|scope| {
            let broker = scope.spawn(move || serve(requests, replies, materialize));
            let result = self.run_observed(
                command,
                scratch,
                environment,
                observer,
                Some([send_request.as_handle(), receive_reply.as_handle()]),
            );
            drop((send_request, receive_reply));
            broker
                .join()
                .map_err(|_| io::Error::other("compiler input broker panicked"))??;
            result
        })
    }

    fn run_observed(
        &self,
        command: Command,
        scratch: &Path,
        environment: Environment,
        dll: &Path,
        input_pipes: Option<[BorrowedHandle<'_>; 2]>,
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
        let observation = Observation {
            dll,
            journal: &journal,
            input_pipes,
        };
        let output = self.run(command, scratch, environment, Some(observation))?;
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

fn serve(
    mut requests: impl Read,
    mut replies: impl Write,
    mut materialize: impl FnMut(&Path) -> io::Result<bool>,
) -> io::Result<()> {
    let mut bytes = Vec::new();
    let mut path = Vec::new();
    loop {
        let mut length = [0; 2];
        let read = requests.read(&mut length)?;
        if read == 0 {
            return Ok(());
        }
        requests.read_exact(&mut length[read..])?;
        let length = u16::from_le_bytes(length) as usize;
        if length == 0 || length > 32_767 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid compiler input path length",
            ));
        }
        bytes.resize(length * 2, 0);
        requests.read_exact(&mut bytes)?;
        path.clear();
        path.extend(
            bytes
                .chunks_exact(2)
                .map(|pair| u16::from_le_bytes([pair[0], pair[1]])),
        );
        let path = OsString::from_wide(&path);
        replies.write_all(&[u8::from(materialize(Path::new(&path))?)])?;
    }
}

pub fn request_input(requests: &mut File, replies: &mut File, path: &[u16]) -> io::Result<bool> {
    let mut request = Vec::with_capacity(2 + path.len() * 2);
    request.extend((path.len() as u16).to_le_bytes());
    request.extend(path.iter().flat_map(|unit| unit.to_le_bytes()));
    requests.write_all(&request)?;
    let mut reply = [0];
    replies.read_exact(&mut reply)?;
    Ok(reply == [1])
}

impl Observation<'_> {
    pub(super) fn attach(self, child: &windows_spawn::SuspendedChild) -> io::Result<()> {
        // Detours takes an ANSI path for the DLL import.
        let path = self.dll.as_os_str().as_encoded_bytes();
        if !self.dll.is_absolute() || !path.is_ascii() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the compiler observer requires an absolute ASCII DLL path",
            ));
        }
        let dll = CString::new(path)?;
        let process = child.as_handle().as_raw_handle();
        let mut payload = Vec::with_capacity(24);
        for handle in [self.journal.as_handle()]
            .into_iter()
            .chain(self.input_pipes.into_iter().flatten())
        {
            let mut remote = std::ptr::null_mut();
            // The suspended child owns each duplicate. Aborting its launch closes them.
            let copied = unsafe {
                DuplicateHandle(
                    GetCurrentProcess(),
                    handle.as_raw_handle(),
                    process,
                    &mut remote,
                    0,
                    0,
                    DUPLICATE_SAME_ACCESS,
                )
            };
            if copied == 0 {
                return Err(io::Error::last_os_error());
            }
            payload.extend((remote as usize as u64).to_le_bytes());
        }
        unsafe {
            windows_detours::copy_payload_to_process(process, &JOURNAL_HANDLE, &payload)
                .and_then(|()| windows_detours::update_process_with_dll(process, &[&dll]))
        }
        .map_err(io::Error::other)
    }
}
