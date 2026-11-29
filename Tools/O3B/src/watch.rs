// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};

use crate::Result;

#[tracing::instrument(name = "watch.run", skip_all)]
pub fn run(
    source_roots: impl Fn() -> Result<BTreeSet<PathBuf>>,
    mut refresh: impl FnMut() -> Result<()>,
) -> Result<()> {
    let (signal, events) = mpsc::sync_channel(1);
    let degraded = Arc::new(AtomicBool::new(false));
    let skipped = degraded.clone();
    let source_paths = Arc::new(Mutex::new(BTreeSet::new()));
    let event_roots = source_paths.clone();
    let manifest = crate::project::manifest_path().map(|path| {
        // Event paths use the watched directory's canonical spelling.
        if let Some(parent) = path.ancestors().skip(1).find(|dir| dir.is_dir())
            && let Ok(parent_path) = std::fs::canonicalize(parent)
        {
            return crate::ninja::native_path(parent_path.join(path.strip_prefix(parent).unwrap()));
        }
        crate::ninja::native_path(path)
    });
    let event_manifest = manifest.clone();
    let mut watcher =
        notify::recommended_watcher(move |event: notify::Result<Event>| match event {
            Ok(event)
                if event.need_rescan()
                    || relevant(
                        &event,
                        &event_roots.lock().unwrap(),
                        event_manifest.as_deref(),
                    ) =>
            {
                let _ = signal.try_send(());
            }
            Err(error) => {
                eprintln!("o3b: watcher reconciliation needed: {error}");
                skipped.store(true, Ordering::Release);
                let _ = signal.try_send(());
            }
            _ => {}
        })?;
    let mut subscribed = BTreeMap::<PathBuf, RecursiveMode>::new();
    loop {
        if degraded.swap(false, Ordering::AcqRel) {
            for (root, _) in std::mem::take(&mut subscribed) {
                let _ = watcher.unwatch(&root);
            }
            // Watches are rearmed below. Manual builds also validate from disk.
        }
        match source_roots() {
            Ok(roots) => {
                // Recursive watches cover descendants. Event filtering still needs every
                // declared root, including external sources below an excluded directory.
                *source_paths.lock().unwrap() = roots;
            }
            Err(error) => eprintln!("o3b: {error}"),
        }
        let subscriptions = {
            let roots = source_paths.lock().unwrap();
            let mut result: BTreeMap<_, _> = roots
                .iter()
                .filter(|root| !root.ancestors().skip(1).any(|path| roots.contains(path)))
                .map(|root| (root.clone(), RecursiveMode::Recursive))
                .collect();
            // The parent receives atomic replacements and recreation of the manifest.
            if let Some(parent) = manifest
                .as_deref()
                .and_then(|path| path.ancestors().skip(1).find(|dir| dir.is_dir()))
                && let Ok(parent) = std::fs::canonicalize(parent)
                && !parent.ancestors().any(|dir| result.contains_key(dir))
            {
                result.insert(parent, RecursiveMode::NonRecursive);
            }
            result
        };
        update(&mut watcher, &mut subscribed, subscriptions);
        if let Err(error) = tracing::info_span!("watch.refresh").in_scope(&mut refresh) {
            eprintln!("o3b: {error}");
        }
        let _idle = tracing::debug_span!("watch.wait_for_changes").entered();
        match events.recv_timeout(Duration::from_secs(30)) {
            Ok(()) => {
                let deadline = Instant::now() + Duration::from_millis(500);
                while Instant::now() < deadline
                    && events.recv_timeout(Duration::from_millis(100)).is_ok()
                {}
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                return Err("filesystem watcher disconnected".into());
            }
        }
    }
}

fn update(
    watcher: &mut RecommendedWatcher,
    subscribed: &mut BTreeMap<PathBuf, RecursiveMode>,
    roots: BTreeMap<PathBuf, RecursiveMode>,
) {
    subscribed.retain(|root, mode| {
        if roots.get(root) == Some(mode) {
            return true;
        }
        let _ = watcher.unwatch(root);
        false
    });
    for (root, mode) in roots {
        if subscribed.contains_key(&root) {
            continue;
        }
        match watcher.watch(&root, mode) {
            Ok(()) => {
                subscribed.insert(root, mode);
            }
            Err(error) => eprintln!(
                "o3b: {} will use periodic reconciliation: {error}",
                root.display()
            ),
        }
    }
}

fn relevant(event: &Event, roots: &BTreeSet<PathBuf>, manifest: Option<&Path>) -> bool {
    !matches!(event.kind, EventKind::Access(_))
        && event.paths.iter().any(|path| {
            if manifest.is_some_and(|manifest| {
                manifest.starts_with(crate::ninja::native_path(path.clone()))
            }) {
                return true;
            }
            roots.iter().any(|root| {
                path.strip_prefix(root).is_ok_and(|relative| {
                    relative == Path::new("user/project.json")
                        || !relative.iter().any(|name| {
                            crate::discovery::ignored_directory_name(Path::new(name), true)
                        })
                })
            })
        })
}
