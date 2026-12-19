//! File resources through the public ops: `import_file`, `seal_file`, `attach_file`, the names
//! and media types of §4.6, and the refusals of `edit_resource` and `set_archive` for a file
//! (`docs/DESIGN.md` §5.4 "Resources (v1.3)", §11 case WP-146).

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use noted_core::limits::{
    FILE_HEAD_BYTES, MAX_BLOB_BYTES, MAX_FILE_EXT_BYTES, MAX_FILE_NAME_BYTES, MAX_TITLE_CHARS,
};
use noted_core::ops::{self, OpError, ResourcePatch, StoredFile, clean_file_name, media_type_for};
use noted_core::{BlobMeta, DocPath, Expect, Hash, Item, ItemId, Store, StoreError};
use proptest::prelude::*;
use tempfile::TempDir;

const ACTOR: &str = "file-test";
const LOVELACE: &str = "01M9SY6DNVZS8JAG15ZS5YMNRZ";
const CHAPTER: &str = "01M9FFQXW3BXVFA0N05TY65W3N";
const PLAIN: &str = "j2v6ys";
const ARCHIVED: &str = "r8c1dn";

type Files = BTreeMap<PathBuf, Vec<u8>>;

// Every file of the store, the journal and the lock files included.
fn files(root: &Path) -> Files {
    fn walk(root: &Path, sub: &Path, out: &mut Files) {
        for entry in fs::read_dir(root.join(sub)).unwrap() {
            let entry = entry.unwrap();
            let rel = sub.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                walk(root, &rel, out);
            } else {
                out.insert(rel, fs::read(entry.path()).unwrap());
            }
        }
    }
    let mut out = Files::new();
    walk(root, Path::new(""), &mut out);
    out
}

fn fixture(name: &str) -> (TempDir, Store) {
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name);
    let dir = tempfile::tempdir().unwrap();
    for (rel, bytes) in files(&source) {
        let dest = dir.path().join(rel);
        fs::create_dir_all(dest.parent().unwrap()).unwrap();
        fs::write(dest, bytes).unwrap();
    }
    let store = Store::open(dir.path()).unwrap();
    (dir, store)
}

fn id(s: &str) -> ItemId {
    s.parse().unwrap()
}

fn seen(s: &Store, id: &ItemId) -> Expect {
    Expect::Hash(ops::load_item(s, id).unwrap().1)
}

fn item(s: &Store, id: &ItemId) -> Item {
    ops::load_item(s, id).unwrap().0
}

// The synced files whose bytes differ, appear or vanish (the device state is not listed).
fn changed(before: &Files, after: &Files) -> Vec<String> {
    before
        .keys()
        .chain(after.keys())
        .filter(|p| !p.starts_with(".noted") && before.get(*p) != after.get(*p))
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn blob_file(hash: &Hash) -> String {
    Path::new(DocPath::blob_meta(hash).as_str())
        .with_extension("")
        .to_string_lossy()
        .replace('\\', "/")
}

fn invalid_keys(error: OpError) -> Vec<String> {
    match error {
        OpError::Invalid(problems) => problems.into_iter().map(|p| p.key).collect(),
        other => panic!("expected Invalid, got {other}"),
    }
}

fn invalid_message(error: &OpError) -> String {
    match error {
        OpError::Invalid(problems) => problems
            .iter()
            .map(|p| format!("{}: {}", p.key, p.message))
            .collect::<Vec<_>>()
            .join("; "),
        other => panic!("expected Invalid, got {other}"),
    }
}

fn external(dir: &TempDir, name: &str, bytes: &[u8]) -> PathBuf {
    let path = dir.path().join(name);
    fs::write(&path, bytes).unwrap();
    path
}

// How many files under `blobs/` are blobs, descriptions or something else (a temporary file).
fn blob_census(root: &Path) -> (usize, usize, usize) {
    let (mut bytes, mut descriptions, mut other) = (0, 0, 0);
    for path in files(root).keys().filter(|p| p.starts_with("blobs")) {
        match path.extension().and_then(|e| e.to_str()) {
            Some("json") => descriptions += 1,
            _ if path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.len() == 64 && n.bytes().all(|b| b.is_ascii_hexdigit())) =>
            {
                bytes += 1
            }
            _ => other += 1,
        }
    }
    (bytes, descriptions, other)
}

// A refused import writes nothing and leaves no temporary file in the store.
fn refused_import(s: &Store, path: &Path) -> OpError {
    let before = files(s.dir());
    let error = ops::import_file(s, path).unwrap_err();
    assert_eq!(files(s.dir()), before, "a refusal wrote files: {error}");
    error
}

#[test]
fn import_file_stores_the_blob_of_the_sha256_and_its_description() {
    let (_dir, s) = fixture("store-basic");
    let outside = tempfile::tempdir().unwrap();
    let before = files(s.dir());

    // The SHA-256 test vector of "abc", so that the hash is not computed by the code under test.
    let path = external(&outside, "abc.txt", b"abc");
    let stored = ops::import_file(&s, &path).unwrap();
    let hash: Hash = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        .parse()
        .unwrap();
    assert_eq!(
        stored,
        StoredFile {
            blob: hash,
            size: 3,
            media_type: "text/plain".into(),
            file_name: "abc.txt".into(),
        }
    );
    let mut bytes = String::new();
    std::io::Read::read_to_string(&mut s.open_blob(&hash).unwrap().unwrap(), &mut bytes).unwrap();
    assert_eq!(bytes, "abc");
    assert_eq!(
        s.blob_meta(&hash).unwrap().unwrap(),
        BlobMeta {
            schema: 1,
            sha256: hash,
            size: 3,
            media_type: "text/plain".into(),
            file_name: Some("abc.txt".into()),
        }
    );
    let mut expected = vec![
        DocPath::blob_meta(&hash).as_str().to_owned(),
        blob_file(&hash),
    ];
    expected.sort();
    assert_eq!(changed(&before, &files(s.dir())), expected);
    assert_eq!(
        blob_census(s.dir()),
        (2, 2, 0),
        "the fixture's blob and this one"
    );

    // A longer file: the media type follows the name and the head.
    let body: Vec<u8> = b"%PDF-1.7\n"
        .iter()
        .copied()
        .chain((0..100_000u32).map(|n| (n % 251) as u8))
        .collect();
    let path = external(&outside, "  Quarterly\treport.PDF ", &body);
    let stored = ops::import_file(&s, &path).unwrap();
    assert_eq!(stored.blob, Hash::of(&body));
    assert_eq!(stored.size, body.len() as u64);
    assert_eq!(stored.media_type, "application/pdf");
    assert_eq!(stored.file_name, "Quarterly report.PDF");
    assert_eq!(
        s.blob_meta(&stored.blob).unwrap().unwrap().size,
        stored.size
    );

    // The bytes are the file's, in the store, whatever the head says.
    let path = external(&outside, "report.pdf", b"<html>not a pdf</html>");
    assert_eq!(
        ops::import_file(&s, &path).unwrap().media_type,
        "application/octet-stream"
    );
}

#[test]
fn import_file_refuses_a_missing_path_and_a_directory() {
    let (_dir, s) = fixture("store-basic");
    let outside = tempfile::tempdir().unwrap();

    let missing = outside.path().join("nothing-here.txt");
    let error = refused_import(&s, &missing);
    let message = invalid_message(&error);
    assert!(message.starts_with("file: "), "{message}");
    assert!(message.contains("nothing-here.txt"), "{message}");

    let directory = outside.path().join("a directory");
    fs::create_dir(&directory).unwrap();
    let error = refused_import(&s, &directory);
    assert_eq!(
        invalid_message(&error),
        format!("file: {} is not a regular file", directory.display())
    );
    assert_eq!(blob_census(s.dir()), (1, 1, 0));
}

#[cfg(unix)]
#[test]
fn import_file_refuses_a_fifo_and_does_not_hang() {
    let (_dir, s) = fixture("store-basic");
    let outside = tempfile::tempdir().unwrap();
    let fifo = outside.path().join("pipe");
    let made = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .expect("mkfifo is part of every Unix this is tested on");
    assert!(made.success());

    let before = files(s.dir());
    let store = s.clone();
    let path = fifo.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    // Opening a FIFO for reading blocks until a writer appears, so a regression would hang
    // here; the receiver gives up instead of the test run.
    std::thread::spawn(move || {
        let _ = tx.send(ops::import_file(&store, &path));
    });
    let error = rx
        .recv_timeout(std::time::Duration::from_secs(30))
        .expect("import_file waited for a writer of the FIFO")
        .unwrap_err();
    assert_eq!(
        invalid_message(&error),
        format!("file: {} is not a regular file", fifo.display())
    );
    assert_eq!(files(s.dir()), before);
}

#[test]
fn import_file_refuses_an_empty_file() {
    let (_dir, s) = fixture("store-basic");
    let outside = tempfile::tempdir().unwrap();
    let error = refused_import(&s, &external(&outside, "empty.txt", b""));
    assert_eq!(invalid_message(&error), "file: the file is empty");
    assert_eq!(blob_census(s.dir()), (1, 1, 0), "no temporary file is left");
}

#[test]
fn import_file_refuses_more_than_the_bound_on_its_size_before_it_reads_a_byte() {
    let (_dir, s) = fixture("store-basic");
    let outside = tempfile::tempdir().unwrap();
    let path = outside.path().join("big.bin");
    let big = fs::File::create(&path).unwrap();
    big.set_len(MAX_BLOB_BYTES + 1).unwrap();
    drop(big);

    let error = refused_import(&s, &path);
    assert!(
        matches!(
            error,
            OpError::Store(StoreError::TooLarge { limit }) if limit == MAX_BLOB_BYTES
        ),
        "{error}"
    );

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // Nobody can read this file: the size is judged from its metadata, not from a read.
        fs::set_permissions(&path, fs::Permissions::from_mode(0o0)).unwrap();
        let readable = fs::File::open(&path).is_ok();
        let error = refused_import(&s, &path);
        if !readable {
            assert!(
                matches!(error, OpError::Store(StoreError::TooLarge { .. })),
                "{error}"
            );
        }
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    }
    fs::remove_file(&path).unwrap();

    // The bound itself is allowed (a sparse file of zeros, which the store hashes).
    let exact = outside.path().join("exact.bin");
    let file = fs::File::create(&exact).unwrap();
    file.set_len(MAX_BLOB_BYTES).unwrap();
    drop(file);
    let stored = ops::import_file(&s, &exact).unwrap();
    assert_eq!(stored.size, MAX_BLOB_BYTES);
    fs::remove_file(&exact).unwrap();
}

#[cfg(unix)]
#[test]
fn import_file_reports_an_unreadable_file_with_the_systems_reason() {
    use std::os::unix::fs::PermissionsExt;
    let (_dir, s) = fixture("store-basic");
    let outside = tempfile::tempdir().unwrap();
    let path = external(&outside, "secret.txt", b"text");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o0)).unwrap();
    if fs::File::open(&path).is_ok() {
        return; // a process that can read anything: nothing to refuse
    }
    let error = refused_import(&s, &path);
    let message = invalid_message(&error);
    assert!(message.starts_with("file: "), "{message}");
    assert!(message.contains("secret.txt"), "{message}");
    assert!(
        message.to_lowercase().contains("permission denied"),
        "{message}"
    );
}

#[test]
fn a_symlink_to_a_regular_file_is_followed() {
    #[cfg(unix)]
    {
        let (_dir, s) = fixture("store-basic");
        let outside = tempfile::tempdir().unwrap();
        let target = external(&outside, "target.txt", b"abc");
        let link = outside.path().join("link.md");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let stored = ops::import_file(&s, &link).unwrap();
        assert_eq!(stored.file_name, "link.md");
        assert_eq!(stored.media_type, "text/markdown");
        assert_eq!(stored.size, 3);
    }
}

fn stored(s: &Store, outside: &TempDir, name: &str, bytes: &[u8]) -> StoredFile {
    ops::import_file(s, &external(outside, name, bytes)).unwrap()
}

#[test]
fn attach_file_adds_the_resource_in_one_write_of_the_item() {
    let (_dir, s) = fixture("store-v12");
    let outside = tempfile::tempdir().unwrap();
    let lovelace = id("01M8RQKSEG0000000000000002");
    let file = stored(&s, &outside, "Kickoff slides.pptx", b"PK\x03\x04 pretend");
    let before = files(s.dir());
    let head = s.plan_head().unwrap();
    let old = item(&s, &lovelace);

    let (rid, change) =
        ops::attach_file(&s, &lovelace, &file, None, seen(&s, &lovelace), ACTOR).unwrap();

    let after = files(s.dir());
    assert_eq!(
        changed(&before, &after),
        [DocPath::item(&lovelace).as_str().to_owned()],
        "the item alone, and no event line"
    );
    let page = s.changes_since(head, 10).unwrap();
    assert_eq!(page.changes, std::slice::from_ref(&change));
    assert_eq!(change.actor, ACTOR);
    let now = item(&s, &lovelace);
    assert_eq!(now.validate(), []);
    assert_eq!(now.resources.len(), old.resources.len() + 1);
    let added = now.resource(&rid).unwrap();
    assert_eq!(added.file, Some(file.blob));
    assert_eq!(added.url, "");
    assert_eq!(added.title.as_deref(), Some("Kickoff slides.pptx"));
    assert_eq!(added.note, None);
    assert_eq!((added.archive, added.archived_at), (None, None));
    for resource in &old.resources {
        assert_eq!(now.resource(&resource.id), Some(resource));
    }
    assert_eq!(s.config().unwrap().schema, 2, "a schema 2 store stays");
}

#[test]
fn attach_file_takes_the_given_title_and_checks_it() {
    let (_dir, s) = fixture("store-basic");
    let outside = tempfile::tempdir().unwrap();
    let lovelace = id(LOVELACE);
    let file = stored(&s, &outside, "a.txt", b"text");

    let (rid, _) = ops::attach_file(
        &s,
        &lovelace,
        &file,
        Some("The minutes".into()),
        seen(&s, &lovelace),
        ACTOR,
    )
    .unwrap();
    assert_eq!(
        item(&s, &lovelace).resource(&rid).unwrap().title.as_deref(),
        Some("The minutes")
    );
    // An empty title is none: the file's name is used.
    let (rid, _) = ops::attach_file(
        &s,
        &lovelace,
        &file,
        Some("  ".into()),
        seen(&s, &lovelace),
        ACTOR,
    )
    .unwrap();
    assert_eq!(
        item(&s, &lovelace).resource(&rid).unwrap().title.as_deref(),
        Some("a.txt")
    );

    let n = item(&s, &lovelace).resources.len();
    for (title, what) in [
        ("x".repeat(MAX_TITLE_CHARS + 1), "201 characters"),
        ("two\nlines".to_owned(), "a line feed"),
        ("two\r\nlines".to_owned(), "a CR LF pair"),
    ] {
        let before = files(s.dir());
        let error = ops::attach_file(
            &s,
            &lovelace,
            &file,
            Some(title),
            seen(&s, &lovelace),
            ACTOR,
        )
        .unwrap_err();
        assert_eq!(
            invalid_keys(error),
            [format!("resources[{n}].title")],
            "{what}"
        );
        assert_eq!(files(s.dir()), before, "{what}: nothing is written");
    }
    // The longest title is allowed.
    ops::attach_file(
        &s,
        &lovelace,
        &file,
        Some("y".repeat(MAX_TITLE_CHARS)),
        seen(&s, &lovelace),
        ACTOR,
    )
    .unwrap();
}

#[test]
fn attach_file_of_a_blob_that_is_not_in_the_store_is_invalid() {
    let (_dir, s) = fixture("store-basic");
    let lovelace = id(LOVELACE);
    let absent = StoredFile {
        blob: Hash::of(b"never stored"),
        size: 12,
        media_type: "text/plain".into(),
        file_name: "never.txt".into(),
    };
    let before = files(s.dir());
    let error =
        ops::attach_file(&s, &lovelace, &absent, None, seen(&s, &lovelace), ACTOR).unwrap_err();
    assert_eq!(invalid_keys(error), ["file"]);
    assert_eq!(files(s.dir()), before);
    assert_eq!(
        s.config().unwrap().schema,
        1,
        "the store is not raised either"
    );
}

#[test]
fn attach_file_to_an_unknown_item_is_not_found_and_writes_nothing() {
    let (_dir, s) = fixture("store-basic");
    let outside = tempfile::tempdir().unwrap();
    let file = stored(&s, &outside, "a.txt", b"text");
    let before = files(s.dir());
    let error = ops::attach_file(
        &s,
        &id("01M9ZZZZZZZZZZZZZZZZZZZZZZ"),
        &file,
        None,
        Expect::Any,
        ACTOR,
    )
    .unwrap_err();
    assert!(matches!(error, OpError::NotFound(_)), "{error}");
    assert_eq!(files(s.dir()), before);
}

#[test]
fn a_stale_attach_leaves_the_item_and_keeps_the_blob_and_a_retry_finds_it() {
    let (_dir, s) = fixture("store-basic");
    let outside = tempfile::tempdir().unwrap();
    let lovelace = id(LOVELACE);
    let seen_hash = seen(&s, &lovelace);
    let file = stored(&s, &outside, "notes.txt", b"the same bytes");
    ops::set_resource_note(
        &s,
        &lovelace,
        PLAIN,
        Some("changed meanwhile".into()),
        seen_hash,
        ACTOR,
    )
    .unwrap();

    let before = files(s.dir());
    let error = ops::attach_file(&s, &lovelace, &file, None, seen_hash, ACTOR).unwrap_err();
    assert!(error.is_stale(), "{error}");
    assert!(matches!(
        error,
        OpError::Store(StoreError::Stale { ref path, current: Some(_) })
            if *path == DocPath::item(&lovelace)
    ));
    assert_eq!(
        files(s.dir()),
        before,
        "the item, the blob and the description"
    );
    assert!(s.has_blob(&file.blob));
    assert_eq!(s.blob_meta(&file.blob).unwrap().unwrap().size, file.size);
    assert_eq!(
        s.config().unwrap().schema,
        1,
        "a refused write does not raise"
    );
    assert_eq!(blob_census(s.dir()), (2, 2, 0));

    // The second try: the same bytes are found, not stored again.
    let again = ops::import_file(&s, &outside.path().join("notes.txt")).unwrap();
    assert_eq!(again, file);
    let (rid, _) =
        ops::attach_file(&s, &lovelace, &file, None, seen(&s, &lovelace), ACTOR).unwrap();
    assert_eq!(
        item(&s, &lovelace).resource(&rid).unwrap().file,
        Some(file.blob)
    );
    assert_eq!(
        blob_census(s.dir()),
        (2, 2, 0),
        "blobs/ still holds one copy"
    );
}

#[test]
fn the_same_bytes_under_two_names_are_one_blob_with_the_first_name() {
    let (_dir, s) = fixture("store-basic");
    let outside = tempfile::tempdir().unwrap();
    let (lovelace, chapter) = (id(LOVELACE), id(CHAPTER));
    let bytes = b"one set of bytes, two uploads";

    let first = stored(&s, &outside, "first name.txt", bytes);
    // The second upload comes through a writer, as a web upload does.
    let mut writer = s.blob_writer().unwrap();
    writer.write_all(bytes).unwrap();
    let second = ops::seal_file(&s, writer, "dir/second name.bin", bytes).unwrap();

    assert_eq!(second.blob, first.blob);
    assert_eq!(second.size, first.size);
    assert_eq!(second.file_name, "second name.bin", "this upload's name");
    assert_eq!(first.file_name, "first name.txt");
    assert_eq!(
        second.media_type, "text/plain",
        "the stored description wins: .bin alone would be octet-stream"
    );
    let meta = s.blob_meta(&first.blob).unwrap().unwrap();
    assert_eq!(meta.file_name.as_deref(), Some("first name.txt"));
    assert_eq!(meta.media_type, "text/plain");
    assert_eq!(blob_census(s.dir()), (2, 2, 0));

    let (r1, _) =
        ops::attach_file(&s, &lovelace, &first, None, seen(&s, &lovelace), ACTOR).unwrap();
    let (r2, _) = ops::attach_file(&s, &chapter, &second, None, seen(&s, &chapter), ACTOR).unwrap();
    let one = item(&s, &lovelace);
    let two = item(&s, &chapter);
    assert_eq!(one.resource(&r1).unwrap().file, Some(first.blob));
    assert_eq!(two.resource(&r2).unwrap().file, Some(first.blob));
    assert_eq!(
        one.resource(&r1).unwrap().title.as_deref(),
        Some("first name.txt")
    );
    assert_eq!(
        two.resource(&r2).unwrap().title.as_deref(),
        Some("second name.bin")
    );

    // To the same item twice: one blob, two resources.
    let (r3, _) =
        ops::attach_file(&s, &lovelace, &first, None, seen(&s, &lovelace), ACTOR).unwrap();
    assert_ne!(r1, r3);
    let one = item(&s, &lovelace);
    assert_eq!(
        one.resources
            .iter()
            .filter(|r| r.file == Some(first.blob))
            .count(),
        2
    );
    assert_eq!(blob_census(s.dir()), (2, 2, 0));
}

#[test]
fn seal_file_refuses_zero_bytes_and_leaves_no_temporary_file() {
    let (_dir, s) = fixture("store-basic");
    let before = files(s.dir());
    let writer = s.blob_writer().unwrap();
    let error = ops::seal_file(&s, writer, "empty.txt", b"").unwrap_err();
    assert_eq!(invalid_message(&error), "file: the file is empty");
    assert_eq!(files(s.dir()), before);
}

#[test]
fn seal_file_refuses_more_than_the_bound_through_the_writer() {
    let (_dir, s) = fixture("store-basic");
    let before = files(s.dir());
    let mut writer = s.blob_writer().unwrap();
    let piece = vec![1u8; 1 << 20];
    let mut refused = false;
    for _ in 0..=(MAX_BLOB_BYTES >> 20) {
        if writer.write_all(&piece).is_err() {
            refused = true;
            break;
        }
    }
    assert!(refused, "the writer takes more than MAX_BLOB_BYTES");
    let error = ops::seal_file(&s, writer, "big.bin", &piece).unwrap_err();
    assert!(
        matches!(error, OpError::Store(StoreError::TooLarge { limit }) if limit == MAX_BLOB_BYTES),
        "{error}"
    );
    assert_eq!(files(s.dir()), before);
}

#[test]
fn remove_resource_of_a_file_leaves_the_blob() {
    let (_dir, s) = fixture("store-basic");
    let outside = tempfile::tempdir().unwrap();
    let lovelace = id(LOVELACE);
    let file = stored(&s, &outside, "notes.txt", b"kept bytes");
    let (rid, _) =
        ops::attach_file(&s, &lovelace, &file, None, seen(&s, &lovelace), ACTOR).unwrap();
    let before = files(s.dir());

    ops::remove_resource(&s, &lovelace, &rid, seen(&s, &lovelace), ACTOR).unwrap();

    let after = files(s.dir());
    assert_eq!(
        changed(&before, &after),
        [DocPath::item(&lovelace).as_str().to_owned()]
    );
    assert!(item(&s, &lovelace).resource(&rid).is_none());
    assert!(s.has_blob(&file.blob));
    assert!(s.blob_meta(&file.blob).unwrap().is_some());
    assert_eq!(blob_census(s.dir()), (2, 2, 0));
}

fn attached(s: &Store, name: &str) -> (ItemId, String, StoredFile, TempDir) {
    let outside = tempfile::tempdir().unwrap();
    let lovelace = id(LOVELACE);
    let file = stored(s, &outside, name, b"text bytes");
    let (rid, _) = ops::attach_file(s, &lovelace, &file, None, seen(s, &lovelace), ACTOR).unwrap();
    (lovelace, rid, file, outside)
}

fn patch(url: Option<&str>, title: Option<Option<&str>>) -> ResourcePatch {
    ResourcePatch {
        url: url.map(str::to_owned),
        title: title.map(|t| t.map(str::to_owned)),
    }
}

// Runs a refused edit, checks that no byte of the store changed and returns the error.
fn refused_edit(s: &Store, item: &ItemId, resource: &str, p: ResourcePatch) -> OpError {
    let before = files(s.dir());
    let expect = seen(s, item);
    let error = ops::edit_resource(s, item, resource, p, expect, ACTOR).unwrap_err();
    assert_eq!(files(s.dir()), before, "a refusal wrote files: {error}");
    error
}

#[test]
fn edit_resource_refuses_a_url_for_a_file_resource() {
    let (_dir, s) = fixture("store-basic");
    let (lovelace, rid, _, _outside) = attached(&s, "notes.txt");
    let n = item(&s, &lovelace).resources.len() - 1;
    for p in [
        patch(Some("https://example.org/x"), None),
        patch(Some("https://example.org/x"), Some(Some("fine"))),
        patch(Some(""), None),
    ] {
        let error = refused_edit(&s, &lovelace, &rid, p);
        assert_eq!(invalid_keys(error), [format!("resources[{n}].url")]);
    }
}

#[test]
fn edit_resource_refuses_to_remove_or_blank_the_title_of_a_file() {
    let (_dir, s) = fixture("store-basic");
    let (lovelace, rid, _, _outside) = attached(&s, "notes.txt");
    let n = item(&s, &lovelace).resources.len() - 1;
    for title in [None, Some(""), Some("  "), Some("\t")] {
        let error = refused_edit(&s, &lovelace, &rid, patch(None, Some(title)));
        assert_eq!(
            invalid_keys(error),
            [format!("resources[{n}].title")],
            "{title:?}"
        );
    }
    // A link may lose its title: the rule is the file's.
    let before = item(&s, &lovelace);
    assert_eq!(
        before.resource(&rid).unwrap().title.as_deref(),
        Some("notes.txt")
    );
}

#[test]
fn edit_resource_refuses_a_title_that_is_too_long_or_has_a_line_break() {
    let (_dir, s) = fixture("store-basic");
    let (lovelace, rid, _, _outside) = attached(&s, "notes.txt");
    let n = item(&s, &lovelace).resources.len() - 1;
    for title in [
        "x".repeat(MAX_TITLE_CHARS + 1),
        "a\nb".to_owned(),
        "a\r\nb".to_owned(),
    ] {
        for (resource, key) in [(rid.as_str(), n), (PLAIN, 1)] {
            let error = refused_edit(&s, &lovelace, resource, patch(None, Some(Some(&title))));
            assert_eq!(invalid_keys(error), [format!("resources[{key}].title")]);
        }
    }
}

#[test]
fn edit_resource_renames_a_file_resource_in_one_write_and_keeps_its_bytes() {
    let (_dir, s) = fixture("store-basic");
    let (lovelace, rid, file, _outside) = attached(&s, "notes.txt");
    let before = files(s.dir());
    let change = ops::edit_resource(
        &s,
        &lovelace,
        &rid,
        patch(None, Some(Some("Minutes of the kickoff"))),
        seen(&s, &lovelace),
        ACTOR,
    )
    .unwrap()
    .expect("a change");
    assert_eq!(change.path, DocPath::item(&lovelace));
    assert_eq!(
        changed(&before, &files(s.dir())),
        [DocPath::item(&lovelace).as_str().to_owned()]
    );
    let now = item(&s, &lovelace);
    let renamed = now.resource(&rid).unwrap();
    assert_eq!(renamed.title.as_deref(), Some("Minutes of the kickoff"));
    assert_eq!(renamed.file, Some(file.blob));
    assert_eq!(now.validate(), []);

    // The same title again, and an empty patch, write nothing.
    for p in [
        patch(None, Some(Some("Minutes of the kickoff"))),
        ResourcePatch::default(),
    ] {
        let before = files(s.dir());
        let result =
            ops::edit_resource(&s, &lovelace, &rid, p, seen(&s, &lovelace), ACTOR).unwrap();
        assert!(result.is_none());
        assert_eq!(files(s.dir()), before);
    }
}

#[test]
fn set_archive_refuses_a_file_resource() {
    let (_dir, s) = fixture("store-basic");
    let (lovelace, rid, file, _outside) = attached(&s, "notes.txt");
    let n = item(&s, &lovelace).resources.len() - 1;
    let before = files(s.dir());
    let expect = seen(&s, &lovelace);
    let error =
        ops::set_archive(&s, &lovelace, &rid, &file.blob, Some("t"), expect, ACTOR).unwrap_err();
    assert_eq!(invalid_keys(error), [format!("resources[{n}].archive")]);
    assert_eq!(files(s.dir()), before);
    // A link is archived as before.
    ops::set_archive(
        &s,
        &lovelace,
        PLAIN,
        &file.blob,
        None,
        seen(&s, &lovelace),
        ACTOR,
    )
    .unwrap();
    assert!(
        item(&s, &lovelace)
            .resource(PLAIN)
            .unwrap()
            .archive
            .is_some()
    );
    assert!(item(&s, &lovelace).resource(ARCHIVED).is_some());
}

#[test]
fn add_resource_and_the_other_ops_never_make_a_file() {
    let (_dir, s) = fixture("store-basic");
    let lovelace = id(LOVELACE);
    let (rid, _) = ops::add_resource(
        &s,
        &lovelace,
        ops::NewResource {
            url: "https://example.org/x".into(),
            title: None,
            note: None,
        },
        seen(&s, &lovelace),
        ACTOR,
    )
    .unwrap();
    assert_eq!(item(&s, &lovelace).resource(&rid).unwrap().file, None);
    assert_eq!(s.config().unwrap().schema, 1, "a link raises nothing");
}

// --- names and types (§4.6) ---

#[test]
fn clean_file_name_follows_the_rules_of_the_contract() {
    let two_byte = format!("{}.pdf", "é".repeat(148));
    assert_eq!(two_byte.len(), 300);
    let expected_cut = format!("{}.pdf", "é".repeat(58));
    assert_eq!(expected_cut.len(), MAX_FILE_NAME_BYTES);
    let cases: Vec<(String, String)> = vec![
        ("../../etc/passwd".into(), "passwd".into()),
        ("C:\\temp\\a.pdf".into(), "a.pdf".into()),
        ("a/b\\c".into(), "c".into()),
        ("dir/".into(), "file".into()),
        ("a\0b".into(), "ab".into()),
        ("x\0\0.pdf".into(), "x.pdf".into()),
        ("a\nb".into(), "a b".into()),
        ("a\r\nb".into(), "a b".into()),
        ("a\tb\u{B}c\u{C}d".into(), "a b c d".into()),
        ("a\u{85}b\u{2028}c\u{2029}d".into(), "a b c d".into()),
        ("a  \t b".into(), "a b".into()),
        ("a\u{1}b\u{7f}c\u{9b}d".into(), "abcd".into()),
        ("a\u{202E}b".into(), "ab".into()),
        ("a\u{200B}b".into(), "ab".into()),
        ("a\u{FEFF}b".into(), "ab".into()),
        (
            "a\u{61C}b\u{200E}c\u{200F}d\u{2060}e\u{2066}f\u{2069}g\u{200C}h\u{200D}i".into(),
            "abcdefghi".into(),
        ),
        ("\u{202E}".into(), "file".into()),
        ("...".into(), "file".into()),
        (".".into(), "file".into()),
        ("".into(), "file".into()),
        ("   ".into(), "file".into()),
        (" \t\n ".into(), "file".into()),
        ("  .. a . b ..  ".into(), "a . b".into()),
        (".hidden".into(), "hidden".into()),
        ("archive.tar.gz".into(), "archive.tar.gz".into()),
        ("Kickoff slides.pptx".into(), "Kickoff slides.pptx".into()),
        ("naïve – 日本語.txt".into(), "naïve – 日本語.txt".into()),
        (two_byte, expected_cut),
        ("é".repeat(150), "é".repeat(60)),
        (
            format!("{}.{}", "a".repeat(200), "b".repeat(20)),
            "a".repeat(120),
        ),
        (
            format!("{}.md", "a".repeat(300)),
            format!("{}.md", "a".repeat(117)),
        ),
        (
            format!("{}..{}", "a".repeat(118), "b".repeat(50)),
            "a".repeat(118),
        ),
        (
            format!("{} {}.pdf", "a".repeat(115), "b".repeat(30)),
            format!("{}.pdf", "a".repeat(115)),
        ),
    ];
    for (raw, want) in cases {
        let got = clean_file_name(&raw);
        assert_eq!(got, want, "{raw:?}");
        assert_eq!(clean_file_name(&got), got, "not idempotent: {raw:?}");
        assert!(got.len() <= MAX_FILE_NAME_BYTES, "{raw:?}");
    }
    const { assert!(MAX_FILE_EXT_BYTES == 16 && MAX_FILE_NAME_BYTES == 120) };
}

fn forbidden(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '/' | '\\'
                | '\u{200E}'
                | '\u{200F}'
                | '\u{061C}'
                | '\u{202A}'..='\u{202E}'
                | '\u{2066}'..='\u{2069}'
                | '\u{200B}'..='\u{200D}'
                | '\u{2060}'
                | '\u{FEFF}'
        )
}

fn check_clean(raw: &str) -> Result<(), TestCaseError> {
    let got = clean_file_name(raw);
    prop_assert!(!got.is_empty(), "{raw:?}");
    prop_assert!(
        got.len() <= MAX_FILE_NAME_BYTES,
        "{raw:?} gave {} bytes",
        got.len()
    );
    prop_assert!(!got.chars().any(forbidden), "{raw:?} gave {got:?}");
    prop_assert!(!got.contains("  "), "{got:?}");
    prop_assert!(!got.starts_with([' ', '.']) || got == "file", "{got:?}");
    prop_assert!(!got.ends_with([' ', '.']), "{got:?}");
    prop_assert_eq!(clean_file_name(&got), got, "{:?}", raw);
    Ok(())
}

proptest! {
    #[test]
    fn clean_file_name_is_idempotent_short_and_free_of_separators_and_controls(
        raw in any::<String>()
    ) {
        check_clean(&raw)?;
    }

    #[test]
    fn clean_file_name_holds_for_strings_made_of_the_awkward_characters(
        parts in prop::collection::vec(
            prop::sample::select(vec![
                "a", "é", "日", ".", " ", "  ", "/", "\\", "\n", "\r\n", "\t", "\0", "\u{7f}",
                "\u{85}", "\u{2028}", "\u{202E}", "\u{200B}", "\u{FEFF}", "\u{61C}", "..",
                ".pdf", "-", "\u{a0}", "\u{1F600}", "abcdefghij",
            ]),
            0..80,
        )
    ) {
        check_clean(&parts.concat())?;
    }
}

const PDF: &[u8] = b"%PDF-1.7\n";
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";
const JPEG: &[u8] = b"\xFF\xD8\xFF\xE0\0\x10JFIF";
const WEBP: &[u8] = b"RIFF\x24\0\0\0WEBPVP8 ";

#[test]
fn media_type_for_gives_each_row_of_the_table() {
    let text = b"plain text, no NUL";
    let rows: &[(&str, &[u8], &str)] = &[
        ("x.pdf", PDF, "application/pdf"),
        ("x.png", PNG, "image/png"),
        ("x.jpg", JPEG, "image/jpeg"),
        ("x.jpeg", JPEG, "image/jpeg"),
        ("x.gif", b"GIF87a\x01\0", "image/gif"),
        ("x.gif", b"GIF89a\x01\0", "image/gif"),
        ("x.webp", WEBP, "image/webp"),
        (
            "x.svg",
            b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>",
            "image/svg+xml",
        ),
        ("x.txt", text, "text/plain"),
        ("x.md", text, "text/markdown"),
        ("x.markdown", text, "text/markdown"),
        ("x.csv", text, "text/csv"),
        ("x.json", b"{}", "application/json"),
        ("x.html", b"<p>", "text/html"),
        ("x.htm", b"<p>", "text/html"),
        ("x.xml", b"<a/>", "application/xml"),
        (
            "x.ppt",
            b"\xD0\xCF\x11\xE0",
            "application/vnd.ms-powerpoint",
        ),
        (
            "x.pptx",
            b"PK\x03\x04",
            "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        ),
        (
            "x.odp",
            b"PK\x03\x04",
            "application/vnd.oasis.opendocument.presentation",
        ),
        ("x.key", b"PK\x03\x04", "application/vnd.apple.keynote"),
        ("x.doc", b"\xD0\xCF\x11\xE0", "application/msword"),
        (
            "x.docx",
            b"PK\x03\x04",
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        ),
        (
            "x.odt",
            b"PK\x03\x04",
            "application/vnd.oasis.opendocument.text",
        ),
        ("x.xls", b"\xD0\xCF\x11\xE0", "application/vnd.ms-excel"),
        (
            "x.xlsx",
            b"PK\x03\x04",
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        ),
        (
            "x.ods",
            b"PK\x03\x04",
            "application/vnd.oasis.opendocument.spreadsheet",
        ),
        ("x.zip", b"PK\x03\x04", "application/zip"),
        ("x.gz", b"\x1f\x8b\x08", "application/gzip"),
        ("x.tgz", b"\x1f\x8b\x08", "application/gzip"),
        ("x.exe", b"MZ", "application/octet-stream"),
        ("x.bin", b"\0\0", "application/octet-stream"),
        ("x", text, "application/octet-stream"),
        ("", text, "application/octet-stream"),
        ("x.", text, "application/octet-stream"),
        ("archive.tar.gz", b"\x1f\x8b\x08", "application/gzip"),
    ];
    for (name, head, want) in rows {
        assert_eq!(media_type_for(name, head), *want, "{name}");
    }
}

#[test]
fn media_type_for_falls_back_when_the_first_bytes_disagree() {
    let octet = "application/octet-stream";
    for (name, head) in [
        ("x.pdf", b"<html>".as_slice()),
        ("x.pdf", b""),
        ("x.pdf", b"%PDF"),
        ("x.png", JPEG),
        ("x.png", PDF),
        ("x.jpg", PNG),
        ("x.jpeg", b"\xFF\xD8"),
        ("x.gif", b"GIF88a"),
        ("x.webp", b"RIFF\x24\0\0\0WAVEfmt "),
        ("x.webp", b"RIFF\x24\0\0\0WEB"),
        ("x.txt", b"a\0b"),
        ("x.md", b"\0"),
        ("x.csv", b"1,2\0"),
        ("x.html", b"<p>\0</p>"),
    ] {
        assert_eq!(media_type_for(name, head), octet, "{name} {head:?}");
    }
    // Nothing else is sniffed: a NUL in JSON, SVG or an office file changes nothing.
    assert_eq!(media_type_for("x.json", b"{\0}"), "application/json");
    assert_eq!(media_type_for("x.svg", b"<svg\0/>"), "image/svg+xml");
    assert_eq!(media_type_for("x.xml", b"<a\0/>"), "application/xml");
    assert_eq!(media_type_for("x.zip", b"\0\0"), "application/zip");
    // A NUL beyond the first FILE_HEAD_BYTES is not looked for.
    let mut long = vec![b'a'; FILE_HEAD_BYTES];
    long.push(0);
    assert_eq!(media_type_for("x.txt", &long), "text/plain");
    long[FILE_HEAD_BYTES - 1] = 0;
    assert_eq!(media_type_for("x.txt", &long), "application/octet-stream");
}

#[test]
fn media_type_for_is_the_same_for_upper_and_lower_case_extensions() {
    for (lower, head) in [
        ("x.pdf", PDF),
        ("x.png", PNG),
        ("x.jpg", JPEG),
        ("x.webp", WEBP),
        ("x.svg", b"<svg/>"),
        ("x.txt", b"text"),
        ("x.pptx", b"PK\x03\x04"),
        ("x.tgz", b"\x1f\x8b"),
        ("x.unknown", b"?"),
    ] {
        let upper = lower.to_ascii_uppercase();
        let mixed = format!("x.{}", {
            let ext = &lower[2..];
            let (a, b) = ext.split_at(1);
            format!("{}{b}", a.to_ascii_uppercase())
        });
        assert_eq!(
            media_type_for(lower, head),
            media_type_for(&upper, head),
            "{lower}"
        );
        assert_eq!(
            media_type_for(lower, head),
            media_type_for(&mixed, head),
            "{mixed}"
        );
    }
    assert_eq!(
        media_type_for("X.PDF", b"<html>"),
        "application/octet-stream"
    );
}
