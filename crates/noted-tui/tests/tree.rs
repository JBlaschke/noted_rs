mod common;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use noted_core::{
    DocPath, Expect, ItemId, Store,
    ops::{self, DeleteMode, ItemPatch, Placement},
};
use noted_tui::{
    Effect, Msg, State, ViewId,
    app::{drive, render_to_string, snapshot},
};

fn keys(state: &mut State, store: &Store, script: &str) -> Vec<Effect> {
    drive(
        state,
        store,
        script.chars().map(|c| {
            Msg::Key(KeyEvent::new(
                match c {
                    '\n' => KeyCode::Enter,
                    '\x1b' => KeyCode::Esc,
                    _ => KeyCode::Char(c),
                },
                KeyModifiers::NONE,
            ))
        }),
    )
}
fn reload(state: &mut State, store: &Store) {
    drive(
        state,
        store,
        [Msg::Reloaded(Box::new(snapshot(store).unwrap()))],
    );
}
fn selected(state: &mut State, store: &Store) -> ItemId {
    let effects = keys(state, store, "y");
    let [Effect::Copy(link)] = effects.as_slice() else {
        panic!("missing copied link")
    };
    link.strip_prefix("noted:").unwrap().parse().unwrap()
}

#[test]
fn preview_and_narrow_tree() {
    let (mut state, store, _dir) = common::fixture("store-basic");
    keys(&mut state, &store, "ljlj");
    let wide = render_to_string(&state, 100, 30);
    assert!(wide.contains("Provision Slurm account"));
    insta::assert_snapshot!("tree_wide", wide);
    state.shared.theme.ascii = true;
    let narrow = render_to_string(&state, 50, 20);
    assert!(!narrow.contains("Provision Slurm account"));
    insta::assert_snapshot!("tree_narrow", narrow);
    assert!(render_to_string(&state, 70, 20).contains("Provision Slurm account"));
    assert!(!render_to_string(&state, 69, 20).contains("Provision Slurm account"));
}

#[test]
fn rename_staged_todo_offline() {
    let (mut state, store, _dir) = common::fixture("store-basic");
    keys(&mut state, &store, "ljlj");
    let id = selected(&mut state, &store);
    let (before, _) = ops::load_item(&store, &id).unwrap();
    let seq = store.head_seq();
    keys(&mut state, &store, "r revised\n");
    let (after, hash) = ops::load_item(&store, &id).unwrap();
    assert_eq!(after.title, format!("{} revised", before.title));
    assert_eq!(after.todo, before.todo);
    assert_eq!(after.todo.unwrap().stages.len(), 4);
    let changes = store.changes_since(seq, 10).unwrap().changes;
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].path, DocPath::item(&id));
    assert_eq!(changes[0].actor, state.shared.actor);
    assert_eq!(changes[0].hash, Some(hash));
    assert_eq!(keys(&mut state, &store, "E"), [Effect::Edit(id, hash)]);
    assert!(matches!(
        keys(&mut state, &store, "o\n").as_slice(),
        [Effect::Job(noted_tui::worker::Job::OpenBlob { .. })]
    ));
    keys(&mut state, &store, " ");
    assert_eq!(
        ops::load_item(&store, &id)
            .unwrap()
            .0
            .todo
            .unwrap()
            .progress()
            .done,
        2
    );
    keys(&mut state, &store, "\n");
    assert_eq!(state.view, ViewId::Item);
}

#[test]
fn create_move_reorder_delete() {
    let (mut state, store, _dir) = common::fixture("store-basic");
    let root = selected(&mut state, &store);
    let seq = store.head_seq();
    keys(&mut state, &store, "d\n");
    assert!(state.prompt.is_none());
    assert_eq!(store.head_seq(), seq);
    assert!(!state.shared.index.children(&root).is_empty());
    keys(&mut state, &store, "aSibling\n");
    let sibling = selected(&mut state, &store);
    assert_eq!(state.shared.index.roots()[1], sibling);
    keys(&mut state, &store, "K");
    assert_eq!(state.shared.index.roots()[0], sibling);
    keys(&mut state, &store, "J");
    assert_eq!(state.shared.index.roots()[1], sibling);
    keys(&mut state, &store, "AChild\n");
    let child = selected(&mut state, &store);
    assert_eq!(state.shared.index.children(&sibling), [child]);
    keys(&mut state, &store, "tk\nTask\n");
    let task = selected(&mut state, &store);
    assert_eq!(state.shared.index.children(&sibling), [child, task]);
    let todo = ops::load_item(&store, &task).unwrap().0.todo.unwrap();
    assert_eq!(todo.workflow.as_deref(), Some("new-user-account"));
    assert_eq!(todo.stages.len(), 4);
    keys(&mut state, &store, "mTop level\n");
    assert_eq!(state.shared.index.roots().last(), Some(&task));
    keys(&mut state, &store, "dn");
    assert!(state.shared.index.get(&task).is_some());
    keys(&mut state, &store, "dy");
    assert!(state.shared.index.get(&task).is_none());
    assert!(state.shared.index.get(&root).is_some());
}

#[test]
fn stable_selection_and_tied_siblings() {
    let (mut state, store, _dir) = common::fixture("store-basic");
    keys(&mut state, &store, "jlj");
    let policy = selected(&mut state, &store);
    let index = state.shared.index.clone();
    let entry = index.get(&policy).unwrap();
    assert_eq!(entry.title, "Slurm account policy");
    let other = index.children(&entry.parent.unwrap())[1];
    assert_eq!(entry.position, index.get(&other).unwrap().position);
    ops::move_item(
        &store,
        &index,
        &policy,
        Placement::After(other),
        Expect::Hash(entry.hash),
        "external",
    )
    .unwrap();
    reload(&mut state, &store);
    assert_eq!(selected(&mut state, &store), policy);
    keys(&mut state, &store, "h");
    assert_eq!(selected(&mut state, &store), entry.parent.unwrap());
    keys(&mut state, &store, "hGg");
    assert_eq!(selected(&mut state, &store), index.roots()[0]);
}

#[test]
fn damaged_tree_lists_lost_roots_and_their_children() {
    let (mut state, store, _dir) = common::fixture("store-damaged");
    keys(&mut state, &store, "jl");
    let frame = render_to_string(&state, 69, 20);
    assert!(frame.contains("Lost and found"));
    assert!(frame.contains("Child of the orphan"));
    assert_eq!(frame.matches("Cycle, first half").count(), 1);
}

#[test]
fn deleted_anchor_during_chained_workflow_choice() {
    let (mut state, store, _dir) = common::fixture("store-basic");
    keys(&mut state, &store, "Gt");
    let index = state.shared.index.clone();
    let anchor = *index.roots().last().unwrap();
    ops::delete_item(&store, &index, &anchor, DeleteMode::Subtree, "external").unwrap();
    reload(&mut state, &store);
    let seq = store.head_seq();
    keys(&mut state, &store, "\nStale\n");
    assert_eq!(store.head_seq(), seq);
    assert!(state.shared.message.unwrap().error);
}

#[test]
fn empty_store_accepts_first_root() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::init(dir.path(), "empty").unwrap();
    let mut state = State::new(snapshot(&store).unwrap(), &Default::default(), false);
    keys(&mut state, &store, "jhlGKg");
    assert!(render_to_string(&state, 50, 20).contains("No items yet"));
    keys(&mut state, &store, "AFirst\n");
    let id = selected(&mut state, &store);
    assert_eq!(state.shared.index.roots(), [id]);
    assert_eq!(ops::load_item(&store, &id).unwrap().0.title, "First");
}

#[test]
fn cancelled_progress_and_contributing_descendants() {
    let (mut state, store, _dir) = common::fixture("store-basic");
    let index = &state.shared.index;
    let cancelled = index.resolve("01M8XTP8BS").unwrap();
    let hopper = index.resolve("01M9DEGG4Q").unwrap();
    ops::move_item(
        &store,
        index,
        &hopper,
        Placement::Last(Some(cancelled)),
        Expect::Hash(index.get(&hopper).unwrap().hash),
        "external",
    )
    .unwrap();
    reload(&mut state, &store);
    keys(&mut state, &store, "ljjl");
    for ascii in [true, false] {
        state.shared.theme.ascii = ascii;
        let frame = render_to_string(&state, 69, 20);
        let line = frame
            .lines()
            .find(|l| l.contains("replacement PSU"))
            .unwrap();
        assert!(line.contains("0/1 tree"));
        assert!(line.contains("2/4"));
        assert!(line.contains(if ascii { "....." } else { "▱▱▱▱▱" }));
        assert!(line.contains(if ascii { "[-]" } else { "⊖" }));
    }
}

#[test]
fn stale_rename_move_and_subtree_delete() {
    for (start, finish) in [("r", " mine\n"), ("m", "Reading list\n"), ("d", "y")] {
        let (mut state, store, _dir) = common::fixture("store-basic");
        let root = selected(&mut state, &store);
        keys(&mut state, &store, start);
        let target = if start == "d" {
            state.shared.index.children(&root)[0]
        } else {
            root
        };
        let entry = state.shared.index.get(&target).unwrap();
        ops::update_item(
            &store,
            &target,
            ItemPatch {
                title: Some("external edit".into()),
                ..Default::default()
            },
            Expect::Hash(entry.hash),
            "external",
        )
        .unwrap();
        reload(&mut state, &store);
        let seq = store.head_seq();
        keys(&mut state, &store, finish);
        assert_eq!(store.head_seq(), seq, "{start}");
        assert!(state.shared.message.unwrap().error);
        assert_eq!(
            ops::load_item(&store, &target).unwrap().0.title,
            "external edit"
        );
    }
}

#[test]
fn view_frames_at_both_sizes_and_without_colour() {
    use noted_tui::app::render_styled;
    let (base, store, _dir) = common::fixture("store-basic");
    let empty_dir = tempfile::tempdir().unwrap();
    let empty_store = Store::init(empty_dir.path(), "Empty").unwrap();
    for (name, script) in [
        ("tree", "ljlj"),
        ("todos", "2"),
        ("item", "lj\n"),
        ("search", "/slurm"),
        ("help", "?"),
        ("sync", "S"),
    ] {
        for (mode, width, height) in [
            ("wide", 100, 30),
            ("narrow", 50, 20),
            ("ascii", 100, 30),
            ("mono", 100, 30),
            ("ascii_narrow", 50, 20),
            ("mono_narrow", 50, 20),
            ("empty", 50, 20),
        ] {
            if mode.ends_with("_narrow") && !matches!(name, "tree" | "todos" | "item") {
                continue;
            }
            let (mut state, store) = if mode == "empty" {
                (
                    State::new(snapshot(&empty_store).unwrap(), &Default::default(), false),
                    &empty_store,
                )
            } else {
                (base.clone(), &store)
            };
            state.shared.theme.ascii = mode.starts_with("ascii");
            state.shared.theme.no_color = mode.starts_with("mono");
            drive(
                &mut state,
                store,
                [
                    Msg::Resize { width, height },
                    Msg::Tick("2026-12-21T00:00:00Z".parse().unwrap()),
                ],
            );
            if mode == "empty" && name == "item" {
                drive(&mut state, store, [Msg::Go(ViewId::Item)]);
            } else {
                keys(&mut state, store, script);
            }
            if name == "sync" && mode != "empty" {
                let mut status = noted_sync::status(store).unwrap();
                status.remote = Some("https://notes.example".into());
                status.pending = vec![DocPath::config()];
                status.last_sync = Some(jiff::Timestamp::UNIX_EPOCH);
                drive(&mut state, store, [Msg::SyncStatus(Box::new(Ok(status)))]);
            }
            let text = render_to_string(&state, width, height);
            let styles = render_styled(&state, width, height);
            assert!(!mode.starts_with("ascii") || text.is_ascii(), "{text}");
            assert!(
                text.lines()
                    .all(|l| unicode_width::UnicodeWidthStr::width(l) <= usize::from(width))
            );
            assert!(!styles.contains("REVERSED"));
            assert!(
                !mode.starts_with("mono") || styles.lines().all(|l| l.contains(" Reset/Reset "))
            );
            insta::assert_snapshot!(format!("view_{name}_{mode}"), format!("{text}\n\n{styles}"));
        }
    }
}

#[test]
fn tree_progress_forms_a_column() {
    let (mut state, store, _dir) = common::fixture("store-basic");
    keys(&mut state, &store, "ljlj");
    state.shared.theme.ascii = true;
    let frame = render_to_string(&state, 100, 30);
    let columns: Vec<_> = frame
        .lines()
        .filter_map(|line| {
            let tree = line.split('|').nth(1)?;
            tree.as_bytes()
                .windows(5)
                .position(|w| w.iter().all(|b| matches!(b, b'#' | b'.')))
        })
        .collect();
    assert!(
        columns.len() >= 5 && columns.windows(2).all(|p| p[0] == p[1]),
        "{frame}"
    );
}

#[test]
fn one_glyph_per_board_state_and_note() {
    use noted_core::StageStatus;
    let (mut state, _, _dir) = common::fixture("store-basic");
    let theme = &mut state.shared.theme;
    for (ascii, note) in [(false, "•"), (true, "*")] {
        theme.ascii = ascii;
        for (prefix, stage, unicode, fallback) in [
            ("01M9FFQX", StageStatus::NotStarted, "○", "[ ]"),
            ("01M9SY6D", StageStatus::InProgress, "◐", "[~]"),
            ("01M9DEGG", StageStatus::Blocked, "⊘", "[!]"),
            ("01M7Q2QA", StageStatus::Done, "●", "[x]"),
            ("01M8XTP8", StageStatus::Skipped, "⊖", "[-]"),
        ] {
            let id = state.shared.index.resolve(prefix).unwrap();
            let glyph = theme.glyph(state.shared.index.get(&id).unwrap());
            assert_eq!(glyph.content, if ascii { fallback } else { unicode });
            assert_eq!(glyph.style, theme.status(stage));
        }
        assert_eq!(theme.kind(noted_core::Kind::Note), note);
        assert_eq!(theme.kind(noted_core::Kind::Todo), "");
    }
}
