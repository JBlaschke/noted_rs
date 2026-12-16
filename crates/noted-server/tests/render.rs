use std::{fs, path::Path};

use dom_query::Document;
use noted_core::{Index, Item, Store};
use noted_server::render::{RenderCtx, render_markdown};
use proptest::prelude::*;

fn render(body: &str) -> Document {
    Document::from(render_markdown(
        body,
        &RenderCtx {
            budget: &std::cell::RefCell::new(noted_server::render::page_budget()),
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
    assert!(
        doc.select("pre code")
            .text()
            .contains("<script onclick='demo'>")
    );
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
