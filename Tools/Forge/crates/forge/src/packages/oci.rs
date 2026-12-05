// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read};
use std::path::Path;
use std::time::Duration;

use base64::{Engine, engine::general_purpose::STANDARD};
use flate2::read::MultiGzDecoder;
use http_auth::parser::ChallengeParser;
use ruzstd::decoding::{FrameDecoder, StreamingDecoder};
use serde::{Deserialize, Serialize};
use ureq::http::{HeaderValue, Response, StatusCode, header};
use url::{Host, Position, Url};

use super::{
    ArchiveOutput, ResolveFiles, SourceContext, SourceStep, extract_tar, file_hash, validate_sha256,
};
use crate::{
    Result,
    frontend::BuildContext,
    ninja::{Configuration, digest},
    toolchain::Architecture,
};

const IMAGE: &str = "application/vnd.oci.image.manifest.v1+json";
const INDEX: &str = "application/vnd.oci.image.index.v1+json";
const DOCKER_IMAGE: &str = "application/vnd.docker.distribution.manifest.v2+json";
const DOCKER_INDEX: &str = "application/vnd.docker.distribution.manifest.list.v2+json";
const MANIFEST_ACCEPT: &str = "application/vnd.oci.image.manifest.v1+json, application/vnd.oci.image.index.v1+json, application/vnd.docker.distribution.manifest.v2+json, application/vnd.docker.distribution.manifest.list.v2+json";
const MANIFEST_LIMIT: u64 = 8 * 1024 * 1024;

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Oci {
    reference: String,
    platform: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    configuration: Option<Configuration>,
    layer: Option<usize>,
    #[serde(default)]
    strip_top_directory: bool,
    #[serde(skip)]
    index_platform: String,
    #[serde(skip)]
    index_configuration: String,
}

#[typetag::serde(name = "oci")]
impl SourceStep for Oci {
    fn provenance(&self) -> Option<(String, Option<&str>, String)> {
        let reference = self
            .reference
            .trim_start_matches("https://")
            .trim_start_matches("http://");
        Some((
            format!("oci://{reference}"),
            reference.rsplit_once("@sha256:").map(|(_, digest)| digest),
            "The checksum identifies the OCI manifest or index.".into(),
        ))
    }

    fn resolve(&mut self, build: &BuildContext<'_>, _: &mut ResolveFiles<'_>) -> Result<String> {
        Reference::parse(&self.reference)?;
        if let Some(platform) = &self.platform {
            let parts: Vec<_> = platform.split('/').collect();
            if !(2..=3).contains(&parts.len()) || !parts.into_iter().all(repository_component) {
                return Err(
                    "OCI platform must be os/architecture or os/architecture/variant".into(),
                );
            }
        }
        self.index_platform = self.platform.clone().unwrap_or_else(|| {
            let os = match build.target.platform {
                "Mac" => "macos".into(),
                "Emscripten" => "js".into(),
                other => other.to_ascii_lowercase(),
            };
            let architecture = match build.target.architecture {
                Architecture::X64 => "amd64",
                Architecture::A64 => "arm64",
                Architecture::W32 => "wasm",
                Architecture::W64 => "wasm64",
            };
            format!("{os}/{architecture}")
        });
        let configuration = match self.configuration {
            Some(configuration) => configuration.name(),
            None => build.configuration,
        };
        self.index_configuration = configuration.to_owned();
        Ok(format!(
            "{}/{}",
            self.index_platform, self.index_configuration
        ))
    }

    fn apply(&self, context: &SourceContext<'_>) -> Result<()> {
        if context.offline {
            return Err(format!(
                "no verified OCI archive cached for {} while offline",
                self.reference
            )
            .into());
        }
        let reference = Reference::parse(&self.reference)?;
        let mut client = Registry::new(&reference)?;
        let mut document = client.manifest(reference.checksum, None)?;
        if (self.platform.is_some() || self.configuration.is_some())
            && matches!(document, Document::Image(_))
        {
            return Err("OCI platform and configuration overrides require an image index".into());
        }
        let mut depth = 0;
        while let Document::Index(entries) = document {
            let entry = select_platform(&entries, &self.index_platform, &self.index_configuration)?;
            depth += 1;
            if depth > 4 {
                return Err("OCI image indexes are nested too deeply".into());
            }
            document = client.manifest(entry.checksum()?, Some(entry.size))?;
        }
        let Document::Image(layers) = document else {
            unreachable!()
        };
        let index = match (self.layer, layers.len()) {
            (Some(index), _) => index,
            (None, 1) => 0,
            (None, _) => {
                return Err(
                    "OCI manifest requires exactly one layer or an explicit layer index".into(),
                );
            }
        };
        let layer = layers
            .get(index)
            .ok_or_else(|| format!("OCI layer {index} is out of range"))?;
        let archive = context.stage.join("oci-layer");
        let mut output = ArchiveOutput::new(context.source);
        output.strip_top_directory = self.strip_top_directory;
        match layer.media_type.as_str() {
            "application/vnd.oci.image.layer.v1.tar"
            | "application/vnd.oci.image.layer.nondistributable.v1.tar"
            | "application/vnd.docker.image.rootfs.diff.tar" => {
                client.download(layer, &archive)?;
                extract_tar(File::open(archive)?, output, None)
            }
            "application/vnd.oci.image.layer.v1.tar+gzip"
            | "application/vnd.oci.image.layer.nondistributable.v1.tar+gzip"
            | "application/vnd.docker.image.rootfs.diff.tar.gzip"
            | "application/vnd.docker.image.rootfs.foreign.diff.tar.gzip" => {
                client.download(layer, &archive)?;
                extract_tar(MultiGzDecoder::new(File::open(archive)?), output, None)
            }
            "application/vnd.oci.image.layer.v1.tar+zstd"
            | "application/vnd.oci.image.layer.nondistributable.v1.tar+zstd" => {
                client.download(layer, &archive)?;
                let decoder = StreamingDecoder::new(BufReader::new(File::open(archive)?))?;
                extract_tar(ZstdFrames(Some(decoder)), output, None)
            }
            media => return Err(format!("unsupported OCI layer media type {media:?}").into()),
        }
        .map_err(|error| format!("extract OCI archive: {error}").into())
    }
}

struct Reference<'a> {
    base: Url,
    repository: &'a str,
    checksum: &'a str,
}

impl<'a> Reference<'a> {
    fn parse(value: &'a str) -> Result<Self> {
        let invalid = "OCI reference must be registry/repository@sha256:<digest>";
        let (location, checksum) = value.rsplit_once("@sha256:").ok_or(invalid)?;
        validate_sha256(checksum)?;
        let (scheme, location) = location.split_once("://").unwrap_or(("https", location));
        let (authority, repository) = location.split_once('/').ok_or(invalid)?;
        if !matches!(scheme, "https" | "http")
            || !authority
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b".-:[]".contains(&byte))
            || !repository.split('/').all(repository_component)
        {
            return Err(invalid.into());
        }
        let base = Url::parse(&format!("{scheme}://{authority}/"))?;
        match base.host().ok_or(invalid)? {
            Host::Domain(host)
                if !host.contains('.') && host != "localhost" && !authority.contains(':') =>
            {
                return Err("OCI reference requires an explicit registry hostname".into());
            }
            _ => {}
        }
        if scheme == "http" && !loopback(&base) {
            return Err("OCI registries require HTTPS unless the registry is on loopback".into());
        }
        Ok(Self {
            base,
            repository,
            checksum,
        })
    }

    fn url(&self, kind: &str, checksum: &str) -> Result<Url> {
        Ok(self
            .base
            .join(&format!("v2/{}/{kind}/sha256:{checksum}", self.repository))?)
    }
}

fn repository_component(value: &str) -> bool {
    fn letter_or_digit(byte: u8) -> bool {
        byte.is_ascii_lowercase() || byte.is_ascii_digit()
    }
    value
        .as_bytes()
        .first()
        .copied()
        .is_some_and(letter_or_digit)
        && value
            .as_bytes()
            .last()
            .copied()
            .is_some_and(letter_or_digit)
        && value
            .bytes()
            .all(|byte| letter_or_digit(byte) || b".-_".contains(&byte))
}

fn loopback(url: &Url) -> bool {
    match url.host() {
        Some(Host::Domain(host)) => host == "localhost",
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    schema_version: u32,
    media_type: Option<String>,
    manifests: Option<Vec<Descriptor>>,
    layers: Option<Vec<Descriptor>>,
}

enum Document {
    Image(Vec<Descriptor>),
    Index(Vec<Descriptor>),
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Descriptor {
    digest: String,
    media_type: String,
    size: u64,
    platform: Option<Platform>,
    #[serde(default)]
    annotations: BTreeMap<String, String>,
}

impl Descriptor {
    fn checksum(&self) -> Result<&str> {
        let checksum = self
            .digest
            .strip_prefix("sha256:")
            .ok_or("OCI descriptor requires a SHA-256 digest")?;
        validate_sha256(checksum)?;
        Ok(checksum)
    }
}

#[derive(Deserialize)]
struct Platform {
    os: String,
    architecture: String,
    variant: Option<String>,
}

fn select_platform<'a>(
    entries: &'a [Descriptor],
    platform: &str,
    configuration: &str,
) -> Result<&'a Descriptor> {
    let mut parts = platform.split('/');
    let os = parts.next().unwrap();
    let architecture = parts.next().ok_or("OCI platform needs an architecture")?;
    let variant = parts.next();
    let mut matches = entries
        .iter()
        .filter(|entry| {
            entry.platform.as_ref().is_some_and(|value| {
                value.os == os
                    && value.architecture == architecture
                    && variant.is_none_or(|variant| value.variant.as_deref() == Some(variant))
            })
        })
        .peekable();
    if matches.peek().is_none() {
        return Err(format!("OCI index has no manifest for {platform}").into());
    }

    let can_use_release = configuration == "Profile" || os != "windows";
    let rank = |entry: &Descriptor| match entry.annotations.get("build.type") {
        Some(value) if value.eq_ignore_ascii_case(configuration) => Some(0),
        None => Some(1),
        Some(value) if can_use_release && value.eq_ignore_ascii_case("Release") => Some(2),
        _ => None,
    };
    let best_rank = matches
        .clone()
        .filter_map(rank)
        .min()
        .ok_or_else(|| format!("OCI index has no {configuration} manifest for {platform}"))?;
    let mut best = matches.filter(|entry| rank(entry) == Some(best_rank));
    let entry = best.next().unwrap();
    if best.any(|other| {
        other.digest != entry.digest
            || other.size != entry.size
            || other.media_type != entry.media_type
    }) {
        return Err(
            format!("OCI index has multiple manifests for {platform} ({configuration})").into(),
        );
    }
    Ok(entry)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Credentials {
    username: String,
    password: String,
    token_origin: Option<String>,
}

impl Credentials {
    fn load(base: &Url) -> Result<Option<Self>> {
        let Some(path) = std::env::var_os("FORGE_OCI_AUTH_FILE") else {
            return Ok(None);
        };
        let authority = &base[Position::BeforeHost..Position::AfterPort];
        let mut registry: BTreeMap<String, Credentials> = serde_json::from_slice(&fs::read(path)?)
            .map_err(|_| "invalid FORGE_OCI_AUTH_FILE. Expected registry names with username and password fields")?;
        let credentials = registry.remove(authority);
        if credentials.is_some() && base.scheme() != "https" {
            return Err("OCI registry credentials require HTTPS".into());
        }
        Ok(credentials)
    }

    fn header(&self) -> Result<HeaderValue> {
        if self.username.contains(':') || self.username.is_empty() {
            return Err("invalid OCI registry username".into());
        }
        let secret = STANDARD.encode(format!("{}:{}", self.username, self.password));
        authorization("Basic", &secret)
    }
}

struct Registry<'a> {
    reference: &'a Reference<'a>,
    agent: ureq::Agent,
    credentials: Option<Credentials>,
    authorization: Option<HeaderValue>,
}

impl<'a> Registry<'a> {
    fn new(reference: &'a Reference<'a>) -> Result<Self> {
        use ureq::tls::{RootCerts, TlsConfig};

        let agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .https_only(reference.base.scheme() == "https")
            .redirect_auth_headers(ureq::config::RedirectAuthHeaders::Never)
            .max_redirects(5)
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_per_read(Some(Duration::from_secs(60)))
            .user_agent(concat!("Forge/", env!("CARGO_PKG_VERSION")))
            .tls_config(
                TlsConfig::builder()
                    .root_certs(RootCerts::PlatformVerifier)
                    .build(),
            )
            .build()
            .into();
        Ok(Self {
            reference,
            agent,
            credentials: Credentials::load(&reference.base)?,
            authorization: None,
        })
    }

    #[tracing::instrument(name = "oci.fetch_manifest", skip_all)]
    fn manifest(&mut self, checksum: &str, size: Option<u64>) -> Result<Document> {
        if size.is_some_and(|size| size > MANIFEST_LIMIT) {
            return Err("OCI manifest exceeds the size limit".into());
        }
        let mut response = self.request("manifests", checksum, MANIFEST_ACCEPT)?;
        let bytes = bounded_body(&mut response, size.unwrap_or(MANIFEST_LIMIT))?;
        if size.is_some_and(|size| size != bytes.len() as u64) || digest(&bytes) != checksum {
            return Err(
                format!("OCI manifest size or SHA-256 mismatch for sha256:{checksum}").into(),
            );
        }
        let manifest: Manifest = serde_json::from_slice(&bytes)?;
        if manifest.schema_version != 2 {
            return Err(format!(
                "unsupported OCI manifest schema version {}",
                manifest.schema_version
            )
            .into());
        }
        match (
            manifest.media_type.as_deref(),
            manifest.manifests,
            manifest.layers,
        ) {
            (None | Some(INDEX | DOCKER_INDEX), Some(entries), None) => {
                Ok(Document::Index(entries))
            }
            (None | Some(IMAGE | DOCKER_IMAGE), None, Some(layers)) => Ok(Document::Image(layers)),
            _ => Err("unsupported OCI manifest structure or media type".into()),
        }
    }

    #[tracing::instrument(name = "oci.download_layer", skip_all, fields(bytes = layer.size))]
    fn download(&mut self, layer: &Descriptor, path: &Path) -> Result<()> {
        let checksum = layer.checksum()?;
        let mut response = self.request("blobs", checksum, "*/*")?;
        let mut contents = response
            .body_mut()
            .as_reader()
            .take(layer.size.checked_add(1).ok_or("invalid OCI layer size")?);
        let size = io::copy(&mut contents, &mut File::create(path)?)?;
        if size != layer.size || file_hash(path)? != checksum {
            return Err(format!("OCI layer size or SHA-256 mismatch for sha256:{checksum}").into());
        }
        Ok(())
    }

    fn request(
        &mut self,
        kind: &str,
        checksum: &str,
        accept: &str,
    ) -> Result<Response<ureq::Body>> {
        let url = self.reference.url(kind, checksum)?;
        let mut response = self.get(&url, accept, self.authorization.as_ref())?;
        if response.status() == StatusCode::UNAUTHORIZED {
            self.authorization = Some(self.authenticate(&response)?);
            response = self.get(&url, accept, self.authorization.as_ref())?;
        }
        if response.status() != StatusCode::OK {
            return Err(format!(
                "OCI registry returned HTTP {} for {kind}/sha256:{checksum}",
                response.status()
            )
            .into());
        }
        Ok(response)
    }

    fn get(
        &self,
        url: &Url,
        accept: &str,
        authorization: Option<&HeaderValue>,
    ) -> Result<Response<ureq::Body>> {
        for delay in [Some(250), Some(500), None] {
            let mut request = self
                .agent
                .get(url.as_str())
                .header(header::ACCEPT, accept)
                .header(header::ACCEPT_ENCODING, "identity");
            if let Some(value) = authorization {
                request = request.header(header::AUTHORIZATION, value.clone());
            }
            let response = request.call();
            let retry = match &response {
                Ok(response) => {
                    response.status().is_server_error()
                        || matches!(
                            response.status(),
                            StatusCode::REQUEST_TIMEOUT | StatusCode::TOO_MANY_REQUESTS
                        )
                }
                Err(ureq::Error::Io(_) | ureq::Error::Timeout(_)) => true,
                Err(_) => false,
            };
            if let Some(delay) = delay.filter(|_| retry) {
                std::thread::sleep(Duration::from_millis(delay));
            } else {
                return Ok(response?);
            }
        }
        unreachable!()
    }

    fn authenticate(&self, response: &Response<ureq::Body>) -> Result<HeaderValue> {
        let mut basic = false;
        for header in response.headers().get_all(header::WWW_AUTHENTICATE) {
            for challenge in ChallengeParser::new(header.to_str()?).flatten() {
                if challenge.scheme.eq_ignore_ascii_case("bearer") {
                    let parameter = |name| {
                        challenge
                            .params
                            .iter()
                            .find(|(key, _)| key.eq_ignore_ascii_case(name))
                            .map(|(_, value)| value.to_unescaped())
                    };
                    let realm =
                        parameter("realm").ok_or("OCI Bearer challenge is missing realm")?;
                    return self.bearer(&realm, parameter("service").as_deref());
                }
                basic |= challenge.scheme.eq_ignore_ascii_case("basic");
            }
        }
        if basic && let Some(credentials) = &self.credentials {
            return credentials.header();
        }
        Err("OCI registry requires authentication. Configure FORGE_OCI_AUTH_FILE for private registries".into())
    }

    fn bearer(&self, realm: &str, service: Option<&str>) -> Result<HeaderValue> {
        #[derive(Deserialize)]
        struct Token {
            token: Option<String>,
            access_token: Option<String>,
        }

        let mut realm = Url::parse(realm).map_err(|_| "invalid OCI token realm")?;
        let same_origin = realm.origin() == self.reference.base.origin();
        if !(realm.scheme() == "https" || same_origin && loopback(&realm))
            || realm.host().is_none()
            || !realm.username().is_empty()
            || realm.password().is_some()
            || realm.fragment().is_some()
        {
            return Err("OCI token realm must be an HTTPS URL without embedded credentials".into());
        }
        let credentials = if let Some(credentials) = &self.credentials {
            let trusted = credentials
                .token_origin
                .as_deref()
                .map(Url::parse)
                .transpose()?;
            if !same_origin && !trusted.is_some_and(|url| url.origin() == realm.origin()) {
                return Err("OCI token realm differs from the registry. Configure token_origin to allow credentials there".into());
            }
            Some(credentials.header()?)
        } else {
            None
        };
        let parameters: Vec<_> = realm
            .query_pairs()
            .into_owned()
            .filter(|(key, _)| key != "scope" && (key != "service" || service.is_none()))
            .collect();
        realm
            .query_pairs_mut()
            .clear()
            .extend_pairs(parameters)
            .append_pair(
                "scope",
                &format!("repository:{}:pull", self.reference.repository),
            );
        if let Some(service) = service {
            realm.query_pairs_mut().append_pair("service", service);
        }
        let mut response = self.get(&realm, "application/json", credentials.as_ref())?;
        if response.status() != StatusCode::OK {
            return Err(format!("OCI token server returned HTTP {}", response.status()).into());
        }
        let token: Token = serde_json::from_slice(&bounded_body(&mut response, 1024 * 1024)?)
            .map_err(|_| "OCI token server returned an invalid JSON response")?;
        authorization(
            "Bearer",
            &token
                .token
                .or(token.access_token)
                .filter(|token| !token.is_empty())
                .ok_or("OCI token server did not return a token")?,
        )
    }
}

fn authorization(scheme: &str, secret: &str) -> Result<HeaderValue> {
    let mut header: HeaderValue = format!("{scheme} {secret}")
        .parse()
        .map_err(|_| "invalid OCI authorization header")?;
    header.set_sensitive(true);
    Ok(header)
}

fn bounded_body(response: &mut Response<ureq::Body>, limit: u64) -> Result<Vec<u8>> {
    let mut output = Vec::new();
    response
        .body_mut()
        .as_reader()
        .take(limit + 1)
        .read_to_end(&mut output)?;
    if output.len() as u64 > limit {
        return Err(format!("OCI response exceeds {limit} bytes").into());
    }
    Ok(output)
}

struct ZstdFrames<R: Read>(Option<StreamingDecoder<R, FrameDecoder>>);

impl<R: BufRead> Read for ZstdFrames<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        loop {
            let decoder = self.0.as_mut().unwrap();
            let count = decoder.read(buffer)?;
            if count > 0 || buffer.is_empty() || decoder.get_mut().fill_buf()?.is_empty() {
                return Ok(count);
            }
            // The streaming decoder handles one zstd frame at a time.
            let input = self.0.take().unwrap().into_inner();
            self.0 = Some(StreamingDecoder::new(input).map_err(io::Error::other)?);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ruzstd::encoding::{CompressionLevel, compress_to_vec};

    #[test]
    fn selects_the_applicable_configuration() -> Result<()> {
        use serde_json::json;

        let descriptor = |os: &str, configuration: &str| {
            serde_json::from_value(json!({
                "mediaType": IMAGE,
                "digest": format!("{os}-{configuration}"),
                "size": 100,
                "platform": {"os": os, "architecture": "arm64"},
                "annotations": {"build.type": configuration}
            }))
        };
        let entries = [
            descriptor("windows", "Release")?,
            descriptor("windows", "Debug")?,
            descriptor("linux", "Release")?,
        ];
        assert_eq!(
            select_platform(&entries, "windows/arm64", "Debug")?.digest,
            "windows-Debug"
        );
        assert_eq!(
            select_platform(&entries, "windows/arm64", "Profile")?.digest,
            "windows-Release"
        );
        assert_eq!(
            select_platform(&entries, "linux/arm64", "Debug")?.digest,
            "linux-Release"
        );
        assert!(
            select_platform(&entries[..1], "windows/arm64", "Debug")
                .err()
                .unwrap()
                .to_string()
                .contains("no Debug manifest for windows/arm64")
        );
        Ok(())
    }

    #[test]
    fn reads_consecutive_zstd_frames() -> Result<()> {
        let mut compressed = compress_to_vec(&b"first "[..], CompressionLevel::Fastest);
        compressed.extend(compress_to_vec(&b"second\n"[..], CompressionLevel::Fastest));
        let decoder = StreamingDecoder::new(&compressed[..])?;
        let mut decoded = String::new();
        ZstdFrames(Some(decoder)).read_to_string(&mut decoded)?;
        assert_eq!(decoded, "first second\n");
        Ok(())
    }

    #[test]
    fn rejects_an_untrusted_token_origin_before_sending_credentials() -> Result<()> {
        let reference = format!(
            "registry.example.com/sources/package@sha256:{}",
            "0".repeat(64)
        );
        let reference = Reference::parse(&reference)?;
        let registry = Registry {
            reference: &reference,
            agent: ureq::Agent::new_with_defaults(),
            credentials: Some(Credentials {
                username: "fixture".into(),
                password: "fixture token".into(),
                token_origin: None,
            }),
            authorization: None,
        };
        let error = registry
            .bearer("https://another-origin.example/token", None)
            .unwrap_err();
        assert!(error.to_string().contains("Configure token_origin"));
        Ok(())
    }
}
