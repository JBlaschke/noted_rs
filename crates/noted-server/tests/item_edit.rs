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
    let tree = b.get("/tree").await;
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
        let search = b.get(&format!("/search?q=Creation+round+{round}")).await;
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
        assert_eq!(held.values["parent"], parent, "{reason}");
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

#[tokio::test]
async fn the_parent_select_leaves_out_the_item_and_its_subtree_and_names_an_unknown_parent() {
    let b = Browser::new("store-basic", false).await;
    let top = put(&b, "Top", Kind::Note, Placement::Last(None));
    let below = put(&b, "Below", Kind::Note, Placement::Last(Some(top)));
    let deep = put(&b, "Deep", Kind::Note, Placement::Last(Some(below)));
    let side = put(&b, "Side", Kind::Note, Placement::Last(None));
    let doc = b.get(&format!("/items/{top}/edit")).await;
    let options: Vec<String> = doc
        .select("select[name=parent] option")
        .iter()
        .filter_map(|o| o.attr("value").map(|v| v.to_string()))
        .collect();
    for gone in [top, below, deep] {
        assert!(!options.contains(&gone.to_string()), "{gone}");
    }
    assert!(options.contains(&side.to_string()));
    assert!(options.contains(&String::new()));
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
    let selected = doc.select("select[name=parent] option[selected]");
    assert_eq!(selected.text().as_ref(), "Unavailable parent");
    assert_eq!(selected.attr("value").unwrap().as_ref(), ghost.to_string());
    let mut form = read_edit(&b, side).await;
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
    // The pickers belong to a script and post nothing.
    let picks = edit.select("[data-pick]");
    assert_eq!(picks.length(), 2);
    assert!(
        !edit
            .select("[data-pick] [name], [data-pick][name]")
            .exists()
    );
    assert!(edit.select("input[name=csrf]").exists());
    assert_eq!(edit.select("input[name^=revision-]").length(), 1);
    // Kind and Workflow are controls where an item is created, and `child` says it is a child.
    let new = b.get(&format!("/items/new?kind=todo&parent={task}")).await;
    assert_eq!(
        control_names(&new),
        [
            "body", "due", "intent", "kind", "parent", "tags", "title", "workflow"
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
                .select("[aria-label=Details], .editor-details, .editor-bar, .editor-grid")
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
