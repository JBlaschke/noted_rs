//! Opt-in browser checks: Chromium over the DevTools protocol against real servers on copies of
//! the fixtures, started here. `dashboard_screenshots` runs the v1.1 checks of WP-84 and
//! `browser_m9` the named checks of `DESIGN.md` §11 "Browser"; both are `browser.mjs`.
//!
//! Set `CHROME_BIN` to use another Chromium than Google Chrome on macOS. Set `BROWSER_ONLY` to a
//! regular expression to run only the `browser_m9` checks whose names match it, and
//! `BROWSER_REPEAT` to a whole number from 1 to 100 to run each of them that many times (a hunt
//! for a flake; the names then end in ` #1`, ` #2`, …).
use std::{fs, path::Path, process::Command};

use noted_core::{Expect, Index, Kind, StageStatus, Store, ops};
use noted_server::{ServeConfig, ServerConfig};
use serde_json::json;

fn copy_tree(src: &Path, dest: &Path) {
    fs::create_dir_all(dest).unwrap();
    for entry in fs::read_dir(src).unwrap() {
        let entry = entry.unwrap();
        let path = dest.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &path);
        } else {
            fs::copy(entry.path(), path).unwrap();
        }
    }
}

#[tokio::test]
#[ignore = "requires locally installed headless Chrome and Node with ES modules"]
async fn dashboard_screenshots() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let temp = tempfile::tempdir().unwrap();
    copy_tree(&root.join("../../tests/fixtures/store-basic"), temp.path());
    let store = Store::open(temp.path()).unwrap();
    // Expose the Sync page; viewing its status does not contact the remote.
    fs::write(
        store.state_dir().join("local.toml"),
        "device='browser'\n[remote]\nurl='http://127.0.0.1:1'\nauto_sync=false\n",
    )
    .unwrap();
    let mut parent = "01M9SY6DNVZS8JAG15ZS5YMNRZ".parse().unwrap();
    for depth in 0..8 {
        let child = ops::NewItem {
            kind: Kind::Note,
            title: "unbroken".repeat(22),
            place: ops::Placement::Last(Some(parent)),
            tags: vec![],
            body: if depth == 7 {
                "\nleft\0right\rsolo\r\nnext\nliteral \\0 and �".into()
            } else {
                String::new()
            },
            workflow: None,
            due: None,
            ..Default::default()
        };
        (parent, _) =
            ops::create_item(&store, &Index::build(&store).unwrap(), child, "test").unwrap();
    }
    let server = noted_server::start(ServeConfig {
        store,
        bind: "127.0.0.1:0".into(),
        config: ServerConfig {
            users: vec![noted_server::config::UserEntry {
                name: "browser".into(),
                password_hash: noted_server::auth::hash_password("fake-test-password").unwrap(),
            }],
            ..ServerConfig::default()
        },
        allow_hosts: vec![],
        open_browser: false,
    })
    .await
    .unwrap();
    let url = server.url();
    let body_file = temp.path().join(format!("items/{parent}.md"));
    let profile = tempfile::tempdir().unwrap();
    let status = tokio::task::spawn_blocking(move || {
        Command::new("node")
            .arg(root.join("tests/browser.mjs"))
            .arg(url)
            .arg(profile.path())
            .arg(root.join("../../target/dashboard-screenshots"))
            .arg(parent.to_string())
            .arg(body_file)
            .status()
            .unwrap()
    })
    .await
    .unwrap();
    server.shutdown().await.unwrap();
    assert!(status.success());
}

struct Running {
    name: String,
    origin: String,
    dir: tempfile::TempDir,
    server: noted_server::RunningServer,
}

/// Starts a server on `store`, reached as `NAME.localhost:PORT` so that every server has its own
/// cookies and its own `localStorage` in the one browser profile.
async fn start(name: &str, dir: tempfile::TempDir, store: Store) -> Running {
    let server = noted_server::start(ServeConfig {
        store,
        bind: "127.0.0.1:0".into(),
        config: ServerConfig {
            users: vec![noted_server::config::UserEntry {
                name: "browser".into(),
                password_hash: noted_server::auth::hash_password("fake-test-password").unwrap(),
            }],
            ..ServerConfig::default()
        },
        allow_hosts: vec![],
        open_browser: false,
    })
    .await
    .unwrap();
    let port = server
        .url()
        .trim_end_matches('/')
        .rsplit(':')
        .next()
        .unwrap()
        .to_string();
    Running {
        name: name.into(),
        origin: format!("http://{name}.localhost:{port}"),
        dir,
        server,
    }
}

/// Notes made for the input matrix of the CSP checks: one per cell (`take('csp')` in `browser.mjs`, once for
/// each `csp-input.*` check that runs). A whole run of 845 checks takes 800 of them (measured; `browser.mjs`
/// prints the count at the end as `NOTE pool notes used`). When they run out, every later cell fails with
/// "the pool of notes that browser.rs made on csp is used up … raise the note count of that server in browser.rs"; raise this
/// number when the matrix grows.
const CSP_NOTES: usize = 900;

/// The items of the `parent.tree.*` and `stages.page.*` checks (WP-161), on a copy of `store-v12`
/// with no repository: a chain "Tree root A" › "Tree branch B" › "Tree twig C" › "Tree leaf D"
/// (a closed branch for every item outside it), and for every run of a check (`BROWSER_REPEAT`)
/// items that a check moves or saves once: "Tree mover NN" at the top level, "Stage todo NN"
/// from `onboarding`, "History todo NN" whose first stage is in progress, and "One stage todo
/// NN" with its own stages (the one stage "Done").
fn m11_store(store: &Store, repeat: usize) {
    let create = |new: ops::NewItem| {
        ops::create_item(store, &Index::build(store).unwrap(), new, "test")
            .unwrap()
            .0
    };
    let mut parent = None;
    for title in ["Tree root A", "Tree branch B", "Tree twig C", "Tree leaf D"] {
        parent = Some(create(ops::NewItem {
            kind: Kind::Note,
            title: title.into(),
            place: ops::Placement::Last(parent),
            ..ops::NewItem::default()
        }));
    }
    for i in 1..=10 * repeat {
        create(ops::NewItem {
            kind: Kind::Note,
            title: format!("Tree mover {i:02}"),
            ..ops::NewItem::default()
        });
    }
    let todo = |title: String, own_stages: bool| ops::NewItem {
        kind: Kind::Todo,
        title,
        workflow: (!own_stages).then(|| "onboarding".into()),
        own_stages,
        ..ops::NewItem::default()
    };
    for i in 1..=10 * repeat {
        create(todo(format!("Stage todo {i:02}"), false));
    }
    for i in 1..=2 * repeat {
        let id = create(todo(format!("History todo {i:02}"), false));
        let (item, hash) = ops::load_item(store, &id).unwrap();
        let first = item.todo.unwrap().stages[0].id.clone();
        ops::set_stage(
            store,
            &id,
            &first,
            StageStatus::InProgress,
            Expect::Hash(hash),
            "test",
        )
        .unwrap();
    }
    for i in 1..=2 * repeat {
        create(todo(format!("One stage todo {i:02}"), true));
    }
}

/// Every check of `DESIGN.md` §11 "Browser" on copies of `store-v12` and `store-basic`.
#[tokio::test]
#[ignore = "requires locally installed headless Chrome and Node with ES modules"]
async fn browser_m9() {
    // The rule of `browser.mjs`, checked first because the setup below takes more than a minute.
    if let Ok(n) = std::env::var("BROWSER_REPEAT") {
        let whole = n.bytes().all(|b| b.is_ascii_digit()) && !n.starts_with('0');
        assert!(
            n.is_empty() || (whole && n.parse::<u32>().is_ok_and(|v| v <= 100)),
            "BROWSER_REPEAT {n:?} is not a whole number from 1 to 100"
        );
    }
    // Each run of a check takes its own flow todo, so a repeated run needs that many sets of them.
    let repeat = std::env::var("BROWSER_REPEAT")
        .ok()
        .and_then(|n| n.parse::<usize>().ok())
        .unwrap_or(1);
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let fixtures = root.join("../../tests/fixtures");
    let temp = tempfile::tempdir().unwrap();
    let mut servers = Vec::new();
    // One server per group of checks: each has its own store, cookies and `localStorage`.
    for name in [
        "layout", "editor", "preview", "board", "item", "nojs", "flow", "csp", "m10", "m11",
    ] {
        let dir = tempfile::tempdir().unwrap();
        copy_tree(&fixtures.join("store-v12"), dir.path());
        if name == "preview" || name == "layout" {
            // A NUL in a stage note: the textarea shows it as `\0`, the preview as U+FFFD.
            let path = dir.path().join("items/01M8RQKSEG0000000000000002.md");
            let text = fs::read_to_string(&path).unwrap();
            assert!(text.contains("note = \"Waiting for the project code\""));
            fs::write(
                &path,
                text.replace(
                    "note = \"Waiting for the project code\"",
                    "note = \"Before\\u0000after\"",
                ),
            )
            .unwrap();
        }
        let store = Store::open(dir.path()).unwrap();
        if name == "editor" || name == "nojs" {
            for i in 1..=64 {
                let note = ops::NewItem {
                    kind: Kind::Note,
                    title: format!("Pool note {i:02}"),
                    body: format!("Pool {i:02} first line.\nSecond line."),
                    ..ops::NewItem::default()
                };
                ops::create_item(&store, &Index::build(&store).unwrap(), note, "test").unwrap();
            }
        }
        if name == "flow" {
            // Twelve todos with three stages each, for every run of a check (`BROWSER_REPEAT`):
            // the todo list's advance buttons.
            for i in 1..=12 * repeat {
                let todo = ops::NewItem {
                    kind: Kind::Todo,
                    title: format!("Flow todo {i:02}"),
                    workflow: Some("onboarding".into()),
                    ..ops::NewItem::default()
                };
                ops::create_item(&store, &Index::build(&store).unwrap(), todo, "test").unwrap();
            }
        }
        if name == "csp" {
            // One note per cell of the input matrix, each with the same three lines.
            for i in 1..=CSP_NOTES {
                let note = ops::NewItem {
                    kind: Kind::Note,
                    title: format!("Pool note {i:02}"),
                    body: "one two three\nfour five six\nseven eight nine".into(),
                    ..ops::NewItem::default()
                };
                ops::create_item(&store, &Index::build(&store).unwrap(), note, "test").unwrap();
            }
        }
        if name == "m11" {
            m11_store(&store, repeat);
        }
        servers.push(start(name, dir, store).await);
    }
    let dir = tempfile::tempdir().unwrap();
    copy_tree(&fixtures.join("store-basic"), dir.path());
    let store = Store::open(dir.path()).unwrap();
    servers.push(start("basic", dir, store).await);

    let output = root.join("../../target/wp118b");
    fs::create_dir_all(&output).unwrap();
    let config = json!({
        "mode": "m9",
        "servers": servers
            .iter()
            .map(|s| (s.name.clone(), json!({"origin": s.origin, "store": s.dir.path()})))
            .collect::<serde_json::Map<_, _>>(),
        "output": fs::canonicalize(&output).unwrap(),
        "profile": temp.path().join("profile"),
        "only": std::env::var("BROWSER_ONLY").unwrap_or_default(),
    });
    let config_path = temp.path().join("browser-config.json");
    fs::write(&config_path, config.to_string()).unwrap();
    let ok = tokio::task::spawn_blocking(move || {
        Command::new("node")
            .arg(root.join("tests/browser.mjs"))
            .arg(config_path)
            .status()
            .unwrap()
            .success()
    })
    .await
    .unwrap();
    for running in servers {
        running.server.shutdown().await.unwrap();
    }
    assert!(
        ok,
        "browser checks failed; see the list of failed checks above"
    );
}
