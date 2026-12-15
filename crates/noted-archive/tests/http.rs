use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;
use std::time::{Duration, Instant};

use noted_archive::{ArchiveError, Fetch, FetchRequest, HttpFetcher};

fn request(
    limit: u64,
    timeout: Duration,
    reply: impl FnOnce(TcpStream) + Send + 'static,
) -> Result<noted_archive::FetchResponse, ArchiveError> {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let worker = thread::spawn(move || {
        let (socket, _) = listener.accept().unwrap();
        let reader = BufReader::new(&socket);
        let lines: Vec<_> = reader
            .lines()
            .map(Result::unwrap)
            .take_while(|s| !s.is_empty())
            .collect();
        assert!(
            lines
                .iter()
                .any(|s| s.to_lowercase() == format!("host: pinned.invalid:{}", addr.port()))
        );
        assert!(
            lines
                .iter()
                .any(|s| s.to_lowercase() == "user-agent: archive-test")
        );
        reply(socket);
    });
    let req = FetchRequest {
        url: format!("http://pinned.invalid:{}/doc", addr.port())
            .parse()
            .unwrap(),
        addrs: vec![addr.ip()],
        max_bytes: limit,
        timeout,
        user_agent: "archive-test".into(),
    };
    let result = HttpFetcher::new().get(&req);
    worker.join().unwrap();
    result
}

#[test]
fn pinned_get_keeps_host_and_does_not_follow_redirects() {
    let response = request(0, Duration::from_secs(2), |mut s| {
        s.write_all(b"HTTP/1.1 302 Found\r\nLocation: /next\r\nContent-Length: 1024\r\n\r\n")
            .unwrap()
    })
    .unwrap();
    assert_eq!(response.status, 302);
    assert_eq!(response.location.as_deref(), Some("/next"));
    assert!(response.body.is_empty());
}

#[test]
fn decoded_body_limit_includes_gzip_and_open_ended_responses() {
    let result = request(100, Duration::from_secs(2), |mut s| {
        s.write_all(b"HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: 39\r\n\r\n")
            .unwrap();
        // 4 KiB of 'X', gzip-compressed.
        s.write_all(&[
            31, 139, 8, 0, 0, 0, 0, 0, 0, 255, 237, 193, 1, 13, 0, 0, 0, 194, 160, 154, 239, 159,
            196, 30, 14, 40, 0, 0, 0, 224, 221, 0, 242, 159, 47, 92, 0, 16, 0, 0,
        ])
        .unwrap();
    });
    assert!(
        matches!(result, Err(ArchiveError::TooLarge { limit: 100 })),
        "{result:?}"
    );
    let result = request(100, Duration::from_secs(2), |mut s| {
        s.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n")
            .unwrap();
        while s.write_all(&[0; 1024]).is_ok() {}
    });
    assert!(
        matches!(result, Err(ArchiveError::TooLarge { limit: 100 })),
        "{result:?}"
    );
}

#[test]
fn stalled_and_trickling_bodies_hit_the_deadline() {
    for trickle in [false, true] {
        let result = request(1024, Duration::from_millis(150), move |mut s| {
            s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1024\r\n\r\n")
                .unwrap();
            let start = Instant::now();
            while start.elapsed() < Duration::from_millis(500) {
                if trickle && s.write_all(b"a").is_err() {
                    break;
                }
                thread::sleep(Duration::from_millis(20));
            }
        });
        assert!(
            matches!(result, Err(ArchiveError::Timeout(_))),
            "{result:?}"
        );
    }
}
