//! `noted repo`, and what the other commands do with a repository (`docs/DESIGN.md` §6
//! "Repository commands (M12)", §11 "The CLI"). A fake `git`, first on `PATH`, appends its
//! arguments to a file and answers from a script, so that no real `git`, host or network is used.

use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc,
    time::Duration,
};

use serde_json::Value;

const ITEM: &str = "01M8RQKRF80000000000000001";
const PIN: &str = "4f0b6a5e2d1c93a87b6e5d4c3b2a190807f6e5d4";

const FAKE_GIT: &str = r#"#!/bin/sh
d=$(dirname "$0")
{ printf 'git'; for a in "$@"; do printf ' [%s]' "$a"; done; printf '\n'; } >> "$d/argv.log"
case " $* " in
  *" --version "*) echo "git version 2.43.0"; exit 0;;
esac
case " $* " in
  *" clone "*) for a; do last=$a; done; mkdir -p "$last/.git";;
esac
if [ -f "$d/hang" ]; then
  read -r hang < "$d/hang"
  case " $* " in
    *" $hang "*) echo $$ >> "$d/pids"; exec sleep 600;;
  esac
fi
if [ -f "$d/script" ]; then
  while IFS='	' read -r key code out; do
    case " $* " in
      *"$key"*) printf '%b' "$out"; exit "$code";;
    esac
  done < "$d/script"
fi
echo "fatal: scripted refusal" >&2
exit 128
"#;

/// A temporary directory with a fake `git` and a `HOME`; everything of one test lives here.
struct Sandbox {
    dir: tempfile::TempDir,
}

impl Sandbox {
    fn new() -> Sandbox {
        let sandbox = Sandbox {
            dir: tempfile::tempdir().unwrap(),
        };
        fs::create_dir_all(sandbox.bin()).unwrap();
        fs::create_dir_all(sandbox.home()).unwrap();
        let git = sandbox.bin().join("git");
        fs::write(&git, FAKE_GIT).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&git, fs::Permissions::from_mode(0o755)).unwrap();
        }
        sandbox
    }

    fn root(&self) -> &Path {
        self.dir.path()
    }

    fn bin(&self) -> PathBuf {
        self.root().join("bin")
    }

    fn home(&self) -> PathBuf {
        self.root().join("home")
    }

    /// A copy of a fixture store, as a directory of this sandbox.
    fn store(&self, fixture: &str, name: &str) -> PathBuf {
        fn copy(src: &Path, dst: &Path) {
            fs::create_dir_all(dst).unwrap();
            for entry in fs::read_dir(src).unwrap() {
                let entry = entry.unwrap();
                let dest = dst.join(entry.file_name());
                if entry.file_type().unwrap().is_dir() {
                    copy(&entry.path(), &dest);
                } else {
                    fs::copy(entry.path(), dest).unwrap();
                }
            }
        }
        let to = self.root().join(name);
        copy(
            &Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../tests/fixtures")
                .join(fixture),
            &to,
        );
        to.canonicalize().unwrap()
    }

    fn command(&self, store: &Path, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_noted"));
        let path = std::env::var_os("PATH").unwrap_or_default();
        let path =
            std::env::join_paths(std::iter::once(self.bin()).chain(std::env::split_paths(&path)))
                .unwrap();
        command
            .current_dir(store)
            .env("PATH", path)
            .env("HOME", self.home())
            .env("XDG_CONFIG_HOME", self.home().join("config"))
            .env_remove("NOTED_STORE")
            .env_remove("NOTED_CONFIG")
            .env_remove("NO_COLOR")
            .args(args);
        command
    }

    /// Runs `noted` in `store` and returns (code, stdout, stderr).
    fn run(&self, store: &Path, args: &[&str]) -> (i32, String, String) {
        let out = self.command(store, args).output().unwrap();
        (
            out.status.code().unwrap(),
            String::from_utf8(out.stdout).unwrap(),
            String::from_utf8(out.stderr).unwrap(),
        )
    }

    fn ok(&self, store: &Path, args: &[&str]) -> String {
        let (code, stdout, stderr) = self.run(store, args);
        assert_eq!(code, 0, "{args:?}: {stdout}\n{stderr}");
        stdout
    }

    /// What the fake `git` was called with, one line per call.
    fn argv(&self) -> String {
        fs::read_to_string(self.bin().join("argv.log")).unwrap_or_default()
    }

    fn script(&self, lines: &[&str]) {
        fs::write(self.bin().join("script"), lines.join("\n") + "\n").unwrap();
    }

    /// From now on the fake `git` records its pid and sleeps when called with `word`.
    fn hang_on(&self, word: &str) {
        fs::write(self.bin().join("hang"), format!("{word}\n")).unwrap();
    }

    /// The pids of the fake `git` calls that hung.
    fn hung(&self) -> Vec<String> {
        fs::read_to_string(self.bin().join("pids"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }
}

/// Ends the fake `git` processes that a test left sleeping, by the pids they recorded.
struct Sleepers<'a>(&'a Sandbox);

impl Drop for Sleepers<'_> {
    fn drop(&mut self) {
        for pid in self.0.hung() {
            let _ = Command::new("kill").args(["-KILL", &pid]).output();
        }
    }
}

fn alive(pid: &str) -> bool {
    Command::new("kill")
        .args(["-0", pid])
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// Starts `noted`, waits until the fake `git` hangs, sends `signal` to `noted` alone and returns
/// (exit code, stdout, stderr, pid of the fake `git`) once `noted` has ended.
fn interrupted(
    sb: &Sandbox,
    store: &Path,
    args: &[&str],
    signal: &str,
) -> (Option<i32>, String, String, String) {
    let mut child = sb
        .command(store, args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    let pid = loop {
        if let Some(pid) = sb.hung().first() {
            break pid.clone();
        }
        if let Some(status) = child.try_wait().unwrap() {
            panic!("noted ended ({status}) before git hung");
        }
        if std::time::Instant::now() > deadline {
            let _ = child.kill();
            panic!("git never hung");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    // `INT+INT` is a second signal right behind the first; it may arrive after `noted` has ended.
    for (n, one) in signal.split('+').enumerate() {
        let sent = Command::new("kill")
            .args([format!("-{one}"), child.id().to_string()])
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(sent.success() || n > 0);
    }
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if std::time::Instant::now() > deadline {
            let _ = child.kill();
            panic!("noted did not end after {signal}");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let (mut out, mut err) = (String::new(), String::new());
    child
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut out)
        .unwrap();
    child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut err)
        .unwrap();
    let gone = std::time::Instant::now() + Duration::from_secs(30);
    while alive(&pid) && std::time::Instant::now() < gone {
        std::thread::sleep(Duration::from_millis(20));
    }
    (status.code(), out, err, pid)
}

fn item_path(store: &Path) -> PathBuf {
    store.join(format!("items/{ITEM}.md"))
}

/// The id of the repository that `noted repo add` printed.
fn added(stdout: &str) -> String {
    stdout
        .strip_prefix("added repository ")
        .and_then(|rest| rest.split(' ').next())
        .unwrap()
        .to_owned()
}

const SCHEMA_3: &str =
    "noted: the store is now schema 3; versions of noted before this one can no longer open it";
const SCHEMA_2: &str = "noted: the store is now schema 2; noted 1.1 can no longer open it";

#[test]
fn add_edit_status_and_path_run_no_git() {
    let sb = Sandbox::new();
    let store = sb.store("store-v12", "store");

    let (code, out, err) = sb.run(
        &store,
        &[
            "repo",
            "add",
            ITEM,
            "http://127.0.0.1:1/a.git#main",
            "--title",
            "Src",
        ],
    );
    assert_eq!(code, 0, "{err}");
    let rid = added(&out);
    assert_eq!(out, format!("added repository {rid} to item {ITEM}\n"));
    assert_eq!(
        err,
        format!(
            "noted: note: {}\n{SCHEMA_3}\n",
            noted_core::repository::HTTP_NOTICE
        )
    );

    // The second repository: no schema notice, and a plain address has no http note.
    let (code, out, err) = sb.run(&store, &["repo", "add", ITEM, "OWNER/REPO", "--note", "n"]);
    assert_eq!((code, err.as_str()), (0, ""));
    let second = added(&out);

    // Two repositories: a command without RID names both.
    let (code, out, err) = sb.run(&store, &["repo", "status", ITEM]);
    assert_eq!((code, out.as_str()), (1, ""));
    assert_eq!(
        err,
        format!(
            "noted: error: item {ITEM} has 2 repositories; name one: {rid} (Src), {second} (github.com)\n"
        )
    );

    // A stored pin, as a person or a sync would leave it.
    let path = item_path(&store);
    let text = fs::read_to_string(&path).unwrap();
    fs::write(
        &path,
        text.replace(
            "git_ref = \"main\"\n",
            &format!("git_ref = \"main\"\ngit_pin = \"{PIN}\"\n"),
        ),
    )
    .unwrap();
    let shown = sb.ok(&store, &["show", ITEM]);
    assert!(
        shown.contains(&format!(
            "{rid} repo Src http://127.0.0.1:1/a.git branch main pin 4f0b6a5\n  clone noted repo clone '{ITEM}' '{rid}'\n"
        )),
        "{shown}"
    );
    assert!(
        shown.contains(&format!("{second} repo  OWNER/REPO\n")),
        "{shown}"
    );
    let json: Value = serde_json::from_str(&sb.ok(&store, &["show", ITEM, "--json"])).unwrap();
    let row = &json["resources"][0];
    assert_eq!(row["git"], "http://127.0.0.1:1/a.git");
    assert_eq!(row["git_ref"], "main");
    assert_eq!(row["git_pin"], PIN);
    assert!(row.get("url").is_none(), "{row}");

    // `edit` of the branch drops the pin and says so; a title alone does not.
    let (code, out, err) = sb.run(&store, &["repo", "edit", ITEM, &rid, "--title", "Source"]);
    assert_eq!((code, out.as_str(), err.as_str()), (0, "", ""));
    let (code, out, err) = sb.run(&store, &["repo", "edit", ITEM, &rid, "--branch", "dev"]);
    assert_eq!(
        (code, out.as_str(), err.as_str()),
        (0, "the pin was dropped; noted repo update pins again\n", "")
    );
    let after = fs::read_to_string(&path).unwrap();
    assert!(
        after.contains("git_ref = \"dev\"") && !after.contains("git_pin"),
        "{after}"
    );
    let (code, out, _) = sb.run(
        &store,
        &[
            "repo",
            "edit",
            ITEM,
            &rid,
            "--no-branch",
            "--address",
            "http://127.0.0.1:2/b.git",
        ],
    );
    assert_eq!(code, 0);
    assert_eq!(out, "");
    let (_, _, err) = sb.run(
        &store,
        &[
            "repo",
            "edit",
            ITEM,
            &rid,
            "--address",
            "http://127.0.0.1:3/c.git",
        ],
    );
    assert_eq!(
        err,
        format!("noted: note: {}\n", noted_core::repository::HTTP_NOTICE)
    );

    // A refusal is the sentence of the check, and nothing is written.
    let before = fs::read(&path).unwrap();
    let (code, out, err) = sb.run(
        &store,
        &[
            "repo",
            "edit",
            ITEM,
            &rid,
            "--address",
            "https://user:FAKEpassword@example.org/x.git",
        ],
    );
    assert_eq!((code, out.as_str()), (1, ""));
    assert_eq!(
        err,
        "noted: error: resources[0].git: the address has a user name or password; git asks for credentials itself\n"
    );
    let (code, _, err) = sb.run(&store, &["repo", "edit", ITEM, &rid, "--branch=-x"]);
    assert_eq!(code, 1);
    assert!(
        err.starts_with(
            "noted: error: resources[0].git_ref: a branch or tag name cannot start with -"
        ),
        "{err}"
    );
    let (code, _, err) = sb.run(&store, &["repo", "add", ITEM, "--", "--upload-pack=x"]);
    assert_eq!(code, 1);
    assert!(err.starts_with("noted: error: "), "{err}");
    assert_eq!(fs::read(&path).unwrap(), before);
    let (code, _, err) = sb.run(&store, &["repo", "edit", ITEM, "nonesuch", "--title", "T"]);
    assert_eq!(code, 1);
    assert_eq!(
        err,
        format!("noted: error: item {ITEM} has no resource nonesuch\n")
    );

    // `status` without a clone and `path` run no git.
    let (code, out, _) = sb.run(&store, &["repo", "status", ITEM, &rid]);
    assert_eq!(code, 0);
    assert_eq!(
        out,
        format!(
            "repository {rid}  Source\n  address  http://127.0.0.1:3/c.git\n  state    no clone on this device\n"
        )
    );
    let (code, out, err) = sb.run(&store, &["repo", "path", ITEM, &rid]);
    assert_eq!((code, out.as_str()), (1, ""));
    assert_eq!(
        err,
        format!("noted: error: no clone on this device (noted repo clone '{ITEM}' '{rid}')\n")
    );
    assert_eq!(sb.argv(), "", "add, edit, status and path ran git");
}

#[test]
fn the_schema_notices_print_once_and_in_order() {
    let sb = Sandbox::new();
    // Schema 1 to 3: both lines, 2 first.
    let basic = sb.store("store-basic", "basic");
    let id = sb.ok(&basic, &["add", "Item"]).trim().to_owned();
    let (code, _, err) = sb.run(&basic, &["repo", "add", &id, "OWNER/REPO"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(err, format!("{SCHEMA_2}\n{SCHEMA_3}\n"));
    // Schema 2 to 3: the notice of 3 only; the second repository: none.
    let v12 = sb.store("store-v12", "v12");
    let (_, _, err) = sb.run(&v12, &["repo", "add", ITEM, "OWNER/ONE"]);
    assert_eq!(err, format!("{SCHEMA_3}\n"));
    let (_, _, err) = sb.run(&v12, &["repo", "add", ITEM, "OWNER/TWO"]);
    assert_eq!(err, "");
    // A command that does not raise the store prints no notice.
    let (_, _, err) = sb.run(&v12, &["show", ITEM]);
    assert_eq!(err, "");
    assert_eq!(sb.argv(), "");
}

#[test]
fn clone_and_update_start_git_as_noted_git_says() {
    let sb = Sandbox::new();
    let store = sb.store("store-v12", "store");
    let out = sb.ok(
        &store,
        &["repo", "add", ITEM, "http://127.0.0.1:1/a.git#main"],
    );
    let rid = added(&out);

    // A size of 0 or above the ceiling, and a commit that is no commit, are refused before git.
    for size in ["0", "99999G", "12X", ""] {
        let (code, out, err) = sb.run(&store, &["repo", "clone", ITEM, "--max-size", size]);
        assert_eq!((code, out.as_str()), (2, ""), "{size}: {err}");
        assert!(err.contains("--max-size"), "{err}");
    }
    assert_eq!(sb.argv(), "");
    let (code, out, err) = sb.run(&store, &["repo", "update", ITEM, "--to", "abc", "--batch"]);
    assert_eq!((code, out.as_str()), (1, ""));
    assert!(
        err.ends_with(
            "noted: error: this commit fails its check: a pin is a commit id of 40 or 64 lower-case hexadecimal digits\n"
        ),
        "{err}"
    );
    assert_eq!(sb.argv(), "git [--version]\n", "only C0 ran");
    let (code, _, _) = sb.run(&store, &["repo", "clone", ITEM, "--batch", "--interactive"]);
    assert_eq!(code, 2);

    fs::write(sb.bin().join("argv.log"), "").unwrap();
    // `clone` with no clone: C0, then C1 with the reference, the depth and the address after `--`.
    let (code, out, err) = sb.run(
        &store,
        &[
            "repo",
            "clone",
            ITEM,
            &rid,
            "--depth",
            "3",
            "--max-size",
            "500M",
            "--batch",
        ],
    );
    assert_eq!((code, out.as_str()), (1, ""));
    assert_eq!(
        err,
        format!(
            "cloning http://127.0.0.1:1/a.git (main) into .noted/repos/{ITEM}-{rid}\nnoted: error: git failed (exit 128): fatal: scripted refusal\n"
        )
    );
    let log = sb.argv();
    let calls: Vec<&str> = log.lines().collect();
    assert_eq!(calls.len(), 2, "{log}");
    assert_eq!(calls[0], "git [--version]");
    let clone = calls[1];
    for part in [
        "[clone]",
        "[--no-recurse-submodules]",
        "[--branch=main]",
        "[--depth=3]",
        "[--] [http://127.0.0.1:1/a.git] [",
        "/.noted/repos/.new-",
    ] {
        assert!(clone.contains(part), "{part} not in {clone}");
    }
    assert!(clone.ends_with(&format!("-{rid}]")), "{clone}");
    assert!(
        !clone.contains("[push]") && !clone.contains("[pull]"),
        "{clone}"
    );

    // `update` without a clone stops after C0, with the sentence of noted-git.
    fs::write(sb.bin().join("argv.log"), "").unwrap();
    let (code, _, err) = sb.run(&store, &["repo", "update", ITEM, "--batch"]);
    assert_eq!(code, 1);
    assert!(
        err.ends_with("noted: error: no clone on this device; noted repo clone makes one\n"),
        "{err}"
    );
    assert_eq!(sb.argv(), "git [--version]\n");

    // `update` with a clone that git can read: the fetch is C3, and its failure is the answer.
    let clone_dir = store.join(format!(".noted/repos/{ITEM}-{rid}"));
    fs::create_dir_all(clone_dir.join(".git")).unwrap();
    sb.script(&[
        "remote.origin.url\t0\thttp://127.0.0.1:1/a.git\\0",
        &format!("status\t0\t# branch.oid {PIN}\\0# branch.head main\\0"),
        "is-shallow-repository\t0\tfalse\\n",
    ]);
    fs::write(sb.bin().join("argv.log"), "").unwrap();
    let (code, _, err) = sb.run(&store, &["repo", "update", ITEM, "--batch"]);
    assert_eq!(code, 1);
    assert!(
        err.ends_with("noted: error: git failed (exit 128): fatal: scripted refusal\n"),
        "{err}"
    );
    let log = sb.argv();
    let fetch = log
        .lines()
        .find(|line| line.contains("[fetch]"))
        .unwrap_or_default();
    assert!(
        fetch.contains("[--no-recurse-submodules]") && fetch.contains("[--] [origin]"),
        "{log}"
    );
    assert!(!log.contains("[checkout]") && !log.contains("[reset]") && !log.contains("[merge]"));
    let after = fs::read_to_string(item_path(&store)).unwrap();
    assert!(!after.contains("git_pin"), "a failed fetch pinned nothing");
}

#[test]
fn status_reads_the_clone_with_local_calls_only() {
    let sb = Sandbox::new();
    let store = sb.store("store-v12", "store");
    let out = sb.ok(
        &store,
        &["repo", "add", ITEM, "http://127.0.0.1:1/a.git#main"],
    );
    let rid = added(&out);
    fs::create_dir_all(store.join(format!(".noted/repos/{ITEM}-{rid}/.git"))).unwrap();
    // C6 answers two values: the clone is not the address's, whatever they say.
    sb.script(&["remote.origin.url\t0\tA\\0B\\0"]);
    let (code, out, err) = sb.run(&store, &["repo", "status", ITEM]);
    assert_eq!((code, err.as_str()), (0, ""));
    let dir = store.join(format!(".noted/repos/{ITEM}-{rid}"));
    assert_eq!(
        out,
        format!(
            "repository {rid}  127.0.0.1\n  address  http://127.0.0.1:1/a.git\n  branch   main\n  clone    {}\n  state    the clone's origin is more than one address (2): A, B; the reference says http://127.0.0.1:1/a.git\n",
            dir.display()
        )
    );
    let log = sb.argv();
    assert_eq!(log.lines().count(), 1, "{log}");
    assert!(log.contains("[config] [--local] [--includes] [--get-all] [-z] [remote.origin.url]"));
    assert!(!log.contains("[fetch]") && !log.contains("[clone]") && !log.contains("[--version]"));
    // `path` prints the directory and nothing else, and runs no git.
    fs::write(sb.bin().join("argv.log"), "").unwrap();
    let (code, out, err) = sb.run(&store, &["repo", "path", ITEM]);
    assert_eq!((code, err.as_str()), (0, ""));
    assert_eq!(out, format!("{}\n", dir.display()));
    assert_eq!(sb.argv(), "");
}

#[test]
fn unlink_link_and_archive_treat_a_repository_as_neither_link_nor_file() {
    let sb = Sandbox::new();
    let store = sb.store("store-v12", "store");
    let out = sb.ok(
        &store,
        &[
            "repo",
            "add",
            ITEM,
            "https://example.org/team/repo.git",
            "--title",
            "Src",
        ],
    );
    let rid = added(&out);
    // `link` refuses a repository address that is not an http(s) link.
    for address in [
        "git@example.org:team/repo.git",
        "OWNER/REPO",
        "ssh://git@example.org/team/repo.git",
    ] {
        let (code, out, err) = sb.run(&store, &["link", ITEM, address]);
        assert_eq!((code, out.as_str()), (1, ""), "{address}");
        assert_eq!(
            err,
            "noted: error: this is a repository address; use noted repo add\n"
        );
    }
    // `archive` skips it: nothing is fetched, nothing is written.
    let before = fs::read(item_path(&store)).unwrap();
    let (code, out, err) = sb.run(&store, &["archive", ITEM]);
    assert_eq!((code, out.as_str(), err.as_str()), (0, "", ""));
    assert_eq!(fs::read(item_path(&store)).unwrap(), before);
    let (code, _, err) = sb.run(
        &store,
        &[
            "archive",
            ITEM,
            "--url",
            "https://example.org/team/repo.git",
        ],
    );
    assert_eq!(code, 1);
    assert_eq!(err, format!("noted: error: URL not found on item {ITEM}\n"));
    // `unlink` says the clone stays.
    let (code, out, _) = sb.run(&store, &["unlink", ITEM, &rid]);
    assert_eq!(code, 0);
    assert_eq!(
        out,
        "removed repository Src; a clone on a device stays there\n"
    );
    assert_eq!(sb.argv(), "");
}

#[test]
fn doctor_lists_stored_values_that_fail_their_check_and_stray_keys() {
    let sb = Sandbox::new();
    let store = sb.store("store-v12", "store");
    let out = sb.ok(
        &store,
        &["repo", "add", ITEM, "https://example.org/team/a.git"],
    );
    let first = added(&out);
    let second = added(&sb.ok(
        &store,
        &["repo", "add", ITEM, "https://example.org/team/b.git#main"],
    ));
    let third = added(&sb.ok(
        &store,
        &["repo", "add", ITEM, "https://example.org/team/c.git"],
    ));
    let link = {
        let (code, _, err) = sb.run(&store, &["link", ITEM, "https://example.org/page"]);
        assert_eq!(code, 0, "{err}");
        fs::read_to_string(item_path(&store)).unwrap()
    };
    // What a person or an older tool could leave in a file: values that `add` would refuse.
    let damaged = link
        .replace(
            "git = \"https://example.org/team/a.git\"",
            "git = \"--upload-pack=touch FAKE\"",
        )
        .replace(
            "git = \"https://example.org/team/b.git\"\ngit_ref = \"main\"",
            "git = \"file:///tmp/FAKE/b.git\"\ngit_ref = \"-x\"",
        )
        .replace(
            "url = \"https://example.org/page\"",
            &format!("url = \"https://example.org/page\"\ngit_pin = \"{PIN}\""),
        );
    assert_ne!(damaged, link);
    fs::write(item_path(&store), &damaged).unwrap();
    let (code, out, err) = sb.run(&store, &["doctor"]);
    assert_eq!(code, 1, "{out}\n{err}");
    let path = format!("items/{ITEM}.md");
    let resources = noted_core::Item::parse(damaged.as_bytes())
        .unwrap()
        .resources;
    let idx = |rid: &str| resources.iter().position(|r| r.id == rid).unwrap();
    let (a, b) = (idx(&first), idx(&second));
    let l = resources.iter().position(|r| r.git.is_none()).unwrap();
    for key in [
        format!("{path}: resources[{a}].git: "),
        format!("{path}: resources[{b}].git: "),
        format!("{path}: resources[{b}].git_ref: "),
    ] {
        assert!(
            out.lines().any(|line| line.starts_with(&key)),
            "{key} not in\n{out}"
        );
    }
    assert!(
        out.contains(&format!(
            "{path}: resources[{l}].git_pin: a repository key on a resource that has no git; it is kept and not used\n"
        )),
        "{out}"
    );
    assert!(
        !out.contains(&format!("resources[{}]", idx(&third))),
        "the third is sound:\n{out}"
    );
    assert!(out.contains("schema 3: this store needs a version of noted that has repositories"));
    // Nothing was removed or rewritten, and no git ran.
    assert_eq!(fs::read_to_string(item_path(&store)).unwrap(), damaged);
    assert_eq!(sb.argv(), "");
}

#[test]
fn doctor_notes_clones_that_no_resource_names() {
    let sb = Sandbox::new();
    let store = sb.store("store-v12", "store");
    let rid = added(&sb.ok(&store, &["repo", "add", ITEM, "OWNER/REPO"]));
    let repos = store.join(".noted/repos");
    for name in [
        format!("{ITEM}-{rid}"),
        "01JF0000000000000000000000-zzzzzz".to_owned(),
        format!(".new-{ITEM}-{rid}"),
        format!(".lock-{ITEM}-{rid}"),
    ] {
        if name.starts_with(".lock-") {
            fs::create_dir_all(&repos).unwrap();
            fs::write(repos.join(&name), "").unwrap();
        } else {
            fs::create_dir_all(repos.join(name)).unwrap();
        }
    }
    let (_, out, err) = sb.run(&store, &["doctor"]);
    let notes: Vec<&str> = out
        .lines()
        .filter(|line| line.starts_with("note: "))
        .collect();
    assert_eq!(notes.len(), 2, "{out}\n{err}");
    let unnamed = repos.join("01JF0000000000000000000000-zzzzzz");
    assert!(
        notes.contains(
            &format!(
                "note: {} is not named by any resource; remove it with rm -r if you do not want it",
                unnamed.display()
            )
            .as_str()
        ),
        "{notes:?}"
    );
    assert!(
        notes
            .iter()
            .any(|n| n.contains(".new-") && n.contains("interrupted clone")),
        "{notes:?}"
    );
    assert!(
        repos.join("01JF0000000000000000000000-zzzzzz").is_dir(),
        "doctor removed nothing"
    );
    assert_eq!(sb.argv(), "");
}

struct Serve(Child);

impl Drop for Serve {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn start_serve(sb: &Sandbox, store: &Path) -> (Serve, SocketAddr) {
    let mut child = sb
        .command(store, &["-v", "serve", "--bind", "127.0.0.1:0"])
        .stderr(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let stderr = child.stderr.take().unwrap();
    let server = Serve(child);
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            if let Some((_, address)) = line.split_once("listening on ") {
                let _ = tx.send(address.parse::<SocketAddr>().unwrap());
            }
        }
    });
    let addr = rx
        .recv_timeout(Duration::from_secs(10))
        .expect("noted serve said where it listens");
    (server, addr)
}

fn get(addr: SocketAddr, path: &str) -> (String, String) {
    let mut stream = TcpStream::connect(addr).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: localhost\r\nSec-Fetch-Site: same-origin\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut reply = Vec::new();
    let _ = stream.read_to_end(&mut reply);
    let reply = String::from_utf8_lossy(&reply).into_owned();
    let status = reply.lines().next().unwrap_or_default().to_owned();
    (status, reply)
}

/// The status line of a stream that does not end: the first bytes are read and the connection dropped.
fn get_stream(addr: SocketAddr, path: &str) -> String {
    let mut stream = TcpStream::connect(addr).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: localhost\r\nAccept: text/event-stream\r\n\r\n"
    )
    .unwrap();
    let mut buf = [0u8; 512];
    let n = stream.read(&mut buf).unwrap_or(0);
    String::from_utf8_lossy(&buf[..n])
        .lines()
        .next()
        .unwrap_or_default()
        .to_owned()
}

/// R1: opening a store, listing, showing, `doctor`, a sync round and every page of `noted serve`
/// start no `git`, whether the repository has a clone or not.
#[test]
fn nothing_but_an_explicit_repo_command_starts_git() {
    let sb = Sandbox::new();
    let alone = sb.store("store-v12", "alone");
    let rid_alone = added(&sb.ok(
        &alone,
        &[
            "repo",
            "add",
            ITEM,
            "http://127.0.0.1:1/a.git#main",
            "--title",
            "Src",
        ],
    ));
    let cloned = sb.store("store-v12", "cloned");
    let rid_cloned = added(&sb.ok(
        &cloned,
        &[
            "repo",
            "add",
            ITEM,
            "http://127.0.0.1:1/a.git#main",
            "--title",
            "Src",
        ],
    ));
    let clone_dir = cloned.join(format!(".noted/repos/{ITEM}-{rid_cloned}"));
    fs::create_dir_all(clone_dir.join(".git")).unwrap();
    fs::write(clone_dir.join("README"), "FAKE clone\n").unwrap();
    assert_eq!(sb.argv(), "");

    for store in [&alone, &cloned] {
        sb.ok(store, &["show", ITEM]);
        sb.ok(store, &["show", ITEM, "--json"]);
        sb.ok(store, &["ls", "--json"]);
        sb.ok(store, &["tree"]);
        sb.ok(store, &["todo", "ls"]);
        sb.run(store, &["doctor"]);
        sb.run(store, &["doctor", "--json"]);
        sb.run(store, &["repo", "path", ITEM]);
    }
    assert_eq!(sb.argv(), "", "show, ls, doctor or path ran git");
    assert_eq!(
        fs::read_to_string(clone_dir.join("README")).unwrap(),
        "FAKE clone\n"
    );

    // Every page of `noted serve` that reads the item, over each store.
    let stage_item = "01M8RQKVD00000000000000004";
    for (store, rid) in [(&alone, &rid_alone), (&cloned, &rid_cloned)] {
        let pages = [
            "/".to_owned(),
            "/board".to_owned(),
            "/items".to_owned(),
            format!("/items/{ITEM}"),
            format!("/items/{ITEM}/edit"),
            format!("/items/{ITEM}/peek"),
            format!("/items/{ITEM}/move"),
            format!("/items/{ITEM}/workflow"),
            format!("/items/{ITEM}/resources/{rid}/note"),
            format!("/items/{stage_item}"),
            format!("/items/{stage_item}/stages/s40001/text"),
            "/items/new".to_owned(),
            "/labels".to_owned(),
            "/labels/doing".to_owned(),
            "/label-colors.css".to_owned(),
            "/workflows".to_owned(),
            "/workflows/onboarding".to_owned(),
            "/static/app.css".to_owned(),
            "/static/app.js".to_owned(),
            "/sync".to_owned(),
            "/tree".to_owned(),
            "/todos".to_owned(),
            "/search?q=Operations".to_owned(),
            "/healthz".to_owned(),
        ];
        let (_server, addr) = start_serve(&sb, store);
        for page in &pages {
            let (status, _) = get(addr, page);
            // /sync answers 404 while the store has no remote; what counts is no 5xx and no git.
            assert!(
                status.contains(" 200 ") || status.contains(" 30") || status.contains(" 404 "),
                "{page}: {status}"
            );
        }
        // The event stream does not end: read its first bytes and let go.
        let status = get_stream(addr, "/events");
        assert!(status.contains(" 200 "), "/events: {status}");
    }
    assert_eq!(sb.argv(), "", "a page of noted serve ran git");

    // A sync round, before and after a clone exists, against a `noted serve` child that has the
    // recorder first on its `PATH` too, so that the server side is recorded as well.
    let server_dir = sb.store("store-v12", "server");
    sb.ok(
        &server_dir,
        &["repo", "add", ITEM, "http://127.0.0.1:1/a.git#main"],
    );
    let (_server, addr) = start_serve(&sb, &server_dir);
    sb.ok(sb.root(), &["clone", &format!("http://{addr}"), "client"]);
    let client = sb.root().join("client");
    assert!(
        fs::read_to_string(item_path(&client))
            .unwrap()
            .contains("git = \"http://127.0.0.1:1/a.git\""),
        "the repository reached the client"
    );
    sb.ok(&client, &["sync"]);
    let client_rid = {
        let text = fs::read_to_string(item_path(&client)).unwrap();
        let item = noted_core::Item::parse(text.as_bytes()).unwrap();
        item.resources[0].id.clone()
    };
    fs::create_dir_all(client.join(format!(".noted/repos/{ITEM}-{client_rid}/.git"))).unwrap();
    sb.ok(&client, &["link", ITEM, "https://example.org/edited"]);
    sb.ok(&client, &["sync"]);
    assert!(
        fs::read_to_string(item_path(&server_dir))
            .unwrap()
            .contains("https://example.org/edited"),
        "the edit reached the server"
    );
    assert_eq!(sb.argv(), "", "a sync round ran git");
}

/// R176-1: a signal to `noted` during a batch call stops `git`, removes `.new-…`, writes no pin
/// and ends `noted` with `stopped`, whichever of the three signals it is and also after two.
#[test]
fn a_signal_during_a_batch_clone_stops_git_and_leaves_nothing() {
    for signal in ["INT", "TERM", "HUP", "INT+INT"] {
        let sb = Sandbox::new();
        let _sleepers = Sleepers(&sb);
        let store = sb.store("store-v12", "store");
        let rid = added(&sb.ok(
            &store,
            &["repo", "add", ITEM, "http://127.0.0.1:1/a.git#main"],
        ));
        let before = fs::read_to_string(item_path(&store)).unwrap();
        sb.hang_on("clone");
        let (code, out, err, pid) =
            interrupted(&sb, &store, &["repo", "clone", ITEM, "--batch"], signal);
        assert_eq!(code, Some(1), "{signal}: {out}\n{err}");
        assert_eq!(out, "");
        assert!(err.ends_with("noted: error: stopped\n"), "{signal}: {err}");
        assert!(!alive(&pid), "{signal}: the fake git is still running");
        let repos = store.join(".noted/repos");
        let left: Vec<String> = fs::read_dir(&repos)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| !name.starts_with(".lock-"))
            .collect();
        assert!(left.is_empty(), "{signal}: left in .noted/repos: {left:?}");
        assert!(!repos.join(format!("{ITEM}-{rid}")).exists());
        assert_eq!(fs::read_to_string(item_path(&store)).unwrap(), before);
    }
}

#[test]
fn a_signal_during_a_batch_update_stops_git_and_writes_no_pin() {
    for signal in ["INT", "TERM"] {
        let sb = Sandbox::new();
        let _sleepers = Sleepers(&sb);
        let store = sb.store("store-v12", "store");
        let rid = added(&sb.ok(
            &store,
            &["repo", "add", ITEM, "http://127.0.0.1:1/a.git#main"],
        ));
        fs::create_dir_all(store.join(format!(".noted/repos/{ITEM}-{rid}/.git"))).unwrap();
        sb.script(&[
            "remote.origin.url\t0\thttp://127.0.0.1:1/a.git\\0",
            &format!("status\t0\t# branch.oid {PIN}\\0# branch.head main\\0"),
            "is-shallow-repository\t0\tfalse\\n",
        ]);
        let before = fs::read_to_string(item_path(&store)).unwrap();
        sb.hang_on("fetch");
        let (code, out, err, pid) =
            interrupted(&sb, &store, &["repo", "update", ITEM, "--batch"], signal);
        assert_eq!(code, Some(1), "{signal}: {out}\n{err}");
        assert_eq!(out, "");
        assert!(err.ends_with("noted: error: stopped\n"), "{signal}: {err}");
        assert!(!alive(&pid), "{signal}: the fake git is still running");
        assert_eq!(fs::read_to_string(item_path(&store)).unwrap(), before);
        assert!(!sb.argv().contains("[checkout]") && !sb.argv().contains("[switch]"));
    }
}

const ADDRESS: &str = "http://127.0.0.1:1/a.git";

/// R176-2: the success texts of `clone` and `update`, the exit code of a clone that did not
/// move, and the one write of the pin.
#[test]
fn the_outcomes_of_clone_and_update_print_their_texts() {
    let sb = Sandbox::new();
    let store = sb.store("store-v12", "store");
    let rid = added(&sb.ok(&store, &["repo", "add", ITEM, &format!("{ADDRESS}#main")]));
    let short = &PIN[..7];

    // A new clone: C1 makes `.new-…` (the fake makes the directory), the head is the pin.
    sb.script(&["clone\t0\t", &format!("rev-parse\t0\t{PIN}\\n")]);
    let (code, out, err) = sb.run(&store, &["repo", "clone", ITEM, "--batch"]);
    assert_eq!(code, 0, "{out}\n{err}");
    assert_eq!(out, format!("cloned at {short} (main); pinned {short}\n"));
    let stored = fs::read_to_string(item_path(&store)).unwrap();
    assert_eq!(stored.matches(PIN).count(), 1, "the pin is written once");
    assert!(stored.contains(&format!("git_pin = \"{PIN}\"")), "{stored}");
    let repos = store.join(".noted/repos");
    assert!(repos.join(format!("{ITEM}-{rid}/.git")).is_dir());
    assert!(!repos.join(format!(".new-{ITEM}-{rid}")).exists());

    // The clone is at the pin.
    sb.script(&[
        &format!("remote.origin.url\t0\t{ADDRESS}\\0"),
        &format!("status\t0\t# branch.oid {PIN}\\0# branch.head main\\0"),
        "is-shallow-repository\t0\tfalse\\n",
        &format!("rev-parse\t0\t{PIN}\\n"),
        "fetch\t0\t",
    ]);
    let (code, out, err) = sb.run(&store, &["repo", "clone", ITEM, "--batch"]);
    assert_eq!((code, out.as_str()), (0, "already at the pin\n"), "{err}");
    assert_eq!(fs::read_to_string(item_path(&store)).unwrap(), stored);

    // The tip is the pin: `update` writes nothing; with `--to` it says so in other words.
    let (code, out, err) = sb.run(&store, &["repo", "update", ITEM, "--batch"]);
    assert_eq!(
        (code, out.as_str()),
        (0, "the pin is already the tip\n"),
        "{err}"
    );
    let (code, out, err) = sb.run(&store, &["repo", "update", ITEM, "--to", PIN, "--batch"]);
    assert_eq!(
        (code, out.as_str()),
        (0, "the pin is already that commit\n"),
        "{err}"
    );
    assert_eq!(fs::read_to_string(item_path(&store)).unwrap(), stored);

    // A clone that exists, for a reference with no pin: nothing moves and `clone` fails.
    let other = sb.store("store-v12", "other");
    let rid = added(&sb.ok(&other, &["repo", "add", ITEM, &format!("{ADDRESS}#main")]));
    fs::create_dir_all(other.join(format!(".noted/repos/{ITEM}-{rid}/.git"))).unwrap();
    let before = fs::read_to_string(item_path(&other)).unwrap();
    let (code, out, err) = sb.run(&other, &["repo", "clone", ITEM, "--batch"]);
    assert_eq!((code, out.as_str()), (1, ""), "{err}");
    assert!(
        err.ends_with("noted: error: the reference has no pin; nothing was changed; noted repo update pins the tip\n"),
        "{err}"
    );
    assert_eq!(fs::read_to_string(item_path(&other)).unwrap(), before);
}

/// Every byte of what a command printed is text: no control character but the line feed.
fn assert_plain(what: &str, text: &str) {
    for byte in text.bytes() {
        assert!(
            (byte >= 0x20 && byte != 0x7f) || byte == b'\n',
            "{what}: byte {byte:#04x} in {text:?}"
        );
    }
}

/// R176-2, R176-3: what a stored value holds never reaches the terminal as a control sequence.
#[test]
fn stored_text_with_control_characters_is_cleaned_on_every_line() {
    let sb = Sandbox::new();
    let store = sb.store("store-v12", "store");
    let first = added(&sb.ok(
        &store,
        &[
            "repo",
            "add",
            ITEM,
            "https://example.org/team/a.git#main",
            "--title",
            "Source",
        ],
    ));
    let second = added(&sb.ok(
        &store,
        &[
            "repo",
            "add",
            ITEM,
            "https://example.org/team/b.git#dev",
            "--title",
            "Other",
        ],
    ));
    let text = fs::read_to_string(item_path(&store)).unwrap();
    // The first repository has an id with escapes in it, the second a sound id; both have a
    // title, an address and a branch that hold escapes (a window title, a screen clear).
    let damaged = text
        .replace(
            "title = \"Source\"",
            "title = \"S\\u001b]0;X\\u0007\\u001b[2Jx\"",
        )
        .replace(
            "title = \"Other\"",
            "title = \"O\\u001b]0;X\\u0007\\u001b[2Jy\"",
        )
        .replace("a.git\"", "\\u001b]0;X\\u0007a.git\"")
        .replace("b.git\"", "\\u001b[2Jb.git\"")
        .replace("git_ref = \"main\"", "git_ref = \"m\\u001b[2Jn\"")
        .replace("git_ref = \"dev\"", "git_ref = \"d\\u001b]0;X\\u0007v\"")
        .replace(
            &format!("id = \"{first}\""),
            "id = \"a\\u001b]0;X\\u0007b\\u007fc\"",
        );
    assert_ne!(damaged, text);
    fs::write(item_path(&store), &damaged).unwrap();
    let item = noted_core::Item::parse(damaged.as_bytes()).unwrap();
    let bad_id = item.resources[0].id.clone();
    assert!(bad_id.contains('\u{1b}'), "the id kept its escape");
    let second_res = item.resources.iter().find(|r| r.id == second).unwrap();
    assert!(second_res.git.as_deref().unwrap().contains('\u{1b}'));
    // A directory of `.noted/repos` that no resource names, with an escape in its name.
    fs::create_dir_all(store.join(".noted/repos").join("zz\u{1b}[2Jzz\u{7}")).unwrap();
    let (_, out, _) = sb.run(&store, &["doctor"]);
    assert!(out.contains("is not named by any resource"), "{out}");
    for args in [
        vec!["show", ITEM],
        vec!["repo", "status", ITEM],
        vec!["repo", "status", ITEM, &bad_id],
        vec!["repo", "status", ITEM, &second],
        vec!["repo", "path", ITEM, &bad_id],
        vec!["repo", "path", ITEM, &second],
        vec!["repo", "clone", ITEM, &bad_id, "--batch"],
        vec!["repo", "clone", ITEM, &second, "--batch"],
        vec!["repo", "update", ITEM, &bad_id, "--batch"],
        vec!["repo", "update", ITEM, &second, "--batch"],
        vec!["repo", "edit", ITEM, &bad_id, "--title", "T"],
        vec!["doctor"],
    ] {
        let (_, out, err) = sb.run(&store, &args);
        assert_plain(&format!("{args:?} stdout"), &out);
        assert_plain(&format!("{args:?} stderr"), &err);
    }
    // The text is there, cleaned: the second repository's status shows its title and address.
    let (code, out, err) = sb.run(&store, &["repo", "status", ITEM, &second]);
    assert_eq!(code, 0, "{err}");
    assert!(out.starts_with(&format!("repository {second}  O")), "{out}");
    assert!(
        out.contains("  address  ") && out.contains("b.git"),
        "{out}"
    );
    // The "name one" list shows both ids, cleaned.
    let (code, _, err) = sb.run(&store, &["repo", "status", ITEM]);
    assert_eq!(code, 1);
    assert!(err.contains("name one: ") && err.contains(&second), "{err}");
    let (_, shown, _) = sb.run(&store, &["show", ITEM]);
    assert!(
        shown.contains("repo S") && shown.contains("repo O"),
        "{shown}"
    );
}

/// R176-6: a stored value that fails its check is refused with one sentence and no announce line.
#[test]
fn a_stored_value_that_fails_its_check_gets_no_announce_line() {
    let sb = Sandbox::new();
    let store = sb.store("store-v12", "store");
    let rid = added(&sb.ok(
        &store,
        &["repo", "add", ITEM, "https://example.org/team/a.git#main"],
    ));
    let text = fs::read_to_string(item_path(&store)).unwrap();
    fs::write(
        item_path(&store),
        text.replace("https://example.org/team/a.git", "--upload-pack=touch FAKE"),
    )
    .unwrap();
    for args in [
        vec!["repo", "clone", ITEM, &rid, "--batch"],
        vec!["repo", "update", ITEM, &rid, "--batch"],
    ] {
        let (code, out, err) = sb.run(&store, &args);
        assert_eq!((code, out.as_str()), (1, ""), "{args:?}");
        assert_eq!(err.lines().count(), 1, "{args:?}: {err}");
        assert!(
            err.starts_with("noted: error: this address fails its check"),
            "{err}"
        );
        assert!(
            !err.contains("cloning") && !err.contains("updating"),
            "{err}"
        );
    }
    assert_eq!(sb.argv(), "git [--version]\ngit [--version]\n");
}

/// R176-4: `.noted/repos` that is a link is not listed, and gets no advice to remove anything.
#[test]
fn doctor_does_not_look_behind_a_repos_directory_that_is_a_link() {
    let sb = Sandbox::new();
    let store = sb.store("store-v12", "store");
    sb.ok(&store, &["repo", "add", ITEM, "OWNER/REPO"]);
    let target = sb.root().join("elsewhere");
    fs::create_dir_all(target.join("01JF0000000000000000000000-zzzzzz")).unwrap();
    let repos = store.join(".noted/repos");
    let _ = fs::remove_dir_all(&repos);
    std::os::unix::fs::symlink(&target, &repos).unwrap();
    let (_, out, err) = sb.run(&store, &["doctor"]);
    let notes: Vec<&str> = out.lines().filter(|l| l.starts_with("note: ")).collect();
    assert_eq!(notes.len(), 1, "{out}\n{err}");
    assert!(
        notes[0].contains("is a link; its entries are not listed"),
        "{notes:?}"
    );
    assert!(!out.contains("rm -r") && !out.contains("-zzzzzz"), "{out}");
    assert!(target.join("01JF0000000000000000000000-zzzzzz").is_dir());
}
