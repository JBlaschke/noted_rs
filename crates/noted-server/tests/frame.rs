use dom_query::Document;
use maud::html;
use noted_core::{ItemId, WorkState, label::LabelDef};
use noted_server::{
    self as server,
    pages::layout::{self, EditorField, Layout, Tab},
};
pub mod dashboard_forms;

#[tokio::test]
async fn signed_in_frame_has_labels_and_orders_stylesheets() {
    let browser = dashboard_forms::Browser::new().await;
    for path in ["/board", "/tree", "/todos", "/workflows", "/search"] {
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
    }
    let tree = browser.get("/tree").await;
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
