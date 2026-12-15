use std::io::{BufRead, BufReader, Read, Write};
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
        listener.set_nonblocking(true).unwrap();
        let start = Instant::now();
        let socket = loop {
            match listener.accept() {
                Ok((socket, _)) => break socket,
                Err(e)
                    if e.kind() == std::io::ErrorKind::WouldBlock
                        && start.elapsed() < Duration::from_secs(3) =>
                {
                    thread::sleep(Duration::from_millis(1))
                }
                Err(e) => panic!("fixture did not receive the GET: {e}"),
            }
        };
        socket.set_nonblocking(false).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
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

fn archive_response(
    path: &str,
    response: &'static [u8],
) -> (noted_archive::Archived, noted_core::BlobMeta, Vec<u8>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/{path}", listener.local_addr().unwrap());
    let server = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let _headers: Vec<_> = BufReader::new(&socket)
            .lines()
            .map(Result::unwrap)
            .take_while(|s| !s.is_empty())
            .collect();
        socket.write_all(response).unwrap();
    });
    let dir = tempfile::tempdir().unwrap();
    let store = noted_core::Store::init(dir.path(), "test").unwrap();
    let opts = noted_archive::ArchiveOptions {
        allow_private: true,
        ..Default::default()
    };
    let result = noted_archive::archive_url(&store, &url, &opts).unwrap();
    server.join().unwrap();
    let mut body = Vec::new();
    store
        .open_blob(&result.blob)
        .unwrap()
        .unwrap()
        .read_to_end(&mut body)
        .unwrap();
    let meta = store.blob_meta(&result.blob).unwrap().unwrap();
    (result, meta, body)
}

#[test]
fn http_to_store_keeps_binary_and_response_metadata() {
    let (result, meta, body) = archive_response("file.bin", b"HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: 4\r\n\r\n\x00\xff\r\n");
    assert_eq!(body, b"\x00\xff\r\n");
    assert_eq!(meta.sha256, noted_core::Hash::of(&body));
    assert_eq!(meta.size, 4);
    assert_eq!(meta.file_name.as_deref(), Some("file.bin"));
    assert_eq!(result.media_type, "application/octet-stream");
}

#[test]
fn legacy_plain_text_is_never_silently_transcoded() {
    let plain = b"HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=iso-8859-1\r\nContent-Length: 1\r\n\r\n\xe9";
    let gzip = b"HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=iso-8859-1\r\nContent-Encoding: gzip\r\nContent-Length: 21\r\n\r\n\x1f\x8b\x08\x00\x00\x00\x00\x00\x00\xff\x7b\x09\x00\x51\xb5\xd4\x0b\x01\x00\x00\x00";
    for wire in [plain.as_slice(), gzip.as_slice()] {
        let response = request(1, Duration::from_secs(2), move |mut s| {
            s.write_all(wire).unwrap()
        })
        .unwrap();
        assert_eq!(response.body, [0xe9]);
        let (result, meta, blob) = archive_response("accent.txt", wire);
        assert_eq!(blob, [0xe9]);
        assert_eq!(result.blob, noted_core::Hash::of(&[0xe9]));
        assert_eq!(meta.sha256, result.blob);
        assert_eq!(meta.size, 1);
        assert_eq!(meta.media_type, "text/plain");
    }
}

#[test]
fn http_html_charset_is_applied_only_when_rewriting() {
    let (page, meta, blob) = archive_response("page.html", b"HTTP/1.1 200 OK\r\nContent-Type: text/html; CHARSET=\"windows-1252\"\r\nConnection: close\r\n\r\n<meta charset=utf-8><title>Caf\xe9</title><p>\x803</p>");
    let html = String::from_utf8(blob).unwrap();
    assert_eq!(page.title.as_deref(), Some("Café"));
    assert!(html.contains("<p>€3</p>"));
    assert!(html.contains(r#"<head><meta charset="utf-8">"#));
    assert_eq!(meta.media_type, "text/html");
    assert_eq!(page.blob, noted_core::Hash::of(html.as_bytes()));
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
fn failed_assets_charge_only_consumed_bytes_and_allow_later_inlining() {
    let html = b"<img src='/no-response'><img src='/partial'><img src='/ok'>";
    for spare in [7, 6] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/page", listener.local_addr().unwrap());
        let server = thread::spawn(move || {
            for path in ["/page", "/no-response", "/partial", "/ok"] {
                let (mut socket, _) = listener.accept().unwrap();
                let headers: Vec<_> = BufReader::new(&socket)
                    .lines()
                    .map(Result::unwrap)
                    .take_while(|s| !s.is_empty())
                    .collect();
                assert!(headers[0].starts_with(&format!("GET {path} ")));
                match path {
                    "/page" => { socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nConnection: close\r\n\r\n").unwrap(); socket.write_all(html).unwrap(); }
                    "/no-response" => (), // Close without response headers or a body.
                    "/partial" => socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 8\r\n\r\nabc").unwrap(),
                    _ => socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: 4\r\n\r\nlast").unwrap(),
                }
            }
        });
        let dir = tempfile::tempdir().unwrap();
        let store = noted_core::Store::init(dir.path(), "test").unwrap();
        let opts = noted_archive::ArchiveOptions {
            max_bytes: html.len() as u64 + spare,
            allow_private: true,
            ..Default::default()
        };
        let result = noted_archive::archive_url_with(&store, &url, &opts, &HttpFetcher::new());
        if spare == 7 {
            let page = result.unwrap();
            assert_eq!(page.warnings.len(), 2);
            assert!(page.warnings[0].contains("/no-response"));
            assert!(page.warnings[1].contains("/partial"));
            let mut html = String::new();
            store
                .open_blob(&page.blob)
                .unwrap()
                .unwrap()
                .read_to_string(&mut html)
                .unwrap();
            assert!(html.contains("data:image/png;base64,bGFzdA=="));
        } else {
            assert!(
                matches!(result, Err(ArchiveError::TooLarge { limit: 3 })),
                "{result:?}"
            );
        }
        server.join().unwrap();
    }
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
        s.write_all(&[0; 1024]).unwrap();
        thread::sleep(Duration::from_millis(200));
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
