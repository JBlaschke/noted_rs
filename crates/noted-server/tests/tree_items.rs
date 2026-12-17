//! Browser form round trips through guard, session, router and core ops.
#[path = "../../../tests/archive_history.rs"]
mod archive_history;
use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, header},
    response::Response,
};
use dom_query::Document;
use noted_core::{ItemId, Store, limits, ops};
use noted_server::{AppState, ServeConfig, ServerConfig, router};
use std::{collections::BTreeMap, fs, path::Path};
use tower::ServiceExt;

fn copy(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for e in fs::read_dir(src).unwrap() {
        let e = e.unwrap();
        let target = dst.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy(&e.path(), &target)
        } else {
            fs::copy(e.path(), target).unwrap();
        }
    }
}
struct Browser {
    _dir: tempfile::TempDir,
    store: Store,
    app: Router,
    cookie: String,
}
async fn document(r: Response) -> Document {
    let bytes = to_bytes(r.into_body(), limits::MAX_FORM_BYTES as usize)
        .await
        .unwrap();
    let doc = Document::from(std::str::from_utf8(&bytes).unwrap());
    assert!(!doc.select("[style], style, script:not([src])").exists());
    doc
}
impl Browser {
    async fn new(fixture: &str, auth: bool) -> Self {
        Self::configured(fixture, auth, |cfg| AppState::new(&cfg).unwrap()).await
    }
    async fn configured(
        fixture: &str,
        auth: bool,
        configure: impl FnOnce(ServeConfig) -> AppState,
    ) -> Self {
        let dir = tempfile::tempdir().unwrap();
        copy(
            &Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../tests/fixtures")
                .join(fixture),
            dir.path(),
        );
        let store = Store::open(dir.path()).unwrap();
        let mut config = ServerConfig::default();
        if auth {
            config.users.push(noted_server::config::UserEntry {
                name: "editor".into(),
                password_hash: noted_server::auth::hash_password("fake-password").unwrap(),
            });
        }
        let app = router(configure(ServeConfig {
            config,
            store: store.clone(),
            bind: "127.0.0.1:0".into(),
            open_browser: false,
            allow_hosts: vec![],
        }));
        let mut b = Self {
            _dir: dir,
            store,
            app,
            cookie: String::new(),
        };
        let response = if auth {
            b.request("POST", "/login", "name=editor&password=fake-password", 303)
                .await
        } else {
            b.request("GET", "/tree", "", 200).await
        };
        b.cookie = response.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .into();
        b
    }
    async fn request(&self, method: &str, path: &str, body: &str, status: u16) -> Response {
        let req = Request::builder()
            .method(method)
            .uri(path)
            .header("host", "localhost")
            .header("origin", "http://localhost")
            .header("cookie", &self.cookie)
            .header("content-type", "application/x-www-form-urlencoded")
            .body(Body::from(body.to_owned()))
            .unwrap();
        let r = self.app.clone().oneshot(req).await.unwrap();
        assert_eq!(r.status(), status, "{method} {path}");
        r
    }
    async fn get(&self, path: &str) -> Document {
        document(self.request("GET", path, "", 200).await).await
    }
    async fn submit(&self, f: &Form, status: u16) -> Response {
        let body = url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs(&f.values)
            .finish();
        self.request("POST", &f.action, &body, status).await
    }
    async fn create(&self, title: &str, parent: &str) -> String {
        let mut form = Form::read(
            &self.get(&format!("/items/new?parent={parent}")).await,
            ".item-editor button",
        );
        form.set("title", title);
        self.submit(&form, 303).await.headers()[header::LOCATION]
            .to_str()
            .unwrap()
            .to_owned()
    }
}
#[derive(Clone)]
struct Form {
    action: String,
    values: BTreeMap<String, String>,
}
impl Form {
    fn read(doc: &Document, button: &str) -> Self {
        let form = doc
            .select("form")
            .iter()
            .find(|f| f.select(button).exists())
            .expect("rendered form");
        let mut values = BTreeMap::new();
        for field in form
            .select("input[name],select[name],textarea[name]")
            .iter()
        {
            let value = if field.is("select") {
                field
                    .select("option[selected]")
                    .attr("value")
                    .unwrap()
                    .to_string()
            } else if field.is("textarea") {
                field.text().to_string().replace('\n', "\r\n")
            } else {
                field.attr("value").unwrap_or_default().to_string()
            };
            values.insert(field.attr("name").unwrap().into(), value);
        }
        let btn = form.select(button);
        if let Some(key) = btn.attr("name") {
            values.insert(key.into(), btn.attr("value").unwrap().into());
        }
        Self {
            action: form.attr("action").unwrap().into(),
            values,
        }
    }
    fn set(&mut self, key: &str, value: &str) {
        *self.values.get_mut(key).expect("rendered control") = value.into();
    }
}
#[tokio::test]
async fn resource_forms_recover_from_refusal_and_edit_during_download() {
    use noted_archive::{ArchiveError, Fetch, FetchRequest, FetchResponse};
    use std::sync::{Arc, Mutex};
    const URL: &str = "https://fixture.invalid/page";
    const HOST_BUDGET: u64 = 128;
    const ARGV: &str = r#"["host-approved-test-command"]"#;
    // Exercise the public-only dashboard even when the host approved a command.
    if std::env::var("NOTED_ARCHIVE_COMMAND").as_deref() != Ok(ARGV) {
        assert!(
            std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "resource_forms_recover_from_refusal_and_edit_during_download"
                ])
                .env("NOTED_ARCHIVE_COMMAND", ARGV)
                .status()
                .unwrap()
                .success()
        );
        return;
    }
    #[derive(Default)]
    struct Canned {
        edit: Mutex<Option<(Store, ItemId)>>,
        delete: Mutex<Option<(Store, ItemId)>>,
        fail: std::sync::atomic::AtomicBool,
    }
    impl Fetch for Canned {
        fn resolve(&self, _: &str) -> Result<Vec<std::net::IpAddr>, ArchiveError> {
            Ok(vec!["1.1.1.1".parse().unwrap()])
        }
        fn get(&self, r: &FetchRequest) -> Result<FetchResponse, ArchiveError> {
            assert_eq!(r.url.as_str(), URL);
            assert_eq!(r.max_bytes, HOST_BUDGET);
            if self.fail.swap(false, std::sync::atomic::Ordering::SeqCst) {
                return Err(ArchiveError::Timeout(r.timeout));
            }
            if let Some((store, id)) = self.edit.lock().unwrap().take() {
                let (_, hash) = ops::load_item(&store, &id).unwrap();
                ops::add_resource(
                    &store,
                    &id,
                    ops::NewResource {
                        url: "https://other.invalid/".into(),
                        ..Default::default()
                    },
                    noted_core::Expect::Hash(hash),
                    "other",
                )
                .unwrap();
            }
            if let Some((store, id)) = self.delete.lock().unwrap().take() {
                ops::delete_item(
                    &store,
                    &noted_core::Index::build(&store).unwrap(),
                    &id,
                    ops::DeleteMode::Subtree,
                    "other",
                )
                .unwrap();
            }
            Ok(FetchResponse {
                status: 200,
                location: None,
                content_type: Some("text/plain".into()),
                body: b"offline bytes".to_vec(),
            })
        }
    }
    let fetch = Arc::new(Canned::default());
    let b = Browser::configured("store-basic", true, |mut cfg| {
        cfg.config.archive.max_bytes = Some(HOST_BUDGET);
        AppState::new(&cfg).unwrap().with_fetcher(fetch.clone())
    })
    .await;
    assert!(b.store.config().unwrap().archive.max_bytes > HOST_BUDGET);
    let config = noted_core::DocPath::config();
    let (bytes, hash) = b.store.read(&config).unwrap().unwrap();
    let approved = String::from_utf8(bytes)
        .unwrap()
        .replace("command = []", &format!("command = {ARGV}"));
    b.store
        .write(
            &config,
            approved.as_bytes(),
            noted_core::Expect::Hash(hash),
            "fixture",
        )
        .unwrap();
    let path = b.create("Archive", "").await;
    let id = path.trim_start_matches("/items/").parse().unwrap();
    let mut add = Form::read(&b.get(&path).await, "form[action$='/resources'] button");
    let mut invalid = add.clone();
    invalid.set("url", "invalid URL");
    let rejected = document(b.submit(&invalid, 422).await).await;
    assert_eq!(
        Form::read(&rejected, "form[action$='/resources'] button").values["url"],
        "invalid URL"
    );
    invalid.values.remove("csrf");
    b.submit(&invalid, 403).await;
    add.set("url", URL);
    fetch.fail.store(true, std::sync::atomic::Ordering::SeqCst);
    let failed = document(b.submit(&add, 422).await).await;
    assert!(failed.select("[role=alert]").text().contains("link added"));
    let conflict = document(b.submit(&add, 409).await).await;
    let retry = Form::read(&conflict, "form[action$='/resources'] button");
    assert_eq!(retry.values["url"], URL);
    assert_ne!(retry.values["hash"], add.values["hash"]);
    let archive = Form::read(&failed, ".resources button");
    *fetch.edit.lock().unwrap() = Some((b.store.clone(), id));
    let stale = document(b.submit(&archive, 409).await).await;
    let item = ops::load_item(&b.store, &id).unwrap().0;
    assert_eq!(item.resources.len(), 2);
    assert!(item.resources[0].archive.is_none());
    let mut archive = Form::read(&stale, ".resources button");
    b.submit(&archive, 303).await;
    let before = ops::load_item(&b.store, &id).unwrap();
    let first = &before.0.resources[0];
    let count = archive_history::backdate_archive(&b.store, &id, &first.id);
    let doc = b.get(&path).await;
    // The page no longer offers a second archive. Replay the original action
    // with the current precondition to verify the route still supports it.
    assert!(
        !doc.select(&format!("form[action='{}']", archive.action))
            .exists()
    );
    archive.set(
        "hash",
        &Form::read(&doc, "form[action$='/resources'] button").values["hash"],
    );
    b.submit(&archive, 303).await;
    assert_eq!(
        ops::load_item(&b.store, &id).unwrap().0.resources[0].archive,
        first.archive
    );
    assert_eq!(
        archive_history::archive_events(&b.store, &id, &first.id),
        count + 1
    );
    assert!(doc.select(&format!(".resources a[href='{URL}']")).exists());
    let blob = doc
        .select(".resources a[href^='/blobs/']")
        .attr("href")
        .unwrap();
    let bytes = to_bytes(b.request("GET", &blob, "", 200).await.into_body(), 100)
        .await
        .unwrap();
    assert_eq!(&bytes[..], b"offline bytes");
    assert_eq!(
        archive_history::archive_events(&b.store, &id, &first.id),
        count + 1
    );

    let fresh = b.get(&path).await;
    let mut add = Form::read(&fresh, "form[action$='/resources'] button");
    add.set("url", URL);
    add.set("title", "Draft title");
    *fetch.delete.lock().unwrap() = Some((b.store.clone(), id));
    let gone = document(b.submit(&add, 409).await).await;
    assert!(
        gone.select("[role=alert]")
            .text()
            .contains("Link added before deletion")
    );
    assert_eq!(
        gone.select("fieldset input[name=url]")
            .attr("value")
            .unwrap()
            .as_ref(),
        URL
    );
    assert_eq!(
        gone.select("fieldset input[name=title]")
            .attr("value")
            .unwrap()
            .as_ref(),
        "Draft title"
    );
    assert!(
        gone.select("fieldset input[name=archive][checked]")
            .exists()
    );
    assert!(!gone.select("form[action$='/resources']").exists());

    let seq = b.store.head_seq();
    let gone = document(b.submit(&archive, 409).await).await;
    assert!(gone.select("p").text().contains(&first.id));
    add.values.remove("archive");
    let gone = document(b.submit(&add, 409).await).await;
    assert!(!gone.select("[role=alert]").text().contains("Link added"));
    assert!(
        gone.select("fieldset input[name=archive]:not([checked])")
            .exists()
    );
    add.values.remove("hash");
    b.submit(&add, 404).await;
    b.request("GET", &path, "", 404).await;
    assert_eq!(b.store.head_seq(), seq);
}

#[tokio::test]
async fn authenticated_editor_round_trip_and_stage_tick() {
    let b = Browser::new("store-basic", true).await;
    let mut new = Form::read(&b.get("/items/new?kind=todo").await, ".item-editor button");
    let long = "界".repeat(201);
    new.set("title", &long);
    let invalid = document(b.submit(&new, 422).await).await;
    let mut new = Form::read(&invalid, ".item-editor button");
    assert_eq!(new.values["title"], long);
    new.set("title", "Chapter");
    new.set("body", "\r\n**body**\r\nline two\r\n");
    let response = b.submit(&new, 303).await;
    let path = response.headers()[header::LOCATION].to_str().unwrap();
    let id: ItemId = path.strip_prefix("/items/").unwrap().parse().unwrap();
    let item = b.get(path).await;
    assert_eq!(item.select(".markdown strong").text().as_ref(), "body");
    let tick = Form::read(&item, ".stage-row button[value=done]");
    b.submit(&tick, 303).await;
    assert!(
        b.get(path)
            .await
            .select(".stage-row option[value=done][selected]")
            .exists()
    );
    let mut edit = Form::read(&b.get(&format!("{path}/edit")).await, ".item-editor button");
    let mut stale = edit.clone();
    let body = ops::load_item(&b.store, &id).unwrap().0.body;
    edit.set("title", "current title");
    edit.set("tags", "onboarding");
    b.submit(&edit, 303).await;
    assert_eq!(ops::load_item(&b.store, &id).unwrap().0.body, body);
    stale.set("body", "submitted body");
    let conflict = document(b.submit(&stale, 409).await).await;
    assert!(conflict.select("section").text().contains("current title"));
    let values = conflict.select("section.card dl.values");
    assert!(
        values
            .select("dt + dd")
            .iter()
            .zip(values.select("dt").iter())
            .any(|(value, label)| label.text().as_ref() == "Tags"
                && value.text().as_ref() == "onboarding")
    );
    assert!(
        !conflict
            .select("main")
            .text()
            .contains(&stale.values["hash"])
    );
    let retry = Form::read(&conflict, ".item-editor button");
    assert!(
        !conflict
            .select("main")
            .text()
            .contains(&retry.values["hash"])
    );
    assert_eq!(retry.values["body"], "submitted body");
    assert_ne!(retry.values["hash"], stale.values["hash"]);
    b.submit(&retry, 303).await;
}
#[tokio::test]
async fn native_metadata_form_keeps_body_bytes_and_accepts_literal_replacement() {
    let b = Browser::new("store-basic", false).await;
    let path = b.create("Byte check", "").await;
    let id = path.trim_start_matches("/items/").parse().unwrap();
    let body = "\nleft\0right\rnext\r\nlast\\0�";
    ops::update_item(
        &b.store,
        &id,
        ops::ItemPatch {
            body: Some(body.into()),
            ..Default::default()
        },
        noted_core::Expect::Any,
        "test",
    )
    .unwrap();
    let editor = format!("{path}/edit");
    let mut form = Form::read(&b.get(&editor).await, ".item-editor button");
    form.set("title", "Only the title");
    b.submit(&form, 303).await;
    assert_eq!(ops::load_item(&b.store, &id).unwrap().0.body, body);
    let stale = document(b.submit(&form, 409).await).await;
    let current = stale.select("section.card:has(dl.values)");
    assert!(current.exists());
    assert!(
        !current
            .select("dt")
            .iter()
            .any(|label| label.text().as_ref() == "Tags")
    );
    assert!(!current.select(":empty").exists());
    assert_eq!(
        stale.select("section pre").text().as_ref(),
        "\nleft\\0right\nnext\nlast\\\\0�"
    );
    let retry = Form::read(&stale, ".item-editor button");
    assert_eq!(retry.values["body"], form.values["body"]);
    assert_eq!(retry.values["escaped_body"], "true");
    assert!(!stale.select("main").text().contains(&form.values["hash"]));
    assert_ne!(retry.values["hash"], form.values["hash"]);
    let mut form = Form::read(&b.get(&editor).await, ".item-editor button");
    let edited = form.values["body"].replacen(r"\0", "�", 1);
    form.set("body", &edited);
    b.submit(&form, 303).await;
    assert_eq!(
        ops::load_item(&b.store, &id).unwrap().0.body,
        "\nleft�right\nnext\nlast\\0�"
    );
}

#[tokio::test]
async fn tree_actions_respect_original_confirmations_and_neighbours() {
    let b = Browser::new("store-basic", false).await;
    let root = b.create("Parent", "").await;
    let parent = root.strip_prefix("/items/").unwrap();
    let child = b.create("First", parent).await;
    let kid = child.strip_prefix("/items/").unwrap();
    let original = b.get(&root).await;
    let subtree = Form::read(&original, "button[value=subtree]");
    let reparent = Form::read(&original, "button[value=reparent]");
    let mut edit = Form::read(
        &b.get(&format!("{child}/edit")).await,
        ".item-editor button",
    );
    edit.set("title", "Edited child");
    b.submit(&edit, 303).await;
    for f in [&subtree, &reparent] {
        let conflict = document(b.submit(f, 409).await).await;
        assert!(conflict.select(".children").text().contains("Edited child"));
        assert!(
            conflict
                .select("button.danger")
                .text()
                .contains("Apply to current version")
        );
    }
    let fresh = b.get(&root).await;
    let old = Form::read(&fresh, "button[value=subtree]");
    let other = b.create("Second", parent).await;
    b.submit(&old, 409).await;
    let tree = b.get(&format!("/tree/{parent}")).await;
    assert_eq!(tree.select(".tree-browser a.tree-title").length(), 3);
    let mut cycle = Form::read(&original, "button[value=to]");
    assert!(!original.select(&format!("select[name=parent] option[value='{parent}'], select[name=parent] option[value='{kid}']")).exists());
    assert!(original.select("select[name=parent]").text().contains("— "));
    cycle.set("parent", parent);
    let rejected = document(b.submit(&cycle, 422).await).await;
    assert_eq!(
        Form::read(&rejected, "button[value=to]").values["parent"],
        parent
    );
    cycle.set("parent", kid);
    b.submit(&cycle, 422).await;
    let down = Form::read(&b.get(&child).await, ".item-actions button[value=down]");
    b.submit(&down, 303).await;
    let up = Form::read(&b.get(&child).await, ".item-actions button[value=up]");
    b.submit(&up, 303).await;
    let stale = Form::read(&b.get(&child).await, ".item-actions button[value=down]");
    let mut to = Form::read(&b.get(&other).await, "button[value=to]");
    to.set("parent", "");
    b.submit(&to, 303).await;
    b.submit(&stale, 409).await;
    let del = Form::read(&b.get(&root).await, "button[value=reparent]");
    b.submit(&del, 303).await;
    b.submit(&del, 404).await;
    assert!(
        ops::load_item(&b.store, &kid.parse().unwrap())
            .unwrap()
            .0
            .parent
            .is_none()
    );
    let subtree = Form::read(&b.get(&child).await, "button[value=subtree]");
    b.submit(&subtree, 303).await;
    b.request("GET", &child, "", 404).await;
}
#[tokio::test]
async fn deleted_move_shows_destination_without_writing() {
    let b = Browser::new("store-basic", false).await;
    let destination = b.create("Destination", "").await;
    let parent = destination.trim_start_matches("/items/");
    let item = b.get(&b.create("Move this", "").await).await;
    let mut draft = Form::read(&item, "button[value=to]");
    draft.set("parent", parent);
    b.submit(&Form::read(&item, "button[value=subtree]"), 303)
        .await;
    let docs = b.store.list().unwrap();
    let seq = b.store.head_seq();
    let conflict = document(b.submit(&draft, 409).await).await;
    assert!(
        conflict
            .select("[role=alert]")
            .text()
            .contains("no longer exists")
    );
    assert!(
        !conflict
            .select("main")
            .text()
            .contains(&draft.values["hash"])
    );
    let destination = conflict.select("select[name=parent] option[selected]");
    assert_eq!(
        conflict
            .select("main input[type=hidden][name=hash]")
            .attr("value")
            .as_deref(),
        Some(draft.values["hash"].as_str())
    );
    assert_eq!(destination.attr("value").unwrap().as_ref(), parent);
    assert!(destination.text().contains("Destination"));
    assert!(!conflict.select("main form").exists());
    assert_eq!(b.store.list().unwrap(), docs);
    assert_eq!(b.store.head_seq(), seq);
}

#[tokio::test]
async fn damaged_tree_shows_lost_items_children_and_backlinks() {
    let b = Browser::new("store-damaged", false).await;
    let tree = b.get("/tree").await;
    assert!(
        tree.select(".tree-actions a[href='/items/new?kind=note']")
            .exists()
    );
    assert!(
        tree.select(".tree-actions a[href='/items/new?kind=todo']")
            .exists()
    );
    assert!(!tree.select(".tree-row").text().contains("Add child"));
    let nav = tree.select(".tree-browser");
    for text in [
        "Lost and found",
        "Child of the orphan",
        "Unreadable items",
        "Its own parent",
    ] {
        assert!(nav.text().contains(text));
    }
    let cycle = nav
        .select("a")
        .iter()
        .find(|a| a.text().as_ref() == "Cycle, first half")
        .unwrap();
    let page = b.get(&cycle.attr("href").unwrap()).await;
    assert!(
        page.select(".backlinks a")
            .text()
            .contains("Cycle, second half")
    );
    assert!(
        page.select(".children a")
            .text()
            .contains("Below the cycle")
    );
}

#[tokio::test]
async fn fixture_item_links_resources_and_progress() {
    let b = Browser::new("store-basic", false).await;
    let tree = b.get("/tree").await;
    assert!(
        tree.select(".tree-browser .progress")
            .text()
            .contains("8/15")
    );
    let link = tree
        .select(".tree-browser a")
        .iter()
        .find(|a| a.text().contains("Lovelace"))
        .unwrap();
    let page = b.get(&link.attr("href").unwrap()).await;
    for (selector, label) in [
        (".subtree-progress", "This subtree:"),
        (".todo-stages .progress-label", "This todo:"),
    ] {
        let scope = page.select(selector);
        assert!(scope.is("label") && scope.text().contains(label));
        assert!(scope.select("progress").exists());
    }
    assert!(
        page.select(".attributes button.btn.secondary[value=cancel]")
            .exists()
    );
    assert!(!page.select("[data-stages] button[value=cancel]").exists());
    assert!(
        page.select(".item-heading nav + h1 + .item-toolbar .badge")
            .exists()
    );
    assert!(
        page.select(".resources button.btn.secondary.small")
            .text()
            .contains("Archive")
    );
    let archive = "/blobs/4c3a0d1273d48bc09510b822cd326ac1a29604d65beb72f5d29b1b8727f62a78";
    let card = page.select("#resource-r8c1dn");
    assert!(
        card.select("a[href='https://slurm.schedmd.com/sacctmgr.html']")
            .exists()
    );
    assert!(card.select("a[href$='/resources/r8c1dn/note']").exists());
    for text in [
        "slurm.schedmd.com",
        "Archived copy",
        "424 bytes",
        "text/html",
    ] {
        assert!(card.text().contains(text));
    }
    assert!(
        card.select("time[datetime='2026-12-14T09:50:00Z']")
            .exists()
    );
    let plain = page.select("#resource-j2v6ys");
    assert!(
        plain
            .select(".markdown p")
            .text()
            .contains("internal checklist")
    );
    assert!(plain.text().contains("Not archived"));
    let blob = b.request("GET", archive, "", 200).await;
    let bytes = to_bytes(blob.into_body(), limits::MAX_BLOB_BYTES as usize)
        .await
        .unwrap();
    assert_eq!(
        noted_core::Hash::of(&bytes).to_string(),
        archive.trim_start_matches("/blobs/")
    );
    for section in [".resources", ".markdown"] {
        assert!(
            page.select(&format!("{section} a[href='{archive}']"))
                .exists()
        );
    }
    assert!(page.select(".markdown a[href^='/items/']").exists());
    assert!(page.select(".resources a[href^='https://']").exists());
    assert!(
        page.select("nav[aria-label=Breadcrumb]")
            .text()
            .contains("Onboarding")
    );
    let hash = archive.trim_start_matches("/blobs/").parse().unwrap();
    let meta = noted_core::DocPath::blob_meta(&hash);
    fs::write(b.store.dir().join(meta.as_str()), b"invalid description").unwrap();
    b.store.reconcile().unwrap();
    let before = (b.store.list().unwrap(), b.store.head_seq());
    let damaged = b.get(&link.attr("href").unwrap()).await;
    assert!(
        damaged
            .select("#resource-r8c1dn")
            .text()
            .contains("archive description unavailable")
    );
    assert!(damaged.select("#resource-r8c1dn a[href$='/note']").exists());
    assert_eq!((b.store.list().unwrap(), b.store.head_seq()), before);
}

#[tokio::test]
async fn main_sections_sidebar_forms_and_editor_assets() {
    let b = Browser::new("store-v12", false).await;
    let id = "01M8RQKSEG0000000000000002";
    let path = format!("/items/{id}");
    let item = b.get(&path).await;
    let main = item.select(".item-main");
    let sections = [
        "data-item-body",
        "data-stages",
        "data-child-items",
        "data-linked-items",
        "data-resource-list",
        "data-activity-list",
    ];
    let mut positions = Vec::new();
    for hook in sections {
        let selector = format!("[{hook}]");
        assert_eq!(main.select(&selector).length(), 1);
        assert!(!item.select("aside").select(&selector).exists());
        positions.push(main.html().find(hook).unwrap());
    }
    assert!(positions.is_sorted());
    assert!(item.select("#child-items[data-child-items]").exists());
    assert!(item.select("[data-item-heading] a.label.l-doing").exists());
    let attrs = item.select("aside");
    let terms: Vec<_> = attrs
        .select("dt")
        .iter()
        .map(|el| el.text().to_string())
        .collect();
    assert_eq!(
        terms,
        [
            "State",
            "Labels",
            "Due date",
            "Workflow",
            "Parent",
            "Created",
            "Last change"
        ]
    );
    let (_, hash) = ops::load_item(&b.store, &id.parse().unwrap()).unwrap();
    for f in attrs.select("form").iter() {
        assert!(f.select("input[name=csrf]").exists());
        assert_eq!(
            f.select("input[name=hash]").attr("value").as_deref(),
            Some(hash.to_string().as_str())
        );
    }
    assert_eq!(attrs.select("button[name=remove]").length(), 2);
    for label in ["doing", "hpc", "done"] {
        assert!(
            attrs
                .select(&format!("datalist option[value={label}]"))
                .exists()
        );
    }
    let before = b.store.list().unwrap();
    let seq = b.store.head_seq();
    for (url, field) in [
        (path.clone(), None),
        (format!("{path}/edit"), Some("body")),
        ("/items/new?kind=todo".into(), Some("body")),
        (format!("{path}/resources/ref001/note"), Some("text")),
        ("/tree".into(), None),
    ] {
        let res = b.request("GET", &url, "", 200).await;
        assert_eq!(
            res.headers()[header::CONTENT_SECURITY_POLICY],
            "default-src 'self'"
        );
        assert_eq!(res.headers()[header::CACHE_CONTROL], "no-store");
        let doc = document(res).await;
        for el in doc.select("[src],link[href]").iter() {
            let url = el.attr("src").or_else(|| el.attr("href")).unwrap();
            assert!(url.starts_with('/') && !url.starts_with("//"));
        }
        assert_eq!(
            doc.select("script[src='/static/editor-glue.js']").exists(),
            field.is_some()
        );
        if let Some(name) = field {
            let editor = doc.select(&format!(
                "form[data-draft] textarea[name={name}][data-editor]"
            ));
            let preview = if url.starts_with("/items/new") {
                "/preview".into()
            } else {
                format!("/preview?item={id}")
            };
            assert_eq!(
                editor.attr("data-preview").as_deref(),
                Some(preview.as_str())
            );
            assert!(doc.select("a[data-cancel]").exists());
            assert_eq!(doc.select("button[value=preview]").exists(), name == "body");
        }
        if url == "/tree" {
            assert!(
                doc.select(".tree-row a.l-doing[href='/labels/doing']")
                    .exists()
            );
        }
    }
    assert_eq!((b.store.list().unwrap(), b.store.head_seq()), (before, seq));

    let mut due = Form::read(&item, "aside form:has(input[name=due]) button");
    due.set("due", "2027-02-14");
    b.submit(&due, 303).await;
    let saved = ops::load_item(&b.store, &id.parse().unwrap()).unwrap().0;
    assert_eq!(saved.tags, ["doing", "hpc"]);
    assert_eq!(saved.todo.unwrap().due.unwrap().to_string(), "2027-02-14");
    assert_eq!(b.store.head_seq(), seq + 1);
    let stale = Form::read(&item, "aside button[name=remove][value=hpc]");
    let docs = b.store.list().unwrap();
    let response = document(b.submit(&stale, 409).await).await;
    let draft = response.select("aside form[data-unsaved]");
    assert_eq!(
        draft
            .select("input[name=hash]")
            .attr("value")
            .as_ref()
            .unwrap()
            .as_ref(),
        stale.values["hash"]
    );
    assert!(draft.select("[name=remove][value=hpc]").exists());
    assert_eq!(
        (b.store.list().unwrap(), b.store.head_seq()),
        (docs, seq + 1)
    );
    let remove = Form::read(&b.get(&path).await, "aside button[name=remove][value=hpc]");
    b.submit(&remove, 303).await;
    let without = b.get(&path).await;
    assert!(
        !without
            .select("aside button[name=remove][value=hpc]")
            .exists()
    );
    let mut add = Form::read(&without, "aside form:has(input[name=add]) button");
    add.set("add", "hpc");
    b.submit(&add, 303).await;
    assert!(
        b.get(&path)
            .await
            .select("aside button[name=remove][value=hpc]")
            .exists()
    );
    due.set("due", "");
    let rejected = document(b.submit(&due, 409).await).await;
    assert!(
        !rejected
            .select("main [name=body], main [name=tags], main [name=title]")
            .exists()
    );
    let retry = Form::read(&rejected, "form[data-unsaved] button");
    assert_eq!(retry.values["due"], "");
    b.submit(&retry, 303).await;
    let item = ops::load_item(&b.store, &id.parse().unwrap()).unwrap().0;
    assert_eq!(item.tags, ["doing", "hpc"]);
    assert_eq!(item.todo.unwrap().due, None);
}

#[tokio::test]
async fn stage_and_resource_notes_draw_on_one_budget_in_reading_order() {
    let b = Browser::new("store-v12", false).await;
    let id: ItemId = "01M8RQKSEG0000000000000002".parse().unwrap();
    let path = format!("/items/{id}");
    let code = "printf 'one page'\n";
    let note = format!("```sh\n{code}```");
    ops::set_resource_note(
        &b.store,
        &id,
        "ref001",
        Some(note),
        noted_core::Expect::Any,
        "fixture",
    )
    .unwrap();
    assert!(
        b.get(&path)
            .await
            .select("#resource-ref001 code span")
            .exists()
    );
    let line = "x".repeat(limits::HIGHLIGHT_MAX_LINE_BYTES + 1) + "\n";
    let source = line.repeat(limits::HIGHLIGHT_MAX_BYTES.div_ceil(line.len()) + 1);
    ops::edit_stages(
        &b.store,
        &id,
        ops::StagesEdit::SetNote {
            stage: "s20001".into(),
            note: Some(format!("```sh\n{source}```")),
        },
        noted_core::Expect::Any,
        "fixture",
    )
    .unwrap();
    let page = b.get(&path).await;
    assert_eq!(page.select("#stage-s20001 code").text().as_ref(), source);
    let plain = page.select("#resource-ref001 pre.syn-code code");
    assert_eq!(plain.text().as_ref(), code);
    assert!(!plain.select("span").exists());
}

#[tokio::test]
async fn native_resource_note_codec_versions_and_limits() {
    let b = Browser::new("store-basic", false).await;
    let id: ItemId = "01M9SY6DNVZS8JAG15ZS5YMNRZ".parse().unwrap();
    let rid = "r8c1dn";
    let path = format!("/items/{id}/resources/{rid}/note");
    for missing in [
        path.replace(rid, "absent"),
        path.replace(&id.to_string(), "00000000000000000000000000"),
    ] {
        b.request("GET", &missing, "", 404).await;
    }
    ops::set_resource_note(
        &b.store,
        &id,
        rid,
        Some("left\0right\r\nbody\\0".into()),
        noted_core::Expect::Any,
        "fixture",
    )
    .unwrap();
    let baseline = || (b.store.list().unwrap(), b.store.head_seq());
    let before = baseline();
    let page = b.get(&path).await;
    let mut f = Form::read(&page, ".item-editor button");
    assert_eq!(f.values["text"], "left\\0right\r\nbody\\\\0");
    assert_eq!(f.values["escaped_text"], "true");
    assert_eq!(
        f.values["hash"],
        ops::load_item(&b.store, &id).unwrap().1.to_string()
    );
    b.submit(&f, 303).await;
    assert_eq!(baseline(), before);
    for (key, value) in [("hash", "bad"), ("text", r"\q")] {
        let mut bad = f.clone();
        bad.set(key, value);
        let doc = document(b.submit(&bad, 422).await).await;
        assert!(doc.select("[role=alert]").exists());
        let retry = Form::read(&doc, "form[data-unsaved] button");
        assert_eq!(retry.values["text"], bad.values["text"]);
        assert_eq!(retry.values["hash"], bad.values["hash"]);
        b.submit(&retry, 422).await;
    }
    let mut long = f.clone();
    long.set("text", &"x".repeat(limits::MAX_DOC_BYTES as usize));
    b.submit(&long, 422).await;
    long.set("text", &"x".repeat(limits::MAX_FORM_BYTES as usize));
    b.submit(&long, 413).await;
    assert_eq!(baseline(), before);
    f.set(
        "text",
        "```sh\r\nprintf ok\r\n```\r\n\r\n<&>\\0\\\\path\rnext\r\n",
    );
    let saved = b.submit(&f, 303).await;
    assert_eq!(
        saved.headers()[header::LOCATION],
        format!("/items/{id}#resource-{rid}")
    );
    let item = ops::load_item(&b.store, &id).unwrap().0;
    assert_eq!(
        item.resource(rid).unwrap().note.as_deref(),
        Some("```sh\nprintf ok\n```\n\n<&>\0\\path\nnext")
    );
    let card = b.get(&format!("/items/{id}")).await;
    assert!(
        card.select("#resource-r8c1dn .markdown .syn-code span")
            .exists()
    );
    let stored = baseline();
    f.set("text", "unsaved Δ <&>\\q");
    let refused = document(b.submit(&f, 409).await).await;
    let retry = Form::read(&refused, "form[data-unsaved] button");
    assert_eq!(retry.values["text"], f.values["text"]);
    assert!(refused.select("pre").text().contains(r"<&>\0\\path"));
    assert_eq!(baseline(), stored);
    let mut clear = Form::read(&b.get(&path).await, ".item-editor button");
    clear.set("text", "");
    b.submit(&clear, 303).await;
    assert!(
        ops::load_item(&b.store, &id)
            .unwrap()
            .0
            .resource(rid)
            .unwrap()
            .note
            .is_none()
    );
}

#[tokio::test]
async fn unavailable_item_keeps_body_and_resource_drafts_without_writes() {
    let b = Browser::new("store-basic", false).await;
    let id = "01M9SY6DNVZS8JAG15ZS5YMNRZ";
    let path = format!("/items/{id}");
    let file = b.store.dir().join(format!("items/{id}.md"));
    let mut body = Form::read(&b.get(&format!("{path}/edit")).await, ".item-editor button");
    let mut note = Form::read(
        &b.get(&format!("{path}/resources/r8c1dn/note")).await,
        ".item-editor button",
    );
    let draft = "unsaved <&> Δ";
    body.set("body", draft);
    note.set("text", draft);
    let mut label = Form::read(
        &b.get(&path).await,
        "aside form:has(input[name=add]) button",
    );
    label.set("add", "pending");
    ops::remove_resource(
        &b.store,
        &id.parse().unwrap(),
        "r8c1dn",
        noted_core::Expect::Any,
        "fixture",
    )
    .unwrap();
    let before = (b.store.list().unwrap(), b.store.head_seq());
    b.request("GET", &note.action, "", 404).await;
    let missing = document(b.submit(&note, 409).await).await;
    assert_eq!(
        missing
            .select("form[data-unsaved] textarea")
            .text()
            .as_ref(),
        draft
    );
    assert!(
        missing
            .select("form[data-unsaved] button[disabled]")
            .exists()
    );
    assert_eq!((b.store.list().unwrap(), b.store.head_seq()), before);
    for replacement in [
        Some(b"unreadable".to_vec()),
        Some(vec![b'x'; limits::MAX_DOC_BYTES as usize + 1]),
        None,
    ] {
        match replacement {
            Some(bytes) => fs::write(&file, bytes).unwrap(),
            None => fs::remove_file(&file).unwrap(),
        }
        b.store.reconcile().unwrap();
        let before = (b.store.list().unwrap(), b.store.head_seq());
        let refused = document(b.submit(&body, 409).await).await;
        assert_eq!(
            refused.select("main textarea[name=body]").text().as_ref(),
            draft
        );
        assert!(!refused.select("main form").exists());
        let refused = document(b.submit(&note, 409).await).await;
        assert_eq!(
            refused
                .select("form[data-unsaved] textarea")
                .text()
                .as_ref(),
            draft
        );
        assert!(
            refused
                .select("form[data-unsaved] button[disabled]")
                .exists()
        );
        let refused = document(b.submit(&label, 409).await).await;
        assert!(
            refused
                .select("form[data-unsaved] input[name=add][value=pending]")
                .exists()
        );
        assert_eq!(
            refused
                .select("form[data-unsaved] input[name=hash]")
                .attr("value")
                .as_deref(),
            Some(label.values["hash"].as_str())
        );
        assert_eq!((b.store.list().unwrap(), b.store.head_seq()), before);
    }
}

#[tokio::test]
async fn deleted_item_retains_the_open_edit_without_writing() {
    let b = Browser::new("store-basic", false).await;
    let tree = b.get("/tree").await;
    let todo = tree
        .select(".tree-browser a")
        .iter()
        .find(|a| a.text().contains("Lovelace"))
        .unwrap();
    let path = todo.attr("href").unwrap();
    let edit_path = format!("{path}/edit");
    let mut edit = Form::read(&b.get(&edit_path).await, ".item-editor button");
    let submitted = [
        ("title", "Revised <title>"),
        ("tags", "one, two  three"),
        ("due", "2027-01-10"),
        ("body", "\r\n# Draft\r\n<&>\r\n"),
    ];
    for (name, value) in submitted {
        edit.set(name, value);
    }
    let id = path.strip_prefix("/items/").unwrap().parse().unwrap();
    let index = noted_core::Index::build(&b.store).unwrap();
    ops::delete_item(
        &b.store,
        &index,
        &id,
        ops::DeleteMode::Subtree,
        "fixture-device",
    )
    .unwrap();
    let docs = b.store.list().unwrap();
    let seq = b.store.head_seq();
    let conflict = document(b.submit(&edit, 409).await).await;
    assert!(
        conflict
            .select("[role=alert]")
            .text()
            .contains("no longer exists")
    );
    assert!(!conflict.select("main form").exists());
    for (name, expected) in submitted {
        let field = conflict.select(&format!("main [name={name}]"));
        let value = if name == "body" {
            field.text().replace('\n', "\r\n")
        } else {
            field.attr("value").unwrap().to_string()
        };
        assert_eq!(value, expected, "{name}");
    }
    b.request("GET", &edit_path, "", 404).await;
    assert_eq!(b.store.list().unwrap(), docs);
    assert_eq!(b.store.head_seq(), seq);
}

#[tokio::test]
async fn dashboard_navigation_tracks_each_page() {
    let b = Browser::new("store-basic", false).await;
    assert_eq!(
        b.request("GET", "/login", "", 303).await.headers()[header::LOCATION],
        "/board"
    );
    let fixture_item = "/items/01M9SY6DNVZS8JAG15ZS5YMNRZ";
    let edit = format!("{fixture_item}/edit");
    for (page, section) in [
        ("/board", "/board"),
        ("/tree", "/tree"),
        (fixture_item, "/tree"),
        (edit.as_str(), "/tree"),
        ("/todos", "/todos"),
        ("/search", "/search"),
        ("/workflows", "/workflows"),
        ("/workflows/new-user-account", "/workflows"),
        ("/items/new", "/items/new"),
    ] {
        let doc = document(b.request("GET", page, "", 200).await).await;
        assert!(doc.select("header").text().contains("Cluster notes"));
        assert!(!doc.select("a[href='/sync']").exists());
        assert_eq!(
            doc.select(".tab-bar a")
                .iter()
                .map(|link| link.text().to_string())
                .collect::<Vec<_>>(),
            ["Board", "Todos", "Tree", "Search", "New"]
        );
        let current = format!("a[aria-current=page][href='{section}']");
        assert!(doc.select(&format!("header {current}")).exists(), "{page}");
        let mobile = if section == "/workflows" {
            ".more"
        } else {
            ".tab-bar"
        };
        assert!(
            doc.select(&format!("{mobile} {current}")).exists(),
            "{page}"
        );
        assert!(!doc.select(".tree-sidebar").exists());
    }
}

#[tokio::test]
async fn fifty_redirects_and_searches_observe_every_creation() {
    let b = Browser::new("store-basic", false).await;
    for round in 0..50 {
        let title = format!("Creation round {round}");
        let path = b.create(&title, "").await;
        assert_eq!(b.get(&path).await.select("main h1").text().as_ref(), title);
        // Search consumes AppState's index, whereas the v1 item handler loads the file.
        let search = b.get(&format!("/search?q=Creation+round+{round}")).await;
        assert!(search.select(&format!("ol a[href='{path}']")).exists());
    }
}

#[tokio::test]
async fn unchanged_requests_share_an_index_and_an_external_write_is_visible_immediately() {
    use std::sync::Arc;
    let mut state = None;
    let b = Browser::configured("store-basic", false, |cfg| {
        let app = AppState::new(&cfg).unwrap();
        state = Some(app.clone());
        app
    })
    .await;
    let state = state.unwrap();
    let before = state.index().await.unwrap();
    b.get("/search?q=unseen").await;
    assert!(Arc::ptr_eq(&before, &state.index().await.unwrap()));
    let other = Store::open(b.store.dir()).unwrap();
    let (id, _) = ops::create_item(
        &other,
        &before,
        ops::NewItem {
            title: "Independent writer".into(),
            ..Default::default()
        },
        "fixture",
    )
    .unwrap();
    let search = b.get("/search?q=Independent+writer").await;
    assert!(search.select(&format!("ol a[href='/items/{id}']")).exists());
    assert!(before.get(&id).is_none());
    assert!(state.index().await.unwrap().get(&id).is_some());
}

#[tokio::test]
async fn item_reference_and_badges_share_the_board_vocabulary() {
    use noted_core::{StageStatus, TodoState};
    use noted_server::pages::layout::{self, WorkState};

    let browser = Browser::new("store-basic", false).await;
    let index = noted_core::Index::build(&browser.store).unwrap();
    let id = "01M9SY6DNVZS8JAG15ZS5YMNRZ".parse().unwrap();
    let mut entry = index.get(&id).unwrap().clone();
    let doc = Document::from(layout::item_ref(&index, &entry).into_string());
    assert_eq!(doc.select(".item-ref a").text().as_ref(), entry.title);
    assert_eq!(doc.select(".badge").text().as_ref(), "◐ In progress");
    assert!(doc.select("progress").exists());
    assert!(!doc.select(".item-ref").text().contains(&id.to_string()));

    for (state, blocked, active, done, expected) in [
        (TodoState::Open, false, false, 0, WorkState::NotStarted),
        (TodoState::Open, false, false, 1, WorkState::InProgress),
        (TodoState::Open, false, true, 0, WorkState::InProgress),
        (TodoState::Open, true, false, 1, WorkState::Blocked),
        (TodoState::Done, false, false, 4, WorkState::Done),
        (TodoState::Cancelled, true, false, 1, WorkState::Cancelled),
    ] {
        let todo = entry.todo.as_mut().unwrap();
        todo.state = state;
        todo.blocked = blocked;
        todo.active = active;
        entry.progress.done = done;
        assert_eq!(layout::work_state(&entry), Some(expected));
        assert!(
            layout::state_badge(expected)
                .into_string()
                .contains(layout::state_words(expected))
        );
    }
    assert_eq!(layout::stage_words(StageStatus::Skipped), "Skipped");
    assert!(
        layout::stage_badge(StageStatus::Skipped)
            .into_string()
            .contains("⊖ Skipped")
    );
    let tags =
        Document::from(layout::labels(&["a&b / c".into()], &Default::default()).into_string());
    assert_eq!(
        tags.select("a").attr("href").unwrap().as_ref(),
        "/labels/a%26b%20%2F%20c"
    );
    let now = jiff::Timestamp::now();
    assert_eq!(layout::today(), noted_core::todo::local_date(now));
    let doc = Document::from(layout::timestamp(now).into_string());
    let time = doc.select("time");
    assert_eq!(time.attr("title"), time.attr("datetime"));
    assert_eq!(time.attr("datetime").unwrap().as_ref(), now.to_string());
    assert_eq!(
        time.text().as_ref(),
        jiff::tz::TimeZone::system()
            .to_datetime(now)
            .strftime("%-d %b %Y, %H:%M")
            .to_string()
    );
    let due = "2026-01-01".parse().unwrap();
    assert!(
        !layout::due_date(Some(due), due)
            .into_string()
            .contains("overdue")
    );
    assert!(
        layout::due_date(Some(due), "2026-01-02".parse().unwrap())
            .into_string()
            .contains(" · overdue")
    );
}

#[tokio::test]
async fn issue_relationships_child_creation_tree_rows_and_activity() {
    let b = Browser::new("store-basic", false).await;
    let id = "01M9SY6DNVZS8JAG15ZS5YMNRZ";
    let path = format!("/items/{id}");
    // A todo backlink exercises both its badge and its progress in the reference.
    let mut backlink = Form::read(&b.get("/items/new?kind=todo").await, ".item-editor button");
    backlink.set("title", "Account follow-up");
    backlink.set("body", &format!("See [the account](noted:{id})"));
    b.submit(&backlink, 303).await;
    let original = b.get(&path).await;
    let mut child = Form::read(&original, ".children details:last-child button");
    child.set("title", "Review the account");
    let response = b.submit(&child, 303).await;
    assert_eq!(response.headers()[header::LOCATION], path);
    let page = b.get(&path).await;
    assert_eq!(page.select(".children li .item-ref").length(), 2);
    for group in [".children", ".backlinks", ".attributes"] {
        for component in [".kind", "a", ".progress"] {
            assert!(
                page.select(&format!("{group} .item-ref {component}"))
                    .exists()
            );
        }
    }
    assert!(page.select(".children .item-ref .badge").exists());
    assert!(page.select(".markdown ~ .children").exists());
    assert!(
        page.select(".attributes dd .item-ref")
            .text()
            .contains("Onboarding")
    );
    assert!(
        page.select(&format!("a[href='/board?parent={id}']"))
            .exists()
    );
    assert!(page.select(".timeline > [data-activity-list]").exists());
    assert!(!page.select("details [data-activity-list]").exists());
    let events = page.select("[data-activity-list] li");
    assert_eq!(events.length(), 4);
    let times: Vec<_> = events
        .iter()
        .map(|li| li.select("time").attr("datetime").unwrap().to_string())
        .collect();
    assert!(times.windows(2).all(|w| w[0] > w[1]));
    assert!(
        events
            .first()
            .text()
            .contains("started Provision Slurm account")
    );
    assert!(events.last().text().contains("created this todo"));
    let tree = b.get("/tree").await;
    let row = tree
        .select(".tree-row")
        .iter()
        .find(|row| row.select(&format!("a[href='{path}']")).exists())
        .unwrap();
    for component in [".kind", ".badge", ".due", ".tags a.label", ".progress"] {
        assert!(row.select(component).exists());
    }
    for doc in [page, tree, b.get("/items/new?kind=todo").await] {
        let text = doc.select("main").text();
        for entry in noted_core::Index::build(&b.store).unwrap().entries() {
            assert!(!text.contains(&entry.id.to_string()));
        }
    }
}

#[tokio::test]
async fn preview_retains_version_and_draft_without_writes() {
    let b = Browser::new("store-basic", false).await;
    assert!(
        !b.get("/items/new")
            .await
            .select("select[name=workflow]")
            .exists()
    );
    let todo = b.get("/items/new?kind=todo").await;
    assert!(
        todo.select("select[name=workflow] option[value=new-user-account]")
            .exists()
    );
    assert_eq!(
        todo.select("select[name=workflow] option[value='']")
            .text()
            .as_ref(),
        "Default (Simple)"
    );
    let path = "/items/01M9SY6DNVZS8JAG15ZS5YMNRZ/edit";
    let edit = b.get(path).await;
    assert!(edit.select("input[type=date][name=due]").exists());
    let mut save = Form::read(&edit, ".item-editor button");
    save.set("due", "not a date");
    let rejected = document(b.submit(&save, 422).await).await;
    assert_eq!(
        Form::read(&rejected, ".item-editor button").values["due"],
        "not a date"
    );
    save.set("due", "2026-13-45");
    let invalid = document(b.submit(&save, 422).await).await;
    assert!(!invalid.select("main").text().contains("Current version"));
    assert_eq!(
        invalid.select("[role=alert]").text().as_ref(),
        "due date: 2026-13-45 is not a date (use YYYY-MM-DD)"
    );
    save.set("due", "2027-01-01");
    b.submit(&save, 303).await;
    let before = b.store.head_seq();
    for doc in [todo, edit] {
        let mut preview = Form::read(&doc, "button[value=preview]");
        preview.set("body", "**preview only**");
        let response = document(b.submit(&preview, 200).await).await;
        assert_eq!(
            response.select(".markdown strong").text().as_ref(),
            "preview only"
        );
        let form = Form::read(&response, ".item-editor button");
        assert_eq!(form.values.get("hash"), preview.values.get("hash"));
        assert_eq!(form.values["body"], "**preview only**");

        let unchanged = b.store.list().unwrap();
        preview.values.insert("escaped_body".into(), "true".into());
        preview.set("body", r"draft\q");
        let rejected = document(b.submit(&preview, 422).await).await;
        let held = Form::read(&rejected, "form[data-unsaved] button");
        assert_eq!(held.values["body"], r"draft\q");
        assert_eq!(held.values["escaped_body"], "true");
        assert_eq!(held.values.get("hash"), preview.values.get("hash"));
        assert!(rejected.select("[role=alert]").text().contains(r"\0"));
        assert_eq!(b.store.list().unwrap(), unchanged);
    }
    assert_eq!(b.store.head_seq(), before);
}

#[tokio::test]
async fn overdue_on_all_pages_uses_the_servers_civil_date() {
    // Set TZ only in a child: other tests in this binary also use the system clock.
    const CHILD: &str = "NOTED_TEST_OVERDUE_ZONE";
    if std::env::var_os(CHILD).is_none() {
        for zone in ["Etc/GMT+12", "Pacific/Kiritimati"] {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "overdue_on_all_pages_uses_the_servers_civil_date",
                ])
                .env("TZ", zone)
                .env(CHILD, "1")
                .status()
                .unwrap();
            assert!(status.success());
        }
        return;
    }
    let b = Browser::new("store-basic", false).await;
    let now = jiff::Timestamp::now();
    let utc = jiff::tz::Offset::UTC.to_datetime(now).date();
    let local = noted_core::todo::local_date(now);
    let due = utc.min(local);
    let path = "/items/01M9SY6DNVZS8JAG15ZS5YMNRZ";
    let edit = b.get(&format!("{path}/edit")).await;
    let mut form = Form::read(&edit, ".item-editor button");
    form.set("due", &due.to_string());
    b.submit(&form, 303).await;
    for (page, container) in [
        (path, ".attributes > dl"),
        ("/board", "article"),
        ("/todos", "article"),
        ("/tree", ".tree-row"),
        ("/items/01M6DPMPN23TA05G041K85P5Y0", ".children li"),
    ] {
        let doc = b.get(page).await;
        let selector = if page == path {
            format!("{container} .due")
        } else {
            format!("{container}:has(a[href='{path}']) .due")
        };
        let badge = doc.select(&selector);
        assert_eq!(badge.length(), 1, "{page}");
        assert_eq!(badge.text().contains("overdue"), due < local, "{page}");
    }
}
