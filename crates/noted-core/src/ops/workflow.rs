// Stub of WP-101a: WP-107a implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use super::*;

/// Applies a single edit to the observed workflow.
pub fn edit_workflow(
    store: &Store,
    slug: &str,
    edit: WorkflowEdit,
    expect: Expect,
    actor: &str,
) -> Result<Change, OpError> {
    todo!()
}
