// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::fs;
use std::time::Duration;

use forge_reapi::{Blob, Client, InputTree};
use prost::Message;
use rcgen::{BasicConstraints, CertificateParams, ExtendedKeyUsagePurpose, IsCa, Issuer, KeyPair};
use tonic::Code;
use tonic::transport::{Channel, ClientTlsConfig, Endpoint};

use super::*;
use crate::reapi::{self, execution_client::ExecutionClient};
use crate::wire::{LeaseRequest, workers_client::WorkersClient};

struct Authority {
    pem: String,
    issuer: Issuer<'static, KeyPair>,
}

impl Authority {
    fn new(name: &str) -> Result<Self> {
        let mut params = CertificateParams::new([])?;
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        params
            .distinguished_name
            .push(rcgen::DnType::CommonName, name);
        let key = KeyPair::generate()?;
        let pem = params.self_signed(&key)?.pem();
        Ok(Self {
            pem,
            issuer: Issuer::new(params, key),
        })
    }

    fn leaf(&self, usage: ExtendedKeyUsagePurpose) -> Result<Identity> {
        let mut params = CertificateParams::new(["127.0.0.1".into()])?;
        params.extended_key_usages.push(usage);
        let key = KeyPair::generate()?;
        Ok(Identity::from_pem(
            params.signed_by(&key, &self.issuer)?.pem(),
            key.serialize_pem(),
        ))
    }
}

fn channel(endpoint: SocketAddr, server: &Authority, role: &Authority) -> Result<Channel> {
    Ok(Endpoint::from_shared(format!("https://{endpoint}"))?
        .timeout(Duration::from_secs(4))
        .tls_config(
            ClientTlsConfig::new()
                .ca_certificate(Certificate::from_pem(&server.pem))
                .identity(role.leaf(ExtendedKeyUsagePurpose::ClientAuth)?),
        )?
        .connect_lazy())
}

const CONFIG: &str = r#"[
    {
        "instance": "public",
        "listen": "127.0.0.1:0",
        "worker_listen": "127.0.0.1:0",
        "client_ca": "public-client.pem",
        "worker_ca": "public-worker.pem"
    },
    {
        "instance": "restricted/console",
        "listen": "127.0.0.1:0",
        "worker_listen": "127.0.0.1:0",
        "client_ca": "console-client.pem",
        "worker_ca": "console-worker.pem",
        "restricted": true
    }
]"#;

#[tokio::test]
async fn authenticated_pools_isolate_jobs_and_cas() -> Result<()> {
    let scratch = tempfile::tempdir()?;
    let directory = scratch.path();
    let server = Authority::new("server")?;
    let public_client = Authority::new("public client")?;
    let public_worker = Authority::new("public worker")?;
    let console_client = Authority::new("console client")?;
    let console_worker = Authority::new("console worker")?;
    for (name, certificate) in [
        ("public-client.pem", &public_client.pem),
        ("public-worker.pem", &public_worker.pem),
        ("console-client.pem", &console_client.pem),
        ("console-worker.pem", &console_worker.pem),
    ] {
        fs::write(directory.join(name), certificate)?;
    }
    let config = directory.join("pools.json");
    fs::write(&config, CONFIG)?;
    let identity = ServerIdentity(server.leaf(ExtendedKeyUsagePurpose::ServerAuth)?);
    let storage = directory.join("cache");
    let pools = PoolConfig::read(&config)
        .await?
        .bind(&storage, &identity, 1024 * 1024, None)
        .await?;
    let (public_client_addr, public_worker_addr) = pools[0].addresses()?;
    let (console_client_addr, console_worker_addr) = pools[1].addresses()?;
    let mut tasks = tokio::task::JoinSet::new();
    for pool in pools {
        tasks.spawn(pool.serve());
    }

    let public = Client::new(
        channel(public_client_addr, &server, &public_client)?,
        "public".into(),
    );
    let console_channel = channel(console_client_addr, &server, &console_client)?;
    let console = Client::new(console_channel.clone(), "restricted/console".into());
    assert!(
        public
            .capabilities_for_pool(false)
            .await?
            .execution_capabilities
            .is_some()
    );
    assert!(
        console
            .capabilities_for_pool(true)
            .await?
            .execution_capabilities
            .is_some()
    );
    assert_eq!(
        public.capabilities_for_pool(true).await.unwrap_err().code(),
        Code::PermissionDenied
    );
    assert_eq!(
        console
            .capabilities_for_pool(false)
            .await
            .unwrap_err()
            .code(),
        Code::PermissionDenied
    );
    let wrong_client = Client::new(
        channel(console_client_addr, &server, &public_client)?,
        "restricted/console".into(),
    );
    assert!(wrong_client.capabilities().await.is_err());
    let wrong_role = Client::new(
        channel(console_client_addr, &server, &console_worker)?,
        "restricted/console".into(),
    );
    assert!(wrong_role.capabilities().await.is_err());

    let secret = Blob::required(Some(
        console
            .blobs()
            .put_bytes(b"restricted fixture".to_vec())
            .await?,
    ))?;
    assert_eq!(
        public
            .blobs()
            .bytes(&secret, 1024)
            .await
            .unwrap_err()
            .code(),
        Code::NotFound
    );
    let wrong_instance = Client::new(
        channel(public_client_addr, &server, &public_client)?,
        "restricted/console".into(),
    );
    assert_eq!(
        wrong_instance
            .blobs()
            .bytes(&secret, 1024)
            .await
            .unwrap_err()
            .code(),
        Code::NotFound
    );

    let mut inputs = InputTree::default();
    inputs.file("Input.txt", secret.clone(), false)?;
    let tree = inputs.finish();
    console.put_batch(tree.directories).await?;
    let command = console
        .blobs()
        .put_bytes(
            reapi::Command {
                arguments: vec!["unused".into()],
                ..Default::default()
            }
            .encode_to_vec(),
        )
        .await?;
    let action = console
        .blobs()
        .put_bytes(
            reapi::Action {
                command_digest: Some(command),
                input_root_digest: Some(tree.root.into_digest()),
                ..Default::default()
            }
            .encode_to_vec(),
        )
        .await?;
    let mut execution = ExecutionClient::new(console_channel)
        .execute(reapi::ExecuteRequest {
            instance_name: "restricted/console".into(),
            action_digest: Some(action.clone()),
            ..Default::default()
        })
        .await?
        .into_inner();
    assert!(!execution.message().await?.expect("queued operation").done);

    let mut intruder = WorkersClient::new(channel(console_worker_addr, &server, &public_worker)?);
    assert!(intruder.lease(LeaseRequest::default()).await.is_err());
    let mut ordinary_worker =
        WorkersClient::new(channel(public_worker_addr, &server, &public_worker)?);
    assert!(
        tokio::time::timeout(
            Duration::from_millis(150),
            ordinary_worker.lease(LeaseRequest::default())
        )
        .await
        .is_err()
    );
    let worker_channel = channel(console_worker_addr, &server, &console_worker)?;
    let work = WorkersClient::new(worker_channel.clone())
        .lease(LeaseRequest::default())
        .await?
        .into_inner();
    assert_eq!(work.instance_name, "restricted/console");
    assert_eq!(
        reapi::Digest::decode(work.action_digest.as_slice())?,
        action
    );
    assert_eq!(
        Client::new(worker_channel, work.instance_name)
            .blobs()
            .bytes(&secret, 1024)
            .await?,
        b"restricted fixture"
    );

    tasks.shutdown().await;
    let reopened = Cache::open(&storage, "restricted/console".into(), 1024 * 1024, None)?;
    assert!(!reopened.store.contains(&secret).await?);
    Ok(())
}

#[tokio::test]
async fn a_reissued_ca_key_cannot_join_two_pools() -> Result<()> {
    let scratch = tempfile::tempdir()?;
    let authority = Authority::new("original")?;
    let mut params = CertificateParams::new([])?;
    params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    params
        .distinguished_name
        .push(rcgen::DnType::CommonName, "reissued");
    let reissued = params.self_signed(authority.issuer.key())?.pem();
    assert_ne!(authority.pem, reissued);
    assert_eq!(
        trust_keys(authority.pem.as_bytes())?,
        trust_keys(reissued.as_bytes())?
    );
    let config = scratch.path().join("pools.json");
    fs::write(&config, CONFIG)?;
    fs::write(scratch.path().join("public-client.pem"), &authority.pem)?;
    fs::write(
        scratch.path().join("public-worker.pem"),
        Authority::new("public worker")?.pem,
    )?;
    fs::write(scratch.path().join("console-client.pem"), reissued)?;
    fs::write(
        scratch.path().join("console-worker.pem"),
        Authority::new("console worker")?.pem,
    )?;
    let identity = ServerIdentity(authority.leaf(ExtendedKeyUsagePurpose::ServerAuth)?);
    let result = PoolConfig::read(&config)
        .await?
        .bind(scratch.path(), &identity, 1024, None)
        .await;
    assert_eq!(
        result.err().expect("shared CA was accepted").to_string(),
        "each pool listener requires distinct CA keys"
    );
    assert!(!scratch.path().join("Instances").exists());
    Ok(())
}
