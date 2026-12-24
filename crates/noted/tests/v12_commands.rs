//! v1.2 stage commands, doctor and the schema-upgrade notice at the binary boundary.

use noted_core::Store;
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

const T1: &str = "01M8RQKSEG0000000000000002";
const T3: &str = "01M8RQKVD00000000000000004";
const BASIC: &str = "01M9SY6DNVZS8JAG15ZS5YMNRZ";
const NOTICE: &str = "noted: the store is now schema 2; noted 1.1 can no longer open it";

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
        .env("HOME", dir)
        .env("XDG_CONFIG_HOME", dir.join("config"))
        .args(args);
    cmd
}

fn run(dir: &Path, args: &[&str], code: i32, notice: bool) -> (String, String) {
    let out = command(dir, args).output().unwrap();
    let stdout = String::from_utf8(out.stdout).unwrap();
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert_eq!(
        out.status.code(),
        Some(code),
        "{args:?}: {stdout}\n{stderr}"
    );
    assert_eq!(
        stderr.lines().filter(|s| *s == NOTICE).count(),
        usize::from(notice),
        "{args:?}: {stderr}"
    );
    (stdout, stderr)
}

fn list(dir: &Path, args: &[&str]) -> Value {
    serde_json::from_str(&run(dir, args, 0, false).0).unwrap()
}

fn head(store: &Store) -> u64 {
    store.preview_snapshot().unwrap().head
}

fn paths(store: &Store, start: u64) -> Vec<String> {
    let end = head(store);
    let mut paths: Vec<_> = store
        .changes_since(start, 100)
        .unwrap()
        .changes
        .into_iter()
        .map(|c| c.path.to_string())
        .collect();
    assert_eq!(end - start, paths.len() as u64);
    paths.sort();
    paths
}

#[test]
fn stage_locks_witness_listings_and_next_ready_row() {
    let dir = fixture("store-v12");
    let d = dir.path();
    let store = Store::open(d).unwrap();
    let start = head(&store);
    let shown = list(d, &["show", T1, "--json"]);
    let rows = &shown["todo"]["stages"];
    assert_eq!(shown["todo"]["rank"], "U");
    assert_eq!(rows[0]["needs"], json!([]));
    assert_eq!(rows[0]["waiting"], false);
    assert_eq!(rows[2]["needs"], json!(["s20001", "s20002"]));
    assert_eq!(rows[2]["waiting"], true);
    let text = run(d, &["show", T1], 0, false).0;
    assert!(text.contains(
        "Send welcome mail (waiting)\n  needs: Request Okta PAM OPA, Provision Slurm account"
    ));
    assert!(text.contains("  Confirm the request.\n  \n  ```sh\n  printf approved\n  ```"));
    let todos = list(d, &["todo", "ls", "--view", "all", "--json"]);
    let row = todos
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["id"] == T3)
        .unwrap();
    assert_eq!(row["todo"]["waits_for"], json!(["Test"]));
    assert!(
        run(d, &["todo", "ls", "--view", "all"], 0, false)
            .0
            .contains("Reinstall (waits for Test)")
    );
    for args in [
        &["todo", "tick", T1, "Send"][..],
        &["todo", "set", T1, "s20003", "blocked"],
    ] {
        assert_eq!(
            run(d, args, 1, false).1,
            "noted: error: stage Send welcome mail waits for Provision Slurm account\n"
        );
    }
    assert!(
        run(d, &["todo", "tick", T3], 1, false)
            .1
            .contains("Reinstall waits for Test")
    );
    let refusal = run(d, &["todo", "needs", T1, "1", "s20002"], 1, false).1;
    assert_eq!(
        refusal,
        "noted: error: stage Request Okta PAM OPA would close a cycle: Request Okta PAM OPA, Provision Slurm account, Request Okta PAM OPA\n"
    );
    for bad in ["1", "missing"] {
        run(d, &["todo", "needs", T1, "1", bad], 1, false);
    }
    assert!(paths(&store, start).is_empty());
    run(d, &["todo", "set", T1, "3", "not_started"], 0, false);
    // Free the final row, then make the earlier unfinished row wait for it.
    run(d, &["todo", "needs", T1, "3"], 0, false);
    run(d, &["todo", "needs", T1, "Prov", "Send"], 0, false);
    let start = head(&store);
    run(d, &["todo", "tick", T1], 0, false);
    assert_eq!(
        paths(&store, start),
        [format!("items/{T1}.events.jsonl"), format!("items/{T1}.md")]
    );
    let shown = list(d, &["show", T1, "--json"]);
    assert_eq!(shown["todo"]["stages"][1]["status"], "in_progress");
    assert_eq!(shown["todo"]["stages"][2]["status"], "done");
}

#[test]
fn workflow_edits_resolve_rows_then_ids_without_changing_existing_todos() {
    let dir = fixture("store-basic");
    let d = dir.path();
    let store = Store::open(d).unwrap();
    let slug = "new-user-account";
    let path = format!("workflows/{slug}.toml");
    let stages = || list(d, &["workflow", "stages", slug, "--json"]);
    assert!(
        run(d, &["workflow", "stages", slug], 0, false)
            .0
            .starts_with("1  -  Request Okta PAM OPA")
    );
    assert_eq!(
        stages()[0],
        json!({"number": 1, "id": null, "name": "Request Okta PAM OPA", "needs": []})
    );
    let edit = |args: &[&str], raises: bool| {
        let start = head(&store);
        let mut cmd = vec!["workflow", "stage", slug];
        cmd.extend(args);
        run(d, &cmd, 0, raises);
        let mut expected = vec![path.clone()];
        if raises {
            expected.insert(0, "noted.toml".into());
        }
        assert_eq!(paths(&store, start), expected);
    };
    edit(&["add", "Review", "--after", "Req"], false);
    assert_eq!(stages()[1]["name"], "Review");
    edit(&["rename", "2", "Check"], false);
    edit(&["describe", "Che", "Instructions"], false);
    assert_eq!(
        noted_core::ops::load_workflow(&store, slug)
            .unwrap()
            .unwrap()
            .0
            .stages[1]
            .description
            .as_deref(),
        Some("Instructions")
    );
    edit(&["needs", "Che", "Req"], true);
    let rows = stages();
    let id = rows[1]["id"].as_str().unwrap();
    assert_eq!(rows[1]["needs"], json!([rows[0]["id"]]));
    edit(&["mv", id, "5"], false);
    assert_eq!(stages()[4]["id"], id);
    edit(&["needs", id], false);
    assert_eq!(stages()[4]["needs"], json!([]));
    edit(&["rm", id], false);
    assert_eq!(stages().as_array().unwrap().len(), 4);
}

#[test]
fn requested_self_need_is_refused_even_when_the_stored_edge_exists() {
    let dir = fixture("store-v12");
    let d = dir.path();
    let path = d.join(format!("items/{T1}.md"));
    let bytes = fs::read_to_string(&path).unwrap();
    fs::write(
        &path,
        bytes.replace("needs = [\"s20001\", \"s20002\"]", "needs = [\"s20003\"]"),
    )
    .unwrap();
    let store = Store::open(d).unwrap();
    let before = store.preview_snapshot().unwrap();
    let (out, err) = run(
        d,
        &["todo", "needs", T1, "Send", "s20003", "Prov"],
        1,
        false,
    );
    assert!(out.is_empty());
    assert_eq!(
        err,
        "noted: error: stage Send welcome mail cannot need itself\n"
    );
    assert_eq!(store.preview_snapshot().unwrap(), before);

    run(d, &["todo", "needs", T1, "3", "Prov"], 0, false);
    assert_eq!(paths(&store, before.head), [format!("items/{T1}.md")]);
    let shown = list(d, &["show", T1, "--json"]);
    assert_eq!(shown["todo"]["stages"][2]["needs"], json!(["s20002"]));
}

#[test]
fn setting_needs_on_a_legacy_todo_writes_only_the_item_and_marker() {
    let dir = fixture("store-basic");
    let d = dir.path();
    let store = Store::open(d).unwrap();
    let start = head(&store);
    assert!(
        run(
            d,
            &["todo", "needs", BASIC, "3", "p7m2xa", "Request"],
            0,
            true
        )
        .0
        .is_empty()
    );
    assert_eq!(
        paths(&store, start),
        [format!("items/{BASIC}.md"), "noted.toml".into()]
    );
    let shown = list(d, &["show", BASIC, "--json"]);
    assert_eq!(
        shown["todo"]["stages"][2]["needs"],
        json!(["k3f9qz", "p7m2xa"])
    );
    assert_eq!(shown["todo"]["stages"][2]["waiting"], true);
}

#[test]
fn doctor_keeps_the_four_graph_and_label_findings() {
    let dir = fixture("store-v12");
    let d = dir.path();
    let store = Store::open(d).unwrap();
    let start = head(&store);
    let prefix = format!("items/{T3}.md: ");
    let findings = run(d, &["doctor", "--json"], 1, false).0;
    let mut actual: Vec<String> = serde_json::from_str(&findings).unwrap();
    actual.sort();
    let mut wanted = [
        "stage s40001 has dangling need zzzzzz",
        "stage s40002 started while waiting",
        "stage cycle: s40002, s40003",
        "multiple column labels: doing, blocked",
    ]
    .map(|s| prefix.clone() + s);
    wanted.sort();
    assert_eq!(actual, wanted);
    assert_eq!(run(d, &["doctor", "--fix", "--json"], 1, false).0, findings);
    assert!(
        run(d, &["doctor"], 1, false)
            .0
            .starts_with("schema 2: this store needs noted 1.2 or later\n")
    );
    assert!(paths(&store, start).is_empty());
}

#[test]
fn doctor_reports_before_fix_and_raises_only_the_marker() {
    for edit in ["label", "board", "item"] {
        let dir = fixture("store-basic");
        let d = dir.path();
        let item = format!("items/{BASIC}.md");
        let path = if edit == "item" {
            item.as_str()
        } else {
            "noted.toml"
        };
        let original = fs::read_to_string(d.join(path)).unwrap();
        let changed = match edit {
            "label" => original + "\n[labels.test]\n",
            "board" => original + "\n[board]\n",
            _ => original.replace("id = \"p7m2xa\"", "id = \"p7m2xa\"\nneeds = [\"k3f9qz\"]"),
        };
        fs::write(d.join(path), changed).unwrap();
        let store = Store::open(d).unwrap();
        let start = head(&store);
        let finding = format!("{path} needs schema 2 and noted.toml says 1");
        assert_eq!(
            run(d, &["doctor"], 1, false).0,
            format!("schema 1\n{finding}\n")
        );
        let (out, err) = run(d, &["doctor", "--fix", "--json"], 1, true);
        assert_eq!(
            serde_json::from_str::<Value>(&out).unwrap(),
            json!([finding])
        );
        assert!(err.contains("noted: error: found 1 problems"));
        assert_eq!(paths(&store, start), ["noted.toml"]);
        assert_eq!(list(d, &["doctor", "--json"]), json!([]));
    }
}

#[test]
fn read_only_and_failed_commands_do_not_raise_or_open_another_store() {
    let dir = fixture("store-basic");
    let d = dir.path();
    assert!(run(d, &["sync", "--dry-run"], 1, false).0.is_empty());
    assert!(!d.join(".noted").exists());
    let other = tempfile::tempdir().unwrap();
    let user = other.path().join(if cfg!(target_os = "macos") {
        "Library/Application Support/noted"
    } else {
        "config/noted"
    });
    fs::create_dir_all(&user).unwrap();
    fs::write(
        user.join("config.toml"),
        format!("default_store = {:?}\n", d),
    )
    .unwrap();
    assert!(
        run(other.path(), &["init", "created"], 0, true)
            .0
            .is_empty()
    );
    assert!(!d.join(".noted").exists());
    // Ordinary discovery from the new store's parent really does select the default.
    run(other.path(), &["show", BASIC], 0, false);
    assert_eq!(
        run(d, &["doctor"], 0, false).0,
        "schema 1\nno problems found\n"
    );
    assert!(
        run(d, &["todo", "tick", "@nonexistent"], 1, false)
            .0
            .is_empty()
    );
    assert!(run(d, &["label", "define", "test"], 0, true).0.is_empty());
    assert!(run(d, &["label", "define", "test"], 0, false).0.is_empty());
}

#[cfg(unix)]
#[test]
fn editors_receive_only_the_field_and_keep_exact_stale_drafts() {
    use std::os::unix::fs::PermissionsExt;
    for workflow in [false, true] {
        let dir = fixture("store-basic");
        let d = dir.path();
        let store = Store::open(d).unwrap();
        let slug = "new-user-account";
        let args = if workflow {
            vec!["workflow", "stage", slug, "describe", "1"]
        } else {
            vec!["todo", "note", BASIC, "2"]
        };
        let mut direct = args.clone();
        direct.push("  initial λ\n\n  second  ");
        let start = head(&store);
        run(d, &direct, 0, !workflow);
        let expected = if workflow {
            vec![format!("workflows/{slug}.toml")]
        } else {
            vec![format!("items/{BASIC}.md"), "noted.toml".into()]
        };
        assert_eq!(paths(&store, start), expected);
        let editor = d.join("field editor");
        fs::write(&editor,"#!/bin/sh\nset -eu\ncmp source \"$1\"\ncp typed \"$1\"\nprintf '%s' \"$1\" > draft-path\n").unwrap();
        fs::set_permissions(&editor, fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(d.join("source"), direct.last().unwrap()).unwrap();
        let saved = "  revised λ\n\n```sh\nprintf ok\n```";
        fs::write(d.join("typed"), saved).unwrap();
        let edited = command(d, &args).env("VISUAL", &editor).output().unwrap();
        assert!(
            edited.status.success(),
            "{}",
            String::from_utf8_lossy(&edited.stderr)
        );
        let field = || {
            if workflow {
                let (template, _) = noted_core::ops::load_workflow(&store, slug)
                    .unwrap()
                    .unwrap();
                json!(template.stages[0].description)
            } else {
                list(d, &["show", BASIC, "--json"])["todo"]["stages"][1]["note"].clone()
            }
        };
        assert_eq!(field(), saved);
        // A real competing edit either moves the idless row or replaces the item's note.
        let competing = if workflow {
            format!("\"$BIN\" workflow stage {slug} mv 1 2")
        } else {
            format!("\"$BIN\" todo note {BASIC} 2 winner")
        };
        fs::write(d.join("source"), saved).unwrap();
        let draft = b"  draft \xce\xbb\r\n\n+++\n\n";
        fs::write(d.join("typed"), draft).unwrap();
        let mut script = fs::read_to_string(&editor).unwrap();
        script.push_str(&competing);
        fs::write(&editor, script).unwrap();
        let start = head(&store);
        let stale = command(d, &args)
            .env("VISUAL", &editor)
            .env("BIN", env!("CARGO_BIN_EXE_noted"))
            .output()
            .unwrap();
        assert_eq!(stale.status.code(), Some(1));
        let retained = fs::read_to_string(d.join("draft-path")).unwrap();
        let retained = Path::new(&retained);
        assert!(
            String::from_utf8(stale.stderr)
                .unwrap()
                .contains(&format!("draft retained at {}", retained.display()))
        );
        assert_eq!(fs::read(retained).unwrap(), draft);
        assert_eq!(
            fs::metadata(retained.parent().unwrap())
                .unwrap()
                .permissions()
                .mode()
                & 0o077,
            0
        );
        if workflow {
            assert_eq!(paths(&store, start), [format!("workflows/{slug}.toml")]);
            let (template, _) = noted_core::ops::load_workflow(&store, slug)
                .unwrap()
                .unwrap();
            assert!(template.stages[1].id.is_none());
            assert_eq!(template.stages[1].description.as_deref(), Some(saved));
            assert_ne!(template.stages[0].description.as_deref(), Some(saved));
        } else {
            assert_eq!(paths(&store, start), [format!("items/{BASIC}.md")]);
            assert_eq!(field(), "winner");
            let mut clear = args.clone();
            clear.push("");
            run(d, &clear, 0, false);
            assert!(field().is_null());
        }
    }
}

#[test]
fn doctor_repairs_a_derived_state_after_scanning() {
    let dir = fixture("store-basic");
    let d = dir.path();
    let path = format!("items/{BASIC}.md");
    let original = fs::read_to_string(d.join(&path)).unwrap();
    fs::write(
        d.join(&path),
        original.replace("state = \"open\"", "state = \"done\""),
    )
    .unwrap();
    let store = Store::open(d).unwrap();
    let start = head(&store);
    let (report, _) = run(d, &["doctor", "--fix"], 1, false);
    assert_eq!(
        report,
        format!("schema 1\n{path}: todo.state: stages imply open\n")
    );
    assert_eq!(
        paths(&store, start),
        [format!("items/{BASIC}.events.jsonl"), path]
    );
    assert_eq!(list(d, &["doctor", "--json"]), json!([]));
}

#[cfg(unix)]
#[test]
fn oversized_peer_workflow_keeps_the_exact_description_draft() {
    use noted_core::{DocPath, Hash, limits::MAX_DOC_BYTES};
    use std::os::unix::fs::PermissionsExt;

    let dir = fixture("store-basic");
    let d = dir.path();
    let store = Store::open(d).unwrap();
    let path = DocPath::workflow("new-user-account").unwrap();
    let journal = d.join(".noted/changes.jsonl");
    let journal_before = fs::read(&journal).unwrap();
    let mut expected = store.preview_snapshot().unwrap();
    let mut peer = fs::read(d.join(path.as_str())).unwrap();
    peer.extend_from_slice(b"\n# ");
    peer.resize(MAX_DOC_BYTES as usize + 1, b'x');
    expected.docs.insert(path.clone(), Hash::of(&peer));
    fs::write(d.join("peer.toml"), &peer).unwrap();

    let typed = "  α draft\r\n\n+++\n  \n";
    fs::write(d.join("typed"), typed).unwrap();
    let editor = d.join("description editor");
    fs::write(
        &editor,
        r#"#!/bin/sh
set -eu
cp peer.toml "$PEER_PATH"
cp typed "$1"
printf '%s' "$1" > draft-path
"#,
    )
    .unwrap();
    fs::set_permissions(&editor, fs::Permissions::from_mode(0o700)).unwrap();
    let result = command(
        d,
        &["workflow", "stage", "new-user-account", "describe", "1"],
    )
    .env("VISUAL", editor)
    .env("PEER_PATH", path.as_str())
    .output()
    .unwrap();
    assert_eq!(result.status.code(), Some(1));
    assert!(result.stdout.is_empty());
    assert_eq!(fs::read(d.join(path.as_str())).unwrap(), peer);
    assert_eq!(store.preview_snapshot().unwrap(), expected);
    assert_eq!(fs::read(journal).unwrap(), journal_before);

    let stderr = String::from_utf8(result.stderr).unwrap();
    let draft = fs::read_to_string(d.join("draft-path")).unwrap();
    assert!(
        stderr.contains(&format!("draft retained at {draft}")),
        "{stderr}"
    );
    assert!(
        stderr.contains(&format!("{path} was changed in the meantime")),
        "{stderr}"
    );
    assert_eq!(fs::read(draft).unwrap(), typed.as_bytes());
}

// M11 (WP-151): `noted link` takes an address as the address bar shows it. The host and the
// token are made up.
#[test]
fn link_takes_an_address_as_the_bar_shows_it_and_stores_it_encoded() {
    let dir = fixture("store-v12");
    let d = dir.path();
    let store = Store::open(d).unwrap();
    let token = "FAKE".repeat(16);
    let mut raw = format!(
        "  https://example.org/science/workflows?region=xx-test-1&configoverride={{\"features\":{{\"url\":\"https://storage.example.org/p/{token}/o/demo.json\""
    );
    let mut n = 0;
    while raw.len() < 900 {
        raw.push_str(&format!(",\"flag-{n}\":false"));
        n += 1;
    }
    raw.push_str("}}\n");
    let stored = raw
        .trim()
        .replace('{', "%7B")
        .replace('}', "%7D")
        .replace('"', "%22");

    let start = head(&store);
    run(d, &["link", T1, &raw, "--title", "pasted"], 0, false);
    assert_eq!(paths(&store, start), [format!("items/{T1}.md")]);
    let urls = |dir: &Path| -> Vec<String> {
        list(dir, &["show", T1, "--json"])["resources"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["url"].as_str().unwrap().to_owned())
            .collect()
    };
    assert!(urls(d).contains(&stored), "{:?}", urls(d));
    assert!(run(d, &["show", T1], 0, false).0.contains(&stored));

    // An address that cannot be repaired is refused as before, and nothing is written.
    let start = head(&store);
    let (_, stderr) = run(d, &["link", T1, "https://exa mple.org/a b"], 1, false);
    assert!(
        stderr.contains("expected an absolute HTTP or HTTPS URL"),
        "{stderr}"
    );
    assert_eq!(paths(&store, start), Vec::<String>::new());
}

// R151-3: `noted archive REF --url URL` finds a link by the address as typed, as the rule would
// store it, or by the stored spelling. 127.0.0.1 is refused by the archiver before any network
// use, so the match is shown by the message that follows it.
#[test]
fn archive_url_finds_a_link_by_the_address_as_typed() {
    let dir = fixture("store-v12");
    let d = dir.path();
    let store = Store::open(d).unwrap();
    let raw = "http://127.0.0.1/a b?q={x}";
    run(d, &["link", T1, raw], 0, false);
    let urls = list(d, &["show", T1, "--json"])["resources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["url"].as_str().unwrap().to_owned())
        .collect::<Vec<_>>();
    assert!(urls.contains(&"http://127.0.0.1/a%20b?q=%7Bx%7D".to_owned()));

    let start = head(&store);
    let (_, stderr) = run(d, &["archive", T1, "--url", raw], 1, false);
    assert!(stderr.contains("0 of 1 links archived"), "{stderr}");
    let (_, stderr) = run(
        d,
        &["archive", T1, "--url", " http://127.0.0.1/a b?q={x}\n"],
        1,
        false,
    );
    assert!(stderr.contains("0 of 1 links archived"), "{stderr}");
    let (_, stderr) = run(
        d,
        &["archive", T1, "--url", "http://127.0.0.1/other"],
        1,
        false,
    );
    assert!(stderr.contains("URL not found on item"), "{stderr}");
    assert_eq!(paths(&store, start), Vec::<String>::new());

    // A stored address that is readable but not in the rule's form (it can come from a sync or a
    // hand edit of the file) is still found by its own spelling.
    let file = d.join(format!("items/{T1}.md"));
    let text = fs::read_to_string(&file).unwrap();
    assert!(text.contains("http://127.0.0.1/a%20b?q=%7Bx%7D"));
    fs::write(
        &file,
        text.replace("http://127.0.0.1/a%20b?q=%7Bx%7D", "http://127.0.0.1/c d"),
    )
    .unwrap();
    let (_, stderr) = run(
        d,
        &["archive", T1, "--url", "http://127.0.0.1/c d"],
        1,
        false,
    );
    assert!(stderr.contains("0 of 1 links archived"), "{stderr}");
}
