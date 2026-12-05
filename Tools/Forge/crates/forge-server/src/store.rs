// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::Mutex;

use tokio::io::AsyncReadExt;
use tonic::Status;

use crate::disk_limit::DiskLimit;

pub(crate) use forge_reapi::{Blob, CHUNK_BYTES, digest_hex, sha256};

pub(crate) const BATCH_BYTES: u64 = 2 * 1024 * 1024;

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
    limit: Mutex<Option<DiskLimit>>,
    _lock: File,
}

impl Store {
    pub(crate) fn open(root: &Path, instance: &str, maximum: Option<u64>) -> io::Result<Self> {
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
            limit: Mutex::new(
                maximum
                    .map(|limit| DiskLimit::open(&root, limit))
                    .transpose()?,
            ),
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
        let path = self.blob_path(blob);
        let found = match tokio::fs::metadata(&path).await {
            Ok(metadata) => metadata.is_file() && metadata.len() == blob.size(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => false,
            Err(error) => return Err(storage_error(error)),
        };
        if found {
            self.touch(&path);
        }
        Ok(found)
    }

    fn touch(&self, path: &Path) {
        if let Some(limit) = self.limit.lock().unwrap().as_mut() {
            limit.touch(path);
        }
    }

    pub(crate) async fn read(
        self: &Arc<Self>,
        blob: &Blob,
        maximum: u64,
    ) -> Result<Vec<u8>, Status> {
        if blob.size() > maximum {
            return Err(Status::resource_exhausted(
                "blob exceeds this RPC's read limit",
            ));
        }
        let (mut file, _pin) = self.open_blob(blob).await?;
        let mut data = vec![0; blob.size() as usize];
        file.read_exact(&mut data).await.map_err(storage_error)?;
        Ok(data)
    }

    pub(crate) async fn open_blob(
        self: &Arc<Self>,
        blob: &Blob,
    ) -> Result<(tokio::fs::File, Option<BlobPins>), Status> {
        let mut pins = self.pins();
        if let Some(pins) = &mut pins {
            pins.add(blob)?;
        }
        let file = tokio::fs::File::open(self.blob_path(blob))
            .await
            .map_err(storage_error)?;
        let metadata = file.metadata().await.map_err(storage_error)?;
        if !metadata.is_file() || metadata.len() != blob.size() {
            return Err(Status::not_found(
                "blob with the requested digest and size is absent",
            ));
        }
        Ok((file, pins))
    }

    pub(crate) async fn put(self: &Arc<Self>, blob: &Blob, data: Vec<u8>) -> Result<(), Status> {
        let expected = blob.clone();
        let store = self.clone();
        tokio::task::spawn_blocking(move || {
            if Blob::of(&data) != expected {
                return Err(Status::invalid_argument(
                    "uploaded bytes do not match digest",
                ));
            }
            store.write_committed(&store.blob_path(&expected), &data, Some(&expected))
        })
        .await
        .map_err(|_| Status::internal("cache writer failed"))?
    }

    pub(crate) async fn read_action(&self, action: &Blob) -> Result<Vec<u8>, Status> {
        let path = self.action_path(action);
        let bytes = tokio::fs::read(&path).await.map_err(storage_error)?;
        self.touch(&path);
        Ok(bytes)
    }

    pub(crate) async fn write_action(
        self: &Arc<Self>,
        action: &Blob,
        bytes: Vec<u8>,
    ) -> Result<(), Status> {
        let path = self.action_path(action);
        let store = self.clone();
        tokio::task::spawn_blocking(move || store.write_committed(&path, &bytes, None))
            .await
            .map_err(|_| Status::internal("action cache writer failed"))?
    }

    fn write_committed(
        self: &Arc<Self>,
        path: &Path,
        bytes: &[u8],
        blob: Option<&Blob>,
    ) -> Result<(), Status> {
        if let Some(blob) = blob
            && self.existing_blob(blob, None)?
        {
            return Ok(());
        }
        let key = sha256(uuid::Uuid::new_v4().as_bytes());
        let staged = self.reserve_upload(key, bytes.len() as u64)?;
        let mut file = File::create_new(&staged.path).map_err(storage_error)?;
        let written = file.write_all(bytes);
        drop(file);
        let published = written
            .map_err(storage_error)
            .and_then(|()| staged.publish(path, bytes.len() as u64, blob, None));
        if published.is_err() {
            let _ = fs::remove_file(&staged.path);
        }
        published
    }

    pub(crate) fn existing_blob(&self, blob: &Blob, lease: Option<&str>) -> Result<bool, Status> {
        let path = self.blob_path(blob);
        let mut limit = self.limit.lock().unwrap();
        check_lease(limit.as_ref(), lease)?;
        let found = present(&path, blob)?;
        if found && let Some(limit) = limit.as_mut() {
            if let Some(lease) = lease {
                limit.pin_output(lease, &path);
            } else {
                limit.touch(&path);
            }
        }
        Ok(found)
    }

    pub(crate) fn partial_path(&self, key: &str) -> PathBuf {
        self.root.join("Uploads").join(key)
    }

    pub(crate) fn reserve_upload(
        self: &Arc<Self>,
        key: String,
        bytes: u64,
    ) -> Result<UploadReservation, Status> {
        let path = self.partial_path(&key);
        let mut active = self.active_uploads.lock().unwrap();
        if active.len() >= 64 {
            return Err(Status::resource_exhausted("too many concurrent uploads"));
        }
        if active.contains(&key) {
            return Err(Status::aborted("this upload already has an active writer"));
        }
        if let Some(limit) = self.limit.lock().unwrap().as_mut() {
            limit.reserve(&path, bytes).map_err(|error| {
                if error.kind() == io::ErrorKind::StorageFull {
                    Status::resource_exhausted(error.to_string())
                } else {
                    storage_error(error)
                }
            })?;
        }
        active.insert(key.clone());
        Ok(UploadReservation {
            store: self.clone(),
            key,
            path,
        })
    }

    pub(crate) fn pins(self: &Arc<Self>) -> Option<BlobPins> {
        self.limit.lock().unwrap().is_some().then(|| BlobPins {
            store: self.clone(),
            paths: HashMap::new(),
        })
    }

    pub(crate) fn lease_outputs(self: &Arc<Self>, token: &str) -> LeaseOutputs {
        if let Some(limit) = self.limit.lock().unwrap().as_mut() {
            limit.start_lease(token);
        }
        LeaseOutputs {
            store: self.clone(),
            token: token.into(),
        }
    }
}

pub(crate) struct UploadReservation {
    store: Arc<Store>,
    key: String,
    path: PathBuf,
}

impl UploadReservation {
    pub(crate) fn publish(
        &self,
        destination: &Path,
        bytes: u64,
        blob: Option<&Blob>,
        lease: Option<&str>,
    ) -> Result<(), Status> {
        let mut limit = self.store.limit.lock().unwrap();
        check_lease(limit.as_ref(), lease)?;
        if let Some(blob) = blob
            && present(destination, blob)?
        {
            fs::remove_file(&self.path).map_err(storage_error)?;
        } else {
            fs::create_dir_all(destination.parent().unwrap()).map_err(storage_error)?;
            fs::rename(&self.path, destination).map_err(storage_error)?;
        }
        if let Some(limit) = limit.as_mut() {
            limit.record(&self.path, 0);
            limit.record(destination, bytes);
            if let Some(lease) = lease {
                limit.pin_output(lease, destination);
            }
        }
        Ok(())
    }
}

impl Drop for UploadReservation {
    fn drop(&mut self) {
        let mut active = self.store.active_uploads.lock().unwrap();
        if let Some(limit) = self.store.limit.lock().unwrap().as_mut() {
            let bytes = match fs::metadata(&self.path) {
                Ok(metadata) if metadata.len() == 0 => {
                    let _ = fs::remove_file(&self.path);
                    0
                }
                Ok(metadata) => metadata.len(),
                Err(error) => {
                    if error.kind() != io::ErrorKind::NotFound {
                        tracing::warn!(%error, "failed to reconcile reserved upload");
                        limit.unpin(&self.path);
                        active.remove(&self.key);
                        return;
                    }
                    0
                }
            };
            limit.record(&self.path, bytes);
            limit.unpin(&self.path);
        }
        active.remove(&self.key);
    }
}

pub(crate) struct BlobPins {
    store: Arc<Store>,
    paths: HashMap<PathBuf, u64>,
}

impl BlobPins {
    pub(crate) fn add(&mut self, blob: &Blob) -> Result<(), Status> {
        let path = self.store.blob_path(blob);
        if let Some(size) = self.paths.get(&path) {
            if *size != blob.size() {
                return Err(Status::not_found("a pinned digest has a different size"));
            }
            return Ok(());
        }
        let mut limit = self.store.limit.lock().unwrap();
        if !present(&path, blob)? {
            return Err(Status::not_found(
                "blob with the requested digest and size is absent",
            ));
        }
        limit.as_mut().unwrap().pin(&path);
        self.paths.insert(path, blob.size());
        Ok(())
    }
}

impl Drop for BlobPins {
    fn drop(&mut self) {
        let mut limit = self.store.limit.lock().unwrap();
        for path in self.paths.keys() {
            limit.as_mut().unwrap().unpin(path);
        }
    }
}

pub(crate) struct LeaseOutputs {
    store: Arc<Store>,
    token: String,
}

impl Drop for LeaseOutputs {
    fn drop(&mut self) {
        if let Some(limit) = self.store.limit.lock().unwrap().as_mut() {
            limit.finish_lease(&self.token);
        }
    }
}

fn present(path: &Path, blob: &Blob) -> Result<bool, Status> {
    match fs::metadata(path) {
        Ok(metadata) => Ok(metadata.is_file() && metadata.len() == blob.size()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(storage_error(error)),
    }
}

fn check_lease(limit: Option<&DiskLimit>, token: Option<&str>) -> Result<(), Status> {
    if let (Some(limit), Some(token)) = (limit, token)
        && !limit.has_lease(token)
    {
        return Err(Status::not_found("work lease is no longer active"));
    }
    Ok(())
}

pub(crate) fn replace(path: &Path, data: &[u8]) -> io::Result<()> {
    let directory = path.parent().unwrap();
    fs::create_dir_all(directory)?;
    let mut staged = tempfile::NamedTempFile::new_in(directory)?;
    staged.write_all(data)?;
    staged.persist(path)?;
    Ok(())
}
