//! Serve archived blobs through the public dashboard router.

use std::{fs, path::Path};

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Method, Request, StatusCode, header, request::Builder},
    response::Response,
};
use noted_core::{BlobMeta, DocPath, Expect, Hash, Store, limits};
use noted_server::{AppState, ServeConfig, ServerConfig, auth, config::UserEntry, router};
use tower::ServiceExt;

const ARCHIVE: &str = "4c3a0d1273d48bc09510b822cd326ac1a29604d65beb72f5d29b1b8727f62a78";
/// What `description()`'s hostile file name becomes after cleaning and percent-encoding.
const CLEANED: &str = "untrusted%22.html%20X-Injected%3A%20yes";
const ARCHIVE_POLICY: &str = "sandbox; default-src 'none'; form-action 'none'; img-src data:; font-src data:; media-src data:; style-src 'unsafe-inline' data:";

#[tokio::test]
async fn cancelled_lazy_get_releases_session_lock_during_transfer() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::init(dir.path(), "fixture").unwrap();
    let hash = Hash::of(b"waiting");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    fs::write(
        store.state_dir().join("local.toml"),
        format!("device='test'\n[remote]\nurl='http://{addr}'\nblobs='lazy'\n"),
    )
    .unwrap();
    store
        .write(
            &DocPath::blob_meta(&hash),
            &description(hash, 7, "text/plain").to_bytes(),
            Expect::Absent,
            "fixture",
        )
        .unwrap();
    let router = app(store.clone(), vec![]);
    let request = tokio::spawn(async move { send(&router, blob_request(Method::GET, hash)).await });
    let (socket, _) = tokio::time::timeout(std::time::Duration::from_secs(5), listener.accept())
        .await
        .unwrap()
        .unwrap();
    request.abort();
    assert!(request.await.unwrap_err().is_cancelled());
    let _replacement = app(store, vec![]);
    drop(socket);
}

fn copy_fixture(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let dest = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_fixture(&entry.path(), &dest);
        } else {
            fs::copy(entry.path(), dest).unwrap();
        }
    }
}

fn app(store: Store, users: Vec<UserEntry>) -> Router {
    router(
        AppState::new(&ServeConfig {
            store,
            bind: "127.0.0.1:0".into(),
            config: ServerConfig {
                users,
                ..ServerConfig::default()
            },
            allow_hosts: vec![],
            open_browser: false,
        })
        .unwrap(),
    )
}

fn blob_request(method: Method, hash: impl std::fmt::Display) -> Builder {
    Request::builder()
        .method(method)
        .uri(format!("/blobs/{hash}"))
        .header(header::HOST, "localhost")
}

async fn send(app: &Router, request: Builder) -> Response {
    let response = app
        .clone()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(
        response.headers()[header::X_CONTENT_TYPE_OPTIONS],
        "nosniff"
    );
    response
}

async fn bytes(response: Response) -> axum::body::Bytes {
    to_bytes(response.into_body(), limits::MAX_BLOB_BYTES as usize)
        .await
        .unwrap()
}

fn description(hash: Hash, size: usize, media_type: &str) -> BlobMeta {
    BlobMeta {
        schema: 1,
        sha256: hash,
        size: size as u64,
        media_type: media_type.into(),
        file_name: Some("../untrusted\".html\r\nX-Injected: yes".into()),
    }
}

#[tokio::test]
async fn archived_fixture_requires_session_and_serves_html_inline() {
    let dir = tempfile::tempdir().unwrap();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/store-basic");
    copy_fixture(&fixture, dir.path());
    let expected = fs::read(dir.path().join("blobs/4c").join(ARCHIVE)).unwrap();
    let app = app(
        Store::open(dir.path()).unwrap(),
        vec![UserEntry {
            name: "fixture".into(),
            password_hash: auth::hash_password("fake-fixture-password").unwrap(),
        }],
    );
    let denied = send(&app, blob_request(Method::GET, ARCHIVE)).await;
    assert_eq!(denied.status(), StatusCode::SEE_OTHER);
    assert!(
        denied.headers()[header::LOCATION]
            .to_str()
            .unwrap()
            .starts_with("/login?next=")
    );

    let signed_in = app
        .clone()
        .oneshot(
            Request::post("/login")
                .header(header::HOST, "localhost")
                .header("sec-fetch-site", "same-origin")
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from("name=fixture&password=fake-fixture-password"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(signed_in.status(), StatusCode::SEE_OTHER);
    let cookie = signed_in.headers()[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap();
    let response = send(
        &app,
        blob_request(Method::GET, ARCHIVE).header(header::COOKIE, cookie),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()[header::CONTENT_SECURITY_POLICY],
        ARCHIVE_POLICY
    );
    assert_eq!(response.headers()[header::CONTENT_TYPE], "text/html");
    assert_eq!(
        response.headers()[header::CONTENT_LENGTH],
        expected.len().to_string()
    );
    assert_eq!(
        response.headers()[header::CONTENT_DISPOSITION],
        "inline; filename*=UTF-8''sacctmgr.html"
    );
    assert_eq!(bytes(response).await, expected);
}

#[tokio::test]
async fn inline_types_and_download_fallbacks() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::init(dir.path(), "fixture").unwrap();
    let app = app(store.clone(), vec![]);
    for (media_type, content_type, inline) in [
        (Some("IMAGE/png"), "IMAGE/png", true),
        (Some("image/jpeg"), "image/jpeg", true),
        (Some("image/gif"), "image/gif", true),
        (Some("image/webp"), "image/webp", true),
        (Some("application/pdf"), "application/pdf", true),
        (Some("text/plain"), "text/plain", true),
        (Some("text/html"), "text/html", true),
        (Some("image/svg+xml"), "image/svg+xml", false),
        (
            Some("application/vnd.openxmlformats-officedocument.wordprocessingml.document"),
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
            false,
        ),
        (
            Some("application/x-unknown"),
            "application/x-unknown",
            false,
        ),
        (Some("image/*"), "application/octet-stream", false),
        (
            Some("text/html; charset=utf-8"),
            "application/octet-stream",
            false,
        ),
        (
            Some("text/html\r\nX-Injected: yes"),
            "application/octet-stream",
            false,
        ),
        (None, "application/octet-stream", false),
    ] {
        let data = format!("<!doctype html><p>{media_type:?}</p>");
        let hash = store.put_blob(data.as_bytes()).unwrap();
        if let Some(media_type) = media_type {
            let path = DocPath::blob_meta(&hash);
            let meta = description(hash, data.len(), media_type);
            if media_type.contains([';', '\n']) {
                // Simulate damaged or hand-edited descriptions which Store::write rejects.
                fs::write(dir.path().join(path.as_str()), meta.to_bytes()).unwrap();
            } else {
                store
                    .write(&path, &meta.to_bytes(), Expect::Absent, "fixture")
                    .unwrap();
            }
        }
        let response = send(&app, blob_request(Method::GET, hash)).await;
        assert_eq!(response.status(), StatusCode::OK, "{media_type:?}");
        assert_eq!(
            response.headers()[header::CONTENT_SECURITY_POLICY],
            ARCHIVE_POLICY
        );
        assert_eq!(response.headers()[header::CONTENT_TYPE], content_type);
        assert!(!response.headers().contains_key("x-injected"));
        let kind = if inline { "inline" } else { "attachment" };
        if media_type.is_some_and(|t| !t.contains([';', '\n'])) {
            assert_eq!(
                response.headers()[header::CONTENT_DISPOSITION],
                format!("{kind}; filename*=UTF-8''{CLEANED}").as_str(),
                "{media_type:?}"
            );
        } else {
            // No readable description (absent, or damaged so that it does not parse), so no
            // name: the headers are those of before names were kept.
            assert_eq!(
                response.headers()[header::CONTENT_DISPOSITION],
                "attachment"
            );
        }
        for (name, value) in response.headers() {
            assert!(
                value
                    .as_bytes()
                    .iter()
                    .all(|b| !matches!(b, b'\r' | b'\n' | b'"') && *b <= 0x7e),
                "{name}: {value:?}"
            );
        }
        assert_eq!(bytes(response).await, data.as_bytes());
    }
}

#[tokio::test]
async fn unknown_and_noncanonical_hashes_are_not_found() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::init(dir.path(), "fixture").unwrap();
    let present = store.put_blob(b"present").unwrap().to_string();
    let encoded = format!("%{:02x}{}", present.as_bytes()[0], &present[1..]);
    let app = app(store, vec![]);
    for hash in [
        Hash::of(b"missing").to_string(),
        present.to_uppercase(),
        encoded,
        present[..63].into(),
        format!("g{}", &present[1..]),
        "%ff".into(),
    ] {
        assert_eq!(
            send(&app, blob_request(Method::GET, hash)).await.status(),
            StatusCode::NOT_FOUND
        );
    }
}

#[tokio::test]
async fn single_ranges_head_and_empty_blobs() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::init(dir.path(), "fixture").unwrap();
    let hash = store.put_blob(b"0123456789").unwrap();
    let empty = store.put_blob(b"").unwrap();
    // The real file, not the description, determines lengths and byte offsets.
    store
        .write(
            &DocPath::blob_meta(&hash),
            &description(hash, 50, "text/plain").to_bytes(),
            Expect::Absent,
            "fixture",
        )
        .unwrap();
    store
        .write(
            &DocPath::blob_meta(&empty),
            &description(empty, 0, "application/octet-stream").to_bytes(),
            Expect::Absent,
            "fixture",
        )
        .unwrap();
    let app = app(store, vec![]);

    for (range, content_range, expected) in [
        ("bytes=2-4", "bytes 2-4/10", &b"234"[..]),
        ("bytes=-2", "bytes 8-9/10", &b"89"[..]),
        ("bytes=7-", "bytes 7-9/10", &b"789"[..]),
    ] {
        let response = send(
            &app,
            blob_request(Method::GET, hash).header(header::RANGE, range),
        )
        .await;
        assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(
            response.headers()[header::CONTENT_SECURITY_POLICY],
            ARCHIVE_POLICY
        );
        assert_eq!(response.headers()[header::CONTENT_TYPE], "text/plain");
        assert_eq!(response.headers()[header::ACCEPT_RANGES], "bytes");
        assert_eq!(response.headers()[header::CONTENT_RANGE], content_range);
        assert_eq!(
            response.headers()[header::CONTENT_LENGTH],
            expected.len().to_string()
        );
        assert_eq!(bytes(response).await, expected);
    }

    for (hash, range, content_range) in [
        (hash, "bytes=10-", "bytes */10"),
        (hash, "bytes=0-0,2-2", "bytes */10"),
        (empty, "bytes=0-0", "bytes */0"),
    ] {
        let response = send(
            &app,
            blob_request(Method::GET, hash).header(header::RANGE, range),
        )
        .await;
        assert_eq!(response.status(), StatusCode::RANGE_NOT_SATISFIABLE);
        assert_eq!(response.headers()[header::CONTENT_RANGE], content_range);
        assert_eq!(
            response.headers()[header::CONTENT_SECURITY_POLICY],
            ARCHIVE_POLICY
        );
        assert_eq!(response.headers()[header::CONTENT_TYPE], "application/json");
        assert!(!response.headers().contains_key(header::CONTENT_DISPOSITION));
    }

    let head = send(
        &app,
        blob_request(Method::HEAD, hash).header(header::RANGE, "bytes=2-4"),
    )
    .await;
    assert_eq!(head.status(), StatusCode::OK);
    assert_eq!(head.headers()[header::CONTENT_LENGTH], "10");
    assert_eq!(head.headers()[header::CONTENT_TYPE], "text/plain");
    assert_eq!(head.headers()[header::ACCEPT_RANGES], "bytes");
    assert!(!head.headers().contains_key(header::CONTENT_RANGE));
    assert!(bytes(head).await.is_empty());

    for method in [Method::GET, Method::HEAD] {
        let response = send(&app, blob_request(method, empty)).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CONTENT_LENGTH], "0");
        assert_eq!(
            response.headers()[header::CONTENT_DISPOSITION],
            format!("attachment; filename*=UTF-8''{CLEANED}").as_str()
        );
        assert!(bytes(response).await.is_empty());
    }
}

#[tokio::test]
async fn a_blob_without_a_file_name_keeps_the_headers_it_had() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::init(dir.path(), "fixture").unwrap();
    let shown = store.put_blob(b"plain words").unwrap();
    let saved = store.put_blob(b"PK\x03\x04").unwrap();
    for (hash, media_type, size) in [(shown, "text/plain", 11), (saved, "application/zip", 4)] {
        let mut meta = description(hash, size, media_type);
        meta.file_name = None;
        store
            .write(
                &DocPath::blob_meta(&hash),
                &meta.to_bytes(),
                Expect::Absent,
                "fixture",
            )
            .unwrap();
    }
    let app = app(store, vec![]);

    let shown = send(&app, blob_request(Method::GET, shown)).await;
    assert_eq!(shown.status(), StatusCode::OK);
    assert_eq!(shown.headers()[header::CONTENT_TYPE], "text/plain");
    assert!(!shown.headers().contains_key(header::CONTENT_DISPOSITION));
    let saved = send(&app, blob_request(Method::GET, saved)).await;
    assert_eq!(saved.status(), StatusCode::OK);
    assert_eq!(saved.headers()[header::CONTENT_TYPE], "application/zip");
    assert_eq!(saved.headers()[header::CONTENT_DISPOSITION], "attachment");
}

fn seal(store: &Store, name: &str, data: &[u8]) -> noted_core::ops::StoredFile {
    use std::io::Write;
    let mut writer = store.blob_writer().unwrap();
    writer.write_all(data).unwrap();
    noted_core::ops::seal_file(store, writer, name, data).unwrap()
}

#[tokio::test]
async fn a_file_is_shown_or_saved_by_its_stored_type_and_not_by_its_name() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::init(dir.path(), "fixture").unwrap();
    let app = app(store.clone(), vec![]);
    let pdf = b"%PDF-1.7\n1 0 obj\n<<>>\nendobj\n%%EOF\n";
    let script = b"<html><script>alert(1)</script></html>";
    let svg = b"<svg xmlns='http://www.w3.org/2000/svg'><script>1</script></svg>";
    for (name, data, content_type, disposition) in [
        (
            "report \u{2019}26.pdf",
            &pdf[..],
            "application/pdf",
            "inline; filename*=UTF-8''report%20%E2%80%9926.pdf",
        ),
        (
            "fake.pdf",
            &b"not a pdf at all"[..],
            "application/octet-stream",
            "attachment; filename*=UTF-8''fake.pdf",
        ),
        (
            "drawing.svg",
            &svg[..],
            "image/svg+xml",
            "attachment; filename*=UTF-8''drawing.svg",
        ),
        (
            "memo.docx",
            &b"PK\x03\x04 pretend office document"[..],
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
            "attachment; filename*=UTF-8''memo.docx",
        ),
        (
            "page.html",
            &script[..],
            "text/html",
            "inline; filename*=UTF-8''page.html",
        ),
    ] {
        let stored = seal(&store, name, data);
        assert_eq!(stored.media_type, content_type, "{name}");
        let response = send(&app, blob_request(Method::GET, stored.blob)).await;
        assert_eq!(response.status(), StatusCode::OK, "{name}");
        assert_eq!(
            response.headers()[header::CONTENT_SECURITY_POLICY],
            ARCHIVE_POLICY,
            "{name}"
        );
        assert_eq!(response.headers()[header::CONTENT_TYPE], content_type);
        assert_eq!(response.headers()[header::CONTENT_DISPOSITION], disposition);
        assert_eq!(bytes(response).await, data);

        let part = send(
            &app,
            blob_request(Method::GET, stored.blob).header(header::RANGE, "bytes=1-3"),
        )
        .await;
        assert_eq!(part.status(), StatusCode::PARTIAL_CONTENT, "{name}");
        assert_eq!(
            part.headers()[header::CONTENT_SECURITY_POLICY],
            ARCHIVE_POLICY,
            "{name}"
        );
        assert_eq!(part.headers()[header::CONTENT_DISPOSITION], disposition);
        assert_eq!(part.headers()[header::CONTENT_TYPE], content_type);
        assert_eq!(bytes(part).await, &data[1..4]);
    }
}
