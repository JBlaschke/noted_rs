use noted_server as server;
pub mod dashboard_forms;
use axum::{
    body::Body,
    http::{Request, header},
    response::Response,
};
use dashboard_forms::{Browser, Form, text};
use dom_query::Document;
use noted_core::{DocPath, Expect, Hash, ItemId, ops};
use tower::ServiceExt;

#[tokio::test]
async fn workflow_cards_show_ordered_stages_and_current_usage() {
    let b = Browser::new().await;
    let row = "tr:has(a[href='/workflows/new-user-account'])";
    let page = b.get("/workflows").await;
    assert_eq!(
        page.select("table thead th")
            .iter()
            .map(|th| th.text().trim().to_owned())
            .collect::<Vec<_>>(),
        ["Name", "Slug", "Stages", "Used by", "Edit"]
    );
    let line = page.select(row);
    assert_eq!(line.select("th a").text().as_ref(), "New user account");
    assert!(line.text().contains("Steps to set up a new cluster user"));
    assert_eq!(line.select("td code").text().as_ref(), "new-user-account");
    let stages: Vec<_> = line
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
    assert_eq!(
        line.select("td:nth-child(4)").text().as_ref(),
        "Used by 3 todos"
    );
    assert!(
        line.select("a.btn[href='/workflows/new-user-account']")
            .text()
            .contains("Edit")
    );
    assert!(
        page.select("details[data-pop] summary")
            .text()
            .contains("New workflow")
    );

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
            .select(row)
            .select("td:nth-child(4)")
            .text()
            .as_ref(),
        "Used by 4 todos"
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
    let mut editor = draft_form(&page);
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
async fn workflow_chooser_keeps_slug_only_links_and_typed_name_and_slug() {
    use axum::{body::Body, http::Request};
    use tower::ServiceExt;

    let b = Browser::new().await;
    let get = |path| {
        b.app.clone().oneshot(
            Request::get(path)
                .header("host", "localhost")
                .header("cookie", &b.cookie)
                .body(Body::empty())
                .unwrap(),
        )
    };
    let before = store_snapshot(&b);
    for slug in ["simple", "field-checklist"] {
        let legacy = get(format!("/workflows?slug={slug}")).await.unwrap();
        assert_eq!(legacy.status(), 303);
        assert_eq!(
            legacy.headers()[header::LOCATION],
            format!("/workflows/{slug}")
        );
    }
    assert_eq!(
        get("/workflows?slug=INVALID".into())
            .await
            .unwrap()
            .status(),
        400
    );
    assert_eq!(
        get("/workflows/INVALID".into()).await.unwrap().status(),
        400
    );
    assert_eq!(store_snapshot(&b), before);
    let taken = get("/workflows?slug=simple&name=My+workflow".into())
        .await
        .unwrap();
    assert_eq!(taken.status(), 422);
    let page = Document::from(text(taken).await);
    let draft = page.select("form[data-unsaved]");
    assert_eq!(
        draft.select("input[name=name]").attr("value").as_deref(),
        Some("My workflow")
    );
    assert_eq!(
        draft.select("input[name=slug]").attr("value").as_deref(),
        Some("simple")
    );
}

#[tokio::test]
async fn absent_slug_forms_create_once_and_keep_the_other_draft_on_retry() {
    let b = Browser::new().await;
    let url = "/workflows/field-checklist";
    let before = store_snapshot(&b);
    let page = b.get(url).await;
    assert_eq!(page.select("main h1").text().as_ref(), "New workflow");
    assert!(
        page.select("form[data-draft] input[name='revision-']")
            .exists()
    );
    let mut first = draft_form(&page);
    let mut second = draft_form(&b.get(url).await);
    assert_eq!(store_snapshot(&b), before);
    for form in [&first, &second] {
        assert_eq!(form.action, url);
        assert_eq!(field_values(form, "hash"), [""]);
    }
    first.set("name", 0, "First checklist");
    first.set("stage_name", 0, "Inspect");
    second.set("name", 0, "Second checklist");
    second.set("stage_name", 0, "Record");
    second.set("stage_description", 0, "Keep this draft");
    assert_eq!(
        b.post(&first, 303, false).await.headers()[header::LOCATION],
        url
    );
    let (workflow, hash) = installed(&b, "field-checklist");
    assert!(
        b.get(url)
            .await
            .select(&format!("form[data-draft] input[name='revision-{hash}']"))
            .exists()
    );
    assert_eq!(workflow.name, "First checklist");
    assert_eq!(workflow.stages[0].name, "Inspect");
    assert!(workflow.stages[0].id.is_none());
    assert_eq!(ops::load_config(&b.store).unwrap().0.schema, 1);
    let created = store_snapshot(&b);
    let mut expected = before.0;
    expected.push((DocPath::workflow("field-checklist").unwrap(), hash));
    expected.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(created.0, expected);
    assert_eq!(created.2, before.2 + 1);
    for _ in 0..2 {
        let page = Document::from(text(b.post(&second, 409, false).await).await);
        assert!(page.select("form[data-unsaved]").exists());
        let retry = draft_form(&page);
        assert_eq!(retry.action, url);
        assert_eq!(retry.fields, second.fields);
        assert_eq!(store_snapshot(&b), created);
        second = retry;
    }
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
    let initial = draft_form(&page);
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
    let mut invalid = draft_form(&page);
    invalid.set("name", 0, "");
    assert!(
        text(b.post(&invalid, 422, false).await)
            .await
            .contains("must not be empty")
    );
    let page = b.get("/workflows?name=Fresh").await;
    let mut new = draft_form(&page);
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

fn installed(b: &Browser, slug: &str) -> (noted_core::Workflow, Hash) {
    ops::load_workflow(&b.store, slug).unwrap().unwrap()
}
// `Form::read` takes every input; a browser sends only the ticked boxes.
fn draft_form(page: &Document) -> Form {
    let mut form = Form::read(page.select("main"), "button[type=submit]");
    let ticked: Vec<String> = page
        .select("form[data-draft] input[type=checkbox][name=need][checked]")
        .iter()
        .map(|need| need.attr("value").unwrap().to_string())
        .collect();
    form.fields
        .retain(|(name, value)| name != "need" || ticked.contains(value));
    form
}
fn field_values<'a>(form: &'a Form, name: &str) -> Vec<&'a str> {
    form.fields
        .iter()
        .filter(|(key, _)| key == name)
        .map(|(_, value)| value.as_str())
        .collect()
}

fn store_snapshot(b: &Browser) -> (Vec<(DocPath, Hash)>, Vec<u8>, u64) {
    (
        b.store.list().unwrap(),
        std::fs::read(b.store.state_dir().join("changes.jsonl")).unwrap(),
        b.store.head_seq(),
    )
}

#[tokio::test]
async fn malformed_id_vectors_never_become_new_rows_on_retry() {
    let b = Browser::new().await;
    let slug = "onboarding";
    let workflow = noted_core::Workflow::parse(include_bytes!(
        "../../../tests/fixtures/store-v12/workflows/onboarding.toml"
    ))
    .unwrap();
    ops::save_workflow(&b.store, slug, &workflow, Expect::Absent, "fixture").unwrap();
    let native = draft_form(&b.get("/workflows/onboarding").await);
    let before = store_snapshot(&b);
    for ids in [
        vec![],
        vec!["okta", "slurm"],
        vec!["okta", "slurm", "mail", "", ""],
        vec!["okta", "", "mail", ""],
    ] {
        let mut form = native.clone();
        form.fields.retain(|(k, _)| k != "stage_id");
        form.fields
            .extend(ids.iter().map(|id| ("stage_id".into(), (*id).into())));
        if !ids.is_empty() {
            form.set("stage_description", 1, "held draft");
        }
        for _ in 0..2 {
            let page = Document::from(text(b.post(&form, 422, false).await).await);
            assert!(page.select("form[data-unsaved]").exists());
            let again = draft_form(&page);
            for key in ["hash", "stage_id", "stage_description", "stage_name"] {
                assert_eq!(field_values(&again, key), field_values(&form, key));
            }
            assert_eq!(store_snapshot(&b), before);
            form = again;
        }
        form.set("hash", 0, &Hash::of(b"stale version").to_string());
        b.post(&form, 409, false).await;
        assert_eq!(store_snapshot(&b), before);
    }
}

#[tokio::test]
async fn mixed_id_save_preserves_existing_rows_and_assigns_an_id_only_to_the_added_row() {
    let b = Browser::new().await;
    let mut workflow = noted_core::Workflow::parse(include_bytes!(
        "../../../tests/fixtures/store-v12/workflows/onboarding.toml"
    ))
    .unwrap();
    workflow.stages[2].id = None;
    ops::save_workflow(&b.store, "mixed", &workflow, Expect::Absent, "fixture").unwrap();
    let path = DocPath::workflow("mixed").unwrap();
    let bytes = [b"# hand-written comment\n".as_slice(), &workflow.to_bytes()].concat();
    b.store
        .write(&path, &bytes, Expect::Any, "fixture")
        .unwrap();
    let mut form = draft_form(&b.get("/workflows/mixed").await);
    assert_eq!(field_values(&form, "stage_id"), ["okta", "slurm", "", ""]);
    let before = store_snapshot(&b);
    b.post(&form, 303, false).await;
    assert_eq!(store_snapshot(&b), before);
    assert_eq!(b.store.read(&path).unwrap().unwrap().0, bytes);
    form.set("stage_name", 3, "New row");
    b.post(&form, 303, false).await;
    let saved = installed(&b, "mixed").0;
    assert_eq!(saved.stages[..3], workflow.stages);
    assert!(saved.stages[3].id.is_some());
    assert!(saved.stages[3].needs.is_empty());
    let changes = b
        .store
        .changes_since(before.2, noted_core::limits::MAX_CHANGE_PAGE)
        .unwrap()
        .changes;
    assert_eq!(changes.iter().map(|c| &c.path).collect::<Vec<_>>(), [&path]);
}

#[tokio::test]
async fn deleted_template_keeps_the_observed_stage_action_on_each_refusal() {
    let b = Browser::new().await;
    let slug = "new-user-account";
    let page = b.get(&format!("/workflows/{slug}")).await;
    b.store
        .delete(&DocPath::workflow(slug).unwrap(), Expect::Any, "fixture")
        .unwrap();
    let before = store_snapshot(&b);
    for action in ["needs", "up", "down"] {
        let mut draft = stage_form(&page, 1, action, &[0, 2]);
        for _ in 0..2 {
            let denied = Document::from(text(b.post(&draft, 409, false).await).await);
            assert!(denied.select("form[data-unsaved]").exists());
            assert!(!denied.select(".workflow-editor").exists());
            let retry = Form::read(denied.select("main"), "button[name=action]");
            assert_eq!(retry.action, draft.action);
            for key in ["action", "hash", "stage", "need"] {
                assert_eq!(field_values(&retry, key), field_values(&draft, key));
            }
            assert_eq!(store_snapshot(&b), before);
            draft = retry;
        }
    }
}

#[tokio::test]
async fn all_descriptions_share_one_escape_mode_and_unchanged_line_endings_survive() {
    let b = Browser::new().await;
    let (mut workflow, hash) = installed(&b, "simple");
    workflow.description = Some("Summary \\0".into());
    workflow.stages[0].description = Some("first\0\r\nsecond\rthird".into());
    workflow.stages.push(noted_core::StageDef {
        id: None,
        name: "Review".into(),
        needs: vec![],
        description: Some(r"literal \0".into()),
    });
    ops::save_workflow(&b.store, "simple", &workflow, Expect::Hash(hash), "fixture").unwrap();
    let url = "/workflows/simple";
    let page = b.get(url).await;
    assert_eq!(
        page.select("form[data-draft] textarea[data-editor][rows='8']")
            .length(),
        3
    );
    // Each stage description has the live preview; the workflow's own description is plain.
    assert_eq!(
        page.select("form[data-draft] textarea[data-editor][data-preview=\"/preview\"]")
            .length(),
        3
    );
    assert_eq!(
        page.select("form[data-draft] [data-editor-preview]")
            .length(),
        3
    );
    assert!(
        page.select("textarea[name=description][data-editor]")
            .is_empty()
    );
    assert!(page.select("form[data-draft] a[data-cancel]").exists());
    let mut form = draft_form(&page);
    assert_eq!(field_values(&form, "escaped_text"), ["true"]);
    assert_eq!(field_values(&form, "description"), [r"Summary \\0"]);
    assert_eq!(field_values(&form, "stage_description")[1], r"literal \\0");
    form.set("stage_description", 0, "first\\0\r\nsecond\r\nthird");
    form.set("stage_description", 1, "changed \\\\0\r\nnext");
    b.post(&form, 303, false).await;
    let (updated, _) = installed(&b, "simple");
    assert_eq!(
        updated.stages[0].description,
        workflow.stages[0].description
    );
    assert_eq!(updated.description, workflow.description);
    assert_eq!(
        updated.stages[1].description.as_deref(),
        Some("changed \\0\nnext")
    );
    let mut bad = draft_form(&b.get(url).await);
    bad.set("description", 0, r"summary \0");
    bad.set("stage_description", 0, r"typed \0");
    bad.set("stage_description", 1, r"invalid \q");
    let before = (b.store.list().unwrap(), b.store.head_seq());
    let page = Document::from(text(b.post(&bad, 422, false).await).await);
    assert_eq!(before, (b.store.list().unwrap(), b.store.head_seq()));
    assert!(page.select("form[data-unsaved]").exists());
    let draft = draft_form(&page);
    for key in ["hash", "description", "escaped_text"] {
        assert_eq!(field_values(&draft, key), field_values(&bad, key));
    }
    assert_eq!(
        &field_values(&draft, "stage_description")[..2],
        [r"typed \0", r"invalid \q"]
    );
    let mut legacy = bad;
    legacy
        .fields
        .retain(|(k, _)| k != "escaped_text" && k != "stage_id");
    legacy.set("description", 0, r"summary \0");
    legacy.set("stage_description", 0, r"literal \0");
    legacy.set("stage_description", 1, r"literal \q");
    b.post(&legacy, 303, false).await;
    let (saved, _) = installed(&b, "simple");
    assert_eq!(saved.description.as_deref(), Some(r"summary \0"));
    assert_eq!(saved.stages[0].description.as_deref(), Some(r"literal \0"));
    assert_eq!(saved.stages[1].description.as_deref(), Some(r"literal \q"));
    assert!(!b.get(url).await.select("input[name=escaped_text]").exists());
}

// The buttons are in the row's card, but their native HTML form owner is the stage-action form.
// The page has no "needs" button any more; that action is still read by the route.
fn stage_form(page: &Document, row: usize, action: &str, needs: &[usize]) -> Form {
    let owner = format!("stage-actions-{row}");
    let form = page.select(&format!("form#{owner}"));
    if action != "needs" {
        let button = page.select(&format!(
            "button[form={owner}][value={action}]:not([disabled])"
        ));
        assert!(button.exists());
    }
    let mut fields: Vec<_> = form
        .select("input, select")
        .iter()
        .map(|f| {
            (
                f.attr("name").unwrap().to_string(),
                if f.is("select") {
                    f.select("option[selected]").attr("value")
                } else {
                    f.attr("value")
                }
                .unwrap()
                .to_string(),
            )
        })
        .collect();
    fields.push(("action".into(), action.into()));
    fields.extend(needs.iter().map(|need| ("need".into(), need.to_string())));
    Form {
        action: form.attr("action").unwrap().to_string(),
        fields,
    }
}

#[tokio::test]
async fn workflow_graph_actions_and_template_rows_keep_ids_needs_and_observed_versions() {
    let b = Browser::new().await;
    let slug = "new-user-account";
    let path = format!("/workflows/{slug}");
    let before_items = b.store.list().unwrap();
    let needs = stage_form(&b.get(&path).await, 1, "needs", &[0]);
    assert_eq!(
        field_values(&needs, "hash"),
        [installed(&b, slug).1.to_string()]
    );
    assert_eq!(
        b.post(&needs, 303, false).await.headers()[header::LOCATION],
        format!("{path}#stage-1")
    );
    let (w, _) = installed(&b, slug);
    let ids: Vec<_> = w.stages.iter().map(|s| s.id.clone().unwrap()).collect();
    assert_eq!(w.stages[1].needs, [ids[0].clone()]);
    assert!(
        b.get("/workflows")
            .await
            .select(".workflow-list")
            .text()
            .contains("← Request Okta PAM OPA")
    );
    let page = b.get(&path).await;
    let snapshot = || (b.store.list().unwrap(), b.store.head_seq());
    let before = snapshot();
    let cycle = stage_form(&page, 0, "needs", &[1]);
    let bad = Document::from(text(b.post(&cycle, 422, false).await).await);
    assert!(bad.select("main [role=alert]").text().contains("cycle"));
    assert!(
        bad.select("form[data-unsaved] input[name=need][value='1']")
            .exists()
    );
    assert_eq!(snapshot(), before);
    let up = stage_form(&page, 1, "up", &[]);
    assert_eq!(
        b.post(&up, 303, false).await.headers()[header::LOCATION],
        format!("{path}#stage-0")
    );
    assert_eq!(installed(&b, slug).0.stages[0].id.as_ref(), Some(&ids[1]));
    let before = snapshot();
    // Back can restore the old external checkboxes. With their version no longer an option,
    // the native select falls back to its first option and Save needs must refuse the rows.
    let fresh = b.get(&path).await;
    let options = fresh.select("#stage-actions-1 select[form=stage-actions-1][name=hash] option");
    assert!(
        !options
            .iter()
            .any(|o| o.attr("value").as_deref() == Some(field_values(&needs, "hash")[0]))
    );
    let mut restored = needs.clone();
    restored.set("hash", 0, &options.first().attr("value").unwrap());
    let refused = Document::from(text(b.post(&restored, 422, false).await).await);
    assert!(
        refused
            .select("form[data-unsaved] input[name=need][value='0']")
            .exists()
    );
    assert_eq!(snapshot(), before);
    for held in [up, needs, stage_form(&page, 0, "down", &[])] {
        let stale = Document::from(text(b.post(&held, 409, false).await).await);
        let version = field_values(&held, "hash")[0];
        assert!(
            stale
                .select(&format!(
                    "form[data-unsaved] input[name='revision-{version}']"
                ))
                .exists()
        );
        assert_eq!(
            stale
                .select("form[data-unsaved] input[name=hash]")
                .attr("value")
                .as_deref(),
            Some(version)
        );
        assert_eq!(snapshot(), before);
    }
    let down = stage_form(&b.get(&path).await, 0, "down", &[]);
    b.post(&down, 303, false).await;
    assert_eq!(installed(&b, slug).0, w);
    let mut add = draft_form(&b.get(&path).await);
    assert_eq!(&field_values(&add, "stage_id")[..ids.len()], ids);
    // A reordered whole-form submission addresses stages by id, just like a row action.
    for key in ["stage_id", "stage_key", "stage_name", "stage_description"] {
        let first = field_values(&add, key)[0].to_owned();
        let second = field_values(&add, key)[1].to_owned();
        add.set(key, 0, &second);
        add.set(key, 1, &first);
    }
    add.set("stage_name", ids.len(), "New step");
    add.set("stage_name", 0, "Renamed");
    b.post(&add, 303, false).await;
    let (added, _) = installed(&b, slug);
    assert_eq!(added.stages[0].id, Some(ids[1].clone()));
    assert_eq!(added.stages[0].needs, [ids[0].clone()]);
    let new_id = added.stages.last().unwrap().id.as_ref().unwrap();
    assert!(!ids.contains(new_id));
    let mut remove = draft_form(&b.get(&path).await);
    remove.set("stage_name", 1, "");
    b.post(&remove, 303, false).await;
    let (removed, _) = installed(&b, slug);
    assert!(
        removed
            .stages
            .iter()
            .all(|s| s.id.as_ref() != Some(&ids[0]) && !s.needs.contains(&ids[0]))
    );
    let items = |docs: Vec<(DocPath, Hash)>| {
        docs.into_iter()
            .filter(|(p, _)| p.as_str().starts_with("items/"))
            .collect::<Vec<_>>()
    };
    assert_eq!(items(b.store.list().unwrap()), items(before_items));
}

#[tokio::test]
async fn needs_over_the_limit_and_out_of_range_moves_keep_the_submission() {
    let b = Browser::new().await;
    let (mut workflow, hash) = installed(&b, "simple");
    let targets: Vec<_> = (1..=noted_core::limits::MAX_STAGE_NEEDS + 1).collect();
    for i in &targets {
        workflow.stages.push(noted_core::StageDef {
            name: format!("Step {i}"),
            id: None,
            description: None,
            needs: vec![],
        });
    }
    ops::save_workflow(&b.store, "simple", &workflow, Expect::Hash(hash), "fixture").unwrap();
    let page = b.get("/workflows/simple").await;
    let mut form = stage_form(&page, 0, "needs", &targets);
    let before = (b.store.list().unwrap(), b.store.head_seq());
    for action in ["needs", "up", "down"] {
        form.set("action", 0, action);
        if action == "down" {
            form.set("stage", 0, &targets.len().to_string());
        }
        let page = Document::from(text(b.post(&form, 422, false).await).await);
        let draft = page.select("form[data-unsaved]");
        assert_eq!(
            draft.select("input[name=hash]").attr("value").as_deref(),
            Some(field_values(&form, "hash")[0])
        );
        assert_eq!(draft.select("input[name=need]").length(), targets.len());
        assert_eq!((b.store.list().unwrap(), b.store.head_seq()), before);
    }
}

const ONBOARDING: &[u8] =
    include_bytes!("../../../tests/fixtures/store-v12/workflows/onboarding.toml");

fn save_onboarding(b: &Browser, slug: &str) -> (noted_core::Workflow, Hash) {
    let workflow = noted_core::Workflow::parse(ONBOARDING).unwrap();
    ops::save_workflow(&b.store, slug, &workflow, Expect::Absent, "fixture").unwrap();
    installed(b, slug)
}

fn with_needs(form: &Form, needs: &[&str]) -> Form {
    let mut form = form.clone();
    form.fields.retain(|(name, _)| name != "need");
    form.fields.extend(
        needs
            .iter()
            .map(|need| ("need".to_owned(), (*need).to_owned())),
    );
    form
}

fn swap_rows(form: &mut Form, a: usize, b: usize) {
    for key in ["stage_id", "stage_key", "stage_name", "stage_description"] {
        let (first, second) = (
            field_values(form, key)[a].to_owned(),
            field_values(form, key)[b].to_owned(),
        );
        form.set(key, a, &second);
        form.set(key, b, &first);
    }
}

fn ticked(page: &Document) -> Vec<String> {
    let mut needs: Vec<String> = page
        .select("form[data-draft] input[type=checkbox][name=need][checked]")
        .iter()
        .map(|need| need.attr("value").unwrap().to_string())
        .collect();
    needs.sort();
    needs
}

fn sorted(needs: &[&str]) -> Vec<String> {
    let mut needs: Vec<String> = needs.iter().map(|need| (*need).to_owned()).collect();
    needs.sort();
    needs
}

#[tokio::test]
async fn one_form_saves_name_order_and_needs_in_one_write_and_a_second_save_is_stale() {
    let b = Browser::new().await;
    let path = DocPath::workflow("onboarding").unwrap();
    let (_, shown) = save_onboarding(&b, "onboarding");
    let page = b.get("/workflows/onboarding").await;
    assert_eq!(
        ticked(&page),
        sorted(&["slurm:okta", "mail:okta", "mail:slurm"])
    );
    let mut first = draft_form(&page);
    assert_eq!(field_values(&first, "hash"), [shown.to_string()]);
    assert_eq!(field_values(&first, "needs_present"), ["1"]);
    first.set("name", 0, "Onboarding, second edition");
    swap_rows(&mut first, 0, 1);
    let first = with_needs(&first, &["okta:slurm", "mail:okta"]);
    let before = store_snapshot(&b);
    let response = b.post(&first, 303, false).await;
    assert_eq!(
        response.headers()[header::LOCATION],
        "/workflows/onboarding"
    );
    let changes = b
        .store
        .changes_since(before.2, noted_core::limits::MAX_CHANGE_PAGE)
        .unwrap()
        .changes;
    assert_eq!(changes.iter().map(|c| &c.path).collect::<Vec<_>>(), [&path]);
    let (saved, saved_hash) = installed(&b, "onboarding");
    assert_ne!(saved_hash, shown);
    assert_eq!(saved.name, "Onboarding, second edition");
    let names: Vec<_> = saved.stages.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "Provision Slurm account",
            "Request Okta PAM OPA",
            "Send welcome mail"
        ]
    );
    let ids: Vec<_> = saved
        .stages
        .iter()
        .map(|s| s.id.as_deref().unwrap())
        .collect();
    assert_eq!(ids, ["slurm", "okta", "mail"]);
    assert!(saved.stages[0].needs.is_empty());
    assert_eq!(saved.stages[1].needs, ["slurm"]);
    assert_eq!(saved.stages[2].needs, ["okta"]);

    // The first form's hash is stale now: nothing is written and the typed draft comes back.
    let after = store_snapshot(&b);
    let stale = Document::from(text(b.post(&first, 409, false).await).await);
    assert_eq!(store_snapshot(&b), after);
    assert!(
        stale
            .select("form.workflow-editor[data-unsaved][data-draft]")
            .exists()
    );
    assert_eq!(
        stale.select("main [role=alert]").text().as_ref(),
        "This workflow changed since the page was loaded"
    );
    let again = draft_form(&stale);
    for key in [
        "hash",
        "name",
        "stage_id",
        "stage_key",
        "stage_name",
        "need",
    ] {
        assert_eq!(
            field_values(&again, key),
            field_values(&first, key),
            "{key}"
        );
    }
    assert_eq!(ticked(&stale), sorted(&["okta:slurm", "mail:okta"]));
    assert_eq!(
        stale.select("input[name=hash]").attr("value").as_deref(),
        Some(shown.to_string().as_str())
    );
    assert!(
        !stale
            .select("main")
            .text()
            .contains(&saved_hash.to_string())
    );
    assert!(stale.select("[data-dag]").exists());
}

#[tokio::test]
async fn a_cycle_is_422_naming_the_stages_with_the_typed_graph_and_nothing_written() {
    let b = Browser::new().await;
    save_onboarding(&b, "onboarding");
    let form = with_needs(
        &draft_form(&b.get("/workflows/onboarding").await),
        &["okta:slurm", "slurm:mail", "mail:okta"],
    );
    let before = store_snapshot(&b);
    let refused = Document::from(text(b.post(&form, 422, false).await).await);
    assert_eq!(store_snapshot(&b), before);
    let alert = refused.select("main [role=alert]").text().to_string();
    assert!(alert.starts_with("stage cycle: "), "{alert}");
    for name in [
        "Request Okta PAM OPA",
        "Provision Slurm account",
        "Send welcome mail",
    ] {
        assert!(alert.contains(name), "{alert}");
    }
    assert!(
        refused
            .select("form.workflow-editor[data-unsaved]")
            .exists()
    );
    assert_eq!(
        ticked(&refused),
        sorted(&["okta:slurm", "slurm:mail", "mail:okta"])
    );
    // The edges that run against the layers of the cycle are not drawn (as in v1.2); the
    // notes name them, one line each.
    assert_eq!(refused.select("[data-dag-edge]").length(), 1);
    assert_eq!(refused.select("p.workflow-cycle").length(), 2);
    assert!(refused.select("p[role=status]").text().contains("Cycle:"));
    assert_eq!(
        field_values(&draft_form(&refused), "hash"),
        field_values(&form, "hash")
    );
}

// A refused form shows the typed draft, whose rows are not the stored ones and whose `hash` is
// not the current one: a row button that posted on its own would act on another stage and drop
// the typed text. So the page draws no row forms (DESIGN §10.2 says so), and the way back to a
// page that has them is its "Reload workflow" link.
#[tokio::test]
async fn a_refused_page_draws_no_row_forms_and_its_reload_link_brings_them_back() {
    let b = Browser::new().await;
    save_onboarding(&b, "onboarding");
    let fresh = b.get("/workflows/onboarding").await;
    let forms = |page: &Document| page.select("form[id^='stage-actions-']").length();
    let owned = |page: &Document| page.select("button[name=action][form]").length();
    assert_eq!((forms(&fresh), owned(&fresh)), (3, 9));

    let typed = draft_form(&fresh);
    let cycle = with_needs(&typed, &["okta:slurm", "slurm:mail", "mail:okta"]);
    let invalid = Document::from(text(b.post(&cycle, 422, false).await).await);
    // A save that goes through makes the hash of `typed` stale.
    let mut first = typed.clone();
    first.set("name", 0, "Saved first");
    b.post(&first, 303, false).await;
    let stale = Document::from(text(b.post(&typed, 409, false).await).await);

    for (what, page) in [("422", &invalid), ("409", &stale)] {
        assert!(page.select("form[data-unsaved]").exists(), "{what}");
        assert_eq!((forms(page), owned(page)), (0, 0), "{what}");
        let buttons = page.select(".stage-buttons button[name=action]");
        assert_eq!(buttons.length(), 12, "{what}");
        assert!(
            buttons.iter().all(|button| button.has_attr("hidden")),
            "{what}: without a script a button of the draft must not show"
        );
        assert_eq!(
            page.select("a[href='/workflows/onboarding']")
                .text()
                .as_ref(),
            "Reload workflow",
            "{what}"
        );
    }
    let reloaded = b.get("/workflows/onboarding").await;
    assert_eq!((forms(&reloaded), owned(&reloaded)), (3, 9));
}

#[tokio::test]
async fn a_need_on_a_removed_row_is_dropped_and_the_others_stay() {
    let b = Browser::new().await;
    save_onboarding(&b, "onboarding");
    let mut form = draft_form(&b.get("/workflows/onboarding").await);
    form.set("stage_name", 1, "");
    b.post(&form, 303, false).await;
    let (saved, _) = installed(&b, "onboarding");
    let names: Vec<_> = saved.stages.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["Request Okta PAM OPA", "Send welcome mail"]);
    assert!(saved.stages[0].needs.is_empty());
    assert_eq!(saved.stages[1].needs, ["okta"]);

    // A need from or to the blank add row is dropped too.
    let mut form = draft_form(&b.get("/workflows/onboarding").await);
    form.fields.push(("need".into(), "new:okta".into()));
    form.fields.push(("need".into(), "okta:new".into()));
    let before = store_snapshot(&b);
    b.post(&form, 303, false).await;
    assert_eq!(store_snapshot(&b), before);
}

#[tokio::test]
async fn repeated_unknown_self_and_too_many_needs_are_422_and_write_nothing() {
    let b = Browser::new().await;
    save_onboarding(&b, "onboarding");
    let base = draft_form(&b.get("/workflows/onboarding").await);
    let before = store_snapshot(&b);
    let bad: [(&str, Vec<&str>); 4] = [
        ("repeated", vec!["slurm:okta", "slurm:okta"]),
        ("unknown", vec!["slurm:nowhere"]),
        ("itself", vec!["slurm:slurm"]),
        ("expected", vec!["slurm"]),
    ];
    for (word, needs) in bad {
        let page = Document::from(text(b.post(&with_needs(&base, &needs), 422, false).await).await);
        assert!(
            page.select("main [role=alert]").text().contains(word),
            "{word}"
        );
        assert!(page.select("form[data-unsaved]").exists());
        assert_eq!(store_snapshot(&b), before);
    }

    let many = noted_core::limits::MAX_STAGE_NEEDS;
    let mut wide = base.clone();
    let mut needs: Vec<String> = vec![];
    for k in 1..=many + 1 {
        wide.fields.push(("stage_id".into(), String::new()));
        wide.fields.push(("stage_key".into(), format!("new-{k}")));
        wide.fields.push(("stage_name".into(), format!("Step {k}")));
        wide.fields
            .push(("stage_description".into(), String::new()));
        needs.push(format!("okta:new-{k}"));
    }
    let refs = |n: usize| needs[..n].iter().map(String::as_str).collect::<Vec<_>>();
    let refused = Document::from(
        text(
            b.post(&with_needs(&wide, &refs(many + 1)), 422, false)
                .await,
        )
        .await,
    );
    assert!(
        refused
            .select("main [role=alert]")
            .text()
            .contains("more than")
    );
    assert_eq!(
        refused.select("input[name=need][checked]").length(),
        many + 1
    );
    assert_eq!(store_snapshot(&b), before);
    b.post(&with_needs(&wide, &refs(many)), 303, false).await;
    let (saved, _) = installed(&b, "onboarding");
    assert_eq!(saved.stages[0].needs.len(), many);
}

#[tokio::test]
async fn a_post_without_needs_present_keeps_the_needs_and_with_it_a_row_without_need_has_none() {
    let b = Browser::new().await;
    save_onboarding(&b, "onboarding");
    let full = draft_form(&b.get("/workflows/onboarding").await);
    let mut v12 = full.clone();
    v12.fields
        .retain(|(name, _)| !["need", "needs_present", "stage_key"].contains(&name.as_str()));
    v12.set("name", 0, "Edited as in v1.2");
    b.post(&v12, 303, false).await;
    let (saved, _) = installed(&b, "onboarding");
    assert_eq!(saved.name, "Edited as in v1.2");
    assert_eq!(saved.stages[1].needs, ["okta"]);
    assert_eq!(saved.stages[2].needs, ["okta", "slurm"]);

    let mut fresh = draft_form(&b.get("/workflows/onboarding").await);
    fresh.fields.retain(|(name, _)| name != "need");
    b.post(&fresh, 303, false).await;
    let (saved, _) = installed(&b, "onboarding");
    assert!(saved.stages.iter().all(|s| s.needs.is_empty()));
}

#[tokio::test]
async fn the_three_row_buttons_are_forms_with_the_shown_hash_and_save_needs_is_gone() {
    let b = Browser::new().await;
    let (_, shown) = save_onboarding(&b, "onboarding");
    let page = b.get("/workflows/onboarding").await;
    assert!(!page.select("main").text().contains("Save needs"));
    assert!(!page.select("[name=action][value=needs]").exists());
    for row in 0..3 {
        let owner = format!("stage-actions-{row}");
        let form = page.select(&format!("form#{owner}"));
        assert_eq!(
            form.attr("action").as_deref(),
            Some("/workflows/onboarding/stages")
        );
        assert_eq!(form.attr("method").as_deref(), Some("post"));
        assert_eq!(form.select("input[name=csrf]").length(), 1);
        for action in ["up", "down", "remove"] {
            let button = page.select(&format!(
                "form.workflow-editor button[form={owner}][name=action][value={action}]"
            ));
            assert!(button.exists(), "{owner} {action}");
            assert_eq!(
                button.is("[disabled]"),
                (action == "up" && row == 0) || (action == "down" && row == 2)
            );
        }
        assert_eq!(
            stage_form(&page, row, "remove", &[])
                .fields
                .iter()
                .find(|(k, _)| k == "hash")
                .map(|(_, v)| v.as_str()),
            Some(shown.to_string().as_str())
        );
    }
    assert!(
        page.select("form.workflow-editor a[data-cancel]:not([data-pop] *)")
            .exists()
    );

    let remove = stage_form(&page, 0, "remove", &[]);
    assert_eq!(
        b.post(&remove, 303, false).await.headers()[header::LOCATION],
        "/workflows/onboarding#stage-0"
    );
    let (saved, _) = installed(&b, "onboarding");
    let names: Vec<_> = saved.stages.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["Provision Slurm account", "Send welcome mail"]);
    assert!(
        saved
            .stages
            .iter()
            .all(|s| !s.needs.contains(&"okta".to_owned()))
    );
    assert_eq!(saved.stages[1].needs, ["slurm"]);

    let before = store_snapshot(&b);
    let stale = Document::from(text(b.post(&remove, 409, false).await).await);
    assert!(stale.select("form[data-unsaved]").exists());
    assert_eq!(store_snapshot(&b), before);

    let (_, shown) = installed(&b, "simple");
    let only = stage_form(&b.get("/workflows/simple").await, 0, "remove", &[]);
    assert_eq!(field_values(&only, "hash"), [shown.to_string()]);
    let refused = b.post(&only, 422, false).await;
    assert!(text(refused).await.contains("at least one stage"));
}

fn stage_def(id: Option<&str>, name: &str, needs: &[&str], text: &str) -> noted_core::StageDef {
    noted_core::StageDef {
        id: id.map(str::to_owned),
        name: name.into(),
        needs: needs.iter().map(|need| (*need).to_owned()).collect(),
        description: Some(text.into()),
    }
}

// Saves a fixture workflow; the stored file's bytes are what the tests compare.
fn seed(b: &Browser, slug: &str, stages: Vec<noted_core::StageDef>) -> noted_core::Workflow {
    let workflow = noted_core::Workflow {
        name: "Fixture".into(),
        description: None,
        stages,
    };
    ops::save_workflow(&b.store, slug, &workflow, Expect::Absent, "fixture").unwrap();
    workflow
}

fn stored_bytes(b: &Browser, slug: &str) -> Vec<u8> {
    b.store
        .read(&DocPath::workflow(slug).unwrap())
        .unwrap()
        .unwrap()
        .0
}

fn bytes_of(workflow: &noted_core::Workflow, order: &[usize]) -> Vec<u8> {
    noted_core::Workflow {
        stages: order.iter().map(|&i| workflow.stages[i].clone()).collect(),
        ..workflow.clone()
    }
    .to_bytes()
}

// R139-1: a row is the stored stage that its key names (`row-N` is stage N as the page showed
// it), never the stage that happens to sit at its place in the post. The page's script moves
// whole cards, so after a move the place in the post says nothing about where a row came from.
#[tokio::test]
async fn a_swap_of_stages_without_ids_keeps_every_line_ending_and_the_bytes_otherwise() {
    let b = Browser::new().await;
    let workflow = seed(
        &b,
        "plain",
        vec![
            stage_def(None, "One", &[], "first\r\nline"),
            stage_def(None, "Two", &[], "lone\rcarriage"),
        ],
    );
    assert_eq!(stored_bytes(&b, "plain"), bytes_of(&workflow, &[0, 1]));
    let page = b.get("/workflows/plain").await;
    let mut form = draft_form(&page);
    assert_eq!(field_values(&form, "stage_key")[..2], ["row-0", "row-1"]);
    swap_rows(&mut form, 0, 1);
    b.post(&form, 303, false).await;
    assert_eq!(stored_bytes(&b, "plain"), bytes_of(&workflow, &[1, 0]));
    assert!(
        installed(&b, "plain")
            .0
            .stages
            .iter()
            .all(|s| s.id.is_none())
    );

    // The same page again: the keys are those of the new order and a second swap undoes it.
    let mut back = draft_form(&b.get("/workflows/plain").await);
    swap_rows(&mut back, 0, 1);
    b.post(&back, 303, false).await;
    assert_eq!(stored_bytes(&b, "plain"), bytes_of(&workflow, &[0, 1]));
}

// A swap that is also a rename: the renamed stage keeps its text, the other keeps its bytes.
#[tokio::test]
async fn a_swap_and_a_rename_together_keep_the_line_endings_of_both_stages() {
    let b = Browser::new().await;
    let workflow = seed(
        &b,
        "plain",
        vec![
            stage_def(None, "One", &[], "first\r\nline"),
            stage_def(None, "Two", &[], "lone\rcarriage"),
            stage_def(None, "Three", &[], "third\nline"),
        ],
    );
    let mut form = draft_form(&b.get("/workflows/plain").await);
    swap_rows(&mut form, 0, 2);
    swap_rows(&mut form, 0, 1);
    // The rows are Two, Three, One now; Two is renamed.
    assert_eq!(
        field_values(&form, "stage_name")[..3],
        ["Two", "Three", "One"]
    );
    form.set("stage_name", 0, "Two, renamed");
    b.post(&form, 303, false).await;
    let mut expected = workflow.clone();
    expected.stages[1].name = "Two, renamed".into();
    assert_eq!(stored_bytes(&b, "plain"), bytes_of(&expected, &[1, 2, 0]));
}

// An id-less stage that moves onto a place whose stored stage has an id gets no id of its own:
// only a stage that a need names has one. A workflow with no id and no need, and no byte that
// asks for schema 2, stays in a schema 1 store.
#[tokio::test]
async fn a_stage_without_an_id_moved_onto_a_stage_with_one_gets_no_id() {
    let b = Browser::new().await;
    assert_eq!(b.store.config().unwrap().schema, 1);
    let flat = seed(
        &b,
        "flat",
        vec![
            stage_def(None, "One", &[], "first"),
            stage_def(None, "Two", &[], "second"),
        ],
    );
    assert_eq!(b.store.config().unwrap().schema, 1);
    let mut form = draft_form(&b.get("/workflows/flat").await);
    swap_rows(&mut form, 0, 1);
    b.post(&form, 303, false).await;
    assert_eq!(stored_bytes(&b, "flat"), bytes_of(&flat, &[1, 0]));
    assert_eq!(b.store.config().unwrap().schema, 1);

    let workflow = seed(
        &b,
        "mixed",
        vec![
            stage_def(Some("aa"), "Done", &[], "done\r\nline"),
            stage_def(None, "Review", &[], "review\r\nline"),
        ],
    );
    let mut form = draft_form(&b.get("/workflows/mixed").await);
    assert_eq!(field_values(&form, "stage_key")[..2], ["aa", "row-1"]);
    swap_rows(&mut form, 0, 1);
    b.post(&form, 303, false).await;
    assert_eq!(stored_bytes(&b, "mixed"), bytes_of(&workflow, &[1, 0]));

    // With a need that names the stage with the id, the stage that needs it still has none.
    let workflow = seed(
        &b,
        "needing",
        vec![
            stage_def(Some("aa"), "Done", &[], "done\r\nline"),
            stage_def(None, "Review", &["aa"], "review\r\nline"),
            stage_def(None, "Ship", &[], "ship"),
        ],
    );
    let mut form = draft_form(&b.get("/workflows/needing").await);
    assert_eq!(ticked(&b.get("/workflows/needing").await), ["row-1:aa"]);
    swap_rows(&mut form, 0, 1);
    swap_rows(&mut form, 1, 2);
    // The rows are Review, Ship, Done now; their needs are keys and did not change.
    b.post(&form, 303, false).await;
    assert_eq!(stored_bytes(&b, "needing"), bytes_of(&workflow, &[1, 2, 0]));
}

// A refused save draws the rows with the keys they came with, so the retry still finds them.
#[tokio::test]
async fn a_refused_swap_keeps_the_keys_and_the_retry_keeps_the_bytes() {
    let b = Browser::new().await;
    let workflow = seed(
        &b,
        "plain",
        vec![
            stage_def(None, "One", &[], "first\r\nline"),
            stage_def(None, "Two", &[], "lone\rcarriage"),
        ],
    );
    let mut form = draft_form(&b.get("/workflows/plain").await);
    swap_rows(&mut form, 0, 1);
    let cycle = with_needs(&form, &["row-0:row-1", "row-1:row-0"]);
    let before = store_snapshot(&b);
    let refused = Document::from(text(b.post(&cycle, 422, false).await).await);
    assert_eq!(store_snapshot(&b), before);
    let mut again = draft_form(&refused);
    assert_eq!(field_values(&again, "stage_key")[..2], ["row-1", "row-0"]);
    again = with_needs(&again, &[]);
    b.post(&again, 303, false).await;
    assert_eq!(stored_bytes(&b, "plain"), bytes_of(&workflow, &[1, 0]));
}

// Without a script the row buttons are forms of their own; they move the stored stage by its
// row and its id, and write the same bytes that the swapped form does.
#[tokio::test]
async fn the_row_buttons_keep_line_endings_and_give_no_id() {
    let b = Browser::new().await;
    let workflow = seed(
        &b,
        "plain",
        vec![
            stage_def(None, "One", &[], "first\r\nline"),
            stage_def(None, "Two", &[], "lone\rcarriage"),
        ],
    );
    let up = stage_form(&b.get("/workflows/plain").await, 1, "up", &[]);
    b.post(&up, 303, false).await;
    assert_eq!(stored_bytes(&b, "plain"), bytes_of(&workflow, &[1, 0]));
    let down = stage_form(&b.get("/workflows/plain").await, 0, "down", &[]);
    b.post(&down, 303, false).await;
    assert_eq!(stored_bytes(&b, "plain"), bytes_of(&workflow, &[0, 1]));
}

// A key can name any stored stage that has no id, so a forged key can only attach the line
// endings of another stage to a text that equals it: the form is checked against the hash it
// shows first, and what is written is always the text that the row carries.
#[tokio::test]
async fn a_forged_row_key_never_writes_without_the_hash_and_never_adds_text() {
    let b = Browser::new().await;
    let workflow = seed(
        &b,
        "plain",
        vec![
            stage_def(None, "One", &[], "same\r\ntext"),
            stage_def(None, "Two", &[], "same\ntext"),
            stage_def(None, "Three", &[], "other"),
        ],
    );
    let shown = draft_form(&b.get("/workflows/plain").await);
    let mut forged = shown.clone();
    forged.set("stage_key", 0, "row-1");
    forged.set("stage_key", 1, "row-0");
    forged.set("stage_key", 2, "row-9");
    forged.set("stage_description", 2, "typed");
    let mut stale = forged.clone();
    stale.set("hash", 0, &Hash::of(b"another version").to_string());
    let before = store_snapshot(&b);
    b.post(&stale, 409, false).await;
    assert_eq!(store_snapshot(&b), before);
    b.post(&forged, 303, false).await;
    let saved = installed(&b, "plain").0;
    let texts: Vec<_> = saved
        .stages
        .iter()
        .map(|s| s.description.as_deref().unwrap())
        .collect();
    // The two equal texts swapped their line endings; the third stage is its typed text.
    assert_eq!(texts, ["same\ntext", "same\r\ntext", "typed"]);
    assert!(saved.stages.iter().all(|s| s.id.is_none()));
    assert_eq!(
        saved.stages.iter().map(|s| &s.name).collect::<Vec<_>>(),
        workflow.stages.iter().map(|s| &s.name).collect::<Vec<_>>()
    );

    // A key that is not the canonical `row-N` names nothing; two rows with one key are refused.
    for odd in ["row-01", "row-+1", "row-1x", "row--1", "ROW-1"] {
        let mut form = draft_form(&b.get("/workflows/plain").await);
        form.set("stage_key", 0, odd);
        form.set("stage_description", 0, "same\ntext");
        b.post(&form, 303, false).await;
        let saved = installed(&b, "plain").0;
        assert_eq!(saved.stages[0].description.as_deref(), Some("same\ntext"));
    }
    let mut twice = draft_form(&b.get("/workflows/plain").await);
    twice.set("stage_key", 0, "row-1");
    let before = store_snapshot(&b);
    let refused = Document::from(text(b.post(&twice, 422, false).await).await);
    assert!(
        refused
            .select("main [role=alert]")
            .text()
            .contains("repeated")
    );
    assert_eq!(store_snapshot(&b), before);

    // A row without an id that claims the stage which has one is refused, as a form that
    // lost the id of that row always was.
    let b = Browser::new().await;
    seed(
        &b,
        "mixed",
        vec![
            stage_def(Some("aa"), "Done", &[], "x"),
            stage_def(None, "Review", &[], "y"),
        ],
    );
    let mut lost = draft_form(&b.get("/workflows/mixed").await);
    lost.set("stage_id", 0, "");
    lost.set("stage_key", 0, "row-0");
    lost.set("stage_key", 1, "new-1");
    let before = store_snapshot(&b);
    let refused = Document::from(text(b.post(&lost, 422, false).await).await);
    assert!(
        refused
            .select("main [role=alert]")
            .text()
            .contains("missing id")
    );
    assert_eq!(store_snapshot(&b), before);
}

// A stored id that looks like one of the page's own keys (`row-N`, `new-N`, `new`) is not used
// as the key of its row (ids are slugs, so none holds the `:` of a need), so a save that
// changes nothing is no write.
#[tokio::test]
async fn ids_that_look_like_row_keys_stay_out_of_the_keys() {
    for id in ["row-1", "row-0", "new-1", "new", "row-9"] {
        let b = Browser::new().await;
        seed(
            &b,
            "odd",
            vec![
                stage_def(Some(id), "Odd", &[], "x"),
                stage_def(None, "Plain", &[id], "y"),
            ],
        );
        let form = draft_form(&b.get("/workflows/odd").await);
        assert_eq!(field_values(&form, "stage_id")[..2], [id, ""]);
        assert_eq!(field_values(&form, "stage_key")[..2], ["row-0", "row-1"]);
        assert_eq!(field_values(&form, "need"), ["row-1:row-0"]);
        let before = store_snapshot(&b);
        b.post(&form, 303, false).await;
        assert_eq!(store_snapshot(&b), before, "{id}");
    }
}

// `count` more rows after the ones of the form; `key` gives each row its key (`None`: `new-N`).
fn with_rows(form: &Form, count: usize, name: &str, key: Option<&str>) -> Form {
    let mut form = form.clone();
    for n in 0..count {
        let key = key.map_or_else(|| format!("new-{n}"), str::to_owned);
        form.fields.push(("stage_key".into(), key));
        form.fields.push(("stage_id".into(), String::new()));
        form.fields.push(("stage_name".into(), name.into()));
        form.fields
            .push(("stage_description".into(), String::new()));
    }
    form
}

// R139-2: one post must not make the server build a page that grows with the square of its rows.
#[tokio::test]
async fn a_form_holds_at_most_graph_max_nodes_stage_rows_and_a_blank_one() {
    let max = noted_core::limits::GRAPH_MAX_NODES;
    let b = Browser::new().await;
    let blank = draft_form(&b.get("/workflows?name=Big&slug=big").await);
    assert_eq!(field_values(&blank, "stage_key"), ["new"]);

    // The bound itself is a form that saves: `max` stages and the blank row of the page.
    let at = with_rows(&blank, max, "Stage", None);
    b.post(&at, 303, false).await;
    assert_eq!(installed(&b, "big").0.stages.len(), max);

    // One more row is a refusal that draws nothing of the form, whether the extra row is named,
    // empty, or the blank row filled in, and whatever the hash says.
    let before = store_snapshot(&b);
    let mut shown = blank.clone();
    shown.set("hash", 0, &installed(&b, "big").1.to_string());
    let over_named = with_rows(&shown, max + 1, "Stage", None);
    let over_empty = with_rows(&shown, max + 1, "", None);
    let mut over_add = with_rows(&shown, max, "Stage", None);
    over_add.set("stage_name", 0, "Typed in the blank row");
    let stale = with_rows(&blank, max + 1, "Stage", None);
    for form in [&over_named, &over_empty, &over_add, &stale] {
        let refused = Document::from(text(b.post(form, 422, false).await).await);
        let alert = refused.select("main [role=alert]").text().to_string();
        assert!(alert.contains("at most 200 stages"), "{alert}");
        assert!(!refused.select("form.workflow-editor").exists());
        assert!(!refused.select("label.stage-chip").exists());
        assert!(refused.select("a[href='/workflows/big']").exists());
        assert_eq!(store_snapshot(&b), before);
    }
}

// Rows that all carry one key were a quadratic search for a free key; they are refused at the
// bound now, and below it the keys are still made unique.
#[tokio::test]
async fn many_rows_with_one_key_are_refused_by_save_and_preview_alike() {
    let b = Browser::new().await;
    save_onboarding(&b, "onboarding");
    let page = b.get("/workflows/onboarding").await;
    let form = with_rows(&draft_form(&page), 300, "Twin", Some("twin"));
    let before = store_snapshot(&b);
    let refused = Document::from(text(b.post(&form, 422, false).await).await);
    assert!(refused.select("main [role=alert]").exists());
    assert_eq!(store_snapshot(&b), before);

    let mut preview = form.clone();
    preview.action = "/workflows/onboarding/preview".into();
    let fragment = previewed(&b, &preview, 422).await;
    assert!(
        fragment
            .select("p.errors[role=alert]")
            .text()
            .contains("at most 200 stages")
    );
    assert!(!fragment.select("svg").exists());

    let few = with_rows(&draft_form(&page), 3, "Twin", Some("twin"));
    let mut preview = few.clone();
    preview.action = "/workflows/onboarding/preview".into();
    let fragment = previewed(&b, &preview, 200).await;
    let mut nodes = drawn(&fragment, "data-dag-node");
    nodes.sort();
    assert_eq!(nodes, ["mail", "okta", "slurm", "twin", "twin-2", "twin-3"]);
    assert_eq!(store_snapshot(&b), before);
}

// R139-4: the summary of a closed description is the words of its first line, not the marks of
// its Markdown.
#[tokio::test]
async fn a_closed_description_shows_the_words_of_its_first_line_not_the_marks() {
    let b = Browser::new().await;
    let texts = [
        "*okta-requests* and `code`",
        "# Heading\n\nlater **words**",
        "[the desk](https://example.test/x) opens it",
        "\n  \n- first item\n- second",
        "1. first step",
        "> quoted line",
        "keeps snake_case_names and \\*escaped\\* stars",
        "",
        &"word ".repeat(40),
    ];
    let stages = texts
        .iter()
        .enumerate()
        .map(|(i, text)| stage_def(None, &format!("Stage {i}"), &[], text))
        .collect();
    seed(&b, "marks", stages);
    let page = b.get("/workflows/marks").await;
    let summaries: Vec<String> = page
        .select("details.stage-description > summary span.page-muted")
        .iter()
        .map(|span| span.text().to_string())
        .collect();
    let long = format!(
        "{}…",
        "word ".repeat(40).chars().take(79).collect::<String>()
    );
    // The last summary is the blank add row's.
    assert_eq!(
        summaries,
        [
            "okta-requests and code",
            "Heading",
            "the desk opens it",
            "first item",
            "first step",
            "quoted line",
            "keeps snake_case_names and *escaped* stars",
            "",
            long.as_str(),
            "",
        ]
    );
}

// R139-3: the text and its preview are side by side wherever the card is wide enough for two
// halves (editor.css does that from 900 px, and the 1920 px block again); only the 9 of 20
// column of 1280 to 1919 px stacks them.
#[test]
fn only_the_narrow_stage_column_stacks_the_text_and_its_preview() {
    let css = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/assets/css/workflows.css"
    ))
    .unwrap();
    let mut depth = 0_usize;
    let mut block = String::new();
    let mut rules = Vec::new();
    for line in css.lines() {
        let line = line.trim();
        if depth == 0 && line.starts_with("@media") {
            block = line.to_owned();
        }
        if line.contains("[data-editor-preview]") && line.contains("grid-template-columns") {
            let columns = line.split("grid-template-columns:").nth(1).unwrap_or("");
            rules.push((block.clone(), columns.trim().to_owned()));
        }
        depth += line.matches('{').count();
        depth = depth.saturating_sub(line.matches('}').count());
        if depth == 0 {
            block.clear();
        }
    }
    assert_eq!(
        rules,
        [
            (
                "@media (min-width: 1280px) {".to_owned(),
                "minmax(0, 1fr); }".to_owned()
            ),
            (
                "@media (min-width: 1920px) {".to_owned(),
                "repeat(2, minmax(0, 1fr)); }".to_owned()
            ),
        ]
    );
}

fn preview_form(page: &Document, slug: &str) -> Form {
    let mut form = draft_form(page);
    form.action = format!("/workflows/{slug}/preview");
    form
}

async fn preview_with(
    b: &Browser,
    form: &Form,
    cookie: Option<&str>,
    origin: &str,
    sent: &[(&str, &str)],
) -> Response {
    let mut fields = form.fields.clone();
    for (name, value) in sent {
        fields.retain(|(field, _)| field != name);
        fields.push(((*name).to_owned(), (*value).to_owned()));
    }
    let body = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(&fields)
        .finish();
    let mut request = Request::post(&form.action)
        .header("host", "localhost")
        .header("origin", origin)
        .header("content-type", "application/x-www-form-urlencoded");
    if let Some(cookie) = cookie {
        request = request.header("cookie", cookie);
    }
    b.app
        .clone()
        .oneshot(request.body(Body::from(body)).unwrap())
        .await
        .unwrap()
}

async fn previewed(b: &Browser, form: &Form, status: u16) -> Document {
    let response = preview_with(b, form, Some(&b.cookie), "http://localhost", &[]).await;
    assert_eq!(response.status(), status);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(
        response.headers()[header::CONTENT_TYPE],
        "text/html; charset=utf-8"
    );
    Document::from(text(response).await)
}

fn drawn(fragment: &Document, hook: &str) -> Vec<String> {
    fragment
        .select(&format!("[{hook}]"))
        .iter()
        .map(|el| el.attr(hook).unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn preview_draws_the_draft_order_and_needs_and_writes_nothing() {
    let b = Browser::new().await;
    save_onboarding(&b, "onboarding");
    let page = b.get("/workflows/onboarding").await;
    let mut form = preview_form(&page, "onboarding");
    swap_rows(&mut form, 0, 1);
    form.set("stage_name", 0, "Provision a Slurm account, drafted");
    let form = with_needs(&form, &["okta:slurm", "mail:okta"]);
    let before = store_snapshot(&b);
    let fragment = previewed(&b, &form, 200).await;
    assert_eq!(store_snapshot(&b), before);
    assert!(fragment.select("svg[data-dag]").exists());
    let mut nodes = drawn(&fragment, "data-dag-node");
    nodes.sort();
    assert_eq!(nodes, ["mail", "okta", "slurm"]);
    let mut edges = drawn(&fragment, "data-dag-edge");
    edges.sort();
    assert_eq!(edges, ["mail:okta", "okta:slurm"]);
    assert_eq!(drawn(&fragment, "data-dag-port").len(), 3);
    assert!(fragment.text().contains("Provision a Slurm"));
    assert!(!fragment.select("p.workflow-cycle").exists());
    // The stored workflow is untouched by what the draft says.
    let (saved, _) = installed(&b, "onboarding");
    assert_eq!(saved.stages[0].name, "Request Okta PAM OPA");
}

#[tokio::test]
async fn preview_for_a_slug_that_does_not_exist_yet_and_for_a_cycle() {
    let b = Browser::new().await;
    let page = b.get("/workflows?name=Brand+new&slug=brand-new").await;
    let mut form = preview_form(&page, "brand-new");
    form.set("stage_name", 0, "First");
    // A new workflow's page has the blank row only; a typed name makes it a stage.
    form.fields.push(("stage_key".into(), "new-2".into()));
    form.fields.push(("stage_id".into(), String::new()));
    form.fields.push(("stage_name".into(), "Second".into()));
    form.fields
        .push(("stage_description".into(), String::new()));
    let keys = ["new", "new-2"];
    let before = store_snapshot(&b);
    let fragment = previewed(&b, &form, 200).await;
    assert_eq!(drawn(&fragment, "data-dag-node"), keys);
    assert!(ops::load_workflow(&b.store, "brand-new").unwrap().is_none());
    assert_eq!(store_snapshot(&b), before);

    let cyclic = with_needs(&form, &["new:new-2", "new-2:new"]);
    let fragment = previewed(&b, &cyclic, 200).await;
    assert_eq!(drawn(&fragment, "data-dag-node").len(), 2);
    let note = fragment.select("p.workflow-cycle[role=status]");
    assert!(note.exists());
    assert!(note.text().starts_with("Cycle: "));
    assert!(note.text().contains(" needs "));
    assert_eq!(store_snapshot(&b), before);
}

#[tokio::test]
async fn preview_refuses_an_unreadable_field_as_a_fragment_and_still_writes_nothing() {
    let b = Browser::new().await;
    save_onboarding(&b, "onboarding");
    let page = b.get("/workflows/onboarding").await;
    let mut form = preview_form(&page, "onboarding");
    form.fields.push(("escaped_text".into(), "true".into()));
    form.set("stage_description", 0, r"a stray \q escape");
    let before = store_snapshot(&b);
    let fragment = previewed(&b, &form, 422).await;
    assert_eq!(
        fragment.select("[role=alert]").text().as_ref(),
        r"use \0 for NUL and \\ for a backslash"
    );
    assert!(!fragment.select("svg").exists());
    assert_eq!(store_snapshot(&b), before);
}

#[tokio::test]
async fn preview_needs_a_session_the_csrf_field_and_the_same_origin_and_ignores_the_hash() {
    let b = Browser::new().await;
    save_onboarding(&b, "onboarding");
    let page = b.get("/workflows/onboarding").await;
    let form = preview_form(&page, "onboarding");
    let before = store_snapshot(&b);
    let status = |response: Response| response.status().as_u16();
    let local = "http://localhost";
    assert_eq!(status(preview_with(&b, &form, None, local, &[]).await), 401);
    assert_eq!(
        status(preview_with(&b, &form, Some(&b.cookie), local, &[("csrf", "forged")]).await),
        403
    );
    assert_eq!(
        status(preview_with(&b, &form, Some(&b.cookie), "http://elsewhere.test", &[]).await),
        403
    );
    // The preview does not check `hash`: a stale or empty one still draws.
    for hash in [
        "",
        "0000000000000000000000000000000000000000000000000000000000000000",
    ] {
        let response = preview_with(&b, &form, Some(&b.cookie), local, &[("hash", hash)]).await;
        assert_eq!(response.status(), 200, "{hash:?}");
    }
    assert_eq!(store_snapshot(&b), before);
}

#[tokio::test]
async fn preview_takes_only_a_slug_that_a_workflow_can_have_as_the_page_and_the_save_do() {
    let b = Browser::new().await;
    save_onboarding(&b, "onboarding");
    let form = preview_form(&b.get("/workflows/onboarding").await, "onboarding");
    let before = store_snapshot(&b);
    let local = "http://localhost";
    for slug in [
        "..%2Fnoted",
        "%3Cscript%3E",
        "INVALID",
        "onboarding%00",
        "-onboarding",
        "on--boarding",
    ] {
        let mut at = form.clone();
        at.action = format!("/workflows/{slug}/preview");
        let response = preview_with(&b, &at, Some(&b.cookie), local, &[]).await;
        assert_eq!(response.status(), 400, "preview {slug}");
        let page = b
            .app
            .clone()
            .oneshot(
                Request::get(format!("/workflows/{slug}"))
                    .header("host", "localhost")
                    .header("cookie", &b.cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(page.status(), 400, "page {slug}");
    }
    assert_eq!(store_snapshot(&b), before);
    // A slug that is valid but has no workflow yet still draws (a new workflow's page asks so).
    let mut new = form.clone();
    new.action = "/workflows/brand-new/preview".into();
    let fragment = previewed(&b, &new, 200).await;
    assert!(fragment.select("svg[data-dag]").exists());
    assert_eq!(store_snapshot(&b), before);
}

/// A model of the few parts of the DOM that `dag.js` and `editor-glue.js` read: a tree of
/// elements with the selectors they use, events that bubble, and a stand-in for the preview
/// route. It is a Node script, read from standard input; the browser run of the same rules is
/// the report's.
const DAG_MODEL: &str = r####"
const fs = require('node:fs');
const dagSource = fs.readFileSync(process.env.DAG_JS, 'utf8');
const glueSource = fs.readFileSync(process.env.GLUE_JS, 'utf8');
const failures = [];
const check = (name, ok, detail) => { if (!ok) failures.push(`${name}: ${JSON.stringify(detail)}`); };

const HTML = 'http://www.w3.org/1999/xhtml';
const SVG = 'http://www.w3.org/2000/svg';

// ---- A tree of elements with the few selectors the two scripts use.
function compound(token) {
  const out = {tag: null, attrs: [], pseudos: []};
  const part = /^([a-zA-Z][\w-]*)|^\[([\w-]+)(?:=([^\]]*))?\]|^:([\w-]+)/;
  for (let rest = token; rest;) {
    const m = part.exec(rest);
    if (!m) throw Error(`selector not modelled: ${token}`);
    if (m[1]) out.tag = m[1];
    else if (m[2]) out.attrs.push([m[2], m[3]?.replace(/^"(.*)"$/, '$1') ?? null]);
    else out.pseudos.push(m[4]);
    rest = rest.slice(m[0].length);
  }
  return out;
}
const parsed = new Map();
function parse(text) {
  if (!parsed.has(text)) {
    parsed.set(text, text.split(',').map(chain => {
      const out = [];
      let comb = ' ';
      for (const token of chain.trim().match(/>|[^\s>]+/g)) {
        if (token === '>') comb = '>';
        else { out.push({comb, ...compound(token)}); comb = ' '; }
      }
      return out;
    }));
  }
  return parsed.get(text);
}
function atom(el, c, scope) {
  if (c.tag && el.localName !== c.tag) return false;
  for (const [name, value] of c.attrs) {
    if (!el.attrs.has(name) || (value !== null && el.attrs.get(name) !== value)) return false;
  }
  return c.pseudos.every(p => (p === 'checked' ? el.checked : p === 'disabled' ? el.disabled : p === 'scope' ? el === scope : false));
}
function chainMatches(el, chain, i, scope) {
  if (!atom(el, chain[i], scope)) return false;
  if (i === 0) return true;
  if (chain[i].comb === '>') return !!el.parentElement && chainMatches(el.parentElement, chain, i - 1, scope);
  for (let up = el.parentElement; up; up = up.parentElement) if (chainMatches(up, chain, i - 1, scope)) return true;
  return false;
}

class Txt {
  constructor(data) { this.data = data; this.parentElement = null; }
  get textContent() { return this.data; }
}

function build(tag, ns = HTML) {
  const Kind = {input: Input, textarea: TextArea, select: Select}[tag] || El;
  return new Kind(tag, ns);
}

class El {
  constructor(tag, ns = HTML) {
    Object.assign(this, {
      localName: tag.toLowerCase(), namespaceURI: ns, attrs: new Map(), nodes: [], parentElement: null, listeners: {},
      value: '', defaultValue: '', checked: false, defaultChecked: false, box: null, scrolled: 0, clicks: 0,
    });
  }
  get tagName() { return this.localName.toUpperCase(); }
  get children() { return this.nodes.filter(n => n instanceof El); }
  get isConnected() { let n = this; while (n.parentElement) n = n.parentElement; return n === doc.body; }
  get nextElementSibling() { const c = this.parentElement?.children ?? []; return c[c.indexOf(this) + 1] ?? null; }
  get hidden() { return this.attrs.has('hidden'); }
  set hidden(on) { on ? this.attrs.set('hidden', '') : this.attrs.delete('hidden'); }
  get disabled() { return this.attrs.has('disabled'); }
  set disabled(on) { on ? this.attrs.set('disabled', '') : this.attrs.delete('disabled'); }
  get name() { return this.attrs.get('name') ?? ''; }
  set name(v) { this.attrs.set('name', v); }
  get type() { return this.attrs.get('type') ?? (this.localName === 'input' ? 'text' : this.localName === 'button' ? 'submit' : ''); }
  set type(v) { this.attrs.set('type', v); }
  get textContent() { return this.nodes.map(n => n.textContent).join(''); }
  set textContent(text) { this.replaceChildren(String(text)); }
  set innerHTML(html) { this.replaceChildren(...hooks.parse(html)); }
  get form() { return this.closest('form'); }
  get elements() { return this.querySelectorAll('input, textarea, select, button'); }
  getAttribute(n) { return this.attrs.has(n) ? this.attrs.get(n) : null; }
  hasAttribute(n) { return this.attrs.has(n); }
  setAttribute(n, v) { this.attrs.set(n, String(v)); }
  removeAttribute(n) { this.attrs.delete(n); }
  matches(sel) { return parse(sel).some(chain => chainMatches(this, chain, chain.length - 1, null)); }
  closest(sel) { for (let n = this; n; n = n.parentElement) if (n.matches(sel)) return n; return null; }
  contains(other) { for (let n = other; n; n = n.parentElement) if (n === this) return true; return false; }
  all(sel) {
    const chains = parse(sel);
    const out = [];
    const walk = node => {
      for (const child of node.children) {
        if (chains.some(chain => chainMatches(child, chain, chain.length - 1, this))) out.push(child);
        walk(child);
      }
    };
    walk(this);
    return out;
  }
  querySelectorAll(sel) { return this.all(sel); }
  querySelector(sel) { return this.all(sel)[0] ?? null; }
  detach() { const p = this.parentElement; if (p) { p.nodes.splice(p.nodes.indexOf(this), 1); this.parentElement = null; } }
  place(node) { const n = typeof node === 'string' ? new Txt(node) : node; n.detach?.(); n.parentElement = this; return n; }
  append(...kids) { for (const k of kids) { const n = this.place(k); this.nodes.push(n); } }
  replaceChildren(...kids) { for (const n of this.nodes) n.parentElement = null; this.nodes = []; this.append(...kids); }
  insertBefore(node, ref) { const n = this.place(node); this.nodes.splice(ref ? this.nodes.indexOf(ref) : this.nodes.length, 0, n); }
  before(node) { this.parentElement.insertBefore(node, this); }
  after(node) { const p = this.parentElement; const n = p.place(node); p.nodes.splice(p.nodes.indexOf(this) + 1, 0, n); }
  remove() { this.detach(); }
  cloneNode(deep) {
    const copy = build(this.localName, this.namespaceURI);
    for (const [k, v] of this.attrs) copy.attrs.set(k, v);
    for (const k of ['value', 'defaultValue', 'checked', 'defaultChecked']) copy[k] = this[k];
    if (deep) for (const n of this.nodes) copy.append(n instanceof El ? n.cloneNode(true) : n.data);
    return copy;
  }
  addEventListener(type, fn) { (this.listeners[type] ??= []).push(fn); }
  removeEventListener(type, fn) { this.listeners[type] = (this.listeners[type] ?? []).filter(f => f !== fn); }
  focus() { doc.activeElement = this; }
  select() {}
  scrollIntoView() { this.scrolled += 1; }
  click() { this.clicks += 1; }
  getBoundingClientRect() { return this.box ?? {left: 0, top: 0, width: 0, height: 0}; }
}
class Input extends El {}
class TextArea extends El {}
class Select extends El {}
class Form extends El {
  requestSubmit(by) { (this.submitted ??= []).push(by); }
}

const hooks = {parse: () => []};
const doc = {
  body: new El('body'), head: new El('head'), activeElement: null, listeners: {}, point: null,
  addEventListener(type, fn) { (this.listeners[type] ??= []).push(fn); },
  removeEventListener(type, fn) { this.listeners[type] = (this.listeners[type] ?? []).filter(f => f !== fn); },
  querySelector(sel) { return this.body.querySelector(sel); },
  querySelectorAll(sel) { return this.body.querySelectorAll(sel); },
  createElement(tag) { return build(tag); },
  createElementNS(ns, tag) { return build(tag, ns); },
  elementFromPoint() { return this.point; },
};

function h(tag, attrs = {}, ...kids) {
  const el = tag === 'form' ? new Form(tag) : build(tag);
  for (const [k, v] of Object.entries(attrs)) {
    if (k === 'value') el.value = el.defaultValue = v;
    else if (k === 'checked') el.checked = el.defaultChecked = v;
    if (k === 'checked') continue;
    el.attrs.set(k, v === true ? '' : String(v));
  }
  el.append(...kids);
  return el;
}
const svg = (tag, attrs = {}, ...kids) => { const el = build(tag, SVG); for (const [k, v] of Object.entries(attrs)) el.attrs.set(k, String(v)); el.append(...kids); return el; };

// ---- The server's picture, as the model draws it: a JSON description in place of markup.
function picture(draft) {
  const out = svg('svg', {'data-dag': '', width: 700, height: 96});
  for (const {key, name} of draft.nodes) {
    const node = svg('g', {'data-dag-node': key}, svg('rect'), svg('text', {}, name), svg('circle', {'data-dag-port': key}));
    out.append(node);
  }
  for (const edge of draft.edges) out.append(svg('path', {'data-dag-edge': edge, class: 'edge'}));
  return out;
}

const STAGES = [
  {key: 'okta', name: 'Request Okta', needs: []},
  {key: 'slurm', name: 'Provision Slurm', needs: ['okta']},
  {key: 'mail', name: 'Send mail', needs: ['okta', 'slurm']},
  {key: 'docs', name: 'Write docs', needs: []},
];

function card(stage, others) {
  const chips = others.map(o => h('label', {}, h('input', {type: 'checkbox', name: 'need', value: `${stage.key}:${o.key}`, checked: stage.needs.includes(o.key)}), h('span', {}, o.name)));
  return h('li', {},
    h('input', {type: 'hidden', name: 'stage_id', value: stage.key === 'new' ? '' : stage.key}),
    h('input', {type: 'hidden', name: 'stage_key', value: stage.key}),
    h('div', {class: 'stage-head'}, h('strong', {}, ''),
      h('div', {role: 'group'}, ...['up', 'down', 'remove'].map(v => h('button', {type: 'button', name: 'action', value: v, hidden: stage.key === 'new' ? true : undefined}))),
    ),
    h('label', {}, h('input', {type: 'text', name: 'stage_name', value: stage.name})),
    h('fieldset', {}, ...chips),
    h('details', {}, h('summary', {}, h('span', {})), h('label', {}, h('textarea', {name: 'stage_description', 'data-editor': ''}))),
  );
}

// A fresh page, with dag.js loaded in it (and editor-glue.js when `glue` is set).
// `room` is the width of the drawing's column, `tall` its height (0: not known) and `wide` whether
// the page is the two-column one (1280 px and more).
// `count` is how many of the four stages the page has; `effects` makes it the stage page, whose
// graph region holds the list `data-effects` and whose only stage has its "✕" drawn disabled.
async function load({glue = false, room = 600, tall = 0, wide = true, count = STAGES.length, effects = false} = {}) {
  doc.body.replaceChildren();
  doc.head.replaceChildren();
  doc.listeners = {};
  doc.activeElement = null;
  doc.point = null;
  const stages = STAGES.slice(0, count);
  const named = stages.map(({key, name}) => ({key, name}));
  const cards = [...stages.map(s => card(s, stages.filter(o => o !== s))), card({key: 'new', name: '', needs: []}, stages)];
  const edges = stages.flatMap(s => s.needs.map(n => `${s.key}:${n}`));
  const list = () => (effects ? [h('ul', {'data-effects': ''})] : []);
  if (effects && count === 1) cards[0].querySelector('button[value=remove]').disabled = true;
  const drawing = h('div', {}, picture({nodes: named, edges}), ...list());
  const toast = h('div', {'data-toast': ''});
  const dropButton = h('button', {type: 'button', name: 'remove_need', hidden: true});
  const addButton = h('button', {type: 'button', name: 'add_stage', hidden: true});
  const save = h('button', {type: 'submit'});
  const cancel = h('a', {'data-cancel': '', href: '/workflows'});
  const form = h('form', {'data-draft': '', action: '/workflows/onboarding'},
    h('input', {type: 'hidden', name: 'hash', value: 'h1'}), h('input', {type: 'hidden', name: 'needs_present', value: '1'}),
    h('input', {type: 'text', name: 'name', value: 'Onboarding'}),
    toast, dropButton, addButton, drawing, h('ol', {}, ...cards), save, cancel);
  doc.body.append(h('main', {}, form));

  const posts = [];
  hooks.parse = html => { const draft = JSON.parse(html); return draft.errors ? [h('p', {role: 'alert'}, draft.errors[0])] : [picture(draft), ...list()]; };
  const timers = [];
  let ids = 0;
  const win = {listeners: {}, addEventListener(t, f) { (this.listeners[t] ??= []).push(f); }, NotedEditor: null};
  const mounts = [];
  win.NotedEditor = {mount(text, options) { mounts.push({text, ...options}); return {focus() {}, setVim() {}, destroy() {}}; }};
  class FormData {
    constructor(f) { this.pairs = f.elements.filter(e => e.name && !e.disabled && (!['checkbox', 'radio'].includes(e.type) || e.checked)).map(e => [e.name, e.value]); }
    [Symbol.iterator]() { return this.pairs[Symbol.iterator](); }
  }
  let mode = 'ok';
  const fetchStub = async (url, init) => {
    const body = init.body;
    posts.push({url, body});
    if (mode === 'reject') throw Error('offline');
    if (mode === '500') return {status: 500, text: async () => '<p>broken</p>'};
    if (mode === '422') return {status: 422, text: async () => JSON.stringify({errors: ['a name is too long']})};
    const keys = body.getAll('stage_key');
    const names = body.getAll('stage_name');
    const nodes = keys.map((key, i) => ({key, name: names[i].trim()})).filter(s => s.name);
    const kept = new Set(nodes.map(s => s.key));
    const edges = body.getAll('need').filter(v => v.split(':').every(k => kept.has(k)));
    return {status: 200, text: async () => JSON.stringify({nodes, edges})};
  };
  const common = {
    document: doc, window: win, fetch: fetchStub, FormData, URLSearchParams, AbortController,
    setTimeout: (fn, delay) => { timers.push({id: ++ids, fn, delay}); return ids; },
    clearTimeout: id => { const at = timers.findIndex(t => t.id === id); if (at >= 0) timers.splice(at, 1); },
    getComputedStyle: () => ({paddingLeft: '0px', paddingRight: '0px'}),
    matchMedia: () => ({matches: wide, addEventListener() {}}),
    localStorage: {getItem: () => null, setItem() {}}, performance: {getEntriesByType: () => []},
    HTMLSelectElement: Select, HTMLTextAreaElement: TextArea, HTMLInputElement: Input, HTMLElement: El,
    queueMicrotask, CSSStyleSheet: class { replaceSync() {} },
  };
  form.clientWidth = Math.max(1000, room); drawing.clientWidth = room; drawing.clientHeight = tall;
  doc.head.append = function (...kids) { El.prototype.append.apply(this, kids); for (const k of kids) if (k.localName === 'script') queueMicrotask(() => k.onload?.()); };
  const run = source => new Function(...Object.keys(common), source)(...Object.values(common));
  run(dagSource);
  if (glue) { run(glueSource); await settle(); }
  const flush = async () => {
    for (let round = 0; round < 6 && timers.length; round += 1) {
      for (const t of timers.splice(0)) await t.fn();
      await settle();
    }
  };
  const fire = (type, target, extra = {}) => {
    const event = {
      type, target, defaultPrevented: false, stopped: false, isTrusted: true, button: 0, key: '',
      preventDefault() { this.defaultPrevented = true; }, stopPropagation() { this.stopped = true; }, ...extra,
    };
    for (let n = target; n && !event.stopped; n = n.parentElement) for (const f of [...(n.listeners[type] ?? [])]) f(event);
    if (!event.stopped) for (const f of [...(doc.listeners[type] ?? [])]) f(event);
    return event;
  };
  const q = sel => form.querySelector(sel);
  const node = key => drawing.querySelector(`[data-dag-node=${key}]`);
  const port = key => drawing.querySelector(`[data-dag-port=${key}]`);
  const box = value => form.all('input[name=need]').find(b => b.value === value);
  const cardOf = key => form.all('input[name=stage_key]').find(i => i.value === key).closest('li');
  const drag = (from, over) => {
    drawing.querySelector('[data-dag]').box = {left: 0, top: 0, width: 700, height: 96};
    fire('pointerdown', port(from), {clientX: 10, clientY: 10});
    fire('pointermove', doc, {clientX: 60, clientY: 40});
    const line = drawing.querySelector('line');
    doc.point = over;
    fire('pointerup', doc, {clientX: 80, clientY: 40});
    return line;
  };
  const setMode = next => { mode = next; };
  return {form, drawing, toast, dropButton, addButton, save, cancel, posts, timers, mounts, win, flush, fire, q, node, port, box, cardOf, drag, setMode};
}
const settle = () => new Promise(resolve => setImmediate(resolve));
const state = env => env.form.all('input[name=need]').filter(b => b.checked).map(b => b.value).sort();

(async () => {
  // Every node and every line can be reached from the keyboard, again after each redraw.
  {
    const env = await load();
    const nodes = env.drawing.querySelectorAll('[data-dag-node]');
    check('every node has a tab stop, a role and a name', nodes.length === 4 && nodes.every(n => n.getAttribute('tabindex') === '0' && n.getAttribute('role') === 'button' && n.getAttribute('aria-label')), nodes.map(n => [...n.attrs]));
    const edges = env.drawing.querySelectorAll('[data-dag-edge]');
    check('every line can be chosen and has a wide twin to hit', edges.length === 3 && edges.every(e => e.getAttribute('role') === 'button' && e.getAttribute('tabindex') === '-1' && e.nextElementSibling.getAttribute('stroke-width') === '14' && !e.nextElementSibling.hasAttribute('data-dag-edge')), edges.length);
    check('the buttons that need the script show once it runs', !env.addButton.hidden && env.dropButton.hidden, [env.addButton.hidden, env.dropButton.hidden]);
    env.box('docs:okta').checked = true;
    env.fire('change', env.box('docs:okta'));
    await env.flush();
    const again = env.drawing.querySelectorAll('[data-dag-node]');
    check('a redrawn picture has its tab stops too', again.length === 4 && again.every(n => n.getAttribute('tabindex') === '0') && !!env.drawing.querySelector('[data-dag-edge="docs:okta"]'), again.length);
  }

  // The picture (700 by 96) is shrunk to a column that is narrower, drawn up to 1.5 times its size
  // in a column that has the room on the two-column page, and left alone elsewhere.
  {
    const sizes = async options => {
      const env = await load(options);
      const read = () => ['viewBox', 'width', 'height'].map(n => env.drawing.querySelector('[data-dag]').getAttribute(n));
      return {env, read};
    };
    const show = values => JSON.stringify(values);
    let {env, read} = await sizes({room: 600});
    check('a picture wider than its column is shrunk to it', show(read()) === show(['0 0 700 96', null, null]), read());
    ({env, read} = await sizes({room: 875}));
    check('a column with room draws it larger, in its own units', show(read()) === show(['0 0 700 96', '875', '120']), read());
    env.box('docs:okta').checked = true;
    env.fire('change', env.box('docs:okta'));
    await env.flush();
    check('a redrawn picture is fitted again', show(read()) === show(['0 0 700 96', '875', '120']), read());
    ({env, read} = await sizes({room: 3000}));
    check('it grows to 1.5 times and no more', show(read()) === show(['0 0 700 96', '1050', '144']), read());
    ({env, read} = await sizes({room: 1000, tall: 120}));
    check('it never grows taller than its column', show(read()) === show(['0 0 700 96', '875', '120']), read());
    ({env, read} = await sizes({room: 1000, wide: false}));
    check('on a page of one column it keeps its own size', show(read()) === show([null, '700', '96']), read());
    ({env, read} = await sizes({room: 704, wide: true}));
    check('a gain under two percent keeps the own size', show(read()) === show([null, '700', '96']), read());
  }

  // A drop that would make a cycle is refused before anything is drawn.
  {
    const env = await load();
    const before = state(env);
    const line = env.drag('mail', env.node('okta'));
    await env.flush();
    check('the drag drew a line while it ran', !!line, null);
    check('a drop that closes a cycle changes no need', JSON.stringify(state(env)) === JSON.stringify(before), state(env));
    check('it draws nothing: no preview request, no data-unsaved, no line left', env.posts.length === 0 && !env.form.hasAttribute('data-unsaved') && !env.drawing.querySelector('line') && !env.drawing.querySelector('[data-dag-edge="okta:mail"]'), [env.posts.length, env.form.hasAttribute('data-unsaved')]);
    check('and says why, naming both stages', /Request Okta cannot need Send mail/.test(env.toast.textContent) && /already depends/.test(env.toast.textContent), env.toast.textContent);
  }
  {
    const env = await load();
    env.drag('okta', env.node('slurm'));
    await env.flush();
    check('a drop on a need that is there says so and changes nothing', /already needs/.test(env.toast.textContent) && env.posts.length === 0 && !env.form.hasAttribute('data-unsaved'), env.toast.textContent);
  }
  {
    const env = await load();
    env.drag('okta', env.node('docs'));
    check('a drop on another node ticks that node\'s need box', env.box('docs:okta').checked, state(env));
    check('it marks the form unsaved at once', env.form.hasAttribute('data-unsaved'), null);
    await env.flush();
    check('and the preview route draws the draft once, with the whole form', env.posts.length === 1 && env.posts[0].url === '/workflows/onboarding/preview' && env.posts[0].body.getAll('need').includes('docs:okta') && env.posts[0].body.get('hash') === 'h1' && env.posts[0].body.get('needs_present') === '1', env.posts.map(p => [p.url, p.body.toString()]));
    check('the new line is drawn from the answer', !!env.drawing.querySelector('[data-dag-edge="docs:okta"]'), null);
  }
  {
    const env = await load();
    env.drag('okta', null);
    check('a drop on nothing at all adds no stage', env.form.all('input[name=stage_key]').length === 5 && env.posts.length === 0, env.form.all('input[name=stage_key]').length);
  }
  {
    const env = await load();
    env.drag('okta', env.drawing.querySelector('[data-dag]'));
    const keys = env.form.all('input[name=stage_key]').map(i => i.value);
    check('a drop on empty space adds a stage that needs the one dragged from', keys.join() === 'okta,slurm,mail,docs,new-1,new' && env.box('new-1:okta').checked, keys);
    const added = env.cardOf('new-1');
    check('its name is "New stage" and has the focus, the card is scrolled into view', added.querySelector('[name=stage_name]').value === 'New stage' && doc.activeElement === added.querySelector('[name=stage_name]') && added.scrolled === 1, null);
    check('the new stage is a card made by the script, with its own chips', added.all('input[name=need]').length === 4 && env.form.hasAttribute('data-unsaved'), added.all('input[name=need]').map(b => b.value));
    await env.flush();
    check('the preview shows the new stage', !!env.node('new-1') && !!env.drawing.querySelector('[data-dag-edge="new-1:okta"]'), null);
  }

  // The keyboard: Enter on a node, Delete on a chosen line.
  {
    const env = await load();
    const target = env.node('slurm');
    const event = env.fire('keydown', target, {key: 'Enter'});
    check('Enter on a node selects its card, scrolls it into view and focuses its name', event.defaultPrevented && env.cardOf('slurm').getAttribute('aria-current') === 'true' && env.cardOf('slurm').scrolled === 1 && doc.activeElement === env.cardOf('slurm').querySelector('[name=stage_name]') && target.getAttribute('aria-current') === 'true' && !env.cardOf('okta').hasAttribute('aria-current'), null);
  }
  {
    const env = await load();
    const edge = env.drawing.querySelector('[data-dag-edge="mail:slurm"]');
    env.fire('click', edge);
    check('a click on a line chooses it and shows the remove button', edge.getAttribute('aria-current') === 'true' && !env.dropButton.hidden && doc.activeElement === edge, null);
    const wide = edge.nextElementSibling;
    env.fire('click', wide);
    check('a click on its wide twin chooses the same line', edge.getAttribute('aria-current') === 'true', null);
    const other = env.fire('keydown', edge, {key: 'a'});
    check('other keys leave the line alone', !other.defaultPrevented && env.box('mail:slurm').checked, null);
    const event = env.fire('keydown', edge, {key: 'Delete'});
    check('Delete removes the chosen line by unticking its need', event.defaultPrevented && !env.box('mail:slurm').checked && env.box('mail:okta').checked, state(env));
    check('it marks the form unsaved before the picture answers', env.form.hasAttribute('data-unsaved') && env.posts.length === 0, null);
    await env.flush();
    check('the picture is drawn again without that line, and the node after it has the focus', !env.drawing.querySelector('[data-dag-edge="mail:slurm"]') && doc.activeElement === env.node('mail') && env.dropButton.hidden, doc.activeElement?.attrs);
  }
  {
    const env = await load();
    env.fire('click', env.drawing.querySelector('[data-dag-edge="slurm:okta"]'));
    env.fire('click', env.dropButton);
    check('the remove button does what Delete does', !env.box('slurm:okta').checked && env.form.hasAttribute('data-unsaved'), null);
  }
  {
    const env = await load();
    env.fire('click', env.drawing.querySelector('[data-dag-edge="slurm:okta"]'));
    env.fire('keydown', env.drawing, {key: 'Escape', target: env.drawing});
    check('Escape lets go of a chosen line and removes nothing', env.box('slurm:okta').checked && env.dropButton.hidden && !env.form.hasAttribute('data-unsaved'), null);
  }

  // A draw that fails leaves the older picture. It says so, and nothing in it can be chosen or
  // dragged from until a draw succeeds; the draft in the form is kept all the while.
  for (const failure of ['reject', '500']) {
    const env = await load();
    const line = env.drawing.querySelector('[data-dag-edge="mail:slurm"]');
    env.fire('click', line);
    check(`(${failure}) a line is chosen before the failure`, line.getAttribute('aria-current') === 'true' && !env.dropButton.hidden, null);
    env.setMode(failure);
    env.box('slurm:okta').checked = false;
    env.fire('change', env.box('slurm:okta'));
    await env.flush();
    check(`(${failure}) the draft stays and the toast says the graph was not updated`, env.form.hasAttribute('data-unsaved') && !env.box('slurm:okta').checked && /not updated/.test(env.toast.textContent), env.toast.textContent);
    check(`(${failure}) the old picture stays, marked as out of date`, env.drawing.getAttribute('aria-busy') === 'true' && !!env.drawing.querySelector('[data-dag-edge="slurm:okta"]'), null);
    check(`(${failure}) the chosen line is let go`, !line.hasAttribute('aria-current') && env.dropButton.hidden, null);
    env.fire('click', line);
    check(`(${failure}) a line of it cannot be chosen`, !line.hasAttribute('aria-current') && env.dropButton.hidden, null);
    const gone = env.fire('keydown', line, {key: 'Delete'});
    check(`(${failure}) Delete on it removes nothing`, !gone.defaultPrevented && env.box('mail:slurm').checked, null);
    const asked = env.posts.length;
    const started = env.drag('okta', env.node('docs'));
    await env.flush();
    check(`(${failure}) a drag from one of its ports does not start`, !started && !env.box('docs:okta').checked && env.posts.length === asked, [!!started, env.posts.length, asked]);
    env.setMode('ok');
    env.box('docs:okta').checked = true;
    env.fire('change', env.box('docs:okta'));
    await env.flush();
    check(`(${failure}) a draw that succeeds drops the mark and shows the draft`, !env.drawing.hasAttribute('aria-busy') && !env.drawing.querySelector('[data-dag-edge="slurm:okta"]') && !!env.drawing.querySelector('[data-dag-edge="docs:okta"]'), null);
    const fresh = env.drawing.querySelector('[data-dag-edge="mail:slurm"]');
    env.fire('click', fresh);
    check(`(${failure}) and its lines can be chosen again`, fresh.getAttribute('aria-current') === 'true', null);
  }

  // The row buttons edit the draft, as the lines do.
  {
    const env = await load();
    const down = env.cardOf('okta').querySelector('button[value=down]');
    const event = env.fire('click', down);
    const keys = env.form.all('input[name=stage_key]').map(i => i.value);
    check('a row button moves the card and posts nothing by itself', event.defaultPrevented && keys.join() === 'slurm,okta,mail,docs,new' && env.form.hasAttribute('data-unsaved'), keys);
    check('the titles follow the order, and the ends cannot move further', env.cardOf('okta').querySelector('strong').textContent === 'Stage 2' && env.cardOf('slurm').querySelector('button[value=up]').disabled === true, null);
    const gone = env.fire('click', env.cardOf('mail').querySelector('button[value=remove]'));
    const hidden = env.cardOf('mail');
    check('a remove on a stored stage empties its row and hides it', gone.defaultPrevented && hidden.hidden && hidden.querySelector('[name=stage_name]').value === '' && hidden.all('input[name=need]').every(b => !b.checked), null);
    await env.flush();
    check('the draft goes to the preview route and the stage is gone from the picture', env.posts.length === 1 && !env.node('mail') && env.posts[0].body.getAll('need').every(v => !v.startsWith('mail:')), env.posts.length);
  }

  // The stage page (its graph region holds `data-effects`) keeps the only stage's "✕" off through every
  // redraw of the cards; the Workflows page has no such rule and its "✕" stays on.
  {
    const env = await load({count: 1, effects: true});
    const remove = key => env.cardOf(key).querySelector('button[value=remove]');
    check('(stage page) the only stage\'s ✕ is drawn disabled', remove('okta').disabled === true, null);
    const name = env.cardOf('okta').querySelector('[name=stage_name]');
    name.value = 'Request Okta now';
    env.fire('input', name);
    check('(stage page) typing a name leaves it disabled, and the arrows too', remove('okta').disabled === true && env.cardOf('okta').querySelector('button[value=up]').disabled === true && env.cardOf('okta').querySelector('button[value=down]').disabled === true, null);
    env.fire('click', env.addButton);
    await env.flush();
    check('(stage page) a second stage enables the ✕ of both', env.cardOf('new-1') && remove('okta').disabled === false && remove('new-1').disabled === false, env.form.all('input[name=stage_key]').map(i => i.value));
    env.fire('click', remove('new-1'));
    await env.flush();
    check('(stage page) with one stage left again its ✕ is disabled', remove('okta').disabled === true, null);
    name.value = '';
    env.fire('input', name);
    check('(stage page) a card with no name is not a stage: its ✕ is not held off', remove('okta').disabled === false, null);
  }
  {
    // A refused preview (422) draws only its errors where the graph and `data-effects` were: the page is still
    // the stage page, so the only stage's ✕ stays off while the user types on.
    const env = await load({count: 1, effects: true});
    const remove = key => env.cardOf(key).querySelector('button[value=remove]');
    env.setMode('422');
    const name = env.cardOf('okta').querySelector('[name=stage_name]');
    name.value = 'Request Okta, and a name that is too long';
    env.fire('input', name);
    await env.flush();
    check('(stage page) a 422 answer replaced the graph region and its list', env.posts.length >= 1 && !env.drawing.querySelector('[data-effects]') && !!env.drawing.querySelector('[role=alert]'), env.posts.length);
    name.value = 'Request Okta, shorter';
    env.fire('input', name);
    check('(stage page) after a 422 answer typing still leaves the only stage\'s ✕ disabled', remove('okta').disabled === true, null);
    env.setMode('ok');
  }
  {
    const env = await load({count: 2, effects: true});
    const remove = key => env.cardOf(key).querySelector('button[value=remove]');
    check('(stage page) two stages: both ✕ are enabled', remove('okta').disabled === false && remove('slurm').disabled === false, null);
    env.fire('click', remove('okta'));
    check('(stage page) removing a stored stage leaves the other with its ✕ disabled', env.cardOf('okta').hidden && remove('slurm').disabled === true, null);
  }
  {
    const env = await load({count: 1});
    const remove = env.cardOf('okta').querySelector('button[value=remove]');
    const name = env.cardOf('okta').querySelector('[name=stage_name]');
    name.value = 'Request Okta now';
    env.fire('input', name);
    check('(Workflows page) the only stage\'s ✕ is not disabled by the script, the toast says why a remove does nothing', remove.disabled === false, null);
    env.fire('click', remove);
    check('(Workflows page) a remove of the only stage is refused with the toast', /at least one stage/.test(env.toast.textContent) && !env.cardOf('okta').hidden, env.toast.textContent);
  }

  // The editor's own keys, which act on the whole form.
  {
    const env = await load({glue: true});
    check('the editor script mounted a rich editor on the description', env.mounts.length === 5, env.mounts.length);
    const one = env.mounts[0];
    one.onSave();
    check(':w submits the whole form through its Save button', env.form.submitted?.length === 1 && env.form.submitted[0] === env.save, env.form.submitted?.length);
    check(':q leaves through Cancel when nothing changed', one.onQuit(false) === undefined && env.cancel.clicks === 1, env.cancel.clicks);
    env.drawing.querySelector('[data-dag-edge="mail:slurm"]');
    env.fire('click', env.drawing.querySelector('[data-dag-edge="mail:slurm"]'));
    env.fire('keydown', env.drawing.querySelector('[data-dag-edge="mail:slurm"]'), {key: 'Delete'});
    check(':q is refused when only the graph changed (data-unsaved)', one.onQuit(false) === false && env.cancel.clicks === 1 && env.form.hasAttribute('data-unsaved'), env.cancel.clicks);
    env.form.removeAttribute('data-unsaved');
    check(':q is refused for a changed field too (the need box differs from its default)', one.onQuit(false) === false && env.cancel.clicks === 1, env.cancel.clicks);
    check(':q! leaves through Cancel and throws the draft away', one.onQuit(true) === undefined && env.cancel.clicks === 2, env.cancel.clicks);
    check('Cancel is outside every pop-over, inside the form', env.form.contains(env.cancel) && !env.cancel.closest('[data-pop]'), null);
  }
  {
    // A reorder changes no field from its default: only the form's own mark says the draft changed.
    const env = await load({glue: true});
    env.fire('click', env.cardOf('okta').querySelector('button[value=down]'));
    const unchanged = env.form.elements.every(e => e.value === e.defaultValue && e.checked === e.defaultChecked);
    check('a reorder leaves every field at its default', unchanged, null);
    check(':q is refused when only the order changed, by data-unsaved alone', env.mounts[0].onQuit(false) === false && env.cancel.clicks === 0 && env.form.hasAttribute('data-unsaved'), env.cancel.clicks);
  }

  if (failures.length) { console.log(failures.join('\n')); process.exit(1); }
  console.log('model ok');
  process.exit(0);
})().catch(error => { console.log(error.stack || String(error)); process.exit(1); });
"####;

#[test]
#[ignore = "needs Node; the report shows the run"]
fn dag_js_and_the_editor_keys_keep_their_rules_in_a_model_of_the_dom() {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let assets = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets");
    let mut node = Command::new("node")
        .arg("-")
        .env("DAG_JS", assets.join("js/dag.js"))
        .env("GLUE_JS", assets.join("editor-glue.js"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    node.stdin
        .take()
        .unwrap()
        .write_all(DAG_MODEL.as_bytes())
        .unwrap();
    let out = node.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}
