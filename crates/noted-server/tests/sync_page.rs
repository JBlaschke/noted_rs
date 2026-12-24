//! Native sync forms through the dashboard router, with an in-process upstream.

use std::io::{self, Read, Write};
use std::sync::{Arc, Mutex};
use std::thread::{self, ThreadId};

use axum::body::{Body, to_bytes};
use axum::http::{Request, header};
use axum::response::Response;
use axum::{Router, http::StatusCode};
use dom_query::Document;
use noted_core::config::LocalConfig;
use noted_core::{
    BlobMeta, DocPath, Expect, Hash, Index, Item, ItemId, Kind, Store, limits, ops, proto,
};
use noted_server::{AppState, ServeConfig, ServerConfig, auth, config::UserEntry, router};
use noted_sync::{BlobPolicy, Remote, RemoteError, clone_store, conflicts, state::save_token};
use tower::ServiceExt;

const REMOTE_URL: &str = "https://upstream.example.test/notes&todos";
const TOKEN: &str = "fake-sync-page-token";

struct Upstream {
    store: Store,
    info_threads: Mutex<Vec<ThreadId>>,
}

impl Remote for Upstream {
    fn url(&self) -> &str {
        REMOTE_URL
    }

    fn info(&self) -> Result<proto::Info, RemoteError> {
        self.info_threads
            .lock()
            .unwrap()
            .push(thread::current().id());
        let config = self.store.config().unwrap();
        Ok(proto::Info {
            // v1.1 adapter: WP-106b replaces this body.
            max_schema: noted_core::config::SCHEMA,
            protocol: proto::PROTOCOL,
            schema: config.schema,
            store_id: config.id,
            name: config.name,
            seq: self.store.head_seq(),
            version: "test".into(),
        })
    }

    fn changes(&self, since: u64, limit: usize) -> Result<proto::ChangePage, RemoteError> {
        Ok(self.store.changes_since(since, limit).unwrap())
    }

    fn get_doc(&self, path: &DocPath) -> Result<Option<(Vec<u8>, Hash)>, RemoteError> {
        Ok(self.store.read(path).unwrap())
    }

    fn put_doc(
        &self,
        path: &DocPath,
        bytes: &[u8],
        expect: Expect,
    ) -> Result<proto::Written, RemoteError> {
        let change = self.store.write(path, bytes, expect, "device").unwrap();
        Ok(proto::Written {
            seq: change.seq,
            hash: change.hash,
        })
    }

    fn delete_doc(&self, _: &DocPath, _: Expect) -> Result<proto::Written, RemoteError> {
        unreachable!("these forms only write documents")
    }

    fn has_blob(&self, hash: &Hash) -> Result<bool, RemoteError> {
        Ok(self.store.has_blob(hash))
    }

    fn get_blob(&self, hash: &Hash, out: &mut dyn Write) -> Result<bool, RemoteError> {
        let Some(mut blob) = self.store.open_blob(hash).unwrap() else {
            return Ok(false);
        };
        io::copy(&mut blob, out)?;
        Ok(true)
    }

    fn put_blob(&self, _: &Hash, _: &mut dyn Read, _: u64) -> Result<(), RemoteError> {
        unreachable!("the only blob originates on the upstream")
    }
}

fn state(store: Store, users: Vec<UserEntry>) -> AppState {
    AppState::new(&ServeConfig {
        store,
        bind: "127.0.0.1:0".into(),
        config: ServerConfig {
            users,
            ..ServerConfig::default()
        },
        allow_hosts: vec![],
        open_browser: false,
    })
    .unwrap()
}

async fn request(app: &Router, method: &str, path: &str, cookie: &str, body: &str) -> Response {
    app.clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(path)
                .header(header::HOST, "localhost")
                .header(header::ORIGIN, "http://localhost")
                .header(header::COOKIE, cookie)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from(body.to_owned()))
                .unwrap(),
        )
        .await
        .unwrap()
}

async fn page(response: Response) -> Document {
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = to_bytes(response.into_body(), limits::MAX_FORM_BYTES as usize)
        .await
        .unwrap();
    let source = std::str::from_utf8(&bytes).unwrap();
    assert!(!source.contains(TOKEN));
    Document::from(source)
}

async fn submit(app: &Router, cookie: &str, doc: &Document, form: &str, button: &str) -> Response {
    let form = doc.select(form);
    assert_eq!(form.attr("method").unwrap().as_ref(), "post");
    let action = form.attr("action").unwrap();
    let csrf = form
        .select("input[type=hidden][name=csrf]")
        .attr("value")
        .unwrap();
    let button = form.select(button);
    assert!(button.exists());
    let mut fields = url::form_urlencoded::Serializer::new(String::new());
    fields.append_pair("csrf", &csrf);
    if let Some(name) = button.attr("name") {
        fields.append_pair(&name, &button.attr("value").unwrap());
    }
    let body = fields.finish();
    request(app, "POST", &action, cookie, &body).await
}

fn note(store: &Store, title: &str) -> ItemId {
    ops::create_item(
        store,
        &Index::build(store).unwrap(),
        ops::NewItem {
            kind: Kind::Note,
            title: title.into(),
            place: Default::default(),
            tags: vec![],
            body: String::new(),
            workflow: None,
            due: None,
            ..Default::default()
        },
        "fixture",
    )
    .unwrap()
    .0
}

fn rename(store: &Store, id: &ItemId, title: &str) {
    ops::update_item(
        store,
        id,
        ops::ItemPatch {
            title: Some(title.into()),
            ..ops::ItemPatch::default()
        },
        Expect::Any,
        "fixture",
    )
    .unwrap();
}

fn title(store: &Store, path: &DocPath) -> String {
    Item::parse(&store.read(path).unwrap().unwrap().0)
        .unwrap()
        .title
}

#[tokio::test]
async fn authoritative_dashboard_has_no_sync_tab_or_routes() {
    let dir = tempfile::tempdir().unwrap();
    let app = router(state(
        Store::init(dir.path(), "authoritative").unwrap(),
        vec![],
    ));
    let tree = page(request(&app, "GET", "/items", "", "").await).await;
    assert!(!tree.select("header a[href='/sync']").exists());
    assert!(tree.select("header a[href='/workflows']").exists());
    for (method, path) in [
        ("GET", "/sync"),
        ("POST", "/sync/run"),
        ("POST", "/sync/conflicts/missing"),
    ] {
        assert_eq!(
            request(&app, method, path, "", "").await.status(),
            StatusCode::NOT_FOUND
        );
    }
}

#[tokio::test]
async fn served_clone_runs_sync_and_resolves_conflicts_with_native_forms() {
    let dir = tempfile::tempdir().unwrap();
    let upstream = Arc::new(Upstream {
        store: Store::init(&dir.path().join("upstream"), "upstream").unwrap(),
        info_threads: Mutex::default(),
    });
    let restore_id = note(&upstream.store, "Restore base");
    let drop_id = note(&upstream.store, "Drop base");
    let restore_path = DocPath::item(&restore_id);
    let drop_path = DocPath::item(&drop_id);
    let local = clone_store(upstream.as_ref(), &dir.path().join("clone"), "clone").unwrap();
    save_token(&local, Some(TOKEN)).unwrap();
    let mut config = LocalConfig::load(local.dir()).unwrap();
    config.remote.as_mut().unwrap().blobs = BlobPolicy::Lazy;
    config.save(local.dir()).unwrap();

    for id in [&restore_id, &drop_id] {
        rename(&local, id, "Local version");
        rename(&upstream.store, id, "Remote version");
    }
    let blob = b"archive bytes";
    let hash = upstream.store.put_blob(blob).unwrap();
    let meta_path = DocPath::blob_meta(&hash);
    let meta = BlobMeta {
        schema: 1,
        sha256: hash,
        size: blob.len() as u64,
        media_type: "text/plain".into(),
        file_name: None,
    };
    upstream
        .store
        .write(
            &meta_path,
            &serde_json::to_vec(&meta).unwrap(),
            Expect::Absent,
            "fixture",
        )
        .unwrap();

    let app = router(
        state(
            local.clone(),
            vec![UserEntry {
                name: "editor".into(),
                password_hash: auth::hash_password("fake-password").unwrap(),
            }],
        )
        .with_remote(upstream.clone()),
    );
    assert_eq!(
        request(&app, "GET", "/sync", "", "").await.status(),
        StatusCode::SEE_OTHER
    );
    let login = request(
        &app,
        "POST",
        "/login",
        "",
        "name=editor&password=fake-password",
    )
    .await;
    assert_eq!(login.status(), StatusCode::SEE_OTHER);
    let cookie = login.headers()[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap();
    let initial_info_calls = upstream.info_threads.lock().unwrap().len();
    let status = page(request(&app, "GET", "/sync", cookie, "").await).await;
    assert!(
        status
            .select("header a[href='/sync'][aria-current=page]")
            .exists()
    );
    assert!(status.select("dd").text().contains(REMOTE_URL));
    assert!(status.select("dd time[datetime]").exists());
    for path in [&restore_path, &drop_path] {
        assert!(status.select("main code").text().contains(path.as_str()));
    }
    assert_eq!(
        request(&app, "POST", "/sync/run", cookie, "csrf=wrong")
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        upstream.info_threads.lock().unwrap().len(),
        initial_info_calls
    );

    let before_sync = local.head_seq();
    let run_form = "form[action='/sync/run']";
    let report = page(submit(&app, cookie, &status, run_form, "button").await).await;
    {
        let threads = upstream.info_threads.lock().unwrap();
        assert!(threads.len() > initial_info_calls);
        assert!(
            threads[initial_info_calls..]
                .iter()
                .all(|id| *id != thread::current().id())
        );
    }
    assert!(report.select("h2").text().contains("Sync report"));
    assert!(report.select("dd time[datetime]").exists());
    assert!(
        report
            .select("main li")
            .text()
            .contains("Parked local version")
    );
    assert!(report.select("main li").text().contains("Pulled:"));
    assert!(report.select("h2").text().contains("Parked conflicts (2)"));
    assert!(local.read(&meta_path).unwrap().is_some());
    assert!(!local.has_blob(&hash));
    let changes = local
        .changes_since(before_sync, limits::MAX_CHANGE_PAGE)
        .unwrap();
    assert!(
        changes
            .changes
            .iter()
            .any(|change| change.path == restore_path && change.actor == "editor")
    );

    let before_actions = upstream.store.head_seq();
    let before_restore = local.head_seq();
    let conflict_form = |path: &DocPath| {
        let parked = conflicts(&local)
            .unwrap()
            .into_iter()
            .find(|entry| &entry.path == path)
            .unwrap();
        format!("form[action='/sync/conflicts/{}']", parked.id)
    };
    let restore = submit(
        &app,
        cookie,
        &report,
        &conflict_form(&restore_path),
        "button[value=restore]",
    )
    .await;
    assert_eq!(restore.status(), StatusCode::SEE_OTHER);
    assert_eq!(restore.headers()[header::LOCATION], "/sync");
    let updated = page(request(&app, "GET", "/sync", cookie, "").await).await;
    assert!(updated.select("h2").text().contains("Parked conflicts (1)"));
    assert_eq!(title(&local, &restore_path), "Local version");
    let changes = local
        .changes_since(before_restore, limits::MAX_CHANGE_PAGE)
        .unwrap();
    assert!(
        changes
            .changes
            .iter()
            .any(|change| change.path == restore_path && change.actor == "editor")
    );

    assert!(
        updated
            .select("details:not([open]) button.danger[value=drop]")
            .exists()
    );
    let drop_form = conflict_form(&drop_path);
    let drop = submit(&app, cookie, &updated, &drop_form, "button[value=drop]").await;
    assert_eq!(drop.status(), StatusCode::SEE_OTHER);
    assert_eq!(drop.headers()[header::LOCATION], "/sync");
    assert_eq!(
        submit(&app, cookie, &updated, &drop_form, "button[value=drop]")
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    assert!(conflicts(&local).unwrap().is_empty());
    assert_eq!(title(&local, &drop_path), "Remote version");
    assert_eq!(upstream.store.head_seq(), before_actions);
    assert_eq!(title(&upstream.store, &restore_path), "Remote version");

    config.remote.as_mut().unwrap().blobs = BlobPolicy::Eager;
    config.save(local.dir()).unwrap();
    let done = page(submit(&app, cookie, &updated, run_form, "button").await).await;
    assert!(
        done.select("main li")
            .text()
            .contains(&format!("Pushed: {restore_path}"))
    );
    assert!(done.select("h2").text().contains("Pending paths (0)"));
    assert_eq!(title(&upstream.store, &restore_path), "Local version");
    assert!(local.has_blob(&hash));
}
