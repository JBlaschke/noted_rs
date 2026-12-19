use noted_server as server;
pub mod dashboard_forms;
use axum::{
    body::Body,
    http::{Request, header},
};
use dashboard_forms::{Browser, Form, text};
use dom_query::Document;
use noted_core::{DocPath, Expect, Hash, Index, ItemId, Kind, Stage, Store, limits, ops};
use noted_server::pages::stages::StageAnswer;
use std::{collections::BTreeMap, fs, path::Path};
use tower::ServiceExt;

const T1: &str = "01M8RQKSEG0000000000000002";
const T3: &str = "01M8RQKVD00000000000000004";
const T5: &str = "01M8RQKXBG0000000000000006";

fn copy_dir(src: &Path, dest: &Path) {
    fs::create_dir_all(dest).unwrap();
    for entry in src.read_dir().unwrap() {
        let entry = entry.unwrap();
        let target = dest.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

struct Fixture {
    _temp: tempfile::TempDir,
    store: Store,
    app: axum::Router,
    cookie: String,
}

impl Fixture {
    async fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        copy_dir(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/store-v12"),
            temp.path(),
        );
        let store = Store::open(temp.path()).unwrap();
        let state = server::AppState::new(&server::ServeConfig {
            store: store.clone(),
            bind: "127.0.0.1:0".into(),
            config: Default::default(),
            allow_hosts: vec![],
            open_browser: false,
        })
        .unwrap();
        let app = server::router(state);
        let res = app
            .clone()
            .oneshot(
                Request::get("/items?kind=todo&state=open&sort=due")
                    .header("host", "localhost")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), 200);
        let cookie = res.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned();
        Self {
            _temp: temp,
            store,
            app,
            cookie,
        }
    }
    async fn get(&self, url: &str) -> Document {
        let res = self
            .app
            .clone()
            .oneshot(
                Request::get(url.split('#').next().unwrap())
                    .header("host", "localhost")
                    .header("cookie", &self.cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), 200);
        Document::from(text(res).await)
    }
    async fn post(&self, form: &Form, expected: u16) -> Document {
        self.post_accept(form, expected, "text/html").await
    }
    async fn post_accept(&self, form: &Form, expected: u16, accept: &str) -> Document {
        let body = url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs(&form.fields)
            .finish();
        let res = self
            .app
            .clone()
            .oneshot(
                Request::post(&form.action)
                    .header("accept", accept)
                    .header("host", "localhost")
                    .header("origin", "http://localhost")
                    .header("content-type", "application/x-www-form-urlencoded")
                    .header("cookie", &self.cookie)
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), expected);
        Document::from(text(res).await)
    }
    fn index(&self) -> Index {
        Index::build(&self.store).unwrap()
    }
    fn move_under(&self, child: &str, parent: &str) {
        let id = child.parse().unwrap();
        let hash = ops::load_item(&self.store, &id).unwrap().1;
        ops::move_item(
            &self.store,
            &self.index(),
            &id,
            ops::Placement::Last(Some(parent.parse().unwrap())),
            Expect::Hash(hash),
            "fixture",
        )
        .unwrap();
    }
    fn hand_edit(&self, id: &str, edit: impl FnOnce(&mut noted_core::Item)) {
        let (mut item, _) = ops::load_item(&self.store, &id.parse().unwrap()).unwrap();
        edit(&mut item);
        fs::write(
            self.store.dir().join(format!("items/{id}.md")),
            item.to_bytes(),
        )
        .unwrap();
        self.store.reconcile().unwrap();
    }
}

fn baseline(store: &Store) -> (Vec<u8>, BTreeMap<DocPath, Vec<u8>>) {
    let docs = store
        .list()
        .unwrap()
        .into_iter()
        .map(|(p, _)| {
            let bytes = fs::read(store.dir().join(p.as_str())).unwrap();
            (p, bytes)
        })
        .collect();
    (
        fs::read(store.dir().join(".noted/changes.jsonl")).unwrap(),
        docs,
    )
}

fn relation_href(page: &Document, region: &str, target: &str, name: &str) -> String {
    let link = page.select(&format!("[data-tracker] {region} a[href='{target}']"));
    assert_eq!(link.length(), 1);
    let label = link
        .attr("aria-label")
        .map_or_else(|| link.text().to_string(), |s| s.to_string());
    assert_eq!(label, name);
    link.attr("href").unwrap().to_string()
}

#[tokio::test]
async fn native_tracker_links_project_own_progress_and_write_nothing() {
    let f = Fixture::new().await;
    let parent = format!("/items/{T1}");
    let child = format!("/items/{T5}");
    assert!(f.get(&child).await.select("[data-tracker]:empty").exists());
    f.move_under(T5, T1);
    for (stage_count, state, progress) in [
        (1, "Not started", "0/1"),
        (0, "Done", "0/0"),
        (0, "Cancelled", "0/0"),
    ] {
        if stage_count == 0 {
            f.hand_edit(T5, |item| {
                let todo = item.todo.as_mut().unwrap();
                todo.stages.clear();
                if state == "Cancelled" {
                    todo.state = noted_core::TodoState::Cancelled;
                }
            });
        }
        let before = baseline(&f.store);
        for region in ["svg", "ul"] {
            let page = f.get(&parent).await;
            assert_eq!(page.select("[data-stage-row]").length(), 3);
            if stage_count == 1 {
                assert!(
                    page.select("[data-subtree-progress]")
                        .text()
                        .contains("1/4")
                );
            }
            let href = relation_href(
                &page,
                region,
                &child,
                &format!("Child: Renew the TLS certificate — {state} {progress}"),
            );
            let page = f.get(&href).await;
            assert_eq!(
                page.select("article[data-item]")
                    .attr("data-item")
                    .as_deref(),
                Some(T5)
            );
            assert_eq!(page.select("[data-stage-row]").length(), stage_count);
            if stage_count == 0 {
                assert!(page.select("svg text").text().contains("This todo"));
            }
            let href = relation_href(
                &page,
                region,
                &parent,
                "Parent: Onboard new user: A. Lovelace — In progress 1/3",
            );
            assert_eq!(
                f.get(&href)
                    .await
                    .select("article[data-item]")
                    .attr("data-item")
                    .as_deref(),
                Some(T1)
            );
        }
        assert_eq!(baseline(&f.store), before);
    }
}

#[tokio::test]
async fn tracker_eligibility_on_both_ends_uses_the_index_summary() {
    let f = Fixture::new().await;
    f.move_under(T5, T1);
    for kind in [Kind::Note, Kind::Todo] {
        f.hand_edit(T1, |item| {
            item.kind = kind;
            if kind == Kind::Todo {
                item.todo = None;
            }
        });
        let before = baseline(&f.store);
        let parent = f.get(&format!("/items/{T1}")).await;
        assert!(!parent.select("[data-tracker] a").exists());
        assert!(
            parent
                .select(&format!("#child-items a[href='/items/{T5}']"))
                .exists()
        );
        assert!(
            f.get(&format!("/items/{T5}"))
                .await
                .select("[data-tracker]:empty")
                .exists()
        );
        assert_eq!(baseline(&f.store), before);
    }
}

#[tokio::test]
async fn overflow_and_201_node_fallback_reach_the_omitted_child() {
    let f = Fixture::new().await;
    f.move_under(T5, T1);
    f.move_under(T1, T3);
    let mut last = None;
    for i in 0..limits::GRAPH_MAX_CHILDREN {
        last = Some(
            ops::create_item(
                &f.store,
                &f.index(),
                ops::NewItem {
                    kind: Kind::Todo,
                    title: format!("Child {i}"),
                    place: ops::Placement::Last(Some(T1.parse().unwrap())),
                    workflow: Some("simple".into()),
                    ..Default::default()
                },
                "fixture",
            )
            .unwrap()
            .0,
        );
    }
    let parent = format!("/items/{T1}");
    let omitted = format!("/items/{}", last.unwrap());
    for fallback in [false, true] {
        if fallback {
            f.hand_edit(T1, |item| {
                // 20 stages, 171 bends, eight children, overflow and parent.
                let mut stages: Vec<Stage> = Vec::new();
                for i in 0..20 {
                    let mut stage = Stage::new(&format!("Stage {i}"));
                    if i > 0 {
                        stage.needs.push(stages[i - 1].id.clone());
                    }
                    if i > 1 {
                        stage.needs.push(stages[0].id.clone());
                    }
                    stages.push(stage);
                }
                item.todo.as_mut().unwrap().stages = stages;
            });
        }
        let before = baseline(&f.store);
        let page = f.get(&parent).await;
        assert_eq!(page.select("[data-tracker] svg").exists(), !fallback);
        assert_eq!(
            page.select("[data-stage-row]").length(),
            if fallback { 20 } else { 3 }
        );
        assert_eq!(
            page.select("[data-tracker] ul li").length(),
            limits::GRAPH_MAX_CHILDREN + 2
        );
        assert!(
            !page
                .select(&format!("[data-tracker] a[href='{omitted}']"))
                .exists()
        );
        if fallback {
            assert!(
                page.select("[data-tracker]")
                    .text()
                    .contains("Too many dependencies to draw")
            );
        }
        let href = relation_href(
            &page,
            if fallback { "ul" } else { "svg" },
            &format!("{parent}#child-items"),
            "+1 more children",
        );
        let (_, fragment) = href.split_once('#').unwrap();
        let page = f.get(&href).await;
        let link = page.select(&format!(
            "#{fragment}[data-child-items] a[href='{omitted}']"
        ));
        let destination = f.get(&link.attr("href").unwrap()).await;
        assert_eq!(
            destination
                .select("[data-item]")
                .attr("data-item")
                .unwrap()
                .to_string(),
            last.unwrap().to_string()
        );
        assert!(
            destination
                .select(&format!("[data-tracker] svg a[href='{parent}']"))
                .exists()
        );
        assert_eq!(baseline(&f.store), before);
    }
}

#[tokio::test]
async fn dependency_edges_disclosures_and_versioned_locks() {
    let f = Fixture::new().await;
    let url = format!("/items/{T1}");
    let page = f.get(&url).await;
    assert!(page.select("#stage-s20002[open]").exists());
    assert_eq!(page.select("[data-stage-row][open]").length(), 1);
    assert!(page.select(&format!("marker[id='arrow-{T1}']")).exists());
    assert_eq!(page.select("path.tracker-edge").length(), 3);
    assert_eq!(page.select("path.tracker-edge.s-done").length(), 2);
    assert_eq!(
        page.select("svg a > rect.tracker-hit[height='44']")
            .length(),
        3
    );
    assert!(!page.select("[style],script:not([src])").exists());
    let stage_link = page
        .select(&format!("svg a[href='{url}?stage=s20003#stage-s20003']"))
        .attr("href")
        .unwrap();
    let page = f.get(&stage_link).await;
    assert!(
        page.select("#stage-s20003[open] [data-stage-summary] button[disabled]")
            .exists()
    );
    let row = page.select("#stage-s20003");
    assert!(
        row.select("summary")
            .text()
            .contains("waiting for Provision Slurm account")
    );
    let mut status = Form::read(row.clone(), "form:has(select) button");
    status.set("status", 0, "in_progress");
    let before = baseline(&f.store);
    assert!(
        f.post(&status, 422)
            .await
            .select("[role=alert]")
            .text()
            .contains("waits for Provision Slurm account")
    );
    let mut cycle = Form::read(page.select("#stage-s20001"), "button[value=needs]");
    cycle.fields.retain(|(k, v)| k != "need" || v == "s20002");
    assert!(
        f.post(&cycle, 422)
            .await
            .select("[role=alert]")
            .text()
            .contains("Request Okta PAM OPA -> Provision Slurm account -> Request Okta PAM OPA")
    );
    assert_eq!(baseline(&f.store), before);
    let mut needs = Form::read(row, "button[value=needs]");
    needs.fields.retain(|(k, v)| k != "need" || v == "s20001");
    f.post(&needs, 303).await;
    let page = f.get(&url).await;
    assert_eq!(
        page.select("#stage-s20003 input[name=need][checked]")
            .length(),
        1
    );
    assert!(
        !page
            .select("#stage-s20003 button[role=checkbox][disabled]")
            .exists()
    );
    let needs = Form::read(page.select("#stage-s20003"), "button[value=needs]");
    assert_eq!(needs.fields.iter().filter(|(k, _)| k == "need").count(), 2);
    f.post(&needs, 303).await;
    let page = f.get(&format!("/items/{T3}")).await;
    assert!(
        page.select("[data-tracker]")
            .text()
            .contains("Cycle: Reinstall needs Test")
    );
    let mut reset = Form::read(page.select("#stage-s40002"), "form:has(select) button");
    let before = baseline(&f.store);
    let advance = Form {
        action: format!("/items/{T3}/advance"),
        fields: reset.fields.clone(),
    };
    assert!(
        f.post(&advance, 422)
            .await
            .select("[role=alert]")
            .text()
            .contains("Reinstall waits for Test")
    );
    assert_eq!(baseline(&f.store), before);
    reset.set("status", 0, "not_started");
    f.post(&reset, 303).await;
    let (item, _) = ops::load_item(&f.store, &T3.parse().unwrap()).unwrap();
    assert_eq!(
        item.todo.unwrap().stage("s40002").unwrap().status,
        noted_core::StageStatus::NotStarted
    );
}

#[tokio::test]
async fn unavailable_current_item_keeps_the_native_note_draft() {
    let f = Fixture::new().await;
    f.hand_edit(T1, |item| {
        item.todo.as_mut().unwrap().stages[0].note = Some("A\0B".into())
    });
    let page = f.get(&format!("/items/{T1}/stages/s20001/text")).await;
    let mut form = Form::read(page.select("main"), "button");
    let draft = "\nunsaved Δ \\q <&>\n";
    form.set("text", 0, draft);
    for bytes in [
        b"+++\ninvalid TOML\n+++".to_vec(),
        vec![b'x'; limits::MAX_DOC_BYTES as usize + 1],
    ] {
        fs::write(f.store.dir().join(format!("items/{T1}.md")), bytes).unwrap();
        f.store.reconcile().unwrap();
        let before = baseline(&f.store);
        let stale = f.post(&form, 409).await;
        let held = stale.select("form[data-unsaved]");
        assert!(
            stale
                .select("main")
                .text()
                .contains("current item is unavailable")
        );
        assert_eq!(held.select("textarea").text().as_ref(), draft);
        assert!(held.select("input[name=escaped_text][value=true]").exists());
        assert!(held.select("button[disabled]").exists());
        assert!(!held.select("input[name=hash]").exists());
        assert_eq!(before, baseline(&f.store));
    }
}

#[tokio::test]
async fn surviving_stage_keeps_its_footnote_after_reorder_and_removal() {
    let f = Fixture::new().await;
    let path = format!("/items/{T1}");
    f.hand_edit(T1, |item| {
        for stage in &mut item.todo.as_mut().unwrap().stages {
            stage.note = Some(format!("see[^1]\n\n[^1]: {} detail", stage.name));
        }
    });
    let target = |page: &Document| {
        page.select("#stage-s20002 .markdown sup a")
            .attr("href")
            .unwrap()
            .to_string()
    };
    let expected = target(&f.get(&path).await);
    for action in ["up", "remove"] {
        let id = if action == "up" { "s20002" } else { "s20001" };
        let page = f.get(&path).await;
        let form = Form::read(
            page.select(&format!("#stage-{id}")),
            &format!("button[value={action}]"),
        );
        f.post(&form, 303).await;
        let page = f.get(&path).await;
        assert_eq!(target(&page), expected);
        assert_eq!(page.select(&expected).length(), 1);
        assert!(
            page.select(&expected)
                .text()
                .contains("Provision Slurm account detail")
        );
    }
}

#[tokio::test]
async fn embedded_stale_review_has_one_action_and_disjoint_markdown_targets() {
    let f = Fixture::new().await;
    let url = format!("/items/{T1}");
    let page = f.get(&url).await;
    let form = Form::read(page.select("#stage-s20001"), "form:has(select) button");
    let note = "ref[^1]\n\n[^1]: current note";
    f.hand_edit(T1, |item| {
        item.body = note.into();
        item.todo.as_mut().unwrap().stages[0].note = Some(note.into());
        item.resources[0].note = Some(note.into());
    });
    let before = baseline(&f.store);
    let live = f.get(&url).await;
    let response = f.post_accept(&form, 409, "application/json").await;
    let review = response.select("main");
    assert_eq!(review.select("form").length(), 1);
    assert!(
        !review
            .select("[data-tracker], [data-stage-row], [data-stage-controls]")
            .exists()
    );
    assert!(review.text().contains("Request Okta PAM OPA"));
    assert_eq!(review.select("sup a").length(), 3);
    for link in review.select("sup a").iter() {
        let href = link.attr("href").unwrap();
        assert_eq!(review.select(&href).length(), 1);
        assert!(!live.select(&href).exists());
    }
    assert_eq!(baseline(&f.store), before);
}

#[tokio::test]
async fn retry_versions_follow_the_review_and_not_the_sibling_form() {
    let f = Fixture::new().await;
    let url = format!("/items/{T1}");
    let original = f.get(&url).await;
    let mut sibling = Form::read(original.select("#stage-s20001"), "button[value=rename]");
    sibling.set("text", 0, "independent draft");
    let mut status = Form::read(original.select("#stage-s20002"), "form:has(select) button");
    status.set("status", 0, "blocked");
    let mut retry = status;
    for (row, name) in [("s20003", "external third"), ("s20001", "external first")] {
        let page = f.get(&url).await;
        let mut edit = Form::read(
            page.select(&format!("#stage-{row}")),
            "button[value=rename]",
        );
        edit.set("text", 0, name);
        f.post(&edit, 303).await;
        let before = baseline(&f.store);
        let review = f.post_accept(&retry, 409, "application/json").await;
        let form = review.select("main form[data-unsaved]");
        assert_eq!(form.length(), 1);
        assert!(form.select("a[href='#stage-s20002']").exists());
        assert!(form.select("input[name=status][value=blocked]").exists());
        assert_eq!(
            form.select("input[name=hash]")
                .attr("value")
                .unwrap()
                .as_ref(),
            ops::load_item(&f.store, &T1.parse().unwrap())
                .unwrap()
                .1
                .to_string()
        );
        retry = Form::read(review.select("main"), "button");
        assert_eq!(baseline(&f.store), before);
    }
    f.post_accept(&retry, 200, "application/json").await;
    let before = baseline(&f.store);
    let rejected = f.post(&sibling, 409).await;
    assert!(
        rejected
            .select("[data-unsaved] input[value='independent draft']")
            .exists()
    );
    let current = f.get(&url).await;
    assert_eq!(
        current
            .select("#stage-s20001 summary strong")
            .text()
            .as_ref(),
        "external first"
    );
    assert!(
        current
            .select("#stage-s20002 option[value=blocked][selected]")
            .exists()
    );
    assert_eq!(baseline(&f.store), before);
}

#[tokio::test]
async fn plain_stage_text_round_trip_and_rejected_drafts() {
    let f = Fixture::new().await;
    let item = format!("/items/{T1}");
    let path = format!("{item}/stages/s20001/text");
    let page = f.get(&path).await;
    let textarea = page.select("textarea[data-editor][name=text][rows='8']");
    assert_eq!(
        textarea.attr("data-preview").unwrap().as_ref(),
        format!("/preview?item={T1}")
    );
    assert!(textarea.text().contains("printf approved"));
    assert!(page.select("script[src='/static/editor-glue.js']").exists());
    let cancel = format!("{item}?stage=s20001#stage-s20001");
    assert_eq!(
        page.select("a[data-cancel]").attr("href").unwrap().as_ref(),
        cancel
    );
    let mut note = Form::read(page.select("main"), "button");
    let input = format!(
        "[known](noted:{T5}) and [gone](noted:01M8RQKXBG0000000000000099)\n\n```sh\nprintf 'hello'\n```\n"
    );
    note.set("text", 0, &input.replace('\n', "\r\n"));
    f.post(&note, 303).await;
    let page = f.get(&item).await;
    let markdown = page.select("#stage-s20001 > .markdown");
    assert!(markdown.select("pre.syn-code code span").exists());
    assert_eq!(markdown.select("code").text().as_ref(), "printf 'hello'\n");
    assert!(markdown.select(&format!("a[href='/items/{T5}']")).exists());
    assert_eq!(markdown.select("a.broken").text().as_ref(), "gone");
    let draft = "\nΔ typed: <one> & 中\n\n";
    note.set("text", 0, draft);
    let before = baseline(&f.store);
    let stale = f.post(&note, 409).await;
    assert_eq!(
        stale
            .select("form[data-draft][data-unsaved] textarea")
            .text()
            .as_ref(),
        draft
    );
    assert_eq!(
        stale.select("main pre").text().as_ref(),
        input.trim_end_matches('\n')
    );
    let page = f.get(&path).await;
    assert_eq!(
        page.select("textarea").text().as_ref(),
        input.trim_end_matches('\n')
    );
    let mut fresh = Form::read(page.select("main"), "button");
    let long = "x".repeat(limits::MAX_DOC_BYTES as usize);
    fresh.set("text", 0, &long);
    let invalid = f.post(&fresh, 422).await;
    assert_eq!(
        invalid.select("[data-unsaved] textarea").text().as_ref(),
        long
    );
    assert!(invalid.select("[role=alert]").exists());
    assert_eq!(baseline(&f.store), before);
    fresh.set("text", 0, "");
    f.post(&fresh, 303).await;
    let (now, _) = ops::load_item(&f.store, &T1.parse().unwrap()).unwrap();
    assert!(now.todo.unwrap().stage("s20001").unwrap().note.is_none());

    // Seed a stored NUL, then use the flag and text from the actual editor.
    f.hand_edit(T1, |item| {
        item.todo.as_mut().unwrap().stages[0].note = Some("A\0B\\0C\r\nLast\rline".into())
    });
    let page = f.get(&path).await;
    assert_eq!(
        page.select("textarea").text().as_ref(),
        "A\\0B\\\\0C\nLast\nline"
    );
    assert!(page.select("input[name=escaped_text][value=true]").exists());
    let mut form = Form::read(page.select("main"), "button");
    let before = baseline(&f.store);
    f.post(&form, 303).await;
    assert_eq!(
        baseline(&f.store),
        before,
        "an unchanged editor field retains the original bytes"
    );
    form.set("text", 0, r"bad\q");
    let before = baseline(&f.store);
    let invalid = f.post(&form, 422).await;
    assert_eq!(
        invalid.select("[data-unsaved] textarea").text().as_ref(),
        r"bad\q"
    );
    assert!(
        invalid
            .select("input[name=escaped_text][value=true]")
            .exists()
    );
    assert_eq!(baseline(&f.store), before);
    form.set("text", 0, "Δ\\0B\\\\0C\r\nNext\r\n");
    f.post(&form, 303).await;
    let (saved, _) = ops::load_item(&f.store, &T1.parse().unwrap()).unwrap();
    assert_eq!(
        saved.todo.unwrap().stages[0].note.as_deref(),
        Some("Δ\0B\\0C\nNext")
    );
}

#[tokio::test]
async fn stage_text_page_requires_session_and_rejects_unknown_targets() {
    let b = Browser::new().await;
    let page = b.chapter_item().await;
    let path = page
        .select("[data-stage-row] a[href$='/text']")
        .attr("href")
        .unwrap();
    let (item, _) = path.split_once("/stages/").unwrap();
    let unknown_stage = format!("{item}/stages/absent/text");
    for (url, signed_in, status) in [
        (path.as_ref(), false, 303),
        (path.as_ref(), true, 200),
        (&unknown_stage, true, 404),
        (
            "/items/00000000000000000000000000/stages/absent/text",
            true,
            404,
        ),
    ] {
        let mut req = Request::get(url).header("host", "localhost");
        if signed_in {
            req = req.header("cookie", &b.cookie);
        }
        let res = b
            .app
            .clone()
            .oneshot(req.body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(res.status(), status);
        if status == 200 {
            assert_eq!(res.headers()[header::CACHE_CONTROL], "no-store");
            assert_eq!(
                res.headers()[header::CONTENT_SECURITY_POLICY],
                "default-src 'self'"
            );
            let page = Document::from(text(res).await);
            assert!(page.select("form[action='/logout']").exists());
            assert!(!page.select("[style], script:not([src])").exists());
            for node in page.select("[src],link[href]").iter() {
                let url = node.attr("src").or_else(|| node.attr("href")).unwrap();
                assert!(url.starts_with('/') && !url.starts_with("//"));
            }
            let mut form = Form::read(page.select("main"), "button");
            form.set("csrf", 0, "obviously-fake-wrong");
            b.post(&form, 403, false).await;
        }
    }
}

#[tokio::test]
async fn stage_notes_share_the_body_budget_but_have_local_footnotes() {
    let f = Fixture::new().await;
    let line = "x".repeat(limits::HIGHLIGHT_MAX_LINE_BYTES + 1) + "\n";
    let source = line.repeat(limits::HIGHLIGHT_MAX_BYTES.div_ceil(line.len()) + 1);
    f.hand_edit(T1, |item| {
        item.body = format!("Body[^1]\n\n[^1]: body detail\n\n```sh\n{source}```\n");
        for stage in &mut item.todo.as_mut().unwrap().stages[..2] {
            stage.note =
                Some("- Local[^1]\n\n[^1]: local detail\n\n```sh\nprintf 'done'\n```".into());
        }
    });
    let page = f.get(&format!("/items/{T1}")).await;
    let body = page.select("[data-item-body]");
    assert_eq!(
        body.select("sup a").attr("href").unwrap().as_ref(),
        format!("#noted-fn-{}", Hash::of(b"1"))
    );
    assert_eq!(body.select("code").text().as_ref(), source);
    let notes = page.select("[data-stage-row] > .markdown");
    assert_eq!(notes.length(), 2);
    for note in notes.iter() {
        let target = note.select("li sup a").attr("href").unwrap();
        assert_eq!(page.select(&target).length(), 1);
        assert!(note.select(&target).text().contains("local detail"));
        assert_eq!(
            note.select("pre.syn-code code").text().as_ref(),
            "printf 'done'\n"
        );
        assert!(!note.select("code span").exists());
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
            let state = matches!(action, "cancel" | "reopen");
            let scope = if action == "add" {
                page.select("article")
            } else if state {
                page.select("aside[data-side]")
            } else {
                page.select(".stage-row").iter().nth(index).unwrap()
            };
            let mut form = if action == "note" {
                let href = scope.select("a[href$='/text']").attr("href").unwrap();
                Form::read(b.get(&href).await.select("main"), "button")
            } else {
                Form::read(scope, &format!("button[value={action}]"))
            };
            if !value.is_empty() {
                form.set("text", 0, value)
            }
            let mut malformed = form.clone();
            malformed.set("hash", 0, "bad version");
            let invalid = Document::from(text(b.post(&malformed, 422, json).await).await);
            let draft = invalid.select("form[data-draft]");
            let carries_action = |draft: &dom_query::Selection| {
                draft.select("input[type=hidden][name=action]").exists()
                    || draft
                        .select(&format!("button[name=action][value={action}]"))
                        .exists()
            };
            assert!(carries_action(&draft));
            assert!(!draft.select("input:not([type=hidden], [hidden])").exists());
            assert!(!invalid.select("main").text().contains("Current version"));
            b.post(&form, 303, json).await;
            let conflict = Document::from(text(b.post(&form, 409, json).await).await);
            let retry = conflict.select("form[data-draft]");
            assert!(carries_action(&retry));
            assert!(!retry.select("input:not([type=hidden], [hidden])").exists());
            let description = match action {
                "add" => "You added stage",
                "rename" => "You renamed",
                "note" => {
                    assert_eq!(draft.select("textarea").text().as_ref(), value);
                    assert_eq!(retry.select("textarea").text().as_ref(), value);
                    "Current text"
                }
                "up" | "down" => "You moved",
                "remove" => "You removed",
                "cancel" => "You cancelled",
                "reopen" => "You reopened",
                _ => unreachable!(),
            };
            assert!(conflict.select("main").text().contains(description));
            let after = b.chapter_item().await;
            let rows = after
                .select("[data-stage-summary] strong")
                .iter()
                .map(|n| n.text().to_string())
                .collect::<Vec<_>>();
            match action {
                "add" => assert_eq!(rows[1], "Check"),
                "rename" | "down" => assert_eq!(rows[1], "Review"),
                "note" => assert!(
                    after
                        .select(".stage-row .markdown p")
                        .text()
                        .contains(value)
                ),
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
    let path = "/items?q=chapter&kind=todo&state=all&sort=due";
    let row_selector = format!("article[data-item='{id}']");
    for (old, new) in [("Not started", "In progress"), ("In progress", "Done")] {
        let page = b.get(path).await;
        let row = page.select(&row_selector);
        assert!(row.select(".badge").text().contains(old));
        let form = Form::read(row, "[data-advance-form] button");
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
                .select(&row_selector)
                .select(".badge")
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
