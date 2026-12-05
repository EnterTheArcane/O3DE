// SPDX-License-Identifier: Apache-2.0 OR MIT

mod action_cache;
mod byte_stream;
mod cache;
mod store;
#[cfg(test)]
mod tests;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::pin::Pin;
use std::process::ExitCode;

use bazel_remote_apis::build::bazel::remote::execution::v2 as reapi;
use bazel_remote_apis::google::bytestream::byte_stream_server::ByteStreamServer;
use clap::{Parser, Subcommand};
use reapi::action_cache_server::ActionCacheServer;
use reapi::capabilities_server::CapabilitiesServer;
use reapi::content_addressable_storage_server::ContentAddressableStorageServer;
use tokio_stream::Stream;
use tokio_stream::wrappers::TcpListenerStream;
use tonic::Status;
use tonic::transport::server::Router;
use tonic::transport::{Certificate, Identity, Server, ServerTlsConfig};

use crate::cache::Cache;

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
    /// Serve an isolated REAPI cache instance.
    Coordinator(Coordinator),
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
    #[arg(long)]
    tls_cert: Option<PathBuf>,
    #[arg(long)]
    tls_key: Option<PathBuf>,
    #[arg(long)]
    client_ca: Option<PathBuf>,
}

impl Coordinator {
    async fn tls(&self) -> Result<Option<ServerTlsConfig>> {
        match (&self.tls_cert, &self.tls_key, &self.client_ca) {
            (Some(cert), Some(key), Some(ca)) => Ok(Some(
                ServerTlsConfig::new()
                    .identity(Identity::from_pem(
                        tokio::fs::read(cert).await?,
                        tokio::fs::read(key).await?,
                    ))
                    .client_ca_root(Certificate::from_pem(tokio::fs::read(ca).await?)),
            )),
            (None, None, None) if self.listen.ip().is_loopback() => Ok(None),
            _ => Err("network listeners require --tls-cert, --tls-key, and --client-ca".into()),
        }
    }

    async fn run(self) -> Result<()> {
        let tls = self.tls().await?;
        let cache = Cache::open(&self.storage, self.instance, self.max_blob_bytes)?;
        let listener = tokio::net::TcpListener::bind(self.listen).await?;
        let router = services(cache, tls)?;
        println!("{}", listener.local_addr()?);
        router
            .serve_with_incoming_shutdown(TcpListenerStream::new(listener), shutdown())
            .await?;
        Ok(())
    }
}

fn services(cache: Cache, tls: Option<ServerTlsConfig>) -> Result<Router> {
    let mut server = Server::builder().concurrency_limit_per_connection(32);
    if let Some(tls) = tls {
        if rustls::crypto::CryptoProvider::get_default().is_none() {
            let _ = rustls::crypto::ring::default_provider().install_default();
        }
        server = server.tls_config(tls)?;
    }
    Ok(server
        .add_service(CapabilitiesServer::new(cache.clone()))
        .add_service(ContentAddressableStorageServer::new(cache.clone()))
        .add_service(ByteStreamServer::new(cache.clone()))
        .add_service(ActionCacheServer::new(cache)))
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
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("forge-server: {error}");
            ExitCode::FAILURE
        }
    }
}
