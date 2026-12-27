//! The argument vectors of C0 to C10 as lists (`DESIGN.md` §5.8 rules 1, 3, 4 and 5), the mode and
//! the timeout of each call, `GitArg::value`, and the audit that every recorded call is one of
//! the eleven. No process is started: `FakeGit` only.

#![forbid(unsafe_code)]

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

use noted_core::ItemId;
use noted_core::limits;
use noted_core::repository::Repository;
use noted_git::env::{Calls, HARDEN, Place, TipSource, audit};
use noted_git::{
    CallKind, Cancel, FakeAnswer, FakeGit, GitArg, GitCall, GitError, GitFailure, GitRunner, Mode,
    SizeWatch,
};

const STORE: &str = "/store";
const RID: &str = "abc123";
const PIN: &str = "4f0b6a5c0d3e9a1b2c3d4e5f60718293a4b5c6d7";
const OLD: &str = "9aa1c20e7d6c5b4a39281706f5e4d3c2b1a09f8e";

fn item() -> ItemId {
    ItemId::from_parts(1_700_000_000_000, 7)
}

fn calls(mode: Mode) -> Calls {
    Calls::with_lookup(Path::new(STORE), &item(), RID, mode, &|_| None).expect("calls")
}

fn repos() -> String {
    format!("{STORE}/.noted/repos")
}

fn dir() -> String {
    format!("{}/{}-{RID}", repos(), item())
}

fn new_dir() -> String {
    format!("{}/.new-{}-{RID}", repos(), item())
}

fn strings(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|part| (*part).to_string()).collect()
}

/// The `HARDEN` list written out, not read from the code under test.
fn harden() -> Vec<String> {
    strings(&[
        "-c",
        "core.hooksPath=/dev/null",
        "-c",
        "core.fsmonitor=false",
        "-c",
        "core.askPass=",
        "-c",
        "submodule.recurse=false",
        "-c",
        "transfer.fsckObjects=true",
        "-c",
        "fetch.fsckObjects=true",
        "-c",
        "gc.auto=0",
        "-c",
        "maintenance.auto=false",
        "-c",
        "advice.detachedHead=false",
        "-c",
        "color.ui=never",
        "-c",
        "http.lowSpeedLimit=1000",
        "-c",
        "http.lowSpeedTime=60",
    ])
}

fn global(dir: &str) -> Vec<String> {
    vec![
        format!("--git-dir={dir}/.git"),
        format!("--work-tree={dir}"),
    ]
}

fn join(parts: &[Vec<String>]) -> Vec<String> {
    parts.concat()
}

fn repository<'a>(address: &'a str, git_ref: Option<&'a str>) -> Repository<'a> {
    Repository {
        address,
        git_ref,
        pin: None,
    }
}

const ADDRESS: &str = "https://example.org/team/repo.git";

/// Every call of C0 to C10, built the way an action builds them (the order of the table).
fn all_calls(calls: &Calls) -> Vec<GitCall> {
    vec![
        calls.version(),
        calls
            .clone_new(&repository(ADDRESS, Some("main")), Some(1), None)
            .unwrap(),
        calls.has_commit(Place::Clone, PIN).unwrap(),
        calls
            .fetch_tip(Place::Clone, TipSource::Branch("main"))
            .unwrap(),
        calls.fetch_commit(Place::Clone, PIN).unwrap(),
        calls.switch(Place::Clone, PIN).unwrap(),
        calls.status(Place::Clone).unwrap(),
        calls.origin(Place::Clone).unwrap(),
        calls.orphan(Place::Clone).unwrap(),
        calls.ancestor(Place::Clone, PIN, "HEAD").unwrap(),
        calls.count(Place::Clone, PIN, "HEAD").unwrap(),
        calls.shallow(Place::Clone).unwrap(),
    ]
}

#[test]
fn harden_is_the_list_of_the_design_and_has_no_filter_key() {
    let from_code: Vec<String> = HARDEN
        .iter()
        .flat_map(|option| ["-c".to_string(), (*option).to_string()])
        .collect();
    assert_eq!(from_code, harden());
    assert!(HARDEN.iter().all(|option| !option.starts_with("filter.")));
}

#[test]
fn c0_version() {
    let call = calls(Mode::Batch).version();
    assert_eq!(call.kind, CallKind::Version);
    assert_eq!(call.args_lossy(), strings(&["--version"]));
    assert_eq!(call.dir, PathBuf::from(repos()));
    assert_eq!(call.mode, Mode::Batch);
    assert_eq!(call.timeout, limits::GIT_LOCAL_TIMEOUT);
    assert!(call.size_watch.is_none());
}

#[test]
fn c1_clone_with_branch_and_depth() {
    let call = calls(Mode::Batch)
        .clone_new(&repository(ADDRESS, Some("release/1.2")), Some(1), None)
        .unwrap();
    assert_eq!(call.kind, CallKind::Clone);
    assert_eq!(
        call.args_lossy(),
        join(&[
            harden(),
            strings(&[
                "clone",
                "--no-recurse-submodules",
                "--template=",
                "--origin=origin",
                "--progress",
                "--branch=release/1.2",
                "--depth=1",
                "--",
                ADDRESS,
            ]),
            vec![new_dir()],
        ])
    );
    assert_eq!(call.dir, PathBuf::from(repos()));
    assert_eq!(call.mode, Mode::Batch);
    assert_eq!(call.timeout, limits::GIT_CLONE_TIMEOUT);
}

#[test]
fn c1_clone_without_reference_or_depth() {
    let call = calls(Mode::Batch)
        .clone_new(&repository(ADDRESS, None), None, None)
        .unwrap();
    assert_eq!(
        call.args_lossy(),
        join(&[
            harden(),
            strings(&[
                "clone",
                "--no-recurse-submodules",
                "--template=",
                "--origin=origin",
                "--progress",
                "--",
                ADDRESS,
            ]),
            vec![new_dir()],
        ])
    );
}

#[test]
fn c1_gets_the_clone_address_never_the_stored_one() {
    let call = calls(Mode::Batch)
        .clone_new(&repository("team/repo", None), None, None)
        .unwrap();
    let args = call.args_lossy();
    assert!(args.contains(&"https://github.com/team/repo.git".to_string()));
    assert!(!args.contains(&"team/repo".to_string()));
}

#[test]
fn c1_size_watch_names_the_new_directory_and_the_limit() {
    let calls = calls(Mode::Batch);
    let by_default = calls
        .clone_new(&repository(ADDRESS, None), None, None)
        .unwrap();
    assert_eq!(
        by_default.size_watch,
        Some(SizeWatch {
            dir: PathBuf::from(new_dir()),
            max_bytes: limits::CLONE_MAX_BYTES,
        })
    );
    let by_option = calls
        .clone_new(&repository(ADDRESS, None), None, Some(8 << 30))
        .unwrap();
    assert_eq!(
        by_option.size_watch.map(|watch| watch.max_bytes),
        Some(8 << 30)
    );
}

#[test]
fn c2_has_commit() {
    let call = calls(Mode::Batch).has_commit(Place::Clone, PIN).unwrap();
    assert_eq!(call.kind, CallKind::HasCommit);
    assert_eq!(
        call.args_lossy(),
        join(&[
            global(&dir()),
            harden(),
            strings(&[
                "rev-parse",
                "--verify",
                "--quiet",
                "--end-of-options",
                &format!("{PIN}^{{commit}}"),
            ]),
        ])
    );
    assert_eq!(call.timeout, limits::GIT_LOCAL_TIMEOUT);
}

#[test]
fn c2_works_in_the_new_directory_too() {
    let call = calls(Mode::Batch)
        .has_commit(Place::New, "refs/noted/tip")
        .unwrap();
    let args = call.args_lossy();
    assert_eq!(&args[..2], global(&new_dir()).as_slice());
    assert_eq!(args.last().unwrap(), "refs/noted/tip^{commit}");
}

#[test]
fn c3_fetch_the_tip_of_a_branch_a_tag_and_the_default() {
    let calls = calls(Mode::Batch);
    for (source, spec) in [
        (TipSource::Branch("main"), "+refs/heads/main:refs/noted/tip"),
        (TipSource::Tag("v1.0"), "+refs/tags/v1.0:refs/noted/tip"),
        (TipSource::Head, "+HEAD:refs/noted/tip"),
    ] {
        let call = calls.fetch_tip(Place::Clone, source).unwrap();
        assert_eq!(call.kind, CallKind::FetchTip);
        assert_eq!(
            call.args_lossy(),
            join(&[
                global(&dir()),
                harden(),
                strings(&[
                    "fetch",
                    "--no-recurse-submodules",
                    "--no-tags",
                    "--refmap=",
                    "--progress",
                    "--",
                    "origin",
                    spec,
                ]),
            ])
        );
        assert_eq!(call.timeout, limits::GIT_FETCH_TIMEOUT);
        assert_eq!(call.mode, Mode::Batch);
    }
}

#[test]
fn c3b_fetch_a_commit_by_id() {
    let call = calls(Mode::Batch).fetch_commit(Place::Clone, PIN).unwrap();
    assert_eq!(call.kind, CallKind::FetchCommit);
    assert_eq!(
        call.args_lossy(),
        join(&[
            global(&dir()),
            harden(),
            strings(&[
                "fetch",
                "--no-recurse-submodules",
                "--no-tags",
                "--refmap=",
                "--progress",
                "--",
                "origin",
                &format!("+{PIN}:refs/noted/pin"),
            ]),
        ])
    );
    assert_eq!(call.timeout, limits::GIT_FETCH_TIMEOUT);
}

#[test]
fn c4_switch_detached_with_the_commit_peeled() {
    let call = calls(Mode::Batch).switch(Place::Clone, PIN).unwrap();
    assert_eq!(call.kind, CallKind::Switch);
    assert_eq!(
        call.args_lossy(),
        join(&[
            global(&dir()),
            harden(),
            strings(&[
                "switch",
                "--quiet",
                "--detach",
                "--no-recurse-submodules",
                "--no-overwrite-ignore",
                "--",
                &format!("{PIN}^{{commit}}"),
            ]),
        ])
    );
    assert_eq!(call.timeout, limits::GIT_LOCAL_TIMEOUT);
}

#[test]
fn c5_status() {
    let call = calls(Mode::Batch).status(Place::Clone).unwrap();
    assert_eq!(call.kind, CallKind::State);
    assert_eq!(
        call.args_lossy(),
        join(&[
            global(&dir()),
            harden(),
            strings(&[
                "status",
                "--porcelain=v2",
                "--branch",
                "-z",
                "--untracked-files=no",
                "--ignore-submodules=all",
            ]),
        ])
    );
}

#[test]
fn c6_origin_is_a_read_of_one_key() {
    let call = calls(Mode::Batch).origin(Place::Clone).unwrap();
    assert_eq!(call.kind, CallKind::Origin);
    assert_eq!(
        call.args_lossy(),
        join(&[
            global(&dir()),
            harden(),
            strings(&[
                "config",
                "--local",
                "--includes",
                "--get-all",
                "-z",
                "remote.origin.url"
            ]),
        ])
    );
}

#[test]
fn c7_orphan_test() {
    let call = calls(Mode::Batch).orphan(Place::Clone).unwrap();
    assert_eq!(call.kind, CallKind::Orphan);
    assert_eq!(
        call.args_lossy(),
        join(&[
            global(&dir()),
            harden(),
            strings(&[
                "for-each-ref",
                "--contains=HEAD",
                "--count=1",
                "--format=%(refname)",
                "refs/heads",
                "refs/tags",
                "refs/remotes",
                "refs/noted",
            ]),
        ])
    );
}

#[test]
fn c8_ancestor() {
    let call = calls(Mode::Batch)
        .ancestor(Place::Clone, PIN, "HEAD")
        .unwrap();
    assert_eq!(call.kind, CallKind::Ancestor);
    assert_eq!(
        call.args_lossy(),
        join(&[
            global(&dir()),
            harden(),
            strings(&["merge-base", "--is-ancestor", PIN, "HEAD"]),
        ])
    );
}

#[test]
fn c9_count() {
    let call = calls(Mode::Batch).count(Place::Clone, PIN, "HEAD").unwrap();
    assert_eq!(call.kind, CallKind::Count);
    assert_eq!(
        call.args_lossy(),
        join(&[
            global(&dir()),
            harden(),
            strings(&["rev-list", "--count", &format!("{PIN}..HEAD")]),
        ])
    );
}

#[test]
fn c10_shallow() {
    let call = calls(Mode::Batch).shallow(Place::Clone).unwrap();
    assert_eq!(call.kind, CallKind::Shallow);
    assert_eq!(
        call.args_lossy(),
        join(&[
            global(&dir()),
            harden(),
            strings(&["rev-parse", "--is-shallow-repository"]),
        ])
    );
}

#[test]
fn every_call_runs_in_the_repos_directory_and_starts_with_g_x_but_c0_and_c1() {
    for call in all_calls(&calls(Mode::Batch)) {
        assert_eq!(call.dir, PathBuf::from(repos()), "{:?}", call.kind);
        let args = call.args_lossy();
        match call.kind {
            CallKind::Version => {}
            CallKind::Clone => assert_eq!(&args[..2], ["-c", "core.hooksPath=/dev/null"]),
            _ => assert_eq!(&args[..2], global(&dir()).as_slice(), "{:?}", call.kind),
        }
    }
}

/// A call whose subcommand takes values from outside (an address, a refspec, a commit) puts them
/// after `--`. C2 uses `--end-of-options`; `merge-base` and `rev-list` take revisions, where a `--`
/// would start a list of paths, so their two values are commit ids that passed a check (below).
#[test]
fn values_from_outside_come_after_the_double_dash_and_never_start_with_a_dash() {
    for call in all_calls(&calls(Mode::Batch)) {
        let args = call.args_lossy();
        match call.kind {
            CallKind::Clone | CallKind::FetchTip | CallKind::FetchCommit | CallKind::Switch => {
                let at = args.iter().position(|arg| arg == "--").expect("a `--`");
                let after = &args[at + 1..];
                assert!(!after.is_empty(), "{:?}", call.kind);
                assert!(
                    after.iter().all(|arg| !arg.starts_with('-')),
                    "{:?}: {after:?}",
                    call.kind
                );
                assert_eq!(
                    args.iter().filter(|arg| *arg == "--").count(),
                    1,
                    "{:?}",
                    call.kind
                );
            }
            CallKind::HasCommit => {
                let at = args
                    .iter()
                    .position(|arg| arg == "--end-of-options")
                    .unwrap();
                assert_eq!(args.len(), at + 2);
                assert!(!args[at + 1].starts_with('-'));
            }
            _ => {}
        }
        // A value of the store, the clone or a person is never an option and never inside one,
        // except `--branch=REF` and the two directories of `G(X)`.
        for arg in args.iter().filter(|arg| arg.starts_with('-')) {
            let ours = arg.starts_with("--branch=")
                || arg.starts_with("--git-dir=")
                || arg.starts_with("--work-tree=");
            assert!(
                ours || (!arg.contains(ADDRESS) && !arg.contains(PIN)),
                "{arg}"
            );
        }
    }
}

#[test]
fn the_mode_and_the_timeout_of_each_call_in_batch_mode() {
    let expected = [
        (CallKind::Version, limits::GIT_LOCAL_TIMEOUT),
        (CallKind::Clone, limits::GIT_CLONE_TIMEOUT),
        (CallKind::HasCommit, limits::GIT_LOCAL_TIMEOUT),
        (CallKind::FetchTip, limits::GIT_FETCH_TIMEOUT),
        (CallKind::FetchCommit, limits::GIT_FETCH_TIMEOUT),
        (CallKind::Switch, limits::GIT_LOCAL_TIMEOUT),
        (CallKind::State, limits::GIT_LOCAL_TIMEOUT),
        (CallKind::Origin, limits::GIT_LOCAL_TIMEOUT),
        (CallKind::Orphan, limits::GIT_LOCAL_TIMEOUT),
        (CallKind::Ancestor, limits::GIT_LOCAL_TIMEOUT),
        (CallKind::Count, limits::GIT_LOCAL_TIMEOUT),
        (CallKind::Shallow, limits::GIT_LOCAL_TIMEOUT),
    ];
    let built = all_calls(&calls(Mode::Batch));
    assert_eq!(built.len(), expected.len());
    for (call, (kind, timeout)) in built.iter().zip(expected) {
        assert_eq!(call.kind, kind);
        assert_eq!(call.timeout, timeout, "{kind:?}");
        assert_eq!(call.mode, Mode::Batch, "{kind:?}");
    }
    assert_eq!(limits::GIT_CLONE_TIMEOUT, Duration::from_secs(30 * 60));
    assert_eq!(limits::GIT_FETCH_TIMEOUT, Duration::from_secs(10 * 60));
    assert_eq!(limits::GIT_LOCAL_TIMEOUT, Duration::from_secs(30));
}

#[test]
fn interactive_mode_reaches_the_network_calls_only_and_has_no_timeout_and_no_size_watch() {
    for call in all_calls(&calls(Mode::Interactive)) {
        match call.kind {
            CallKind::Clone | CallKind::FetchTip | CallKind::FetchCommit => {
                assert_eq!(call.mode, Mode::Interactive, "{:?}", call.kind);
                assert_eq!(call.timeout, Duration::ZERO, "{:?}", call.kind);
                assert!(call.size_watch.is_none(), "{:?}", call.kind);
            }
            // A call that `noted` reads the answer of is never given the terminal.
            kind => {
                assert_eq!(call.mode, Mode::Batch, "{kind:?}");
                assert_eq!(call.timeout, limits::GIT_LOCAL_TIMEOUT, "{kind:?}");
            }
        }
    }
}

#[test]
fn git_arg_value_refuses_a_leading_dash_an_empty_value_and_a_nul() {
    for bad in [
        "-x",
        "--upload-pack=x",
        "-",
        "--",
        "-oProxyCommand=x",
        "",
        "a\0b",
    ] {
        assert!(
            matches!(GitArg::value(bad), Err(GitFailure::BadValue(_))),
            "{bad:?}"
        );
    }
    for good in [
        "main",
        "a-b",
        "https://example.org/x.git",
        "x -y",
        "refs/noted/tip",
    ] {
        assert_eq!(GitArg::value(good).unwrap().as_os_str(), good);
    }
    assert_eq!(GitArg::flag("--progress").as_os_str(), "--progress");
}

#[test]
fn a_call_that_cannot_be_built_is_bad_value_and_nothing_is_recorded() {
    let calls = calls(Mode::Batch);
    let upper = "A".repeat(40);
    let bad_commits = [
        "-rf",
        "--upload-pack=x",
        "",
        "abc",
        "main",
        upper.as_str(),
        "HEAD~1",
    ];
    let is_bad =
        |result: Result<GitCall, GitFailure>| matches!(result, Err(GitFailure::BadValue(_)));
    for bad in bad_commits {
        assert!(is_bad(calls.has_commit(Place::Clone, bad)), "{bad:?}");
        assert!(is_bad(calls.switch(Place::Clone, bad)), "{bad:?}");
        assert!(is_bad(calls.fetch_commit(Place::Clone, bad)), "{bad:?}");
        assert!(is_bad(calls.ancestor(Place::Clone, bad, "HEAD")), "{bad:?}");
        assert!(is_bad(calls.ancestor(Place::Clone, "HEAD", bad)), "{bad:?}");
        assert!(is_bad(calls.count(Place::Clone, bad, "HEAD")), "{bad:?}");
        assert!(is_bad(calls.count(Place::Clone, "HEAD", bad)), "{bad:?}");
    }
    for bad in [
        "-x",
        "--upload-pack=x",
        "",
        "refs/heads/x",
        "a b",
        "x;y",
        "-",
    ] {
        assert!(
            matches!(
                calls.fetch_tip(Place::Clone, TipSource::Branch(bad)),
                Err(GitFailure::BadValue(_))
            ),
            "{bad:?}"
        );
        assert!(
            matches!(
                calls.fetch_tip(Place::Clone, TipSource::Tag(bad)),
                Err(GitFailure::BadValue(_))
            ),
            "{bad:?}"
        );
        assert!(
            matches!(
                calls.clone_new(&repository(ADDRESS, Some(bad)), None, None),
                Err(GitFailure::BadValue(_))
            ),
            "{bad:?}"
        );
    }
    for bad in [
        "-oProxyCommand=touch x",
        "--upload-pack=x",
        "ext::sh -c x",
        "file:///etc",
        "",
        "http://",
    ] {
        assert!(
            matches!(
                calls.clone_new(&repository(bad, None), None, None),
                Err(GitFailure::BadValue(_))
            ),
            "{bad:?}"
        );
    }
    assert!(matches!(
        calls.clone_new(&repository(ADDRESS, None), Some(0), None),
        Err(GitFailure::BadValue(_))
    ));
    let runner = FakeGit::new();
    assert!(runner.calls().is_empty());
}

#[test]
fn a_resource_id_that_is_not_a_short_id_builds_no_calls() {
    for rid in [
        "", "ABC123", "abc12", "abc1234", "ab/123", "-bc123", "abc12.",
    ] {
        assert!(
            matches!(
                Calls::with_lookup(Path::new(STORE), &item(), rid, Mode::Batch, &|_| None),
                Err(GitFailure::BadValue(_))
            ),
            "{rid:?}"
        );
    }
}

#[test]
fn a_store_directory_that_starts_with_a_dash_is_made_absolute() {
    let calls =
        Calls::with_lookup(Path::new("-store"), &item(), RID, Mode::Batch, &|_| None).unwrap();
    let call = calls.status(Place::Clone).unwrap();
    assert!(
        call.args_lossy()[0].starts_with("--git-dir=/"),
        "{:?}",
        call.args_lossy()[0]
    );
    assert!(call.dir.is_absolute());
}

#[test]
fn the_clone_directories_and_the_lock_have_the_names_of_the_design() {
    let calls = calls(Mode::Batch);
    assert_eq!(calls.repos_dir(), Path::new(&repos()));
    assert_eq!(calls.clone_dir(), PathBuf::from(dir()));
    assert_eq!(calls.new_dir(), PathBuf::from(new_dir()));
    assert_eq!(
        calls.lock_path(),
        PathBuf::from(format!("{}/.lock-{}-{RID}", repos(), item()))
    );
}

#[test]
fn audit_accepts_all_eleven_calls_and_the_variants() {
    let calls = calls(Mode::Batch);
    for call in all_calls(&calls) {
        assert_eq!(audit(&call), Ok(()), "{:?}", call.kind);
    }
    for call in [
        calls.fetch_tip(Place::New, TipSource::Tag("v1")).unwrap(),
        calls.fetch_tip(Place::New, TipSource::Head).unwrap(),
        calls
            .clone_new(&repository(ADDRESS, None), None, None)
            .unwrap(),
        calls.count(Place::New, "refs/noted/tip", "HEAD").unwrap(),
        calls.ancestor(Place::New, "refs/noted/pin", PIN).unwrap(),
    ] {
        assert_eq!(audit(&call), Ok(()), "{:?}", call.args_lossy());
    }
}

fn mutated(call: &GitCall, change: impl FnOnce(&mut Vec<GitArg>)) -> GitCall {
    let mut call = call.clone();
    change(&mut call.args);
    call
}

#[test]
fn audit_refuses_what_is_not_one_of_c0_to_c10() {
    let calls = calls(Mode::Batch);
    let status = calls.status(Place::Clone).unwrap();
    let fetch = calls
        .fetch_tip(Place::Clone, TipSource::Branch("main"))
        .unwrap();
    let clone = calls
        .clone_new(&repository(ADDRESS, None), None, None)
        .unwrap();
    let mut refused: Vec<(&str, GitCall)> = Vec::new();
    for subcommand in [
        "push",
        "commit",
        "merge",
        "rebase",
        "pull",
        "reset",
        "clean",
        "stash",
        "gc",
        "prune",
        "remote",
        "submodule",
        "lfs",
        "checkout",
        "branch",
        "tag",
        "add",
    ] {
        refused.push((
            subcommand,
            mutated(&status, |args| args[26] = GitArg::flag(subcommand)),
        ));
    }
    refused.push((
        "config write",
        mutated(&calls.origin(Place::Clone).unwrap(), |args| {
            args.pop();
            args.push(GitArg::flag("user.name"));
            args.push(GitArg::flag("x"));
        }),
    ));
    refused.push((
        "config --global",
        mutated(&calls.origin(Place::Clone).unwrap(), |args| {
            args[27] = GitArg::flag("--global");
        }),
    ));
    refused.push((
        "an option before the subcommand",
        mutated(&status, |args| {
            args.insert(26, GitArg::flag("--exec-path=/tmp"))
        }),
    ));
    refused.push((
        "an extra argument",
        mutated(&status, |args| args.push(GitArg::flag("--output=/tmp/x"))),
    ));
    refused.push((
        "no HARDEN",
        mutated(&status, |args| {
            args.drain(2..24);
        }),
    ));
    refused.push((
        "HARDEN changed",
        mutated(&status, |args| {
            args[5] = GitArg::flag("core.hooksPath=/tmp/hooks")
        }),
    ));
    refused.push((
        "no --git-dir",
        mutated(&status, |args| {
            args.remove(0);
        }),
    ));
    refused.push((
        "--git-dir elsewhere",
        mutated(&status, |args| {
            args[0] = GitArg::flag("--git-dir=/elsewhere/.git");
        }),
    ));
    refused.push((
        "no --",
        mutated(&fetch, |args| {
            let at = args.iter().position(|a| a.as_os_str() == "--").unwrap();
            args.remove(at);
        }),
    ));
    refused.push((
        "an option as the refspec",
        mutated(&fetch, |args| {
            let last = args.len() - 1;
            args[last] = GitArg::flag("--upload-pack=touch /tmp/x");
        }),
    ));
    refused.push((
        "a remote that is not origin",
        mutated(&fetch, |args| {
            let at = args.iter().position(|a| a.as_os_str() == "origin").unwrap();
            args[at] = GitArg::flag("https://example.org/other.git");
        }),
    ));
    refused.push((
        "clone with an option as the address",
        mutated(&clone, |args| {
            let at = args.len() - 2;
            args[at] = GitArg::flag("--upload-pack=touch /tmp/x");
        }),
    ));
    refused.push((
        "clone into the final directory",
        mutated(&clone, |args| {
            let last = args.len() - 1;
            args[last] = GitArg::flag(Box::leak(dir().into_boxed_str()));
        }),
    ));
    refused.push((
        "--version with more",
        mutated(&calls.version(), |args| {
            args.push(GitArg::flag("--build-options"))
        }),
    ));
    for (what, call) in refused {
        assert!(audit(&call).is_err(), "{what}: {:?}", call.args_lossy());
    }
}

#[test]
fn audit_wants_c6_to_read_every_value_of_the_key_and_refuses_the_last_one_only() {
    let origin = calls(Mode::Batch).origin(Place::Clone).unwrap();
    let words = origin.args_lossy();
    let at = words.iter().position(|w| w == "config").unwrap();
    assert_eq!(
        words[at..],
        [
            "config",
            "--local",
            "--includes",
            "--get-all",
            "-z",
            "remote.origin.url"
        ]
    );
    assert_eq!(audit(&origin), Ok(()));

    let get = mutated(&origin, |args| {
        args.remove(at + 2);
        args[at + 2] = GitArg::flag("--get");
    });
    assert_eq!(
        get.args_lossy()[at..],
        ["config", "--local", "--get", "-z", "remote.origin.url"]
    );
    let without_includes = mutated(&origin, |args| {
        args.remove(at + 2);
    });
    assert_eq!(
        without_includes.args_lossy()[at..],
        ["config", "--local", "--get-all", "-z", "remote.origin.url"]
    );
    let refused = [
        ("--get, the v1 vector: the last value", get),
        (
            "--get-all without --includes, the round 3 vector: it skips an included url",
            without_includes,
        ),
        (
            "--no-includes in the place of --includes",
            mutated(&origin, |args| args[at + 2] = GitArg::flag("--no-includes")),
        ),
        (
            "--get-all without -z",
            mutated(&origin, |args| {
                args.remove(at + 4);
            }),
        ),
        (
            "--get before --get-all",
            mutated(&origin, |args| args.insert(at + 3, GitArg::flag("--get"))),
        ),
        (
            "--get-regexp",
            mutated(&origin, |args| args[at + 3] = GitArg::flag("--get-regexp")),
        ),
        (
            "another key",
            mutated(&origin, |args| {
                args[at + 5] = GitArg::flag("remote.origin.pushurl")
            }),
        ),
    ];
    for (what, call) in refused {
        let message = audit(&call).expect_err(what);
        assert!(message.contains("Origin"), "{what}: {message}");
    }
}

#[test]
fn audit_refuses_a_kind_that_does_not_match_the_arguments() {
    let calls = calls(Mode::Batch);
    let mut call = calls.status(Place::Clone).unwrap();
    call.kind = CallKind::Origin;
    assert!(audit(&call).is_err());
}

#[test]
fn the_fake_logs_every_call_and_answers_in_order() {
    let calls = calls(Mode::Batch);
    let runner = FakeGit::with_answers([
        FakeAnswer::ok("git version 2.39.5 (Apple Git-154)\n"),
        FakeAnswer::ok("a\n"),
    ]);
    let cancel = Cancel::new();
    let first = runner.run(&calls.version(), &cancel, &mut |_| {}).unwrap();
    assert_eq!(first.code, Some(0));
    assert_eq!(first.stdout, b"git version 2.39.5 (Apple Git-154)\n");
    let second = runner
        .run(&calls.status(Place::Clone).unwrap(), &cancel, &mut |_| {})
        .unwrap();
    assert_eq!(second.stdout, b"a\n");
    assert!(matches!(
        runner.run(&calls.shallow(Place::Clone).unwrap(), &cancel, &mut |_| {}),
        Err(GitError::NoAnswer)
    ));
    assert_eq!(
        runner.kinds(),
        [CallKind::Version, CallKind::State, CallKind::Shallow]
    );
    assert_eq!(runner.calls().len(), 3);
    assert_eq!(runner.unused(), 0);
}

#[test]
fn the_fake_cleans_what_it_reports_and_what_it_returns() {
    let calls = calls(Mode::Batch);
    let runner = FakeGit::with_answers([FakeAnswer::code(
        128,
        &[
            "remote: \u{1b}[31mdanger\u{1b}[0m \u{1b}]0;title\u{7}",
            "fatal: \u{202e}x\u{9b}",
        ],
    )
    .with_progress(&["Receiving objects: \u{1b}[2K 10%"])]);
    let mut seen = Vec::new();
    let output = runner_run(&runner, &calls.version(), &mut seen);
    assert_eq!(seen, ["Receiving objects:  10%"]);
    assert_eq!(output.code, Some(128));
    assert_eq!(output.stderr_tail, ["remote: danger", "fatal: x"]);
}

fn runner_run(runner: &FakeGit, call: &GitCall, seen: &mut Vec<String>) -> noted_git::GitOutput {
    runner
        .run(call, &Cancel::new(), &mut |line| {
            seen.push(line.to_string())
        })
        .unwrap()
}

#[test]
fn the_fake_stops_on_a_cancelled_token_and_keeps_its_answer() {
    let calls = calls(Mode::Batch);
    let runner = FakeGit::with_answers([FakeAnswer::ok("x")]);
    let cancel = Cancel::new();
    cancel.cancel();
    assert!(cancel.is_cancelled());
    assert!(matches!(
        runner.run(&calls.version(), &cancel, &mut |_| {}),
        Err(GitError::Stopped)
    ));
    assert_eq!(runner.unused(), 1);
    let copy = cancel.clone();
    assert!(copy.is_cancelled());
    assert!(!Cancel::new().is_cancelled());
}

#[test]
fn the_fake_keeps_an_answer_for_another_kind_of_call() {
    let calls = calls(Mode::Batch);
    let runner = FakeGit::with_answers([FakeAnswer::ok("x").expecting(CallKind::State)]);
    let cancel = Cancel::new();
    assert!(matches!(
        runner.run(&calls.version(), &cancel, &mut |_| {}),
        Err(GitError::Io(_))
    ));
    assert_eq!(runner.unused(), 1);
    assert!(
        runner
            .run(&calls.status(Place::Clone).unwrap(), &cancel, &mut |_| {})
            .is_ok()
    );
}

#[test]
fn the_fake_refuses_a_call_that_is_not_one_of_c0_to_c10_and_logs_it() {
    let calls = calls(Mode::Batch);
    let mut push = calls.status(Place::Clone).unwrap();
    push.args[26] = GitArg::flag("push");
    let runner = FakeGit::with_answers([FakeAnswer::ok("x")]);
    let result = runner.run(&push, &Cancel::new(), &mut |_| {});
    assert!(matches!(result, Err(GitError::NotAllowed(_))));
    assert_eq!(runner.calls().len(), 1);
    assert_eq!(runner.unused(), 1);
}

/// What an action may record: the subcommand is one of ten words, and the one `config` call is C6.
#[test]
fn the_subcommands_of_the_eleven_calls_are_the_allowed_ten_and_config_is_the_read_c6() {
    let allowed = [
        "--version",
        "clone",
        "rev-parse",
        "fetch",
        "switch",
        "status",
        "config",
        "for-each-ref",
        "merge-base",
        "rev-list",
    ];
    let mut seen = Vec::new();
    let mut configs = Vec::new();
    let calls = calls(Mode::Batch);
    let mut every = all_calls(&calls);
    every.push(calls.fetch_tip(Place::New, TipSource::Head).unwrap());
    for call in every {
        let args = call.args_lossy();
        let subcommand = match call.kind {
            CallKind::Version => args[0].clone(),
            CallKind::Clone => args[24].clone(),
            _ => args[26].clone(),
        };
        assert!(allowed.contains(&subcommand.as_str()), "{subcommand}");
        if subcommand == "config" {
            configs.push(call.args_lossy());
        }
        seen.push(subcommand);
    }
    assert_eq!(
        configs,
        [join(&[
            global(&dir()),
            harden(),
            strings(&[
                "config",
                "--local",
                "--includes",
                "--get-all",
                "-z",
                "remote.origin.url"
            ]),
        ])]
    );
    for subcommand in [
        "push", "commit", "merge", "rebase", "pull", "reset", "clean", "stash", "gc",
    ] {
        assert!(!seen.iter().any(|s| s == subcommand));
    }
}

#[test]
fn a_hostile_branch_or_pin_never_becomes_an_option() {
    let calls = calls(Mode::Batch);
    // A branch is only ever `--branch=REF` or part of a refspec; a pin only `PIN^{commit}` or `+PIN:…`.
    let call = calls
        .clone_new(&repository(ADDRESS, Some("a+b-c")), None, None)
        .unwrap();
    assert!(call.args_lossy().contains(&"--branch=a+b-c".to_string()));
    let call = calls
        .fetch_tip(Place::Clone, TipSource::Branch("a+b-c"))
        .unwrap();
    assert!(
        call.args_lossy()
            .contains(&"+refs/heads/a+b-c:refs/noted/tip".to_string())
    );
    let call = calls.fetch_commit(Place::Clone, OLD).unwrap();
    assert_eq!(
        call.args_lossy().last().unwrap(),
        &format!("+{OLD}:refs/noted/pin")
    );
}

#[test]
fn the_working_directory_is_the_repos_directory_of_this_store() {
    let other = Calls::with_lookup(
        Path::new("/elsewhere/store"),
        &item(),
        RID,
        Mode::Batch,
        &|_| None,
    )
    .unwrap();
    assert_eq!(
        other.version().dir,
        PathBuf::from("/elsewhere/store/.noted/repos")
    );
    let env: &Vec<(OsString, OsString)> = &other.version().env;
    assert!(env.iter().any(
        |(name, value)| name == "GIT_CEILING_DIRECTORIES" && value == "/elsewhere/store/.noted"
    ));
}
