//! WP-148: files in the Item view of the TUI and the worker jobs behind `f`, `O` and `s`.

mod common;

use std::{
    ffi::OsString,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, mpsc},
};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use noted_core::{BlobMeta, DocPath, Expect, Hash, ItemId, Store, ops};
use noted_tui::{
    Effect, Msg, State,
    app::{OpFailed, OpOk, OpRequest, available, drive, render_styled, render_to_string},
    keymap::Action,
    views,
    worker::{Job, Jobs, Launcher, StoreJobs},
};

const T1: &str = "01M8RQKSEG";
const PDF: &[u8] = b"%PDF-1.4\n%%EOF\n";
const TEXT: &[u8] = b"some bytes\n";

struct Scene {
    state: State,
    store: Store,
    id: ItemId,
    // The directories stay until the end of the test.
    _store_dir: tempfile::TempDir,
    sources: tempfile::TempDir,
}

fn hash_of(scene: &Scene) -> Hash {
    ops::load_item(&scene.store, &scene.id).unwrap().1
}

/// A copy of `store-v12` whose T1 item also has the given files after its link; the item is
/// open and `script` has been typed.
fn scene(files: &[(&str, &[u8])], size: (u16, u16), script: &str) -> Scene {
    let (mut state, store, store_dir) = common::fixture("store-v12");
    let sources = tempfile::tempdir().unwrap();
    let id = state.shared.index.resolve(T1).unwrap();
    for (name, bytes) in files {
        let path = sources.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        let file = ops::import_file(&store, &path).unwrap();
        let hash = ops::load_item(&store, &id).unwrap().1;
        ops::attach_file(&store, &id, &file, None, Expect::Hash(hash), "fixture").unwrap();
    }
    drive(
        &mut state,
        &store,
        [
            Msg::Reloaded(Box::new(noted_tui::app::snapshot(&store).unwrap())),
            Msg::Resize {
                width: size.0,
                height: size.1,
            },
            Msg::OpenItem(id),
        ],
    );
    let mut scene = Scene {
        state,
        store,
        id,
        _store_dir: store_dir,
        sources,
    };
    keys(&mut scene, script);
    scene
}

fn key_event(c: char) -> KeyEvent {
    KeyEvent::new(
        match c {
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

fn text(scene: &Scene) -> String {
    render_to_string(&scene.state, 160, 45)
}

fn message(scene: &Scene) -> (bool, String) {
    let m = scene.state.shared.message.as_ref().unwrap();
    (m.error, m.text.clone())
}

fn documents(store: &Store) -> std::collections::BTreeMap<DocPath, Hash> {
    store.list().unwrap().into_iter().collect()
}

type Launches = Arc<Mutex<Vec<(String, Vec<OsString>)>>>;

fn jobs(store: &Store, home: Option<&Path>, directory: Option<&Path>) -> (StoreJobs, Launches) {
    let launches: Launches = Arc::default();
    let record = launches.clone();
    let launcher: Launcher = Arc::new(move |program, args| {
        record
            .lock()
            .unwrap()
            .push((program.to_owned(), args.to_vec()));
        Ok(())
    });
    let jobs = StoreJobs::with_environment(
        store.clone(),
        "fixture@device",
        home.map(|h| h.as_os_str().to_owned()),
        directory.map(Path::to_path_buf),
        launcher,
    );
    (jobs, launches)
}

fn run(jobs: &mut StoreJobs, job: Job) -> Msg {
    jobs.run(job, &mpsc::channel().0)
}

fn attach(scene: &Scene, path: &str, title: Option<&str>) -> Job {
    Job::AttachFile {
        id: scene.id,
        path: path.to_owned(),
        title: title.map(str::to_owned),
        expect: Expect::Hash(hash_of(scene)),
    }
}

fn attached(msg: Msg) -> Result<OpOk, OpFailed> {
    let Msg::OpDone(done) = msg else {
        panic!("expected OpDone: {msg:?}")
    };
    assert!(matches!(done.request, OpRequest::AttachFile { .. }));
    done.result
}

fn resources_of(scene: &Scene) -> Vec<noted_core::Resource> {
    ops::load_item(&scene.store, &scene.id).unwrap().0.resources
}

fn blob_of(scene: &Scene, title: &str) -> Hash {
    resources_of(scene)
        .iter()
        .find(|r| r.title.as_deref() == Some(title))
        .and_then(|r| r.file)
        .unwrap()
}

fn blob_file(store: &Store, hash: &Hash) -> PathBuf {
    store
        .dir()
        .join(DocPath::blob_meta(hash).as_str())
        .with_extension("")
}

fn open_job(effects: Vec<Effect>) -> Job {
    let [Effect::Job(job @ Job::OpenFile { .. })] = effects.as_slice() else {
        panic!("expected one OpenFile job: {effects:?}")
    };
    job.clone()
}

#[test]
fn f_asks_the_path_then_the_title_and_sends_the_typed_path_and_the_drawn_hash() {
    let mut scene = scene(&[], (160, 45), "\t\t\t");
    let before = documents(&scene.store);
    let drawn = hash_of(&scene);
    // The item changes after the view drew it; the request keeps what the view saw.
    ops::add_resource(
        &scene.store,
        &scene.id,
        ops::NewResource {
            url: "https://example.org/later".into(),
            ..Default::default()
        },
        Expect::Hash(drawn),
        "fixture",
    )
    .unwrap();
    let after_change = documents(&scene.store);
    assert!(keys(&mut scene, "f").is_empty());
    assert!(text(&scene).contains("path of the file"));
    let path = "~/no such dir/report \"final\".pdf";
    assert!(keys(&mut scene, &format!("{path}\n")).is_empty());
    assert!(text(&scene).contains("file title"));
    let effects = keys(&mut scene, "Q3 report\n");
    assert_eq!(
        effects,
        [Effect::Job(Job::AttachFile {
            id: scene.id,
            path: path.into(),
            title: Some("Q3 report".into()),
            expect: Expect::Hash(drawn),
        })]
    );
    assert_eq!(documents(&scene.store), after_change);
    assert_ne!(before, after_change);
}

#[test]
fn an_empty_title_is_sent_as_none_and_an_empty_path_is_refused() {
    let mut scene = scene(&[], (160, 45), "\t\t\t");
    keys(&mut scene, "f\n");
    assert_eq!(message(&scene), (true, "type the path of the file".into()));
    assert!(text(&scene).contains("path of the file"));
    let effects = keys(&mut scene, "/tmp/none.txt\n\n");
    let [Effect::Job(Job::AttachFile { title, path, .. })] = effects.as_slice() else {
        panic!("{effects:?}")
    };
    assert_eq!((title.as_deref(), path.as_str()), (None, "/tmp/none.txt"));
}

#[test]
fn the_worker_expands_home_relative_paths_quotes_and_escaped_spaces() {
    let mut scene = scene(&[], (160, 45), "\t\t\t");
    let home = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    std::fs::write(home.path().join("x.txt"), TEXT).unwrap();
    std::fs::write(home.path().join("my file.txt"), b"with a space\n").unwrap();
    std::fs::write(home.path().join("star one.txt"), b"star\n").unwrap();
    std::fs::write(elsewhere.path().join("here.txt"), b"relative\n").unwrap();
    let (mut worker, _) = jobs(&scene.store, Some(home.path()), Some(elsewhere.path()));
    for (typed, title) in [
        ("~/x.txt", "x.txt"),
        ("  ~/x.txt  ", "x.txt"),
        ("\"~/my file.txt\"", "my file.txt"),
        ("'~/my file.txt'", "my file.txt"),
        ("~/my\\ file.txt", "my file.txt"),
        ("here.txt", "here.txt"),
        (&format!("{}/x.txt", home.path().display()), "x.txt"),
    ] {
        let before = resources_of(&scene).len();
        let job = attach(&scene, typed, None);
        let done = attached(run(&mut worker, job)).unwrap_or_else(|e| panic!("{typed}: {e:?}"));
        let resource = done.resource.unwrap();
        let now = resources_of(&scene);
        assert_eq!(now.len(), before + 1, "{typed}");
        let added = now.iter().find(|r| r.id == resource).unwrap();
        assert_eq!(added.title.as_deref(), Some(title), "{typed}");
        assert!(added.file.is_some(), "{typed}");
    }
    // No shell, glob or variable expansion, and no `~user`.
    for typed in ["$HOME/x.txt", "~/*.txt", "~home/x.txt", "~/x.txt~"] {
        let job = attach(&scene, typed, None);
        let failed = attached(run(&mut worker, job)).unwrap_err();
        assert_eq!(failed.message, format!("no such file: {typed}"));
    }
    // The title typed in the prompt names the resource.
    let job = attach(&scene, "~/x.txt", Some("Kickoff notes"));
    attached(run(&mut worker, job)).unwrap();
    assert!(
        resources_of(&scene)
            .iter()
            .any(|r| r.title.as_deref() == Some("Kickoff notes"))
    );
    scene.state.shared.message = None;
}

#[test]
fn without_a_home_a_tilde_path_is_no_such_file() {
    let scene = scene(&[], (160, 45), "\t\t\t");
    let home = tempfile::tempdir().unwrap();
    std::fs::write(home.path().join("x.txt"), TEXT).unwrap();
    let before = documents(&scene.store);
    for (label, given) in [("unset", None), ("empty", Some(Path::new("")))] {
        let (mut worker, _) = jobs(&scene.store, given, None);
        for typed in ["~/x.txt", "~"] {
            let job = attach(&scene, typed, None);
            let failed = attached(run(&mut worker, job)).unwrap_err();
            assert!(!failed.stale, "{label}");
            assert_eq!(failed.message, format!("no such file: {typed}"), "{label}");
        }
    }
    assert_eq!(documents(&scene.store), before);
}

#[test]
fn a_missing_file_a_directory_an_empty_file_and_one_over_64_mib_are_answered_in_words() {
    let mut scene = scene(&[], (160, 45), "\t\t\t");
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir(home.path().join("Downloads")).unwrap();
    std::fs::write(home.path().join("empty.txt"), b"").unwrap();
    let big = std::fs::File::create(home.path().join("big.mov")).unwrap();
    // Sparse: the file claims a size without taking the disk for it.
    big.set_len(noted_core::limits::MAX_BLOB_BYTES + 1).unwrap();
    drop(big);
    let (mut worker, _) = jobs(&scene.store, Some(home.path()), None);
    let before = documents(&scene.store);
    for (typed, said) in [
        ("~/missing.pdf", "no such file: ~/missing.pdf"),
        ("~/Downloads", "~/Downloads is a directory"),
        ("~/empty.txt", "~/empty.txt is empty"),
        ("~/big.mov", "~/big.mov is larger than 64 MiB"),
    ] {
        // Through the view: the prompt stays open with what was typed, the item untouched.
        let effects = keys(&mut scene, &format!("f{typed}\n\n"));
        let [Effect::Job(job @ Job::AttachFile { .. })] = effects.as_slice() else {
            panic!("{effects:?}")
        };
        let answer = run(&mut worker, job.clone());
        assert_eq!(attached(answer.clone()).unwrap_err().message, said);
        drive(&mut scene.state, &scene.store, [answer]);
        assert_eq!(message(&scene), (true, said.into()), "{typed}");
        let frame = text(&scene);
        assert!(frame.contains("path of the file"), "{typed}\n{frame}");
        assert!(frame.contains(typed), "{typed}\n{frame}");
        keys(&mut scene, "\x1b");
        assert!(!text(&scene).contains("path of the file"));
    }
    assert_eq!(documents(&scene.store), before);
}

#[test]
fn a_stale_hash_stores_the_file_says_so_and_f_again_attaches_the_same_blob() {
    let mut scene = scene(&[], (160, 45), "\t\t\t");
    let home = tempfile::tempdir().unwrap();
    std::fs::write(home.path().join("plan.txt"), b"the plan\n").unwrap();
    let (mut worker, _) = jobs(&scene.store, Some(home.path()), None);
    keys(&mut scene, "f~/plan.txt\n");
    let drawn = hash_of(&scene);
    ops::add_resource(
        &scene.store,
        &scene.id,
        ops::NewResource {
            url: "https://example.org/meanwhile".into(),
            ..Default::default()
        },
        Expect::Hash(drawn),
        "fixture",
    )
    .unwrap();
    let effects = keys(&mut scene, "The plan\n");
    let [Effect::Job(job @ Job::AttachFile { .. })] = effects.as_slice() else {
        panic!("{effects:?}")
    };
    let answer = run(&mut worker, job.clone());
    let failed = attached(answer.clone()).unwrap_err();
    assert!(failed.stale);
    let said = "changed meanwhile; the file is stored, press f again";
    assert_eq!(failed.message, said);
    // The file was stored and nothing refers to it.
    let blobs = |store: &Store| {
        documents(store)
            .into_keys()
            .filter(|p| p.as_str().starts_with("blobs/"))
            .count()
    };
    let stored = blobs(&scene.store);
    assert!(stored >= 1);
    assert!(resources_of(&scene).iter().all(|r| r.file.is_none()));
    drive(&mut scene.state, &scene.store, [answer]);
    assert_eq!(message(&scene), (true, said.into()));
    assert!(!text(&scene).contains("path of the file"));

    let hash = hash_of(&scene);
    // The next `f` starts from what was typed: the path, then the title.
    assert!(keys(&mut scene, "f").is_empty());
    let frame = text(&scene);
    assert!(frame.contains("path of the file"), "{frame}");
    assert!(frame.contains("› ~/plan.txt"), "{frame}");
    assert!(keys(&mut scene, "\n").is_empty());
    let frame = text(&scene);
    assert!(frame.contains("file title"), "{frame}");
    assert!(frame.contains("› The plan"), "{frame}");
    let effects = keys(&mut scene, "\n");
    let [Effect::Job(retry @ Job::AttachFile { .. })] = effects.as_slice() else {
        panic!("{effects:?}")
    };
    assert!(matches!(
        retry,
        Job::AttachFile { expect: Expect::Hash(h), path, title, .. }
            if *h == hash && path == "~/plan.txt" && title.as_deref() == Some("The plan")
    ));
    let answer = run(&mut worker, retry.clone());
    let ok = attached(answer.clone()).unwrap();
    assert!(ok.resource.is_some());
    assert_eq!(blobs(&scene.store), stored, "the retry finds the same blob");
    let files: Vec<_> = resources_of(&scene)
        .into_iter()
        .filter_map(|r| r.file)
        .collect();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0], Hash::of(b"the plan\n"));
    // After an attach that worked the text is forgotten.
    drive(&mut scene.state, &scene.store, [answer]);
    drive(
        &mut scene.state,
        &scene.store,
        [Msg::Reloaded(Box::new(
            noted_tui::app::snapshot(&scene.store).unwrap(),
        ))],
    );
    keys(&mut scene, "\t\t\tf");
    let frame = text(&scene);
    assert!(frame.contains("path of the file"), "{frame}");
    assert!(!frame.contains("plan.txt"), "{frame}");
}

#[test]
fn the_kept_text_of_a_stale_f_is_forgotten_when_the_view_opens_another_item() {
    let mut scene = scene(&[], (160, 45), "\t\t\t");
    let home = tempfile::tempdir().unwrap();
    std::fs::write(home.path().join("plan.txt"), b"the plan\n").unwrap();
    let (mut worker, _) = jobs(&scene.store, Some(home.path()), None);
    keys(&mut scene, "f~/plan.txt\n");
    let drawn = hash_of(&scene);
    ops::add_resource(
        &scene.store,
        &scene.id,
        ops::NewResource {
            url: "https://example.org/meanwhile".into(),
            ..Default::default()
        },
        Expect::Hash(drawn),
        "fixture",
    )
    .unwrap();
    let effects = keys(&mut scene, "The plan\n");
    let [Effect::Job(job @ Job::AttachFile { .. })] = effects.as_slice() else {
        panic!("{effects:?}")
    };
    let answer = run(&mut worker, job.clone());
    drive(&mut scene.state, &scene.store, [answer]);
    // The view goes to another item and comes back: nothing is kept for the first one.
    let other = scene.state.shared.index.resolve("01M8RQKXBG").unwrap();
    drive(
        &mut scene.state,
        &scene.store,
        [Msg::Reloaded(Box::new(
            noted_tui::app::snapshot(&scene.store).unwrap(),
        ))],
    );
    drive(&mut scene.state, &scene.store, [Msg::OpenItem(other)]);
    drive(&mut scene.state, &scene.store, [Msg::OpenItem(scene.id)]);
    keys(&mut scene, "\t\t\tf");
    let frame = text(&scene);
    assert!(frame.contains("path of the file"), "{frame}");
    assert!(!frame.contains("plan.txt"), "{frame}");
}

#[test]
fn the_row_of_a_new_file_shows_kind_title_type_and_size() {
    let scene = scene(
        &[("report.pdf", PDF), ("notes.txt", TEXT)],
        (160, 45),
        "\t\t\tj",
    );
    let frame = text(&scene);
    assert!(
        frame.contains(&format!("› file  report.pdf  PDF {} bytes", PDF.len())),
        "{frame}"
    );
    assert!(
        frame.contains(&format!("file  notes.txt  Text {} bytes", TEXT.len())),
        "{frame}"
    );
}

#[test]
fn a_long_file_row_and_a_long_link_row_are_cut_with_a_mark_inside_their_room() {
    let long = "A very long title that goes on past any panel of the terminal ZZEND";
    for (width, height) in [(160, 45), (120, 40)] {
        let mut scene = scene(&[(&format!("{long}.pdf"), PDF)], (width, height), "");
        let hash = hash_of(&scene);
        ops::add_resource(
            &scene.store,
            &scene.id,
            ops::NewResource {
                url: "https://example.org/long".into(),
                title: Some(long.into()),
                note: None,
            },
            Expect::Hash(hash),
            "fixture",
        )
        .unwrap();
        drive(
            &mut scene.state,
            &scene.store,
            [Msg::Reloaded(Box::new(
                noted_tui::app::snapshot(&scene.store).unwrap(),
            ))],
        );
        keys(&mut scene, "\t\t\t");
        let frame = render_to_string(&scene.state, width, height);
        assert!(!frame.contains("ZZEND"), "{frame}");
        let tail = format!("PDF {} bytes", PDF.len());
        let mut seen = (false, false);
        for line in frame.lines() {
            // The right column; the left one has its own panels.
            let Some(right) = line.rfind('│').map(|end| &line[..end]) else {
                continue;
            };
            if right.contains("file  A very long") {
                seen.0 = true;
                // The title ends with the mark, the type and size are still there, and the
                // text ends one space before the border.
                assert!(
                    right.trim_end().ends_with(&format!("…  {tail}")),
                    "{width}: {line}"
                );
                assert!(right.ends_with(&format!("{tail} ")), "{width}: {line}");
            }
            if right.contains("[not archived] A very long") {
                seen.1 = true;
                assert!(right.ends_with("… "), "{width}: {line}");
            }
        }
        assert_eq!(seen, (true, true), "{width}\n{frame}");
    }
}

#[test]
fn o_opens_a_verified_safe_type_through_a_private_copy_and_the_copy_goes_with_the_worker() {
    let mut scene = scene(&[("report.pdf", PDF)], (160, 45), "\t\t\tj");
    let blob = blob_of(&scene, "report.pdf");
    let job = open_job(keys(&mut scene, "O"));
    assert!(matches!(job, Job::OpenFile { hash, .. } if hash == blob));
    let (mut worker, launches) = jobs(&scene.store, None, None);
    let Job::OpenFile { request, .. } = job else {
        unreachable!()
    };
    let answer = run(&mut worker, job);
    assert_eq!(
        answer,
        Msg::BlobOpened {
            request,
            result: Ok("opened report.pdf".into())
        }
    );
    drive(&mut scene.state, &scene.store, [answer]);
    assert_eq!(message(&scene), (false, "opened report.pdf".into()));
    let launched = launches.lock().unwrap().clone();
    let [(program, args)] = launched.as_slice() else {
        panic!("{launched:?}")
    };
    assert_eq!(
        program,
        if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        }
    );
    let [copy] = args.as_slice() else {
        panic!("{args:?}")
    };
    let copy = PathBuf::from(copy);
    assert_eq!(copy.file_name().unwrap(), "report.pdf");
    assert_eq!(std::fs::read(&copy).unwrap(), PDF);
    let directory = copy.parent().unwrap().to_path_buf();
    assert!(
        directory
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("noted-open-")
    );
    assert!(!copy.starts_with(scene.store.dir()));
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&directory), 0o700);
    assert_eq!(mode(&copy), 0o600);
    drop(worker);
    assert!(!copy.exists() && !directory.exists());
}

#[test]
fn o_says_so_for_bytes_that_do_not_verify_and_starts_nothing() {
    let mut scene = scene(&[("report.pdf", PDF)], (160, 45), "\t\t\tj");
    let blob = blob_of(&scene, "report.pdf");
    let job = open_job(keys(&mut scene, "O"));
    let path = blob_file(&scene.store, &blob);
    std::fs::remove_file(&path).unwrap();
    std::fs::write(&path, b"%PDF-1.4\n%%EOF!\n").unwrap();
    let (mut worker, launches) = jobs(&scene.store, None, None);
    let answer = run(&mut worker, job);
    let Msg::BlobOpened {
        result: Err(said), ..
    } = &answer
    else {
        panic!("{answer:?}")
    };
    assert!(said.contains("do not verify"), "{said}");
    drive(&mut scene.state, &scene.store, [answer]);
    assert!(message(&scene).0);
    assert!(launches.lock().unwrap().is_empty());
}

fn store_described_file(
    scene: &Scene,
    bytes: &[u8],
    media_type: &str,
    file_name: &str,
    title: &str,
) -> Hash {
    let blob = scene.store.put_blob(bytes).unwrap();
    let meta = BlobMeta {
        schema: 1,
        sha256: blob,
        size: bytes.len() as u64,
        media_type: media_type.into(),
        file_name: Some(file_name.into()),
    };
    scene
        .store
        .write(
            &DocPath::blob_meta(&blob),
            &meta.to_bytes(),
            Expect::Absent,
            "fixture",
        )
        .unwrap();
    let file = ops::StoredFile {
        blob,
        size: meta.size,
        media_type: media_type.into(),
        file_name: file_name.into(),
    };
    ops::attach_file(
        &scene.store,
        &scene.id,
        &file,
        Some(title.into()),
        Expect::Hash(hash_of(scene)),
        "fixture",
    )
    .unwrap();
    blob
}

#[test]
fn the_copy_is_named_by_the_cleaned_stem_and_the_extension_of_the_type() {
    let mut scene = scene(&[], (160, 45), "");
    for (stored, media, expected) in [
        ("evil.command", "application/pdf", "evil.pdf"),
        ("../../etc/passwd", "application/pdf", "passwd.pdf"),
        ("..\\..\\run.terminal", "application/pdf", "run.pdf"),
        // Every dot of the stem becomes `_`: the copy has one extension, the type's.
        (
            "quarterly.report.webloc",
            "application/pdf",
            "quarterly_report.pdf",
        ),
        ("x.command.gz", "application/gzip", "x_command.gz"),
        ("payload.app.zip", "application/zip", "payload_app.zip"),
        ("x.pdf.app", "application/pdf", "x_pdf.pdf"),
        ("evil.desktop", "text/markdown", "evil.md"),
        ("-rf", "application/pdf", "-rf.pdf"),
        ("....", "application/pdf", "file.pdf"),
        ("a\nb.pdf", "application/pdf", "a b.pdf"),
        ("", "application/pdf", "file.pdf"),
    ] {
        let bytes = format!("%PDF-1.4 {stored}\n").into_bytes();
        let blob = store_described_file(&scene, &bytes, media, stored, "a document");
        let (mut worker, launches) = jobs(&scene.store, None, None);
        let answer = run(
            &mut worker,
            Job::OpenFile {
                request: 1,
                hash: blob,
            },
        );
        assert!(
            matches!(&answer, Msg::BlobOpened { result: Ok(_), .. }),
            "{stored}: {answer:?}"
        );
        let launched = launches.lock().unwrap().clone();
        let copy = PathBuf::from(&launched[0].1[0]);
        assert_eq!(copy.file_name().unwrap(), expected, "{stored:?}");
        let name = copy.file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(name.matches('.').count(), 1, "{name}");
        assert_eq!(launched[0].1.len(), 1, "one argument, no shell");
        assert!(
            copy.parent()
                .unwrap()
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("noted-open-"),
            "{stored}"
        );
        assert_eq!(std::fs::read(&copy).unwrap(), bytes);
        keys(&mut scene, "");
    }
}

#[test]
fn a_type_outside_the_safe_list_is_not_offered_for_o_and_the_worker_refuses_it_too() {
    let mut scene = scene(&[], (160, 45), "");
    let unsafe_types = [
        ("page.html", &b"<p>hi</p>"[..], "text/html", "HTML"),
        ("data.xml", b"<a/>", "application/xml", "XML"),
        ("pic.svg", b"<svg/>", "image/svg+xml", "SVG"),
        (
            "blob.bin",
            b"\x00\x01\x02",
            "application/octet-stream",
            "File",
        ),
    ];
    for (name, bytes, media, _) in unsafe_types {
        store_described_file(&scene, bytes, media, name, name);
    }
    drive(
        &mut scene.state,
        &scene.store,
        [Msg::Reloaded(Box::new(
            noted_tui::app::snapshot(&scene.store).unwrap(),
        ))],
    );
    keys(&mut scene, "\t\t\t");
    let (mut worker, launches) = jobs(&scene.store, None, None);
    for (name, bytes, media, label) in unsafe_types {
        keys(&mut scene, "j");
        let frame = text(&scene);
        assert!(
            frame.contains(&format!("› file  {name}")),
            "{name}\n{frame}"
        );
        assert!(
            !views::item::offers(&scene.state, Action::OpenFile),
            "{name}"
        );
        assert!(
            !available(&scene.state)
                .iter()
                .any(|b| b.action == Action::OpenFile),
            "{name}"
        );
        assert!(keys(&mut scene, "O").is_empty(), "{name}");
        let blob = Hash::of(bytes);
        let answer = run(
            &mut worker,
            Job::OpenFile {
                request: 3,
                hash: blob,
            },
        );
        let Msg::BlobOpened {
            result: Err(said), ..
        } = answer
        else {
            panic!("{name}: {answer:?}")
        };
        assert_eq!(
            said,
            format!("{media} is not opened from here; s saves a copy")
        );
        let effects = keys(&mut scene, "o");
        let textual = media.starts_with("text/") || media == "application/xml";
        if textual {
            assert!(matches!(
                effects.as_slice(),
                [Effect::Job(Job::OpenBlob { .. })]
            ));
        } else {
            assert!(effects.is_empty());
            assert_eq!(
                message(&scene),
                (
                    false,
                    format!("{label}, {} bytes: s saves a copy", bytes.len())
                ),
                "{name}"
            );
        }
    }
    assert!(launches.lock().unwrap().is_empty());
}

#[test]
fn s_prefills_the_cleaned_name_and_refuses_a_path_that_exists() {
    let mut scene = scene(&[("report.pdf", PDF)], (160, 45), "\t\t\tj");
    let blob = blob_of(&scene, "report.pdf");
    keys(&mut scene, "s");
    assert!(text(&scene).contains("./report.pdf"), "{}", text(&scene));
    let target = tempfile::tempdir().unwrap();
    let (mut worker, _) = jobs(&scene.store, None, None);
    let copy = target.path().join("copy.pdf");
    let answer = run(&mut worker, Job::SaveBlob(blob, copy.clone()));
    assert_eq!(answer, Msg::BlobSaved(Ok(())));
    assert_eq!(std::fs::read(&copy).unwrap(), PDF);
    let again = run(&mut worker, Job::SaveBlob(blob, copy.clone()));
    assert!(matches!(again, Msg::BlobSaved(Err(_))), "{again:?}");
    assert_eq!(std::fs::read(&copy).unwrap(), PDF);
    drive(&mut scene.state, &scene.store, [again]);
    assert!(message(&scene).0);
}

fn listing(dir: &Path) -> Vec<String> {
    let mut names: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn saved(worker: &mut StoreJobs, blob: Hash, typed: &str) -> Result<(), String> {
    match run(worker, Job::SaveBlob(blob, PathBuf::from(typed))) {
        Msg::BlobSaved(result) => result,
        other => panic!("{other:?}"),
    }
}

#[test]
fn r_on_a_file_asks_for_its_title_and_refuses_an_empty_one_in_words_before_sending() {
    let mut scene = scene(&[("report.pdf", PDF)], (160, 45), "\t\t\tj");
    assert!(keys(&mut scene, "r").is_empty());
    let frame = text(&scene);
    assert!(frame.contains("file title"), "{frame}");
    assert!(!frame.contains("empty: none"), "{frame}");
    assert!(frame.contains("› report.pdf"), "{frame}");
    let before = documents(&scene.store);
    for _ in 0.."report.pdf".len() {
        drive(
            &mut scene.state,
            &scene.store,
            [Msg::Key(KeyEvent::new(
                KeyCode::Backspace,
                KeyModifiers::NONE,
            ))],
        );
    }
    assert!(keys(&mut scene, "\n").is_empty(), "nothing is sent");
    assert_eq!(message(&scene), (true, "a file needs a title".into()));
    let frame = text(&scene);
    assert!(!frame.contains("resources["), "{frame}");
    assert!(
        frame.contains("file title"),
        "the prompt stays open\n{frame}"
    );
    assert_eq!(documents(&scene.store), before);
    // The same prompt takes a title; `drive` carries out the op on the store.
    keys(&mut scene, "Quarterly report\n");
    let titles: Vec<_> = resources_of(&scene)
        .into_iter()
        .filter(|r| r.file.is_some())
        .map(|r| r.title)
        .collect();
    assert_eq!(titles, [Some("Quarterly report".to_owned())]);
}

#[test]
fn s_expands_the_home_like_f_and_saves_there() {
    let scene = scene(&[("report.pdf", PDF)], (160, 45), "");
    let blob = blob_of(&scene, "report.pdf");
    let home = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let (mut worker, _) = jobs(&scene.store, Some(home.path()), Some(elsewhere.path()));
    assert_eq!(saved(&mut worker, blob, "~/copy.pdf"), Ok(()));
    assert_eq!(saved(&mut worker, blob, "\"~/my copy.pdf\""), Ok(()));
    assert_eq!(saved(&mut worker, blob, "~/my\\ other.pdf"), Ok(()));
    assert_eq!(saved(&mut worker, blob, "relative.pdf"), Ok(()));
    for name in ["copy.pdf", "my copy.pdf", "my other.pdf"] {
        assert_eq!(
            std::fs::read(home.path().join(name)).unwrap(),
            PDF,
            "{name}"
        );
    }
    // A relative path is the process's, which the test gives as a directory.
    assert_eq!(
        std::fs::read(elsewhere.path().join("relative.pdf")).unwrap(),
        PDF
    );
    assert_eq!(
        listing(home.path()),
        ["copy.pdf", "my copy.pdf", "my other.pdf"]
    );
    let mode = std::fs::metadata(home.path().join("copy.pdf"))
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o600);
    // No home: `~` is said in words and nothing is made.
    let (mut homeless, _) = jobs(&scene.store, None, Some(elsewhere.path()));
    assert_eq!(
        saved(&mut homeless, blob, "~/x.pdf"),
        Err("~/x.pdf: ~ is not a home directory here".into())
    );
    assert_eq!(listing(elsewhere.path()), ["relative.pdf"]);
}

#[test]
fn s_refuses_in_words_and_leaves_nothing_at_the_destination() {
    let scene = scene(&[("report.pdf", PDF)], (160, 45), "");
    let blob = blob_of(&scene, "report.pdf");
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    std::fs::write(h.join("taken.pdf"), b"keep me").unwrap();
    std::fs::create_dir(h.join("adir")).unwrap();
    std::os::unix::fs::symlink(h.join("taken.pdf"), h.join("link.pdf")).unwrap();
    std::os::unix::fs::symlink(h.join("nowhere"), h.join("dangling.pdf")).unwrap();
    let (mut worker, _) = jobs(&scene.store, Some(h), None);
    let before = listing(h);
    for (typed, said) in [
        ("~/taken.pdf", "~/taken.pdf exists"),
        ("~/adir", "~/adir exists"),
        ("~/link.pdf", "~/link.pdf exists"),
        ("~/dangling.pdf", "~/dangling.pdf exists"),
        (
            "~/no/such/folder/x.pdf",
            "the folder of ~/no/such/folder/x.pdf does not exist",
        ),
        (
            "~/taken.pdf/x.pdf",
            "the folder of ~/taken.pdf/x.pdf is not a folder",
        ),
        ("~/newdir/", "~/newdir/ is not a file name"),
        ("~/", "~/ is not a file name"),
        ("/", "/ is not a file name"),
    ] {
        let said_now = saved(&mut worker, blob, typed).unwrap_err();
        assert_eq!(said_now, said, "{typed}");
        assert!(!said_now.contains("os error"), "{said_now}");
        assert!(!said_now.contains(".tmp"), "{said_now}");
        assert_eq!(listing(h), before, "{typed}");
    }
    assert_eq!(std::fs::read(h.join("taken.pdf")).unwrap(), b"keep me");
    assert!(!h.join("nowhere").exists());
}

#[test]
fn s_on_a_name_with_a_path_in_it_prefills_only_the_cleaned_name() {
    let mut scene = scene(&[], (160, 45), "");
    store_described_file(
        &scene,
        PDF,
        "application/pdf",
        "../../.ssh/id\u{202e}rsa.pdf",
        "key",
    );
    drive(
        &mut scene.state,
        &scene.store,
        [Msg::Reloaded(Box::new(
            noted_tui::app::snapshot(&scene.store).unwrap(),
        ))],
    );
    keys(&mut scene, "\t\t\tjs");
    let frame = text(&scene);
    assert!(frame.contains("./idrsa.pdf"), "{frame}");
    assert!(!frame.contains(".ssh"), "{frame}");
}

#[test]
fn s_saves_the_typed_path_as_a_job_with_the_hash_of_the_row() {
    let mut scene = scene(&[("notes.txt", TEXT)], (160, 45), "\t\t\tj");
    let blob = blob_of(&scene, "notes.txt");
    keys(&mut scene, "s");
    let effects = keys(&mut scene, "\n");
    assert_eq!(
        effects,
        [Effect::Job(Job::SaveBlob(
            blob,
            PathBuf::from("./notes.txt")
        ))]
    );
}

#[test]
fn o_shows_the_verified_preview_of_a_text_and_a_message_for_a_pdf() {
    let mut scene = scene(
        &[("report.pdf", PDF), ("notes.txt", TEXT)],
        (160, 45),
        "\t\t\tj",
    );
    let effects = keys(&mut scene, "o");
    assert!(effects.is_empty());
    assert_eq!(
        message(&scene),
        (
            false,
            format!("PDF, {} bytes: O opens it, s saves a copy", PDF.len())
        )
    );
    keys(&mut scene, "j");
    let effects = keys(&mut scene, "o");
    let [Effect::Job(job @ Job::OpenBlob { .. })] = effects.as_slice() else {
        panic!("{effects:?}")
    };
    let (mut worker, _) = jobs(&scene.store, None, None);
    let answer = run(&mut worker, job.clone());
    assert!(drive(&mut scene.state, &scene.store, [answer]).is_empty());
    let frame = text(&scene);
    assert!(frame.contains("some bytes"), "{frame}");
}

#[test]
fn d_asks_by_the_files_own_words_and_the_blob_stays() {
    let mut scene = scene(&[("notes.txt", TEXT)], (160, 45), "\t\t\tj");
    let blob = blob_of(&scene, "notes.txt");
    keys(&mut scene, "d");
    assert!(text(&scene).contains("remove file notes.txt? The file stays in the store."));
    keys(&mut scene, "y");
    assert!(resources_of(&scene).iter().all(|r| r.file.is_none()));
    assert!(scene.store.has_blob(&blob));
    assert!(scene.store.blob_meta(&blob).unwrap().is_some());
}

fn missing_bytes_scene(size: (u16, u16)) -> (Scene, Hash) {
    let mut scene = scene(&[("report.pdf", PDF)], size, "");
    let blob = blob_of(&scene, "report.pdf");
    std::fs::remove_file(blob_file(&scene.store, &blob)).unwrap();
    drive(
        &mut scene.state,
        &scene.store,
        [Msg::Reloaded(Box::new(
            noted_tui::app::snapshot(&scene.store).unwrap(),
        ))],
    );
    keys(&mut scene, "\t\t\tj");
    (scene, blob)
}

#[test]
fn a_file_whose_bytes_are_missing_is_listed_as_not_here_yet_and_only_its_description_keys_wait() {
    let (mut scene, blob) = missing_bytes_scene((160, 45));
    let frame = text(&scene);
    assert!(
        frame.contains(&format!(
            "› report.pdf (file PDF {} bytes, not here yet)",
            PDF.len()
        )),
        "{frame}"
    );
    // The description is present: the keys that need the bytes are offered.
    for action in [
        Action::Rename,
        Action::Delete,
        Action::Edit,
        Action::OpenLink,
        Action::OpenFile,
        Action::SetStatus,
    ] {
        assert!(views::item::offers(&scene.state, action), "{action:?}");
    }
    let (mut worker, launches) = jobs(&scene.store, None, None);
    let answer = run(&mut worker, open_job(keys(&mut scene, "O")));
    let Msg::BlobOpened {
        result: Err(said), ..
    } = answer
    else {
        panic!("{answer:?}")
    };
    assert!(said.starts_with("not here yet: "), "{said}");
    assert!(said.contains(&blob.to_string()), "{said}");
    assert!(launches.lock().unwrap().is_empty());
    let saved = run(
        &mut worker,
        Job::SaveBlob(blob, tempfile::tempdir().unwrap().path().join("x.pdf")),
    );
    let Msg::BlobSaved(Err(said)) = saved else {
        panic!("{saved:?}")
    };
    assert!(said.starts_with("not here yet: "), "{said}");
}

#[test]
fn a_file_without_a_description_offers_only_title_remove_and_note() {
    let (mut scene, blob) = missing_bytes_scene((160, 45));
    let meta = scene.store.dir().join(DocPath::blob_meta(&blob).as_str());
    std::fs::remove_file(meta).unwrap();
    drive(
        &mut scene.state,
        &scene.store,
        [Msg::Reloaded(Box::new(
            noted_tui::app::snapshot(&scene.store).unwrap(),
        ))],
    );
    let frame = text(&scene);
    assert!(
        frame.contains("› report.pdf (file, not here yet)"),
        "{frame}"
    );
    for (action, offered) in [
        (Action::Rename, true),
        (Action::Delete, true),
        (Action::Edit, true),
        (Action::Archive, false),
        (Action::OpenLink, false),
        (Action::OpenFile, false),
        (Action::SetStatus, false),
    ] {
        assert_eq!(
            views::item::offers(&scene.state, action),
            offered,
            "{action:?}"
        );
    }
    for k in ["o", "O", "s"] {
        assert!(keys(&mut scene, k).is_empty(), "{k}");
        assert!(!text(&scene).contains("save a copy as"), "{k}");
    }
}

fn observed(scene: &Scene) -> String {
    format!(
        "{}\n{:?}",
        text(scene),
        scene.state.shared.message.as_ref().map(|m| &m.text)
    )
}

#[test]
fn offers_is_exactly_what_a_key_does_on_every_kind_of_file() {
    use noted_tui::{
        ViewId,
        keymap::{self, Scope},
    };
    type Build = Box<dyn Fn() -> Scene>;
    let one = |name: &'static str, bytes: &'static [u8], script: &'static str| -> Build {
        Box::new(move || scene(&[(name, bytes)], (160, 45), script))
    };
    let scenes: Vec<(&str, Build)> = vec![
        ("pdf", one("report.pdf", PDF, "\t\t\tj")),
        ("text", one("notes.txt", TEXT, "\t\t\tj")),
        ("image", one("pic.png", b"\x89PNG\r\n\x1a\nxx", "\t\t\tj")),
        ("octet-stream", one("blob.bin", b"\x00\x01", "\t\t\tj")),
        ("html", one("page.html", b"<p>x</p>", "\t\t\tj")),
        (
            "pdf, compact",
            Box::new(|| scene(&[("a.pdf", PDF)], (80, 24), "\t\tj")),
        ),
        ("no file, link row", one("a.pdf", PDF, "\t\t\t")),
        ("no file, stages", one("a.pdf", PDF, "")),
        (
            "not here yet",
            Box::new(|| missing_bytes_scene((160, 45)).0),
        ),
    ];
    let mut tried = 0;
    let mut problems = vec![];
    for (name, build) in &scenes {
        let shown = build();
        let offered = available(&shown.state);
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
                let mut fresh = build();
                let before = observed(&fresh);
                let effects = noted_tui::app::update(&mut fresh.state, Msg::Key(event));
                let changed = observed(&fresh) != before || !effects.is_empty();
                tried += 1;
                let label = format!("{name}: {k} ({:?})", binding.action);
                if !listed && changed {
                    problems.push(format!("{label} is not offered but acts"));
                }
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
                if listed && !changed && !movement {
                    problems.push(format!("{label} is offered but does nothing"));
                }
            }
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    assert!(tried > 200, "{tried}");
}

#[test]
fn the_footer_of_every_resource_row_lists_what_acts_there_and_nothing_else() {
    let cases: [(&str, Scene, &[&str]); 2] = [
        (
            "file row",
            scene(&[("report.pdf", PDF)], (160, 45), "\t\t\tj"),
            &[
                "f attach",
                "a add link",
                "r title",
                "O open",
                "s save",
                "o show",
                "e note",
                "d remove",
            ],
        ),
        (
            "link row",
            scene(&[("report.pdf", PDF)], (160, 45), "\t\t\t"),
            &[
                "a add", "f attach", "r edit", "d remove", "e note", "o open",
            ],
        ),
    ];
    for (name, scene, listed) in cases {
        let frame = text(&scene);
        let footer = frame
            .lines()
            .find(|line| line.contains("? help"))
            .unwrap_or_else(|| panic!("{name}\n{frame}"));
        let entries: Vec<&str> = footer.split(" · ").map(str::trim).collect();
        for want in listed {
            assert!(entries.contains(want), "{name}: {want}\n{footer}");
        }
        // Every key of the footer is one that `offers` accepts and Help lists.
        let offered = available(&scene.state);
        for entry in &entries {
            let key = entry.split(' ').next().unwrap();
            if matches!(key, ":" | "?" | "tab") {
                continue;
            }
            assert!(
                offered
                    .iter()
                    .any(|binding| binding.keys.split(' ').any(|k| k == key)),
                "{name}: {entry} is in the footer but not offered\n{footer}"
            );
        }
    }
}

#[test]
fn update_does_not_touch_the_file_system_for_f_o_or_s() {
    let mut scene = scene(&[("report.pdf", PDF)], (160, 45), "\t\t\tj");
    let before = documents(&scene.store);
    let home_before: Vec<_> = std::fs::read_dir(scene.sources.path())
        .unwrap()
        .flatten()
        .map(|e| e.file_name())
        .collect();
    keys(&mut scene, "f/definitely/not/here.pdf\n");
    keys(&mut scene, "\x1b");
    keys(&mut scene, "s\x1b");
    assert_eq!(documents(&scene.store), before);
    let after: Vec<_> = std::fs::read_dir(scene.sources.path())
        .unwrap()
        .flatten()
        .map(|e| e.file_name())
        .collect();
    assert_eq!(home_before, after);
}

/// The Details panel says when the item changed, which is when the test attached the files.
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

fn frames(name: &str, files: &[(&str, &[u8])], script: &str, out: &mut String) {
    for (w, h) in [(160, 45), (120, 40)] {
        for mode in ["colour", "plain", "ascii"] {
            if mode != "colour" && (w, h) != (160, 45) {
                continue;
            }
            let mut scene = scene(files, (w, h), script);
            scene.state.shared.theme.ascii = mode == "ascii";
            scene.state.shared.theme.no_color = mode == "plain";
            let frame = render_to_string(&scene.state, w, h);
            let styles = render_styled(&scene.state, w, h);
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
            out.push_str(&format!("{context}\n{}\n", stable(&frame)));
        }
    }
}

#[test]
fn item_files_frames() {
    let files: &[(&str, &[u8])] = &[
        ("Budget 2027.pdf", PDF),
        ("notes.txt", TEXT),
        ("blob.bin", b"\x00\x01\x02"),
    ];
    let mut out = String::new();
    frames("resources", files, "\t\t\tj", &mut out);
    frames("text row", files, "\t\t\tjj", &mut out);
    frames(
        "path prompt",
        files,
        "\t\t\tjf~/Downloads/Budget 2028.pdf",
        &mut out,
    );
    frames(
        "title prompt",
        files,
        "\t\t\tjf~/Downloads/a.pdf\n",
        &mut out,
    );
    frames("save prompt", files, "\t\t\tjs", &mut out);
    frames("remove prompt", files, "\t\t\tjd", &mut out);
    frames("pdf message", files, "\t\t\tjo", &mut out);
    frames("binary message", files, "\t\t\tjjjo", &mut out);
    insta::assert_snapshot!("item_files_frames", out);
}

#[test]
fn item_files_not_here_yet_frames() {
    let mut out = String::new();
    for (w, h) in [(160, 45), (120, 40)] {
        let (mut scene, blob) = missing_bytes_scene((w, h));
        out.push_str(&format!(
            "described {w}x{h}\n{}\n\n",
            stable(&render_to_string(&scene.state, w, h))
        ));
        let meta = scene.store.dir().join(DocPath::blob_meta(&blob).as_str());
        std::fs::remove_file(meta).unwrap();
        drive(
            &mut scene.state,
            &scene.store,
            [Msg::Reloaded(Box::new(
                noted_tui::app::snapshot(&scene.store).unwrap(),
            ))],
        );
        out.push_str(&format!(
            "no description {w}x{h}\n{}\n\n",
            stable(&render_to_string(&scene.state, w, h))
        ));
    }
    insta::assert_snapshot!("item_files_not_here_yet_frames", out);
}
