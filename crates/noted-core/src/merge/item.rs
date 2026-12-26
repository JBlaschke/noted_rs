//! The merge of item files: key by key, stages and resources by id, the body by lines.

use std::collections::BTreeSet;

use super::toml::same_table;
use super::{Conflict, Fields, Merged, Versions, entries, needs, stage_order, unmergeable};
use crate::frontmatter;
use crate::item::{Item, Resource};
use crate::todo::{Stage, Todo, TodoState};

/// Merges three versions of an item file; the shortcuts on equal bytes were already taken.
pub(crate) fn merge(base: Option<&[u8]>, local: &[u8], remote: &[u8]) -> Merged {
    let (Ok(base), Ok(l), Ok(r)) = (
        base.map(Item::parse).transpose(),
        Item::parse(local),
        Item::parse(remote),
    ) else {
        return unmergeable(local, remote);
    };
    let versions = Versions {
        base: base.as_ref(),
        local: &l,
        remote: &r,
    };
    if versions
        .iter()
        .any(|item| item.id != r.id || ambiguous_entries(item))
    {
        return unmergeable(local, remote);
    }
    let mut conflicts = Vec::new();
    let mut fields = Fields {
        prefix: "",
        conflicts: &mut conflicts,
    };
    let mut item = combine(versions, &mut fields);
    item.normalize();
    let bytes = item.to_bytes();
    // Validate the bytes a writer will see. For example, disjoint removals
    // from two nonempty checklists can leave a readable but empty checklist.
    if !Item::parse(&bytes).is_ok_and(|item| item.validate().is_empty()) {
        return unmergeable(local, remote);
    }
    Merged { bytes, conflicts }
}

fn kind_and_todo(v: Versions<&Item>, fields: &mut Fields<'_>) -> (crate::Kind, Option<Todo>) {
    let todos = v.map(|i| i.todo.as_ref());
    match (todos.local, todos.remote) {
        (Some(l), Some(r)) => {
            let todo = merge_todo(
                Versions {
                    base: todos.base.flatten(),
                    local: l,
                    remote: r,
                },
                fields.conflicts,
            );
            (fields.scalar("kind", v.map(|i| i.kind)), Some(todo))
        }
        (l, r) => {
            // Converting to a note concurrently with edits inside the removed
            // todo is a conflict over the conversion. Keep a consistent pair.
            let changed = todos
                .base
                .flatten()
                .zip(l.or(r))
                .is_some_and(|(b, t)| !same_todo(b, t));
            if changed {
                fields.conflicts.push(Conflict {
                    key: "todo".into(),
                    local: todo_text(v.local),
                    remote: todo_text(v.remote),
                });
                (v.remote.kind, r.cloned())
            } else {
                let kind = fields.scalar("kind", v.map(|i| i.kind));
                // Concurrent creation of a note and a todo: the remote kind wins.
                let todo = if v.base.is_none() && v.local.kind != v.remote.kind {
                    r
                } else if todos.base.flatten().is_some() {
                    None
                } else {
                    l.or(r)
                };
                (kind, todo.cloned())
            }
        }
    }
}

// Only needed for a conflict over removal of the entire table. Use the item
// writer's table, including derived state, stage order and all extension keys.
fn todo_text(item: &Item) -> Option<String> {
    item.todo.as_ref()?;
    let mut normalized = item.clone();
    normalized.normalize();
    let bytes = normalized.to_bytes();
    let front = frontmatter::split(std::str::from_utf8(&bytes).ok()?)
        .ok()?
        .0;
    if let Some(table) = super::toml::parse(front.as_bytes()) {
        return table.get("todo").map(ToString::to_string);
    }
    normalized.todo.map(|t| format!("{t:?}"))
}

fn combine(v: Versions<&Item>, fields: &mut Fields<'_>) -> Item {
    let (kind, todo) = kind_and_todo(v, fields);
    Item {
        id: v.remote.id,
        kind,
        todo,
        title: fields.scalar("title", v.map(|i| &i.title)).clone(),
        parent: fields
            .optional("parent", v.map(|i| i.parent.as_ref()))
            .copied(),
        position: fields.scalar("position", v.map(|i| &i.position)).clone(),
        created: fields.formatted("created", v.map(|i| i.created), |t| Some(format!("{t:.0}"))),
        updated: v.local.updated.max(v.remote.updated),
        tags: needs::merge(
            v.base.map_or(&[], |i| i.tags.as_slice()),
            &v.local.tags,
            &v.remote.tags,
        ),
        resources: entries(
            "resources",
            v.map(|i| i.resources.as_slice()),
            |r| &r.id,
            same_resource,
            merge_resource,
            fields.conflicts,
        ),
        extra: fields.extra(v.map(|i| &i.extra)),
        body: fields
            .text("body", v.map(|i| Some(i.body.as_str())), super::diff_lines)
            .unwrap_or_default(),
    }
}

fn merge_todo(v: Versions<&Todo>, conflicts: &mut Vec<Conflict>) -> Todo {
    let mut fields = Fields {
        prefix: "todo.",
        conflicts,
    };
    let cancelled = v.map(|t| t.state == TodoState::Cancelled);
    let was_cancelled = cancelled.base.unwrap_or(false);
    let cancel = if cancelled.local == was_cancelled {
        cancelled.remote
    } else {
        cancelled.local
    };
    Todo {
        rank: fields.optional("rank", v.map(|t| t.rank.as_ref())).cloned(),
        state: if cancel {
            TodoState::Cancelled
        } else {
            TodoState::Open
        },
        workflow: fields
            .optional("workflow", v.map(|t| t.workflow.as_ref()))
            .cloned(),
        due: fields.optional("due", v.map(|t| t.due.as_ref())).copied(),
        extra: fields.extra(v.map(|t| &t.extra)),
        stages: stage_order::entries(
            "todo.stages",
            v.map(|t| t.stages.as_slice()),
            |s| &s.id,
            same_stage,
            merge_stage,
            fields.conflicts,
        ),
    }
}

fn ambiguous_entries(item: &Item) -> bool {
    let mut ids = BTreeSet::new();
    item.resources.iter().any(|r| !ids.insert(&r.id))
        || item
            .todo
            .iter()
            .flat_map(|t| &t.stages)
            .any(|s| !ids.insert(&s.id))
}

fn same_stage(a: &Stage, b: &Stage) -> bool {
    a.id == b.id
        && a.name == b.name
        && a.status == b.status
        && a.needs == b.needs
        && a.note == b.note
        && a.updated == b.updated
        && same_table(&a.extra, &b.extra)
}

fn same_resource(a: &Resource, b: &Resource) -> bool {
    a.id == b.id
        && a.url == b.url
        && a.file == b.file
        && repository_triple(a) == repository_triple(b)
        && a.title == b.title
        && a.note == b.note
        && a.archive == b.archive
        && a.archived_at == b.archived_at
        && same_table(&a.extra, &b.extra)
}

fn same_todo(a: &Todo, b: &Todo) -> bool {
    (a.state == TodoState::Cancelled) == (b.state == TodoState::Cancelled)
        && a.workflow == b.workflow
        && a.due == b.due
        && a.rank == b.rank
        && same_table(&a.extra, &b.extra)
        && a.stages.len() == b.stages.len()
        && a.stages
            .iter()
            .zip(&b.stages)
            .all(|(a, b)| same_stage(a, b))
}

fn merge_stage(v: Versions<&Stage>, f: &mut Fields<'_>) -> Stage {
    let base_time = v.base.and_then(|stage| stage.updated);
    Stage {
        needs: needs::merge(
            v.base.map_or(&[], |s| s.needs.as_slice()),
            &v.local.needs,
            &v.remote.needs,
        ),
        id: v.remote.id.clone(),
        name: f.scalar("name", v.map(|s| &s.name)).clone(),
        status: f.scalar("status", v.map(|s| s.status)),
        note: f.text("note", v.map(|s| s.note.as_deref()), super::note_lines),
        updated: match (v.local.updated, v.remote.updated) {
            (Some(l), Some(r)) if Some(l) != base_time && Some(r) != base_time => Some(l.max(r)),
            _ => f.formatted("updated", v.map(|s| s.updated).with_absence(), |t| {
                t.map(|t| format!("{t:.0}"))
            }),
        },
        extra: f.extra(v.map(|s| &s.extra)),
    }
}

// The three keys of a repository, which merge as one value: a pin belongs to the address and the
// branch it was made from, so a key-by-key merge could write a pair that nobody wrote.
type Triple<'a> = (Option<&'a str>, Option<&'a str>, Option<&'a str>);

fn repository_triple(r: &Resource) -> Triple<'_> {
    (r.git.as_deref(), r.git_ref.as_deref(), r.git_pin.as_deref())
}

// The conflict record of the triple: the keys that it has, one per line; `None` when it has none.
fn triple_text((git, git_ref, git_pin): Triple<'_>) -> Option<String> {
    let lines: Vec<_> = [("git", git), ("git_ref", git_ref), ("git_pin", git_pin)]
        .into_iter()
        .filter_map(|(key, value)| {
            let value = ::toml::Value::String(value?.to_owned());
            Some(format!("{key} = {value}"))
        })
        .collect();
    (!lines.is_empty()).then(|| lines.join("\n"))
}

fn merge_resource(v: Versions<&Resource>, f: &mut Fields<'_>) -> Resource {
    // An ancestor without the resource has no repository, as it has no optional key.
    let triple = Versions {
        base: Some(v.base.map_or((None, None, None), repository_triple)),
        local: repository_triple(v.local),
        remote: repository_triple(v.remote),
    };
    let (git, git_ref, git_pin) = f.formatted("git", triple, triple_text);
    Resource {
        id: v.remote.id.clone(),
        url: f.scalar("url", v.map(|r| &r.url)).clone(),
        file: f.formatted("file", v.map(|r| r.file).with_absence(), |h| {
            h.map(|h| format!("sha256:{h}"))
        }),
        git: git.map(str::to_owned),
        git_ref: git_ref.map(str::to_owned),
        git_pin: git_pin.map(str::to_owned),
        title: f.optional("title", v.map(|r| r.title.as_ref())).cloned(),
        note: f.text("note", v.map(|r| r.note.as_deref()), super::note_lines),
        archive: f.formatted("archive", v.map(|r| r.archive).with_absence(), |h| {
            h.map(|h| format!("sha256:{h}"))
        }),
        archived_at: f.formatted(
            "archived_at",
            v.map(|r| r.archived_at).with_absence(),
            |t| t.map(|t| format!("{t:.0}")),
        ),
        extra: f.extra(v.map(|r| &r.extra)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_rank_participates_in_equality_and_scalar_merge() {
        let base = Todo::new(None, vec![Stage::new("Draft")]);
        let mut local = base.clone();
        local.rank = Some("U".parse().unwrap());
        assert!(!same_todo(&base, &local));
        let mut versions = Versions {
            base: Some(&base),
            local: &local,
            remote: &base,
        };
        let mut conflicts = Vec::new();
        assert_eq!(merge_todo(versions, &mut conflicts).rank, local.rank);
        assert!(conflicts.is_empty());
        let mut remote = base.clone();
        remote.rank = Some("V".parse().unwrap());
        versions.remote = &remote;
        assert_eq!(merge_todo(versions, &mut conflicts).rank, remote.rank);
        assert_eq!(
            conflicts,
            [Conflict {
                key: "todo.rank".into(),
                local: Some("U".into()),
                remote: Some("V".into())
            }]
        );
    }
}
