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
        // inotify drops the watch of a doc directory that is deleted or moved away, and the
        // non-recursive root watch does not add the one made at its path; the new directory may
        // even have the old inode, so the marks of the events decide, not the identity. A mark is
        // made before its wake: a `CREATE` heard before this arm is taken here, one heard while
        // it runs or after it by the next arm, which its own wake brings. An arm makes no event
        // that names a doc directory, so a mark is one re-arm. A marked directory that is absent
        // is only forgotten; its `CREATE` marks it again and it is watched then.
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

    /// R174a-W1: which paths of an event are a doc directory itself.
    #[test]
    fn doc_dirs_named_has_this_truth_table() {
        let root = Path::new("/store");
        let named = |relative: &[&str]| doc_dirs_named(root, &paths(root, relative));
        assert_eq!(named(&["items"]), [root.join("items")]);
        assert_eq!(named(&["workflows"]), [root.join("workflows")]);
        assert_eq!(named(&["blobs"]), [root.join("blobs")]);
        // A trailing slash is the same directory.
        assert_eq!(
            doc_dirs_named(root, &[PathBuf::from("/store/items/")]),
            [root.join("items")]
        );
        for relative in [
            "",
            "items/x.md",
            "items/a/b",
            "blobs/ab",
            ".noted",
            ".noted/repos",
            "items.bak",
            "workflows.old",
            "noted.toml",
            "README.md",
            "other/items",
        ] {
            assert!(
                named(&[relative]).is_empty(),
                "{relative:?} is not a doc directory itself"
            );
        }
        assert!(doc_dirs_named(root, &[PathBuf::from("/elsewhere/items")]).is_empty());
        assert!(doc_dirs_named(root, &[PathBuf::from("/storeitems")]).is_empty());
        assert!(doc_dirs_named(root, &[PathBuf::from("items")]).is_empty());
        assert!(doc_dirs_named(root, &[]).is_empty());
        // Each directory once, in the order of `DOC_DIRS`, from any position of a rename.
        assert_eq!(
            named(&["blobs", "x", "items", "blobs"]),
            [root.join("items"), root.join("blobs")]
        );
    }

    #[test]
    fn only_a_create_a_remove_or_a_rename_can_replace_a_path() {
        use notify::event::{
            AccessKind, AccessMode, CreateKind, DataChange, MetadataKind, RemoveKind, RenameMode,
        };
        for kind in [
            EventKind::Create(CreateKind::Folder),
            EventKind::Create(CreateKind::Any),
            EventKind::Remove(RemoveKind::Folder),
            EventKind::Remove(RemoveKind::Any),
            EventKind::Modify(ModifyKind::Name(RenameMode::From)),
            EventKind::Modify(ModifyKind::Name(RenameMode::To)),
            EventKind::Modify(ModifyKind::Name(RenameMode::Both)),
            EventKind::Modify(ModifyKind::Name(RenameMode::Any)),
        ] {
            assert!(replaces_a_path(&kind), "{kind:?}");
        }
        for kind in [
            EventKind::Any,
            EventKind::Other,
            EventKind::Access(AccessKind::Open(AccessMode::Any)),
            EventKind::Access(AccessKind::Close(AccessMode::Write)),
            EventKind::Modify(ModifyKind::Data(DataChange::Any)),
            EventKind::Modify(ModifyKind::Metadata(MetadataKind::Any)),
            EventKind::Modify(ModifyKind::Any),
        ] {
            assert!(!replaces_a_path(&kind), "{kind:?}");
        }
    }

    /// What the callback decides from an event, with no watcher: the wake is the old rule, and
    /// the new part is which doc directories are marked.
    #[test]
    fn an_event_is_heard_as_a_wake_and_the_doc_directories_to_forget() {
        use notify::event::{
            AccessKind, AccessMode, CreateKind, DataChange, Flag, MetadataKind, RemoveKind,
            RenameMode,
        };
        let root = Path::new("/store");
        let event = |kind: EventKind, relative: &[&str]| {
            let mut event = Event::new(kind);
            for r in relative {
                event = event.add_path(root.join(r));
            }
            Ok(event)
        };
        let heard = |scan: bool, forget: &[&str]| Heard {
            scan,
            forget: forget.iter().map(|name| root.join(name)).collect(),
        };
        let folder = EventKind::Create(CreateKind::Folder);
        let removed = EventKind::Remove(RemoveKind::Folder);
        let renamed = |mode| EventKind::Modify(ModifyKind::Name(mode));

        assert_eq!(
            hear(root, &event(folder, &["items"])),
            heard(true, &["items"])
        );
        assert_eq!(
            hear(root, &event(folder, &["workflows"])),
            heard(true, &["workflows"])
        );
        assert_eq!(
            hear(root, &event(removed, &["blobs"])),
            heard(true, &["blobs"])
        );
        assert_eq!(
            hear(root, &event(renamed(RenameMode::From), &["items"])),
            heard(true, &["items"])
        );
        assert_eq!(
            hear(root, &event(renamed(RenameMode::To), &["items"])),
            heard(true, &["items"])
        );
        // A rename names both ends: the directory is the one that is moved away or back.
        assert_eq!(
            hear(root, &event(renamed(RenameMode::Both), &["items", "x"])),
            heard(true, &["items"])
        );
        assert_eq!(
            hear(root, &event(renamed(RenameMode::Both), &["x", "items"])),
            heard(true, &["items"])
        );
        assert_eq!(
            hear(root, &event(renamed(RenameMode::Both), &["items", "blobs"])),
            heard(true, &["items", "blobs"])
        );

        // The old rule, unchanged, and nothing forgotten for what is inside a doc directory.
        assert_eq!(hear(root, &event(folder, &["items/sub"])), heard(true, &[]));
        assert_eq!(
            hear(
                root,
                &event(EventKind::Create(CreateKind::File), &["items/x.md"])
            ),
            heard(true, &[])
        );
        assert_eq!(
            hear(
                root,
                &event(
                    EventKind::Modify(ModifyKind::Data(DataChange::Any)),
                    &["noted.toml"]
                )
            ),
            heard(true, &[])
        );
        assert_eq!(
            hear(
                root,
                &event(
                    EventKind::Modify(ModifyKind::Metadata(MetadataKind::Any)),
                    &["items"]
                )
            ),
            heard(true, &[]),
            "a change of metadata wakes the worker but the watch is still there"
        );
        // Nothing under `.noted/` and no look-alike wakes or forgets anything.
        for relative in [".noted", ".noted/repos", "items.bak", "README.md"] {
            assert_eq!(
                hear(root, &event(folder, &[relative])),
                heard(false, &[]),
                "{relative:?}"
            );
            assert_eq!(
                hear(root, &event(removed, &[relative])),
                heard(false, &[]),
                "{relative:?}"
            );
        }
        // Reading a directory is not a change, even of a doc directory.
        assert_eq!(
            hear(
                root,
                &event(
                    EventKind::Access(AccessKind::Open(AccessMode::Any)),
                    &["items"]
                )
            ),
            heard(false, &[])
        );
        // An error, or events lost: scan; after a loss every doc directory is watched again.
        assert_eq!(
            hear(root, &Err(notify::Error::generic("a failure"))),
            heard(true, &[])
        );
        let lost = Ok(Event::new(EventKind::Other).set_flag(Flag::Rescan));
        assert_eq!(
            hear(root, &lost),
            heard(true, &["items", "workflows", "blobs"])
        );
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

    fn wait_until(what: &str, done: impl Fn() -> bool) {
        let until = Instant::now() + WAKE;
        while !done() {
            assert!(Instant::now() < until, "{what}");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    /// Nothing here says that the identity of the new directory differs: a file system may give
    /// it the inode of the old one, and then only the events say that it was replaced (R174a-W1).
    #[test]
    fn a_directory_that_is_replaced_is_watched_again() {
        let (_dir, root, mut watching, events, _wake) = watcher_on(&["items"]);
        let items = root.join("items");
        fs::remove_dir(&items).unwrap();
        fs::create_dir(&items).unwrap();
        assert!(events.recv_timeout(WAKE).is_ok());
        wait_until("an event named items/ and the callback marked it", || {
            lock(&watching.marked).contains(&items)
        });
        assert!(watching.arm(&root).unwrap(), "items/ is watched again");
        assert!(watching.watched.contains_key(&items));
        std::thread::sleep(std::time::Duration::from_millis(500));
        while events.try_recv().is_ok() {}
        fs::write(items.join("y.md"), b"y").unwrap();
        assert!(events.recv_timeout(WAKE).is_ok());
    }

    /// The directory is not replaced here, so its identity is the same before and after: only the
    /// mark makes `arm` watch it again. The watch is dropped by hand, as inotify drops the watch
    /// of a directory that is deleted or moved away.
    #[test]
    fn a_marked_directory_is_watched_again_though_it_is_the_same_directory() {
        let (_dir, root, mut watching, events, _wake) = watcher_on(&["items"]);
        let items = root.join("items");
        let held = watching.watched[&items];
        watching.watcher.unwatch(&items).expect("it was watched");
        fs::write(items.join("a.md"), b"a").unwrap();
        assert!(
            events.recv_timeout(QUIET).is_err(),
            "the watch is gone: a write in items/ is not heard"
        );

        // Without a mark `arm` trusts the identity, which is the same: it does nothing. (The
        // set is emptied first: FSEvents may have reported a stale CREATE of `items/`, made a
        // moment before the stream started.)
        lock(&watching.marked).clear();
        assert!(!watching.arm(&root).unwrap());

        // Marks go into a set: a flood of events names the directory many times.
        for _ in 0..1000 {
            lock(&watching.marked).insert(items.clone());
        }
        assert_eq!(lock(&watching.marked).len(), 1);
        assert!(watching.arm(&root).unwrap(), "watched again");
        assert_eq!(watching.watched[&items], held, "the same directory");
        assert!(lock(&watching.marked).is_empty(), "one arm takes the marks");
        assert!(
            !watching.arm(&root).unwrap(),
            "and the next has nothing to do"
        );

        std::thread::sleep(std::time::Duration::from_millis(500));
        while events.try_recv().is_ok() {}
        fs::write(items.join("b.md"), b"b").unwrap();
        assert!(
            events.recv_timeout(WAKE).is_ok(),
            "heard through the new watch"
        );
    }

    #[test]
    fn a_marked_directory_that_is_absent_is_forgotten_and_watched_when_it_is_back() {
        let (_dir, root, mut watching, events, _wake) = watcher_on(&["items", "blobs"]);
        let items = root.join("items");
        fs::remove_dir(&items).unwrap();
        lock(&watching.marked).insert(items.clone());
        // What `arm` returns is not asserted: FSEvents may add a stale mark of its own (a
        // CREATE for `blobs/`, made a moment before the stream started), which is watched again.
        watching.arm(&root).unwrap();
        assert!(
            !watching.watched.contains_key(&items),
            "forgotten, and not watched while it is absent"
        );
        assert!(watching.watched.contains_key(&root.join("blobs")));

        fs::create_dir(&items).unwrap();
        assert!(watching.arm(&root).unwrap(), "it is back");
        assert!(watching.watched.contains_key(&items));
        std::thread::sleep(std::time::Duration::from_millis(500));
        while events.try_recv().is_ok() {}
        fs::write(items.join("c.md"), b"c").unwrap();
        assert!(events.recv_timeout(WAKE).is_ok());
    }

    /// A direct child of the root that is named `.noted` is not store data, though the root
    /// watch reports it; this fails if the rule of `needs_scan` starts to accept it.
    #[test]
    fn a_noted_directory_made_after_the_start_gives_no_wake() {
        let (_dir, root, _watching, events, _wake) = watcher_on(&["items"]);
        fs::create_dir_all(root.join(".noted/repos/A-B")).unwrap();
        fs::write(root.join(".noted/index.json"), b"{}").unwrap();
        fs::rename(root.join(".noted"), root.join(".noted-moved")).unwrap();
        assert!(
            events.recv_timeout(QUIET).is_err(),
            "making, filling and moving .noted woke the worker"
        );
    }

    #[test]
    fn a_root_that_is_gone_is_an_error_so_that_the_worker_falls_back_to_periodic_scans() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("absent");
        let (wake, _events) = mpsc::sync_channel(1);
        assert!(Watching::new(&root, wake).is_err());
    }
}
