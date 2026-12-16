use crate::{Lang, Span, TokenKind, append, scope, uniform};
use std::sync::LazyLock;
use syntect::parsing::{ParseState, ScopeStack, SyntaxSet};
static SYNTAX: LazyLock<SyntaxSet> = LazyLock::new(two_face::syntax::extra_newlines);
/// Resumable grammar and scope state between lines of a language.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineState {
    max_line: usize,
    parser: Option<ParseState>,
    stack: ScopeStack,
}
impl LineState {
    /// Begin highlighting a language with a per-line byte limit.
    pub fn new(lang: Lang, max_line: usize) -> Self {
        Self {
            max_line,
            parser: SYNTAX
                .find_syntax_by_extension(lang.extension())
                .map(ParseState::new),
            stack: ScopeStack::new(),
        }
    }
    /// Tokenize a line, leaving the parser untouched for oversized lines.
    pub fn line(&mut self, line: &str) -> Vec<Span> {
        if line.len() <= self.max_line && self.parser.is_some() {
            if let Some(spans) = self.parse(line) {
                return spans;
            }
            self.parser = None;
        }
        uniform(line.len(), TokenKind::Plain)
    }
    #[cfg(test)]
    pub(crate) fn simulate_failure(&mut self) {
        self.parser = None;
    }

    pub(crate) fn failed(&self) -> bool {
        self.parser.is_none()
    }

    fn parse(&mut self, line: &str) -> Option<Vec<Span>> {
        let text = line.strip_suffix('\r').unwrap_or(line);
        let input = format!("{text}\n");
        let ops = self.parser.as_mut()?.parse_line(&input, &SYNTAX).ok()?;
        let mut spans = Vec::new();
        let mut start = 0;
        for (offset, op) in ops {
            let end = offset.min(text.len());
            if end > start {
                append(&mut spans, start, end, scope::kind(&self.stack));
            }
            self.stack.apply(&op).ok()?;
            start = end;
        }
        append(&mut spans, start, text.len(), scope::kind(&self.stack));
        append(&mut spans, text.len(), line.len(), TokenKind::Plain);
        Some(spans)
    }
}
