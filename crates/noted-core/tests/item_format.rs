//! Item-level expectations of `tests/fixtures/README.md`; no store or index is opened.

use noted_core::{FormatError, Item, TodoState};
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
