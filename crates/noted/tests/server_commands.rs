//! Server administration and the signal boundary of the actual CLI process.

use noted_server::{ServerConfig, auth::verify_password};
use std::{
    io::Write,
    path::Path,
    process::{Command, Output, Stdio},
};

fn noted(dir: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_noted"));
    command
        .current_dir(dir)
        .env_remove("NOTED_STORE")
        .env_remove("NOTED_CONFIG");
    command
}

#[test]
fn hash_password_reads_stdin_without_echo() {
    let dir = tempfile::tempdir().unwrap();
    let mut child = noted(dir.path())
        .args(["server", "hash-password"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"fake-fixture-password\n")
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success() && out.stderr.is_empty());
    let phc = std::str::from_utf8(&out.stdout).unwrap().trim_end();
    assert!(!phc.contains("fake-fixture-password"));
    assert!(verify_password(phc, "fake-fixture-password"));
    assert!(!verify_password(phc, "fake-wrong"));
}

#[test]
fn token_admin_uses_the_explicit_config_and_saves_only_hashes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("custom.toml");
    let other = dir.path().join("environment.toml");
    let token = |operation: &str| -> Output {
        noted(dir.path())
            .env("NOTED_CONFIG", &other)
            .args(["-vvv", "server", "--config"])
            .arg(&path)
            .args(["token", operation, "fixture"])
            .output()
            .unwrap()
    };
    let out = token("create");
    assert!(out.status.success() && out.stderr.is_empty());
    let raw = std::str::from_utf8(&out.stdout).unwrap().trim_end();
    assert_eq!(raw.len(), 43);
    assert!(!std::fs::read_to_string(&path).unwrap().contains(raw));
    assert!(
        ServerConfig::load(&path).unwrap().tokens[0].sha256
            == noted_core::Hash::of(raw.as_bytes()).to_string()
    );
    assert!(!other.exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    }
    let duplicate = token("create");
    assert!(!duplicate.status.success() && duplicate.stdout.is_empty());
    let revoked = token("revoke");
    assert!(revoked.status.success() && revoked.stdout.is_empty() && revoked.stderr.is_empty());
    assert!(ServerConfig::load(&path).unwrap().tokens.is_empty());
    assert!(!token("revoke").status.success());
}

#[test]
fn concurrent_token_commands_preserve_independent_changes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("server.toml");
    let admin = |op, n| {
        noted(dir.path())
            .env("NOTED_CONFIG", &path)
            .args(["server", "token", op, &format!("fixture-{n}")])
            .stdout(Stdio::null())
            .spawn()
            .unwrap()
    };
    let wait = |children: Vec<std::process::Child>| {
        for mut child in children {
            assert!(child.wait().unwrap().success());
        }
    };
    wait((0..8).map(|n| admin("create", n)).collect());
    let mut children = Vec::new();
    for n in 0..8 {
        children.push(admin("revoke", n));
        children.push(admin("create", n + 8));
    }
    wait(children);
    let tokens = ServerConfig::load(&path).unwrap().tokens;
    assert_eq!(tokens.len(), 8);
    assert!((8..16).all(|n| tokens.iter().any(|t| t.name == format!("fixture-{n}"))));
}

#[cfg(unix)]
#[test]
fn interrupted_token_admin_releases_the_lock_for_retry() {
    use std::{fs, os::unix::fs::MetadataExt, sync::mpsc, time::Duration};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("server.toml");
    let lock = dir.path().join("server.toml.lock");
    // The FIFO rendezvous proves the actual CLI reached its locked config read.
    assert!(
        Command::new("mkfifo")
            .arg(&path)
            .status()
            .unwrap()
            .success()
    );
    let admin = || {
        let mut c = noted(dir.path());
        c.env("NOTED_CONFIG", &path)
            .args(["server", "token", "create", "fixture"])
            .stdout(Stdio::null());
        c
    };
    let mut child = admin().spawn().unwrap();
    let (tx, rx) = mpsc::channel();
    let fifo = path.clone();
    std::thread::spawn(move || {
        let _ = tx.send(fs::OpenOptions::new().write(true).open(fifo));
    });
    let writer = rx.recv_timeout(Duration::from_secs(5)).unwrap().unwrap();
    let inode = fs::metadata(&lock).unwrap().ino();
    child.kill().unwrap();
    assert!(!child.wait().unwrap().success());
    drop(writer);
    fs::remove_file(&path).unwrap();
    assert!(admin().status().unwrap().success());
    assert_eq!(ServerConfig::load(&path).unwrap().tokens.len(), 1);
    assert_eq!(fs::metadata(&lock).unwrap().ino(), inode);
}

#[test]
fn serve_loads_env_config_and_reports_invalid_keys_without_source_values() {
    let dir = tempfile::tempdir().unwrap();
    noted_core::Store::init(dir.path(), "fixture").unwrap();
    let path = dir.path().join("bad.toml");
    std::fs::write(&path, "typo = 'fake-secret-value'\n").unwrap();
    let out = noted(dir.path())
        .env("NOTED_CONFIG", path)
        .arg("serve")
        .output()
        .unwrap();
    let message = String::from_utf8(out.stderr).unwrap();
    assert!(
        !out.status.success() && message.contains("typo") && !message.contains("fake-secret-value")
    );
}

#[cfg(unix)]
#[test]
fn second_signal_ends_a_hanging_shutdown() {
    use std::{
        io::{BufRead, BufReader, Read},
        net::{SocketAddr, TcpStream},
        process::Child,
        sync::mpsc,
        time::{Duration, Instant},
    };
    struct Server(Child);
    impl Drop for Server {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let dir = tempfile::tempdir().unwrap();
    noted_core::Store::init(dir.path(), "fixture").unwrap();
    // The bind flag must override the non-loopback address in the file.
    std::fs::write(
        dir.path().join(".noted/server.toml"),
        "bind = '0.0.0.0:0'\n",
    )
    .unwrap();
    let mut server = Server(
        noted(dir.path())
            .args(["-v", "serve", "--bind", "127.0.0.1:0"])
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let stderr = server.0.stderr.take().unwrap();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            if let Some((_, address)) = line.split_once("listening on ") {
                let _ = tx.send(address.parse::<SocketAddr>().unwrap());
            }
        }
    });
    let addr = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    let config = noted_server::ServeConfig {
        store: noted_core::Store::open(dir.path()).unwrap(),
        bind: "127.0.0.1:0".into(),
        config: ServerConfig::default(),
        allow_hosts: vec![],
        open_browser: false,
    };
    assert!(
        noted_server::AppState::new(&config)
            .err()
            .unwrap()
            .to_string()
            .contains("another server owns")
    );
    let connect = |request: &[u8]| {
        let mut stream = TcpStream::connect(addr).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        stream.write_all(request).unwrap();
        BufReader::new(stream)
    };
    let mut upload = connect(b"POST /login HTTP/1.1\r\nHost: localhost\r\nOrigin: http://localhost\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: 200\r\nExpect: 100-continue\r\n\r\n");
    let mut line = String::new();
    upload.read_line(&mut line).unwrap();
    assert!(line.contains("100 Continue"));
    let mut events =
        connect(b"GET /events HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n");
    loop {
        line.clear();
        assert!(events.read_line(&mut line).unwrap() > 0);
        if line.contains("event: hello") {
            break;
        }
    }
    let signal = |kind: &str| {
        assert!(
            Command::new("kill")
                .args([kind, &server.0.id().to_string()])
                .status()
                .unwrap()
                .success()
        )
    };
    signal("-TERM");
    // EOF acknowledges the first signal; the incomplete POST is still live.
    events.read_to_end(&mut Vec::new()).unwrap();
    signal("-INT");
    let start = Instant::now();
    loop {
        if let Some(status) = server.0.try_wait().unwrap() {
            assert!(status.success());
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "second signal did not end shutdown"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(noted_server::AppState::new(&config).is_ok());
}
