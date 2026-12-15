//! Opt-in dashboard checks using the same server and fixture as a local deployment.
use std::{fs, path::Path, process::Command};

use noted_core::{Index, Kind, Store, ops};
use noted_server::{ServeConfig, ServerConfig};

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
