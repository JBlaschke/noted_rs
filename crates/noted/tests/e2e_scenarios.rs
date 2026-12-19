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
    time::{Duration, Instant},
};

use serde_json::Value;
use tempfile::TempDir;

const DEADLINE: Duration = Duration::from_secs(20);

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
                // Drop wakes accept with an empty connection.
                if start.is_empty() {
                    break;
                }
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
    use std::os::unix::process::ExitStatusExt;
    assert_eq!(sync.0.wait().unwrap().signal(), Some(9));
    drop(withheld);

    // A reversion after process death is a new edit even though it equals the old base.
    fs::write(path, base).unwrap();
    let expected = public_files(&client);
    lab.cli(&client, &["sync"]);
    same_files(&expected, &lab.host);
    assert!(lab.cli(&client, &["conflicts"]).is_empty());
    lab.converged(&[&client]);
}

struct Lab {
    tmp: TempDir,
    host: PathBuf,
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
        assert!(
            &actual[path] == bytes,
            "different bytes at {}",
            dir.join(path).display()
        );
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
    let item = format!("items/{id}.md");
    append(&lab.host.join(&item), b"\nBeforeEditor\n");
    let server = lab.serve();
    let first = lab.clone_from(server.addr, "first");
    let second = lab.clone_from(server.addr, "second");
    disable_auto_sync(&second);
    let mut idle_tui = LaptopTui::start(
        &lab,
        &second,
        &build_tui_launcher(lab.tmp.path()),
        "BeforeEditor",
    );
    let history = format!("items/{id}.events.jsonl");
    lab.cli(&first, &["todo", "tick", &id]);
    append(&first.join(&history), b"opaque first: \xff\n");
    let mut bytes = fs::read(second.join(&item)).unwrap();
    bytes.extend_from_slice(b"\nExternalEditMarker\n");
    fs::write(second.join(&item), bytes).unwrap();
    // No key, CLI store open or sync can trigger the reload on this client.
    idle_tui.wait_text("ExternalEditMarker");
    idle_tui.quit();
    append(&second.join(&history), b"opaque second: \xfe\n");

    let histories = [&first, &second].map(|dir| fs::read(dir.join(&history)).unwrap());
    lab.cli(&first, &["sync"]);
    lab.cli(&second, &["sync"]);
    lab.cli(&first, &["sync"]);
    let merged = fs::read_to_string(lab.host.join(item)).unwrap();
    assert!(merged.ends_with("ExternalEditMarker\n"));
    assert!(merged.contains("status = \"done\""));
    let log = fs::read(lab.host.join(history)).unwrap();
    assert_kept_lines(&histories, &log);
    lab.converged(&[&first, &second]);
}

fn assert_kept_lines(histories: &[Vec<u8>], log: &[u8]) {
    for line in histories
        .iter()
        .flat_map(|h| h.split(|b| *b == b'\n'))
        .filter(|s| !s.is_empty())
    {
        assert!(
            log.split(|b| *b == b'\n').any(|entry| entry == line),
            "missing history line with hash {}",
            noted_core::Hash::of(line)
        );
    }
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

// A pipe for keystrokes and a private controlling terminal for the real TUI. Use
// the native toolchain already needed for ring, including on guests without Python,
// script(1), expect, a browser, or a login terminal. The test owns and reaps both
// processes: one forwards keys to the master, the other execs noted on the slave.
const TUI_LAUNCHER: &str = r#"
#include <fcntl.h>
#include <stdio.h>
#include <sys/ioctl.h>
#include <unistd.h>
#ifdef __APPLE__
#include <util.h>
#else
#include <pty.h>
#endif

int main(int argc, char **argv) {
    if (argc > 2) {
        if (setsid() < 0) return 1;
        int slave = open(argv[1], O_RDWR | O_NOCTTY);
        if (slave < 0 || ioctl(slave, TIOCSCTTY, 0) < 0) return 1;
        if (dup2(slave, STDIN_FILENO) < 0) return 1;
        close(slave);
        // Keep stdout as the capture pipe; terminal size comes from /dev/tty.
        execv(argv[2], argv + 2);
        perror("exec noted tui");
        return 1;
    }
    int master, slave;
    struct winsize size = { .ws_row = 32, .ws_col = 100 };
    if (openpty(&master, &slave, NULL, NULL, &size) < 0) return 1;
    const char *name = ttyname(slave);
    if (!name || puts(name) < 0 || fflush(stdout) != 0) return 1;
    char key;
    while (read(STDIN_FILENO, &key, 1) == 1) {
        if (write(master, &key, 1) != 1) return 1;
    }
    return 0;
}
"#;

fn build_tui_launcher(dir: &Path) -> PathBuf {
    let source = dir.join("pty.c");
    let binary = dir.join("pty");
    fs::write(&source, TUI_LAUNCHER).unwrap();
    assert_cmd::Command::new("cc")
        .arg(&source)
        .arg("-lutil")
        .arg("-o")
        .arg(&binary)
        .timeout(DEADLINE)
        .assert()
        .success();
    binary
}

struct LaptopTui {
    child: Process,
    feeder: Process,
    output: mpsc::Receiver<Vec<u8>>,
    pending: Vec<u8>,
    screen: AsciiScreen,
}

// The test launches --ascii in the 100x32 PTY above. Replay the backend's
// positioned writes (including spaces); reject unknown controls rather than
// letting an unsupported erase or cursor move produce a false match.
struct AsciiScreen {
    rows: [[u8; 100]; 32],
    row: usize,
    col: usize,
    bracketed_paste: bool,
}

impl AsciiScreen {
    fn apply(&mut self, mut bytes: &[u8]) {
        while let Some((&next, rest)) = bytes.split_first() {
            if next != 0x1b {
                assert!(
                    (b' '..=b'~').contains(&next),
                    "unexpected display byte {next}"
                );
                self.rows[self.row][self.col] = next;
                self.col += 1;
                bytes = rest;
                continue;
            }
            let csi = rest.strip_prefix(b"[").expect("expected CSI");
            let end = csi.iter().position(|b| (0x40..=0x7e).contains(b)).unwrap();
            let args = std::str::from_utf8(&csi[..end]).unwrap();
            match (csi[end], args) {
                (b'H', position) => {
                    let (row, col) = position.split_once(';').unwrap();
                    self.row = row.parse::<usize>().unwrap() - 1;
                    self.col = col.parse::<usize>().unwrap() - 1;
                }
                (b'm', _) => {} // Style only.
                (b'h', "?2004") => self.bracketed_paste = true,
                (b'l', "?2004") => self.bracketed_paste = false,
                (b'h' | b'l', "?25") => {} // Cursor visibility leaves cells intact.
                (b'l', "?1049") => assert!(
                    !self.bracketed_paste,
                    "paste mode survived alternate-screen exit"
                ),
                (b'h', "?1049") | (b'J', "2") => self.rows.fill([b' '; 100]),
                other => panic!("unsupported screen control: {other:?}"),
            }
            bytes = &csi[end + 1..];
        }
    }
}

impl LaptopTui {
    fn start(lab: &Lab, client: &Path, launcher: &Path, ready_text: &str) -> Self {
        let mut feeder = Process(
            Command::new(launcher)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap(),
        );
        let stdout = feeder.0.stdout.take().unwrap();
        let (tx, slave) = mpsc::channel();
        thread::spawn(move || {
            if let Some(Ok(path)) = BufReader::new(stdout).lines().next() {
                let _ = tx.send(path);
            }
        });
        let mut command = Command::new(launcher);
        command
            .current_dir(client)
            .env_clear()
            .env("HOME", lab.tmp.path().join("home"))
            .env("XDG_CONFIG_HOME", lab.tmp.path().join("home/config"))
            .env("TERM", "xterm")
            .arg(slave.recv_timeout(DEADLINE).expect("private PTY slave"))
            .args([env!("CARGO_BIN_EXE_noted"), "tui", "--ascii"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped());
        let mut child = Process(command.spawn().unwrap());
        let mut stdout = child.0.stdout.take().unwrap();
        let (tx, output) = mpsc::channel();
        thread::spawn(move || {
            let mut buf = [0; 4096];
            while let Ok(n) = stdout.read(&mut buf) {
                if n == 0 || tx.send(buf[..n].to_vec()).is_err() {
                    break;
                }
            }
        });
        let mut tui = Self {
            child,
            feeder,
            output,
            pending: Vec::new(),
            screen: AsciiScreen {
                rows: [[b' '; 100]; 32],
                row: 0,
                col: 0,
                bracketed_paste: false,
            },
        };
        tui.wait_text(ready_text);
        assert!(
            tui.screen.bracketed_paste,
            "TUI did not enable bracketed paste"
        );
        tui
    }

    fn wait_text(&mut self, text: &str) {
        // Ratatui hides the cursor at the end of each draw. Pipe reads can
        // split a control sequence or contain several complete draws.
        const END_DRAW: &[u8] = b"\x1b[?25l";
        let deadline = Instant::now() + DEADLINE;
        loop {
            while let Some(end) = self
                .pending
                .windows(END_DRAW.len())
                .position(|w| w == END_DRAW)
            {
                self.screen.apply(&self.pending[..end]);
                self.pending.drain(..end + END_DRAW.len());
                if self
                    .screen
                    .rows
                    .iter()
                    .any(|row| row.windows(text.len()).any(|w| w == text.as_bytes()))
                {
                    return;
                }
            }
            let chunk = self
                .output
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .unwrap_or_else(|e| panic!("waiting for TUI row containing {text:?}: {e}"));
            self.pending.extend(chunk);
        }
    }

    fn quit(mut self) {
        self.keys(b"q");
        self.assert_restored();
    }

    fn assert_restored(mut self) {
        wait_for("TUI exit", || {
            self.child.0.try_wait().unwrap().is_some_and(|exit| {
                assert!(exit.success());
                true
            })
        });
        for chunk in self.output {
            self.pending.extend(chunk);
        }
        self.screen.apply(&self.pending);
        assert!(
            !self.screen.bracketed_paste,
            "TUI exited with bracketed paste enabled"
        );
    }

    fn keys(&mut self, keys: &[u8]) {
        self.feeder
            .0
            .stdin
            .as_mut()
            .unwrap()
            .write_all(keys)
            .unwrap();
    }
}

#[test]
fn interrupts_restore_bracketed_paste() {
    let lab = Lab::new();
    let launcher = build_tui_launcher(lab.tmp.path());
    let mut tui = LaptopTui::start(&lab, &lab.host, &launcher, "No items yet");
    tui.keys(b"\x03");
    tui.assert_restored();

    let tui = LaptopTui::start(&lab, &lab.host, &launcher, "No items yet");
    assert!(
        Command::new("kill")
            .arg("-INT")
            .arg(tui.child.0.id().to_string())
            .status()
            .unwrap()
            .success()
    );
    tui.assert_restored();
}

fn wait_for(condition: &str, mut observed: impl FnMut() -> bool) {
    let start = Instant::now();
    while !observed() {
        assert!(
            start.elapsed() < DEADLINE,
            "timed out waiting for {condition}"
        );
        thread::sleep(Duration::from_millis(15));
    }
}

struct Page {
    header: String,
    html: String,
}

fn page(addr: SocketAddr, path: &str) -> Page {
    let request = format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    let response = String::from_utf8(exchange(addr, request.as_bytes())).unwrap();
    let (header, html) = response.split_once("\r\n\r\n").unwrap();
    assert!(header.starts_with("HTTP/1.1 200 "), "{header}");
    Page {
        header: header.into(),
        html: html.into(),
    }
}

fn attr<'a>(element: &'a str, name: &str) -> &'a str {
    element
        .split_once(&format!(" {name}=\""))
        .unwrap()
        .1
        .split_once('"')
        .unwrap()
        .0
}

impl Page {
    fn submit(&self, addr: SocketAddr, form: &str, fields: &[(&str, &str)]) {
        let (tag, controls) = form.split_once('>').unwrap();
        assert_eq!(attr(tag, "method"), "post");
        let path = attr(tag, "action");
        let mut body = url::form_urlencoded::Serializer::new(String::new());
        for input in controls.split("<input").skip(1) {
            let tag = input.split_once('>').unwrap().0;
            // A control without a name is not posted (the pickers' search box and ticks).
            if !tag.contains(" name=\"") {
                continue;
            }
            let name = attr(tag, "name");
            if fields.iter().all(|(field, _)| *field != name) {
                body.append_pair(name, attr(tag, "value"));
            }
        }
        for &(key, value) in fields {
            assert!(controls.contains(&format!("name=\"{key}\"")));
            body.append_pair(key, value);
        }
        let body = body.finish();
        assert!(body.contains("csrf=") && body.contains("hash="));
        let cookie = self
            .header
            .lines()
            .filter_map(|line| line.split_once(':'))
            .find(|(name, _)| name.eq_ignore_ascii_case("set-cookie"))
            .unwrap()
            .1
            .trim()
            .split(';')
            .next()
            .unwrap();
        let request = format!(
            "POST {path} HTTP/1.1\r\nHost: {addr}\r\nOrigin: http://{addr}\r\nCookie: {cookie}\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let response = String::from_utf8(exchange(addr, request.as_bytes())).unwrap();
        assert!(
            response.starts_with("HTTP/1.1 303 "),
            "{}",
            response.lines().next().unwrap()
        );
    }

    fn form_with(&self, needle: &str) -> &str {
        self.html
            .split("<form")
            .skip(1)
            .map(|s| s.split_once("</form>").unwrap().0)
            .find(|form| form.contains(needle))
            .expect("native dashboard form")
    }
}

fn disable_auto_sync(client: &Path) {
    use noted_core::config::LocalConfig;
    let mut prefs = LocalConfig::load(client).unwrap();
    prefs.remote.as_mut().unwrap().auto_sync = false;
    prefs.save(client).unwrap();
}

#[test]
fn offline_tui_and_phone_form_converge_after_one_u() {
    let lab = Lab::new();
    let launcher = build_tui_launcher(lab.tmp.path());
    let id = lab.cli(&lab.host, &["add", "--todo", "Task"]);
    let item = format!("items/{id}.md");
    let route = format!("/items/{id}");
    let server = lab.serve();
    let laptop = lab.clone_from(server.addr, "laptop");
    disable_auto_sync(&laptop);
    drop(server);
    let mut tui = LaptopTui::start(&lab, &laptop, &launcher, "Task");
    let local = laptop.join(&item);
    tui.keys(b"r laptop\r");
    wait_for("offline rename", || {
        fs::read_to_string(&local)
            .unwrap()
            .contains("title = \"Task laptop\"")
    });
    let original_draft = fs::read(&local).unwrap();

    let server = lab.serve();
    lab.cli(
        &laptop,
        &["remote", "set", &format!("http://{}", server.addr)],
    );
    assert!(
        !noted_core::config::LocalConfig::load(&laptop)
            .unwrap()
            .remote
            .unwrap()
            .auto_sync
    );
    let phone = page(server.addr, &route);
    assert!(phone.html.contains("0/1") && !phone.html.contains("Task laptop"));
    let done = phone.form_with("role=\"checkbox\" aria-checked=\"false\"");
    assert!(done.contains("name=\"status\" value=\"done\""));
    assert!(
        attr(done.split_once('>').unwrap().0, "action").starts_with(&format!("{route}/stages/"))
    );
    phone.submit(server.addr, done, &[("status", "done")]);
    let phone = page(server.addr, &route);
    assert!(phone.html.contains("1/1") && !phone.html.contains("Task laptop"));
    assert_eq!(fs::read(&local).unwrap(), original_draft);
    assert!(lab.cli(&laptop, &["tree"]).contains("0/1"));

    let log = format!("items/{id}.events.jsonl");
    let histories = [&laptop, &lab.host].map(|dir| fs::read(dir.join(&log)).unwrap());
    tui.wait_text("Task laptop ..... 0/1");
    tui.keys(b"u");
    tui.wait_text("Task laptop ##### 1/1");
    // Watch atomic replacements of these two paths. A terminal redraw may emit only
    // the changed characters of a status message, and a CLI sync here could mask a bug.
    wait_for("laptop title, phone stage and both logs", || {
        let remote = fs::read_to_string(lab.host.join(&item)).unwrap();
        remote.contains("Task laptop")
            && remote.contains("status = \"done\"")
            && fs::read(&local).unwrap() == remote.as_bytes()
            && fs::read(laptop.join(&log)).unwrap() == fs::read(lab.host.join(&log)).unwrap()
    });
    same_files(&public_files(&lab.host), &laptop);
    assert_kept_lines(&histories, &fs::read(laptop.join(&log)).unwrap());
    let phone = page(server.addr, &route);
    assert!(phone.html.contains("Task laptop") && phone.html.contains("1/1"));
    let tree = lab.cli(&laptop, &["tree"]);
    assert!(
        tree.lines()
            .any(|s| s.contains("Task laptop") && s.contains("1/1")),
        "{tree}"
    );
    assert!(lab.cli(&laptop, &["conflicts"]).is_empty());
    lab.converged(&[&laptop]);

    // A fresh session starts on the agreed version before the next pair of edits.
    tui.quit();
    let mut tui = LaptopTui::start(&lab, &laptop, &launcher, "1/1");
    tui.keys(b"r draft\r");
    wait_for("second rename", || {
        fs::read_to_string(&local)
            .unwrap()
            .contains("Task laptop draft")
    });
    let losing_file = fs::read(&local).unwrap();
    let edit = page(server.addr, &format!("{route}/edit"));
    let form = edit.form_with("<textarea name=\"body\"");
    edit.submit(server.addr, form, &[("title", "Phone title"), ("body", "")]);
    tui.keys(b"u");
    wait_for("server title and merged log", || {
        fs::read_to_string(&local).unwrap().contains("Phone title")
            && fs::read(laptop.join(&log)).unwrap() == fs::read(lab.host.join(&log)).unwrap()
    });
    assert!(fs::read_to_string(&local).unwrap().contains("Phone title"));
    assert_eq!(parked_copy(&lab, &laptop, &item), losing_file);
    let phone = page(server.addr, &route);
    assert!(phone.html.contains("Phone title") && phone.html.contains("1/1"));
    tui.quit();
    lab.converged(&[&laptop]);
}
