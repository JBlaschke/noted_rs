//! Splitting and joining the `+++` front matter of an item file (§4.2).

use crate::item::FormatError;

/// The line that opens and closes the front matter.
pub const FENCE: &str = "+++";

const BOM: char = '\u{feff}';

/// Splits the text of an item file into the TOML between the `+++` lines and the body.
///
/// Accepts a BOM and CRLF line endings. One empty line after the closing `+++` is not part of
/// the body.
///
/// The front matter is returned as it stands in the file, with its line ends (LF or CRLF); it
/// is empty or ends with a line end. The first line after the opening one that is exactly
/// `+++` closes it, so the body may hold such lines. The body is every byte after the closing
/// line and the one empty line (LF or CRLF) that may follow it.
pub fn split(text: &str) -> Result<(&str, &str), FormatError> {
    let text = text.strip_prefix(BOM).unwrap_or(text);
    let (first, mut rest) = take_line(text);
    if first != FENCE {
        return Err(FormatError::NoFrontMatter);
    }
    let front_and_after = rest;
    let mut front_len = 0;
    while !rest.is_empty() {
        let (line, after) = take_line(rest);
        if line == FENCE {
            let body = after
                .strip_prefix("\r\n")
                .or_else(|| after.strip_prefix('\n'))
                .unwrap_or(after);
            return Ok((&front_and_after[..front_len], body));
        }
        front_len += rest.len() - after.len();
        rest = after;
    }
    Err(FormatError::Unterminated)
}

/// Joins front matter (TOML that ends with a newline) and body into the text of an item file:
/// `+++`, the front matter, `+++` and, when the body is not empty, an empty line and the body.
///
/// `split(&join(front, body))` gives `front` and `body` back when `front` is empty or ends
/// with a newline and has no line that is exactly `+++`. A missing final newline of `front`
/// is added.
pub fn join(front: &str, body: &str) -> String {
    let mut out = String::with_capacity(front.len() + body.len() + 2 * FENCE.len() + 4);
    out.push_str(FENCE);
    out.push('\n');
    out.push_str(front);
    if !front.is_empty() && !front.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(FENCE);
    out.push('\n');
    if !body.is_empty() {
        out.push('\n');
        out.push_str(body);
    }
    out
}

/// The first line of `s` without its line end (LF or CRLF), and what follows the line end.
fn take_line(s: &str) -> (&str, &str) {
    match s.split_once('\n') {
        Some((line, rest)) => (line.strip_suffix('\r').unwrap_or(line), rest),
        None => (s, ""),
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn splits_front_matter_and_body() {
        let text = "+++\nid = 1\n+++\n\nbody\n";
        assert_eq!(split(text), Ok(("id = 1\n", "body\n")));
    }

    #[test]
    fn the_empty_line_after_the_fence_is_optional_and_only_one_is_dropped() {
        assert_eq!(split("+++\na = 1\n+++\nbody"), Ok(("a = 1\n", "body")));
        assert_eq!(
            split("+++\na = 1\n+++\n\n\nbody"),
            Ok(("a = 1\n", "\nbody"))
        );
    }

    #[test]
    fn front_matter_only() {
        assert_eq!(split("+++\na = 1\n+++\n"), Ok(("a = 1\n", "")));
        assert_eq!(split("+++\na = 1\n+++\n\n"), Ok(("a = 1\n", "")));
        assert_eq!(split("+++\na = 1\n+++"), Ok(("a = 1\n", "")));
        assert_eq!(split("+++\n+++\n"), Ok(("", "")));
    }

    #[test]
    fn a_bom_is_dropped() {
        assert_eq!(
            split("\u{feff}+++\na = 1\n+++\n\nb\n"),
            Ok(("a = 1\n", "b\n"))
        );
        // Only at the start of the file: later it is text.
        assert_eq!(split("+++\n+++\n\n\u{feff}b"), Ok(("", "\u{feff}b")));
        assert_eq!(
            split("\u{feff}\u{feff}+++\n+++\n"),
            Err(FormatError::NoFrontMatter)
        );
    }

    #[test]
    fn crlf_is_accepted_on_the_fences_and_kept_elsewhere() {
        let text = "+++\r\na = 1\r\n+++\r\n\r\nline one\r\nline two\r\n";
        assert_eq!(split(text), Ok(("a = 1\r\n", "line one\r\nline two\r\n")));
        // The empty line may be LF after a CRLF fence and the other way round.
        assert_eq!(split("+++\r\n+++\r\n\nb"), Ok(("", "b")));
        assert_eq!(split("+++\n+++\n\r\nb"), Ok(("", "b")));
        // A body that itself starts with CRLF keeps it: the writer's empty line is LF.
        assert_eq!(split("+++\n+++\n\n\r\nb"), Ok(("", "\r\nb")));
    }

    #[test]
    fn only_the_first_fence_line_closes() {
        let text = "+++\na = 1\n+++\n\nbefore\n+++\nafter\n+++\n";
        assert_eq!(split(text), Ok(("a = 1\n", "before\n+++\nafter\n+++\n")));
    }

    #[test]
    fn only_a_line_that_is_exactly_the_fence_counts() {
        for line in ["+++ ", " +++", "++++", "++", "+++#", "+++\t"] {
            let text = format!("+++\na = 1\n{line}\n+++\nbody");
            assert_eq!(
                split(&text),
                Ok((format!("a = 1\n{line}\n").as_str(), "body")),
                "{line:?}"
            );
        }
    }

    #[test]
    fn no_front_matter() {
        for text in [
            "",
            "\n",
            "text",
            "\n+++\n+++\n",
            " +++\n+++\n",
            "+++ \n+++\n",
            "++++\n+++\n",
            "---\na: 1\n---\n",
            "\u{feff}",
        ] {
            assert_eq!(split(text), Err(FormatError::NoFrontMatter), "{text:?}");
        }
    }

    #[test]
    fn unterminated() {
        for text in [
            "+++",
            "+++\n",
            "+++\r\n",
            "+++\na = 1\n",
            "+++\na = 1\n+++ \n",
            "+++\n++",
        ] {
            assert_eq!(split(text), Err(FormatError::Unterminated), "{text:?}");
        }
    }

    #[test]
    fn join_writes_the_form_of_the_design() {
        assert_eq!(join("a = 1\n", "body\n"), "+++\na = 1\n+++\n\nbody\n");
        assert_eq!(join("a = 1\n", ""), "+++\na = 1\n+++\n");
        assert_eq!(join("", ""), "+++\n+++\n");
        assert_eq!(join("a = 1", "b"), "+++\na = 1\n+++\n\nb");
    }

    /// Text without a line that is exactly `+++`, empty or ending with a newline.
    fn front() -> impl Strategy<Value = String> {
        prop::collection::vec("[a-z+ =\r]{0,6}", 0..5).prop_map(|lines| {
            lines
                .into_iter()
                .filter(|line| line.strip_suffix('\r').unwrap_or(line) != FENCE)
                .map(|line| line + "\n")
                .collect()
        })
    }

    proptest! {
        #[test]
        fn split_undoes_join(front in front(), body in "(\\+\\+\\+|[a-z+\r\n \u{feff}]){0,12}") {
            let text = join(&front, &body);
            prop_assert_eq!(split(&text), Ok((front.as_str(), body.as_str())));
        }

        #[test]
        fn split_never_panics(text in "(\\+\\+\\+|[a-z+\r\n \u{feff}é]){0,16}") {
            if let Ok((front, body)) = split(&text) {
                prop_assert!(text.contains(front) && text.ends_with(body));
            }
        }
    }
}
