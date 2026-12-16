//! Schema admission, preview and repair through the public store and operation APIs.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use noted_core::config::StoreConfig;
use noted_core::ops::{self, ItemPatch, NewItem};
use noted_core::store::{BatchAction, BatchDoc, required_schema};
use noted_core::{
    BlobMeta, DocPath, Expect, Hash, Index, Item, ItemId, Kind, Store, StoreError, Workflow,
};
use tempfile::TempDir;

const ACTOR: &str = "test";
const SIMPLE: &str = "name = 'Simple'\n[[stages]]\nname = 'Done'\n";

// Includes empty directories, receipts, lock files, journal and intent files.
fn files(root: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    fn walk(root: &Path, sub: &Path, out: &mut BTreeMap<PathBuf, Option<Vec<u8>>>) {
        for entry in fs::read_dir(root.join(sub)).unwrap() {
            let entry = entry.unwrap();
            let rel = sub.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                out.insert(rel.clone(), None);
                walk(root, &rel, out);
            } else {
                out.insert(rel, Some(fs::read(entry.path()).unwrap()));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, Path::new(""), &mut out);
    out
}

fn copy_fixture(name: &str) -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name);
    for (rel, bytes) in files(&root) {
        let path = dir.path().join(rel);
        if let Some(bytes) = bytes {
            fs::write(path, bytes).unwrap();
        } else {
            fs::create_dir(path).unwrap();
        }
    }
    dir
}

fn basic() -> (TempDir, Store) {
    let dir = copy_fixture("store-basic");
    let store = Store::open(dir.path()).unwrap();
    (dir, store)
}

fn item_path() -> DocPath {
    DocPath::item(&"01M9FFQXW3BXVFA0N05TY65W3N".parse().unwrap())
}
fn text(s: &Store, p: &DocPath) -> String {
    String::from_utf8(s.read(p).unwrap().unwrap().0).unwrap()
}
fn hand(s: &Store, p: &DocPath, bytes: impl AsRef<[u8]>) {
    fs::write(s.dir().join(p.as_str()), bytes).unwrap();
}
fn add_field(item: &str, field: &str) -> String {
    item.replace(
        "status = \"not_started\"",
        &format!("status = \"not_started\"\n{field}"),
    )
}
fn write(s: &Store, p: &DocPath, b: &[u8]) -> BatchDoc {
    BatchDoc {
        path: p.clone(),
        expected: s.read(p).unwrap().map(|d| d.1),
        action: BatchAction::Write(b.into()),
    }
}

#[test]
fn open_read_index_and_schema_one_operations_keep_legacy_documents() {
    for (fixture, schema) in [("store-basic", 1), ("store-v12", 2)] {
        let dir = copy_fixture(fixture);
        let before = files(dir.path());
        let store = Store::open(dir.path()).unwrap();
        assert_eq!(store.config().unwrap().schema, schema);
        assert!(store.inconsistent_docs().unwrap().is_empty());
        Index::build(&store).unwrap();
        let mut after = files(dir.path());
        after.retain(|path, _| !path.starts_with(".noted"));
        assert_eq!(after, before);
        if schema == 1 {
            let blob = store
                .list()
                .unwrap()
                .into_iter()
                .find_map(|(p, _)| p.blob_hash())
                .unwrap();
            let raw = store.read(&DocPath::blob_meta(&blob)).unwrap().unwrap().0;
            assert_eq!(BlobMeta::parse(&raw).unwrap().schema, 1);
            assert_eq!(required_schema(&DocPath::blob_meta(&blob), &raw), 1);
        }
        hand(&store, &DocPath::config(), "schema = 3\n");
        assert_eq!(
            Store::open(dir.path()).unwrap_err().to_string(),
            "the store has schema 3; this version of noted supports schemas 1 and 2"
        );
    }
    let dir = tempfile::tempdir().unwrap();
    let s = Store::init(dir.path(), "new").unwrap();
    let config = StoreConfig::new(s.config().unwrap().id, "new").to_bytes();
    let (id, _) = ops::create_item(
        &s,
        &Index::build(&s).unwrap(),
        NewItem {
            title: "new".into(),
            tags: vec!["x".into()],
            ..Default::default()
        },
        ACTOR,
    )
    .unwrap();
    assert_eq!(s.config().unwrap().schema, 1);
    assert_eq!(s.read(&DocPath::config()).unwrap().unwrap().0, config);
    let log = noted_core::events::parse(&s.read(&DocPath::events(&id)).unwrap().unwrap().0);
    assert_eq!(log.len(), 1);
    assert_eq!(log[0].kind, noted_core::events::EventKind::Created);
}

#[test]
fn preview_classifies_raw_keys_and_unjournaled_documents_in_path_order() {
    let dir = copy_fixture("store-basic");
    let s = Store::open_for_preview(dir.path()).unwrap();
    let marker = DocPath::config();
    let workflow = DocPath::workflow("unjournaled").unwrap();
    let item = item_path();
    let original = text(&s, &marker);
    let todo = text(&s, &item);
    for (path, cases) in [
        (
            &marker,
            vec![
                (original.clone(), 1),
                (format!("{original}\n[labels.x]\n"), 2),
                (format!("{original}\n[board]\n"), 2),
                (format!("{original}\n[labels]\n"), 2),
                (format!("{original}\n[labels]\nwrong=2\n"), 1),
            ],
        ),
        (
            &workflow,
            vec![
                (SIMPLE.into(), 1),
                (format!("{SIMPLE}needs=[]\n"), 2),
                (format!("{SIMPLE}id='s'\n"), 2),
                (format!("{SIMPLE}needs=false\n"), 1),
            ],
        ),
        (
            &item,
            vec![
                (add_field(&todo, "needs=[]"), 1),
                (add_field(&todo, "needs=['missing']"), 2),
                (add_field(&todo, "note='''a\nb'''"), 2),
                (add_field(&todo, "note=\"a\\nb\""), 2),
                (
                    todo.replace("[[todo.stages]]", "rank='A'\n[[todo.stages]]"),
                    1,
                ),
                (add_field(&todo, "extra={needs=['x']}"), 1),
                (format!("{todo} needs \\\n'''"), 1),
            ],
        ),
    ] {
        let before = s.read(path).unwrap();
        for (bytes, schema) in cases {
            assert_eq!(required_schema(path, bytes.as_bytes()), schema, "{bytes}");
            // An invalid marker cannot open a store and is not a consistency scan.
            if path == &marker && StoreConfig::parse(bytes.as_bytes()).is_err() {
                continue;
            }
            hand(&s, path, &bytes);
            let snapshot = files(dir.path());
            let expected = if schema == 2 {
                vec![(path.clone(), Hash::of(bytes.as_bytes()))]
            } else {
                vec![]
            };
            assert_eq!(s.inconsistent_docs().unwrap(), expected);
            assert_eq!(files(dir.path()), snapshot);
        }
        if let Some((b, _)) = before {
            hand(&s, path, b);
        } else {
            fs::remove_file(dir.path().join(path.as_str())).unwrap();
        }
    }
    let mut expected = Vec::new();
    for (p, b) in [
        (item, add_field(&todo, "needs=['x']")),
        (marker.clone(), format!("{original}\n[board]\n")),
        (workflow, format!("{SIMPLE}needs=[]\n")),
    ] {
        hand(&s, &p, &b);
        expected.push((p, Hash::of(b.as_bytes())));
    }
    assert_eq!(s.inconsistent_docs().unwrap(), expected);
    assert!(!dir.path().join(".noted").exists());
    hand(&s, &marker, original.replace("schema = 1", "schema = 2"));
    assert!(s.inconsistent_docs().unwrap().is_empty());
}

#[test]
fn every_install_refuses_before_any_doc_journal_intent_or_pull_slot_changes() {
    for api in ["write", "batch", "pull"] {
        let (_dir, s) = basic();
        let marker = DocPath::config();
        let original = text(&s, &marker);
        let flow = DocPath::workflow("new").unwrap();
        let item = item_path();
        let raw = add_field(&text(&s, &item), "needs=['missing', 'missing'] # raw");
        let refuse = |p: &DocPath, bytes: &[u8]| {
            if api == "pull" {
                fs::create_dir_all(s.pull_stage().parent().unwrap()).unwrap();
                fs::write(s.pull_stage(), bytes).unwrap();
                fs::write(s.pull_receipt(), b"prior").unwrap();
            }
            let snapshot = files(s.dir());
            let error = match api {
                "write" => s.write(p, bytes, Expect::Any, ACTOR).unwrap_err(),
                "batch" => s
                    .apply_batch(
                        None,
                        &[
                            write(&s, &DocPath::events(&ItemId::generate()), b"pending"),
                            write(&s, p, bytes),
                        ],
                        ACTOR,
                    )
                    .unwrap_err(),
                _ => s
                    .install_pull(p, Some(Hash::of(bytes)), Expect::Any, ACTOR)
                    .unwrap_err(),
            };
            assert_eq!(files(s.dir()), snapshot);
            error
        };
        for (p, b) in [
            (&flow, format!("{SIMPLE}needs=[]")),
            (&item, raw.clone()),
            (&marker, format!("{original}\n[labels]\n")),
        ] {
            assert!(matches!(refuse(p,b.as_bytes()),StoreError::NeedsSchema{path} if path == *p));
        }
        assert!(matches!(
            refuse(&item, b"invalid"),
            StoreError::Invalid { .. }
        ));
        s.write(
            &marker,
            original.replace("schema = 1", "schema = 2").as_bytes(),
            Expect::Any,
            ACTOR,
        )
        .unwrap();
        assert!(matches!(
            refuse(&marker, original.as_bytes()),
            StoreError::SchemaDown { from: 2, to: 1 }
        ));
        match api {
            "write" => {
                s.write(&item, raw.as_bytes(), Expect::Any, ACTOR).unwrap();
            }
            "batch" => {
                s.apply_batch(None, &[write(&s, &item, raw.as_bytes())], ACTOR)
                    .unwrap();
            }
            _ => {
                fs::write(s.pull_stage(), &raw).unwrap();
                s.install_pull(&item, Some(Hash::of(raw.as_bytes())), Expect::Any, ACTOR)
                    .unwrap();
            }
        }
        assert_eq!(text(&s, &item), raw);
        hand(&s, &marker, &original);
        assert_eq!(
            s.inconsistent_docs().unwrap(),
            [(item, Hash::of(raw.as_bytes()))]
        );
    }
}

#[test]
fn batch_uses_its_proposed_marker_in_either_order() {
    for reverse in [false, true] {
        let (_dir, s) = basic();
        let marker = DocPath::config();
        let updated = text(&s, &marker).replace("schema = 1", "schema = 2");
        let flow = DocPath::workflow("new").unwrap();
        let raw = format!("{SIMPLE}needs=[] # preserved\n");
        let mut docs = [
            write(&s, &flow, raw.as_bytes()),
            write(&s, &marker, updated.as_bytes()),
        ];
        if reverse {
            docs.reverse();
        }
        let changes = s.apply_batch(None, &docs, ACTOR).unwrap().unwrap();
        assert_eq!(
            changes.iter().map(|c| &c.path).collect::<Vec<_>>(),
            docs.each_ref().map(|d| &d.path)
        );
        assert_eq!(text(&s, &flow), raw);
        assert_eq!(text(&s, &marker), updated);
    }
}

fn assert_paths(s: &Store, before: &mut BTreeMap<DocPath, Hash>, paths: &[DocPath]) {
    let after = s.preview_snapshot().unwrap().docs;
    for path in paths {
        assert_ne!(
            before.insert(path.clone(), after[path]),
            Some(after[path]),
            "{path} should have changed"
        );
    }
    assert_eq!(*before, after);
}

#[test]
fn doctor_repairs_only_marker_and_preserves_raw_hand_edits() {
    for marker_only in [false, true] {
        let (_dir, s) = basic();
        let marker = DocPath::config();
        let item = item_path();
        if marker_only {
            hand(
                &s,
                &marker,
                format!("\u{feff}{}\n# kept\n[labels.x]\n", text(&s, &marker))
                    .replace("schema = 1", "'schema' = 0x1 # old"),
            );
        } else {
            hand(&s, &item, add_field(&text(&s, &item), "needs=['x','x']"));
        }
        let original = text(&s, &marker);
        let mut before = s.preview_snapshot().unwrap().docs;
        let change = ops::raise_schema(&s, ACTOR).unwrap().unwrap();
        assert_eq!(change.path, marker);
        assert_paths(&s, &mut before, std::slice::from_ref(&marker));
        assert_eq!(
            text(&s, &marker),
            original
                .replace("0x1 # old", "2 # old")
                .replace("schema = 1", "schema = 2")
        );
        let snapshot = files(s.dir());
        assert_eq!(ops::raise_schema(&s, ACTOR).unwrap(), None);
        assert_eq!(files(s.dir()), snapshot);
    }
}

#[test]
fn existing_ops_first_raise_with_requested_change_and_exact_documents() {
    for op in ["update", "editor", "create", "workflow"] {
        let (_dir, s) = basic();
        let path = item_path();
        let id = path.item_id().unwrap();
        let flow = DocPath::workflow("simple").unwrap();
        let marker = DocPath::config();
        let original = text(&s, &marker);
        let template =
            Workflow::parse(format!("{SIMPLE}id='done'\ndescription=\"line\\nnext\"\n").as_bytes())
                .unwrap();
        if op == "update" {
            hand(
                &s,
                &path,
                add_field(&text(&s, &path), "note=\"line\\nnext\""),
            );
        }
        if op == "create" {
            hand(&s, &flow, template.to_bytes());
        }
        let mut before = s.preview_snapshot().unwrap().docs;
        let (mut expected, hash) = ops::load_item(&s, &id).unwrap();
        let mut paths = vec![marker.clone()];
        let change = match op {
            "update" => {
                expected.title = "updated".into();
                ops::update_item(
                    &s,
                    &id,
                    ItemPatch {
                        title: Some(expected.title.clone()),
                        ..Default::default()
                    },
                    Expect::Hash(hash),
                    ACTOR,
                )
                .unwrap()
            }
            "editor" => {
                expected.resources[0].note = Some("line\nnext".into());
                ops::save_edited_item(&s, &id, &expected.to_bytes(), hash, ACTOR)
                    .unwrap()
                    .unwrap()
            }
            "create" => {
                let (created, c) = ops::create_item(
                    &s,
                    &Index::build(&s).unwrap(),
                    NewItem {
                        kind: Kind::Todo,
                        title: "created".into(),
                        ..Default::default()
                    },
                    ACTOR,
                )
                .unwrap();
                assert_eq!(c.path, DocPath::item(&created));
                let log = DocPath::events(&created);
                paths.push(log.clone());
                let events = noted_core::events::parse(&s.read(&log).unwrap().unwrap().0);
                assert_eq!(events.len(), 1);
                assert_eq!(events[0].kind, noted_core::events::EventKind::Created);
                let item = ops::load_item(&s, &created).unwrap().0;
                assert_eq!(
                    item.todo.as_ref().unwrap().stages[0].note.as_deref(),
                    Some("line\nnext")
                );
                assert_eq!(item.to_bytes(), s.read(&c.path).unwrap().unwrap().0);
                c
            }
            _ => ops::save_workflow(&s, "simple", &template, Expect::Hash(before[&flow]), ACTOR)
                .unwrap(),
        };
        paths.push(change.path.clone());
        assert_paths(&s, &mut before, &paths);
        let (bytes, now) = s.read(&change.path).unwrap().unwrap();
        assert_eq!(Some(now), change.hash);
        if op == "update" || op == "editor" {
            assert_eq!(change.path, path);
            expected.updated = Item::parse(&bytes).unwrap().updated;
            assert_eq!(bytes, expected.to_bytes());
        } else if op == "workflow" {
            assert_eq!(change.path, flow);
            assert_eq!(bytes, template.to_bytes());
        }
        assert_eq!(
            text(&s, &marker),
            original.replace("schema = 1", "schema = 2")
        );
    }
}
