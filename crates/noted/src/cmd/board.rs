//! Board commands.

use super::items::entry;
use crate::{
    Context,
    cli::{BoardArgs, BoardCommand},
    resolve,
};
use noted_core::{
    DocKind, Expect, Index, TodoState,
    ops::{self, CardSlot},
};
use serde_json::json;

/// `noted board`.
pub fn board(ctx: &Context, args: &BoardArgs) -> anyhow::Result<()> {
    let store = ctx.store()?;
    match &args.command {
        None => {
            let config = store.config()?;
            let index = Index::build(&store)?;
            let board = index.board(&config.board.columns);
            if args.json {
                let columns: Vec<_> = board
                    .columns
                    .iter()
                    .map(|c| json!({"label": c.label, "open": c.open, "closed": c.closed}))
                    .collect();
                return crate::json(&json!({"columns":columns}));
            }
            for c in board.columns {
                println!(
                    "{} ({})",
                    c.label.as_deref().unwrap_or("Unsorted"),
                    c.open.len()
                );
                for id in c.open {
                    let e = entry(&index, id)?;
                    println!(
                        "  {:.10}  {}  {}/{}",
                        id.to_string(),
                        e.title,
                        e.progress.done,
                        e.progress.total
                    );
                }
                if !c.closed.is_empty() {
                    println!("  Closed ({})", c.closed.len());
                    for id in c.closed {
                        let e = entry(&index, id)?;
                        if let Some(todo) = &e.todo {
                            println!("    {:.10}  {}  {}", id.to_string(), e.title, todo.state);
                        }
                    }
                }
            }
        }
        Some(BoardCommand::Init) => {
            let (_, hash) = ops::load_config(&store)?;
            let changes = ops::board_init(&store, &hash, &ctx.actor(&store)?)?;
            println!(
                "{} todos sorted in",
                changes
                    .iter()
                    .filter(|c| c.path.kind() == DocKind::Item)
                    .count()
            );
        }
        Some(BoardCommand::Columns { labels }) => {
            let (config, hash) = ops::load_config(&store)?;
            if labels.is_empty() {
                for column in config.board.columns {
                    println!("{column}");
                }
            } else {
                ops::set_columns(&store, labels, Expect::Hash(hash), &ctx.actor(&store)?)?;
            }
        }
        Some(BoardCommand::Mv {
            item,
            column,
            top,
            before,
            after,
            ..
        }) => {
            let seq = store.plan_head()?;
            let index = Index::build(&store)?;
            let id = resolve(&index, item)?;
            let (card, hash) = ops::load_item(&store, &id)?;
            let (_, config) = ops::load_config(&store)?;
            let slot = if card
                .todo
                .as_ref()
                .is_some_and(|t| t.derived_state() != TodoState::Open)
            {
                CardSlot::End
            } else if let Some(r) = before {
                CardSlot::Before(resolve(&index, r)?)
            } else if let Some(r) = after {
                CardSlot::After(resolve(&index, r)?)
            } else if *top {
                CardSlot::Top
            } else {
                CardSlot::End
            };
            ops::move_card(
                &store,
                &index,
                seq,
                &id,
                column.as_deref(),
                slot,
                Expect::Hash(hash),
                &config,
                &ctx.actor(&store)?,
            )?;
        }
    }
    Ok(())
}
