//! The parent tree (WP-154, D46): the markup of `parent_tree` in the Move pop-over of the item
//! page, the Parent field of the editor and new-item pages, and the wider view
//! `GET /items/{id}/move`; the posts that go with them.
#[allow(dead_code)] // each of the test binaries uses a part of the shared browser
#[path = "dashboard_forms/by_fixture.rs"]
mod by_fixture;
use by_fixture::{Browser, Form, copy, document};
use dom_query::Document;
use noted_core::{ItemId, Store, limits, ops};
use std::{fs, path::Path};

const N1: &str = "01M8RQKRF80000000000000001";
const T1: &str = "01M8RQKSEG0000000000000002";
const T2: &str = "01M8RQKTDR0000000000000003";
const T3: &str = "01M8RQKVD00000000000000004";
const T4: &str = "01M8RQKWC80000000000000005";
const T5: &str = "01M8RQKXBG0000000000000006";
const T6: &str = "01M8RQKYAR0000000000000007";
const T7: &str = "01M8RQKZA00000000000000008";
const N2: &str = "01M8RQM0980000000000000009";

const HEALTHY_ROOT: &str = "01M7W37D0YW87APZXF4CKGN2K7";
const ORPHAN: &str = "01M7YRRV47SC3MYP5G1W8HS6JR";
const ORPHAN_PARENT: &str = "01M6B8TER0YD1GNTSKF69634DV";
const ORPHANS_CHILD: &str = "01M7YTFRPJT2ZXBPQ4XYC395A2";
const CYCLE_FIRST: &str = "01M81EKCZ9AKA6Y2JTV8AHBPF4";
const CYCLE_SECOND: &str = "01M81GWN9J12GPXZGBRCBVC9KW";
const BELOW_CYCLE: &str = "01M81K5WSDABTP67NVX016Q3J2";
const ITS_OWN_PARENT: &str = "01M83PPHJ9HDZ4CG6V8A1ZM9H1";

fn fixture(name: &str) -> String {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
        .to_str()
        .unwrap()
        .to_owned()
}

/// A scratch copy of a fixture that `Browser` copies once more; `extra` writes more items.
fn scratch(base: &str, extra: impl FnOnce(&Path)) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    copy(Path::new(&fixture(base)), dir.path());
    extra(dir.path());
    dir
}

fn write_item(dir: &Path, n: u128, title: &str, parent: Option<u128>) -> ItemId {
    let id = ItemId::from_parts(0, n);
    let parent = parent
        .map(|p| format!("parent = \"{}\"\n", ItemId::from_parts(0, p)))
        .unwrap_or_default();
    let doc = format!(
        "+++\nid = \"{id}\"\nkind = \"note\"\ntitle = \"{title}\"\n{parent}position = \"U\"\n\
         tags = []\ncreated = \"1970-01-01T00:00:00Z\"\nupdated = \"1970-01-01T00:00:00Z\"\n+++\n\nBody.\n"
    );
    fs::create_dir_all(dir.join("items")).unwrap();
    fs::write(dir.join(format!("items/{id}.md")), doc).unwrap();
    id
}

/// An empty store that `Store::init` made, with the items that `fill` writes.
fn generated(fill: impl FnOnce(&Path)) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    drop(Store::init(dir.path(), "parents").unwrap());
    fill(dir.path());
    dir
}

fn path_of(dir: &tempfile::TempDir) -> String {
    dir.path().to_str().unwrap().to_owned()
}

async fn browser(dir: &tempfile::TempDir) -> Browser {
    Browser::new(&path_of(dir), false).await
}

fn values(doc: &Document, radios: &str) -> Vec<String> {
    doc.select(radios)
        .iter()
        .map(|r| r.attr("value").unwrap_or_default().to_string())
        .collect()
}

const RADIOS: &str = "[data-tree] input[type=radio][name=parent]";
const TICKED: &str = "[data-tree] input[type=radio][name=parent][checked]";

fn row(doc: &Document, id: &str) -> String {
    doc.select(&format!("[data-tree] li[data-tree-item='{id}']"))
        .first()
        .text()
        .to_string()
}

/// The "Chosen" line of the panel: the path of the ticked row. The Parent field of the editor
/// has a value line of its own (`data-tree-chosen=title`, the title only), read by `chosen_value`.
fn chosen_line(doc: &Document) -> String {
    let all: Vec<String> = doc
        .select("[data-tree-chosen]:not([data-tree-chosen=title])")
        .iter()
        .map(|c| c.text().trim().to_owned())
        .collect();
    assert!(
        !all.is_empty() && all.iter().all(|c| *c == all[0]),
        "{all:?}"
    );
    all[0].clone()
}

/// The value line of the Parent field of the editor: the title that is chosen, and its path.
fn chosen_value(doc: &Document) -> (String, String) {
    let line = doc.select("[data-tree-chosen=title]");
    assert_eq!(line.length(), 1);
    (
        line.text().trim().to_owned(),
        line.attr("title").unwrap_or_default().to_string(),
    )
}

/// The deepest of the rows and their parts, counted in ancestors: how far the markup nests.
fn element_depth(doc: &Document) -> usize {
    doc.select("input, li, details, ul, label, span")
        .nodes()
        .iter()
        .map(|node| node.ancestors_it(None).count())
        .max()
        .unwrap_or(0)
}

/// `depth` items in a chain (`Level 1` is a root) and `Mover` under the last: the id of `Mover`.
fn chain(dir: &Path, depth: u128) -> ItemId {
    for n in 1..=depth {
        write_item(dir, n, &format!("Level {n}"), (n > 1).then(|| n - 1));
    }
    write_item(dir, depth + 1, "Mover", Some(depth))
}

fn level(n: u128) -> String {
    ItemId::from_parts(0, n).to_string()
}

/// The second line "in PARENT" of the row of `id` itself (not of a row below it).
fn in_line(doc: &Document, id: &str) -> Option<String> {
    let own = doc.select(&format!(
        "li[data-tree-item='{id}'] > details > summary .ptree-in, li[data-tree-item='{id}'] > label .ptree-in"
    ));
    own.exists().then(|| own.text().trim().to_owned())
}

fn text(doc: &Document, selector: &str) -> String {
    doc.select(selector).text().trim().to_owned()
}

fn state_of(b: &Browser) -> (Vec<(noted_core::DocPath, noted_core::Hash)>, u64) {
    (b.store.list().unwrap(), b.store.head_seq())
}

fn parent_of(b: &Browser, id: &str) -> Option<String> {
    let (item, _) = ops::load_item(&b.store, &id.parse().unwrap()).unwrap();
    item.parent.map(|p| p.to_string())
}

/// The Move form of an item page as a browser posts it.
fn move_form(doc: &Document) -> Form {
    let mut form = Form::read(doc, "form:has([data-tree]) button[value=to]");
    form.values.remove("q");
    let ticked = doc.select(TICKED);
    assert_eq!(ticked.length(), 1, "one parent is chosen");
    form.set(
        "parent",
        ticked.attr("value").as_deref().unwrap_or_default(),
    );
    form
}

#[tokio::test]
async fn the_item_page_draws_nested_radios_without_the_item_and_its_subtree() {
    let b = Browser::new("store-v12", false).await;
    let page = b.get(&format!("/items/{N1}")).await;
    assert_eq!(
        page.select("aside form.ptree-form [data-tree=parent]")
            .length(),
        1
    );
    assert_eq!(
        page.select("aside form.ptree-form [data-tree=parent] > ul")
            .length(),
        1,
        "the list is the tree's one child"
    );
    let radios = values(&page, RADIOS);
    assert_eq!(radios[0], "", "the first row is Top level");
    let mut rest = radios[1..].to_vec();
    rest.sort();
    assert_eq!(
        rest,
        [T4, T5, T6, T7, N2],
        "every row but the item and its subtree"
    );
    assert_eq!(
        page.select("[data-tree] > ul > li")
            .first()
            .attr("data-tree-item")
            .as_deref(),
        Some("")
    );
    assert_eq!(
        text(&page, "[data-tree] li[data-tree-item=''] .ptree-title"),
        "Top level"
    );
    // The item is a dimmed row with no radio, and its children have no row.
    let this = row(&page, N1);
    assert!(
        this.contains("this item") && this.contains("and 3 below it"),
        "{this}"
    );
    assert!(
        !page
            .select(&format!("li[data-tree-item='{N1}'] input"))
            .exists()
    );
    for gone in [T1, T2, T3] {
        assert!(
            !page
                .select(&format!("li[data-tree-item='{gone}']"))
                .exists()
        );
    }
    // The current parent is Top level: the one ticked radio, marked "now".
    assert_eq!(values(&page, TICKED), [""]);
    assert_eq!(page.select(".ptree-now").length(), 1);
    assert_eq!(text(&page, "li[data-tree-item=''] .ptree-now"), "now");
    assert_eq!(chosen_line(&page), "Top level");
    assert!(text(&page, "main, aside").contains("Now under"));
    assert!(
        !page.select(".ptree-more").exists(),
        "nine items: nothing is left out"
    );
    assert!(
        page.select("a[href$='/move']")
            .text()
            .contains("Wider view")
    );
    assert_eq!(
        page.select("a[href$='/move']").attr("href").as_deref(),
        Some(format!("/items/{N1}/move").as_str())
    );
}

#[tokio::test]
async fn a_child_page_ticks_its_parent_marks_it_now_and_leaves_the_item_a_row_without_a_radio() {
    let b = Browser::new("store-v12", false).await;
    let page = b.get(&format!("/items/{T1}")).await;
    let mut radios = values(&page, RADIOS);
    assert_eq!(radios[0], "");
    radios.sort();
    let mut all = vec!["", N1, T2, T3, T4, T5, T6, T7, N2];
    all.sort();
    assert_eq!(radios, all, "T1 itself has no radio");
    assert_eq!(values(&page, TICKED), [N1]);
    assert_eq!(page.select(".ptree-now").length(), 1);
    assert_eq!(
        text(&page, &format!("li[data-tree-item='{N1}'] .ptree-now")),
        "now"
    );
    assert!(row(&page, T1).contains("this item"));
    assert!(!row(&page, T1).contains("below it"), "T1 has no child");
    assert!(
        !page
            .select(&format!("li[data-tree-item='{T1}'] input"))
            .exists()
    );
    // The branch of the parent is closed (the path to a row is its ancestors) with its count.
    let branch = page.select(&format!("li[data-tree-item='{N1}'] > details"));
    assert_eq!(branch.length(), 1);
    assert!(branch.attr("open").is_none());
    assert_eq!(
        text(
            &page,
            &format!("li[data-tree-item='{N1}'] > details > summary .ptree-below")
        ),
        "3 below"
    );
    assert_eq!(chosen_line(&page), "Operations");
    assert!(text(&page, "aside").contains("Now under Operations"));
    // The radios are inside the one form that posts to the move route.
    let form = page.select("form.ptree-form");
    assert_eq!(
        form.attr("action").as_deref(),
        Some(format!("/items/{T1}/move").as_str())
    );
    assert_eq!(form.select("button[name=action][value=to]").length(), 1);
    assert_eq!(form.select(RADIOS).length(), 9);
}

#[tokio::test]
async fn the_branches_on_the_path_to_the_chosen_row_are_open_and_the_others_closed_with_a_count() {
    let b = Browser::new("store-v12", false).await;
    let alpha = b.create("Alpha", "").await;
    let alpha = alpha.trim_start_matches("/items/");
    let beta = b.create("Beta", alpha).await;
    let beta = beta.trim_start_matches("/items/");
    let gamma = b.create("Gamma", beta).await;
    let gamma = gamma.trim_start_matches("/items/");
    let delta = b.create("Delta", gamma).await;
    let delta = delta.trim_start_matches("/items/");
    let epsilon = b.create("Epsilon", T5).await;
    let epsilon = epsilon.trim_start_matches("/items/");
    b.create("Zeta", epsilon).await;
    let page = b.get(&format!("/items/new?parent={gamma}")).await;
    assert_eq!(values(&page, TICKED), [gamma]);
    let open: Vec<String> = page
        .select("[data-tree] details[open]")
        .iter()
        .map(|d| d.parent().attr("data-tree-item").unwrap().to_string())
        .collect();
    assert_eq!(
        open,
        [alpha, beta],
        "the ancestors of the chosen row, from the top"
    );
    let closed = |id: &str| {
        let details = page.select(&format!("li[data-tree-item='{id}'] > details"));
        assert_eq!(details.length(), 1, "{id} is a branch");
        assert!(details.attr("open").is_none(), "{id} is closed");
        text(
            &page,
            &format!("li[data-tree-item='{id}'] > details > summary .ptree-below"),
        )
    };
    assert_eq!(closed(N1), "3 below");
    assert_eq!(closed(epsilon), "1 below");
    assert_eq!(
        closed(gamma),
        "1 below",
        "the chosen row itself is not on the path"
    );
    assert!(
        page.select(&format!("li[data-tree-item='{delta}']"))
            .exists()
    );
    assert_eq!(chosen_line(&page), "Alpha › Beta › Gamma");
    // The same page for an item that is moved: its own branch has no row but itself.
    let item = b.get(&format!("/items/{delta}")).await;
    assert_eq!(values(&item, TICKED), [gamma]);
    assert!(item.select(".ptree-now").length() == 1);
}

#[tokio::test]
async fn a_parent_that_is_gone_is_named_and_nothing_is_marked_now() {
    let b = Browser::new("store-damaged", false).await;
    let page = b.get(&format!("/items/{ORPHAN}")).await;
    let label = format!("Unavailable parent ({ORPHAN_PARENT})");
    assert!(row(&page, ORPHAN_PARENT).contains(&label));
    assert_eq!(values(&page, TICKED), [ORPHAN_PARENT]);
    assert!(!page.select(".ptree-now").exists(), "no row is marked now");
    assert_eq!(chosen_line(&page), label);
    assert!(text(&page, "aside").contains(&format!("Now under {label}")));
    // A move off the gone parent is offered.
    assert!(!page.select("button[value=to][disabled]").exists());
    // On the page of another item the gone parent has no row.
    let other = b.get(&format!("/items/{HEALTHY_ROOT}")).await;
    assert!(
        !other
            .select(&format!("li[data-tree-item='{ORPHAN_PARENT}']"))
            .exists()
    );
}

#[tokio::test]
async fn markup_in_a_title_is_escaped_in_the_rows_and_in_the_chosen_line() {
    let b = Browser::new("store-v12", false).await;
    let title = "<script>alert(1)</script> <b>\"q\"</b> & 'a'";
    let id = b.create(title, "").await;
    let id = id.trim_start_matches("/items/");
    let page = b.get(&format!("/items/{T4}")).await;
    assert!(!page.select("[data-tree] script, [data-tree] b").exists());
    assert_eq!(
        text(&page, &format!("li[data-tree-item='{id}'] .ptree-title")),
        title
    );
    assert_eq!(
        page.select(&format!("li[data-tree-item='{id}'] .ptree-title"))
            .attr("title")
            .as_deref(),
        Some(title)
    );
    let chosen = b.get(&format!("/items/new?parent={id}")).await;
    assert!(
        !chosen
            .select("[data-tree-chosen] script, [data-tree-chosen] b")
            .exists()
    );
    assert_eq!(chosen_line(&chosen), title);
    assert!(!chosen.select("script:not([src])").exists());
}

#[tokio::test]
async fn a_title_of_four_hundred_characters_is_cut_in_the_row_and_whole_in_its_title_attribute() {
    let long = "0123456789".repeat(40);
    let dir = scratch("store-v12", |dir| {
        write_item(dir, 900, &long, None);
    });
    let b = browser(&dir).await;
    let id = ItemId::from_parts(0, 900).to_string();
    let page = b.get(&format!("/items/{T4}")).await;
    let title = page.select(&format!("li[data-tree-item='{id}'] .ptree-title"));
    assert_eq!(title.attr("title").as_deref(), Some(long.as_str()));
    let shown = title.text().to_string();
    assert!(shown.ends_with('…'), "{shown}");
    assert!(shown.chars().count() < long.chars().count() / 2, "{shown}");
    assert!(long.starts_with(shown.trim_end_matches('…')));
    // "Chosen" is never clamped.
    let chosen = b.get(&format!("/items/new?parent={id}")).await;
    assert_eq!(chosen_line(&chosen), long);
}

#[tokio::test]
async fn a_row_at_depth_seven_says_where_it_is_and_a_row_at_depth_six_does_not() {
    let wordy = "A very long ancestor title that goes on and on";
    let dir = generated(|dir| {
        // 0 is a root; n is the child of n - 1 down to depth nine.
        for n in 0..=9u128 {
            let title = match n {
                1 => wordy.to_owned(),
                n => format!("Level {n}"),
            };
            write_item(dir, n, &title, n.checked_sub(1));
        }
        write_item(dir, 100, "Mover", None);
    });
    let b = browser(&dir).await;
    let id = |n: u128| ItemId::from_parts(0, n).to_string();
    let page = b.get(&format!("/items/{}", id(100))).await;
    for n in 0..=6u128 {
        assert_eq!(in_line(&page, &id(n)), None, "depth {n} has no second line");
    }
    for n in 7..=9u128 {
        assert_eq!(
            in_line(&page, &id(n)),
            Some(format!("in Level {}", n - 1)),
            "depth {n}"
        );
    }
    // The indent stops after six levels: the classes stop at d6.
    let class = |n: u128| {
        page.select(&format!("li[data-tree-item='{}']", id(n)))
            .attr("class")
            .unwrap()
            .to_string()
    };
    assert_eq!(class(0), "d0");
    assert_eq!(class(6), "d6");
    assert_eq!(class(7), "d6");
    assert_eq!(class(9), "d6");
    // Each ancestor of a path is cut at 28 characters; the last segment is whole.
    let cut: String = wordy.chars().take(28).collect();
    let chosen = b.get(&format!("/items/new?parent={}", id(3))).await;
    assert_eq!(
        chosen_line(&chosen),
        format!("Level 0 › {cut}… › Level 2 › Level 3")
    );
    // A path keeps its last four segments, with "…" first when the others are left out.
    let deep = b.get(&format!("/items/new?parent={}", id(9))).await;
    assert_eq!(
        chosen_line(&deep),
        "… › Level 6 › Level 7 › Level 8 › Level 9"
    );
}

/// Every radio of a page sits in its own label (a click on its text ticks it), and the markup
/// nests no deeper than a browser's parser allows (Chromium flattens at 512 elements). The
/// depth of the markup is the result.
fn assert_rows_are_labels_and_shallow(doc: &Document, what: &str) -> usize {
    for radio in doc.select(RADIOS).iter() {
        assert!(
            radio.parent().is("label"),
            "{what}: a radio outside its label"
        );
    }
    let depth = element_depth(doc);
    assert!(
        depth < 200,
        "{what}: the markup nests {depth} elements deep"
    );
    depth
}

/// The path of the last of `levels` levels of a chain, as the line "Chosen" shows it.
fn deep_path(levels: u128) -> String {
    format!(
        "… › Level {} › Level {} › Level {} › Level {levels}",
        levels - 3,
        levels - 2,
        levels - 1
    )
}

#[tokio::test]
async fn a_chain_past_the_nesting_cap_is_drawn_with_every_row_a_label_and_a_shallow_markup() {
    let mut depths = Vec::new();
    for levels in [100u128, 400] {
        let dir = generated(|dir| {
            chain(dir, levels);
        });
        let b = browser(&dir).await;
        let mover = ItemId::from_parts(0, levels + 1);
        let page = b.get(&format!("/items/{mover}")).await;
        let what = format!("item page, {levels} levels");
        depths.push(assert_rows_are_labels_and_shallow(&page, &what));

        // Top level and every level is a radio; the item itself has none.
        assert_eq!(page.select(RADIOS).length() as u128, levels + 1, "{what}");
        assert_eq!(values(&page, TICKED), [level(levels)], "{what}");
        // The row above a row is named by `data-tree-parent`, at any depth.
        for n in 1..=levels {
            let row = page.select(&format!("li[data-tree-item='{}']", level(n)));
            let above = (n > 1).then(|| level(n - 1));
            assert_eq!(
                row.attr("data-tree-parent").map(|v| v.to_string()),
                above,
                "{what}: level {n}"
            );
        }
        // Down to the cap the rows nest; past it they are rows of the deepest list.
        let nested = |outer: u128, inner: u128| {
            page.select(&format!(
                "li[data-tree-item='{}'] li[data-tree-item='{}']",
                level(outer),
                level(inner)
            ))
            .exists()
        };
        assert!(nested(5, 6), "{what}: shallow levels nest");
        assert!(
            !nested(levels - 1, levels),
            "{what}: the deepest rows do not nest"
        );
        // A row that is past the cap still says where it is.
        assert_eq!(
            in_line(&page, &level(levels)),
            Some(format!("in Level {}", levels - 1))
        );
        assert_eq!(chosen_line(&page), deep_path(levels));

        let editor = b.get(&format!("/items/{mover}/edit")).await;
        assert_rows_are_labels_and_shallow(&editor, &format!("editor, {levels} levels"));
        assert_eq!(values(&editor, TICKED), [level(levels)]);
        let (own, whole) = chosen_value(&editor);
        assert_eq!(own, format!("Level {levels}"));
        assert_eq!(whole, deep_path(levels));
    }
    assert_eq!(
        depths[0], depths[1],
        "a longer chain does not nest the markup further"
    );
}

#[tokio::test]
async fn a_chain_of_five_thousand_levels_is_walked_without_recursion_and_drawn_within_the_bound() {
    let dir = generated(|dir| {
        chain(dir, 5000);
    });
    let b = browser(&dir).await;
    let mover = ItemId::from_parts(0, 5001);
    for path in [format!("/items/{mover}"), format!("/items/{mover}/edit")] {
        let page = b.get(&path).await;
        assert_rows_are_labels_and_shallow(&page, &path);
        assert_eq!(
            page.select(RADIOS).length(),
            limits::MAX_ITEM_ROWS + 1,
            "{path}: the bound and Top level"
        );
        assert_eq!(
            values(&page, TICKED),
            [level(5000)],
            "{path}: the chosen row is always drawn"
        );
        assert!(
            page.select(".ptree-more").exists(),
            "{path}: the clipped rows are said"
        );
    }
    let page = b.get(&format!("/items/{mover}")).await;
    assert_eq!(chosen_line(&page), deep_path(5000));
    // The wider view of the same item draws the same rows.
    let wide = b.get(&format!("/items/{mover}/move")).await;
    assert_rows_are_labels_and_shallow(&wide, "wider view");
    assert_eq!(values(&wide, TICKED), [level(5000)]);
}

/// 3,000 notes: thirty roots with ninety-nine children each; the last one (the item that is
/// moved) is the child of a child of the last root, so the whole path lies beyond row 2,000.
fn crowd() -> (tempfile::TempDir, ItemId, ItemId, ItemId) {
    let dir = generated(|dir| {
        for r in 0..30u128 {
            write_item(dir, r * 100, &format!("Root {r:02}"), None);
            for c in 1..100u128 {
                let n = r * 100 + c;
                let parent = if n == 2999 { 2990 } else { r * 100 };
                write_item(dir, n, &format!("Note {n:05}"), Some(parent));
            }
        }
    });
    (
        dir,
        ItemId::from_parts(0, 2999),
        ItemId::from_parts(0, 2990),
        ItemId::from_parts(0, 2900),
    )
}

#[tokio::test]
async fn the_rows_never_exceed_the_bound_and_the_path_to_the_current_parent_is_in_them() {
    let (dir, mover, parent, root) = crowd();
    let b = browser(&dir).await;
    assert_eq!(limits::MAX_ITEM_ROWS, 2000);
    let rows = "[data-tree] li[data-tree-item]:not([data-tree-item=''])";
    let sentence = "Showing 2000 of 3000 items.";

    let page = b.get(&format!("/items/{mover}")).await;
    assert_eq!(page.select(rows).length(), 2000);
    assert_eq!(values(&page, TICKED), [parent.to_string()]);
    assert!(
        page.select(&format!("li[data-tree-item='{root}'] > details"))
            .exists()
    );
    assert!(
        page.select(&format!("li[data-tree-item='{root}'] > details[open]"))
            .exists(),
        "the path is open"
    );
    assert_eq!(
        text(&page, "[data-tree] ~ .ptree-more"),
        format!("{sentence} Find the rest in the wider view.")
    );
    assert!(
        page.select("a[href$='/move']")
            .text()
            .contains("Wider view")
    );

    let editor = b.get(&format!("/items/{mover}/edit")).await;
    assert_eq!(editor.select(rows).length(), 2000);
    assert_eq!(values(&editor, TICKED), [parent.to_string()]);
    assert_eq!(
        text(&editor, ".ptree-more"),
        format!("{sentence} Use the item page to move it under an item that is not listed.")
    );
    assert!(!text(&editor, "form").contains("Wider view"));

    let new = b.get(&format!("/items/new?parent={parent}")).await;
    assert_eq!(new.select(rows).length(), 2000);
    assert_eq!(values(&new, TICKED), [parent.to_string()]);
    assert_eq!(
        text(&new, ".ptree-more"),
        format!(
            "{sentence} Create it, then use Move on its page to put it under an item that is not listed."
        )
    );
    assert!(
        !new.select("a[href$='/move']").exists(),
        "no Wider view link"
    );
    assert!(!text(&new, ".ptree-more").contains("Find"));
    assert!(!text(&new, "form").contains("Wider view"));

    let wide = b.get(&format!("/items/{mover}/move")).await;
    assert_eq!(wide.select(rows).length(), 2000);
    assert_eq!(values(&wide, TICKED), [parent.to_string()]);
    assert!(text(&wide, ".ptree-more").starts_with(sentence));

    // The wider view answers from the whole index: a row beyond the bound is found.
    let found = b.get(&format!("/items/{mover}/move?q=note%2002995")).await;
    let ids = values(
        &found,
        "[data-tree] li[data-tree-item]:not([data-tree-item='']) > label input, [data-tree] li[data-tree-item]:not([data-tree-item='']) > details > summary input",
    );
    assert_eq!(
        ids,
        [
            root.to_string(),
            parent.to_string(),
            ItemId::from_parts(0, 2995).to_string()
        ],
        "the match, then the path to the current parent that stays ticked"
    );
    assert!(!found.select(".ptree-more").exists());
    assert_eq!(text(&found, "[data-tree-count]"), "1 of 2999");
}

#[tokio::test]
async fn a_store_of_fewer_rows_than_the_bound_says_nothing_about_it() {
    let b = Browser::new("store-v12", false).await;
    for path in [
        format!("/items/{T1}"),
        format!("/items/{T1}/edit"),
        "/items/new".to_owned(),
        format!("/items/{T1}/move"),
    ] {
        assert!(!b.get(&path).await.select(".ptree-more").exists(), "{path}");
    }
}

#[tokio::test]
async fn lost_items_are_drawn_after_the_roots_under_a_heading_and_can_be_chosen() {
    let b = Browser::new("store-damaged", false).await;
    let page = b.get(&format!("/items/{HEALTHY_ROOT}")).await;
    assert_eq!(page.select("[data-tree] li.ptree-lost").length(), 1);
    let heading = page.select("[data-tree] li.ptree-lost > p.ptree-heading");
    assert_eq!(heading.text().trim(), "Lost and found");
    assert!(
        !heading.select("input, details, summary").exists(),
        "no radio and no triangle"
    );
    let last = page.select("[data-tree] > ul > li").iter().last().unwrap();
    assert!(last.is("li.ptree-lost"), "after the roots");
    let in_lost = values(&page, "li.ptree-lost input[type=radio][name=parent]");
    for id in [
        ORPHAN,
        CYCLE_FIRST,
        CYCLE_SECOND,
        ITS_OWN_PARENT,
        ORPHANS_CHILD,
        BELOW_CYCLE,
    ] {
        assert!(in_lost.contains(&id.to_string()), "{id} can be chosen");
    }
    // Their subtrees are drawn under them; a lost item sits at the depth of a root.
    let nested = page.select(&format!(
        "li[data-tree-item='{ORPHAN}'] li[data-tree-item='{ORPHANS_CHILD}']"
    ));
    assert!(nested.exists());
    assert!(
        page.select(&format!(
            "li.ptree-lost > ul > li[data-tree-item='{ORPHAN}']"
        ))
        .has_class("d0")
    );
    // The item itself is a root row above the heading.
    let tops: Vec<String> = page
        .select("[data-tree] > ul > li")
        .iter()
        .map(|li| {
            li.attr("data-tree-item")
                .map(|id| id.to_string())
                .unwrap_or_else(|| "lost".into())
        })
        .collect();
    assert_eq!(tops.first().map(String::as_str), Some(""));
    assert_eq!(tops.last().map(String::as_str), Some("lost"));
    assert!(tops.contains(&HEALTHY_ROOT.to_string()));
    // A lost item can be ticked; `ops::move_item` refuses a parent whose own chain is broken
    // (the refusal that `parent_entries` already met), so the post is a 422 that keeps the
    // choice ticked and writes nothing.
    let mut form = move_form(&page);
    form.set("parent", ORPHAN);
    let before = state_of(&b);
    let refused = document(b.submit(&form, 422).await).await;
    assert_eq!(state_of(&b), before);
    assert_eq!(values(&refused, TICKED), [ORPHAN]);
    assert_eq!(chosen_line(&refused), "Orphan");
    assert_eq!(
        refused
            .select("aside[data-side] details[data-pop][open]")
            .length(),
        1
    );
    assert!(refused.select("aside [role=alert]").exists());
}

#[tokio::test]
async fn a_store_with_nothing_to_move_under_says_so_and_disables_move() {
    let dir = generated(|dir| {
        write_item(dir, 1, "Alone", None);
    });
    let b = browser(&dir).await;
    let page = b.get(&format!("/items/{}", ItemId::from_parts(0, 1))).await;
    assert!(text(&page, ".ptree-empty").contains("There is no other item to move this under"));
    assert!(page.select("button[value=to][disabled]").exists());
    assert_eq!(values(&page, RADIOS), [""]);
}

#[tokio::test]
async fn the_two_path_lines_are_one_line_each_and_chosen_is_hidden_while_it_is_now_under() {
    let b = Browser::new("store-v12", false).await;
    // The item page: nothing chosen yet, so "Chosen" is drawn and `hidden`; both carry the whole path.
    let page = b.get(&format!("/items/{T1}")).await;
    let lines = page.select("aside p.ptree-state");
    assert_eq!(lines.length(), 2);
    let now = lines.first();
    assert!(now.select(".ptree-key").text().contains("Now under"));
    assert!(now.attr("hidden").is_none());
    assert_eq!(
        now.select(".ptree-path bdi").attr("title").as_deref(),
        Some("Operations")
    );
    let chosen = lines.last();
    assert!(chosen.select(".ptree-key").text().contains("Chosen"));
    assert!(chosen.attr("hidden").is_some(), "equal to the other line");
    assert!(chosen.select("bdi[data-tree-chosen]").exists());
    assert!(!now.select("bdi[data-tree-chosen]").exists());
    // The new-item page has no "Now under", so its "Chosen" line is the one that shows.
    let page = b.get(&format!("/items/new?parent={N1}")).await;
    let lines = page.select("p.ptree-state");
    assert_eq!(lines.length(), 1);
    assert!(lines.attr("hidden").is_none());
    // The wider view: the panel holds the subject, the Find field, the lines and the buttons; the
    // list and its sentences are one body beside it.
    let page = b.get(&format!("/items/{T1}/move")).await;
    let panel = page.select("form.ptree-form .ptree-panel");
    assert_eq!(panel.length(), 1);
    assert!(panel.select(".ptree-subject").exists());
    assert!(panel.select("input[data-tree-search]").exists());
    assert_eq!(panel.select("p.ptree-state").length(), 2);
    assert_eq!(panel.select("button[value=to]").length(), 1);
    assert!(!panel.select("[data-tree]").exists());
    assert_eq!(page.select(".ptree-body > [data-tree]").length(), 1);
    // The editor's Parent field: the parent's own title, the whole path as its `title`.
    let page = b.get(&format!("/items/{T1}/edit")).await;
    let value = page.select("span.ptree-value[data-tree-chosen=title]");
    assert_eq!(value.text().trim(), "Operations");
    assert_eq!(value.attr("title").as_deref(), Some("Operations"));
}

#[tokio::test]
async fn the_wider_view_is_a_page_with_a_find_form_that_posts_to_the_move_route() {
    let b = Browser::new("store-v12", false).await;
    let page = b.get(&format!("/items/{T1}/move")).await;
    assert!(!page.select("aside details[data-pop]").exists(), "no panel");
    assert!(
        !page.select("a[href$='/move']").exists(),
        "no Wider view link"
    );
    let find = page.select("form#parent-find");
    assert_eq!(find.attr("method").as_deref(), Some("get"));
    assert_eq!(
        find.attr("action").as_deref(),
        Some(format!("/items/{T1}/move").as_str())
    );
    let field = page.select("input[data-tree-search]");
    assert_eq!(field.attr("form").as_deref(), Some("parent-find"));
    assert!(
        field.attr("hidden").is_none(),
        "the field is there without a script"
    );
    assert!(field.is("[data-tree-search]"));
    assert_eq!(values(&page, TICKED), [N1]);
    let post = page.select("form.ptree-form");
    assert_eq!(post.attr("method").as_deref(), Some("post"));
    assert_eq!(
        post.attr("action").as_deref(),
        Some(format!("/items/{T1}/move").as_str())
    );
    assert_eq!(post.select("button[name=action][value=to]").length(), 1);
    assert!(
        post.select("input[data-tree-search]")
            .attr("form")
            .is_some(),
        "the field is not a field of the post"
    );
    // Move from the wider view, to a parent and to the top level.
    let mut form = move_form(&page);
    form.set("parent", N2);
    b.submit(&form, 303).await;
    assert_eq!(parent_of(&b, T1).as_deref(), Some(N2));
    let mut form = move_form(&b.get(&format!("/items/{T1}/move")).await);
    form.set("parent", "");
    b.submit(&form, 303).await;
    assert_eq!(parent_of(&b, T1), None);
}

#[tokio::test]
async fn the_wider_view_searches_by_title_and_draws_the_matches_with_their_ancestors_open() {
    let b = Browser::new("store-v12", false).await;
    let page = b.get(&format!("/items/{T1}/move?q=ONBOARD%20new")).await;
    let rows = values(
        &page,
        "[data-tree] li[data-tree-item]:not([data-tree-item='']) input[type=radio]",
    );
    assert_eq!(
        rows,
        [N1, T2],
        "the match and its ancestor; the item itself is not a match"
    );
    let open: Vec<String> = page
        .select("[data-tree] details[open]")
        .iter()
        .map(|d| d.parent().attr("data-tree-item").unwrap().to_string())
        .collect();
    assert_eq!(open, [N1]);
    assert!(!page.select("[data-tree] details:not([open])").exists());
    assert_eq!(text(&page, "[data-tree-count]"), "1 of 8");
    assert_eq!(
        page.select("input[data-tree-search]")
            .attr("value")
            .as_deref(),
        Some("ONBOARD new")
    );
    assert!(!page.select(".ptree-empty").exists());
    // No match.
    let none = b.get(&format!("/items/{T1}/move?q=zzzz")).await;
    assert!(text(&none, ".ptree-empty").contains("No item has that in its title"));
    assert!(!none.select(&format!("li[data-tree-item='{T2}']")).exists());
    assert_eq!(text(&none, "[data-tree-count]"), "0 of 8");
    // An empty query draws the whole tree.
    let all = b.get(&format!("/items/{T1}/move?q=")).await;
    assert_eq!(values(&all, RADIOS).len(), 9);
}

#[tokio::test]
async fn the_wider_view_of_something_that_is_not_an_item_is_404() {
    let b = Browser::new("store-v12", false).await;
    b.request("GET", "/items/01M8RQKZZZ0000000000000099/move", "", 404)
        .await;
    b.request("GET", "/items/not-an-id/move", "", 404).await;
}

#[tokio::test]
async fn a_move_to_a_parent_or_to_the_top_level_is_the_existing_post() {
    let b = Browser::new("store-v12", false).await;
    let mut form = move_form(&b.get(&format!("/items/{T4}")).await);
    assert_eq!(form.action, format!("/items/{T4}/move"));
    assert_eq!(form.values["action"], "to");
    form.set("parent", N1);
    let before = state_of(&b);
    let response = b.submit(&form, 303).await;
    assert_eq!(
        response.headers()["location"],
        format!("/items/{T4}").as_str()
    );
    assert_ne!(state_of(&b), before);
    assert_eq!(parent_of(&b, T4).as_deref(), Some(N1));
    // The item is last among its new siblings (`Placement::Last`).
    let position = |id: &str| {
        ops::load_item(&b.store, &id.parse().unwrap())
            .unwrap()
            .0
            .position
    };
    for sibling in [T1, T2, T3] {
        assert!(position(sibling) < position(T4), "{sibling}");
    }
    // And back to the top level with the empty value.
    let mut form = move_form(&b.get(&format!("/items/{T4}")).await);
    assert_eq!(values(&b.get(&format!("/items/{T4}")).await, TICKED), [N1]);
    form.set("parent", "");
    b.submit(&form, 303).await;
    assert_eq!(parent_of(&b, T4), None);
}

/// The ids under `parent` in the order the index draws them.
fn order_under(b: &Browser, parent: Option<&str>) -> Vec<String> {
    let index = noted_core::Index::build(&b.store).unwrap();
    let mut siblings: Vec<_> = index
        .entries()
        .into_iter()
        .filter(|e| e.parent.map(|p| p.to_string()).as_deref() == parent)
        .map(|e| (e.position.clone(), e.id.to_string()))
        .collect();
    siblings.sort();
    siblings.into_iter().map(|(_, id)| id).collect()
}

#[tokio::test]
async fn a_move_to_the_place_the_item_already_has_writes_nothing_and_keeps_the_order() {
    let b = Browser::new("store-v12", false).await;
    let under_n1 = order_under(&b, Some(N1));
    let roots = order_under(&b, None);
    assert_eq!(under_n1, [T1, T2, T3]);
    assert!(roots.len() > 3);
    for (item, parent, siblings) in [(T1, N1, &under_n1), (T4, "", &roots)] {
        let owner = (!parent.is_empty()).then_some(parent);
        // The Move pop-over of the item page and the wider view post the same form.
        for page in [format!("/items/{item}"), format!("/items/{item}/move")] {
            let mut form = move_form(&b.get(&page).await);
            form.set("parent", parent);
            let before = state_of(&b);
            let response = b.submit(&form, 303).await;
            assert_eq!(
                response.headers()["location"],
                format!("/items/{item}").as_str(),
                "{page}"
            );
            assert_eq!(state_of(&b), before, "{page}: nothing is written");
            assert_eq!(&order_under(&b, owner), siblings, "{page}: the order stays");
        }
    }
    // The item page afterwards still says where the item is.
    let page = b.get(&format!("/items/{T1}")).await;
    assert_eq!(values(&page, TICKED), [N1]);
    // A stale form is still refused first: the hash is read before the parent is compared.
    let mut form = move_form(&b.get(&format!("/items/{T1}")).await);
    let mut edit = Form::read(
        &b.get(&format!("/items/{T1}/edit")).await,
        ".item-editor button",
    );
    edit.set("title", "Onboard new user: Lovelace, again");
    b.submit(&edit, 303).await;
    form.set("parent", N1);
    let before = state_of(&b);
    b.submit(&form, 409).await;
    assert_eq!(state_of(&b), before);
}

#[tokio::test]
async fn the_editor_and_the_new_item_page_keep_the_place_of_an_unchanged_parent() {
    let b = Browser::new("store-v12", false).await;
    let under_n1 = order_under(&b, Some(N1));
    // The editor with the parent as it was shown: the item keeps its place among its siblings.
    for item in [T1, T2] {
        let mut edit = Form::read(
            &b.get(&format!("/items/{item}/edit")).await,
            ".item-editor button",
        );
        assert_eq!(edit.values["parent"], N1);
        edit.set("title", &format!("Renamed {item}"));
        b.submit(&edit, 303).await;
        assert_eq!(order_under(&b, Some(N1)), under_n1, "{item}");
    }
    // The new-item page has no stored place to keep: the item is last under the parent it names.
    let page = b.get(&format!("/items/new?parent={N1}")).await;
    let mut form = Form::read(&page, ".item-editor button");
    form.set("title", "A fourth child");
    let created = b.submit(&form, 303).await;
    let location = created.headers()["location"].to_str().unwrap().to_owned();
    let created = location.trim_start_matches("/items/");
    let after = order_under(&b, Some(N1));
    assert_eq!(after.len(), 4);
    assert_eq!(&after[..3], &under_n1[..]);
    assert_eq!(after[3], created);
}

#[tokio::test]
async fn a_post_to_a_descendant_is_422_with_the_panel_open_and_nothing_is_written() {
    let b = Browser::new("store-v12", false).await;
    let page = b.get(&format!("/items/{N1}")).await;
    let mut form = move_form(&page);
    form.set("parent", T2);
    let before = state_of(&b);
    let refused = document(b.submit(&form, 422).await).await;
    assert_eq!(state_of(&b), before);
    let open = refused.select("aside[data-side] details[data-pop][open]");
    assert_eq!(open.length(), 1, "the pop-over stays open");
    assert!(open.select("form[data-unsaved]").exists());
    assert!(
        refused.select("aside [role=alert]").exists(),
        "with its sentence"
    );
    // A descendant has no row, so no radio can hold the choice; nothing else is ticked.
    assert!(
        !refused
            .select(&format!("li[data-tree-item='{T2}']"))
            .exists()
    );
    assert_eq!(refused.select(TICKED).length(), 0);
    assert!(refused.select(".ptree-more, .ptree-empty").length() == 0);
    // The version beside it is the one the form held.
    assert_eq!(
        refused
            .select("aside form input[name=hash]")
            .attr("value")
            .as_deref()
            .map(|h| !h.is_empty()),
        Some(true)
    );
    // The item itself is refused the same way.
    form.set("parent", N1);
    assert_eq!(state_of(&b), before);
    let again = document(b.submit(&form, 422).await).await;
    assert_eq!(
        again
            .select("aside[data-side] details[data-pop][open]")
            .length(),
        1
    );
    assert_eq!(state_of(&b), before);
}

#[tokio::test]
async fn a_post_to_a_gone_parent_is_422_with_its_row_ticked_and_nothing_is_written() {
    let b = Browser::new("store-v12", false).await;
    let page = b.get(&format!("/items/{T4}")).await;
    let mut form = move_form(&page);
    let gone = "01M8RQKZZZ0000000000000099";
    form.set("parent", gone);
    let before = state_of(&b);
    let refused = document(b.submit(&form, 422).await).await;
    assert_eq!(state_of(&b), before);
    let open = refused.select("aside[data-side] details[data-pop][open]");
    assert_eq!(open.length(), 1);
    assert!(open.select("form[data-unsaved]").exists());
    assert!(refused.select("aside [role=alert]").exists());
    assert_eq!(values(&refused, TICKED), [gone]);
    assert!(row(&refused, gone).contains(&format!("Unavailable parent ({gone})")));
    assert_eq!(
        chosen_line(&refused),
        format!("Unavailable parent ({gone})")
    );
    assert_eq!(parent_of(&b, T4), None);
}

#[tokio::test]
async fn a_stale_hash_is_409_with_the_choice_ticked_its_path_open_and_nothing_is_written() {
    let b = Browser::new("store-v12", false).await;
    let page = b.get(&format!("/items/{T4}")).await;
    let mut form = move_form(&page);
    form.set("parent", T2);
    // Another writer changes the item first.
    let mut edit = Form::read(
        &b.get(&format!("/items/{T4}/edit")).await,
        ".item-editor button",
    );
    edit.set("title", "Order spare disks, twice");
    b.submit(&edit, 303).await;
    let before = state_of(&b);
    let stale = document(b.submit(&form, 409).await).await;
    assert_eq!(state_of(&b), before);
    let open = stale.select("aside[data-side] details[data-pop][open]");
    assert_eq!(open.length(), 1, "the pop-over is open");
    assert!(open.select("form[data-unsaved]").exists());
    assert_eq!(values(&stale, TICKED), [T2], "the choice is ticked");
    let branch = stale.select(&format!("li[data-tree-item='{N1}'] > details"));
    assert!(branch.attr("open").is_some(), "its path is open");
    assert_eq!(
        chosen_line(&stale),
        "Operations › Onboard new user: G. Hopper"
    );
    // The current version is beside it: the title that the other writer saved is on the page.
    assert!(text(&stale, "main").contains("Order spare disks, twice"));
    assert_eq!(parent_of(&b, T4), None);
}

#[tokio::test]
async fn the_editor_page_holds_the_tree_in_its_parent_field_and_posts_parent_with_its_form() {
    let b = Browser::new("store-v12", false).await;
    let page = b.get(&format!("/items/{T1}/edit")).await;
    let field = page.select("form.item-editor [data-tree=parent]");
    assert_eq!(
        field.length(),
        1,
        "the tree is inside the editor's one form"
    );
    assert_eq!(values(&page, TICKED), [N1]);
    assert!(!page.select("select[name=parent]").exists());
    assert!(!page.select("[data-pick='parent']").exists());
    assert!(
        !page.select("a[href$='/move']").exists(),
        "no Wider view on a page with a draft"
    );
    assert_eq!(
        page.select("details[data-pop]:has([data-tree=parent])")
            .length(),
        1
    );
    assert!(
        page.select("details[data-pop]:has([data-tree=parent]) > summary")
            .text()
            .contains("Choose…")
    );
    assert_eq!(chosen_line(&page), "Operations");
    assert!(!row(&page, T1).contains("radio"));
    assert!(
        !page
            .select(&format!("li[data-tree-item='{T1}'] input"))
            .exists()
    );
    // The page's one form is the one that posts `parent`.
    let posting = page
        .select("form")
        .iter()
        .filter(|f| f.select("input[name=parent]").exists())
        .count();
    assert_eq!(posting, 1);
    // A different parent: `save_edited_item` places the item under it.
    let mut edit = Form::read(&page, ".item-editor button");
    assert_eq!(
        edit.values["parent"], N1,
        "the checked radio is the one that is posted"
    );
    edit.set("parent", N2);
    b.submit(&edit, 303).await;
    assert_eq!(parent_of(&b, T1).as_deref(), Some(N2));
    // The same parent: the title changes and the item stays.
    let mut edit = Form::read(
        &b.get(&format!("/items/{T2}/edit")).await,
        ".item-editor button",
    );
    edit.set("title", "Onboard new user: G. Hopper (second)");
    b.submit(&edit, 303).await;
    assert_eq!(parent_of(&b, T2).as_deref(), Some(N1));
    // A parent below the item is refused: 422, the tree is drawn again, nothing is written.
    let mut edit = Form::read(
        &b.get(&format!("/items/{N1}/edit")).await,
        ".item-editor button",
    );
    edit.set("parent", T3);
    let before = state_of(&b);
    let refused = document(b.submit(&edit, 422).await).await;
    assert_eq!(state_of(&b), before);
    assert!(
        refused
            .select("form.item-editor [data-tree=parent]")
            .exists()
    );
}

#[tokio::test]
async fn the_new_item_page_holds_the_tree_with_the_parent_of_the_address_chosen() {
    let b = Browser::new("store-v12", false).await;
    let page = b.get(&format!("/items/new?parent={N1}")).await;
    assert_eq!(
        page.select("form.item-editor [data-tree=parent]").length(),
        1
    );
    assert_eq!(values(&page, TICKED), [N1]);
    assert_eq!(chosen_line(&page), "Operations");
    assert!(!page.select(".ptree-now").exists(), "no item, no now");
    assert!(!text(&page, "form").contains("Now under"));
    assert!(!page.select("a[href$='/move']").exists());
    assert!(
        !page.select("li[data-tree-item] .ptree-note").exists(),
        "no item to leave out"
    );
    assert_eq!(
        values(&page, RADIOS).len(),
        10,
        "Top level and all nine items"
    );
    // Without a parent in the address the top level is chosen.
    let top = b.get("/items/new").await;
    assert_eq!(values(&top, TICKED), [""]);
    assert_eq!(chosen_line(&top), "Top level");
    // The page posts `parent` with its form.
    let mut form = Form::read(&page, ".item-editor button");
    form.set("title", "A child of Operations");
    let created = b.submit(&form, 303).await;
    let location = created.headers()["location"].to_str().unwrap().to_owned();
    assert_eq!(
        parent_of(&b, location.trim_start_matches("/items/")).as_deref(),
        Some(N1)
    );
    let mut form = Form::read(&top, ".item-editor button");
    form.set("title", "At the top");
    form.set("parent", T5);
    let created = b.submit(&form, 303).await;
    let location = created.headers()["location"].to_str().unwrap().to_owned();
    assert_eq!(
        parent_of(&b, location.trim_start_matches("/items/")).as_deref(),
        Some(T5)
    );
}

#[tokio::test]
async fn no_page_of_the_tree_has_a_script_an_inline_style_or_a_parent_picker() {
    let b = Browser::new("store-v12", false).await;
    let mut pages = vec![
        b.get(&format!("/items/{T1}")).await,
        b.get(&format!("/items/{T1}/edit")).await,
        b.get("/items/new").await,
        b.get(&format!("/items/{T1}/move")).await,
        b.get(&format!("/items/{T1}/move?q=onboard")).await,
        b.get(&format!("/items/{T1}/move?q=none-at-all")).await,
    ];
    let mut form = move_form(&pages[0]);
    form.set("parent", "01M8RQKZZZ0000000000000099");
    pages.push(document(b.submit(&form, 422).await).await);
    let mut form = move_form(&pages[0]);
    form.set("hash", &noted_core::Hash::of(b"older").to_string());
    pages.push(document(b.submit(&form, 409).await).await);
    for (n, page) in pages.iter().enumerate() {
        assert!(!page.select("script:not([src])").exists(), "page {n}");
        assert!(!page.select("[style], style").exists(), "page {n}");
        assert!(
            !page
                .select("[data-pick='parent'], [data-pick=parent]")
                .exists(),
            "page {n}"
        );
        assert!(!page.select("select[name=parent]").exists(), "page {n}");
        for script in page.select("script[src]").iter() {
            assert!(
                script.attr("src").unwrap().starts_with("/static/"),
                "page {n}"
            );
        }
        assert_eq!(page.select("[data-tree]").length(), 1, "page {n}");
        assert!(page.select("[data-tree-chosen]").exists(), "page {n}");
        assert_eq!(page.select("[data-tree-count]").length(), 1, "page {n}");
        assert!(page.select("[data-tree-search]").exists(), "page {n}");
    }
}

#[test]
fn parents_js_finds_markup_only_by_data_hooks() {
    let source =
        fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/js/parents.js"))
            .unwrap();
    assert!(!source.starts_with("/* Stub"));
    for banned in [
        "classList",
        "className",
        "getElementsByClassName",
        "setAttribute('style'",
        "style.",
    ] {
        assert!(!source.contains(banned), "parents.js uses {banned}");
    }
    for hook in [
        "data-tree-search",
        "data-tree-count",
        "data-tree-chosen",
        "data-tree-item",
        "data-tree-parent",
        "data-tree",
    ] {
        assert!(source.contains(hook), "parents.js reads {hook}");
    }
    // Every string literal is read as a selector would be: no class in it.
    let mut quote = None;
    let mut literal = String::new();
    let mut chars = source.chars().peekable();
    while let Some(ch) = chars.next() {
        match quote {
            None => match ch {
                '/' if chars.peek() == Some(&'/') => {
                    for c in chars.by_ref() {
                        if c == '\n' {
                            break;
                        }
                    }
                }
                '/' if chars.peek() == Some(&'*') => {
                    let mut last = ' ';
                    for c in chars.by_ref() {
                        if last == '*' && c == '/' {
                            break;
                        }
                        last = c;
                    }
                }
                '\'' | '"' | '`' => {
                    quote = Some(ch);
                    literal.clear();
                }
                _ => {}
            },
            Some('`') if ch == '$' && chars.peek() == Some(&'{') => {
                let mut depth = 0;
                for c in chars.by_ref() {
                    match c {
                        '{' => depth += 1,
                        '}' => {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        _ => {}
                    }
                }
                literal.push('x');
            }
            Some(_) if ch == '\\' => {
                literal.push(chars.next().unwrap_or(' '));
            }
            Some(q) if ch == q => {
                let mut depth = 0;
                let mut text = literal.chars().peekable();
                while let Some(c) = text.next() {
                    match c {
                        '[' => depth += 1,
                        ']' => depth -= 1,
                        '.' if depth == 0
                            && text
                                .peek()
                                .is_some_and(|n| n.is_alphabetic() || *n == '_' || *n == '-') =>
                        {
                            panic!("parents.js names a class in {literal:?}");
                        }
                        _ => {}
                    }
                }
                quote = None;
            }
            Some(_) => literal.push(ch),
        }
    }
}
