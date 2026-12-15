//! Search over titles (fuzzy, `nucleo-matcher`), tags and body text (substring).

use serde::{Deserialize, Serialize};

use crate::id::ItemId;

/// Where a search hit was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HitField {
    /// A fuzzy match in the title.
    Title,
    /// A tag contains the query.
    Tag,
    /// The body contains the query.
    Body,
}

/// One search result. An item appears once, with its best field.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchHit {
    /// The item.
    pub id: ItemId,
    /// Where the query matched.
    pub field: HitField,
    /// Higher is better; comparable only within one field.
    pub score: u32,
    /// For a tag hit the tag, for a body hit the line that matched, cut to about 120
    /// characters; `None` for a title hit.
    pub snippet: Option<String>,
}
