//! Browser form round trips of the editor and create pages (split from `tree_items.rs`).
#[allow(dead_code)] // each of the three test binaries uses a part of the shared browser
#[path = "dashboard_forms/by_fixture.rs"]
mod by_fixture;
use axum::http::header;
use by_fixture::{Browser, Form, document};
use noted_core::{DocPath, Expect, Index, Item, ItemId, Kind, ops, ops::Placement};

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

/// The value of the read-only "Parent" line of the page of an item that is gone.
fn gone_parent_line(doc: &dom_query::Document) -> Option<String> {
    let labels = doc.select("main fieldset label");
    let label = labels
        .iter()
        .find(|label| label.text().trim() == "Parent")?;
    let input = label.select("input[readonly]");
    assert!(input.exists(), "the line is read-only");
    assert!(input.attr("name").is_none(), "the line posts nothing");
    input.attr("value").map(|v| v.to_string())
}

#[tokio::test]
async fn the_page_of_an_item_that_is_gone_shows_the_parent_the_draft_chose() {
    let b = Browser::new("store-basic", false).await;
    let home = put(&b, "Home", Kind::Note, Placement::Last(None));
    let away = put(&b, "Away", Kind::Note, Placement::Last(None));
    let delete = |id: ItemId| {
        let index = Index::build(&b.store).unwrap();
        ops::delete_item(
            &b.store,
            &index,
            &id,
            ops::DeleteMode::Subtree,
            "fixture-device",
        )
        .unwrap();
    };
    let rounds = [
        (away.to_string(), format!("Away ({away})")),
        (String::new(), "top level".to_owned()),
    ];
    for (chosen, shown) in rounds {
        let note = put(&b, "Note", Kind::Note, Placement::Last(Some(home)));
        let mut stale = read_edit(&b, note).await;
        stale.set("parent", &chosen);
        delete(note);
        let (docs, seq) = (b.store.list().unwrap(), b.store.head_seq());
        let page = document(b.submit(&stale, 409).await).await;
        assert!(
            page.select("[role=alert]")
                .text()
                .contains("no longer exists")
        );
        assert_eq!(gone_parent_line(&page), Some(shown), "{chosen}");
        assert_eq!((b.store.list().unwrap(), b.store.head_seq()), (docs, seq));
    }
    // The parent that the draft chose is gone as well: the line still gives its id.
    let note = put(&b, "Note", Kind::Note, Placement::Last(Some(home)));
    let mut stale = read_edit(&b, note).await;
    stale.set("parent", &away.to_string());
    delete(away);
    delete(note);
    let page = document(b.submit(&stale, 409).await).await;
    assert_eq!(
        gone_parent_line(&page),
        Some(format!("Unavailable parent ({away})"))
    );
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

// The one-form editor (WP-137): details, parent and body in one save.

fn put(b: &Browser, title: &str, kind: Kind, place: Placement) -> ItemId {
    let index = Index::build(&b.store).unwrap();
    let new = ops::NewItem {
        title: title.into(),
        kind,
        place,
        ..Default::default()
    };
    ops::create_item(&b.store, &index, new, "fixture-device")
        .unwrap()
        .0
}

fn stored(b: &Browser, id: ItemId) -> Item {
    ops::load_item(&b.store, &id).unwrap().0
}

async fn read_edit(b: &Browser, id: ItemId) -> Form {
    Form::read(
        &b.get(&format!("/items/{id}/edit")).await,
        ".item-editor button",
    )
}

/// The paths written after `seq`, once each, in order of writing.
fn written_since(b: &Browser, seq: u64) -> Vec<String> {
    let mut paths: Vec<String> = Vec::new();
    for change in b.store.feed_changes(seq, 100).unwrap().changes {
        if !paths.contains(&change.path.to_string()) {
            paths.push(change.path.to_string());
        }
    }
    paths
}

fn events_of(b: &Browser, id: ItemId) -> String {
    let (bytes, _) = b.store.read(&DocPath::events(&id)).unwrap().unwrap();
    String::from_utf8(bytes).unwrap()
}

fn location(response: &axum::response::Response) -> String {
    response.headers()[header::LOCATION]
        .to_str()
        .unwrap()
        .to_owned()
}

#[tokio::test]
async fn one_form_saves_title_labels_due_and_parent_with_one_write() {
    let b = Browser::new("store-basic", false).await;
    let home = put(&b, "Home", Kind::Note, Placement::Last(None));
    let task = put(&b, "Task", Kind::Todo, Placement::Last(None));
    let before = stored(&b, task);
    let mut form = read_edit(&b, task).await;
    assert_eq!(form.values["parent"], "");
    form.set("title", "Renamed task");
    form.set("tags", "alpha, beta");
    form.set("due", "2027-02-03");
    form.set("parent", &home.to_string());
    let seq = b.store.head_seq();
    let response = b.submit(&form, 303).await;
    assert_eq!(location(&response), format!("/items/{task}"));
    let after = stored(&b, task);
    assert_eq!(after.title, "Renamed task");
    assert_eq!(after.parent, Some(home));
    assert_eq!(after.tags, ["alpha", "beta"]);
    assert_eq!(
        after.todo.as_ref().unwrap().due,
        Some("2027-02-03".parse().unwrap())
    );
    assert_eq!(after.position, before.position, "the position key stays");
    assert_eq!(after.body, before.body);
    assert_eq!(
        written_since(&b, seq),
        [
            DocPath::item(&task).to_string(),
            DocPath::events(&task).to_string()
        ]
    );
    let events = events_of(&b, task);
    assert_eq!(events.matches("\"type\":\"moved\"").count(), 1);
    assert_eq!(events.matches("\"type\":\"labels\"").count(), 1);
    assert_eq!(events.matches("\"type\":\"created\"").count(), 1);
}

#[tokio::test]
async fn a_save_without_a_move_is_one_update_and_writes_no_moved_event() {
    let b = Browser::new("store-basic", false).await;
    let home = put(&b, "Home", Kind::Note, Placement::Last(None));
    let note = put(&b, "Note", Kind::Note, Placement::Last(Some(home)));
    let mut form = read_edit(&b, note).await;
    assert_eq!(form.values["parent"], home.to_string());
    form.set("title", "Renamed");
    let seq = b.store.head_seq();
    b.submit(&form, 303).await;
    assert_eq!(stored(&b, note).parent, Some(home));
    assert_eq!(written_since(&b, seq), [DocPath::item(&note).to_string()]);
    assert!(!events_of(&b, note).contains("\"moved\""));
    // The root is the empty value, and a post that names no parent moves nothing.
    let mut form = read_edit(&b, note).await;
    form.values.remove("parent");
    form.set("title", "Renamed again");
    b.submit(&form, 303).await;
    assert_eq!(stored(&b, note).parent, Some(home));
    let mut form = read_edit(&b, note).await;
    form.set("parent", "");
    let seq = b.store.head_seq();
    b.submit(&form, 303).await;
    assert_eq!(stored(&b, note).parent, None);
    assert_eq!(
        written_since(&b, seq),
        [
            DocPath::item(&note).to_string(),
            DocPath::events(&note).to_string()
        ]
    );
}

#[tokio::test]
async fn a_changed_parent_places_the_item_among_its_new_siblings_by_position() {
    let b = Browser::new("store-basic", false).await;
    let home = put(&b, "Home", Kind::Note, Placement::Last(None));
    let aside = put(&b, "Aside", Kind::Note, Placement::Last(None));
    let kids: Vec<ItemId> = ["one", "two", "three"]
        .into_iter()
        .map(|t| put(&b, t, Kind::Note, Placement::Last(Some(home))))
        .collect();
    // Keys made in the same way under another parent: `moved` lies between the first two.
    let first = put(&b, "first", Kind::Note, Placement::Last(Some(aside)));
    put(&b, "second", Kind::Note, Placement::Last(Some(aside)));
    let moved = put(&b, "Moved", Kind::Note, Placement::After(first));
    let key = |id: ItemId| stored(&b, id).position;
    assert!(key(kids[0]) < key(moved) && key(moved) < key(kids[1]));
    assert!(key(kids[1]) < key(kids[2]));
    let before = key(moved);
    let mut form = read_edit(&b, moved).await;
    form.set("parent", &home.to_string());
    b.submit(&form, 303).await;
    let index = Index::build(&b.store).unwrap();
    assert_eq!(
        index.children(&home),
        [kids[0], moved, kids[1], kids[2]],
        "between its neighbours, not last"
    );
    assert_eq!(key(moved), before, "the key is not computed again");
    // The same key as a sibling's: the order of the siblings is `(position, id)`.
    let twin_home = put(&b, "Twin home", Kind::Note, Placement::Last(None));
    let twin = put(&b, "Twin", Kind::Note, Placement::Last(Some(twin_home)));
    assert_eq!(key(twin), key(kids[0]));
    let mut form = read_edit(&b, twin).await;
    form.set("parent", &home.to_string());
    b.submit(&form, 303).await;
    let index = Index::build(&b.store).unwrap();
    let mut expected: Vec<_> = index
        .children(&home)
        .iter()
        .map(|id| (key(*id), *id))
        .collect();
    expected.sort();
    let order: Vec<_> = expected.into_iter().map(|(_, id)| id).collect();
    assert_eq!(index.children(&home), order);
    assert_eq!(index.children(&home).len(), 5);
}

#[tokio::test]
async fn a_refused_parent_is_422_with_the_typed_fields_and_writes_nothing() {
    let b = Browser::new("store-basic", false).await;
    let top = put(&b, "Top", Kind::Note, Placement::Last(None));
    let below = put(&b, "Below", Kind::Note, Placement::Last(Some(top)));
    let ghost = "01ARZ3NDEKTSV4RRFFQ69G5FAV";
    for (parent, reason) in [
        (below.to_string(), "cycle"),
        (top.to_string(), "itself"),
        (ghost.to_string(), "unknown"),
        ("not an id".to_string(), "invalid parent id"),
    ] {
        let mut form = read_edit(&b, top).await;
        form.set("title", "Typed title");
        form.set("tags", "typed");
        form.set("body", "typed\r\nbody");
        form.values.insert("parent".into(), parent.clone());
        let (docs, seq) = (b.store.list().unwrap(), b.store.head_seq());
        let rejected = document(b.submit(&form, 422).await).await;
        assert!(rejected.select("[role=alert]").exists(), "{reason}");
        assert!(rejected.select("form[data-unsaved]").exists(), "{reason}");
        let held = Form::read(&rejected, "form[data-unsaved] button");
        assert_eq!(held.values["title"], "Typed title", "{reason}");
        assert_eq!(held.values["tags"], "typed", "{reason}");
        assert_eq!(held.values["body"], "typed\r\nbody", "{reason}");
        assert_eq!(held.values["hash"], form.values["hash"], "{reason}");
        // The typed parent is the ticked radio where the tree draws a row for it (a gone parent
        // has one); the item itself, its subtree and what is no id have no row, so none is ticked.
        let ticked: Vec<_> = rejected
            .select("[data-tree] input[name=parent][checked]")
            .iter()
            .map(|radio| radio.attr("value").unwrap().to_string())
            .collect();
        if reason == "unknown" {
            assert_eq!(ticked, std::slice::from_ref(&parent), "{reason}");
        } else {
            assert!(ticked.is_empty(), "{reason}: {ticked:?}");
            assert!(
                held.values.contains_key("parent"),
                "the tree is still drawn: {reason}"
            );
        }
        assert_eq!(b.store.list().unwrap(), docs, "{reason}");
        assert_eq!(b.store.head_seq(), seq, "{reason}");
    }
}

#[tokio::test]
async fn a_stale_save_with_a_changed_parent_is_409_and_keeps_every_typed_field() {
    let b = Browser::new("store-basic", false).await;
    let home = put(&b, "Home", Kind::Note, Placement::Last(None));
    let note = put(&b, "Note", Kind::Note, Placement::Last(None));
    let mut stale = read_edit(&b, note).await;
    ops::update_item(
        &b.store,
        &note,
        ops::ItemPatch {
            title: Some("Changed elsewhere".into()),
            ..Default::default()
        },
        Expect::Any,
        "fixture-device",
    )
    .unwrap();
    stale.set("title", "Typed title");
    stale.set("tags", "typed");
    stale.set("body", "typed body");
    stale.set("parent", &home.to_string());
    let (docs, seq) = (b.store.list().unwrap(), b.store.head_seq());
    let conflict = document(b.submit(&stale, 409).await).await;
    assert!(conflict.select("form[data-unsaved]").exists());
    assert!(
        conflict
            .select("section.card")
            .text()
            .contains("Changed elsewhere")
    );
    let retry = Form::read(&conflict, "form[data-unsaved] button");
    assert_eq!(retry.values["title"], "Typed title");
    assert_eq!(retry.values["tags"], "typed");
    assert_eq!(retry.values["body"], "typed body");
    assert_eq!(retry.values["parent"], home.to_string());
    assert_ne!(retry.values["hash"], stale.values["hash"]);
    assert_eq!(b.store.list().unwrap(), docs);
    assert_eq!(b.store.head_seq(), seq);
    // Saved again against the current version it is one write that moves the item.
    b.submit(&retry, 303).await;
    let after = stored(&b, note);
    assert_eq!(
        (after.title.as_str(), after.parent),
        ("Typed title", Some(home))
    );
}

/// The item moved by someone else, behind the open form's back.
fn move_elsewhere(b: &Browser, id: ItemId, to: Option<ItemId>) {
    let index = Index::build(&b.store).unwrap();
    ops::move_item(
        &b.store,
        &index,
        &id,
        Placement::Last(to),
        Expect::Any,
        "fixture-device",
    )
    .unwrap();
}

fn patch_elsewhere(b: &Browser, id: ItemId, patch: ops::ItemPatch) {
    ops::update_item(&b.store, &id, patch, Expect::Any, "fixture-device").unwrap();
}

/// The `dd` of the line called `label` in the "Current version" of a 409 page.
fn current_value(doc: &dom_query::Document, label: &str) -> Option<String> {
    let values = doc.select("section.card dl.values");
    values
        .select("dt")
        .iter()
        .zip(values.select("dd").iter())
        .find(|(dt, _)| dt.text().as_ref() == label)
        .map(|(_, dd)| dd.text().to_string())
}

/// The sentence beside the Parent control that says what saving does.
fn parent_note(doc: &dom_query::Document) -> Option<String> {
    doc.select(".editor-details p")
        .iter()
        .map(|p| p.text().to_string())
        .find(|text| text.contains("Saving will move"))
}

#[tokio::test]
async fn a_stale_save_after_a_move_elsewhere_shows_where_the_item_is_and_what_saving_does() {
    let b = Browser::new("store-basic", false).await;
    let home = put(&b, "Home", Kind::Note, Placement::Last(None));
    let away = put(&b, "Away", Kind::Note, Placement::Last(None));
    let note = put(&b, "Note", Kind::Note, Placement::Last(Some(home)));
    let mut stale = read_edit(&b, note).await;
    assert_eq!(stale.values["parent"], home.to_string());
    stale.set("body", "typed only in the body");
    move_elsewhere(&b, note, Some(away));
    let (docs, seq) = (b.store.list().unwrap(), b.store.head_seq());
    let conflict = document(b.submit(&stale, 409).await).await;
    assert_eq!(b.store.list().unwrap(), docs);
    assert_eq!(b.store.head_seq(), seq);
    // "Current version" names the stored parent as it names the stored title.
    let shown = current_value(&conflict, "Parent").expect("a Parent line in Current version");
    assert!(
        shown.contains("Away") && shown.contains(&away.to_string()),
        "{shown}"
    );
    assert!(!shown.contains("Home"), "{shown}");
    // The draft keeps the parent that its author saw, and a sentence says what a save does.
    let retry = Form::read(&conflict, "form[data-unsaved] button");
    assert_eq!(retry.values["parent"], home.to_string());
    let said = parent_note(&conflict).expect("a sentence beside the Parent control");
    assert!(said.contains("now under “Away”"), "{said}");
    assert!(said.contains("move it under “Home”"), "{said}");
    // The sentence is true: the retry puts the item back under the parent that is shown.
    b.submit(&retry, 303).await;
    assert_eq!(stored(&b, note).parent, Some(home));

    // The same for a move to the top level.
    let mut stale = read_edit(&b, note).await;
    stale.set("body", "typed again");
    move_elsewhere(&b, note, None);
    let conflict = document(b.submit(&stale, 409).await).await;
    assert_eq!(
        current_value(&conflict, "Parent").as_deref(),
        Some("top level")
    );
    let said = parent_note(&conflict).expect("a sentence beside the Parent control");
    assert!(said.contains("now at the top level"), "{said}");
    assert!(said.contains("move it under “Home”"), "{said}");
    // A draft that asks for the top level says so as well.
    let stale = read_edit(&b, note).await;
    assert_eq!(stale.values["parent"], "");
    move_elsewhere(&b, note, Some(home));
    let conflict = document(b.submit(&stale, 409).await).await;
    let said = parent_note(&conflict).expect("a sentence beside the Parent control");
    assert!(said.contains("now under “Home”"), "{said}");
    assert!(said.contains("move it to the top level"), "{said}");
}

#[tokio::test]
async fn a_stale_save_that_met_no_move_names_the_parent_and_adds_no_sentence() {
    let b = Browser::new("store-basic", false).await;
    let home = put(&b, "Home", Kind::Note, Placement::Last(None));
    let note = put(&b, "Note", Kind::Note, Placement::Last(Some(home)));
    let top = put(&b, "Top", Kind::Note, Placement::Last(None));
    for (item, expected) in [(note, "Home"), (top, "top level")] {
        let mut stale = read_edit(&b, item).await;
        stale.set("title", "Typed title");
        patch_elsewhere(
            &b,
            item,
            ops::ItemPatch {
                title: Some(format!("Changed elsewhere {expected}")),
                ..Default::default()
            },
        );
        let conflict = document(b.submit(&stale, 409).await).await;
        let shown = current_value(&conflict, "Parent").expect("a Parent line");
        assert!(shown.contains(expected), "{shown}");
        if item == note {
            assert!(shown.contains(&home.to_string()), "{shown}");
        }
        assert_eq!(parent_note(&conflict), None, "{expected}");
    }
}

#[tokio::test]
async fn a_stale_save_after_labels_or_due_were_removed_elsewhere_says_they_are_none_now() {
    let b = Browser::new("store-basic", false).await;
    let task = put(&b, "Task", Kind::Todo, Placement::Last(None));
    patch_elsewhere(
        &b,
        task,
        ops::ItemPatch {
            tags: Some(vec!["alpha".into()]),
            due: Some(Some("2027-02-03".parse().unwrap())),
            ..Default::default()
        },
    );
    let mut stale = read_edit(&b, task).await;
    stale.set("body", "typed");
    patch_elsewhere(
        &b,
        task,
        ops::ItemPatch {
            tags: Some(vec![]),
            due: Some(None),
            ..Default::default()
        },
    );
    let conflict = document(b.submit(&stale, 409).await).await;
    assert_eq!(current_value(&conflict, "Tags").as_deref(), Some("none"));
    assert_eq!(current_value(&conflict, "Due").as_deref(), Some("none"));
    let retry = Form::read(&conflict, "form[data-unsaved] button");
    assert_eq!(retry.values["tags"], "alpha");
    assert_eq!(retry.values["due"], "2027-02-03");
    // Where the draft holds no labels and no date either, nothing is added to the list.
    let mut stale = read_edit(&b, task).await;
    stale.set("body", "typed");
    patch_elsewhere(
        &b,
        task,
        ops::ItemPatch {
            title: Some("Retitled".into()),
            ..Default::default()
        },
    );
    let conflict = document(b.submit(&stale, 409).await).await;
    assert_eq!(current_value(&conflict, "Tags"), None);
    assert_eq!(current_value(&conflict, "Due"), None);
}

#[tokio::test]
async fn the_parent_select_leaves_out_the_item_and_its_subtree_and_names_an_unknown_parent() {
    let b = Browser::new("store-basic", false).await;
    let top = put(&b, "Top", Kind::Note, Placement::Last(None));
    let below = put(&b, "Below", Kind::Note, Placement::Last(Some(top)));
    let deep = put(&b, "Deep", Kind::Note, Placement::Last(Some(below)));
    let side = put(&b, "Side", Kind::Note, Placement::Last(None));
    let doc = b.get(&format!("/items/{top}/edit")).await;
    assert!(!doc.select("select[name=parent]").exists());
    let options: Vec<String> = doc
        .select("[data-tree] input[type=radio][name=parent]")
        .iter()
        .filter_map(|o| o.attr("value").map(|v| v.to_string()))
        .collect();
    for gone in [top, below, deep] {
        assert!(!options.contains(&gone.to_string()), "{gone}");
    }
    assert!(options.contains(&side.to_string()));
    assert!(options.contains(&String::new()));
    assert!(
        doc.select(&format!("[data-tree] li[data-tree-item='{top}'] input"))
            .length()
            == 0,
        "the item is drawn dimmed, with no radio"
    );
    // A parent that no longer exists stays selected and a save keeps it.
    let ghost: ItemId = "01ARZ3NDEKTSV4RRFFQ69G5FAV".parse().unwrap();
    let (mut orphan, hash) = ops::load_item(&b.store, &side).unwrap();
    orphan.parent = Some(ghost);
    b.store
        .write(
            &DocPath::item(&side),
            &orphan.to_bytes(),
            Expect::Hash(hash),
            "fixture-device",
        )
        .unwrap();
    let doc = b.get(&format!("/items/{side}/edit")).await;
    let selected = doc.select("[data-tree] input[type=radio][name=parent][checked]");
    assert_eq!(selected.length(), 1);
    assert_eq!(selected.attr("value").unwrap().as_ref(), ghost.to_string());
    let row = doc.select(&format!("[data-tree] li[data-tree-item='{ghost}']"));
    assert_eq!(
        row.text().trim(),
        format!("Unavailable parent ({ghost})"),
        "the gone parent is named with its id"
    );
    let mut form = read_edit(&b, side).await;
    assert_eq!(form.values["parent"], ghost.to_string());
    form.set("title", "Still orphaned");
    let seq = b.store.head_seq();
    b.submit(&form, 303).await;
    assert_eq!(stored(&b, side).parent, Some(ghost));
    assert_eq!(written_since(&b, seq), [DocPath::item(&side).to_string()]);
}

#[tokio::test]
async fn saving_the_details_keeps_every_byte_of_the_body() {
    let b = Browser::new("store-basic", false).await;
    let home = put(&b, "Home", Kind::Note, Placement::Last(None));
    let task = put(&b, "Task", Kind::Todo, Placement::Last(None));
    let body = "\nleft\0right\rnext\r\nlast\\0�\n";
    let patch = ops::ItemPatch {
        body: Some(body.into()),
        ..Default::default()
    };
    ops::update_item(&b.store, &task, patch, Expect::Any, "fixture-device").unwrap();
    let home_text = home.to_string();
    let edits: [(&str, &str); 4] = [
        ("title", "Only the title"),
        ("tags", "only, labels"),
        ("due", "2027-05-06"),
        ("parent", home_text.as_str()),
    ];
    for (name, value) in edits {
        let mut form = read_edit(&b, task).await;
        assert_eq!(form.values["escaped_body"], "true");
        form.set(name, value);
        b.submit(&form, 303).await;
        assert_eq!(stored(&b, task).body, body, "{name}");
    }
    let after = stored(&b, task);
    assert_eq!(after.parent, Some(home));
    assert_eq!(after.tags, ["labels", "only"]);
}

#[tokio::test]
async fn a_line_break_or_nul_in_a_detail_is_422_and_nothing_is_written() {
    let b = Browser::new("store-basic", false).await;
    let home = put(&b, "Home", Kind::Note, Placement::Last(None));
    let task = put(&b, "Task", Kind::Todo, Placement::Last(None));
    for name in ["title", "tags", "due", "parent"] {
        for bad in ["a\nb", "a\rb", "a\0b", "a\r\nb"] {
            let mut form = read_edit(&b, task).await;
            form.set("body", "typed");
            form.set(name, bad);
            if name == "parent" {
                form.set("parent", &format!("{home}{bad}"));
            }
            let (docs, seq) = (b.store.list().unwrap(), b.store.head_seq());
            let rejected = document(b.submit(&form, 422).await).await;
            assert!(rejected.select("form[data-unsaved]").exists(), "{name}");
            assert_eq!(b.store.list().unwrap(), docs, "{name} {bad:?}");
            assert_eq!(b.store.head_seq(), seq, "{name} {bad:?}");
        }
    }
    let mut new = Form::read(&b.get("/items/new").await, ".item-editor button");
    new.set("title", "new\nitem");
    let seq = b.store.head_seq();
    b.submit(&new, 422).await;
    assert_eq!(b.store.head_seq(), seq);
}

/// The names of the form's controls, once each, in order; the CSRF token and the revision
/// control belong to every form and are left out.
fn control_names(doc: &dom_query::Document) -> Vec<String> {
    let mut names: Vec<String> = doc
        .select("form.item-editor input[name], form.item-editor select[name], form.item-editor textarea[name], form.item-editor button[name]")
        .iter()
        .filter_map(|c| c.attr("name").map(|n| n.to_string()))
        .filter(|n| n != "csrf" && !n.starts_with("revision-"))
        .collect();
    names.sort();
    names.dedup();
    names
}

#[tokio::test]
async fn the_named_controls_are_exactly_the_ones_the_save_reads() {
    let b = Browser::new("store-basic", false).await;
    let task = put(&b, "Task", Kind::Todo, Placement::Last(None));
    let edit = b.get(&format!("/items/{task}/edit")).await;
    assert_eq!(
        control_names(&edit),
        ["body", "due", "hash", "intent", "parent", "tags", "title"]
    );
    // The label picker belongs to a script and posts nothing; the parent is no picker, its radios
    // are the controls named `parent` and the page has no other.
    let picks = edit.select("[data-pick]");
    assert_eq!(picks.length(), 1);
    assert!(
        !edit
            .select("[data-pick] [name], [data-pick][name]")
            .exists()
    );
    assert!(!edit.select("[data-pick=parent]").exists());
    let parents = edit.select("[name=parent]");
    assert!(parents.length() > 1);
    assert!(
        parents
            .iter()
            .all(|c| c.is("[data-tree] input[type=radio]"))
    );
    assert_eq!(edit.select("[name=parent][checked]").length(), 1);
    assert!(edit.select("input[name=csrf]").exists());
    assert_eq!(edit.select("input[name^=revision-]").length(), 1);
    // Kind and Workflow are controls where an item is created, and `child` says it is a child.
    // The button "Create and edit stages" (`then`) is the create's, for a todo only.
    let new = b.get(&format!("/items/new?kind=todo&parent={task}")).await;
    assert_eq!(
        control_names(&new),
        [
            "body", "due", "intent", "kind", "parent", "tags", "then", "title", "workflow"
        ]
    );
    // A body with a NUL is posted escaped, and says so.
    let patch = ops::ItemPatch {
        body: Some("a\0b".into()),
        ..Default::default()
    };
    ops::update_item(&b.store, &task, patch, Expect::Any, "fixture-device").unwrap();
    let escaped = b.get(&format!("/items/{task}/edit")).await;
    assert_eq!(
        control_names(&escaped),
        [
            "body",
            "due",
            "escaped_body",
            "hash",
            "intent",
            "parent",
            "tags",
            "title"
        ]
    );
}

/// The rows of a picker as (value, checked, markup of the option's text).
fn pick_rows(doc: &dom_query::Document, field: &str) -> Vec<(String, bool, String)> {
    doc.select(&format!("[data-pick={field}] [data-pick-list] > label"))
        .iter()
        .map(|label| {
            let input = label.select("input");
            (
                input.attr("value").unwrap().to_string(),
                input.attr("checked").is_some(),
                label.select("span").first().inner_html().to_string(),
            )
        })
        .collect()
}

#[tokio::test]
async fn the_pickers_hold_the_rows_that_a_script_shows_in_the_summaries() {
    const T1: &str = "01M8RQKSEG0000000000000002";
    const HOPPER: &str = "01M8RQKTDR0000000000000003";
    let b = Browser::new("store-v12", false).await;
    let edit = b.get(&format!("/items/{T1}/edit")).await;
    // Labels: a row is the pill of its label as the item page draws it (the colour class only
    // where the label has a colour), ticked as the field says; the field is the one that posts.
    let rows = pick_rows(&edit, "tags");
    let row = |name: &str| rows.iter().find(|(value, ..)| value == name).unwrap();
    for coloured in ["doing", "hpc"] {
        let (_, checked, html) = row(coloured);
        assert!(checked, "{coloured}");
        assert_eq!(
            html,
            &format!("<span class=\"label l-{coloured}\">{coloured}</span>")
        );
    }
    assert_eq!(row("reading").2, "<span class=\"label\">reading</span>");
    assert!(!row("reading").1 && !row("todo").1);
    let tags = edit.select("input[name=tags]");
    assert_eq!(tags.attr("value").as_deref(), Some("doing, hpc"));
    // Parent: a row is the radio of one item, whole title in its `title`; the present parent is
    // the one ticked radio, with its path open, and "Top level" is the radio with the value "".
    assert!(
        !edit
            .select("[data-pick=parent], select[name=parent]")
            .exists()
    );
    let tree = edit.select("[data-tree=parent]");
    assert_eq!(
        tree.select("li[data-tree-item=''] input[type=radio]")
            .attr("value")
            .as_deref(),
        Some("")
    );
    let ticked = tree.select("input[name=parent][checked]");
    assert_eq!(ticked.length(), 1);
    let present = ticked.attr("value").unwrap().to_string();
    let row = tree.select(&format!("li[data-tree-item='{present}'] .ptree-title"));
    assert_eq!(row.first().attr("title").as_deref(), Some("Operations"));
    let path = tree.select("details:has(> ul input[name=parent][checked])");
    assert!(path.iter().all(|d| d.attr("open").is_some()));
    let hopper = tree.select(&format!("li[data-tree-item='{HOPPER}'] .ptree-title"));
    assert_eq!(
        hopper.first().attr("title").as_deref(),
        Some("Onboard new user: G. Hopper")
    );
    // The summary of the field is the path, which a script keeps in step with the ticked radio.
    let chosen = edit.select("[data-tree-chosen]");
    assert!(chosen.first().text().ends_with("Operations"));
    // Without a script the field is the pop-over's radios, drawn open or closed by the page's own
    // `details`, with a Cancel that a script shows and a form that posts the ticked one.
    let pop = edit.select("details[data-pop]:has([data-tree=parent])");
    assert_eq!(pop.length(), 1);
    assert!(pop.select("summary").exists());
    assert!(pop.select(".pop-panel a[data-cancel]").exists());
    assert!(
        edit.select("div[hidden]:has([data-tree=parent])")
            .is_empty()
    );
    let wrapper = edit.select("div[hidden]:has([data-pick=tags])");
    assert_eq!(wrapper.length(), 1);
    assert!(wrapper.select("[data-pop] > summary").exists());
    assert!(
        wrapper
            .select("[data-pop] .pop-panel a[data-cancel]")
            .exists()
    );
    // A refused save draws both again from what was posted: the ticks, the chosen radio and its path.
    let mut stale = Form::read(&edit, ".item-editor button");
    assert_eq!(stale.values["parent"], present);
    stale.set("tags", "hpc, reading");
    stale.set("parent", HOPPER);
    let id: ItemId = T1.parse().unwrap();
    patch_elsewhere(
        &b,
        id,
        ops::ItemPatch {
            title: Some("Retitled".into()),
            ..Default::default()
        },
    );
    let conflict = document(b.submit(&stale, 409).await).await;
    assert_eq!(
        conflict.select("input[name=tags]").attr("value").as_deref(),
        Some("hpc, reading")
    );
    let ticked = |field: &str| -> Vec<String> {
        pick_rows(&conflict, field)
            .into_iter()
            .filter(|r| r.1)
            .map(|r| r.0)
            .collect()
    };
    assert_eq!(ticked("tags"), ["hpc", "reading"]);
    let chosen = conflict.select("[data-tree=parent] input[name=parent][checked]");
    assert_eq!(chosen.length(), 1);
    assert_eq!(chosen.attr("value").as_deref(), Some(HOPPER));
    assert!(
        conflict
            .select("[data-tree-chosen]")
            .first()
            .text()
            .ends_with("Onboard new user: G. Hopper")
    );
    assert!(conflict.select("form[data-unsaved]").exists());
}

#[tokio::test]
async fn kind_and_workflow_are_controls_only_where_an_item_is_created() {
    let b = Browser::new("store-basic", false).await;
    let index = Index::build(&b.store).unwrap();
    let new = ops::NewItem {
        title: "Flow".into(),
        kind: Kind::Todo,
        workflow: Some("new-user-account".into()),
        ..Default::default()
    };
    let task = ops::create_item(&b.store, &index, new, "fixture-device")
        .unwrap()
        .0;
    let edit = b.get(&format!("/items/{task}/edit")).await;
    assert!(!edit.select("[name=kind], [name=workflow]").exists());
    let details = edit.select("[aria-label=Details]").text();
    assert!(details.contains("Todo"), "{details}");
    assert!(details.contains("New user account"), "{details}");
    let created = b.get("/items/new?kind=todo").await;
    assert_eq!(created.select("input[type=radio][name=kind]").length(), 2);
    assert!(
        created
            .select("input[type=radio][name=kind][value=todo]")
            .is("[checked]")
    );
    assert!(
        created
            .select("select[name=workflow] option[value=new-user-account]")
            .exists()
    );
    let before = b.store.read(&DocPath::item(&task)).unwrap().unwrap().0;
    let mut form = read_edit(&b, task).await;
    form.values.insert("kind".into(), "note".into());
    form.values.insert("workflow".into(), "other".into());
    form.set("title", "Flow again");
    b.submit(&form, 303).await;
    let after = stored(&b, task);
    assert_eq!(after.kind, Kind::Todo);
    assert_eq!(
        after.todo.as_ref().unwrap().workflow.as_deref(),
        Some("new-user-account")
    );
    assert_eq!(after.title, "Flow again");
    assert_ne!(
        b.store.read(&DocPath::item(&task)).unwrap().unwrap().0,
        before
    );
    // A kind that does not parse is not read from an existing item at all.
    let mut form = read_edit(&b, task).await;
    form.values.insert("kind".into(), "nonsense".into());
    b.submit(&form, 303).await;
    assert_eq!(stored(&b, task).kind, Kind::Todo);
}

#[tokio::test]
async fn a_labels_change_through_the_pickers_value_in_tags_writes_once() {
    let b = Browser::new("store-basic", false).await;
    let note = put(&b, "Note", Kind::Note, Placement::Last(None));
    let patch = ops::ItemPatch {
        tags: Some(vec!["alpha".into(), "beta".into()]),
        ..Default::default()
    };
    ops::update_item(&b.store, &note, patch, Expect::Any, "fixture-device").unwrap();
    let mut form = read_edit(&b, note).await;
    assert_eq!(form.values["tags"], "alpha, beta");
    // What the picker does to the text field: one word added, one word removed.
    form.set("tags", "alpha, gamma");
    form.set("body", "and the text beside it");
    let seq = b.store.head_seq();
    b.submit(&form, 303).await;
    assert_eq!(stored(&b, note).tags, ["alpha", "gamma"]);
    assert_eq!(stored(&b, note).body, "and the text beside it");
    assert_eq!(
        written_since(&b, seq),
        [
            DocPath::item(&note).to_string(),
            DocPath::events(&note).to_string()
        ]
    );
    assert_eq!(
        events_of(&b, note).matches("\"type\":\"labels\"").count(),
        2,
        "one event for the first change and one for this"
    );
    // The same labels in another order are no change of the set: no event.
    let mut form = read_edit(&b, note).await;
    form.set("tags", "gamma alpha");
    let seq = b.store.head_seq();
    b.submit(&form, 303).await;
    assert!(
        !written_since(&b, seq).contains(&DocPath::events(&note).to_string()),
        "a reorder keeps the set"
    );
}

#[tokio::test]
async fn a_create_never_replaces_an_item_and_checks_that_the_path_is_absent() {
    let b = Browser::new("store-basic", false).await;
    let mut form = Form::read(&b.get("/items/new").await, ".item-editor button");
    form.set("title", "Twice");
    form.set("body", "typed once");
    let first = location(&b.submit(&form, 303).await);
    let second = location(&b.submit(&form, 303).await);
    assert_ne!(first, second, "each post makes a new item");
    for path in [&first, &second] {
        let id: ItemId = path.strip_prefix("/items/").unwrap().parse().unwrap();
        assert_eq!(stored(&b, id).title, "Twice");
        assert_eq!(stored(&b, id).body, "typed once");
    }
    // Under a parent, in the same form: the item is the parent's last child.
    let parent: ItemId = first.strip_prefix("/items/").unwrap().parse().unwrap();
    let mut child = Form::read(
        &b.get(&format!("/items/new?parent={parent}")).await,
        ".item-editor button",
    );
    assert_eq!(child.values["parent"], parent.to_string());
    child.set("title", "Below");
    let path = location(&b.submit(&child, 303).await);
    let id: ItemId = path.strip_prefix("/items/").unwrap().parse().unwrap();
    assert_eq!(stored(&b, id).parent, Some(parent));
}

#[tokio::test]
async fn the_panes_are_named_by_the_page_and_the_tabs_and_switch_by_the_script() {
    let b = Browser::new("store-basic", false).await;
    let task = put(&b, "Task", Kind::Todo, Placement::Last(None));
    let page = b.get(&format!("/items/{task}/edit")).await;
    assert_eq!(
        page.select(".editor-field > label > .editor-head")
            .text()
            .as_ref(),
        "Markdown body"
    );
    let preview = page.select(".editor-preview");
    assert!(preview.is("[hidden]"));
    assert_eq!(preview.select(".editor-head").text().as_ref(), "Preview");
    assert!(preview.select("[data-editor-preview][hidden]").exists());
    assert_eq!(
        page.select("[aria-label=Details] > .editor-head")
            .text()
            .as_ref(),
        "Details"
    );
    // No tab or switch is in the markup: the script adds them for the window it is in.
    assert!(!page.select("[aria-pressed]").exists());
    assert!(
        !page
            .select("[role=group][aria-label='Editor pane']")
            .exists()
    );
    let glue = include_str!("../assets/editor-glue.js");
    assert!(glue.contains("button(tabs, 'Write'"));
    assert!(glue.contains("button(tabs, 'Read'"));
    assert!(glue.contains("button(controls, 'Preview'"));
    assert!(!glue.contains("button(tabs, 'Preview'"));
    assert!(!glue.contains("button(tabs, 'Edit'"));
    // The submit button without a script stays and renders the draft under the panes.
    let mut form = Form::read(&page, "button[value=preview]");
    assert_eq!(
        page.select("button[value=preview]").text().as_ref(),
        "Preview"
    );
    form.set("body", "**drafted**");
    let drawn = document(b.submit(&form, 200).await).await;
    assert_eq!(
        drawn.select("section.editor-draft strong").text().as_ref(),
        "drafted"
    );
    assert_eq!(
        drawn.select("section.editor-draft > h2").text().as_ref(),
        "Preview"
    );
    assert!(drawn.select("form[data-unsaved]").exists());
}

#[tokio::test]
async fn the_stage_text_and_resource_note_pages_have_no_details_column_and_keep_their_forms() {
    let b = Browser::new("store-basic", false).await;
    for (path, name, action, hidden) in [
        (
            "/items/01M9FFQXW3BXVFA0N05TY65W3N/stages/x0n4ke/text",
            "text",
            "/items/01M9FFQXW3BXVFA0N05TY65W3N/stages",
            "action",
        ),
        (
            "/items/01M9SY6DNVZS8JAG15ZS5YMNRZ/resources/r8c1dn/note",
            "text",
            "/items/01M9SY6DNVZS8JAG15ZS5YMNRZ/resources/r8c1dn/note",
            "hash",
        ),
    ] {
        let page = b.get(path).await;
        let form = page.select("form.item-editor");
        assert_eq!(form.attr("action").unwrap().as_ref(), action, "{path}");
        assert!(form.is("[data-draft]"));
        assert!(
            page.select(&format!("textarea[name={name}][data-editor][data-preview]"))
                .exists()
        );
        assert!(
            page.select(&format!("form [name={hidden}]")).exists(),
            "{path}"
        );
        assert!(page.select("a[data-cancel]").exists());
        assert!(
            !page
                .select("[aria-label=Details], .editor-details")
                .exists(),
            "{path}"
        );
        // The editor page frame (WP-143): the bar above and a grid that holds editor fields only.
        assert!(
            page.select("main.page-content > form.item-editor.editor-page.card > div.editor-bar")
                .exists(),
            "{path}"
        );
        assert!(
            page.select("form.item-editor > div.editor-grid > .editor-field")
                .exists(),
            "{path}"
        );
        assert!(
            !page
                .select("div.editor-grid > :not(.editor-field)")
                .exists(),
            "{path}"
        );
        assert!(
            !page
                .select("[name=title], [name=tags], [name=due], [name=parent], [name=kind]")
                .exists(),
            "{path}"
        );
        assert!(page.select(".editor-field .editor-preview").exists());
    }
}

// The two checks that need a browser: `editor-glue.js` with a stub editor, and the geometry of the
// three panes. Both start Node (no npm) with Chromium over the DevTools pipe; set `CHROME_BIN` to use
// another Chromium than Google Chrome on macOS.

/// The driver: `node driver.mjs ORIGIN MODE PATH`, exit status 0 when every check held.
const DRIVER: &str = r####"
import {spawn} from 'node:child_process';
import {mkdtemp, rm} from 'node:fs/promises';
import {join} from 'node:path';
import {tmpdir} from 'node:os';

const [origin, mode, path] = process.argv.slice(2);
const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));
const failed = [];
const check = (name, ok, detail = '') => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${name}${ok ? '' : ' ' + detail}`);
  if (!ok) failed.push(name);
};
const near = (a, b, by = 0.6) => Math.abs(a - b) <= by;

const profile = await mkdtemp(join(tmpdir(), 'noted-editor-'));
const chrome = spawn(process.env.CHROME_BIN || '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome', [
  '--headless', '--remote-debugging-pipe', `--user-data-dir=${profile}`, '--disable-background-networking',
  '--no-first-run', '--disable-component-update', '--disable-sync', '--no-proxy-server', '--hide-scrollbars',
  '--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1, EXCLUDE localhost', 'about:blank',
], {stdio: ['ignore', 'ignore', 'ignore', 'pipe', 'pipe']});
const closed = new Promise(resolve => chrome.once('close', resolve));
const pending = new Map();
const listeners = [];
let serial = 0, buffer = '';
chrome.stdio[4].setEncoding('utf8').on('data', chunk => {
  const parts = (buffer + chunk).split('\0');
  buffer = parts.pop();
  for (const part of parts) {
    const packet = JSON.parse(part);
    pending.get(packet.id)?.(packet);
    for (const listener of listeners) listener(packet);
  }
});
const call = (method, params = {}, sessionId) => new Promise((resolve, reject) => {
  const id = ++serial;
  const timer = setTimeout(() => reject(Error(`timeout: ${method}`)), 20000);
  pending.set(id, packet => {
    clearTimeout(timer);
    pending.delete(id);
    if (packet.error) reject(Error(JSON.stringify(packet.error))); else resolve(packet.result);
  });
  chrome.stdio[3].write(JSON.stringify({id, method, params, sessionId}) + '\0');
});

try {
  const {targetId} = await call('Target.createTarget', {url: 'about:blank'});
  const {sessionId} = await call('Target.attachToTarget', {targetId, flatten: true});
  const send = (method, params) => call(method, params, sessionId);
  await send('Page.enable');
  await send('Runtime.enable');
  const js = async expression => {
    const {result, exceptionDetails} = await send('Runtime.evaluate', {expression, returnByValue: true, awaitPromise: true});
    if (exceptionDetails) throw Error(exceptionDetails.exception?.description || exceptionDetails.text);
    return result.value;
  };
  const until = async (expression, what) => {
    for (let i = 0; i < 100; i++) {
      if (await js(expression)) return;
      await sleep(100);
    }
    throw Error('timed out waiting for ' + what);
  };
  const go = async url => {
    let done;
    const loaded = new Promise(resolve => { done = resolve; });
    const listener = packet => { if (packet.method === 'Page.loadEventFired') done(); };
    listeners.push(listener);
    await send('Page.navigate', {url});
    await Promise.race([loaded, sleep(15000)]);
    listeners.splice(listeners.indexOf(listener), 1);
  };
  const view = async (width, height) => {
    await send('Emulation.setDeviceMetricsOverride', {width, height, deviceScaleFactor: 1, mobile: false});
    await send('Emulation.setEmulatedMedia', {features: [{name: 'pointer', value: 'fine'}]});
  };
  await go(origin + '/login');
  await js(`fetch('/login', {method: 'POST', redirect: 'manual', headers: {'content-type': 'application/x-www-form-urlencoded'},
    body: 'name=browser&password=fake-test-password'}).then(r => r.type)`);

  if (mode === 'keys') {
    await send('Page.addScriptToEvaluateOnNewDocument', {source: `(() => {
      const stub = {mounts: [], mount(text, opts) {
        const host = document.createElement('div');
        host.attachShadow({mode: 'open'});
        text.after(host);
        const mount = {text, opts, vim: opts.vim, setVim(on) { mount.vim = on; }, destroy() { host.remove(); }, focus() {}};
        stub.mounts.push(mount);
        return mount;
      }};
      window.__stub = stub;
      Object.defineProperty(window, 'NotedEditor', {get: () => stub, set: () => {}, configurable: true});
    })()`});
    await view(1280, 800);
    await go(origin + path);
    await until(`window.__stub.mounts.length === 1`, 'the stub editor to be mounted');
    await js(`(() => {
      window.__log = {submits: [], left: 0};
      const form = document.querySelector('form[data-draft]');
      form.addEventListener('submit', e => {
        e.preventDefault();
        window.__log.submits.push({by: e.submitter && e.submitter.textContent, title: form.elements.title.value});
      });
      document.querySelector('a[data-cancel]').addEventListener('click', e => { e.preventDefault(); window.__log.left++; });
      window.__set = (name, value) => {
        const field = form.elements[name];
        field.value = value;
        field.dispatchEvent(new Event('input', {bubbles: true}));
      };
      window.__first = Object.fromEntries(['title', 'tags', 'body'].map(name => [name, form.elements[name].value]));
    })()`);
    const log = () => js('JSON.stringify(window.__log)').then(JSON.parse);
    const quit = force => js(`window.__stub.mounts[0].opts.onQuit(${force})`);
    check('the editor is mounted once with the options of the page', await js(
      `window.__stub.mounts[0].opts.vim === true && typeof window.__stub.mounts[0].opts.onSave === 'function'`));

    await js(`window.__stub.mounts[0].opts.onSave()`);
    let state = await log();
    check(':w submits the form through its Save button', state.submits.length === 1 && state.submits[0].by === 'Save',
      JSON.stringify(state));
    await js(`window.__set('title', 'Changed')`);
    await js(`window.__stub.mounts[0].opts.onSave()`);
    state = await log();
    check(':w saves the whole form: the typed title goes with the text', state.submits.length === 2 && state.submits[1].title === 'Changed',
      JSON.stringify(state));

    check(':q refuses while a detail is changed', (await quit(false)) === false && (await log()).left === 0);
    await js(`window.__set('title', window.__first.title)`);
    check(':q leaves when the whole form is clean', (await quit(false)) !== false && (await log()).left === 1);
    for (const name of ['tags', 'body']) {
      await js(`window.__set(${JSON.stringify(name)}, window.__first[${JSON.stringify(name)}] + ' more')`);
      const before = (await log()).left;
      check(`:q refuses while ${name} is changed`, (await quit(false)) === false && (await log()).left === before);
      await js(`window.__set(${JSON.stringify(name)}, window.__first[${JSON.stringify(name)}])`);
    }
    await js(`(() => {
      const search = document.querySelector('[data-pick-search]');
      search.value = 'zz';
      search.dispatchEvent(new Event('input', {bubbles: true}));
      for (const box of document.querySelectorAll('[data-pick=tags] input[type=checkbox]')) box.click();
    })()`);
    const before = (await log()).left;
    await js(`window.__set('tags', window.__first.tags)`);
    check(':q ignores what the pickers hold that no field posts', (await quit(false)) !== false && (await log()).left === before + 1);
    await js(`window.__set('title', 'Changed again')`);
    const kept = (await log()).left;
    await quit(true);
    check(':q! leaves with a changed form', (await log()).left === kept + 1);

    for (const [width, tabs] of [[1280, false], [600, true]]) {
      await view(width, 800);
      await go(origin + path);
      await until(`window.__stub.mounts.length === 1`, 'the stub editor to be mounted');
      const seen = await js(`(() => {
        const group = document.querySelector('[role=group][aria-label="Editor pane"]');
        const buttons = group ? [...group.querySelectorAll('button')].map(b => b.textContent) : [];
        const all = [...document.querySelectorAll('[aria-pressed]')].map(b => b.textContent);
        return {shown: !!group && !group.hidden && group.offsetParent !== null, buttons, all};
      })()`);
      check(`at ${width} px the tabs are ${tabs ? 'Write and Read' : 'not shown'}`,
        seen.shown === tabs && seen.buttons.join() === 'Write,Read', JSON.stringify(seen));
      check(`at ${width} px the switch is "Preview", and no tab is`,
        seen.all.includes('Preview') && !seen.buttons.includes('Preview'), JSON.stringify(seen));
      if (tabs) {
        await js(`[...document.querySelectorAll('[role=group][aria-label="Editor pane"] button')].find(b => b.textContent === 'Read').click()`);
        const read = await js(`({text: document.querySelector('textarea[data-editor]').closest('label').hidden,
          preview: document.querySelector('[data-editor-preview]').hidden})`);
        check('Read shows the preview and hides the text', read.text === true && read.preview === false, JSON.stringify(read));
      }
    }
  } else if (mode === 'summary') {
    await view(1280, 800);
    await go(origin + path);
    await until(`!!document.querySelector('[data-pick=tags]') && !document.querySelector('[data-pick=tags]').closest('[data-pop]').parentElement.hidden`, 'the pickers');
    const clickAt = async selector => {
      const at = await js(`(() => {
        const el = document.querySelector(${JSON.stringify(selector)});
        el.scrollIntoView({block: 'center'});
        const b = el.getBoundingClientRect(), x = b.left + b.width / 2, y = b.top + b.height / 2;
        const top = document.elementFromPoint(x, y);
        return el.contains(top) ? [x, y] : [NaN, NaN, top ? top.outerHTML.slice(0, 120) : 'nothing'];
      })()`);
      if (!at.every(Number.isFinite)) throw Error(`${selector} is covered by ${at[2]}`);
      for (const type of ['mousePressed', 'mouseReleased']) {
        await send('Input.dispatchMouseEvent', {type, x: at[0], y: at[1], button: 'left', clickCount: 1});
      }
    };
    const summaries = () => js(`(() => {
      const of = name => document.querySelector('[data-pick=' + name + ']').closest('[data-pop]').querySelector('summary');
      const form = document.querySelector('form[data-draft]');
      const pills = of('tags').querySelectorAll('.label');
      return {
        tags: [...pills].map(p => p.textContent), classes: [...pills].map(p => p.className),
        paint: [...pills].map(p => getComputedStyle(p).backgroundColor),
        parent: document.querySelector('[data-tree-chosen]').textContent.trim(),
        posted: {tags: new FormData(form).get('tags'), parent: new FormData(form).get('parent')},
        shown: {tags: form.elements.tags.offsetParent !== null},
        open: [...document.querySelectorAll('[data-pop][open]')].length,
      };
    })()`);

    let s = await summaries();
    check('Labels show as the pills of the page, each with its colour', s.tags.join() === 'doing,hpc' &&
      s.classes.join() === 'label l-doing,label l-hpc' && s.paint.every(c => c !== 'rgba(0, 0, 0, 0)'), JSON.stringify(s));
    check('Parent shows as the path of the parent', s.parent === 'Operations', JSON.stringify(s));
    check('the labels field is not shown, and it and the ticked radio post what they held', !s.shown.tags &&
      s.posted.tags === 'doing, hpc' && s.posted.parent === '01M8RQKRF80000000000000001', JSON.stringify(s));

    // A pop-over remembers what it held when its toggle event arrives, which Chromium sends with a frame.
    await js(`window.__toggles = 0; document.addEventListener('toggle', () => window.__toggles++, true)`);
    const openPop = async name => {
      const seen = await js('window.__toggles');
      await clickAt(`.pop:has([data-${name === 'parent' ? 'tree' : 'pick'}=${name}]) > summary`);
      await until(`window.__toggles > ${seen} && !!document.querySelector('.pop[open] [data-${name === 'parent' ? 'tree' : 'pick'}=${name}]')`, `the ${name} pop-over`);
    };
    await openPop('tags');
    await js(`[...document.querySelectorAll('[data-pick=tags] input[type=checkbox]')].find(b => b.value === 'reading').click()`);
    s = await summaries();
    check('a tick adds a pill, a label without a colour shows plain', s.tags.join() === 'doing,hpc,reading' &&
      s.classes[2] === 'label' && s.posted.tags === 'doing, hpc, reading', JSON.stringify(s));
    await js(`[...document.querySelectorAll('[data-pick=tags] input[type=checkbox]')].find(b => b.value === 'doing').click()`);
    s = await summaries();
    check('an untick takes its pill away', s.tags.join() === 'hpc,reading', JSON.stringify(s));
    await clickAt('.pop[open] a[data-cancel]');
    await sleep(200);
    s = await summaries();
    check('Cancel puts the pills and the field back and closes the pop-over', s.tags.join() === 'doing,hpc' &&
      s.posted.tags === 'doing, hpc' && s.open === 0, JSON.stringify(s));

    await js(`(() => { const f = document.querySelector('form[data-draft]').elements.tags; f.value = 'hpc newword'; f.dispatchEvent(new Event('input', {bubbles: true})); })()`);
    s = await summaries();
    check('a word that no row of the picker has shows as typed', s.tags.join() === 'hpc' &&
      (await js(`document.querySelector('[data-pick=tags]').closest('[data-pop]').querySelector('summary').textContent`)).includes('newword'), JSON.stringify(s));
    await js(`(() => { const f = document.querySelector('form[data-draft]').elements.tags; f.value = ''; f.dispatchEvent(new Event('input', {bubbles: true})); })()`);
    check('no labels show as "None"', (await js(`document.querySelector('[data-pick=tags]').closest('[data-pop]').querySelector('summary').textContent`)).includes('None'));
    await js(`(() => { const f = document.querySelector('form[data-draft]').elements.tags; f.value = 'doing, hpc'; f.dispatchEvent(new Event('input', {bubbles: true})); })()`);

    await openPop('parent');
    await js(`[...document.querySelectorAll('[data-tree=parent] input')].find(b => b.value === '01M8RQKTDR0000000000000003').click()`);
    s = await summaries();
    check('a pick of a parent shows its path, ending in its title', s.parent.endsWith('Onboard new user: G. Hopper') &&
      s.posted.parent === '01M8RQKTDR0000000000000003', JSON.stringify(s));
    await clickAt('.pop[open] a[data-cancel]');
    await sleep(200);
    s = await summaries();
    check('Cancel puts the parent back', s.parent === 'Operations' && s.posted.parent === '01M8RQKRF80000000000000001' && s.open === 0, JSON.stringify(s));

    await view(390, 800);
    await go(origin + path);
    await until(`!!document.querySelector('[data-pick=tags]')`, 'the page');
    const narrow = await js(`(() => ({
      overflow: document.documentElement.scrollWidth > innerWidth,
      fields: !!document.querySelector('input[name=tags]') && !!document.querySelector('input[name=parent]'),
    }))()`);
    check('at 390 px the page does not overflow sideways', !narrow.overflow && narrow.fields, JSON.stringify(narrow));
  } else if (mode === 'measure') {
    for (const rich of [true, false]) {
      for (const [width, height] of [[1280, 800], [1920, 1000]]) {
        await view(width, height);
        await go(origin + '/login');
        await js(`localStorage.setItem('noted.editor.rich', '${rich ? 'on' : 'off'}'); localStorage.setItem('noted.editor.preview', 'on')`);
        await go(origin + path);
        await until(`document.querySelector('[data-editor-preview]')?.textContent.trim().length > 0`, 'the preview');
        if (rich) await until(`!!document.querySelector('textarea[data-editor]').nextElementSibling?.shadowRoot?.querySelector('.cm-line')`, 'the editor');
        await sleep(400);
        const m = await js(`(() => {
          const r = el => { const b = el.getBoundingClientRect(); return {top: b.top, height: b.height, bottom: b.bottom, right: b.right, width: b.width}; };
          const ta = document.querySelector('textarea[data-editor]');
          const root = ta.nextElementSibling?.shadowRoot;
          const region = document.querySelector('[data-editor-preview]');
          const line = root?.querySelector('.cm-line');
          const text = rich_ => rich_ ? {font: getComputedStyle(line).fontSize, left: getComputedStyle(line).paddingLeft,
            top: getComputedStyle(root.querySelector('.cm-content')).paddingTop} :
            {font: getComputedStyle(ta).fontSize, left: getComputedStyle(ta).paddingLeft, top: getComputedStyle(ta).paddingTop};
          const label = ta.closest('label');
          const scroller = root?.querySelector('.cm-scroller') ?? ta;
          scroller.scrollTop = (scroller.scrollHeight - scroller.clientHeight) / 2;
          const fraction = el => el.scrollTop / (el.scrollHeight - el.clientHeight);
          return {
            text: r(label), preview: r(region.parentElement), details: r(document.querySelector('[role=group][aria-label=Details]')),
            cancel: r(document.querySelector('a[data-cancel]')), grid: r(document.querySelector('.editor-grid')),
            heads: [...document.querySelectorAll('.editor-head')].filter(h => h.offsetParent).map(h => r(h).height),
            side: parseFloat(getComputedStyle(document.documentElement).getPropertyValue('--side')),
            textMetrics: text(${rich}), region: {font: getComputedStyle(region).fontSize, left: getComputedStyle(region).paddingLeft, top: getComputedStyle(region).paddingTop},
            page: [document.documentElement.scrollHeight, innerHeight, document.querySelector('main').scrollHeight, document.querySelector('main').clientHeight],
            scrollerFraction: fraction(scroller),
            area: r(${rich} ? root.querySelector('.cm-editor') : ta),
          };
        })()`);
        await sleep(300);
        const follow = await js(`(() => {
          const ta = document.querySelector('textarea[data-editor]');
          const scroller = ta.nextElementSibling?.shadowRoot?.querySelector('.cm-scroller') ?? ta;
          const region = document.querySelector('[data-editor-preview]');
          return [scroller.scrollTop / (scroller.scrollHeight - scroller.clientHeight), region.scrollTop / (region.scrollHeight - region.clientHeight)];
        })()`);
        const tag = `${rich ? 'editor' : 'textarea'} at ${width} px`;
        console.log(tag, JSON.stringify(m));
        check(`${tag}: text pane, preview pane and details start at the same top`, near(m.text.top, m.preview.top) && near(m.text.top, m.details.top),
          [m.text.top, m.preview.top, m.details.top].join());
        check(`${tag}: and have the same height`, near(m.text.height, m.preview.height) && near(m.text.height, m.details.height),
          [m.text.height, m.preview.height, m.details.height].join());
        check(`${tag}: the headers are 36 px`, m.heads.length === 3 && m.heads.every(h => near(h, 37, 1.1) || near(h, 36, 0.6)), m.heads.join());
        check(`${tag}: text and preview have the same font size and padding`,
          m.textMetrics.font === m.region.font && m.textMetrics.left === m.region.left && m.textMetrics.top === m.region.top &&
          m.region.left === '16px', JSON.stringify([m.textMetrics, m.region]));
        check(`${tag}: the editor fills its pane below the header`, near(m.area.top, m.text.top + 37, 1.6) && near(m.area.bottom, m.text.bottom, 2.1),
          JSON.stringify([m.area, m.text]));
        check(`${tag}: the details column is as wide as --side and ends at the bar's right edge`,
          near(m.details.width, m.side) && near(m.details.right, m.cancel.right) && near(m.details.right, m.grid.right), JSON.stringify([m.details, m.side, m.cancel, m.grid]));
        check(`${tag}: the window and the page do not scroll`, m.page[0] <= m.page[1] && m.page[2] <= m.page[3], m.page.join());
        check(`${tag}: the preview follows the text by fraction`, Math.abs(follow[0] - follow[1]) < 0.03 && follow[0] > 0.3, follow.join());
      }
    }
  }
} finally {
  chrome.kill();
  await closed;
  await rm(profile, {recursive: true, force: true, maxRetries: 8, retryDelay: 100});
}
if (failed.length) { console.log('failed:', failed.join('; ')); process.exit(1); }
"####;

/// Serves a copy of `store-v12` with one long note, and runs the driver against `path` in `mode`.
async fn run_driver(mode: &'static str, path: impl FnOnce(&ItemId) -> String) {
    let dir = tempfile::tempdir().unwrap();
    by_fixture::copy(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/store-v12"),
        dir.path(),
    );
    let store = noted_core::Store::open(dir.path()).unwrap();
    let body: String = (1..=120)
        .map(|n| format!("Line {n} of the long body with **bold**, `code` and a [link](https://example.org).\n\n"))
        .collect();
    let new = ops::NewItem {
        title: "A long note".into(),
        kind: Kind::Note,
        body: format!("## Section\n\n{body}"),
        ..Default::default()
    };
    let id = ops::create_item(
        &store,
        &Index::build(&store).unwrap(),
        new,
        "fixture-device",
    )
    .unwrap()
    .0;
    let server = noted_server::start(noted_server::ServeConfig {
        store,
        bind: "127.0.0.1:0".into(),
        config: noted_server::ServerConfig {
            users: vec![noted_server::config::UserEntry {
                name: "browser".into(),
                password_hash: noted_server::auth::hash_password("fake-test-password").unwrap(),
            }],
            ..noted_server::ServerConfig::default()
        },
        allow_hosts: vec![],
        open_browser: false,
    })
    .await
    .unwrap();
    let origin = server.url().trim_end_matches('/').to_owned();
    let script = tempfile::tempdir().unwrap();
    std::fs::write(script.path().join("driver.mjs"), DRIVER).unwrap();
    let (driver, path) = (script.path().join("driver.mjs"), path(&id));
    let output = tokio::task::spawn_blocking(move || {
        std::process::Command::new("node")
            .arg(driver)
            .args([&origin, mode, &path])
            .output()
            .unwrap()
    })
    .await
    .unwrap();
    server.shutdown().await.unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    println!("{text}{}", String::from_utf8_lossy(&output.stderr));
    assert!(output.status.success(), "{text}");
    assert!(text.contains("ok  "), "no check ran: {text}");
}

#[tokio::test]
#[ignore = "requires Node and a Chromium (CHROME_BIN, or Google Chrome on macOS); no npm"]
async fn the_editor_glue_saves_and_quits_by_the_whole_form_with_a_stub_editor() {
    run_driver("keys", |id| format!("/items/{id}/edit")).await;
}

#[tokio::test]
#[ignore = "requires Node and a Chromium (CHROME_BIN, or Google Chrome on macOS); no npm"]
async fn the_summaries_of_labels_and_parent_follow_a_pick_and_a_cancel() {
    run_driver("summary", |_| {
        "/items/01M8RQKSEG0000000000000002/edit".to_owned()
    })
    .await;
}

#[tokio::test]
#[ignore = "requires Node and a Chromium (CHROME_BIN, or Google Chrome on macOS); no npm"]
async fn the_panes_of_the_editor_page_have_one_top_one_height_one_font_and_one_padding() {
    run_driver("measure", |id| format!("/items/{id}/edit")).await;
}
