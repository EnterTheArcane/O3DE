// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::path::Path;

use bazel_remote_apis::google::bytestream::{
    QueryWriteStatusRequest, ReadRequest, WriteRequest, byte_stream_client::ByteStreamClient,
};
use prost::Message;
use reapi::action_cache_client::ActionCacheClient;
use reapi::capabilities_client::CapabilitiesClient;
use reapi::content_addressable_storage_client::ContentAddressableStorageClient;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tonic::{
    Code,
    transport::{Channel, Endpoint},
};

use crate::reapi::{self, *};
use crate::store::{BATCH_BYTES, Blob};
use crate::{Cache, Coordinator, Result, TcpListenerStream, services};

const INSTANCE: &str = "test/windows";

struct CoordinatorFixture {
    channel: Channel,
    shutdown: oneshot::Sender<()>,
    task: JoinHandle<std::result::Result<(), tonic::transport::Error>>,
    cache: Cache,
}

impl CoordinatorFixture {
    async fn start(directory: &Path, name: &str) -> Result<Self> {
        let cache = Cache::open(directory, name.to_owned(), 32 * 1024 * 1024)?;
        let server = services(cache.clone(), None)?;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let address = listener.local_addr()?;
        let (shutdown, stopped) = oneshot::channel();
        let task = tokio::spawn(server.serve_with_incoming_shutdown(
            TcpListenerStream::new(listener),
            async {
                let _ = stopped.await;
            },
        ));
        let channel = Endpoint::from_shared(format!("http://{address}"))?
            .connect()
            .await?;
        Ok(Self {
            channel,
            shutdown,
            task,
            cache,
        })
    }

    async fn stop(self) -> Result<()> {
        drop(self.channel);
        self.shutdown.send(()).expect("coordinator already exited");
        self.task.await??;
        Ok(())
    }
}

#[tokio::test]
async fn batches_verify_integrity_and_do_not_cross_instances() -> Result<()> {
    let root = tempfile::tempdir()?;
    let windows = CoordinatorFixture::start(root.path(), INSTANCE).await?;
    let linux = CoordinatorFixture::start(root.path(), "test/linux").await?;
    let mut client = ContentAddressableStorageClient::new(windows.channel.clone());
    let mut capabilities = CapabilitiesClient::new(windows.channel.clone());
    let response = capabilities
        .get_capabilities(GetCapabilitiesRequest {
            instance_name: INSTANCE.into(),
        })
        .await?
        .into_inner();
    assert!(response.execution_capabilities.is_none());
    assert_eq!(
        response
            .cache_capabilities
            .unwrap()
            .max_batch_total_size_bytes,
        BATCH_BYTES as i64
    );
    let data = b"object from an isolated checkout".to_vec();
    let digest = Blob::of(&data).into_digest();
    let response = client
        .batch_update_blobs(BatchUpdateBlobsRequest {
            instance_name: INSTANCE.into(),
            requests: vec![batch_update_blobs_request::Request {
                digest: Some(digest.clone()),
                data: b"bad bytes".to_vec(),
                ..Default::default()
            }],
            ..Default::default()
        })
        .await?
        .into_inner();
    assert_eq!(
        response.responses[0].status.as_ref().unwrap().code,
        Code::InvalidArgument as i32
    );
    let request = FindMissingBlobsRequest {
        instance_name: INSTANCE.into(),
        blob_digests: vec![digest.clone()],
        ..Default::default()
    };
    assert_eq!(
        client
            .find_missing_blobs(request.clone())
            .await?
            .into_inner()
            .missing_blob_digests,
        [digest.clone()]
    );
    let response = client
        .batch_update_blobs(BatchUpdateBlobsRequest {
            instance_name: INSTANCE.into(),
            requests: vec![batch_update_blobs_request::Request {
                digest: Some(digest.clone()),
                data: data.clone(),
                ..Default::default()
            }],
            ..Default::default()
        })
        .await?
        .into_inner();
    assert_eq!(
        response.responses[0].status.as_ref().unwrap().code,
        Code::Ok as i32
    );
    assert!(
        client
            .find_missing_blobs(request.clone())
            .await?
            .into_inner()
            .missing_blob_digests
            .is_empty()
    );
    let response = client
        .batch_read_blobs(BatchReadBlobsRequest {
            instance_name: INSTANCE.into(),
            digests: vec![digest.clone()],
            ..Default::default()
        })
        .await?
        .into_inner();
    assert_eq!(response.responses[0].data, data);
    let mut isolated = ContentAddressableStorageClient::new(linux.channel.clone());
    assert_eq!(
        isolated
            .find_missing_blobs(request.clone())
            .await
            .unwrap_err()
            .code(),
        Code::NotFound
    );
    let other_instance = FindMissingBlobsRequest {
        instance_name: "test/linux".into(),
        ..request
    };
    assert_eq!(
        isolated
            .find_missing_blobs(other_instance)
            .await?
            .into_inner()
            .missing_blob_digests,
        [digest]
    );
    drop((client, capabilities, isolated));
    windows.stop().await?;
    linux.stop().await
}

#[tokio::test]
async fn bytestream_resumes_after_coordinator_restart() -> Result<()> {
    let root = tempfile::tempdir()?;
    let coordinator = CoordinatorFixture::start(root.path(), INSTANCE).await?;
    let mut stream = ByteStreamClient::new(coordinator.channel.clone());
    let data: Vec<u8> = (0..3 * 1024 * 1024).map(|i| (i % 251) as u8).collect();
    let digest = Blob::of(&data).into_digest();
    let blob = format!("{INSTANCE}/blobs/{}/{}", digest.hash, digest.size_bytes);
    let upload = format!(
        "{INSTANCE}/uploads/Transfer-01/blobs/{}/{}",
        digest.hash, digest.size_bytes
    );
    let prefix = 256 * 1024;
    let incomplete = WriteRequest {
        resource_name: upload.clone(),
        data: data[..prefix].to_vec(),
        ..Default::default()
    };
    assert_eq!(
        stream
            .write(tokio_stream::iter([incomplete]))
            .await
            .unwrap_err()
            .code(),
        Code::InvalidArgument
    );
    drop(stream);
    coordinator.stop().await?;

    let coordinator = CoordinatorFixture::start(root.path(), INSTANCE).await?;
    let mut stream = ByteStreamClient::new(coordinator.channel.clone());
    let query = QueryWriteStatusRequest {
        resource_name: upload.clone(),
    };
    let status = stream.query_write_status(query.clone()).await?.into_inner();
    assert_eq!(status.committed_size, prefix as i64);
    assert!(!status.complete);
    let incorrect = WriteRequest {
        resource_name: upload.clone(),
        data: vec![1],
        ..Default::default()
    };
    assert_eq!(
        stream
            .write(tokio_stream::iter([incorrect]))
            .await
            .unwrap_err()
            .code(),
        Code::OutOfRange
    );
    let rest = WriteRequest {
        resource_name: upload,
        write_offset: prefix as i64,
        data: data[prefix..].to_vec(),
        finish_write: true,
    };
    assert_eq!(
        stream
            .write(tokio_stream::iter([rest]))
            .await?
            .into_inner()
            .committed_size,
        data.len() as i64
    );
    assert!(
        stream
            .query_write_status(query)
            .await?
            .into_inner()
            .complete
    );
    let offset = (prefix - 25) as i64;
    let limit = 600_000i64;
    let mut read = stream
        .read(ReadRequest {
            resource_name: blob,
            read_offset: offset,
            read_limit: limit,
        })
        .await?
        .into_inner();
    let mut received = Vec::new();
    let mut frames = 0;
    while let Some(chunk) = read.message().await? {
        frames += 1;
        received.extend(chunk.data);
    }
    assert!(frames > 1);
    assert_eq!(received, data[offset as usize..(offset + limit) as usize]);
    drop((read, stream));
    coordinator.stop().await
}

#[tokio::test]
async fn paginated_trees_and_action_results_share_one_store() -> Result<()> {
    let root = tempfile::tempdir()?;
    let server = CoordinatorFixture::start(root.path(), INSTANCE).await?;
    let mut client = ContentAddressableStorageClient::new(server.channel.clone());
    let mut actions = ActionCacheClient::new(server.channel.clone());
    let output = b"compiled".to_vec();
    let output_id = Blob::of(&output);
    server.cache.store.put(&output_id, output.clone()).await?;
    let child = Directory {
        files: vec![FileNode {
            name: "object.o".into(),
            digest: Some(output_id.clone().into_digest()),
            ..Default::default()
        }],
        ..Default::default()
    };
    let child_bytes = child.encode_to_vec();
    let child_id = Blob::of(&child_bytes);
    server.cache.store.put(&child_id, child_bytes).await?;
    let directory = Directory {
        directories: vec![DirectoryNode {
            name: "objects".into(),
            digest: Some(child_id.into_digest()),
        }],
        ..Default::default()
    };
    let directory_bytes = directory.encode_to_vec();
    let directory_id = Blob::of(&directory_bytes);
    server
        .cache
        .store
        .put(&directory_id, directory_bytes)
        .await?;
    let mut get = GetTreeRequest {
        instance_name: INSTANCE.into(),
        root_digest: Some(directory_id.clone().into_digest()),
        page_size: 1,
        ..Default::default()
    };
    let mut tree = client.get_tree(get.clone()).await?.into_inner();
    let page = tree.message().await?.unwrap();
    assert_eq!(page.directories, [directory.clone()]);
    assert!(!page.next_page_token.is_empty());
    get.page_token = page.next_page_token;
    drop(tree);
    let mut resumed = client.get_tree(get).await?.into_inner();
    assert_eq!(
        resumed.message().await?.unwrap().directories,
        [child.clone()]
    );
    assert!(resumed.message().await?.is_none());

    let key = Blob::of(b"hermetic action key").into_digest();
    let mut result = ActionResult {
        stdout_raw: b"compilation diagnostics".to_vec(),
        output_files: vec![OutputFile {
            path: "object.o".into(),
            digest: Some(output_id.clone().into_digest()),
            ..Default::default()
        }],
        output_directories: vec![OutputDirectory {
            path: "debug".into(),
            root_directory_digest: Some(directory_id.into_digest()),
            ..Default::default()
        }],
        ..Default::default()
    };
    let update = |action_result| UpdateActionResultRequest {
        instance_name: INSTANCE.into(),
        action_digest: Some(key.clone()),
        action_result: Some(action_result),
        ..Default::default()
    };
    actions.update_action_result(update(result.clone())).await?;
    let incomplete_tree = Tree {
        root: Some(directory.clone()),
        children: vec![],
    }
    .encode_to_vec();
    let incomplete_id = Blob::of(&incomplete_tree);
    server
        .cache
        .store
        .put(&incomplete_id, incomplete_tree)
        .await?;
    let mut tree_result = result.clone();
    tree_result.output_directories[0].root_directory_digest = None;
    tree_result.output_directories[0].tree_digest = Some(incomplete_id.into_digest());
    assert_eq!(
        actions
            .update_action_result(update(tree_result.clone()))
            .await
            .unwrap_err()
            .code(),
        Code::InvalidArgument
    );
    let complete_tree = Tree {
        root: Some(directory),
        children: vec![child],
    }
    .encode_to_vec();
    let complete_id = Blob::of(&complete_tree);
    server.cache.store.put(&complete_id, complete_tree).await?;
    tree_result.output_directories[0].tree_digest = Some(complete_id.into_digest());
    actions.update_action_result(update(tree_result)).await?;
    let fetch = GetActionResultRequest {
        instance_name: INSTANCE.into(),
        action_digest: Some(key.clone()),
        inline_stdout: true,
        inline_output_files: vec!["object.o".into()],
        ..Default::default()
    };
    let hit = actions.get_action_result(fetch.clone()).await?.into_inner();
    assert_eq!(hit.stdout_raw, result.stdout_raw);
    assert_eq!(hit.output_files[0].contents, output);
    result.output_files[0].path = "../outside".into();
    assert_eq!(
        actions
            .update_action_result(update(result))
            .await
            .unwrap_err()
            .code(),
        Code::InvalidArgument
    );
    tokio::fs::remove_file(server.cache.store.blob_path(&output_id)).await?;
    assert_eq!(
        actions.get_action_result(fetch).await.unwrap_err().code(),
        Code::NotFound
    );
    drop((resumed, actions, client));
    server.stop().await
}

#[tokio::test]
async fn non_loopback_listener_requires_client_authentication() -> Result<()> {
    let root = tempfile::tempdir()?;
    let options = Coordinator {
        listen: "0.0.0.0:0".parse()?,
        storage: root.path().into(),
        instance: "".into(),
        max_blob_bytes: 1,
        tls_cert: None,
        tls_key: None,
        client_ca: None,
    };
    assert!(options.run().await.is_err());
    assert!(std::fs::read_dir(root.path())?.next().is_none());
    Ok(())
}
