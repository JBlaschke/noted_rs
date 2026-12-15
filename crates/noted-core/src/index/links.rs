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
    todo!()
}
