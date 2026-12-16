//! The session pages: `GET /login`, `POST /login`, `POST /logout` (§10.1).

use axum::Form;
use axum::extract::{FromRequest, Query, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Redirect, Response};
use maud::{Html, html};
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
#[derive(Clone, Default, Deserialize)]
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
    if state.config().users.is_empty() {
        let next = destination(query.next.as_deref(), "/board");
        return Ok(Redirect::to(next).into_response());
    }
    let next = destination(query.next.as_deref(), "/tree");
    Ok(form_page(state.dashboard(), next, "", None).into_response())
}

/// `POST /login`: checks the password and starts a session. It has no CSRF token, only the
/// cross-site check.
pub async fn login(State(state): State<AppState>, request: Request) -> Result<Response, PageError> {
    if !crate::guard::request_same_site(&state, request.headers()) {
        return Ok(StatusCode::FORBIDDEN.into_response());
    }
    let Form(form) = match Form::<LoginForm>::from_request(request, &state).await {
        Ok(form) => form,
        Err(rejection) => return Ok(rejection.status().into_response()),
    };
    let next = destination(form.next.as_deref(), "/tree");
    match crate::auth::sign_in(state.clone(), form.name.clone(), form.password).await {
        Ok(raw) => {
            let mut response = Redirect::to(next).into_response();
            response.headers_mut().insert(
                header::SET_COOKIE,
                crate::auth::cookie(&state, &raw, noted_core::limits::SESSION_LIFETIME.as_secs()),
            );
            Ok(response)
        }
        Err(status) => {
            let message = match status {
                StatusCode::UNAUTHORIZED => "incorrect name or password",
                StatusCode::TOO_MANY_REQUESTS => "too many attempts; try again later",
                _ => "could not sign in",
            };
            Ok((
                status,
                form_page(state.dashboard(), next, &form.name, Some(message)),
            )
                .into_response())
        }
    }
}

/// `POST /logout`: ends the session.
pub async fn logout(
    State(state): State<AppState>,
    _: SignedIn,
    headers: HeaderMap,
    _: CsrfForm<NoFields>,
) -> Result<Response, PageError> {
    if !state.config().users.is_empty() {
        let Some(raw) = crate::auth::session_cookie(&headers).map(str::to_owned) else {
            return Ok(StatusCode::UNAUTHORIZED.into_response());
        };
        let session_state = state.clone();
        if let Err(status) = state
            .blocking(move |_, _| session_state.auth().logout(&raw))
            .await
        {
            return Ok(status.into_response());
        }
    }
    let mut response = Redirect::to("/login").into_response();
    response
        .headers_mut()
        .insert(header::SET_COOKIE, crate::auth::cookie(&state, "", 0));
    Ok(response)
}

fn destination<'a>(next: Option<&'a str>, fallback: &'a str) -> &'a str {
    next.filter(|s| {
        s.starts_with('/')
            && !s.starts_with("//")
            && !s.contains('\\')
            && s.bytes().all(|b| b.is_ascii_graphic())
    })
    .unwrap_or(fallback)
}

fn form_page(store: layout::Dashboard, next: &str, name: &str, message: Option<&str>) -> Html {
    let frame = layout::Layout {
        // v1.1 adapter: WP-110a replaces this body.
        editor: false,
        title: "Sign in",
        user: None,
        store,
        tab: None,
    };
    layout::page(
        &frame,
        html! {
            form.card.sign-in method="post" action="/login" {
                @if let Some(message) = message { p.errors role="alert" { (message) } }
                input type="hidden" name="next" value=(next);
                label { "Name" input name="name" value=(name) autocomplete="username" required; }
                label { "Password" input type="password" name="password" autocomplete="current-password" required; }
                button.btn type="submit" { "Sign in" }
            }
        },
    )
}
