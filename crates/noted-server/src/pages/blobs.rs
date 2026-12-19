//! Serving archived artefacts: `GET /blobs/{sha256}` with the rules at the end of §8.

use axum::extract::State;
use axum::http::{HeaderMap, HeaderValue, Method, Uri, header};
use axum::response::{IntoResponse, Response};
use noted_core::{Hash, StoreError};

use crate::api::{ApiError, blob_response};
use crate::app::AppState;
use crate::auth::SignedIn;
use crate::pages::layout::PageError;

/// `GET /blobs/{sha256}`: the blob with `Content-Security-Policy: sandbox`, `nosniff` and the
/// stored media type; supports `Range`; 404 for a malformed or unknown hash.
pub async fn blob(
    State(state): State<AppState>,
    _: SignedIn,
    uri: Uri,
    method: Method,
    headers: HeaderMap,
) -> Result<Response, PageError> {
    // Use the raw segment so percent-encoded aliases are not accepted.
    let hash: Hash = uri
        .path()
        .rsplit('/')
        .next()
        .and_then(|segment| segment.parse().ok())
        .ok_or(PageError::NotFound)?;

    let has_remote = state.has_remote();
    let upstream = state.remote_resolver();
    state
        .blocking(move |store, _| {
            let file = match store.open_blob(&hash) {
                Ok(Some(file)) => file,
                local @ (Ok(None)
                | Err(StoreError::BlobMismatch { .. } | StoreError::TooLarge { .. })) => {
                    use noted_core::config::{BlobPolicy, LocalConfig};
                    if !has_remote
                        || !LocalConfig::load(store.dir())
                            .map_err(std::io::Error::other)
                            .map_err(StoreError::from)?
                            .remote
                            .is_some_and(|r| r.blobs == BlobPolicy::Lazy)
                        || store.blob_meta(&hash)?.is_none()
                    {
                        return Err(local
                            .err()
                            .map(PageError::from)
                            .unwrap_or(PageError::NotFound));
                    }
                    if !noted_sync::remote::fetch_blob(store, upstream(store)?.as_ref(), &hash)? {
                        return Err(PageError::NotFound);
                    }
                    store.open_blob(&hash)?.ok_or(PageError::NotFound)?
                }
                Err(e) => return Err(e.into()),
            };
            let mut response = match blob_response(file, &method, &headers) {
                Ok(response) => response,
                Err(ApiError::Store(error)) => return Err(error.into()),
                Err(error) => return Ok(error.into_response()),
            };
            response.headers_mut().insert(
                header::CONTENT_SECURITY_POLICY,
                HeaderValue::from_static("sandbox; default-src 'none'; form-action 'none'; img-src data:; font-src data:; media-src data:; style-src 'unsafe-inline' data:"),
            );
            if response.status().is_success() {
                let meta = match store.blob_meta(&hash) {
                    Ok(meta) => meta,
                    Err(StoreError::Invalid { .. } | StoreError::TooLarge { .. }) => None,
                    Err(error) => return Err(error.into()),
                };
                let media_type = meta.as_ref().map(|meta| meta.media_type.as_str());
                let (content_type, inline) = presentation(media_type);
                let name = meta.as_ref().and_then(|meta| meta.file_name.as_deref());
                let headers = response.headers_mut();
                headers.insert(header::CONTENT_TYPE, content_type);
                if let Some(disposition) = disposition(name, inline) {
                    headers.insert(header::CONTENT_DISPOSITION, disposition);
                }
            }
            Ok(response)
        })
        .await
}

/// The types that the browser shows instead of saving (§8 "Files"), always in the sandbox.
/// `image/svg+xml` and every other `image/*` outside this list are downloads: an image format
/// that can carry script is not shown, whatever the sandbox does.
const SHOWN: [&str; 7] = [
    "application/pdf",
    "image/png",
    "image/jpeg",
    "image/gif",
    "image/webp",
    "text/plain",
    "text/html",
];

fn presentation(media_type: Option<&str>) -> (HeaderValue, bool) {
    // Store validates the parameter-free type/subtype syntax. Wildcards are not concrete types.
    if let Some(media_type) = media_type.filter(|value| !value.contains('*'))
        && let Ok(value) = HeaderValue::from_str(media_type)
    {
        let inline = SHOWN
            .iter()
            .any(|shown| media_type.eq_ignore_ascii_case(shown));
        return (value, inline);
    }
    (HeaderValue::from_static("application/octet-stream"), false)
}

/// The `Content-Disposition` of a blob: with a name, `inline` or `attachment` and the name as
/// `filename*` only (§4.6); without one, nothing for a shown type and `attachment` otherwise,
/// as before names were kept. The name is cleaned again because a description may come from a
/// peer or a hand edit.
fn disposition(name: Option<&str>, inline: bool) -> Option<HeaderValue> {
    let Some(name) = name else {
        return (!inline).then(|| HeaderValue::from_static("attachment"));
    };
    let kind = if inline { "inline" } else { "attachment" };
    let encoded = encode_name(&noted_core::ops::clean_file_name(name));
    HeaderValue::from_str(&format!("{kind}; filename*=UTF-8''{encoded}")).ok()
}

/// Percent-encodes every byte outside the RFC 8187 `attr-char` set.
fn encode_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for byte in name.bytes() {
        if byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'!' | b'#' | b'$' | b'&' | b'+' | b'-' | b'.' | b'^' | b'_' | b'`' | b'|' | b'~'
            )
        {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_encoded_to_attr_chars_only() {
        assert_eq!(
            encode_name("untrusted\".html X-Injected: yes"),
            "untrusted%22.html%20X-Injected%3A%20yes"
        );
        assert_eq!(
            encode_name("Ünï ’x*'()%.pdf"),
            "%C3%9Cn%C3%AF%20%E2%80%99x%2A%27%28%29%25.pdf"
        );
        assert_eq!(encode_name("a!#$&+-.^_`|~9Z"), "a!#$&+-.^_`|~9Z");
    }

    #[test]
    fn a_disposition_holds_only_ascii_without_quotes_or_line_breaks() {
        for name in [
            "a\r\nb\"c\\d",
            "\u{202e}fdp.exe",
            "../../x",
            "é\u{1F600}",
            "",
        ] {
            for inline in [true, false] {
                let value = disposition(Some(name), inline).unwrap();
                let text = value.to_str().unwrap();
                let (kind, rest) = text.split_once("; filename*=UTF-8''").unwrap();
                assert_eq!(kind, if inline { "inline" } else { "attachment" });
                assert!(
                    rest.bytes()
                        .all(|b| b.is_ascii_graphic() && b != b'"' && b != b'\\')
                );
            }
        }
        assert_eq!(disposition(None, true), None);
        assert_eq!(disposition(None, false).unwrap(), "attachment");
    }

    #[test]
    fn only_the_listed_types_are_shown() {
        for shown in SHOWN {
            assert!(presentation(Some(shown)).1, "{shown}");
        }
        assert!(presentation(Some("IMAGE/PNG")).1);
        for download in [
            "image/svg+xml",
            "image/bmp",
            "image/*",
            "text/markdown",
            "text/csv",
            "application/xml",
            "application/zip",
            "application/octet-stream",
            "application/msword",
        ] {
            assert!(!presentation(Some(download)).1, "{download}");
        }
        assert!(!presentation(None).1);
    }
}
