//! Exercise the same session, guard and form layers as a listening server.

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode, header, request::Builder},
    response::Response,
};
use futures_util::StreamExt;
use noted_core::{DocPath, Expect, Hash, Store, limits};
use noted_server::{
    AppState, ServeConfig, ServerConfig, auth,
    config::{TokenEntry, UserEntry},
    router,
};
use std::{path::Path, time::Duration};
use tower::ServiceExt;

fn config(dir: &Path) -> ServeConfig {
    ServeConfig {
        store: Store::init(dir, "fixture").unwrap(),
        bind: "127.0.0.1:0".into(),
        config: ServerConfig::default(),
        allow_hosts: vec![],
        open_browser: false,
    }
}

fn user() -> UserEntry {
    UserEntry {
        name: "fixture".into(),
        password_hash: auth::hash_password("fake-fixture-password").unwrap(),
    }
}

const PEEK: &str = "/items/01M9SY6DNVZS8JAG15ZS5YMNRZ/peek";
const WIDER_VIEW: &str = "/items/01M9SY6DNVZS8JAG15ZS5YMNRZ/move";
const STAGE_PAGE: &str = "/items/01M9SY6DNVZS8JAG15ZS5YMNRZ/workflow";
const STAGE_PREVIEW: &str = "/items/01M9SY6DNVZS8JAG15ZS5YMNRZ/workflow/preview";

fn get(path: &str) -> Builder {
    Request::get(path).header(header::HOST, "localhost:7890")
}
fn post(path: &str) -> Builder {
    Request::post(path)
        .header(header::HOST, "localhost:7890")
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
}

async fn send(
    app: &Router,
    request: Builder,
    body: impl Into<Body>,
    status: StatusCode,
) -> Response {
    let response = checked_response(app, request, body).await;
    assert_eq!(response.status(), status);
    response
}

// Page and wire handlers belong to later work packages; accept the shared
// placeholder or their implemented GET response after the security checks.
async fn accessible(app: &Router, request: Builder) -> Response {
    let response = checked_response(app, request, "").await;
    assert!(matches!(
        response.status(),
        StatusCode::OK | StatusCode::NOT_IMPLEMENTED
    ));
    response
}

async fn checked_response(app: &Router, request: Builder, body: impl Into<Body>) -> Response {
    let response = app
        .clone()
        .oneshot(request.body(body.into()).unwrap())
        .await
        .unwrap();
    for (name, value) in [
        ("x-content-type-options", "nosniff"),
        ("x-frame-options", "DENY"),
        ("referrer-policy", "same-origin"),
        ("content-security-policy", "default-src 'self'"),
    ] {
        assert_eq!(response.headers().get(name).unwrap(), value);
    }
    response
}

async fn text(response: Response) -> String {
    String::from_utf8(
        to_bytes(response.into_body(), limits::MAX_FORM_BYTES as usize)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap()
}

fn cookie(response: &Response) -> String {
    response.headers()[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned()
}

async fn csrf(response: Response) -> String {
    let doc = dom_query::Document::from(text(response).await);
    doc.select("input[name=csrf]")
        .attr("value")
        .unwrap()
        .to_string()
}

#[tokio::test]
async fn hosts_headers_assets_health_and_no_remote_routes() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = config(dir.path());
    cfg.allow_hosts.push("127.0.0.2".into());
    let state = AppState::new(&cfg).unwrap();
    assert!(!state.has_remote());
    assert!(matches!(
        state.remote(),
        Err(noted_sync::SyncError::NoRemote)
    ));
    let app = router(state);
    for host in [
        "localhost",
        "127.0.0.1:80",
        "[::1]:7890",
        "ui.localhost",
        "127.0.0.2",
    ] {
        let body = text(
            send(
                &app,
                Request::get("/healthz").header("host", host),
                "",
                StatusCode::OK,
            )
            .await,
        )
        .await;
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&body).unwrap()["seq"],
            cfg.store.head_seq()
        );
    }
    for host in [
        "elsewhere.test",
        "localhost.test",
        "localhost:bad",
        "other@localhost",
        "localhost:65536",
    ] {
        send(
            &app,
            Request::get("/").header("host", host),
            "",
            StatusCode::FORBIDDEN,
        )
        .await;
    }
    send(&app, Request::get("/"), "", StatusCode::FORBIDDEN).await;
    send(
        &app,
        get("/").header("host", "localhost"),
        "",
        StatusCode::FORBIDDEN,
    )
    .await;
    assert_eq!(
        send(&app, get("/"), "", StatusCode::SEE_OTHER)
            .await
            .headers()[header::LOCATION],
        "/board"
    );
    send(&app, get("/sync"), "", StatusCode::NOT_FOUND).await;
    send(&app, get("/static/missing"), "", StatusCode::NOT_FOUND).await;
    for asset in noted_server::assets::ASSETS {
        let path = format!("/static/{}", asset.name);
        let resp = send(&app, get(&path), "", StatusCode::OK).await;
        let etag = format!("\"{}\"", Hash::of(asset.bytes));
        assert_eq!(resp.headers()[header::ETAG], etag);
        assert_eq!(resp.headers()[header::CACHE_CONTROL], "no-cache");
        assert_eq!(resp.headers()[header::CONTENT_TYPE], asset.media_type);
        assert_eq!(
            to_bytes(resp.into_body(), asset.bytes.len()).await.unwrap(),
            asset.bytes
        );
        send(
            &app,
            get(&path).header(header::IF_NONE_MATCH, etag),
            "",
            StatusCode::NOT_MODIFIED,
        )
        .await;
    }
}

#[tokio::test]
async fn non_loopback_requires_users_and_names_the_fix() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = config(dir.path());
    cfg.bind = "0.0.0.0:0".into();
    let err = noted_server::start(cfg).await.unwrap_err().to_string();
    assert!(err.contains("[[users]]") && err.contains("hash-password"));
}

#[test]
fn proxy_names_require_users_even_on_loopback() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = config(dir.path());
    let mut origin = cfg.clone();
    origin.config.base_url = Some("https://fixture.test".into());
    let mut alias = cfg.clone();
    alias.config.allow_hosts.push("fixture.test".into());
    let mut cli = cfg;
    cli.allow_hosts.push("fixture.test:8443".into());
    for public in [origin, alias, cli] {
        assert!(
            AppState::new(&public)
                .err()
                .unwrap()
                .to_string()
                .contains("[[users]]")
        );
    }
}

#[tokio::test]
async fn exposed_credentials_require_a_public_https_origin() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = config(dir.path());
    cfg.config.users.push(user());
    for bind in ["0.0.0.0:0", "127.0.0.1:0"] {
        cfg.bind = bind.into();
        cfg.allow_hosts = vec!["fixture.test".into()];
        for base in [
            None,
            Some("https://localhost"),
            Some("http://fixture.test"),
            Some("https://fixture.test/path"),
            Some("https://fixture.test/path/.."),
            Some("https://fixture.test?query"),
            Some("https://fixture.test/#fragment"),
            Some("https://user@fixture.test"),
            Some("https://@fixture.test"),
            Some("https://fixture.test:65536"),
            Some("https://fixture.test:"),
        ] {
            cfg.config.base_url = base.map(str::to_owned);
            assert!(
                AppState::new(&cfg)
                    .err()
                    .unwrap()
                    .to_string()
                    .contains("HTTPS")
            );
        }
    }
    cfg.config.base_url = Some("HTTPS://bücher.example.test:443/".into());
    let server = noted_server::start(cfg).await.unwrap();
    assert_eq!(server.url(), "https://xn--bcher-kva.example.test");
    assert!(server.local_addr().ip().is_loopback());
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn public_https_origins_admit_sign_in_at_the_effective_authority() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = config(dir.path());
    cfg.config.users.push(user());
    for (base, host, origin, wrong_port) in [
        (
            "https://notes.example.test:443",
            "notes.example.test",
            "https://notes.example.test",
            "notes.example.test:8443",
        ),
        (
            "HTTPS://notes.example.test",
            "notes.example.test",
            "https://notes.example.test",
            "notes.example.test:8443",
        ),
        (
            "https://bücher.example.test",
            "xn--bcher-kva.example.test",
            "https://xn--bcher-kva.example.test",
            "xn--bcher-kva.example.test:8443",
        ),
        (
            "https://notes.example.test:443",
            "notes.example.test:443",
            "https://notes.example.test",
            "notes.example.test:8443",
        ),
        (
            "https://notes.example.test:8443",
            "notes.example.test:8443",
            "https://notes.example.test:8443",
            "notes.example.test",
        ),
    ] {
        cfg.config.base_url = Some(base.into());
        let app = router(AppState::new(&cfg).unwrap());
        let health = |host| Request::get("/healthz").header(header::HOST, host);
        send(&app, health(host), "", StatusCode::OK).await;
        send(&app, health(wrong_port), "", StatusCode::FORBIDDEN).await;
        let login = |origin: &str| {
            Request::post("/login")
                .header(header::HOST, host)
                .header(header::ORIGIN, origin)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        };
        let body = "name=fixture&password=fake-fixture-password";
        send(
            &app,
            login(&format!("https://{wrong_port}")),
            body,
            StatusCode::FORBIDDEN,
        )
        .await;
        let signed = send(&app, login(origin), body, StatusCode::SEE_OTHER).await;
        let flags = signed.headers()[header::SET_COOKIE].to_str().unwrap();
        for flag in ["Secure", "HttpOnly"] {
            assert!(flags.split("; ").any(|v| v == flag));
        }
        send(
            &app,
            Request::get("/items")
                .header(header::HOST, host)
                .header(header::COOKIE, cookie(&signed)),
            "",
            StatusCode::OK,
        )
        .await;
    }
}

#[tokio::test]
async fn loopback_forms_require_the_browser_cookie_csrf_and_origin() {
    let dir = tempfile::tempdir().unwrap();
    let state = AppState::new(&config(dir.path())).unwrap();
    let app = router(state.clone());
    let page = accessible(&app, get("/items")).await;
    let session = cookie(&page);
    let token = csrf(page).await;
    assert!(!token.is_empty());
    let valid = format!("csrf={token}");
    let form = || post("/items").header(header::COOKIE, &session);
    let same = || form().header("sec-fetch-site", "same-origin");
    send(&app, same(), "", StatusCode::FORBIDDEN).await;
    send(&app, same(), "csrf=fake-wrong", StatusCode::FORBIDDEN).await;
    send(
        &app,
        same(),
        format!("{valid}&{valid}"),
        StatusCode::FORBIDDEN,
    )
    .await;
    send(&app, form(), valid.clone(), StatusCode::FORBIDDEN).await;
    send(
        &app,
        form()
            .header("sec-fetch-site", "cross-site")
            .header("origin", "http://localhost:7890"),
        valid.clone(),
        StatusCode::FORBIDDEN,
    )
    .await;
    let preview = || post("/workflows/any/preview").header(header::COOKIE, &session);
    let peek = || get(PEEK).header(header::COOKIE, &session);
    for (request, body) in [
        (preview().header("sec-fetch-site", "same-origin"), "".into()),
        (
            preview().header("sec-fetch-site", "same-origin"),
            "csrf=fake-wrong".to_owned(),
        ),
        (preview(), valid.clone()),
        (
            preview().header("origin", "http://elsewhere.test:7890"),
            valid.clone(),
        ),
    ] {
        send(&app, request, body, StatusCode::FORBIDDEN).await;
    }
    send(
        &app,
        preview().header("sec-fetch-site", "same-origin"),
        valid.clone(),
        StatusCode::OK,
    )
    .await;
    for request in [
        peek(),
        peek().header("sec-fetch-site", "cross-site"),
        peek().header("origin", "http://elsewhere.test:7890"),
    ] {
        send(&app, request, "", StatusCode::FORBIDDEN).await;
    }
    send(
        &app,
        peek().header("sec-fetch-site", "same-origin"),
        "",
        StatusCode::NOT_FOUND,
    )
    .await;
    for route in [STAGE_PAGE, STAGE_PREVIEW] {
        let stages = || post(route).header(header::COOKIE, &session);
        for (request, body) in [
            (stages().header("sec-fetch-site", "same-origin"), "".into()),
            (
                stages().header("sec-fetch-site", "same-origin"),
                "csrf=fake-wrong".to_owned(),
            ),
            (stages(), valid.clone()),
            (
                stages().header("origin", "http://elsewhere.test:7890"),
                valid.clone(),
            ),
        ] {
            send(&app, request, body, StatusCode::FORBIDDEN).await;
        }
        // Past the guards the store decides: this one has no such item.
        send(
            &app,
            stages().header("sec-fetch-site", "same-origin"),
            valid.clone(),
            StatusCode::NOT_FOUND,
        )
        .await;
    }
    for origin in [
        "null",
        "https://localhost:7890",
        "http://localhost",
        "http://elsewhere.test:7890",
    ] {
        send(
            &app,
            form().header("origin", origin),
            valid.clone(),
            StatusCode::FORBIDDEN,
        )
        .await;
    }
    send(
        &app,
        post("/items").header("sec-fetch-site", "same-origin"),
        valid.clone(),
        StatusCode::FORBIDDEN,
    )
    .await;
    let other = cookie(&accessible(&app, get("/items")).await);
    send(
        &app,
        post("/items")
            .header(header::COOKIE, other)
            .header("sec-fetch-site", "same-origin"),
        valid.clone(),
        StatusCode::FORBIDDEN,
    )
    .await;
    send(
        &app,
        same(),
        "x".repeat(limits::MAX_FORM_BYTES as usize + 1),
        StatusCode::PAYLOAD_TOO_LARGE,
    )
    .await;
    send(
        &app,
        same(),
        format!("{valid}&title=a&title=b"),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    send(
        &app,
        post("/logout")
            .header(header::COOKIE, &session)
            .header("origin", "http://localhost:7890"),
        valid.clone(),
        StatusCode::SEE_OTHER,
    )
    .await;
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Stages {
        stage_name: Vec<String>,
    }
    let probe = Router::new()
        .route(
            "/",
            axum::routing::post(|auth::CsrfForm(form): auth::CsrfForm<Stages>| async move {
                form.stage_name.join(",")
            }),
        )
        .with_state(state);
    let request = post("/")
        .header(header::COOKIE, session)
        .header("sec-fetch-site", "none")
        .body(Body::from(format!("{valid}&stage_name=A&stage_name=B")))
        .unwrap();
    assert_eq!(text(probe.oneshot(request).await.unwrap()).await, "A,B");
}

const RESOURCE_POSTS: [&str; 4] = [
    "/items/01M9SY6DNVZS8JAG15ZS5YMNRZ/resources/r8c1dn",
    "/items/01M9SY6DNVZS8JAG15ZS5YMNRZ/resources/r8c1dn/delete",
    "/items/01M9SY6DNVZS8JAG15ZS5YMNRZ/repositories",
    "/items/01M9SY6DNVZS8JAG15ZS5YMNRZ/repositories/r8c1dn",
];

#[tokio::test]
async fn resource_edit_and_delete_posts_need_a_session_csrf_and_the_same_site() {
    let dir = tempfile::tempdir().unwrap();
    let app = router(AppState::new(&config(dir.path())).unwrap());
    let session = cookie(&accessible(&app, get("/items")).await);
    let token = csrf(accessible(&app, get("/items").header(header::COOKIE, &session)).await).await;
    let form = |path: &str| {
        post(path)
            .header(header::COOKIE, &session)
            .header("sec-fetch-site", "same-origin")
    };
    let hash = format!("hash={}", Hash::of(b"fake version"));
    for path in RESOURCE_POSTS {
        for body in [
            String::new(),
            hash.clone(),
            format!("csrf=fake-wrong&{hash}"),
            format!("{hash}&csrf={token}x"),
        ] {
            send(&app, form(path), body, StatusCode::FORBIDDEN).await;
        }
        let valid = format!("csrf={token}&{hash}");
        send(
            &app,
            post(path).header(header::COOKIE, &session),
            valid.clone(),
            StatusCode::FORBIDDEN,
        )
        .await;
        send(
            &app,
            form(path).header("sec-fetch-site", "cross-site"),
            valid.clone(),
            StatusCode::FORBIDDEN,
        )
        .await;
        send(
            &app,
            form(path).header("origin", "http://elsewhere.test:7890"),
            valid.clone(),
            StatusCode::FORBIDDEN,
        )
        .await;
        // Past the guards the store decides: this one has no such item.
        send(&app, form(path), valid, StatusCode::NOT_FOUND).await;
    }

    let dir = tempfile::tempdir().unwrap();
    let mut cfg = config(dir.path());
    cfg.config.users.push(user());
    let app = router(AppState::new(&cfg).unwrap());
    for path in RESOURCE_POSTS {
        send(&app, post(path), "", StatusCode::UNAUTHORIZED).await;
        send(&app, post(path), hash.clone(), StatusCode::UNAUTHORIZED).await;
    }
}

const FILE_POST: &str = "/items/01M9SY6DNVZS8JAG15ZS5YMNRZ/files";
const BOUNDARY: &str = "fake-boundary-security";

fn blobs_entries(root: &Path) -> usize {
    std::fs::read_dir(root.join("blobs")).map_or(0, Iterator::count)
}

fn upload(path: &str) -> Builder {
    Request::post(path)
        .header(header::HOST, "localhost:7890")
        .header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={BOUNDARY}"),
        )
}

fn field(name: &str, value: &str) -> String {
    format!("--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n")
}

fn file_part(data: &str) -> String {
    format!(
        "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"fake.txt\"\r\n\r\n{data}\r\n--{BOUNDARY}--\r\n"
    )
}

#[tokio::test]
async fn file_upload_post_needs_a_session_the_same_site_a_multipart_body_and_the_csrf_part_first() {
    let dir = tempfile::tempdir().unwrap();
    let app = router(AppState::new(&config(dir.path())).unwrap());
    let session = cookie(&accessible(&app, get("/items")).await);
    let token = csrf(accessible(&app, get("/items").header(header::COOKIE, &session)).await).await;
    let same_site = |request: Builder| {
        request
            .header(header::COOKIE, &session)
            .header("sec-fetch-site", "same-origin")
    };
    let hash = field("hash", &Hash::of(b"fake version").to_string());
    let file = file_part("fake file bytes");
    let bodies = [
        // an empty body, no csrf part, a wrong one, a longer one, and csrf after the hash
        String::new(),
        format!("{hash}{file}"),
        format!("{}{hash}{file}", field("csrf", "fake-wrong")),
        format!("{}{hash}{file}", field("csrf", &format!("{token}x"))),
        format!("{hash}{}{file}", field("csrf", &token)),
    ];
    for body in bodies {
        send(
            &app,
            same_site(upload(FILE_POST)),
            body,
            StatusCode::FORBIDDEN,
        )
        .await;
    }
    let valid = format!("{}{hash}{file}", field("csrf", &token));
    send(
        &app,
        upload(FILE_POST).header(header::COOKIE, &session),
        valid.clone(),
        StatusCode::FORBIDDEN,
    )
    .await;
    send(
        &app,
        same_site(upload(FILE_POST)).header("sec-fetch-site", "cross-site"),
        valid.clone(),
        StatusCode::FORBIDDEN,
    )
    .await;
    send(
        &app,
        same_site(upload(FILE_POST)).header("origin", "http://elsewhere.test:7890"),
        valid.clone(),
        StatusCode::FORBIDDEN,
    )
    .await;
    // A URL-encoded body is the wrong type for this route even with a good token.
    send(
        &app,
        same_site(post(FILE_POST)),
        format!("csrf={token}&hash={}", Hash::of(b"fake version")),
        StatusCode::UNSUPPORTED_MEDIA_TYPE,
    )
    .await;
    // Past the guards the store decides: this one has no such item.
    send(
        &app,
        same_site(upload(FILE_POST)),
        valid,
        StatusCode::NOT_FOUND,
    )
    .await;
    assert_eq!(
        blobs_entries(dir.path()),
        0,
        "no guard made a temporary file"
    );

    let dir = tempfile::tempdir().unwrap();
    let mut cfg = config(dir.path());
    cfg.config.users.push(user());
    let app = router(AppState::new(&cfg).unwrap());
    send(&app, upload(FILE_POST), "", StatusCode::UNAUTHORIZED).await;
    send(
        &app,
        upload(FILE_POST),
        format!("{hash}{file}"),
        StatusCode::UNAUTHORIZED,
    )
    .await;
    assert_eq!(blobs_entries(dir.path()), 0);
}

#[tokio::test]
async fn safe_session_survives_restart_and_logout_revokes_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = config(dir.path());
    cfg.config.users.push(user());
    cfg.config.base_url = Some("https://fixture.test".into());
    let app = router(AppState::new(&cfg).unwrap());
    let redirect = send(&app, get("/tree"), "", StatusCode::SEE_OTHER).await;
    assert_eq!(redirect.headers()[header::LOCATION], "/login?next=%2Ftree");
    send(&app, post("/items"), "", StatusCode::UNAUTHORIZED).await;
    let redirect = send(&app, get("/items"), "", StatusCode::SEE_OTHER).await;
    assert_eq!(redirect.headers()[header::LOCATION], "/login?next=%2Fitems");
    send(&app, get(PEEK), "", StatusCode::UNAUTHORIZED).await;
    let redirect = send(&app, get(WIDER_VIEW), "", StatusCode::SEE_OTHER).await;
    assert_eq!(
        redirect.headers()[header::LOCATION],
        "/login?next=%2Fitems%2F01M9SY6DNVZS8JAG15ZS5YMNRZ%2Fmove"
    );
    send(
        &app,
        post("/workflows/any/preview"),
        "",
        StatusCode::UNAUTHORIZED,
    )
    .await;
    let redirect = send(&app, get(STAGE_PAGE), "", StatusCode::SEE_OTHER).await;
    assert_eq!(
        redirect.headers()[header::LOCATION],
        "/login?next=%2Fitems%2F01M9SY6DNVZS8JAG15ZS5YMNRZ%2Fworkflow"
    );
    for route in [STAGE_PAGE, STAGE_PREVIEW] {
        send(&app, post(route), "", StatusCode::UNAUTHORIZED).await;
    }
    send(&app, get("/login"), "", StatusCode::OK).await;
    let login = "name=fixture&password=fake-fixture-password&next=%2F%2Fforeign.test";
    for (site, expected) in [
        ("cross-site", StatusCode::FORBIDDEN),
        ("same-origin", StatusCode::UNPROCESSABLE_ENTITY),
    ] {
        send(
            &app,
            post("/login").header("sec-fetch-site", site),
            "name=a&name=b",
            expected,
        )
        .await;
    }
    send(
        &app,
        post("/login").header("sec-fetch-site", "cross-site"),
        login,
        StatusCode::FORBIDDEN,
    )
    .await;
    let signed = send(
        &app,
        post("/login").header("sec-fetch-site", "same-origin"),
        login,
        StatusCode::SEE_OTHER,
    )
    .await;
    assert_eq!(signed.headers()[header::LOCATION], "/tree");
    let flags = signed.headers()[header::SET_COOKIE].to_str().unwrap();
    for flag in [
        "HttpOnly",
        "SameSite=Lax",
        "Path=/",
        "Secure",
        "Max-Age=2592000",
    ] {
        assert!(flags.split("; ").any(|s| s == flag));
    }
    let session = cookie(&signed);
    let tree = || get("/items").header(header::COOKIE, &session);
    let token = csrf(accessible(&app, tree()).await).await;
    let file = cfg.store.state_dir().join("sessions.json");
    let disk = std::fs::read_to_string(&file).unwrap();
    assert!(
        !disk.contains(session.split_once('=').unwrap().1)
            && !disk.contains(&token)
            && !disk.contains("fake-fixture-password")
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    }
    drop(app);
    let app = router(AppState::new(&cfg).unwrap());
    assert!(csrf(accessible(&app, tree()).await).await == token);
    let mut events = browser_events(&app, &session).await;
    send(
        &app,
        post("/logout")
            .header(header::COOKIE, &session)
            .header("sec-fetch-site", "same-origin"),
        format!("csrf={token}"),
        StatusCode::SEE_OTHER,
    )
    .await;
    send(&app, tree(), "", StatusCode::SEE_OTHER).await;
    assert!(
        tokio::time::timeout(Duration::from_secs(2), events.next())
            .await
            .unwrap()
            .is_none()
    );
    drop(events);
    drop(app);
    send(
        &router(AppState::new(&cfg).unwrap()),
        tree(),
        "",
        StatusCode::SEE_OTHER,
    )
    .await;
}

async fn browser_events(app: &Router, session: &str) -> axum::body::BodyDataStream {
    let mut events = send(
        app,
        get("/events").header(header::COOKIE, session),
        "",
        StatusCode::OK,
    )
    .await
    .into_body()
    .into_data_stream();
    let hello = events.next().await.unwrap().unwrap();
    assert!(
        std::str::from_utf8(&hello)
            .unwrap()
            .contains("event: hello")
    );
    events
}

#[test]
fn startup_requires_uniform_bounded_hash_cost_and_https_public_url() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = config(dir.path());
    let entry = user();
    cfg.config.users.push(entry.clone());
    for (from, to) in [
        ("m=19456", "m=4000000000"),
        ("t=2", "t=3"),
        ("p=1", "p=2"),
        ("v=19", "v=16"),
    ] {
        cfg.config.users.push(UserEntry {
            name: "other".into(),
            password_hash: entry.password_hash.replace(from, to),
        });
        assert!(
            AppState::new(&cfg)
                .err()
                .unwrap()
                .to_string()
                .contains("hash-password")
        );
        cfg.config.users.pop();
    }
    cfg.config.base_url = Some("http://fixture.test".into());
    assert!(
        AppState::new(&cfg)
            .err()
            .unwrap()
            .to_string()
            .contains("HTTPS")
    );
}

#[tokio::test]
async fn ten_failed_sign_ins_lock_only_that_name() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = config(dir.path());
    cfg.config.users.push(user());
    cfg.config.users.push(UserEntry {
        name: "other".into(),
        ..user()
    });
    let app = router(AppState::new(&cfg).unwrap());
    let login = || post("/login").header("sec-fetch-site", "same-origin");
    for _ in 0..limits::LOGIN_MAX_FAILURES {
        send(
            &app,
            login(),
            "name=fixture&password=fake-wrong",
            StatusCode::UNAUTHORIZED,
        )
        .await;
    }
    send(
        &app,
        login(),
        "name=fixture&password=fake-fixture-password",
        StatusCode::TOO_MANY_REQUESTS,
    )
    .await;
    send(
        &app,
        login(),
        "name=unknown&password=fake-fixture-password",
        StatusCode::UNAUTHORIZED,
    )
    .await;
    send(
        &app,
        login(),
        "name=other&password=fake-fixture-password",
        StatusCode::SEE_OTHER,
    )
    .await;
}

#[tokio::test]
async fn rotation_and_removal_persist_across_credential_rollback() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = config(dir.path());
    cfg.config.users.push(user());
    for users in [vec![user()], vec![]] {
        let app = router(AppState::new(&cfg).unwrap());
        let signed = send(
            &app,
            post("/login").header("sec-fetch-site", "same-origin"),
            "name=fixture&password=fake-fixture-password",
            StatusCode::SEE_OTHER,
        )
        .await;
        let session = cookie(&signed);
        let page = || get("/items").header(header::COOKIE, &session);
        accessible(&app, page()).await;
        drop(app);
        let mut changed = cfg.clone();
        changed.config.users = users;
        let changed_app = router(AppState::new(&changed).unwrap());
        if !changed.config.users.is_empty() {
            send(&changed_app, page(), "", StatusCode::SEE_OTHER).await;
        }
        drop(changed_app);
        let saved: serde_json::Value = serde_json::from_slice(
            &std::fs::read(cfg.store.state_dir().join("sessions.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(saved, serde_json::json!({}));
        send(
            &router(AppState::new(&cfg).unwrap()),
            page(),
            "",
            StatusCode::SEE_OTHER,
        )
        .await;
    }
}

#[tokio::test]
async fn expiry_ends_browser_events_and_invalid_session_data_denies_startup() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = config(dir.path());
    cfg.config.users.push(user());
    let app = router(AppState::new(&cfg).unwrap());
    let signed = send(
        &app,
        post("/login").header("sec-fetch-site", "same-origin"),
        "name=fixture&password=fake-fixture-password",
        StatusCode::SEE_OTHER,
    )
    .await;
    let session = cookie(&signed);
    let page = || get("/items").header(header::COOKIE, &session);
    accessible(&app, page()).await;
    drop(app);

    let path = cfg.store.state_dir().join("sessions.json");
    let mut rows: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    for row in rows.as_object_mut().unwrap().values_mut() {
        row["expires"] = (jiff::Timestamp::now().as_second() + 2).into();
    }
    std::fs::write(&path, serde_json::to_vec(&rows).unwrap()).unwrap();
    {
        let app = router(AppState::new(&cfg).unwrap());
        let mut events = browser_events(&app, &session).await;
        assert!(
            tokio::time::timeout(Duration::from_secs(4), events.next())
                .await
                .unwrap()
                .is_none()
        );
    }
    send(
        &router(AppState::new(&cfg).unwrap()),
        page(),
        "",
        StatusCode::SEE_OTHER,
    )
    .await;
    std::fs::write(&path, b"damaged").unwrap();
    assert!(AppState::new(&cfg).is_err());
}

#[tokio::test]
async fn bearer_extractor_checks_tokens_and_loopback_policy() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = config(dir.path());
    let probe = |cfg: &ServeConfig| {
        Router::new()
            .route(
                "/",
                axum::routing::get(|identity: auth::BearerAuth| async move { identity.actor }),
            )
            .with_state(AppState::new(cfg).unwrap())
    };
    let request = |token: Option<&str>| {
        let mut r = get("/");
        if let Some(t) = token {
            r = r.header(header::AUTHORIZATION, format!("Bearer {t}"));
        }
        r.body(Body::empty()).unwrap()
    };
    let app = probe(&cfg);
    assert_eq!(
        app.oneshot(request(None)).await.unwrap().status(),
        StatusCode::OK
    );
    cfg.config.users.push(user());
    let app = probe(&cfg);
    assert_eq!(
        app.oneshot(request(None)).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    cfg.config.tokens.push(TokenEntry {
        name: "device".into(),
        sha256: Hash::of(b"fake-fixture-token").to_string(),
    });
    let real_router = router(AppState::new(&cfg).unwrap());
    // All wire endpoints are already reachable, but their WP-41 bodies are pending.
    for (method, path) in [
        ("GET", "/api/v1/info"),
        ("GET", "/api/v1/changes"),
        ("GET", "/api/v1/docs/noted.toml"),
        ("PUT", "/api/v1/docs/noted.toml"),
        ("DELETE", "/api/v1/docs/noted.toml"),
        ("GET", "/api/v1/blobs/hash"),
        ("HEAD", "/api/v1/blobs/hash"),
        ("PUT", "/api/v1/blobs/hash"),
        ("GET", "/api/v1/events"),
    ] {
        let request = || {
            Request::builder()
                .method(method)
                .uri(path)
                .header(header::HOST, "localhost")
        };
        send(&real_router, request(), "", StatusCode::UNAUTHORIZED).await;
    }
    accessible(
        &real_router,
        get("/api/v1/info").header(header::AUTHORIZATION, "Bearer fake-fixture-token"),
    )
    .await;
    drop(real_router);
    let app = probe(&cfg);
    for token in [None, Some("fake-wrong")] {
        assert_eq!(
            app.clone().oneshot(request(token)).await.unwrap().status(),
            StatusCode::UNAUTHORIZED
        );
    }
    assert_eq!(
        text(
            app.oneshot(request(Some("fake-fixture-token")))
                .await
                .unwrap()
        )
        .await,
        "device"
    );
}

#[tokio::test]
async fn events_deliver_writes_from_an_independent_store_handle() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = config(dir.path());
    let state = AppState::new(&cfg).unwrap();
    let other = Store::open(dir.path()).unwrap();
    let new_item = noted_core::ops::NewItem {
        title: "fixture".into(),
        ..Default::default()
    };
    // This write lands between initial indexing and starting the router's feed.
    let (id, _) =
        noted_core::ops::create_item(&other, &state.index().await.unwrap(), new_item, "fixture")
            .unwrap();
    let app = router(state.clone());
    let res = send(&app, get("/events"), "", StatusCode::OK).await;
    let mut body = res.into_body().into_data_stream();
    // No polling the body before the write: subscription is ready at response time.
    let path = DocPath::parse("items/01JD0000000000000000000000.events.jsonl").unwrap();
    let change = other
        .write(&path, b"{}\n", Expect::Absent, "fixture")
        .unwrap();
    let hello = body.next().await.unwrap().unwrap();
    assert!(
        std::str::from_utf8(&hello)
            .unwrap()
            .contains("event: hello")
    );
    tokio::time::timeout(Duration::from_secs(7), async {
        loop {
            let data = body.next().await.unwrap().unwrap();
            let event = std::str::from_utf8(&data).unwrap();
            assert!(event.contains("event: changed"));
            if event.contains(&path.to_string()) {
                assert!(event.contains(&format!("\"seq\":{}", change.seq)));
                break;
            }
        }
    })
    .await
    .unwrap();
    assert!(state.index().await.unwrap().get(&id).is_some());
}

#[tokio::test]
async fn shutdown_closes_events_and_drains_or_bounds_pending_requests() {
    use tokio::{
        io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
        net::TcpStream,
        time::timeout,
    };
    for finish_upload in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let server = noted_server::start(config(dir.path())).await.unwrap();
        let addr = server.local_addr();
        let mut events = BufReader::new(TcpStream::connect(addr).await.unwrap());
        events
            .get_mut()
            .write_all(b"GET /events HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();
        let mut line = String::new();
        loop {
            line.clear();
            assert!(
                timeout(Duration::from_secs(2), events.read_line(&mut line))
                    .await
                    .unwrap()
                    .unwrap()
                    > 0
            );
            if line.contains("event: hello") {
                break;
            }
        }
        let mut upload = BufReader::new(TcpStream::connect(addr).await.unwrap());
        upload.get_mut().write_all(b"POST /login HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/x-www-form-urlencoded\r\nSec-Fetch-Site: same-origin\r\nContent-Length: 3\r\nExpect: 100-continue\r\n\r\n").await.unwrap();
        line.clear();
        timeout(Duration::from_secs(2), upload.read_line(&mut line))
            .await
            .unwrap()
            .unwrap();
        assert!(line.contains("100 Continue"));
        let start = tokio::time::Instant::now();
        let stop = tokio::spawn(server.shutdown());
        timeout(Duration::from_secs(2), events.read_to_end(&mut Vec::new()))
            .await
            .unwrap()
            .unwrap();
        assert!(!stop.is_finished());
        assert!(TcpStream::connect(addr).await.is_err());
        if finish_upload {
            upload.get_mut().write_all(b"a=b").await.unwrap();
        }
        timeout(limits::SHUTDOWN_GRACE + Duration::from_secs(2), stop)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let mut result = String::new();
        timeout(Duration::from_secs(2), upload.read_to_string(&mut result))
            .await
            .unwrap()
            .unwrap();
        if finish_upload {
            assert!(
                result.contains("401 Unauthorized") && start.elapsed() < limits::SHUTDOWN_GRACE
            );
        } else {
            assert!(start.elapsed() >= limits::SHUTDOWN_GRACE);
        }
    }
}

#[test]
fn running_server_leaves_the_callers_blocking_pool_available() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .max_blocking_threads(1)
        .build()
        .unwrap();
    runtime.block_on(async {
        let server = noted_server::start(config(dir.path())).await.unwrap();
        tokio::time::timeout(Duration::from_secs(2), tokio::task::spawn_blocking(|| ()))
            .await
            .unwrap()
            .unwrap();
        server.shutdown().await.unwrap();
    });
}

#[tokio::test]
async fn abandoned_store_job_releases_session_ownership_before_it_finishes() {
    use tokio::{sync::oneshot, time::timeout};

    let dir = tempfile::tempdir().unwrap();
    let cfg = config(dir.path());
    let state = AppState::new(&cfg).unwrap();
    let (entered, started) = oneshot::channel();
    let (finished, result) = oneshot::channel();
    // Dropping the sole sender also unblocks the worker if an assertion fails.
    let (release, gate) = std::sync::mpsc::channel::<()>();
    let request = tokio::spawn(async move {
        state
            .blocking(move |store, _| {
                let _ = entered.send(());
                let _ = gate.recv();
                let _ = finished.send(store.head_seq());
            })
            .await;
    });
    timeout(Duration::from_secs(2), started)
        .await
        .unwrap()
        .unwrap();
    // Grace expiry drops the HTTP request; spawn_blocking cannot cancel its job.
    request.abort();
    assert!(request.await.unwrap_err().is_cancelled());

    let replacement = timeout(Duration::from_secs(2), noted_server::start(cfg.clone()))
        .await
        .unwrap()
        .unwrap();
    assert!(
        AppState::new(&cfg)
            .err()
            .unwrap()
            .to_string()
            .contains("another server owns")
    );
    drop(release);
    assert_eq!(
        timeout(Duration::from_secs(2), result)
            .await
            .unwrap()
            .unwrap(),
        cfg.store.head_seq()
    );
    replacement.shutdown().await.unwrap();
    noted_server::start(cfg)
        .await
        .unwrap()
        .shutdown()
        .await
        .unwrap();
}
