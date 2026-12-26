use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;

use noted_core::{DocPath, Expect, Hash, Store, limits, proto};
use noted_sync::{BlobPolicy, HttpRemote, Remote, RemoteError, SyncError, SyncOptions, sync};

const TOKEN: &str = "fake-transport-test-token";

#[test]
fn credentials_follow_the_configured_endpoint_only_after_login() {
    use noted_core::config::{LocalConfig, RemoteConfig};
    use noted_sync::{
        open_remote,
        state::{load_token, save_token},
    };
    let dir = tempfile::tempdir().unwrap();
    let store = Store::init(dir.path(), "test").unwrap();
    let configure = |url: &str| {
        let mut cfg = LocalConfig::new("device");
        cfg.remote = Some(RemoteConfig {
            url: url.into(),
            auto_sync: false,
            interval: limits::AUTO_SYNC_INTERVAL,
            blobs: BlobPolicy::Lazy,
        });
        cfg.save(store.dir()).unwrap();
    };
    assert!(matches!(
        save_token(&store, Some(TOKEN)),
        Err(SyncError::NoRemote)
    ));
    let (_, first) = response(401, "", b"", |r| {
        configure(&format!("{}/", r.url()));
        save_token(&store, Some(TOKEN)).unwrap();
        configure(r.url());
        open_remote(&store).unwrap().info()
    });
    assert!(first.contains(TOKEN));
    let (_, rotated) = response(401, "", b"", |r| {
        configure(&format!("{}/new", r.url()));
        assert_eq!(load_token(&store).unwrap(), None);
        open_remote(&store).unwrap().info()
    });
    assert!(!rotated.to_ascii_lowercase().contains("authorization:"));
    std::fs::write(
        store.state_dir().join("credentials.toml"),
        format!("token = \"{TOKEN}\"\n"),
    )
    .unwrap();
    let (_, legacy) = response(401, "", b"", |r| {
        configure(r.url());
        open_remote(&store).unwrap().info()
    });
    assert!(!legacy.to_ascii_lowercase().contains("authorization:"));
    let (_, login) = response(401, "", b"", |r| {
        configure(r.url());
        save_token(&store, Some("fake-rotated-token")).unwrap();
        open_remote(&store).unwrap().info()
    });
    assert!(login.contains("fake-rotated-token"));
    LocalConfig::new("device").save(store.dir()).unwrap();
    assert_eq!(load_token(&store).unwrap(), None);
    save_token(&store, None).unwrap();
}

// A single controlled wire response, including cases the real server will never emit.
fn response<T>(
    status: u16,
    headers: &str,
    body: &[u8],
    request: impl FnOnce(&HttpRemote) -> T,
) -> (T, String) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    std::thread::scope(|scope| {
        let server=scope.spawn(|| {
            let (mut socket,_)=listener.accept().unwrap();
            let mut reader=BufReader::new(&socket);
            let mut request=String::new();
            while !request.ends_with("\r\n\r\n") {assert!(reader.read_line(&mut request).unwrap()>0);}
            let n=request.lines().filter_map(|l|l.split_once(':')).find(|(k,_)|k.eq_ignore_ascii_case("content-length")).map_or(0,|(_,v)|v.trim().parse().unwrap());
            reader.read_exact(&mut vec![0;n]).unwrap();
            write!(socket,"HTTP/1.1 {status} test\r\nConnection: close\r\n{headers}Content-Length: {}\r\n\r\n",body.len()).unwrap();
            // A bounded reader is allowed to close the connection early.
            let _=socket.write_all(body);
            request
        });
        let answer = request(&HttpRemote::new(&url, Some(TOKEN)).unwrap());
        (answer, server.join().unwrap())
    })
}

#[test]
fn enforces_both_requested_and_protocol_change_counts() {
    let entry = serde_json::json!({"seq":1,"path":"noted.toml","hash":null,"actor":"test","at":"2026-01-01T00:00:00Z"});
    for (limit, entries) in [(1, 2), (usize::MAX, limits::MAX_CHANGE_PAGE + 1)] {
        let page = serde_json::json!({"changes": vec![entry.clone();entries],"seq":1,"more":false});
        let (result, _) = response(200, "", &serde_json::to_vec(&page).unwrap(), |r| {
            r.changes(0, limit)
        });
        assert!(matches!(result, Err(RemoteError::Protocol(_))));
    }
}

#[test]
fn blob_head_only_repairs_an_absent_or_confirmed_invalid_blob() {
    let h = Hash::of(b"verified");
    let (result, _) = response(401, "", b"", |r| r.has_blob(&h));
    assert!(matches!(result, Err(RemoteError::Unauthorized)));
    let (result, _) = response(500, "", b"", |r| r.has_blob(&h));
    assert!(matches!(
        result,
        Err(RemoteError::Rejected { status: 500, .. })
    ));
}

#[test]
fn conditional_headers_and_three_forms_of_stale_response() {
    let p = DocPath::config();
    let h = Hash::of(b"stored");
    for current in [None, Some(None), Some(Some(h))] {
        let body = proto::ErrorBody {
            error: proto::ErrorDetail {
                code: "stale".into(),
                message: "changed".into(),
            },
            current,
        };
        let (r, req) = response(412, "", &serde_json::to_vec(&body).unwrap(), |r| {
            r.put_doc(&p, b"draft", Expect::Absent)
        });
        assert!(req.to_ascii_lowercase().contains("if-none-match: *\r\n"));
        assert!(req.contains(TOKEN));
        match (r.unwrap_err(), current) {
            (RemoteError::Protocol(_), None) => (),
            (RemoteError::Stale { path, current }, Some(expected)) => {
                assert_eq!(path, p);
                assert_eq!(current, expected);
            }
            (other, _) => panic!("unexpected error: {other}"),
        }
    }
    let (r, req) = response(200, "", br#"{"seq":1}"#, |r| {
        r.delete_doc(&p, Expect::Hash(h))
    });
    assert_eq!(r.unwrap().hash, None);
    assert!(
        req.to_ascii_lowercase()
            .contains(&format!("if-match: \"{h}\"\r\n"))
    );
    let r = HttpRemote::new("http://127.0.0.1:0", None).unwrap();
    assert!(matches!(
        r.put_doc(&p, b"", Expect::Any),
        Err(RemoteError::Protocol(_))
    ));
    assert!(matches!(
        r.delete_doc(&p, Expect::Absent),
        Err(RemoteError::Protocol(_))
    ));
}

#[test]
fn checks_doc_etags_size_and_streamed_blob_hash() {
    let p = DocPath::config();
    let h = Hash::of(b"expected");
    let etag = format!("ETag: \"{h}\"\r\n");
    for (headers, b) in [("", b"expected".as_slice()), (etag.as_str(), b"incorrect")] {
        let (r, _) = response(200, headers, b, |r| r.get_doc(&p));
        assert!(matches!(r, Err(RemoteError::Protocol(_))));
    }
    let (r, _) = response(
        200,
        &etag,
        &vec![0; limits::MAX_DOC_BYTES as usize + 1],
        |r| r.get_doc(&p),
    );
    assert!(r.unwrap_err().to_string().contains("size limit"));
    let dir = tempfile::tempdir().unwrap();
    let store = Store::init(dir.path(), "lazy").unwrap();
    let (r, _) = response(200, "", b"incorrect", |r| {
        noted_sync::fetch_blob(&store, r, &h)
    });
    assert!(matches!(
        r,
        Err(SyncError::Remote(RemoteError::Protocol(_)))
    ));
    assert!(!store.has_blob(&h));
    assert!(!store.has_blob(&Hash::of(b"incorrect")));
    assert!(!store.state_dir().join("sync").exists());
    let (r, _) = response(401, "", b"", |r| r.info());
    assert!(matches!(r, Err(RemoteError::Unauthorized)));
    let encoded = TOKEN.replace('-', "%2D");
    let body = format!(r#"{{"error":{{"code":"{TOKEN}","message":"an echoed {encoded}"}}}}"#);
    let (r, _) = response(422, "", body.as_bytes(), |r| r.info());
    let err = r.unwrap_err();
    assert!(!format!("{err} {err:?}").contains(TOKEN));
    assert!(!format!("{err} {err:?}").contains(&encoded));
    let (r, _) = response(
        307,
        "Location: http://127.0.0.1:0/elsewhere\r\n",
        b"",
        |r| r.info(),
    );
    assert!(matches!(r, Err(RemoteError::Rejected { status: 307, .. })));
    assert!(HttpRemote::new("http://user:fake-secret@127.0.0.1", None).is_err());
}

#[test]
fn bearer_endpoints_require_protected_transport() {
    for url in [
        "https://fixture.test",
        "http://127.0.0.2",
        "http://[::1]",
        "http://localhost:7890",
    ] {
        assert!(HttpRemote::new(url, Some(TOKEN)).is_ok());
    }
    for url in [
        "http://fixture.test",
        "http://192.0.2.2",
        "http://localhost.fixture.test",
    ] {
        assert!(matches!(
            HttpRemote::new(url, Some(TOKEN)),
            Err(RemoteError::Protocol(_))
        ));
        assert!(HttpRemote::new(url, None).is_ok());
    }
}

#[test]
fn unsupported_info_stops_before_creating_local_sync_state() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::init(dir.path(), "client").unwrap();
    // The second case is a newer server: its store has schema 4, above what this client reads.
    for (protocol, schema, what) in [(2, 1, "protocol"), (1, 4, "schema")] {
        let info = proto::Info {
            // v1.1 adapter: WP-106b replaces this body.
            max_schema: schema.max(noted_core::config::SCHEMA),
            protocol,
            schema,
            store_id: store.config().unwrap().id,
            seq: 0,
            name: "test".into(),
            version: "test".into(),
        };
        let opts = SyncOptions {
            dry_run: false,
            blobs: BlobPolicy::Eager,
            actor: "test".into(),
        };
        let head = store.head_seq();
        let (r, _) = response(200, "", &serde_json::to_vec(&info).unwrap(), |r| {
            sync(&store, r, &opts)
        });
        assert!(matches!(r,Err(SyncError::Unsupported{what:field,..}) if field==what));
        assert_eq!(store.head_seq(), head);
        assert!(!store.state_dir().join("sync").exists());
    }
}
