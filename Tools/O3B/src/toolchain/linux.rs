// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::find_program;
use crate::Result;

pub(super) fn compilers() -> Result<(PathBuf, PathBuf)> {
    let c = std::env::var("CC").ok().filter(|name| !name.is_empty());
    let cpp = std::env::var("CXX").ok().filter(|name| !name.is_empty());
    let c = c.as_deref().map(find_program).transpose()?;
    let cpp = cpp.as_deref().map(find_program).transpose()?;
    let path = std::env::var_os("PATH").unwrap_or_default();
    let directories: Vec<_> = std::env::split_paths(&path).collect();
    select(&directories, c, cpp)
}

pub(super) fn lld(driver: &Path) -> Option<PathBuf> {
    let output = Command::new(driver)
        .arg("-print-prog-name=ld.lld")
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let path = Path::new(std::str::from_utf8(&output.stdout).ok()?.trim());
    (path.is_absolute() && executable(path)).then(|| path.to_owned())
}

fn select(
    directories: &[PathBuf],
    c: Option<PathBuf>,
    cpp: Option<PathBuf>,
) -> Result<(PathBuf, PathBuf)> {
    match (c, cpp) {
        (Some(c), Some(cpp)) => return Ok((c, cpp)),
        (Some(c), None) => {
            let cpp = sibling(&c, &[("clang", "clang++"), ("gcc", "g++"), ("cc", "c++")])
                .map(Ok)
                .unwrap_or_else(|| find_program("c++"))?;
            return Ok((c, cpp));
        }
        (None, Some(cpp)) => {
            let c = sibling(&cpp, &[("clang++", "clang"), ("g++", "gcc"), ("c++", "cc")])
                .map(Ok)
                .unwrap_or_else(|| find_program("cc"))?;
            return Ok((c, cpp));
        }
        (None, None) => {}
    }

    let mut best = None;
    for directory in directories {
        let Ok(entries) = std::fs::read_dir(directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(suffix) = name.to_str().and_then(|name| name.strip_prefix("clang-")) else {
                continue;
            };
            let Some(version) = version(suffix) else {
                continue;
            };
            if best
                .as_ref()
                .is_some_and(|(higher, _, _)| higher >= &version)
            {
                continue;
            }
            let c = entry.path();
            if executable(&c)
                && let Some(cpp) = sibling(&c, &[("clang", "clang++")])
            {
                best = Some((version, c, cpp));
            }
        }
    }
    if let Some((_, c, cpp)) = best {
        return Ok((c, cpp));
    }
    for (c, cpp) in [("clang", "clang++"), ("gcc", "g++")] {
        for directory in directories {
            let c = directory.join(c);
            let cpp = directory.join(cpp);
            if executable(&c) && executable(&cpp) {
                return Ok((c, cpp));
            }
        }
    }
    Ok((find_program("cc")?, find_program("c++")?))
}

fn executable(path: &Path) -> bool {
    path.metadata()
        .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
}

fn version(value: &str) -> Option<Vec<u32>> {
    if !value
        .bytes()
        .all(|byte| byte.is_ascii_digit() || byte == b'.')
    {
        return None;
    }
    value.split('.').map(|part| part.parse().ok()).collect()
}

fn sibling(tool: &Path, pairs: &[(&str, &str)]) -> Option<PathBuf> {
    let name = tool.file_name()?.to_str()?;
    for (from, to) in pairs {
        if let Some(suffix) = name.strip_prefix(from) {
            if suffix.is_empty() || suffix.strip_prefix('-').and_then(version).is_some() {
                let candidate = tool.with_file_name(format!("{to}{suffix}"));
                if executable(&candidate) {
                    return Some(candidate);
                }
                if !suffix.is_empty() {
                    let unversioned = tool.with_file_name(to);
                    if executable(&unversioned) {
                        return Some(unversioned);
                    }
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uses_only_an_executable_lld_found_by_the_driver() -> Result<()> {
        let temporary = tempfile::tempdir()?;
        let driver = temporary.path().join("c++");
        let linker = temporary.path().join("c++.lld");
        std::fs::write(
            &driver,
            "#!/bin/sh\n[ \"$1\" = -print-prog-name=ld.lld ] || exit 1\nprintf '%s\\n' \"$0.lld\"\n",
        )?;
        let permissions = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(&driver, permissions.clone())?;
        assert_eq!(lld(&driver), None);
        std::fs::write(&linker, "#!/bin/sh\n")?;
        assert_eq!(lld(&driver), None);
        std::fs::set_permissions(&linker, permissions)?;
        assert_eq!(lld(&driver), Some(linker));
        std::fs::write(&driver, "#!/bin/sh\nprintf '%s\\n' ld.lld\n")?;
        assert_eq!(lld(&driver), None);
        Ok(())
    }

    #[test]
    fn prefers_paired_clang_and_respects_compiler_overrides() -> Result<()> {
        let temporary = tempfile::tempdir()?;
        let dir = temporary.path();
        let directories = [dir.to_owned()];
        let create = |name: &str| -> Result<PathBuf> {
            let path = dir.join(name);
            std::fs::write(&path, "#!/bin/sh\n")?;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))?;
            Ok(path)
        };
        let gcc = create("gcc")?;
        let gxx = create("g++")?;
        assert_eq!(
            select(&directories, None, None)?,
            (gcc.clone(), gxx.clone())
        );
        let clang = create("clang")?;
        let clangxx = create("clang++")?;
        assert_eq!(select(&directories, None, None)?, (clang, clangxx.clone()));
        let older = create("clang-9")?;
        let older_cpp = create("clang++-9")?;
        let newer = create("clang-10.2")?;
        let newer_cpp = create("clang++-10.2")?;
        create("clang-format")?;
        assert_eq!(
            select(&directories, None, None)?,
            (newer.clone(), newer_cpp.clone())
        );
        let incomplete = create("clang-23")?;
        assert_eq!(select(&directories, None, None)?, (incomplete, clangxx));
        assert_eq!(
            select(&directories, Some(older.clone()), None)?,
            (older, older_cpp)
        );
        assert_eq!(
            select(&directories, None, Some(newer_cpp.clone()))?,
            (newer, newer_cpp.clone())
        );
        assert_eq!(
            select(&directories, Some(gcc.clone()), Some(newer_cpp.clone()))?,
            (gcc, newer_cpp)
        );
        Ok(())
    }
}
