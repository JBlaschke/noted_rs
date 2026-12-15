//! Cross-process sync scenarios. Only `.noted/` is private to each device.

use std::{
    collections::BTreeMap,
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc,
    thread,
    time::Duration,
};

use serde_json::Value;
use tempfile::TempDir;

const DEADLINE: Duration = Duration::from_secs(20);

struct Lab {
    tmp: TempDir,
    host: PathBuf,
}

fn timed(socket: TcpStream) -> TcpStream {
    socket.set_read_timeout(Some(DEADLINE)).unwrap();
    socket.set_write_timeout(Some(DEADLINE)).unwrap();
    socket
}

fn exchange(addr: SocketAddr, request: &[u8]) -> Vec<u8> {
    let mut socket = timed(TcpStream::connect_timeout(&addr, DEADLINE).unwrap());
    socket.write_all(request).unwrap();
    let mut response = Vec::new();
    socket.read_to_end(&mut response).unwrap();
    response
}

// Relay one local HTTP request per connection. Give the test the still-open client
// socket instead of acknowledging the first successful PUT. All server work is real.
struct PutGate {
    addr: SocketAddr,
    accepted: mpsc::Receiver<TcpStream>,
    relay: Option<thread::JoinHandle<()>>,
}

impl PutGate {
    fn start(server: SocketAddr, item: &str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, accepted) = mpsc::channel();
        let put = format!("PUT /api/v1/docs/{item} ");
        let relay = thread::spawn(move || {
            let mut gate = Some(tx);
            for client in listener.incoming() {
                let mut client = BufReader::new(timed(client.unwrap()));
                let mut start = String::new();
                client.read_line(&mut start).unwrap();
                if start.is_empty() {
                    break;
                } // Drop wakes accept with an empty connection.
                let mut header = start.clone();
                let mut size = 0;
                loop {
                    let mut line = String::new();
                    client.read_line(&mut line).unwrap();
                    if line == "\r\n" {
                        break;
                    }
                    let (name, value) = line.split_once(':').unwrap();
                    if name.eq_ignore_ascii_case("content-length") {
                        size = value.trim().parse().unwrap();
                    }
                    if !name.eq_ignore_ascii_case("connection") {
                        header.push_str(&line);
                    }
                }
                header.push_str("Connection: close\r\n\r\n");
                let mut request = header.into_bytes();
                let offset = request.len();
                request.resize(offset + size, 0);
                client.read_exact(&mut request[offset..]).unwrap();
                let response = exchange(server, &request);
                if start.starts_with(&put)
                    && let Some(tx) = gate.take()
                {
                    assert!(response.starts_with(b"HTTP/1.1 200 "));
                    tx.send(client.into_inner()).unwrap();
                } else {
                    client.get_mut().write_all(&response).unwrap();
                }
            }
        });
        Self {
            addr,
            accepted,
            relay: Some(relay),
        }
    }
}

impl Drop for PutGate {
    fn drop(&mut self) {
        let _ = TcpStream::connect_timeout(&self.addr, DEADLINE);
        let result = self.relay.take().unwrap().join();
        if !thread::panicking() {
            result.unwrap();
        }
    }
}

#[test]
fn killed_after_committed_put_recovers_without_losing_next_edit() {
    let lab = Lab::new();
    let id = lab.cli(&lab.host, &["add", "Interrupted note"]);
    let server = lab.serve();
    let item = format!("items/{id}.md");
    let gate = PutGate::start(server.addr, &item);
    let client = lab.clone_from(gate.addr, "client");
    let path = client.join(&item);
    let base = fs::read(&path).unwrap();
    append(&path, b"Committed before the signal\n");
    let sent = fs::read(&path).unwrap();
    let other = lab.cli(&client, &["add", "Also pending"]);
    let mut sync = Process(lab.command(&client).arg("sync").spawn().unwrap());
    let withheld = gate.accepted.recv_timeout(DEADLINE).expect("committed PUT");
    assert_eq!(fs::read(lab.host.join(&item)).unwrap(), sent);
    assert!(
        !lab.host
            .join(format!("items/{other}.events.jsonl"))
            .exists()
    );
    sync.0.kill().unwrap();
    assert!(!sync.0.wait().unwrap().success());
    drop(withheld);

    // A reversion after process death is a new edit even though it equals the old base.
    fs::write(path, base).unwrap();
    let expected = public_files(&client);
    lab.cli(&client, &["sync"]);
    same_files(&expected, &lab.host);
    assert!(lab.cli(&client, &["conflicts"]).is_empty());
    lab.converged(&[&client]);
}

impl Lab {
    fn empty() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let host = tmp.path().join("host");
        fs::create_dir(tmp.path().join("home")).unwrap();
        Self { tmp, host }
    }

    fn new() -> Self {
        let lab = Self::empty();
        lab.cli(lab.tmp.path(), &["init", "host"]);
        lab
    }

    fn command(&self, dir: &Path) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_noted"));
        let home = self.tmp.path().join("home");
        command
            .current_dir(dir)
            .env_clear()
            .env("HOME", &home)
            .env("XDG_CONFIG_HOME", home.join("config"))
            .stdin(Stdio::null());
        command
    }

    fn run(&self, dir: &Path, args: &[&str], code: i32) -> String {
        let result = assert_cmd::Command::from_std(self.command(dir))
            .args(args)
            .timeout(DEADLINE)
            .assert()
            .code(code);
        String::from_utf8(result.get_output().stdout.clone())
            .unwrap()
            .trim_end()
            .into()
    }

    fn cli(&self, dir: &Path, args: &[&str]) -> String {
        self.run(dir, args, 0)
    }

    fn serve(&self) -> Server {
        let mut child = Process(
            self.command(&self.host)
                .args(["-v", "serve", "--bind", "127.0.0.1:0"])
                .stderr(Stdio::piped())
                .spawn()
                .unwrap(),
        );
        let stderr = child.0.stderr.take().unwrap();
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                if let Some((_, addr)) = line.split_once("listening on ") {
                    let _ = tx.send(addr.parse::<SocketAddr>().unwrap());
                }
            }
        });
        Server {
            addr: rx.recv_timeout(DEADLINE).expect("server listening address"),
            _child: child,
        }
    }

    fn clone_from(&self, addr: SocketAddr, name: &str) -> PathBuf {
        self.cli(self.tmp.path(), &["clone", &format!("http://{addr}"), name]);
        let client = self.tmp.path().join(name);
        same_files(&public_files(&self.host), &client);
        client
    }

    fn converged(&self, clients: &[&Path]) {
        let expected = public_files(&self.host);
        for dir in clients {
            same_files(&expected, dir);
            let report = self.cli(dir, &["sync"]);
            assert!(
                report.ends_with("0 pulled, 0 pushed, 0 merged, 0 pending"),
                "{report}"
            );
            same_files(&expected, dir);
        }
        same_files(&expected, &self.host);
    }
}

struct Process(Child);

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Server {
    addr: SocketAddr,
    _child: Process,
}

type Files = BTreeMap<PathBuf, Vec<u8>>;

fn public_files(root: &Path) -> Files {
    fn collect(root: &Path, dir: &Path, files: &mut Files) {
        for entry in fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            let rel = path.strip_prefix(root).unwrap();
            if rel == Path::new(".noted") {
                continue;
            }
            if entry.file_type().unwrap().is_dir() {
                collect(root, &path, files);
            } else {
                files.insert(rel.to_owned(), fs::read(path).unwrap());
            }
        }
    }
    let mut files = Files::new();
    collect(root, root, &mut files);
    files
}

fn same_files(expected: &Files, dir: &Path) {
    let actual = public_files(dir);
    assert!(
        expected.keys().eq(actual.keys()),
        "path mismatch in {dir:?}: expected {:?}, found {:?}",
        expected.keys(),
        actual.keys()
    );
    for (path, bytes) in expected {
        assert_eq!(&actual[path], bytes, "{}", dir.join(path).display());
    }
}

fn append(path: &Path, bytes: &[u8]) {
    fs::OpenOptions::new()
        .append(true)
        .open(path)
        .unwrap()
        .write_all(bytes)
        .unwrap();
}

#[test]
fn clone_go_offline_and_push_in_one_sync() {
    let lab = Lab::empty();
    // Include an archive and workflows in the ground truth as well as item histories.
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/store-basic");
    for (path, bytes) in public_files(&fixture) {
        let dest = lab.host.join(path);
        fs::create_dir_all(dest.parent().unwrap()).unwrap();
        fs::write(dest, bytes).unwrap();
    }
    let server = lab.serve();
    let laptop = lab.clone_from(server.addr, "laptop");
    drop(server);
    let baseline = public_files(&lab.host);
    let id = lab.cli(&laptop, &["add", "--todo", "Offline task"]);
    lab.cli(&laptop, &["todo", "tick", &id]);
    same_files(&baseline, &lab.host);
    let edited = public_files(&laptop);
    assert_ne!(baseline.keys().len(), edited.keys().len());
    let server = lab.serve();
    lab.cli(
        &laptop,
        &["remote", "set", &format!("http://{}", server.addr)],
    );
    lab.cli(&laptop, &["sync"]);
    same_files(&edited, &lab.host);
    lab.converged(&[&laptop]);
}

#[test]
fn two_clones_merge_independent_fields_and_opaque_history() {
    let lab = Lab::new();
    let id = lab.cli(&lab.host, &["add", "--todo", "Shared task"]);
    let server = lab.serve();
    let first = lab.clone_from(server.addr, "first");
    let second = lab.clone_from(server.addr, "second");
    let history = format!("items/{id}.events.jsonl");
    lab.cli(&first, &["todo", "tick", &id]);
    append(&first.join(&history), b"opaque first: \xff\n");
    let item = format!("items/{id}.md");
    let mut bytes = fs::read(second.join(&item)).unwrap();
    bytes.extend_from_slice(b"Body written by an outside editor\n");
    fs::write(second.join(&item), bytes).unwrap();
    append(&second.join(&history), b"opaque second: \xfe\n");

    let histories: Vec<_> = [&first, &second]
        .map(|dir| fs::read(dir.join(&history)).unwrap())
        .into();
    lab.cli(&first, &["sync"]);
    lab.cli(&second, &["sync"]);
    lab.cli(&first, &["sync"]);
    let merged = fs::read_to_string(lab.host.join(item)).unwrap();
    assert!(merged.ends_with("Body written by an outside editor\n"));
    assert!(merged.contains("status = \"done\""));
    let log = fs::read(lab.host.join(history)).unwrap();
    for line in histories
        .iter()
        .flat_map(|h| h.split(|b| *b == b'\n'))
        .filter(|s| !s.is_empty())
    {
        assert!(
            log.split(|b| *b == b'\n').any(|entry| entry == line),
            "missing history line: {line:?}"
        );
    }
    lab.converged(&[&first, &second]);
}

fn parked_copy(lab: &Lab, client: &Path, path: &str) -> Vec<u8> {
    let parks: Vec<Value> =
        serde_json::from_str(&lab.cli(client, &["conflicts", "list", "--json"])).unwrap();
    assert_eq!(parks.len(), 1);
    assert_eq!(parks[0]["path"], path);
    fs::read(
        client
            .join(".noted/conflicts")
            .join(parks[0]["id"].as_str().unwrap())
            .join("local"),
    )
    .unwrap()
}

#[test]
fn two_clones_park_the_exact_losing_edit() {
    let lab = Lab::new();
    let id = lab.cli(&lab.host, &["add", "Shared note"]);
    let server = lab.serve();
    let first = lab.clone_from(server.addr, "first");
    let second = lab.clone_from(server.addr, "second");
    let item = format!("items/{id}.md");
    append(&first.join(&item), b"\nfirst body\n");
    append(&second.join(&item), b"\nsecond body\n");
    let winner = fs::read(first.join(&item)).unwrap();
    let loser = fs::read(second.join(&item)).unwrap();
    lab.cli(&first, &["sync"]);
    lab.run(&second, &["sync"], 1);
    assert_eq!(fs::read(lab.host.join(&item)).unwrap(), winner);
    assert_eq!(parked_copy(&lab, &second, &item), loser);
    lab.converged(&[&first, &second]);
}

#[test]
fn edit_survives_delete_in_either_sync_order() {
    for delete_first in [true, false] {
        let lab = Lab::new();
        let id = lab.cli(&lab.host, &["add", "Before deletion"]);
        let server = lab.serve();
        let deleter = lab.clone_from(server.addr, "deleter");
        let editor = lab.clone_from(server.addr, "editor");
        let item = format!("items/{id}.md");
        lab.cli(&deleter, &["rm", &id]);
        assert!(!deleter.join(&item).exists());
        append(&editor.join(&item), b"Keep this edit\n");
        let expected = fs::read(editor.join(&item)).unwrap();
        let (first, second) = if delete_first {
            (&deleter, &editor)
        } else {
            (&editor, &deleter)
        };
        for client in [first, second, first] {
            lab.cli(client, &["sync"]);
        }
        assert_eq!(fs::read(lab.host.join(item)).unwrap(), expected);
        lab.converged(&[&deleter, &editor]);
    }
}
