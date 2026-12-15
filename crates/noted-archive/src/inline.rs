//! Making an HTML page self-contained (§8 step 4): scripts removed, stylesheets, images and
//! icons inlined.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use base64::prelude::*;
use cssparser::{Parser, Token, serialize_string};
use dom_query::Document;
use encoding_rs::{Encoding, UTF_8};
use noted_core::limits::{ARCHIVE_MAX_ASSET_BYTES, MAX_BLOB_BYTES, MAX_REDIRECTS};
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
    /// Warnings for assets that could not be embedded.
    pub warnings: Vec<String>,
}

/// Rewrites a page: removes `<script>`, event-handler attributes and
/// `<meta http-equiv=refresh>`; replaces stylesheet links by `<style>` and the `url()`s in
/// CSS, images and icons by `data:` URIs; adds a comment with `source` and `at`.
///
/// `fetch_asset` is called once per distinct absolute asset URL; an `Err` holds the warning
/// for that asset, which is replaced by an inert placeholder.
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
        let result = crate::guard::validate_url(url)
            .map_err(|err| err.to_string())
            .and_then(|()| (self.fetch)(url))
            .and_then(|fetched| {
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
                self.warnings
                    .push(format!("{}: {reason}", crate::guard::display_url(url)));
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
        let mut url = match self.asset_url(raw, base) {
            Ok(url) => url?,
            Err(()) => return Some("data:,".into()),
        };
        let fragment = url.fragment().map(str::to_owned);
        url.set_fragment(None);
        let Some(loaded) = self.load(&url) else {
            return Some("data:,".into());
        };
        let asset = &loaded.asset;
        let size = asset.body.len().div_ceil(3) * 4
            + asset.media_type.len()
            + "data:;base64,".len()
            + fragment.as_ref().map_or(0, |s| s.len() + 1);
        if !self.reserve(size) {
            return Some("data:,".into());
        }
        Some({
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
        let mut out = String::new();
        let mut copied = 0;
        let mut cursor = 0;
        while cursor < css.len() {
            // Start at each token boundary to visit the contents of ordinary blocks without
            // recursive descent. Within an import, use the parser's balanced-block skipping.
            let mut input = Parser::new(&css[cursor..]);
            let state = input.state();
            let Ok(token) = input.next_including_whitespace_and_comments() else {
                break;
            };
            let replacement = match token {
                Token::AtKeyword(name) if name.eq_ignore_ascii_case("import") => {
                    input.skip_whitespace();
                    let start = cursor + input.position().byte_index();
                    let url = input
                        .try_parse(Parser::expect_url_or_string)
                        .ok()
                        .and_then(|s| self.import(&s, base, encoding));
                    let end = cursor + input.position().byte_index();
                    skip_import_tail(&mut input);
                    url.map(|url| (start..end, url))
                }
                Token::UnquotedUrl(raw) => self
                    .data(raw, base)
                    .map(|url| (cursor..cursor + input.position().byte_index(), url)),
                Token::Function(name) if name.eq_ignore_ascii_case("url") => {
                    input.reset(&state);
                    let url = input.expect_url().ok().and_then(|s| self.data(&s, base));
                    url.map(|url| (cursor..cursor + input.position().byte_index(), url))
                }
                _ => None,
            };
            if let Some((target, url)) = replacement {
                out.push_str(&css[copied..target.start]);
                out.push_str("url(");
                serialize_string(&url, &mut out).expect("writing to a String is infallible");
                out.push(')');
                copied = target.end;
            }
            cursor += input.position().byte_index();
        }
        out.push_str(&css[copied..]);
        out
    }

    fn import(&mut self, raw: &str, base: &Url, encoding: &'static Encoding) -> Option<String> {
        let mut url = match self.asset_url(raw, base) {
            Ok(url) => url?,
            Err(()) => return Some("data:text/css,".into()),
        };
        url.set_fragment(None);
        if let Some(css) = self.stylesheet(&url, encoding) {
            // A CSS data URL preserves the import boundary, cascade order, layer/supports
            // qualifiers and media query exactly as written in the importing sheet.
            let prefix = "data:text/css;charset=utf-8;base64,";
            if self.reserve(prefix.len() + css.len().div_ceil(3) * 4) {
                return Some(format!("{prefix}{}", BASE64_STANDARD.encode(css)));
            }
        }
        Some("data:text/css,".into())
    }

    fn warn_import(&mut self, url: &Url, reason: &str) {
        if self.warned_imports.insert(url.clone()) {
            self.warnings
                .push(format!("{}: {reason}", crate::guard::display_url(url)));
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

    fn asset_url(&mut self, raw: &str, base: &Url) -> Result<Option<Url>, ()> {
        let raw = raw.trim();
        if raw.is_empty() || raw.starts_with('#') {
            return Ok(None);
        }
        match base.join(raw) {
            Ok(url) if url.scheme() != "data" => Ok(Some(url)),
            Ok(_) => Ok(None),
            Err(err) => {
                self.warnings.push(format!("invalid asset URL: {err}"));
                Err(())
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

fn skip_import_tail(input: &mut Parser<'_>) {
    // next() skips balanced functions/blocks with an explicit stack. A semicolon inside
    // supports(...) or a quoted string therefore cannot end this rule.
    while let Ok(token) = input.next() {
        match token {
            Token::Semicolon | Token::CloseCurlyBracket => break,
            Token::CurlyBracketBlock => {
                input.skip_whitespace();
                break;
            }
            _ => (),
        }
    }
}

pub(crate) fn title(doc: &Document) -> Option<String> {
    let text = doc.select_single("title").text();
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// Extracts readable body text for offline display, without loading or interpreting resources.
pub fn readable_html(bytes: &[u8]) -> String {
    let doc = Document::from(crate::text::html(bytes, None).0.as_ref());
    doc.select("script, style, template, [hidden]").remove();
    doc.select_single("body").formatted_text().to_string()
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
            let url = match assets.asset_url(&href, &base) {
                Ok(Some(url)) => url,
                Ok(None) => continue,
                Err(()) => {
                    node.remove();
                    continue;
                }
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
            } else {
                node.remove();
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
    let comment_url = crate::guard::display_url(source).replace('>', "%3E");
    Inlined {
        html: format!(
            "{}\n<!-- archived from {comment_url} at {at} -->",
            doc.html()
        ),
        title: title(&doc),
        warnings: assets.warnings,
    }
}
