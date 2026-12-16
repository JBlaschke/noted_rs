//! The embedded assets, served from `/static/{name}` with a content-hash ETag and
//! `Cache-Control: no-cache` (D14).

use axum::extract::Path;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};

/// One embedded file.
#[derive(Debug, Clone, Copy)]
pub struct Asset {
    /// The name in the URL.
    pub name: &'static str,
    /// The `Content-Type`.
    pub media_type: &'static str,
    /// The bytes.
    pub bytes: &'static [u8],
    /// Gzip representation, when precompressed.
    pub gzip: Option<&'static [u8]>,
    /// Brotli representation, when precompressed.
    pub br: Option<&'static [u8]>,
}

/// Every embedded file.
pub const ASSETS: [Asset; 6] = [
    Asset {
        name: "app.css",
        gzip: None,
        br: None,
        media_type: "text/css; charset=utf-8",
        bytes: concat!(
            include_str!("../assets/css/base.css"),
            include_str!("../assets/css/board.css"),
            include_str!("../assets/css/item.css"),
            include_str!("../assets/css/stages.css"),
            include_str!("../assets/css/tree.css"),
            include_str!("../assets/css/pages.css"),
            include_str!("../assets/css/labels.css"),
            include_str!("../assets/css/editor.css"),
            include_str!("../assets/css/syntax.css"),
        )
        .as_bytes(),
    },
    Asset {
        name: "app.js",
        gzip: None,
        br: None,
        media_type: "text/javascript; charset=utf-8",
        bytes: concat!(
            include_str!("../assets/js/core.js"),
            include_str!("../assets/js/board.js"),
            include_str!("../assets/js/item.js"),
        )
        .as_bytes(),
    },
    Asset {
        name: "editor.js",
        media_type: "text/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/editor.js"),
        gzip: Some(include_bytes!("../assets/editor.js.gz")),
        br: Some(include_bytes!("../assets/editor.js.br")),
    },
    Asset {
        name: "editor-glue.js",
        media_type: "text/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/editor-glue.js"),
        gzip: None,
        br: None,
    },
    Asset {
        name: "manifest.webmanifest",
        gzip: None,
        br: None,
        media_type: "application/manifest+json",
        bytes: include_bytes!("../assets/manifest.webmanifest"),
    },
    Asset {
        name: "icon.svg",
        gzip: None,
        br: None,
        media_type: "image/svg+xml",
        bytes: include_bytes!("../assets/icon.svg"),
    },
];

/// `GET /static/{name}`: the asset, or 304 when `If-None-Match` holds its ETag, or 404.
/// Needs no sign-in (the sign-in page uses the stylesheet).
pub async fn asset(Path(name): Path<String>, headers: HeaderMap) -> Response {
    let Some(asset) = ASSETS.iter().find(|a| a.name == name) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let etag = format!("\"{}\"", noted_core::Hash::of(asset.bytes));
    let cached = headers
        .get_all(header::IF_NONE_MATCH)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|s| s.split(','))
        .map(str::trim)
        .any(|s| s == "*" || s.trim_start_matches("W/") == etag);
    let mut res = if cached {
        StatusCode::NOT_MODIFIED.into_response()
    } else {
        ([(header::CONTENT_TYPE, asset.media_type)], asset.bytes).into_response()
    };
    res.headers_mut()
        .insert(header::ETAG, etag.parse().expect("quoted hex"));
    res.headers_mut().insert(
        header::CACHE_CONTROL,
        "no-cache".parse().expect("static header"),
    );
    res
}
