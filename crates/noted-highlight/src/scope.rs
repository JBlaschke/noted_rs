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
    fn classify(scopes: &[&str]) -> TokenKind {
        let mut stack = ScopeStack::new();
        for scope in scopes {
            stack.push(Scope::new(scope).unwrap());
        }
        kind(&stack)
    }
    #[test]
    fn ordered_scopes() {
        use TokenKind::*;
        for (selectors, expected) in [
            ("comment punctuation.definition.comment", Comment),
            ("markup.inserted", Inserted),
            ("markup.deleted", Deleted),
            ("markup.heading entity.name.section", Heading),
            ("markup.underline.link string.other.link meta.link", Link),
            ("markup.bold", Strong),
            ("markup.italic", Emphasis),
            ("markup.quote", Quote),
            ("markup.raw", Code),
            ("string punctuation.definition.string", String),
            (
                "constant.numeric constant.language constant.character constant.other support.constant",
                Number,
            ),
            ("keyword.operator", Mark),
            ("keyword storage", Keyword),
            (
                "entity.name.function support.function variable.function",
                Function,
            ),
            (
                "entity.other.attribute-name support.type.property-name variable.other.member variable.other.property",
                Property,
            ),
            (
                "entity.name.type entity.name.class entity.name.struct entity.name.enum entity.name.trait entity.name.namespace entity.name.tag entity.other.inherited-class support.type support.class",
                Type,
            ),
            ("meta.paragraph.list", Plain),
            ("punctuation markup.list", Mark),
        ] {
            for selector in selectors.split_whitespace() {
                for scope in [selector.to_owned(), format!("{selector}.example")] {
                    assert_eq!(classify(&["markup.bold", &scope]), expected, "{scope}");
                    assert_eq!(classify(&[&scope]), expected, "{scope}");
                }
            }
        }
        assert_eq!(classify(&["commentary.example"]), Plain);
        assert_eq!(classify(&["string.quoted", "meta.x"]), String);
    }
}
