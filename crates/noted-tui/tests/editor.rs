mod common;

use std::fs;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use noted_core::{
    DocPath, Expect, ItemId, StageStatus, Store,
    limits::MAX_DOC_BYTES,
    ops::{self, ItemPatch},
};
use noted_tui::{
    Effect, Msg, State, ViewId,
    app::{drive, perform, render_styled, render_to_string, snapshot},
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
        ("save", ViewId::Tree, "!original"),
        ("discard", ViewId::Tree, "original"),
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
    s.send([key(KeyCode::F(2))]);
    insta::assert_snapshot!("preview_100x30", s.frame());
    insta::assert_snapshot!("preview_style", render_styled(&s.ui, 100, 30));
    let narrow = render_to_string(&s.ui, 50, 20);
    assert!(narrow.contains("Preview") && !narrow.contains("noted:"));
    s.ui.shared.theme.ascii = true;
    s.ui.shared.theme.no_color = true;
    assert!(s.frame().is_ascii());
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
