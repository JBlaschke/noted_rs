//! One worker per subscribed store. Journal delivery is ordered under the same lock as writes;
//! filesystem notifications only tell us when a full reconcile may be needed.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak, mpsc};
use std::time::Instant;

use notify::{Config, Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};

use super::{Inner, Store};
use crate::limits::{RECONCILE_DEBOUNCE, WATCH_RESCAN_INTERVAL};

pub(super) fn start(store: &Store) -> io::Result<()> {
    let root = store.dir().to_owned();
    let weak = Arc::downgrade(&store.inner);
    std::thread::Builder::new()
        .name("noted-store-watch".into())
        .spawn(move || run(root, weak))?;
    Ok(())
}

/// Whether a change at any of `paths` can alter a doc: the root itself, `noted.toml` and what is
/// under `items/`, `workflows/` and `blobs/`. Nothing under `.noted/` and nothing outside `root`.
fn needs_scan(root: &Path, paths: &[PathBuf]) -> bool {
    paths.iter().any(|p| {
        let Ok(relative) = p.strip_prefix(root) else {
            return false;
        };
        relative.as_os_str().is_empty()
            || relative == Path::new("noted.toml")
            || ["items", "workflows", "blobs"]
                .iter()
                .any(|dir| relative.starts_with(dir))
    })
}

fn watch(root: &Path, wake: mpsc::SyncSender<()>) -> notify::Result<RecommendedWatcher> {
    let prefix = root.to_owned();
    let mut watcher = RecommendedWatcher::new(
        move |event: notify::Result<Event>| {
            let scan = match event {
                Err(_) => true,
                Ok(e) if e.need_rescan() => true,
                Ok(e) if matches!(e.kind, EventKind::Access(_)) => false,
                Ok(e) => needs_scan(&prefix, &e.paths),
            };
            if scan {
                let _ = wake.try_send(());
            }
        },
        Config::default().with_follow_symlinks(false),
    )?;
    watcher.watch(root, RecursiveMode::Recursive)?;
    Ok(watcher)
}

fn run(root: PathBuf, weak: Weak<Inner>) {
    let (wake, events) = mpsc::sync_channel(1);
    // Keep the channel connected even when the platform cannot supply a watcher.
    let watcher = watch(&root, wake.clone());
    if let Err(ref error) = watcher {
        tracing::warn!(%error, "using periodic store scans");
    }
    let scan_interval = if watcher.is_ok() {
        WATCH_RESCAN_INTERVAL
    } else {
        RECONCILE_DEBOUNCE
    };
    let mut tail = Instant::now() + RECONCILE_DEBOUNCE;
    // Cover changes between registering the subscriber and arming the watcher.
    let mut scan = tail;
    let mut dirty = None;
    loop {
        let deadline = tail.min(scan).min(dirty.unwrap_or(scan));
        if events
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .is_ok()
        {
            dirty = Some(Instant::now() + RECONCILE_DEBOUNCE);
        }
        let Some(inner) = weak.upgrade() else { break };
        let store = Store { inner };
        let now = Instant::now();
        let result = if now >= scan || dirty.is_some_and(|d| now >= d) {
            dirty = None;
            scan = now + scan_interval;
            store.reconcile().map(|_| ())
        } else if now >= tail {
            store.transaction(|_, _| Ok(()))
        } else {
            continue;
        };
        tail = Instant::now() + RECONCILE_DEBOUNCE;
        if let Err(error) = result {
            tracing::warn!(%error, "could not refresh the store change feed");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(root: &Path, relative: &[&str]) -> Vec<PathBuf> {
        relative.iter().map(|r| root.join(r)).collect()
    }

    /// The truth table of the rule before and after the watched paths changed (`DESIGN.md` §11,
    /// "The store's watcher"): it was written against the inline rule and passes unchanged.
    #[test]
    fn needs_scan_has_the_truth_table_of_the_inline_rule() {
        let root = Path::new("/store");
        for relative in [
            "",
            "noted.toml",
            "items",
            "items/01J0000000000000000000000.md",
            "items/a/b/c.md",
            "workflows",
            "workflows/simple.toml",
            "blobs",
            "blobs/ab/abcdef",
        ] {
            assert!(
                needs_scan(root, &paths(root, &[relative])),
                "{relative:?} should need a scan"
            );
        }
        for relative in [
            ".noted",
            ".noted/index.json",
            ".noted/changes.jsonl",
            ".noted/repos",
            ".noted/repos/A-B/.git/HEAD",
            ".noted/repos/A-B/.git/objects/ab/cdef",
            "README.md",
            "noted.toml.bak",
            "items.bak/x.md",
            "other/items/x.md",
        ] {
            assert!(
                !needs_scan(root, &paths(root, &[relative])),
                "{relative:?} should not need a scan"
            );
        }
        assert!(!needs_scan(root, &[PathBuf::from("/elsewhere/items/x.md")]));
        assert!(!needs_scan(root, &[PathBuf::from("/storeitems/x.md")]));
        assert!(!needs_scan(root, &[]));
    }

    #[test]
    fn needs_scan_is_true_when_any_of_the_paths_is_a_doc_path() {
        let root = Path::new("/store");
        assert!(needs_scan(
            root,
            &paths(root, &[".noted/index.json", "README.md", "items/x.md"])
        ));
        assert!(!needs_scan(
            root,
            &paths(root, &[".noted/index.json", "README.md"])
        ));
    }
}
