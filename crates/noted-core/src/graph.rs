// Stub of WP-101a: WP-104 implements tracker_links, layout and Layout::position.
#![allow(unused_variables, dead_code)]

use std::collections::{HashMap, HashSet, VecDeque};

use crate::{Entry, Index, ItemId, Stage, StageStatus, Todo, limits::MAX_STAGE_NEEDS};

fn stage_ids(stages: &[Stage]) -> HashMap<&str, usize> {
    let mut ids = HashMap::with_capacity(stages.len());
    for (i, stage) in stages.iter().enumerate() {
        ids.entry(stage.id.as_str()).or_insert(i);
    }
    ids
}

struct StageGraph<'a> {
    stages: &'a [Stage],
    ids: HashMap<&'a str, usize>,
    needs: Vec<Vec<usize>>,
    groups: Vec<Vec<usize>>,
    group_of: Vec<Option<usize>>,
}

impl<'a> StageGraph<'a> {
    fn new(stages: &'a [Stage]) -> Self {
        let ids = stage_ids(stages);
        let mut dependents = vec![Vec::new(); stages.len()];
        for (i, stage) in stages.iter().enumerate() {
            for need in &stage.needs {
                if let Some(&target) = ids.get(need.as_str())
                    && need != &stage.id
                    && dependents[target].last() != Some(&i)
                {
                    dependents[target].push(i);
                }
            }
        }
        // Transposing in stage order gives ordered adjacency lists without sorting.
        let mut needs = vec![Vec::new(); stages.len()];
        for (target, dependents) in dependents.iter().enumerate() {
            for &i in dependents {
                needs[i].push(target);
            }
        }
        let groups = cyclic_components(&needs, &dependents);
        let mut group_of = vec![None; stages.len()];
        for (group, members) in groups.iter().enumerate() {
            for &i in members {
                group_of[i] = Some(group);
            }
        }
        Self {
            stages,
            ids,
            needs,
            groups,
            group_of,
        }
    }

    fn is_waiting(&self, i: usize) -> bool {
        self.group_of[i].is_some()
            || self.needs[i]
                .iter()
                .any(|&t| !self.stages[t].status.is_finished())
    }

    fn waits_for(&self, i: usize) -> Vec<&'a Stage> {
        let mut waits = vec![false; self.stages.len()];
        for &target in &self.needs[i] {
            waits[target] = !self.stages[target].status.is_finished();
        }
        if let Some(group) = self.group_of[i] {
            for &member in &self.groups[group] {
                waits[member] = member != i;
            }
        }
        self.stages
            .iter()
            .zip(waits)
            .filter_map(|(s, waits)| waits.then_some(s))
            .collect()
    }
}

// Kosaraju's two passes. A frame in the first DFS remembers the remaining edges so
// finishing order is the same as with recursion, even when paths meet.
fn cyclic_components(needs: &[Vec<usize>], dependents: &[Vec<usize>]) -> Vec<Vec<usize>> {
    let mut seen = vec![false; needs.len()];
    let mut finished = Vec::with_capacity(needs.len());
    let mut frames = Vec::new();
    for root in 0..needs.len() {
        if seen[root] {
            continue;
        }
        seen[root] = true;
        frames.push((root, needs[root].iter()));
        while let Some((i, edges)) = frames.last_mut() {
            if let Some(&next) = edges.next() {
                if !seen[next] {
                    seen[next] = true;
                    frames.push((next, needs[next].iter()));
                }
            } else {
                finished.push(*i);
                frames.pop();
            }
        }
    }
    let mut component = vec![None; needs.len()];
    let mut stack = Vec::new();
    for root in finished.into_iter().rev() {
        if component[root].is_some() {
            continue;
        }
        component[root] = Some(root);
        stack.push(root);
        while let Some(i) = stack.pop() {
            for &next in &dependents[i] {
                if component[next].is_none() {
                    component[next] = Some(root);
                    stack.push(next);
                }
            }
        }
    }
    // Bucket by component, in first-member order rather than DFS order.
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let mut bucket = vec![None; needs.len()];
    for (i, root) in component.into_iter().enumerate() {
        if let Some(root) = root {
            let group = *bucket[root].get_or_insert_with(|| {
                groups.push(Vec::new());
                groups.len() - 1
            });
            groups[group].push(i);
        }
    }
    groups.retain(|members| members.len() > 1);
    groups
}

/// Prerequisite ids after resolving them against the stage list.
pub fn effective_needs<'a>(todo: &'a Todo, stage: &str) -> Vec<&'a str> {
    let graph = StageGraph::new(&todo.stages);
    let Some(&i) = graph.ids.get(stage) else {
        return Vec::new();
    };
    graph.needs[i]
        .iter()
        .map(|&t| todo.stages[t].id.as_str())
        .collect()
}
/// Unfinished prerequisites and other stages in the same cycle group.
pub fn waiting_for<'a>(todo: &'a Todo, stage: &str) -> Vec<&'a Stage> {
    let graph = StageGraph::new(&todo.stages);
    graph
        .ids
        .get(stage)
        .map(|&i| graph.waits_for(i))
        .unwrap_or_default()
}
/// Cyclic groups of stages, indexed in list order.
pub fn cycle_groups(todo: &Todo) -> Vec<Vec<usize>> {
    StageGraph::new(&todo.stages).groups
}

/// Selects the next physical row and, if requested, reports its fallback waits.
pub(super) fn next_stage<'a>(
    stages: &'a [Stage],
    mut waits: Option<&mut Vec<&'a Stage>>,
) -> Option<&'a Stage> {
    if let Some(out) = waits.as_mut() {
        out.clear();
    }
    let (first_index, first) = stages
        .iter()
        .enumerate()
        .find(|(_, s)| !s.status.is_finished())?;
    if first.needs.is_empty() {
        return Some(first);
    }
    let graph = StageGraph::new(stages);
    if let Some((_, ready)) = stages
        .iter()
        .enumerate()
        .skip(first_index)
        .find(|(i, s)| !s.status.is_finished() && !graph.is_waiting(*i))
    {
        return Some(ready);
    }
    if let Some(out) = waits {
        *out = graph.waits_for(first_index);
    }
    Some(first)
}

#[test]
fn next_stage_waits_belong_to_the_selected_row_even_with_duplicate_ids() {
    use StageStatus::{Done, NotStarted};

    let stage = |id: &str, status, needs: &[&str]| Stage {
        id: id.into(),
        status,
        needs: needs.iter().map(|&id| id.into()).collect(),
        ..Stage::new(id)
    };
    let ready = vec![
        stage("shared", Done, &["gate"]),
        stage("shared", NotStarted, &["done01"]),
        stage("gate", NotStarted, &[]),
        stage("done01", Done, &[]),
    ];
    let fallback = vec![
        stage("shared", Done, &[]),
        stage("shared", NotStarted, &["gate"]),
        stage("gate", NotStarted, &["other"]),
        stage("other", NotStarted, &["gate"]),
    ];
    for (stages, all_wait) in [(ready, false), (fallback, true)] {
        let todo = Todo::new(None, stages);
        let mut waits = vec![&todo.stages[0]];
        let selected = next_stage(&todo.stages, Some(&mut waits));
        assert_eq!(selected, Some(&todo.stages[1]));
        assert_eq!(selected, todo.next_stage());
        let gate = vec![&todo.stages[2]];
        let named = waiting_for(&todo, "shared");
        if all_wait {
            assert_eq!(waits, gate);
            assert!(named.is_empty());
        } else {
            assert!(waits.is_empty());
            assert_eq!(named, gate);
        }
    }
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
    let graph = StageGraph::new(&todo.stages);
    let mut problems = Vec::new();
    for (i, stage) in todo.stages.iter().enumerate() {
        let mut seen = HashSet::new();
        for need in &stage.needs {
            if !seen.insert(need) {
                problems.push(Diagnostic::RepeatedNeed {
                    stage: stage.id.clone(),
                    need: need.clone(),
                });
            } else if need == &stage.id {
                problems.push(Diagnostic::SelfNeed {
                    stage: stage.id.clone(),
                });
            } else if !graph.ids.contains_key(need.as_str()) {
                problems.push(Diagnostic::DanglingNeed {
                    stage: stage.id.clone(),
                    need: need.clone(),
                });
            }
        }
        if stage.needs.len() > MAX_STAGE_NEEDS {
            problems.push(Diagnostic::TooManyNeeds {
                stage: stage.id.clone(),
                count: stage.needs.len(),
            });
        }
        if stage.status != StageStatus::NotStarted && graph.is_waiting(i) {
            problems.push(Diagnostic::StartedWhileWaiting {
                stage: stage.id.clone(),
            });
        }
    }
    for group in graph.groups {
        problems.push(Diagnostic::Cycle {
            stages: group.iter().map(|&i| todo.stages[i].id.clone()).collect(),
        });
    }
    problems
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
    let before = old.map_or(&[][..], |todo| todo.stages.as_slice());
    let old_ids = stage_ids(before);
    let graph = StageGraph::new(&new.stages);
    for (i, stage) in new.stages.iter().enumerate() {
        // A duplicated id still denotes only its first stage. Item validation owns
        // the refusal for the duplicate itself.
        if graph.ids[stage.id.as_str()] != i {
            continue;
        }
        let previous = old_ids.get(stage.id.as_str()).map(|&p| &before[p]);
        if stage.status != StageStatus::NotStarted
            && previous.map(|s| s.status) != Some(stage.status)
            && graph.is_waiting(i)
        {
            return Err(Refusal::Waiting {
                stage: stage.id.clone(),
                waits_for: graph.waits_for(i).iter().map(|s| s.id.clone()).collect(),
            });
        }
        let old_needs = previous.map_or(&[][..], |s| s.needs.as_slice());
        if old_needs == stage.needs {
            continue;
        }
        let existing: HashSet<_> = old_needs.iter().collect();
        let mut distinct = HashSet::new();
        for need in &stage.needs {
            distinct.insert(need);
            if !existing.contains(need)
                && (need == &stage.id || !graph.ids.contains_key(need.as_str()))
            {
                return Err(Refusal::UnknownNeed {
                    stage: stage.id.clone(),
                    need: need.clone(),
                });
            }
        }
        if distinct.len() > MAX_STAGE_NEEDS && distinct.len() > existing.len() {
            return Err(Refusal::TooManyNeeds {
                stage: stage.id.clone(),
            });
        }
        if let Some(group) = graph.group_of[i] {
            for &target in &graph.needs[i] {
                if graph.group_of[target] == Some(group)
                    && !existing.contains(&new.stages[target].id)
                {
                    return Err(Refusal::Cycle {
                        stages: cycle_witness(&graph, i, target),
                    });
                }
            }
        }
    }
    Ok(())
}

// The edge from source to target is in an SCC, so BFS from target reaches source.
fn cycle_witness(graph: &StageGraph<'_>, source: usize, target: usize) -> Vec<String> {
    let mut parents = vec![None; graph.stages.len()];
    parents[target] = Some(target);
    let mut queue = VecDeque::from([target]);
    while let Some(i) = queue.pop_front() {
        if i == source {
            break;
        }
        for &next in &graph.needs[i] {
            if parents[next].is_none() {
                parents[next] = Some(i);
                queue.push_back(next);
            }
        }
    }
    let mut chain = vec![graph.stages[source].id.clone()];
    let mut node = source;
    while let Some(parent) = parents[node] {
        if node == target {
            break;
        }
        chain.push(graph.stages[parent].id.clone());
        node = parent;
    }
    chain.push(graph.stages[source].id.clone());
    chain.reverse();
    chain
}
/// The direct todo neighbours of an item, borrowed from the index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackerLinks<'a> {
    pub parent: Option<&'a Entry>,
    /// The visible prefix of children in tree order.
    pub children: Vec<&'a Entry>,
    /// All child todos, including those beyond the visible prefix.
    pub child_count: usize,
}
/// Projects direct neighbours with a todo summary from the supplied index.
pub fn tracker_links<'a>(index: &'a Index, item: &ItemId) -> TrackerLinks<'a> {
    todo!()
}
/// Stage dependencies and item relations arranged in layers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    pub layers: Vec<Vec<Node>>,
    pub edges: Vec<Edge>,
    /// Directed relation edges, separate from prerequisite edges.
    pub link_edges: Vec<(Node, Node)>,
}
/// A stage, a bend or a target on the item's relation tracker.
#[derive(Debug, Clone, PartialEq, Eq, Copy, Hash)]
pub enum Node {
    Stage(usize),
    Bend(usize),
    Child(usize),
    MoreChildren(usize),
    Here,
    Parent,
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
/// Lays out the stages and direct relations within the total node bound.
pub fn layout(stages: &[Stage], has_parent: bool, child_count: usize) -> Option<Layout> {
    todo!()
}
