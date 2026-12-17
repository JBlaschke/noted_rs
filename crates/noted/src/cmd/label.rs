//! Label commands.

use super::items::entry;
use crate::{
    Context,
    cli::{LabelArgs, LabelCommand},
    resolve,
};
use noted_core::{DocKind, Expect, ops};
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Serialize)]
struct LabelRow {
    name: String,
    color: Option<noted_core::Color>,
    description: Option<String>,
    items: usize,
    todos: usize,
    column: bool,
}

/// `noted label`.
pub fn label(ctx: &Context, args: &LabelArgs) -> anyhow::Result<()> {
    match &args.command {
        LabelCommand::Ls { json } => {
            let (store, index) = ctx.store_and_index()?;
            let mut config = store.config()?;
            let mut counts: BTreeMap<_, _> = index
                .labels()
                .into_iter()
                .map(|u| (u.name, (u.items, u.todos)))
                .collect();
            for name in config.labels.keys() {
                counts.entry(name.clone()).or_default();
            }
            let rows: Vec<_> = counts
                .into_iter()
                .map(|(name, (items, todos))| {
                    let def = config.labels.remove(&name).unwrap_or_default();
                    let column = config.board.columns.contains(&name);
                    LabelRow {
                        name,
                        items,
                        todos,
                        color: def.color,
                        description: def.description,
                        column,
                    }
                })
                .collect();
            if *json {
                return crate::json(&rows);
            }
            for r in rows {
                println!(
                    "{}\t{}\t{}\t{}\t{}\t{}",
                    r.name,
                    r.color.map(|c| c.to_string()).as_deref().unwrap_or("-"),
                    r.items,
                    r.todos,
                    if r.column { "column" } else { "" },
                    r.description.as_deref().unwrap_or("")
                );
            }
        }
        LabelCommand::Add(change) | LabelCommand::Remove(change) => {
            let (store, index) = ctx.store_and_index()?;
            let id = resolve(&index, &change.item)?;
            let hash = entry(&index, id)?.hash;
            let (add, remove): (&[String], &[String]) =
                if matches!(args.command, LabelCommand::Add(_)) {
                    (&change.labels, &[])
                } else {
                    (&[], &change.labels)
                };
            ops::set_labels(
                &store,
                &id,
                add,
                remove,
                Expect::Hash(hash),
                &ctx.actor(&store)?,
            )?;
        }
        LabelCommand::Define {
            name,
            color,
            description,
        } => {
            let store = ctx.store()?;
            let (mut config, hash) = ops::load_config(&store)?;
            let mut def = config.labels.remove(name).unwrap_or_default();
            if let Some(c) = color {
                def.color = if c == "none" { None } else { Some(c.parse()?) };
            }
            if description.is_some() {
                def.description.clone_from(description);
            }
            ops::define_label(&store, name, def, Expect::Hash(hash), &ctx.actor(&store)?)?;
        }
        LabelCommand::Rename { old: name, .. } | LabelCommand::Delete { name } => {
            let store = ctx.store()?;
            let (_, hash) = ops::load_config(&store)?;
            let actor = ctx.actor(&store)?;
            let changes = if let LabelCommand::Rename { new, .. } = &args.command {
                match ops::rename_label(&store, name, new, &hash, &actor) {
                    Err(ops::OpError::LabelExists(target)) => {
                        anyhow::bail!("label {target} exists")
                    }
                    result => result?,
                }
            } else {
                ops::delete_label(&store, name, &hash, &actor)?
            };
            println!(
                "{} items changed",
                changes
                    .iter()
                    .filter(|c| c.path.kind() == DocKind::Item)
                    .count()
            );
        }
    }
    Ok(())
}
