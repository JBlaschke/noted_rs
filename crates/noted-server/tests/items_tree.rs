//! Browser round trips of the tree page and the item reference (split from `tree_items.rs`).
#[allow(dead_code)] // each of the three test binaries uses a part of the shared browser
#[path = "dashboard_forms/by_fixture.rs"]
mod by_fixture;
use axum::http::header;
use by_fixture::{Browser, Form, document};
use dom_query::Document;
use noted_core::{Store, ops};
use noted_server::AppState;

#[tokio::test]
async fn damaged_tree_shows_lost_items_children_and_backlinks() {
    let b = Browser::new("store-damaged", false).await;
    let tree = b.get("/items").await;
    assert!(
        tree.select(".tree-actions a[href='/items/new?kind=note']")
            .exists()
    );
    assert!(
        tree.select(".tree-actions a[href='/items/new?kind=todo']")
            .exists()
    );
    assert!(!tree.select(".tree-row").text().contains("Add child"));
    let nav = tree.select(".tree-browser");
    for text in [
        "Lost and found",
        "Child of the orphan",
        "Unreadable items",
        "Its own parent",
    ] {
        assert!(nav.text().contains(text));
    }
    let cycle = nav
        .select("a")
        .iter()
        .find(|a| a.text().as_ref() == "Cycle, first half")
        .unwrap();
    let page = b.get(&cycle.attr("href").unwrap()).await;
    assert!(
        page.select(".backlinks a")
            .text()
            .contains("Cycle, second half")
    );
    assert!(
        page.select(".children a")
            .text()
            .contains("Below the cycle")
    );
}

#[tokio::test]
async fn dashboard_navigation_tracks_each_page() {
    let b = Browser::new("store-basic", false).await;
    assert_eq!(
        b.request("GET", "/login", "", 303).await.headers()[header::LOCATION],
        "/board"
    );
    let fixture_item = "/items/01M9SY6DNVZS8JAG15ZS5YMNRZ";
    let edit = format!("{fixture_item}/edit");
    for (page, section) in [
        ("/board", "/board"),
        ("/items", "/items"),
        (fixture_item, "/items"),
        (edit.as_str(), "/items"),
        ("/items?kind=todo&state=open&sort=due", "/items"),
        ("/items?sort=best", "/items"),
        ("/workflows", "/workflows"),
        ("/workflows/new-user-account", "/workflows"),
        ("/items/new", "/items/new"),
    ] {
        let doc = document(b.request("GET", page, "", 200).await).await;
        assert!(doc.select("header").text().contains("Cluster notes"));
        assert!(!doc.select("a[href='/sync']").exists());
        assert_eq!(
            doc.select(".tab-bar a")
                .iter()
                .map(|link| link.text().to_string())
                .collect::<Vec<_>>(),
            ["Board", "Items", "New"]
        );
        let current = format!("a[aria-current=page][href='{section}']");
        assert!(doc.select(&format!("header {current}")).exists(), "{page}");
        let mobile = if section == "/workflows" {
            ".more"
        } else {
            ".tab-bar"
        };
        assert!(
            doc.select(&format!("{mobile} {current}")).exists(),
            "{page}"
        );
        assert!(!doc.select(".tree-sidebar").exists());
    }
}

#[tokio::test]
async fn unchanged_requests_share_an_index_and_an_external_write_is_visible_immediately() {
    use std::sync::Arc;
    let mut state = None;
    let b = Browser::configured("store-basic", false, |cfg| {
        let app = AppState::new(&cfg).unwrap();
        state = Some(app.clone());
        app
    })
    .await;
    let state = state.unwrap();
    let before = state.index().await.unwrap();
    b.get("/items?q=unseen&sort=best").await;
    assert!(Arc::ptr_eq(&before, &state.index().await.unwrap()));
    let other = Store::open(b.store.dir()).unwrap();
    let (id, _) = ops::create_item(
        &other,
        &before,
        ops::NewItem {
            title: "Independent writer".into(),
            ..Default::default()
        },
        "fixture",
    )
    .unwrap();
    let search = b.get("/items?q=Independent+writer&sort=best").await;
    assert!(search.select(&format!("ol a[href='/items/{id}']")).exists());
    assert!(before.get(&id).is_none());
    assert!(state.index().await.unwrap().get(&id).is_some());
}

#[tokio::test]
async fn item_reference_and_badges_share_the_board_vocabulary() {
    use noted_core::{StageStatus, TodoState};
    use noted_server::pages::layout::{self, WorkState};

    let browser = Browser::new("store-basic", false).await;
    let index = noted_core::Index::build(&browser.store).unwrap();
    let id = "01M9SY6DNVZS8JAG15ZS5YMNRZ".parse().unwrap();
    let mut entry = index.get(&id).unwrap().clone();
    let doc = Document::from(layout::item_ref(&index, &entry).into_string());
    assert_eq!(doc.select(".item-ref a").text().as_ref(), entry.title);
    assert_eq!(doc.select(".badge").text().as_ref(), "◐ In progress");
    assert!(doc.select("progress").exists());
    assert!(!doc.select(".item-ref").text().contains(&id.to_string()));

    for (state, blocked, active, done, expected) in [
        (TodoState::Open, false, false, 0, WorkState::NotStarted),
        (TodoState::Open, false, false, 1, WorkState::InProgress),
        (TodoState::Open, false, true, 0, WorkState::InProgress),
        (TodoState::Open, true, false, 1, WorkState::Blocked),
        (TodoState::Done, false, false, 4, WorkState::Done),
        (TodoState::Cancelled, true, false, 1, WorkState::Cancelled),
    ] {
        let todo = entry.todo.as_mut().unwrap();
        todo.state = state;
        todo.blocked = blocked;
        todo.active = active;
        entry.progress.done = done;
        assert_eq!(layout::work_state(&entry), Some(expected));
        assert!(
            layout::state_badge(expected)
                .into_string()
                .contains(layout::state_words(expected))
        );
    }
    assert_eq!(layout::stage_words(StageStatus::Skipped), "Skipped");
    assert!(
        layout::stage_badge(StageStatus::Skipped)
            .into_string()
            .contains("⊖ Skipped")
    );
    let tags =
        Document::from(layout::labels(&["a&b / c".into()], &Default::default()).into_string());
    assert_eq!(
        tags.select("a").attr("href").unwrap().as_ref(),
        "/labels/a%26b%20%2F%20c"
    );
    let now = jiff::Timestamp::now();
    assert_eq!(layout::today(), noted_core::todo::local_date(now));
    let doc = Document::from(layout::timestamp(now).into_string());
    let time = doc.select("time");
    assert_eq!(time.attr("title"), time.attr("datetime"));
    assert_eq!(time.attr("datetime").unwrap().as_ref(), now.to_string());
    assert_eq!(
        time.text().as_ref(),
        jiff::tz::TimeZone::system()
            .to_datetime(now)
            .strftime("%-d %b %Y, %H:%M")
            .to_string()
    );
    let due = "2026-01-01".parse().unwrap();
    assert!(
        !layout::due_date(Some(due), due)
            .into_string()
            .contains("overdue")
    );
    assert!(
        layout::due_date(Some(due), "2026-01-02".parse().unwrap())
            .into_string()
            .contains(" · overdue")
    );
}

#[tokio::test]
async fn overdue_on_all_pages_uses_the_servers_civil_date() {
    // Set TZ only in a child: other tests in this binary also use the system clock.
    const CHILD: &str = "NOTED_TEST_OVERDUE_ZONE";
    if std::env::var_os(CHILD).is_none() {
        for zone in ["Etc/GMT+12", "Pacific/Kiritimati"] {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "overdue_on_all_pages_uses_the_servers_civil_date",
                ])
                .env("TZ", zone)
                .env(CHILD, "1")
                .status()
                .unwrap();
            assert!(status.success());
        }
        return;
    }
    let b = Browser::new("store-basic", false).await;
    let now = jiff::Timestamp::now();
    let utc = jiff::tz::Offset::UTC.to_datetime(now).date();
    let local = noted_core::todo::local_date(now);
    let due = utc.min(local);
    let path = "/items/01M9SY6DNVZS8JAG15ZS5YMNRZ";
    let edit = b.get(&format!("{path}/edit")).await;
    let mut form = Form::read(&edit, ".item-editor button");
    form.set("due", &due.to_string());
    b.submit(&form, 303).await;
    for (page, container) in [
        (path, "[data-item-values]"),
        ("/board", "article"),
        ("/items?kind=todo&state=open&sort=due", "article"),
        ("/items", ".tree-row"),
        ("/items/01M6DPMPN23TA05G041K85P5Y0", ".children li"),
    ] {
        let doc = b.get(page).await;
        let selector = if page == path {
            format!("{container} .due")
        } else {
            format!("{container}:has(a[href='{path}']) .due")
        };
        let badge = doc.select(&selector);
        assert_eq!(badge.length(), 1, "{page}");
        assert_eq!(badge.text().contains("overdue"), due < local, "{page}");
    }
}

mod items_page {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use axum::response::Response;
    use noted_core::{Index, ItemFilter, Preset};
    use tower::ServiceExt;

    async fn send(b: &Browser, method: &str, path: &str, extra: &[(&str, &str)]) -> Response {
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header("host", "localhost");
        if !b.cookie.is_empty() {
            request = request.header("cookie", &b.cookie);
        }
        for (name, value) in extra {
            request = request.header(*name, *value);
        }
        b.app
            .clone()
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap()
    }

    const SAME: [(&str, &str); 1] = [("sec-fetch-site", "same-origin")];

    fn location(response: &Response) -> String {
        response.headers()[header::LOCATION]
            .to_str()
            .unwrap()
            .to_owned()
    }

    #[tokio::test]
    async fn old_addresses_redirect_with_their_filters_mapped() {
        let b = Browser::new("store-basic", false).await;
        let id = "01M9SY6DNVZS8JAG15ZS5YMNRZ";
        for (old, new) in [
            ("/tree", "/items".to_owned()),
            ("/tree?x=1", "/items".to_owned()),
            (&format!("/tree/{id}"), format!("/items?root={id}")),
            ("/tree/not-an-id", "/items?root=not-an-id".to_owned()),
            ("/todos", "/items?kind=todo&state=open&sort=due".into()),
            (
                "/todos?view=blocked&tag=hpc&workflow=simple&sort=updated",
                "/items?kind=todo&state=blocked&label=hpc&workflow=simple&sort=updated".into(),
            ),
            (
                "/todos?view=bogus&sort=bogus&junk=1",
                "/items?kind=todo&state=open&sort=due".into(),
            ),
            (
                "/todos?view=all&sort=tree&q=a%20b",
                "/items?q=a%20b&kind=todo".into(),
            ),
            (
                "/todos?tag=&workflow=&q=",
                "/items?kind=todo&state=open&sort=due".into(),
            ),
            ("/search?q=slurm", "/items?q=slurm&sort=best".into()),
            ("/search", "/items?sort=best".into()),
            (
                "/search?q=a%26b+c&other=1",
                "/items?q=a%26b%20c&sort=best".into(),
            ),
        ] {
            let response = b.request("GET", old, "", 302).await;
            assert_eq!(location(&response), new, "{old}");
            assert_eq!(
                b.request("POST", old.split('?').next().unwrap(), "", 405)
                    .await
                    .status(),
                405
            );
        }
    }

    #[tokio::test]
    async fn old_addresses_without_a_session_go_to_the_login_as_written() {
        let b = Browser::new("store-basic", true).await;
        for (old, next) in [
            ("/tree", "%2Ftree"),
            ("/todos?view=all", "%2Ftodos%3Fview%3Dall"),
            ("/search?q=x", "%2Fsearch%3Fq%3Dx"),
        ] {
            let response = b
                .app
                .clone()
                .oneshot(
                    Request::get(old)
                        .header("host", "localhost")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), 303, "{old}");
            assert_eq!(location(&response), format!("/login?next={next}"));
        }
    }

    #[tokio::test]
    async fn the_page_is_a_get_form_beside_a_live_list() {
        let b = Browser::new("store-basic", false).await;
        let page = b.get("/items").await;
        let form = page.select("form[data-filter]");
        assert!(form.is("[data-draft][method=get][action='/items']"));
        assert!(form.select("button[type=submit]").text().contains("Apply"));
        let items = page.select("[data-items]");
        assert_eq!(items.length(), 1);
        assert!(items.is("[data-live=items]"));
        assert!(!items.select("[data-draft], form[data-filter]").exists());
        assert!(form.select("[data-items]").is_empty());
        assert!(page.select("[data-peek]").exists());
        for (name, words) in [
            (
                "due",
                ["Any", "Overdue", "This week", "Has a date", "No date"].as_slice(),
            ),
            (
                "sort",
                [
                    "Tree order",
                    "Best match",
                    "Due date",
                    "Last change",
                    "Title",
                ]
                .as_slice(),
            ),
        ] {
            let options: Vec<String> = form
                .select(&format!("select[name={name}] option"))
                .iter()
                .map(|o| o.text().to_string())
                .collect();
            assert_eq!(options, words, "{name}");
        }
        assert!(form.select("input[type=search][name=q]").exists());
        assert!(form.select("select[name=kind]").exists());
        assert!(form.select("select[name=state]").exists());
        assert!(form.select("[data-pop] [data-pick=label]").exists());
        assert!(!form.select("[name=workflow]").exists());
        assert!(page.select("[data-tree-node]").exists());
        assert!(
            page.select("details[data-tree-node][open][id^='tree-']")
                .exists()
        );
    }

    #[tokio::test]
    async fn chips_presets_and_clear_all_carry_the_filter_and_no_other_key() {
        let b = Browser::new("store-basic", false).await;
        let page = b
            .get("/items?q=%20psu%20&kind=todo&state=blocked&label=b&label=a&due=overdue&sort=updated&junk=1")
            .await;
        let chips = page.select("form[data-filter] .chips");
        let texts: Vec<String> = chips
            .select(".chip")
            .iter()
            .map(|c| c.text().split_whitespace().collect::<Vec<_>>().join(" "))
            .collect();
        assert_eq!(
            texts,
            [
                "Search: “psu” ✕",
                "Kind: Todos ✕",
                "State: Blocked ✕",
                "Label: a ✕",
                "Label: b ✕",
                "Due: Overdue ✕",
                "Sort: Last change ✕"
            ]
        );
        let without = chips
            .select(".chip a")
            .iter()
            .map(|a| a.attr("href").unwrap().to_string())
            .collect::<Vec<_>>();
        assert_eq!(
            without,
            [
                "/items?kind=todo&state=blocked&label=a&label=b&due=overdue&sort=updated",
                "/items?q=%20psu%20&state=blocked&label=a&label=b&due=overdue&sort=updated",
                "/items?q=%20psu%20&kind=todo&label=a&label=b&due=overdue&sort=updated",
                "/items?q=%20psu%20&kind=todo&state=blocked&label=b&due=overdue&sort=updated",
                "/items?q=%20psu%20&kind=todo&state=blocked&label=a&due=overdue&sort=updated",
                "/items?q=%20psu%20&kind=todo&state=blocked&label=a&label=b&sort=updated",
                "/items?q=%20psu%20&kind=todo&state=blocked&label=a&label=b&due=overdue",
            ]
        );
        assert!(without.iter().all(|href| !href.contains("junk")));
        assert_eq!(
            chips.select("a.clear-all").attr("href").unwrap().as_ref(),
            "/items"
        );
        let presets = page.select("nav[aria-label=Presets] a");
        let names: Vec<String> = presets.iter().map(|a| a.text().to_string()).collect();
        assert_eq!(names, ["All", "Open todos", "Blocked", "Overdue", "Done"]);
        for (link, preset) in presets.iter().zip([
            Preset::All,
            Preset::OpenTodos,
            Preset::Blocked,
            Preset::Overdue,
            Preset::Done,
        ]) {
            let query = ItemFilter::preset(preset).to_query();
            let expected = if query.is_empty() {
                "/items".to_owned()
            } else {
                format!("/items?{query}")
            };
            assert_eq!(link.attr("href").unwrap().as_ref(), expected);
        }
        let blocked = b.get("/items?kind=todo&state=blocked&sort=due").await;
        let current: Vec<String> = blocked
            .select("nav[aria-label=Presets] a[aria-current=page]")
            .iter()
            .map(|a| a.text().to_string())
            .collect();
        assert_eq!(current, ["Blocked"]);
        assert!(!b.get("/items").await.select(".chips").exists());
    }

    #[tokio::test]
    async fn workflow_is_a_chip_with_a_hidden_field_and_no_control() {
        let b = Browser::new("store-basic", false).await;
        let page = b.get("/items?workflow=simple&kind=todo").await;
        let form = page.select("form[data-filter]");
        assert!(
            !form
                .select("select[name=workflow], input[type=text][name=workflow]")
                .exists()
        );
        assert_eq!(
            form.select("input[type=hidden][name=workflow]")
                .attr("value")
                .unwrap()
                .as_ref(),
            "simple"
        );
        let chip = form
            .select(".chip")
            .iter()
            .find(|c| c.text().contains("Workflow:"))
            .unwrap();
        assert_eq!(
            chip.select("a").attr("href").unwrap().as_ref(),
            "/items?kind=todo"
        );
        assert_eq!(
            form.select("a.clear-all").attr("href").unwrap().as_ref(),
            "/items"
        );
        let unknown = b.get("/items?workflow=no-such-flow").await;
        assert!(
            unknown
                .select(".chip")
                .text()
                .contains("Workflow: no-such-flow")
        );
        assert!(unknown.select("[data-items]").text().contains("0 of"));
        assert!(unknown.select("[data-items] [data-item]").is_empty());
    }

    #[tokio::test]
    async fn an_unknown_value_is_dropped_and_a_missing_root_says_so() {
        let b = Browser::new("store-basic", false).await;
        let page = b
            .get(
                "/items?kind=bogus&state=nope&sort=zzz&due=x&label=%00&root=nonsense&open=nonsense",
            )
            .await;
        assert!(
            !page
                .select(".chips .chip a:not(.clear-all)")
                .text()
                .contains("Kind")
        );
        assert!(
            page.select("select[name=kind] option[selected]")
                .attr("value")
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            page.select("select[name=state] option[selected]")
                .attr("value")
                .unwrap()
                .as_ref(),
            "all"
        );
        assert_eq!(
            page.select("select[name=sort] option[selected]")
                .attr("value")
                .unwrap()
                .as_ref(),
            "tree"
        );
        assert!(page.select("[data-items]").text().contains("No such item"));
        let gone = b.get("/items?root=01M9SY6DNVZS8JAG15ZS5YMNRQ").await;
        assert!(gone.select("[data-items]").text().contains("No such item"));
        let fine = b.get("/items?sort=zzz&state=nope").await;
        assert!(!fine.select("[data-items]").text().contains("No such item"));
        assert!(fine.select("[data-items] [data-item]").exists());
    }

    fn nested(index: &Index) -> (noted_core::Entry, noted_core::Entry) {
        let child = index
            .entries()
            .iter()
            .find(|e| {
                e.parent.is_some_and(|p| index.get(&p).is_some()) && {
                    let filter =
                        ItemFilter::from_query(&format!("q={}", e.title.replace(' ', "+")));
                    let rows = index
                        .items(&filter, "2026-01-01".parse().unwrap(), 2000)
                        .rows;
                    rows.iter().filter(|r| r.matched).count() == 1
                }
            })
            .map(|e| noted_core::Entry::clone(e))
            .unwrap();
        let parent = index.get(&child.parent.unwrap()).unwrap().clone();
        (parent, child)
    }

    #[tokio::test]
    async fn a_match_below_a_collapsed_branch_shows_its_ancestors_muted_and_the_branch_open() {
        let b = Browser::new("store-basic", false).await;
        let index = Index::build(&b.store).unwrap();
        let (parent, child) = nested(&index);
        let query = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("q", &child.title)
            .finish();
        let page = b.get(&format!("/items?{query}")).await;
        let row =
            |id: &noted_core::ItemId| page.select(&format!("[data-items] [data-item='{id}']"));
        assert!(row(&child.id).exists(), "the match is drawn");
        assert!(!row(&child.id).is("[class~=muted]"));
        assert!(
            row(&parent.id).is("[class~=muted]"),
            "its ancestor is muted"
        );
        assert!(
            page.select(&format!(
                "details[data-tree-node]:has(> summary [data-item='{}']) [data-item='{}']",
                parent.id, child.id
            ))
            .exists()
        );
        assert!(
            page.select(&format!(
                "details[data-tree-node][open]:has(> summary [data-item='{}'])",
                parent.id
            ))
            .exists(),
            "the branch with the match is open"
        );
        let tree = page.select("[data-items] .tree-row:not(.muted)").length();
        assert!(tree >= 1);
    }

    #[tokio::test]
    async fn a_fresh_load_with_a_filter_draws_every_branch_open_so_every_match_is_visible() {
        let b = Browser::new("store-v12", false).await;
        for query in [
            "kind=todo",
            "q=lovelace",
            "kind=todo&state=open",
            "label=hpc",
        ] {
            let page = b.get(&format!("/items?{query}")).await;
            let count = page.select("[data-items] .items-count").text().to_string();
            let matches: usize = count.split(" of ").next().unwrap().trim().parse().unwrap();
            assert!(matches > 0, "{query}: {count}");
            let branches = page.select("[data-items] details[data-tree-node]");
            assert!(
                branches.exists(),
                "{query}: the fixture has a branch to fold"
            );
            assert_eq!(
                page.select("[data-items] details[data-tree-node]:not([open])")
                    .length(),
                0,
                "{query}: a folded branch on load"
            );
            assert_eq!(
                page.select("[data-items] .tree-row:not(.muted)").length(),
                matches,
                "{query}: {count}"
            );
        }
    }

    #[tokio::test]
    async fn any_other_sort_is_a_flat_list_with_the_parents_title() {
        let b = Browser::new("store-basic", false).await;
        let index = Index::build(&b.store).unwrap();
        let (parent, child) = nested(&index);
        for sort in ["title", "updated", "due"] {
            let page = b.get(&format!("/items?sort={sort}")).await;
            assert!(
                !page.select("[data-items] details[data-tree-node]").exists(),
                "{sort}"
            );
            let row = page.select(&format!("[data-items] [data-item='{}']", child.id));
            assert!(row.exists(), "{sort}");
            assert!(
                row.select(".item-parent").text().contains(&parent.title),
                "{sort}"
            );
            assert!(row.select("a.tree-title").attr("title").is_some());
        }
        let titles: Vec<String> = b
            .get("/items?sort=title")
            .await
            .select("[data-items] a.tree-title span")
            .iter()
            .map(|t| t.text().to_lowercase())
            .collect();
        let mut sorted = titles.clone();
        sorted.sort();
        assert_eq!(titles, sorted);
    }

    #[tokio::test]
    async fn lost_items_follow_the_others_under_lost_and_found() {
        let b = Browser::new("store-damaged", false).await;
        let page = b.get("/items").await;
        let list = page.select("[data-items] .items-list");
        let html = list.html().to_string();
        let heading = html.find("Lost and found").unwrap();
        let lost = html.find("Child of the orphan").unwrap();
        assert!(heading < lost);
        assert!(html.contains("Cycle, first half"));
        let flat = b.get("/items?sort=title").await;
        assert!(
            flat.select("[data-items] .items-list")
                .text()
                .contains("Lost and found")
        );
    }

    #[tokio::test]
    async fn the_count_line_and_the_bound_are_said() {
        let b = Browser::new("store-basic", false).await;
        let index = Index::build(&b.store).unwrap();
        let total = index.entries().len();
        let page = b.get("/items").await;
        assert_eq!(
            page.select("[data-items] .items-count").text().as_ref(),
            format!("{total} of {total} items")
        );
        let narrowed = b.get("/items?kind=todo&state=blocked").await;
        let line = narrowed
            .select("[data-items] .items-count")
            .text()
            .to_string();
        assert!(line.ends_with(&format!(" of {total} items")), "{line}");
        assert!(!line.contains("narrow the filter"));
        assert_eq!(noted_core::limits::MAX_ITEM_ROWS, 2000);
    }

    #[tokio::test]
    async fn the_page_without_a_script_filters_by_its_form() {
        let b = Browser::new("store-basic", false).await;
        let page = b.get("/items").await;
        let mut pairs: Vec<(String, String)> = Vec::new();
        let form = page.select("form[data-filter]");
        for field in form.select("input[name], select[name]").iter() {
            let name = field.attr("name").unwrap().to_string();
            if field.is("input[type=checkbox]") && !field.is("[checked]") {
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
            pairs.push((name, value));
        }
        let set = |pairs: &mut Vec<(String, String)>, key: &str, value: &str| {
            pairs.iter_mut().find(|(k, _)| k == key).unwrap().1 = value.into();
        };
        set(&mut pairs, "kind", "todo");
        set(&mut pairs, "state", "all");
        set(&mut pairs, "sort", "title");
        pairs.push(("label".into(), "maintenance".into()));
        let query = url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs(&pairs)
            .finish();
        let action = form.attr("action").unwrap().to_string();
        let result = b.get(&format!("{action}?{query}")).await;
        let titles = result
            .select("[data-items] a.tree-title span")
            .iter()
            .map(|t| t.text().to_string())
            .collect::<Vec<_>>();
        assert_eq!(titles.len(), 1, "{titles:?}");
        assert!(titles[0].contains("Maintenance"));
        assert!(result.select(".chip").text().contains("Label: maintenance"));
        assert!(
            result
                .select("input[type=checkbox][name=label][value=maintenance][checked]")
                .exists()
        );
    }

    #[tokio::test]
    async fn post_items_still_creates_an_item() {
        let b = Browser::new("store-basic", false).await;
        let editor = b.get("/items/new").await;
        let form = Form::read(&editor, ".item-editor button");
        assert_eq!(form.action, "/items");
        let path = b.create("Made through the Items address", "").await;
        let found = b
            .get("/items?q=Made+through+the+Items+address&sort=best")
            .await;
        assert!(
            found
                .select(&format!("[data-items] a[href='{path}']"))
                .exists()
        );
    }

    #[tokio::test]
    async fn peek_is_a_fragment_that_needs_a_session_and_the_same_origin() {
        let b = Browser::new("store-basic", true).await;
        let id = "01M9SY6DNVZS8JAG15ZS5YMNRZ";
        let before = (b.store.head_seq(), b.store.list().unwrap());
        let ok = send(&b, "GET", &format!("/items/{id}/peek"), &SAME).await;
        assert_eq!(ok.status(), 200);
        assert_eq!(ok.headers()[header::CACHE_CONTROL], "no-store");
        let fragment = document(ok).await;
        assert!(!fragment.select("header.site, nav, .tab-bar, main").exists());
        let article = fragment.select("article.peek");
        assert!(article.select("h2").text().contains("Lovelace"));
        assert!(article.select(".badge").exists());
        assert!(article.select("progress").exists());
        assert!(article.select("a.label").exists());
        assert!(article.select(".markdown").exists());
        assert!(article.select(".peek-stages li .badge").exists());
        assert_eq!(
            article.select("a.btn").attr("href").unwrap().as_ref(),
            format!("/items/{id}")
        );

        let anonymous = b
            .app
            .clone()
            .oneshot(
                Request::get(format!("/items/{id}/peek"))
                    .header("host", "localhost")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(anonymous.status(), 401);
        for (name, value) in [
            ("origin", "http://elsewhere.example"),
            ("sec-fetch-site", "cross-site"),
        ] {
            let cross = send(&b, "GET", &format!("/items/{id}/peek"), &[(name, value)]).await;
            assert_eq!(cross.status(), 403, "{name}");
        }
        let same = send(
            &b,
            "GET",
            &format!("/items/{id}/peek"),
            &[
                ("origin", "http://localhost"),
                ("sec-fetch-site", "same-origin"),
            ],
        )
        .await;
        assert_eq!(same.status(), 200);

        for missing in ["01M9SY6DNVZS8JAG15ZS5YMNRQ", "not-an-id"] {
            let gone = send(&b, "GET", &format!("/items/{missing}/peek"), &SAME).await;
            assert_eq!(gone.status(), 404, "{missing}");
            assert_eq!(gone.headers()[header::CACHE_CONTROL], "no-store");
            assert!(
                document(gone)
                    .await
                    .select("p")
                    .text()
                    .contains("No such item")
            );
        }
        assert_eq!(
            send(&b, "POST", &format!("/items/{id}/peek"), &SAME)
                .await
                .status(),
            405
        );
        assert_eq!(before, (b.store.head_seq(), b.store.list().unwrap()));
    }

    /// Every file under the store directory, `.noted/` included, with its bytes.
    fn files_of(store: &Store) -> std::collections::BTreeMap<std::path::PathBuf, Vec<u8>> {
        fn walk(
            dir: &std::path::Path,
            out: &mut std::collections::BTreeMap<std::path::PathBuf, Vec<u8>>,
        ) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    walk(&path, out);
                } else {
                    out.insert(path.clone(), std::fs::read(&path).unwrap());
                }
            }
        }
        let mut out = std::collections::BTreeMap::new();
        walk(store.dir(), &mut out);
        out
    }

    #[tokio::test]
    async fn peek_writes_nothing_for_an_item_a_missing_item_or_no_session() {
        let b = Browser::new("store-basic", true).await;
        let id = "01M9SY6DNVZS8JAG15ZS5YMNRZ";
        let before = files_of(&b.store);
        let seq = b.store.head_seq();
        assert!(!before.is_empty());

        let ok = send(&b, "GET", &format!("/items/{id}/peek"), &SAME).await;
        assert_eq!(ok.status(), 200);
        let gone = send(&b, "GET", "/items/01M9SY6DNVZS8JAG15ZS5YMNRQ/peek", &SAME).await;
        assert_eq!(gone.status(), 404);
        let anonymous = b
            .app
            .clone()
            .oneshot(
                Request::get(format!("/items/{id}/peek"))
                    .header("host", "localhost")
                    .header("sec-fetch-site", "same-origin")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(anonymous.status(), 401);

        let after = files_of(&b.store);
        let written: Vec<_> = before
            .keys()
            .chain(after.keys())
            .filter(|path| before.get(*path) != after.get(*path))
            .collect();
        assert!(written.is_empty(), "peek wrote {written:?}");
        assert_eq!(b.store.head_seq(), seq);
    }

    #[tokio::test]
    async fn peek_escapes_markup_in_a_title_a_label_and_the_body() {
        let b = Browser::new("store-basic", false).await;
        let index = Index::build(&b.store).unwrap();
        let (id, _) = noted_core::ops::create_item(
            &b.store,
            &index,
            noted_core::ops::NewItem {
                title: "<img src=x onerror=alert(1)> & <b>bold</b>".into(),
                body: "<script>alert(2)</script> and [x](javascript:alert(3))\n".into(),
                ..Default::default()
            },
            "fixture",
        )
        .unwrap();
        let response = send(&b, "GET", &format!("/items/{id}/peek"), &SAME).await;
        assert_eq!(response.status(), 200);
        let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
            .await
            .unwrap();
        let html = String::from_utf8(bytes.to_vec()).unwrap();
        assert!(html.contains("&lt;img src=x onerror=alert(1)&gt; &amp; &lt;b&gt;bold&lt;/b&gt;"));
        assert!(!html.contains("<img") && !html.contains("<script") && !html.contains("<b>"));
        assert!(!html.contains("href=\"javascript:"));
    }
}

const ITEMS_JS_MODEL: &str = r####"
const fs = require('fs');
const source = fs.readFileSync(process.argv[1], 'utf8');
const failures = [];
const check = (ok, what) => { if (!ok) failures.push(what); };

class El {
  constructor(tag, attrs = {}) {
    this.tag = tag; this.attrs = attrs; this.children = []; this.parent = null;
    this.listeners = {}; this.hidden = 'hidden' in attrs; this.value = ''; this.name = attrs.name || '';
    this.type = attrs.type || ''; this.submits = 0; this.focused = 0; this.dataset = {};
    for (const [k, v] of Object.entries(attrs)) if (k.startsWith('data-item')) this.dataset.item = v;
  }
  add(child) { child.parent = this; this.children.push(child); return child; }
  contains(other) { for (let e = other; e; e = e.parent) if (e === this) return true; return false; }
  matches(selector) {
    return selector.split(',').map(s => s.trim()).some(part => {
      if (!part || part.includes(' ') || part.includes(':')) return false;
      const tag = /^[a-z]+/.exec(part)?.[0];
      if (tag && tag !== this.tag) return false;
      for (const m of part.matchAll(/\[([a-z-]+)(?:=([^\]]+))?\]/g)) {
        if (!(m[1] in this.attrs)) return false;
        if (m[2] !== undefined && this.attrs[m[1]] !== m[2]) return false;
      }
      return true;
    });
  }
  closest(selector) {
    if (selector === '[data-items] [data-item]') {
      for (let e = this; e; e = e.parent) {
        if ('data-item' in e.attrs) for (let a = e.parent; a; a = a.parent) if ('data-items' in a.attrs) return e;
      }
      return null;
    }
    for (let e = this; e; e = e.parent) if (e.matches(selector)) return e;
    return null;
  }
  all(test, out = []) { for (const c of this.children) { if (test(c)) out.push(c); c.all(test, out); } return out; }
  querySelector(selector) {
    if (selector === 'input[type=search][name=q]') return this.all(e => e.tag === 'input' && e.type === 'search' && e.name === 'q')[0] || null;
    return this.all(e => e.matches(selector))[0] || null;
  }
  get elements() { return this.all(e => e.name); }
  get childNodes() { return this.children; }
  replaceChildren(...nodes) { this.children = []; for (const n of nodes) this.add(n); }
  setAttribute(name, value) { this.attrs[name] = value; }
  removeAttribute(name) { delete this.attrs[name]; }
  addEventListener(type, fn) { (this.listeners[type] ||= []).push(fn); }
  requestSubmit() { this.submits += 1; fire(this, 'submit', {target: this}); }
  focus() { this.focused += 1; document.activeElement = this; }
  select() { this.selected = true; }
  getBoundingClientRect() { return {left: 0}; }
}
function fire(el, type, event) {
  event.defaultPrevented = false;
  event.preventDefault = () => { event.defaultPrevented = true; };
  for (const fn of el.listeners[type] || []) fn(event);
  return event;
}

const main = new El('main');
const form = main.add(new El('form', {'data-filter': '', 'data-draft': ''}));
const search = form.add(new El('input', {type: 'search', name: 'q'}));
const kind = form.add(new El('select', {name: 'kind'}));
const pickSearch = form.add(new El('input', {type: 'search', 'data-pick-search': ''}));
const live = main.add(new El('div', {'data-live': 'items', 'data-items': ''}));
const row = live.add(new El('article', {'data-item': 'ID1'}));
const empty = row.add(new El('span'));
const link = row.add(new El('a', {href: '/items/ID1'}));
const row2 = live.add(new El('article', {'data-item': 'ID2'}));
const pane = main.add(new El('aside', {'data-peek': '', hidden: ''}));
const outside = new El('div');

const timers = [];
const fetched = [];
const replaced = [];
let wide = true;
const media = {get matches() { return wide; }, addEventListener() {}};
const document = {
  activeElement: null, listeners: {},
  querySelector: s => s === 'main' ? main : main.querySelector(s),
  querySelectorAll: s => s === '[data-items] [data-item]' ? live.all(e => 'data-item' in e.attrs) : [],
  addEventListener(type, fn) { (this.listeners[type] ||= []).push(fn); },
};
function key(target, k) { return fire(document, 'keydown', {key: k, target}); }
function click(target, extra = {}) { return fire(document, 'click', {target, button: 0, clientX: 100, ...extra}); }
function fire_(el, type, event) { return fire(el, type, event); }
const store = {};
let search_ = '';
globalThis.document = document;
globalThis.window = {matchMedia: () => media};
globalThis.location = {href: 'http://localhost/items?kind=todo' + search_};
globalThis.history = {state: null, replaceState(_s, _t, url) { replaced.push(String(url)); globalThis.location.href = String(url); }};
globalThis.sessionStorage = {getItem: k => store[k] ?? null, setItem: (k, v) => { store[k] = v; }, removeItem: k => { delete store[k]; }};
globalThis.setTimeout = (fn, ms) => { timers.push({fn, ms, live: true}); return timers.length; };
globalThis.clearTimeout = id => { if (timers[id - 1]) timers[id - 1].live = false; };
globalThis.fetch = async url => {
  fetched.push(url);
  return {ok: !String(url).includes('MISSING'), text: async () => '<p>preview</p>'};
};
globalThis.DOMParser = class { parseFromString() { const body = new El('body'); body.add(new El('p')); return {body}; } };
const run = () => (0, eval)(source);
const settle = () => new Promise(resolve => setImmediate(resolve));

(async () => {
  run();
  // `/` outside a field focuses the search; inside a field it types.
  check(key(outside, '/').defaultPrevented && search.focused === 1, '/ focuses the search');
  check(!key(search, '/').defaultPrevented && search.focused === 1, '/ in a field is left alone');
  // The form applies 250 ms after the last change; the picker's own search never applies it.
  fire(form, 'input', {target: pickSearch});
  check(timers.length === 0, 'a control without a name starts no timer');
  fire(form, 'input', {target: search});
  fire(form, 'input', {target: search});
  const live_ = timers.filter(t => t.live);
  check(live_.length === 1 && live_[0].ms === 250, 'one 250 ms timer after two inputs');
  document.activeElement = search;
  live_[0].live = false;
  live_[0].fn();
  check(form.submits === 1, 'the form is submitted once');
  check(JSON.parse(store['noted-items-focus']).name === 'q', 'the focused control is kept for the next page');
  fire(form, 'change', {target: kind});
  fire(form, 'submit', {target: form});
  check(timers.filter(t => t.live).length === 0, 'a submit cancels the timer');
  // The preview pane.
  click(link);
  click(form);
  await settle();
  check(fetched.length === 0, 'a link or a control does not open the pane');
  click(empty);
  await settle();
  check(fetched.join() === '/items/ID1/peek', 'a click on the empty part fetches the peek');
  check(!pane.hidden && pane.children.length === 1, 'the pane shows the fragment');
  check(replaced.at(-1).endsWith('open=ID1'), 'the address names the open item');
  check(row.attrs['aria-current'] === 'true' && !('aria-current' in row2.attrs), 'the row is marked');
  click(empty);
  check(pane.hidden && !replaced.at(-1).includes('open='), 'a second click closes the pane');
  click(row2);
  await settle();
  key(outside, 'Escape');
  check(pane.hidden, 'Escape closes the pane');
  wide = false;
  fetched.length = 0;
  click(row);
  await settle();
  check(fetched.length === 0 && pane.hidden, 'below 1280 px nothing is fetched');
  // open=ID on load.
  wide = true;
  globalThis.location.href = 'http://localhost/items?open=ID2';
  document.listeners = {};
  run();
  await settle();
  check(fetched.join() === '/items/ID2/peek' && !pane.hidden, 'open=ID opens the pane on load');
  if (failures.length) { console.log(failures.join('\n')); process.exit(1); }
  console.log('model ok');
  process.exit(0);
})();
"####;

#[test]
#[ignore = "needs Node; the report shows the run"]
fn items_js_keeps_its_rules_in_a_model_of_the_dom() {
    let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/js/items.js");
    let output = std::process::Command::new("node")
        .args(["-e", ITEMS_JS_MODEL, "--"])
        .arg(&script)
        .output()
        .unwrap();
    assert!(
        output.status.success() && String::from_utf8_lossy(&output.stdout).contains("model ok"),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
