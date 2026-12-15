//! Classification and the completed-card window of the board.
use axum::{
    body::{Body, to_bytes},
    http::Request,
};
use dom_query::Document;
use noted_core::{DocPath, Expect, Index, ItemId, Store, TodoState, limits};
use noted_server::{
    AppState, ServeConfig,
    pages::layout::{BoardState, board_state},
    router,
};
use tower::ServiceExt;

#[test]
fn badges_keep_their_tone_in_one_class_attribute() {
    use noted_core::StageStatus;
    use noted_server::pages::layout::{stage_badge, state_badge};

    for (badge, selector) in [
        (state_badge(BoardState::InProgress), ".badge.info"),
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
    use BoardState::{Blocked, Cancelled, Done, InProgress, NotStarted};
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
        assert_eq!(board_state(&entry), Some(column));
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
