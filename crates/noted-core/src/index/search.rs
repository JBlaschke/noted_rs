//! Search over titles (fuzzy, `nucleo-matcher`), tags and body text (substring).

use serde::{Deserialize, Serialize};

use crate::id::ItemId;

pub(super) fn query(index: &super::Index, query: &str, limit: usize) -> Vec<SearchHit> {
    use nucleo_matcher::{
        Matcher, Utf32Str,
        pattern::{Atom, AtomKind, CaseMatching, Normalization},
    };
    let query = query.trim();
    if limit == 0 || query.is_empty() {
        return Vec::new();
    }
    let atom = Atom::new(
        query,
        CaseMatching::Ignore,
        Normalization::Smart,
        AtomKind::Fuzzy,
        false,
    );
    let folded = query.to_lowercase();
    let mut matcher = Matcher::default();
    let mut buf = Vec::new();
    let mut hits = Vec::new();
    for (&id, e) in &index.entries {
        let (field, score, snippet) =
            if let Some(score) = atom.score(Utf32Str::new(&e.title, &mut buf), &mut matcher) {
                (HitField::Title, u32::from(score), None)
            } else if let Some(tag) = e.tags.iter().find(|t| t.to_lowercase().contains(&folded)) {
                (HitField::Tag, 0, Some(tag.clone()))
            } else if let Some(line) = index.bodies[&id]
                .lines()
                .find(|l| l.to_lowercase().contains(&folded))
            {
                (HitField::Body, 0, Some(line.chars().take(120).collect()))
            } else {
                continue;
            };
        hits.push(SearchHit {
            id,
            field,
            score,
            snippet,
        });
    }
    hits.sort_by_key(|h| (h.field as u8, std::cmp::Reverse(h.score), h.id));
    hits.truncate(limit);
    hits
}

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
