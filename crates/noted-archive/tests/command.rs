#![cfg(unix)]

use std::io::Read;
use std::net::IpAddr;
use std::process::Command;
use std::time::{Duration, Instant};

use noted_archive::{
    ArchiveError, ArchiveOptions, Fetch, FetchRequest, FetchResponse, archive_url_with,
};
use noted_core::{Store, config::ArchiveConfig};

struct BuiltIn;

impl Fetch for BuiltIn {
    fn resolve(&self, _: &str) -> Result<Vec<IpAddr>, ArchiveError> {
        Ok(vec!["8.8.8.8".parse().unwrap()])
    }
    fn get(&self, _: &FetchRequest) -> Result<FetchResponse, ArchiveError> {
        Ok(FetchResponse {
            status: 200,
            location: None,
            content_type: Some("text/plain".into()),
            body: b"built in".to_vec(),
        })
    }
}

fn command(script: &str) -> Vec<String> {
    ["/bin/sh", "-c", script, "fixture", "{url}", "{out}"]
        .map(str::to_owned)
        .to_vec()
}

#[test]
fn host_approval_controls_the_public_entry_point() {
    let argv = command("printf '<title>helper</title>%s' \"$1\" > \"$2\"");
    let var = "NOTED_ARCHIVE_TEST_CASE";
    if let Ok(case) = std::env::var(var) {
        let opts = ArchiveOptions::from_config(
            &ArchiveConfig {
                command: argv,
                max_bytes: 1024,
            },
            false,
        );
        let dir = tempfile::tempdir().unwrap();
        let store = Store::init(dir.path(), "test").unwrap();
        let url = "https://site.test/a?x=$HOME;y=z";
        let page = archive_url_with(&store, url, &opts, &BuiltIn).unwrap();
        let mut bytes = String::new();
        store
            .open_blob(&page.blob)
            .unwrap()
            .unwrap()
            .read_to_string(&mut bytes)
            .unwrap();
        if case == "enabled" {
            assert_eq!(page.title.as_deref(), Some("helper"));
            assert_eq!(bytes, format!("<title>helper</title>{url}"));
        } else {
            assert_eq!(bytes, "built in");
        }
        return;
    }
    let approved = serde_json::to_string(&argv).unwrap();
    let changed = approved.replace("{url}", "https://site.test/a?x=$HOME;y=z");
    for (case, value) in [
        ("enabled", Some(approved.as_str())),
        ("changed", Some(changed.as_str())),
        ("missing", None),
        ("empty", Some("[]")),
        ("malformed", Some("not json")),
    ] {
        let mut test = Command::new(std::env::current_exe().unwrap());
        test.args(["--exact", "host_approval_controls_the_public_entry_point"])
            .env(var, case)
            .env_remove("NOTED_ARCHIVE_COMMAND");
        if let Some(value) = value {
            test.env("NOTED_ARCHIVE_COMMAND", value);
        }
        let result = test.output().unwrap();
        assert!(
            result.status.success(),
            "{case}: {}{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
    }
}

#[test]
fn slow_command_hits_the_public_deadline() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::init(dir.path(), "test").unwrap();
    let script = "exec sleep 30";
    let opts = ArchiveOptions {
        command: command(script),
        timeout: Duration::from_millis(200),
        ..Default::default()
    };
    let start = Instant::now();
    let result = archive_url_with(&store, "https://site.test/", &opts, &BuiltIn);
    let elapsed = start.elapsed();
    assert!(
        matches!(result, Err(ArchiveError::Timeout(_))),
        "{script}: {result:?}"
    );
    assert!(
        (opts.timeout..Duration::from_secs(15)).contains(&elapsed),
        "{script}: {result:?} after {elapsed:?}"
    );
}

#[test]
fn failed_missing_and_oversized_command_outputs() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::init(dir.path(), "test").unwrap();
    for script in ["exit 23", "true", "printf 'too large' > \"$2\""] {
        let opts = ArchiveOptions {
            command: command(script),
            max_bytes: 5,
            ..Default::default()
        };
        let result = archive_url_with(&store, "https://site.test/", &opts, &BuiltIn);
        match script {
            "exit 23" | "true" => assert!(
                matches!(result, Err(ArchiveError::Command(_))),
                "{script}: {result:?}"
            ),
            _ => assert!(
                matches!(result, Err(ArchiveError::TooLarge { limit: 5 })),
                "{script}: {result:?}"
            ),
        }
    }
}
