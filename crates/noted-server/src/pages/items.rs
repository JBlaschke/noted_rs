//! The Items page and its preview pane: `GET /items` and `GET /items/{id}/peek` (§10.2).

use std::collections::{BTreeMap, BTreeSet};

use axum::extract::{Path, RawQuery, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use maud::{Html, html};
use noted_core::{
    DueFilter, Entry, Index, ItemFilter, ItemId, ItemRow, ItemSort, ItemState, Kind, LabelDef,
    Preset, TodoState, config::StoreConfig, limits, ops,
};

use crate::app::AppState;
use crate::auth::SignedIn;
use crate::pages::layout::{self, Layout, PageError, Tab};
use crate::render::{RenderCtx, render_markdown};

/// What the page needs to draw the rows: the index, the labels and the names of workflows,
/// and the address that a "Next stage" form returns to.
struct Rows<'a> {
    index: &'a Index,
    user: &'a SignedIn,
    config: &'a StoreConfig,
    next: &'a str,
    today: jiff::civil::Date,
}

/// `GET /items`. The raw query string is read by `ItemFilter::from_query`, which drops an
/// unknown key, value or label and fills a repeated `label`; `open` (the item in the preview
/// pane) is read from the same string.
pub async fn list(
    State(state): State<AppState>,
    user: SignedIn,
    RawQuery(query): RawQuery,
) -> Result<Response, PageError> {
    let raw = query.unwrap_or_default();
    let dashboard = state.dashboard();
    let page = state
        .blocking(move |store, index| {
            let config = store.config()?;
            let workflows = ops::list_workflows(store).unwrap_or_default();
            let content = draw(
                index,
                &user,
                &config,
                &workflows,
                &raw,
                layout::today(),
                limits::MAX_ITEM_ROWS,
            );
            Ok::<_, PageError>(layout::page(
                &Layout {
                    editor: false,
                    title: "Items",
                    tab: Some(Tab::Items),
                    user: Some(&user),
                    store: dashboard,
                },
                content,
            ))
        })
        .await?;
    Ok(page.into_response())
}

/// The value of the last `key` of a query string, as written (it may be empty).
fn written(raw: &str, key: &str) -> Option<String> {
    url::form_urlencoded::parse(raw.as_bytes())
        .filter(|(k, _)| k == key)
        .map(|(_, v)| v.into_owned())
        .last()
}

/// The query of `filter` as an address.
fn address(filter: &ItemFilter) -> String {
    let query = filter.to_query();
    if query.is_empty() {
        "/items".into()
    } else {
        format!("/items?{query}")
    }
}

/// Whether any condition selects rows (a sort or a root does not).
fn narrowed(filter: &ItemFilter) -> bool {
    filter.text.as_deref().is_some_and(|t| !t.trim().is_empty())
        || filter.kind.is_some()
        || filter.state != ItemState::All
        || !filter.labels.is_empty()
        || filter.workflow.is_some()
        || filter.due != DueFilter::Any
}

/// The address a "Next stage" form returns to: the page as it was asked for, when that is
/// something the advance route accepts as a local path, else its canonical form.
fn return_path(raw: &str, filter: &ItemFilter) -> String {
    let asked = if raw.is_empty() {
        "/items".to_owned()
    } else {
        format!("/items?{raw}")
    };
    if asked.bytes().all(|b| b.is_ascii_graphic()) && !asked.contains('\\') {
        asked
    } else {
        address(filter)
    }
}

fn kind_words(kind: Kind) -> &'static str {
    match kind {
        Kind::Note => "Notes",
        Kind::Todo => "Todos",
    }
}

fn state_words(state: ItemState) -> &'static str {
    match state {
        ItemState::All => "Any",
        ItemState::Open => "Open",
        ItemState::Active => "Active",
        ItemState::Blocked => "Blocked",
        ItemState::Done => "Done",
        ItemState::Cancelled => "Cancelled",
    }
}

fn due_words(due: DueFilter) -> &'static str {
    match due {
        DueFilter::Any => "Any",
        DueFilter::Overdue => "Overdue",
        DueFilter::ThisWeek => "This week",
        DueFilter::Dated => "Has a date",
        DueFilter::Undated => "No date",
    }
}

fn sort_words(sort: ItemSort) -> &'static str {
    match sort {
        ItemSort::Tree => "Tree order",
        ItemSort::Best => "Best match",
        ItemSort::Due => "Due date",
        ItemSort::Updated => "Last change",
        ItemSort::Title => "Title",
    }
}

const PRESETS: [(Preset, &str); 5] = [
    (Preset::All, "All"),
    (Preset::OpenTodos, "Open todos"),
    (Preset::Blocked, "Blocked"),
    (Preset::Overdue, "Overdue"),
    (Preset::Done, "Done"),
];

/// The whole content of the page: the bar, the line above the list and the list.
fn draw(
    index: &Index,
    user: &SignedIn,
    config: &StoreConfig,
    workflows: &[(String, noted_core::Workflow)],
    raw: &str,
    today: jiff::civil::Date,
    limit: usize,
) -> Html {
    let filter = ItemFilter::from_query(raw);
    let named_root = written(raw, "root").filter(|v| !v.is_empty());
    let root_missing = named_root.is_some()
        && filter
            .root
            .as_ref()
            .is_none_or(|root| index.get(root).is_none());
    let named_open = written(raw, "open").filter(|v| !v.is_empty());
    let open_missing = named_open.as_deref().is_some_and(|value| {
        value
            .parse::<ItemId>()
            .ok()
            .is_none_or(|id| index.get(&id).is_none())
    });
    let result = if root_missing {
        noted_core::ItemRows {
            total: index.entries().len(),
            ..Default::default()
        }
    } else {
        index.items(&filter, today, limit)
    };
    let next = return_path(raw, &filter);
    let ctx = Rows {
        index,
        user,
        config,
        next: &next,
        today,
    };
    let flat = filter.sort != ItemSort::Tree
        && !(filter.sort == ItemSort::Best
            && filter.text.as_deref().is_none_or(|t| t.trim().is_empty()));
    let (found, lost): (Vec<&ItemRow>, Vec<&ItemRow>) = result.rows.iter().partition(|r| !r.lost);
    let unreadable = filter.root.is_none() && !narrowed(&filter) && !index.unreadable().is_empty();
    let show = |rows: &[&ItemRow]| {
        if flat {
            flat_list(&ctx, rows)
        } else {
            tree_list(&ctx, rows, narrowed(&filter))
        }
    };
    html! {
        div.items-layout {
            div.items-main {
                (bar(index, user, config, workflows, &filter, named_root.as_deref(), flat))
                div data-live="items" data-items {
                p.items-count role="status" {
                    (result.matches) " of " (result.total) " items"
                    @if result.truncated { " · first " (limit) "; narrow the filter" }
                }
                @if root_missing || open_missing { p.msgbox { "No such item" } }
                @if result.rows.is_empty() && !root_missing {
                    p.msgbox { "No matching items" }
                } @else if !result.rows.is_empty() {
                    div.tree-browser.card.items-list aria-label="Items" {
                        @if !found.is_empty() { (show(&found)) }
                        @if !lost.is_empty() {
                            h2 { "Lost and found" }
                            (show(&lost))
                        }
                    }
                }
                @if unreadable {
                    div.tree-browser.card {
                        h2 { "Unreadable items" }
                        ul { @for bad in index.unreadable() { li title=(bad.path) { (bad.error) } } }
                    }
                }
                }
            }
            aside.items-peek data-peek hidden aria-label="Preview" tabindex="-1" {}
        }
    }
}

/// The filter form, the presets and the chips.
fn bar(
    index: &Index,
    user: &SignedIn,
    config: &StoreConfig,
    workflows: &[(String, noted_core::Workflow)],
    filter: &ItemFilter,
    named_root: Option<&str>,
    flat: bool,
) -> Html {
    let _ = (user, flat);
    let mut names: BTreeSet<String> = index.labels().into_iter().map(|l| l.name).collect();
    names.extend(config.labels.keys().cloned());
    names.extend(filter.labels.iter().cloned());
    let options: Vec<layout::PickOption<'_>> = names
        .iter()
        .map(|name| layout::PickOption {
            value: name,
            label: html! { (name) },
            picked: filter.labels.contains(name),
        })
        .collect();
    let picked = filter.labels.len();
    let without = |change: &dyn Fn(&mut ItemFilter)| {
        let mut other = filter.clone();
        change(&mut other);
        address(&other)
    };
    let mut chips: Vec<Html> = Vec::new();
    let chip = |text: Html, href: String, hidden: Option<(&str, &str)>| {
        html! { span.chip {
            span { (text) }
            " " a href=(href) aria-label="Remove this filter" title="Remove this filter" { "✕" }
            @if let Some((name, value)) = hidden { input type="hidden" name=(name) value=(value); }
        } }
    };
    if let Some(text) = filter.text.as_deref().filter(|t| !t.trim().is_empty()) {
        chips.push(chip(
            html! { "Search: “" (text.trim()) "”" },
            without(&|f| f.text = None),
            None,
        ));
    }
    if let Some(kind) = filter.kind {
        chips.push(chip(
            html! { "Kind: " (kind_words(kind)) },
            without(&|f| f.kind = None),
            None,
        ));
    }
    if filter.state != ItemState::All {
        chips.push(chip(
            html! { "State: " (state_words(filter.state)) },
            without(&|f| f.state = ItemState::All),
            None,
        ));
    }
    for name in &filter.labels {
        chips.push(chip(
            html! { "Label: " (name) },
            without(&|f| f.labels.retain(|l| l != name)),
            None,
        ));
    }
    if let Some(slug) = &filter.workflow {
        let name = workflows
            .iter()
            .find(|(s, _)| s == slug)
            .map_or(slug.as_str(), |(_, w)| w.name.as_str());
        chips.push(chip(
            html! { "Workflow: " (name) },
            without(&|f| f.workflow = None),
            Some(("workflow", slug)),
        ));
    }
    if filter.due != DueFilter::Any {
        chips.push(chip(
            html! { "Due: " (due_words(filter.due)) },
            without(&|f| f.due = DueFilter::Any),
            None,
        ));
    }
    if let Some(root) = &filter.root {
        let title = index
            .get(root)
            .map_or_else(|| root.to_string(), |e| e.title.clone());
        chips.push(chip(
            html! { "In: " (title) },
            without(&|f| f.root = None),
            Some(("root", &root.to_string())),
        ));
    } else if let Some(written) = named_root {
        chips.push(chip(
            html! { "In: " (written) },
            address(filter),
            Some(("root", written)),
        ));
    }
    if filter.sort != ItemSort::Tree {
        chips.push(chip(
            html! { "Sort: " (sort_words(filter.sort)) },
            without(&|f| f.sort = ItemSort::Tree),
            None,
        ));
    }
    let current = filter.to_query();
    html! {
        form.items-filter data-filter data-draft method="get" action="/items" role="search" {
            div.items-controls {
                label.items-q { span { "Search" }
                    input type="search" name="q" value=[filter.text.as_deref()] autocomplete="off" placeholder="Search items";
                }
                label { span { "Kind" } select name="kind" {
                    option value="" selected[filter.kind.is_none()] { "Any" }
                    @for kind in [Kind::Note, Kind::Todo] {
                        option value=(if kind == Kind::Note { "note" } else { "todo" }) selected[filter.kind == Some(kind)] { (kind_words(kind)) }
                    }
                } }
                label { span { "State" } select name="state" {
                    @for state in [ItemState::All, ItemState::Open, ItemState::Active, ItemState::Blocked, ItemState::Done, ItemState::Cancelled] {
                        option value=(state.as_str()) selected[filter.state == state] { (state_words(state)) }
                    }
                } }
                div.items-labels {
                    span { "Label" }
                    (layout::pop(
                        html! { "Labels" @if picked > 0 { " (" (picked) ")" } },
                        layout::picker("label", &options, true, layout::PickKind::Own { was: &[], new_field: None }),
                        false,
                    ))
                }
                label { span { "Due" } select name="due" {
                    @for due in DueFilter::ALL {
                        option value=(due.as_str()) selected[filter.due == due] { (due_words(due)) }
                    }
                } }
                label { span { "Sort" } select name="sort" {
                    @for sort in ItemSort::ALL {
                        option value=(sort.as_str()) selected[filter.sort == sort] { (sort_words(sort)) }
                    }
                } }
                button.btn type="submit" { "Apply" }
            }
            div.items-presets {
                nav.filters aria-label="Presets" {
                    @for (preset, label) in PRESETS {
                        @let target = ItemFilter::preset(preset);
                        (layout::filter_pill(&address(&target), label, target.to_query() == current))
                    }
                }
                @if !chips.is_empty() {
                    div.chips aria-label="Filters set" {
                        @for chip in &chips { (chip) }
                        a.clear-all href="/items" { "Clear all" }
                    }
                }
                span.tree-actions.items-new {
                    a.btn.secondary href="/items/new?kind=note" { "New note" }
                    a.btn.secondary href="/items/new?kind=todo" { "New todo" }
                }
            }
        }
    }
}

/// The tree sort as nested lists with a fold marker on each branch that has rows below it.
/// `found` marks a list of matches: the folds of such a list are remembered apart from the
/// plain tree's, so that a branch closed there never hides a match.
fn tree_list(ctx: &Rows<'_>, rows: &[&ItemRow], found: bool) -> Html {
    let mut out = String::from("<ul>");
    let mut open: Vec<usize> = Vec::new();
    for (at, row) in rows.iter().enumerate() {
        while open.last().is_some_and(|depth| *depth >= row.depth) {
            out.push_str("</ul></details></li>");
            open.pop();
        }
        let class = depth_class(row.depth);
        let content = item_row(ctx, row, false).into_string();
        if rows.get(at + 1).is_some_and(|next| next.depth > row.depth) {
            let key = if found { "found" } else { "tree" };
            out.push_str(&format!(
                "<li class=\"{class}\"><details data-tree-node id=\"{key}-{}\" open><summary>{content}</summary><ul>",
                row.id
            ));
            open.push(row.depth);
        } else {
            out.push_str(&format!("<li class=\"{class}\">{content}</li>"));
        }
    }
    while open.pop().is_some() {
        out.push_str("</ul></details></li>");
    }
    out.push_str("</ul>");
    Html::from_already_escaped(out)
}

/// The flat list of `rows` for another page (`/labels/NAME`): the same rows as `GET /items`
/// draws, whose "Next stage" forms return to `next`.
pub(crate) fn flat_rows(
    index: &Index,
    user: &SignedIn,
    config: &StoreConfig,
    next: &str,
    today: jiff::civil::Date,
    rows: &[&ItemRow],
) -> Html {
    let ctx = Rows {
        index,
        user,
        config,
        next,
        today,
    };
    flat_list(&ctx, rows)
}

/// Any other sort: one list, each row with its parent's title and a "Next stage" form.
fn flat_list(ctx: &Rows<'_>, rows: &[&ItemRow]) -> Html {
    html! { ol.items-flat { @for row in rows { li { (item_row(ctx, row, true)) } } } }
}

fn depth_class(depth: usize) -> String {
    format!("d{}", depth.min(8))
}

fn item_row(ctx: &Rows<'_>, row: &ItemRow, flat: bool) -> Html {
    let Some(entry) = ctx.index.get(&row.id) else {
        return html! {};
    };
    let todo = entry.todo.as_ref();
    let parent = flat
        .then(|| entry.parent.and_then(|id| ctx.index.get(&id)))
        .flatten();
    let path = parent.map(|_| {
        let mut titles: Vec<&str> = ctx
            .index
            .ancestors(&entry.id)
            .iter()
            .filter_map(|id| ctx.index.get(id))
            .map(|e| e.title.as_str())
            .collect();
        titles.push(&entry.title);
        titles.join(" / ")
    });
    let cells = html! {
        span.item-ref {
            (layout::kind_glyph(entry.kind))
            @if let Some(state) = layout::work_state(entry) { (layout::state_badge(state)) }
            @if flat {
                h2 role="none" { a.tree-title href={"/items/" (entry.id)} title=[path.as_deref()] { span { (&entry.title) } } }
            } @else {
                a.tree-title href={"/items/" (entry.id)} title=[path.as_deref()] { span { (&entry.title) } }
            }
        }
        span.tree-meta {
            span.item-progress { (layout::progress(ctx.index.rollup(&entry.id))) }
            span.item-due { (layout::due_date(todo.and_then(|t| t.due), ctx.today)) }
            span.item-labels { (layout::labels(&entry.tags, &ctx.config.labels)) }
            @if flat {
                span.item-parent { @if let Some(parent) = parent { (&parent.title) } }
                span.item-next { (next_stage(ctx, entry)) }
            }
        }
    };
    if flat {
        html! { article.tree-row.item-row.muted[!row.matched] data-item=(entry.id) { (cells) } }
    } else {
        html! { div.tree-row.item-row.muted[!row.matched] data-item=(entry.id) { (cells) } }
    }
}

/// The advance form of v1.1's Todos page: it carries the hash the row was drawn from, and a
/// stale one is refused by the route.
fn next_stage(ctx: &Rows<'_>, entry: &Entry) -> Html {
    let Some(todo) = &entry.todo else {
        return html! {};
    };
    html! {
        @if !todo.waits_for.is_empty() {
            span.page-muted { "waiting for " (todo.waits_for.join(", ")) }
        } @else if todo.state == TodoState::Open && let Some(stage) = &todo.current_stage {
            form data-advance-form method="post" action={"/items/" (entry.id) "/advance"} {
                (layout::version_fields(ctx.user, entry.hash))
                input type="hidden" name="next" value=(ctx.next);
                button.small.secondary title=(stage) { "✓ " (stage) }
            }
        }
    }
}

fn fragment(status: StatusCode, body: Html) -> Response {
    (status, [(header::CACHE_CONTROL, "no-store")], body).into_response()
}

/// `GET /items/{id}/peek`: the preview pane's fragment. A fragment needs a session (401, not
/// the login redirect of a page) and a same-origin request (403).
pub async fn peek(
    State(state): State<AppState>,
    user: Result<SignedIn, Response>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Response, PageError> {
    if let Err(rejection) = user {
        let denied = if rejection.status() == StatusCode::SEE_OTHER {
            StatusCode::UNAUTHORIZED.into_response()
        } else {
            rejection
        };
        return Ok(denied);
    }
    if !crate::guard::request_same_site(&state, &headers) {
        return Ok(StatusCode::FORBIDDEN.into_response());
    }
    let Ok(id) = id.parse::<ItemId>() else {
        return Ok(missing());
    };
    state
        .blocking(move |store, index| {
            let item = match ops::load_item(store, &id) {
                Ok((item, _)) => item,
                Err(ops::OpError::NotFound(_)) => return Ok(missing()),
                Err(error) => return Err(PageError::from(error)),
            };
            let config = store.config()?;
            Ok(fragment(
                StatusCode::OK,
                preview(index, &item, &config.labels),
            ))
        })
        .await
}

fn missing() -> Response {
    fragment(StatusCode::NOT_FOUND, html! { p.msgbox { "No such item" } })
}

/// The fragment: the item's values, its body, its stages and the link to its page.
fn preview(index: &Index, item: &noted_core::Item, defs: &BTreeMap<String, LabelDef>) -> Html {
    let entry = index.get(&item.id);
    let ctx = RenderCtx {
        budget: &std::cell::RefCell::new(crate::render::page_budget()),
        index,
        resources: &item.resources,
    };
    let body = render_markdown(&item.body.replace('\0', "\u{fffd}"), &ctx);
    let today = layout::today();
    html! {
        article.peek {
            header {
                h2 { (layout::kind_glyph(item.kind)) " " (&item.title) }
                div.peek-values {
                    @if let Some(state) = entry.and_then(layout::work_state) { (layout::state_badge(state)) }
                    (layout::due_date(item.todo.as_ref().and_then(|t| t.due), today))
                    (layout::progress(index.rollup(&item.id)))
                }
                (layout::labels(&item.tags, defs))
            }
            section.markdown aria-label="Description" {
                @if body.trim().is_empty() { p { "No description yet" } }
                (Html::from_already_escaped(body))
            }
            @if let Some(todo) = &item.todo && !todo.stages.is_empty() {
                section {
                    h3 { "Stages" }
                    ol.peek-stages { @for stage in &todo.stages {
                        li { (layout::stage_badge(stage.status)) " " (&stage.name) }
                    } }
                }
            }
            p { a.btn href={"/items/" (item.id)} { "Open" } }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use noted_core::{Store, ops};

    fn page(limit: usize) -> String {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::init(dir.path(), "fixture").unwrap();
        for n in 0..5 {
            let index = Index::build(&store).unwrap();
            ops::create_item(
                &store,
                &index,
                ops::NewItem {
                    title: format!("Item {n}"),
                    ..Default::default()
                },
                "fixture",
            )
            .unwrap();
        }
        let index = Index::build(&store).unwrap();
        let user = SignedIn {
            actor: "fixture".into(),
            csrf: "fake-token".into(),
        };
        let config = store.config().unwrap();
        let today = jiff::civil::date(2026, 12, 19);
        draw(&index, &user, &config, &[], "", today, limit).into_string()
    }

    #[test]
    fn the_count_line_says_how_many_rows_are_kept_only_when_they_are_cut() {
        let cut = page(2);
        assert!(cut.contains("5 of 5 items"), "{cut}");
        assert!(cut.contains("first 2; narrow the filter"));
        assert_eq!(cut.matches("data-item=").count(), 2);

        for limit in [5, limits::MAX_ITEM_ROWS] {
            let whole = page(limit);
            assert!(whole.contains("5 of 5 items"));
            assert!(!whole.contains("narrow the filter"), "limit {limit}");
            assert_eq!(whole.matches("data-item=").count(), 5);
        }
    }
}
