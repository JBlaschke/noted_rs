//! The workflow pages: list, show and edit stage templates (D8, D42).

use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Redirect, Response};
use maud::{Html, html};
use noted_core::graph::{self, Node};
use noted_core::limits::{GRAPH_MAX_NODES, MAX_STAGE_NEEDS};
use noted_core::{DocPath, Expect, Hash, Index, Stage, StageDef, Workflow, ops};
use serde::{Deserialize, Deserializer};
use std::collections::{HashMap, HashSet};

use super::dag::{self, DagNode};
use crate::app::AppState;
use crate::auth::{CsrfForm, SignedIn};
use crate::pages::layout::{self, Layout, PageError, Tab};

/// The form of `POST /workflows/{slug}`: one `stage_name`, `stage_key`, `stage_id` and
/// `stage_description` per row, and one `need` per prerequisite; rows with an empty name are
/// ignored.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct WorkflowForm {
    /// The hash of the workflow file the form was made from; empty for a new workflow.
    #[serde(default)]
    pub hash: Option<String>,
    /// The name shown to users.
    #[serde(default)]
    pub name: String,
    /// The description, or empty.
    #[serde(default)]
    pub description: String,
    /// The stage names, in order.
    #[serde(default)]
    pub stage_name: Vec<String>,
    /// Stable ids parallel to the stage names.
    #[serde(default)]
    pub stage_id: Vec<String>,
    /// The stage descriptions, parallel to `stage_name`.
    #[serde(default)]
    pub stage_description: Vec<String>,
    /// Whether the workflow and stage descriptions use the form's NUL and backslash escapes.
    #[serde(default)]
    pub escaped_text: bool,
    /// Whether the form carries the needs of every row; without it the needs stay (v1.3).
    #[serde(default, deserialize_with = "flag")]
    pub needs_present: bool,
    /// The key of each row, parallel to `stage_name`: the stage id, or a key the page made
    /// (`row-N`, `new-N`, `new` for the blank row), unique in the form (v1.3).
    #[serde(default)]
    pub stage_key: Vec<String>,
    /// The needs of the form, each `KEY:KEY2`: the row `KEY` needs the row `KEY2` (v1.3).
    #[serde(default)]
    pub need: Vec<String>,
}

// The contract writes `needs_present=1`; serde_html_form reads a bool only from `true` and `on`.
fn flag<'de, D: Deserializer<'de>>(deserializer: D) -> Result<bool, D::Error> {
    let text = String::deserialize(deserializer)?;
    Ok(matches!(text.as_str(), "1" | "true" | "on"))
}

/// The key of the blank row after the last card.
const ADD_KEY: &str = "new";

/// Which of the form's parallel fields reach a row: a form that was refused is drawn as it
/// came, missing controls included, so a retry never turns a missing id into a new row.
#[derive(Clone, Copy)]
struct Has {
    id: bool,
    key: bool,
    name: bool,
    description: bool,
}

/// One row of the draft: what the form holds for a stage, saved or not. The row with the key
/// `new` is the blank row after the last card.
struct Row {
    key: String,
    id: String,
    name: String,
    description: String,
    needs: Vec<String>,
    has: Has,
}

impl Row {
    fn blank() -> Self {
        Self {
            key: ADD_KEY.to_owned(),
            id: String::new(),
            name: String::new(),
            description: String::new(),
            needs: Vec::new(),
            has: Has {
                id: true,
                key: true,
                name: true,
                description: true,
            },
        }
    }

    fn named(&self) -> bool {
        !self.name.trim().is_empty()
    }
}

/// The rows of a form as the page draws them, and the blank row that follows them.
/// `add_posted` tells whether the form carried that row itself.
struct Draft {
    rows: Vec<Row>,
    add: Row,
    add_posted: bool,
}

/// The stored stage that the key `row-N` stands for: stage N of the workflow as the page showed
/// it (the page gives that key to a stage that has no id). Only the exact spelling that the
/// page writes names a stage.
fn stored_row<'a>(old: &'a [StageDef], key: &str) -> Option<&'a StageDef> {
    let n: usize = key.strip_prefix("row-")?.parse().ok()?;
    if key != format!("row-{n}") {
        return None;
    }
    old.get(n)
}

fn unique(wanted: String, used: &HashSet<String>) -> String {
    let mut key = wanted.clone();
    let mut n = 2;
    while used.contains(&key) {
        key = format!("{wanted}-{n}");
        n += 1;
    }
    key
}

/// A line of Markdown as the words it shows: no heading, quote or list mark, no emphasis or code
/// marks, a link as its text, an escaped mark as itself. Only what a one-line summary needs.
fn plain_line(line: &str) -> String {
    let mut rest = line.trim_start();
    rest = rest.trim_start_matches('#').trim_start();
    while let Some(quoted) = rest.strip_prefix('>') {
        rest = quoted.trim_start();
    }
    let digits = rest.chars().take_while(char::is_ascii_digit).count();
    let numbered = rest[digits..]
        .strip_prefix(['.', ')'])
        .filter(|after| digits > 0 && after.starts_with(' '));
    let bulleted = rest
        .strip_prefix(['-', '*', '+'])
        .filter(|after| after.starts_with(' '));
    if let Some(after) = numbered.or(bulleted) {
        rest = after.trim_start();
    }
    let chars: Vec<char> = rest.chars().collect();
    let word = |c: Option<&char>| c.is_some_and(|c| c.is_alphanumeric());
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match c {
            '\\' if i + 1 < chars.len() && chars[i + 1].is_ascii_punctuation() => {
                out.push(chars[i + 1]);
                i += 1;
            }
            '*' | '`' | '[' => {}
            '!' if chars.get(i + 1) == Some(&'[') => {}
            '_' if !(i > 0 && word(chars.get(i - 1)) && word(chars.get(i + 1))) => {}
            ']' if chars.get(i + 1) == Some(&'(') => {
                match chars[i + 2..].iter().position(|&c| c == ')') {
                    Some(end) => i += end + 2,
                    None => out.push(c),
                }
            }
            ']' => {}
            _ => out.push(c),
        }
        i += 1;
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The first line of a description that shows a word, as plain text cut to what a summary can
/// hold.
fn excerpt(text: &str) -> String {
    let line = text
        .lines()
        .map(plain_line)
        .find(|l| !l.is_empty())
        .unwrap_or_default();
    if line.chars().count() > 80 {
        line.chars().take(79).chain(['…']).collect()
    } else {
        line
    }
}

/// The first cycle among the needs, as the rows along it (each needs the next, the last the
/// first).
fn find_cycle(needs: &[Vec<usize>]) -> Option<Vec<usize>> {
    let mut state = vec![0_u8; needs.len()];
    for start in 0..needs.len() {
        if state[start] != 0 {
            continue;
        }
        let mut path = vec![start];
        let mut next = vec![0_usize];
        state[start] = 1;
        while let (Some(&node), Some(at)) = (path.last(), next.last_mut()) {
            let Some(&target) = needs[node].get(*at) else {
                state[node] = 2;
                path.pop();
                next.pop();
                continue;
            };
            *at += 1;
            match state[target] {
                1 => {
                    let from = path.iter().position(|&n| n == target)?;
                    return Some(path[from..].to_vec());
                }
                0 => {
                    state[target] = 1;
                    path.push(target);
                    next.push(0);
                }
                _ => {}
            }
        }
    }
    None
}

impl WorkflowForm {
    fn from_current(current: Option<&(Workflow, Hash)>) -> Self {
        let Some((w, h)) = current else {
            return Self::default();
        };
        let escaped_text = std::iter::once(w.description.as_deref())
            .chain(w.stages.iter().map(|s| s.description.as_deref()))
            .flatten()
            .any(|s| s.contains('\0'));
        let display = |value: Option<&str>| {
            let text = value.unwrap_or_default();
            if escaped_text {
                layout::escape_nuls(text)
            } else {
                text.to_owned()
            }
        };
        let keys: Vec<String> = w
            .stages
            .iter()
            .enumerate()
            .map(|(i, s)| match &s.id {
                // An id that a key of the page's own could be mistaken for stays out of the keys.
                Some(id) if id != ADD_KEY && !id.starts_with("row-") && !id.starts_with("new-") => {
                    id.clone()
                }
                _ => format!("row-{i}"),
            })
            .collect();
        let row_of: HashMap<&str, usize> = w
            .stages
            .iter()
            .enumerate()
            .filter_map(|(i, s)| Some((s.id.as_deref()?, i)))
            .collect();
        let need = w
            .stages
            .iter()
            .enumerate()
            .flat_map(|(i, s)| {
                let (keys, row_of) = (&keys, &row_of);
                s.needs.iter().filter_map(move |id| {
                    let to = *row_of.get(id.as_str())?;
                    Some(format!("{}:{}", keys[i], keys[to]))
                })
            })
            .collect();
        Self {
            hash: Some(h.to_string()),
            name: w.name.clone(),
            description: display(w.description.as_deref()),
            stage_name: w.stages.iter().map(|s| s.name.clone()).collect(),
            stage_id: w
                .stages
                .iter()
                .map(|s| s.id.clone().unwrap_or_default())
                .collect(),
            stage_description: w
                .stages
                .iter()
                .map(|s| display(s.description.as_deref()))
                .collect(),
            escaped_text,
            needs_present: true,
            stage_key: keys,
            need,
        }
    }

    fn description_value(
        &self,
        text: &str,
        original: Option<&String>,
    ) -> Result<Option<String>, String> {
        let value = layout::submitted_text(text, self.escaped_text)?;
        if original.is_some_and(|s| layout::lf(s) == value) {
            Ok(original.cloned())
        } else {
            Ok((!value.is_empty()).then_some(value))
        }
    }

    /// The refusal of a form that has more stage rows than the graph can draw. The blank row
    /// that ends the page's own form does not count. Nothing is built from such a form: a card
    /// offers a chip for every other row, so the page grows with the square of the rows.
    fn too_big(&self) -> Option<String> {
        let posted = [
            self.stage_name.len(),
            self.stage_id.len(),
            self.stage_description.len(),
            self.stage_key.len(),
        ]
        .into_iter()
        .max()
        .unwrap_or(0);
        let blank_add = (0..posted).any(|i| {
            let key = self.stage_key.get(i).filter(|k| !k.is_empty());
            key.or(self.stage_id.get(i)).is_some_and(|k| k == ADD_KEY)
                && self.stage_name.get(i).is_none_or(|n| n.trim().is_empty())
        });
        let rows = posted - usize::from(blank_add);
        (rows > GRAPH_MAX_NODES).then(|| {
            format!("a workflow form holds at most {GRAPH_MAX_NODES} stages; this one has {rows}")
        })
    }

    /// Whether every description can be read in the form's escape mode.
    fn readable(&self) -> Result<(), String> {
        layout::submitted_text(&self.description, self.escaped_text)?;
        for text in &self.stage_description {
            layout::submitted_text(text, self.escaped_text)?;
        }
        Ok(())
    }

    /// The rows of the draft, whatever the form holds: a need that cannot be drawn is dropped
    /// and a key that cannot stay is made again. `stored` gives the needs of a form that
    /// carries none.
    fn draft(&self, stored: Option<&Workflow>) -> Draft {
        let count = [
            self.stage_name.len(),
            self.stage_id.len(),
            self.stage_description.len(),
            self.stage_key.len(),
        ]
        .into_iter()
        .max()
        .unwrap_or(0);
        let mut used: HashSet<String> = HashSet::new();
        let mut renamed: HashMap<String, String> = HashMap::new();
        let mut rows = Vec::with_capacity(count);
        let mut add: Option<Row> = None;
        for i in 0..count {
            let id = self.stage_id.get(i).cloned().unwrap_or_default();
            let submitted = match self.stage_key.get(i).filter(|k| !k.is_empty()) {
                Some(key) => key.clone(),
                None => id.clone(),
            };
            let mut row = Row {
                key: String::new(),
                id,
                name: self.stage_name.get(i).cloned().unwrap_or_default(),
                description: self.stage_description.get(i).cloned().unwrap_or_default(),
                needs: Vec::new(),
                has: Has {
                    id: i < self.stage_id.len(),
                    key: i < self.stage_key.len(),
                    name: i < self.stage_name.len(),
                    description: i < self.stage_description.len(),
                },
            };
            let wanted = if submitted.is_empty() {
                format!("row-{i}")
            } else if submitted.contains(':') {
                format!("new-{i}")
            } else {
                submitted.clone()
            };
            row.key = unique(wanted, &used);
            used.insert(row.key.clone());
            if !submitted.is_empty() {
                renamed.entry(submitted).or_insert_with(|| row.key.clone());
            }
            if row.key == ADD_KEY && !row.named() && add.is_none() {
                add = Some(row);
            } else {
                rows.push(row);
            }
        }
        let add_posted = add.is_some();
        let mut add = add.unwrap_or_else(Row::blank);
        if self.needs_present {
            let mut seen = HashSet::new();
            for need in &self.need {
                let Some((from, to)) = need.split_once(':') else {
                    continue;
                };
                let (Some(from), Some(to)) = (renamed.get(from), renamed.get(to)) else {
                    continue;
                };
                if from == to || !seen.insert((from.clone(), to.clone())) {
                    continue;
                }
                let row = match rows.iter_mut().find(|r| &r.key == from) {
                    Some(row) => Some(row),
                    None => (*from == add.key).then_some(&mut add),
                };
                if let Some(row) = row {
                    row.needs.push(to.clone());
                }
            }
        } else if let Some(stored) = stored {
            let key_of: HashMap<String, String> = rows
                .iter()
                .filter(|r| !r.id.is_empty())
                .map(|r| (r.id.clone(), r.key.clone()))
                .collect();
            for row in rows.iter_mut().filter(|r| !r.id.is_empty()) {
                let Some(def) = stored
                    .stages
                    .iter()
                    .find(|s| s.id.as_deref() == Some(row.id.as_str()))
                else {
                    continue;
                };
                row.needs = def
                    .needs
                    .iter()
                    .filter_map(|n| key_of.get(n))
                    .filter(|key| **key != row.key)
                    .cloned()
                    .collect();
            }
        }
        Draft {
            rows,
            add,
            add_posted,
        }
    }

    fn workflow(&self, current: Option<&Workflow>) -> Result<Workflow, String> {
        let old = current.map_or(&[][..], |w| w.stages.as_slice());
        let by_id: HashMap<_, _> = old
            .iter()
            .filter_map(|s| Some((s.id.as_deref()?, s)))
            .collect();
        let rows = self.stage_name.len();
        if !by_id.is_empty()
            && (self.stage_id.len() != rows || self.stage_description.len() != rows)
        {
            return Err("each stage row needs its submitted id, name and description; reload the workflow to recover its row ids".into());
        }
        if (self.needs_present || !self.stage_key.is_empty()) && self.stage_key.len() != rows {
            return Err("each stage row needs its submitted key; reload the workflow to recover its row keys".into());
        }
        let mut submitted_ids = HashSet::new();
        for id in self
            .stage_id
            .iter()
            .map(String::as_str)
            .filter(|id| !id.is_empty())
        {
            if !by_id.contains_key(id) || !submitted_ids.insert(id) {
                return Err(format!("unknown or repeated stage id {id}"));
            }
        }
        let keys: Vec<String> = (0..rows)
            .map(|i| match self.stage_key.get(i) {
                Some(key) => key.clone(),
                None => self
                    .stage_id
                    .get(i)
                    .filter(|id| !id.is_empty())
                    .cloned()
                    .unwrap_or_else(|| format!("row-{i}")),
            })
            .collect();
        let mut row_of = HashMap::new();
        for (i, key) in keys.iter().enumerate() {
            if key.is_empty() || key.contains(':') {
                return Err(format!("invalid stage key {key:?}"));
            }
            if row_of.insert(key.as_str(), i).is_some() {
                return Err(format!("repeated stage key {key}"));
            }
        }
        let named: Vec<bool> = self
            .stage_name
            .iter()
            .map(|name| !name.trim().is_empty())
            .collect();
        let mut wanted: Vec<Vec<usize>> = vec![Vec::new(); rows];
        if self.needs_present {
            let mut counts = vec![0_usize; rows];
            let mut seen = HashSet::new();
            for need in &self.need {
                let (from, to) = need
                    .split_once(':')
                    .ok_or_else(|| format!("invalid need {need:?}: expected KEY:KEY"))?;
                let (Some(&from_row), Some(&to_row)) = (row_of.get(from), row_of.get(to)) else {
                    return Err(format!("unknown stage key in need {need:?}"));
                };
                if from_row == to_row {
                    return Err(format!("stage {from} cannot need itself"));
                }
                if !seen.insert((from_row, to_row)) {
                    return Err(format!("repeated need {need:?}"));
                }
                counts[from_row] += 1;
                if counts[from_row] > MAX_STAGE_NEEDS {
                    return Err(format!(
                        "stage {from} has more than {MAX_STAGE_NEEDS} needs"
                    ));
                }
                if named[from_row] && named[to_row] {
                    wanted[from_row].push(to_row);
                }
            }
        }
        // A need names its prerequisite by id, so only a stage that is needed must have one.
        let mut in_needs = vec![false; rows];
        for &to in wanted.iter().flatten() {
            in_needs[to] = true;
        }
        let mut used: HashSet<String> = by_id.keys().map(|s| (*s).to_owned()).collect();
        let mut stages: Vec<(usize, StageDef)> = Vec::new();
        for (i, name) in self.stage_name.iter().enumerate() {
            if name.trim().is_empty() {
                continue;
            }
            let target = self.stage_id.get(i).filter(|s| !s.is_empty());
            // A row without an id is the stored stage that its key names, not the one that
            // sits at its place in the post: the script moves whole cards.
            let claimed = match target {
                Some(_) => None,
                None => stored_row(old, &keys[i]).or_else(|| by_id.get(keys[i].as_str()).copied()),
            };
            let original = match target {
                Some(id) => by_id.get(id.as_str()).copied(),
                None => claimed.filter(|s| s.id.is_none()),
            };
            if let Some(id) = claimed.and_then(|stage| stage.id.as_deref())
                && !submitted_ids.contains(id)
            {
                return Err(format!(
                    "missing id for stage row {}; reload the workflow to recover its row ids",
                    i + 1
                ));
            }
            let id = target.cloned().or_else(|| {
                let wants_id = in_needs[i] || (!by_id.is_empty() && original.is_none());
                if !wants_id {
                    return None;
                }
                loop {
                    let candidate = noted_core::id::short_id();
                    if used.insert(candidate.clone()) {
                        return Some(candidate);
                    }
                }
            });
            stages.push((
                i,
                StageDef {
                    id,
                    name: name.clone(),
                    needs: original.map(|s| s.needs.clone()).unwrap_or_default(),
                    description: self.description_value(
                        self.stage_description.get(i).map_or("", String::as_str),
                        original.and_then(|s| s.description.as_ref()),
                    )?,
                },
            ));
        }
        if self.needs_present {
            let place: HashMap<usize, usize> = stages
                .iter()
                .enumerate()
                .map(|(place, (row, _))| (*row, place))
                .collect();
            let ids: Vec<Option<String>> = stages.iter().map(|(_, s)| s.id.clone()).collect();
            for (row, stage) in &mut stages {
                stage.needs = wanted[*row]
                    .iter()
                    .filter_map(|to| ids[*place.get(to)?].clone())
                    .collect();
            }
        }
        let retained: HashSet<_> = stages.iter().filter_map(|(_, s)| s.id.clone()).collect();
        let mut stages: Vec<StageDef> = stages.into_iter().map(|(_, s)| s).collect();
        for stage in &mut stages {
            stage.needs.retain(|id| retained.contains(id));
        }
        let place: HashMap<&str, usize> = stages
            .iter()
            .enumerate()
            .filter_map(|(i, s)| Some((s.id.as_deref()?, i)))
            .collect();
        let edges: Vec<Vec<usize>> = stages
            .iter()
            .map(|s| {
                s.needs
                    .iter()
                    .filter_map(|id| place.get(id.as_str()).copied())
                    .collect()
            })
            .collect();
        if let Some(cycle) = find_cycle(&edges) {
            let mut names: Vec<String> = cycle.iter().map(|&i| stages[i].name.clone()).collect();
            names.extend(names.first().cloned());
            return Err(ops::OpError::StageCycle { stages: names }.to_string());
        }
        Ok(Workflow {
            name: self.name.clone(),
            description: self.description_value(
                &self.description,
                current.and_then(|w| w.description.as_ref()),
            )?,
            stages,
        })
    }
}

fn shorten(text: &str, width: usize) -> String {
    if text.chars().count() <= width {
        return text.to_owned();
    }
    text.chars().take(width - 1).chain(['…']).collect()
}

/// The graph of a draft: the stages with a name, in the draft's order and with the draft's
/// needs, and a line under it for each need that closes a cycle. It is what
/// `POST /workflows/{slug}/preview` answers and what the page draws.
fn picture(draft: &Draft) -> Html {
    let named: Vec<&Row> = draft
        .rows
        .iter()
        .chain(std::iter::once(&draft.add))
        .filter(|row| row.named())
        .collect();
    if named.is_empty() {
        // The script redraws inside the region of this element.
        return html! {
            svg data-dag width="0" height="0" aria-hidden="true" {}
            p.page-muted { "Name a stage to draw it here." }
        };
    }
    let keys: HashSet<&str> = named.iter().map(|row| row.key.as_str()).collect();
    let stages: Vec<Stage> = named
        .iter()
        .map(|row| {
            let mut stage = Stage::new(row.name.trim());
            stage.id.clone_from(&row.key);
            stage.needs = row
                .needs
                .iter()
                .filter(|need| keys.contains(need.as_str()))
                .cloned()
                .collect();
            stage
        })
        .collect();
    let Some(layout) = graph::layout(&stages, false, 0) else {
        return html! {
            svg data-dag width="0" height="0" aria-hidden="true" {}
            p.page-muted { "Too many stages to draw; the cards list them all." }
        };
    };
    let captions: Vec<String> = stages.iter().map(|s| shorten(&s.name, 24)).collect();
    let nodes: Vec<DagNode<'_>> = named
        .iter()
        .zip(&captions)
        .enumerate()
        .map(|(i, (row, caption))| DagNode {
            key: Some(&row.key),
            ..DagNode::new(Node::Stage(i), caption)
        })
        .collect();
    html! {
        (dag::svg(&layout, &nodes, true))
        @for edge in layout.edges.iter().filter(|e| e.broken) {
            p.workflow-cycle role="status" { "Cycle: " (&stages[edge.to].name) " needs " (&stages[edge.from].name) }
        }
    }
}

fn chip_label(row: &Row, number: usize) -> String {
    if row.named() {
        row.name.trim().to_owned()
    } else {
        format!("Stage {number}")
    }
}

struct Card<'a> {
    row: &'a Row,
    /// The row's place in the list, from 1; the blank row has none.
    number: Option<usize>,
    /// Every row of the draft: the card offers a chip for each but itself.
    rows: &'a [Row],
    /// The form that the row's buttons post on their own; the script takes over the buttons of
    /// a card that has none.
    owner: Option<String>,
    /// Draw only the controls that the submitted form had (a form that was refused).
    rejected: bool,
    first: bool,
    last: bool,
}

fn stage_card(card: &Card<'_>) -> Html {
    let (row, has) = (card.row, card.row.has);
    let keep = |present: bool| !card.rejected || present;
    let id = card.number.map_or_else(
        || "stage-add".to_owned(),
        |number| format!("stage-{}", number - 1),
    );
    let title = card
        .number
        .map_or_else(|| "Add a stage".to_owned(), |n| format!("Stage {n}"));
    let button = |action: &str, mark: &str, label: String, off: bool| {
        html! {
            @if let Some(owner) = &card.owner {
                button.btn.secondary form=(owner) name="action" value=(action) disabled[off] aria-label=(label) { (mark) }
            } @else {
                button.btn.secondary type="button" name="action" value=(action) disabled[off] hidden aria-label=(label) { (mark) }
            }
        }
    };
    html! {
        li.stage-card id=(id) {
            @if keep(has.id) { input type="hidden" name="stage_id" value=(&row.id); }
            @if keep(has.key) { input type="hidden" name="stage_key" value=(&row.key); }
            div.stage-head {
                strong.stage-title { (title) }
                // The blank row has no buttons until the script copies it into a stage.
                div.stage-buttons role="group" aria-label={"Stage " (card.number.map_or_else(String::new, |n| n.to_string()))} hidden[card.number.is_none()] {
                    (button("up", "↑", format!("Move stage {} up", card.number.unwrap_or_default()), card.first))
                    (button("down", "↓", format!("Move stage {} down", card.number.unwrap_or_default()), card.last))
                    (button("remove", "✕", format!("Remove stage {}", card.number.unwrap_or_default()), false))
                }
            }
            @if keep(has.name) {
                label.stage-name { "Name" input name="stage_name" value=(&row.name) autocomplete="off"; }
            }
            fieldset.stage-needs {
                legend { "Needs" }
                @if card.rows.iter().all(|other| other.key == row.key) {
                    span.page-muted { "No other stages yet" }
                }
                @for (i, other) in card.rows.iter().enumerate().filter(|(_, other)| other.key != row.key) {
                    label.stage-chip {
                        input type="checkbox" name="need" value={(&row.key) ":" (&other.key)}
                            checked[row.needs.contains(&other.key)];
                        span { (chip_label(other, i + 1)) }
                    }
                }
            }
            @if keep(has.description) {
                details.stage-description {
                    summary { "Description " span.page-muted { (excerpt(&row.description)) } }
                    (layout::editor_field(&layout::EditorField {
                        name: "stage_description",
                        value: &row.description,
                        label: "Description",
                        rows: 8,
                        preview: true,
                        item: None,
                    }))
                }
            }
        }
    }
}

fn used_words(count: usize) -> String {
    format!(
        "Used by {count} {}",
        if count == 1 { "todo" } else { "todos" }
    )
}

fn editor(
    user: &SignedIn,
    slug: &str,
    form: &WorkflowForm,
    stored: Option<&Workflow>,
    rejected: bool,
    used_by: Option<usize>,
) -> Html {
    let path = format!("/workflows/{slug}");
    let draft = form.draft(stored);
    let hash = form.hash.as_deref().unwrap_or_default();
    // The row buttons post on their own only for the rows of the saved workflow as drawn.
    let owners = stored.filter(|_| !rejected);
    let all_rows = draft.rows.len();
    html! {
        @if let Some(w) = owners {
            div hidden {
                @for i in 0..w.stages.len() {
                    @let owner = format!("stage-actions-{i}");
                    form id=(&owner) method="post" action={(&path) "/stages"} {
                        (layout::csrf_field(user))
                        (layout::version_field(hash, Some(&owner)))
                        input type="hidden" name="stage" value=(i);
                    }
                }
            }
        }
        form.card.workflow-editor data-draft data-unsaved[rejected] method="post" action=(&path) {
            (layout::csrf_field(user)) (layout::version_field(hash, None))
            @if form.escaped_text { input type="hidden" name="escaped_text" value="true"; }
            input type="hidden" name="needs_present" value="1";
            p.page-muted.workflow-meta {
                "Slug: " code { (slug) }
                @if let Some(count) = used_by { " · " (used_words(count)) }
            }
            div.workflow-fields {
                label { "Name" input name="name" value=(&form.name); }
                label { "Description" textarea name="description" { "\n" (&form.description) } }
            }
            div.workflow-columns {
                aside.workflow-graph aria-labelledby="graph-heading" {
                    div.workflow-graph-head {
                        h2 id="graph-heading" { "Graph" }
                        div.button-row {
                            button.btn.secondary type="button" name="remove_need" hidden { "✕ Remove the line" }
                            button.btn.secondary type="button" name="add_stage" hidden { "+ Add stage" }
                        }
                    }
                    p.page-muted.workflow-hint {
                        "The graph shows what each stage needs. Tick the stages that a stage needs in its card. With a script you can also drag from the dot of a stage onto another stage to make it a prerequisite, drop on an empty place to add a stage, or click a line and press Delete to remove it."
                    }
                    (layout::toast(html! {}, None))
                    div.workflow-drawing.tracker-scroll { (picture(&draft)) }
                }
                section.workflow-stages aria-labelledby="stages-heading" {
                    h2 id="stages-heading" { "Stages" }
                    ol.stage-list {
                        @for (i, row) in draft.rows.iter().enumerate() {
                            (stage_card(&Card {
                                row,
                                number: Some(i + 1),
                                rows: &draft.rows,
                                owner: owners
                                    .filter(|w| i < w.stages.len())
                                    .map(|_| format!("stage-actions-{i}")),
                                rejected,
                                first: i == 0,
                                last: i + 1 == all_rows,
                            }))
                        }
                        @if !rejected || draft.add_posted {
                            (stage_card(&Card {
                                row: &draft.add,
                                number: None,
                                rows: &draft.rows,
                                owner: None,
                                rejected,
                                first: true,
                                last: true,
                            }))
                        }
                    }
                }
            }
            (layout::button_row(vec![
                html! { button.btn type="submit" { "Save workflow" } },
                html! { a.btn.secondary data-cancel href="/workflows" { "Cancel" } },
            ]))
        }
    }
}

fn frame<'a>(user: &'a SignedIn, state: &AppState, title: &'a str) -> Layout<'a> {
    Layout {
        editor: true,
        title,
        tab: Some(Tab::Workflows),
        user: Some(user),
        store: state.dashboard(),
    }
}

/// How many todos use each workflow.
fn usage(index: &Index) -> HashMap<String, usize> {
    let mut counts = HashMap::new();
    for entry in index.entries() {
        if let Some(slug) = entry
            .todo
            .as_ref()
            .and_then(|todo| todo.workflow.as_deref())
        {
            *counts.entry(slug.to_owned()).or_insert(0usize) += 1;
        }
    }
    counts
}

/// The name and optional slug entered in the workflow chooser.
#[derive(Deserialize)]
pub struct WorkflowQuery {
    name: Option<String>,
    slug: Option<String>,
}

fn validate_slug(slug: &str) -> Result<(), PageError> {
    DocPath::workflow(slug)
        .map(|_| ())
        .map_err(|e| PageError::BadRequest(e.to_string()))
}

fn slug_from_name(name: &str) -> String {
    name.split(|ch: char| !ch.is_ascii_alphanumeric())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-")
        .to_ascii_lowercase()
}

/// Lists workflows and opens the editor for a new workflow name.
pub async fn list(
    State(state): State<AppState>,
    user: SignedIn,
    Query(query): Query<WorkflowQuery>,
) -> Result<Response, PageError> {
    if let (None, Some(slug)) = (&query.name, &query.slug) {
        validate_slug(slug)?;
        return Ok(Redirect::to(&format!("/workflows/{slug}")).into_response());
    }
    let name = query.name.as_deref().unwrap_or_default();
    let explicit_slug = query.slug.as_deref().unwrap_or_default();
    let mut message = None;
    if query.name.is_some() {
        let slug = if explicit_slug.is_empty() {
            slug_from_name(name)
        } else {
            explicit_slug.to_owned()
        };
        message = if name.trim().is_empty() {
            Some("enter a workflow name")
        } else if let Ok(path) = DocPath::workflow(&slug) {
            if state
                .blocking(move |store, _| store.read(&path))
                .await?
                .is_some()
            {
                Some("a workflow already uses this slug; enter a different slug")
            } else {
                let form = WorkflowForm {
                    name: name.to_owned(),
                    ..WorkflowForm::default()
                };
                return Ok(layout::page(
                    &frame(&user, &state, "New workflow"),
                    editor(&user, &slug, &form, None, false, None),
                )
                .into_response());
            }
        } else {
            Some("enter a slug with lowercase letters or digits separated by hyphens")
        };
    }
    let index = state.index().await?;
    let counts = usage(&index);
    let workflows = state
        .blocking(|store, _| ops::list_workflows(store))
        .await?;
    let chooser = html! {
        form.card.workflow-chooser method="get" action="/workflows" aria-labelledby="new-workflow" data-unsaved[message.is_some()] {
            h2 id="new-workflow" { "New workflow" }
            @if let Some(message) = message { p.errors role="alert" { (message) } }
            label { "Name" input name="name" value=(name) required; }
            label { "Slug (optional)" input name="slug" value=(explicit_slug) aria-describedby="slug-hint"; }
            p.page-muted id="slug-hint" { "Leave blank to use the name." }
            (layout::button_row(vec![
                html! { button.btn { "Continue to stages" } },
                html! { a.btn.secondary data-cancel href="/workflows" { "Cancel" } },
            ]))
        }
    };
    let content = html! {
        div.workflow-overview {
            (layout::pop(html! { "New workflow" }, chooser, message.is_some()))
            section.workflow-list aria-label="Workflow templates" {
                table.workflow-table {
                    thead { tr {
                        th scope="col" { "Name" }
                        th scope="col" { "Slug" }
                        th scope="col" { "Stages" }
                        th scope="col" { "Used by" }
                        th scope="col" { span.sr-only { "Edit" } }
                    } }
                    tbody {
                        @for (slug, workflow) in &workflows {
                            @let count = counts.get(slug.as_str()).copied().unwrap_or_default();
                            tr {
                                th scope="row" {
                                    a href=(format!("/workflows/{slug}")) { (&workflow.name) }
                                    @if let Some(description) = &workflow.description { span.page-muted { " " (description) } }
                                }
                                td { code { (slug) } }
                                td {
                                    ol.workflow-stages-list {
                                        @for stage in &workflow.stages {
                                            li { span { (&stage.name) }
                                                @if !stage.needs.is_empty() {
                                                    span.page-muted { " ← " (workflow.stages.iter().filter(|s| s.id.as_ref().is_some_and(|id| stage.needs.contains(id))).map(|s| s.name.as_str()).collect::<Vec<_>>().join(", ")) }
                                                }
                                            }
                                        }
                                    }
                                }
                                td { (used_words(count)) }
                                td { a.btn.secondary href=(format!("/workflows/{slug}")) { "Edit" span.sr-only { " " (&workflow.name) } } }
                            }
                        }
                    }
                }
            }
        }
    };
    let status = if message.is_some() {
        StatusCode::UNPROCESSABLE_ENTITY
    } else {
        StatusCode::OK
    };
    Ok((
        status,
        layout::page(
            &Layout {
                editor: false,
                ..frame(&user, &state, "Workflows")
            },
            content,
        ),
    )
        .into_response())
}

/// Shows an existing workflow or a creation form for an unused slug.
pub async fn show(
    State(state): State<AppState>,
    user: SignedIn,
    Path(slug): Path<String>,
) -> Result<Response, PageError> {
    validate_slug(&slug)?;
    let key = slug.clone();
    let (current, used) = state
        .blocking(move |s, index| {
            let current = ops::load_workflow(s, &key)?;
            Ok::<_, PageError>((current, usage(index).get(&key).copied().unwrap_or_default()))
        })
        .await?;
    let workflow = current.as_ref().map(|(workflow, _)| workflow);
    Ok(layout::page(
        &frame(&user, &state, workflow.map_or("New workflow", |w| &w.name)),
        editor(
            &user,
            &slug,
            &WorkflowForm::from_current(current.as_ref()),
            workflow,
            false,
            Some(used),
        ),
    )
    .into_response())
}

/// Saves a workflow template against its submitted version.
pub async fn save(
    State(state): State<AppState>,
    user: SignedIn,
    Path(slug): Path<String>,
    CsrfForm(form): CsrfForm<WorkflowForm>,
) -> Result<Response, PageError> {
    validate_slug(&slug)?;
    let dashboard = state.dashboard();
    if let Some(reason) = form.too_big() {
        // The form is not drawn again, so its typed text is not kept (§10.2).
        let frame = Layout {
            editor: false,
            title: &slug,
            user: Some(&user),
            tab: Some(Tab::Workflows),
            store: dashboard,
        };
        let content = html! {
            p.errors role="alert" { (reason) }
            a href={"/workflows/" (&slug)} { "Reload workflow" }
        };
        return Ok((
            StatusCode::UNPROCESSABLE_ENTITY,
            layout::page(&frame, content),
        )
            .into_response());
    }
    state
        .blocking(move |store, index| save_template(store, index, &user, dashboard, &slug, &form))
        .await
}

fn save_template(
    store: &noted_core::Store,
    index: &Index,
    user: &SignedIn,
    dashboard: layout::Dashboard,
    slug: &str,
    form: &WorkflowForm,
) -> Result<Response, PageError> {
    let current = ops::load_workflow(store, slug)?;
    let used = usage(index).get(slug).copied().unwrap_or_default();
    let error = |status, message: String, current: Option<&(Workflow, Hash)>| {
        let frame = Layout {
            editor: true,
            title: slug,
            user: Some(user),
            tab: Some(Tab::Workflows),
            store: dashboard,
        };
        let content = html! {
            @let stale = status == StatusCode::CONFLICT;
            p.errors role="alert" { @if stale { "This workflow changed since the page was loaded" } @else { (message) } }
            @if stale { section.card.workflow-comparison {
                h2 { "Current version" }
                @if let Some((workflow, _)) = current { h3 { (&workflow.name) } p { (workflow.description.as_deref().unwrap_or_default()) }
                    ol { @for stage in &workflow.stages { li { (&stage.name) " " (stage.description.as_deref().unwrap_or_default()) } } }
                }
                @else { p { "workflow does not exist" } }
            } h2 { "Submitted workflow" } }
            (editor(user, slug, form, current.map(|(w, _)| w), true, Some(used)))
            a href={"/workflows/" (slug)} {"Reload workflow"}
        };
        (status, layout::page(&frame, content)).into_response()
    };
    let hash = match form
        .hash
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(str::parse::<Hash>)
        .transpose()
    {
        Ok(hash) => hash,
        Err(_) => {
            return Ok(error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "invalid workflow version".into(),
                current.as_ref(),
            ));
        }
    };
    if current.as_ref().map(|(_, h)| *h) != hash {
        return Ok(error(
            StatusCode::CONFLICT,
            "workflow changed".into(),
            current.as_ref(),
        ));
    }
    let old = current.as_ref().map(|(w, _)| w);
    let workflow = match form.workflow(old) {
        Ok(w) => w,
        Err(message) => {
            return Ok(error(
                StatusCode::UNPROCESSABLE_ENTITY,
                message,
                current.as_ref(),
            ));
        }
    };
    let unchanged = old == Some(&workflow);
    if !unchanged
        && let Err(e) = ops::save_workflow(
            store,
            slug,
            &workflow,
            hash.map_or(Expect::Absent, Expect::Hash),
            &user.actor,
        )
    {
        if e.is_stale() {
            return Ok(error(
                StatusCode::CONFLICT,
                e.to_string(),
                ops::load_workflow(store, slug)?.as_ref(),
            ));
        }
        if matches!(
            e,
            ops::OpError::Invalid(_) | ops::OpError::Store(noted_core::StoreError::TooLarge { .. })
        ) {
            return Ok(error(
                StatusCode::UNPROCESSABLE_ENTITY,
                e.to_string(),
                current.as_ref(),
            ));
        }
        return Err(e.into());
    }
    Ok(Redirect::to(&format!("/workflows/{slug}")).into_response())
}

/// Submitted fields for workflow stages.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct WorkflowStagesForm {
    pub hash: String,
    pub action: String,
    pub stage: String,
    pub need: Vec<String>,
}

impl WorkflowStagesForm {
    fn apply(
        &self,
        store: &noted_core::Store,
        slug: &str,
        actor: &str,
    ) -> Result<usize, ops::OpError> {
        let invalid = |reason: &str| {
            ops::OpError::Invalid(vec![noted_core::Problem {
                key: "stages".into(),
                message: reason.into(),
            }])
        };
        let shown: Hash = self
            .hash
            .parse()
            .map_err(|_| invalid("invalid workflow version"))?;
        let (workflow, hash) = ops::load_workflow(store, slug)?
            .ok_or_else(|| ops::OpError::UnknownWorkflow(slug.to_owned()))?;
        if shown != hash {
            return Err(noted_core::StoreError::Stale {
                path: DocPath::workflow(slug).map_err(|_| invalid("invalid slug"))?,
                current: Some(hash),
            }
            .into());
        }
        let stages = &workflow.stages;
        let row = |s: &str| {
            s.parse::<usize>()
                .ok()
                .filter(|i| *i < stages.len())
                .ok_or_else(|| invalid("invalid stage row"))
        };
        let key = |i: usize| {
            stages[i]
                .id
                .clone()
                .map_or(ops::StageKey::Row(i), ops::StageKey::Id)
        };
        let i = row(&self.stage)?;
        let stage = key(i);
        let (edit, destination) = match self.action.as_str() {
            "up" if i > 0 => (ops::WorkflowEdit::Move { stage, to: i - 1 }, i - 1),
            "down" if i + 1 < stages.len() => (ops::WorkflowEdit::Move { stage, to: i + 1 }, i + 1),
            "remove" => (ops::WorkflowEdit::Remove { stage }, i.saturating_sub(1)),
            "needs" => {
                let needs = self
                    .need
                    .iter()
                    .map(|s| row(s).map(key))
                    .collect::<Result<_, _>>()?;
                (ops::WorkflowEdit::SetNeeds { stage, needs }, i)
            }
            _ => return Err(invalid("invalid stage action")),
        };
        ops::edit_workflow(store, slug, edit, Expect::Hash(shown), actor)?;
        Ok(destination)
    }
}

/// `POST /workflows/{slug}/preview`: the graph of a draft; writes nothing.
pub async fn preview(
    State(state): State<AppState>,
    _user: SignedIn,
    Path(slug): Path<String>,
    CsrfForm(form): CsrfForm<WorkflowForm>,
) -> Result<Response, PageError> {
    validate_slug(&slug)?;
    let headers = [(header::CACHE_CONTROL, "no-store")];
    if let Some(reason) = form.too_big() {
        return Ok((
            StatusCode::UNPROCESSABLE_ENTITY,
            headers,
            html! { p.errors role="alert" { (reason) } },
        )
            .into_response());
    }
    if let Err(reason) = form.readable() {
        return Ok((
            StatusCode::UNPROCESSABLE_ENTITY,
            headers,
            html! { p.errors role="alert" { (reason) } },
        )
            .into_response());
    }
    let stored = if form.needs_present {
        None
    } else {
        state
            .blocking(move |store, _| ops::load_workflow(store, &slug).ok().flatten())
            .await
            .map(|(workflow, _)| workflow)
    };
    let draft = form.draft(stored.as_ref());
    Ok((StatusCode::OK, headers, picture(&draft)).into_response())
}

/// Changes prerequisites or order against the stage rows of the displayed version.
pub async fn edit_stages(
    State(state): State<AppState>,
    user: SignedIn,
    Path(slug): Path<String>,
    CsrfForm(form): CsrfForm<WorkflowStagesForm>,
) -> Result<Response, PageError> {
    validate_slug(&slug)?;
    let dashboard = state.dashboard();
    state.blocking(move |store, index| {
        let path = format!("/workflows/{slug}");
        let error = match form.apply(store, &slug, &user.actor) {
            Ok(to) => return Ok(Redirect::to(&format!("{path}#stage-{to}")).into_response()),
            Err(error) => error,
        };
        let status = match &error {
            e if e.is_stale() => StatusCode::CONFLICT,
            ops::OpError::UnknownWorkflow(_) => StatusCode::CONFLICT,
            ops::OpError::Invalid(_) | ops::OpError::StageCycle { .. } | ops::OpError::LastStage => StatusCode::UNPROCESSABLE_ENTITY,
            _ => return Err(error.into()),
        };
        let current = ops::load_workflow(store, &slug)?;
        let used = usage(index).get(&slug).copied().unwrap_or_default();
        let content = html! {
            p.errors role="alert" { (error) }
            form.card method="post" action={(&path) "/stages"} data-draft data-unsaved {
                (layout::csrf_field(&user))
                (layout::version_field(&form.hash, None))
                label { "Stage row" input name="stage" value=(&form.stage); }
                @for n in &form.need { label { "Needed row" input name="need" value=(n); } }
                button.btn name="action" value=(&form.action) { "Retry " (&form.action) }
                @if current.is_some() { a.btn.secondary href=(&path) { "Reload workflow" } }
                @else { a.btn.secondary href="/workflows" { "Workflows" } }
            }
            @if let Some(current) = &current {
                (editor(&user, &slug, &WorkflowForm::from_current(Some(current)), Some(&current.0), false, Some(used)))
            }
        };
        let layout = Layout {editor: current.is_some(), user: Some(&user), title: &slug, tab: Some(Tab::Workflows), store: dashboard};
        Ok((status, layout::page(&layout, content)).into_response())
    }).await
}

#[cfg(test)]
mod tests {
    use super::{excerpt, plain_line};

    #[test]
    fn marks_go_and_words_stay() {
        for (line, shown) in [
            ("**bold** and _em_ and ~~gone~~", "bold and em and ~~gone~~"),
            ("snake_case and _a_", "snake_case and a"),
            ("![alt text](pic.png) after", "alt text after"),
            ("[open link](https://x.test/a_b) now", "open link now"),
            ("[no end](https://x.test", "no end](https://x.test"),
            ("2) second", "second"),
            ("2024. a year", "a year"),
            ("3.5 stars", "3.5 stars"),
            ("*", ""),
            ("-dash stays", "-dash stays"),
            ("  ###  Title ##", "Title ##"),
            ("a `b  c` d", "a b c d"),
            ("\\_not em\\_ and \\x", "_not em_ and \\x"),
            ("ünïcode *wörds* ✓", "ünïcode wörds ✓"),
        ] {
            assert_eq!(plain_line(line), shown, "{line:?}");
        }
    }

    #[test]
    fn the_excerpt_is_the_first_line_that_shows_a_word_cut_at_eighty() {
        assert_eq!(excerpt("\n\n***\n\nfirst *line*\nsecond"), "first line");
        assert_eq!(excerpt(""), "");
        assert_eq!(excerpt(&"é".repeat(81)).chars().count(), 80);
        assert_eq!(excerpt(&"é".repeat(80)).chars().count(), 80);
        assert!(!excerpt(&"é".repeat(80)).ends_with('…'));
    }
}
