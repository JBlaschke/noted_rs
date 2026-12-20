//! Sign-in, sessions, CSRF and API tokens (D18, §10.1), and the extractors that page handlers
//! must use so that a page cannot forget a check.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Instant;

use argon2::{
    Argon2,
    password_hash::{PasswordHasher, PasswordVerifier, phc::PasswordHash},
};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Redirect};
use base64::prelude::*;
use noted_core::{Hash, limits};
use serde::Serialize;
use subtle::ConstantTimeEq;
use tokio::sync::Semaphore;

use axum::extract::{FromRequest, FromRequestParts, Request};
use axum::http::request::Parts;
use axum::response::Response;
use serde::Deserialize;
use serde::de::DeserializeOwned;

use crate::app::AppState;

/// The name of the session cookie.
pub const SESSION_COOKIE: &str = "noted_session";
/// The name of the form field that carries the CSRF token.
pub const CSRF_FIELD: &str = "csrf";

/// Extractor: the request comes from a signed-in user, or the server runs without sign-in on
/// loopback (then `actor` is the OS user name).
///
/// Rejection: a `GET` is redirected to `/login?next=<path>`; anything else gets 401.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignedIn {
    /// The actor name for `noted_core::ops`.
    pub actor: String,
    /// The CSRF token of the session; pages put it in every form as the field `csrf`.
    pub csrf: String,
}

impl FromRequestParts<AppState> for SignedIn {
    type Rejection = Response;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        if let Some(user) = parts.extensions.get::<Self>() {
            return Ok(user.clone());
        }
        if let Some(user) =
            session_cookie(&parts.headers).and_then(|raw| state.auth().lookup(state, raw))
        {
            return Ok(user);
        }
        if state.config().users.is_empty() {
            // Safe requests receive a browser-specific cookie in local_session middleware.
            return Err(StatusCode::FORBIDDEN.into_response());
        }
        if parts.method == Method::GET {
            let next: String = url::form_urlencoded::Serializer::new(String::new())
                .append_pair(
                    "next",
                    parts.uri.path_and_query().map_or("/", |p| p.as_str()),
                )
                .finish();
            Err(Redirect::to(&format!("/login?{next}")).into_response())
        } else {
            Err(StatusCode::UNAUTHORIZED.into_response())
        }
    }
}

/// Extractor for the body of every `POST` of a page: a URL-encoded form (read with
/// `serde_html_form`, so a repeated field fills a `Vec`) of at most
/// `noted_core::limits::MAX_FORM_BYTES`.
///
/// Rejection: 403 when the request is cross-site or the field `csrf` is not the session's
/// token (compared in constant time); 401 without a session; 413 for a larger body; 422 when
/// the fields do not fit `T`. `T` does not declare the `csrf` field.
#[derive(Debug, Clone)]
pub struct CsrfForm<T>(pub T);

impl<T> FromRequest<AppState> for CsrfForm<T>
where
    T: DeserializeOwned + Send,
{
    type Rejection = Response;

    async fn from_request(req: Request, state: &AppState) -> Result<Self, Self::Rejection> {
        let (mut parts, body) = req.into_parts();
        let user = SignedIn::from_request_parts(&mut parts, state).await?;
        let forbidden = || StatusCode::FORBIDDEN.into_response();
        if !crate::guard::request_same_site(state, &parts.headers) {
            return Err(forbidden());
        }
        if !parts
            .headers
            .get(header::CONTENT_TYPE)
            .and_then(|h| h.to_str().ok())
            .and_then(|s| s.split(';').next())
            .is_some_and(|s| s.eq_ignore_ascii_case("application/x-www-form-urlencoded"))
        {
            return Err(StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response());
        }
        let bytes = axum::body::to_bytes(body, limits::MAX_FORM_BYTES as usize)
            .await
            .map_err(|_| StatusCode::PAYLOAD_TOO_LARGE.into_response())?;
        let mut csrf = None;
        let mut fields = url::form_urlencoded::Serializer::new(String::new());
        for (key, value) in url::form_urlencoded::parse(&bytes) {
            if key == CSRF_FIELD {
                if csrf.replace(value).is_some() {
                    return Err(forbidden());
                }
            } else {
                fields.append_pair(&key, &value);
            }
        }
        if !csrf.is_some_and(|v| equal(&v, &user.csrf)) {
            return Err(forbidden());
        }
        serde_html_form::from_str(&fields.finish())
            .map(Self)
            .map_err(|_| StatusCode::UNPROCESSABLE_ENTITY.into_response())
    }
}

/// The form of a `POST` that has no field besides `csrf`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct NoFields {}

/// The longest `csrf` part that is read: a token is 64 hex digits.
const CSRF_PART_MAX: usize = 256;

/// The text fields of an upload form that came before its `file` part.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UploadFields {
    /// The `hash` of the item the form was made from.
    pub hash: Option<String>,
    /// The `title` that was typed; `None` when the field was not sent.
    pub title: Option<String>,
}

/// Extractor for the body of `POST /items/{id}/files` (§5.6 "Upload"): a `multipart/form-data`
/// request that is checked like [`CsrfForm`] before any of its file is read.
///
/// The checks run in this order: the session (401), `request_same_site` (403), the content type
/// `multipart/form-data` with a boundary (415), then the first part, which must be `csrf` and
/// equal to the session's token in constant time (403, and nothing else was read). The handler
/// then calls [`CsrfMultipart::next_part`] until it gets the `file` part: `hash` and `title`
/// (each at most `MAX_FORM_BYTES`, once) may come first and `file` comes last.
///
/// The body limit is that of the route (`DefaultBodyLimit`), which the multipart reader obeys.
/// What the reader holds before and between parts is bounded by `MAX_FORM_BYTES` (see
/// `Metered`, the body that the reader is given). The whole request is under one deadline,
/// `BLOB_UPLOAD_TIMEOUT` from the moment the extractor starts reading: the extractor answers 408
/// itself when the token has not arrived by then, and the handler takes the same instant from
/// `deadline`.
#[derive(Debug)]
pub struct CsrfMultipart {
    multipart: axum::extract::Multipart,
    fields: UploadFields,
    tally: Arc<Tally>,
    deadline: tokio::time::Instant,
}

/// The answer to an upload that did not arrive in time.
pub(crate) fn upload_timed_out() -> Response {
    plain(StatusCode::REQUEST_TIMEOUT, "the upload took too long")
}

/// Reads the `csrf` part, the first of the body, and gives its bytes (at most `CSRF_PART_MAX`).
///
/// Whatever goes wrong before the token is checked is a 403, unless the tally says why it
/// stopped the body.
async fn read_token(
    multipart: &mut axum::extract::Multipart,
    tally: &Tally,
) -> Result<Vec<u8>, Response> {
    let forbidden = || StatusCode::FORBIDDEN.into_response();
    let refused = |error| match tally.stopped() {
        Some(_) => tally.answer(error),
        None => forbidden(),
    };
    let mut token = Vec::new();
    let mut field = match multipart.next_field().await {
        Ok(Some(field)) => field,
        Ok(None) => return Err(forbidden()),
        Err(error) => return Err(refused(error)),
    };
    if field.name() != Some(CSRF_FIELD) {
        return Err(forbidden());
    }
    loop {
        match field.chunk().await {
            Ok(Some(chunk)) => {
                tally.delivered(chunk.len());
                token.extend_from_slice(&chunk);
                if token.len() > CSRF_PART_MAX {
                    return Err(forbidden());
                }
            }
            Ok(None) => return Ok(token),
            Err(error) => return Err(refused(error)),
        }
    }
}

/// What [`CsrfMultipart::next_part`] found.
#[derive(Debug)]
pub enum Part<'a> {
    /// A text field (`hash` or `title`) was read; its value is in [`CsrfMultipart::fields`].
    Field,
    /// The `file` part, with its bytes still to be read.
    File(Box<FilePart<'a>>),
    /// There is no other part.
    End,
}

/// The `file` part of an upload: read it with [`FilePart::chunk`].
#[derive(Debug)]
pub struct FilePart<'a> {
    /// The text fields that came before it.
    pub fields: UploadFields,
    /// The file name the client sent, as it sent it.
    pub file_name: Option<String>,
    field: axum::extract::multipart::Field<'a>,
    tally: Arc<Tally>,
}

/// Why a piece of the file could not be read.
#[derive(Debug)]
pub enum ReadError {
    /// The body is longer than the route allows: the file is too large.
    TooLarge,
    /// Any other refusal, to be sent as it is.
    Reply(Response),
}

impl FilePart<'_> {
    /// The next piece of the file; `None` at its end.
    pub async fn chunk(&mut self) -> Result<Option<axum::body::Bytes>, ReadError> {
        match self.field.chunk().await {
            Ok(chunk) => {
                self.tally.delivered(chunk.as_ref().map_or(0, |c| c.len()));
                Ok(chunk)
            }
            Err(error)
                if self.tally.stopped().is_none()
                    && error.status() == StatusCode::PAYLOAD_TOO_LARGE =>
            {
                Err(ReadError::TooLarge)
            }
            Err(error) => Err(ReadError::Reply(self.tally.answer(error))),
        }
    }
}

fn plain(status: StatusCode, text: &'static str) -> Response {
    (status, text).into_response()
}

fn multipart_boundary(headers: &HeaderMap) -> Option<()> {
    let value = headers.get(header::CONTENT_TYPE)?.to_str().ok()?;
    let mut params = value.split(';');
    params
        .next()?
        .trim()
        .eq_ignore_ascii_case("multipart/form-data")
        .then_some(())?;
    params
        .filter_map(|p| p.split_once('='))
        .any(|(key, v)| key.trim().eq_ignore_ascii_case("boundary") && !v.trim().is_empty())
        .then_some(())
}

/// Reads one text field in full, at most `MAX_FORM_BYTES`.
async fn text_field(
    mut field: axum::extract::multipart::Field<'_>,
    tally: &Tally,
) -> Result<String, Response> {
    let mut bytes = Vec::new();
    loop {
        match field.chunk().await {
            Ok(Some(chunk)) => {
                tally.delivered(chunk.len());
                if (bytes.len() + chunk.len()) as u64 > limits::MAX_FORM_BYTES {
                    return Err(plain(StatusCode::PAYLOAD_TOO_LARGE, "a field is too large"));
                }
                bytes.extend_from_slice(&chunk);
            }
            Ok(None) => break,
            Err(error) => return Err(tally.answer(error)),
        }
    }
    String::from_utf8(bytes).map_err(|_| plain(StatusCode::BAD_REQUEST, "a field is not UTF-8"))
}

/// The most that the multipart reader takes from the body in one call (see [`Metered`]).
///
/// It takes that much on every call, needed or not, so what it has read ahead when a part starts
/// is a few pieces of this size. It is small so that the read-ahead stays well under
/// `MAX_FORM_BYTES`, the bound on what the reader holds that it has not handed on.
const PACE_BYTES: usize = 32 * 1024;

/// Why an upload was stopped by its [`Tally`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stop {
    /// More than `MAX_FORM_BYTES` are held that are neither field values nor file data.
    TooMuch,
}

/// What the multipart reader can hold of an upload, counted at the body.
///
/// `pulled` is every byte that the body has handed to the reader and `delivered` every byte that
/// the reader has handed on as a piece of a part's data (the token, a text field, the file). The
/// difference is what is not data: the preamble, the header blocks and the boundaries, and the
/// part of what the reader has read ahead that it has not handed on yet. The reader never holds
/// more than that. It is counted over the whole request and not again for each part, so many
/// parts that each give out little cannot add up to more than the bound.
#[derive(Debug, Default)]
struct Tally {
    pulled: AtomicU64,
    delivered: AtomicU64,
    too_much: AtomicBool,
}

impl Tally {
    /// The reader handed on a piece of a part's data.
    fn delivered(&self, bytes: usize) {
        self.delivered.fetch_add(bytes as u64, Ordering::SeqCst);
    }

    /// The body handed `bytes` to the reader; true while that is within the bound.
    fn pulled(&self, bytes: usize) -> bool {
        let pulled = self.pulled.fetch_add(bytes as u64, Ordering::SeqCst) + bytes as u64;
        let held = pulled.saturating_sub(self.delivered.load(Ordering::SeqCst));
        if held > limits::MAX_FORM_BYTES {
            self.too_much.store(true, Ordering::SeqCst);
        }
        held <= limits::MAX_FORM_BYTES
    }

    fn stopped(&self) -> Option<Stop> {
        self.too_much
            .load(Ordering::SeqCst)
            .then_some(Stop::TooMuch)
    }

    /// The answer to an error of the reader: why the body was stopped when it was, else its own.
    fn answer(&self, error: axum::extract::multipart::MultipartError) -> Response {
        match self.stopped() {
            Some(Stop::TooMuch) => plain(
                StatusCode::PAYLOAD_TOO_LARGE,
                "too much data before the next part",
            ),
            // axum answers a body that broke (a reset connection) with a 500; it is the
            // client's, so it is a 400.
            None if error.status() == StatusCode::INTERNAL_SERVER_ERROR => plain(
                StatusCode::BAD_REQUEST,
                "the request body could not be read",
            ),
            None => error.into_response(),
        }
    }
}

#[derive(Debug, thiserror::Error)]
#[error("the upload was stopped")]
struct Stopped;

/// The body of an upload as the multipart reader sees it.
///
/// `multer` keeps everything before the first boundary (the preamble) and every part's header
/// block in memory until the end of it turns up, and it polls its body until that is pending
/// whatever it needs, with no bound of its own. So the body hands it nothing it cannot count
/// and stops when it must:
///
/// * a frame is cut into pieces of at most `PACE_BYTES`, and the body is pending (and asks to be
///   polled again) after that many in a row, so that one call of the reader takes no more than
///   that, whatever the transport does;
/// * every piece is counted in the [`Tally`], and when more than `MAX_FORM_BYTES` are held that
///   the reader has not handed on as data, the body fails: what the reader holds is then at most
///   that and one piece, however long a preamble or a header is, and the rest of the request is
///   not read.
struct Metered<S> {
    inner: S,
    rest: axum::body::Bytes,
    run: usize,
    tally: Arc<Tally>,
}

impl<S> Metered<S> {
    fn new(inner: S, tally: Arc<Tally>) -> Self {
        Self {
            inner,
            rest: axum::body::Bytes::new(),
            run: 0,
            tally,
        }
    }
}

impl<S> futures_util::Stream for Metered<S>
where
    S: futures_util::Stream<Item = Result<axum::body::Bytes, axum::Error>> + Unpin,
{
    type Item = Result<axum::body::Bytes, axum::Error>;

    fn poll_next(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        use std::task::Poll;
        let this = &mut *self;
        if this.tally.stopped().is_some() {
            return Poll::Ready(Some(Err(axum::Error::new(Stopped))));
        }
        if this.run >= PACE_BYTES {
            this.run = 0;
            cx.waker().wake_by_ref();
            return Poll::Pending;
        }
        if this.rest.is_empty() {
            match std::pin::Pin::new(&mut this.inner).poll_next(cx) {
                Poll::Ready(Some(Ok(frame))) => this.rest = frame,
                other => return other,
            }
        }
        let piece = this
            .rest
            .split_to(this.rest.len().min(PACE_BYTES - this.run));
        if !this.tally.pulled(piece.len()) {
            return Poll::Ready(Some(Err(axum::Error::new(Stopped))));
        }
        this.run += piece.len();
        Poll::Ready(Some(Ok(piece)))
    }
}

impl FromRequest<AppState> for CsrfMultipart {
    type Rejection = Response;

    async fn from_request(req: Request, state: &AppState) -> Result<Self, Self::Rejection> {
        Self::open(req, state, limits::BLOB_UPLOAD_TIMEOUT).await
    }
}

impl CsrfMultipart {
    /// Checks the request as the type's documentation says, with `within` as the time that the
    /// whole request has from now: the extractor's reads and the handler's.
    pub(crate) async fn open(
        req: Request,
        state: &AppState,
        within: std::time::Duration,
    ) -> Result<Self, Response> {
        let deadline = tokio::time::Instant::now() + within;
        let (mut parts, body) = req.into_parts();
        let user = SignedIn::from_request_parts(&mut parts, state).await?;
        let forbidden = || StatusCode::FORBIDDEN.into_response();
        if !crate::guard::request_same_site(state, &parts.headers) {
            return Err(forbidden());
        }
        if multipart_boundary(&parts.headers).is_none() {
            return Err(StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response());
        }
        let tally = Arc::new(Tally::default());
        let body =
            axum::body::Body::from_stream(Metered::new(body.into_data_stream(), tally.clone()));
        let mut multipart =
            axum::extract::Multipart::from_request(Request::from_parts(parts, body), state)
                .await
                .map_err(|_| StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response())?;
        let token = tokio::time::timeout_at(deadline, read_token(&mut multipart, &tally))
            .await
            .map_err(|_| upload_timed_out())??;
        if !bool::from(token.ct_eq(user.csrf.as_bytes())) {
            return Err(forbidden());
        }
        Ok(Self {
            multipart,
            fields: UploadFields::default(),
            tally,
            deadline,
        })
    }

    /// The instant by which the whole request must have arrived.
    pub(crate) fn deadline(&self) -> tokio::time::Instant {
        self.deadline
    }

    /// The text fields read so far.
    pub fn fields(&self) -> &UploadFields {
        &self.fields
    }

    /// Reads the next part. A `hash` or `title` is read in full and stored (a repeat, a field
    /// of another name, or a `file` before `hash` is a 400: "fields come first"); the `file`
    /// part is handed out with its bytes unread.
    pub async fn next_part(&mut self) -> Result<Part<'_>, Response> {
        let field = match self.multipart.next_field().await {
            Ok(Some(field)) => field,
            Ok(None) => return Ok(Part::End),
            Err(error) => return Err(self.tally.answer(error)),
        };
        match field.name() {
            Some("file") => {
                if self.fields.hash.is_none() {
                    return Err(plain(StatusCode::BAD_REQUEST, "fields come first"));
                }
                let file_name = field.file_name().map(str::to_owned);
                Ok(Part::File(Box::new(FilePart {
                    fields: self.fields.clone(),
                    file_name,
                    field,
                    tally: self.tally.clone(),
                })))
            }
            Some(name @ ("hash" | "title")) => {
                let slot = if name == "hash" {
                    &mut self.fields.hash
                } else {
                    &mut self.fields.title
                };
                if slot.is_some() {
                    return Err(plain(StatusCode::BAD_REQUEST, "a field is repeated"));
                }
                *slot = Some(text_field(field, &self.tally).await?);
                Ok(Part::Field)
            }
            // As `serde` ignores a key that a form does not name (the page's `revision-…` control
            // posts one), a text part of another name is read within the bound and dropped.
            _ if field.file_name().is_none() => {
                text_field(field, &self.tally).await?;
                Ok(Part::Field)
            }
            _ => Err(plain(StatusCode::BAD_REQUEST, "unknown field")),
        }
    }

    /// Checks that the body ends after the `file` part: nothing follows it, and its closing
    /// boundary is there. Call it after the [`FilePart`] has been read to its end and dropped.
    pub async fn finish(&mut self) -> Result<(), Response> {
        match self.multipart.next_field().await {
            Ok(None) => Ok(()),
            Ok(Some(_)) => Err(plain(StatusCode::BAD_REQUEST, "the file comes last")),
            Err(error) => Err(self.tally.answer(error)),
        }
    }
}

/// A password that cannot be hashed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("cannot hash the password: {0}")]
pub struct AuthError(pub String);

/// The argon2id hash of a password in PHC form, for `password_hash` in the configuration.
pub fn hash_password(password: &str) -> Result<String, AuthError> {
    Argon2::default()
        .hash_password(password.as_bytes())
        .map(|phc| phc.to_string())
        .map_err(|_| AuthError("argon2id failed".into()))
}

/// Whether `password` fits the PHC hash. A hash that does not parse fits nothing.
pub fn verify_password(hash: &str, password: &str) -> bool {
    supported_hash(hash).is_some_and(|phc| {
        Argon2::default()
            .verify_password(password.as_bytes(), &phc)
            .is_ok()
    })
}

pub(crate) fn supported_hash(hash: &str) -> Option<PasswordHash> {
    use argon2::Params;
    let phc = PasswordHash::new(hash).ok()?;
    let params = Params::try_from(&phc).ok()?;
    (phc.algorithm.as_str() == "argon2id"
        && phc.version == Some(19)
        && phc.salt.is_some()
        && params.output_len() == Some(Params::DEFAULT_OUTPUT_LEN)
        && params.m_cost() == Params::DEFAULT_M_COST
        && params.t_cost() == Params::DEFAULT_T_COST
        && params.p_cost() == Params::DEFAULT_P_COST
        && phc.params.iter().count() == 3
        && ["m", "t", "p"].iter().all(|k| phc.params.get(*k).is_some()))
    .then_some(phc)
}

/// A new API token: 32 random bytes in URL-safe base64 without padding, and its SHA-256 in
/// hex for `sha256` in the configuration.
pub fn new_token() -> (String, String) {
    let token = BASE64_URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>());
    let digest = digest(&token);
    (token, digest)
}

/// The name of the configured token that `token` is; `None` for an unknown token. With no
/// tokens configured on a loopback bind every request is the OS user.
pub fn check_token(state: &AppState, token: Option<&str>) -> Option<String> {
    if state.loopback()
        && state.config().tokens.is_empty()
        && state.config().users.is_empty()
        && token.is_none()
    {
        return Some(state.auth().local_actor.clone());
    }
    let hash = digest(token?);
    state
        .config()
        .tokens
        .iter()
        .find(|t| equal(&hash, &t.sha256))
        .map(|t| t.name.clone())
}

/// The API identity established by a bearer token (401 on rejection).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BearerAuth {
    /// Actor recorded for a client write.
    pub actor: String,
}

impl FromRequestParts<AppState> for BearerAuth {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Response> {
        if let Some(verified) = parts.extensions.get::<Self>() {
            return Ok(verified.clone());
        }
        let mut values = parts.headers.get_all(header::AUTHORIZATION).iter();
        let token = match values.next() {
            None => None,
            Some(value) => {
                let (scheme, token) = value
                    .to_str()
                    .ok()
                    .and_then(|v| v.split_once(' '))
                    .ok_or_else(unauthorized)?;
                if !scheme.eq_ignore_ascii_case("Bearer")
                    || token.is_empty()
                    || values.next().is_some()
                {
                    return Err(unauthorized());
                }
                Some(token)
            }
        };
        check_token(state, token)
            .map(|actor| Self { actor })
            .ok_or_else(unauthorized)
    }
}

fn equal(a: &str, b: &str) -> bool {
    a.as_bytes().ct_eq(b.as_bytes()).into()
}

fn unauthorized() -> Response {
    (
        StatusCode::UNAUTHORIZED,
        axum::Json(serde_json::json!({"error": {"code": "unauthorized", "message": "missing or unknown token"}})),
    )
        .into_response()
}

// WP-41 opts in by using `pub use crate::auth::BearerAuth as Bearer` in
// api.rs. Until then neither its extractor nor its handlers can be invoked.
pub(crate) async fn authorize_api<B: 'static>(
    identity: BearerAuth,
    mut req: Request,
    next: axum::middleware::Next,
) -> Response {
    if std::any::TypeId::of::<B>() != std::any::TypeId::of::<BearerAuth>() {
        return (StatusCode::NOT_IMPLEMENTED, axum::Json(serde_json::json!({"error": {"code": "not_implemented", "message": "not implemented"}}))).into_response();
    }
    req.extensions_mut().insert(identity);
    next.run(req).await
}
fn digest(s: &str) -> String {
    Hash::of(s.as_bytes()).to_string()
}

pub(crate) fn session_cookie(headers: &HeaderMap) -> Option<&str> {
    let mut values = headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|p| p.trim().split_once('='))
        .filter(|(key, _)| *key == SESSION_COOKIE);
    let (_, value) = values.next()?;
    (values.next().is_none()
        && value.len() == 43
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'))
    .then_some(value)
}

pub(crate) fn cookie(state: &AppState, raw: &str, age: u64) -> HeaderValue {
    let secure = if state.config().base_url.is_some() {
        "; Secure"
    } else {
        ""
    };
    format!("{SESSION_COOKIE}={raw}; Path=/; HttpOnly; SameSite=Lax; Max-Age={age}{secure}")
        .parse()
        .expect("generated cookie contains only ASCII")
}

#[derive(Clone, Deserialize, Serialize)]
struct Session {
    actor: String,
    credential: String,
    expires: i64,
}

pub(crate) struct Auth {
    owner: Mutex<Option<std::fs::File>>,
    session_updates: tokio::sync::watch::Sender<()>,
    local_actor: String,
    local_key: String,
    path: PathBuf,
    sessions: RwLock<Arc<HashMap<String, Session>>>,
    session_writer: Mutex<()>,
    failures: Mutex<HashMap<Hash, (u32, Instant)>>,
    checks: Arc<Semaphore>,
}

impl Auth {
    pub(crate) fn load(path: PathBuf, users: &[crate::config::UserEntry]) -> anyhow::Result<Self> {
        Self::load_with(path, users, noted_core::store::fsio::write_atomic)
    }

    fn load_with(
        path: PathBuf,
        users: &[crate::config::UserEntry],
        persist: impl FnOnce(&std::path::Path, &[u8]) -> std::io::Result<()>,
    ) -> anyhow::Result<Self> {
        let owner = crate::config::own_sessions(&path)?;
        let mut sessions: HashMap<String, Session> = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|_| anyhow::anyhow!("invalid sessions.json"))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => HashMap::new(),
            Err(e) => return Err(e.into()),
        };
        let credentials: HashMap<_, _> = users
            .iter()
            .map(|u| (&u.name, digest(&u.password_hash)))
            .collect();
        let previous = sessions.len();
        let now = jiff::Timestamp::now().as_second();
        sessions.retain(|_, row| {
            row.expires > now && credentials.get(&row.actor) == Some(&row.credential)
        });
        if sessions.len() != previous {
            persist(&path, &serde_json::to_vec(&sessions)?)?;
            #[cfg(unix)]
            std::fs::File::open(
                path.parent()
                    .ok_or_else(|| anyhow::anyhow!("invalid session path"))?,
            )?
            .sync_all()?;
        }
        Ok(Self {
            owner: Mutex::new(Some(owner)),
            session_updates: tokio::sync::watch::channel(()).0,
            path,
            sessions: RwLock::new(Arc::new(sessions)),
            session_writer: Mutex::new(()),
            failures: Mutex::default(),
            checks: Arc::new(Semaphore::new(limits::LOGIN_MAX_CONCURRENT)),
            local_key: new_token().0,
            local_actor: noted_core::config::os_user(),
        })
    }

    fn lookup(&self, state: &AppState, raw: &str) -> Option<SignedIn> {
        if state.config().users.is_empty() {
            return Some(SignedIn {
                actor: self.local_actor.clone(),
                csrf: digest(&format!("{}:{raw}", self.local_key)),
            });
        }
        let rows = self.sessions.read().ok()?.clone();
        let row = rows.get(&digest(raw))?;
        let now = jiff::Timestamp::now().as_second();
        if row.expires <= now
            || !state
                .config()
                .users
                .iter()
                .any(|u| u.name == row.actor && digest(&u.password_hash) == row.credential)
        {
            return None;
        }
        Some(SignedIn {
            actor: row.actor.clone(),
            csrf: digest(&format!("csrf:{raw}")),
        })
    }

    pub(crate) fn release_sessions(&self) -> std::io::Result<()> {
        if let Some(owner) = self.owner.lock().unwrap_or_else(|e| e.into_inner()).take() {
            fs4::FileExt::unlock(&owner)?;
        }
        Ok(())
    }

    // Commit the snapshot to disk before publishing it to concurrent requests.
    fn update(&self, f: impl FnOnce(&mut HashMap<String, Session>)) -> Result<(), StatusCode> {
        let _writer = self
            .session_writer
            .lock()
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        let snapshot = self
            .sessions
            .read()
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
            .clone();
        let mut next = (*snapshot).clone();
        let now = jiff::Timestamp::now().as_second();
        next.retain(|_, row| row.expires > now);
        f(&mut next);
        // Prepare and sync without holding up shutdown. Only the atomic rename
        // needs to exclude ownership handoff to the next server.
        let parent = self
            .path
            .parent()
            .ok_or(StatusCode::INTERNAL_SERVER_ERROR)?;
        let mut tmp = tempfile::NamedTempFile::new_in(parent)
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        let bytes = serde_json::to_vec(&next).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        std::io::Write::write_all(&mut tmp, &bytes)
            .and_then(|()| tmp.as_file().sync_all())
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        {
            let owner = self
                .owner
                .lock()
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
            if owner.is_none() {
                return Err(StatusCode::SERVICE_UNAVAILABLE);
            }
            tmp.persist(&self.path)
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        }
        *self
            .sessions
            .write()
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)? = Arc::new(next);
        self.session_updates.send_replace(());
        Ok(())
    }

    pub(crate) async fn session_ended(&self, hash: String) {
        let mut updates = self.session_updates.subscribe();
        loop {
            let expires = self
                .sessions
                .read()
                .ok()
                .and_then(|rows| rows.get(&hash).map(|row| row.expires));
            let Some(deadline) = expires.and_then(|s| {
                std::time::UNIX_EPOCH
                    .checked_add(std::time::Duration::from_secs(s.try_into().ok()?))
            }) else {
                return;
            };
            let Ok(remaining) = deadline.duration_since(std::time::SystemTime::now()) else {
                return;
            };
            tokio::select! {
                () = tokio::time::sleep(remaining) => return,
                result = updates.changed() => if result.is_err() { return; },
            }
        }
    }

    pub(crate) fn logout(&self, raw: &str) -> Result<(), StatusCode> {
        self.update(|rows| {
            rows.remove(&digest(raw));
        })
    }
}

pub(crate) async fn sign_in(
    state: AppState,
    name: String,
    password: String,
) -> Result<String, StatusCode> {
    let permit = state
        .auth()
        .checks
        .clone()
        .try_acquire_owned()
        .map_err(|_| StatusCode::TOO_MANY_REQUESTS)?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let auth = state.auth();
        let key = Hash::of(name.as_bytes());
        {
            let mut failures = auth
                .failures
                .lock()
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
            failures.retain(|_, (_, at)| at.elapsed() < limits::LOGIN_LOCK);
            if failures
                .get(&key)
                .is_some_and(|(n, _)| *n >= limits::LOGIN_MAX_FAILURES)
            {
                return Err(StatusCode::TOO_MANY_REQUESTS);
            }
        }
        let users = &state.config().users;
        let user = users.iter().find(|u| u.name == name);
        // Use a configured PHC (including its work factor) even for an unknown name.
        let phc = &user
            .or(users.first())
            .ok_or(StatusCode::UNAUTHORIZED)?
            .password_hash;
        let valid = verify_password(phc, &password) && user.is_some();
        {
            let mut failures = auth
                .failures
                .lock()
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
            let entry = failures.entry(key).or_insert((0, Instant::now()));
            if entry.0 >= limits::LOGIN_MAX_FAILURES {
                return Err(StatusCode::TOO_MANY_REQUESTS);
            }
            if !valid {
                entry.0 += 1;
                entry.1 = Instant::now();
                return Err(StatusCode::UNAUTHORIZED);
            }
            failures.remove(&key);
        }
        let (raw, hash) = new_token();
        let expires =
            jiff::Timestamp::now().as_second() + limits::SESSION_LIFETIME.as_secs() as i64;
        auth.update(|rows| {
            rows.insert(
                hash,
                Session {
                    actor: name,
                    credential: digest(phc),
                    expires,
                },
            );
        })?;
        Ok(raw)
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

/// Resolves the browser identity and issues the first loopback page's CSRF cookie.
pub(crate) async fn page_session(
    axum::extract::State(state): axum::extract::State<AppState>,
    mut req: Request,
    next: axum::middleware::Next,
) -> Response {
    let path = req.uri().path();
    if path.starts_with("/api/") || path.starts_with("/static/") || path == "/healthz" {
        return next.run(req).await;
    }
    let existing = session_cookie(req.headers());
    let new_cookie = (state.config().users.is_empty()
        && matches!(*req.method(), Method::GET | Method::HEAD)
        && existing.is_none())
    .then(|| new_token().0);
    let user = existing
        .or(new_cookie.as_deref())
        .and_then(|raw| state.auth().lookup(&state, raw));
    if let Some(user) = &user {
        req.extensions_mut().insert(user.clone());
    }
    let mut response = next.run(req).await;
    if let (Some(user), Some(pending)) = (
        user,
        response
            .extensions()
            .get::<crate::pages::layout::PendingPage>(),
    ) {
        response = pending.render(&user, state.has_remote());
    }
    if let Some(raw) = new_cookie {
        response.headers_mut().append(
            header::SET_COOKIE,
            cookie(&state, &raw, limits::SESSION_LIFETIME.as_secs()),
        );
    }
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A body that is always ready: `total` bytes in frames of 64 kB, each byte the low byte of
    /// its position.
    fn always_ready(
        total: usize,
    ) -> impl futures_util::Stream<Item = Result<axum::body::Bytes, axum::Error>> + Unpin {
        let mut sent = 0usize;
        futures_util::stream::iter(std::iter::from_fn(move || {
            (sent < total).then(|| {
                let end = (sent + 64 * 1024).min(total);
                let frame: Vec<u8> = (sent..end).map(|i| i as u8).collect();
                sent = end;
                Ok::<_, axum::Error>(axum::body::Bytes::from(frame))
            })
        }))
    }

    #[test]
    fn a_body_that_is_always_ready_is_paced_counted_and_loses_nothing() {
        use futures_util::Stream;
        use futures_util::task::noop_waker;
        use std::{pin::Pin, task::Context, task::Poll};
        let total = 20 * 1024 * 1024usize;
        let tally = Arc::new(Tally::default());
        let mut body = Metered::new(always_ready(total), tally.clone());
        let waker = noop_waker();
        let mut cx = Context::from_waker(&waker);
        let (mut taken, mut longest, mut run, mut pauses) = (0usize, 0usize, 0usize, 0usize);
        loop {
            match Pin::new(&mut body).poll_next(&mut cx) {
                Poll::Ready(Some(Ok(bytes))) => {
                    assert!(
                        bytes
                            .iter()
                            .enumerate()
                            .all(|(i, b)| *b == (taken + i) as u8),
                        "the bytes are the sent ones, in order"
                    );
                    taken += bytes.len();
                    run += bytes.len();
                    longest = longest.max(run);
                    // The reader hands every byte on as data.
                    tally.delivered(bytes.len());
                }
                Poll::Ready(Some(Err(error))) => panic!("{error}"),
                Poll::Ready(None) => break,
                Poll::Pending => {
                    run = 0;
                    pauses += 1;
                }
            }
        }
        assert_eq!(taken, total);
        assert!(longest <= PACE_BYTES, "{longest} bytes in a row");
        assert!(pauses >= total / PACE_BYTES - 1, "{pauses} pauses");
        assert_eq!(tally.stopped(), None);
    }

    #[test]
    fn a_body_whose_bytes_are_never_handed_on_is_stopped_when_the_bound_is_passed() {
        use futures_util::Stream;
        use futures_util::task::noop_waker;
        use std::{pin::Pin, task::Context, task::Poll};
        let tally = Arc::new(Tally::default());
        let mut body = Metered::new(always_ready(64 * 1024 * 1024), tally.clone());
        let waker = noop_waker();
        let mut cx = Context::from_waker(&waker);
        let mut taken = 0u64;
        let error = loop {
            match Pin::new(&mut body).poll_next(&mut cx) {
                Poll::Ready(Some(Ok(bytes))) => taken += bytes.len() as u64,
                Poll::Ready(Some(Err(error))) => break error,
                Poll::Ready(None) => panic!("the body ended, it was not stopped"),
                Poll::Pending => {}
            }
        };
        assert_eq!(error.to_string(), "the upload was stopped");
        assert_eq!(tally.stopped(), Some(Stop::TooMuch));
        assert!(
            taken <= limits::MAX_FORM_BYTES,
            "the reader was given {taken} bytes that it did not hand on"
        );
        assert!(taken + PACE_BYTES as u64 > limits::MAX_FORM_BYTES);
        // Once stopped it stays stopped.
        assert!(matches!(
            Pin::new(&mut body).poll_next(&mut cx),
            Poll::Ready(Some(Err(_)))
        ));
    }

    #[test]
    fn old_session_writer_cannot_publish_after_handoff() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sessions.json");
        let old = Auth::load(path.clone(), &[]).unwrap();
        old.release_sessions().unwrap();
        let current = Auth::load(path.clone(), &[]).unwrap();
        current
            .update(|rows| {
                rows.insert(
                    "fake-session".into(),
                    Session {
                        actor: "fixture".into(),
                        credential: "fake-credential".into(),
                        expires: i64::MAX,
                    },
                );
            })
            .unwrap();
        let saved = std::fs::read(&path).unwrap();
        assert_eq!(
            old.logout("fake-old-cookie"),
            Err(StatusCode::SERVICE_UNAVAILABLE)
        );
        assert_eq!(std::fs::read(path).unwrap(), saved);
    }

    #[test]
    fn server_cannot_acquire_auth_state_if_revocation_write_fails() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sessions.json");
        std::fs::write(
            &path,
            serde_json::to_vec(&serde_json::json!({"fake-session": {
                "actor":"fixture", "credential":"fake-old-digest", "expires":i64::MAX
            }}))
            .unwrap(),
        )
        .unwrap();
        let err = Auth::load_with(path.clone(), &[], |_, bytes| {
            assert_eq!(bytes, b"{}");
            Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied))
        })
        .err()
        .unwrap();
        assert_eq!(
            err.downcast::<std::io::Error>().unwrap().kind(),
            std::io::ErrorKind::PermissionDenied
        );
        let _auth = Auth::load(path.clone(), &[]).unwrap();
        assert_eq!(std::fs::read(path).unwrap(), b"{}");
    }
}
