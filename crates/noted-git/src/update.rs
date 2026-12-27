// Stub of WP-174a: WP-175 implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use noted_core::Store;

use crate::{Cancel, GitFailure, GitRunner, Target, UpdateOptions, UpdateOutcome};

/// Fetches the tip of the reference, pins it when it differs, and moves HEAD when nothing is lost.
pub fn update_repository(
    runner: &dyn GitRunner,
    store: &Store,
    t: &Target,
    opts: UpdateOptions,
    cancel: &Cancel,
    progress: &mut dyn FnMut(&str),
) -> Result<UpdateOutcome, GitFailure> {
    todo!("WP-175")
}
