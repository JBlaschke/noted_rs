mod common;

use std::sync::mpsc::{self, Sender};
use std::time::Duration;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use noted_core::{DocPath, Hash, ops};
use noted_sync::{Parked, ParkedContent, SyncReport, SyncStatus};
use noted_tui::app::{ConflictAction, JobFailed, SyncIndicator, drive, render_to_string, snapshot};
use noted_tui::worker::{Job, Jobs};
use noted_tui::{Effect, Msg, State, ViewId, update};

fn tick(sec: i64) -> Msg {
    Msg::Tick(jiff::Timestamp::from_second(sec).unwrap())
}
fn key(code: KeyCode) -> Msg {
    Msg::Key(KeyEvent::new(code, KeyModifiers::NONE))
}
fn ch(c: char) -> Msg {
    key(KeyCode::Char(c))
}

struct Fake {
    status: SyncStatus,
    result: Result<SyncReport, JobFailed>,
}

impl Default for Fake {
    fn default() -> Self {
        Self {
            status: SyncStatus {
                remote: Some("https://notes.example".into()),
                last_sync: Some(jiff::Timestamp::UNIX_EPOCH),
                last_seq: 3,
                pending: vec![],
                parked: vec![],
            },
            result: Ok(Default::default()),
        }
    }
}
impl Jobs for Fake {
    fn run(&mut self, job: Job, progress: &Sender<Msg>) -> Msg {
        match job {
            Job::Status => Msg::SyncStatus(Box::new(Ok(self.status.clone()))),
            Job::Sync => {
                progress.send(Msg::SyncStarted).unwrap();
                Msg::SyncDone(Box::new(self.result.clone()))
            }
            Job::Conflict { id, action } => {
                let i = self.status.parked.iter().position(|c| c.id == id).unwrap();
                let content = match action {
                    ConflictAction::Show => Some(Box::new(ParkedContent {
                        meta: self.status.parked[i].clone(),
                        local: b"offline title".to_vec(),
                        remote: b"phone title".to_vec(),
                    })),
                    ConflictAction::Restore => {
                        self.status.pending.push(self.status.parked.remove(i).path);
                        None
                    }
                    ConflictAction::Drop => {
                        self.status.parked.remove(i);
                        None
                    }
                };
                Msg::ConflictDone {
                    id,
                    action,
                    result: Ok(content),
                }
            }
            Job::Archive { .. }
            | Job::OpenBlob { .. }
            | Job::SaveBlob(..)
            | Job::AttachFile { .. }
            | Job::OpenFile { .. } => {
                panic!("unexpected archive or file job: {job:?}")
            }
        }
    }
}
impl Fake {
    fn reply(&mut self, state: &mut State, effects: Vec<Effect>) {
        for effect in effects {
            let Effect::Job(job) = effect else {
                panic!("unexpected {effect:?}")
            };
            let (tx, rx) = mpsc::channel();
            let reply = self.run(job, &tx);
            for msg in rx.try_iter().chain([reply]) {
                let effects = update(state, msg);
                self.reply(state, effects);
            }
        }
    }
    fn send(&mut self, state: &mut State, msg: Msg) {
        let effects = update(state, msg);
        self.reply(state, effects);
    }
}
fn parked(id: &str) -> Parked {
    Parked {
        id: id.into(),
        path: DocPath::workflow(id).unwrap(),
        at: jiff::Timestamp::UNIX_EPOCH,
        base: None,
        local: Hash::of(b"offline title"),
        remote: Hash::of(b"phone title"),
        conflicts: vec![],
    }
}

#[test]
fn local_status_and_conflict_actions() {
    let (mut state, _store, _dir) = common::fixture("store-basic");
    state.shared.sync = SyncIndicator::Unknown;
    state.shared.message = None;
    let mut fake = Fake::default();
    fake.send(&mut state, Msg::Go(ViewId::Sync));
    insta::assert_snapshot!("synced", render_to_string(&state, 80, 14));
    fake.status.pending.push(DocPath::config());
    fake.send(&mut state, Msg::Go(ViewId::Sync));
    insta::assert_snapshot!("pending", render_to_string(&state, 80, 14));
    let jobs = update(&mut state, ch('u'));
    assert_eq!(jobs, [Effect::Job(Job::Sync)]);
    let (tx, rx) = mpsc::channel();
    fake.result = Err(JobFailed {
        offline: true,
        message: "connection failed".into(),
    });
    let reply = fake.run(Job::Sync, &tx);
    update(&mut state, rx.recv().unwrap());
    insta::assert_snapshot!("syncing", render_to_string(&state, 80, 14));
    fake.status.parked = vec![parked("first"), parked("second")];
    fake.send(&mut state, reply);
    assert_eq!(state.shared.sync, SyncIndicator::Offline);
    insta::assert_snapshot!("offline", render_to_string(&state, 80, 14));
    fake.result = Ok(Default::default()); // Neither open conflict is newly parked.
    fake.send(&mut state, ch('u'));
    assert_eq!(state.shared.sync, SyncIndicator::Conflicts(2));
    insta::assert_snapshot!("conflicts", render_to_string(&state, 80, 14));
    fake.send(&mut state, ch('j'));
    fake.send(&mut state, key(KeyCode::Enter));
    let detail = render_to_string(&state, 80, 14);
    assert!(
        detail.contains("second")
            && detail.contains("offline title")
            && detail.contains("phone title")
    );
    fake.send(&mut state, ch('R'));
    assert_eq!(fake.status.parked, [parked("first")]);
    assert!(
        fake.status
            .pending
            .contains(&DocPath::workflow("second").unwrap())
    );
    let jobs = update(&mut state, tick(999));
    assert!(!jobs.contains(&Effect::Job(Job::Sync)));
    fake.reply(&mut state, jobs);
    fake.send(&mut state, ch('d'));
    fake.send(&mut state, ch('n'));
    assert_eq!(fake.status.parked.len(), 1);
    fake.send(&mut state, ch('d'));
    fake.send(&mut state, ch('y'));
    assert!(fake.status.parked.is_empty());
}

#[test]
fn sync_hints_follow_the_selected_row() {
    let mut state = State::default();
    let mut fake = Fake::default();
    fake.status.remote = None;
    fake.send(&mut state, Msg::Go(ViewId::Sync));
    let hints = |state: &State| {
        render_to_string(state, 100, 30)
            .lines()
            .nth_back(1)
            .unwrap()
            .trim()
            .to_string()
    };
    let check_help = |state: &State, can_open: bool| {
        let options = palette_entries(state);
        for action in [
            "open",
            "restore the parked version",
            "drop the parked version (asks first)",
        ] {
            assert_eq!(options.iter().any(|entry| entry == action), can_open);
        }
        let mut state = state.clone();
        update(&mut state, ch('?'));
        let help = render_to_string(&state, 100, 64);
        assert!(help.contains("Help: Sync"));
        assert_eq!(help.contains("Enter: open"), can_open);
        assert_eq!(help.contains("R: restore the parked version"), can_open);
        assert_eq!(help.contains("d: drop the parked version"), can_open);
    };
    assert_eq!(hints(&state), "esc back · : commands · ? help");
    check_help(&state, false);
    fake.status.remote = Some("https://notes.example".into());
    state.shared.sync = SyncIndicator::Unknown;
    fake.status.parked = vec![parked("draft")];
    fake.send(&mut state, Msg::Go(ViewId::Sync));
    assert_eq!(
        hints(&state),
        "u sync · enter show · R restore · esc back · : commands · ? help"
    );
    check_help(&state, true);
    fake.result = Ok(SyncReport {
        recovery: ["recovered".into()].into(),
        ..Default::default()
    });
    fake.send(&mut state, ch('u'));
    fake.send(&mut state, key(KeyCode::Down));
    assert_eq!(hints(&state), "u sync · esc back · : commands · ? help");
    check_help(&state, false);
}

fn palette_entries(state: &State) -> Vec<String> {
    use noted_tui::{keymap, widgets::prompt::PromptKind};
    let mut state = state.clone();
    assert!(update(&mut state, Msg::Key(keymap::press("Ctrl-P").unwrap())).is_empty());
    let prompt = state.prompt.unwrap();
    assert_eq!(prompt.title, "Commands");
    let PromptKind::Choice { options, .. } = prompt.kind else {
        panic!("expected command choices");
    };
    options
}

#[test]
fn other_view_palettes_keep_their_executable_entries() {
    let (mut state, store, _dir) = common::fixture("store-basic");
    let root = state.shared.index.roots()[0];
    // The filter line is the view whose text field takes every printable character (it was
    // Search's before the Items view): only its keys with a name are executable there.
    for msgs in [
        vec![Msg::Go(ViewId::Items)],
        vec![Msg::OpenItem(root)],
        vec![Msg::Go(ViewId::Items), ch('/')],
    ] {
        drive(&mut state, &store, msgs);
        let typing = noted_tui::views::items::typing(&state);
        let available = noted_tui::app::available(&state);
        let ordered: Vec<_> = noted_tui::keymap::bindings_for(state.view)
            .into_iter()
            .filter(|b| available.contains(b))
            .collect();
        assert_eq!(available, ordered, "{:?}: order", state.view);
        let expected: Vec<_> = available.iter().map(|b| b.help).collect();
        let options = palette_entries(&state);
        assert_eq!(options, expected, "{:?}", state.view);
        let (offered, absent) = match (state.view, typing) {
            (ViewId::Items, false) => ("rename", "cancel or reopen the todo"),
            (ViewId::Item, _) => ("edit labels", "change the sort order"),
            (ViewId::Items, true) => ("help", "open"),
            _ => unreachable!(),
        };
        assert!(options.iter().any(|entry| entry == offered), "{offered}");
        for disabled in [absent, "commands", "sync now"] {
            assert!(!options.iter().any(|entry| entry == disabled), "{disabled}");
        }
        if typing {
            // The line owns `q` as text and `Esc` as `done`: neither is a command there.
            for disabled in ["quit", "back"] {
                assert!(!options.iter().any(|entry| entry == disabled), "{disabled}");
            }
        }
    }
}

#[test]
fn other_view_hint_rows_are_unchanged() {
    let (mut state, store, _dir) = common::fixture("store-basic");
    let root = state.shared.index.roots()[0];
    for (msgs, expected) in [
        (
            vec![Msg::Go(ViewId::Items)],
            " a add · t todo · T child todo · e edit · : commands · ? help",
        ),
        (
            vec![Msg::OpenItem(root)],
            " e edit · tab region · esc back · : commands · ? help",
        ),
        (
            // Search's row was `esc back · Ctrl-P commands · F1 help`: the filter line's is
            // the same with `esc` meaning `done` and `enter` applying the filter.
            vec![Msg::Go(ViewId::Items), ch('/')],
            " enter apply · esc done · Ctrl-P commands · F1 help",
        ),
    ] {
        drive(&mut state, &store, msgs);
        assert_eq!(
            render_to_string(&state, 100, 30).lines().nth_back(1),
            Some(expected)
        );
    }
}

#[test]
fn last_recovery_paths_remain_readable_after_an_idle_sync() {
    let paths: Vec<_> = (1..=4)
        .map(|i| {
            format!(
                ".noted/conflicts/deleted-events/{:026}/events/{i:026}.jsonl/{i:064x}",
                1
            )
        })
        .collect();
    for width in [80, 40] {
        let height = 10;
        let mut state = State::default();
        state.shared.store_name = "Field notebook".into();
        state.shared.sync = SyncIndicator::Unknown;
        let mut fake = Fake::default();
        fake.send(&mut state, Msg::Resize { width, height });
        fake.result = Ok(SyncReport {
            pulled: 4,
            recovery: paths.iter().map(Into::into).collect(),
            ..Default::default()
        });
        fake.send(&mut state, ch('u'));
        assert!(render_to_string(&state, width, height).contains("S: recovery"));
        fake.result = Ok(Default::default());
        fake.send(&mut state, ch('u'));
        fake.send(&mut state, ch('S')); // also refreshes status, with no parked conflicts

        let body = noted_tui::app::body_area(&state);
        let last_row = usize::from(body.bottom() - 2);
        let unmark = |line: &str| {
            line.trim()
                .trim_matches('│')
                .trim()
                .trim_start_matches('›')
                .trim()
                .to_owned()
        };
        let mut screen = render_to_string(&state, width, height);
        assert!(screen.contains("Recovery paths (4)"));
        let mut seen: String = screen
            .lines()
            .skip(usize::from(body.y + 1))
            .take(usize::from(body.height - 2))
            .map(unmark)
            .collect();
        let wrapped_rows: usize = paths
            .iter()
            .map(|p| p.len().div_ceil(usize::from(body.width - 6)))
            .sum();
        for _ in 0..wrapped_rows {
            fake.send(&mut state, key(KeyCode::Down));
            let next = render_to_string(&state, width, height);
            if next != screen {
                seen.push_str(&unmark(next.lines().nth(last_row).unwrap()));
                screen = next;
            }
        }
        assert!(
            seen.ends_with(&paths.concat()),
            "incomplete recovery paths at {width} columns"
        );

        fake.status.parked.push(parked("draft"));
        fake.send(&mut state, ch('S'));
        fake.send(&mut state, ch('R')); // reading a path cannot restore a parked draft
        assert_eq!(fake.status.parked.len(), 1);
        fake.send(&mut state, ch('g'));
        fake.send(&mut state, key(KeyCode::Enter));
        assert!(render_to_string(&state, width, height).contains("Parked at:"));
        fake.send(&mut state, key(KeyCode::Esc));

        fake.result = Ok(SyncReport {
            recovery: ["new-location".into()].into(),
            ..Default::default()
        });
        fake.send(&mut state, ch('u'));
        fake.send(&mut state, key(KeyCode::PageDown));
        let screen = render_to_string(&state, width, height);
        assert!(screen.contains("Recovery paths (1)") && screen.contains("new-location"));
    }
}

#[test]
fn manual_sync_failure_leaves_tree_editable() {
    let (mut state, store, _dir) = common::fixture("store-basic");
    state.shared.sync = SyncIndicator::Unknown;
    let mut fake = Fake {
        result: Err(JobFailed {
            offline: true,
            message: "transport failed".into(),
        }),
        ..Default::default()
    };
    assert_eq!(update(&mut state, tick(0)), [Effect::Job(Job::Status)]);
    fake.reply(&mut state, vec![Effect::Job(Job::Status)]);
    assert!(update(&mut state, tick(600)).is_empty());
    let jobs = drive(&mut state, &store, [ch('u')]);
    assert_eq!(jobs, [Effect::Job(Job::Sync)]);
    fake.reply(&mut state, jobs);
    let id = state.shared.index.roots()[0];
    let effects = drive(&mut state, &store, [ch('r'), ch('!'), key(KeyCode::Enter)]);
    fake.reply(&mut state, effects);
    assert!(ops::load_item(&store, &id).unwrap().0.title.ends_with('!'));
    assert_eq!(state.shared.sync, SyncIndicator::Offline);
    assert!(update(&mut state, tick(900)).is_empty());
    fake.result = Err(JobFailed {
        offline: false,
        message: "server refused the token".into(),
    });
    fake.send(&mut state, ch('u'));
    assert_ne!(state.shared.sync, SyncIndicator::Offline);
    assert!(state.shared.message.unwrap().text.contains("token"));
}

#[test]
fn ticks_schedule_start_interval_and_last_change_without_refresh_loops() {
    let (mut state, store, _dir) = common::fixture("store-basic");
    let mut fake = Fake::default();
    state.shared.sync = SyncIndicator::Unknown;
    state.shared.auto_sync_interval = Some(Duration::from_secs(60));
    let jobs = update(&mut state, tick(0));
    assert_eq!(jobs, [Effect::Job(Job::Status), Effect::Job(Job::Sync)]);
    assert!(update(&mut state, tick(1)).is_empty());
    fake.reply(&mut state, jobs);
    fake.send(&mut state, tick(50));
    fake.send(&mut state, Msg::Go(ViewId::Sync));
    assert!(update(&mut state, tick(59)).is_empty());
    let jobs = update(&mut state, tick(60));
    assert_eq!(jobs, [Effect::Job(Job::Sync)]);
    fake.result = Ok(SyncReport {
        pulled: 1,
        ..Default::default()
    });
    fake.reply(&mut state, jobs);
    let mut snap = snapshot(&store).unwrap();
    snap.seq += 1;
    let jobs = drive(&mut state, &store, [Msg::Reloaded(Box::new(snap.clone()))]);
    fake.reply(&mut state, jobs);
    assert!(update(&mut state, tick(72)).is_empty());
    fake.status.pending.push(DocPath::config());
    snap.seq += 1;
    let jobs = drive(&mut state, &store, [Msg::Reloaded(Box::new(snap.clone()))]);
    fake.reply(&mut state, jobs);
    fake.send(&mut state, tick(79));
    snap.seq += 1;
    let jobs = drive(&mut state, &store, [Msg::Reloaded(Box::new(snap.clone()))]);
    fake.reply(&mut state, jobs);
    assert!(update(&mut state, tick(82)).is_empty());
    snap.seq -= 1;
    assert!(update(&mut state, Msg::Reloaded(Box::new(snap))).is_empty());
    fake.send(&mut state, Msg::Go(ViewId::Sync));
    assert!(update(&mut state, tick(88)).is_empty());
    assert_eq!(update(&mut state, tick(89)), [Effect::Job(Job::Sync)]);
}

#[test]
fn edit_during_a_pull_keeps_its_debounce_time() {
    let (mut state, store, _dir) = common::fixture("store-basic");
    let mut fake = Fake::default();
    state.shared.sync = SyncIndicator::Unknown;
    state.shared.auto_sync_interval = Some(Duration::from_secs(60));
    let jobs = update(&mut state, tick(0));
    assert_eq!(jobs, [Effect::Job(Job::Status), Effect::Job(Job::Sync)]);
    fake.reply(&mut state, vec![Effect::Job(Job::Status)]);
    update(&mut state, Msg::SyncStarted);
    fake.send(&mut state, tick(4));
    let mut s = snapshot(&store).unwrap();
    s.seq += 1;
    let reads = drive(&mut state, &store, [Msg::Reloaded(Box::new(s.clone()))]);
    assert_eq!(reads, [Effect::Job(Job::Status)]);
    fake.send(&mut state, tick(6));
    let done = Msg::SyncDone(Box::new(Ok(SyncReport {
        pulled: 1,
        ..Default::default()
    })));
    assert!(update(&mut state, done).is_empty()); // Status is already queued behind Sync.
    fake.status.pending.push(DocPath::config());
    fake.reply(&mut state, reads);
    let reads = drive(&mut state, &store, [Msg::Reloaded(Box::new(s))]);
    fake.reply(&mut state, reads);
    assert!(update(&mut state, tick(13)).is_empty());
    assert_eq!(update(&mut state, tick(14)), [Effect::Job(Job::Sync)]);
}

#[test]
fn store_jobs_show_restore_and_drop_without_a_server() {
    use noted_core::ItemId;
    use noted_tui::worker::StoreJobs;
    use std::fs;

    let (mut state, store, _dir) = common::fixture("store-basic");
    fs::write(
        store.state_dir().join("local.toml"),
        "device='laptop'\n[remote]\nurl='http://127.0.0.1:1'\nauto_sync=false\nblobs='lazy'\n",
    )
    .unwrap();
    let path = DocPath::config();
    let (remote, remote_hash) = store.read(&path).unwrap().unwrap();
    let local = String::from_utf8(remote.clone())
        .unwrap()
        .replace("Cluster notes", "Recovered notebook")
        .into_bytes();
    assert_ne!(local, remote);
    for _ in 0..2 {
        let parked = store
            .state_dir()
            .join("conflicts")
            .join(ItemId::generate().to_string());
        fs::create_dir_all(&parked).unwrap();
        fs::write(parked.join("meta.json"),format!(r#"{{"path":"{path}","at":"1970-01-01T00:00:00Z","base":null,"remote":"{remote_hash}","local":"{}","conflicts":[]}}"#, Hash::of(&local))).unwrap();
        fs::write(parked.join("local"), &local).unwrap();
        fs::write(parked.join("remote"), &remote).unwrap();
    }
    let mut worker = StoreJobs::new(store.clone(), "test@laptop");
    let (tx, _rx) = mpsc::channel();
    state.shared.sync = SyncIndicator::Unknown;
    let mut send = |state: &mut State, msg| {
        let mut effects = update(state, msg);
        while let Some(effect) = effects.pop() {
            let Effect::Job(job) = effect else {
                panic!("unexpected {effect:?}")
            };
            assert_ne!(job, Job::Sync);
            effects.extend(update(state, worker.run(job, &tx)));
        }
    };
    send(&mut state, Msg::Go(ViewId::Sync));
    assert_eq!(state.shared.sync, SyncIndicator::Conflicts(2));
    send(&mut state, key(KeyCode::Enter));
    assert!(render_to_string(&state, 100, 40).contains("Recovered notebook"));
    let seq = store.head_seq();
    send(&mut state, ch('R'));
    let changes = store.changes_since(seq, 10).unwrap().changes;
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].actor, "test@laptop");
    assert_eq!(store.read(&path).unwrap().unwrap().0, local);
    send(&mut state, ch('d'));
    send(&mut state, ch('y'));
    assert_eq!(store.head_seq(), changes[0].seq);
    assert!(noted_sync::conflicts(&store).unwrap().is_empty());
    send(&mut state, tick(100));
    assert_eq!(update(&mut state, ch('u')), [Effect::Job(Job::Sync)]);
}

#[test]
fn sync_hints_and_conflict_count_follow_store_state() {
    let (mut state, store, _dir) = common::fixture("store-basic");
    drive(&mut state, &store, [Msg::Go(ViewId::Sync)]);
    assert!(!render_to_string(&state, 100, 30).contains("u sync"));
    for (count, label) in [(1, "! 1 conflict"), (2, "! 2 conflicts")] {
        state.shared.sync = SyncIndicator::Conflicts(count);
        let screen = render_to_string(&state, 100, 30);
        assert!(screen.lines().last().unwrap().ends_with(label));
        assert!(screen.contains("u sync"));
    }
}

fn wide_fake() -> Fake {
    let mut fake = Fake::default();
    fake.status.pending = vec![DocPath::config(), DocPath::workflow("onboarding").unwrap()];
    fake.status.parked = vec![parked("first"), parked("second"), parked("third")];
    fake.status.parked[1].conflicts = vec![noted_core::Conflict {
        key: "title".into(),
        local: Some("offline title".into()),
        remote: Some("phone title".into()),
    }];
    fake.result = Ok(SyncReport {
        recovery: ["recovery/config-0001.toml", "recovery/flow-0002.md"]
            .into_iter()
            .map(Into::into)
            .collect(),
        ..Default::default()
    });
    fake
}

fn wide_sync(width: u16, height: u16) -> (State, Fake) {
    let (mut state, _store, _dir) = common::fixture("store-v12");
    std::mem::forget(_dir);
    state.shared.sync = SyncIndicator::Unknown;
    state.shared.message = None;
    let mut fake = wide_fake();
    fake.send(&mut state, Msg::Resize { width, height });
    fake.send(&mut state, Msg::Go(ViewId::Sync));
    (state, fake)
}

#[test]
fn wide_sync_has_the_list_on_the_left_and_the_conflict_beside_it() {
    for (width, height) in [(120, 40), (160, 45), (200, 50)] {
        let (mut state, mut fake) = wide_sync(width, height);
        fake.send(&mut state, ch('u'));
        fake.send(&mut state, ch('j'));
        let colour = render_to_string(&state, width, height);
        let styles = noted_tui::app::render_styled(&state, width, height);
        let top = colour.lines().next().unwrap();
        let panels: Vec<_> = top
            .match_indices('╭')
            .map(|(i, _)| top[..i].chars().count())
            .collect();
        assert_eq!(panels, [1, 41], "{colour}");
        assert!(
            top.contains("Sync") && top.contains("Conflict second"),
            "{colour}"
        );
        // The list is on the left: parked rows, the pending documents and the recovery paths.
        let left: Vec<String> = colour
            .lines()
            .map(|l| l.chars().skip(1).take(40).collect())
            .collect();
        for text in [
            "Pending documents",
            "Parked conflicts (3)",
            "Recovery paths (2)",
        ] {
            assert!(left.iter().any(|l| l.contains(text)), "{text}\n{colour}");
        }
        assert!(
            left.iter().any(|l| l.contains("recovery/flow-0002.md")),
            "{colour}"
        );
        // The right side has the selected one's details before it is opened.
        let right: Vec<String> = colour
            .lines()
            .map(|l| l.chars().skip(41).collect())
            .collect();
        assert!(
            right.iter().any(|l| l.contains("title: offline title")),
            "{colour}"
        );
        assert!(
            right
                .iter()
                .any(|l| l.contains("Enter shows both versions")),
            "{colour}"
        );
        assert!(!right.iter().any(|l| l.contains("phone title\nlocal")));
        insta::assert_snapshot!(
            format!("sync_wide_{width}x{height}"),
            format!("{colour}\n\n{styles}")
        );

        fake.send(&mut state, key(KeyCode::Enter));
        let opened = render_to_string(&state, width, height);
        assert!(
            opened.contains("Local (parked):") && opened.contains("phone title"),
            "{opened}"
        );
        // The list keeps the selection in view and the panning is the detail's.
        assert!(opened.contains("workflows/second.toml  second"), "{opened}");
        insta::assert_snapshot!(format!("sync_wide_{width}x{height}_open"), opened);
        fake.send(&mut state, key(KeyCode::Right));
        assert_ne!(render_to_string(&state, width, height), opened);
        fake.send(&mut state, key(KeyCode::Left));
        assert_eq!(render_to_string(&state, width, height), opened);
        fake.send(&mut state, key(KeyCode::Esc));
        assert_eq!(render_to_string(&state, width, height), colour);

        state.shared.theme.ascii = true;
        let ascii = render_to_string(&state, width, height);
        assert!(ascii.is_ascii(), "{ascii}");
        insta::assert_snapshot!(format!("sync_wide_{width}x{height}_ascii"), ascii);
        state.shared.theme.ascii = false;
        state.shared.theme.no_color = true;
        assert_eq!(render_to_string(&state, width, height), colour);
        let mono = noted_tui::app::render_styled(&state, width, height);
        assert!(mono.lines().all(|l| l.contains(" Reset/Reset ")));
        assert!(!mono.contains("REVERSED") && !styles.contains("REVERSED"));
    }
}

#[test]
fn compact_sync_keeps_its_one_panel_and_wide_sync_pages_what_is_beside_it() {
    let (mut state, mut fake) = wide_sync(100, 30);
    let frame = render_to_string(&state, 100, 30);
    assert_eq!(
        frame.lines().next().unwrap().matches('╭').count(),
        1,
        "{frame}"
    );
    assert!(frame.contains("Enter show  R restore  d drop"), "{frame}");
    state.shared.theme.ascii = false;
    // Wide and short enough that the list scrolls: PgDn scrolls the list, and offers says so.
    let (mut state2, mut fake2) = wide_sync(120, 28);
    fake2.status.pending = (0..30)
        .map(|i| DocPath::workflow(&format!("flow-{i}")).unwrap())
        .collect();
    fake2.send(&mut state2, Msg::Go(ViewId::Sync));
    let offers = |s: &State, a: noted_tui::keymap::Action| {
        noted_tui::app::available(s).iter().any(|b| b.action == a)
    };
    use noted_tui::keymap::Action;
    assert!(offers(&state2, Action::PageDown) && !offers(&state2, Action::PageUp));
    let before = render_to_string(&state2, 120, 28);
    fake2.send(&mut state2, key(KeyCode::PageDown));
    assert_ne!(render_to_string(&state2, 120, 28), before);
    fake2.send(&mut state2, key(KeyCode::PageUp));
    assert_eq!(render_to_string(&state2, 120, 28), before);
    fake.send(&mut state, key(KeyCode::Enter));
}

#[test]
fn wide_sync_offers_is_exactly_what_a_key_does() {
    use noted_tui::keymap::Action;
    let keys = [
        (KeyCode::Enter, Action::Open),
        (KeyCode::Char('R'), Action::Restore),
        (KeyCode::Char('d'), Action::Delete),
        (KeyCode::PageUp, Action::PageUp),
        (KeyCode::PageDown, Action::PageDown),
    ];
    let mut tried = 0;
    for (width, height, script) in [
        (120, 40, vec![]),
        (120, 40, vec![key(KeyCode::Enter)]),
        (120, 28, vec![ch('G')]),
        (
            160,
            45,
            vec![ch('j'), key(KeyCode::Enter), key(KeyCode::Right)],
        ),
        (80, 24, vec![]),
    ] {
        let (mut state, mut fake) = wide_sync(width, height);
        fake.send(&mut state, ch('u'));
        for msg in script {
            fake.send(&mut state, msg);
        }
        let before = render_to_string(&state, width, height);
        let offered = noted_tui::app::available(&state);
        for (code, action) in keys {
            let mut fresh = state.clone();
            let effects = update(&mut fresh, key(code));
            let changed = render_to_string(&fresh, width, height) != before || !effects.is_empty();
            let listed = offered.iter().any(|b| b.action == action);
            assert_eq!(listed, changed, "{width}x{height} {action:?}\n{before}");
            tried += 1;
        }
    }
    assert_eq!(tried, 25);
    // Panning is offered exactly while a conflict is open, as in v1.2 (it may not move a
    // detail that is narrower than its panel).
    let (mut state, mut fake) = wide_sync(120, 40);
    let offered = |s: &State, a| noted_tui::app::available(s).iter().any(|b| b.action == a);
    assert!(!offered(&state, Action::PanLeft) && !offered(&state, Action::PanRight));
    fake.send(&mut state, key(KeyCode::Enter));
    assert!(offered(&state, Action::PanLeft) && offered(&state, Action::PanRight));
}
