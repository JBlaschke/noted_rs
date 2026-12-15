#![cfg(unix)]

use std::io::Read;
use std::net::IpAddr;
use std::process::Command;
use std::time::Duration;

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
fn command_timeout_removes_the_private_output_directory() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::init(dir.path(), "test").unwrap();
    let record = dir.path().join("output-path");
    let mut argv = command("printf '%s' \"$2\" > \"$3\"; printf started > \"$2\"; exec sleep 10");
    argv.push(record.to_str().unwrap().into());
    let opts = ArchiveOptions {
        command: argv,
        timeout: Duration::from_millis(500),
        ..Default::default()
    };
    assert!(matches!(
        archive_url_with(&store, "https://site.test/", &opts, &BuiltIn),
        Err(ArchiveError::Timeout(_))
    ));
    let path = std::fs::read_to_string(record).unwrap();
    assert!(!std::path::Path::new(&path).parent().unwrap().exists());
}

#[test]
fn failed_missing_oversized_and_timed_out_command_outputs() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::init(dir.path(), "test").unwrap();
    for script in [
        "exit 23",
        "true",
        "printf 'too large' > \"$2\"",
        "exec sleep 5",
    ] {
        let opts = ArchiveOptions {
            command: command(script),
            max_bytes: 5,
            timeout: Duration::from_millis(200),
            ..Default::default()
        };
        let result = archive_url_with(&store, "https://site.test/", &opts, &BuiltIn);
        match script {
            "exec sleep 5" => assert!(matches!(result, Err(ArchiveError::Timeout(_)))),
            "exit 23" | "true" => assert!(matches!(result, Err(ArchiveError::Command(_)))),
            _ => assert!(matches!(result, Err(ArchiveError::TooLarge { limit: 5 }))),
        }
    }
}
