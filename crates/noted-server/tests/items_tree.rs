//! Browser round trips of the tree page and the item reference (split from `tree_items.rs`).
#[allow(dead_code)] // each of the three test binaries uses a part of the shared browser
#[path = "dashboard_forms/by_fixture.rs"]
mod by_fixture;
use axum::http::header;
use by_fixture::{Browser, Form, document};
use dom_query::Document;
use noted_core::{Store, ops};
use noted_server::AppState;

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
        ("/tree", "/items"),
        (fixture_item, "/items"),
        (edit.as_str(), "/items"),
        ("/todos", "/items"),
        ("/search", "/items"),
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
            ["Board", "Items", "New"]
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
        (path, "[data-item-values]"),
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
