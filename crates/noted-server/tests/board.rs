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
            page.select(&format!(".column-tools a.label[href='/labels/{label}']"))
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
    let todos = get_page(&store, "/items?kind=todo&state=open&sort=due").await;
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
    let (address, fragment) = url.split_once('#').expect("the address ends at the card");
    assert_eq!(fragment, format!("card-{CHAPTER}"));
    let (moved, hash) = ops::load_item(&b.store, &id).unwrap();
    assert_eq!(moved.todo.unwrap().stages, todo.stages);
    let query: BTreeMap<_, _> =
        url::form_urlencoded::parse(address.split_once('?').unwrap().1.as_bytes()).collect();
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
        page.select(&format!("[data-column=blocked] article#card-{CHAPTER}"))
            .exists(),
        "the fragment names the moved card in its new column"
    );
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
    // The Items page has a label picker and a workflow chip in place of the two selects (D40).
    let items = browser.get("/items?kind=todo&state=open&sort=due").await;
    assert!(
        items
            .select("form[data-filter] [data-pick=label] input[name=label]")
            .exists()
    );
    assert!(
        !items
            .select("select[name=workflow], select[name=tag]")
            .exists()
    );
    for route in ["/board"] {
        let page = browser.get(route).await;
        for (name, expected) in [
            (
                "tag",
                vec!["", "hpc", "maintenance", "onboarding", "reading", "slurm"],
            ),
            ("workflow", vec!["", "new-user-account", "simple"]),
        ] {
            let values = page
                .select(&format!(
                    "form.board-filters [data-pick={name}] input[type=radio][name={name}]"
                ))
                .iter()
                .map(|o| o.attr("value").unwrap().to_string())
                .collect::<Vec<_>>();
            assert_eq!(values, expected);
            assert!(!page.select(&format!("select[name={name}]")).exists());
        }
    }
    let list = browser
        .get("/items?q=lovelace&kind=todo&state=open&sort=due")
        .await;
    assert_eq!(list.select("article").length(), 1);
    assert_eq!(list.select("article progress").length(), 1);
    assert!(list.select("article .badge").exists());
    assert!(list.select("article").text().contains("1/4"));
    assert!(!list.select("select[name=status]").exists());
}

fn columns_of(b: &Browser) -> Vec<String> {
    b.store.config().unwrap().board.columns
}

fn config_hash(b: &Browser) -> Hash {
    ops::load_config(&b.store).unwrap().1
}

/// A form that a script would post to `/board/columns`: the token and the `hash` of the page
/// and the fields given, and nothing else.
fn script_form(page: &Document, fields: &[(&str, &str)]) -> Form {
    let add = Form::read(page.select("main"), "button[value=add]");
    let mut form = Form {
        action: add.action.clone(),
        fields: ["csrf", "hash"]
            .iter()
            .map(|name| (name.to_string(), field(&add, name).to_string()))
            .collect(),
    };
    form.fields
        .extend(fields.iter().map(|(k, v)| (k.to_string(), v.to_string())));
    form
}

#[tokio::test]
async fn change_takes_the_picked_label_or_the_typed_name_and_never_both() {
    let b = initialized().await;
    let page = b.get("/board").await;
    let picker =
        page.select("[data-column-menu=doing] form:has(button[value=change]) input[name=to]");
    assert!(picker.exists());
    assert!(
        picker
            .iter()
            .all(|i| i.attr("type").as_deref() == Some("radio")),
        "the picker's radios are the only inputs named `to` in the form"
    );
    let change = Form::read(
        page.select("[data-column-menu=doing]"),
        "button[value=change]",
    );
    assert_eq!(field(&change, "hash"), config_hash(&b).to_string());
    assert_eq!(field(&change, "column"), "doing");

    let mut both = change.clone();
    put(&mut both, "to", "hpc");
    put(&mut both, "new", "queue");
    let page = refused(&b, &both, 422).await;
    let menu = page.select("[data-column-menu=doing]");
    assert!(menu.select("[data-pop][open]").exists());
    assert_eq!(
        menu.select("form[data-unsaved] input[name=new]")
            .attr("value")
            .as_deref(),
        Some("queue")
    );
    assert!(
        menu.select("input[name=to][value=hpc][checked]").exists(),
        "the picked label is still ticked"
    );
    let mut neither = change.clone();
    put(&mut neither, "to", "");
    put(&mut neither, "new", "");
    refused(&b, &neither, 422).await;
    let mut taken = change.clone();
    put(&mut taken, "to", "done");
    put(&mut taken, "new", "");
    let page = refused(&b, &taken, 422).await;
    assert!(
        page.select("[data-move-message] [data-toast]")
            .text()
            .contains("done is already a column")
    );
    let mut bad = change.clone();
    put(&mut bad, "to", "");
    put(&mut bad, "new", "BAD NAME");
    let page = refused(&b, &bad, 422).await;
    assert!(
        page.select("[data-move-message] [data-toast]")
            .text()
            .contains("lowercase letters")
    );
    assert_eq!(
        page.select("[data-column-menu=doing] form[data-unsaved] input[name=new]")
            .attr("value")
            .as_deref(),
        Some("BAD NAME")
    );

    let mut pick = change.clone();
    put(&mut pick, "to", "hpc");
    put(&mut pick, "new", "");
    let before = snapshot(&b.store);
    b.post(&pick, 303, false).await;
    writes(&b.store, before, &[DocPath::config()]);
    assert_eq!(columns_of(&b), ["todo", "hpc", "blocked", "done"]);

    let page = b.get("/board").await;
    let mut typed = Form::read(
        page.select("[data-column-menu=hpc]"),
        "button[value=change]",
    );
    put(&mut typed, "to", "");
    put(&mut typed, "new", "queue");
    let before = snapshot(&b.store);
    b.post(&typed, 303, false).await;
    writes(&b.store, before, &[DocPath::config()]);
    assert_eq!(columns_of(&b), ["todo", "queue", "blocked", "done"]);
}

#[tokio::test]
async fn a_stale_column_form_is_409_with_its_menu_open_and_the_typed_value() {
    let b = initialized().await;
    let page = b.get("/board").await;
    let mut rename = Form::read(
        page.select("[data-column-menu=doing]"),
        "button[value=rename]",
    );
    put(&mut rename, "to", "wip");
    let mut change = Form::read(
        page.select("[data-column-menu=doing]"),
        "button[value=change]",
    );
    put(&mut change, "to", "");
    put(&mut change, "new", "queue");
    let swapped: Vec<String> = ["doing", "todo", "blocked", "done"]
        .map(String::from)
        .into();
    ops::set_columns(&b.store, &swapped, Expect::Any, "other").unwrap();
    let page = refused(&b, &rename, 409).await;
    let menu = page.select("[data-column-menu=doing]");
    assert!(menu.select("[data-pop][open]").exists());
    assert!(
        menu.select("details.menu-item[open] form[data-unsaved]")
            .exists()
    );
    assert_eq!(
        menu.select("details.menu-item[open] input[name=to]")
            .attr("value")
            .as_deref(),
        Some("wip")
    );
    let page = refused(&b, &change, 409).await;
    assert_eq!(
        page.select("[data-column-menu=doing] form[data-unsaved] input[name=new]")
            .attr("value")
            .as_deref(),
        Some("queue")
    );
    assert_eq!(columns_of(&b), swapped);
    let toast = page.select("[data-move-message] [data-toast]");
    assert!(
        !toast.text().trim().is_empty(),
        "the refusal is in the toast"
    );
    assert!(!toast.select("form").exists(), "and has no Undo");
}

/// The refusal text of the page, as one line.
fn said(page: &Document) -> String {
    page.select("[data-move-message] [data-toast]")
        .text()
        .trim()
        .to_string()
}

#[tokio::test]
async fn refusals_are_plain_sentences_without_a_file_name_or_a_form_key() {
    let b = initialized().await;
    let page = b.get("/board").await;
    let menu = |column: &str, action: &str| {
        Form::read(
            page.select(&format!("[data-column-menu={column}]")),
            &format!("button[value={action}]"),
        )
    };
    let mut first = menu("todo", "remove");
    put(&mut first, "action", "left");
    let mut last = menu("done", "remove");
    put(&mut last, "action", "right");
    let mut nameless = menu("done", "remove");
    put(&mut nameless, "column", "");
    let mut taken = menu("todo", "change");
    put(&mut taken, "to", "done");
    let mut change = menu("doing", "change");
    put(&mut change, "to", "");
    put(&mut change, "new", "queue");
    let card = to(&page, CHAPTER, "blocked");
    let mut more = Form::read(page.select("main"), "button[value=add]");
    put(&mut more, "column", "");
    put(&mut more, "new", "extra");

    for (form, sentence) in [
        (&first, "the column is already the first"),
        (&last, "the column is already the last"),
        (&nameless, "choose a column"),
        (&taken, "done is already a column"),
    ] {
        assert_eq!(said(&refused(&b, form, 422).await), sentence);
    }

    let swapped: Vec<String> = ["doing", "todo", "blocked", "done"]
        .map(String::from)
        .into();
    ops::set_columns(&b.store, &swapped, Expect::Any, "other").unwrap();
    let columns_changed = "the board's columns changed since this page was drawn; reload";
    assert_eq!(said(&refused(&b, &change, 409).await), columns_changed);
    assert_eq!(said(&refused(&b, &card, 409).await), columns_changed);

    let fresh = b.get("/board").await;
    let card = to(&fresh, CHAPTER, "blocked");
    external_move(&b.store, CHAPTER, "done", CardSlot::Top);
    assert_eq!(
        said(&refused(&b, &card, 409).await),
        "a card changed since this page was drawn; reload"
    );

    let full = (0..limits::MAX_BOARD_COLUMNS)
        .map(|i| format!("c{i}"))
        .collect::<Vec<_>>();
    ops::set_columns(&b.store, &full, Expect::Any, "other").unwrap();
    put(
        &mut more,
        "hash",
        &ops::load_config(&b.store).unwrap().1.to_string(),
    );
    assert_eq!(
        said(&refused(&b, &more, 422).await),
        format!("a board has at most {} columns", limits::MAX_BOARD_COLUMNS)
    );
}

#[tokio::test]
async fn a_receipt_whose_origin_column_is_gone_offers_no_undo() {
    let b = initialized().await;
    let form = to(&b.get("/board").await, CHAPTER, "blocked");
    let response = b.post(&form, 303, false).await;
    let url = response.headers()["location"].to_str().unwrap().to_owned();
    fn toast(page: &Document) -> dom_query::Selection<'_> {
        page.select("[data-move-message] [data-toast]")
    }
    let page = b.get(&url).await;
    assert!(
        toast(&page).select("form button").exists(),
        "Undo while the column is there"
    );
    let without: Vec<String> = ["doing", "blocked", "done"].map(String::from).into();
    ops::set_columns(&b.store, &without, Expect::Any, "other").unwrap();
    let before = snapshot(&b.store);
    let page = b.get(&url).await;
    writes(&b.store, before, &[]);
    assert!(
        toast(&page).text().starts_with("Moved "),
        "the receipt is still shown"
    );
    assert!(
        !toast(&page).select("form").exists(),
        "but its Undo would be refused"
    );
}

#[tokio::test]
async fn a_count_is_read_aloud_in_the_singular_and_the_plural() {
    let b = initialized().await;
    let page = b.get("/board").await;
    let counts: Vec<_> = page
        .select(".column-count")
        .iter()
        .map(|c| {
            (
                c.text().to_string(),
                c.attr("aria-label").unwrap().to_string(),
            )
        })
        .collect();
    assert!(
        counts.contains(&("1".into(), "1 open card".into())),
        "{counts:?}"
    );
    for (count, said) in &counts {
        assert_eq!(
            said,
            &format!("{count} open card{}", if count == "1" { "" } else { "s" })
        );
    }
}

#[tokio::test]
async fn rename_shows_the_count_and_writes_each_document_once() {
    let b = initialized().await;
    let index = Index::build(&b.store).unwrap();
    let (name, count) = ["todo", "doing", "blocked", "done"]
        .iter()
        .map(|name| {
            let items = index
                .labels()
                .into_iter()
                .find(|l| l.name == *name)
                .map_or(0, |l| l.items);
            (*name, items)
        })
        .max_by_key(|(_, items)| *items)
        .unwrap();
    assert!(
        count > 1,
        "the fixture has a column that several items carry"
    );
    let page = b.get("/board").await;
    let menu = page.select(&format!("[data-column-menu={name}]"));
    assert!(
        menu.select("details.menu-item")
            .text()
            .contains(&format!("{count} items carry it"))
    );
    let mut form = Form::read(menu, "button[value=rename]");
    assert_eq!(field(&form, "hash"), config_hash(&b).to_string());
    put(&mut form, "to", "queued");
    let before = snapshot(&b.store);
    b.post(&form, 303, false).await;
    let after = snapshot(&b.store);
    let changed: BTreeSet<_> = before
        .1
        .keys()
        .chain(after.1.keys())
        .filter(|p| before.1.get(*p) != after.1.get(*p))
        .collect();
    assert_eq!(
        after.0 - before.0,
        changed.len() as u64,
        "each document is written once"
    );
    assert!(changed.contains(&DocPath::config()));
    assert!(changed.len() > count, "the items that carried it changed");
    let index = Index::build(&b.store).unwrap();
    let carried = |label: &str| {
        index
            .labels()
            .into_iter()
            .find(|l| l.name == label)
            .map_or(0, |l| l.items)
    };
    assert_eq!((carried(name), carried("queued")), (0, count));
    assert!(columns_of(&b).contains(&"queued".to_string()));
    refused(&b, &form, 409).await;

    let page = b.get("/board").await;
    let mut clash = Form::read(
        page.select("[data-column-menu=queued]"),
        "button[value=rename]",
    );
    let other = columns_of(&b).into_iter().find(|c| c != "queued").unwrap();
    put(&mut clash, "to", &other);
    let page = refused(&b, &clash, 422).await;
    let menu = page.select("[data-column-menu=queued]");
    assert!(menu.select("[data-pop][open]").exists());
    assert_eq!(
        menu.select("details.menu-item[open] input[name=to]")
            .attr("value")
            .as_deref(),
        Some(other.as_str())
    );
}

#[tokio::test]
async fn a_dragged_column_and_the_native_buttons_post_the_same_fields_and_give_the_same_bytes() {
    let native = initialized().await;
    let dragged = initialized().await;
    assert_eq!(config_hash(&native), config_hash(&dragged));
    let page = native.get("/board").await;
    let right = Form::read(
        page.select("[data-column-menu=todo]"),
        "button[value=right]",
    );
    let names: BTreeSet<&str> = right
        .fields
        .iter()
        .map(|(k, _)| k.as_str())
        .filter(|k| !k.starts_with("revision-"))
        .collect();
    assert_eq!(names, BTreeSet::from(["action", "column", "csrf", "hash"]));
    let left = Form::read(page.select("[data-column-menu=done]"), "button[value=left]");
    assert_eq!(left.action, right.action);

    for anchor in ["blocked", "done", ""] {
        let page = native.get("/board").await;
        let right = Form::read(
            page.select("[data-column-menu=todo]"),
            "button[value=right]",
        );
        native.post(&right, 303, false).await;
        let page = dragged.get("/board").await;
        let drag = script_form(
            &page,
            &[("action", "move"), ("column", "todo"), ("anchor", anchor)],
        );
        assert_eq!(drag.action, right.action);
        dragged.post(&drag, 303, false).await;
        assert_eq!(
            columns_of(&native),
            columns_of(&dragged),
            "anchor {anchor:?}"
        );
        assert_eq!(
            config_hash(&native),
            config_hash(&dragged),
            "anchor {anchor:?}"
        );
    }
    assert_eq!(columns_of(&dragged), ["doing", "blocked", "done", "todo"]);

    let page = dragged.get("/board").await;
    for fields in [
        [("action", "move"), ("column", "doing"), ("anchor", "doing")],
        [
            ("action", "move"),
            ("column", "doing"),
            ("anchor", "missing"),
        ],
        [("action", "move"), ("column", "missing"), ("anchor", "")],
        [("action", "move"), ("column", ""), ("anchor", "doing")],
        [("action", "remove"), ("column", ""), ("anchor", "")],
        [("action", "left"), ("column", ""), ("anchor", "")],
        [("action", "right"), ("column", ""), ("anchor", "")],
    ] {
        refused(&dragged, &script_form(&page, &fields), 422).await;
    }
}

#[tokio::test]
async fn unsorted_has_no_handle_and_a_menu_that_only_places_and_an_empty_board_keeps_set_up() {
    let b = Browser::new().await;
    let page = b.get("/board").await;
    let set_up = page.select("form[action='/board/init'] button");
    assert_eq!(set_up.text().trim(), "Set up the board");
    assert!(!page.select("[data-column-menu]").exists());
    assert!(!page.select("[data-column-handle]").exists());
    assert!(page.select("[data-add-column]").exists());

    let b = initialized().await;
    let page = b.get("/board").await;
    assert!(!page.select("details.board-settings").exists());
    let handles: Vec<String> = page
        .select("[data-column-handle]")
        .iter()
        .map(|h| h.attr("data-column-handle").unwrap().to_string())
        .collect();
    assert_eq!(handles, ["todo", "doing", "blocked", "done"]);
    assert!(
        page.select("[data-column-handle]")
            .iter()
            .all(|h| h.attr("hidden").is_some() && h.is("button")),
        "a handle is a button that a script shows"
    );
    assert!(
        !page.select("[data-column-menu='']").exists(),
        "nothing to place"
    );

    let rest: Vec<String> = ["doing", "blocked", "done"].map(String::from).into();
    ops::set_columns(&b.store, &rest, Expect::Any, "other").unwrap();
    let page = b.get("/board").await;
    let unsorted = page.select("[data-column-menu='']");
    assert!(unsorted.exists());
    for gone in ["left", "right", "remove", "change", "rename"] {
        assert!(!unsorted.select(&format!("button[value={gone}]")).exists());
    }
    assert!(
        unsorted
            .text()
            .contains("Place unsorted todos by their state")
    );
    let place = Form::read(unsorted, "form[action='/board/init'] button");
    assert_eq!(place.action, "/board/init");
    assert_eq!(field(&place, "hash"), config_hash(&b).to_string());
    b.post(&place, 303, false).await;
    b.get("/board").await;
}

#[tokio::test]
async fn the_filter_bar_is_a_get_form_with_the_v12_fields_and_two_pickers() {
    let b = initialized().await;
    let page = b.get("/board?q=lovelace&tag=hpc").await;
    let form = page.select("form.board-filters[method=get][action='/board']");
    assert!(form.exists());
    assert!(!form.select("select").exists(), "no select is left");
    for (name, caption, choice) in [("tag", "Label", "hpc"), ("workflow", "Workflow", "")] {
        let pop = form.select(&format!(
            ".board-filter[data-protect-focus] > details[data-pop]:has([data-pick={name}])"
        ));
        assert_eq!(pop.length(), 1, "{name} is a picker in a pop-over");
        assert!(!pop.is("[data-protect-open]"), "no form inside the panel");
        let shown = if choice.is_empty() { "Any" } else { choice };
        assert_eq!(
            pop.select("summary").text().trim(),
            format!("{caption}: {shown}")
        );
        let radios = pop.select("[data-pick] input[type=radio]");
        assert!(radios.length() > 2, "{name}: Any and the values");
        assert!(
            radios
                .iter()
                .all(|r| r.attr("name").as_deref() == Some(name))
        );
        let ticked: Vec<_> = radios
            .iter()
            .filter(|r| r.attr("checked").is_some())
            .map(|r| r.attr("value").unwrap().to_string())
            .collect();
        assert_eq!(ticked, [choice], "{name}: one box is ticked, the choice");
        assert_eq!(
            radios.iter().next().unwrap().attr("value").as_deref(),
            Some(""),
            "{name}: Any comes first"
        );
    }
    assert!(
        form.select("[data-pick=tag] .label").exists(),
        "a label is drawn as its pill"
    );
    assert_eq!(
        form.select("input[name=q]").attr("value").as_deref(),
        Some("lovelace")
    );
    assert!(
        form.select("button").exists(),
        "a button for a page without a script"
    );
    let scoped = b.get("/board?parent=01M6DPMPN23TA05G041K85P5Y0").await;
    let chip = scoped.select("a.scope-chip");
    assert!(chip.text().starts_with("In: "));
    assert_eq!(chip.attr("href").as_deref(), Some("/board"));
    assert_eq!(
        scoped
            .select("form.board-filters input[name=parent]")
            .attr("value")
            .as_deref(),
        Some("01M6DPMPN23TA05G041K85P5Y0")
    );
}

#[tokio::test]
async fn the_toast_box_is_there_from_the_load_inside_the_element_that_holds_it() {
    let b = initialized().await;
    let page = b.get("/board").await;
    let holder = page.select("[data-move-message]");
    assert_eq!(holder.length(), 1);
    assert!(
        holder.is("slot"),
        "a `slot` draws no box, so the v1.2 rule for the holder adds no bar"
    );
    let toast = holder.select("[data-toast][role=status]");
    assert_eq!(toast.length(), 1);
    assert!(
        toast.children().length() == 0,
        "empty until something is said"
    );
}

#[tokio::test]
async fn no_column_summary_holds_a_control_and_the_handle_and_label_follow_it() {
    let b = initialized().await;
    let page = b.get("/board").await;
    let heads = page.select("details.board-column > summary.column-head");
    assert_eq!(heads.length(), 5, "Unsorted and the four columns");
    assert!(
        !heads.select("a, button, input, select, textarea").exists(),
        "a summary is a button to assistive technology: nothing to press inside it"
    );
    for label in ["todo", "doing", "blocked", "done"] {
        let tools = page.select(&format!(
            "details.board-column > summary.column-head + div.column-tools[hidden]:has([data-column-handle='{label}'])"
        ));
        assert_eq!(tools.length(), 1, "{label}: the tools follow the summary");
        assert_eq!(
            tools
                .select("button[data-column-handle][value]")
                .attr("value")
                .as_deref(),
            Some(label)
        );
        assert!(
            tools
                .select(&format!("a.label[href='/labels/{label}']"))
                .exists()
        );
        assert!(
            page.select(&format!(
                "details.board-column:has(> div.column-tools [data-column-handle='{label}']) > summary .column-title .label"
            ))
            .exists(),
            "{label}: the summary still names the column"
        );
    }
    assert!(
        !page
            .select("details.board-column:has(> summary .column-title:contains('Unsorted')) .column-tools")
            .exists(),
        "Unsorted has no handle"
    );
}

#[tokio::test]
async fn the_toast_follows_the_board_outside_every_region_that_is_replaced() {
    let b = initialized().await;
    let id = CHAPTER;
    let moved = b
        .post(&to(&b.get("/board").await, id, "blocked"), 303, false)
        .await;
    let receipt = moved.headers()["location"].to_str().unwrap().to_owned();
    for url in ["/board", receipt.as_str()] {
        let page = b.get(url).await;
        assert!(
            page.select("main [data-board] + [data-move-message]")
                .exists(),
            "{url}: the holder is the next element after the board, so its Undo is the first stop after the board's controls"
        );
        assert!(
            !page.select("main [data-live] [data-move-message]").exists(),
            "{url}: a region that the live refresh replaces would take the status region away"
        );
    }
}

#[test]
fn the_toast_buttons_keep_their_width_in_the_desktop_layout() {
    let css = fs::read_to_string(assets().join("css/board.css")).unwrap();
    let desktop = css.split("@media (min-width: 900px)").nth(1).unwrap();
    let rule = desktop
        .lines()
        .find(|l| l.trim_start().starts_with(".toast form"))
        .expect("a rule for the form of the toast in the desktop block");
    assert!(
        rule.contains("flex:none") && rule.contains("white-space:nowrap"),
        "{rule}"
    );
    assert!(
        !css.split("/* desktop */")
            .next()
            .unwrap()
            .contains(".toast"),
        "the compact part is pinned and has no toast rule"
    );
}

fn assets() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("assets")
}

#[test]
fn the_toast_is_fixed_and_no_rule_makes_a_card_a_column_or_a_heading_depend_on_it() {
    let base = fs::read_to_string(assets().join("css/base.css")).unwrap();
    let toast = base
        .lines()
        .find(|l| l.starts_with(".toast {"))
        .expect("the rule of the toast");
    assert!(toast.contains("position: fixed"), "{toast}");
    for name in [
        "base",
        "board",
        "items",
        "pages",
        "labels",
        "item",
        "stages",
        "workflows",
        "tree",
    ] {
        let Ok(css) = fs::read_to_string(assets().join(format!("css/{name}.css"))) else {
            continue;
        };
        let css = css
            .split("*/")
            .map(|part| part.split("/*").next().unwrap_or_default())
            .collect::<String>();
        for rule in css.split('}') {
            let Some((selectors, _)) = rule.rsplit_once('{') else {
                continue;
            };
            // What follows the last `{` before the declarations: inside an `@media` or an
            // `@keyframes` block, the selector or the keyframe selector of this rule.
            let selectors = selectors.rsplit('{').next().unwrap_or_default();
            if !selectors.contains("toast") && !selectors.contains("data-move-message") {
                continue;
            }
            assert!(
                !selectors.contains(":has("),
                "{name}.css: {selectors} looks at what the toast holds"
            );
            // Without the arguments of `:is(..)` and `:not(..)`, whose commas are not a list.
            let mut flat = String::new();
            let mut depth = 0;
            for c in selectors.chars() {
                match c {
                    '(' => depth += 1,
                    ')' => depth -= 1,
                    _ if depth == 0 => flat.push(c),
                    _ => {}
                }
            }
            for selector in flat.split(',') {
                let selector = selector.trim();
                if !selector.contains("toast") && !selector.contains("data-move-message") {
                    continue;
                }
                assert!(
                    !selector.contains('+') && !selector.contains('~'),
                    "{name}.css: {selector} reaches the siblings of the toast"
                );
                let first = selector.split_whitespace().next().unwrap_or_default();
                assert!(
                    first.contains("toast") || first.contains("data-move-message"),
                    "{name}.css: {selector} styles something that the toast does not hold"
                );
            }
        }
    }
}

#[test]
#[ignore = "needs Node; the report shows the run"]
fn the_drop_target_between_headers_finds_the_anchor() {
    let script = assets().join("js/board.js");
    let program = r#"
const fs = require('fs'), assert = require('assert');
const source = fs.readFileSync(process.argv[1], 'utf8');
const start = source.indexOf('// drop-anchor:begin');
const end = source.indexOf('// drop-anchor:end');
assert(start > 0 && end > start, 'the markers are in the script');
const dropAnchor = new Function(source.slice(start, end) + '; return dropAnchor;')();
const row = labels => labels.map((label, i) => ({label, left: i * 100, right: i * 100 + 100}));
const abc = row(['a', 'b', 'c']);
assert.strictEqual(dropAnchor(abc, 20, 'b'), 'a');
assert.strictEqual(dropAnchor(abc, 49, 'b'), 'a');
assert.strictEqual(dropAnchor(abc, 51, 'b'), null);
assert.strictEqual(dropAnchor(abc, 150, 'b'), null);
assert.strictEqual(dropAnchor(abc, 249, 'b'), null);
assert.strictEqual(dropAnchor(abc, 251, 'b'), '');
assert.strictEqual(dropAnchor(abc, 5000, 'b'), '');
assert.strictEqual(dropAnchor(abc, -40, 'b'), 'a');
assert.strictEqual(dropAnchor(abc, 20, 'a'), null);
assert.strictEqual(dropAnchor(abc, 120, 'a'), null);
assert.strictEqual(dropAnchor(abc, 151, 'a'), 'c');
assert.strictEqual(dropAnchor(abc, 249, 'a'), 'c');
assert.strictEqual(dropAnchor(abc, 250, 'a'), '');
assert.strictEqual(dropAnchor(abc, 260, 'a'), '');
assert.strictEqual(dropAnchor(abc, 290, 'c'), null);
assert.strictEqual(dropAnchor(abc, 120, 'c'), 'b');
assert.strictEqual(dropAnchor(abc, 20, 'c'), 'a');
assert.strictEqual(dropAnchor(row(['a']), 50, 'a'), null);
assert.strictEqual(dropAnchor([], 50, 'a'), '');
console.log('ok');
"#;
    let output = std::process::Command::new("node")
        .arg("-e")
        .arg(program)
        .arg(&script)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Runs `cases` in Node with `refusal` taken out of `board.js` by its markers.
fn refusal_cases(cases: &str) {
    let script = assets().join("js/board.js");
    let program = format!(
        r#"
const fs = require('fs'), assert = require('assert');
const source = fs.readFileSync(process.argv[1], 'utf8');
const start = source.indexOf('// refusal:begin');
const end = source.indexOf('// refusal:end');
assert(start > 0 && end > start, 'the markers are in the script');
const refusal = new Function(source.slice(start, end) + '; return refusal;')();
const drop = {{failure: 'The card was not moved', conflict: 'it changed elsewhere'}};
const undo = {{failure: 'The card was not moved'}};
{cases}
console.log('ok');
"#
    );
    let output = std::process::Command::new("node")
        .arg("-e")
        .arg(program)
        .arg(&script)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
#[ignore = "needs Node; the report shows the run"]
fn a_refused_drop_says_it_was_not_moved_and_that_it_changed_elsewhere() {
    refusal_cases(
        r#"
const reload = 'a card changed since this page was drawn; reload';
const page = {status: 200, ok: true, board: true, note: 'Moved Order spare disks to done'};
const refused = status => ({status, ok: false, board: true, note: reload});
// A stale drop: the script's words, not the page's "reload".
assert.strictEqual(refusal(refused(409), drop, 'ignored'), 'The card was not moved — it changed elsewhere');
// Undo and a column move have no `conflict`: the server says what changed.
assert.strictEqual(refusal(refused(409), undo, 'ignored'), undefined);
// A 409 without a board in its page cannot claim that the board was replaced.
assert.strictEqual(refusal({status: 409, ok: false, board: false, note: reload}, drop, 'ignored'), undefined);
assert.strictEqual(refusal({status: 409, ok: false, board: false, note: ''}, drop, 'ignored'), 'The card was not moved');
// A refusal without a toast says that the card was not moved; a 503 adds the page's own words.
assert.strictEqual(refusal({status: 500, ok: false, board: false, note: ''}, drop, 'ignored'), 'The card was not moved');
assert.strictEqual(refusal({status: 503, ok: false, board: false, note: ''}, drop, 'board kept changing; retry the move'),
  'The card was not moved — board kept changing; retry the move');
// An answer that moved the card leaves the toast of the page.
assert.strictEqual(refusal(page, drop, 'ignored'), undefined);
assert.strictEqual(refusal({status: 200, ok: true, board: true, note: ''}, drop, 'ignored'), undefined);
"#,
    );
}

#[test]
#[ignore = "needs Node; the report shows the run"]
fn a_drop_refused_with_a_reason_says_it_was_not_moved_and_why() {
    refusal_cases(
        r#"
const refused = (status, note) => ({status, ok: false, board: true, note});
const noRank = 'no place between 01M8S1XAQ5Y1WSVDHG0MDZ67K9 and 01M9FFQXW3BXVFA0N05TY65W3N; move 01M9FFQXW3BXVFA0N05TY65W3N further down first';
// A drop that the server refuses with a sentence says that the card was not moved, then the sentence.
assert.strictEqual(refusal(refused(422, noRank), drop, 'ignored'), `The card was not moved — ${noRank}`);
assert.strictEqual(refusal(refused(422, 'choose a column'), drop, 'ignored'), 'The card was not moved — choose a column');
assert.strictEqual(refusal(refused(422, 'review is not a column'), drop, 'ignored'),
  'The card was not moved — review is not a column');
// The sentence is used as the page drew it, whether or not the page carries a board.
assert.strictEqual(refusal({status: 422, ok: false, board: false, note: 'choose a column'}, drop, 'ignored'),
  'The card was not moved — choose a column');
// Undo and a column move have no `conflict`: the page's toast keeps the server's words.
assert.strictEqual(refusal(refused(422, noRank), undo, 'ignored'), undefined);
assert.strictEqual(refusal(refused(422, 'review is not a column'), undo, 'ignored'), undefined);
// A 422 without a toast is still "not moved"; a 409 and a 503 stay as they were.
assert.strictEqual(refusal(refused(422, ''), drop, 'ignored'), 'The card was not moved');
assert.strictEqual(refusal(refused(409, 'a card changed since this page was drawn; reload'), drop, 'ignored'),
  'The card was not moved — it changed elsewhere');
assert.strictEqual(refusal(refused(503, ''), drop, 'board kept changing; retry the move'),
  'The card was not moved — board kept changing; retry the move');
// A move that went through leaves the page's toast alone, even for a drop.
assert.strictEqual(refusal({status: 200, ok: true, board: true, note: 'Moved to done'}, drop, 'ignored'), undefined);
"#,
    );
}

#[tokio::test]
async fn each_column_handle_has_a_value_that_names_its_column() {
    let b = initialized().await;
    let page = b.get("/board").await;
    let handles: Vec<(String, Option<String>)> = page
        .select("[data-column-handle]")
        .iter()
        .map(|h| {
            (
                h.attr("data-column-handle").unwrap().to_string(),
                h.attr("value").map(|v| v.to_string()),
            )
        })
        .collect();
    assert_eq!(handles.len(), 4);
    for (label, value) in handles {
        assert_eq!(
            value.as_deref(),
            Some(label.as_str()),
            "core.js tells buttons apart by value and text, and every handle shows the same glyph"
        );
    }
}

/// Chromium over the DevTools pipe for the cells that need a real page. `run` takes an async
/// function of `b` with `go`, `js`, `key`, `sleep` and `login`; the Rust side starts the server.
const CHROMIUM: &str = r##"
const {spawn} = require('child_process');
const assert = require('assert');
const [origin, profile] = process.argv.slice(1);
const sleep = ms => new Promise(r => setTimeout(r, ms));
async function run(body) {
  const chrome = spawn(process.env.CHROME_BIN || '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome', [
    '--headless', '--remote-debugging-pipe', `--user-data-dir=${profile}`, '--disable-background-networking',
    '--no-first-run', '--disable-component-update', '--disable-sync', '--no-proxy-server', '--hide-scrollbars', 'about:blank',
  ], {stdio: ['ignore', 'ignore', 'ignore', 'pipe', 'pipe']});
  const closed = new Promise(r => chrome.once('close', r));
  const pending = new Map();
  let loaded, serial = 0, buffer = '';
  chrome.stdio[4].setEncoding('utf8').on('data', chunk => {
    const parts = (buffer + chunk).split('\0');
    buffer = parts.pop();
    for (const part of parts) {
      const p = JSON.parse(part);
      pending.get(p.id)?.(p);
      if (p.method === 'Page.loadEventFired') loaded?.();
    }
  });
  const call = (method, params = {}, sessionId) => new Promise((res, rej) => {
    const id = ++serial;
    const t = setTimeout(() => rej(Error('timeout ' + method)), 20000);
    pending.set(id, p => { clearTimeout(t); pending.delete(id); p.error ? rej(Error(JSON.stringify(p.error))) : res(p.result); });
    chrome.stdio[3].write(JSON.stringify({id, method, params, sessionId}) + '\0');
  });
  try {
    const {targetId} = await call('Target.createTarget', {url: 'about:blank'});
    const {sessionId} = await call('Target.attachToTarget', {targetId, flatten: true});
    const send = (m, p) => call(m, p, sessionId);
    await send('Page.enable');
    await send('Emulation.setDeviceMetricsOverride', {width: 1280, height: 900, deviceScaleFactor: 1, mobile: false});
    const b = {
      sleep, send,
      async go(path) {
        const ready = new Promise(r => { loaded = r; });
        await send('Page.navigate', {url: new URL(path, origin).href});
        await ready; loaded = null; await sleep(300);
      },
      async js(expression) {
        const {result, exceptionDetails} = await send('Runtime.evaluate', {expression, returnByValue: true, awaitPromise: true});
        if (exceptionDetails) throw Error(exceptionDetails.exception?.description || exceptionDetails.text);
        return result.value;
      },
      async key(key) {
        for (const type of ['keyDown', 'keyUp']) await send('Input.dispatchKeyEvent', {type, key, code: key});
      },
      async login() {
        await b.go('/login');
        await b.js(`document.querySelector('[name=name]').value = 'browser';
          document.querySelector('[name=password]').value = 'fake-test-password';
          document.querySelector('button').click()`);
        for (let i = 0; i < 50 && await b.js(`location.pathname === '/login'`); i++) await sleep(100);
      },
    };
    await b.login();
    await body(b);
    console.log('ok');
  } catch (error) {
    console.error(error);
    process.exitCode = 1;
  } finally {
    chrome.kill();
    await closed;
  }
}
"##;

/// Starts a server on a copy of `store-v12` and runs `body` (JavaScript, see [`CHROMIUM`]) in a
/// browser against it; returns the store's directory for what the test reads from disk.
async fn in_chromium(body: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    copy_dir(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/store-v12"),
        dir.path(),
    );
    let server = noted_server::start(ServeConfig {
        store: Store::open(dir.path()).unwrap(),
        bind: "127.0.0.1:0".into(),
        config: noted_server::ServerConfig {
            users: vec![noted_server::config::UserEntry {
                name: "browser".into(),
                password_hash: noted_server::auth::hash_password("fake-test-password").unwrap(),
            }],
            ..Default::default()
        },
        allow_hosts: vec![],
        open_browser: false,
    })
    .await
    .unwrap();
    let url = server.url();
    let profile = tempfile::tempdir().unwrap();
    let program = format!("{CHROMIUM}\nrun(async b => {{\n{body}\n}});");
    let profile_dir = profile.path().to_path_buf();
    let output = tokio::task::spawn_blocking(move || {
        std::process::Command::new("node")
            .arg("-e")
            .arg(program)
            .arg(url)
            .arg(profile_dir)
            .output()
            .unwrap()
    })
    .await
    .unwrap();
    server.shutdown().await.unwrap();
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    dir
}

#[tokio::test]
#[ignore = "needs Chromium and Node; the report shows the run"]
async fn the_arrow_keys_move_a_column_twice_and_the_focus_stays_on_its_handle() {
    let dir = in_chromium(
        r#"
await b.go('/board');
const order = () => b.js(`[...document.querySelectorAll('[data-board] [data-column-handle]')].map(h => h.dataset.columnHandle).join(' ')`);
const focus = () => b.js(`document.activeElement?.dataset?.columnHandle ?? document.activeElement?.tagName`);
assert.strictEqual(await order(), 'todo doing blocked done');
await b.js(`document.querySelector('[data-column-handle=todo]').focus()`);
assert.strictEqual(await focus(), 'todo');
const seen = [];
for (const expected of ['doing todo blocked done', 'doing blocked todo done']) {
  await b.key('ArrowRight');
  for (const ms of [300, 3000]) {
    await b.sleep(ms);
    seen.push([await order(), await focus()]);
    assert.strictEqual(seen.at(-1)[0], expected, JSON.stringify(seen));
    assert.strictEqual(seen.at(-1)[1], 'todo', 'the focus follows the moved column: ' + JSON.stringify(seen));
  }
}
"#,
    )
    .await;
    let config = fs::read_to_string(dir.path().join("noted.toml")).unwrap();
    assert!(
        config.contains(r#"columns = ["doing", "blocked", "todo", "done"]"#),
        "{config}"
    );
}

#[tokio::test]
#[ignore = "needs Chromium and Node; the report shows the run"]
async fn the_address_of_a_native_move_ends_at_the_card_and_toast_undo_and_cleaning_still_work() {
    in_chromium(
        r#"
const until = async (expression, what) => {
  for (let i = 0; i < 80; i++) { if (await b.js(expression)) return; await b.sleep(100); }
  throw Error('timeout: ' + what);
};
await b.go('/board');
const card = await b.js(`document.querySelector('[data-column=todo] [data-card]').dataset.card`);
await b.js(`document.querySelector('[data-card="${card}"] [data-card-form] button[value=blocked]').click()`);
await until(`document.querySelector('[data-toast] form')`, 'the toast of the script move');
const receipt = await b.js(`location.pathname + location.search`);
for (const key of ['moved', 'hash', 'from', 'was']) assert(receipt.includes(key + '='), receipt);

// What the browser follows after a form without a script: the receipt, ending at the card.
await b.send('Emulation.setScriptExecutionDisabled', {value: true});
await b.go('/workflows');
await b.go(receipt + '#card-' + card);
assert.strictEqual(await b.js(`document.querySelector(':target')?.dataset.card`), card, 'the card is the target of the page');
assert(await b.js(`document.querySelector('[data-column=blocked] [data-card="${card}"]') !== null`));
await b.send('Emulation.setScriptExecutionDisabled', {value: false});

// With the script on, the same address keeps its toast and its Undo.
await b.go('/workflows');
await b.go(receipt + '#card-' + card);
assert.strictEqual(await b.js(`location.hash`), '#card-' + card);
assert(await b.js(`document.querySelector('[data-toast]').textContent.startsWith('Moved ')`));
assert.strictEqual(await b.js(`document.querySelector('[data-toast] form button').textContent`), 'Undo');
for (const key of ['moved', 'hash', 'from', 'was']) {
  assert(await b.js(`new URL(location.href).searchParams.has('${key}')`), key + ' is in the address while the toast shows');
}

await b.js(`document.querySelector('[data-toast] form button').click()`);
await until(`document.querySelector('[data-column=todo] [data-card="${card}"]')`, 'the card is back in todo');
assert.strictEqual(await b.js(`location.hash`), '#card-' + card);
assert(await b.js(`document.querySelector('[data-toast]').textContent.startsWith('Moved ')`), 'the undo has its own receipt');

await b.sleep(11000);
assert.strictEqual(await b.js(`document.querySelector('[data-toast]').childNodes.length`), 0, 'the toast went away');
const url = await b.js(`location.search + location.hash`);
for (const key of ['moved', 'hash', 'from', 'was']) assert(!url.includes(key + '='), 'cleaned: ' + url);
assert.strictEqual(await b.js(`location.hash`), '#card-' + card);
"#,
    )
    .await;
}

#[tokio::test]
#[ignore = "needs Chromium and Node; the report shows the run"]
async fn a_refresh_keeps_the_scroll_of_the_board_and_the_first_one_after_a_receipt_shows_the_card()
{
    in_chromium(
        r#"
const until = async (expression, what) => {
  for (let i = 0; i < 80; i++) { if (await b.js(expression)) return; await b.sleep(100); }
  throw Error('timeout: ' + what);
};
const board = `document.querySelector('[data-board]')`;
await b.send('Page.addScriptToEvaluateOnNewDocument', {source: `document.addEventListener('DOMContentLoaded', () => {
  window.__refreshes = 0;
  document.querySelector('main')?.addEventListener('noted:refreshed', () => { window.__refreshes++; });
})`});
const refresh = async () => {
  const before = await b.js(`window.__refreshes`);
  await b.js(`window.noted.refresh()`);
  await until(`window.__refreshes > ${before}`, 'a refresh');
};
const shown = id => b.js(`(() => { const r = document.querySelector('[data-card="${id}"]').getBoundingClientRect(); return r.left >= 0 && r.right <= innerWidth; })()`);
const move = async (column, to) => {
  await b.go('/board');
  const card = await b.js(`document.querySelector('[data-column=${column}] [data-card]').dataset.card`);
  await b.js(`document.querySelector('[data-card="${card}"] [data-card-form] button[value=${to}]').click()`);
  await until(`document.querySelector('[data-toast] form')`, 'the toast of the move');
  return card;
};

// A refresh replaces the board; the new element is put where the old one was scrolled.
await b.go('/board');
await until(`window.__refreshes >= 1`, 'the refresh of the first live event');
assert(await b.js(`${board}.scrollWidth > ${board}.clientWidth + 150`), 'the columns do not fit the window');
await b.js(`window.__board = ${board}; ${board}.scrollLeft = 150; 0`);
await b.sleep(300);
await refresh();
assert(await b.js(`${board} !== window.__board`), 'the refresh replaced the board');
assert.strictEqual(await b.js(`${board}.scrollLeft`), 150, 'the board keeps its sideways scroll');

// The receipt's address ends at the card; the first live refresh must not take it out of sight.
const card = await move('todo', 'done');
assert((await b.js(`location.hash`)).startsWith('#card-'), 'the address ends at the card');
await until(`window.__refreshes >= 1`, 'the first refresh after the load');
assert(await shown(card), 'the card is in view after the first live refresh');
// A user who scrolled away is not pulled back by a later one.
await b.js(`${board}.scrollLeft = 0; 0`);
await b.sleep(300);
await refresh();
assert.strictEqual(await b.js(`${board}.scrollLeft`), 0, 'a later refresh leaves the board where the user put it');
assert(!(await shown(card)), 'the card stays out of sight');

// Without the browser's own scroll to the fragment (and with no live events, so that the refresh is
// the one that the test asks for) the first refresh brings the card into view.
await b.send('Page.addScriptToEvaluateOnNewDocument', {source: `window.EventSource = undefined`});
const receiptOf = async (column) => {
  const card = await move(column, 'done');
  const receipt = await b.js(`location.pathname + location.search`);
  await b.go('/workflows');
  await b.go(receipt);
  assert.strictEqual(await b.js(`location.hash`), '');
  assert.strictEqual(await b.js(`${board}.scrollLeft`), 0);
  assert(!(await shown(card)), 'the card is out of sight at the load');
  return card;
};
const second = await receiptOf('doing');
await refresh();
assert(await shown(second), 'the first refresh brings the card into view');

// Anything that the user does before that refresh keeps the board where it is.
const third = await receiptOf('blocked');
await b.key('Shift');
await refresh();
assert.strictEqual(await b.js(`${board}.scrollLeft`), 0, 'a refresh after a key leaves the board alone');
assert(!(await shown(third)), 'and the card stays out of sight');
"#,
    )
    .await;
}

#[tokio::test]
#[ignore = "needs Chromium and Node; the report shows the run"]
async fn a_choice_in_a_filter_picker_applies_at_once_and_a_live_refresh_leaves_the_open_picker() {
    in_chromium(
        r#"
const until = async (expression, what) => {
  for (let i = 0; i < 50; i++) { if (await b.js(expression)) return; await b.sleep(100); }
  throw Error('timeout: ' + what);
};
await b.go('/board');
const pop = `document.querySelector('[data-pick=tag]').closest('details')`;
assert.strictEqual(await b.js(`${pop}.open`), false);
await b.js(`${pop}.querySelector('summary').focus(); ${pop}.querySelector('summary').click()`);
assert.strictEqual(await b.js(`${pop}.open`), true);
await b.js(`window.noted.refresh()`);
await b.sleep(500);
assert.strictEqual(await b.js(`${pop}.open`), true, 'a live refresh leaves the open picker');
await b.js(`document.querySelector('[data-pick=tag] input[value=hpc]').click()`);
await until(`location.search.includes('tag=hpc')`, 'the choice is in the address');
await until(`document.readyState === 'complete' && document.querySelector('[data-pick=tag] input[value=hpc]')?.checked`, 'the page shows the choice');
assert.strictEqual(await b.js(`${pop}.querySelector('summary').textContent.trim()`), 'Label: hpc');
assert.strictEqual(await b.js(`document.querySelector('[data-pick=workflow] input:checked').value`), '');
assert.strictEqual(await b.js(`document.querySelectorAll('[data-board] [data-card]').length > 0`), true);
"#,
    )
    .await;
}

#[tokio::test]
#[ignore = "needs Chromium and Node; the report shows the run"]
async fn the_undo_of_the_toast_is_one_line_at_the_desktop_width() {
    in_chromium(
        r#"
const until = async (expression, what) => {
  for (let i = 0; i < 50; i++) { if (await b.js(expression)) return; await b.sleep(100); }
  throw Error('timeout: ' + what);
};
await b.go('/board');
const card = await b.js(`document.querySelector('[data-column=todo] [data-card]').dataset.card`);
await b.js(`document.querySelector('[data-card="${card}"] [data-card-form] button[value=blocked]').click()`);
await until(`document.querySelector('[data-toast] form button')`, 'the toast of the move');
assert.strictEqual(await b.js(`(() => { const r = document.createRange(); r.selectNodeContents(document.querySelector('[data-toast] form button')); return r.getClientRects().length; })()`), 1, 'Undo is on one line');
const height = await b.js(`document.querySelector('[data-toast] form button').getBoundingClientRect().height`);
assert(height < 60, 'the Undo button is one line high: ' + height);
"#,
    )
    .await;
}

#[tokio::test]
#[ignore = "needs Chromium and Node; the report shows the run"]
async fn u_presses_undo_only_without_a_modifier_and_a_capital_u_does_not() {
    in_chromium(
        r#"
const until = async (expression, what) => {
  for (let i = 0; i < 50; i++) { if (await b.js(expression)) return; await b.sleep(100); }
  throw Error('timeout: ' + what);
};
await b.go('/board');
const card = await b.js(`document.querySelector('[data-column=todo] [data-card]').dataset.card`);
await b.js(`document.querySelector('[data-card="${card}"] [data-card-form] button[value=blocked]').click()`);
await until(`document.querySelector('[data-toast] form button')`, 'the toast of the move');
const inBlocked = () => b.js(`document.querySelector('[data-column=blocked] [data-card="${card}"]') !== null`);
assert(await inBlocked());

// Shift+U, and the capital U that Caps Lock gives, do nothing.
await b.send('Input.dispatchKeyEvent', {type: 'keyDown', key: 'U', code: 'KeyU', modifiers: 8});
await b.send('Input.dispatchKeyEvent', {type: 'keyUp', key: 'U', code: 'KeyU', modifiers: 8});
await b.sleep(1200);
assert(await inBlocked(), 'Shift+U does not press Undo');
assert(await b.js(`document.querySelector('[data-toast] form button') !== null`), 'the toast still offers Undo');

// A plain u does.
await b.send('Input.dispatchKeyEvent', {type: 'keyDown', key: 'u', code: 'KeyU'});
await b.send('Input.dispatchKeyEvent', {type: 'keyUp', key: 'u', code: 'KeyU'});
await until(`document.querySelector('[data-column=todo] [data-card="${card}"]')`, 'the card is back in todo');
"#,
    )
    .await;
}
