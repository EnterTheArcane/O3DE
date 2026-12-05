// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::HashSet;
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use sha2::{Digest, Sha256};
use tokio::io::AsyncReadExt;
use tonic::Status;

use crate::reapi;

pub(crate) const BATCH_BYTES: u64 = 2 * 1024 * 1024;
pub(crate) const CHUNK_BYTES: usize = 256 * 1024;

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(crate) struct Blob(reapi::Digest);

impl Blob {
    pub(crate) fn new(hash: String, size_bytes: i64) -> Result<Self, Status> {
        if size_bytes < 0
            || hash.len() != 64
            || !hash
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(Status::invalid_argument(
                "expected a lowercase SHA-256 digest and nonnegative size",
            ));
        }
        Ok(Self(reapi::Digest { hash, size_bytes }))
    }

    pub(crate) fn required(value: Option<reapi::Digest>) -> Result<Self, Status> {
        let value = value.ok_or_else(|| Status::invalid_argument("missing digest"))?;
        Self::new(value.hash, value.size_bytes)
    }

    pub(crate) fn of(data: &[u8]) -> Self {
        Self(reapi::Digest {
            hash: sha256(data),
            size_bytes: data.len() as i64,
        })
    }

    pub(crate) fn size(&self) -> u64 {
        self.0.size_bytes as u64
    }

    pub(crate) fn hash(&self) -> &str {
        &self.0.hash
    }

    pub(crate) fn into_digest(self) -> reapi::Digest {
        self.0
    }
}

pub(crate) fn sha256(data: &[u8]) -> String {
    digest_hex(&Sha256::digest(data))
}

pub(crate) fn digest_hex(digest: &[u8]) -> String {
    let mut result = String::with_capacity(digest.len() * 2);
    for byte in digest {
        write!(&mut result, "{byte:02x}").expect("formatting into a String cannot fail");
    }
    result
}

pub(crate) fn storage_error(error: io::Error) -> Status {
    match error.kind() {
        io::ErrorKind::NotFound => Status::not_found("cache entry is absent"),
        io::ErrorKind::StorageFull => Status::resource_exhausted("cache volume is full"),
        _ => {
            tracing::error!(%error, "cache filesystem operation failed");
            Status::internal("cache filesystem operation failed")
        }
    }
}

pub(crate) struct Store {
    root: PathBuf,
    active_uploads: Mutex<HashSet<String>>,
    _lock: File,
}

impl Store {
    pub(crate) fn open(root: &Path, instance: &str) -> io::Result<Self> {
        let root = root.join("Instances").join(sha256(instance.as_bytes()));
        for dir in ["Blobs", "Actions", "Uploads"] {
            fs::create_dir_all(root.join(dir))?;
        }
        let lock = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(root.join(".CacheLock"))?;
        lock.try_lock().map_err(|error| match error {
            fs::TryLockError::WouldBlock => {
                io::Error::new(io::ErrorKind::WouldBlock, "cache instance already in use")
            }
            fs::TryLockError::Error(error) => error,
        })?;
        let store = Self {
            root,
            active_uploads: Mutex::new(HashSet::new()),
            _lock: lock,
        };
        let empty = Blob::of(&[]);
        if !store.blob_path(&empty).is_file() {
            replace(&store.blob_path(&empty), &[])?;
        }
        Ok(store)
    }

    pub(crate) fn blob_path(&self, blob: &Blob) -> PathBuf {
        self.root
            .join("Blobs")
            .join(&blob.hash()[..2])
            .join(blob.hash())
    }

    pub(crate) fn action_path(&self, action: &Blob) -> PathBuf {
        self.root
            .join("Actions")
            .join(&action.hash()[..2])
            .join(format!("{}-{}", action.hash(), action.size()))
    }

    pub(crate) async fn contains(&self, blob: &Blob) -> Result<bool, Status> {
        match tokio::fs::metadata(self.blob_path(blob)).await {
            Ok(metadata) => Ok(metadata.is_file() && metadata.len() == blob.size()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(storage_error(error)),
        }
    }

    pub(crate) async fn read(&self, blob: &Blob, maximum: u64) -> Result<Vec<u8>, Status> {
        if blob.size() > maximum {
            return Err(Status::resource_exhausted(
                "blob exceeds this RPC's read limit",
            ));
        }
        let mut file = self.open_blob(blob).await?;
        let mut data = vec![0; blob.size() as usize];
        file.read_exact(&mut data).await.map_err(storage_error)?;
        Ok(data)
    }

    pub(crate) async fn open_blob(&self, blob: &Blob) -> Result<tokio::fs::File, Status> {
        let file = tokio::fs::File::open(self.blob_path(blob))
            .await
            .map_err(storage_error)?;
        let metadata = file.metadata().await.map_err(storage_error)?;
        if !metadata.is_file() || metadata.len() != blob.size() {
            return Err(Status::not_found(
                "blob with the requested digest and size is absent",
            ));
        }
        Ok(file)
    }

    pub(crate) async fn put(&self, blob: &Blob, data: Vec<u8>) -> Result<(), Status> {
        let path = self.blob_path(blob);
        let expected = blob.clone();
        tokio::task::spawn_blocking(move || {
            if Blob::of(&data) != expected {
                return Err(Status::invalid_argument(
                    "uploaded bytes do not match digest",
                ));
            }
            replace(&path, &data).map_err(storage_error)
        })
        .await
        .map_err(|_| Status::internal("cache writer failed"))?
    }

    pub(crate) fn partial_path(&self, key: &str) -> PathBuf {
        self.root.join("Uploads").join(key)
    }

    pub(crate) fn reserve_upload(&self, key: String) -> Result<UploadReservation<'_>, Status> {
        let mut active = self.active_uploads.lock().unwrap();
        if active.len() >= 64 {
            return Err(Status::resource_exhausted("too many concurrent uploads"));
        }
        if !active.insert(key.clone()) {
            return Err(Status::aborted("this upload already has an active writer"));
        }
        Ok(UploadReservation { store: self, key })
    }
}

pub(crate) struct UploadReservation<'a> {
    store: &'a Store,
    key: String,
}

impl Drop for UploadReservation<'_> {
    fn drop(&mut self) {
        self.store.active_uploads.lock().unwrap().remove(&self.key);
    }
}

pub(crate) fn replace(path: &Path, data: &[u8]) -> io::Result<()> {
    let directory = path.parent().unwrap();
    fs::create_dir_all(directory)?;
    let mut staged = tempfile::NamedTempFile::new_in(directory)?;
    staged.write_all(data)?;
    staged.persist(path)?;
    Ok(())
}
