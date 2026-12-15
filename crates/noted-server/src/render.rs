//! Markdown to sanitized HTML for the pages (D15, end of §10.2).

// Stub of WP-00: WP-31 implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use noted_core::{Index, Resource};

/// What rendering needs to know about the item whose body is rendered.
#[derive(Debug, Clone, Copy)]
pub struct RenderCtx<'a> {
    /// Decides whether a `noted:` link is known or broken.
    pub index: &'a Index,
    /// The item's resources: a link whose URL equals one with an archive gets an "archived
    /// copy" link to `/blobs/{sha256}`.
    pub resources: &'a [Resource],
}

/// Renders a body: `pulldown-cmark` with tables, task lists, strikethrough and footnotes;
/// `noted:` links rewritten to `/items/{id}` (class `broken` when unknown); the result
/// passed through `ammonia`.
pub fn render_markdown(body: &str, ctx: &RenderCtx<'_>) -> String {
    todo!()
}
