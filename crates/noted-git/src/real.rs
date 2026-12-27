// Stub of WP-174a: WP-174b implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use crate::{Cancel, GitCall, GitError, GitOutput, GitRunner};

/// What a test gives `RealGit::for_tests` (the fields are WP-174b's).
#[derive(Debug, Clone, Default)]
pub struct TestSetup {}

/// The runner that starts `git`: `new()` allows `http:https:ssh` exactly, `for_tests` adds `file`.
#[derive(Debug)]
pub struct RealGit {}

impl RealGit {
    /// The runner of the product: `GIT_ALLOW_PROTOCOL` is `http:https:ssh`, exactly.
    pub fn new() -> RealGit {
        todo!("WP-174b")
    }

    /// The runner of tests: also allows `file`, for a local repository behind `insteadOf`.
    pub fn for_tests(setup: TestSetup) -> RealGit {
        todo!("WP-174b")
    }
}

impl Default for RealGit {
    fn default() -> Self {
        Self::new()
    }
}

impl GitRunner for RealGit {
    fn run(
        &self,
        call: &GitCall,
        cancel: &Cancel,
        line: &mut dyn FnMut(&str),
    ) -> Result<GitOutput, GitError> {
        todo!("WP-174b")
    }
}
