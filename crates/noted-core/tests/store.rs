//! WP-12: the public filesystem store API, using only temporary stores.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::Path;

use noted_core::limits::{MAX_BLOB_BYTES, MAX_DOC_BYTES};
use noted_core::store::{ACTOR_FS, fsio::write_atomic};
use noted_core::{
    BlobMeta, Change, DocPath, Expect, Hash, Item, ItemId, Store, StoreError, Workflow,
};
use tempfile::{TempDir, tempdir};

fn fresh() -> (TempDir, Store) {
    let dir = tempdir().unwrap();
    let store = Store::init(dir.path(), "test store").unwrap();
    (dir, store)
}

#[test]
fn newly_published_marker_is_visible_to_the_initializing_handle() {
    let (_dir, store) = fresh();
    let path = DocPath::config();
    let bytes = fs::read(store.dir().join(path.as_str())).unwrap();
    let hash = Hash::of(&bytes);
    let head = store.head_seq();
    assert_eq!(store.config().unwrap().name, "test store");
    assert_eq!(store.read(&path).unwrap(), Some((bytes, hash)));
    assert!(store.list().unwrap().contains(&(path.clone(), hash)));
    assert!(store.reconcile().unwrap().is_empty());
    assert_eq!(store.head_seq(), head);
    assert_eq!(
        store
            .changes_since(0, 2)
            .unwrap()
            .changes
            .into_iter()
            .find(|c| c.path == path)
            .unwrap()
            .hash,
        Some(hash)
    );
}

fn rename_case(from: &Path, to: &Path) {
    let intermediate = from.with_extension("case-test-tmp");
    fs::rename(from, &intermediate).unwrap();
    fs::rename(intermediate, to).unwrap();
}

#[test]
fn case_round_trips_are_seen_by_each_read_and_scan() {
    let (_dir, store) = fresh();
    let doc = workflow("simple");
    let bytes = Workflow::simple().to_bytes();
    let hash = Hash::of(&bytes);
    let root = store.dir();
    for (source, alias) in [
        (root.join(doc.as_str()), root.join("workflows/Simple.toml")),
        (root.join("workflows"), root.join("WORKFLOWS")),
    ] {
        for _ in 0..2 {
            assert_eq!(store.read(&doc).unwrap().unwrap().1, hash);
            rename_case(&source, &alias);
            assert_eq!(store.read(&doc).unwrap(), None);
            assert!(!store.list().unwrap().iter().any(|(p, _)| p == &doc));
            let gone = store.reconcile().unwrap();
            assert_eq!(gone.len(), 1);
            assert_eq!((&gone[0].path, gone[0].hash), (&doc, None));
            rename_case(&alias, &source);
            assert_eq!(store.read(&doc).unwrap().unwrap().0, bytes);
            assert!(store.list().unwrap().contains(&(doc.clone(), hash)));
            let back = store.reconcile().unwrap();
            assert_eq!(back.len(), 1);
            assert_eq!((&back[0].path, back[0].hash), (&doc, Some(hash)));
        }
    }
}

#[test]
fn bulk_item_pass_uses_current_names_and_keeps_per_item_errors() {
    let (_dir, store) = fresh();
    let root = store.dir();
    let id = ItemId::generate();
    let good = DocPath::item(&id);
    let large = DocPath::item(&ItemId::generate());
    let bytes = b"raw, even if not parseable \xff";
    fs::write(root.join(good.as_str()), bytes).unwrap();
    fs::write(
        root.join(large.as_str()),
        vec![0; MAX_DOC_BYTES as usize + 1],
    )
    .unwrap();
    fs::write(root.join(DocPath::events(&id).as_str()), b"opaque").unwrap();
    let check = |present| {
        let mut paths = Vec::new();
        store
            .visit_items(|path, read| {
                if path == good {
                    assert_eq!(read.unwrap(), (bytes.to_vec(), Hash::of(bytes)));
                } else {
                    assert_eq!(path, large);
                    assert!(matches!(
                        read,
                        Err(StoreError::TooLarge {
                            limit: MAX_DOC_BYTES
                        })
                    ));
                }
                paths.push(path);
                Ok(())
            })
            .unwrap();
        assert_eq!(paths.len(), if present { 2 } else { 1 });
        assert!(paths.contains(&large));
        assert_eq!(paths.contains(&good), present);
    };
    check(true);
    let exact = root.join(good.as_str());
    let alias = exact.with_extension("MD");
    rename_case(&exact, &alias);
    check(false);
    rename_case(&alias, &exact);
    check(true);
    rename_case(&root.join("items"), &root.join("Items"));
    store
        .visit_items(|_, _| panic!("a differently spelled items directory was visited"))
        .unwrap();
    rename_case(&root.join("Items"), &root.join("items"));
    check(true);
}

#[test]
fn visit_skips_leaf_renamed_during_callback() {
    rename_unvisited_item(false);
}

#[test]
fn visit_skips_parent_renamed_during_callback() {
    rename_unvisited_item(true);
}

#[test]
fn distinct_exact_hard_link_names_are_both_visited() {
    let (_dir, store) = fresh();
    let first = DocPath::item(&ItemId::generate());
    let second = DocPath::item(&ItemId::generate());
    let original = store.dir().join(first.as_str());
    let link = store.dir().join(second.as_str());
    fs::write(&original, b"shared").unwrap();
    fs::hard_link(&original, &link).unwrap();
    let mut paths = Vec::new();
    store
        .visit_items(|path, result| {
            assert_eq!(result.unwrap().0, b"shared");
            paths.push(path);
            Ok(())
        })
        .unwrap();
    assert_eq!(paths.len(), 2);
    assert!(paths.contains(&first) && paths.contains(&second));
    rename_case(&link, &link.with_extension("MD"));
    assert!(store.read(&first).unwrap().is_some());
    assert!(store.read(&second).unwrap().is_none());
}

fn rename_unvisited_item(rename_parent: bool) {
    let (_dir, store) = fresh();
    let docs = [
        DocPath::item(&ItemId::generate()),
        DocPath::item(&ItemId::generate()),
    ];
    let root = store.dir();
    let before = b"before rename";
    let after = b"edited under the new spelling";
    for doc in &docs {
        fs::write(root.join(doc.as_str()), before).unwrap();
    }
    assert_eq!(store.reconcile().unwrap().len(), 2);
    let mut first = None;
    store
        .visit_items(|doc, result| {
            assert_eq!(
                result.unwrap(),
                (before.to_vec(), Hash::of(before)),
                "wrong bytes for {doc}"
            );
            assert!(first.is_none(), "delivered a renamed path: {doc}");
            let other = docs.iter().find(|p| **p != doc).unwrap();
            let exact = root.join(other.as_str());
            let alias = if rename_parent {
                rename_case(&root.join("items"), &root.join("Items"));
                root.join("Items").join(exact.file_name().unwrap())
            } else {
                let alias = exact.with_extension("MD");
                rename_case(&exact, &alias);
                alias
            };
            fs::write(alias, after).unwrap();
            assert_eq!(store.read(other).unwrap(), None);
            first = Some(doc);
            Ok(())
        })
        .unwrap();
    let first = first.unwrap();
    let list = store.list().unwrap();
    let changes = store.reconcile().unwrap();
    assert_eq!(changes.len(), if rename_parent { 2 } else { 1 });
    for doc in docs {
        if rename_parent || doc != first {
            assert_eq!(store.read(&doc).unwrap(), None);
            assert!(!list.iter().any(|(p, _)| p == &doc));
            assert!(
                changes
                    .iter()
                    .any(|c| c.path == doc && c.hash.is_none() && c.actor == ACTOR_FS)
            );
        } else {
            assert!(list.contains(&(doc, Hash::of(before))));
        }
    }
}

#[test]
fn blob_lookup_observes_case_round_trips() {
    let (_dir, store) = fresh();
    let bytes = b"blob contents";
    let hash = store.put_blob(bytes).unwrap();
    let exact = store
        .dir()
        .join(DocPath::blob_meta(&hash).as_str())
        .with_extension("");
    let alias = exact.with_file_name(hash.to_string().to_ascii_uppercase());
    assert!(store.has_blob(&hash));
    rename_case(&exact, &alias);
    assert!(!store.has_blob(&hash));
    assert!(store.open_blob(&hash).unwrap().is_none());
    rename_case(&alias, &exact);
    assert!(store.has_blob(&hash));
}

#[test]
fn round_trip_with_an_in_place_edit_reconciles_the_returned_file() {
    let (_dir, store) = fresh();
    let doc = workflow("simple");
    store.list().unwrap();
    let exact = store.dir().join(doc.as_str());
    let alias = exact.with_file_name("Simple.toml");
    rename_case(&exact, &alias);
    let mut bytes = fs::read(&alias).unwrap();
    bytes.make_ascii_uppercase();
    fs::write(&alias, &bytes).unwrap();
    rename_case(&alias, &exact);
    let current = Hash::of(&bytes);
    assert_eq!(store.read(&doc).unwrap().unwrap().1, current);
    assert!(store.list().unwrap().contains(&(doc.clone(), current)));
    let changes = store.reconcile().unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!((&changes[0].path, changes[0].hash), (&doc, Some(current)));
}

#[test]
fn equal_file_stamps_and_a_schema_one_cache_cannot_hide_an_edit() {
    use std::time::{Duration, SystemTime};

    for reopen in [false, true] {
        let (dir, store) = fresh();
        let doc = DocPath::events(&ItemId::generate());
        let path = store.dir().join(doc.as_str());
        let old = store
            .write(&doc, b"old bytes", Expect::Absent, "writer")
            .unwrap();
        fs::write(&path, b"new bytes").unwrap();
        let expected = Hash::of(b"new bytes");
        File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(SystemTime::UNIX_EPOCH + Duration::new(1_700_000_000, 530_000_000))
            .unwrap();

        // Model two observations within one filesystem tick, without depending on its duration:
        // keep *every* live metadata field, but give the legacy cache the earlier journaled hash.
        // The ambiguous mtime is already in the past by the time the next scan runs.
        let index = store.state_dir().join("index.json");
        fs::remove_file(&index).unwrap();
        store.list().unwrap();
        let mut legacy: serde_json::Value =
            serde_json::from_slice(&fs::read(&index).unwrap()).unwrap();
        assert_eq!(legacy["schema"], 1);
        let hash = &mut legacy["files"][doc.as_str()]["hash"];
        assert_eq!(*hash, serde_json::json!(expected));
        *hash = serde_json::json!(old.hash.unwrap());
        let stale = serde_json::to_vec(&legacy).unwrap();
        fs::write(&index, &stale).unwrap();

        let store = if reopen {
            drop(store);
            Store::open(dir.path()).unwrap()
        } else {
            assert!(store.list().unwrap().contains(&(doc.clone(), expected)));
            assert_eq!(store.plan_head().unwrap(), old.seq);
            fs::write(&index, &stale).unwrap(); // reconcile must also work as the first observer
            assert_eq!(store.reconcile().unwrap().len(), 1);
            store
        };
        let changes = store.changes_since(old.seq, 2).unwrap().changes;
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].seq, old.seq + 1);
        assert_eq!(changes[0].path, doc);
        assert_eq!(changes[0].hash, Some(expected));
        assert_eq!(changes[0].actor, ACTOR_FS);
        assert!(store.reconcile().unwrap().is_empty());
        assert_eq!(store.plan_head().unwrap(), old.seq + 1);
    }
}

#[test]
fn live_handle_cannot_replace_foreign_marker_after_a_miss() {
    let (_dir, store) = fresh();
    let path = DocPath::config();
    let marker = store.dir().join(path.as_str());
    let local = fs::read(&marker).unwrap();
    let mut foreign = noted_core::config::StoreConfig::parse(&local).unwrap();
    foreign.id = ItemId::generate();
    fs::remove_file(&marker).unwrap();
    assert!(matches!(store.config(), Err(StoreError::NotAStore(_))));
    store.reconcile().unwrap();
    let head = store.head_seq();
    fs::write(&marker, foreign.to_bytes()).unwrap();
    for expect in [Expect::Any, Expect::Hash(Hash::of(&foreign.to_bytes()))] {
        assert!(
            matches!(store.write(&path, &local, expect, "test"), Err(StoreError::Invalid {path:p,..}) if p == path)
        );
    }
    assert_eq!(store.config().unwrap(), foreign);
    assert_eq!(fs::read(&marker).unwrap(), foreign.to_bytes());
    assert_eq!(store.head_seq(), head);
}

fn workflow(slug: &str) -> DocPath {
    DocPath::workflow(slug).unwrap()
}

fn copy_dir(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for entry in fs::read_dir(src).unwrap() {
        let entry = entry.unwrap();
        let child = dst.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &child);
        } else {
            fs::copy(entry.path(), child).unwrap();
        }
    }
}

fn fixture(name: &str) -> TempDir {
    let dir = tempdir().unwrap();
    copy_dir(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures")
            .join(name),
        dir.path(),
    );
    dir
}

#[test]
fn init_open_discover_schema_and_existing_files() {
    let dir = tempdir().unwrap();
    let root = dir.path().join("new");
    assert!(matches!(Store::open(&root), Err(StoreError::NotAStore(_))));
    let store = Store::init(&root, "example").unwrap();
    let config = store.config().unwrap();
    assert_eq!(config.name, "example");
    let mut other = config.clone();
    other.id = ItemId::generate();
    assert!(matches!(
        store.write(&DocPath::config(), &other.to_bytes(), Expect::Any, "test"),
        Err(StoreError::Invalid { .. })
    ));
    assert!(matches!(
        store.write(&DocPath::config(), b"schema = 17", Expect::Any, "test"),
        Err(StoreError::Invalid { .. })
    ));
    assert_eq!(
        Store::discover(&root.join("items")).as_deref(),
        Some(root.as_path())
    );
    assert_eq!(store.list().unwrap().len(), 2);
    assert_eq!(fs::read(root.join(".gitignore")).unwrap(), b".noted/\n");
    assert!(Store::init(&root, "replacement").is_err());
    assert_eq!(Store::open(&root).unwrap().config().unwrap().id, config.id);

    fs::write(root.join("noted.toml"), "schema = 17\n").unwrap();
    assert!(matches!(
        Store::open(&root),
        Err(StoreError::Schema { found: 17 })
    ));
    fs::write(dir.path().join(".gitignore"), "keep-me").unwrap();
    let another = Store::init(dir.path(), "another").unwrap();
    assert_ne!(another.config().unwrap().id, config.id);
    assert_eq!(
        fs::read(dir.path().join(".gitignore")).unwrap(),
        b"keep-me\n.noted/\n"
    );
}

#[test]
fn marker_is_required_and_keeps_its_id_through_disk_damage() {
    let (_dir, store) = fresh();
    let other = Store::open(store.dir()).unwrap();
    let path = DocPath::config();
    let marker = store.dir().join(path.as_str());
    let start = store.head_seq();
    let (original, hash) = store.read(&path).unwrap().unwrap();
    let mut config = store.config().unwrap();
    let id = config.id;
    config.id = ItemId::generate();
    let foreign = config.to_bytes();
    config.id = id;
    config.name = "renamed".into();
    let renamed = config.to_bytes();
    for expect in [Expect::Any, Expect::Hash(hash), Expect::Absent] {
        assert!(
            matches!(store.delete(&path, expect, "test"), Err(StoreError::Invalid {path: p,..}) if p == path)
        );
    }
    assert_eq!(fs::read(&marker).unwrap(), original);
    fs::remove_file(&marker).unwrap();
    assert!(
        matches!(other.write(&path, &foreign, Expect::Absent, "test"), Err(StoreError::Invalid {path:p,..}) if p == path)
    );
    assert!(Store::init(store.dir(), "different").is_err());
    assert_eq!(store.head_seq(), start);
    let restored = store
        .write(&path, &original, Expect::Absent, "repair")
        .unwrap();
    assert_eq!(restored.seq, start + 2); // fs deletion, then repair
    fs::write(&marker, b"broken").unwrap();
    let damaged = Expect::Hash(Hash::of(b"broken"));
    assert!(
        matches!(other.write(&path, &foreign, damaged, "test"), Err(StoreError::Invalid {path:p,..}) if p == path)
    );
    assert_eq!(fs::read(&marker).unwrap(), b"broken");
    assert_eq!(other.head_seq(), restored.seq);
    let edited = other.write(&path, &renamed, damaged, "repair").unwrap();
    assert_eq!(edited.seq, restored.seq + 2); // fs damage, then edit
    assert_eq!(Store::open(store.dir()).unwrap().config().unwrap(), config);
    assert!(store.reconcile().unwrap().is_empty());
}

#[test]
fn init_retries_after_invalid_cache_and_concurrent_callers_publish_once() {
    use std::sync::Barrier;
    let dir = tempdir().unwrap();
    let root = dir.path();
    let bad = root.join(".noted/index.json");
    fs::create_dir_all(&bad).unwrap();
    fs::write(bad.join("keep"), b"existing work").unwrap();
    fs::write(root.join(".gitignore"), b"old rule").unwrap();
    let failure = Store::init(root, "retry").unwrap_err();
    assert!(matches!(failure, StoreError::Io(e) if e.kind() == std::io::ErrorKind::InvalidData));
    assert!(!root.join("noted.toml").exists());
    assert_eq!(fs::read(root.join(".gitignore")).unwrap(), b"old rule");
    assert_eq!(fs::read(bad.join("keep")).unwrap(), b"existing work");
    fs::rename(&bad, root.join("saved-cache")).unwrap();
    // Interrupted before publishing the marker: a previous run already installed simple.
    write_atomic(
        &root.join("workflows/simple.toml"),
        &Workflow::simple().to_bytes(),
    )
    .unwrap();
    let barrier = Barrier::new(2);
    let (a, b) = std::thread::scope(|s| {
        let init = || {
            barrier.wait();
            Store::init(root, "retry")
        };
        let first = s.spawn(init);
        (init(), first.join().unwrap())
    });
    let (store, failure) = match (a, b) {
        (Ok(store), Err(e)) | (Err(e), Ok(store)) => (store, e),
        other => panic!("unexpected outcome: {other:?}"),
    };
    assert!(matches!(failure, StoreError::Io(e) if e.kind() == std::io::ErrorKind::AlreadyExists));
    assert_eq!(
        Store::open(root).unwrap().config().unwrap(),
        store.config().unwrap()
    );
    assert_eq!(store.head_seq(), 2);
    assert_eq!(
        fs::read(root.join(".gitignore")).unwrap(),
        b"old rule\n.noted/\n"
    );
}

#[test]
fn all_preconditions_noops_and_tombstones() {
    let (_dir, store) = fresh();
    let second = Store::open(store.dir()).unwrap();
    let path = workflow("x");
    let bytes = Workflow::simple().to_bytes();
    let hash = Hash::of(&bytes);
    let start = store.head_seq();
    assert!(matches!(
        second.write(&path, &bytes, Expect::Hash(hash), "b"),
        Err(StoreError::Stale { current: None, .. })
    ));
    assert_eq!(store.delete(&path, Expect::Absent, "a").unwrap().seq, 0);
    assert_eq!(second.head_seq(), start);
    let first = store.write(&path, &bytes, Expect::Absent, "a").unwrap();
    assert_eq!(first.seq, start + 1);
    assert_eq!(first.hash, Some(hash));
    assert_eq!(
        second
            .write(&path, &bytes, Expect::Hash(hash), "b")
            .unwrap(),
        first
    );
    assert_eq!(
        second.write(&path, &bytes, Expect::Any, "b").unwrap(),
        first
    );
    for expect in [Expect::Absent, Expect::Hash(Hash::of(b"wrong"))] {
        assert!(
            matches!(store.write(&path, &bytes, expect, "a"), Err(StoreError::Stale {current: Some(h),..}) if h == hash)
        );
        assert!(
            matches!(second.delete(&path, expect, "b"), Err(StoreError::Stale {current: Some(h),..}) if h == hash)
        );
    }
    let deleted = second.delete(&path, Expect::Hash(hash), "b").unwrap();
    assert_eq!(deleted.hash, None);
    assert_eq!(deleted.seq, first.seq + 1);
    assert_eq!(store.read(&path).unwrap(), None);
    for expect in [Expect::Absent, Expect::Any] {
        assert_eq!(store.delete(&path, expect, "a").unwrap(), deleted);
    }
    assert!(matches!(
        store.delete(&path, Expect::Hash(hash), "a"),
        Err(StoreError::Stale { current: None, .. })
    ));
    assert_eq!(second.head_seq(), deleted.seq);
    assert_eq!(
        store.write(&path, &bytes, Expect::Absent, "c").unwrap().seq,
        deleted.seq + 1
    );
}

#[test]
fn latest_per_path_pagination() {
    let (_dir, store) = fresh();
    let since = store.head_seq();
    let bytes = Workflow::simple().to_bytes();
    let a = workflow("a");
    let b = workflow("b");
    let c = workflow("c");
    store.write(&a, &bytes, Expect::Absent, "w").unwrap();
    let b1 = store.write(&b, &bytes, Expect::Absent, "w").unwrap();
    let c1 = store.write(&c, &bytes, Expect::Absent, "w").unwrap();
    let a2 = store.delete(&a, Expect::Any, "w").unwrap();
    let empty = store.changes_since(since, 0).unwrap();
    assert_eq!(
        (empty.seq, empty.more, empty.changes.len()),
        (since, true, 0)
    );
    let p = store.changes_since(since, 2).unwrap();
    assert_eq!((p.seq, p.more), (c1.seq, true));
    assert_eq!(p.changes, [b1.clone(), c1.clone()]);
    let q = store.changes_since(p.seq, 2).unwrap();
    assert_eq!((q.seq, q.more), (a2.seq, false));
    assert_eq!(&q.changes, std::slice::from_ref(&a2));
    assert_eq!(
        store.changes_since(since, usize::MAX).unwrap().changes,
        [b1, c1, a2]
    );
    let p = store.changes_since(q.seq, 1).unwrap();
    assert_eq!((p.seq, p.more, p.changes.len()), (q.seq, false, 0));
}

#[test]
fn preconditions_compare_with_disk_before_reconciliation() {
    let (_dir, store) = fresh();
    let doc = workflow("simple");
    let (original, before) = store.read(&doc).unwrap().unwrap();
    let start = store.head_seq();
    let mut edited = original.clone();
    edited.extend_from_slice(b"# from editor\n");
    fs::write(store.dir().join(doc.as_str()), &edited).unwrap();
    let hash = Hash::of(&edited);
    assert!(
        matches!(store.write(&doc, &original, Expect::Hash(before), "test"), Err(StoreError::Stale { current: Some(h), .. }) if h == hash)
    );
    let accepted = store
        .write(&doc, &edited, Expect::Hash(hash), "test")
        .unwrap();
    assert_eq!(accepted.actor, ACTOR_FS);
    assert_eq!(accepted.seq, start + 1);
    assert!(store.reconcile().unwrap().is_empty());
    let c = store
        .write(&doc, &original, Expect::Hash(hash), "test")
        .unwrap();
    assert_eq!(c.seq, start + 2);
    assert_eq!(c.hash, Some(before));
}

#[test]
fn rename_before_append_and_torn_journal_tail_recover_once() {
    let (_dir, store) = fresh();
    let path = workflow("simple");
    let target = store.dir().join(path.as_str());
    let journal = store.state_dir().join("changes.jsonl");
    let start = store.head_seq();
    // Leave exactly the state a dead writer leaves before / during the journal append.
    write_atomic(&target, b"damaged by editor").unwrap();
    File::options()
        .append(true)
        .open(&journal)
        .unwrap()
        .write_all(b"{\"seq\":")
        .unwrap();
    let reopened = Store::open(store.dir()).unwrap();
    let recovered = reopened.changes_since(start, 1).unwrap().changes;
    assert_eq!(recovered.len(), 1);
    assert_eq!(recovered[0].seq, start + 1);
    assert_eq!(recovered[0].path, path);
    assert_eq!(recovered[0].actor, ACTOR_FS);
    assert_eq!(recovered[0].hash, Some(Hash::of(b"damaged by editor")));
    assert!(store.reconcile().unwrap().is_empty());
    fs::remove_file(target).unwrap();
    let removed = store.reconcile().unwrap();
    assert_eq!(removed.len(), 1);
    assert_eq!(removed[0].hash, None);
    assert_eq!(removed[0].actor, ACTOR_FS);
    assert!(reopened.reconcile().unwrap().is_empty());
    for (n, line) in fs::read_to_string(journal).unwrap().lines().enumerate() {
        assert_eq!(
            serde_json::from_str::<Change>(line).unwrap().seq,
            n as u64 + 1
        );
    }
}

#[test]
fn basic_fixture_docs_pass_strict_writes_without_churning_the_feed() {
    let dir = fixture("store-basic");
    let store = Store::open(dir.path()).unwrap();
    let docs = store.list().unwrap();
    assert_eq!(docs.len(), 23);
    let mut metas = Vec::new();
    for (path, hash) in docs {
        let (bytes, read_hash) = store.read(&path).unwrap().unwrap();
        assert_eq!(read_hash, hash);
        let change = store
            .write(&path, &bytes, Expect::Hash(hash), "test")
            .unwrap();
        assert_eq!(change.actor, ACTOR_FS);
        if let Some(blob) = path.blob_hash() {
            metas.push(store.blob_meta(&blob).unwrap().unwrap());
            assert!(store.has_blob(&blob));
        }
    }
    assert_eq!(metas.len(), 1);
    assert_eq!(metas[0].size, 424);
    assert_eq!(store.head_seq(), 23);
}

#[test]
fn reconciliation_tracks_human_edits_without_rewriting_damaged_docs() {
    let dir = fixture("store-damaged");
    let store = Store::open(dir.path()).unwrap();
    let docs = store.list().unwrap();
    assert_eq!(docs.len(), 16);
    assert_eq!(store.head_seq(), 16);
    assert!(docs.windows(2).all(|w| w[0].0 < w[1].0));
    for (path, hash) in docs {
        let original = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/store-damaged")
            .join(path.as_str());
        let bytes = fs::read(original).unwrap();
        assert_eq!(
            store.read(&path).unwrap(),
            Some((bytes.clone(), Hash::of(&bytes)))
        );
        assert_eq!(hash, Hash::of(&bytes));
    }
    let path = workflow("simple");
    let dest = dir.path().join(path.as_str());
    fs::write(&dest, b"first").unwrap();
    let first = store.reconcile().unwrap();
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].actor, ACTOR_FS);
    let time = fs::metadata(&dest).unwrap().modified().unwrap();
    write_atomic(&dest, b"other").unwrap();
    File::open(&dest).unwrap().set_modified(time).unwrap();
    let next = store.reconcile().unwrap();
    assert_eq!(next.len(), 1);
    assert_eq!(next[0].hash, Some(Hash::of(b"other")));
    fs::write(store.state_dir().join("index.json"), b"broken cache").unwrap();
    assert!(store.reconcile().unwrap().is_empty());
    assert!(store.reconcile().unwrap().is_empty());
}

#[test]
fn strict_writes_validate_kind_id_state_and_size_but_keep_bytes() {
    let dir = fixture("store-damaged");
    let store = Store::open(dir.path()).unwrap();
    let since = store.head_seq();
    let entries = store.list().unwrap();
    let find = |prefix: &str| {
        entries
            .iter()
            .find(|(p, _)| p.as_str().starts_with(prefix))
            .unwrap()
            .0
            .clone()
    };
    let stale = find("items/01M88YXV21");
    let bytes = store.read(&stale).unwrap().unwrap().0;
    assert!(
        Item::parse(&bytes)
            .unwrap()
            .validate()
            .iter()
            .any(|p| p.key == "todo.state")
    );
    assert!(matches!(
        store.write(&stale, &bytes, Expect::Any, "test"),
        Err(StoreError::Invalid { .. })
    ));
    let good = find("items/01M7W37D0Y");
    let bytes = store.read(&good).unwrap().unwrap().0;
    let wrong = DocPath::item(&ItemId::generate());
    assert!(matches!(
        store.write(&wrong, &bytes, Expect::Any, "test"),
        Err(StoreError::Invalid { .. })
    ));
    for path in [
        &good,
        &DocPath::config(),
        &workflow("x"),
        &DocPath::blob_meta(&Hash::of(b"x")),
    ] {
        assert!(matches!(
            store.write(path, b"broken", Expect::Any, "test"),
            Err(StoreError::Invalid { .. })
        ));
        assert!(matches!(
            store.write(
                path,
                &vec![0xff; MAX_DOC_BYTES as usize + 1],
                Expect::Any,
                "test"
            ),
            Err(StoreError::TooLarge {
                limit: MAX_DOC_BYTES
            })
        ));
    }
    assert_eq!(store.head_seq(), since);
    let mut bytes = String::from_utf8(bytes)
        .unwrap()
        .replace('\n', "\r\n")
        .into_bytes();
    bytes.extend_from_slice(b"preserved\0body without LF");
    let c = store.write(&good, &bytes, Expect::Any, "test").unwrap();
    assert_eq!(c.hash, Some(Hash::of(&bytes)));
    assert_eq!(fs::read(dir.path().join(good.as_str())).unwrap(), bytes);
}

#[test]
fn opaque_event_log_copy_and_append_are_lossless() {
    use noted_core::events::{self, Event, EventKind};
    let (_src, source) = fresh();
    let (_dst, destination) = fresh();
    let path = DocPath::events(&ItemId::generate());
    let first = Event::new(EventKind::Created, "a");
    let mut raw = first.to_line().replace('}', ",\"extra\":3}").into_bytes();
    raw.extend_from_slice(first.to_line().replace("created", "future_type").as_bytes());
    raw.extend_from_slice(b"invalid UTF-8: \xff");
    fs::write(source.dir().join(path.as_str()), &raw).unwrap();
    let change = source.reconcile().unwrap().pop().unwrap();
    let (bytes, hash) = source.read(&change.path).unwrap().unwrap();
    assert_eq!(change.hash, Some(hash));
    destination
        .write(&path, &bytes, Expect::Absent, "copy")
        .unwrap();
    let (copied, current) = destination.read(&path).unwrap().unwrap();
    assert_eq!((copied.as_slice(), current), (raw.as_slice(), hash));
    let last = Event::new(
        EventKind::Comment {
            text: "next".into(),
        },
        "b",
    );
    let appended = events::append(&copied, &last);
    destination
        .write(&path, &appended, Expect::Hash(current), "b")
        .unwrap();
    assert!(matches!(
        destination.write(
            &path,
            &vec![0xff; MAX_DOC_BYTES as usize + 1],
            Expect::Any,
            "copy"
        ),
        Err(StoreError::TooLarge {
            limit: MAX_DOC_BYTES
        })
    ));
    let saved = destination.read(&path).unwrap().unwrap().0;
    assert_eq!(
        saved,
        [raw.as_slice(), b"\n", last.to_line().as_bytes()].concat()
    );
    assert_eq!(events::parse(&saved), [first, last]);
}

#[test]
fn oversized_external_file_can_be_listed_and_repaired() {
    let (_dir, store) = fresh();
    let path = workflow("outside");
    let bytes = vec![0xff; MAX_DOC_BYTES as usize + 1];
    let hash = Hash::of(&bytes);
    fs::write(store.dir().join(path.as_str()), bytes).unwrap();
    assert!(store.list().unwrap().contains(&(path.clone(), hash)));
    assert!(matches!(
        store.read(&path),
        Err(StoreError::TooLarge {
            limit: MAX_DOC_BYTES
        })
    ));
    let changes = store.reconcile().unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].hash, Some(hash));
    let mut bytes = Workflow::simple().to_bytes();
    bytes.push(b'#');
    bytes.resize(MAX_DOC_BYTES as usize, b'x');
    store
        .write(&path, &bytes, Expect::Hash(hash), "repair")
        .unwrap();
    assert_eq!(store.read(&path).unwrap().unwrap().0, bytes);
}

#[test]
fn only_explicit_null_is_a_journal_tombstone() {
    let (_dir, store) = fresh();
    let start = store.head_seq();
    let journal = store.state_dir().join("changes.jsonl");
    let original = fs::read(&journal).unwrap();
    let mut line = serde_json::json!({"seq":start+1,"path":"workflows/x.toml","actor":"test","at":"2026-01-01T00:00:00Z"});
    let append = |line: &serde_json::Value| {
        writeln!(
            File::options().append(true).open(&journal).unwrap(),
            "{line}"
        )
        .unwrap()
    };
    append(&line);
    let broken = fs::read(&journal).unwrap();
    assert!(store.changes_since(start, 1).is_err());
    assert_eq!(fs::read(&journal).unwrap(), broken);
    fs::write(&journal, original).unwrap();
    line["hash"] = serde_json::Value::Null;
    append(&line);
    let page = store.changes_since(start, 1).unwrap();
    assert_eq!(page.changes.len(), 1);
    assert_eq!(page.changes[0].hash, None);
}

#[test]
fn concurrent_blob_finish_reports_one_publisher_for_install_and_repair() {
    use std::{sync::Barrier, thread};

    let (dir, store) = fresh();
    let peer = Store::open(dir.path()).unwrap();
    let bytes = b"correct";
    let hash = Hash::of(bytes);
    let path = dir
        .path()
        .join(DocPath::blob_meta(&hash).as_str())
        .with_extension("");
    let race = || {
        let writers = [&store, &peer].map(|handle| {
            let mut writer = handle.blob_writer().unwrap();
            writer.write_all(bytes).unwrap();
            writer
        });
        let gate = Barrier::new(writers.len());
        let mut published = thread::scope(|s| {
            let workers = writers.map(|writer| {
                s.spawn(|| {
                    gate.wait();
                    let (found, published) = writer.finish_with_status(Some(&hash)).unwrap();
                    assert_eq!(found, hash);
                    published
                })
            });
            workers.map(|w| w.join().unwrap())
        });
        published.sort_unstable();
        assert_eq!(fs::read(&path).unwrap(), bytes);
        published
    };
    assert_eq!(race(), [false, true]);
    assert_eq!(race(), [false, false]);
    fs::write(&path, b"damaged").unwrap();
    let mut before_repair = File::open(&path).unwrap();
    assert_eq!(race(), [false, true]);
    let mut old_bytes = Vec::new();
    before_repair.read_to_end(&mut old_bytes).unwrap();
    assert_eq!(old_bytes, b"damaged");
}

#[test]
fn same_length_blob_corruption_is_detected_and_repaired() {
    use std::io::{Seek, SeekFrom};
    let (_dir, store) = fresh();
    let hash = store.put_blob(b"correct").unwrap();
    let path = store
        .dir()
        .join(DocPath::blob_meta(&hash).as_str())
        .with_extension("");
    fs::write(path, b"damaged").unwrap();
    assert!(!store.has_blob(&hash));
    assert!(
        matches!(store.open_blob(&hash), Err(StoreError::BlobMismatch {expected, found}) if expected == hash && found == Hash::of(b"damaged"))
    );
    assert_eq!(store.put_blob(b"correct").unwrap(), hash);
    assert!(store.has_blob(&hash));
    let mut file = store.open_blob(&hash).unwrap().unwrap();
    assert_eq!(file.stream_position().unwrap(), 0);
    file.seek(SeekFrom::Start(3)).unwrap();
    let mut range = Vec::new();
    file.read_to_end(&mut range).unwrap();
    assert_eq!(range, b"rect");
}

#[test]
fn stream_finish_and_discard_blobs_and_metadata() {
    let (_dir, store) = fresh();
    let start = store.head_seq();
    let blobdir = store.dir().join("blobs");
    let count = || fs::read_dir(&blobdir).unwrap().count();
    let hash = Hash::of(b"hello world");
    let mut w = store.blob_writer().unwrap();
    w.write_all(b"incomplete").unwrap();
    drop(w);
    assert_eq!(count(), 0);
    let mut w = store.blob_writer().unwrap();
    w.write_all(b"mistake").unwrap();
    assert!(
        matches!(w.finish(Some(&hash)), Err(StoreError::BlobMismatch {expected,found}) if expected == hash && found == Hash::of(b"mistake"))
    );
    assert_eq!(count(), 0);
    let over = vec![0; MAX_BLOB_BYTES as usize + 1];
    let mut w = store.blob_writer().unwrap();
    assert!(w.write_all(&over).is_err());
    assert!(matches!(
        w.finish(None),
        Err(StoreError::TooLarge {
            limit: MAX_BLOB_BYTES
        })
    ));
    assert!(matches!(
        store.put_blob(&over),
        Err(StoreError::TooLarge {
            limit: MAX_BLOB_BYTES
        })
    ));
    assert_eq!(count(), 0);
    assert!(!store.has_blob(&hash));
    let mut w = store.blob_writer().unwrap();
    w.write_all(b"hello").unwrap();
    w.write_all(b" world").unwrap();
    w.flush().unwrap();
    assert_eq!(w.size(), 11);
    assert_eq!(w.finish(Some(&hash)).unwrap(), hash);
    assert_eq!(store.put_blob(b"hello world").unwrap(), hash);
    assert!(store.has_blob(&hash));
    let mut buf = Vec::new();
    store
        .open_blob(&hash)
        .unwrap()
        .unwrap()
        .read_to_end(&mut buf)
        .unwrap();
    assert_eq!(buf, b"hello world");
    assert_eq!(store.blob_meta(&hash).unwrap(), None);
    assert!(store.reconcile().unwrap().is_empty());
    assert_eq!(store.head_seq(), start);
    let meta = BlobMeta {
        schema: 1,
        sha256: hash,
        size: 11,
        media_type: "text/plain".into(),
        file_name: None,
    };
    let bytes = meta.to_bytes();
    assert_eq!(
        String::from_utf8(bytes.clone()).unwrap(),
        format!(
            "{{\"schema\":1,\"sha256\":\"{hash}\",\"size\":11,\"media_type\":\"text/plain\"}}\n"
        )
    );
    assert!(matches!(
        store.write(
            &DocPath::blob_meta(&Hash::of(b"wrong")),
            &bytes,
            Expect::Any,
            "test"
        ),
        Err(StoreError::Invalid { .. })
    ));
    store
        .write(&DocPath::blob_meta(&hash), &bytes, Expect::Absent, "test")
        .unwrap();
    assert_eq!(store.blob_meta(&hash).unwrap(), Some(meta));
}

#[cfg(unix)]
#[test]
fn unexpected_entries_are_not_followed() {
    use std::os::unix::fs::symlink;
    let (_dir, store) = fresh();
    let outside = tempdir().unwrap();
    let foreign = outside.path().join("x.toml");
    let bytes = Workflow::simple().to_bytes();
    fs::write(&foreign, &bytes).unwrap();
    let path = workflow("foreign");
    symlink(&foreign, store.dir().join(path.as_str())).unwrap();
    assert!(store.read(&path).is_err());
    assert!(store.delete(&path, Expect::Any, "test").is_err());
    assert!(store.write(&path, &bytes, Expect::Any, "test").is_err());
    assert!(store.reconcile().unwrap().is_empty());
    fs::rename(store.dir().join("workflows"), store.dir().join("saved")).unwrap();
    symlink(outside.path(), store.dir().join("workflows")).unwrap();
    assert!(store.read(&workflow("x")).is_err());
    assert!(
        store
            .write(&workflow("new"), &bytes, Expect::Any, "test")
            .is_err()
    );
    assert!(!outside.path().join("new.toml").exists());
    assert_eq!(fs::read(foreign).unwrap(), bytes);
    let hash = Hash::of(b"abc");
    symlink(
        outside.path(),
        store.dir().join("blobs").join(&hash.to_string()[..2]),
    )
    .unwrap();
    assert!(store.put_blob(b"abc").is_err());
    assert!(!store.has_blob(&hash));
    assert!(!outside.path().join(hash.to_string()).exists());
    fs::rename(store.state_dir(), store.dir().join("saved-state")).unwrap();
    symlink(outside.path(), store.state_dir()).unwrap();
    assert!(store.reconcile().is_err());
    assert!(!outside.path().join("lock").exists());
}

#[test]
fn exact_spelling_of_leaf_and_ancestors_controls_doc_access() {
    let (_dir, store) = fresh();
    let lower = workflow("x");
    let bytes = Workflow::simple().to_bytes();
    let hash = Hash::of(&bytes);
    store.write(&lower, &bytes, Expect::Absent, "test").unwrap();
    store.read(&lower).unwrap().unwrap();
    let dir = store.dir();
    fs::rename(dir.join(lower.as_str()), dir.join("moving")).unwrap();
    let upper = dir.join("workflows/X.toml");
    fs::rename(dir.join("moving"), &upper).unwrap();
    let aliases = dir.join(lower.as_str()).exists();
    for (doc, foreign) in [
        (lower, upper),
        (workflow("simple"), dir.join("WORKFLOWS/simple.toml")),
    ] {
        if doc == workflow("simple") {
            fs::rename(dir.join("workflows"), dir.join("moving")).unwrap();
            fs::rename(dir.join("moving"), dir.join("WORKFLOWS")).unwrap();
        }
        assert_eq!(store.read(&doc).unwrap(), None);
        assert!(!store.list().unwrap().iter().any(|(p, _)| p == &doc));
        assert!(
            store
                .reconcile()
                .unwrap()
                .iter()
                .any(|c| c.path == doc && c.hash.is_none())
        );
        assert!(matches!(
            store.delete(&doc, Expect::Hash(hash), "test"),
            Err(StoreError::Stale { current: None, .. })
        ));
        assert!(matches!(
            store.write(&doc, &bytes, Expect::Hash(hash), "test"),
            Err(StoreError::Stale { current: None, .. })
        ));
        assert!(
            store
                .delete(&doc, Expect::Any, "test")
                .unwrap()
                .hash
                .is_none()
        );
        let new_bytes = [bytes.as_slice(), b"# new\n"].concat();
        let write = store.write(&doc, &new_bytes, Expect::Absent, "test");
        if aliases {
            assert!(matches!(write, Err(StoreError::Invalid {path,..}) if path == doc));
        } else {
            write.unwrap();
            assert_eq!(store.read(&doc).unwrap().unwrap().0, new_bytes);
            store.delete(&doc, Expect::Any, "test").unwrap();
        }
        assert_eq!(fs::read(foreign).unwrap(), bytes);
    }
}
