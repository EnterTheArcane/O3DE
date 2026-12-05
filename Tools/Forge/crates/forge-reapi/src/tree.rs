// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::{BTreeMap, HashSet, btree_map::Entry};

use prost::Message;
use tonic::Status;

use crate::{Blob, reapi};

#[derive(Default)]
pub struct InputTree {
    entries: BTreeMap<String, Input>,
}

enum Input {
    File { digest: Blob, executable: bool },
    Directory(InputTree),
    Symlink(String),
}

pub struct MerkleTree {
    pub root: Blob,
    pub directories: Vec<(Blob, Vec<u8>)>,
}

impl InputTree {
    pub fn file(&mut self, path: &str, digest: Blob, executable: bool) -> Result<(), Status> {
        match self.entry(path)? {
            Entry::Vacant(entry) => {
                entry.insert(Input::File { digest, executable });
                Ok(())
            }
            Entry::Occupied(entry)
                if matches!(entry.get(), Input::File {
                digest: existing, executable: mode,
            } if existing == &digest && *mode == executable) =>
            {
                Ok(())
            }
            _ => Err(collision(path)),
        }
    }

    pub fn directory(&mut self, path: &str) -> Result<(), Status> {
        let components = components(path)?;
        self.descend(&components, path)?;
        Ok(())
    }

    pub fn symlink(&mut self, path: &str, target: &str) -> Result<(), Status> {
        if target.is_empty()
            || target.starts_with('/')
            || target.contains(['\\', ':'])
            || target.chars().any(char::is_control)
        {
            return Err(Status::invalid_argument(format!(
                "invalid input symlink target {target:?}"
            )));
        }
        match self.entry(path)? {
            Entry::Vacant(entry) => {
                entry.insert(Input::Symlink(target.into()));
                Ok(())
            }
            Entry::Occupied(entry) if matches!(entry.get(), Input::Symlink(value) if value == target) => {
                Ok(())
            }
            _ => Err(collision(path)),
        }
    }

    pub fn finish(self) -> MerkleTree {
        let mut directories = Vec::new();
        let root = self.encode(&mut directories, &mut HashSet::new());
        MerkleTree { root, directories }
    }

    fn entry(&mut self, path: &str) -> Result<Entry<'_, String, Input>, Status> {
        let components = components(path)?;
        let (name, parents) = components.split_last().unwrap();
        Ok(self.descend(parents, path)?.entries.entry((*name).into()))
    }

    fn descend(&mut self, components: &[&str], path: &str) -> Result<&mut Self, Status> {
        let mut tree = self;
        for name in components {
            let Input::Directory(child) = tree
                .entries
                .entry((*name).into())
                .or_insert_with(|| Input::Directory(Self::default()))
            else {
                return Err(collision(path));
            };
            tree = child;
        }
        Ok(tree)
    }

    fn encode(self, directories: &mut Vec<(Blob, Vec<u8>)>, seen: &mut HashSet<Blob>) -> Blob {
        let mut directory = reapi::Directory::default();
        for (name, entry) in self.entries {
            match entry {
                Input::File { digest, executable } => directory.files.push(reapi::FileNode {
                    name,
                    digest: Some(digest.into_digest()),
                    is_executable: executable,
                    ..Default::default()
                }),
                Input::Directory(child) => directory.directories.push(reapi::DirectoryNode {
                    name,
                    digest: Some(child.encode(directories, seen).into_digest()),
                }),
                Input::Symlink(target) => directory.symlinks.push(reapi::SymlinkNode {
                    name,
                    target,
                    ..Default::default()
                }),
            }
        }
        let data = directory.encode_to_vec();
        let blob = Blob::of(&data);
        if seen.insert(blob.clone()) {
            directories.push((blob.clone(), data));
        }
        blob
    }
}

fn components(path: &str) -> Result<Vec<&str>, Status> {
    let components: Vec<_> = path.split('/').collect();
    if components.len() > 128
        || components.iter().any(|part| {
            matches!(*part, "" | "." | "..")
                || part.contains(['\\', ':'])
                || part.chars().any(char::is_control)
        })
    {
        return Err(Status::invalid_argument(format!(
            "invalid execution-root path {path:?}"
        )));
    }
    Ok(components)
}

fn collision(path: &str) -> Status {
    Status::invalid_argument(format!("conflicting input at execution-root path {path:?}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_tree_is_order_independent_and_reuses_identical_subtrees() -> Result<(), Status> {
        let blob = Blob::of(b"shared header");
        let paths = ["include/api.h", "mirror/api.h", "root.h"];
        let mut left = InputTree::default();
        let mut right = InputTree::default();
        left.directory("empty")?;
        for (first, second) in paths.iter().zip(paths.iter().rev()) {
            left.file(first, blob.clone(), false)?;
            right.file(second, blob.clone(), false)?;
        }
        right.directory("empty")?;
        left.symlink("active.h", "include/api.h")?;
        right.symlink("active.h", "include/api.h")?;
        let left = left.finish();
        let right = right.finish();
        assert_eq!(left.root, right.root);
        assert_eq!(left.directories, right.directories);
        assert_eq!(left.directories.len(), 3);
        let root = reapi::Directory::decode(left.directories.last().unwrap().1.as_slice()).unwrap();
        assert_eq!(root.directories[1].digest, root.directories[2].digest);
        Ok(())
    }

    #[test]
    fn an_input_change_changes_the_root_without_accepting_collisions() -> Result<(), Status> {
        let mut original = InputTree::default();
        let mut changed = InputTree::default();
        let blob = Blob::of(b"tracked input");
        original.file("main.cpp", blob.clone(), false)?;
        original.file("main.cpp", blob.clone(), false)?;
        changed.file("main.cpp", blob.clone(), true)?;
        assert!(original.file("main.cpp", blob.clone(), true).is_err());
        assert!(original.directory("main.cpp/includes").is_err());
        assert!(original.file("../outside.cpp", blob, false).is_err());
        assert_ne!(original.finish().root, changed.finish().root);
        Ok(())
    }
}
