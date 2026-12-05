// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::path::Path;

use bazel_remote_apis::google::bytestream::{
    ReadRequest, WriteRequest, byte_stream_client::ByteStreamClient,
};
use sha2::{Digest, Sha256};
use tokio::fs::File;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncSeekExt, AsyncWrite, AsyncWriteExt};
use tonic::Status;
use tonic::metadata::{Ascii, MetadataValue};
use tonic::transport::Channel;
use uuid::Uuid;

use crate::reapi;
use crate::{Blob, CHUNK_BYTES, digest_hex};

#[derive(Clone)]
pub struct Blobs {
    client: ByteStreamClient<Channel>,
    instance: String,
    lease: Option<MetadataValue<Ascii>>,
}

pub const WORKER_LEASE_HEADER: &str = "x-forge-lease";

impl Blobs {
    pub fn new(channel: Channel, instance: String) -> Self {
        Self {
            client: ByteStreamClient::new(channel),
            instance,
            lease: None,
        }
    }

    pub fn with_worker_lease(mut self, token: &str) -> Result<Self, Status> {
        self.lease = Some(
            token
                .parse()
                .map_err(|_| Status::invalid_argument("invalid worker lease token"))?,
        );
        Ok(self)
    }
    pub async fn bytes(&mut self, blob: &Blob, limit: u64) -> Result<Vec<u8>, Status> {
        if blob.size() > limit {
            return Err(Status::resource_exhausted(
                "blob exceeds download size limit",
            ));
        }
        let mut data = Vec::with_capacity(blob.size() as usize);
        self.download(blob, &mut data).await?;
        Ok(data)
    }

    pub async fn new_file(&mut self, blob: &Blob, path: &Path) -> Result<(), Status> {
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let (file, temporary) = tempfile::NamedTempFile::new_in(parent)
            .map_err(io_status)?
            .into_parts();
        let mut file = File::from_std(file);
        self.download(blob, &mut file).await?;
        file.flush().await.map_err(io_status)?;
        drop(file);
        temporary
            .persist_noclobber(path)
            .map_err(|error| io_status(error.error))
    }

    pub async fn download(
        &mut self,
        blob: &Blob,
        out: &mut (impl AsyncWrite + Unpin),
    ) -> Result<(), Status> {
        let request = ReadRequest {
            resource_name: self.resource("", blob),
            read_offset: 0,
            read_limit: 0,
        };
        let mut stream = self.client.read(request).await?.into_inner();
        let mut hash = Sha256::new();
        let mut size = 0u64;
        while let Some(response) = stream.message().await? {
            size = size.saturating_add(response.data.len() as u64);
            if size > blob.size() {
                return Err(Status::data_loss("download exceeded digest size"));
            }
            hash.update(&response.data);
            out.write_all(&response.data).await.map_err(io_status)?;
        }
        if size != blob.size() || digest_hex(&hash.finalize()) != blob.hash() {
            return Err(Status::data_loss("download did not match its digest"));
        }
        Ok(())
    }

    pub async fn put_bytes(&mut self, data: Vec<u8>) -> Result<reapi::Digest, Status> {
        let blob = Blob::of(&data);
        self.upload(&blob, std::io::Cursor::new(data)).await?;
        Ok(blob.into_digest())
    }

    pub async fn put_file(&mut self, path: &Path) -> Result<reapi::Digest, Status> {
        let mut file = File::open(path).await.map_err(io_status)?;
        let blob = Blob::read(&mut file).await.map_err(io_status)?;
        file.rewind().await.map_err(io_status)?;
        self.upload(&blob, file).await?;
        Ok(blob.into_digest())
    }

    pub async fn upload(
        &mut self,
        blob: &Blob,
        mut data: impl AsyncRead + Send + Unpin + 'static,
    ) -> Result<(), Status> {
        let size = blob.digest().size_bytes;
        if size == 0 {
            if blob == &Blob::of(&[]) {
                return Ok(());
            }
            return Err(Status::invalid_argument("invalid empty blob digest"));
        }
        let mut resource = self.resource(&format!("uploads/{}/", Uuid::new_v4()), blob);
        let requests = async_stream::stream! {
            let mut offset = 0;
            while offset < size {
                let count = (size - offset).min(CHUNK_BYTES as i64) as usize;
                let mut chunk = vec![0; count];
                if let Err(error) = data.read_exact(&mut chunk).await {
                    tracing::warn!(%error, "could not read local blob for upload");
                    break;
                }
                yield WriteRequest {
                    resource_name: std::mem::take(&mut resource),
                    write_offset: offset,
                    finish_write: offset + count as i64 == size,
                    data: chunk,
                };
                offset += count as i64;
            }
        };
        let mut request = tonic::Request::new(requests);
        if let Some(lease) = &self.lease {
            request
                .metadata_mut()
                .insert(WORKER_LEASE_HEADER, lease.clone());
        }
        let response = self.client.write(request).await?.into_inner();
        if response.committed_size != size {
            return Err(Status::data_loss(
                "coordinator acknowledged an incomplete upload",
            ));
        }
        Ok(())
    }

    fn resource(&self, prefix: &str, blob: &Blob) -> String {
        let name = format!("{prefix}blobs/{}/{}", blob.hash(), blob.size());
        if self.instance.is_empty() {
            name
        } else {
            format!("{}/{name}", self.instance)
        }
    }
}

fn io_status(error: std::io::Error) -> Status {
    match error.kind() {
        std::io::ErrorKind::NotFound => Status::not_found(error.to_string()),
        std::io::ErrorKind::AlreadyExists => Status::already_exists(error.to_string()),
        std::io::ErrorKind::StorageFull => Status::resource_exhausted(error.to_string()),
        _ => Status::internal(error.to_string()),
    }
}
