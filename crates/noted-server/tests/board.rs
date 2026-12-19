//! Classification and the completed-card window of the board.
use noted_server as server;
pub mod dashboard_forms;
use axum::{
    body::{Body, to_bytes},
    http::Request,
};
use dashboard_forms::{Browser, Form, text};
use dom_query::Document;
use noted_core::{
    DocPath, Expect, Hash, Index, ItemId, Store, TodoState, limits,
    ops::{self, CardSlot},
};
use noted_server::{
    AppState, ServeConfig,
    pages::layout::{WorkState, work_state},
    router,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};
use tower::ServiceExt;

const CHAPTER: &str = "01M9FFQXW3BXVFA0N05TY65W3N";
const LOVELACE: &str = "01M9SY6DNVZS8JAG15ZS5YMNRZ";
const MAINTENANCE: &str = "01M8S1XAQ5Y1WSVDHG0MDZ67K9";

fn copy_dir(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for file in src.read_dir().unwrap() {
        let file = file.unwrap();
        let target = dst.join(file.file_name());
        if file.file_type().unwrap().is_dir() {
            copy_dir(&file.path(), &target);
        } else {
            fs::copy(file.path(), target).unwrap();
        }
    }
}

#[tokio::test]
async fn board_scroll_region_is_a_named_tab_stop_with_keyboard_instructions() {
    let b = initialized().await;
    let page = b.get("/board").await;
    let region = page.select(".board-columns[data-board][tabindex='0'][role=region]");
    assert_eq!(region.attr("aria-label").as_deref(), Some("Board columns"));
    assert!(region.select("[data-column]").exists());
    let hint_id = region.attr("aria-describedby").unwrap();
    let hint = page.select(&format!("#{hint_id}")).text();
    assert!(hint.contains("scroll sideways") && hint.contains("arrow keys"));
}

#[tokio::test]
async fn fixture_board_is_independent_of_workflow() {
    let dir = tempfile::tempdir().unwrap();
    copy_dir(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/store-v12"),
        dir.path(),
    );
    let store = Store::open(dir.path()).unwrap();
    let page = get_page(&store, "/board").await;
    assert_eq!(
        page.select("[data-board][data-live] [data-column]")
            .iter()
            .map(|c| c.attr("data-column").unwrap().to_string())
            .collect::<Vec<_>>(),
        ["", "todo", "doing", "blocked", "done"]
    );
    assert_eq!(
        page.select(".column-count")
            .iter()
            .map(|c| c.text().to_string())
            .collect::<Vec<_>>(),
        ["1", "1", "2", "1", "0"]
    );
    for label in ["todo", "doing", "blocked", "done"] {
        assert!(
            page.select(&format!(".column-head a.label[href='/labels/{label}']"))
                .exists()
        );
    }
    for (column, id, badge) in [
        ("todo", "01M8RQKZA00000000000000008", "Cancelled"),
        ("done", "01M8RQKYAR0000000000000007", "Done"),
    ] {
        let half = page.select(&format!("details[data-closed='{column}']:not([open])"));
        assert_eq!(half.select("summary").first().text().as_ref(), "Closed (1)");
        let card = half.select(&format!("[data-card='{id}'][data-hash]"));
        assert!(card.select(".badge").text().contains(badge));
        assert!(card.select("[data-card-form]").exists());
        assert!(!card.select("button[name=slot]").exists());
    }
    assert_eq!(
        page.select("[data-column=doing] h2")
            .iter()
            .map(|el| el.text().to_string())
            .collect::<Vec<_>>(),
        ["Onboard new user: A. Lovelace", "Rebuild the login node"]
    );
    let card = page.select("[data-card='01M8RQKSEG0000000000000002']");
    assert!(card.select("a[href='/labels/hpc']").exists());
    assert!(!card.select("a[href='/labels/doing']").exists());
    assert!(!page.select("[data-board] [data-advance-form]").exists());
    assert!(
        !page
            .select("main")
            .text()
            .contains("cancelled todos are not shown")
    );
    assert!(
        page.select("[data-card='01M8RQKVD00000000000000004']")
            .text()
            .contains("waiting for Test")
    );
    let todos = get_page(&store, "/todos").await;
    let waiting = todos.select("[data-item='01M8RQKVD00000000000000004']");
    assert!(waiting.text().contains("waiting for Test"));
    assert!(!waiting.select("[data-advance-form]").exists());
}

fn snapshot(store: &Store) -> (u64, BTreeMap<DocPath, Hash>) {
    (
        store.head_seq(),
        store.list().unwrap().into_iter().collect(),
    )
}

fn writes(store: &Store, before: (u64, BTreeMap<DocPath, Hash>), expected: &[DocPath]) {
    let (seq, after) = snapshot(store);
    let changed: BTreeSet<_> = before
        .1
        .keys()
        .chain(after.keys())
        .filter(|p| before.1.get(*p) != after.get(*p))
        .cloned()
        .collect();
    let paths: BTreeSet<_> = expected.iter().cloned().collect();
    assert_eq!(changed, paths);
    assert_eq!(seq - before.0, expected.len() as u64);
    assert_eq!(
        store
            .changes_since(before.0, usize::MAX)
            .unwrap()
            .changes
            .into_iter()
            .map(|c| c.path)
            .collect::<BTreeSet<_>>(),
        paths
    );
}

async fn refused(b: &Browser, form: &Form, status: u16) -> Document {
    let before = snapshot(&b.store);
    let page = Document::from(text(b.post(form, status, false).await).await);
    writes(&b.store, before, &[]);
    page
}

fn field<'a>(f: &'a Form, name: &str) -> &'a str {
    &f.fields.iter().find(|(k, _)| k == name).unwrap().1
}
fn card_form(doc: &Document, id: &str, button: &str) -> Form {
    Form::read(doc.select(&format!("[data-card='{id}']")), button)
}
fn to(doc: &Document, id: &str, column: &str) -> Form {
    card_form(doc, id, &format!("button[name=column][value='{column}']"))
}

async fn initialized() -> Browser {
    let b = Browser::new().await;
    let doc = b.get("/board").await;
    let init = Form::read(doc.select("main"), "form[action='/board/init'] button");
    assert_eq!(
        field(&init, "hash"),
        ops::load_config(&b.store).unwrap().1.to_string()
    );
    b.post(&init, 303, false).await;
    refused(&b, &init, 409).await;
    b
}

#[tokio::test]
async fn native_routes_require_a_session_and_csrf() {
    let b = Browser::new().await;
    for path in [
        format!("/items/{CHAPTER}/card"),
        "/board/init".into(),
        "/board/columns".into(),
    ] {
        let before = snapshot(&b.store);
        let response = b
            .app
            .clone()
            .oneshot(
                Request::post(&path)
                    .header("host", "localhost")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), 401);
        let missing = Form {
            action: path,
            fields: Vec::new(),
        };
        let response = b.post(&missing, 403, false).await;
        assert_eq!(response.headers()["cache-control"], "no-store");
        writes(&b.store, before, &[]);
    }
}

#[tokio::test]
async fn move_and_undo_an_unranked_open_card() {
    let b = Browser::new().await;
    ops::set_columns(&b.store, &["queue".into()], Expect::Any, "fixture").unwrap();
    let id = CHAPTER.parse().unwrap();
    let paths = [DocPath::item(&id), DocPath::events(&id)];
    let page = b.get("/board").await;
    assert!(
        page.select("[data-column-menu=''] [data-pop]")
            .text()
            .contains("Place unsorted todos by their state")
    );
    assert_eq!(
        page.select("[data-column-menu=''] form[action='/board/init'] button")
            .text()
            .as_ref(),
        "Place"
    );
    let form = to(&page, CHAPTER, "queue");
    let before = snapshot(&b.store);
    let moved = b.post(&form, 303, false).await;
    writes(&b.store, before, &paths);
    let undo = Form::read(
        b.get(moved.headers()["location"].to_str().unwrap())
            .await
            .select("[data-move-message] [data-toast]"),
        "button",
    );
    assert_eq!(field(&undo, "rank"), "");
    assert_eq!(field(&undo, "column"), "");
    let before = snapshot(&b.store);
    let answer: serde_json::Value =
        serde_json::from_str(&text(b.post(&undo, 200, true).await).await).unwrap();
    writes(&b.store, before, &paths);
    assert!(answer["column"].is_null());
    let item = ops::load_item(&b.store, &id).unwrap().0;
    assert!(item.todo.unwrap().rank.is_none());
    assert!(!item.tags.contains(&"queue".into()));
}

#[tokio::test]
async fn invalid_placement_and_invalid_return_paths_write_nothing() {
    let b = initialized().await;
    let form = to(&b.get("/board").await, CHAPTER, "doing");
    for (field, value, status) in [
        ("slot", "unknown", 422),
        ("slot", "before", 422),
        ("column", "missing", 422),
        ("hash", "bad", 422),
        ("next", "//elsewhere.invalid", 400),
    ] {
        let mut bad = form.clone();
        bad.set(field, 0, value);
        refused(&b, &bad, status).await;
    }
    let mut bad = form.clone();
    bad.set("slot", 0, "rank");
    bad.fields.push(("rank".into(), "bad rank".into()));
    refused(&b, &bad, 422).await;
    let note: ItemId = "01M6DPMPN23TA05G041K85P5Y0".parse().unwrap();
    let mut bad = form;
    bad.action = format!("/items/{note}/card");
    bad.set(
        "hash",
        0,
        &ops::load_item(&b.store, &note).unwrap().1.to_string(),
    );
    refused(&b, &bad, 422).await;
    bad.action = format!("/items/{}/card", ItemId::generate());
    refused(&b, &bad, 404).await;
}

fn external_move(store: &Store, id: &str, column: &str, slot: CardSlot) {
    let seq = store.head_seq();
    let index = Index::build(store).unwrap();
    let id = id.parse().unwrap();
    let marker = ops::load_config(store).unwrap().1;
    ops::move_card(
        store,
        &index,
        seq,
        &id,
        Some(column),
        slot,
        Expect::Hash(index.get(&id).unwrap().hash),
        &marker,
        "other",
    )
    .unwrap();
}

fn rename(store: &Store, id: &str, title: &str) {
    ops::update_item(
        store,
        &id.parse().unwrap(),
        ops::ItemPatch {
            title: Some(title.into()),
            ..Default::default()
        },
        Expect::Any,
        "other",
    )
    .unwrap();
}

#[tokio::test]
async fn moves_check_only_the_shown_card_config_and_anchor_membership() {
    let b = initialized().await;
    let page = b.get("/board").await;
    let first = to(&page, CHAPTER, "doing");
    rename(&b.store, CHAPTER, "Revised chapter");
    refused(&b, &first, 409).await;
    let form = to(&b.get("/board").await, CHAPTER, "doing");
    let (cfg, hash) = ops::load_config(&b.store).unwrap();
    assert_eq!(field(&form, "config"), hash.to_string());
    let mut cols = cfg.board.columns;
    cols.push("extra".into());
    ops::set_columns(&b.store, &cols, Expect::Hash(hash), "other").unwrap();
    refused(&b, &form, 409).await;
    let page = b.get("/board").await;
    let ids = page
        .select("[data-column=doing] [data-card]")
        .iter()
        .map(|e| e.attr("data-card").unwrap().to_string())
        .collect::<Vec<_>>();
    let form = card_form(&page, &ids[0], "button[value=after]");
    assert_eq!(field(&form, "anchor"), ids[1]);
    external_move(&b.store, &ids[1], "blocked", CardSlot::End);
    refused(&b, &form, 409).await;
    external_move(&b.store, &ids[1], "doing", CardSlot::End);
    let form = card_form(&b.get("/board").await, &ids[0], "button[value=after]");
    rename(&b.store, &ids[1], "New anchor title");
    let before = snapshot(&b.store);
    b.post(&form, 303, false).await;
    let id = ids[0].parse().unwrap();
    writes(&b.store, before, &[DocPath::item(&id)]);
    let page = b.get("/board").await;
    let up = card_form(&page, &ids[0], "button[value=before]");
    assert_eq!(field(&up, "anchor"), ids[1]);
    let before = snapshot(&b.store);
    b.post(&up, 303, false).await;
    writes(&b.store, before, &[DocPath::item(&id)]);
}

#[tokio::test]
async fn receipt_restores_the_shown_rank_and_cannot_undo_another_move() {
    let b = initialized().await;
    let id = CHAPTER.parse().unwrap();
    let before_item = ops::load_item(&b.store, &id).unwrap().0;
    let todo = before_item.todo.unwrap();
    let rank = todo.rank.unwrap().to_string();
    let form = to(&b.get("/board?q=chapter").await, CHAPTER, "blocked");
    let before = snapshot(&b.store);
    let response = b.post(&form, 303, false).await;
    let paths = [DocPath::item(&id), DocPath::events(&id)];
    writes(&b.store, before, &paths);
    let url = response.headers()["location"].to_str().unwrap();
    let (moved, hash) = ops::load_item(&b.store, &id).unwrap();
    assert_eq!(moved.todo.unwrap().stages, todo.stages);
    let query: BTreeMap<_, _> =
        url::form_urlencoded::parse(url.split_once('?').unwrap().1.as_bytes()).collect();
    for (field, value) in [
        ("moved", CHAPTER),
        ("hash", &hash.to_string()),
        ("from", "todo"),
        ("was", &rank),
        ("q", "chapter"),
    ] {
        assert_eq!(query[field], value);
    }
    let page = b.get(url).await;
    assert!(
        page.select("[data-move-message] [data-toast]")
            .text()
            .starts_with(&format!("Moved {} to blocked", before_item.title))
    );
    let undo = Form::read(page.select("[data-move-message] [data-toast]"), "button");
    assert_eq!(field(&undo, "hash"), hash.to_string());
    assert_eq!(field(&undo, "next"), "/board?q=chapter");
    let before = snapshot(&b.store);
    b.post(&undo, 303, false).await;
    writes(&b.store, before, &paths);
    let restored = ops::load_item(&b.store, &id).unwrap().0;
    assert_eq!(restored.tags, before_item.tags);
    assert_eq!(restored.todo.unwrap().rank.unwrap().to_string(), rank);
    let response = b
        .post(&to(&b.get("/board").await, CHAPTER, "doing"), 303, false)
        .await;
    let url = response.headers()["location"].to_str().unwrap();
    let undo = Form::read(
        b.get(url).await.select("[data-move-message] [data-toast]"),
        "button",
    );
    external_move(&b.store, CHAPTER, "done", CardSlot::Top);
    for page in [refused(&b, &undo, 409).await, b.get(url).await] {
        let msg = page.select("[data-move-message] [data-toast]");
        assert!(
            msg.text()
                .contains(&format!("{} has changed since the move", before_item.title))
        );
        assert!(!msg.text().contains("Moved "));
        assert!(!msg.select("form").exists());
    }
    ops::delete_item(
        &b.store,
        &Index::build(&b.store).unwrap(),
        &id,
        ops::DeleteMode::Subtree,
        "other",
    )
    .unwrap();
    let before = snapshot(&b.store);
    let gone = b.get(url).await;
    let msg = gone.select("[data-move-message] [data-toast]");
    assert_eq!(
        msg.text().as_ref(),
        format!("{id} has changed since the move")
    );
    assert!(!msg.select("form").exists());
    writes(&b.store, before, &[]);
}

#[tokio::test]
async fn native_move_and_undo_redirect_keep_submitted_query_and_fragment() {
    let b = initialized().await;
    let path = "/board?q=Onboard";
    let mut form = to(&b.get(path).await, LOVELACE, "blocked");
    let id = LOVELACE.parse().unwrap();
    for (slot, from) in [("top", "doing"), ("rank", "blocked")] {
        assert_eq!(field(&form, "slot"), slot);
        let old_rank = ops::load_item(&b.store, &id)
            .unwrap()
            .0
            .todo
            .unwrap()
            .rank
            .unwrap()
            .to_string();
        form.set("next", 0, "/board?q=Onboard#example");
        let before = snapshot(&b.store);
        let response = b.post(&form, 303, false).await;
        writes(
            &b.store,
            before,
            &[DocPath::item(&id), DocPath::events(&id)],
        );
        let (request, fragment) = response.headers()["location"]
            .to_str()
            .unwrap()
            .split_once('#')
            .unwrap();
        assert_eq!(fragment, "example");
        let (route, query) = request.split_once('?').unwrap();
        assert_eq!(route, "/board");
        let pairs: BTreeMap<_, _> = url::form_urlencoded::parse(query.as_bytes()).collect();
        assert_eq!(pairs["q"], "Onboard");
        assert_eq!(pairs["moved"], LOVELACE);
        assert_eq!(
            pairs["hash"],
            ops::load_item(&b.store, &id).unwrap().1.to_string()
        );
        assert_eq!(pairs["from"], from);
        assert_eq!(pairs["was"], old_rank);
        let page = b.get(request).await;
        form = Form::read(page.select("[data-move-message] [data-toast]"), "button");
    }
}

#[tokio::test]
async fn empty_column_top_end_closed_move_and_absent_rank() {
    let b = initialized().await;
    let page = b.get("/board").await;
    let mut add = Form::read(page.select("main"), "button[value=add]");
    put(&mut add, "column", "");
    put(&mut add, "new", "queue");
    b.post(&add, 303, false).await;
    for (id, slot, n) in [
        (CHAPTER, "top", 0),
        (LOVELACE, "top", 0),
        (MAINTENANCE, "end", 2),
    ] {
        let form = to(&b.get("/board").await, id, "queue");
        let mut form = form;
        form.set("slot", 0, slot);
        let before = snapshot(&b.store);
        let json: serde_json::Value =
            serde_json::from_str(&text(b.post(&form, 200, true).await).await).unwrap();
        let item = id.parse().unwrap();
        writes(
            &b.store,
            before,
            &[DocPath::item(&item), DocPath::events(&item)],
        );
        assert_eq!(
            json["hash"],
            ops::load_item(&b.store, &item).unwrap().1.to_string()
        );
        assert_eq!(json["column"], "queue");
        assert_eq!(json["from"], if id == CHAPTER { "todo" } else { "doing" });
        assert!(json["was"].is_string());
        assert_eq!(
            b.get("/board")
                .await
                .select("[data-column=queue] [data-card]")
                .iter()
                .nth(n)
                .unwrap()
                .attr("data-card")
                .as_deref(),
            Some(id)
        );
    }
    // Done has a rank assigned at setup; cancelled is Unsorted with no rank.
    for (id, ranked) in [
        ("01M7Q2QA2TPJ05ZW666J0EXH48", true),
        ("01M8XTP8BSYMGJHS4EQ884F7XP", false),
    ] {
        let item = id.parse().unwrap();
        let old = ops::load_item(&b.store, &item).unwrap().0;
        let rank = old.todo.as_ref().unwrap().rank.clone();
        assert_eq!(rank.is_some(), ranked);
        let before = snapshot(&b.store);
        let response = b
            .post(&to(&b.get("/board").await, id, "queue"), 303, false)
            .await;
        writes(
            &b.store,
            before,
            &[DocPath::item(&item), DocPath::events(&item)],
        );
        assert_eq!(ops::load_item(&b.store, &item).unwrap().0.todo, old.todo);
        let page = b
            .get(response.headers()["location"].to_str().unwrap())
            .await;
        assert!(
            page.select(&format!("[data-closed=queue] [data-card='{id}']"))
                .exists()
        );
        let undo = Form::read(page.select("[data-move-message] [data-toast]"), "button");
        assert_eq!(
            field(&undo, "rank"),
            rank.map(|r| r.to_string()).unwrap_or_default()
        );
        assert_eq!(field(&undo, "column"), if ranked { "done" } else { "" });
        b.post(&undo, 303, false).await;
        assert_eq!(ops::load_item(&b.store, &item).unwrap().0.tags, old.tags);
    }
}

#[tokio::test]
async fn no_rank_reports_both_neighbors_without_writes() {
    let b = initialized().await;
    let rank = Some("U".parse().unwrap());
    for id in [MAINTENANCE, CHAPTER] {
        external_move(&b.store, id, "todo", CardSlot::Rank(rank.clone()));
    }
    let mut drop = to(&b.get("/board").await, LOVELACE, "todo");
    drop.set("slot", 0, "after");
    drop.fields.push(("anchor".into(), MAINTENANCE.into()));
    let before = snapshot(&b.store);
    let page = Document::from(text(b.post(&drop, 422, true).await).await);
    writes(&b.store, before, &[]);
    assert!(
        page.select("[data-move-message] [data-toast]")
            .text()
            .contains(&format!(
                "no place between {MAINTENANCE} and {CHAPTER}; move {CHAPTER} further down first"
            ))
    );
}

/// Sets the field `name` of a form read from the page to one value: a picker's boxes all carry
/// the name, and the browser posts only the ticked one.
fn put(form: &mut Form, name: &str, value: &str) {
    form.fields.retain(|(k, _)| k != name);
    form.fields.push((name.into(), value.into()));
}

#[tokio::test]
async fn columns_round_trip_and_refusals() {
    let b = initialized().await;
    let page = b.get("/board").await;
    let add = Form::read(page.select("main"), "button[value=add]");
    assert!(
        page.select(".add-column [data-pick] input[name=column][value=hpc]")
            .exists()
    );
    assert_eq!(
        field(&add, "hash"),
        ops::load_config(&b.store).unwrap().1.to_string()
    );
    let mut draft = add.clone();
    put(&mut draft, "column", "");
    for bad in ["BAD NAME", "todo"] {
        put(&mut draft, "new", bad);
        let page = refused(&b, &draft, 422).await;
        assert_eq!(
            page.select("[data-unsaved] input[name=new]")
                .attr("value")
                .as_deref(),
            Some(bad)
        );
        assert!(page.select("[data-add-column] [data-pop][open]").exists());
    }
    put(&mut draft, "new", "queue");
    let before = snapshot(&b.store);
    b.post(&draft, 303, false).await;
    writes(&b.store, before, &[DocPath::config()]);
    refused(&b, &draft, 409).await;
    let edit = |page: &Document, action: &str| {
        Form::read(
            page.select("main"),
            &format!("form:has(input[value=queue]) button[value='{action}']"),
        )
    };
    for action in ["left", "right", "remove"] {
        let page = b.get("/board").await;
        let form = edit(&page, action);
        let before = snapshot(&b.store);
        b.post(&form, 303, false).await;
        writes(&b.store, before, &[DocPath::config()]);
        let cols = b.store.config().unwrap().board.columns;
        assert_eq!(
            cols.iter().position(|c| c == "queue"),
            match action {
                "left" => Some(3),
                "right" => Some(4),
                _ => None,
            }
        );
    }
    let mut unknown = Form::read(b.get("/board").await.select("main"), "button[value=remove]");
    unknown.set("column", 0, "missing");
    refused(&b, &unknown, 422).await;
    let cols = (0..limits::MAX_BOARD_COLUMNS)
        .map(|i| format!("c{i}"))
        .collect::<Vec<_>>();
    ops::set_columns(&b.store, &cols, Expect::Any, "other").unwrap();
    let mut extra = Form::read(b.get("/board").await.select("main"), "button[value=add]");
    put(&mut extra, "column", "");
    put(&mut extra, "new", "extra");
    refused(&b, &extra, 422).await;
}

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
async fn halves_have_independent_limits_and_closed_order() {
    let (_dir, store) = done_store(1);
    let id = Index::build(&store).unwrap().entries()[0].id;
    let mut item = ops::load_item(&store, &id).unwrap().0;
    ops::set_columns(&store, &["finished".into()], Expect::Any, "fixture").unwrap();
    for (label, open, extra) in [
        (None, true, 1),
        (None, false, 2),
        (Some("finished"), true, 3),
        (Some("finished"), false, 4),
    ] {
        let count = limits::BOARD_COLUMN_CARDS + extra;
        for n in 0..count {
            // Include the seed doc in the Unsorted closed half.
            if label.is_none() && !open && n == 0 {
                continue;
            }
            item.id = ItemId::generate();
            item.tags = label.into_iter().map(String::from).collect();
            item.title = format!("Card {n:03}");
            item.updated = jiff::Timestamp::from_second(1_800_000_000 + n as i64).unwrap();
            let todo = item.todo.as_mut().unwrap();
            todo.state = if open {
                TodoState::Open
            } else {
                TodoState::Done
            };
            todo.stages[0].status = if open {
                noted_core::StageStatus::NotStarted
            } else {
                noted_core::StageStatus::Done
            };
            store
                .write(
                    &DocPath::item(&item.id),
                    &item.to_bytes(),
                    Expect::Absent,
                    "fixture",
                )
                .unwrap();
        }
    }
    let page = get_page(&store, "/board").await;
    for (section, extra, linked) in [
        ("[data-column='']", 1, false),
        ("[data-closed='']", 2, false),
        ("[data-column=finished]", 3, true),
        ("[data-closed=finished]", 4, true),
    ] {
        let half = page.select(section);
        assert_eq!(half.select("article").length(), limits::BOARD_COLUMN_CARDS);
        let more = format!("{extra} more");
        assert!(half.text().contains(&more));
        assert_eq!(
            half.select("a").iter().any(|a| a.text().as_ref() == more
                && a.attr("href").as_deref() == Some("/labels/finished")),
            linked
        );
        if section.contains("closed") {
            let titles = half
                .select("article h2 a")
                .iter()
                .map(|a| a.text().to_string())
                .collect::<Vec<_>>();
            assert_eq!(
                titles,
                (extra..limits::BOARD_COLUMN_CARDS + extra)
                    .rev()
                    .map(|n| format!("Card {n:03}"))
                    .collect::<Vec<_>>()
            );
        }
    }
}

async fn get_page(store: &Store, path: &str) -> Document {
    let app = router(
        AppState::new(&ServeConfig {
            store: store.clone(),
            bind: "127.0.0.1:0".into(),
            config: Default::default(),
            allow_hosts: vec![],
            open_browser: false,
        })
        .unwrap(),
    );
    let response = app
        .oneshot(
            Request::get(path)
                .header("host", "localhost")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(
        response.headers()["content-security-policy"],
        "default-src 'self'"
    );
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let page = Document::from(std::str::from_utf8(&bytes).unwrap());
    assert!(!page.select("[style], script:not([src])").exists());
    for node in page.select("[src],link[rel=stylesheet]").iter() {
        let url = node.attr("src").or_else(|| node.attr("href")).unwrap();
        assert!(url.starts_with('/') && !url.starts_with("//"));
    }
    page
}

#[tokio::test]
async fn board_columns_metadata_filters_and_options() {
    let browser = Browser::new().await;
    let page = browser.get("/board").await;
    assert!(
        page.select("main")
            .text()
            .contains("This board has no columns yet")
    );
    assert_eq!(page.select("[data-column=''] article").length(), 4);
    assert_eq!(page.select("[data-closed=''] article").length(), 2);
    let lovelace = page.select("article[data-card='01M9SY6DNVZS8JAG15ZS5YMNRZ']");
    assert_eq!(lovelace.select("progress").length(), 1);
    assert!(lovelace.select(".badge").text().contains("In progress"));
    assert!(!lovelace.select(".kind,[data-advance-form]").exists());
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
