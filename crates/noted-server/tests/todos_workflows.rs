//! Browser-style round trips through the real session, form and routing layers.
use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, header},
    response::Response,
};
use dom_query::{Document, Selection};
use noted_core::{DocPath, Expect, Hash, ItemId, Store, limits, ops};
use noted_server::{AppState, ServeConfig, pages::todos::StageAnswer, router};
use std::{fs, path::Path};
use tower::ServiceExt;

fn copy_tree(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for entry in fs::read_dir(src).unwrap() {
        let e = entry.unwrap();
        let dest = dst.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_tree(&e.path(), &dest)
        } else {
            fs::copy(e.path(), dest).unwrap();
        }
    }
}
struct Browser {
    _dir: tempfile::TempDir,
    store: Store,
    app: Router,
    cookie: String,
}
async fn text(response: Response) -> String {
    String::from_utf8(
        to_bytes(response.into_body(), limits::MAX_FORM_BYTES as usize)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap()
}
impl Browser {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        copy_tree(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/store-basic"),
            dir.path(),
        );
        let store = Store::open(dir.path()).unwrap();
        let config = noted_server::ServerConfig {
            users: vec![noted_server::config::UserEntry {
                name: "fixture-editor".into(),
                password_hash: noted_server::auth::hash_password("fake-fixture-password").unwrap(),
            }],
            ..Default::default()
        };
        let app = router(
            AppState::new(&ServeConfig {
                store: store.clone(),
                bind: "127.0.0.1:0".into(),
                config,
                allow_hosts: vec![],
                open_browser: false,
            })
            .unwrap(),
        );
        let response = app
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
        assert_eq!(response.status(), 303);
        let cookie = response.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_string();
        Self {
            _dir: dir,
            store,
            app,
            cookie,
        }
    }
    async fn get(&self, url: &str) -> Document {
        let response = self
            .app
            .clone()
            .oneshot(
                Request::get(url)
                    .header("host", "localhost")
                    .header("cookie", &self.cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        Document::from(text(response).await)
    }
    async fn post(&self, form: &Form, status: u16, json: bool) -> Response {
        let body = url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs(&form.fields)
            .finish();
        let response = self
            .app
            .clone()
            .oneshot(
                Request::post(&form.action)
                    .header("host", "localhost")
                    .header("origin", "http://localhost")
                    .header("cookie", &self.cookie)
                    .header(
                        "accept",
                        if json {
                            "application/json"
                        } else {
                            "text/html"
                        },
                    )
                    .header("content-type", "application/x-www-form-urlencoded")
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), status, "{}", form.action);
        response
    }
    async fn chapter(&self) -> Document {
        self.get("/todos?view=all&q=chapter").await
    }
    async fn chapter_item(&self) -> Document {
        self.get("/items/01M9FFQXW3BXVFA0N05TY65W3N").await
    }
}
#[derive(Clone)]
struct Form {
    action: String,
    fields: Vec<(String, String)>,
}
impl Form {
    // Only successful controls, including the button the reader pressed.
    fn read(scope: Selection<'_>, button: &str) -> Self {
        let form = scope
            .select("form")
            .iter()
            .find(|f| f.select(button).exists())
            .expect("rendered form");
        let mut fields = vec![];
        for field in form
            .select("input[name], select[name], textarea[name]")
            .iter()
        {
            let name = field.attr("name").unwrap().to_string();
            let value = if field.is("select") {
                field
                    .select("option[selected]")
                    .attr("value")
                    .unwrap()
                    .to_string()
            } else if field.is("textarea") {
                field.text().to_string()
            } else {
                field.attr("value").unwrap_or_default().to_string()
            };
            fields.push((name, value));
        }
        let submitter = form.select(button);
        assert!(!submitter.is("[disabled]"));
        if let Some(key) = submitter.attr("name") {
            fields.push((
                key.to_string(),
                submitter.attr("value").unwrap().to_string(),
            ))
        }
        Self {
            action: form.attr("action").unwrap().to_string(),
            fields,
        }
    }
    fn set(&mut self, key: &str, n: usize, value: &str) {
        self.fields
            .iter_mut()
            .filter(|(k, _)| k == key)
            .nth(n)
            .expect("rendered input")
            .1 = value.into()
    }
}
#[tokio::test]
async fn filters_and_sort_orders() {
    let browser = Browser::new().await;
    let page = browser.get("/todos").await;
    let mut filter = Form::read(page.select("main"), "form[method=get] button");
    filter.set("view", 0, "all");
    filter.set("sort", 0, "tree");
    filter.set("workflow", 0, "simple");
    filter.set("q", 0, "PSU");
    filter.set("tag", 0, "");
    let query = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(&filter.fields)
        .finish();
    let filtered = browser.get(&format!("{}?{query}", filter.action)).await;
    assert_eq!(
        filtered.select("article h2 a").text().as_ref(),
        "Order a replacement PSU"
    );
    for (query, expected) in [
        ("view=active", "LM"),
        ("view=blocked", "H"),
        ("view=open", "LMHC"),
        ("view=done", "J"),
        ("view=cancelled", "P"),
        ("view=all", "LMHJPC"),
        ("tag=maintenance", "M"),
        ("workflow=new-user-account", "LH"),
        ("q=CHAPTER", "C"),
        ("view=bogus&sort=bogus", "LMHC"),
        ("sort=tree&view=all", "LHJMPC"),
        ("sort=updated&view=all", "LMHCPJ"),
        ("tag=&workflow=&q=&sort=due", "LMHC"),
    ] {
        let page = browser.get(&format!("/todos?{query}")).await;
        let items = page
            .select("article h2 a")
            .iter()
            .map(|a| {
                let title = a.text();
                [
                    ("Lovelace", 'L'),
                    ("Hopper", 'H'),
                    ("Johnson", 'J'),
                    ("Maintenance", 'M'),
                    ("PSU", 'P'),
                    ("chapter", 'C'),
                ]
                .into_iter()
                .find(|(s, _)| title.contains(s))
                .unwrap()
                .1
            })
            .collect::<String>();
        assert_eq!(items, expected, "{query}");
    }
}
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
async fn workflow_cards_show_ordered_stages_and_current_usage() {
    let b = Browser::new().await;
    let selector = "article.card:has(a[href='/workflows/new-user-account'])";
    let page = b.get("/workflows").await;
    let card = page.select(selector);
    assert_eq!(card.select("h2").text().as_ref(), "New user account");
    assert!(card.text().contains("Steps to set up a new cluster user"));
    let stages: Vec<_> = card
        .select("ol > li > span:first-child")
        .iter()
        .map(|stage| stage.text().to_string())
        .collect();
    assert_eq!(
        stages,
        [
            "Request Okta PAM OPA",
            "Provision Slurm account",
            "Set storage quota",
            "Send welcome mail"
        ]
    );
    assert_eq!(card.select(".badge").text().as_ref(), "3 todos");

    ops::create_item(
        &b.store,
        &noted_core::Index::build(&b.store).unwrap(),
        ops::NewItem {
            kind: noted_core::Kind::Todo,
            title: "New fixture todo".into(),
            workflow: Some("new-user-account".into()),
            ..Default::default()
        },
        "fixture",
    )
    .unwrap();
    assert_eq!(
        b.get("/workflows")
            .await
            .select(selector)
            .select(".badge")
            .text()
            .as_ref(),
        "4 todos"
    );
}

#[tokio::test]
async fn workflow_chooser_derives_the_slug_and_the_editor_saves_it() {
    let b = Browser::new().await;
    let list = b.get("/workflows").await;
    let chooser = list.select("main form[method=get]");
    assert_eq!(
        chooser
            .select("input:not([type=hidden])")
            .attr("name")
            .as_deref(),
        Some("name")
    );
    let mut start = Form::read(list.select("main"), "button");
    start.set("name", 0, "Audit & Review 2026!");
    let query = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(&start.fields)
        .finish();
    let page = b.get(&format!("{}?{query}", start.action)).await;
    assert_eq!(
        page.select("main form code").text().as_ref(),
        "audit-review-2026"
    );
    let mut editor = Form::read(page.select("main"), "button");
    assert_eq!(editor.action, "/workflows/audit-review-2026");
    editor.set("stage_name", 0, "Review");
    let response = b.post(&editor, 303, false).await;
    assert_eq!(response.headers()[header::LOCATION], editor.action.as_str());
    let (workflow, _) = ops::load_workflow(&b.store, "audit-review-2026")
        .unwrap()
        .unwrap();
    assert_eq!(workflow.name, "Audit & Review 2026!");
    assert_eq!(workflow.stages[0].name, "Review");
}

#[tokio::test]
async fn workflow_rows_stale_invalid_noop_and_template_isolation() {
    let b = Browser::new().await;
    let path = DocPath::workflow("simple").unwrap();
    let original = b.store.read(&path).unwrap().unwrap().0;
    let bytes = [
        b"# edited by hand\ndescription = \"\\nHelp text\"\n".as_slice(),
        &original,
    ]
    .concat();
    b.store
        .write(&path, &bytes, Expect::Any, "fixture")
        .unwrap();
    let template = "/workflows/simple";
    let page = b.get(template).await;
    let initial = Form::read(page.select("main"), "button");
    let mut invalid_version = initial.clone();
    invalid_version.set("hash", 0, "invalid");
    assert!(
        text(b.post(&invalid_version, 422, false).await)
            .await
            .contains("invalid workflow version")
    );
    b.post(&initial, 303, false).await;
    assert_eq!(b.store.read(&path).unwrap().unwrap().1, Hash::of(&bytes));
    let chapter = b.chapter().await;
    let id: ItemId = chapter
        .select("h2 a")
        .attr("href")
        .unwrap()
        .rsplit('/')
        .next()
        .unwrap()
        .parse()
        .unwrap();
    let old = ops::load_item(&b.store, &id).unwrap();
    let mut changed = initial.clone();
    changed.set("stage_name", 1, "Review");
    changed.set("stage_description", 1, "Check twice");
    b.post(&changed, 303, false).await;
    let page = b.get(template).await;
    assert!(page.select("input[value=Review]").exists());
    let workflow = ops::load_workflow(&b.store, "simple").unwrap().unwrap().0;
    assert_eq!(workflow.stages.len(), 2);
    assert_eq!(workflow.stages[0].name, "Done");
    assert_eq!(
        workflow.stages[1].description.as_deref(),
        Some("Check twice")
    );
    assert_eq!(ops::load_item(&b.store, &id).unwrap(), old);
    let stale = text(b.post(&initial, 409, false).await).await;
    assert!(stale.contains("Review") && stale.contains("Submitted workflow"));
    let comparison = Document::from(stale);
    assert!(
        comparison
            .select("main button")
            .text()
            .contains("Apply to current version")
    );
    let observed = comparison.select("input[name=hash]").attr("value").unwrap();
    assert!(!comparison.select("main").text().contains(observed.as_ref()));
    let mut invalid = Form::read(page.select("main"), "button");
    invalid.set("name", 0, "");
    assert!(
        text(b.post(&invalid, 422, false).await)
            .await
            .contains("must not be empty")
    );
    let page = b.get("/workflows/fresh").await;
    let mut new = Form::read(page.select("main"), "button");
    new.set("name", 0, "Fresh");
    new.set("stage_name", 0, "First");
    b.post(&new, 303, false).await;
    b.post(&new, 409, false).await;
    assert!(
        b.get("/workflows")
            .await
            .select("a[href='/workflows/fresh']")
            .exists()
    );
    b.store.delete(&path, Expect::Any, "fixture").unwrap();
    assert!(
        text(b.post(&changed, 409, false).await)
            .await
            .contains("workflow does not exist")
    );
}

#[tokio::test]
async fn board_columns_metadata_filters_and_options() {
    let browser = Browser::new().await;
    let page = browser.get("/board").await;
    let columns = page.select(".board-column");
    assert_eq!(columns.length(), 4);
    for (column, (label, titles)) in columns.iter().zip([
        ("Not started", vec!["chapter"]),
        ("In progress", vec!["Lovelace", "Maintenance"]),
        ("Blocked", vec!["Hopper"]),
        ("Done", vec!["Johnson"]),
    ]) {
        assert!(column.select("summary").text().contains(label));
        assert_eq!(
            column
                .select(".column-count")
                .text()
                .parse::<usize>()
                .unwrap(),
            titles.len()
        );
        let cards = column.select("article h2 a");
        assert_eq!(cards.length(), titles.len());
        for (card, title) in cards.iter().zip(titles) {
            assert!(card.text().contains(title));
        }
    }
    let lovelace = page.select("article[data-item='01M9SY6DNVZS8JAG15ZS5YMNRZ']");
    assert_eq!(lovelace.select("progress").length(), 1);
    assert!(!lovelace.select(".badge, .kind").exists());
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
    let path = "/board?q=chapter";
    for (old, new) in [("Not started", "In progress"), ("In progress", "Done")] {
        let page = b.get(path).await;
        let column = page.select("details:has(article)");
        assert!(column.select("summary").text().contains(old));
        let form = Form::read(column, "[data-advance-form] button");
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
                .select("details:has(article) summary")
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
