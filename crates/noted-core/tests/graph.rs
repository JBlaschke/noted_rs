use StageStatus::*;
use noted_core::graph::{cycle_groups, effective_needs, waiting_for};
use noted_core::{Progress, Stage, StageStatus, Todo, TodoState};

fn stage(id: &str, status: StageStatus, needs: &[&str]) -> Stage {
    Stage {
        id: id.into(),
        name: id.into(),
        status,
        needs: needs.iter().map(|&s| s.into()).collect(),
        note: None,
        updated: None,
        extra: Default::default(),
    }
}

fn waits<'a>(todo: &'a Todo, id: &str) -> Vec<&'a str> {
    waiting_for(todo, id)
        .into_iter()
        .map(|s| s.id.as_str())
        .collect()
}

#[test]
fn diamond_and_separate_chain_use_stage_order_and_direct_needs() {
    let todo = Todo::new(
        None,
        vec![
            stage("join", NotStarted, &["a", "z", "a"]),
            stage("z", InProgress, &["root"]),
            stage("a", Blocked, &["root"]),
            stage("root", Skipped, &[]),
            stage("leaf", NotStarted, &["else"]),
            stage("else", NotStarted, &[]),
        ],
    );
    assert_eq!(effective_needs(&todo, "join"), ["z", "a"]);
    assert_eq!(waits(&todo, "join"), ["z", "a"]);
    assert_eq!(waits(&todo, "leaf"), ["else"]);
    assert!(!todo.is_waiting("z"));
    assert_eq!(todo.next_stage(), todo.stage("z"));
    assert!(cycle_groups(&todo).is_empty());
}

#[test]
fn overlapping_and_disjoint_cycles_include_finished_indirect_members() {
    let todo = Todo::new(
        None,
        vec![
            stage("a", Done, &["b", "extra"]),
            stage("x", NotStarted, &["y"]),
            stage("extra", Blocked, &[]),
            stage("c", Skipped, &["b"]),
            stage("y", NotStarted, &["x"]),
            stage("b", Done, &["c", "a"]),
        ],
    );
    assert_eq!(cycle_groups(&todo), [vec![0, 3, 5], vec![1, 4]]);
    assert_eq!(waits(&todo, "a"), ["extra", "c", "b"]);
    assert_eq!(waits(&todo, "b"), ["a", "c"]);
    assert_eq!(waits(&todo, "x"), ["y"]);
    assert_eq!(todo.next_stage(), todo.stage("extra"));
    assert!(todo.is_blocked());
    assert!(!todo.is_active());
    assert_eq!(
        todo.progress(),
        Progress {
            done: 3,
            total: 6,
            in_progress: 0,
            blocked: 1
        }
    );
    assert_eq!(todo.derived_state(), TodoState::Open);
}

#[test]
fn ids_are_opaque_and_resolve_to_the_first_stage() {
    let id = " /☃\0";
    let todo = Todo::new(
        None,
        vec![
            stage(id, Done, &[]),
            stage(id, Blocked, &["?"]),
            stage("?", NotStarted, &[id, "?", "", id]),
        ],
    );
    assert_eq!(effective_needs(&todo, "?"), [id]);
    assert!(effective_needs(&todo, id).is_empty());
    assert!(!todo.is_waiting("?"));
    assert!(cycle_groups(&todo).is_empty());
    for t in [todo, Todo::new(None, vec![])] {
        assert!(effective_needs(&t, "absent").is_empty());
        assert!(waiting_for(&t, "absent").is_empty());
    }
}

#[test]
fn long_chain_uses_no_recursive_graph_walk() {
    let mut stages: Vec<_> = (0..5000)
        .map(|i| stage(&i.to_string(), NotStarted, &[]))
        .collect();
    for (i, s) in stages.iter_mut().take(4999).enumerate() {
        s.needs.push((i + 1).to_string());
    }
    let mut todo = Todo::new(None, stages);
    assert!(cycle_groups(&todo).is_empty());
    todo.stages[4999].needs.push("0".into());
    assert_eq!(cycle_groups(&todo), [(0..5000).collect::<Vec<_>>()]);
}
