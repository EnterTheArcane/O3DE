// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::{HashMap, HashSet};

use prost::Message;
use tokio_stream::StreamExt;
use tonic::{Code, Request, Response, Status};

use crate::cache::{Cache, directories, sha256_only};
use crate::reapi::{
    ActionResult, Digest, Directory, GetActionResultRequest, UpdateActionResultRequest,
    action_cache_server::ActionCache,
};
use crate::store::{BATCH_BYTES, Blob};

// Directory digests in a Tree refer to the original wire bytes of its embedded messages.
#[derive(Message)]
struct EncodedTree {
    #[prost(bytes, optional, tag = "1")]
    root: Option<Vec<u8>>,
    #[prost(bytes, repeated, tag = "2")]
    children: Vec<Vec<u8>>,
}

fn output_path(path: &str) -> Result<(), Status> {
    if path.contains(['\\', ':', '\0'])
        || path.split('/').any(|part| matches!(part, "" | "." | ".."))
    {
        return Err(Status::invalid_argument(
            "action result has an invalid output path",
        ));
    }
    Ok(())
}

fn symlink_target(target: &str) -> Result<(), Status> {
    if target.starts_with('/') || target.contains(['\\', ':', '\0']) {
        return Err(Status::invalid_argument(
            "absolute symlink targets are unavailable",
        ));
    }
    Ok(())
}

impl Cache {
    async fn verify_blob(&self, blob: &Blob) -> Result<(), Status> {
        if !self.store.contains(blob).await? {
            return Err(Status::not_found(
                "an action result references an absent CAS blob",
            ));
        }
        Ok(())
    }

    async fn verify_directory(&self, directory: &Directory) -> Result<(), Status> {
        for file in &directory.files {
            self.verify_blob(&Blob::required(file.digest.clone())?)
                .await?;
        }
        for symlink in &directory.symlinks {
            symlink_target(&symlink.target)?;
        }
        Ok(())
    }

    async fn verify_tree(&self, data: &[u8]) -> Result<(), Status> {
        let tree = EncodedTree::decode(data)
            .map_err(|_| Status::invalid_argument("CAS blob is not a Tree"))?;
        let root = tree
            .root
            .ok_or_else(|| Status::invalid_argument("Tree has no root"))?;
        let root_id = Blob::of(&root);
        let entries: HashMap<_, _> = tree
            .children
            .into_iter()
            .map(|data| (Blob::of(&data), data))
            .chain(std::iter::once((root_id.clone(), root)))
            .collect();
        let mut pending = vec![root_id];
        let mut visited = HashSet::new();
        while let Some(id) = pending.pop() {
            if !visited.insert(id.clone()) {
                continue;
            }
            let data = entries
                .get(&id)
                .ok_or_else(|| Status::invalid_argument("Tree is missing a child directory"))?;
            let directory = Directory::decode(data.as_slice())
                .map_err(|_| Status::invalid_argument("Tree contains an invalid Directory"))?;
            self.verify_directory(&directory).await?;
            for child in directory.directories {
                pending.push(Blob::required(child.digest)?);
            }
        }
        Ok(())
    }

    #[allow(deprecated)]
    pub(crate) async fn verify_result(&self, result: &ActionResult) -> Result<(), Status> {
        for file in &result.output_files {
            output_path(&file.path)?;
            self.verify_blob(&Blob::required(file.digest.clone())?)
                .await?;
        }
        for digest in [&result.stdout_digest, &result.stderr_digest]
            .into_iter()
            .flatten()
        {
            self.verify_blob(&Blob::required(Some(digest.clone()))?)
                .await?;
        }
        for item in &result.output_directories {
            if !item.path.is_empty() {
                output_path(&item.path)?;
            }
            if item.tree_digest.is_none() && item.root_directory_digest.is_none() {
                return Err(Status::invalid_argument(
                    "output directory has no tree digest",
                ));
            }
            if let Some(digest) = &item.tree_digest {
                let tree = self
                    .store
                    .read(&Blob::required(Some(digest.clone()))?, BATCH_BYTES)
                    .await?;
                self.verify_tree(&tree).await?;
            }
            if let Some(root) = &item.root_directory_digest {
                let mut children = directories(
                    self.store.clone(),
                    Blob::required(Some(root.clone()))?,
                    false,
                );
                while let Some(directory) = children.next().await {
                    self.verify_directory(&directory?.1).await?;
                }
            }
        }
        for symlink in result
            .output_symlinks
            .iter()
            .chain(&result.output_file_symlinks)
            .chain(&result.output_directory_symlinks)
        {
            output_path(&symlink.path)?;
            symlink_target(&symlink.target)?;
        }
        Ok(())
    }

    async fn store_inline(
        &self,
        data: &mut Vec<u8>,
        digest: &mut Option<Digest>,
    ) -> Result<(), Status> {
        if data.is_empty() {
            return Ok(());
        }
        let blob = match digest.clone() {
            Some(digest) => Blob::required(Some(digest))?,
            None => Blob::of(data),
        };
        self.upload_size(&blob)?;
        self.store.put(&blob, std::mem::take(data)).await?;
        *digest = Some(blob.into_digest());
        Ok(())
    }

    async fn inline(
        &self,
        digest: Option<Digest>,
        data: &mut Vec<u8>,
        budget: &mut u64,
    ) -> Result<(), Status> {
        if let Some(digest) = digest {
            let blob = Blob::required(Some(digest))?;
            // Leave room for the protobuf tag and length prefix.
            let size = blob.size() + 8;
            if size <= *budget {
                *data = self.store.read(&blob, *budget).await?;
                *budget -= size;
            }
        }
        Ok(())
    }

    pub(crate) async fn save_result(
        &self,
        action: &Blob,
        mut result: ActionResult,
        required: bool,
    ) -> Result<ActionResult, Status> {
        self.store_inline(&mut result.stdout_raw, &mut result.stdout_digest)
            .await?;
        self.store_inline(&mut result.stderr_raw, &mut result.stderr_digest)
            .await?;
        for file in &mut result.output_files {
            self.store_inline(&mut file.contents, &mut file.digest)
                .await?;
        }
        self.verify_result(&result).await.map_err(|error| {
            if error.code() == Code::NotFound {
                Status::failed_precondition(error.message())
            } else {
                error
            }
        })?;
        let bytes = result.encode_to_vec();
        let stored = if bytes.len() as u64 > BATCH_BYTES {
            Err(Status::resource_exhausted(
                "action result exceeds the cache size limit for metadata",
            ))
        } else {
            self.store.write_action(action, bytes).await
        };
        match stored {
            Err(error) if !required && error.code() == Code::ResourceExhausted => {
                tracing::debug!(%error, "returning result without an action cache entry");
            }
            result => result?,
        }
        Ok(result)
    }
}

#[tonic::async_trait]
impl ActionCache for Cache {
    async fn get_action_result(
        &self,
        request: Request<GetActionResultRequest>,
    ) -> Result<Response<ActionResult>, Status> {
        let request = request.into_inner();
        self.instance(&request.instance_name)?;
        sha256_only(request.digest_function)?;
        let action = Blob::required(request.action_digest)?;
        let data = self.store.read_action(&action).await?;
        let mut result = ActionResult::decode(data.as_slice())
            .map_err(|_| Status::data_loss("stored action result is invalid"))?;
        self.verify_result(&result).await?;
        let mut budget = BATCH_BYTES.saturating_sub(data.len() as u64);
        if request.inline_stdout {
            self.inline(
                result.stdout_digest.clone(),
                &mut result.stdout_raw,
                &mut budget,
            )
            .await?;
        }
        if request.inline_stderr {
            self.inline(
                result.stderr_digest.clone(),
                &mut result.stderr_raw,
                &mut budget,
            )
            .await?;
        }
        let requested: HashSet<_> = request
            .inline_output_files
            .iter()
            .map(String::as_str)
            .collect();
        for file in &mut result.output_files {
            if requested.contains(file.path.as_str()) {
                self.inline(file.digest.clone(), &mut file.contents, &mut budget)
                    .await?;
            }
        }
        Ok(Response::new(result))
    }

    async fn update_action_result(
        &self,
        request: Request<UpdateActionResultRequest>,
    ) -> Result<Response<ActionResult>, Status> {
        let request = request.into_inner();
        self.instance(&request.instance_name)?;
        sha256_only(request.digest_function)?;
        let action = Blob::required(request.action_digest)?;
        let result = request
            .action_result
            .ok_or_else(|| Status::invalid_argument("missing action result"))?;
        Ok(Response::new(
            self.save_result(&action, result, true).await?,
        ))
    }
}
