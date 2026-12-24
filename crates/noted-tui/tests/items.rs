mod common;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use noted_core::{ItemFilter, ItemSort, ItemState, Kind, Preset, Store, TodoFilter, TodoView};
use noted_tui::{
    Effect, Msg, State, ViewId,
    app::{SizeClass, drive, render_styled, render_to_string, size_class, update},
    keymap::{Action, BINDINGS, Scope, available, press},
    views::items::Focus,
};

const TODAY: &str = "2026-12-21T00:00:00Z";

/// Sends a script: `\t` is Tab, `\u{2}` Shift-Tab, `\n` Enter, `\x1b` Esc, `\u{1}` F1.
fn keys(state: &mut State, store: &Store, script: &str) -> Vec<Effect> {
    drive(
        state,
        store,
        script.chars().map(|c| {
            Msg::Key(match c {
                '\u{2}' => KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT),
                '\t' => KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE),
                '\n' => KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
                '\x1b' => KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
                '\u{1}' => KeyEvent::new(KeyCode::F(1), KeyModifiers::NONE),
                c => KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE),
            })
        }),
    )
}

/// The effects of one key, not carried out.
fn effects_of(state: &mut State, key: KeyEvent) -> Vec<Effect> {
    update(state, Msg::Key(key))
}

fn plain(c: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE)
}

fn resize(state: &mut State, store: &Store, width: u16, height: u16) {
    drive(
        state,
        store,
        [
            Msg::Resize { width, height },
            Msg::Tick(TODAY.parse().unwrap()),
        ],
    );
}

fn fixture(name: &str, width: u16, height: u16) -> (State, Store, tempfile::TempDir) {
    let (mut state, store, dir) = common::fixture(name);
    resize(&mut state, &store, width, height);
    (state, store, dir)
}

fn words(state: &State) -> String {
    state.items.filter().to_words()
}

fn selected(state: &mut State, store: &Store) -> noted_core::ItemId {
    let effects = keys(state, store, "y");
    let [Effect::Copy(link)] = effects.as_slice() else {
        panic!("no item is selected: {effects:?}")
    };
    link.strip_prefix("noted:").unwrap().parse().unwrap()
}

fn title_of(state: &State, id: &noted_core::ItemId) -> String {
    state.shared.index.get(id).unwrap().title.clone()
}

/// The titles of the rows of the list, top to bottom, found in the left `width` columns.
fn listed(frame: &str, state: &State, width: usize, ids: &[noted_core::ItemId]) -> Vec<usize> {
    let lines: Vec<String> = frame
        .lines()
        .map(|l| l.chars().take(width).collect())
        .collect();
    ids.iter()
        .map(|id| {
            let title = title_of(state, id);
            let prefix: String = title.chars().take(24).collect();
            lines
                .iter()
                .position(|l| l.contains(&prefix) && !l.contains('╭'))
                .unwrap_or_else(|| panic!("{title} is not listed:\n{frame}"))
        })
        .collect()
}

/// The state that a key can change, as far as the view and the frame hold it.
fn observed(state: &State) -> String {
    let mut open: Vec<_> = state
        .items
        .expanded()
        .iter()
        .map(|id| id.to_string())
        .collect();
    open.sort();
    format!(
        "{:?} {:?} {:?} {:?} {} {open:?} prompt:{} view:{:?} back:{} {:?} quit:{}",
        state.items.filter(),
        state.items.line(),
        state.items.focus(),
        state.items.selected(),
        state.items.scroll(),
        state.prompt.is_some(),
        state.view,
        state.back.len(),
        state.shared.message.is_some(),
        state.quit,
    )
}

#[test]
fn the_entry_keys_land_in_items() {
    let (mut state, store, _dir) = fixture("store-v12", 160, 45);
    assert_eq!(state.view, ViewId::Items);
    for (from, name) in [('3', "Board"), ('4', "Workflows"), ('S', "Sync")] {
        keys(&mut state, &store, &from.to_string());
        assert_ne!(state.view, ViewId::Items, "{name}");
        keys(&mut state, &store, "/");
        assert_eq!(state.view, ViewId::Items, "/ from {name}");
        assert_eq!(state.items.focus(), Focus::Filter, "/ from {name}");
        keys(&mut state, &store, "\x1b");
        assert_eq!(state.items.focus(), Focus::List);
    }

    // `1` keeps the filter as it was; `2` is the Todos preset; `3` and `4` are the same.
    keys(&mut state, &store, "/hpc\n3");
    assert_eq!(state.view, ViewId::Board);
    keys(&mut state, &store, "1");
    assert_eq!(state.view, ViewId::Items);
    assert!(words(&state).contains("hpc"), "{}", words(&state));
    keys(&mut state, &store, "4");
    assert_eq!(state.view, ViewId::Workflows);
    keys(&mut state, &store, "2");
    assert_eq!(state.view, ViewId::Items);
    assert_eq!(
        *state.items.filter(),
        ItemFilter::preset(Preset::OpenTodos),
        "{}",
        words(&state)
    );
    assert_eq!(words(&state), "kind:todo state:open sort:due");
    assert!(state.items.selected().is_some());
    keys(&mut state, &store, "3");
    assert_eq!(state.view, ViewId::Board);
    // From an open item the same keys leave it.
    keys(&mut state, &store, "2\n");
    assert_eq!(state.view, ViewId::Item);
    keys(&mut state, &store, "/");
    assert_eq!(state.view, ViewId::Items);
    assert_eq!(state.items.focus(), Focus::Filter);
    keys(&mut state, &store, "\x1b2");
    assert_eq!(state.items.focus(), Focus::List);
    assert_eq!(words(&state), "kind:todo state:open sort:due");
    keys(&mut state, &store, "\n1");
    assert_eq!(state.view, ViewId::Items);
}

#[test]
fn the_filter_line_takes_every_character_and_the_list_takes_commands() {
    let (mut state, store, _dir) = fixture("store-v12", 160, 45);
    let text = ":#?/[]0123fzjkhlqSu rd";
    assert!(keys(&mut state, &store, &format!("/{text}")).is_empty());
    assert_eq!(state.view, ViewId::Items);
    assert_eq!(state.items.focus(), Focus::Filter);
    assert!(state.prompt.is_none());
    assert_eq!(state.items.line(), text);
    assert!(!state.quit);
    // `Ctrl-P` and `F1` still work there.
    drive(&mut state, &store, [Msg::Key(press("Ctrl-P").unwrap())]);
    assert!(state.prompt.is_some());
    assert_eq!(state.items.line(), text);
    keys(&mut state, &store, "\x1b");
    assert!(state.prompt.is_none());
    keys(&mut state, &store, "\u{1}");
    assert_eq!(state.view, ViewId::Help);
    keys(&mut state, &store, "\x1b");
    assert_eq!(state.view, ViewId::Items);
    assert_eq!(state.items.focus(), Focus::Filter);

    // In the list the same characters are commands: `:` opens the command section, `?` Help,
    // `#` the label filter, and no character reaches the line.
    keys(&mut state, &store, "\x1b");
    assert_eq!(state.items.focus(), Focus::List);
    keys(&mut state, &store, ":");
    assert!(state.prompt.is_some());
    keys(&mut state, &store, "\x1b#");
    assert!(
        render_to_string(&state, 160, 45).contains("filter by label"),
        "{}",
        render_to_string(&state, 160, 45)
    );
    keys(&mut state, &store, "\x1b?");
    assert_eq!(state.view, ViewId::Help);
}

#[test]
fn enter_and_escape_move_between_the_line_and_the_list() {
    let (mut state, store, _dir) = fixture("store-v12", 160, 45);
    keys(&mut state, &store, "/state:blocked");
    // Typing applies at once; Enter moves on to the list.
    assert!(words(&state).contains("state:blocked"));
    keys(&mut state, &store, "\n");
    assert_eq!(state.items.focus(), Focus::List);
    keys(&mut state, &store, "/");
    assert_eq!(state.items.focus(), Focus::Filter);
    keys(&mut state, &store, "\x1b");
    assert_eq!(state.items.focus(), Focus::List);
    assert!(
        words(&state).contains("state:blocked"),
        "Esc keeps the filter"
    );
    // In the list Esc clears a filter that is not the default; otherwise it goes back.
    keys(&mut state, &store, "\x1b");
    assert!(state.items.filter().is_default());
    assert_eq!(state.view, ViewId::Items);
    keys(&mut state, &store, "3");
    keys(&mut state, &store, "1");
    assert_eq!(state.view, ViewId::Items);
    keys(&mut state, &store, "\x1b");
    assert_eq!(state.view, ViewId::Board, "back from a default filter");
    keys(&mut state, &store, "1]");
    assert_eq!(state.items.filter().state, ItemState::Open);
    keys(&mut state, &store, "\x1b");
    assert_eq!(state.view, ViewId::Items);
    assert!(state.items.filter().is_default());
}

fn paste(state: &mut State, store: &Store, text: &str) -> Vec<Effect> {
    drive(state, store, [Msg::Paste(text.into())])
}

#[test]
fn a_paste_goes_into_the_filter_line_and_nowhere_else() {
    let (mut state, store, _dir) = fixture("store-v12", 160, 45);
    keys(&mut state, &store, "/");
    assert!(paste(&mut state, &store, "kind:todo state:open").is_empty());
    assert_eq!(state.items.line(), "kind:todo state:open");
    assert_eq!(state.items.focus(), Focus::Filter);
    // The list shows the words at once, as typing does.
    assert_eq!(words(&state), "kind:todo state:open");
    assert!(render_to_string(&state, 160, 45).contains("5 of 9"));

    // It goes in at the cursor, as one edit; a line break, a tab and a carriage return
    // return become one space each (CR LF one), other control characters are dropped.
    drive(
        &mut state,
        &store,
        [Msg::Key(KeyEvent::new(
            KeyCode::Char('u'),
            KeyModifiers::CONTROL,
        ))],
    );
    assert_eq!(state.items.line(), "");
    keys(&mut state, &store, "ab");
    drive(&mut state, &store, [Msg::Key(press("Left").unwrap())]);
    paste(&mut state, &store, "1\r\n2\n3\t4\r5\u{7}6");
    assert_eq!(state.items.line(), "a1 2 3 4 56b");

    // Without the line a paste has no target: nothing changes, nothing fails.
    keys(&mut state, &store, "\n");
    assert_eq!(state.items.focus(), Focus::List);
    let before = observed(&state);
    assert!(paste(&mut state, &store, "kind:note").is_empty());
    assert_eq!(observed(&state), before);
    keys(&mut state, &store, "3");
    assert_eq!(state.view, ViewId::Board);
    let line = state.items.line().to_owned();
    paste(&mut state, &store, "kind:note");
    assert_eq!(state.items.line(), line);

    // The open command section takes it, not the line behind it.
    keys(&mut state, &store, "/");
    let line = state.items.line().to_owned();
    drive(&mut state, &store, [Msg::Key(press("Ctrl-P").unwrap())]);
    paste(&mut state, &store, "help");
    assert_eq!(state.items.line(), line);
    assert!(render_to_string(&state, 160, 45).contains(": help"));
}

#[test]
fn a_very_long_paste_is_one_edit_with_one_refilter() {
    // No limit of `noted_core::limits` applies to a line that is never stored; the paste is
    // taken whole, and the filter is read once for it, not once per character.
    let (mut state, store, _dir) = fixture("store-v12", 160, 45);
    keys(&mut state, &store, "/");
    let text = "word ".repeat(40_000);
    let start = std::time::Instant::now();
    paste(&mut state, &store, &text);
    assert!(start.elapsed() < std::time::Duration::from_secs(5));
    assert_eq!(state.items.line(), text);
    assert_eq!(state.items.focus(), Focus::Filter);
    let frame = render_to_string(&state, 160, 45);
    assert!(frame.lines().all(|l| l.chars().count() <= 160));
    keys(&mut state, &store, "\x1b");
    assert_eq!(state.items.focus(), Focus::List);
    assert_eq!(state.items.line(), words(&state));
}

#[test]
fn tab_visits_filter_list_and_preview() {
    let (mut state, store, _dir) = fixture("store-v12", 160, 45);
    assert_eq!(state.items.focus(), Focus::List);
    for want in [Focus::Preview, Focus::Filter, Focus::List] {
        keys(&mut state, &store, "\t");
        assert_eq!(state.items.focus(), want);
    }
    for want in [Focus::Filter, Focus::Preview, Focus::List] {
        keys(&mut state, &store, "\u{2}");
        assert_eq!(state.items.focus(), want);
    }
    // Without a preview there are two panels: under 70 columns a compact frame has none.
    resize(&mut state, &store, 65, 24);
    for want in [Focus::Filter, Focus::List, Focus::Filter] {
        keys(&mut state, &store, "\t");
        assert_eq!(state.items.focus(), want);
    }
    // The focused panel decides what a letter does: in the line it is text.
    resize(&mut state, &store, 160, 45);
    assert_eq!(state.items.focus(), Focus::Filter);
    keys(&mut state, &store, "j");
    assert_eq!(state.items.line(), "j");
}

/// The id of the selected row, or `None` when nothing is selected.
fn selection(state: &mut State, store: &Store) -> Option<noted_core::ItemId> {
    match keys(state, store, "y").as_slice() {
        [Effect::Copy(link)] => Some(link.strip_prefix("noted:").unwrap().parse().unwrap()),
        _ => None,
    }
}

#[test]
fn the_focus_leaves_a_preview_that_is_no_longer_drawn() {
    // Wide to compact: the preview had the focus and the frame has none any more.
    let (mut state, store, _dir) = fixture("store-v12", 160, 45);
    keys(&mut state, &store, "2");
    let first = selection(&mut state, &store);
    keys(&mut state, &store, "\t");
    assert_eq!(state.items.focus(), Focus::Preview);
    resize(&mut state, &store, 60, 24);
    assert_eq!(state.items.focus(), Focus::List);
    assert!(
        available(&state)
            .iter()
            .any(|(b, _)| b.action == Action::Down)
    );
    keys(&mut state, &store, "jjj");
    assert_ne!(selection(&mut state, &store), first, "j moves the list");
    // The focus does not come back when the frame grows again.
    resize(&mut state, &store, 160, 45);
    assert_eq!(state.items.focus(), Focus::List);

    // A compact frame wide enough for a preview loses it when the filter leaves no row.
    let (mut state, store, _dir) = fixture("store-v12", 80, 24);
    keys(&mut state, &store, "2\t");
    assert_eq!(state.items.focus(), Focus::Preview);
    keys(&mut state, &store, "]");
    assert_eq!(state.items.focus(), Focus::Preview, "the preview is drawn");
    // A label that no item has: the label prompt of `#` leaves no row.
    keys(&mut state, &store, "#nolabel\n");
    let rows = state
        .shared
        .index
        .items(state.items.filter(), state.shared.today(), 2000)
        .rows
        .len();
    assert_eq!(rows, 0);
    assert_eq!(state.items.focus(), Focus::List);
    assert!(
        !available(&state)
            .iter()
            .any(|(b, _)| b.action == Action::Down),
        "an empty list has nothing to move over"
    );

    // The filter line is not a preview: a resize leaves it where it is.
    let (mut state, store, _dir) = fixture("store-v12", 160, 45);
    keys(&mut state, &store, "/sl");
    resize(&mut state, &store, 60, 24);
    assert_eq!(state.items.focus(), Focus::Filter);
    assert_eq!(state.items.line(), "sl");
}

#[test]
fn the_command_section_in_the_line_offers_no_back() {
    // Esc in the line leaves the line and keeps the filter; "back" would be a lie, and Help
    // does not list it there either.
    for (width, height) in [(160, 45), (80, 24)] {
        let (mut state, store, _dir) = fixture("store-v12", width, height);
        keys(&mut state, &store, "/");
        let offered = available(&state);
        assert!(!offered.is_empty());
        assert!(
            offered
                .iter()
                .all(|(b, key)| b.action != Action::Back && *key != "Esc"),
            "{width}x{height}: {:?}",
            offered
                .iter()
                .map(|(b, k)| (b.action, *k))
                .collect::<Vec<_>>()
        );
        // The same line, the same choices: every one that is listed does what it names.
        keys(&mut state, &store, "x\x1b");
        assert_eq!(state.items.focus(), Focus::List);
        assert_eq!(state.view, ViewId::Items);
        // Outside the line the list's Esc is back (or clear), and the section lists it.
        assert!(
            available(&state)
                .iter()
                .any(|(b, _)| b.action == Action::Back)
        );
    }
}

/// Everything Help shows from where the view is: its frames from the top to the end.
fn help_text(state: &mut State, store: &Store, width: u16, height: u16) -> String {
    let mut text = render_to_string(state, width, height);
    for _ in 0..12 {
        drive(state, store, [Msg::Key(press("PgDn").unwrap())]);
        text.push_str(&render_to_string(state, width, height));
    }
    text
}

#[test]
fn help_lists_f1_only_where_it_acts() {
    // `?` is help in the list (DESIGN 9 "Keys (v1.3)"); `F1` is the filter line's key, where
    // `?` is text. A row that names a key that does nothing is a lie.
    for (width, height) in [(160, 45), (80, 24)] {
        let (mut state, store, _dir) = fixture("store-v12", width, height);
        keys(&mut state, &store, "?");
        assert_eq!(state.view, ViewId::Help);
        let text = help_text(&mut state, &store, width, height);
        assert!(text.contains("?: help"), "{width}x{height}\n{text}");
        assert!(!text.contains("F1"), "{width}x{height}\n{text}");

        keys(&mut state, &store, "\x1b/");
        assert_eq!(state.items.focus(), Focus::Filter);
        keys(&mut state, &store, "\u{1}");
        assert_eq!(state.view, ViewId::Help);
        let text = help_text(&mut state, &store, width, height);
        assert!(text.contains("F1: help"), "{width}x{height}\n{text}");
        keys(&mut state, &store, "\x1b");
        assert_eq!(state.view, ViewId::Items);
        assert_eq!(state.items.focus(), Focus::Filter);
    }
}

/// The Items view over a copy of `store-basic` whose Lovelace item has a long body, at a size.
fn long_preview(width: u16, height: u16) -> (State, Store, tempfile::TempDir) {
    let (_, store, dir) = common::fixture("store-basic");
    let path = dir.path().join("items/01M9SY6DNVZS8JAG15ZS5YMNRZ.md");
    let mut text = std::fs::read_to_string(&path).unwrap();
    for n in 0..80 {
        text.push_str(&format!(
            "\nline {n} {}\n",
            "and a few more words to wrap at the width of the panel ".repeat(n % 3)
        ));
    }
    std::fs::write(&path, text).unwrap();
    let mut state = State::new(
        noted_tui::app::snapshot(&store).unwrap(),
        &noted_tui::TuiOptions::default(),
        false,
    );
    resize(&mut state, &store, width, height);
    keys(&mut state, &store, "/Lovelace\n\t");
    assert_eq!(state.items.focus(), Focus::Preview, "{width}x{height}");
    (state, store, dir)
}

fn press_key(state: &mut State, store: &Store, name: &str) {
    drive(state, store, [Msg::Key(press(name).unwrap())]);
}

#[test]
fn the_preview_scrolls_as_far_as_it_is_drawn() {
    // Wide, Extra and a compact frame with a preview: the end of the scroll is the end of what
    // the panel draws, whatever share of the width and of the height the layout gives it.
    for (width, height) in [(120, 30), (160, 45), (200, 30), (80, 24), (100, 20)] {
        let (mut state, store, _dir) = long_preview(width, height);
        let top = render_to_string(&state, width, height);
        assert!(top.contains("line 0"), "{width}x{height}: the top\n{top}");

        press_key(&mut state, &store, "End");
        let end = render_to_string(&state, width, height);
        assert!(
            end.contains("line 79"),
            "{width}x{height}: End shows the last line\n{end}"
        );
        // One more Down is the end already: nothing moves, not even the stored scroll.
        let at = state.items.scroll();
        press_key(&mut state, &store, "Down");
        assert_eq!(state.items.scroll(), at, "{width}x{height}");
        press_key(&mut state, &store, "PgDn");
        assert_eq!(state.items.scroll(), at, "{width}x{height}");
        assert_eq!(render_to_string(&state, width, height), end);

        // And one Up moves what is drawn at once, Down brings the end back.
        press_key(&mut state, &store, "Up");
        let up = render_to_string(&state, width, height);
        assert_ne!(
            up, end,
            "{width}x{height}: Up from the end moves the preview"
        );
        press_key(&mut state, &store, "Down");
        assert_eq!(render_to_string(&state, width, height), end);

        // A page is what the panel shows: Home, PgDn and PgUp meet at the top again.
        press_key(&mut state, &store, "Home");
        assert_eq!(render_to_string(&state, width, height), top);
        press_key(&mut state, &store, "PgDn");
        let page = render_to_string(&state, width, height);
        assert_ne!(page, top);
        let first = page.lines().find_map(|l| {
            l.split("line ")
                .nth(1)
                .map(|n| n.split_whitespace().next().unwrap().to_owned())
        });
        assert!(
            first.is_some_and(|n| n.parse::<usize>().unwrap() > 0),
            "{width}x{height}: a page moves past the first lines\n{page}"
        );
        press_key(&mut state, &store, "PgUp");
        assert_eq!(render_to_string(&state, width, height), top);
    }
}

const LOVELACE: &str = "01M8RQKSEG0000000000000002";
const TLS: &str = "01M8RQKXBG0000000000000006";

/// The rows of the preview panel of a frame, without the panel's border, its cell of padding and
/// trailing blanks. The list and the preview meet at `││` (`||` in ASCII).
fn preview_rows(frame: &str) -> Vec<String> {
    frame
        .lines()
        .filter_map(|l| l.split_once("││").or_else(|| l.split_once("||")))
        .map(|(_, right)| {
            let right = right.trim_end().trim_end_matches(['│', '|']);
            right
                .strip_prefix(' ')
                .unwrap_or(right)
                .trim_end()
                .to_owned()
        })
        .collect()
}

/// The preview rows of the todo that a filter line selects, in a fresh frame of a size.
fn preview_of(store_name: &str, filter: &str, width: u16, height: u16) -> (String, Vec<String>) {
    let (mut state, store, _dir) = fixture(store_name, width, height);
    keys(&mut state, &store, &format!("/{filter}\n"));
    assert_eq!(state.items.focus(), Focus::List);
    let frame = render_to_string(&state, width, height);
    let rows = preview_rows(&frame);
    (frame, rows)
}

#[test]
fn a_todo_with_needs_and_no_tracker_link_shows_its_graph_in_the_preview() {
    // None of the fixture's todos has a todo for a parent or a child: the graph is drawn for
    // its stages and their `needs` alone, in a Wide and in an Extra frame.
    for (width, height) in [(120, 40), (160, 45), (200, 50)] {
        let (frame, rows) = preview_of("store-v12", "Lovelace", width, height);
        let context = format!("{width}x{height}\n{frame}");
        let graph = rows
            .iter()
            .find(|r| r.contains('▶'))
            .unwrap_or_else(|| panic!("no graph in {context}"));
        // The three stages are in one row, left to right, with an edge into each of the later two.
        let at = |name: &str| {
            graph
                .find(name)
                .unwrap_or_else(|| panic!("{name} in {context}"))
        };
        assert!(at("Request") < at("Provision") && at("Provision") < at("Send"));
        assert_eq!(graph.matches('▶').count(), 2, "{context}");
        // The edge from the first stage to the third skips a layer: it runs under the second.
        assert!(
            rows.iter()
                .any(|r| r.trim_start().starts_with('╰') && r.ends_with('╯')),
            "{context}"
        );
        // It is not the list of the stages, which has each one in a row of its own.
        assert!(
            !rows.iter().any(|r| r.starts_with("◐ Provision")),
            "{context}"
        );
        assert_eq!(rows[0], "◐ in progress · onboarding", "{context}");
    }
}

#[test]
fn a_todo_whose_stages_have_no_edge_keeps_the_list() {
    // The graph of stages without an edge is one column of the same rows, without the colour
    // that the list gives each glyph: the list is kept.
    for (width, height) in [(120, 40), (160, 45), (200, 50)] {
        let (frame, rows) = preview_of("store-v12", "Retire", width, height);
        let context = format!("{width}x{height}\n{frame}");
        assert!(
            rows.iter().any(|r| r == "● Drain") && rows.iter().any(|r| r == "● Retire"),
            "{context}"
        );
        assert!(!rows.iter().any(|r| r.contains('▶')), "{context}");
    }
    // A note has no stages, and a todo whose only edge goes to a stage that is not there has
    // nothing to draw.
    let (frame, rows) = preview_of("store-v12", "Runbook", 160, 45);
    assert!(!rows.iter().any(|r| r.contains('▶')), "{frame}");
}

#[test]
fn a_cycle_is_named_under_the_graph_of_the_preview() {
    let (frame, rows) = preview_of("store-v12", "login", 160, 45);
    let graph = rows
        .iter()
        .position(|r| r.contains('▶'))
        .unwrap_or_else(|| panic!("no graph\n{frame}"));
    assert!(
        rows[graph].contains("Drain") && rows[graph].contains("Test"),
        "{frame}"
    );
    assert_eq!(rows[graph + 1].trim(), "◐ Reinstall─╯", "{frame}");
    assert_eq!(rows[graph + 2], "Cycle: Reinstall needs Test", "{frame}");
}

#[test]
fn the_graph_of_the_preview_is_drawn_where_it_fits_not_where_the_class_is_wide() {
    let drawn = |width, height| {
        let (frame, rows) = preview_of("store-v12", "Lovelace", width, height);
        (rows.iter().any(|r| r.contains('▶')), frame, rows)
    };
    // 80 columns: the preview of a compact frame has 34 columns, which three columns of
    // stages do not fit; the list stays, each stage in a row of its own.
    assert_eq!(size_class((80, 24)), SizeClass::Compact);
    let (graph, frame, rows) = drawn(80, 24);
    assert!(!graph, "{frame}");
    for stage in ["● Request Okta PAM OPA", "◐ Provision Slurm account"] {
        assert!(rows.iter().any(|r| r == stage), "{stage}\n{frame}");
    }
    // 100 columns is a compact frame too, and its preview fits the graph with the plain rule.
    assert_eq!(size_class((100, 30)), SizeClass::Compact);
    let (graph, frame, rows) = drawn(100, 30);
    assert!(graph, "{frame}");
    let row = rows.iter().find(|r| r.contains('▶')).unwrap();
    assert_eq!(row.matches("─┬▶").count(), 2, "{frame}");
    // Between the two the graph appears once and stays: the width is all that decides.
    let mut seen = vec![];
    for width in 70..=119 {
        seen.push(drawn(width, 30).0);
    }
    let first = seen
        .iter()
        .position(|&g| g)
        .expect("a graph by 119 columns");
    assert!(seen[first..].iter().all(|&g| g), "{seen:?}");
    assert!(
        (80..100).contains(&(70 + first)),
        "first drawn at {}",
        70 + first
    );
}

#[test]
fn a_todo_with_tracker_links_shows_them_in_its_graph() {
    let (mut state, store, _dir) = common::fixture("store-v12");
    let (parent, child): (noted_core::ItemId, noted_core::ItemId) =
        (LOVELACE.parse().unwrap(), TLS.parse().unwrap());
    noted_core::ops::move_item(
        &store,
        &state.shared.index,
        &child,
        noted_core::ops::Placement::Last(Some(parent)),
        noted_core::Expect::Hash(state.shared.index.get(&child).unwrap().hash),
        "fixture",
    )
    .unwrap();
    drive(
        &mut state,
        &store,
        [Msg::Reloaded(Box::new(
            noted_tui::app::snapshot(&store).unwrap(),
        ))],
    );
    // Wide enough for the relation's own label, which is never shortened.
    resize(&mut state, &store, 240, 50);
    for (filter, relation, stage) in [
        ("TLS", "Parent: Onboard new user: A. Lovelace", "Done"),
        ("Lovelace", "Child: Renew the TLS certificate", "Request"),
    ] {
        keys(&mut state, &store, &format!("\x1b/{filter}\n"));
        let frame = render_to_string(&state, 240, 50);
        let rows = preview_rows(&frame);
        let row = rows
            .iter()
            .find(|r| r.contains(relation))
            .unwrap_or_else(|| panic!("{relation}\n{frame}"));
        assert!(row.contains('▶') && row.contains(stage), "{frame}");
    }
}

#[test]
fn the_graph_leaves_the_description_in_view() {
    // The fixture's todos have no body: give four of the todos that have an edge one. The graph
    // of each takes at most three rows (two, and one more for a cycle), as its list does.
    let (_, store, _dir) = common::fixture("store-v12");
    let ids = [
        "01M8RQKSEG0000000000000002",
        "01M8RQKTDR0000000000000003",
        "01M8RQKVD00000000000000004",
        "01M8RQKWC80000000000000005",
    ];
    for id in ids {
        let id: noted_core::ItemId = id.parse().unwrap();
        let (mut item, hash) = noted_core::ops::load_item(&store, &id).unwrap();
        item.body = "THE DESCRIPTION\n".into();
        noted_core::ops::save_edited_item(&store, &id, &item.to_bytes(), hash, "fixture").unwrap();
    }
    for (width, height) in [(120, 40), (160, 45), (200, 50)] {
        let mut state = State::new(
            noted_tui::app::snapshot(&store).unwrap(),
            &noted_tui::TuiOptions::default(),
            false,
        );
        resize(&mut state, &store, width, height);
        keys(&mut state, &store, "/kind:todo\n");
        let mut found = 0;
        for _ in 0..10 {
            let rows = preview_rows(&render_to_string(&state, width, height));
            if let Some(at) = rows.iter().position(|r| r == "THE DESCRIPTION") {
                found += 1;
                // The state, the labels, a blank row, at most three rows of graph, a blank row.
                assert!(at <= 2 + 1 + 3 + 1, "{width}x{height}: row {at}\n{rows:#?}");
            }
            keys(&mut state, &store, "j");
        }
        assert_eq!(found, ids.len(), "{width}x{height}");
    }
}

#[test]
fn the_scroll_of_the_preview_counts_the_graph() {
    // A todo whose graph is 15 rows high, in front of a body of 61 lines.
    let (_, store, _dir) = common::fixture("store-v12");
    let id: noted_core::ItemId = LOVELACE.parse().unwrap();
    let (mut item, hash) = noted_core::ops::load_item(&store, &id).unwrap();
    let stages = &mut item.todo.as_mut().unwrap().stages;
    for n in 0..14 {
        let mut stage = noted_core::Stage::new(&format!("Extra {n}"));
        stage.id = format!("x{n:05}");
        stages.push(stage);
    }
    item.body = (0..60)
        .map(|n| format!("line {n}\n\n"))
        .chain(["THE END\n".to_owned()])
        .collect();
    noted_core::ops::save_edited_item(&store, &id, &item.to_bytes(), hash, "fixture").unwrap();
    for (width, height) in [(120, 40), (160, 45), (200, 50)] {
        let mut state = State::new(
            noted_tui::app::snapshot(&store).unwrap(),
            &noted_tui::TuiOptions::default(),
            false,
        );
        resize(&mut state, &store, width, height);
        keys(&mut state, &store, "/Lovelace\n\t");
        assert_eq!(state.items.focus(), Focus::Preview);
        let top = preview_rows(&render_to_string(&state, width, height));
        let stages = top.iter().filter(|r| r.contains("Extra")).count();
        assert!(
            top.iter().any(|r| r.contains('▶')) && stages == 14,
            "{width}x{height}: the graph is on top\n{top:#?}"
        );

        // The end of the scroll is the end of the text, with no row left empty under it.
        press_key(&mut state, &store, "End");
        let rows = preview_rows(&render_to_string(&state, width, height));
        assert_eq!(
            rows.last().map(String::as_str),
            Some("THE END"),
            "{rows:#?}"
        );
        assert!(
            rows.iter().all(|r| !r.contains('▶')),
            "the graph scrolled out"
        );
        // Nothing moves past it.
        let at = state.items.scroll();
        press_key(&mut state, &store, "Down");
        assert_eq!(state.items.scroll(), at);
        // And the way back reaches the graph again, row by row.
        press_key(&mut state, &store, "Home");
        assert_eq!(
            preview_rows(&render_to_string(&state, width, height)),
            top,
            "{width}x{height}"
        );
    }
}

#[test]
fn the_graph_of_the_preview_follows_ascii_and_no_color() {
    for (width, height) in [(120, 40), (160, 45)] {
        let (mut state, store, _dir) = fixture("store-v12", width, height);
        keys(&mut state, &store, "/Lovelace\n");
        let (colour, colour_styles) = wide_frame(&state, width, height);
        state.shared.theme.ascii = true;
        let (ascii, ascii_styles) = wide_frame(&state, width, height);
        state.shared.theme.ascii = false;
        state.shared.theme.no_color = true;
        let (mono, mono_styles) = wide_frame(&state, width, height);

        assert!(ascii.is_ascii(), "{ascii}");
        assert!(
            preview_rows(&ascii).iter().any(|r| r.contains("+->")),
            "{ascii}"
        );
        assert_eq!(mono, colour, "NO_COLOR changes no character");
        assert!(mono_styles.lines().all(|l| l.contains(" Reset/Reset ")));
        for styles in [&colour_styles, &ascii_styles, &mono_styles] {
            assert!(!styles.contains("REVERSED"));
            assert!(
                styles
                    .lines()
                    .all(|l| l.split_whitespace().nth(1).unwrap().ends_with("/Reset")),
                "no cell has a background"
            );
        }
        for frame in [&colour, &ascii, &mono] {
            assert!(
                frame
                    .lines()
                    .all(|l| unicode_width::UnicodeWidthStr::width(l) <= usize::from(width))
            );
        }
    }
}

fn shifted(state: &mut State, store: &Store, code: KeyCode) -> Vec<Effect> {
    drive(
        state,
        store,
        [Msg::Key(KeyEvent::new(code, KeyModifiers::SHIFT))],
    )
}

#[test]
fn shift_escape_and_shift_enter_mean_what_escape_and_enter_mean() {
    // The keymap reads Shift-Esc as Esc; the view has to as well, or the key that leaves the
    // line falls through to the global Back and leaves the view.
    let (mut state, store, _dir) = fixture("store-v12", 160, 45);
    keys(&mut state, &store, "3");
    assert_eq!(state.view, ViewId::Board);
    keys(&mut state, &store, "/sl");
    assert_eq!(
        (state.view, state.items.focus()),
        (ViewId::Items, Focus::Filter)
    );
    shifted(&mut state, &store, KeyCode::Esc);
    assert_eq!(
        (state.view, state.items.focus()),
        (ViewId::Items, Focus::List)
    );
    assert_eq!(words(&state), "sl");

    // In the list a filter that is not the default is cleared first, as Esc does.
    shifted(&mut state, &store, KeyCode::Esc);
    assert_eq!(state.view, ViewId::Items);
    assert!(state.items.filter().is_default());
    // With the default filter it goes back, as Esc does.
    shifted(&mut state, &store, KeyCode::Esc);
    assert_eq!(state.view, ViewId::Board);

    // On the preview it returns to the list.
    keys(&mut state, &store, "2\t");
    assert_eq!(state.items.focus(), Focus::Preview);
    shifted(&mut state, &store, KeyCode::Esc);
    assert_eq!(
        (state.view, state.items.focus()),
        (ViewId::Items, Focus::List)
    );

    // Shift-Enter in the line applies it, as Enter does.
    keys(&mut state, &store, "/kind:todo  state:open");
    shifted(&mut state, &store, KeyCode::Enter);
    assert_eq!(
        (state.view, state.items.focus()),
        (ViewId::Items, Focus::List)
    );
    assert_eq!(state.items.line(), "kind:todo state:open");
}

#[test]
fn tab_out_of_the_line_shows_the_canonical_words_as_enter_does() {
    for (width, height, back) in [(160, 45, Focus::Preview), (65, 24, Focus::List)] {
        for (script, tabbed) in [("\t", Focus::List), ("\u{2}", back)] {
            let (mut state, store, _dir) = fixture("store-v12", width, height);
            keys(&mut state, &store, "/state:open   kind:todo ");
            assert_eq!(
                state.items.line(),
                "state:open   kind:todo ",
                "typed as typed"
            );
            keys(&mut state, &store, script);
            let at = format!("{width}x{height} {script:?}");
            assert_eq!(state.items.focus(), tabbed, "{at}");
            assert_eq!(words(&state), "kind:todo state:open", "{at}");
            assert_eq!(
                state.items.line(),
                words(&state),
                "{at}: the line shows the words"
            );
        }
    }
}

#[test]
fn vim_keys_are_text_in_the_filter_line_and_motion_in_the_list() {
    // `shared.vim` is the editor's; the line types `j`, `k`, `:` and `/` as it does without it,
    // and Esc leaves it with the text kept.
    for vim in [false, true] {
        let (mut state, store, _dir) = fixture("store-v12", 160, 45);
        state.shared.vim = vim;
        keys(&mut state, &store, "/");
        assert_eq!(state.items.focus(), Focus::Filter, "vim {vim}");
        keys(&mut state, &store, "jk:/h");
        assert_eq!(state.items.line(), "jk:/h", "vim {vim}: typed as text");
        assert_eq!(state.items.focus(), Focus::Filter, "vim {vim}");
        assert_eq!(state.view, ViewId::Items, "vim {vim}");
        keys(&mut state, &store, "\x1b");
        assert_eq!(
            (state.view, state.items.focus()),
            (ViewId::Items, Focus::List),
            "vim {vim}: Esc leaves the line"
        );
        // Leaving writes the canonical words: the text is the same, quoted for its colon.
        assert_eq!(
            state.items.filter().text.as_deref(),
            Some("jk:/h"),
            "vim {vim}: the text is kept"
        );
        assert_eq!(state.items.line(), words(&state), "vim {vim}");

        // In the list `j` and `k` move, with Vim on or off.
        keys(&mut state, &store, "\x1b0");
        let top = selected(&mut state, &store);
        keys(&mut state, &store, "j");
        let next = selected(&mut state, &store);
        assert_ne!(top, next, "vim {vim}");
        keys(&mut state, &store, "k");
        assert_eq!(selected(&mut state, &store), top, "vim {vim}");
    }
}

#[test]
fn a_list_longer_than_the_row_limit_is_drawn_and_walked_to_its_end() {
    let dir = tempfile::tempdir().unwrap();
    drop(Store::init(dir.path(), "limit").unwrap());
    std::fs::create_dir_all(dir.path().join("items")).unwrap();
    let total = noted_core::limits::MAX_ITEM_ROWS + 100;
    for n in 0..total {
        let id = noted_core::ItemId::from_parts(0, n as u128);
        let doc = format!(
            "+++\nid = \"{id}\"\nkind = \"note\"\ntitle = \"Note {n}\"\nposition = \"U\"\n\
             created = \"1970-01-01T00:00:00Z\"\nupdated = \"1970-01-01T00:00:00Z\"\n+++\n\nBody {n}.\n"
        );
        std::fs::write(dir.path().join(format!("items/{id}.md")), doc).unwrap();
    }
    let store = Store::open(dir.path()).unwrap();
    let mut state = State::new(
        noted_tui::app::snapshot(&store).unwrap(),
        &noted_tui::TuiOptions::default(),
        false,
    );
    resize(&mut state, &store, 160, 45);
    let frame = render_to_string(&state, 160, 45);
    assert!(frame.contains(&format!("{total}+ of {total}")), "{frame}");

    // `G` is the last row drawn, the 2,000th, and a step further stays there.
    keys(&mut state, &store, "G");
    let last = selected(&mut state, &store);
    keys(&mut state, &store, "j");
    assert_eq!(selected(&mut state, &store), last);
    keys(&mut state, &store, "g");
    let first = selected(&mut state, &store);
    assert_ne!(first, last);
    let steps = noted_tui::app::drive(
        &mut state,
        &store,
        std::iter::repeat_n(Msg::Key(plain('j')), noted_core::limits::MAX_ITEM_ROWS - 1),
    );
    assert!(steps.is_empty());
    assert_eq!(
        selected(&mut state, &store),
        last,
        "1,999 steps from the top"
    );

    // A narrower filter lifts the mark: 100 notes match and the line says so without a plus.
    keys(&mut state, &store, "/Note 19");
    let frame = render_to_string(&state, 160, 45);
    assert!(!frame.contains("+ of"), "{frame}");
}

#[test]
fn state_kind_sort_and_clear_keys_change_one_word_each() {
    let (mut state, store, _dir) = fixture("store-v12", 160, 45);
    assert!(state.items.filter().is_default());
    // `]` and `[` go round open, active, blocked, done, cancelled, all.
    let mut seen = vec![];
    for _ in 0..6 {
        keys(&mut state, &store, "]");
        seen.push(state.items.filter().state);
    }
    assert_eq!(
        seen,
        [
            ItemState::Open,
            ItemState::Active,
            ItemState::Blocked,
            ItemState::Done,
            ItemState::Cancelled,
            ItemState::All,
        ]
    );
    keys(&mut state, &store, "[");
    assert_eq!(state.items.filter().state, ItemState::Cancelled);
    keys(&mut state, &store, "]");
    assert_eq!(state.items.filter().state, ItemState::All);

    // `f`: any, note, todo, any.
    let mut seen = vec![];
    for _ in 0..3 {
        keys(&mut state, &store, "f");
        seen.push(state.items.filter().kind);
    }
    assert_eq!(seen, [Some(Kind::Note), Some(Kind::Todo), None]);

    // `z` without a text: tree, due, updated, title; the best match only with a text.
    let mut seen = vec![];
    for _ in 0..5 {
        keys(&mut state, &store, "z");
        seen.push(state.items.filter().sort);
    }
    assert_eq!(
        seen,
        [
            ItemSort::Due,
            ItemSort::Updated,
            ItemSort::Title,
            ItemSort::Tree,
            ItemSort::Due
        ]
    );
    keys(&mut state, &store, "0");
    assert!(state.items.filter().is_default());
    keys(&mut state, &store, "/slurm\n");
    let mut seen = vec![];
    for _ in 0..6 {
        keys(&mut state, &store, "z");
        seen.push(state.items.filter().sort);
    }
    assert_eq!(
        seen,
        [
            ItemSort::Best,
            ItemSort::Due,
            ItemSort::Updated,
            ItemSort::Title,
            ItemSort::Tree,
            ItemSort::Best
        ]
    );
    // `0` clears the text and the words together.
    keys(&mut state, &store, "f]0");
    assert!(state.items.filter().is_default());
    assert_eq!(state.items.line(), "");
    assert!(
        !available(&state)
            .iter()
            .any(|(b, _)| b.action == Action::ClearFilter)
    );
    keys(&mut state, &store, "f");
    assert!(
        available(&state)
            .iter()
            .any(|(b, _)| b.action == Action::ClearFilter)
    );
}

#[test]
fn hash_filters_in_items_and_edits_labels_in_item_and_board() {
    let (mut state, store, _dir) = fixture("store-v12", 160, 45);
    keys(&mut state, &store, "#");
    let frame = render_to_string(&state, 160, 45);
    assert!(frame.contains("filter by label"), "{frame}");
    keys(&mut state, &store, "hpc\n");
    assert_eq!(state.items.filter().labels, ["hpc"]);
    assert!(words(&state).contains("hpc"), "{}", words(&state));
    // Item and Board still edit labels.
    keys(&mut state, &store, "0\n");
    assert_eq!(state.view, ViewId::Item);
    keys(&mut state, &store, "#");
    let frame = render_to_string(&state, 160, 45);
    assert!(
        frame.contains("labels") && !frame.contains("filter by label"),
        "{frame}"
    );
    keys(&mut state, &store, "\x1b");
    assert!(state.prompt.is_none());
    keys(&mut state, &store, "3#");
    assert_eq!(state.view, ViewId::Board);
    assert!(state.prompt.is_some());
    assert!(!render_to_string(&state, 160, 45).contains("filter by label"));
    keys(&mut state, &store, "\x1b");
    // `#` is bound twice in BINDINGS, to different views.
    let scopes: Vec<_> = BINDINGS
        .iter()
        .filter(|b| b.keys == "#")
        .map(|b| (b.action, b.scope))
        .collect();
    assert_eq!(scopes.len(), 2);
    assert!(
        scopes.iter().any(|(a, s)| *a == Action::FilterTag
            && matches!(s, Scope::Views(v) if *v == [ViewId::Items]))
    );
    assert!(scopes.iter().any(|(a, s)| *a == Action::EditTags
        && matches!(s, Scope::Views(v) if v.contains(&ViewId::Item) && !v.contains(&ViewId::Items))));
}

#[test]
fn tree_keys_act_only_in_the_tree_sort() {
    let (mut state, store, _dir) = fixture("store-v12", 160, 45);
    let root = selected(&mut state, &store);
    assert_eq!(title_of(&state, &root), "Operations");
    for (key, action) in [
        ("l", Action::Expand),
        ("Right", Action::Expand),
        ("h", Action::Collapse),
        ("Left", Action::Collapse),
        ("J", Action::ReorderDown),
        ("K", Action::ReorderUp),
        ("m", Action::Move),
    ] {
        let listed = |state: &State| {
            available(state)
                .iter()
                .any(|(b, _)| b.action == action && b.keys.split(' ').any(|k| k == key))
        };
        // Tree sort, on the first root: it has a fold and a sibling below it.
        let acts = matches!(action, Action::Expand | Action::Move | Action::ReorderDown);
        assert_eq!(listed(&state), acts, "{key} in the tree sort");
        // Every other sort: nothing is offered and the key does nothing.
        keys(&mut state, &store, "z");
        assert!(
            !listed(&state),
            "{key} in the {:?} sort",
            state.items.filter().sort
        );
        let before = observed(&state);
        let effects = effects_of(&mut state, press(key).unwrap());
        assert!(effects.is_empty());
        assert_eq!(observed(&state), before, "{key}");
        keys(&mut state, &store, "0");
    }
    // `l` opens the branch, `j` goes in, `h` goes back to the parent and folds it.
    keys(&mut state, &store, "l");
    assert!(state.items.expanded().contains(&root));
    keys(&mut state, &store, "j");
    let child = selected(&mut state, &store);
    assert_ne!(child, root);
    keys(&mut state, &store, "h");
    assert_eq!(selected(&mut state, &store), root);
    keys(&mut state, &store, "h");
    assert!(!state.items.expanded().contains(&root));
    // `J` and `K` ask for a move with the version that was drawn.
    let effects = effects_of(&mut state, plain('J'));
    assert!(
        matches!(effects.as_slice(), [Effect::Op { .. }]),
        "{effects:?}"
    );
    // `m` asks for the new parent.
    keys(&mut state, &store, "m");
    assert!(
        render_to_string(&state, 160, 45).contains("new parent"),
        "{}",
        render_to_string(&state, 160, 45)
    );
}

#[test]
fn the_keys_of_the_tree_still_mean_what_they_meant() {
    let (mut state, store, _dir) = fixture("store-v12", 160, 45);
    keys(&mut state, &store, "2");
    let todo = selected(&mut state, &store);
    // `s` on a todo asks for the stage first; on a note it does nothing.
    assert_eq!(effects_of(&mut state, plain('s')), [Effect::LoadItem(todo)]);
    keys(&mut state, &store, "0");
    keys(&mut state, &store, "G");
    let note = selected(&mut state, &store);
    assert!(state.shared.index.get(&note).unwrap().todo.is_none());
    assert!(effects_of(&mut state, plain('s')).is_empty());
    keys(&mut state, &store, "2");
    // `Space` ticks the next stage of the selected todo.
    assert!(matches!(
        effects_of(&mut state, plain(' ')).as_slice(),
        [Effect::LoadItem(_)]
    ));
    for (key, what) in [
        ("a", "create"),
        ("A", "create"),
        ("t", "workflow"),
        ("T", "workflow"),
        ("c", "cancel"),
        ("d", "delete"),
        ("r", "rename"),
    ] {
        let c = key.chars().next().unwrap();
        assert!(effects_of(&mut state, plain(c)).is_empty(), "{key}");
        assert!(state.prompt.is_some(), "{key} opens a prompt");
        assert_eq!(state.prompt.as_ref().unwrap().tag, what, "{key}");
        keys(&mut state, &store, "\x1b");
        assert!(state.prompt.is_none());
    }
    let id = selected(&mut state, &store);
    let hash = state.shared.index.get(&id).unwrap().hash;
    assert_eq!(effects_of(&mut state, plain('E')), [Effect::Edit(id, hash)]);
    // `e` opens the editor and `Enter` the item, each with a read of it.
    for (key, view) in [
        (plain('e'), ViewId::Editor),
        (
            KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
            ViewId::Item,
        ),
    ] {
        let (mut fresh, _fresh_store, _d) = fixture("store-v12", 160, 45);
        keys(&mut fresh, &store, "2");
        assert_eq!(selected(&mut fresh, &store), id);
        assert_eq!(effects_of(&mut fresh, key), [Effect::LoadItem(id)]);
        assert_eq!(fresh.view, view);
    }
    assert_eq!(
        keys(&mut state, &store, "y"),
        [Effect::Copy(format!("noted:{id}"))]
    );
}

/// The key that moves the other way along the same track.
fn opposite(action: Action) -> &'static str {
    match action {
        Action::Down => "Up",
        Action::Up => "Down",
        Action::PageDown => "PgUp",
        Action::PageUp => "PgDn",
        Action::Last => "Home",
        Action::First => "End",
        _ => unreachable!("{action:?} is not a movement"),
    }
}

fn is_movement(action: Action) -> bool {
    matches!(
        action,
        Action::Up
            | Action::Down
            | Action::First
            | Action::Last
            | Action::PageUp
            | Action::PageDown
    )
}

/// Whether the frame draws the preview (§9: wide always, compact from 70 columns with a row).
fn preview_drawn(state: &State) -> bool {
    let (width, height) = state.shared.size;
    size_class((width, height)) != SizeClass::Compact
        || (width >= 70 && state.items.selected().is_some())
}

/// One scenario of `offers_is_exactly_what_a_key_does`: a script at a size, then maybe a resize.
struct Scene {
    script: &'static str,
    size: (u16, u16),
    then: Option<(u16, u16)>,
}

impl Scene {
    fn build(&self) -> (State, Store, tempfile::TempDir) {
        let (mut state, store, dir) = fixture("store-v12", self.size.0, self.size.1);
        keys(&mut state, &store, self.script);
        if let Some((width, height)) = self.then {
            resize(&mut state, &store, width, height);
        }
        (state, store, dir)
    }
}

/// What the command section offers: the binding and the key it would press. The palette itself
/// is not in the section (`app::available`).
fn offered(state: &State) -> Vec<(Action, &'static str, &'static str)> {
    available(state)
        .into_iter()
        .filter(|(binding, _)| binding.action != Action::Palette)
        .map(|(binding, key)| (binding.action, binding.keys, key))
        .collect()
}

#[test]
fn offers_is_exactly_what_a_key_does() {
    let scenes = [
        ("tree, on a collapsed branch", "", (160, 45), None, false),
        (
            "tree, on a stage-carrying todo",
            "lj",
            (160, 45),
            None,
            false,
        ),
        ("due sort, on a todo", "2", (160, 45), None, false),
        ("title sort, on a note", "zzzG", (160, 45), None, false),
        ("blocked todos, one row", "2]]", (160, 45), None, true),
        ("filter line", "/", (160, 45), None, false),
        ("filter line, one match", "/slurm", (160, 45), None, true),
        (
            "filter line on the last row",
            "/\x1b2G/",
            (160, 45),
            None,
            false,
        ),
        ("the preview", "\t", (160, 45), None, false),
        ("the preview of a todo", "2\t", (120, 40), None, false),
        ("no match", "/zzzzzz\n", (160, 45), None, false),
        ("compact, tree", "l", (80, 24), None, false),
        ("compact, preview-less", "2", (65, 24), None, false),
        ("compact, filter line", "/", (80, 24), None, false),
        ("compact, the preview", "2\t", (80, 24), None, false),
        (
            "wide to compact, preview was focused",
            "2\t",
            (160, 45),
            Some((60, 24)),
            false,
        ),
        (
            "wide to compact, line was focused",
            "/sl",
            (160, 45),
            Some((60, 24)),
            false,
        ),
        (
            "compact to wide, line",
            "/",
            (80, 24),
            Some((160, 45)),
            false,
        ),
        ("list, with a history", "3/\x1b", (160, 45), None, false),
        (
            "list, with a filter to clear",
            "/hpc\n",
            (160, 45),
            None,
            false,
        ),
    ];
    let mut tried = 0;
    let mut problems: Vec<String> = vec![];
    macro_rules! check {
        ($ok:expr, $($arg:tt)*) => {
            if !$ok {
                problems.push(format!($($arg)*));
            }
        };
    }
    for (name, script, size, then, one_row) in scenes {
        let scene = Scene { script, size, then };
        let (state, ..) = scene.build();
        assert_eq!(state.view, ViewId::Items, "{name}");
        let typing = state.items.focus() == Focus::Filter;
        let shown = offered(&state);
        for binding in BINDINGS {
            let in_items = match binding.scope {
                Scope::Views(views) => views.contains(&ViewId::Items),
                Scope::Global => true,
            };
            if !in_items {
                continue;
            }
            let listed = shown
                .iter()
                .any(|(action, keys, _)| (*action, *keys) == (binding.action, binding.keys));
            for key in binding.keys.split(' ') {
                let Some(event) = press(key) else { continue };
                let named = key.len() > 1 && key != "Space";
                if binding.action == Action::Palette {
                    // The section does not list itself; `Ctrl-P` is tried by the palette tests.
                    continue;
                }
                if typing && !named {
                    // The line takes every printable character as text.
                    check!(
                        !shown.iter().any(|(_, _, shown_key)| *shown_key == key),
                        "{name}: {key} is text in the line but the section offers it"
                    );
                    continue;
                }
                let (mut fresh, ..) = scene.build();
                let before = observed(&fresh);
                let effects = effects_of(&mut fresh, event);
                let changed = observed(&fresh) != before || !effects.is_empty();
                tried += 1;
                let label = format!("{name}: {key} ({:?})", binding.action);
                if typing && matches!(key, "Enter" | "Esc") {
                    // The line's own keys: they act, and no command is offered under them.
                    check!(changed, "{label} does nothing in the line");
                    check!(
                        !shown.iter().any(|(_, _, shown_key)| *shown_key == key),
                        "{label} is offered, but in the line the key means `apply` or `done`"
                    );
                    continue;
                }
                if !listed {
                    if binding.action == Action::SyncNow {
                        // Without a remote the key is not offered and answers with a notice.
                        fresh.shared.message = None;
                        check!(observed(&fresh) == before, "{label} acts beyond a notice");
                        continue;
                    }
                    check!(!changed, "{label} is not offered but acts");
                    continue;
                }
                if changed {
                    continue;
                }
                if binding.action == Action::Back
                    && state.back.is_empty()
                    && state.items.filter().is_default()
                    && state.items.focus() == Focus::List
                {
                    // The first view of a session has no history; every view offers `back`
                    // there and it does nothing.
                    continue;
                }
                let shown_already = match binding.action {
                    Action::ViewItems => true,
                    Action::ViewTodos => {
                        *state.items.filter() == ItemFilter::preset(Preset::OpenTodos)
                    }
                    _ => false,
                };
                if shown_already && state.items.focus() == Focus::List {
                    // Every view lists the switch to itself; there it has nothing left to do.
                    continue;
                }
                // Offered and inert. Only a movement at the end of its track may be: the key
                // that goes the other way then does move.
                if !is_movement(binding.action) {
                    problems.push(format!("{label} is offered but does nothing"));
                    continue;
                }
                if state.items.focus() == Focus::Preview && preview_drawn(&state) {
                    // A short body has nothing to scroll; `the_preview_scrolls_as_far_as_it_is_drawn`
                    // checks the keys against a long one.
                    continue;
                }
                if one_row {
                    let rows =
                        state
                            .shared
                            .index
                            .items(state.items.filter(), state.shared.today(), 2000);
                    check!(rows.rows.len() == 1, "{name}: not one row");
                    continue;
                }
                let (mut other, ..) = scene.build();
                let before = observed(&other);
                let effects = effects_of(&mut other, press(opposite(binding.action)).unwrap());
                check!(
                    observed(&other) != before || !effects.is_empty(),
                    "{label} is offered but moves nothing, and neither does {}",
                    opposite(binding.action)
                );
            }
        }
        if typing {
            // While a line takes the text, the section offers only what keys with a name do
            // there and what their names say.
            let mut actions: Vec<_> = shown.iter().map(|(action, ..)| *action).collect();
            actions.sort_by_key(|action| format!("{action:?}"));
            let mut allowed = vec![
                Action::Down,
                Action::Up,
                Action::PageDown,
                Action::PageUp,
                Action::NextTab,
                Action::PrevTab,
                Action::ViewHelp,
            ];
            allowed.retain(|action| actions.contains(action));
            allowed.sort_by_key(|action| format!("{action:?}"));
            check!(
                actions == allowed,
                "{name}: offered in the line: {actions:?}"
            );
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    assert!(tried > 300, "{tried}");
}

#[test]
fn each_todo_state_shows_the_rows_of_the_old_todo_view() {
    let (mut state, store, _dir) = fixture("store-v12", 200, 50);
    let total = state.shared.index.entries().len();
    let mut blocked = 0;
    for (word, view) in [
        ("open", TodoView::Open),
        ("active", TodoView::Active),
        ("blocked", TodoView::Blocked),
        ("done", TodoView::Done),
        ("cancelled", TodoView::Cancelled),
        ("all", TodoView::All),
    ] {
        keys(
            &mut state,
            &store,
            &format!("0/kind:todo state:{word} sort:due\n"),
        );
        assert_eq!(state.items.focus(), Focus::List, "{word}");
        // The words are those of `from_words`.
        assert_eq!(
            *state.items.filter(),
            ItemFilter::from_words(&format!("kind:todo state:{word} sort:due"))
        );
        let ids = state.shared.index.todos(&TodoFilter {
            view,
            ..Default::default()
        });
        if view == TodoView::Blocked {
            blocked = ids.len();
        }
        let frame = render_to_string(&state, 200, 50);
        assert!(
            frame.contains(&format!("{} of {total}", ids.len())),
            "{word}\n{frame}"
        );
        let rows = listed(&frame, &state, 100, &ids);
        assert!(
            rows.windows(2).all(|w| w[0] < w[1]),
            "{word}: {rows:?}\n{frame}"
        );
    }
    assert!(blocked > 0, "the fixture has a blocked todo");
}

#[test]
fn the_best_sort_with_a_text_is_the_order_of_the_search() {
    let (mut state, store, _dir) = fixture("store-basic", 200, 50);
    let total = state.shared.index.entries().len();
    keys(&mut state, &store, "/slurm sort:best\n");
    let hits: Vec<_> = state
        .shared
        .index
        .search("slurm", usize::MAX)
        .iter()
        .map(|h| h.id)
        .collect();
    assert!(hits.len() > 1);
    let frame = render_to_string(&state, 200, 50);
    let rows = listed(&frame, &state, 100, &hits);
    assert!(rows.windows(2).all(|w| w[0] < w[1]), "{rows:?}\n{frame}");
    assert!(
        frame.contains(&format!("{} of {total}", hits.len())),
        "{frame}"
    );
    // With a text the `z` key reaches the best match and leaves it again.
    keys(&mut state, &store, "z");
    assert_eq!(state.items.filter().sort, ItemSort::Due);
}

#[test]
fn a_match_under_a_collapsed_branch_is_shown_with_its_ancestors() {
    let (mut state, store, _dir) = fixture("store-v12", 160, 45);
    let child = state
        .shared
        .index
        .entries()
        .into_iter()
        .find(|e| e.title.starts_with("Onboard new user: A."))
        .unwrap();
    let (child, parent) = (child.id, child.parent.unwrap());
    // The branch is folded: only the root shows without a filter.
    let frame = render_to_string(&state, 160, 45);
    assert!(
        frame.contains("Operations") && !frame.contains("A. Lovelace in"),
        "{frame}"
    );
    keys(&mut state, &store, "/Lovelace\n");
    let frame = render_to_string(&state, 160, 45);
    let rows = listed(&frame, &state, 80, &[parent, child]);
    assert_eq!(rows[0] + 1, rows[1], "{frame}");
    assert!(frame.contains("1 of 9"), "{frame}");
    // The ancestor is dimmed (it does not match), the match is not, and the match is selected.
    let styled = render_styled(&state, 160, 45);
    let line = |row: usize| -> Vec<&str> {
        styled
            .lines()
            .filter(|l| l.starts_with(&format!("{row}:")))
            .collect()
    };
    assert!(
        line(rows[0])
            .iter()
            .any(|l| l.contains("DIM") && l.contains("Operations")),
        "{:?}",
        line(rows[0])
    );
    assert!(
        !line(rows[1])
            .iter()
            .any(|l| l.contains("DIM") && l.contains("Lovelace")),
        "{:?}",
        line(rows[1])
    );
    assert_eq!(selected(&mut state, &store), child);
    // The ancestors' fold is not the user's: clearing the filter folds the branch again.
    keys(&mut state, &store, "0");
    assert!(!render_to_string(&state, 160, 45).contains("A. Lovelace in"));
    assert_eq!(selected(&mut state, &store), child);
}

fn wide_frame(state: &State, width: u16, height: u16) -> (String, String) {
    (
        render_to_string(state, width, height),
        render_styled(state, width, height),
    )
}

#[test]
fn wide_frames_with_a_filter_and_the_preview() {
    for (width, height) in [(120, 40), (160, 45), (200, 50)] {
        let (mut state, store, _dir) = fixture("store-v12", width, height);
        keys(&mut state, &store, "/kind:todo state:open sort:due\n");
        let (colour, colour_styles) = wide_frame(&state, width, height);
        assert!(
            colour.contains("Filter") && colour.contains("5 of 9"),
            "{colour}"
        );
        // The preview is named with the selected item and never has the focus by itself.
        let id = selected(&mut state, &store);
        let title = title_of(&state, &id);
        assert!(
            colour
                .lines()
                .any(|l| l.contains('╭') && l.contains(&title) && l.matches('╭').count() == 2),
            "{colour}"
        );
        assert!(
            colour
                .lines()
                .last()
                .unwrap()
                .contains("Items · kind:todo state:open sort:due")
        );
        insta::assert_snapshot!(
            format!("items_wide_{width}x{height}"),
            format!("{colour}\n\n{colour_styles}")
        );

        state.shared.theme.ascii = true;
        let (ascii, ascii_styles) = wide_frame(&state, width, height);
        assert!(ascii.is_ascii(), "{ascii}");
        assert!(!ascii_styles.contains("REVERSED"));
        insta::assert_snapshot!(format!("items_wide_{width}x{height}_ascii"), ascii);

        state.shared.theme.ascii = false;
        state.shared.theme.no_color = true;
        let (mono, mono_styles) = wide_frame(&state, width, height);
        assert_eq!(mono, colour, "NO_COLOR changes no character");
        assert!(mono_styles.lines().all(|l| l.contains(" Reset/Reset ")));
        for styles in [&colour_styles, &ascii_styles, &mono_styles] {
            assert!(!styles.contains("REVERSED"));
            assert!(
                styles
                    .lines()
                    .all(|l| l.split_whitespace().nth(1).unwrap().ends_with("/Reset"))
            );
        }
    }
}

#[test]
fn every_class_has_its_own_layout_and_the_same_selection() {
    let (mut state, store, _dir) = fixture("store-v12", 200, 50);
    keys(&mut state, &store, "2jj");
    let id = selected(&mut state, &store);
    let title = title_of(&state, &id);
    let mut panels = vec![];
    for (width, height) in [
        (200, 50),
        (160, 45),
        (120, 40),
        (119, 40),
        (80, 24),
        (40, 12),
    ] {
        resize(&mut state, &store, width, height);
        assert_eq!(selected(&mut state, &store), id);
        let frame = render_to_string(&state, width, height);
        assert!(
            width < 80 || frame.contains("kind:todo state:open sort:due"),
            "{frame}"
        );
        // A panel's corner is followed by its name; the corner of a graph's line is not.
        panels.push((width, frame.matches("╭ ").count()));
        if width >= 80 {
            assert!(frame.contains(&title[..20]), "{width}: {frame}");
        }
    }
    // A Wide and an Extra frame have a filter panel, the list and the preview.
    assert_eq!(panels[0].1, 3);
    assert_eq!(panels[1].1, 3);
    assert_eq!(panels[2].1, 3);
    // A compact frame has the list (with the filter in its first row) and, from 70 columns,
    // the preview; under 60 one panel.
    assert_eq!(panels[3].1, 2);
    assert_eq!(panels[4].1, 2);
    assert_eq!(panels[5].1, 1);
}

#[test]
fn a_resize_keeps_the_open_prompt_and_the_line() {
    let (mut state, store, _dir) = fixture("store-v12", 160, 45);
    keys(&mut state, &store, "/slurm");
    for (width, height) in [(119, 40), (200, 50), (120, 27), (40, 12), (160, 45)] {
        resize(&mut state, &store, width, height);
        assert_eq!(state.items.line(), "slurm");
        assert_eq!(state.items.focus(), Focus::Filter);
    }
    keys(&mut state, &store, "\n");
    keys(&mut state, &store, "r");
    for (width, height) in [(80, 24), (200, 50)] {
        resize(&mut state, &store, width, height);
        assert!(render_to_string(&state, width, height).contains("rename item"));
    }
}

#[test]
fn frames_at_every_size_have_no_reversed_cell_and_no_background() {
    for (width, height) in [(200, 50), (160, 45), (120, 40), (80, 24), (40, 12)] {
        for (name, script) in [
            ("default", ""),
            ("filtered", "/kind:todo state:open\n"),
            ("line", "/slurm"),
            ("preview", "2\t"),
            ("commands", ":"),
            ("rename", "2r"),
            ("no match", "/zzzzzz\n"),
        ] {
            for (ascii, no_color) in [(false, false), (true, false), (false, true)] {
                let (mut state, store, _dir) = fixture("store-v12", width, height);
                state.shared.theme.ascii = ascii;
                state.shared.theme.no_color = no_color;
                keys(&mut state, &store, script);
                let text = render_to_string(&state, width, height);
                let styles = render_styled(&state, width, height);
                let context = format!("{name} {width}x{height} ascii:{ascii} mono:{no_color}");
                assert!(!ascii || text.is_ascii(), "{context}\n{text}");
                assert!(!styles.contains("REVERSED"), "{context}");
                assert!(
                    styles.lines().all(|l| l
                        .split_whitespace()
                        .nth(1)
                        .unwrap()
                        .ends_with("/Reset")),
                    "{context}"
                );
                assert!(
                    !no_color || styles.lines().all(|l| l.contains(" Reset/Reset ")),
                    "{context}"
                );
                assert_eq!(text.lines().count(), usize::from(height), "{context}");
                assert!(
                    text.lines()
                        .all(|l| unicode_width::UnicodeWidthStr::width(l) <= usize::from(width)),
                    "{context}\n{text}"
                );
            }
        }
    }
}

#[test]
fn wide_rows_have_columns_while_the_title_keeps_its_width() {
    let (mut state, store, _dir) = fixture("store-v12", 160, 45);
    keys(&mut state, &store, "2");
    let frame = render_to_string(&state, 160, 45);
    let row = |title: &str| {
        frame
            .lines()
            .find(|l| l.contains(title) && !l.contains('╭'))
            .unwrap()
            .chars()
            .take(85)
            .collect::<String>()
    };
    let lovelace = row("A. Lovelace");
    assert!(
        lovelace.contains("▰▱▱▱▱ 1/3") && lovelace.contains("doing"),
        "{lovelace}"
    );
    assert!(lovelace.contains("#doing #hpc"), "{lovelace}");
    assert!(
        lovelace.contains(" in Ope"),
        "a flat sort names the parent: {lovelace}"
    );
    let disks = row("Order spare disks");
    assert!(
        disks.contains("blocked") && disks.contains("0/2"),
        "{disks}"
    );
    // The columns go before the title gets under 24 columns.
    resize(&mut state, &store, 120, 28);
    let narrow = render_to_string(&state, 120, 28);
    for line in narrow.lines().filter(|l| l.contains("Onboard new user")) {
        assert!(line.contains("Onboard new user: "), "{line}");
    }
    // A note shows no state word; the tree sort shows no parent.
    keys(&mut state, &store, "0");
    let tree = render_to_string(&state, 160, 45);
    resize(&mut state, &store, 160, 45);
    assert!(
        tree.lines()
            .filter(|l| l.contains("Operations") && !l.contains('╭'))
            .all(|l| !l.contains(" in ")),
        "{tree}"
    );
    let runbook = tree
        .lines()
        .find(|l| l.contains("Runbook: Slurm") && !l.contains('╭'))
        .unwrap();
    let runbook: String = runbook.chars().take(85).collect();
    assert!(
        !["todo", "doing", "blocked", "done", "cancelled", "note"]
            .iter()
            .any(|word| runbook.contains(word)),
        "a note has no state word: {runbook}"
    );
}

#[test]
fn the_status_line_names_the_filter_only_when_it_is_not_the_default() {
    let (mut state, store, _dir) = fixture("store-v12", 160, 45);
    let status = |state: &State| {
        render_to_string(state, 160, 45)
            .lines()
            .last()
            .unwrap()
            .to_owned()
    };
    assert!(status(&state).ends_with("Items"), "{}", status(&state));
    keys(&mut state, &store, "2");
    assert!(status(&state).contains("Items · kind:todo state:open sort:due"));
    keys(&mut state, &store, "0");
    assert!(status(&state).ends_with("Items"));
}

#[test]
fn the_due_column_shows_the_date_and_turns_red_when_overdue() {
    let (mut state, store, _dir) = fixture("store-basic", 160, 45);
    state.shared.theme.no_color = false;
    keys(&mut state, &store, "2");
    // The fixture's todo is due on 20 December; the tick of the test is 21 December.
    let frame = render_to_string(&state, 160, 45);
    let row = frame
        .lines()
        .find(|l| l.contains("20 Dec"))
        .unwrap_or_else(|| panic!("a due column: {frame}"));
    assert!(row.chars().count() > 20, "{row}");
    let styled = render_styled(&state, 160, 45);
    let run = styled
        .lines()
        .find(|l| l.contains("\"20 Dec\""))
        .unwrap_or_else(|| panic!("a run for the date: {styled}"));
    assert!(run.contains("Red/Reset"), "overdue: {run}");
    // On the day itself the date is not red.
    drive(
        &mut state,
        &store,
        [Msg::Tick("2026-12-20T00:00:00Z".parse().unwrap())],
    );
    let styled = render_styled(&state, 160, 45);
    let run = styled
        .lines()
        .find(|l| l.contains("\"20 Dec\""))
        .unwrap_or_else(|| panic!("a run for the date: {styled}"));
    assert!(!run.contains("Red/Reset"), "due today: {run}");
    // A list without a dated row has no column for it.
    let (mut other, other_store, _other_dir) = fixture("store-v12", 160, 45);
    keys(&mut other, &other_store, "2");
    assert!(!render_to_string(&other, 160, 45).contains(" Dec"));
}

// WP-155: the move prompt is an outline (D46) and the workflow chooser has its last entry (Q42).

const OPERATIONS: &str = "01M8RQKRF80000000000000001";
const LOVELACE_ID: &str = "01M8RQKSEG0000000000000002";
const HOPPER: &str = "01M8RQKTDR0000000000000003";

fn id(text: &str) -> noted_core::ItemId {
    text.parse().unwrap()
}

/// The rows of the open `Choice` prompt, as the view built them.
fn outline(state: &State) -> Vec<String> {
    match &state.prompt.as_ref().expect("a prompt is open").kind {
        noted_tui::widgets::prompt::PromptKind::Choice { options, .. } => options.clone(),
        other => panic!("{other:?}"),
    }
}

fn selected_row(state: &State) -> usize {
    match &state.prompt.as_ref().unwrap().kind {
        noted_tui::widgets::prompt::PromptKind::Choice { selected, .. } => *selected,
        other => panic!("{other:?}"),
    }
}

/// The text below the prompt's heading.
fn prompt_text(frame: &str) -> &str {
    let (_, below) = frame
        .split_once("new parent of")
        .expect("the prompt is drawn");
    below.split_once('\n').map_or("", |(_, rows)| rows)
}

fn select_by_keys(state: &mut State, store: &Store, wanted: noted_core::ItemId) {
    keys(state, store, "g");
    for _ in 0..60 {
        if selected(state, store) == wanted {
            return;
        }
        keys(state, store, "j");
    }
    panic!("{wanted} was not reached");
}

/// Asks for the new parent of Hopper, a child of the first root.
fn ask_to_move_hopper(state: &mut State, store: &Store) {
    keys(state, store, "l");
    select_by_keys(state, store, id(HOPPER));
    keys(state, store, "m");
}

fn reload(state: &mut State, store: &Store) {
    drive(
        state,
        store,
        [Msg::Reloaded(Box::new(
            noted_tui::app::snapshot(store).unwrap(),
        ))],
    );
}

#[test]
fn the_move_outline_lists_the_whole_tree_without_the_item_and_its_subtree() {
    let (mut state, store, _dir) = fixture("store-v12", 160, 45);
    ask_to_move_hopper(&mut state, &store);
    let rows = [
        "Top level",
        "Operations (now)",
        "  Onboard new user: A. Lovelace",
        "  Rebuild the login node",
        "Order spare disks",
        "Renew the TLS certificate",
        "Retire the old scratch file system",
        "Order a replacement PSU",
        "Runbook: Slurm",
    ];
    assert_eq!(outline(&state), rows);
    assert_eq!(selected_row(&state), 1, "the current parent is selected");
    for (width, height) in [(160, 45), (120, 40), (80, 24)] {
        resize(&mut state, &store, width, height);
        let frame = render_to_string(&state, width, height);
        let text = prompt_text(&frame);
        for row in rows {
            assert!(text.contains(row), "{width}x{height}: {row}\n{frame}");
        }
        assert!(
            !text.contains("G. Hopper"),
            "the item itself is not offered"
        );
        assert!(frame.contains("new parent of “Onboard new user: G. Hopper”"));
        assert!(
            frame
                .lines()
                .all(|l| unicode_width::UnicodeWidthStr::width(l) <= usize::from(width))
        );
    }
    // A root item: "Top level" is where it is now, and its subtree is not listed.
    keys(&mut state, &store, "\x1b");
    select_by_keys(&mut state, &store, id(OPERATIONS));
    keys(&mut state, &store, "m");
    let rows = outline(&state);
    assert_eq!(rows[0], "Top level (now)");
    assert_eq!(selected_row(&state), 0);
    assert_eq!(rows.len(), 6, "{rows:?}");
    assert!(
        rows.iter()
            .all(|r| !r.contains("Onboard") && !r.starts_with(' '))
    );
}

#[test]
fn the_outline_frames_of_store_v12_are_the_snapshots() {
    for (width, height) in [(160, 45), (120, 40)] {
        let (mut state, store, _dir) = fixture("store-v12", width, height);
        ask_to_move_hopper(&mut state, &store);
        insta::assert_snapshot!(
            format!("move_outline_{width}x{height}"),
            render_to_string(&state, width, height)
        );
    }
}

/// A copy of `store-v12` with a branch nine levels deep, titles of 120 columns, two items that
/// share a title and one more item, "Mover", at the third level of the branch.
struct Deep {
    state: State,
    store: Store,
    _dir: tempfile::TempDir,
    chain: Vec<noted_core::ItemId>,
    mover: noted_core::ItemId,
    twins: [noted_core::ItemId; 2],
}

fn long_title(level: usize) -> String {
    format!("Level {level}: {}", "a very long title ".repeat(7))[..120].to_owned()
}

fn deep() -> Deep {
    let (mut state, store, dir) = fixture("store-v12", 160, 45);
    let create = |state: &State, title: String, place| {
        noted_core::ops::create_item(
            &store,
            &state.shared.index,
            noted_core::ops::NewItem {
                kind: Kind::Note,
                title,
                place,
                ..Default::default()
            },
            "fixture",
        )
        .unwrap()
        .0
    };
    let mut chain: Vec<noted_core::ItemId> = vec![];
    for level in 0..9 {
        let place = match chain.last() {
            Some(parent) => noted_core::ops::Placement::Last(Some(*parent)),
            None => noted_core::ops::Placement::Last(None),
        };
        let made = create(&state, long_title(level), place);
        chain.push(made);
        reload(&mut state, &store);
    }
    let mover = create(
        &state,
        "Mover".into(),
        noted_core::ops::Placement::Last(Some(chain[3])),
    );
    reload(&mut state, &store);
    let first = create(
        &state,
        "Twin".into(),
        noted_core::ops::Placement::Last(None),
    );
    reload(&mut state, &store);
    let second = create(
        &state,
        "Twin".into(),
        noted_core::ops::Placement::Last(Some(chain[1])),
    );
    reload(&mut state, &store);
    Deep {
        state,
        store,
        _dir: dir,
        chain,
        mover,
        twins: [first, second],
    }
}

/// Opens the branch down to `Mover` in the list and asks for its new parent.
fn open_outline(deep: &mut Deep) {
    for id in deep.chain.iter().take(4) {
        select_by_keys(&mut deep.state, &deep.store, *id);
        keys(&mut deep.state, &deep.store, "l");
    }
    select_by_keys(&mut deep.state, &deep.store, deep.mover);
    keys(&mut deep.state, &deep.store, "m");
}

#[test]
fn a_deep_branch_with_long_titles_keeps_its_place_and_cuts_every_title() {
    let mut deep = deep();
    open_outline(&mut deep);
    let rows = outline(&deep.state);
    let first = rows
        .iter()
        .position(|r| r.starts_with("Level 0:"))
        .expect("level 0 is listed");
    for level in 0..9usize {
        let row = &rows[first + level];
        let indent = row.len() - row.trim_start().len();
        assert_eq!(indent, (level * 2).min(12), "{row:?}");
        let title = row.trim_start();
        assert!(title.starts_with(&format!("Level {level}:")), "{row:?}");
        // Sixty columns for the title, then the marks.
        let shown = title.split("  in ").next().unwrap();
        let shown = shown.strip_suffix(" (now)").unwrap_or(shown);
        assert!(
            unicode_width::UnicodeWidthStr::width(shown) <= 60,
            "{row:?}"
        );
        assert!(shown.ends_with('…'), "{row:?}");
        if level < 7 {
            assert!(!row.contains("  in "), "{row:?}");
        } else {
            let parent = long_title(level - 1);
            let cut: String = parent.chars().take(23).collect();
            assert!(row.ends_with(&format!("  in {cut}…")), "{row:?}");
        }
    }
    // `Mover` is at the third level of the branch, and it is not offered to itself.
    assert!(rows.iter().all(|r| !r.contains("Mover")));
    // The current parent is the selected row, and it carries "(now)".
    let selected = selected_row(&deep.state);
    assert!(rows[selected].contains("Level 3:") && rows[selected].ends_with(" (now)"));
    assert_eq!(selected, first + 3);
    // Two rows share a title: both, and only both, carry an id of six characters.
    let twins: Vec<&String> = rows
        .iter()
        .filter(|r| r.trim_start().starts_with("Twin"))
        .collect();
    assert_eq!(twins.len(), 2, "{rows:?}");
    // The list order is the tree's: the twin below the branch comes before the one at the top.
    for (row, id) in twins.iter().zip([deep.twins[1], deep.twins[0]]) {
        let tail: String = id
            .to_string()
            .chars()
            .rev()
            .take(6)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        assert!(row.ends_with(&format!(" ({tail})")), "{row:?}");
    }
    let ids = rows
        .iter()
        .filter(|r| r.ends_with(')') && !r.ends_with("(now)"))
        .count();
    assert_eq!(ids, 2, "{rows:?}");
    // The frame holds the same rows at 160×45 and 120×40, cut by the panel, never wrapped.
    for (width, height) in [(160, 45), (120, 40)] {
        resize(&mut deep.state, &deep.store, width, height);
        let frame = render_to_string(&deep.state, width, height);
        assert_eq!(frame.lines().count(), usize::from(height));
        assert!(
            frame
                .lines()
                .all(|l| unicode_width::UnicodeWidthStr::width(l) <= usize::from(width))
        );
        assert!(frame.contains("  Level 6: a very long title"), "{frame}");
    }
}

#[test]
fn typing_filters_the_row_as_drawn_and_a_parents_name_lists_its_deep_children() {
    let mut deep = deep();
    open_outline(&mut deep);
    // Level 8 is drawn "… in Level 7: a very long titl…": the parent's name finds it.
    paste(&mut deep.state, &deep.store, "IN LEVEL 7: A VERY");
    let frame = render_to_string(&deep.state, 160, 45);
    let text = prompt_text(&frame);
    assert!(text.contains("Level 8:"), "{frame}");
    assert!(
        !text.contains("Level 7: a very long title a very"),
        "Level 7's own row does not match: {frame}"
    );
    assert!(
        !text.contains("Level 6:"),
        "an ancestor that does not match is not shown"
    );
    // Typing a parent's own name lists it and the deep child, each at its own indent.
    keys(&mut deep.state, &deep.store, "\x1b");
    open_outline(&mut deep);
    paste(&mut deep.state, &deep.store, "level 7: a very");
    let frame = render_to_string(&deep.state, 160, 45);
    let text = prompt_text(&frame);
    assert!(
        text.contains("            Level 7:") && text.contains("            Level 8:"),
        "{frame}"
    );
    let starts = |title: &str| {
        text.lines()
            .map(|l| l.trim_start_matches([' ', '│', '›']))
            .any(|l| l.starts_with(title))
    };
    assert!(!starts("Level 5:") && !starts("Level 6:"), "{frame}");
    assert!(!text.contains("no matches"));
}

#[test]
fn the_filter_keeps_the_indent_and_drops_an_ancestor_that_does_not_match() {
    let (mut state, store, _dir) = fixture("store-v12", 160, 45);
    ask_to_move_hopper(&mut state, &store);
    paste(&mut state, &store, "LOVELACE");
    let frame = render_to_string(&state, 160, 45);
    let text = prompt_text(&frame);
    assert!(text.contains("  Onboard new user: A. Lovelace"), "{frame}");
    assert!(
        !text.contains("Operations (now)") && !text.contains("Top level"),
        "{frame}"
    );
    // Enter answers the row that is shown, not the first row of the list.
    let effects = effects_of(
        &mut state,
        KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
    );
    let [Effect::Op { request, .. }] = effects.as_slice() else {
        panic!("{effects:?}")
    };
    let noted_tui::app::OpRequest::Move { to, id: moved, .. } = request.as_ref() else {
        panic!("{request:?}")
    };
    assert_eq!(
        (*moved, *to),
        (
            id(HOPPER),
            noted_core::ops::Placement::Last(Some(id(LOVELACE_ID)))
        )
    );
    // A filter that matches nothing answers nothing.
    keys(&mut state, &store, "m");
    paste(&mut state, &store, "zzzz");
    assert!(
        effects_of(
            &mut state,
            KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)
        )
        .is_empty()
    );
    assert!(state.prompt.is_some());
}

#[test]
fn enter_sends_the_move_with_the_index_and_the_hash_as_drawn() {
    use noted_tui::app::{ObservedIndex, OpRequest};
    let (mut state, store, _dir) = fixture("store-v12", 160, 45);
    keys(&mut state, &store, "l");
    select_by_keys(&mut state, &store, id(HOPPER));
    let drawn = state.shared.index.clone();
    let hash = drawn.get(&id(HOPPER)).unwrap().hash;
    keys(&mut state, &store, "m");
    // The item changes while the prompt is open: the request still carries what was drawn.
    noted_core::ops::update_item(
        &store,
        &id(HOPPER),
        noted_core::ops::ItemPatch {
            title: Some("Changed meanwhile".into()),
            ..Default::default()
        },
        noted_core::Expect::Hash(hash),
        "fixture",
    )
    .unwrap();
    reload(&mut state, &store);
    assert!(state.prompt.is_some());
    paste(&mut state, &store, "Runbook");
    let effects = effects_of(
        &mut state,
        KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
    );
    let [Effect::Op { request, owner }] = effects.as_slice() else {
        panic!("{effects:?}")
    };
    let runbook = state
        .shared
        .index
        .entries()
        .into_iter()
        .find(|e| e.title == "Runbook: Slurm")
        .unwrap()
        .id;
    assert_eq!(*owner, ViewId::Items);
    assert_eq!(
        **request,
        OpRequest::Move {
            observed: ObservedIndex(drawn),
            id: id(HOPPER),
            to: noted_core::ops::Placement::Last(Some(runbook)),
            expect: noted_core::Expect::Hash(hash),
        }
    );
    // The op refuses the stale version and writes nothing.
    let before = store.list().unwrap();
    let reply = noted_tui::app::perform(&store, "test", &effects[0]).unwrap();
    assert!(matches!(&reply, Msg::OpDone(done) if done.result.is_err()));
    assert_eq!(store.list().unwrap(), before);
}

#[test]
fn j_and_k_still_reorder_and_top_level_moves_to_the_root() {
    use noted_tui::app::OpRequest;
    let (mut state, store, _dir) = fixture("store-v12", 160, 45);
    ask_to_move_hopper(&mut state, &store);
    keys(&mut state, &store, "\x1b");
    let effects = effects_of(&mut state, plain('K'));
    assert!(matches!(
        effects.as_slice(),
        [Effect::Op { request, .. }] if matches!(request.as_ref(), OpRequest::Move { to: noted_core::ops::Placement::Before(_), .. })
    ));
    keys(&mut state, &store, "m");
    let effects = effects_of(&mut state, KeyEvent::new(KeyCode::Home, KeyModifiers::NONE));
    assert!(effects.is_empty());
    let effects = effects_of(
        &mut state,
        KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
    );
    assert!(matches!(
        effects.as_slice(),
        [Effect::Op { request, .. }] if matches!(request.as_ref(), OpRequest::Move { to: noted_core::ops::Placement::Last(None), .. })
    ));
}

#[test]
fn the_outline_has_no_colour_the_theme_does_not_give_and_no_unicode_in_ascii() {
    for (width, height) in [(160, 45), (120, 40), (80, 24)] {
        for (ascii, no_color) in [(false, false), (true, false), (false, true)] {
            let (mut state, store, _dir) = fixture("store-v12", width, height);
            state.shared.theme.ascii = ascii;
            state.shared.theme.no_color = no_color;
            ask_to_move_hopper(&mut state, &store);
            let text = render_to_string(&state, width, height);
            let styles = render_styled(&state, width, height);
            let context = format!("{width}x{height} ascii:{ascii} mono:{no_color}");
            assert!(!ascii || text.is_ascii(), "{context}\n{text}");
            assert!(
                prompt_text(&text).contains("  Rebuild the login node"),
                "{context}\n{text}"
            );
            assert!(!styles.contains("REVERSED"), "{context}");
            assert!(
                styles
                    .lines()
                    .all(|l| l.split_whitespace().nth(1).unwrap().ends_with("/Reset")),
                "{context}: a cell has a background"
            );
            assert!(
                !no_color || styles.lines().all(|l| l.contains(" Reset/Reset ")),
                "{context}"
            );
        }
    }
}

#[test]
fn at_80_by_24_every_row_is_reachable_narrower() {
    let mut deep = deep();
    open_outline(&mut deep);
    resize(&mut deep.state, &deep.store, 80, 24);
    let rows = outline(&deep.state);
    let mut seen = std::collections::BTreeSet::new();
    effects_of(
        &mut deep.state,
        KeyEvent::new(KeyCode::Home, KeyModifiers::NONE),
    );
    for _ in 0..rows.len() {
        let frame = render_to_string(&deep.state, 80, 24);
        assert!(
            frame
                .lines()
                .all(|l| unicode_width::UnicodeWidthStr::width(l) <= 80)
        );
        let row = prompt_text(&frame)
            .lines()
            .find(|l| l.contains('›'))
            .unwrap_or_else(|| panic!("{frame}"));
        seen.insert(row.to_owned());
        keys(&mut deep.state, &deep.store, "j");
    }
    assert_eq!(seen.len(), rows.len(), "{seen:?}");
    assert!(seen.iter().any(|row| row.contains("Level 8:")), "{seen:?}");
}

#[test]
fn the_workflow_chooser_lists_none_my_own_stages_last_and_sends_own_stages() {
    use noted_tui::app::OpRequest;
    let (mut state, store, _dir) = fixture("store-v12", 160, 45);
    keys(&mut state, &store, "t");
    let slugs = ["onboarding", "simple"];
    let mut expected: Vec<String> = slugs.iter().map(ToString::to_string).collect();
    expected.push("None, my own stages".into());
    assert_eq!(outline(&state), expected);
    keys(&mut state, &store, "jj\n");
    assert!(state.prompt.as_ref().is_some_and(|p| p.tag == "create"));
    paste(&mut state, &store, "Plan the move");
    let effects = effects_of(
        &mut state,
        KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
    );
    let [Effect::Op { request, .. }] = effects.as_slice() else {
        panic!("{effects:?}")
    };
    let OpRequest::Create(_, new) = request.as_ref() else {
        panic!("{request:?}")
    };
    assert_eq!(new.kind, Kind::Todo);
    assert_eq!(new.title, "Plan the move");
    assert!(new.own_stages);
    assert_eq!(new.workflow, None);
    // The op writes a todo with no workflow and the one stage "Done".
    let reply = noted_tui::app::perform(&store, "test", &effects[0]).unwrap();
    assert!(
        matches!(&reply, Msg::OpDone(done) if done.result.is_ok()),
        "{reply:?}"
    );
    reload(&mut state, &store);
    let made = state
        .shared
        .index
        .entries()
        .into_iter()
        .find(|e| e.title == "Plan the move")
        .unwrap()
        .id;
    let todo = noted_core::ops::load_item(&store, &made)
        .unwrap()
        .0
        .todo
        .unwrap();
    assert_eq!(todo.workflow, None);
    assert_eq!(todo.stages.len(), 1);
    assert_eq!(todo.stages[0].name, "Done");
    // A named workflow sends `workflow` and no `own_stages`, as before.
    keys(&mut state, &store, "t");
    keys(&mut state, &store, "\n");
    paste(&mut state, &store, "Plan the next one");
    let effects = effects_of(
        &mut state,
        KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
    );
    let [Effect::Op { request, .. }] = effects.as_slice() else {
        panic!("{effects:?}")
    };
    let OpRequest::Create(_, new) = request.as_ref() else {
        panic!("{request:?}")
    };
    assert!(!new.own_stages && new.workflow.is_some());
    // The chooser is the same in the child form and filters like any prompt.
    keys(&mut state, &store, "T");
    paste(&mut state, &store, "own");
    assert_eq!(selected_row(&state), 0);
    let frame = render_to_string(&state, 160, 45);
    assert!(frame.contains("None, my own stages") && !frame.contains("onboarding\n"));
}

#[test]
fn enter_on_the_current_parent_sends_nothing_and_writes_nothing() {
    let (mut state, store, _dir) = fixture("store-v12", 160, 45);
    ask_to_move_hopper(&mut state, &store);
    assert_eq!(outline(&state)[selected_row(&state)], "Operations (now)");
    let operations = id(OPERATIONS);
    let siblings = state.shared.index.children(&operations).to_vec();
    let before = store.list().unwrap();
    let seq = store.head_seq();
    let effects = effects_of(
        &mut state,
        KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
    );
    assert!(effects.is_empty(), "{effects:?}");
    assert!(state.prompt.is_none(), "the prompt closes");
    let message = state.shared.message.as_ref().expect("a message says why");
    assert_eq!(message.text, "already under Operations");
    assert!(!message.error, "information, not an error");
    // Whatever would have been performed, the files and the order are what they were.
    reload(&mut state, &store);
    assert_eq!(store.list().unwrap(), before);
    assert_eq!(store.head_seq(), seq);
    assert_eq!(state.shared.index.children(&operations), siblings);
    // Another row still sends the request.
    ask_to_move_hopper(&mut state, &store);
    keys(&mut state, &store, "Top level");
    let effects = effects_of(
        &mut state,
        KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
    );
    assert!(
        matches!(effects.as_slice(), [Effect::Op { .. }]),
        "{effects:?}"
    );
}

#[test]
fn enter_on_top_level_now_sends_nothing_for_a_root_item() {
    let (mut state, store, _dir) = fixture("store-v12", 160, 45);
    select_by_keys(&mut state, &store, id(OPERATIONS));
    keys(&mut state, &store, "m");
    assert_eq!(outline(&state)[selected_row(&state)], "Top level (now)");
    let roots = state.shared.index.roots().to_vec();
    let before = store.list().unwrap();
    let effects = effects_of(
        &mut state,
        KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
    );
    assert!(effects.is_empty(), "{effects:?}");
    assert!(state.prompt.is_none());
    let message = state.shared.message.as_ref().unwrap();
    assert_eq!(message.text, "already at the top level");
    assert!(!message.error);
    reload(&mut state, &store);
    assert_eq!(store.list().unwrap(), before);
    assert_eq!(state.shared.index.roots(), roots);
}
