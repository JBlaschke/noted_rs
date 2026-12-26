//! File resources through the sync engine and the server (`docs/DESIGN.md` §4.7 "File
//! resources", §7.1; WP-146).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::path::Path;

use noted_core::ops::{self, NewItem, StoredFile};
use noted_core::{
    BlobMeta, DocPath, Expect, Hash, Index, Item, ItemId, Kind, Store, StoreError, Workflow, proto,
};
use noted_server::{RunningServer, ServeConfig};
use noted_sync::*;

const MARKER: &[u8] = include_bytes!("../../../tests/fixtures/store-basic/noted.toml");

fn options(actor: &str) -> SyncOptions {
    SyncOptions {
        dry_run: false,
        blobs: BlobPolicy::Eager,
        actor: actor.into(),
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

fn read_blob(s: &Store, hash: &Hash) -> Vec<u8> {
    let mut out = Vec::new();
    s.open_blob(hash)
        .unwrap()
        .expect("the bytes are in the store")
        .read_to_end(&mut out)
        .unwrap();
    out
}

fn raw_blob(s: &Store, hash: &Hash) -> std::path::PathBuf {
    s.dir()
        .join(DocPath::blob_meta(hash).as_str())
        .with_extension("")
}

// Bytes that are not text: a xorshift stream, which holds NUL bytes and is not UTF-8.
fn payload(len: usize) -> Vec<u8> {
    let mut state = 0x2545_f491_4f6c_dd1d_u64;
    let out: Vec<u8> = (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 24) as u8
        })
        .collect();
    assert!(out.contains(&0) && std::str::from_utf8(&out).is_err());
    out
}

fn new_note(store: &Store, title: &str) -> ItemId {
    ops::create_item(
        store,
        &Index::build(store).unwrap(),
        NewItem {
            kind: Kind::Note,
            title: title.into(),
            ..Default::default()
        },
        "test",
    )
    .unwrap()
    .0
}

// Imports a file of `content` into the store and attaches it to a new note.
fn attach(store: &Store, name: &str, content: &[u8]) -> (ItemId, StoredFile) {
    let outside = tempfile::tempdir().unwrap();
    let path = outside.path().join(name);
    fs::write(&path, content).unwrap();
    let id = new_note(store, "Report");
    let file = ops::import_file(store, &path).unwrap();
    let (_, hash) = ops::load_item(store, &id).unwrap();
    ops::attach_file(store, &id, &file, None, Expect::Hash(hash), "test").unwrap();
    (id, file)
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

struct Probe<'a> {
    http: &'a HttpRemote,
    calls: RefCell<Vec<Call>>,
}

impl<'a> Probe<'a> {
    fn new(http: &'a HttpRemote) -> Self {
        Self {
            http,
            calls: Default::default(),
        }
    }

    fn call<T>(
        &self,
        kind: Call,
        f: impl FnOnce() -> Result<T, RemoteError>,
    ) -> Result<T, RemoteError> {
        self.calls.borrow_mut().push(kind);
        f()
    }

    fn calls(&self) -> Vec<Call> {
        self.calls.borrow().clone()
    }
}

impl Remote for Probe<'_> {
    fn url(&self) -> &str {
        self.http.url()
    }
    fn info(&self) -> Result<proto::Info, RemoteError> {
        self.call(Call::Info, || self.http.info())
    }
    fn changes(&self, s: u64, l: usize) -> Result<proto::ChangePage, RemoteError> {
        self.call(Call::Changes(s), || self.http.changes(s, l))
    }
    fn get_doc(&self, p: &DocPath) -> Result<Option<(Vec<u8>, Hash)>, RemoteError> {
        self.call(Call::Get(p.clone()), || self.http.get_doc(p))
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

fn position(calls: &[Call], wanted: &Call) -> usize {
    calls
        .iter()
        .position(|c| c == wanted)
        .unwrap_or_else(|| panic!("{wanted:?} is not in {calls:?}"))
}

// A store that holds the file: its bytes, its description, the item and the marker agree
// with the original, and nothing is inconsistent.
fn assert_has_the_file(
    store: &Store,
    original: &Store,
    id: &ItemId,
    file: &StoredFile,
    content: &[u8],
) {
    let read = read_blob(store, &file.blob);
    assert_eq!(read.len(), content.len());
    assert!(read == content, "the downloaded bytes differ");
    assert_eq!(Hash::of(&read), file.blob, "the SHA-256 of what was stored");
    assert_eq!(
        store.blob_meta(&file.blob).unwrap(),
        original.blob_meta(&file.blob).unwrap()
    );
    let meta: BlobMeta = store.blob_meta(&file.blob).unwrap().unwrap();
    assert_eq!(
        (
            meta.size,
            meta.media_type.as_str(),
            meta.file_name.as_deref()
        ),
        (
            content.len() as u64,
            file.media_type.as_str(),
            Some(file.file_name.as_str())
        )
    );
    let path = DocPath::item(id);
    assert_eq!(bytes(store, &path), bytes(original, &path));
    let item = Item::parse(&bytes(store, &path)).unwrap();
    assert_eq!(item.resources.len(), 1);
    assert_eq!(item.resources[0].file, Some(file.blob));
    assert_eq!(item.resources[0].url, "");
    assert_eq!(store.config().unwrap().schema, 2);
    assert!(store.inconsistent_docs().unwrap().is_empty());
}

#[test]
fn a_file_round_trips_byte_for_byte_through_upload_sync_and_download() {
    let site = Site::new();
    let a = site.clone("a");
    let b = site.clone("b");
    let content = payload(3 << 20);
    let (id, file) = attach(&a, "payload.bin", &content);
    assert_eq!(file.blob, Hash::of(&content));
    assert_eq!(file.size, 3 << 20);
    assert_eq!(file.media_type, "application/octet-stream");
    assert_eq!(a.config().unwrap().schema, 2);

    let probe = Probe::new(&site.remote);
    let report = sync(&a, &probe, &options("laptop")).unwrap();
    assert!(report.pending.is_empty());
    let calls = probe.calls();
    let marker = DocPath::config();
    let put_marker = position(&calls, &Call::Put(marker));
    let head = position(&calls, &Call::HeadBlob);
    let put_bytes = position(&calls, &Call::PutBlob);
    let put_meta = position(&calls, &Call::Put(DocPath::blob_meta(&file.blob)));
    let put_item = position(&calls, &Call::Put(DocPath::item(&id)));
    assert!(
        put_marker < head && head + 1 == put_bytes && put_bytes < put_meta && put_meta < put_item,
        "the marker, then the bytes, then their description, then the item: {calls:?}"
    );
    assert_eq!(calls.iter().filter(|c| **c == Call::PutBlob).count(), 1);

    // The server holds the same bytes, description and item.
    assert_has_the_file(&site.server, &a, &id, &file, &content);

    // A second store that was cloned before the file existed downloads it with a sync.
    let probe = Probe::new(&site.remote);
    sync(&b, &probe, &options("phone")).unwrap();
    assert!(probe.calls().contains(&Call::GetBlob));
    assert_has_the_file(&b, &a, &id, &file, &content);
    assert_eq!(docs(&b), docs(&a));

    // A new clone gets the file too.
    let c = site.clone("c");
    assert_has_the_file(&c, &a, &id, &file, &content);
    assert_eq!(docs(&c), docs(&a));

    // Nothing is sent or fetched again.
    for store in [&a, &b, &c] {
        let probe = Probe::new(&site.remote);
        sync(store, &probe, &options("again")).unwrap();
        assert!(
            probe.calls().iter().all(|c| matches!(
                c,
                Call::Info | Call::Changes(_) | Call::Get(_) | Call::HeadBlob
            )),
            "{:?}",
            probe.calls()
        );
    }
}

#[test]
fn missing_bytes_everywhere_stop_the_whole_round_and_the_push_goes_through_once_they_are_back() {
    let site = Site::new();
    let a = site.clone("a");
    let content = payload(200 << 10);
    let (id, file) = attach(&a, "slides.bin", &content);
    let other = new_note(&a, "Written in the same round");
    let marker = DocPath::config();
    fs::remove_file(raw_blob(&a, &file.blob)).unwrap();
    assert!(!a.has_blob(&file.blob));
    let local = docs(&a);

    let probe = Probe::new(&site.remote);
    let error = sync(&a, &probe, &options("laptop")).unwrap_err();
    assert!(
        matches!(
            &error,
            SyncError::Store(StoreError::Invalid { path, reason })
                if *path == DocPath::item(&id) && reason == "blob bytes are missing"
        ),
        "{error:?}"
    );
    assert!(error.to_string().contains("blob bytes are missing"));
    // The whole round stops: no other document was sent, not even the unrelated one.
    let calls = probe.calls();
    assert!(
        calls
            .iter()
            .all(|c| !matches!(c, Call::Put(p) if *p != marker) && *c != Call::PutBlob),
        "{calls:?}"
    );
    for path in [
        DocPath::item(&id),
        DocPath::item(&other),
        DocPath::blob_meta(&file.blob),
    ] {
        assert!(site.server.read(&path).unwrap().is_none(), "{path}");
    }
    assert!(!site.server.has_blob(&file.blob));
    // Nothing was lost here: the item, the description and the other item are as they were.
    assert_eq!(docs(&a), local);
    assert!(a.blob_meta(&file.blob).unwrap().is_some());

    // The bytes come back (a copy of the file is imported again): the push goes through.
    assert_eq!(a.put_blob(&content).unwrap(), file.blob);
    let probe = Probe::new(&site.remote);
    let report = sync(&a, &probe, &options("laptop")).unwrap();
    assert!(report.pending.is_empty());
    assert!(probe.calls().contains(&Call::PutBlob));
    assert_has_the_file(&site.server, &a, &id, &file, &content);
    assert!(site.server.read(&DocPath::item(&other)).unwrap().is_some());
    assert_eq!(docs(&site.server), docs(&a));
}

#[test]
fn bytes_on_the_server_and_not_here_do_not_stop_the_push() {
    let site = Site::new();
    let a = site.clone("a");
    let b = site.clone("b");
    let content = payload(100 << 10);
    let (id, file) = attach(&a, "notes.bin", &content);
    fs::remove_file(raw_blob(&a, &file.blob)).unwrap();
    assert_eq!(site.server.put_blob(&content).unwrap(), file.blob);
    assert!(site.server.blob_meta(&file.blob).unwrap().is_none());

    let probe = Probe::new(&site.remote);
    let report = sync(&a, &probe, &options("laptop")).unwrap();
    assert!(report.pending.is_empty());
    let calls = probe.calls();
    assert!(calls.contains(&Call::HeadBlob));
    assert!(!calls.contains(&Call::PutBlob), "{calls:?}");
    assert!(calls.contains(&Call::Put(DocPath::blob_meta(&file.blob))));
    assert!(calls.contains(&Call::Put(DocPath::item(&id))));
    assert_eq!(
        bytes(&site.server, &DocPath::item(&id)),
        bytes(&a, &DocPath::item(&id))
    );
    assert_eq!(
        site.server.blob_meta(&file.blob).unwrap(),
        a.blob_meta(&file.blob).unwrap()
    );
    assert_eq!(read_blob(&site.server, &file.blob), content);

    // Another device downloads the bytes from the server.
    sync(&b, &site.remote, &options("phone")).unwrap();
    assert_has_the_file(&b, &site.server, &id, &file, &content);
}

fn file_item(site: &Site) -> (ItemId, StoredFile, Vec<u8>, Vec<u8>) {
    // A scratch device builds the item that the server will be offered.
    let scratch = site.clone("scratch");
    let (id, file) = attach(&scratch, "a.bin", &payload(4096));
    (
        id,
        file,
        bytes(&scratch, &DocPath::item(&id)),
        bytes(&scratch, &DocPath::config()),
    )
}

fn assert_inconsistent(error: SyncError, path: &DocPath, on_server: bool) {
    assert!(
        matches!(&error, SyncError::Inconsistent { path: p, needs: 2, server } if p == path && *server == on_server),
        "{error:?}"
    );
    assert!(error.to_string().contains("noted doctor --fix"));
}

#[test]
fn a_server_refuses_a_file_item_under_a_schema_one_marker_and_takes_it_after_the_marker() {
    let site = Site::new();
    let (id, _, item, marker_two) = file_item(&site);
    let path = DocPath::item(&id);
    let before = docs(&site.server);
    assert_eq!(site.server.config().unwrap().schema, 1);

    let error = site
        .remote
        .put_doc(&path, &item, Expect::Absent)
        .unwrap_err();
    assert!(
        matches!(&error, RemoteError::Rejected { status: 422, code, .. } if code == "needs_schema"),
        "{error:?}"
    );
    assert_eq!(docs(&site.server), before);
    assert_eq!(site.server.config().unwrap().schema, 1);

    // The same bytes are taken once the marker is schema 2, which is the order of a push.
    let current = Hash::of(&bytes(&site.server, &DocPath::config()));
    site.remote
        .put_doc(&DocPath::config(), &marker_two, Expect::Hash(current))
        .unwrap();
    site.remote.put_doc(&path, &item, Expect::Absent).unwrap();
    assert_eq!(bytes(&site.server, &path), item);
    assert_eq!(site.server.config().unwrap().schema, 2);
}

#[test]
fn a_file_item_that_the_server_holds_under_a_schema_one_marker_is_refused_by_sync_and_clone() {
    let site = Site::new();
    let laptop = site.clone("laptop");
    let (id, _, item, _) = file_item(&site);
    let path = DocPath::item(&id);
    // The server was edited by hand: the item is there, `noted.toml` still says schema 1.
    let file = site.server.dir().join(path.as_str());
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, &item).unwrap();
    site.server.reconcile().unwrap();
    assert_eq!(site.server.config().unwrap().schema, 1);

    let before = tree(laptop.dir());
    for dry_run in [true, false] {
        let probe = Probe::new(&site.remote);
        let error = sync(
            &laptop,
            &probe,
            &SyncOptions {
                dry_run,
                ..options("laptop")
            },
        )
        .unwrap_err();
        assert_inconsistent(error, &path, true);
        assert_eq!(tree(laptop.dir()), before, "dry run: {dry_run}");
        assert_eq!(laptop.config().unwrap().schema, 1);
    }

    let target = site.dir.path().join("second");
    let error = clone_store(&site.remote, &target, "second").unwrap_err();
    assert!(
        matches!(
            &error,
            SyncError::Inconsistent { path: p, needs: 2, server: true }
                | SyncError::Store(StoreError::NeedsSchema { path: p, needs: 2, states: 1 })
                if *p == path
        ),
        "{error:?}"
    );
    assert!(
        !target.exists() || fs::read_dir(&target).unwrap().next().is_none(),
        "a failed clone leaves no store"
    );
}

#[test]
fn a_local_file_item_under_a_schema_one_marker_is_not_pushed() {
    let site = Site::new();
    let a = site.clone("a");
    let (id, _) = attach(&a, "a.bin", &payload(4096));
    let path = DocPath::item(&id);
    // A hand edit or a v1.1 process puts the marker back.
    fs::write(a.dir().join("noted.toml"), MARKER).unwrap();
    let before = tree(a.dir());
    let server_before = docs(&site.server);

    for dry_run in [true, false] {
        let probe = Probe::new(&site.remote);
        let error = sync(
            &a,
            &probe,
            &SyncOptions {
                dry_run,
                ..options("laptop")
            },
        )
        .unwrap_err();
        assert_inconsistent(error, &path, false);
        assert_eq!(probe.calls(), [Call::Info], "dry run: {dry_run}");
        assert_eq!(tree(a.dir()), before);
        assert_eq!(docs(&site.server), server_before);
    }
}

#[test]
fn a_link_turned_into_a_file_against_a_url_edit_parks_the_local_bytes_and_keeps_both_copies() {
    let site = Site::new();
    let id = new_note(&site.server, "Links");
    let path = DocPath::item(&id);
    let (rid, _) = ops::add_resource(
        &site.server,
        &id,
        ops::NewResource {
            url: "https://example.org/a".into(),
            title: Some("link".into()),
            note: None,
        },
        Expect::Hash(ops::load_item(&site.server, &id).unwrap().1),
        "test",
    )
    .unwrap();
    let a = site.clone("a");
    let b = site.clone("b");
    let seen = |s: &Store| Expect::Hash(ops::load_item(s, &id).unwrap().1);

    // The phone edits the address and syncs first.
    ops::edit_resource(
        &b,
        &id,
        &rid,
        ops::ResourcePatch {
            url: Some("https://example.org/a2".into()),
            title: None,
        },
        seen(&b),
        "phone",
    )
    .unwrap();
    sync(&b, &site.remote, &options("phone")).unwrap();
    let remote = bytes(&site.server, &path);

    // The laptop turns the link into a file by editing the whole document.
    let outside = tempfile::tempdir().unwrap();
    let source = outside.path().join("slides.bin");
    fs::write(&source, payload(8192)).unwrap();
    let file = ops::import_file(&a, &source).unwrap();
    let (mut item, hash) = ops::load_item(&a, &id).unwrap();
    item.resources[0].url = String::new();
    item.resources[0].file = Some(file.blob);
    ops::save_edited_item(&a, &id, &item.to_bytes(), hash, "laptop").unwrap();
    // The save stamps `updated`: the stored bytes are the local copy from here on.
    let local = bytes(&a, &path);
    assert_eq!(
        Item::parse(&local).unwrap().resources[0].file,
        Some(file.blob)
    );

    let report = sync(&a, &site.remote, &options("laptop")).unwrap();
    assert_eq!(report.parked.len(), 1);
    // The server's copy is the one in the store ...
    assert_eq!(bytes(&a, &path), remote);
    assert_eq!(bytes(&site.server, &path), remote);
    // ... and the local copy, with its file, is parked whole.
    let record = read_conflict(&a, &report.parked[0].id).unwrap();
    assert_eq!(record.local, local);
    assert_eq!(record.remote, remote);
    assert_eq!(record.meta.conflicts.len(), 1);
    assert_eq!(record.meta.conflicts[0].key, "*");
    let parked = Item::parse(&record.local).unwrap();
    assert_eq!(parked.resources[0].file, Some(file.blob));
    assert_eq!(parked.resources[0].url, "");
    assert_eq!(
        Item::parse(&remote).unwrap().resources[0].url,
        "https://example.org/a2"
    );
    assert!(a.blob_meta(&file.blob).unwrap().is_some());
    assert_eq!(read_blob(&a, &file.blob), payload(8192));

    // Restoring the parked copy puts the file back and the next sync sends it with its bytes.
    restore_conflict(&a, &report.parked[0].id, "laptop").unwrap();
    assert_eq!(bytes(&a, &path), local);
    sync(&a, &site.remote, &options("laptop")).unwrap();
    assert_eq!(bytes(&site.server, &path), local);
    assert_eq!(read_blob(&site.server, &file.blob), payload(8192));
}
