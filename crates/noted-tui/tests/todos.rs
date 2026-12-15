mod common;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use noted_core::{
    Expect, ItemId, StageStatus, Store, TodoState,
    ops::{self, ItemPatch},
};
use noted_tui::{
    Effect, Msg, State, ViewId,
    app::{drive, render_to_string, snapshot},
};
use unicode_width::UnicodeWidthStr;

fn keys(s: &mut State, store: &Store, script: &str) -> Vec<Effect> {
    drive(
        s,
        store,
        script.chars().map(|c| {
            Msg::Key(KeyEvent::new(
                match c {
                    '\t' => KeyCode::Tab,
                    '\n' => KeyCode::Enter,
                    '\x1b' => KeyCode::Esc,
                    _ => KeyCode::Char(c),
                },
                KeyModifiers::NONE,
            ))
        }),
    )
}
fn selected(s: &mut State, store: &Store) -> ItemId {
    let effects = keys(s, store, "y");
    let [Effect::Copy(link)] = effects.as_slice() else {
        panic!("missing link")
    };
    link.strip_prefix("noted:").unwrap().parse().unwrap()
}
fn reload(s: &mut State, store: &Store) {
    drive(
        s,
        store,
        [Msg::Reloaded(Box::new(snapshot(store).unwrap()))],
    );
}

#[test]
fn five_tabs_and_sorts() {
    let (mut s, store, _dir) = common::fixture("store-basic");
    keys(&mut s, &store, "2");
    for tab in ["open", "done", "all", "active", "blocked"] {
        insta::assert_snapshot!(format!("todos_{tab}"), render_to_string(&s, 112, 12));
        keys(&mut s, &store, "\t");
    }
    for sort in ["updated", "tree", "due"] {
        keys(&mut s, &store, "z");
        assert!(render_to_string(&s, 80, 12).contains(&format!("sort: {sort}")));
    }
}

#[test]
fn tick_last_and_manage_filtered_row() {
    let (mut s, store, _dir) = common::fixture("store-basic");
    keys(&mut s, &store, "2#reading\n");
    let id = selected(&mut s, &store);
    keys(&mut s, &store, "r revised\nsj\n");
    let (item, hash) = ops::load_item(&store, &id).unwrap();
    assert!(item.title.ends_with(" revised"));
    assert_eq!(
        item.todo.unwrap().next_stage().unwrap().status,
        StageStatus::InProgress
    );
    assert_eq!(keys(&mut s, &store, "e"), [Effect::Edit(id, hash)]);
    keys(&mut s, &store, " ");
    assert!(render_to_string(&s, 112, 12).contains("no matching todos"));
    assert_eq!(
        ops::load_item(&store, &id)
            .unwrap()
            .0
            .todo
            .unwrap()
            .derived_state(),
        TodoState::Done
    );
    keys(&mut s, &store, "\t");
    let done_frame = render_to_string(&s, 160, 12);
    assert!(done_frame.contains("[Done]"));
    assert!(done_frame.contains(&item.title));
    assert_eq!(selected(&mut s, &store), id);
    keys(&mut s, &store, "\n");
    assert_eq!(s.view, ViewId::Item);
    keys(&mut s, &store, "\x1bdn");
    assert!(ops::load_item(&store, &id).is_ok());
    keys(&mut s, &store, "dy");
    assert!(ops::load_item(&store, &id).is_err());
}

#[test]
fn refresh_while_confirming_keeps_original_observation() {
    let (mut s, store, _dir) = common::fixture("store-basic");
    keys(&mut s, &store, "2");
    let id = selected(&mut s, &store);
    keys(&mut s, &store, "d");
    ops::update_item(
        &store,
        &id,
        ItemPatch {
            title: Some("outside edit".into()),
            ..Default::default()
        },
        Expect::Any,
        "fixture",
    )
    .unwrap();
    reload(&mut s, &store);
    keys(&mut s, &store, "y");
    assert_eq!(ops::load_item(&store, &id).unwrap().0.title, "outside edit");
    assert!(s.shared.message.as_ref().unwrap().error);
}

#[test]
fn wide_titles_and_progress_align_in_both_themes() {
    let (mut s, store, _dir) = common::fixture("store-basic");
    keys(&mut s, &store, "2");
    let id = selected(&mut s, &store);
    ops::update_item(
        &store,
        &id,
        ItemPatch {
            title: Some("界".repeat(80)),
            ..Default::default()
        },
        Expect::Any,
        "fixture",
    )
    .unwrap();
    reload(&mut s, &store);
    for (ascii, ellipsis, bar) in [(false, "…", "▰"), (true, "~", "#")] {
        s.shared.theme.ascii = ascii;
        for width in [30, 81, 112] {
            let frame = render_to_string(&s, width, 12);
            let mut lines = frame.lines().skip(1);
            let header = lines.next().unwrap();
            let row = lines.next().unwrap();
            assert!(row.contains(ellipsis));
            let col = header.split_once("Bar").unwrap().0.width();
            assert_eq!(row.split_once(bar).unwrap().0.width(), col);
            assert!(row.width() <= usize::from(width));
        }
    }
}

#[test]
fn stage_prompt_keeps_target_when_filter_membership_changes() {
    let (mut state, store, _dir) = common::fixture("store-basic");
    keys(&mut state, &store, "2#hpc\n");
    let original = selected(&mut state, &store);
    keys(&mut state, &store, "s");
    ops::update_item(
        &store,
        &original,
        ItemPatch {
            tags: Some(vec![]),
            ..Default::default()
        },
        Expect::Any,
        "fixture",
    )
    .unwrap();
    reload(&mut state, &store);
    let original_version = ops::load_item(&store, &original).unwrap().1;
    let other = state.shared.index.todos(&noted_core::TodoFilter {
        tag: Some("hpc".into()),
        ..Default::default()
    })[0];
    let other_version = ops::load_item(&store, &other).unwrap().1;
    keys(&mut state, &store, "j\n");
    assert_eq!(selected(&mut state, &store), other);
    assert_ne!(other, original);
    assert_eq!(
        ops::load_item(&store, &original).unwrap().1,
        original_version
    );
    assert_eq!(ops::load_item(&store, &other).unwrap().1, other_version);
    assert!(state.shared.message.as_ref().unwrap().error);
}

#[test]
fn tick_uses_the_displayed_version_and_only_the_next_open_stage() {
    let (mut state, store, _dir) = common::fixture("store-basic");
    keys(&mut state, &store, "2");
    let id = selected(&mut state, &store);
    ops::update_item(
        &store,
        &id,
        ItemPatch {
            title: Some("outside edit".into()),
            ..Default::default()
        },
        Expect::Any,
        "fixture",
    )
    .unwrap();
    let (item, hash) = ops::load_item(&store, &id).unwrap();
    keys(&mut state, &store, " ");
    assert_eq!(ops::load_item(&store, &id).unwrap().1, hash);
    assert!(state.shared.message.as_ref().unwrap().error);
    keys(&mut state, &store, " ");
    let before = item.todo.unwrap();
    let after = ops::load_item(&store, &id).unwrap().0.todo.unwrap();
    let stage = before.next_stage().unwrap();
    for old in &before.stages {
        let new = after.stage(&old.id).unwrap();
        if old.id == stage.id {
            assert_eq!(new.status, StageStatus::Done);
        } else {
            assert_eq!(new, old);
        }
    }
}

#[test]
fn navigation_follows_each_core_sort() {
    let (mut state, store, _dir) = common::fixture("store-basic");
    keys(&mut state, &store, "2");
    for sort in [
        noted_core::TodoSort::Due,
        noted_core::TodoSort::Updated,
        noted_core::TodoSort::Tree,
    ] {
        let ids = state.shared.index.todos(&noted_core::TodoFilter {
            sort,
            ..Default::default()
        });
        keys(&mut state, &store, "G");
        assert_eq!(Some(&selected(&mut state, &store)), ids.last());
        keys(&mut state, &store, "g");
        for id in &ids {
            assert_eq!(selected(&mut state, &store), *id);
            keys(&mut state, &store, "j");
        }
        keys(&mut state, &store, "k");
        assert_eq!(selected(&mut state, &store), ids[ids.len() - 2]);
        keys(&mut state, &store, "z");
    }
}

#[test]
fn damaged_store_and_missing_file() {
    let (mut s, store, _dir) = common::fixture("store-damaged");
    keys(&mut s, &store, "2\t\t");
    render_to_string(&s, 1, 2);
    let (mut s, store, dir) = common::fixture("store-basic");
    keys(&mut s, &store, "2");
    let id = selected(&mut s, &store);
    std::fs::remove_file(dir.path().join(format!("items/{id}.md"))).unwrap();
    keys(&mut s, &store, " ");
    assert_ne!(selected(&mut s, &store), id);
    render_to_string(&s, 10, 5);
}
