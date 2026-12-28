//! The command line as WP-00 left it: every command of `docs/DESIGN.md` §6 has a `--help`,
//! and a command that no work package has implemented yet says so and exits with 1.
//!
//! A work package that implements a command moves its lines from `NOT_IMPLEMENTED` to
//! `IMPLEMENTED` (the `--help` check stays) and tests the command in its own test file.

use assert_cmd::Command;
use predicates::prelude::*;

/// Commands that still are stubs, each with the fewest arguments that parse.
const NOT_IMPLEMENTED: &[&[&str]] = &[];

/// Commands that a work package has implemented; only their `--help` is checked here.
const IMPLEMENTED: &[&[&str]] = &[
    &["todo", "needs", "a", "1"],
    &["todo", "note", "a", "1"],
    &["todo", "stage", "add", "a", "A"],
    &["todo", "stage", "rename", "a", "1", "A"],
    &["todo", "stage", "mv", "a", "1", "2"],
    &["todo", "stage", "rm", "a", "1"],
    &["workflow", "stages", "paper"],
    &["workflow", "stage", "paper", "add", "A"],
    &["workflow", "stage", "paper", "rename", "1", "A"],
    &["workflow", "stage", "paper", "describe", "1"],
    &["workflow", "stage", "paper", "needs", "1"],
    &["workflow", "stage", "paper", "mv", "1", "2"],
    &["workflow", "stage", "paper", "rm", "1"],
    &["label", "ls"],
    &["label", "add", "a", "x"],
    &["label", "remove", "a", "x"],
    &["label", "define", "x"],
    &["label", "rename", "x", "y"],
    &["label", "delete", "x"],
    &["board"],
    &["board", "init"],
    &["board", "columns"],
    &["board", "mv", "a", "--unsorted"],
    &[],
    &["clone", "http://127.0.0.1:1"],
    &["remote", "set", "http://127.0.0.1:1"],
    &["remote", "show"],
    &["remote", "remove"],
    &["login"],
    &["sync"],
    &["status"],
    &["conflicts"],
    &["conflicts", "list"],
    &["conflicts", "show", "01JD0000000000000000000000"],
    &["conflicts", "restore", "01JD0000000000000000000000"],
    &["conflicts", "drop", "01JD0000000000000000000000"],
    &["tui"],
    &["init"],
    &["add", "A title"],
    &["ls"],
    &["tree"],
    &["show", "01JD00"],
    &["edit", "01JD00"],
    &["mv", "01JD00", "--root"],
    &["rm", "01JD00"],
    &["todo", "ls"],
    &["todo", "set", "01JD00", "1", "done"],
    &["todo", "tick", "01JD00"],
    &["todo", "cancel", "01JD00"],
    &["todo", "reopen", "01JD00"],
    &["link", "01JD00", "https://example.org/"],
    &["attach", "01JD00", "slides.pdf"],
    &["unlink", "01JD00", "r2k9vd"],
    &["archive", "01JD00"],
    &["repo", "add", "01JD00", "OWNER/REPO"],
    &["repo", "edit", "01JD00"],
    &["repo", "clone", "01JD00"],
    &["repo", "update", "01JD00"],
    &["repo", "status", "01JD00"],
    &["repo", "path", "01JD00"],
    &["workflow", "ls"],
    &["workflow", "new", "paper"],
    &["workflow", "edit", "paper"],
    &["doctor"],
    &["serve"],
    &["server", "hash-password"],
    &["server", "token", "create", "laptop"],
    &["server", "token", "revoke", "laptop"],
];

/// The command groups, which have a `--help` of their own.
const GROUPS: &[&[&str]] = &[
    &["label"],
    &["repo"],
    &["workflow", "stage", "paper"],
    &["remote"],
    &["conflicts"],
    &["todo"],
    &["workflow"],
    &["server"],
    &["server", "token"],
];

fn noted(dir: &std::path::Path) -> Command {
    let mut command = Command::cargo_bin("noted").expect("the noted binary is built");
    command
        .current_dir(dir)
        .env_remove("NOTED_STORE")
        .env_remove("NOTED_CONFIG");
    command
}

#[test]
fn every_command_has_help() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    for args in NOT_IMPLEMENTED.iter().chain(IMPLEMENTED).chain(GROUPS) {
        noted(dir.path())
            .args(*args)
            .arg("--help")
            .assert()
            .success()
            .stdout(predicate::str::contains("Usage: noted"))
            .stderr(predicate::str::is_empty());
    }
}

#[test]
fn help_lists_the_commands_of_the_design() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let assert = noted(dir.path()).arg("--help").assert().success();
    let out = String::from_utf8_lossy(&assert.get_output().stdout).into_owned();
    for name in [
        "init",
        "clone",
        "remote",
        "login",
        "sync",
        "status",
        "conflicts",
        "tui",
        "serve",
        "add",
        "ls",
        "tree",
        "show",
        "edit",
        "mv",
        "rm",
        "todo",
        "link",
        "attach",
        "unlink",
        "label",
        "board",
        "archive",
        "repo",
        "workflow",
        "doctor",
        "server",
    ] {
        assert!(
            out.lines()
                .any(|line| line.trim_start().starts_with(&format!("{name} "))),
            "--help does not list {name}:\n{out}"
        );
    }
}

#[test]
fn stubs_say_not_implemented_and_exit_with_1() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    for args in NOT_IMPLEMENTED {
        noted(dir.path())
            .args(*args)
            .assert()
            .code(1)
            .stdout(predicate::str::is_empty())
            .stderr(predicate::eq("noted: error: not implemented\n"));
    }
}

#[test]
fn a_usage_error_exits_with_2() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    for args in [
        &["frobnicate"][..],
        &["mv", "01JD00"],
        &["todo", "set", "01JD00", "1", "finished"],
    ] {
        noted(dir.path())
            .args(args)
            .assert()
            .code(2)
            .stdout(predicate::str::is_empty());
    }
}

#[test]
fn label_and_tag_flags_keep_the_same_listing_and_json_keys() {
    let dir = tempfile::tempdir().unwrap();
    noted(dir.path()).arg("init").assert().success();
    noted(dir.path())
        .args([
            "add", "--todo", "--tag", "legacy", "--label", "current", "Example",
        ])
        .assert()
        .success();
    let listing = |flag: &str| {
        noted(dir.path())
            .args(["todo", "ls", flag, "legacy", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout
            .clone()
    };
    let legacy = listing("--tag");
    assert_eq!(legacy, listing("--label"));
    let rows: Vec<serde_json::Value> = serde_json::from_slice(&legacy).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["title"], "Example");
    assert_eq!(rows[0]["tags"], serde_json::json!(["current", "legacy"]));
    assert!(rows[0].get("labels").is_none());
}

#[test]
fn board_globals_do_not_conflict_with_actions() {
    let dir = tempfile::tempdir().unwrap();
    noted(dir.path()).arg("init").assert().success();
    noted(dir.path())
        .args(["init", "example"])
        .assert()
        .success();
    let card = noted(dir.path())
        .args(["--store", "example", "add", "--todo", "card"])
        .assert()
        .success();
    let id = std::str::from_utf8(&card.get_output().stdout)
        .unwrap()
        .trim();
    for args in [
        "-q board init",
        "board -q init",
        "board init -q",
        "--store example board mv ref --unsorted",
        "board --store example mv ref --unsorted",
        "board mv ref --unsorted --store example",
    ] {
        noted(dir.path())
            .args(
                args.split_whitespace()
                    .map(|arg| if arg == "ref" { id } else { arg }),
            )
            .assert()
            .success();
    }
    for args in [
        "board --json init",
        "board init --json",
        "board -q -v init",
        "-v board init -q",
        "board -q init -v",
        "board mv ref col --unsorted",
        "board mv ref --unsorted --before x --top",
    ] {
        noted(dir.path())
            .args(args.split_whitespace())
            .assert()
            .code(2);
    }
}

#[test]
fn stage_help_distinguishes_slug_from_action_and_option_value() {
    let dir = tempfile::tempdir().unwrap();
    for slug in ["add", "help", "paper"] {
        for flag in ["-h", "--help"] {
            let command = ["workflow", "stage", "--store", "add", slug];
            noted(dir.path())
                .args(command)
                .args(["-q", flag])
                .assert()
                .success()
                .stdout(predicate::str::contains("Stage actions:"));
            noted(dir.path())
                .args(command)
                .args(["-q", "add", flag])
                .assert()
                .success()
                .stdout(predicate::str::contains("<NAME>"))
                .stdout(predicate::str::contains("Stage actions:").not());
        }
    }
}
