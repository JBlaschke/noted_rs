//! One worker per subscribed store. Journal delivery is ordered under the same lock as writes;
//! filesystem notifications only tell us when a full reconcile may be needed.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak, mpsc};
use std::time::Instant;

use notify::event::ModifyKind;
use notify::{Config, Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};

use super::{Inner, Store};
use crate::limits::{RECONCILE_DEBOUNCE, WATCH_RESCAN_INTERVAL};

/// The directories of the store root that hold docs; the rest of the root is not store data.
const DOC_DIRS: [&str; 3] = ["items", "workflows", "blobs"];

pub(super) fn start(store: &Store) -> io::Result<()> {
    let root = store.dir().to_owned();
    let weak = Arc::downgrade(&store.inner);
    std::thread::Builder::new()
        .name("noted-store-watch".into())
        .spawn(move || run(root, weak))?;
    Ok(())
}

/// What to watch under `root`: the root itself without recursion (for `noted.toml` and for a doc
/// directory that appears), then each of `items/`, `workflows/` and `blobs/` that is a directory,
/// with recursion. Nothing under `.noted/` is listed, so a clone there costs no watch.
fn watch_plan(root: &Path, is_dir: &dyn Fn(&Path) -> bool) -> Vec<(PathBuf, RecursiveMode)> {
    let mut plan = vec![(root.to_owned(), RecursiveMode::NonRecursive)];
    for name in DOC_DIRS {
        let dir = root.join(name);
        if is_dir(&dir) {
            plan.push((dir, RecursiveMode::Recursive));
        }
    }
    plan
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
            || DOC_DIRS.iter().any(|dir| relative.starts_with(dir))
    })
}

/// The doc directories (`root/items`, `root/workflows`, `root/blobs`) that `paths` name
/// themselves, not what is inside them.
fn doc_dirs_named(root: &Path, paths: &[PathBuf]) -> Vec<PathBuf> {
    DOC_DIRS
        .iter()
        .map(|name| root.join(name))
        .filter(|dir| paths.contains(dir))
        .collect()
}

/// Whether an event of this kind can mean that a directory was made, removed or moved at its
/// path, so that the watch the backend held for that path may be gone or may be another one.
fn replaces_a_path(kind: &EventKind) -> bool {
    matches!(
        kind,
        EventKind::Create(_) | EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(_))
    )
}

/// What the callback takes from one event.
#[derive(Debug, Default, PartialEq, Eq)]
struct Heard {
    /// Wake the worker: a doc may have changed.
    scan: bool,
    /// Doc directories whose watch must be made again at the next `arm`, whatever their identity.
    forget: Vec<PathBuf>,
}

fn hear(root: &Path, event: &notify::Result<Event>) -> Heard {
    match event {
        Err(_) => Heard {
            scan: true,
            forget: Vec::new(),
        },
        // Events were lost: a doc directory may have been replaced without a word about it.
        Ok(e) if e.need_rescan() => Heard {
            scan: true,
            forget: DOC_DIRS.iter().map(|name| root.join(name)).collect(),
        },
        Ok(e) if matches!(e.kind, EventKind::Access(_)) => Heard::default(),
        Ok(e) => Heard {
            scan: needs_scan(root, &e.paths),
            forget: if replaces_a_path(&e.kind) {
                doc_dirs_named(root, &e.paths)
            } else {
                Vec::new()
            },
        },
    }
}

fn is_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir())
}

/// The doc directories to watch again, filled by the callback and emptied by `arm`.
type Marks = Arc<Mutex<HashSet<PathBuf>>>;

fn lock(marks: &Marks) -> MutexGuard<'_, HashSet<PathBuf>> {
    marks.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Tells a directory from another one made at the same path.
type Identity = Option<(u64, u64)>;

#[cfg(unix)]
fn identity(path: &Path) -> Identity {
    use std::os::unix::fs::MetadataExt;
    fs::symlink_metadata(path)
        .ok()
        .map(|meta| (meta.dev(), meta.ino()))
}

#[cfg(not(unix))]
fn identity(_: &Path) -> Identity {
    None
}

struct Watching {
    watcher: RecommendedWatcher,
    watched: HashMap<PathBuf, Identity>,
    refused: HashSet<PathBuf>,
    marked: Marks,
    /// Everything that `watch_plan` lists is watched.
    complete: bool,
}

impl Watching {
    fn new(root: &Path, wake: mpsc::SyncSender<()>) -> notify::Result<Watching> {
        let prefix = root.to_owned();
        let marked = Marks::default();
        let marks = marked.clone();
        let watcher = RecommendedWatcher::new(
            move |event: notify::Result<Event>| {
                let heard = hear(&prefix, &event);
                // The mark goes in before the wake, so the arm that the wake leads to finds it.
                if !heard.forget.is_empty() {
                    lock(&marks).extend(heard.forget);
                }
                if heard.scan {
                    let _ = wake.try_send(());
                }
            },
            Config::default().with_follow_symlinks(false),
        )?;
        let mut watching = Watching {
            watcher,
            watched: HashMap::new(),
            refused: HashSet::new(),
            marked,
            complete: false,
        };
        watching.arm(root)?;
        Ok(watching)
    }

    /// Watches what `watch_plan` lists and is not watched yet, and forgets a directory that is
    /// gone, was made again or that an event named itself. Says whether it watched something
    /// new. A refusal of the root is an error; one of a doc directory is logged once and tried
    /// again at the next scan.
    fn arm(&mut self, root: &Path) -> notify::Result<bool> {
        // A directory that is deleted or moved away loses its watch (inotify drops it), and one
        // made at its path is announced to the root watch only, which does not recurse. Its
        // identity may be the same (inodes are reused), so the events decide, not the identity.
        // A mark is made before its wake and taken here once: one made while this arm runs is
        // taken by the next, which its own wake brings. A marked directory that is absent is
        // only forgotten; its `CREATE` marks it again and it is watched then.
        let marked = std::mem::take(&mut *lock(&self.marked));
        for path in marked {
            if self.watched.remove(&path).is_some() {
                let _ = self.watcher.unwatch(&path);
            }
        }
        self.watched.retain(|path, _| is_dir(path));
        let mut added = false;
        let mut complete = true;
        for (path, mode) in watch_plan(root, &is_dir) {
            let id = identity(&path);
            match self.watched.get(&path) {
                Some(held) if *held == id => continue,
                // Another directory has taken the place of the one that was watched.
                Some(_) => {
                    let _ = self.watcher.unwatch(&path);
                }
                None => {}
            }
            match self.watcher.watch(&path, mode) {
                Ok(()) => {
                    self.refused.remove(&path);
                    self.watched.insert(path, id);
                    added = true;
                }
                Err(error) if path == root => return Err(error),
                Err(error) => {
                    complete = false;
                    if self.refused.insert(path.clone()) {
                        tracing::warn!(%error, path = %path.display(), "could not watch a store directory");
                    }
                }
            }
        }
        self.complete = complete;
        Ok(added)
    }
}

fn run(root: PathBuf, weak: Weak<Inner>) {
    let (wake, events) = mpsc::sync_channel(1);
    // Keep the channel connected even when the platform cannot supply a watcher.
    let mut watching = Watching::new(&root, wake.clone());
    if let Err(ref error) = watching {
        tracing::warn!(%error, "using periodic store scans");
    }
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
            let result = store.reconcile().map(|_| ());
            // A directory that appeared is watched only now: what it held before is in this scan,
            // so scan again at once for what was made while it was being armed.
            if let Ok(watching) = &mut watching {
                match watching.arm(&root) {
                    Ok(true) => dirty = Some(Instant::now()),
                    Ok(false) => {}
                    Err(error) => tracing::warn!(%error, "could not watch the store"),
                }
            }
            scan = Instant::now()
                + match &watching {
                    Ok(watching) if watching.complete => WATCH_RESCAN_INTERVAL,
                    _ => RECONCILE_DEBOUNCE,
                };
            result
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

    fn make_dirs(root: &Path, relative: &[&str]) {
        for r in relative {
            fs::create_dir_all(root.join(r)).unwrap();
        }
    }

    fn asked_and_planned(root: &Path) -> (Vec<PathBuf>, Vec<(PathBuf, RecursiveMode)>) {
        let asked = std::cell::RefCell::new(Vec::new());
        let plan = watch_plan(root, &|path| {
            asked.borrow_mut().push(path.to_owned());
            is_dir(path)
        });
        (asked.into_inner(), plan)
    }

    #[test]
    fn the_plan_is_the_root_without_recursion_then_the_three_directories_with_it() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        make_dirs(
            root,
            &[
                "items",
                "workflows",
                "blobs",
                ".noted/repos/A-B/.git/objects/ab",
            ],
        );
        let (asked, plan) = asked_and_planned(root);
        assert_eq!(
            plan,
            [
                (root.to_owned(), RecursiveMode::NonRecursive),
                (root.join("items"), RecursiveMode::Recursive),
                (root.join("workflows"), RecursiveMode::Recursive),
                (root.join("blobs"), RecursiveMode::Recursive),
            ]
        );
        assert_eq!(
            asked,
            [
                root.join("items"),
                root.join("workflows"),
                root.join("blobs")
            ]
        );
        assert!(
            plan.iter()
                .all(|(path, _)| !path.starts_with(root.join(".noted")))
        );
    }

    #[test]
    fn a_directory_that_is_absent_or_not_a_directory_is_not_in_the_plan() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        make_dirs(root, &["items", "blobs"]);
        let (asked, plan) = asked_and_planned(root);
        assert_eq!(plan.len(), 3);
        assert_eq!(plan[2], (root.join("blobs"), RecursiveMode::Recursive));
        assert_eq!(asked.len(), 3);
        fs::write(root.join("workflows"), b"a file").unwrap();
        assert_eq!(asked_and_planned(root).1.len(), 3);
        fs::remove_dir(root.join("blobs")).unwrap();
        assert_eq!(asked_and_planned(root).1.len(), 2);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_in_place_of_a_directory_is_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        make_dirs(root, &["elsewhere"]);
        std::os::unix::fs::symlink(root.join("elsewhere"), root.join("items")).unwrap();
        assert_eq!(asked_and_planned(root).1.len(), 1);
    }

    const WAKE: std::time::Duration = std::time::Duration::from_secs(10);
    const QUIET: std::time::Duration = std::time::Duration::from_secs(2);

    /// A real file watcher on a copy of the layout; `root` is canonical, as `Store::dir()` is,
    /// because the platform reports canonical paths.
    fn watcher_on(
        relative: &[&str],
    ) -> (
        tempfile::TempDir,
        PathBuf,
        Watching,
        mpsc::Receiver<()>,
        mpsc::SyncSender<()>,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        make_dirs(&root, relative);
        let (wake, events) = mpsc::sync_channel(1);
        let watching = Watching::new(&root, wake.clone()).expect("a file watcher");
        // Let the platform's stream settle, then drop what the setup itself reported.
        std::thread::sleep(std::time::Duration::from_millis(500));
        while events.try_recv().is_ok() {}
        (dir, root, watching, events, wake)
    }

    #[test]
    fn files_and_directories_made_under_the_clone_directory_give_no_wake() {
        let (_dir, root, _watching, events, _wake) =
            watcher_on(&[".noted/repos", "items", "workflows", "blobs"]);
        for n in 0..20 {
            let objects = root.join(format!(".noted/repos/A-B/.git/objects/{n:02x}"));
            fs::create_dir_all(&objects).unwrap();
            fs::write(objects.join("pack"), b"x").unwrap();
            fs::write(
                root.join(".noted/repos/A-B/.git/HEAD"),
                b"ref: refs/heads/main\n",
            )
            .unwrap();
        }
        fs::write(root.join(".noted/index.json"), b"{}").unwrap();
        fs::write(root.join("README.md"), b"# not store data").unwrap();
        assert!(
            events.recv_timeout(QUIET).is_err(),
            "a change under .noted or to an unrelated file woke the worker"
        );
    }

    #[test]
    fn a_write_under_items_wakes_the_worker() {
        let (_dir, root, _watching, events, _wake) =
            watcher_on(&[".noted/repos", "items", "workflows", "blobs"]);
        fs::write(root.join("items/x.md"), b"x").unwrap();
        assert!(events.recv_timeout(WAKE).is_ok());
    }

    #[test]
    fn a_write_to_noted_toml_wakes_the_worker() {
        let (_dir, root, _watching, events, _wake) = watcher_on(&["items"]);
        fs::write(root.join("noted.toml"), b"x").unwrap();
        assert!(events.recv_timeout(WAKE).is_ok());
    }

    #[test]
    fn a_workflows_directory_made_later_wakes_the_worker_and_is_watched_after_the_next_arm() {
        let (_dir, root, mut watching, events, _wake) = watcher_on(&[".noted/repos", "items"]);
        assert!(!watching.watched.contains_key(&root.join("workflows")));
        fs::create_dir(root.join("workflows")).unwrap();
        assert!(
            events.recv_timeout(WAKE).is_ok(),
            "the new directory is seen by the root watch"
        );
        assert!(watching.arm(&root).unwrap(), "workflows/ is new");
        assert!(watching.watched.contains_key(&root.join("workflows")));
        assert!(!watching.arm(&root).unwrap(), "nothing more is new");
        std::thread::sleep(std::time::Duration::from_millis(500));
        while events.try_recv().is_ok() {}
        fs::write(root.join("workflows/simple.toml"), b"x").unwrap();
        assert!(events.recv_timeout(WAKE).is_ok());
    }

    #[test]
    fn a_directory_that_is_replaced_is_watched_again() {
        let (_dir, root, mut watching, events, _wake) = watcher_on(&["items"]);
        let before = watching.watched[&root.join("items")];
        fs::remove_dir(root.join("items")).unwrap();
        fs::create_dir(root.join("items")).unwrap();
        assert!(events.recv_timeout(WAKE).is_ok());
        assert!(watching.arm(&root).unwrap());
        assert_ne!(watching.watched[&root.join("items")], before);
        std::thread::sleep(std::time::Duration::from_millis(500));
        while events.try_recv().is_ok() {}
        fs::write(root.join("items/y.md"), b"y").unwrap();
        assert!(events.recv_timeout(WAKE).is_ok());
    }

    #[test]
    fn a_root_that_is_gone_is_an_error_so_that_the_worker_falls_back_to_periodic_scans() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("absent");
        let (wake, _events) = mpsc::sync_channel(1);
        assert!(Watching::new(&root, wake).is_err());
    }
}
