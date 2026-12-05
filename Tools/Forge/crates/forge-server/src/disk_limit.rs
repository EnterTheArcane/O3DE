// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub(crate) const ACCOUNTING_BLOCK: u64 = 4096;

pub(crate) struct DiskLimit {
    limit: u64,
    bytes: u64,
    sequence: u64,
    entries: HashMap<PathBuf, Entry>,
    oldest: BTreeSet<(u64, PathBuf)>,
    pins: HashMap<PathBuf, usize>,
    leases: HashMap<String, HashSet<PathBuf>>,
}

struct Entry {
    bytes: u64,
    sequence: u64,
}

impl DiskLimit {
    pub(crate) fn open(root: &Path, limit: u64) -> io::Result<Self> {
        let mut entries = Vec::new();
        for directory in ["Blobs", "Actions"] {
            for entry in fs::read_dir(root.join(directory))? {
                let entry = entry?;
                if entry.file_type()?.is_dir() {
                    collect(&entry.path(), &mut entries)?;
                }
            }
        }
        collect(&root.join("Uploads"), &mut entries)?;
        entries.sort_unstable();
        let mut disk = Self {
            limit,
            bytes: 0,
            sequence: 0,
            entries: HashMap::new(),
            oldest: BTreeSet::new(),
            pins: HashMap::new(),
            leases: HashMap::new(),
        };
        for (_, path, bytes) in entries {
            disk.record(&path, bytes);
        }
        disk.make_room(Path::new(""), 0)?;
        Ok(disk)
    }

    pub(crate) fn reserve(&mut self, path: &Path, bytes: u64) -> io::Result<()> {
        let previous = self.entries.get(path).map_or(0, |entry| entry.bytes);
        self.make_room(path, charged(bytes).saturating_sub(previous))?;
        self.record(path, bytes);
        self.pin(path);
        Ok(())
    }

    fn make_room(&mut self, reserved: &Path, extra: u64) -> io::Result<()> {
        let needed = self.bytes.saturating_add(extra).saturating_sub(self.limit);
        if needed == 0 {
            return Ok(());
        }
        let mut reclaimed = 0u64;
        let mut evict = Vec::new();
        for (_, path) in &self.oldest {
            if path == reserved || self.pins.contains_key(path) {
                continue;
            }
            reclaimed += self.entries[path].bytes;
            evict.push(path.clone());
            if reclaimed >= needed {
                break;
            }
        }
        if reclaimed < needed {
            return Err(io::Error::new(
                io::ErrorKind::StorageFull,
                "cache capacity is reserved by active work",
            ));
        }
        for path in evict {
            match fs::remove_file(&path) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
            self.record(&path, 0);
        }
        tracing::debug!(reclaimed, "evicted cache entries");
        Ok(())
    }

    pub(crate) fn record(&mut self, path: &Path, bytes: u64) {
        let bytes = charged(bytes);
        if let Some(entry) = self.entries.remove(path) {
            self.bytes -= entry.bytes;
            self.oldest.remove(&(entry.sequence, path.to_owned()));
        }
        if bytes != 0 {
            self.sequence += 1;
            self.bytes += bytes;
            self.entries.insert(
                path.to_owned(),
                Entry {
                    bytes,
                    sequence: self.sequence,
                },
            );
            self.oldest.insert((self.sequence, path.to_owned()));
        }
    }

    pub(crate) fn touch(&mut self, path: &Path) {
        if let Some(entry) = self.entries.get(path) {
            self.record(path, entry.bytes);
        }
    }

    pub(crate) fn pin(&mut self, path: &Path) {
        *self.pins.entry(path.to_owned()).or_default() += 1;
        self.touch(path);
    }

    pub(crate) fn unpin(&mut self, path: &Path) {
        if let Some(count) = self.pins.get_mut(path) {
            *count -= 1;
            if *count == 0 {
                self.pins.remove(path);
            }
        }
    }

    pub(crate) fn start_lease(&mut self, token: &str) {
        self.leases.insert(token.into(), HashSet::new());
    }

    pub(crate) fn has_lease(&self, token: &str) -> bool {
        self.leases.contains_key(token)
    }

    pub(crate) fn pin_output(&mut self, token: &str, path: &Path) {
        if self
            .leases
            .get_mut(token)
            .is_some_and(|paths| paths.insert(path.to_owned()))
        {
            self.pin(path);
        }
    }

    pub(crate) fn finish_lease(&mut self, token: &str) {
        if let Some(paths) = self.leases.remove(token) {
            for path in paths {
                self.unpin(&path);
            }
        }
    }
}

fn charged(bytes: u64) -> u64 {
    bytes
        .div_ceil(ACCOUNTING_BLOCK)
        .saturating_mul(ACCOUNTING_BLOCK)
}

fn collect(directory: &Path, entries: &mut Vec<(SystemTime, PathBuf, u64)>) -> io::Result<()> {
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        if entry.file_type()?.is_file() {
            let metadata = entry.metadata()?;
            entries.push((
                metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                entry.path(),
                metadata.len(),
            ));
        }
    }
    Ok(())
}
