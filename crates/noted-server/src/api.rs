//! The sync API `/api/v1` (§7.1): thin handlers over the store.

use std::io::{Seek, SeekFrom, Write};
use std::sync::mpsc;

use axum::Json;
use axum::body::Body;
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

/// Schema compatibility middleware for authenticated API requests.
pub async fn require_schema(
    State(state): State<AppState>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let mut values = request.headers().get_all(proto::SCHEMA_HEADER).iter();
    let supported = match (values.next(), values.next()) {
        (Some(value), None) if value.as_bytes().iter().all(u8::is_ascii_digit) => {
            value.to_str().ok().and_then(|s| s.parse::<u32>().ok())
        }
        _ => None,
    }
    .unwrap_or(noted_core::config::MIN_SCHEMA);
    if supported < noted_core::config::SCHEMA {
        match state.blocking(|store, _| store.config()).await {
            Ok(config)
                if config.schema > noted_core::config::MIN_SCHEMA && config.schema > supported =>
            {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(ErrorBody {
                        current: None,
                        error: ErrorDetail {
                            code: "schema_required".into(),
                            message: format!(
                                "this store has schema {}; update noted to sync it",
                                config.schema
                            ),
                        },
                    }),
                )
                    .into_response();
            }
            Err(error) => return ApiError::Store(error).into_response(),
            Ok(_) => (),
        }
    }
    next.run(request).await
}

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
    /// 503: all blob upload slots are occupied.
    #[error("blob upload slots are busy; try again later")]
    UploadBusy,
    /// 408: a blob body did not complete within its deadline.
    #[error("blob upload timed out")]
    UploadTimeout,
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
            Self::UploadBusy => (StatusCode::SERVICE_UNAVAILABLE, code::UPLOAD_BUSY),
            Self::UploadTimeout => (StatusCode::REQUEST_TIMEOUT, code::UPLOAD_TIMEOUT),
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
            Self::Store(StoreError::NeedsSchema { .. }) => {
                (StatusCode::UNPROCESSABLE_ENTITY, "needs_schema")
            }
            Self::Store(StoreError::SchemaDown { .. }) => {
                (StatusCode::UNPROCESSABLE_ENTITY, "schema_down")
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
            let (config, seq) = store.feed_info()?;
            Ok(Json(proto::Info {
                max_schema: noted_core::config::SCHEMA,
                protocol: proto::PROTOCOL,
                store_id: config.id,
                name: config.name,
                schema: config.schema,
                seq,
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
        .blocking(move |store, _| store.feed_changes(query.since, limit))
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
            let file = store.open_blob(&hash)?.ok_or(ApiError::NotFound)?;
            blob_response(file, &method, &headers)
        })
        .await
}

/// Builds a streaming response for an open blob; call on a blocking thread.
pub(crate) fn blob_response(
    mut file: std::fs::File,
    method: &Method,
    headers: &HeaderMap,
) -> Result<Response, ApiError> {
    let size = file.metadata().map_err(StoreError::Io)?.len();
    let range = headers.get(header::RANGE).filter(|_| method == Method::GET);
    let mut response = Response::builder()
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_TYPE, "application/octet-stream");
    let length = if let Some(range) = range {
        let Some((start, end)) = range.to_str().ok().and_then(|s| byte_range(s, size)) else {
            let error = ApiError::BadRequest("unsatisfiable byte range".into());
            return Ok((
                StatusCode::RANGE_NOT_SATISFIABLE,
                [(header::CONTENT_RANGE, format!("bytes */{size}"))],
                error,
            )
                .into_response());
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
    let status = receive_blob(
        &state,
        hash,
        body,
        tokio::time::sleep(limits::BLOB_UPLOAD_TIMEOUT),
    )
    .await?;
    Ok(status.into_response())
}

struct UploadFile {
    writer: noted_core::BlobWriter,
    // Field drop order matters: the temporary file is closed and removed before readmission.
    _slot: tokio::sync::OwnedSemaphorePermit,
}

/// Disposes of abandoned writers outside the HTTP runtime, including during runtime shutdown.
#[derive(Clone)]
pub(crate) struct UploadCleanup(mpsc::Sender<UploadFile>);

impl UploadCleanup {
    pub(crate) fn start() -> std::io::Result<Self> {
        Self::start_with(drop)
    }

    fn start_with(discard: impl FnMut(UploadFile) + Send + 'static) -> std::io::Result<Self> {
        // At most MAX_BLOB_UPLOADS files can be in flight or queued. This receiver exits only
        // after every sender is dropped, draining even if Tokio no longer accepts blocking jobs.
        let (send, jobs) = mpsc::channel();
        std::thread::Builder::new()
            .name("noted-upload-cleanup".into())
            .spawn(move || jobs.into_iter().for_each(discard))?;
        Ok(Self(send))
    }
}

struct Upload {
    file: Option<UploadFile>,
    cleanup: UploadCleanup,
}

impl Drop for Upload {
    fn drop(&mut self) {
        if let Some(file) = self.file.take() {
            self.cleanup
                .0
                .send(file)
                .expect("upload cleanup receiver outlives its senders");
        }
    }
}

impl Upload {
    // Only these blocking operations take ownership of the unguarded file.
    fn append(mut self, chunk: &[u8]) -> Result<Self, ApiError> {
        let mut file = self.file.take().expect("unfinished upload");
        if chunk.len() as u64 > limits::MAX_BLOB_BYTES - file.writer.size() {
            return Err(StoreError::TooLarge {
                limit: limits::MAX_BLOB_BYTES,
            }
            .into());
        }
        file.writer.write_all(chunk).map_err(StoreError::Io)?;
        self.file = Some(file);
        Ok(self)
    }

    fn finish(
        mut self,
        received: Result<(), ApiError>,
        hash: Hash,
    ) -> Result<StatusCode, ApiError> {
        let file = self.file.take().expect("unfinished upload");
        received?;
        let (_, installed) = file.writer.finish_with_status(Some(&hash))?;
        Ok(if installed {
            StatusCode::CREATED
        } else {
            StatusCode::OK
        })
    }
}

async fn receive_blob(
    state: &AppState,
    hash: Hash,
    body: Body,
    deadline: impl Future<Output = ()>,
) -> Result<StatusCode, ApiError> {
    let slot = state.upload_slot().map_err(|_| ApiError::UploadBusy)?;
    let cleanup = state.upload_cleanup.clone();
    let mut upload = state
        .blocking(move |store, _| {
            store.blob_writer().map(|writer| Upload {
                file: Some(UploadFile {
                    writer,
                    _slot: slot,
                }),
                cleanup,
            })
        })
        .await?;
    let mut chunks = body.into_data_stream();
    tokio::pin!(deadline);
    let received = loop {
        let chunk = tokio::select! {
            biased;
            () = &mut deadline => break Err(ApiError::UploadTimeout),
            chunk = chunks.next() => chunk,
        };
        match chunk {
            None => break Ok(()),
            Some(Err(err)) => break Err(body_error(err)),
            Some(Ok(chunk)) => upload = state.blocking(move |_, _| upload.append(&chunk)).await?,
        }
    };
    state
        .blocking(move |_, _| upload.finish(received, hash))
        .await
}

/// `GET /api/v1/events`: SSE `hello {seq}`, then `changed {seq}`.
pub async fn events(State(state): State<AppState>, _: Bearer) -> Result<Response, ApiError> {
    Ok(crate::events::stream(&state, false))
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::stream;
    use tokio::sync::oneshot;

    fn upload_state(dir: &std::path::Path) -> AppState {
        AppState::new(&crate::ServeConfig {
            store: noted_core::Store::init(dir, "fixture").unwrap(),
            bind: "127.0.0.1:0".into(),
            config: Default::default(),
            allow_hosts: vec![],
            open_browser: false,
        })
        .unwrap()
    }

    fn pending_body() -> (Body, oneshot::Receiver<()>) {
        let (pending, waiting) = oneshot::channel();
        let chunks = stream::once(async {
            Ok::<_, std::io::Error>(axum::body::Bytes::from_static(b"fixture"))
        })
        .chain(stream::once(async move {
            pending.send(()).unwrap();
            std::future::pending().await
        }));
        (Body::from_stream(chunks), waiting)
    }

    #[test]
    fn pending_blob_keeps_one_slot_but_no_worker_and_deadline_discards_it() {
        let dir = tempfile::tempdir().unwrap();
        let state = upload_state(dir.path());
        let hash = Hash::of(b"fixture");
        let files = || dir.path().join("blobs").read_dir().unwrap().count();
        tokio::runtime::Builder::new_current_thread()
            .max_blocking_threads(1)
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let _reserved: Vec<_> = (1..limits::MAX_BLOB_UPLOADS)
                    .map(|_| state.upload_slot().unwrap())
                    .collect();
                let (body, waiting) = pending_body();
                let (expire, expired) = oneshot::channel();
                let receive = receive_blob(&state, hash, body, async { expired.await.unwrap() });
                tokio::pin!(receive);
                tokio::select! {
                    result = &mut receive => panic!("pending upload returned {result:?}"),
                    result = waiting => result.unwrap(),
                }
                assert_eq!(files(), 1);
                let denied =
                    receive_blob(&state.clone(), hash, Body::empty(), std::future::pending()).await;
                assert!(matches!(denied, Err(ApiError::UploadBusy)));
                assert_eq!(files(), 1);
                tokio::time::timeout(
                    std::time::Duration::from_secs(2),
                    state.blocking(|store, _| store.feed_info()),
                )
                .await
                .unwrap()
                .unwrap();
                // Occupy the sole blocking worker, then poll the timeout to its cleanup step.
                let (entered, ready) = oneshot::channel();
                let (release, gate) = mpsc::channel::<()>();
                let worker = tokio::task::spawn_blocking(move || {
                    entered.send(()).unwrap();
                    let _ = gate.recv();
                });
                ready.await.unwrap();
                expire.send(()).unwrap();
                assert!(futures_util::poll!(&mut receive).is_pending());
                assert_eq!(files(), 1);
                assert!(state.upload_slot().is_err());
                release.send(()).unwrap();
                worker.await.unwrap();
                let result = receive.await;
                assert!(matches!(result, Err(ApiError::UploadTimeout)));
                assert_eq!(files(), 0);
                assert!(!state.store().has_blob(&hash));
                for expected in [StatusCode::CREATED, StatusCode::OK] {
                    let status =
                        receive_blob(&state, hash, Body::from("fixture"), std::future::pending())
                            .await
                            .unwrap();
                    assert_eq!(status, expected);
                    assert!(state.store().has_blob(&hash));
                    assert_eq!(files(), 1); // only the installed blob's shard directory
                }
            });
    }

    #[test]
    fn cancelled_blob_is_unlinked_off_reactor_before_its_slot_is_released() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = upload_state(dir.path());
        let hash = Hash::of(b"fixture");
        let (entered, started) = mpsc::channel();
        let (release, gate) = mpsc::channel::<()>();
        let (done, cleaned) = mpsc::channel();
        state.upload_cleanup = UploadCleanup::start_with(move |file| {
            entered.send(std::thread::current().id()).unwrap();
            let _ = gate.recv_timeout(std::time::Duration::from_secs(5));
            drop(file);
            let _ = done.send(());
        })
        .unwrap();
        let _reserved: Vec<_> = (1..limits::MAX_BLOB_UPLOADS)
            .map(|_| state.upload_slot().unwrap())
            .collect();
        let (body, waiting) = pending_body();
        let request_state = state.clone();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let request = tokio::spawn(async move {
                receive_blob(&request_state, hash, body, std::future::pending()).await
            });
            waiting.await.unwrap();
            request.abort();
            assert!(request.await.unwrap_err().is_cancelled());
        });
        drop(runtime);
        let timeout = std::time::Duration::from_secs(2);
        assert_ne!(
            started.recv_timeout(timeout).unwrap(),
            std::thread::current().id()
        );
        let files = || dir.path().join("blobs").read_dir().unwrap().count();
        assert_eq!(files(), 1);
        assert!(state.upload_slot().is_err());
        release.send(()).unwrap();
        cleaned.recv_timeout(timeout).unwrap();
        assert_eq!(files(), 0);
        assert!(!state.store().has_blob(&hash));
        assert!(state.upload_slot().is_ok());
    }
}
