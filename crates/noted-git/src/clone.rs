// Stub of WP-174a: WP-175 implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use noted_core::Store;

use crate::{Cancel, CloneOptions, CloneOutcome, GitFailure, GitRunner, Target};

/// Makes a clone at the pin, or brings an existing one to it when nothing is lost.
pub fn clone_repository(
    runner: &dyn GitRunner,
    store: &Store,
    t: &Target,
    opts: CloneOptions,
    cancel: &Cancel,
    progress: &mut dyn FnMut(&str),
) -> Result<CloneOutcome, GitFailure> {
    todo!("WP-175")
}
