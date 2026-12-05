// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::path::{Path, PathBuf};

use forge_reapi::{Blob, reapi};
use serde::{Deserialize, Serialize};

use crate::Result;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(in crate::ninja::native) struct RemoteArtifact {
    hash: String,
    size_bytes: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) codeview_recipe: Option<String>,
}

impl From<Blob> for RemoteArtifact {
    fn from(blob: Blob) -> Self {
        let reapi::Digest { hash, size_bytes } = blob.into_digest();
        Self {
            hash,
            size_bytes,
            codeview_recipe: None,
        }
    }
}

impl RemoteArtifact {
    pub(super) fn blob(&self) -> Result<Blob> {
        Ok(Blob::new(self.hash.clone(), self.size_bytes)?)
    }
}

#[derive(Debug)]
pub(in crate::ninja::native) struct ExpiredArtifacts(pub Vec<PathBuf>);

impl std::fmt::Display for ExpiredArtifacts {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "{} required remote artifacts expired",
            self.0.len()
        )
    }
}

impl std::error::Error for ExpiredArtifacts {}

pub(super) async fn verified_file(path: &Path, expected: &Blob) -> Result<Option<tokio::fs::File>> {
    use tokio::io::AsyncSeekExt;
    let mut file = match tokio::fs::File::open(path).await {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    if file.metadata().await?.len() != expected.size() || Blob::read(&mut file).await? != *expected
    {
        return Ok(None);
    }
    file.rewind().await?;
    Ok(Some(file))
}
