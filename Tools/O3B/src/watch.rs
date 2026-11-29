// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};

use crate::Result;

pub fn run(
    source_roots: impl Fn() -> Result<BTreeSet<PathBuf>>,
    mut refresh: impl FnMut() -> Result<()>,
) -> Result<()> {
    let (signal, events) = mpsc::sync_channel(1);
    let degraded = Arc::new(AtomicBool::new(false));
    let skipped = degraded.clone();
    let source_paths = Arc::new(Mutex::new(BTreeSet::new()));
    let event_roots = source_paths.clone();
    let mut watcher =
        notify::recommended_watcher(move |event: notify::Result<Event>| match event {
            Ok(event) if event.need_rescan() || relevant(&event, &event_roots.lock().unwrap()) => {
                let _ = signal.try_send(());
            }
            Err(error) => {
                eprintln!("o3b: watcher reconciliation needed: {error}");
                skipped.store(true, Ordering::Release);
                let _ = signal.try_send(());
            }
            _ => {}
        })?;
    let mut subscribed = BTreeSet::<PathBuf>::new();
    loop {
        if degraded.swap(false, Ordering::AcqRel) {
            for root in std::mem::take(&mut subscribed) {
                let _ = watcher.unwatch(&root);
            }
            // Watches are rearmed below. Manual builds also validate from disk.
        }
        match source_roots() {
            Ok(roots) => {
                // Recursive watches cover descendants. Event filtering still needs every
                // declared root, including external sources below an excluded directory.
                let subscriptions = roots
                    .iter()
                    .filter(|root| !root.ancestors().skip(1).any(|path| roots.contains(path)))
                    .cloned()
                    .collect();
                *source_paths.lock().unwrap() = roots;
                update(&mut watcher, &mut subscribed, subscriptions);
            }
            Err(error) => eprintln!("o3b: {error}"),
        }
        if let Err(error) = refresh() {
            eprintln!("o3b: {error}");
        }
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
    subscribed: &mut BTreeSet<PathBuf>,
    roots: BTreeSet<PathBuf>,
) {
    let removed: Vec<_> = subscribed.difference(&roots).cloned().collect();
    for root in removed {
        let _ = watcher.unwatch(&root);
        subscribed.remove(&root);
    }
    for root in roots {
        if subscribed.contains(&root) {
            continue;
        }
        match watcher.watch(&root, RecursiveMode::Recursive) {
            Ok(()) => {
                subscribed.insert(root);
            }
            Err(error) => eprintln!(
                "o3b: {} will use periodic reconciliation: {error}",
                root.display()
            ),
        }
    }
}

fn relevant(event: &Event, roots: &BTreeSet<PathBuf>) -> bool {
    !matches!(event.kind, EventKind::Access(_))
        && event.paths.iter().any(|path| {
            roots.iter().any(|root| {
                path.strip_prefix(root).is_ok_and(|relative| {
                    !relative
                        .iter()
                        .any(|name| crate::discovery::ignored_directory_name(Path::new(name)))
                })
            })
        })
}
