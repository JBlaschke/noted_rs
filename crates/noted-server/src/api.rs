//! The sync API `/api/v1` (§7.1): thin handlers over the store.

// Stub of WP-00: WP-41 implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use axum::body::Body;
use axum::extract::{FromRequestParts, Path, Query, State};
use axum::http::HeaderMap;
use axum::http::request::Parts;
use axum::response::{IntoResponse, Response};
use noted_core::StoreError;
use noted_core::proto::ChangesQuery;

use crate::app::AppState;

/// Extractor: the request carries a known bearer token, or the server runs without auth on
/// loopback. Rejection: 401.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bearer {
    /// The actor name of changes made by this client: the name of the token.
    pub actor: String,
}

impl FromRequestParts<AppState> for Bearer {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        todo!()
    }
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
    /// 412, 413, 422 or 500, as the store error says.
    #[error(transparent)]
    Store(#[from] StoreError),
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        todo!()
    }
}

/// `GET /api/v1/info`.
pub async fn info(State(state): State<AppState>, client: Bearer) -> Result<Response, ApiError> {
    todo!()
}

/// `GET /api/v1/changes?since=N&limit=M`.
pub async fn changes(
    State(state): State<AppState>,
    client: Bearer,
    Query(query): Query<ChangesQuery>,
) -> Result<Response, ApiError> {
    todo!()
}

/// `GET /api/v1/docs/{*path}`: the bytes with `ETag: "<hash>"`.
pub async fn get_doc(
    State(state): State<AppState>,
    client: Bearer,
    Path(path): Path<String>,
) -> Result<Response, ApiError> {
    todo!()
}

/// `PUT /api/v1/docs/{*path}` with `If-Match: "<hash>"` or `If-None-Match: *`.
pub async fn put_doc(
    State(state): State<AppState>,
    client: Bearer,
    Path(path): Path<String>,
    headers: HeaderMap,
    body: Body,
) -> Result<Response, ApiError> {
    todo!()
}

/// `DELETE /api/v1/docs/{*path}` with `If-Match: "<hash>"`.
pub async fn delete_doc(
    State(state): State<AppState>,
    client: Bearer,
    Path(path): Path<String>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    todo!()
}

/// `GET` and `HEAD /api/v1/blobs/{sha256}`; `GET` supports `Range`.
pub async fn get_blob(
    State(state): State<AppState>,
    client: Bearer,
    Path(sha256): Path<String>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    todo!()
}

/// `PUT /api/v1/blobs/{sha256}`: hashed while streaming; 422 when the hash does not match.
pub async fn put_blob(
    State(state): State<AppState>,
    client: Bearer,
    Path(sha256): Path<String>,
    body: Body,
) -> Result<Response, ApiError> {
    todo!()
}

/// `GET /api/v1/events`: SSE `hello {seq}`, then `changed {seq}`.
pub async fn events(State(state): State<AppState>, client: Bearer) -> Result<Response, ApiError> {
    todo!()
}
