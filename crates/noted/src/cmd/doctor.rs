//! `noted doctor`.

use crate::{Context, cli};
use noted_core::{DocPath, Index, ops};

/// `noted doctor [--fix]`: validates the store, rebuilds caches, reports lost items; fails when it found a problem.
pub fn doctor(ctx: &Context, args: &cli::DoctorArgs) -> anyhow::Result<()> {
    let store = ctx.store()?;
    store.reconcile()?;
    let index = Index::build(&store)?;
    let mut problems = Vec::new();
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
        if args.fix && !issues.is_empty() && issues.iter().all(|p| p.key == "todo.state") {
            ops::update_item(
                &store,
                &e.id,
                Default::default(),
                noted_core::Expect::Hash(hash),
                &ctx.actor(&store)?,
            )?;
        }
        for p in issues {
            problems.push(format!(
                "{}: {}: {}",
                DocPath::item(&e.id),
                p.key,
                p.message
            ));
        }
    }
    for (path, _) in store.list()? {
        if let Some(slug) = path.workflow_slug() {
            if let Err(error) = ops::load_workflow(&store, slug) {
                problems.push(error.to_string());
            }
        }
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
