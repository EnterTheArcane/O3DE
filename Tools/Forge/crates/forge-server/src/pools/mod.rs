// SPDX-License-Identifier: Apache-2.0 OR MIT

#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use rustls::pki_types::{CertificateDer, pem::PemObject};
use rustls::server::ParsedCertificate;
use serde::Deserialize;
use tokio::net::TcpListener;
use tonic::transport::server::Router;
use tonic::transport::{Certificate, Identity, ServerTlsConfig};

use crate::{Cache, Execution, Result, TcpListenerStream, client_services, worker_services};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListenerConfig {
    instance: String,
    listen: SocketAddr,
    client_ca: PathBuf,
    worker_listen: SocketAddr,
    worker_ca: PathBuf,
    #[serde(default)]
    restricted: bool,
}

pub(crate) struct PoolConfig(Vec<ListenerConfig>);

impl PoolConfig {
    pub(crate) async fn read(path: &Path) -> Result<Self> {
        let mut entries: Vec<ListenerConfig> =
            serde_json::from_slice(&tokio::fs::read(path).await?)
                .map_err(|error| format!("{}: {error}", path.display()))?;
        if entries.is_empty() {
            return Err("pool configuration contains no instances".into());
        }
        let mut names = HashSet::new();
        let parent = path.parent().unwrap_or_else(|| Path::new(""));
        for entry in &mut entries {
            if entry.instance.is_empty() || !names.insert(&entry.instance) {
                return Err("pool configuration requires distinct nonempty instance names".into());
            }
            entry.client_ca = parent.join(&entry.client_ca);
            entry.worker_ca = parent.join(&entry.worker_ca);
        }
        Ok(Self(entries))
    }

    pub(crate) async fn bind(
        self,
        storage: &Path,
        identity: &ServerIdentity,
        max_blob_bytes: i64,
        max_cache_bytes: Option<u64>,
    ) -> Result<Vec<Pool>> {
        let mut used_keys = HashSet::new();
        let mut configurations = Vec::with_capacity(self.0.len());
        for entry in self.0 {
            let client = tokio::fs::read(&entry.client_ca).await?;
            let worker = tokio::fs::read(&entry.worker_ca).await?;
            for trust in [&client, &worker] {
                for key in trust_keys(trust)? {
                    if !used_keys.insert(key) {
                        return Err("each pool listener requires distinct CA keys".into());
                    }
                }
            }
            configurations.push((entry, identity.trust(client), identity.trust(worker)));
        }
        let restricted = storage.join("Restricted");
        let mut pools = Vec::with_capacity(configurations.len());
        for (entry, client_tls, worker_tls) in configurations {
            let storage = if entry.restricted {
                &restricted
            } else {
                storage
            };
            let mut cache = Cache::open(storage, entry.instance, max_blob_bytes, max_cache_bytes)?;
            cache.restricted = entry.restricted;
            pools.push(
                Pool::bind(
                    cache,
                    entry.listen,
                    Some(client_tls),
                    Some((entry.worker_listen, Some(worker_tls))),
                )
                .await?,
            );
        }
        Ok(pools)
    }
}

pub(crate) struct ServerIdentity(Identity);

impl ServerIdentity {
    pub(crate) async fn read(cert: Option<&Path>, key: Option<&Path>) -> Result<Self> {
        let (Some(cert), Some(key)) = (cert, key) else {
            return Err("pool listeners require a server certificate and key".into());
        };
        Ok(Self(Identity::from_pem(
            tokio::fs::read(cert).await?,
            tokio::fs::read(key).await?,
        )))
    }

    fn trust(&self, ca: Vec<u8>) -> ServerTlsConfig {
        ServerTlsConfig::new()
            .identity(self.0.clone())
            .client_ca_root(Certificate::from_pem(ca))
    }
}

pub(crate) fn trust_keys(pem: &[u8]) -> Result<HashSet<Vec<u8>>> {
    let mut keys = HashSet::new();
    for certificate in CertificateDer::pem_slice_iter(pem) {
        let certificate = certificate?;
        let parsed = ParsedCertificate::try_from(&certificate)?;
        keys.insert(parsed.subject_public_key_info().as_ref().to_vec());
    }
    if keys.is_empty() {
        return Err("certificate authority bundle contains no certificates".into());
    }
    Ok(keys)
}

pub(crate) struct Pool {
    name: std::sync::Arc<str>,
    client: (TcpListener, Router),
    worker: Option<(TcpListener, Router, Execution)>,
}

impl Pool {
    pub(crate) async fn bind(
        cache: Cache,
        listen: SocketAddr,
        tls: Option<ServerTlsConfig>,
        worker: Option<(SocketAddr, Option<ServerTlsConfig>)>,
    ) -> Result<Self> {
        let name = cache.name.clone();
        let listener = TcpListener::bind(listen).await?;
        let worker = if let Some((address, tls)) = worker {
            let listener = TcpListener::bind(address).await?;
            let execution = Execution::new(cache.clone());
            let router = worker_services(cache.clone(), tls, execution.clone())?;
            Some((listener, router, execution))
        } else {
            None
        };
        let router = client_services(
            cache,
            tls,
            worker.as_ref().map(|(_, _, execution)| execution.clone()),
        )?;
        Ok(Self {
            name,
            client: (listener, router),
            worker,
        })
    }

    #[cfg(test)]
    pub(crate) fn addresses(&self) -> Result<(SocketAddr, SocketAddr)> {
        Ok((
            self.client.0.local_addr()?,
            self.worker
                .as_ref()
                .expect("test pool worker")
                .0
                .local_addr()?,
        ))
    }

    pub(crate) async fn serve(self) -> Result<()> {
        let (listener, router) = self.client;
        println!("{}", listener.local_addr()?);
        let client = router.serve_with_incoming(TcpListenerStream::new(listener));
        if let Some((listener, router, execution)) = self.worker {
            tracing::info!(instance = %self.name, address = %listener.local_addr()?, "worker listener ready");
            tokio::select! {
                result = client => result?,
                result = router.serve_with_incoming(TcpListenerStream::new(listener)) => result?,
                _ = execution.maintain() => {},
            }
        } else {
            client.await?;
        }
        Ok(())
    }
}
