//! Stored formats and their canonical bytes through the model and store entry points.

use noted_core::{
    DocKind, DocPath, Expect, FormatError, Hash, Item, ItemId, Store, StoreError, TodoState,
    Workflow,
    config::StoreConfig,
    events,
    item::ResourceKind,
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
    for n in [0, 4] {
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
            format!("the store has schema {n}; this version of noted supports schemas 1 to 3")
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

// --- repository resources (M12, D48 to D50; §4.2 "Repository resources") ---

fn repository(text: &str) -> Item {
    let item = Item::parse(text.as_bytes()).unwrap();
    assert_eq!(item.resources.len(), 1, "{text}");
    item
}

fn design_block(marker: &str) -> String {
    include_str!("../../../docs/DESIGN.md")
        .split_once(marker)
        .unwrap()
        .1
        .split_once("~~~")
        .unwrap()
        .0
        .to_owned()
}

#[test]
fn the_fourth_design_example_is_canonical_and_a_repository() {
    let marker = "The table has `git` where a link has `url`:\n\n~~~markdown\n";
    // The line that finds the block is unique, so that the test cannot read another block.
    assert_eq!(
        include_str!("../../../docs/DESIGN.md")
            .matches("The table has `git` where a link has `url`:")
            .count(),
        1
    );
    let example = design_block(marker);
    assert!(!example.contains('…'), "the block has nothing to replace");
    let item = Item::parse(example.as_bytes()).unwrap();
    assert_eq!(item.validate(), []);
    assert_eq!(item.to_bytes(), example.as_bytes());
    let resource = &item.resources[0];
    assert_eq!(
        resource.git.as_deref(),
        Some("git@example.org:team/noted_rs.git")
    );
    assert_eq!(resource.git_ref.as_deref(), Some("main"));
    assert_eq!(
        resource.git_pin.as_deref(),
        Some("4f0b6a5e2d1c93a87b6e5d4c3b2a190807f6e5d4")
    );
    assert_eq!(resource.url, "");
    assert_eq!(resource.file, None);
    assert_eq!(resource.kind(), ResourceKind::Repository);
    let parts = resource.repository().unwrap();
    assert_eq!(parts.address, "git@example.org:team/noted_rs.git");
    assert_eq!(parts.git_ref, Some("main"));
    assert_eq!(parts.pin, Some("4f0b6a5e2d1c93a87b6e5d4c3b2a190807f6e5d4"));
    assert!(item.needs_schema_3());
    assert!(!item.needs_schema_2());
}

#[test]
fn kind_is_file_then_repository_then_link_and_repository_is_some_only_with_git() {
    let link =
        Item::parse(with_resource("id = \"r1aaaa\"\nurl = \"https://example.org/a\"\n").as_bytes())
            .unwrap();
    assert_eq!(link.resources[0].kind(), ResourceKind::Link);
    assert!(link.resources[0].repository().is_none());
    let file = Item::parse(
        with_resource(&format!("id = \"r1aaaa\"\nfile = \"sha256:{FILE_HASH}\"\n")).as_bytes(),
    )
    .unwrap();
    assert_eq!(file.resources[0].kind(), ResourceKind::File);
    assert!(file.resources[0].repository().is_none());
    let repo = repository(&with_resource("id = \"r1aaaa\"\ngit = \"x\"\n"));
    assert_eq!(repo.resources[0].kind(), ResourceKind::Repository);
    assert_eq!(repo.resources[0].repository().unwrap().git_ref, None);
    assert_eq!(repo.resources[0].repository().unwrap().pin, None);

    // More than one kind (an invalid resource): `file` decides, then `git`.
    let both = repository(&with_resource(&format!(
        "id = \"r1aaaa\"\nurl = \"https://example.org/a\"\nfile = \"sha256:{FILE_HASH}\"\ngit = \"x\"\n"
    )));
    assert_eq!(both.resources[0].kind(), ResourceKind::File);
    let git_and_url = repository(&with_resource(
        "id = \"r1aaaa\"\nurl = \"https://example.org/a\"\ngit = \"x\"\n",
    ));
    assert_eq!(git_and_url.resources[0].kind(), ResourceKind::Repository);
}

#[test]
fn needs_schema_3_is_false_for_a_link_a_file_and_text_that_says_git() {
    let mut cases = vec![
        with_resource("id = \"r1aaaa\"\nurl = \"https://example.org/a\"\n"),
        with_resource(&format!("id = \"r1aaaa\"\nfile = \"sha256:{FILE_HASH}\"\n")),
        with_resource(
            "id = \"r1aaaa\"\nurl = \"https://github.com/example/noted_rs\"\n\
             title = \"git = 'x'\"\nnote = \"git_ref = 'main'\"\n",
        ),
        with_resource("id = \"r1aaaa\"\nurl = \"https://example.org/a\"\ngit_ref = \"x\"\n"),
        with_resource("id = \"r1aaaa\"\nurl = \"https://example.org/a\"\ngit_pin = \"x\"\n"),
        with_resource(
            "id = \"r1aaaa\"\nurl = \"https://example.org/a\"\ngit_ref = 7\ngit_pin = [1]\n",
        ),
    ];
    let mut titled = with_resource("id = \"r1aaaa\"\nurl = \"https://example.org/a\"\n");
    titled = titled.replace("title = \"T\"", "title = \"git, github and digital\"");
    titled = titled.replace(
        "\nbody\n",
        "\ngit = \"git@example.org:a/b.git\"\nhttps://github.com/a/b\n",
    );
    cases.push(titled);
    for text in cases {
        let item = Item::parse(text.as_bytes()).unwrap();
        assert!(!item.needs_schema_3(), "{text}");
        assert_eq!(item.validate(), [], "{text}");
    }
}

#[test]
fn two_of_url_file_and_git_are_one_problem_naming_git_and_nothing_else_is() {
    let message = "a resource is a link, a file or a repository";
    for table in [
        "id = \"r1aaaa\"\nurl = \"https://example.org/a\"\ngit = \"x\"\n".to_owned(),
        format!("id = \"r1aaaa\"\nfile = \"sha256:{FILE_HASH}\"\ngit = \"x\"\n"),
        format!(
            "id = \"r1aaaa\"\nurl = \"https://example.org/a\"\nfile = \"sha256:{FILE_HASH}\"\ngit = \"x\"\n"
        ),
    ] {
        let text = with_resource(&table);
        let item = Item::parse(text.as_bytes()).unwrap();
        assert_eq!(problem_keys(&item), ["resources[0].git"], "{table}");
        assert_eq!(item.validate()[0].message, message);
        // The writer keeps every key, so that nothing is dropped silently.
        assert_eq!(item.to_bytes(), text.as_bytes());
    }

    // `archive` and `archived_at` on a repository: the only other problem.
    let text = with_resource(&format!(
        "id = \"r1aaaa\"\ngit = \"x\"\narchive = \"sha256:{FILE_HASH}\"\n\
         archived_at = \"2026-12-14T09:35:00Z\"\n"
    ));
    let item = Item::parse(text.as_bytes()).unwrap();
    assert_eq!(
        problem_keys(&item),
        ["resources[0].archive", "resources[0].archived_at"]
    );
    assert_eq!(item.to_bytes(), text.as_bytes());

    // Nothing of a repository is checked: not its address, branch or pin, and not their length.
    for table in [
        "id = \"r1aaaa\"\ngit = \"\"\n",
        "id = \"r1aaaa\"\ngit = \"--upload-pack=touch /tmp/x\"\n",
        "id = \"r1aaaa\"\ngit = \"file:///etc\"\ngit_ref = \"-x\"\ngit_pin = \"NOT HEX\"\n",
        "id = \"r1aaaa\"\ngit = \"ext::sh -c id\"\ngit_ref = \"\"\ngit_pin = \"\"\n",
    ] {
        let text = with_resource(table);
        let item = repository(&text);
        assert_eq!(item.validate(), [], "{table}");
        assert!(item.needs_schema_3(), "{table}");
        assert_eq!(item.to_bytes(), text.as_bytes(), "{table}");
    }
}

#[test]
fn a_link_with_git_ref_and_no_git_parses_validates_and_keeps_both_keys() {
    // `git_pin` before `git_ref` is where the writer puts unknown keys (key order).
    let text = with_resource(
        "id = \"r1aaaa\"\nurl = \"https://example.org/a\"\ntitle = \"t\"\n\
         git_pin = \"abc\"\ngit_ref = \"x\"\n",
    );
    let item = repository(&text);
    assert_eq!(item.validate(), []);
    assert!(!item.needs_schema_3());
    assert!(!item.needs_schema_2());
    let resource = &item.resources[0];
    assert_eq!(resource.kind(), ResourceKind::Link);
    assert_eq!(
        (
            resource.git.as_ref(),
            resource.git_ref.as_ref(),
            resource.git_pin.as_ref()
        ),
        (None, None, None)
    );
    assert!(resource.extra.contains_key("git_ref") && resource.extra.contains_key("git_pin"));
    assert_eq!(item.to_bytes(), text.as_bytes());

    // In another order, or of another type, both keys are still kept.
    let shuffled = with_resource(
        "git_ref = 7\nid = \"r1aaaa\"\ngit_pin = [1, 2]\nurl = \"https://example.org/a\"\n",
    );
    let item = repository(&shuffled);
    assert_eq!(item.validate(), []);
    assert!(!item.needs_schema_3());
    let written = String::from_utf8(item.to_bytes()).unwrap();
    assert!(written.contains("git_ref = 7\n"), "{written}");
    assert!(written.contains("git_pin = [1, 2]\n"), "{written}");
    assert_eq!(Item::parse(written.as_bytes()).unwrap(), item);

    // The same on a file resource.
    let file = with_resource(&format!(
        "id = \"r1aaaa\"\nfile = \"sha256:{FILE_HASH}\"\ngit_ref = \"x\"\n"
    ));
    let item = repository(&file);
    assert_eq!(item.validate(), []);
    assert!(!item.needs_schema_3());
    assert_eq!(item.to_bytes(), file.as_bytes());
}

#[test]
fn a_git_key_that_is_not_a_string_is_unreadable_when_the_resource_has_git() {
    for (table, key) in [
        ("id = \"r1aaaa\"\ngit = 7\n", "resources[0].git"),
        ("id = \"r1aaaa\"\ngit = [\"x\"]\n", "resources[0].git"),
        (
            "id = \"r1aaaa\"\nurl = \"https://example.org/a\"\ngit = true\n",
            "resources[0].git",
        ),
        (
            "id = \"r1aaaa\"\ngit = \"x\"\ngit_ref = 7\n",
            "resources[0].git_ref",
        ),
        (
            "id = \"r1aaaa\"\ngit = \"x\"\ngit_pin = { a = 1 }\n",
            "resources[0].git_pin",
        ),
    ] {
        let text = with_resource(table);
        assert!(
            matches!(
                Item::parse(text.as_bytes()),
                Err(FormatError::Field { key: ref k, .. }) if k == key
            ),
            "{table}"
        );
    }
    // None of the three keys: still a format error, as for a link without `url`.
    let text = with_resource("id = \"r1aaaa\"\ntitle = \"x\"\ngit_ref = \"x\"\n");
    assert!(matches!(
        Item::parse(text.as_bytes()),
        Err(FormatError::Field { key, .. }) if key == "resources[0].url"
    ));
}

#[test]
fn the_keys_of_a_repository_are_written_after_file_and_before_title() {
    let canonical = with_resource(
        "id = \"r4m7qa\"\ngit = \"git@example.org:team/noted_rs.git\"\ngit_ref = \"main\"\n\
         git_pin = \"4f0b6a5e2d1c93a87b6e5d4c3b2a190807f6e5d4\"\ntitle = \"noted source\"\n\
         note = \"n\"\nzeta = [1, 2]\n",
    );
    let shuffled = with_resource(
        "zeta = [1, 2]\nnote = \"n\"\ntitle = \"noted source\"\n\
         git_pin = \"4f0b6a5e2d1c93a87b6e5d4c3b2a190807f6e5d4\"\ngit_ref = \"main\"\n\
         git = \"git@example.org:team/noted_rs.git\"\nid = \"r4m7qa\"\n",
    );
    let item = repository(&shuffled);
    assert_eq!(item.validate(), []);
    assert_eq!(item.to_bytes(), canonical.as_bytes());
    assert_eq!(repository(&canonical).to_bytes(), canonical.as_bytes());

    // Every key at once (an invalid resource, so that all of them are written): `url` first.
    let all = with_resource(&format!(
        "id = \"r2k9vd\"\nurl = \"https://example.org/a\"\nfile = \"sha256:{FILE_HASH}\"\n\
         git = \"x\"\ngit_ref = \"y\"\ngit_pin = \"z\"\ntitle = \"t\"\nnote = \"n\"\n\
         archive = \"sha256:{FILE_HASH}\"\narchived_at = \"2026-12-14T09:35:00Z\"\nzeta = 1\n"
    ));
    assert_eq!(repository(&all).to_bytes(), all.as_bytes());

    // `url` is not written for a repository, whatever the model holds in it... when it is empty.
    let mut item = repository(&canonical);
    item.resources[0].url = String::new();
    assert!(!String::from_utf8(item.to_bytes()).unwrap().contains("url"));
}

#[test]
fn an_unknown_key_beside_git_survives_read_and_write() {
    let text = with_resource(
        "id = \"r4m7qa\"\ngit = \"git@example.org:team/noted_rs.git\"\ntitle = \"noted source\"\n\
         git_path = \"docs\"\ngit_web = \"https://example.org/x\"\n",
    );
    let item = repository(&text);
    assert_eq!(item.validate(), []);
    assert_eq!(
        item.resources[0]
            .extra
            .get("git_web")
            .and_then(|v| v.as_str()),
        Some("https://example.org/x")
    );
    assert!(item.resources[0].extra.contains_key("git_path"));
    assert_eq!(item.to_bytes(), text.as_bytes());
    // The model knows three keys only: no field for a web address.
    assert_eq!(item.resources[0].git_ref, None);
}

#[test]
fn a_quoted_key_and_an_inline_table_are_the_same_repository_in_canonical_bytes() {
    let canonical = repository(&with_resource(
        "id = \"r4m7qa\"\ngit = \"git@example.org:team/noted_rs.git\"\ngit_ref = \"main\"\n",
    ))
    .to_bytes();
    let quoted = with_resource(
        "id = \"r4m7qa\"\n\"git\" = \"git@example.org:team/noted_rs.git\"\n'git_ref' = \"main\"\n",
    );
    let item = repository(&quoted);
    assert!(item.needs_schema_3());
    assert_eq!(item.to_bytes(), canonical);

    let inline = "+++\nid = \"01JF3Z8K4T9XQ2M7N5P6R8S0VW\"\nkind = \"note\"\ntitle = \"T\"\nposition = \"U\"\n\
         created = \"2026-12-14T09:30:00Z\"\nupdated = \"2026-12-14T09:40:00Z\"\n\
         resources = [{ id = \"r4m7qa\", git = \"git@example.org:team/noted_rs.git\", git_ref = \"main\" }]\n\
         +++\n\nbody\n";
    let item = Item::parse(inline.as_bytes()).unwrap();
    assert!(item.needs_schema_3());
    assert_eq!(item.to_bytes(), canonical);

    let escaped = with_resource(
        "id = \"r4m7qa\"\n\"g\\u0069t\" = \"git@example.org:team/noted_rs.git\"\ngit_ref = \"main\"\n",
    );
    let item = repository(&escaped);
    assert!(item.needs_schema_3());
    assert_eq!(item.to_bytes(), canonical);
}

#[test]
fn a_stored_address_that_fails_its_check_is_written_back_byte_for_byte() {
    for address in [
        "--upload-pack=touch /tmp/pwned",
        "-oProxyCommand=id",
        "file:///etc",
        "ext::sh -c id",
        "git://example.org/a.git",
        "https://user:secret@example.org/a.git",
        "a b\\tc\\u0007",
        "",
    ] {
        let text = with_resource(&format!(
            "id = \"r4m7qa\"\ngit = \"{address}\"\ngit_ref = \"--x\"\ngit_pin = \"zz\"\n"
        ));
        let item = repository(&text);
        assert_eq!(item.validate(), [], "{address}");
        assert!(item.needs_schema_3(), "{address}");
        assert_eq!(item.to_bytes(), text.as_bytes(), "{address}");
        let stored = item.resources[0].git.clone().unwrap();
        assert_eq!(item.resources[0].repository().unwrap().address, stored);
        // Reading again from what was written changes nothing.
        assert_eq!(Item::parse(&item.to_bytes()).unwrap(), item);
    }
}

#[test]
fn hostile_repository_values_are_read_and_written_without_a_panic() {
    // A very long value is as long as it was; the document bound is the store's, not the reader's.
    let long = "g".repeat(200_000);
    let text = with_resource(&format!(
        "id = \"r4m7qa\"\ngit = \"{long}\"\ngit_ref = \"{long}\"\n"
    ));
    let item = repository(&text);
    assert_eq!(item.resources[0].git.as_deref(), Some(long.as_str()));
    assert_eq!(item.to_bytes(), text.as_bytes());

    // Control characters, an embedded NUL and non-ASCII text are text.
    let odd = Item::parse(
        with_resource("id = \"r4m7qa\"\ngit = \"a\\u0000b\\u202e\\u00e9\\n\\r\\t\"\n").as_bytes(),
    )
    .unwrap();
    let again = Item::parse(&odd.to_bytes()).unwrap();
    assert_eq!(again, odd);
    assert_eq!(
        again.resources[0].git.as_deref(),
        Some("a\0b\u{202e}é\n\r\t")
    );

    // A file with CRLF line ends reads the same resource, and the writer writes LF.
    let crlf = with_resource(
        "id = \"r4m7qa\"\ngit = \"git@example.org:team/noted_rs.git\"\ngit_ref = \"main\"\n",
    )
    .replace('\n', "\r\n");
    let item = Item::parse(crlf.as_bytes()).unwrap();
    assert_eq!(
        item.resources[0].git.as_deref(),
        Some("git@example.org:team/noted_rs.git")
    );
    assert_eq!(item.resources[0].git_ref.as_deref(), Some("main"));
    assert!(item.needs_schema_3());
    // The body keeps its line ends as it always did; the resource is the same one.
    let lf = repository(&with_resource(
        "id = \"r4m7qa\"\ngit = \"git@example.org:team/noted_rs.git\"\ngit_ref = \"main\"\n",
    ));
    assert_eq!(item.resources, lf.resources);

    // A repository without an id is as unreadable as any resource without one.
    assert!(Item::parse(with_resource("git = \"x\"\n").as_bytes()).is_err());
}
