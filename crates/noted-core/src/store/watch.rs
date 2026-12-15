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

fn watch(root: &Path, wake: mpsc::SyncSender<()>) -> notify::Result<RecommendedWatcher> {
    let prefix = root.to_owned();
    let mut watcher = RecommendedWatcher::new(
        move |event: notify::Result<Event>| {
            let needs_scan = match event {
                Err(_) => true,
                Ok(e) if e.need_rescan() => true,
                Ok(e) if matches!(e.kind, EventKind::Access(_)) => false,
                Ok(e) => e.paths.iter().any(|p| {
                    let Ok(relative) = p.strip_prefix(&prefix) else {
                        return false;
                    };
                    relative.as_os_str().is_empty()
                        || relative == Path::new("noted.toml")
                        || ["items", "workflows", "blobs"]
                            .iter()
                            .any(|dir| relative.starts_with(dir))
                }),
            };
            if needs_scan {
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
