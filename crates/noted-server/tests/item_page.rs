//! Browser form round trips of the item page: show, move, delete, resources, labels (split from `tree_items.rs`).
#[path = "../../../tests/archive_history.rs"]
mod archive_history;
#[allow(dead_code)] // each of the three test binaries uses a part of the shared browser
#[path = "dashboard_forms/by_fixture.rs"]
mod by_fixture;
use axum::{body::to_bytes, http::header};
use by_fixture::{Browser, Form, document};
use noted_core::{ItemId, Store, limits, ops};
use noted_server::AppState;
use std::fs;

#[tokio::test]
async fn resource_forms_recover_from_refusal_and_edit_during_download() {
    use noted_archive::{ArchiveError, Fetch, FetchRequest, FetchResponse};
    use std::sync::{Arc, Mutex};
    const URL: &str = "https://fixture.invalid/page";
    const HOST_BUDGET: u64 = 128;
    const ARGV: &str = r#"["host-approved-test-command"]"#;
    // Exercise the public-only dashboard even when the host approved a command.
    if std::env::var("NOTED_ARCHIVE_COMMAND").as_deref() != Ok(ARGV) {
        assert!(
            std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "resource_forms_recover_from_refusal_and_edit_during_download"
                ])
                .env("NOTED_ARCHIVE_COMMAND", ARGV)
                .status()
                .unwrap()
                .success()
        );
        return;
    }
    #[derive(Default)]
    struct Canned {
        edit: Mutex<Option<(Store, ItemId)>>,
        delete: Mutex<Option<(Store, ItemId)>>,
        fail: std::sync::atomic::AtomicBool,
    }
    impl Fetch for Canned {
        fn resolve(&self, _: &str) -> Result<Vec<std::net::IpAddr>, ArchiveError> {
            Ok(vec!["1.1.1.1".parse().unwrap()])
        }
        fn get(&self, r: &FetchRequest) -> Result<FetchResponse, ArchiveError> {
            assert_eq!(r.url.as_str(), URL);
            assert_eq!(r.max_bytes, HOST_BUDGET);
            if self.fail.swap(false, std::sync::atomic::Ordering::SeqCst) {
                return Err(ArchiveError::Timeout(r.timeout));
            }
            if let Some((store, id)) = self.edit.lock().unwrap().take() {
                let (_, hash) = ops::load_item(&store, &id).unwrap();
                ops::add_resource(
                    &store,
                    &id,
                    ops::NewResource {
                        url: "https://other.invalid/".into(),
                        ..Default::default()
                    },
                    noted_core::Expect::Hash(hash),
                    "other",
                )
                .unwrap();
            }
            if let Some((store, id)) = self.delete.lock().unwrap().take() {
                ops::delete_item(
                    &store,
                    &noted_core::Index::build(&store).unwrap(),
                    &id,
                    ops::DeleteMode::Subtree,
                    "other",
                )
                .unwrap();
            }
            Ok(FetchResponse {
                status: 200,
                location: None,
                content_type: Some("text/plain".into()),
                body: b"offline bytes".to_vec(),
            })
        }
    }
    let fetch = Arc::new(Canned::default());
    let b = Browser::configured("store-basic", true, |mut cfg| {
        cfg.config.archive.max_bytes = Some(HOST_BUDGET);
        AppState::new(&cfg).unwrap().with_fetcher(fetch.clone())
    })
    .await;
    assert!(b.store.config().unwrap().archive.max_bytes > HOST_BUDGET);
    let config = noted_core::DocPath::config();
    let (bytes, hash) = b.store.read(&config).unwrap().unwrap();
    let approved = String::from_utf8(bytes)
        .unwrap()
        .replace("command = []", &format!("command = {ARGV}"));
    b.store
        .write(
            &config,
            approved.as_bytes(),
            noted_core::Expect::Hash(hash),
            "fixture",
        )
        .unwrap();
    let path = b.create("Archive", "").await;
    let id = path.trim_start_matches("/items/").parse().unwrap();
    let mut add = Form::read(&b.get(&path).await, "form[action$='/resources'] button");
    let mut invalid = add.clone();
    invalid.set("url", "invalid URL");
    let rejected = document(b.submit(&invalid, 422).await).await;
    assert_eq!(
        Form::read(&rejected, "form[action$='/resources'] button").values["url"],
        "invalid URL"
    );
    invalid.values.remove("csrf");
    b.submit(&invalid, 403).await;
    add.set("url", URL);
    fetch.fail.store(true, std::sync::atomic::Ordering::SeqCst);
    let failed = document(b.submit(&add, 422).await).await;
    assert!(failed.select("[role=alert]").text().contains("link added"));
    let conflict = document(b.submit(&add, 409).await).await;
    let retry = Form::read(&conflict, "form[action$='/resources'] button");
    assert_eq!(retry.values["url"], URL);
    assert_ne!(retry.values["hash"], add.values["hash"]);
    let archive = Form::read(&failed, ".resources button");
    *fetch.edit.lock().unwrap() = Some((b.store.clone(), id));
    let stale = document(b.submit(&archive, 409).await).await;
    let item = ops::load_item(&b.store, &id).unwrap().0;
    assert_eq!(item.resources.len(), 2);
    assert!(item.resources[0].archive.is_none());
    let mut archive = Form::read(&stale, ".resources button");
    b.submit(&archive, 303).await;
    let before = ops::load_item(&b.store, &id).unwrap();
    let first = &before.0.resources[0];
    let count = archive_history::backdate_archive(&b.store, &id, &first.id);
    let doc = b.get(&path).await;
    // The page no longer offers a second archive. Replay the original action
    // with the current precondition to verify the route still supports it.
    assert!(
        !doc.select(&format!("form[action='{}']", archive.action))
            .exists()
    );
    archive.set(
        "hash",
        &Form::read(&doc, "form[action$='/resources'] button").values["hash"],
    );
    b.submit(&archive, 303).await;
    assert_eq!(
        ops::load_item(&b.store, &id).unwrap().0.resources[0].archive,
        first.archive
    );
    assert_eq!(
        archive_history::archive_events(&b.store, &id, &first.id),
        count + 1
    );
    assert!(doc.select(&format!(".resources a[href='{URL}']")).exists());
    let blob = doc
        .select(".resources a[href^='/blobs/']")
        .attr("href")
        .unwrap();
    let bytes = to_bytes(b.request("GET", &blob, "", 200).await.into_body(), 100)
        .await
        .unwrap();
    assert_eq!(&bytes[..], b"offline bytes");
    assert_eq!(
        archive_history::archive_events(&b.store, &id, &first.id),
        count + 1
    );

    let fresh = b.get(&path).await;
    let mut add = Form::read(&fresh, "form[action$='/resources'] button");
    add.set("url", URL);
    add.set("title", "Draft title");
    *fetch.delete.lock().unwrap() = Some((b.store.clone(), id));
    let gone = document(b.submit(&add, 409).await).await;
    assert!(
        gone.select("[role=alert]")
            .text()
            .contains("Link added before deletion")
    );
    assert_eq!(
        gone.select("fieldset input[name=url]")
            .attr("value")
            .unwrap()
            .as_ref(),
        URL
    );
    assert_eq!(
        gone.select("fieldset input[name=title]")
            .attr("value")
            .unwrap()
            .as_ref(),
        "Draft title"
    );
    assert!(
        gone.select("fieldset input[name=archive][checked]")
            .exists()
    );
    assert!(!gone.select("form[action$='/resources']").exists());

    let seq = b.store.head_seq();
    let gone = document(b.submit(&archive, 409).await).await;
    assert!(gone.select("p").text().contains(&first.id));
    add.values.remove("archive");
    let gone = document(b.submit(&add, 409).await).await;
    assert!(!gone.select("[role=alert]").text().contains("Link added"));
    assert!(
        gone.select("fieldset input[name=archive]:not([checked])")
            .exists()
    );
    add.values.remove("hash");
    b.submit(&add, 404).await;
    b.request("GET", &path, "", 404).await;
    assert_eq!(b.store.head_seq(), seq);
}

#[tokio::test]
async fn tree_actions_respect_original_confirmations_and_neighbours() {
    let b = Browser::new("store-basic", false).await;
    let root = b.create("Parent", "").await;
    let parent = root.strip_prefix("/items/").unwrap();
    let child = b.create("First", parent).await;
    let kid = child.strip_prefix("/items/").unwrap();
    let original = b.get(&root).await;
    let subtree = Form::read(&original, "button[value=subtree]");
    let reparent = Form::read(&original, "button[value=reparent]");
    let mut edit = Form::read(
        &b.get(&format!("{child}/edit")).await,
        ".item-editor button",
    );
    edit.set("title", "Edited child");
    b.submit(&edit, 303).await;
    for f in [&subtree, &reparent] {
        let conflict = document(b.submit(f, 409).await).await;
        assert!(conflict.select(".children").text().contains("Edited child"));
        assert!(
            conflict
                .select("button.danger")
                .text()
                .contains("Apply to current version")
        );
    }
    let fresh = b.get(&root).await;
    let old = Form::read(&fresh, "button[value=subtree]");
    let other = b.create("Second", parent).await;
    b.submit(&old, 409).await;
    let tree = b.get(&format!("/items?root={parent}")).await;
    assert_eq!(tree.select(".tree-browser a.tree-title").length(), 3);
    let mut cycle = parent_form(&original);
    assert!(
        !original
            .select(&format!(
                "[data-tree] input[value='{parent}'], [data-tree] input[value='{kid}']"
            ))
            .exists()
    );
    assert!(
        original
            .select("aside [data-tree] li[data-tree-item] li[data-tree-item]")
            .exists(),
        "a nested row is drawn inside its parent's list, with no dash in front of it"
    );
    assert!(!original.select("[data-tree]").text().contains("— "));
    cycle.set("parent", parent);
    let rejected = document(b.submit(&cycle, 422).await).await;
    // The item itself has no row, so the pop-over is drawn open with its sentence and no radio ticked.
    assert!(open_panel(&rejected, ":has(input[name=parent])"));
    assert!(rejected.select("aside [role=alert]").exists());
    assert!(
        !rejected
            .select("aside input[name=parent][checked]")
            .exists()
    );
    cycle.set("parent", kid);
    b.submit(&cycle, 422).await;
    let down = Form::read(&b.get(&child).await, ".item-actions button[value=down]");
    b.submit(&down, 303).await;
    let up = Form::read(&b.get(&child).await, ".item-actions button[value=up]");
    b.submit(&up, 303).await;
    let stale = Form::read(&b.get(&child).await, ".item-actions button[value=down]");
    let mut to = parent_form(&b.get(&other).await);
    to.set("parent", "");
    b.submit(&to, 303).await;
    b.submit(&stale, 409).await;
    let del = Form::read(&b.get(&root).await, "button[value=reparent]");
    b.submit(&del, 303).await;
    b.submit(&del, 404).await;
    assert!(
        ops::load_item(&b.store, &kid.parse().unwrap())
            .unwrap()
            .0
            .parent
            .is_none()
    );
    let subtree = Form::read(&b.get(&child).await, "button[value=subtree]");
    b.submit(&subtree, 303).await;
    b.request("GET", &child, "", 404).await;
}
#[tokio::test]
async fn deleted_move_shows_destination_without_writing() {
    let b = Browser::new("store-basic", false).await;
    let destination = b.create("Destination", "").await;
    let parent = destination.trim_start_matches("/items/");
    let item = b.get(&b.create("Move this", "").await).await;
    let mut draft = parent_form(&item);
    draft.set("parent", parent);
    b.submit(&Form::read(&item, "button[value=subtree]"), 303)
        .await;
    let docs = b.store.list().unwrap();
    let seq = b.store.head_seq();
    let conflict = document(b.submit(&draft, 409).await).await;
    assert!(
        conflict
            .select("[role=alert]")
            .text()
            .contains("no longer exists")
    );
    assert!(
        !conflict
            .select("main")
            .text()
            .contains(&draft.values["hash"])
    );
    let destination = conflict.select("main [data-tree] input[name=parent][checked]");
    assert_eq!(destination.length(), 1);
    assert_eq!(
        conflict
            .select("main input[type=hidden][name=hash]")
            .attr("value")
            .as_deref(),
        Some(draft.values["hash"].as_str())
    );
    assert_eq!(destination.attr("value").unwrap().as_ref(), parent);
    assert!(
        conflict
            .select(&format!("main [data-tree] li[data-tree-item='{parent}']"))
            .text()
            .contains("Destination")
    );
    assert!(
        conflict
            .select("main [data-tree-chosen]")
            .text()
            .contains("Destination")
    );
    assert!(!conflict.select("main form").exists());
    assert_eq!(b.store.list().unwrap(), docs);
    assert_eq!(b.store.head_seq(), seq);
}

#[tokio::test]
async fn fixture_item_links_resources_and_progress() {
    let b = Browser::new("store-basic", false).await;
    let tree = b.get("/items").await;
    assert!(
        tree.select(".tree-browser .progress")
            .text()
            .contains("8/15")
    );
    let link = tree
        .select(".tree-browser a")
        .iter()
        .find(|a| a.text().contains("Lovelace"))
        .unwrap();
    let page = b.get(&link.attr("href").unwrap()).await;
    for (selector, label) in [
        (".subtree-progress", "This subtree:"),
        (".todo-stages .progress-label", "This todo:"),
    ] {
        let scope = page.select(selector);
        assert!(scope.is("label") && scope.text().contains(label));
        assert!(scope.select("progress").exists());
    }
    assert!(
        page.select("[data-side] form[data-state-form] button.danger[value=cancel]")
            .exists()
    );
    assert!(!page.select("[data-stages] button[value=cancel]").exists());
    assert!(
        page.select(".item-heading nav + h1 + .item-toolbar .badge")
            .exists()
    );
    assert!(
        page.select(".resources button.btn.secondary.small")
            .text()
            .contains("Archive")
    );
    let archive = "/blobs/4c3a0d1273d48bc09510b822cd326ac1a29604d65beb72f5d29b1b8727f62a78";
    let card = page.select("#resource-r8c1dn");
    assert!(
        card.select("a[href='https://slurm.schedmd.com/sacctmgr.html']")
            .exists()
    );
    assert!(card.select("a[href$='/resources/r8c1dn/note']").exists());
    for text in [
        "slurm.schedmd.com",
        "Archived copy",
        "424 bytes",
        "text/html",
    ] {
        assert!(card.text().contains(text));
    }
    assert!(
        card.select("time[datetime='2026-12-14T09:50:00Z']")
            .exists()
    );
    let plain = page.select("#resource-j2v6ys");
    assert!(
        plain
            .select(".markdown p")
            .text()
            .contains("internal checklist")
    );
    assert!(plain.text().contains("Not archived"));
    let blob = b.request("GET", archive, "", 200).await;
    let bytes = to_bytes(blob.into_body(), limits::MAX_BLOB_BYTES as usize)
        .await
        .unwrap();
    assert_eq!(
        noted_core::Hash::of(&bytes).to_string(),
        archive.trim_start_matches("/blobs/")
    );
    for section in [".resources", ".markdown"] {
        assert!(
            page.select(&format!("{section} a[href='{archive}']"))
                .exists()
        );
    }
    assert!(page.select(".markdown a[href^='/items/']").exists());
    assert!(page.select(".resources a[href^='https://']").exists());
    assert!(
        page.select("nav[aria-label=Breadcrumb]")
            .text()
            .contains("Onboarding")
    );
    let hash = archive.trim_start_matches("/blobs/").parse().unwrap();
    let meta = noted_core::DocPath::blob_meta(&hash);
    fs::write(b.store.dir().join(meta.as_str()), b"invalid description").unwrap();
    b.store.reconcile().unwrap();
    let before = (b.store.list().unwrap(), b.store.head_seq());
    let damaged = b.get(&link.attr("href").unwrap()).await;
    assert!(
        damaged
            .select("#resource-r8c1dn")
            .text()
            .contains("archive description unavailable")
    );
    assert!(damaged.select("#resource-r8c1dn a[href$='/note']").exists());
    assert_eq!((b.store.list().unwrap(), b.store.head_seq()), before);
}

#[tokio::test]
async fn main_sections_sidebar_forms_and_editor_assets() {
    let b = Browser::new("store-v12", false).await;
    let id = "01M8RQKSEG0000000000000002";
    let path = format!("/items/{id}");
    let item = b.get(&path).await;
    let main = item.select(".item-main");
    let sections = [
        "data-item-body",
        "data-stages",
        "data-child-items",
        "data-linked-items",
        "data-resource-list",
        "data-activity-list",
    ];
    let mut positions = Vec::new();
    for hook in sections {
        let selector = format!("[{hook}]");
        assert_eq!(main.select(&selector).length(), 1);
        assert!(!item.select("aside").select(&selector).exists());
        positions.push(main.html().find(hook).unwrap());
    }
    assert!(positions.is_sorted());
    assert!(item.select("#child-items[data-child-items]").exists());
    assert!(item.select("[data-item-heading] a.label.l-doing").exists());
    let attrs = item.select("aside[data-side]");
    let terms: Vec<_> = attrs
        .select("[data-item-values] .side-label")
        .iter()
        .map(|el| el.text().to_string())
        .collect();
    assert_eq!(
        terms,
        [
            "State",
            "Labels",
            "Due",
            "Parent",
            "Workflow",
            "Progress",
            "Created",
            "Updated",
            "Linked here"
        ]
    );
    assert_eq!(
        attrs
            .select("a[href^='/items?root=']")
            .attr("href")
            .as_deref(),
        Some(format!("/items?root={id}").as_str())
    );
    let (_, hash) = ops::load_item(&b.store, &id.parse().unwrap()).unwrap();
    assert!(attrs.select("form").length() >= 4);
    for f in attrs.select("form").iter() {
        assert!(f.select("input[name=csrf]").exists());
        assert_eq!(
            f.select("input[name=hash]").attr("value").as_deref(),
            Some(hash.to_string().as_str())
        );
    }
    let ticked = |doc: &dom_query::Document| -> Vec<String> {
        doc.select("aside[data-side] input[name=label][checked]")
            .iter()
            .map(|n| n.attr("value").unwrap().to_string())
            .collect()
    };
    assert_eq!(ticked(&item), ["doing", "hpc"]);
    for label in ["doing", "hpc", "done"] {
        assert!(
            attrs
                .select(&format!("input[name=label][value={label}]"))
                .exists()
        );
    }
    let before = b.store.list().unwrap();
    let seq = b.store.head_seq();
    for (url, field) in [
        (path.clone(), None),
        (format!("{path}/edit"), Some("body")),
        ("/items/new?kind=todo".into(), Some("body")),
        (format!("{path}/resources/ref001/note"), Some("text")),
        ("/items".into(), None),
    ] {
        let res = b.request("GET", &url, "", 200).await;
        assert_eq!(
            res.headers()[header::CONTENT_SECURITY_POLICY],
            "default-src 'self'"
        );
        assert_eq!(res.headers()[header::CACHE_CONTROL], "no-store");
        let doc = document(res).await;
        for el in doc.select("[src],link[href]").iter() {
            let url = el.attr("src").or_else(|| el.attr("href")).unwrap();
            assert!(url.starts_with('/') && !url.starts_with("//"));
        }
        assert_eq!(
            doc.select("script[src='/static/editor-glue.js']").exists(),
            field.is_some()
        );
        if let Some(name) = field {
            let editor = doc.select(&format!(
                "form[data-draft] textarea[name={name}][data-editor]"
            ));
            let preview = if url.starts_with("/items/new") {
                "/preview".into()
            } else {
                format!("/preview?item={id}")
            };
            assert_eq!(
                editor.attr("data-preview").as_deref(),
                Some(preview.as_str())
            );
            assert!(doc.select("a[data-cancel]").exists());
            assert_eq!(doc.select("button[value=preview]").exists(), name == "body");
        }
        if url == "/items" {
            assert!(
                doc.select(".tree-row a.l-doing[href='/labels/doing']")
                    .exists()
            );
        }
    }
    assert_eq!((b.store.list().unwrap(), b.store.head_seq()), (before, seq));

    let mut due = Form::read(
        &item,
        "aside form:has(input[name=due]) button:not([name=clear])",
    );
    due.set("due", "2027-02-14");
    b.submit(&due, 303).await;
    let saved = ops::load_item(&b.store, &id.parse().unwrap()).unwrap().0;
    assert_eq!(saved.tags, ["doing", "hpc"]);
    assert_eq!(saved.todo.unwrap().due.unwrap().to_string(), "2027-02-14");
    assert_eq!(b.store.head_seq(), seq + 1);
    let token = item
        .select("input[name=csrf]")
        .attr("value")
        .unwrap()
        .to_string();
    let labels_form = |hash: &str, label: &[&str], was: &[&str], new: &str| {
        let mut body = url::form_urlencoded::Serializer::new(String::new());
        body.append_pair("csrf", &token).append_pair("hash", hash);
        for l in label {
            body.append_pair("label", l);
        }
        for w in was {
            body.append_pair("was", w);
        }
        body.append_pair("new", new);
        body.finish()
    };
    let labels = format!("{path}/labels");
    let docs = b.store.list().unwrap();
    let (_, current) = ops::load_item(&b.store, &id.parse().unwrap()).unwrap();
    let stale = document(
        b.request(
            "POST",
            &labels,
            &labels_form(&hash.to_string(), &["doing"], &["doing", "hpc"], ""),
            409,
        )
        .await,
    )
    .await;
    let draft = stale.select("aside form[data-unsaved]");
    assert_eq!(
        draft.select("input[name=hash]").attr("value").as_deref(),
        Some(current.to_string().as_str())
    );
    assert_eq!(ticked(&stale), ["doing"]);
    assert_eq!(
        (b.store.list().unwrap(), b.store.head_seq()),
        (docs, seq + 1)
    );
    b.request(
        "POST",
        &labels,
        &labels_form(&current.to_string(), &["doing"], &["doing", "hpc"], ""),
        303,
    )
    .await;
    let without = b.get(&path).await;
    assert_eq!(ticked(&without), ["doing"]);
    let (_, current) = ops::load_item(&b.store, &id.parse().unwrap()).unwrap();
    b.request(
        "POST",
        &labels,
        &labels_form(&current.to_string(), &["doing"], &["doing"], "hpc"),
        303,
    )
    .await;
    let again = b.get(&path).await;
    assert_eq!(ticked(&again), ["doing", "hpc"]);
    due.set("due", "");
    let rejected = document(b.submit(&due, 409).await).await;
    assert_eq!(rejected.select("form[data-unsaved]").length(), 1);
    assert!(
        !rejected
            .select("form[data-unsaved] [name=body], form[data-unsaved] [name=tags], form[data-unsaved] [name=title]")
            .exists()
    );
    assert_eq!(
        rejected
            .select("aside details[open] form[data-unsaved] input[name=due]")
            .length(),
        1
    );
    let retry = Form::read(&rejected, "form[data-unsaved] button");
    assert_eq!(retry.values["due"], "");
    b.submit(&retry, 303).await;
    let item = ops::load_item(&b.store, &id.parse().unwrap()).unwrap().0;
    assert!(item.tags.contains(&"doing".to_string()) && item.tags.contains(&"hpc".to_string()));
    assert_eq!(item.todo.unwrap().due, None);
}

#[tokio::test]
async fn stage_and_resource_notes_draw_on_one_budget_in_reading_order() {
    let b = Browser::new("store-v12", false).await;
    let id: ItemId = "01M8RQKSEG0000000000000002".parse().unwrap();
    let path = format!("/items/{id}");
    let code = "printf 'one page'\n";
    let note = format!("```sh\n{code}```");
    ops::set_resource_note(
        &b.store,
        &id,
        "ref001",
        Some(note),
        noted_core::Expect::Any,
        "fixture",
    )
    .unwrap();
    assert!(
        b.get(&path)
            .await
            .select("#resource-ref001 code span")
            .exists()
    );
    let line = "x".repeat(limits::HIGHLIGHT_MAX_LINE_BYTES + 1) + "\n";
    let source = line.repeat(limits::HIGHLIGHT_MAX_BYTES.div_ceil(line.len()) + 1);
    ops::edit_stages(
        &b.store,
        &id,
        ops::StagesEdit::SetNote {
            stage: "s20001".into(),
            note: Some(format!("```sh\n{source}```")),
        },
        noted_core::Expect::Any,
        "fixture",
    )
    .unwrap();
    let page = b.get(&path).await;
    assert_eq!(page.select("#stage-s20001 code").text().as_ref(), source);
    let plain = page.select("#resource-ref001 pre.syn-code code");
    assert_eq!(plain.text().as_ref(), code);
    assert!(!plain.select("span").exists());
}

#[tokio::test]
async fn native_resource_note_codec_versions_and_limits() {
    let b = Browser::new("store-basic", false).await;
    let id: ItemId = "01M9SY6DNVZS8JAG15ZS5YMNRZ".parse().unwrap();
    let rid = "r8c1dn";
    let path = format!("/items/{id}/resources/{rid}/note");
    for missing in [
        path.replace(rid, "absent"),
        path.replace(&id.to_string(), "00000000000000000000000000"),
    ] {
        b.request("GET", &missing, "", 404).await;
    }
    ops::set_resource_note(
        &b.store,
        &id,
        rid,
        Some("left\0right\r\nbody\\0".into()),
        noted_core::Expect::Any,
        "fixture",
    )
    .unwrap();
    let baseline = || (b.store.list().unwrap(), b.store.head_seq());
    let before = baseline();
    let page = b.get(&path).await;
    let mut f = Form::read(&page, ".item-editor button");
    assert_eq!(f.values["text"], "left\\0right\r\nbody\\\\0");
    assert_eq!(f.values["escaped_text"], "true");
    assert_eq!(
        f.values["hash"],
        ops::load_item(&b.store, &id).unwrap().1.to_string()
    );
    b.submit(&f, 303).await;
    assert_eq!(baseline(), before);
    for (key, value) in [("hash", "bad"), ("text", r"\q")] {
        let mut bad = f.clone();
        bad.set(key, value);
        let doc = document(b.submit(&bad, 422).await).await;
        assert!(doc.select("[role=alert]").exists());
        let retry = Form::read(&doc, "form[data-unsaved] button");
        assert_eq!(retry.values["text"], bad.values["text"]);
        assert_eq!(retry.values["hash"], bad.values["hash"]);
        b.submit(&retry, 422).await;
    }
    let mut long = f.clone();
    long.set("text", &"x".repeat(limits::MAX_DOC_BYTES as usize));
    b.submit(&long, 422).await;
    long.set("text", &"x".repeat(limits::MAX_FORM_BYTES as usize));
    b.submit(&long, 413).await;
    assert_eq!(baseline(), before);
    f.set(
        "text",
        "```sh\r\nprintf ok\r\n```\r\n\r\n<&>\\0\\\\path\rnext\r\n",
    );
    let saved = b.submit(&f, 303).await;
    assert_eq!(
        saved.headers()[header::LOCATION],
        format!("/items/{id}#resource-{rid}")
    );
    let item = ops::load_item(&b.store, &id).unwrap().0;
    assert_eq!(
        item.resource(rid).unwrap().note.as_deref(),
        Some("```sh\nprintf ok\n```\n\n<&>\0\\path\nnext")
    );
    let card = b.get(&format!("/items/{id}")).await;
    assert!(
        card.select("#resource-r8c1dn .markdown .syn-code span")
            .exists()
    );
    let stored = baseline();
    f.set("text", "unsaved Δ <&>\\q");
    let refused = document(b.submit(&f, 409).await).await;
    let retry = Form::read(&refused, "form[data-unsaved] button");
    assert_eq!(retry.values["text"], f.values["text"]);
    assert!(refused.select("pre").text().contains(r"<&>\0\\path"));
    assert_eq!(baseline(), stored);
    let mut clear = Form::read(&b.get(&path).await, ".item-editor button");
    clear.set("text", "");
    b.submit(&clear, 303).await;
    assert!(
        ops::load_item(&b.store, &id)
            .unwrap()
            .0
            .resource(rid)
            .unwrap()
            .note
            .is_none()
    );
}

#[tokio::test]
async fn unavailable_item_keeps_body_and_resource_drafts_without_writes() {
    let b = Browser::new("store-basic", false).await;
    let id = "01M9SY6DNVZS8JAG15ZS5YMNRZ";
    let path = format!("/items/{id}");
    let file = b.store.dir().join(format!("items/{id}.md"));
    let mut body = Form::read(&b.get(&format!("{path}/edit")).await, ".item-editor button");
    let mut note = Form::read(
        &b.get(&format!("{path}/resources/r8c1dn/note")).await,
        ".item-editor button",
    );
    let draft = "unsaved <&> Δ";
    body.set("body", draft);
    note.set("text", draft);
    let mut label = Form::read(
        &b.get(&path).await,
        "aside form:has(input[name=new]) button",
    );
    label.set("new", "pending");
    ops::remove_resource(
        &b.store,
        &id.parse().unwrap(),
        "r8c1dn",
        noted_core::Expect::Any,
        "fixture",
    )
    .unwrap();
    let before = (b.store.list().unwrap(), b.store.head_seq());
    b.request("GET", &note.action, "", 404).await;
    let missing = document(b.submit(&note, 409).await).await;
    assert_eq!(
        missing
            .select("form[data-unsaved] textarea")
            .text()
            .as_ref(),
        draft
    );
    assert!(
        missing
            .select("form[data-unsaved] button[disabled]")
            .exists()
    );
    assert_eq!((b.store.list().unwrap(), b.store.head_seq()), before);
    for replacement in [
        Some(b"unreadable".to_vec()),
        Some(vec![b'x'; limits::MAX_DOC_BYTES as usize + 1]),
        None,
    ] {
        match replacement {
            Some(bytes) => fs::write(&file, bytes).unwrap(),
            None => fs::remove_file(&file).unwrap(),
        }
        b.store.reconcile().unwrap();
        let before = (b.store.list().unwrap(), b.store.head_seq());
        let refused = document(b.submit(&body, 409).await).await;
        assert_eq!(
            refused.select("main textarea[name=body]").text().as_ref(),
            draft
        );
        assert!(!refused.select("main form").exists());
        let refused = document(b.submit(&note, 409).await).await;
        assert_eq!(
            refused
                .select("form[data-unsaved] textarea")
                .text()
                .as_ref(),
            draft
        );
        assert!(
            refused
                .select("form[data-unsaved] button[disabled]")
                .exists()
        );
        let refused = document(b.submit(&label, 409).await).await;
        assert!(
            refused
                .select("form[data-unsaved] input[name=new][value=pending]")
                .exists()
        );
        assert_eq!(
            refused
                .select("form[data-unsaved] input[name=hash]")
                .attr("value")
                .as_deref(),
            Some(label.values["hash"].as_str())
        );
        assert_eq!((b.store.list().unwrap(), b.store.head_seq()), before);
    }
}

#[tokio::test]
async fn issue_relationships_child_creation_tree_rows_and_activity() {
    let b = Browser::new("store-basic", false).await;
    let id = "01M9SY6DNVZS8JAG15ZS5YMNRZ";
    let path = format!("/items/{id}");
    // A todo backlink exercises both its badge and its progress in the reference.
    let mut backlink = Form::read(&b.get("/items/new?kind=todo").await, ".item-editor button");
    backlink.set("title", "Account follow-up");
    backlink.set("body", &format!("See [the account](noted:{id})"));
    b.submit(&backlink, 303).await;
    let original = b.get(&path).await;
    let mut child = Form::read(&original, ".children details:last-child button");
    child.set("title", "Review the account");
    let response = b.submit(&child, 303).await;
    assert_eq!(response.headers()[header::LOCATION], path);
    let page = b.get(&path).await;
    assert_eq!(page.select(".children li .item-ref").length(), 2);
    for group in [".children", ".backlinks", "[data-side]"] {
        for component in [".kind", "a", ".progress"] {
            assert!(
                page.select(&format!("{group} .item-ref {component}"))
                    .exists()
            );
        }
    }
    assert!(page.select(".children .item-ref .badge").exists());
    assert!(page.select(".markdown ~ .children").exists());
    assert!(
        page.select("[data-side] .side-value .item-ref")
            .text()
            .contains("Onboarding")
    );
    assert!(
        page.select(&format!("a[href='/board?parent={id}']"))
            .exists()
    );
    assert!(page.select(".timeline > [data-activity-list]").exists());
    assert!(!page.select("details [data-activity-list]").exists());
    let events = page.select("[data-activity-list] li");
    assert_eq!(events.length(), 4);
    let times: Vec<_> = events
        .iter()
        .map(|li| li.select("time").attr("datetime").unwrap().to_string())
        .collect();
    assert!(times.windows(2).all(|w| w[0] > w[1]));
    assert!(
        events
            .first()
            .text()
            .contains("started Provision Slurm account")
    );
    assert!(events.last().text().contains("created this todo"));
    let tree = b.get("/items").await;
    let row = tree
        .select(".tree-row")
        .iter()
        .find(|row| row.select(&format!("a[href='{path}']")).exists())
        .unwrap();
    for component in [".kind", ".badge", ".due", ".tags a.label", ".progress"] {
        assert!(row.select(component).exists());
    }
    for doc in [page, tree, b.get("/items/new?kind=todo").await] {
        let text = doc.select("main").text();
        for entry in noted_core::Index::build(&b.store).unwrap().entries() {
            assert!(!text.contains(&entry.id.to_string()));
        }
    }
}

const TODO: &str = "01M8RQKSEG0000000000000002";

fn state_of(b: &Browser) -> (Vec<(noted_core::DocPath, noted_core::Hash)>, u64) {
    (b.store.list().unwrap(), b.store.head_seq())
}

/// The Parent form as a browser posts it: `Form::read` keeps the last radio, the checked one is the choice.
fn parent_form(doc: &dom_query::Document) -> Form {
    let mut form = Form::read(doc, "aside form:has(input[name=parent]) button[value=to]");
    let checked = doc.select("aside input[name=parent][checked]");
    assert_eq!(checked.length(), 1, "one parent is chosen");
    form.set(
        "parent",
        checked.attr("value").as_deref().unwrap_or_default(),
    );
    form
}

fn open_panel(doc: &dom_query::Document, form: &str) -> bool {
    // The branches of the parent tree are `details` too: only the pop-overs count here.
    let open = doc.select("aside[data-side] details[data-pop][open]");
    open.length() == 1 && open.select(&format!("form[data-unsaved]{form}")).length() == 1
}

#[tokio::test]
async fn each_side_form_refuses_a_stale_hash_and_a_bad_value_with_its_panel_open() {
    let b = Browser::new("store-v12", false).await;
    let path = format!("/items/{TODO}");
    let page = b.get(&path).await;
    let stale = noted_core::Hash::of(b"an older version").to_string();
    let (_, hash) = ops::load_item(&b.store, &TODO.parse().unwrap()).unwrap();
    let before = state_of(&b);

    let mut state = Form::read(&page, "aside form[data-state-form] button[value=cancel]");
    let mut due = Form::read(&page, "aside form:has(input[name=due]) button:not([name])");
    let mut parent = parent_form(&page);
    for (form, field, bad, shown) in [
        (&mut state, "action", "bogus", "[data-state-form]"),
        (&mut due, "due", "not a date", ":has(input[name=due])"),
        (&mut parent, "parent", TODO, ":has(input[name=parent])"),
    ] {
        let saved = form.values[field].clone();
        form.set("hash", &stale);
        let conflict = document(b.submit(form, 409).await).await;
        assert!(open_panel(&conflict, shown), "{field} 409");
        assert!(conflict.select("aside [role=alert]").exists(), "{field}");
        assert_eq!(
            conflict
                .select("aside form[data-unsaved] input[name=hash]")
                .attr("value")
                .as_deref(),
            Some(hash.to_string().as_str())
        );
        assert_eq!(state_of(&b), before);
        form.set("hash", &hash.to_string());
        form.set(field, bad);
        let invalid = document(b.submit(form, 422).await).await;
        assert!(open_panel(&invalid, shown), "{field} 422");
        assert!(invalid.select("aside [role=alert]").exists(), "{field}");
        if field == "due" {
            assert_eq!(
                invalid
                    .select("aside input[name=due]")
                    .attr("value")
                    .as_deref(),
                Some(bad)
            );
        }
        assert_eq!(
            invalid
                .select("aside form[data-unsaved] input[name=hash]")
                .attr("value")
                .as_deref(),
            Some(hash.to_string().as_str())
        );
        assert_eq!(state_of(&b), before);
        form.set(field, &saved);
    }
    let typed = document(b.submit(&due, 303).await).await;
    drop(typed);

    let mut labels = vec![
        (
            "csrf".to_string(),
            page.select("input[name=csrf]")
                .attr("value")
                .unwrap()
                .to_string(),
        ),
        ("hash".to_string(), stale.clone()),
        ("was".to_string(), "doing".to_string()),
        ("was".to_string(), "hpc".to_string()),
        ("label".to_string(), "doing".to_string()),
        ("new".to_string(), "x".repeat(33)),
    ];
    let encode = |fields: &[(String, String)]| {
        url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs(fields)
            .finish()
    };
    let before = state_of(&b);
    let conflict = document(
        b.request("POST", &format!("{path}/labels"), &encode(&labels), 409)
            .await,
    )
    .await;
    assert!(open_panel(&conflict, ":has(input[name=new])"));
    assert_eq!(state_of(&b), before);
    let (_, hash) = ops::load_item(&b.store, &TODO.parse().unwrap()).unwrap();
    labels[1].1 = hash.to_string();
    let invalid = document(
        b.request("POST", &format!("{path}/labels"), &encode(&labels), 422)
            .await,
    )
    .await;
    assert!(open_panel(&invalid, ":has(input[name=new])"));
    let typed = "x".repeat(33);
    assert!(
        invalid
            .select(&format!("aside input[name=label][checked][value={typed}]"))
            .exists()
    );
    assert_eq!(state_of(&b), before);
}

#[tokio::test]
async fn labels_post_applies_only_the_difference_from_was_and_keeps_the_other_writers_label() {
    use noted_core::{
        DocPath, Expect,
        events::{self, EventKind},
    };
    let id: ItemId = TODO.parse().unwrap();
    let mut outcomes = Vec::new();
    for old_fields in [false, true] {
        let b = Browser::new("store-v12", false).await;
        let path = format!("/items/{TODO}");
        let page = b.get(&path).await;
        let csrf = page
            .select("input[name=csrf]")
            .attr("value")
            .unwrap()
            .to_string();
        let (_, seen) = ops::load_item(&b.store, &id).unwrap();
        ops::set_labels(
            &b.store,
            &id,
            &["blocked".into()],
            &[],
            Expect::Hash(seen),
            "other",
        )
        .unwrap();
        let encode = |hash: &str| {
            let mut body = url::form_urlencoded::Serializer::new(String::new());
            body.append_pair("csrf", &csrf).append_pair("hash", hash);
            if old_fields {
                body.append_pair("remove", "hpc");
            } else {
                body.append_pair("label", "doing")
                    .append_pair("was", "doing")
                    .append_pair("was", "hpc")
                    .append_pair("new", "");
            }
            body.finish()
        };
        let item_file = DocPath::item(&id);
        let (bytes_before, current) = b.store.read(&item_file).unwrap().unwrap();
        let log_before = b.store.read(&DocPath::events(&id)).unwrap().unwrap().0;
        let seq = b.store.head_seq();
        b.request(
            "POST",
            &format!("{path}/labels"),
            &encode(&seen.to_string()),
            409,
        )
        .await;
        assert_eq!(b.store.read(&item_file).unwrap().unwrap().0, bytes_before);
        assert_eq!(
            b.store.read(&DocPath::events(&id)).unwrap().unwrap().0,
            log_before
        );
        assert_eq!(b.store.head_seq(), seq);
        b.request(
            "POST",
            &format!("{path}/labels"),
            &encode(&current.to_string()),
            303,
        )
        .await;
        let (item, _) = ops::load_item(&b.store, &id).unwrap();
        assert_eq!(item.tags, ["blocked", "doing"]);
        let log = b.store.read(&DocPath::events(&id)).unwrap().unwrap().0;
        let appended = events::parse(log.strip_prefix(log_before.as_slice()).unwrap());
        assert_eq!(appended.len(), 1);
        assert_eq!(
            appended[0].kind,
            EventKind::Labels {
                added: vec![],
                removed: vec!["hpc".into()]
            }
        );
        let text = String::from_utf8(b.store.read(&item_file).unwrap().unwrap().0).unwrap();
        outcomes.push(
            text.lines()
                .filter(|l| !l.starts_with("updated"))
                .collect::<Vec<_>>()
                .join("\n"),
        );
    }
    assert_eq!(outcomes[0], outcomes[1]);
}

#[tokio::test]
async fn a_name_added_and_removed_together_is_422_and_nothing_is_written() {
    let b = Browser::new("store-v12", false).await;
    let path = format!("/items/{TODO}");
    let page = b.get(&path).await;
    let (_, hash) = ops::load_item(&b.store, &TODO.parse().unwrap()).unwrap();
    let body = url::form_urlencoded::Serializer::new(String::new())
        .append_pair(
            "csrf",
            &page.select("input[name=csrf]").attr("value").unwrap(),
        )
        .append_pair("hash", &hash.to_string())
        .append_pair("add", "hpc")
        .append_pair("remove", "hpc")
        .finish();
    let before = state_of(&b);
    let refused = document(
        b.request("POST", &format!("{path}/labels"), &body, 422)
            .await,
    )
    .await;
    assert!(open_panel(&refused, ":has(input[name=new])"));
    assert_eq!(state_of(&b), before);
}

#[tokio::test]
async fn cancel_is_a_link_that_writes_nothing_and_the_parent_picker_leaves_out_the_subtree() {
    let b = Browser::new("store-v12", false).await;
    let root = "01M8RQKRF80000000000000001";
    let page = b.get(&format!("/items/{root}")).await;
    let before = state_of(&b);
    let todo = b.get(&format!("/items/{TODO}")).await;
    let cancels = todo.select("aside[data-side] a[data-cancel]");
    assert!(cancels.length() >= 4);
    for link in cancels.iter() {
        assert_eq!(
            link.attr("href").as_deref(),
            Some(format!("/items/{TODO}").as_str())
        );
        assert!(!link.is("button"));
    }
    b.get(&format!("/items/{root}")).await;
    assert_eq!(state_of(&b), before);

    let index = noted_core::Index::build(&b.store).unwrap();
    let mut subtree = vec![root.parse::<ItemId>().unwrap()];
    let mut at = 0;
    while at < subtree.len() {
        let next: Vec<_> = index.children(&subtree[at]).to_vec();
        subtree.extend(next);
        at += 1;
    }
    assert!(subtree.len() > 1);
    let offered: Vec<String> = page
        .select("aside [data-tree] input[name=parent]")
        .iter()
        .map(|o| o.attr("value").unwrap().to_string())
        .collect();
    assert!(offered.contains(&String::new()));
    for id in &subtree {
        assert!(!offered.contains(&id.to_string()), "{id}");
    }
    let outside = index
        .entries()
        .into_iter()
        .filter(|e| !subtree.contains(&e.id))
        .count();
    assert_eq!(offered.len(), outside + 1);
}

#[tokio::test]
async fn side_column_forms_and_hooks_kept_by_the_item_script_are_on_the_page() {
    let b = Browser::new("store-v12", false).await;
    let page = b.get(&format!("/items/{TODO}")).await;
    for hook in [
        "[data-item-values]",
        "[data-protect-open]",
        "[data-live]",
        "[data-side]",
        "[data-toast]",
        "[data-pop]",
        "[data-pick]",
        "[data-pick-search]",
        "[data-pick-list]",
        "[data-pick-count]",
        "[data-tracker]",
        "[data-stages]",
        "[data-stage-row]",
        "[data-stage-summary]",
        "[data-stage-form]",
        "[data-stage-controls]",
        "[data-item-heading]",
        "[data-item-actions]",
        "[data-item-body]",
        "[data-child-items]",
        "[data-linked-items]",
        "[data-resource-list]",
        "[data-activity-list]",
        "a[data-cancel]",
    ] {
        assert!(page.select(hook).exists(), "{hook}");
    }
    let (_, hash) = ops::load_item(&b.store, &TODO.parse().unwrap()).unwrap();
    assert_eq!(
        page.select("main article[data-item]")
            .attr("data-hash")
            .as_deref(),
        Some(hash.to_string().as_str()),
        "the article names the version it shows, for the toast of item.js"
    );
    let note = b.get("/items/01M8RQKRF80000000000000001").await;
    assert!(note.select("[data-item-values]").exists());
    let unsaved = document(
        b.submit(
            &{
                let mut f = Form::read(&page, "aside form:has(input[name=due]) button:not([name])");
                f.set("due", "nope");
                f
            },
            422,
        )
        .await,
    )
    .await;
    assert!(unsaved.select("form[data-draft][data-unsaved]").exists());
}

#[tokio::test]
async fn open_in_items_delete_redirect_and_the_nul_body_follow_the_contract() {
    let b = Browser::new("store-v12", false).await;
    let page = b.get(&format!("/items/{TODO}")).await;
    assert_eq!(
        page.select("aside a[href^='/items?root=']")
            .attr("href")
            .as_deref(),
        Some(format!("/items?root={TODO}").as_str())
    );
    let menu = page.select("[data-item-actions] details.pop");
    assert_eq!(menu.length(), 1);
    assert_eq!(
        menu.select("summary span[aria-hidden]").text().as_ref(),
        "⋯"
    );
    assert!(menu.select("button.danger[name=mode]").exists());
    let ask = menu.select("div.pop-panel > details.delete-ask:not([open])");
    assert_eq!(
        ask.length(),
        1,
        "the panel offers a Delete… entry that is shut"
    );
    assert_eq!(
        ask.select("details.delete-ask > summary").text().as_ref(),
        "Delete…"
    );
    assert!(ask.select("p").text().contains("This cannot be undone"));
    assert!(
        ask.select("form[action$='/delete'] button.danger[name=mode]")
            .exists()
    );
    assert!(!page.select("aside button[name=mode]").exists());
    let mut confirm = Form::read(&page, "button[name=mode][value=subtree]");
    assert_eq!(
        b.submit(&confirm, 303).await.headers()[header::LOCATION],
        "/items"
    );
    confirm.set("hash", &confirm.values["hash"].clone());

    let id: ItemId = "01M8RQKTDR0000000000000003".parse().unwrap();
    let body = "nul \0 here\n\n**bold**";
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
    let shown = b.get(&format!("/items/{id}")).await;
    let page_html = shown.select("[data-item-body]").inner_html().to_string();
    let preview = url::form_urlencoded::Serializer::new(String::new())
        .append_pair(
            "csrf",
            &shown.select("input[name=csrf]").attr("value").unwrap(),
        )
        .append_pair("body", &body.replace('\0', "\\0"))
        .append_pair("escaped_body", "true")
        .finish();
    let response = b
        .request("POST", &format!("/preview?item={id}"), &preview, 200)
        .await;
    let bytes = to_bytes(response.into_body(), limits::MAX_FORM_BYTES as usize)
        .await
        .unwrap();
    let preview = String::from_utf8(bytes.to_vec()).unwrap();
    let norm = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(page_html.contains('\u{fffd}'));
    assert_eq!(norm(&page_html), norm(&preview));
}

#[tokio::test]
async fn due_save_writes_the_date_and_clear_removes_it_and_both_keep_the_body_bytes() {
    let b = Browser::new("store-v12", false).await;
    let id: ItemId = TODO.parse().unwrap();
    let body = "first\r\nsecond\rthird \0 nul\n\nlast\n";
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
    let path = format!("/items/{TODO}");
    let due_of = || match ops::load_item(&b.store, &id).unwrap().0.todo {
        Some(todo) => todo.due.map(|d| d.to_string()),
        None => None,
    };
    let mut save = Form::read(
        &b.get(&path).await,
        "aside form:has(input[name=due]) button:not([name])",
    );
    save.set("due", "2031-02-03");
    b.submit(&save, 303).await;
    assert_eq!(due_of().as_deref(), Some("2031-02-03"));
    assert_eq!(ops::load_item(&b.store, &id).unwrap().0.body, body);

    let mut clear = Form::read(
        &b.get(&path).await,
        "aside form:has(input[name=due]) button[name=clear]",
    );
    assert_eq!(clear.values["clear"], "1");
    clear.set("due", "2031-02-03");
    b.submit(&clear, 303).await;
    assert_eq!(due_of(), None);
    assert_eq!(ops::load_item(&b.store, &id).unwrap().0.body, body);
}

#[tokio::test]
#[ignore = "needs Node; the report shows the run"]
async fn node_runs_item_js_and_every_hook_it_queries_is_on_the_page() {
    let script = r#"
const fs = require('fs');
const queried = new Set();
const el = () => new Proxy(function () {}, {
  get: (_, key) => key === 'matches' || key === 'closest' ? () => null
    : key === 'querySelectorAll' ? (s) => { queried.add(s); return []; }
    : key === 'querySelector' ? (s) => { queried.add(s); return null; }
    : key === 'addEventListener' || key === 'observe' ? () => {}
    : key === 'dataset' ? {} : key === 'textContent' ? '' : undefined,
});
const doc = {
  querySelector: (s) => { queried.add(s); return null; },
  querySelectorAll: (s) => { queried.add(s); return []; },
  addEventListener() {}, createElement: el, body: el(), activeElement: null,
};
global.document = doc;
global.CSS = {escape: (s) => s};
global.MutationObserver = class { observe() {} };
global.window = {noted: {holdsDraft: () => false, reconcile: {}, refresh() {}}};
new Function(fs.readFileSync(process.argv[1], 'utf8'))();
if (typeof window.noted.reconcile.item !== 'function') throw new Error('no reconcile.item');
console.log(JSON.stringify([...queried]));
"#;
    let js = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/js/item.js");
    let output = std::process::Command::new("node")
        .args(["-e", script, "--"])
        .arg(&js)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let queried: Vec<String> = serde_json::from_slice(&output.stdout).unwrap();
    let b = Browser::new("store-v12", false).await;
    let page = b.get(&format!("/items/{TODO}")).await;
    for selector in queried.iter().filter(|s| s.starts_with("[data-")) {
        // core.js creates `[data-message]` at run time; `[data-item=ID]` is built from a path.
        if selector.contains("data-item=") || selector == "[data-message]" {
            continue;
        }
        assert!(page.select(selector).exists(), "{selector}");
    }
}

#[test]
#[ignore = "needs Node; the report shows the run"]
fn item_js_mirrors_the_core_message_into_the_toast_and_ui_js_does_not_loop_with_it() {
    let script = r#"
const fs = require('fs');
const observers = [];
function note(node) {
  for (const o of observers) {
    if (o.targets.some(t => t.contains(node))) o.pending.push({target: node});
  }
}
class Text { constructor(v) { this.nodeType = 3; this.textContent = v; this.parentNode = null; } }
class Node_ {
  constructor(attrs = {}) { this.nodeType = 1; this.attrs = attrs; this.childNodes = []; this.parentNode = null; this.hidden = false; }
  get textContent() { return this.childNodes.map(c => c.textContent).join(''); }
  set textContent(v) {
    for (const c of this.childNodes) c.parentNode = null;
    this.childNodes = [];
    if (v !== '') { const t = new Text(v); t.parentNode = this; this.childNodes.push(t); }
    note(this);
  }
  append(...nodes) { for (const n of nodes) { n.parentNode = this; this.childNodes.push(n); } note(this); }
  replaceChildren(...nodes) { for (const c of this.childNodes) c.parentNode = null; this.childNodes = []; this.append(...nodes); }
  remove() {
    const parent = this.parentNode;
    if (!parent) return;
    parent.childNodes = parent.childNodes.filter(c => c !== this);
    this.parentNode = null;
    note(parent);
  }
  contains(other) { for (let e = other; e; e = e.parentNode) if (e === this) return true; return false; }
  matches(selector) { return selector === '[data-toast]' && 'data-toast' in this.attrs; }
  closest(selector) { for (let e = this; e; e = e.parentNode) if (e.matches && e.matches(selector)) return e; return null; }
  setAttribute(name, value) { this.attrs[name] = value; }
  getAttribute(name) { return name in this.attrs ? this.attrs[name] : null; }
  addEventListener(type, fn) { (this.listeners[type] ??= []).push(fn); }
  get listeners() { return this._listeners ??= {}; }
  get dataset() { const o = {}; for (const k of Object.keys(this.attrs)) if (k.startsWith('data-')) o[k.slice(5)] = this.attrs[k]; return o; }
  querySelector() { return null; }
  querySelectorAll() { return []; }
  replaceWith() {}
  focus() {}
}
class Observer {
  constructor(fn) { this.fn = fn; this.targets = []; this.pending = []; this.calls = 0; observers.push(this); }
  observe(target) { this.targets.push(target); }
  takeRecords() { const out = this.pending; this.pending = []; return out; }
}
const flush = () => {
  let rounds = 0;
  while (observers.some(o => o.pending.length)) {
    if (++rounds > 20) throw new Error('observers keep triggering each other');
    for (const o of observers) { const records = o.takeRecords(); if (records.length) { o.calls++; o.fn(records); } }
  }
  return rounds;
};
let toast = new Node_({'data-toast': ''});
const notice = new Node_({'data-message': ''});
const main = new Node_();
const article = new Node_({'data-item': 'X', 'data-hash': 'h1'});
main.querySelector = s => s === '[data-item="X"]' ? article : null;
const document = {
  querySelector: s => ({'[data-toast]': toast, '[data-message]': notice, 'main > [data-item]': article, main}[s] ?? null),
  querySelectorAll: s => s === '[data-toast]' ? [toast] : [],
  addEventListener() {}, createElement: tag => new Node_({tag}), activeElement: null,
};
const window = {noted: {holdsDraft: () => true, reconcile: {}, refresh() {}}};
const run = file => new Function('document', 'window', 'MutationObserver', 'CSS', fs.readFileSync(file, 'utf8'))(document, window, Observer, {escape: s => s});
run(process.argv[1]);
run(process.argv[2]);
const fail = (what, detail) => { console.log(what + ': ' + JSON.stringify(detail)); process.exit(1); };
const closeButtons = () => toast.childNodes.filter(n => n.attrs && n.attrs.tag === 'button').length;
const texts = () => toast.childNodes.filter(n => n.nodeType === 3).map(n => n.textContent);

if (!notice.hidden) fail('core message hidden', notice.hidden);
const before = observers.map(o => o.calls);
notice.textContent = 'changed elsewhere — reload to see the current version';
const rounds = flush();
if (texts().join() !== notice.textContent) fail('the toast shows the message', texts());
if (closeButtons() !== 1) fail('ui.js put its close button back after the replacement', closeButtons());
if (rounds > 4) fail('settles in a few rounds', rounds);
const settled = observers.map(o => o.calls);
if (flush() !== 0 || observers.map(o => o.calls).join() !== settled.join()) fail('nothing fires after it settled', settled);
const mine = observers.filter(o => o.targets.includes(notice));
if (mine.length !== 1 || mine[0].calls !== 1) fail('the item.js observer ran once for one message', mine.map(o => o.calls));
if (notice.childNodes.length !== 1 || notice.textContent === '') fail('ui.js never writes to the core message', notice.textContent);

toast.replaceChildren();
flush();
notice.textContent = 'changed elsewhere — reload to see the current version';
flush();
if (texts().length !== 1 || closeButtons() !== 1) fail('a second message after the toast was dismissed', [texts(), closeButtons()]);

const changed = 'changed elsewhere — reload to see the current version';
const pageOf = hash => ({querySelector: s => s === '[data-item="X"]' ? new Node_({'data-item': 'X', 'data-hash': hash}) : null});
const announce = hash => {
  // core.js order: reconcile.item, noted:refreshed, then the message.
  window.noted.reconcile.item('/items/X', pageOf(hash), false);
  for (const f of main.listeners['noted:refreshed'] || []) f();
  notice.textContent = changed;
  if (flush() > 4) fail('settles in a few rounds', hash);
};
// An unprotected refresh replaces everything inside main, the toast included (R135-3).
toast.replaceChildren();
flush();
const detached = toast;
toast = new Node_({'data-toast': ''});
for (const f of main.listeners['noted:refreshed'] || []) f();
notice.textContent = '';
flush();
// R135-4: the same version shows nothing, another version shows the toast, in the live toast.
announce('h1');
if (toast.textContent !== '' || detached.textContent !== '') fail('the same hash shows no toast', [toast.textContent, detached.textContent]);
announce('h2');
if (texts().join() !== changed) fail('another hash shows the toast in the toast that is on the page', texts());
if (closeButtons() !== 1) fail('ui.js put its close button on the new toast', closeButtons());
if (detached.childNodes.length) fail('the detached toast is not written', detached.textContent);
toast.replaceChildren();
flush();
announce('h1');
if (toast.textContent !== '') fail('the same hash again shows no toast', toast.textContent);
// A refresh that did not reconcile the item (a redirect) has no verdict and shows the notice.
notice.textContent = changed;
flush();
if (texts().join() !== changed) fail('no verdict shows the notice', texts());
console.log('ok');
process.exit(0);
"#;
    let assets = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/js");
    let output = std::process::Command::new("node")
        .args(["-e", script, "--"])
        .arg(assets.join("ui.js"))
        .arg(assets.join("item.js"))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[tokio::test]
async fn parent_is_a_searchable_single_choice_list_that_redraws_the_typed_choice() {
    let b = Browser::new("store-basic", false).await;
    let first = b.create("First parent", "").await;
    let second = b.create("Second parent", "").await;
    let first_id = first.trim_start_matches("/items/");
    let second_id = second.trim_start_matches("/items/");
    let child = b.create("Child", first_id).await;
    let page = b.get(&child).await;

    let pick = page.select("aside .ptree");
    assert!(pick.select("[data-tree=parent] ul").exists());
    assert!(!page.select("aside select[name=parent]").exists());
    assert!(!page.select("[data-pick=parent]").exists());
    assert!(pick.select("input[data-tree-search][hidden]").exists());
    assert!(
        pick.select("[data-tree] input[type=radio][name=parent]")
            .length()
            >= 4
    );
    assert!(
        pick.select("li[data-tree-item=''] input[type=radio][value='']")
            .exists()
    );
    assert_eq!(
        pick.select("input[name=parent][checked]")
            .attr("value")
            .as_deref(),
        Some(first_id)
    );
    assert!(
        pick.select("[data-tree-chosen]")
            .text()
            .contains("First parent")
    );
    assert!(
        page.select("aside form:has(input[name=parent]) a[data-cancel]")
            .exists()
    );

    let mut form = parent_form(&page);
    assert_eq!(form.values["action"], "to");
    let (_, hash) = ops::load_item(
        &b.store,
        &child.trim_start_matches("/items/").parse().unwrap(),
    )
    .unwrap();
    assert_eq!(form.values["hash"], hash.to_string());
    let before = state_of(&b);
    form.set("parent", second_id);
    form.set(
        "hash",
        &noted_core::Hash::of(b"an older version").to_string(),
    );
    let conflict = document(b.submit(&form, 409).await).await;
    assert!(open_panel(&conflict, ":has(input[name=parent])"));
    assert_eq!(
        conflict
            .select("aside input[name=parent][checked]")
            .attr("value")
            .as_deref(),
        Some(second_id)
    );
    assert_eq!(state_of(&b), before);

    let replay = parent_form(&conflict);
    assert_eq!(replay.values["parent"], second_id);
    assert_eq!(replay.values["hash"], hash.to_string());
    b.submit(&replay, 303).await;
    let id: ItemId = child.trim_start_matches("/items/").parse().unwrap();
    assert_eq!(
        ops::load_item(&b.store, &id)
            .unwrap()
            .0
            .parent
            .map(|p| p.to_string())
            .as_deref(),
        Some(second_id)
    );
    let mut root = parent_form(&b.get(&child).await);
    root.set("parent", "");
    b.submit(&root, 303).await;
    assert_eq!(ops::load_item(&b.store, &id).unwrap().0.parent, None);
}

/// What a browser posts for the Labels form of `doc`: its hidden fields, the ticked boxes and the text field.
fn labels_body(doc: &dom_query::Document) -> String {
    let form = doc.select("aside form:has(input[name=new])");
    let values = |selector: &str| -> Vec<String> {
        form.select(selector)
            .iter()
            .map(|e| e.attr("value").unwrap_or_default().to_string())
            .collect()
    };
    let mut body = url::form_urlencoded::Serializer::new(String::new());
    body.append_pair("csrf", &values("input[name=csrf]")[0])
        .append_pair("hash", &values("input[name=hash]")[0]);
    for was in values("input[name=was]") {
        body.append_pair("was", &was);
    }
    for label in values("input[name=label][checked]") {
        body.append_pair("label", &label);
    }
    body.append_pair("new", &values("input[name=new]")[0]);
    body.finish()
}

#[tokio::test]
async fn a_labels_conflict_page_ticks_the_other_writers_label_and_its_replay_keeps_it() {
    use noted_core::{
        DocPath, Expect,
        events::{self, EventKind},
    };
    let b = Browser::new("store-v12", false).await;
    let id: ItemId = TODO.parse().unwrap();
    let path = format!("/items/{TODO}/labels");
    let page = b.get(&format!("/items/{TODO}")).await;
    let csrf = page
        .select("input[name=csrf]")
        .attr("value")
        .unwrap()
        .to_string();
    let (_, seen) = ops::load_item(&b.store, &id).unwrap();
    ops::set_labels(
        &b.store,
        &id,
        &["blocked".into()],
        &[],
        Expect::Hash(seen),
        "other",
    )
    .unwrap();
    let stale = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("csrf", &csrf)
        .append_pair("hash", &seen.to_string())
        .append_pair("was", "doing")
        .append_pair("was", "hpc")
        .append_pair("label", "doing")
        .append_pair("new", "")
        .finish();
    let log_before = b.store.read(&DocPath::events(&id)).unwrap().unwrap().0;
    let conflict = document(b.request("POST", &path, &stale, 409).await).await;
    assert!(open_panel(&conflict, ":has(input[name=new])"));
    let form = conflict.select("aside form:has(input[name=new])");
    assert!(
        form.select("input[name=label][value=blocked][checked]")
            .exists()
    );
    assert!(form.select("input[name=was][value=blocked]").exists());
    assert!(
        form.select("input[name=label][value=doing][checked]")
            .exists()
    );
    assert!(
        !form
            .select("input[name=label][value=hpc][checked]")
            .exists()
    );

    b.request("POST", &path, &labels_body(&conflict), 303).await;
    let (item, _) = ops::load_item(&b.store, &id).unwrap();
    assert_eq!(item.tags, ["blocked", "doing"]);
    let log = b.store.read(&DocPath::events(&id)).unwrap().unwrap().0;
    let appended = events::parse(log.strip_prefix(log_before.as_slice()).unwrap());
    assert_eq!(appended.len(), 1);
    assert_eq!(
        appended[0].kind,
        EventKind::Labels {
            added: vec![],
            removed: vec!["hpc".into()]
        }
    );
}

#[tokio::test]
async fn a_labels_post_that_asks_for_no_change_is_303_and_writes_nothing() {
    let b = Browser::new("store-v12", false).await;
    let id: ItemId = TODO.parse().unwrap();
    let path = format!("/items/{TODO}/labels");
    let page = b.get(&format!("/items/{TODO}")).await;
    let csrf = page
        .select("input[name=csrf]")
        .attr("value")
        .unwrap()
        .to_string();
    let (item, hash) = ops::load_item(&b.store, &id).unwrap();
    let body = |hash: &str, new: &str| {
        let mut body = url::form_urlencoded::Serializer::new(String::new());
        body.append_pair("csrf", &csrf).append_pair("hash", hash);
        for tag in &item.tags {
            body.append_pair("was", tag).append_pair("label", tag);
        }
        body.append_pair("new", new).finish()
    };
    let before = state_of(&b);
    b.request("POST", &path, &body(&hash.to_string(), ""), 303)
        .await;
    assert_eq!(state_of(&b), before, "the current hash and no change");
    let stale = noted_core::Hash::of(b"an older version").to_string();
    b.request("POST", &path, &body(&stale, ""), 303).await;
    assert_eq!(state_of(&b), before, "a stale hash and no change");
    b.request("POST", &path, &body("not a hash", ""), 422).await;
    b.request("POST", &path, &body(&stale, "x"), 409).await;
    assert_eq!(state_of(&b), before);
    b.request("POST", &path, &body(&hash.to_string(), "extra"), 303)
        .await;
    assert_ne!(state_of(&b), before, "a new label is still written");
}

#[tokio::test]
async fn a_due_row_without_a_date_says_no_due_date() {
    let b = Browser::new("store-v12", false).await;
    let index = noted_core::Index::build(&b.store).unwrap();
    let mut seen = [false];
    for entry in index.entries() {
        let (item, _) = ops::load_item(&b.store, &entry.id).unwrap();
        let Some(todo) = item.todo else { continue };
        let page = b.get(&format!("/items/{}", entry.id)).await;
        let row = page
            .select("aside .side-row")
            .iter()
            .find(|r| r.select(".side-label").text().as_ref() == "Due")
            .expect("a todo has a Due row");
        let value = row.select(".side-value").text();
        if todo.due.is_none() {
            assert_eq!(value.trim(), "No due date", "{}", entry.id);
            seen[0] = true;
        } else {
            assert_ne!(value.trim(), "No due date", "{}", entry.id);
        }
    }
    assert!(seen[0], "the fixture has a todo without a date");
}

const BASIC_TODO: &str = "01M9SY6DNVZS8JAG15ZS5YMNRZ";
const ARCHIVE: &str = "4c3a0d1273d48bc09510b822cd326ac1a29604d65beb72f5d29b1b8727f62a78";

fn changed_paths(
    before: &[(noted_core::DocPath, noted_core::Hash)],
    after: &[(noted_core::DocPath, noted_core::Hash)],
) -> Vec<String> {
    let mut paths = after
        .iter()
        .filter(|entry| !before.contains(entry))
        .map(|(path, _)| path.to_string())
        .chain(
            before
                .iter()
                .filter(|(path, _)| after.iter().all(|(other, _)| other != path))
                .map(|(path, _)| path.to_string()),
        )
        .collect::<Vec<_>>();
    paths.sort();
    paths
}

fn item_paths(id: &str) -> Vec<String> {
    let id: ItemId = id.parse().unwrap();
    vec![noted_core::DocPath::item(&id).to_string()]
}

fn resource_of(b: &Browser, id: &str, rid: &str) -> noted_core::Resource {
    let (item, _) = ops::load_item(&b.store, &id.parse().unwrap()).unwrap();
    item.resource(rid).unwrap().clone()
}

#[tokio::test]
async fn the_resources_panel_is_drawn_without_a_resource_and_a_card_has_one_row_of_buttons() {
    let b = Browser::new("store-basic", false).await;
    let empty = document(
        b.request("GET", &b.create("A note without links", "").await, "", 200)
            .await,
    )
    .await;
    assert!(empty.select("section#resources h2").exists());
    assert!(empty.select("ul.resources[data-resource-list]").exists());
    assert!(!empty.select("ul.resources li.resource[id]").exists());
    let add = empty.select("details[data-pop]:has(form[action$='/resources'])");
    assert_eq!(add.length(), 1);
    assert_eq!(add.select("summary").text().trim(), "Add link");
    assert_eq!(add.attr("open"), None);
    let form = add.select("form[action$='/resources']");
    assert!(form.select("input[name=hash]").attr("value").is_some());
    assert!(form.select("input[name=csrf]").length() <= 1);
    assert_eq!(form.select("a[data-cancel]").length(), 1);

    let page = b.get(&format!("/items/{BASIC_TODO}")).await;
    for (rid, archived) in [("r8c1dn", true), ("j2v6ys", false)] {
        let card = page.select(&format!("li.resource#resource-{rid}"));
        assert_eq!(card.length(), 1, "{rid}");
        let row = card.select("[data-resource-actions]");
        assert_eq!(row.length(), 1);
        let labels = row
            .children()
            .iter()
            .map(|c| {
                if c.is("details") {
                    c.select("summary").text().trim().to_owned()
                } else if c.is("form") {
                    c.select("button").text().trim().to_owned()
                } else {
                    c.text().trim().to_owned()
                }
            })
            .collect::<Vec<_>>();
        let second = if archived { "Archived copy" } else { "Archive" };
        assert_eq!(labels, ["Open", second, "Note", "Edit", "Delete"], "{rid}");
        assert_eq!(card.select("details[data-pop]").length(), 2);
        let edit = card.select(&format!("form[action$='/resources/{rid}']"));
        let hint = edit.select(".resource-hint").text();
        assert_eq!(
            hint.contains("Changing the address removes the archived copy."),
            archived,
            "{rid}"
        );
        let delete = card.select(&format!("form[action$='/resources/{rid}/delete']"));
        assert!(delete.text().contains("Remove this link?"));
        for form in [&edit, &delete] {
            assert!(form.select("input[name=hash]").attr("value").is_some());
            let cancel = form.select("a[data-cancel]");
            assert_eq!(
                cancel.attr("href").as_deref(),
                Some(format!("/items/{BASIC_TODO}?").as_str())
            );
            assert_eq!(form.select("[class~=button-row] > *").length(), 2);
            let href = cancel.attr("href").unwrap().to_string();
            assert!(b.get(&href).await.select("section#resources").exists());
        }
    }
    let note = page.select("#resource-j2v6ys .markdown");
    assert_eq!(note.length(), 1);
    assert_eq!(
        page.html()
            .matches("internal checklist, not archived")
            .count(),
        1
    );
}

#[tokio::test]
async fn resource_edit_and_delete_with_a_stale_hash_are_409_and_write_nothing() {
    let b = Browser::new("store-basic", false).await;
    let path = format!("/items/{BASIC_TODO}");
    let page = b.get(&path).await;
    let stale = noted_core::Hash::of(b"an older version").to_string();
    let (_, hash) = ops::load_item(&b.store, &BASIC_TODO.parse().unwrap()).unwrap();
    let before = state_of(&b);
    for rid in ["r8c1dn", "j2v6ys"] {
        let mut edit = Form::read(
            &page,
            &format!("form[action$='/resources/{rid}'] button:not([name])"),
        );
        edit.set("hash", &stale);
        edit.set("url", "https://typed.invalid/kept");
        edit.set("title", "typed title");
        let conflict = document(b.submit(&edit, 409).await).await;
        let open = conflict.select("li.resource details[open]");
        assert_eq!(open.length(), 1, "{rid}");
        assert!(
            open.select(&format!("form[data-unsaved][action$='/resources/{rid}']"))
                .exists()
        );
        assert!(open.select("[role=alert]").exists());
        assert_eq!(
            open.select("input[name=url]").attr("value").as_deref(),
            Some("https://typed.invalid/kept")
        );
        assert_eq!(
            open.select("input[name=title]").attr("value").as_deref(),
            Some("typed title")
        );
        assert_eq!(
            open.select("input[name=hash]").attr("value").as_deref(),
            Some(hash.to_string().as_str())
        );
        assert_eq!(state_of(&b), before, "{rid} edit");

        let mut delete = Form::read(
            &page,
            &format!("form[action$='/resources/{rid}/delete'] button"),
        );
        delete.set("hash", &stale);
        let conflict = document(b.submit(&delete, 409).await).await;
        let open = conflict.select("li.resource details[open]");
        assert_eq!(open.length(), 1, "{rid}");
        assert!(open.select("form[data-unsaved]").exists());
        assert!(open.select("[role=alert]").exists());
        assert_eq!(state_of(&b), before, "{rid} delete");
    }
    // A stale hash is refused before a resource that is not there.
    let mut gone = Form::read(&page, "form[action$='/resources/j2v6ys/delete'] button");
    gone.action = format!("{path}/resources/nosuch/delete");
    gone.set("hash", &stale);
    b.submit(&gone, 409).await;
    gone.set("hash", &hash.to_string());
    b.submit(&gone, 404).await;
    assert_eq!(state_of(&b), before);
}

#[tokio::test]
async fn resource_edit_refuses_a_bad_address_and_a_bad_title_and_keeps_the_typed_text() {
    let b = Browser::new("store-basic", false).await;
    let page = b.get(&format!("/items/{BASIC_TODO}")).await;
    let (_, hash) = ops::load_item(&b.store, &BASIC_TODO.parse().unwrap()).unwrap();
    let before = state_of(&b);
    let mut edit = Form::read(
        &page,
        "form[action$='/resources/r8c1dn'] button:not([name])",
    );
    let long = "t".repeat(limits::MAX_TITLE_CHARS + 1);
    for (field, bad) in [
        ("url", "not an address"),
        ("url", ""),
        ("title", "two\nlines"),
        ("title", long.as_str()),
    ] {
        let saved = edit.values[field].clone();
        edit.set(field, bad);
        let invalid = document(b.submit(&edit, 422).await).await;
        let open = invalid.select("li.resource details[open]");
        assert_eq!(open.length(), 1, "{field} {bad:?}");
        assert!(open.select("form[data-unsaved]").exists());
        assert!(open.select("[role=alert]").exists());
        assert_eq!(
            open.select(&format!("input[name={field}]"))
                .attr("value")
                .as_deref(),
            Some(bad),
            "{field} keeps the typed text"
        );
        assert_eq!(
            open.select("input[name=hash]").attr("value").as_deref(),
            Some(hash.to_string().as_str())
        );
        assert_eq!(state_of(&b), before, "{field} {bad:?}");
        edit.set(field, &saved);
    }
}

#[tokio::test]
async fn resource_edit_drops_the_archived_copy_only_for_a_new_address_and_delete_keeps_the_blob() {
    let b = Browser::new("store-basic", false).await;
    let path = format!("/items/{BASIC_TODO}");
    let blob = noted_core::DocPath::blob_meta(&ARCHIVE.parse().unwrap());
    assert!(b.store.read(&blob).unwrap().is_some());
    let page = b.get(&path).await;
    let mut edit = Form::read(
        &page,
        "form[action$='/resources/r8c1dn'] button:not([name])",
    );

    // The same address with a new title keeps the archived copy; a blank title removes it.
    edit.set("title", "renamed");
    let before = state_of(&b);
    let done = b.submit(&edit, 303).await;
    assert_eq!(
        done.headers()[header::LOCATION],
        format!("{path}#resource-r8c1dn").as_str()
    );
    let after = state_of(&b);
    assert_eq!(changed_paths(&before.0, &after.0), item_paths(BASIC_TODO));
    let r = resource_of(&b, BASIC_TODO, "r8c1dn");
    assert_eq!(r.title.as_deref(), Some("renamed"));
    assert_eq!(r.archive.map(|h| h.to_string()).as_deref(), Some(ARCHIVE));
    assert!(r.archived_at.is_some());

    // Saving what the page shows writes nothing.
    let page = b.get(&path).await;
    let same = Form::read(
        &page,
        "form[action$='/resources/r8c1dn'] button:not([name])",
    );
    let before = state_of(&b);
    b.submit(&same, 303).await;
    assert_eq!(state_of(&b), before);

    let mut blank = same.clone();
    blank.set("title", "  ");
    b.submit(&blank, 303).await;
    assert_eq!(resource_of(&b, BASIC_TODO, "r8c1dn").title, None);

    // A new address removes the archived copy but not the blob.
    let page = b.get(&path).await;
    let mut moved = Form::read(
        &page,
        "form[action$='/resources/r8c1dn'] button:not([name])",
    );
    moved.set("url", "https://example.org/moved");
    let before = state_of(&b);
    b.submit(&moved, 303).await;
    let r = resource_of(&b, BASIC_TODO, "r8c1dn");
    assert_eq!(r.url, "https://example.org/moved");
    assert!(r.archive.is_none() && r.archived_at.is_none());
    assert_eq!(
        changed_paths(&before.0, &state_of(&b).0),
        item_paths(BASIC_TODO)
    );
    assert!(b.store.read(&blob).unwrap().is_some());
    let page = b.get(&path).await;
    assert!(!page.select("#resource-r8c1dn a[href^='/blobs/']").exists());
    assert!(
        !page
            .select("#resource-r8c1dn form[action$='/resources/r8c1dn'] .resource-hint")
            .exists()
    );
}

#[tokio::test]
async fn resource_delete_removes_one_resource_and_leaves_the_blob() {
    let b = Browser::new("store-basic", false).await;
    let path = format!("/items/{BASIC_TODO}");
    let blob = noted_core::DocPath::blob_meta(&ARCHIVE.parse().unwrap());
    let page = b.get(&path).await;
    let delete = Form::read(&page, "form[action$='/resources/r8c1dn/delete'] button");
    let before = state_of(&b);
    let done = b.submit(&delete, 303).await;
    assert_eq!(
        done.headers()[header::LOCATION],
        format!("{path}#resources").as_str()
    );
    let (item, _) = ops::load_item(&b.store, &BASIC_TODO.parse().unwrap()).unwrap();
    assert_eq!(
        item.resources
            .iter()
            .map(|r| r.id.as_str())
            .collect::<Vec<_>>(),
        ["j2v6ys"]
    );
    assert_eq!(
        changed_paths(&before.0, &state_of(&b).0),
        item_paths(BASIC_TODO)
    );
    assert!(b.store.read(&blob).unwrap().is_some());
    // The same post again finds no such resource.
    b.submit(&delete, 409).await;
}

/// A file that is in the store and attached to `id` as the last resource.
fn attach_stored(
    b: &Browser,
    id: &str,
    name: &str,
    data: &[u8],
    title: Option<&str>,
) -> (String, noted_core::Hash) {
    use std::io::Write;
    let mut writer = b.store.blob_writer().unwrap();
    writer.write_all(data).unwrap();
    let head = &data[..data.len().min(limits::FILE_HEAD_BYTES)];
    let stored = ops::seal_file(&b.store, writer, name, head).unwrap();
    let item: ItemId = id.parse().unwrap();
    let (_, hash) = ops::load_item(&b.store, &item).unwrap();
    let (rid, _) = ops::attach_file(
        &b.store,
        &item,
        &stored,
        title.map(str::to_owned),
        noted_core::Expect::Hash(hash),
        "fixture",
    )
    .unwrap();
    (rid, stored.blob)
}

fn blob_files(hash: &noted_core::Hash) -> (std::path::PathBuf, std::path::PathBuf) {
    let meta = noted_core::DocPath::blob_meta(hash).to_string();
    let bytes = meta.trim_end_matches(".json").to_owned();
    (bytes.into(), meta.into())
}

fn file_card<'a>(page: &'a dom_query::Document, rid: &str) -> dom_query::Selection<'a> {
    let card = page.select(&format!("li.resource#resource-{rid}"));
    assert_eq!(card.length(), 1);
    card
}

fn action_labels(card: &dom_query::Selection<'_>) -> Vec<String> {
    card.select("[data-resource-actions]")
        .children()
        .iter()
        .map(|c| {
            if c.is("details") {
                c.select("summary").text().trim().to_owned()
            } else {
                c.text().trim().to_owned()
            }
        })
        .collect()
}

#[tokio::test]
async fn a_file_card_has_its_kind_type_size_and_the_buttons_of_a_file() {
    let b = Browser::new("store-basic", false).await;
    let pdf = b"%PDF-1.7\n1 0 obj\n<< >>\nendobj\n%%EOF\n".to_vec();
    let (pdf_rid, pdf_hash) = attach_stored(&b, BASIC_TODO, "Plan 2026.pdf", &pdf, None);
    let (doc_rid, doc_hash) = attach_stored(
        &b,
        BASIC_TODO,
        "minutes.docx",
        &[b"PK\x03\x04".as_slice(), &[0u8; 2400]].concat(),
        Some("Minutes of May"),
    );
    let item: ItemId = BASIC_TODO.parse().unwrap();
    let (_, hash) = ops::load_item(&b.store, &item).unwrap();
    let (repo_rid, _) = ops::add_repository(
        &b.store,
        &item,
        ops::NewRepository {
            input: noted_core::repository::RepoInput {
                address: "https://example.org/team/plan.git".into(),
                git_ref: None,
            },
            title: None,
            note: None,
        },
        noted_core::Expect::Hash(hash),
        "fixture",
    )
    .unwrap();
    let page = b.get(&format!("/items/{BASIC_TODO}")).await;

    // Three kinds, each counted by its own mark: a repository is neither a file nor a link.
    assert_eq!(page.select("li.resource[data-file]").length(), 2);
    assert_eq!(page.select("li.resource[data-repo]").length(), 1);
    assert_eq!(
        page.select(&format!("li.resource[data-repo=\"{repo_rid}\"]"))
            .length(),
        1
    );
    assert_eq!(
        page.select("li.resource:not([data-file]):not([data-repo])")
            .length(),
        2,
        "the two links of the item"
    );
    assert_eq!(
        page.select("li.resource:not([data-file]):not([data-repo]) .resource-kind")
            .iter()
            .map(|k| k.text().trim().to_owned())
            .collect::<Vec<_>>(),
        ["Link", "Link"]
    );
    assert_eq!(page.select("li.resource").length(), 5);
    assert_eq!(page.select("form[data-upload]").length(), 1);
    assert!(
        !page
            .select("li.resource:not([data-file]) [data-upload]")
            .exists()
    );

    let card = page.select(&format!("li.resource[data-file=\"{pdf_hash}\"]"));
    assert_eq!(card.length(), 1);
    assert_eq!(
        card.attr("id").as_deref(),
        Some(format!("resource-{pdf_rid}").as_str())
    );
    assert_eq!(card.select(".resource-kind").text().trim(), "File");
    assert_eq!(card.select(".resource-name").text().trim(), "Plan 2026.pdf");
    assert_eq!(
        card.select(".resource-meta").text().trim(),
        format!("PDF · {} bytes", pdf.len())
    );
    assert_eq!(
        action_labels(&card),
        ["Open", "Download", "Note", "Edit", "Delete"]
    );
    let open = card.select(&format!("a[href=\"/blobs/{pdf_hash}\"]:not([download])"));
    assert_eq!(open.text().trim(), "Open");
    assert_eq!(open.attr("target").as_deref(), Some("_blank"));
    assert!(open.attr("rel").unwrap().contains("noopener"));
    let download = card.select(&format!("a[href=\"/blobs/{pdf_hash}\"][download]"));
    assert_eq!(download.text().trim(), "Download");
    assert!(
        !card
            .select("a[href^=\"http\"], form[action$='/archive']")
            .exists()
    );
    assert!(
        card.select(&format!("a[href$='/resources/{pdf_rid}/note']"))
            .exists()
    );

    let edit = card.select(&format!("form[action$='/resources/{pdf_rid}']"));
    let names: Vec<String> = edit
        .select("input[name]")
        .iter()
        .map(|i| i.attr("name").unwrap().to_string())
        .filter(|name| !name.starts_with("revision-"))
        .collect();
    assert_eq!(
        names,
        ["csrf", "hash", "title"],
        "a file's Edit holds the title only"
    );
    assert!(!edit.select("input[name=url]").exists());
    assert_eq!(edit.select("a[data-cancel]").length(), 1);
    let delete = card.select(&format!("form[action$='/resources/{pdf_rid}/delete']"));
    assert!(
        delete
            .text()
            .contains("Remove this file? The file stays in the store.")
    );
    assert!(!delete.text().contains("Remove this link?"));
    assert!(card.select("details[data-pop]").length() == 2);

    let card = page.select(&format!("li.resource[data-file=\"{doc_hash}\"]"));
    assert_eq!(
        card.attr("id").as_deref(),
        Some(format!("resource-{doc_rid}").as_str())
    );
    assert_eq!(
        card.select(".resource-name").text().trim(),
        "Minutes of May"
    );
    assert_eq!(
        card.select(".resource-meta").text().trim(),
        "Document · 2.4 kB"
    );
}

#[tokio::test]
async fn a_file_card_promises_only_the_bytes_that_are_there() {
    let b = Browser::new("store-basic", false).await;
    let data = b"Plain words that are not here for long\n".to_vec();
    let (rid, hash) = attach_stored(&b, BASIC_TODO, "words.txt", &data, None);
    let (bytes, description) = blob_files(&hash);
    let dir = b.store.dir().to_path_buf();
    let path = format!("/items/{BASIC_TODO}");

    let page = b.get(&path).await;
    assert_eq!(
        action_labels(&file_card(&page, &rid)),
        ["Open", "Download", "Note", "Edit", "Delete"]
    );
    assert!(
        !file_card(&page, &rid)
            .select(".resource-meta")
            .text()
            .contains("not here yet")
    );

    std::fs::remove_file(dir.join(&bytes)).unwrap();
    let page = b.get(&path).await;
    let one = file_card(&page, &rid);
    assert_eq!(
        one.select(".resource-meta").text().trim(),
        format!("Text · {} bytes · not here yet", data.len())
    );
    assert_eq!(action_labels(&one), ["Note", "Edit", "Delete"]);
    assert!(!one.select("a[href^='/blobs/']").exists());
    assert_eq!(
        one.select("[data-file]").length() + usize::from(one.is("[data-file]")),
        1
    );

    std::fs::remove_file(dir.join(&description)).unwrap();
    let page = b.get(&path).await;
    let one = file_card(&page, &rid);
    assert_eq!(one.select(".resource-meta").text().trim(), "not here yet");
    assert_eq!(one.select(".resource-name").text().trim(), "words.txt");
    assert_eq!(action_labels(&one), ["Note", "Edit", "Delete"]);
    assert!(!one.select("a[href^='/blobs/']").exists());
}

#[tokio::test]
async fn a_file_card_escapes_the_title_and_the_name() {
    let b = Browser::new("store-basic", false).await;
    let (rid, _) = attach_stored(
        &b,
        BASIC_TODO,
        "<b>bold</b>\"><img src=x onerror=alert(1)>.txt",
        b"bytes\n",
        None,
    );
    let (titled, _) = attach_stored(
        &b,
        BASIC_TODO,
        "other.txt",
        b"other bytes\n",
        Some("<script>alert(2)</script>"),
    );
    let page = b.get(&format!("/items/{BASIC_TODO}")).await;
    let html = page.html().to_string();
    assert!(
        !html.contains("<img src=x") && !html.contains("<script>alert"),
        "{html}"
    );
    for id in [&rid, &titled] {
        let card = page.select(&format!("li.resource#resource-{id}"));
        assert!(
            !card
                .select(".resource-head b, .resource-head img, .resource-head script")
                .exists()
        );
        assert!(!card.select("[onerror]").exists());
    }
    assert!(
        page.select(&format!("#resource-{titled} .resource-name"))
            .text()
            .contains("<script>alert(2)</script>")
    );
}

#[tokio::test]
async fn a_file_is_renamed_and_removed_through_the_edit_and_delete_forms_and_its_blob_stays() {
    let b = Browser::new("store-basic", false).await;
    let data = b"%PDF-1.4\nfake pdf\n".to_vec();
    let (rid, hash) = attach_stored(&b, BASIC_TODO, "report.pdf", &data, None);
    let path = format!("/items/{BASIC_TODO}");
    let (bytes, description) = blob_files(&hash);
    let dir = b.store.dir().to_path_buf();

    let page = b.get(&path).await;
    let mut edit = Form::read(
        &page,
        &format!("form[action$='/resources/{rid}'] button:not([name])"),
    );
    assert!(!edit.values.contains_key("url"));
    edit.set("title", "Quarterly report");
    let before = state_of(&b);
    let done = b.submit(&edit, 303).await;
    assert_eq!(
        done.headers()[header::LOCATION],
        format!("{path}#resource-{rid}").as_str()
    );
    assert_eq!(
        changed_paths(&before.0, &state_of(&b).0),
        item_paths(BASIC_TODO)
    );
    let r = resource_of(&b, BASIC_TODO, &rid);
    assert_eq!(r.title.as_deref(), Some("Quarterly report"));
    assert_eq!(r.file, Some(hash));
    assert_eq!(r.url, "");

    // A file keeps a title: a blank one is refused, the typed text comes back and nothing is written.
    let page = b.get(&path).await;
    let mut blank = Form::read(
        &page,
        &format!("form[action$='/resources/{rid}'] button:not([name])"),
    );
    blank.set("title", "  ");
    let before = state_of(&b);
    let refused = document(b.submit(&blank, 422).await).await;
    assert_eq!(state_of(&b), before);
    let form = refused.select(&format!("form[action$='/resources/{rid}'][data-unsaved]"));
    assert_eq!(form.length(), 1);
    assert!(
        form.select("[role=alert]")
            .text()
            .contains("a file needs a title")
    );
    assert_eq!(
        form.select("input[name=title]").attr("value").as_deref(),
        Some("  ")
    );
    assert!(refused.select("details.pop[open]").exists());
    let page = b.get(&path).await;

    let delete = Form::read(
        &page,
        &format!("form[action$='/resources/{rid}/delete'] button"),
    );
    let before = state_of(&b);
    let done = b.submit(&delete, 303).await;
    assert_eq!(
        done.headers()[header::LOCATION],
        format!("{path}#resources").as_str()
    );
    assert_eq!(
        changed_paths(&before.0, &state_of(&b).0),
        item_paths(BASIC_TODO)
    );
    let (item, _) = ops::load_item(&b.store, &BASIC_TODO.parse().unwrap()).unwrap();
    assert!(item.resource(&rid).is_none());
    assert_eq!(std::fs::read(dir.join(bytes)).unwrap(), data);
    assert!(dir.join(description).exists());
    assert!(b.store.has_blob(&hash));
    b.submit(&delete, 409).await;
}

// M11 (WP-151): the address as the address bar shows it, through the Add link and Edit forms.
// The host and the token are made up.
fn pasted_address() -> String {
    let token = "FAKE".repeat(16);
    let mut url = format!(
        "https://example.org/science/workflows?region=xx-test-1&configoverride={{\"features\":{{\"url\":\"https://storage.example.org/p/{token}/o/demo.json\""
    );
    let mut n = 0;
    while url.len() < 900 {
        url.push_str(&format!(",\"flag-{n}\":false"));
        n += 1;
    }
    url.push_str("}}");
    url
}

fn encoded_address(raw: &str) -> String {
    raw.replace('{', "%7B")
        .replace('}', "%7D")
        .replace('"', "%22")
}

#[tokio::test]
async fn a_pasted_address_is_accepted_by_the_add_and_edit_forms_and_stored_encoded() {
    let b = Browser::new("store-basic", false).await;
    let path = format!("/items/{BASIC_TODO}");
    let raw = pasted_address();
    let stored = encoded_address(&raw);
    assert!(raw.len() >= 900 && !stored.contains(['{', '"', ' ']));

    // Add link: the address with its blanks and a wrapped line break.
    let mut add = Form::read(&b.get(&path).await, "form[action$='/resources'] button");
    add.set("url", &format!("  {}\n{}\n", &raw[..400], &raw[400..]));
    add.set("title", "pasted");
    add.values.remove("archive");
    let before = state_of(&b);
    let done = b.submit(&add, 303).await;
    assert!(
        done.headers()[header::LOCATION]
            .to_str()
            .unwrap()
            .starts_with(&path)
    );
    assert_eq!(
        changed_paths(&before.0, &state_of(&b).0),
        item_paths(BASIC_TODO)
    );
    let (item, _) = ops::load_item(&b.store, &BASIC_TODO.parse().unwrap()).unwrap();
    let added = item.resources.last().unwrap().clone();
    assert_eq!(added.url, stored);
    assert_eq!(added.title.as_deref(), Some("pasted"));

    // The page shows the stored address in the card's link and in the Edit field.
    let page = b.get(&path).await;
    let rid = &added.id;
    assert!(
        page.select(&format!("#resource-{rid} a[href='{stored}']"))
            .exists()
    );
    let mut edit = Form::read(
        &page,
        &format!("form[action$='/resources/{rid}'] button:not([name])"),
    );
    assert_eq!(edit.values["url"], stored);

    // Edit: the same address as the bar shows it is no change; nothing is written.
    edit.set("url", &raw);
    let before = state_of(&b);
    b.submit(&edit, 303).await;
    assert_eq!(state_of(&b), before);

    // Edit: another pasted address is stored encoded.
    edit.set("url", "https://example.org/a b?q={\"x\":1}");
    b.submit(&edit, 303).await;
    assert_eq!(
        resource_of(&b, BASIC_TODO, rid).url,
        "https://example.org/a%20b?q=%7B%22x%22:1%7D"
    );

    // Edit of the archived link: the same address keeps the copy; a different one drops it.
    let page = b.get(&path).await;
    let mut archived = Form::read(
        &page,
        "form[action$='/resources/r8c1dn'] button:not([name])",
    );
    let url = archived.values["url"].clone();
    archived.set("url", &format!(" {url}\n"));
    let before = state_of(&b);
    b.submit(&archived, 303).await;
    assert_eq!(state_of(&b), before);
    assert!(resource_of(&b, BASIC_TODO, "r8c1dn").archive.is_some());

    // An address that cannot be repaired is refused, nothing is written, the typed text comes back.
    let mut bad = Form::read(
        &b.get(&path).await,
        &format!("form[action$='/resources/{rid}'] button:not([name])"),
    );
    bad.set("url", "https://exa mple.org/a b");
    let before = state_of(&b);
    let refused = document(b.submit(&bad, 422).await).await;
    assert_eq!(state_of(&b), before);
    let form = refused.select(&format!("form[action$='/resources/{rid}'][data-unsaved]"));
    assert_eq!(
        form.select("input[name=url]").attr("value").as_deref(),
        Some("https://exa mple.org/a b")
    );
    let mut bad_add = Form::read(&b.get(&path).await, "form[action$='/resources'] button");
    bad_add.set("url", "https://exa mple.org/ b");
    bad_add.values.remove("archive");
    let refused = document(b.submit(&bad_add, 422).await).await;
    assert_eq!(
        Form::read(&refused, "form[action$='/resources'] button").values["url"],
        "https://exa mple.org/ b"
    );
    assert_eq!(state_of(&b), before);
}

// R151-2: "Archive now" on Add link asks the fetcher for the address that was stored, not for the
// text that was typed.
#[tokio::test]
async fn archive_now_on_add_link_fetches_the_stored_address() {
    use noted_archive::{ArchiveError, Fetch, FetchRequest, FetchResponse};
    use std::sync::{Arc, Mutex};
    #[derive(Default)]
    struct Recording(Mutex<Vec<String>>);
    impl Fetch for Recording {
        fn resolve(&self, _: &str) -> Result<Vec<std::net::IpAddr>, ArchiveError> {
            Ok(vec!["1.1.1.1".parse().unwrap()])
        }
        fn get(&self, r: &FetchRequest) -> Result<FetchResponse, ArchiveError> {
            self.0.lock().unwrap().push(r.url.to_string());
            Ok(FetchResponse {
                status: 200,
                location: None,
                content_type: Some("text/plain".into()),
                body: b"offline bytes".to_vec(),
            })
        }
    }
    let fetch = Arc::new(Recording::default());
    let b = Browser::configured("store-basic", true, |cfg| {
        AppState::new(&cfg).unwrap().with_fetcher(fetch.clone())
    })
    .await;
    let path = format!("/items/{BASIC_TODO}");
    for (typed, stored) in [
        ("https://example.org/50%", "https://example.org/50%25"),
        (
            "https://example.org/a\\b?q={x|y}",
            "https://example.org/a%5Cb?q=%7Bx%7Cy%7D",
        ),
    ] {
        let mut add = Form::read(&b.get(&path).await, "form[action$='/resources'] button");
        assert!(add.values.contains_key("archive"));
        add.set("url", typed);
        b.submit(&add, 303).await;
        let (item, _) = ops::load_item(&b.store, &BASIC_TODO.parse().unwrap()).unwrap();
        let added = item.resources.last().unwrap();
        assert_eq!(added.url, stored);
        assert!(added.archive.is_some(), "{typed}");
        assert_eq!(fetch.0.lock().unwrap().last().unwrap(), stored, "{typed}");
    }
}
