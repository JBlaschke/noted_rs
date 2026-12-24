//! Todo listings, stage edits and state changes.

use super::items::{entry, row};
use crate::{
    Context, ascii,
    cli::{self, TodoCommand, TodoStageCommand},
    resolve,
};
use anyhow::Context as _;
use noted_core::{Expect, StageStatus, Store, TodoFilter, ops};

pub(super) fn stage_row<'a>(
    rows: impl Iterator<Item = (Option<&'a str>, &'a str)> + Clone,
    r: &str,
) -> anyhow::Result<usize> {
    if let Some(i) = rows.clone().position(|(id, _)| id == Some(r)) {
        return Ok(i);
    }
    if let Ok(n) = r.parse::<usize>() {
        return n
            .checked_sub(1)
            .filter(|i| *i < rows.count())
            .context("stage number out of range");
    }
    let prefix = r.to_lowercase();
    let mut matches = rows
        .enumerate()
        .filter(|(_, (_, name))| !prefix.is_empty() && name.to_lowercase().starts_with(&prefix));
    let (first, _) = matches.next().context("no matching stage")?;
    anyhow::ensure!(matches.next().is_none(), "ambiguous stage {r:?}");
    Ok(first)
}

pub(super) fn stage_text(
    store: &Store,
    current: Option<&str>,
    text: Option<&str>,
    mut save: impl FnMut(Option<String>) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    let mut submit = |text: &str| save((!text.is_empty()).then(|| text.to_owned()));
    match text {
        Some(text) => submit(text),
        None => crate::edit_draft(
            store,
            current.unwrap_or_default().as_bytes(),
            "stage.md",
            |draft| submit(std::str::from_utf8(draft)?),
        ),
    }
}

/// `noted todo stage …`: one `edit_stages` call on the hash read first.
fn edit_todo_stage(ctx: &Context, command: &TodoStageCommand) -> anyhow::Result<()> {
    let (TodoStageCommand::Add { item, .. }
    | TodoStageCommand::Rename { item, .. }
    | TodoStageCommand::Mv { item, .. }
    | TodoStageCommand::Rm { item, .. }) = command;
    let (store, index) = ctx.store_and_index()?;
    let id = resolve(&index, item)?;
    let (before, hash) = ops::load_item(&store, &id)?;
    let todo = before.todo.as_ref().context("item is not a todo")?;
    let stage_id = |r: &str| -> anyhow::Result<String> {
        let rows = todo
            .stages
            .iter()
            .map(|s| (Some(s.id.as_str()), s.name.as_str()));
        Ok(todo.stages[stage_row(rows, r)?].id.clone())
    };
    let mut added = None;
    let edit = match command {
        TodoStageCommand::Add { name, after, .. } => {
            let name = name.trim().to_owned();
            added = Some(name.clone());
            ops::StagesEdit::Add {
                name,
                after: after.as_deref().map(stage_id).transpose()?,
            }
        }
        TodoStageCommand::Rename { stage, name, .. } => ops::StagesEdit::Rename {
            stage: stage_id(stage)?,
            name: name.trim().to_owned(),
        },
        TodoStageCommand::Mv { stage, to, .. } => ops::StagesEdit::Move {
            stage: stage_id(stage)?,
            to: to
                .checked_sub(1)
                .filter(|i| *i < todo.stages.len())
                .with_context(|| {
                    format!(
                        "place {to} is out of range: the todo has {} stages",
                        todo.stages.len()
                    )
                })?,
        },
        TodoStageCommand::Rm { stage, .. } => ops::StagesEdit::Remove {
            stage: stage_id(stage)?,
        },
    };
    ops::edit_stages(&store, &id, edit, Expect::Hash(hash), &ctx.actor(&store)?)?;
    if let Some(name) = added {
        let (after, _) = ops::load_item(&store, &id)?;
        let new = after
            .todo
            .iter()
            .flat_map(|t| &t.stages)
            .find(|s| s.name == name && todo.stages.iter().all(|old| old.id != s.id))
            .context("the stage was added, but the item changed before its id could be read")?;
        println!("added {}: {}", new.id, new.name);
    }
    Ok(())
}

/// `noted todo …`.
pub fn todo(ctx: &Context, args: &cli::TodoArgs) -> anyhow::Result<()> {
    let (reference, which) = match &args.command {
        TodoCommand::Stage { command } => return edit_todo_stage(ctx, command),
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
                        "{}  {}{}  {}  {}",
                        row(e, e.progress, ascii),
                        t.current_stage.as_deref().unwrap_or(""),
                        if t.waits_for.is_empty() {
                            String::new()
                        } else {
                            format!(" (waits for {})", t.waits_for.join(" and "))
                        },
                        t.due.map(|d| d.to_string()).unwrap_or_default(),
                        e.tags.join(", ")
                    );
                }
            }
            return Ok(());
        }
        TodoCommand::Needs { item, stage, .. }
        | TodoCommand::Note { item, stage, .. }
        | TodoCommand::Set { item, stage, .. } => (item, Some(stage.as_str())),
        TodoCommand::Tick { item, stage } => (item, stage.as_deref()),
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
    let todo = item.todo.as_ref().context("item is not a todo")?;
    let stage = |r: &str| {
        stage_row(
            todo.stages
                .iter()
                .map(|s| (Some(s.id.as_str()), s.name.as_str())),
            r,
        )
        .map(|i| &todo.stages[i])
    };
    let s = match which {
        Some(r) => stage(r)?,
        None => todo.next_stage().context("no unfinished stage")?,
    };
    let actor = ctx.actor(&store)?;
    let edit = |op| -> anyhow::Result<()> {
        match ops::edit_stages(&store, &id, op, Expect::Hash(hash), &actor) {
            Err(ops::OpError::StageCycle { stages }) => anyhow::bail!(
                "stage {} would close a cycle: {}",
                s.name,
                stages.join(", ")
            ),
            result => {
                result?;
                Ok(())
            }
        }
    };
    let status = match &args.command {
        TodoCommand::Needs { needed, .. } => {
            let needs = needed
                .iter()
                .map(|r| Ok(stage(r)?.id.clone()))
                .collect::<anyhow::Result<Vec<_>>>()?;
            anyhow::ensure!(
                !needs.contains(&s.id),
                "stage {} cannot need itself",
                s.name
            );
            return edit(ops::StagesEdit::SetNeeds {
                stage: s.id.clone(),
                needs,
            });
        }
        TodoCommand::Note { text, .. } => {
            return stage_text(&store, s.note.as_deref(), text.as_deref(), |note| {
                edit(ops::StagesEdit::SetNote {
                    stage: s.id.clone(),
                    note,
                })
            });
        }
        TodoCommand::Set { status, .. } => (*status).into(),
        TodoCommand::Tick { .. } => StageStatus::Done,
        _ => unreachable!("listing and cancellation handled above"),
    };
    if status != StageStatus::NotStarted && s.status == status {
        // The transition check in the op permits an unchanged status on a damaged row.
        let waits = noted_core::graph::waiting_for(todo, &s.id);
        if !waits.is_empty() {
            return Err(ops::OpError::Waiting {
                stage: s.name.clone(),
                waits_for: waits.iter().map(|s| s.name.clone()).collect(),
            }
            .into());
        }
    }
    ops::set_stage(&store, &id, &s.id, status, Expect::Hash(hash), &actor)?;
    Ok(())
}
