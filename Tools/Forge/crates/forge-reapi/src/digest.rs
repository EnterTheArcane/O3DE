// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::fmt::Write as _;

use sha2::{Digest, Sha256};
use tokio::io::{AsyncRead, AsyncReadExt};
use tonic::Status;

use crate::reapi;

pub const CHUNK_BYTES: usize = 256 * 1024;

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct Blob(reapi::Digest);

impl Blob {
    pub fn new(hash: String, size_bytes: i64) -> Result<Self, Status> {
        if size_bytes < 0
            || hash.len() != 64
            || !hash
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(Status::invalid_argument(
                "expected a lowercase SHA-256 digest and nonnegative size",
            ));
        }
        Ok(Self(reapi::Digest { hash, size_bytes }))
    }

    pub fn required(value: Option<reapi::Digest>) -> Result<Self, Status> {
        let value = value.ok_or_else(|| Status::invalid_argument("missing digest"))?;
        Self::new(value.hash, value.size_bytes)
    }

    pub fn of(data: &[u8]) -> Self {
        Self(reapi::Digest {
            hash: sha256(data),
            size_bytes: data.len() as i64,
        })
    }

    pub async fn read(mut input: impl AsyncRead + Unpin) -> std::io::Result<Self> {
        let mut chunk = vec![0; CHUNK_BYTES];
        let mut hash = Sha256::new();
        let mut size = 0i64;
        loop {
            let count = input.read(&mut chunk).await?;
            if count == 0 {
                return Ok(Self(reapi::Digest {
                    hash: digest_hex(&hash.finalize()),
                    size_bytes: size,
                }));
            }
            size += count as i64;
            hash.update(&chunk[..count]);
        }
    }

    pub fn size(&self) -> u64 {
        self.0.size_bytes as u64
    }

    pub fn hash(&self) -> &str {
        &self.0.hash
    }

    pub fn digest(&self) -> &reapi::Digest {
        &self.0
    }

    pub fn into_digest(self) -> reapi::Digest {
        self.0
    }
}

pub fn sha256(data: &[u8]) -> String {
    digest_hex(&Sha256::digest(data))
}

pub fn digest_hex(digest: &[u8]) -> String {
    let mut result = String::with_capacity(digest.len() * 2);
    for byte in digest {
        write!(&mut result, "{byte:02x}").expect("formatting into a String cannot fail");
    }
    result
}
