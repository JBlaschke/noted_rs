//! Browser form round trips of the editor and create pages (split from `tree_items.rs`).
#[allow(dead_code)] // each of the three test binaries uses a part of the shared browser
#[path = "dashboard_forms/by_fixture.rs"]
mod by_fixture;
use axum::http::header;
use by_fixture::{Browser, Form, document};
use noted_core::{ItemId, ops};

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
async fn deleted_item_retains_the_open_edit_without_writing() {
    let b = Browser::new("store-basic", false).await;
    let tree = b.get("/items").await;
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
async fn fifty_redirects_and_searches_observe_every_creation() {
    let b = Browser::new("store-basic", false).await;
    for round in 0..50 {
        let title = format!("Creation round {round}");
        let path = b.create(&title, "").await;
        assert_eq!(b.get(&path).await.select("main h1").text().as_ref(), title);
        // Search consumes AppState's index, whereas the v1 item handler loads the file.
        let search = b
            .get(&format!("/items?q=Creation+round+{round}&sort=best"))
            .await;
        assert!(search.select(&format!("ol a[href='{path}']")).exists());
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
