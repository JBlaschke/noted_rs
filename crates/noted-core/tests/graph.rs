use StageStatus::*;
use noted_core::graph::{
    Diagnostic, Refusal, check_change, cycle_groups, diagnose, effective_needs, waiting_for,
};
use noted_core::limits::MAX_STAGE_NEEDS;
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

#[test]
fn t3_damage_can_be_repaired_independently_and_in_sequence() {
    let (drain, reinstall, test) = ("s40001", "s40002", "s40003");
    let original = Todo::new(
        None,
        vec![
            Stage {
                name: "Drain".into(),
                ..stage(drain, Done, &["zzzzzz"])
            },
            Stage {
                name: "Reinstall".into(),
                ..stage(reinstall, InProgress, &[test])
            },
            Stage {
                name: "Test".into(),
                ..stage(test, NotStarted, &[reinstall])
            },
        ],
    );
    let dangling = Diagnostic::DanglingNeed {
        stage: drain.into(),
        need: "zzzzzz".into(),
    };
    let started = Diagnostic::StartedWhileWaiting {
        stage: reinstall.into(),
    };
    let cycle = Diagnostic::Cycle {
        stages: vec![reinstall.into(), test.into()],
    };
    assert_eq!(
        diagnose(&original),
        [dangling.clone(), started.clone(), cycle.clone()]
    );
    assert_eq!(original.next_stage(), original.stage(reinstall));
    assert!(original.is_active());
    assert!(!original.is_blocked());
    assert_eq!(
        original.progress(),
        Progress {
            done: 1,
            total: 3,
            in_progress: 1,
            blocked: 0
        }
    );
    let mut reordered = original.clone();
    reordered.stages.rotate_left(1);
    reordered.stages[1].name = "renamed".into();
    assert_eq!(check_change(Some(&original), &original), Ok(()));
    assert_eq!(check_change(Some(&original), &reordered), Ok(()));

    for order in [[0, 1, 2], [1, 2, 0], [2, 0, 1]] {
        let mut todo = original.clone();
        for repair in order {
            let mut new = todo.clone();
            match repair {
                0 => new.stages[0].needs.clear(),
                1 => new.stages[2].needs.clear(),
                _ => new.stages[1].status = NotStarted,
            }
            assert_eq!(check_change(Some(&todo), &new), Ok(()));
            let mut expected = Vec::new();
            if !new.stages[0].needs.is_empty() {
                expected.push(dangling.clone());
            }
            if new.stages[1].status == InProgress {
                expected.push(started.clone());
            }
            if !new.stages[2].needs.is_empty() {
                expected.push(cycle.clone());
            }
            assert_eq!(diagnose(&new), expected);
            todo = new;
        }
    }
    let mut other_edge = original.clone();
    other_edge.stages[1].needs.clear();
    assert_eq!(check_change(Some(&original), &other_edge), Ok(()));
    assert_eq!(diagnose(&other_edge), [dangling]);
}

#[test]
fn status_lock_uses_final_graph_on_create_edit_reset_and_reopen() {
    let original = Todo::new(
        None,
        vec![
            stage("use", NotStarted, &[]),
            stage("make", NotStarted, &[]),
        ],
    );
    for status in StageStatus::ALL {
        let mut new = original.clone();
        new.stages[0].needs.push("make".into());
        new.stages[0].status = status;
        let expected = if status == NotStarted {
            Ok(())
        } else {
            Err(Refusal::Waiting {
                stage: "use".into(),
                waits_for: vec!["make".into()],
            })
        };
        assert_eq!(check_change(None, &new), expected);
        assert_eq!(check_change(Some(&original), &new), expected);
        let only_prerequisite = Todo::new(None, vec![new.stages[1].clone()]);
        assert_eq!(check_change(Some(&only_prerequisite), &new), expected);
        let mut finished = new.clone();
        finished.stages[1].status = Done;
        assert_eq!(check_change(Some(&original), &finished), Ok(()));
        assert_eq!(check_change(Some(&finished), &new), Ok(()));
        assert!(new.is_waiting("use"));
        assert_eq!(new.stages[0].status, status);
        for other in StageStatus::ALL {
            let mut changed = new.clone();
            changed.stages[0].status = other;
            assert_eq!(
                check_change(Some(&new), &changed).is_ok(),
                other == status || other == NotStarted
            );
        }
    }
    let todo = Todo::new(
        None,
        vec![stage("x", Done, &["y"]), stage("y", Skipped, &["x"])],
    );
    assert_eq!(todo.state, TodoState::Done);
    assert_eq!(todo.next_stage(), None);
    assert_eq!(
        check_change(None, &todo),
        Err(Refusal::Waiting {
            stage: "x".into(),
            waits_for: vec!["y".into()]
        })
    );
}

#[test]
fn raw_needs_report_damage_without_normalizing_or_locking_old_bytes() {
    let mut todo = Todo::new(
        None,
        vec![
            stage("s", NotStarted, &["missing", "s", "missing", "p", "p"]),
            stage("p", Done, &[]),
        ],
    );
    let bad = Refusal::UnknownNeed {
        stage: "s".into(),
        need: "missing".into(),
    };
    assert_eq!(check_change(None, &todo), Err(bad));
    assert_eq!(
        diagnose(&todo),
        [
            Diagnostic::DanglingNeed {
                stage: "s".into(),
                need: "missing".into()
            },
            Diagnostic::SelfNeed { stage: "s".into() },
            Diagnostic::RepeatedNeed {
                stage: "s".into(),
                need: "missing".into()
            },
            Diagnostic::RepeatedNeed {
                stage: "s".into(),
                need: "p".into()
            },
        ]
    );
    let damaged = todo.clone();
    todo.stages[0].needs.retain(|s| s != "missing");
    assert_eq!(check_change(Some(&damaged), &todo), Ok(()));
    assert_eq!(
        check_change(None, &todo),
        Err(Refusal::UnknownNeed {
            stage: "s".into(),
            need: "s".into()
        })
    );
    // Another copy changes the raw diagnostic, not the set the lock compares.
    todo.stages[0].needs = vec!["p".into(); MAX_STAGE_NEEDS];
    assert_eq!(check_change(None, &todo), Ok(()));
    let mut over = todo.clone();
    over.stages[0].needs.push("p".into());
    let limit = Diagnostic::TooManyNeeds {
        stage: "s".into(),
        count: MAX_STAGE_NEEDS + 1,
    };
    assert_eq!(diagnose(&over).last(), Some(&limit));
    assert_eq!(effective_needs(&over, "s"), ["p"]);
    assert_eq!(check_change(Some(&todo), &over), Ok(()));
    assert_eq!(check_change(None, &over), Ok(()));
    assert_eq!(check_change(Some(&over), &over), Ok(()));
    assert_eq!(check_change(Some(&over), &todo), Ok(()));
    assert_eq!(over.stages[0].needs.len(), MAX_STAGE_NEEDS + 1);
}

#[test]
fn witness_is_shortest_then_list_order_for_first_new_closing_edge() {
    let old = Todo::new(
        None,
        vec![
            stage("oldA", NotStarted, &["oldB"]),
            stage("oldB", NotStarted, &["oldA"]),
            stage("source", NotStarted, &["irrelevant"]),
            stage("target", NotStarted, &["short2", "short1", "long"]),
            stage("long", NotStarted, &["detour"]),
            stage("short1", NotStarted, &["source"]),
            stage("short2", NotStarted, &["source"]),
            stage("detour", NotStarted, &["source"]),
            stage("other", NotStarted, &["source"]),
            stage("irrelevant", NotStarted, &[]),
        ],
    );
    let mut new = old.clone();
    new.stages[2]
        .needs
        .extend(["other".into(), "target".into()]);
    new.stages[9].needs.push("missing".into());
    assert_eq!(
        check_change(Some(&old), &new),
        Err(Refusal::Cycle {
            stages: ["source", "target", "short1", "source"]
                .map(String::from)
                .to_vec()
        })
    );
    new.stages.swap(0, 9);
    assert_eq!(
        check_change(Some(&old), &new),
        Err(Refusal::UnknownNeed {
            stage: "irrelevant".into(),
            need: "missing".into()
        })
    );
}

fn todo_with_known_needs(count: usize) -> Todo {
    let mut stages = vec![stage("use", NotStarted, &[])];
    for i in 0..count {
        let id = format!("need{i}");
        stages[0].needs.push(id.clone());
        stages.push(stage(&id, Done, &[]));
    }
    Todo::new(None, stages)
}

#[test]
fn distinct_over_limit_needs_can_be_kept_or_reduced() {
    let over = todo_with_known_needs(MAX_STAGE_NEEDS + 2);
    let mut fewer = over.clone();
    fewer.stages[0].needs.pop();
    assert_eq!(check_change(Some(&over), &fewer), Ok(()));
    assert_eq!(check_change(Some(&fewer), &fewer), Ok(()));
    let mut substituted = fewer.clone();
    substituted.stages[0].needs[0] = over.stages.last().unwrap().id.clone();
    assert_eq!(check_change(Some(&fewer), &substituted), Ok(()));
    let mut reordered = fewer.clone();
    reordered.stages[0].needs.reverse();
    assert_eq!(check_change(Some(&fewer), &reordered), Ok(()));
    assert_eq!(
        effective_needs(&fewer, "use"),
        effective_needs(&reordered, "use")
    );
    let limit = Err(Refusal::TooManyNeeds {
        stage: "use".into(),
    });
    assert_eq!(check_change(Some(&fewer), &over), limit);
    assert_eq!(check_change(None, &fewer), limit);
}

#[test]
fn growth_compares_distinct_ids_even_at_equal_raw_lengths() {
    let over = todo_with_known_needs(MAX_STAGE_NEEDS + 1);
    let mut at_limit = over.clone();
    at_limit.stages[0].needs.pop();
    let mut repeated = at_limit.clone();
    let first = repeated.stages[1].id.clone();
    repeated.stages[0].needs.push(first.clone());
    assert_eq!(check_change(None, &at_limit), Ok(()));
    assert_eq!(check_change(Some(&at_limit), &repeated), Ok(()));
    assert_eq!(
        effective_needs(&at_limit, "use"),
        effective_needs(&repeated, "use")
    );
    repeated.stages[0].needs.fill(first);
    let refusal = Err(Refusal::TooManyNeeds {
        stage: "use".into(),
    });
    assert_eq!(check_change(Some(&repeated), &over), refusal);
    assert_eq!(check_change(Some(&at_limit), &over), refusal);
    assert_eq!(check_change(None, &over), refusal);
}

#[test]
fn distinct_count_includes_retained_unresolved_and_self_ids() {
    for bad in ["absent", "use"] {
        let mut over = todo_with_known_needs(MAX_STAGE_NEEDS + 1);
        over.stages[0].needs[0] = bad.into();
        let mut at_limit = over.clone();
        at_limit.stages[0].needs.pop();
        assert_eq!(
            check_change(Some(&at_limit), &over),
            Err(Refusal::TooManyNeeds {
                stage: "use".into()
            })
        );
        let mut repaired = over.clone();
        repaired.stages[0].needs[0] = repaired.stages[1].id.clone();
        assert_eq!(check_change(Some(&over), &repaired), Ok(()));
        if bad == "absent" {
            let mut resolved = over.clone();
            resolved.stages.push(stage(bad, NotStarted, &[]));
            assert_eq!(check_change(Some(&over), &resolved), Ok(()));
            assert!(resolved.is_waiting("use"));
        }
    }
}

#[test]
fn all_three_stage_graph_edits_match_short_cycle_oracle() {
    let ids = ["z", "a", "q"];
    let edges = [(0, 1), (0, 2), (1, 0), (1, 2), (2, 0), (2, 1)];
    let todos: Vec<_> = (0..1 << edges.len())
        .map(|mask: usize| {
            let mut stages = ids.map(|id| stage(id, NotStarted, &[]));
            for (bit, &(s, t)) in edges.iter().enumerate().rev() {
                if mask & (1 << bit) != 0 {
                    stages[s].needs.push(ids[t].into());
                }
            }
            Todo::new(None, stages.into())
        })
        .collect();
    for old in &todos {
        for new in &todos {
            let has = |todo: &Todo, s: usize, t: usize| {
                todo.stages[s].needs.iter().any(|id| id == ids[t])
            };
            let witness = edges.iter().find_map(|&(s, t)| {
                if !has(new, s, t) || has(old, s, t) {
                    return None;
                }
                // With three stages the only possible simple return paths are direct
                // or through the single remaining vertex. No graph traversal needed.
                let middle = 3 - s - t;
                if has(new, t, s) {
                    Some(vec![ids[s], ids[t], ids[s]])
                } else if has(new, t, middle) && has(new, middle, s) {
                    Some(vec![ids[s], ids[t], ids[middle], ids[s]])
                } else {
                    None
                }
            });
            let expected = match witness {
                Some(path) => Err(Refusal::Cycle {
                    stages: path.into_iter().map(String::from).collect(),
                }),
                None => Ok(()),
            };
            assert_eq!(
                check_change(Some(old), new),
                expected,
                "old={old:?} new={new:?}"
            );
        }
    }
}
