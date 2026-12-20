//! `noted attach`, `noted unlink` and what the other commands do with a file resource
//! (`docs/DESIGN.md` §6, §11 "WP-148, the CLI").

use serde_json::Value;
use std::{collections::BTreeMap, fs, path::Path, process::Command};

use noted_core::limits::MAX_BLOB_BYTES;

const T1: &str = "01M8RQKSEG0000000000000002";
const PDF: &[u8] = b"%PDF-1.4\nnot a real document, only its first bytes matter\n";

fn fixture(name: &str) -> tempfile::TempDir {
    fn copy(src: &Path, dst: &Path) {
        for entry in fs::read_dir(src).unwrap() {
            let entry = entry.unwrap();
            let dest = dst.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                fs::create_dir(&dest).unwrap();
                copy(&entry.path(), &dest);
            } else {
                fs::copy(entry.path(), dest).unwrap();
            }
        }
    }
    let dir = tempfile::tempdir().unwrap();
    copy(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures")
            .join(name),
        dir.path(),
    );
    dir
}

fn command(dir: &Path, args: &[&str]) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_noted"));
    cmd.current_dir(dir)
        .env_remove("NOTED_STORE")
        .env("HOME", dir)
        .env("XDG_CONFIG_HOME", dir.join("config"))
        .args(args);
    cmd
}

/// Runs a command and returns (code, stdout, stderr).
fn run(dir: &Path, args: &[&str]) -> (i32, String, String) {
    let out = command(dir, args).output().unwrap();
    (
        out.status.code().unwrap(),
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

fn ok(dir: &Path, args: &[&str]) -> String {
    let (code, stdout, stderr) = run(dir, args);
    assert_eq!(code, 0, "{args:?}: {stdout}\n{stderr}");
    stdout
}

/// A store that `noted init` made, with one item; returns the store directory and the item.
fn empty_store() -> (tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    ok(dir.path(), &["init"]);
    let id = ok(dir.path(), &["add", "Item"]).trim().to_owned();
    (dir, id)
}

/// Every file of the store except `.noted/`, with its bytes.
fn docs(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path
                .strip_prefix(root)
                .unwrap()
                .to_str()
                .unwrap()
                .to_owned();
            if name == ".noted" || name == "config" {
                continue;
            }
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                out.insert(name, fs::read(&path).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

fn write_pdf(dir: &Path, name: &str) -> std::path::PathBuf {
    let path = dir.join(name);
    fs::write(&path, PDF).unwrap();
    path
}

fn resource_id(line: &str) -> String {
    line.strip_prefix("attached ")
        .and_then(|rest| rest.split(':').next())
        .unwrap_or_else(|| panic!("not an attach line: {line}"))
        .to_owned()
}

fn show_json(dir: &Path, id: &str) -> Value {
    serde_json::from_str(&ok(dir, &["show", id, "--json"])).unwrap()
}

fn blob_path(dir: &Path, hash: &str) -> std::path::PathBuf {
    let hex = hash.strip_prefix("sha256:").unwrap();
    dir.join("blobs").join(&hex[..2]).join(hex)
}

#[test]
fn attach_prints_the_line_of_the_design_and_title_sets_the_title() {
    let store = fixture("store-v12");
    let d = store.path();
    let files = tempfile::tempdir().unwrap();
    let pdf = write_pdf(files.path(), "Budget 2027.pdf");

    let line = ok(d, &["attach", T1, pdf.to_str().unwrap()]);
    assert_eq!(
        line.trim_end(),
        format!(
            "attached {}: Budget 2027.pdf (application/pdf, {} bytes)",
            resource_id(line.trim_end()),
            PDF.len()
        )
    );

    let named = ok(
        d,
        &["attach", T1, pdf.to_str().unwrap(), "--title", "The budget"],
    );
    assert!(
        named.starts_with("attached ") && named.contains(": The budget (application/pdf, "),
        "{named}"
    );
    let resources = show_json(d, T1)["resources"].clone();
    let titles: Vec<_> = resources
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r.get("file").is_some())
        .map(|r| r["title"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(titles, ["Budget 2027.pdf", "The budget"]);
    // One blob for both resources.
    let blobs: Vec<_> = resources
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r["file"].as_str())
        .collect();
    assert_eq!(blobs.len(), 2);
    assert_eq!(blobs[0], blobs[1]);
}

#[test]
fn quiet_attach_prints_nothing() {
    let (store, id) = empty_store();
    let files = tempfile::tempdir().unwrap();
    let pdf = write_pdf(files.path(), "a.pdf");
    let (code, stdout, _) = run(store.path(), &["-q", "attach", &id, pdf.to_str().unwrap()]);
    assert_eq!((code, stdout.as_str()), (0, ""));
    assert_eq!(
        show_json(store.path(), &id)["resources"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn a_file_that_cannot_be_stored_exits_1_with_the_message_of_the_op_and_writes_nothing() {
    let store = fixture("store-v12");
    let d = store.path();
    let files = tempfile::tempdir().unwrap();
    let empty = files.path().join("empty.pdf");
    fs::write(&empty, b"").unwrap();
    let big = files.path().join("big.bin");
    fs::File::create(&big)
        .unwrap()
        .set_len(MAX_BLOB_BYTES + 1)
        .unwrap();
    let missing = files.path().join("missing.pdf");
    let before = docs(d);
    let cases = [
        (&missing, "missing.pdf"),
        (&empty, "the file is empty"),
        (&big, "too large"),
    ];
    for (path, message) in cases {
        let (code, stdout, stderr) = run(d, &["attach", T1, path.to_str().unwrap()]);
        assert_eq!(code, 1, "{path:?}: {stdout}{stderr}");
        assert_eq!(stdout, "");
        assert!(
            stderr.starts_with("noted: error: ") && stderr.contains(message),
            "{path:?}: {stderr}"
        );
        assert_eq!(docs(d), before, "{path:?} wrote something");
    }
    let dir = files.path().to_str().unwrap();
    let (code, _, stderr) = run(d, &["attach", T1, dir]);
    assert_eq!(code, 1);
    assert!(stderr.contains("is not a regular file"), "{stderr}");
    assert_eq!(docs(d), before);
}

#[test]
fn unlink_removes_a_link_or_a_file_prints_it_and_leaves_the_blob() {
    let store = fixture("store-v12");
    let d = store.path();
    let files = tempfile::tempdir().unwrap();
    let pdf = write_pdf(files.path(), "plan.pdf");
    let rid = resource_id(ok(d, &["attach", T1, pdf.to_str().unwrap()]).trim_end());
    ok(
        d,
        &["link", T1, "https://example.org/", "--title", "Example"],
    );
    let resources = show_json(d, T1)["resources"].clone();
    let link = resources
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["title"] == "Example")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let hash = resources
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == rid.as_str())
        .unwrap()["file"]
        .as_str()
        .unwrap()
        .to_owned();
    let shown = ok(d, &["show", T1]);
    assert!(
        shown.contains(&format!(
            "{rid} file plan.pdf application/pdf {} bytes",
            PDF.len()
        )),
        "{shown}"
    );
    assert!(
        shown.contains(&format!("{link} link Example https://example.org/")),
        "{shown}"
    );

    let others = {
        let mut all = docs(d);
        all.retain(|name, _| !name.contains(T1));
        all
    };
    let line = ok(d, &["unlink", T1, &rid]);
    assert_eq!(
        line.trim_end(),
        format!("removed {rid}: plan.pdf; the file stays in the store")
    );
    assert!(blob_path(d, &hash).is_file(), "the bytes are gone");
    let line = ok(d, &["unlink", T1, &link]);
    assert_eq!(line.trim_end(), format!("removed {link}: Example"));
    let left: Vec<_> = show_json(d, T1)["resources"]
        .as_array()
        .map(|rows| {
            rows.iter()
                .map(|r| r["id"].as_str().unwrap().to_owned())
                .collect()
        })
        .unwrap_or_default();
    assert_eq!(left, ["ref001"]);
    let mut after = docs(d);
    after.retain(|name, _| !name.contains(T1));
    assert_eq!(after, others, "another item changed");

    let before = docs(d);
    let (code, stdout, stderr) = run(d, &["unlink", T1, "nope"]);
    assert_eq!((code, stdout.as_str()), (1, ""));
    assert!(stderr.contains("has no resource \"nope\""), "{stderr}");
    assert_eq!(docs(d), before);
}

#[test]
fn show_json_of_a_file_has_file_media_type_and_size_and_no_url() {
    let (store, id) = empty_store();
    let d = store.path();
    let files = tempfile::tempdir().unwrap();
    let pdf = write_pdf(files.path(), "a.pdf");
    ok(d, &["attach", &id, pdf.to_str().unwrap()]);
    let resource = &show_json(d, &id)["resources"][0];
    assert!(resource["file"].as_str().unwrap().starts_with("sha256:"));
    assert_eq!(resource["media_type"], "application/pdf");
    assert_eq!(resource["size"], PDF.len());
    assert_eq!(resource["title"], "a.pdf");
    assert!(resource.get("url").is_none(), "{resource}");
}

#[test]
fn archive_skips_a_file_resource() {
    let (store, id) = empty_store();
    let d = store.path();
    let files = tempfile::tempdir().unwrap();
    let pdf = write_pdf(files.path(), "a.pdf");
    ok(d, &["attach", &id, pdf.to_str().unwrap()]);
    let before = docs(d);
    for args in [
        vec!["archive", id.as_str()],
        vec!["archive", id.as_str(), "--all"],
    ] {
        let (code, stdout, stderr) = run(d, &args);
        assert_eq!(
            (code, stdout.as_str(), stderr.as_str()),
            (0, "", ""),
            "{args:?}"
        );
    }
    assert_eq!(docs(d), before);
}

#[test]
fn doctor_lists_a_missing_description_as_a_problem_and_refuses_no_write() {
    let (store, id) = empty_store();
    let d = store.path();
    let files = tempfile::tempdir().unwrap();
    let pdf = write_pdf(files.path(), "a.pdf");
    ok(d, &["attach", &id, pdf.to_str().unwrap()]);
    let hash = show_json(d, &id)["resources"][0]["file"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        ok(d, &["doctor"]).lines().last().unwrap(),
        "no problems found"
    );

    let description = blob_path(d, &hash).with_extension("json");
    fs::remove_file(&description).unwrap();
    let (code, stdout, stderr) = run(d, &["doctor"]);
    assert_eq!(code, 1, "{stdout}{stderr}");
    assert!(
        stdout.contains("has no description") && stdout.contains(&hash),
        "{stdout}"
    );
    assert!(stderr.contains("found 1 problems"), "{stderr}");
    // No write is refused for it.
    ok(d, &["add", "Still works"]);
    ok(d, &["todo", "ls"]);
    ok(d, &["link", &id, "https://example.org/"]);
}

#[test]
fn doctor_lists_an_unreadable_description_and_the_remedy_works() {
    let (store, id) = empty_store();
    let d = store.path();
    let files = tempfile::tempdir().unwrap();
    let pdf = write_pdf(files.path(), "a.pdf");
    ok(d, &["attach", &id, pdf.to_str().unwrap()]);
    let hash = show_json(d, &id)["resources"][0]["file"]
        .as_str()
        .unwrap()
        .to_owned();
    let description = blob_path(d, &hash).with_extension("json");
    fs::write(&description, b"{not json").unwrap();

    // Attaching the same bytes again is refused, naming the description.
    let before = docs(d);
    let (code, _, stderr) = run(d, &["attach", &id, pdf.to_str().unwrap()]);
    assert_eq!(code, 1);
    assert!(stderr.contains(".json"), "{stderr}");
    assert_eq!(
        docs(d).keys().collect::<Vec<_>>(),
        before.keys().collect::<Vec<_>>()
    );

    // doctor says which file and what to do; with the file in place, the first line says it.
    let (code, stdout, _) = run(d, &["doctor"]);
    assert_eq!(code, 1, "{stdout}");
    assert!(
        stdout.contains(&format!(
            "blobs/{}/{}.json",
            &hash["sha256:".len().."sha256:".len() + 2],
            &hash["sha256:".len()..]
        )) && stdout.contains("unreadable description")
            && stdout.contains("remove it and attach the file again"),
        "{stdout}"
    );
    let (_, json, _) = run(d, &["doctor", "--json"]);
    let problems: Vec<String> = serde_json::from_str(&json).unwrap();
    assert_eq!(problems.len(), 1, "{problems:?}");

    // The remedy: remove the description, attach again, and the store is clean.
    fs::remove_file(&description).unwrap();
    ok(d, &["attach", &id, pdf.to_str().unwrap()]);
    assert_eq!(
        ok(d, &["doctor"]).lines().last().unwrap(),
        "no problems found"
    );
}

fn set_remote(dir: &Path, blobs: Option<&str>) {
    let text = match blobs {
        None => "device = \"test\"\n".to_owned(),
        Some(policy) => format!(
            "device = \"test\"\n[remote]\nurl = \"http://127.0.0.1:1\"\nblobs = \"{policy}\"\n"
        ),
    };
    fs::create_dir_all(dir.join(".noted")).unwrap();
    fs::write(dir.join(".noted/local.toml"), text).unwrap();
}

#[test]
fn doctor_notes_a_missing_blob_unless_the_policy_is_lazy_and_never_fails_for_it() {
    let (store, id) = empty_store();
    let d = store.path();
    let files = tempfile::tempdir().unwrap();
    let pdf = write_pdf(files.path(), "a.pdf");
    ok(d, &["attach", &id, pdf.to_str().unwrap()]);
    let hash = show_json(d, &id)["resources"][0]["file"]
        .as_str()
        .unwrap()
        .to_owned();
    fs::remove_file(blob_path(d, &hash)).unwrap();

    for (policy, noted) in [(None, true), (Some("eager"), true), (Some("lazy"), false)] {
        set_remote(d, policy);
        let (code, stdout, stderr) = run(d, &["doctor"]);
        assert_eq!(code, 0, "{policy:?}: {stdout}{stderr}");
        let notes: Vec<_> = stdout.lines().filter(|l| l.starts_with("note: ")).collect();
        assert_eq!(notes.len(), usize::from(noted), "{policy:?}: {stdout}");
        if noted {
            assert!(notes[0].contains(&hash) && notes[0].contains("not in this store"));
        }
        assert!(stdout.contains("no problems found"), "{policy:?}: {stdout}");
        // JSON stays the list of problems.
        let (code, json, _) = run(d, &["doctor", "--json"]);
        assert_eq!((code, json.trim()), (0, "[]"));
        // And no write is refused.
        ok(d, &["add", "written anyway"]);
    }
}

#[test]
fn a_blob_whose_bytes_do_not_verify_is_a_problem() {
    let (store, id) = empty_store();
    let d = store.path();
    let files = tempfile::tempdir().unwrap();
    let pdf = write_pdf(files.path(), "a.pdf");
    ok(d, &["attach", &id, pdf.to_str().unwrap()]);
    let hash = show_json(d, &id)["resources"][0]["file"]
        .as_str()
        .unwrap()
        .to_owned();
    fs::write(blob_path(d, &hash), b"other bytes").unwrap();
    let (code, stdout, _) = run(d, &["doctor"]);
    assert_eq!(code, 1, "{stdout}");
    assert!(stdout.contains("the blob has the hash"), "{stdout}");
}

#[test]
fn the_new_commands_are_in_help() {
    let dir = tempfile::tempdir().unwrap();
    let help = ok(dir.path(), &["--help"]);
    for name in ["attach", "unlink"] {
        assert!(
            help.lines()
                .any(|l| l.trim_start().starts_with(&format!("{name} "))),
            "{help}"
        );
    }
    let attach = ok(dir.path(), &["attach", "--help"]);
    assert!(attach.contains("--title"), "{attach}");
}
