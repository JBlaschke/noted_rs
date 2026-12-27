//! Who may depend on `noted-git`, and who starts `git` (`DESIGN.md` §5.8, D53, R1): read from the
//! manifests, `Cargo.lock` and the sources, with no network. One case starts a script that is
//! named `git` and prints a variable (`real_git_new_allows_exactly_http_https_ssh`); no case
//! starts the `git` of the machine (`real_git.rs` does that).

#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};

fn crates_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates directory")
        .to_path_buf()
}

fn workspace_dir() -> PathBuf {
    crates_dir().parent().expect("workspace").to_path_buf()
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn crate_names() -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(crates_dir())
        .expect("crates")
        .filter_map(Result::ok)
        .filter(|entry| entry.path().join("Cargo.toml").is_file())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// The names of the dependencies listed in the tables whose header contains `dependencies`.
fn dependencies(manifest: &str) -> Vec<String> {
    let mut in_dependencies = false;
    let mut names = Vec::new();
    for line in manifest.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_dependencies = line.contains("dependencies");
            continue;
        }
        if in_dependencies
            && !line.is_empty()
            && !line.starts_with('#')
            && let Some((name, _)) = line.split_once('=')
        {
            names.push(name.trim().split('.').next().unwrap_or("").to_string());
        }
    }
    names
}

fn manifest_of(name: &str) -> String {
    read(&crates_dir().join(name).join("Cargo.toml"))
}

#[test]
fn noted_git_is_a_dependency_of_noted_and_noted_tui_only() {
    let mut users = Vec::new();
    for name in crate_names() {
        if name == "noted-git" {
            continue;
        }
        if dependencies(&manifest_of(&name))
            .iter()
            .any(|dep| dep == "noted-git")
        {
            users.push(name);
        }
    }
    assert_eq!(users, ["noted", "noted-tui"]);
}

#[test]
fn the_crates_that_must_not_start_git_do_not_list_it() {
    for name in [
        "noted-core",
        "noted-sync",
        "noted-archive",
        "noted-server",
        "noted-highlight",
    ] {
        let manifest = manifest_of(name);
        assert!(
            !manifest.contains("noted-git"),
            "{name} names noted-git in its manifest"
        );
    }
}

#[test]
fn noted_git_depends_on_noted_core_rustix_and_thiserror_and_nothing_else() {
    let manifest = manifest_of("noted-git");
    let mut names = dependencies(&manifest);
    names.sort();
    names.dedup();
    assert_eq!(names, ["noted-core", "rustix", "thiserror"]);
    assert!(manifest.contains("\"process\""));
    assert!(manifest.contains("\"fs\""));
}

#[test]
fn cargo_lock_gives_noted_git_those_three_and_only_noted_and_noted_tui_use_it() {
    let lock = read(&workspace_dir().join("Cargo.lock"));
    let mut packages = Vec::new();
    for block in lock.split("[[package]]").skip(1) {
        let name = block
            .lines()
            .find_map(|line| line.strip_prefix("name = \""))
            .and_then(|rest| rest.strip_suffix('"'))
            .unwrap_or("")
            .to_string();
        let deps: Vec<String> = block
            .lines()
            .skip_while(|line| !line.starts_with("dependencies = ["))
            .skip(1)
            .take_while(|line| !line.starts_with(']'))
            .map(|line| {
                line.trim()
                    .trim_matches(|c| c == '"' || c == ',')
                    .split(' ')
                    .next()
                    .unwrap_or("")
                    .to_string()
            })
            .collect();
        packages.push((name, deps));
    }
    let git = packages
        .iter()
        .find(|(name, _)| name == "noted-git")
        .expect("noted-git is in Cargo.lock");
    assert_eq!(git.1, ["noted-core", "rustix", "thiserror"]);
    let users: Vec<&str> = packages
        .iter()
        .filter(|(_, deps)| deps.iter().any(|dep| dep == "noted-git"))
        .map(|(name, _)| name.as_str())
        .collect();
    assert_eq!(users, ["noted", "noted-tui"]);
    assert_eq!(
        packages
            .iter()
            .filter(|(name, _)| name == "noted-git")
            .count(),
        1
    );
}

fn rust_files(dir: &Path, found: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        if path.is_dir() {
            rust_files(&path, found);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            found.push(path);
        }
    }
}

#[test]
fn serve_names_no_git_item() {
    let serve = read(&crates_dir().join("noted/src/cmd/serve.rs"));
    for word in [
        "noted_git",
        "noted-git",
        "GitRunner",
        "RealGit",
        "FakeGit",
        "clone_repository",
        "update_repository",
        "inspect(",
    ] {
        assert!(!serve.contains(word), "cmd/serve.rs names {word}");
    }
}

#[test]
fn no_other_crate_starts_git() {
    for name in crate_names() {
        if name == "noted-git" {
            continue;
        }
        let mut files = Vec::new();
        rust_files(&crates_dir().join(&name).join("src"), &mut files);
        for file in files {
            let text = read(&file);
            for pattern in [
                "Command::new(\"git\"",
                "Command::new(\"/usr/bin/git\"",
                "Command::new(\"git.exe\"",
            ] {
                assert!(
                    !text.contains(pattern),
                    "{} starts git with {pattern}",
                    file.display()
                );
            }
        }
    }
}

#[test]
fn the_sources_of_noted_git_hold_no_unsafe_and_start_no_shell() {
    let mut files = Vec::new();
    rust_files(&crates_dir().join("noted-git/src"), &mut files);
    assert!(!files.is_empty());
    for file in files {
        let text = read(&file);
        for pattern in ["sh -c", "\"sh\"", "\"bash\"", "unsafe {", "unsafe fn"] {
            assert!(
                !text.contains(pattern),
                "{} holds {pattern}",
                file.display()
            );
        }
    }
    assert!(read(&crates_dir().join("noted-git/src/lib.rs")).contains("#![forbid(unsafe_code)]"));
}

#[test]
fn real_rs_is_the_one_file_that_starts_a_process_and_it_starts_git() {
    let mut files = Vec::new();
    rust_files(&crates_dir().join("noted-git/src"), &mut files);
    let mut starters = Vec::new();
    for file in files {
        let text = read(&file);
        if text.contains("Command::new(") {
            starters.push((file, text));
        }
    }
    assert_eq!(
        starters.len(),
        1,
        "{:?}",
        starters.iter().map(|s| &s.0).collect::<Vec<_>>()
    );
    let (file, text) = &starters[0];
    assert!(
        file.ends_with("noted-git/src/real.rs"),
        "{}",
        file.display()
    );
    assert_eq!(text.matches("Command::new(").count(), 1);
    assert!(text.contains("Command::new(\"git\")"));
}

#[test]
fn no_crate_but_noted_git_names_the_runner_of_tests() {
    for name in crate_names() {
        if name == "noted-git" {
            continue;
        }
        let mut files = Vec::new();
        rust_files(&crates_dir().join(&name).join("src"), &mut files);
        if name == "noted" || name == "noted-tui" {
            rust_files(&crates_dir().join(&name).join("tests"), &mut files);
        }
        for file in files {
            let text = read(&file);
            for word in ["for_tests", "TestSetup"] {
                assert!(
                    !text.contains(word),
                    "{} names {word}, the runner of the tests of noted-git",
                    file.display()
                );
            }
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn real_git_new_allows_exactly_http_https_ssh() {
    use std::os::unix::fs::PermissionsExt;

    use noted_core::ItemId;
    use noted_git::{Calls, Cancel, GitRunner, Mode, RealGit};

    let root = fs::canonicalize(std::env::temp_dir())
        .expect("temp dir")
        .join(format!("noted-git-boundary-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let bin = root.join("bin");
    let store = root.join("store");
    fs::create_dir_all(&bin).expect("bin dir");
    fs::create_dir_all(store.join(".noted/repos")).expect("repos dir");
    let script = bin.join("git");
    fs::write(&script, "#!/bin/sh\necho \"$GIT_ALLOW_PROTOCOL\"\n").expect("script");
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).expect("chmod");

    let path = format!("{}:/usr/bin:/bin", bin.display());
    let calls = Calls::with_lookup(
        &store,
        &ItemId::from_parts(1_700_000_000_000, 7),
        "abc123",
        Mode::Batch,
        &|name| (name == "PATH").then(|| path.clone().into()),
    )
    .expect("calls");
    let output = RealGit::new()
        .run(&calls.version(), &Cancel::new(), &mut |_| {})
        .expect("the script ran");
    assert_eq!(output.stdout, b"http:https:ssh\n");
    fs::remove_dir_all(&root).expect("remove temp dir");
}
