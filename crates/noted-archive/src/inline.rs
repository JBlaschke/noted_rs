//! Making an HTML page self-contained (§8 step 4): scripts removed, stylesheets, images and
//! icons inlined.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::LazyLock;

use base64::prelude::*;
use dom_query::Document;
use noted_core::limits::{ARCHIVE_MAX_ASSET_BYTES, MAX_BLOB_BYTES};
use regex::{Captures, Regex};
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
    inline_resolved(html, source, at, &mut |url| {
        fetch_asset(url).map(|asset| (url.clone(), asset))
    })
}

type AssetLoader<'a> = dyn FnMut(&Url) -> Result<(Url, Asset), String> + 'a;

struct Assets<'a> {
    fetch: &'a mut AssetLoader<'a>,
    cache: HashMap<Url, Option<Rc<(Url, Asset)>>>,
    warnings: Vec<String>,
    // Bound expansion even when thousands of elements refer to the same large asset.
    space: usize,
}

impl Assets<'_> {
    fn load(&mut self, url: &Url) -> Option<Rc<(Url, Asset)>> {
        self.cache
            .entry(url.clone())
            .or_insert_with(|| {
                let result = (self.fetch)(url).and_then(|(final_url, asset)| {
                    if asset.body.len() as u64 > ARCHIVE_MAX_ASSET_BYTES {
                        Err(format!("asset exceeds {ARCHIVE_MAX_ASSET_BYTES} bytes"))
                    } else {
                        Ok(Rc::new((final_url, asset)))
                    }
                });
                match result {
                    Ok(asset) => Some(asset),
                    Err(reason) => {
                        self.warnings.push(format!("{url}: {reason}"));
                        None
                    }
                }
            })
            .clone()
    }

    fn reserve(&mut self, n: usize) -> bool {
        if let Some(left) = self.space.checked_sub(n) {
            self.space = left;
            true
        } else {
            let warning = "remaining assets exceed the archive blob limit";
            if self.warnings.last().map(String::as_str) != Some(warning) {
                self.warnings.push(warning.into());
            }
            false
        }
    }

    fn data(&mut self, raw: &str, base: &Url) -> Option<String> {
        let url = asset_url(raw, base)?;
        let Some(loaded) = self.load(&url) else {
            return self.reserve(url.as_str().len()).then(|| url.to_string());
        };
        let asset = &loaded.1;
        let size =
            asset.body.len().div_ceil(3) * 4 + asset.media_type.len() + "data:;base64,".len();
        self.reserve(size).then(|| {
            format!(
                "data:{};base64,{}",
                asset.media_type,
                BASE64_STANDARD.encode(&asset.body)
            )
        })
    }

    fn css(&mut self, css: &str, base: &Url) -> String {
        static URL: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r#"(?i)\burl\(\s*(?:"([^"]*)"|'([^']*)'|([^()'"\s]+))\s*\)"#)
                .expect("constant CSS pattern")
        });
        URL.replace_all(css, |caps: &Captures<'_>| {
            caps.iter()
                .skip(1)
                .flatten()
                .next()
                .and_then(|m| self.data(m.as_str(), base))
                .map(|s| format!("url(\"{}\")", s.replace('\\', "%5C").replace('"', "%22")))
                .unwrap_or_else(|| caps[0].to_owned())
        })
        .into_owned()
    }
}

fn asset_url(raw: &str, base: &Url) -> Option<Url> {
    let raw = raw.trim();
    if raw.is_empty() || raw.starts_with('#') {
        return None;
    }
    base.join(raw).ok().filter(|url| url.scheme() != "data")
}

pub(crate) fn title(doc: &Document) -> Option<String> {
    let text = doc.select_single("title").text();
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

pub(crate) fn inline_resolved(
    html: &str,
    source: &Url,
    at: jiff::Timestamp,
    fetch: &mut AssetLoader<'_>,
) -> Inlined {
    let doc = Document::from(html);
    let mut assets = Assets {
        fetch,
        cache: HashMap::new(),
        warnings: Vec::new(),
        space: MAX_BLOB_BYTES as usize,
    };
    let base = doc
        .select_single("base[href]")
        .attr("href")
        .and_then(|href| source.join(&href).ok())
        .unwrap_or_else(|| source.clone());
    doc.select("script").remove();
    for node in doc.select("meta[http-equiv]").iter() {
        if node
            .attr("http-equiv")
            .is_some_and(|v| v.trim().eq_ignore_ascii_case("refresh"))
        {
            node.remove();
        }
    }
    for node in doc.select("*").iter() {
        for attr in node.attrs() {
            let name: &str = attr.name.local.as_ref();
            if name.starts_with("on") {
                node.remove_attr(name);
            }
        }
        if let Some(style) = node.attr("style") {
            node.set_attr("style", &assets.css(&style, &base));
        }
    }
    for node in doc.select("style").iter() {
        node.set_text(&assets.css(&node.text(), &base).replace('<', "\\3c "));
    }
    for node in doc.select("link[rel][href]").iter() {
        let rel = node.attr("rel").unwrap_or_default().to_ascii_lowercase();
        let href = node.attr("href").unwrap_or_default();
        if rel.split_ascii_whitespace().any(|v| v == "stylesheet") {
            let Some(url) = asset_url(&href, &base) else {
                continue;
            };
            if let Some(asset) = assets.load(&url)
                && assets.reserve(asset.1.body.len())
            {
                let css = assets.css(&String::from_utf8_lossy(&asset.1.body), &asset.0);
                let media = node.attr("media");
                node.rename("style");
                node.remove_all_attrs();
                if let Some(media) = media {
                    node.set_attr("media", &media);
                }
                // Raw-text HTML elements do not escape a literal closing tag in CSS strings.
                node.set_text(&css.replace('<', "\\3c "));
            } else {
                node.set_attr("href", url.as_str());
            }
        } else if rel.split_ascii_whitespace().any(|v| v == "icon")
            && let Some(data) = assets.data(&href, &base)
        {
            node.set_attr("href", &data);
        }
    }
    for node in doc.select("img[src]").iter() {
        if let Some(data) = assets.data(&node.attr("src").unwrap_or_default(), &base) {
            node.set_attr("src", &data);
        }
    }
    let comment_url = source.as_str().replace("--", "%2D%2D");
    Inlined {
        html: format!(
            "<!-- archived from {comment_url} at {at} -->\n{}",
            doc.html()
        ),
        title: title(&doc),
        warnings: assets.warnings,
    }
}
