use crate::TokenKind;
use std::sync::LazyLock;
use syntect::parsing::{Scope, ScopeStack};
const ROWS: &[(&str, TokenKind)] = &[
    ("comment punctuation.definition.comment", TokenKind::Comment),
    ("markup.inserted", TokenKind::Inserted),
    ("markup.deleted", TokenKind::Deleted),
    ("markup.heading entity.name.section", TokenKind::Heading),
    (
        "markup.underline.link string.other.link meta.link",
        TokenKind::Link,
    ),
    ("markup.bold", TokenKind::Strong),
    ("markup.italic", TokenKind::Emphasis),
    ("markup.quote", TokenKind::Quote),
    ("markup.raw", TokenKind::Code),
    ("string punctuation.definition.string", TokenKind::String),
    (
        "constant.numeric constant.language constant.character constant.other support.constant",
        TokenKind::Number,
    ),
    ("keyword.operator", TokenKind::Mark),
    ("keyword storage", TokenKind::Keyword),
    (
        "entity.name.function support.function variable.function",
        TokenKind::Function,
    ),
    (
        "entity.other.attribute-name support.type.property-name variable.other.member variable.other.property",
        TokenKind::Property,
    ),
    (
        "entity.name.type entity.name.class entity.name.struct entity.name.enum entity.name.trait entity.name.namespace entity.name.tag entity.other.inherited-class support.type support.class",
        TokenKind::Type,
    ),
    ("meta.paragraph.list", TokenKind::Plain),
    ("punctuation markup.list", TokenKind::Mark),
];
static SELECTORS: LazyLock<Vec<(Scope, TokenKind)>> = LazyLock::new(|| {
    ROWS.iter()
        .flat_map(|(row, kind)| {
            row.split_whitespace()
                .map(|s| (Scope::new(s).expect("static scope selector"), *kind))
        })
        .collect()
});
pub(crate) fn kind(stack: &ScopeStack) -> TokenKind {
    stack
        .as_slice()
        .iter()
        .rev()
        .find_map(|scope| {
            SELECTORS
                .iter()
                .find(|(prefix, _)| prefix.is_prefix_of(*scope))
                .map(|(_, kind)| *kind)
        })
        .unwrap_or(TokenKind::Plain)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ordered_scopes() {
        let mut unmatched = ScopeStack::new();
        unmatched.push(Scope::new("commentary.example").unwrap());
        assert_eq!(kind(&unmatched), TokenKind::Plain);
        for (row, expected) in ROWS {
            for selector in row.split_whitespace() {
                let mut stack = ScopeStack::new();
                stack.push(Scope::new("string").unwrap());
                stack.push(Scope::new(&format!("{selector}.suffix")).unwrap());
                assert_eq!(kind(&stack), *expected);
            }
        }
    }
}
