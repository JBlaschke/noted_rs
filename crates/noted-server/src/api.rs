//! The sync API `/api/v1` (§7.1): thin handlers over the store.

use std::io::{Seek, SeekFrom, Write};

use axum::Json;
use axum::body::{Body, Bytes};
use axum::extract::{
    Path, Query, State,
    rejection::{PathRejection, QueryRejection},
};
use axum::http::{HeaderMap, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use futures_util::StreamExt;
use noted_core::proto::{self, ChangesQuery, ErrorBody, ErrorDetail, Written, code};
use noted_core::{Change, DocPath, Expect, Hash, StoreError, limits};
use tokio::io::AsyncReadExt;
use tokio_util::io::ReaderStream;

use crate::app::AppState;

pub use crate::auth::BearerAuth as Bearer;

/// An error answer of the API; becomes `{"error":{"code":"…","message":"…"}}` with the
/// matching status.
#[derive(Debug, thiserror::Error)]
pub enum ApiError {
    /// 401.
    #[error("missing or unknown token")]
    Unauthorized,
    /// 404: no such doc or blob, or a path that `DocPath::parse` rejects.
    #[error("not found")]
    NotFound,
    /// 428: a write without `If-Match` or `If-None-Match`.
    #[error("a precondition is required: send If-Match or If-None-Match")]
    PreconditionRequired,
    /// 400: a malformed header or query.
    #[error("{0}")]
    BadRequest(String),
    /// 412, 413, 422 or 500, as the store error says.
    #[error(transparent)]
    Store(#[from] StoreError),
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let mut current = None;
        let (status, code) = match &self {
            Self::Unauthorized => (StatusCode::UNAUTHORIZED, code::UNAUTHORIZED),
            Self::NotFound => (StatusCode::NOT_FOUND, code::NOT_FOUND),
            Self::BadRequest(_) => (StatusCode::BAD_REQUEST, code::BAD_REQUEST),
            Self::PreconditionRequired => (
                StatusCode::PRECONDITION_REQUIRED,
                code::PRECONDITION_REQUIRED,
            ),
            Self::Store(StoreError::Stale { current: hash, .. }) => {
                current = Some(*hash);
                (StatusCode::PRECONDITION_FAILED, code::STALE)
            }
            Self::Store(StoreError::TooLarge { .. }) => {
                (StatusCode::PAYLOAD_TOO_LARGE, code::TOO_LARGE)
            }
            Self::Store(StoreError::Invalid { .. } | StoreError::BlobMismatch { .. }) => {
                (StatusCode::UNPROCESSABLE_ENTITY, code::INVALID)
            }
            Self::Store(_) => (StatusCode::INTERNAL_SERVER_ERROR, code::INTERNAL),
        };
        (
            status,
            Json(ErrorBody {
                current,
                error: ErrorDetail {
                    code: code.into(),
                    message: self.to_string(),
                },
            }),
        )
            .into_response()
    }
}

/// `GET /api/v1/info`.
pub async fn info(State(state): State<AppState>, _: Bearer) -> Result<Response, ApiError> {
    state
        .blocking(|store, _| {
            let config = store.config()?;
            Ok(Json(proto::Info {
                protocol: proto::PROTOCOL,
                store_id: config.id,
                name: config.name,
                schema: config.schema,
                seq: store.head_seq(),
                version: env!("CARGO_PKG_VERSION").into(),
            })
            .into_response())
        })
        .await
}

/// `GET /api/v1/changes?since=N&limit=M`.
pub async fn changes(
    State(state): State<AppState>,
    _: Bearer,
    query: Result<Query<ChangesQuery>, QueryRejection>,
) -> Result<Response, ApiError> {
    let Query(query) = query.map_err(|err| ApiError::BadRequest(err.body_text()))?;
    let limit = query
        .limit
        .unwrap_or(limits::MAX_CHANGE_PAGE)
        .min(limits::MAX_CHANGE_PAGE);
    let page = state
        .blocking(move |store, _| store.changes_since(query.since, limit))
        .await?;
    Ok(Json(page).into_response())
}

type WirePath = Result<Path<String>, PathRejection>;

fn doc_path(path: WirePath) -> Result<DocPath, ApiError> {
    DocPath::parse(&path.map_err(|_| ApiError::NotFound)?.0).map_err(|_| ApiError::NotFound)
}

fn blob_hash(path: WirePath) -> Result<Hash, ApiError> {
    path.map_err(|_| ApiError::NotFound)?
        .0
        .parse()
        .map_err(|_| ApiError::NotFound)
}

/// `GET /api/v1/docs/{*path}`: the bytes with `ETag: "<hash>"`.
pub async fn get_doc(
    State(state): State<AppState>,
    _: Bearer,
    path: WirePath,
) -> Result<Response, ApiError> {
    let path = doc_path(path)?;
    let (bytes, hash) = state
        .blocking(move |store, _| store.read(&path))
        .await?
        .ok_or(ApiError::NotFound)?;
    Ok(([(header::ETAG, format!("\"{hash}\""))], bytes).into_response())
}

fn condition(headers: &HeaderMap, allow_absent: bool) -> Result<Expect, ApiError> {
    let mut matches = headers.get_all(header::IF_MATCH).iter();
    let mut absent = headers.get_all(header::IF_NONE_MATCH).iter();
    let condition = match (matches.next(), absent.next()) {
        (None, None) => return Err(ApiError::PreconditionRequired),
        (Some(tag), None) if matches.next().is_none() => tag
            .to_str()
            .ok()
            .and_then(|s| s.strip_prefix('"')?.strip_suffix('"'))
            .and_then(|s| s.parse().ok())
            .map(Expect::Hash),
        (None, Some(tag)) if allow_absent && tag == "*" && absent.next().is_none() => {
            Some(Expect::Absent)
        }
        _ => None,
    };
    condition.ok_or_else(|| ApiError::BadRequest("invalid write precondition".into()))
}

fn written(change: Change) -> Response {
    Json(Written {
        seq: change.seq,
        hash: change.hash,
    })
    .into_response()
}

fn body_error(err: axum::Error) -> ApiError {
    ApiError::BadRequest(err.to_string())
}

/// `PUT /api/v1/docs/{*path}` with `If-Match: "<hash>"` or `If-None-Match: *`.
pub async fn put_doc(
    State(state): State<AppState>,
    client: Bearer,
    path: WirePath,
    headers: HeaderMap,
    body: Body,
) -> Result<Response, ApiError> {
    let path = doc_path(path)?;
    let expect = condition(&headers, true)?;
    let mut bytes = Vec::new();
    let mut chunks = body.into_data_stream();
    while let Some(chunk) = chunks.next().await {
        let chunk = chunk.map_err(body_error)?;
        if chunk.len() > limits::MAX_DOC_BYTES as usize - bytes.len() {
            return Err(StoreError::TooLarge {
                limit: limits::MAX_DOC_BYTES,
            }
            .into());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(written(
        state
            .blocking(move |store, _| store.write(&path, &bytes, expect, &client.actor))
            .await?,
    ))
}

/// `DELETE /api/v1/docs/{*path}` with `If-Match: "<hash>"`.
pub async fn delete_doc(
    State(state): State<AppState>,
    client: Bearer,
    path: WirePath,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let path = doc_path(path)?;
    let expect = condition(&headers, false)?;
    Ok(written(
        state
            .blocking(move |store, _| store.delete(&path, expect, &client.actor))
            .await?,
    ))
}

/// `GET` and `HEAD /api/v1/blobs/{sha256}`; `GET` supports `Range`.
pub async fn get_blob(
    State(state): State<AppState>,
    _: Bearer,
    path: WirePath,
    method: Method,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let hash = blob_hash(path)?;
    state
        .blocking(move |store, _| {
            let mut file = store.open_blob(&hash)?.ok_or(ApiError::NotFound)?;
            let size = file.metadata().map_err(StoreError::Io)?.len();
            let range = headers.get(header::RANGE).filter(|_| method == Method::GET);
            let mut response = Response::builder()
                .header(header::ACCEPT_RANGES, "bytes")
                .header(header::CONTENT_TYPE, "application/octet-stream");
            let length = if let Some(range) = range {
                let Some((start, end)) = range.to_str().ok().and_then(|s| byte_range(s, size))
                else {
                    let mut response =
                        ApiError::BadRequest("unsatisfiable byte range".into()).into_response();
                    *response.status_mut() = StatusCode::RANGE_NOT_SATISFIABLE;
                    response.headers_mut().insert(
                        header::CONTENT_RANGE,
                        format!("bytes */{size}")
                            .parse()
                            .map_err(|_| ApiError::BadRequest("invalid range length".into()))?,
                    );
                    return Ok(response);
                };
                response = response
                    .status(StatusCode::PARTIAL_CONTENT)
                    .header(header::CONTENT_RANGE, format!("bytes {start}-{end}/{size}"));
                file.seek(SeekFrom::Start(start)).map_err(StoreError::Io)?;
                end - start + 1
            } else {
                size
            };
            let body = if method == Method::HEAD {
                Body::empty()
            } else {
                Body::from_stream(ReaderStream::new(
                    tokio::fs::File::from_std(file).take(length),
                ))
            };
            response
                .header(header::CONTENT_LENGTH, length)
                .body(body)
                .map_err(|err| StoreError::Io(std::io::Error::other(err)).into())
        })
        .await
}

fn byte_range(value: &str, size: u64) -> Option<(u64, u64)> {
    let last = size.checked_sub(1)?;
    let (start, end) = value.strip_prefix("bytes=")?.split_once('-')?;
    let number = |s: &str| {
        s.bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| s.parse::<u64>().ok())
            .flatten()
    };
    if start.is_empty() {
        let count = number(end)?;
        return (count > 0).then(|| (size.saturating_sub(count), last));
    }
    let start = number(start)?;
    let end = if end.is_empty() {
        last
    } else {
        number(end)?.min(last)
    };
    (start <= end).then_some((start, end))
}

/// `PUT /api/v1/blobs/{sha256}`: hashed while streaming; 422 when the hash does not match.
pub async fn put_blob(
    State(state): State<AppState>,
    _: Bearer,
    path: WirePath,
    body: Body,
) -> Result<Response, ApiError> {
    let hash = blob_hash(path)?;
    // Only an explicit end marker may publish the temporary file. Cancellation drops
    // the sender, waking the worker even if the HTTP handler no longer exists.
    let (tx, mut rx) = tokio::sync::mpsc::channel::<Option<Bytes>>(1);
    let receive = async move {
        let mut chunks = body.into_data_stream();
        let mut size = 0;
        while let Some(chunk) = chunks.next().await {
            let chunk = chunk.map_err(body_error)?;
            if chunk.len() as u64 > limits::MAX_BLOB_BYTES - size {
                return Err(ApiError::Store(StoreError::TooLarge {
                    limit: limits::MAX_BLOB_BYTES,
                }));
            }
            size += chunk.len() as u64;
            if tx.send(Some(chunk)).await.is_err() {
                return Ok(());
            }
        }
        let _ = tx.send(None).await;
        Ok(())
    };
    let write = state.blocking(move |store, _| {
        let mut writer = store.blob_writer()?;
        while let Some(chunk) = rx.blocking_recv() {
            match chunk {
                Some(bytes) => writer.write_all(&bytes).map_err(StoreError::Io)?,
                None => {
                    let present = store.open_blob(&hash)?.is_some();
                    writer.finish(Some(&hash))?;
                    return Ok(if present {
                        StatusCode::OK
                    } else {
                        StatusCode::CREATED
                    });
                }
            }
        }
        Err(ApiError::BadRequest("incomplete blob upload".into()))
    });
    let (received, written) = tokio::join!(receive, write);
    received?;
    Ok(written?.into_response())
}

/// `GET /api/v1/events`: SSE `hello {seq}`, then `changed {seq}`.
pub async fn events(State(state): State<AppState>, _: Bearer) -> Result<Response, ApiError> {
    Ok(crate::events::stream(&state, false))
}
