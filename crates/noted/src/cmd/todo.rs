//! `noted todo`: `ls`, `set`, `tick`, `cancel`, `reopen`.

use super::items::{entry, row};
use crate::{
    Context, ascii,
    cli::{self, TodoCommand},
    resolve,
};
use anyhow::Context as _;
use noted_core::{Expect, Stage, StageStatus, Todo, TodoFilter, ops};

fn stage<'a>(todo: &'a Todo, reference: Option<&str>) -> anyhow::Result<&'a Stage> {
    let Some(r) = reference else {
        return todo.next_stage().context("no unfinished stage");
    };
    if let Some(s) = todo.stage(r) {
        return Ok(s);
    }
    if let Ok(n) = r.parse::<usize>() {
        return n
            .checked_sub(1)
            .and_then(|i| todo.stages.get(i))
            .context("stage number out of range");
    }
    let prefix = r.to_lowercase();
    let mut matches = todo
        .stages
        .iter()
        .filter(|s| !prefix.is_empty() && s.name.to_lowercase().starts_with(&prefix));
    let first = matches.next().context("no matching stage")?;
    anyhow::ensure!(matches.next().is_none(), "ambiguous stage {r:?}");
    Ok(first)
}

/// `noted todo …`.
pub fn todo(ctx: &Context, args: &cli::TodoArgs) -> anyhow::Result<()> {
    let (reference, which, status) = match &args.command {
        TodoCommand::Ls { view, tag, json } => {
            let (store, index) = ctx.store_and_index()?;
            let filter = TodoFilter {
                view: (*view).into(),
                tag: tag.clone(),
                ..Default::default()
            };
            let entries = index
                .todos(&filter)
                .into_iter()
                .map(|id| entry(&index, id))
                .collect::<anyhow::Result<Vec<_>>>()?;
            if *json {
                return crate::json(&entries);
            }
            let ascii = ascii(&store)?;
            for e in entries {
                if let Some(t) = &e.todo {
                    println!(
                        "{}  {}  {}  {}",
                        row(e, e.progress, ascii),
                        t.current_stage.as_deref().unwrap_or(""),
                        t.due.map(|d| d.to_string()).unwrap_or_default(),
                        e.tags.join(", ")
                    );
                }
            }
            return Ok(());
        }
        TodoCommand::Needs { .. } | TodoCommand::Note { .. } => {
            return Err(crate::not_implemented());
        }
        TodoCommand::Set {
            item,
            stage,
            status,
        } => (item, Some(stage.as_str()), (*status).into()),
        TodoCommand::Tick { item, stage } => (item, stage.as_deref(), StageStatus::Done),
        TodoCommand::Cancel { item } | TodoCommand::Reopen { item } => {
            let (store, index) = ctx.store_and_index()?;
            let id = resolve(&index, item)?;
            ops::set_cancelled(
                &store,
                &id,
                matches!(args.command, TodoCommand::Cancel { .. }),
                Expect::Hash(entry(&index, id)?.hash),
                &ctx.actor(&store)?,
            )?;
            return Ok(());
        }
    };
    let (store, index) = ctx.store_and_index()?;
    let id = resolve(&index, reference)?;
    let (item, hash) = ops::load_item(&store, &id)?;
    let s = stage(item.todo.as_ref().context("item is not a todo")?, which)?;
    ops::set_stage(
        &store,
        &id,
        &s.id,
        status,
        Expect::Hash(hash),
        &ctx.actor(&store)?,
    )?;
    Ok(())
}
