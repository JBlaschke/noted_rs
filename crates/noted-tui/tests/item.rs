#[cfg(unix)]
#[path = "../../../tests/archive_history.rs"]
mod archive_history;
mod common;

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use noted_core::{DocPath, Expect, ItemId, Kind, StageStatus, Store, ops};
use noted_tui::{
    Effect, Msg, State,
    app::{drive, perform, render_to_string, snapshot, update},
};

const TODO: &str = "01M9SY6DNV";
const NOTE: &str = "01M6DPMPN2";
const T1: &str = "01M8RQKSEG";
const T3: &str = "01M8RQKVD0";
const T5: &str = "01M8RQKXBG";

fn documents(store: &Store) -> std::collections::BTreeMap<DocPath, noted_core::Hash> {
    store.list().unwrap().into_iter().collect()
}

fn journal(dir: &tempfile::TempDir) -> Vec<u8> {
    std::fs::read(dir.path().join(".noted/changes.jsonl")).unwrap()
}

fn move_to(state: &mut State, store: &Store, id: ItemId, place: ops::Placement) {
    ops::move_item(
        store,
        &state.shared.index,
        &id,
        place,
        Expect::Hash(state.shared.index.get(&id).unwrap().hash),
        "fixture",
    )
    .unwrap();
    drive(state, store, [reload(store)]);
}

fn item_key(state: &mut State, key: &str) -> Option<Vec<Effect>> {
    noted_tui::views::item::handle(state, &Msg::Key(noted_tui::keymap::press(key).unwrap()))
}

#[test]
fn tracker_frames() {
    let (mut state, store, _dir) = common::fixture("store-v12");
    for (name, prefix) in [("t1", T1), ("t3", T3), ("linked", T1)] {
        let id = open(&mut state, &store, prefix);
        if name == "linked" {
            let child = state.shared.index.resolve(T5).unwrap();
            move_to(&mut state, &store, child, ops::Placement::Last(Some(id)));
        }
        let mut frames = String::new();
        for (w, h) in [(120, 40), (80, 24), (40, 12)] {
            for mode in ["colour", "plain", "ascii"] {
                state.shared.theme.ascii = mode == "ascii";
                state.shared.theme.no_color = mode == "plain";
                drive(
                    &mut state,
                    &store,
                    [Msg::Resize {
                        width: w,
                        height: h,
                    }],
                );
                let frame = render_to_string(&state, w, h);
                let styles = noted_tui::app::render_styled(&state, w, h);
                if mode == "plain" {
                    assert!(styles.lines().all(|s| s.contains("Reset/Reset")));
                }
                if mode == "ascii" {
                    assert!(frame.is_ascii());
                }
                if name == "t1" && mode == "colour" && w == 120 {
                    assert!(
                        styles
                            .lines()
                            .any(|s| s.contains("printf") && !s.contains("Reset/Reset")),
                        "{styles}"
                    );
                }
                frames.push_str(&format!("{mode} {w}x{h}\n{frame}\n\n"));
            }
        }
        insta::assert_snapshot!(format!("tracker_{name}"), frames);
    }
}

#[test]
fn linked_navigation_uses_visible_ids_and_restores_focus() {
    let (mut state, store, dir) = common::fixture("store-v12");
    let parent = open(&mut state, &store, T1);
    let child = state.shared.index.resolve(T5).unwrap();
    move_to(
        &mut state,
        &store,
        child,
        ops::Placement::Last(Some(parent)),
    );
    keys(&mut state, &store, "k");
    let other = state.shared.index.resolve(T3).unwrap();
    move_to(&mut state, &store, other, ops::Placement::Before(child));
    let before = (documents(&store), journal(&dir));
    for key in ["Space", "s", "n", "e", "r", "d", "J", "K"] {
        assert!(item_key(&mut state, key).is_none(), "{key}");
        let action = noted_tui::keymap::action(
            noted_tui::ViewId::Item,
            noted_tui::keymap::press(key).unwrap(),
        )
        .unwrap();
        assert!(!noted_tui::views::item::offers(&state, action));
    }
    keys(&mut state, &store, "a\x1b\n");
    assert_eq!(
        keys(&mut state, &store, "y"),
        [Effect::Copy(format!("noted:{child}"))]
    );
    keys(&mut state, &store, "j\n");
    assert_eq!(
        keys(&mut state, &store, "y"),
        [Effect::Copy(format!("noted:{parent}"))]
    );
    keys(&mut state, &store, "\x1b\x1b\n");
    assert_eq!(
        keys(&mut state, &store, "y"),
        [Effect::Copy(format!("noted:{child}"))]
    );
    assert_eq!((documents(&store), journal(&dir)), before);
}

#[test]
fn worker_refuses_waiting_and_cycle_and_allows_effective_reset() {
    let (mut state, store, dir) = common::fixture("store-v12");
    open(&mut state, &store, T1);
    let before = (documents(&store), journal(&dir));
    keys(&mut state, &store, "jj ");
    assert_eq!(
        state.shared.message.as_ref().unwrap().text,
        "stage Send welcome mail waits for Provision Slurm account"
    );
    keys(&mut state, &store, "ggn \n");
    let msg = &state.shared.message.as_ref().unwrap().text;
    assert!(
        msg.contains("stage cycle:")
            && msg.contains("Request Okta PAM OPA")
            && msg.contains("Provision Slurm account"),
        "{msg}"
    );
    assert_eq!((documents(&store), journal(&dir)), before);
    assert_eq!(state.prompt.as_ref().unwrap().tag, "needs");
    keys(&mut state, &store, "\x1b");
    let id = open(&mut state, &store, T3);
    keys(&mut state, &store, "jsk\n");
    assert_eq!(
        ops::load_item(&store, &id).unwrap().0.todo.unwrap().stages[1].status,
        StageStatus::NotStarted
    );
    let after = documents(&store);
    assert_eq!(
        after.keys().collect::<Vec<_>>(),
        before.0.keys().collect::<Vec<_>>()
    );
    assert_eq!(
        after
            .iter()
            .filter(|(p, h)| before.0.get(p) != Some(h))
            .map(|(p, _)| p.clone())
            .collect::<std::collections::BTreeSet<_>>(),
        [DocPath::item(&id), DocPath::events(&id)].into()
    );
}

#[test]
fn edits_use_the_presented_hash_even_after_an_external_write() {
    use noted_tui::app::{OpRequest, TextTarget};
    let (mut state, store, dir) = common::fixture("store-v12");
    let id = open(&mut state, &store, T1);
    let hash = state.shared.index.get(&id).unwrap().hash;
    ops::set_stage(
        &store,
        &id,
        "s20002",
        StageStatus::Done,
        Expect::Hash(hash),
        "phone",
    )
    .unwrap();
    let before = (documents(&store), journal(&dir));
    for (script, expected) in [
        (
            "",
            TextTarget::StageNote {
                id,
                stage: "s20001".into(),
            },
        ),
        (
            "\t",
            TextTarget::ResourceNote {
                id,
                resource: "ref001".into(),
            },
        ),
    ] {
        keys(&mut state, &store, script);
        let effects = item_key(&mut state, "e").unwrap();
        assert!(
            matches!(&effects[..],[Effect::Msg(msg)] if matches!(&**msg,Msg::OpenText{target,hash:h} if **target==expected && *h==hash))
        );
    }
    keys(&mut state, &store, "gjjn ");
    let effects = update(
        &mut state,
        Msg::Key(noted_tui::keymap::press("Enter").unwrap()),
    );
    assert!(
        matches!(&effects[..],[Effect::Op{request,..}] if matches!(request.as_ref(),OpRequest::EditStages{id:i,expect,edit:ops::StagesEdit::SetNeeds{stage,needs}} if *i==id && *expect==Expect::Hash(hash) && stage=="s20003" && needs==&["s20002"]))
    );
    let reply = perform(&store, "test", &effects[0]).unwrap();
    assert!(matches!(&reply,Msg::OpDone(done) if done.result.is_err()));
    assert!(update(&mut state, reply).is_empty());
    assert_eq!((documents(&store), journal(&dir)), before);
}

#[test]
fn hidden_selection_falls_back_to_stage_and_overflow_opens_the_ninth_child() {
    let (mut state, store, dir) = common::fixture("store-v12");
    let parent = open(&mut state, &store, T1);
    let child = state.shared.index.resolve(T5).unwrap();
    move_to(
        &mut state,
        &store,
        child,
        ops::Placement::Last(Some(parent)),
    );
    keys(&mut state, &store, "k");
    for i in 0..8 {
        ops::create_item(
            &store,
            &state.shared.index,
            ops::NewItem {
                title: format!("child {i}"),
                place: ops::Placement::Before(child),
                kind: Kind::Todo,
                workflow: Some("simple".into()),
                ..Default::default()
            },
            "fixture",
        )
        .unwrap();
        drive(&mut state, &store, [reload(&store)]);
    }
    let before = (documents(&store), journal(&dir));
    assert!(
        matches!(item_key(&mut state,"e").as_deref(),Some([Effect::Msg(msg)]) if matches!(msg.as_ref(),Msg::OpenText{target,..} if matches!(target.as_ref(),noted_tui::app::TextTarget::StageNote{stage,..} if stage=="s20001")))
    );
    drive(
        &mut state,
        &store,
        [Msg::Resize {
            width: 40,
            height: 12,
        }],
    );
    keys(&mut state, &store, "k");
    assert!(render_to_string(&state, 40, 12).contains("› +1 more children"));
    keys(&mut state, &store, "\n");
    let screen = render_to_string(&state, 40, 12);
    assert!(
        screen.contains("Children 9")
            && screen
                .lines()
                .any(|l| l.contains('›') && l.contains("child 0")),
        "{screen}"
    );
    keys(&mut state, &store, "jjjjjjjj\n");
    assert_eq!(
        keys(&mut state, &store, "y"),
        [Effect::Copy(format!("noted:{child}"))]
    );
    assert_eq!((documents(&store), journal(&dir)), before);
}

#[test]
fn command_section_replays_every_available_binding_on_each_panel() {
    use noted_tui::{
        app::available,
        keymap::{self, Scope},
        views::item,
    };
    let (mut state, store, _dir) = common::fixture("store-basic");
    open(&mut state, &store, TODO);
    for _ in ["Stages", "Body", "Children", "Links", "Resources"] {
        let entries = available(&state);
        for (i, b) in entries.iter().enumerate() {
            let key = keymap::available(&state)
                .into_iter()
                .find(|(other, _)| std::ptr::eq(*other, *b))
                .unwrap()
                .1;
            let msg = || Msg::Key(keymap::press(key).unwrap());
            if matches!(b.scope, Scope::Views(_)) {
                assert!(item::offers(&state, b.action));
                assert!(item::handle(&mut state.clone(), &msg()).is_some(), "{key}");
            }
            let mut direct = state.clone();
            let expected = update(&mut direct, msg());
            let mut replay = state.clone();
            update(&mut replay, Msg::Key(keymap::press(":").unwrap()));
            for _ in 0..i {
                update(&mut replay, Msg::Key(keymap::press("Down").unwrap()));
            }
            assert_eq!(
                update(&mut replay, Msg::Key(keymap::press("Enter").unwrap())),
                expected,
                "{key}"
            );
            assert_eq!(replay.prompt, direct.prompt, "{key}");
            assert_eq!(
                render_to_string(&replay, 80, 32),
                render_to_string(&direct, 80, 32),
                "{key}"
            );
        }
        keys(&mut state, &store, "\t");
    }
}

#[test]
fn child_todo_cancel_reopen_and_needs_save_use_the_selected_item() {
    let (mut state, store, dir) = common::fixture("store-v12");
    let id = open(&mut state, &store, T1);
    let before = (documents(&store), journal(&dir));
    keys(&mut state, &store, "cnT\x1b");
    assert_eq!((documents(&store), journal(&dir)), before);
    keys(&mut state, &store, "cy");
    assert_eq!(
        ops::load_item(&store, &id).unwrap().0.todo.unwrap().state,
        noted_core::TodoState::Cancelled
    );
    keys(&mut state, &store, "cyjjn \n");
    let todo = ops::load_item(&store, &id).unwrap().0.todo.unwrap();
    assert_ne!(todo.state, noted_core::TodoState::Cancelled);
    assert_eq!(todo.stages[2].needs, ["s20002"]);
    keys(&mut state, &store, "T\nNew child\n");
    let child = state
        .shared
        .index
        .get(&state.shared.index.children(&id)[0])
        .unwrap();
    assert_eq!(
        (child.kind, child.title.as_str()),
        (Kind::Todo, "New child")
    );
}

#[test]
fn item_mutations_carry_the_displayed_revision_through_refusal() {
    use noted_tui::app::OpRequest;
    let (mut base, store, dir) = common::fixture("store-v12");
    let id = open(&mut base, &store, T1);
    let hash = base.shared.index.get(&id).unwrap().hash;
    let expect = Expect::Hash(hash);
    ops::set_stage(&store, &id, "s20002", StageStatus::Done, expect, "phone").unwrap();
    let before = (documents(&store), journal(&dir));
    let stage = "s20002".to_owned();
    let edit = |edit| OpRequest::EditStages { id, expect, edit };
    let status = |status| OpRequest::SetStage {
        id,
        expect,
        stage: stage.clone(),
        status,
    };
    let cases = [
        ("j", "Space", status(StageStatus::Done)),
        ("jsk", "Enter", status(StageStatus::NotStarted)),
        (
            "jaPlan",
            "Enter",
            edit(ops::StagesEdit::Add {
                name: "Plan".into(),
                after: Some(stage.clone()),
            }),
        ),
        (
            "jr new",
            "Enter",
            edit(ops::StagesEdit::Rename {
                stage: stage.clone(),
                name: "Provision Slurm account new".into(),
            }),
        ),
        (
            "jd",
            "y",
            edit(ops::StagesEdit::Remove {
                stage: stage.clone(),
            }),
        ),
        (
            "j",
            "K",
            edit(ops::StagesEdit::Move {
                stage: stage.clone(),
                to: 0,
            }),
        ),
        (
            "j",
            "J",
            edit(ops::StagesEdit::Move {
                stage: stage.clone(),
                to: 2,
            }),
        ),
        (
            "# review",
            "Enter",
            OpRequest::SetLabels {
                id,
                expect,
                add: vec!["review".into()],
                remove: vec![],
            },
        ),
        (
            "c",
            "y",
            OpRequest::SetCancelled {
                id,
                expect,
                cancelled: true,
            },
        ),
    ];
    for (script, key, expected) in cases {
        let mut state = base.clone();
        keys(&mut state, &store, script);
        let effects = update(&mut state, Msg::Key(noted_tui::keymap::press(key).unwrap()));
        assert!(
            matches!(&effects[..],[Effect::Op{request,..}] if **request==expected),
            "{script} {key}: {effects:?}"
        );
        let reply = perform(&store, "sample", &effects[0]).unwrap();
        assert!(matches!(&reply,Msg::OpDone(done) if done.result.is_err()));
        assert!(update(&mut state, reply).is_empty());
        drive(&mut state, &store, [reload(&store)]);
        assert_eq!((documents(&store), journal(&dir)), before);
        if key == "Enter" {
            assert!(state.prompt.is_some(), "lost draft for {script}");
        }
    }
}

#[test]
fn tracker_counts_the_bend_and_child_against_the_cap_and_shows_zero_progress() {
    use noted_core::{Stage, limits::GRAPH_MAX_NODES};
    let (mut state, store, dir) = common::fixture("store-v12");
    let parent = open(&mut state, &store, T1);
    let child = state.shared.index.resolve(T5).unwrap();
    move_to(
        &mut state,
        &store,
        child,
        ops::Placement::Last(Some(parent)),
    );
    let (mut host, hash) = ops::load_item(&store, &parent).unwrap();
    let stages = &mut host.todo.as_mut().unwrap().stages;
    // T1 has one long prerequisite edge. That bend alone fills its final local slot.
    for i in stages.len()..GRAPH_MAX_NODES - 1 {
        let mut stage = Stage::new("independent");
        stage.id = format!("z{i:05}");
        stages.push(stage);
    }
    assert!(noted_core::graph::layout(stages, false, 0).is_some());
    ops::save_edited_item(&store, &parent, &host.to_bytes(), hash, "sample").unwrap();
    let (mut stageless, _) = ops::load_item(&store, &child).unwrap();
    stageless.todo.as_mut().unwrap().stages.clear();
    std::fs::write(
        dir.path().join(DocPath::item(&child).as_str()),
        stageless.to_bytes(),
    )
    .unwrap();
    drop(store);
    let store = Store::open(dir.path()).unwrap();
    drive(&mut state, &store, [reload(&store)]);
    let before = (documents(&store), journal(&dir));
    let frame = render_to_string(&state, 120, 40);
    assert!(
        frame.contains("Too many dependencies to draw; the list shows them all.")
            && frame
                .lines()
                .any(|l| l.contains("Child: Renew the TLS") && l.contains("0/0")),
        "{frame}"
    );
    keys(&mut state, &store, "k\n");
    let frame = render_to_string(&state, 120, 40);
    assert!(
        frame
            .lines()
            .any(|l| l.contains("› Parent:") && l.contains(&format!("1/{}", GRAPH_MAX_NODES - 1))),
        "{frame}"
    );
    keys(&mut state, &store, "\n");
    assert_eq!(
        keys(&mut state, &store, "y"),
        [Effect::Copy(format!("noted:{parent}"))]
    );
    assert_eq!((documents(&store), journal(&dir)), before);
}

#[test]
fn reload_reconciles_the_selected_relation_before_the_detail_reply() {
    use noted_tui::{keymap::Action, views::item};
    for becomes_note in [false, true] {
        let (mut state, store, dir) = common::fixture("store-v12");
        let parent = open(&mut state, &store, T1);
        let child = state.shared.index.resolve(T5).unwrap();
        move_to(
            &mut state,
            &store,
            child,
            ops::Placement::Last(Some(parent)),
        );
        keys(&mut state, &store, "k");
        let (mut child_item, hash) = ops::load_item(&store, &child).unwrap();
        if becomes_note {
            child_item.kind = Kind::Note;
            child_item.todo = None;
            ops::save_edited_item(&store, &child, &child_item.to_bytes(), hash, "sample").unwrap();
        } else {
            ops::move_item(
                &store,
                &state.shared.index,
                &child,
                ops::Placement::Last(None),
                Expect::Hash(hash),
                "sample",
            )
            .unwrap();
        }
        let before = (documents(&store), journal(&dir));
        assert_eq!(
            update(&mut state, reload(&store)),
            [Effect::LoadItem(parent)]
        );
        let frame = render_to_string(&state, 80, 32);
        assert!(frame.contains("› ● Request Okta") && !frame.contains("Child:"));
        assert!(!item::offers(&state, Action::Open) && item::offers(&state, Action::EditNeeds));
        assert!(keys(&mut state, &store, "\n").is_empty());
        assert_eq!(
            keys(&mut state, &store, "y"),
            [Effect::Copy(format!("noted:{parent}"))]
        );
        assert_eq!((documents(&store), journal(&dir)), before);
    }
}

#[test]
fn reversed_rejections_wait_for_the_current_prompt_then_restore_the_original_requests() {
    let (mut state, store, dir) = common::fixture("store-v12");
    let id = open(&mut state, &store, T1);
    let hash = state.shared.index.get(&id).unwrap().hash;
    ops::set_stage(
        &store,
        &id,
        "s20002",
        StageStatus::Done,
        Expect::Hash(hash),
        "sample",
    )
    .unwrap();
    let enter = || Msg::Key(noted_tui::keymap::press("Enter").unwrap());
    keys(&mut state, &store, "r first draft");
    let rename = update(&mut state, enter());
    keys(&mut state, &store, "# second");
    let labels = update(&mut state, enter());
    keys(&mut state, &store, "Achild draft");
    let child_prompt = state.prompt.clone();
    drive(&mut state, &store, [reload(&store)]);
    let before = (documents(&store), journal(&dir));
    for request in [&labels, &rename] {
        let reply = perform(&store, "sample", &request[0]).unwrap();
        assert!(matches!(&reply,Msg::OpDone(d) if d.result.as_ref().unwrap_err().stale));
        assert!(update(&mut state, reply).is_empty());
        assert_eq!(state.prompt, child_prompt);
    }
    keys(&mut state, &store, "\x1b");
    for (tag, expected) in [("tags", labels), ("rename", rename)] {
        assert_eq!(state.prompt.as_ref().unwrap().tag, tag);
        assert_eq!(update(&mut state, enter()), expected);
    }
    assert_eq!((documents(&store), journal(&dir)), before);
}

#[test]
fn last_parent_selection_keeps_its_wrapped_progress_in_the_viewport() {
    let (mut state, store, dir) = common::fixture("store-v12");
    let parent = open(&mut state, &store, T1);
    let child = state.shared.index.resolve(T5).unwrap();
    move_to(
        &mut state,
        &store,
        child,
        ops::Placement::Last(Some(parent)),
    );
    let (mut item, hash) = ops::load_item(&store, &child).unwrap();
    item.todo
        .as_mut()
        .unwrap()
        .stages
        .extend((0..8).map(|i| noted_core::Stage::new(&format!("extra {i}"))));
    ops::save_edited_item(&store, &child, &item.to_bytes(), hash, "sample").unwrap();
    drive(
        &mut state,
        &store,
        [
            reload(&store),
            Msg::Resize {
                width: 40,
                height: 12,
            },
            Msg::OpenItem(child),
        ],
    );
    let before = (documents(&store), journal(&dir));
    // `G` now ends in the Resources panel, which is always drawn and holds the last row; one
    // `S-Tab` goes back to the Parent row, the last of the Stages panel.
    keys(&mut state, &store, "G\u{b}");
    let frame = render_to_string(&state, 40, 12);
    assert!(
        frame.contains("› Parent:") && frame.contains("in progress 1/3"),
        "{frame}"
    );
    keys(&mut state, &store, "\n");
    assert_eq!(
        keys(&mut state, &store, "y"),
        [Effect::Copy(format!("noted:{parent}"))]
    );
    assert_eq!((documents(&store), journal(&dir)), before);
}

fn requested_blob(effects: Vec<Effect>) -> (u64, noted_core::Hash) {
    let [Effect::Job(noted_tui::worker::Job::OpenBlob { request, hash })] = effects.as_slice()
    else {
        panic!("expected archive preview: {effects:?}")
    };
    (*request, *hash)
}

fn open(state: &mut State, store: &Store, prefix: &str) -> ItemId {
    let id = state.shared.index.resolve(prefix).unwrap();
    drive(
        state,
        store,
        [
            Msg::Resize {
                width: 80,
                height: 32,
            },
            Msg::OpenItem(id),
        ],
    );
    id
}

fn keys(state: &mut State, store: &Store, script: &str) -> Vec<Effect> {
    drive(
        state,
        store,
        script.chars().map(|c| {
            Msg::Key(KeyEvent::new(
                match c {
                    '\n' => KeyCode::Enter,
                    '\t' => KeyCode::Tab,
                    '\u{b}' => KeyCode::BackTab,
                    '\x1b' => KeyCode::Esc,
                    _ => KeyCode::Char(c),
                },
                KeyModifiers::NONE,
            ))
        }),
    )
}

fn reload(store: &Store) -> Msg {
    Msg::Reloaded(Box::new(snapshot(store).unwrap()))
}

#[test]
fn archived_copy_opens_as_readable_terminal_text_and_returns_to_the_original() {
    use noted_tui::worker::{Job, Jobs, StoreJobs};
    let (mut state, store, _dir) = common::fixture("store-basic");
    open(&mut state, &store, TODO);
    let actions = keys(&mut state, &store, "\t\t\t\tjo");
    let (request, hash) = requested_blob(actions);
    let mut worker = StoreJobs::new(store.clone(), "fixture");
    let ready = worker.run(
        Job::OpenBlob { request, hash },
        &std::sync::mpsc::channel().0,
    );
    assert!(drive(&mut state, &store, [ready]).is_empty());
    let page = render_to_string(&state, 80, 32);
    assert!(page.contains("archive preview") && page.contains("A stand-in for an archived copy"));
    assert!(!page.contains("font-family") && !page.contains("<p>"));
    drive(
        &mut state,
        &store,
        [Msg::Resize {
            width: 32,
            height: 4,
        }],
    );
    keys(&mut state, &store, "jjj");
    drive(
        &mut state,
        &store,
        [Msg::Key(KeyEvent::new(KeyCode::End, KeyModifiers::NONE))],
    );
    assert!(render_to_string(&state, 32, 4).contains("account=p0042"));
    assert!(matches!(
        keys(&mut state, &store, "\x1bko").as_slice(),
        [Effect::OpenUrl(_)]
    ));
}

#[test]
fn end_reaches_final_archive_row_above_wrapped_export_error() {
    use noted_tui::worker::{Job, Jobs, StoreJobs};
    let (mut state, store, _dir) = common::fixture("store-basic");
    open(&mut state, &store, TODO);
    let actions = keys(&mut state, &store, "\t\t\t\tjo");
    let (request, hash) = requested_blob(actions);
    let mut worker = StoreJobs::new(store.clone(), "fixture");
    let tx = std::sync::mpsc::channel().0;
    drive(
        &mut state,
        &store,
        [
            worker.run(Job::OpenBlob { request, hash }, &tx),
            Msg::Resize {
                width: 32,
                height: 7,
            },
        ],
    );
    // The store name is visible on the bottom status line when it fits.
    state.shared.store_name = "資料集資料集資料集".into();
    let end = Msg::Key(KeyEvent::new(KeyCode::End, KeyModifiers::NONE));
    drive(&mut state, &store, [end.clone()]);
    assert!(render_to_string(&state, 32, 7).contains("account=p0042"));
    assert!(
        render_to_string(&state, 80, 24)
            .lines()
            .last()
            .unwrap()
            .contains("資料集資料集資料集")
    );
    let exports = tempfile::tempdir().unwrap();
    let dest = exports.path().join("existing");
    std::fs::write(&dest, b"original").unwrap();
    let effects = keys(&mut state, &store, &format!("s{}\n", dest.display()));
    let [Effect::Job(save)] = effects.as_slice() else {
        panic!("missing export")
    };
    let failed = worker.run(save.clone(), &tx);
    assert!(matches!(failed, Msg::BlobSaved(Err(_))));
    drive(&mut state, &store, [failed, end]);
    let screen = render_to_string(&state, 32, 7);
    assert!(state.shared.message.as_ref().unwrap().error);
    assert!(
        !screen.contains("資料集資料集資料集")
            && screen.lines().any(|row| row.starts_with("! "))
            && !screen.contains("m: read error details"),
        "{screen}"
    );
    assert!(screen.contains("account=p0042"), "{screen}");
    assert_eq!(std::fs::read(dest).unwrap(), b"original");
}

#[test]
fn narrow_preview_and_save_keep_the_full_recovery_error_readable() {
    use noted_tui::worker::{Job, Jobs, StoreJobs};
    let (mut state, store, _dir) = common::fixture("store-basic");
    let id = open(&mut state, &store, TODO);
    let path: String = (0..24).map(|i| format!("/資料-{i:02}-fixture")).collect();
    let error = format!("draft retained at {path}/original.md");
    state.shared.store_name = "fixture".into();
    drive(
        &mut state,
        &store,
        [
            Msg::Edited {
                id,
                result: Err(error.clone()),
            },
            Msg::Resize {
                width: 80,
                height: 24,
            },
        ],
    );
    let (request, hash) = requested_blob(keys(&mut state, &store, "\t\t\t\tjo"));
    let mut jobs = StoreJobs::new(store.clone(), "fixture");
    let tx = std::sync::mpsc::channel().0;
    drive(
        &mut state,
        &store,
        [jobs.run(Job::OpenBlob { request, hash }, &tx)],
    );
    let wide = render_to_string(&state, 80, 24);
    assert!(wide.contains("archive preview") && wide.contains("original.md"));
    drive(
        &mut state,
        &store,
        [Msg::Resize {
            width: 32,
            height: 7,
        }],
    );
    let narrow = render_to_string(&state, 32, 7);
    assert!(
        narrow.contains("s save")
            && narrow.contains("sacctmgr")
            && narrow.contains("m: read error details"),
        "{narrow}"
    );
    let end = Msg::Key(KeyEvent::new(KeyCode::End, KeyModifiers::NONE));
    drive(&mut state, &store, [end.clone()]);
    let at_end = render_to_string(&state, 32, 7);
    assert!(at_end.contains("account=p0042"));

    keys(&mut state, &store, "m");
    // Read the visible rows, then the newly revealed row after each scroll, just as a reader can.
    let mut page = render_to_string(&state, 32, 7);
    assert!(page.contains("j/k scroll") && page.contains("back to archive"));
    let mut read: String = page.lines().skip(1).take(5).collect();
    loop {
        keys(&mut state, &store, "j");
        let next = render_to_string(&state, 32, 7);
        if page == next {
            break;
        }
        read.push_str(next.lines().nth(5).unwrap());
        page = next;
    }
    assert!(read.contains(&error), "{read}");
    keys(&mut state, &store, "\x1b");
    assert_eq!(render_to_string(&state, 32, 7), at_end);

    keys(&mut state, &store, "s");
    assert!(render_to_string(&state, 32, 7).contains("save raw archive as"));
    let exports = tempfile::tempdir().unwrap();
    let dest = exports.path().join("recovered.html");
    let effects = keys(&mut state, &store, &format!("{}\n", dest.display()));
    let [Effect::Job(save)] = effects.as_slice() else {
        panic!("missing export")
    };
    for expected_success in [true, false] {
        let result = jobs.run(save.clone(), &tx);
        assert!(matches!(&result, Msg::BlobSaved(outcome) if outcome.is_ok() == expected_success));
        drive(&mut state, &store, [result]);
        assert_eq!(noted_core::Hash::of(&std::fs::read(&dest).unwrap()), hash);
        assert_eq!(state.shared.message.as_ref().unwrap().text, error);
        keys(&mut state, &store, "m");
        drive(&mut state, &store, [end.clone()]);
        assert!(
            render_to_string(&state, 32, 7)
                .replace('\n', "")
                .contains("original.md")
        );
        keys(&mut state, &store, "m");
        assert!(render_to_string(&state, 32, 7).contains("account=p0042"));
    }
}

#[test]
fn newer_open_wins_even_when_an_older_request_finishes_first() {
    let (mut state, store, _dir) = common::fixture("store-basic");
    let id = state.shared.index.resolve(TODO).unwrap();
    let (item, version) = ops::load_item(&store, &id).unwrap();
    let second = store.put_blob(b"second fixture").unwrap();
    ops::set_archive(
        &store,
        &id,
        &item.resources[1].id,
        &second,
        None,
        Expect::Hash(version),
        "fixture",
    )
    .unwrap();
    drive(&mut state, &store, [reload(&store)]);
    open(&mut state, &store, TODO);
    let (first, hash) = requested_blob(keys(&mut state, &store, "\t\t\t\tjo"));
    let (next, selected) = requested_blob(keys(&mut state, &store, "jjo"));
    assert_ne!(hash, second);
    assert_eq!(selected, second);
    let (latest, _) = requested_blob(keys(&mut state, &store, "o"));
    let before = render_to_string(&state, 80, 32);
    drive(
        &mut state,
        &store,
        [
            Msg::BlobOpened {
                request: first,
                result: Ok("earlier archive".into()),
            },
            Msg::BlobOpened {
                request: next,
                result: Err("earlier failure".into()),
            },
        ],
    );
    assert_eq!(render_to_string(&state, 80, 32), before);
    drive(
        &mut state,
        &store,
        [Msg::BlobOpened {
            request: latest,
            result: Ok("latest archive".into()),
        }],
    );
    assert!(render_to_string(&state, 80, 32).contains("latest archive"));
}

#[test]
fn late_open_leaves_navigation_prompt_and_recovery_message_alone() {
    // Completion changes only the busy indicator at the right of the bottom status line.
    fn after_fetch(frame: &str) -> String {
        let (rest, status) = frame.rsplit_once('\n').unwrap();
        let idle = status.strip_suffix("⠋ fetching").unwrap().trim_end();
        format!("{rest}\n{idle}")
    }
    let (mut state, store, _dir) = common::fixture("store-basic");
    let id = open(&mut state, &store, TODO);
    let (request, _) = requested_blob(keys(&mut state, &store, "\t\t\t\tjo"));
    keys(&mut state, &store, "Anew title");
    assert!(state.prompt.is_some());
    let before = render_to_string(&state, 80, 32);
    drive(
        &mut state,
        &store,
        [Msg::BlobOpened {
            request,
            result: Ok("late archive".into()),
        }],
    );
    assert_eq!(render_to_string(&state, 80, 32), after_fetch(&before));
    keys(&mut state, &store, "\x1b");
    let (request, _) = requested_blob(keys(&mut state, &store, "o"));
    keys(&mut state, &store, "/query");
    let search = render_to_string(&state, 80, 32);
    drive(
        &mut state,
        &store,
        [Msg::BlobOpened {
            request,
            result: Err("abandoned retrieval".into()),
        }],
    );
    assert_eq!(render_to_string(&state, 80, 32), after_fetch(&search));
    // The first Esc leaves the filter line, the second clears the filter, the third goes back.
    keys(&mut state, &store, "\x1b\x1b\x1b");
    let (request, _) = requested_blob(keys(&mut state, &store, "o"));
    assert!(matches!(
        keys(&mut state, &store, "E").as_slice(),
        [Effect::Edit(..)]
    ));
    let draft = "draft retained at fixture/drafts/earlier-item.md";
    drive(
        &mut state,
        &store,
        [
            Msg::Edited {
                id,
                result: Err(draft.into()),
            },
            Msg::BlobOpened {
                request,
                result: Ok("late during editor".into()),
            },
        ],
    );
    let screen = render_to_string(&state, 80, 32);
    assert!(screen.contains(draft) && !screen.contains("late during editor"));
    let (request, _) = requested_blob(keys(&mut state, &store, "o"));
    drive(
        &mut state,
        &store,
        [Msg::BlobOpened {
            request,
            result: Ok("deliberate reopen".into()),
        }],
    );
    let screen = render_to_string(&state, 80, 32);
    assert!(screen.contains("deliberate reopen") && screen.contains(draft));
}

#[test]
fn plain_text_preview_preserves_lines_and_marks_its_byte_limit() {
    use noted_core::{BlobMeta, limits::ARCHIVE_PREVIEW_BYTES};
    use noted_tui::worker::{Job, Jobs, StoreJobs};
    let (_state, store, _dir) = common::fixture("store-basic");
    let mut bytes = b"first line\r\nsecond\tline\n".to_vec();
    bytes.resize(ARCHIVE_PREVIEW_BYTES as usize, b'.');
    bytes.extend_from_slice(b"past the preview limit");
    let hash = store.put_blob(&bytes).unwrap();
    let meta = BlobMeta {
        schema: 1,
        sha256: hash,
        size: bytes.len() as u64,
        media_type: "TEXT/plain".into(),
        file_name: None,
    };
    store
        .write(
            &DocPath::blob_meta(&hash),
            &meta.to_bytes(),
            Expect::Absent,
            "fixture",
        )
        .unwrap();
    let mut jobs = StoreJobs::new(store, "fixture");
    let Msg::BlobOpened {
        result: Ok(text), ..
    } = jobs.run(
        Job::OpenBlob { request: 1, hash },
        &std::sync::mpsc::channel().0,
    )
    else {
        panic!("missing preview")
    };
    assert!(text.starts_with("first line\nsecond line\n"));
    assert!(text.contains("preview truncated") && !text.contains("past the preview limit"));
}

#[test]
fn binary_archive_exports_only_to_an_explicit_new_path() {
    use noted_tui::worker::{Job, Jobs, StoreJobs};
    let (mut state, store, _dir) = common::fixture("store-basic");
    let bytes = b"synthetic binary bytes";
    let hash = store.put_blob(bytes).unwrap(); // Unknown media type.
    let id = state.shared.index.resolve(TODO).unwrap();
    let (item, version) = ops::load_item(&store, &id).unwrap();
    ops::set_archive(
        &store,
        &id,
        &item.resources[0].id,
        &hash,
        None,
        Expect::Hash(version),
        "fixture",
    )
    .unwrap();
    drive(&mut state, &store, [reload(&store)]);
    open(&mut state, &store, TODO);
    let (request, selected) = requested_blob(keys(&mut state, &store, "\t\t\t\tjo"));
    assert_eq!(selected, hash);
    let mut worker = StoreJobs::new(store.clone(), "fixture");
    let tx = std::sync::mpsc::channel().0;
    drive(
        &mut state,
        &store,
        [
            Msg::Resize {
                width: 80,
                height: 10,
            },
            worker.run(Job::OpenBlob { request, hash }, &tx),
        ],
    );
    let page = render_to_string(&state, 80, 10);
    assert!(page.contains("no text preview") && !page.contains("synthetic binary bytes"));
    assert!(keys(&mut state, &store, "s\x1b").is_empty());
    let exports = tempfile::tempdir().unwrap();
    let dest = exports.path().join("snapshot.bin");
    let effects = keys(&mut state, &store, &format!("s{}\n", dest.display()));
    assert_eq!(effects, [Effect::Job(Job::SaveBlob(hash, dest.clone()))]);
    let save = || Job::SaveBlob(hash, dest.clone());
    assert!(matches!(worker.run(save(), &tx), Msg::BlobSaved(Ok(()))));
    assert_eq!(std::fs::read(&dest).unwrap(), bytes);
    std::fs::write(&dest, b"existing").unwrap();
    assert!(matches!(worker.run(save(), &tx), Msg::BlobSaved(Err(_))));
    assert_eq!(std::fs::read(dest).unwrap(), b"existing");
}

#[test]
fn note_and_todo_frames() {
    let (mut state, store, _dir) = common::fixture("store-basic");
    open(&mut state, &store, NOTE);
    insta::assert_snapshot!("note", render_to_string(&state, 80, 24));
    open(&mut state, &store, TODO);
    insta::assert_snapshot!("todo", render_to_string(&state, 80, 32));
    drive(
        &mut state,
        &store,
        [Msg::Resize {
            width: 32,
            height: 10,
        }],
    );
    keys(&mut state, &store, "G");
    assert!(render_to_string(&state, 32, 10).contains("› [not archived]"));
    keys(&mut state, &store, "\u{b}\u{b}");
    assert!(render_to_string(&state, 32, 10).contains("Project code request"));
}

#[test]
fn tabs_follow_region_order_and_scroll_last_region_into_view() {
    let (mut state, store, _dir) = common::fixture("store-basic");
    open(&mut state, &store, TODO);
    drive(
        &mut state,
        &store,
        [Msg::Resize {
            width: 50,
            height: 20,
        }],
    );
    for selected in [
        "Request Okta PAM OPA",
        "Account request",
        "Project code request",
        "https://slurm",
        "[archived locally]",
    ] {
        let frame = render_to_string(&state, 50, 20);
        assert!(
            frame
                .lines()
                .any(|line| line.contains('›') && line.contains(selected)),
            "{frame}"
        );
        keys(&mut state, &store, "\t");
    }
    let last = render_to_string(&state, 50, 20);
    assert!(last.contains("Resources 2") && last.contains("› [archived locally]"));
}

#[test]
fn child_note_and_sibling_todo_keep_the_displayed_placement() {
    let (mut state, store, _dir) = common::fixture("store-basic");
    let note = open(&mut state, &store, NOTE);
    keys(&mut state, &store, "AChild note\n");
    let index = &state.shared.index;
    let child = index.get(index.children(&note).last().unwrap()).unwrap();
    assert_eq!(
        (&*child.title, child.kind, child.parent),
        ("Child note", Kind::Note, Some(note))
    );

    keys(&mut state, &store, "t");
    let mut refreshed = snapshot(&store).unwrap();
    refreshed.workflows.reverse();
    drive(&mut state, &store, [Msg::Reloaded(Box::new(refreshed))]);
    keys(&mut state, &store, "k\n"); // new-user-account in the original list
    open(&mut state, &store, TODO);
    keys(&mut state, &store, "Sibling todo\n");
    let index = &state.shared.index;
    let parent = index.get(&note).unwrap().parent.unwrap();
    let siblings = index.children(&parent);
    let after = siblings.iter().position(|id| *id == note).unwrap() + 1;
    let (item, _) = ops::load_item(&store, &siblings[after]).unwrap();
    assert_eq!(
        (item.title.as_str(), item.kind, item.parent),
        ("Sibling todo", Kind::Todo, Some(parent))
    );
    let todo = item.todo.unwrap();
    assert_eq!(todo.workflow.as_deref(), Some("new-user-account"));
    assert_eq!(
        todo.stages
            .iter()
            .map(|s| s.name.as_str())
            .collect::<Vec<_>>(),
        [
            "Request Okta PAM OPA",
            "Provision Slurm account",
            "Set storage quota",
            "Send welcome mail"
        ]
    );
}

#[test]
fn cancelled_creations_and_stale_sibling_placement_write_nothing() {
    let (mut state, store, _dir) = common::fixture("store-basic");
    let note = open(&mut state, &store, NOTE);
    let before = store.head_seq();
    for script in ["Aunused\x1b", "t\x1b", "tk\nunused\x1b"] {
        keys(&mut state, &store, script);
        assert!(state.prompt.is_none());
        assert_eq!(store.head_seq(), before);
    }
    keys(&mut state, &store, "t");
    let index = &state.shared.index;
    ops::move_item(
        &store,
        index,
        &note,
        ops::Placement::Last(None),
        Expect::Hash(index.get(&note).unwrap().hash),
        "other",
    )
    .unwrap();
    let moved = store.head_seq();
    drive(&mut state, &store, [reload(&store)]);
    keys(&mut state, &store, "\nStale placement\n");
    assert_eq!(store.head_seq(), moved);
    assert!(state.shared.message.unwrap().error);
}

#[test]
fn help_distinguishes_notes_todos_and_selected_stages() {
    let (mut state, store, _dir) = common::fixture("store-basic");
    open(&mut state, &store, NOTE);
    keys(&mut state, &store, "?");
    let note = render_to_string(&state, 80, 40);
    assert!(note.contains("Use Items (1) to rename or delete the item itself"));
    assert!(!note.contains("stage"));
    keys(&mut state, &store, "\x1b");
    open(&mut state, &store, TODO);
    keys(&mut state, &store, "?");
    let todo = render_to_string(&state, 80, 40);
    assert!(todo.contains("r: rename the selected stage"));
    assert!(todo.contains("d: delete the selected stage"));
    keys(&mut state, &store, "\x1b\t?");
    let body = render_to_string(&state, 80, 40);
    assert!(body.contains("a: add a stage"));
    assert!(!body.contains("rename the selected stage"));
}

#[test]
fn add_stage_ignores_notes_and_key_release() {
    let (mut state, store, _dir) = common::fixture("store-basic");
    let note = open(&mut state, &store, NOTE);
    let before = ops::load_item(&store, &note).unwrap();
    assert!(keys(&mut state, &store, "a").is_empty());
    assert!(state.prompt.is_none());
    assert_eq!(ops::load_item(&store, &note).unwrap(), before);

    open(&mut state, &store, TODO);
    let release = KeyEvent::new_with_kind(
        KeyCode::Char('a'),
        KeyModifiers::NONE,
        KeyEventKind::Release,
    );
    assert!(drive(&mut state, &store, [Msg::Key(release)]).is_empty());
    assert!(state.prompt.is_none());
}

#[test]
fn tag_prompt_edits_observed_item_through_ops() {
    let (mut state, store, _dir) = common::fixture("store-basic");
    let id = open(&mut state, &store, TODO);
    let initial = ops::load_item(&store, &id).unwrap().0.tags;
    keys(&mut state, &store, "#");
    assert!(render_to_string(&state, 80, 32).contains(&initial.join(" ")));
    keys(&mut state, &store, " z-test z-test\n");
    let saved = ops::load_item(&store, &id).unwrap().0.tags;
    assert_eq!(saved, [initial, vec!["z-test".to_owned()]].concat());
    keys(&mut state, &store, "# INVALID\n");
    assert!(state.shared.message.as_ref().unwrap().error);
    keys(&mut state, &store, "# stale");
    phone_tick(&store, id);
    drive(&mut state, &store, [reload(&store)]);
    keys(&mut state, &store, "\n");
    assert_eq!(ops::load_item(&store, &id).unwrap().0.tags, saved);
    assert!(state.shared.message.as_ref().unwrap().error);
}

#[test]
fn stage_keys_write_the_selected_stage() {
    let (mut state, store, _dir) = common::fixture("store-basic");
    let id = open(&mut state, &store, TODO);
    let stages = || ops::load_item(&store, &id).unwrap().0.todo.unwrap().stages;
    keys(&mut state, &store, "j ");
    assert_eq!(stages()[1].status, StageStatus::Done);
    keys(&mut state, &store, "sk\n");
    assert_eq!(stages()[1].status, StageStatus::Blocked);
    keys(&mut state, &store, "aReview\n");
    assert_eq!(stages()[2].name, "Review");
    keys(&mut state, &store, "jr draft\n");
    assert_eq!(stages()[2].name, "Review draft");
    keys(&mut state, &store, "K");
    assert_eq!(stages()[1].name, "Review draft");
    keys(&mut state, &store, "J");
    assert_eq!(stages()[2].name, "Review draft");
    keys(&mut state, &store, "dn");
    assert_eq!(stages().len(), 5);
    keys(&mut state, &store, "dy");
    assert_eq!(stages().len(), 4);
    assert!(stages().iter().all(|s| s.name != "Review draft"));
}

fn phone_tick(store: &Store, id: ItemId) {
    let (_, hash) = ops::load_item(store, &id).unwrap();
    ops::set_stage(
        store,
        &id,
        "p7m2xa",
        StageStatus::Done,
        Expect::Hash(hash),
        "phone",
    )
    .unwrap();
}

#[test]
fn phone_tick_refreshes_open_prompt_without_retargeting_save() {
    let (mut state, store, _dir) = common::fixture("store-basic");
    let id = open(&mut state, &store, TODO);
    keys(&mut state, &store, "jr stale");
    phone_tick(&store, id);
    drive(&mut state, &store, [reload(&store)]);
    let frame = render_to_string(&state, 80, 32);
    assert!(
        frame.contains("rename stage")
            && frame.contains("2/4")
            && frame.contains("● Provision Slurm account  done")
    );
    keys(&mut state, &store, "\n");
    let stage = &ops::load_item(&store, &id).unwrap().0.todo.unwrap().stages[1];
    assert_eq!(stage.name, "Provision Slurm account");
    assert_eq!(stage.status, StageStatus::Done);
    assert!(state.shared.message.unwrap().error);
}

#[test]
fn stale_editor_draft_reports_and_reloads() {
    let (mut state, store, _dir) = common::fixture("store-basic");
    let id = open(&mut state, &store, TODO);
    let (draft, hash) = store.read(&DocPath::item(&id)).unwrap().unwrap();
    assert_eq!(keys(&mut state, &store, "E"), [Effect::Edit(id, hash)]);
    phone_tick(&store, id);
    let err = ops::save_edited_item(&store, &id, &draft, hash, "editor").unwrap_err();
    assert!(err.is_stale());
    // dispatch follows every editor result with a snapshot, including a failed save.
    drive(
        &mut state,
        &store,
        [
            Msg::Edited {
                id,
                result: Err(err.to_string()),
            },
            reload(&store),
        ],
    );
    let frame = render_to_string(&state, 80, 32);
    assert!(frame.contains("changed in the meantime") && frame.contains("2/4"));
    assert_eq!(
        ops::load_item(&store, &id).unwrap().0.todo.unwrap().stages[1].status,
        StageStatus::Done
    );
}

#[test]
fn archive_uses_displayed_version_and_copy_opens_offline() {
    let (mut state, store, _dir) = common::fixture("store-basic");
    let id = open(&mut state, &store, TODO);
    let (item, hash) = ops::load_item(&store, &id).unwrap();
    let resource = &item.resources[0];
    let blob = resource.archive.unwrap();
    let job = noted_tui::worker::Job::Archive {
        id,
        resource: resource.id.clone(),
        expect: Expect::Hash(hash),
    };
    assert_eq!(
        keys(&mut state, &store, "\t\t\t\tx"),
        [Effect::Job(job.clone())]
    );
    assert_eq!(requested_blob(keys(&mut state, &store, "jo")).1, blob);
    phone_tick(&store, id);
    use noted_tui::worker::{Jobs, StoreJobs};
    assert!(matches!(
        StoreJobs::new(store, "fixture").run(job, &std::sync::mpsc::channel().0),
        Msg::ArchiveDone { result: Err(_), .. }
    ));
}

#[test]
#[cfg(unix)]
fn canned_archive_runs_on_worker_and_opens_cached_bytes() {
    use noted_tui::worker::{StoreJobs, Worker};
    use std::{fs, io::Read, process::Command, sync::mpsc, time::Duration};
    const ARGV: &str = r#"["cp","response.html","{out}"]"#;
    // Host command approval belongs to this test process alone.
    if std::env::var_os("NOTED_TEST_ARCHIVE_CHILD").is_none() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("response.html"), "<p>offline fixture</p>").unwrap();
        assert!(
            Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "canned_archive_runs_on_worker_and_opens_cached_bytes"
                ])
                .current_dir(dir.path())
                .env("NOTED_TEST_ARCHIVE_CHILD", "1")
                .env("NOTED_ARCHIVE_COMMAND", ARGV)
                .status()
                .unwrap()
                .success()
        );
        return;
    }
    let (mut state, store, _dir) = common::fixture("store-basic");
    let cfg = DocPath::config();
    let (bytes, hash) = store.read(&cfg).unwrap().unwrap();
    let config = String::from_utf8(bytes)
        .unwrap()
        .replace("command = []", &format!("command = {ARGV}"));
    store
        .write(&cfg, config.as_bytes(), Expect::Hash(hash), "fixture")
        .unwrap();
    let id = open(&mut state, &store, TODO);
    let (_, hash) = ops::load_item(&store, &id).unwrap();
    ops::add_resource(
        &store,
        &id,
        ops::NewResource {
            url: "https://1.1.1.1/canned".into(),
            ..Default::default()
        },
        Expect::Hash(hash),
        "fixture",
    )
    .unwrap();
    drive(&mut state, &store, [reload(&store)]);
    let jobs = keys(&mut state, &store, "\t\t\t\tjjjx");
    let [Effect::Job(job)] = jobs.as_slice() else {
        panic!("expected archive job: {jobs:?}")
    };
    let (tx, rx) = mpsc::channel();
    let worker = Worker::spawn(Box::new(StoreJobs::new(store.clone(), "fixture")), tx);
    worker.submit(job.clone());
    let done = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(matches!(done, Msg::ArchiveDone { result: Ok(_), .. }));
    drive(&mut state, &store, [done, reload(&store)]);
    let effects = keys(&mut state, &store, "jo");
    let (_, hash) = requested_blob(effects);
    let mut bytes = String::new();
    store
        .open_blob(&hash)
        .unwrap()
        .unwrap()
        .read_to_string(&mut bytes)
        .unwrap();
    assert_eq!(bytes, "<p>offline fixture</p>");
    let item = ops::load_item(&store, &id).unwrap().0;
    let rid = &item.resources.last().unwrap().id;
    let count = archive_history::backdate_archive(&store, &id, rid);
    drive(&mut state, &store, [reload(&store)]);
    assert_eq!(requested_blob(keys(&mut state, &store, "o")).1, hash);
    assert_eq!(archive_history::archive_events(&store, &id, rid), count);
    let jobs = keys(&mut state, &store, "x");
    let [Effect::Job(refresh)] = jobs.as_slice() else {
        panic!("expected refresh job")
    };
    worker.submit(refresh.clone());
    assert!(matches!(
        rx.recv_timeout(Duration::from_secs(5)).unwrap(),
        Msg::ArchiveDone { result: Ok(_), .. }
    ));
    assert_eq!(archive_history::archive_events(&store, &id, rid), count + 1);
}

#[test]
fn uncached_copy_and_original_remain_separately_selectable() {
    use noted_tui::worker::{Job, Jobs, StoreJobs};
    let (mut state, store, _dir) = common::fixture("store-basic");
    let id = state.shared.index.resolve(TODO).unwrap();
    let item = ops::load_item(&store, &id).unwrap().0;
    let resource = &item.resources[0];
    let hash = resource.archive.unwrap();
    let hex = hash.to_string();
    std::fs::remove_file(store.dir().join("blobs").join(&hex[..2]).join(hex)).unwrap();
    open(&mut state, &store, TODO);
    assert_eq!(
        keys(&mut state, &store, "\t\t\t\to"),
        [Effect::OpenUrl(resource.url.clone())]
    );
    let (request, selected) = requested_blob(keys(&mut state, &store, "jo"));
    assert_eq!(selected, hash);
    let mut jobs = StoreJobs::new(store.clone(), "fixture");
    let reply = jobs.run(
        Job::OpenBlob { request, hash },
        &std::sync::mpsc::channel().0,
    );
    drive(&mut state, &store, [reply]);
    let message = state.shared.message.as_ref().unwrap();
    assert!(message.error && message.text.contains("not available locally"));
    let (request, _) = requested_blob(keys(&mut state, &store, "o"));
    drive(
        &mut state,
        &store,
        [
            Msg::Failed("store read failed".into()),
            Msg::BlobOpened {
                request,
                result: Err("late retrieval failure".into()),
            },
        ],
    );
    assert_eq!(
        state.shared.message.as_ref().unwrap().text,
        "store read failed"
    );
    assert!(!store.has_blob(&hash));
}

#[test]
fn back_from_item_link_restores_source_and_selected_link() {
    let (mut state, store, _dir) = common::fixture("store-basic");
    keys(&mut state, &store, "/Storage quota\n");
    let search = render_to_string(&state, 80, 24);
    keys(&mut state, &store, "\n\t");
    let source = render_to_string(&state, 80, 8);
    keys(&mut state, &store, "o");
    let linked = render_to_string(&state, 80, 8);
    assert!(linked.contains("Onboard new user"));
    assert_ne!(source, linked);
    keys(&mut state, &store, "\x1b");
    assert_eq!(render_to_string(&state, 80, 8), source);
    keys(&mut state, &store, "o");
    assert_eq!(render_to_string(&state, 80, 8), linked);
    keys(&mut state, &store, "\x1b\x1b");
    assert_eq!(render_to_string(&state, 80, 24), search);
}

#[test]
fn opens_resources_body_urls_and_noted_links() {
    let (mut state, store, _dir) = common::fixture("store-basic");
    let id = open(&mut state, &store, TODO);
    assert_eq!(
        keys(&mut state, &store, "y"),
        [Effect::Copy(format!("noted:{id}"))]
    );
    let url = Effect::OpenUrl("https://slurm.schedmd.com/sacctmgr.html".into());
    // BackTab selects the previous region's last row. Enter Links from Children
    // to select its first row, the body URL.
    for script in ["\t\t\t\to", "\u{b}\u{b}\to"] {
        assert_eq!(keys(&mut state, &store, script), std::slice::from_ref(&url));
    }
    keys(&mut state, &store, "jo");
    assert_eq!(
        render_to_string(&state, 80, 24).lines().next(),
        Some(" Onboarding")
    );
}

#[test]
fn broken_body_link_is_visible_and_stays_on_the_item() {
    let (mut state, store, _dir) = common::fixture("store-basic");
    open(&mut state, &store, "01M6PDACVJ");
    keys(&mut state, &store, "\tjo");
    let frame = render_to_string(&state, 80, 24);
    assert!(frame.lines().next().unwrap().starts_with(" Storage quota"));
    assert!(frame.contains("broken link: noted:"));
}

#[test]
fn prompt_keeps_its_original_item_and_stage() {
    let (mut state, store, _dir) = common::fixture("store-basic");
    let id = open(&mut state, &store, TODO);
    keys(&mut state, &store, "jr updated");
    open(&mut state, &store, NOTE);
    keys(&mut state, &store, "\n");
    let todo = ops::load_item(&store, &id).unwrap().0.todo.unwrap();
    assert_eq!(todo.stages[1].name, "Provision Slurm account updated");
    assert_eq!(
        render_to_string(&state, 80, 24).lines().next(),
        Some(" Onboarding")
    );
}

#[test]
fn late_loads_do_not_replace_the_current_revision() {
    let (mut state, store, _dir) = common::fixture("store-basic");
    let id = open(&mut state, &store, TODO);
    let late = perform(&store, "test", &Effect::LoadItem(id)).unwrap();
    phone_tick(&store, id);
    drive(&mut state, &store, [reload(&store), late.clone()]);
    assert!(render_to_string(&state, 80, 24).contains("2/4"));
    open(&mut state, &store, NOTE);
    update(&mut state, late);
    assert_eq!(
        render_to_string(&state, 80, 24).lines().next(),
        Some(" Onboarding")
    );
}

#[test]
fn deleted_and_unreadable_items_disable_editing() {
    let (mut state, store, _dir) = common::fixture("store-damaged");
    let id = open(&mut state, &store, "01M7W4N5KC");
    ops::delete_item(
        &store,
        &state.shared.index,
        &id,
        ops::DeleteMode::Subtree,
        "other",
    )
    .unwrap();
    drive(&mut state, &store, [reload(&store)]);
    assert!(keys(&mut state, &store, "e").is_empty());
    assert!(render_to_string(&state, 80, 12).contains("not found"));
    let path = &state.shared.index.unreadable()[0].path;
    let id = path.item_id().unwrap();
    drive(&mut state, &store, [Msg::OpenItem(id)]);
    assert!(keys(&mut state, &store, "e").is_empty());
    assert!(!render_to_string(&state, 80, 12).starts_with("loading"));
}

#[test]
fn partial_progress_header_and_stage_labels() {
    let (mut state, store, _dir) = common::fixture("store-basic");
    state.shared.zone = jiff::tz::TimeZone::get("America/Los_Angeles").unwrap();
    let id = open(&mut state, &store, TODO);
    let initial = render_to_string(&state, 80, 32);
    assert!(
        initial.contains("new-user-account · 2026-12-14 02:02"),
        "{initial}"
    );
    phone_tick(&store, id);
    drive(&mut state, &store, [reload(&store)]);
    let frame = render_to_string(&state, 80, 32);
    assert!(frame.contains("◐ in progress"), "{frame}");
    assert!(frame.contains("Stages 2/4"));
    assert!(frame.contains("not started"));
    assert!(!frame.contains(" / Onboard new user:"));
}

fn item_scene(fixture: &str, prefix: &str, size: (u16, u16), script: &str) -> (State, Store) {
    let (mut state, store, dir) = common::fixture(fixture);
    // The store is read again by later steps of the same test; the directory stays until exit.
    std::mem::forget(dir);
    let id = state.shared.index.resolve(prefix).unwrap();
    drive(
        &mut state,
        &store,
        [
            Msg::Resize {
                width: size.0,
                height: size.1,
            },
            Msg::OpenItem(id),
        ],
    );
    keys(&mut state, &store, script);
    (state, store)
}

const LINKED_BASIC: &str = "01M9SY6DNV";

#[test]
fn wide_item_frames() {
    let mut frames = String::new();
    for (name, fixture, prefix, script) in [
        ("linked", "store-v12", T1, ""),
        ("linked_on_resources", "store-v12", T1, "\t\t\t"),
        ("archived", "store-basic", LINKED_BASIC, "\t\t\t"),
        ("without", "store-basic", NOTE, ""),
    ] {
        for (w, h) in [(160, 45), (120, 40), (200, 50)] {
            for mode in ["colour", "plain", "ascii"] {
                let (mut state, _store) = item_scene(fixture, prefix, (w, h), script);
                state.shared.theme.ascii = mode == "ascii";
                state.shared.theme.no_color = mode == "plain";
                let frame = render_to_string(&state, w, h);
                let styles = noted_tui::app::render_styled(&state, w, h);
                let context = format!("{name} {w}x{h} {mode}");
                assert!(!styles.contains("REVERSED"), "{context}");
                assert!(
                    styles.lines().all(|l| l
                        .split_whitespace()
                        .nth(1)
                        .unwrap()
                        .ends_with("/Reset")),
                    "{context}: a cell has a background"
                );
                assert!(
                    mode != "plain" || styles.lines().all(|l| l.contains("Reset/Reset")),
                    "{context}"
                );
                // Item text such as a title keeps its characters; the drawing uses none of its own.
                assert!(
                    mode != "ascii" || !frame.contains(|c| "╭╮╯╰│─┬┴┼▶●◐○▰▱›…".contains(c)),
                    "{context}\n{frame}"
                );
                assert_eq!(frame.lines().count(), usize::from(h), "{context}");
                assert!(
                    frame
                        .lines()
                        .all(|l| unicode_width::UnicodeWidthStr::width(l) <= usize::from(w)),
                    "{context}\n{frame}"
                );
                // Two columns: the Details panel sits at the right of the first panel.
                let first = if name == "without" { "Body" } else { "Stages" };
                assert!(
                    frame
                        .lines()
                        .any(|l| l.contains(first) && l.contains("Details")),
                    "{context}\n{frame}"
                );
                assert!(frame.contains("Resources"), "{context}");
                if mode == "colour" && (w, h) != (160, 45) && name != "linked" {
                    continue;
                }
                frames.push_str(&format!("{name} {mode} {w}x{h}\n{frame}\n\n"));
            }
        }
    }
    insta::assert_snapshot!("wide_frames", frames);
}

#[test]
fn the_graph_rule_never_crosses_a_node_on_the_fixtures() {
    let mut checked = 0;
    for fixture in ["store-v12", "store-basic"] {
        let (state, store, _dir) = common::fixture(fixture);
        let todos: Vec<_> = state
            .shared
            .index
            .entries()
            .iter()
            .map(|e| e.id)
            .filter(|id| {
                let (item, _) = ops::load_item(&store, id).unwrap();
                item.todo.is_some_and(|t| t.stages.len() > 1)
            })
            .collect();
        for id in todos {
            for (w, h) in [(160, 45), (200, 50), (120, 40)] {
                for ascii in [false, true] {
                    let (mut state, _) = item_scene(fixture, &id.to_string()[..10], (w, h), "");
                    state.shared.theme.ascii = ascii;
                    let frame = render_to_string(&state, w, h);
                    let rows: Vec<_> = frame
                        .lines()
                        .skip_while(|l| !l.contains("Stages"))
                        .skip(1)
                        .take_while(|l| {
                            let inner: String = l
                                .chars()
                                .skip(1)
                                .take(usize::from(w) * 58 / 100 - 4)
                                .collect();
                            !inner.trim().is_empty()
                        })
                        .collect();
                    let todo = ops::load_item(&store, &id).unwrap().0.todo.unwrap();
                    let left: Vec<String> = rows
                        .iter()
                        .map(|l| l.chars().take(usize::from(w) * 58 / 100).collect())
                        .collect();
                    for stage in &todo.stages {
                        let name: String = stage.name.chars().take(12).collect();
                        // A node is drawn whole on one row: no rule glyph inside its label.
                        assert!(
                            left.iter().any(|l| l.contains(&name)),
                            "{id} {w}x{h} ascii:{ascii}: {name:?} is not whole\n{frame}"
                        );
                    }
                    checked += 1;
                }
            }
        }
    }
    assert!(checked >= 12, "{checked}");
}

/// A copy of `store-v12` whose T1 item also has a file resource; the item is open.
fn item_with_file(size: (u16, u16), script: &str) -> (State, Store) {
    let (mut state, store, dir) = common::fixture("store-v12");
    std::mem::forget(state.shared.index.clone());
    let source = dir.path().join("notes.txt");
    std::fs::write(&source, b"some bytes\n").unwrap();
    let id = state.shared.index.resolve(T1).unwrap();
    let file = ops::import_file(&store, &source).unwrap();
    let hash = state.shared.index.get(&id).unwrap().hash;
    ops::attach_file(&store, &id, &file, None, Expect::Hash(hash), "fixture").unwrap();
    std::mem::forget(dir);
    drive(
        &mut state,
        &store,
        [
            reload(&store),
            Msg::Resize {
                width: size.0,
                height: size.1,
            },
            Msg::OpenItem(id),
        ],
    );
    keys(&mut state, &store, script);
    (state, store)
}

fn item_observed(state: &State) -> String {
    format!(
        "{} prompt:{} view:{:?} message:{:?} quit:{}",
        render_to_string(state, state.shared.size.0, state.shared.size.1),
        state.prompt.is_some(),
        state.view,
        state.shared.message.as_ref().map(|m| &m.text),
        state.quit,
    )
}

#[test]
fn offers_is_exactly_what_a_key_does() {
    use noted_tui::{
        ViewId,
        keymap::{self, Action, Scope},
    };
    type Build = Box<dyn Fn() -> (State, Store)>;
    let linked = |size, script: &'static str| -> Build {
        Box::new(move || item_scene("store-v12", T1, size, script))
    };
    let basic = |prefix: &'static str, size, script: &'static str| -> Build {
        Box::new(move || item_scene("store-basic", prefix, size, script))
    };
    let scenes: Vec<(&str, Build)> = vec![
        ("stage, done (UI3-1)", linked((160, 45), "")),
        ("stage, running", linked((160, 45), "j")),
        ("stage, not started", linked((160, 45), "jj")),
        ("graph", linked((160, 45), "\t")),
        ("details", linked((160, 45), "\t\t")),
        ("link", linked((160, 45), "\t\t\t")),
        ("link, compact", linked((80, 24), "\t\t")),
        ("compact, first row", linked((80, 24), "")),
        ("archived link", basic(LINKED_BASIC, (160, 45), "\t\t\t")),
        ("archived copy", basic(LINKED_BASIC, (160, 45), "\t\t\tj")),
        ("children", basic(LINKED_BASIC, (160, 45), "\t\t\t\t\t")),
        ("note, no resources", basic(NOTE, (160, 45), "")),
        ("note, the empty panel", basic(NOTE, (160, 45), "\t\t")),
        (
            "file resource",
            Box::new(|| item_with_file((160, 45), "\t\t\tj")),
        ),
        (
            "file, compact",
            Box::new(|| item_with_file((80, 24), "\t\tj")),
        ),
    ];
    let mut tried = 0;
    let mut problems = vec![];
    for (name, build) in &scenes {
        let (shown, _store) = build();
        let offered = noted_tui::app::available(&shown);
        for binding in keymap::BINDINGS {
            let Scope::Views(views) = binding.scope else {
                continue;
            };
            if !views.contains(&ViewId::Item) {
                continue;
            }
            let listed = offered
                .iter()
                .any(|b| (b.action, b.keys) == (binding.action, binding.keys));
            for k in binding.keys.split(' ') {
                let Some(event) = keymap::press(k) else {
                    continue;
                };
                let (mut fresh, _store) = build();
                let before = item_observed(&fresh);
                let effects = update(&mut fresh, Msg::Key(event));
                let changed = item_observed(&fresh) != before || !effects.is_empty();
                tried += 1;
                let label = format!("{name}: {k} ({:?})", binding.action);
                if !listed && changed {
                    problems.push(format!("{label} is not offered but acts"));
                }
                if listed && !changed {
                    let movement = matches!(
                        binding.action,
                        Action::Up
                            | Action::Down
                            | Action::First
                            | Action::Last
                            | Action::PageUp
                            | Action::PageDown
                            | Action::NextTab
                            | Action::PrevTab
                            | Action::Back
                    );
                    if !movement {
                        problems.push(format!("{label} is offered but does nothing"));
                    }
                }
            }
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    assert!(tried > 200, "{tried}");
}

fn resources_of(store: &Store, id: &ItemId) -> Vec<noted_core::Resource> {
    ops::load_item(store, id).unwrap().0.resources
}

fn id_of(state: &State, prefix: &str) -> ItemId {
    state.shared.index.resolve(prefix).unwrap()
}

#[test]
fn a_adds_a_link_with_an_address_then_a_title_and_selects_it() {
    let (mut state, store) = item_scene("store-basic", LINKED_BASIC, (160, 45), "\t\t\t");
    let id = id_of(&state, LINKED_BASIC);
    let before = resources_of(&store, &id);
    keys(&mut state, &store, "ahttps://example.org/new\n");
    // Nothing is written before the last answer.
    assert_eq!(resources_of(&store, &id), before);
    assert!(render_to_string(&state, 160, 45).contains("link title"));
    keys(&mut state, &store, "A new link\n");
    let after = resources_of(&store, &id);
    assert_eq!(after.len(), before.len() + 1);
    let added = after.last().unwrap();
    assert_eq!(added.url, "https://example.org/new");
    assert_eq!(added.title.as_deref(), Some("A new link"));
    assert!(render_to_string(&state, 160, 45).contains("› [not archived] A new link"));
    // An empty title is none.
    keys(&mut state, &store, "ahttps://example.org/two\n\n");
    assert_eq!(resources_of(&store, &id).last().unwrap().title, None);
}

#[test]
fn a_in_the_empty_panel_adds_the_first_link_and_a_bad_address_keeps_the_text() {
    let (mut state, store) = item_scene("store-basic", NOTE, (160, 45), "\t\t");
    let id = id_of(&state, NOTE);
    assert!(resources_of(&store, &id).is_empty());
    keys(&mut state, &store, "anot an address\n\n");
    assert!(state.shared.message.as_ref().unwrap().error);
    assert!(resources_of(&store, &id).is_empty());
    // The prompt is open again with what was typed.
    assert!(render_to_string(&state, 160, 45).contains("not an address"));
    keys(&mut state, &store, "\x1b");
    keys(&mut state, &store, "ahttps://example.org/first\nFirst\n");
    let resources = resources_of(&store, &id);
    assert_eq!(resources.len(), 1);
    assert_eq!(resources[0].title.as_deref(), Some("First"));
}

#[test]
fn r_edits_the_address_then_the_title_and_sends_only_what_changed() {
    let (mut state, store) = item_scene("store-basic", LINKED_BASIC, (160, 45), "\t\t\t");
    let id = id_of(&state, LINKED_BASIC);
    let before = resources_of(&store, &id);
    let first = before[0].clone();
    assert!(first.archive.is_some());
    let head = store.preview_snapshot().unwrap().head;
    keys(&mut state, &store, "r");
    let frame = render_to_string(&state, 160, 45);
    assert!(frame.contains(&first.url), "prefilled\n{frame}");
    assert!(frame.contains("drops the archive"), "{frame}");
    keys(&mut state, &store, "\n\n");
    assert_eq!(store.preview_snapshot().unwrap().head, head);
    assert_eq!(
        state.shared.message.as_ref().unwrap().text,
        "nothing changed"
    );
    // Only the title changes: the archive stays.
    keys(&mut state, &store, "r\n!\n");
    let titled = resources_of(&store, &id)[0].clone();
    assert_eq!(
        titled.title.as_deref(),
        Some(format!("{}!", first.title.clone().unwrap()).as_str())
    );
    assert_eq!(titled.archive, first.archive);
    // A new address drops the archive and keeps the blob.
    keys(&mut state, &store, "r/x\n\n");
    let moved = resources_of(&store, &id)[0].clone();
    assert_eq!(moved.url, format!("{}/x", first.url));
    assert_eq!(moved.archive, None);
    assert!(store.has_blob(&first.archive.unwrap()));
}

#[test]
fn d_asks_first_and_removes_the_link() {
    let (mut state, store) = item_scene("store-basic", LINKED_BASIC, (160, 45), "\t\t\t");
    let id = id_of(&state, LINKED_BASIC);
    let before = resources_of(&store, &id);
    keys(&mut state, &store, "d");
    let title = before[0].title.clone().unwrap();
    assert!(render_to_string(&state, 160, 45).contains(&format!("remove link {title}?")));
    // Enter and `n` cancel: only `y` confirms.
    keys(&mut state, &store, "\n");
    assert_eq!(resources_of(&store, &id), before);
    keys(&mut state, &store, "dn");
    assert_eq!(resources_of(&store, &id), before);
    keys(&mut state, &store, "dy");
    assert_eq!(resources_of(&store, &id), before[1..]);
}

#[test]
fn a_stale_link_edit_says_changed_meanwhile_reloads_and_keeps_the_text() {
    for key in ["a", "r", "d"] {
        let (mut state, store) = item_scene("store-basic", LINKED_BASIC, (160, 45), "\t\t\t");
        let id = id_of(&state, LINKED_BASIC);
        let script = match key {
            "a" => "ahttps://example.org/late\n",
            "r" => "r/late\n",
            _ => "d",
        };
        keys(&mut state, &store, script);
        // Another writer gets in before the last answer.
        let (_, hash) = ops::load_item(&store, &id).unwrap();
        ops::set_stage(
            &store,
            &id,
            "p7m2xa",
            StageStatus::Done,
            Expect::Hash(hash),
            "phone",
        )
        .unwrap();
        let before = resources_of(&store, &id);
        keys(&mut state, &store, if key == "d" { "y" } else { "L\n" });
        assert_eq!(resources_of(&store, &id), before, "{key}");
        let message = state.shared.message.as_ref().unwrap();
        assert!(
            message.error && message.text.contains("changed meanwhile"),
            "{key}: {message:?}"
        );
        if key != "d" {
            // The prompt that was open again holds the typed address.
            let frame = render_to_string(&state, 160, 45);
            assert!(
                frame.contains(if key == "a" {
                    "example.org/late"
                } else {
                    "/late"
                }),
                "{key}\n{frame}"
            );
        }
    }
}

#[test]
fn a_file_resource_is_not_archived_and_asks_by_its_own_words() {
    use noted_tui::keymap::Action;
    let (mut state, store) = item_with_file((160, 45), "\t\t\tj");
    let id = id_of(&state, T1);
    let file = resources_of(&store, &id)
        .into_iter()
        .find(|r| r.file.is_some())
        .unwrap();
    // WP-148: the row shows the kind, title, type and size (was `[file] notes.txt`).
    assert!(render_to_string(&state, 160, 45).contains("› file  notes.txt  Text 11 bytes"));
    for (action, offered) in [
        (Action::Rename, true),
        (Action::Archive, false),
        (Action::OpenLink, true),
        (Action::OpenFile, true),
        (Action::Delete, true),
        (Action::Edit, true),
        (Action::AddStage, true),
    ] {
        assert_eq!(
            noted_tui::views::item::offers(&state, action),
            offered,
            "{action:?}"
        );
    }
    keys(&mut state, &store, "d");
    assert!(
        render_to_string(&state, 160, 45)
            .contains("remove file notes.txt? The file stays in the store.")
    );
    keys(&mut state, &store, "y");
    assert!(
        resources_of(&store, &id)
            .iter()
            .all(|r| r.file.is_none() && r.id != file.id)
    );
    assert!(store.has_blob(&file.file.unwrap()));
}

#[test]
fn space_is_not_offered_on_a_done_stage() {
    use noted_tui::keymap::Action;
    let (mut state, store) = item_scene("store-basic", TODO, (160, 45), "");
    let frame = render_to_string(&state, 160, 45);
    assert!(!noted_tui::views::item::offers(&state, Action::Tick));
    assert!(!frame.contains("space tick"), "{frame}");
    let effects = item_key(&mut state, " ");
    assert!(effects.is_none_or(|e| e.is_empty()));
    keys(&mut state, &store, "j");
    assert!(noted_tui::views::item::offers(&state, Action::Tick));
    assert!(render_to_string(&state, 160, 45).contains("space tick"));
}

// M11 (WP-151): the add-link and edit-address prompts take an address as the address bar shows
// it. The host and the token are made up.
fn pasted_address() -> String {
    let token = "FAKE".repeat(16);
    let mut url = format!(
        "https://example.org/science/workflows?region=xx-test-1&configoverride={{\"features\":{{\"url\":\"https://storage.example.org/p/{token}/o/demo.json\""
    );
    let mut n = 0;
    while url.len() < 900 {
        url.push_str(&format!(",\"flag-{n}\":false"));
        n += 1;
    }
    url.push_str("}}");
    url
}

#[test]
fn a_pasted_address_is_added_and_edited_through_the_prompts_and_stored_encoded() {
    let (mut state, store, dir) = common::fixture("store-v12");
    let id = open(&mut state, &store, T1);
    let raw = pasted_address();
    let stored = raw
        .replace('{', "%7B")
        .replace('}', "%7D")
        .replace('"', "%22");
    let resources = |store: &Store| {
        ops::load_item(store, &id)
            .unwrap()
            .0
            .resources
            .into_iter()
            .map(|r| (r.id, r.url))
            .collect::<Vec<_>>()
    };
    let before = resources(&store);

    // Add link: the address typed as a paste, then an empty title.
    keys(&mut state, &store, "\t\ta");
    assert!(state.prompt.is_some());
    drive(&mut state, &store, [Msg::Paste(format!(" {raw} "))]);
    keys(&mut state, &store, "\n\n");
    assert!(state.prompt.is_none(), "{:?}", state.shared.message);
    drive(&mut state, &store, [reload(&store)]);
    let after = resources(&store);
    assert_eq!(after.len(), before.len() + 1);
    assert_eq!(after.last().unwrap().1, stored);

    // Edit the address of the selected link (the new one): the paste replaces the prompt's text.
    let edit = |state: &mut State, held: &str, pasted: &str| {
        keys(state, &store, "r");
        let backspace = Msg::Key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE));
        drive(
            state,
            &store,
            std::iter::repeat_n(backspace, held.chars().count()),
        );
        drive(state, &store, [Msg::Paste(pasted.to_owned())]);
        keys(state, &store, "\n\n");
        assert!(state.prompt.is_none(), "{:?}", state.shared.message);
        drive(state, &store, [reload(&store)]);
    };
    edit(&mut state, &stored, "https://example.org/a b?q={\"x\":1}");
    let mut current = after.clone();
    current.last_mut().unwrap().1 = "https://example.org/a%20b?q=%7B%22x%22:1%7D".into();
    assert_eq!(resources(&store), current);

    // The address as the bar shows it again, then once more: the second is no change, and
    // nothing is written, not even the journal.
    edit(
        &mut state,
        "https://example.org/a%20b?q=%7B%22x%22:1%7D",
        &raw,
    );
    current.last_mut().unwrap().1 = stored.clone();
    assert_eq!(resources(&store), current);
    let kept = (documents(&store), journal(&dir));
    edit(&mut state, &stored, &format!("\t{raw}\n"));
    assert_eq!(resources(&store), current);
    assert_eq!((documents(&store), journal(&dir)), kept);
}

// R151-1: a wrapped paste into an address prompt drops CR, LF and TAB, as `noted link` and the
// browser do; every other prompt still turns them into spaces.
#[test]
fn a_wrapped_paste_into_the_address_prompts_drops_the_line_breaks() {
    let (mut state, store, _dir) = common::fixture("store-v12");
    let id = open(&mut state, &store, T1);
    let resources = |store: &Store| {
        ops::load_item(store, &id)
            .unwrap()
            .0
            .resources
            .into_iter()
            .map(|r| (r.url, r.title))
            .collect::<Vec<_>>()
    };
    let before = resources(&store);

    // Add link: the address, then the title prompt, which is not an address field.
    keys(&mut state, &store, "\t\ta");
    drive(
        &mut state,
        &store,
        [Msg::Paste(
            "https://example.org/abc\ndef?q=1\r\n2\t3".into(),
        )],
    );
    keys(&mut state, &store, "\n");
    drive(
        &mut state,
        &store,
        [Msg::Paste("two\nlines\r\nand\ttab".into())],
    );
    keys(&mut state, &store, "\n");
    assert!(state.prompt.is_none(), "{:?}", state.shared.message);
    drive(&mut state, &store, [reload(&store)]);
    let mut expected = before.clone();
    expected.push((
        "https://example.org/abcdef?q=123".into(),
        Some("two lines and tab".into()),
    ));
    assert_eq!(resources(&store), expected);

    // Edit the address of that link: the same paste replaces the held text.
    keys(&mut state, &store, "r");
    let backspace = Msg::Key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE));
    drive(&mut state, &store, std::iter::repeat_n(backspace, 40));
    drive(
        &mut state,
        &store,
        [Msg::Paste("https://example.org/xyz\r\nuvw".into())],
    );
    keys(&mut state, &store, "\n\n");
    assert!(state.prompt.is_none(), "{:?}", state.shared.message);
    drive(&mut state, &store, [reload(&store)]);
    expected.last_mut().unwrap().0 = "https://example.org/xyzuvw".into();
    assert_eq!(resources(&store), expected);

    // The labels prompt is a plain single-line prompt: a paste there still becomes spaces.
    keys(&mut state, &store, "#");
    assert!(state.prompt.is_some(), "{:?}", state.shared.message);
    drive(&mut state, &store, [Msg::Paste("a\nb\r\nc\td".into())]);
    let text = match &state.prompt.as_ref().unwrap().kind {
        noted_tui::widgets::prompt::PromptKind::Line { text, .. } => text.clone(),
        other => panic!("{other:?}"),
    };
    assert!(text.ends_with("a b c d"), "{text:?}");
}

#[test]
fn an_edit_that_changes_no_address_in_meaning_says_the_link_is_unchanged() {
    let (mut state, store, _dir) = common::fixture("store-v12");
    open(&mut state, &store, T1);
    keys(&mut state, &store, "\t\ta");
    drive(
        &mut state,
        &store,
        [Msg::Paste("https://example.org/a b".into())],
    );
    keys(&mut state, &store, "\n\n");
    drive(&mut state, &store, [reload(&store)]);
    keys(&mut state, &store, "r");
    let backspace = Msg::Key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE));
    drive(&mut state, &store, std::iter::repeat_n(backspace, 40));
    drive(
        &mut state,
        &store,
        [Msg::Paste("https://example.org/a b".into())],
    );
    keys(&mut state, &store, "\n\n");
    let message = state.shared.message.as_ref().expect("a message");
    assert_eq!(message.text, "nothing written; the link is unchanged");
}

#[test]
fn a_todo_with_its_own_stages_is_the_last_entry_of_the_chooser() {
    use noted_tui::app::OpRequest;
    let (mut state, store, _dir) = common::fixture("store-basic");
    open(&mut state, &store, NOTE);
    keys(&mut state, &store, "t");
    let frame = render_to_string(&state, 120, 40);
    let slugs: Vec<String> = state
        .shared
        .workflows
        .iter()
        .map(|(slug, _)| slug.clone())
        .collect();
    assert!(!slugs.is_empty());
    let last = frame
        .find("None, my own stages")
        .expect("the entry is drawn");
    assert!(
        slugs
            .iter()
            .all(|slug| frame.find(slug.as_str()).is_some_and(|at| at < last))
    );
    keys(&mut state, &store, &"j".repeat(slugs.len()));
    keys(&mut state, &store, "\n");
    keys(&mut state, &store, "My own plan");
    let effects = noted_tui::update(
        &mut state,
        Msg::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
    );
    let [Effect::Op { request, .. }] = effects.as_slice() else {
        panic!("{effects:?}")
    };
    let OpRequest::Create(_, new) = request.as_ref() else {
        panic!("{request:?}")
    };
    assert_eq!((new.kind, new.title.as_str()), (Kind::Todo, "My own plan"));
    assert!(new.own_stages);
    assert_eq!(new.workflow, None);
    // The op writes a todo with no workflow and the one stage "Done".
    let reply = noted_tui::app::perform(
        &store,
        "test",
        &Effect::Op {
            owner: noted_tui::ViewId::Item,
            request: request.clone(),
        },
    )
    .unwrap();
    assert!(
        matches!(&reply, Msg::OpDone(done) if done.result.is_ok()),
        "{reply:?}"
    );
    drive(&mut state, &store, [reload(&store)]);
    let index = &state.shared.index;
    let made = index
        .entries()
        .into_iter()
        .find(|e| e.title == "My own plan")
        .unwrap()
        .id;
    let todo = ops::load_item(&store, &made).unwrap().0.todo.unwrap();
    assert_eq!(todo.workflow, None);
    assert_eq!(todo.stages.len(), 1);
    assert_eq!(todo.stages[0].name, "Done");
}

/// The lines of the Stages column that carry the selection mark.
fn stage_marks(state: &State, size: (u16, u16)) -> Vec<String> {
    render_to_string(state, size.0, size.1)
        .lines()
        .map(|l| {
            l.chars()
                .take(size.0 as usize * 58 / 100)
                .collect::<String>()
        })
        .filter(|l| l.contains('\u{203a}'))
        .collect()
}

/// The graph node that holds the mark, when the graph is focused: the one marked line.
fn marked_node(state: &State) -> Option<String> {
    let marks = stage_marks(state, (160, 45));
    let [line] = marks.as_slice() else {
        return None;
    };
    let node = line.split('\u{203a}').nth(1)?;
    Some(
        node.chars()
            .take_while(|c| !"\u{2500}\u{2502}\u{25b6}".contains(*c))
            .collect::<String>()
            .trim()
            .to_owned(),
    )
}

fn probe(state: &State) -> (bool, bool, bool) {
    use noted_tui::{keymap::Action, views::item::offers};
    (
        offers(state, Action::Collapse),
        offers(state, Action::Expand),
        offers(state, Action::EditNeeds),
    )
}

#[test]
fn stage_graph_tab_moves_the_focus_between_the_list_and_the_graph() {
    let (mut state, store) = item_scene("store-v12", T1, (160, 45), "");
    // The list holds the focus: its row and, as before, the graph's node are marked.
    assert_eq!(stage_marks(&state, (160, 45)).len(), 2);
    assert_eq!(probe(&state), (false, false, true));
    keys(&mut state, &store, "\t");
    // The graph holds it: only the node is marked and the stage is still the selected one.
    assert_eq!(
        marked_node(&state).as_deref(),
        Some("\u{25cf} Request Okta PAM OPA")
    );
    assert_eq!(probe(&state), (false, true, true));
    // Tab goes on to the next region; S-Tab comes back to the stages, on the list.
    keys(&mut state, &store, "\t");
    assert_eq!(probe(&state), (false, false, false));
    assert!(stage_marks(&state, (160, 45)).is_empty());
    assert!(render_to_string(&state, 160, 45).contains("\u{203a} State"));
    keys(&mut state, &store, "\u{b}");
    assert_eq!(stage_marks(&state, (160, 45)).len(), 2);
    // From the graph, S-Tab gives the focus back to the list of the same stage.
    keys(&mut state, &store, "\t\u{b}");
    assert_eq!(stage_marks(&state, (160, 45)).len(), 2);
    assert_eq!(probe(&state), (false, false, true));
}

#[test]
fn stage_graph_arrows_and_hjkl_walk_along_the_edges_as_graph_step_does() {
    let (mut state, store) = item_scene("store-v12", T1, (160, 45), "\t");
    let at = |state: &State| marked_node(state).unwrap();
    assert!(at(&state).contains("Request"));
    keys(&mut state, &store, "l");
    assert!(at(&state).contains("Provision"));
    assert_eq!(probe(&state), (true, true, true));
    let right = update(
        &mut state,
        Msg::Key(noted_tui::keymap::press("Right").unwrap()),
    );
    assert!(right.is_empty());
    assert!(at(&state).contains("Send"));
    assert_eq!(probe(&state), (true, false, true));
    keys(&mut state, &store, "l");
    assert!(
        at(&state).contains("Send"),
        "past the last layer nothing moves"
    );
    keys(&mut state, &store, "h");
    update(
        &mut state,
        Msg::Key(noted_tui::keymap::press("Left").unwrap()),
    );
    assert!(at(&state).contains("Request"));
    keys(&mut state, &store, "G");
    assert!(at(&state).contains("Send"));
    keys(&mut state, &store, "g");
    assert!(at(&state).contains("Request"));
    // Request is alone in its layer: Up and Down have nowhere to go.
    keys(&mut state, &store, "jjkk");
    assert!(at(&state).contains("Request"));
}

#[test]
fn stage_graph_up_and_down_walk_inside_a_layer_and_the_list_cursor_follows() {
    // Provision and Send need only Request, so they share the second layer.
    let (mut state, store) = item_scene("store-v12", T1, (160, 45), "");
    let id = id_of(&state, T1);
    let hash = state.shared.index.get(&id).unwrap().hash;
    ops::edit_stages(
        &store,
        &id,
        ops::StagesEdit::SetNeeds {
            stage: "s20003".into(),
            needs: vec!["s20001".into()],
        },
        Expect::Hash(hash),
        "fixture",
    )
    .unwrap();
    drive(&mut state, &store, [reload(&store)]);
    keys(&mut state, &store, "\tl");
    let at = |state: &State| marked_node(state).unwrap();
    assert!(at(&state).contains("Provision"));
    let before = documents(&store);
    let walk = |state: &mut State, script: &str| {
        let mut effects = vec![];
        for c in script.chars() {
            effects.extend(update(
                state,
                Msg::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE)),
            ));
        }
        assert!(effects.is_empty(), "walking is a selection: {effects:?}");
    };
    let key = |state: &mut State, name: &str| {
        let effects = update(state, Msg::Key(noted_tui::keymap::press(name).unwrap()));
        assert!(effects.is_empty(), "{name}: {effects:?}");
    };
    // Up from the first stage of the layer has nowhere to go.
    walk(&mut state, "k");
    assert!(at(&state).contains("Provision"));
    walk(&mut state, "j");
    assert!(at(&state).contains("Send"));
    assert_eq!(probe(&state), (true, false, true));
    // The list cursor is the stage walked to: r renames it.
    keys(&mut state, &store, "r");
    let frame = render_to_string(&state, 160, 45);
    assert!(
        frame.contains("rename stage") && frame.contains("Send welcome mail"),
        "{frame}"
    );
    keys(&mut state, &store, "\x1b");
    assert!(at(&state).contains("Send"), "the focus survives the prompt");
    // Down from the last stage of the layer has nowhere to go either.
    walk(&mut state, "j");
    assert!(at(&state).contains("Send"));
    walk(&mut state, "k");
    assert!(at(&state).contains("Provision"));
    key(&mut state, "Down");
    assert!(at(&state).contains("Send"));
    key(&mut state, "Up");
    assert!(at(&state).contains("Provision"));
    keys(&mut state, &store, "r");
    let frame = render_to_string(&state, 160, 45);
    assert!(
        frame.contains("rename stage") && frame.contains("Provision Slurm account"),
        "{frame}"
    );
    keys(&mut state, &store, "\x1b");
    assert_eq!(documents(&store), before, "walking writes nothing");
}

#[test]
fn stage_graph_list_keys_act_on_the_focused_node_with_the_drawn_hash() {
    use noted_tui::app::OpRequest;
    let enter =
        |state: &mut State| update(state, Msg::Key(noted_tui::keymap::press("Enter").unwrap()));
    let (mut state, store) = item_scene("store-v12", T1, (160, 45), "\tl");
    let id = id_of(&state, T1);
    let hash = state.shared.index.get(&id).unwrap().hash;
    let edit = |effects: &[Effect]| match effects {
        [Effect::Op { request, .. }] => match request.as_ref() {
            OpRequest::EditStages {
                id: i,
                expect,
                edit,
            } => {
                assert_eq!((*i, *expect), (id, Expect::Hash(hash)));
                edit.clone()
            }
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    };
    keys(&mut state, &store, "r");
    assert!(render_to_string(&state, 160, 45).contains("rename stage"));
    keys(&mut state, &store, "!");
    assert_eq!(
        edit(&enter(&mut state)),
        ops::StagesEdit::Rename {
            stage: "s20002".into(),
            name: "Provision Slurm account!".into()
        }
    );
    assert!(marked_node(&state).unwrap().contains("Provision"));
    keys(&mut state, &store, "a");
    keys(&mut state, &store, "Review");
    assert_eq!(
        edit(&enter(&mut state)),
        ops::StagesEdit::Add {
            name: "Review".into(),
            after: Some("s20002".into())
        }
    );
    keys(&mut state, &store, "d");
    assert!(render_to_string(&state, 160, 45).contains("remove stage Provision Slurm account?"));
    let effects = keys_effects(&mut state, "y");
    assert_eq!(
        edit(&effects),
        ops::StagesEdit::Remove {
            stage: "s20002".into()
        }
    );
    keys(&mut state, &store, "n");
    assert!(render_to_string(&state, 160, 45).contains("choose stage needs"));
    assert!(matches!(
        edit(&enter(&mut state)),
        ops::StagesEdit::SetNeeds { stage, .. } if stage == "s20002"
    ));
}

#[test]
fn stage_graph_move_and_status_keys_act_on_the_focused_node_with_the_drawn_hash() {
    use noted_tui::app::OpRequest;
    let (mut state, _store) = item_scene("store-v12", T1, (160, 45), "\tl");
    let id = id_of(&state, T1);
    let hash = state.shared.index.get(&id).unwrap().hash;
    let press = |state: &mut State, name: &str| {
        update(state, Msg::Key(noted_tui::keymap::press(name).unwrap()))
    };
    let single = |effects: Vec<Effect>| -> OpRequest {
        match <[Effect; 1]>::try_from(effects) {
            Ok([Effect::Op { request, .. }]) => *request,
            other => panic!("{other:?}"),
        }
    };
    let on_graph = |state: &State| {
        assert!(marked_node(state).unwrap().contains("Provision"));
        assert!(noted_tui::views::item::offers(
            state,
            noted_tui::keymap::Action::Expand
        ));
    };
    for (key, to) in [("J", 2), ("K", 0)] {
        match single(press(&mut state, key)) {
            OpRequest::EditStages {
                id: i,
                expect,
                edit: ops::StagesEdit::Move { stage, to: t },
            } => assert_eq!(
                (i, expect, stage.as_str(), t),
                (id, Expect::Hash(hash), "s20002", to),
                "{key}"
            ),
            other => panic!("{key}: {other:?}"),
        }
        on_graph(&state);
    }
    let set_stage = |request: OpRequest| match request {
        OpRequest::SetStage {
            id: i,
            stage,
            status,
            expect,
        } => (i, stage, status, expect),
        other => panic!("{other:?}"),
    };
    let done = set_stage(single(press(&mut state, "Space")));
    assert_eq!(
        done,
        (
            id,
            "s20002".to_owned(),
            StageStatus::Done,
            Expect::Hash(hash)
        )
    );
    on_graph(&state);
    assert!(press(&mut state, "s").is_empty());
    let chosen = set_stage(single(press(&mut state, "Enter")));
    assert_eq!(
        (chosen.0, chosen.1.as_str(), chosen.3),
        (id, "s20002", Expect::Hash(hash))
    );
    on_graph(&state);
}

fn keys_effects(state: &mut State, script: &str) -> Vec<Effect> {
    script
        .chars()
        .flat_map(|c| {
            update(
                state,
                Msg::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE)),
            )
        })
        .collect()
}

#[test]
fn stage_graph_there_is_no_focus_where_no_graph_is_drawn() {
    // A todo with no edge to draw: Tab goes to the next region, as before.
    let (mut state, store) = item_scene("store-basic", TODO, (160, 45), "");
    assert!(!render_to_string(&state, 160, 45).contains('\u{25b6}'));
    assert_eq!(probe(&state), (false, false, true));
    keys(&mut state, &store, "\t");
    assert_eq!(probe(&state), (false, false, false));
    // The compact view keeps v1.2's list, with the graph or without it.
    let (mut state, store) = item_scene("store-v12", T1, (80, 24), "");
    keys(&mut state, &store, "\t");
    assert_eq!(probe(&state), (false, false, false));
    keys(&mut state, &store, "\u{b}l");
    assert_eq!(probe(&state), (false, false, true));
}

#[test]
fn stage_graph_focus_falls_back_to_the_list_when_the_graph_is_not_drawn_any_more() {
    let (mut state, store) = item_scene("store-v12", T1, (160, 45), "\t");
    assert_eq!(probe(&state), (false, true, true));
    // A resize to the compact layout draws no graph focus; back again, the list holds the focus.
    drive(
        &mut state,
        &store,
        [Msg::Resize {
            width: 80,
            height: 24,
        }],
    );
    assert_eq!(probe(&state), (false, false, true));
    drive(
        &mut state,
        &store,
        [Msg::Resize {
            width: 160,
            height: 45,
        }],
    );
    assert_eq!(probe(&state), (false, false, true));
    assert_eq!(stage_marks(&state, (160, 45)).len(), 2);
    // An edit that removes the last edge: Tab leaves the stages, there is no graph to enter.
    keys(&mut state, &store, "\t");
    assert_eq!(probe(&state), (false, true, true));
    let id = id_of(&state, T1);
    for stage in ["s20002", "s20003"] {
        let hash = ops::load_item(&store, &id).unwrap().1;
        ops::edit_stages(
            &store,
            &id,
            ops::StagesEdit::SetNeeds {
                stage: stage.into(),
                needs: vec![],
            },
            Expect::Hash(hash),
            "phone",
        )
        .unwrap();
    }
    drive(&mut state, &store, [reload(&store)]);
    assert!(!render_to_string(&state, 160, 45).contains('\u{25b6}'));
    assert_eq!(probe(&state), (false, false, true));
    keys(&mut state, &store, "\t");
    assert_eq!(probe(&state), (false, false, false));
}

#[test]
fn stage_graph_focus_frames() {
    let mut frames = String::new();
    for (w, h) in [(160, 45), (120, 40)] {
        for mode in ["colour", "plain", "ascii"] {
            let (mut state, _store) = item_scene("store-v12", T1, (w, h), "\tl");
            state.shared.theme.ascii = mode == "ascii";
            state.shared.theme.no_color = mode == "plain";
            let frame = render_to_string(&state, w, h);
            let styles = noted_tui::app::render_styled(&state, w, h);
            let context = format!("graph focus {w}x{h} {mode}");
            assert!(!styles.contains("REVERSED"), "{context}");
            assert!(
                styles
                    .lines()
                    .all(|l| l.split_whitespace().nth(1).unwrap().ends_with("/Reset")),
                "{context}: a cell has a background"
            );
            assert!(
                mode != "plain" || styles.lines().all(|l| l.contains("Reset/Reset")),
                "{context}"
            );
            assert!(
                mode != "ascii" || !frame.contains(|c| "╭╮╯╰│─┬┴┼▶●◐○▰▱›…".contains(c)),
                "{context}\n{frame}"
            );
            // Without colour the mark alone says which node holds the focus: one line of the
            // Stages column has it, the graph's, and the list row of the stage has none.
            let mark = if mode == "ascii" { '>' } else { '\u{203a}' };
            let column = |l: &str| l.chars().take(w as usize * 58 / 100).collect::<String>();
            let marked: Vec<String> = frame
                .lines()
                .map(column)
                .filter(|l| l.contains(mark) && l.contains("Provision"))
                .collect();
            assert_eq!(marked.len(), 1, "{context}\n{frame}");
            assert!(
                marked[0].find(mark) < marked[0].find("Provision"),
                "{context}"
            );
            // The mark itself stands between the edge's arrowhead and the node's glyph.
            let at_node = if mode == "ascii" {
                ">> [~] Provision"
            } else {
                "\u{25b6}\u{203a} \u{25d0} Provision"
            };
            assert!(
                marked[0].contains(at_node),
                "{context}: no mark on the node\n{frame}"
            );
            frames.push_str(&format!("=== {context}\n{frame}\n"));
        }
    }
    insta::assert_snapshot!("stage_graph_focus_frames", frames);
}

#[test]
fn zz_explore() {
    let (state, _store) = item_scene("store-v12", T1, (160, 45), "\t\t");
    let f = render_to_string(&state, 160, 45);
    println!("{}", f.lines().take(18).collect::<Vec<_>>().join("\n"));
    println!("{}", f.lines().rev().take(3).collect::<Vec<_>>().join("\n"));
}
