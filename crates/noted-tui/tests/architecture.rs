mod common;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use noted_core::{
    Expect,
    ops::{self, DeleteMode, NewItem, Placement},
};
use noted_tui::{
    Effect, Msg, State, ViewId,
    app::{ObservedIndex, OpRequest, SyncIndicator, drive, perform, snapshot},
    widgets::prompt::{Prompt, PromptKind},
    worker::Job,
};

fn key(code: KeyCode) -> Msg {
    Msg::Key(KeyEvent::new(code, KeyModifiers::NONE))
}

#[test]
fn script_switches_views_answers_prompt_and_quits() {
    let (mut state, store, _dir) = common::fixture("store-basic");
    let send = |s: &mut State, code| assert!(drive(s, &store, [key(code)]).is_empty());
    send(&mut state, KeyCode::Char('2'));
    assert_eq!(state.view, ViewId::Todos);
    send(&mut state, KeyCode::Char('?'));
    assert_eq!(state.view, ViewId::Help);
    send(&mut state, KeyCode::Esc);
    assert_eq!(state.view, ViewId::Todos);
    state.prompt = Some(Prompt::line(ViewId::Todos, "test", "title", "é"));
    send(&mut state, KeyCode::Left);
    send(&mut state, KeyCode::Char('q'));
    assert!(!state.quit);
    assert!(matches!(
        &state.prompt.as_ref().unwrap().kind,
        PromptKind::Line { text, cursor: 1 } if text == "qé"
    ));
    send(&mut state, KeyCode::Enter);
    assert!(state.prompt.is_none());
    send(&mut state, KeyCode::Char('q'));
    assert!(state.quit);
}

#[test]
fn manual_sync_is_independent_of_auto_sync() {
    let (mut state, store, _dir) = common::fixture("store-basic");
    let sync_key = key(KeyCode::Char('u'));
    assert!(drive(&mut state, &store, [sync_key.clone()]).is_empty());
    assert_eq!(state.shared.sync, SyncIndicator::NoRemote);
    state.shared.sync = SyncIndicator::Unknown;
    assert!(state.shared.auto_sync_interval.is_none());
    assert_eq!(
        drive(&mut state, &store, [sync_key]),
        [Effect::Job(Job::Sync)]
    );
}

#[test]
fn tree_actions_keep_the_index_that_prompted_the_choice() {
    let (mut state, store, _dir) = common::fixture("store-basic");
    let observed = ObservedIndex(state.shared.index.clone());
    let parent = observed.0.roots()[0];
    let child = observed.0.children(&parent)[0];
    let other = observed.0.roots()[1];
    ops::move_item(
        &store,
        &observed.0,
        &child,
        Placement::Last(Some(other)),
        Expect::Hash(observed.0.get(&child).unwrap().hash),
        "other",
    )
    .unwrap();
    drive(
        &mut state,
        &store,
        [Msg::Reloaded(Box::new(snapshot(&store).unwrap()))],
    );
    let seq = store.head_seq();
    for request in [
        OpRequest::Create(
            observed.clone(),
            NewItem {
                title: "Sibling".into(),
                place: Placement::After(child),
                ..Default::default()
            },
        ),
        OpRequest::Move {
            observed: observed.clone(),
            id: parent,
            to: Placement::After(child),
            expect: Expect::Hash(observed.0.get(&parent).unwrap().hash),
        },
        OpRequest::Delete {
            observed,
            id: other,
            mode: DeleteMode::Subtree,
        },
    ] {
        let effect = Effect::Op {
            owner: ViewId::Tree,
            request: Box::new(request),
        };
        let Some(Msg::OpDone(done)) = perform(&store, &state.shared.actor, &effect) else {
            panic!("missing op result")
        };
        let err = done.result.unwrap_err();
        assert!(err.stale);
        assert!(err.message.contains(&child.to_string()), "{}", err.message);
    }
    assert_eq!(store.head_seq(), seq);
}
