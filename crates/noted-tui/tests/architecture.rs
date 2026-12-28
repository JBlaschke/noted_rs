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
    assert_eq!(state.view, ViewId::Items);
    send(&mut state, KeyCode::Char('?'));
    assert_eq!(state.view, ViewId::Help);
    send(&mut state, KeyCode::Esc);
    assert_eq!(state.view, ViewId::Items);
    state.prompt = Some(Prompt::line(ViewId::Items, "test", "title", "é"));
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
            owner: ViewId::Items,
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

#[test]
fn frame_sizes_and_styles() {
    use noted_tui::app::{Message, render_styled, render_to_string};
    let (mut state, store, _dir) = common::fixture("store-basic");
    drive(
        &mut state,
        &store,
        [Msg::Reloaded(Box::new(snapshot(&store).unwrap()))],
    );
    state.shared.sync = SyncIndicator::Pending(3);
    state.shared.message = Some(Message::info("saved"));
    for (width, height) in [(200, 50), (160, 45), (120, 40), (80, 24), (40, 12)] {
        for (mode, ascii, no_color) in [
            ("color", false, false),
            ("ascii", true, false),
            ("mono", false, true),
        ] {
            state.shared.theme.ascii = ascii;
            state.shared.theme.no_color = no_color;
            let text = render_to_string(&state, width, height);
            let styles = render_styled(&state, width, height);
            let status = text.lines().last().unwrap();
            assert!(
                status.contains("noted  Cluster notes  Items") && status.ends_with("3 pending")
            );
            assert!(text.lines().nth_back(1).unwrap().ends_with("? help"));
            if width >= 60 {
                assert!(status.contains("saved"));
            } else {
                assert!(text.lines().nth_back(2).unwrap().contains("saved"));
            }
            assert!(!ascii || text.is_ascii());
            assert!(!styles.contains("REVERSED"));
            assert!(
                styles
                    .lines()
                    .all(|l| l.split_whitespace().nth(1).unwrap().ends_with("/Reset"))
            );
            assert!(!no_color || styles.lines().all(|l| l.contains(" Reset/Reset ")));
            insta::assert_snapshot!(
                format!("frame_{width}x{height}_{mode}"),
                format!("{text}\n\n{styles}")
            );
        }
    }
}

#[test]
fn size_class_is_a_function_of_the_terminal_size() {
    use noted_tui::app::{EXTRA_COLS, SizeClass::*, WIDE_COLS, WIDE_ROWS, size_class};
    assert_eq!((WIDE_COLS, WIDE_ROWS, EXTRA_COLS), (120, 28, 180));
    for (size, class) in [
        ((119, 40), Compact),
        ((120, 27), Compact),
        ((120, 28), Wide),
        ((179, 40), Wide),
        ((180, 40), Extra),
        ((200, 27), Compact),
        ((180, 28), Extra),
        ((0, 0), Compact),
        ((u16::MAX, u16::MAX), Extra),
    ] {
        assert_eq!(size_class(size), class, "{size:?}");
    }
    let (mut state, store, _dir) = common::fixture("store-basic");
    for ((width, height), class) in [
        ((80, 24), Compact),
        ((120, 40), Wide),
        ((200, 50), Extra),
        ((119, 50), Compact),
    ] {
        drive(&mut state, &store, [Msg::Resize { width, height }]);
        assert_eq!(state.shared.class(), class);
    }
}

#[test]
fn resizing_across_a_class_keeps_selection_filter_focus_and_the_open_prompt() {
    use noted_tui::app::render_to_string;
    let (mut state, store, _dir) = common::fixture("store-v12");
    let send = |state: &mut State, text: &str| {
        for c in text.chars() {
            let code = match c {
                '\n' => KeyCode::Enter,
                c => KeyCode::Char(c),
            };
            drive(state, &store, [key(code)]);
        }
    };
    drive(
        &mut state,
        &store,
        [Msg::Resize {
            width: 160,
            height: 45,
        }],
    );
    send(&mut state, "2jj");
    let filter = state.items.filter().clone();
    let selected = state.items.selected();
    assert!(selected.is_some());
    send(&mut state, "r");
    assert!(state.prompt.is_some());
    for (width, height) in [(80, 24), (200, 50), (119, 40), (120, 28)] {
        drive(&mut state, &store, [Msg::Resize { width, height }]);
        assert_eq!(state.items.filter(), &filter);
        assert_eq!(state.items.selected(), selected);
        assert!(state.prompt.is_some());
        assert!(render_to_string(&state, width, height).contains("rename item"));
    }
    drive(&mut state, &store, [key(KeyCode::Esc)]);
    assert!(state.prompt.is_none());
    send(&mut state, "/");
    assert_eq!(state.items.focus(), noted_tui::views::items::Focus::Filter);
    for (width, height) in [(80, 24), (200, 50)] {
        drive(&mut state, &store, [Msg::Resize { width, height }]);
        assert_eq!(state.items.focus(), noted_tui::views::items::Focus::Filter);
        assert_eq!(state.items.filter(), &filter);
        assert_eq!(state.items.selected(), selected);
    }
}

#[test]
fn composers_and_paste() {
    use noted_tui::app::render_to_string;
    let (mut state, store, _dir) = common::fixture("store-basic");
    for (name, prompt) in [
        ("line", Prompt::line(state.view, "title", "Title", "old")),
        (
            "confirm",
            Prompt::confirm(state.view, "delete", "Delete item?"),
        ),
        (
            "choice",
            Prompt::choice(
                state.view,
                "select",
                "Workflow",
                vec!["simple".into(), "onboarding".into()],
                1,
            ),
        ),
        ("palette", Prompt::commands(&state)),
    ] {
        state.prompt = Some(prompt);
        insta::assert_snapshot!(format!("composer_{name}"), render_to_string(&state, 40, 12));
    }
    state.prompt = Some(Prompt::line(state.view, "paste", "Title", "ac"));
    drive(
        &mut state,
        &store,
        [key(KeyCode::Left), Msg::Paste("b\r\nB".into())],
    );
    assert!(
        matches!(&state.prompt.as_ref().unwrap().kind,PromptKind::Line{text,cursor:4} if text=="ab Bc")
    );
}

#[test]
fn palette_replays_view_keys_and_the_editor_owns_input() {
    use noted_tui::{app::render_to_string, keymap};
    let (mut state, store, _dir) = common::fixture("store-basic");
    let id = state.shared.index.roots()[0];
    drive(
        &mut state,
        &store,
        [Msg::Resize {
            width: 50,
            height: 15,
        }],
    );
    for (view, filter, direct) in [
        (ViewId::Items, "rename", 'r'),
        (ViewId::Items, "filter by label", '#'),
        (ViewId::Item, "edit labels", '#'),
    ] {
        let dest = if view == ViewId::Item {
            Msg::OpenItem(id)
        } else {
            Msg::Go(view)
        };
        drive(&mut state, &store, [dest]);
        let mut expected = state.clone();
        drive(&mut expected, &store, [key(KeyCode::Char(direct))]);
        let actions: Vec<_> = noted_tui::app::available(&state)
            .into_iter()
            .map(|b| {
                assert!(
                    b.keys
                        .split_whitespace()
                        .all(|k| keymap::press(k).is_some())
                );
                b.help
            })
            .collect();
        drive(
            &mut state,
            &store,
            [Msg::Key(keymap::press("Ctrl-P").unwrap())],
        );
        assert!(
            matches!(&state.prompt.as_ref().unwrap().kind,PromptKind::Choice{options,..} if *options==actions)
        );
        for c in filter.chars() {
            drive(&mut state, &store, [key(KeyCode::Char(c))]);
        }
        let frame = render_to_string(&state, 50, 15);
        assert!(frame.contains(filter) && !frame.contains("move down"));
        drive(&mut state, &store, [key(KeyCode::Enter)]);
        assert_eq!(state.prompt, expected.prompt);
        drive(&mut state, &store, [key(KeyCode::Esc)]);
        let external = drive(&mut state, &store, [key(KeyCode::Char('E'))]);
        let [Effect::Edit(target, hash)] = external.as_slice() else {
            panic!("no external edit")
        };
        assert_eq!(*hash, state.shared.index.get(target).unwrap().hash);
        assert_eq!(
            noted_tui::update(&mut state, key(KeyCode::Char('e'))),
            [Effect::LoadItem(*target)]
        );
        assert_eq!(state.view, ViewId::Editor);
        for msg in [
            key(KeyCode::Char('q')),
            key(KeyCode::Char(':')),
            key(KeyCode::Char('/')),
            key(KeyCode::Char('1')),
            Msg::Key(keymap::press("Ctrl-P").unwrap()),
            Msg::Paste("one\ntwo".into()),
        ] {
            assert!(noted_tui::update(&mut state, msg).is_empty());
            assert_eq!(state.view, ViewId::Editor);
            assert!(!state.quit && state.prompt.is_none());
        }
        drive(&mut state, &store, [key(KeyCode::Esc)]);
        assert_eq!(state.view, view);
    }
}

#[test]
fn spinner_is_quiet_until_work_starts() {
    use noted_tui::app::render_to_string;
    let (mut state, store, _dir) = common::fixture("store-basic");
    state.shared.theme.ascii = true;
    let frame = |s: &State| render_to_string(s, 40, 12);
    let tick = Msg::Tick(jiff::Timestamp::UNIX_EPOCH);
    let idle = frame(&state);
    drive(&mut state, &store, [tick.clone()]);
    assert_eq!(idle, frame(&state));
    drive(&mut state, &store, [Msg::SyncStarted]);
    assert!(frame(&state).contains("| syncing"));
    drive(&mut state, &store, [tick]);
    assert!(frame(&state).contains("/ syncing"));
}

#[test]
fn markdown_resolves_links_and_keeps_word_and_grapheme_boundaries() {
    use noted_tui::widgets::markdown::render;
    let (state, _store, _dir) = common::fixture("store-basic");
    let id = state.shared.index.roots()[0];
    let body = format!(
        "[old](noted:{id}) and <noted:00000000000000000000000000> and <https://example.org> and [site](https://example.net)"
    );
    let lines = |s: &str, width| {
        render(
            s,
            &state.shared.index,
            &state.shared.theme,
            width,
            &mut state.shared.budget(),
        )
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
    };
    let line = lines(&body, 240).join(" ");
    assert!(line.contains(&format!("→ {}", state.shared.index.get(&id).unwrap().title)));
    assert!(line.contains("→ missing 00000000000000000000000000"));
    assert_eq!(line.matches("https://example.org").count(), 1);
    assert!(line.contains("site (https://example.net)"));
    assert_eq!(lines("- first second", 10), ["- first", "  second"]);
    assert_eq!(lines("> first second", 10), ["> first", "  second"]);
    assert_eq!(lines("ae\u{301}界界", 2), ["ae\u{301}", "界", "界"]);
}

#[test]
fn body_draft_is_an_exact_private_copy() {
    let (state, store, _dir) = common::fixture("store-basic");
    let text = "unsaved\r\nbody";
    let Some(Msg::DraftWritten(Ok(path))) = perform(
        &store,
        &state.shared.actor,
        &Effect::WriteDraft(text.into()),
    ) else {
        panic!("draft write failed")
    };
    assert!(path.starts_with(store.dir().join(".noted")));
    assert_eq!(std::fs::read(path).unwrap(), text.as_bytes());
}

#[test]
fn wrapped_archive_results_keep_the_selected_resource_and_navigation_visible() {
    use noted_tui::app::{JobFailed, body_area, render_to_string};

    let warnings: Vec<_> = (1..=8)
        .map(|n| format!("https://example.org/assets/missing-{n}.png: HTTP 404 Not Found"))
        .collect();
    let error = format!("archive failed: {}", warnings.join("; "));
    for (result, expected, marker) in [
        (
            Ok(warnings.clone()),
            format!("link archived: {}", warnings.join("; ")),
            "✓ link archived:",
        ),
        (
            Err(JobFailed {
                offline: false,
                message: error.clone(),
            }),
            error,
            "! archive failed:",
        ),
    ] {
        let (mut state, store, _dir) = common::fixture("store-basic");
        let id = state.shared.index.resolve("01M9SY6DNV").unwrap();
        let effects = drive(
            &mut state,
            &store,
            [
                Msg::Resize {
                    width: 40,
                    height: 12,
                },
                Msg::OpenItem(id),
                key(KeyCode::End),
                key(KeyCode::Char('x')),
            ],
        );
        assert!(
            matches!(effects.as_slice(), [Effect::Job(Job::Archive { id: target, resource, .. })] if *target == id && resource == "j2v6ys")
        );
        drive(
            &mut state,
            &store,
            [Msg::ArchiveDone {
                id,
                resource: "j2v6ys".into(),
                result,
            }],
        );

        for (height, message_rows) in [(12, 5), (8, 1), (7, 1), (6, 1), (5, 0), (4, 0)] {
            drive(&mut state, &store, [Msg::Resize { width: 40, height }]);
            let frame = render_to_string(&state, 40, height);
            assert_eq!(body_area(&state).height, height.min(5));
            assert!(frame.contains("› [not archived]"), "{frame}");
            let rows: Vec<_> = frame.lines().skip(5).take(message_rows).collect();
            if message_rows > 0 {
                assert!(rows[0].starts_with(marker), "{frame}");
                assert!(rows.last().unwrap().ends_with('…'), "{frame}");
            } else {
                assert!(!frame.contains(marker), "{frame}");
            }
            assert_eq!(
                frame.lines().last().unwrap().starts_with("noted  "),
                height >= 7,
                "{frame}"
            );
            assert_eq!(
                frame.lines().nth_back(1).unwrap().ends_with("? help"),
                height >= 8,
                "{frame}"
            );
        }
        drive(
            &mut state,
            &store,
            [
                Msg::Resize {
                    width: 40,
                    height: 12,
                },
                key(KeyCode::Up),
            ],
        );
        let frame = render_to_string(&state, 40, 12);
        assert!(
            frame
                .lines()
                .any(|row| row.contains('›') && row.contains("archived copy")),
            "{frame}"
        );
        assert_eq!(state.shared.message.as_ref().unwrap().text, expected);
        assert!(render_to_string(&state, 80, 40).contains("missing-8.png: HTTP 404 Not Found"));
    }
}

#[test]
fn view_hints_are_bound_and_survive_messages() {
    use noted_tui::{
        app::{Message, render_styled, render_to_string},
        keymap,
    };
    let (mut state, store, _dir) = common::fixture("store-basic");
    for view in ViewId::ALL {
        let dest = if view == ViewId::Item {
            Msg::OpenItem(state.shared.index.roots()[0])
        } else {
            Msg::Go(view)
        };
        drive(&mut state, &store, [dest]);
        let frame = render_to_string(&state, 120, 40);
        let hint = frame.lines().nth_back(1).unwrap().trim();
        if view != ViewId::Editor {
            assert!(hint.ends_with(": commands · ? help"));
            for entry in hint.split(" · ") {
                let (shown, _) = entry.split_once(' ').unwrap();
                assert!(
                    keymap::available(&state)
                        .iter()
                        .any(|(_, k)| k.eq_ignore_ascii_case(shown)),
                    "{view:?}: {entry}"
                );
            }
        }
        state.shared.message = Some(Message::error("cannot save"));
        let frame = render_to_string(&state, 120, 40);
        assert_eq!(hint, frame.lines().nth_back(1).unwrap().trim());
        let styles = render_styled(&state, 120, 40);
        assert!(!styles.contains("REVERSED"));
        assert!(
            styles
                .lines()
                .all(|l| l.split_whitespace().nth(1).unwrap().ends_with("/Reset"))
        );
        state.shared.message = None;
    }
}

#[test]
fn no_color_follows_nonempty_environment() {
    use noted_tui::theme::Theme;
    let theme = Theme::default();
    let disabled = std::env::var_os("NO_COLOR").is_some_and(|s| !s.is_empty());
    assert_eq!(theme.accent().fg.is_none(), disabled);
    assert_eq!(theme.error().fg.is_none(), disabled);
    assert_eq!(
        theme
            .status(noted_core::StageStatus::InProgress)
            .fg
            .is_none(),
        disabled
    );
}

#[test]
fn skeleton_views_offer_their_bound_actions_and_draw_without_effects() {
    use ViewId::*;
    use noted_tui::{
        app,
        keymap::{self, Action, Scope},
        views,
    };
    let (mut state, _store, _dir) = common::fixture("store-basic");
    assert_eq!(
        ViewId::ALL,
        [Items, Board, Item, Editor, Workflows, Sync, Help]
    );
    for view in ViewId::ALL {
        state.view = view;
        let offers: fn(&State, Action) -> bool = match view {
            Items => views::items::offers,
            Board => views::board::offers,
            Item => views::item::offers,
            Editor => views::editor::offers,
            Workflows => views::workflows::offers,
            Sync => views::sync::offers,
            Help => views::help::offers,
        };
        for action in keymap::BINDINGS.iter().map(|binding| binding.action) {
            let bound = keymap::bindings_for(view)
                .iter()
                .any(|b| b.action == action && matches!(b.scope, Scope::Views(_)));
            let offered = offers(&state, action);
            assert!(!offered || bound, "{view:?}: {action:?}");
            assert_eq!(
                app::available(&state)
                    .iter()
                    .any(|b| matches!(b.scope, Scope::Views(_)) && b.action == action),
                offered,
                "{view:?}: {action:?}"
            );
        }
        let legacy: Vec<_> = keymap::available(&state)
            .into_iter()
            .filter(|(b, _)| b.action != Action::Palette)
            .map(|(binding, _)| binding)
            .collect();
        assert_eq!(app::available(&state), legacy);
        if view == Board {
            assert!(noted_tui::update(&mut state, key(KeyCode::Char('j'))).is_empty());
            assert!(app::render_to_string(&state, 80, 24).contains("No board columns yet"));
        }
        if view == Workflows {
            let frame = app::render_to_string(&state, 80, 24);
            assert!(frame.contains("New user account") && frame.contains("Simple"));
            assert!(
                matches!(noted_tui::update(&mut state,key(KeyCode::Char('j'))).as_slice(), [Effect::LoadWorkflow(slug)] if slug == "simple")
            );
        }
    }
}

#[test]
fn snapshot_keeps_observed_config_hash_and_test_budgets_are_byte_bounded() {
    use noted_core::{DocPath, limits::HIGHLIGHT_MAX_BYTES};
    let (state, store, _dir) = common::fixture("store-basic");
    let (_, hash) = store.read(&DocPath::config()).unwrap().unwrap();
    assert_eq!(state.shared.config_hash, hash);
    assert_eq!(state.shared.config, store.config().unwrap());
    assert!(!state.shared.timed && !state.shared.vim);
    for mut budget in [state.shared.budget(), state.shared.step_budget()] {
        assert!(budget.take(HIGHLIGHT_MAX_BYTES));
        assert!(!budget.take(1));
    }
}

mod versioned_requests {
    use super::*;
    use noted_core::ops::{CardSlot, StageKey, WorkflowEdit};
    use noted_core::{DocPath, Hash, ItemId, LabelDef, Store, limits::MAX_CHANGE_PAGE};
    use noted_tui::{
        TuiOptions,
        app::{OpFailed, OpOk},
    };
    use std::collections::BTreeSet;

    fn submit(store: &Store, owner: ViewId, request: &OpRequest) -> Result<OpOk, OpFailed> {
        let effect = Effect::Op {
            owner,
            request: Box::new(request.clone()),
        };
        let Some(Msg::OpDone(done)) = perform(store, "fixture", &effect) else {
            panic!("missing worker reply");
        };
        assert_eq!(done.owner, owner);
        assert_eq!(&done.request, request);
        done.result
    }

    fn refused(store: &Store, owner: ViewId, request: &OpRequest, stale: bool) {
        let before = store.preview_snapshot().unwrap();
        let journal = store.dir().join(".noted/changes.jsonl");
        let records = std::fs::read(&journal).unwrap();
        let error = submit(store, owner, request).unwrap_err();
        assert_eq!(error.stale, stale, "{}", error.message);
        assert_eq!(store.preview_snapshot().unwrap(), before);
        assert_eq!(std::fs::read(journal).unwrap(), records);
    }

    // Check every live path and journal record, including side effects not in OpOk (e.g. logs).
    fn install(store: &Store, owner: ViewId, request: OpRequest, paths: &[DocPath]) -> OpOk {
        let before = store.preview_snapshot().unwrap();
        let ok = submit(store, owner, &request).unwrap();
        let page = store.changes_since(before.head, MAX_CHANGE_PAGE).unwrap();
        assert!(!page.more);
        assert_eq!(page.seq - before.head, paths.len() as u64);
        let changed: BTreeSet<_> = page.changes.iter().map(|c| &c.path).collect();
        assert_eq!(changed, paths.iter().collect());
        let after = store.preview_snapshot().unwrap();
        let mut expected = before.docs;
        for change in &page.changes {
            assert_eq!(change.actor, "fixture");
            expected.insert(change.path.clone(), change.hash.unwrap());
        }
        assert_eq!(after.docs, expected);
        assert!(!ok.changes.is_empty());
        for receipt in &ok.changes {
            assert!(page.changes.contains(receipt));
        }
        refused(store, owner, &request, true);
        ok
    }

    #[test]
    fn configuration_requests_and_reload_keep_the_marker_version() {
        let (_, store, _dir) = common::fixture("store-v12");
        let initial = snapshot(&store).unwrap();
        let opts = TuiOptions {
            vim: true,
            ..Default::default()
        };
        let mut state = State::new(initial, &opts, false);
        let marker = DocPath::config();
        let expect = Expect::Hash(state.shared.config_hash);
        let def = LabelDef {
            description: Some("In review".into()),
            ..Default::default()
        };
        let define = |name: &str| OpRequest::DefineLabel {
            name: name.into(),
            def: def.clone(),
            expect,
        };
        refused(&store, ViewId::Board, &define("bad name"), false);
        install(
            &store,
            ViewId::Board,
            define("review"),
            std::slice::from_ref(&marker),
        );
        let msg = perform(&store, "fixture", &Effect::Reload).unwrap();
        drive(&mut state, &store, [msg]);
        let (bytes, hash) = store.read(&marker).unwrap().unwrap();
        assert_eq!(hash, Hash::of(&bytes));
        assert_eq!(state.shared.config_hash, hash);
        assert_eq!(state.shared.config.labels["review"], def);
        assert_eq!(state.shared.seq, store.plan_head().unwrap());
        assert!(state.shared.vim && !state.shared.timed);

        let columns = |columns| OpRequest::SetColumns {
            columns,
            expect: Expect::Hash(hash),
        };
        refused(
            &store,
            ViewId::Board,
            &columns(vec!["bad name".into()]),
            false,
        );
        let cleared = install(
            &store,
            ViewId::Board,
            columns(vec![]),
            std::slice::from_ref(&marker),
        );
        let config = cleared.changes[0].hash.unwrap();
        assert!(ops::load_config(&store).unwrap().0.board.columns.is_empty());
        let unsorted = "01M8RQKXBG0000000000000006".parse().unwrap();
        let paths = [marker, DocPath::item(&unsorted), DocPath::events(&unsorted)];
        let init = install(
            &store,
            ViewId::Board,
            OpRequest::BoardInit { config },
            &paths,
        );
        assert_eq!(
            init.changes
                .iter()
                .map(|c| &c.path)
                .collect::<BTreeSet<_>>(),
            paths.iter().collect()
        );
        assert_eq!(
            ops::load_config(&store).unwrap().0.board.columns,
            ["todo", "doing", "blocked", "done"]
        );
    }

    #[test]
    fn item_and_workflow_edits_use_the_loaded_revision() {
        let (state, store, _dir) = common::fixture("store-v12");
        let id: ItemId = "01M8RQKSEG0000000000000002".parse().unwrap();
        let expect = Expect::Hash(state.shared.index.get(&id).unwrap().hash);
        let labels = |add: &str| OpRequest::SetLabels {
            id,
            add: vec![add.into()],
            remove: vec!["hpc".into()],
            expect,
        };
        let item = DocPath::item(&id);
        refused(&store, ViewId::Item, &labels("bad name"), false);
        let labeled = install(
            &store,
            ViewId::Item,
            labels("review"),
            &[item.clone(), DocPath::events(&id)],
        );
        let expect = Expect::Hash(labeled.changes[0].hash.unwrap());
        assert_eq!(
            ops::load_item(&store, &id).unwrap().0.tags,
            ["doing", "review"]
        );
        let text = "first line\n\nsecond line";
        let note = |resource: &str| OpRequest::SetResourceNote {
            id,
            resource: resource.into(),
            note: Some(text.into()),
            expect,
        };
        refused(&store, ViewId::Editor, &note("missing"), false);
        install(&store, ViewId::Editor, note("ref001"), &[item]);
        assert_eq!(
            ops::load_item(&store, &id).unwrap().0.resources[0]
                .note
                .as_deref(),
            Some(text)
        );

        let slug = "simple";
        let Some(Msg::WorkflowLoaded(loaded)) =
            perform(&store, "fixture", &Effect::LoadWorkflow(slug.into()))
        else {
            panic!("missing workflow")
        };
        let (_, hash) = loaded.result.unwrap().unwrap();
        let edit = |row, name: &str| OpRequest::EditWorkflow {
            slug: slug.into(),
            edit: WorkflowEdit::Rename {
                stage: StageKey::Row(row),
                name: name.into(),
            },
            expect: Expect::Hash(hash),
        };
        refused(&store, ViewId::Workflows, &edit(42, "Reviewed"), true);
        refused(&store, ViewId::Workflows, &edit(0, ""), false);
        install(
            &store,
            ViewId::Workflows,
            edit(0, "Reviewed"),
            &[DocPath::workflow(slug).unwrap()],
        );
        assert_eq!(
            ops::load_workflow(&store, slug).unwrap().unwrap().0.stages[0].name,
            "Reviewed"
        );
    }

    #[test]
    fn move_and_undo_check_card_receipt_and_observed_config_independently() {
        let (state, store, dir) = common::fixture("store-v12");
        let other = Store::open(dir.path()).unwrap();
        let id = "01M8RQKXBG0000000000000006".parse().unwrap();
        let request = |shared: &noted_tui::app::Shared, column: Option<&str>, slot, hash| {
            OpRequest::MoveCard {
                observed: ObservedIndex(shared.index.clone()),
                seq: shared.seq,
                id,
                column: column.map(str::to_owned),
                slot,
                expect: Expect::Hash(hash),
                config: shared.config_hash,
            }
        };
        let hash = state.shared.index.get(&id).unwrap().hash;
        let bad = request(&state.shared, Some("doing"), CardSlot::Before(id), hash);
        refused(&store, ViewId::Board, &bad, false);
        let top = request(&state.shared, Some("doing"), CardSlot::Top, hash);
        // Another card enters the gap. The old endpoints still have their old hashes;
        // only the displayed watermark tells the op to plan against the new first card.
        let inserted = "01M8RQKTDR0000000000000003".parse().unwrap();
        ops::move_card(
            &other,
            &state.shared.index,
            state.shared.seq,
            &inserted,
            Some("doing"),
            CardSlot::Top,
            Expect::Hash(state.shared.index.get(&inserted).unwrap().hash),
            &state.shared.config_hash,
            "other",
        )
        .unwrap();
        let paths = [DocPath::item(&id), DocPath::events(&id)];
        let moved = install(&store, ViewId::Board, top, &paths);
        let receipt = moved.changes[0].hash.unwrap();
        let undo =
            |shared: &noted_tui::app::Shared| request(shared, None, CardSlot::Rank(None), receipt);
        let shown = State::new(snapshot(&store).unwrap(), &TuiOptions::default(), false);
        let board = shown.shared.index.board(&shown.shared.config.board.columns);
        assert_eq!(&board.columns[2].open[..2], &[id, inserted]);
        assert_eq!(shown.shared.index.get(&id).unwrap().hash, receipt);
        let mut columns = shown.shared.config.board.columns.clone();
        columns.reverse();
        ops::set_columns(
            &other,
            &columns,
            Expect::Hash(shown.shared.config_hash),
            "other",
        )
        .unwrap();
        refused(&store, ViewId::Board, &undo(&shown.shared), true);
        let fresh = State::new(snapshot(&store).unwrap(), &TuiOptions::default(), false);
        install(&store, ViewId::Board, undo(&fresh.shared), &paths);
        let (item, _) = ops::load_item(&store, &id).unwrap();
        assert!(item.tags.is_empty() && item.todo.unwrap().rank.is_none());

        let fresh = State::new(snapshot(&store).unwrap(), &TuiOptions::default(), false);
        let hash = fresh.shared.index.get(&id).unwrap().hash;
        let pending = request(&fresh.shared, Some("doing"), CardSlot::Top, hash);
        ops::set_stage(
            &other,
            &id,
            "s60001",
            noted_core::StageStatus::Done,
            Expect::Hash(hash),
            "other",
        )
        .unwrap();
        refused(&store, ViewId::Board, &pending, true);
    }
}

#[test]
fn perform_loads_workflows_with_their_observed_version() {
    let (_, store, _dir) = common::fixture("store-basic");
    let slug = "new-user-account";
    let (bytes, hash) = store
        .read(&noted_core::DocPath::workflow(slug).unwrap())
        .unwrap()
        .unwrap();
    for (slug, expected) in [
        (
            slug,
            Some((noted_core::Workflow::parse(&bytes).unwrap(), hash)),
        ),
        ("absent", None),
    ] {
        assert_eq!(
            perform(&store, "test", &Effect::LoadWorkflow(slug.into())),
            Some(Msg::WorkflowLoaded(Box::new(
                noted_tui::app::WorkflowLoaded {
                    slug: slug.into(),
                    result: Ok(expected)
                }
            )))
        );
    }
}

#[test]
fn styled_panel_title_is_independent_of_border_and_count() {
    use noted_tui::{theme::Theme, widgets::panel::Panel};
    use ratatui::{
        Terminal,
        backend::TestBackend,
        style::{Color, Modifier, Style},
    };
    for no_color in [false, true] {
        let theme = Theme {
            ascii: false,
            no_color,
        };
        let mut terminal = Terminal::new(TestBackend::new(30, 6)).unwrap();
        let panel = Panel {
            name: "Doing",
            count: Some("3".into()),
            focused: true,
            title_style: Some(Style::default().fg(Color::Yellow)),
            bottom: None,
        };
        terminal
            .draw(|f| {
                panel.draw(&theme, f, f.area());
            })
            .unwrap();
        let cells = terminal.backend().buffer();
        let border = &cells[(0, 0)];
        let title = &cells[(2, 0)];
        let count = &cells[(8, 0)];
        assert_eq!(border.symbol(), "╭");
        assert_eq!(title.symbol(), "D");
        assert_eq!(count.symbol(), "3");
        assert_eq!(border.fg, if no_color { Color::Reset } else { Color::Cyan });
        assert_eq!(
            title.fg,
            if no_color {
                Color::Reset
            } else {
                Color::Yellow
            }
        );
        assert_eq!(count.fg, Color::Reset);
        assert!(title.modifier.contains(Modifier::BOLD));
        assert_eq!(count.modifier, Modifier::DIM);
    }
}

#[test]
fn fenced_syntax_reaches_cells_with_prefixes_and_one_shared_budget() {
    use noted_tui::widgets::markdown::render;
    use ratatui::{
        Terminal,
        backend::TestBackend,
        style::{Color, Modifier},
        widgets::Paragraph,
    };
    let (state, _, _dir) = common::fixture("store-v12");
    for no_color in [false, true] {
        let mut theme = state.shared.theme;
        theme.no_color = no_color;
        let first = "fn first() {} // note";
        let mut budget = noted_highlight::Budget::bytes(first.len() + 1);
        let text = format!(
            "> ```rs\n> {first}\n> ```\n\n```rs\nfn second() {{}}\n```\n\n```unknown\nfn third() {{}}\n```"
        );
        let lines = render(&text, &state.shared.index, &theme, 50, &mut budget);
        let mut terminal = Terminal::new(TestBackend::new(50, 20)).unwrap();
        terminal
            .draw(|f| f.render_widget(Paragraph::new(lines.clone()), f.area()))
            .unwrap();
        let cell = |word: &str| {
            let (y, x) = lines
                .iter()
                .enumerate()
                .find_map(|(y, l)| l.to_string().find(word).map(|x| (y, x)))
                .unwrap();
            &terminal.backend().buffer()[(x as u16, y as u16)]
        };
        assert_eq!(
            cell("fn first").fg,
            if no_color {
                Color::Reset
            } else {
                Color::Magenta
            }
        );
        assert_eq!(cell("fn first").modifier.contains(Modifier::BOLD), no_color);
        assert!(
            cell("note")
                .modifier
                .contains(Modifier::DIM | Modifier::ITALIC)
        );
        for name in ["fn second", "fn third"] {
            assert_eq!(cell(name).fg, Color::Reset);
            assert_eq!(cell(name).modifier, Modifier::DIM);
        }
    }
    for (lang, src, colour) in [
        ("jl", "function square(x)", Color::Magenta),
        ("toml", "square = 42", Color::Cyan),
        ("cuda", "class Square {};", Color::Magenta),
    ] {
        let mut theme = state.shared.theme;
        theme.no_color = false;
        let lines = render(
            &format!("```{lang}\n{src}\n```"),
            &state.shared.index,
            &theme,
            30,
            &mut state.shared.budget(),
        );
        let row = lines.iter().find(|l| l.to_string() == src).unwrap();
        assert_eq!(row.spans[0].style.fg, Some(colour), "{lang}");
    }
}

#[test]
fn narrow_item_draws_only_the_focused_panel_and_preserves_the_selected_stage_on_resize() {
    use noted_tui::app::render_to_string;
    let (mut state, store, _dir) = common::fixture("store-basic");
    let id = state.shared.index.resolve("01M9SY6DNV").unwrap();
    drive(&mut state, &store, [Msg::OpenItem(id), key(KeyCode::Down)]);
    for width in [80, 40, 80, 40] {
        drive(&mut state, &store, [Msg::Resize { width, height: 24 }]);
        let frame = render_to_string(&state, width, 24);
        assert!(frame.contains("› ◐ Provision Slurm"), "{frame}");
        assert_eq!(frame.contains("╭ Body"), width >= 60);
    }
    drive(&mut state, &store, [key(KeyCode::Tab)]);
    let body = render_to_string(&state, 40, 24);
    assert!(body.contains("╭ Body") && !body.contains("╭ Stages"));
}

#[test]
fn label_palette_uses_xterm_distances_and_neutral_fallbacks() {
    use noted_core::label::LabelDef;
    use noted_tui::theme::Theme;
    use ratatui::style::{Color, Modifier};
    let mut theme = Theme {
        ascii: false,
        no_color: false,
    };
    for (rgb, expected) in [
        ("#00cdcd", Color::Cyan),
        ("#5c5cff", Color::LightBlue),
        ("#e60000", Color::Red),
    ] {
        let label = LabelDef {
            color: Some(rgb.parse().unwrap()),
            description: None,
        };
        assert_eq!(theme.label(Some(&label)).fg, Some(expected));
        theme.no_color = true;
        assert_eq!(theme.label(Some(&label)), theme.dim());
        theme.no_color = false;
    }
    for def in [None, Some(&LabelDef::default())] {
        let style = theme.label(def);
        assert_eq!(style.fg, None);
        assert_eq!(style.add_modifier, Modifier::DIM);
    }
}

#[test]
fn ascii_table_preserves_cell_text_and_noted_links() {
    use noted_tui::widgets::markdown::render;
    let (state, _, _dir) = common::fixture("store-basic");
    let mut theme = state.shared.theme;
    theme.ascii = true;
    let id = state.shared.index.roots()[0];
    let text = format!("| Ref | Name |\n|---|---|\n| [old](noted:{id}) | 界│ |\n");
    let rendered = render(
        &text,
        &state.shared.index,
        &theme,
        60,
        &mut state.shared.budget(),
    );
    assert!(rendered[0].to_string().starts_with("+-"));
    let row = rendered
        .iter()
        .find(|r| r.to_string().contains("-> Cluster operations"))
        .unwrap()
        .to_string();
    assert!(
        row.starts_with('|') && row.ends_with('|') && row.contains("界│"),
        "{row}"
    );
}

#[test]
fn narrow_editor_switch_keeps_the_insertion_point() {
    use noted_tui::{app::render_to_string, views::editor::unsaved_text};
    let (mut state, store, _dir) = common::fixture("store-basic");
    drive(
        &mut state,
        &store,
        [
            Msg::Resize {
                width: 40,
                height: 12,
            },
            key(KeyCode::Char('e')),
            Msg::Paste("abcd".into()),
            key(KeyCode::Left),
            key(KeyCode::Left),
        ],
    );
    let text = render_to_string(&state, 40, 12);
    drive(&mut state, &store, [key(KeyCode::F(2))]);
    let preview = render_to_string(&state, 40, 12);
    assert_eq!(preview.matches('╭').count(), 1);
    assert!(preview.contains("╭ Preview"));
    drive(&mut state, &store, [key(KeyCode::F(2))]);
    assert_eq!(render_to_string(&state, 40, 12), text);
    drive(&mut state, &store, [key(KeyCode::Char('!'))]);
    assert!(unsaved_text(&state.editor).unwrap().starts_with("ab!cd"));
}

#[test]
fn command_filter_chooses_the_first_match_and_keeps_the_row_on_screen() {
    use noted_tui::app::{available, render_to_string};
    let (mut state, store, _dir) = common::fixture("store-v12");
    let all = available(&state);
    let count = all.len();
    let last = all.last().unwrap();
    drive(
        &mut state,
        &store,
        [key(KeyCode::Char(':')), key(KeyCode::End)],
    );
    let frame = render_to_string(&state, 80, 24);
    assert!(frame.lines().next().unwrap().contains("Items"));
    assert!(frame.lines().last().unwrap().contains("noted"));
    assert!(
        frame.contains(&format!("Commands {count} of {count}"))
            && frame.contains(&format!("› {}", last.help))
    );
    drive(&mut state, &store, [Msg::Paste("rOw   hOmE".into())]);
    let frame = render_to_string(&state, 80, 24);
    assert!(frame.contains(&format!("Commands 1 of {count}")) && frame.contains("› first row"));
    drive(&mut state, &store, [key(KeyCode::Char('!'))]);
    assert!(render_to_string(&state, 80, 24).contains("no command matches"));
    drive(
        &mut state,
        &store,
        [
            key(KeyCode::Esc),
            key(KeyCode::Char(':')),
            key(KeyCode::Backspace),
        ],
    );
    assert!(state.prompt.is_none());
    for (code, dest) in [('3', ViewId::Board), ('4', ViewId::Workflows)] {
        drive(&mut state, &store, [key(KeyCode::Char(code))]);
        assert_eq!(state.view, dest);
    }
}

fn command_frame(state: &State, matches: usize) -> String {
    let bindings = noted_tui::app::available(state);
    let prompt = state.prompt.as_ref().unwrap();
    assert_eq!(prompt.owner, state.view);
    let PromptKind::Choice { options, .. } = &prompt.kind else {
        panic!("expected Commands");
    };
    assert_eq!(
        *options,
        bindings.iter().map(|b| b.help).collect::<Vec<_>>()
    );
    let (width, height) = state.shared.size;
    let frame = noted_tui::app::render_to_string(state, width, height);
    assert!(
        frame.contains(&format!("Commands {matches} of {}", bindings.len())),
        "{frame}"
    );
    frame
}

#[test]
fn live_commands_drop_the_board_reorder_when_the_neighbour_closes() {
    use noted_tui::update;
    let (mut state, store, _dir) = common::fixture("store-v12");
    drive(
        &mut state,
        &store,
        [
            Msg::Resize {
                width: 80,
                height: 24,
            },
            key(KeyCode::Char('3')),
            key(KeyCode::Char('l')),
            key(KeyCode::Char('l')),
            key(KeyCode::Char(':')),
            key(KeyCode::Char('J')),
            key(KeyCode::Down),
        ],
    );
    // Case-insensitive J matches both j (navigate) and J (reorder) in doing.
    assert!(command_frame(&state, 2).contains("› move the card down"));
    let neighbour = state.shared.index.resolve("01M8RQKVD0").unwrap();
    let hash = state.shared.index.get(&neighbour).unwrap().hash;
    let other = noted_core::Store::open(store.dir()).unwrap();
    ops::set_cancelled(&other, &neighbour, true, Expect::Hash(hash), "other").unwrap();
    let after_cancel = store.preview_snapshot().unwrap();
    update(
        &mut state,
        Msg::Reloaded(Box::new(snapshot(&store).unwrap())),
    );

    let frame = command_frame(&state, 0);
    assert!(frame.contains("no command matches") && frame.contains(": J"));
    assert!(update(&mut state, key(KeyCode::Enter)).is_empty());
    assert_eq!(command_frame(&state, 0), frame);
    assert_eq!(store.preview_snapshot().unwrap(), after_cancel);
}

#[test]
fn live_commands_keep_the_binding_when_a_sync_reply_inserts_a_match() {
    use noted_tui::update;
    let (mut state, store, _dir) = common::fixture("store-v12");
    let before = store.preview_snapshot().unwrap();
    drive(
        &mut state,
        &store,
        [
            Msg::Resize {
                width: 80,
                height: 24,
            },
            key(KeyCode::Char(':')),
            Msg::Paste("sync".into()),
        ],
    );
    assert!(command_frame(&state, 1).contains("› sync"));
    let mut status = noted_sync::status(&store).unwrap();
    status.remote = Some("https://notes.example".into());
    assert!(update(&mut state, Msg::SyncStatus(Box::new(Ok(status)))).is_empty());
    let frame = command_frame(&state, 2);
    assert!(
        frame.contains("sync now") && !frame.contains("› sync now") && frame.contains(": sync")
    );

    let mut direct = state.clone();
    direct.prompt = None;
    assert_eq!(
        update(&mut state, key(KeyCode::Enter)),
        update(&mut direct, key(KeyCode::Char('S')))
    );
    assert_eq!(state.view, ViewId::Sync);
    assert!(state.prompt.is_none());
    assert_eq!(store.preview_snapshot().unwrap(), before);
}

#[test]
fn live_commands_offer_undo_on_the_move_receipt_before_reload() {
    use noted_tui::update;
    let (mut state, store, _dir) = common::fixture("store-v12");
    drive(
        &mut state,
        &store,
        [
            Msg::Resize {
                width: 80,
                height: 24,
            },
            key(KeyCode::Char('3')),
        ],
    );
    let effects = update(&mut state, key(KeyCode::Char('L')));
    let [move_card] = effects.as_slice() else {
        panic!("expected one card move")
    };
    drive(
        &mut state,
        &store,
        [key(KeyCode::Char(':')), Msg::Paste("undo".into())],
    );
    assert!(command_frame(&state, 0).contains("no command matches"));
    let receipt = perform(&store, "fixture", move_card).unwrap();
    update(&mut state, receipt);
    assert!(command_frame(&state, 1).contains("› undo the last move"));
    let mut direct = state.clone();
    direct.prompt = None;
    assert_eq!(
        update(&mut state, key(KeyCode::Enter)),
        update(&mut direct, key(KeyCode::Char('U')))
    );
}

#[test]
fn item_reply_updates_commands_and_reload_preserves_the_resulting_link_choice() {
    use noted_tui::update;
    let (mut state, store, _dir) = common::fixture("store-basic");
    let source = state.shared.index.roots()[0];
    let destination = state.shared.index.resolve("01M8S1XAQ5").unwrap();
    let load = Effect::LoadItem(source);
    assert!(
        update(
            &mut state,
            Msg::Reloaded(Box::new(snapshot(&store).unwrap()))
        )
        .contains(&load)
    );
    drive(
        &mut state,
        &store,
        [
            Msg::Resize {
                width: 80,
                height: 24,
            },
            key(KeyCode::Char(':')),
            Msg::Paste("resource link".into()),
        ],
    );
    assert!(command_frame(&state, 0).contains("no command matches"));
    update(&mut state, perform(&store, "fixture", &load).unwrap());
    assert!(command_frame(&state, 1).contains("› open a resource or link"));
    drive(
        &mut state,
        &store,
        [key(KeyCode::Enter), Msg::Paste(destination.to_string())],
    );
    let choice = state.prompt.clone();
    assert_eq!(choice.as_ref().unwrap().tag, "link");

    // The real link picker keeps the links it showed even after the source loses them.
    ops::update_item(
        &store,
        &source,
        ops::ItemPatch {
            body: Some(String::new()),
            ..Default::default()
        },
        Expect::Hash(state.shared.index.get(&source).unwrap().hash),
        "other",
    )
    .unwrap();
    let after_edit = store.preview_snapshot().unwrap();
    drive(
        &mut state,
        &store,
        [Msg::Reloaded(Box::new(snapshot(&store).unwrap()))],
    );
    assert_eq!(state.prompt, choice);
    assert_eq!(
        update(&mut state, key(KeyCode::Enter)),
        [Effect::LoadItem(destination)]
    );
    assert_eq!(store.preview_snapshot().unwrap(), after_edit);
}

#[test]
fn child_todo_and_cancel_use_the_observed_tree_selection() {
    use noted_tui::{app::available, keymap::Action, update};
    let (mut state, store, _dir) = common::fixture("store-v12");
    let root = state.shared.index.roots()[0];
    assert!(
        !available(&state)
            .iter()
            .any(|b| b.action == Action::CancelReopen)
    );
    drive(
        &mut state,
        &store,
        [
            key(KeyCode::Char('T')),
            key(KeyCode::Enter),
            Msg::Paste("Child todo".into()),
            key(KeyCode::Enter),
        ],
    );
    let child = state
        .shared
        .index
        .entries()
        .into_iter()
        .find(|e| e.title == "Child todo")
        .unwrap();
    assert_eq!(child.parent, Some(root));
    assert!(child.todo.is_some());
    let (id, hash) = (child.id, child.hash);
    assert!(
        available(&state)
            .iter()
            .any(|b| b.action == Action::CancelReopen)
    );
    let seq = store.head_seq();
    assert!(update(&mut state, key(KeyCode::Char('c'))).is_empty());
    assert!(update(&mut state, key(KeyCode::Char('n'))).is_empty());
    assert!(state.prompt.is_none());
    assert_eq!(store.head_seq(), seq);
    assert!(update(&mut state, key(KeyCode::Char('c'))).is_empty());
    // Another writer cancels the todo while the original confirmation is on screen.
    ops::set_cancelled(&store, &id, true, Expect::Hash(hash), "other").unwrap();
    drive(
        &mut state,
        &store,
        [Msg::Reloaded(Box::new(snapshot(&store).unwrap()))],
    );
    let effects = update(&mut state, key(KeyCode::Char('y')));
    assert!(
        matches!(effects.as_slice(), [Effect::Op { owner: ViewId::Items, request }] if **request == OpRequest::SetCancelled { id, expect: Expect::Hash(hash), cancelled: true })
    );
    let current = state.shared.index.get(&id).unwrap().hash;
    assert_ne!(hash, current);
    assert!(update(&mut state, key(KeyCode::Char('c'))).is_empty());
    assert!(state.prompt.as_ref().unwrap().title.starts_with("reopen "));
    let effects = update(&mut state, key(KeyCode::Char('y')));
    assert!(
        matches!(effects.as_slice(), [Effect::Op { owner: ViewId::Items, request }] if **request == OpRequest::SetCancelled { id, expect: Expect::Hash(current), cancelled: false })
    );
}

#[test]
fn loaded_editor_takes_colon_and_ctrl_p_as_editing_keys() {
    use noted_tui::{keymap, views::editor::unsaved_text};
    let (mut state, store, _dir) = common::fixture("store-v12");
    let id = state.shared.index.roots()[0];
    let hash = state.shared.index.get(&id).unwrap().hash;
    drive(
        &mut state,
        &store,
        [
            Msg::OpenEditor(id, hash),
            Msg::Paste("one\ntwo".into()),
            Msg::Key(keymap::press("Ctrl-P").unwrap()),
            key(KeyCode::Char(':')),
        ],
    );
    assert!(state.prompt.is_none());
    assert_eq!(state.view, ViewId::Editor);
    let body = unsaved_text(&state.editor).unwrap();
    assert!(body.starts_with("one:\ntwo"), "{body:?}");
}

#[test]
fn docked_commands_leave_room_for_the_notice_and_status() {
    use noted_tui::app::{Message, body_area, render_to_string};
    let (mut state, store, _dir) = common::fixture("store-v12");
    drive(
        &mut state,
        &store,
        [
            Msg::Resize {
                width: 40,
                height: 12,
            },
            key(KeyCode::Char(':')),
        ],
    );
    state.shared.message = Some(Message::notice("wrapped ".repeat(20)));
    let screen = render_to_string(&state, 40, 12);
    assert_eq!(body_area(&state).height, 5);
    assert!(screen.lines().nth(5).unwrap().contains("wrapped"));
    assert!(screen.lines().nth(6).unwrap().contains("Commands"));
    for (row, action) in screen
        .lines()
        .skip(7)
        .zip(["move down", "move up", "first row"])
    {
        assert!(row.contains(action), "{screen}");
    }
    assert!(
        screen
            .lines()
            .nth(10)
            .unwrap()
            .trim_start()
            .starts_with(':')
    );
    assert!(screen.lines().last().unwrap().contains("Cluster board"));
}

#[test]
fn parent_choice_filters_by_a_literal_case_insensitive_substring() {
    use noted_tui::app::render_to_string;
    let (mut state, store, _dir) = common::fixture("store-v12");
    // The rows are the outline's, filtered as drawn: the indent is part of the row, and the
    // heading of the prompt is not.
    for (filter, matches) in [
        ("disk Order", false),
        ("  DER sPaRe", false),
        ("DER sPaRe", true),
    ] {
        drive(
            &mut state,
            &store,
            [key(KeyCode::Char('m')), Msg::Paste(filter.into())],
        );
        let frame = render_to_string(&state, 80, 24);
        let (_, prompt) = frame.split_once("new parent").unwrap();
        let (_, prompt) = prompt.split_once('\n').unwrap();
        assert!(prompt.contains(filter));
        assert_eq!(prompt.contains("Order spare disks"), matches);
        assert_eq!(prompt.contains("no matches"), !matches);
        if !matches {
            assert!(noted_tui::update(&mut state, key(KeyCode::Enter)).is_empty());
            assert!(state.prompt.is_some());
        }
        drive(&mut state, &store, [key(KeyCode::Esc)]);
    }
}

#[test]
fn commands_replay_only_a_visible_selection_across_live_resizes() {
    use noted_tui::app::render_to_string;
    let (mut state, store, _dir) = common::fixture("store-v12");
    let resize = |width, height| Msg::Resize { width, height };
    drive(
        &mut state,
        &store,
        [
            resize(80, 24),
            key(KeyCode::Char(':')),
            Msg::Paste("quit".into()),
        ],
    );
    for (width, height) in [(40, 5), (40, 7), (2, 12), (0, 0)] {
        drive(
            &mut state,
            &store,
            [resize(width, height), key(KeyCode::Enter)],
        );
        assert!(!state.quit && state.prompt.is_some(), "{width}×{height}");
    }
    for height in [8, 9, 12] {
        drive(&mut state, &store, [resize(40, height)]);
        let frame = render_to_string(&state, 40, height);
        assert!(
            frame.contains("› quit") && frame.contains(": quit"),
            "{frame}"
        );
        let mut shown = state.clone();
        drive(&mut shown, &store, [key(KeyCode::Enter)]);
        assert!(shown.quit && shown.prompt.is_none());
    }
}

#[test]
fn sync_offers_only_pages_that_can_scroll_and_replays_the_same_distance() {
    use noted_tui::{
        app::{available, render_to_string},
        keymap::Action,
    };
    let (mut state, store, _dir) = common::fixture("store-v12");
    let frame = |s: &State| render_to_string(s, 40, 12);
    let offers = |s: &State, action| available(s).iter().any(|b| b.action == action);
    drive(
        &mut state,
        &store,
        [
            Msg::Resize {
                width: 40,
                height: 12,
            },
            Msg::Go(ViewId::Sync),
        ],
    );
    assert!(!offers(&state, Action::PageUp) && !offers(&state, Action::PageDown));
    let empty = frame(&state);
    drive(
        &mut state,
        &store,
        [key(KeyCode::PageDown), key(KeyCode::PageUp)],
    );
    assert_eq!(frame(&state), empty);
    drive(
        &mut state,
        &store,
        [
            key(KeyCode::Char(':')),
            Msg::Paste("page".into()),
            key(KeyCode::Enter),
        ],
    );
    assert!(frame(&state).contains("no command matches"));
    drive(&mut state, &store, [key(KeyCode::Esc)]);

    let mut status = noted_sync::status(&store).unwrap();
    status.remote = Some("https://notes.example".into());
    status.pending = (0..18)
        .map(|i| noted_core::DocPath::workflow(&format!("flow-{i}")).unwrap())
        .collect();
    drive(&mut state, &store, [Msg::SyncStatus(Box::new(Ok(status)))]);
    assert!(!offers(&state, Action::PageUp) && offers(&state, Action::PageDown));
    for (name, code) in [
        ("next page", KeyCode::PageDown),
        ("previous page", KeyCode::PageUp),
    ] {
        let before = frame(&state);
        let mut direct = state.clone();
        drive(&mut direct, &store, [key(code)]);
        drive(
            &mut state,
            &store,
            [
                key(KeyCode::Char(':')),
                Msg::Paste(name.into()),
                key(KeyCode::Enter),
            ],
        );
        assert!(state.prompt.is_none());
        assert_eq!(frame(&state), frame(&direct));
        assert_ne!(frame(&state), before);
    }
    for _ in 0..5 {
        drive(&mut state, &store, [key(KeyCode::PageDown)]);
    }
    assert!(offers(&state, Action::PageUp) && !offers(&state, Action::PageDown));
}

// WP-177b: the git worker, with runners that start no process.
mod git_worker {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc::{self, Receiver},
    };
    use std::time::Duration;

    use noted_core::{Hash, ItemId};
    use noted_git::{
        CallKind, Cancel, CloneOptions, GitCall, GitError, GitFailure, GitOutput, GitRunner, Mode,
        Target,
    };
    use noted_tui::{
        Msg,
        gitjob::{GitRequest, GitWorker},
    };

    /// Answers the version call, then reports `lines` and waits for the cancel of the clone call.
    struct Blocking {
        lines: Vec<String>,
        started: AtomicUsize,
        returned: AtomicBool,
    }

    impl Blocking {
        fn new(lines: &[&str]) -> Arc<Blocking> {
            Arc::new(Blocking {
                lines: lines.iter().map(|l| (*l).to_owned()).collect(),
                started: AtomicUsize::new(0),
                returned: AtomicBool::new(false),
            })
        }
    }

    impl GitRunner for Blocking {
        fn run(
            &self,
            call: &GitCall,
            cancel: &Cancel,
            line: &mut dyn FnMut(&str),
        ) -> Result<GitOutput, GitError> {
            if call.kind == CallKind::Version {
                return Ok(GitOutput {
                    code: Some(0),
                    stdout: b"git version 2.39.5\n".to_vec(),
                    stderr_tail: vec![],
                });
            }
            self.started.fetch_add(1, Ordering::SeqCst);
            for raw in &self.lines {
                line(raw);
            }
            while !cancel.is_cancelled() {
                std::thread::sleep(Duration::from_millis(2));
            }
            self.returned.store(true, Ordering::SeqCst);
            Err(GitError::Stopped)
        }
    }

    struct Panicking;

    impl GitRunner for Panicking {
        fn run(
            &self,
            _: &GitCall,
            _: &Cancel,
            _: &mut dyn FnMut(&str),
        ) -> Result<GitOutput, GitError> {
            panic!("git must not be run")
        }
    }

    fn request(item: ItemId) -> GitRequest {
        GitRequest::Clone(
            Target {
                item,
                rid: "r4m7qa".into(),
                address: "https://example.org/team/noted_rs.git".into(),
                git_ref: Some("main".into()),
                pin: None,
                hash: Hash::of(b"x"),
            },
            CloneOptions {
                depth: None,
                max_bytes: None,
                mode: Mode::Batch,
            },
        )
    }

    fn worker(runner: Arc<dyn GitRunner>) -> (GitWorker, Receiver<Msg>, ItemId, tempfile::TempDir) {
        let (state, store, dir) = super::common::fixture("store-v12");
        let item = state.shared.index.resolve("01M8RQKSEG").unwrap();
        let (tx, rx) = mpsc::channel();
        (GitWorker::spawn(store, runner, tx), rx, item, dir)
    }

    fn next(rx: &Receiver<Msg>) -> Msg {
        rx.recv_timeout(Duration::from_secs(20)).expect("an answer")
    }

    #[test]
    fn progress_is_cleaned_throttled_and_followed_by_the_answer_of_a_stop() {
        let hostile = "Receiving objects: \u{1b}[2J 41%\u{202e}";
        let mut lines: Vec<&str> = vec!["Cloning into '/store/.noted/repos/.new-x'..."];
        lines.extend(std::iter::repeat_n(hostile, 60));
        let runner = Blocking::new(&lines);
        let (worker, rx, item, _dir) = worker(runner.clone());
        worker.submit(7, request(item));
        let Msg::GitProgress(7, first) = next(&rx) else {
            panic!("the first message is a progress line")
        };
        assert!(
            first.starts_with("Receiving objects:") && first.ends_with("41%"),
            "{first:?}"
        );
        assert!(!first.contains(['\u{1b}', '\u{202e}']));
        // A burst of 60 lines within a few milliseconds shows at most one more.
        std::thread::sleep(Duration::from_millis(50));
        worker.cancel(8);
        std::thread::sleep(Duration::from_millis(50));
        assert!(
            !runner.returned.load(Ordering::SeqCst),
            "another id stopped the job"
        );
        worker.cancel(7);
        let mut progress = 1;
        let answer = loop {
            match next(&rx) {
                Msg::GitProgress(7, _) => progress += 1,
                Msg::GitDone(7, answer) => break answer,
                other => panic!("{other:?}"),
            }
        };
        assert!(progress <= 3, "{progress} progress lines of 60");
        assert!(
            matches!(answer.result(), Err(GitFailure::Stopped)),
            "{answer:?}"
        );
        assert!(answer.state().is_none());
    }

    #[test]
    fn shutdown_stops_the_job_and_waits_for_it() {
        let runner = Blocking::new(&["Receiving objects: 1%"]);
        let (mut worker, rx, item, _dir) = worker(runner.clone());
        worker.submit(1, request(item));
        assert!(matches!(next(&rx), Msg::GitProgress(1, _)));
        assert!(!runner.returned.load(Ordering::SeqCst));
        worker.shutdown();
        // The call has returned when shutdown does: no git of this process outlives it.
        assert!(runner.returned.load(Ordering::SeqCst));
        assert!(
            matches!(next(&rx), Msg::GitDone(1, answer) if matches!(answer.result(), Err(GitFailure::Stopped)))
        );
        // A second shutdown, and a job after it, are harmless.
        worker.shutdown();
        worker.submit(2, request(item));
        assert!(rx.recv_timeout(Duration::from_millis(100)).is_err());
    }

    #[test]
    fn the_stop_handle_ends_a_job_from_another_thread_and_waits_for_it() {
        let runner = Blocking::new(&[]);
        let (worker, rx, item, _dir) = worker(runner.clone());
        let stop = worker.stopper();
        assert!(stop.stop_and_wait(Duration::from_secs(5)), "nothing runs");
        worker.submit(1, request(item));
        while runner.started.load(Ordering::SeqCst) == 0 {
            std::thread::sleep(Duration::from_millis(2));
        }
        let from_elsewhere =
            std::thread::spawn(move || stop.stop_and_wait(Duration::from_secs(20)));
        assert!(from_elsewhere.join().unwrap(), "the job was gone in time");
        assert!(runner.returned.load(Ordering::SeqCst));
        assert!(
            matches!(next(&rx), Msg::GitDone(1, answer) if matches!(answer.result(), Err(GitFailure::Stopped)))
        );
    }

    #[test]
    fn dropping_the_worker_stops_a_running_job_too() {
        let runner = Blocking::new(&[]);
        let (worker, rx, item, _dir) = worker(runner.clone());
        worker.submit(1, request(item));
        while runner.started.load(Ordering::SeqCst) == 0 {
            std::thread::sleep(Duration::from_millis(2));
        }
        drop(worker);
        assert!(runner.returned.load(Ordering::SeqCst));
        assert!(matches!(next(&rx), Msg::GitDone(1, _)));
    }

    #[test]
    fn a_runner_that_panics_gives_a_failure_and_the_thread_goes_on() {
        let (worker, rx, item, _dir) = worker(Arc::new(Panicking));
        for id in [1, 2] {
            worker.submit(id, request(item));
            let Msg::GitDone(got, answer) = next(&rx) else {
                panic!("an answer")
            };
            assert_eq!(got, id);
            assert!(matches!(answer.result(), Err(GitFailure::Git(_))));
        }
    }

    #[test]
    fn an_idle_worker_runs_nothing_and_says_nothing() {
        let (worker, rx, _store, _dir) = worker(Arc::new(Panicking));
        assert!(rx.recv_timeout(Duration::from_millis(150)).is_err());
        drop(worker);
        assert!(rx.try_recv().is_err());
    }
}
