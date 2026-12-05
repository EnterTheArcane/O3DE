// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::path::Path;
use std::process::Command;

use tonic::Status;

pub(super) fn map_paths(command: &mut Command, root: &Path) -> Result<(), Status> {
    let root = dunce::simplified(root)
        .to_str()
        .ok_or_else(|| Status::failed_precondition("MSVC action root must be UTF-8"))?;
    if root.contains('=') {
        return Err(Status::failed_precondition(
            "MSVC action root cannot contain an equals sign",
        ));
    }
    command
        .args(["/experimental:deterministic", "/FC", "/showIncludes"])
        .arg(format!(r"/pathmap:{root}=X:\Forge"));
    Ok(())
}

pub(super) fn verify_reads(
    diagnostics: &mut Vec<u8>,
    root: &Path,
    cwd: &Path,
) -> Result<(), Status> {
    let mut filtered = Vec::with_capacity(diagnostics.len());
    for line in diagnostics.split_inclusive(|&byte| byte == b'\n') {
        if let Some(include) = line.strip_prefix(b"Note: including file:") {
            let include = std::str::from_utf8(include.trim_ascii())
                .map_err(|_| Status::failed_precondition("MSVC include path must be UTF-8"))?;
            let resolved = std::fs::canonicalize(cwd.join(include))
                .map_err(|_| Status::failed_precondition("MSVC reported an unavailable include"))?;
            if !resolved.starts_with(root) {
                return Err(Status::failed_precondition(
                    "MSVC includes must come from the action input tree",
                ));
            }
        } else {
            filtered.extend_from_slice(line);
        }
    }
    *diagnostics = filtered;
    Ok(())
}

#[test]
fn msvc_accepts_only_include_reads_under_the_staged_root() -> crate::Result<()> {
    let scratch = tempfile::tempdir()?;
    let root = scratch.path().join("Root");
    std::fs::create_dir(&root)?;
    std::fs::write(root.join("Inside.h"), "")?;
    std::fs::write(scratch.path().join("Outside.h"), "")?;
    let root = root.canonicalize()?;
    let mut inside = b"Note: including file: Inside.h\r\nwarning C1234\r\n".to_vec();
    verify_reads(&mut inside, &root, &root)?;
    assert_eq!(inside, b"warning C1234\r\n");
    let mut outside = b"Note: including file: ..\\Outside.h\r\n".to_vec();
    assert!(verify_reads(&mut outside, &root, &root).is_err());
    Ok(())
}
