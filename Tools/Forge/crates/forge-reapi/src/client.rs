// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::HashSet;
use std::future::Future;
use std::net::IpAddr;
use std::path::PathBuf;
use std::time::Duration;

use bazel_remote_apis::google::{
    longrunning::{
        CancelOperationRequest, Operation, operation, operations_client::OperationsClient,
    },
    rpc,
};
use prost::Message;
use tonic::transport::{Certificate, Channel, ClientTlsConfig, Endpoint, Identity};
use tonic::{Code, Status};

use crate::reapi::{
    self, action_cache_client::ActionCacheClient, capabilities_client::CapabilitiesClient,
    content_addressable_storage_client::ContentAddressableStorageClient,
    execution_client::ExecutionClient,
};
use crate::{Blob, Blobs, RESTRICTED_POOL_HEADER};

const EXECUTE_RESPONSE: &str =
    "type.googleapis.com/build.bazel.remote.execution.v2.ExecuteResponse";
const DIGESTS_PER_REQUEST: usize = 4096;

#[derive(Clone, Debug)]
pub struct IdentityFiles {
    pub server_ca: PathBuf,
    pub certificate: PathBuf,
    pub key: PathBuf,
}

#[derive(Clone)]
pub struct Client {
    channel: Channel,
    instance: String,
}

impl Client {
    pub async fn connect(
        endpoint: String,
        instance: String,
        identity: Option<&IdentityFiles>,
    ) -> Result<Self, Status> {
        let mut endpoint = Endpoint::from_shared(endpoint)
            .map_err(|error| Status::invalid_argument(error.to_string()))?
            .connect_timeout(Duration::from_secs(5));
        let host = endpoint
            .uri()
            .host()
            .unwrap_or_default()
            .trim_matches(['[', ']']);
        let loopback =
            host == "localhost" || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback());
        match (endpoint.uri().scheme_str(), identity) {
            (Some("https"), Some(identity)) => {
                let tls = ClientTlsConfig::new()
                    .ca_certificate(Certificate::from_pem(
                        read_identity(&identity.server_ca).await?,
                    ))
                    .identity(Identity::from_pem(
                        read_identity(&identity.certificate).await?,
                        read_identity(&identity.key).await?,
                    ));
                endpoint = endpoint
                    .tls_config(tls)
                    .map_err(|error| Status::invalid_argument(error.to_string()))?;
            }
            (Some("http"), None) if loopback => {}
            _ => {
                return Err(Status::invalid_argument(
                    "REAPI requires HTTPS and a client identity outside loopback",
                ));
            }
        }
        let channel = endpoint
            .connect()
            .await
            .map_err(|error| Status::unavailable(error.to_string()))?;
        Ok(Self::new(channel, instance))
    }

    pub fn new(channel: Channel, instance: String) -> Self {
        Self { channel, instance }
    }

    pub fn blobs(&self) -> Blobs {
        Blobs::new(self.channel.clone(), self.instance.clone())
    }

    pub async fn capabilities(&self) -> Result<reapi::ServerCapabilities, Status> {
        Ok(self.capabilities_response().await?.into_inner())
    }

    pub async fn capabilities_for_pool(
        &self,
        restricted: bool,
    ) -> Result<reapi::ServerCapabilities, Status> {
        let response = self.capabilities_response().await?;
        match response.metadata().get(RESTRICTED_POOL_HEADER) {
            None if !restricted => {}
            Some(value) if restricted && value == "1" => {}
            _ => {
                return Err(Status::permission_denied(
                    "REAPI endpoint does not match the requested restricted pool policy",
                ));
            }
        }
        Ok(response.into_inner())
    }

    async fn capabilities_response(
        &self,
    ) -> Result<tonic::Response<reapi::ServerCapabilities>, Status> {
        CapabilitiesClient::new(self.channel.clone())
            .get_capabilities(unary(reapi::GetCapabilitiesRequest {
                instance_name: self.instance.clone(),
            }))
            .await
    }

    pub async fn cached(&self, action: &Blob) -> Result<Option<reapi::ActionResult>, Status> {
        match ActionCacheClient::new(self.channel.clone())
            .get_action_result(unary(reapi::GetActionResultRequest {
                instance_name: self.instance.clone(),
                action_digest: Some(action.digest().clone()),
                ..Default::default()
            }))
            .await
        {
            Ok(response) => Ok(Some(response.into_inner())),
            Err(status) if status.code() == Code::NotFound => Ok(None),
            Err(status) => Err(status),
        }
    }

    pub async fn missing(&self, blobs: &[Blob]) -> Result<HashSet<Blob>, Status> {
        let mut cas = ContentAddressableStorageClient::new(self.channel.clone());
        let mut absent = HashSet::new();
        for batch in blobs.chunks(DIGESTS_PER_REQUEST) {
            let requested: HashSet<_> = batch.iter().collect();
            let result = cas
                .find_missing_blobs(unary(reapi::FindMissingBlobsRequest {
                    instance_name: self.instance.clone(),
                    blob_digests: batch.iter().map(|blob| blob.digest().clone()).collect(),
                    ..Default::default()
                }))
                .await?
                .into_inner();
            for digest in result.missing_blob_digests {
                let digest = Blob::required(Some(digest))?;
                if !requested.contains(&digest) {
                    return Err(Status::data_loss(
                        "server reported an unrequested CAS digest",
                    ));
                }
                absent.insert(digest);
            }
        }
        Ok(absent)
    }

    pub async fn put_batch(&self, entries: Vec<(Blob, Vec<u8>)>) -> Result<(), Status> {
        if entries.is_empty() {
            return Ok(());
        }
        let expected: HashSet<_> = entries.iter().map(|(blob, _)| blob.clone()).collect();
        let result = ContentAddressableStorageClient::new(self.channel.clone())
            .batch_update_blobs(unary(reapi::BatchUpdateBlobsRequest {
                instance_name: self.instance.clone(),
                requests: entries
                    .into_iter()
                    .map(|(blob, data)| reapi::batch_update_blobs_request::Request {
                        digest: Some(blob.into_digest()),
                        data,
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            }))
            .await?
            .into_inner();
        let mut acknowledged = HashSet::new();
        for response in result.responses {
            let blob = Blob::required(response.digest)?;
            if !expected.contains(&blob) || !acknowledged.insert(blob) {
                return Err(Status::data_loss(
                    "unexpected acknowledgement for CAS upload",
                ));
            }
            if let Some(status) = response.status.filter(|status| status.code != 0) {
                return Err(rpc_status(status));
            }
        }
        if acknowledged != expected {
            return Err(Status::data_loss(
                "server did not acknowledge every CAS upload",
            ));
        }
        Ok(())
    }

    pub async fn execute(
        &self,
        action: &Blob,
        skip_cache_lookup: bool,
        mut on_update: impl FnMut(&Operation),
        stop: impl Future<Output = ()>,
    ) -> Result<reapi::ExecuteResponse, Status> {
        let mut execution = ExecutionClient::new(self.channel.clone());
        let request = reapi::ExecuteRequest {
            instance_name: self.instance.clone(),
            action_digest: Some(action.digest().clone()),
            skip_cache_lookup,
            ..Default::default()
        };
        let mut pending = String::new();
        let run = async {
            let mut reattached = 0;
            let mut stream = execution.execute(request.clone()).await?.into_inner();
            loop {
                match stream.message().await {
                    Ok(Some(operation)) => {
                        if !operation.name.is_empty() {
                            if !pending.is_empty() && pending != operation.name {
                                return Err(Status::data_loss(
                                    "execution server changed the operation name",
                                ));
                            }
                            pending.clone_from(&operation.name);
                        }
                        on_update(&operation);
                        if operation.done {
                            return finish(operation);
                        }
                        continue;
                    }
                    Ok(None) if pending.is_empty() => {
                        return Err(Status::data_loss(
                            "execution ended before the operation was named",
                        ));
                    }
                    Ok(None) => {}
                    Err(status) if !pending.is_empty() && reconnectable(&status) => {}
                    Err(status) => return Err(status),
                }
                loop {
                    if reattached >= 3 {
                        return Err(Status::unavailable(
                            "lost the operation stream after three attempts to reconnect",
                        ));
                    }
                    reattached += 1;
                    tokio::time::sleep(Duration::from_millis(100 * reattached)).await;
                    match execution
                        .wait_execution(reapi::WaitExecutionRequest {
                            name: pending.clone(),
                        })
                        .await
                    {
                        Ok(reply) => {
                            stream = reply.into_inner();
                            break;
                        }
                        Err(status) if status.code() == Code::NotFound => {
                            pending.clear();
                            stream = execution.execute(request.clone()).await?.into_inner();
                            break;
                        }
                        Err(status) if reconnectable(&status) => {}
                        Err(status) => return Err(status),
                    }
                }
            }
        };
        tokio::select! {
            response = run => response,
            _ = stop => {
                if !pending.is_empty() {
                    let mut operations = OperationsClient::new(self.channel.clone());
                    let mut cancel = tonic::Request::new(CancelOperationRequest { name: pending });
                    cancel.set_timeout(Duration::from_secs(2));
                    if let Err(error) = operations.cancel_operation(cancel).await {
                        tracing::debug!(%error, "remote action cancellation was not acknowledged");
                    }
                }
                Err(Status::cancelled("remote action cancelled"))
            }
        }
    }
}

async fn read_identity(path: &std::path::Path) -> Result<Vec<u8>, Status> {
    tokio::fs::read(path).await.map_err(|error| {
        Status::failed_precondition(format!("reading {}: {error}", path.display()))
    })
}

fn unary<T>(message: T) -> tonic::Request<T> {
    let mut request = tonic::Request::new(message);
    request.set_timeout(Duration::from_secs(30));
    request
}

fn reconnectable(status: &Status) -> bool {
    matches!(
        status.code(),
        Code::Unavailable | Code::DeadlineExceeded | Code::Cancelled
    )
}

fn finish(operation: Operation) -> Result<reapi::ExecuteResponse, Status> {
    match operation.result {
        Some(operation::Result::Response(response)) if response.type_url == EXECUTE_RESPONSE => {
            reapi::ExecuteResponse::decode(response.value.as_slice())
                .map_err(|_| Status::data_loss("invalid execution response"))
        }
        Some(operation::Result::Error(status)) => Err(rpc_status(status)),
        _ => Err(Status::data_loss(
            "completed execution lacks an ExecuteResponse",
        )),
    }
}

fn rpc_status(status: rpc::Status) -> Status {
    Status::with_details(
        Code::from_i32(status.code),
        status.message.clone(),
        status.encode_to_vec().into(),
    )
}
