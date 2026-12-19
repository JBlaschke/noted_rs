use noted_server as server;
pub mod dashboard_forms;
use axum::{body::Body, http::Request, response::Response};
use dashboard_forms::{Browser, Form};
use tower::ServiceExt;

#[tokio::test]
async fn label_pills_and_versioned_advance() {
    let browser = Browser::new().await;
    let path = "/items?q=chapter&kind=todo&sort=due";
    let page = browser.get(path).await;
    assert!(
        page.select("form[data-filter] .items-labels:has([data-pick=label])")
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
    assert_eq!(
        done.select("[data-items]").attr("data-live").as_deref(),
        Some("items")
    );
    let before = (browser.store.head_seq(), browser.store.list().unwrap());
    browser.post(&form, 409, false).await;
    assert_eq!(
        before,
        (browser.store.head_seq(), browser.store.list().unwrap())
    );
}

/// An old address as a request that is not followed: the redirect itself.
async fn old_address(browser: &Browser, path: &str) -> Response {
    browser
        .app
        .clone()
        .oneshot(
            Request::get(path)
                .header("host", "localhost")
                .header("cookie", &browser.cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap()
}

/// The letters of the six todos of `store-basic` in the order a page lists them.
async fn letters(browser: &Browser, address: &str) -> String {
    let page = browser.get(address).await;
    page.select("[data-items] .tree-row:not(.muted) a.tree-title")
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
        .collect()
}

#[tokio::test]
async fn filters_and_sort_orders() {
    let browser = Browser::new().await;
    let page = browser
        .get("/items?kind=todo&workflow=simple&sort=due")
        .await;
    let form = page.select("form[data-filter]");
    let mut fields: Vec<(String, String)> = Vec::new();
    for field in form.select("input[name], select[name]").iter() {
        if field.is("[type=checkbox]") && !field.is("[checked]") {
            continue;
        }
        let value = if field.is("select") {
            field
                .select("option[selected]")
                .attr("value")
                .unwrap()
                .to_string()
        } else {
            field.attr("value").unwrap_or_default().to_string()
        };
        fields.push((field.attr("name").unwrap().to_string(), value));
    }
    assert!(fields.contains(&("workflow".into(), "simple".into())));
    for (key, value) in [("state", "all"), ("sort", "tree"), ("q", "PSU")] {
        fields.iter_mut().find(|(k, _)| k == key).unwrap().1 = value.into();
    }
    let query = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(&fields)
        .finish();
    let filtered = browser
        .get(&format!("{}?{query}", form.attr("action").unwrap()))
        .await;
    assert_eq!(
        filtered
            .select("[data-items] .tree-row:not(.muted) a.tree-title")
            .text()
            .as_ref(),
        "Order a replacement PSU"
    );
    for (old, expected) in [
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
        // Each old address is a redirect; the page it names lists what the old page listed.
        let response = old_address(&browser, &format!("/todos?{old}")).await;
        assert_eq!(response.status(), 302, "{old}");
        let target = response.headers()["location"].to_str().unwrap().to_owned();
        assert!(target.starts_with("/items?"), "{old}: {target}");
        assert_eq!(
            letters(&browser, &target).await,
            expected,
            "{old}: {target}"
        );
    }
}
