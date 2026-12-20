//! Native label forms against the real store, session and journal.
use noted_server as server;
pub mod dashboard_forms;
use axum::{
    body::Body,
    http::{Request, header},
    response::Response,
};
use dashboard_forms::{Browser, Form, text};
use dom_query::Document;
use noted_core::{
    DocPath, Expect, Hash, ItemId, LabelDef, Store,
    events::{self, EventKind},
    ops,
};
use std::collections::BTreeSet;
use tower::ServiceExt;

async fn get(b: &Browser, url: &str, tag: Option<&str>) -> Response {
    let mut req = Request::get(url)
        .header(header::HOST, "localhost")
        .header(header::COOKIE, &b.cookie);
    if let Some(tag) = tag {
        req = req.header(header::IF_NONE_MATCH, tag);
    }
    b.app
        .clone()
        .oneshot(req.body(Body::empty()).unwrap())
        .await
        .unwrap()
}
fn snapshot(s: &Store) -> (Vec<(DocPath, Hash)>, Vec<u8>, u64) {
    (
        s.list().unwrap(),
        std::fs::read(s.state_dir().join("changes.jsonl")).unwrap(),
        s.head_seq(),
    )
}
fn changes(s: &Store, head: u64) -> BTreeSet<DocPath> {
    s.changes_since(head, noted_core::limits::MAX_CHANGE_PAGE)
        .unwrap()
        .changes
        .into_iter()
        .map(|c| c.path)
        .collect()
}
fn marker(s: &Store) -> String {
    ops::load_config(s).unwrap().1.to_string()
}
fn value<'a>(f: &'a Form, name: &str) -> &'a str {
    &f.fields.iter().find(|(k, _)| k == name).unwrap().1
}
fn edit_form(page: &Document, action: &str) -> Form {
    Form::read(
        page.select("main"),
        &format!("button[name=action][value='{action}']"),
    )
}
async fn rejected(b: &Browser, form: &Form, status: u16) -> Document {
    let before = snapshot(&b.store);
    let doc = Document::from(text(b.post(form, status, false).await).await);
    assert_eq!(snapshot(&b.store), before);
    assert!(doc.select("main form[data-unsaved]").exists());
    assert!(doc.select("main [role=alert]").exists());
    assert_eq!(
        doc.select("form[data-unsaved] input[name=hash]")
            .attr("value")
            .as_deref(),
        Some(value(form, "hash"))
    );
    doc
}
fn usage(doc: &Document, name: &str) -> String {
    doc.select(&format!("tr:has(.label[href='/labels/{name}'])"))
        .text()
        .to_string()
}

#[tokio::test]
async fn new_pages_use_native_fields_local_assets_and_the_same_origin_policy() {
    let b = Browser::new().await;
    for path in [
        "/labels",
        "/labels/slurm",
        "/workflows",
        "/workflows/simple",
        "/workflows?name=Example",
        "/items?q=slurm&sort=best",
    ] {
        let resp = get(&b, path, None).await;
        assert_eq!(resp.status(), 200);
        assert_eq!(resp.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(
            resp.headers()[header::CONTENT_SECURITY_POLICY],
            "default-src 'self'"
        );
        let doc = Document::from(text(resp).await);
        assert!(!doc.select("[style], script:not([src])").exists());
        for node in doc.select("[src],link[rel=stylesheet]").iter() {
            let url = node.attr("src").or_else(|| node.attr("href")).unwrap();
            assert!(url.starts_with('/') && !url.starts_with("//"));
        }
        for form in doc.select("form[method=post]").iter() {
            assert!(form.select("input[name=csrf]").exists());
        }
        assert_eq!(
            doc.select("script[src='/static/editor-glue.js']").exists(),
            doc.select("textarea[data-editor]").exists()
        );
    }
    for name in ["absent", "bad%20name"] {
        assert_eq!(
            get(&b, &format!("/labels/{name}"), None).await.status(),
            404
        );
    }
}

#[tokio::test]
async fn define_and_save_validate_against_the_displayed_marker_and_keep_drafts() {
    let b = Browser::new().await;
    let page = b.get("/labels").await;
    let mut form = Form::read(page.select("main"), "button");
    assert_eq!(value(&form, "hash"), marker(&b.store));
    assert_eq!(value(&form, "color"), "#ededed");
    form.set("name", 0, "violet");
    form.set("description", 0, "Typed description");
    for (key, text) in [
        ("color", "bad colour"),
        ("description", "two\nlines"),
        ("name", "Invalid"),
    ] {
        let mut bad = form.clone();
        bad.set(key, 0, text);
        let doc = rejected(&b, &bad, 422).await;
        assert_eq!(value(&Form::read(doc.select("main"), "button"), key), text);
    }
    assert_eq!(
        b.post(&form, 303, false).await.headers()[header::LOCATION],
        "/labels/violet"
    );
    rejected(&b, &form, 409).await;
    form.set("hash", 0, &marker(&b.store));
    rejected(&b, &form, 422).await;
    let mut save = edit_form(&b.get("/labels/violet").await, "save");
    save.set("description", 0, "New description");
    save.set("color", 0, "#abc123");
    b.post(&save, 303, false).await;
    assert_eq!(
        ops::load_config(&b.store).unwrap().0.labels["violet"]
            .description
            .as_deref(),
        Some("New description")
    );
    rejected(&b, &save, 409).await;
    save.set("hash", 0, &marker(&b.store));
    save.set("color", 0, "typo");
    let rejected_page = rejected(&b, &save, 422).await;
    assert_eq!(
        rejected_page
            .select("form[data-unsaved] input[name=color]")
            .attr("value")
            .as_deref(),
        Some("typo")
    );
    save.action = "/labels/unknown".into();
    b.post(&save, 404, false).await;
    let mut carried = edit_form(&b.get("/labels/slurm").await, "save");
    carried.set("description", 0, "Defined from the carrier page");
    b.post(&carried, 303, false).await;
    assert_eq!(
        ops::load_config(&b.store).unwrap().0.labels["slurm"].color,
        None
    );
}

#[tokio::test]
async fn native_bulk_confirmations_include_late_carriers_and_only_change_their_items_and_logs() {
    let b = Browser::new().await;
    let s = &b.store;
    ops::set_columns(s, &["slurm".into(), "empty".into()], Expect::Any, "fixture").unwrap();
    ops::define_label(s, "unused", LabelDef::default(), Expect::Any, "fixture").unwrap();
    let list = b.get("/labels").await;
    assert!(usage(&list, "slurm").contains("2 items · 1 todo"));
    assert!(usage(&list, "unused").contains("0 items · 0 todos"));
    assert!(usage(&list, "empty").contains("Board column"));
    assert!(usage(&list, "reading").contains("1 item · 1 todo"));
    assert!(
        b.get("/labels/empty")
            .await
            .select("main")
            .text()
            .contains("Renames it in 0 items and on the board")
    );
    let source = b.get("/labels/slurm").await;
    assert!(
        source
            .select("main")
            .text()
            .contains("Renames it in 2 items and on the board")
    );
    let mut rename = edit_form(&source, "rename");
    assert_eq!(value(&rename, "hash"), marker(s));
    rename.set("name", 0, "empty");
    rejected(&b, &rename, 422).await;
    let late = ops::create_item(
        s,
        &b.state.index().await.unwrap(),
        ops::NewItem {
            title: "Later carrier".into(),
            tags: vec!["slurm".into()],
            ..Default::default()
        },
        "fixture",
    )
    .unwrap()
    .0;
    let ids = b.state.index().await.unwrap().labelled("slurm");
    assert!(ids.contains(&late));
    assert_eq!(ids.len(), 3);
    let mut expected = BTreeSet::from([DocPath::config()]);
    for id in &ids {
        expected.extend([DocPath::item(id), DocPath::events(id)]);
    }
    rename.set("name", 0, "batch");
    let head = s.head_seq();
    assert_eq!(
        b.post(&rename, 303, false).await.headers()[header::LOCATION],
        "/labels/batch"
    );
    assert_eq!(changes(s, head), expected);
    let stale = rejected(&b, &rename, 409).await;
    assert_eq!(
        stale
            .select("details[open] form[data-unsaved] input[name=name]")
            .attr("value")
            .as_deref(),
        Some("batch")
    );
    assert_eq!(b.state.index().await.unwrap().labelled("batch"), ids);
    let destination = b.get("/labels/batch").await;
    assert!(
        destination
            .select("main")
            .text()
            .contains("Removes it from 3 items and from the board; the items stay")
    );
    let delete = edit_form(&destination, "delete");
    let head = s.head_seq();
    assert_eq!(
        b.post(&delete, 303, false).await.headers()[header::LOCATION],
        "/labels"
    );
    assert_eq!(changes(s, head), expected);
    for id in ids {
        let bytes = s.read(&DocPath::events(&id)).unwrap().unwrap().0;
        let parsed = events::parse(&bytes);
        let edits: Vec<_> = parsed
            .iter()
            .filter_map(|e| match &e.kind {
                EventKind::Labels { added, removed } => Some((added.clone(), removed.clone())),
                _ => None,
            })
            .collect();
        assert_eq!(
            edits,
            [
                (vec!["batch".to_string()], vec!["slurm".to_string()]),
                (vec![], vec!["batch".to_string()])
            ]
        );
    }
    assert_eq!(get(&b, "/labels/batch", None).await.status(), 404);
}

#[tokio::test]
async fn full_label_table_rejects_the_new_definition_without_writing() {
    let b = Browser::new().await;
    for i in 0..noted_core::limits::MAX_LABELS {
        ops::define_label(
            &b.store,
            &format!("label-{i}"),
            LabelDef::default(),
            Expect::Any,
            "fixture",
        )
        .unwrap();
    }
    let mut new = Form::read(b.get("/labels").await.select("main"), "button");
    new.set("name", 0, "one-more");
    let page = rejected(&b, &new, 422).await;
    assert_eq!(
        page.select("form[data-unsaved] input[name=name]")
            .attr("value")
            .as_deref(),
        Some("one-more")
    );
}

#[tokio::test]
async fn stylesheet_has_content_validators_for_both_inks_and_a_neutral_default() {
    let b = Browser::new().await;
    for (name, color) in [
        ("pale", Some("#eedd11")),
        ("night", Some("#171717")),
        ("plain", None),
    ] {
        ops::define_label(
            &b.store,
            name,
            LabelDef {
                color: color.map(|c| c.parse().unwrap()),
                description: None,
            },
            Expect::Any,
            "fixture",
        )
        .unwrap();
    }
    let resp = get(&b, "/label-colors.css", None).await;
    assert_eq!(resp.status(), 200);
    assert_eq!(resp.headers()[header::CACHE_CONTROL], "no-cache");
    assert_eq!(
        resp.headers()[header::CONTENT_TYPE],
        "text/css; charset=utf-8"
    );
    let tag = resp.headers()[header::ETAG].clone();
    let css = text(resp).await;
    assert_eq!(tag, format!("\"{}\"", Hash::of(css.as_bytes())));
    assert!(css.contains(".label.l-night { background: #171717; color: #fff;"));
    assert!(css.contains(".label.l-pale { background: #eedd11; color: #000;"));
    assert!(!css.contains(".l-plain"));
    assert!(css.contains("var(--card)"));
    let resp = get(&b, "/label-colors.css", Some(tag.to_str().unwrap())).await;
    assert_eq!(resp.status(), 304);
    assert_eq!(resp.headers()[header::ETAG], tag);
    assert_eq!(resp.headers()[header::CACHE_CONTROL], "no-cache");
    assert!(text(resp).await.is_empty());
}

#[tokio::test]
async fn item_labels_redirect_or_keep_the_full_sidebar_form_at_its_observed_version() {
    let b = Browser::new().await;
    let id: ItemId = "01M9FFQXW3BXVFA0N05TY65W3N".parse().unwrap();
    let item = format!("/items/{id}");
    let page = b.get(&item).await;
    let csrf = page.select("input[name=csrf]").attr("value").unwrap();
    let before = ops::load_item(&b.store, &id).unwrap();
    let mut f = Form {
        action: format!("{item}/labels"),
        fields: vec![
            ("csrf".into(), csrf.to_string()),
            ("hash".into(), before.1.to_string()),
            ("add".into(), "typed".into()),
            ("remove".into(), "slurm".into()),
        ],
    };
    let head = b.store.head_seq();
    let log_path = DocPath::events(&id);
    let previous = b
        .store
        .read(&log_path)
        .unwrap()
        .map_or(Vec::new(), |(bytes, _)| bytes);
    assert_eq!(
        b.post(&f, 303, false).await.headers()[header::LOCATION],
        item
    );
    assert_eq!(
        changes(&b.store, head),
        BTreeSet::from([DocPath::events(&id), DocPath::item(&id)])
    );
    let log = b.store.read(&log_path).unwrap().unwrap().0;
    let appended = events::parse(log.strip_prefix(previous.as_slice()).unwrap());
    assert_eq!(appended.len(), 1);
    assert_eq!(
        appended[0].kind,
        EventKind::Labels {
            added: vec!["typed".into()],
            removed: vec!["slurm".into()]
        }
    );
    f.set("add", 0, "bad name");
    for status in [409, 422] {
        let before = snapshot(&b.store);
        let current = ops::load_item(&b.store, &id).unwrap().1.to_string();
        let doc = Document::from(text(b.post(&f, status, false).await).await);
        assert_eq!(snapshot(&b.store), before);
        assert!(doc.select("main [role=alert]").exists());
        // A 409 shows the current item, so Save applies the typed values to it; a 422 keeps
        // the version the author saw.
        let shown = if status == 409 {
            current
        } else {
            value(&f, "hash").to_owned()
        };
        assert_eq!(
            doc.select("aside form[data-unsaved] input[name=hash]")
                .attr("value")
                .as_deref(),
            Some(shown.as_str())
        );
        assert!(doc.select("main h1").text().contains("Slurm accounting"));
        let panel = doc.select("aside details[open] form[data-unsaved]");
        assert_eq!(panel.length(), 1);
        let ticked: Vec<_> = panel
            .select("input[name=label][checked]")
            .iter()
            .map(|n| n.attr("value").unwrap().to_string())
            .collect();
        assert!(ticked.contains(&"bad name".to_string()));
        assert!(!ticked.contains(&"slurm".to_string()));
        let was: Vec<_> = panel
            .select("input[name=was]")
            .iter()
            .map(|n| n.attr("value").unwrap().to_string())
            .collect();
        assert!(was.contains(&"slurm".to_string()));
        f.set(
            "hash",
            0,
            &ops::load_item(&b.store, &id).unwrap().1.to_string(),
        );
    }
}

async fn assert_repeat_refusal(b: &Browser, mut held: Form, status: u16) {
    let before = snapshot(&b.store);
    for _ in 0..2 {
        let page = rejected(b, &held, status).await;
        let actual = Form::read(page.select("main"), "button");
        assert_eq!(actual.action, held.action);
        let mut expected = held.fields.clone();
        let mut fields = actual.fields.clone();
        // Preserve the order of repeated values while ignoring the order of field names.
        fields.sort_by(|a, b| a.0.cmp(&b.0));
        expected.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(fields, expected);
        assert_eq!(snapshot(&b.store), before);
        held = actual;
    }
}

#[tokio::test]
async fn last_carrier_removal_preserves_the_rename_draft_as_not_found() {
    let b = Browser::new().await;
    let id: ItemId = "01M9FFQXW3BXVFA0N05TY65W3N".parse().unwrap();
    let mut rename = edit_form(&b.get("/labels/reading").await, "rename");
    rename.set("name", 0, "typed-destination");
    let config = marker(&b.store);
    let (_, hash) = ops::load_item(&b.store, &id).unwrap();
    ops::set_labels(
        &b.store,
        &id,
        &[],
        &["reading".into()],
        Expect::Hash(hash),
        "fixture",
    )
    .unwrap();
    assert_eq!(marker(&b.store), config);
    assert_eq!(get(&b, "/labels/reading", None).await.status(), 404);
    assert_repeat_refusal(&b, rename, 404).await;
}

#[tokio::test]
async fn deleted_item_keeps_the_typed_labels_on_conflict_without_a_way_to_post_them() {
    let b = Browser::new().await;
    let id: ItemId = "01M9FFQXW3BXVFA0N05TY65W3N".parse().unwrap();
    let item_path = format!("/items/{id}");
    let page = b.get(&item_path).await;
    let (_, hash) = ops::load_item(&b.store, &id).unwrap();
    let mut held = Form::read(page.select("aside details:has(input[name=new])"), "button");
    assert_eq!(held.action, format!("{item_path}/labels"));
    held.fields
        .retain(|(k, _)| !matches!(k.as_str(), "label" | "was"));
    held.fields.extend([
        ("label".into(), "first".into()),
        ("label".into(), "second".into()),
        ("was".into(), "reading".into()),
        ("was".into(), "slurm".into()),
    ]);
    ops::delete_item(
        &b.store,
        &b.state.index().await.unwrap(),
        &id,
        ops::DeleteMode::Subtree,
        "fixture",
    )
    .unwrap();
    assert_eq!(get(&b, &item_path, None).await.status(), 404);
    let before = snapshot(&b.store);
    let doc = Document::from(text(b.post(&held, 409, false).await).await);
    assert_eq!(snapshot(&b.store), before);
    let draft = doc.select("form[data-unsaved]");
    let values = |name: &str| -> Vec<String> {
        draft
            .select(&format!("input[name={name}]"))
            .iter()
            .map(|n| n.attr("value").unwrap().to_string())
            .collect()
    };
    assert_eq!(values("label"), ["first", "second"]);
    assert_eq!(values("was"), ["reading", "slurm"]);
    assert_eq!(values("hash"), [hash.to_string()]);
    assert!(draft.select("button[disabled]").exists());
    assert!(!draft.select("button:not([disabled])").exists());
}

#[tokio::test]
async fn session_and_csrf_are_required_on_all_transferred_routes() {
    let b = Browser::new().await;
    for (method, path) in [
        ("GET", "/labels"),
        ("GET", "/labels/slurm"),
        ("GET", "/label-colors.css"),
        ("POST", "/labels"),
        ("POST", "/labels/slurm"),
        ("POST", "/items/id/labels"),
        ("POST", "/workflows/simple/stages"),
    ] {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("host", "localhost")
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            b.app.clone().oneshot(request).await.unwrap().status(),
            if method == "GET" { 303 } else { 401 }
        );
        if method == "POST" {
            b.post(
                &Form {
                    action: path.into(),
                    fields: vec![],
                },
                403,
                false,
            )
            .await;
        }
    }
}

fn rows_of(page: &Document, scope: &str) -> Vec<String> {
    page.select(&format!("{scope} article.tree-row"))
        .iter()
        .map(|row| {
            row.select("input[name=next]").set_attr("value", "NEXT");
            row.html().to_string()
        })
        .collect()
}

fn carriers_of(page: &Document) -> Vec<String> {
    page.select(".label-carriers article.tree-row a.tree-title span")
        .iter()
        .map(|t| t.text().to_string())
        .collect()
}

#[tokio::test]
async fn the_label_page_lists_its_items_with_the_rows_of_the_items_page() {
    let b = Browser::new().await;
    ops::set_columns(&b.store, &["slurm".into()], Expect::Any, "fixture").unwrap();
    let total = noted_core::Index::build(&b.store).unwrap().entries().len();
    for name in ["slurm", "hpc", "onboarding", "reading"] {
        let items = b.get(&format!("/items?label={name}&sort=title")).await;
        let label = b.get(&format!("/labels/{name}")).await;
        let want = rows_of(&items, "[data-items]");
        assert!(!want.is_empty(), "{name}");
        assert_eq!(rows_of(&label, ".label-carriers"), want, "{name}");
        assert_eq!(
            label.select(".label-carriers > h2").text().as_ref(),
            format!("Items ({})", want.len())
        );
        assert_eq!(
            label.select(".label-carriers .items-count").text().as_ref(),
            format!("{0} of {total} items", want.len())
        );
        assert_eq!(
            label
                .select(".label-carriers .items-count")
                .attr("role")
                .as_deref(),
            Some("status")
        );
        assert!(!label.select(".items-count").text().contains("first"));
        let order: Vec<String> = items
            .select("[data-items] article.tree-row a.tree-title span")
            .iter()
            .map(|t| t.text().to_string())
            .collect();
        assert_eq!(carriers_of(&label), order, "{name}");
        for row in label.select(".label-carriers article.tree-row").iter() {
            let id = row.attr("data-item").unwrap();
            assert_eq!(
                row.select("a.tree-title").attr("href").as_deref(),
                Some(format!("/items/{id}").as_str())
            );
        }
        assert_eq!(
            label.select("nav.page-actions a").length(),
            3,
            "{name}: Back to Items, Open in Items, Board"
        );
        assert_eq!(
            label
                .select("nav.page-actions a[href='/items']")
                .text()
                .as_ref(),
            "Back to Items"
        );
        assert_eq!(
            label
                .select(&format!("a[href='/items?label={name}']"))
                .text()
                .as_ref(),
            "Open in Items"
        );
        assert!(!label.select(".label-list").exists());
    }
}

#[tokio::test]
async fn the_label_page_has_no_preview_pane_and_its_rows_are_plain_links() {
    let b = Browser::new().await;
    let label = b.get("/labels/hpc").await;
    for hook in [
        "[data-items]",
        "[data-peek]",
        "[data-filter]",
        "[data-tree-node]",
    ] {
        assert!(!label.select(hook).exists(), "{hook}");
    }
    assert!(
        label
            .select("[data-live=items] .tree-browser.items-list ol.items-flat")
            .exists()
    );
    assert!(!label.select("script:not([src])").exists());
}

#[tokio::test]
async fn the_next_stage_form_of_a_row_works_without_a_script_and_returns_to_the_label_page() {
    let b = Browser::new().await;
    let page = b.get("/labels/slurm").await;
    let scope = page.select(".label-carriers");
    assert_eq!(scope.select("[data-advance-form]").length(), 1);
    let form = Form::read(scope, "[data-advance-form] button");
    assert_eq!(value(&form, "next"), "/labels/slurm");
    let item: ItemId = form
        .action
        .strip_prefix("/items/")
        .and_then(|a| a.strip_suffix("/advance"))
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(
        b.post(&form, 303, false).await.headers()[header::LOCATION],
        "/labels/slurm"
    );
    let (done, _) = ops::load_item(&b.store, &item).unwrap();
    assert_eq!(
        done.todo.unwrap().stage("x0n4ke").unwrap().status,
        noted_core::StageStatus::Done
    );
    let after = b.get("/labels/slurm").await;
    assert!(!after.select(".label-carriers [data-advance-form]").exists());

    let before = snapshot(&b.store);
    let stale = Document::from(text(b.post(&form, 409, false).await).await);
    assert_eq!(snapshot(&b.store), before);
    assert!(
        stale
            .select("main [role=alert], main form[data-unsaved]")
            .exists()
    );
}

#[tokio::test]
async fn the_next_stage_form_answers_a_return_address_that_is_not_local() {
    let b = Browser::new().await;
    let page = b.get("/labels/slurm").await;
    let mut form = Form::read(page.select(".label-carriers"), "[data-advance-form] button");
    form.set("next", 0, "//elsewhere.invalid/");
    let before = snapshot(&b.store);
    b.post(&form, 400, false).await;
    assert_eq!(snapshot(&b.store), before);
}

#[tokio::test]
async fn a_label_with_no_item_says_so_and_a_board_column_label_keeps_its_badge() {
    let b = Browser::new().await;
    let total = noted_core::Index::build(&b.store).unwrap().entries().len();
    ops::define_label(
        &b.store,
        "unused",
        LabelDef::default(),
        Expect::Any,
        "fixture",
    )
    .unwrap();
    ops::set_columns(
        &b.store,
        &["slurm".into(), "empty".into()],
        Expect::Any,
        "fixture",
    )
    .unwrap();
    for name in ["unused", "empty"] {
        let page = b.get(&format!("/labels/{name}")).await;
        assert_eq!(
            page.select(".label-carriers > h2").text().as_ref(),
            "Items (0)"
        );
        assert_eq!(
            page.select(".label-carriers .items-count").text().as_ref(),
            format!("0 of {total} items")
        );
        assert_eq!(
            page.select(".label-carriers p.msgbox").text().as_ref(),
            "No item carries this label"
        );
        assert!(
            !page
                .select(".label-carriers article, .label-carriers ol")
                .exists()
        );
        assert!(page.select("nav.page-actions a[href='/items']").exists());
        assert_eq!(page.select(".label-forms .badge").exists(), name == "empty");
    }
    let slurm = b.get("/labels/slurm").await;
    assert!(
        slurm
            .select(".label-forms .badge")
            .text()
            .contains("Board column")
    );
    assert_eq!(carriers_of(&slurm).len(), 2);
}

#[tokio::test]
async fn a_label_name_with_every_allowed_character_keeps_its_addresses() {
    let b = Browser::new().await;
    let name = "a_b-9";
    ops::rename_label(
        &b.store,
        "slurm",
        name,
        &ops::load_config(&b.store).unwrap().1,
        "fixture",
    )
    .unwrap();
    let page = b.get(&format!("/labels/{name}")).await;
    assert_eq!(carriers_of(&page).len(), 2);
    assert!(
        page.select(&format!("a[href='/items?label={name}']"))
            .exists()
    );
    let form = Form::read(page.select(".label-carriers"), "[data-advance-form] button");
    assert_eq!(value(&form, "next"), format!("/labels/{name}"));
    assert_eq!(
        b.post(&form, 303, false).await.headers()[header::LOCATION],
        format!("/labels/{name}").as_str()
    );
}

#[tokio::test]
async fn a_list_longer_than_the_row_limit_is_cut_and_says_where_the_rest_is() {
    let dir = tempfile::tempdir().unwrap();
    drop(Store::init(dir.path(), "crowd").unwrap());
    std::fs::create_dir_all(dir.path().join("items")).unwrap();
    let total = noted_core::limits::MAX_ITEM_ROWS + 1;
    for n in 0..total {
        let id = ItemId::from_parts(0, n as u128);
        let doc = format!(
            "+++\nid = \"{id}\"\nkind = \"note\"\ntitle = \"Note {n:05}\"\nposition = \"U\"\n\
             tags = [\"crowd\"]\ncreated = \"1970-01-01T00:00:00Z\"\nupdated = \"1970-01-01T00:00:00Z\"\n+++\n\nBody.\n"
        );
        std::fs::write(dir.path().join(format!("items/{id}.md")), doc).unwrap();
    }
    let store = Store::open(dir.path()).unwrap();
    let state = server::AppState::new(&server::ServeConfig {
        store,
        bind: "127.0.0.1:0".into(),
        config: server::ServerConfig {
            users: vec![server::config::UserEntry {
                name: "fixture-editor".into(),
                password_hash: server::auth::hash_password("fake-fixture-password").unwrap(),
            }],
            ..Default::default()
        },
        allow_hosts: vec![],
        open_browser: false,
    })
    .unwrap();
    let app = server::router(state);
    let login = app
        .clone()
        .oneshot(
            Request::post("/login")
                .header("host", "localhost")
                .header("origin", "http://localhost")
                .header("content-type", "application/x-www-form-urlencoded")
                .body(Body::from(
                    "name=fixture-editor&password=fake-fixture-password",
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let cookie = login.headers()[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    let response = app
        .oneshot(
            Request::get("/labels/crowd")
                .header("host", "localhost")
                .header("cookie", cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let bytes = axum::body::to_bytes(response.into_body(), 64 << 20)
        .await
        .unwrap();
    let page = Document::from(String::from_utf8(bytes.to_vec()).unwrap());
    assert_eq!(
        page.select(".label-carriers > h2").text().as_ref(),
        format!("Items ({total})")
    );
    assert_eq!(
        page.select(".label-carriers .items-count").text().as_ref(),
        format!(
            "{total} of {total} items · first {}; Open in Items to narrow it further",
            noted_core::limits::MAX_ITEM_ROWS
        )
    );
    let titles = carriers_of(&page);
    assert_eq!(titles.len(), noted_core::limits::MAX_ITEM_ROWS);
    assert_eq!(titles[0], "Note 00000");
    assert!(page.select("a[href='/items?label=crowd']").exists());
}

#[tokio::test]
async fn everything_that_shows_stored_data_on_the_label_page_lies_in_a_named_live_region() {
    let b = Browser::new().await;
    ops::define_label(
        &b.store,
        "unused",
        LabelDef::default(),
        Expect::Any,
        "fixture",
    )
    .unwrap();
    for name in ["hpc", "slurm", "unused"] {
        let page = b.get(&format!("/labels/{name}")).await;
        let regions: Vec<String> = page
            .select("main [data-live]")
            .iter()
            .map(|r| r.attr("data-live").unwrap().to_string())
            .collect();
        assert_eq!(regions, ["label", "items"], "{name}");
        let detail = page.select("main .label-detail");
        assert_eq!(detail.length(), 1, "{name}");
        for child in detail.children().iter() {
            assert!(child.has_attr("data-live"), "{name}: {}", child.html());
        }
        assert_eq!(
            page.select("main > :not(.label-detail, h1)").length(),
            0,
            "{name}"
        );
        for inside in [
            "[data-live=label] a.label, [data-live=label] span.label",
            "[data-live=label] form[data-draft] input[name=description]",
            "[data-live=label] nav.page-actions",
            "[data-live=items] > h2",
            "[data-live=items] > .items-count",
        ] {
            assert!(page.select(inside).exists(), "{name}: {inside}");
        }
        assert!(
            !page.select(".label-carriers > div[data-live]").exists(),
            "{name}"
        );
        assert_eq!(
            page.select("[data-live=items] > h2").text().as_ref(),
            page.select(".label-carriers > h2").text().as_ref()
        );
    }
}
