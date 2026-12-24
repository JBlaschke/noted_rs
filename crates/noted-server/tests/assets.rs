//! Check the bytes and validators returned by the public static routes.
use axum::{
    Router,
    body::{Body, to_bytes},
    http::{HeaderMap, Method, Request, StatusCode, header},
};
use noted_core::{Hash, Store};
use noted_server::{AppState, ServeConfig, router};
use std::{fs, path::Path};
use tower::ServiceExt;

fn app() -> (tempfile::TempDir, Router) {
    let dir = tempfile::tempdir().unwrap();
    let state = AppState::new(&ServeConfig {
        store: Store::init(dir.path(), "Static files").unwrap(),
        bind: "127.0.0.1:0".into(),
        config: Default::default(),
        allow_hosts: vec![],
        open_browser: false,
    })
    .unwrap();
    (dir, router(state))
}

async fn request(
    app: &Router,
    method: Method,
    name: &str,
    offer: Option<&str>,
    validator: Option<&str>,
) -> (StatusCode, HeaderMap, Vec<u8>) {
    let mut req = Request::builder()
        .method(method)
        .uri(format!("/static/{name}"))
        .header(header::HOST, "localhost");
    if let Some(offer) = offer {
        req = req.header(header::ACCEPT_ENCODING, offer);
    }
    if let Some(tag) = validator {
        req = req.header(header::IF_NONE_MATCH, tag);
    }
    let response = app
        .clone()
        .oneshot(req.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let (parts, body) = response.into_parts();
    (
        parts.status,
        parts.headers,
        to_bytes(body, usize::MAX).await.unwrap().to_vec(),
    )
}

fn file(name: &str) -> Vec<u8> {
    fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("assets")
            .join(name),
    )
    .unwrap()
}

#[tokio::test]
async fn editor_get_head_and_conditionals_select_the_same_representation() {
    let (_dir, app) = app();
    for (offer, encoding, filename) in [
        (None, None, "editor.js"),
        (Some("br"), Some("br"), "editor.js.br"),
        (Some("gzip"), Some("gzip"), "editor.js.gz"),
        (Some("gzip, BR;q=0.1"), Some("br"), "editor.js.br"),
        (Some("br;q=0, *"), Some("gzip"), "editor.js.gz"),
        (Some("br, gzip, br;q=0"), Some("gzip"), "editor.js.gz"),
        (Some("br;q=0, gzip;q=0.000"), None, "editor.js"),
    ] {
        let bytes = file(filename);
        let tag = format!("\"{}\"", Hash::of(&bytes));
        let other = if encoding.is_some() {
            "editor.js"
        } else {
            "editor.js.br"
        };
        let other_tag = format!("\"{}\"", Hash::of(&file(other)));
        let weak = format!("W/{tag}");
        for method in [Method::GET, Method::HEAD] {
            for (validator, cached) in [
                (None, false),
                (Some(weak.as_str()), true),
                (Some(other_tag.as_str()), false),
            ] {
                let (status, headers, body) =
                    request(&app, method.clone(), "editor.js", offer, validator).await;
                assert_eq!(status, if cached { 304 } else { 200 });
                assert_eq!(headers[header::ETAG], tag);
                assert_eq!(headers[header::VARY], "Accept-Encoding");
                assert_eq!(headers[header::CACHE_CONTROL], "no-cache");
                assert_eq!(
                    headers
                        .get(header::CONTENT_ENCODING)
                        .map(|v| v.to_str().unwrap()),
                    encoding
                );
                if !cached {
                    assert_eq!(
                        headers[header::CONTENT_TYPE],
                        "text/javascript; charset=utf-8"
                    );
                    assert_eq!(headers[header::CONTENT_LENGTH], bytes.len().to_string());
                }
                if cached || method == Method::HEAD {
                    assert!(body.is_empty());
                } else {
                    assert!(body == bytes, "{filename}");
                }
            }
        }
    }
    assert_eq!(
        request(&app, Method::GET, "editor.js", Some("*;q=0"), None)
            .await
            .0,
        406
    );
}

#[tokio::test]
async fn identity_only_asset_varies_even_on_revalidation_or_refusal() {
    let (_dir, app) = app();
    let bytes = file("icon.svg");
    let tag = format!("\"{}\"", Hash::of(&bytes));
    for method in [Method::GET, Method::HEAD] {
        for (offer, validator, expected) in [
            ("gzip", None, 200),
            ("identity", Some(tag.as_str()), 304),
            ("gzip, identity;q=0", Some(tag.as_str()), 406),
        ] {
            let (status, headers, body) =
                request(&app, method.clone(), "icon.svg", Some(offer), validator).await;
            assert_eq!(status, expected);
            assert_eq!(headers[header::VARY], "Accept-Encoding");
            assert_eq!(headers[header::CACHE_CONTROL], "no-cache");
            assert!(!headers.contains_key(header::CONTENT_ENCODING));
            if expected != 406 {
                assert_eq!(headers[header::ETAG], tag);
            }
            if expected == 200 && method == Method::GET {
                assert_eq!(body, bytes);
            } else {
                assert!(body.is_empty());
            }
        }
    }
}

#[tokio::test]
async fn plain_assets_serve_their_source_files_in_order() {
    let (_dir, app) = app();
    for (name, sources) in [
        (
            "app.css",
            &[
                "css/base.css",
                "css/board.css",
                "css/item.css",
                "css/stages.css",
                "css/tree.css",
                "css/items.css",
                "css/parents.css",
                "css/pages.css",
                "css/workflows.css",
                "css/labels.css",
                "css/editor.css",
                "css/syntax.css",
            ][..],
        ),
        (
            "app.js",
            &[
                "js/core.js",
                "js/ui.js",
                "js/board.js",
                "js/item.js",
                "js/items.js",
                "js/dag.js",
                "js/parents.js",
            ],
        ),
        ("editor-glue.js", &["editor-glue.js"]),
        ("icon.svg", &["icon.svg"]),
        ("manifest.webmanifest", &["manifest.webmanifest"]),
    ] {
        let expected: Vec<_> = sources.iter().flat_map(|s| file(s)).collect();
        let (status, headers, body) =
            request(&app, Method::GET, name, Some("gzip, br"), None).await;
        assert_eq!(status, 200);
        assert!(!headers.contains_key(header::CONTENT_ENCODING));
        assert!(expected == body, "{name}");
        assert_eq!(headers[header::ETAG], format!("\"{}\"", Hash::of(&body)));
    }
}
