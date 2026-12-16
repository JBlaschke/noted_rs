// Stub of WP-101a: WP-102b implements stage semantics; WP-104 implements layout and Layout::position.
#![allow(unused_variables, dead_code)]

use crate::{Stage, Todo};
/// Prerequisite ids after resolving them against the stage list.
pub fn effective_needs<'a>(todo: &'a Todo, stage: &str) -> Vec<&'a str> {
    todo!()
}
/// Unfinished prerequisites and other stages in the same cycle group.
pub fn waiting_for<'a>(todo: &'a Todo, stage: &str) -> Vec<&'a Stage> {
    todo!()
}
/// Cyclic groups of stages, indexed in list order.
pub fn cycle_groups(todo: &Todo) -> Vec<Vec<usize>> {
    todo!()
}
/// A readable problem in a stored dependency graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Diagnostic {
    DanglingNeed { stage: String, need: String },
    SelfNeed { stage: String },
    RepeatedNeed { stage: String, need: String },
    TooManyNeeds { stage: String, count: usize },
    Cycle { stages: Vec<String> },
    StartedWhileWaiting { stage: String },
}
/// Reports dependency problems without modifying the todo.
pub fn diagnose(todo: &Todo) -> Vec<Diagnostic> {
    todo!()
}
/// A forbidden transition between two versions of a todo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    Waiting {
        stage: String,
        waits_for: Vec<String>,
    },
    UnknownNeed {
        stage: String,
        need: String,
    },
    TooManyNeeds {
        stage: String,
    },
    Cycle {
        stages: Vec<String>,
    },
}
/// Checks the stage lock for a create or an edit.
pub fn check_change(old: Option<&Todo>, new: &Todo) -> Result<(), Refusal> {
    todo!()
}
/// Stage nodes, bends and edges arranged in layers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    pub layers: Vec<Vec<Node>>,
    pub edges: Vec<Edge>,
}
/// A stage or an intermediate bend on an edge.
#[derive(Debug, Clone, PartialEq, Eq, Copy, Hash)]
pub enum Node {
    Stage(usize),
    Bend(usize),
}
/// A dependency from a prerequisite to its dependent stage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edge {
    pub from: usize,
    pub to: usize,
    pub bends: Vec<(usize, usize)>,
    pub broken: bool,
}
impl Layout {
    /// Layer and row occupied by the given stage.
    pub fn position(&self, stage: usize) -> Option<(usize, usize)> {
        todo!()
    }
}
/// Builds a bounded graph layout for the supplied stages.
pub fn layout(stages: &[Stage]) -> Option<Layout> {
    todo!()
}
