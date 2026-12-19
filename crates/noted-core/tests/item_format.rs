//! Stored formats and their canonical bytes through the model and store entry points.

use noted_core::{
    DocKind, DocPath, Expect, FormatError, Hash, Item, ItemId, Store, StoreError, TodoState,
    Workflow,
    config::StoreConfig,
    events,
    limits::MAX_DOC_BYTES,
    ops::{self, ItemPatch, OpError},
};
use std::{collections::BTreeMap, fs, path::Path};

fn files(store: &str) -> BTreeMap<String, Vec<u8>> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(store)
        .join("items");
    fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|p| p.extension().is_some_and(|ext| ext == "md"))
        .map(|p| {
            (
                p.file_stem().unwrap().to_str().unwrap().to_owned(),
                fs::read(p).unwrap(),
            )
        })
        .collect()
}

fn fixture_copy() -> tempfile::TempDir {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/store-v12");
    let temp = tempfile::tempdir().unwrap();
    fs::copy(source.join("noted.toml"), temp.path().join("noted.toml")).unwrap();
    for group in ["items", "workflows"] {
        let dest = temp.path().join(group);
        fs::create_dir(&dest).unwrap();
        for entry in fs::read_dir(source.join(group)).unwrap() {
            let entry = entry.unwrap();
            fs::copy(entry.path(), dest.join(entry.file_name())).unwrap();
        }
    }
    temp
}

#[test]
fn schema_two_design_example_is_canonical() {
    let example = include_str!("../../../docs/DESIGN.md")
        .split_once("schema 2 keys:\n\n~~~markdown\n")
        .unwrap()
        .1
        .split_once("~~~")
        .unwrap()
        .0
        .replace("9f2c…", &"9f2c".repeat(16));
    let item = Item::parse(example.as_bytes()).unwrap();
    assert_eq!(item.validate(), []);
    assert_eq!(item.to_bytes(), example.as_bytes());
}

#[test]
fn all_schema_two_fixture_docs_are_canonical() {
    let dir = fixture_copy();
    let store = Store::open(dir.path()).unwrap();
    let docs = store.list().unwrap();
    assert_eq!(docs.len(), 14);
    for (path, _) in docs {
        let (bytes, _) = store.read(&path).unwrap().unwrap();
        let canonical = match path.kind() {
            DocKind::Config => StoreConfig::parse(&bytes).unwrap().to_bytes(),
            DocKind::Workflow => Workflow::parse(&bytes).unwrap().to_bytes(),
            DocKind::Item => {
                let item = Item::parse(&bytes).unwrap();
                assert_eq!(item.validate(), [], "{path}");
                item.to_bytes()
            }
            DocKind::Events => {
                let parsed = events::parse(&bytes);
                if parsed.is_empty() {
                    // T3's sole record has only the common header. It is opaque to Event.
                    #[derive(serde::Serialize, serde::Deserialize)]
                    struct Header {
                        id: ItemId,
                        at: jiff::Timestamp,
                        actor: String,
                        r#type: String,
                    }
                    let header: Header = serde_json::from_slice(&bytes).unwrap();
                    assert_eq!(header.r#type, "sample_future_event");
                    let mut canonical = serde_json::to_vec(&header).unwrap();
                    canonical.push(b'\n');
                    canonical
                } else {
                    parsed
                        .iter()
                        .map(events::Event::to_line)
                        .collect::<String>()
                        .into_bytes()
                }
            }
            DocKind::BlobMeta => panic!("unexpected fixture blob"),
        };
        assert_eq!(
            String::from_utf8(canonical).unwrap(),
            String::from_utf8(bytes).unwrap(),
            "{path}"
        );
    }
}

fn snapshot(store: &Store) -> (Vec<(DocPath, Hash)>, Vec<u8>) {
    (
        store.list().unwrap(),
        fs::read(store.state_dir().join("changes.jsonl")).unwrap(),
    )
}

#[test]
fn store_schema_range_is_independent_of_blob_metadata_schema() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::init(dir.path(), "test").unwrap();
    let config = store.config().unwrap();
    assert_eq!(config.schema, 1);
    let marker = dir.path().join("noted.toml");
    let source = fs::read_to_string(&marker).unwrap();
    assert_eq!(
        source.as_bytes(),
        StoreConfig::new(config.id, "test").to_bytes()
    );
    for n in [0, 3] {
        let unsupported = source.replace("schema = 1", &format!("schema = {n}"));
        assert!(
            matches!(StoreConfig::parse(unsupported.as_bytes()), Err(FormatError::Field { key, .. }) if key == "schema")
        );
        fs::write(&marker, unsupported).unwrap();
        let Err(StoreError::Schema { found }) = Store::open(dir.path()) else {
            panic!("expected unsupported schema {n}");
        };
        assert_eq!(found, n);
        assert_eq!(
            (StoreError::Schema { found }).to_string(),
            format!("the store has schema {n}; this version of noted supports schemas 1 and 2")
        );
    }
    let mut meta = noted_core::BlobMeta {
        schema: 1,
        sha256: Hash::of(b"abc"),
        size: 3,
        media_type: "text/plain".into(),
        file_name: None,
    };
    assert_eq!(noted_core::BlobMeta::parse(&meta.to_bytes()).unwrap(), meta);
    for schema in [0, 2, 3] {
        meta.schema = schema;
        assert!(
            matches!(noted_core::BlobMeta::parse(&meta.to_bytes()), Err(FormatError::Field {key,..}) if key == "schema")
        );
    }
}

#[test]
fn repeated_needs_survive_an_identical_save_and_canonicalize_on_title_edit() {
    let dir = fixture_copy();
    let id = "01M8RQKSEG0000000000000002".parse().unwrap();
    let path = DocPath::item(&id);
    let file = dir.path().join(path.as_str());
    let source = fs::read_to_string(&file)
        .unwrap()
        .replace("[\"s20001\", \"s20002\"]", "[\"b\", \"b\", \"a\"]");
    fs::write(&file, &source).unwrap();
    let store = Store::open(dir.path()).unwrap();
    let item = Item::parse(source.as_bytes()).unwrap();
    assert_eq!(item.todo.as_ref().unwrap().stages[2].needs, ["b", "b", "a"]);
    assert_eq!(item.validate(), []);
    let before = snapshot(&store);
    let hash = Hash::of(source.as_bytes());
    assert!(
        ops::save_edited_item(&store, &id, source.as_bytes(), hash, "test")
            .unwrap()
            .is_none()
    );
    assert_eq!(snapshot(&store), before);
    assert_eq!(fs::read(&file).unwrap(), source.as_bytes());
    let seq = store.head_seq();
    let patch = ItemPatch {
        title: Some("Changed title".into()),
        ..Default::default()
    };
    ops::update_item(&store, &id, patch, Expect::Hash(hash), "test").unwrap();
    let written = store
        .changes_since(seq, 100)
        .unwrap()
        .changes
        .into_iter()
        .map(|c| c.path)
        .collect::<Vec<_>>();
    assert_eq!(written, [path]);
    let output = fs::read_to_string(file).unwrap();
    assert!(output.contains("\nneeds = [\"a\", \"b\"]\n"));
    assert!(output.contains("\ntitle = \"Changed title\"\n"));
}

#[test]
fn expansion_over_the_limit_is_refused_without_writes() {
    let dir = fixture_copy();
    let id = "01M8RQKRF80000000000000001".parse().unwrap();
    let path = DocPath::item(&id);
    let file = dir.path().join(path.as_str());
    // Use body padding so the test exercises the size limit without allocating half a
    // million TOML nodes. The compact array alone accounts for the expansion.
    let mut source = fs::read_to_string(&file)
        .unwrap()
        .replace("\n+++\n", "\nx = [0,0,0,0,0,0,0,0]\n+++\n\n");
    source.push_str(&"x".repeat(MAX_DOC_BYTES as usize - 1 - source.len()));
    assert!(Item::parse(source.as_bytes()).unwrap().to_bytes().len() as u64 > MAX_DOC_BYTES);
    fs::write(&file, &source).unwrap();
    let store = Store::open(dir.path()).unwrap();
    let before = snapshot(&store);
    let result = ops::update_item(
        &store,
        &id,
        ItemPatch::default(),
        Expect::Hash(Hash::of(source.as_bytes())),
        "test",
    );
    assert!(matches!(
        result,
        Err(OpError::Store(StoreError::TooLarge {
            limit: MAX_DOC_BYTES
        }))
    ));
    assert_eq!(snapshot(&store), before);
    assert_eq!(fs::read(file).unwrap(), source.as_bytes());
}

#[test]
fn a_stored_overlong_self_dependency_is_readable_damage() {
    let dir = fixture_copy();
    let store = Store::open(dir.path()).unwrap();
    let id = "01M8RQKSEG0000000000000002".parse().unwrap();
    let path = DocPath::item(&id);
    let (bytes, hash) = store.read(&path).unwrap().unwrap();
    let source = String::from_utf8(bytes).unwrap().replace(
        "[\"s20001\", \"s20002\"]",
        &serde_json::to_string(&vec!["s20003"; noted_core::limits::MAX_STAGE_NEEDS + 1]).unwrap(),
    );
    let item = Item::parse(source.as_bytes()).unwrap();
    assert_eq!(item.validate(), []);
    store
        .write(&path, source.as_bytes(), Expect::Hash(hash), "test")
        .unwrap();
    assert_eq!(store.read(&path).unwrap().unwrap().0, source.as_bytes());
}

#[test]
fn design_example_is_canonical_with_a_full_archive_hash() {
    let design = include_str!("../../../docs/DESIGN.md");
    let example = design
        .split_once("### 4.2 Item file\n\n~~~markdown\n")
        .unwrap()
        .1
        .split_once("~~~")
        .unwrap()
        .0
        .replace("9f2c…", &"9f2c".repeat(16));
    let item = Item::parse(example.as_bytes()).unwrap();
    assert_eq!(item.validate(), []);
    assert_eq!(item.to_bytes(), example.as_bytes());
}

#[test]
fn basic_files_are_canonical_and_have_the_documented_own_progress() {
    use TodoState::*;
    let mut expected = BTreeMap::from([
        ("01M9SY6DNV", (Open, 1, 4, 1, 0, true, false)),
        ("01M9DEGG4Q", (Open, 2, 4, 0, 1, false, true)),
        ("01M7Q2QA2T", (Done, 4, 4, 0, 0, false, false)),
        ("01M8S1XAQ5", (Open, 1, 3, 1, 1, true, false)),
        ("01M8XTP8BS", (Cancelled, 0, 1, 0, 0, false, false)),
        ("01M9FFQXW3", (Open, 0, 1, 0, 0, false, false)),
    ]);
    let files = files("store-basic");
    assert_eq!(files.len(), 12);
    for (id, bytes) in files {
        let item = Item::parse(&bytes).unwrap();
        assert_eq!(item.id.to_string(), id);
        assert_eq!(item.to_bytes(), bytes, "{id}");
        assert_eq!(item.validate(), [], "{id}");
        assert_eq!(
            item.todo.map(|t| {
                let p = t.progress();
                (
                    t.derived_state(),
                    p.done,
                    p.total,
                    p.in_progress,
                    p.blocked,
                    t.is_active(),
                    t.is_blocked(),
                )
            }),
            expected.remove(&id[..10]),
            "{id}"
        );
    }
    assert!(expected.is_empty());
}

#[test]
fn damaged_files_have_exactly_the_documented_errors_and_stale_states() {
    let mut parsed = 0;
    let mut unreadable = 0;
    let mut stale = 0;
    for (id, bytes) in files("store-damaged") {
        let result = Item::parse(&bytes);
        match &id[..10] {
            "01M86CH475" => assert!(matches!(
                result,
                Err(FormatError::Toml { line: Some(4), .. })
            )),
            "01M86FYZEZ" => assert_eq!(result, Err(FormatError::Unterminated)),
            "01M86KCVBV" => {
                assert!(matches!(result, Err(FormatError::Field { key, .. }) if key == "position"))
            }
            prefix => {
                let mut item = result.unwrap();
                assert_eq!(item.to_bytes(), bytes, "{id}");
                if let Some(expected) = match prefix {
                    "01M88YXV21" => Some(TodoState::Done),
                    "01M892BPMG" => Some(TodoState::Open),
                    _ => None,
                } {
                    let problems = item.validate();
                    assert_eq!(problems.len(), 1);
                    assert_eq!(problems[0].key, "todo.state");
                    assert_eq!(item.todo.as_ref().unwrap().derived_state(), expected);
                    item.normalize();
                    assert_eq!(item.todo.as_ref().unwrap().state, expected);
                    assert_eq!(Item::parse(&item.to_bytes()).unwrap(), item);
                    stale += 1;
                }
                assert_eq!(item.validate(), [], "{id}");
                parsed += 1;
                continue;
            }
        }
        unreadable += 1;
    }
    assert_eq!((parsed, unreadable, stale), (10, 3, 2));
}

#[test]
fn file_resource_design_example_is_canonical_with_a_full_hash() {
    let example = include_str!("../../../docs/DESIGN.md")
        .split_once("the table has `file` where a link has `url`:\n\n~~~markdown\n")
        .unwrap()
        .1
        .split_once("~~~")
        .unwrap()
        .0
        .replace("9f2c…", &"9f2c".repeat(16));
    let item = Item::parse(example.as_bytes()).unwrap();
    assert_eq!(item.validate(), []);
    assert_eq!(item.to_bytes(), example.as_bytes());
    let resource = &item.resources[0];
    assert_eq!(resource.file, Some("9f2c".repeat(16).parse().unwrap()));
    assert_eq!(resource.url, "");
    assert!(item.needs_schema_2());
}

const FILE_HASH: &str = "9f2c9f2c9f2c9f2c9f2c9f2c9f2c9f2c9f2c9f2c9f2c9f2c9f2c9f2c9f2c9f2c";

fn with_resource(table: &str) -> String {
    format!(
        "+++\nid = \"01JF3Z8K4T9XQ2M7N5P6R8S0VW\"\nkind = \"note\"\ntitle = \"T\"\nposition = \"U\"\n\
         created = \"2026-12-14T09:30:00Z\"\nupdated = \"2026-12-14T09:40:00Z\"\n\n\
         [[resources]]\n{table}+++\n\nbody\n"
    )
}

fn problem_keys(item: &Item) -> Vec<String> {
    item.validate().into_iter().map(|p| p.key).collect()
}

#[test]
fn a_resource_with_url_and_file_parses_and_validate_names_file() {
    let text = with_resource(&format!(
        "id = \"r2k9vd\"\nurl = \"https://example.org/a\"\nfile = \"sha256:{FILE_HASH}\"\n"
    ));
    let item = Item::parse(text.as_bytes()).unwrap();
    assert_eq!(problem_keys(&item), ["resources[0].file"]);
    assert_eq!(item.validate()[0].message, "a resource is a link or a file");
    // The writer drops neither key, so nothing is lost silently.
    assert_eq!(item.to_bytes(), text.as_bytes());
}

#[test]
fn a_resource_with_neither_url_nor_file_is_a_format_error() {
    let text = with_resource("id = \"r2k9vd\"\ntitle = \"x\"\n");
    assert!(matches!(
        Item::parse(text.as_bytes()),
        Err(FormatError::Field { key, .. }) if key == "resources[0].url"
    ));
    // An empty `file` is no file either.
    let text = with_resource("id = \"r2k9vd\"\nfile = \"\"\n");
    assert!(matches!(
        Item::parse(text.as_bytes()),
        Err(FormatError::Field { key, .. }) if key == "resources[0].file"
    ));
}

#[test]
fn a_file_resource_with_an_archive_is_a_problem_naming_archive() {
    let text = with_resource(&format!(
        "id = \"r2k9vd\"\nfile = \"sha256:{FILE_HASH}\"\narchive = \"sha256:{FILE_HASH}\"\n\
         archived_at = \"2026-12-14T09:35:00Z\"\n"
    ));
    let item = Item::parse(text.as_bytes()).unwrap();
    assert_eq!(
        problem_keys(&item),
        ["resources[0].archive", "resources[0].archived_at"]
    );
    assert_eq!(item.to_bytes(), text.as_bytes());
}

#[test]
fn a_file_hash_must_be_sha256_and_64_lower_case_hex_digits() {
    for bad in [
        format!("md5:{}", &FILE_HASH[..32]),
        format!("sha256:{}", &FILE_HASH[..63]),
        format!("sha256:{FILE_HASH}0"),
        format!("sha256:{}", FILE_HASH.to_uppercase()),
        FILE_HASH.to_owned(),
        "sha256:".to_owned(),
    ] {
        let text = with_resource(&format!("id = \"r2k9vd\"\nfile = \"{bad}\"\n"));
        assert!(
            matches!(
                Item::parse(text.as_bytes()),
                Err(FormatError::Field { ref key, .. }) if key == "resources[0].file"
            ),
            "{bad}"
        );
    }
    let wrong_type = with_resource("id = \"r2k9vd\"\nfile = 7\n");
    assert!(matches!(
        Item::parse(wrong_type.as_bytes()),
        Err(FormatError::Field { key, .. }) if key == "resources[0].file"
    ));
}

#[test]
fn an_unknown_key_of_a_file_resource_survives_and_the_key_order_is_fixed() {
    let canonical = with_resource(&format!(
        "id = \"r2k9vd\"\nfile = \"sha256:{FILE_HASH}\"\ntitle = \"Slides.pptx\"\n\
         note = \"after the review\"\nzeta = [1, 2]\n"
    ));
    let shuffled = with_resource(&format!(
        "zeta = [1, 2]\nnote = \"after the review\"\ntitle = \"Slides.pptx\"\n\
         file = \"sha256:{FILE_HASH}\"\nid = \"r2k9vd\"\n"
    ));
    let item = Item::parse(shuffled.as_bytes()).unwrap();
    assert_eq!(item.validate(), []);
    assert!(item.resources[0].extra.contains_key("zeta"));
    assert_eq!(item.to_bytes(), canonical.as_bytes());
    assert_eq!(
        Item::parse(canonical.as_bytes()).unwrap().to_bytes(),
        canonical.as_bytes()
    );

    // Every key at once (an invalid resource, so that all of them are written).
    let all = with_resource(&format!(
        "id = \"r2k9vd\"\nurl = \"https://example.org/a\"\nfile = \"sha256:{FILE_HASH}\"\n\
         title = \"t\"\nnote = \"n\"\narchive = \"sha256:{FILE_HASH}\"\n\
         archived_at = \"2026-12-14T09:35:00Z\"\nzeta = 1\n"
    ));
    assert_eq!(
        Item::parse(all.as_bytes()).unwrap().to_bytes(),
        all.as_bytes()
    );
}

#[test]
fn a_link_is_written_with_url_only_and_a_file_with_file_only() {
    let text = format!(
        "+++\nid = \"01JF3Z8K4T9XQ2M7N5P6R8S0VW\"\nkind = \"note\"\ntitle = \"T\"\nposition = \"U\"\n\
         created = \"2026-12-14T09:30:00Z\"\nupdated = \"2026-12-14T09:40:00Z\"\n\n\
         [[resources]]\nid = \"r1aaaa\"\nurl = \"https://example.org/a\"\n\n\
         [[resources]]\nid = \"r2bbbb\"\nfile = \"sha256:{FILE_HASH}\"\ntitle = \"f\"\n+++\n\nbody\n"
    );
    let item = Item::parse(text.as_bytes()).unwrap();
    assert_eq!(item.validate(), []);
    assert_eq!(item.resources[0].file, None);
    assert_eq!(item.resources[1].url, "");
    assert_eq!(item.to_bytes(), text.as_bytes());
}
