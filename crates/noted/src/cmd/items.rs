//! The item commands: `add`, `ls`, `tree`, `show`, `edit`, `mv`, `rm`, `link`.

use crate::{Context, ascii, cli, edit_draft, json, resolve};
use anyhow::Context as _;
use noted_core::{
    DocPath, Entry, Expect, Index, ItemId, Kind, Progress, StageStatus, WorkState,
    ops::{self, DeleteMode, NewItem, NewResource, Placement},
    work_state,
};

pub(super) fn entry(index: &Index, id: ItemId) -> anyhow::Result<&Entry> {
    index
        .get(&id)
        .with_context(|| format!("item {id} not found"))
}

fn glyph(status: StageStatus, ascii: bool) -> &'static str {
    let pair = match status {
        StageStatus::NotStarted => ("○", "[ ]"),
        StageStatus::InProgress => ("◐", "[~]"),
        StageStatus::Blocked => ("⊘", "[!]"),
        StageStatus::Done => ("●", "[x]"),
        StageStatus::Skipped => ("⊖", "[-]"),
    };
    if ascii { pair.1 } else { pair.0 }
}

pub(super) fn row(e: &Entry, progress: Progress, ascii: bool) -> String {
    let icon = match work_state(e) {
        None => "-",
        Some(state) => glyph(
            match state {
                WorkState::Cancelled => StageStatus::Skipped,
                WorkState::Done => StageStatus::Done,
                WorkState::InProgress => StageStatus::InProgress,
                WorkState::Blocked => StageStatus::Blocked,
                WorkState::NotStarted => StageStatus::NotStarted,
            },
            ascii,
        ),
    };
    let mut line = format!("{icon} {} {}", e.id, e.title);
    if progress.total > 0 {
        let filled = (u64::from(progress.done) * 5 / u64::from(progress.total)) as usize;
        let (full, empty) = if ascii { ("#", ".") } else { ("▰", "▱") };
        line.push_str(&format!(
            " {}{} {}/{}",
            full.repeat(filled),
            empty.repeat(5 - filled),
            progress.done,
            progress.total
        ));
    }
    line
}

/// `noted add`: creates a note or a todo and prints its id.
pub fn add(ctx: &Context, args: &cli::AddArgs) -> anyhow::Result<()> {
    let (store, index) = ctx.store_and_index()?;
    let parent = args
        .parent
        .as_deref()
        .map(|r| resolve(&index, r))
        .transpose()?;
    let new = NewItem {
        kind: if args.todo || args.workflow.is_some() || args.own_stages {
            Kind::Todo
        } else {
            Kind::Note
        },
        title: args.title.clone(),
        place: Placement::Last(parent),
        tags: args.tags.clone(),
        workflow: args.workflow.clone(),
        own_stages: args.own_stages,
        ..Default::default()
    };
    println!(
        "{}",
        ops::create_item(&store, &index, new, &ctx.actor(&store)?)?.0
    );
    Ok(())
}

/// `noted ls [REF]`: the children of an item, or the root items.
pub fn ls(ctx: &Context, args: &cli::ListArgs) -> anyhow::Result<()> {
    list(ctx, args, false)
}

/// `noted tree [REF]`: the tree below an item with the progress glyphs of §9.
pub fn tree(ctx: &Context, args: &cli::ListArgs) -> anyhow::Result<()> {
    list(ctx, args, true)
}

fn list(ctx: &Context, args: &cli::ListArgs, recursive: bool) -> anyhow::Result<()> {
    let (store, index) = ctx.store_and_index()?;
    let root = args
        .item
        .as_deref()
        .map(|r| resolve(&index, r))
        .transpose()?;
    let roots = match &root {
        Some(id) if recursive => std::slice::from_ref(id),
        Some(id) => index.children(id),
        None => index.roots(),
    };
    let ascii = ascii(&store)?;
    let mut rows = Vec::new();
    for (lost, group) in [
        (false, roots),
        (
            true,
            if root.is_none() && recursive {
                index.lost()
            } else {
                &[]
            },
        ),
    ] {
        if lost && !group.is_empty() && !args.json {
            println!("Lost and found");
        }
        let mut stack: Vec<_> = group.iter().rev().map(|id| (*id, 0)).collect();
        while let Some((id, depth)) = stack.pop() {
            let e = entry(&index, id)?;
            let p = index.rollup(&id);
            if args.json {
                let mut value = serde_json::to_value(e)?;
                value["depth"] = depth.into();
                value["rollup"] = serde_json::to_value(p)?;
                rows.push(value);
            } else {
                let progress = if e.todo.is_some() { e.progress } else { p };
                let mut line = row(e, progress, ascii);
                if e.todo.is_some()
                    && !index.children(&id).is_empty()
                    && p.total > 0
                    && p != progress
                {
                    line.push_str(&format!(" (subtree {}/{})", p.done, p.total));
                }
                println!("{}{line}", "  ".repeat(depth));
            }
            if recursive {
                stack.extend(index.children(&id).iter().rev().map(|id| (*id, depth + 1)));
            }
        }
    }
    if args.json {
        json(&rows)?;
    }
    Ok(())
}

/// `noted show REF`: one item with its stages, body and resources.
pub fn show(ctx: &Context, args: &cli::ShowArgs) -> anyhow::Result<()> {
    let (store, index) = ctx.store_and_index()?;
    let id = resolve(&index, &args.item)?;
    let (mut item, _) = ops::load_item(&store, &id)?;
    if let Some(todo) = &mut item.todo {
        todo.state = todo.derived_state();
    }
    if args.json {
        let text = String::from_utf8(item.to_bytes())?;
        let (front, body) = noted_core::frontmatter::split(&text)?;
        let mut fields = toml::from_str::<toml::Table>(front)?;
        fields.insert("body".into(), body.into());
        let mut fields = serde_json::to_value(fields)?;
        if let Some(rows) = fields["resources"].as_array_mut() {
            for (row, resource) in rows.iter_mut().zip(&item.resources) {
                if let Some(blob) = resource.file {
                    let meta = store.blob_meta(&blob).ok().flatten();
                    row["media_type"] = meta.as_ref().map(|m| m.media_type.as_str()).into();
                    row["size"] = meta.as_ref().map(|m| m.size).into();
                }
            }
        }
        if let Some(todo) = &item.todo {
            fields["todo"]["rank"] = serde_json::to_value(&todo.rank)?;
            if let Some(rows) = fields["todo"]["stages"].as_array_mut() {
                for (row, stage) in rows.iter_mut().zip(&todo.stages) {
                    row["needs"] = serde_json::to_value(&stage.needs)?;
                    row["waiting"] = todo.is_waiting(&stage.id).into();
                }
            }
        }
        return json(&fields);
    }
    let ascii = ascii(&store)?;
    println!("{} {}", id, item.title);
    if let Some(todo) = item.todo {
        for stage in &todo.stages {
            let waiting = if todo.is_waiting(&stage.id) {
                " (waiting)"
            } else {
                ""
            };
            println!(
                "{} {} {}{waiting}",
                glyph(stage.status, ascii),
                stage.id,
                stage.name
            );
            if !stage.needs.is_empty() {
                let names: Vec<_> = stage
                    .needs
                    .iter()
                    .map(|id| todo.stage(id).map_or(id.as_str(), |s| s.name.as_str()))
                    .collect();
                println!("  needs: {}", names.join(", "));
            }
            if let Some(note) = &stage.note {
                for line in note.lines() {
                    println!("  {line}");
                }
            }
        }
    }
    println!("{}", item.body);
    for r in item.resources {
        let title = r.title.as_deref().unwrap_or("");
        if let Some(repo) = r.repository() {
            let clean = noted_git::clean_line;
            let mut line = format!(
                "{} repo {} {}",
                clean(&r.id),
                clean(title),
                clean(repo.address)
            );
            if let Some(git_ref) = repo.git_ref {
                line.push_str(&format!(" branch {}", clean(git_ref)));
            }
            if let Some(pin) = repo.pin {
                line.push_str(&format!(
                    " pin {}",
                    clean(pin).chars().take(7).collect::<String>()
                ));
            }
            println!("{line}");
            match (repo.kind(), repo.clone_command(&id, &r.id)) {
                (Ok(_), Some(command)) => println!("  clone {command}"),
                (Err(why), _) => println!(
                    "  this address fails its check: {}",
                    clean(&why.to_string())
                ),
                (Ok(_), None) => {}
            }
            continue;
        }
        match r.file {
            None => println!("{} link {title} {}", r.id, r.url),
            Some(blob) => match store.blob_meta(&blob) {
                Ok(Some(meta)) => println!(
                    "{} file {title} {} {}",
                    r.id,
                    meta.media_type,
                    size_label(meta.size)
                ),
                _ => println!("{} file {title} (no description)", r.id),
            },
        }
    }
    Ok(())
}

/// A size as the files' lines print it: `812 bytes`, `2.4 MB`, `12 kB` (powers of 1000, one
/// decimal below 10), the way the browser's file card says it.
fn size_label(bytes: u64) -> String {
    if bytes < 1000 {
        return format!("{bytes} byte{}", if bytes == 1 { "" } else { "s" });
    }
    let mut value = bytes as f64 / 1000.0;
    let mut unit = "kB";
    for next in ["MB", "GB"] {
        if value.round() < 1000.0 {
            break;
        }
        value /= 1000.0;
        unit = next;
    }
    if value < 9.95 {
        format!("{value:.1} {unit}")
    } else {
        format!("{value:.0} {unit}")
    }
}

/// `noted edit REF`: opens the item file in the editor and validates it on exit.
pub fn edit(ctx: &Context, args: &cli::EditArgs) -> anyhow::Result<()> {
    let (store, index) = ctx.store_and_index()?;
    let id = resolve(&index, &args.item)?;
    let (bytes, hash) = store
        .read(&DocPath::item(&id))?
        .context("item disappeared")?;
    let actor = ctx.actor(&store)?;
    edit_draft(&store, &bytes, "item.md", |draft| {
        ops::save_edited_item(&store, &id, draft, hash, &actor)?;
        Ok(())
    })
}

/// `noted mv REF …`: moves an item.
pub fn mv(ctx: &Context, args: &cli::MvArgs) -> anyhow::Result<()> {
    let (store, index) = ctx.store_and_index()?;
    let id = resolve(&index, &args.item)?;
    let to = if let Some(r) = &args.to.before {
        Placement::Before(resolve(&index, r)?)
    } else if let Some(r) = &args.to.after {
        Placement::After(resolve(&index, r)?)
    } else {
        Placement::Last(
            args.to
                .parent
                .as_deref()
                .map(|r| resolve(&index, r))
                .transpose()?,
        )
    };
    ops::move_item(
        &store,
        &index,
        &id,
        to,
        Expect::Hash(entry(&index, id)?.hash),
        &ctx.actor(&store)?,
    )?;
    Ok(())
}

/// `noted rm REF [-r]`: deletes an item.
pub fn rm(ctx: &Context, args: &cli::RmArgs) -> anyhow::Result<()> {
    let (store, index) = ctx.store_and_index()?;
    let id = resolve(&index, &args.item)?;
    anyhow::ensure!(
        args.recursive || index.children(&id).is_empty(),
        "item has children; use -r to delete the subtree"
    );
    ops::delete_item(
        &store,
        &index,
        &id,
        DeleteMode::Subtree,
        &ctx.actor(&store)?,
    )?;
    Ok(())
}

/// `noted attach REF FILE [--title TEXT]`: stores the file as a blob, then adds a resource for it
/// with the item's hash read before the copy.
pub fn attach(ctx: &Context, args: &cli::AttachArgs) -> anyhow::Result<()> {
    let (store, index) = ctx.store_and_index()?;
    let id = resolve(&index, &args.item)?;
    let seen = entry(&index, id)?.hash;
    let file = ops::import_file(&store, &args.file)?;
    let title = args.title.clone();
    let named = title
        .as_deref()
        .filter(|t| !t.trim().is_empty())
        .unwrap_or(&file.file_name)
        .to_owned();
    let (rid, _) = ops::attach_file(
        &store,
        &id,
        &file,
        title,
        Expect::Hash(seen),
        &ctx.actor(&store)?,
    )
    .map_err(|error| {
        if error.is_stale() {
            anyhow::anyhow!(
                "the item changed while the file was copied; the file is stored, run the command again"
            )
        } else {
            error.into()
        }
    })?;
    if !ctx.global.quiet {
        println!(
            "attached {rid}: {named} ({}, {})",
            file.media_type,
            size_label(file.size)
        );
    }
    Ok(())
}

/// `noted unlink REF RESOURCE`: removes a link or a file resource; a file's bytes stay.
pub fn unlink(ctx: &Context, args: &cli::UnlinkArgs) -> anyhow::Result<()> {
    let (store, index) = ctx.store_and_index()?;
    let id = resolve(&index, &args.item)?;
    let (item, hash) = ops::load_item(&store, &id)?;
    let removed = item.resource(&args.resource).cloned();
    ops::remove_resource(
        &store,
        &id,
        &args.resource,
        Expect::Hash(hash),
        &ctx.actor(&store)?,
    )?;
    if !ctx.global.quiet
        && let Some(r) = removed
    {
        if let Some(repo) = r.repository() {
            let name = r
                .title
                .as_deref()
                .filter(|t| !t.is_empty())
                .unwrap_or(repo.address);
            println!(
                "removed repository {}; a clone on a device stays there",
                noted_git::clean_line(name)
            );
            return Ok(());
        }
        let name = r
            .title
            .as_deref()
            .filter(|t| !t.is_empty())
            .unwrap_or(&r.url);
        let tail = if r.file.is_some() {
            "; the file stays in the store"
        } else {
            ""
        };
        println!("removed {}: {name}{tail}", r.id);
    }
    Ok(())
}

/// `noted link REF URL`: adds a resource; with `--archive` it then calls [`crate::cmd::archive::archive_resource`].
pub fn link(ctx: &Context, args: &cli::LinkArgs) -> anyhow::Result<()> {
    let (store, index) = ctx.store_and_index()?;
    let id = resolve(&index, &args.item)?;
    let typed = args.url.trim();
    let is_web = ["http://", "https://"].iter().any(|scheme| {
        typed
            .get(..scheme.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(scheme))
    });
    if !is_web && noted_core::repository::check_address(typed).is_ok() {
        anyhow::bail!("this is a repository address; use noted repo add");
    }
    let new = NewResource {
        url: args.url.clone(),
        title: args.title.clone(),
        note: None,
    };
    let (resource, change) = ops::add_resource(
        &store,
        &id,
        new,
        Expect::Hash(entry(&index, id)?.hash),
        &ctx.actor(&store)?,
    )?;
    if args.archive {
        let hash = change.hash.context("link added without an item version")?;
        super::archive::archive_resource(ctx, &store, &id, &resource, hash)
            .with_context(|| format!("link {resource} added; archiving failed"))?;
    }
    Ok(())
}
