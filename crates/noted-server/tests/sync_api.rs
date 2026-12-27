//! Protocol 1 requests through the public application router.

use axum::{
    Router,
    body::{Body, Bytes, to_bytes},
    http::{Request, request::Builder},
    response::Response,
};
use futures_util::{StreamExt, stream};
use noted_core::{
    Hash, Store, limits,
    proto::{ChangePage, ErrorBody, Info, Written},
};
use noted_server::{AppState, ServeConfig, ServerConfig, config::TokenEntry, router};
use serde::de::DeserializeOwned;
use tower::ServiceExt;

const LOG: &str = "/api/v1/docs/items/01ARZ3NDEKTSV4RRFFQ69G5FAV.events.jsonl";

fn service(auth: bool) -> (tempfile::TempDir, Router) {
    let dir = tempfile::tempdir().unwrap();
    let mut config = ServerConfig::default();
    if auth {
        config.tokens.push(TokenEntry {
            name: "fixture-device".into(),
            sha256: Hash::of(b"fake-sync-token").to_string(),
        });
    }
    let cfg = ServeConfig {
        store: Store::init(dir.path(), "fixture").unwrap(),
        bind: "127.0.0.1:0".into(),
        config,
        allow_hosts: vec![],
        open_browser: false,
    };
    (dir, router(AppState::new(&cfg).unwrap()))
}

fn request(method: &str, path: &str) -> Builder {
    Request::builder()
        .method(method)
        .uri(path)
        .header("host", "localhost")
}

async fn send(app: &Router, request: Builder, body: impl Into<Body>, status: u16) -> Response {
    let response = app
        .clone()
        .oneshot(request.body(body.into()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), status);
    response
}

async fn bytes(response: Response) -> Bytes {
    to_bytes(response.into_body(), limits::MAX_DOC_BYTES as usize)
        .await
        .unwrap()
}
async fn json<T: DeserializeOwned>(response: Response) -> T {
    serde_json::from_slice(&bytes(response).await).unwrap()
}

#[tokio::test]
async fn schema_header_is_checked_after_auth_on_every_raised_api_route() {
    let (dir, app) = service(true);
    let store = Store::open(dir.path()).unwrap();
    let auth = |method, path: &str| {
        request(method, path).header("authorization", "Bearer fake-sync-token")
    };
    let bad_token =
        || request("GET", "/api/v1/info").header("authorization", "Bearer fake-other-token");
    send(&app, bad_token(), "", 401).await;
    let info: Info = json(send(&app, auth("GET", "/api/v1/info"), "", 200).await).await;
    assert_eq!((info.schema, info.max_schema), (1, 3));
    for values in [&["1"][..], &["two"], &["0", "0"]] {
        let mut req = auth("GET", "/api/v1/info");
        for value in values {
            req = req.header("Noted-Schema", *value);
        }
        send(&app, req, "", 200).await;
    }
    send(&app, bad_token().header("Noted-Schema", "0"), "", 401).await;
    let denied: ErrorBody = json(
        send(
            &app,
            auth("GET", "/api/v1/info").header("Noted-Schema", "0"),
            "",
            400,
        )
        .await,
    )
    .await;
    assert_eq!(denied.error.code, "schema_required");
    assert_eq!(
        denied.error.message,
        "this store has schema 1; update noted to sync it"
    );
    let mut workflow = noted_core::Workflow::simple();
    workflow.stages[0].id = Some("done".into());
    noted_core::ops::save_workflow(
        &store,
        "raised",
        &workflow,
        noted_core::Expect::Absent,
        "test",
    )
    .unwrap();
    let before = store.preview_snapshot().unwrap();
    send(&app, bad_token(), "", 401).await;
    let blob = format!("/api/v1/blobs/{}", Hash::of(b"new"));
    for (method, path) in [
        ("GET", "/api/v1/info"),
        ("GET", "/api/v1/changes"),
        ("GET", "/api/v1/events"),
        ("GET", LOG),
        ("PUT", LOG),
        ("DELETE", LOG),
        ("HEAD", &blob),
        ("GET", &blob),
        ("PUT", &blob),
    ] {
        for values in [
            &[][..],
            &["0"],
            &["1"],
            &["two"],
            &[""],
            &["2", "2"],
            &["2, 2"],
            &["+2"],
            &["4294967296"],
        ] {
            let mut req = auth(method, path).header("if-none-match", "*");
            for v in values {
                req = req.header("Noted-Schema", *v);
            }
            let response = send(&app, req, "new", 400).await;
            if method != "HEAD" {
                let body: ErrorBody = json(response).await;
                assert_eq!(body.error.code, "schema_required");
                assert_eq!(
                    body.error.message,
                    "this store has schema 2; update noted to sync it"
                );
            }
        }
    }
    for header in ["2", "3"] {
        let info: Info = json(
            send(
                &app,
                auth("GET", "/api/v1/info").header("Noted-Schema", header),
                "",
                200,
            )
            .await,
        )
        .await;
        assert_eq!((info.schema, info.max_schema), (2, 3));
    }
    assert_eq!(store.preview_snapshot().unwrap(), before);
    assert!(!store.has_blob(&Hash::of(b"new")));
}

#[tokio::test]
async fn conditional_put_returns_typed_schema_refusals_without_a_write() {
    let (dir, app) = service(false);
    let store = Store::open(dir.path()).unwrap();
    let marker = noted_core::DocPath::config();
    let original = store.read(&marker).unwrap().unwrap().0;
    let before = store.preview_snapshot().unwrap();
    let mut workflow = noted_core::Workflow::simple();
    workflow.stages[0].id = Some("done".into());
    let denied: ErrorBody = json(
        send(
            &app,
            request("PUT", "/api/v1/docs/workflows/raised.toml")
                .header("Noted-Schema", "2")
                .header("if-none-match", "*"),
            workflow.to_bytes(),
            422,
        )
        .await,
    )
    .await;
    assert_eq!(denied.error.code, "needs_schema");
    assert_eq!(
        denied.error.message,
        "workflows/raised.toml needs schema 2 and noted.toml states 1"
    );
    assert_eq!(store.preview_snapshot().unwrap(), before);
    noted_core::ops::save_workflow(
        &store,
        "raised",
        &workflow,
        noted_core::Expect::Absent,
        "test",
    )
    .unwrap();
    let before = store.preview_snapshot().unwrap();
    let denied: ErrorBody = json(
        send(
            &app,
            request("PUT", "/api/v1/docs/noted.toml")
                .header("Noted-Schema", "2")
                .header("if-match", format!("\"{}\"", before.docs[&marker])),
            original,
            422,
        )
        .await,
    )
    .await;
    assert_eq!(denied.error.code, "schema_down");
    assert_eq!(denied.error.message, "cannot lower schema from 2 to 1");
    assert_eq!(store.preview_snapshot().unwrap(), before);
}

#[tokio::test]
async fn feed_requests_leave_a_torn_journal_for_the_writer() {
    use std::{fs, io::Write, time::Duration};

    let (dir, app) = service(false);
    let state = dir.path().join(".noted");
    // Isolate HTTP reads from the independent watcher, which may legitimately repair a tail.
    let lock = fs::File::open(state.join("lock")).unwrap();
    fs4::FileExt::lock_shared(&lock).unwrap();
    let journal = state.join("changes.jsonl");
    let complete = fs::read(&journal).unwrap();
    fs::OpenOptions::new()
        .append(true)
        .open(&journal)
        .unwrap()
        .write_all(b"{\"seq\":")
        .unwrap();
    let torn = fs::read(&journal).unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        let info: Info = json(send(&app, request("GET", "/api/v1/info"), "", 200).await).await;
        let page: ChangePage =
            json(send(&app, request("GET", "/api/v1/changes"), "", 200).await).await;
        assert_eq!(info.seq, page.seq);
        assert_eq!(
            page.seq,
            complete.split_inclusive(|b| *b == b'\n').count() as u64
        );
        assert_eq!(fs::read(&journal).unwrap(), torn);
    })
    .await
    .unwrap();
    drop(lock);
    Store::open(dir.path()).unwrap();
    assert_eq!(fs::read(journal).unwrap(), complete);
}

#[tokio::test]
async fn bearer_doc_lifecycle_and_change_feed() {
    let (_dir, app) = service(true);
    let auth = |method, path: &str| {
        request(method, path).header("authorization", "Bearer fake-sync-token")
    };
    let error: ErrorBody = json(send(&app, request("GET", LOG), "", 401).await).await;
    assert_eq!(error.error.code, "unauthorized");
    let info: Info = json(send(&app, auth("GET", "/api/v1/info"), "", 200).await).await;
    assert_eq!(
        (info.protocol, info.schema, info.name.as_str()),
        (1, 1, "fixture")
    );
    let page: ChangePage =
        json(send(&app, auth("GET", "/api/v1/changes?limit=1"), "", 200).await).await;
    assert!(page.more);
    assert_eq!(page.changes.len(), 1);
    for method in ["PUT", "DELETE"] {
        let error: ErrorBody = json(send(&app, auth(method, LOG), "", 428).await).await;
        assert_eq!(error.error.code, "precondition_required");
    }
    let log = b"unreadable \xff\n{\"future\":true}\n";
    let hash = Hash::of(log);
    let tag = format!("\"{hash}\"");
    let stale: ErrorBody =
        json(send(&app, auth("DELETE", LOG).header("if-match", &tag), "", 412).await).await;
    assert_eq!(stale.current, Some(None));
    let created: Written = json(
        send(
            &app,
            auth("PUT", LOG).header("if-none-match", "*"),
            &log[..],
            200,
        )
        .await,
    )
    .await;
    assert_eq!(created.hash, Some(hash));
    let other = LOG.replace("5FAV", "5FAW");
    send(
        &app,
        auth("PUT", &other).header("if-none-match", "*"),
        "another log",
        200,
    )
    .await;
    let same: Written = json(
        send(
            &app,
            auth("PUT", LOG).header("if-match", &tag),
            &log[..],
            200,
        )
        .await,
    )
    .await;
    assert_eq!(created, same);
    let stale: ErrorBody = json(
        send(
            &app,
            auth("PUT", LOG).header("if-none-match", "*"),
            "stale",
            412,
        )
        .await,
    )
    .await;
    assert_eq!(stale.current, Some(Some(hash)));
    let response = send(&app, auth("GET", LOG), "", 200).await;
    assert_eq!(response.headers()["etag"], tag);
    assert_eq!(bytes(response).await.as_ref(), log);
    let deleted: Written =
        json(send(&app, auth("DELETE", LOG).header("if-match", tag), "", 200).await).await;
    assert_eq!(deleted.hash, None);
    send(&app, auth("GET", LOG), "", 404).await;
    let page: ChangePage = json(
        send(
            &app,
            auth("GET", &format!("/api/v1/changes?since={}", created.seq)),
            "",
            200,
        )
        .await,
    )
    .await;
    let last = page.changes.last().unwrap();
    assert_eq!(
        (last.seq, last.actor.as_str(), last.hash),
        (deleted.seq, "fixture-device", None)
    );
}

#[tokio::test]
async fn loopback_validation_and_events() {
    let (_dir, app) = service(false);
    for method in ["GET", "PUT", "DELETE"] {
        let error: ErrorBody =
            json(send(&app, request(method, "/api/v1/docs/private.txt"), "", 404).await).await;
        assert_eq!(error.error.code, "not_found");
    }
    let bad: ErrorBody =
        json(send(&app, request("GET", "/api/v1/changes?since=no"), "", 400).await).await;
    assert_eq!(bad.error.code, "bad_request");
    let bad: ErrorBody = json(
        send(
            &app,
            request("PUT", "/api/v1/docs/workflows/test.toml").header("if-none-match", "*"),
            "invalid",
            422,
        )
        .await,
    )
    .await;
    assert_eq!(bad.error.code, "invalid");
    send(&app, request("PUT", LOG).header("if-match", "*"), "", 400).await;
    send(
        &app,
        request("DELETE", LOG).header("if-none-match", "*"),
        "",
        400,
    )
    .await;
    let mut events = send(&app, request("GET", "/api/v1/events"), "", 200)
        .await
        .into_body()
        .into_data_stream();
    let hello = events.next().await.unwrap().unwrap();
    assert!(
        std::str::from_utf8(&hello)
            .unwrap()
            .contains("event: hello")
    );
    let write: Written = json(
        send(
            &app,
            request("PUT", LOG).header("if-none-match", "*"),
            "log",
            200,
        )
        .await,
    )
    .await;
    let changed = tokio::time::timeout(std::time::Duration::from_secs(5), events.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let event = std::str::from_utf8(&changed).unwrap();
    assert!(event.contains("event: changed"));
    assert!(event.contains(&format!("data: {{\"seq\":{}}}", write.seq)));
}

#[tokio::test]
async fn blob_upload_download_head_and_ranges() {
    let (dir, app) = service(false);
    let hash = Hash::of(b"abcdef").to_string();
    let path = format!("/api/v1/blobs/{hash}");
    for method in ["GET", "HEAD"] {
        send(&app, request(method, &path), "", 404).await;
    }
    for status in [201, 200] {
        send(&app, request("PUT", &path), "abcdef", status).await;
    }
    let file = dir.path().join("blobs").join(&hash[..2]).join(&hash);
    std::fs::write(file, b"damage").unwrap();
    send(&app, request("GET", &path), "", 422).await;
    send(&app, request("PUT", &path), "abcdef", 201).await;
    let head = send(&app, request("HEAD", &path), "", 200).await;
    assert_eq!(head.headers()["content-length"], "6");
    assert!(bytes(head).await.is_empty());
    assert_eq!(
        bytes(send(&app, request("GET", &path), "", 200).await).await,
        "abcdef"
    );
    for (range, expected, content_range) in [
        ("1-3", "bcd", "1-3"),
        ("-2", "ef", "4-5"),
        ("4-", "ef", "4-5"),
    ] {
        let part = send(
            &app,
            request("GET", &path).header("range", format!("bytes={range}")),
            "",
            206,
        )
        .await;
        assert_eq!(
            part.headers()["content-range"],
            format!("bytes {content_range}/6")
        );
        assert_eq!(bytes(part).await, expected);
    }
    send(
        &app,
        request("GET", &path).header("range", "bytes=6-"),
        "",
        416,
    )
    .await;
}

fn oversized(limit: u64) -> Body {
    let chunk = Bytes::from(vec![0; 1 << 20]);
    let count = limit / chunk.len() as u64 + 1;
    Body::from_stream(stream::iter(
        (0..count).map(move |_| Ok::<_, std::io::Error>(chunk.clone())),
    ))
}

#[tokio::test]
async fn concurrent_first_uploads_create_once() {
    let (_dir, app) = service(false);
    let data = Bytes::from(vec![42; 256 * 1024]);
    let path = format!("/api/v1/blobs/{}", Hash::of(&data));
    let ready = std::sync::Arc::new(tokio::sync::Barrier::new(2));
    let upload = || {
        let ready = ready.clone();
        let data = data.clone();
        let body = Body::from_stream(stream::once(async move {
            ready.wait().await;
            Ok::<_, std::io::Error>(data)
        }));
        app.clone()
            .oneshot(request("PUT", &path).body(body).unwrap())
    };
    let (a, b) = tokio::join!(upload(), upload());
    let mut statuses = [a.unwrap().status().as_u16(), b.unwrap().status().as_u16()];
    statuses.sort();
    assert_eq!(statuses, [200, 201]);
    assert_eq!(
        bytes(send(&app, request("GET", &path), "", 200).await).await,
        data
    );
}

#[tokio::test]
async fn writer_start_error_returns_while_body_is_pending() {
    let (dir, app) = service(false);
    let blobs = dir.path().join("blobs");
    std::fs::remove_dir(&blobs).unwrap();
    std::fs::write(blobs, b"not a directory").unwrap();
    let path = format!("/api/v1/blobs/{}", Hash::of(b"expected"));
    let body = Body::from_stream(stream::pending::<Result<Bytes, std::io::Error>>());
    let response = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        send(&app, request("PUT", &path), body, 500),
    )
    .await
    .unwrap();
    assert_eq!(json::<ErrorBody>(response).await.error.code, "internal");
}

#[tokio::test]
async fn info_requires_readable_journal() {
    use std::io::Write;
    let (dir, app) = service(false);
    let journal = dir.path().join(".noted/changes.jsonl");
    std::fs::OpenOptions::new()
        .append(true)
        .open(journal)
        .unwrap()
        .write_all(b"invalid journal entry\n")
        .unwrap();
    let response = send(&app, request("GET", "/api/v1/info"), "", 500).await;
    assert_eq!(json::<ErrorBody>(response).await.error.code, "internal");
}

#[tokio::test]
async fn streamed_limits_mismatch_and_disconnect_leave_no_files() {
    let (dir, app) = service(false);
    let path = format!("/api/v1/blobs/{}", Hash::of(b"expected"));
    let broken = Body::from_stream(stream::iter([
        Ok(Bytes::from_static(b"expected")),
        Err(std::io::Error::other("disconnected")),
    ]));
    for (body, status, code) in [
        (Body::from("wrong"), 422, "invalid"),
        (broken, 400, "bad_request"),
        (oversized(limits::MAX_BLOB_BYTES), 413, "too_large"),
    ] {
        let error: ErrorBody = json(send(&app, request("PUT", &path), body, status).await).await;
        assert_eq!(error.error.code, code);
        assert_eq!(dir.path().join("blobs").read_dir().unwrap().count(), 0);
    }
    let error: ErrorBody = json(
        send(
            &app,
            request("PUT", LOG).header("if-none-match", "*"),
            oversized(limits::MAX_DOC_BYTES),
            413,
        )
        .await,
    )
    .await;
    assert_eq!(error.error.code, "too_large");
    send(&app, request("GET", LOG), "", 404).await;
}

// An item of level 3 is a note with a repository resource (`git`). No op creates one yet, so a
// test places it by hand.
const LEVEL_3_PATH: &str = "items/01JF3Z8K4T9XQ2M7N5P6R8S0VW.md";
const LEVEL_3: &str = "+++\nid = \"01JF3Z8K4T9XQ2M7N5P6R8S0VW\"\nkind = \"note\"\ntitle = \"Where the design lives\"\nposition = \"k\"\ncreated = \"2026-12-14T09:30:00Z\"\nupdated = \"2026-12-14T09:40:00Z\"\n\n[[resources]]\nid = \"r4m7qa\"\ngit = \"git@example.org:team/noted_rs.git\"\ntitle = \"noted source\"\n+++\n\nA note.\n";

fn raise_to_three(store: &Store) {
    let path = store.dir().join(LEVEL_3_PATH);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, LEVEL_3).unwrap();
    store.reconcile().unwrap();
    noted_core::ops::raise_schema(store, "test")
        .unwrap()
        .unwrap();
    assert_eq!(store.config().unwrap().schema, 3);
}

#[tokio::test]
async fn a_store_at_schema_three_answers_header_two_with_schema_required_and_serves_header_three() {
    let (dir, app) = service(true);
    let store = Store::open(dir.path()).unwrap();
    raise_to_three(&store);
    let before = store.preview_snapshot().unwrap();
    let auth = |method, path: &str| {
        request(method, path).header("authorization", "Bearer fake-sync-token")
    };
    let blob = format!("/api/v1/blobs/{}", Hash::of(b"new"));
    for (method, path) in [
        ("GET", "/api/v1/info"),
        ("GET", "/api/v1/changes"),
        ("GET", "/api/v1/events"),
        ("GET", LOG),
        ("PUT", LOG),
        ("PUT", &blob),
    ] {
        for header in [None, Some("1"), Some("2")] {
            let mut req = auth(method, path).header("if-none-match", "*");
            if let Some(header) = header {
                req = req.header("Noted-Schema", header);
            }
            let body: ErrorBody = json(send(&app, req, "new", 400).await).await;
            assert_eq!(body.error.code, "schema_required", "{method} {path}");
            assert_eq!(
                body.error.message,
                "this store has schema 3; update noted to sync it"
            );
        }
    }
    let info: Info = json(
        send(
            &app,
            auth("GET", "/api/v1/info").header("Noted-Schema", "3"),
            "",
            200,
        )
        .await,
    )
    .await;
    assert_eq!((info.schema, info.max_schema), (3, 3));
    send(
        &app,
        auth("GET", "/api/v1/changes").header("Noted-Schema", "3"),
        "",
        200,
    )
    .await;
    assert_eq!(store.preview_snapshot().unwrap(), before);
    assert!(!store.has_blob(&Hash::of(b"new")));
}

#[tokio::test]
async fn info_of_this_server_states_max_schema_three_whatever_the_store_holds() {
    for raised in [false, true] {
        let (dir, app) = service(false);
        let store = Store::open(dir.path()).unwrap();
        if raised {
            raise_to_three(&store);
        }
        let info: Info = json(
            send(
                &app,
                request("GET", "/api/v1/info").header("Noted-Schema", "3"),
                "",
                200,
            )
            .await,
        )
        .await;
        assert_eq!(
            (info.schema, info.max_schema),
            (if raised { 3 } else { 1 }, 3)
        );
    }
}

#[tokio::test]
async fn put_of_a_level_three_doc_is_refused_under_schema_two_and_accepted_under_three() {
    let (dir, app) = service(false);
    let store = Store::open(dir.path()).unwrap();
    let mut workflow = noted_core::Workflow::simple();
    workflow.stages[0].id = Some("done".into());
    noted_core::ops::save_workflow(
        &store,
        "raised",
        &workflow,
        noted_core::Expect::Absent,
        "test",
    )
    .unwrap();
    assert_eq!(store.config().unwrap().schema, 2);
    let path = noted_core::DocPath::parse(LEVEL_3_PATH).unwrap();
    let put = || {
        request("PUT", &format!("/api/v1/docs/{LEVEL_3_PATH}"))
            .header("Noted-Schema", "3")
            .header("if-none-match", "*")
    };
    let before = store.preview_snapshot().unwrap();
    let denied: ErrorBody = json(send(&app, put(), LEVEL_3, 422).await).await;
    assert_eq!(denied.error.code, "needs_schema");
    assert_eq!(
        denied.error.message,
        format!("{LEVEL_3_PATH} needs schema 3 and noted.toml states 2")
    );
    assert_eq!(store.preview_snapshot().unwrap(), before);

    let marker = noted_core::DocPath::config();
    let (bytes, hash) = store.read(&marker).unwrap().unwrap();
    let raised = String::from_utf8(bytes)
        .unwrap()
        .replace("schema = 2", "schema = 3");
    store
        .write(
            &marker,
            raised.as_bytes(),
            noted_core::Expect::Hash(hash),
            "test",
        )
        .unwrap();
    send(&app, put(), LEVEL_3, 200).await;
    assert_eq!(store.read(&path).unwrap().unwrap().0, LEVEL_3.as_bytes());
    assert_eq!(store.config().unwrap().schema, 3);
}
