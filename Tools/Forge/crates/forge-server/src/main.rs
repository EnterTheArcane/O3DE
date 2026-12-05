// SPDX-License-Identifier: Apache-2.0 OR MIT

mod action_cache;
mod byte_stream;
mod cache;
mod disk_limit;
mod execution;
mod store;
#[cfg(test)]
mod tests;
mod worker;
mod wire {
    tonic::include_proto!("forge.worker.v1");
}

use std::collections::HashSet;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::pin::Pin;
use std::process::ExitCode;

use bazel_remote_apis::build::bazel::remote::execution::v2 as reapi;
use bazel_remote_apis::google::bytestream::byte_stream_server::ByteStreamServer;
use bazel_remote_apis::google::longrunning::operations_server::OperationsServer;
use clap::{Parser, Subcommand};
use reapi::action_cache_server::ActionCacheServer;
use reapi::capabilities_server::CapabilitiesServer;
use reapi::content_addressable_storage_server::ContentAddressableStorageServer;
use reapi::execution_server::ExecutionServer;
use rustls::pki_types::{CertificateDer, pem::PemObject};
use tokio_stream::Stream;
use tokio_stream::wrappers::TcpListenerStream;
use tonic::Status;
use tonic::transport::server::Router;
use tonic::transport::{Certificate, Identity, Server, ServerTlsConfig};

use crate::cache::Cache;
use crate::execution::Execution;
use crate::wire::workers_server::WorkersServer;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
type Responses<T> = Pin<Box<dyn Stream<Item = std::result::Result<T, Status>> + Send>>;

#[derive(Parser)]
#[command(about = "Forge build services")]
struct Cli {
    #[command(subcommand)]
    mode: Mode,
}

#[derive(Subcommand)]
enum Mode {
    /// Serve an isolated build cache and coordinate execution when workers are configured.
    Coordinator(Coordinator),
    /// Execute actions for a trusted coordinator instance.
    Worker(worker::Worker),
}

#[derive(clap::Args)]
struct Coordinator {
    #[arg(long, default_value = "127.0.0.1:8980")]
    listen: SocketAddr,
    #[arg(long)]
    storage: PathBuf,
    #[arg(long, default_value = "")]
    instance: String,
    #[arg(long, default_value_t = 16 * 1024 * 1024 * 1024, value_parser = clap::value_parser!(i64).range(1..))]
    max_blob_bytes: i64,
    /// Bound stored blobs, action results, and resumable uploads for this instance.
    #[arg(long, value_parser = clap::value_parser!(u64).range(1..))]
    max_cache_bytes: Option<u64>,
    #[arg(long)]
    tls_cert: Option<PathBuf>,
    #[arg(long)]
    tls_key: Option<PathBuf>,
    #[arg(long)]
    client_ca: Option<PathBuf>,
    #[arg(long)]
    worker_listen: Option<SocketAddr>,
    #[arg(long, requires = "worker_listen")]
    worker_ca: Option<PathBuf>,
}

impl Coordinator {
    async fn tls(&self) -> Result<Option<ServerTlsConfig>> {
        self.listener_tls(self.listen, self.client_ca.as_ref())
            .await
    }

    async fn listener_tls(
        &self,
        listen: SocketAddr,
        ca: Option<&PathBuf>,
    ) -> Result<Option<ServerTlsConfig>> {
        match (&self.tls_cert, &self.tls_key, ca) {
            (Some(cert), Some(key), Some(ca)) => Ok(Some(
                ServerTlsConfig::new()
                    .identity(Identity::from_pem(
                        tokio::fs::read(cert).await?,
                        tokio::fs::read(key).await?,
                    ))
                    .client_ca_root(Certificate::from_pem(tokio::fs::read(ca).await?)),
            )),
            (None, None, None) if listen.ip().is_loopback() => Ok(None),
            _ => Err(
                "network listeners require a server certificate, key, and client CA for their role"
                    .into(),
            ),
        }
    }

    async fn run(self) -> Result<()> {
        let tls = self.tls().await?;
        let worker_tls = if let Some(address) = self.worker_listen {
            self.listener_tls(address, self.worker_ca.as_ref()).await?
        } else {
            None
        };
        if let (Some(client), Some(worker)) = (&self.client_ca, &self.worker_ca) {
            let client = trust_roots(&tokio::fs::read(client).await?)?;
            let worker = trust_roots(&tokio::fs::read(worker).await?)?;
            if !client.is_disjoint(&worker) {
                return Err("client and worker listeners need distinct trust roots".into());
            }
        }
        let cache = Cache::open(
            &self.storage,
            self.instance,
            self.max_blob_bytes,
            self.max_cache_bytes,
        )?;
        let listener = tokio::net::TcpListener::bind(self.listen).await?;
        if let Some(address) = self.worker_listen {
            let workers = tokio::net::TcpListener::bind(address).await?;
            let execution = Execution::new(cache.clone());
            let client_service = client_services(cache.clone(), tls, Some(execution.clone()))?;
            let worker_service = worker_services(cache, worker_tls, execution.clone())?;
            println!("{}", listener.local_addr()?);
            tracing::info!(address = %workers.local_addr()?, "worker listener ready");
            tokio::select! {
                result = client_service.serve_with_incoming(TcpListenerStream::new(listener)) => result?,
                result = worker_service.serve_with_incoming(TcpListenerStream::new(workers)) => result?,
                _ = execution.maintain() => {},
                _ = shutdown() => {},
            }
        } else {
            let router = client_services(cache, tls, None)?;
            println!("{}", listener.local_addr()?);
            router
                .serve_with_incoming_shutdown(TcpListenerStream::new(listener), shutdown())
                .await?;
        }
        Ok(())
    }
}

fn trust_roots(pem: &[u8]) -> Result<HashSet<Vec<u8>>> {
    let roots = CertificateDer::pem_slice_iter(pem)
        .map(|cert| cert.map(|cert| cert.to_vec()))
        .collect::<std::result::Result<HashSet<_>, _>>()?;
    if roots.is_empty() {
        return Err("certificate authority bundle contains no certificates".into());
    }
    Ok(roots)
}

fn server(tls: Option<ServerTlsConfig>) -> Result<Server> {
    let mut server = Server::builder().concurrency_limit_per_connection(32);
    if let Some(tls) = tls {
        if rustls::crypto::CryptoProvider::get_default().is_none() {
            let _ = rustls::crypto::ring::default_provider().install_default();
        }
        server = server.tls_config(tls)?;
    }
    Ok(server)
}

fn client_services(
    mut cache: Cache,
    tls: Option<ServerTlsConfig>,
    execution: Option<Execution>,
) -> Result<Router> {
    cache.execution_enabled = execution.is_some();
    let router = server(tls)?
        .add_service(CapabilitiesServer::new(cache.clone()))
        .add_service(ContentAddressableStorageServer::new(cache.clone()))
        .add_service(ByteStreamServer::new(cache.clone()))
        .add_service(ActionCacheServer::new(cache));
    if let Some(execution) = execution {
        Ok(router
            .add_service(ExecutionServer::new(execution.clone()))
            .add_service(OperationsServer::new(execution)))
    } else {
        Ok(router)
    }
}

fn worker_services(
    mut cache: Cache,
    tls: Option<ServerTlsConfig>,
    execution: Execution,
) -> Result<Router> {
    cache.worker_uploads = true;
    Ok(server(tls)?
        .add_service(ContentAddressableStorageServer::new(cache.clone()))
        .add_service(ByteStreamServer::new(cache))
        .add_service(WorkersServer::new(execution)))
}

async fn shutdown() {
    #[cfg(unix)]
    if let Ok(mut terminate) =
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
    {
        tokio::select! {
            _ = terminate.recv() => {},
            _ = tokio::signal::ctrl_c() => {},
        }
        return;
    }
    let _ = tokio::signal::ctrl_c().await;
}

#[tokio::main]
async fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .init();
    let result = match Cli::parse().mode {
        Mode::Coordinator(options) => options.run().await,
        Mode::Worker(options) => options.run().await,
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("forge-server: {error}");
            ExitCode::FAILURE
        }
    }
}
