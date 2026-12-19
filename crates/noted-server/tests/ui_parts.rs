//! The common parts of v1.3 (§10.3): the pop-over, picker, toast, side column and button row,
//! the shell around every page, and the rules the stylesheets and scripts keep.
use dashboard_forms::Browser;
use dom_query::{Document, Selection};
use maud::{Html, html};
use noted_core::Hash;
use noted_server::{
    self as server,
    pages::layout::{self, Dashboard, Layout, PickKind, PickOption, Tab},
};
use serde::Deserialize;
use std::{fs, path::Path};
pub mod dashboard_forms;

fn user() -> server::auth::SignedIn {
    server::auth::SignedIn {
        actor: "sample".into(),
        csrf: "fake-sample-token".into(),
    }
}

fn doc(markup: Html) -> Document {
    Document::from(markup.into_string())
}

fn options<'a>(values: &'a [String], picked: &[&str]) -> Vec<PickOption<'a>> {
    values
        .iter()
        .map(|value| PickOption {
            value,
            label: html! { (value) },
            picked: picked.contains(&value.as_str()),
        })
        .collect()
}

fn names(selection: &Selection<'_>) -> Vec<String> {
    selection
        .iter()
        .filter_map(|node| node.attr("name").map(|name| name.to_string()))
        .collect()
}

/// What a browser posts for `form`: named controls that are successful, in document order.
fn posted(form: &Selection<'_>) -> String {
    let mut pairs: Vec<(String, String)> = Vec::new();
    for control in form.select("input, select, textarea").iter() {
        let Some(name) = control.attr("name") else {
            continue;
        };
        let kind = control.attr("type").map(|kind| kind.to_string());
        let value = if control.is("select") {
            control
                .select("option[selected]")
                .attr("value")
                .map(|value| value.to_string())
                .unwrap_or_default()
        } else if control.is("textarea") {
            control.text().to_string()
        } else if matches!(kind.as_deref(), Some("checkbox" | "radio")) {
            if control.attr("checked").is_none() {
                continue;
            }
            control
                .attr("value")
                .map(|v| v.to_string())
                .unwrap_or_default()
        } else {
            control
                .attr("value")
                .map(|v| v.to_string())
                .unwrap_or_default()
        };
        pairs.push((name.to_string(), value));
    }
    url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(&pairs)
        .finish()
}

#[test]
fn hooks_sit_on_the_right_elements() {
    let values: Vec<String> = ["alpha", "beta"].map(String::from).to_vec();
    let opts = options(&values, &["alpha"]);
    let page = doc(html! {
        (layout::pop(html! { "Labels" }, html! { p { "inside" } }, false))
        (layout::picker("label", &opts, true, PickKind::Own { was: &["alpha"], new_field: None }))
        (layout::toast(html! {}, None))
        (layout::sidebar(html! { (layout::side_row("Due", html! { "soon" }, None)) }))
    });
    assert!(page.select("details.pop[data-pop] > summary").exists());
    assert!(
        page.select("details.pop[data-pop] > div.pop-panel p")
            .exists()
    );
    assert!(page.select("div[data-pick='label']").exists());
    assert!(
        page.select("div[data-pick] input[type=search][data-pick-search]")
            .exists()
    );
    assert!(page.select("div[data-pick] div[data-pick-list]").exists());
    assert!(page.select("div[data-pick] p[data-pick-count]").exists());
    assert!(page.select("div[data-toast]").exists());
    assert!(page.select("aside[data-side] .side-row").exists());
    assert_eq!(page.select("[data-pop]").length(), 1);
    assert_eq!(page.select("[data-pick]").length(), 1);
}

#[test]
fn own_picker_boxes_carry_the_field_and_the_options_name() {
    let values: Vec<String> = (0..300).map(|n| format!("label-{n:03}")).collect();
    let picked = ["label-007", "label-250"];
    let opts = options(&values, &picked);
    let page = doc(html! {
        form method="post" action="/items/x/labels" {
            (layout::picker("label", &opts, true, PickKind::Own { was: &picked, new_field: Some("new") }))
        }
    });
    let boxes = page.select("[data-pick-list] input[type=checkbox][name=label]");
    assert_eq!(boxes.length(), 300, "every option is in the markup");
    assert_eq!(page.select("[data-pick-list] input").length(), 300);
    for (index, node) in boxes.iter().enumerate() {
        assert_eq!(node.attr("value").as_deref(), Some(values[index].as_str()));
        let label = node.parent();
        assert!(label.is("label"), "the box sits in its label");
        assert_eq!(label.text().trim(), values[index]);
    }
    let ticked: Vec<_> = boxes
        .iter()
        .filter(|node| node.attr("checked").is_some())
        .map(|node| node.attr("value").unwrap().to_string())
        .collect();
    assert_eq!(ticked, picked);
    let was = page.select("input[type=hidden][name=was]");
    assert_eq!(
        was.iter()
            .map(|n| n.attr("value").unwrap().to_string())
            .collect::<Vec<_>>(),
        picked,
        "one hidden `was` per option shown ticked"
    );
    let count = page.select("p[data-pick-count][aria-live=polite]");
    assert_eq!(count.text().trim(), "300 of 300");
    assert_eq!(page.select("input[type=text]").length(), 1);
    assert_eq!(
        page.select("input[type=text]").attr("name").as_deref(),
        Some("new")
    );
    assert!(
        page.select("[data-pick-search]").is("[hidden]"),
        "only a script shows the search"
    );
    assert!(
        !page.select("[data-pick]").is("[hidden]"),
        "an Own list is a plain box without a script"
    );
}

#[test]
fn single_choice_picker_uses_radios() {
    let values: Vec<String> = ["Operations", "Runbook"].map(String::from).to_vec();
    let opts = options(&values, &["Runbook"]);
    let own = doc(layout::picker(
        "parent",
        &opts,
        false,
        PickKind::Own {
            was: &["Runbook"],
            new_field: None,
        },
    ));
    assert_eq!(own.select("input[type=radio][name=parent]").length(), 2);
    assert_eq!(
        own.select("input[checked]").attr("value").as_deref(),
        Some("Runbook")
    );
    let into = doc(layout::picker("parent", &opts, false, PickKind::Into));
    assert_eq!(into.select("input[type=radio]").length(), 2);
}

#[test]
fn picker_escapes_text_and_value() {
    let values = vec![r#"a<b&"c"#.to_string(), "plain".to_string()];
    let opts = options(&values, &[]);
    let markup = layout::picker(
        "label",
        &opts,
        true,
        PickKind::Own {
            was: &[r#"a<b&"c"#],
            new_field: None,
        },
    )
    .into_string();
    assert!(!markup.contains("a<b"), "{markup}");
    assert!(
        !markup.contains(r#"value="a"#) || markup.contains("value=\"a&lt;b&amp;&quot;c\""),
        "{markup}"
    );
    assert!(markup.contains("a&lt;b&amp;"), "{markup}");
    let page = Document::from(markup);
    let first = page.select("[data-pick-list] input").first();
    assert_eq!(first.attr("value").as_deref(), Some(r#"a<b&"c"#));
    assert_eq!(first.parent().text().trim(), r#"a<b&"c"#);
    assert_eq!(
        page.select("input[name=was]").attr("value").as_deref(),
        Some(r#"a<b&"c"#)
    );
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
struct OwnPost {
    csrf: String,
    to: String,
    label: Vec<String>,
    was: Vec<String>,
    new: String,
}

#[test]
fn own_picker_posts_through_a_single_value_form_without_a_repeated_key() {
    let values: Vec<String> = ["doing", "done", "hpc"].map(String::from).to_vec();
    let opts = options(&values, &["doing", "hpc"]);
    let user = user();
    let page = doc(html! {
        form method="post" action="/board" {
            (layout::csrf_field(&user))
            select name="to" { option value="column" selected { "column" } }
            (layout::picker("label", &opts, true, PickKind::Own { was: &["doing", "hpc"], new_field: Some("new") }))
        }
    });
    let body = posted(&page.select("form"));
    let parsed: OwnPost =
        serde_html_form::from_str(&body).unwrap_or_else(|error| panic!("{error}: {body}"));
    assert_eq!(parsed.label, ["doing", "hpc"]);
    assert_eq!(parsed.was, ["doing", "hpc"]);
    assert_eq!(
        (
            parsed.csrf.as_str(),
            parsed.to.as_str(),
            parsed.new.as_str()
        ),
        ("fake-sample-token", "column", "")
    );
    let all = names(&page.select("form input, form select"));
    for single in ["csrf", "to", "new"] {
        assert_eq!(
            all.iter().filter(|name| *name == single).count(),
            1,
            "{single}"
        );
    }
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
struct IntoPost {
    tags: String,
    parent: String,
}

#[test]
fn into_picker_posts_nothing_of_its_own() {
    let values: Vec<String> = ["done", "hpc"].map(String::from).to_vec();
    let tags = options(&values, &["done"]);
    let parents: Vec<String> = ["Operations", "Runbook"].map(String::from).to_vec();
    let radios = options(&parents, &["Runbook"]);
    let page = doc(html! {
        form method="post" action="/items/new" {
            input type="text" name="tags" value="done";
            (layout::picker("tags", &tags, true, PickKind::Into))
            select name="parent" { option value="" { "none" } option value="Runbook" selected { "Runbook" } }
            (layout::picker("parent", &radios, false, PickKind::Into))
        }
    });
    for block in page.select("[data-pick]").iter() {
        assert!(block.is("[hidden]"), "hidden until a script shows it");
        assert!(
            block
                .select("input[type=checkbox], input[type=radio]")
                .iter()
                .all(|b| b.attr("name").is_none())
        );
        assert!(
            block
                .select("input[type=hidden], input[type=text]")
                .is_empty()
        );
    }
    assert_eq!(page.select("[data-pick='tags']").length(), 1);
    assert_eq!(page.select("[data-pick='parent']").length(), 1);
    let body = posted(&page.select("form"));
    let parsed: IntoPost =
        serde_html_form::from_str(&body).unwrap_or_else(|error| panic!("{error}: {body}"));
    assert_eq!(
        (parsed.tags.as_str(), parsed.parent.as_str()),
        ("done", "Runbook")
    );
    assert_eq!(
        names(&page.select("form input, form select")),
        ["tags", "parent"]
    );
}

#[test]
fn toast_is_a_polite_status_present_and_empty() {
    let empty = doc(layout::toast(html! {}, None));
    let toast = empty.select("div[data-toast][role=status][aria-live=polite]");
    assert_eq!(toast.length(), 1);
    assert_eq!(toast.text().trim(), "");
    assert!(
        toast.children().is_empty(),
        "no markup inside an empty toast"
    );
    let full = doc(layout::toast(
        html! { "Moved" },
        Some(html! { form method="post" action="/undo" { button { "Undo" } } }),
    ));
    let toast = full.select("div[data-toast][role=status]");
    assert!(toast.text().contains("Moved"));
    assert!(toast.select("form[action='/undo'] button").exists());
}

#[test]
fn button_row_keeps_the_order_with_the_primary_first() {
    let page = doc(layout::button_row(vec![
        html! { button.btn type="submit" { "Save" } },
        html! { a.btn.secondary href="/back" { "Cancel" } },
        html! { button.btn.danger type="button" { "Delete" } },
    ]));
    let row = page.select("div.button-row");
    assert_eq!(row.length(), 1);
    let kids: Vec<_> = row
        .children()
        .iter()
        .map(|node| node.text().to_string())
        .collect();
    assert_eq!(kids, ["Save", "Cancel", "Delete"]);
    let first = row.children().first();
    assert!(
        first.is(".btn:not(.secondary):not(.quiet):not(.danger)"),
        "the primary button comes first"
    );
}

#[test]
fn a_pop_over_that_holds_a_form_is_protected_while_open() {
    let user = user();
    let with_form = doc(layout::pop(
        html! { "Due" },
        html! { form method="post" action="/items/x/due" { (layout::csrf_field(&user)) button { "Save" } } },
        false,
    ));
    assert!(
        with_form
            .select("details.pop[data-pop][data-protect-open]")
            .exists()
    );
    assert!(!with_form.select("details.pop").is("[open]"));
    let plain = doc(layout::pop(html! { "Info" }, html! { p { "text" } }, true));
    assert!(plain.select("details.pop[data-pop]").exists());
    assert!(!plain.select("details.pop").is("[data-protect-open]"));
    assert!(
        plain.select("details.pop").is("[open]"),
        "a refused form draws its panel open"
    );
}

fn assets_dir() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("assets")
}

const STYLESHEETS: [&str; 11] = [
    "base",
    "board",
    "item",
    "stages",
    "tree",
    "items",
    "pages",
    "workflows",
    "labels",
    "editor",
    "syntax",
];

fn strip_comments(css: &str) -> String {
    let mut out = String::new();
    let mut rest = css;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        rest = match rest[start..].find("*/") {
            Some(end) => &rest[start + end + 2..],
            None => "",
        };
    }
    out.push_str(rest);
    out
}

/// The text outside every `@media` block, and each block as (condition, body).
fn split_media(css: &str) -> (String, Vec<(String, String)>) {
    let css = strip_comments(css);
    let (mut compact, mut queries) = (String::new(), Vec::new());
    let mut rest = css.as_str();
    while let Some(at) = rest.find("@media") {
        compact.push_str(&rest[..at]);
        let open = at + rest[at..].find('{').expect("a block follows @media");
        let condition = rest[at + 6..open]
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let (mut depth, mut end) = (0, open);
        for (offset, ch) in rest[open..].char_indices() {
            match ch {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        end = open + offset;
                        break;
                    }
                }
                _ => {}
            }
        }
        queries.push((condition, rest[open + 1..end].to_string()));
        rest = &rest[end + 1..];
    }
    compact.push_str(rest);
    (compact, queries)
}

fn read_css(name: &str) -> String {
    fs::read_to_string(assets_dir().join("css").join(format!("{name}.css"))).unwrap()
}

/// Queries of v1.2 in files that a later package rewrites (WP-134 `board.css`, WP-135 `item.css`,
/// WP-138 `tree.css`); each of them takes its lines out of this list.
const V12_QUERIES: [(&str, &str); 4] = [
    ("board", "(min-width: 768px)"),
    ("item", "(max-width: 899px) and (pointer: coarse)"),
    ("tree", "(max-width: 767.98px)"),
    ("tree", "(min-width: 768px)"),
];

/// Pixel widths of v1.2 on a board column, in a file that WP-134 rewrites.
const V12_PIXEL_WIDTHS: [(&str, &str); 1] = [("board", ".board-columns")];

#[test]
fn every_media_query_is_one_of_the_three_breakpoints_or_an_environment_feature() {
    let breakpoints = [
        "(min-width: 900px)",
        "(min-width: 1280px)",
        "(min-width: 1920px)",
    ];
    let environment = [
        "(prefers-color-scheme: dark)",
        "(pointer: coarse)",
        "(prefers-reduced-motion: reduce)",
    ];
    let normal = |text: &str| text.replace(": ", ":").replace(':', ": ");
    for name in STYLESHEETS {
        let (_, queries) = split_media(&read_css(name));
        for (condition, _) in queries {
            let condition = normal(&condition);
            let known = breakpoints.contains(&condition.as_str())
                || environment.contains(&condition.as_str())
                || V12_QUERIES
                    .iter()
                    .any(|(file, query)| *file == name && normal(query) == condition);
            assert!(known, "{name}.css: @media {condition}");
        }
    }
}

#[test]
fn desktop_rules_sit_at_the_end_of_the_file_under_one_comment() {
    for name in ["base", "items", "workflows"] {
        let css = read_css(name);
        let desktop = css.find("/* desktop */");
        let first_breakpoint = css.find("@media (min-width");
        if let Some(first) = first_breakpoint {
            let marker =
                desktop.unwrap_or_else(|| panic!("{name}.css has no /* desktop */ comment"));
            assert!(
                marker < first,
                "{name}.css: the comment comes before the first breakpoint"
            );
            assert!(
                !css[marker..].contains("@media (prefers-"),
                "{name}.css: an environment query after the desktop part"
            );
            assert!(
                !css[marker..].contains("@media (pointer"),
                "{name}.css: an environment query after the desktop part"
            );
        }
    }
}

#[test]
fn only_base_css_gives_the_side_column_the_pane_the_prose_and_a_board_column_a_pixel_width() {
    let subjects = [
        "[data-side]",
        ".side",
        ".pane",
        ".prose",
        ".board-column",
        ".item-columns",
    ];
    let properties = [
        "width",
        "min-width",
        "max-width",
        "flex-basis",
        "grid-template-columns",
        "grid-auto-columns",
    ];
    for name in STYLESHEETS.iter().filter(|name| **name != "base") {
        let css = read_css(name);
        let (compact, queries) = split_media(&css);
        let mut bodies = vec![compact];
        bodies.extend(queries.into_iter().map(|(_, body)| body));
        for text in bodies {
            for rule in text.split('}') {
                let Some((selector, declarations)) = rule.split_once('{') else {
                    continue;
                };
                if !subjects.iter().any(|subject| selector.contains(subject)) {
                    continue;
                }
                if V12_PIXEL_WIDTHS
                    .iter()
                    .any(|(file, tolerated)| file == name && selector.contains(tolerated))
                {
                    continue;
                }
                for declaration in declarations.split(';') {
                    let Some((property, value)) = declaration.split_once(':') else {
                        continue;
                    };
                    assert!(
                        !(properties.contains(&property.trim()) && value.contains("px")),
                        "{name}.css: {} {{ {} }}",
                        selector.trim(),
                        declaration.trim()
                    );
                }
            }
        }
    }
}

#[test]
fn base_css_names_the_tokens_of_the_contract() {
    let css = strip_comments(&read_css("base"));
    let (compact, queries) = split_media(&css);
    let at = |breakpoint: &str| {
        queries
            .iter()
            .filter(|(condition, _)| {
                condition.replace(' ', "") == format!("(min-width:{breakpoint}px)")
            })
            .map(|(_, body)| body.as_str())
            .collect::<String>()
    };
    let dark = queries
        .iter()
        .find(|(condition, _)| condition.contains("prefers-color-scheme"))
        .map(|(_, body)| body.as_str())
        .unwrap();
    for token in [
        "--s1: 4px",
        "--s2: 8px",
        "--s3: 12px",
        "--s4: 16px",
        "--s5: 24px",
        "--s6: 32px",
    ] {
        assert!(compact.contains(token), "{token}");
    }
    for token in [
        "--gutter: 16px",
        "--header-h: 52px",
        "--control-h: 32px",
        "--measure: 76ch",
        "--side: 300px",
        "--col-min: 264px",
        "--col-max: 380px",
        "--hover: #eef1f6",
        "--selected: #e3ecfb",
        "--shadow: 0 6px 24px rgb(0 0 0 / .14)",
    ] {
        assert!(compact.contains(token), "{token}");
    }
    for token in [
        "--hover: #232831",
        "--selected: #1f2e48",
        "--shadow: 0 6px 24px rgb(0 0 0 / .5)",
    ] {
        assert!(dark.contains(token), "{token}");
    }
    assert!(at("900").contains("--gutter: 24px"));
    assert!(at("1280").contains("--gutter: 32px") && at("1280").contains("--side: 340px"));
    assert!(at("1920").contains("--side: 360px"));
    assert!(
        compact.contains("--target: 24px")
            && queries
                .iter()
                .any(|(c, b)| c.contains("pointer: coarse") && b.contains("--control-h: 44px"))
    );
    for old in ["--prose", "--pane", "--board-col"] {
        assert!(!css.contains(old), "{old} is not a token of the contract");
    }
    assert!(compact.contains("font: 15px/1.5"));
}

/// Contrast of two `#rrggbb` colours (WCAG 2).
fn contrast(a: &str, b: &str) -> f64 {
    let luminance = |hex: &str| {
        let channel = |at: usize| {
            let value = f64::from(u8::from_str_radix(&hex[at..at + 2], 16).unwrap()) / 255.0;
            if value <= 0.03928 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(1) + 0.7152 * channel(3) + 0.0722 * channel(5)
    };
    let (high, low) = (
        luminance(a).max(luminance(b)),
        luminance(a).min(luminance(b)),
    );
    (high + 0.05) / (low + 0.05)
}

#[test]
fn text_on_the_hover_and_selected_tints_reads_at_4_5_to_1_in_both_themes() {
    let css = strip_comments(&read_css("base"));
    let (compact, queries) = split_media(&css);
    let dark = queries
        .iter()
        .find(|(c, _)| c.contains("prefers-color-scheme"))
        .map(|(_, b)| b.clone())
        .unwrap();
    let value = |text: &str, token: &str| {
        let start = text
            .find(&format!("{token}: #"))
            .unwrap_or_else(|| panic!("{token}"))
            + token.len()
            + 2;
        text[start..start + 7].to_string()
    };
    for (theme, text) in [("light", &compact), ("dark", &dark)] {
        let fg = value(if theme == "light" { &compact } else { &dark }, "--fg");
        for tint in ["--hover", "--selected"] {
            let ratio = contrast(&fg, &value(text, tint));
            assert!(ratio >= 4.5, "{theme} {tint}: {ratio:.2}");
        }
    }
}

/// The declarations of the rule with exactly this selector in a flat block, as (name, value).
fn declarations(block: &str, selector: &str) -> Option<Vec<(String, String)>> {
    let mut found: Option<Vec<(String, String)>> = None;
    for rule in block.split('}') {
        let Some((head, body)) = rule.split_once('{') else {
            continue;
        };
        let head = head.split_whitespace().collect::<Vec<_>>().join(" ");
        if head.split(',').any(|part| part.trim() == selector) {
            let mut list = found.take().unwrap_or_default();
            list.extend(body.split(';').filter_map(|declaration| {
                let (name, value) = declaration.split_once(':')?;
                Some((name.trim().to_string(), value.trim().to_string()))
            }));
            found = Some(list);
        }
    }
    found
}

#[test]
fn a_pop_over_in_the_side_column_is_drawn_in_the_flow_and_an_open_edit_cell_spans_the_row() {
    let css = read_css("base");
    let (_, queries) = split_media(&css);
    let (_, desktop) = queries
        .iter()
        .find(|(condition, _)| condition == "(min-width: 900px)")
        .expect("the 900 px block");
    let has = |selector: &str, name: &str, value: &str| {
        declarations(desktop, selector)
            .unwrap_or_else(|| panic!("no rule for {selector}"))
            .iter()
            .rev()
            .find(|(n, _)| n == name)
            .is_some_and(|(_, v)| v == value)
    };
    for (name, value) in [
        ("position", "static"),
        ("width", "auto"),
        ("max-width", "none"),
        ("max-height", "none"),
        ("overflow", "visible"),
    ] {
        assert!(
            has("[data-side] .pop-panel", name, value),
            "[data-side] .pop-panel needs {name}: {value}, or the column's own scroll clips it"
        );
    }
    assert!(
        has("[data-side]", "overflow", "auto") && has("[data-side]", "position", "sticky"),
        "the column scrolls by itself, so a panel in the flow is reached by scrolling it"
    );
    assert!(
        has(".side-edit:has(> .pop[open])", "grid-column", "1 / -1"),
        "an open pencil cell spans the row, or its panel is as wide as the pencil"
    );
    assert!(
        has(".pick .pick-option:not([hidden])", "display", "flex"),
        "a list inside `.attributes form` keeps its rows, whatever `.attributes form label` says"
    );
    let side = declarations(desktop, "[data-side] .pop-panel").unwrap();
    assert!(
        !side
            .iter()
            .any(|(name, value)| name == "position" && value == "absolute"),
        "no floating panel in the side column"
    );
}

fn compact_part() -> String {
    STYLESHEETS
        .iter()
        .map(|name| {
            split_media(&read_css(name))
                .0
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The hash of the rules outside every `@media` block of the stylesheets, in `app.css` order.
/// WP-131's report gives it and WP-143 checks it again: a package that changes the compact
/// layout says so and updates this line.
const COMPACT_HASH: &str = "a57c819c441b398b70770896b6408422f5d427e091d00c8f31991f62fb5ea04e";

#[test]
fn the_compact_part_of_the_stylesheets_has_the_hash_that_was_reported() {
    let part = compact_part();
    assert!(
        !part.contains("board-width"),
        "the page cap is gone from the frame"
    );
    assert_eq!(Hash::of(part.as_bytes()).to_string(), COMPACT_HASH);
}

fn script(name: &str) -> String {
    fs::read_to_string(assets_dir().join("js").join(name)).unwrap()
}

/// The text of every string and template literal of a script, comments left out. A `${}` in a
/// template stands for one letter, so that a selector built from a template is still read as one.
/// A selector may sit in a constant, an array or a template: reading only the first argument of
/// `querySelector` would miss all three.
fn literals(source: &str) -> Vec<String> {
    let mut lexer = Lexer {
        chars: source.chars().collect(),
        at: 0,
        found: Vec::new(),
    };
    lexer.code(false);
    lexer.found
}

struct Lexer {
    chars: Vec<char>,
    at: usize,
    found: Vec<String>,
}

impl Lexer {
    fn peek(&self, ahead: usize) -> Option<char> {
        self.chars.get(self.at + ahead).copied()
    }

    /// Reads code to the end of the source, or to the `}` that closes a `${` when `nested`.
    fn code(&mut self, nested: bool) {
        let mut depth = 0usize;
        let mut last = None;
        while let Some(ch) = self.peek(0) {
            match ch {
                '/' if self.peek(1) == Some('/') => {
                    while self.peek(0).is_some_and(|c| c != '\n') {
                        self.at += 1;
                    }
                    continue;
                }
                '/' if self.peek(1) == Some('*') => {
                    self.at += 2;
                    while self.peek(0).is_some()
                        && !(self.peek(0) == Some('*') && self.peek(1) == Some('/'))
                    {
                        self.at += 1;
                    }
                    self.at += 2;
                    continue;
                }
                '/' if last.is_none_or(|c| "(,=:[!&|?{};".contains(c)) => self.regex(),
                '\'' | '"' => self.quoted(ch),
                '`' => self.template(),
                '{' => {
                    depth += 1;
                    self.at += 1;
                }
                '}' if nested && depth == 0 => return,
                '}' => {
                    depth = depth.saturating_sub(1);
                    self.at += 1;
                }
                _ => self.at += 1,
            }
            if !ch.is_whitespace() {
                last = Some(ch);
            }
        }
    }

    /// Skips a regular expression literal: a quote in it does not start a string.
    fn regex(&mut self) {
        self.at += 1;
        let mut class = false;
        while let Some(ch) = self.peek(0) {
            self.at += 1;
            match ch {
                '\\' => self.at += 1,
                '[' => class = true,
                ']' => class = false,
                '/' if !class => return,
                '\n' => return,
                _ => {}
            }
        }
    }

    /// Reads a `'` or `"` string; one that runs into a line end was not a string, and is dropped.
    fn quoted(&mut self, quote: char) {
        self.at += 1;
        let mut text = String::new();
        while let Some(ch) = self.peek(0) {
            match ch {
                '\\' => {
                    text.extend(self.peek(1));
                    self.at += 2;
                }
                '\n' => return,
                _ if ch == quote => {
                    self.at += 1;
                    self.found.push(text);
                    return;
                }
                _ => {
                    text.push(ch);
                    self.at += 1;
                }
            }
        }
    }

    /// Reads a template; the code of a `${}` is read for the literals in it.
    fn template(&mut self) {
        self.at += 1;
        let mut text = String::new();
        while let Some(ch) = self.peek(0) {
            match ch {
                '\\' => {
                    text.extend(self.peek(1));
                    self.at += 2;
                }
                '`' => {
                    self.at += 1;
                    break;
                }
                '$' if self.peek(1) == Some('{') => {
                    self.at += 2;
                    text.push('x');
                    self.code(true);
                    self.at += 1;
                }
                _ => {
                    text.push(ch);
                    self.at += 1;
                }
            }
        }
        self.found.push(text);
    }
}

/// Whether a selector names a class (a `.` outside brackets, quotes and numbers).
fn names_a_class(selector: &str) -> bool {
    let mut depth = 0;
    let mut chars = selector.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '[' => depth += 1,
            ']' => depth -= 1,
            '.' if depth == 0
                && chars
                    .peek()
                    .is_some_and(|next| next.is_alphabetic() || *next == '_' || *next == '-') =>
            {
                return true;
            }
            _ => {}
        }
    }
    false
}

#[test]
fn the_new_scripts_find_markup_only_by_data_hooks() {
    for name in ["ui.js", "items.js", "dag.js"] {
        let source = script(name);
        for text in literals(&source) {
            assert!(!names_a_class(&text), "{name}: {text}");
        }
        assert!(
            !source.contains("classList")
                && !source.contains("className")
                && !source.contains("getElementsByClassName"),
            "{name}"
        );
    }
    let ui = script("ui.js");
    for hook in [
        "data-pop",
        "data-pick",
        "data-pick-search",
        "data-pick-list",
        "data-pick-count",
        "data-toast",
        "data-cancel",
    ] {
        assert!(ui.contains(hook), "ui.js binds {hook}");
    }
    assert!(
        ui.contains("noted:refreshed"),
        "ui.js binds again after a live refresh"
    );
    assert!(!ui.starts_with("/* Stub"));
    assert!(
        !ui.contains("style.") && !ui.contains("setAttribute('style'"),
        "no inline style from a script"
    );
}

#[test]
fn the_selector_scanner_finds_classes() {
    assert!(names_a_class("a.btn"));
    assert!(names_a_class(".pick"));
    assert!(!names_a_class("[data-pick] > label"));
    assert!(!names_a_class("a[href='x.y']"));
}

#[test]
fn the_literal_reader_finds_a_selector_wherever_it_is_held() {
    let hits = |source: &str| {
        literals(source)
            .iter()
            .filter(|text| names_a_class(text))
            .cloned()
            .collect::<Vec<_>>()
    };
    assert_eq!(
        literals("a.querySelector('[data-x] .y'); b.closest(\"a\")"),
        ["[data-x] .y", "a"]
    );
    assert_eq!(hits("const pick = '.pick'; x.closest(pick);"), [".pick"]);
    assert_eq!(
        hits("const all = ['a[data-x]', \"a.btn\", `.card`];"),
        ["a.btn", ".card"]
    );
    assert_eq!(hits("x.matches(`.${name}`)"), [".x"]);
    assert_eq!(
        hits("x.matches(`[data-${kind}] .${name}`)"),
        ["[data-x] .x"]
    );
    assert_eq!(hits("f(`a ${b.c} ${g('.d')}`)"), [".d"]);
    assert!(hits("const text = `${shown} of ${labels.length}`;").is_empty());
    assert!(hits("// .pick\n/* .pick */ let x = 1;").is_empty());
    assert!(hits("const text = 'No match. Type a new name...';").is_empty());
    assert!(hits("const words = text.split(/[\"'.,]+/).filter(Boolean); f('a');").is_empty());
    assert_eq!(hits("const words = text.split(/[\"']+/); f('.d');"), [".d"]);
    assert_eq!(hits("let half = n / 2; f('.d');"), [".d"]);
    assert_eq!(hits("let stray = it's\nf('.d');"), [".d"]);
    assert_eq!(hits("f('it\\'s'); g('.d');"), [".d"]);
}

#[test]
#[ignore = "needs Node (`node --check`); the report shows the run"]
fn every_script_passes_node_check() {
    for name in [
        "js/core.js",
        "js/ui.js",
        "js/board.js",
        "js/item.js",
        "js/items.js",
        "js/dag.js",
        "editor-glue.js",
    ] {
        let status = std::process::Command::new("node")
            .arg("--check")
            .arg(assets_dir().join(name))
            .status()
            .unwrap();
        assert!(status.success(), "{name}");
    }
}

/// A model of the few parts of the DOM that `ui.js` reads, and the cases that need no browser.
/// It is a Node script, read from standard input; the browser run of the same rules is the
/// report's.
const UI_MODEL: &str = r####"const fs = require('node:fs');
const source = fs.readFileSync(process.env.UI_JS, 'utf8');
const failures = [];
const check = (name, ok, detail) => { if (!ok) failures.push(`${name}: ${JSON.stringify(detail)}`); };

class Fake {
  constructor(props = {}) {
    Object.assign(this, {nodeType: 1, attrs: {}, is: [], one: {}, all: {}, up: {}, inside: [], hidden: false, textContent: '', events: []}, props);
  }
  getAttribute(name) { return name in this.attrs ? this.attrs[name] : null; }
  hasAttribute(name) { return name in this.attrs; }
  setAttribute(name, value) { this.attrs[name] = value; }
  matches(selector) { return this.is.includes(selector); }
  closest(selector) { return selector in this.up ? this.up[selector] : (this.matches(selector) ? this : null); }
  querySelector(selector) { return this.one[selector] ?? null; }
  querySelectorAll(selector) { return this.all[selector] ?? []; }
  contains(other) { return other === this || this.inside.includes(other); }
  addEventListener() {}
  dispatchEvent(event) { this.events.push(event.type); return true; }
  focus() {}
  click() { this.clicked = true; }
}

// A fresh script on a fresh document; `setup` fills the document before the script runs.
function load(setup = () => {}) {
  const registry = [];
  const observers = [];
  const doc = {all: {}, one: {}};
  const document = {
    addEventListener(type, fn, capture) { registry.push({type, fn, capture: capture === true}); },
    querySelectorAll(selector) { return doc.all[selector] ?? []; },
    querySelector(selector) { return doc.one[selector] ?? null; },
    createElement(tag) { return new Fake({tagName: tag.toUpperCase()}); },
    activeElement: null,
  };
  const window = {noted: {holdsDraft: node => node.draft === true}};
  class MutationObserver {
    constructor(fn) { observers.push(fn); }
    observe() {}
    takeRecords() { return []; }
    disconnect() {}
  }
  setup(doc);
  new Function('document', 'window', 'HTMLElement', 'MutationObserver', source)(document, window, Fake, MutationObserver);
  const fire = (type, target, extra = {}) => {
    const event = {
      type, target, defaultPrevented: false, stopped: false, isTrusted: true, button: 0,
      preventDefault() { this.defaultPrevented = true; }, stopPropagation() { this.stopped = true; }, ...extra,
    };
    for (const l of registry.filter(l => l.type === type && l.capture)) l.fn(event);
    if (!event.stopped) for (const l of registry.filter(l => l.type === type && !l.capture)) l.fn(event);
    return event;
  };
  return {doc, fire, observers};
}

// An `Into` picker: unnamed boxes that fill the field `tags` of the form around the pop-over.
function into(fieldValue, offered, type = 'checkbox') {
  const field = new Fake({tagName: 'INPUT', name: 'tags', value: fieldValue});
  const form = new Fake({elements: [field], is: ['form'], draft: false, reset() { this.resets = (this.resets || 0) + 1; }});
  const pick = new Fake({attrs: {'data-pick': 'tags'}, up: {form}});
  const boxes = offered.map(value => new Fake({
    tagName: 'INPUT', type, value, checked: false, is: ['input[type=checkbox], input[type=radio]'], up: {'[data-pick]': pick},
  }));
  const labels = boxes.map(box => new Fake({textContent: box.value, one: {input: box}}));
  Object.assign(pick.all, {
    '[data-pick-list] input': boxes, '[data-pick-list] input:not([name])': boxes,
    '[data-pick-list] input[type=radio]': boxes, '[data-pick-list] > label': labels,
  });
  pick.inside = boxes;
  const pop = new Fake({open: true, is: ['[data-pop]'], all: {'[data-pick]': [pick], 'input, select, textarea': boxes}});
  pop.inside = [pick, ...boxes];
  pick.up['[data-pop]'] = pop;
  const cancel = new Fake({is: ['a[data-cancel]'], up: {form, '[data-pop]': pop}});
  cancel.up['a[data-cancel]'] = cancel;
  pop.inside.push(cancel);
  form.all['a[data-cancel]'] = [cancel];
  return {field, form, pick, pop, boxes, cancel, ticked: () => boxes.filter(box => box.checked).map(box => box.value)};
}
function ticker(ui, fire) {
  return (value, on = true) => {
    const box = ui.boxes.find(box => box.value === value);
    box.checked = on;
    fire('change', box);
  };
}
function opened(fieldValue, offered, type) {
  const ui = into(fieldValue, offered, type);
  const env = load(doc => { doc.all['[data-pop][open]'] = [ui.pop]; });
  env.fire('toggle', ui.pop);
  return {...ui, ...env, tick: ticker(ui, env.fire)};
}

{
  const ui = opened('done, ops', ['done', 'hpc', 'ops']);
  check('opening sets the boxes from the words of the field', ui.ticked().join() === 'done,ops', ui.ticked());
  ui.tick('hpc');
  check('a tick keeps a word that was typed (T2)', ui.field.value === 'done, ops, hpc', ui.field.value);
}
{
  const ui = opened('done hpc', ['done', 'hpc', 'ops']);
  ui.tick('done', false);
  check('an untick removes the word of a space-separated field (T6)', ui.field.value === 'hpc', ui.field.value);
}
{
  const ui = opened('done,ops   extra', ['done', 'hpc', 'ops']);
  ui.tick('hpc');
  const added = ui.field.value;
  ui.tick('hpc', false);
  const back = ui.field.value;
  ui.tick('done', false);
  check('commas and runs of white space split words', added === 'done, ops, extra, hpc' && back === 'done, ops, extra' && ui.field.value === 'ops, extra', [added, back, ui.field.value]);
}
{
  const ui = opened('done,  ops', ['done', 'hpc', 'ops']);
  ui.tick('done');
  check('a tick of a word that is there leaves the text and sends nothing', ui.field.value === 'done,  ops' && ui.field.events.length === 0, [ui.field.value, ui.field.events]);
  ui.tick('hpc', false);
  check('an untick of a word that is not there does the same', ui.field.value === 'done,  ops' && ui.field.events.length === 0, [ui.field.value, ui.field.events]);
}
{
  const ui = opened('ops ops done', ['done', 'hpc', 'ops']);
  ui.tick('ops', false);
  check('an untick removes every repeat, the server does not deduplicate', ui.field.value === 'done', ui.field.value);
}
{
  const ui = opened('done\u00a0ops\u3000hpc', ['done', 'hpc', 'ops']);
  check('white space is the server\'s: no-break and ideographic spaces split', ui.ticked().join() === 'done,hpc,ops', ui.ticked());
}
{
  const ui = opened('weird done', ['done', 'hpc', 'ops'], 'radio');
  check('a single choice shows the first offered word', ui.ticked().join() === 'done', ui.ticked());
  ui.boxes.find(box => box.value === 'done').checked = false;
  ui.tick('hpc');
  check('a single choice replaces the offered word and keeps the typed one', ui.field.value === 'weird, hpc' && ui.ticked().join() === 'hpc', [ui.field.value, ui.ticked()]);
}
{
  const ui = into('', ['a', 'b']);
  const select = new Fake({tagName: 'SELECT', name: 'tags', value: ''});
  ui.form.elements[0] = select;
  const env = load(doc => { doc.all['[data-pop][open]'] = [ui.pop]; });
  env.fire('toggle', ui.pop);
  ticker(ui, env.fire)('b');
  check('a select field keeps its handling', select.value === 'b' && select.events.join() === 'change', [select.value, select.events]);
}

// Cancel of a pop-over inside a larger form puts back what the pop-over changed (R131-3).
{
  const ui = opened('done', ['done', 'hpc', 'ops']);
  ui.tick('ops');
  const event = ui.fire('click', ui.cancel);
  check('Cancel inside a larger form restores the field to what it held when the pop opened', ui.field.value === 'done', ui.field.value);
  check('Cancel inside a larger form does not reset the form around it', !ui.form.resets, ui.form.resets);
  check('Cancel inside a larger form stays on the page and closes the pop', event.defaultPrevented && ui.pop.open === false, [event.defaultPrevented, ui.pop.open]);
  check('the boxes are put back with the field', ui.ticked().join() === 'done', ui.ticked());
}
{
  const ui = opened('done', ['done', 'hpc', 'ops']);
  const bar = new Fake({is: ['a[data-cancel]'], up: {'a[data-cancel]': null, '[data-pop]': null, form: ui.form}});
  bar.up['a[data-cancel]'] = bar;
  ui.form.all['a[data-cancel]'] = [ui.cancel, bar];
  ui.tick('ops');
  const event = ui.fire('click', ui.cancel, {isTrusted: false});
  check('a script click on the pop\'s Cancel goes on to the form\'s own Cancel (the editor\'s :q)', bar.clicked === true && event.defaultPrevented && ui.field.value === 'done, ops' && ui.pop.open === true, [bar.clicked, event.defaultPrevented, ui.field.value, ui.pop.open]);
}

// Cancel of a pop-over with its own form follows its link unless another form holds a draft (R131-4).
function own(elsewhereDraft) {
  const form = new Fake({is: ['form'], draft: false, reset() { this.resets = (this.resets || 0) + 1; }});
  const pop = new Fake({open: true, is: ['[data-pop]'], all: {'[data-pick]': []}});
  const cancel = new Fake({is: ['a[data-cancel]'], up: {form, '[data-pop]': pop}});
  cancel.up['a[data-cancel]'] = cancel;
  pop.inside = [form, cancel];
  const other = new Fake({is: ['form'], draft: elsewhereDraft});
  const main = new Fake({all: {'form, [data-draft]': [form, other]}});
  const env = load(doc => { doc.one.main = main; });
  return {form, pop, cancel, ...env};
}
{
  const ui = own(false);
  const event = ui.fire('click', ui.cancel);
  check('Cancel of a pop with its own form follows its link when no other form holds a draft', !event.defaultPrevented && !ui.form.resets, [event.defaultPrevented, ui.form.resets]);
}
{
  const ui = own(true);
  const event = ui.fire('click', ui.cancel);
  check('Cancel of a pop with its own form stays when another form holds typed text', event.defaultPrevented && ui.form.resets === 1 && ui.pop.open === false, [event.defaultPrevented, ui.form.resets, ui.pop.open]);
}

// Looking through a list is not a draft: core.js listens on main and must never hear of it (R131-4).
{
  const env = load();
  const search = new Fake({is: ['[data-pick-search]'], up: {'[data-pick]': null}});
  const typed = env.fire('input', search);
  const changed = env.fire('change', search);
  const other = env.fire('input', new Fake({is: ['input']}));
  check('input and change of the picker search stop before main', typed.stopped && changed.stopped, [typed.stopped, changed.stopped]);
  check('every other input still reaches main', !other.stopped, other.stopped);
}

// A toast whose children a script replaced gets its close button back (R131-6).
{
  const text = () => new Fake({nodeType: 3, textContent: 'Moved'});
  class Toast extends Fake {
    append(...nodes) { this.childNodes.push(...nodes); }
    replaceChildren(...nodes) { this.childNodes = nodes; }
    contains(node) { return node === this || this.childNodes.includes(node); }
  }
  const toast = new Toast({is: ['[data-toast]'], childNodes: [text()]});
  toast.up['[data-toast]'] = toast;
  const env = load(doc => { doc.all['[data-toast]'] = [toast]; });
  const close = toast.childNodes.find(node => node.tagName === 'BUTTON');
  check('a toast with text gets a close button', !!close, toast.childNodes.length);
  toast.replaceChildren(text());
  env.observers.forEach(observe => observe([{target: toast}]));
  check('the close button is back after a script replaced the children', toast.childNodes.includes(close), toast.childNodes.length);
}

// Cancel after the field was edited undoes only the pop-over's own words (C131-1).
{
  const cancel = ui => ui.fire('click', ui.cancel);
  const reopen = ui => { ui.pop.open = false; ui.fire('toggle', ui.pop); ui.pop.open = true; ui.fire('toggle', ui.pop); };
  const offered = ['done', 'hpc', 'ops'];
  {
    const ui = opened('done', offered);
    ui.tick('ops');
    ui.field.value = 'done, ops extra';
    cancel(ui);
    check('C1: Cancel after typing in the field keeps the typed word, drops the ticked one, keeps the rest', ui.field.value === 'done, extra' && ui.ticked().join() === 'done' && ui.pop.open === false, [ui.field.value, ui.ticked(), ui.pop.open]);
  }
  {
    const ui = opened('done', offered);
    ui.tick('ops');
    ui.field.value = 'done extra';
    cancel(ui);
    check('C1b: the word the pop-over added was deleted by hand: nothing to remove, the text is untouched', ui.field.value === 'done extra', ui.field.value);
  }
  {
    const ui = opened('done, ops', offered);
    ui.tick('ops', false);
    ui.field.value = 'done ops';
    cancel(ui);
    check('C1b: the word the pop-over removed was typed back: it is not added twice', ui.field.value === 'done ops', ui.field.value);
  }
  {
    const ui = opened('done', offered);
    ui.tick('ops');
    ui.field.value = 'done, ops hpc';
    cancel(ui);
    check('C1c: a word typed by hand that the list also offers stays (its box did not change)', ui.field.value === 'done, hpc' && ui.ticked().join() === 'done', [ui.field.value, ui.ticked()]);
  }
  {
    const ui = opened('done', offered);
    ui.tick('ops');
    reopen(ui);
    ui.tick('hpc');
    ui.field.value = 'done, ops, hpc extra';
    cancel(ui);
    check('C1d: Esc, reopen, tick, type, Cancel: the snapshot is the reopen\'s (ops stays, hpc goes, extra stays)', ui.field.value === 'done, ops, extra' && ui.ticked().join() === 'done,ops', [ui.field.value, ui.ticked()]);
  }
  {
    const ui = opened('done', offered);
    ui.tick('ops');
    reopen(ui);
    ui.field.value = 'done, ops extra';
    cancel(ui);
    check('C1d: Esc, reopen, type only, Cancel: the pop-over changed nothing, so the typed text stays', ui.field.value === 'done, ops extra', ui.field.value);
  }
  {
    const ui = opened('done', offered);
    ui.tick('ops');
    ui.field.value = 'done, ops extra';
    ui.tick('hpc');
    cancel(ui);
    check('C1e: a tick after typing does not make the typed word the picker\'s', ui.field.value === 'done, extra', ui.field.value);
  }
  {
    const ui = opened('done,  ops', offered);
    ui.tick('hpc');
    cancel(ui);
    check('an untouched field is put back byte for byte, spacing included', ui.field.value === 'done,  ops' && ui.ticked().join() === 'done,ops', [ui.field.value, ui.ticked()]);
  }
  {
    const ui = opened('weird done', offered, 'radio');
    ui.tick('hpc');
    ui.field.value = 'weird, hpc extra';
    cancel(ui);
    check('a single choice: Cancel after typing puts back the offered word and keeps the typed ones', ui.field.value === 'weird, extra, done' && ui.ticked().join() === 'done', [ui.field.value, ui.ticked()]);
  }
  {
    const ui = into('a', ['a', 'b']);
    const select = new Fake({tagName: 'SELECT', name: 'tags', value: 'a'});
    ui.form.elements[0] = select;
    const env = load(doc => { doc.all['[data-pop][open]'] = [ui.pop]; });
    env.fire('toggle', ui.pop);
    ticker(ui, env.fire)('b');
    env.fire('click', ui.cancel);
    check('a select field is put back to its value at open, as before', select.value === 'a', select.value);
  }
}

if (failures.length) { console.log(failures.join('\n')); process.exit(1); }
console.log('model ok');
process.exit(0);
"####;

#[test]
#[ignore = "needs Node; the report shows the run"]
fn ui_js_keeps_its_rules_in_a_model_of_the_dom() {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let mut node = Command::new("node")
        .arg("-")
        .env("UI_JS", assets_dir().join("js/ui.js"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    node.stdin
        .take()
        .unwrap()
        .write_all(UI_MODEL.as_bytes())
        .unwrap();
    let out = node.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

fn texts(selection: &Selection<'_>) -> Vec<String> {
    selection
        .iter()
        .map(|node| node.text().trim().to_string())
        .collect()
}

fn hrefs(selection: &Selection<'_>) -> Vec<String> {
    selection
        .iter()
        .filter_map(|node| node.attr("href").map(|h| h.to_string()))
        .collect()
}

/// The shell of one signed-in page: header, search, user pop-over, compact bars.
fn assert_shell(page: &Document, label: &str, section: &str, remote: bool) {
    let mut entries = vec!["Board", "Items", "Workflows", "Labels"];
    let mut targets = vec!["/board", "/items", "/workflows", "/labels"];
    if remote {
        entries.push("Sync");
        targets.push("/sync");
    }
    let nav = page.select("header nav.desktop-nav a");
    assert_eq!(texts(&nav), entries, "{label}");
    assert_eq!(hrefs(&nav), targets, "{label}");
    let marked = page.select("header nav.desktop-nav a[aria-current=page]");
    assert_eq!(
        (marked.length(), marked.attr("href").as_deref()),
        (1, Some(section)),
        "{label}"
    );
    let search = page.select("header form[role=search]");
    assert_eq!(search.length(), 1, "{label}");
    assert_eq!(search.attr("method").as_deref(), Some("get"), "{label}");
    assert_eq!(search.attr("action").as_deref(), Some("/items"), "{label}");
    assert_eq!(
        names(&search.select("input, select, textarea, button[name]")),
        ["q"],
        "{label}: the one field"
    );
    assert!(
        search
            .select("input[name=q][type=search][aria-label]")
            .exists(),
        "{label}"
    );
    let new_item = page.select("header .desktop-actions a[href='/items/new']");
    assert_eq!(new_item.text().trim(), "New item", "{label}");
    let pop = page.select("header .user-pop details[data-pop]");
    assert_eq!(pop.length(), 1, "{label}");
    assert!(
        pop.select("summary").text().contains("sample") || pop.select("summary .account").exists(),
        "{label}"
    );
    let logout = pop.select("div.pop-panel form[method=post][action='/logout']");
    assert_eq!(logout.length(), 1, "{label}");
    assert!(logout.select("input[name=csrf]").exists(), "{label}");
    let more = page.select("header details.more nav");
    let mut more_entries = vec!["Workflows", "Labels"];
    if remote {
        more_entries.push("Sync");
    }
    assert_eq!(texts(&more.select("a")), more_entries, "{label}");
    assert!(
        more.select("form[method=post][action='/logout'] button")
            .exists(),
        "{label}"
    );
    let bar = page.select("nav.tab-bar a");
    assert_eq!(texts(&bar), ["Board", "Items", "New"], "{label}");
    assert_eq!(hrefs(&bar), ["/board", "/items", "/items/new"], "{label}");
    for name in ["Todos", "Tree", "Search"] {
        for scope in ["header nav a", "nav.tab-bar a", "header details.more a"] {
            assert!(
                !texts(&page.select(scope)).iter().any(|text| text == name),
                "{label}: an entry named {name}"
            );
        }
    }
    let reachable = hrefs(&page.select("header a, nav.tab-bar a"));
    for destination in targets.iter().chain(&["/items/new"]) {
        assert!(
            reachable.iter().any(|href| href == destination),
            "{label}: {destination} is one click away"
        );
    }
    assert!(page.select("main.page-content").exists(), "{label}");
    assert!(
        !page.select("main.board-width").exists(),
        "{label}: the 1280 px page cap is gone"
    );
}

#[tokio::test]
async fn every_signed_in_page_has_the_header_and_the_bars() {
    let browser = Browser::new().await;
    // `GET /items` is an adapter that redirects to `/tree` until WP-138; the page it shows marks Items.
    for (path, section) in [
        ("/board", "/board"),
        ("/tree", "/items"),
        ("/todos", "/items"),
        ("/search", "/items"),
        ("/workflows", "/workflows"),
        ("/labels", "/labels"),
        ("/items/new", "/items/new"),
    ] {
        let page = browser.get(path).await;
        if section == "/items/new" {
            // "New item" is not part of the navigation: no entry of it is marked.
            assert!(
                !page
                    .select("header nav.desktop-nav a[aria-current=page]")
                    .exists(),
                "{path}"
            );
            assert_eq!(
                page.select("header .desktop-actions a[aria-current=page]")
                    .attr("href")
                    .as_deref(),
                Some("/items/new")
            );
            continue;
        }
        assert_shell(&page, path, section, false);
    }
    let user = user();
    for (tab, section) in [(Tab::Sync, "/sync"), (Tab::Items, "/items")] {
        let frame = Layout {
            title: "Page",
            tab: Some(tab),
            user: Some(&user),
            store: Dashboard {
                name: "Sample".into(),
                has_remote: true,
            },
            editor: false,
        };
        let page = Document::from(layout::page(&frame, html! {}).into_string());
        assert_shell(&page, section, section, true);
    }
}

#[test]
fn the_sign_in_page_has_no_navigation() {
    let frame = Layout {
        title: "Sign in",
        tab: None,
        user: None,
        store: Dashboard {
            name: "Sample".into(),
            has_remote: false,
        },
        editor: false,
    };
    let page = Document::from(layout::page(&frame, html! {}).into_string());
    assert!(!page.select("nav, details, form[role=search]").exists());
}
