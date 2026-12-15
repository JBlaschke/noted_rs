//! Sign-in, sessions, CSRF and API tokens (D18, §10.1), and the extractors that page handlers
//! must use so that a page cannot forget a check.

// Stub of WP-00: WP-30 implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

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
        todo!()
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
        todo!()
    }
}

/// The form of a `POST` that has no field besides `csrf`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct NoFields {}

/// A password that cannot be hashed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("cannot hash the password: {0}")]
pub struct AuthError(pub String);

/// The argon2id hash of a password in PHC form, for `password_hash` in the configuration.
pub fn hash_password(password: &str) -> Result<String, AuthError> {
    todo!()
}

/// Whether `password` fits the PHC hash. A hash that does not parse fits nothing.
pub fn verify_password(hash: &str, password: &str) -> bool {
    todo!()
}

/// A new API token: 32 random bytes in URL-safe base64 without padding, and its SHA-256 in
/// hex for `sha256` in the configuration.
pub fn new_token() -> (String, String) {
    todo!()
}

/// The name of the configured token that `token` is; `None` for an unknown token. With no
/// tokens configured on a loopback bind every request is the OS user.
pub fn check_token(state: &AppState, token: Option<&str>) -> Option<String> {
    todo!()
}
