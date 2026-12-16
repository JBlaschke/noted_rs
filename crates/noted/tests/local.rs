//! Offline local commands, exercised through the binary.

use assert_cmd::Command;
#[cfg(unix)]
#[path = "../../../tests/archive_history.rs"]
mod archive_history;
use predicates::str::contains;
use serde_json::Value;
use std::{fs, path::Path};

fn cmd(dir: &Path, args: &[&str]) -> Command {
    let mut cmd = Command::cargo_bin("noted").unwrap();
    cmd.current_dir(dir)
        .env("HOME", dir)
        .env("XDG_CONFIG_HOME", dir.join("config"))
        .env_remove("NOTED_STORE")
        .env_remove("VISUAL")
        .args(args);
    cmd
}
fn ok(dir: &Path, args: &[&str]) -> String {
    String::from_utf8(
        cmd(dir, args)
            .assert()
            .success()
            .get_output()
            .stdout
            .clone(),
    )
    .unwrap()
}
fn copy_tree(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for e in fs::read_dir(src).unwrap() {
        let e = e.unwrap();
        let target = dst.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_tree(&e.path(), &target);
        } else {
            fs::copy(e.path(), target).unwrap();
        }
    }
}
fn fixture(name: &str) -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    copy_tree(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures")
            .join(name),
        d.path(),
    );
    d
}

#[test]
fn list_commands_keep_the_schema_one_todo_json() {
    let dir = fixture("store-basic");
    let old = serde_json::json!({"state":"open", "workflow":"simple", "due":null,
        "active":false, "blocked":false, "current_stage":"Done"});
    for args in [&["ls", "--json"][..], &["todo", "ls", "--json"]] {
        let entries: Vec<Value> = serde_json::from_str(&ok(dir.path(), args)).unwrap();
        let entry = entries
            .iter()
            .find(|e| e["id"] == "01M9FFQXW3BXVFA0N05TY65W3N")
            .unwrap();
        assert_eq!(entry["todo"], old);
    }
    let mut summary: noted_core::TodoSummary = serde_json::from_value(old.clone()).unwrap();
    assert_eq!(serde_json::to_value(&summary).unwrap(), old);
    summary.rank = Some("U".parse().unwrap());
    summary.waits_for.push("Draft".into());
    let value = serde_json::to_value(&summary).unwrap();
    assert_eq!(value["rank"], "U");
    assert_eq!(value["waits_for"], serde_json::json!(["Draft"]));
}

#[cfg(unix)]
fn editor(dir: &Path, script: &str) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let p = dir.join("editor");
    fs::write(&p, format!("#!/bin/sh\nset -eu\n{script}\n")).unwrap();
    fs::set_permissions(&p, fs::Permissions::from_mode(0o700)).unwrap();
    p
}

#[cfg(unix)]
#[test]
fn archive_selectors_partial_failure_and_identical_refresh() {
    let dir = fixture("store-basic");
    let d = dir.path();
    let id = ok(d, &["add", "Archive fixtures"]);
    let id = id.trim();
    let page = d.join("response.html");
    fs::write(&page, "<title>canned page</title>").unwrap();
    let argv = serde_json::json!(["cp", page, "{out}"]).to_string();
    let config = d.join("noted.toml");
    fs::write(
        &config,
        fs::read_to_string(&config)
            .unwrap()
            .replace("command = []", &format!("command = {argv}")),
    )
    .unwrap();
    let run = |args: &[&str]| {
        let mut c = cmd(d, args);
        c.env("NOTED_ARCHIVE_COMMAND", &argv);
        c
    };
    let good = "https://1.1.1.1/page?fixture=synthetic-choice";
    let refused = "http://127.0.0.1/refused?fixture=synthetic-choice";
    run(&["link", id, refused, "--archive"])
        .assert()
        .failure()
        .stderr(contains("added; archiving failed"));
    run(&["link", id, good]).assert().success();
    let partial = run(&["-vvv", "archive", id])
        .assert()
        .failure()
        .stderr(contains("1 of 2 links archived"));
    let output = partial.get_output();
    for stream in [&output.stdout, &output.stderr] {
        assert!(!String::from_utf8_lossy(stream).contains("synthetic-choice"));
    }
    let store = noted_core::Store::open(d).unwrap();
    let id_value = id.parse().unwrap();
    let snapshot = || noted_core::ops::load_item(&store, &id_value).unwrap();
    let before = snapshot();
    assert!(before.0.resources[0].archive.is_none());
    assert!(before.0.resources[1].archive.is_some());
    let rid = &before.0.resources[1].id;
    let events = archive_history::backdate_archive(&store, &id_value, rid);
    run(&["archive", id, "--url", good]).assert().success();
    let refreshed = snapshot();
    assert_eq!(
        refreshed.0.resources[1].archive,
        before.0.resources[1].archive
    );
    assert_eq!(
        archive_history::archive_events(&store, &id_value, rid),
        events + 1
    );
    fs::write(page, "changed page").unwrap();
    run(&["archive", id])
        .assert()
        .failure()
        .stderr(contains("0 of 1 links archived"));
    assert_eq!(snapshot(), refreshed);
    assert_eq!(
        archive_history::archive_events(&store, &id_value, rid),
        events + 1
    );
    run(&["archive", id, "--all"])
        .assert()
        .failure()
        .stderr(contains("1 of 2 links archived"));
    assert_ne!(
        snapshot().0.resources[1].archive,
        before.0.resources[1].archive
    );
}

#[test]
fn dashboard_archive_entry_point_scopes_transport_traces_to_the_request() {
    use noted_archive::{ArchiveError, Fetch, FetchRequest, FetchResponse, archive_url_with};
    use std::net::IpAddr;

    struct Transport;
    impl Fetch for Transport {
        fn resolve(&self, _: &str) -> Result<Vec<IpAddr>, ArchiveError> {
            unreachable!("loopback literal")
        }
        fn get(&self, request: &FetchRequest) -> Result<FetchResponse, ArchiveError> {
            assert_eq!(request.url.query(), Some("pick=synthetic-trace-label"));
            tracing::trace!("fixture transport: {}", request.url);
            Ok(FetchResponse {
                status: 200,
                location: None,
                content_type: Some("text/plain".into()),
                body: b"fixture".to_vec(),
            })
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let store = noted_core::Store::init(&dir.path().join("store"), "fixture").unwrap();
    let path = dir.path().join("trace.txt");
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(std::sync::Mutex::new(fs::File::create(&path).unwrap()))
        .finish();
    tracing::subscriber::with_default(subscriber, || {
        let options = noted_archive::ArchiveOptions {
            allow_private: true,
            ..Default::default()
        };
        archive_url_with(
            &store,
            "http://127.0.0.1/page?pick=synthetic-trace-label",
            &options,
            &Transport,
        )
        .unwrap();
        tracing::trace!("outside archive retrieval");
    });
    let diagnostics = fs::read_to_string(path).unwrap();
    assert!(diagnostics.contains("outside archive retrieval"));
    assert!(!diagnostics.contains("synthetic-trace-label"));
}

#[cfg(unix)]
#[test]
fn link_archive_rejects_an_intervening_edit_and_can_retry() {
    let dir = fixture("store-basic");
    let d = dir.path();
    let id = ok(d, &["add", "Archive race"]);
    let id = id.trim();
    let helper = editor(
        d,
        "\"$1\" link \"$2\" https://other.invalid/edit\nprintf fixture > \"$3\"",
    );
    let argv = serde_json::json!([helper, env!("CARGO_BIN_EXE_noted"), id, "{out}"]).to_string();
    let config = d.join("noted.toml");
    fs::write(
        &config,
        fs::read_to_string(&config)
            .unwrap()
            .replace("command = []", &format!("command = {argv}")),
    )
    .unwrap();
    let url = "https://1.1.1.1/page";
    cmd(d, &["link", id, url, "--archive"])
        .env("NOTED_ARCHIVE_COMMAND", &argv)
        .assert()
        .failure()
        .stderr(contains("added; archiving failed"));
    let store = noted_core::Store::open(d).unwrap();
    let snapshot = || {
        noted_core::ops::load_item(&store, &id.parse().unwrap())
            .unwrap()
            .0
    };
    let item = snapshot();
    assert_eq!(item.resources.len(), 2);
    assert!(item.resources.iter().all(|r| r.archive.is_none()));
    editor(d, "printf fixture > \"$3\"");
    cmd(d, &["archive", id, "--url", url])
        .env("NOTED_ARCHIVE_COMMAND", &argv)
        .assert()
        .success();
    assert!(snapshot().resources[0].archive.is_some());
    cmd(d, &["link", id, "https://1.1.1.1/second", "--archive"])
        .env("NOTED_ARCHIVE_COMMAND", &argv)
        .assert()
        .success();
    assert!(snapshot().resources[2].archive.is_some());
}

#[cfg(unix)]
#[test]
fn archive_transfers_between_clones_and_opens_offline() {
    use noted_core::{
        DocPath, Store,
        config::{BlobPolicy, LocalConfig},
        ops,
    };
    use noted_server::ServeConfig;
    use noted_sync::{HttpRemote, SyncOptions, clone_store, sync};
    use noted_tui::{
        Msg,
        worker::{Job, Jobs, StoreJobs},
    };
    use std::io::{Read, Write};
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let start = |store| {
        runtime
            .block_on(noted_server::start(ServeConfig {
                store,
                config: Default::default(),
                bind: "127.0.0.1:0".into(),
                allow_hosts: vec![],
                open_browser: false,
            }))
            .unwrap()
    };
    let temp = tempfile::tempdir().unwrap();
    let server = Store::init(&temp.path().join("server"), "archive").unwrap();
    let upstream = start(server.clone());
    let remote = HttpRemote::new(&upstream.url(), None).unwrap();
    let writer = clone_store(&remote, &temp.path().join("writer"), "writer").unwrap();
    let reader = clone_store(&remote, &temp.path().join("reader"), "reader").unwrap();
    let mut local = LocalConfig::load(reader.dir()).unwrap();
    let settings = local.remote.as_mut().unwrap();
    settings.auto_sync = false;
    settings.blobs = BlobPolicy::Lazy;
    local.save(reader.dir()).unwrap();
    let bytes = b"<p>cross-clone archive</p>";
    let page = temp.path().join("canned.html");
    fs::write(&page, bytes).unwrap();
    let argv = serde_json::json!(["cp", page, "{out}"]).to_string();
    let mut config = writer.config().unwrap();
    config.archive.command = serde_json::from_str(&argv).unwrap();
    writer
        .write(
            &DocPath::config(),
            &config.to_bytes(),
            noted_core::Expect::Any,
            "fixture",
        )
        .unwrap();
    let id = ok(writer.dir(), &["add", "Archive transfer"]);
    cmd(
        writer.dir(),
        &["link", id.trim(), "https://1.1.1.1/canned", "--archive"],
    )
    .env("NOTED_ARCHIVE_COMMAND", argv)
    .assert()
    .success();
    let id = id.trim().parse().unwrap();
    let history = |s: &Store| s.read(&DocPath::events(&id)).unwrap().unwrap().0;
    let original = history(&writer);
    let opts = SyncOptions {
        dry_run: false,
        actor: "fixture".into(),
        blobs: BlobPolicy::Lazy,
    };
    sync(&writer, &remote, &opts).unwrap();
    sync(&reader, &remote, &opts).unwrap();
    let hash = ops::load_item(&reader, &id).unwrap().0.resources[0]
        .archive
        .unwrap();
    assert!(!reader.has_blob(&hash));
    assert!(reader.blob_meta(&hash).unwrap().is_some());
    let dashboard = start(reader.clone());
    let request = |range: &str| {
        let mut stream = std::net::TcpStream::connect(dashboard.local_addr()).unwrap();
        write!(
            stream,
            "GET /blobs/{hash} HTTP/1.1\r\nHost: localhost\r\n{range}Connection: close\r\n\r\n"
        )
        .unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        response
    };
    let get = || request("");
    let hex = hash.to_string();
    let path = |s: &Store| s.dir().join("blobs").join(&hex[..2]).join(&hex);
    let open = || {
        StoreJobs::new(reader.clone(), "fixture").run(
            Job::OpenBlob { request: 1, hash },
            &std::sync::mpsc::channel().0,
        )
    };
    fs::remove_file(path(&server)).unwrap();
    assert!(get().starts_with("HTTP/1.1 404"));
    assert!(matches!(
        open(),
        Msg::BlobOpened {
            request: 1,
            result: Err(_)
        }
    ));
    assert!(!path(&reader).exists());
    fs::write(path(&server), b"corrupt").unwrap();
    assert!(matches!(
        open(),
        Msg::BlobOpened {
            request: 1,
            result: Err(_)
        }
    ));
    assert!(!get().starts_with("HTTP/1.1 200"));
    assert!(!path(&reader).exists());
    fs::write(path(&server), bytes).unwrap();
    assert!(get().ends_with(std::str::from_utf8(bytes).unwrap()));
    fs::write(path(&reader), vec![0; bytes.len()]).unwrap();
    let range = request("Range: bytes=3-7\r\n");
    assert!(range.starts_with("HTTP/1.1 206") && range.ends_with("cross"));
    assert_eq!(fs::read(path(&reader)).unwrap(), bytes);
    fs::write(path(&reader), vec![0; bytes.len()]).unwrap();
    assert!(
        matches!(open(), Msg::BlobOpened { request: 1, result: Ok(text) } if text.trim() == "cross-clone archive")
    );
    assert_eq!(fs::read(path(&reader)).unwrap(), bytes);
    runtime.block_on(upstream.shutdown()).unwrap();
    assert!(get().ends_with(std::str::from_utf8(bytes).unwrap()));
    assert!(
        matches!(open(), Msg::BlobOpened { request: 1, result: Ok(text) } if text.trim() == "cross-clone archive")
    );
    assert_eq!(history(&reader), original);
    assert_eq!(history(&server), original);
    runtime.block_on(dashboard.shutdown()).unwrap();
}

#[cfg(unix)]
#[test]
fn offline_commands() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    ok(d, &["init", "--name", "Example"]);
    let root = ok(d, &["add", "Parent"]);
    let root = root.trim();
    let script = editor(d, "sed 's/Done/Review/' \"$1\" > tmp && mv tmp \"$1\"");
    cmd(d, &["workflow", "new", "review"])
        .env("EDITOR", &script)
        .assert()
        .success();
    cmd(d, &["workflow", "edit", "review"])
        .env("EDITOR", &script)
        .assert()
        .success();
    assert!(ok(d, &["workflow", "ls", "--json"]).contains("Review"));
    let id = ok(
        d,
        &[
            "add",
            "--parent",
            root,
            "--workflow",
            "review",
            "--tag",
            "work",
            "Example",
        ],
    );
    let id = id.trim();
    assert!(ok(d, &["ls", root, "--json"]).contains(id));
    assert!(ok(d, &["tree"]).contains("▱▱▱▱▱ 0/1"));
    ok(d, &["todo", "set", id, "rev", "blocked"]);
    assert!(ok(d, &["todo", "ls", "--view", "blocked", "--tag", "work"]).contains("⊘"));
    ok(d, &["todo", "tick", "@exam"]);
    assert!(ok(d, &["tree"]).contains("▰▰▰▰▰ 1/1"));
    ok(d, &["todo", "cancel", id]);
    ok(d, &["todo", "reopen", id]);
    ok(d, &["link", id, "https://example.org"]);
    let script = editor(d, "printf '\\nbody from editor\\n' >> \"$1\"");
    cmd(d, &["edit", id])
        .env("EDITOR", script)
        .assert()
        .success();
    let shown: Value = serde_json::from_str(&ok(d, &["show", id, "--json"])).unwrap();
    assert!(shown["body"].as_str().unwrap().contains("body from editor"));
    assert_eq!(shown["resources"][0]["url"], "https://example.org");
    assert_eq!(ok(d, &["doctor", "--json"]).trim(), "[]");
    cmd(d, &["rm", root]).assert().code(1);
    ok(d, &["mv", id, "--root"]);
    ok(d, &["mv", id, "--parent", root]);
    ok(d, &["rm", root, "-r"]);
    assert_eq!(ok(d, &["tree", "--json"]).trim(), "[]");
}

#[test]
fn ambiguous_ref_and_bad_usage() {
    let dir = fixture("store-basic");
    cmd(dir.path(), &["show", "01M6PD"])
        .assert()
        .code(1)
        .stderr(contains("01M6PD0RJ7"))
        .stderr(contains("01M6PDA7KK"))
        .stderr(contains("01M6PDACVJ"));
    cmd(dir.path(), &["mv", "01M6PD"]).assert().code(2);
}

#[test]
fn stage_references_and_ascii_progress() {
    let dir = fixture("store-basic");
    let d = dir.path();
    let id = "01M9SY6DNV";
    let show = || serde_json::from_str::<Value>(&ok(d, &["show", id, "--json"])).unwrap();
    let shown = show();
    let stage_id = shown["todo"]["stages"][0]["id"].as_str().unwrap();
    ok(d, &["todo", "set", id, stage_id, "not-started"]);
    ok(d, &["todo", "tick", id, "1"]);
    assert_eq!(show()["todo"]["stages"][0]["status"], "done");
    fs::write(
        d.join(".noted/local.toml"),
        "device = 'test'\n[ui]\nascii = true\n",
    )
    .unwrap();
    assert!(ok(d, &["tree", id]).contains("[~]"));
    assert!(ok(d, &["todo", "ls"]).contains("#.... 1/4"));
}

#[cfg(unix)]
#[test]
fn workflow_editor_rejects_concurrent_change() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    ok(d, &["init"]);
    let script = editor(
        d,
        "printf '\\n# concurrent edit\\n' >> workflows/simple.toml",
    );
    cmd(d, &["workflow", "edit", "simple"])
        .env("EDITOR", script)
        .assert()
        .code(1);
    assert!(
        fs::read_to_string(d.join("workflows/simple.toml"))
            .unwrap()
            .contains("# concurrent edit")
    );
}

#[cfg(unix)]
#[test]
fn workflow_noop_preserves_source_and_journal() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    ok(d, &["init"]);
    let script = editor(d, "cp \"$1\" shown.toml");
    cmd(d, &["workflow", "new", "paper"])
        .env("VISUAL", &script)
        .assert()
        .success();
    let path = d.join("workflows/paper.toml");
    assert!(path.is_file());
    let source = b"# editor notes\nname  =  'Paper'\n\n[[stages]]\nname = 'Review' # final check\n";
    fs::write(&path, source).unwrap();
    ok(d, &["workflow", "ls"]);
    let journal = d.join(".noted/changes.jsonl");
    let before = fs::read(&journal).unwrap();
    cmd(d, &["workflow", "edit", "paper"])
        .env("VISUAL", script)
        .assert()
        .success();
    assert_eq!(fs::read(d.join("shown.toml")).unwrap(), source);
    assert_eq!(fs::read(path).unwrap(), source);
    assert_eq!(fs::read(journal).unwrap(), before);
}

#[test]
fn tree_distinguishes_own_progress_and_subtree_including_cancelled_todos() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    ok(d, &["init"]);
    fs::write(
        d.join("workflows/paper.toml"),
        "name='Paper'\n[[stages]]\nname='Draft'\n[[stages]]\nname='Review'\n",
    )
    .unwrap();
    let note = ok(d, &["add", "Notes"]);
    let parent = ok(
        d,
        &[
            "add",
            "--parent",
            note.trim(),
            "--workflow",
            "paper",
            "Main paper",
        ],
    );
    let child = ok(
        d,
        &[
            "add",
            "--parent",
            parent.trim(),
            "--workflow",
            "paper",
            "Appendix",
        ],
    );
    ok(d, &["todo", "tick", parent.trim()]);
    for (ascii, half, empty) in [(false, "▰▰▱▱▱", "▱▱▱▱▱"), (true, "##...", ".....")]
    {
        fs::write(
            d.join(".noted/local.toml"),
            format!("device='test'\n[ui]\nascii={ascii}\n"),
        )
        .unwrap();
        let tree = ok(d, &["tree"]);
        let icon = if ascii { "[~]" } else { "◐" };
        for output in [&tree, &ok(d, &["todo", "ls", "--view", "all"])] {
            assert!(output.contains(&format!("{icon} {} Main paper", parent.trim())));
        }
        assert!(tree.contains(&format!("Main paper {half} 1/2 (subtree 1/4)")));
        assert!(
            tree.lines()
                .any(|l| l.contains("Notes") && l.ends_with("1/4"))
        );
        ok(d, &["todo", "cancel", child.trim()]);
        let tree = ok(d, &["tree"]);
        assert!(
            tree.lines()
                .any(|l| l.ends_with(&format!("Appendix {empty} 0/2")))
        );
        assert!(
            tree.lines()
                .any(|l| l.ends_with(&format!("Main paper {half} 1/2")))
        );
        let rows: Vec<Value> = serde_json::from_str(&ok(d, &["tree", "--json"])).unwrap();
        assert_eq!(rows[2]["progress"]["total"], 2);
        assert_eq!(rows[2]["rollup"]["total"], 0);
        ok(d, &["todo", "reopen", child.trim()]);
    }
}

#[test]
fn doctor_reports_damaged_documents() {
    let dir = fixture("store-damaged");
    for args in [
        vec!["doctor"],
        vec!["doctor", "--json"],
        vec!["doctor", "--json", "--fix"],
    ] {
        let result = cmd(dir.path(), &args).assert().code(1);
        let out = String::from_utf8_lossy(&result.get_output().stdout);
        for id in [
            "01M7YRRV47",
            "01M81EKCZ9",
            "01M81GWN9J",
            "01M83PPHJ9",
            "01M86CH475",
            "01M86FYZEZ",
            "01M86KCVBV",
            "01M88YXV21",
            "01M892BPMG",
        ] {
            assert!(out.contains(id), "{id}: {out}");
        }
        if args.contains(&"--json") {
            assert_eq!(serde_json::from_str::<Vec<String>>(&out).unwrap().len(), 9);
        }
    }
    let result = cmd(dir.path(), &["doctor", "--json"]).assert().code(1);
    let remaining: Vec<String> = serde_json::from_slice(&result.get_output().stdout).unwrap();
    assert_eq!(remaining.len(), 7);
    assert!(remaining.iter().all(|p| !p.contains("todo.state")));
}

#[cfg(unix)]
#[test]
fn editor_preserves_source_and_retries_same_draft() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    ok(d, &["init"]);
    let id = ok(d, &["add", "Initial"]);
    let id = id.trim();
    let path = d.join(format!("items/{id}.md"));
    let events = d.join(format!("items/{id}.events.jsonl"));
    let original = fs::read(&path).unwrap();
    let log = fs::read(&events).unwrap();
    let script = editor(d, "echo draft > \"$1\"");
    cmd(d, &["edit", id])
        .env("EDITOR", script)
        .assert()
        .code(1)
        .stderr(contains("document"));
    assert_eq!(fs::read(&path).unwrap(), original);
    assert_eq!(fs::read(&events).unwrap(), log);
    let script = editor(
        d,
        "if grep -q '^draft$' \"$1\"; then cat original > \"$1\"; printf '\\nretained\\n' >> \"$1\"; else echo draft > \"$1\"; fi",
    );
    fs::write(d.join("original"), &original).unwrap();
    cmd(d, &["edit", id])
        .env("EDITOR", script)
        .write_stdin("y\n")
        .assert()
        .success();
    assert!(ok(d, &["show", id]).contains("retained"));
    let script = editor(
        d,
        "printf '\\nintervening\\n' >> \"$REAL\"; printf '\\nwould overwrite\\n' >> \"$1\"",
    );
    cmd(d, &["edit", id])
        .env("EDITOR", script)
        .env("REAL", &path)
        .assert()
        .code(1);
    let text = fs::read_to_string(path).unwrap();
    assert!(text.contains("intervening"));
    assert!(!text.contains("would overwrite"));
}

#[cfg(unix)]
#[test]
fn editor_paths_with_spaces_and_quoted_arguments() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    ok(d, &["init"]);
    let id = ok(d, &["add", "Editor test"]);
    let path = d.join("my editor");
    fs::rename(editor(d, "test -f \"$1\""), &path).unwrap();
    cmd(d, &["edit", id.trim()])
        .env("VISUAL", &path)
        .assert()
        .success();
    fs::rename(
        editor(
            d,
            "test \"$1\" = '--wait here'; test \"$2\" = '$(touch unexpected)'; test -f \"$3\"",
        ),
        &path,
    )
    .unwrap();
    cmd(d, &["workflow", "edit", "simple"])
        .env(
            "VISUAL",
            format!("'{}' \"--wait here\" '$(touch unexpected)'", path.display()),
        )
        .assert()
        .success();
    assert!(!d.join("unexpected").exists());
}

#[cfg(unix)]
#[test]
fn stale_item_and_workflow_report_private_exact_drafts() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    ok(d, &["init"]);
    let id = ok(d, &["add", "Draft test"]);
    for (args, path) in [
        (
            vec!["edit", id.trim()],
            d.join(format!("items/{}.md", id.trim())),
        ),
        (
            vec!["workflow", "edit", "simple"],
            d.join("workflows/simple.toml"),
        ),
    ] {
        let original = fs::read(&path).unwrap();
        let script = editor(
            d,
            "printf '\\n# new live version\\n' >> \"$REAL\"; printf '\\n# unsaved\\r\\n' >> \"$1\"; echo \"$1\" > draft-path",
        );
        let rejected = cmd(d, &args)
            .env("VISUAL", script)
            .env("REAL", &path)
            .assert()
            .code(1);
        let retained = fs::read_to_string(d.join("draft-path")).unwrap();
        let retained = Path::new(retained.trim());
        let stderr = String::from_utf8_lossy(&rejected.get_output().stderr);
        assert!(stderr.contains(&format!("draft retained at {}", retained.display())));
        assert_eq!(
            fs::metadata(retained.parent().unwrap())
                .unwrap()
                .permissions()
                .mode()
                & 0o077,
            0
        );
        assert_eq!(
            fs::read(retained).unwrap(),
            [original.as_slice(), b"\n# unsaved\r\n"].concat()
        );
        assert_eq!(
            fs::read(path).unwrap(),
            [original.as_slice(), b"\n# new live version\n"].concat()
        );
    }
}
