// Stub of WP-101a: WP-107b implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use super::*;
use crate::label::LabelDef;
/// Adds and removes labels on one item.
pub fn set_labels(
    store: &Store,
    id: &ItemId,
    add: &[String],
    remove: &[String],
    expect: Expect,
    actor: &str,
) -> Result<Change, OpError> {
    todo!()
}
/// Creates or updates a label definition.
pub fn define_label(
    store: &Store,
    name: &str,
    def: LabelDef,
    expect: Expect,
    actor: &str,
) -> Result<Change, OpError> {
    todo!()
}
/// Renames a label in its definition, columns and carriers.
pub fn rename_label(
    store: &Store,
    from: &str,
    to: &str,
    config: &Hash,
    actor: &str,
) -> Result<Vec<Change>, OpError> {
    todo!()
}
/// Removes a label from its definition, columns and carriers.
pub fn delete_label(
    store: &Store,
    name: &str,
    config: &Hash,
    actor: &str,
) -> Result<Vec<Change>, OpError> {
    todo!()
}
