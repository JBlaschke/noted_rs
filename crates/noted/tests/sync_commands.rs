//! CLI sync against a real loopback server, including divergent local edits.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use assert_cmd::Command;
use noted_core::{Store, config::LocalConfig};
use noted_server::ServeConfig;
use predicates::prelude::*;
use serde_json::Value;

const TOKEN: &str = "obviously-fake-cli-test-token";

fn noted(dir: &Path, args: &[&str]) -> Command {
    let mut cmd = Command::cargo_bin("noted").unwrap();
    cmd.current_dir(dir)
        .env_remove("NOTED_STORE")
        .env("NOTED_CONFIG", dir.join("unused-config"))
        .arg("-vv")
        .args(args);
    cmd
}

fn run(dir: &Path, args: &[&str], input: &str, code: i32) -> String {
    let result = noted(dir, args)
        .write_stdin(input)
        .assert()
        .code(code)
        .stdout(predicate::str::contains(TOKEN).not())
        .stderr(predicate::str::contains(TOKEN).not());
    String::from_utf8(result.get_output().stdout.clone()).unwrap()
}

fn output(dir: &Path, args: &[&str]) -> String {
    run(dir, args, "", 0)
}

fn snapshot(root: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    let mut entries = BTreeMap::new();
    let mut dirs = vec![root.to_owned()];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let contents = if path.is_dir() {
                dirs.push(path.clone());
                None
            } else {
                Some(fs::read(&path).unwrap())
            };
            entries.insert(path.strip_prefix(root).unwrap().to_owned(), contents);
        }
    }
    entries
}

#[test]
fn preview_without_private_files_reports_no_remote_without_creating_them() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let cfg = noted_core::config::StoreConfig::new(noted_core::ItemId::generate(), "test");
    fs::write(dir.join("noted.toml"), cfg.to_bytes()).unwrap();
    let before = snapshot(dir);
    noted(dir, &["sync", "--dry-run"])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("no remote"));
    assert_eq!(snapshot(dir), before);
}

#[test]
fn preview_after_outside_edit_preserves_both_stores_and_predicts_real_push() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let server_dir = root.join("server");
    let store = Store::init(&server_dir, "preview").unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let server = runtime
        .block_on(noted_server::start(ServeConfig {
            store: store.clone(),
            bind: "127.0.0.1:0".into(),
            config: Default::default(),
            allow_hosts: vec![],
            open_browser: false,
        }))
        .unwrap();
    output(root, &["clone", &server.url(), "clone"]);
    // Bring the server's independent watcher cache up to date before either snapshot.
    store.reconcile().unwrap();
    let local = root.join("clone");
    let doc = "noted.toml";
    let original = fs::read(local.join(doc)).unwrap();
    let draft = [original.as_slice(), b"# from an editor\n"].concat();
    fs::write(local.join(doc), &draft).unwrap();
    let before = snapshot(root);
    let preview = output(&local, &["sync", "--dry-run"]);
    assert!(preview.contains("Pushed noted.toml"));
    assert_eq!(snapshot(root), before);

    // An interrupted base adoption must be projected without consuming its payload.
    let sync_dir = local.join(".noted/sync");
    let checkpoint = serde_json::json!({"store_id": store.config().unwrap().id,
        "path": doc, "target": noted_core::Hash::of(&original), "step": "Adopt"});
    fs::write(sync_dir.join("inflight.json"), checkpoint.to_string()).unwrap();
    fs::write(sync_dir.join("inflight.bytes"), original).unwrap();
    let before = snapshot(root);
    assert_eq!(output(&local, &["sync", "--dry-run"]), preview);
    assert_eq!(snapshot(root), before);
    assert_eq!(
        output(&local, &["sync"]),
        preview.trim_start_matches("dry run\n")
    );
    assert_eq!(fs::read(server_dir.join(doc)).unwrap(), draft);
    assert!(!sync_dir.join("inflight.json").exists());

    store.reconcile().unwrap();
    runtime.block_on(server.shutdown()).unwrap();
    fs::write(local.join(doc), [draft.as_slice(), b"# offline\n"].concat()).unwrap();
    let before = snapshot(root);
    noted(&local, &["sync", "--dry-run"])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("cannot reach the server"));
    assert_eq!(snapshot(root), before);
}

#[test]
fn clone_edit_sync_then_inspect_restore_and_drop() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let server_dir = root.join("server");
    let store = Store::init(&server_dir, "Shared notes").unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let start = |config| {
        runtime
            .block_on(noted_server::start(ServeConfig {
                store: store.clone(),
                bind: "127.0.0.1:0".into(),
                config,
                allow_hosts: vec![],
                open_browser: false,
            }))
            .unwrap()
    };
    let server = start(Default::default());
    let url = server.url();
    output(root, &["clone", &url]);
    let local = root.join("Shared notes");
    assert!(!local.join(".noted/credentials.toml").exists());
    run(root, &["clone", &url, "rejected"], TOKEN, 1);
    runtime.block_on(server.shutdown()).unwrap();
    let server = start(noted_server::ServerConfig {
        tokens: vec![noted_server::config::TokenEntry {
            name: "test".into(),
            sha256: noted_core::Hash::of(TOKEN.as_bytes()).to_string(),
        }],
        ..Default::default()
    });
    let url = server.url();
    output(&local, &["remote", "set", &url]);
    run(root, &["clone", &url, "second"], TOKEN, 0);
    let second = Store::open(&root.join("second")).unwrap();
    assert_eq!(
        noted_sync::state::load_token(&second).unwrap().as_deref(),
        Some(TOKEN)
    );
    run(&local, &["login"], TOKEN, 0);
    let id = output(&local, &["add", "Original title"]);
    let doc = format!("items/{}.md", id.trim());
    let status: Value = serde_json::from_str(&output(&local, &["status", "--json"])).unwrap();
    assert!(
        status["pending"]
            .as_array()
            .unwrap()
            .contains(&Value::from(doc.as_str()))
    );
    assert!(output(&local, &["sync", "--dry-run"]).contains(&doc));
    assert!(!server_dir.join(&doc).exists());
    output(&local, &["sync"]);
    let original = fs::read_to_string(server_dir.join(&doc)).unwrap();
    assert!(original.contains("Original title"));
    for resolution in ["restore", "drop"] {
        let base = fs::read_to_string(local.join(&doc)).unwrap();
        let draft = format!("{base}local {resolution}\n");
        let winner = format!("{base}remote {resolution}\n");
        fs::write(local.join(&doc), &draft).unwrap();
        fs::write(server_dir.join(&doc), &winner).unwrap();
        store.reconcile().unwrap();
        assert!(output(&local, &["sync", "--dry-run"]).contains(&doc));
        assert!(output(&local, &["conflicts"]).is_empty());
        noted(&local, &["sync"]).assert().code(1).stderr(
            predicate::str::contains("noted conflicts show")
                .and(predicate::str::contains(TOKEN).not()),
        );
        let list: Value =
            serde_json::from_str(&output(&local, &["conflicts", "list", "--json"])).unwrap();
        let parked = list[0]["id"].as_str().unwrap();
        assert!(output(&local, &["conflicts"]).contains(parked));
        let show = output(&local, &["conflicts", "show", parked]);
        assert!(show.contains(&draft) && show.contains(&winner));
        output(&local, &["sync"]);
        let merged = fs::read_to_string(server_dir.join(&doc)).unwrap();
        assert!(merged.ends_with(&format!("remote {resolution}\n")));
        output(&local, &["conflicts", resolution, parked]);
        assert_eq!(fs::read_to_string(server_dir.join(&doc)).unwrap(), merged);
        let expected = if resolution == "restore" {
            draft
        } else {
            merged
        };
        assert_eq!(fs::read_to_string(local.join(&doc)).unwrap(), expected);
        output(&local, &["sync"]);
        assert_eq!(fs::read_to_string(server_dir.join(&doc)).unwrap(), expected);
        assert!(output(&local, &["conflicts"]).is_empty());
    }
    let marker = server_dir.join("noted.toml");
    let config = fs::read_to_string(&marker).unwrap();
    fs::write(
        &marker,
        config.replace("Shared notes", "nested/destination"),
    )
    .unwrap();
    noted(root, &["clone", &url])
        .write_stdin(TOKEN)
        .assert()
        .code(1)
        .stderr(predicate::str::contains("specify a clone directory"));
    assert!(!root.join("nested").exists());
    runtime.block_on(server.shutdown()).unwrap();
}

#[test]
fn remote_show_and_status_validate_manual_configuration_before_display() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let store = Store::init(dir, "test").unwrap();
    let path = store.state_dir().join("local.toml");
    let configure = |url: &str| {
        fs::write(&path, format!("device = 'test'\n[remote]\nurl = '{url}'\n")).unwrap();
    };
    let json_status =
        || serde_json::from_str::<Value>(&output(dir, &["status", "--json"])).unwrap();
    assert_eq!(json_status()["remote"], Value::Null);
    assert!(
        output(dir, &["status"])
            .lines()
            .any(|s| s == "remote: none")
    );
    configure("https://EXAMPLE.invalid:443/notes/");
    noted_sync::state::save_token(&store, Some(TOKEN)).unwrap();
    assert_eq!(json_status()["remote"], "https://example.invalid/notes");
    assert!(
        output(dir, &["status"])
            .lines()
            .any(|s| s == "remote: https://example.invalid/notes")
    );
    assert_eq!(
        output(dir, &["remote", "show"]).trim(),
        "https://example.invalid/notes"
    );

    for url in [
        format!("https://example.invalid/notes?token={TOKEN}"),
        format!("https://user:{TOKEN}@example.invalid"),
    ] {
        configure(&url);
        assert!(run(dir, &["remote", "show"], "", 1).is_empty());
    }
    for embedded in [TOKEN.to_owned(), TOKEN.replace('-', "%2d")] {
        configure(&format!("https://example.invalid/{embedded}/notes"));
        noted_sync::state::save_token(&store, Some(TOKEN)).unwrap();
        for args in [&["remote", "show"][..], &["status"], &["status", "--json"]] {
            noted(dir, args).assert().code(1).stdout("").stderr(
                predicate::str::contains("URL contains the bearer token")
                    .and(predicate::str::contains(TOKEN).not())
                    .and(predicate::str::contains(&embedded).not()),
            );
        }
    }
    let escaped = "https://example.invalid/shared%20notes/a%2Fb";
    configure(escaped);
    noted_sync::state::save_token(&store, Some(TOKEN)).unwrap();
    assert_eq!(json_status()["remote"], escaped);

    configure("https://example.invalid/notes");
    fs::write(
        store.state_dir().join("credentials.toml"),
        format!("token = {TOKEN}"),
    )
    .unwrap();
    assert!(run(dir, &["status", "--json"], "", 1).is_empty());

    fs::write(path, format!("[remote]\nurl = '{TOKEN}\n")).unwrap();
    assert!(run(dir, &["remote", "show"], "", 1).is_empty());
}

#[test]
fn remote_changes_preserve_preferences_and_invalidate_credentials() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let store = Store::init(dir, "test").unwrap();
    let url = "https://example.invalid";
    output(dir, &["remote", "set", url]);
    let mut prefs = LocalConfig::load(dir).unwrap();
    prefs.remote.as_mut().unwrap().auto_sync = false;
    prefs.ui.ascii = Some(true);
    prefs.save(dir).unwrap();
    let credentials = store.state_dir().join("credentials.toml");
    fs::write(&credentials, format!("token = '{TOKEN}'")).unwrap();
    assert_eq!(noted_sync::state::load_token(&store).unwrap(), None);
    run(dir, &["login"], TOKEN, 0);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            credentials.metadata().unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    output(dir, &["remote", "set", &format!("{url}/")]);
    assert_eq!(output(dir, &["remote", "show"]).trim(), url);
    assert_eq!(
        noted_sync::state::load_token(&store).unwrap().as_deref(),
        Some(TOKEN)
    );
    output(dir, &["remote", "set", "https://second.invalid"]);
    assert!(!credentials.exists());
    let new = LocalConfig::load(dir).unwrap();
    assert_eq!(new.ui, prefs.ui);
    assert!(!new.remote.unwrap().auto_sync);
    output(dir, &["remote", "remove"]);
    fs::write(&credentials, "token = 'fake-old-token'").unwrap();
    output(dir, &["remote", "remove"]);
    assert!(!credentials.exists());
}
