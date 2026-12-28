use dashboard_forms::{Browser, Form, text};
use dom_query::{Document, Selection};
use maud::html;
use noted_core::{ItemId, WorkState, label::LabelDef};
use noted_server::{
    self as server,
    pages::layout::{self, EditorField, Layout, Tab},
};
pub mod dashboard_forms;

fn history_version(form: &Selection<'_>) -> String {
    let action = form.attr("action").unwrap();
    let hash = form.select("[name=hash]");
    assert_eq!(hash.length(), 1, "{action}");
    let version = if hash.is("select[hidden]") {
        hash.select("option[selected]").attr("value").unwrap()
    } else {
        assert!(hash.is("input[type=hidden]"), "{action}");
        hash.attr("value").unwrap()
    };
    assert_eq!(form.select("[name^='revision-']").length(), 1, "{action}");
    let first = form
        .select("input:not([type=hidden]), textarea, select")
        .first();
    assert!(first.is("input[type=text][hidden][readonly]"), "{action}");
    assert_eq!(
        first.attr("name").unwrap().as_ref(),
        format!("revision-{version}"),
        "{action}"
    );
    version.to_string()
}

// Check the rendered forms, including a retry beside other forms with a different version.
fn check_page_forms(doc: &Document) {
    let forms = doc.select("main form[method=post]:not([action='/items'])");
    assert!(forms.exists());
    for form in forms.iter() {
        history_version(&form);
        if let Some(owner) = form.attr("id")
            && doc
                .select(&format!("input[form='{owner}'][name=need]"))
                .exists()
        {
            // These checkboxes belong to this row's stage-action form, not the enclosing editor.
            let controls = doc.select(&format!(
                "form#{owner} input[name^='revision-'], input[form='{owner}'][name=need]"
            ));
            assert!(controls.first().is("input[name^='revision-']"));
            let hash = form.select(&format!("select[hidden][name=hash][form='{owner}']"));
            assert!(
                hash.select("option:first-child[value='']:not([selected]) + option[selected]")
                    .exists()
            );
        }
    }
}

#[tokio::test]
async fn native_forms_key_history_to_the_version_they_submit() {
    let b = Browser::new().await;
    let item = "/items/01M9SY6DNVZS8JAG15ZS5YMNRZ";
    let stale = noted_core::Hash::of(b"older version").to_string();
    for path in ["/board", "/items?kind=todo&sort=due"] {
        check_page_forms(&b.get(path).await);
    }
    check_page_forms(&b.get(&format!("{item}/move")).await);
    check_page_forms(&b.get(&format!("{item}/workflow")).await);
    for (path, submitter, keep_stale) in [
        (
            item.to_owned(),
            "aside form:has(input[name=new]) button",
            false,
        ),
        (
            format!("{item}/edit"),
            "button[type=submit]:not([name])",
            false,
        ),
        (format!("{item}/resources/r8c1dn/note"), "button", false),
        (
            item.to_owned(),
            "form[action$='/repositories'] button",
            false,
        ),
        (format!("{item}/stages/p7m2xa/text"), "button", false),
        (
            format!("{item}/workflow"),
            "button[type=submit]:last-of-type",
            false,
        ),
        (
            "/workflows/new-user-account".into(),
            "button[type=submit]",
            true,
        ),
        ("/labels".into(), "button", true),
        ("/labels/hpc".into(), "button[value=rename]", true),
    ] {
        let page = b.get(&path).await;
        check_page_forms(&page);
        let mut held = Form::read(page.select("main"), submitter);
        // `Form::read` takes every radio; a browser posts the checked one of the parent tree.
        let chosen: Vec<String> = page
            .select("main input[name=parent][checked]")
            .iter()
            .map(|radio| radio.attr("value").unwrap_or_default().to_string())
            .collect();
        let mut kept = false;
        held.fields.retain(|(key, value)| {
            let keep = key != "parent" || (!kept && chosen.contains(value));
            kept |= key == "parent" && keep;
            keep
        });
        let original = held
            .fields
            .iter()
            .find(|(k, _)| k == "hash")
            .unwrap()
            .1
            .clone();
        held.set("hash", 0, &stale);
        let retry = Document::from(text(b.post(&held, 409, false).await).await);
        check_page_forms(&retry);
        let expected = if keep_stale { &stale } else { &original };
        assert_eq!(
            history_version(&retry.select("form[data-unsaved]")),
            *expected,
            "{path}"
        );
    }
}

#[tokio::test]
async fn stage_rename_history_cannot_follow_a_reordered_or_removed_row() {
    use noted_core::{
        Expect,
        ops::{self, StagesEdit},
    };
    let b = Browser::new().await;
    let id: ItemId = "01M9SY6DNVZS8JAG15ZS5YMNRZ".parse().unwrap();
    let path = format!("/items/{id}");
    let page = b.get(&path).await;
    let row = page.select("[data-stage-row=p7m2xa]");
    let mut held = Form::read(row, "button[value=rename]");
    held.set("text", 0, "Phone draft");
    let renames = "form:has(button[value=rename])";
    let original = history_version(&page.select(renames).iter().nth(1).unwrap());
    for (edit, second_row) in [
        (
            StagesEdit::Rename {
                stage: "k3f9qz".into(),
                name: "Changed sibling".into(),
            },
            "p7m2xa",
        ),
        (
            StagesEdit::Move {
                stage: "p7m2xa".into(),
                to: 0,
            },
            "k3f9qz",
        ),
        (
            StagesEdit::Remove {
                stage: "p7m2xa".into(),
            },
            "w4h8bn",
        ),
    ] {
        let (_, before) = ops::load_item(&b.store, &id).unwrap();
        ops::edit_stages(&b.store, &id, edit, Expect::Hash(before), "fixture").unwrap();
        let page = b.get(&path).await;
        let forms = page.select(renames);
        assert_eq!(
            forms
                .iter()
                .nth(1)
                .unwrap()
                .select("[name=stage]")
                .attr("value")
                .as_deref(),
            Some(second_row)
        );
        let (_, current) = ops::load_item(&b.store, &id).unwrap();
        assert_ne!(current.to_string(), original);
        for form in forms.iter() {
            assert_eq!(history_version(&form), current.to_string());
        }
        let head = b.store.head_seq();
        let comparison = Document::from(text(b.post(&held, 409, false).await).await);
        let retry = comparison.select("form[data-unsaved]");
        assert_eq!(history_version(&retry), current.to_string());
        assert_eq!(
            retry.select("[name=stage]").attr("value").as_deref(),
            Some("p7m2xa")
        );
        assert_eq!(
            retry.select("[name=text]").attr("value").as_deref(),
            Some("Phone draft")
        );
        assert_eq!(b.store.head_seq(), head);
    }
}

#[tokio::test]
async fn signed_in_frame_has_labels_and_orders_stylesheets() {
    let browser = dashboard_forms::Browser::new().await;
    for path in [
        "/board",
        "/items",
        "/items?kind=todo&state=open&sort=due",
        "/workflows",
        "/items?sort=best",
    ] {
        let doc = browser.get(path).await;
        for nav in [".desktop-nav", "details.more nav"] {
            assert!(
                doc.select(&format!("{nav} a[href='/workflows'] + a[href='/labels']"))
                    .exists(),
                "{path}"
            );
        }
        assert!(
            doc.select(
                "link[href='/static/app.css'] + link[rel=stylesheet][href='/label-colors.css']"
            )
            .exists()
        );
        assert!(doc.select("script[defer][src='/static/app.js']").exists());
        assert!(
            !doc.select("script[src='/static/editor-glue.js'], .tab-bar a[href='/labels']")
                .exists()
        );
        let search = doc.select("header form[role=search][method=get][action='/items']");
        assert_eq!(search.length(), 1, "{path}");
        assert_eq!(search.select("[name]").length(), 1, "{path}");
        assert!(search.select("input[type=search][name=q]").exists());
        assert_eq!(
            doc.select("header .desktop-actions a[href='/items/new']")
                .text()
                .trim(),
            "New item",
            "{path}"
        );
        let account = doc.select("header .user-pop details[data-pop]");
        assert!(
            account
                .select("form[method=post][action='/logout'] input[name=csrf]")
                .exists(),
            "{path}"
        );
        assert!(
            !doc.select(
                "header a[href='/todos'], header a[href='/search'], header a[href='/tree']"
            )
            .exists(),
            "{path}"
        );
    }
    let tree = browser.get("/items").await;
    assert!(tree.select("a.label[href='/labels/maintenance']").exists());
}

#[test]
fn editor_script_and_labels_current_follow_layout() {
    let user = server::auth::SignedIn {
        actor: "sample".into(),
        csrf: "fake-sample-token".into(),
    };
    for editor in [true, false] {
        let frame = Layout {
            title: "Labels",
            tab: Some(Tab::Labels),
            user: Some(&user),
            store: layout::Dashboard {
                name: "Sample".into(),
                has_remote: true,
            },
            editor,
        };
        let doc = Document::from(layout::page(&frame, html! {}).into_string());
        assert_eq!(
            doc.select("script[src='/static/editor-glue.js'][defer]")
                .exists(),
            editor
        );
        assert_eq!(
            doc.select("a[aria-current=page][href='/labels'] + a[href='/sync']")
                .length(),
            2
        );
    }
}

#[test]
fn editor_field_preserves_form_values_and_only_marks_requested_previews() {
    let id = ItemId::from_parts(1, 2);
    for (preview, item, value, url) in [
        (false, None, "", None),
        (true, None, "\nfirst <line>", Some("/preview".to_string())),
        (
            true,
            Some(&id),
            r"\0\\",
            Some(format!("/preview?item={id}")),
        ),
    ] {
        let field = EditorField {
            label: "Description",
            name: "text",
            value,
            preview,
            item,
            rows: 8,
        };
        let doc = Document::from(layout::editor_field(&field).into_string());
        let text = doc.select(".editor-field label textarea[data-editor][name=text][rows='8']");
        assert!(text.exists());
        assert_eq!(text.text().as_ref(), value);
        assert!(doc.select("label").text().starts_with("Description"));
        assert_eq!(text.attr("data-preview").as_deref(), url.as_deref());
        assert_eq!(
            doc.select(".markdown[data-editor-preview][hidden]:empty")
                .exists(),
            preview
        );
        assert!(!doc.select("input,button,script").exists());
    }
    let text = "a\0b\\0\r\n";
    assert_eq!(
        layout::submitted_text(&layout::escape_nuls(text), true).unwrap(),
        "a\0b\\0\n"
    );
    assert_eq!(layout::submitted_text(r"\0", false).unwrap(), r"\0");
    assert!(layout::submitted_text(r"\?", true).is_err());
}

#[test]
fn sidebar_pills_and_work_states() {
    let defs = noted_core::label::default_labels().into_iter().collect();
    let doc = Document::from(
        layout::sidebar(html! { section {
            (layout::labels(&["doing".into(), "custom".into()], &defs))
            (layout::label_pill("plain", Some(&LabelDef::default()), None))
        } })
        .into_string(),
    );
    let section = doc.select("aside.attributes.card > section");
    assert_eq!(
        section
            .select("a.label.l-doing[href='/labels/doing']")
            .text()
            .as_ref(),
        "doing"
    );
    assert!(
        section
            .select("a[class=label][href='/labels/custom']")
            .exists()
    );
    assert_eq!(section.select("span[class=label]").text().as_ref(), "plain");
    for (state, glyph, words) in [
        (WorkState::NotStarted, "○", "Not started"),
        (WorkState::InProgress, "◐", "In progress"),
        (WorkState::Blocked, "⊘", "Blocked"),
        (WorkState::Done, "●", "Done"),
        (WorkState::Cancelled, "⊖", "Cancelled"),
    ] {
        assert_eq!(layout::state_words(state), words);
        let doc = Document::from(layout::state_badge(state).into_string());
        assert_eq!(
            doc.select(".badge").text().as_ref(),
            format!("{glyph} {words}")
        );
    }
}
