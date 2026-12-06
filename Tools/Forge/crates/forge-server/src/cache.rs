// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::HashSet;
use std::io;
use std::path::Path;
use std::sync::Arc;

use bazel_remote_apis::build::bazel::semver::SemVer;
use bazel_remote_apis::google::rpc;
use prost::Message;
use tonic::{Code, Request, Response, Status, Streaming};

use crate::Responses;
use crate::disk_limit::ACCOUNTING_BLOCK;
use crate::reapi::*;
use crate::store::{BATCH_BYTES, Blob, Store};

#[derive(Clone)]
pub(crate) struct Cache {
    pub(crate) store: Arc<Store>,
    pub(crate) name: Arc<str>,
    max_blob_bytes: i64,
    pub(crate) execution_enabled: bool,
    pub(crate) worker_uploads: bool,
    pub(crate) restricted: bool,
}

impl Cache {
    pub(crate) fn open(
        dir: &Path,
        name: String,
        max_blob_bytes: i64,
        max_cache_bytes: Option<u64>,
    ) -> io::Result<Self> {
        if !name.is_empty()
            && name.split('/').any(|part| {
                matches!(
                    part,
                    "" | "." | ".." | "uploads" | "blobs" | "compressed-blobs"
                ) || part.contains('\\')
                    || part.chars().any(char::is_control)
            })
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid REAPI instance name",
            ));
        }
        if max_cache_bytes.is_some_and(|bytes| bytes < ACCOUNTING_BLOCK) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "cache capacity must hold at least one block",
            ));
        }
        let max_blob_bytes = max_cache_bytes.map_or(max_blob_bytes, |bytes| {
            max_blob_bytes
                .min(i64::try_from(bytes / ACCOUNTING_BLOCK * ACCOUNTING_BLOCK).unwrap_or(i64::MAX))
        });
        let store = Arc::new(Store::open(dir, &name, max_cache_bytes)?);
        Ok(Self {
            store,
            name: name.into(),
            max_blob_bytes,
            execution_enabled: false,
            worker_uploads: false,
            restricted: false,
        })
    }

    pub(crate) fn instance(&self, instance: &str) -> Result<(), Status> {
        if self.name.as_ref() == instance {
            return Ok(());
        }
        Err(Status::not_found("REAPI instance is absent"))
    }

    pub(crate) fn upload_size(&self, blob: &Blob) -> Result<(), Status> {
        if blob.size() > self.max_blob_bytes as u64 {
            return Err(Status::invalid_argument("blob exceeds maximum upload size"));
        }
        Ok(())
    }
}

pub(crate) fn sha256_only(function: i32) -> Result<(), Status> {
    match digest_function::Value::try_from(function) {
        Ok(digest_function::Value::Unknown | digest_function::Value::Sha256) => Ok(()),
        _ => Err(Status::invalid_argument(
            "only SHA-256 digests are supported",
        )),
    }
}

pub(crate) fn directories(
    store: Arc<Store>,
    root: Blob,
    omit_missing: bool,
) -> Responses<(Blob, Directory)> {
    Box::pin(async_stream::try_stream! {
        let mut pending = vec![root.clone()];
        let mut visited = HashSet::new();
        while let Some(id) = pending.pop() {
            if !visited.insert(id.clone()) { continue; }
            let data = match store.read(&id, BATCH_BYTES).await {
                Err(status) if status.code() == Code::NotFound && omit_missing && id != root => continue,
                result => result?,
            };
            let directory = Directory::decode(data.as_slice())
                .map_err(|_| Status::invalid_argument("CAS blob is not a Directory"))?;
            for child in directory.directories.iter().rev() {
                pending.push(Blob::required(child.digest.clone())?);
            }
            yield (id, directory);
        }
    })
}

fn batch_size(sizes: impl IntoIterator<Item = u64>) -> Result<(), Status> {
    let size = sizes.into_iter().fold(0u64, u64::saturating_add);
    if size > BATCH_BYTES {
        return Err(Status::invalid_argument(
            "batch exceeds maximum size, use ByteStream",
        ));
    }
    Ok(())
}

fn result_status(result: Result<(), Status>) -> Option<rpc::Status> {
    let (code, message) = match result {
        Ok(()) => (Code::Ok, String::new()),
        Err(status) => (status.code(), status.message().to_owned()),
    };
    Some(rpc::Status {
        code: code as i32,
        message,
        details: vec![],
    })
}

#[tonic::async_trait]
impl capabilities_server::Capabilities for Cache {
    async fn get_capabilities(
        &self,
        request: Request<GetCapabilitiesRequest>,
    ) -> Result<Response<ServerCapabilities>, Status> {
        self.instance(&request.into_inner().instance_name)?;
        let sha256 = digest_function::Value::Sha256 as i32;
        let mut response = Response::new(ServerCapabilities {
            cache_capabilities: Some(CacheCapabilities {
                digest_functions: vec![sha256],
                action_cache_update_capabilities: Some(ActionCacheUpdateCapabilities {
                    update_enabled: true,
                }),
                max_batch_total_size_bytes: BATCH_BYTES.min(self.max_blob_bytes as u64) as i64,
                max_cas_blob_size_bytes: self.max_blob_bytes,
                symlink_absolute_path_strategy: symlink_absolute_path_strategy::Value::Disallowed
                    as i32,
                ..Default::default()
            }),
            execution_capabilities: self.execution_enabled.then(|| ExecutionCapabilities {
                digest_function: sha256,
                digest_functions: vec![sha256],
                exec_enabled: true,
                ..Default::default()
            }),
            low_api_version: Some(SemVer {
                major: 2,
                ..Default::default()
            }),
            high_api_version: Some(SemVer {
                major: 2,
                minor: 3,
                ..Default::default()
            }),
            ..Default::default()
        });
        if self.restricted {
            response.metadata_mut().insert(
                forge_reapi::RESTRICTED_POOL_HEADER,
                tonic::metadata::MetadataValue::from_static("1"),
            );
        }
        Ok(response)
    }
}

#[tonic::async_trait]
impl content_addressable_storage_server::ContentAddressableStorage for Cache {
    async fn find_missing_blobs(
        &self,
        request: Request<FindMissingBlobsRequest>,
    ) -> Result<Response<FindMissingBlobsResponse>, Status> {
        let request = request.into_inner();
        self.instance(&request.instance_name)?;
        sha256_only(request.digest_function)?;
        let mut missing_blob_digests = Vec::new();
        for digest in request.blob_digests {
            let blob = Blob::required(Some(digest))?;
            if !self.store.contains(&blob).await? {
                missing_blob_digests.push(blob.into_digest());
            }
        }
        Ok(Response::new(FindMissingBlobsResponse {
            missing_blob_digests,
        }))
    }

    async fn batch_update_blobs(
        &self,
        request: Request<BatchUpdateBlobsRequest>,
    ) -> Result<Response<BatchUpdateBlobsResponse>, Status> {
        if self.worker_uploads {
            return Err(Status::permission_denied(
                "workers upload results through ByteStream with a work lease",
            ));
        }
        let request = request.into_inner();
        self.instance(&request.instance_name)?;
        sha256_only(request.digest_function)?;
        batch_size(request.requests.iter().map(|entry| entry.data.len() as u64))?;
        let mut responses = Vec::with_capacity(request.requests.len());
        for entry in request.requests {
            let result = async {
                if entry.compressor != compressor::Value::Identity as i32 {
                    return Err(Status::invalid_argument("unsupported blob compressor"));
                }
                let blob = Blob::required(entry.digest.clone())?;
                self.upload_size(&blob)?;
                self.store.put(&blob, entry.data).await
            }
            .await;
            responses.push(batch_update_blobs_response::Response {
                digest: entry.digest,
                status: result_status(result),
            });
        }
        Ok(Response::new(BatchUpdateBlobsResponse { responses }))
    }

    async fn batch_read_blobs(
        &self,
        request: Request<BatchReadBlobsRequest>,
    ) -> Result<Response<BatchReadBlobsResponse>, Status> {
        let request = request.into_inner();
        self.instance(&request.instance_name)?;
        sha256_only(request.digest_function)?;
        batch_size(
            request
                .digests
                .iter()
                .filter_map(|digest| digest.size_bytes.try_into().ok()),
        )?;
        let mut responses = Vec::with_capacity(request.digests.len());
        for digest in request.digests {
            let result = match Blob::required(Some(digest.clone())) {
                Ok(blob) => self.store.read(&blob, BATCH_BYTES).await,
                Err(error) => Err(error),
            };
            let (data, result) = match result {
                Ok(data) => (data, Ok(())),
                Err(error) => (Vec::new(), Err(error)),
            };
            responses.push(batch_read_blobs_response::Response {
                digest: Some(digest),
                data,
                status: result_status(result),
                compressor: compressor::Value::Identity as i32,
            });
        }
        Ok(Response::new(BatchReadBlobsResponse { responses }))
    }

    type GetTreeStream = Responses<GetTreeResponse>;

    async fn get_tree(
        &self,
        request: Request<GetTreeRequest>,
    ) -> Result<Response<Self::GetTreeStream>, Status> {
        let request = request.into_inner();
        self.instance(&request.instance_name)?;
        sha256_only(request.digest_function)?;
        let root = Blob::required(request.root_digest)?;
        if !self.store.contains(&root).await? {
            return Err(Status::not_found("tree root is absent"));
        }
        let prefix = format!("{}:", root.hash());
        let page_size = match request.page_size {
            0 => 128,
            count if count > 0 => count.min(128) as usize,
            _ => return Err(Status::invalid_argument("negative page size")),
        };
        let mut resume = if request.page_token.is_empty() {
            None
        } else {
            Some(
                request
                    .page_token
                    .strip_prefix(&prefix)
                    .and_then(|token| token.split_once(':'))
                    .and_then(|(hash, size)| Blob::new(hash.to_owned(), size.parse().ok()?).ok())
                    .ok_or_else(|| Status::invalid_argument("malformed tree page token"))?,
            )
        };
        let mut directories = directories(self.store.clone(), root, true);
        let stream = async_stream::try_stream! {
            use tokio_stream::StreamExt;
            let mut page = GetTreeResponse::default();
            let mut bytes = 0u64;
            while let Some(directory) = directories.next().await {
                let (id, directory) = directory?;
                if let Some(previous) = &resume {
                    if *previous == id { resume = None; }
                    continue;
                }
                let size = id.size() + 8;
                if !page.directories.is_empty() && (page.directories.len() == page_size || bytes + size > BATCH_BYTES) {
                    yield std::mem::take(&mut page);
                    bytes = 0;
                }
                bytes += size;
                page.next_page_token = format!("{prefix}{}:{}", id.hash(), id.size());
                page.directories.push(directory);
            }
            if resume.is_some() { Err(Status::invalid_argument("tree page no longer exists"))?; }
            if !page.directories.is_empty() {
                page.next_page_token.clear();
                yield page;
            }
        };
        Ok(Response::new(Box::pin(stream)))
    }

    async fn split_blob(
        &self,
        _: Request<SplitBlobRequest>,
    ) -> Result<Response<SplitBlobResponse>, Status> {
        Err(Status::unimplemented("chunk mappings are unavailable"))
    }

    async fn splice_blob(
        &self,
        _: Request<SpliceBlobRequest>,
    ) -> Result<Response<SpliceBlobResponse>, Status> {
        Err(Status::unimplemented("chunk mappings are unavailable"))
    }

    type GetChunkMappingStream = Responses<GetChunkMappingResponse>;

    async fn get_chunk_mapping(
        &self,
        _: Request<GetChunkMappingRequest>,
    ) -> Result<Response<Self::GetChunkMappingStream>, Status> {
        Err(Status::unimplemented("chunk mappings are unavailable"))
    }

    async fn register_chunk_mapping(
        &self,
        _: Request<Streaming<RegisterChunkMappingRequest>>,
    ) -> Result<Response<RegisterChunkMappingResponse>, Status> {
        Err(Status::unimplemented("chunk mappings are unavailable"))
    }
}
