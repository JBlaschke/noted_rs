//! WP-177a: repositories in the Resources panel of the Item view: the rows, `g`, `r`, `e`, `d`,
//! `p` and `y`, and the two ops behind them. No test runs `git` or contacts a host.

mod common;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use noted_core::{
    DocPath, Expect, Hash, ItemId, Resource, Store, ops,
    ops::{NewRepository, PinChange},
    repository::{HTTP_NOTICE, RepoInput, clone_dir_name},
};
use noted_git::{CallKind, CloneOutcome, CloneState, FakeAnswer, FakeGit, GitFailure, GitReport};
use std::sync::Arc;

use noted_tui::{
    Effect, Msg, State, ViewId,
    app::{OpOk, OpRequest, TextTarget, available, drive, perform, render_to_string, update},
    gitjob::{GitAnswer, GitKind, GitRequest, GitWorker},
    keymap::Action,
    views,
};

const T1: &str = "01M8RQKSEG";
const FULL: &str = "https://example.org/team/noted_rs.git";
const PIN: &str = "4f0b6a5e2d1c93a87b6e5d4c3b2a190807f6e5d4";
/// A title with U+202E, U+2066, U+200B and U+061C, as it stands in a TOML basic string.
const HOSTILE_TOML: &str = "ab\\u202ecd\\u2066ef\\u200bgh\\u061cij";
const HOSTILE_CHARS: [char; 4] = ['\u{202e}', '\u{2066}', '\u{200b}', '\u{61c}'];
const BAD: &str = "file:///etc/pass\u{1b}[31mwd\u{7}";

struct Scene {
    state: State,
    store: Store,
    id: ItemId,
    // The directory stays until the end of the test.
    _dir: tempfile::TempDir,
}

fn hash_of(scene: &Scene) -> Hash {
    ops::load_item(&scene.store, &scene.id).unwrap().1
}

fn expect(scene: &Scene) -> Expect {
    Expect::Hash(hash_of(scene))
}

fn resources_of(scene: &Scene) -> Vec<Resource> {
    ops::load_item(&scene.store, &scene.id).unwrap().0.resources
}

/// The one resource with this title.
fn titled(scene: &Scene, title: &str) -> Resource {
    resources_of(scene)
        .into_iter()
        .find(|r| r.title.as_deref() == Some(title))
        .unwrap()
}

fn add(scene: &Scene, address: &str, git_ref: Option<&str>, title: Option<&str>) -> String {
    ops::add_repository(
        &scene.store,
        &scene.id,
        NewRepository {
            input: RepoInput {
                address: address.into(),
                git_ref: git_ref.map(str::to_owned),
            },
            title: title.map(str::to_owned),
            note: None,
        },
        expect(scene),
        "fixture",
    )
    .unwrap()
    .0
}

fn pin(scene: &Scene, rid: &str, address: &str, git_ref: Option<&str>) {
    ops::pin_repository(
        &scene.store,
        &scene.id,
        rid,
        PinChange {
            address: address.into(),
            git_ref: git_ref.map(str::to_owned),
            pin: Some(PIN.into()),
        },
        expect(scene),
        "fixture",
    )
    .unwrap();
}

fn clone_dir(scene: &Scene, rid: &str) {
    let name = clone_dir_name(&scene.id, rid).unwrap();
    std::fs::create_dir_all(scene.store.state_dir().join("repos").join(name)).unwrap();
}

/// Writes one more resource into the item's file by hand, the way a hostile peer could.
fn place_bad(scene: &Scene, rid: &str, address: &str, title: Option<&str>) {
    let path = scene.store.dir().join(DocPath::item(&scene.id).as_str());
    let text = std::fs::read_to_string(&path).unwrap();
    let close = text[4..].find("\n+++\n").unwrap() + 4;
    let escaped = address
        .replace('\\', "\\\\")
        .replace('\u{1b}', "\\u001b")
        .replace('\u{7}', "\\u0007");
    let mut block = format!("\n[[resources]]\nid = \"{rid}\"\ngit = \"{escaped}\"");
    if let Some(title) = title {
        block.push_str(&format!("\ntitle = \"{title}\""));
    }
    std::fs::write(path, format!("{}{block}{}", &text[..close], &text[close..])).unwrap();
}

/// Writes one more link into the item's file by hand, with a title as it stands in TOML.
fn place_link(scene: &Scene, rid: &str, url: &str, title: &str) {
    let path = scene.store.dir().join(DocPath::item(&scene.id).as_str());
    let text = std::fs::read_to_string(&path).unwrap();
    let close = text[4..].find("\n+++\n").unwrap() + 4;
    let block = format!("\n[[resources]]\nid = \"{rid}\"\nurl = \"{url}\"\ntitle = \"{title}\"");
    std::fs::write(path, format!("{}{block}{}", &text[..close], &text[close..])).unwrap();
}

/// A copy of `store-v12` whose T1 item has the repositories of `kinds` after its link: `full` (a
/// title, a branch, a pin and a clone), `bare` (no title, no pin, no clone), `pinned` (a pin, no
/// clone), `cloned` (a clone, no pin) and `bad` (a stored address that fails its check). The item
/// is open and `script` has been typed.
fn scene(kinds: &[&str], size: (u16, u16), script: &str) -> Scene {
    let (state, store, dir) = common::fixture("store-v12");
    let id = state.shared.index.resolve(T1).unwrap();
    let mut scene = Scene {
        state,
        store,
        id,
        _dir: dir,
    };
    for kind in kinds {
        match *kind {
            "full" => {
                let rid = add(&scene, FULL, Some("main"), Some("noted source"));
                pin(&scene, &rid, FULL, Some("main"));
                clone_dir(&scene, &rid);
            }
            "bare" => {
                add(&scene, "git@example.org:team/other.git", None, None);
            }
            "pinned" => {
                let rid = add(
                    &scene,
                    "https://example.org/team/pinned.git",
                    None,
                    Some("pinned"),
                );
                pin(&scene, &rid, "https://example.org/team/pinned.git", None);
            }
            "cloned" => {
                let rid = add(
                    &scene,
                    "https://example.org/team/cloned.git",
                    None,
                    Some("cloned"),
                );
                clone_dir(&scene, &rid);
            }
            "bad" => place_bad(&scene, "r4m7qa", BAD, Some("odd one")),
            "hostile" => place_bad(
                &scene,
                "r5h0st",
                "https://example.org/team/hostile.git",
                Some(HOSTILE_TOML),
            ),
            "hostile-link" => place_link(
                &scene,
                "r6l1nk",
                "https://example.org/hostile",
                HOSTILE_TOML,
            ),
            "file" => {
                let dir = tempfile::tempdir().unwrap();
                let path = dir.path().join("Budget 2027.txt");
                std::fs::write(&path, b"fake budget\n").unwrap();
                let file = ops::import_file(&scene.store, &path).unwrap();
                ops::attach_file(
                    &scene.store,
                    &scene.id,
                    &file,
                    None,
                    expect(&scene),
                    "fixture",
                )
                .unwrap();
            }
            other => panic!("{other}"),
        }
    }
    let id = scene.id;
    drive(
        &mut scene.state,
        &scene.store,
        [
            Msg::Reloaded(Box::new(noted_tui::app::snapshot(&scene.store).unwrap())),
            Msg::Resize {
                width: size.0,
                height: size.1,
            },
            Msg::OpenItem(id),
        ],
    );
    keys(&mut scene, script);
    scene
}

fn key_event(c: char) -> KeyEvent {
    KeyEvent::new(
        match c {
            '\u{8}' => KeyCode::Backspace,
            '\n' => KeyCode::Enter,
            '\t' => KeyCode::Tab,
            '\x1b' => KeyCode::Esc,
            _ => KeyCode::Char(c),
        },
        KeyModifiers::NONE,
    )
}

fn keys(scene: &mut Scene, script: &str) -> Vec<Effect> {
    drive(
        &mut scene.state,
        &scene.store,
        script.chars().map(|c| Msg::Key(key_event(c))),
    )
}

/// The keys without carrying out the effects, so that the requests can be read.
fn press(scene: &mut Scene, script: &str) -> Vec<Effect> {
    let mut last = vec![];
    for c in script.chars() {
        last = update(&mut scene.state, Msg::Key(key_event(c)));
    }
    last
}

fn text(scene: &Scene) -> String {
    render_to_string(&scene.state, 160, 60)
}

fn message(scene: &Scene) -> (bool, String) {
    let m = scene.state.shared.message.as_ref().unwrap();
    (m.error, m.text.clone())
}

fn documents(store: &Store) -> std::collections::BTreeMap<DocPath, Hash> {
    store.list().unwrap().into_iter().collect()
}

fn offered(scene: &Scene, action: Action) -> bool {
    views::item::offers(&scene.state, action)
}

fn op_request(effects: &[Effect]) -> OpRequest {
    let [Effect::Op { request, .. }] = effects else {
        panic!("{effects:?}")
    };
    (**request).clone()
}

/// Moves the cursor to the first line of the row that shows `needle`.
fn select(scene: &mut Scene, needle: &str) {
    for _ in 0..12 {
        let frame = text(scene);
        if frame.lines().any(|l| l.contains('›') && l.contains(needle)) {
            return;
        }
        keys(scene, "j");
    }
    panic!("{needle} is not reachable\n{}", text(scene));
}

fn line_after<'a>(frame: &'a str, needle: &str, n: usize) -> &'a str {
    let lines: Vec<_> = frame.lines().collect();
    let at = lines.iter().position(|l| l.contains(needle)).unwrap();
    lines[at + n]
}

#[test]
fn rows_show_the_pin_and_the_clone_line_from_the_snapshot_without_git() {
    let scene = scene(&["full", "bare", "pinned", "cloned"], (160, 60), "\t\t\t");
    let frame = text(&scene);
    // With a pin and a clone directory.
    assert!(frame.contains("repo  noted source"), "{frame}");
    assert!(
        line_after(&frame, "repo  noted source", 1).contains(&format!("{FULL}#main")),
        "{frame}"
    );
    assert!(
        line_after(&frame, "repo  noted source", 2).contains("pin 4f0b6a5 · clone on this device"),
        "{frame}"
    );
    // Neither: the title is the host, there is no `#` and no pin.
    assert!(frame.contains("repo  example.org"), "{frame}");
    let address = line_after(&frame, "repo  example.org", 1);
    assert!(
        address.contains("git@example.org:team/other.git"),
        "{frame}"
    );
    assert!(!address.contains('#'), "{frame}");
    let clone = line_after(&frame, "repo  example.org", 2);
    assert!(
        clone.contains("no clone on this device · c clones it"),
        "{frame}"
    );
    assert!(!clone.contains("pin"), "{frame}");
    // A pin and no clone.
    let clone = line_after(&frame, "repo  pinned", 2);
    assert!(
        clone.contains("pin 4f0b6a5 · no clone on this device · c clones it"),
        "{frame}"
    );
    // A clone and no pin.
    let clone = line_after(&frame, "repo  cloned", 2);
    assert!(
        clone.contains("clone on this device") && !clone.contains("no clone"),
        "{frame}"
    );
    assert!(!clone.contains("pin"), "{frame}");
}

#[test]
fn the_clone_line_comes_from_the_snapshot_and_not_from_drawing() {
    let mut scene = scene(&["bare"], (160, 60), "\t\t\t");
    let rid = resources_of(&scene)
        .into_iter()
        .find(|r| r.repository().is_some())
        .unwrap()
        .id;
    assert!(text(&scene).contains("no clone on this device"));
    clone_dir(&scene, &rid);
    // The directory is there, but nothing read it again: drawing and `update` do not read it.
    assert!(text(&scene).contains("no clone on this device"));
    assert!(
        !scene
            .state
            .shared
            .clone_dirs
            .contains(&clone_dir_name(&scene.id, &rid).unwrap())
    );
    drive(
        &mut scene.state,
        &scene.store,
        [Msg::Reloaded(Box::new(
            noted_tui::app::snapshot(&scene.store).unwrap(),
        ))],
    );
    let frame = text(&scene);
    assert!(
        frame.contains("clone on this device") && !frame.contains("no clone"),
        "{frame}"
    );
}

#[test]
fn the_empty_panel_names_the_three_keys() {
    let (mut state, store, _dir) = common::fixture("store-basic");
    let note = state.shared.index.resolve("01M6DPMPN2").unwrap();
    drive(
        &mut state,
        &store,
        [
            Msg::Resize {
                width: 160,
                height: 45,
            },
            Msg::OpenItem(note),
        ],
    );
    let frame = render_to_string(&state, 160, 45);
    // The line wraps inside the panel: join the panel's lines before comparing.
    let mut panel = frame
        .lines()
        .skip_while(|l| !l.contains("Resources 0"))
        .skip(1)
        .take_while(|l| !l.contains('╰'))
        .filter_map(|l| l.rsplit('│').nth(1).map(str::trim));
    let joined = panel.by_ref().collect::<Vec<_>>().join(" ");
    assert_eq!(
        joined, "No resources. a adds a link, g a repository, f attaches a file.",
        "{frame}"
    );
}

#[test]
fn x_and_o_are_not_offered_on_a_repository_and_do_nothing() {
    let mut scene = scene(&["full", "bare", "bad"], (160, 60), "\t\t\t");
    for name in ["noted source", "example.org", "odd one"] {
        select(&mut scene, name);
        for action in [Action::Archive, Action::OpenLink, Action::OpenFile] {
            assert!(!offered(&scene, action), "{name}: {action:?}");
        }
        assert!(
            !available(&scene.state).iter().any(|b| matches!(
                b.action,
                Action::Archive | Action::OpenLink | Action::OpenFile
            )),
            "{name}"
        );
        let before = (text(&scene), documents(&scene.store));
        for key in ["x", "o", "O", "\n"] {
            let effects = press(&mut scene, key);
            assert!(effects.is_empty(), "{name}: {key}: {effects:?}");
        }
        assert_eq!((text(&scene), documents(&scene.store)), before, "{name}");
    }
}

#[test]
fn a_repository_is_no_link_of_the_items_view() {
    let (mut state, store, dir) = common::fixture("store-v12");
    let note = state.shared.index.resolve("01M8RQKRF8").unwrap();
    let hash = ops::load_item(&store, &note).unwrap().1;
    ops::add_repository(
        &store,
        &note,
        NewRepository {
            input: RepoInput::parse(FULL).unwrap(),
            title: Some("noted source".into()),
            note: None,
        },
        Expect::Hash(hash),
        "fixture",
    )
    .unwrap();
    let _keep = dir;
    drive(
        &mut state,
        &store,
        [
            Msg::Reloaded(Box::new(noted_tui::app::snapshot(&store).unwrap())),
            Msg::Resize {
                width: 160,
                height: 45,
            },
            Msg::Go(ViewId::Items),
        ],
    );
    // `o` on every row, the note's included: no link is offered, so nothing opens and no
    // choice is asked.
    let mut opened = vec![];
    for _ in 0..30 {
        opened.extend(drive(&mut state, &store, [Msg::Key(key_event('o'))]));
        assert!(
            state.prompt.is_none(),
            "{}",
            render_to_string(&state, 160, 45)
        );
        drive(&mut state, &store, [Msg::Key(key_event('j'))]);
    }
    assert!(
        opened.iter().all(|e| !matches!(e, Effect::OpenUrl(_))),
        "{opened:?}"
    );
}

#[test]
fn g_asks_for_the_address_then_the_title_and_sends_the_hash_as_drawn() {
    let mut scene = scene(&[], (160, 60), "\t\t\t");
    let drawn = hash_of(&scene);
    keys(&mut scene, "g");
    let frame = text(&scene);
    assert!(frame.contains("repository address"), "{frame}");
    assert!(
        frame.contains("no password or token in the address"),
        "{frame}"
    );
    keys(&mut scene, "https://example.org/team/new.git#v1\n");
    let frame = text(&scene);
    assert!(frame.contains("repository title"), "{frame}");
    // An external write after the prompts were drawn does not change what the request carries.
    let effects = press(&mut scene, "New one\n");
    assert_eq!(
        op_request(&effects),
        OpRequest::AddRepository {
            id: scene.id,
            input: RepoInput {
                address: "https://example.org/team/new.git".into(),
                git_ref: Some("v1".into()),
            },
            title: Some("New one".into()),
            expect: Expect::Hash(drawn),
        }
    );
    let reply = perform(&scene.store, "fixture", &effects[0]).unwrap();
    let Msg::OpDone(done) = &reply else {
        panic!("{reply:?}")
    };
    let ok: &OpOk = done.result.as_ref().unwrap();
    let rid = ok.resource.clone().unwrap();
    let stored = titled(&scene, "New one");
    assert_eq!(stored.id, rid);
    assert_eq!(
        stored.git.as_deref(),
        Some("https://example.org/team/new.git")
    );
    assert_eq!(stored.git_ref.as_deref(), Some("v1"));
    update(&mut scene.state, reply);
    assert_eq!(message(&scene), (false, "repository added".into()));
}

#[test]
fn a_title_may_be_empty_and_an_http_address_ends_the_message_with_the_notice() {
    let mut scene = scene(&[], (160, 60), "\t\t\t");
    keys(&mut scene, "ghttp://example.org/team/plain.git\n\n");
    let stored = resources_of(&scene)
        .into_iter()
        .find(|r| r.git.is_some())
        .unwrap();
    assert_eq!(stored.title, None);
    assert_eq!(
        stored.git.as_deref(),
        Some("http://example.org/team/plain.git")
    );
    let (error, said) = message(&scene);
    assert!(!error);
    assert!(said.starts_with("repository added; "), "{said}");
    assert!(said.ends_with(HTTP_NOTICE), "{said}");
    // The new row is selected once the item is read again.
    let frame = text(&scene);
    assert!(
        frame
            .lines()
            .any(|l| l.contains('›') && l.contains("repo  example.org")),
        "{frame}"
    );
    // `r` too: a new address that uses http ends the message with the notice.
    keys(&mut scene, "rhttps://example.org/team/plain.git\n\n");
    let before = message(&scene);
    assert!(!before.1.contains("http, which"), "{before:?}");
    let mut scene = scene_with_one();
    keys(&mut scene, "r");
    keys(
        &mut scene,
        &format!(
            "{}http://example.org/team/other.git\n\n",
            "\u{8}".repeat(FULL.len() + 5)
        ),
    );
    let (error, said) = message(&scene);
    assert!(!error && said.starts_with("repository changed; "), "{said}");
    assert!(said.ends_with(HTTP_NOTICE), "{said}");
}

fn scene_with_one() -> Scene {
    scene(&["full"], (160, 60), "\t\t\tj")
}

#[test]
fn r_prefills_the_address_with_the_branch_and_sends_only_what_changed() {
    let mut scene = scene_with_one();
    let drawn = hash_of(&scene);
    keys(&mut scene, "r");
    let frame = text(&scene);
    assert!(frame.contains("repository address"), "{frame}");
    assert!(frame.contains(&format!("› {FULL}#main")), "{frame}");
    // The branch changes, the address and the title stay.
    keys(&mut scene, "\u{8}\u{8}\u{8}\u{8}v2\n");
    let frame = text(&scene);
    assert!(frame.contains("› noted source"), "{frame}");
    let effects = press(&mut scene, "\n");
    let id = scene.id;
    let rid = titled(&scene, "noted source").id;
    assert_eq!(
        op_request(&effects),
        OpRequest::EditRepository {
            id,
            resource: rid.clone(),
            patch: ops::RepositoryPatch {
                git_ref: Some(Some("v2".into())),
                ..Default::default()
            },
            expect: Expect::Hash(drawn),
        }
    );
    let reply = perform(&scene.store, "fixture", &effects[0]).unwrap();
    update(&mut scene.state, reply);
    let stored = titled(&scene, "noted source");
    assert_eq!(stored.git_ref.as_deref(), Some("v2"));
    assert_eq!(stored.git_pin, None, "a moved branch drops the pin");
    assert_eq!(
        message(&scene),
        (
            false,
            "repository changed; the pin was dropped; noted repo update pins again".into()
        )
    );
}

#[test]
fn r_with_nothing_changed_writes_nothing() {
    let mut scene = scene_with_one();
    let before = documents(&scene.store);
    let effects = press(&mut scene, "r\n\n");
    assert!(effects.is_empty(), "{effects:?}");
    assert_eq!(message(&scene), (false, "nothing changed".into()));
    assert_eq!(documents(&scene.store), before);
}

#[test]
fn a_bad_stored_address_is_text_offers_only_r_e_d_and_is_written_back_byte_for_byte() {
    let mut scene = scene(&["bad"], (160, 60), "\t\t\t");
    select(&mut scene, "odd one");
    let frame = text(&scene);
    assert!(
        frame.contains("this address fails its check: file:///etc/pass[31mwd"),
        "{frame}"
    );
    assert!(
        !frame.contains('\u{1b}') && !frame.contains('\u{7}'),
        "{frame:?}"
    );
    assert!(!frame.contains("c clones it"), "{frame}");
    for action in [Action::Rename, Action::Edit, Action::Delete] {
        assert!(offered(&scene, action), "{action:?}");
    }
    for action in [
        Action::OpenLink,
        Action::OpenFile,
        Action::Archive,
        Action::CopyPath,
        Action::CopyLink,
        Action::SetStatus,
        Action::CancelReopen,
    ] {
        assert!(!offered(&scene, action), "{action:?}");
    }
    // `c`, `u` and `s` say why nothing happens and write nothing.
    for key in ["c", "s", "u"] {
        let before = documents(&scene.store);
        let effects = press(&mut scene, key);
        assert!(effects.is_empty(), "{key}: {effects:?}");
        assert!(scene.state.prompt.is_none(), "{key}");
        assert_eq!(
            message(&scene),
            (
                false,
                "this address fails its check, so git is not run; r edits the address".into()
            ),
            "{key}"
        );
        assert_eq!(documents(&scene.store), before, "{key}");
    }
    for key in ["o", "O", "x", "p", "y"] {
        let before = (text(&scene), documents(&scene.store));
        let effects = press(&mut scene, key);
        assert!(effects.is_empty(), "{key}: {effects:?}");
        assert_eq!((text(&scene), documents(&scene.store)), before, "{key}");
    }
    // Only the title changes: the stored address stays as it is, byte for byte.
    let stored = resources_of(&scene)
        .into_iter()
        .find(|r| r.git.is_some())
        .unwrap();
    assert_eq!(stored.git.as_deref(), Some(BAD));
    let effects = press(
        &mut scene,
        &format!("r\n{}fixed title\n", "\u{8}".repeat("odd one".len())),
    );
    let OpRequest::EditRepository { patch, .. } = op_request(&effects) else {
        panic!("{effects:?}")
    };
    assert_eq!(
        patch,
        ops::RepositoryPatch {
            title: Some(Some("fixed title".into())),
            ..Default::default()
        }
    );
    let reply = perform(&scene.store, "fixture", &effects[0]).unwrap();
    update(&mut scene.state, reply);
    let after = resources_of(&scene)
        .into_iter()
        .find(|r| r.git.is_some())
        .unwrap();
    assert_eq!(after.git.as_deref(), Some(BAD));
    assert_eq!(after.title.as_deref(), Some("fixed title"));
}

#[test]
fn p_and_y_copy_the_clone_path_and_the_clone_command() {
    let mut scene = scene(&["full", "bare"], (160, 60), "\t\t\t");
    let id = scene.id;
    select(&mut scene, "noted source");
    let full = titled(&scene, "noted source");
    let expected_path = std::path::absolute(
        scene
            .store
            .state_dir()
            .join("repos")
            .join(clone_dir_name(&id, &full.id).unwrap()),
    )
    .unwrap();
    assert_eq!(
        press(&mut scene, "p"),
        [Effect::Copy(expected_path.display().to_string())]
    );
    let command = full
        .repository()
        .unwrap()
        .clone_command(&id, &full.id)
        .unwrap();
    assert!(command.starts_with("noted repo clone "), "{command}");
    assert_eq!(press(&mut scene, "y"), [Effect::Copy(command)]);
    // Without a clone `p` is not offered and does nothing; `y` still copies the command.
    select(&mut scene, "example.org");
    assert!(!offered(&scene, Action::CopyPath));
    assert!(press(&mut scene, "p").is_empty());
    assert!(offered(&scene, Action::CopyLink));
    assert!(
        matches!(&press(&mut scene, "y")[..], [Effect::Copy(c)] if c.starts_with("noted repo clone "))
    );
}

#[test]
fn y_on_a_link_still_copies_the_noted_link() {
    let mut scene = scene(&["full"], (160, 60), "\t\t\t");
    assert!(!offered(&scene, Action::CopyPath));
    let id = scene.id;
    assert_eq!(
        press(&mut scene, "y"),
        [Effect::Copy(format!("noted:{id}"))]
    );
}

#[test]
fn e_edits_the_note_and_d_asks_first_and_says_a_clone_stays() {
    let mut scene = scene(&["full"], (160, 60), "\t\t\tj");
    let drawn = hash_of(&scene);
    let id = scene.id;
    let rid = titled(&scene, "noted source").id;
    let effects = views::item::handle(&mut scene.state, &Msg::Key(key_event('e'))).unwrap();
    assert!(
        matches!(&effects[..], [Effect::Msg(m)] if matches!(&**m, Msg::OpenText { target, hash }
            if **target == (TextTarget::ResourceNote { id, resource: rid.clone() }) && *hash == drawn)),
        "{effects:?}"
    );
    press(&mut scene, "d");
    let frame = text(&scene);
    assert!(
        frame.contains("remove repository noted source? A clone on a device stays there."),
        "{frame}"
    );
    let effects = press(&mut scene, "y");
    assert_eq!(
        op_request(&effects),
        OpRequest::RemoveResource {
            id,
            resource: rid,
            expect: Expect::Hash(drawn),
        }
    );
}

#[test]
fn a_refusal_keeps_the_prompt_and_the_typed_text() {
    let mut scene = scene(&[], (160, 60), "\t\t\t");
    let before = documents(&scene.store);
    // An address that fails its check: the prompt asks again with what was typed.
    keys(&mut scene, "gftp://example.org/team/x.git\n");
    let (error, said) = message(&scene);
    assert!(error, "{said}");
    let frame = text(&scene);
    assert!(frame.contains("repository address"), "{frame}");
    assert!(frame.contains("› ftp://example.org/team/x.git"), "{frame}");
    // An empty address is not sent either.
    keys(
        &mut scene,
        &format!("{}\n", "\u{8}".repeat("ftp://example.org/team/x.git".len())),
    );
    assert_eq!(
        message(&scene),
        (true, "type the address of the repository".into())
    );
    assert!(text(&scene).contains("repository address"));
    assert_eq!(documents(&scene.store), before);
}

#[test]
fn a_stale_hash_reloads_says_changed_meanwhile_and_keeps_the_typed_text() {
    let mut scene = scene(&[], (160, 60), "\t\t\t");
    press(&mut scene, "ghttps://example.org/team/late.git\n");
    let effects = press(&mut scene, "Late one\n");
    let request = op_request(&effects);
    assert!(
        matches!(&request, OpRequest::AddRepository { expect: Expect::Hash(h), .. } if *h == hash_of(&scene))
    );
    // Another writer changes the item first.
    ops::add_resource(
        &scene.store,
        &scene.id,
        ops::NewResource {
            url: "https://example.org/meanwhile".into(),
            ..Default::default()
        },
        expect(&scene),
        "phone",
    )
    .unwrap();
    let before = documents(&scene.store);
    let reply = perform(&scene.store, "fixture", &effects[0]).unwrap();
    assert!(matches!(&reply, Msg::OpDone(done) if done.result.as_ref().is_err_and(|e| e.stale)));
    let follow = update(&mut scene.state, reply);
    assert!(follow.contains(&Effect::Reload), "{follow:?}");
    assert_eq!(
        message(&scene),
        (true, "changed meanwhile; the item is reloaded".into())
    );
    assert_eq!(documents(&scene.store), before);
    let frame = text(&scene);
    assert!(frame.contains("repository address"), "{frame}");
    assert!(
        frame.contains("› https://example.org/team/late.git"),
        "{frame}"
    );
    keys(&mut scene, "\n");
    assert!(text(&scene).contains("› Late one"), "{}", text(&scene));
}

#[test]
fn perform_carries_out_the_two_requests_with_the_hash_they_carry() {
    let scene = scene(&["full"], (160, 60), "");
    let id = scene.id;
    let owner = ViewId::Item;
    let drawn = hash_of(&scene);
    let add = Effect::Op {
        owner,
        request: Box::new(OpRequest::AddRepository {
            id,
            input: RepoInput::parse("https://example.org/team/third.git#dev").unwrap(),
            title: Some("third".into()),
            expect: Expect::Hash(drawn),
        }),
    };
    let reply = perform(&scene.store, "fixture", &add).unwrap();
    let Msg::OpDone(done) = &reply else {
        panic!("{reply:?}")
    };
    let ok = done.result.as_ref().unwrap();
    assert!(ok.resource.is_some() && ok.changes.len() == 1);
    // The same hash again is stale now, and nothing is written.
    let after_add = documents(&scene.store);
    let again = perform(&scene.store, "fixture", &add).unwrap();
    assert!(matches!(&again, Msg::OpDone(d) if d.result.as_ref().is_err_and(|e| e.stale)));
    assert_eq!(documents(&scene.store), after_add);

    let rid = titled(&scene, "third").id;
    let edit = |patch, expect| Effect::Op {
        owner,
        request: Box::new(OpRequest::EditRepository {
            id,
            resource: rid.clone(),
            patch,
            expect,
        }),
    };
    // A patch that repeats the stored values writes nothing and says so by an empty change list.
    let same = ops::RepositoryPatch {
        address: Some("https://example.org/team/third.git".into()),
        title: Some(Some("third".into())),
        ..Default::default()
    };
    let reply = perform(&scene.store, "fixture", &edit(same, expect(&scene))).unwrap();
    let Msg::OpDone(done) = &reply else {
        panic!("{reply:?}")
    };
    assert!(done.result.as_ref().unwrap().changes.is_empty());
    assert_eq!(documents(&scene.store), after_add);
    let patch = ops::RepositoryPatch {
        title: Some(Some("third, renamed".into())),
        ..Default::default()
    };
    let reply = perform(
        &scene.store,
        "fixture",
        &edit(patch.clone(), expect(&scene)),
    )
    .unwrap();
    let Msg::OpDone(done) = &reply else {
        panic!("{reply:?}")
    };
    assert_eq!(done.result.as_ref().unwrap().changes.len(), 1);
    assert_eq!(titled(&scene, "third, renamed").id, rid);
    let stale = perform(&scene.store, "fixture", &edit(patch, Expect::Hash(drawn))).unwrap();
    assert!(matches!(&stale, Msg::OpDone(d) if d.result.as_ref().is_err_and(|e| e.stale)));
}

#[test]
fn the_g_key_goes_to_the_first_row_outside_the_resources_panel() {
    let mut scene = scene(&["full"], (160, 60), "j");
    let before = text(&scene);
    keys(&mut scene, "g");
    assert!(!text(&scene).contains("repository address"));
    assert_ne!(text(&scene), before, "the cursor moved to the first row");
    keys(&mut scene, "\t\t\t");
    keys(&mut scene, "g");
    assert!(text(&scene).contains("repository address"));
}

#[test]
fn every_row_and_key_is_reachable_at_80x24_and_40x12() {
    for size in [(80, 24), (40, 12)] {
        let mut walk = scene(&["full", "bare", "bad"], size, "");
        let mut reached = std::collections::BTreeSet::new();
        for _ in 0..40 {
            let frame = render_to_string(&walk.state, size.0, size.1);
            assert!(
                frame
                    .lines()
                    .all(|l| unicode_width::UnicodeWidthStr::width(l) <= usize::from(size.0)),
                "{size:?}\n{frame}"
            );
            if let Some(row) = frame
                .lines()
                .find(|l| l.contains('›') && l.contains("repo"))
            {
                let offers: Vec<_> = [
                    Action::Rename,
                    Action::Edit,
                    Action::Delete,
                    Action::CopyLink,
                ]
                .into_iter()
                .filter(|a| offered(&walk, *a))
                .collect();
                reached.insert((row.trim().to_owned(), format!("{offers:?}")));
            }
            update(&mut walk.state, Msg::Key(key_event('\t')));
            update(&mut walk.state, Msg::Key(key_event('j')));
        }
        assert!(
            !reached.is_empty(),
            "{size:?}: no repository row was reached"
        );
        // `g` opens its prompt from the Resources panel at this size too.
        let mut scene = scene(&["full"], size, "\t\t\t");
        keys(&mut scene, "g");
        let frame = render_to_string(&scene.state, size.0, size.1);
        assert!(
            frame.contains("repository") || frame.contains("address"),
            "{size:?}\n{frame}"
        );
    }
}

/// The Details panel says when the item changed, which is when the test wrote the resources.
fn stable(frame: &str) -> String {
    let mut out = String::new();
    for line in frame.lines() {
        match line.find("Changed  ") {
            Some(at) if line.len() >= at + 9 + 16 && line.is_char_boundary(at + 9 + 16) => {
                out.push_str(&line[..at + 9]);
                out.push_str("YYYY-MM-DD HH:MM");
                out.push_str(&line[at + 9 + 16..]);
            }
            _ => out.push_str(line),
        }
        out.push('\n');
    }
    out
}

const ALL: [&str; 5] = ["full", "bare", "pinned", "bad", "file"];

fn frames(name: &str, kinds: &[&str], script: &str, out: &mut String) {
    frames_after(name, kinds, script, &|_| {}, out);
}

/// `frames`, with `setup` run on the scene after the keys.
fn frames_after(
    name: &str,
    kinds: &[&str],
    script: &str,
    setup: &dyn Fn(&mut Scene),
    out: &mut String,
) {
    for (w, h) in [(160, 45), (120, 40)] {
        for mode in ["colour", "plain", "ascii"] {
            if mode != "colour" && (w, h) != (160, 45) {
                continue;
            }
            let mut scene = scene(kinds, (w, h), script);
            setup(&mut scene);
            scene.state.shared.theme.ascii = mode == "ascii";
            scene.state.shared.theme.no_color = mode == "plain";
            let frame = render_to_string(&scene.state, w, h);
            let styles = noted_tui::app::render_styled(&scene.state, w, h);
            let context = format!("{name} {w}x{h} {mode}");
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
                mode != "ascii" || !frame.contains(|c| "╭╮╯╰│─┬┴┼▶●◐○▰▱›…·".contains(c)),
                "{context}\n{frame}"
            );
            assert_eq!(frame.lines().count(), usize::from(h), "{context}");
            assert!(
                frame
                    .lines()
                    .all(|l| unicode_width::UnicodeWidthStr::width(l) <= usize::from(w)),
                "{context}\n{frame}"
            );
            out.push_str(&format!("{context}\n{}\n", stable(&frame)));
        }
    }
}

fn snapshot(name: &str, text: String) {
    insta::with_settings!({ prepend_module_to_snapshot => false }, {
        insta::assert_snapshot!(format!("item__{name}"), text);
    });
}

#[test]
fn item_repository_rows_frames() {
    let mut out = String::new();
    frames("rows, first row", &ALL, "\t\t\t", &mut out);
    frames("rows, a repository", &ALL, "\t\t\tj", &mut out);
    frames("rows, a bad address", &ALL, "\t\t\tjjjj", &mut out);
    snapshot("repository_rows", out);
}

#[test]
fn item_repository_prompt_frames() {
    let mut out = String::new();
    frames("add, address", &ALL, "\t\t\tg", &mut out);
    frames(
        "add, title",
        &ALL,
        "\t\t\tghttps://example.org/a/b.git#dev\n",
        &mut out,
    );
    frames("edit, address", &ALL, "\t\t\tjr", &mut out);
    frames("remove", &ALL, "\t\t\tjd", &mut out);
    frames(
        "edit, title, pin dropped",
        &ALL,
        "\t\t\tjr\u{8}\u{8}\u{8}\u{8}v2\n",
        &mut out,
    );
    snapshot("repository_prompts", out);
}

fn todo_state(scene: &Scene) -> noted_core::TodoState {
    ops::load_item(&scene.store, &scene.id)
        .unwrap()
        .0
        .todo
        .unwrap()
        .state
}

#[test]
fn c_on_a_repository_row_never_cancels_the_todo() {
    for vim in [false, true] {
        let mut scene = scene(&["full", "bare", "bad"], (160, 60), "\t\t\t");
        scene.state.shared.vim = vim;
        let before = documents(&scene.store);
        let state_before = todo_state(&scene);
        for (name, git) in [
            ("noted source", true),
            ("example.org", true),
            ("odd one", false),
        ] {
            select(&mut scene, name);
            scene.state.shared.message = None;
            assert_eq!(offered(&scene, Action::CancelReopen), git, "{name}");
            let effects = press(&mut scene, "c");
            if git {
                // The clone is a git job; nothing is written here, and no question is open.
                let [Effect::Git(request)] = &effects[..] else {
                    panic!("{name}: {effects:?}")
                };
                assert!(matches!(**request, GitRequest::Clone(..)), "{name}");
                assert!(scene.state.prompt.is_none(), "{name}");
                // The job is over before the next row's key.
                let id = scene.state.git_job().unwrap().id;
                update(
                    &mut scene.state,
                    Msg::GitDone(id, GitAnswer::new(Err(GitFailure::Stopped), None)),
                );
            } else {
                assert!(effects.is_empty(), "{name}: {effects:?}");
                assert!(scene.state.prompt.is_none(), "{name}");
                assert_eq!(
                    message(&scene),
                    (
                        false,
                        "this address fails its check, so git is not run; r edits the address"
                            .into()
                    ),
                    "{name}"
                );
            }
            assert!(!text(&scene).contains("cancel this todo"), "{name}");
            // A second `y` would answer a question that must not be open.
            let effects = press(&mut scene, "y");
            assert!(
                !effects.iter().any(|e| matches!(e, Effect::Op { .. })),
                "{name}"
            );
        }
        assert_eq!(documents(&scene.store), before, "vim {vim}");
        assert_eq!(todo_state(&scene), state_before, "vim {vim}");
    }
}

#[test]
fn c_on_a_link_a_file_and_a_stage_still_asks_to_cancel() {
    for vim in [false, true] {
        // The link and the file sit in the Resources panel, the stages above it.
        for (kinds, script, name) in [
            (&["full", "file"][..], "\t\t\t", "Sample account guide"),
            (&["full", "file"][..], "\t\t\t", "Budget 2027"),
            (&["full"][..], "", "Provision Slurm"),
        ] {
            let mut scene = scene(kinds, (160, 60), script);
            scene.state.shared.vim = vim;
            select(&mut scene, name);
            assert!(offered(&scene, Action::CancelReopen), "{name}");
            assert!(press(&mut scene, "c").is_empty(), "{name}");
            assert!(text(&scene).contains("cancel this todo"), "{name}");
            let effects = press(&mut scene, "y");
            let OpRequest::SetCancelled { cancelled, .. } = op_request(&effects) else {
                panic!("{name}: {effects:?}")
            };
            assert!(cancelled, "{name} vim {vim}");
        }
    }
}

#[test]
fn s_and_u_on_a_repository_row_write_nothing() {
    let mut scene = scene(&["full", "bad"], (160, 60), "\t\t\t");
    let before = documents(&scene.store);
    select(&mut scene, "noted source");
    // `s` is a local read through the git worker; the effect is a request, not a write.
    let effects = press(&mut scene, "s");
    let [Effect::Git(request)] = &effects[..] else {
        panic!("{effects:?}")
    };
    assert!(matches!(**request, GitRequest::Status(_)));
    let id = scene.state.git_job().unwrap().id;
    update(
        &mut scene.state,
        Msg::GitDone(id, GitAnswer::new(Err(GitFailure::Stopped), None)),
    );
    // `u` asks first, and the question is the only effect of the key.
    let effects = press(&mut scene, "u");
    assert!(effects.is_empty(), "{effects:?}");
    assert!(text(&scene).contains("fetch main and pin its tip?"));
    let effects = press(&mut scene, "n");
    assert!(effects.is_empty(), "{effects:?}");
    assert!(scene.state.prompt.is_none());
    assert!(scene.state.git_job().is_none());
    // On the bad row the keys only say why.
    select(&mut scene, "odd one");
    for key in ["s", "u"] {
        let effects = press(&mut scene, key);
        assert!(effects.is_empty(), "{key}: {effects:?}");
        assert!(scene.state.prompt.is_none(), "{key}");
    }
    assert_eq!(documents(&scene.store), before);
}

fn clean(frame: &str) -> bool {
    !frame.contains(HOSTILE_CHARS)
}

#[test]
fn a_hostile_title_reaches_no_row_question_message_or_editor_title() {
    let mut scene = scene(&["hostile"], (160, 60), "\t\t\t");
    select(&mut scene, "abcdefghij");
    let frame = text(&scene);
    assert!(clean(&frame), "row: {frame:?}");
    // The stored title keeps its characters: only the drawing is cleaned.
    let stored = resources_of(&scene)
        .into_iter()
        .find(|r| r.git.as_deref() == Some("https://example.org/team/hostile.git"))
        .unwrap();
    assert!(stored.title.as_deref().unwrap().contains('\u{202e}'));
    press(&mut scene, "d");
    let frame = text(&scene);
    assert!(frame.contains("remove repository abcdefghij?"), "{frame}");
    assert!(clean(&frame), "question: {frame:?}");
    press(&mut scene, "n");
    keys(&mut scene, "e");
    let frame = text(&scene);
    assert!(frame.contains("abcdefghij"), "{frame}");
    assert!(clean(&frame), "editor title: {frame:?}");
    let effects = keys(&mut scene, "\x1b");
    let _ = effects;
    let frame = text(&scene);
    assert!(clean(&frame), "after the editor: {frame:?}");
    // An edit of the address answers with a message that holds none of them either.
    keys(&mut scene, "r\n\n");
    if let Some(m) = &scene.state.shared.message {
        assert!(clean(&m.text), "message: {:?}", m.text);
    }
    assert!(clean(&text(&scene)));
}

#[test]
fn a_hostile_link_title_is_cleaned_in_the_editor_title_too() {
    let mut scene = scene(&["hostile-link"], (160, 60), "\t\t\t");
    select(&mut scene, "abcdefghij");
    let frame = text(&scene);
    assert!(clean(&frame), "row: {frame:?}");
    keys(&mut scene, "e");
    let frame = text(&scene);
    assert!(frame.contains("abcdefghij"), "{frame}");
    assert!(clean(&frame), "editor title: {frame:?}");
}

const PIN_DROPPED: &str = "the pin 4f0b6a5 will be dropped";
const PIN_WAS_DROPPED: &str =
    "repository changed; the pin was dropped; noted repo update pins again";

#[test]
fn a_changed_address_or_branch_says_the_pin_goes_before_and_after_the_save() {
    // The branch changes.
    let mut scene = scene_with_one();
    keys(&mut scene, "r\u{8}\u{8}\u{8}\u{8}v2\n");
    let frame = text(&scene);
    assert!(frame.contains("repository title (empty: none)"), "{frame}");
    assert!(frame.contains(PIN_DROPPED), "{frame}");
    // The sentence fits the narrowest drawn size too.
    let narrow = render_to_string(&scene.state, 80, 24);
    assert!(narrow.contains(PIN_DROPPED), "{narrow}");
    let effects = press(&mut scene, "\n");
    let reply = perform(&scene.store, "fixture", &effects[0]).unwrap();
    update(&mut scene.state, reply);
    assert_eq!(titled(&scene, "noted source").git_pin, None);
    assert_eq!(message(&scene), (false, PIN_WAS_DROPPED.to_owned()));
    // The reload that follows does not replace it.
    keys(&mut scene, "");
    assert_eq!(message(&scene), (false, PIN_WAS_DROPPED.to_owned()));

    // The address changes, to an `http` one: the notice ends the message.
    let mut scene = scene_with_one();
    let erase = "\u{8}".repeat(FULL.len() + "#main".len());
    keys(&mut scene, &format!("r{erase}http://example.org/a/b.git\n"));
    assert!(text(&scene).contains(PIN_DROPPED));
    let effects = press(&mut scene, "\n");
    let reply = perform(&scene.store, "fixture", &effects[0]).unwrap();
    update(&mut scene.state, reply);
    assert_eq!(
        message(&scene),
        (false, format!("{PIN_WAS_DROPPED}; {HTTP_NOTICE}"))
    );
}

#[test]
fn a_title_only_edit_of_a_pinned_repository_says_nothing_of_the_pin_and_keeps_it() {
    let mut scene = scene_with_one();
    let erase = "\u{8}".repeat("noted source".len());
    keys(&mut scene, &format!("r\n{erase}renamed"));
    let frame = text(&scene);
    assert!(frame.contains("repository title (empty: none)"), "{frame}");
    assert!(!frame.contains("will be dropped"), "{frame}");
    let effects = press(&mut scene, "\n");
    let reply = perform(&scene.store, "fixture", &effects[0]).unwrap();
    update(&mut scene.state, reply);
    let stored = titled(&scene, "renamed");
    assert_eq!(stored.git_pin.as_deref(), Some(PIN));
    assert_eq!(message(&scene), (false, "repository changed".to_owned()));
}

#[test]
fn an_address_change_without_a_pin_says_nothing_of_a_pin() {
    let mut scene = scene(&["bare"], (160, 60), "\t\t\tj");
    keys(&mut scene, "r2\n");
    let frame = text(&scene);
    assert!(frame.contains("repository title (empty: none)"), "{frame}");
    assert!(!frame.contains("will be dropped"), "{frame}");
    let effects = press(&mut scene, "\n");
    let reply = perform(&scene.store, "fixture", &effects[0]).unwrap();
    update(&mut scene.state, reply);
    assert_eq!(message(&scene), (false, "repository changed".to_owned()));
}

#[test]
fn an_answer_of_nothing_written_does_not_hide_the_next_reload_message() {
    // `r` never sends a patch that changes nothing, so the answer is made here, at the
    // handling of `OpDone`: the store has nothing to reload, and a later change must be told.
    let mut scene = scene_with_one();
    let rid = titled(&scene, "noted source").id;
    let request = OpRequest::EditRepository {
        id: scene.id,
        resource: rid,
        patch: ops::RepositoryPatch {
            title: Some(Some("same".into())),
            ..Default::default()
        },
        expect: Expect::Hash(hash_of(&scene)),
    };
    update(
        &mut scene.state,
        Msg::OpDone(Box::new(noted_tui::app::OpDone {
            owner: ViewId::Item,
            request,
            result: Ok(OpOk::default()),
        })),
    );
    assert_eq!(
        message(&scene),
        (
            false,
            "nothing written; the repository is unchanged".to_owned()
        )
    );
    add(
        &scene,
        "git@example.org:team/third.git",
        None,
        Some("third"),
    );
    scene.state.shared.message = None;
    drive(
        &mut scene.state,
        &scene.store,
        [Msg::Reloaded(Box::new(
            noted_tui::app::snapshot(&scene.store).unwrap(),
        ))],
    );
    assert_eq!(
        message(&scene),
        (false, "item changed; reloading".to_owned())
    );
}

// WP-177b: the keys c, u and s of a repository row, the git job in the state, and R1.

const SENTENCE_PIN: &str = "4f0b6a5";

fn job_id(scene: &Scene) -> u64 {
    scene.state.git_job().expect("a git job runs").id
}

fn git_request(effects: &[Effect]) -> GitRequest {
    let [Effect::Git(request)] = effects else {
        panic!("{effects:?}")
    };
    (**request).clone()
}

fn at_pin_state() -> CloneState {
    CloneState::AtPin {
        commit: PIN.into(),
        branch: Some("main".into()),
        flags: Default::default(),
    }
}

fn reload(scene: &mut Scene) -> Vec<Effect> {
    update(
        &mut scene.state,
        Msg::Reloaded(Box::new(noted_tui::app::snapshot(&scene.store).unwrap())),
    )
}

/// A reload and the loads it asks for, carried out.
fn reload_and_load(scene: &mut Scene) {
    for effect in reload(scene) {
        if matches!(effect, Effect::LoadItem(_)) {
            let reply = perform(&scene.store, "fixture", &effect).unwrap();
            update(&mut scene.state, reply);
        }
    }
}

#[test]
fn nothing_but_c_u_and_s_on_a_repository_row_makes_a_git_effect() {
    // R1 (TUI half): no timer, reload, view change, item open, sync result or paste runs git.
    let mut scene = scene(&["full", "bare", "bad"], (160, 60), "\t\t\t");
    select(&mut scene, "noted source");
    let id = scene.id;
    let mut effects = Vec::new();
    for msg in [
        Msg::Tick(jiff::Timestamp::UNIX_EPOCH),
        Msg::Tick(jiff::Timestamp::UNIX_EPOCH),
        Msg::Resize {
            width: 120,
            height: 40,
        },
        Msg::Paste("c".into()),
        Msg::Paste("u\ns\n".into()),
        Msg::SyncStarted,
        Msg::Go(ViewId::Items),
        Msg::Go(ViewId::Item),
        Msg::OpenItem(id),
    ] {
        effects.extend(update(&mut scene.state, msg));
        effects.extend(
            update(
                &mut scene.state,
                Msg::Reloaded(Box::new(noted_tui::app::snapshot(&scene.store).unwrap())),
            )
            .into_iter()
            .chain(update(&mut scene.state, Msg::Failed("fake".into()))),
        );
    }
    assert!(
        !effects.iter().any(|e| matches!(e, Effect::Git(_))),
        "{effects:?}"
    );
    assert!(scene.state.git_job().is_none());
    // The three keys on a good row are the only ways in.
    let mut scene = self::scene(&["full"], (160, 60), "\t\t\t");
    select(&mut scene, "noted source");
    for (key, kind) in [("c", GitKind::Clone), ("s", GitKind::Status)] {
        let request = git_request(&press(&mut scene, key));
        assert_eq!(request.kind(), kind);
        let id = job_id(&scene);
        update(
            &mut scene.state,
            Msg::GitDone(id, GitAnswer::new(Err(GitFailure::Stopped), None)),
        );
    }
    assert!(press(&mut scene, "u").is_empty());
    let request = git_request(&press(&mut scene, "y"));
    assert_eq!(request.kind(), GitKind::Update);
}

#[test]
fn every_request_carries_the_item_as_drawn() {
    let mut scene = scene(&["full"], (160, 60), "\t\t\t");
    select(&mut scene, "noted source");
    let GitRequest::Clone(target, options) = git_request(&press(&mut scene, "c")) else {
        panic!()
    };
    assert_eq!(
        (target.item, target.address.as_str(), target.hash),
        (scene.id, FULL, hash_of(&scene))
    );
    assert_eq!(
        (target.git_ref.as_deref(), target.pin.as_deref()),
        (Some("main"), Some(PIN))
    );
    assert_eq!(target.rid, titled(&scene, "noted source").id);
    assert_eq!(options.mode, noted_git::Mode::Batch);
    assert_eq!(scene.state.git_job().unwrap().kind, GitKind::Clone);
}

#[test]
fn a_second_press_while_a_job_runs_says_busy_and_esc_stops_it() {
    let mut scene = scene(&["full"], (160, 60), "\t\t\t");
    select(&mut scene, "noted source");
    git_request(&press(&mut scene, "c"));
    let id = job_id(&scene);
    assert_eq!(
        message(&scene),
        (false, "cloning example.org/team/noted_rs.git".to_owned())
    );
    for key in ["c", "s", "u"] {
        let effects = press(&mut scene, key);
        assert!(effects.is_empty(), "{key}: {effects:?}");
        assert!(scene.state.prompt.is_none(), "{key}");
        assert_eq!(
            message(&scene),
            (false, "git is busy (Esc stops it)".to_owned()),
            "{key}"
        );
    }
    // A prompt gets the first Esc.
    press(&mut scene, "r");
    assert!(scene.state.prompt.is_some());
    assert!(press(&mut scene, "\x1b").is_empty());
    assert!(scene.state.prompt.is_none());
    assert_eq!(press(&mut scene, "\x1b"), [Effect::CancelGit(id)]);
    assert_eq!(message(&scene).1, "stopping git");
    assert!(scene.state.git_job().unwrap().stopping);
    assert!(press(&mut scene, "\x1b").is_empty());
    // Late progress of a job that is stopping does not replace the sentence.
    update(
        &mut scene.state,
        Msg::GitProgress(id, "Receiving objects 90%".into()),
    );
    assert_eq!(message(&scene).1, "stopping git");
    let before = documents(&scene.store);
    let effects = update(
        &mut scene.state,
        Msg::GitDone(id, GitAnswer::new(Err(GitFailure::Stopped), None)),
    );
    assert!(effects.contains(&Effect::Reload), "{effects:?}");
    assert_eq!(
        message(&scene),
        (false, "stopped; nothing was kept".to_owned())
    );
    assert!(scene.state.git_job().is_none());
    assert_eq!(documents(&scene.store), before);
    // With no job, Esc does nothing here.
    assert!(press(&mut scene, "\x1b").is_empty());
}

#[test]
fn stop_git_is_a_command_while_a_job_runs_and_works_from_another_view() {
    let mut scene = scene(&["full"], (160, 60), "\t\t\t");
    select(&mut scene, "noted source");
    assert!(
        !available(&scene.state)
            .iter()
            .any(|b| b.action == Action::StopGit)
    );
    git_request(&press(&mut scene, "c"));
    let id = job_id(&scene);
    assert!(
        available(&scene.state)
            .iter()
            .any(|b| b.action == Action::StopGit)
    );
    update(&mut scene.state, Msg::Go(ViewId::Items));
    assert_eq!(scene.state.view, ViewId::Items);
    assert_eq!(press(&mut scene, "X"), [Effect::CancelGit(id)]);
}

#[test]
fn what_git_prints_is_cleaned_before_it_reaches_the_status_line() {
    let mut scene = scene(&["full"], (160, 60), "\t\t\t");
    select(&mut scene, "noted source");
    git_request(&press(&mut scene, "c"));
    let id = job_id(&scene);
    update(
        &mut scene.state,
        Msg::GitProgress(id, "Receiving\u{1b}[2J objects\u{202e} 41%".into()),
    );
    let (_, line) = message(&scene);
    assert!(
        !line.contains('\u{1b}') && !line.contains('\u{202e}'),
        "{line:?}"
    );
    assert!(
        line.starts_with("cloning example.org/team/noted_rs.git: Receiving"),
        "{line:?}"
    );
    assert!(!text(&scene).contains('\u{1b}'));
    // The same for a failure that carries what git said, and for a progress line of another job.
    update(&mut scene.state, Msg::GitProgress(id + 1, "other".into()));
    assert!(!message(&scene).1.contains("other"));
    let failure = GitFailure::Git("fatal: \u{1b}[31mbad\u{202e} thing".into());
    update(
        &mut scene.state,
        Msg::GitDone(id, GitAnswer::new(Err(failure), None)),
    );
    let (error, line) = message(&scene);
    assert!(error);
    assert!(
        !line.contains('\u{1b}') && !line.contains('\u{202e}'),
        "{line:?}"
    );
}

#[test]
fn a_progress_line_does_not_hide_an_error_but_the_answer_still_shows() {
    let mut scene = scene(&["full"], (160, 60), "\t\t\t");
    select(&mut scene, "noted source");
    git_request(&press(&mut scene, "c"));
    let id = job_id(&scene);
    update(
        &mut scene.state,
        Msg::GitProgress(id, "Receiving objects 10%".into()),
    );
    assert!(message(&scene).1.contains("Receiving objects 10%"));
    update(&mut scene.state, Msg::Failed("could not save".into()));
    update(
        &mut scene.state,
        Msg::GitProgress(id, "Receiving objects 50%".into()),
    );
    assert_eq!(message(&scene), (true, "could not save".to_owned()));
    let report = GitReport::Cloned(CloneOutcome::Cloned {
        commit: PIN.into(),
        pinned: false,
    });
    update(
        &mut scene.state,
        Msg::GitDone(id, GitAnswer::new(Ok(report), Some(at_pin_state()))),
    );
    assert_eq!(
        message(&scene),
        (false, format!("cloned at {SENTENCE_PIN} (main)"))
    );
}

#[test]
fn a_finished_job_says_what_it_did_and_asks_for_the_reload_that_shows_the_clone() {
    let mut scene = scene(&["full"], (160, 60), "\t\t\t");
    select(&mut scene, "noted source");
    git_request(&press(&mut scene, "c"));
    let id = job_id(&scene);
    let report = GitReport::Cloned(CloneOutcome::Cloned {
        commit: PIN.into(),
        pinned: false,
    });
    let effects = update(
        &mut scene.state,
        Msg::GitDone(id, GitAnswer::new(Ok(report), Some(at_pin_state()))),
    );
    // A clone that wrote no pin still asks for a reload: `clone_dirs` is read there.
    assert_eq!(effects, [Effect::Reload]);
    assert_eq!(
        message(&scene),
        (false, format!("cloned at {SENTENCE_PIN} (main)"))
    );
    let frame = text(&scene);
    assert!(
        frame.contains(&format!(
            "at the pin {SENTENCE_PIN} (main) (checked just now)"
        )),
        "{frame}"
    );
    // The reload that the job asked for does not wipe the line; the next one does.
    reload(&mut scene);
    assert!(text(&scene).contains("(checked just now)"));
    reload(&mut scene);
    assert!(!text(&scene).contains("(checked just now)"));
}

#[test]
fn c_s_and_u_carry_the_hash_as_drawn_not_the_one_that_the_index_holds_now() {
    // The index can be newer than the drawn item; each request names the revision that was shown.
    let mut scene = scene(&["full"], (160, 60), "\t\t\t");
    select(&mut scene, "noted source");
    let drawn = scene.state.shared.index.get(&scene.id).unwrap().hash;
    let asked_u = press(&mut scene, "u");
    assert!(asked_u.is_empty(), "u asks first: {asked_u:?}");
    add(
        &scene,
        "git@example.org:team/third.git",
        None,
        Some("third"),
    );
    scene.state.shared.index = noted_tui::app::snapshot(&scene.store).unwrap().index;
    let newer = scene.state.shared.index.get(&scene.id).unwrap().hash;
    assert_ne!(newer, drawn, "the index moved on");
    for (keys, kind) in [
        ("y", GitKind::Update),
        ("c", GitKind::Clone),
        ("s", GitKind::Status),
    ] {
        let request = git_request(&press(&mut scene, keys));
        assert_eq!(request.kind(), kind);
        assert_eq!(request.target().hash, drawn, "{keys}");
        let id = job_id(&scene);
        update(
            &mut scene.state,
            Msg::GitDone(id, GitAnswer::new(Err(GitFailure::Stopped), None)),
        );
    }
}

#[test]
fn the_worker_reads_the_clone_again_after_a_job_that_worked_and_the_line_shows_it() {
    // The answer comes from the real worker with a scripted runner, not from a hand-built one.
    let mut scene = scene(&["full"], (160, 60), "\t\t\t");
    select(&mut scene, "noted source");
    let request = git_request(&press(&mut scene, "c"));
    let id = job_id(&scene);
    let name = clone_dir_name(&scene.id, &request.target().rid).unwrap();
    let dir = scene.store.state_dir().join("repos").join(name);
    std::fs::create_dir_all(dir.join(".git")).unwrap();
    std::fs::write(dir.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    std::fs::write(dir.join("mine.txt"), "my own file\n").unwrap();
    let head = format!("# branch.oid {PIN}\0# branch.head main\0");
    let reads = |kinds: bool| {
        let mut steps = vec![
            (CallKind::Origin, FakeAnswer::ok(&format!("{FULL}\0"))),
            (CallKind::State, FakeAnswer::ok(&head)),
            (CallKind::HasCommit, FakeAnswer::ok(&format!("{PIN}\n"))),
            (CallKind::Shallow, FakeAnswer::ok("false\n")),
        ];
        if kinds {
            steps.insert(
                0,
                (CallKind::Version, FakeAnswer::ok("git version 2.45.0\n")),
            );
        }
        steps
    };
    // The clone action finds the clone at its pin; the worker then reads the state once more.
    let fake = Arc::new(FakeGit::with_answers(
        reads(true)
            .into_iter()
            .chain(reads(false))
            .map(|(kind, answer)| answer.expecting(kind)),
    ));
    let (tx, rx) = std::sync::mpsc::channel();
    let worker = GitWorker::spawn(scene.store.clone(), fake.clone(), tx);
    worker.submit(id, request);
    let answer = loop {
        match rx.recv_timeout(std::time::Duration::from_secs(20)).unwrap() {
            Msg::GitDone(got, answer) => {
                assert_eq!(got, id);
                break answer;
            }
            Msg::GitProgress(..) => (),
            other => panic!("{other:?}"),
        }
    };
    assert!(
        matches!(
            answer.result(),
            Ok(GitReport::Cloned(CloneOutcome::AlreadyAtPin))
        ),
        "{answer:?}"
    );
    assert_eq!(
        fake.unused(),
        0,
        "the second reading was made: {:?}",
        fake.kinds()
    );
    assert!(answer.state().is_some(), "{answer:?}");
    update(&mut scene.state, Msg::GitDone(id, answer));
    let frame = text(&scene);
    assert!(
        frame.contains(&format!(
            "at the pin {SENTENCE_PIN} (main) (checked just now)"
        )),
        "{frame}"
    );
}

#[test]
fn a_stale_answer_after_the_item_was_left_keeps_nothing_over_the_next_reload() {
    let mut scene = scene(&["full"], (160, 60), "\t\t\t");
    select(&mut scene, "noted source");
    press(&mut scene, "u");
    git_request(&press(&mut scene, "y"));
    let id = job_id(&scene);
    // The person goes to another item while the job runs.
    let other = scene.state.shared.index.resolve("01M8RQKTDR").unwrap();
    drive(&mut scene.state, &scene.store, [Msg::OpenItem(other)]);
    update(
        &mut scene.state,
        Msg::GitDone(id, GitAnswer::new(Err(GitFailure::Stale), None)),
    );
    assert!(message(&scene).0, "the stale answer is shown");
    // A later change of the item on screen shows its own message, not the sentence of the job.
    scene.state.shared.message = None;
    let seen = ops::load_item(&scene.store, &other).unwrap().1;
    ops::add_repository(
        &scene.store,
        &other,
        NewRepository {
            input: RepoInput {
                address: "git@example.org:team/third.git".into(),
                git_ref: None,
            },
            title: None,
            note: None,
        },
        Expect::Hash(seen),
        "fixture",
    )
    .unwrap();
    reload(&mut scene);
    assert_eq!(
        message(&scene),
        (false, "item changed; reloading".to_owned())
    );
}

#[test]
fn opening_the_item_again_drops_the_checked_line() {
    let mut scene = scene(&["full"], (160, 60), "\t\t\t");
    select(&mut scene, "noted source");
    git_request(&press(&mut scene, "c"));
    let id = job_id(&scene);
    let report = GitReport::Cloned(CloneOutcome::Cloned {
        commit: PIN.into(),
        pinned: false,
    });
    update(
        &mut scene.state,
        Msg::GitDone(id, GitAnswer::new(Ok(report), Some(at_pin_state()))),
    );
    assert!(text(&scene).contains("(checked just now)"));
    let id = scene.id;
    update(&mut scene.state, Msg::OpenItem(id));
    reload_and_load(&mut scene);
    assert!(!text(&scene).contains("(checked just now)"));
}

#[test]
fn a_status_answer_is_dropped_by_the_first_reload_since_none_was_its_own() {
    let mut scene = scene(&["full"], (160, 60), "\t\t\t");
    select(&mut scene, "noted source");
    git_request(&press(&mut scene, "s"));
    let id = job_id(&scene);
    let effects = update(
        &mut scene.state,
        Msg::GitDone(
            id,
            GitAnswer::new(Ok(GitReport::State(at_pin_state())), None),
        ),
    );
    assert!(effects.is_empty(), "{effects:?}");
    assert!(text(&scene).contains("(checked just now)"));
    reload_and_load(&mut scene);
    assert!(!text(&scene).contains("(checked just now)"));
}

#[test]
fn a_reload_that_lands_before_the_answer_does_not_use_up_the_one_that_the_job_asked_for() {
    let mut scene = scene(&["full"], (160, 60), "\t\t\t");
    select(&mut scene, "noted source");
    git_request(&press(&mut scene, "c"));
    let id = job_id(&scene);
    reload_and_load(&mut scene);
    let report = GitReport::Cloned(CloneOutcome::Cloned {
        commit: PIN.into(),
        pinned: false,
    });
    update(
        &mut scene.state,
        Msg::GitDone(id, GitAnswer::new(Ok(report), Some(at_pin_state()))),
    );
    reload_and_load(&mut scene);
    assert!(text(&scene).contains("(checked just now)"));
}

/// A change of the stored item, made with the id of the repository.
type Change = fn(&Scene, &str);

#[test]
fn the_reload_that_a_job_asked_for_still_drops_a_line_whose_stored_values_it_changed() {
    // A bare repository has no pin, so each change below is the only one that differs.
    let changes: [(&str, Change); 4] = [
        ("nothing", |_, _| ()),
        ("the address", |scene, rid| {
            ops::edit_repository(
                &scene.store,
                &scene.id,
                rid,
                ops::RepositoryPatch {
                    address: Some("git@example.org:team/moved.git".into()),
                    ..Default::default()
                },
                expect(scene),
                "fixture",
            )
            .unwrap();
        }),
        ("the branch", |scene, rid| {
            ops::edit_repository(
                &scene.store,
                &scene.id,
                rid,
                ops::RepositoryPatch {
                    git_ref: Some(Some("release".into())),
                    ..Default::default()
                },
                expect(scene),
                "fixture",
            )
            .unwrap();
        }),
        ("the pin", |scene, rid| {
            pin(scene, rid, "git@example.org:team/other.git", None);
        }),
    ];
    for (what, change) in changes {
        let mut scene = scene(&["bare"], (160, 60), "\t\t\t");
        select(&mut scene, "example.org");
        git_request(&press(&mut scene, "c"));
        let id = job_id(&scene);
        let rid = resources_of(&scene)
            .into_iter()
            .find(|r| r.repository().is_some())
            .unwrap()
            .id;
        change(&scene, &rid);
        let report = GitReport::Cloned(CloneOutcome::Cloned {
            commit: PIN.into(),
            pinned: false,
        });
        let effects = update(
            &mut scene.state,
            Msg::GitDone(id, GitAnswer::new(Ok(report), Some(at_pin_state()))),
        );
        assert_eq!(effects, [Effect::Reload], "{what}");
        reload_and_load(&mut scene);
        assert_eq!(
            text(&scene).contains("(checked just now)"),
            what == "nothing",
            "{what}: {}",
            text(&scene)
        );
    }
}

#[test]
fn a_pin_that_a_job_wrote_keeps_its_sentence_over_the_reload() {
    let mut scene = scene(&["bare"], (160, 60), "\t\t\t");
    select(&mut scene, "example.org");
    git_request(&press(&mut scene, "c"));
    let id = job_id(&scene);
    // The store has the pin that the action wrote.
    let rid = resources_of(&scene)
        .into_iter()
        .find(|r| r.repository().is_some())
        .unwrap()
        .id;
    pin(&scene, &rid, "git@example.org:team/other.git", None);
    let report = GitReport::Cloned(CloneOutcome::Cloned {
        commit: PIN.into(),
        pinned: true,
    });
    let effects = update(
        &mut scene.state,
        Msg::GitDone(id, GitAnswer::new(Ok(report), Some(at_pin_state()))),
    );
    assert_eq!(effects, [Effect::Reload]);
    reload(&mut scene);
    assert_eq!(
        message(&scene),
        (
            false,
            format!("cloned at {SENTENCE_PIN}; pinned {SENTENCE_PIN}")
        )
    );
}

#[test]
fn a_stale_pin_write_reloads_and_says_to_press_u_again() {
    let mut scene = scene(&["full"], (160, 60), "\t\t\t");
    select(&mut scene, "noted source");
    press(&mut scene, "uy");
    let id = job_id(&scene);
    let effects = update(
        &mut scene.state,
        Msg::GitDone(id, GitAnswer::new(Err(GitFailure::Stale), None)),
    );
    assert!(effects.contains(&Effect::Reload), "{effects:?}");
    assert_eq!(
        message(&scene),
        (
            true,
            "changed meanwhile; nothing was written; press u again".to_owned()
        )
    );
    assert!(scene.state.git_job().is_none());
}

#[test]
fn a_status_answer_asks_for_no_reload_and_its_sentence_does_not_hide_the_next_one() {
    let mut scene = scene(&["full"], (160, 60), "\t\t\t");
    select(&mut scene, "noted source");
    git_request(&press(&mut scene, "s"));
    let id = job_id(&scene);
    let effects = update(
        &mut scene.state,
        Msg::GitDone(
            id,
            GitAnswer::new(Ok(GitReport::State(at_pin_state())), None),
        ),
    );
    assert!(effects.is_empty(), "{effects:?}");
    assert!(message(&scene).1.starts_with("at the pin"));
    assert!(text(&scene).contains("(checked just now)"));
    // Nothing was reloaded, so no flag may wait for a reload that never changes the item.
    add(
        &scene,
        "git@example.org:team/third.git",
        None,
        Some("third"),
    );
    scene.state.shared.message = None;
    reload(&mut scene);
    assert_eq!(
        message(&scene),
        (false, "item changed; reloading".to_owned())
    );
}

#[test]
fn a_clone_that_wrote_no_pin_keeps_nothing_over_the_reload() {
    // A `c` that wrote no pin asks for a reload without a sentence to keep.
    let mut scene = scene(&["full"], (160, 60), "\t\t\t");
    select(&mut scene, "noted source");
    git_request(&press(&mut scene, "c"));
    let id = job_id(&scene);
    update(
        &mut scene.state,
        Msg::GitDone(
            id,
            GitAnswer::new(Ok(GitReport::Cloned(CloneOutcome::AlreadyAtPin)), None),
        ),
    );
    assert_eq!(message(&scene).1, "already at the pin");
    reload(&mut scene);
    add(
        &scene,
        "git@example.org:team/third.git",
        None,
        Some("third"),
    );
    scene.state.shared.message = None;
    reload(&mut scene);
    assert_eq!(
        message(&scene),
        (false, "item changed; reloading".to_owned())
    );
}

#[test]
fn a_reload_that_lands_before_the_answer_leaves_no_flag_behind() {
    // The pin is written by the git thread, so the store's reload can come before `GitDone`.
    let mut scene = scene(&["bare"], (160, 60), "\t\t\t");
    select(&mut scene, "example.org");
    git_request(&press(&mut scene, "c"));
    let id = job_id(&scene);
    let rid = resources_of(&scene)
        .into_iter()
        .find(|r| r.repository().is_some())
        .unwrap()
        .id;
    pin(&scene, &rid, "git@example.org:team/other.git", None);
    scene.state.shared.message = None;
    let loads = reload(&mut scene);
    assert!(loads.iter().any(|e| matches!(e, Effect::LoadItem(_))));
    for effect in &loads {
        let reply = perform(&scene.store, "fixture", effect).unwrap();
        update(&mut scene.state, reply);
    }
    let report = GitReport::Cloned(CloneOutcome::Cloned {
        commit: PIN.into(),
        pinned: true,
    });
    update(
        &mut scene.state,
        Msg::GitDone(id, GitAnswer::new(Ok(report), None)),
    );
    assert!(message(&scene).1.starts_with("cloned at"));
    reload(&mut scene);
    add(
        &scene,
        "git@example.org:team/third.git",
        None,
        Some("third"),
    );
    scene.state.shared.message = None;
    reload(&mut scene);
    assert_eq!(
        message(&scene),
        (false, "item changed; reloading".to_owned())
    );
}

#[test]
fn item_repository_git_frames() {
    let mut out = String::new();
    let run = |key: &'static str| move |scene: &mut Scene| drop(press(scene, key));
    frames_after(
        "a clone runs, with progress",
        &ALL,
        "\t\t\tj",
        &|scene| {
            press(scene, "c");
            let id = job_id(scene);
            update(
                &mut scene.state,
                Msg::GitProgress(
                    id,
                    "Receiving objects: 41% (410/1000), 1.20 MiB | 2.40 MiB/s".into(),
                ),
            );
        },
        &mut out,
    );
    frames_after(
        "a clone is being stopped",
        &ALL,
        "\t\t\tj",
        &|scene| {
            run("c")(scene);
            run("\x1b")(scene);
        },
        &mut out,
    );
    frames_after("the question of u", &ALL, "\t\t\tj", &run("u"), &mut out);
    frames_after(
        "s, the state line",
        &ALL,
        "\t\t\tj",
        &|scene| {
            press(scene, "s");
            let id = job_id(scene);
            update(
                &mut scene.state,
                Msg::GitDone(
                    id,
                    GitAnswer::new(
                        Ok(GitReport::State(CloneState::Behind {
                            by: 3,
                            flags: Default::default(),
                        })),
                        None,
                    ),
                ),
            );
        },
        &mut out,
    );
    frames_after(
        "a failure",
        &ALL,
        "\t\t\tj",
        &|scene| {
            press(scene, "c");
            let id = job_id(scene);
            let failure = GitFailure::Git(
            "fatal: unable to access 'https://example.org/team/noted_rs.git/': Failed to connect to example.org port 443".into(),
        );
            update(
                &mut scene.state,
                Msg::GitDone(id, GitAnswer::new(Err(failure), None)),
            );
        },
        &mut out,
    );
    frames_after(
        "a clone was stopped",
        &ALL,
        "\t\t\tj",
        &|scene| {
            press(scene, "c");
            let id = job_id(scene);
            update(
                &mut scene.state,
                Msg::GitDone(id, GitAnswer::new(Err(GitFailure::Stopped), None)),
            );
        },
        &mut out,
    );
    snapshot("repository_git", out);
}

#[test]
fn a_login_failure_ends_with_the_command_that_y_copies() {
    let mut scene = scene(&["full"], (160, 60), "\t\t\t");
    select(&mut scene, "noted source");
    git_request(&press(&mut scene, "c"));
    let id = job_id(&scene);
    let rid = resources_of(&scene)
        .into_iter()
        .find(|r| r.repository().is_some())
        .unwrap()
        .id;
    let item = scene.id.to_string();
    let command = format!("noted repo clone {item} {rid}");
    let failure = GitFailure::Git(format!(
        "git could not log in to example.org (it needs a key or a password); where git can ask, run: {command}"
    ));
    let effects = update(
        &mut scene.state,
        Msg::GitDone(id, GitAnswer::new(Err(failure), None)),
    );
    assert!(!effects.iter().any(|e| matches!(e, Effect::Git(_))));
    let (error, line) = message(&scene);
    assert!(error);
    assert!(line.ends_with(&command), "{line:?}");
    // The TUI never asks for a password: no prompt is open and no job runs.
    assert!(scene.state.prompt.is_none());
    assert!(scene.state.git_job().is_none());
}
