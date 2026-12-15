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
                let headers = response.headers_mut();
                headers.insert(header::CONTENT_TYPE, content_type);
                if !inline {
                    headers.insert(
                        header::CONTENT_DISPOSITION,
                        HeaderValue::from_static("attachment"),
                    );
                }
            }
            Ok(response)
        })
        .await
}

fn presentation(media_type: Option<&str>) -> (HeaderValue, bool) {
    // Store validates the parameter-free type/subtype syntax. Wildcards are not concrete types.
    if let Some(media_type) = media_type.filter(|value| !value.contains('*'))
        && let Ok(value) = HeaderValue::from_str(media_type)
    {
        let inline = media_type.eq_ignore_ascii_case("text/html")
            || media_type.eq_ignore_ascii_case("text/plain")
            || media_type.eq_ignore_ascii_case("application/pdf")
            || media_type
                .split_once('/')
                .is_some_and(|(ty, _)| ty.eq_ignore_ascii_case("image"));
        return (value, inline);
    }
    (HeaderValue::from_static("application/octet-stream"), false)
}
