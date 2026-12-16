//! The merge of item files: key by key, stages and resources by id, the body by lines.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;
use toml::Table;

use super::toml::{merge_keys, same_table};
use super::{Conflict, Merged, choose, unmergeable};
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

#[derive(Clone, Copy)]
struct Versions<T> {
    base: Option<T>,
    local: T,
    remote: T,
}

impl<T> Versions<T> {
    fn map<U>(self, f: impl Fn(T) -> U) -> Versions<U> {
        Versions {
            base: self.base.map(&f),
            local: f(self.local),
            remote: f(self.remote),
        }
    }

    fn iter(self) -> impl Iterator<Item = T> {
        self.base.into_iter().chain([self.local, self.remote])
    }
}

struct Fields<'a> {
    prefix: &'a str,
    conflicts: &'a mut Vec<Conflict>,
}

impl Fields<'_> {
    fn scalar<T: Copy + PartialEq + Serialize>(&mut self, key: &str, v: Versions<T>) -> T {
        self.formatted(key, v, scalar_text)
    }

    fn formatted<T: Copy + PartialEq>(
        &mut self,
        key: &str,
        v: Versions<T>,
        text: impl Fn(T) -> Option<String>,
    ) -> T {
        choose(
            v.base,
            v.local,
            v.remote,
            |a, b| a == b,
            || {
                self.conflicts.push(Conflict {
                    key: format!("{}{key}", self.prefix),
                    local: text(v.local),
                    remote: text(v.remote),
                });
            },
        )
    }

    fn optional<'v, T: PartialEq + Serialize>(
        &mut self,
        key: &str,
        v: Versions<Option<&'v T>>,
    ) -> Option<&'v T> {
        self.scalar(key, v.with_absence())
    }

    fn extra(&mut self, v: Versions<&Table>) -> Table {
        merge_keys(self.prefix, v.base, v.local, v.remote, self.conflicts)
    }
}

impl<T: Copy> Versions<Option<T>> {
    // An absent ancestor has no optional keys. Thus an addition on one side
    // and absence on the other is always a clean addition, even on creation.
    fn with_absence(self) -> Self {
        Self {
            base: Some(self.base.flatten()),
            ..self
        }
    }
}

// All the known item fields merged by the scalar rule serialize as strings or null.
fn scalar_text<T: Serialize>(value: T) -> Option<String> {
    serde_json::to_value(value)
        .ok()?
        .as_str()
        .map(str::to_owned)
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
        tags: merge_tags(v.map(|i| &i.tags)),
        resources: entries(
            "resources",
            v.map(|i| i.resources.as_slice()),
            |r| &r.id,
            same_resource,
            merge_resource,
            fields.conflicts,
        ),
        extra: fields.extra(v.map(|i| &i.extra)),
        body: merge_body(v.map(|i| i.body.as_str()), fields.conflicts),
    }
}

fn merge_tags(v: Versions<&Vec<String>>) -> Vec<String> {
    let v = v.map(|tags| tags.iter().collect::<BTreeSet<_>>());
    let base = v.base.unwrap_or_default();
    v.local
        .union(&v.remote)
        .filter(|tag| !base.contains(*tag) || (v.local.contains(*tag) && v.remote.contains(*tag)))
        .map(|&s| s.clone())
        .collect()
}

fn merge_body(v: Versions<&str>, conflicts: &mut Vec<Conflict>) -> String {
    let base = v.base.unwrap_or("");
    if v.local == v.remote || v.local == base {
        return v.remote.into();
    }
    if v.remote == base {
        return v.local.into();
    }
    match diffy::merge(base, v.local, v.remote) {
        Ok(body) => body,
        Err(_) => {
            conflicts.push(Conflict {
                key: "body".into(),
                local: Some(v.local.into()),
                remote: Some(v.remote.into()),
            });
            v.remote.into()
        }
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
        // v1.1 adapter: WP-106a replaces this body.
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
        stages: merge_stages(v.map(|t| t.stages.as_slice()), fields.conflicts),
    }
}

fn stage_order<'a>(list: &'a [Stage], ids: &BTreeSet<&str>) -> Vec<&'a str> {
    list.iter()
        .map(|s| s.id.as_str())
        .filter(|id| ids.contains(id))
        .collect()
}

fn merge_stages(v: Versions<&[Stage]>, conflicts: &mut Vec<Conflict>) -> Vec<Stage> {
    let mut stages = entries(
        "todo.stages",
        v,
        |s| &s.id,
        same_stage,
        merge_stage,
        conflicts,
    );
    if v.local
        .iter()
        .map(|s| &s.id)
        .eq(v.remote.iter().map(|s| &s.id))
    {
        return stages;
    }
    let surviving: BTreeSet<_> = stages.iter().map(|s| s.id.as_str()).collect();
    let order = v.map(|list| stage_order(list, &surviving));
    if let Some(merged) = super::stage_order::merge(
        order.base.as_deref().unwrap_or_default(),
        &order.local,
        &order.remote,
    ) {
        let positions: BTreeMap<_, _> = merged
            .into_iter()
            .enumerate()
            .map(|(i, id)| (id, i))
            .collect();
        stages.sort_by_cached_key(|s| positions[s.id.as_str()]);
    } else {
        // entries() already emitted remote order followed by local-only survivors.
        conflicts.push(Conflict {
            key: "todo.stages.order".into(),
            local: Some(order.local.join(", ")),
            remote: Some(order.remote.join(", ")),
        });
    }
    stages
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

// Visit each identity once, in output order. Removed-vs-edited is explicitly
// edit-wins for entries; fields within surviving entries use the scalar rule.
fn entries<T: Clone>(
    key: &str,
    v: Versions<&[T]>,
    id: fn(&T) -> &String,
    same: fn(&T, &T) -> bool,
    merge: fn(Versions<&T>, &mut Fields<'_>) -> T,
    conflicts: &mut Vec<Conflict>,
) -> Vec<T> {
    let maps = v.map(|list| {
        list.iter()
            .map(|entry| (id(entry), entry))
            .collect::<BTreeMap<_, _>>()
    });
    let mut out = Vec::new();
    for entry in v
        .remote
        .iter()
        .chain(v.local.iter().filter(|e| !maps.remote.contains_key(id(e))))
    {
        let id = id(entry);
        let base = maps.base.as_ref().and_then(|m| m.get(id)).copied();
        match (maps.local.get(id), maps.remote.get(id)) {
            (Some(&local), Some(&remote)) => {
                let prefix = format!("{key}[{id}].");
                out.push(merge(
                    Versions {
                        base,
                        local,
                        remote,
                    },
                    &mut Fields {
                        prefix: &prefix,
                        conflicts,
                    },
                ));
            }
            _ if base.is_none_or(|b| !same(b, entry)) => out.push(entry.clone()),
            _ => (),
        }
    }
    out
}

fn same_stage(a: &Stage, b: &Stage) -> bool {
    a.id == b.id
        && a.name == b.name
        && a.status == b.status
        && a.note == b.note
        && a.updated == b.updated
        && same_table(&a.extra, &b.extra)
}

fn same_resource(a: &Resource, b: &Resource) -> bool {
    a.id == b.id
        && a.url == b.url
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
    Stage {
        // v1.1 adapter: WP-106a replaces this body.
        needs: vec![],
        id: v.remote.id.clone(),
        name: f.scalar("name", v.map(|s| &s.name)).clone(),
        status: f.scalar("status", v.map(|s| s.status)),
        note: f.optional("note", v.map(|s| s.note.as_ref())).cloned(),
        updated: f.formatted("updated", v.map(|s| s.updated).with_absence(), |t| {
            t.map(|t| format!("{t:.0}"))
        }),
        extra: f.extra(v.map(|s| &s.extra)),
    }
}

fn merge_resource(v: Versions<&Resource>, f: &mut Fields<'_>) -> Resource {
    Resource {
        id: v.remote.id.clone(),
        url: f.scalar("url", v.map(|r| &r.url)).clone(),
        title: f.optional("title", v.map(|r| r.title.as_ref())).cloned(),
        note: f.optional("note", v.map(|r| r.note.as_ref())).cloned(),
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
