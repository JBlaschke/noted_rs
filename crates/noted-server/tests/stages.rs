use noted_server as server;
pub mod dashboard_forms;
use axum::http::header;
use dashboard_forms::{Browser, Form, text};
use dom_query::Document;
use noted_core::{DocPath, Expect, ItemId, limits, ops};
use noted_server::pages::stages::StageAnswer;

#[tokio::test]
async fn simple_checkbox_toggles_natively_with_full_stage_options() {
    let b = Browser::new().await;
    for (checked, next) in [(false, "done"), (true, "not_started")] {
        let page = b.chapter_item().await;
        let row = page.select(".stage-row");
        assert_eq!(row.select("button[role=checkbox]").length(), 1);
        assert_eq!(row.select("details:not([open]) select option").length(), 5);
        assert!(row.select("details button[value=rename]").exists());
        let button = format!("button[role=checkbox][aria-checked={checked}][value={next}]");
        b.post(&Form::read(row, &button), 303, false).await;
    }
    assert!(
        b.chapter_item()
            .await
            .select("button[aria-checked=false]")
            .exists()
    );
}

#[tokio::test]
async fn native_status_done_and_json_round_trip() {
    let b = Browser::new().await;
    let page = b.chapter_item().await;
    let row = page.select(".stage-row");
    let mut status = Form::read(row.clone(), "form:has(select) button");
    status.set("status", 0, "blocked");
    let seq = b.store.head_seq();
    let mut forged = status.clone();
    forged.set("csrf", 0, "fake-wrong-token");
    b.post(&forged, 403, false).await;
    assert_eq!(seq, b.store.head_seq());
    let redirect = b.post(&status, 303, false).await;
    let changes = b
        .store
        .changes_since(seq, limits::MAX_CHANGE_PAGE)
        .unwrap()
        .changes;
    assert!(!changes.is_empty());
    assert!(changes.iter().all(|c| c.actor == "fixture-editor"));
    assert_eq!(
        redirect.headers()["location"].to_str().unwrap(),
        status.action.split("/stages/").next().unwrap()
    );
    let page = b.chapter_item().await;
    assert!(page.select("option[value=blocked][selected]").exists());
    let done = Form::read(page.select(".stage-row"), "button[name=status][value=done]");
    let answer: StageAnswer =
        serde_json::from_str(&text(b.post(&done, 200, true).await).await).unwrap();
    let fresh = b.chapter_item().await;
    assert!(fresh.select("option[value=done][selected]").exists());
    assert_eq!(fresh.select("[data-stages] .progress").text().trim(), "1/1");
    assert_eq!(answer.progress.done, 1);
    assert_eq!(answer.progress.total, 1);
    assert_eq!(answer.status.as_str(), "done");
    assert_eq!(answer.state.as_str(), "done");
    assert_eq!(
        answer.hash.to_string(),
        fresh
            .select("article input[name=hash]")
            .attr("value")
            .unwrap()
            .as_ref()
    );
    assert!(done.action.ends_with(&format!("/{}", answer.stage)));
    let stale = text(b.post(&status, 409, false).await).await;
    assert!(stale.contains("value=\"blocked\"") && stale.contains("1/1"));
}

#[tokio::test]
async fn stage_edits_state_and_errors() {
    let b = Browser::new().await;
    for json in [false, true] {
        for (action, value, index) in [
            ("add", "Check", 0),
            ("rename", "Review", 1),
            ("note", "Read twice", 1),
            ("up", "", 1),
            ("down", "", 0),
            ("remove", "", 1),
            ("cancel", "", 0),
            ("reopen", "", 0),
        ] {
            let page = b.chapter_item().await;
            let scope = if matches!(action, "add" | "cancel" | "reopen") {
                page.select("article")
            } else {
                page.select(".stage-row").iter().nth(index).unwrap()
            };
            let mut form = Form::read(scope, &format!("button[value={action}]"));
            if !value.is_empty() {
                form.set("text", 0, value)
            }
            let mut malformed = form.clone();
            malformed.set("hash", 0, "bad version");
            let invalid = Document::from(text(b.post(&malformed, 422, json).await).await);
            let draft = invalid.select("form[data-draft]");
            assert!(draft.select("input[type=hidden][name=action]").exists());
            assert!(!draft.select("input:not([type=hidden])").exists());
            assert!(!invalid.select("main").text().contains("Current version"));
            b.post(&form, 303, json).await;
            let conflict = Document::from(text(b.post(&form, 409, json).await).await);
            let retry = conflict.select("form[data-draft]");
            assert!(retry.select("input[type=hidden][name=action]").exists());
            assert!(!retry.select("input:not([type=hidden])").exists());
            let description = match action {
                "add" => "You added stage",
                "rename" => "You renamed",
                "note" => "You edited the note",
                "up" | "down" => "You moved",
                "remove" => "You removed",
                "cancel" => "You cancelled",
                "reopen" => "You reopened",
                _ => unreachable!(),
            };
            assert!(conflict.select("main").text().contains(description));
            let after = b.chapter_item().await;
            let rows = after
                .select(".stage-row h3")
                .iter()
                .map(|n| n.text().to_string())
                .collect::<Vec<_>>();
            match action {
                "add" => assert_eq!(rows[1], "Check"),
                "rename" | "down" => assert_eq!(rows[1], "Review"),
                "note" => assert!(after.select(".stage-row p").text().contains(value)),
                "up" => assert_eq!(rows[0], "Review"),
                "remove" => assert_eq!(rows.len(), 1),
                "cancel" => assert!(after.select("button[value=reopen]").exists()),
                "reopen" => assert!(after.select("button[value=cancel]").exists()),
                _ => unreachable!(),
            }
        }
    }
    let page = b.chapter_item().await;
    let remove = Form::read(page.select("article"), "button[value=remove]");
    assert!(
        text(b.post(&remove, 422, false).await)
            .await
            .contains("at least one stage")
    );
    let mut status = Form::read(page.select(".stage-row"), "form:has(select) button");
    status.set("status", 0, "bad-status");
    let invalid = text(b.post(&status, 422, false).await).await;
    assert!(invalid.contains("unknown status") && invalid.contains("bad-status"));
    let invalid = Document::from(invalid);
    assert!(
        invalid
            .select("input[type=hidden][name=status][value=bad-status]")
            .exists()
    );
    status.set("status", 0, "done");
    status.action = format!("{}/absent", status.action.rsplit_once('/').unwrap().0);
    assert!(
        text(b.post(&status, 422, true).await)
            .await
            .contains("absent")
    );
    let id: ItemId = remove.action.split('/').nth(2).unwrap().parse().unwrap();
    b.store
        .delete(&DocPath::item(&id), Expect::Any, "fixture")
        .unwrap();
    assert!(
        text(b.post(&remove, 409, false).await)
            .await
            .contains("item does not exist")
    );
}

#[tokio::test]
async fn advance_versions_events_and_local_return() {
    let b = Browser::new().await;
    let item = b.chapter_item().await;
    let mut add = Form::read(item.select("article"), "button[value=add]");
    add.set("text", 0, "Review");
    b.post(&add, 303, false).await;
    let id = "01M9FFQXW3BXVFA0N05TY65W3N".parse().unwrap();
    let events = || {
        let (bytes, _) = b.store.read(&DocPath::events(&id)).unwrap().unwrap();
        noted_core::events::parse(&bytes)
            .into_iter()
            .filter(|e| matches!(e.kind, noted_core::events::EventKind::Stage { .. }))
            .count()
    };
    let path = "/todos?view=all&q=chapter";
    let row_selector = format!("article[data-item='{id}']");
    for (old, new) in [("Not started", "In progress"), ("In progress", "Done")] {
        let page = b.get(path).await;
        let row = page.select(&row_selector);
        assert!(row.select(".badge").text().contains(old));
        let form = Form::read(row, "[data-advance-form] button");
        let mut external = form.clone();
        external.set("next", 0, "https://elsewhere.invalid/");
        let before = b.store.head_seq();
        b.post(&external, 400, false).await;
        assert_eq!(before, b.store.head_seq());
        let count = events();
        assert_eq!(
            b.post(&form, 303, false).await.headers()[header::LOCATION],
            path
        );
        assert_eq!(events(), count + 1);
        let seq = b.store.head_seq();
        let stale = text(b.post(&form, 409, false).await).await;
        assert!(stale.contains("Current version"));
        let doc = Document::from(stale);
        assert!(
            doc.select("[role=alert]")
                .text()
                .contains("This todo changed since the page was loaded")
        );
        assert!(doc.select("main").text().contains("You advanced the todo"));
        assert!(doc.select("input[type=hidden][name=next]").exists());
        assert_eq!(seq, b.store.head_seq());
        assert!(
            b.get(path)
                .await
                .select(&row_selector)
                .select(".badge")
                .text()
                .contains(new)
        );
        if new == "Done" {
            let mut fresh = form;
            fresh.set(
                "hash",
                0,
                &ops::load_item(&b.store, &id).unwrap().1.to_string(),
            );
            let page = Document::from(text(b.post(&fresh, 422, false).await).await);
            assert_eq!(
                page.select("[role=alert]").text().as_ref(),
                "all stages of this todo are already done"
            );
            assert!(page.select("input[name=next][type=hidden]").exists());
            assert!(!page.select("main button").exists());
        }
    }
}
