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
        hand(&store, &DocPath::config(), "schema = 4\n");
        assert_eq!(
            Store::open(dir.path()).unwrap_err().to_string(),
            "the store has schema 4; this version of noted supports schemas 1 to 3"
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
            assert!(
                matches!(refuse(p,b.as_bytes()),StoreError::NeedsSchema{path, needs: 2, states: 1} if path == *p)
            );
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

// --- file resources (v1.3, D44; §4.2 "File resources", §4.7 "File resources") ---

fn file_resource(blob: Hash) -> noted_core::Resource {
    noted_core::Resource {
        id: "f1le00".into(),
        url: String::new(),
        file: Some(blob),
        git: None,
        git_ref: None,
        git_pin: None,
        title: Some("a file".into()),
        note: None,
        archive: None,
        archived_at: None,
        extra: Default::default(),
    }
}

fn stored_file(s: &Store, name: &str, bytes: &[u8]) -> (TempDir, ops::StoredFile) {
    let outside = tempfile::tempdir().unwrap();
    let path = outside.path().join(name);
    fs::write(&path, bytes).unwrap();
    let file = ops::import_file(s, &path).unwrap();
    (outside, file)
}

fn front_matter(bytes: &[u8]) -> String {
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    let rest = text.strip_prefix("+++\n").unwrap();
    rest.split_once("\n+++\n").unwrap().0.to_owned()
}

#[test]
fn the_byte_classifier_finds_an_item_whose_only_schema_two_content_is_file() {
    let (_dir, s) = basic();
    let path = item_path();
    let (mut item, _) = ops::load_item(&s, &path.item_id().unwrap()).unwrap();
    assert!(!item.needs_schema_2());
    assert_eq!(required_schema(&path, &item.to_bytes()), 1);

    item.resources.push(file_resource(Hash::of(b"bytes")));
    assert!(item.needs_schema_2());
    let bytes = item.to_bytes();
    let front = front_matter(&bytes);
    for text in ["needs", "\"\"\"", "'''", "\\"] {
        assert!(!front.contains(text), "{text} is in the front matter");
    }
    assert_eq!(required_schema(&path, &bytes), 2);

    // The same item with a link in its place needs nothing.
    let mut link = item.clone();
    link.resources[item.resources.len() - 1] = noted_core::Resource {
        url: "https://example.org/x".into(),
        file: None,
        ..file_resource(Hash::of(b"bytes"))
    };
    assert!(!link.needs_schema_2());
    assert_eq!(required_schema(&path, &link.to_bytes()), 1);
}

#[test]
fn the_word_file_alone_does_not_raise_an_item() {
    let (_dir, s) = basic();
    let path = item_path();
    let (item, _) = ops::load_item(&s, &path.item_id().unwrap()).unwrap();
    let mut cases = Vec::new();
    let mut titled = item.clone();
    titled.title = "my profile".into();
    cases.push(("a title", titled.to_bytes()));
    let mut body = item.clone();
    body.body = "see the file = 1\n".into();
    cases.push(("the body", body.to_bytes()));
    let mut noted = item.clone();
    noted.resources[0].note = Some("file = 'x'".into());
    cases.push(("a note", noted.to_bytes()));
    let mut top = String::from_utf8(item.to_bytes()).unwrap();
    top = top.replacen("+++\n", "+++\nfile = \"x\"\n", 1);
    cases.push(("an unknown top-level key", top.into_bytes()));
    for (what, bytes) in cases {
        let parsed = Item::parse(&bytes).unwrap();
        assert!(!parsed.needs_schema_2(), "{what}");
        assert_eq!(required_schema(&path, &bytes), 1, "{what}");
    }
}

#[test]
fn attach_file_raises_noted_toml_in_the_same_batch_as_the_item() {
    let (_dir, s) = basic();
    let id = item_path().item_id().unwrap();
    let marker = DocPath::config();
    let original = text(&s, &marker);
    let (_outside, file) = stored_file(&s, "notes.txt", b"some notes");
    let mut before = s.preview_snapshot().unwrap().docs;
    let head = s.plan_head().unwrap();
    let (_, hash) = ops::load_item(&s, &id).unwrap();

    let (_, change) = ops::attach_file(&s, &id, &file, None, Expect::Hash(hash), ACTOR).unwrap();

    assert_paths(&s, &mut before, &[marker.clone(), item_path()]);
    assert_eq!(change.path, item_path());
    assert_eq!(
        text(&s, &marker),
        original.replace("schema = 1", "schema = 2")
    );
    let changed: Vec<_> = s
        .changes_since(head, 10)
        .unwrap()
        .changes
        .into_iter()
        .map(|c| c.path)
        .collect();
    assert_eq!(
        changed.iter().collect::<std::collections::BTreeSet<_>>(),
        [&marker, &item_path()].into_iter().collect()
    );
    assert!(s.inconsistent_docs().unwrap().is_empty());
}

#[test]
fn attach_file_on_a_schema_two_store_writes_the_item_alone() {
    let dir = copy_fixture("store-v12");
    let s = Store::open(dir.path()).unwrap();
    let id: ItemId = "01M8RQKSEG0000000000000002".parse().unwrap();
    let marker = DocPath::config();
    let original = text(&s, &marker);
    let (_outside, file) = stored_file(&s, "notes.txt", b"some notes");
    let mut before = s.preview_snapshot().unwrap().docs;
    let (_, hash) = ops::load_item(&s, &id).unwrap();

    ops::attach_file(&s, &id, &file, None, Expect::Hash(hash), ACTOR).unwrap();

    assert_paths(&s, &mut before, &[DocPath::item(&id)]);
    assert_eq!(text(&s, &marker), original);
}

#[test]
fn a_file_item_under_a_schema_one_noted_toml_is_refused_by_every_install() {
    for api in ["write", "batch", "pull"] {
        let (_dir, s) = basic();
        let path = item_path();
        let marker = DocPath::config();
        let original = text(&s, &marker);
        let (mut item, _) = ops::load_item(&s, &path.item_id().unwrap()).unwrap();
        item.resources.push(file_resource(Hash::of(b"bytes")));
        let bytes = item.to_bytes();
        if api == "pull" {
            fs::create_dir_all(s.pull_stage().parent().unwrap()).unwrap();
            fs::write(s.pull_stage(), &bytes).unwrap();
            fs::write(s.pull_receipt(), b"prior").unwrap();
        }
        let snapshot = files(s.dir());
        let error = match api {
            "write" => s.write(&path, &bytes, Expect::Any, ACTOR).unwrap_err(),
            "batch" => s
                .apply_batch(
                    None,
                    &[
                        write(&s, &DocPath::events(&ItemId::generate()), b"pending"),
                        write(&s, &path, &bytes),
                    ],
                    ACTOR,
                )
                .unwrap_err(),
            _ => s
                .install_pull(&path, Some(Hash::of(&bytes)), Expect::Any, ACTOR)
                .unwrap_err(),
        };
        assert!(
            matches!(&error, StoreError::NeedsSchema { path: p, needs: 2, states: 1 } if *p == path),
            "{api}: {error}"
        );
        assert_eq!(files(s.dir()), snapshot, "{api}: a refusal wrote files");

        // Once the marker is schema 2 the same bytes are installed.
        s.write(
            &marker,
            original.replace("schema = 1", "schema = 2").as_bytes(),
            Expect::Any,
            ACTOR,
        )
        .unwrap();
        match api {
            "write" => {
                s.write(&path, &bytes, Expect::Any, ACTOR).unwrap();
            }
            "batch" => {
                s.apply_batch(None, &[write(&s, &path, &bytes)], ACTOR)
                    .unwrap();
            }
            _ => {
                fs::write(s.pull_stage(), &bytes).unwrap();
                s.install_pull(&path, Some(Hash::of(&bytes)), Expect::Any, ACTOR)
                    .unwrap();
            }
        }
        assert_eq!(s.read(&path).unwrap().unwrap().0, bytes);
        // A hand edit that puts the marker back leaves the item as an inconsistent document.
        hand(&s, &marker, &original);
        assert_eq!(
            s.inconsistent_docs().unwrap(),
            [(path, Hash::of(&bytes))],
            "{api}"
        );
    }
}

#[test]
fn the_documents_of_store_v12_have_the_bytes_they_had_and_no_file_resource() {
    // SHA-256 of every file of the fixture as WP-146 found it (the commit before this one).
    let pinned = [
        (
            "items/01M8RQKRF80000000000000001.md",
            "6b879a3cdbd0e5909313f1f90bf6a3db87dd1219123278f95465b403276c1c8f",
        ),
        (
            "items/01M8RQKSEG0000000000000002.events.jsonl",
            "1a89ebba78b2d2a0240adfb234f0290435bd44cdf6fd55ae8e654c4f42c5512b",
        ),
        (
            "items/01M8RQKSEG0000000000000002.md",
            "3529949219aec88077ae5758e40e22967e74234338c5536ecfcc4f28a866b06a",
        ),
        (
            "items/01M8RQKTDR0000000000000003.md",
            "17efaf8b5d2568f2739fb733c55c8d3f7487f7c2f3f8f79e9430cedf1f0ca078",
        ),
        (
            "items/01M8RQKVD00000000000000004.events.jsonl",
            "842e8d3f78e8dbaed0875ff92f3ca08549d44ee1e60993de517f10358290625d",
        ),
        (
            "items/01M8RQKVD00000000000000004.md",
            "5a05190e81214c22f2d6fc9f548766bf721c6be81a7f5829fb2d63d6b0f6b94e",
        ),
        (
            "items/01M8RQKWC80000000000000005.md",
            "d8c2ac74adf64107d9ed131370de708dac04b02d05d5463c277ebe84f258c404",
        ),
        (
            "items/01M8RQKXBG0000000000000006.md",
            "01c2b98ffd8764c89421d85ada3595236c353f0030c39c30289c5d0d7ad1a8b4",
        ),
        (
            "items/01M8RQKYAR0000000000000007.md",
            "0a094204324442744ff502dd55bad44834cd7d04eb35c72468e4a92bedc7f81b",
        ),
        (
            "items/01M8RQKZA00000000000000008.md",
            "574e10c56964fa3e55b2c66b679748a014965a3cffcc2b5c4f8ef730700cda49",
        ),
        (
            "items/01M8RQM0980000000000000009.md",
            "4ee4ecb60e5660442a241bd2be59a0f3c42bb6632134d568c8cac2e03a63c19c",
        ),
        (
            "noted.toml",
            "316d7801077baa81490cbb354ba93c46cdbfeb0c0bf881896260d26b316ebc6d",
        ),
        (
            "workflows/onboarding.toml",
            "2d25fefa38c10a40a4963f8557f6954321faffe3bf4b003ece1e0d4e9a949501",
        ),
        (
            "workflows/simple.toml",
            "453a5e72a2ca1dba8139353ee96dc99f43ad476b231c65b9644d881fc2dc1d89",
        ),
    ];
    let dir = copy_fixture("store-v12");
    let s = Store::open(dir.path()).unwrap();
    let docs = s.list().unwrap();
    assert_eq!(docs.len(), pinned.len());
    for (relative, want) in pinned {
        let bytes = fs::read(dir.path().join(relative)).unwrap();
        assert_eq!(Hash::of(&bytes).to_string(), want, "{relative}");
    }
    for (path, hash) in docs {
        let bytes = s.read(&path).unwrap().unwrap().0;
        assert_eq!(Hash::of(&bytes), hash);
        if path.kind() == noted_core::DocKind::Item {
            let item = Item::parse(&bytes).unwrap();
            assert!(item.resources.iter().all(|r| r.file.is_none()), "{path}");
            assert_eq!(item.to_bytes(), bytes, "{path} is canonical");
        }
    }
}

// --- schema levels (M12, D50): 3 is a number, and the classifier answers with a level ---

// The item of level 3, written by hand: a note with one repository resource (`DESIGN.md` §4.2,
// "Repository resources"). Level 3 is exactly "a resource has `git`" (D50).
const REPO_ID: &str = "01JF3Z8K4T9XQ2M7N5P6R8S0VW";

// What a stand-in of the first rounds of WP-171 was: a line of text. It is an ordinary line.
const OLD_MARKER: &str = "# noted-test-hook: level 3";

fn level_three_path() -> DocPath {
    DocPath::item(&REPO_ID.parse().unwrap())
}

fn repository_item(id: &str, resource: &str) -> String {
    format!(
        "+++\nid = \"{id}\"\nkind = \"note\"\ntitle = \"Where the design lives\"\nposition = \"k\"\ncreated = \"2026-12-14T09:30:00Z\"\nupdated = \"2026-12-14T09:40:00Z\"\n\n[[resources]]\nid = \"r4m7qa\"\n{resource}+++\n\nA note.\n"
    )
}

fn level_three_item() -> String {
    repository_item(
        REPO_ID,
        "git = \"git@example.org:team/noted_rs.git\"\ngit_ref = \"main\"\ngit_pin = \"4f0b6a5e2d1c93a87b6e5d4c3b2a190807f6e5d4\"\ntitle = \"noted source\"\n",
    )
}

fn with_schema(text: &str, from: u32, to: u32) -> String {
    let from = format!("schema = {from}");
    assert!(text.contains(&from), "{text}");
    text.replace(&from, &format!("schema = {to}"))
}

#[test]
fn the_schema_constants_are_three_and_one() {
    assert_eq!(noted_core::config::SCHEMA, 3);
    assert_eq!(noted_core::config::MIN_SCHEMA, 1);
}

#[test]
fn a_store_at_schema_three_opens_and_one_at_four_is_refused_whole() {
    let dir = copy_fixture("store-v12");
    let marker = dir.path().join("noted.toml");
    let original = fs::read_to_string(&marker).unwrap();
    fs::write(&marker, with_schema(&original, 2, 3)).unwrap();
    let before = files(dir.path());
    let store = Store::open(dir.path()).unwrap();
    assert_eq!(store.config().unwrap().schema, 3);
    assert!(store.inconsistent_docs().unwrap().is_empty());
    assert!(store.inconsistent_levels().unwrap().is_empty());
    Index::build(&store).unwrap();
    drop(store);
    let mut after = files(dir.path());
    after.retain(|path, _| !path.starts_with(".noted"));
    assert_eq!(after, before);

    fs::write(&marker, with_schema(&original, 2, 4)).unwrap();
    let before = files(dir.path());
    for opened in [
        Store::open(dir.path()).map(drop),
        Store::open_for_preview(dir.path()).map(drop),
    ] {
        let error = opened.unwrap_err();
        assert!(matches!(error, StoreError::Schema { found: 4 }));
        assert_eq!(
            error.to_string(),
            "the store has schema 4; this version of noted supports schemas 1 to 3"
        );
    }
    assert_eq!(files(dir.path()), before);
}

// `required_schema` of every doc of the three fixtures, as the classifier answered before schema 3
// (taken on main at 1f978b5): a new line of the classifier must not change an old answer.
const FIXTURE_LEVELS: &[(&str, &str, u32)] = &[
    (
        "store-basic",
        "blobs/4c/4c3a0d1273d48bc09510b822cd326ac1a29604d65beb72f5d29b1b8727f62a78.json",
        1,
    ),
    ("store-basic", "items/01M6DN6WYECRE402J5P3RY7C9J.md", 1),
    ("store-basic", "items/01M6DPMPN23TA05G041K85P5Y0.md", 1),
    ("store-basic", "items/01M6PD0RJ70EK3SYPVGNVCN2C5.md", 1),
    ("store-basic", "items/01M6PDA7KKGRYA73KWT64FVA0J.md", 1),
    (
        "store-basic",
        "items/01M6PDACVJXRW5NF17ZW1HRZZ7.events.jsonl",
        1,
    ),
    ("store-basic", "items/01M6PDACVJXRW5NF17ZW1HRZZ7.md", 1),
    (
        "store-basic",
        "items/01M7Q2QA2TPJ05ZW666J0EXH48.events.jsonl",
        1,
    ),
    ("store-basic", "items/01M7Q2QA2TPJ05ZW666J0EXH48.md", 1),
    (
        "store-basic",
        "items/01M8S1XAQ5Y1WSVDHG0MDZ67K9.events.jsonl",
        1,
    ),
    ("store-basic", "items/01M8S1XAQ5Y1WSVDHG0MDZ67K9.md", 1),
    (
        "store-basic",
        "items/01M8XTP8BSYMGJHS4EQ884F7XP.events.jsonl",
        1,
    ),
    ("store-basic", "items/01M8XTP8BSYMGJHS4EQ884F7XP.md", 1),
    (
        "store-basic",
        "items/01M9DEGG4QG0EKP3YK12384400.events.jsonl",
        1,
    ),
    ("store-basic", "items/01M9DEGG4QG0EKP3YK12384400.md", 1),
    (
        "store-basic",
        "items/01M9FFQXW3BXVFA0N05TY65W3N.events.jsonl",
        1,
    ),
    ("store-basic", "items/01M9FFQXW3BXVFA0N05TY65W3N.md", 1),
    (
        "store-basic",
        "items/01M9SY6DNVZS8JAG15ZS5YMNRZ.events.jsonl",
        1,
    ),
    ("store-basic", "items/01M9SY6DNVZS8JAG15ZS5YMNRZ.md", 1),
    ("store-basic", "items/01M9SZEPVB79946KQNSEW3Y8Y4.md", 1),
    ("store-basic", "noted.toml", 1),
    ("store-basic", "workflows/new-user-account.toml", 1),
    ("store-basic", "workflows/simple.toml", 1),
    ("store-damaged", "items/01M7W37D0YW87APZXF4CKGN2K7.md", 1),
    (
        "store-damaged",
        "items/01M7W4N5KC22H31HE5DX1YX394.events.jsonl",
        1,
    ),
    ("store-damaged", "items/01M7W4N5KC22H31HE5DX1YX394.md", 1),
    ("store-damaged", "items/01M7YRRV47SC3MYP5G1W8HS6JR.md", 1),
    ("store-damaged", "items/01M7YTFRPJT2ZXBPQ4XYC395A2.md", 1),
    ("store-damaged", "items/01M81EKCZ9AKA6Y2JTV8AHBPF4.md", 1),
    ("store-damaged", "items/01M81GWN9J12GPXZGBRCBVC9KW.md", 1),
    ("store-damaged", "items/01M81K5WSDABTP67NVX016Q3J2.md", 1),
    ("store-damaged", "items/01M83PPHJ9HDZ4CG6V8A1ZM9H1.md", 1),
    ("store-damaged", "items/01M86CH475WS82F6HSV6HBKX8E.md", 1),
    ("store-damaged", "items/01M86FYZEZZYRDGC1GDS7YZ8FH.md", 1),
    ("store-damaged", "items/01M86KCVBVEJ0RN37ZG6V611JF.md", 1),
    ("store-damaged", "items/01M88YXV21851WMYKXC891E99C.md", 1),
    ("store-damaged", "items/01M892BPMG5YP8XKTT2J4QC5W6.md", 1),
    ("store-damaged", "noted.toml", 1),
    ("store-damaged", "workflows/simple.toml", 1),
    ("store-v12", "items/01M8RQKRF80000000000000001.md", 1),
    (
        "store-v12",
        "items/01M8RQKSEG0000000000000002.events.jsonl",
        1,
    ),
    ("store-v12", "items/01M8RQKSEG0000000000000002.md", 2),
    ("store-v12", "items/01M8RQKTDR0000000000000003.md", 2),
    (
        "store-v12",
        "items/01M8RQKVD00000000000000004.events.jsonl",
        1,
    ),
    ("store-v12", "items/01M8RQKVD00000000000000004.md", 2),
    ("store-v12", "items/01M8RQKWC80000000000000005.md", 2),
    ("store-v12", "items/01M8RQKXBG0000000000000006.md", 1),
    ("store-v12", "items/01M8RQKYAR0000000000000007.md", 1),
    ("store-v12", "items/01M8RQKZA00000000000000008.md", 1),
    ("store-v12", "items/01M8RQM0980000000000000009.md", 1),
    ("store-v12", "noted.toml", 2),
    ("store-v12", "workflows/onboarding.toml", 2),
    ("store-v12", "workflows/simple.toml", 1),
];

// Files of the fixtures that are not documents (`DocPath::parse` refuses them): the ignore
// file of two stores and the raw bytes of the blob that its description names.
const FIXTURE_NOT_DOCS: &[(&str, &str)] = &[
    ("store-basic", ".gitignore"),
    (
        "store-basic",
        "blobs/4c/4c3a0d1273d48bc09510b822cd326ac1a29604d65beb72f5d29b1b8727f62a78",
    ),
    ("store-damaged", ".gitignore"),
];

#[test]
fn required_schema_of_every_doc_of_the_three_fixtures_is_what_it_was() {
    let mut seen = Vec::new();
    let mut not_docs = Vec::new();
    for fixture in ["store-basic", "store-damaged", "store-v12"] {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures")
            .join(fixture);
        for (relative, bytes) in files(&root) {
            let Some(bytes) = bytes else { continue };
            let relative = relative.to_str().unwrap().replace('\\', "/");
            match DocPath::parse(&relative) {
                Ok(path) => seen.push((fixture, relative, required_schema(&path, &bytes))),
                Err(_) => not_docs.push((fixture, relative)),
            }
        }
    }
    let seen: Vec<(&str, &str, u32)> = seen
        .iter()
        .map(|(fixture, relative, level)| (*fixture, relative.as_str(), *level))
        .collect();
    let mut wanted = FIXTURE_LEVELS.to_vec();
    wanted.sort();
    let mut seen_sorted = seen.clone();
    seen_sorted.sort();
    assert_eq!(seen_sorted, wanted);
    let not_docs: Vec<(&str, &str)> = not_docs
        .iter()
        .map(|(fixture, relative)| (*fixture, relative.as_str()))
        .collect();
    let mut wanted_not_docs = FIXTURE_NOT_DOCS.to_vec();
    wanted_not_docs.sort();
    let mut not_docs_sorted = not_docs;
    not_docs_sorted.sort();
    assert_eq!(not_docs_sorted, wanted_not_docs);
    for (fixture, count) in [
        ("store-basic", 23),
        ("store-damaged", 16),
        ("store-v12", 14),
    ] {
        assert_eq!(
            FIXTURE_LEVELS.iter().filter(|r| r.0 == fixture).count(),
            count,
            "{fixture}"
        );
    }
    assert_eq!(FIXTURE_LEVELS.iter().filter(|r| r.2 == 2).count(), 6);
    assert!(
        FIXTURE_LEVELS
            .iter()
            .all(|r| r.2 == 1 || r.0 == "store-v12")
    );
}

#[test]
fn a_repository_resource_is_level_three_by_its_content_at_any_item_path() {
    let (_dir, s) = basic();
    let path = level_three_path();
    assert_eq!(path.as_str(), format!("items/{REPO_ID}.md"));
    assert_eq!(required_schema(&path, level_three_item().as_bytes()), 3);

    // The level is a property of the bytes: no path is special, and a doc of another kind that
    // holds the same text is not an item.
    let ordinary = item_path();
    assert_eq!(required_schema(&ordinary, level_three_item().as_bytes()), 3);
    assert_eq!(
        required_schema(&ordinary, text(&s, &ordinary).as_bytes()),
        1
    );
    let id: ItemId = REPO_ID.parse().unwrap();
    assert_eq!(
        required_schema(&DocPath::events(&id), level_three_item().as_bytes()),
        1
    );
    assert_eq!(
        required_schema(&DocPath::config(), level_three_item().as_bytes()),
        1
    );
    assert_eq!(required_schema(&DocPath::config(), b"schema = 1\n"), 1);

    // No text is a key: the old marker line, in a workflow or an item, at any path.
    let flow = DocPath::workflow("noted-test-level-3").unwrap();
    for (path, bytes) in [
        (flow.clone(), format!("{SIMPLE}{OLD_MARKER}\n")),
        (
            flow.clone(),
            format!("name = 'Tagged {OLD_MARKER}'\n[[stages]]\nname = 'Done'\n"),
        ),
        (
            ordinary.clone(),
            format!("{}\n{OLD_MARKER}\n", text(&s, &ordinary)),
        ),
    ] {
        let without = bytes.replace(OLD_MARKER, "# plain");
        assert_eq!(
            required_schema(&path, bytes.as_bytes()),
            required_schema(&path, without.as_bytes()),
            "{path}: {bytes}"
        );
    }
    assert_eq!(required_schema(&flow, SIMPLE.as_bytes()), 1);
    // A workflow at the reserved slug of the first round is of level 1, whatever it holds.
    assert_eq!(
        required_schema(&flow, format!("{SIMPLE}{OLD_MARKER}\n").as_bytes()),
        1
    );

    // A level-2 doc keeps answering 2, the key that makes it so.
    let two = DocPath::workflow("two").unwrap();
    assert_eq!(
        required_schema(&two, format!("{SIMPLE}needs=[]\n").as_bytes()),
        2
    );
}

#[test]
fn the_hand_written_repository_item_is_valid_and_the_op_layer_reads_it() {
    let (_dir, s) = basic();
    let text = level_three_item();
    let item = Item::parse(text.as_bytes()).unwrap();
    assert_eq!(item.id.to_string(), REPO_ID);
    assert_eq!(item.validate(), []);
    assert!(item.needs_schema_3());
    assert_eq!(item.to_bytes(), text.as_bytes());
    assert_eq!(
        DocPath::parse(level_three_path().as_str()).unwrap(),
        level_three_path()
    );
    hand(&s, &level_three_path(), level_three_item());
    let (loaded, _) = ops::load_item(&s, &item.id).unwrap();
    assert_eq!(loaded, item);
}

#[test]
fn the_old_marker_line_and_text_that_says_git_as_text_are_not_a_level() {
    // Everything that a person can type, with the line of the first round and the words of the
    // format in it: a title, a body (as a line of its own and inside a code block), a workflow
    // name, a stage name and a stage description, and a link to GitHub.
    let noise = format!(
        "{OLD_MARKER} git = \"git@example.org:team/noted_rs.git\" git_ref = \"main\" https://github.com/example/noted_rs {} noted-test-level-3",
        level_three_path()
    );
    let body = format!("{OLD_MARKER}\n\n```\n{OLD_MARKER}\n```\n\n{noise}\n");
    let plain = Workflow::parse(
        format!(
            "name = 'Tagged {noise}'\ndescription = '''\n{OLD_MARKER}\n'''\n[[stages]]\nname = 'Done {OLD_MARKER}'\ndescription = 'Done {noise}'\n"
        )
        .as_bytes(),
    )
    .unwrap();
    let two = Workflow::parse(
        format!(
            "name = 'Tagged {noise}'\n[[stages]]\nid = 'done'\nname = 'Done {OLD_MARKER}'\ndescription = '''\n{OLD_MARKER}\n'''\n"
        )
        .as_bytes(),
    )
    .unwrap();
    for (fixture, start) in [("store-basic", 1), ("store-v12", 2)] {
        let dir = copy_fixture(fixture);
        let s = Store::open(dir.path()).unwrap();
        let marker = DocPath::config();
        let original = text(&s, &marker);
        assert_eq!(s.config().unwrap().schema, start);
        let mut before = s.preview_snapshot().unwrap().docs;

        // A workflow with the text everywhere is of level 1: its write leaves the marker alone.
        let slug = "noted-test-level-3";
        let flow = DocPath::workflow(slug).unwrap();
        ops::save_workflow(&s, slug, &plain, Expect::Absent, ACTOR).unwrap();
        assert_paths(&s, &mut before, std::slice::from_ref(&flow));
        assert_eq!(
            required_schema(&flow, &s.read(&flow).unwrap().unwrap().0),
            1
        );
        assert_eq!(text(&s, &marker), original);

        // A todo from it, with the text in the title, the body and the copied stage names:
        // the item and its log are written, and nothing else.
        let index = Index::build(&s).unwrap();
        let (id, change) = ops::create_item(
            &s,
            &index,
            NewItem {
                kind: Kind::Todo,
                title: format!("Notes on review: {OLD_MARKER}"),
                body: body.clone(),
                workflow: Some(slug.into()),
                ..Default::default()
            },
            ACTOR,
        )
        .unwrap();
        let item = DocPath::item(&id);
        assert_eq!(change.path, item);
        assert_paths(&s, &mut before, &[item.clone(), DocPath::events(&id)]);
        let bytes = s.read(&item).unwrap().unwrap().0;
        let raw = String::from_utf8(bytes.clone()).unwrap();
        assert!(
            raw.contains(OLD_MARKER) && raw.contains("Done # noted-test-hook"),
            "{raw}"
        );
        assert_eq!(required_schema(&item, &bytes), 1);
        assert_eq!(text(&s, &marker), original);

        // A note, and an edit of the title and the body, the same way.
        let index = Index::build(&s).unwrap();
        let (note, _) = ops::create_item(
            &s,
            &index,
            NewItem {
                title: noise.clone(),
                body: body.clone(),
                ..Default::default()
            },
            ACTOR,
        )
        .unwrap();
        assert_paths(
            &s,
            &mut before,
            &[DocPath::item(&note), DocPath::events(&note)],
        );
        let (_, hash) = ops::load_item(&s, &note).unwrap();
        ops::update_item(
            &s,
            &note,
            ItemPatch {
                title: Some(format!("{OLD_MARKER} again")),
                body: Some(format!("{body}{body}")),
                ..Default::default()
            },
            Expect::Hash(hash),
            ACTOR,
        )
        .unwrap();
        assert_paths(&s, &mut before, &[DocPath::item(&note)]);
        assert_eq!(text(&s, &marker), original);
        assert_eq!(s.config().unwrap().schema, start);
        assert!(s.inconsistent_levels().unwrap().is_empty());

        // A workflow of level 2 with the text raises to 2, never to 3: basic is raised, v12 states 2.
        let slug = "noted-test-level-3-two";
        let flow = DocPath::workflow(slug).unwrap();
        ops::save_workflow(&s, slug, &two, Expect::Absent, ACTOR).unwrap();
        let written: Vec<DocPath> = if start == 1 {
            vec![marker.clone(), flow.clone()]
        } else {
            vec![flow.clone()]
        };
        assert_paths(&s, &mut before, &written);
        assert_eq!(
            required_schema(&flow, &s.read(&flow).unwrap().unwrap().0),
            2
        );
        assert_eq!(s.config().unwrap().schema, 2);
        assert!(s.inconsistent_levels().unwrap().is_empty());
        assert!(!s.dir().join(level_three_path().as_str()).exists());
    }
}

#[test]
fn an_op_raises_to_the_level_of_its_doc_in_the_same_batch_and_never_down() {
    let level_two = Workflow::parse(format!("{SIMPLE}id='done'\n").as_bytes()).unwrap();
    for fixture in ["store-basic", "store-v12"] {
        let dir = copy_fixture(fixture);
        let s = Store::open(dir.path()).unwrap();
        let marker = DocPath::config();
        let from = s.config().unwrap().schema;
        let original = text(&s, &marker);
        // No op makes a repository yet (WP-173), so it is placed by hand; the op that edits it
        // writes it.
        let item = level_three_path();
        let id: ItemId = REPO_ID.parse().unwrap();
        hand(&s, &item, level_three_item());
        let (_, hash) = ops::load_item(&s, &id).unwrap();
        let mut before = s.preview_snapshot().unwrap().docs;
        let patch = ItemPatch {
            title: Some("raised".into()),
            ..Default::default()
        };
        let change = ops::update_item(&s, &id, patch, Expect::Hash(hash), ACTOR).unwrap();
        assert_eq!(change.path, item);
        assert_paths(&s, &mut before, &[marker.clone(), item.clone()]);
        assert_eq!(text(&s, &marker), with_schema(&original, from, 3));
        assert!(s.inconsistent_docs().unwrap().is_empty());

        // At schema 3 a doc of level 2 leaves the marker alone: the schema never goes down.
        let at_three = text(&s, &marker);
        let two = DocPath::workflow("two").unwrap();
        ops::save_workflow(&s, "two", &level_two, Expect::Absent, ACTOR).unwrap();
        assert_paths(&s, &mut before, std::slice::from_ref(&two));
        assert_eq!(text(&s, &marker), at_three);
        assert_eq!(s.config().unwrap().schema, 3);
    }
}

#[test]
fn a_level_two_doc_still_raises_to_two_and_not_further() {
    let (_dir, s) = basic();
    let marker = DocPath::config();
    let original = text(&s, &marker);
    let level_two = Workflow::parse(format!("{SIMPLE}id='done'\n").as_bytes()).unwrap();
    ops::save_workflow(&s, "two", &level_two, Expect::Absent, ACTOR).unwrap();
    assert_eq!(text(&s, &marker), with_schema(&original, 1, 2));
}

#[test]
fn every_install_refuses_a_level_three_doc_under_schema_two_and_accepts_it_under_three() {
    for api in ["write", "batch", "pull"] {
        let dir = copy_fixture("store-v12");
        let s = Store::open(dir.path()).unwrap();
        let marker = DocPath::config();
        let original = text(&s, &marker);
        let flow = level_three_path();
        let raw = level_three_item();
        let install = |bytes: &[u8]| match api {
            "write" => s.write(&flow, bytes, Expect::Absent, ACTOR).map(drop),
            "batch" => s
                .apply_batch(
                    None,
                    &[
                        write(&s, &DocPath::events(&ItemId::generate()), b"pending"),
                        write(&s, &flow, bytes),
                    ],
                    ACTOR,
                )
                .map(drop),
            _ => s
                .install_pull(&flow, Some(Hash::of(bytes)), Expect::Absent, ACTOR)
                .map(drop),
        };
        let stage = |bytes: &[u8]| {
            if api == "pull" {
                fs::create_dir_all(s.pull_stage().parent().unwrap()).unwrap();
                fs::write(s.pull_stage(), bytes).unwrap();
            }
        };
        stage(raw.as_bytes());
        let snapshot = files(s.dir());
        let error = install(raw.as_bytes()).unwrap_err();
        assert!(
            matches!(
                error,
                StoreError::NeedsSchema { ref path, needs: 3, states: 2 } if *path == flow
            ),
            "{api}: {error:?}"
        );
        assert_eq!(
            error.to_string(),
            "items/01JF3Z8K4T9XQ2M7N5P6R8S0VW.md needs schema 3 and noted.toml states 2"
        );
        assert_eq!(files(s.dir()), snapshot, "{api}");

        s.write(
            &marker,
            with_schema(&original, 2, 3).as_bytes(),
            Expect::Any,
            ACTOR,
        )
        .unwrap();
        stage(raw.as_bytes());
        install(raw.as_bytes()).unwrap();
        assert_eq!(text(&s, &flow), raw, "{api}");
        assert!(s.inconsistent_docs().unwrap().is_empty());
    }
}

#[test]
fn the_old_marker_line_in_an_existing_item_is_text_that_schema_two_accepts() {
    let dir = copy_fixture("store-v12");
    let s = Store::open(dir.path()).unwrap();
    let marker = DocPath::config();
    let original = text(&s, &marker);
    let id: ItemId = "01M8RQKSEG0000000000000002".parse().unwrap();
    let item = DocPath::item(&id);
    let mut raw = text(&s, &item);
    raw.push_str(&format!("\n{OLD_MARKER}\n"));
    let mut before = s.preview_snapshot().unwrap().docs;
    s.write(&item, raw.as_bytes(), Expect::Any, ACTOR).unwrap();
    assert_paths(&s, &mut before, std::slice::from_ref(&item));
    assert_eq!(text(&s, &item), raw);
    assert_eq!(text(&s, &marker), original);
    assert!(s.inconsistent_levels().unwrap().is_empty());
}

#[test]
fn the_message_of_a_level_two_doc_is_the_one_it_was() {
    let (_dir, s) = basic();
    let flow = DocPath::workflow("two").unwrap();
    let error = s
        .write(
            &flow,
            format!("{SIMPLE}needs=[]\n").as_bytes(),
            Expect::Absent,
            ACTOR,
        )
        .unwrap_err();
    assert!(matches!(
        error,
        StoreError::NeedsSchema {
            needs: 2,
            states: 1,
            ..
        }
    ));
    assert_eq!(
        error.to_string(),
        "workflows/two.toml needs schema 2 and noted.toml states 1"
    );
}

#[test]
fn raise_schema_raises_to_the_highest_level_of_the_store_and_only_the_marker() {
    // (fixture, level-2 doc by hand, level-3 doc by hand, schema after the raise)
    for (fixture, two, three, wanted) in [
        ("store-basic", true, false, 2),
        ("store-basic", false, true, 3),
        ("store-basic", true, true, 3),
        ("store-v12", false, true, 3),
    ] {
        let dir = copy_fixture(fixture);
        let s = Store::open(dir.path()).unwrap();
        let marker = DocPath::config();
        let original = text(&s, &marker);
        let from = s.config().unwrap().schema;
        let two_path = DocPath::workflow("two").unwrap();
        let three_path = level_three_path();
        let two_bytes = format!("{SIMPLE}needs=[]\n");
        let three_bytes = level_three_item();
        let mut found = Vec::new();
        if two && from < 2 {
            hand(&s, &two_path, &two_bytes);
            found.push((two_path.clone(), Hash::of(two_bytes.as_bytes()), 2));
        }
        if three {
            hand(&s, &three_path, &three_bytes);
            found.push((three_path.clone(), Hash::of(three_bytes.as_bytes()), 3));
        }
        found.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(s.inconsistent_levels().unwrap(), found);
        assert_eq!(
            s.inconsistent_docs().unwrap(),
            found
                .iter()
                .map(|(p, h, _)| (p.clone(), *h))
                .collect::<Vec<_>>()
        );
        let mut before = s.preview_snapshot().unwrap().docs;
        let change = ops::raise_schema(&s, ACTOR).unwrap().unwrap();
        assert_eq!(change.path, marker);
        assert_paths(&s, &mut before, std::slice::from_ref(&marker));
        assert_eq!(text(&s, &marker), with_schema(&original, from, wanted));
        assert!(s.inconsistent_docs().unwrap().is_empty());
        let snapshot = files(s.dir());
        assert_eq!(ops::raise_schema(&s, ACTOR).unwrap(), None);
        assert_eq!(files(s.dir()), snapshot);
    }
}

#[test]
fn raise_schema_never_goes_down_and_leaves_a_consistent_schema_three_store_alone() {
    let dir = copy_fixture("store-v12");
    let s = Store::open(dir.path()).unwrap();
    let marker = DocPath::config();
    let original = text(&s, &marker);
    hand(&s, &marker, with_schema(&original, 2, 3));
    hand(&s, &level_three_path(), level_three_item());
    let snapshot = files(s.dir());
    assert!(s.inconsistent_docs().unwrap().is_empty());
    assert_eq!(ops::raise_schema(&s, ACTOR).unwrap(), None);
    assert_eq!(files(s.dir()), snapshot);
}

// --- the stored format of a repository (M12, D50; WP-172b): what the classifier reads ---

fn crlf(text: &str) -> String {
    text.replace('\n', "\r\n")
}

// A note whose only resource list is an inline array of tables, which a person may write.
fn inline_item(resources: &str) -> String {
    format!(
        "+++\nid = \"{REPO_ID}\"\nkind = \"note\"\ntitle = \"Where the design lives\"\nposition = \"k\"\ncreated = \"2026-12-14T09:30:00Z\"\nupdated = \"2026-12-14T09:40:00Z\"\nresources = [{resources}]\n+++\n\nA note.\n"
    )
}

#[test]
fn the_classifier_finds_git_however_the_key_is_written() {
    let plain = level_three_item();
    let address = "git@example.org:team/noted_rs.git";
    let variants = [
        ("bare key", plain.clone()),
        ("no spaces", plain.replace(" = ", "=")),
        ("quoted key", plain.replace("\ngit = ", "\n\"git\" = ")),
        ("literal key", plain.replace("\ngit = ", "\n'git' = ")),
        (
            "escaped key",
            plain.replace("\ngit = ", "\n\"g\\u0069t\" = "),
        ),
        (
            "spaced quoted key",
            plain.replace("\ngit = ", "\n\"git\"\t=\t"),
        ),
        ("CRLF", crlf(&plain)),
        (
            "CRLF, quoted key",
            crlf(&plain.replace("\ngit = ", "\n\"git\" = ")),
        ),
        (
            "inline table",
            inline_item(&format!("{{ id = \"r4m7qa\", git = \"{address}\" }}")),
        ),
        (
            "inline table, quoted key, after a link",
            inline_item(&format!(
                "{{ id = \"a1b2c3\", url = \"https://example.org/\" }}, {{ id = \"r4m7qa\", \"git\" = \"{address}\" }}"
            )),
        ),
        (
            "inline table, multi-line string",
            inline_item(&format!(
                "{{ id = \"r4m7qa\", title = \"\"\"a\nb\"\"\", git = \"{address}\" }}"
            )),
        ),
    ];
    for (name, text) in variants {
        let bytes = text.as_bytes();
        let path = level_three_path();
        assert_eq!(required_schema(&path, bytes), 3, "{name}");
        let item = Item::parse(bytes).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(item.validate(), [], "{name}");
        assert!(item.needs_schema_3(), "{name}");
        assert!(
            item.resources
                .iter()
                .any(|r| r.git.as_deref() == Some(address)),
            "{name}"
        );

        // Under a store that says 2 it is a finding, and `doctor --fix` raises exactly to 3.
        let dir = copy_fixture("store-v12");
        let s = Store::open(dir.path()).unwrap();
        hand(&s, &path, bytes);
        assert_eq!(
            s.inconsistent_levels().unwrap(),
            [(path.clone(), Hash::of(bytes), 3)],
            "{name}"
        );
        let marker = DocPath::config();
        let original = text_of(&s, &marker);
        ops::raise_schema(&s, ACTOR).unwrap().unwrap();
        assert_eq!(text_of(&s, &marker), with_schema(&original, 2, 3), "{name}");
        assert!(s.inconsistent_levels().unwrap().is_empty(), "{name}");
        assert_eq!(fs::read(s.dir().join(path.as_str())).unwrap(), bytes);
    }
}

fn text_of(s: &Store, p: &DocPath) -> String {
    text(s, p)
}

#[test]
fn text_that_says_git_is_level_one_wherever_it_is_not_a_resource_key() {
    let github = "https://github.com/example/git";
    let cases = [
        (
            "a link to GitHub with git in every text",
            repository_item(
                REPO_ID,
                &format!("url = \"{github}\"\ntitle = \"git\"\nnote = \"git = main, git_ref, git_pin\"\n"),
            ),
        ),
        (
            "git beside a link",
            repository_item(
                REPO_ID,
                "url = \"https://example.org/\"\ngit_web = \"https://example.org/x\"\n",
            ),
        ),
        (
            "git as a key of the item",
            level_three_item()
                .replace("[[resources]]", "git = \"x\"\n\n[[resources]]")
                .replace(
                    "git = \"git@example.org:team/noted_rs.git\"\ngit_ref = \"main\"\ngit_pin = \"4f0b6a5e2d1c93a87b6e5d4c3b2a190807f6e5d4\"\n",
                    "url = \"https://example.org/\"\n",
                ),
        ),
        (
            "git as a table of the item",
            level_three_item()
                .replace("[[resources]]", "[git]\nref = \"main\"\n\n[[resources]]")
                .replace(
                    "git = \"git@example.org:team/noted_rs.git\"\ngit_ref = \"main\"\ngit_pin = \"4f0b6a5e2d1c93a87b6e5d4c3b2a190807f6e5d4\"\n",
                    "url = \"https://example.org/\"\n",
                ),
        ),
        (
            "git in the title and the body",
            level_three_item()
                .replace("Where the design lives", "git = x on GitHub")
                .replace("A note.", "git = \"x\"\n\n[[resources]]\ngit = \"y\"\n")
                .replace(
                    "git = \"git@example.org:team/noted_rs.git\"\ngit_ref = \"main\"\ngit_pin = \"4f0b6a5e2d1c93a87b6e5d4c3b2a190807f6e5d4\"\n",
                    "url = \"https://example.org/\"\n",
                ),
        ),
    ];
    for (name, text) in cases {
        let path = level_three_path();
        let item = Item::parse(text.as_bytes()).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(!item.needs_schema_3(), "{name}");
        assert_eq!(item.validate(), [], "{name}");
        assert_eq!(required_schema(&path, text.as_bytes()), 1, "{name}");
        let dir = copy_fixture("store-basic");
        let s = Store::open(dir.path()).unwrap();
        hand(&s, &path, &text);
        assert!(s.inconsistent_levels().unwrap().is_empty(), "{name}");
        assert_eq!(ops::raise_schema(&s, ACTOR).unwrap(), None, "{name}");
    }
}

#[test]
fn a_git_ref_or_git_pin_without_git_is_an_unknown_key_that_leaves_a_store_consistent() {
    let link = repository_item(
        REPO_ID,
        "url = \"https://example.org/\"\ntitle = \"site\"\ngit_pin = \"zz\"\ngit_ref = \"main\"\n",
    );
    let item = Item::parse(link.as_bytes()).unwrap();
    assert_eq!(item.validate(), []);
    assert!(!item.needs_schema_3());
    let resource = &item.resources[0];
    assert_eq!(
        (
            resource.git.as_deref(),
            resource.git_ref.as_deref(),
            resource.git_pin.as_deref()
        ),
        (None, None, None)
    );
    assert!(resource.extra.contains_key("git_ref") && resource.extra.contains_key("git_pin"));
    assert_eq!(item.to_bytes(), link.as_bytes());
    assert_eq!(required_schema(&level_three_path(), link.as_bytes()), 1);

    for (fixture, start) in [("store-basic", 1), ("store-v12", 2)] {
        let dir = copy_fixture(fixture);
        let s = Store::open(dir.path()).unwrap();
        let path = level_three_path();
        let marker = DocPath::config();
        let original = text(&s, &marker);
        hand(&s, &path, &link);
        assert!(s.inconsistent_levels().unwrap().is_empty());
        assert!(s.inconsistent_docs().unwrap().is_empty());
        assert_eq!(ops::raise_schema(&s, ACTOR).unwrap(), None);

        // An op that edits the item keeps both keys and leaves the marker as it was.
        let (_, hash) = ops::load_item(&s, &item.id).unwrap();
        ops::update_item(
            &s,
            &item.id,
            ItemPatch {
                title: Some("Renamed".into()),
                ..Default::default()
            },
            Expect::Hash(hash),
            ACTOR,
        )
        .unwrap();
        let after = text(&s, &path);
        assert!(after.contains("title = \"Renamed\""), "{after}");
        assert!(after.contains("git_ref = \"main\"") && after.contains("git_pin = \"zz\""));
        assert_eq!(text(&s, &marker), original);
        assert_eq!(s.config().unwrap().schema, start);
        assert!(s.inconsistent_levels().unwrap().is_empty());

        // A write of the whole file is carried as it is.
        let bytes = format!("{after}\nmore text\n");
        s.write(
            &path,
            bytes.as_bytes(),
            Expect::Hash(Hash::of(after.as_bytes())),
            ACTOR,
        )
        .unwrap();
        assert_eq!(text(&s, &path), bytes);
        assert_eq!(s.config().unwrap().schema, start);
    }
}

#[test]
fn an_address_that_fails_its_check_is_validated_and_written_back_byte_for_byte() {
    let long = "x".repeat(5000);
    let hostile: [(&str, Option<&str>, Option<&str>); 8] = [
        ("--upload-pack=touch /tmp/x", None, None),
        (
            "--upload-pack=touch /tmp/x",
            Some("--force"),
            Some("not-a-hash"),
        ),
        ("file:///etc/passwd", None, None),
        ("ext::sh -c x", Some("main"), None),
        ("-oProxyCommand=x", None, Some("ZZZZ")),
        ("", None, None),
        ("a b\tc ' \" \\ d", None, None),
        (long.as_str(), Some(long.as_str()), Some(long.as_str())),
    ];
    for (git, git_ref, git_pin) in hostile {
        let mut keys = format!("git = {}\n", toml_string(git));
        if let Some(git_ref) = git_ref {
            keys.push_str(&format!("git_ref = {}\n", toml_string(git_ref)));
        }
        if let Some(git_pin) = git_pin {
            keys.push_str(&format!("git_pin = {}\n", toml_string(git_pin)));
        }
        let text = repository_item(REPO_ID, &keys);
        let item = Item::parse(text.as_bytes()).unwrap();
        let label = &git[..git.len().min(30)];
        assert_eq!(item.validate(), [], "{label}");
        assert!(item.needs_schema_3(), "{label}");
        let resource = &item.resources[0];
        assert_eq!(resource.git.as_deref(), Some(git));
        assert_eq!(resource.git_ref.as_deref(), git_ref);
        assert_eq!(resource.git_pin.as_deref(), git_pin);
        let canonical = item.to_bytes();
        assert_eq!(Item::parse(&canonical).unwrap(), item, "{label}");

        let dir = copy_fixture("store-basic");
        let marker = dir.path().join("noted.toml");
        let original = fs::read_to_string(&marker).unwrap();
        fs::write(&marker, with_schema(&original, 1, 3)).unwrap();
        let s = Store::open(dir.path()).unwrap();
        let path = level_three_path();
        s.write(&path, &canonical, Expect::Absent, ACTOR).unwrap();
        let (bytes, hash) = s.read(&path).unwrap().unwrap();
        assert_eq!(bytes, canonical, "{label}");
        assert!(s.inconsistent_levels().unwrap().is_empty());

        // An op that does not touch the resource writes the address back as it was.
        ops::update_item(
            &s,
            &item.id,
            ItemPatch {
                title: Some("Renamed".into()),
                ..Default::default()
            },
            Expect::Hash(hash),
            ACTOR,
        )
        .unwrap();
        let (renamed, _) = ops::load_item(&s, &item.id).unwrap();
        assert_eq!(renamed.resources, item.resources, "{label}");
        assert_eq!(s.config().unwrap().schema, 3);
    }
}

fn toml_string(value: &str) -> String {
    let mut out = String::from("\"");
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
