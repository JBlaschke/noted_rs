//! `noted doctor`.

use crate::{Context, cli};
use noted_core::{
    DocPath, Index,
    graph::{self, Diagnostic},
    ops,
};

fn describe(problem: Diagnostic) -> String {
    match problem {
        Diagnostic::DanglingNeed { stage, need } => {
            format!("stage {stage} has dangling need {need}")
        }
        Diagnostic::SelfNeed { stage } => format!("stage {stage} needs itself"),
        Diagnostic::RepeatedNeed { stage, need } => format!("stage {stage} repeats need {need}"),
        Diagnostic::TooManyNeeds { stage, count } => {
            format!("stage {stage} has too many needs ({count})")
        }
        Diagnostic::Cycle { stages } => format!("stage cycle: {}", stages.join(", ")),
        Diagnostic::StartedWhileWaiting { stage } => format!("stage {stage} started while waiting"),
    }
}

/// `noted doctor [--fix]`: validates the store, rebuilds caches, reports lost items; fails when it found a problem.
pub fn doctor(ctx: &Context, args: &cli::DoctorArgs) -> anyhow::Result<()> {
    let store = ctx.store()?;
    let config = store.config()?;
    if !args.json {
        if config.schema == 2 {
            println!("schema 2: this store needs noted 1.2 or later");
        } else {
            println!("schema {}", config.schema);
        }
    }
    store.reconcile()?;
    let index = Index::build(&store)?;
    let mut problems = Vec::new();
    let mut repairs = Vec::new();
    for u in index.unreadable() {
        problems.push(format!("{}: {}", u.path, u.error));
    }
    for id in index.lost() {
        let reason = if index
            .get(id)
            .and_then(|e| e.parent)
            .is_some_and(|p| index.get(&p).is_some())
        {
            "parent cycle"
        } else {
            "missing parent"
        };
        problems.push(format!("{id}: {reason}"));
    }
    for e in index.entries() {
        let (item, hash) = ops::load_item(&store, &e.id)?;
        let issues = item.validate();
        let path = DocPath::item(&e.id);
        let before = problems.len();
        if let Some(todo) = &item.todo {
            for problem in graph::diagnose(todo) {
                problems.push(format!("{path}: {}", describe(problem)));
            }
            let columns: Vec<_> = config
                .board
                .columns
                .iter()
                .filter(|c| item.tags.contains(c))
                .map(String::as_str)
                .collect();
            if columns.len() > 1 {
                problems.push(format!(
                    "{path}: multiple column labels: {}",
                    columns.join(", ")
                ));
            }
        }
        if args.fix
            && problems.len() == before
            && !issues.is_empty()
            && issues.iter().all(|p| p.key == "todo.state")
        {
            repairs.push((e.id, hash));
        }
        for p in issues {
            problems.push(format!("{path}: {}: {}", p.key, p.message));
        }
    }
    for (path, _) in store.list()? {
        if let Some(slug) = path.workflow_slug()
            && let Err(error) = ops::load_workflow(&store, slug)
        {
            problems.push(error.to_string());
        }
    }
    let inconsistent = store.inconsistent_docs()?;
    for (path, _) in &inconsistent {
        problems.push(format!("{path} needs schema 2 and noted.toml says 1"));
    }
    if args.fix && !inconsistent.is_empty() {
        ops::raise_schema(&store, &ctx.actor(&store)?)?;
    }
    for (id, hash) in repairs {
        ops::update_item(
            &store,
            &id,
            Default::default(),
            noted_core::Expect::Hash(hash),
            &ctx.actor(&store)?,
        )?;
    }
    if args.json {
        crate::json(&problems)?;
    } else {
        for p in &problems {
            println!("{p}");
        }
        if problems.is_empty() {
            println!("no problems found");
        }
    }
    anyhow::ensure!(problems.is_empty(), "found {} problems", problems.len());
    Ok(())
}
