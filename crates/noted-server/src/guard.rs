//! Checks and headers that apply to every request (§10.1): the Host allowlist, the
//! cross-site check and the security headers.

use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, uri::Authority};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use crate::app::AppState;

/// Middleware: answers 403 unless the `Host` header is allowed (§10.1).
pub async fn host_check(State(state): State<AppState>, req: Request, next: Next) -> Response {
    let allowed = single(req.headers(), "host").is_some_and(|host| {
        host_allowed(host, state.hosts(), state.loopback())
            || state.origin().is_some_and(|origin| {
                authority(host).is_some_and(|a| same_authority(&a, origin, 443))
            })
    });
    if !allowed {
        return StatusCode::FORBIDDEN.into_response();
    }
    next.run(req).await
}

/// Middleware: adds `X-Content-Type-Options`, `X-Frame-Options`, `Referrer-Policy` and
/// `Content-Security-Policy` to every response that does not set them itself.
pub async fn security_headers(req: Request, next: Next) -> Response {
    let mut response = next.run(req).await;
    for (name, value) in [
        ("x-content-type-options", "nosniff"),
        ("x-frame-options", "DENY"),
        ("referrer-policy", "same-origin"),
        ("content-security-policy", "default-src 'self'"),
    ] {
        response
            .headers_mut()
            .entry(name)
            .or_insert(HeaderValue::from_static(value));
    }
    response
}

/// Whether `host` (a `Host` header value, with or without port) may be served. `allowed`
/// holds the bind host, the host of `base_url` and the extra names; on a loopback bind
/// `localhost`, `127.0.0.1`, `[::1]` and `*.localhost` are allowed too.
pub fn host_allowed(host: &str, allowed: &[String], loopback: bool) -> bool {
    let Some(authority) = authority(host) else {
        return false;
    };
    let name = authority.host().to_ascii_lowercase();
    (loopback
        && (matches!(name.as_str(), "localhost" | "127.0.0.1" | "[::1]")
            || name.ends_with(".localhost")))
        || allowed.iter().filter_map(|a| self::authority(a)).any(|a| {
            a.host().eq_ignore_ascii_case(&name)
                && (a.port().is_none() || a.port_u16() == authority.port_u16())
        })
}

pub(crate) fn local_authority(host: &str) -> bool {
    authority(host).is_some_and(|a| {
        let name = a.host().to_ascii_lowercase();
        name == "localhost"
            || name.ends_with(".localhost")
            || name
                .trim_matches(['[', ']'])
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.is_loopback())
    })
}

pub(crate) fn https_authority(base: &str) -> Option<Authority> {
    // Validate the origin shape before URL parsing can discard userinfo, a dot path or whitespace.
    let (scheme, rest) = base.split_once("://")?;
    let raw = rest.strip_suffix('/').unwrap_or(rest);
    if !scheme.eq_ignore_ascii_case("https")
        || raw.is_empty()
        || raw.ends_with(':')
        || raw.contains(['/', '\\', '@', '?', '#'])
        || raw.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return None;
    }
    let url = url::Url::parse(base).ok()?;
    authority(&url[url::Position::BeforeHost..url::Position::AfterPort])
}

fn same_authority(a: &Authority, b: &Authority, default_port: u16) -> bool {
    a.host().eq_ignore_ascii_case(b.host())
        && a.port_u16().unwrap_or(default_port) == b.port_u16().unwrap_or(default_port)
}

pub(crate) fn authority(host: &str) -> Option<Authority> {
    let a: Authority = host.parse().ok()?;
    let suffix = host.strip_prefix(a.host())?;
    if !(suffix.is_empty()
        || suffix.strip_prefix(':').is_some_and(|s| {
            !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) && s.parse::<u16>().is_ok()
        }))
    {
        return None;
    }
    let h = a.host();
    if let Some(ip) = h.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        ip.parse::<std::net::Ipv6Addr>().ok()?;
    } else if !h.split('.').all(|label| {
        !label.is_empty()
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    }) {
        return None;
    }
    Some(a)
}

fn single<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let mut values = headers.get_all(name).iter();
    let value = values.next()?.to_str().ok()?;
    values.next().is_none().then_some(value)
}

/// Whether a request is not cross-site: `Sec-Fetch-Site` is `same-origin` or `none`, or,
/// without that header, `Origin` matches `Host`.
pub fn same_site(headers: &HeaderMap) -> bool {
    if headers.contains_key("sec-fetch-site") {
        return matches!(
            single(headers, "sec-fetch-site"),
            Some("same-origin" | "none")
        );
    }
    let Some(host) = single(headers, "host").and_then(authority) else {
        return false;
    };
    let Some(origin) = single(headers, "origin") else {
        return false;
    };
    let Some((scheme, from)) = origin.split_once("://") else {
        return false;
    };
    let default_port = match scheme.to_ascii_lowercase().as_str() {
        "http" => 80,
        "https" => 443,
        _ => return false,
    };
    authority(from).is_some_and(|from| same_authority(&from, &host, default_port))
}

pub(crate) fn request_same_site(state: &AppState, headers: &HeaderMap) -> bool {
    if !same_site(headers) {
        return false;
    }
    if !headers.contains_key("origin") {
        return true;
    }
    // If both browser signals are present, require both to agree. The public
    // scheme is configured explicitly; forwarded headers are untrusted.
    let mut origin_only = headers.clone();
    origin_only.remove("sec-fetch-site");
    let scheme = if state.origin().is_some() {
        "https"
    } else {
        "http"
    };
    same_site(&origin_only)
        && single(headers, "origin")
            .and_then(|v| v.split_once("://"))
            .is_some_and(|(s, _)| s.eq_ignore_ascii_case(scheme))
}
