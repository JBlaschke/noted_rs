//! Schema-2 clone, restore and wire compatibility (§4.7, §11).
use std::collections::BTreeMap;
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::thread;

use noted_core::graph::{Diagnostic, diagnose};
use noted_core::ops::{self, StagesEdit};
use noted_core::{DocPath, Expect, Hash, Index, ItemId, Kind, Store, StoreError};
use noted_server::{RunningServer, ServeConfig};
use noted_sync::{
    BlobPolicy, HttpRemote, Remote, SyncError, SyncOptions, clone_store, conflicts, read_conflict,
    restore_conflict, sync,
};

fn opts() -> SyncOptions {
    SyncOptions {
        actor: "test".into(),
        dry_run: false,
        blobs: BlobPolicy::Eager,
    }
}

fn files(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut out = BTreeMap::new();
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = PathBuf::from(path.file_name().unwrap());
        if path.is_dir() {
            out.extend(files(&path).into_iter().map(|(p, b)| (name.join(p), b)));
        } else {
            out.insert(name, fs::read(path).unwrap());
        }
    }
    out
}

fn copy_tree(src: &Path, dst: &Path) {
    for (path, bytes) in files(src) {
        let path = dst.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
}

fn docs(s: &Store) -> BTreeMap<DocPath, Vec<u8>> {
    s.list()
        .unwrap()
        .into_iter()
        .map(|(p, _)| {
            let bytes = s.read(&p).unwrap().unwrap().0;
            (p, bytes)
        })
        .collect()
}

struct Site {
    root: tempfile::TempDir,
    store: Store,
    remote: HttpRemote,
    running: RunningServer,
}

impl Site {
    fn new(fixture: Option<&str>) -> Self {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("server");
        let store = if let Some(name) = fixture {
            copy_tree(
                &Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../tests/fixtures")
                    .join(name),
                &dir,
            );
            Store::open(&dir).unwrap()
        } else {
            Store::init(&dir, "test").unwrap()
        };
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let running = rt
            .block_on(noted_server::start(ServeConfig {
                store: store.clone(),
                bind: "127.0.0.1:0".into(),
                config: Default::default(),
                allow_hosts: vec![],
                open_browser: false,
            }))
            .unwrap();
        let remote = HttpRemote::new(&running.url(), None).unwrap();
        Self {
            root,
            store,
            remote,
            running,
        }
    }
}

const T3: &str = "01M8RQKVD00000000000000004";

#[test]
fn clone_and_repair_one_finding_of_four() {
    let site = Site::new(Some("store-v12"));
    let client = clone_store(&site.remote, &site.root.path().join("client"), "test").unwrap();
    let before = docs(&site.store);
    assert_eq!(before.len(), 14);
    assert_eq!(docs(&client), before);
    let id: ItemId = T3.parse().unwrap();
    let t3 = DocPath::item(&id);
    let (item, seen) = ops::load_item(&client, &id).unwrap();
    let dangling = Diagnostic::DanglingNeed {
        stage: "s40001".into(),
        need: "zzzzzz".into(),
    };
    let remaining = vec![
        Diagnostic::StartedWhileWaiting {
            stage: "s40002".into(),
        },
        Diagnostic::Cycle {
            stages: vec!["s40002".into(), "s40003".into()],
        },
    ];
    let graph = diagnose(item.todo.as_ref().unwrap());
    assert_eq!(graph, [vec![dangling], remaining.clone()].concat());
    ops::edit_stages(
        &client,
        &id,
        StagesEdit::SetNeeds {
            stage: "s40001".into(),
            needs: vec![],
        },
        Expect::Hash(seen),
        "test",
    )
    .unwrap();
    assert!(
        sync(&client, &site.remote, &opts())
            .unwrap()
            .pending
            .is_empty()
    );
    let after = docs(&site.store);
    assert_eq!(docs(&client), after);
    let (item, _) = ops::load_item(&site.store, &id).unwrap();
    assert_eq!(diagnose(item.todo.as_ref().unwrap()), remaining);
    let columns = site.store.config().unwrap().board.columns;
    let assigned: Vec<_> = columns
        .iter()
        .filter(|name| item.tags.contains(name))
        .collect();
    assert_eq!(assigned, ["doing", "blocked"]);
    assert_eq!(
        before.keys().collect::<Vec<_>>(),
        after.keys().collect::<Vec<_>>()
    );
    assert_eq!(
        after
            .iter()
            .filter_map(|(p, b)| (before[p] != *b).then_some(p))
            .collect::<Vec<_>>(),
        [&t3]
    );
}

#[test]
fn clone_refuses_unknown_protocol_or_actual_schema_at_info() {
    // The last case is a newer server: its store has schema 4 and it supports 4, which this
    // client does not read. The other two state a `max_schema` of 2 that they never reach.
    for (protocol, schema, max_schema, field) in [
        (2, 1, 2, "protocol"),
        (1, 0, 2, "schema"),
        (1, 4, 4, "schema"),
    ] {
        let root = tempfile::tempdir().unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = thread::spawn(move || {
            let mut conn = BufReader::new(listener.accept().unwrap().0);
            let mut line = String::new();
            conn.read_line(&mut line).unwrap();
            assert!(line.starts_with("GET /api/v1/info "));
            loop {
                line.clear();
                assert!(conn.read_line(&mut line).unwrap() > 0);
                if line == "\r\n" {
                    break;
                }
            }
            let body = serde_json::json!({"protocol": protocol, "schema": schema, "max_schema": max_schema, "store_id": ItemId::generate(), "name": "test", "seq": 0, "version": "test"}).to_string();
            write!(conn.get_mut(), "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        });
        let result = clone_store(
            &HttpRemote::new(&url, None).unwrap(),
            &root.path().join("clone"),
            "test",
        );
        assert!(matches!(result, Err(SyncError::Unsupported { what, .. }) if what == field));
        server.join().unwrap();
        assert!(fs::read_dir(root.path()).unwrap().next().is_none());
    }
}

#[test]
fn inconsistent_clone_names_server_and_leaves_destination_as_found() {
    for bad_marker in [false, true] {
        let site = Site::new(None);
        let path = if bad_marker {
            let p = DocPath::config();
            let mut marker = site.store.read(&p).unwrap().unwrap().0;
            marker.extend_from_slice(b"\n[labels]\n");
            fs::write(site.store.dir().join(p.as_str()), marker).unwrap();
            p
        } else {
            let p = DocPath::item(&T3.parse().unwrap());
            fs::write(
                site.store.dir().join(p.as_str()),
                include_bytes!(
                    "../../../tests/fixtures/store-v12/items/01M8RQKVD00000000000000004.md"
                ),
            )
            .unwrap();
            p
        };
        site.store.reconcile().unwrap();
        let dir = site.root.path().join("clone");
        for empty in [false, true] {
            if empty {
                fs::create_dir(&dir).unwrap();
            }
            let error = clone_store(&site.remote, &dir, "test").unwrap_err();
            assert!(
                matches!(&error, SyncError::Inconsistent { path: p, needs: 2, server: true } if *p == path),
                "{error}"
            );
            assert_eq!(dir.exists(), empty);
            if empty {
                assert!(fs::read_dir(&dir).unwrap().next().is_none());
            }
            assert_eq!(
                fs::read_dir(site.root.path()).unwrap().count(),
                1 + usize::from(empty)
            );
        }
    }
}

#[test]
fn restore_of_naturally_parked_lower_marker_writes_nothing() {
    let site = Site::new(None);
    let marker = DocPath::config();
    let client = clone_store(&site.remote, &site.root.path().join("client"), "test").unwrap();
    let mut local = client.config().unwrap();
    local.name = "local".into();
    client
        .write(&marker, &local.to_bytes(), Expect::Any, "test")
        .unwrap();
    let mut remote = site.store.config().unwrap();
    remote.name = "remote".into();
    site.store
        .write(&marker, &remote.to_bytes(), Expect::Any, "test")
        .unwrap();
    raise(&site.store);
    let parks = sync(&client, &site.remote, &opts()).unwrap().parked;
    assert_eq!(parks.len(), 1);
    let id = &parks[0].id;
    assert_eq!(read_conflict(&client, id).unwrap().local, local.to_bytes());
    let before = files(client.dir());
    assert!(matches!(
        restore_conflict(&client, id, "test"),
        Err(SyncError::Store(StoreError::SchemaDown { from: 2, to: 1 }))
    ));
    assert_eq!(conflicts(&client).unwrap(), parks);
    assert_eq!(files(client.dir()), before);
    let dir = client.state_dir().join("conflicts").join(id);
    assert!(!dir.join("restore.json").exists() && !dir.join("restore.before").exists());

    // The open handle retains the store id. Even without a complete working
    // config, its schema declaration rules out staging this restore.
    let live = client.dir().join(marker.as_str());
    for damaged in [
        "schema = 2\n",
        "\u{feff}\"schema\"\t=  0x2 # declared schema\r\n",
    ] {
        fs::write(&live, damaged).unwrap();
        let before = files(client.dir());
        // A sidecar created and then removed would still update the park directory.
        let park_dir = fs::File::open(&dir).unwrap();
        park_dir
            .set_modified(std::time::SystemTime::UNIX_EPOCH)
            .unwrap();
        let modified = park_dir.metadata().unwrap().modified().unwrap();
        assert!(matches!(
            restore_conflict(&client, id, "test"),
            Err(SyncError::Store(StoreError::SchemaDown { from: 2, to: 1 }))
        ));
        assert_eq!(park_dir.metadata().unwrap().modified().unwrap(), modified);
        assert_eq!(files(client.dir()), before);
    }

    // A missing working marker can still be repaired through the open handle.
    fs::remove_file(&live).unwrap();
    restore_conflict(&client, id, "test").unwrap();
    assert_eq!(fs::read(live).unwrap(), local.to_bytes());
    assert!(conflicts(&client).unwrap().is_empty());
}

fn raise(s: &Store) {
    let (_, seen) = s.read(&DocPath::config()).unwrap().unwrap();
    ops::board_init(s, &seen, "test").unwrap();
    assert_eq!(s.config().unwrap().schema, 2);
}

// A loopback relay to place a competing write at a particular request. Both
// endpoints speak their real protocol. Tests use only length-delimited requests.
fn with_relay<T>(
    server: SocketAddr,
    mut forward: impl FnMut(&str) -> bool + Send,
    run: impl FnOnce(String) -> T,
) -> T {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    // Wake the accept loop on unwind as well as on success.
    struct Stop(SocketAddr);
    impl Drop for Stop {
        fn drop(&mut self) {
            let _ = TcpStream::connect(self.0);
        }
    }
    thread::scope(|scope| {
        scope.spawn(move || {
            for connection in listener.incoming() {
                let mut client = BufReader::new(connection.unwrap());
                let mut request = String::new();
                if client.read_line(&mut request).unwrap() == 0 {
                    break;
                }
                let mut headers = String::new();
                let mut length = 0;
                loop {
                    let mut line = String::new();
                    assert!(client.read_line(&mut line).unwrap() > 0);
                    if line == "\r\n" {
                        break;
                    }
                    let (name, value) = line.split_once(':').unwrap();
                    if name.eq_ignore_ascii_case("content-length") {
                        length = value.trim().parse().unwrap();
                    }
                    if !name.eq_ignore_ascii_case("connection")
                        && !name.eq_ignore_ascii_case("host")
                    {
                        headers.push_str(&line);
                    }
                }
                let mut body = vec![0; length];
                client.read_exact(&mut body).unwrap();
                if forward(&request) {
                    let mut upstream = TcpStream::connect(server).unwrap();
                    write!(
                        upstream,
                        "{request}{headers}Host: {server}\r\nConnection: close\r\n\r\n"
                    )
                    .unwrap();
                    upstream.write_all(&body).unwrap();
                    io::copy(&mut upstream, client.get_mut()).unwrap();
                }
            }
        });
        let _stop = Stop(addr);
        run(format!("http://{addr}"))
    })
}

#[test]
fn clone_preserves_a_file_arriving_before_publish() {
    for empty_dir in [true, false] {
        let site = Site::new(None);
        let dst = site.root.path().join("clone");
        let competing = if empty_dir {
            fs::create_dir(&dst).unwrap();
            dst.join("other")
        } else {
            dst.clone()
        };
        with_relay(
            site.running.local_addr(),
            |request| {
                if request.starts_with("GET /api/v1/changes?") {
                    fs::write(&competing, b"competing bytes").unwrap();
                }
                true
            },
            |url| {
                assert!(clone_store(&HttpRemote::new(&url, None).unwrap(), &dst, "test").is_err());
            },
        );
        assert_eq!(fs::read(competing).unwrap(), b"competing bytes");
        if empty_dir {
            assert_eq!(fs::read_dir(&dst).unwrap().count(), 1);
        }
        assert_eq!(fs::read_dir(site.root.path()).unwrap().count(), 2);
    }
}

fn cli(binary: &Path, home: &Path) -> std::process::Command {
    let mut cmd = std::process::Command::new(binary);
    cmd.env_remove("NOTED_CONFIG")
        .env_remove("NOTED_STORE")
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home)
        .stdin(std::process::Stdio::null());
    cmd
}

fn run_old(binary: &Path, root: &Path, store: &Path, args: &[&str], expected: Option<&str>) {
    let result = cli(binary, root)
        .arg("--store")
        .arg(store)
        .args(args)
        .output()
        .unwrap();
    let error = String::from_utf8_lossy(&result.stderr);
    if let Some(fragment) = expected {
        assert_eq!(result.status.code(), Some(1));
        assert!(error.contains(fragment), "{error}");
    } else {
        assert!(result.status.success(), "{error}");
    }
}

fn old_client_new_server(old: &Path) {
    use std::sync::atomic::{AtomicU8, Ordering};
    let site = Site::new(None);
    let root = site.root.path();
    let client = root.join("old-client");
    let mode = AtomicU8::new(0);
    let message = "this store has schema 2; update noted to sync it";
    with_relay(
        site.running.local_addr(),
        |request| {
            if request.starts_with("PUT ") {
                match mode.load(Ordering::SeqCst) {
                    1 => return false,       // an unanswered request
                    2 => raise(&site.store), // info passed; reject the real v1.1 PUT
                    _ => (),
                }
            }
            true
        },
        |url| {
            run_old(old, root, &client, &["clone", &url], None);
            let path = DocPath::workflow("simple").unwrap();
            let original = site.store.read(&path).unwrap().unwrap().0;
            let edit = |comment: &str| {
                let bytes = [original.as_slice(), comment.as_bytes()].concat();
                fs::write(client.join(path.as_str()), &bytes).unwrap();
                bytes
            };
            let agreed = edit("\n# agreed\n");
            run_old(old, root, &client, &["sync"], None);
            assert_eq!(site.store.read(&path).unwrap().unwrap().0, agreed);
            let earlier = edit("\n# no answer\n");
            mode.store(1, Ordering::SeqCst);
            run_old(
                old,
                root,
                &client,
                &["sync"],
                Some("cannot reach the server"),
            );
            let private = client.join(".noted/sync");
            assert!(private.join("inflight.json").exists());
            let info_case = root.join("stopped-at-info");
            copy_tree(&client, &info_case);
            let fresh = edit("\n# later draft\n");
            mode.store(2, Ordering::SeqCst);
            run_old(old, root, &client, &["sync"], Some(message));
            assert!(
                !private.join("inflight.json").exists() && !private.join("inflight.bytes").exists()
            );
            assert_eq!(fs::read(client.join(path.as_str())).unwrap(), fresh);
            assert_eq!(site.store.read(&path).unwrap().unwrap().0, agreed);
            let waiting: serde_json::Value =
                serde_json::from_slice(&fs::read(private.join("unacknowledged.json")).unwrap())
                    .unwrap();
            let attempts = waiting[path.as_str()].as_array().unwrap();
            assert_eq!(attempts.len(), 1);
            assert_eq!(attempts[0]["target"], Hash::of(&earlier).to_string());
            assert_eq!(attempts[0]["expected"], Hash::of(&agreed).to_string());
            for store in [&info_case, &client] {
                let before = files(&store.join(".noted/sync"));
                run_old(old, root, store, &["sync"], Some(message));
                assert_eq!(files(&store.join(".noted/sync")), before);
            }
        },
    );
    run_old(
        old,
        root,
        site.store.dir(),
        &["status"],
        Some("the store has schema 2; this version of noted supports schema 1"),
    );
}

fn new_client_old_server(old: &Path) {
    use std::process::{Child, Stdio};
    use std::time::{Duration, Instant};
    struct Server(Child);
    impl Drop for Server {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let root = tempfile::tempdir().unwrap();
    let server = Store::init(&root.path().join("server"), "test").unwrap();
    let addr = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let mut child = Server(
        cli(old, root.path())
            .arg("--store")
            .arg(server.dir())
            .args(["serve", "--bind", &addr.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let remote = HttpRemote::new(&format!("http://{addr}"), None).unwrap();
    let until = Instant::now() + Duration::from_secs(10);
    while TcpStream::connect(addr).is_err() {
        assert!(
            child.0.try_wait().unwrap().is_none() && Instant::now() < until,
            "v1.1 server did not start"
        );
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(remote.info().unwrap().max_schema, 1);
    let client = clone_store(&remote, &root.path().join("client"), "test").unwrap();
    let p = DocPath::workflow("simple").unwrap();
    let (mut bytes, h) = client.read(&p).unwrap().unwrap();
    bytes.extend_from_slice(b"\n# edited\n");
    client.write(&p, &bytes, Expect::Hash(h), "test").unwrap();
    assert_eq!(sync(&client, &remote, &opts()).unwrap().pushed, 1);
    assert_eq!(server.read(&p).unwrap().unwrap().0, bytes);
    raise(&client);
    // The v1.1 watcher may still be indexing the successful push. Finish that scan
    // under the store lock so the snapshot measures only the refused sync.
    assert!(server.reconcile().unwrap().is_empty());
    let before = files(root.path());
    assert!(matches!(
        sync(&client, &remote, &opts()),
        Err(SyncError::Unsupported {
            what: "server schema",
            found: 2,
            supported: 1
        })
    ));
    assert_eq!(files(root.path()), before);
    assert_eq!(server.config().unwrap().schema, 1);
}

/// Set NOTED_V11 to the absolute path of `noted` built from commit 8816edc.
/// `cargo test --locked -p noted-sync --test schema version_matrix -- --ignored --exact`
#[test]
#[ignore = "requires NOTED_V11, the v1.1 executable built from 8816edc"]
fn version_matrix() {
    let old = PathBuf::from(
        std::env::var_os("NOTED_V11").expect("set NOTED_V11 to the binary built from 8816edc"),
    );
    assert!(old.is_absolute());
    old_client_new_server(&old);
    new_client_old_server(&old);
}

struct OldRun {
    code: Option<i32>,
    out: String,
    err: String,
}

fn run_old_capture(binary: &Path, root: &Path, store: &Path, args: &[&str]) -> OldRun {
    let result = cli(binary, root)
        .arg("--store")
        .arg(store)
        .args(args)
        .output()
        .unwrap();
    let run = OldRun {
        code: result.status.code(),
        out: String::from_utf8_lossy(&result.stdout).into_owned(),
        err: String::from_utf8_lossy(&result.stderr).into_owned(),
    };
    eprintln!(
        "v1.1 {args:?}: exit {:?}\n  stdout: {:?}\n  stderr: {:?}",
        run.code, run.out, run.err
    );
    run
}

/// Set NOTED_V11 to the absolute path of `noted` built from commit 8816edc.
/// `cargo test --locked -p noted-sync --test schema v11_meets_a_file_resource -- --ignored --exact`
#[test]
#[ignore = "requires NOTED_V11, the v1.1 executable built from 8816edc"]
fn v11_meets_a_file_resource() {
    let old = PathBuf::from(
        std::env::var_os("NOTED_V11").expect("set NOTED_V11 to the binary built from 8816edc"),
    );
    assert!(old.is_absolute());
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    fs::create_dir(&home).unwrap();
    let dir = root.path().join("store");
    copy_tree(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/store-basic"),
        &dir,
    );
    let store = Store::open(&dir).unwrap();
    let (id, _) = ops::create_item(
        &store,
        &Index::build(&store).unwrap(),
        ops::NewItem {
            kind: Kind::Note,
            title: "Report".into(),
            ..Default::default()
        },
        "test",
    )
    .unwrap();
    let source = root.path().join("report.bin");
    fs::write(&source, [0u8, 1, 2, 3, 255, 254, 253]).unwrap();
    let file = ops::import_file(&store, &source).unwrap();
    let (_, hash) = ops::load_item(&store, &id).unwrap();
    ops::attach_file(&store, &id, &file, None, Expect::Hash(hash), "test").unwrap();
    assert_eq!(store.config().unwrap().schema, 2);
    let item_doc = DocPath::item(&id);
    let item_bytes = fs::read(dir.join(item_doc.as_str())).unwrap();
    let id = id.to_string();

    // Step 1: the store is schema 2, so v1.1 refuses it at open and nothing changes.
    let refusal = "noted: error: the store has schema 2; this version of noted supports schema 1\n";
    let before = files(&dir);
    for args in [
        vec!["status"],
        vec!["show", &id],
        vec!["ls"],
        vec!["doctor"],
    ] {
        let run = run_old_capture(&old, &home, &dir, &args);
        assert_eq!(run.code, Some(1), "{args:?}");
        assert_eq!(run.err, refusal, "{args:?}");
        assert!(run.out.is_empty(), "{args:?}: {}", run.out);
        assert_eq!(files(&dir), before, "{args:?} changed a file");
    }

    // Step 2: the same item under a schema 1 `noted.toml` that was written by hand. v1.1
    // writes only its own caches under `.noted/`: no document, blob or marker changes.
    let hand = root.path().join("by-hand");
    copy_tree(&dir, &hand);
    fs::write(
        hand.join("noted.toml"),
        include_bytes!("../../../tests/fixtures/store-basic/noted.toml"),
    )
    .unwrap();
    assert_eq!(fs::read(hand.join(item_doc.as_str())).unwrap(), item_bytes);
    let before = files(&hand);
    let untouched = |before: &BTreeMap<PathBuf, Vec<u8>>, what: &str| {
        let after = files(&hand);
        let outside = |m: &BTreeMap<PathBuf, Vec<u8>>| {
            m.iter()
                .filter(|(k, _)| !k.starts_with(".noted"))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect::<BTreeMap<_, _>>()
        };
        assert_eq!(outside(&after), outside(before), "{what} changed a file");
        assert_eq!(
            fs::read(hand.join(item_doc.as_str())).unwrap(),
            item_bytes,
            "{what} rewrote the item"
        );
    };

    let show = run_old_capture(&old, &home, &hand, &["show", &id]);
    assert_eq!(show.code, Some(1));
    assert!(show.out.is_empty(), "{}", show.out);
    assert!(show.err.contains("no item matches"), "{}", show.err);
    untouched(&before, "show");

    let doctor = run_old_capture(&old, &home, &hand, &["doctor"]);
    assert_eq!(doctor.code, Some(1));
    assert_eq!(
        doctor.out,
        format!("{}: resources[0].url: required key is missing\n", item_doc)
    );
    assert!(doctor.err.contains("found 1 problems"), "{}", doctor.err);
    untouched(&before, "doctor");

    let ls = run_old_capture(&old, &home, &hand, &["ls"]);
    assert_eq!(ls.code, Some(0));
    assert!(
        !ls.out.contains(&id) && !ls.out.contains("Report"),
        "{}",
        ls.out
    );
    assert!(ls.out.contains("Cluster operations"), "{}", ls.out);
    untouched(&before, "ls");
}

// --- schema levels (M12, D50): a store at 3, a server at 3 and a server that supports up to 2 ---

// An item of level 3 is a note with a repository resource (`git`). No op creates one yet, so a
// test places it by hand, as an old process or a person with an editor would.
const REPO_ID: &str = "01JF3Z8K4T9XQ2M7N5P6R8S0VW";
const LEVEL_THREE: &str = "+++\nid = \"01JF3Z8K4T9XQ2M7N5P6R8S0VW\"\nkind = \"note\"\ntitle = \"Where the design lives\"\nposition = \"k\"\ncreated = \"2026-12-14T09:30:00Z\"\nupdated = \"2026-12-14T09:40:00Z\"\n\n[[resources]]\nid = \"r4m7qa\"\ngit = \"git@example.org:team/noted_rs.git\"\ngit_ref = \"main\"\ngit_pin = \"4f0b6a5e2d1c93a87b6e5d4c3b2a190807f6e5d4\"\ntitle = \"noted source\"\n+++\n\nA note.\n";
const LEVEL_3_PATH: &str = "items/01JF3Z8K4T9XQ2M7N5P6R8S0VW.md";

fn level_three() -> DocPath {
    DocPath::item(&REPO_ID.parse().unwrap())
}

fn marker_at(s: &Store, from: u32, to: u32) {
    let marker = DocPath::config();
    let (bytes, hash) = s.read(&marker).unwrap().unwrap();
    let text = String::from_utf8(bytes).unwrap();
    assert!(text.contains(&format!("schema = {from}")));
    let text = text.replace(&format!("schema = {from}"), &format!("schema = {to}"));
    s.write(&marker, text.as_bytes(), Expect::Hash(hash), "test")
        .unwrap();
}

#[test]
fn a_store_at_schema_three_clones_and_syncs_with_a_server_that_says_three() {
    let site = Site::new(Some("store-v12"));
    marker_at(&site.store, 2, 3);
    let info = site.remote.info().unwrap();
    assert_eq!((info.schema, info.max_schema), (3, 3));
    assert!(site.store.inconsistent_docs().unwrap().is_empty());

    let client = clone_store(&site.remote, &site.root.path().join("client"), "test").unwrap();
    assert_eq!(client.config().unwrap().schema, 3);
    assert_eq!(docs(&client), docs(&site.store));
    assert!(
        sync(&client, &site.remote, &opts())
            .unwrap()
            .pending
            .is_empty()
    );

    // A change each way; the marker stays at 3 and nothing is raised or lowered.
    let marker = site.store.read(&DocPath::config()).unwrap().unwrap().0;
    let renamed = |store: &Store, id: &str, title: &str| {
        let id: ItemId = id.parse().unwrap();
        let (_, hash) = ops::load_item(store, &id).unwrap();
        ops::update_item(
            store,
            &id,
            ops::ItemPatch {
                title: Some(title.into()),
                ..Default::default()
            },
            Expect::Hash(hash),
            "test",
        )
        .unwrap();
    };
    renamed(
        &client,
        "01M8RQKSEG0000000000000002",
        "changed on the client",
    );
    assert!(
        sync(&client, &site.remote, &opts())
            .unwrap()
            .pending
            .is_empty()
    );
    renamed(
        &site.store,
        "01M8RQKZA00000000000000008",
        "changed on the server",
    );
    assert!(
        sync(&client, &site.remote, &opts())
            .unwrap()
            .pending
            .is_empty()
    );
    assert_eq!(docs(&client), docs(&site.store));
    assert_eq!(
        site.store.read(&DocPath::config()).unwrap().unwrap().0,
        marker
    );
    assert_eq!(client.config().unwrap().schema, 3);

    // A doc of level 3 goes both ways under a marker that says 3.
    client
        .write(
            &level_three(),
            LEVEL_THREE.as_bytes(),
            Expect::Absent,
            "test",
        )
        .unwrap();
    assert!(
        sync(&client, &site.remote, &opts())
            .unwrap()
            .pending
            .is_empty()
    );
    assert_eq!(
        site.store.read(&level_three()).unwrap().unwrap().0,
        LEVEL_THREE.as_bytes()
    );
    let second = clone_store(&site.remote, &site.root.path().join("second"), "test").unwrap();
    assert_eq!(docs(&second), docs(&site.store));
    assert!(second.inconsistent_docs().unwrap().is_empty());
}

#[test]
fn a_level_three_doc_under_a_server_at_schema_two_is_inconsistent_there() {
    let site = Site::new(Some("store-v12"));
    let client = clone_store(&site.remote, &site.root.path().join("client"), "test").unwrap();
    fs::write(site.store.dir().join(level_three().as_str()), LEVEL_THREE).unwrap();
    site.store.reconcile().unwrap();
    let before = docs(&client);
    let message = format!(
        "{LEVEL_3_PATH} needs schema 3; the server store needs a version of noted that has repositories before `noted doctor --fix` can raise it"
    );

    let dir = site.root.path().join("second");
    let error = clone_store(&site.remote, &dir, "test").unwrap_err();
    assert!(
        matches!(&error, SyncError::Inconsistent { path, needs: 3, server: true } if *path == level_three()),
        "{error}"
    );
    assert_eq!(error.to_string(), message);
    assert!(!dir.exists());

    let error = sync(&client, &site.remote, &opts()).unwrap_err();
    assert!(
        matches!(&error, SyncError::Inconsistent { path, needs: 3, server: true } if *path == level_three()),
        "{error}"
    );
    assert_eq!(error.to_string(), message);
    assert_eq!(docs(&client), before);

    // `noted doctor --fix` on the server store raises it, and the next round carries the doc.
    ops::raise_schema(&site.store, "test").unwrap().unwrap();
    assert_eq!(site.store.config().unwrap().schema, 3);
    assert!(
        sync(&client, &site.remote, &opts())
            .unwrap()
            .pending
            .is_empty()
    );
    assert_eq!(client.config().unwrap().schema, 3);
    assert_eq!(docs(&client), docs(&site.store));
    assert_eq!(
        client.read(&level_three()).unwrap().unwrap().0,
        LEVEL_THREE.as_bytes()
    );
}

#[test]
fn a_level_three_doc_under_a_local_store_at_schema_two_is_inconsistent_here() {
    let site = Site::new(Some("store-v12"));
    let client = clone_store(&site.remote, &site.root.path().join("client"), "test").unwrap();
    fs::write(client.dir().join(level_three().as_str()), LEVEL_THREE).unwrap();
    client.reconcile().unwrap();
    let before = docs(&site.store);
    let message = format!(
        "{LEVEL_3_PATH} needs schema 3; the local store needs a version of noted that has repositories before `noted doctor --fix` can raise it"
    );

    let error = sync(&client, &site.remote, &opts()).unwrap_err();
    assert!(
        matches!(&error, SyncError::Inconsistent { path, needs: 3, server: false } if *path == level_three()),
        "{error}"
    );
    assert_eq!(error.to_string(), message);
    assert_eq!(docs(&site.store), before);

    ops::raise_schema(&client, "test").unwrap().unwrap();
    assert_eq!(client.config().unwrap().schema, 3);
    assert!(
        sync(&client, &site.remote, &opts())
            .unwrap()
            .pending
            .is_empty()
    );
    assert_eq!(site.store.config().unwrap().schema, 3);
    assert_eq!(
        site.store.read(&level_three()).unwrap().unwrap().0,
        LEVEL_THREE.as_bytes()
    );
    assert_eq!(docs(&client), docs(&site.store));
}

struct Served {
    requests: Vec<String>,
    headers: Vec<String>,
}

// A server that answers every request with `body` as its `/api/v1/info` and records what it was
// sent: the request lines and the header lines (lower-cased).
fn with_info_server<T>(body: &str, run: impl FnOnce(String) -> T) -> (T, Served) {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let addr = listener.local_addr().unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    struct Stop(Arc<AtomicBool>);
    impl Drop for Stop {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }
    let served = Arc::new(Mutex::new((Vec::new(), Vec::new())));
    let out = thread::scope(|scope| {
        let (flag, record) = (stop.clone(), served.clone());
        scope.spawn(move || {
            while !flag.load(Ordering::SeqCst) {
                let Ok((conn, _)) = listener.accept() else {
                    thread::sleep(std::time::Duration::from_millis(2));
                    continue;
                };
                conn.set_nonblocking(false).unwrap();
                let mut conn = BufReader::new(conn);
                let mut line = String::new();
                if conn.read_line(&mut line).unwrap() == 0 {
                    continue;
                }
                record.lock().unwrap().0.push(line.trim_end().to_string());
                loop {
                    line.clear();
                    assert!(conn.read_line(&mut line).unwrap() > 0);
                    if line == "\r\n" {
                        break;
                    }
                    record.lock().unwrap().1.push(line.trim_end().to_lowercase());
                }
                write!(conn.get_mut(), "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            }
        });
        let _stop = Stop(stop.clone());
        run(format!("http://{addr}"))
    });
    let (requests, headers) = served.lock().unwrap().clone();
    (out, Served { requests, headers })
}

#[test]
fn an_m12_client_at_schema_three_stops_against_a_server_that_supports_up_to_two() {
    let site = Site::new(Some("store-v12"));
    let client = clone_store(&site.remote, &site.root.path().join("client"), "test").unwrap();
    assert!(
        sync(&client, &site.remote, &opts())
            .unwrap()
            .pending
            .is_empty()
    );
    // A level-3 doc that is already on disk, and `noted doctor --fix`, raise the local store to 3.
    fs::write(client.dir().join(level_three().as_str()), LEVEL_THREE).unwrap();
    client.reconcile().unwrap();
    ops::raise_schema(&client, "test").unwrap().unwrap();
    assert_eq!(client.config().unwrap().schema, 3);
    let body = serde_json::json!({
        "protocol": 1,
        "schema": 2,
        "max_schema": 2,
        "store_id": client.config().unwrap().id,
        "name": "test",
        "seq": 0,
        "version": "test",
    })
    .to_string();
    let local = files(client.dir());
    let remote = docs(&site.store);

    let (result, served) = with_info_server(&body, |url| {
        sync(&client, &HttpRemote::new(&url, None).unwrap(), &opts())
    });
    let error = result.unwrap_err();
    assert!(matches!(
        error,
        SyncError::Unsupported {
            what: "server schema",
            found: 3,
            supported: 2
        }
    ));
    assert_eq!(
        error.to_string(),
        "the local store has schema 3; the server supports up to 2; update the server"
    );
    // One request, the one for `info`: nothing was pulled or pushed, and the cursor, the bases
    // and every other byte of the local store are as they were.
    assert_eq!(served.requests, ["GET /api/v1/info HTTP/1.1"]);
    assert!(served.headers.contains(&"noted-schema: 3".to_string()));
    assert_eq!(files(client.dir()), local);
    assert_eq!(docs(&site.store), remote);

    // A server so old that it states no `max_schema` counts as one.
    let mut old: serde_json::Value = serde_json::from_str(&body).unwrap();
    old.as_object_mut().unwrap().remove("max_schema");
    let (result, served) = with_info_server(&old.to_string(), |url| {
        sync(&client, &HttpRemote::new(&url, None).unwrap(), &opts())
    });
    assert_eq!(
        result.unwrap_err().to_string(),
        "the local store has schema 3; the server supports up to 1; update the server"
    );
    assert_eq!(served.requests, ["GET /api/v1/info HTTP/1.1"]);
    assert_eq!(files(client.dir()), local);
}

// An older build (v1.2, before M12) meets a store at schema 3 and a server that holds one.
// Set NOTED_V12 to the absolute path of `noted` built from commit bcb8cb4, the last one before M12.
// `cargo test --locked -p noted-sync --test schema v12_meets_a_repository -- --ignored --exact`
#[test]
#[ignore = "requires NOTED_V12, the v1.2 executable built from bcb8cb4 (the last commit before M12)"]
fn v12_meets_a_repository() {
    let old = PathBuf::from(
        std::env::var_os("NOTED_V12").expect("set NOTED_V12 to the binary built from bcb8cb4"),
    );
    assert!(old.is_absolute());
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    fs::create_dir(&home).unwrap();

    // Step 1: a store at 3 with a repository. Every command of the older build refuses at open,
    // with its one sentence, and nothing under the store changes.
    let dir = root.path().join("store");
    copy_tree(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/store-v12"),
        &dir,
    );
    let store = Store::open(&dir).unwrap();
    marker_at(&store, 2, 3);
    fs::write(dir.join(level_three().as_str()), LEVEL_THREE).unwrap();
    store.reconcile().unwrap();
    assert!(store.inconsistent_docs().unwrap().is_empty());
    let refusal =
        "noted: error: the store has schema 3; this version of noted supports schemas 1 and 2\n";
    let before = files(&dir);
    for args in [
        vec!["status"],
        vec!["show", REPO_ID],
        vec!["ls"],
        vec!["doctor"],
        vec!["sync"],
    ] {
        let run = run_old_capture(&old, &home, &dir, &args);
        assert_eq!(run.code, Some(1), "{args:?}");
        assert_eq!(run.err, refusal, "{args:?}");
        assert!(run.out.is_empty(), "{args:?}: {}", run.out);
        assert_eq!(files(&dir), before, "{args:?} changed a file");
    }

    // Step 2: the older client has a store at 2 and the server goes to 3. Its request states
    // schema 2, the server answers 400 before anything else, and the client's cursor, bases and
    // documents are as they were.
    let site = Site::new(Some("store-v12"));
    let client = site.root.path().join("old-client");
    run_old(&old, &home, &client, &["clone", &site.running.url()], None);
    marker_at(&site.store, 2, 3);
    fs::write(site.store.dir().join(level_three().as_str()), LEVEL_THREE).unwrap();
    site.store.reconcile().unwrap();
    let served = docs(&site.store);
    let local = files(&client);
    let sync_state = |client: &Path| {
        let state = client.join(".noted/sync");
        if state.exists() {
            files(&state)
        } else {
            BTreeMap::new()
        }
    };
    let state = sync_state(&client);
    let run = run_old_capture(&old, &home, &client, &["sync"]);
    assert_eq!(run.code, Some(1));
    assert!(
        run.err
            .contains("this store has schema 3; update noted to sync it"),
        "{}",
        run.err
    );
    assert_eq!(sync_state(&client), state);
    let after = files(&client);
    let outside = |m: &BTreeMap<PathBuf, Vec<u8>>| {
        m.iter()
            .filter(|(k, _)| !k.starts_with(".noted"))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect::<BTreeMap<_, _>>()
    };
    assert_eq!(outside(&after), outside(&local), "a document changed");
    assert_eq!(docs(&site.store), served);
}

#[test]
fn a_link_with_a_stray_git_ref_leaves_a_schema_two_store_consistent_and_travels_byte_for_byte() {
    let stray = LEVEL_THREE.replace(
        "git = \"git@example.org:team/noted_rs.git\"\ngit_ref = \"main\"\ngit_pin = \"4f0b6a5e2d1c93a87b6e5d4c3b2a190807f6e5d4\"\ntitle = \"noted source\"\n",
        "url = \"https://example.org/\"\ntitle = \"site\"\ngit_pin = \"zz\"\ngit_ref = \"main\"\n",
    );
    assert_ne!(stray, LEVEL_THREE);
    let site = Site::new(Some("store-v12"));
    let client = clone_store(&site.remote, &site.root.path().join("client"), "test").unwrap();
    assert_eq!(client.config().unwrap().schema, 2);
    client
        .write(&level_three(), stray.as_bytes(), Expect::Absent, "test")
        .unwrap();
    assert!(client.inconsistent_docs().unwrap().is_empty());
    assert!(client.inconsistent_levels().unwrap().is_empty());

    assert!(
        sync(&client, &site.remote, &opts())
            .unwrap()
            .pending
            .is_empty()
    );
    assert_eq!(
        site.store.read(&level_three()).unwrap().unwrap().0,
        stray.as_bytes()
    );
    assert!(site.store.inconsistent_docs().unwrap().is_empty());
    let second = clone_store(&site.remote, &site.root.path().join("second"), "test").unwrap();
    assert_eq!(docs(&second), docs(&site.store));
    assert!(second.inconsistent_docs().unwrap().is_empty());
    assert_eq!(
        (
            site.store.config().unwrap().schema,
            client.config().unwrap().schema,
            second.config().unwrap().schema
        ),
        (2, 2, 2)
    );
}
