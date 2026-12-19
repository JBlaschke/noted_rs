//! Exercise session ownership across immediate restarts with live HTTP clients.

use std::{fs::File, net::SocketAddr, time::Duration};

use noted_core::{Hash, Store};
use noted_server::{
    ServeConfig, auth,
    config::{TokenEntry, UserEntry},
    start,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpStream,
};

async fn request(addr: SocketAddr, headers: &str) -> BufReader<TcpStream> {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    stream.write_all(headers.as_bytes()).await.unwrap();
    BufReader::new(stream)
}

async fn send_body(addr: SocketAddr, headers: &str, body: &str) -> BufReader<TcpStream> {
    let headers = format!(
        "{headers}\r\nHost: localhost\r\nConnection: close\r\nContent-Length: {}\r\nExpect: 100-continue\r\n\r\n",
        body.len()
    );
    let mut stream = request(addr, &headers).await;
    let mut interim = [0; 25];
    stream.read_exact(&mut interim).await.unwrap();
    assert_eq!(&interim, b"HTTP/1.1 100 Continue\r\n\r\n");
    stream.get_mut().write_all(body.as_bytes()).await.unwrap();
    stream
}

async fn login(addr: SocketAddr) -> BufReader<TcpStream> {
    let body = "name=fixture&password=fake-restart-password";
    send_body(addr, "POST /login HTTP/1.1\r\nContent-Type: application/x-www-form-urlencoded\r\nSec-Fetch-Site: same-origin", body).await
}

#[tokio::test]
async fn immediate_restart_with_abandoned_login_and_pending_store_write() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = ServeConfig {
        store: Store::init(dir.path(), "restart").unwrap(),
        bind: "127.0.0.1:0".into(),
        config: Default::default(),
        allow_hosts: vec![],
        open_browser: false,
    };
    cfg.config.users.push(UserEntry {
        name: "fixture".into(),
        password_hash: auth::hash_password("fake-restart-password").unwrap(),
    });
    cfg.config.tokens.push(TokenEntry {
        name: "fixture".into(),
        sha256: Hash::of(b"fake-restart-token").to_string(),
    });
    let marker = std::fs::read_to_string(dir.path().join("noted.toml")).unwrap();
    let mut server = start(cfg.clone()).await.unwrap();
    assert!(
        start(cfg.clone())
            .await
            .unwrap_err()
            .to_string()
            .contains("another server owns")
    );
    for _ in 0..200 {
        let addr = server.local_addr();
        let mut response = String::new();
        login(addr)
            .await
            .read_to_string(&mut response)
            .await
            .unwrap();
        let cookie = response
            .lines()
            .find_map(|line| line.strip_prefix("set-cookie: "))
            .unwrap()
            .split(';')
            .next()
            .unwrap();
        let events_request =
            format!("GET /events HTTP/1.1\r\nHost: localhost\r\nCookie: {cookie}\r\n\r\n");

        let mut events = request(addr, &events_request).await;
        let mut line = String::new();
        while !line.contains("event: hello") {
            line.clear();
            assert_ne!(events.read_line(&mut line).await.unwrap(), 0);
            if line.starts_with("HTTP/") {
                assert!(line.contains("200 OK"));
            }
        }

        let pending_login = login(addr).await;
        let lock = File::open(cfg.store.state_dir().join("lock")).unwrap();
        fs4::FileExt::lock(&lock).unwrap();
        let mut write = send_body(
            addr,
            "PUT /api/v1/docs/noted.toml HTTP/1.1\r\nAuthorization: Bearer fake-restart-token\r\nIf-None-Match: *",
            &marker,
        )
        .await;
        // A disconnected login may still be verifying its password on the blocking pool.
        drop(pending_login);
        let stop = tokio::spawn(server.shutdown());
        tokio::time::timeout(Duration::from_secs(3), events.read_to_end(&mut Vec::new()))
            .await
            .unwrap()
            .unwrap();
        drop(lock);
        stop.await.unwrap().unwrap();
        server = start(cfg.clone()).await.unwrap();
        let mut signed_in = request(server.local_addr(), &format!("GET /items HTTP/1.1\r\nHost: localhost\r\nCookie: {cookie}\r\nConnection: close\r\n\r\n")).await;
        line.clear();
        signed_in.read_line(&mut line).await.unwrap();
        assert!(line.starts_with("HTTP/1.1 200"));
        let mut reply = String::new();
        write.read_to_string(&mut reply).await.unwrap();
        assert!(reply.starts_with("HTTP/1.1 412"), "{reply}");
    }
    server.shutdown().await.unwrap();
}
