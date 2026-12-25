//! `noted doctor` and the schema levels of D50 (WP-171, DESIGN.md §11 "Schema levels").

use serde_json::Value;
use std::{fs, path::Path, process::Command};

// The classifier's test-only stand-in for a key of level 3 (`store::required_schema`, debug builds).
const HOOKED: &str = "name = 'Hooked'\n[[stages]]\nname = 'Done'\n# noted-test-hook: level 3\n";
const TWO: &str = "name = 'Two'\n[[stages]]\nname = 'Done'\nneeds = []\n";

fn fixture(name: &str) -> tempfile::TempDir {
    fn copy(src: &Path, dst: &Path) {
        for entry in fs::read_dir(src).unwrap() {
            let entry = entry.unwrap();
            let dest = dst.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                fs::create_dir(&dest).unwrap();
                copy(&entry.path(), &dest);
            } else {
                fs::copy(entry.path(), dest).unwrap();
            }
        }
    }
    let dir = tempfile::tempdir().unwrap();
    copy(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures")
            .join(name),
        dir.path(),
    );
    dir
}

fn run(dir: &Path, args: &[&str]) -> (i32, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_noted"))
        .current_dir(dir)
        .env_remove("NOTED_STORE")
        .env("HOME", dir)
        .env("XDG_CONFIG_HOME", dir.join("config"))
        .args(args)
        .output()
        .unwrap();
    (
        out.status.code().unwrap(),
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

fn findings(dir: &Path, args: &[&str]) -> Vec<String> {
    let (_, out, _) = run(dir, args);
    let mut found: Vec<String> = serde_json::from_str::<Value>(&out)
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect();
    found.sort();
    found
}

fn marker(dir: &Path) -> String {
    fs::read_to_string(dir.join("noted.toml")).unwrap()
}

#[test]
fn doctor_prints_schema_three_for_a_store_at_three_and_finds_nothing_about_the_schema() {
    // store-v12 carries four findings of its own (the stages of one todo); they are the same
    // under schema 2 and under schema 3, and none of them names the schema.
    let two = fixture("store-v12");
    let wanted = findings(two.path(), &["doctor", "--json"]);
    assert_eq!(wanted.len(), 4, "{wanted:?}");
    let (code, out, _) = run(two.path(), &["doctor"]);
    assert_eq!(code, 1);
    assert!(out.starts_with("schema 2: this store needs noted 1.2 or later\n"));

    let three = fixture("store-v12");
    let text = marker(three.path());
    fs::write(
        three.path().join("noted.toml"),
        text.replace("schema = 2", "schema = 3"),
    )
    .unwrap();
    let (code, out, err) = run(three.path(), &["doctor"]);
    assert_eq!(code, 1, "{out}\n{err}");
    assert!(
        out.starts_with("schema 3: this store needs a version of noted that has repositories\n"),
        "{out}"
    );
    assert!(!out.contains("needs schema"), "{out}");
    assert_eq!(findings(three.path(), &["doctor", "--json"]), wanted);
    assert_eq!(
        findings(three.path(), &["doctor", "--fix", "--json"]),
        wanted
    );
    assert_eq!(
        marker(three.path()),
        text.replace("schema = 2", "schema = 3")
    );
}

#[test]
fn doctor_names_a_level_three_doc_and_fix_raises_to_the_highest_level() {
    for (docs, finding_lines, schema) in [
        (
            vec![("two", TWO)],
            vec!["workflows/two.toml needs schema 2 and noted.toml says 1"],
            2,
        ),
        (
            vec![("hooked", HOOKED)],
            vec!["workflows/hooked.toml needs schema 3 and noted.toml says 1"],
            3,
        ),
        (
            vec![("two", TWO), ("hooked", HOOKED)],
            vec![
                "workflows/hooked.toml needs schema 3 and noted.toml says 1",
                "workflows/two.toml needs schema 2 and noted.toml says 1",
            ],
            3,
        ),
    ] {
        let dir = fixture("store-basic");
        let d = dir.path();
        let original = marker(d);
        for (slug, text) in &docs {
            fs::write(d.join(format!("workflows/{slug}.toml")), text).unwrap();
        }
        let (code, out, _) = run(d, &["doctor"]);
        assert_eq!(code, 1);
        let mut lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines.remove(0), "schema 1");
        lines.sort();
        assert_eq!(lines, finding_lines, "{out}");
        assert_eq!(marker(d), original, "doctor alone writes nothing");

        let mut wanted: Vec<String> = finding_lines.iter().map(|s| s.to_string()).collect();
        wanted.sort();
        assert_eq!(findings(d, &["doctor", "--fix", "--json"]), wanted);
        assert_eq!(
            marker(d),
            original.replace("schema = 1", &format!("schema = {schema}"))
        );
        assert_eq!(findings(d, &["doctor", "--json"]), Vec::<String>::new());
    }
}

#[test]
fn doctor_fix_raises_a_schema_two_store_to_three_and_only_the_marker() {
    let dir = fixture("store-v12");
    let d = dir.path();
    let original = marker(d);
    let before = findings(d, &["doctor", "--json"]);
    fs::write(d.join("workflows/hooked.toml"), HOOKED).unwrap();
    let found = findings(d, &["doctor", "--json"]);
    assert_eq!(found.len(), before.len() + 1, "{found:?}");
    assert!(
        found.contains(&"workflows/hooked.toml needs schema 3 and noted.toml says 2".to_string())
    );
    assert_eq!(findings(d, &["doctor", "--fix", "--json"]), found);
    assert_eq!(marker(d), original.replace("schema = 2", "schema = 3"));
    assert_eq!(findings(d, &["doctor", "--json"]), before);
    assert_eq!(
        fs::read_to_string(d.join("workflows/hooked.toml")).unwrap(),
        HOOKED
    );
}
