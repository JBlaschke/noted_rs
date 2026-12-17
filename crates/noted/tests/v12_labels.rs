//! The v1.2 label and board commands, through the binary.

use assert_cmd::Command;
use noted_core::{DocPath, Store};
use serde_json::{Value, json};
use std::{collections::BTreeSet, fs, path::Path};

const T1: &str = "01M8RQKSEG0000000000000002";
const T2: &str = "01M8RQKTDR0000000000000003";
const T3: &str = "01M8RQKVD00000000000000004";
const T4: &str = "01M8RQKWC80000000000000005";
const T5: &str = "01M8RQKXBG0000000000000006";
const T6: &str = "01M8RQKYAR0000000000000007";
const T7: &str = "01M8RQKZA00000000000000008";

fn fixture(name: &str) -> tempfile::TempDir {
    fn copy(src: &Path, dst: &Path) {
        for file in fs::read_dir(src).unwrap() {
            let file = file.unwrap();
            let dest = dst.join(file.file_name());
            if file.file_type().unwrap().is_dir() {
                fs::create_dir(&dest).unwrap();
                copy(&file.path(), &dest);
            } else {
                fs::copy(file.path(), dest).unwrap();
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

fn command(dir: &Path, args: &[&str]) -> std::process::Command {
    let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_noted"));
    cmd.current_dir(dir)
        .env_remove("NOTED_STORE")
        .env("NOTED_CONFIG", dir.join("user.toml"))
        .args(args);
    cmd
}

fn ok(dir: &Path, args: &[&str]) -> String {
    String::from_utf8(
        Command::from_std(command(dir, args))
            .assert()
            .success()
            .get_output()
            .stdout
            .clone(),
    )
    .unwrap()
}

fn listing(dir: &Path, args: &[&str]) -> Value {
    serde_json::from_str(&ok(dir, args)).unwrap()
}

const TABLES: &str = r##"[board]
columns = ["todo", "doing", "blocked", "done"]

[labels.blocked]
color = "#d73a4a"
description = "Waits for something outside"

[labels.doing]
color = "#fbca04"
description = "In progress"

[labels.done]
color = "#0e8a16"
description = "Finished"

[labels.todo]
color = "#c5def5"
description = "Not started"
"##;

#[test]
fn init_writes_the_canonical_marker_in_the_resolved_directory() {
    let dir = tempfile::tempdir().unwrap();
    let original = Store::init(dir.path(), "original").unwrap();
    ok(
        dir.path(),
        &["init", "created", "--name", "Johannes' notes"],
    );
    assert_eq!(original.config().unwrap().schema, 1);
    let created = dir.path().join("created");
    let id = Store::open(&created).unwrap().config().unwrap().id;
    assert_eq!(fs::read(created.join("noted.toml")).unwrap(), format!("schema = 2\nid = \"{id}\"\nname = \"Johannes' notes\"\n\n[todo]\ndefault_workflow = \"simple\"\n\n[archive]\nmax_bytes = 52428800\ncommand = []\n\n{TABLES}").as_bytes());
}

#[test]
fn board_init_places_five_todos_once() {
    let dir = fixture("store-basic");
    let d = dir.path();
    let store = Store::open(d).unwrap();
    let before = store.preview_snapshot().unwrap();
    assert_eq!(ok(d, &["board", "init"]), "5 todos sorted in\n");
    let marker = fs::read_to_string(d.join("noted.toml")).unwrap();
    assert_eq!(&marker[marker.find("[board]").unwrap()..], TABLES);
    let mut expected = BTreeSet::from([DocPath::config()]);
    for id in [
        "01M7Q2QA2TPJ05ZW666J0EXH48",
        "01M8S1XAQ5Y1WSVDHG0MDZ67K9",
        "01M9DEGG4QG0EKP3YK12384400",
        "01M9FFQXW3BXVFA0N05TY65W3N",
        "01M9SY6DNVZS8JAG15ZS5YMNRZ",
    ] {
        let id = id.parse().unwrap();
        expected.extend([DocPath::item(&id), DocPath::events(&id)]);
    }
    let after = store.preview_snapshot().unwrap();
    assert_eq!(after.head - before.head, 11);
    let writes = store.changes_since(before.head, 11).unwrap();
    assert_eq!(
        writes
            .changes
            .into_iter()
            .map(|c| c.path)
            .collect::<BTreeSet<_>>(),
        expected
    );
    let board = listing(d, &["board", "--json"]);
    assert_eq!(
        board["columns"][4]["closed"],
        json!(["01M7Q2QA2TPJ05ZW666J0EXH48"])
    );
    assert_eq!(
        board["columns"][0]["closed"],
        json!(["01M8XTP8BSYMGJHS4EQ884F7XP"])
    );
    let journal = fs::read(d.join(".noted/changes.jsonl")).unwrap();
    assert_eq!(ok(d, &["board", "init"]), "0 todos sorted in\n");
    assert_eq!(after, store.preview_snapshot().unwrap());
    assert_eq!(journal, fs::read(d.join(".noted/changes.jsonl")).unwrap());
}

#[test]
fn board_lists_both_halves_and_moves_open_and_closed_cards() {
    let dir = fixture("store-v12");
    let d = dir.path();
    let board = || listing(d, &["board", "--json"]);
    assert_eq!(
        board(),
        json!({"columns":[
        {"label":null,"open":[T5],"closed":[]},{"label":"todo","open":[T2],"closed":[T7]},
        {"label":"doing","open":[T1,T3],"closed":[]},{"label":"blocked","open":[T4],"closed":[]},
        {"label":"done","open":[],"closed":[T6]}]})
    );
    let text = ok(d, &["board"]);
    let todo = text
        .split_once("todo (1)\n")
        .unwrap()
        .1
        .split_once("doing (2)")
        .unwrap()
        .0;
    assert!(todo.contains("  Closed (1)\n    01M8RQKZA0  Order a replacement PSU  cancelled\n"));
    assert!(text.ends_with(
        "done (0)\n  Closed (1)\n    01M8RQKYAR  Retire the old scratch file system  done\n"
    ));
    ok(d, &["board", "mv", T5, "doing", "--before", T3]);
    assert_eq!(board()["columns"][2]["open"], json!([T1, T5, T3]));
    ok(d, &["board", "mv", T5, "doing", "--after", T3]);
    assert_eq!(board()["columns"][2]["open"], json!([T1, T3, T5]));
    ok(d, &["board", "mv", T7, "--unsorted", "--before", "missing"]);
    assert_eq!(board()["columns"][0]["closed"], json!([T7]));
    ok(d, &["board", "columns", "hardware", "doing"]);
    assert_eq!(ok(d, &["board", "columns"]), "hardware\ndoing\n");
}

#[test]
fn moving_above_minimum_rank_names_the_smaller_card_and_writes_nothing() {
    let dir = fixture("store-v12");
    let d = dir.path();
    let first = d.join(format!("items/{T1}.md"));
    fs::write(
        &first,
        fs::read_to_string(&first)
            .unwrap()
            .replace("rank = \"U\"", "rank = \"0\""),
    )
    .unwrap();
    let store = Store::open(d).unwrap();
    let before = store.preview_snapshot().unwrap();
    Command::from_std(command(d, &["board", "mv", T5, "doing", "--top"]))
        .assert()
        .code(1)
        .stderr(format!(
            "noted: error: no place above {T1}; move {T1} further down first\n"
        ));
    assert_eq!(before, store.preview_snapshot().unwrap());
}

#[test]
fn labels_preserve_definition_fields_counts_and_legacy_tags() {
    let dir = fixture("store-v12");
    let d = dir.path();
    ok(d, &["label", "define", "fresh", "--color", "#AABBCC"]);
    ok(d, &["label", "define", "fresh", "--description", "Example"]);
    ok(d, &["label", "add", T5, "fresh", "scratch"]);
    ok(d, &["label", "remove", T5, "scratch"]);
    let labels = listing(d, &["label", "ls", "--json"]);
    let names: Vec<_> = labels
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "blocked", "doing", "done", "fresh", "hardware", "hpc", "reading", "todo"
        ]
    );
    assert_eq!(
        labels[3],
        json!({"name":"fresh","color":"#aabbcc","description":"Example","items":1,"todos":1,"column":false})
    );
    assert!(labels[4]["color"].is_null() && labels[4]["description"].is_null());
    assert!(ok(d, &["label", "ls"]).contains("doing\t#fbca04\t2\t2\tcolumn\tIn progress"));
    ok(d, &["label", "define", "fresh", "--color", "none"]);
    assert!(listing(d, &["label", "ls", "--json"])[3]["color"].is_null());
    assert_eq!(
        ok(d, &["label", "rename", "fresh", "renamed"]),
        "1 items changed\n"
    );
    let rows = listing(d, &["todo", "ls", "--tag", "renamed", "--json"]);
    assert_eq!(rows[0]["id"], T5);
    assert!(
        rows[0]["tags"]
            .as_array()
            .unwrap()
            .contains(&json!("renamed"))
    );
    assert!(
        fs::read_to_string(d.join(format!("items/{T5}.md")))
            .unwrap()
            .contains("tags = [\"renamed\"]")
    );
    Command::from_std(command(d, &["label", "rename", "renamed", "done"]))
        .assert()
        .code(1)
        .stderr("noted: error: label done exists\n");
    assert_eq!(ok(d, &["label", "delete", "renamed"]), "1 items changed\n");
    assert_eq!(
        listing(d, &["todo", "ls", "--label", "renamed", "--json"]),
        json!([])
    );
}

#[cfg(unix)]
mod concurrent {
    use super::*;
    use noted_core::{Expect, Index, ops};
    use std::{
        io::Write,
        process::{Output, Stdio},
        sync::mpsc,
        time::Duration,
    };

    // The CLI reads its actor after observing the versions and before handing them to
    // the op. A FIFO for the device config lets a second writer use exactly that window.
    fn during_actor_read(dir: &Path, args: &[&str], other_write: impl FnOnce()) -> Output {
        let fifo = dir.join(".noted/local.toml");
        assert!(
            std::process::Command::new("mkfifo")
                .arg(&fifo)
                .status()
                .unwrap()
                .success()
        );
        let mut child = command(dir, args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let (tx, rx) = mpsc::channel();
        let path = fifo.clone();
        std::thread::spawn(move || {
            let _ = tx.send(fs::OpenOptions::new().write(true).open(path));
        });
        let Ok(writer) = rx.recv_timeout(Duration::from_secs(10)) else {
            let _ = child.kill();
            panic!(
                "command did not reach the actor read: {:?}",
                child.wait_with_output()
            );
        };
        let mut writer = writer.unwrap();
        fs::remove_file(fifo).unwrap();
        other_write();
        writer.write_all(b"device = \"test\"\n").unwrap();
        drop(writer);
        child.wait_with_output().unwrap()
    }

    fn stale(args: &[&str], path: DocPath) {
        let dir = fixture("store-v12");
        let store = Store::open(dir.path()).unwrap();
        let mut concurrent_state = None;
        let output = during_actor_read(dir.path(), args, || {
            if let Some(id) = path.item_id() {
                let (_, hash) = ops::load_item(&store, &id).unwrap();
                ops::set_labels(
                    &store,
                    &id,
                    &["another".into()],
                    &[],
                    Expect::Hash(hash),
                    "other",
                )
                .unwrap();
            } else {
                let (_, hash) = ops::load_config(&store).unwrap();
                ops::define_label(
                    &store,
                    "another",
                    Default::default(),
                    Expect::Hash(hash),
                    "other",
                )
                .unwrap();
            }
            concurrent_state = Some(store.preview_snapshot().unwrap());
        });
        assert_eq!(output.status.code(), Some(1));
        assert_eq!(
            String::from_utf8(output.stderr).unwrap(),
            format!("noted: error: {path} was changed in the meantime\n")
        );
        assert_eq!(store.preview_snapshot().unwrap(), concurrent_state.unwrap());
    }

    #[test]
    fn set_labels_uses_the_observed_item() {
        for action in ["add", "remove"] {
            stale(
                &["label", action, T5, "new"],
                DocPath::item(&T5.parse().unwrap()),
            );
        }
    }
    #[test]
    fn define_label_uses_the_observed_marker() {
        stale(&["label", "define", "new"], DocPath::config());
    }
    #[test]
    fn rename_label_uses_the_observed_marker() {
        stale(&["label", "rename", "hpc", "cluster"], DocPath::config());
    }
    #[test]
    fn delete_label_uses_the_observed_marker() {
        stale(&["label", "delete", "hpc"], DocPath::config());
    }
    #[test]
    fn board_init_uses_the_observed_marker() {
        stale(&["board", "init"], DocPath::config());
    }
    #[test]
    fn finishing_init_uses_the_new_handles_schema_one_marker() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join(".noted")).unwrap();
        let output = during_actor_read(dir.path(), &["init"], || {
            let store = Store::open(dir.path()).unwrap();
            let (cfg, hash) = ops::load_config(&store).unwrap();
            assert_eq!(cfg.schema, 1);
            ops::define_label(
                &store,
                "concurrent",
                Default::default(),
                Expect::Hash(hash),
                "other",
            )
            .unwrap();
        });
        assert_eq!(output.status.code(), Some(1));
        assert!(
            String::from_utf8(output.stderr)
                .unwrap()
                .lines()
                .any(|line| line == "noted: error: noted.toml was changed in the meantime")
        );
        let cfg = Store::open(dir.path()).unwrap().config().unwrap();
        assert!(cfg.labels.contains_key("concurrent"));
        assert!(cfg.board.columns.is_empty());
    }
    #[test]
    fn set_columns_uses_the_observed_marker() {
        stale(&["board", "columns", "hpc"], DocPath::config());
    }
    #[test]
    fn move_card_uses_the_observed_card_and_marker() {
        for path in [DocPath::item(&T5.parse().unwrap()), DocPath::config()] {
            stale(&["board", "mv", T5, "doing"], path);
        }
    }
    #[test]
    fn move_card_passes_the_head_that_preceded_its_index() {
        let dir = fixture("store-v12");
        let store = Store::open(dir.path()).unwrap();
        // Insert a new first card. The old first card and the marker still have their
        // observed hashes: only the head invalidates the original placement window.
        let output = during_actor_read(dir.path(), &["board", "mv", T5, "doing", "--top"], || {
            let seq = store.plan_head().unwrap();
            let index = Index::build(&store).unwrap();
            let id = T4.parse().unwrap();
            let hash = index.get(&id).unwrap().hash;
            ops::move_card(
                &store,
                &index,
                seq,
                &id,
                Some("doing"),
                ops::CardSlot::Top,
                Expect::Hash(hash),
                &ops::load_config(&store).unwrap().1,
                "other",
            )
            .unwrap();
        });
        assert!(output.status.success(), "{:?}", output);
        assert_eq!(
            listing(dir.path(), &["board", "--json"])["columns"][2]["open"],
            json!([T5, T4, T1, T3])
        );
    }
}
