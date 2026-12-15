//! Making an HTML page self-contained (§8 step 4): scripts removed, stylesheets, images and
//! icons inlined.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::LazyLock;

use base64::prelude::*;
use dom_query::Document;
use encoding_rs::{Encoding, UTF_8};
use noted_core::limits::{ARCHIVE_MAX_ASSET_BYTES, MAX_BLOB_BYTES, MAX_REDIRECTS};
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
    inline_resolved(html, source, at, UTF_8, &mut |url| {
        fetch_asset(url).map(|asset| Fetched {
            url: url.clone(),
            asset,
            encoding: None,
        })
    })
}

pub(crate) struct Fetched {
    pub(crate) url: Url,
    pub(crate) asset: Asset,
    pub(crate) encoding: Option<&'static Encoding>,
}

type AssetLoader<'a> = dyn FnMut(&Url) -> Result<Fetched, String> + 'a;

struct Assets<'a> {
    fetch: &'a mut AssetLoader<'a>,
    cache: HashMap<Url, Option<Rc<Fetched>>>,
    stylesheets: Vec<Url>,
    warned_imports: HashSet<Url>,
    warnings: Vec<String>,
    // Bound expansion even when thousands of elements refer to the same large asset.
    space: usize,
}

impl Assets<'_> {
    fn load(&mut self, url: &Url) -> Option<Rc<Fetched>> {
        if let Some(cached) = self.cache.get(url) {
            return cached.clone();
        }
        let result = (self.fetch)(url).and_then(|fetched| {
            if fetched.asset.body.len() as u64 > ARCHIVE_MAX_ASSET_BYTES {
                Err(format!("asset exceeds {ARCHIVE_MAX_ASSET_BYTES} bytes"))
            } else {
                Ok(Rc::new(fetched))
            }
        });
        let cached = match result {
            Ok(asset) => {
                if asset.url != *url {
                    self.cache
                        .entry(asset.url.clone())
                        .or_insert_with(|| Some(asset.clone()));
                }
                Some(asset)
            }
            Err(reason) => {
                self.warnings.push(format!("{url}: {reason}"));
                None
            }
        };
        self.cache.insert(url.clone(), cached.clone());
        cached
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
        let mut url = self.asset_url(raw, base)?;
        let fragment = url.fragment().map(str::to_owned);
        url.set_fragment(None);
        let Some(loaded) = self.load(&url) else {
            url.set_fragment(fragment.as_deref());
            return self.reserve(url.as_str().len()).then(|| url.to_string());
        };
        let asset = &loaded.asset;
        let size = asset.body.len().div_ceil(3) * 4
            + asset.media_type.len()
            + "data:;base64,".len()
            + fragment.as_ref().map_or(0, |s| s.len() + 1);
        self.reserve(size).then(|| {
            let mut data = format!(
                "data:{};base64,{}",
                asset.media_type,
                BASE64_STANDARD.encode(&asset.body)
            );
            if let Some(fragment) = fragment {
                data.push('#');
                data.push_str(&fragment);
            }
            data
        })
    }

    fn css(&mut self, css: &str, base: &Url, encoding: &'static Encoding) -> String {
        static REFERENCE: LazyLock<Regex> = LazyLock::new(|| {
            // Consume complete comments and strings so that example URLs inside them stay text.
            Regex::new(
                r#"(?isx)
                /\*.*?(?:\*/|$) |
                (?P<import>@import\b(?:\s|/\*.*?\*/)*)?
                (?: \burl\(\s*(?: "([^"\\]*)" | '([^'\\]*)' | ([^()'"\s]+) )\s*\)
                  | "((?:\\.|[^"\\])*)" | '((?:\\.|[^'\\])*)' )"#,
            )
            .expect("constant CSS reference pattern")
        });
        REFERENCE
            .replace_all(css, |caps: &Captures<'_>| {
                let import = caps.name("import");
                // Groups 2..=4 are url() arguments; 5 and 6 are standalone quoted strings.
                let groups = if import.is_some() { 2..=6 } else { 2..=4 };
                let Some(raw) = groups.filter_map(|i| caps.get(i)).next() else {
                    return caps[0].to_owned();
                };
                let value = if import.is_some() {
                    self.import(raw.as_str(), base, encoding)
                } else {
                    self.data(raw.as_str(), base)
                };
                value
                    .map(|url| {
                        format!(
                            "{}url(\"{}\")",
                            import.map_or("", |_| "@import "),
                            url.replace('\\', "%5C").replace('"', "%22")
                        )
                    })
                    .unwrap_or_else(|| caps[0].to_owned())
            })
            .into_owned()
    }

    fn import(&mut self, raw: &str, base: &Url, encoding: &'static Encoding) -> Option<String> {
        let mut url = self.asset_url(raw, base)?;
        url.set_fragment(None);
        if let Some(css) = self.stylesheet(&url, encoding) {
            // A CSS data URL preserves the import boundary, cascade order, layer/supports
            // qualifiers and media query exactly as written in the importing sheet.
            let prefix = "data:text/css;charset=utf-8;base64,";
            if self.reserve(prefix.len() + css.len().div_ceil(3) * 4) {
                return Some(format!("{prefix}{}", BASE64_STANDARD.encode(css)));
            }
        }
        self.reserve(url.as_str().len()).then(|| url.to_string())
    }

    fn warn_import(&mut self, url: &Url, reason: &str) {
        if self.warned_imports.insert(url.clone()) {
            self.warnings.push(format!("{url}: {reason}"));
        }
    }

    fn stylesheet(&mut self, url: &Url, inherited: &'static Encoding) -> Option<String> {
        if self.stylesheets.len() >= MAX_REDIRECTS as usize {
            self.warn_import(url, "stylesheet import nesting limit reached");
            return None;
        }
        let fetched = self.load(url)?;
        if self.stylesheets.contains(&fetched.url) {
            self.warn_import(url, "cyclic stylesheet import");
            return None;
        }
        let raw_size = fetched.asset.body.len();
        if !self.reserve(raw_size) {
            return None;
        }
        let (css, encoding) =
            crate::text::stylesheet(&fetched.asset.body, fetched.encoding, inherited);
        // @charset applies to the original file, not the embedded UTF-8 style element.
        let rules = css
            .strip_prefix("@charset \"")
            .and_then(|s| s.split_once("\";"))
            .map_or(css.as_ref(), |(_, rules)| rules);
        if !self.reserve(rules.len().saturating_sub(raw_size)) {
            return None;
        }
        self.stylesheets.push(fetched.url.clone());
        let rewritten = self.css(rules, &fetched.url, encoding);
        self.stylesheets.pop();
        Some(rewritten)
    }

    fn asset_url(&mut self, raw: &str, base: &Url) -> Option<Url> {
        let raw = raw.trim();
        if raw.is_empty() || raw.starts_with('#') {
            return None;
        }
        match base.join(raw) {
            Ok(url) if url.scheme() != "data" => Some(url),
            Ok(_) => None,
            Err(err) => {
                self.warnings
                    .push(format!("invalid asset URL {raw}: {err}"));
                None
            }
        }
    }

    fn srcset(&mut self, mut candidates: &str, base: &Url) -> String {
        let mut out = String::new();
        // A candidate URL ends at whitespace; commas inside it (especially data:) are data.
        while !candidates.is_empty() {
            candidates =
                candidates.trim_start_matches(|c: char| c == ',' || c.is_ascii_whitespace());
            if candidates.is_empty() {
                break;
            }
            let end = candidates
                .find(|c: char| c.is_ascii_whitespace())
                .unwrap_or(candidates.len());
            let token = &candidates[..end];
            candidates = &candidates[end..];
            let raw = token.trim_end_matches(',');
            if !out.is_empty() {
                out.push_str(", ");
            }
            out.push_str(self.data(raw, base).as_deref().unwrap_or(raw));
            if token == raw {
                let (descriptor, rest) = candidates.split_once(',').unwrap_or((candidates, ""));
                out.push_str(descriptor.trim_end());
                candidates = rest;
            }
        }
        out
    }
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
    encoding: &'static Encoding,
    fetch: &mut AssetLoader<'_>,
) -> Inlined {
    let doc = Document::from(html);
    let mut assets = Assets {
        fetch,
        cache: HashMap::new(),
        stylesheets: Vec::new(),
        warned_imports: HashSet::new(),
        warnings: Vec::new(),
        space: MAX_BLOB_BYTES as usize,
    };
    let base = doc
        .select_single("base[href]")
        .attr("href")
        .and_then(|href| source.join(&href).ok())
        .unwrap_or_else(|| source.clone());
    doc.select("script").remove();
    doc.select("meta[charset]").remove();
    for node in doc.select("meta[http-equiv]").iter() {
        if node.attr("http-equiv").is_some_and(|v| {
            v.trim().eq_ignore_ascii_case("refresh")
                || v.trim().eq_ignore_ascii_case("content-type")
        }) {
            node.remove();
        }
    }
    doc.select_single("head")
        .prepend_html(r#"<meta charset="utf-8">"#);
    for node in doc.select("*").iter() {
        for attr in node.attrs() {
            let name: &str = attr.name.local.as_ref();
            if name.starts_with("on") {
                node.remove_attr(name);
            }
        }
        if let Some(style) = node.attr("style") {
            node.set_attr("style", &assets.css(&style, &base, encoding));
        }
    }
    for node in doc.select("style").iter() {
        node.set_text(
            &assets
                .css(&node.text(), &base, encoding)
                .replace("</", "\\3c /"),
        );
    }
    for node in doc.select("link[rel][href]").iter() {
        let rel = node.attr("rel").unwrap_or_default().to_ascii_lowercase();
        let href = node.attr("href").unwrap_or_default();
        if rel.split_ascii_whitespace().any(|v| v == "stylesheet") {
            let Some(url) = assets.asset_url(&href, &base) else {
                continue;
            };
            if let Some(css) = assets.stylesheet(&url, encoding) {
                let media = node.attr("media");
                node.rename("style");
                node.remove_all_attrs();
                if let Some(media) = media {
                    node.set_attr("media", &media);
                }
                // Raw-text HTML elements do not escape a literal closing tag in CSS strings.
                node.set_text(&css.replace("</", "\\3c /"));
            } else if assets.reserve(url.as_str().len()) {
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
    for node in doc.select("img[srcset], picture source[srcset]").iter() {
        let candidates = node.attr("srcset").unwrap_or_default();
        node.set_attr("srcset", &assets.srcset(&candidates, &base));
    }
    let comment_url = source.as_str().replace('>', "%3E");
    Inlined {
        html: format!(
            "{}\n<!-- archived from {comment_url} at {at} -->",
            doc.html()
        ),
        title: title(&doc),
        warnings: assets.warnings,
    }
}
