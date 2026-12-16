//! The committed fixture stores (`tests/fixtures/`, `docs/DESIGN.md` §11) hold exactly the
//! files that `tests/fixtures/README.md` describes, and every path has a shape of §4.1.
//!
//! This test parses nothing: it looks at paths, at the hash of the blob and at line endings.
//! The work packages that implement the formats test the content.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use regex::Regex;
use sha2::{Digest, Sha256};

/// The shapes of §4.1, with a name for each. `.gitignore` is the only file that is not a doc
/// or a blob.
const SHAPES: &[(&str, &str)] = &[
    ("config", r"^noted\.toml$"),
    ("workflow", r"^workflows/[a-z0-9]+(?:-[a-z0-9]+)*\.toml$"),
    ("item", r"^items/[0-7][0-9A-HJKMNP-TV-Z]{25}\.md$"),
    (
        "events",
        r"^items/[0-7][0-9A-HJKMNP-TV-Z]{25}\.events\.jsonl$",
    ),
    (
        "blob",
        r"^blobs/(?P<aa>[0-9a-f]{2})/(?P<hash>[0-9a-f]{64})$",
    ),
    (
        "blob_meta",
        r"^blobs/(?P<aa>[0-9a-f]{2})/(?P<hash>[0-9a-f]{64})\.json$",
    ),
    ("gitignore", r"^\.gitignore$"),
];

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures")
}

/// Every file below `dir`, as a `/`-separated path relative to it, sorted.
fn files(dir: &Path) -> Vec<String> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
        for entry in fs::read_dir(dir).expect("a readable fixture directory") {
            let path = entry.expect("a directory entry").path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                let relative = path.strip_prefix(root).expect("a path below the root");
                let parts: Vec<_> = relative
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy())
                    .collect();
                out.push(parts.join("/"));
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.sort();
    out
}

/// Checks every path of a store against §4.1 and returns the number of files per shape.
fn check_store(name: &str) -> BTreeMap<&'static str, usize> {
    let dir = fixtures().join(name);
    let shapes: Vec<(&str, Regex)> = SHAPES
        .iter()
        .map(|(kind, re)| (*kind, Regex::new(re).expect("a valid regex")))
        .collect();
    let paths = files(&dir);
    let mut counts = BTreeMap::new();
    for path in &paths {
        assert!(
            !path.starts_with(".noted/"),
            "{name}/{path}: device state is not committed (see tests/fixtures/README.md)"
        );
        let matching: Vec<_> = shapes.iter().filter(|(_, re)| re.is_match(path)).collect();
        assert_eq!(
            matching.len(),
            1,
            "{name}/{path} has none of the shapes of §4.1"
        );
        let (kind, re) = matching[0];
        *counts.entry(*kind).or_insert(0) += 1;

        let bytes = fs::read(dir.join(path)).expect("a readable fixture file");
        if let Some(found) = re.captures(path).filter(|c| c.name("hash").is_some()) {
            assert_eq!(
                &found["hash"][..2],
                &found["aa"],
                "{name}/{path}: wrong directory"
            );
        }
        match *kind {
            "blob" => {
                let hex: String = Sha256::digest(&bytes)
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect();
                assert!(
                    path.ends_with(&hex),
                    "{name}/{path}: the bytes hash to {hex}"
                );
                assert!(
                    paths.contains(&format!("{path}.json")),
                    "{name}/{path}: no description"
                );
            }
            "events" => {
                let item = path.replace(".events.jsonl", ".md");
                assert!(
                    paths.contains(&item),
                    "{name}/{path}: no item file beside the log"
                );
            }
            "item" => assert!(
                bytes.starts_with(b"+++\n"),
                "{name}/{path}: no front matter"
            ),
            _ => {}
        }
        if *kind != "blob" {
            assert!(
                !bytes.contains(&b'\r'),
                "{name}/{path}: not LF line endings"
            );
            assert_eq!(
                bytes.last(),
                Some(&b'\n'),
                "{name}/{path}: no final newline"
            );
            assert!(
                std::str::from_utf8(&bytes).is_ok(),
                "{name}/{path}: not UTF-8"
            );
        }
    }
    counts
}

#[test]
fn store_basic_has_the_files_of_the_readme() {
    let counts = check_store("store-basic");
    let expected = BTreeMap::from([
        ("config", 1),
        ("workflow", 2),
        ("item", 12),
        ("events", 7),
        ("blob", 1),
        ("blob_meta", 1),
        ("gitignore", 1),
    ]);
    assert_eq!(counts, expected);
}

#[test]
fn store_damaged_has_the_files_of_the_readme() {
    let counts = check_store("store-damaged");
    let expected = BTreeMap::from([
        ("config", 1),
        ("workflow", 1),
        ("item", 13),
        ("events", 1),
        ("gitignore", 1),
    ]);
    assert_eq!(counts, expected);
}

#[test]
fn store_v12_has_the_files_of_the_readme() {
    let counts = check_store("store-v12");
    assert_eq!(
        counts,
        BTreeMap::from([("config", 1), ("workflow", 2), ("item", 9), ("events", 2)])
    );
    let root = fixtures().join("store-v12");
    for name in ["onboarding", "simple"] {
        assert!(root.join(format!("workflows/{name}.toml")).is_file());
    }
    for (id, has_log) in [
        ("01M8RQKRF80000000000000001", false), // N1
        ("01M8RQKSEG0000000000000002", true),  // T1
        ("01M8RQKTDR0000000000000003", false), // T2
        ("01M8RQKVD00000000000000004", true),  // T3
        ("01M8RQKWC80000000000000005", false), // T4
        ("01M8RQKXBG0000000000000006", false), // T5
        ("01M8RQKYAR0000000000000007", false), // T6
        ("01M8RQKZA00000000000000008", false), // T7
        ("01M8RQM0980000000000000009", false), // N2
    ] {
        assert!(root.join(format!("items/{id}.md")).is_file());
        assert_eq!(
            root.join(format!("items/{id}.events.jsonl")).is_file(),
            has_log
        );
    }
}

#[test]
fn the_fixture_directory_holds_only_the_three_stores() {
    let mut names: Vec<String> = fs::read_dir(fixtures())
        .expect("tests/fixtures exists")
        .map(|entry| {
            entry
                .expect("a directory entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            ".gitattributes",
            "README.md",
            "store-basic",
            "store-damaged",
            "store-v12"
        ]
    );
}
