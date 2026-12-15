//! The embedded assets, served from `/static/{name}` with a content-hash ETag and
//! `Cache-Control: no-cache` (D14).

// Stub of WP-00: WP-30 implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use axum::extract::Path;
use axum::http::HeaderMap;
use axum::response::Response;

/// One embedded file.
#[derive(Debug, Clone, Copy)]
pub struct Asset {
    /// The name in the URL.
    pub name: &'static str,
    /// The `Content-Type`.
    pub media_type: &'static str,
    /// The bytes.
    pub bytes: &'static [u8],
}

/// Every embedded file.
pub const ASSETS: [Asset; 4] = [
    Asset {
        name: "app.css",
        media_type: "text/css; charset=utf-8",
        bytes: include_bytes!("../assets/app.css"),
    },
    Asset {
        name: "app.js",
        media_type: "text/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/app.js"),
    },
    Asset {
        name: "manifest.webmanifest",
        media_type: "application/manifest+json",
        bytes: include_bytes!("../assets/manifest.webmanifest"),
    },
    Asset {
        name: "icon.svg",
        media_type: "image/svg+xml",
        bytes: include_bytes!("../assets/icon.svg"),
    },
];

/// `GET /static/{name}`: the asset, or 304 when `If-None-Match` holds its ETag, or 404.
/// Needs no sign-in (the sign-in page uses the stylesheet).
pub async fn asset(Path(name): Path<String>, headers: HeaderMap) -> Response {
    todo!()
}
