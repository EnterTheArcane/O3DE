// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::ptr;
use std::time::Duration;

use forge_process::Cancellation;
use forge_reapi::Blobs;
use tokio::io::{AsyncSeekExt, AsyncWriteExt};
use tonic::{Code, Status};
use windows_sys::Win32::Foundation::{ERROR_INVALID_FUNCTION, ERROR_NOT_SUPPORTED};
use windows_sys::Win32::System::IO::DeviceIoControl;
use windows_sys::Win32::System::Ioctl::FSCTL_SET_SPARSE;

use crate::execution::missing_blob;
use crate::store::{Blob, storage_error};

pub(super) struct GuardedInputs {
    files: HashMap<PathBuf, Option<(Blob, File)>>,
    sparse_supported: bool,
    pub fetched_files: usize,
    pub fetched_bytes: u64,
}

impl GuardedInputs {
    pub fn new() -> Self {
        Self {
            files: HashMap::new(),
            sparse_supported: true,
            fetched_files: 0,
            fetched_bytes: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.files.len()
    }

    pub fn stage(&mut self, path: &Path, blob: &Blob) -> Result<bool, Status> {
        if !self.sparse_supported {
            return Ok(false);
        }
        let file = OpenOptions::new()
            .write(true)
            .share_mode(0)
            .create_new(true)
            .open(path)
            .map_err(storage_error)?;
        if let Err(error) = make_sparse(&file) {
            if [ERROR_NOT_SUPPORTED, ERROR_INVALID_FUNCTION]
                .iter()
                .any(|code| error.raw_os_error() == Some(*code as i32))
            {
                drop(file);
                std::fs::remove_file(path).map_err(storage_error)?;
                self.sparse_supported = false;
                return Ok(false);
            }
            return Err(storage_error(error));
        }
        // Metadata and directory enumeration see the correct length. The handle denies data access.
        file.set_len(blob.size()).map_err(storage_error)?;
        self.files
            .insert(path.to_owned(), Some((blob.clone(), file)));
        Ok(true)
    }

    pub async fn prepare_outputs(
        &mut self,
        cwd: &Path,
        outputs: &[String],
        blobs: &mut Blobs,
        cancellation: &Cancellation,
    ) -> Result<(), Status> {
        let mut prefixes = Vec::new();
        for output in outputs {
            match tokio::fs::canonicalize(cwd.join(output)).await {
                Ok(path) => prefixes.push(path),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(storage_error(error)),
            }
        }
        // An action can also declare an input path as an output, including a directory.
        let eager: Vec<_> = self
            .files
            .keys()
            .filter(|input| prefixes.iter().any(|prefix| input.starts_with(prefix)))
            .cloned()
            .collect();
        for input in eager {
            self.materialize(&input, blobs, cancellation).await?;
        }
        Ok(())
    }

    pub async fn materialize(
        &mut self,
        requested: &Path,
        blobs: &mut Blobs,
        cancellation: &Cancellation,
    ) -> Result<bool, Status> {
        // The action's manifest supplies every approved path and digest.
        let Some(entry) = self.files.get_mut(requested) else {
            return Ok(false);
        };
        let Some((blob, guard)) = entry else {
            return Ok(true);
        };
        let mut file = tokio::fs::File::from_std(guard.try_clone().map_err(storage_error)?);
        file.rewind().await.map_err(storage_error)?;
        let download = tokio::select! {
            result = blobs.download(blob, &mut file) => result,
            _ = cancelled(cancellation) => Err(Status::cancelled("compiler input fetch cancelled")),
        };
        let flushed = file.flush().await;
        download.map_err(|status| {
            if status.code() == Code::NotFound {
                missing_blob(blob)
            } else {
                status
            }
        })?;
        flushed.map_err(storage_error)?;
        drop(file);
        self.fetched_files += 1;
        self.fetched_bytes += blob.size();
        // Releasing the guard is the publication step. A failed transfer leaves it in place.
        *entry = None;
        Ok(true)
    }
}

fn make_sparse(file: &File) -> io::Result<()> {
    let mut transferred = 0;
    // The file handle stays open and the synchronous control code takes no data buffers.
    let result = unsafe {
        DeviceIoControl(
            file.as_raw_handle(),
            FSCTL_SET_SPARSE,
            ptr::null(),
            0,
            ptr::null_mut(),
            0,
            &mut transferred,
            ptr::null_mut(),
        )
    };
    if result == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

async fn cancelled(cancellation: &Cancellation) {
    while !cancellation.is_requested() {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[tokio::test]
async fn corrupt_input_stays_guarded_until_its_digest_verifies() -> crate::Result<()> {
    use windows_sys::Win32::Foundation::ERROR_SHARING_VIOLATION;

    let scratch = tempfile::tempdir()?;
    let fixture = crate::tests::CoordinatorFixture::start(scratch.path(), "inputs").await?;
    let blob = Blob::of(b"valid");
    fixture.cache.store.put(&blob, b"valid".to_vec()).await?;
    let stored = fixture.cache.store.blob_path(&blob);
    std::fs::write(&stored, b"wrong")?;

    let mut inputs = GuardedInputs::new();
    let path = scratch.path().join("Header.h");
    assert!(inputs.stage(&path, &blob)?);
    let cancel = Cancellation::default();
    let mut blobs = Blobs::new(fixture.channel.clone(), "inputs".into());
    assert_eq!(
        inputs
            .materialize(&path, &mut blobs, &cancel)
            .await
            .unwrap_err()
            .code(),
        Code::DataLoss
    );
    assert_eq!(inputs.fetched_files, 0);
    assert_eq!(
        File::open(&path).unwrap_err().raw_os_error(),
        Some(ERROR_SHARING_VIOLATION as i32)
    );

    std::fs::write(stored, b"valid")?;
    assert!(inputs.materialize(&path, &mut blobs, &cancel).await?);
    assert_eq!(std::fs::read(path)?, b"valid");
    drop(blobs);
    fixture.stop().await
}
