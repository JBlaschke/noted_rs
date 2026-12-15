//! Search over titles (fuzzy, `nucleo-matcher`), tags and body text (substring).

use nucleo_matcher::{
    Matcher, Utf32Str,
    chars::graphemes,
    pattern::{Atom, AtomKind, CaseMatching, Normalization},
};
use serde::{Deserialize, Serialize};

use crate::id::ItemId;

fn title_atom(query: &str) -> Atom {
    Atom::new(
        query,
        CaseMatching::Ignore,
        Normalization::Smart,
        AtomKind::Fuzzy,
        false,
    )
}

/// Return the ascending Unicode character indices matched by a fuzzy title query.
pub fn title_match_positions(title: &str, query: &str) -> Option<Vec<usize>> {
    let query = query.trim();
    if query.is_empty() {
        return None;
    }
    let mut buf = Vec::new();
    let haystack = Utf32Str::new(title, &mut buf);
    let mut indices = Vec::new();
    title_atom(query).indices(haystack, &mut Matcher::default(), &mut indices)?;
    let indices = indices.into_iter().map(|i| i as usize);
    if title.is_ascii() || haystack.len() == title.chars().count() {
        return Some(indices.collect());
    }
    let ends: Vec<_> = title
        .char_indices()
        .map(|(i, c)| i + c.len_utf8())
        .collect();
    // Nucleo's ASCII representation indexes bytes, even for a decomposed title
    // with only ASCII grapheme heads. Its Unicode representation indexes graphemes.
    Some(
        indices
            .map(|i| match haystack {
                Utf32Str::Ascii(_) => ends.partition_point(|&end| end <= i),
                Utf32Str::Unicode(_) => {
                    ends.partition_point(|&end| graphemes(&title[..end]).count() <= i)
                }
            })
            .collect(),
    )
}

pub(super) fn query(index: &super::Index, query: &str, limit: usize) -> Vec<SearchHit> {
    let query = query.trim();
    if limit == 0 || query.is_empty() {
        return Vec::new();
    }
    let atom = title_atom(query);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Index, Store, ops};
    use std::{fs, path::Path};

    fn copy_tree(src: &Path, dst: &Path) {
        fs::create_dir_all(dst).unwrap();
        for entry in fs::read_dir(src).unwrap() {
            let entry = entry.unwrap();
            let path = dst.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy_tree(&entry.path(), &path);
            } else {
                fs::copy(entry.path(), path).unwrap();
            }
        }
    }

    #[test]
    fn title_positions_agree_with_ranked_fixture_hits() {
        let dir = tempfile::tempdir().unwrap();
        copy_tree(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/store-basic"),
            dir.path(),
        );
        let store = Store::open(dir.path()).unwrap();
        ops::create_item(
            &store,
            &Index::build(&store).unwrap(),
            ops::NewItem {
                title: "東京 café".into(),
                ..Default::default()
            },
            "fixture",
        )
        .unwrap();
        let index = Index::build(&store).unwrap();
        let mut fields = Vec::new();
        for q in ["SlRm", "hpc", "sacctmgr", "東京", "cafe", "absent-zzzz"] {
            let hits = index.search(q, usize::MAX);
            assert_eq!(hits.is_empty(), q == "absent-zzzz");
            for hit in hits {
                fields.push(hit.field);
                let title = &index.get(&hit.id).unwrap().title;
                let positions = title_match_positions(title, q);
                if hit.field != HitField::Title {
                    assert_eq!(positions, None);
                    continue;
                }
                let positions = positions.unwrap();
                assert!(
                    !positions.is_empty() && positions.windows(2).all(|pair| pair[0] < pair[1])
                );
                let chars: Vec<_> = title.chars().collect();
                let matched: String = positions.iter().map(|&i| chars[i]).collect();
                assert_eq!(matched.to_lowercase().replace('é', "e"), q.to_lowercase());
            }
        }
        for field in [HitField::Title, HitField::Body, HitField::Tag] {
            assert!(fields.contains(&field));
        }
        for entry in index.entries() {
            assert_eq!(title_match_positions(&entry.title, "absent-zzzz"), None);
        }
    }

    #[test]
    fn returns_scalar_indices_after_combining_sequences() {
        assert_eq!(
            title_match_positions("e\u{301} xyz", "xz"),
            Some(vec![3, 5])
        );
        assert_eq!(
            title_match_positions("界e\u{301} xyz", "xz"),
            Some(vec![4, 6])
        );
        assert_eq!(title_match_positions("anything", "  "), None);
    }
}
