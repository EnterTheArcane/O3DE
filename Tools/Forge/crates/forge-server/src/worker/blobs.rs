// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::path::Path;

use bazel_remote_apis::google::bytestream::{
    ReadRequest, WriteRequest, byte_stream_client::ByteStreamClient,
};
use prost::Message;
use sha2::{Digest, Sha256};
use tokio::fs::{File, OpenOptions};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncSeekExt, AsyncWrite, AsyncWriteExt};
use tonic::transport::Channel;
use tonic::{Code, Status};
use uuid::Uuid;

use crate::execution::missing_blob;
use crate::reapi;
use crate::store::{BATCH_BYTES, Blob, CHUNK_BYTES, digest_hex, storage_error};

pub(super) struct Blobs {
    client: ByteStreamClient<Channel>,
    instance: String,
}

impl Blobs {
    pub(super) fn new(channel: Channel, instance: String) -> Self {
        Self {
            client: ByteStreamClient::new(channel),
            instance,
        }
    }

    pub(super) async fn metadata<T: Message + Default>(&mut self, blob: Blob) -> Result<T, Status> {
        if blob.size() > BATCH_BYTES {
            return Err(Status::resource_exhausted(
                "action metadata exceeds maximum size",
            ));
        }
        let mut data = Vec::with_capacity(blob.size() as usize);
        self.download(&blob, &mut data).await?;
        T::decode(data.as_slice()).map_err(|_| Status::invalid_argument("invalid action metadata"))
    }

    pub(super) async fn file(&mut self, blob: Blob, path: &Path) -> Result<(), Status> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .await
            .map_err(storage_error)?;
        self.download(&blob, &mut file).await?;
        file.flush().await.map_err(storage_error)
    }

    async fn download(
        &mut self,
        blob: &Blob,
        out: &mut (impl AsyncWrite + Unpin),
    ) -> Result<(), Status> {
        let request = ReadRequest {
            resource_name: self.resource("", blob),
            read_offset: 0,
            read_limit: 0,
        };
        let mut stream = self
            .client
            .read(request)
            .await
            .map_err(|error| {
                if error.code() == Code::NotFound {
                    missing_blob(blob)
                } else {
                    error
                }
            })?
            .into_inner();
        let mut hash = Sha256::new();
        let mut size = 0u64;
        while let Some(response) = stream.message().await? {
            size = size.saturating_add(response.data.len() as u64);
            if size > blob.size() {
                return Err(Status::data_loss("download exceeded digest size"));
            }
            hash.update(&response.data);
            out.write_all(&response.data).await.map_err(storage_error)?;
        }
        if size != blob.size() || digest_hex(&hash.finalize()) != blob.hash() {
            return Err(Status::data_loss("download did not match its digest"));
        }
        Ok(())
    }

    pub(super) async fn put_bytes(&mut self, data: Vec<u8>) -> Result<reapi::Digest, Status> {
        let blob = Blob::of(&data);
        self.upload(blob, std::io::Cursor::new(data)).await
    }

    pub(super) async fn put_file(&mut self, path: &Path) -> Result<reapi::Digest, Status> {
        let mut file = File::open(path).await.map_err(storage_error)?;
        let mut chunk = vec![0; CHUNK_BYTES];
        let mut hash = Sha256::new();
        let mut size = 0i64;
        loop {
            let count = file.read(&mut chunk).await.map_err(storage_error)?;
            if count == 0 {
                break;
            }
            size += count as i64;
            hash.update(&chunk[..count]);
        }
        file.rewind().await.map_err(storage_error)?;
        self.upload(Blob::new(digest_hex(&hash.finalize()), size)?, file)
            .await
    }

    async fn upload(
        &mut self,
        blob: Blob,
        mut data: impl AsyncRead + Send + Unpin + 'static,
    ) -> Result<reapi::Digest, Status> {
        let digest = blob.clone().into_digest();
        let size = digest.size_bytes;
        if size == 0 {
            return Ok(digest);
        }
        let mut resource = self.resource(&format!("uploads/{}/", Uuid::new_v4()), &blob);
        let requests = async_stream::stream! {
            let mut offset = 0;
            while offset < size {
                let count = (size - offset).min(CHUNK_BYTES as i64) as usize;
                let mut chunk = vec![0; count];
                if let Err(error) = data.read_exact(&mut chunk).await {
                    tracing::warn!(%error, "could not read worker output for upload");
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
        let response = self.client.write(requests).await?.into_inner();
        if response.committed_size != size {
            return Err(Status::data_loss(
                "coordinator acknowledged an incomplete upload",
            ));
        }
        Ok(digest)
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
