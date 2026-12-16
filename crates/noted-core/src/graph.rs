// Stub of WP-101a: WP-102b (semantics) and WP-104 (layout and Layout::position) implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use crate::{Stage, Todo};
pub fn effective_needs<'a>(todo: &'a Todo, stage: &str) -> Vec<&'a str> {
    todo!()
}
pub fn waiting_for<'a>(todo: &'a Todo, stage: &str) -> Vec<&'a Stage> {
    todo!()
}
pub fn cycle_groups(todo: &Todo) -> Vec<Vec<usize>> {
    todo!()
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Diagnostic {
    DanglingNeed { stage: String, need: String },
    SelfNeed { stage: String },
    RepeatedNeed { stage: String, need: String },
    TooManyNeeds { stage: String, count: usize },
    Cycle { stages: Vec<String> },
    StartedWhileWaiting { stage: String },
}
pub fn diagnose(todo: &Todo) -> Vec<Diagnostic> {
    todo!()
}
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
pub fn check_change(old: Option<&Todo>, new: &Todo) -> Result<(), Refusal> {
    todo!()
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    pub layers: Vec<Vec<Node>>,
    pub edges: Vec<Edge>,
}
#[derive(Debug, Clone, PartialEq, Eq, Copy)]
pub enum Node {
    Stage(usize),
    Bend(usize),
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edge {
    pub from: usize,
    pub to: usize,
    pub bends: Vec<(usize, usize)>,
    pub broken: bool,
}
impl Layout {
    pub fn position(&self, stage: usize) -> Option<(usize, usize)> {
        todo!()
    }
}
pub fn layout(stages: &[Stage]) -> Option<Layout> {
    todo!()
}
