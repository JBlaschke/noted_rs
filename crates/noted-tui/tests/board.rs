mod common;

use noted_core::{
    DocPath, Expect, Hash, ItemId, Store,
    ops::{self, CardSlot},
};
use noted_tui::{
    Effect, Msg, State, ViewId,
    app::{self, OpRequest},
    keymap::{self, Action, Scope},
    views,
    widgets::prompt::{Answer, PromptKind},
};
use std::{collections::BTreeSet, sync::Arc};

fn key(s: &mut State, k: &str) -> Vec<Effect> {
    app::update(s, Msg::Key(keymap::press(k).unwrap()))
}
fn board(s: &mut State, keys: &[&str]) {
    app::update(s, Msg::Go(ViewId::Board));
    for k in keys {
        assert!(key(s, k).is_empty())
    }
}
fn reply(s: &mut State, answer: Answer) -> Vec<Effect> {
    let p = s.prompt.take().unwrap();
    app::update(
        s,
        Msg::PromptDone {
            owner: p.owner,
            tag: p.tag,
            answer,
        },
    )
}
fn request(effects: &[Effect]) -> &OpRequest {
    let [Effect::Op { request, .. }] = effects else {
        panic!("expected one op, got {effects:?}")
    };
    request
}
fn apply(
    s: &mut State,
    store: &Store,
    effects: &[Effect],
    paths: &[DocPath],
    failure: Option<&str>,
) {
    let before = store.preview_snapshot().unwrap();
    let answer = app::perform(store, "fixture", &effects[0]).unwrap();
    app::update(s, answer);
    if let Some(message) = failure {
        let err = s.shared.message.as_ref().unwrap();
        assert!(err.error && err.text.contains(message), "{:?}", err.text)
    }
    let after = store.preview_snapshot().unwrap();
    let changed: BTreeSet<_> = before
        .docs
        .keys()
        .chain(after.docs.keys())
        .filter(|p| before.docs.get(*p) != after.docs.get(*p))
        .collect();
    let expected: BTreeSet<_> = paths.iter().collect();
    assert_eq!(changed, expected);
    assert_eq!(after.head - before.head, paths.len() as u64);
    let page = store.changes_since(before.head, usize::MAX).unwrap();
    assert_eq!(
        page.changes
            .iter()
            .map(|c| &c.path)
            .collect::<BTreeSet<_>>(),
        expected
    );
    for c in page.changes {
        assert_eq!(after.docs.get(&c.path), c.hash.as_ref());
    }
    app::update(s, Msg::Reloaded(Box::new(app::snapshot(store).unwrap())));
}
fn shown_move(
    s: &State,
    effects: &[Effect],
    expected: Option<&str>,
    slot_expected: CardSlot,
    hash: Option<Hash>,
) -> ItemId {
    let OpRequest::MoveCard {
        observed,
        seq,
        id,
        column,
        slot,
        expect,
        config,
    } = request(effects)
    else {
        panic!()
    };
    assert!(Arc::ptr_eq(&observed.0, &s.shared.index));
    assert_eq!((*seq, *config), (s.shared.seq, s.shared.config_hash));
    assert_eq!(column.as_deref(), expected);
    assert_eq!(slot, &slot_expected);
    assert_eq!(
        *expect,
        Expect::Hash(hash.unwrap_or(s.shared.index.get(id).unwrap().hash))
    );
    *id
}
#[test]
fn closed_halves_fold_move_and_undo_once() {
    let (mut s, store, _d) = common::fixture("store-v12");
    board(&mut s, &["l"]);
    let frame = |s: &State| app::render_to_string(s, 170, 24);
    assert_eq!(frame(&s).matches("▸ Closed (1)").count(), 2);
    board(&mut s, &["z", "G"]);
    let text = frame(&s);
    assert!(text.contains("⊖ Order a replacement") && text.contains("● Retire the old"));
    for k in ["J", "K"] {
        let action = keymap::action(ViewId::Board, keymap::press(k).unwrap()).unwrap();
        assert!(!views::board::offers(&s, action));
        assert!(key(&mut s, k).is_empty());
    }
    board(&mut s, &["z"]);
    let copied = key(&mut s, "y");
    let [Effect::Copy(open)] = copied.as_slice() else {
        panic!()
    };
    assert!(open.ends_with("3"));
    board(&mut s, &["z", "G"]);
    let before = store.preview_snapshot().unwrap();
    let e = key(&mut s, "H");
    let id = shown_move(&s, &e, None, CardSlot::Top, None);
    assert!(id.to_string().ends_with("8"));
    assert_eq!(before, store.preview_snapshot().unwrap());
    let paths = [DocPath::item(&id), DocPath::events(&id)];
    let old = ops::load_item(&store, &id).unwrap().0;
    apply(&mut s, &store, &e, &paths, None);
    let (moved, hash) = ops::load_item(&store, &id).unwrap();
    assert_eq!(old.todo, moved.todo);
    let undo = key(&mut s, "U");
    shown_move(&s, &undo, Some("todo"), CardSlot::Rank(None), Some(hash));
    apply(&mut s, &store, &undo, &paths, None);
    assert!(!views::board::offers(&s, Action::UndoMove));
    let restored = ops::load_item(&store, &id).unwrap().0;
    assert_eq!((old.tags, old.todo), (restored.tags, restored.todo));
}
#[test]
fn moves_and_reorders_use_drawn_neighbours() {
    for (key_name, slot, col) in [
        ("J", 1, "doing"),
        ("K", 2, "doing"),
        ("L", 0, "blocked"),
        ("H", 0, "todo"),
        ("m", 0, "todo"),
    ] {
        let (mut s, store, _d) = common::fixture("store-v12");
        board(&mut s, &["l", "l"]);
        let ids = s.shared.index.board(&s.shared.config.board.columns).columns[2]
            .open
            .clone();
        if key_name == "K" {
            board(&mut s, &["j"])
        }
        let before = store.preview_snapshot().unwrap();
        let mut e = key(&mut s, key_name);
        if key_name == "m" {
            e = reply(&mut s, Answer::Choice(1))
        }
        let slot = match slot {
            1 => CardSlot::After(ids[1]),
            2 => CardSlot::Before(ids[0]),
            _ => CardSlot::Top,
        };
        let id = shown_move(&s, &e, Some(col), slot, None);
        assert_eq!(store.preview_snapshot().unwrap(), before);
        let mut paths = vec![DocPath::item(&id)];
        // The second doing card also carries blocked: moving it drops that label.
        if col != "doing" || key_name == "K" {
            paths.push(DocPath::events(&id))
        }
        apply(&mut s, &store, &e, &paths, None);
    }
}
#[test]
fn stale_move_and_stale_receipt_write_nothing() {
    for undo in [false, true] {
        let (mut s, store, _d) = common::fixture("store-v12");
        board(&mut s, &["l", "l"]);
        let e = key(&mut s, "L");
        let id = shown_move(&s, &e, Some("blocked"), CardSlot::Top, None);
        if undo {
            apply(
                &mut s,
                &store,
                &e,
                &[DocPath::item(&id), DocPath::events(&id)],
                None,
            )
        }
        let hash = s.shared.index.get(&id).unwrap().hash;
        ops::set_cancelled(&store, &id, true, Expect::Hash(hash), "outside").unwrap();
        app::update(
            &mut s,
            Msg::Reloaded(Box::new(app::snapshot(&store).unwrap())),
        );
        let refused = if undo {
            let u = key(&mut s, "U");
            shown_move(
                &s,
                &u,
                Some("doing"),
                CardSlot::Rank(Some("U".parse().unwrap())),
                Some(hash),
            );
            u
        } else {
            e
        };
        apply(&mut s, &store, &refused, &[], Some("changed"));
        assert!(!views::board::offers(&s, Action::UndoMove));
    }
}
#[test]
fn config_actions_hold_the_hash_and_column_from_the_prompt() {
    for (k, answer) in [
        ("<", None),
        (">", None),
        ("N", Some(Answer::Text("extra".into()))),
        ("D", Some(Answer::Yes)),
        ("C", Some(Answer::Text("#abcdef".into()))),
        ("I", Some(Answer::Yes)),
    ] {
        for stale in [false, true] {
            let (mut s, store, _d) = common::fixture("store-v12");
            board(&mut s, &["l", "l"]);
            let config = s.shared.config_hash;
            let before = store.preview_snapshot().unwrap();
            let mut effects = key(&mut s, k);
            assert_eq!(before, store.preview_snapshot().unwrap());
            if stale {
                ops::set_columns(&store, &["other".into()], Expect::Hash(config), "outside")
                    .unwrap();
                app::update(
                    &mut s,
                    Msg::Reloaded(Box::new(app::snapshot(&store).unwrap())),
                );
            }
            if let Some(a) = answer.clone() {
                effects = reply(&mut s, a)
            }
            match request(&effects) {
                OpRequest::SetColumns { expect, columns } => {
                    assert_eq!(*expect, Expect::Hash(config));
                    let wanted = match k {
                        "<" => "doing todo blocked done",
                        ">" => "todo blocked doing done",
                        "N" => "todo doing extra blocked done",
                        _ => "todo blocked done",
                    };
                    assert_eq!(columns.join(" "), wanted)
                }
                OpRequest::BoardInit { config: h } => assert_eq!(h, &config),
                OpRequest::DefineLabel { name, def, expect } => {
                    assert_eq!(name, "doing");
                    assert_eq!(def.color.unwrap().to_string(), "#abcdef");
                    assert_eq!(def.description.as_deref(), Some("In progress"));
                    assert_eq!(*expect, Expect::Hash(config))
                }
                x => panic!("{x:?}"),
            };
            let id = "01M8RQKXBG0000000000000006".parse().unwrap();
            let paths = if stale {
                vec![]
            } else if k == "I" {
                vec![DocPath::item(&id), DocPath::events(&id)]
            } else {
                vec![DocPath::config()]
            };
            apply(&mut s, &store, &effects, &paths, stale.then_some("changed"));
        }
    }
}
#[test]
fn offered_commands_replay_through_the_view() {
    let (mut s, _store, _d) = common::fixture("store-v12");
    app::update(
        &mut s,
        Msg::Resize {
            width: 120,
            height: 40,
        },
    );
    for view in [ViewId::Items, ViewId::Board] {
        app::update(&mut s, Msg::Go(view));
        for step in 0..5 {
            if view == ViewId::Board && step > 0 {
                key(&mut s, "l");
            }
            if step == 1 {
                key(&mut s, "z");
                key(&mut s, "G");
            }
            let bindings = app::available(&s);
            for (i, b) in bindings
                .iter()
                .enumerate()
                .filter(|(_, b)| matches!(b.scope, Scope::Views(_)))
            {
                let mut clone = s.clone();
                key(&mut clone, ":");
                let p = clone.prompt.as_mut().unwrap();
                let PromptKind::Choice { selected, options } = &mut p.kind else {
                    panic!()
                };
                assert_eq!(options.len(), bindings.len());
                *selected = i;
                let spelling = b.keys.split_whitespace().next().unwrap();
                let msg = Msg::Key(keymap::press(spelling).unwrap());
                let handle = if view == ViewId::Board {
                    views::board::handle
                } else {
                    views::items::handle
                };
                assert!(
                    handle(&mut s.clone(), &msg).is_some(),
                    "{view:?} {:?}",
                    b.action
                );
                let replay = key(&mut clone, "Enter");
                let mut direct = s.clone();
                assert_eq!(replay, app::update(&mut direct, msg));
                assert_eq!(clone.view, direct.view);
                assert_eq!(clone.prompt, direct.prompt);
                assert_eq!(
                    app::render_to_string(&clone, 120, 40),
                    app::render_to_string(&direct, 120, 40)
                );
            }
        }
    }
}
#[test]
fn board_frames() {
    for fixture in ["store-v12", "store-basic"] {
        let (mut s, _store, _d) = common::fixture(fixture);
        board(&mut s, &[]);
        if fixture == "store-v12" {
            board(&mut s, &["l", "z", "G"])
        }
        for (w, h) in [(120, 40), (80, 24), (40, 12)] {
            for mode in ["colour", "plain", "ascii"] {
                s.shared.theme.no_color = mode == "plain";
                s.shared.theme.ascii = mode == "ascii";
                let text = app::render_to_string(&s, w, h);
                let styles = app::render_styled(&s, w, h);
                insta::assert_snapshot!(
                    format!("{fixture}_{w}x{h}_{mode}"),
                    format!("{text}\n\n{styles}")
                );
            }
        }
    }
}

#[test]
fn no_rank_surfaces_the_actual_neighbour_and_does_not_write() {
    let (mut s, store, _d) = common::fixture("store-v12");
    let anchor = "01M8RQKSEG0000000000000002".parse().unwrap();
    ops::move_card(
        &store,
        &s.shared.index,
        s.shared.seq,
        &anchor,
        Some("doing"),
        CardSlot::Rank(Some("0".parse().unwrap())),
        Expect::Hash(s.shared.index.get(&anchor).unwrap().hash),
        &s.shared.config_hash,
        "setup",
    )
    .unwrap();
    app::update(
        &mut s,
        Msg::Reloaded(Box::new(app::snapshot(&store).unwrap())),
    );
    board(&mut s, &["l"]);
    let e = key(&mut s, "L");
    shown_move(&s, &e, Some("doing"), CardSlot::Top, None);
    apply(
        &mut s,
        &store,
        &e,
        &[],
        Some(&format!("no place above {anchor}")),
    );
}

#[test]
fn item_operations_in_both_views_use_only_the_observation_and_keep_text() {
    let id = "01M8RQKSEG0000000000000002".parse().unwrap();
    for (view, actions) in [
        (ViewId::Board, &["#", "Space", "c"][..]),
        (ViewId::Items, &["r", "d", "s", "Space"][..]),
    ] {
        for &action in actions {
            for stale in [false, true] {
                let (mut s, store, _d) = common::fixture("store-v12");
                if view == ViewId::Board {
                    board(&mut s, &["l", "l"])
                } else {
                    app::update(&mut s, Msg::Go(view));
                    key(&mut s, "#");
                    reply(&mut s, Answer::Text("hpc".into()));
                }
                // Both views select the same observed row; exercise a stale reply after the prompt opened.
                let copied = key(&mut s, "y");
                assert_eq!(copied, [Effect::Copy(format!("noted:{id}"))]);
                let observed = s.shared.index.clone();
                let hash = observed.get(&id).unwrap().hash;
                let before = store.preview_snapshot().unwrap();
                let mut effects = key(&mut s, action);
                if matches!(action, "s" | "Space") {
                    assert_eq!(effects, [Effect::LoadItem(id)]);
                    let detail = app::perform(&store, "fixture", &effects[0]).unwrap();
                    effects = app::update(&mut s, detail);
                }
                assert_eq!(store.preview_snapshot().unwrap(), before);
                if stale {
                    ops::update_item(
                        &store,
                        &id,
                        ops::ItemPatch {
                            title: Some("outside".into()),
                            ..Default::default()
                        },
                        Expect::Hash(hash),
                        "outside",
                    )
                    .unwrap();
                    app::update(
                        &mut s,
                        Msg::Reloaded(Box::new(app::snapshot(&store).unwrap())),
                    );
                }
                let version = store.preview_snapshot().unwrap();
                let answer = match action {
                    "#" => Some(Answer::Text("doing research".into())),
                    "r" => Some(Answer::Text("revised".into())),
                    "d" | "c" => Some(Answer::Yes),
                    "s" => Some(Answer::Choice(
                        noted_core::StageStatus::ALL
                            .iter()
                            .position(|v| *v == noted_core::StageStatus::Done)
                            .unwrap(),
                    )),
                    _ => None,
                };
                if let Some(a) = answer {
                    effects = reply(&mut s, a)
                }
                match request(&effects) {
                    OpRequest::Update {
                        id: target,
                        expect,
                        patch,
                    } => {
                        assert_eq!(patch.title.as_deref(), Some("revised"));
                        assert_eq!((*target, *expect), (id, Expect::Hash(hash)))
                    }
                    OpRequest::SetLabels {
                        id: target,
                        expect,
                        add,
                        remove,
                    } => {
                        assert_eq!(add, &["research"]);
                        assert_eq!(remove, &["hpc"]);
                        assert_eq!((*target, *expect), (id, Expect::Hash(hash)))
                    }
                    OpRequest::Delete {
                        id: target,
                        observed: seen,
                        ..
                    } => {
                        assert!(Arc::ptr_eq(&observed, &seen.0));
                        assert_eq!(target, &id)
                    }
                    OpRequest::SetCancelled {
                        id: target,
                        expect,
                        cancelled,
                    } => {
                        assert!(*cancelled);
                        assert_eq!((*target, *expect), (id, Expect::Hash(hash)))
                    }
                    OpRequest::SetStage {
                        id: target,
                        expect,
                        status,
                        ..
                    } => {
                        assert_eq!(*status, noted_core::StageStatus::Done);
                        assert_eq!((*target, *expect), (id, Expect::Hash(hash)))
                    }
                    req => panic!("unexpected {req:?}"),
                }
                assert_eq!(version, store.preview_snapshot().unwrap());
                let mut paths = vec![DocPath::item(&id)];
                if action != "r" {
                    paths.push(DocPath::events(&id))
                }
                if stale {
                    paths.clear()
                }
                apply(&mut s, &store, &effects, &paths, stale.then_some("changed"));
                if stale && matches!(action, "r" | "#") {
                    let PromptKind::Line { text, .. } = &s.prompt.as_ref().unwrap().kind else {
                        panic!()
                    };
                    assert_eq!(
                        text,
                        if action == "r" {
                            "revised"
                        } else {
                            "doing research"
                        }
                    );
                }
            }
        }
    }
}

#[test]
fn confirmations_cancel_without_mutation_and_empty_board_init_sets_default_columns() {
    let (mut s, store, _d) = common::fixture("store-v12");
    let before = store.preview_snapshot().unwrap();
    board(&mut s, &["l"]);
    for a in ["I", "D", "c"] {
        assert!(key(&mut s, a).is_empty());
        assert!(s.prompt.is_some());
        assert!(key(&mut s, "n").is_empty());
        assert!(s.prompt.is_none());
    }
    app::update(&mut s, Msg::Go(ViewId::Items));
    key(&mut s, "2");
    for a in ["c", "d"] {
        key(&mut s, a);
        assert!(s.prompt.is_some());
        assert!(key(&mut s, "n").is_empty());
    }
    assert_eq!(before, store.preview_snapshot().unwrap());
    let (mut s, store, _d) = common::fixture("store-basic");
    board(&mut s, &["I"]);
    let e = key(&mut s, "y");
    assert_eq!(
        request(&e),
        &OpRequest::BoardInit {
            config: s.shared.config_hash
        }
    );
    let mut paths = vec![DocPath::config()];
    for entry in s.shared.index.entries() {
        if entry
            .todo
            .as_ref()
            .is_some_and(|t| t.state != noted_core::TodoState::Cancelled)
        {
            paths.extend([DocPath::item(&entry.id), DocPath::events(&entry.id)])
        }
    }
    apply(&mut s, &store, &e, &paths, None);
    assert_eq!(
        s.shared.config.board.columns,
        ["todo", "doing", "blocked", "done"]
    );
}

#[test]
fn move_menu_carries_the_index_seq_card_and_columns_from_when_it_opened() {
    let (mut s, store, _d) = common::fixture("store-v12");
    board(&mut s, &["l", "l"]);
    let shown = s.clone();
    assert!(key(&mut s, "m").is_empty());
    ops::set_columns(
        &store,
        &["other".into()],
        Expect::Hash(shown.shared.config_hash),
        "outside",
    )
    .unwrap();
    app::update(
        &mut s,
        Msg::Reloaded(Box::new(app::snapshot(&store).unwrap())),
    );
    let before = store.preview_snapshot().unwrap();
    let e = reply(&mut s, Answer::Choice(3));
    shown_move(&shown, &e, Some("blocked"), CardSlot::Top, None);
    assert_eq!(before, store.preview_snapshot().unwrap());
    apply(&mut s, &store, &e, &[], Some("changed"));
}

#[test]
fn tick_cancel_and_reopen_follow_the_card_between_halves_without_moving_it() {
    let (mut s, store, _d) = common::fixture("store-v12");
    board(&mut s, &["z"]);
    let e = key(&mut s, "Space");
    let msg = app::perform(&store, "fixture", &e[0]).unwrap();
    let e = app::update(&mut s, msg);
    let id = "01M8RQKXBG0000000000000006".parse().unwrap();
    let paths = [DocPath::item(&id), DocPath::events(&id)];
    apply(&mut s, &store, &e, &paths, None);
    let frame = app::render_to_string(&s, 40, 12);
    assert!(frame.contains("▾ Closed (1)") && frame.contains("› ● Renew"));
    board(&mut s, &["l", "G"]);
    let id = "01M8RQKZA00000000000000008".parse().unwrap();
    let paths = [DocPath::item(&id), DocPath::events(&id)];
    for cancelled in [false, true] {
        key(&mut s, "c");
        let e = key(&mut s, "y");
        assert_eq!(
            request(&e),
            &OpRequest::SetCancelled {
                id,
                cancelled,
                expect: Expect::Hash(s.shared.index.get(&id).unwrap().hash)
            }
        );
        apply(&mut s, &store, &e, &paths, None);
        assert_eq!(key(&mut s, "y"), [Effect::Copy(format!("noted:{id}"))]);
        let e = s.shared.index.get(&id).unwrap();
        assert_eq!(e.tags, ["todo"]);
        assert!(e.todo.as_ref().unwrap().rank.is_none());
        assert_eq!(
            e.todo.as_ref().unwrap().state == noted_core::TodoState::Cancelled,
            cancelled
        );
    }
}

#[test]
fn folding_selects_the_last_of_multiple_open_cards_and_the_next_op_expires_undo() {
    let (mut s, store, _d) = common::fixture("store-v12");
    board(&mut s, &["l", "z", "G"]);
    app::drive(&mut s, &store, [Msg::Key(keymap::press("L").unwrap())]);
    let mut replay = s.clone();
    app::update(
        &mut replay,
        Msg::Resize {
            width: 120,
            height: 40,
        },
    );
    key(&mut replay, ":");
    for c in "undo".chars() {
        key(&mut replay, &c.to_string());
    }
    let undone = key(&mut replay, "Enter");
    let id = shown_move(&s, &undone, Some("todo"), CardSlot::Rank(None), None);
    assert!(id.to_string().ends_with('8'));
    board(&mut s, &["z"]);
    let last = "01M8RQKVD00000000000000004";
    assert_eq!(key(&mut s, "y"), [Effect::Copy(format!("noted:{last}"))]);
    assert!(views::board::offers(&s, Action::UndoMove));
    app::drive(
        &mut s,
        &store,
        [
            Msg::Key(keymap::press("c").unwrap()),
            Msg::Key(keymap::press("y").unwrap()),
        ],
    );
    assert!(!views::board::offers(&s, Action::UndoMove));
    assert!(!app::render_to_string(&s, 120, 40).contains("U undo"));
    let before = store.preview_snapshot().unwrap();
    assert!(key(&mut s, "U").is_empty());
    assert_eq!(before, store.preview_snapshot().unwrap());
}

fn reload(s: &mut State, store: &Store) {
    app::update(s, Msg::Reloaded(Box::new(app::snapshot(store).unwrap())));
}

#[test]
fn edit_or_queued_cancel_expires_undo_before_any_reply() {
    for intervening in ["E", "c"] {
        for late_move in [false, true] {
            let (mut s, store, _dir) = common::fixture("store-v12");
            board(&mut s, &["l", "l"]);
            let move_op = key(&mut s, "L");
            let moved_id = shown_move(&s, &move_op, Some("blocked"), CardSlot::Top, None);
            let moved = app::perform(&store, "fixture", &move_op[0]).unwrap();
            if !late_move {
                app::update(&mut s, moved.clone());
            }
            reload(&mut s, &store);
            key(&mut s, "2");
            key(&mut s, "#");
            reply(&mut s, Answer::Text("hardware".into()));
            assert_eq!(views::board::offers(&s, Action::UndoMove), !late_move);
            let other = "01M8RQKWC80000000000000005".parse().unwrap();
            assert_ne!(other, moved_id);
            let note = app::Message::info("unrelated notice");
            s.shared.message = Some(note.clone());
            let mut effects = key(&mut s, intervening);
            if intervening == "c" {
                assert_eq!(views::board::offers(&s, Action::UndoMove), !late_move);
                effects = key(&mut s, "y");
                assert!(matches!(request(&effects),OpRequest::SetCancelled{id,..} if *id==other));
            } else {
                assert_eq!(
                    effects,
                    [Effect::Edit(
                        other,
                        s.shared.index.get(&other).unwrap().hash
                    )]
                );
            }
            if late_move {
                app::update(&mut s, moved);
            }
            board(&mut s, &[]);
            let before = store.preview_snapshot().unwrap();
            assert!(!views::board::offers(&s, Action::UndoMove));
            assert!(key(&mut s, "U").is_empty());
            assert_eq!(s.shared.message, Some(note));
            assert_eq!(before, store.preview_snapshot().unwrap());
            if intervening == "c" {
                apply(
                    &mut s,
                    &store,
                    &effects,
                    &[DocPath::item(&other), DocPath::events(&other)],
                    None,
                );
            } else {
                ops::update_item(
                    &store,
                    &other,
                    ops::ItemPatch {
                        title: Some("external edit".into()),
                        ..Default::default()
                    },
                    Expect::Hash(before.docs[&DocPath::item(&other)]),
                    "external",
                )
                .unwrap();
                reload(&mut s, &store);
            }
            assert_eq!(
                before.docs[&DocPath::item(&moved_id)],
                store.preview_snapshot().unwrap().docs[&DocPath::item(&moved_id)]
            );
            assert!(!views::board::offers(&s, Action::UndoMove));
        }
    }
}

#[test]
fn concurrent_rejections_preserve_each_draft_and_original_version() {
    for view in [ViewId::Board, ViewId::Items] {
        let (mut s, store, _d) = common::fixture("store-v12");
        board(&mut s, &["l"]);
        app::update(&mut s, Msg::Go(view));
        let action = if view == ViewId::Board { "N" } else { "r" };
        let mut submitted = vec![];
        for text in ["first draft", "second draft"] {
            key(&mut s, action);
            submitted.push(reply(&mut s, Answer::Text(text.into())));
        }
        key(&mut s, action);
        app::update(&mut s, Msg::Paste("third".into()));
        let active = s.prompt.clone();
        match request(&submitted[0]) {
            OpRequest::SetColumns { .. } => {
                ops::set_columns(
                    &store,
                    &["altered".into()],
                    Expect::Hash(s.shared.config_hash),
                    "outside",
                )
                .unwrap();
            }
            OpRequest::Update { id, expect, .. } => {
                ops::update_item(
                    &store,
                    id,
                    ops::ItemPatch {
                        title: Some("outside".into()),
                        ..Default::default()
                    },
                    *expect,
                    "outside",
                )
                .unwrap();
            }
            other => panic!("{other:?}"),
        }
        reload(&mut s, &store);
        let before = store.preview_snapshot().unwrap();
        for e in &submitted {
            let done = app::perform(&store, "fixture", &e[0]).unwrap();
            assert!(matches!(&done,Msg::OpDone(d) if d.result.as_ref().unwrap_err().stale));
            assert!(app::update(&mut s, done).is_empty());
            assert_eq!(s.prompt, active);
        }
        assert!(key(&mut s, "Esc").is_empty());
        for (text, original) in ["first draft", "second draft"].into_iter().zip(submitted) {
            assert!(
                matches!(&s.prompt.as_ref().unwrap().kind,PromptKind::Line{text:t,..} if t==text)
            );
            let e = key(&mut s, "Enter");
            assert_eq!(e, original);
        }
        assert!(s.prompt.is_none());
        assert_eq!(store.preview_snapshot().unwrap(), before);
    }
}

#[test]
fn first_visible_column_keeps_its_card_when_unsorted_appears() {
    let (mut s, store, _d) = common::fixture("store-v12");
    let unlabelled = "01M8RQKXBG0000000000000006".parse().unwrap();
    ops::set_labels(
        &store,
        &unlabelled,
        &["doing".into()],
        &[],
        Expect::Any,
        "outside",
    )
    .unwrap();
    reload(&mut s, &store);
    board(&mut s, &[]);
    assert!(app::render_to_string(&s, 40, 12).contains("Board · todo"));
    let original = [Effect::Copy("noted:01M8RQKTDR0000000000000003".into())];
    ops::set_labels(
        &store,
        &unlabelled,
        &[],
        &["doing".into()],
        Expect::Any,
        "outside",
    )
    .unwrap();
    reload(&mut s, &store);
    assert!(app::render_to_string(&s, 40, 12).contains("Board · todo"));
    assert_eq!(key(&mut s, "y"), original);
    let e = key(&mut s, "Enter");
    let [Effect::LoadItem(id)] = e.as_slice() else {
        panic!()
    };
    assert_eq!(original, [Effect::Copy(format!("noted:{id}"))]);
}

#[test]
fn restoring_a_removed_column_keeps_the_chosen_fallback_card() {
    let (mut s, store, _d) = common::fixture("store-v12");
    board(&mut s, &["l", "l", "C"]);
    let names = s.shared.config.board.columns.clone();
    let hash = s.shared.config_hash;
    ops::set_columns(
        &store,
        &["done".into(), "todo".into(), "blocked".into()],
        Expect::Hash(hash),
        "outside",
    )
    .unwrap();
    reload(&mut s, &store);
    assert!(app::render_to_string(&s, 80, 24).contains("Board · Unsorted"));
    let e = reply(&mut s, Answer::Text("#abcdef".into()));
    assert!(
        matches!(request(&e),OpRequest::DefineLabel{name,expect,..} if name=="doing"&&*expect==Expect::Hash(hash))
    );
    apply(&mut s, &store, &e, &[], Some("changed"));
    key(&mut s, "Esc");
    key(&mut s, "j");
    let original = key(&mut s, "y");
    ops::set_columns(
        &store,
        &names,
        Expect::Hash(s.shared.config_hash),
        "outside",
    )
    .unwrap();
    reload(&mut s, &store);
    assert!(app::render_to_string(&s, 40, 12).contains("Board · Unsorted"));
    assert_eq!(key(&mut s, "y"), original);
}
