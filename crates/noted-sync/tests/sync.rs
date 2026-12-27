use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::path::Path;

use noted_core::config::{LocalConfig, StoreConfig};
use noted_core::ops::{self, ItemPatch, NewItem};
use noted_core::{
    BlobMeta, DocPath, Expect, Hash, Index, Item, ItemId, Kind, StageStatus, Store, Workflow,
    limits, proto,
};
use noted_server::{RunningServer, ServeConfig};
use noted_sync::state::{SyncState, load_token, read_base, save_token};
use noted_sync::*;

const MARKER: &[u8] = include_bytes!("../../../tests/fixtures/store-basic/noted.toml");
const NOTE: &[u8] =
    include_bytes!("../../../tests/fixtures/store-basic/items/01M6DN6WYECRE402J5P3RY7C9J.md");

fn options() -> SyncOptions {
    SyncOptions {
        dry_run: false,
        blobs: BlobPolicy::Eager,
        actor: "laptop".into(),
    }
}

struct Site {
    dir: tempfile::TempDir,
    server: Store,
    remote: HttpRemote,
    running: Option<RunningServer>,
    runtime: tokio::runtime::Runtime,
}

impl Site {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("server");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("noted.toml"), MARKER).unwrap();
        let server = Store::open(&root).unwrap();
        write(
            &server,
            &DocPath::workflow("simple").unwrap(),
            &Workflow::simple().to_bytes(),
        );
        Self::start(dir, server)
    }

    fn fixture(name: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("server");
        let source = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures")
            .join(name);
        for (relative, bytes) in tree(&source) {
            let file = root.join(relative);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, bytes).unwrap();
        }
        let server = Store::open(&root).unwrap();
        Self::start(dir, server)
    }

    fn start(dir: tempfile::TempDir, server: Store) -> Self {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let running = runtime
            .block_on(noted_server::start(ServeConfig {
                store: server.clone(),
                bind: "127.0.0.1:0".into(),
                config: Default::default(),
                allow_hosts: vec![],
                open_browser: false,
            }))
            .unwrap();
        let remote = HttpRemote::new(&running.url(), None).unwrap();
        Self {
            dir,
            server,
            remote,
            running: Some(running),
            runtime,
        }
    }

    fn clone(&self, name: &str) -> Store {
        clone_store(&self.remote, &self.dir.path().join(name), name).unwrap()
    }

    fn rebuild_server(&mut self, change_files: impl FnOnce(&Path)) {
        let running = self.running.take().unwrap();
        let bind = running.local_addr().to_string();
        self.runtime.block_on(running.shutdown()).unwrap();
        let root = self.server.dir().to_owned();
        fs::rename(root.join(".noted"), self.dir.path().join("old-state")).unwrap();
        change_files(&root);
        self.server = Store::open(&root).unwrap();
        let server = self
            .runtime
            .block_on(noted_server::start(ServeConfig {
                store: self.server.clone(),
                bind,
                config: Default::default(),
                allow_hosts: vec![],
                open_browser: false,
            }))
            .unwrap();
        self.remote = HttpRemote::new(&server.url(), None).unwrap();
        self.running = Some(server);
    }
}

impl Drop for Site {
    fn drop(&mut self) {
        if let Some(server) = self.running.take() {
            self.runtime.block_on(server.shutdown()).unwrap();
        }
    }
}

fn write(s: &Store, p: &DocPath, b: &[u8]) {
    s.write(p, b, Expect::Any, "test").unwrap();
}
fn bytes(s: &Store, p: &DocPath) -> Vec<u8> {
    s.read(p).unwrap().unwrap().0
}
fn docs(s: &Store) -> BTreeMap<DocPath, Vec<u8>> {
    s.list()
        .unwrap()
        .into_iter()
        .map(|(p, _)| {
            let b = bytes(s, &p);
            (p, b)
        })
        .collect()
}
fn tree(root: &Path) -> BTreeMap<String, Vec<u8>> {
    fn visit(root: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for e in fs::read_dir(dir).unwrap() {
            let path = e.unwrap().path();
            if path.is_dir() {
                visit(root, &path, out);
            } else {
                out.insert(
                    path.strip_prefix(root).unwrap().to_str().unwrap().into(),
                    fs::read(path).unwrap(),
                );
            }
        }
    }
    let mut out = BTreeMap::new();
    visit(root, root, &mut out);
    out
}
fn note(body: &str) -> (DocPath, Vec<u8>) {
    let mut item = Item::parse(NOTE).unwrap();
    item.body = body.into();
    (DocPath::item(&item.id), item.to_bytes())
}
fn name(n: &str) -> Vec<u8> {
    let mut config = StoreConfig::parse(MARKER).unwrap();
    config.name = n.into();
    config.to_bytes()
}
fn blob(s: &Store, bytes: &[u8]) -> Hash {
    let h = s.put_blob(bytes).unwrap();
    write(
        s,
        &DocPath::blob_meta(&h),
        &BlobMeta {
            schema: 1,
            sha256: h,
            size: bytes.len() as u64,
            media_type: "application/octet-stream".into(),
            file_name: None,
        }
        .to_bytes(),
    );
    h
}

#[test]
fn clone_offline_edits_both_orders_then_no_actions() {
    for reverse in [false, true] {
        let site = Site::new();
        let (p, b) = note("original\n");
        write(&site.server, &p, &b);
        let h = blob(&site.server, b"attachment");
        let a = site.clone("a");
        let b = site.clone("b");
        assert_eq!(docs(&a), docs(&site.server));
        assert!(a.has_blob(&h));
        assert_eq!(a.config().unwrap().id, site.server.config().unwrap().id);
        let cfg = LocalConfig::load(a.dir()).unwrap();
        assert_eq!(cfg.device, "a");
        assert_eq!(cfg.remote.unwrap().url, site.remote.url());
        let head = site.server.head_seq();
        assert_eq!(open_remote(&a).unwrap().url(), site.remote.url());
        assert!(matches!(
            clone_store(&site.remote, a.dir(), "again"),
            Err(SyncError::NotEmpty(_))
        ));
        assert_eq!(site.server.head_seq(), head);
        let id = p.item_id().unwrap();
        ops::update_item(
            &a,
            &id,
            ItemPatch {
                title: Some("offline rename".into()),
                ..Default::default()
            },
            Expect::Any,
            "a",
        )
        .unwrap();
        ops::update_item(
            &b,
            &id,
            ItemPatch {
                body: Some("offline body\n".into()),
                ..Default::default()
            },
            Expect::Any,
            "b",
        )
        .unwrap();
        let clients = if reverse { [&b, &a] } else { [&a, &b] };
        for client in clients.into_iter().cycle().take(4) {
            assert!(
                sync(client, &site.remote, &options())
                    .unwrap()
                    .parked
                    .is_empty()
            );
        }
        assert_eq!(docs(&a), docs(&b));
        assert_eq!(docs(&a), docs(&site.server));
        let merged = Item::parse(&bytes(&a, &p)).unwrap();
        assert_eq!(merged.title, "offline rename");
        assert_eq!(merged.body, "offline body\n");
        let head = site.server.head_seq();
        let local_head = a.head_seq();
        let again = sync(&a, &site.remote, &options()).unwrap();
        assert!(again.actions.is_empty());
        assert_eq!(again.rounds, 1);
        assert_eq!(again.pushed + again.pulled + again.merged, 0);
        assert_eq!(site.server.head_seq(), head);
        assert_eq!(a.head_seq(), local_head);
    }
}

#[test]
fn one_manual_sync_after_ordinary_phone_form() {
    let site = Site::new();
    let (id, _) = ops::create_item(
        &site.server,
        &Index::build(&site.server).unwrap(),
        NewItem {
            kind: Kind::Todo,
            title: "phone task".into(),
            ..Default::default()
        },
        "test",
    )
    .unwrap();
    let laptop = site.clone("laptop");
    let p = DocPath::item(&id);
    ops::update_item(
        &laptop,
        &id,
        ItemPatch {
            title: Some("laptop rename".into()),
            ..Default::default()
        },
        Expect::Any,
        "laptop",
    )
    .unwrap();
    let url = format!("{}/items/{id}", site.remote.url());
    let browser: ureq::Agent = ureq::Agent::config_builder()
        .max_redirects(0)
        .build()
        .into();
    let mut page = browser.get(&url).call().unwrap();
    let cookie = page.headers()["set-cookie"]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let html = page.body_mut().read_to_string().unwrap();
    let row = html.split("class=\"stage-row\"").nth(1).unwrap();
    let attr = |prefix: &str| row.split_once(prefix).unwrap().1.split('"').next().unwrap();
    let action = attr("action=\"");
    let csrf = attr("name=\"csrf\" value=\"");
    let hash = attr("name=\"hash\" value=\"");
    let form = browser
        .post(format!("{}{action}", site.remote.url()))
        .header("Cookie", cookie)
        .header("Origin", site.remote.url())
        .header("Content-Type", "application/x-www-form-urlencoded")
        .send(format!("csrf={csrf}&hash={hash}&status=done"));
    assert_eq!(form.unwrap().status(), 303);
    let item = |s: &Store| Item::parse(&bytes(s, &p)).unwrap();
    assert_eq!(item(&site.server).title, "phone task");
    assert_eq!(
        item(&laptop).todo.unwrap().stages[0].status,
        StageStatus::NotStarted
    );
    let report = sync(&laptop, &site.remote, &options()).unwrap();
    assert_eq!(report.merged, 1);
    assert!(report.parked.is_empty());
    assert_eq!(docs(&laptop), docs(&site.server));
    assert_eq!(item(&site.server).title, "laptop rename");
    assert_eq!(
        item(&site.server).todo.unwrap().stages[0].status,
        StageStatus::Done
    );
    let dashboard = browser
        .get(&url)
        .call()
        .unwrap()
        .body_mut()
        .read_to_string()
        .unwrap();
    assert!(dashboard.contains("laptop rename"));
    assert!(dashboard.contains("1/1"));
    assert!(!bytes(&laptop, &DocPath::events(&id)).is_empty());
}

#[test]
fn parked_show_restore_drop_and_offline_status() {
    let site = Site::new();
    let (p, base) = note("original body\n");
    write(&site.server, &p, &base);
    let store = site.clone("client");
    let version = |title: &str| {
        let mut item = Item::parse(&base).unwrap();
        item.title = title.into();
        String::from_utf8(item.to_bytes())
            .unwrap()
            .replace("title =", "# original comment\ntitle    =")
            .into_bytes()
    };
    for restore in [false, true] {
        let l = version(if restore { "next laptop" } else { "laptop" });
        let r = version(if restore { "next phone" } else { "phone" });
        write(&store, &p, &l);
        write(&site.server, &p, &r);
        let result = sync(&store, &site.remote, &options()).unwrap();
        assert_eq!(result.parked.len(), 1);
        assert_eq!(
            Item::parse(&bytes(&store, &p)).unwrap().title,
            Item::parse(&r).unwrap().title
        );
        let id = &result.parked[0].id;
        let disk: serde_json::Value = serde_json::from_slice(
            &fs::read(
                store
                    .state_dir()
                    .join("conflicts")
                    .join(id)
                    .join("meta.json"),
            )
            .unwrap(),
        )
        .unwrap();
        assert!(disk.get("id").is_none());
        let record = read_conflict(&store, id).unwrap();
        assert_eq!(record.local, l);
        assert_eq!(record.remote, r);
        assert_eq!(record.meta.conflicts[0].key, "title");
        let status = status(&store).unwrap();
        assert_eq!(status.parked, result.parked);
        assert!(status.pending.is_empty());
        if restore {
            let parked_file = store.state_dir().join("conflicts").join(id).join("local");
            fs::write(&parked_file, b"damaged parked bytes").unwrap();
            let before = docs(&store);
            assert!(restore_conflict(&store, id, "me").is_err());
            assert_eq!(docs(&store), before);
            assert_eq!(conflicts(&store).unwrap().len(), 1);
            fs::write(parked_file, &l).unwrap();
            restore_conflict(&store, id, "me").unwrap();
            assert_eq!(bytes(&store, &p), l);
            assert_eq!(noted_sync::status(&store).unwrap().pending, vec![p.clone()]);
            sync(&store, &site.remote, &options()).unwrap();
            assert_eq!(bytes(&site.server, &p), l);
        } else {
            drop_conflict(&store, id).unwrap();
        }
        assert!(matches!(
            read_conflict(&store, id),
            Err(SyncError::NoSuchConflict(_))
        ));
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Call {
    Info,
    Changes(u64),
    Get(DocPath),
    Put(DocPath),
    Delete(DocPath),
    HeadBlob,
    GetBlob,
    PutBlob,
}

type Hook<'a> = dyn Fn(&Call, usize, bool) -> Result<(), RemoteError> + 'a;

struct Probe<'a> {
    http: &'a HttpRemote,
    calls: RefCell<Vec<Call>>,
    hook: Box<Hook<'a>>,
    limit: usize,
    legacy_info: bool,
    // One response per GET, for unjournaled observations. Other calls use the live server.
    doc_reads: RefCell<Vec<Option<Vec<u8>>>>,
}
impl<'a> Probe<'a> {
    fn new(
        http: &'a HttpRemote,
        hook: impl Fn(&Call, usize, bool) -> Result<(), RemoteError> + 'a,
    ) -> Self {
        Self {
            http,
            calls: Default::default(),
            hook: Box::new(hook),
            limit: limits::MAX_CHANGE_PAGE,
            legacy_info: false,
            doc_reads: Default::default(),
        }
    }
    fn call<T>(
        &self,
        kind: Call,
        f: impl FnOnce() -> Result<T, RemoteError>,
    ) -> Result<T, RemoteError> {
        self.calls.borrow_mut().push(kind.clone());
        let n = self.calls.borrow().len();
        (self.hook)(&kind, n, false)?;
        let result = f()?;
        (self.hook)(&kind, n, true)?;
        Ok(result)
    }
}
impl Remote for Probe<'_> {
    fn url(&self) -> &str {
        self.http.url()
    }
    fn info(&self) -> Result<proto::Info, RemoteError> {
        self.call(Call::Info, || {
            let info = self.http.info()?;
            if self.legacy_info {
                let mut wire = serde_json::to_value(info).unwrap();
                wire.as_object_mut().unwrap().remove("max_schema");
                return Ok(serde_json::from_value(wire).unwrap());
            }
            Ok(info)
        })
    }
    fn changes(&self, s: u64, l: usize) -> Result<proto::ChangePage, RemoteError> {
        self.call(Call::Changes(s), || self.http.changes(s, l.min(self.limit)))
    }
    fn get_doc(&self, p: &DocPath) -> Result<Option<(Vec<u8>, Hash)>, RemoteError> {
        self.call(Call::Get(p.clone()), || {
            match self.doc_reads.borrow_mut().pop() {
                Some(doc) => Ok(doc.map(|b| {
                    let h = Hash::of(&b);
                    (b, h)
                })),
                None => self.http.get_doc(p),
            }
        })
    }
    fn put_doc(&self, p: &DocPath, b: &[u8], e: Expect) -> Result<proto::Written, RemoteError> {
        self.call(Call::Put(p.clone()), || self.http.put_doc(p, b, e))
    }
    fn delete_doc(&self, p: &DocPath, e: Expect) -> Result<proto::Written, RemoteError> {
        self.call(Call::Delete(p.clone()), || self.http.delete_doc(p, e))
    }
    fn has_blob(&self, h: &Hash) -> Result<bool, RemoteError> {
        self.call(Call::HeadBlob, || self.http.has_blob(h))
    }
    fn get_blob(&self, h: &Hash, out: &mut dyn Write) -> Result<bool, RemoteError> {
        self.call(Call::GetBlob, || self.http.get_blob(h, out))
    }
    fn put_blob(&self, h: &Hash, b: &mut dyn Read, s: u64) -> Result<(), RemoteError> {
        self.call(Call::PutBlob, || self.http.put_blob(h, b, s))
    }
}

fn recorded(remote: &HttpRemote) -> Probe<'_> {
    Probe::new(remote, |_, _, _| Ok(()))
}

#[test]
fn every_http_remote_request_carries_one_decimal_schema_header() {
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let remote =
        HttpRemote::new(&format!("http://{}", listener.local_addr().unwrap()), None).unwrap();
    let server = std::thread::spawn(move || {
        for method in ["GET", "GET", "GET", "PUT", "DELETE", "HEAD", "GET", "PUT"] {
            let (mut socket, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(&socket);
            let mut head = String::new();
            while !head.ends_with("\r\n\r\n") {
                assert_ne!(reader.read_line(&mut head).unwrap(), 0);
            }
            let head = head.to_ascii_lowercase();
            assert!(head.starts_with(&format!("{} /api/v1/", method.to_ascii_lowercase())));
            assert_eq!(
                head.lines()
                    .filter(|l| l.starts_with("noted-schema:"))
                    .collect::<Vec<_>>(),
                ["noted-schema: 3"]
            );
            socket
                .write_all(
                    b"HTTP/1.1 401 Unauthorized\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
                )
                .unwrap();
        }
    });
    let p = DocPath::config();
    let hash = Hash::of(b"");
    let errors = [
        remote.info().unwrap_err(),
        remote.changes(0, 1).unwrap_err(),
        remote.get_doc(&p).unwrap_err(),
        remote.put_doc(&p, b"", Expect::Absent).unwrap_err(),
        remote.delete_doc(&p, Expect::Hash(hash)).unwrap_err(),
        remote.has_blob(&hash).unwrap_err(),
        remote.get_blob(&hash, &mut Vec::new()).unwrap_err(),
        remote.put_blob(&hash, &mut b"".as_slice(), 0).unwrap_err(),
    ];
    assert!(
        errors
            .iter()
            .all(|err| matches!(err, RemoteError::Unauthorized))
    );
    server.join().unwrap();
}

#[test]
fn split_edits_refused_at_preflight_compare_server_bytes_not_the_merge() {
    let site = Site::fixture("store-basic");
    let laptop = site.clone("laptop");
    let p = archived_todo();
    let mut phone = Item::parse(&bytes(&site.server, &p)).unwrap();
    phone.title = "phone title".into();
    write(&site.server, &p, &phone.to_bytes());
    let mut draft = multiline_todo(&laptop);
    draft.title = "laptop title".into(); // A merge that would also park this draft.
    let draft = draft.to_bytes();
    let before = tree(laptop.dir());
    let probe = Probe::new(&site.remote, |call, _, after| {
        if after && *call == Call::Get(p.clone()) {
            fs::write(laptop.dir().join(p.as_str()), &draft).unwrap();
        }
        Ok(())
    });
    let err = sync(&laptop, &probe, &options()).unwrap_err();
    assert_inconsistent(err, &p, false);
    assert!(
        matches!(&probe.calls.borrow()[..], [Call::Info, Call::Changes(_), Call::Get(item), Call::Get(marker)] if item == &p && marker == &DocPath::config())
    );
    let mut expected = before;
    drop(probe);
    expected.insert(p.to_string(), draft);
    assert_eq!(tree(laptop.dir()), expected);
    assert!(site.server.inconsistent_docs().unwrap().is_empty());
    ops::raise_schema(&laptop, "repair").unwrap().unwrap();
    let report = sync(&laptop, &site.remote, &options()).unwrap();
    assert_eq!(report.parked.len(), 1);
    assert_eq!(docs(&laptop), docs(&site.server));
}

#[test]
fn readable_graph_damage_survives_transfer_and_partial_repair() {
    let site = Site::fixture("store-v12");
    let laptop = site.clone("laptop");
    let peer = site.clone("peer");
    assert_eq!(docs(&laptop), docs(&site.server));
    let p = DocPath::parse("items/01M8RQKVD00000000000000004.md").unwrap();
    let (original, hash) = laptop.read(&p).unwrap().unwrap();
    let mut item = Item::parse(&original).unwrap();
    let todo = item.todo.as_mut().unwrap();
    assert_eq!(todo.stages[0].needs, ["zzzzzz"]);
    assert_eq!(noted_core::graph::diagnose(todo).len(), 3);
    todo.stages[0].needs.clear();
    ops::save_edited_item(&laptop, &item.id, &item.to_bytes(), hash, "repair").unwrap();
    sync(&laptop, &site.remote, &options()).unwrap();
    sync(&peer, &site.remote, &options()).unwrap();
    assert_eq!(docs(&laptop), docs(&site.server));
    assert_eq!(docs(&peer), docs(&site.server));
    let received = Item::parse(&bytes(&peer, &p)).unwrap();
    assert_eq!(received.tags, ["blocked", "doing"]);
    assert_eq!(
        noted_core::graph::diagnose(received.todo.as_ref().unwrap()).len(),
        2
    );
}

#[test]
fn empty_item_needs_is_schema_one_and_transfers_verbatim() {
    let site = Site::fixture("store-basic");
    let laptop = site.clone("laptop");
    let p = archived_todo();
    let source = String::from_utf8(bytes(&laptop, &p)).unwrap();
    let edited = source.replacen("[[todo.stages]]", "[[todo.stages]]\nneeds = []", 1);
    assert_ne!(source, edited);
    fs::write(laptop.dir().join(p.as_str()), &edited).unwrap();
    let report = sync(&laptop, &site.remote, &options()).unwrap();
    assert_eq!(report.pushed, 1);
    assert_eq!(bytes(&site.server, &p), edited.as_bytes());
    assert_eq!(
        (
            site.server.config().unwrap().schema,
            laptop.config().unwrap().schema
        ),
        (1, 1)
    );
}

#[test]
fn early_marker_get_preserves_local_reversion_to_an_unanswered_raise() {
    let site = Site::fixture("store-basic");
    let laptop = site.clone("laptop");
    let marker = DocPath::config();
    let item = archived_todo();
    let original = bytes(&laptop, &item);
    raise_with_note(&laptop);
    let raised = bytes(&laptop, &marker);
    let queued = Probe::new(&site.remote, |call, _, after| {
        if !after && *call == Call::Put(marker.clone()) {
            return Err(RemoteError::Transport("queued".into()));
        }
        Ok(())
    });
    assert!(sync(&laptop, &queued, &options()).is_err());
    write(&laptop, &item, &original);
    fs::write(laptop.dir().join(marker.as_str()), MARKER).unwrap();
    let idle = sync(&laptop, &site.remote, &options()).unwrap();
    assert_eq!(idle.pending, std::slice::from_ref(&marker));
    assert_eq!(idle.rounds, 1);
    // The queued marker arrives later. The next sync must advance its base from
    // the feed without replacing the working bytes. The server refuses the downgrade.
    site.remote
        .put_doc(&marker, &raised, Expect::Hash(Hash::of(MARKER)))
        .unwrap();
    let server = site.server.preview_snapshot().unwrap();
    let probe = recorded(&site.remote);
    assert!(
        matches!(sync(&laptop, &probe, &options()), Err(SyncError::Remote(RemoteError::Rejected {status: 422, code, ..})) if code == "schema_down")
    );
    assert!(
        matches!(&probe.calls.borrow()[..], [Call::Info, Call::Get(p), .., Call::Put(q)] if p == &marker && q == &marker)
    );
    assert_eq!(bytes(&laptop, &marker), MARKER);
    assert_eq!(read_base(&laptop, &marker).unwrap().unwrap(), raised);
    assert_eq!(site.server.preview_snapshot().unwrap(), server);
    assert!(!laptop.state_dir().join("sync/inflight.json").exists());
    assert!(!laptop.state_dir().join("sync/unacknowledged.json").exists());
}

fn archived_todo() -> DocPath {
    DocPath::parse("items/01M9SY6DNVZS8JAG15ZS5YMNRZ.md").unwrap()
}

fn multiline_todo(store: &Store) -> Item {
    let mut item = Item::parse(&bytes(store, &archived_todo())).unwrap();
    item.todo.as_mut().unwrap().stages[1].note = Some("first line\nsecond line".into());
    item
}

fn raise_with_note(store: &Store) {
    let path = archived_todo();
    let item = multiline_todo(store);
    let original = store.read(&path).unwrap().unwrap().1;
    ops::save_edited_item(store, &item.id, &item.to_bytes(), original, "laptop").unwrap();
    assert_eq!(store.config().unwrap().schema, 2);
}

#[test]
fn idle_store_basic_preserves_all_synced_bytes_and_schema() {
    let site = Site::fixture("store-basic");
    let original = docs(&site.server);
    let laptop = site.clone("laptop");
    assert_eq!(docs(&laptop), original);
    let report = sync(&laptop, &site.remote, &options()).unwrap();
    assert!(report.actions.is_empty() && report.pending.is_empty());
    assert_eq!(docs(&site.server), original);
    assert_eq!(docs(&laptop), original);
    assert_eq!(laptop.config().unwrap().schema, 1);
}

#[test]
fn legacy_info_capacity_is_checked_before_transfer_and_rechecked_before_push() {
    let site = Site::fixture("store-basic");
    for raise_during_pull in [false, true] {
        let laptop = site.clone(if raise_during_pull {
            "during"
        } else {
            "already"
        });
        if !raise_during_pull {
            raise_with_note(&laptop);
        }
        let mut probe = Probe::new(&site.remote, |call, _, after| {
            if raise_during_pull && matches!(call, Call::Changes(_)) && after {
                raise_with_note(&laptop);
            }
            Ok(())
        });
        probe.legacy_info = true;
        let before = tree(laptop.dir());
        let server = site.server.preview_snapshot().unwrap();
        let error = sync(&laptop, &probe, &options()).unwrap_err();
        assert!(matches!(
            error,
            SyncError::Unsupported {
                what: "server schema",
                found: 2,
                supported: 1
            }
        ));
        assert!(error.to_string().contains("update the server"));
        if raise_during_pull {
            assert!(matches!(
                &probe.calls.borrow()[..],
                [Call::Info, Call::Changes(_)]
            ));
        } else {
            assert_eq!(probe.calls.into_inner(), [Call::Info]);
            assert_eq!(tree(laptop.dir()), before);
        }
        assert_eq!(site.server.preview_snapshot().unwrap(), server);
    }
}

#[test]
fn raised_http_server_admits_every_client_verb_and_refuses_legacy_events() {
    let site = Site::fixture("store-basic");
    let item = archived_todo();
    let before = site.server.preview_snapshot().unwrap();
    assert!(
        matches!(site.remote.put_doc(&item, &multiline_todo(&site.server).to_bytes(), Expect::Hash(before.docs[&item])), Err(RemoteError::Rejected{status: 422, code, ..}) if code == "needs_schema")
    );
    assert_eq!(site.server.preview_snapshot().unwrap(), before);
    raise_with_note(&site.server);
    let remote = &site.remote;
    let marker = DocPath::config();
    let info = remote.info().unwrap();
    assert_eq!((info.schema, info.max_schema), (2, 3));
    remote.changes(0, 1).unwrap();
    let created = remote.get_doc(&item).unwrap().unwrap();
    remote
        .put_doc(&item, &created.0, Expect::Hash(created.1))
        .unwrap();
    remote.delete_doc(&item, Expect::Hash(created.1)).unwrap();
    let data = b"local blob";
    let hash = Hash::of(data);
    assert!(!remote.has_blob(&hash).unwrap());
    remote
        .put_blob(&hash, &mut data.as_slice(), data.len() as u64)
        .unwrap();
    let mut downloaded = Vec::new();
    assert!(remote.get_blob(&hash, &mut downloaded).unwrap());
    assert_eq!(downloaded, data);
    let before = site.server.preview_snapshot().unwrap();
    assert!(
        matches!(remote.put_doc(&marker, MARKER, Expect::Hash(before.docs[&marker])), Err(RemoteError::Rejected { status: 422, code, .. }) if code == "schema_down")
    );
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .build()
        .into();
    let mut response = agent
        .get(format!("{}/api/v1/events", remote.url()))
        .call()
        .unwrap();
    assert_eq!(response.status(), 400);
    let body: proto::ErrorBody = serde_json::from_reader(response.body_mut().as_reader()).unwrap();
    assert_eq!(body.error.code, "schema_required");
    assert_eq!(site.server.preview_snapshot().unwrap(), before);
}

#[test]
fn lower_remote_marker_stops_with_schema_down_before_any_checkpoint() {
    let site = Site::fixture("store-basic");
    raise_with_note(&site.server);
    let laptop = site.clone("laptop");
    let marker = DocPath::config();
    fs::write(site.server.dir().join(marker.as_str()), MARKER).unwrap();
    site.server.reconcile().unwrap();
    let before = tree(laptop.dir());
    for dry_run in [true, false] {
        let probe = recorded(&site.remote);
        assert!(matches!(
            sync(
                &laptop,
                &probe,
                &SyncOptions {
                    dry_run,
                    ..options()
                }
            ),
            Err(SyncError::Store(noted_core::StoreError::SchemaDown {
                from: 2,
                to: 1
            }))
        ));
        assert!(
            matches!(&probe.calls.borrow()[..], [Call::Info, Call::Changes(_), Call::Get(p)] if p == &marker)
        );
        assert_eq!(tree(laptop.dir()), before);
    }
}

#[test]
fn stale_marker_stops_the_round_then_repairs_blob_and_pushes_item() {
    use std::cell::Cell;
    let site = Site::fixture("store-basic");
    let laptop = site.clone("laptop");
    let peer = site.clone("peer");
    let item = archived_todo();
    let marker = DocPath::config();
    let hash = multiline_todo(&laptop).resources[0].archive.unwrap();
    let raw = site
        .server
        .dir()
        .join(DocPath::blob_meta(&hash).as_str())
        .with_extension("");
    fs::remove_file(raw).unwrap();
    raise_with_note(&laptop);
    let raced = Cell::new(false);
    let probe = Probe::new(&site.remote, |call, _, after| {
        if !after && *call == Call::Put(marker.clone()) && !raced.replace(true) {
            write(&site.server, &marker, &name("phone rename"));
        }
        Ok(())
    });
    let report = sync(&laptop, &probe, &options()).unwrap();
    assert_eq!(report.rounds, 2);
    assert!(report.pending.is_empty());
    let calls = probe.calls.into_inner();
    assert!(
        matches!(&calls[..], [Call::Info, Call::Changes(_), Call::Put(first), Call::Changes(_), Call::Get(current), Call::Put(second), Call::HeadBlob, Call::PutBlob, Call::Put(doc), ..]
        if [first, current, second] == [&marker; 3] && doc == &item),
        "{calls:?}"
    );
    assert!(site.server.has_blob(&hash));
    assert_eq!(laptop.config().unwrap().name, "phone rename");
    assert_eq!(docs(&laptop), docs(&site.server));
    for dry_run in [true, false] {
        let before = tree(peer.dir());
        let probe = recorded(&site.remote);
        let report = sync(
            &peer,
            &probe,
            &SyncOptions {
                dry_run,
                ..options()
            },
        )
        .unwrap();
        assert!(
            matches!(&probe.calls.borrow()[..], [Call::Info, Call::Get(p), Call::Changes(_), ..] if p == &marker)
        );
        assert_eq!(
            report.actions[0],
            SyncAction {
                path: marker.clone(),
                kind: ActionKind::Pulled
            }
        );
        assert!(report.actions.contains(&SyncAction {
            path: item.clone(),
            kind: ActionKind::Pulled
        }));
        if dry_run {
            assert_eq!(tree(peer.dir()), before);
        } else {
            assert_eq!(docs(&peer), docs(&site.server));
        }
    }
}

#[test]
fn unanswered_marker_with_pending_blob_stops_at_the_put() {
    let site = Site::fixture("store-basic");
    let laptop = site.clone("laptop");
    let hash = multiline_todo(&laptop).resources[0].archive.unwrap();
    fs::remove_file(
        site.server
            .dir()
            .join(DocPath::blob_meta(&hash).as_str())
            .with_extension(""),
    )
    .unwrap();
    raise_with_note(&laptop);
    let marker = DocPath::config();
    let base = read_base(&laptop, &marker).unwrap();
    let docs_before = docs(&site.server);
    let probe = Probe::new(&site.remote, |call, _, after| {
        if after && *call == Call::Put(marker.clone()) {
            return Err(RemoteError::Transport("lost reply".into()));
        }
        Ok(())
    });
    assert!(matches!(
        sync(&laptop, &probe, &options()),
        Err(SyncError::Remote(RemoteError::Transport(_)))
    ));
    assert!(
        matches!(&probe.calls.borrow()[..], [Call::Info, Call::Changes(_), Call::Put(p)] if p == &marker)
    );
    let mut expected = docs_before;
    expected.insert(marker.clone(), bytes(&laptop, &marker));
    assert_eq!(docs(&site.server), expected);
    assert!(!site.server.has_blob(&hash));
    assert_eq!(read_base(&laptop, &marker).unwrap(), base);
    assert!(status(&laptop).unwrap().pending.contains(&marker));
    assert!(laptop.state_dir().join("sync/inflight.json").exists());
}

#[test]
fn refused_marker_with_pending_blob_retires_only_the_refused_attempt() {
    let site = Site::fixture("store-basic");
    let p = archived_todo();
    let original = bytes(&site.server, &p);
    raise_with_note(&site.server);
    write(&site.server, &p, &original);
    let laptop = site.clone("laptop");
    let marker = DocPath::config();
    let mut config = laptop.config().unwrap();
    config.name = "queued".into();
    let queued = config.to_bytes();
    write(&laptop, &marker, &queued);
    let delayed = Probe::new(&site.remote, |call, _, after| {
        if !after && *call == Call::Put(marker.clone()) {
            return Err(RemoteError::Transport("queued".into()));
        }
        Ok(())
    });
    assert!(sync(&laptop, &delayed, &options()).is_err());
    fs::write(laptop.dir().join(marker.as_str()), MARKER).unwrap();
    let hash = blob(&laptop, b"pending blob");
    let before = laptop.preview_snapshot().unwrap();
    let server = site.server.preview_snapshot().unwrap();
    let state = SyncState::load(&laptop).unwrap();
    let probe = recorded(&site.remote);
    let error = sync(&laptop, &probe, &options()).unwrap_err();
    assert!(
        matches!(error, SyncError::Remote(RemoteError::Rejected { status: 422, code, .. }) if code == "schema_down")
    );
    assert!(
        matches!(&probe.calls.borrow()[..], [Call::Info, Call::Get(get), Call::Changes(_), Call::Put(put)] if get == &marker && put == &marker)
    );
    assert!(!site.server.has_blob(&hash));
    assert_eq!(site.server.preview_snapshot().unwrap(), server);
    assert_eq!(laptop.preview_snapshot().unwrap(), before);
    assert_eq!(SyncState::load(&laptop).unwrap(), state);
    assert!(!laptop.state_dir().join("sync/inflight.json").exists());
    let waiting: serde_json::Value = serde_json::from_slice(
        &fs::read(laptop.state_dir().join("sync/unacknowledged.json")).unwrap(),
    )
    .unwrap();
    let attempts = waiting[marker.as_str()].as_array().unwrap();
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0]["target"], Hash::of(&queued).to_string());
}

fn assert_inconsistent(error: SyncError, path: &DocPath, on_server: bool) {
    assert!(
        matches!(&error, SyncError::Inconsistent { path: p, needs: 2, server } if p == path && *server == on_server),
        "{error:?}"
    );
    assert!(error.to_string().contains("noted doctor --fix"));
    assert!(error.to_string().contains(if on_server {
        "server store"
    } else {
        "local store"
    }));
}

#[test]
fn inconsistent_local_bytes_stop_after_info_even_when_equal_to_base() {
    let site = Site::fixture("store-basic");
    let laptop = site.clone("laptop");
    let item = archived_todo();
    let workflow = DocPath::workflow("simple").unwrap();
    let marker = DocPath::config();
    let mut needs = Item::parse(&bytes(&laptop, &item)).unwrap();
    needs.todo.as_mut().unwrap().stages[0].needs = vec!["absent".into()];
    let mut resource_note = Item::parse(&bytes(&laptop, &item)).unwrap();
    resource_note.resources[0].note = Some("a\nb".into());
    let simple = bytes(&laptop, &workflow);
    let cases = [
        (&marker, [MARKER, b"\n[labels.x]\n"].concat()),
        (&marker, [MARKER, b"\n[labels]\n"].concat()),
        (&marker, [MARKER, b"\n[board]\n"].concat()),
        (&workflow, [simple.as_slice(), b"\nneeds = []\n"].concat()),
        (&workflow, [simple.as_slice(), b"\nid = 'done'\n"].concat()),
        (&item, needs.to_bytes()),
        (&item, resource_note.to_bytes()),
        (&item, multiline_todo(&laptop).to_bytes()),
    ];
    let refuse = |p| {
        let before = tree(laptop.dir());
        for dry_run in [true, false] {
            let probe = recorded(&site.remote);
            let error = sync(
                &laptop,
                &probe,
                &SyncOptions {
                    dry_run,
                    ..options()
                },
            )
            .unwrap_err();
            assert_inconsistent(error, p, false);
            assert_eq!(&probe.calls.borrow()[..], [Call::Info]);
            assert_eq!(tree(laptop.dir()), before);
        }
    };
    for (p, edited) in cases {
        let original = bytes(&laptop, p);
        fs::write(laptop.dir().join(p.as_str()), edited).unwrap();
        refuse(p);
        fs::write(laptop.dir().join(p.as_str()), original).unwrap();
    }
    raise_with_note(&laptop);
    sync(&laptop, &site.remote, &options()).unwrap();
    assert_eq!(
        read_base(&laptop, &item).unwrap().unwrap(),
        bytes(&laptop, &item)
    );
    fs::write(laptop.dir().join(marker.as_str()), MARKER).unwrap();
    refuse(&item);
}

#[test]
fn bad_server_item_retries_marker_once_bad_marker_does_not_retry_itself() {
    for bad_marker in [false, true] {
        let site = Site::fixture("store-basic");
        let laptop = site.clone("laptop");
        let marker = DocPath::config();
        let (p, edited) = if bad_marker {
            (marker.clone(), [MARKER, b"\n[labels.work]\n"].concat())
        } else {
            (archived_todo(), multiline_todo(&site.server).to_bytes())
        };
        fs::write(site.server.dir().join(p.as_str()), edited).unwrap();
        site.server.reconcile().unwrap();
        let before = tree(laptop.dir());
        for dry_run in [true, false] {
            let probe = recorded(&site.remote);
            let error = sync(
                &laptop,
                &probe,
                &SyncOptions {
                    dry_run,
                    ..options()
                },
            )
            .unwrap_err();
            assert_inconsistent(error, &p, true);
            let seq = SyncState::load(&laptop).unwrap().unwrap().last_seq;
            let mut expected = vec![Call::Info, Call::Changes(seq), Call::Get(p.clone())];
            if !bad_marker {
                expected.push(Call::Get(marker.clone()));
            }
            assert_eq!(probe.calls.into_inner(), expected);
            assert_eq!(tree(laptop.dir()), before);
        }
    }
}

#[test]
fn empty_server_label_table_is_refused_before_a_rename_can_merge_it_away() {
    for retrying_item in [false, true] {
        let site = Site::fixture("store-basic");
        let laptop = site.clone("laptop");
        let marker = DocPath::config();
        write(&laptop, &marker, &name("local rename"));
        let cursor = SyncState::load(&laptop).unwrap().unwrap().last_seq;
        let mut calls = vec![Call::Info, Call::Changes(cursor)];
        if retrying_item {
            let item = archived_todo();
            fs::write(
                site.server.dir().join(item.as_str()),
                multiline_todo(&site.server).to_bytes(),
            )
            .unwrap();
            site.server.reconcile().unwrap();
            calls.push(Call::Get(item));
        }
        calls.push(Call::Get(marker.clone()));
        fs::write(
            site.server.dir().join(marker.as_str()),
            [MARKER, b"\n[labels]\n"].concat(),
        )
        .unwrap();
        site.server.reconcile().unwrap();
        let server = site.server.preview_snapshot().unwrap();
        let before = tree(laptop.dir());
        for dry_run in [true, false] {
            let mut probe = recorded(&site.remote);
            probe.limit = 1;
            let err = sync(
                &laptop,
                &probe,
                &SyncOptions {
                    dry_run,
                    ..options()
                },
            )
            .unwrap_err();
            assert_inconsistent(err, &marker, true);
            assert_eq!(probe.calls.into_inner(), calls);
            assert_eq!(tree(laptop.dir()), before);
            assert_eq!(site.server.preview_snapshot().unwrap(), server);
        }
    }
}

#[test]
fn early_get_checks_the_actual_server_marker_after_info() {
    for dry_run in [true, false] {
        let site = Site::fixture("store-basic");
        let laptop = site.clone("laptop");
        let marker = DocPath::config();
        write(&laptop, &marker, &name("local rename"));
        raise_with_note(&site.server);
        let before = tree(laptop.dir());
        let damaged = [MARKER, b"\n[board]\n"].concat();
        let probe = Probe::new(&site.remote, |call, _, after| {
            if after && *call == Call::Info {
                fs::write(site.server.dir().join(marker.as_str()), &damaged).unwrap();
                site.server.reconcile().unwrap();
            }
            Ok(())
        });
        let err = sync(
            &laptop,
            &probe,
            &SyncOptions {
                dry_run,
                ..options()
            },
        )
        .unwrap_err();
        assert_inconsistent(err, &marker, true);
        assert_eq!(
            probe.calls.into_inner(),
            [Call::Info, Call::Get(marker.clone())]
        );
        assert_eq!(tree(laptop.dir()), before);
        assert_eq!(bytes(&site.server, &marker), damaged);
    }
}

#[test]
fn changed_item_is_checked_again_before_pushing_its_blob() {
    let site = Site::fixture("store-basic");
    let laptop = site.clone("laptop");
    let item = multiline_todo(&laptop);
    let hash = item.resources[0].archive.unwrap();
    fs::remove_file(
        site.server
            .dir()
            .join(DocPath::blob_meta(&hash).as_str())
            .with_extension(""),
    )
    .unwrap();
    let p = archived_todo();
    let base = read_base(&laptop, &p).unwrap();
    let state = SyncState::load(&laptop).unwrap();
    let server = site.server.preview_snapshot().unwrap();
    let probe = Probe::new(&site.remote, |call, _, after| {
        if after && matches!(call, Call::Changes(_)) {
            fs::write(laptop.dir().join(p.as_str()), item.to_bytes()).unwrap();
        }
        Ok(())
    });
    assert_inconsistent(sync(&laptop, &probe, &options()).unwrap_err(), &p, false);
    assert!(matches!(
        &probe.calls.borrow()[..],
        [Call::Info, Call::Changes(_)]
    ));
    assert_eq!(read_base(&laptop, &p).unwrap(), base);
    assert_eq!(SyncState::load(&laptop).unwrap(), state);
    assert_eq!(site.server.preview_snapshot().unwrap(), server);
    assert!(!site.server.has_blob(&hash));
}

#[test]
fn push_admission_checks_workflows_changed_or_exposed_during_changes() {
    for (workflow_equals_base, dry_run) in [(false, true), (false, false), (true, false)] {
        let site = Site::fixture("store-basic");
        let workflow = DocPath::workflow("simple").unwrap();
        let bad = [bytes(&site.server, &workflow).as_slice(), b"needs = []\n"].concat();
        if workflow_equals_base {
            fs::write(site.server.dir().join(workflow.as_str()), &bad).unwrap();
            site.server.reconcile().unwrap();
            ops::raise_schema(&site.server, "setup").unwrap().unwrap();
        }
        let laptop = site.clone("laptop");
        let p = archived_todo();
        let mut item = Item::parse(&bytes(&laptop, &p)).unwrap();
        let blob = item.resources[0].archive.unwrap();
        fs::remove_file(
            site.server
                .dir()
                .join(DocPath::blob_meta(&blob).as_str())
                .with_extension(""),
        )
        .unwrap();
        item.body.push_str("\nlaptop edit\n");
        write(&laptop, &p, &item.to_bytes());
        write(
            &laptop,
            &DocPath::workflow("another").unwrap(),
            &Workflow::simple().to_bytes(),
        );
        let (changed, replacement) = if workflow_equals_base {
            assert_eq!(read_base(&laptop, &workflow).unwrap().unwrap(), bad);
            (DocPath::config(), MARKER)
        } else {
            (workflow.clone(), bad.as_slice())
        };
        let mut expected = laptop.preview_snapshot().unwrap();
        expected.docs.insert(changed.clone(), Hash::of(replacement));
        let server = site.server.preview_snapshot().unwrap();
        let sync_dir = laptop.state_dir().join("sync");
        let prior = tree(&sync_dir);
        let mut preview = dry_run.then(|| tree(laptop.dir()));
        if let Some(files) = &mut preview {
            files.insert(changed.to_string(), replacement.to_vec());
        }
        let cursor = SyncState::load(&laptop).unwrap().unwrap().last_seq;
        let probe = Probe::new(&site.remote, |call, _, after| {
            if after && *call == Call::Changes(cursor) {
                fs::write(laptop.dir().join(changed.as_str()), replacement).unwrap();
            }
            Ok(())
        });
        assert_inconsistent(
            sync(
                &laptop,
                &probe,
                &SyncOptions {
                    dry_run,
                    ..options()
                },
            )
            .unwrap_err(),
            &workflow,
            false,
        );
        assert_eq!(
            probe.calls.into_inner(),
            [Call::Info, Call::Changes(cursor)]
        );
        assert_eq!(tree(&sync_dir), prior);
        assert_eq!(laptop.preview_snapshot().unwrap(), expected);
        assert_eq!(site.server.preview_snapshot().unwrap(), server);
        assert!(!site.server.has_blob(&blob));
        if let Some(expected) = preview {
            assert_eq!(tree(laptop.dir()), expected);
        }
    }
}

#[test]
fn unchanged_schema_one_marker_still_checks_workflows_after_its_ack() {
    let site = Site::new();
    let laptop = site.clone("laptop");
    let marker = DocPath::config();
    let sent = name("local rename");
    write(&laptop, &marker, &sent);
    write(
        &laptop,
        &DocPath::workflow("another").unwrap(),
        &Workflow::simple().to_bytes(),
    );
    let workflow = DocPath::workflow("simple").unwrap();
    let bad = [bytes(&laptop, &workflow).as_slice(), b"\nneeds = []\n"].concat();
    let mut expected = site.server.preview_snapshot().unwrap();
    expected.docs.insert(marker.clone(), Hash::of(&sent));
    expected.head += 1;
    let mut state = SyncState::load(&laptop).unwrap().unwrap();
    state.docs.get_mut(&marker).unwrap().hash = Hash::of(&sent);
    let probe = Probe::new(&site.remote, |call, _, after| {
        if after && *call == Call::Put(marker.clone()) {
            fs::write(laptop.dir().join(workflow.as_str()), &bad).unwrap();
        }
        Ok(())
    });
    assert_inconsistent(
        sync(&laptop, &probe, &options()).unwrap_err(),
        &workflow,
        false,
    );
    assert_eq!(
        probe.calls.into_inner(),
        [
            Call::Info,
            Call::Changes(state.last_seq),
            Call::Put(marker.clone())
        ]
    );
    assert_eq!(SyncState::load(&laptop).unwrap(), Some(state));
    assert_eq!(read_base(&laptop, &marker).unwrap(), Some(sent));
    assert_eq!(site.server.preview_snapshot().unwrap(), expected);
}

#[test]
fn marker_acknowledgement_rechecks_live_consistency_and_agreement() {
    for lowered in [true, false] {
        let site = Site::fixture("store-basic");
        let laptop = site.clone("laptop");
        let marker = DocPath::config();
        let p = archived_todo();
        let item = Item::parse(&bytes(&laptop, &p)).unwrap();
        let blob = item.resources[0].archive.unwrap();
        fs::remove_file(
            site.server
                .dir()
                .join(DocPath::blob_meta(&blob).as_str())
                .with_extension(""),
        )
        .unwrap();
        raise_with_note(&laptop);
        let sent = bytes(&laptop, &marker);
        let replacement = if lowered {
            MARKER.to_vec()
        } else {
            let mut config = laptop.config().unwrap();
            config.name = "later local name".into();
            config.to_bytes()
        };
        let mut expected_local = laptop.preview_snapshot().unwrap();
        expected_local
            .docs
            .insert(marker.clone(), Hash::of(&replacement));
        let mut expected_server = site.server.preview_snapshot().unwrap();
        expected_server.docs.insert(marker.clone(), Hash::of(&sent));
        expected_server.head += 1;
        let base_dir = laptop.state_dir().join("sync/base");
        let mut bases = tree(&base_dir);
        bases.insert(marker.to_string(), sent.clone());
        let mut state = SyncState::load(&laptop).unwrap().unwrap();
        state.docs.get_mut(&marker).unwrap().hash = Hash::of(&sent);
        let probe = Probe::new(&site.remote, |call, _, after| {
            if after && *call == Call::Put(marker.clone()) {
                fs::write(laptop.dir().join(marker.as_str()), &replacement).unwrap();
            }
            Ok(())
        });
        let run = sync(&laptop, &probe, &options());
        let saved = SyncState::load(&laptop).unwrap().unwrap();
        if lowered {
            assert_inconsistent(run.unwrap_err(), &p, false);
        } else {
            let report = run.unwrap();
            assert_eq!(
                report.actions,
                [SyncAction {
                    path: marker.clone(),
                    kind: ActionKind::Pushed
                }]
            );
            assert!(report.pending.contains(&marker) && report.pending.contains(&p));
            state.last_sync = saved.last_sync;
        }
        assert_eq!(
            probe.calls.into_inner(),
            [
                Call::Info,
                Call::Changes(state.last_seq),
                Call::Put(marker.clone())
            ]
        );
        assert_eq!(laptop.preview_snapshot().unwrap(), expected_local);
        assert_eq!(site.server.preview_snapshot().unwrap(), expected_server);
        assert_eq!(tree(&base_dir), bases);
        assert_eq!(saved, state);
        assert!(!laptop.state_dir().join("sync/inflight.json").exists());
        assert!(!site.server.has_blob(&blob));
        if !lowered {
            let next = recorded(&site.remote);
            let report = sync(&laptop, &next, &options()).unwrap();
            assert!(report.pending.is_empty());
            assert!(
                matches!(&next.calls.borrow()[..], [Call::Info, Call::Changes(_), Call::Put(m), Call::HeadBlob, Call::PutBlob, Call::Put(i), ..] if m == &marker && i == &p)
            );
            assert_eq!(docs(&site.server), docs(&laptop));
        }
    }
}

#[test]
fn lowering_marker_during_blob_head_or_put_stops_the_next_dependent_request() {
    for pause in [Call::HeadBlob, Call::PutBlob] {
        let site = Site::fixture("store-basic");
        let laptop = site.clone("laptop");
        let marker = DocPath::config();
        let item = archived_todo();
        let blob = Item::parse(&bytes(&laptop, &item)).unwrap().resources[0]
            .archive
            .unwrap();
        fs::remove_file(
            site.server
                .dir()
                .join(DocPath::blob_meta(&blob).as_str())
                .with_extension(""),
        )
        .unwrap();
        raise_with_note(&laptop);
        write(
            &laptop,
            &DocPath::workflow("another").unwrap(),
            &Workflow::simple().to_bytes(),
        );

        let sent = bytes(&laptop, &marker);
        let mut local = laptop.preview_snapshot().unwrap();
        local.docs.insert(marker.clone(), Hash::of(MARKER));
        let mut server = site.server.preview_snapshot().unwrap();
        server.docs.insert(marker.clone(), Hash::of(&sent));
        server.head += 1;
        let base_dir = laptop.state_dir().join("sync/base");
        let mut bases = tree(&base_dir);
        bases.insert(marker.to_string(), sent.clone());
        let mut state = SyncState::load(&laptop).unwrap().unwrap();
        state.docs.get_mut(&marker).unwrap().hash = Hash::of(&sent);
        let probe = Probe::new(&site.remote, |call, _, after| {
            if after && call == &pause {
                fs::write(laptop.dir().join(marker.as_str()), MARKER).unwrap();
            }
            Ok(())
        });
        assert_inconsistent(sync(&laptop, &probe, &options()).unwrap_err(), &item, false);
        let mut calls = vec![
            Call::Info,
            Call::Changes(state.last_seq),
            Call::Put(marker.clone()),
            Call::HeadBlob,
        ];
        if pause == Call::PutBlob {
            calls.push(Call::PutBlob);
        }
        assert_eq!(probe.calls.into_inner(), calls);
        assert_eq!(site.server.has_blob(&blob), pause == Call::PutBlob);
        assert_eq!(site.server.preview_snapshot().unwrap(), server);
        assert_eq!(laptop.preview_snapshot().unwrap(), local);
        assert_eq!(tree(&base_dir), bases);
        assert_eq!(SyncState::load(&laptop).unwrap(), Some(state));
        assert!(!laptop.state_dir().join("sync/inflight.json").exists());
    }
}

#[test]
fn new_marker_during_doc_put_preserves_the_ack_and_defers_the_next_put_or_delete() {
    for downgrade in [false, true] {
        let site = Site::new();
        let marker = DocPath::config();
        let first = DocPath::workflow("first").unwrap();
        let second = DocPath::workflow("second").unwrap();
        let simple = Workflow::simple().to_bytes();
        write(&site.server, &second, &simple);
        if downgrade {
            let mut workflow = Workflow::simple();
            workflow.stages[0].id = Some("done".into());
            ops::save_workflow(&site.server, "raised", &workflow, Expect::Absent, "setup").unwrap();
            site.server
                .delete(&DocPath::workflow("raised").unwrap(), Expect::Any, "setup")
                .unwrap();
        }
        let laptop = site.clone("laptop");
        // The earlier request has no answer and its working bytes have been reverted.
        // It stays pending, independently of the paths admitted in this round.
        let unanswered = DocPath::events(&ItemId::generate());
        write(&laptop, &unanswered, b"queued\n");
        let queued = Probe::new(&site.remote, |call, _, after| {
            if !after && *call == Call::Put(unanswered.clone()) {
                return Err(RemoteError::Transport("queued".into()));
            }
            Ok(())
        });
        assert!(sync(&laptop, &queued, &options()).is_err());
        laptop.delete(&unanswered, Expect::Any, "setup").unwrap();
        let idle = sync(&laptop, &site.remote, &options()).unwrap();
        assert_eq!(idle.pending, std::slice::from_ref(&unanswered));
        let waiting = laptop.state_dir().join("sync/unacknowledged.json");
        let earlier = fs::read(&waiting).unwrap();

        write(&laptop, &first, &simple);
        if downgrade {
            laptop.delete(&second, Expect::Any, "laptop").unwrap();
        } else {
            let mut draft = Workflow::simple();
            draft.name = "working edit".into();
            write(&laptop, &second, &draft.to_bytes());
        }
        let replacement = if downgrade {
            MARKER.to_vec()
        } else {
            name("later local name")
        };
        let mut local = laptop.preview_snapshot().unwrap();
        local.docs.insert(marker.clone(), Hash::of(&replacement));
        let mut server = site.server.preview_snapshot().unwrap();
        server.docs.insert(first.clone(), Hash::of(&simple));
        server.head += 1;
        let base_dir = laptop.state_dir().join("sync/base");
        let mut bases = tree(&base_dir);
        bases.insert(first.to_string(), simple.clone());
        let mut state = SyncState::load(&laptop).unwrap().unwrap();
        state.docs.insert(
            first.clone(),
            noted_sync::state::DocState {
                hash: Hash::of(&simple),
            },
        );
        let probe = Probe::new(&site.remote, |call, _, after| {
            if after && *call == Call::Put(first.clone()) {
                fs::write(laptop.dir().join(marker.as_str()), &replacement).unwrap();
            }
            Ok(())
        });
        let report = sync(&laptop, &probe, &options()).unwrap();
        assert_eq!(
            probe.calls.into_inner(),
            [
                Call::Info,
                Call::Changes(state.last_seq),
                Call::Put(first.clone())
            ]
        );
        assert_eq!(
            report.actions,
            [SyncAction {
                path: first.clone(),
                kind: ActionKind::Pushed
            }]
        );
        let mut pending = vec![marker.clone(), second, unanswered.clone()];
        pending.sort();
        assert_eq!(report.pending, pending);
        assert_eq!(fs::read(waiting).unwrap(), earlier);
        assert!(!laptop.state_dir().join("sync/inflight.json").exists());
        assert_eq!(tree(&base_dir), bases);
        let saved = SyncState::load(&laptop).unwrap().unwrap();
        state.last_sync = saved.last_sync;
        assert_eq!(saved, state);
        assert_eq!(laptop.preview_snapshot().unwrap(), local);
        assert_eq!(site.server.preview_snapshot().unwrap(), server);
    }
}

#[test]
fn raise_during_dependent_put_rechecks_server_capacity_before_the_next_request() {
    let site = Site::new();
    let laptop = site.clone("laptop");
    let first = DocPath::workflow("first").unwrap();
    let second = DocPath::workflow("second").unwrap();
    let simple = Workflow::simple().to_bytes();
    write(&laptop, &first, &simple);
    write(&laptop, &second, &simple);
    let cursor = SyncState::load(&laptop).unwrap().unwrap().last_seq;
    let mut server = site.server.preview_snapshot().unwrap();
    server.docs.insert(first.clone(), Hash::of(&simple));
    server.head += 1;
    let mut probe = Probe::new(&site.remote, |call, _, after| {
        if after && *call == Call::Put(first.clone()) {
            let mut workflow = Workflow::simple();
            workflow.stages[0].id = Some("done".into());
            ops::save_workflow(
                &laptop,
                "raised",
                &workflow,
                Expect::Absent,
                "during upload",
            )
            .unwrap();
        }
        Ok(())
    });
    probe.legacy_info = true;
    assert!(matches!(
        sync(&laptop, &probe, &options()),
        Err(SyncError::Unsupported {
            what: "server schema",
            found: 2,
            supported: 1
        })
    ));
    assert_eq!(
        probe.calls.into_inner(),
        [Call::Info, Call::Changes(cursor), Call::Put(first.clone())]
    );
    assert_eq!(site.server.preview_snapshot().unwrap(), server);
    assert_eq!(read_base(&laptop, &first).unwrap(), Some(simple));
    assert_eq!(read_base(&laptop, &second).unwrap(), None);
}

#[test]
fn rename_during_eager_download_defers_the_next_blob_get() {
    let site = Site::new();
    let mut hashes = [blob(&site.server, b"one"), blob(&site.server, b"two")];
    hashes.sort();
    let laptop = site.clone("laptop");
    for h in hashes {
        fs::remove_file(
            laptop
                .dir()
                .join(DocPath::blob_meta(&h).as_str())
                .with_extension(""),
        )
        .unwrap();
    }
    let marker = DocPath::config();
    let cursor = SyncState::load(&laptop).unwrap().unwrap().last_seq;
    let server = site.server.preview_snapshot().unwrap();
    let probe = Probe::new(&site.remote, |call, _, after| {
        if after && call == &Call::GetBlob {
            write(&laptop, &marker, &name("local rename"));
        }
        Ok(())
    });
    let report = sync(&laptop, &probe, &options()).unwrap();
    assert_eq!(
        probe.calls.into_inner(),
        [Call::Info, Call::Changes(cursor), Call::GetBlob]
    );
    assert_eq!(report.pending, std::slice::from_ref(&marker));
    assert!(laptop.has_blob(&hashes[0]));
    assert!(!laptop.has_blob(&hashes[1]));
    assert_eq!(site.server.preview_snapshot().unwrap(), server);
}

#[test]
fn needs_schema_on_page_one_takes_marker_before_staging_then_finishes_page_two() {
    for dry_run in [true, false] {
        let site = Site::fixture("store-basic");
        let laptop = site.clone("laptop");
        let item = archived_todo();
        let marker = DocPath::config();
        let edited = multiline_todo(&site.server).to_bytes();
        let before = tree(laptop.dir());
        let cursor = SyncState::load(&laptop).unwrap().unwrap().last_seq;
        let mut probe = Probe::new(&site.remote, |call, _, after| {
            if *call == Call::Info && after {
                fs::write(site.server.dir().join(item.as_str()), &edited).unwrap();
                site.server.reconcile().unwrap();
                ops::raise_schema(&site.server, "phone").unwrap().unwrap();
            }
            if *call == Call::Get(marker.clone()) && !after {
                assert_eq!(tree(laptop.dir()), before, "preflight must precede staging");
            }
            Ok(())
        });
        probe.limit = 1;
        let report = sync(
            &laptop,
            &probe,
            &SyncOptions {
                dry_run,
                ..options()
            },
        )
        .unwrap();
        assert_eq!(
            probe.calls.into_inner(),
            [
                Call::Info,
                Call::Changes(cursor),
                Call::Get(item.clone()),
                Call::Get(marker.clone()),
                Call::Changes(cursor + 1)
            ]
        );
        assert_eq!(report.pulled, 2);
        assert_eq!(report.actions[0].path, marker);
        assert_eq!(report.actions[1].path, item);
        if dry_run {
            assert_eq!(tree(laptop.dir()), before);
        } else {
            assert_eq!(docs(&laptop), docs(&site.server));
            assert_eq!(
                SyncState::load(&laptop).unwrap().unwrap().last_seq,
                cursor + 2
            );
        }
    }
}

#[test]
fn base_equal_server_marker_allows_fetched_item_while_lower_local_marker_is_kept() {
    let site = Site::fixture("store-basic");
    let item = archived_todo();
    let original = bytes(&site.server, &item);
    raise_with_note(&site.server);
    let edited = bytes(&site.server, &item);
    // A marker can legitimately stay at 2 on a store of all schema-1 docs.
    write(&site.server, &item, &original);
    let laptop = site.clone("laptop");
    let marker = DocPath::config();
    assert_eq!(
        read_base(&laptop, &marker).unwrap().unwrap(),
        bytes(&site.server, &marker)
    );
    fs::write(laptop.dir().join(marker.as_str()), MARKER).unwrap();
    write(&site.server, &item, &edited);
    let before = tree(laptop.dir());
    for dry_run in [true, false] {
        let probe = recorded(&site.remote);
        let error = sync(
            &laptop,
            &probe,
            &SyncOptions {
                dry_run,
                ..options()
            },
        )
        .unwrap_err();
        assert!(
            matches!(error, SyncError::Store(noted_core::StoreError::NeedsSchema { path, needs: 2, states: 1 }) if path == item)
        );
        assert!(
            matches!(&probe.calls.borrow()[..], [Call::Info, Call::Get(a), Call::Changes(_), Call::Get(p), Call::Get(b)] if a == &marker && b == &marker && p == &item)
        );
        assert_eq!(tree(laptop.dir()), before);
    }
}

#[test]
fn preview_refuses_an_intent_appearing_during_remote_reads() {
    let site = Site::new();
    let client = site.clone("client");
    let preview = Store::open_for_preview(client.dir()).unwrap();
    let opts = SyncOptions {
        dry_run: true,
        ..options()
    };
    let path = DocPath::item(&ItemId::generate());
    let intent = client.state_dir().join("operation.json");
    for during in [Call::Info, Call::Changes(site.remote.info().unwrap().seq)] {
        let probe = Probe::new(&site.remote, |call, _, after| {
            if after && call == &during {
                fs::write(&intent, serde_json::to_vec(&path).unwrap()).unwrap();
            }
            Ok(())
        });
        let error = sync(&preview, &probe, &opts).unwrap_err();
        assert!(error.to_string().contains("needs recovery"), "{error}");
        assert!(intent.exists());
        Store::open(client.dir()).unwrap();
        assert!(!intent.exists());
    }
    // Local observations release the writer lock before calling back into the same store.
    let self_remote = Probe::new(&site.remote, |call, _, _| {
        if matches!(call, Call::Changes(_)) {
            site.server.plan_head().unwrap();
        }
        Ok(())
    });
    assert!(
        sync(&site.server, &self_remote, &opts)
            .unwrap()
            .actions
            .is_empty()
    );
}

#[test]
fn every_pull_row_and_paginated_coalescing() {
    let site = Site::new();
    let paths: Vec<_> = (1..=7)
        .map(|n| DocPath::events(&ItemId::from_parts(0, n)))
        .collect();
    for p in &paths {
        write(&site.server, p, b"base\n");
    }
    let client = site.clone("client");
    let start = status(&client).unwrap().last_seq;
    let [same, echo, take, gone, keep, restore, merge] = paths.as_slice() else {
        unreachable!()
    };
    for p in &paths {
        write(&site.server, p, b"intermediate\n");
    } // none of these should be fetched
    write(&site.server, same, b"same\n");
    write(&client, same, b"same\n");
    write(&site.server, echo, b"base\n");
    write(&client, echo, b"laptop\n");
    write(&site.server, take, b"phone\n");
    site.server.delete(gone, Expect::Any, "phone").unwrap();
    site.server.delete(keep, Expect::Any, "phone").unwrap();
    write(&client, keep, b"resurrect\n");
    client.delete(restore, Expect::Any, "laptop").unwrap();
    write(&site.server, restore, b"restore\n");
    write(&client, merge, b"\xff\n");
    let unknown = br#"{"actor":"phone","extra":42,"type":"future","id":"00000000000000000000000001","at":"2026-01-01T00:00:00Z"}"#;
    write(&site.server, merge, unknown);
    let mut remote = Probe::new(&site.remote, |_, _, _| Ok(()));
    remote.limit = 2;
    let local_before = tree(client.dir());
    let server_before = docs(&site.server);
    let head = site.server.head_seq();
    let dry = sync(
        &client,
        &remote,
        &SyncOptions {
            dry_run: true,
            ..options()
        },
    )
    .unwrap();
    assert!(dry.dry_run);
    assert_eq!(tree(client.dir()), local_before);
    assert_eq!(docs(&site.server), server_before);
    assert_eq!(site.server.head_seq(), head);
    let calls = remote.calls.take();
    assert_eq!(
        calls
            .iter()
            .filter(|c| matches!(c, Call::Changes(_)))
            .count(),
        4
    );
    assert!(calls.contains(&Call::Changes(start)));
    assert!(
        !calls
            .iter()
            .any(|c| matches!(c, Call::Put(_) | Call::Delete(_)))
    );
    let done = sync(&client, &remote, &options()).unwrap();
    assert_eq!(dry.actions, done.actions);
    let kinds = |p: &DocPath| {
        done.actions
            .iter()
            .filter(|a| a.path == *p)
            .map(|a| a.kind)
            .collect::<Vec<_>>()
    };
    assert!(kinds(same).is_empty());
    assert_eq!(kinds(echo), [ActionKind::Pushed]);
    assert_eq!(kinds(take), [ActionKind::Pulled]);
    assert_eq!(kinds(gone), [ActionKind::DeletedLocal]);
    assert_eq!(kinds(keep), [ActionKind::Pushed]);
    assert_eq!(kinds(restore), [ActionKind::Pulled]);
    assert_eq!(kinds(merge), [ActionKind::Merged, ActionKind::Pushed]);
    assert_eq!(
        bytes(&client, merge),
        [unknown.as_slice(), b"\nbase\n\xff\n"].concat()
    );
    assert_eq!(docs(&client), docs(&site.server));
}

#[test]
fn surviving_item_keeps_opaque_history_across_pages_rescan_and_retry() {
    for rescan in [false, true] {
        let mut site = Site::new();
        let ids = [(); 4].map(|_| ItemId::generate());
        let [local_edit, remote_edit, local_delete, remote_delete] = ids;
        let history = b"\nopaque\xff\r\n{\"future\":true}\nno final LF";
        let edited = |id, title: &str| {
            let mut item = Item::parse(NOTE).unwrap();
            item.id = id;
            item.title = title.into();
            item.to_bytes()
        };
        for id in ids {
            write(&site.server, &DocPath::events(&id), history);
            write(&site.server, &DocPath::item(&id), &edited(id, "base"));
        }
        let client = site.clone("client");
        for id in [remote_edit, local_delete] {
            ops::delete_item(
                &client,
                &Index::build(&client).unwrap(),
                &id,
                ops::DeleteMode::Subtree,
                "client",
            )
            .unwrap();
        }
        write(
            &client,
            &DocPath::item(&local_edit),
            &edited(local_edit, "client"),
        );
        // Tombstones for logs arrive before the corresponding item tombstones.
        for id in [local_edit, remote_delete] {
            for path in [DocPath::events(&id), DocPath::item(&id)] {
                site.server.delete(&path, Expect::Any, "server").unwrap();
            }
        }
        write(
            &site.server,
            &DocPath::item(&remote_edit),
            &edited(remote_edit, "server"),
        );
        if rescan {
            site.rebuild_server(|_| {});
            assert!(site.remote.info().unwrap().seq < status(&client).unwrap().last_seq);
        }
        let mut paged = Probe::new(&site.remote, |_, _, _| Ok(()));
        paged.limit = 1;
        let before = tree(client.dir());
        let server_before = docs(&site.server);
        let preview = sync(
            &client,
            &paged,
            &SyncOptions {
                dry_run: true,
                ..options()
            },
        )
        .unwrap();
        assert_eq!(tree(client.dir()), before);
        assert_eq!(docs(&site.server), server_before);
        assert!(preview.pending.is_empty() && preview.parked.is_empty());
        for (id, kind) in [
            (local_edit, ActionKind::Pushed),
            (remote_edit, ActionKind::Pulled),
            (local_delete, ActionKind::DeletedRemote),
            (remote_delete, ActionKind::DeletedLocal),
        ] {
            assert!(preview.actions.contains(&SyncAction {
                path: DocPath::events(&id),
                kind
            }));
        }
        let mut interrupted = Probe::new(&site.remote, |call, _, after| {
            if !after && call == &Call::Get(DocPath::events(&local_edit)) {
                return Err(RemoteError::Transport("interrupted log decision".into()));
            }
            Ok(())
        });
        interrupted.limit = 1;
        assert!(sync(&client, &interrupted, &options()).is_err());
        let client = Store::open(client.dir()).unwrap();
        sync(&client, &paged, &options()).unwrap();
        for (id, title) in [(local_edit, "client"), (remote_edit, "server")] {
            let log = DocPath::events(&id);
            assert_eq!(bytes(&client, &DocPath::item(&id)), edited(id, title));
            assert_eq!(bytes(&client, &log), history);
            assert_eq!(read_base(&client, &log).unwrap().unwrap(), history);
        }
        for id in [local_delete, remote_delete] {
            for p in [DocPath::item(&id), DocPath::events(&id)] {
                assert!(client.read(&p).unwrap().is_none());
                assert!(read_base(&client, &p).unwrap().is_none());
            }
        }
        assert_eq!(docs(&client), docs(&site.server));
        assert!(
            sync(&client, &paged, &options())
                .unwrap()
                .actions
                .is_empty()
        );
    }
}

#[test]
fn checklist_reorder_merges_with_title_and_parks_incompatible_local_order() {
    for competing in [false, true] {
        let site = Site::new();
        let mut base = Item::parse(NOTE).unwrap();
        base.kind = Kind::Todo;
        base.todo = Some(noted_core::Todo::new(
            None,
            ["first", "second", "third"]
                .map(noted_core::Stage::new)
                .to_vec(),
        ));
        let p = DocPath::item(&base.id);
        write(&site.server, &p, &base.to_bytes());
        let client = site.clone("client");
        let mut local = base.clone();
        local.todo.as_mut().unwrap().stages.swap(0, 1);
        let original = String::from_utf8(local.to_bytes())
            .unwrap()
            .replacen("+++\n", "+++\n# handwritten\n", 1)
            .into_bytes();
        write(&client, &p, &original);
        let mut remote = base;
        remote.title = "phone title".into();
        if competing {
            remote.todo.as_mut().unwrap().stages.swap(1, 2);
        }
        write(&site.server, &p, &remote.to_bytes());
        let before = tree(client.dir());
        let dry = sync(
            &client,
            &site.remote,
            &SyncOptions {
                dry_run: true,
                ..options()
            },
        )
        .unwrap();
        assert_eq!(tree(client.dir()), before);
        let report = sync(&client, &site.remote, &options()).unwrap();
        assert_eq!(report.actions, dry.actions);
        assert_eq!(report.parked.len(), usize::from(competing));
        let mut expected = remote.clone();
        if competing {
            let park = read_conflict(&client, &report.parked[0].id).unwrap();
            assert_eq!(park.meta.conflicts.len(), 1);
            assert_eq!(park.meta.conflicts[0].key, "todo.stages.order");
            assert_eq!(park.local, original);
            assert_eq!(park.remote, remote.to_bytes());
        } else {
            expected.todo = local.todo;
        }
        assert_eq!(bytes(&site.server, &p), expected.to_bytes());
        assert_eq!(bytes(&client, &p), expected.to_bytes());
        assert!(
            sync(&client, &site.remote, &options())
                .unwrap()
                .actions
                .is_empty()
        );
    }
}

#[test]
fn delayed_v1_log_delete_after_another_clone_restores_item() {
    for deleter_first in [false, true] {
        let site = Site::new();
        let (item, original) = note("base");
        let id = item.item_id().unwrap();
        let log = DocPath::events(&id);
        let history = b"\xff creation\r\nopaque activity without final LF";
        write(&site.server, &item, &original);
        write(&site.server, &log, history);
        let a = site.clone("deleter");
        let b = site.clone("editor");
        ops::delete_item(
            &a,
            &Index::build(&a).unwrap(),
            &id,
            ops::DeleteMode::Subtree,
            "deleter",
        )
        .unwrap();
        let edited = note("handwritten item-only edit").1;
        fs::write(b.dir().join(item.as_str()), &edited).unwrap();
        let relay = Probe::new(&site.remote, |call, _, after| {
            if !after && call == &Call::Delete(log.clone()) {
                assert!(site.server.read(&item).unwrap().is_none());
                sync(&b, &site.remote, &options()).unwrap();
                assert_eq!(bytes(&site.server, &item), edited);
                assert_eq!(bytes(&site.server, &log), history);
            }
            Ok(())
        });
        let sent = sync(&a, &relay, &options()).unwrap();
        assert!(site.server.read(&log).unwrap().is_none()); // a plain v1 server accepted the delayed DELETE
        assert!(
            sent.recovery
                .iter()
                .any(|p| fs::read(a.dir().join(p)).unwrap() == history)
        );
        let clients = if deleter_first { [&a, &b] } else { [&b, &a] };
        let before = tree(clients[0].dir());
        let preview = sync(
            clients[0],
            &site.remote,
            &SyncOptions {
                dry_run: true,
                ..options()
            },
        )
        .unwrap();
        assert!(site.server.read(&log).unwrap().is_none());
        assert_eq!(tree(clients[0].dir()), before);
        let repaired = sync(clients[0], &site.remote, &options()).unwrap();
        assert_eq!(repaired.actions, preview.actions);
        assert_eq!(repaired.recovery, preview.recovery);
        assert!(
            repaired
                .recovery
                .iter()
                .any(|p| fs::read(clients[0].dir().join(p)).unwrap() == history)
        );
        assert_eq!(bytes(&site.server, &log), history);
        sync(clients[1], &site.remote, &options()).unwrap();
        for client in clients {
            assert_eq!(bytes(client, &item), edited);
            assert_eq!(bytes(client, &log), history);
            assert_eq!(read_base(client, &log).unwrap().unwrap(), history);
            assert!(
                sync(client, &site.remote, &options())
                    .unwrap()
                    .actions
                    .is_empty()
            );
        }
    }
}

#[test]
fn standalone_log_delete_is_recoverable_without_repopulating_a_later_item() {
    let site = Site::new();
    let (item, original) = note("base");
    let log = DocPath::events(&item.item_id().unwrap());
    write(&site.server, &item, &original);
    write(&site.server, &log, b"history");
    let client = site.clone("client");
    client.delete(&log, Expect::Any, "editor").unwrap();
    let deleted = sync(&client, &site.remote, &options()).unwrap();
    let copy = client.dir().join(deleted.recovery.first().unwrap());
    assert_eq!(fs::read(&copy).unwrap(), b"history");
    client.delete(&item, Expect::Any, "editor").unwrap();
    sync(&client, &site.remote, &options()).unwrap();
    write(&site.server, &item, &note("new item without history").1);
    sync(&client, &site.remote, &options()).unwrap();
    assert!(site.server.read(&log).unwrap().is_none());
    assert_eq!(docs(&client), docs(&site.server));
    assert_eq!(fs::read(copy).unwrap(), b"history");
}

#[test]
fn stale_item_delete_does_not_send_matching_log_delete() {
    let site = Site::new();
    let (item, base) = note("initial");
    let id = item.item_id().unwrap();
    let log = DocPath::events(&id);
    write(&site.server, &item, &base);
    write(&site.server, &log, b"\xffhistory");
    let client = site.clone("client");
    ops::delete_item(
        &client,
        &Index::build(&client).unwrap(),
        &id,
        ops::DeleteMode::Subtree,
        "client",
    )
    .unwrap();
    let probe = Probe::new(&site.remote, |call, _, after| {
        if !after && call == &Call::Delete(item.clone()) {
            write(&site.server, &item, &note("late edit").1);
        }
        Ok(())
    });
    let report = sync(&client, &probe, &options()).unwrap();
    assert_eq!(report.rounds, 2);
    assert!(!probe.calls.take().contains(&Call::Delete(log.clone())));
    assert_eq!(bytes(&client, &log), b"\xffhistory");
    assert_eq!(bytes(&client, &item), note("late edit").1);
    assert_eq!(docs(&client), docs(&site.server));
    assert!(
        sync(&client, &probe, &options())
            .unwrap()
            .actions
            .is_empty()
    );
}

#[test]
fn stale_pushes_stop_after_five_rounds() {
    let site = Site::new();
    let p = DocPath::events(&ItemId::generate());
    write(&site.server, &p, b"base\n");
    let client = site.clone("client");
    write(&client, &p, b"laptop\n");
    let remote = Probe::new(&site.remote, |c, n, after| {
        if !after && c == &Call::Put(p.clone()) {
            write(&site.server, &p, format!("phone {n}\n").as_bytes());
        }
        Ok(())
    });
    let report = sync(&client, &remote, &options()).unwrap();
    assert_eq!(report.rounds, limits::MAX_SYNC_ROUNDS);
    assert_eq!(report.pending, std::slice::from_ref(&p));
    assert_eq!(report.pushed, 0);
    assert!(
        sync(&client, &site.remote, &options())
            .unwrap()
            .pending
            .is_empty()
    );
    assert_eq!(docs(&client), docs(&site.server));
}

#[test]
fn get_races_remote_update_or_deletion_and_local_edit() {
    for delete in [false, true] {
        let site = Site::new();
        let (p, base) = note("base\n");
        write(&site.server, &p, &base);
        let client = site.clone("client");
        write(&site.server, &p, &note("intermediate\n").1);
        let remote = Probe::new(&site.remote, |c, _, after| {
            if !after && c == &Call::Get(p.clone()) {
                if delete {
                    site.server.delete(&p, Expect::Any, "phone").unwrap();
                } else {
                    write(&site.server, &p, &note("latest\n").1);
                }
                let mut item = Item::parse(&base).unwrap();
                item.title = "intervening title".into();
                write(&client, &p, &item.to_bytes());
            }
            Ok(())
        });
        sync(&client, &remote, &options()).unwrap();
        let item = Item::parse(&bytes(&client, &p)).unwrap();
        assert_eq!(item.title, "intervening title");
        assert_eq!(item.body, if delete { "base\n" } else { "latest\n" });
        assert_eq!(docs(&client), docs(&site.server));
        assert_eq!(
            read_base(&client, &p).unwrap().unwrap(),
            bytes(&site.server, &p)
        );
        write(&site.server, &p, &note("yet later\n").1);
        sync(&client, &site.remote, &options()).unwrap();
        assert_eq!(bytes(&client, &p), note("yet later\n").1);
    }
}

#[test]
fn get_must_match_the_feed_even_after_transient_bytes_or_a_404() {
    let site = Site::new();
    let (p, base) = note("base\n");
    write(&site.server, &p, &base);
    let client = site.clone("client");
    let cursor = status(&client).unwrap().last_seq;
    let durable = note("durable\n").1;
    write(&site.server, &p, &durable);
    let head = site.server.head_seq();
    let remote = Probe::new(&site.remote, |_, _, _| Ok(()));
    let transient = Some(note("unjournaled\n").1);
    remote
        .doc_reads
        .replace(vec![transient.clone(); limits::MAX_SYNC_ROUNDS as usize]);
    let error = sync(&client, &remote, &options()).unwrap_err().to_string();
    assert!(error.contains(p.as_str()) && error.contains("change feed"));
    assert_eq!(status(&client).unwrap().last_seq, cursor);
    assert_eq!(bytes(&client, &p), base);
    assert_eq!(read_base(&client, &p).unwrap(), Some(base));
    remote.doc_reads.replace(vec![None, transient]);
    let done = sync(&client, &remote, &options()).unwrap();
    assert_eq!(done.pulled, 1);
    assert_eq!(bytes(&client, &p), durable);
    assert_eq!(read_base(&client, &p).unwrap(), Some(durable));
    assert_eq!(site.server.head_seq(), head);
    assert_eq!(status(&client).unwrap().last_seq, head);

    site.server.delete(&p, Expect::Any, "test").unwrap();
    let latest = note("recreated\n").1;
    let recreated = Probe::new(&site.remote, |call, _, after| {
        if after && matches!(call, Call::Changes(_)) {
            write(&site.server, &p, &latest);
        }
        Ok(())
    });
    assert_eq!(sync(&client, &recreated, &options()).unwrap().pulled, 1);
    assert_eq!(bytes(&client, &p), latest);
    assert_eq!(status(&client).unwrap().last_seq, site.server.head_seq());
}

#[test]
fn rebuilt_journal_reconciles_missing_tombstones_and_survives_interruption() {
    let mut site = Site::new();
    let (item, base) = note("body\n");
    write(&site.server, &item, &base);
    let titled = |title: &str| {
        let mut item = Item::parse(&base).unwrap();
        item.title = title.into();
        item.to_bytes()
    };
    let logs: Vec<_> = (0..3)
        .map(|n| DocPath::events(&ItemId::from_parts(0, n)))
        .collect();
    let [gone, revive, merge] = logs.as_slice() else {
        unreachable!()
    };
    for p in &logs {
        write(&site.server, p, b"base\n");
    }
    for n in 0..25 {
        write(
            &site.server,
            &DocPath::config(),
            &name(&format!("name {n}")),
        );
    }
    let client = site.clone("client");
    let old = status(&client).unwrap().last_seq;
    let loser = titled("offline title");
    let winner = titled("new server title");
    write(&client, &item, &loser);
    write(&client, revive, b"recreate\n");
    write(&client, merge, b"base\n\xff\n");
    let url = site.remote.url().to_owned();
    site.rebuild_server(|root| {
        fs::remove_file(root.join(gone.as_str())).unwrap();
        fs::remove_file(root.join(revive.as_str())).unwrap();
        fs::write(root.join(item.as_str()), &winner).unwrap();
        fs::write(root.join(merge.as_str()), b"phone\n").unwrap();
    });
    assert_eq!(site.remote.url(), url);
    assert!(site.remote.info().unwrap().seq < old);
    let before = tree(client.dir());
    let head = site.server.head_seq();
    let dry = sync(
        &client,
        &site.remote,
        &SyncOptions {
            dry_run: true,
            ..options()
        },
    )
    .unwrap();
    assert!(
        dry.actions
            .iter()
            .any(|a| a.path == *gone && a.kind == ActionKind::DeletedLocal)
    );
    assert_eq!(tree(client.dir()), before);
    assert_eq!(site.server.head_seq(), head);
    // Stop while looking up an absent base, after merging and parking the live documents.
    let failing = Probe::new(&site.remote, |call, _, _| {
        if call == &Call::Get(gone.clone()) {
            Err(RemoteError::Transport("offline".into()))
        } else {
            Ok(())
        }
    });
    assert!(sync(&client, &failing, &options()).is_err());
    assert_eq!(status(&client).unwrap().last_seq, old);
    let parked = conflicts(&client).unwrap();
    assert_eq!(parked.len(), 1);
    assert_eq!(read_conflict(&client, &parked[0].id).unwrap().local, loser);
    for n in 0..old {
        write(
            &site.server,
            &DocPath::config(),
            &name(&format!("restart {n}")),
        );
    }
    assert!(site.remote.info().unwrap().seq >= old);
    let reopened = Store::open(client.dir()).unwrap();
    sync(&reopened, &site.remote, &options()).unwrap();
    assert!(reopened.read(gone).unwrap().is_none());
    assert_eq!(bytes(&reopened, revive), b"recreate\n");
    assert_eq!(bytes(&reopened, &item), winner);
    assert_eq!(bytes(&reopened, merge), b"base\nphone\n\xff\n");
    assert_eq!(conflicts(&reopened).unwrap(), parked);
    assert_eq!(docs(&site.server), docs(&reopened));
    assert!(
        sync(&reopened, &site.remote, &options())
            .unwrap()
            .actions
            .is_empty()
    );
}

#[test]
fn changing_url_for_same_store_rescans_even_with_a_larger_head() {
    let site = Site::new();
    let destination = Site::new();
    let p = DocPath::events(&ItemId::generate());
    write(&site.server, &p, b"only on original server\n");
    let laptop = site.clone("laptop");
    for n in 0..10 {
        write(
            &destination.server,
            &DocPath::config(),
            &name(&format!("destination {n}")),
        );
    }
    assert!(destination.remote.info().unwrap().seq > status(&laptop).unwrap().last_seq);
    let report = sync(&laptop, &destination.remote, &options()).unwrap();
    assert_eq!(report.pushed, 0);
    assert!(
        report
            .actions
            .iter()
            .any(|a| a.path == p && a.kind == ActionKind::DeletedLocal)
    );
    assert_eq!(docs(&laptop), docs(&destination.server));
}

#[test]
fn late_put_and_delete_keep_a_local_reversion_in_this_or_a_later_pull() {
    for delete in [false, true] {
        for across_runs in [false, true] {
            let site = Site::new();
            let path = DocPath::events(&ItemId::generate());
            let base = b"base\n\xff\n";
            let sent = b"attempted\n\xfe\n";
            write(&site.server, &path, base);
            let laptop = site.clone("laptop");
            let request = if delete {
                laptop.delete(&path, Expect::Any, "laptop").unwrap();
                Call::Delete(path.clone())
            } else {
                write(&laptop, &path, sent);
                Call::Put(path.clone())
            };
            let delayed = Probe::new(&site.remote, |c, _, after| {
                if !after && *c == request {
                    return Err(RemoteError::Transport("request still queued".into()));
                }
                Ok(())
            });
            assert!(sync(&laptop, &delayed, &options()).is_err());
            write(&laptop, &path, base);
            let deliver = || {
                let original = Expect::Hash(Hash::of(base));
                if delete {
                    site.remote.delete_doc(&path, original).unwrap();
                } else {
                    site.remote.put_doc(&path, sent, original).unwrap();
                }
            };
            if across_runs {
                let empty = sync(&laptop, &site.remote, &options()).unwrap();
                assert!(empty.actions.is_empty());
                assert_eq!(empty.pending, std::slice::from_ref(&path));
                let other = DocPath::events(&ItemId::generate());
                write(&laptop, &other, b"unrelated\n");
                assert_eq!(sync(&laptop, &site.remote, &options()).unwrap().pushed, 1);
                assert_eq!(bytes(&site.server, &other), b"unrelated\n");
                // Consume the unrelated echo, advancing past the original request's cursor.
                sync(&laptop, &site.remote, &options()).unwrap();
                assert_eq!(
                    status(&laptop).unwrap().pending,
                    std::slice::from_ref(&path)
                );
                deliver();
                let before = tree(laptop.dir());
                let head = site.server.head_seq();
                let dry = sync(
                    &laptop,
                    &site.remote,
                    &SyncOptions {
                        dry_run: true,
                        ..options()
                    },
                )
                .unwrap();
                assert_eq!(dry.pushed, 1);
                assert!(dry.pending.is_empty());
                assert_eq!(tree(laptop.dir()), before);
                assert_eq!(site.server.head_seq(), head);
            }
            let remote = Probe::new(&site.remote, |c, _, after| {
                if !across_runs && *c == Call::Info && after {
                    deliver();
                }
                Ok(())
            });
            let reopened = Store::open(laptop.dir()).unwrap();
            let done = sync(&reopened, &remote, &options()).unwrap();
            assert_eq!(done.pushed, 1);
            assert!(done.pending.is_empty());
            assert!(done.parked.is_empty());
            assert_eq!(bytes(&reopened, &path), base);
            assert_eq!(bytes(&site.server, &path), base);
            assert!(
                sync(&reopened, &site.remote, &options())
                    .unwrap()
                    .actions
                    .is_empty()
            );
        }
    }
}

#[test]
fn settling_one_late_write_does_not_acknowledge_a_different_queued_write() {
    let site = Site::new();
    let path = DocPath::events(&ItemId::generate());
    let base = b"base\n";
    write(&site.server, &path, base);
    let laptop = site.clone("laptop");
    let drafts = [b"first\n".as_slice(), b"second\n"];
    let delayed = Probe::new(&site.remote, |c, _, after| {
        if *c == Call::Put(path.clone()) && !after {
            return Err(RemoteError::Transport("still queued".into()));
        }
        Ok(())
    });
    for draft in drafts {
        write(&laptop, &path, draft);
        assert!(sync(&laptop, &delayed, &options()).is_err());
    }
    write(&laptop, &path, base);
    // Both outstanding requests originally expected B. The local reversion makes that
    // precondition true again after each late delivery.
    let idle = sync(&laptop, &site.remote, &options()).unwrap();
    assert_eq!(idle.pending, std::slice::from_ref(&path));
    for (i, draft) in drafts.into_iter().enumerate() {
        site.remote
            .put_doc(&path, draft, Expect::Hash(Hash::of(base)))
            .unwrap();
        let done = sync(&laptop, &site.remote, &options()).unwrap();
        assert_eq!(done.pushed, 1);
        assert_eq!(bytes(&site.server, &path), base);
        assert_eq!(bytes(&laptop, &path), base);
        assert_eq!(done.pending.is_empty(), i == 1);
    }
}

#[test]
fn matching_phone_put_and_delete_remain_recoverable_after_another_push() {
    for deferred in [false, true] {
        for delete in [false, true] {
            let site = Site::new();
            let path = DocPath::events(&ItemId::generate());
            let base = b"original\n";
            let phone = b"matching phone version\xff";
            let local = b"subsequent local version\xfe";
            write(&site.server, &path, base);
            let laptop = site.clone("laptop");
            let request = if delete {
                laptop.delete(&path, Expect::Any, "laptop").unwrap();
                Call::Delete(path.clone())
            } else {
                write(&laptop, &path, phone);
                Call::Put(path.clone())
            };
            let unsent = Probe::new(&site.remote, |c, _, after| {
                if !after && *c == request {
                    return Err(RemoteError::Transport("not delivered".into()));
                }
                Ok(())
            });
            assert!(sync(&laptop, &unsent, &options()).is_err());
            if deferred {
                write(&laptop, &path, base);
                assert_eq!(
                    sync(&laptop, &site.remote, &options()).unwrap().pending,
                    std::slice::from_ref(&path)
                );
            }
            write(&laptop, &path, local);
            let condition = Expect::Hash(Hash::of(base));
            let evidence = laptop
                .state_dir()
                .join("conflicts/unacknowledged")
                .join(path.as_str());
            let matched = if delete {
                site.server.delete(&path, condition, "phone").unwrap();
                evidence.join("absent")
            } else {
                site.server.write(&path, phone, condition, "phone").unwrap();
                evidence.join(Hash::of(phone).to_string())
            };
            let before = tree(laptop.dir());
            let head = site.server.head_seq();
            let dry = sync(
                &laptop,
                &site.remote,
                &SyncOptions {
                    dry_run: true,
                    ..options()
                },
            )
            .unwrap();
            assert_eq!(tree(laptop.dir()), before);
            assert_eq!(site.server.head_seq(), head);

            // Failure to publish the matched version must precede adoption or a conditional push.
            fs::create_dir_all(&matched).unwrap();
            assert!(sync(&laptop, &site.remote, &options()).is_err());
            assert_eq!(site.server.head_seq(), head);
            assert_eq!(
                read_base(&laptop, &path).unwrap().as_deref(),
                Some(base.as_slice())
            );
            fs::remove_dir(&matched).unwrap();
            let done = sync(&laptop, &site.remote, &options()).unwrap();
            assert_eq!(done.actions, dry.actions);
            assert!(done.parked.is_empty() && done.pending.is_empty());
            assert_eq!(bytes(&site.server, &path), local);
            write(&laptop, &path, b"next edit\n");
            assert_eq!(sync(&laptop, &site.remote, &options()).unwrap().pushed, 1);
            assert_eq!(
                fs::read(matched).unwrap(),
                if delete { &[] } else { phone.as_slice() }
            );
            assert_eq!(
                fs::read(evidence.join(Hash::of(local).to_string())).unwrap(),
                local
            );
        }
    }
}

#[test]
fn matching_an_old_target_under_a_new_precondition_still_parks_the_local_conflict() {
    let site = Site::new();
    let laptop = site.clone("laptop");
    let path = DocPath::config();
    let target = name("phone title");
    write(&laptop, &path, &target);
    let delayed = Probe::new(&site.remote, |c, _, after| {
        if !after && *c == Call::Put(path.clone()) {
            return Err(RemoteError::Transport("not delivered".into()));
        }
        Ok(())
    });
    assert!(sync(&laptop, &delayed, &options()).is_err());
    let agreed = name("new agreed title");
    write(&laptop, &path, &agreed);
    assert_eq!(sync(&laptop, &site.remote, &options()).unwrap().pushed, 1);

    let later = name("local title");
    write(&laptop, &path, &later);
    site.server
        .write(&path, &target, Expect::Hash(Hash::of(&agreed)), "phone")
        .unwrap();
    let report = sync(&laptop, &site.remote, &options()).unwrap();
    assert_eq!(report.parked.len(), 1);
    assert_eq!(site.server.config().unwrap().name, "phone title");
    let park = read_conflict(&laptop, &report.parked[0].id).unwrap();
    assert_eq!(park.local, later);
    assert_eq!(park.remote, target);
    let evidence = laptop
        .state_dir()
        .join("conflicts/unacknowledged")
        .join(path.as_str());
    for bytes in [target, later] {
        assert_eq!(
            fs::read(evidence.join(Hash::of(&bytes).to_string())).unwrap(),
            bytes
        );
    }
}

#[test]
fn definitive_write_refusals_leave_no_pending_attempt_after_a_reversion() {
    let site = Site::new();
    let path = DocPath::events(&ItemId::generate());
    let base = b"original\n";
    write(&site.server, &path, base);
    let laptop = site.clone("laptop");
    let head = site.server.head_seq();
    for (status_code, code) in [
        (400, proto::code::BAD_REQUEST),
        (401, proto::code::UNAUTHORIZED),
        (403, ""),
        (404, proto::code::NOT_FOUND),
        (413, proto::code::TOO_LARGE),
        (422, proto::code::INVALID),
        (428, proto::code::PRECONDITION_REQUIRED),
    ] {
        let before = SyncState::load(&laptop).unwrap();
        let request = if status_code == 428 {
            laptop.delete(&path, Expect::Any, "laptop").unwrap();
            Call::Delete(path.clone())
        } else {
            write(&laptop, &path, b"refused\xff");
            Call::Put(path.clone())
        };
        let working = laptop.read(&path).unwrap();
        let refused = Probe::new(&site.remote, |c, _, after| {
            if !after && *c == request {
                return Err(if status_code == 401 {
                    RemoteError::Unauthorized
                } else {
                    RemoteError::Rejected {
                        status: status_code,
                        code: code.into(),
                        message: "write refused".into(),
                    }
                });
            }
            Ok(())
        });
        let error = sync(&laptop, &refused, &options()).unwrap_err();
        if status_code == 401 {
            assert!(matches!(
                error,
                SyncError::Remote(RemoteError::Unauthorized)
            ));
        } else {
            assert!(
                matches!(error,SyncError::Remote(RemoteError::Rejected{status,code:reason,..}) if status==status_code && reason==code)
            );
        }
        assert_eq!(laptop.read(&path).unwrap(), working);
        assert_eq!(SyncState::load(&laptop).unwrap(), before);
        assert_eq!(
            read_base(&laptop, &path).unwrap().as_deref(),
            Some(base.as_slice())
        );
        write(&laptop, &path, base);
        assert!(status(&laptop).unwrap().pending.is_empty());
        let idle = sync(&laptop, &site.remote, &options()).unwrap();
        assert!(idle.pending.is_empty() && idle.actions.is_empty());
        assert_eq!(site.server.head_seq(), head);
    }
}

#[test]
fn refusing_a_retry_does_not_retire_an_earlier_unanswered_request() {
    for same_target in [false, true] {
        let site = Site::new();
        let path = DocPath::events(&ItemId::generate());
        let base = b"base\n";
        let first = b"first\xff";
        write(&site.server, &path, base);
        let laptop = site.clone("laptop");
        write(&laptop, &path, first);
        let unanswered = Probe::new(&site.remote, |c, _, after| {
            if !after && *c == Call::Put(path.clone()) {
                return Err(RemoteError::Transport("queued".into()));
            }
            Ok(())
        });
        assert!(sync(&laptop, &unanswered, &options()).is_err());
        if !same_target {
            write(&laptop, &path, b"second draft");
        }
        let refused = Probe::new(&site.remote, |c, _, after| {
            if !after && *c == Call::Put(path.clone()) {
                return Err(RemoteError::Unauthorized);
            }
            Ok(())
        });
        assert!(matches!(
            sync(&laptop, &refused, &options()),
            Err(SyncError::Remote(RemoteError::Unauthorized))
        ));
        write(&laptop, &path, base);
        let idle = sync(&laptop, &site.remote, &options()).unwrap();
        assert_eq!(idle.pending, std::slice::from_ref(&path));
        site.remote
            .put_doc(&path, first, Expect::Hash(Hash::of(base)))
            .unwrap();
        let done = sync(&laptop, &site.remote, &options()).unwrap();
        assert!(done.pending.is_empty());
        assert_eq!(done.pushed, 1);
        assert_eq!(bytes(&site.server, &path), base);
        assert_eq!(
            fs::read(
                laptop
                    .state_dir()
                    .join("conflicts/unacknowledged")
                    .join(path.as_str())
                    .join(Hash::of(first).to_string())
            )
            .unwrap(),
            first
        );
    }
}

#[test]
fn a_server_error_or_malformed_success_does_not_prove_write_refusal() {
    for malformed in [false, true] {
        let site = Site::new();
        let path = DocPath::events(&ItemId::generate());
        let base = b"base\n";
        write(&site.server, &path, base);
        let laptop = site.clone("laptop");
        write(&laptop, &path, b"accepted\n");
        let uncertain = Probe::new(&site.remote, |c, _, after| {
            if after && *c == Call::Put(path.clone()) {
                return Err(if malformed {
                    RemoteError::Protocol("invalid JSON response".into())
                } else {
                    RemoteError::Rejected {
                        status: 500,
                        code: proto::code::INTERNAL.into(),
                        message: "journal reply unavailable".into(),
                    }
                });
            }
            Ok(())
        });
        assert!(sync(&laptop, &uncertain, &options()).is_err());
        assert_eq!(bytes(&site.server, &path), b"accepted\n");
        write(&laptop, &path, base);
        assert_eq!(
            status(&laptop).unwrap().pending,
            std::slice::from_ref(&path)
        );
        let done = sync(&laptop, &site.remote, &options()).unwrap();
        assert_eq!(done.pushed, 1);
        assert!(done.pending.is_empty());
        assert_eq!(bytes(&site.server, &path), base);
    }
}

#[test]
fn repeated_unanswered_writes_bound_attempts_and_deduplicate_recovery_bytes() {
    let site = Site::new();
    let path = DocPath::events(&ItemId::generate());
    let base = b"original\xff";
    write(&site.server, &path, base);
    let laptop = site.clone("laptop");
    let unanswered = Probe::new(&site.remote, |c, _, after| {
        if *c == Call::Put(path.clone()) && !after {
            return Err(RemoteError::Transport("unanswered".into()));
        }
        Ok(())
    });
    for n in 0..limits::MAX_SYNC_ROUNDS + 2 {
        write(&laptop, &path, format!("different draft {n}").as_bytes());
        assert!(sync(&laptop, &unanswered, &options()).is_err());
    }
    write(&laptop, &path, base);
    let idle = sync(&laptop, &site.remote, &options()).unwrap();
    assert_eq!(idle.pending, std::slice::from_ref(&path));
    let records: serde_json::Value = serde_json::from_slice(
        &fs::read(laptop.state_dir().join("sync/unacknowledged.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        records[path.as_str()].as_array().unwrap().len(),
        limits::MAX_SYNC_ROUNDS as usize
    );
    let versions = laptop
        .state_dir()
        .join("conflicts/unacknowledged")
        .join(path.as_str());
    assert_eq!(
        tree(&versions),
        BTreeMap::from([(Hash::of(base).to_string(), base.to_vec())])
    );
    // This late arrival is outside the retained positions and indistinguishable from an
    // independent edit. Normal pull takes the server version; the reversion remains exact.
    site.remote
        .put_doc(&path, b"different draft 0", Expect::Hash(Hash::of(base)))
        .unwrap();
    let done = sync(&laptop, &site.remote, &options()).unwrap();
    assert_eq!(done.pushed, 0);
    assert_eq!(bytes(&laptop, &path), b"different draft 0");
    assert_eq!(
        fs::read(versions.join(Hash::of(base).to_string())).unwrap(),
        base
    );
}

#[test]
fn coalesced_revision_preserves_the_complete_unattributed_recreation() {
    let site = Site::new();
    let path = DocPath::events(&ItemId::generate());
    let base = b"\xff exact preimage without newline";
    write(&site.server, &path, base);
    let laptop = site.clone("laptop");
    laptop.delete(&path, Expect::Any, "laptop").unwrap();
    let failed = Probe::new(&site.remote, |call, _, after| {
        if *call == Call::Delete(path.clone()) && after {
            return Err(RemoteError::Transport("no reply".into()));
        }
        Ok(())
    });
    assert!(sync(&laptop, &failed, &options()).is_err());
    write(&laptop, &path, base);
    write(&site.server, &path, b"independent newer value\n");
    let done = sync(&laptop, &site.remote, &options()).unwrap();
    assert!(done.pending.is_empty());
    assert_eq!(done.pushed, 0);
    assert_eq!(bytes(&laptop, &path), b"independent newer value\n");
    let evidence = laptop
        .state_dir()
        .join("conflicts/unacknowledged")
        .join(path.as_str())
        .join(Hash::of(base).to_string());
    assert_eq!(fs::read(evidence).unwrap(), base);
}

#[test]
fn unsent_put_and_delete_retry_despite_transient_matching_get() {
    for delete in [false, true] {
        let site = Site::new();
        let path = DocPath::events(&ItemId::generate());
        let other = DocPath::events(&ItemId::generate());
        write(&site.server, &path, b"base\n");
        write(&site.server, &other, b"other base\n");
        let laptop = site.clone("laptop");
        let target = (!delete).then(|| b"\xffnew event\n".to_vec());
        let mutation = if let Some(bytes) = &target {
            write(&laptop, &path, bytes);
            Call::Put(path.clone())
        } else {
            laptop.delete(&path, Expect::Any, "laptop").unwrap();
            Call::Delete(path.clone())
        };
        let failed = Probe::new(&site.remote, |call, _, after| {
            if !after && call == &mutation {
                return Err(RemoteError::Transport("not sent".into()));
            }
            Ok(())
        });
        assert!(sync(&laptop, &failed, &options()).is_err());
        // A real matching hash or tombstone for a different path proves nothing about ours.
        if let Some(bytes) = &target {
            write(&site.server, &other, bytes);
        } else {
            site.server.delete(&other, Expect::Any, "phone").unwrap();
        }
        let head = site.server.head_seq();
        let before = tree(laptop.dir());
        let retry = Probe::new(&site.remote, |_, _, _| Ok(()));
        // GET can see a temporary replacement even though the durable feed has no such change.
        retry.doc_reads.replace(vec![target.clone()]);
        let dry = sync(
            &laptop,
            &retry,
            &SyncOptions {
                dry_run: true,
                ..options()
            },
        )
        .unwrap();
        assert_eq!(dry.pushed, 1);
        assert_eq!(tree(laptop.dir()), before);
        assert_eq!(site.server.head_seq(), head);
        retry.doc_reads.replace(vec![target.clone()]);
        assert_eq!(
            sync(&laptop, &retry, &options()).unwrap().actions,
            dry.actions
        );
        assert_eq!(site.server.read(&path).unwrap().map(|(b, _)| b), target);
        assert_eq!(read_base(&laptop, &path).unwrap(), target);
        assert!(
            sync(&laptop, &retry, &options())
                .unwrap()
                .actions
                .is_empty()
        );
    }
}

#[test]
fn accepted_delete_with_lost_reply_uses_paged_tombstone_and_keeps_later_edit() {
    for recreate in [false, true] {
        let site = Site::new();
        let path = DocPath::events(&ItemId::generate());
        let unrelated = DocPath::events(&ItemId::generate());
        write(&site.server, &path, b"base\n");
        let laptop = site.clone("laptop");
        laptop.delete(&path, Expect::Any, "laptop").unwrap();
        let failing = Probe::new(&site.remote, |call, _, after| {
            if call == &Call::Delete(path.clone()) {
                if after {
                    return Err(RemoteError::Transport("lost delete reply".into()));
                }
                write(&site.server, &unrelated, b"remote change\n");
            }
            Ok(())
        });
        assert!(sync(&laptop, &failing, &options()).is_err());
        assert!(site.server.read(&path).unwrap().is_none());
        if recreate {
            write(&laptop, &path, b"new local\xff\n");
        }
        let mut retry = Probe::new(&site.remote, |_, _, _| Ok(()));
        retry.limit = 1;
        let head = site.server.head_seq();
        let before = tree(laptop.dir());
        let mut incomplete = Probe::new(&site.remote, |call, _, _| {
            if *call == Call::Changes(head - 1) {
                return Err(RemoteError::Transport("lost tombstone page".into()));
            }
            Ok(())
        });
        incomplete.limit = 1;
        assert!(sync(&laptop, &incomplete, &options()).is_err());
        assert_eq!(tree(laptop.dir()), before);
        let dry = sync(
            &laptop,
            &retry,
            &SyncOptions {
                dry_run: true,
                ..options()
            },
        )
        .unwrap();
        assert_eq!(tree(laptop.dir()), before);
        assert_eq!(site.server.head_seq(), head);
        let done = sync(&laptop, &retry, &options()).unwrap();
        assert_eq!(done.actions, dry.actions);
        assert_eq!(done.pushed, usize::from(recreate));
        assert!(done.parked.is_empty());
        assert!(!retry.calls.borrow().contains(&Call::Delete(path.clone())));
        assert!(!retry.calls.borrow().contains(&Call::Get(path.clone())));
        assert_eq!(bytes(&laptop, &unrelated), b"remote change\n");
        if recreate {
            assert_eq!(bytes(&site.server, &path), b"new local\xff\n");
        }
        assert_eq!(docs(&site.server), docs(&laptop));
    }
}

#[test]
fn ambiguous_push_cannot_claim_a_matching_change_from_another_timeline() {
    for change_url in [false, true] {
        let mut site = Site::new();
        let destination = Site::new();
        let path = DocPath::config();
        let laptop = site.clone("laptop");
        let sent = name("first edit");
        let later = name("later edit");
        write(&laptop, &path, &sent);
        let fail = Probe::new(&site.remote, |call, _, after| {
            if !after && call == &Call::Put(path.clone()) {
                return Err(RemoteError::Transport("not sent".into()));
            }
            Ok(())
        });
        assert!(sync(&laptop, &fail, &options()).is_err());
        drop(fail);
        let cursor = status(&laptop).unwrap().last_seq;
        write(&laptop, &path, &later);
        let remote = if change_url {
            &destination
        } else {
            site.rebuild_server(|_| {});
            // A previous recovery detected the reset. Its marker survives even after the
            // rebuilt journal overtakes the position of the interrupted request.
            fs::write(laptop.state_dir().join("sync/rescan"), b"").unwrap();
            &site
        };
        for n in 0..cursor {
            write(&remote.server, &path, &name(&format!("new timeline {n}")));
        }
        write(&remote.server, &path, &sent);
        assert!(remote.server.head_seq() > cursor);
        let done = sync(&laptop, &remote.remote, &options()).unwrap();
        assert_eq!(done.parked.len(), 1);
        assert_eq!(
            read_conflict(&laptop, &done.parked[0].id).unwrap().local,
            later
        );
        assert_eq!(
            read_conflict(&laptop, &done.parked[0].id).unwrap().remote,
            sent
        );
        assert_eq!(laptop.config().unwrap().name, "first edit");
        assert_eq!(bytes(&laptop, &path), bytes(&remote.server, &path));
    }
}

#[test]
fn legacy_unscoped_push_replans_without_adopting_a_get() {
    let site = Site::new();
    let laptop = site.clone("laptop");
    let path = DocPath::config();
    let target = name("legacy draft");
    write(&laptop, &path, &target);
    let fail = Probe::new(&site.remote, |call, _, after| {
        if !after && call == &Call::Put(path.clone()) {
            return Err(RemoteError::Transport("not sent".into()));
        }
        Ok(())
    });
    assert!(sync(&laptop, &fail, &options()).is_err());
    let intent = laptop.state_dir().join("sync/inflight.json");
    let mut cp: serde_json::Value = serde_json::from_slice(&fs::read(&intent).unwrap()).unwrap();
    cp["step"] = "Push".into();
    fs::write(intent, serde_json::to_vec(&cp).unwrap()).unwrap();
    let retry = Probe::new(&site.remote, |_, _, _| Ok(()));
    retry.doc_reads.replace(vec![Some(target.clone())]);
    let done = sync(&laptop, &retry, &options()).unwrap();
    assert_eq!(done.pushed, 1);
    assert_eq!(bytes(&site.server, &path), target);
    assert_eq!(read_base(&laptop, &path).unwrap(), Some(target));
}

#[test]
fn push_adopts_sent_bytes_even_when_edit_and_disconnect_follow_commit() {
    for disconnect in [false, true] {
        let site = Site::new();
        let client = site.clone("client");
        let p = DocPath::config();
        write(&client, &p, &name("sent"));
        let new = DocPath::events(&ItemId::generate());
        let remote = Probe::new(&site.remote, |c, _, after| {
            if after && c == &Call::Put(p.clone()) {
                write(&client, &p, &name("edited during upload"));
                write(&client, &new, b"late event\n");
                if disconnect {
                    return Err(RemoteError::Transport("lost reply".into()));
                }
            }
            Ok(())
        });
        let report = sync(&client, &remote, &options());
        assert_eq!(report.is_err(), disconnect);
        assert_eq!(bytes(&site.server, &p), name("sent"));
        if !disconnect {
            assert_eq!(read_base(&client, &p).unwrap(), Some(name("sent")));
            let pending = status(&client).unwrap().pending;
            assert_eq!(report.unwrap().pending, pending);
            assert_eq!(pending, [new.clone(), p.clone()]);
        }
        let next = sync(&client, &site.remote, &options()).unwrap();
        assert!(next.parked.is_empty());
        assert_eq!(bytes(&site.server, &p), name("edited during upload"));
    }
}

#[derive(Debug, PartialEq)]
struct Outcome {
    docs: BTreeMap<DocPath, Vec<u8>>,
    conflicts: Vec<(DocPath, Vec<u8>, Vec<u8>)>,
}

fn interrupted_scenario(fail: Option<(usize, bool)>) -> (Vec<Call>, Outcome) {
    let site = Site::new();
    let (p, base) = note("b\na\na\n");
    write(&site.server, &p, &base);
    let client = site.clone("client");
    write(&client, &p, &note("L\na\na\n").1);
    write(&site.server, &p, &note("b\na\n").1);
    write(&client, &DocPath::config(), &name("local conflict"));
    write(&site.server, &DocPath::config(), &name("server conflict"));
    let events = DocPath::events(&p.item_id().unwrap());
    write(&client, &events, b"\xff\n");
    write(&site.server, &events, b"unknown\n");
    let wf = DocPath::workflow("simple").unwrap();
    client.delete(&wf, Expect::Any, "test").unwrap();
    let up = blob(&client, b"laptop blob");
    let down = blob(&site.server, b"phone blob");
    let probe = Probe::new(&site.remote, |_, n, after| {
        if fail == Some((n, after)) {
            Err(RemoteError::Transport("interrupted".into()))
        } else {
            Ok(())
        }
    });
    let first = sync(&client, &probe, &options());
    assert_eq!(first.is_err(), fail.is_some(), "{fail:?}: {first:?}");
    let calls = probe.calls.take();
    let reopened = Store::open(client.dir()).unwrap();
    sync(&reopened, &site.remote, &options()).unwrap();
    assert_eq!(docs(&reopened), docs(&site.server));
    assert!(reopened.has_blob(&down));
    assert!(site.server.has_blob(&up));
    assert_eq!(Item::parse(&bytes(&reopened, &p)).unwrap().body, "L\na\n");
    let conflicts = conflicts(&reopened)
        .unwrap()
        .into_iter()
        .map(|m| {
            let record = read_conflict(&reopened, &m.id).unwrap();
            (m.path, record.local, record.remote)
        })
        .collect::<Vec<_>>();
    assert_eq!(conflicts.len(), 1);
    (
        calls,
        Outcome {
            docs: docs(&reopened),
            conflicts,
        },
    )
}

#[test]
fn interrupt_every_call_and_lose_every_mutation_reply() {
    let (calls, baseline) = interrupted_scenario(None);
    for (i, c) in calls.iter().enumerate() {
        assert_eq!(
            interrupted_scenario(Some((i + 1, false))).1,
            baseline,
            "before {c:?}"
        );
        if matches!(c, Call::Put(_) | Call::Delete(_) | Call::PutBlob) {
            assert_eq!(
                interrupted_scenario(Some((i + 1, true))).1,
                baseline,
                "after {c:?}"
            );
        }
    }
    let mutations = calls
        .iter()
        .filter(|c| matches!(c, Call::PutBlob | Call::Delete(_) | Call::Put(_)))
        .collect::<Vec<_>>();
    assert_eq!(mutations[0], &Call::Put(DocPath::config()));
    assert_eq!(mutations[1], &Call::PutBlob);
    assert!(matches!(mutations[2],Call::Put(p) if p.blob_hash().is_some()));
    assert!(matches!(mutations[3],Call::Delete(p) if p.workflow_slug().is_some()));
    assert!(matches!(mutations[4],Call::Put(p) if p.kind()==noted_core::DocKind::Item));
    assert!(matches!(mutations[5],Call::Put(p) if p.kind()==noted_core::DocKind::Events));
}

#[test]
fn invalid_and_oversized_pulls_and_pushes_retain_bytes_base_and_cursor() {
    let site = Site::new();
    let (p, base) = note("base\n");
    write(&site.server, &p, &base);
    let client = site.clone("client");
    for downloading in [true, false] {
        for bad in [
            b"unreadable item".to_vec(),
            vec![b'x'; limits::MAX_DOC_BYTES as usize + 1],
        ] {
            let store = if downloading { &site.server } else { &client };
            fs::write(store.dir().join(p.as_str()), &bad).unwrap();
            store.reconcile().unwrap();
            let before = SyncState::load(&client).unwrap();
            let error = sync(&client, &site.remote, &options()).unwrap_err();
            assert!(error.to_string().contains(p.as_str()), "{error}");
            assert_eq!(fs::read(store.dir().join(p.as_str())).unwrap(), bad);
            assert_eq!(read_base(&client, &p).unwrap(), Some(base.clone()));
            assert_eq!(SyncState::load(&client).unwrap(), before);
            write(store, &p, &base);
            sync(&client, &site.remote, &options()).unwrap();
        }
    }
}

#[test]
fn lazy_then_eager_and_clone_failure_preserves_destination() {
    let site = Site::new();
    let client = site.clone("client");
    let h = blob(&site.server, b"new blob");
    sync(
        &client,
        &site.remote,
        &SyncOptions {
            blobs: BlobPolicy::Lazy,
            ..options()
        },
    )
    .unwrap();
    assert!(!client.has_blob(&h));
    assert!(client.blob_meta(&h).unwrap().is_some());
    sync(&client, &site.remote, &options()).unwrap();
    assert!(client.has_blob(&h));
    let probe = Probe::new(&site.remote, |c, _, _| {
        if matches!(c, Call::GetBlob) {
            Err(RemoteError::Transport("offline".into()))
        } else {
            Ok(())
        }
    });
    let dest = site.dir.path().join("new");
    fs::create_dir(&dest).unwrap();
    assert!(clone_store(&probe, &dest, "failed").is_err());
    assert!(tree(&dest).is_empty());
    fs::write(dest.join("mine"), b"preserve").unwrap();
    assert!(matches!(
        clone_store(&site.remote, &dest, "failed"),
        Err(SyncError::NotEmpty(_))
    ));
    assert_eq!(fs::read(dest.join("mine")).unwrap(), b"preserve");
    let absent = site.dir.path().join("absent");
    assert!(clone_store(&probe, &absent, "failed").is_err());
    assert!(!absent.exists());
    let result = clone_store(&site.remote, &absent, "retry").unwrap();
    assert_eq!(docs(&result), docs(&site.server));
}

#[test]
fn wrong_identity_writes_nothing_and_credentials_stay_private() {
    let site = Site::new();
    let other = Store::init(&site.dir.path().join("other"), "other").unwrap();
    let before = tree(other.dir());
    assert!(matches!(
        sync(&other, &site.remote, &options()),
        Err(SyncError::WrongStore { .. })
    ));
    assert_eq!(tree(other.dir()), before);
    let client = site.clone("client");
    let fake = "fake-token-for-unit-test";
    save_token(&client, Some(fake)).unwrap();
    assert_eq!(load_token(&client).unwrap().as_deref(), Some(fake));
    let remote = open_remote(&client).unwrap();
    assert!(!format!("{remote:?}").contains(fake));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(client.state_dir().join("credentials.toml"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }
    save_token(&client, None).unwrap();
    assert!(load_token(&client).unwrap().is_none());
    fs::write(
        client.state_dir().join("credentials.toml"),
        format!("token = {fake}"),
    )
    .unwrap();
    let err = open_remote(&client).unwrap_err();
    assert!(!format!("{err} {err:?}").contains(fake));
}

#[test]
fn repair_corrupt_blob_before_pushing_a_new_reference_to_agreed_metadata() {
    check_blob_repair(|raw| fs::write(raw, b"damaged").unwrap());
}

#[test]
fn repair_oversized_blob_before_pushing_a_new_reference_to_agreed_metadata() {
    check_blob_repair(|raw| {
        fs::OpenOptions::new()
            .write(true)
            .open(raw)
            .unwrap()
            .set_len(limits::MAX_BLOB_BYTES + 1)
            .unwrap();
    });
}

fn check_blob_repair(damage: impl FnOnce(&Path)) {
    let site = Site::new();
    let content = b"verified original";
    let h = blob(&site.server, content);
    let laptop = site.clone("laptop");
    let meta = DocPath::blob_meta(&h);
    let raw = site.server.dir().join(meta.as_str()).with_extension("");
    damage(&raw);
    let (path, bytes) = note("reference\n");
    let mut item = Item::parse(&bytes).unwrap();
    item.resources.push(noted_core::Resource {
        id: "res001".into(),
        url: "https://example.invalid/archive".into(),
        file: None,
        git: None,
        git_ref: None,
        git_pin: None,
        title: None,
        note: None,
        archive: Some(h),
        archived_at: Some(item.updated),
        extra: Default::default(),
    });
    write(&laptop, &path, &item.to_bytes());
    let report = sync(&laptop, &site.remote, &options()).unwrap();
    assert_eq!(report.pushed, 1);
    assert_eq!(fs::read(raw).unwrap(), content);
    assert_eq!(docs(&laptop), docs(&site.server));
}

#[test]
fn long_actor_page_over_a_megabyte_round_trips_over_http() {
    let site = Site::new();
    let since = site.server.head_seq();
    let actor = "device".repeat(400);
    // One batch avoids hundreds of flushes; each change is a distinct accepted path.
    use noted_core::store::{BatchAction, BatchDoc};
    let edits = (0..500)
        .map(|n| BatchDoc {
            path: DocPath::events(&ItemId::from_parts(0, n)),
            expected: None,
            action: BatchAction::Write(b"event\n".to_vec()),
        })
        .collect::<Vec<_>>();
    site.server.apply_batch(None, &edits, &actor).unwrap();
    let expected = site
        .server
        .changes_since(since, limits::MAX_CHANGE_PAGE)
        .unwrap();
    assert!(serde_json::to_vec(&expected).unwrap().len() as u64 > limits::MAX_DOC_BYTES);
    assert_eq!(
        site.remote.changes(since, limits::MAX_CHANGE_PAGE).unwrap(),
        expected
    );
}

#[test]
fn interrupted_state_replace_over_http_preserves_later_edit_and_single_park() {
    let site = Site::new();
    let (p, base) = note("b\na\na\n");
    write(&site.server, &p, &base);
    let client = site.clone("client");
    let mut local = Item::parse(&note("L\na\na\n").1).unwrap();
    local.title = "offline".into();
    let mut phone = Item::parse(&note("b\na\n").1).unwrap();
    phone.title = "online".into();
    write(&client, &p, &local.to_bytes());
    write(&site.server, &p, &phone.to_bytes());
    let state = client.state_dir().join("sync/state.json");
    let old = state.with_extension("before");
    let remote = Probe::new(&site.remote, |call, _, after| {
        if after && call == &Call::Get(p.clone()) {
            fs::rename(&state, &old).unwrap();
            fs::create_dir(&state).unwrap();
        }
        Ok(())
    });
    assert!(sync(&client, &remote, &options()).is_err());
    let mut installed = Item::parse(&bytes(&client, &p)).unwrap();
    assert_eq!(installed.body, "L\na\n");
    assert_eq!(installed.title, "online");
    assert_eq!(read_base(&client, &p).unwrap().unwrap(), phone.to_bytes());
    let parked = conflicts(&client).unwrap();
    assert_eq!(parked.len(), 1);
    installed.title = "later local edit".into();
    write(&client, &p, &installed.to_bytes());
    fs::remove_dir(&state).unwrap();
    fs::rename(&old, &state).unwrap();
    let reopened = Store::open(client.dir()).unwrap();
    sync(&reopened, &site.remote, &options()).unwrap();
    assert_eq!(conflicts(&reopened).unwrap(), parked);
    assert_eq!(bytes(&site.server, &p), installed.to_bytes());
    assert_eq!(docs(&reopened), docs(&site.server));
}

#[test]
fn two_sync_processes_share_one_base_and_park() {
    const CHILD: &str = "NOTED_TEST_WP42_CLIENT";
    if let Some(path) = std::env::var_os(CHILD) {
        let client = Store::open(Path::new(&path)).unwrap();
        sync(&client, &open_remote(&client).unwrap(), &options()).unwrap();
        return;
    }
    let site = Site::new();
    let client = site.clone("client");
    let p = DocPath::config();
    write(&client, &p, &name("offline"));
    write(&site.server, &p, &name("online"));
    let start = || {
        std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "two_sync_processes_share_one_base_and_park"])
            .stdout(std::process::Stdio::null())
            .env(CHILD, client.dir())
            .spawn()
            .unwrap()
    };
    let mut a = start();
    let mut b = start();
    assert!(a.wait().unwrap().success());
    assert!(b.wait().unwrap().success());
    let state = status(&client).unwrap();
    assert!(state.pending.is_empty());
    assert_eq!(state.parked.len(), 1);
    assert_eq!(
        read_conflict(&client, &state.parked[0].id).unwrap().local,
        name("offline")
    );
    assert_eq!(docs(&site.server), docs(&client));
}

#[test]
fn lazy_open_streams_only_the_blob_and_cached_open_works_offline() {
    let site = Site::new();
    let client = site.clone("lazy");
    let content = b"lazy archive body";
    let hash = blob(&site.server, content);
    sync(
        &client,
        &site.remote,
        &SyncOptions {
            blobs: BlobPolicy::Lazy,
            ..options()
        },
    )
    .unwrap();
    let before = tree(&client.state_dir().join("sync"));
    let docs_before = docs(&client);
    let seq = client.head_seq();
    let error_after_body = Probe::new(&site.remote, |c, _, after| {
        if after && matches!(c, Call::GetBlob) {
            return Err(RemoteError::Io(std::io::Error::other(
                "interrupted download",
            )));
        }
        Ok(())
    });
    assert!(fetch_blob(&client, &error_after_body, &hash).is_err());
    assert!(!client.has_blob(&hash));
    assert!(!fetch_blob(&client, &site.remote, &Hash::of(b"absent blob")).unwrap());
    assert!(fetch_blob(&client, &site.remote, &hash).unwrap());
    let offline = Probe::new(&site.remote, |_, _, _| {
        Err(RemoteError::Transport("offline".into()))
    });
    assert!(fetch_blob(&client, &offline, &hash).unwrap());
    assert!(offline.calls.borrow().is_empty());
    let mut bytes = Vec::new();
    client
        .open_blob(&hash)
        .unwrap()
        .unwrap()
        .read_to_end(&mut bytes)
        .unwrap();
    assert_eq!(bytes, content);
    assert_eq!(tree(&client.state_dir().join("sync")), before);
    assert_eq!(docs(&client), docs_before);
    assert_eq!(client.head_seq(), seq);
}

// --- repository resources (M12, D50; §4.2, §7.5) ---
//
// An item with `git`, `git_ref` and `git_pin` is a doc like any other: it travels as bytes, it
// asks for no blob and it merges as §7.3 says. Sync starts no `git` and reads no address.

const PIN: &str = "4f0b6a5e2d1c93a87b6e5d4c3b2a190807f6e5d4";

fn repository_block(git: &str, git_ref: Option<&str>, git_pin: Option<&str>) -> String {
    let mut block = format!("[[resources]]\nid = 'r4m7qa'\ngit = '{git}'\n");
    if let Some(git_ref) = git_ref {
        block.push_str(&format!("git_ref = '{git_ref}'\n"));
    }
    if let Some(git_pin) = git_pin {
        block.push_str(&format!("git_pin = '{git_pin}'\n"));
    }
    block.push_str("title = 'noted source'\n");
    block
}

// A note whose front matter ends with `resources`, saved through the op that writes a whole file.
fn note_with(store: &Store, title: &str, resources: &str) -> (ItemId, DocPath) {
    let (id, _) = ops::create_item(
        store,
        &Index::build(store).unwrap(),
        NewItem {
            kind: Kind::Note,
            title: title.into(),
            ..Default::default()
        },
        "laptop",
    )
    .unwrap();
    let (item, hash) = ops::load_item(store, &id).unwrap();
    let text = String::from_utf8(item.to_bytes()).unwrap();
    let edited = text.replacen("\n+++\n", &format!("\n{resources}+++\n"), 1);
    assert_ne!(text, edited);
    let item = Item::parse(edited.as_bytes()).unwrap();
    ops::save_edited_item(store, &id, &item.to_bytes(), hash, "laptop").unwrap();
    let path = DocPath::item(&id);
    (id, path)
}

fn edit_resource(store: &Store, id: &ItemId, change: impl FnOnce(&mut noted_core::Resource)) {
    let (mut item, hash) = ops::load_item(store, id).unwrap();
    change(&mut item.resources[0]);
    ops::save_edited_item(store, id, &item.to_bytes(), hash, "laptop").unwrap();
}

fn blob_calls(probe: &Probe<'_>) -> usize {
    probe
        .calls
        .borrow()
        .iter()
        .filter(|c| matches!(c, Call::HeadBlob | Call::GetBlob | Call::PutBlob))
        .count()
}

#[test]
fn a_repository_item_travels_as_one_document_and_asks_for_no_blob() {
    let site = Site::new();
    let laptop = site.clone("laptop");
    let phone = site.clone("phone");
    let (id, path) = note_with(
        &laptop,
        "Where the code lives",
        &repository_block("git@example.org:team/noted_rs.git", Some("main"), Some(PIN)),
    );
    assert_eq!(laptop.config().unwrap().schema, 3);
    assert_eq!(site.server.config().unwrap().schema, 1);

    let push = recorded(&site.remote);
    let report = sync(&laptop, &push, &options()).unwrap();
    assert!(report.pending.is_empty() && report.parked.is_empty());
    assert_eq!(bytes(&site.server, &path), bytes(&laptop, &path));
    assert_eq!(site.server.config().unwrap().schema, 3);
    {
        let calls = push.calls.borrow();
        let at = |wanted: Call| calls.iter().position(|c| *c == wanted).unwrap();
        assert!(at(Call::Put(DocPath::config())) < at(Call::Put(path.clone())));
        assert_eq!(
            calls
                .iter()
                .filter(|c| **c == Call::Put(path.clone()))
                .count(),
            1
        );
    }
    assert_eq!(blob_calls(&push), 0, "{:?}", push.calls.borrow());

    let pull = recorded(&site.remote);
    sync(&phone, &pull, &options()).unwrap();
    assert_eq!(bytes(&phone, &path), bytes(&laptop, &path));
    assert_eq!(phone.config().unwrap().schema, 3);
    assert_eq!(blob_calls(&pull), 0, "{:?}", pull.calls.borrow());
    let (item, _) = ops::load_item(&phone, &id).unwrap();
    let repository = item.resources[0].repository().unwrap();
    assert_eq!(repository.address, "git@example.org:team/noted_rs.git");
    assert_eq!(repository.git_ref, Some("main"));
    assert_eq!(repository.pin, Some(PIN));

    // Nothing is left to do, and an idle round asks for no blob either.
    let idle = recorded(&site.remote);
    let report = sync(&phone, &idle, &options()).unwrap();
    assert!(report.actions.is_empty() && report.pending.is_empty());
    assert_eq!(blob_calls(&idle), 0);
    assert_eq!(docs(&phone), docs(&site.server));
    assert_eq!(docs(&laptop), docs(&site.server));
}

#[test]
fn a_branch_and_a_title_changed_on_two_devices_merge_and_a_branch_on_both_parks_the_local_one() {
    let site = Site::new();
    let laptop = site.clone("laptop");
    let phone = site.clone("phone");
    let (id, path) = note_with(
        &laptop,
        "Where the code lives",
        &repository_block("git@example.org:team/noted_rs.git", Some("main"), None),
    );
    sync(&laptop, &site.remote, &options()).unwrap();
    sync(&phone, &site.remote, &options()).unwrap();
    assert_eq!(docs(&phone), docs(&laptop));

    // A new branch here, a new title there: one merge, no conflict, one `git` and both changes.
    edit_resource(&laptop, &id, |r| r.git_ref = Some("dev".into()));
    edit_resource(&phone, &id, |r| r.title = Some("Source".into()));
    sync(&laptop, &site.remote, &options()).unwrap();
    let probe = recorded(&site.remote);
    let report = sync(&phone, &probe, &options()).unwrap();
    assert_eq!((report.merged, report.parked.len()), (1, 0));
    assert_eq!(blob_calls(&probe), 0);
    sync(&laptop, &site.remote, &options()).unwrap();
    let (item, _) = ops::load_item(&site.server, &id).unwrap();
    let resource = &item.resources[0];
    assert_eq!(
        resource.git.as_deref(),
        Some("git@example.org:team/noted_rs.git")
    );
    assert_eq!(resource.git_ref.as_deref(), Some("dev"));
    assert_eq!(resource.title.as_deref(), Some("Source"));
    assert_eq!(docs(&laptop), docs(&site.server));
    assert_eq!(docs(&phone), docs(&site.server));

    // A branch moved on both devices: the triple is one value, the server's wins, the local
    // version is parked and names the key.
    edit_resource(&laptop, &id, |r| r.git_ref = Some("next".into()));
    edit_resource(&phone, &id, |r| r.git_ref = Some("stable".into()));
    sync(&laptop, &site.remote, &options()).unwrap();
    let report = sync(&phone, &site.remote, &options()).unwrap();
    assert_eq!(report.parked.len(), 1);
    assert_eq!(report.parked[0].path, path);
    let keys: Vec<_> = report.parked[0]
        .conflicts
        .iter()
        .map(|c| c.key.as_str())
        .collect();
    assert_eq!(keys, ["resources[r4m7qa].git"]);
    let (item, _) = ops::load_item(&phone, &id).unwrap();
    assert_eq!(item.resources[0].git_ref.as_deref(), Some("next"));
    assert_eq!(bytes(&phone, &path), bytes(&site.server, &path));
}

#[test]
fn an_address_that_fails_its_check_travels_byte_for_byte() {
    let site = Site::new();
    let laptop = site.clone("laptop");
    let phone = site.clone("phone");
    let hostile = [
        (
            "--upload-pack=touch /tmp/x",
            Some("--force"),
            Some("not-a-hash"),
        ),
        ("file:///etc/passwd", None, None),
        ("ext::sh -c x", Some("main"), None),
        ("-oProxyCommand=x", None, Some("ZZZZ")),
        ("", None, None),
    ];
    let mut written = Vec::new();
    for (n, (git, git_ref, git_pin)) in hostile.into_iter().enumerate() {
        let (id, path) = note_with(
            &laptop,
            &format!("Hostile {n}"),
            &repository_block(git, git_ref, git_pin),
        );
        let (item, _) = ops::load_item(&laptop, &id).unwrap();
        assert_eq!(item.resources[0].git.as_deref(), Some(git), "{git:?}");
        written.push((path, git, git_ref, git_pin));
    }
    let push = recorded(&site.remote);
    let report = sync(&laptop, &push, &options()).unwrap();
    assert!(report.pending.is_empty() && report.parked.is_empty());
    assert_eq!(blob_calls(&push), 0);
    let pull = recorded(&site.remote);
    sync(&phone, &pull, &options()).unwrap();
    assert_eq!(blob_calls(&pull), 0);
    for (path, git, git_ref, git_pin) in written {
        assert_eq!(bytes(&site.server, &path), bytes(&laptop, &path), "{git:?}");
        assert_eq!(bytes(&phone, &path), bytes(&laptop, &path), "{git:?}");
        let item = Item::parse(&bytes(&phone, &path)).unwrap();
        let resource = &item.resources[0];
        assert_eq!(resource.git.as_deref(), Some(git));
        assert_eq!(resource.git_ref.as_deref(), git_ref);
        assert_eq!(resource.git_pin.as_deref(), git_pin);
    }
    assert_eq!(docs(&phone), docs(&site.server));
}

#[test]
fn a_git_ref_beside_a_link_is_an_unknown_key_that_travels_and_raises_nothing() {
    let site = Site::new();
    let laptop = site.clone("laptop");
    let phone = site.clone("phone");
    let (id, path) = note_with(
        &laptop,
        "A link with a stray key",
        "[[resources]]\nid = 'r4m7qa'\nurl = 'https://example.org/'\ngit_ref = 'main'\ngit_pin = 'zz'\ntitle = 'site'\n",
    );
    assert_eq!(laptop.config().unwrap().schema, 1);
    let (item, _) = ops::load_item(&laptop, &id).unwrap();
    assert!(item.resources[0].git_ref.is_none() && !item.needs_schema_3());
    let source = bytes(&laptop, &path);
    let text = String::from_utf8(source.clone()).unwrap();
    assert!(text.contains("git_ref = \"main\"") && text.contains("git_pin = \"zz\""));

    let push = recorded(&site.remote);
    let report = sync(&laptop, &push, &options()).unwrap();
    assert!(report.pending.is_empty());
    assert_eq!(blob_calls(&push), 0);
    assert_eq!(bytes(&site.server, &path), source);
    sync(&phone, &site.remote, &options()).unwrap();
    assert_eq!(bytes(&phone, &path), source);
    assert_eq!(
        (
            site.server.config().unwrap().schema,
            laptop.config().unwrap().schema,
            phone.config().unwrap().schema
        ),
        (1, 1, 1)
    );
}
