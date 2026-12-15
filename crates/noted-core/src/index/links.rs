//! Links in item bodies, read with `pulldown-cmark` (D15, §4.2).

use crate::id::ItemId;

/// The links of one body.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Links {
    /// The targets of `noted:<ULID>` links, in the order of first appearance, without
    /// duplicates. A `noted:` link that holds no valid id is left out.
    pub items: Vec<ItemId>,
    /// The `http` and `https` link targets, in the order of first appearance, without
    /// duplicates.
    pub urls: Vec<String>,
}

/// Reads the links of a Markdown body: `[text](noted:<ULID>)`, `<noted:<ULID>>` and
/// `http(s)` links. Text in code spans and code blocks is not a link.
pub fn extract(body: &str) -> Links {
    use pulldown_cmark::{Event, Parser, Tag};
    use std::collections::HashSet;

    let mut links = Links::default();
    let mut items = HashSet::new();
    let mut urls = HashSet::new();
    for event in Parser::new(body) {
        let Event::Start(Tag::Link { dest_url, .. }) = event else {
            continue;
        };
        if let Some(target) = dest_url.strip_prefix("noted:") {
            if let Ok(id) = target.parse()
                && items.insert(id)
            {
                links.items.push(id);
            }
        } else if let Some((scheme, _)) = dest_url.split_once("://")
            && (scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
            && urls.insert(dest_url.clone())
        {
            links.urls.push(dest_url.to_string());
        }
    }
    links
}
