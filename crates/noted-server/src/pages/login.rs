//! The session pages: `GET /login`, `POST /login`, `POST /logout` (§10.1).

// Stub of WP-00: WP-30 implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use axum::Form;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::response::Response;
use serde::Deserialize;

use crate::app::AppState;
use crate::auth::{CsrfForm, NoFields, SignedIn};
use crate::pages::layout::{self, PageError};

/// The query of `GET /login`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct LoginQuery {
    /// Where to go after sign-in; used only when it is a local path.
    #[serde(default)]
    pub next: Option<String>,
}

/// The form of `POST /login`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct LoginForm {
    /// The user name.
    #[serde(default)]
    pub name: String,
    /// The password.
    #[serde(default)]
    pub password: String,
    /// Where to go after sign-in.
    #[serde(default)]
    pub next: Option<String>,
}

/// `GET /login`: the sign-in form; redirects to `next` when sign-in is not needed.
pub async fn login_form(
    State(state): State<AppState>,
    Query(query): Query<LoginQuery>,
) -> Result<Response, PageError> {
    Ok(layout::not_implemented("Sign in"))
}

/// `POST /login`: checks the password and starts a session. It has no CSRF token, only the
/// cross-site check.
pub async fn login(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<LoginForm>,
) -> Result<Response, PageError> {
    Ok(layout::not_implemented("Sign in"))
}

/// `POST /logout`: ends the session.
pub async fn logout(
    State(state): State<AppState>,
    user: SignedIn,
    CsrfForm(form): CsrfForm<NoFields>,
) -> Result<Response, PageError> {
    Ok(layout::not_implemented("Sign out"))
}
