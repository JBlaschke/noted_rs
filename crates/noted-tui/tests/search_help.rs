mod common;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use noted_core::{Store, ops};
use noted_tui::{
    Msg, State, ViewId,
    app::{drive, render_to_string, snapshot},
    keymap::{Action, BINDINGS, Scope},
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
fn hidden_commands_owns_the_cursor_until_the_filter_line_regains_focus() {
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

fn row_of<'a>(frame: &'a str, title: &str) -> Option<&'a str> {
    frame
        .lines()
        .find(|line| line.contains(title) && !line.contains('╭'))
}

#[test]
fn fixture_search_results_and_item_round_trip() {
    let (mut state, store, _dir) = common::fixture("store-basic");
    type_text(&mut state, &store, "/slurm sort:best");
    let results = state.shared.index.search("slurm", usize::MAX);
    assert!(results.len() > 1);
    keys(&mut state, &store, [KeyCode::Enter, KeyCode::Char('G')]);
    let last = state.shared.index.get(&results.last().unwrap().id).unwrap();
    let glyph = state.shared.theme.glyph(last).content.to_string();
    let prefix: String = last.title.chars().take(12).collect();
    let frame = render_to_string(&state, 80, 8);
    assert!(
        frame
            .lines()
            .any(|l| l.contains('›') && l.contains(&glyph) && l.contains(&prefix)),
        "{frame}"
    );
    keys(&mut state, &store, "gj/".chars().map(KeyCode::Char));
    assert_eq!(state.items.focus(), noted_tui::views::items::Focus::Filter);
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
    assert!(render_to_string(&state, 80, 20).contains("Help: Items"));
    keys(&mut state, &store, [KeyCode::Esc]);
    assert_eq!(render_to_string(&state, 80, 10), frame);
    insta::assert_snapshot!("fixture_search", frame);

    let title = state
        .shared
        .index
        .get(&results[1].id)
        .unwrap()
        .title
        .clone();
    keys(&mut state, &store, [KeyCode::Enter]);
    assert_eq!(state.view, ViewId::Items);
    assert_eq!(state.items.focus(), noted_tui::views::items::Focus::List);
    let list = render_to_string(&state, 80, 10);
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
    assert_eq!(state.view, ViewId::Items);
    assert_eq!(render_to_string(&state, 80, 10), list);
    keys(&mut state, &store, [KeyCode::Esc]);
    assert!(state.items.filter().is_default());
    assert_eq!(state.view, ViewId::Items);
}

#[test]
fn filter_line_consumes_shortcuts_and_edits_unicode() {
    let (mut state, store, _dir) = common::fixture("store-basic");
    type_text(&mut state, &store, "/");
    assert!(render_to_string(&state, 60, 6).contains("text  kind:todo"));
    type_text(&mut state, &store, "q?12/jk界é");
    let frame = render_to_string(&state, 60, 6);
    assert!(
        frame.lines().nth(1).unwrap().contains("/ q?12/jk界é")
            && frame.contains("no matching items")
    );
    keys(
        &mut state,
        &store,
        [KeyCode::Left, KeyCode::Backspace, KeyCode::Delete],
    );
    type_text(&mut state, &store, "🦀");
    keys(&mut state, &store, [KeyCode::Left]);
    type_text(&mut state, &store, "好");
    keys(&mut state, &store, [KeyCode::Right, KeyCode::Backspace]);
    let frame = render_to_string(&state, 60, 6);
    assert!(
        frame.lines().nth(1).unwrap().contains("/ q?12/jk好")
            && frame.contains("no matching items")
    );
    assert!(
        render_to_string(&state, 7, 3)
            .lines()
            .nth(1)
            .unwrap()
            .trim_end_matches('│')
            .trim_end()
            .ends_with('好')
    );
    assert_eq!(state.view, ViewId::Items);
    assert!(!state.quit);
    keys(&mut state, &store, [KeyCode::Enter]);
    assert_eq!(state.items.focus(), noted_tui::views::items::Focus::List);
    assert_eq!(state.items.filter().text.as_deref(), Some("q?12/jk好"));
    keys(&mut state, &store, [KeyCode::Esc]);
    assert!(state.items.filter().is_default());
    assert_eq!(state.view, ViewId::Items);
}

#[test]
fn reload_tracks_selection_by_id_and_a_removed_result_moves_it() {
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
    type_text(&mut state, &store, "/waypoint sort:best");
    keys(&mut state, &store, [KeyCode::Enter]);
    assert!(
        row_of(&render_to_string(&state, 60, 8), "Original result")
            .is_some_and(|r| r.contains('›'))
    );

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
    let frame = render_to_string(&state, 60, 8);
    assert!(frame.find("Waypoint").unwrap() < frame.find("Original result").unwrap());
    assert!(row_of(&frame, "Original result").is_some_and(|r| r.contains('›')));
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
    keys(&mut state, &store, [KeyCode::Esc]);
    assert_eq!(state.view, ViewId::Items);
    let frame = render_to_string(&state, 60, 8);
    assert!(!frame.contains("Original result"));
    assert!(row_of(&frame, "Waypoint").is_some_and(|r| r.contains('›')));
    keys(&mut state, &store, [KeyCode::Enter]);
    assert_eq!(state.view, ViewId::Item);
    assert!(render_to_string(&state, 60, 6).contains("Waypoint"));
}

#[test]
fn generated_help_snapshots_cover_every_binding() {
    let (mut state, store, _dir) = common::fixture("store-basic");
    let mut frames = Vec::new();
    for (origin, filter_line) in [
        (ViewId::Items, false),
        (ViewId::Board, false),
        (ViewId::Workflows, false),
        (ViewId::Item, false),
        (ViewId::Sync, false),
        (ViewId::Items, true),
    ] {
        if origin == ViewId::Item {
            let todo = state.shared.index.resolve("01M9SY6DNV").unwrap();
            drive(&mut state, &store, [Msg::OpenItem(todo)]);
            // The first stage is done and Help no longer lists `Space` there (UI3-1): the
            // second one is the stage that the key applies to.
            keys(&mut state, &store, [KeyCode::Char('j')]);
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
        if filter_line {
            type_text(&mut state, &store, "/");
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
            // The view's `F1` is the filter line's own key (`?` is help everywhere else):
            // Help lists it from the line only.
            let applies = match binding.scope {
                Scope::Global => true,
                Scope::Views(views) => {
                    views.contains(&origin) && binding.action != Action::ViewHelp
                }
            };
            if !filter_line {
                assert_eq!(
                    origin_keys.contains(&format!("{}: {}", binding.keys, binding.help).as_str()),
                    applies,
                    "{origin:?} {}: {}\n{frame}",
                    binding.keys,
                    binding.help
                );
            }
        }
        if filter_line {
            assert!(body.contains(&"Down: move down"));
            assert!(body.contains(&"Esc: leave the line, keeping the filter"));
            assert!(body.contains(&"Enter: apply the filter and go to the list"));
            assert!(!body.iter().any(|line| line.contains("Esc: back")
                || line.contains(": open")
                || line.contains("collapse")
                || line.contains("first row")));
            assert!(
                !body
                    .iter()
                    .any(|line| line.starts_with(['q', '?', '/', '1', '2', '3', '4', 'j', 'k']))
            );
        }
        frames.push(frame);
        keys(&mut state, &store, [KeyCode::Esc]);
        assert_eq!(state.view, origin);
        if filter_line {
            keys(&mut state, &store, [KeyCode::Esc]);
        }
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
    assert_eq!(state.view, ViewId::Items);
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
        keys(&mut state, &store, [KeyCode::Enter]);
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
    for origin in [ViewId::Items, ViewId::Item, ViewId::Sync] {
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
fn the_filter_line_owns_colon_and_digits_but_not_commands_or_help() {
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

fn help_at(width: u16, height: u16, origin: ViewId) -> (State, Store, tempfile::TempDir) {
    let (mut state, store, dir) = common::fixture("store-v12");
    drive(&mut state, &store, [Msg::Resize { width, height }]);
    drive(&mut state, &store, [Msg::Go(origin)]);
    type_text(&mut state, &store, "?");
    assert_eq!(state.view, ViewId::Help);
    (state, store, dir)
}

#[test]
fn wide_help_has_two_columns_of_key_groups_in_every_look() {
    for (width, height) in [(120, 40), (160, 45), (200, 50)] {
        let (mut state, _store, _dir) = help_at(width, height, ViewId::Items);
        let colour = render_to_string(&state, width, height);
        let styles = noted_tui::app::render_styled(&state, width, height);
        // Both columns carry keys on the same rows, and every binding is still listed once.
        let both = colour
            .lines()
            .filter(|l| l.matches(": ").count() >= 2)
            .count();
        assert!(both >= 5, "{colour}");
        assert!(
            colour.contains("Global keys") && colour.contains("Help controls"),
            "{colour}"
        );
        assert!(!colour.contains("Up/Down: scroll"), "{colour}");
        insta::assert_snapshot!(
            format!("help_wide_{width}x{height}"),
            format!("{colour}\n\n{styles}")
        );

        state.shared.theme.ascii = true;
        let ascii = render_to_string(&state, width, height);
        assert!(ascii.is_ascii(), "{ascii}");
        insta::assert_snapshot!(format!("help_wide_{width}x{height}_ascii"), ascii);

        state.shared.theme.ascii = false;
        state.shared.theme.no_color = true;
        assert_eq!(render_to_string(&state, width, height), colour);
        let mono = noted_tui::app::render_styled(&state, width, height);
        assert!(mono.lines().all(|l| l.contains(" Reset/Reset ")));
        assert!(!mono.contains("REVERSED") && !styles.contains("REVERSED"));
    }
}

#[test]
fn help_offers_scroll_keys_exactly_where_there_is_something_to_scroll() {
    let sizes = [
        (200, 50),
        (160, 45),
        (120, 28),
        (120, 14),
        (120, 8),
        (70, 64),
        (70, 12),
        (30, 9),
    ];
    let scroll = [
        (KeyCode::Up, Action::Up),
        (KeyCode::Down, Action::Down),
        (KeyCode::PageUp, Action::PageUp),
        (KeyCode::PageDown, Action::PageDown),
        (KeyCode::Home, Action::First),
        (KeyCode::End, Action::Last),
    ];
    let mut scrolled = 0;
    for (width, height) in sizes {
        for origin in [ViewId::Items, ViewId::Workflows] {
            let (mut state, store, _dir) = help_at(width, height, origin);
            // Walk from the top to the end, one line down at a time, checking every key at
            // every position.
            for _ in 0..300 {
                let before = render_to_string(&state, width, height);
                let offered = noted_tui::app::available(&state);
                for (code, action) in scroll {
                    let mut fresh = state.clone();
                    drive(&mut fresh, &store, [key(code)]);
                    let changed = render_to_string(&fresh, width, height) != before;
                    let listed = offered.iter().any(|b| b.action == action);
                    assert_eq!(
                        listed, changed,
                        "{origin:?} {width}x{height} {action:?}\n{before}"
                    );
                    assert_eq!(noted_tui::views::help::offers(&state, action), changed);
                }
                if !scroll
                    .iter()
                    .any(|(_, a)| noted_tui::views::help::offers(&state, *a) && *a == Action::Down)
                {
                    break;
                }
                scrolled += 1;
                keys(&mut state, &store, [KeyCode::Down]);
            }
        }
    }
    assert!(scrolled > 20);
}

#[test]
fn a_help_that_fits_offers_no_scroll_key_and_a_long_one_walks_to_its_last_binding() {
    let (state, _store, _dir) = help_at(160, 45, ViewId::Items);
    let frame = render_to_string(&state, 160, 45);
    let footer = |frame: &str| frame.lines().rev().nth(1).unwrap().to_string();
    assert!(
        footer(&frame).contains("esc back") && !footer(&frame).contains("scroll"),
        "{frame}"
    );
    let (mut state, store, _dir) = help_at(120, 14, ViewId::Items);
    let top = render_to_string(&state, 120, 14);
    assert!(footer(&top).contains("scroll"), "{top}");
    keys(&mut state, &store, [KeyCode::End]);
    let bottom = render_to_string(&state, 120, 14);
    assert!(bottom.contains("q: quit"), "{bottom}");
    assert!(!footer(&bottom).contains("scroll"), "{bottom}");
    keys(&mut state, &store, [KeyCode::Home]);
    assert_eq!(render_to_string(&state, 120, 14), top);
}
