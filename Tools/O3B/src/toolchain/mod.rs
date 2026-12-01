// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::path::{Path, PathBuf};
use std::process::Command;

use clap::ValueEnum;
use serde::{Deserialize, Serialize};

use crate::Result;

mod android;
pub mod apple;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;

pub(crate) use android::CXX_RUNTIME as ANDROID_CXX_RUNTIME;
pub use android::{AndroidToolchain, MIN_API as ANDROID_MIN_API};
pub use apple::AppleSdks;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, ValueEnum)]
pub enum Architecture {
    #[value(name = "X64", alias = "X86_64", alias = "AMD64")]
    X64,
    #[value(name = "A64", alias = "AARCH64", alias = "ARM64")]
    A64,
    #[value(name = "W32", alias = "WASM32")]
    W32,
    #[value(name = "W64", alias = "WASM64")]
    W64,
}

impl Architecture {
    pub fn host() -> Result<Self> {
        let architecture = std::env::consts::ARCH;
        Self::from_str(architecture, true)
            .map_err(|_| format!("unsupported host architecture {architecture}").into())
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::X64 => "X64",
            Self::A64 => "A64",
            Self::W32 => "W32",
            Self::W64 => "W64",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Family {
    Msvc,
    Unix,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
pub enum Compiler {
    #[serde(rename = "MSVC")]
    Msvc,
    Clang,
    #[serde(rename = "GCC")]
    Gcc,
    #[default]
    Unknown,
}

impl Compiler {
    pub fn name(self) -> &'static str {
        match self {
            Self::Msvc => "MSVC",
            Self::Clang => "Clang",
            Self::Gcc => "GCC",
            Self::Unknown => "Unknown",
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct ToolchainInfo {
    pub compiler: Compiler,
    pub compiler_version: Option<String>,
}

#[cfg(not(any(windows, target_os = "macos")))]
fn unix_compilers() -> Result<(PathBuf, PathBuf)> {
    #[cfg(target_os = "linux")]
    return linux::compilers();
    #[cfg(not(target_os = "linux"))]
    Ok((
        find_program(std::env::var("CC").as_deref().unwrap_or("cc"))?,
        find_program(std::env::var("CXX").as_deref().unwrap_or("c++"))?,
    ))
}

#[derive(Clone, Debug)]
pub struct Toolchain {
    pub architecture: Architecture,
    pub family: Family,
    pub android: Option<AndroidToolchain>,
    #[cfg(target_os = "macos")]
    pub(crate) apple: Option<apple::AppleTarget>,
    pub c: PathBuf,
    pub cpp: PathBuf,
    pub linker: PathBuf,
    pub librarian: PathBuf,
    pub resource_compiler: Option<PathBuf>,
    pub includes: Vec<PathBuf>,
    pub libraries: Vec<PathBuf>,
}

impl Toolchain {
    pub fn supported_architectures(&self) -> Vec<Architecture> {
        if self.family == Family::Msvc {
            vec![Architecture::X64, Architecture::A64]
        } else if let Some(apple) = self.apple_target()
            && !apple.supported_architectures.is_empty()
        {
            apple.supported_architectures.clone()
        } else {
            vec![self.architecture]
        }
    }

    pub(crate) fn apple_target(&self) -> Option<&apple::AppleTarget> {
        #[cfg(target_os = "macos")]
        return self.apple.as_ref();
        #[cfg(not(target_os = "macos"))]
        None
    }

    pub fn discover() -> Result<Self> {
        Self::for_architecture(Architecture::host()?)
    }

    #[tracing::instrument(name = "toolchain.discover_android", skip_all, fields(api))]
    pub fn for_android(sdk: Option<&Path>, ndk: Option<&Path>, api: u32) -> Result<Self> {
        android::discover(sdk, ndk, api)
    }

    #[tracing::instrument(name = "toolchain.discover", skip_all, fields(architecture = %architecture.name()))]
    pub fn for_architecture(architecture: Architecture) -> Result<Self> {
        #[cfg(windows)]
        return windows::discover(architecture);
        #[cfg(target_os = "macos")]
        return AppleSdks::discover(None)?.mac_toolchain(architecture);
        #[cfg(not(any(windows, target_os = "macos")))]
        {
            if architecture != Architecture::host()? {
                return Err("this toolchain requires the host architecture".into());
            }
            let (c, cpp) = unix_compilers()?;
            Ok(Self {
                architecture,
                family: Family::Unix,
                android: None,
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

    #[tracing::instrument(name = "toolchain.compiler_version", skip_all)]
    pub fn metadata(&self) -> ToolchainInfo {
        self.metadata_for(&self.cpp)
    }

    pub(crate) fn compiler_for(&self, program: &Path) -> Compiler {
        if self.family == Family::Msvc {
            Compiler::Msvc
        } else if self.android.is_some() || self.apple_target().is_some() {
            Compiler::Clang
        } else {
            self.metadata_for(program).compiler
        }
    }

    fn metadata_for(&self, program: &Path) -> ToolchainInfo {
        let option = match self.family {
            Family::Msvc => "/Bv",
            Family::Unix => "--version",
        };
        let banner = self
            .command(program)
            .arg(option)
            .output()
            .ok()
            .map(|output| {
                format!(
                    "{}\n{}",
                    String::from_utf8_lossy(&output.stdout),
                    String::from_utf8_lossy(&output.stderr)
                )
            })
            .unwrap_or_default();
        let lowercase = banner.to_ascii_lowercase();
        let (compiler, version) = if self.family == Family::Msvc {
            (
                Compiler::Msvc,
                version_in_banner(&banner, "Compiler Version "),
            )
        } else if self.android.is_some()
            || self.apple_target().is_some()
            || lowercase.contains("clang")
        {
            (
                Compiler::Clang,
                version_in_banner(&banner, "clang version "),
            )
        } else if lowercase.contains("gcc") || lowercase.contains("free software foundation") {
            (
                Compiler::Gcc,
                banner
                    .lines()
                    .next()
                    .and_then(|line| line.split_whitespace().last()),
            )
        } else {
            (compiler_from_predefines(program), None)
        };
        ToolchainInfo {
            compiler,
            compiler_version: version
                .filter(|version| {
                    !version.is_empty() && version.bytes().all(|b| b.is_ascii_digit() || b == b'.')
                })
                .map(str::to_owned),
        }
    }

    #[tracing::instrument(name = "toolchain.target_environment", skip_all)]
    pub fn linux_environment(&self) -> Option<String> {
        let output = self.command(&self.cpp).arg("-dumpmachine").output().ok()?;
        if !output.status.success() {
            return None;
        }
        let triple = std::str::from_utf8(&output.stdout).ok()?.trim();
        let (_, environment) = triple.split_once("-linux-")?;
        Some(environment.to_owned())
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn linux_lld(&self) -> Option<PathBuf> {
        if self.android.is_some() {
            return None;
        }
        linux::lld(&self.linker)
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

// Wrappers may replace the version banner but forward preprocessing.
fn compiler_from_predefines(program: &Path) -> Compiler {
    let Ok(output) = Command::new(program)
        .args(["-dM", "-E", "-x", "c", "-"])
        .output()
    else {
        return Compiler::Unknown;
    };
    if output.status.success() {
        let macros = String::from_utf8_lossy(&output.stdout);
        if macros
            .lines()
            .any(|line| line.starts_with("#define __clang__ "))
        {
            return Compiler::Clang;
        }
        if macros
            .lines()
            .any(|line| line.starts_with("#define __GNUC__ "))
        {
            return Compiler::Gcc;
        }
    }
    Compiler::Unknown
}

fn version_in_banner<'a>(banner: &'a str, prefix: &str) -> Option<&'a str> {
    banner.split_once(prefix)?.1.split_whitespace().next()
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
