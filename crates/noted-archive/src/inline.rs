//! Making an HTML page self-contained (§8 step 4): scripts removed, stylesheets, images and
//! icons inlined.

use url::Url;

/// An asset that was fetched for inlining.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asset {
    /// The media type without parameters, for example `image/png`.
    pub media_type: String,
    /// The bytes.
    pub body: Vec<u8>,
}

/// The result of [`inline_html`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inlined {
    /// The self-contained page.
    pub html: String,
    /// The content of `<title>`, trimmed; `None` when missing or empty.
    pub title: Option<String>,
    /// One sentence per asset that was left as a link.
    pub warnings: Vec<String>,
}

/// Rewrites a page: removes `<script>`, event-handler attributes and
/// `<meta http-equiv=refresh>`; replaces stylesheet links by `<style>` and the `url()`s in
/// CSS, images and icons by `data:` URIs; adds a comment with `source` and `at`.
///
/// `fetch_asset` is called once per distinct absolute asset URL; an `Err` holds the warning
/// for that asset, which then stays a link.
pub fn inline_html(
    html: &str,
    source: &Url,
    at: jiff::Timestamp,
    fetch_asset: &mut dyn FnMut(&Url) -> Result<Asset, String>,
) -> Inlined {
    todo!()
}
