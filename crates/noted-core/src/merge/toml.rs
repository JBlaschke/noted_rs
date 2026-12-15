//! The merge of config and workflow files: top-level key by top-level key.

use std::collections::BTreeSet;

use ::toml::de::{DeTable, DeValue};
use ::toml::{Table, Value};

use super::{Conflict, Merged, choose, unmergeable};
use crate::workflow::{decode, utf8_text};

/// Merges three versions of a TOML doc; the shortcuts on equal bytes were already taken.
pub(crate) fn merge<T>(
    base: Option<&[u8]>,
    local: &[u8],
    remote: &[u8],
    read_doc: fn(&[u8]) -> Result<T, crate::FormatError>,
) -> Merged {
    let (Some(base), Some(local_table), Some(remote_table)) = (
        base.map_or(Some(Table::new()), parse),
        parse(local),
        parse(remote),
    ) else {
        return unmergeable(local, remote);
    };
    let mut conflicts = Vec::new();
    let table = merge_keys("", Some(&base), &local_table, &remote_table, &mut conflicts);
    match ::toml::to_string(&table) {
        Ok(text) if read_doc(text.as_bytes()).is_ok() => Merged {
            bytes: text.into_bytes(),
            conflicts,
        },
        _ => unmergeable(local, remote),
    }
}

const DATETIME_KEY: &str = "$__toml_private_datetime";

pub(super) fn parse(bytes: &[u8]) -> Option<Table> {
    let text = utf8_text(bytes).ok()?;
    // Serde's datetime encoding aliases a literal table with this key. Such a
    // table is outside both schema-1 formats; park it rather than change its type.
    // A quoted key might also spell the dollar sign with a Unicode escape.
    if text.contains(['$', '\\']) && reserved_table(&DeTable::parse(text).ok()?.into_inner()) {
        return None;
    }
    decode(text).ok()
}

fn reserved_table(table: &DeTable<'_>) -> bool {
    fn reserved_value(value: &DeValue<'_>) -> bool {
        match value {
            DeValue::Table(table) => reserved_table(table),
            DeValue::Array(array) => array.iter().any(|v| reserved_value(v.get_ref())),
            _ => false,
        }
    }
    table
        .iter()
        .any(|(k, v)| k.get_ref() == DATETIME_KEY || reserved_value(v.get_ref()))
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
        let value = choose(Some(b), l, r, same, || {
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
        (Value::Float(a), Value::Float(b)) => {
            a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan())
        }
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same_value(a, b))
        }
        (Value::Table(a), Value::Table(b)) => same_table(a, b),
        _ => a == b,
    }
}
