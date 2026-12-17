use noted_server as server;
pub mod dashboard_forms;
use dashboard_forms::{Browser, Form};

#[tokio::test]
async fn label_pills_and_versioned_advance() {
    let browser = Browser::new().await;
    let path = "/todos?q=chapter&view=all";
    let page = browser.get(path).await;
    assert!(
        page.select("label:has(select[name=tag])")
            .text()
            .starts_with("Label")
    );
    assert!(
        page.select("article a.label[href='/labels/reading']")
            .exists()
    );
    let button = page.select("[data-advance-form] button");
    assert!(button.text().contains("Done"));
    let form = Form::read(page.select("article"), "[data-advance-form] button");
    let id = "01M9FFQXW3BXVFA0N05TY65W3N".parse().unwrap();
    let (_, hash) = noted_core::ops::load_item(&browser.store, &id).unwrap();
    assert!(form.fields.contains(&("hash".into(), hash.to_string())));
    assert_eq!(
        browser.post(&form, 303, false).await.headers()["location"],
        path
    );
    let done = browser.get(path).await;
    assert!(done.select("article .badge").text().contains("Done"));
    assert!(!done.select("[data-advance-form]").exists());
    let before = (browser.store.head_seq(), browser.store.list().unwrap());
    browser.post(&form, 409, false).await;
    assert_eq!(
        before,
        (browser.store.head_seq(), browser.store.list().unwrap())
    );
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
