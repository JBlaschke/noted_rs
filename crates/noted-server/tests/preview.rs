use axum::{
    body::Body,
    http::{Request, header},
};
use dom_query::Document;
use noted_core::{limits, ops};
use noted_server as server;
use tower::ServiceExt;

pub mod dashboard_forms;
use dashboard_forms::{Browser, Form, text};

const CHAPTER: &str = "01M9FFQXW3BXVFA0N05TY65W3N";
const ARCHIVED: &str = "01M9SY6DNVZS8JAG15ZS5YMNRZ";

async fn preview_form(b: &Browser) -> Form {
    let page = b.chapter_item().await;
    Form {
        action: "/preview".into(),
        fields: vec![
            (
                "csrf".into(),
                page.select("input[name=csrf]")
                    .attr("value")
                    .unwrap()
                    .to_string(),
            ),
            ("body".into(), String::new()),
        ],
    }
}

#[tokio::test]
async fn preview_uses_native_session_and_csrf() {
    let b = Browser::new().await;
    let form = preview_form(&b).await;
    let encoded = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(&form.fields)
        .finish();
    let form_type = "application/x-www-form-urlencoded";
    for (cookie, origin, mime, body, status) in [
        ("", "http://localhost", form_type, encoded.clone(), 401),
        (
            b.cookie.as_str(),
            "http://localhost",
            form_type,
            "body=sample".to_owned(),
            403,
        ),
        (
            &b.cookie,
            "https://other.invalid",
            form_type,
            encoded.clone(),
            403,
        ),
        (
            &b.cookie,
            "http://localhost",
            "text/plain",
            encoded.clone(),
            415,
        ),
        (
            &b.cookie,
            "http://localhost",
            form_type,
            encoded + &"a".repeat(limits::MAX_FORM_BYTES as usize),
            413,
        ),
    ] {
        let request = Request::post("/preview")
            .header("host", "localhost")
            .header("cookie", cookie)
            .header("origin", origin)
            .header("content-type", mime)
            .body(Body::from(body))
            .unwrap();
        assert_eq!(
            b.app.clone().oneshot(request).await.unwrap().status(),
            status
        );
    }
    let response = b.post(&form, 200, false).await;
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(
        response.headers()[header::CONTENT_TYPE],
        "text/html; charset=utf-8"
    );
    assert!(!text(response).await.contains("<main"));
}

#[tokio::test]
async fn fragment_highlights_sanitizes_and_resolves_the_items_resources() {
    let b = Browser::new().await;
    let mut form = preview_form(&b).await;
    form.set("body", 0, &format!("<script>untrusted()</script>\n\n`<script>sample</script>`\n\n```rust\nlet x = 1;\n```\n\n[chapter](noted:{CHAPTER}) [manual](https://slurm.schedmd.com/sacctmgr.html)"));
    for (query, archived) in [
        (String::new(), false),
        ("?item=00000000000000000000000000".into(), false),
        (format!("?item={ARCHIVED}"), true),
    ] {
        form.action = format!("/preview{query}");
        let page = Document::from(text(b.post(&form, 200, false).await).await);
        assert!(!page.select("script").exists());
        assert!(page.root().text().contains("<script>sample</script>"));
        assert!(page.select("pre.syn-code .syn-keyword").exists());
        assert!(
            page.select(&format!("a[href='/items/{CHAPTER}']:not(.broken)"))
                .exists()
        );
        assert_eq!(page.select("a[href^='/blobs/']").exists(), archived);
    }
}

#[tokio::test]
async fn preview_and_stage_save_share_the_text_codec() {
    let b = Browser::new().await;
    let page = b.get(&format!("/items/{CHAPTER}/stages/x0n4ke/text")).await;
    let mut save = Form::read(page.select("main"), "button:not([name])");
    save.fields.push(("escaped_text".into(), "true".into()));
    let mut preview = preview_form(&b).await;
    preview.action = page
        .select("textarea[data-preview]")
        .attr("data-preview")
        .unwrap()
        .to_string();
    preview.fields.push(("escaped_body".into(), "true".into()));
    for (input, valid) in [(r"bad\q", false), ("nul \\0 literal \\\\0\r\nnext", true)] {
        save.set("text", 0, input);
        preview.set("body", 0, input);
        let fragment = text(b.post(&preview, if valid { 200 } else { 422 }, false).await).await;
        let saved = b.post(&save, if valid { 303 } else { 422 }, false).await;
        if valid {
            let item = ops::load_item(&b.store, &CHAPTER.parse().unwrap())
                .unwrap()
                .0;
            let note = item
                .todo
                .as_ref()
                .unwrap()
                .stage("x0n4ke")
                .unwrap()
                .note
                .as_deref()
                .unwrap();
            assert_eq!(note, "nul \0 literal \\0\nnext");
            assert_eq!(
                Document::from(fragment).select("p").text().as_ref(),
                note.replace('\0', "�")
            );
        } else {
            assert!(fragment.contains(r"use \0 for NUL"));
            assert!(text(saved).await.contains(r"use \0 for NUL"));
        }
    }
}

#[tokio::test]
async fn native_preview_button_renders_the_draft() {
    let b = Browser::new().await;
    let page = b.get(&format!("/items/{CHAPTER}/edit")).await;
    let mut form = Form::read(page.select("main"), "button[value=preview]");
    form.set("body", 0, "**native preview**");
    let page = Document::from(text(b.post(&form, 200, false).await).await);
    assert_eq!(
        page.select("section.markdown strong").text().as_ref(),
        "native preview"
    );
    assert_eq!(
        page.select("textarea[data-editor]").text().as_ref(),
        "**native preview**"
    );
}

#[tokio::test]
async fn the_preview_of_a_body_with_a_nul_is_the_item_pages_rendering() {
    let b = Browser::new().await;
    let id: noted_core::ItemId = CHAPTER.parse().unwrap();
    let body = "left\0right\n\n**bold\0text** and `co\0de`\n";
    let patch = ops::ItemPatch {
        body: Some(body.into()),
        ..Default::default()
    };
    ops::update_item(&b.store, &id, patch, noted_core::Expect::Any, "test").unwrap();
    let item = b.chapter_item().await;
    let shown = item.select(".markdown");
    let mut form = preview_form(&b).await;
    form.set("body", 0, &body.replace('\0', r"\0"));
    form.fields.push(("escaped_body".into(), "true".into()));
    form.action = format!("/preview?item={CHAPTER}");
    let fragment = Document::from(text(b.post(&form, 200, false).await).await);
    assert!(fragment.root().text().contains('\u{fffd}'));
    assert!(shown.text().contains('\u{fffd}'));
    assert_eq!(
        fragment.select("strong").text().as_ref(),
        shown.select("strong").text().as_ref()
    );
    assert_eq!(
        fragment.select("code").text().as_ref(),
        shown.select("code").text().as_ref()
    );
    assert_eq!(
        fragment.select("p").text().as_ref(),
        shown.select("p").text().as_ref()
    );
}
