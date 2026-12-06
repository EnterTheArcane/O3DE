// SPDX-License-Identifier: Apache-2.0 OR MIT

mod blobs;
mod client;
mod digest;
mod tree;

pub use bazel_remote_apis::build::bazel::remote::execution::v2 as reapi;
pub use blobs::{Blobs, WORKER_LEASE_HEADER};
pub use client::{Client, IdentityFiles};
pub use digest::{Blob, CHUNK_BYTES, digest_hex, sha256};
pub use tree::{InputTree, MerkleTree};

pub const MSVC_PATH_MAP_PROPERTY: &str = "ForgeMsvcPathMap";
pub const RESTRICTED_POOL_HEADER: &str = "forge-restricted-pool";

pub fn is_msvc_tool(name: &str) -> bool {
    matches!(name, "msvc-x64" | "msvc-a64")
}

pub async fn tool_digest(name: &str, executable: &std::path::Path) -> std::io::Result<Blob> {
    let driver = Blob::read(tokio::fs::File::open(executable).await?).await?;
    if !is_msvc_tool(name) {
        return Ok(driver);
    }
    let directory = executable.parent().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "MSVC compiler has no tool directory",
        )
    })?;
    let mut manifest = format!("Forge.Msvc.Tools.v1\ncl.exe {}\n", driver.hash());
    for name in [
        "c1.dll",
        "c1xx.dll",
        "c2.dll",
        "msobj140.dll",
        "mspdb140.dll",
        "mspdbcore.dll",
    ] {
        use std::fmt::Write as _;
        let path = directory.join(name);
        let file = tokio::fs::File::open(&path).await.map_err(|error| {
            std::io::Error::new(error.kind(), format!("reading {}: {error}", path.display()))
        })?;
        let blob = Blob::read(file).await?;
        writeln!(manifest, "{name} {}", blob.hash()).expect("writing into a String cannot fail");
    }
    Ok(Blob::of(manifest.as_bytes()))
}
