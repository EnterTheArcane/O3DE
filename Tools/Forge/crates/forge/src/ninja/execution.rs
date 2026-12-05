// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use super::{Action, Operation, check_text};
use crate::Result;
use crate::ispc;
use crate::toolchain::Family;

#[derive(Clone, Copy)]
pub(super) enum JobClass {
    Compile,
    Link,
    Other,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum DependencyDiscovery {
    None,
    MsvcIncludes,
    CompilerDepfile,
    GeneratorDepfile,
    IspcDepfile,
}

impl DependencyDiscovery {
    pub(super) fn depfile(self, output: &Path) -> Option<PathBuf> {
        match self {
            Self::CompilerDepfile | Self::GeneratorDepfile => {
                Some(output.with_added_extension("d"))
            }
            Self::IspcDepfile => Some(ispc::depfile(output)),
            Self::None | Self::MsvcIncludes => None,
        }
    }
}

impl Operation {
    pub(super) fn job_class(self) -> JobClass {
        match self {
            Self::Link | Self::Archive => JobClass::Link,
            Self::WindowsResource | Self::Scan => JobClass::Compile,
            operation if operation.is_compilation() => JobClass::Compile,
            _ => JobClass::Other,
        }
    }

    pub(super) fn dependency_discovery(self, family: Family) -> DependencyDiscovery {
        match self {
            Self::C | Self::Cxx | Self::ObjectiveC | Self::ObjectiveCxx | Self::Assembly => {
                match family {
                    Family::Msvc => DependencyDiscovery::MsvcIncludes,
                    Family::Unix => DependencyDiscovery::CompilerDepfile,
                }
            }
            Self::Moc | Self::Scan | Self::AutoGen => DependencyDiscovery::GeneratorDepfile,
            Self::Ispc => DependencyDiscovery::IspcDepfile,
            _ => DependencyDiscovery::None,
        }
    }
}

impl Action {
    pub(super) fn unicode_response(&self, family: Family) -> Option<PathBuf> {
        (family == Family::Msvc
            && self.operation.uses_response_file()
            && self.arguments.iter().any(|argument| !argument.is_ascii()))
        .then(|| self.outputs[0].with_added_extension("utf16.rsp"))
    }

    pub(super) fn retain_unchanged_import_library(&self, family: Family) -> bool {
        family == Family::Msvc && self.operation == Operation::Link && self.outputs.len() > 1
    }
}

pub(super) fn response_arguments<'a>(
    arguments: impl Iterator<Item = &'a String> + Clone,
    family: Family,
) -> Result<String> {
    match family {
        Family::Msvc => joined_arguments(arguments, write_windows_argument),
        Family::Unix => joined_arguments(arguments, write_unix_response_argument),
    }
}

pub(super) fn response_bytes(arguments: String, family: Family) -> Vec<u8> {
    if family == Family::Msvc && !arguments.is_ascii() {
        std::iter::once(0xfeff)
            .chain(arguments.encode_utf16())
            .flat_map(u16::to_le_bytes)
            .collect()
    } else {
        arguments.into_bytes()
    }
}

pub(super) fn joined_arguments<'a>(
    arguments: impl Iterator<Item = &'a String> + Clone,
    quote: impl Fn(&mut String, &str),
) -> Result<String> {
    let capacity = arguments.clone().map(|arg| arg.len() + 3).sum();
    let mut result = String::with_capacity(capacity);
    for argument in arguments {
        check_text(argument)?;
        if !result.is_empty() {
            result.push(' ');
        }
        quote(&mut result, argument);
    }
    Ok(result)
}

fn write_unix_response_argument(output: &mut String, mut value: &str) {
    output.push('"');
    while let Some(index) = value.find(['\\', '"']) {
        output.push_str(&value[..index]);
        output.push('\\');
        output.push(char::from(value.as_bytes()[index]));
        value = &value[index + 1..];
    }
    output.push_str(value);
    output.push('"');
}

pub(super) fn write_windows_argument(output: &mut String, mut value: &str) {
    output.push('"');
    // Only backslashes immediately before an embedded or closing quote need doubling.
    while let Some((before, after)) = value.split_once('"') {
        output.push_str(before);
        let backslashes = before.len() - before.trim_end_matches('\\').len();
        output.extend(std::iter::repeat_n('\\', backslashes + 1));
        output.push('"');
        value = after;
    }
    output.push_str(value);
    if value.ends_with('\\') {
        output.extend(std::iter::repeat_n(
            '\\',
            value.len() - value.trim_end_matches('\\').len(),
        ));
    }
    output.push('"');
}

pub(super) struct CompilerLauncher {
    pub(super) path: PathBuf,
    bypass_precompiled_headers: bool,
}

impl CompilerLauncher {
    pub(super) fn new(path: PathBuf) -> Self {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let bypass_precompiled_headers = matches!(
            name.to_ascii_lowercase().as_str(),
            "ccache" | "ccache.exe" | "sccache" | "sccache.exe"
        );
        Self {
            path,
            bypass_precompiled_headers,
        }
    }

    pub(super) fn applies(&self, action: &Action) -> bool {
        matches!(
            action.operation,
            Operation::C | Operation::Cxx | Operation::ObjectiveC | Operation::ObjectiveCxx
        ) && (!self.bypass_precompiled_headers
            // A cache can replay stale objects when a referenced PCH changes.
            || !action.outputs.iter().chain(&action.implicit).any(|path| {
                matches!(path.extension().and_then(OsStr::to_str), Some("pch" | "gch"))
            }))
    }

    pub(super) fn uses_external_server(&self) -> bool {
        let name = self.path.file_name().unwrap_or_default();
        name.eq_ignore_ascii_case("sccache") || name.eq_ignore_ascii_case("sccache.exe")
    }
}
