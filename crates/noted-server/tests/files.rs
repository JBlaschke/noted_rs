//! `POST /items/{id}/files` through the public router: upload, refusals, names and types (WP-147).
//!
//! Bodies are built by hand as a browser would send them (`multipart/form-data`, the fields
//! before the file). The big ones are generated chunk by chunk and never held whole.
#[allow(dead_code)] // the shared browser has more helpers than this binary uses
#[path = "dashboard_forms/by_fixture.rs"]
mod by_fixture;

use axum::{
    body::{Body, Bytes},
    http::{Request, header},
    response::Response,
};
use by_fixture::{Browser, document};
use dom_query::{Document, Selection};
use futures_util::StreamExt;
use noted_core::{DocPath, Expect, Hash, Index, ItemId, Store, limits, ops};
use std::{
    collections::{BTreeMap, BTreeSet},
    convert::Infallible,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::sync::mpsc;
use tower::ServiceExt;

const BOUNDARY: &str = "fake-boundary-7MA4YWxkTrZu0gW";
const CHUNK: usize = 1 << 20;
/// Items of `store-basic` (schema 1) and of `store-v12` (schema 2).
const CHAPTER: &str = "01M9FFQXW3BXVFA0N05TY65W3N";
const SECOND: &str = "01M9SY6DNVZS8JAG15ZS5YMNRZ";
const THIRD: &str = "01M6DN6WYECRE402J5P3RY7C9J";
const OPERATIONS: &str = "01M8RQKRF80000000000000001";

fn text_part(name: &str, value: &str) -> Vec<u8> {
    format!("--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n")
        .into_bytes()
}

fn file_head(file_name: &str) -> Vec<u8> {
    format!(
        "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{file_name}\"\r\nContent-Type: application/octet-stream\r\n\r\n"
    )
    .into_bytes()
}

fn file_part(file_name: &str, data: &[u8]) -> Vec<u8> {
    [file_head(file_name).as_slice(), data, b"\r\n"].concat()
}

fn closing() -> Vec<u8> {
    format!("--{BOUNDARY}--\r\n").into_bytes()
}

/// The body of a form as the page lays it out: `csrf`, `hash`, `title`, `file`.
fn standard(csrf: &str, hash: &str, title: &str, name: &str, data: &[u8]) -> Vec<u8> {
    [
        text_part("csrf", csrf),
        text_part(&format!("revision-{hash}"), ""),
        text_part("hash", hash),
        text_part("title", title),
        file_part(name, data),
        closing(),
    ]
    .concat()
}

fn pdf() -> Vec<u8> {
    b"%PDF-1.7\n1 0 obj\n<< /Type /Catalog >>\nendobj\ntrailer\n<< /Root 1 0 R >>\n%%EOF\n".to_vec()
}

fn builder(item: &str) -> axum::http::request::Builder {
    Request::post(format!("/items/{item}/files"))
        .header("host", "localhost")
        .header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={BOUNDARY}"),
        )
}

async fn send(
    b: &Browser,
    request: axum::http::request::Builder,
    body: impl Into<Body>,
) -> Response {
    let request = request.body(body.into()).unwrap();
    tokio::time::timeout(Duration::from_secs(120), b.app.clone().oneshot(request))
        .await
        .expect("the request ended")
        .unwrap()
}

/// A request that a signed-in browser of the same site makes.
fn signed(b: &Browser, item: &str) -> axum::http::request::Builder {
    builder(item)
        .header("cookie", &b.cookie)
        .header("origin", "http://localhost")
}

fn value(sel: &Selection<'_>, name: &str) -> String {
    sel.attr(name).map(|v| v.to_string()).unwrap_or_default()
}

/// What the Attach form of an item page carries.
struct Shown {
    csrf: String,
    hash: String,
}

fn read_form(doc: &Document) -> Shown {
    let form = doc.select("form[data-upload]");
    assert_eq!(form.length(), 1, "one Attach form");
    Shown {
        csrf: value(&form.select("input[name=csrf]"), "value"),
        hash: value(&form.select("input[name=hash]"), "value"),
    }
}

async fn form_of(b: &Browser, item: &str) -> Shown {
    read_form(&b.get(&format!("/items/{item}")).await)
}

fn location(response: &Response) -> String {
    response.headers()[header::LOCATION]
        .to_str()
        .unwrap()
        .to_owned()
}

fn snapshot(root: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(dir: &Path, root: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let rel = path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            if rel == ".noted" {
                continue;
            }
            if path.is_dir() {
                walk(&path, root, out);
            } else {
                out.insert(rel, fs::read(&path).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

/// The paths that exist in one snapshot and not in the other, or that hold other bytes.
fn changed(
    before: &BTreeMap<String, Vec<u8>>,
    after: &BTreeMap<String, Vec<u8>>,
) -> BTreeSet<String> {
    before
        .keys()
        .chain(after.keys())
        .filter(|path| before.get(*path) != after.get(*path))
        .cloned()
        .collect()
}

fn temp_files(root: &Path) -> Vec<PathBuf> {
    fs::read_dir(root.join("blobs"))
        .map(|entries| {
            entries
                .map(|e| e.unwrap().path())
                .filter(|p| p.is_file())
                .collect()
        })
        .unwrap_or_default()
}

/// An abandoned upload is removed on a thread of its own: waits until it is gone.
async fn settled(root: &Path) {
    for _ in 0..100 {
        if temp_files(root).is_empty() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("a temporary file was left: {:?}", temp_files(root));
}

/// What `noted doctor` looks at, in the same order and with the same words.
fn problems(store: &Store) -> Vec<String> {
    store.reconcile().unwrap();
    let index = Index::build(store).unwrap();
    let mut out: Vec<String> = index
        .unreadable()
        .iter()
        .map(|u| format!("{}: {}", u.path, u.error))
        .collect();
    out.extend(index.lost().iter().map(|id| format!("{id}: lost")));
    for entry in index.entries() {
        let (item, _) = ops::load_item(store, &entry.id).unwrap();
        for p in item.validate() {
            out.push(format!("{}: {}: {}", entry.id, p.key, p.message));
        }
    }
    out.extend(
        store
            .inconsistent_docs()
            .unwrap()
            .iter()
            .map(|(path, _)| format!("{path} needs schema 2")),
    );
    out
}

fn blob_paths(hash: &Hash) -> [String; 2] {
    let meta = DocPath::blob_meta(hash).as_str().to_owned();
    [meta.trim_end_matches(".json").to_owned(), meta]
}

fn item_id(raw: &str) -> ItemId {
    raw.parse().unwrap()
}

fn assert_attach_open(doc: &Document) {
    assert!(
        doc.select("details.pop[open] form[data-upload]").exists(),
        "the Attach pop-over is open"
    );
    assert!(doc.select("form[data-upload][data-unsaved]").exists());
}

fn alert(doc: &Document) -> String {
    doc.select("form[data-upload] [role=alert]")
        .text()
        .to_string()
}

#[tokio::test]
async fn a_good_file_is_attached_and_shown_as_a_card() {
    let b = Browser::new("store-basic", true).await;
    let page = b.get(&format!("/items/{CHAPTER}")).await;
    let form = page.select("form[data-upload]");
    assert_eq!(form.length(), 1);
    assert_eq!(value(&form, "method"), "post");
    assert_eq!(value(&form, "enctype"), "multipart/form-data");
    assert_eq!(value(&form, "action"), format!("/items/{CHAPTER}/files"));
    let names: Vec<String> = form
        .select("input[name]")
        .iter()
        .map(|input| value(&input, "name"))
        .collect();
    // The hidden `revision-…` control is the page helper's: a browser posts it empty.
    let revision = format!("revision-{}", read_form(&page).hash);
    assert_eq!(names, ["csrf", revision.as_str(), "hash", "title", "file"]);
    assert!(form.select("input[type=hidden][name=csrf]").exists());
    assert!(form.select("input[type=hidden][name=hash]").exists());
    assert!(
        form.select("input[type=file][name=file][required]")
            .exists()
    );
    assert!(form.text().contains("Up to 64 MiB"));
    assert_eq!(
        value(&form.select("input[name=title]"), "placeholder"),
        "Name; empty: the file's name"
    );
    assert!(!page.select("details.pop[open] form[data-upload]").exists());

    let shown = read_form(&page);
    let dir = b.store.dir().to_path_buf();
    let before = snapshot(&dir);
    let bytes = pdf();
    let body = standard(&shown.csrf, &shown.hash, "", "Bericht für Q3.pdf", &bytes);
    let response = send(&b, signed(&b, CHAPTER), body).await;
    assert_eq!(response.status(), 303);
    let to = location(&response);
    let rid = to
        .strip_prefix(&format!("/items/{CHAPTER}#resource-"))
        .expect("the card")
        .to_owned();
    settled(&dir).await;

    let hash = Hash::of(&bytes);
    let [blob, description] = blob_paths(&hash);
    assert_eq!(fs::read(dir.join(&blob)).unwrap(), bytes);
    let meta = b.store.blob_meta(&hash).unwrap().unwrap();
    assert_eq!(meta.file_name.as_deref(), Some("Bericht für Q3.pdf"));
    assert_eq!(meta.media_type, "application/pdf");
    assert_eq!(meta.size, bytes.len() as u64);
    let (item, _) = ops::load_item(&b.store, &item_id(CHAPTER)).unwrap();
    let card = item.resources.last().unwrap();
    assert_eq!(card.id, rid);
    assert_eq!(card.file, Some(hash));
    assert_eq!(card.url, "");
    assert_eq!(card.title.as_deref(), Some("Bericht für Q3.pdf"));

    let after = snapshot(&dir);
    let expected: BTreeSet<String> = [
        blob,
        description,
        format!("items/{CHAPTER}.md"),
        "noted.toml".to_owned(),
    ]
    .into();
    assert_eq!(changed(&before, &after), expected);
    assert!(String::from_utf8_lossy(&after["noted.toml"]).contains("schema = 2"));

    let page = b.get(&format!("/items/{CHAPTER}")).await;
    let card = page.select(&format!("li[data-file=\"{hash}\"]"));
    assert_eq!(card.length(), 1);
    assert_eq!(value(&card, "id"), format!("resource-{rid}"));
    assert_eq!(card.select(".resource-kind").text().trim(), "File");
    assert_eq!(
        card.select(".resource-name").text().trim(),
        "Bericht für Q3.pdf"
    );
    assert_eq!(
        card.select(".resource-meta").text().trim(),
        format!("PDF · {} bytes", bytes.len())
    );
    let open = card.select(&format!("a[href=\"/blobs/{hash}\"]:not([download])"));
    assert_eq!(open.text().trim(), "Open");
    assert_eq!(value(&open, "target"), "_blank");
    assert!(value(&open, "rel").contains("noopener"));
    let download = card.select(&format!("a[href=\"/blobs/{hash}\"][download]"));
    assert_eq!(download.text().trim(), "Download");
    assert!(card.select("input[name=url]").is_empty());

    let served = b.request("GET", &format!("/blobs/{hash}"), "", 200).await;
    assert_eq!(served.headers()[header::CONTENT_TYPE], "application/pdf");
    assert_eq!(
        served.headers()[header::CONTENT_DISPOSITION],
        "inline; filename*=UTF-8''Bericht%20f%C3%BCr%20Q3.pdf"
    );
    assert_eq!(served.headers()[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    assert!(
        served.headers()[header::CONTENT_SECURITY_POLICY]
            .to_str()
            .unwrap()
            .starts_with("sandbox;")
    );
}

#[tokio::test]
async fn a_title_names_the_card_and_the_description_keeps_the_file_name() {
    let b = Browser::new("store-v12", true).await;
    let shown = form_of(&b, OPERATIONS).await;
    let bytes = b"Minutes of the meeting\n".to_vec();
    let body = standard(
        &shown.csrf,
        &shown.hash,
        "  Minutes, May  ",
        "minutes.txt",
        &bytes,
    );
    assert_eq!(send(&b, signed(&b, OPERATIONS), body).await.status(), 303);
    let hash = Hash::of(&bytes);
    let meta = b.store.blob_meta(&hash).unwrap().unwrap();
    assert_eq!(meta.file_name.as_deref(), Some("minutes.txt"));
    assert_eq!(meta.media_type, "text/plain");
    let page = b.get(&format!("/items/{OPERATIONS}")).await;
    let card = page.select(&format!("li[data-file=\"{hash}\"]"));
    assert_eq!(card.select(".resource-name").text().trim(), "Minutes, May");
    assert_eq!(
        card.select(".resource-meta").text().trim(),
        format!("Text · {} bytes", bytes.len())
    );
}

#[tokio::test]
async fn a_hostile_file_name_reaches_no_path_header_or_page() {
    let b = Browser::new("store-v12", true).await;
    let dir = b.store.dir().to_path_buf();
    let shown = form_of(&b, OPERATIONS).await;
    let before = snapshot(&dir);
    let elsewhere: Vec<&str> = ["../x", "../../x", "../../../x"]
        .into_iter()
        .filter(|outside| dir.join(outside).exists())
        .collect();
    let bytes = b"MZ not a program, only bytes\n".to_vec();
    let raw = "../../x\u{202e}fdp.exe";
    let body = standard(&shown.csrf, &shown.hash, "", raw, &bytes);
    let response = send(&b, signed(&b, OPERATIONS), body).await;
    assert_eq!(response.status(), 303);
    for (name, value) in response.headers() {
        let value = String::from_utf8_lossy(value.as_bytes());
        assert!(
            !value.contains("../") && !value.contains('\u{202e}') && !value.contains('\u{fffd}'),
            "{name}: {value}"
        );
    }
    settled(&dir).await;

    let hash = Hash::of(&bytes);
    let meta = b.store.blob_meta(&hash).unwrap().unwrap();
    assert_eq!(meta.file_name.as_deref(), Some("xfdp.exe"));
    assert_eq!(meta.media_type, "application/octet-stream");
    let [blob, description] = blob_paths(&hash);
    let expected: BTreeSet<String> = [blob, description, format!("items/{OPERATIONS}.md")].into();
    assert_eq!(changed(&before, &snapshot(&dir)), expected);
    for outside in ["../x", "../../x", "../../../x"] {
        assert_eq!(
            dir.join(outside).exists(),
            elsewhere.contains(&outside),
            "{outside}"
        );
    }

    let page = b.get(&format!("/items/{OPERATIONS}")).await;
    let html = page.html().to_string();
    assert!(!html.contains("../../x") && !html.contains('\u{202e}'));
    let card = page.select(&format!("li[data-file=\"{hash}\"]"));
    assert_eq!(card.select(".resource-name").text().trim(), "xfdp.exe");
    let served = b.request("GET", &format!("/blobs/{hash}"), "", 200).await;
    assert_eq!(
        served.headers()[header::CONTENT_DISPOSITION],
        "attachment; filename*=UTF-8''xfdp.exe"
    );
}

#[tokio::test]
async fn a_stale_hash_keeps_the_title_stores_the_bytes_and_a_retry_leaves_one_copy() {
    let b = Browser::new("store-basic", true).await;
    let dir = b.store.dir().to_path_buf();
    let id = item_id(CHAPTER);
    let shown = form_of(&b, CHAPTER).await;
    let (_, current) = ops::load_item(&b.store, &id).unwrap();
    ops::add_resource(
        &b.store,
        &id,
        ops::NewResource {
            url: "https://other.invalid/".into(),
            ..Default::default()
        },
        Expect::Hash(current),
        "other",
    )
    .unwrap();
    let (before_item, moved) = ops::load_item(&b.store, &id).unwrap();
    assert_ne!(moved.to_string(), shown.hash);

    let bytes = b"Meeting notes\nsecond line\n".to_vec();
    let body = standard(
        &shown.csrf,
        &shown.hash,
        "Keep this title",
        "notes.txt",
        &bytes,
    );
    let response = send(&b, signed(&b, CHAPTER), body).await;
    assert_eq!(response.status(), 409);
    let doc = document(response).await;
    assert_attach_open(&doc);
    assert!(
        alert(&doc).contains("choose the file again"),
        "{}",
        alert(&doc)
    );
    assert_eq!(
        value(&doc.select("form[data-upload] input[name=title]"), "value"),
        "Keep this title"
    );
    let retry = read_form(&doc);
    assert_eq!(retry.hash, moved.to_string());
    let (after_item, still) = ops::load_item(&b.store, &id).unwrap();
    assert_eq!(still, moved);
    assert_eq!(after_item.resources.len(), before_item.resources.len());

    let hash = Hash::of(&bytes);
    let [blob, description] = blob_paths(&hash);
    settled(&dir).await;
    assert_eq!(
        fs::read(dir.join(&blob)).unwrap(),
        bytes,
        "the bytes are stored"
    );
    assert!(dir.join(&description).exists());

    let body = standard(
        &retry.csrf,
        &retry.hash,
        "Keep this title",
        "notes.txt",
        &bytes,
    );
    assert_eq!(send(&b, signed(&b, CHAPTER), body).await.status(), 303);
    settled(&dir).await;
    let copies: Vec<_> = snapshot(&dir)
        .into_keys()
        .filter(|p| p.contains(&hash.to_string()))
        .collect();
    assert_eq!(copies.len(), 2, "one blob and one description: {copies:?}");
    assert!(temp_files(&dir).is_empty());
    let (item, _) = ops::load_item(&b.store, &id).unwrap();
    let card = item.resources.last().unwrap();
    assert_eq!(card.file, Some(hash));
    assert_eq!(card.title.as_deref(), Some("Keep this title"));
}

/// A body whose file part is `file_bytes` long (`None`: it never ends), made one chunk at a time.
fn generated(
    shown: &Shown,
    title: &str,
    file_bytes: Option<u64>,
    produced: Arc<AtomicU64>,
) -> Body {
    let head = [
        text_part("csrf", &shown.csrf),
        text_part("hash", &shown.hash),
        text_part("title", title),
        file_head("large.bin"),
    ]
    .concat();
    let tail = [b"\r\n".to_vec(), closing()].concat();
    let chunk = Bytes::from(vec![b'x'; CHUNK]);
    let mut left = file_bytes;
    let content = std::iter::from_fn(move || {
        let take = match &mut left {
            None => CHUNK,
            Some(0) => return None,
            Some(n) => {
                let take = (*n).min(CHUNK as u64) as usize;
                *n -= take as u64;
                take
            }
        };
        produced.fetch_add(take as u64, Ordering::SeqCst);
        Some(chunk.slice(..take))
    });
    let tail = file_bytes.map(|_| Bytes::from(tail));
    let all = std::iter::once(Bytes::from(head))
        .chain(content)
        .chain(tail);
    Body::from_stream(futures_util::stream::iter(all.map(Ok::<_, Infallible>)))
}

#[tokio::test]
async fn a_body_over_the_limit_is_413_leaves_nothing_and_the_next_request_works() {
    let b = Browser::new("store-v12", true).await;
    let dir = b.store.dir().to_path_buf();
    let shown = form_of(&b, OPERATIONS).await;
    let before = snapshot(&dir);
    let problems_before = problems(&b.store);
    for (label, bytes) in [
        ("one byte over", Some(limits::MAX_BLOB_BYTES + 1)),
        ("without an end", None),
    ] {
        let produced = Arc::new(AtomicU64::new(0));
        let body = generated(&shown, "Too big", bytes, produced.clone());
        let response = send(&b, signed(&b, OPERATIONS), body).await;
        assert_eq!(response.status(), 413, "{label}");
        let doc = document(response).await;
        assert_attach_open(&doc);
        assert!(
            alert(&doc).contains("larger than 64 MiB"),
            "{label}: {}",
            alert(&doc)
        );
        assert!(alert(&doc).contains("choose the file again"));
        assert_eq!(
            value(&doc.select("form[data-upload] input[name=title]"), "value"),
            "Too big"
        );
        let produced = produced.load(Ordering::SeqCst);
        assert!(produced > limits::MAX_BLOB_BYTES, "{label}: {produced}");
        assert!(
            produced <= limits::MAX_BLOB_BYTES + 3 * CHUNK as u64,
            "{label}: the server kept reading after the limit ({produced} bytes taken)"
        );
        settled(&dir).await;
        assert_eq!(
            changed(&before, &snapshot(&dir)),
            BTreeSet::new(),
            "{label}"
        );
        assert!(temp_files(&dir).is_empty());
        assert_eq!(problems(&b.store), problems_before);
    }
    // The route still takes a normal upload afterwards.
    let body = standard(
        &shown.csrf,
        &shown.hash,
        "",
        "after.txt",
        b"after the refusal\n",
    );
    assert_eq!(send(&b, signed(&b, OPERATIONS), body).await.status(), 303);
}

#[tokio::test]
async fn a_file_of_exactly_the_limit_is_accepted_and_the_form_limit_is_not_its_bound() {
    let b = Browser::new("store-v12", true).await;
    let dir = b.store.dir().to_path_buf();
    let shown = form_of(&b, OPERATIONS).await;
    let produced = Arc::new(AtomicU64::new(0));
    let body = generated(&shown, "", Some(limits::MAX_BLOB_BYTES), produced);
    let response = send(&b, signed(&b, OPERATIONS), body).await;
    assert_eq!(response.status(), 303);
    settled(&dir).await;
    let hash = {
        let (item, _) = ops::load_item(&b.store, &item_id(OPERATIONS)).unwrap();
        item.resources.last().unwrap().file.unwrap()
    };
    let [blob, _] = blob_paths(&hash);
    assert_eq!(
        fs::metadata(dir.join(blob)).unwrap().len(),
        limits::MAX_BLOB_BYTES
    );
    assert_eq!(
        b.store.blob_meta(&hash).unwrap().unwrap().size,
        limits::MAX_BLOB_BYTES
    );
    const { assert!(limits::MAX_BLOB_BYTES > limits::MAX_FORM_BYTES) };
}

#[tokio::test]
async fn no_file_and_an_empty_file_are_422_choose_a_file() {
    let b = Browser::new("store-v12", true).await;
    let dir = b.store.dir().to_path_buf();
    let shown = form_of(&b, OPERATIONS).await;
    let before = snapshot(&dir);
    let head = [
        text_part("csrf", &shown.csrf),
        text_part("hash", &shown.hash),
        text_part("title", "Typed title"),
    ]
    .concat();
    let bodies = [
        ("no file part", [head.clone(), closing()].concat()),
        (
            "an empty file",
            [head.clone(), file_part("empty.txt", b""), closing()].concat(),
        ),
        (
            "no file chosen (a browser sends an empty name)",
            [
                head.clone(),
                file_part("", b"bytes without a name"),
                closing(),
            ]
            .concat(),
        ),
        (
            "a blank name",
            [head.clone(), file_part("   ", b"bytes"), closing()].concat(),
        ),
    ];
    for (label, body) in bodies {
        let response = send(&b, signed(&b, OPERATIONS), body).await;
        assert_eq!(response.status(), 422, "{label}");
        let doc = document(response).await;
        assert_attach_open(&doc);
        assert_eq!(alert(&doc).trim(), "choose a file", "{label}");
        assert_eq!(
            value(&doc.select("form[data-upload] input[name=title]"), "value"),
            "Typed title"
        );
        settled(&dir).await;
        assert_eq!(
            changed(&before, &snapshot(&dir)),
            BTreeSet::new(),
            "{label}"
        );
    }
}

#[tokio::test]
async fn fields_come_before_the_file() {
    let b = Browser::new("store-v12", true).await;
    let dir = b.store.dir().to_path_buf();
    let shown = form_of(&b, OPERATIONS).await;
    let before = snapshot(&dir);
    let csrf = text_part("csrf", &shown.csrf);
    let hash = text_part("hash", &shown.hash);
    let file = file_part("late.txt", b"late bytes");
    let bodies = [
        (
            "file before hash",
            [csrf.clone(), file.clone(), hash.clone(), closing()].concat(),
        ),
        (
            "file first after csrf, no hash at all",
            [csrf.clone(), file.clone(), closing()].concat(),
        ),
        (
            "hash twice",
            [
                csrf.clone(),
                hash.clone(),
                hash.clone(),
                file.clone(),
                closing(),
            ]
            .concat(),
        ),
        (
            "a file part of another name",
            [
                csrf.clone(),
                hash.clone(),
                file_part("late.txt", b"bytes").replace_name("other"),
                closing(),
            ]
            .concat(),
        ),
        (
            "something after the file",
            [
                csrf.clone(),
                hash.clone(),
                file.clone(),
                text_part("title", "after"),
                closing(),
            ]
            .concat(),
        ),
    ];
    for (label, body) in bodies {
        let response = send(&b, signed(&b, OPERATIONS), body).await;
        assert_eq!(response.status(), 400, "{label}");
        settled(&dir).await;
        assert_eq!(
            changed(&before, &snapshot(&dir)),
            BTreeSet::new(),
            "{label}"
        );
    }
}

trait ReplaceName {
    fn replace_name(self, name: &str) -> Vec<u8>;
}

impl ReplaceName for Vec<u8> {
    /// Gives a `file` part another field name.
    fn replace_name(self, name: &str) -> Vec<u8> {
        String::from_utf8(self)
            .unwrap()
            .replace("name=\"file\"", &format!("name=\"{name}\""))
            .into_bytes()
    }
}

/// A body of which only the first bytes exist: anything that reads on waits for ever.
fn then_nothing(first: Vec<u8>) -> Body {
    let tail = futures_util::stream::pending::<Result<Bytes, Infallible>>();
    Body::from_stream(futures_util::stream::iter([Ok(Bytes::from(first))]).chain(tail))
}

async fn forbidden(
    b: &Browser,
    request: axum::http::request::Builder,
    first: Vec<u8>,
    label: &str,
) {
    let response = tokio::time::timeout(
        Duration::from_secs(10),
        b.app
            .clone()
            .oneshot(request.body(then_nothing(first)).unwrap()),
    )
    .await
    .unwrap_or_else(|_| panic!("{label}: the server waited for the rest of the body"))
    .unwrap();
    assert_eq!(response.status(), 403, "{label}");
}

#[tokio::test]
async fn a_missing_wrong_or_late_csrf_is_403_before_any_file_is_read() {
    let b = Browser::new("store-v12", true).await;
    let dir = b.store.dir().to_path_buf();
    let shown = form_of(&b, OPERATIONS).await;
    let before = snapshot(&dir);
    let hash = text_part("hash", &shown.hash);
    let file = file_head("forged.txt");
    let cases: Vec<(&str, Vec<u8>)> = vec![
        (
            "no csrf",
            [hash.clone(), file.clone(), b"bytes".to_vec()].concat(),
        ),
        (
            "wrong csrf",
            [text_part("csrf", "fake-wrong"), hash.clone(), file.clone()].concat(),
        ),
        (
            "csrf with one byte more",
            [
                text_part("csrf", &format!("{}x", shown.csrf)),
                hash.clone(),
                file.clone(),
            ]
            .concat(),
        ),
        (
            "empty csrf",
            [text_part("csrf", ""), hash.clone(), file.clone()].concat(),
        ),
        (
            "csrf after hash",
            [hash.clone(), text_part("csrf", &shown.csrf), file.clone()].concat(),
        ),
        (
            "csrf after the file",
            [
                hash.clone(),
                file.clone(),
                b"bytes\r\n".to_vec(),
                text_part("csrf", &shown.csrf),
            ]
            .concat(),
        ),
        (
            "an endless csrf",
            [
                text_part("csrf", &"0".repeat(100_000)),
                hash.clone(),
                file.clone(),
            ]
            .concat(),
        ),
    ];
    for (label, first) in cases {
        forbidden(&b, signed(&b, OPERATIONS), first, label).await;
    }
    let good_first = [text_part("csrf", &shown.csrf), hash.clone(), file.clone()].concat();
    let cross = |b: &Browser| builder(OPERATIONS).header("cookie", &b.cookie);
    forbidden(
        &b,
        cross(&b).header("origin", "http://elsewhere.test"),
        good_first.clone(),
        "cross-site Origin",
    )
    .await;
    forbidden(
        &b,
        cross(&b)
            .header("origin", "http://localhost")
            .header("sec-fetch-site", "cross-site"),
        good_first.clone(),
        "cross-site Sec-Fetch-Site",
    )
    .await;
    forbidden(
        &b,
        cross(&b),
        good_first.clone(),
        "no Origin and no Sec-Fetch-Site",
    )
    .await;
    assert!(!dir.join("blobs").exists(), "no temporary file was created");
    assert_eq!(changed(&before, &snapshot(&dir)), BTreeSet::new());
}

#[tokio::test]
async fn without_a_session_a_post_is_401_and_a_page_is_the_sign_in_redirect() {
    let b = Browser::new("store-v12", true).await;
    let dir = b.store.dir().to_path_buf();
    let shown = form_of(&b, OPERATIONS).await;
    let first = [
        text_part("csrf", &shown.csrf),
        text_part("hash", &shown.hash),
    ]
    .concat();
    for (label, cookie) in [
        ("no cookie", None),
        (
            "a cookie of no session",
            Some("noted_session=fake-expired-session"),
        ),
    ] {
        let mut request = builder(OPERATIONS).header("origin", "http://localhost");
        if let Some(cookie) = cookie {
            request = request.header("cookie", cookie);
        }
        let response = tokio::time::timeout(
            Duration::from_secs(10),
            b.app
                .clone()
                .oneshot(request.body(then_nothing(first.clone())).unwrap()),
        )
        .await
        .unwrap_or_else(|_| panic!("{label}: the body was read"))
        .unwrap();
        assert_eq!(response.status(), 401, "{label}");
    }
    let page = b
        .app
        .clone()
        .oneshot(
            Request::get(format!("/items/{OPERATIONS}"))
                .header("host", "localhost")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert!(page.status().is_redirection());
    assert!(location(&page).starts_with("/login?next="));
    // The route answers a POST only.
    let got = b
        .app
        .clone()
        .oneshot(
            Request::get(format!("/items/{OPERATIONS}/files"))
                .header("host", "localhost")
                .header("cookie", &b.cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(got.status(), 405);
    assert!(!dir.join("blobs").exists());
}

#[tokio::test]
async fn another_content_type_is_415() {
    let b = Browser::new("store-v12", true).await;
    let dir = b.store.dir().to_path_buf();
    let shown = form_of(&b, OPERATIONS).await;
    let urlencoded = format!("csrf={}&hash={}&title=x", shown.csrf, shown.hash);
    for content_type in [
        "application/x-www-form-urlencoded",
        "multipart/form-data",
        "multipart/form-data; boundary=",
        "text/plain",
        "application/json",
    ] {
        let request = Request::post(format!("/items/{OPERATIONS}/files"))
            .header("host", "localhost")
            .header("cookie", &b.cookie)
            .header("origin", "http://localhost")
            .header(header::CONTENT_TYPE, content_type);
        let response = send(&b, request, urlencoded.clone()).await;
        assert_eq!(response.status(), 415, "{content_type}");
    }
    assert!(!dir.join("blobs").exists());
}

#[tokio::test]
async fn a_body_that_ends_early_or_breaks_leaves_nothing_and_the_store_is_clean() {
    let b = Browser::new("store-v12", true).await;
    let dir = b.store.dir().to_path_buf();
    let shown = form_of(&b, OPERATIONS).await;
    let before = snapshot(&dir);
    let problems_before = problems(&b.store);
    let head = [
        text_part("csrf", &shown.csrf),
        text_part("hash", &shown.hash),
        text_part("title", "Cut off"),
        file_head("cut.txt"),
    ]
    .concat();
    let content = vec![b'c'; CHUNK];
    let ends: Vec<(&str, Vec<Vec<u8>>)> = vec![
        ("ends inside the file", vec![head.clone(), content.clone()]),
        (
            "ends after the file, before the closing boundary",
            vec![
                head.clone(),
                content.clone(),
                format!("\r\n--{BOUNDARY}").into_bytes(),
            ],
        ),
        (
            "ends after the file without any boundary",
            vec![head.clone(), content.clone(), b"\r\n".to_vec()],
        ),
        ("ends before the first line of the file", vec![head.clone()]),
    ];
    for (label, pieces) in ends {
        let body = Body::from_stream(futures_util::stream::iter(
            pieces
                .into_iter()
                .map(|p| Ok::<_, Infallible>(Bytes::from(p))),
        ));
        let response = send(&b, signed(&b, OPERATIONS), body).await;
        assert_eq!(response.status(), 400, "{label}");
        settled(&dir).await;
        assert_eq!(
            changed(&before, &snapshot(&dir)),
            BTreeSet::new(),
            "{label}"
        );
        assert_eq!(problems(&b.store), problems_before, "{label}");
    }
    let pieces: Vec<Result<Bytes, std::io::Error>> = vec![
        Ok(Bytes::from(head.clone())),
        Ok(Bytes::from(content.clone())),
        Err(std::io::Error::new(
            std::io::ErrorKind::ConnectionReset,
            "fake connection reset",
        )),
    ];
    let body = Body::from_stream(futures_util::stream::iter(pieces));
    let response = send(&b, signed(&b, OPERATIONS), body).await;
    assert!(response.status().is_client_error(), "{}", response.status());
    settled(&dir).await;
    assert_eq!(changed(&before, &snapshot(&dir)), BTreeSet::new());
    assert_eq!(problems(&b.store), problems_before);

    let body = standard(&shown.csrf, &shown.hash, "", "whole.txt", b"a whole body\n");
    assert_eq!(send(&b, signed(&b, OPERATIONS), body).await.status(), 303);
}

struct Held {
    tx: mpsc::Sender<Result<Bytes, Infallible>>,
    task: tokio::task::JoinHandle<Response>,
}

async fn hold(b: &Browser, item: &str, name: &str, fill: u8) -> Held {
    let shown = form_of(b, item).await;
    let (tx, rx) = mpsc::channel(4);
    let body = Body::from_stream(tokio_stream::wrappers::ReceiverStream::new(rx));
    let request = signed(b, item).body(body).unwrap();
    let app = b.app.clone();
    let task = tokio::spawn(async move { app.oneshot(request).await.unwrap() });
    let head = [
        text_part("csrf", &shown.csrf),
        text_part("hash", &shown.hash),
        text_part("title", "Held open"),
        file_head(name),
    ]
    .concat();
    tx.send(Ok(Bytes::from(head))).await.unwrap();
    tx.send(Ok(Bytes::from(vec![fill; CHUNK]))).await.unwrap();
    Held { tx, task }
}

async fn finish(held: Held, fill: u8) -> Response {
    let rest = [vec![fill; 1000], b"\r\n".to_vec(), closing()].concat();
    held.tx.send(Ok(Bytes::from(rest))).await.unwrap();
    drop(held.tx);
    tokio::time::timeout(Duration::from_secs(60), held.task)
        .await
        .expect("the held upload finished")
        .unwrap()
}

fn temp_sizes(root: &Path) -> Vec<u64> {
    temp_files(root)
        .iter()
        .map(|p| fs::metadata(p).map_or(0, |m| m.len()))
        .collect()
}

#[tokio::test]
async fn with_every_upload_slot_held_the_next_is_503_and_the_held_ones_finish() {
    assert_eq!(limits::MAX_BLOB_UPLOADS, 2, "the test holds two uploads");
    let b = Browser::new("store-basic", true).await;
    let dir = b.store.dir().to_path_buf();
    let first = hold(&b, CHAPTER, "first.bin", b'a').await;
    let second = hold(&b, SECOND, "second.bin", b'b').await;
    // The bytes go to disk as they arrive: both temporary files grow while the requests are open.
    let mut waited = 0;
    loop {
        let sizes = temp_sizes(&dir);
        if sizes.len() == 2 && sizes.iter().all(|s| *s >= (CHUNK / 2) as u64) {
            assert!(sizes.iter().all(|s| *s <= CHUNK as u64));
            break;
        }
        waited += 1;
        assert!(
            waited < 200,
            "the held uploads did not reach the disk: {sizes:?}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    let shown = form_of(&b, THIRD).await;
    let body = standard(
        &shown.csrf,
        &shown.hash,
        "Typed while busy",
        "third.txt",
        b"third\n",
    );
    let response = send(&b, signed(&b, THIRD), body).await;
    assert_eq!(response.status(), 503);
    let doc = document(response).await;
    assert_attach_open(&doc);
    assert!(alert(&doc).contains("busy, try again"), "{}", alert(&doc));
    assert_eq!(
        value(&doc.select("form[data-upload] input[name=title]"), "value"),
        "Typed while busy"
    );
    assert_eq!(temp_files(&dir).len(), 2, "the refused upload made no file");
    // Reading does not need a slot.
    b.get(&format!("/items/{THIRD}")).await;

    for (held, fill) in [(first, b'a'), (second, b'b')] {
        let response = finish(held, fill).await;
        assert_eq!(response.status(), 303);
    }
    settled(&dir).await;
    for (item, fill) in [(CHAPTER, b'a'), (SECOND, b'b')] {
        let (loaded, _) = ops::load_item(&b.store, &item_id(item)).unwrap();
        let card = loaded.resources.last().unwrap();
        let expected = Hash::of(&[vec![fill; CHUNK + 1000]].concat());
        assert_eq!(card.file, Some(expected));
        assert_eq!(card.title.as_deref(), Some("Held open"));
    }
    // The slots are free again.
    let shown = form_of(&b, THIRD).await;
    let body = standard(&shown.csrf, &shown.hash, "", "third.txt", b"third\n");
    assert_eq!(send(&b, signed(&b, THIRD), body).await.status(), 303);
}

/// What one frame of a generated body holds: the bound is checked against what the server asked for,
/// and the server may have taken one frame more than the bound before it could count it.
const FRAME: usize = 64 << 10;

/// A body of `lead`, then frames of one letter up to `total` bytes in all, made one frame at a time
/// from one shared buffer. `taken` counts every byte that the server asked of it.
fn flood(lead: Vec<u8>, total: u64, taken: Arc<AtomicU64>) -> Body {
    let frame = Bytes::from(vec![b'a'; FRAME]);
    let mut left = total.saturating_sub(lead.len() as u64);
    let mut lead = Some(Bytes::from(lead)).filter(|lead| !lead.is_empty());
    let frames = std::iter::from_fn(move || {
        if let Some(lead) = lead.take() {
            taken.fetch_add(lead.len() as u64, Ordering::SeqCst);
            return Some(lead);
        }
        if left == 0 {
            return None;
        }
        let take = left.min(FRAME as u64);
        left -= take;
        taken.fetch_add(take, Ordering::SeqCst);
        Some(frame.slice(..take as usize))
    });
    Body::from_stream(futures_util::stream::iter(frames.map(Ok::<_, Infallible>)))
}

/// Sends `lead` and then letters up to the size of the largest file: a body that never gives the
/// server a part to read. The request must be refused as soon as more than `MAX_FORM_BYTES` have
/// come without one, and the server must not read on, write anything or hold anything.
async fn flooded(b: &Browser, label: &str, lead: Vec<u8>) {
    let dir = b.store.dir().to_path_buf();
    let before = snapshot(&dir);
    let problems_before = problems(&b.store);
    let taken = Arc::new(AtomicU64::new(0));
    let body = flood(lead.clone(), limits::MAX_BLOB_BYTES, taken.clone());
    let response = send(b, signed(b, OPERATIONS), body).await;
    let taken = taken.load(Ordering::SeqCst);
    let allowed = limits::MAX_FORM_BYTES + FRAME as u64 + lead.len() as u64;
    assert!(
        taken <= allowed,
        "{label}: the server asked for {taken} bytes; the bound plus a frame is {allowed}"
    );
    assert!(
        taken > limits::MAX_FORM_BYTES,
        "{label}: refused after {taken} bytes, before the bound was passed"
    );
    assert_eq!(response.status(), 413, "{label}");
    let text = axum::body::to_bytes(response.into_body(), 4096)
        .await
        .unwrap();
    assert_eq!(&text[..], b"too much data before the next part", "{label}");
    settled(&dir).await;
    assert_eq!(
        changed(&before, &snapshot(&dir)),
        BTreeSet::new(),
        "{label}"
    );
    assert!(temp_files(&dir).is_empty(), "{label}");
    assert_eq!(problems(&b.store), problems_before, "{label}");
}

/// The head of a part that never ends its header block.
fn open_head(name_and_more: &str) -> Vec<u8> {
    format!("--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"{name_and_more}").into_bytes()
}

async fn then_a_normal_upload_works(b: &Browser, shown: &Shown) {
    let body = standard(
        &shown.csrf,
        &shown.hash,
        "",
        "next.txt",
        b"the next request\n",
    );
    assert_eq!(send(b, signed(b, OPERATIONS), body).await.status(), 303);
}

#[tokio::test]
async fn a_preamble_over_the_bound_is_413_when_the_bound_is_passed_not_when_the_body_ends() {
    let b = Browser::new("store-v12", true).await;
    let shown = form_of(&b, OPERATIONS).await;
    flooded(&b, "a preamble with no boundary", Vec::new()).await;
    flooded(
        &b,
        "a preamble that starts as text",
        b"This is a multipart message.\r\n".to_vec(),
    )
    .await;
    then_a_normal_upload_works(&b, &shown).await;
}

#[tokio::test]
async fn a_header_block_over_the_bound_in_the_first_part_is_413_when_the_bound_is_passed() {
    let b = Browser::new("store-v12", true).await;
    let shown = form_of(&b, OPERATIONS).await;
    flooded(
        &b,
        "a header line that does not end",
        [open_head("csrf\"\r\nX-Pad: ")].concat(),
    )
    .await;
    flooded(&b, "a name that does not end", [open_head("")].concat()).await;
    flooded(
        &b,
        "a preamble and then a header line that does not end",
        [b"preamble\r\n".to_vec(), open_head("csrf\"\r\nX-Pad: ")].concat(),
    )
    .await;
    then_a_normal_upload_works(&b, &shown).await;
}

#[tokio::test]
async fn a_header_block_over_the_bound_in_a_part_after_csrf_is_413_when_the_bound_is_passed() {
    let b = Browser::new("store-v12", true).await;
    let shown = form_of(&b, OPERATIONS).await;
    let csrf = text_part("csrf", &shown.csrf);
    let hash = text_part("hash", &shown.hash);
    flooded(
        &b,
        "the hash part: a header line that does not end",
        [csrf.clone(), open_head("hash\"\r\nX-Pad: ")].concat(),
    )
    .await;
    flooded(
        &b,
        "the title part: a name that does not end",
        [csrf.clone(), hash.clone(), open_head("")].concat(),
    )
    .await;
    flooded(
        &b,
        "the file part: a file name that does not end",
        [csrf.clone(), hash.clone(), open_head("file\"; filename=\"")].concat(),
    )
    .await;
    flooded(
        &b,
        "a part of another name: a header line that does not end",
        [
            csrf.clone(),
            hash.clone(),
            open_head("revision-x\"\r\nX-Pad: "),
        ]
        .concat(),
    )
    .await;
    then_a_normal_upload_works(&b, &shown).await;
}

/// A form whose preamble and header blocks are long: together 500 kB of what is neither a field nor
/// the file, which is under the bound with room for what the reader reads ahead.
fn padded_form(shown: &Shown, data: &[u8]) -> Vec<u8> {
    let pad = "a".repeat(100 << 10);
    let part = |name: &str, extra: &str, value: &[u8]| {
        [
            format!(
                "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"{name}\"{extra}\r\nX-Pad: {pad}\r\n\r\n"
            )
            .into_bytes(),
            value.to_vec(),
            b"\r\n".to_vec(),
        ]
        .concat()
    };
    [
        format!("{}\r\n", "p".repeat(200 << 10)).into_bytes(),
        text_part("csrf", &shown.csrf),
        part("hash", "", shown.hash.as_bytes()),
        part("title", "", b"Padded title"),
        part("file", "; filename=\"padded.bin\"", data),
        closing(),
    ]
    .concat()
}

/// The same bytes as frames of `size` bytes.
fn in_frames(bytes: Vec<u8>, size: usize) -> Body {
    let frames: Vec<_> = bytes
        .chunks(size)
        .map(|c| Ok::<_, Infallible>(Bytes::copy_from_slice(c)))
        .collect();
    Body::from_stream(futures_util::stream::iter(frames))
}

#[tokio::test]
async fn a_long_preamble_and_long_header_blocks_below_the_bound_are_accepted() {
    let b = Browser::new("store-v12", true).await;
    let dir = b.store.dir().to_path_buf();
    let data = vec![b'd'; 4 << 20];
    // The bound is on what comes between parts, not on a frame or on a file: the padded form is
    // sent as one frame and as frames of a thousand bytes, and a file longer than the bound
    // comes in one frame.
    for label in [
        "one frame",
        "frames of 1000 bytes",
        "a frame longer than the bound",
    ] {
        let shown = form_of(&b, OPERATIONS).await;
        let body = match label {
            "one frame" => Body::from(padded_form(&shown, &data)),
            "frames of 1000 bytes" => in_frames(padded_form(&shown, &data), 1000),
            _ => Body::from(standard(
                &shown.csrf,
                &shown.hash,
                "Plain",
                "plain.bin",
                &data,
            )),
        };
        let response = send(&b, signed(&b, OPERATIONS), body).await;
        assert_eq!(response.status(), 303, "{label}");
    }
    settled(&dir).await;
    let (item, _) = ops::load_item(&b.store, &item_id(OPERATIONS)).unwrap();
    let files: Vec<_> = item.resources.iter().filter_map(|r| r.file).collect();
    assert_eq!(
        files,
        vec![Hash::of(&data); 3],
        "the stored bytes are the sent ones"
    );
}

#[tokio::test]
async fn a_text_field_over_the_form_bound_is_a_bare_413_and_writes_nothing() {
    let b = Browser::new("store-v12", true).await;
    let dir = b.store.dir().to_path_buf();
    let shown = form_of(&b, OPERATIONS).await;
    let before = snapshot(&dir);
    let problems_before = problems(&b.store);
    let big = "t".repeat(limits::MAX_FORM_BYTES as usize + 1);
    let file = file_part("small.txt", b"small\n");
    let cases: Vec<(&str, Vec<u8>)> = vec![
        (
            "title",
            [
                text_part("csrf", &shown.csrf),
                text_part("hash", &shown.hash),
                text_part("title", &big),
                file.clone(),
                closing(),
            ]
            .concat(),
        ),
        (
            "hash",
            [
                text_part("csrf", &shown.csrf),
                text_part("hash", &big),
                file.clone(),
                closing(),
            ]
            .concat(),
        ),
        (
            "a part of another name",
            [
                text_part("csrf", &shown.csrf),
                text_part("hash", &shown.hash),
                text_part("note", &big),
                file.clone(),
                closing(),
            ]
            .concat(),
        ),
    ];
    for (label, body) in cases {
        let response = send(&b, signed(&b, OPERATIONS), body).await;
        assert_eq!(response.status(), 413, "{label}");
        let text = axum::body::to_bytes(response.into_body(), 4096)
            .await
            .unwrap();
        assert_eq!(
            &text[..],
            b"a field is too large",
            "{label}: a short text, not the page"
        );
        settled(&dir).await;
        assert_eq!(
            changed(&before, &snapshot(&dir)),
            BTreeSet::new(),
            "{label}"
        );
        assert_eq!(problems(&b.store), problems_before, "{label}");
    }
    then_a_normal_upload_works(&b, &shown).await;
}

#[tokio::test]
async fn every_other_post_route_keeps_its_1_mib_limit() {
    let b = Browser::new("store-v12", true).await;
    let shown = form_of(&b, OPERATIONS).await;
    let pad = "a".repeat(limits::MAX_FORM_BYTES as usize);
    let body = format!("csrf={}&pad={pad}", shown.csrf);
    let item = format!("/items/{OPERATIONS}");
    let routes = [
        "/login".to_owned(),
        "/logout".to_owned(),
        "/items".to_owned(),
        item.clone(),
        format!("{item}/advance"),
        format!("{item}/move"),
        format!("{item}/delete"),
        format!("{item}/resources"),
        format!("{item}/resources/ref001"),
        format!("{item}/resources/ref001/delete"),
        format!("{item}/resources/ref001/archive"),
        format!("{item}/resources/ref001/note"),
        format!("{item}/stages"),
        format!("{item}/stages/s20001"),
        format!("{item}/state"),
        format!("{item}/card"),
        format!("{item}/labels"),
        "/board/init".to_owned(),
        "/board/columns".to_owned(),
        "/labels".to_owned(),
        "/labels/fake".to_owned(),
        "/preview".to_owned(),
        "/workflows/fake".to_owned(),
        "/workflows/fake/stages".to_owned(),
        "/workflows/fake/preview".to_owned(),
    ];
    for path in routes {
        let request = Request::post(&path)
            .header("host", "localhost")
            .header("cookie", &b.cookie)
            .header("origin", "http://localhost")
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from(body.clone()))
            .unwrap();
        let response = b.app.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), 413, "{path}");
    }
}
