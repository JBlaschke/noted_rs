mod common;

use std::fs;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use noted_core::{
    DocPath, Expect, Hash, ItemId, StageStatus, Store, Workflow,
    limits::MAX_DOC_BYTES,
    ops::{self, ItemPatch, StageKey, StagesEdit, WorkflowEdit},
};
use noted_tui::{
    Effect, Msg, State, ViewId,
    app::{OpRequest, TextTarget, drive, perform, render_styled, render_to_string, snapshot},
    update,
    views::editor::unsaved_text,
};
use tempfile::TempDir;

fn key(code: KeyCode) -> Msg {
    Msg::Key(KeyEvent::new(code, KeyModifiers::NONE))
}
fn ctrl(c: char) -> Msg {
    Msg::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL))
}
fn typed(c: char) -> Msg {
    key(KeyCode::Char(c))
}

struct Session {
    ui: State,
    store: Store,
    id: ItemId,
    _dir: TempDir,
}

impl Session {
    fn open(title: &str, body: Option<&str>) -> Self {
        let (mut ui, store, dir) = common::fixture("store-basic");
        let id = ui
            .shared
            .index
            .entries()
            .into_iter()
            .find(|e| e.title == title)
            .unwrap()
            .id;
        if let Some(body) = body {
            replace_body(&store, id, body);
        }
        let snapshot = snapshot(&store).unwrap();
        let hash = snapshot.index.get(&id).unwrap().hash;
        drive(
            &mut ui,
            &store,
            [Msg::Reloaded(Box::new(snapshot)), Msg::OpenEditor(id, hash)],
        );
        Self {
            ui,
            store,
            id,
            _dir: dir,
        }
    }

    fn send(&mut self, msgs: impl IntoIterator<Item = Msg>) {
        drive(&mut self.ui, &self.store, msgs);
    }
    fn body(&self) -> String {
        ops::load_item(&self.store, &self.id).unwrap().0.body
    }
    fn bytes(&self) -> Vec<u8> {
        self.store
            .read(&DocPath::item(&self.id))
            .unwrap()
            .unwrap()
            .0
    }
    fn frame(&self) -> String {
        render_to_string(&self.ui, 100, 30)
    }
}

fn replace_body(store: &Store, id: ItemId, body: &str) {
    ops::update_item(
        store,
        &id,
        ItemPatch {
            body: Some(body.to_owned()),
            ..Default::default()
        },
        Expect::Any,
        "fixture",
    )
    .unwrap();
}

#[test]
fn save_changes_only_body_and_updated_then_noops_on_the_new_hash() {
    fn front(bytes: &[u8]) -> String {
        let text = std::str::from_utf8(bytes).unwrap();
        let (front, _) = text.split_once("\n+++\n\n").unwrap();
        assert_eq!(
            front
                .lines()
                .filter(|l| l.starts_with("updated = "))
                .count(),
            1
        );
        front
            .split_inclusive('\n')
            .filter(|l| !l.starts_with("updated = "))
            .collect()
    }
    let mut s = Session::open("Cluster operations", None);
    let original = s.body();
    let before = s.bytes();
    let seq = s.store.head_seq();
    s.send([ctrl('s')]);
    assert_eq!(s.store.head_seq(), seq);
    s.send([
        typed('q'),
        typed('1'),
        typed('/'),
        Msg::Paste("\n\t第二🙂\n".into()),
        ctrl('s'),
    ]);
    assert_eq!(s.ui.view, ViewId::Editor);
    assert!(!s.ui.quit);
    assert_eq!(s.body(), format!("q1/\n\t第二🙂\n{original}"));
    let saved = s.bytes();
    assert_eq!(front(&before), front(&saved));
    assert_eq!(s.store.head_seq(), seq + 1);
    s.send([ctrl('s')]);
    assert_eq!(s.bytes(), saved);
    assert_eq!(s.store.head_seq(), seq + 1);
    s.send([typed('!'), ctrl('s')]);
    assert_eq!(s.store.head_seq(), seq + 2);
    assert_eq!(s.body(), format!("q1/\n\t第二🙂\n!{original}"));
}

#[test]
fn terminal_paste_preserves_lines_as_one_edit() {
    for (paste, expected) in [
        ("a\rb\r\n\t界\n".to_owned(), "a\nb\n\t界\n".to_owned()),
        ("row\r".repeat(2000), "row\n".repeat(2000)),
    ] {
        let mut s = Session::open("Cluster operations", Some(""));
        s.send([Msg::Paste(paste), ctrl('s')]);
        assert_eq!(s.body(), expected);
        s.send([ctrl('u'), ctrl('s')]);
        assert_eq!(s.body(), "");
    }
}

#[test]
fn newline_styles_and_trailing_empty_lines_survive_edit_undo_and_paste() {
    for (body, eol) in [
        ("a\r\n\tb\r\n\r\n", "\r\n"),
        ("a\r\nb", "\r\n"),
        ("a\nb", "\n"),
        ("a\n\n", "\n"),
        ("a\r\nb\nc", "\n"),
        ("", "\n"),
    ] {
        let mut s = Session::open("Cluster operations", Some(body));
        let seq = s.store.head_seq();
        s.send([Msg::Paste("a\n漢字\t🙂\n".into()), ctrl('u'), ctrl('s')]);
        assert_eq!(s.store.head_seq(), seq);
        s.send([ctrl('r'), ctrl('s')]);
        assert_eq!(s.body(), format!("a{eol}漢字\t🙂{eol}{body}"));
    }
}

#[test]
fn stale_stage_retries_on_the_new_revision() {
    let mut s = Session::open("Maintenance window in January", None);
    let original = s.body();
    s.send([typed('!')]);
    let (item, hash) = ops::load_item(&s.store, &s.id).unwrap();
    let stage = &item.todo.unwrap().stages[0].id;
    ops::set_stage(
        &s.store,
        &s.id,
        stage,
        StageStatus::Skipped,
        Expect::Hash(hash),
        "fixture",
    )
    .unwrap();
    s.send([Msg::Reloaded(Box::new(snapshot(&s.store).unwrap()))]);
    assert!(s.frame().contains("changed elsewhere"));
    let seq = s.store.head_seq();
    s.send([ctrl('s')]);
    assert_eq!(s.store.head_seq(), seq + 1);
    let item = ops::load_item(&s.store, &s.id).unwrap().0;
    assert_eq!(item.body, format!("!{original}"));
    assert_eq!(item.todo.unwrap().stages[0].status, StageStatus::Skipped);
    assert!(!s.frame().contains("changed elsewhere"));
}

#[test]
fn concurrent_body_stays_on_disk_and_draft_has_local_bytes() {
    let mut s = Session::open("Cluster operations", Some("old\r\nbody"));
    s.send([typed('!')]);
    replace_body(&s.store, s.id, "remote");
    let seq = s.store.head_seq();
    s.send([ctrl('s')]);
    assert_eq!(s.body(), "remote");
    assert_eq!(s.store.head_seq(), seq);
    assert!(
        s.ui.shared
            .message
            .as_ref()
            .unwrap()
            .text
            .contains("body changed elsewhere")
    );
    let text = "!old\r\nbody";
    assert_eq!(unsaved_text(&s.ui.editor).unwrap(), text);
    s.send([ctrl('o')]);
    let path =
        s.ui.shared
            .message
            .as_ref()
            .unwrap()
            .text
            .strip_prefix("draft retained at ")
            .unwrap();
    assert_eq!(fs::read(path).unwrap(), text.as_bytes());
    let narrow = render_to_string(&s.ui, 32, 20);
    assert!(
        narrow.lines().collect::<String>().contains(path),
        "{narrow}"
    );
    assert_eq!(s.store.head_seq(), seq);
}

#[test]
fn a_second_stale_write_requires_another_save_key() {
    let mut s = Session::open("Cluster operations", Some("base"));
    let rename = |title: &str| {
        ops::update_item(
            &s.store,
            &s.id,
            ItemPatch {
                title: Some(title.into()),
                ..Default::default()
            },
            Expect::Any,
            "fixture",
        )
        .unwrap();
    };
    rename("first rename");
    update(&mut s.ui, typed('!'));
    let submit = update(&mut s.ui, ctrl('s'));
    let stale = perform(&s.store, "fixture", &submit[0]).unwrap();
    let reload = update(&mut s.ui, stale);
    assert_eq!(reload, [Effect::LoadItem(s.id)]);
    let observed = perform(&s.store, "fixture", &reload[0]).unwrap();
    let retry = update(&mut s.ui, observed);
    rename("second rename");
    let seq = s.store.head_seq();
    let stale = perform(&s.store, "fixture", &retry[0]).unwrap();
    assert!(update(&mut s.ui, stale).is_empty());
    assert_eq!(s.store.head_seq(), seq);
    assert_eq!(s.body(), "base");
    assert_eq!(unsaved_text(&s.ui.editor).unwrap(), "!base");
}

#[test]
fn escape_offers_save_discard_and_keep_editing() {
    for (answer, view, body) in [
        ("save", ViewId::Items, "!original"),
        ("discard", ViewId::Items, "original"),
        ("keep", ViewId::Editor, "original"),
    ] {
        let mut s = Session::open("Cluster operations", Some("original"));
        s.send([typed('!'), key(KeyCode::Esc)]);
        for choice in ["Save", "Discard", "Keep editing"] {
            assert!(s.frame().contains(choice));
        }
        s.send(answer.chars().map(typed).chain([key(KeyCode::Enter)]));
        assert_eq!(s.ui.view, view);
        assert_eq!(s.body(), body);
        assert_eq!(
            unsaved_text(&s.ui.editor).as_deref(),
            (view == ViewId::Editor).then_some("!original")
        );
    }
}

#[test]
fn oversize_save_keeps_text_and_reason() {
    let mut s = Session::open("Cluster operations", Some(""));
    let text = "x".repeat(MAX_DOC_BYTES as usize);
    s.send([Msg::Paste(text.clone()), ctrl('s')]);
    assert_eq!(s.body(), "");
    assert_eq!(unsaved_text(&s.ui.editor).unwrap(), text);
    assert!(s.ui.shared.message.as_ref().unwrap().error);
    assert!(
        s.ui.shared
            .message
            .as_ref()
            .unwrap()
            .text
            .contains(&MAX_DOC_BYTES.to_string())
    );
}

#[test]
fn typing_during_save_survives_a_delayed_reply() {
    let mut s = Session::open("Cluster operations", Some("original"));
    s.send([typed('!'), key(KeyCode::Esc), typed('s')]);
    let effects = update(&mut s.ui, key(KeyCode::Enter));
    let [op @ Effect::Op { .. }] = effects.as_slice() else {
        panic!("expected save")
    };
    s.send([typed('?')]);
    s.send([perform(&s.store, "fixture", op).unwrap()]);
    assert_eq!(s.ui.view, ViewId::Editor);
    assert_eq!(unsaved_text(&s.ui.editor).unwrap(), "!?original");
    assert_eq!(s.body(), "!original");
}

#[test]
fn selection_replaces_wide_text_and_undo_restores_it() {
    let mut s = Session::open("Cluster operations", Some("表示🙂\tend\n"));
    let right = Msg::Key(KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT));
    s.send([right.clone(), right, typed('x')]);
    assert_eq!(unsaved_text(&s.ui.editor).unwrap(), "x🙂\tend\n");
    s.send([ctrl('u')]);
    // TextArea records deleting the selection and inserting the replacement separately.
    s.send([ctrl('u')]);
    assert_eq!(unsaved_text(&s.ui.editor), None);
}

#[test]
fn composer_and_preview_frames() {
    let mut s = Session::open("Cluster operations", None);
    s.send([Msg::Paste("# Shift notes\n\n".into())]);
    insta::assert_snapshot!("composer_50x20", render_to_string(&s.ui, 50, 20));
    s.send([Msg::Resize {
        width: 100,
        height: 30,
    }]);
    assert!(s.frame().contains("Preview"));
    insta::assert_snapshot!("preview_100x30", s.frame());
    insta::assert_snapshot!("preview_style", render_styled(&s.ui, 100, 30));
    s.send([key(KeyCode::F(2))]);
    assert!(!s.frame().contains("Preview"));
    s.send([
        Msg::Resize {
            width: 50,
            height: 20,
        },
        key(KeyCode::F(2)),
    ]);
    let narrow = render_to_string(&s.ui, 50, 20);
    assert!(narrow.contains("Preview") && !narrow.contains("noted:"));
    s.ui.shared.theme.ascii = true;
    s.ui.shared.theme.no_color = true;
    s.send([
        Msg::Resize {
            width: 100,
            height: 30,
        },
        key(KeyCode::F(2)),
    ]);
    let ascii = s.frame();
    assert!(ascii.contains("Preview") && ascii.contains("-> Onboarding") && ascii.is_ascii());
}

#[test]
fn preview_uses_heading_text_and_fills_long_addresses() {
    let (s, _, _dir) = common::fixture("store-basic");
    let lines = noted_tui::widgets::markdown::render(
        "# First\n\ntext\n## Next\n\n<https://long.example/path>",
        &s.shared.index,
        &s.shared.theme,
        10,
        &mut s.shared.budget(),
    );
    assert_eq!(
        lines.iter().map(ToString::to_string).collect::<Vec<_>>(),
        [
            "First",
            "",
            "text",
            "",
            "Next",
            "",
            "https://lo",
            "ng.example",
            "/path"
        ]
    );
    for i in [0, 4] {
        assert!(
            lines[i]
                .styled_graphemes(ratatui::style::Style::default())
                .all(|g| {
                    g.style
                        .add_modifier
                        .contains(ratatui::style::Modifier::BOLD)
                })
        );
    }
}

fn vim(body: &str) -> Session {
    let mut s = Session::open("Cluster operations", Some(body));
    s.send([key(KeyCode::Esc)]);
    s.ui.shared.vim = true;
    let hash = s.ui.shared.index.get(&s.id).unwrap().hash;
    s.send([Msg::OpenEditor(s.id, hash)]);
    s
}

#[test]
fn editor_command_row_follows_input_focus() {
    use noted_tui::widgets::prompt::Prompt;
    let mut s = vim("word here");
    let hints = |frame: String| frame.lines().nth_back(1).unwrap().trim().to_owned();
    let normal = hints(s.frame());
    s.send([ctrl('p')]);
    s.send(":wq".chars().map(typed));
    assert_eq!(hints(s.frame()), ":wq");
    assert!(s.ui.prompt.is_none());
    s.ui.prompt = Some(Prompt::line(
        ViewId::Editor,
        "test",
        "Prompt takes focus",
        "",
    ));
    assert!(s.frame().contains("Prompt takes focus"));
    assert!(!s.frame().contains(":wq"));
    s.send([key(KeyCode::Esc)]);
    assert_eq!(hints(s.frame()), ":wq");
    s.send([key(KeyCode::Esc)]);
    assert_eq!(hints(s.frame()), normal);
    s.send("/word".chars().map(typed));
    assert_eq!(hints(s.frame()), "/word");
    s.send([key(KeyCode::Enter)]);
    assert_eq!(hints(s.frame()), normal);
    s.send([typed('2'), typed('d')]);
    assert!(s.frame().contains("NORMAL 2d"));
}

#[test]
fn vim_body_command_writes_only_the_dispatched_bytes() {
    let mut s = vim("old\r\nold\r\n");
    s.send("ciwnew".chars().map(typed));
    s.send([
        key(KeyCode::Esc),
        typed('j'),
        typed('.'),
        typed('u'),
        ctrl('r'),
    ]);
    s.send(":q".chars().map(typed).chain([key(KeyCode::Enter)]));
    assert!(s.frame().contains("unsaved changes"));
    s.send(":wq".chars().map(typed));
    let save = update(&mut s.ui, key(KeyCode::Enter));
    s.send([typed('i'), typed('!'), key(KeyCode::Esc)]);
    s.send([perform(&s.store, "fixture", &save[0]).unwrap()]);
    assert_eq!(s.body(), "new\r\nnew\r\n");
    assert_eq!(s.ui.view, ViewId::Editor);
    assert!(unsaved_text(&s.ui.editor).unwrap().contains('!'));
    s.send(":q!".chars().map(typed).chain([key(KeyCode::Enter)]));
    assert_eq!(s.ui.view, ViewId::Items);
    assert!(unsaved_text(&s.ui.editor).is_none());
}

// Draw the live state so the geometry and highlight checkpoints survive to the next key/tick.
fn body_frame(s: &mut Session, width: u16, height: u16) -> ratatui::buffer::Buffer {
    use ratatui::{Terminal, backend::TestBackend};
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    if s.ui.shared.size != (width, height) {
        s.send([Msg::Resize { width, height }]);
    }
    terminal
        .draw(|f| noted_tui::views::editor::draw(&s.ui, f, f.area()))
        .unwrap();
    terminal.backend().buffer().clone()
}

fn row_text(buf: &ratatui::buffer::Buffer, row: u16) -> String {
    (0..buf.area.width)
        .map(|x| buf[(x, row)].symbol())
        .collect()
}

#[test]
fn preview_follows_the_preference_and_refreshes_after_idle() {
    for modal in [false, true] {
        let mut s = if modal {
            vim("# original")
        } else {
            Session::open("Cluster operations", Some("# original"))
        };
        assert_eq!(
            row_text(&body_frame(&mut s, 100, 10), 1)
                .matches("original")
                .count(),
            2
        );
        if modal {
            s.send([typed('i')]);
        }
        s.send([typed('x')]);
        let pending = row_text(&body_frame(&mut s, 100, 10), 1);
        assert!(pending.contains("x# original"));
        assert_eq!(pending.matches("original").count(), 1);
        s.send([Msg::RefreshEditorPreview]);
        let refreshed = row_text(&body_frame(&mut s, 100, 10), 1);
        assert_eq!(refreshed.matches("x# original").count(), 2);
        s.send([key(KeyCode::F(2))]);
        assert!(!row_text(&body_frame(&mut s, 100, 10), 0).contains("Preview"));
        assert!(!row_text(&body_frame(&mut s, 99, 10), 0).contains("Preview"));
        s.send([key(KeyCode::F(2))]);
        assert!(row_text(&body_frame(&mut s, 99, 10), 0).contains("Preview"));
        assert!(!row_text(&body_frame(&mut s, 100, 10), 0).contains("Preview"));
        assert!(!row_text(&body_frame(&mut s, 99, 10), 0).contains("Preview"));
        s.send([ctrl('s')]);
        if modal {
            s.send([
                key(KeyCode::Esc),
                typed(':'),
                typed('q'),
                key(KeyCode::Enter),
            ]);
        } else {
            s.send([key(KeyCode::Esc)]);
        }
        let hash = s.ui.shared.index.get(&s.id).unwrap().hash;
        s.send([Msg::OpenEditor(s.id, hash)]);
        assert!(!row_text(&body_frame(&mut s, 100, 10), 0).contains("Preview"));
    }
}

#[test]
fn preview_resolves_an_unchanged_link_in_a_new_index() {
    let mut s = vim("");
    let (id, _) = ops::create_item(
        &s.store,
        &s.ui.shared.index,
        ops::NewItem {
            title: "New destination".into(),
            ..Default::default()
        },
        "fixture",
    )
    .unwrap();
    // The store already has the target; the displayed index has not learned about it.
    s.send([Msg::Paste(format!("[target](noted:{id})"))]);
    let missing = row_text(&body_frame(&mut s, 100, 10), 1);
    assert!(missing.contains("→ missing"));
    s.send([Msg::Reloaded(Box::new(snapshot(&s.store).unwrap()))]);
    let resolved = row_text(&body_frame(&mut s, 100, 10), 1);
    assert!(resolved.contains("→ New destination"));
    s.ui.shared.theme.ascii = true;
    assert!(row_text(&body_frame(&mut s, 100, 10), 1).contains("-> New destination"));
    let hash = s.ui.shared.index.get(&id).unwrap().hash;
    s.send(
        ":q!"
            .chars()
            .map(typed)
            .chain([key(KeyCode::Enter), Msg::OpenEditor(id, hash)]),
    );
    assert!(
        row_text(&body_frame(&mut s, 110, 10), 1)
            .trim_matches(['|', ' '])
            .is_empty()
    );
}

#[test]
fn paging_in_preview_keeps_the_last_visible_source_height() {
    let mut s = vim(&"source\n".repeat(100));
    for (keycode, start, expected) in [(KeyCode::PageDown, 1, 9), (KeyCode::PageUp, 30, 22)] {
        s.send(format!("{start}G").chars().map(typed));
        body_frame(&mut s, 80, 10);
        s.send([key(KeyCode::F(2))]);
        body_frame(&mut s, 80, 22);
        s.send([key(keycode), key(KeyCode::F(2))]);
        assert!(
            row_text(&body_frame(&mut s, 80, 22), 21).contains(&format!("NORMAL {expected}:1"))
        );
    }
}

#[test]
fn paging_uses_the_height_of_the_last_painted_panel() {
    let mut s = vim(&"line\n".repeat(100));
    for height in [12, 32] {
        s.send([typed('g'), typed('g')]);
        body_frame(&mut s, 60, height);
        s.send([key(KeyCode::PageDown)]);
        assert!(
            row_text(&body_frame(&mut s, 60, height), height - 1)
                .contains(&format!("NORMAL {}:1", height - 1))
        );
    }
}

#[test]
fn typing_in_a_nested_rust_fence_uses_document_tokens() {
    let mut s = vim("> - ```rust\n>   let delta = 4;\n>   ```");
    s.send([
        typed('j'),
        typed('A'),
        typed(' '),
        typed('/'),
        typed('/'),
        typed('x'),
    ]);
    insta::assert_snapshot!("nested_rust_typing", render_styled(&s.ui, 50, 20));
    let buf = body_frame(&mut s, 50, 20);
    let mut grammar = noted_highlight::DocState::new(noted_core::limits::HIGHLIGHT_MAX_LINE_BYTES);
    grammar.line("> - ```rust");
    let spans = grammar.line(">   let delta = 4; //x");
    assert!(
        spans
            .iter()
            .any(|s| s.kind == noted_highlight::TokenKind::Number)
    );
    for span in spans {
        let style = s.ui.shared.theme.syntax(span.kind);
        for byte in span.start..span.end {
            assert_eq!(buf[(2 + byte as u16, 2)].fg, style.fg.unwrap_or_default());
        }
    }
}

#[test]
fn idle_draws_finish_highlighting_after_a_spent_budget() {
    use noted_core::limits::{HIGHLIGHT_MAX_BYTES, HIGHLIGHT_MAX_LINE_BYTES};
    let long = "x".repeat(HIGHLIGHT_MAX_LINE_BYTES + 1);
    let prefix = format!("{long}\n").repeat(HIGHLIGHT_MAX_BYTES / HIGHLIGHT_MAX_LINE_BYTES + 1);
    let mut s = vim(&format!("{prefix}```rust\nlet end = 9;"));
    s.send([typed('G')]);
    let plain = body_frame(&mut s, 50, 5);
    assert!(row_text(&plain, 3).contains("let end = 9;"));
    assert_eq!(plain[(12, 3)].fg, ratatui::style::Color::Reset);
    assert!(s.ui.animating());
    s.send([Msg::Tick(s.ui.shared.now)]);
    let finished = body_frame(&mut s, 50, 5);
    assert_eq!(finished[(12, 3)].fg, ratatui::style::Color::Yellow);
    assert!(!s.ui.animating());
}

#[test]
fn wrapped_cursor_uses_logical_cells_and_keeps_combining_marks() {
    use noted_highlight::Budget;
    use noted_tui::{
        editor::{Editor, highlight::HighlightCache, motion::display_col},
        theme::Theme,
        widgets::editor::draw,
    };
    use ratatui::{Terminal, backend::TestBackend, layout::Position, style::Modifier};
    use std::cell::RefCell;
    let mut editor = Editor::new("abcdefghij\t\0界e\u{301}z", false);
    let cache = RefCell::new(HighlightCache::new(
        noted_core::limits::HIGHLIGHT_MAX_LINE_BYTES,
    ));
    let mut terminal = Terminal::new(TestBackend::new(9, 4)).unwrap();
    for _ in 0..10 {
        editor.key(KeyCode::Right.into(), 1);
    }
    for expected in [10, 12, 14, 16, 17, 17, 18] {
        let col = display_col(editor.buffer(), editor.cursor());
        assert_eq!(col, expected);
        terminal
            .draw(|f| {
                let area = f.area();
                let cursor = draw(
                    &editor,
                    &cache,
                    &Theme::default(),
                    &mut Budget::bytes(0),
                    f,
                    area,
                );
                assert_eq!(
                    cursor,
                    Some(Position::new((col % 9) as u16, (col / 9) as u16))
                );
            })
            .unwrap();
        let buf = terminal.backend().buffer();
        assert_eq!((buf[(3, 1)].symbol(), buf[(4, 1)].symbol()), ("^", "@"));
        assert!(buf[(3, 1)].modifier.contains(Modifier::DIM));
        assert_eq!(buf[(5, 1)].symbol(), "界");
        assert_eq!(buf[(7, 1)].symbol(), "e\u{301}");
        assert!(cache.borrow().behind());
        editor.key(KeyCode::Right.into(), 1);
    }
}

#[test]
fn dismissed_save_reply_does_not_complete_a_new_write() {
    let mut s = vim("old");
    s.send("iX".chars().map(typed));
    let old = update(&mut s.ui, ctrl('s'));
    let answer = perform(&s.store, "fixture", &old[0]).unwrap();
    s.send([key(KeyCode::Esc)]);
    s.send(":q!".chars().map(typed).chain([key(KeyCode::Enter)]));
    let (item, hash) = ops::load_item(&s.store, &s.id).unwrap();
    s.send([
        Msg::OpenEditor(s.id, hash),
        typed('i'),
        typed('Y'),
        key(KeyCode::Esc),
    ]);
    let current = update(&mut s.ui, ctrl('s'));
    s.send([answer]);
    let new = format!("Y{}", item.body);
    assert_eq!(unsaved_text(&s.ui.editor).as_deref(), Some(new.as_str()));
    assert!(update(&mut s.ui, ctrl('s')).is_empty());
    s.send([perform(&s.store, "fixture", &current[0]).unwrap()]);
    assert!(unsaved_text(&s.ui.editor).is_none());
    assert_eq!(s.body(), new);
}

fn ex(s: &mut Session, command: &str) -> Vec<Effect> {
    s.send(command.chars().map(typed));
    update(&mut s.ui, key(KeyCode::Enter))
}

fn journal_paths(s: &Session, since: u64) -> Vec<DocPath> {
    s.store
        .changes_since(since, noted_core::limits::MAX_CHANGE_PAGE)
        .unwrap()
        .changes
        .into_iter()
        .map(|change| change.path)
        .collect()
}

#[test]
fn explicit_save_while_writing_uses_only_the_requested_text() {
    for (command, edit, keep_typing) in [
        (":wq", false, false),
        (":x", false, true),
        (":x", true, false),
        (":wq", true, true),
        (":w", true, true),
        ("ctrl-s", true, false),
    ] {
        let mut s = vim("base");
        let seq = s.store.head_seq();
        s.send([typed('i'), typed('X'), key(KeyCode::Esc)]);
        let first = ex(&mut s, ":w");
        if edit {
            s.send([typed('i'), typed('Y'), key(KeyCode::Esc)]);
        }
        let pending = if command == "ctrl-s" {
            update(&mut s.ui, ctrl('s'))
        } else {
            ex(&mut s, command)
        };
        assert!(pending.is_empty());
        if keep_typing {
            s.send([typed('i'), typed('Z'), key(KeyCode::Esc)]);
        }
        s.send([perform(&s.store, "fixture", &first[0]).unwrap()]);
        assert_eq!(s.store.head_seq(), seq + 1 + u64::from(edit));
        assert_eq!(journal_paths(&s, seq), [DocPath::item(&s.id)]);
        let expected = if edit { "YXbase" } else { "Xbase" };
        assert_eq!(s.body(), expected);
        assert_eq!(
            s.ui.view == ViewId::Items,
            !keep_typing && matches!(command, ":wq" | ":x")
        );
        assert_eq!(
            unsaved_text(&s.ui.editor),
            keep_typing.then(|| format!("Z{expected}"))
        );
    }
}

#[test]
fn unconfirmed_write_drops_pending_saves_and_keeps_the_draft() {
    for failure in ["body conflict", "error", "missing hash"] {
        let mut s = vim("base");
        s.send([typed('i'), typed('X'), key(KeyCode::Esc)]);
        let first = ex(&mut s, ":w");
        s.send([typed('i'), typed('Y'), key(KeyCode::Esc)]);
        assert!(ex(&mut s, ":x").is_empty());
        replace_body(&s.store, s.id, "peer");
        let seq = s.store.head_seq();
        let bytes = s.bytes();
        let mut reply = perform(&s.store, "fixture", &first[0]).unwrap();
        let Msg::OpDone(ref mut done) = reply else {
            panic!()
        };
        match failure {
            "error" => done.result.as_mut().unwrap_err().stale = false,
            "missing hash" => done.result = Ok(Default::default()),
            _ => (),
        }
        s.send([reply]);
        assert_eq!(s.ui.view, ViewId::Editor);
        assert_eq!(unsaved_text(&s.ui.editor).as_deref(), Some("YXbase"));
        assert!(s.ui.shared.message.as_ref().unwrap().error);
        assert_eq!(s.bytes(), bytes);
        assert!(journal_paths(&s, seq).is_empty());
    }
}

fn assert_unchanged_after_replies(
    ui: &mut State,
    store: &Store,
    replies: impl IntoIterator<Item = Msg>,
) {
    let docs = store.preview_snapshot().unwrap();
    let path = store.dir().join(".noted/changes.jsonl");
    let journal = fs::read(&path).unwrap();
    drive(ui, store, replies);
    assert_eq!(store.preview_snapshot().unwrap(), docs);
    assert_eq!(fs::read(path).unwrap(), journal);
}

#[test]
fn editor_waits_for_its_read_after_leaving_item_for_board() {
    for old_error in [false, true] {
        let (mut ui, store, _dir) = common::fixture("store-v12");
        drive(&mut ui, &store, [typed('3')]);
        let old = update(&mut ui, key(KeyCode::Enter));
        let [Effect::LoadItem(id)] = old.as_slice() else {
            panic!("{old:?}")
        };
        let doc = store.dir().join(format!("items/{id}.md"));
        let original = fs::read(&doc).unwrap();
        if old_error {
            fs::write(&doc, b"unfinished front matter").unwrap();
        }
        let old_reply = perform(&store, "fixture", &old[0]).unwrap();
        if old_error {
            fs::write(&doc, original).unwrap();
        }
        assert!(matches!(&old_reply,Msg::ItemLoaded(r) if r.result.is_err()==old_error));
        drive(&mut ui, &store, [typed('3')]);
        let open = update(&mut ui, typed('e'));
        assert_eq!(open, [Effect::LoadItem(*id)]);
        replace_body(&store, *id, "fresh body");
        let fresh = perform(&store, "fixture", &open[0]).unwrap();
        assert_unchanged_after_replies(&mut ui, &store, [old_reply]);
        assert!(render_to_string(&ui, 80, 24).contains("Loading body"));
        assert_unchanged_after_replies(&mut ui, &store, [fresh]);
        assert!(render_to_string(&ui, 80, 24).contains("fresh body"));
    }
}

#[test]
fn reopened_editor_drops_old_stale_check_and_cancelled_initial_read() {
    let mut s = vim("base");
    s.send([typed('i'), typed('X'), key(KeyCode::Esc)]);
    let write = ex(&mut s, ":w");
    replace_body(&s.store, s.id, "peer-v1");
    let stale = perform(&s.store, "fixture", &write[0]).unwrap();
    let check = update(&mut s.ui, stale);
    let old = perform(&s.store, "fixture", &check[0]).unwrap();
    assert!(ex(&mut s, ":q!").is_empty());
    let open = Msg::OpenEditor(s.id, ops::load_item(&s.store, &s.id).unwrap().1);
    let cancelled = update(&mut s.ui, open.clone());
    s.send([key(KeyCode::Esc)]);
    let fresh = update(&mut s.ui, open);
    let doc = s.store.dir().join(format!("items/{}.md", s.id));
    let bytes = s.bytes();
    fs::write(&doc, b"unfinished front matter").unwrap();
    let error = perform(&s.store, "fixture", &cancelled[0]).unwrap();
    fs::write(&doc, bytes).unwrap();
    replace_body(&s.store, s.id, "peer-v2");
    let fresh = perform(&s.store, "fixture", &fresh[0]).unwrap();
    assert_unchanged_after_replies(&mut s.ui, &s.store, [old, error]);
    assert!(s.frame().contains("Loading body"));
    assert_unchanged_after_replies(&mut s.ui, &s.store, [fresh]);
    assert!(s.frame().contains("peer-v2"));
    assert!(!s.frame().contains("peer-v1"));
}

#[test]
fn identical_pending_writes_belong_to_their_own_openings() {
    let mut s = vim("base");
    s.send([typed('i'), typed('X'), key(KeyCode::Esc)]);
    let old = ex(&mut s, ":w");
    assert!(ex(&mut s, ":q!").is_empty());
    let hash = ops::load_item(&s.store, &s.id).unwrap().1;
    s.send([
        Msg::OpenEditor(s.id, hash),
        typed('i'),
        typed('X'),
        key(KeyCode::Esc),
    ]);
    let fresh = ex(&mut s, ":wq");
    assert_eq!(old, fresh);
    let seq = s.store.head_seq();
    let old = perform(&s.store, "fixture", &old[0]).unwrap();
    assert_eq!(journal_paths(&s, seq), [DocPath::item(&s.id)]);
    let stale = perform(&s.store, "fixture", &fresh[0]).unwrap();
    assert_unchanged_after_replies(&mut s.ui, &s.store, [old]);
    assert_eq!(s.ui.view, ViewId::Editor);
    assert!(unsaved_text(&s.ui.editor).is_some());
    assert_unchanged_after_replies(&mut s.ui, &s.store, [stale]);
    assert!(
        s.ui.shared
            .message
            .as_ref()
            .unwrap()
            .text
            .contains("body changed elsewhere")
    );
    assert_eq!(unsaved_text(&s.ui.editor).as_deref(), Some("Xbase"));
}

fn store_state(s: &Session) -> (Vec<u8>, Vec<u8>) {
    let journal = fs::read(s.store.dir().join(".noted/changes.jsonl")).unwrap();
    (s.bytes(), journal)
}

#[test]
fn refused_write_of_a_dismissed_opening_is_reported_after_discarding() {
    let mut s = vim("base");
    s.send([typed('i'), typed('X'), key(KeyCode::Esc)]);
    let write = ex(&mut s, ":w");
    replace_body(&s.store, s.id, "peer");
    let reply = perform(&s.store, "fixture", &write[0]).unwrap();
    assert!(matches!(&reply, Msg::OpDone(d) if d.result.as_ref().is_err_and(|e| e.stale)));
    assert!(ex(&mut s, ":q!").is_empty());
    assert_eq!(s.ui.view, ViewId::Items);
    assert_eq!(shown(&s), Some(("saving body".into(), false)));
    let before = store_state(&s);
    let docs = s.store.preview_snapshot().unwrap();
    let effects = update(&mut s.ui, reply);
    assert!(effects.is_empty(), "{effects:?}");
    assert_eq!(s.ui.view, ViewId::Items);
    let message = s.ui.shared.message.as_ref().unwrap();
    assert!(message.error);
    assert!(message.text.starts_with("earlier body save failed: "));
    assert!(!message.text.ends_with('.'));
    assert!(
        s.frame().contains("earlier body save failed"),
        "{}",
        s.frame()
    );
    assert!(unsaved_text(&s.ui.editor).is_none());
    assert_eq!(store_state(&s), before);
    assert_eq!(s.store.preview_snapshot().unwrap(), docs);
    assert_eq!(s.body(), "peer");
}

#[test]
fn refused_write_of_a_dismissed_opening_leaves_the_new_opening_alone() {
    for in_flight in [false, true] {
        let mut s = vim("base");
        s.send([typed('i'), typed('X'), key(KeyCode::Esc)]);
        let old = ex(&mut s, ":w");
        assert!(ex(&mut s, ":q!").is_empty());
        replace_body(&s.store, s.id, "peer");
        let old = perform(&s.store, "fixture", &old[0]).unwrap();
        let hash = ops::load_item(&s.store, &s.id).unwrap().1;
        s.send([
            Msg::OpenEditor(s.id, hash),
            typed('i'),
            typed('Y'),
            key(KeyCode::Esc),
        ]);
        let mut fresh = None;
        if in_flight {
            let write = ex(&mut s, ":w");
            assert_eq!(write.len(), 1);
            assert!(ex(&mut s, ":x").is_empty());
            fresh = Some(perform(&s.store, "fixture", &write[0]).unwrap());
        }
        let before = store_state(&s);
        assert!(s.frame().contains('●'));
        let effects = update(&mut s.ui, old);
        assert!(effects.is_empty(), "{effects:?}");
        assert_eq!(s.ui.view, ViewId::Editor);
        assert!(
            s.ui.shared
                .message
                .as_ref()
                .is_some_and(|m| m.error && m.text.starts_with("earlier body save failed: "))
        );
        assert_eq!(unsaved_text(&s.ui.editor).as_deref(), Some("Ypeer"));
        assert_eq!(store_state(&s), before);
        assert!(s.frame().contains('●'));
        match fresh {
            Some(reply) => {
                s.send([reply]);
                assert_eq!(s.body(), "Ypeer");
                assert_eq!(s.ui.view, ViewId::Items);
            }
            None => {
                let write = ex(&mut s, ":wq");
                assert_eq!(write.len(), 1);
                s.send([perform(&s.store, "fixture", &write[0]).unwrap()]);
                assert_eq!(s.body(), "Ypeer");
                assert_eq!(s.ui.view, ViewId::Items);
            }
        }
    }
}

fn vim_item(title: &str) -> Session {
    let mut s = Session::open(title, None);
    s.send([key(KeyCode::Esc)]);
    s.ui.shared.vim = true;
    let hash = s.ui.shared.index.get(&s.id).unwrap().hash;
    s.send([Msg::OpenEditor(s.id, hash)]);
    s
}

fn shown(s: &Session) -> Option<(String, bool)> {
    s.ui.shared
        .message
        .as_ref()
        .map(|m| (m.text.clone(), m.error))
}

fn skip_stage(s: &Session) {
    let (item, hash) = ops::load_item(&s.store, &s.id).unwrap();
    let stage = &item.todo.unwrap().stages[0].id;
    ops::set_stage(
        &s.store,
        &s.id,
        stage,
        StageStatus::Skipped,
        Expect::Hash(hash),
        "fixture",
    )
    .unwrap();
}

#[test]
fn leaving_while_the_stale_check_is_pending_says_the_body_was_not_saved() {
    for stage in [false, true] {
        for q_first in [false, true] {
            let mut s = vim_item(if stage {
                "Maintenance window in January"
            } else {
                "Cluster operations"
            });
            let original = s.body();
            s.send([typed('i'), typed('X'), key(KeyCode::Esc)]);
            let write = ex(&mut s, ":w");
            if stage {
                skip_stage(&s);
            } else {
                replace_body(&s.store, s.id, "peer");
            }
            let refused = perform(&s.store, "fixture", &write[0]).unwrap();
            let check = update(&mut s.ui, refused);
            assert_eq!(check, [Effect::LoadItem(s.id)]);
            let read = perform(&s.store, "fixture", &check[0]).unwrap();
            assert!(s.ui.shared.message.is_none());
            if q_first {
                assert!(ex(&mut s, ":q").is_empty());
                assert_eq!(shown(&s), Some(("saving body".into(), false)));
            }
            assert!(ex(&mut s, ":q!").is_empty());
            assert_ne!(s.ui.view, ViewId::Editor);
            let (text, error) = shown(&s).unwrap();
            assert!(error);
            assert!(text.starts_with("body not saved"), "{text}");
            assert!(!text.ends_with('.'));
            let frame = s.frame();
            assert!(frame.contains("body not saved"), "{frame}");
            assert!(!frame.contains("saving body"), "{frame}");
            let before = (store_state(&s), s.ui.view, shown(&s));
            let effects = update(&mut s.ui, read);
            assert!(effects.is_empty(), "{effects:?}");
            assert_eq!((store_state(&s), s.ui.view, shown(&s)), before);
            let expected = if stage { original } else { "peer".into() };
            assert_eq!(s.body(), expected);
        }
    }
}

#[test]
fn a_queued_save_abandoned_by_discarding_is_reported_at_once() {
    for refused in [false, true] {
        let mut s = vim("base");
        let seq = s.store.head_seq();
        s.send([typed('i'), typed('X'), key(KeyCode::Esc)]);
        let first = ex(&mut s, ":w");
        s.send([typed('i'), typed('Y'), key(KeyCode::Esc)]);
        assert!(ex(&mut s, ":w").is_empty());
        assert!(ex(&mut s, ":q!").is_empty());
        assert_ne!(s.ui.view, ViewId::Editor);
        let (text, error) = shown(&s).unwrap();
        assert!(error);
        assert!(text.starts_with("later body changes not saved"), "{text}");
        assert!(!text.ends_with('.'));
        assert!(s.frame().contains("later body changes not saved"));
        assert_eq!(s.store.head_seq(), seq);
        if refused {
            replace_body(&s.store, s.id, "peer");
        }
        let seq = s.store.head_seq();
        let reply = perform(&s.store, "fixture", &first[0]).unwrap();
        let landed = s.store.head_seq() == seq + 1;
        assert_eq!(landed, !refused);
        let docs = s.store.preview_snapshot().unwrap();
        let effects = update(&mut s.ui, reply);
        assert!(effects.is_empty(), "{effects:?}");
        assert_ne!(s.ui.view, ViewId::Editor);
        assert_eq!(s.store.preview_snapshot().unwrap(), docs);
        assert_eq!(s.store.head_seq(), seq + u64::from(landed));
        let (text, error) = shown(&s).unwrap();
        assert!(error);
        if refused {
            assert!(text.starts_with("earlier body save failed: "), "{text}");
            assert_eq!(s.body(), "peer");
        } else {
            assert!(text.starts_with("later body changes not saved"), "{text}");
            assert_eq!(s.body(), "Xbase");
            assert_eq!(journal_paths(&s, seq - 1), [DocPath::item(&s.id)]);
        }
    }
}

#[test]
fn a_queued_save_of_the_same_text_abandons_nothing() {
    let mut s = vim("base");
    s.send([typed('i'), typed('X'), key(KeyCode::Esc)]);
    let first = ex(&mut s, ":w");
    assert!(ex(&mut s, ":wq").is_empty());
    assert!(ex(&mut s, ":q!").is_empty());
    assert_eq!(shown(&s), Some(("saving body".into(), false)));
    let reply = perform(&s.store, "fixture", &first[0]).unwrap();
    assert!(update(&mut s.ui, reply).is_empty());
    assert_eq!(shown(&s), Some(("body saved".into(), false)));
    assert_eq!(s.body(), "Xbase");
}

#[test]
fn a_successful_late_reply_settles_only_its_own_saving_notice() {
    let late = |s: &mut Session, quit_first: bool| {
        s.send([typed('i'), typed('X'), key(KeyCode::Esc)]);
        let write = ex(s, ":w");
        if quit_first {
            assert!(ex(s, ":q").is_empty());
        }
        assert!(ex(s, ":q!").is_empty());
        perform(&s.store, "fixture", &write[0]).unwrap()
    };
    let mut s = vim("base");
    let reply = late(&mut s, false);
    assert_eq!(shown(&s), Some(("saving body".into(), false)));
    assert!(update(&mut s.ui, reply).is_empty());
    assert_eq!(shown(&s), Some(("body saved".into(), false)));
    assert_eq!(s.body(), "Xbase");

    let mut s = vim("base");
    let reply = late(&mut s, true);
    assert_eq!(shown(&s), Some(("saving body".into(), false)));
    assert!(update(&mut s.ui, reply).is_empty());
    assert_eq!(shown(&s), Some(("body saved".into(), false)));
    assert_ne!(s.ui.view, ViewId::Editor);
    assert_eq!(s.body(), "Xbase");

    let mut s = vim("base");
    let reply = late(&mut s, true);
    let other = noted_tui::app::Message::info("other view");
    s.ui.shared.message = Some(other.clone());
    assert!(update(&mut s.ui, reply).is_empty());
    assert_eq!(s.ui.shared.message, Some(other));

    let mut s = vim("base");
    let old = late(&mut s, true);
    let hash = ops::load_item(&s.store, &s.id).unwrap().1;
    s.send([
        Msg::OpenEditor(s.id, hash),
        typed('i'),
        typed('Y'),
        key(KeyCode::Esc),
    ]);
    let fresh = ex(&mut s, ":w");
    assert!(ex(&mut s, ":q").is_empty());
    assert_eq!(shown(&s), Some(("saving body".into(), false)));
    let docs = s.store.preview_snapshot().unwrap();
    assert!(update(&mut s.ui, old).is_empty());
    assert_eq!(shown(&s), Some(("saving body".into(), false)));
    assert_eq!(s.ui.view, ViewId::Editor);
    assert_eq!(s.store.preview_snapshot().unwrap(), docs);
    s.send([perform(&s.store, "fixture", &fresh[0]).unwrap()]);
    assert_eq!(s.body(), "YXbase");
    assert_eq!(shown(&s), Some(("body saved".into(), false)));
}

// ---- Every TextTarget (WP-116b) ----

const T1: &str = "01M8RQKSEG0000000000000002";
const PAIR: &str = "pair";

fn v12(vim: bool) -> Session {
    let (mut ui, store, dir) = common::fixture("store-v12");
    ui.shared.vim = vim;
    Session {
        ui,
        store,
        id: T1.parse().unwrap(),
        _dir: dir,
    }
}

fn item_hash(s: &Session) -> Hash {
    ops::load_item(&s.store, &s.id).unwrap().1
}

fn workflow_hash(s: &Session, slug: &str) -> Hash {
    ops::load_workflow(&s.store, slug).unwrap().unwrap().1
}

fn pair_workflow(s: &Session) {
    let workflow = Workflow::parse(
        b"name = \"Pair\"\n\n[[stages]]\nid = \"alpha\"\nname = \"First\"\n\n[[stages]]\nid = \"beta\"\nname = \"Second\"\n",
    )
    .unwrap();
    ops::save_workflow(&s.store, PAIR, &workflow, Expect::Absent, "fixture").unwrap();
}

fn stage_note(s: &Session, stage: &str) -> TextTarget {
    TextTarget::StageNote {
        id: s.id,
        stage: stage.into(),
    }
}

fn resource_note(s: &Session) -> TextTarget {
    TextTarget::ResourceNote {
        id: s.id,
        resource: "ref001".into(),
    }
}

fn description(slug: &str, stage: StageKey) -> TextTarget {
    TextTarget::StageDescription {
        slug: slug.into(),
        stage,
    }
}

fn hash_of(s: &Session, target: &TextTarget) -> Hash {
    match target {
        TextTarget::StageDescription { slug, .. } => workflow_hash(s, slug),
        _ => item_hash(s),
    }
}

/// Open a target and answer its read; the editor then shows the stored text.
fn begin(s: &mut Session, target: &TextTarget) {
    let hash = hash_of(s, target);
    let effects = update(
        &mut s.ui,
        Msg::OpenText {
            target: Box::new(target.clone()),
            hash,
        },
    );
    assert_eq!(effects.len(), 1, "{effects:?}");
    assert!(matches!(
        effects[0],
        Effect::LoadItem(_) | Effect::LoadWorkflow(_)
    ));
    let reply = perform(&s.store, "fixture", &effects[0]).unwrap();
    assert!(update(&mut s.ui, reply).is_empty());
    assert_eq!(s.ui.view, ViewId::Editor);
}

fn type_x(s: &mut Session) {
    s.send([typed('i'), typed('X'), key(KeyCode::Esc)]);
}

fn stored_text(s: &Session, target: &TextTarget) -> Option<String> {
    match target {
        TextTarget::StageNote { id, stage } => ops::load_item(&s.store, id)
            .unwrap()
            .0
            .todo
            .unwrap()
            .stage(stage)
            .unwrap()
            .note
            .clone(),
        TextTarget::ResourceNote { id, resource } => ops::load_item(&s.store, id)
            .unwrap()
            .0
            .resources
            .iter()
            .find(|r| r.id == *resource)
            .unwrap()
            .note
            .clone(),
        TextTarget::StageDescription { slug, stage } => {
            let workflow = ops::load_workflow(&s.store, slug).unwrap().unwrap().0;
            match stage {
                StageKey::Id(id) => workflow.stages.iter().find(|d| d.id.as_deref() == Some(id)),
                StageKey::Row(row) => workflow.stages.get(*row),
            }
            .unwrap()
            .description
            .clone()
        }
    }
}

fn path_of(s: &Session, target: &TextTarget) -> DocPath {
    match target {
        TextTarget::StageDescription { slug, .. } => DocPath::workflow(slug).unwrap(),
        _ => DocPath::item(&s.id),
    }
}

fn request_of(target: &TextTarget, hash: Hash, text: Option<String>) -> OpRequest {
    let expect = Expect::Hash(hash);
    match target.clone() {
        TextTarget::StageNote { id, stage } => OpRequest::EditStages {
            id,
            edit: StagesEdit::SetNote { stage, note: text },
            expect,
        },
        TextTarget::ResourceNote { id, resource } => OpRequest::SetResourceNote {
            id,
            resource,
            note: text,
            expect,
        },
        TextTarget::StageDescription { slug, stage } => OpRequest::EditWorkflow {
            slug,
            edit: WorkflowEdit::Describe {
                stage,
                description: text,
            },
            expect,
        },
    }
}

fn the_write(effects: &[Effect]) -> OpRequest {
    let [Effect::Op { owner, request }] = effects else {
        panic!("expected one write: {effects:?}")
    };
    assert_eq!(*owner, ViewId::Editor);
    (**request).clone()
}

fn all_targets(s: &Session) -> Vec<(TextTarget, &'static str, &'static str)> {
    vec![
        (
            stage_note(s, "s20001"),
            "Stage · Request Okta PAM OPA",
            "note",
        ),
        (resource_note(s), "Note · Sample account guide", "note"),
        (
            description("onboarding", StageKey::Id("okta".into())),
            "onboarding · Request Okta PAM OPA",
            "description",
        ),
        (
            description("onboarding", StageKey::Row(0)),
            "onboarding · Request Okta PAM OPA",
            "description",
        ),
    ]
}

#[test]
fn every_text_target_saves_its_own_text_through_its_op() {
    for index in 0..4 {
        let mut s = v12(true);
        let (target, title, label) = all_targets(&s).remove(index);
        begin(&mut s, &target);
        let frame = s.frame();
        assert!(frame.contains(title), "{frame}");
        let original = stored_text(&s, &target).unwrap();
        let hash = hash_of(&s, &target);
        let seq = s.store.head_seq();
        type_x(&mut s);
        let write = ex(&mut s, ":w");
        let new = format!("X{original}");
        assert_eq!(
            the_write(&write),
            request_of(&target, hash, Some(new.clone()))
        );
        assert_eq!(s.store.head_seq(), seq, "nothing is written inside update");
        assert_eq!(unsaved_text(&s.ui.editor).as_deref(), Some(new.as_str()));
        let reply = perform(&s.store, "fixture", &write[0]).unwrap();
        assert!(update(&mut s.ui, reply).is_empty());
        assert_eq!(stored_text(&s, &target), Some(new.clone()));
        assert_eq!(journal_paths(&s, seq), [path_of(&s, &target)]);
        assert_eq!(shown(&s), Some((format!("{label} saved"), false)));
        assert_eq!(unsaved_text(&s.ui.editor), None);
        assert_eq!(s.ui.view, ViewId::Editor);
        assert!(ex(&mut s, ":w").is_empty());
        assert_eq!(s.store.head_seq(), seq + 1);
    }
}

#[test]
fn an_empty_text_removes_the_note_or_description() {
    for index in 0..4 {
        let mut s = v12(true);
        let (target, _, label) = all_targets(&s).remove(index);
        begin(&mut s, &target);
        let hash = hash_of(&s, &target);
        let seq = s.store.head_seq();
        s.send([typed('g'), typed('g'), typed('d'), typed('G')]);
        assert_eq!(unsaved_text(&s.ui.editor).as_deref(), Some(""));
        let write = ex(&mut s, ":w");
        assert_eq!(the_write(&write), request_of(&target, hash, None));
        s.send([perform(&s.store, "fixture", &write[0]).unwrap()]);
        assert_eq!(stored_text(&s, &target), None);
        assert_eq!(journal_paths(&s, seq), [path_of(&s, &target)]);
        assert_eq!(shown(&s), Some((format!("{label} saved"), false)));
    }
}

#[test]
fn a_text_equal_to_the_stored_one_writes_nothing() {
    for index in 0..2 {
        let mut s = v12(true);
        let (target, _, _) = all_targets(&s).remove(index);
        begin(&mut s, &target);
        let seq = s.store.head_seq();
        // A trailing newline is what the stored note drops anyway.
        s.send([typed('G'), typed('o'), key(KeyCode::Esc)]);
        assert!(unsaved_text(&s.ui.editor).is_some());
        assert!(ex(&mut s, ":w").is_empty());
        assert_eq!(shown(&s), Some(("nothing to save".into(), false)));
        assert_eq!(s.store.head_seq(), seq);
        assert!(journal_paths(&s, seq).is_empty());
    }
    let mut s = v12(true);
    let target = description("onboarding", StageKey::Id("okta".into()));
    begin(&mut s, &target);
    let seq = s.store.head_seq();
    assert!(ex(&mut s, ":w").is_empty());
    assert_eq!(s.store.head_seq(), seq);
}

#[test]
fn a_stale_note_is_saved_again_on_the_new_item_when_its_own_note_is_unchanged() {
    for index in 0..2 {
        let mut s = v12(true);
        let (target, _, _) = all_targets(&s).remove(index);
        begin(&mut s, &target);
        let original = stored_text(&s, &target).unwrap();
        let seq = s.store.head_seq();
        type_x(&mut s);
        let write = ex(&mut s, ":w");
        replace_body(&s.store, s.id, "peer");
        let fresh = item_hash(&s);
        let refused = perform(&s.store, "fixture", &write[0]).unwrap();
        let check = update(&mut s.ui, refused);
        assert_eq!(check, [Effect::LoadItem(s.id)]);
        assert!(s.ui.shared.message.is_none());
        let read = perform(&s.store, "fixture", &check[0]).unwrap();
        let again = update(&mut s.ui, read);
        let new = format!("X{original}");
        assert_eq!(
            the_write(&again),
            request_of(&target, fresh, Some(new.clone()))
        );
        s.send([perform(&s.store, "fixture", &again[0]).unwrap()]);
        assert_eq!(stored_text(&s, &target), Some(new));
        assert_eq!(s.body(), "peer");
        assert_eq!(s.store.head_seq(), seq + 2);
        assert_eq!(journal_paths(&s, seq), [DocPath::item(&s.id)]);
        assert_eq!(shown(&s), Some(("note saved".into(), false)));
    }
}

#[test]
fn a_note_changed_elsewhere_keeps_the_text_and_says_note() {
    for index in 0..2 {
        let mut s = v12(true);
        let (target, _, _) = all_targets(&s).remove(index);
        begin(&mut s, &target);
        type_x(&mut s);
        let write = ex(&mut s, ":w");
        let theirs = Some("theirs".to_owned());
        let hash = item_hash(&s);
        match &target {
            TextTarget::StageNote { id, stage } => ops::edit_stages(
                &s.store,
                id,
                StagesEdit::SetNote {
                    stage: stage.clone(),
                    note: theirs.clone(),
                },
                Expect::Hash(hash),
                "peer",
            ),
            TextTarget::ResourceNote { id, resource } => ops::set_resource_note(
                &s.store,
                id,
                resource,
                theirs.clone(),
                Expect::Hash(hash),
                "peer",
            ),
            TextTarget::StageDescription { .. } => unreachable!(),
        }
        .unwrap();
        let seq = s.store.head_seq();
        let refused = perform(&s.store, "fixture", &write[0]).unwrap();
        let check = update(&mut s.ui, refused);
        let read = perform(&s.store, "fixture", &check[0]).unwrap();
        assert!(update(&mut s.ui, read).is_empty());
        assert_eq!(
            shown(&s),
            Some((
                "note changed elsewhere; text kept here (ctrl-o writes a draft)".into(),
                true
            ))
        );
        assert!(unsaved_text(&s.ui.editor).unwrap().starts_with('X'));
        assert_eq!(stored_text(&s, &target), theirs);
        assert_eq!(s.store.head_seq(), seq);
        assert_eq!(s.ui.view, ViewId::Editor);
    }
}

fn pair_session(vim: bool) -> Session {
    let s = v12(vim);
    pair_workflow(&s);
    s
}

fn exchange_rows(s: &Session) {
    let hash = workflow_hash(s, PAIR);
    ops::edit_workflow(
        &s.store,
        PAIR,
        WorkflowEdit::Move {
            stage: StageKey::Row(0),
            to: 1,
        },
        Expect::Hash(hash),
        "peer",
    )
    .unwrap();
}

fn read_after_refusal(s: &mut Session, write: &Effect) -> Vec<Effect> {
    let refused = perform(&s.store, "fixture", write).unwrap();
    let check = update(&mut s.ui, refused);
    assert_eq!(check, [Effect::LoadWorkflow(PAIR.into())]);
    let read = perform(&s.store, "fixture", &check[0]).unwrap();
    update(&mut s.ui, read)
}

#[test]
fn a_stale_description_goes_to_the_stage_with_that_id_after_a_row_exchange() {
    let mut s = pair_session(true);
    let target = description(PAIR, StageKey::Id("beta".into()));
    begin(&mut s, &target);
    let seq = s.store.head_seq();
    type_x(&mut s);
    let write = ex(&mut s, ":w");
    exchange_rows(&s);
    let fresh = workflow_hash(&s, PAIR);
    let again = read_after_refusal(&mut s, &write[0]);
    assert_eq!(
        the_write(&again),
        request_of(&target, fresh, Some("X".into()))
    );
    s.send([perform(&s.store, "fixture", &again[0]).unwrap()]);
    let workflow = ops::load_workflow(&s.store, PAIR).unwrap().unwrap().0;
    let described: Vec<_> = workflow
        .stages
        .iter()
        .map(|d| (d.id.clone().unwrap(), d.description.clone()))
        .collect();
    assert_eq!(
        described,
        [("beta".into(), Some("X".into())), ("alpha".into(), None)]
    );
    assert_eq!(s.store.head_seq(), seq + 2);
    assert_eq!(journal_paths(&s, seq), [DocPath::workflow(PAIR).unwrap()]);
    assert_eq!(shown(&s), Some(("description saved".into(), false)));
}

#[test]
fn a_stale_description_of_a_row_is_kept_and_not_retried() {
    let mut s = pair_session(true);
    let target = description(PAIR, StageKey::Row(1));
    begin(&mut s, &target);
    type_x(&mut s);
    let write = ex(&mut s, ":w");
    exchange_rows(&s);
    let seq = s.store.head_seq();
    assert!(read_after_refusal(&mut s, &write[0]).is_empty());
    assert_eq!(
        shown(&s),
        Some((
            "the template changed; text kept here (ctrl-o writes a draft)".into(),
            true
        ))
    );
    assert_eq!(unsaved_text(&s.ui.editor).as_deref(), Some("X"));
    assert_eq!(s.store.head_seq(), seq);
    assert_eq!(s.ui.view, ViewId::Editor);
    assert!(
        ops::load_workflow(&s.store, PAIR)
            .unwrap()
            .unwrap()
            .0
            .stages[0]
            .description
            .is_none()
    );
}

#[test]
fn a_description_of_a_deleted_stage_or_template_keeps_the_text() {
    for template in [false, true] {
        let mut s = pair_session(true);
        let target = description(PAIR, StageKey::Id("beta".into()));
        begin(&mut s, &target);
        type_x(&mut s);
        let write = ex(&mut s, ":w");
        if template {
            fs::remove_file(s._dir.path().join("workflows/pair.toml")).unwrap();
        } else {
            let hash = workflow_hash(&s, PAIR);
            ops::edit_workflow(
                &s.store,
                PAIR,
                WorkflowEdit::Remove {
                    stage: StageKey::Id("beta".into()),
                },
                Expect::Hash(hash),
                "peer",
            )
            .unwrap();
        }
        let seq = s.store.head_seq();
        assert!(read_after_refusal(&mut s, &write[0]).is_empty());
        let reason = if template {
            "the template is gone"
        } else {
            "the stage is gone"
        };
        assert_eq!(
            shown(&s),
            Some((
                format!("{reason}; text kept here (ctrl-o writes a draft)"),
                true
            ))
        );
        assert_eq!(unsaved_text(&s.ui.editor).as_deref(), Some("X"));
        assert_eq!(s.store.head_seq(), seq);
        assert_eq!(s.ui.view, ViewId::Editor);
    }
}

#[test]
fn a_workflow_reply_for_another_slug_or_an_older_request_is_dropped() {
    let mut s = v12(true);
    let target = description("onboarding", StageKey::Id("okta".into()));
    let hash = workflow_hash(&s, "onboarding");
    let open = || Msg::OpenText {
        target: Box::new(target.clone()),
        hash,
    };
    let first = update(&mut s.ui, open());
    assert_eq!(first, [Effect::LoadWorkflow("onboarding".into())]);
    let other = perform(&s.store, "fixture", &Effect::LoadWorkflow("simple".into())).unwrap();
    assert!(update(&mut s.ui, other).is_empty());
    assert!(s.frame().contains("Loading description"));
    assert_eq!(unsaved_text(&s.ui.editor), None);
    let old = perform(&s.store, "fixture", &first[0]).unwrap();
    let second = update(&mut s.ui, open());
    assert_eq!(second, first);
    assert!(update(&mut s.ui, old).is_empty());
    assert!(s.frame().contains("Loading description"));
    let current = perform(&s.store, "fixture", &second[0]).unwrap();
    assert!(update(&mut s.ui, current).is_empty());
    assert!(!s.frame().contains("Loading description"));
    s.send([typed('i'), typed('X'), key(KeyCode::Esc)]);
    assert!(unsaved_text(&s.ui.editor).unwrap().starts_with('X'));
}

#[derive(Debug, Clone, Copy)]
enum Kind {
    Body,
    Stage,
    Resource,
    Description,
}

const KINDS: [Kind; 4] = [Kind::Body, Kind::Stage, Kind::Resource, Kind::Description];

impl Kind {
    fn label(self) -> &'static str {
        match self {
            Kind::Body => "body",
            Kind::Stage | Kind::Resource => "note",
            Kind::Description => "description",
        }
    }
    fn open(self, s: &mut Session) {
        let target = match self {
            Kind::Body => {
                let hash = item_hash(s);
                s.send([Msg::OpenEditor(s.id, hash)]);
                return;
            }
            Kind::Stage => stage_note(s, "s20002"),
            Kind::Resource => resource_note(s),
            Kind::Description => description("onboarding", StageKey::Id("slurm".into())),
        };
        begin(s, &target);
    }
    fn peer(self, s: &Session) {
        match self {
            Kind::Description => {
                let hash = workflow_hash(s, "onboarding");
                ops::edit_workflow(
                    &s.store,
                    "onboarding",
                    WorkflowEdit::Rename {
                        stage: StageKey::Id("mail".into()),
                        name: "Send mail".into(),
                    },
                    Expect::Hash(hash),
                    "peer",
                )
                .unwrap();
            }
            _ => replace_body(&s.store, s.id, "peer"),
        }
    }
}

#[test]
fn a_late_reply_of_one_opening_never_touches_another_opening() {
    for old_kind in KINDS {
        for new_kind in KINDS {
            let mut s = v12(true);
            let name = format!("{old_kind:?} then {new_kind:?}");
            old_kind.open(&mut s);
            type_x(&mut s);
            let old = ex(&mut s, ":w");
            assert!(ex(&mut s, ":q!").is_empty(), "{name}");
            old_kind.peer(&s);
            let old = perform(&s.store, "fixture", &old[0]).unwrap();
            new_kind.open(&mut s);
            s.send([typed('i'), typed('Y'), key(KeyCode::Esc)]);
            let fresh = ex(&mut s, ":w");
            assert_eq!(fresh.len(), 1, "{name}");
            let docs = s.store.preview_snapshot().unwrap();
            assert!(update(&mut s.ui, old).is_empty(), "{name}");
            assert_eq!(s.ui.view, ViewId::Editor, "{name}");
            let (text, error) = shown(&s).unwrap();
            assert!(error, "{name}: {text}");
            assert!(
                text.starts_with(&format!("earlier {} save failed: ", old_kind.label())),
                "{name}: {text}"
            );
            assert!(
                unsaved_text(&s.ui.editor).unwrap().starts_with('Y'),
                "{name}"
            );
            assert_eq!(s.store.preview_snapshot().unwrap(), docs, "{name}");
        }
    }
}

#[test]
fn a_successful_late_reply_of_another_opening_leaves_the_saving_notice_alone() {
    for old_kind in KINDS {
        for new_kind in KINDS {
            let mut s = v12(true);
            let name = format!("{old_kind:?} then {new_kind:?}");
            old_kind.open(&mut s);
            type_x(&mut s);
            let old = ex(&mut s, ":w");
            assert!(ex(&mut s, ":q!").is_empty(), "{name}");
            assert_eq!(
                shown(&s),
                Some((format!("saving {}", old_kind.label()), false)),
                "{name}"
            );
            let old = perform(&s.store, "fixture", &old[0]).unwrap();
            new_kind.open(&mut s);
            s.send([typed('i'), typed('Y'), key(KeyCode::Esc)]);
            let fresh = ex(&mut s, ":w");
            assert!(ex(&mut s, ":q").is_empty(), "{name}");
            let saving = (format!("saving {}", new_kind.label()), false);
            assert_eq!(shown(&s), Some(saving.clone()), "{name}");
            assert!(update(&mut s.ui, old).is_empty(), "{name}");
            assert_eq!(shown(&s), Some(saving), "{name}");
            assert_eq!(s.ui.view, ViewId::Editor, "{name}");
            let _ = fresh;
        }
    }
}

// ---- Leaving: the last word of an opening (WP-116b, N3) ----

#[test]
fn leaving_with_a_save_in_flight_ends_on_a_true_statement_after_a_refusal() {
    for kind in KINDS {
        let mut s = v12(true);
        kind.open(&mut s);
        if matches!(kind, Kind::Body) {
            s.send([
                Msg::Paste("x".repeat(MAX_DOC_BYTES as usize)),
                typed(':'),
                typed('w'),
                key(KeyCode::Enter),
            ]);
            assert!(shown(&s).unwrap().1, "too large is shown");
            s.send([typed('u')]);
        }
        type_x(&mut s);
        let write = ex(&mut s, ":w");
        assert_eq!(write.len(), 1, "{kind:?}");
        assert!(ex(&mut s, ":q!").is_empty());
        let saving = (format!("saving {}", kind.label()), false);
        assert_eq!(shown(&s), Some(saving), "{kind:?}");
        s.send([perform(&s.store, "fixture", &write[0]).unwrap()]);
        assert_eq!(
            shown(&s),
            Some((format!("{} saved", kind.label()), false)),
            "{kind:?}"
        );
    }
}

#[test]
fn leaving_after_a_dirty_hint_and_a_save_ends_on_the_save() {
    for kind in KINDS {
        let mut s = v12(true);
        kind.open(&mut s);
        type_x(&mut s);
        assert!(ex(&mut s, ":q").is_empty());
        assert_eq!(
            shown(&s),
            Some(("unsaved changes · :w saves · :q! discards".into(), false))
        );
        let write = ex(&mut s, ":w");
        assert!(ex(&mut s, ":q!").is_empty());
        assert_eq!(
            shown(&s),
            Some((format!("saving {}", kind.label()), false)),
            "{kind:?}"
        );
        s.send([perform(&s.store, "fixture", &write[0]).unwrap()]);
        assert_eq!(
            shown(&s),
            Some((format!("{} saved", kind.label()), false)),
            "{kind:?}"
        );
    }
}

#[test]
fn a_discard_after_a_conflict_does_not_leave_the_kept_text_footer() {
    for kind in KINDS {
        let mut s = v12(true);
        kind.open(&mut s);
        type_x(&mut s);
        let write = ex(&mut s, ":w");
        kind.peer(&s);
        let refused = perform(&s.store, "fixture", &write[0]).unwrap();
        let check = update(&mut s.ui, refused);
        let read = perform(&s.store, "fixture", &check[0]).unwrap();
        let after = update(&mut s.ui, read);
        // A description of another stage is saved again; only the others conflict.
        let Some((text, error)) = shown(&s) else {
            assert_eq!(after.len(), 1, "{kind:?}");
            continue;
        };
        assert!(text.contains("text kept here") && error, "{kind:?}: {text}");
        assert!(ex(&mut s, ":q!").is_empty());
        let after = shown(&s);
        assert!(
            after
                .as_ref()
                .is_none_or(|(text, _)| !text.contains("text kept here")),
            "{kind:?}: {after:?}"
        );
        assert_ne!(s.ui.view, ViewId::Editor);
    }
}

#[test]
fn leaving_after_a_conflict_with_a_kept_text_says_what_became_of_it() {
    let mut s = v12(true);
    let target = stage_note(&s, "s20001");
    begin(&mut s, &target);
    type_x(&mut s);
    let write = ex(&mut s, ":w");
    replace_body(&s.store, s.id, "peer");
    ops::edit_stages(
        &s.store,
        &s.id,
        StagesEdit::SetNote {
            stage: "s20001".into(),
            note: Some("theirs".into()),
        },
        Expect::Hash(item_hash(&s)),
        "peer",
    )
    .unwrap();
    let refused = perform(&s.store, "fixture", &write[0]).unwrap();
    let check = update(&mut s.ui, refused);
    let read = perform(&s.store, "fixture", &check[0]).unwrap();
    update(&mut s.ui, read);
    assert!(shown(&s).unwrap().0.starts_with("note changed elsewhere"));
    assert!(ex(&mut s, ":q!").is_empty());
    assert_eq!(
        shown(&s),
        Some(("note not saved; the editor was left".into(), false))
    );
}

#[test]
fn a_check_dismissed_by_leaving_says_the_item_changed_elsewhere() {
    for kind in KINDS {
        if matches!(kind, Kind::Description) {
            continue;
        }
        let mut s = v12(true);
        kind.open(&mut s);
        type_x(&mut s);
        let write = ex(&mut s, ":w");
        kind.peer(&s);
        let refused = perform(&s.store, "fixture", &write[0]).unwrap();
        let check = update(&mut s.ui, refused);
        assert_eq!(check.len(), 1);
        assert!(ex(&mut s, ":q!").is_empty());
        let read = perform(&s.store, "fixture", &check[0]).unwrap();
        s.send([read]);
        let label = kind.label();
        assert_eq!(
            shown(&s),
            Some((
                format!("{label} not saved; the item changed elsewhere and the editor was left"),
                true
            )),
            "{kind:?}"
        );
    }
}

#[test]
fn a_description_check_dismissed_by_leaving_says_the_template_changed_elsewhere() {
    let mut s = v12(true);
    Kind::Description.open(&mut s);
    type_x(&mut s);
    let write = ex(&mut s, ":w");
    Kind::Description.peer(&s);
    let refused = perform(&s.store, "fixture", &write[0]).unwrap();
    let check = update(&mut s.ui, refused);
    assert_eq!(check.len(), 1);
    assert!(ex(&mut s, ":q!").is_empty());
    let read = perform(&s.store, "fixture", &check[0]).unwrap();
    s.send([read]);
    assert_eq!(
        shown(&s),
        Some((
            "description not saved; the template changed elsewhere and the editor was left".into(),
            true
        ))
    );
}

#[test]
fn okta_note_saved_in_the_editor_is_drawn_coloured_in_the_item() {
    let mut s = v12(false);
    let target = stage_note(&s, "s20001");
    let before = stored_text(&s, &target).unwrap();
    assert!(before.contains("```sh\nprintf approved\n```"), "{before}");
    let seq = s.store.head_seq();
    begin(&mut s, &target);
    let hash = item_hash(&s);
    s.send([typed('Y'), typed('e'), typed('s'), typed(' ')]);
    let write = update(&mut s.ui, ctrl('s'));
    let new = format!("Yes {before}");
    assert_eq!(
        the_write(&write),
        request_of(&target, hash, Some(new.clone()))
    );
    assert_eq!(s.store.head_seq(), seq);
    s.send([perform(&s.store, "fixture", &write[0]).unwrap()]);
    assert_eq!(stored_text(&s, &target), Some(new));
    assert_eq!(journal_paths(&s, seq), [DocPath::item(&s.id)]);
    assert_eq!(s.store.head_seq(), seq + 1);
    let change = s.store.changes_since(seq, 10).unwrap().changes;
    assert_eq!(change.len(), 1);
    assert_eq!(shown(&s), Some(("note saved".into(), false)));
    drive(
        &mut s.ui,
        &s.store,
        [
            Msg::Resize {
                width: 120,
                height: 40,
            },
            Msg::Reloaded(Box::new(snapshot(&s.store).unwrap())),
            Msg::OpenItem(s.id),
        ],
    );
    assert_eq!(s.ui.view, ViewId::Item);
    let plain = render_to_string(&s.ui, 120, 40);
    assert!(plain.contains("Yes Confirm the request."), "{plain}");
    assert!(plain.contains("printf approved"), "{plain}");
    let styled = render_styled(&s.ui, 120, 40);
    let line = styled
        .lines()
        .find(|l| l.contains("\"printf\""))
        .unwrap_or_else(|| panic!("printf is a token of its own:\n{styled}"));
    assert!(line.contains("Blue/Reset"), "{line}");
}
