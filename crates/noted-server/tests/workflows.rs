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
    let page = b.get("/workflows?name=Fresh").await;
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

fn installed(b: &Browser, slug: &str) -> (noted_core::Workflow, Hash) {
    ops::load_workflow(&b.store, slug).unwrap().unwrap()
}
fn draft_form(page: &Document) -> Form {
    Form::read(page.select("main"), "button[type=submit]")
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
    assert!(!page.select("[data-preview],[data-editor-preview]").exists());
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

// The controls are underneath the row, but their native HTML form owner is the stage-action form.
fn stage_form(page: &Document, row: usize, action: &str, needs: &[usize]) -> Form {
    let owner = format!("stage-options-{row}");
    let form = page.select(&format!("form#{owner}"));
    let button = page.select(&format!(
        "button[form={owner}][value={action}]:not([disabled])"
    ));
    assert!(button.exists());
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
    for need in needs {
        let checkbox = page.select(&format!("input[form={owner}][name=need][value='{need}']"));
        assert!(checkbox.exists());
        fields.push(("need".into(), need.to_string()));
    }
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
    let options = fresh.select("#stage-options-1 select[form=stage-options-1][name=hash] option");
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
    for key in ["stage_id", "stage_name", "stage_description"] {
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
