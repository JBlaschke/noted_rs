//! Classification and the completed-card window of the board.
use axum::{
    body::{Body, to_bytes},
    http::Request,
};
use dom_query::Document;
use noted_core::{DocPath, Expect, Index, ItemId, Store, TodoState, limits};
use noted_server::{
    AppState, ServeConfig,
    pages::layout::{WorkState, work_state},
    router,
};
use tower::ServiceExt;

#[test]
fn badges_keep_their_tone_in_one_class_attribute() {
    use noted_core::StageStatus;
    use noted_server::pages::layout::{stage_badge, state_badge};

    for (badge, selector) in [
        (state_badge(WorkState::InProgress), ".badge.info"),
        (stage_badge(StageStatus::Blocked), ".badge.bad"),
    ] {
        let markup = badge.into_string();
        assert_eq!(markup.matches(" class=").count(), 1);
        assert_eq!(Document::from(markup).select(selector).length(), 1);
    }
}

fn done_store(count: u8) -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::init(dir.path(), "Board test").unwrap();
    for day in 1..=count {
        let id = ItemId::generate();
        let doc = format!(
            r#"+++
id = "{id}"
kind = "todo"
title = "Finished {day:02}"
position = "U"
created = "2026-01-01T00:00:00Z"
updated = "2026-01-{day:02}T00:00:00Z"
[todo]
state = "done"
[[todo.stages]]
id = "stage1"
name = "Done"
status = "done"
+++
"#
        );
        store
            .write(&DocPath::item(&id), doc.as_bytes(), Expect::Any, "fixture")
            .unwrap();
    }
    (dir, store)
}

#[test]
fn column_rule_in_priority_order() {
    use WorkState::{Blocked, Cancelled, Done, InProgress, NotStarted};
    let (_dir, store) = done_store(1);
    let index = Index::build(&store).unwrap();
    let mut entry = index.entries()[0].clone();
    for (state, blocked, active, completed, column) in [
        (TodoState::Cancelled, false, false, 0, Cancelled),
        (TodoState::Done, false, false, 1, Done),
        (TodoState::Open, true, false, 1, Blocked),
        (TodoState::Open, false, true, 0, InProgress),
        (TodoState::Open, false, false, 1, InProgress),
        (TodoState::Open, false, false, 0, NotStarted),
    ] {
        let todo = entry.todo.as_mut().unwrap();
        todo.state = state;
        todo.blocked = blocked;
        todo.active = active;
        entry.progress.done = completed;
        assert_eq!(work_state(&entry), Some(column));
    }
}

#[tokio::test]
async fn done_column_lists_twenty_newest_and_links_to_full_count() {
    let (_dir, store) = done_store(21);
    let app = router(
        AppState::new(&ServeConfig {
            store,
            bind: "127.0.0.1:0".into(),
            config: Default::default(),
            allow_hosts: vec![],
            open_browser: false,
        })
        .unwrap(),
    );
    let response = app
        .oneshot(
            Request::get("/board")
                .header("host", "localhost")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let bytes = to_bytes(response.into_body(), limits::MAX_FORM_BYTES as usize)
        .await
        .unwrap();
    let page = Document::from(std::str::from_utf8(&bytes).unwrap());
    let column = page.select(".board-column:last-child");
    let titles = column
        .select("article h2 a")
        .iter()
        .map(|h| h.text().to_string())
        .collect::<Vec<_>>();
    assert_eq!(
        titles,
        (2..=21)
            .rev()
            .map(|n| format!("Finished {n:02}"))
            .collect::<Vec<_>>()
    );
    assert!(
        column
            .select("a[href='/todos?view=done']")
            .text()
            .contains("21")
    );
}

pub mod dashboard_forms;
use dashboard_forms::Browser;

#[tokio::test]
async fn board_columns_metadata_filters_and_options() {
    let browser = Browser::new().await;
    let page = browser.get("/board").await;
    let columns = page.select(".board-column");
    assert_eq!(columns.length(), 4);
    for (column, (label, titles)) in columns.iter().zip([
        ("Not started", vec!["chapter"]),
        ("In progress", vec!["Lovelace", "Maintenance"]),
        ("Blocked", vec!["Hopper"]),
        ("Done", vec!["Johnson"]),
    ]) {
        assert!(column.select("summary").text().contains(label));
        assert_eq!(
            column
                .select(".column-count")
                .text()
                .parse::<usize>()
                .unwrap(),
            titles.len()
        );
        let cards = column.select("article h2 a");
        assert_eq!(cards.length(), titles.len());
        for (card, title) in cards.iter().zip(titles) {
            assert!(card.text().contains(title));
        }
    }
    let lovelace = page.select("article[data-item='01M9SY6DNVZS8JAG15ZS5YMNRZ']");
    assert_eq!(lovelace.select("progress").length(), 1);
    assert!(!lovelace.select(".badge, .kind").exists());
    for value in [
        "Onboarding",
        "Provision Slurm account",
        "1/4",
        "1 child · subtree 1/4",
        "2026-12-20",
        "hpc",
    ] {
        assert!(lovelace.text().contains(value), "{value}");
    }
    for (url, count) in [
        ("tag=hpc", 2),
        ("workflow=new-user-account", 3),
        ("q=hopper", 1),
        ("parent=01M6DPMPN23TA05G041K85P5Y0", 3),
        ("tag=hpc&workflow=new-user-account", 1),
    ] {
        assert_eq!(
            browser
                .get(&format!("/board?{url}"))
                .await
                .select("article")
                .length(),
            count
        );
    }
    for route in ["/board", "/todos"] {
        let page = browser.get(route).await;
        for (name, expected) in [
            (
                "tag",
                vec!["", "hpc", "maintenance", "onboarding", "reading", "slurm"],
            ),
            ("workflow", vec!["", "new-user-account", "simple"]),
        ] {
            let values = page
                .select(&format!("select[name={name}] option"))
                .iter()
                .map(|o| o.attr("value").unwrap().to_string())
                .collect::<Vec<_>>();
            assert_eq!(values, expected);
        }
    }
    let list = browser.get("/todos?q=lovelace").await;
    assert_eq!(list.select("article").length(), 1);
    assert_eq!(list.select("article progress").length(), 1);
    assert!(list.select("article .badge").exists());
    assert!(
        list.select("article")
            .text()
            .contains("1 child · subtree 1/4")
    );
    assert!(!list.select("select[name=status]").exists());
}

#[tokio::test]
async fn new_dashboard_routes_use_native_session_and_csrf() {
    use dashboard_forms::{Form, text};

    let browser = Browser::new().await;
    let item = browser.chapter_item().await;
    let csrf = item
        .select("input[name=csrf]")
        .attr("value")
        .unwrap()
        .to_string();
    assert_eq!(item.select("[data-child-items]#child-items").length(), 1);
    for (method, path, heading) in [
        ("GET", "/labels", "Labels"),
        ("GET", "/labels/slurm", "Label"),
        ("GET", "/label-colors.css", "Label colors"),
        ("GET", "/items/id/stages/sid/text", "Stage text"),
        ("GET", "/items/id/resources/rid/note", "Resource note"),
        ("POST", "/items/id/card", "Move card"),
        ("POST", "/board/init", "Initialize board"),
        ("POST", "/board/columns", "Board columns"),
        ("POST", "/labels", "Define label"),
        ("POST", "/labels/slurm", "Edit label"),
        ("POST", "/items/id/labels", "Set labels"),
        ("POST", "/items/id/resources/rid/note", "Resource note"),
        ("POST", "/preview", "Preview"),
        ("POST", "/workflows/simple/stages", "Workflow stages"),
    ] {
        let request = || {
            Request::builder()
                .uri(path)
                .method(method)
                .header("host", "localhost")
        };
        let anonymous = browser
            .app
            .clone()
            .oneshot(request().body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(
            anonymous.status(),
            if method == "GET" { 303 } else { 401 },
            "{path}"
        );
        let response = if method == "GET" {
            browser
                .app
                .clone()
                .oneshot(
                    request()
                        .header("cookie", &browser.cookie)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap()
        } else {
            let mut form = Form {
                action: path.into(),
                fields: vec![],
            };
            browser.post(&form, 403, false).await;
            form.fields.push(("csrf".into(), csrf.clone()));
            browser.post(&form, 501, false).await
        };
        assert_eq!(response.status(), 501, "{path}");
        let page = Document::from(text(response).await);
        assert_eq!(page.select("main h1").text().as_ref(), heading);
        assert!(page.select("main").text().contains("not implemented"));
        assert!(page.select("form[action='/logout']").exists());
    }
    for cookie in [None, Some(&browser.cookie)] {
        let mut request = Request::get("/api/v1/info").header("host", "localhost");
        if let Some(cookie) = cookie {
            request = request.header("cookie", cookie);
        }
        let response = browser
            .app
            .clone()
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), 401);
        assert_eq!(response.headers()["content-type"], "application/json");
    }
}
