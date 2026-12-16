use crate::{Lang, LineState, Span, TokenKind, append, uniform};
/// Markdown parse state, including an optional fenced language.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocState {
    max_line: usize,
    markdown: LineState,
    fence: Option<Fence>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
struct Fence {
    depth: usize,
    marker: char,
    width: usize,
    code: Option<LineState>,
}
impl DocState {
    /// Begin a Markdown document with a per-line byte limit.
    pub fn new(max_line: usize) -> Self {
        Self {
            max_line,
            markdown: LineState::new(Lang::markdown(), max_line),
            fence: None,
        }
    }
    /// Highlight Markdown or the contents of the currently open fence.
    pub fn line(&mut self, line: &str) -> Vec<Span> {
        if self.markdown.failed() {
            return uniform(line.len(), TokenKind::Plain);
        }
        let text = line.strip_suffix('\r').unwrap_or(line);
        let mut depth = 0;
        let content = text.trim_start_matches(|c| match c {
            '>' => {
                depth += 1;
                true
            }
            ' ' => true,
            _ => false,
        });
        if self.fence.as_ref().is_some_and(|f| depth < f.depth) {
            self.fence = None;
        }
        let content = if self.fence.is_none() {
            skip_list_marker(content)
        } else {
            content
        };
        let delimiter = content
            .chars()
            .next()
            .filter(|c| matches!(c, '`' | '~'))
            .and_then(|marker| {
                let rest = content.trim_start_matches(marker);
                let width = content.len() - rest.len();
                (width >= 3).then_some((marker, width, rest))
            });
        if let Some(fence) = &mut self.fence {
            if delimiter.is_some_and(|(c, n, rest)| {
                depth == fence.depth
                    && c == fence.marker
                    && n >= fence.width
                    && rest.trim().is_empty()
            }) {
                self.fence = None;
            } else {
                return fence.code.as_mut().map_or_else(
                    || uniform(line.len(), TokenKind::Plain),
                    |state| state.line(line),
                );
            }
        } else if let Some((marker, width, info)) =
            delimiter.filter(|(c, _, s)| *c != '`' || !s.contains('`'))
        {
            let (word, suffix) = crate::lang::info_word(info);
            let word_end = text.len() - suffix.len();
            let language = if word_end <= self.max_line {
                Lang::by_name(word)
            } else {
                None
            };
            self.fence = Some(Fence {
                depth,
                marker,
                width,
                code: language.map(|l| LineState::new(l, self.max_line)),
            });
        } else {
            return self.markdown.line(line);
        }
        if line.len() > self.max_line {
            return uniform(line.len(), TokenKind::Plain);
        }
        let mut spans = uniform(text.len(), TokenKind::Mark);
        append(&mut spans, text.len(), line.len(), TokenKind::Plain);
        spans
    }
}

fn skip_list_marker(content: &str) -> &str {
    let rest = if let Some(rest) = content.strip_prefix(['-', '+', '*']) {
        rest
    } else {
        let digits = content
            .bytes()
            .take(10)
            .take_while(u8::is_ascii_digit)
            .count();
        if !(1..=9).contains(&digits) {
            return content;
        }
        let Some(rest) = content[digits..].strip_prefix(['.', ')']) else {
            return content;
        };
        rest
    };
    if rest.starts_with(' ') {
        rest.trim_start_matches(' ')
    } else {
        content
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grammar_failure_is_local_to_its_fence() {
        let mut doc = DocState::new(32);
        doc.line("```rust");
        doc.fence
            .as_mut()
            .unwrap()
            .code
            .as_mut()
            .unwrap()
            .simulate_failure();
        assert_eq!(doc.line("fn x() {}"), uniform(9, TokenKind::Plain));
        assert_eq!(doc.line("```"), uniform(3, TokenKind::Mark));
        assert!(
            doc.line("# heading")
                .iter()
                .any(|s| s.kind == TokenKind::Heading)
        );
        doc.markdown.simulate_failure();
        assert_eq!(doc.line("```rust"), uniform(7, TokenKind::Plain));
        assert!(doc.fence.is_none());
    }
}
