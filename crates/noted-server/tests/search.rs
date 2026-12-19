//! Search and install assets through the dashboard router.

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode, header},
    response::Response,
};
use dom_query::Document;
use noted_core::{Index, ItemId, Store, config::LocalConfig, limits, ops};
use noted_server::{AppState, ServeConfig, ServerConfig, auth, config::UserEntry, router};
use serde_json::Value;
use tower::ServiceExt;

fn app(store: Store, users: Vec<UserEntry>) -> Router {
    router(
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
        .unwrap(),
    )
}

async fn get(app: &Router, path: &str, cookie: &str) -> Response {
    let response = app
        .clone()
        .oneshot(
            Request::get(path)
                .header(header::HOST, "localhost")
                .header(header::COOKIE, cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        response.headers()[header::CONTENT_SECURITY_POLICY],
        "default-src 'self'"
    );
    response
}

async fn text(response: Response) -> String {
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = to_bytes(response.into_body(), limits::MAX_FORM_BYTES as usize)
        .await
        .unwrap();
    std::str::from_utf8(&bytes).unwrap().to_owned()
}

fn add_note(store: &Store, title: &str, tags: &[&str], body: &str) -> ItemId {
    let index = Index::build(store).unwrap();
    ops::create_item(
        store,
        &index,
        ops::NewItem {
            title: title.into(),
            tags: tags.iter().map(|tag| (*tag).into()).collect(),
            body: body.into(),
            ..ops::NewItem::default()
        },
        "fixture",
    )
    .unwrap()
    .0
}

#[tokio::test]
async fn signed_in_search_ranks_hits_and_links_to_items() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::init(dir.path(), "fixture").unwrap();
    LocalConfig::parse(b"device = 'fixture'\n[remote]\nurl = 'https://example.invalid'\n")
        .unwrap()
        .save(store.dir())
        .unwrap();
    let body_hit = add_note(&store, "Body example", &[], "quartz <em> & body");
    let tag_hit = add_note(&store, "Tagged example", &["quartz"], "");
    let title_hit = add_note(&store, "Quartz <plans>", &[], "");
    let app = app(
        store,
        vec![UserEntry {
            name: "fixture".into(),
            password_hash: auth::hash_password("fake-search-password").unwrap(),
        }],
    );

    let old = "/search?q=+quartz+";
    let anonymous = get(&app, old, "").await;
    assert_eq!(anonymous.status(), StatusCode::SEE_OTHER);
    assert!(
        anonymous.headers()[header::LOCATION]
            .to_str()
            .unwrap()
            .starts_with("/login?next=")
    );
    let login = app
        .clone()
        .oneshot(
            Request::post("/login")
                .header(header::HOST, "localhost")
                .header(header::ORIGIN, "http://localhost")
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from("name=fixture&password=fake-search-password"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(login.status(), StatusCode::SEE_OTHER);
    let cookie = login.headers()[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap();
    let redirect = get(&app, old, cookie).await;
    assert_eq!(redirect.status(), StatusCode::FOUND);
    let path = redirect.headers()[header::LOCATION].to_str().unwrap();
    assert_eq!(path, "/items?q=%20quartz%20&sort=best");
    let doc = Document::from(text(get(&app, path, cookie).await).await);
    assert!(
        doc.select("nav a[href='/items'][aria-current='page']")
            .exists()
    );
    assert!(doc.select("nav a[href='/sync']").exists());
    assert!(
        doc.select("form[data-filter][action='/items'][method=get] label.items-q")
            .exists()
    );
    assert_eq!(
        doc.select("label.items-q input[name=q][type=search]")
            .attr("value")
            .as_deref(),
        Some(" quartz ")
    );

    assert_eq!(
        doc.select("main ol li:nth-child(2) a.label[href='/labels/quartz']")
            .text()
            .as_ref(),
        "quartz"
    );
    let links: Vec<_> = doc
        .select("main ol li .item-ref a")
        .iter()
        .map(|link| {
            (
                link.attr("href").unwrap().to_string(),
                link.text().to_string(),
            )
        })
        .collect();
    assert_eq!(
        links,
        [
            (format!("/items/{title_hit}"), "Quartz <plans>".into()),
            (format!("/items/{tag_hit}"), "Tagged example".into()),
            (format!("/items/{body_hit}"), "Body example".into()),
        ]
    );
    assert!(!doc.select("main ol em").exists());
    assert!(!doc.select("main [data-items] script").exists());
    let item = text(get(&app, &links[0].0, cookie).await).await;
    assert!(
        Document::from(item)
            .select("main h1")
            .text()
            .contains("Quartz <plans>")
    );
}

#[tokio::test]
async fn search_shows_the_current_todo_as_an_item_reference() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::init(dir.path(), "fixture").unwrap();
    let app = app(store.clone(), vec![]);
    let (id, _) = ops::create_item(
        &store,
        &Index::build(&store).unwrap(),
        ops::NewItem {
            kind: noted_core::Kind::Todo,
            title: "Review quartz".into(),
            ..ops::NewItem::default()
        },
        "fixture",
    )
    .unwrap();
    let doc = Document::from(text(get(&app, "/items?q=quartz&sort=best", "").await).await);
    let hit = doc.select("[data-items] .item-ref");
    assert_eq!(
        hit.select("a").attr("href").as_deref(),
        Some(format!("/items/{id}").as_str())
    );
    assert_eq!(hit.select("a").text().as_ref(), "Review quartz");
    assert!(hit.select(".badge").text().contains("Not started"));
    assert!(doc.select("[data-items] [data-item] progress").exists());
}

#[tokio::test]
async fn empty_and_no_hit_queries_show_the_form_without_a_remote() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::init(dir.path(), "fixture").unwrap();
    add_note(&store, "Known item", &[], "A note to search");
    let app = app(store, vec![]);

    for old in ["/search", "/search?q=", "/search?q=++"] {
        let redirect = get(&app, old, "").await;
        assert_eq!(redirect.status(), StatusCode::FOUND, "{old}");
        assert_eq!(redirect.headers()[header::LOCATION], "/items?sort=best");
    }
    let doc = Document::from(text(get(&app, "/items?sort=best", "").await).await);
    assert!(
        doc.select("nav a[href='/items'][aria-current='page']")
            .exists()
    );
    assert!(doc.select("nav a[href='/workflows']").exists());
    assert!(doc.select("main input[name=q]").exists());
    assert!(
        doc.select("[data-items] a.tree-title")
            .text()
            .contains("Known item")
    );

    let redirect = get(&app, "/search?q=%22%3Cmissing%3E", "").await;
    assert_eq!(
        redirect.headers()[header::LOCATION],
        "/items?q=%22%3Cmissing%3E&sort=best"
    );
    let doc =
        Document::from(text(get(&app, "/items?q=%22%3Cmissing%3E&sort=best", "").await).await);
    assert_eq!(
        doc.select("main input[name=q]").attr("value").as_deref(),
        Some("\"<missing>")
    );
    assert_eq!(
        doc.select("[data-items] .msgbox").text().as_ref(),
        "No matching items"
    );
    assert!(!doc.select("[data-items] ol").exists());
}

#[tokio::test]
async fn manifest_and_its_icon_are_served_by_the_router() {
    let dir = tempfile::tempdir().unwrap();
    let app = app(Store::init(dir.path(), "fixture").unwrap(), vec![]);
    let page = Document::from(text(get(&app, "/items", "").await).await);
    let manifest_path = page.select("link[rel=manifest]").attr("href").unwrap();
    let response = get(&app, &manifest_path, "").await;
    assert_eq!(
        response.headers()[header::CONTENT_TYPE],
        "application/manifest+json"
    );
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-cache");
    let manifest: Value = serde_json::from_str(&text(response).await).unwrap();
    assert_eq!(manifest["name"], "noted");
    assert_eq!(manifest["start_url"], "/");
    assert_eq!(manifest["display"], "standalone");
    let icon = &manifest["icons"][0];
    assert_eq!(icon["sizes"], "any");
    assert_eq!(icon["type"], "image/svg+xml");
    let icon_path = icon["src"].as_str().unwrap();
    assert_eq!(icon_path, "/static/icon.svg");
    let response = get(&app, icon_path, "").await;
    assert_eq!(response.headers()[header::CONTENT_TYPE], "image/svg+xml");
    assert!(text(response).await.contains("viewBox=\"0 0 64 64\""));
}
