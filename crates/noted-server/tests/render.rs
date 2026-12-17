use std::{cell::RefCell, fs, path::Path};

use dom_query::Document;
use noted_core::{Index, Item, Store, limits};
use noted_highlight::{Budget, TokenKind};
use noted_server::render::{RenderCtx, render_markdown};
use proptest::prelude::*;

fn render(body: &str) -> Document {
    Document::from(render_markdown(
        body,
        &RenderCtx {
            budget: &RefCell::new(Budget::bytes(limits::HIGHLIGHT_MAX_BYTES)),
            index: &Index::default(),
            resources: &[],
        },
    ))
}

#[test]
fn item_and_archive_links() {
    const KNOWN: &str = "01M9SY6DNVZS8JAG15ZS5YMNRZ";
    const MISSING: &str = "00000000000000000000000000";
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/store-basic");
    let temp = tempfile::tempdir().unwrap();
    let items = temp.path().join("items");
    fs::create_dir(&items).unwrap();
    fs::copy(fixture.join("noted.toml"), temp.path().join("noted.toml")).unwrap();
    let file = format!("{KNOWN}.md");
    fs::copy(fixture.join("items").join(&file), items.join(&file)).unwrap();
    let store = Store::open(temp.path()).unwrap();
    let index = Index::build(&store).unwrap();
    let item = Item::parse(&fs::read(items.join(file)).unwrap()).unwrap();
    let resource = item.resources.iter().find(|r| r.archive.is_some()).unwrap();
    let url = &resource.url;
    let body = format!(
        "<noted:{KNOWN}> [**&lt;b&gt;**](noted:{MISSING} '&quot; onclick=&quot;x') [guide]({url}) [other]({url}/other) `[guide]({url})` `<noted:{KNOWN}>` [bad](noted:no-id)"
    );
    let doc = Document::from(render_markdown(
        &body,
        &RenderCtx {
            budget: &std::cell::RefCell::new(noted_server::render::page_budget()),
            index: &index,
            resources: &item.resources,
        },
    ));
    assert!(
        doc.select(&format!("a:not(.broken)[href='/items/{KNOWN}']"))
            .exists()
    );
    assert_eq!(
        doc.select(&format!("a.broken[href='/items/{MISSING}'] strong"))
            .text()
            .as_ref(),
        "<b>"
    );
    assert!(!doc.select("[onclick], strong b").exists());
    assert_eq!(
        doc.select(&format!("a[href='/items/{KNOWN}']"))
            .text()
            .as_ref(),
        item.title
    );
    let missing = render(&format!("<noted:{MISSING}>"));
    assert_eq!(
        missing
            .select(&format!("a.broken[title='{MISSING}']"))
            .text()
            .as_ref(),
        "missing item"
    );
    let hash = resource.archive.unwrap();
    assert_eq!(
        doc.select(&format!("a[href='{url}'] + a[href='/blobs/{hash}']"))
            .text()
            .as_ref(),
        "archived copy"
    );
    assert_eq!(doc.select("a[href]").length(), 5);
    assert!(!doc.select("a a, code a").exists());
}

#[test]
fn markdown_extensions() {
    let doc =
        render("| x |\n|---|\n| y |\n\n- [x] done\n- [ ] ~~later~~\n\ntext[^a]\n\n[^a]: detail");
    for selector in [
        ".table-hint + .table-scroll[tabindex='0'] table thead th",
        "table tbody td",
        "li input[type=checkbox][checked][disabled]",
        "li input[type=checkbox][disabled]:not([checked])",
        "li del",
    ] {
        assert!(doc.select(selector).exists(), "{selector}");
    }
    let target = doc.select("sup a").attr("href").unwrap();
    assert!(doc.select(&target).text().contains("detail"));
}

#[test]
fn sanitized_markup_and_literal_code() {
    let doc = render(
        "<script>remove()</script>\n\n<iframe></iframe>\n\n<b onclick='bad'>safe</b> [url](javascript:bad)\n\n<input type=password name=secret>\n\n```html\n<script onclick='demo'>\n```",
    );
    assert!(!doc.select("script, iframe, [onclick], a[href], input:not([disabled]), input:not([type=checkbox]), input[name]").exists());
    assert_eq!(doc.select("b").text().as_ref(), "safe");
    assert!(doc.select("pre.syn-code > code > span").exists());
    assert_eq!(
        doc.select("pre code").text().as_ref(),
        "<script onclick='demo'>\n"
    );
}

#[test]
fn runbook_fences_resolve_known_languages_only() {
    let runbook = Item::parse(include_bytes!(
        "../../../tests/fixtures/store-v12/items/01M8RQM0980000000000000009.md"
    ))
    .unwrap();
    let doc = render(&runbook.body);
    let blocks = doc.select("pre");
    let sources = [
        "let nodes = 4;\n",
        "printf 'sample cluster\\n'\n",
        "nodes = [1, 2]\n",
        "workers = 4\n",
        "plain example\n",
    ];
    assert_eq!(blocks.length(), sources.len());
    for (i, (block, source)) in blocks.iter().zip(sources).enumerate() {
        assert_eq!(block.text().as_ref(), source);
        assert_eq!(block.is(".syn-code"), i < 4);
        assert_eq!(block.select("code > span[class]").exists(), i < 4);
    }
}

#[test]
fn whole_info_strings_and_nested_fences() {
    for (info, code) in [
        ("{python}", "return 42"),
        ("{julia, echo=false}", "return 42"),
    ] {
        let doc = render(&format!("- sample\n\n  ```{info}\n  {code}\n\n  ```"));
        assert!(doc.select("li pre.syn-code code .syn-number").exists());
        assert_eq!(doc.select("li code").text().as_ref(), format!("{code}\n\n"));
    }
    let fence = |info| render(&format!("```{info}\nint main() {{ return 0; }}\n```"));
    let cpp = fence("cpp");
    assert!(cpp.select("pre.syn-code code .syn-number").exists());
    for alias in ["cuda", "cu", "cuh"] {
        assert_eq!(fence(alias).select("pre").html(), cpp.select("pre").html());
    }
    assert!(
        !render("    let n = 42;")
            .select("pre[class], code span")
            .exists()
    );
}

#[test]
fn syntax_classes_are_allowed_only_on_the_specified_elements() {
    let doc = render(
        "<pre class='syn-code syn-number sample'><code class='syn-string'><span class='syn-string syn-custom sample'>sample</span></code></pre>\n\n<p class='table-hint syn-code'>hint</p>",
    );
    assert!(doc.select("pre.syn-code > code > span.syn-string").exists());
    assert!(doc.select("p.table-hint").exists());
    assert!(
        !doc.select(".sample, .syn-custom, pre.syn-number, code.syn-string, p.syn-code")
            .exists()
    );
    for kind in TokenKind::ALL
        .into_iter()
        .filter(|k| *k != TokenKind::Plain)
    {
        let class = kind.class();
        let doc = render(&format!("<span class='{class}'>sample</span>"));
        assert!(doc.select(&format!("span.{class}")).exists(), "{class}");
    }
}

#[test]
fn body_stage_and_resource_share_the_cutoff() {
    let body = "```rust\nlet n = 1;\n```";
    let stage = "```rust\nlet x = 2;\n// <sample> & café\n\n```";
    let resource = "```rust\nlet y = 3;\n```";
    // Include the empty final line of the body. Only the first stage line fits.
    let budget = RefCell::new(Budget::bytes(
        "let n = 1;\n".len() + 1 + "let x = 2;\n".len(),
    ));
    let ctx = RenderCtx {
        budget: &budget,
        index: &Index::default(),
        resources: &[],
    };
    let part = |md| Document::from(render_markdown(md, &ctx));
    assert!(part(body).select("code .syn-number").exists());
    let stage = part(stage);
    assert_eq!(stage.select("pre.syn-code").length(), 1);
    assert_eq!(stage.select("code .syn-number").text().as_ref(), "2");
    assert!(!stage.select(".syn-comment, code sample").exists());
    assert_eq!(
        stage.select("code").text().as_ref(),
        "let x = 2;\n// <sample> & café\n\n"
    );
    let resource = part(resource);
    assert!(!resource.select("span").exists());
    assert_eq!(
        resource.select("pre.syn-code code").text().as_ref(),
        "let y = 3;\n"
    );
}

fn fixture_todo() -> Item {
    Item::parse(include_bytes!(
        "../../../tests/fixtures/store-v12/items/01M8RQKSEG0000000000000002.md"
    ))
    .unwrap()
}

async fn item_page(item: &Item) -> Document {
    use axum::{
        body::{Body, to_bytes},
        http::Request,
    };
    use noted_server::{AppState, ServeConfig, router};
    use tower::ServiceExt;

    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/store-v12");
    let id = item.id;
    let path = format!("items/{id}.md");
    let temp = tempfile::tempdir().unwrap();
    fs::create_dir(temp.path().join("items")).unwrap();
    fs::copy(fixture.join("noted.toml"), temp.path().join("noted.toml")).unwrap();
    fs::write(temp.path().join(path), item.to_bytes()).unwrap();
    let state = AppState::new(&ServeConfig {
        store: Store::open(temp.path()).unwrap(),
        config: Default::default(),
        bind: "127.0.0.1:0".into(),
        open_browser: false,
        allow_hosts: vec![],
    })
    .unwrap();
    let request = Request::get(format!("/items/{id}"))
        .header("host", "localhost")
        .body(Body::empty())
        .unwrap();
    let response = router(state).oneshot(request).await.unwrap();
    assert_eq!(response.status(), 200);
    let bytes = to_bytes(response.into_body(), limits::MAX_FORM_BYTES as usize)
        .await
        .unwrap();
    Document::from(std::str::from_utf8(&bytes).unwrap())
}

#[tokio::test]
async fn resource_markdown_on_item_page_uses_the_body_budget() {
    let mut item = fixture_todo();
    let id = item.id;
    // Oversize lines spend the page's byte budget without depending on grammar speed.
    let line = "x".repeat(limits::HIGHLIGHT_MAX_LINE_BYTES + 1) + "\n";
    let source =
        line.repeat(limits::HIGHLIGHT_MAX_BYTES.div_ceil(limits::HIGHLIGHT_MAX_LINE_BYTES));
    item.body = format!("```rust\n{source}```\n");
    item.resources[0].note = Some(format!("[related](noted:{id})\n\n```rust\nlet n = 1;\n```"));
    let page = item_page(&item).await;
    assert_eq!(
        page.select("[data-item-body] pre.syn-code code")
            .text()
            .as_ref(),
        source
    );
    let notes = page.select("[data-resource-list]");
    assert_eq!(
        notes
            .select(&format!("a[href='/items/{id}']"))
            .text()
            .as_ref(),
        "related"
    );
    assert_eq!(
        notes.select("pre.syn-code code").text().as_ref(),
        "let n = 1;\n"
    );
    assert!(!notes.select("code span").exists());
}

#[tokio::test]
async fn identical_resource_notes_have_local_footnotes_and_markdown_lists() {
    let mut item = fixture_todo();
    item.body = "Body reference[^1].\n\n[^1]: Body detail".into();
    let legacy = render(&item.body).select("sup a").attr("href").unwrap();
    assert_eq!(
        legacy.as_ref(),
        format!("#noted-fn-{}", noted_core::Hash::of(b"1"))
    );
    item.resources[0].note = Some("- List entry[^1]\n\n[^1]: Note detail".into());
    let mut second = item.resources[0].clone();
    second.id = "ref002".into();
    item.resources.push(second);
    let page = item_page(&item).await;
    let regions = page.select("[data-item-body], [data-resource-list] > li > .markdown");
    assert_eq!(regions.length(), 3);
    for (i, region) in regions.iter().enumerate() {
        let href = region.select("sup a").attr("href").unwrap();
        assert_eq!(page.select(&href).length(), 1, "duplicate target: {href}");
        let detail = if i == 0 {
            assert_eq!(href, legacy);
            "Body detail"
        } else {
            assert!(region.select("ul > li > sup a").exists());
            "Note detail"
        };
        assert_eq!(region.select(&href).select("p").text().as_ref(), detail);
    }
}

#[tokio::test]
async fn resource_notes_reuse_the_first_matching_archive() {
    let mut item = fixture_todo();
    let first = noted_core::Hash::of(b"first archive");
    let later = noted_core::Hash::of(b"another archive");
    let url = item.resources[0].url.clone();
    let links = format!("[first mention]({url}) and [second mention]({url})");
    item.resources[0].note = Some("No link in this note".into());
    for (id, hash) in [("ref002", first), ("ref003", later)] {
        let mut r = item.resources[0].clone();
        r.id = id.into();
        r.archive = Some(hash);
        r.archived_at = Some(item.updated);
        r.note = Some(links.clone());
        item.resources.push(r);
    }
    let page = item_page(&item).await;
    let notes = page.select("[data-resource-list] > li > .markdown");
    assert_eq!(notes.length(), 3);
    for (i, note) in notes.iter().enumerate() {
        if i == 0 {
            assert_eq!(note.text().as_ref(), "No link in this note\n");
            assert!(!note.select("a").exists());
        } else {
            assert_eq!(
                note.select(&format!("a[href='{url}'] + a[href='/blobs/{first}']"))
                    .length(),
                2
            );
            assert!(!note.select(&format!("a[href='/blobs/{later}']")).exists());
        }
    }
}

#[test]
fn syntax_colours_have_text_contrast_in_both_themes() {
    fn luminance(css: &str, token: &str) -> f64 {
        let (_, value) = css.split_once(&format!("--{token}:")).unwrap();
        let hex = value
            .split_once(';')
            .unwrap()
            .0
            .trim()
            .strip_prefix('#')
            .unwrap();
        let hex = match hex.len() {
            3 => hex.chars().flat_map(|c| [c, c]).collect(),
            6 => hex.to_owned(),
            _ => panic!("invalid {token} colour {hex}"),
        };
        let channel = |offset| {
            let c = f64::from(u8::from_str_radix(&hex[offset..offset + 2], 16).unwrap()) / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(0) + 0.7152 * channel(2) + 0.0722 * channel(4)
    }
    let dark = "@media (prefers-color-scheme: dark)";
    let (base_light, base_dark) = include_str!("../assets/css/base.css")
        .split_once(dark)
        .unwrap();
    let (syn_light, syn_dark) = include_str!("../assets/css/syntax.css")
        .split_once(dark)
        .unwrap();
    for (base, syntax) in [(base_light, syn_light), (base_dark, syn_dark)] {
        for token in [
            "tok-comment",
            "tok-keyword",
            "tok-string",
            "tok-number",
            "tok-function",
            "tok-type",
            "tok-property",
            "tok-mark",
            "tok-heading",
            "tok-link",
            "ok",
            "bad",
        ] {
            let fg = luminance(
                if token.starts_with("tok-") {
                    syntax
                } else {
                    base
                },
                token,
            );
            for background in ["card", "bg"] {
                let bg = luminance(base, background);
                let ratio = (fg.max(bg) + 0.05) / (fg.min(bg) + 0.05);
                assert!(ratio >= 4.5, "{token} on {background}: {ratio}");
            }
        }
    }
}

proptest! {
    #[test]
    fn arbitrary_text_has_no_live_scripts_or_event_attributes(body in any::<String>()) {
        for input in [&body, &format!("<span onfocus='{body}'>{body}</span>\n\n<script>{body}</script>")] {
            let doc = render(input);
            prop_assert!(!doc.select("script").exists());
            for node in doc.select("*").nodes() {
                for attr in node.attrs() {
                    prop_assert!(!attr.name.local.to_ascii_lowercase().starts_with("on"));
                }
            }
        }
    }
}
