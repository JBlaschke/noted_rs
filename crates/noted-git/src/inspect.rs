// Stub of WP-174a: WP-175 implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use std::path::Path;

use crate::{Cancel, CloneState, GitFailure, GitRunner, Target};

/// The state of one clone on this device: local calls only, never the network.
pub fn inspect(
    runner: &dyn GitRunner,
    store_dir: &Path,
    t: &Target,
    cancel: &Cancel,
) -> Result<CloneState, GitFailure> {
    todo!("WP-175")
}
