//! The merge of config and workflow files: top-level key by top-level key.

use std::collections::BTreeSet;

use ::toml::{Table, Value};

use super::{Conflict, Merged, choose, unmergeable};
use crate::workflow::{decode, utf8_text};

/// Merges three versions of a TOML doc; the shortcuts on equal bytes were already taken.
pub(crate) fn merge(base: Option<&[u8]>, local: &[u8], remote: &[u8]) -> Merged {
    let parse = |bytes| decode::<Table>(utf8_text(bytes)?);
    let (Ok(base), Ok(local_table), Ok(remote_table)) =
        (base.map(parse).transpose(), parse(local), parse(remote))
    else {
        return unmergeable(local, remote);
    };
    let mut conflicts = Vec::new();
    let table = merge_keys(
        "",
        base.as_ref(),
        &local_table,
        &remote_table,
        &mut conflicts,
    );
    match ::toml::to_string(&table) {
        Ok(text) => Merged {
            bytes: text.into_bytes(),
            conflicts,
        },
        Err(_) => unmergeable(local, remote),
    }
}

pub(super) fn merge_keys(
    prefix: &str,
    base: Option<&Table>,
    local: &Table,
    remote: &Table,
    conflicts: &mut Vec<Conflict>,
) -> Table {
    let keys: BTreeSet<_> = local.keys().chain(remote.keys()).collect();
    let mut out = Table::new();
    for key in keys {
        let (b, l, r) = (
            base.and_then(|t| t.get(key)),
            local.get(key),
            remote.get(key),
        );
        let same = |x: Option<&Value>, y: Option<&Value>| match (x, y) {
            (Some(x), Some(y)) => same_value(x, y),
            (None, None) => true,
            _ => false,
        };
        let value = choose(l, r, same(l, r), same(l, b), same(r, b), || {
            conflicts.push(Conflict {
                key: format!("{prefix}{key}"),
                local: l.map(text),
                remote: r.map(text),
            })
        });
        if let Some(value) = value {
            out.insert(key.clone(), value.clone());
        }
    }
    out
}

fn text(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        _ => value.to_string(),
    }
}

// NaN is a representable stored value. Comparing with IEEE equality would report
// changes even when neither side touched a table or array containing it.
pub(super) fn same_table(a: &Table, b: &Table) -> bool {
    a.len() == b.len()
        && a.iter()
            .all(|(k, v)| b.get(k).is_some_and(|w| same_value(v, w)))
}

fn same_value(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Float(a), Value::Float(b)) => a.to_bits() == b.to_bits(),
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same_value(a, b))
        }
        (Value::Table(a), Value::Table(b)) => same_table(a, b),
        _ => a == b,
    }
}
