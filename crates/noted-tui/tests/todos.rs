mod common;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use noted_core::{
    Expect, ItemId, StageStatus, Store, TodoState,
    ops::{self, ItemPatch},
};
use noted_tui::{
    Effect, Msg, State, ViewId,
    app::{drive, perform, render_to_string, snapshot, update},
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
fn words(s: &State) -> String {
    s.items.filter().to_words()
}
fn reload(s: &mut State, store: &Store) {
    drive(
        s,
        store,
        [Msg::Reloaded(Box::new(snapshot(store).unwrap()))],
    );
}

#[test]
fn state_cycle_and_sorts() {
    let (mut s, store, _dir) = common::fixture("store-basic");
    keys(&mut s, &store, "2");
    for state in ["open", "active", "blocked", "done", "cancelled", "all"] {
        // `all` is the default state and has no word of its own.
        assert_eq!(
            words(&s).contains(&format!("state:{state}")),
            state != "all",
            "{state}: {}",
            words(&s)
        );
        insta::assert_snapshot!(
            format!("todos_state_{state}"),
            render_to_string(&s, 112, 12)
        );
        keys(&mut s, &store, "]");
    }
    assert!(words(&s).contains("state:open"));
    keys(&mut s, &store, "[");
    assert!(!words(&s).contains("state:"));
    keys(&mut s, &store, "]");
    for sort in ["updated", "title", "tree", "due"] {
        keys(&mut s, &store, "z");
        // `tree` is the default sort and has no word of its own.
        assert_eq!(words(&s).contains(&format!("sort:{sort}")), sort != "tree");
        assert_eq!(
            render_to_string(&s, 80, 12).contains(&format!("sort:{sort}")),
            sort != "tree"
        );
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
    assert_eq!(keys(&mut s, &store, "E"), [Effect::Edit(id, hash)]);
    keys(&mut s, &store, " ");
    assert!(render_to_string(&s, 112, 12).contains("no matching items"));
    assert_eq!(
        ops::load_item(&store, &id)
            .unwrap()
            .0
            .todo
            .unwrap()
            .derived_state(),
        TodoState::Done
    );
    keys(&mut s, &store, "]]]");
    let done_frame = render_to_string(&s, 160, 12);
    assert!(words(&s).contains("state:done"));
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
fn narrow_todos_show_metadata_for_the_selected_row() {
    let (mut s, store, _dir) = common::fixture("store-basic");
    s.shared.theme.ascii = true;
    keys(&mut s, &store, "2");
    let frame = render_to_string(&s, 40, 24);
    assert!(frame.contains("Stage: Provision Slurm account"));
    assert!(frame.contains("Due: 2026-12-20") && frame.contains("Labels: hpc, onboarding"));
    keys(&mut s, &store, "j");
    let frame = render_to_string(&s, 40, 10);
    assert!(frame.contains("Due: 2027-01-12") && frame.contains("Labels: hpc, maintenance"));
    assert!(!frame.contains("2026-12-20"));
}

#[test]
fn titles_and_progress_align_in_both_themes_and_every_class() {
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
    for (ascii, ellipsis) in [(false, "…"), (true, "~")] {
        s.shared.theme.ascii = ascii;
        for (width, height) in [
            (30, 12),
            (81, 12),
            (112, 12),
            (120, 40),
            (160, 45),
            (200, 50),
        ] {
            let frame = render_to_string(&s, width, height);
            let row = frame
                .lines()
                .find(|l| l.contains('界') && l.contains("1/4"))
                .unwrap();
            assert!(row.contains(ellipsis), "{frame}");
            assert!(frame.lines().all(|l| l.width() <= usize::from(width)));
            if width < 80 {
                continue;
            }
            let border = if ascii { '|' } else { '│' };
            let columns: Vec<_> = frame
                .lines()
                .filter_map(|line| {
                    let list = line.split(border).nth(1)?;
                    let chars: Vec<_> = list.chars().collect();
                    let at = chars
                        .windows(5)
                        .position(|w| w.iter().all(|c| matches!(c, '▰' | '▱' | '#' | '.')))?;
                    Some(chars[..at].iter().collect::<String>().width())
                })
                .collect();
            assert!(
                columns.len() >= 4 && columns.windows(2).all(|p| p[0] == p[1]),
                "{columns:?}\n{frame}"
            );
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
fn navigation_follows_each_items_sort() {
    use noted_core::{ItemFilter, ItemSort, Preset, limits};
    let (mut state, store, _dir) = common::fixture("store-basic");
    keys(&mut state, &store, "2");
    for sort in [
        ItemSort::Due,
        ItemSort::Updated,
        ItemSort::Title,
        ItemSort::Tree,
    ] {
        let filter = ItemFilter {
            sort,
            ..ItemFilter::preset(Preset::OpenTodos)
        };
        assert_eq!(*state.items.filter(), filter);
        let today = state.shared.today();
        let ids: Vec<_> = state
            .shared
            .index
            .items(&filter, today, limits::MAX_ITEM_ROWS)
            .rows
            .iter()
            .map(|row| row.id)
            .collect();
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
fn each_old_todo_view_is_a_state_of_the_items_filter() {
    use noted_core::{ItemFilter, ItemState, Kind, TodoFilter, TodoView, limits};
    let (mut state, store, _dir) = common::fixture("store-v12");
    keys(&mut state, &store, "2");
    for (view, item_state) in [
        (TodoView::Open, ItemState::Open),
        (TodoView::Active, ItemState::Active),
        (TodoView::Blocked, ItemState::Blocked),
        (TodoView::Done, ItemState::Done),
        (TodoView::Cancelled, ItemState::Cancelled),
        (TodoView::All, ItemState::All),
    ] {
        let old = state.shared.index.todos(&TodoFilter {
            view,
            ..Default::default()
        });
        let filter = ItemFilter {
            kind: Some(Kind::Todo),
            state: item_state,
            sort: noted_core::ItemSort::Due,
            ..Default::default()
        };
        assert_eq!(*state.items.filter(), filter, "{view:?}");
        let today = state.shared.today();
        let rows = state
            .shared
            .index
            .items(&filter, today, limits::MAX_ITEM_ROWS);
        let matched: Vec<_> = rows
            .rows
            .iter()
            .filter(|r| r.matched)
            .map(|r| r.id)
            .collect();
        assert_eq!(matched, old, "{view:?}");
        assert_eq!(rows.matches, old.len());
        keys(&mut state, &store, "]");
    }
    assert!(words(&state).contains("state:open"));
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

fn deferred_stage_read(state: &mut State, store: &Store, key: char) -> (ItemId, Msg) {
    let effects = update(state, Msg::Key(KeyEvent::from(KeyCode::Char(key))));
    let [load @ Effect::LoadItem(id)] = effects.as_slice() else {
        panic!("expected one item read")
    };
    (*id, perform(store, "fixture", load).unwrap())
}

#[test]
fn deferred_status_preserves_rename_draft_and_expires_on_navigation() {
    let (mut state, store, _dir) = common::fixture("store-basic");
    keys(&mut state, &store, "2");
    let (id, reply) = deferred_stage_read(&mut state, &store, 's');
    let original = ops::load_item(&store, &id).unwrap().0.title;
    keys(&mut state, &store, "r draft");
    let draft = state.prompt.clone().unwrap();
    assert_eq!(draft.tag, "rename");
    assert!(update(&mut state, reply).is_empty());
    assert_eq!(state.prompt.as_ref(), Some(&draft));
    keys(&mut state, &store, "\n");
    assert_eq!(
        ops::load_item(&store, &id).unwrap().0.title,
        format!("{original} draft")
    );
    for navigation in ["jk", "?", "?\x1b", "\t\t\t\t\t"] {
        let (_, reply) = deferred_stage_read(&mut state, &store, 's');
        keys(&mut state, &store, navigation);
        assert!(update(&mut state, reply).is_empty());
        assert!(state.prompt.is_none());
        keys(&mut state, &store, "2");
    }
}

#[test]
fn delayed_ticks_on_two_rows_apply_once_in_reverse_order() {
    let (mut state, store, _dir) = common::fixture("store-basic");
    keys(&mut state, &store, "2");
    let a = deferred_stage_read(&mut state, &store, ' ');
    assert!(update(&mut state, Msg::Key(KeyEvent::from(KeyCode::Char(' ')))).is_empty());
    keys(&mut state, &store, "j");
    let b = deferred_stage_read(&mut state, &store, ' ');
    assert_ne!(a.0, b.0);
    keys(&mut state, &store, "?");
    for (id, reply) in [b, a] {
        let before = ops::load_item(&store, &id).unwrap().0.todo.unwrap();
        let effects = update(&mut state, reply.clone());
        let [op @ Effect::Op { .. }] = effects.as_slice() else {
            panic!("one operation per observed row")
        };
        assert!(update(&mut state, reply.clone()).is_empty());
        keys(&mut state, &store, "2");
        if selected(&mut state, &store) != id {
            keys(&mut state, &store, "g");
        }
        assert_eq!(selected(&mut state, &store), id);
        assert!(update(&mut state, Msg::Key(KeyEvent::from(KeyCode::Char(' ')))).is_empty());
        update(&mut state, perform(&store, "fixture", op).unwrap());
        reload(&mut state, &store);
        assert!(update(&mut state, reply).is_empty());
        let after = ops::load_item(&store, &id).unwrap().0.todo.unwrap();
        assert_eq!(after.progress().done, before.progress().done + 1);
        assert_eq!(
            after
                .stage(&before.next_stage().unwrap().id)
                .unwrap()
                .status,
            StageStatus::Done
        );
    }
    assert!(state.prompt.is_none());
}

#[test]
fn old_reply_cannot_consume_a_newer_observation_of_the_same_row() {
    let (mut state, store, _dir) = common::fixture("store-basic");
    keys(&mut state, &store, "2");
    let (id, old) = deferred_stage_read(&mut state, &store, ' ');
    let before = ops::load_item(&store, &id).unwrap().0.todo.unwrap();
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
    reload(&mut state, &store);
    assert!(update(&mut state, old.clone()).is_empty());
    let (_, current) = deferred_stage_read(&mut state, &store, ' ');
    assert_eq!(update(&mut state, old), [Effect::Reload]);
    reload(&mut state, &store);
    drive(&mut state, &store, [current.clone(), current]);
    let item = ops::load_item(&store, &id).unwrap().0;
    assert_eq!(item.title, "outside edit");
    assert_eq!(
        item.todo.unwrap().progress().done,
        before.progress().done + 1
    );
}

#[test]
fn due_today_becomes_overdue_on_the_next_tick() {
    let (mut state, store, _dir) = common::fixture("store-basic");
    keys(&mut state, &store, "2");
    state.shared.theme.no_color = false;
    for (day, style) in [("2026-12-20", "Reset/Reset"), ("2026-12-21", "Red/Reset")] {
        drive(
            &mut state,
            &store,
            [Msg::Tick(format!("{day}T00:00:00Z").parse().unwrap())],
        );
        let styles = noted_tui::app::render_styled(&state, 100, 30);
        let run = styles.lines().find(|s| s.contains("2026-12-20")).unwrap();
        assert!(run.contains(style), "{run}");
    }
}

#[test]
fn overdue_depends_on_the_display_zone_at_the_same_tick() {
    let (mut state, store, _dir) = common::fixture("store-basic");
    keys(&mut state, &store, "2");
    state.shared.theme.no_color = false;
    drive(
        &mut state,
        &store,
        [Msg::Tick("2026-12-21T01:00:00Z".parse().unwrap())],
    );
    let due = jiff::civil::date(2026, 12, 20);
    let due_style = |state: &State| {
        noted_tui::app::render_styled(state, 100, 30)
            .lines()
            .find(|l| l.contains("2026-12-20"))
            .unwrap()
            .to_owned()
    };
    assert!(due < state.shared.today());
    assert!(due_style(&state).contains("Red/Reset"));
    state.shared.zone = jiff::tz::TimeZone::get("America/Los_Angeles").unwrap();
    assert_eq!(due, state.shared.today());
    assert!(due_style(&state).contains("Reset/Reset"));
}

#[test]
fn label_filter_and_cancel_use_the_shown_row() {
    use noted_core::DocPath;
    use noted_tui::{app::OpRequest, keymap};
    for stale in [false, true] {
        let (mut state, store, _dir) = common::fixture("store-v12");
        let start = store.preview_snapshot().unwrap();
        keys(&mut state, &store, "2#hardware\n");
        let id = selected(&mut state, &store);
        let hash = state.shared.index.get(&id).unwrap().hash;
        assert!(render_to_string(&state, 100, 24).contains("Order spare disks"));
        keys(&mut state, &store, "c");
        assert_eq!(start, store.preview_snapshot().unwrap());
        if stale {
            ops::update_item(
                &store,
                &id,
                ItemPatch {
                    title: Some("outside".into()),
                    ..Default::default()
                },
                Expect::Hash(hash),
                "outside",
            )
            .unwrap();
            reload(&mut state, &store);
        }
        let before = store.preview_snapshot().unwrap();
        let effects = update(&mut state, Msg::Key(keymap::press("y").unwrap()));
        let [effect @ Effect::Op { request, .. }] = effects.as_slice() else {
            panic!()
        };
        assert_eq!(
            **request,
            OpRequest::SetCancelled {
                id,
                cancelled: true,
                expect: Expect::Hash(hash)
            }
        );
        assert_eq!(store.preview_snapshot().unwrap(), before);
        let done = perform(&store, "fixture", effect).unwrap();
        update(&mut state, done);
        let after = store.preview_snapshot().unwrap();
        if stale {
            assert!(state.shared.message.unwrap().error);
            assert_eq!(before, after);
        } else {
            let mut expected = before.docs;
            let changes = store.changes_since(before.head, 2).unwrap().changes;
            assert_eq!(after.head, before.head + 2);
            let mut paths = vec![];
            for c in changes {
                assert_ne!(expected.insert(c.path.clone(), c.hash.unwrap()), c.hash);
                paths.push(c.path)
            }
            paths.sort();
            let mut wanted = [DocPath::events(&id), DocPath::item(&id)];
            wanted.sort();
            assert_eq!(paths, wanted);
            assert_eq!(expected, after.docs);
            assert_eq!(
                ops::load_item(&store, &id)
                    .unwrap()
                    .0
                    .todo
                    .unwrap()
                    .derived_state(),
                TodoState::Cancelled
            );
        }
    }
}

#[test]
fn fixture_panel_at_terminal_sizes() {
    let (mut s, store, _d) = common::fixture("store-v12");
    keys(&mut s, &store, "2");
    for (w, h) in [(120, 40), (80, 24), (40, 12)] {
        for mode in ["colour", "plain", "ascii"] {
            s.shared.theme.no_color = mode == "plain";
            s.shared.theme.ascii = mode == "ascii";
            let text = render_to_string(&s, w, h);
            let styles = noted_tui::app::render_styled(&s, w, h);
            insta::assert_snapshot!(
                format!("fixture_{w}x{h}_{mode}"),
                format!("{text}\n\n{styles}")
            );
        }
    }
}
