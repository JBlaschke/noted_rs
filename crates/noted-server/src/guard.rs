//! Checks and headers that apply to every request (§10.1): the Host allowlist, the
//! cross-site check and the security headers.

// Stub of WP-00: WP-30 implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use axum::extract::{Request, State};
use axum::http::HeaderMap;
use axum::middleware::Next;
use axum::response::Response;

use crate::app::AppState;

/// Middleware: answers 403 unless the `Host` header is allowed (§10.1).
pub async fn host_check(State(state): State<AppState>, req: Request, next: Next) -> Response {
    todo!()
}

/// Middleware: adds `X-Content-Type-Options`, `X-Frame-Options`, `Referrer-Policy` and
/// `Content-Security-Policy` to every response that does not set them itself.
pub async fn security_headers(req: Request, next: Next) -> Response {
    todo!()
}

/// Whether `host` (a `Host` header value, with or without port) may be served. `allowed`
/// holds the bind host, the host of `base_url` and the extra names; on a loopback bind
/// `localhost`, `127.0.0.1`, `[::1]` and `*.localhost` are allowed too.
pub fn host_allowed(host: &str, allowed: &[String], loopback: bool) -> bool {
    todo!()
}

/// Whether a request is not cross-site: `Sec-Fetch-Site` is `same-origin` or `none`, or,
/// without that header, `Origin` matches `Host`.
pub fn same_site(headers: &HeaderMap) -> bool {
    todo!()
}
