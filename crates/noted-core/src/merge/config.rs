//! Structural keys of noted.toml and workflow templates (§7.3).

use std::collections::{BTreeMap, BTreeSet};

use ::toml::{Table, Value};
use serde::de::DeserializeOwned;

use super::{Conflict, Fields, Versions, needs, stage_order, toml};
use crate::DocKind;
use crate::label::{BoardConfig, LabelDef};
use crate::workflow::StageDef;

pub(super) fn merge(
    kind: DocKind,
    tables: Versions<&Table>,
    conflicts: &mut Vec<Conflict>,
) -> Result<Table, ()> {
    let keys: BTreeSet<_> = tables.local.keys().chain(tables.remote.keys()).collect();
    let mut result = Table::new();
    for key in keys {
        let v = tables.map(|t| t.get(key));
        let value = match (kind, key.as_str()) {
            (DocKind::Config, "schema") => match (
                v.local.and_then(Value::as_integer),
                v.remote.and_then(Value::as_integer),
            ) {
                (Some(l), Some(r)) => Some(Value::Integer(l.max(r))),
                _ => toml::scalar(key, v, conflicts),
            },
            (DocKind::Config, "board") => board(v, conflicts)?,
            (DocKind::Config, "labels") => labels(v, conflicts)?,
            (DocKind::Workflow, "stages") if v.iter().all(all_identified) => {
                Some(stages(v, conflicts)?)
            }
            _ => toml::scalar(key, v, conflicts),
        };
        if let Some(value) = value {
            result.insert(key.clone(), value);
        }
    }
    Ok(result)
}

fn decode<T: DeserializeOwned + Default>(value: Option<&Value>) -> Result<T, ()> {
    match value {
        Some(v) => v.clone().try_into().map_err(|_| ()),
        None => Ok(T::default()),
    }
}

fn labels(v: Versions<Option<&Value>>, conflicts: &mut Vec<Conflict>) -> Result<Option<Value>, ()> {
    let maps = v.try_map(decode::<BTreeMap<String, LabelDef>>)?;
    let names: BTreeSet<_> = maps.local.keys().chain(maps.remote.keys()).collect();
    let mut result = Table::new();
    for name in names {
        let base = maps.base.as_ref().and_then(|m| m.get(name));
        let def = match (maps.local.get(name), maps.remote.get(name)) {
            (Some(local), Some(remote)) => {
                let v = Versions {
                    base,
                    local,
                    remote,
                };
                let mut fields = Fields {
                    prefix: &format!("labels.{name}."),
                    conflicts,
                };
                LabelDef {
                    color: fields
                        .optional("color", v.map(|d| d.color.as_ref()))
                        .copied(),
                    description: fields
                        .optional("description", v.map(|d| d.description.as_ref()))
                        .cloned(),
                }
            }
            (Some(def), None) | (None, Some(def)) if Some(def) != base => def.clone(),
            _ => continue,
        };
        result.insert(name.clone(), Value::try_from(def).map_err(|_| ())?);
    }
    Ok((!result.is_empty()).then_some(Value::Table(result)))
}

fn board(v: Versions<Option<&Value>>, conflicts: &mut Vec<Conflict>) -> Result<Option<Value>, ()> {
    let boards = v.try_map(decode::<BoardConfig>)?;
    let base = boards.base.unwrap_or_default().columns;
    let local = boards.local.columns;
    let remote = boards.remote.columns;
    let base_names: BTreeSet<_> = base.iter().collect();
    let local_names: BTreeSet<_> = local.iter().collect();
    let remote_names: BTreeSet<_> = remote.iter().collect();
    let shared = |name: &&String| {
        base_names.contains(name) && local_names.contains(name) && remote_names.contains(name)
    };
    let b: Vec<_> = base.iter().filter(shared).collect();
    let l: Vec<_> = local.iter().filter(shared).collect();
    let r: Vec<_> = remote.iter().filter(shared).collect();
    let (lead, other, other_names) = if l != b && r == b {
        (&local, &remote, remote_names)
    } else {
        if l != b && r != b && l != r {
            conflicts.push(Conflict {
                key: "board.columns".into(),
                local: Some(Value::try_from(&local).map_err(|_| ())?.to_string()),
                remote: Some(Value::try_from(&remote).map_err(|_| ())?.to_string()),
            });
        }
        (&remote, &local, local_names)
    };
    let mut seen = BTreeSet::new();
    let columns: Vec<_> = lead
        .iter()
        .filter(|name| !base_names.contains(name) || other_names.contains(name))
        .chain(other.iter().filter(|name| !base_names.contains(name)))
        .filter(|name| seen.insert(*name))
        .cloned()
        .collect();
    if columns.is_empty() {
        return Ok(None);
    }
    Ok(Some(
        Value::try_from(BoardConfig { columns }).map_err(|_| ())?,
    ))
}

fn all_identified(value: Option<&Value>) -> bool {
    value.is_none_or(|v| {
        v.as_array().is_some_and(|list| {
            list.iter()
                .all(|stage| stage.get("id").is_some_and(Value::is_str))
        })
    })
}

fn stages(v: Versions<Option<&Value>>, conflicts: &mut Vec<Conflict>) -> Result<Value, ()> {
    let lists = v.try_map(decode::<Vec<StageDef>>)?;
    let lists = Versions {
        base: lists.base.as_deref(),
        local: lists.local.as_slice(),
        remote: lists.remote.as_slice(),
    };
    // all_identified checked presence; repeated identities cannot index a list without loss.
    let id: fn(&StageDef) -> &str = |s| s.id.as_deref().unwrap_or_default();
    for list in lists.iter() {
        let mut seen = BTreeSet::new();
        if list.iter().any(|s| !seen.insert(id(s))) {
            return Err(());
        }
    }
    let mut stages =
        stage_order::entries("stages", lists, id, PartialEq::eq, merge_stage, conflicts);
    for stage in &mut stages {
        stage.needs.sort_unstable();
    }
    Value::try_from(stages).map_err(|_| ())
}

fn merge_stage(v: Versions<&StageDef>, fields: &mut Fields<'_>) -> StageDef {
    StageDef {
        id: v.remote.id.clone(),
        name: fields.scalar("name", v.map(|s| &s.name)).clone(),
        needs: needs::merge(
            v.base.map_or(&[], |s| s.needs.as_slice()),
            &v.local.needs,
            &v.remote.needs,
        ),
        description: fields.text("description", v.map(|s| s.description.as_deref())),
    }
}
