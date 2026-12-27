//! The environment of a call (`DESIGN.md` §5.8 rule 2, `repositories.md` §6.3) and `choose_mode`.
//!
//! Most cases give the builder the caller's environment as a table, so that they depend on no
//! variable of the machine that runs them; one reads this process's own environment and checks
//! that only the list gets through. No case sets a variable: that needs `unsafe`.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::path::Path;

use noted_core::ItemId;
use noted_git::env::{Calls, Place, command_env, process_env};
use noted_git::{GitCall, Mode, choose_mode};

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
