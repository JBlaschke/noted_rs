//! Resumable syntax highlighting shared by noted front ends.
#![forbid(unsafe_code)]
mod budget;
mod doc;
mod lang;
mod line;
mod scope;
pub use budget::Budget;
pub use doc::DocState;
pub use lang::{LANGUAGES, Lang};
pub use line::LineState;
/// A palette-independent token category.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TokenKind {
    /// Plain text.
    Plain,
    /// Comment text.
    Comment,
    /// Keyword text.
    Keyword,
    /// String text.
    String,
    /// Number text.
    Number,
    /// Function text.
    Function,
    /// Type text.
    Type,
    /// Property text.
    Property,
    /// Mark text.
    Mark,
    /// Heading text.
    Heading,
    /// Link text.
    Link,
    /// Emphasis text.
    Emphasis,
    /// Strong text.
    Strong,
    /// Quote text.
    Quote,
    /// Code text.
    Code,
    /// Inserted text.
    Inserted,
    /// Deleted text.
    Deleted,
}
impl TokenKind {
    /// Every kind in declaration order.
    pub const ALL: [Self; 17] = [
        Self::Plain,
        Self::Comment,
        Self::Keyword,
        Self::String,
        Self::Number,
        Self::Function,
        Self::Type,
        Self::Property,
        Self::Mark,
        Self::Heading,
        Self::Link,
        Self::Emphasis,
        Self::Strong,
        Self::Quote,
        Self::Code,
        Self::Inserted,
        Self::Deleted,
    ];
    /// Return the stable lower-case name.
    pub fn name(self) -> &'static str {
        match self {
            Self::Plain => "plain",
            Self::Comment => "comment",
            Self::Keyword => "keyword",
            Self::String => "string",
            Self::Number => "number",
            Self::Function => "function",
            Self::Type => "type",
            Self::Property => "property",
            Self::Mark => "mark",
            Self::Heading => "heading",
            Self::Link => "link",
            Self::Emphasis => "emphasis",
            Self::Strong => "strong",
            Self::Quote => "quote",
            Self::Code => "code",
            Self::Inserted => "inserted",
            Self::Deleted => "deleted",
        }
    }
    /// Return the CSS class, or the empty string for plain text.
    pub fn class(self) -> &'static str {
        match self {
            Self::Plain => "",
            Self::Comment => "syn-comment",
            Self::Keyword => "syn-keyword",
            Self::String => "syn-string",
            Self::Number => "syn-number",
            Self::Function => "syn-function",
            Self::Type => "syn-type",
            Self::Property => "syn-property",
            Self::Mark => "syn-mark",
            Self::Heading => "syn-heading",
            Self::Link => "syn-link",
            Self::Emphasis => "syn-emphasis",
            Self::Strong => "syn-strong",
            Self::Quote => "syn-quote",
            Self::Code => "syn-code",
            Self::Inserted => "syn-inserted",
            Self::Deleted => "syn-deleted",
        }
    }
}
/// One half-open byte range of a highlighted line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    /// First byte of the token.
    pub start: usize,
    /// First byte after the token.
    pub end: usize,
    /// Category assigned to the range.
    pub kind: TokenKind,
}
fn append(spans: &mut Vec<Span>, start: usize, end: usize, kind: TokenKind) {
    if start >= end {
        return;
    }
    if let Some(last) = spans.last_mut()
        && last.kind == kind
    {
        last.end = end;
    } else {
        spans.push(Span { start, end, kind });
    }
}
fn uniform(len: usize, kind: TokenKind) -> Vec<Span> {
    let mut spans = Vec::new();
    append(&mut spans, 0, len, kind);
    spans
}
/// Highlight a code block, preserving every line when the shared budget runs out.
pub fn block(lang: Lang, code: &str, max_line: usize, budget: &mut Budget) -> Vec<Vec<Span>> {
    let mut state = None;
    code.split('\n')
        .map(|line| {
            if budget.take(line.len().min(max_line).saturating_add(1)) && line.len() <= max_line {
                state
                    .get_or_insert_with(|| LineState::new(lang, max_line))
                    .line(line)
            } else {
                uniform(line.len(), TokenKind::Plain)
            }
        })
        .collect()
}
