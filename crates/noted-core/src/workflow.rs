//! Workflow templates: named stage lists that are copied into new todos (D8, §4.4).

use std::collections::{HashMap, HashSet};

use crate::id::short_id;
use crate::item::FormatError;
use crate::limits::{MAX_STAGE_NAME_CHARS, MAX_STAGE_NEEDS, MAX_TAG_CHARS, MAX_TITLE_CHARS};
use crate::todo::Stage;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// The slug of the built-in workflow that `noted init` writes: one stage named "Done".
pub const SIMPLE: &str = "simple";

/// One stage of a workflow template.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StageDef {
    /// Stable template stage id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// The stage name, 1 to 200 characters.
    pub name: String,
    /// Template prerequisite ids.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub needs: Vec<String>,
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

const WORKFLOW_KEYS: &[&str] = &["name", "description", "stages"];
const STAGE_KEYS: &[&str] = &["id", "name", "needs", "description"];

impl Workflow {
    /// Whether these contents require schema 2.
    pub fn needs_schema_2(&self) -> bool {
        self.stages
            .iter()
            .any(|s| s.id.is_some() || !s.needs.is_empty())
    }

    /// Reads a workflow file. Unknown keys are errors that name the key.
    pub fn parse(bytes: &[u8]) -> Result<Workflow, FormatError> {
        let text = utf8_text(bytes)?;
        let table: toml::Table = decode(text)?;
        unknown_keys(&table, WORKFLOW_KEYS, "")?;
        if let Some(toml::Value::Array(stages)) = table.get("stages") {
            for (i, stage) in stages.iter().enumerate() {
                if let Some(stage) = stage.as_table() {
                    unknown_keys(stage, STAGE_KEYS, &format!("stages[{i}]"))?;
                    if stage.get("id").is_some_and(|id| !id.is_str()) {
                        return Err(field_error(&format!("stages[{i}].id"), "expected a string"));
                    }
                    if stage.get("needs").is_some_and(|v| {
                        !v.as_array()
                            .is_some_and(|a| a.iter().all(toml::Value::is_str))
                    }) {
                        return Err(field_error(
                            &format!("stages[{i}].needs"),
                            "expected an array of strings",
                        ));
                    }
                }
            }
        }
        let workflow: Workflow = decode(text)?;
        workflow.check()?;
        Ok(workflow)
    }

    /// Writes the workflow file.
    pub fn to_bytes(&self) -> Vec<u8> {
        // These are plain strings and lists, so serialization cannot fail.
        let mut canonical = self.clone();
        for stage in &mut canonical.stages {
            stage.needs.sort_unstable();
            stage.needs.dedup();
        }
        toml::to_string(&canonical).unwrap_or_default().into_bytes()
    }

    /// The built-in workflow `simple`: one stage named "Done" (D6).
    pub fn simple() -> Workflow {
        Workflow {
            name: "Simple".to_string(),
            description: None,
            stages: vec![StageDef {
                id: None,
                needs: vec![],
                name: "Done".to_string(),
                description: None,
            }],
        }
    }

    /// The stages of a new todo: one per stage of the template, each with a fresh id and the
    /// status `not_started`.
    pub fn instantiate(&self) -> Vec<Stage> {
        let mut used: HashSet<_> = self
            .stages
            .iter()
            .filter_map(|def| def.id.clone())
            .collect();
        let mut mapping = HashMap::new();
        let mut stages = Vec::with_capacity(self.stages.len());
        for def in &self.stages {
            let mut stage = Stage::new(&def.name);
            while !used.insert(stage.id.clone()) {
                stage.id = short_id();
            }
            if let Some(id) = &def.id {
                mapping.insert(id, stage.id.clone());
            }
            stage.note.clone_from(&def.description);
            stages.push(stage);
        }
        for (def, stage) in self.stages.iter().zip(&mut stages) {
            stage.needs = def
                .needs
                .iter()
                .filter_map(|n| mapping.get(n).cloned())
                .collect();
        }
        stages
    }

    /// The rules of §4.4 that the serde shape does not express.
    fn check(&self) -> Result<(), FormatError> {
        check_name("name", &self.name, MAX_TITLE_CHARS)?;
        if self.stages.is_empty() {
            return Err(field_error("stages", "a workflow needs at least one stage"));
        }
        let mut ids = HashMap::new();
        for (i, stage) in self.stages.iter().enumerate() {
            check_name(
                &format!("stages[{i}].name"),
                &stage.name,
                MAX_STAGE_NAME_CHARS,
            )?;
            if let Some(id) = &stage.id {
                let key = format!("stages[{i}].id");
                if !crate::path::is_slug(id) || id.len() > MAX_TAG_CHARS {
                    return Err(field_error(
                        &key,
                        "expected a slug of at most 32 characters",
                    ));
                }
                if ids.insert(id, i).is_some() {
                    return Err(field_error(&key, "repeated stage id"));
                }
            }
        }
        let mut edges = Vec::with_capacity(self.stages.len());
        for (i, stage) in self.stages.iter().enumerate() {
            let key = format!("stages[{i}].needs");
            if stage.needs.len() > MAX_STAGE_NEEDS {
                return Err(field_error(&key, "too many prerequisites"));
            }
            let mut targets = Vec::with_capacity(stage.needs.len());
            for need in &stage.needs {
                let Some(&target) = ids.get(need) else {
                    return Err(field_error(&key, "unknown stage id"));
                };
                if target == i {
                    return Err(field_error(&key, "stage needs itself"));
                }
                if targets.contains(&target) {
                    return Err(field_error(&key, "repeated prerequisite"));
                }
                targets.push(target);
            }
            edges.push(targets);
        }
        check_cycles(&edges)
    }
}

// An explicit DFS stack keeps long, valid template chains off the call stack.
fn check_cycles(edges: &[Vec<usize>]) -> Result<(), FormatError> {
    let mut active = vec![false; edges.len()];
    let mut finished = vec![false; edges.len()];
    for start in 0..edges.len() {
        if finished[start] {
            continue;
        }
        let mut stack = vec![(start, edges[start].iter())];
        active[start] = true;
        while let Some((stage, targets)) = stack.last_mut() {
            if let Some(&target) = targets.next() {
                if active[target] {
                    return Err(field_error(
                        &format!("stages[{stage}].needs"),
                        "prerequisite cycle",
                    ));
                }
                if !finished[target] {
                    active[target] = true;
                    stack.push((target, edges[target].iter()));
                }
            } else {
                active[*stage] = false;
                finished[*stage] = true;
                stack.pop();
            }
        }
    }
    Ok(())
}

/// A name that is not blank, is at most `max` characters long and is one line.
fn check_name(key: &str, name: &str, max: usize) -> Result<(), FormatError> {
    if name.trim().is_empty() {
        Err(field_error(key, "must not be empty"))
    } else if name.chars().count() > max {
        Err(field_error(
            key,
            &format!("must be at most {max} characters"),
        ))
    } else if name.contains(['\n', '\r']) {
        Err(field_error(key, "must be one line"))
    } else {
        Ok(())
    }
}

/// The text of a config or workflow file: UTF-8, with a leading byte order mark removed.
pub(crate) fn utf8_text(bytes: &[u8]) -> Result<&str, FormatError> {
    let text = std::str::from_utf8(bytes).map_err(|_| FormatError::NotUtf8)?;
    Ok(text.strip_prefix('\u{feff}').unwrap_or(text))
}

/// Decodes TOML text into `T`, with the line of a syntax error.
pub(crate) fn decode<T: DeserializeOwned>(text: &str) -> Result<T, FormatError> {
    toml::from_str(text).map_err(|e| {
        let line = e
            .span()
            .and_then(|span| text.get(..span.start))
            .map(|before| before.matches('\n').count() + 1);
        FormatError::Toml {
            message: e.message().to_string(),
            line,
        }
    })
}

/// Fails with the first key of `table` that is not in `known`. `path` names the table, for
/// example `stages[0]`, and is put in front of the key.
pub(crate) fn unknown_keys(
    table: &toml::Table,
    known: &[&str],
    path: &str,
) -> Result<(), FormatError> {
    match table.keys().find(|key| !known.contains(&key.as_str())) {
        None => Ok(()),
        Some(key) if path.is_empty() => Err(field_error(key, "unknown key")),
        Some(key) => Err(field_error(&format!("{path}.{key}"), "unknown key")),
    }
}

/// A [`FormatError::Field`] for `key`.
pub(crate) fn field_error(key: &str, reason: &str) -> FormatError {
    FormatError::Field {
        key: key.to_string(),
        reason: reason.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::id::is_short_id;
    use crate::todo::StageStatus;
    use std::fs;
    use std::path::Path;

    /// The workflow of §4.4, with its aligned spacing and comments.
    const EXAMPLE: &str = r#"name        = "New user account"
description = "Steps to set up a new cluster user"

[[stages]]
name        = "Request Okta PAM OPA"
description = "optional help text, shown when the stage is selected"

[[stages]]
name = "Provision Slurm account"
"#;

    fn fixture(relative: &str) -> Vec<u8> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures")
            .join(relative);
        fs::read(path).expect("a fixture")
    }

    fn error_text(bytes: &str) -> String {
        Workflow::parse(bytes.as_bytes())
            .expect_err("an error")
            .to_string()
    }

    #[test]
    fn the_spec_example_parses() {
        let workflow = Workflow::parse(EXAMPLE.as_bytes()).expect("parses");
        assert_eq!(workflow.name, "New user account");
        assert_eq!(
            workflow.description.as_deref(),
            Some("Steps to set up a new cluster user")
        );
        assert_eq!(workflow.stages.len(), 2);
        assert_eq!(workflow.stages[0].name, "Request Okta PAM OPA");
        assert!(workflow.stages[0].description.is_some());
        assert_eq!(workflow.stages[1].description, None);
    }

    #[test]
    fn template_dependencies_are_strict_and_errors_name_the_responsible_stage() {
        let stage = |fields: &str| format!("[[stages]]\nname = 'stage'\n{fields}\n");
        let first = stage("id='first'");
        let bad_cases = [
            ("id='Not a slug'", "id"),
            ("id=''", "id"),
            ("id=0", "id"),
            ("id='first'", "id"),
            ("needs=['missing']", "needs"),
            ("needs=['first','first']", "needs"),
            ("id='second'\nneeds=['second']", "needs"),
            ("needs=1", "needs"),
            ("needs=[1]", "needs"),
        ];
        for (fields, suffix) in bad_cases {
            let text = format!("name='example'\n{first}{}", stage(fields));
            assert!(
                matches!(Workflow::parse(text.as_bytes()), Err(FormatError::Field {key, ..}) if key == format!("stages[1].{suffix}")),
                "{fields}"
            );
        }
        let text = format!(
            "name='example'\n{first}{}",
            stage(&format!("id='{}'", "x".repeat(MAX_TAG_CHARS + 1)))
        );
        assert!(
            matches!(Workflow::parse(text.as_bytes()), Err(FormatError::Field {key,..}) if key == "stages[1].id")
        );
        let cycle = format!(
            "name='example'\n{}{}{}",
            stage("id='a'\nneeds=['b']"),
            stage("id='b'\nneeds=['c']"),
            stage("id='c'\nneeds=['a']")
        );
        assert!(
            matches!(Workflow::parse(cycle.as_bytes()), Err(FormatError::Field {key,..}) if key == "stages[2].needs")
        );

        let mut text = String::from("name='many'\n");
        for n in 0..=MAX_STAGE_NEEDS {
            text.push_str(&stage(&format!("id='s{n}'")));
        }
        let needs: Vec<_> = (0..=MAX_STAGE_NEEDS).map(|n| format!("'s{n}'")).collect();
        let dependent = |needs: &[String]| stage(&format!("needs=[{}]", needs.join(",")));
        assert!(
            Workflow::parse(format!("{text}{}", dependent(&needs[..MAX_STAGE_NEEDS])).as_bytes())
                .is_ok()
        );
        assert!(
            matches!(Workflow::parse(format!("{text}{}",dependent(&needs)).as_bytes()), Err(FormatError::Field {key,..}) if key == format!("stages[{}].needs",MAX_STAGE_NEEDS+1))
        );
    }

    #[test]
    fn forward_needs_of_an_idless_stage_are_written_in_order_and_remapped() {
        let source = "name = \"Flow\"\n\n[[stages]]\nname = \"Finish\"\nneeds = [\"z\", \"a\"]\ndescription = \"two\\nlines\"\n\n[[stages]]\nid = \"z\"\nname = \"Z\"\n\n[[stages]]\nid = \"a\"\nname = \"A\"\n";
        let workflow = Workflow::parse(source.as_bytes()).unwrap();
        let bytes = workflow.to_bytes();
        let canonical = source
            .replace("[\"z\", \"a\"]", "[\"a\", \"z\"]")
            .replace("\"two\\nlines\"", "\"\"\"\ntwo\nlines\"\"\"");
        assert_eq!(bytes, canonical.as_bytes());
        assert_eq!(Workflow::parse(&bytes).unwrap().to_bytes(), bytes);
        let stages = workflow.instantiate();
        assert_eq!(stages[0].note.as_deref(), Some("two\nlines"));
        assert_eq!(
            stages[0].needs,
            [stages[1].id.clone(), stages[2].id.clone()]
        );
        assert!(stages.iter().all(|s| is_short_id(&s.id)));
        let mut plain = Workflow::simple();
        plain.stages[0].description = Some("two\nlines".into());
        assert!(!plain.needs_schema_2());
        plain.stages[0].id = Some("done".into());
        assert!(plain.needs_schema_2());
        assert!(workflow.needs_schema_2());
    }

    #[test]
    fn to_bytes_and_parse_give_the_same_value_back() {
        let workflow = Workflow::parse(EXAMPLE.as_bytes()).expect("parses");
        assert_eq!(Workflow::parse(&workflow.to_bytes()), Ok(workflow));
        let simple = Workflow::simple();
        assert_eq!(Workflow::parse(&simple.to_bytes()), Ok(simple));
    }

    #[test]
    fn to_bytes_has_the_spacing_of_item_files() {
        let workflow = Workflow::parse(EXAMPLE.as_bytes()).expect("parses");
        let expected = "name = \"New user account\"\n\
                        description = \"Steps to set up a new cluster user\"\n\n\
                        [[stages]]\n\
                        name = \"Request Okta PAM OPA\"\n\
                        description = \"optional help text, shown when the stage is selected\"\n\n\
                        [[stages]]\n\
                        name = \"Provision Slurm account\"\n";
        assert_eq!(
            String::from_utf8(workflow.to_bytes()).expect("UTF-8"),
            expected
        );
    }

    #[test]
    fn the_fixtures_parse_and_are_written_as_they_are_stored() {
        for relative in [
            "store-basic/workflows/new-user-account.toml",
            "store-basic/workflows/simple.toml",
            "store-damaged/workflows/simple.toml",
        ] {
            let bytes = fixture(relative);
            let workflow = Workflow::parse(&bytes).expect(relative);
            assert_eq!(workflow.to_bytes(), bytes, "{relative}");
        }
        let onboarding = Workflow::parse(&fixture("store-basic/workflows/new-user-account.toml"))
            .expect("parses");
        assert_eq!(onboarding.stages.len(), 4);
        assert_eq!(onboarding.stages[3].name, "Send welcome mail");
    }

    #[test]
    fn the_built_in_simple_workflow_is_the_fixture_of_simple() {
        let on_disk =
            Workflow::parse(&fixture("store-basic/workflows/simple.toml")).expect("parses");
        assert_eq!(on_disk, Workflow::simple());
        assert_eq!(Workflow::simple().stages.len(), 1);
        assert_eq!(Workflow::simple().stages[0].name, "Done");
        assert_eq!(SIMPLE, "simple");
    }

    #[test]
    fn unknown_keys_are_errors_that_name_the_key() {
        let top = error_text("name = \"n\"\ncolour = \"red\"\n[[stages]]\nname = \"a\"\n");
        assert!(top.contains("colour"), "{top}");
        let nested = error_text("name = \"n\"\n[[stages]]\nname = \"a\"\nowner = \"sam\"\n");
        assert!(nested.contains("stages[0].owner"), "{nested}");
    }

    #[test]
    fn a_workflow_needs_at_least_one_stage() {
        let none = error_text("name = \"n\"\n");
        assert!(none.contains("stages"), "{none}");
        let empty = error_text("name = \"n\"\nstages = []\n");
        assert!(empty.contains("stages"), "{empty}");
    }

    #[test]
    fn stage_names_must_be_present_short_and_one_line() {
        let empty = error_text("name = \"n\"\n[[stages]]\nname = \"  \"\n");
        assert!(empty.contains("stages[0].name"), "{empty}");
        let two_lines = error_text("name = \"n\"\n[[stages]]\nname = \"a\\nb\"\n");
        assert!(two_lines.contains("stages[0].name"), "{two_lines}");
        let long = format!(
            "name = \"n\"\n[[stages]]\nname = \"{}\"\n",
            "é".repeat(MAX_STAGE_NAME_CHARS + 1)
        );
        assert!(
            error_text(&long).contains(&MAX_STAGE_NAME_CHARS.to_string()),
            "{long}"
        );
        let exact = format!(
            "name = \"n\"\n[[stages]]\nname = \"{}\"\n",
            "é".repeat(MAX_STAGE_NAME_CHARS)
        );
        assert!(Workflow::parse(exact.as_bytes()).is_ok());
    }

    #[test]
    fn the_workflow_name_must_be_present_and_short() {
        let empty = error_text("name = \"\"\n[[stages]]\nname = \"a\"\n");
        assert!(empty.contains("name"), "{empty}");
        let long = format!(
            "name = \"{}\"\n[[stages]]\nname = \"a\"\n",
            "x".repeat(MAX_TITLE_CHARS + 1)
        );
        assert!(error_text(&long).contains("name"), "{long}");
    }

    #[test]
    fn invalid_toml_is_reported_with_its_line() {
        let err = Workflow::parse(b"name = \"n\"\n[[stages\nname = \"a\"\n");
        assert!(
            matches!(err, Err(FormatError::Toml { line: Some(2), .. })),
            "{err:?}"
        );
    }

    #[test]
    fn bytes_that_are_not_utf8_are_rejected() {
        assert_eq!(Workflow::parse(&[0xff, b'a']), Err(FormatError::NotUtf8));
    }

    #[test]
    fn a_byte_order_mark_and_crlf_are_accepted() {
        let mut bytes = "\u{feff}".as_bytes().to_vec();
        bytes.extend_from_slice(EXAMPLE.replace('\n', "\r\n").as_bytes());
        let workflow = Workflow::parse(&bytes).expect("parses");
        assert_eq!(workflow.stages.len(), 2);
    }

    #[test]
    fn instantiate_copies_the_stages_with_fresh_ids_and_status_not_started() {
        let workflow = Workflow::parse(EXAMPLE.as_bytes()).expect("parses");
        let stages = workflow.instantiate();
        assert_eq!(stages.len(), 2);
        for (stage, def) in stages.iter().zip(&workflow.stages) {
            assert_eq!(stage.name, def.name);
            assert_eq!(stage.status, StageStatus::NotStarted);
            assert_eq!(stage.note, def.description);
            assert_eq!(stage.updated, None);
            assert!(stage.extra.is_empty());
            assert!(is_short_id(&stage.id), "{}", stage.id);
        }
        assert_ne!(stages[0].id, stages[1].id);
    }

    #[test]
    fn two_instantiate_calls_give_different_ids() {
        let workflow = Workflow::parse(EXAMPLE.as_bytes()).expect("parses");
        let first = workflow.instantiate();
        let second = workflow.instantiate();
        assert_ne!(first[0].id, second[0].id);
        assert_ne!(first[1].id, second[1].id);
    }

    #[test]
    fn instantiate_gives_distinct_ids_within_one_list() {
        let workflow = Workflow {
            name: "many".to_string(),
            description: None,
            stages: (0..300)
                .map(|i| StageDef {
                    id: None,
                    needs: vec![],
                    name: format!("stage {i}"),
                    description: None,
                })
                .collect(),
        };
        let mut ids: Vec<String> = workflow.instantiate().into_iter().map(|s| s.id).collect();
        assert_eq!(ids.len(), 300);
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), 300);
    }

    #[test]
    fn instantiate_of_the_simple_workflow_is_one_not_started_stage_named_done() {
        let stages = Workflow::simple().instantiate();
        assert_eq!(stages.len(), 1);
        assert_eq!(stages[0].name, "Done");
        assert_eq!(stages[0].status, StageStatus::NotStarted);
    }
}
