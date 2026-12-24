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
            include_str!("../assets/css/items.css"),
            include_str!("../assets/css/parents.css"),
            include_str!("../assets/css/pages.css"),
            include_str!("../assets/css/workflows.css"),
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
            include_str!("../assets/js/ui.js"),
            include_str!("../assets/js/board.js"),
            include_str!("../assets/js/item.js"),
            include_str!("../assets/js/items.js"),
            include_str!("../assets/js/dag.js"),
            include_str!("../assets/js/parents.js"),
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

// Explicit codings take precedence over a wildcard, including explicit refusals.
fn allowed(headers: &HeaderMap, coding: &str) -> bool {
    let mut explicit = false;
    let mut wildcard = None;
    for entry in headers
        .get_all(header::ACCEPT_ENCODING)
        .iter()
        .filter_map(|h| h.to_str().ok())
        .flat_map(|s| s.split(','))
    {
        let mut parts = entry.split(';').map(str::trim);
        let name = parts.next().unwrap_or_default();
        let positive = parts.next().is_none_or(|param| {
            param.split_once('=').is_some_and(|(key, value)| {
                key.trim().eq_ignore_ascii_case("q")
                    && value
                        .trim()
                        .parse::<f32>()
                        .is_ok_and(|q| q > 0.0 && q <= 1.0)
            })
        });
        if name.eq_ignore_ascii_case(coding) {
            if !positive {
                return false;
            }
            explicit = true;
        }
        if name == "*" {
            wildcard = Some(wildcard.unwrap_or(true) && positive);
        }
    }
    explicit || wildcard.unwrap_or(coding == "identity")
}

/// `GET /static/{name}`: the negotiated asset, or 304 when its validator matches.
/// Needs no sign-in (the sign-in page uses the stylesheet).
pub async fn asset(Path(name): Path<String>, headers: HeaderMap) -> Response {
    let Some(asset) = ASSETS.iter().find(|a| a.name == name) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let selected = [
        ("br", asset.br),
        ("gzip", asset.gzip),
        ("identity", Some(asset.bytes)),
    ]
    .into_iter()
    .find_map(|(name, bytes)| {
        bytes
            .filter(|_| allowed(&headers, name))
            .map(|bytes| (name, bytes))
    });
    let Some((encoding, bytes)) = selected else {
        return (
            StatusCode::NOT_ACCEPTABLE,
            [
                (header::VARY, "Accept-Encoding"),
                (header::CACHE_CONTROL, "no-cache"),
            ],
        )
            .into_response();
    };
    let etag = format!("\"{}\"", noted_core::Hash::of(bytes));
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
        ([(header::CONTENT_TYPE, asset.media_type)], bytes).into_response()
    };
    if encoding != "identity" {
        res.headers_mut().insert(
            header::CONTENT_ENCODING,
            axum::http::HeaderValue::from_static(encoding),
        );
    }
    res.headers_mut().insert(
        header::VARY,
        axum::http::HeaderValue::from_static("Accept-Encoding"),
    );
    res.headers_mut()
        .insert(header::ETAG, etag.parse().expect("quoted hex"));
    res.headers_mut().insert(
        header::CACHE_CONTROL,
        "no-cache".parse().expect("static header"),
    );
    res
}
