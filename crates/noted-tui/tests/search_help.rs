mod common;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use noted_core::{Store, ops};
use noted_tui::{
    Msg, State, ViewId,
    app::{drive, render_to_string, snapshot},
    keymap::{BINDINGS, Scope},
};

fn key(code: KeyCode) -> Msg {
    Msg::Key(KeyEvent::new(code, KeyModifiers::NONE))
}

fn keys(state: &mut State, store: &Store, codes: impl IntoIterator<Item = KeyCode>) {
    assert!(drive(state, store, codes.into_iter().map(key)).is_empty());
}

fn type_text(state: &mut State, store: &Store, text: &str) {
    keys(state, store, text.chars().map(KeyCode::Char));
}

fn reload(state: &mut State, store: &Store) {
    drive(
        state,
        store,
        [Msg::Reloaded(Box::new(snapshot(store).unwrap()))],
    );
}

#[test]
fn hidden_commands_owns_the_cursor_until_search_regains_focus() {
    use ratatui::{Terminal, backend::TestBackend};

    let (mut state, store, _dir) = common::fixture("store-v12");
    drive(
        &mut state,
        &store,
        [Msg::Resize {
            width: 40,
            height: 6,
        }],
    );
    type_text(&mut state, &store, "/Runbook");
    let mut terminal = Terminal::new(TestBackend::new(40, 6)).unwrap();
    let draw = |terminal: &mut Terminal<TestBackend>, state: &State| {
        terminal
            .draw(|frame| noted_tui::app::view(state, frame))
            .unwrap();
    };
    draw(&mut terminal, &state);
    assert!(terminal.backend().cursor_visible());
    drive(
        &mut state,
        &store,
        [Msg::Key(KeyEvent::new(
            KeyCode::Char('p'),
            KeyModifiers::CONTROL,
        ))],
    );
    type_text(&mut state, &store, "help");
    draw(&mut terminal, &state);
    assert!(!terminal.backend().cursor_visible());
    assert!(render_to_string(&state, 40, 12).contains(": help"));
    keys(&mut state, &store, [KeyCode::Esc]);
    draw(&mut terminal, &state);
    assert!(terminal.backend().cursor_visible());
    assert!(render_to_string(&state, 40, 6).contains("/ Runbook"));
}

#[test]
fn fixture_search_results_and_item_round_trip() {
    let (mut state, store, _dir) = common::fixture("store-basic");
    type_text(&mut state, &store, "/slurm");
    let results = state.shared.index.search("slurm", usize::MAX);
    assert!(results.len() > 1);
    keys(&mut state, &store, [KeyCode::End]);
    let last = state.shared.index.get(&results.last().unwrap().id).unwrap();
    assert!(render_to_string(&state, 80, 4).contains(&format!(
        "› {} {}",
        state.shared.theme.glyph(last),
        last.title
    )));
    keys(&mut state, &store, [KeyCode::Home, KeyCode::Down]);
    assert_eq!(state.view, ViewId::Search);
    let frame = render_to_string(&state, 80, 10);
    assert!(frame.contains("F1 help") && !frame.contains("q quit"));
    state.shared.message = Some(noted_tui::app::Message::notice("searching"));
    assert!(render_to_string(&state, 80, 10).contains("searching"));
    state.shared.message = None;
    assert!(
        render_to_string(&state, 80, 10)
            .lines()
            .nth_back(1)
            .unwrap()
            .ends_with("F1 help")
    );
    keys(&mut state, &store, [KeyCode::F(1)]);
    assert!(render_to_string(&state, 80, 20).contains("Help: Search"));
    keys(&mut state, &store, [KeyCode::Esc]);
    assert_eq!(render_to_string(&state, 80, 10), frame);
    insta::assert_snapshot!("fixture_search", frame);

    let expected = state.shared.index.get(&results[1].id).unwrap();
    let title = expected.title.clone();
    keys(&mut state, &store, [KeyCode::Enter]);
    assert_eq!(state.view, ViewId::Item);
    assert!(
        render_to_string(&state, 80, 10)
            .lines()
            .next()
            .unwrap()
            .contains(&title)
    );
    keys(&mut state, &store, [KeyCode::Esc]);
    assert_eq!(state.view, ViewId::Search);
    assert_eq!(render_to_string(&state, 80, 10), frame);
    keys(&mut state, &store, [KeyCode::Esc]);
    assert_eq!(state.view, ViewId::Tree);
}

#[test]
fn query_consumes_shortcuts_and_edits_unicode() {
    let (mut state, store, _dir) = common::fixture("store-basic");
    type_text(&mut state, &store, "/");
    assert!(render_to_string(&state, 60, 6).contains("type to search"));
    keys(&mut state, &store, [KeyCode::Enter]);
    type_text(&mut state, &store, "q?12/jk界é");
    let frame = render_to_string(&state, 60, 6);
    assert!(frame.lines().nth(1).unwrap().contains("/ q?12/jk界é") && frame.contains("no matches"));
    keys(
        &mut state,
        &store,
        [KeyCode::Left, KeyCode::Backspace, KeyCode::Delete],
    );
    type_text(&mut state, &store, "🦀");
    keys(&mut state, &store, [KeyCode::Left]);
    type_text(&mut state, &store, "好");
    keys(
        &mut state,
        &store,
        [KeyCode::Right, KeyCode::Backspace, KeyCode::Enter],
    );
    let frame = render_to_string(&state, 60, 6);
    assert!(frame.lines().nth(1).unwrap().contains("/ q?12/jk好") && frame.contains("no matches"));
    assert!(
        render_to_string(&state, 7, 3)
            .lines()
            .nth(1)
            .unwrap()
            .trim_end_matches('│')
            .trim_end()
            .ends_with('好')
    );
    assert_eq!(state.view, ViewId::Search);
    assert!(!state.quit);
    keys(&mut state, &store, [KeyCode::Esc]);
    assert_eq!(state.view, ViewId::Tree);
}

#[test]
fn reload_tracks_selection_by_id_and_clears_a_removed_result() {
    let (mut state, store, _dir) = common::fixture("store-basic");
    let (original, _) = ops::create_item(
        &store,
        &state.shared.index,
        ops::NewItem {
            title: "Original result".into(),
            body: "waypoint\n".into(),
            ..Default::default()
        },
        "other",
    )
    .unwrap();
    reload(&mut state, &store);
    type_text(&mut state, &store, "/waypoint");
    assert!(render_to_string(&state, 60, 6).contains("› • Original result"));

    ops::create_item(
        &store,
        &state.shared.index,
        ops::NewItem {
            title: "Waypoint".into(),
            ..Default::default()
        },
        "other",
    )
    .unwrap();
    reload(&mut state, &store);
    let frame = render_to_string(&state, 60, 6);
    assert!(frame.find("Waypoint").unwrap() < frame.find("› • Original result").unwrap());
    keys(&mut state, &store, [KeyCode::Enter]);
    assert_eq!(state.view, ViewId::Item);
    assert!(render_to_string(&state, 60, 6).contains("Original result"));

    ops::delete_item(
        &store,
        &state.shared.index,
        &original,
        ops::DeleteMode::Subtree,
        "other",
    )
    .unwrap();
    reload(&mut state, &store);
    keys(&mut state, &store, [KeyCode::Esc, KeyCode::Enter]);
    assert_eq!(state.view, ViewId::Search);
    let frame = render_to_string(&state, 60, 6);
    assert!(frame.contains("Waypoint"));
    assert!(!frame.contains("Original result"));
    assert!(!frame.contains("› • Waypoint"));
    keys(&mut state, &store, [KeyCode::Up, KeyCode::Enter]);
    assert_eq!(state.view, ViewId::Item);
    assert!(render_to_string(&state, 60, 6).contains("Waypoint"));
}

#[test]
fn generated_help_snapshots_cover_every_binding() {
    let (mut state, store, _dir) = common::fixture("store-basic");
    let mut frames = Vec::new();
    for origin in [
        ViewId::Tree,
        ViewId::Board,
        ViewId::Workflows,
        ViewId::Todos,
        ViewId::Item,
        ViewId::Sync,
        ViewId::Search,
    ] {
        if origin == ViewId::Item {
            let todo = state.shared.index.resolve("01M9SY6DNV").unwrap();
            drive(&mut state, &store, [Msg::OpenItem(todo)]);
        } else {
            drive(&mut state, &store, [Msg::Go(origin)]);
        }
        state.shared.sync = noted_tui::app::SyncIndicator::Synced;
        if origin == ViewId::Sync {
            let mut status = noted_sync::status(&store).unwrap();
            status.remote = Some("https://notes.example".into());
            status.parked.push(noted_sync::Parked {
                id: "draft".into(),
                path: noted_core::DocPath::config(),
                at: jiff::Timestamp::UNIX_EPOCH,
                base: None,
                local: noted_core::Hash::of(b"local"),
                remote: noted_core::Hash::of(b"remote"),
                conflicts: vec![],
            });
            drive(&mut state, &store, [Msg::SyncStatus(Box::new(Ok(status)))]);
        }
        if origin == ViewId::Search {
            keys(&mut state, &store, [KeyCode::F(1)]);
        } else {
            type_text(&mut state, &store, "?");
        }
        assert_eq!(state.view, ViewId::Help);
        let frame = render_to_string(&state, 70, 64);
        let body = frame
            .lines()
            .skip(1)
            .take(60)
            .map(|l| l.trim().trim_matches('│').trim())
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>();
        let origin_keys: Vec<_> = body
            .iter()
            .copied()
            .take_while(|&l| l != "Help controls")
            .chain(body.iter().copied().skip_while(|&l| l != "Global keys"))
            .collect();
        for binding in BINDINGS {
            let applies = match binding.scope {
                Scope::Global => true,
                Scope::Views(views) => views.contains(&origin),
            };
            if origin != ViewId::Search {
                assert_eq!(
                    origin_keys.contains(&format!("{}: {}", binding.keys, binding.help).as_str()),
                    applies,
                    "{origin:?} {}: {}\n{frame}",
                    binding.keys,
                    binding.help
                );
            }
        }
        if origin == ViewId::Search {
            assert!(body.contains(&"Down: move down"));
            assert!(body.contains(&"Esc: back"));
            assert!(
                !body
                    .iter()
                    .any(|line| line.starts_with(['q', '?', '/', '1', '2', '3', '4', 'j', 'k']))
            );
        }
        frames.push(frame);
        keys(&mut state, &store, [KeyCode::Esc]);
        assert_eq!(state.view, origin);
    }
    for binding in BINDINGS {
        for key in binding.keys.split_whitespace() {
            assert!(
                frames.iter().flat_map(|frame| frame.lines()).any(|line| {
                    line.trim()
                        .trim_matches('│')
                        .trim()
                        .strip_suffix(binding.help)
                        .and_then(|prefix| prefix.strip_suffix(": "))
                        .is_some_and(|keys| keys.split_whitespace().any(|shown| shown == key))
                }),
                "missing {key}: {}",
                binding.help
            );
        }
    }
    insta::assert_snapshot!("generated_help", frames.join("\n\n"));
}

#[test]
fn narrow_help_wraps_and_scrolls_through_the_last_binding() {
    let (mut state, store, _dir) = common::fixture("store-basic");
    drive(
        &mut state,
        &store,
        [Msg::Resize {
            width: 14,
            height: 7,
        }],
    );
    type_text(&mut state, &store, "?");
    insta::assert_snapshot!("narrow_help_top", render_to_string(&state, 14, 7));
    keys(&mut state, &store, [KeyCode::PageDown]);
    let page = render_to_string(&state, 14, 7);
    let content = page
        .lines()
        .skip(1)
        .take(3)
        .map(|l| l.trim_matches('│').trim())
        .collect::<Vec<_>>();
    assert_eq!(content, ["down", "k Up: move", "up"]);
    keys(&mut state, &store, [KeyCode::PageUp]);
    let top = render_to_string(&state, 14, 7);
    assert!(top.contains("Up/Down:"));
    keys(&mut state, &store, [KeyCode::Down, KeyCode::Home]);
    assert_eq!(render_to_string(&state, 14, 7), top);
    keys(&mut state, &store, [KeyCode::End]);
    let bottom = render_to_string(&state, 14, 7);
    assert!(bottom.contains("q: quit"));
    keys(&mut state, &store, [KeyCode::Down, KeyCode::PageDown]);
    assert_eq!(render_to_string(&state, 14, 7), bottom);
    keys(&mut state, &store, [KeyCode::Up]);
    assert_ne!(render_to_string(&state, 14, 7), bottom);
    keys(&mut state, &store, [KeyCode::Esc]);
    assert_eq!(state.view, ViewId::Tree);
}

#[test]
fn fuzzy_marks_stay_on_the_visible_characters_after_truncation() {
    for prefix in ["界", "e\u{301}"] {
        let (mut state, store, _dir) = common::fixture("store-basic");
        let title = format!("{prefix}X{}Z", "w".repeat(60));
        ops::create_item(
            &store,
            &state.shared.index,
            ops::NewItem {
                title: title.clone(),
                ..Default::default()
            },
            "fixture",
        )
        .unwrap();
        reload(&mut state, &store);
        type_text(&mut state, &store, "/xz");
        let frame = render_to_string(&state, 50, 20);
        let row = frame
            .lines()
            .find(|l| l.contains(&format!("{prefix}X")))
            .unwrap();
        assert!(row.trim_end_matches('│').trim_end().ends_with('…') && !row.contains('Z'));
        let styled = noted_tui::app::render_styled(&state, 50, 20);
        let marks: Vec<_> = styled
            .lines()
            .filter(|l| l.contains("UNDERLINED"))
            .collect();
        assert_eq!(marks.len(), 1, "{styled}");
        assert!(marks[0].ends_with("\"X\""), "{styled}");
    }
}

#[test]
fn help_omits_manual_sync_without_a_remote_in_every_view() {
    let (mut state, store, _dir) = common::fixture("store-basic");
    for origin in [ViewId::Tree, ViewId::Todos, ViewId::Item, ViewId::Sync] {
        drive(&mut state, &store, [Msg::Go(origin)]);
        type_text(&mut state, &store, "?");
        let frame = render_to_string(&state, 100, 70);
        assert!(
            frame.contains("Global keys") && !frame.contains("u: sync now"),
            "{frame}"
        );
        keys(&mut state, &store, [KeyCode::Esc]);
    }
}

#[test]
fn search_owns_colon_and_digits_but_not_commands_or_help() {
    let (mut state, store, _dir) = common::fixture("store-v12");
    type_text(&mut state, &store, "/:cTn34");
    let frame = render_to_string(&state, 80, 24);
    assert!(frame.contains("/ :cTn34"));
    assert!(
        frame
            .lines()
            .nth_back(1)
            .unwrap()
            .ends_with("Ctrl-P commands · F1 help")
    );
    drive(
        &mut state,
        &store,
        [Msg::Key(noted_tui::keymap::press("Ctrl-P").unwrap())],
    );
    let commands = render_to_string(&state, 80, 24);
    assert!(commands.contains("Commands ") && commands.contains("/ :cTn34"));
    keys(&mut state, &store, [KeyCode::Esc, KeyCode::F(1)]);
    assert_eq!(state.view, ViewId::Help);
    keys(&mut state, &store, [KeyCode::Esc]);
    assert_eq!(render_to_string(&state, 80, 24), frame);
}
