// SPDX-License-Identifier: Apache-2.0 OR MIT

pub mod autogen;
pub mod discovery;
pub mod files;
pub mod frontend;
pub mod generators;
pub mod ide;
pub mod install;
mod ispc;
mod launcher;
pub mod macos_bundle;
pub mod model;
pub mod ninja;
pub mod packages;
pub mod project;
mod sdk;
pub mod spdx;
pub mod spirv_tools;
pub mod testing;
pub mod toolchain;
pub mod watch;

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
