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
    let tree = b.get(&format!("/tree/{parent}")).await;
    assert_eq!(tree.select(".tree-browser a.tree-title").length(), 3);
    let mut cycle = Form::read(&original, "button[value=to]");
    assert!(!original.select(&format!("select[name=parent] option[value='{parent}'], select[name=parent] option[value='{kid}']")).exists());
    assert!(original.select("select[name=parent]").text().contains("— "));
    cycle.set("parent", parent);
    let rejected = document(b.submit(&cycle, 422).await).await;
    assert_eq!(
        Form::read(&rejected, "button[value=to]").values["parent"],
        parent
    );
    cycle.set("parent", kid);
    b.submit(&cycle, 422).await;
    let down = Form::read(&b.get(&child).await, ".item-actions button[value=down]");
    b.submit(&down, 303).await;
    let up = Form::read(&b.get(&child).await, ".item-actions button[value=up]");
    b.submit(&up, 303).await;
    let stale = Form::read(&b.get(&child).await, ".item-actions button[value=down]");
    let mut to = Form::read(&b.get(&other).await, "button[value=to]");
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
    let mut draft = Form::read(&item, "button[value=to]");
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
    let destination = conflict.select("select[name=parent] option[selected]");
    assert_eq!(
        conflict
            .select("main input[type=hidden][name=hash]")
            .attr("value")
            .as_deref(),
        Some(draft.values["hash"].as_str())
    );
    assert_eq!(destination.attr("value").unwrap().as_ref(), parent);
    assert!(destination.text().contains("Destination"));
    assert!(!conflict.select("main form").exists());
    assert_eq!(b.store.list().unwrap(), docs);
    assert_eq!(b.store.head_seq(), seq);
}

#[tokio::test]
async fn fixture_item_links_resources_and_progress() {
    let b = Browser::new("store-basic", false).await;
    let tree = b.get("/tree").await;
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
        ("/tree".into(), None),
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
        if url == "/tree" {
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
    let tree = b.get("/tree").await;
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

#[tokio::test]
async fn zz_dump() {
    let b = Browser::new("store-v12", false).await;
    for (n, p) in [
        ("todo", "/items/01M8RQKSEG0000000000000002"),
        ("note", "/items/01M8RQKRF80000000000000001"),
    ] {
        let item = b.get(p).await;
        std::fs::write(format!("/private/var/folders/_1/4wfvp9l93ln8l9rfqbv8qm_w0000gp/T/opencode/wp135/dump-{n}.html"), item.html().to_string()).unwrap();
    }
}
