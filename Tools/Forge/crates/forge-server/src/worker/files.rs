// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};

use forge_reapi::Blobs;
use prost::Message;
use tokio::fs;
use tonic::Status;

use super::{metadata as action_metadata, missing_blob};
use crate::reapi;
use crate::store::{Blob, storage_error};

fn component(name: &str) -> Result<&str, Status> {
    if matches!(name, "" | "." | "..")
        || name.contains(['/', '\\', ':'])
        || name.chars().any(char::is_control)
    {
        return Err(Status::invalid_argument(format!(
            "invalid action path component {name:?}"
        )));
    }
    if cfg!(windows) {
        let base = name
            .split('.')
            .next()
            .unwrap_or_default()
            .trim_end()
            .to_ascii_uppercase();
        let port = base
            .strip_prefix("COM")
            .or_else(|| base.strip_prefix("LPT"));
        if name.ends_with([' ', '.'])
            || name.contains(['<', '>', '"', '|', '?', '*'])
            || matches!(
                base.as_str(),
                "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
            )
            || port.is_some_and(|suffix| {
                matches!(
                    suffix,
                    "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            })
        {
            return Err(Status::invalid_argument(format!(
                "invalid Windows action path component {name:?}"
            )));
        }
    }
    Ok(name)
}

fn relative(path: &str) -> Result<PathBuf, Status> {
    path.split('/').map(component).collect()
}

fn symlink_target(path: &Path, target: &str) -> Result<PathBuf, Status> {
    let mut depth = path
        .parent()
        .map_or(0, |parent| parent.components().count());
    let mut result = PathBuf::new();
    let mut descending = false;
    for part in target.split('/') {
        match part {
            "." => {}
            ".." => {
                if descending {
                    return Err(Status::invalid_argument(
                        "action symlink contains a parent segment after a name",
                    ));
                }
                depth = depth.checked_sub(1).ok_or_else(|| {
                    Status::invalid_argument("action symlink escapes the input root")
                })?;
            }
            _ => {
                component(part)?;
                descending = true;
            }
        }
        result.push(part);
    }
    Ok(result)
}

pub(super) async fn materialize(
    blobs: &mut Blobs,
    input: Blob,
    root: &Path,
    #[cfg(windows)] mut guarded: Option<&mut super::inputs::GuardedInputs>,
) -> Result<(), Status> {
    let mut pending = vec![(input, PathBuf::new())];
    let mut directories = HashMap::<Blob, reapi::Directory>::new();
    let mut symlinks = Vec::new();
    let mut remaining = 100_000usize;
    while let Some((digest, relative_dir)) = pending.pop() {
        let directory = match directories.entry(digest.clone()) {
            std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(action_metadata(blobs, &digest).await?)
            }
        };
        let mut names = HashSet::new();
        let count = directory.files.len() + directory.directories.len() + directory.symlinks.len();
        remaining = remaining
            .checked_sub(count)
            .ok_or_else(|| Status::resource_exhausted("input tree has too many entries"))?;
        for file in &directory.files {
            let name = unique(&mut names, &file.name)?;
            let path = root.join(&relative_dir).join(name);
            let blob = Blob::required(file.digest.clone())?;
            #[cfg(windows)]
            if let Some(guarded) = &mut guarded {
                if guarded.stage(&path, &blob)? {
                    continue;
                }
            }
            blobs.new_file(&blob, &path).await.map_err(|status| {
                if status.code() == tonic::Code::NotFound {
                    missing_blob(&blob)
                } else {
                    status
                }
            })?;
            #[cfg(unix)]
            if file.is_executable {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
                    .await
                    .map_err(storage_error)?;
            }
        }
        for child in &directory.directories {
            let path = relative_dir.join(unique(&mut names, &child.name)?);
            fs::create_dir(root.join(&path))
                .await
                .map_err(storage_error)?;
            pending.push((Blob::required(child.digest.clone())?, path));
        }
        for link in &directory.symlinks {
            let path = relative_dir.join(unique(&mut names, &link.name)?);
            let target = symlink_target(&path, &link.target)?;
            symlinks.push((root.join(path), target));
        }
    }
    for (path, target) in symlinks {
        #[cfg(unix)]
        fs::symlink(target, path).await.map_err(storage_error)?;
        #[cfg(windows)]
        {
            let destination = path.parent().unwrap().join(&target);
            if fs::metadata(destination)
                .await
                .is_ok_and(|metadata| metadata.is_dir())
            {
                fs::symlink_dir(target, path).await.map_err(storage_error)?;
            } else {
                fs::symlink_file(target, path)
                    .await
                    .map_err(storage_error)?;
            }
        }
    }
    Ok(())
}

fn unique<'a>(names: &mut HashSet<String>, name: &'a str) -> Result<&'a str, Status> {
    component(name)?;
    let key = if cfg!(windows) {
        name.to_uppercase()
    } else {
        name.to_owned()
    };
    if !names.insert(key) {
        return Err(Status::invalid_argument(format!(
            "duplicate action path {name:?}"
        )));
    }
    Ok(name)
}

pub(super) async fn working_directory(root: &Path, path: &str) -> Result<PathBuf, Status> {
    if path.is_empty() {
        return Ok(root.to_owned());
    }
    checked_dir(root, &relative(path)?, false)
        .await?
        .ok_or_else(|| {
            Status::failed_precondition(format!("action working directory is absent: {path}"))
        })
}

pub(super) async fn program(root: &Path, cwd: &Path, program: &str) -> Result<PathBuf, Status> {
    #[cfg(windows)]
    let native = program.replace('\\', "/");
    #[cfg(windows)]
    let program = native.as_str();
    let candidate = relative(program.strip_prefix("./").unwrap_or(program)).map_err(|_| {
        Status::failed_precondition(format!("worker tool {program:?} must be provisioned"))
    })?;
    let executable = fs::canonicalize(cwd.join(candidate))
        .await
        .map_err(|_| Status::failed_precondition(format!("worker tool {program:?} is absent")))?;
    if !executable.starts_with(root)
        || !fs::metadata(&executable)
            .await
            .map_err(storage_error)?
            .is_file()
    {
        return Err(Status::failed_precondition(
            "action executable is outside its input tree or is not a file",
        ));
    }
    Ok(executable)
}

pub(super) async fn prepare_outputs(
    cwd: &Path,
    command: &reapi::Command,
) -> Result<Vec<String>, Status> {
    #[allow(deprecated)]
    let mut paths = if command.output_paths.is_empty() {
        command
            .output_files
            .iter()
            .chain(&command.output_directories)
            .cloned()
            .collect::<Vec<_>>()
    } else {
        command.output_paths.clone()
    };
    paths.sort();
    let mut names = HashSet::new();
    for path in &paths {
        let key = if cfg!(windows) {
            path.to_uppercase()
        } else {
            path.clone()
        };
        if !names.insert(key) {
            return Err(Status::invalid_argument(format!(
                "duplicate action output {path:?}"
            )));
        }
        let path = relative(path)?;
        checked_dir(cwd, path.parent().unwrap(), true).await?;
    }
    Ok(paths)
}

async fn checked_dir(
    base: &Path,
    relative: &Path,
    create: bool,
) -> Result<Option<PathBuf>, Status> {
    let mut directory = base.to_owned();
    for component in relative {
        directory.push(component);
        match metadata(&directory).await? {
            Some(metadata) if metadata.is_dir() && !is_link(&metadata) => {}
            Some(_) => {
                return Err(Status::failed_precondition(format!(
                    "action path crosses a non-directory or symlink: {}",
                    directory.display()
                )));
            }
            None if create => fs::create_dir(&directory).await.map_err(storage_error)?,
            None => return Ok(None),
        }
    }
    Ok(Some(directory))
}

async fn metadata(path: &Path) -> Result<Option<std::fs::Metadata>, Status> {
    match fs::symlink_metadata(path).await {
        Ok(metadata) => Ok(Some(metadata)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(storage_error(error)),
    }
}

fn is_link(metadata: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const REPARSE_POINT: u32 = 0x400;
        metadata.file_attributes() & REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    metadata.is_symlink()
}

fn executable(_metadata: &std::fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        _metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    false
}

async fn read_link(root: &Path, path: &Path) -> Result<String, Status> {
    let target = fs::read_link(path).await.map_err(storage_error)?;
    let target = target
        .to_str()
        .ok_or_else(|| Status::failed_precondition("output symlink target must be UTF-8"))?;
    let target = if cfg!(windows) {
        target.replace('\\', "/")
    } else {
        target.to_owned()
    };
    symlink_target(path.strip_prefix(root).unwrap(), &target)?;
    Ok(target)
}

pub(super) async fn capture_outputs(
    blobs: &mut Blobs,
    root: &Path,
    cwd: &Path,
    outputs: Vec<String>,
    result: &mut reapi::ActionResult,
) -> Result<(), Status> {
    let cwd = checked_dir(root, cwd.strip_prefix(root).unwrap(), false)
        .await?
        .ok_or_else(|| Status::failed_precondition("action removed its working directory"))?;
    for name in outputs {
        let relative = relative(&name)?;
        if checked_dir(&cwd, relative.parent().unwrap(), false)
            .await?
            .is_none()
        {
            continue;
        }
        let path = cwd.join(relative);
        let Some(metadata) = metadata(&path).await? else {
            continue;
        };
        if is_link(&metadata) {
            result.output_symlinks.push(reapi::OutputSymlink {
                path: name,
                target: read_link(root, &path).await?,
                ..Default::default()
            });
        } else if metadata.is_file() {
            result.output_files.push(reapi::OutputFile {
                path: name,
                digest: Some(blobs.put_file(&path).await?),
                is_executable: executable(&metadata),
                ..Default::default()
            });
        } else if metadata.is_dir() {
            let mut children = Vec::new();
            let directory = capture_directory(blobs, root, &path, &mut children, 0).await?;
            let tree = reapi::Tree {
                root: Some(directory),
                children,
            };
            result.output_directories.push(reapi::OutputDirectory {
                path: name,
                tree_digest: Some(blobs.put_bytes(tree.encode_to_vec()).await?),
                ..Default::default()
            });
        } else {
            return Err(Status::failed_precondition(format!(
                "action output {name:?} has an unsupported file type"
            )));
        }
    }
    Ok(())
}

async fn capture_directory(
    blobs: &mut Blobs,
    root: &Path,
    path: &Path,
    children: &mut Vec<reapi::Directory>,
    depth: usize,
) -> Result<reapi::Directory, Status> {
    if depth >= 128 {
        return Err(Status::resource_exhausted("action output tree is too deep"));
    }
    let mut entries = fs::read_dir(path).await.map_err(storage_error)?;
    let mut paths = Vec::new();
    while let Some(entry) = entries.next_entry().await.map_err(storage_error)? {
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| Status::failed_precondition("output names must be UTF-8"))?;
        component(&name)?;
        paths.push((name, entry.path()));
    }
    paths.sort_unstable();
    let mut directory = reapi::Directory::default();
    for (name, path) in paths {
        let metadata = fs::symlink_metadata(&path).await.map_err(storage_error)?;
        if is_link(&metadata) {
            directory.symlinks.push(reapi::SymlinkNode {
                name,
                target: read_link(root, &path).await?,
                ..Default::default()
            });
        } else if metadata.is_file() {
            directory.files.push(reapi::FileNode {
                name,
                digest: Some(blobs.put_file(&path).await?),
                is_executable: executable(&metadata),
                ..Default::default()
            });
        } else if metadata.is_dir() {
            let child =
                Box::pin(capture_directory(blobs, root, &path, children, depth + 1)).await?;
            let digest = Blob::of(&child.encode_to_vec()).into_digest();
            if !children.contains(&child) {
                children.push(child);
            }
            directory.directories.push(reapi::DirectoryNode {
                name,
                digest: Some(digest),
            });
        } else {
            return Err(Status::failed_precondition(format!(
                "output tree entry {name:?} has an unsupported file type"
            )));
        }
    }
    Ok(directory)
}
