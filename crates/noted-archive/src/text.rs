//! Decode only the documents that the archiver will parse as text.

use std::borrow::Cow;
use std::sync::LazyLock;

use dom_query::Document;
use encoding_rs::{Encoding, UTF_8};
use regex::Regex;

pub(crate) fn charset(content_type: &str) -> Option<&'static Encoding> {
    // Consume complete parameters: a quoted parameter value can itself contain semicolons.
    static PARAM: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#";\s*([^\s;=]+)\s*=\s*(?:"((?:\\.|[^"\\])*)"|([^\s;]+))"#)
            .expect("constant MIME parameter pattern")
    });
    PARAM.captures_iter(content_type).find_map(|caps| {
        let value = caps.get(2).or_else(|| caps.get(3))?;
        if caps[1].eq_ignore_ascii_case("charset") {
            Encoding::for_label_no_replacement(value.as_str().as_bytes())
        } else {
            None
        }
    })
}

fn meta_charset(bytes: &[u8]) -> Option<&'static Encoding> {
    // HTML requires the declaration within its first 1024 bytes. The parser handles quoted
    // attributes, case folding, and declarations inside comments or script text.
    let prefix = String::from_utf8_lossy(&bytes[..bytes.len().min(1024)]);
    let doc = Document::from(prefix.as_ref());
    for meta in doc.select("meta").iter() {
        if let Some(label) = meta.attr("charset")
            && let Some(enc) = Encoding::for_label_no_replacement(label.as_bytes())
        {
            return Some(enc);
        }
        if meta
            .attr("http-equiv")
            .is_some_and(|v| v.trim().eq_ignore_ascii_case("content-type"))
            && let Some(content) = meta.attr("content")
            && let Some(enc) = charset(&content)
        {
            return Some(enc);
        }
    }
    None
}

pub(crate) fn html<'a>(
    bytes: &'a [u8],
    header: Option<&'static Encoding>,
) -> (Cow<'a, str>, &'static Encoding) {
    let encoding = Encoding::for_bom(bytes)
        .map(|(enc, _)| enc)
        .or(header)
        .or_else(|| meta_charset(bytes))
        .unwrap_or(UTF_8);
    (encoding.decode(bytes).0, encoding)
}

pub(crate) fn stylesheet<'a>(
    bytes: &'a [u8],
    header: Option<&'static Encoding>,
    inherited: &'static Encoding,
) -> (Cow<'a, str>, &'static Encoding) {
    let declaration = || {
        let rest = bytes
            .get(..bytes.len().min(1024))?
            .strip_prefix(b"@charset \"")?;
        let end = rest.windows(2).position(|pair| pair == b"\";")?;
        Encoding::for_label_no_replacement(&rest[..end])
    };
    // decode() sniffs a BOM before applying the supplied encoding.
    let (css, encoding, _) = header
        .or_else(declaration)
        .unwrap_or(inherited)
        .decode(bytes);
    (css, encoding)
}
