use noted_server as server;
pub mod dashboard_forms;
use axum::http::header;
use dashboard_forms::{Browser, Form, text};
use dom_query::Document;
use noted_core::{DocPath, Expect, Hash, ItemId, ops};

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
    let mut editor = Form::read(page.select("main"), "button[type=submit]");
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
    let initial = Form::read(page.select("main"), "button[type=submit]");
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
    let mut draft = initial.clone();
    draft.set("stage_description", 0, "Typed for the old row");
    let before = (b.store.list().unwrap(), b.store.head_seq());
    let stale = text(b.post(&draft, 409, false).await).await;
    assert_eq!(before, (b.store.list().unwrap(), b.store.head_seq()));
    assert!(stale.contains("Review") && stale.contains("Submitted workflow"));
    let comparison = Document::from(stale);
    assert!(
        comparison
            .select("form[data-unsaved] textarea[name=stage_description]")
            .text()
            .contains("Typed for the old row")
    );
    let observed = comparison.select("input[name=hash]").attr("value").unwrap();
    assert_eq!(observed.as_ref(), Hash::of(&bytes).to_string());
    assert!(!comparison.select("main").text().contains(observed.as_ref()));
    let mut invalid = Form::read(page.select("main"), "button[type=submit]");
    invalid.set("name", 0, "");
    assert!(
        text(b.post(&invalid, 422, false).await)
            .await
            .contains("must not be empty")
    );
    let page = b.get("/workflows/fresh").await;
    let mut new = Form::read(page.select("main"), "button[type=submit]");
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
