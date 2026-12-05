// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::io::{ErrorKind, SeekFrom, Write};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use bazel_remote_apis::google::bytestream::{self, byte_stream_server::ByteStream};
use forge_reapi::WORKER_LEASE_HEADER;
use sha2::{Digest, Sha256};
use tokio::fs::{self, File};
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tonic::{Request, Response, Status, Streaming};

use crate::Responses;
use crate::cache::Cache;
use crate::store::{Blob, CHUNK_BYTES, digest_hex, sha256, storage_error};

impl Cache {
    fn resource<'a>(&self, resource: &'a str) -> Result<&'a str, Status> {
        if self.name.is_empty() {
            return Ok(resource);
        }
        resource
            .strip_prefix(self.name.as_ref())
            .and_then(|suffix| suffix.strip_prefix('/'))
            .ok_or_else(|| Status::not_found("REAPI instance is absent"))
    }

    fn upload_resource(&self, resource: &str) -> Result<(Blob, String), Status> {
        let resource = self.resource(resource)?;
        let suffix = resource
            .strip_prefix("uploads/")
            .ok_or_else(|| Status::invalid_argument("invalid upload resource"))?;
        let (id, name) = suffix
            .split_once('/')
            .filter(|(id, _)| {
                !id.is_empty()
                    && id.len() <= 128
                    && id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            })
            .ok_or_else(|| Status::invalid_argument("invalid upload identifier"))?;
        let blob = read_blob_name(name, true)?;
        let key = sha256(format!("{id}/{}/{}", blob.hash(), blob.size()).as_bytes());
        Ok((blob, key))
    }
}

fn read_blob_name(resource: &str, upload: bool) -> Result<Blob, Status> {
    let resource = resource
        .strip_prefix("blobs/")
        .ok_or_else(|| Status::invalid_argument("expected an uncompressed blob resource"))?;
    let resource = resource.strip_prefix("sha256/").unwrap_or(resource);
    let (hash, size) = resource
        .split_once('/')
        .ok_or_else(|| Status::invalid_argument("missing blob size"))?;
    let size = if upload {
        size.split('/').next().unwrap()
    } else {
        size
    };
    let size = size
        .parse()
        .map_err(|_| Status::invalid_argument("invalid blob size"))?;
    Blob::new(hash.to_owned(), size)
}

async fn partial_size(path: &Path) -> Result<Option<u64>, Status> {
    match fs::metadata(path).await {
        Ok(metadata) => Ok(Some(metadata.len())),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(storage_error(error)),
    }
}

async fn next_message(
    stream: &mut Streaming<bytestream::WriteRequest>,
) -> Result<Option<bytestream::WriteRequest>, Status> {
    tokio::time::timeout(Duration::from_secs(60), stream.message())
        .await
        .map_err(|_| Status::deadline_exceeded("upload was idle"))?
}

#[tonic::async_trait]
impl ByteStream for Cache {
    type ReadStream = Responses<bytestream::ReadResponse>;

    async fn read(
        &self,
        request: Request<bytestream::ReadRequest>,
    ) -> Result<Response<Self::ReadStream>, Status> {
        let request = request.into_inner();
        let blob = read_blob_name(self.resource(&request.resource_name)?, false)?;
        if request.read_offset < 0 || request.read_limit < 0 {
            return Err(Status::invalid_argument("negative read offset or limit"));
        }
        let offset = request.read_offset as u64;
        if offset > blob.size() {
            return Err(Status::out_of_range("read offset exceeds blob size"));
        }
        let (mut file, pin) = self.store.open_blob(&blob).await?;
        if offset != 0 {
            file.seek(SeekFrom::Start(offset))
                .await
                .map_err(storage_error)?;
        }
        let remaining = blob.size() - offset;
        let mut remaining = if request.read_limit == 0 {
            remaining
        } else {
            remaining.min(request.read_limit as u64)
        };
        let stream = async_stream::try_stream! {
            let _pin = pin;
            while remaining != 0 {
                let size = remaining.min(CHUNK_BYTES as u64) as usize;
                let mut data = vec![0; size];
                file.read_exact(&mut data).await.map_err(storage_error)?;
                remaining -= size as u64;
                yield bytestream::ReadResponse { data };
            }
        };
        Ok(Response::new(Box::pin(stream)))
    }

    async fn write(
        &self,
        request: Request<Streaming<bytestream::WriteRequest>>,
    ) -> Result<Response<bytestream::WriteResponse>, Status> {
        let lease = if self.worker_uploads {
            Some(
                request
                    .metadata()
                    .get(WORKER_LEASE_HEADER)
                    .and_then(|value| value.to_str().ok())
                    .filter(|value| !value.is_empty())
                    .ok_or_else(|| {
                        Status::permission_denied("worker upload requires a work lease")
                    })?
                    .to_owned(),
            )
        } else {
            None
        };
        let mut stream = request.into_inner();
        let mut message = next_message(&mut stream)
            .await?
            .ok_or_else(|| Status::invalid_argument("empty write stream"))?;
        let name = message.resource_name.clone();
        let (blob, key) = self.upload_resource(&name)?;
        self.upload_size(&blob)?;
        if self.store.existing_blob(&blob, lease.as_deref())? {
            return Ok(Response::new(bytestream::WriteResponse {
                committed_size: blob.size() as i64,
            }));
        }
        let path = self.store.partial_path(&key);
        let first_offset = partial_size(&path).await?.unwrap_or_default();
        if message.write_offset != first_offset as i64 {
            return Err(Status::out_of_range(
                "write offset does not match committed prefix",
            ));
        }
        if first_offset.saturating_add(message.data.len() as u64) > blob.size() {
            return Err(Status::invalid_argument(
                "upload exceeds the declared blob size",
            ));
        }
        let reservation = Arc::new(self.store.reserve_upload(key, blob.size())?);
        if self.store.existing_blob(&blob, lease.as_deref())? {
            return Ok(Response::new(bytestream::WriteResponse {
                committed_size: blob.size() as i64,
            }));
        }
        let mut written = partial_size(&path).await?.unwrap_or_default();
        if message.write_offset != written as i64 {
            return Err(Status::out_of_range(
                "write offset does not match committed prefix",
            ));
        }
        let mut hasher = Sha256::new();
        if written != 0 {
            let mut prefix = File::open(&path).await.map_err(storage_error)?;
            let mut buffer = vec![0; CHUNK_BYTES];
            loop {
                let count = prefix.read(&mut buffer).await.map_err(storage_error)?;
                if count == 0 {
                    break;
                }
                hasher.update(&buffer[..count]);
            }
        }
        let mut staged = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .map_err(storage_error)?;
        loop {
            if !message.resource_name.is_empty() && message.resource_name != name {
                return Err(Status::invalid_argument("resource changed during upload"));
            }
            if message.write_offset != written as i64 {
                return Err(Status::out_of_range(
                    "write offset does not match committed prefix",
                ));
            }
            let next_size = written.saturating_add(message.data.len() as u64);
            if next_size > blob.size() {
                return Err(Status::invalid_argument(
                    "upload exceeds the declared blob size",
                ));
            }
            hasher.update(&message.data);
            let data = std::mem::take(&mut message.data);
            let writing = reservation.clone();
            staged = tokio::task::spawn_blocking(move || {
                // If the RPC is cancelled, the writer still owns its reservation until it stops writing.
                let _writing = writing;
                staged.write_all(&data)?;
                Ok::<_, std::io::Error>(staged)
            })
            .await
            .map_err(|_| Status::internal("cache writer failed"))?
            .map_err(storage_error)?;
            written = next_size;
            if message.finish_write {
                break;
            }
            message = next_message(&mut stream)
                .await?
                .ok_or_else(|| Status::invalid_argument("write ended before finish_write"))?;
        }
        drop(staged);
        if written != blob.size() || digest_hex(&hasher.finalize()) != blob.hash() {
            fs::remove_file(&path).await.map_err(storage_error)?;
            return Err(Status::invalid_argument(
                "uploaded bytes do not match digest",
            ));
        }
        reservation.publish(
            &self.store.blob_path(&blob),
            written,
            Some(&blob),
            lease.as_deref(),
        )?;
        Ok(Response::new(bytestream::WriteResponse {
            committed_size: written as i64,
        }))
    }

    async fn query_write_status(
        &self,
        request: Request<bytestream::QueryWriteStatusRequest>,
    ) -> Result<Response<bytestream::QueryWriteStatusResponse>, Status> {
        let (blob, key) = self.upload_resource(&request.into_inner().resource_name)?;
        let partial = partial_size(&self.store.partial_path(&key)).await?;
        if self.store.contains(&blob).await? {
            return Ok(Response::new(bytestream::QueryWriteStatusResponse {
                committed_size: blob.size() as i64,
                complete: true,
            }));
        }
        let size = partial.ok_or_else(|| Status::not_found("upload is absent"))?;
        Ok(Response::new(bytestream::QueryWriteStatusResponse {
            committed_size: size as i64,
            complete: false,
        }))
    }
}
