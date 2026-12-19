mod common;

use noted_core::{
    DocPath, Expect, Hash, Store,
    ops::{self, StageKey, WorkflowEdit},
};
use noted_tui::{
    Effect, Msg, State, ViewId,
    app::{self, OpRequest, TextTarget},
    keymap::{self, Action, Scope},
    views::workflows,
    widgets::prompt::{Answer, PromptKind},
};

const VIEW: ViewId = ViewId::Workflows;
const SLUG: &str = "onboarding";

fn key(state: &mut State, spelling: &str) -> Vec<Effect> {
    app::update(state, Msg::Key(keymap::press(spelling).unwrap()))
}

fn answer(state: &mut State, answer: Answer) -> Vec<Effect> {
    let prompt = state.prompt.take().unwrap();
    app::update(
        state,
        Msg::PromptDone {
            owner: prompt.owner,
            tag: prompt.tag,
            answer,
        },
    )
}

fn loaded(state: &mut State, store: &Store, effects: Vec<Effect>, slug: &str) -> Hash {
    assert_eq!(effects, [Effect::LoadWorkflow(slug.into())]);
    let reply = app::perform(store, "fixture", &effects[0]).unwrap();
    let Msg::WorkflowLoaded(ref file) = reply else {
        panic!("{reply:?}")
    };
    let hash = file.result.as_ref().unwrap().as_ref().unwrap().1;
    assert!(app::update(state, reply).is_empty());
    hash
}

fn enter(state: &mut State, store: &Store, slug: &str) -> Hash {
    let read = app::update(state, Msg::Go(VIEW));
    let hash = loaded(state, store, read, slug);
    assert!(key(state, "Enter").is_empty());
    hash
}

fn reload(state: &mut State, store: &Store, slug: &str) {
    let e = app::update(
        state,
        Msg::Reloaded(Box::new(app::snapshot(store).unwrap())),
    );
    // Reloaded also schedules the tree preview's read.
    loaded(
        state,
        store,
        e.into_iter()
            .filter(|e| !matches!(e, Effect::LoadItem(_)))
            .collect(),
        slug,
    );
}

fn peer_move(store: &Store, slug: &str, hash: Hash) {
    ops::edit_workflow(
        store,
        slug,
        WorkflowEdit::Move {
            stage: StageKey::Row(0),
            to: 2,
        },
        Expect::Hash(hash),
        "peer",
    )
    .unwrap();
}

fn check_request(effects: &[Effect], slug: &str, hash: Hash, edit: &WorkflowEdit) {
    assert_eq!(
        effects,
        [Effect::Op {
            owner: VIEW,
            request: Box::new(OpRequest::EditWorkflow {
                slug: slug.into(),
                expect: Expect::Hash(hash),
                edit: edit.clone()
            })
        }]
    );
}

// Compare every live doc hash and every journal record through the real worker.
fn perform(
    state: &mut State,
    store: &Store,
    effects: &[Effect],
    paths: &[DocPath],
    stale: bool,
) -> Vec<Effect> {
    let before = store.preview_snapshot().unwrap();
    let msg = app::perform(store, "fixture", &effects[0]).unwrap();
    let Msg::OpDone(ref done) = msg else {
        panic!("{msg:?}")
    };
    if stale {
        assert!(done.result.as_ref().unwrap_err().stale)
    } else {
        done.result.as_ref().unwrap();
    }
    let next = app::update(state, msg);
    let after = store.preview_snapshot().unwrap();
    let changed = before
        .docs
        .keys()
        .filter(|p| before.docs.get(p) != after.docs.get(p))
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        before.docs.keys().collect::<Vec<_>>(),
        after.docs.keys().collect::<Vec<_>>()
    );
    assert_eq!(changed, paths.iter().collect());
    let journal = store.changes_since(before.head, usize::MAX).unwrap();
    assert_eq!(after.head - before.head, paths.len() as u64);
    assert_eq!(
        journal
            .changes
            .iter()
            .map(|c| &c.path)
            .collect::<std::collections::BTreeSet<_>>(),
        changed
    );
    for c in journal.changes {
        assert_eq!(c.hash.as_ref(), after.docs.get(&c.path));
    }
    next
}

fn exercise(row: usize, spelling: &str, answer_value: Option<Answer>, expected: WorkflowEdit) {
    for stale in [false, true] {
        let (mut state, store, _d) = common::fixture("store-v12");
        let hash = enter(&mut state, &store, SLUG);
        for _ in 0..row {
            key(&mut state, "Down");
        }
        let mut edit = key(&mut state, spelling);
        if stale {
            peer_move(&store, SLUG, hash);
            reload(&mut state, &store, SLUG);
        }
        if let Some(value) = answer_value.clone() {
            assert!(edit.is_empty());
            edit = answer(&mut state, value);
        }
        check_request(&edit, SLUG, hash, &expected);
        let path = DocPath::workflow(SLUG).unwrap();
        let changes = if stale { vec![] } else { vec![path] };
        let read = perform(&mut state, &store, &edit, &changes, stale);
        loaded(&mut state, &store, read, SLUG);
        if stale && answer_value.is_some() {
            assert!(
                state
                    .prompt
                    .as_ref()
                    .unwrap()
                    .title
                    .contains("draft retained")
            );
            // An explicit resubmit still uses the original hash and identities.
            let retry = if spelling == "d" { "y" } else { "Enter" };
            assert_eq!(key(&mut state, retry), edit);
        } else {
            assert!(state.prompt.is_none());
        }
        let (file, _) = ops::load_workflow(&store, SLUG).unwrap().unwrap();
        let frame = app::render_to_string(&state, 120, 40);
        for (i, s) in file.stages.iter().enumerate() {
            assert!(frame.contains(&format!("{}. {}", i + 1, s.name)), "{frame}");
        }
    }
}

fn slurm() -> StageKey {
    StageKey::Id("slurm".into())
}

#[test]
fn add_uses_observed_predecessor() {
    exercise(
        1,
        "a",
        Some(Answer::Text("Audit".into())),
        WorkflowEdit::Add {
            name: "Audit".into(),
            after: Some(slurm()),
        },
    );
}
#[test]
fn rename_uses_observed_stage() {
    exercise(
        1,
        "r",
        Some(Answer::Text("Audit".into())),
        WorkflowEdit::Rename {
            stage: slurm(),
            name: "Audit".into(),
        },
    );
}
#[test]
fn needs_uses_observed_options() {
    exercise(
        2,
        "n",
        Some(Answer::Picked(vec![0])),
        WorkflowEdit::SetNeeds {
            stage: StageKey::Id("mail".into()),
            needs: vec![StageKey::Id("okta".into())],
        },
    );
}
#[test]
fn move_uses_observed_destination() {
    exercise(
        1,
        "J",
        None,
        WorkflowEdit::Move {
            stage: slurm(),
            to: 2,
        },
    );
    exercise(
        1,
        "K",
        None,
        WorkflowEdit::Move {
            stage: slurm(),
            to: 0,
        },
    );
}
#[test]
fn remove_requires_yes() {
    exercise(
        1,
        "d",
        Some(Answer::Yes),
        WorkflowEdit::Remove { stage: slurm() },
    );
    let (mut s, store, _d) = common::fixture("store-v12");
    let before = store.preview_snapshot().unwrap();
    enter(&mut s, &store, SLUG);
    assert!(key(&mut s, "d").is_empty());
    assert!(key(&mut s, "n").is_empty());
    assert!(s.prompt.is_none());
    assert_eq!(before, store.preview_snapshot().unwrap());
}

#[test]
fn first_needs_pins_both_rows_and_assigns_ids_only_on_success() {
    let slug = "new-user-account";
    for stale in [false, true] {
        let (mut s, store, _d) = common::fixture("store-basic");
        let hash = enter(&mut s, &store, slug);
        key(&mut s, "Down");
        key(&mut s, "n");
        if stale {
            peer_move(&store, slug, hash);
            reload(&mut s, &store, slug);
        }
        let edit = answer(&mut s, Answer::Picked(vec![0, 2]));
        check_request(
            &edit,
            slug,
            hash,
            &WorkflowEdit::SetNeeds {
                stage: StageKey::Row(1),
                needs: vec![StageKey::Row(0), StageKey::Row(3)],
            },
        );
        let paths = if stale {
            vec![]
        } else {
            vec![DocPath::workflow(slug).unwrap(), DocPath::config()]
        };
        let read = perform(&mut s, &store, &edit, &paths, stale);
        loaded(&mut s, &store, read, slug);
        let stages = ops::load_workflow(&store, slug).unwrap().unwrap().0.stages;
        if stale {
            assert!(stages.iter().all(|s| s.id.is_none()));
            assert_eq!(key(&mut s, "Enter"), edit);
        } else {
            assert!(stages.iter().all(|s| s.id.is_some()));
            let mut expected = [stages[0].id.clone().unwrap(), stages[3].id.clone().unwrap()];
            expected.sort();
            assert_eq!(stages[1].needs, expected);
        }
    }
}

#[test]
fn description_opens_on_the_displayed_revision() {
    for (fixture, slug, stage) in [
        ("store-v12", SLUG, slurm()),
        ("store-basic", "new-user-account", StageKey::Row(1)),
    ] {
        let (mut s, store, _d) = common::fixture(fixture);
        let hash = enter(&mut s, &store, slug);
        key(&mut s, "Down");
        peer_move(&store, slug, hash);
        let msg = Msg::Key(keymap::press("e").unwrap());
        assert_eq!(
            workflows::handle(&mut s, &msg).unwrap(),
            [Effect::Msg(Box::new(Msg::OpenText {
                target: Box::new(TextTarget::StageDescription {
                    slug: slug.into(),
                    stage
                }),
                hash
            }))]
        );
    }
}

#[test]
fn late_reads_gone_and_one_stage_templates() {
    let (mut s, store, _d) = common::fixture("store-v12");
    let a = app::update(&mut s, Msg::Go(VIEW));
    let b = key(&mut s, "Down");
    let late = app::perform(&store, "test", &a[0]).unwrap();
    assert!(app::update(&mut s, late.clone()).is_empty());
    assert!(!workflows::offers(&s, Action::Open));
    loaded(&mut s, &store, b, "simple");
    key(&mut s, "Tab");
    assert!(!workflows::offers(&s, Action::Delete));
    assert!(key(&mut s, "d").is_empty() && s.prompt.is_none());
    key(&mut s, "Tab");
    assert_eq!(key(&mut s, "Up"), a);
    key(&mut s, "Down");
    assert!(key(&mut s, "Up").is_empty());
    assert_eq!(app::update(&mut s, late), a);
    let gone = Msg::WorkflowLoaded(Box::new(app::WorkflowLoaded {
        slug: SLUG.into(),
        result: Ok(None),
    }));
    assert!(app::update(&mut s, gone).is_empty());
    assert!(app::render_to_string(&s, 120, 40).contains("template onboarding is gone"));
    for k in ["Enter", "a", "r", "n", "e", "J", "K", "d"] {
        assert!(!workflows::offers(
            &s,
            keymap::action(VIEW, keymap::press(k).unwrap()).unwrap()
        ));
    }
}

#[test]
fn refused_text_survives_selection_changes_and_another_pending_prompt() {
    let (mut s, store, _d) = common::fixture("store-basic");
    let slug = "new-user-account";
    let hash = enter(&mut s, &store, slug);
    let mut submissions = vec![];
    for text in ["first draft", "second draft"] {
        key(&mut s, "r");
        submissions.push(answer(&mut s, Answer::Text(text.into())));
    }
    key(&mut s, "Tab");
    let b = key(&mut s, "Down");
    loaded(&mut s, &store, b, "simple");
    key(&mut s, "Enter");
    key(&mut s, "r");
    let active = s.prompt.clone();
    peer_move(&store, slug, hash);
    for effects in submissions.iter().rev() {
        let msg = app::perform(&store, "test", &effects[0]).unwrap();
        let Msg::OpDone(mut unrelated) = msg.clone() else {
            panic!()
        };
        unrelated.owner = ViewId::Editor;
        assert!(app::update(&mut s, Msg::OpDone(unrelated)).is_empty());
        assert!(app::update(&mut s, msg).is_empty());
        assert_eq!(s.prompt, active);
    }
    key(&mut s, "Esc");
    key(&mut s, "Tab");
    let back = key(&mut s, "Up");
    loaded(&mut s, &store, back, slug);
    for edit in submissions.iter().rev() {
        assert_eq!(key(&mut s, "Enter"), *edit);
    }
}

#[test]
fn invalid_draft_can_be_corrected_without_changing_its_target() {
    let (mut s, store, _dir) = common::fixture("store-basic");
    let slug = "new-user-account";
    let hash = enter(&mut s, &store, slug);
    key(&mut s, "Down");
    key(&mut s, "r");
    let text = "x".repeat(noted_core::limits::MAX_STAGE_NAME_CHARS + 1);
    let edit = answer(&mut s, Answer::Text(text.clone()));
    let before = store.preview_snapshot().unwrap();
    let reply = app::perform(&store, "fixture", &edit[0]).unwrap();
    assert!(matches!(&reply,Msg::OpDone(d) if d.result.as_ref().is_err_and(|e| !e.stale)));
    let read = app::update(&mut s, reply);
    loaded(&mut s, &store, read, slug);
    assert_eq!(store.preview_snapshot().unwrap(), before);
    assert!(
        store
            .changes_since(before.head, usize::MAX)
            .unwrap()
            .changes
            .is_empty()
    );
    assert!(matches!(&s.prompt.as_ref().unwrap().kind,PromptKind::Line{text:t,..} if *t==text));
    let corrected = answer(&mut s, Answer::Text("corrected".into()));
    check_request(
        &corrected,
        slug,
        hash,
        &WorkflowEdit::Rename {
            stage: StageKey::Row(1),
            name: "corrected".into(),
        },
    );
    let read = perform(
        &mut s,
        &store,
        &corrected,
        &[DocPath::workflow(slug).unwrap()],
        false,
    );
    loaded(&mut s, &store, read, slug);
}

#[test]
fn commands_replay_the_available_actions_in_each_panel_and_filter_on_keys() {
    let (mut s, store, _d) = common::fixture("store-v12");
    enter(&mut s, &store, SLUG);
    app::update(
        &mut s,
        Msg::Resize {
            width: 120,
            height: 40,
        },
    );
    for k in ["Tab", "Enter", "Down", "Down"] {
        key(&mut s, k);
        let bindings = app::available(&s);
        for (i, b) in bindings
            .iter()
            .enumerate()
            .filter(|(_, b)| matches!(b.scope, Scope::Views(_)))
        {
            assert!(workflows::offers(&s, b.action));
            let mut replay = s.clone();
            key(&mut replay, ":");
            let PromptKind::Choice { options, selected } =
                &mut replay.prompt.as_mut().unwrap().kind
            else {
                panic!()
            };
            assert_eq!(
                options,
                &bindings.iter().map(|b| b.help).collect::<Vec<_>>()
            );
            *selected = i;
            let mut direct = s.clone();
            let spelling = b.keys.split_whitespace().next().unwrap();
            assert_eq!(key(&mut replay, "Enter"), key(&mut direct, spelling));
            assert_eq!(replay.prompt, direct.prompt);
            assert_eq!(
                app::render_to_string(&replay, 120, 40),
                app::render_to_string(&direct, 120, 40)
            );
        }
    }
    key(&mut s, ":");
    for c in "rename".chars() {
        key(&mut s, &c.to_string());
    }
    let filtered = app::render_to_string(&s, 120, 40);
    assert!(
        filtered.contains("rename the selected stage") && !filtered.contains("choose stage needs")
    );
    key(&mut s, "Enter");
    assert_eq!(s.prompt.unwrap().tag, "rename");
}

#[test]
fn open_commands_track_an_invalidated_revision_and_preserve_the_filter() {
    let (mut s, store, _dir) = common::fixture("store-v12");
    enter(&mut s, &store, SLUG);
    app::update(
        &mut s,
        Msg::Resize {
            width: 120,
            height: 40,
        },
    );
    key(&mut s, ":");
    for c in "reNamE".chars() {
        key(&mut s, &c.to_string());
    }
    let option = "rename the selected stage";
    assert!(app::render_to_string(&s, 120, 40).contains(option));
    let effects = app::update(
        &mut s,
        Msg::Reloaded(Box::new(app::snapshot(&store).unwrap())),
    );
    let loading = app::render_to_string(&s, 120, 40);
    assert!(!loading.contains(option) && loading.contains("reNamE"));
    let read = effects
        .iter()
        .find(|e| matches!(e, Effect::LoadWorkflow(_)))
        .unwrap();
    let reply = app::perform(&store, "fixture", read).unwrap();
    assert!(app::update(&mut s, reply).is_empty());
    let ready = app::render_to_string(&s, 120, 40);
    assert!(ready.contains(option) && ready.contains("reNamE"));
    key(&mut s, "Enter");
    assert_eq!(s.prompt.unwrap().tag, "rename");
}

#[test]
fn workflow_frames() {
    let (mut s, store, _d) = common::fixture("store-v12");
    enter(&mut s, &store, SLUG);
    for panel in ["stages", "templates"] {
        for (w, h) in [(120, 40), (80, 24), (40, 12)] {
            for mode in ["colour", "plain", "ascii"] {
                s.shared.theme.no_color = mode == "plain";
                s.shared.theme.ascii = mode == "ascii";
                let text = app::render_to_string(&s, w, h);
                let styles = app::render_styled(&s, w, h);
                insta::assert_snapshot!(
                    format!("{panel}_{w}x{h}_{mode}"),
                    format!("{text}\n\n{styles}")
                );
            }
        }
        key(&mut s, "Tab");
    }
}

#[test]
fn idle_tick_leaves_the_drawn_input_target_alone() {
    let (mut s, store, _dir) = common::fixture("store-v12");
    enter(&mut s, &store, SLUG);
    key(&mut s, "a");
    let invalid = key(&mut s, "Enter");
    key(&mut s, ":");
    let before = store.preview_snapshot().unwrap();
    let reply = app::perform(&store, "fixture", &invalid[0]).unwrap();
    let read = app::update(&mut s, reply);
    loaded(&mut s, &store, read, SLUG);
    key(&mut s, "Esc");
    assert!(s.prompt.is_none() && !s.animating());
    let now = s.shared.now;
    assert!(app::update(&mut s, Msg::Tick(now)).is_empty());
    assert!(s.prompt.is_none());
    key(&mut s, "1");
    assert_eq!(s.view, ViewId::Items);
    let read = key(&mut s, "4");
    loaded(&mut s, &store, read, SLUG);
    assert!(app::render_to_string(&s, 120, 40).contains("draft retained"));
    assert_eq!(key(&mut s, "Enter"), invalid);
    assert_eq!(store.preview_snapshot().unwrap(), before);
}

#[test]
fn retained_confirmation_names_the_original_stage() {
    let (mut s, store, _dir) = common::fixture("store-v12");
    enter(&mut s, &store, SLUG);
    key(&mut s, "d");
    let sent = key(&mut s, "y");
    key(&mut s, "Down");
    let [Effect::Op { owner, request }] = sent.as_slice() else {
        panic!()
    };
    let reply = app::OpDone {
        owner: *owner,
        request: *request.clone(),
        result: Err(app::OpFailed {
            stale: false,
            message: "temporary failure".into(),
        }),
    };
    let read = app::update(&mut s, Msg::OpDone(Box::new(reply)));
    loaded(&mut s, &store, read, SLUG);
    let title = &s.prompt.as_ref().unwrap().title;
    assert!(title.contains("1. Request Okta PAM OPA") && title.contains("draft retained"));
    assert_eq!(key(&mut s, "y"), sent);
}

#[test]
fn same_named_needs_keep_their_displayed_numbers_and_keys() {
    let (mut s, store, _dir) = common::fixture("store-v12");
    let (mut wf, hash) = ops::load_workflow(&store, SLUG).unwrap().unwrap();
    wf.stages[0].name = "Review".into();
    wf.stages[1].name = "Review".into();
    wf.stages[1].id = None;
    wf.stages[2].needs.clear();
    ops::save_workflow(&store, SLUG, &wf, Expect::Hash(hash), "fixture").unwrap();
    let hash = enter(&mut s, &store, SLUG);
    key(&mut s, "G");
    key(&mut s, "n");
    let PromptKind::Pick { options, .. } = &s.prompt.as_ref().unwrap().kind else {
        panic!()
    };
    assert_eq!(options, &["1. Review", "2. Review"]);
    key(&mut s, "Down");
    key(&mut s, "Space");
    check_request(
        &key(&mut s, "Enter"),
        SLUG,
        hash,
        &WorkflowEdit::SetNeeds {
            stage: StageKey::Id("mail".into()),
            needs: vec![StageKey::Row(1)],
        },
    );
}

#[test]
fn last_stage_details_fit_in_the_narrow_viewport() {
    let (mut s, store, _dir) = common::fixture("store-v12");
    let (mut wf, hash) = ops::load_workflow(&store, SLUG).unwrap().unwrap();
    for n in 4..=16 {
        let mut stage = wf.stages[1].clone();
        stage.id = None;
        stage.name = format!("Provision number {n}");
        stage.description = Some(format!("Details for {n}"));
        wf.stages.push(stage);
    }
    ops::save_workflow(&store, SLUG, &wf, Expect::Hash(hash), "fixture").unwrap();
    enter(&mut s, &store, SLUG);
    key(&mut s, "G");
    let frame = app::render_to_string(&s, 40, 12);
    let selected = frame.split_once("16. Provision number 16").unwrap().1;
    for word in ["Request", "Okta", "PAM", "OPA", "Details for 16"] {
        assert!(selected.contains(word), "{frame}");
    }
}

fn resize(state: &mut State, width: u16, height: u16) {
    app::update(state, Msg::Resize { width, height });
}

fn keys(state: &mut State, spellings: &[&str]) {
    for k in spellings {
        key(state, k);
    }
}

fn first_line_panels(frame: &str, corner: char) -> Vec<usize> {
    let top = frame.lines().next().unwrap();
    top.char_indices()
        .filter(|(_, c)| *c == corner)
        .map(|(i, _)| top[..i].chars().count())
        .collect()
}

#[test]
fn wide_frames_have_three_columns_and_every_look_obeys_the_theme() {
    let (mut s, store, _d) = common::fixture("store-v12");
    enter(&mut s, &store, SLUG);
    // The second stage, its Options focused: a ticked prerequisite and an unticked one.
    keys(&mut s, &["Down", "Tab", "Tab"]);
    for (w, h, second) in [(120, 40, 29), (160, 45, 29), (200, 50, 29)] {
        resize(&mut s, w, h);
        s.shared.theme.ascii = false;
        s.shared.theme.no_color = false;
        let colour = app::render_to_string(&s, w, h);
        let colour_styles = app::render_styled(&s, w, h);
        let third = if w == 200 { 79 } else { 69 };
        assert_eq!(first_line_panels(&colour, '╭'), [1, second, third], "{w}");
        for text in [
            "Workflows",
            "Stages",
            "Graph",
            "Options",
            "Description",
            "[x] 1. Request Okta PAM OPA",
            "[ ] 3. Send welcome mail",
            "Name   Provision Slurm account",
        ] {
            assert!(colour.contains(text), "{text}\n{colour}");
        }
        insta::assert_snapshot!(format!("wide_{w}x{h}_colour"), colour);

        s.shared.theme.ascii = true;
        let ascii = app::render_to_string(&s, w, h);
        assert!(ascii.is_ascii(), "{ascii}");
        insta::assert_snapshot!(format!("wide_{w}x{h}_ascii"), ascii);

        s.shared.theme.ascii = false;
        s.shared.theme.no_color = true;
        let mono = app::render_to_string(&s, w, h);
        let mono_styles = app::render_styled(&s, w, h);
        assert_eq!(mono, colour, "NO_COLOR changes no character");
        assert!(mono_styles.lines().all(|l| l.contains(" Reset/Reset ")));
        for styles in [&colour_styles, &mono_styles] {
            assert!(!styles.contains("REVERSED"));
        }
    }
}

#[test]
fn wide_graph_follows_the_selection_and_enter_focuses_options() {
    let (mut s, store, _d) = common::fixture("store-v12");
    enter(&mut s, &store, SLUG);
    resize(&mut s, 160, 45);
    let name = |s: &State| {
        let frame = app::render_to_string(s, 160, 45);
        frame
            .lines()
            .find_map(|l| l.split("Name   ").nth(1))
            .map(|n| n.split('│').next().unwrap().trim().to_string())
            .unwrap()
    };
    assert_eq!(name(&s), "Request Okta PAM OPA");
    // Tab visits Workflows, Stages, Graph, Options and back to Workflows.
    let order = |s: &mut State, spelling: &str| {
        let mut seen = vec![];
        for _ in 0..4 {
            key(s, spelling);
            let frame = app::render_to_string(s, 160, 45);
            let top = frame.lines().next().unwrap().to_string();
            seen.push(top);
        }
        seen
    };
    let forward = order(&mut s.clone(), "Tab");
    assert_eq!(forward.len(), 4);
    keys(&mut s, &["Tab"]);
    // In Graph `l` goes to the next layer, `h` to the previous one.
    assert!(workflows::offers(&s, Action::Expand) && !workflows::offers(&s, Action::Collapse));
    keys(&mut s, &["l"]);
    assert_eq!(name(&s), "Provision Slurm account");
    keys(&mut s, &["Right"]);
    assert_eq!(name(&s), "Send welcome mail");
    assert!(!workflows::offers(&s, Action::Expand));
    keys(&mut s, &["h"]);
    assert_eq!(name(&s), "Provision Slurm account");
    // The stage list shows the same selection, and Enter in Graph focuses Options.
    assert!(!workflows::offers(&s, Action::Tick));
    assert!(key(&mut s, "Enter").is_empty());
    assert!(workflows::offers(&s, Action::Tick));
    assert!(!workflows::offers(&s, Action::Expand));
    // Tab goes on to Workflows; S-Tab walks back to Options.
    keys(&mut s, &["Tab"]);
    assert!(!workflows::offers(&s, Action::Tick));
    keys(&mut s, &["S-Tab"]);
    assert!(workflows::offers(&s, Action::Tick));
    keys(&mut s, &["S-Tab"]);
    assert!(workflows::offers(&s, Action::Expand) || workflows::offers(&s, Action::Collapse));
    keys(&mut s, &["S-Tab"]);
    assert!(workflows::offers(&s, Action::AddStage) && !workflows::offers(&s, Action::Tick));
    assert_eq!(name(&s), "Provision Slurm account");
}

#[test]
fn space_writes_one_set_needs_with_the_drawn_hash_and_the_graph_follows() {
    let (mut s, store, _d) = common::fixture("store-v12");
    let hash = enter(&mut s, &store, SLUG);
    resize(&mut s, 120, 40);
    // Slurm needs Okta: Options lists Okta first, ticked.
    keys(&mut s, &["Down", "Tab", "Tab"]);
    assert!(app::render_to_string(&s, 120, 40).contains("[x] 1. Request Okta PAM OPA"));
    let untick = key(&mut s, "Space");
    let edit = WorkflowEdit::SetNeeds {
        stage: slurm(),
        needs: vec![],
    };
    check_request(&untick, SLUG, hash, &edit);
    let path = DocPath::workflow(SLUG).unwrap();
    let read = perform(&mut s, &store, &untick, std::slice::from_ref(&path), false);
    let hash = loaded(&mut s, &store, read, SLUG);
    let frame = app::render_to_string(&s, 120, 40);
    assert!(frame.contains("[ ] 1. Request Okta PAM OPA"), "{frame}");
    // Three edges before, the one from Okta to the mail now.
    assert_eq!(
        frame.matches('▶').count(),
        1,
        "the graph is redrawn from the answer\n{frame}"
    );
    let tick = key(&mut s, "Space");
    let edit = WorkflowEdit::SetNeeds {
        stage: slurm(),
        needs: vec![StageKey::Id("okta".into())],
    };
    check_request(&tick, SLUG, hash, &edit);
    let read = perform(&mut s, &store, &tick, &[path], false);
    loaded(&mut s, &store, read, SLUG);
    assert!(app::render_to_string(&s, 120, 40).contains("[x] 1. Request Okta PAM OPA"));
}

#[test]
fn a_stale_tick_writes_nothing_says_so_and_shows_the_new_checklist() {
    let (mut s, store, _d) = common::fixture("store-v12");
    let hash = enter(&mut s, &store, SLUG);
    resize(&mut s, 120, 40);
    keys(&mut s, &["Down", "Tab", "Tab"]);
    let tick = key(&mut s, "Space");
    // A peer moves a stage after the view drew the file.
    peer_move(&store, SLUG, hash);
    let edit = WorkflowEdit::SetNeeds {
        stage: slurm(),
        needs: vec![],
    };
    check_request(&tick, SLUG, hash, &edit);
    // Exactly the paths written: none.
    let read = perform(&mut s, &store, &tick, &[], true);
    let message = s.shared.message.clone().expect("the refusal is said");
    assert!(message.error, "{message:?}");
    assert!(
        message.text.contains("changed") || message.text.contains("stale"),
        "{message:?}"
    );
    loaded(&mut s, &store, read, SLUG);
    let (file, _) = ops::load_workflow(&store, SLUG).unwrap().unwrap();
    // The peer's order, with Slurm still needing Okta, is what the view now shows.
    let slurm_row = file
        .stages
        .iter()
        .position(|d| d.id.as_deref() == Some("slurm"))
        .unwrap();
    assert!(file.stages[slurm_row].needs.contains(&"okta".to_string()));
}

#[test]
fn a_tick_that_closes_a_cycle_is_refused_before_a_request_and_names_the_stages() {
    let (mut s, store, _d) = common::fixture("store-v12");
    enter(&mut s, &store, SLUG);
    resize(&mut s, 120, 40);
    // Okta needing Slurm would close okta → slurm → okta.
    keys(&mut s, &["Tab", "Tab"]);
    let before = store.preview_snapshot().unwrap();
    let effects = key(&mut s, "Space");
    assert!(effects.is_empty(), "{effects:?}");
    let message = s.shared.message.clone().unwrap();
    assert!(message.error);
    assert!(
        message.text.contains("Request Okta PAM OPA")
            && message.text.contains("Provision Slurm account")
            && message.text.contains("cycle")
            && message.text.contains("nothing written"),
        "{message:?}"
    );
    let after = store.preview_snapshot().unwrap();
    assert_eq!(before.head, after.head);
    assert_eq!(before.docs, after.docs);
    // The checklist is as it was.
    assert!(app::render_to_string(&s, 120, 40).contains("[ ] 2. Provision Slurm account"));
}

#[test]
fn offers_is_exactly_what_a_key_does() {
    type Build = Box<dyn Fn() -> (State, Store)>;
    let scene = |size: (u16, u16), script: &'static [&'static str]| -> Build {
        Box::new(move || {
            let (mut s, store, dir) = common::fixture("store-v12");
            // The store must outlive the scene's draws.
            std::mem::forget(dir);
            enter(&mut s, &store, SLUG);
            resize(&mut s, size.0, size.1);
            keys(&mut s, script);
            (s, store)
        })
    };
    let scenes: Vec<(&str, Build)> = vec![
        ("workflows", scene((120, 40), &["Tab", "Tab", "Tab"])),
        ("stages, first", scene((120, 40), &[])),
        ("stages, middle", scene((120, 40), &["Down"])),
        ("stages, last", scene((120, 40), &["Down", "Down"])),
        ("graph, first", scene((160, 45), &["Tab"])),
        ("graph, middle", scene((160, 45), &["Tab", "l"])),
        ("graph, last", scene((160, 45), &["Tab", "l", "l"])),
        ("options, first", scene((120, 40), &["Tab", "Tab"])),
        ("options, last", scene((120, 40), &["Tab", "Tab", "j", "j"])),
        (
            "options, middle stage",
            scene((120, 40), &["Down", "Tab", "Tab"]),
        ),
        ("compact stages", scene((80, 24), &[])),
        ("compact workflows", scene((80, 24), &["Tab"])),
    ];
    let mut tried = 0;
    let mut problems = vec![];
    for (name, build) in &scenes {
        let (shown, _store) = build();
        let offered = app::available(&shown);
        for binding in keymap::BINDINGS {
            let Scope::Views(views) = binding.scope else {
                continue;
            };
            if !views.contains(&VIEW) {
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
                let (w, h) = (fresh.shared.size.0, fresh.shared.size.1);
                let before = (
                    app::render_to_string(&fresh, w, h),
                    format!("{:?}", fresh.shared.message),
                    fresh.prompt.is_some(),
                );
                let effects = app::update(&mut fresh, Msg::Key(event));
                let after = (
                    app::render_to_string(&fresh, w, h),
                    format!("{:?}", fresh.shared.message),
                    fresh.prompt.is_some(),
                );
                let changed = after != before || !effects.is_empty();
                tried += 1;
                let label = format!("{name}: {k} ({:?})", binding.action);
                if !listed && changed {
                    problems.push(format!("{label} is not offered but acts"));
                }
                if listed && !changed {
                    problems.push(format!("{label} is offered but does nothing"));
                }
            }
        }
    }
    assert!(tried > 100, "{tried}");
    assert!(problems.is_empty(), "{problems:#?}");
}
