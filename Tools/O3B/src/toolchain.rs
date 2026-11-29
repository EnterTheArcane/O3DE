// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::path::{Path, PathBuf};
use std::process::Command;

use clap::ValueEnum;
use serde::{Deserialize, Serialize};

use crate::Result;

#[cfg(windows)]
mod windows;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Architecture {
    #[value(alias = "x86_64", alias = "amd64")]
    X64,
    #[value(alias = "aarch64", alias = "arm64")]
    A64,
    #[value(alias = "wasm32")]
    W32,
    #[value(alias = "wasm64")]
    W64,
}

impl Architecture {
    pub fn host() -> Result<Self> {
        let architecture = std::env::consts::ARCH;
        Self::from_str(architecture, false)
            .map_err(|_| format!("unsupported host architecture {architecture}").into())
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::X64 => "x64",
            Self::A64 => "a64",
            Self::W32 => "w32",
            Self::W64 => "w64",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Family {
    Msvc,
    Unix,
}

#[derive(Clone, Debug)]
pub struct Toolchain {
    pub architecture: Architecture,
    pub family: Family,
    pub c: PathBuf,
    pub cpp: PathBuf,
    pub linker: PathBuf,
    pub librarian: PathBuf,
    pub resource_compiler: Option<PathBuf>,
    pub includes: Vec<PathBuf>,
    pub libraries: Vec<PathBuf>,
}

impl Toolchain {
    pub fn discover() -> Result<Self> {
        Self::for_architecture(Architecture::host()?)
    }

    pub fn for_architecture(architecture: Architecture) -> Result<Self> {
        #[cfg(windows)]
        return windows::discover(architecture);
        #[cfg(not(windows))]
        {
            if architecture != Architecture::host()? {
                return Err("this toolchain requires the host architecture".into());
            }
            let c = find_program(std::env::var("CC").as_deref().unwrap_or("cc"))?;
            let cpp = find_program(std::env::var("CXX").as_deref().unwrap_or("c++"))?;
            Ok(Self {
                architecture,
                family: Family::Unix,
                c,
                linker: cpp.clone(),
                cpp,
                librarian: find_program("ar")?,
                resource_compiler: None,
                includes: vec![],
                libraries: vec![],
            })
        }
    }

    pub fn command(&self, program: &Path) -> Command {
        let mut command = Command::new(program);
        if self.family == Family::Msvc {
            command.env("VSLANG", "1033");
            for name in ["CL", "_CL_", "LINK", "_LINK_", "INCLUDE", "LIB", "LIBPATH"] {
                command.env_remove(name);
            }
        }
        command
    }
}

pub fn find_program(name: &str) -> Result<PathBuf> {
    if let Some(path) = std::env::var_os("PATH") {
        for directory in std::env::split_paths(&path) {
            let candidate = directory.join(name);
            if candidate.is_file() {
                return Ok(candidate);
            }
            #[cfg(windows)]
            {
                let candidate = candidate.with_extension("exe");
                if candidate.is_file() {
                    return Ok(candidate);
                }
            }
        }
    }
    Err(format!("cannot find {name} on PATH").into())
}
