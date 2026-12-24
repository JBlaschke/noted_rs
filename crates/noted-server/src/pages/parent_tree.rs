//! The parent tree and the wider view `GET /items/{id}/move` (§10.2 "Parent tree", M11, D46).
//!
//! `parent_tree` is one pure function of an [`Index`]: nested lists of radios in tree order, drawn
//! in the item page's Move pop-over, the Parent field of the editor and of the new-item page, and
//! in the wider view. Everything a reader needs is in the markup; `js/parents.js` only adds a
//! gesture (Find, the live "Chosen" line, the scroll to the chosen row, Cancel's restore).

use crate::app::AppState;
use crate::auth::SignedIn;
use crate::pages::item::{id as item_id, load, page};
use crate::pages::layout::{self, PageError};
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::Response;
use maud::{Html, html};
use noted_core::{Entry, Index, ItemId, Kind, limits};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};

/// Characters of a title that are drawn; the rest is cut with "…" and the whole title is the
/// row's `title` attribute (the stylesheet cuts a row again at two lines).
const TITLE_CUT: usize = 160;
/// Characters of an ancestor in a path line; the last segment is never cut.
const SEGMENT_CUT: usize = 28;
/// Segments of a path line: the last ones, with "…" in front when the rest is left out.
const PATH_SEGMENTS: usize = 4;
/// Characters of the parent's title in the line "in PARENT".
const PARENT_CUT: usize = 48;
/// The depth from which a row says where it is: the indent has stopped after six levels.
const DEEP: usize = 7;
/// The deepest level that is indented further.
const INDENT_LEVELS: usize = 6;
/// The levels that open a list of their own. A row at this depth or deeper is a row of the list of
/// the deepest level, in outline order, with its "in PARENT" line: a browser does not nest
/// elements without limit (Chromium flattens the markup at 512 levels of elements, about 165
/// levels of this tree), and a flattened label cannot be ticked.
const NEST: usize = 32;

/// Where the tree is drawn: it decides the sentences and which controls the caller adds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// The Move pop-over of the item page (it has the link "Wider view").
    Item,
    /// The Parent field of the editor page (a page that may hold unsaved text).
    Editor,
    /// The Parent field of the new-item page (no item to leave out, no "now").
    New,
    /// The wider view: a page of its own whose Find field is a `GET` form.
    Wide,
}

/// What `parent_tree` draws.
#[derive(Debug, Clone, Copy)]
pub struct ParentTree<'a> {
    /// The index the rows come from.
    pub index: &'a Index,
    /// The name of the radios (`parent`).
    pub name: &'a str,
    /// The value that is ticked: an item id, or `""` for the top level.
    pub chosen: &'a str,
    /// The item that is moved: drawn dimmed, without its subtree and without a radio.
    pub exclude: Option<ItemId>,
    /// The title search of the wider view; empty draws the whole tree.
    pub query: &'a str,
    /// Where the tree is drawn.
    pub place: Place,
}

/// The id of the empty `GET` form that the wider view's Find field belongs to.
pub const FIND_FORM: &str = "parent-find";

/// What the chosen value is, in the index.
enum Pick<'a> {
    Top,
    Item(&'a Entry),
    /// An id that no item has (the parent is gone).
    Gone(String),
    /// Nothing that can be ticked: the item itself, a row of its subtree, or no id at all.
    Nothing,
}

/// Where the item is now.
enum Now<'a> {
    /// No item is moved (the new-item page), or it is gone.
    Unknown,
    Top,
    Item(&'a Entry),
    Gone(ItemId),
}

fn pick<'a>(tree: &ParentTree<'a>) -> Pick<'a> {
    let index = tree.index;
    match tree.chosen {
        "" => Pick::Top,
        raw => match raw.parse::<ItemId>() {
            Err(_) => Pick::Nothing,
            Ok(id) => match index.get(&id) {
                None => Pick::Gone(raw.to_owned()),
                Some(_) if tree.exclude.is_some_and(|x| in_subtree(index, &x, &id)) => {
                    Pick::Nothing
                }
                Some(entry) => Pick::Item(entry),
            },
        },
    }
}

fn now<'a>(tree: &ParentTree<'a>) -> Now<'a> {
    let index = tree.index;
    match tree.exclude.and_then(|id| index.get(&id)) {
        None => Now::Unknown,
        Some(entry) => match entry.parent {
            None => Now::Top,
            Some(parent) => index.get(&parent).map_or(Now::Gone(parent), Now::Item),
        },
    }
}

fn cut(text: &str, at: usize) -> String {
    if text.chars().nth(at).is_none() {
        return text.to_owned();
    }
    let mut cut: String = text.chars().take(at).collect();
    cut.push('…');
    cut
}

fn shown_title(entry: &Entry) -> &str {
    if entry.title.is_empty() {
        "(untitled)"
    } else {
        &entry.title
    }
}

/// The path of an item as text: no more than the last four segments ("…" first when ancestors are
/// left out), the last one whole and each ancestor cut at `segment` characters (`None`: whole).
fn path_with(index: &Index, entry: &Entry, segment: Option<usize>) -> String {
    let ancestors = index.ancestors(&entry.id);
    let left_out = ancestors.len().saturating_sub(PATH_SEGMENTS - 1);
    let mut parts: Vec<String> = Vec::new();
    if left_out > 0 {
        parts.push("…".to_owned());
    }
    parts.extend(
        ancestors
            .iter()
            .skip(left_out)
            .filter_map(|id| index.get(id))
            .map(|ancestor| match segment {
                Some(at) => cut(shown_title(ancestor), at),
                None => shown_title(ancestor).to_owned(),
            }),
    );
    parts.push(shown_title(entry).to_owned());
    parts.join(" › ")
}

/// The path of an item as the line shows it: each ancestor cut at 28 characters.
fn path_text(index: &Index, entry: &Entry) -> String {
    path_with(index, entry, Some(SEGMENT_CUT))
}

/// The same path with every title whole: the `title` attribute of a line that the stylesheet cuts.
fn path_title(index: &Index, entry: &Entry) -> String {
    path_with(index, entry, None)
}

fn gone_text(raw: &str) -> String {
    format!("Unavailable parent ({raw})")
}

fn in_subtree(index: &Index, root: &ItemId, id: &ItemId) -> bool {
    id == root || index.ancestors(id).contains(root)
}

/// The number of items below every item, in one pass over the tree order (a lost item adds
/// nothing to the parent it names, which is gone or in its own cycle).
fn descendants(index: &Index, order: &[ItemId]) -> HashMap<ItemId, usize> {
    let mut below: HashMap<ItemId, usize> = HashMap::new();
    for id in order.iter().rev() {
        let own = below.get(id).copied().unwrap_or(0);
        if index.lost().binary_search(id).is_err()
            && let Some(parent) = index.get(id).and_then(|entry| entry.parent)
        {
            *below.entry(parent).or_default() += own + 1;
        }
    }
    below
}

/// One row that may be drawn, in tree order.
struct Cand<'a> {
    entry: &'a Entry,
    depth: usize,
    lost: bool,
    this: bool,
}

/// Every row that may be chosen, plus the item itself, in tree order (roots, then lost items);
/// the subtree of `exclude` is left out. The second value counts the items below each item.
fn candidates<'a>(tree: &ParentTree<'a>) -> (Vec<Cand<'a>>, HashMap<ItemId, usize>) {
    let index = tree.index;
    let mut order = Vec::new();
    let mut cands = Vec::new();
    let mut stack: Vec<(ItemId, usize, bool, bool)> = index
        .lost()
        .iter()
        .map(|id| (*id, 0, true, false))
        .rev()
        .chain(index.roots().iter().map(|id| (*id, 0, false, false)).rev())
        .collect();
    while let Some((id, depth, lost, inside)) = stack.pop() {
        order.push(id);
        let Some(entry) = index.get(&id) else {
            continue;
        };
        let this = tree.exclude == Some(id);
        if !inside {
            cands.push(Cand {
                entry,
                depth,
                lost,
                this,
            });
        }
        stack.extend(
            index
                .children(&id)
                .iter()
                .rev()
                .map(|child| (*child, depth + 1, lost, inside || this)),
        );
    }
    let below = descendants(index, &order);
    (cands, below)
}

/// Which rows are drawn.
struct Selection {
    keep: Vec<bool>,
    clipped: bool,
    /// The rows with a title that matches (all rows without a query).
    matched: usize,
}

/// At most `MAX_ITEM_ROWS` rows: the paths of `forced` first, then tree order; with a query, the
/// matching rows with their ancestors (and the paths of `forced`, so that a ticked radio is
/// always there). A path longer than the bound keeps `chosen` and the rows nearest to it.
fn select(
    cands: &[Cand<'_>],
    forced: &[ItemId],
    chosen: Option<ItemId>,
    needle: &str,
) -> Selection {
    let max = limits::MAX_ITEM_ROWS;
    let at: HashMap<ItemId, usize> = cands
        .iter()
        .enumerate()
        .map(|(at, cand)| (cand.entry.id, at))
        .collect();
    let parent_of = |i: usize| -> Option<usize> {
        let cand = &cands[i];
        if cand.depth == 0 {
            return None;
        }
        cand.entry
            .parent
            .and_then(|parent| at.get(&parent).copied())
    };
    let mut forced_at: Vec<usize> = Vec::new();
    for id in forced {
        if let Some(&i) = at.get(id)
            && !forced_at.contains(&i)
        {
            forced_at.push(i);
        }
    }
    let chosen_at = chosen.and_then(|id| at.get(&id).copied());
    let mut over = forced_at.len().saturating_sub(max);
    forced_at.retain(|i| {
        let drop = over > 0 && Some(*i) != chosen_at;
        over -= usize::from(drop);
        !drop
    });
    let mut keep = vec![false; cands.len()];
    let mut clipped = false;
    if needle.is_empty() {
        let reserved: HashSet<usize> = forced_at.iter().copied().collect();
        let mut free = max - reserved.len();
        for i in 0..cands.len() {
            let forced = reserved.contains(&i);
            let eligible = forced || parent_of(i).is_none_or(|p| keep[p]);
            if eligible && (forced || free > 0) {
                free -= usize::from(!forced);
                keep[i] = true;
            } else {
                clipped = true;
            }
        }
        let matched = cands.iter().filter(|cand| !cand.this).count();
        return Selection {
            keep,
            clipped,
            matched,
        };
    }
    let mut kept = 0usize;
    // `own`: a row of `forced` is kept by itself when its path no longer fits.
    let mut take = |i: usize, keep: &mut [bool], own: bool| -> bool {
        let mut chain = Vec::new();
        let mut next = Some(i);
        while let Some(c) = next {
            if keep[c] {
                break;
            }
            chain.push(c);
            next = parent_of(c);
        }
        if kept + chain.len() > max {
            if own && kept < max && !keep[i] {
                keep[i] = true;
                kept += 1;
                return true;
            }
            return false;
        }
        kept += chain.len();
        for c in chain {
            keep[c] = true;
        }
        true
    };
    for &i in &forced_at {
        take(i, &mut keep, true);
    }
    let mut matched = 0;
    let mut full = false;
    for (i, cand) in cands.iter().enumerate() {
        if cand.this || !cand.entry.title.to_lowercase().contains(needle) {
            continue;
        }
        matched += 1;
        if !full && !keep[i] && !take(i, &mut keep, false) {
            full = true;
            clipped = true;
        }
    }
    Selection {
        keep,
        clipped,
        matched,
    }
}

struct Model<'a> {
    tree: &'a ParentTree<'a>,
    pick: Pick<'a>,
    now: Now<'a>,
    cands: Vec<Cand<'a>>,
    below: HashMap<ItemId, usize>,
    /// Indices into `cands` of the rows that are drawn, in order.
    kept: Vec<usize>,
    clipped: bool,
    /// The rows that can be chosen, in the whole index.
    choosable: usize,
    matched: usize,
    /// The branches that are drawn open.
    unfolded: HashSet<ItemId>,
    needle: String,
}

impl<'a> Model<'a> {
    fn new(tree: &'a ParentTree<'a>) -> Self {
        let index = tree.index;
        let pick = pick(tree);
        let now = now(tree);
        let (cands, below) = candidates(tree);
        let needle = tree.query.trim().to_lowercase();
        let mut forced = Vec::new();
        let mut path = |entry: &Entry| {
            forced.extend(index.ancestors(&entry.id));
            forced.push(entry.id);
        };
        if let Now::Item(entry) = &now
            && needle.is_empty()
        {
            path(entry);
        }
        if let Pick::Item(entry) = &pick {
            path(entry);
        }
        let chosen = match &pick {
            Pick::Item(entry) => Some(entry.id),
            _ => None,
        };
        let selection = select(&cands, &forced, chosen, &needle);
        let kept: Vec<usize> = (0..cands.len()).filter(|i| selection.keep[*i]).collect();
        let unfolded = if needle.is_empty() {
            match &pick {
                Pick::Item(entry) => index.ancestors(&entry.id).into_iter().collect(),
                _ => HashSet::new(),
            }
        } else {
            kept.iter().map(|i| cands[*i].entry.id).collect()
        };
        let choosable = cands.iter().filter(|cand| !cand.this).count();
        Self {
            tree,
            pick,
            now,
            cands,
            below,
            kept,
            clipped: selection.clipped,
            choosable,
            matched: selection.matched,
            unfolded,
            needle,
        }
    }

    fn nothing_to_choose(&self) -> bool {
        self.choosable == 0 && matches!(self.now, Now::Top)
    }

    /// Whether the chosen parent is the one the item has: the panel then shows "Now under" only.
    fn chosen_is_now(&self) -> bool {
        match (&self.pick, &self.now) {
            (Pick::Top, Now::Top) => true,
            (Pick::Item(chosen), Now::Item(now)) => chosen.id == now.id,
            (Pick::Gone(raw), Now::Gone(id)) => *raw == id.to_string(),
            _ => false,
        }
    }

    /// The chosen parent as the "Chosen" line shows it and as its `title` attribute gives it.
    fn chosen_path(&self) -> (String, String) {
        match &self.pick {
            Pick::Item(entry) => (
                path_text(self.tree.index, entry),
                path_title(self.tree.index, entry),
            ),
            other => {
                let text = match other {
                    Pick::Top => "Top level".to_owned(),
                    Pick::Gone(raw) => gone_text(raw),
                    _ => "Nothing chosen".to_owned(),
                };
                (text.clone(), text)
            }
        }
    }

    /// The parent the item has, as the "Now under" line shows it and as its `title` gives it.
    fn now_path(&self) -> Option<(String, String)> {
        let text = |text: String| Some((text.clone(), text));
        match &self.now {
            Now::Unknown => None,
            Now::Top => text("Top level".to_owned()),
            Now::Item(entry) => Some((
                path_text(self.tree.index, entry),
                path_title(self.tree.index, entry),
            )),
            Now::Gone(id) => text(gone_text(&id.to_string())),
        }
    }
}

/// The mark of a todo. It has no `title`: `parents.js` reads the title of a row from the one
/// `title` attribute of its label.
fn todo_mark(entry: &Entry) -> Html {
    html! { @if entry.kind == Kind::Todo { span.kind role="img" aria-label="Todo" { "☑" } } }
}

fn radio(tree: &ParentTree<'_>, value: &str, ticked: bool) -> Html {
    html! { input type="radio" name=(tree.name) value=(value) checked[ticked]; }
}

fn item_label(
    model: &Model<'_>,
    cand: &Cand<'_>,
    ticked: bool,
    now: bool,
    parent: Option<&Entry>,
) -> Html {
    let entry = cand.entry;
    let title = shown_title(entry);
    let deep_parent = parent.filter(|_| cand.depth >= DEEP);
    html! {
        label.ptree-row {
            (radio(model.tree, &entry.id.to_string(), ticked))
            span.ptree-text {
                span.ptree-line {
                    span.ptree-name {
                        (todo_mark(entry))
                        span.ptree-title title=(title) { (cut(title, TITLE_CUT)) }
                    }
                    @if now { span.ptree-now { "now" } }
                }
                @if let Some(parent) = deep_parent {
                    span.ptree-in { "in " (cut(shown_title(parent), PARENT_CUT)) }
                }
            }
        }
    }
}

fn this_row(model: &Model<'_>, cand: &Cand<'_>) -> Html {
    let below = model.below.get(&cand.entry.id).copied().unwrap_or(0);
    let title = shown_title(cand.entry);
    html! {
        span.ptree-row.ptree-this {
            span.ptree-text {
                span.ptree-line {
                    span.ptree-name {
                        (todo_mark(cand.entry))
                        span.ptree-title title=(title) { (cut(title, TITLE_CUT)) }
                    }
                    span.ptree-note { "this item" }
                }
                @if below > 0 { span.ptree-in { "and " (below) " below it" } }
            }
        }
    }
}

fn depth_class(depth: usize) -> String {
    format!("d{}", depth.min(INDENT_LEVELS))
}

/// The opening tag of a row. `parent` names the row above it in the tree, which `parents.js`
/// follows to read a path: the elements around a row are not its ancestors in the tree once the
/// rows of the deepest list stop nesting (`NEST`).
fn row_open(class: &str, id: &ItemId, parent: Option<ItemId>) -> String {
    match parent {
        Some(parent) => {
            format!("<li class=\"{class}\" data-tree-item=\"{id}\" data-tree-parent=\"{parent}\">")
        }
        None => format!("<li class=\"{class}\" data-tree-item=\"{id}\">"),
    }
}

fn rows(model: &Model<'_>) -> Html {
    let tree = model.tree;
    let index = tree.index;
    let querying = !model.needle.is_empty();
    let mut out = String::from("<ul>");
    out.push_str(
        &html! {
            li.d0 data-tree-item="" {
                label.ptree-row {
                    (radio(tree, "", matches!(model.pick, Pick::Top)))
                    span.ptree-text { span.ptree-line {
                        span.ptree-title { "Top level" }
                        @if matches!(model.now, Now::Top) { span.ptree-now { "now" } }
                    } }
                }
            }
        }
        .into_string(),
    );
    let gone = match (&model.pick, &model.now) {
        (Pick::Gone(raw), _) => Some((raw.clone(), true)),
        (_, Now::Gone(id)) => Some((id.to_string(), false)),
        _ => None,
    };
    if let Some((raw, ticked)) = gone {
        let text = gone_text(&raw);
        out.push_str(
            &html! {
                li.d0.ptree-gone data-tree-item=(raw) {
                    label.ptree-row {
                        (radio(tree, &raw, ticked))
                        span.ptree-text { span.ptree-line {
                            span.ptree-title title=(text) { (text) }
                        } }
                    }
                }
            }
            .into_string(),
        );
    }
    let mut open: Vec<usize> = Vec::new();
    let mut in_lost = false;
    for (n, &i) in model.kept.iter().enumerate() {
        let cand = &model.cands[i];
        while open.last().is_some_and(|depth| *depth >= cand.depth) {
            out.push_str("</ul></details></li>");
            open.pop();
        }
        if cand.lost && !in_lost {
            while open.pop().is_some() {
                out.push_str("</ul></details></li>");
            }
            out.push_str(
                "<li class=\"ptree-lost\"><p class=\"ptree-heading\">Lost and found</p><ul>",
            );
            in_lost = true;
        }
        let class = depth_class(cand.depth);
        let id = cand.entry.id;
        let above = cand.entry.parent.filter(|_| cand.depth > 0);
        let opening = row_open(&class, &id, above);
        if cand.this {
            let row = this_row(model, cand);
            out.push_str(&format!("{opening}{}</li>", row.into_string()));
            continue;
        }
        let ticked = matches!(&model.pick, Pick::Item(entry) if entry.id == id);
        let now = matches!(&model.now, Now::Item(entry) if entry.id == id);
        let parent = cand.entry.parent.and_then(|p| index.get(&p));
        let label = item_label(model, cand, ticked, now, parent).into_string();
        let branch = cand.depth < NEST
            && model
                .kept
                .get(n + 1)
                .is_some_and(|next| model.cands[*next].depth > cand.depth);
        if branch {
            let count = model.below.get(&id).copied().unwrap_or(0);
            let fold = if model.unfolded.contains(&id) || querying {
                " open"
            } else {
                ""
            };
            let count = html! {
                span.ptree-below { (count) " below" }
            }
            .into_string();
            out.push_str(&format!(
                "{opening}<details{fold}><summary>{label}{count}</summary><ul>"
            ));
            open.push(cand.depth);
        } else {
            out.push_str(&format!("{opening}{label}</li>"));
        }
    }
    while open.pop().is_some() {
        out.push_str("</ul></details></li>");
    }
    if in_lost {
        out.push_str("</ul></li>");
    }
    out.push_str("</ul>");
    Html::from_already_escaped(out)
}

/// The sentence for rows that the bound left out, in the words of the page.
fn omitted(model: &Model<'_>) -> Option<Html> {
    if !model.clipped {
        return None;
    }
    let shown = model.kept.len();
    let total = model.tree.index.entries().len();
    let text = if model.needle.is_empty() {
        match model.tree.place {
            Place::Item => {
                format!("Showing {shown} of {total} items. Find the rest in the wider view.")
            }
            Place::Editor => format!(
                "Showing {shown} of {total} items. Use the item page to move it under an item that is not listed."
            ),
            Place::New => format!(
                "Showing {shown} of {total} items. Create it, then use Move on its page to put it under an item that is not listed."
            ),
            Place::Wide => {
                format!("Showing {shown} of {total} items. Search by title above to find the rest.")
            }
        }
    } else {
        let found = model.matched;
        format!("Showing {shown} rows for {found} matches. Type more of the title to narrow them.")
    };
    Some(html! { p.ptree-more role="status" { (text) } })
}

/// Whether a Move can post a choice: a radio is ticked and there is something to choose.
pub(super) fn can_move(tree: &ParentTree<'_>) -> bool {
    let model = Model::new(tree);
    !matches!(model.pick, Pick::Nothing) && !model.nothing_to_choose()
}

/// The parent that is chosen, as the value line of a field: its own title (the stylesheet keeps
/// it to two lines), the path as its `title` attribute. `parents.js` keeps it up to date.
pub(super) fn chosen_value(tree: &ParentTree<'_>) -> Html {
    let model = Model::new(tree);
    let (_, hover) = model.chosen_path();
    let own = match &model.pick {
        Pick::Item(entry) => shown_title(entry).to_owned(),
        _ => hover.clone(),
    };
    html! { span.ptree-value data-tree-chosen="title" title=(hover) { (own) } }
}

/// A line "KEY PATH" of the panel. The path is one line that the stylesheet cuts at its front,
/// so that the end of the path stays in view; the whole path is the `title`. `chosen` is the line
/// that `parents.js` rewrites (`hidden`: the item is under that parent now).
fn state_line(key: &str, text: &str, title: &str, chosen: Option<bool>) -> Html {
    html! {
        p.ptree-state hidden[chosen == Some(true)] {
            span.ptree-key { (key) } " "
            span.ptree-path { bdi data-tree-chosen[chosen.is_some()] title=(title) { (text) } }
        }
    }
}

/// The tree with its Find field, its two lines "Now under" and "Chosen", the count and the
/// sentences of the states, to be put inside the caller's form (the radios are its fields).
pub fn parent_tree(tree: &ParentTree<'_>) -> Html {
    draw(tree, None)
}

/// The wider view's tree: the panel beside the list also holds `subject` (above the Find field)
/// and `buttons` (below the lines), so that one box stays in view while the list scrolls.
pub(super) fn wide_tree(tree: &ParentTree<'_>, subject: Html, buttons: Html) -> Html {
    draw(tree, Some((subject, buttons)))
}

fn draw(tree: &ParentTree<'_>, panel: Option<(Html, Html)>) -> Html {
    let model = Model::new(tree);
    let wide = tree.place == Place::Wide;
    let (chosen, chosen_title) = model.chosen_path();
    let now = (tree.place != Place::New)
        .then(|| model.now_path())
        .flatten();
    let count = format!("{} of {}", model.matched, model.choosable);
    let head = html! {
        div.ptree-find {
            @if wide {
                input.ptree-q type="search" name="q" form=(FIND_FORM) data-tree-search
                    value=(tree.query) autocomplete="off" aria-label="Find a parent" placeholder="Find a parent…";
                button.secondary form=(FIND_FORM) { "Find" }
            } @else {
                input.ptree-q type="search" data-tree-search hidden autocomplete="off"
                    aria-label="Find a parent" placeholder="Find a parent…";
            }
            p.ptree-count data-tree-count aria-live="polite" hidden[!wide] { (count) }
        }
        @if let Some((text, title)) = &now { (state_line("Now under", text, title, None)) }
        (state_line("Chosen", &chosen, &chosen_title, Some(now.is_some() && model.chosen_is_now())))
    };
    let list = html! {
        div.ptree-body {
            div.ptree-list data-tree=(tree.name) { (rows(&model)) }
            @if model.choosable == 0 && tree.exclude.is_some() {
                p.ptree-empty role="status" { "There is no other item to move this under" }
            } @else if !model.needle.is_empty() && model.matched == 0 {
                p.ptree-empty role="status" { "No item has that in its title" }
            }
            @if let Some(more) = omitted(&model) { (more) }
        }
    };
    html! {
        div.ptree.ptree-wide[wide] {
            @if let Some((subject, buttons)) = panel {
                div.ptree-panel { (subject) (head) (buttons) }
            } @else {
                (head)
            }
            (list)
        }
    }
}

/// The query of `GET /items/{id}/move`.
#[derive(Debug, Default, Deserialize)]
pub struct MoveQuery {
    /// A text that the titles must contain; empty draws the whole tree.
    #[serde(default)]
    pub q: String,
}

/// `GET /items/{id}/move`: the wider view of the parent tree (D46).
pub async fn move_page(
    State(state): State<AppState>,
    user: SignedIn,
    Path(raw): Path<String>,
    Query(query): Query<MoveQuery>,
) -> Result<Response, PageError> {
    let id = item_id(&raw)?;
    let dashboard = state.dashboard();
    state
        .blocking(move |store, index| {
            let (item, hash) = load(store, id)?;
            let current = item.parent.map(|p| p.to_string()).unwrap_or_default();
            let tree = ParentTree {
                index,
                name: "parent",
                chosen: &current,
                exclude: Some(id),
                query: &query.q,
                place: Place::Wide,
            };
            let title = if item.title.is_empty() {
                "(untitled)"
            } else {
                &item.title
            };
            let subject =
                html! { p.ptree-subject { "Moving " a href={"/items/" (id)} { (title) } } };
            let buttons = layout::button_row(vec![
                html! { button name="action" value="to" disabled[!can_move(&tree)] { "Move" } },
                html! { a.btn.secondary href={"/items/" (id)} { "Back to item" } },
            ]);
            let content = html! {
                form id=(FIND_FORM) method="get" action={"/items/" (id) "/move"} {}
                form.ptree-form method="post" action={"/items/" (id) "/move"} {
                    (layout::version_fields(&user, hash))
                    (wide_tree(&tree, subject, buttons))
                }
            };
            Ok(page(
                false,
                layout::Tab::Items,
                "Move item",
                &user,
                dashboard,
                StatusCode::OK,
                content,
            ))
        })
        .await
}
