//! The environment of a call (`DESIGN.md` §5.8 rule 2, `repositories.md` §6.3) and `choose_mode`.
//!
//! Most cases give the builder the caller's environment as a table, so that they depend on no
//! variable of the machine that runs them; one reads this process's own environment and checks
//! that only the list gets through. No case sets a variable: that needs `unsafe`.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::time::Duration;

use noted_core::ItemId;
use noted_core::limits;
use noted_core::repository::Repository;
use noted_git::env::{Calls, Place, TipSource, audit, command_env, process_env};
use noted_git::{CallKind, GitArg, GitCall, Mode, SizeWatch, choose_mode};

const STORE: &str = "/store";
const STATE: &str = "/store/.noted";
const ADDRESS: &str = "https://example.org/team/repo.git";

const SSH_BATCH: &str =
    "ssh -o BatchMode=yes -o ConnectTimeout=20 -o ServerAliveInterval=15 -o ServerAliveCountMax=4";
const SSH_INTERACTIVE: &str =
    "ssh -o ConnectTimeout=20 -o ServerAliveInterval=15 -o ServerAliveCountMax=4";

/// What the caller has that git may get.
const ALLOWED: [(&str, &str); 17] = [
    ("PATH", "/usr/bin:/bin"),
    ("HOME", "/home/test"),
    ("USER", "test"),
    ("LOGNAME", "test"),
    ("TMPDIR", "/var/tmp"),
    ("XDG_CONFIG_HOME", "/home/test/.config"),
    ("SSH_AUTH_SOCK", "/tmp/agent.sock"),
    ("http_proxy", "http://proxy.invalid:3128"),
    ("https_proxy", "http://proxy.invalid:3128"),
    ("all_proxy", "socks5://proxy.invalid:1080"),
    ("no_proxy", "localhost"),
    ("HTTP_PROXY", "http://proxy.invalid:3128"),
    ("HTTPS_PROXY", "http://proxy.invalid:3128"),
    ("ALL_PROXY", "socks5://proxy.invalid:1080"),
    ("NO_PROXY", "localhost"),
    ("SSL_CERT_FILE", "/etc/ssl/cert.pem"),
    ("SSL_CERT_DIR", "/etc/ssl/certs"),
];

/// What the caller may have set that must never reach git (and a few that `noted` sets itself,
/// to its own value).
const HOSTILE: [&str; 44] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_SSH",
    "GIT_SSH_COMMAND",
    "GIT_SSH_VARIANT",
    "GIT_EXEC_PATH",
    "GIT_CONFIG_GLOBAL",
    "GIT_CONFIG_SYSTEM",
    "GIT_CONFIG_NOSYSTEM",
    "GIT_CONFIG_COUNT",
    "GIT_CONFIG_KEY_0",
    "GIT_CONFIG_VALUE_0",
    "GIT_CONFIG_PARAMETERS",
    "GIT_ALLOW_PROTOCOL",
    "GIT_PROXY_COMMAND",
    "GIT_ASKPASS",
    "SSH_ASKPASS",
    "GIT_TEMPLATE_DIR",
    "GIT_INDEX_FILE",
    "GIT_NAMESPACE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_COMMON_DIR",
    "GIT_PAGER",
    "GIT_EDITOR",
    "GIT_EXTERNAL_DIFF",
    "GIT_TRACE",
    "GIT_SSL_NO_VERIFY",
    "GIT_CURL_VERBOSE",
    "GIT_REDIRECT_STDERR",
    "GIT_TERMINAL_PROMPT",
    "GCM_INTERACTIVE",
    "GIT_CEILING_DIRECTORIES",
    "GIT_OPTIONAL_LOCKS",
    "GIT_LFS_SKIP_SMUDGE",
    "LC_ALL",
    "LD_PRELOAD",
    "DYLD_INSERT_LIBRARIES",
    "PAGER",
    "EDITOR",
    "BASH_ENV",
    "ENV",
    "IFS",
    "PROMPT_COMMAND",
    "SHELL",
];

fn item() -> ItemId {
    ItemId::from_parts(1_700_000_000_000, 7)
}

/// The caller's environment: the allowed variables and every hostile one, with hostile values.
fn caller() -> BTreeMap<String, OsString> {
    let mut table = BTreeMap::new();
    for (name, value) in ALLOWED {
        table.insert(name.to_string(), OsString::from(value));
    }
    for name in HOSTILE {
        table.insert(name.to_string(), OsString::from(format!("hostile-{name}")));
    }
    table
}

fn lookup(table: &BTreeMap<String, OsString>) -> impl Fn(&str) -> Option<OsString> + '_ {
    move |name| table.get(name).cloned()
}

fn as_map(env: &[(OsString, OsString)]) -> BTreeMap<String, OsString> {
    let map: BTreeMap<String, OsString> = env
        .iter()
        .map(|(name, value)| (name.to_string_lossy().into_owned(), value.clone()))
        .collect();
    assert_eq!(map.len(), env.len(), "a variable is set twice: {env:?}");
    map
}

fn ours_always() -> Vec<(&'static str, &'static str)> {
    vec![
        ("GIT_ALLOW_PROTOCOL", "http:https:ssh"),
        ("LC_ALL", "C"),
        ("GIT_OPTIONAL_LOCKS", "0"),
        ("GIT_LFS_SKIP_SMUDGE", "1"),
        ("GIT_CEILING_DIRECTORIES", STATE),
    ]
}

fn expected(mode: Mode) -> BTreeMap<String, OsString> {
    let mut map = BTreeMap::new();
    for (name, value) in ALLOWED.into_iter().chain(ours_always()) {
        map.insert(name.to_string(), OsString::from(value));
    }
    match mode {
        Mode::Batch => {
            for (name, value) in [
                ("GIT_TERMINAL_PROMPT", "0"),
                ("GIT_ASKPASS", ""),
                ("SSH_ASKPASS", ""),
                ("GCM_INTERACTIVE", "never"),
                ("GIT_SSH_COMMAND", SSH_BATCH),
            ] {
                map.insert(name.to_string(), OsString::from(value));
            }
        }
        Mode::Interactive => {
            map.insert(
                "GIT_SSH_COMMAND".to_string(),
                OsString::from(SSH_INTERACTIVE),
            );
        }
    }
    map
}

#[test]
fn the_batch_environment_is_exactly_the_list_variable_by_variable() {
    let table = caller();
    let env = command_env(Mode::Batch, Path::new(STATE), &lookup(&table));
    assert_eq!(as_map(&env), expected(Mode::Batch));
}

#[test]
fn the_interactive_environment_is_exactly_the_list_variable_by_variable() {
    let table = caller();
    let env = command_env(Mode::Interactive, Path::new(STATE), &lookup(&table));
    let map = as_map(&env);
    assert_eq!(map, expected(Mode::Interactive));
    for name in [
        "GIT_TERMINAL_PROMPT",
        "GIT_ASKPASS",
        "SSH_ASKPASS",
        "GCM_INTERACTIVE",
    ] {
        assert!(!map.contains_key(name), "{name} is not set at all");
    }
    assert!(
        !map["GIT_SSH_COMMAND"]
            .to_string_lossy()
            .contains("BatchMode")
    );
}

#[test]
fn nothing_but_the_list_is_copied_and_nothing_is_invented() {
    let empty = BTreeMap::new();
    let env = command_env(Mode::Batch, Path::new(STATE), &lookup(&empty));
    let mut want: BTreeMap<String, OsString> = BTreeMap::new();
    for (name, value) in ours_always().into_iter().chain([
        ("GIT_TERMINAL_PROMPT", "0"),
        ("GIT_ASKPASS", ""),
        ("SSH_ASKPASS", ""),
        ("GCM_INTERACTIVE", "never"),
        ("GIT_SSH_COMMAND", SSH_BATCH),
    ]) {
        want.insert(name.to_string(), OsString::from(value));
    }
    assert_eq!(as_map(&env), want);
}

#[test]
fn the_callers_git_variables_never_reach_git_and_ours_win_over_the_callers() {
    let table = caller();
    for mode in [Mode::Batch, Mode::Interactive] {
        let map = as_map(&command_env(mode, Path::new(STATE), &lookup(&table)));
        for name in HOSTILE {
            if let Some(value) = map.get(name) {
                assert!(
                    !value.to_string_lossy().starts_with("hostile-"),
                    "{name} of the caller reached git ({mode:?})"
                );
            }
        }
        for name in [
            "GIT_DIR",
            "GIT_WORK_TREE",
            "GIT_SSH",
            "GIT_EXEC_PATH",
            "GIT_CONFIG_GLOBAL",
            "GIT_CONFIG_COUNT",
            "GIT_CONFIG_KEY_0",
            "GIT_CONFIG_VALUE_0",
            "GIT_CONFIG_PARAMETERS",
            "GIT_PROXY_COMMAND",
            "GIT_TEMPLATE_DIR",
            "GIT_PAGER",
            "GIT_EDITOR",
            "LD_PRELOAD",
            "DYLD_INSERT_LIBRARIES",
            "PAGER",
            "EDITOR",
            "BASH_ENV",
        ] {
            assert!(!map.contains_key(name), "{name} ({mode:?})");
        }
        assert_eq!(map["GIT_ALLOW_PROTOCOL"], "http:https:ssh");
        assert_eq!(map["GIT_CEILING_DIRECTORIES"], STATE);
        assert_eq!(map["LC_ALL"], "C");
    }
}

#[test]
fn a_call_carries_the_environment_of_its_mode() {
    let table = caller();
    let calls = Calls::with_lookup(
        Path::new(STORE),
        &item(),
        "abc123",
        Mode::Interactive,
        &lookup(&table),
    )
    .unwrap();
    let repository = noted_core::repository::Repository {
        address: ADDRESS,
        git_ref: None,
        pin: None,
    };
    let network = calls.clone_new(&repository, None, None).unwrap();
    assert_eq!(as_map(&network.env), expected(Mode::Interactive));
    let fetch = calls
        .fetch_tip(Place::Clone, noted_git::env::TipSource::Head)
        .unwrap();
    assert_eq!(as_map(&fetch.env), expected(Mode::Interactive));
    for local in [
        calls.version(),
        calls.status(Place::Clone).unwrap(),
        calls.origin(Place::Clone).unwrap(),
        calls.switch(Place::Clone, &"a".repeat(40)).unwrap(),
    ] {
        assert_eq!(
            as_map(&local.env),
            expected(Mode::Batch),
            "{:?}",
            local.kind
        );
    }
}

const OURS: [&str; 10] = [
    "GIT_ALLOW_PROTOCOL",
    "LC_ALL",
    "GIT_OPTIONAL_LOCKS",
    "GIT_LFS_SKIP_SMUDGE",
    "GIT_CEILING_DIRECTORIES",
    "GIT_TERMINAL_PROMPT",
    "GIT_ASKPASS",
    "SSH_ASKPASS",
    "GCM_INTERACTIVE",
    "GIT_SSH_COMMAND",
];

fn names_outside_the_lists(call: &GitCall) -> Vec<String> {
    call.env
        .iter()
        .map(|(name, _)| name.to_string_lossy().into_owned())
        .filter(|name| !ALLOWED.iter().any(|(allowed, _)| allowed == name))
        .filter(|name| !OURS.contains(&name.as_str()))
        .collect()
}

/// `process_env` is `command_env` fed from this process: it holds the variables of the list that
/// this process has, with this process's values, and no other variable of this process.
#[test]
fn process_env_is_the_list_read_from_this_process_and_nothing_more() {
    for mode in [Mode::Batch, Mode::Interactive] {
        let from_process = as_map(&process_env(mode, Path::new(STATE)));
        let looked_up = |name: &str| std::env::var_os(name);
        let from_lookup = as_map(&command_env(mode, Path::new(STATE), &looked_up));
        assert_eq!(from_process, from_lookup, "{mode:?}");
        for (name, value) in std::env::vars_os() {
            let name = name.to_string_lossy().into_owned();
            let copied = ALLOWED.iter().any(|(allowed, _)| *allowed == name);
            let ours = OURS.contains(&name.as_str());
            match from_process.get(&name) {
                Some(got) if copied => assert_eq!(*got, value, "{name}"),
                Some(_) => assert!(ours, "{name} of this process reached git ({mode:?})"),
                None => {}
            }
        }
    }
}

/// The same checks on the calls themselves, with the caller's table full of hostile values.
#[test]
fn no_call_of_any_kind_carries_a_hostile_variable_of_the_caller() {
    let table = caller();
    let repository = noted_core::repository::Repository {
        address: ADDRESS,
        git_ref: None,
        pin: None,
    };
    let commit = "b".repeat(40);
    let mut seen = 0;
    for mode in [Mode::Batch, Mode::Interactive] {
        let calls =
            Calls::with_lookup(Path::new(STORE), &item(), "abc123", mode, &lookup(&table)).unwrap();
        for call in [
            calls.version(),
            calls.clone_new(&repository, None, None).unwrap(),
            calls.status(Place::Clone).unwrap(),
            calls.fetch_commit(Place::Clone, &commit).unwrap(),
        ] {
            seen += 1;
            let map = as_map(&call.env);
            for name in HOSTILE {
                if let Some(value) = map.get(name) {
                    assert!(
                        !value.to_string_lossy().starts_with("hostile-"),
                        "{name} reached {:?} ({mode:?})",
                        call.kind
                    );
                }
            }
            for name in [
                "GIT_DIR",
                "GIT_SSH",
                "GIT_EXEC_PATH",
                "GIT_PROXY_COMMAND",
                "GIT_WORK_TREE",
                "GIT_CONFIG_COUNT",
                "GIT_CONFIG_PARAMETERS",
                "GIT_CONFIG_GLOBAL",
            ] {
                assert!(call.env_value(name).is_none(), "{name}");
            }
            assert_eq!(
                call.env_value("GIT_ALLOW_PROTOCOL"),
                Some(OsStr::new("http:https:ssh"))
            );
            assert_eq!(
                call.env_value("GIT_CEILING_DIRECTORIES"),
                Some(OsStr::new(STATE))
            );
            assert!(names_outside_the_lists(&call).is_empty());
            let askpass = call.env_value("GIT_ASKPASS");
            if call.mode == Mode::Interactive {
                assert!(askpass.is_none());
            } else {
                assert_eq!(askpass, Some(OsStr::new("")));
                assert_eq!(call.env_value("SSH_ASKPASS"), Some(OsStr::new("")));
            }
        }
    }
    assert_eq!(seen, 8);
}

#[test]
fn choose_mode_the_flag_wins_else_both_streams_must_be_terminals() {
    for stdin in [false, true] {
        for stderr in [false, true] {
            assert_eq!(choose_mode(Some(Mode::Batch), stdin, stderr), Mode::Batch);
            assert_eq!(
                choose_mode(Some(Mode::Interactive), stdin, stderr),
                Mode::Interactive
            );
            let both = if stdin && stderr {
                Mode::Interactive
            } else {
                Mode::Batch
            };
            assert_eq!(choose_mode(None, stdin, stderr), both, "{stdin} {stderr}");
        }
    }
}

#[test]
fn calls_new_reads_this_process_the_way_process_env_does() {
    let calls = Calls::new(Path::new(STORE), &item(), "abc123", Mode::Batch).unwrap();
    let call = calls.version();
    assert_eq!(
        as_map(&call.env),
        as_map(&process_env(Mode::Batch, Path::new(STATE)))
    );
}

// ---------------------------------------------------------------------------------------------
// `audit` accepts a call that `Calls` could have built, or a stricter one, and nothing looser
// (R174a-G1, R174a-G2)
// ---------------------------------------------------------------------------------------------

const PIN: &str = "4f0b6a5c0d3e9a1b2c3d4e5f60718293a4b5c6d7";
const RID: &str = "abc123";

const KINDS: [CallKind; 12] = [
    CallKind::Version,
    CallKind::Clone,
    CallKind::HasCommit,
    CallKind::FetchTip,
    CallKind::FetchCommit,
    CallKind::Switch,
    CallKind::State,
    CallKind::Origin,
    CallKind::Orphan,
    CallKind::Ancestor,
    CallKind::Count,
    CallKind::Shallow,
];

fn calls_in(mode: Mode) -> Calls {
    let table = caller();
    Calls::with_lookup(Path::new(STORE), &item(), RID, mode, &lookup(&table)).unwrap()
}

fn repository(git_ref: Option<&str>) -> Repository<'_> {
    Repository {
        address: ADDRESS,
        git_ref,
        pin: None,
    }
}

/// Every call that `Calls` builds in `mode`, at both places: C0 to C10 and the variants of C1
/// (with and without a branch, a depth and a size bound) and C3 (branch, tag, `HEAD`).
fn every_call(mode: Mode) -> Vec<GitCall> {
    let calls = calls_in(mode);
    let mut all = vec![calls.version()];
    for repo in [repository(None), repository(Some("main"))] {
        all.push(calls.clone_new(&repo, None, None).unwrap());
        all.push(calls.clone_new(&repo, Some(1), Some(4096)).unwrap());
        all.push(calls.clone_new(&repo, None, Some(8 << 30)).unwrap());
    }
    for at in [Place::Clone, Place::New] {
        for commit in ["HEAD", "refs/noted/tip", PIN] {
            all.push(calls.has_commit(at, commit).unwrap());
            all.push(calls.switch(at, commit).unwrap());
        }
        for source in [
            TipSource::Branch("main"),
            TipSource::Tag("v1"),
            TipSource::Head,
        ] {
            all.push(calls.fetch_tip(at, source).unwrap());
        }
        all.push(calls.fetch_commit(at, PIN).unwrap());
        all.push(calls.status(at).unwrap());
        all.push(calls.origin(at).unwrap());
        all.push(calls.orphan(at).unwrap());
        all.push(calls.ancestor(at, PIN, "HEAD").unwrap());
        all.push(calls.count(at, "refs/noted/tip", "HEAD").unwrap());
        all.push(calls.shallow(at).unwrap());
    }
    all
}

fn is_network(kind: CallKind) -> bool {
    matches!(
        kind,
        CallKind::Clone | CallKind::FetchTip | CallKind::FetchCommit
    )
}

/// The time limit that `Calls` sets on a batch call of `kind`.
fn longest(kind: CallKind) -> Duration {
    match kind {
        CallKind::Clone => limits::GIT_CLONE_TIMEOUT,
        CallKind::FetchTip | CallKind::FetchCommit => limits::GIT_FETCH_TIMEOUT,
        _ => limits::GIT_LOCAL_TIMEOUT,
    }
}

fn changed(call: &GitCall, change: impl FnOnce(&mut GitCall)) -> GitCall {
    let mut call = call.clone();
    change(&mut call);
    call
}

fn position(call: &GitCall, name: &str) -> usize {
    call.env
        .iter()
        .position(|(other, _)| other == name)
        .unwrap_or_else(|| panic!("{name} is not in {:?}", call.kind))
}

/// `audit` says no, and its sentence holds `why`.
fn refused(call: &GitCall, why: &str) {
    match audit(call) {
        Ok(()) => panic!("accepted: {:?} {:?}", call.kind, call.args_lossy()),
        Err(error) => assert!(error.contains(why), "{error:?} lacks {why:?}"),
    }
}

fn accepted(call: &GitCall) {
    assert_eq!(
        audit(call),
        Ok(()),
        "{:?} {:?}",
        call.kind,
        call.args_lossy()
    );
}

/// The call with `--git-dir=X/.git` and `--work-tree=X` (the first two arguments) for another `X`.
fn with_x(call: &GitCall, x: &str) -> GitCall {
    changed(call, |call| {
        call.args[0] = GitArg::flag(Box::leak(format!("--git-dir={x}/.git").into_boxed_str()));
        call.args[1] = GitArg::flag(Box::leak(format!("--work-tree={x}").into_boxed_str()));
    })
}

fn with_target(call: &GitCall, target: &str) -> GitCall {
    changed(call, |call| {
        let last = call.args.len() - 1;
        call.args[last] = GitArg::flag(Box::leak(target.to_string().into_boxed_str()));
    })
}

#[test]
fn audit_accepts_every_call_that_every_builder_makes_in_both_modes() {
    for mode in [Mode::Batch, Mode::Interactive] {
        let all = every_call(mode);
        for kind in KINDS {
            assert!(all.iter().any(|call| call.kind == kind), "{kind:?}");
        }
        for call in &all {
            accepted(call);
            let want = if is_network(call.kind) {
                mode
            } else {
                Mode::Batch
            };
            assert_eq!(call.mode, want, "{:?}", call.kind);
        }
    }
}

#[test]
fn audit_refuses_a_changed_removed_or_repeated_variable_that_noted_sets() {
    for mode in [Mode::Batch, Mode::Interactive] {
        for call in every_call(mode) {
            accepted(&call);
            let ours: Vec<&str> = OURS
                .into_iter()
                .filter(|name| call.env_value(name).is_some())
                .collect();
            let count = if call.mode == Mode::Batch { 10 } else { 6 };
            assert_eq!(ours.len(), count, "{:?} {mode:?}: {ours:?}", call.kind);
            for name in ours {
                let at = position(&call, name);
                let label = format!("{mode:?} {:?} {name}", call.kind);
                let value = changed(&call, |call| call.env[at].1 = "changed".into());
                assert!(audit(&value).is_err(), "value changed: {label}");
                let empty = changed(&call, |call| call.env[at].1 = OsString::new());
                let was_empty = call.env[at].1.is_empty();
                assert_eq!(audit(&empty).is_ok(), was_empty, "value emptied: {label}");
                let removed = changed(&call, |call| {
                    call.env.remove(at);
                });
                assert!(audit(&removed).is_err(), "removed: {label}");
                let again = changed(&call, |call| {
                    let pair = call.env[at].clone();
                    call.env.push(pair);
                });
                assert!(audit(&again).is_err(), "set twice, same value: {label}");
                let other = changed(&call, |call| {
                    call.env.push((OsString::from(name), "changed".into()));
                });
                assert!(audit(&other).is_err(), "set twice, other value: {label}");
                let first = changed(&call, |call| {
                    call.env.insert(0, (OsString::from(name), "changed".into()));
                });
                assert!(audit(&first).is_err(), "set twice, other first: {label}");
            }
        }
    }
}

#[test]
fn audit_refuses_the_variables_of_the_review_one_by_one() {
    let batch = calls_in(Mode::Batch).version();
    let interactive = calls_in(Mode::Interactive)
        .fetch_tip(Place::Clone, TipSource::Head)
        .unwrap();
    let set = |call: &GitCall, name: &str, value: &str| {
        changed(call, |call| {
            let at = position(call, name);
            call.env[at].1 = value.into();
        })
    };
    let removed = |call: &GitCall, name: &str| {
        changed(call, |call| {
            let at = position(call, name);
            call.env.remove(at);
        })
    };
    refused(
        &set(&batch, "GIT_SSH_COMMAND", "evil.sh"),
        "GIT_SSH_COMMAND",
    );
    refused(
        &set(&interactive, "GIT_SSH_COMMAND", SSH_BATCH),
        "GIT_SSH_COMMAND",
    );
    refused(
        &set(&batch, "GIT_SSH_COMMAND", SSH_INTERACTIVE),
        "GIT_SSH_COMMAND",
    );
    refused(
        &set(&batch, "GIT_TERMINAL_PROMPT", "1"),
        "GIT_TERMINAL_PROMPT",
    );
    refused(
        &removed(&batch, "GIT_TERMINAL_PROMPT"),
        "GIT_TERMINAL_PROMPT",
    );
    refused(&set(&batch, "GIT_ASKPASS", "evil"), "GIT_ASKPASS");
    refused(&set(&batch, "SSH_ASKPASS", "evil"), "SSH_ASKPASS");
    refused(&set(&batch, "GCM_INTERACTIVE", "always"), "GCM_INTERACTIVE");
    refused(&removed(&batch, "LC_ALL"), "LC_ALL");
    refused(&set(&batch, "LC_ALL", "de_DE.UTF-8"), "LC_ALL");
    refused(
        &set(&batch, "GIT_LFS_SKIP_SMUDGE", "0"),
        "GIT_LFS_SKIP_SMUDGE",
    );
    refused(
        &set(&batch, "GIT_OPTIONAL_LOCKS", "1"),
        "GIT_OPTIONAL_LOCKS",
    );
    refused(
        &set(&batch, "GIT_ALLOW_PROTOCOL", "file"),
        "GIT_ALLOW_PROTOCOL",
    );
    refused(&removed(&batch, "GIT_ALLOW_PROTOCOL"), "GIT_ALLOW_PROTOCOL");
    refused(
        &set(&batch, "GIT_CEILING_DIRECTORIES", ""),
        "GIT_CEILING_DIRECTORIES",
    );
    refused(
        &removed(&batch, "GIT_CEILING_DIRECTORIES"),
        "GIT_CEILING_DIRECTORIES",
    );
    // A variable of batch mode only, in an interactive call (the answer: refused).
    for (name, value) in [
        ("GIT_TERMINAL_PROMPT", "0"),
        ("GIT_ASKPASS", ""),
        ("SSH_ASKPASS", ""),
        ("GCM_INTERACTIVE", "never"),
    ] {
        let call = changed(&interactive, |call| {
            call.env.push((OsString::from(name), OsString::from(value)));
        });
        refused(&call, "batch mode only");
    }
    // A name that is on no list, with any value, in either mode.
    for call in [&batch, &interactive] {
        for name in ["GIT_CONFIG_COUNT", "GIT_EXEC_PATH", "LD_PRELOAD", "GIT_DIR"] {
            let call = changed(call, |call| {
                call.env.push((OsString::from(name), OsString::from("x")));
            });
            refused(&call, name);
        }
    }
}

#[test]
fn audit_lets_the_copied_names_hold_any_value_but_only_once() {
    for mode in [Mode::Batch, Mode::Interactive] {
        let call = calls_in(mode)
            .fetch_tip(Place::Clone, TipSource::Head)
            .unwrap();
        let mut seen = 0;
        for (name, _) in ALLOWED {
            let Some(at) = call.env.iter().position(|(other, _)| other == name) else {
                continue;
            };
            seen += 1;
            let value = changed(&call, |call| call.env[at].1 = "/anywhere:/else".into());
            accepted(&value);
            let empty = changed(&call, |call| call.env[at].1 = OsString::new());
            accepted(&empty);
            let removed = changed(&call, |call| {
                call.env.remove(at);
            });
            accepted(&removed);
            let twice = changed(&call, |call| {
                let pair = call.env[at].clone();
                call.env.push(pair);
            });
            refused(&twice, "twice");
        }
        assert_eq!(seen, ALLOWED.len());
    }
}

#[test]
fn audit_refuses_a_mode_that_calls_does_not_set() {
    for mode in [Mode::Batch, Mode::Interactive] {
        for call in every_call(mode) {
            let flipped = changed(&call, |call| {
                call.mode = match call.mode {
                    Mode::Batch => Mode::Interactive,
                    Mode::Interactive => Mode::Batch,
                }
            });
            assert!(
                audit(&flipped).is_err(),
                "{mode:?} {:?}: the mode alone",
                call.kind
            );
        }
    }
    // A call that is interactive in everything but its kind: the environment of C3, no time
    // limit, and still refused, because only C1, C3 and C3b can be interactive.
    let tip = calls_in(Mode::Interactive)
        .fetch_tip(Place::Clone, TipSource::Head)
        .unwrap();
    accepted(&tip);
    for local in every_call(Mode::Batch) {
        if is_network(local.kind) {
            continue;
        }
        let call = changed(&local, |call| {
            call.mode = Mode::Interactive;
            call.timeout = Duration::ZERO;
            call.env = tip.env.clone();
        });
        refused(&call, "only C1, C3 and C3b are interactive");
    }
}

#[test]
fn audit_holds_the_time_limit_to_the_one_calls_sets_for_the_kind() {
    for call in every_call(Mode::Batch) {
        let kind = call.kind;
        assert_eq!(call.timeout, longest(kind), "{kind:?}");
        let zero = changed(&call, |call| call.timeout = Duration::ZERO);
        refused(&zero, "a batch call has a time limit");
        let longer = changed(&call, |call| {
            call.timeout = longest(kind) + Duration::from_secs(1)
        });
        refused(&longer, "longer than the one noted sets");
        let way_longer = changed(&call, |call| call.timeout = Duration::from_secs(86_400));
        refused(&way_longer, "longer than the one noted sets");
        // A shorter limit is stricter and stays (the tests of the runner use 1 s and 2 s).
        for shorter in [
            Duration::from_secs(1),
            Duration::from_secs(2),
            longest(kind),
        ] {
            accepted(&changed(&call, |call| call.timeout = shorter));
        }
    }
    // The limit of one kind is not the limit of another: C0 is held to the local one.
    let version = calls_in(Mode::Batch).version();
    refused(
        &changed(&version, |call| call.timeout = limits::GIT_CLONE_TIMEOUT),
        "longer than the one noted sets",
    );
    for call in every_call(Mode::Interactive) {
        if call.mode == Mode::Interactive {
            assert_eq!(call.timeout, Duration::ZERO, "{:?}", call.kind);
            let limited = changed(&call, |call| call.timeout = Duration::from_secs(1));
            refused(&limited, "an interactive call has no time limit");
        }
    }
}

#[test]
fn audit_holds_the_size_watch_to_a_batch_clone_of_its_own_target() {
    let clone = calls_in(Mode::Batch)
        .clone_new(&repository(None), None, None)
        .unwrap();
    let watch = clone.size_watch.clone().expect("a batch clone is watched");
    assert_eq!(watch.max_bytes, limits::CLONE_MAX_BYTES);
    assert!(watch.dir.ends_with(format!(".new-{}-{RID}", item())));
    accepted(&clone);

    let missing = changed(&clone, |call| call.size_watch = None);
    refused(&missing, "a batch clone has a size watch");
    let elsewhere = |dir: &str| {
        changed(&clone, |call| {
            call.size_watch = Some(SizeWatch {
                dir: dir.into(),
                max_bytes: watch.max_bytes,
            });
        })
    };
    refused(&elsewhere("/"), "not on the directory that the clone makes");
    refused(&elsewhere("/store"), "not on the directory");
    refused(
        &elsewhere(&format!("/store/.noted/repos/{}-{RID}", item())),
        "not on the directory",
    );
    refused(
        &elsewhere("/other/.noted/repos/.new-x"),
        "not on the directory",
    );
    // The bound is from one byte up to the ceiling that `--max-size` may raise the default to.
    let bounded = |max_bytes: u64| {
        changed(&clone, |call| {
            call.size_watch = Some(SizeWatch {
                dir: watch.dir.clone(),
                max_bytes,
            });
        })
    };
    for max_bytes in [
        1,
        4096,
        limits::CLONE_MAX_BYTES,
        8 << 30,
        limits::CLONE_MAX_SIZE_CEILING,
    ] {
        accepted(&bounded(max_bytes));
    }
    for max_bytes in [
        0,
        limits::CLONE_MAX_SIZE_CEILING + 1,
        limits::CLONE_MAX_SIZE_CEILING * 2,
        u64::MAX,
    ] {
        refused(&bounded(max_bytes), "CLONE_MAX_SIZE_CEILING");
    }
    // What the caller asks for reaches the watch as it is, and `audit` passes it.
    for asked in [
        4096,
        limits::CLONE_MAX_BYTES,
        8 << 30,
        limits::CLONE_MAX_SIZE_CEILING,
    ] {
        let call = calls_in(Mode::Batch)
            .clone_new(&repository(None), None, Some(asked))
            .unwrap();
        assert_eq!(call.size_watch.as_ref().map(|w| w.max_bytes), Some(asked));
        accepted(&call);
    }

    // An interactive clone has none, and no other call has one.
    let interactive = calls_in(Mode::Interactive)
        .clone_new(&repository(None), None, None)
        .unwrap();
    assert!(interactive.size_watch.is_none());
    accepted(&interactive);
    refused(
        &changed(&interactive, |call| call.size_watch = Some(watch.clone())),
        "an interactive clone has no size watch",
    );
    for mode in [Mode::Batch, Mode::Interactive] {
        for call in every_call(mode) {
            if call.kind == CallKind::Clone {
                continue;
            }
            let watched = changed(&call, |call| call.size_watch = Some(watch.clone()));
            refused(&watched, "only C1 has a size watch");
        }
    }
}

/// `Calls` builds what `audit` passes and nothing else, so a size limit that `audit` refuses is
/// not built, in either mode (the interactive clone has no watch, but the value is still wrong).
#[test]
fn clone_new_builds_no_size_limit_that_audit_refuses() {
    assert_eq!(limits::CLONE_MAX_SIZE_CEILING, 64 * 1024 * 1024 * 1024);
    const { assert!(limits::CLONE_MAX_SIZE_CEILING > limits::CLONE_MAX_BYTES) };
    for mode in [Mode::Batch, Mode::Interactive] {
        let calls = calls_in(mode);
        for max_bytes in [
            0,
            limits::CLONE_MAX_SIZE_CEILING + 1,
            limits::CLONE_MAX_SIZE_CEILING * 2,
            u64::MAX,
        ] {
            let error = calls
                .clone_new(&repository(None), None, Some(max_bytes))
                .expect_err("a size limit out of range builds nothing");
            assert!(
                matches!(error, noted_git::GitFailure::BadValue(_)),
                "{max_bytes}: {error:?}"
            );
            let sentence = error.to_string();
            assert!(sentence.contains("64 GiB"), "{sentence}");
            assert!(!sentence.ends_with('.'), "{sentence}");
        }
        for max_bytes in [1, 4096, 8 << 30, limits::CLONE_MAX_SIZE_CEILING] {
            let call = calls
                .clone_new(&repository(None), None, Some(max_bytes))
                .unwrap();
            accepted(&call);
        }
    }
}

// --- the place: `STORE/.noted/repos` ----------------------------------------------------------

/// `call` as if the store were somewhere else: the directory, the ceiling (its parent), every
/// argument and the size watch that holds the old directory move together.
fn relocated(call: &GitCall, repos: &str) -> GitCall {
    let old = call.dir.to_str().unwrap().to_string();
    let new = std::path::PathBuf::from(repos);
    changed(call, |call| {
        call.dir = new.clone();
        for (name, value) in &mut call.env {
            if name == "GIT_CEILING_DIRECTORIES" {
                *value = new.parent().unwrap_or(Path::new("")).as_os_str().to_owned();
            }
        }
        for arg in &mut call.args {
            let text = arg.as_os_str().to_string_lossy().into_owned();
            if text.contains(&old) {
                *arg = GitArg::flag(Box::leak(text.replace(&old, repos).into_boxed_str()));
            }
        }
        if let Some(watch) = &mut call.size_watch {
            let text = watch.dir.to_string_lossy().replace(&old, repos);
            watch.dir = text.into();
        }
    })
}

fn kinds_with_a_directory(mode: Mode) -> Vec<GitCall> {
    every_call(mode)
        .into_iter()
        .filter(|call| call.kind != CallKind::Version)
        .collect()
}

#[test]
fn audit_wants_the_working_directory_to_be_the_repos_directory_of_a_store() {
    for mode in [Mode::Batch, Mode::Interactive] {
        for call in kinds_with_a_directory(mode) {
            let label = format!("{mode:?} {:?}", call.kind);
            // The moves of the whole call that stay a call of `Calls`: another store.
            accepted(&relocated(&call, "/store/.noted/repos"));
            accepted(&relocated(&call, "/other/place/.noted/repos"));
            // The ceiling is the parent, so these two leave the ceiling the wrong name.
            for repos in [
                "/project",
                "/project/work",
                "/store/repos",
                "/store/.noted/repos/sub",
            ] {
                refused(
                    &relocated(&call, repos),
                    "GIT_CEILING_DIRECTORIES is not STORE/.noted",
                );
                assert!(audit(&relocated(&call, repos)).is_err(), "{label} {repos}");
            }
            // A directory whose parent is `.noted` but which is not `repos`.
            refused(
                &relocated(&call, "/store/.noted/other"),
                "the working directory is not STORE/.noted/repos",
            );
            // Not absolute.
            refused(&relocated(&call, ".noted/repos"), "GIT_CEILING_DIRECTORIES");
            // The directory alone, with the ceiling and the arguments left where they were.
            for dir in [
                "/project",
                "/",
                "/store/.noted",
                "/store/.noted/repos/sub",
                "/elsewhere/.noted/repos",
            ] {
                let moved = changed(&call, |call| call.dir = dir.into());
                assert!(
                    audit(&moved).is_err(),
                    "{label}: only the directory is {dir}"
                );
            }
        }
    }
}

#[test]
fn audit_wants_the_ceiling_to_be_the_parent_of_the_working_directory() {
    for call in kinds_with_a_directory(Mode::Batch) {
        let at = position(&call, "GIT_CEILING_DIRECTORIES");
        let label = format!("{:?}", call.kind);
        for ceiling in [
            "/store",
            "/store/.noted/repos",
            "/",
            "",
            "/other/.noted",
            "/store/.noted/repos/x/.noted",
        ] {
            let call = changed(&call, |call| call.env[at].1 = ceiling.into());
            assert!(audit(&call).is_err(), "{label}: ceiling {ceiling:?}");
        }
        let two = changed(&call, |call| {
            call.env[at].1 = format!("{STATE}:/project").into();
        });
        assert!(audit(&two).is_err(), "{label}: two entries");
    }
    let version = calls_in(Mode::Batch).version();
    for ceiling in ["/store", "/", "", "/store/.noted/repos"] {
        let at = position(&version, "GIT_CEILING_DIRECTORIES");
        let call = changed(&version, |call| call.env[at].1 = ceiling.into());
        refused(&call, "GIT_CEILING_DIRECTORIES");
    }
}

#[test]
fn audit_leaves_the_directory_of_c0_to_the_caller_and_still_holds_its_ceiling() {
    // `git --version` reads no repository, so its directory is not part of the rule; the ceiling
    // and the environment still are.
    let version = calls_in(Mode::Batch).version();
    accepted(&version);
    for dir in ["/", "/project", "/no/such/dir"] {
        accepted(&changed(&version, |call| call.dir = dir.into()));
    }
    let at = position(&version, "GIT_SSH_COMMAND");
    refused(
        &changed(&version, |call| call.env[at].1 = "evil".into()),
        "GIT_SSH_COMMAND",
    );
}

#[test]
fn audit_wants_x_and_the_target_directly_under_the_working_directory_under_a_name_of_calls() {
    let named = format!("{}-{RID}", item());
    let repos = "/store/.noted/repos";
    for mode in [Mode::Batch, Mode::Interactive] {
        for call in kinds_with_a_directory(mode) {
            if call.kind == CallKind::Clone {
                continue;
            }
            let label = format!("{mode:?} {:?}", call.kind);
            accepted(&with_x(&call, &format!("{repos}/{named}")));
            accepted(&with_x(&call, &format!("{repos}/.new-{named}")));
            accepted(&with_x(&call, &format!("{repos}/{}-zz9zz9", item())));
            for x in [
                "/project".to_string(),
                "/elsewhere/.noted/repos/".to_string() + &named,
                format!("{repos}/{named}/sub"),
                format!("{repos}/sub/{named}"),
                format!("{repos}/other"),
                format!("{repos}/{}", item()),
                format!("{repos}/{named}x"),
                format!("{repos}/{}-ABC123", item()),
                format!("{repos}/{}-abc12", item()),
                format!("{repos}/lowercase-{RID}"),
                format!("{repos}/{}-{RID}", "Z".repeat(26)),
                format!("{repos}/.new-other"),
                format!("{repos}/.new-.new-{named}"),
                format!("{repos}/.{named}"),
                repos.to_string(),
                "/store/.noted".to_string(),
                "/".to_string(),
                "relative".to_string(),
            ] {
                let moved = with_x(&call, &x);
                assert!(audit(&moved).is_err(), "{label}: X is {x}");
            }
            let mut split = call.clone();
            split.args[1] = GitArg::flag(Box::leak(
                format!("--work-tree={repos}/other").into_boxed_str(),
            ));
            assert!(
                audit(&split).is_err(),
                "{label}: --work-tree differs from --git-dir"
            );
        }
    }
}

#[test]
fn audit_wants_the_target_of_a_clone_to_be_new_itemid_rid_under_the_working_directory() {
    let named = format!("{}-{RID}", item());
    let repos = "/store/.noted/repos";
    for mode in [Mode::Batch, Mode::Interactive] {
        let clone = calls_in(mode)
            .clone_new(&repository(Some("main")), Some(1), None)
            .unwrap();
        accepted(&clone);
        let watched = |call: GitCall, target: &str| {
            let mut call = with_target(&call, target);
            if let Some(watch) = &mut call.size_watch {
                watch.dir = target.into();
            }
            call
        };
        accepted(&watched(clone.clone(), &format!("{repos}/.new-{named}")));
        for target in [
            format!("{repos}/{named}"),
            format!("{repos}/.new-other"),
            format!("{repos}/.new-{named}/sub"),
            format!("{repos}/sub/.new-{named}"),
            format!("/project/.new-{named}"),
            format!("/elsewhere/.noted/repos/.new-{named}"),
            format!("{repos}/.new-{}-ABC123", item()),
            format!("{repos}/.new-"),
            format!("{repos}/.new-{named}x"),
            format!("{repos}/.NEW-{named}"),
            repos.to_string(),
            "/".to_string(),
            "relative".to_string(),
        ] {
            let moved = watched(clone.clone(), &target);
            assert!(audit(&moved).is_err(), "{mode:?}: the target is {target}");
        }
    }
}
