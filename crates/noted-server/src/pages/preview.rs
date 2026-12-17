use crate::{
    AppState,
    auth::{CsrfForm, SignedIn},
    pages::layout::{self, PageError},
    render::{RenderCtx, page_budget, render_markdown},
};
use axum::{
    extract::{Query, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use noted_core::ops::{self, OpError};
use serde::Deserialize;

/// Submitted fields for preview.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct PreviewQuery {
    pub item: Option<String>,
}

/// Submitted fields for preview.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct PreviewForm {
    pub body: String,
    pub escaped_body: bool,
}

/// Preview page.
pub async fn preview(
    State(state): State<AppState>,
    _user: SignedIn,
    Query(query): Query<PreviewQuery>,
    CsrfForm(form): CsrfForm<PreviewForm>,
) -> Result<Response, PageError> {
    let headers = [(header::CACHE_CONTROL, "no-store")];
    let body = match layout::submitted_text(&form.body, form.escaped_body) {
        Ok(body) => body,
        Err(error) => {
            return Ok((
                StatusCode::UNPROCESSABLE_ENTITY,
                headers,
                maud::html! { p { (error) } },
            )
                .into_response());
        }
    };
    state
        .blocking(move |store, index| {
            let resources = match query.item.and_then(|id| id.parse().ok()) {
                Some(id) => match ops::load_item(store, &id) {
                    Ok((item, _)) => item.resources,
                    Err(OpError::NotFound(_)) => Vec::new(),
                    Err(error) => return Err(error.into()),
                },
                None => Vec::new(),
            };
            // HTML parsing drops literal NUL. Display it as a replacement character;
            // the textarea and the store retain the lossless form representation.
            let body = if body.contains('\0') {
                body.replace('\0', "�")
            } else {
                body
            };
            let ctx = RenderCtx {
                index,
                resources: &resources,
                budget: &page_budget().into(),
            };
            Ok((
                headers,
                maud::Html::from_already_escaped(render_markdown(&body, &ctx)),
            )
                .into_response())
        })
        .await
}
