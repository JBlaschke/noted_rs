use noted_highlight::{Budget, DocState, LANGUAGES, Lang, LineState, Span, TokenKind, block};
use proptest::prelude::*;
const SAMPLES: &[(&str, &str)] = &[
    ("rust rs", "fn square() { 42 }"),
    ("python py python3", "def square(): return 42"),
    ("c h", "int square(void) { return 42; }"),
    ("cpp c++ cc cxx hpp hh cuda cu cuh", "class Square {};"),
    ("javascript js jsx mjs node", "const square = 42;"),
    ("typescript ts tsx", "let square: number = 42;"),
    ("html htm xml", "<span id=\"square\">"),
    ("css", "a { color: red; }"),
    ("json jsonc json5", "{\"square\":42}"),
    ("yaml yml", "square: 42"),
    ("sql postgres postgresql psql pgsql", "SELECT 42;"),
    ("julia jl", "function square(x::Int)"),
    ("shell sh bash zsh console sh-session", "echo \"square\""),
    ("toml", "square = 42"),
    ("diff patch", "+square"),
    ("markdown md", "# Square"),
    ("java", "class Square {}"),
    ("lua", "local square = 42"),
];
#[test]
fn language_samples() {
    let mut snapshot = String::new();
    assert_eq!(LANGUAGES.len(), SAMPLES.len());
    for ((names, line), (canonical, aliases)) in SAMPLES.iter().zip(LANGUAGES) {
        let mut names = names.split_whitespace();
        assert_eq!(names.next(), Some(*canonical));
        assert!(names.eq(aliases.iter().copied()));
        let lang = Lang::by_name(canonical).unwrap();
        for name in std::iter::once(canonical).chain(aliases.iter()) {
            assert_eq!(
                Lang::from_info(&format!("  {}{{opt", name.to_ascii_uppercase())),
                Some(lang)
            );
        }
        let spans = LineState::new(lang, 4096).line(line);
        assert!(
            spans.iter().any(|s| s.kind != TokenKind::Plain),
            "{canonical}"
        );
        snapshot.push_str(&format!("{canonical}:"));
        for s in spans {
            snapshot.push_str(&format!(" {:?}={}", &line[s.start..s.end], s.kind.name()));
        }
        snapshot.push('\n');
    }
    insta::assert_snapshot!(snapshot);
}
#[test]
fn info_and_budget() {
    let mut exact = Budget::bytes(3);
    assert!(exact.take(3));
    assert!(!exact.take(0));
    assert_eq!(Lang::from_info("js,opts"), Lang::by_name("javascript"));
    assert_eq!(Lang::from_info("md title"), Some(Lang::markdown()));
    for info in [
        "{python}",
        "{.python}",
        ".python",
        "{python, echo=false}",
        "{python setup}",
    ] {
        assert_eq!(Lang::from_info(info), Lang::by_name("python"));
    }
    assert_eq!(Lang::from_info("{rs}"), Lang::by_name("rust"));
    for info in ["", "   ", "bogus", "{r setup}"] {
        assert_eq!(Lang::from_info(info), None);
    }
    let mut expired = Budget::new(42, std::time::Duration::ZERO);
    assert!(!expired.take(1));
    let mut budget = Budget::bytes(3);
    let lines = block(Lang::markdown(), "#x\n# hi\na\n", 4096, &mut budget);
    assert_eq!(lines[1], plain(4));
    assert_eq!(lines[2], plain(1));
    assert!(lines[3].is_empty());
    assert!(!budget.take(0));
}
fn plain(len: usize) -> Vec<Span> {
    vec![Span {
        start: 0,
        end: len,
        kind: TokenKind::Plain,
    }]
}
#[test]
fn oversized_line_completes() {
    let long = "x".repeat(150 * 1024);
    let text = format!("/*\n{long}\n*/ fn f() {{}}");
    let lines = block(
        Lang::by_name("rust").unwrap(),
        &text,
        4096,
        &mut Budget::bytes(128 * 1024),
    );
    assert_eq!(lines[1], plain(long.len()));
    assert_eq!(lines[2][0].kind, TokenKind::Comment);
    assert!(lines[2].iter().any(|s| s.kind == TokenKind::Function));
}
#[test]
fn document_fences() {
    for (name, code) in [("toml", "x = 42"), ("julia", "function x()")] {
        let mut doc = DocState::new(32);
        let original = doc.clone();
        assert_eq!(doc.line(&format!("~~~~{name}"))[0].kind, TokenKind::Mark);
        let mut state = LineState::new(Lang::by_name(name).unwrap(), 32);
        for line in [code, "```", "~~~", &"x".repeat(150 * 1024), code] {
            assert_eq!(doc.line(line), state.line(line));
        }
        doc.line("~~~~~ ");
        assert!(doc == original);
    }
    let mut doc = DocState::new(32);
    doc.line("```unknown");
    assert_eq!(doc.line("# unclosed"), plain(10));
}

#[test]
fn fence_delimiters_and_markdown_resume() {
    let mut doc = DocState::new(4096);
    let mut markdown = LineState::new(Lang::markdown(), 4096);
    for line in ["```rust`invalid", "A paragraph", ""] {
        assert_eq!(doc.line(line), markdown.line(line));
    }
    assert_eq!(
        doc.line("   > > ````rs\r").last().unwrap().kind,
        TokenKind::Plain
    );
    for line in ["> > ```", "> > ~~~~", "> > ```` extra"] {
        doc.line(line);
    }
    assert!(
        doc.line("> > fn square() {}")
            .iter()
            .any(|s| s.kind == TokenKind::Function)
    );
    doc.line("   > > `````  ");
    assert_eq!(doc.line("# heading"), markdown.line("# heading"));
}

#[test]
fn control_bytes_and_line_endings() {
    let lang = Lang::by_name("shell").unwrap();
    let lines = block(
        lang,
        "echo \"a\0😊\"\r\n\r\n",
        4096,
        &mut Budget::bytes(128),
    );
    assert_eq!(lines[0].last().unwrap().kind, TokenKind::Plain);
    assert_eq!(lines[0].last().unwrap().end, "echo \"a\0😊\"\r".len());
    assert_eq!(lines[1], plain(1));
    assert!(lines[2].is_empty());
}

proptest! {
    #[test]
    fn resume_and_coverage(lines in prop::collection::vec(".{0,40}", 0..20), split in any::<usize>()) {
        let mut state = LineState::new(Lang::by_name("rust").unwrap(), 32);
        let cut = split % (lines.len() + 1);
        for line in &lines[..cut] { state.line(line); }
        let mut resumed = state.clone();
        let mut fresh = LineState::new(Lang::by_name("rust").unwrap(), 32);
        for (i, line) in lines.iter().enumerate() {
            let spans = fresh.line(line);
            if i >= cut { prop_assert_eq!(resumed.line(line), spans.clone()); }
            let mut end = 0;
            let mut last = None;
            for span in spans {
                prop_assert_eq!(span.start, end);
                prop_assert!(span.end > span.start && line.get(span.start..span.end).is_some());
                prop_assert_ne!(last, Some(span.kind));
                end = span.end;
                last = Some(span.kind);
            }
            prop_assert_eq!(end, line.len());
        }
    }
}

#[test]
fn list_prose() {
    let mut doc = DocState::new(4096);
    for (line, marker, prose) in [
        ("- item *em* text [link](url)", "-", "text"),
        ("  - nested", "-", "nested"),
        ("- [ ] task", "-", "task"),
        ("1. numbered", "1.", "numbered"),
    ] {
        let spans = doc.line(line);
        for (word, kind) in [(marker, TokenKind::Mark), (prose, TokenKind::Plain)] {
            let pos = line.find(word).unwrap();
            assert!(
                spans
                    .iter()
                    .any(|s| s.start <= pos && s.end >= pos + word.len() && s.kind == kind),
                "{line}: {spans:?}"
            );
        }
        if line.contains("*em*") {
            assert!(spans.iter().any(|s| s.kind == TokenKind::Emphasis));
            assert!(spans.iter().any(|s| s.kind == TokenKind::Link));
        }
    }
}

#[test]
fn list_fences() {
    let mut repeated = DocState::new(4096);
    let mut md = LineState::new(Lang::markdown(), 4096);
    for line in ["- - - ```rust", "fn x() {}"] {
        assert_eq!(repeated.line(line), md.line(line));
    }
    for quote in ["", "> "] {
        for marker in ["-", "+", "*", "1.", "123456789)"] {
            let mut doc = DocState::new(4096);
            let original = doc.clone();
            doc.line(&format!("{quote}{marker} ```rust"));
            assert!(
                doc.line(&format!("{quote}  fn x() {{}}"))
                    .iter()
                    .any(|s| s.kind == TokenKind::Function),
                "{quote}{marker}"
            );
            doc.line(&format!("{quote}- ```")); // A list marker does not introduce a closer.
            doc.line(&format!("{quote}  ```"));
            assert!(doc == original);
            doc.line("");
            assert!(
                !doc.line("fn after() {}")
                    .iter()
                    .any(|s| s.kind == TokenKind::Function)
            );
        }
    }
}

#[test]
fn quoted_closer_is_content() {
    let mut doc = DocState::new(128);
    let original = doc.clone();
    doc.line("```markdown");
    doc.line("> ```");
    doc.line("```");
    assert!(doc == original);
}
#[test]
fn quote_end_reprocesses_line() {
    let mut doc = DocState::new(128);
    let original = doc.clone();
    doc.line("> > ~~~unknown");
    assert!(
        doc.line("# outside")
            .iter()
            .any(|s| s.kind == TokenKind::Heading)
    );
    let mut doc = original.clone();
    doc.line("> > ~~~unknown");
    doc.line("> ```rs");
    assert!(
        doc.line("> fn f() {}")
            .iter()
            .any(|s| s.kind == TokenKind::Function)
    );
    doc.line("> ```");
    assert!(original == doc);
}

#[test]
fn oversized_delimiters() {
    let mut doc = DocState::new(9);
    let original = doc.clone();
    let long = " ".repeat(150 * 1024);
    for (opener, known) in [
        (format!("```{{.rust}}{long}"), true),
        (format!("```  rust{long}"), true),
        (format!("```   rust{long}"), false),
    ] {
        assert_eq!(doc.line(&opener), plain(opener.len()));
        let spans = doc.line("fn x() {}");
        assert_eq!(spans.iter().any(|s| s.kind == TokenKind::Function), known);
        if !known {
            assert_eq!(spans, plain(9));
        }
        let closer = format!("```{long}");
        assert_eq!(doc.line(&closer), plain(closer.len()));
        assert!(doc == original);
    }
}

#[test]
fn document_resumes_at_every_line() {
    let mut doc = DocState::new(4096);
    let mut inputs = Vec::new();
    let mut checkpoints = Vec::new();
    let mut expected = Vec::new();
    for ((lang, _), (_, sample)) in LANGUAGES.iter().zip(SAMPLES) {
        let before = doc.clone();
        for line in [format!("```{lang}"), sample.to_string(), "```".into()] {
            checkpoints.push(doc.clone());
            expected.push(doc.line(&line));
            inputs.push(line);
        }
        assert_eq!(doc, before, "{lang}");
    }
    for (start, mut resumed) in checkpoints.into_iter().enumerate() {
        for (line, spans) in inputs[start..].iter().zip(&expected[start..]) {
            assert_eq!(resumed.line(line), *spans, "{start}: {line}");
        }
        assert_eq!(resumed, doc);
    }
}

#[test]
fn multiline_language_checkpoints() {
    for (name, open, close, kind) in [
        ("c", "/*", "*/", TokenKind::Comment),
        ("python", "x = \"\"\"", "\"\"\"", TokenKind::String),
        ("lua", "--[[", "]]", TokenKind::Comment),
        ("toml", "x = '''", "'''", TokenKind::String),
        ("julia", "#=", "=#", TokenKind::Comment),
    ] {
        let lang = Lang::by_name(name).unwrap();
        let mut state = LineState::new(lang, 128);
        state.line(open);
        let mut resumed = state.clone();
        let mut fresh = LineState::new(lang, 128);
        fresh.line(open);
        for line in ["inside", close, "x = 42"] {
            let spans = fresh.line(line);
            if line == "inside" {
                assert_eq!(spans[0].kind, kind, "{name}");
            }
            assert_eq!(resumed.line(line), spans, "{name}: {line}");
        }
        assert_eq!(resumed, fresh);
    }
}

#[test]
fn exact_block_charges() {
    let lang = Lang::by_name("rust").unwrap();
    let code = "fn\n\nlong line\n42\n7";
    // With max_line 3 the charges are 3, 1, 4, 3, 2 respectively.
    for (bytes, number, fewer) in [
        (8, false, false),
        (10, false, false),
        (11, true, false),
        (12, true, false),
        (13, true, true),
    ] {
        let mut budget = Budget::bytes(bytes);
        let spans = block(lang, code, 3, &mut budget);
        assert_eq!(spans[2], plain(9));
        assert_eq!(spans[3][0].kind == TokenKind::Number, number);
        assert_eq!(spans[4][0].kind == TokenKind::Number, fewer);
        assert!(!budget.take(1));
    }
}
