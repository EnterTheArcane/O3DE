// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use notify::event::ModifyKind;
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};

use crate::Result;

#[tracing::instrument(name = "watch.run", skip_all)]
pub fn run(
    platform: &str,
    profile: Option<&Path>,
    source_roots: impl Fn() -> Result<BTreeSet<PathBuf>>,
    mut refresh: impl FnMut() -> Result<()>,
) -> Result<()> {
    let (signal, events) = mpsc::sync_channel(1);
    let rearm = Arc::new(AtomicBool::new(false));
    let rearm_requested = rearm.clone();
    let restricted = crate::discovery::restricted_platform(platform)?;
    let event_platform = restricted.map(str::to_owned);
    let settings_files: BTreeMap<_, _> = crate::project::manifest_path()
        .iter()
        .map(PathBuf::as_path)
        .chain(profile)
        .map(|path| (watch_path(path), RecursiveMode::NonRecursive))
        .collect();
    let inputs = Arc::new(Mutex::new(settings_files.clone()));
    let event_inputs = inputs.clone();
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<Event>| {
        match event {
            Ok(event) => {
                let inputs = event_inputs.lock().unwrap();
                if !event.need_rescan() && !relevant(&event, &inputs, event_platform.as_deref()) {
                    return;
                }
                if event.need_rescan() || replaces_root(&event, &inputs) {
                    rearm_requested.store(true, Ordering::Release);
                }
            }
            Err(error) => {
                eprintln!("Forge: watcher reconciliation needed: {error}");
                rearm_requested.store(true, Ordering::Release);
            }
        }
        let _ = signal.try_send(());
    })?;
    let mut subscribed = BTreeMap::<PathBuf, RecursiveMode>::new();
    loop {
        if rearm.swap(false, Ordering::AcqRel) {
            for (root, _) in std::mem::take(&mut subscribed) {
                let _ = watcher.unwatch(&root);
            }
            // Watches are rearmed below. Manual builds also validate from disk.
        }
        match source_roots().and_then(|roots| {
            let mut paths = settings_files.clone();
            paths.extend(
                roots
                    .into_iter()
                    .map(|path| (crate::ninja::native_path(path), RecursiveMode::Recursive)),
            );
            if let Some(platform) = restricted {
                for registration in crate::discovery::restricted_registrations()? {
                    let root = watch_path(&registration);
                    paths.insert(root.join("restricted.json"), RecursiveMode::NonRecursive);
                    let directory = root.join(platform);
                    // Discovery rejects overlays outside their registration. Watch such a link
                    // through its parent so replacing it with a valid directory still works.
                    let mode = if watch_path(&directory).starts_with(&root) {
                        RecursiveMode::Recursive
                    } else {
                        RecursiveMode::NonRecursive
                    };
                    paths.insert(directory, mode);
                }
            }
            Ok(paths)
        }) {
            Ok(paths) => *inputs.lock().unwrap() = paths,
            Err(error) => eprintln!("Forge: {error}"),
        }
        let subscriptions = subscriptions(&inputs.lock().unwrap());
        update(&mut watcher, &mut subscribed, subscriptions);
        if let Err(error) = tracing::info_span!("watch.refresh").in_scope(&mut refresh) {
            eprintln!("Forge: {error}");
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

// Keep future paths and atomic replacements addressable through the nearest existing directory.
fn watch_path(path: &Path) -> PathBuf {
    if let Some(directory) = path.ancestors().find(|dir| dir.is_dir())
        && let Ok(canonical) = std::fs::canonicalize(directory)
    {
        return crate::ninja::native_path(canonical.join(path.strip_prefix(directory).unwrap()));
    }
    crate::ninja::native_path(path.to_owned())
}

fn subscriptions(inputs: &BTreeMap<PathBuf, RecursiveMode>) -> BTreeMap<PathBuf, RecursiveMode> {
    let mut result = BTreeMap::new();
    for (path, mode) in inputs {
        let (directory, mode) = if *mode == RecursiveMode::Recursive && path.is_dir() {
            (path.as_path(), RecursiveMode::Recursive)
        } else if let Some(parent) = path.ancestors().skip(1).find(|dir| dir.is_dir()) {
            // File replacement and the first creation of a missing subtree arrive at the parent.
            (parent, RecursiveMode::NonRecursive)
        } else {
            continue;
        };
        if !directory
            .ancestors()
            .any(|p| result.get(p) == Some(&RecursiveMode::Recursive))
        {
            // A recursive watch can stay attached to a directory that has been moved away.
            if mode == RecursiveMode::Recursive
                && let Some(parent) = directory.parent()
            {
                result
                    .entry(parent.to_owned())
                    .or_insert(RecursiveMode::NonRecursive);
            }
            result.insert(directory.to_owned(), mode);
        }
    }
    result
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
                "Forge: {} will use periodic reconciliation: {error}",
                root.display()
            ),
        }
    }
}

fn replaces_root(event: &Event, inputs: &BTreeMap<PathBuf, RecursiveMode>) -> bool {
    matches!(
        event.kind,
        EventKind::Any
            | EventKind::Create(_)
            | EventKind::Remove(_)
            | EventKind::Modify(ModifyKind::Name(_))
    ) && event.paths.iter().any(|path| {
        let path = crate::ninja::native_path(path.clone());
        inputs
            .iter()
            .any(|(root, mode)| *mode == RecursiveMode::Recursive && root.starts_with(&path))
    })
}

fn relevant(
    event: &Event,
    inputs: &BTreeMap<PathBuf, RecursiveMode>,
    restricted: Option<&str>,
) -> bool {
    !matches!(event.kind, EventKind::Access(_))
        && event.paths.iter().any(|path| {
            let path = crate::ninja::native_path(path.clone());
            inputs.iter().any(|(root, mode)| {
                root.starts_with(&path)
                    || (*mode == RecursiveMode::Recursive
                        && path
                            .strip_prefix(root)
                            .is_ok_and(|path| relevant_source(path, restricted)))
            })
        })
}

fn relevant_source(relative: &Path, restricted: Option<&str>) -> bool {
    let matches = |name: &std::ffi::OsStr, text: &str| {
        name == text || (cfg!(windows) && name.eq_ignore_ascii_case(text))
    };
    let mut settings = relative.iter();
    if settings.next().is_some_and(|name| matches(name, "user"))
        && settings
            .next()
            .is_some_and(|name| matches(name, "project.json"))
        && settings.next().is_none()
    {
        return true;
    }
    let mut components = relative.iter();
    while let Some(name) = components.next() {
        if (matches(name, crate::discovery::WORKSPACE_CONFIG)
            || matches(name, crate::settings::USER_FILE))
            && components.clone().next().is_none()
        {
            return true;
        }
        if !crate::discovery::ignored_directory_name(Path::new(name), true) {
            continue;
        }
        // Local overlays live under an otherwise excluded restricted/<platform> directory.
        let Some(platform) = restricted else {
            return false;
        };
        if !matches(name, "restricted")
            || components
                .next()
                .is_some_and(|part| !matches(part, platform))
        {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_selected_local_restricted_tree_wakes_the_watcher() {
        let path = Path::new("Gems/Example/restricted/ExampleConsole/Code/FORGE");
        assert!(relevant_source(path, Some("ExampleConsole")));
        assert!(!relevant_source(path, Some("OtherConsole")));
        assert!(!relevant_source(path, None));
        assert!(relevant_source(Path::new("Platform/Windows/FORGE"), None));
        assert!(!relevant_source(
            Path::new("Build/restricted/ExampleConsole/FORGE"),
            Some("ExampleConsole")
        ));
        for platform in ["", "..", "../outside", "one/two"] {
            assert!(crate::discovery::restricted_platform(platform).is_err());
        }
    }

    #[test]
    fn workspace_config_changes_wake_the_watcher() {
        assert!(relevant_source(Path::new(".forgeconfig"), None));
        assert!(relevant_source(Path::new(".forgeconfig.user"), None));
        assert!(relevant_source(Path::new("Nested/.forgeconfig"), None));
        assert!(!relevant_source(Path::new("Build/.forgeconfig"), None));
    }
}
