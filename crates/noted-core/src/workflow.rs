//! Workflow templates: named stage lists that are copied into new todos (D8, §4.4).

// Stub of WP-00: WP-14 implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use serde::{Deserialize, Serialize};

use crate::item::FormatError;
use crate::todo::Stage;

/// The slug of the built-in workflow that `noted init` writes: one stage named "Done".
pub const SIMPLE: &str = "simple";

/// One stage of a workflow template.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StageDef {
    /// The stage name, 1 to 200 characters.
    pub name: String,
    /// Optional help text, shown when the stage is selected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// A workflow template, the content of `workflows/<slug>.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Workflow {
    /// The name shown to users.
    pub name: String,
    /// Optional description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The stages, at least one.
    #[serde(default)]
    pub stages: Vec<StageDef>,
}

impl Workflow {
    /// Reads a workflow file. Unknown keys are errors that name the key.
    pub fn parse(bytes: &[u8]) -> Result<Workflow, FormatError> {
        todo!()
    }

    /// Writes the workflow file.
    pub fn to_bytes(&self) -> Vec<u8> {
        todo!()
    }

    /// The built-in workflow `simple`: one stage named "Done" (D6).
    pub fn simple() -> Workflow {
        todo!()
    }

    /// The stages of a new todo: one per stage of the template, each with a fresh id and the
    /// status `not_started`.
    pub fn instantiate(&self) -> Vec<Stage> {
        todo!()
    }
}
