//! `noted todo stage add|rename|mv|rm` and `noted add --own-stages` (`docs/DESIGN.md` §6 "M11
//! commands", §11 "Stage page"): each command is one `edit_stages` call on the hash it read.

use serde_json::Value;
use std::{collections::BTreeMap, fs, path::Path, process::Command};

/// A todo of `store-v12` with the stages `s30001`, `s30002` (needs `s30001`) and `s30003`
/// (needs `s30001` and `s30002`), and no log.
const T2: &str = "01M8RQKTDR0000000000000003";
/// A note of `store-v12`.
const NOTE: &str = "01M8RQKRF80000000000000001";
/// A todo of `store-basic` with the one stage `x0n4ke`.
const BASIC: &str = "01M9FFQXW3BXVFA0N05TY65W3N";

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

fn command(dir: &Path, args: &[&str]) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_noted"));
    cmd.current_dir(dir)
        .env_remove("NOTED_STORE")
        .env_remove("NOTED_ACTOR")
        .env("NOTED_CONFIG", dir.join("user.toml"))
        .args(args);
    cmd
}

/// Runs a command and returns (code, stdout, stderr).
fn run(dir: &Path, args: &[&str]) -> (i32, String, String) {
    let out = command(dir, args).output().unwrap();
    (
        out.status.code().unwrap(),
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

fn ok(dir: &Path, args: &[&str]) -> String {
    let (code, stdout, stderr) = run(dir, args);
    assert_eq!(code, 0, "{args:?}: {stdout}\n{stderr}");
    stdout
}

/// Every file of the store except `.noted/` and the user config, with its bytes.
fn docs(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path.strip_prefix(root).unwrap().to_str().unwrap();
            if name == ".noted" || name == "user.toml" {
                continue;
            }
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                out.insert(name.to_owned(), fs::read(&path).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

/// The docs whose bytes differ between two snapshots, or that exist in only one.
fn changed(before: &BTreeMap<String, Vec<u8>>, after: &BTreeMap<String, Vec<u8>>) -> Vec<String> {
    before
        .keys()
        .chain(after.keys())
        .filter(|path| before.get(*path) != after.get(*path))
        .cloned()
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect()
}

#[derive(Debug, PartialEq, Eq)]
struct Row {
    id: String,
    name: String,
    needs: Vec<String>,
    status: String,
}

fn show(dir: &Path, id: &str) -> Value {
    serde_json::from_str(&ok(dir, &["show", id, "--json"])).unwrap()
}

fn stages(dir: &Path, id: &str) -> Vec<Row> {
    show(dir, id)["todo"]["stages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|stage| {
            let text = |key: &str| stage[key].as_str().unwrap().to_owned();
            Row {
                id: text("id"),
                name: text("name"),
                needs: stage["needs"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|need| need.as_str().unwrap().to_owned())
                    .collect(),
                status: text("status"),
            }
        })
        .collect()
}

fn ids(rows: &[Row]) -> Vec<&str> {
    rows.iter().map(|row| row.id.as_str()).collect()
}

fn item_path(id: &str) -> String {
    format!("items/{id}.md")
}

/// A refused command: exit code, exact stderr and no stdout, with every doc as it was.
fn refused(dir: &Path, args: &[&str], code: i32, stderr: &str) {
    let before = docs(dir);
    let (got, stdout, err) = run(dir, args);
    assert_eq!(
        (got, stdout.as_str(), err.as_str()),
        (code, "", stderr),
        "{args:?}"
    );
    assert_eq!(docs(dir), before, "{args:?} wrote files");
}

#[test]
fn add_prints_the_id_and_the_trimmed_name_and_writes_the_item_only() {
    let store = fixture("store-v12");
    let d = store.path();
    let before = docs(d);

    let out = ok(d, &["todo", "stage", "add", T2, "  Write the report  "]);

    let rows = stages(d, T2);
    assert_eq!(rows.len(), 4);
    let new = &rows[3];
    assert_eq!(out, format!("added {}: Write the report\n", new.id));
    assert_eq!(new.name, "Write the report");
    assert_eq!(new.status, "not_started");
    assert!(new.needs.is_empty());
    assert_eq!(ids(&rows[..3]), ["s30001", "s30002", "s30003"]);
    assert_eq!(rows[1].needs, ["s30001"]);
    assert_eq!(changed(&before, &docs(d)), [item_path(T2)]);
    // The new id is one the other commands take.
    ok(d, &["todo", "stage", "rename", T2, &new.id, "Write it"]);
    assert_eq!(stages(d, T2)[3].name, "Write it");
}

#[test]
fn add_after_takes_an_id_a_number_or_a_name_prefix() {
    for (after, place) in [("s30001", 1), ("1", 1), ("2", 2), ("prov", 2), ("SEND", 3)] {
        let store = fixture("store-v12");
        let d = store.path();
        let before = docs(d);

        let out = ok(d, &["todo", "stage", "add", T2, "New", "--after", after]);

        let rows = stages(d, T2);
        assert_eq!(rows.len(), 4, "{after}");
        assert_eq!(rows[place].name, "New", "{after}");
        assert_eq!(out, format!("added {}: New\n", rows[place].id), "{after}");
        assert_eq!(changed(&before, &docs(d)), [item_path(T2)], "{after}");
    }
}

#[test]
fn rename_changes_the_name_and_nothing_else_of_the_stage() {
    let store = fixture("store-v12");
    let d = store.path();
    let before_rows = stages(d, T2);
    let before = docs(d);

    for (stage, name) in [
        ("2", "  Create the Slurm account "),
        ("s30003", "Send mail"),
    ] {
        assert_eq!(ok(d, &["todo", "stage", "rename", T2, stage, name]), "");
    }

    let rows = stages(d, T2);
    assert_eq!(rows[0], before_rows[0]);
    assert_eq!(rows[1].name, "Create the Slurm account");
    assert_eq!(rows[2].name, "Send mail");
    for n in [1, 2] {
        assert_eq!(
            (&rows[n].id, &rows[n].needs),
            (&before_rows[n].id, &before_rows[n].needs)
        );
        assert_eq!(rows[n].status, "not_started");
    }
    assert_eq!(changed(&before, &docs(d)), [item_path(T2)]);
    // A unique prefix of the new name finds the stage again.
    ok(
        d,
        &[
            "todo",
            "stage",
            "rename",
            T2,
            "create",
            "Provision Slurm account",
        ],
    );
    assert_eq!(stages(d, T2)[1].name, "Provision Slurm account");
}

#[test]
fn mv_takes_a_one_based_place() {
    let store = fixture("store-v12");
    let d = store.path();
    let before = docs(d);

    assert_eq!(ok(d, &["todo", "stage", "mv", T2, "s30003", "1"]), "");
    assert_eq!(ids(&stages(d, T2)), ["s30003", "s30001", "s30002"]);
    assert_eq!(ok(d, &["todo", "stage", "mv", T2, "1", "3"]), "");
    assert_eq!(ids(&stages(d, T2)), ["s30001", "s30002", "s30003"]);
    assert_eq!(ok(d, &["todo", "stage", "mv", T2, "request", "2"]), "");
    assert_eq!(ids(&stages(d, T2)), ["s30002", "s30001", "s30003"]);
    assert_eq!(changed(&before, &docs(d)), [item_path(T2)]);
    // Only the order changed.
    let rows = stages(d, T2);
    assert_eq!(rows[0].needs, ["s30001"]);
    assert_eq!(rows[2].needs, ["s30001", "s30002"]);
}

#[test]
fn rm_removes_the_stage_and_the_needs_on_it() {
    let store = fixture("store-v12");
    let d = store.path();
    let before = docs(d);

    assert_eq!(ok(d, &["todo", "stage", "rm", T2, "s30002"]), "");

    let rows = stages(d, T2);
    assert_eq!(ids(&rows), ["s30001", "s30003"]);
    assert_eq!(rows[1].needs, ["s30001"]);
    assert_eq!(changed(&before, &docs(d)), [item_path(T2)]);
    assert!(
        !fs::read_to_string(d.join(item_path(T2)))
            .unwrap()
            .contains("s30002")
    );

    assert_eq!(ok(d, &["todo", "stage", "rm", T2, "1"]), "");
    let rows = stages(d, T2);
    assert_eq!(ids(&rows), ["s30003"]);
    assert!(rows[0].needs.is_empty());
}

#[test]
fn rm_of_the_only_stage_is_exit_1_and_writes_nothing() {
    let store = fixture("store-basic");
    let d = store.path();
    assert_eq!(ids(&stages(d, BASIC)), ["x0n4ke"]);
    for stage in ["x0n4ke", "1", "done"] {
        refused(
            d,
            &["todo", "stage", "rm", BASIC, stage],
            1,
            "noted: error: a todo needs at least one stage\n",
        );
    }
    assert_eq!(ids(&stages(d, BASIC)), ["x0n4ke"]);
}

#[test]
fn a_command_that_cannot_find_what_it_names_writes_nothing() {
    let store = fixture("store-v12");
    let d = store.path();
    ok(d, &["todo", "stage", "add", T2, "Send report"]);

    let cases: [(&[&str], &str); 9] = [
        (&["rename", "nope", "X"], "no matching stage"),
        (&["rename", "send", "X"], "ambiguous stage \"send\""),
        (&["rename", "9", "X"], "stage number out of range"),
        (&["rename", "0", "X"], "stage number out of range"),
        (&["rm", "99"], "stage number out of range"),
        (&["add", "X", "--after", "nope"], "no matching stage"),
        (
            &["mv", "1", "0"],
            "place 0 is out of range: the todo has 4 stages",
        ),
        (
            &["mv", "1", "5"],
            "place 5 is out of range: the todo has 4 stages",
        ),
        (&["mv", "nope", "1"], "no matching stage"),
    ];
    for (args, message) in cases {
        let mut full = vec!["todo", "stage", args[0], T2];
        full.extend(&args[1..]);
        refused(d, &full, 1, &format!("noted: error: {message}\n"));
    }

    let (code, _, stderr) = run(d, &["todo", "stage", "mv", T2, "1", "second"]);
    assert_eq!(code, 2, "{stderr}");
    assert!(
        stderr.contains("invalid value 'second' for '<TO>'"),
        "{stderr}"
    );
}

#[test]
fn an_empty_or_long_name_and_a_note_are_refused_with_nothing_written() {
    let store = fixture("store-v12");
    let d = store.path();
    for name in ["", "   "] {
        let before = docs(d);
        let (code, stdout, stderr) = run(d, &["todo", "stage", "add", T2, name]);
        assert_eq!((code, stdout.as_str()), (1, ""), "{name:?}");
        assert!(
            stderr.starts_with("noted: error: ") && stderr.contains("todo.stages[3].name"),
            "{stderr}"
        );
        assert_eq!(docs(d), before);
        let (code, _, stderr) = run(d, &["todo", "stage", "rename", T2, "1", name]);
        assert_eq!(code, 1);
        assert!(stderr.contains("todo.stages[0].name"), "{stderr}");
        assert_eq!(docs(d), before);
    }
    let long = "x".repeat(noted_core::limits::MAX_STAGE_NAME_CHARS + 1);
    let before = docs(d);
    let (code, _, stderr) = run(d, &["todo", "stage", "add", T2, &long]);
    assert_eq!(code, 1);
    assert!(stderr.contains("todo.stages[3].name"), "{stderr}");
    assert_eq!(docs(d), before);

    for sub in [
        &["add", "A"][..],
        &["rename", "1", "A"],
        &["mv", "1", "1"],
        &["rm", "1"],
    ] {
        let mut full = vec!["todo", "stage", sub[0], NOTE];
        full.extend(&sub[1..]);
        refused(d, &full, 1, "noted: error: item is not a todo\n");
    }
    refused(
        d,
        &["todo", "stage", "add", "01M8RQKZZZZZZZZZZZZZZZZZZZ", "A"],
        1,
        "noted: error: no item matches \"01M8RQKZZZZZZZZZZZZZZZZZZZ\"\n",
    );
}

#[test]
fn a_todo_with_a_dangling_need_or_a_cycle_can_still_be_edited_where_the_op_allows() {
    let store = fixture("store-v12");
    let d = store.path();
    // `store-v12` has one damaged todo (a need on a stage that is gone and two stages that
    // need each other); a rename is not a transition that the lock looks at.
    let damaged = "01M8RQKVD00000000000000004";
    let before = docs(d);
    let rows = stages(d, damaged);
    ok(
        d,
        &["todo", "stage", "rename", damaged, &rows[0].id, "Renamed"],
    );
    assert_eq!(stages(d, damaged)[0].name, "Renamed");
    assert_eq!(changed(&before, &docs(d)), [item_path(damaged)]);
}

#[cfg(unix)]
mod concurrent {
    use super::*;
    use noted_core::{Expect, Store, ops};
    use std::{
        io::Write,
        process::{Output, Stdio},
        sync::mpsc,
        time::Duration,
    };

    // The CLI reads its actor after it read the item and before it hands the hash to the op.
    // A FIFO for the device config lets a second writer use exactly that window.
    fn during_actor_read(dir: &Path, args: &[&str], other_write: impl FnOnce()) -> Output {
        let fifo = dir.join(".noted/local.toml");
        assert!(
            Command::new("mkfifo")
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

    #[test]
    fn a_stale_hash_is_exit_1_with_the_ops_message_and_writes_nothing() {
        let commands: [&[&str]; 4] = [
            &["todo", "stage", "add", T2, "New"],
            &["todo", "stage", "rename", T2, "1", "Renamed"],
            &["todo", "stage", "mv", T2, "1", "3"],
            &["todo", "stage", "rm", T2, "1"],
        ];
        for args in commands {
            let dir = fixture("store-v12");
            let store = Store::open(dir.path()).unwrap();
            let id = T2.parse().unwrap();
            let mut concurrent = None;
            let output = during_actor_read(dir.path(), args, || {
                let (_, hash) = ops::load_item(&store, &id).unwrap();
                ops::edit_stages(
                    &store,
                    &id,
                    ops::StagesEdit::Rename {
                        stage: "s30003".into(),
                        name: "Changed by someone else".into(),
                    },
                    Expect::Hash(hash),
                    "other",
                )
                .unwrap();
                concurrent = Some(docs(dir.path()));
            });
            assert_eq!(output.status.code(), Some(1), "{args:?}");
            assert_eq!(String::from_utf8(output.stdout).unwrap(), "", "{args:?}");
            assert_eq!(
                String::from_utf8(output.stderr).unwrap(),
                format!(
                    "noted: error: {} was changed in the meantime\n",
                    item_path(T2)
                ),
                "{args:?}"
            );
            assert_eq!(
                docs(dir.path()),
                concurrent.unwrap(),
                "{args:?} wrote files"
            );
        }
    }
}

#[test]
fn own_stages_makes_a_todo_with_no_workflow_and_the_one_stage_done() {
    let store = fixture("store-v12");
    let d = store.path();
    let before = docs(d);

    let out = ok(d, &["add", "--own-stages", "Plan the move"]);

    let id = out.trim();
    assert_eq!(id.len(), 26, "{out:?}");
    assert!(out.ends_with('\n') && !id.contains(char::is_whitespace));
    let written = changed(&before, &docs(d));
    assert_eq!(written, [format!("items/{id}.events.jsonl"), item_path(id)]);
    let item = show(d, id);
    assert_eq!(item["kind"], "todo");
    assert_eq!(item["title"], "Plan the move");
    assert!(item["todo"].get("workflow").is_none(), "{item}");
    let rows = stages(d, id);
    assert_eq!(rows.len(), 1);
    assert_eq!(
        (rows[0].name.as_str(), rows[0].status.as_str()),
        ("Done", "not_started")
    );
    assert!(
        !fs::read_to_string(d.join(item_path(id)))
            .unwrap()
            .contains("workflow")
    );

    // The stages are the todo's own: the new commands work on it, and it stays without a workflow.
    ok(d, &["todo", "stage", "add", id, "Pack"]);
    ok(d, &["todo", "stage", "rename", id, "1", "Move"]);
    let names: Vec<_> = stages(d, id).into_iter().map(|row| row.name).collect();
    assert_eq!(names, ["Move", "Pack"]);
    assert!(
        !fs::read_to_string(d.join(item_path(id)))
            .unwrap()
            .contains("workflow")
    );
}

#[test]
fn own_stages_ignores_the_default_workflow_of_the_store() {
    let store = fixture("store-v12");
    let d = store.path();
    let id = ok(d, &["add", "--todo", "From the default"]);
    assert!(
        fs::read_to_string(d.join(item_path(id.trim())))
            .unwrap()
            .contains("workflow = \"simple\"")
    );

    fs::remove_file(d.join("workflows/simple.toml")).unwrap();
    let (code, _, stderr) = run(d, &["add", "--todo", "Gone"]);
    assert_eq!(code, 1, "{stderr}");
    let id = ok(d, &["add", "--own-stages", "Own"]);
    assert_eq!(stages(d, id.trim())[0].name, "Done");
}

#[test]
fn own_stages_does_not_raise_a_schema_1_store() {
    let store = fixture("store-basic");
    let d = store.path();
    let before = docs(d);
    let id = ok(d, &["add", "--own-stages", "Own"]).trim().to_owned();
    assert_eq!(
        changed(&before, &docs(d)),
        [format!("items/{id}.events.jsonl"), item_path(&id)]
    );
    assert!(
        fs::read_to_string(d.join("noted.toml"))
            .unwrap()
            .starts_with("schema = 1\n")
    );
}

#[test]
fn own_stages_conflicts_with_workflow_and_writes_nothing() {
    let store = fixture("store-v12");
    let d = store.path();
    let before = docs(d);
    let (code, stdout, stderr) = run(d, &["add", "--own-stages", "--workflow", "simple", "Both"]);
    assert_eq!((code, stdout.as_str()), (2, ""));
    assert!(
        stderr.contains("the argument '--own-stages' cannot be used with '--workflow <SLUG>'"),
        "{stderr}"
    );
    assert_eq!(docs(d), before);
}

#[test]
fn own_stages_takes_a_parent_as_add_does() {
    let store = fixture("store-v12");
    let d = store.path();
    let out = ok(d, &["add", "--own-stages", "--parent", NOTE, "Child"]);
    let item = show(d, out.trim());
    assert_eq!(item["kind"], "todo");
    assert_eq!(item["todo"]["stages"].as_array().unwrap().len(), 1);
}
