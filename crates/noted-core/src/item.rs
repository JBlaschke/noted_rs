//! Items: the model of one `items/<ULID>.md` file, its validation and normalization (§4.2, §5.2).

use std::{collections::HashSet, fmt, net::Ipv6Addr};

use jiff::{Timestamp, civil::Date};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use toml::de::{DeTable, DeValue};
use toml::{Table, Value};

use crate::frontmatter;
use crate::hash::Hash;
use crate::id::ItemId;
use crate::limits;
use crate::position::PosKey;
use crate::repository::Repository;
use crate::todo::{Stage, Todo};

/// What an item is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// A note.
    #[default]
    Note,
    /// A todo: it has the `[todo]` table.
    Todo,
}

/// One item: the front matter and the Markdown body.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    /// Equals the file name. Never changes.
    pub id: ItemId,
    /// Note or todo.
    pub kind: Kind,
    /// One line, 1 to 200 characters.
    pub title: String,
    /// The parent item; `None` for a root item.
    pub parent: Option<ItemId>,
    /// Order among the siblings.
    pub position: PosKey,
    /// Written sorted and without duplicates.
    pub tags: Vec<String>,
    /// Creation time, UTC, whole seconds.
    pub created: jiff::Timestamp,
    /// Time of the last change, UTC, whole seconds.
    pub updated: jiff::Timestamp,
    /// Present exactly when `kind` is `Todo`.
    pub todo: Option<Todo>,
    /// External resources.
    pub resources: Vec<Resource>,
    /// Unknown top-level keys, kept as they are.
    pub extra: toml::Table,
    /// The Markdown body, byte for byte, without the empty line that follows the front matter.
    pub body: String,
}

/// One `[[resources]]` entry: an external link and, optionally, its archived copy, a file, or a
/// repository.
#[derive(Debug, Clone, PartialEq)]
pub struct Resource {
    /// Short id (6 characters of `[a-z0-9]`), unique in the item.
    pub id: String,
    /// Absolute `http` or `https` URL; empty for a file or a repository.
    pub url: String,
    /// The blob of a file resource, written as `sha256:<64 hex>`; `None` for a link.
    pub file: Option<Hash>,
    /// A repository's address as typed; `url` is then empty. Stored as read, never checked here.
    pub git: Option<String>,
    /// The branch or tag that a repository follows; `None` is the default branch.
    pub git_ref: Option<String>,
    /// The commit that a repository is pinned to; `None` is not pinned yet.
    pub git_pin: Option<String>,
    /// Optional title.
    pub title: Option<String>,
    /// Optional Markdown note.
    pub note: Option<String>,
    /// The blob that holds the archived copy; written as `sha256:<64 hex>`.
    pub archive: Option<Hash>,
    /// When the copy was archived.
    pub archived_at: Option<jiff::Timestamp>,
    /// Unknown keys of this `[[resources]]` table, kept as they are.
    pub extra: toml::Table,
}

/// What a resource is, as told by [`Resource::kind`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ResourceKind {
    /// An external link: it has `url`.
    Link,
    /// A file: it has `file`.
    File,
    /// A git repository: it has `git`.
    Repository,
}

impl Resource {
    /// The kind of this resource: `file` present is a file, else `git` present is a repository,
    /// else a link. The one place that tells the kinds apart.
    pub fn kind(&self) -> ResourceKind {
        if self.file.is_some() {
            ResourceKind::File
        } else if self.git.is_some() {
            ResourceKind::Repository
        } else {
            ResourceKind::Link
        }
    }

    /// The stored parts of a repository, as read and unchecked; `Some` when `git` is set.
    pub fn repository(&self) -> Option<Repository<'_>> {
        Some(Repository {
            address: self.git.as_deref()?,
            git_ref: self.git_ref.as_deref(),
            pin: self.git_pin.as_deref(),
        })
    }
}

/// A rule of §4.2 that an item breaks; what `noted doctor` reports.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Problem {
    /// The key the problem is in, for example `title` or `todo.stages[1].id`.
    pub key: String,
    /// What is wrong, as a sentence without a full stop.
    pub message: String,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.key, self.message)
    }
}

/// Why bytes could not be read as an item, a workflow or a config file.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FormatError {
    /// The bytes are not UTF-8.
    #[error("not UTF-8 text")]
    NotUtf8,
    /// An item file that does not start with a `+++` line.
    #[error("no front matter: the file does not start with a +++ line")]
    NoFrontMatter,
    /// An item file whose front matter has no closing `+++` line.
    #[error("the front matter has no closing +++ line")]
    Unterminated,
    /// The TOML does not parse. `line` is 1-based and counts from the start of the file.
    #[error("invalid TOML{}: {message}", .line.map(|l| format!(" in line {l}")).unwrap_or_default())]
    Toml {
        /// The parser's message.
        message: String,
        /// The line of the error, when known.
        line: Option<usize>,
    },
    /// A required key is missing, has the wrong type or, in files that reject unknown keys,
    /// is not known.
    #[error("{key}: {reason}")]
    Field {
        /// The key, for example `todo.stages[0].status`.
        key: String,
        /// What is wrong with it.
        reason: String,
    },
}

impl Item {
    /// Whether these contents require schema 2.
    pub fn needs_schema_2(&self) -> bool {
        let multiline =
            |note: &Option<String>| note.as_ref().is_some_and(|s| s.contains(['\r', '\n']));
        self.todo
            .iter()
            .flat_map(|t| &t.stages)
            .any(|s| !s.needs.is_empty() || multiline(&s.note))
            || self
                .resources
                .iter()
                .any(|r| r.file.is_some() || multiline(&r.note))
    }

    /// Whether these contents require schema 3: a resource has `git`. A `git_ref` or `git_pin`
    /// of a resource without `git` is an unknown key and does not count.
    pub fn needs_schema_3(&self) -> bool {
        self.resources.iter().any(|r| r.git.is_some())
    }

    /// Reads an item file. Tolerant (D21): fails only when the file cannot be understood at
    /// all; broken rules of §4.2 are reported by [`Item::validate`].
    pub fn parse(bytes: &[u8]) -> Result<Item, FormatError> {
        if bytes.len() as u64 > limits::MAX_DOC_BYTES {
            return Err(field(
                "document",
                format!("exceeds {} bytes", limits::MAX_DOC_BYTES),
            ));
        }
        let text = std::str::from_utf8(bytes).map_err(|_| FormatError::NotUtf8)?;
        let (front, body) = frontmatter::split(text)?;
        let table = DeTable::parse(front).map_err(|e| FormatError::Toml {
            line: e.span().map(|span| file_line(front, span.start)),
            message: e.message().into(),
        })?;
        let mut fields = Fields {
            table: own_table(front, table.into_inner())?,
            prefix: String::new(),
        };
        Ok(Item {
            id: fields.required("id")?,
            kind: fields.required("kind")?,
            title: fields.required("title")?,
            parent: fields.optional("parent")?,
            position: fields.required("position")?,
            tags: fields
                .table
                .remove("tags")
                .map(|v| v.try_into().map_err(|e| field("tags", e.message())))
                .transpose()?
                .unwrap_or_default(),
            created: fields.time("created")?.ok_or_else(|| missing("created"))?,
            updated: fields.time("updated")?.ok_or_else(|| missing("updated"))?,
            todo: fields
                .table
                .remove("todo")
                .map(|v| read_todo(Fields::at("todo", v)?))
                .transpose()?,
            resources: fields.entries("resources", read_resource)?,
            extra: fields.table,
            body: body.into(),
        })
    }

    /// Writes the canonical form of §4.2, preserving the stored (possibly stale) todo state.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Front::default();
        out.string("id", &self.id.to_string());
        out.string(
            "kind",
            match self.kind {
                Kind::Note => "note",
                Kind::Todo => "todo",
            },
        );
        out.string("title", &self.title);
        if let Some(parent) = self.parent {
            out.string("parent", &parent.to_string());
        }
        out.string("position", self.position.as_str());
        out.string_set("tags", &self.tags);
        out.time("created", self.created);
        out.time("updated", self.updated);
        out.scalars(&self.extra);
        if let Some(todo) = &self.todo {
            out.todo(todo);
        }
        for resource in &self.resources {
            out.resource(resource);
        }
        out.children("", &self.extra);
        frontmatter::join(&out.0, &self.body).into_bytes()
    }

    /// Canonicalizes labels, prerequisites, notes, derived state and timestamp precision.
    pub fn normalize(&mut self) {
        self.tags.sort_unstable();
        self.tags.dedup();
        truncate_seconds(&mut self.created);
        truncate_seconds(&mut self.updated);
        if let Some(todo) = &mut self.todo {
            todo.state = todo.derived_state();
            for stage in &mut todo.stages {
                stage.needs.sort_unstable();
                stage.needs.dedup();
                normalize_note(&mut stage.note);
                if let Some(time) = &mut stage.updated {
                    truncate_seconds(time);
                }
            }
        }
        for resource in &mut self.resources {
            normalize_note(&mut resource.note);
            if let Some(time) = &mut resource.archived_at {
                truncate_seconds(time);
            }
        }
    }

    /// Every rule of the §4.2 table that this item breaks; empty for a valid item.
    pub fn validate(&self) -> Vec<Problem> {
        let mut problems = Vec::new();
        let mut ids = HashSet::new();
        check_name(&mut problems, "title", &self.title, limits::MAX_TITLE_CHARS);
        if (self.kind == Kind::Todo) != self.todo.is_some() {
            report(
                &mut problems,
                "todo",
                "must be present exactly when kind is todo",
            );
        }
        if self.tags.windows(2).any(|pair| pair[0] >= pair[1]) {
            report(&mut problems, "tags", "must be sorted without duplicates");
        }
        for (i, tag) in self.tags.iter().enumerate() {
            if !is_tag(tag) {
                report(&mut problems, &format!("tags[{i}]"), "invalid tag");
            }
        }
        check_time(&mut problems, "created", self.created);
        check_time(&mut problems, "updated", self.updated);
        if let Some(todo) = &self.todo {
            if todo
                .workflow
                .as_deref()
                .is_some_and(|s| !crate::path::is_slug(s))
            {
                report(&mut problems, "todo.workflow", "invalid workflow slug");
            }
            if todo.state != todo.derived_state() {
                report(
                    &mut problems,
                    "todo.state",
                    format!("stages imply {}", todo.derived_state()),
                );
            }
            if todo.stages.is_empty() {
                report(&mut problems, "todo.stages", "expected at least one stage");
            }
            if todo.due.is_some_and(|d| d.year() < 0) {
                report(&mut problems, "todo.due", "expected a four-digit year");
            }
            for (i, stage) in todo.stages.iter().enumerate() {
                let path = format!("todo.stages[{i}]");
                check_id(&mut problems, &path, &stage.id, &mut ids);
                check_name(
                    &mut problems,
                    &format!("{path}.name"),
                    &stage.name,
                    limits::MAX_STAGE_NAME_CHARS,
                );
                if let Some(time) = stage.updated {
                    check_time(&mut problems, &format!("{path}.updated"), time);
                }
            }
        }
        for (i, r) in self.resources.iter().enumerate() {
            let path = format!("resources[{i}]");
            check_id(&mut problems, &path, &r.id, &mut ids);
            let kind = r.kind();
            if kind == ResourceKind::Link {
                if !is_http_url(&r.url) {
                    report(
                        &mut problems,
                        &format!("{path}.url"),
                        "expected an absolute HTTP or HTTPS URL",
                    );
                }
            } else {
                // The address, the reference and the pin of a repository are not checked here:
                // a stored one that fails its check is read and written back as it is.
                if r.git.is_some() && (r.file.is_some() || !r.url.is_empty()) {
                    report(
                        &mut problems,
                        &format!("{path}.git"),
                        "a resource is a link, a file or a repository",
                    );
                } else if !r.url.is_empty() {
                    report(
                        &mut problems,
                        &format!("{path}.file"),
                        "a resource is a link or a file",
                    );
                }
                let copy = if kind == ResourceKind::File {
                    "a file has no archived copy"
                } else {
                    "a repository has no archived copy"
                };
                if r.archive.is_some() {
                    report(&mut problems, &format!("{path}.archive"), copy);
                }
                if r.archived_at.is_some() {
                    report(&mut problems, &format!("{path}.archived_at"), copy);
                }
            }
            if let Some(time) = r.archived_at {
                check_time(&mut problems, &format!("{path}.archived_at"), time);
            }
        }
        problems
    }

    /// The resource with the given id.
    pub fn resource(&self, id: &str) -> Option<&Resource> {
        self.resources.iter().find(|resource| resource.id == id)
    }
}

// TOML's tables sort every key. Keep the schema order for known fields, and use
// the TOML value formatter for quoting, numbers and date/time literals.
#[derive(Default)]
struct Front(String);

impl Front {
    fn header(&mut self, path: &str, array: bool) {
        self.0.push_str(if array { "\n[[" } else { "\n[" });
        self.0.push_str(path);
        self.0.push_str(if array { "]]\n" } else { "]\n" });
    }

    fn value(&mut self, key: &str, value: &Value) {
        self.0.push_str(&toml_key(key));
        self.0.push_str(" = ");
        inline_value(&mut self.0, value);
        self.0.push('\n');
    }

    fn string(&mut self, key: &str, value: &str) {
        self.value(key, &Value::String(value.into()));
    }
    fn string_set(&mut self, key: &str, values: &[String]) {
        if !values.is_empty() {
            let mut sorted: Vec<_> = values.iter().map(String::as_str).collect();
            sorted.sort_unstable();
            sorted.dedup();
            self.value(key, &Value::from(sorted));
        }
    }
    fn optional(&mut self, key: &str, value: &Option<String>) {
        if let Some(s) = value {
            self.string(key, s);
        }
    }
    fn time(&mut self, key: &str, time: Timestamp) {
        self.string(key, &format!("{time:.0}"));
    }

    fn todo(&mut self, todo: &Todo) {
        self.header("todo", false);
        self.optional("workflow", &todo.workflow);
        self.string("state", todo.state.as_str());
        if let Some(due) = todo.due {
            self.string("due", &due.to_string());
        }
        if let Some(rank) = &todo.rank {
            self.string("rank", rank.as_str());
        }
        self.scalars(&todo.extra);
        for stage in &todo.stages {
            self.header("todo.stages", true);
            self.string("id", &stage.id);
            self.string("name", &stage.name);
            self.string("status", stage.status.as_str());
            self.string_set("needs", &stage.needs);
            self.optional("note", &stage.note);
            if let Some(time) = stage.updated {
                self.time("updated", time);
            }
            self.scalars(&stage.extra);
            self.children("todo.stages", &stage.extra);
        }
        self.children("todo", &todo.extra);
    }

    fn resource(&mut self, resource: &Resource) {
        self.header("resources", true);
        self.string("id", &resource.id);
        // Every key of an invalid resource is written, so that nothing is dropped silently.
        if resource.kind() == ResourceKind::Link || !resource.url.is_empty() {
            self.string("url", &resource.url);
        }
        if let Some(hash) = resource.file {
            self.string("file", &format!("sha256:{hash}"));
        }
        self.optional("git", &resource.git);
        self.optional("git_ref", &resource.git_ref);
        self.optional("git_pin", &resource.git_pin);
        self.optional("title", &resource.title);
        self.optional("note", &resource.note);
        if let Some(hash) = resource.archive {
            self.string("archive", &format!("sha256:{hash}"));
        }
        if let Some(time) = resource.archived_at {
            self.time("archived_at", time);
        }
        self.scalars(&resource.extra);
        self.children("resources", &resource.extra);
    }

    fn scalars(&mut self, table: &Table) {
        for (key, value) in table {
            if !is_section(value) {
                self.value(key, value);
            }
        }
    }

    fn children(&mut self, parent: &str, table: &Table) {
        for (key, value) in table.iter().filter(|(_, v)| is_section(v)) {
            let key = toml_key(key);
            let path = if parent.is_empty() {
                key
            } else {
                format!("{parent}.{key}")
            };
            match value {
                Value::Table(t) => self.section(&path, t, false),
                Value::Array(a) => {
                    for t in a.iter().filter_map(Value::as_table) {
                        self.section(&path, t, true);
                    }
                }
                _ => (),
            }
        }
    }

    fn section(&mut self, path: &str, table: &Table, array: bool) {
        if array || table.is_empty() || table.values().any(|v| !is_section(v)) {
            self.header(path, array);
            self.scalars(table);
        }
        self.children(path, table);
    }
}

fn is_section(value: &Value) -> bool {
    value.is_table()
        || value
            .as_array()
            .is_some_and(|a| !a.is_empty() && a.iter().all(Value::is_table))
}

fn toml_key(key: &str) -> String {
    if !key.is_empty()
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        key.into()
    } else {
        basic_string(key)
    }
}

fn basic_string(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_ascii_control() => out.push_str(&format!("\\u{:04X}", c as u32)),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

fn inline_value(out: &mut String, value: &Value) {
    match value {
        Value::String(s) if s.lines().any(|l| l == frontmatter::FENCE) && s.contains('\n') => {
            out.push_str(&basic_string(s))
        }
        Value::Array(values) => {
            out.push('[');
            for (i, v) in values.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                inline_value(out, v);
            }
            out.push(']');
        }
        // Tables within mixed or nested arrays cannot use a table header.
        Value::Table(table) => {
            out.push('{');
            for (i, (k, v)) in table.iter().enumerate() {
                out.push_str(if i == 0 { " " } else { ", " });
                out.push_str(&toml_key(k));
                out.push_str(" = ");
                inline_value(out, v);
            }
            if !table.is_empty() {
                out.push(' ');
            }
            out.push('}');
        }
        _ => out.push_str(&value.to_string()),
    }
}

fn field(key: &str, reason: impl Into<String>) -> FormatError {
    FormatError::Field {
        key: key.into(),
        reason: reason.into(),
    }
}

fn missing(key: &str) -> FormatError {
    field(key, "required key is missing")
}

fn file_line(front: &str, offset: usize) -> usize {
    2 + front.bytes().take(offset).filter(|&b| b == b'\n').count()
}

fn truncate_seconds(time: &mut Timestamp) {
    // Jiff's as_second truncates toward the epoch, not toward the preceding second.
    let second = time.as_second() - i64::from(time.subsec_nanosecond() < 0);
    *time = Timestamp::from_second(second).unwrap_or(*time);
}

// Going through Serde's untyped data model here confuses literal tables whose
// first key is `$__toml_private_datetime` with TOML's native datetime value.
fn own_table(front: &str, table: DeTable<'_>) -> Result<Table, FormatError> {
    table
        .into_iter()
        .map(|(k, v)| Ok((k.into_inner().into_owned(), own_value(front, v)?)))
        .collect()
}

fn own_value(front: &str, value: toml::Spanned<DeValue<'_>>) -> Result<Value, FormatError> {
    let start = value.span().start;
    let invalid = |message: &str| FormatError::Toml {
        line: Some(file_line(front, start)),
        message: message.into(),
    };
    Ok(match value.into_inner() {
        DeValue::String(s) => Value::String(s.into_owned()),
        DeValue::Integer(i) => Value::Integer(
            i64::from_str_radix(i.as_str(), i.radix())
                .map_err(|_| invalid("integer is out of range"))?,
        ),
        DeValue::Float(f) => {
            Value::Float(f.as_str().parse().map_err(|_| invalid("invalid float"))?)
        }
        DeValue::Boolean(b) => Value::Boolean(b),
        DeValue::Datetime(d) => Value::Datetime(d),
        DeValue::Array(a) => Value::Array(
            a.into_iter()
                .map(|v| own_value(front, v))
                .collect::<Result<_, _>>()?,
        ),
        DeValue::Table(t) => Value::Table(own_table(front, t)?),
    })
}

// Remove only the fields understood by this schema. The remaining table becomes `extra`.
struct Fields {
    table: Table,
    prefix: String,
}

impl Fields {
    fn at(key: &str, value: Value) -> Result<Self, FormatError> {
        let Value::Table(table) = value else {
            return Err(field(key, "expected a table"));
        };
        Ok(Self {
            table,
            prefix: format!("{key}."),
        })
    }

    fn optional<T: DeserializeOwned>(&mut self, key: &str) -> Result<Option<T>, FormatError> {
        self.table
            .remove(key)
            .map(|v| {
                if !v.is_str() {
                    return Err(field(&format!("{}{key}", self.prefix), "expected a string"));
                }
                v.try_into()
                    .map_err(|e| field(&format!("{}{key}", self.prefix), e.message()))
            })
            .transpose()
    }

    fn required<T: DeserializeOwned>(&mut self, key: &str) -> Result<T, FormatError> {
        self.optional(key)?
            .ok_or_else(|| missing(&format!("{}{key}", self.prefix)))
    }

    fn entries<T>(
        &mut self,
        key: &str,
        read: fn(Fields) -> Result<T, FormatError>,
    ) -> Result<Vec<T>, FormatError> {
        let Some(value) = self.table.remove(key) else {
            return Ok(Vec::new());
        };
        let path = format!("{}{key}", self.prefix);
        let Value::Array(entries) = value else {
            return Err(field(&path, "expected an array of tables"));
        };
        entries
            .into_iter()
            .enumerate()
            .map(|(i, entry)| read(Fields::at(&format!("{path}[{i}]"), entry)?))
            .collect()
    }

    fn datetime(&mut self, key: &str) -> Result<Option<toml::value::Datetime>, FormatError> {
        self.table
            .remove(key)
            .map(|v| match v {
                Value::Datetime(dt) => Ok(dt),
                Value::String(s) => s
                    .parse()
                    .map_err(|_| field(&format!("{}{key}", self.prefix), "invalid date or time")),
                _ => Err(field(
                    &format!("{}{key}", self.prefix),
                    "expected a date or time",
                )),
            })
            .transpose()
    }

    fn time(&mut self, key: &str) -> Result<Option<Timestamp>, FormatError> {
        self.datetime(key)?
            .map(|dt| {
                dt.to_string().parse().map_err(|_| {
                    field(
                        &format!("{}{key}", self.prefix),
                        "expected a timestamp with a UTC offset",
                    )
                })
            })
            .transpose()
    }
}

fn read_todo(mut fields: Fields) -> Result<Todo, FormatError> {
    let due = fields
        .datetime("due")?
        .map(|dt| {
            if dt.time.is_some() {
                return Err(field("todo.due", "expected a date without a time"));
            }
            dt.to_string()
                .parse::<Date>()
                .map_err(|_| field("todo.due", "invalid date"))
        })
        .transpose()?;
    Ok(Todo {
        rank: fields.optional("rank")?,
        workflow: fields.optional("workflow")?,
        state: fields.required("state")?,
        due,
        stages: fields.entries("stages", read_stage)?,
        extra: fields.table,
    })
}

fn read_stage(mut fields: Fields) -> Result<Stage, FormatError> {
    Ok(Stage {
        needs: fields
            .table
            .remove("needs")
            .map(|value| {
                value
                    .try_into()
                    .map_err(|e| field(&format!("{}needs", fields.prefix), e.message()))
            })
            .transpose()?
            .unwrap_or_default(),
        id: fields.required("id")?,
        name: fields.required("name")?,
        status: fields.required("status")?,
        note: fields.optional("note")?,
        updated: fields.time("updated")?,
        extra: fields.table,
    })
}

fn read_hash(fields: &mut Fields, key: &str) -> Result<Option<Hash>, FormatError> {
    fields
        .optional::<String>(key)?
        .map(|s| {
            s.strip_prefix("sha256:")
                .and_then(|hex| hex.parse().ok())
                .ok_or_else(|| {
                    field(
                        &format!("{}{key}", fields.prefix),
                        "expected sha256: followed by a SHA-256 hash",
                    )
                })
        })
        .transpose()
}

fn read_resource(mut fields: Fields) -> Result<Resource, FormatError> {
    let archive = read_hash(&mut fields, "archive")?;
    let file = read_hash(&mut fields, "file")?;
    let id = fields.required("id")?;
    let git = fields.optional::<String>("git")?;
    // Without `git`, `git_ref` and `git_pin` are unknown keys of any type and stay in `extra`.
    let (git_ref, git_pin) = if git.is_some() {
        (fields.optional("git_ref")?, fields.optional("git_pin")?)
    } else {
        (None, None)
    };
    let url = match fields.optional::<String>("url")? {
        Some(url) => url,
        None if file.is_some() || git.is_some() => String::new(),
        None => return Err(missing(&format!("{}url", fields.prefix))),
    };
    Ok(Resource {
        id,
        url,
        file,
        git,
        git_ref,
        git_pin,
        title: fields.optional("title")?,
        note: fields.optional("note")?,
        archive,
        archived_at: fields.time("archived_at")?,
        extra: fields.table,
    })
}

/// Whether `s` is a valid tag: `^[a-z0-9][a-z0-9_-]{0,31}$`.
pub fn is_tag(s: &str) -> bool {
    let alnum = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    s.len() <= limits::MAX_TAG_CHARS
        && s.bytes().next().is_some_and(alnum)
        && s.bytes().all(|b| alnum(b) || matches!(b, b'_' | b'-'))
}

fn report(out: &mut Vec<Problem>, key: &str, message: impl Into<String>) {
    out.push(Problem {
        key: key.into(),
        message: message.into(),
    });
}

fn check_name(out: &mut Vec<Problem>, key: &str, s: &str, max: usize) {
    if s.is_empty() || s.chars().count() > max {
        report(out, key, format!("expected 1 to {max} characters"));
    }
    if s.contains(['\r', '\n']) {
        report(out, key, "expected one line");
    }
}

fn check_time(out: &mut Vec<Problem>, key: &str, time: Timestamp) {
    if time.subsec_nanosecond() != 0 {
        report(out, key, "expected whole seconds");
    }
    if time.to_string().starts_with('-') {
        report(out, key, "expected a four-digit UTC year");
    }
}

fn normalize_note(note: &mut Option<String>) {
    if let Some(text) = note {
        text.truncate(text.trim_end_matches(['\r', '\n']).len());
        if text.trim().is_empty() {
            *note = None;
        }
    }
}

fn check_id<'a>(out: &mut Vec<Problem>, path: &str, id: &'a str, seen: &mut HashSet<&'a str>) {
    if !crate::id::is_short_id(id) {
        report(out, &format!("{path}.id"), "invalid short id");
    }
    if !seen.insert(id) {
        report(out, &format!("{path}.id"), "duplicate short id");
    }
}

/// The spelling that `is_http_url` accepts for an address as a person pastes it (M11): what
/// `ops::add_resource` and `ops::edit_resource` store, so that a command can match typed text
/// against a stored address.
///
/// Tabs and line breaks go (a wrapped paste), then the blanks around it. After the authority
/// of an `http` or `https` address, every character that `is_http_url` refuses (a control
/// character, white space, one of `\ < > " ` { } | ^`) becomes the `%XX` of its UTF-8 bytes,
/// and a `%` that starts no escape becomes `%25`. Nothing else changes: the scheme and the
/// authority are left for the validator, escapes are not decoded or re-cased, and an address
/// that `is_http_url` accepts comes back byte for byte.
pub fn address_as_pasted(raw: &str) -> String {
    let joined: String = raw
        .chars()
        .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
        .collect();
    let address = joined.trim_matches(|c: char| c.is_whitespace() || c.is_ascii_control());
    let Some((scheme, rest)) = address.split_once("://") else {
        return address.to_owned();
    };
    if !(scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")) {
        return address.to_owned();
    }
    let (authority, tail) = rest.split_at(rest.find(['/', '?', '#']).unwrap_or(rest.len()));
    let mut out = String::with_capacity(address.len() + 16);
    out.push_str(scheme);
    out.push_str("://");
    out.push_str(authority);
    let bytes = tail.as_bytes();
    for (i, c) in tail.char_indices() {
        if c == '%' {
            let escape = bytes.get(i + 1).is_some_and(u8::is_ascii_hexdigit)
                && bytes.get(i + 2).is_some_and(u8::is_ascii_hexdigit);
            out.push_str(if escape { "%" } else { "%25" });
        } else if refused_in_address(c) {
            let mut utf8 = [0; 4];
            for byte in c.encode_utf8(&mut utf8).bytes() {
                out.push_str(&format!("%{byte:02X}"));
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn refused_in_address(c: char) -> bool {
    c.is_control() || c.is_whitespace() || "\\<>\"`{}|^".contains(c)
}

// Validate the stored spelling, without resolving a host or repairing a malformed URL.
fn is_http_url(s: &str) -> bool {
    let Some((scheme, rest)) = s.split_once("://") else {
        return false;
    };
    if !(scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
        || rest.chars().any(refused_in_address)
    {
        return false;
    }
    let mut bytes = rest.bytes();
    while let Some(b) = bytes.next() {
        if b == b'%'
            && !(bytes.next().is_some_and(|c| c.is_ascii_hexdigit())
                && bytes.next().is_some_and(|c| c.is_ascii_hexdigit()))
        {
            return false;
        }
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host_port = authority
        .split_once('@')
        .map_or(authority, |(_, tail)| tail);
    if host_port.contains('@') {
        return false;
    }
    let port = if let Some(literal) = host_port.strip_prefix('[') {
        let Some((addr, suffix)) = literal.split_once(']') else {
            return false;
        };
        if addr.parse::<Ipv6Addr>().is_err() {
            return false;
        }
        if suffix.is_empty() {
            return true;
        }
        let Some(port) = suffix.strip_prefix(':') else {
            return false;
        };
        Some(port)
    } else {
        let (host, port) = host_port
            .split_once(':')
            .map_or((host_port, None), |(host, port)| (host, Some(port)));
        if host.is_empty() || host.contains(['[', ']']) {
            return false;
        }
        port
    };
    port.is_none_or(|p| {
        p.is_empty() || (p.bytes().all(|b| b.is_ascii_digit()) && p.parse::<u16>().is_ok())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::todo::{StageStatus, TodoState};
    use proptest::prelude::*;

    const NOTE: &str = "id = '00000000000000000000000000'\nkind = 'note'\ntitle = 'Example'\nposition = 'U'\ncreated = '2020-01-02T00:00:00Z'\nupdated = '2020-01-02T00:00:00Z'\n";

    fn read(front: &str) -> Result<Item, FormatError> {
        Item::parse(frontmatter::join(front, "").as_bytes())
    }
    fn note() -> Item {
        read(NOTE).unwrap()
    }

    #[test]
    fn bom_crlf_and_body_bytes() {
        let body = "\r\n# Heading\r\n+++\r\n\0end";
        let text = format!(
            "\u{feff}+++\r\n{}+++\r\n\r\n{body}",
            NOTE.replace('\n', "\r\n")
        );
        let item = Item::parse(text.as_bytes()).unwrap();
        assert_eq!(item.body, body);
        let canonical = String::from_utf8(item.to_bytes()).unwrap();
        assert!(canonical.starts_with("+++\nid = "));
        assert!(canonical.ends_with(&format!("\n+++\n\n{body}")));
        assert!(!frontmatter::split(&canonical).unwrap().0.contains('\r'));
    }

    #[test]
    fn unreadable_input_has_a_precise_error() {
        for (original, wrong, key_name) in [
            ("kind = 'note'", "kind = {note = {}}", "kind"),
            ("title = 'Example'", "title = 2020-01-02", "title"),
        ] {
            assert!(
                matches!(read(&NOTE.replace(original, wrong)), Err(FormatError::Field { key, .. }) if key == key_name)
            );
        }
        assert_eq!(Item::parse(b""), Err(FormatError::NoFrontMatter));
        assert_eq!(
            Item::parse(b"+++\nid = 1\n"),
            Err(FormatError::Unterminated)
        );
        assert_eq!(Item::parse(b"+++\n+++\n\xff"), Err(FormatError::NotUtf8));
        assert!(matches!(
            read("key = 'unescaped\0'"),
            Err(FormatError::Toml { line: Some(2), .. })
        ));
        assert!(matches!(
            read("x = 1\r\nx = 2"),
            Err(FormatError::Toml { line: Some(3), .. })
        ));
        for (extra, expected) in [
            ("tags = 1", "tags"),
            ("resources = [1]", "resources[0]"),
            (
                "[todo]\nstate='open'\n[[todo.stages]]\nid='abcdef'\nname='name'\nstatus=1",
                "todo.stages[0].status",
            ),
            ("[[resources]]\narchive='x'", "resources[0].archive"),
        ] {
            assert!(
                matches!(read(&format!("{NOTE}{extra}")), Err(FormatError::Field { key, .. }) if key == expected)
            );
        }
    }

    #[test]
    fn dates_and_offset_timestamps_become_utc_strings() {
        let front = NOTE.replace("'2020-01-02T00:00:00Z'", "2020-01-02T02:30:00+02:30");
        let mut item = read(&format!("{front}[todo]\nstate='open'\ndue=2027-05-12\n[[todo.stages]]\nid='stage1'\nname='one'\nstatus='blocked'\nupdated=1969-12-31T23:59:59.9Z\n[[resources]]\nid='res123'\nurl='https://example.org'\narchived_at=2020-01-02T00:00:00Z")).unwrap();
        let bytes = item.to_bytes();
        let text = std::str::from_utf8(&bytes).unwrap();
        for key in ["created", "updated", "archived_at"] {
            assert!(text.contains(&format!("{key} = \"2020-01-02T00:00:00Z\"")));
        }
        assert!(text.contains("due = \"2027-05-12\""));
        assert!(text.contains("updated = \"1969-12-31T23:59:59Z\""));
        item.normalize();
        assert_eq!(Item::parse(&bytes).unwrap(), item);
        for bad in ["2020-01-02", "13:24:01", "2020-01-02T13:24:01"] {
            assert!(
                matches!(read(&NOTE.replace("'2020-01-02T00:00:00Z'", bad)), Err(FormatError::Field { key, .. }) if key == "created")
            );
        }
        assert!(
            read(&format!(
                "{NOTE}[todo]\nstate='open'\ndue=2027-05-12T01:00:00Z"
            ))
            .is_err()
        );
    }

    #[test]
    fn extra_values_survive_at_every_level_in_canonical_order() {
        let extra = r#"top = { child = [{"odd.key" = [1, {nested = true}]}] }
when = 2000-01-02T03:04:05+02:00
number = 1.25
empty = []
[todo]
state='open'
data = { enabled = true }
scale = 5
[[todo.stages]]
id='stage1'
name='one'
status='blocked'
more = [{date=2000-01-02}, {}]
[[resources]]
id='res123'
url='https://example.org'
more = {"odd.key" = []}
"#;
        let item = read(&format!("{NOTE}{extra}")).unwrap();
        assert!(item.extra["when"].is_datetime());
        let text = String::from_utf8(item.to_bytes()).unwrap();
        let mut tail = text.as_str();
        for part in [
            "empty = []",
            "number = 1.25",
            "when = 2000",
            "\n\n[todo]\n",
            "scale = 5",
            "\n\n[[todo.stages]]\n",
            "\n\n[[todo.stages.more]]\ndate = 2000-01-02",
            "\n\n[[todo.stages.more]]\n",
            "\n[todo.data]\n",
            "\n\n[[resources]]\n",
            "\n\n[resources.more]\n\"odd.key\" = []",
            "\n\n[[top.child]]\n\"odd.key\" = [1, { nested = true }]",
        ] {
            tail = tail
                .split_once(part)
                .unwrap_or_else(|| panic!("missing {part:?} in {tail}"))
                .1;
        }
        assert_eq!(Item::parse(text.as_bytes()).unwrap(), item);
        // NaN is a TOML float but IEEE NaN != NaN. Compare its spelling on successive writes.
        let nan = read(&format!("{NOTE}value = nan")).unwrap().to_bytes();
        assert_eq!(Item::parse(&nan).unwrap().to_bytes(), nan);
    }

    #[test]
    fn arbitrary_quoted_keys_remain_table_keys() {
        let front = format!("{NOTE}[extension]\n'$__toml_private_datetime' = '2000-01-02'\n");
        let item = read(&front).unwrap();
        assert!(item.extra["extension"].is_table());
        assert_eq!(Item::parse(&item.to_bytes()).unwrap(), item);
    }

    #[test]
    fn deeply_nested_front_matter_returns_a_parse_error() {
        let front = format!("{NOTE}x = {}0{}", "[".repeat(10_000), "]".repeat(10_000));
        assert!(matches!(read(&front), Err(FormatError::Toml { .. })));
    }

    #[test]
    fn absolute_resource_urls_require_a_host_and_valid_port() {
        for valid in [
            "http://localhost",
            "HTTPS://example.org:44/a%20b?q=α#section",
            "http://[::1]:8080/",
        ] {
            assert!(is_http_url(valid), "{valid}");
        }
        for invalid in [
            "http:x",
            "//h/p",
            "ftp://example.org",
            "http:///path",
            "https://:123",
            "https://[bad]/",
            "http://h:bad",
            "http://h:65536",
            "https://x/a b",
            "https://x/%xx",
        ] {
            assert!(!is_http_url(invalid), "{invalid}");
        }
    }

    // The rule of `DESIGN.md` §4.2 "An address as it is pasted", row by row.
    #[test]
    fn a_pasted_address_is_stored_as_a_browser_would_encode_it() {
        let rows: &[(&str, &str)] = &[
            // blanks around it, a wrapped paste
            ("  https://example.org/a  ", "https://example.org/a"),
            ("\thttps://example.org/a\r\n", "https://example.org/a"),
            (
                "https://example.org/a\n/b\tc\r\n?d=e",
                "https://example.org/a/bc?d=e",
            ),
            ("https://exam\nple.org/x", "https://example.org/x"),
            ("\u{a0}https://example.org/\u{2003}", "https://example.org/"),
            // a space or another refused character inside
            ("https://example.org/a b", "https://example.org/a%20b"),
            (
                "https://example.org/?q=a b&r=c d#e f",
                "https://example.org/?q=a%20b&r=c%20d#e%20f",
            ),
            (
                "https://example.org/a\u{a0}b",
                "https://example.org/a%C2%A0b",
            ),
            (
                "https://example.org/\u{7}\u{7f}x",
                "https://example.org/%07%7Fx",
            ),
            (
                "https://example.org/\u{2028}x",
                "https://example.org/%E2%80%A8x",
            ),
            // the nine characters, in the path, the query and the fragment
            (
                "https://example.org/\"<>`{}|^\\",
                "https://example.org/%22%3C%3E%60%7B%7D%7C%5E%5C",
            ),
            (
                "https://example.org/?q=\"<>`{}|^\\",
                "https://example.org/?q=%22%3C%3E%60%7B%7D%7C%5E%5C",
            ),
            (
                "https://example.org/#\"<>`{}|^\\",
                "https://example.org/#%22%3C%3E%60%7B%7D%7C%5E%5C",
            ),
            (
                "https://example.org?c={\"a\":{\"b\":true}}",
                "https://example.org?c=%7B%22a%22:%7B%22b%22:true%7D%7D",
            ),
            // a % that starts no escape is a literal percent sign
            ("https://example.org/50%", "https://example.org/50%25"),
            ("https://example.org/%zz", "https://example.org/%25zz"),
            ("https://example.org/%4", "https://example.org/%254"),
            ("https://example.org/%4{", "https://example.org/%254%7B"),
            ("https://example.org/% 41", "https://example.org/%25%2041"),
            // escapes are neither decoded nor re-cased, nothing else is cleaned
            (
                "https://example.org/%7b%7D%41",
                "https://example.org/%7b%7D%41",
            ),
            (
                "https://example.org/p?utm_source=x&b=1&a=2",
                "https://example.org/p?utm_source=x&b=1&a=2",
            ),
            (
                "https://example.org/a'b(c)*;,~!$",
                "https://example.org/a'b(c)*;,~!$",
            ),
            // scheme and authority are left to the validator
            ("HTTPS://Example.ORG:8080/A", "HTTPS://Example.ORG:8080/A"),
            ("https://exa mple.org/a b", "https://exa mple.org/a%20b"),
            ("https://exa{mple.org/a b", "https://exa{mple.org/a%20b"),
            ("https://user:pw@host/a b", "https://user:pw@host/a%20b"),
            ("https://host\\a b", "https://host\\a b"),
            ("ftp://example.org/a b", "ftp://example.org/a b"),
            ("javascript:alert(\"x y\")", "javascript:alert(\"x y\")"),
            ("example.org/a b", "example.org/a b"),
            ("", ""),
            ("   ", ""),
        ];
        for (input, stored) in rows {
            let got = address_as_pasted(input);
            assert_eq!(got, *stored, "{input:?}");
            assert_eq!(address_as_pasted(&got), got, "idempotent: {input:?}");
        }
        for accepted in [
            "https://example.org/a%20b",
            "https://example.org?c=%7B%22a%22:%7B%22b%22:true%7D%7D",
            "https://example.org/50%25",
        ] {
            assert!(is_http_url(accepted), "{accepted}");
        }
        for refused in [
            "https://exa mple.org/a%20b",
            "https://exa{mple.org/a%20b",
            "https://host\\a b",
            "ftp://example.org/a%20b",
            "example.org/a%20b",
            "",
        ] {
            assert!(!is_http_url(&address_as_pasted(refused)), "{refused}");
        }
    }

    #[test]
    fn an_address_that_is_valid_is_stored_byte_for_byte() {
        for valid in [
            "http://localhost",
            "HTTPS://example.org:44/a%20b?q=α#section",
            "http://[::1]:8080/",
            "https://example.org/a%2fb%2Fc?x=%7B%22y%22%7D&z=1#%E2%82%AC",
            "https://user:pw@example.org/p'q(r)*;,~!$&=+:@?/#/?",
            "https://example.org/\u{feff}ü/日本語?q=ü",
        ] {
            assert!(is_http_url(valid), "{valid}");
            assert_eq!(address_as_pasted(valid), valid);
        }
    }

    // The head of an address that the validator accepts: a scheme in any case, optional
    // userinfo, a name or an IPv6 literal, an optional port.
    fn valid_head() -> impl Strategy<Value = String> {
        (
            prop::sample::select(vec!["http", "https", "HTTP", "HttpS"]),
            prop::option::of("[a-z0-9]{1,6}(:[a-z0-9]{1,6})?@"),
            prop_oneof![
                "[a-z0-9.-]{1,12}",
                Just("[::1]".to_owned()),
                Just("[2001:db8::1]".to_owned()),
            ],
            prop::option::of("[0-9]{1,4}"),
        )
            .prop_map(|(scheme, userinfo, host, port)| {
                format!(
                    "{scheme}://{}{host}{}",
                    userinfo.unwrap_or_default(),
                    port.map(|p| format!(":{p}")).unwrap_or_default()
                )
            })
    }

    // Tails: the characters a person may paste, those the rule rewrites, and the hard ones.
    fn any_tail() -> impl Strategy<Value = String> {
        prop::collection::vec(
            prop::sample::select(vec![
                "a", "Z", "0", "%", "%4", "%41", "%7b", "%zz", " ", "\t", "\n", "\r\n", "\"", "<",
                ">", "`", "{", "}", "|", "^", "\\", "/", "?", "#", "&", "=", ":", "α", "日", "😀",
                "\u{a0}", "\u{85}", "\u{2003}", "\u{7}", "\u{2028}", "'", "~", "@",
            ]),
            0..40,
        )
        .prop_map(|atoms| atoms.concat())
    }

    // Tails that the validator accepts, so that the "untouched" branch runs.
    fn valid_tail() -> impl Strategy<Value = String> {
        prop::collection::vec(
            prop::sample::select(vec![
                "a", "Z", "0", "%41", "%7b", "%2F", "/", "?", "#", "&", "=", ":", "α", "日", "😀",
                "'", "~", "@", "(", ")", "*", ";", ",", "!", "$", "+", "[", "]",
            ]),
            0..40,
        )
        .prop_map(|atoms| atoms.concat())
    }

    // Blanks around a paste, ASCII and not.
    fn blanks() -> impl Strategy<Value = String> {
        prop::collection::vec(
            prop::sample::select(vec![
                " ", "\t", "\n", "\r", "\u{a0}", "\u{85}", "\u{2003}", "\u{7}",
            ]),
            0..4,
        )
        .prop_map(|atoms| atoms.concat())
    }

    proptest! {
        #[test]
        fn a_rewritten_address_is_stable_and_accepted_when_its_head_is(
            head in valid_head(),
            sep in prop::sample::select(vec!["/", "?", "#"]),
            tail in any_tail(),
            before in blanks(),
            after in blanks(),
        ) {
            let raw = format!("{before}{head}{sep}{tail}{after}");
            let stored = address_as_pasted(&raw);
            prop_assert_eq!(address_as_pasted(&stored), stored.clone());
            prop_assert!(is_http_url(&stored), "{:?} -> {:?}", raw, stored);
            if is_http_url(&raw) {
                prop_assert_eq!(&stored, &raw);
            }
        }

        #[test]
        fn a_valid_address_is_stored_byte_for_byte(
            head in valid_head(),
            sep in prop::sample::select(vec!["/", "?", "#"]),
            tail in valid_tail(),
        ) {
            let raw = format!("{head}{sep}{tail}");
            prop_assert!(is_http_url(&raw), "the strategy must give a valid address: {:?}", raw);
            prop_assert_eq!(address_as_pasted(&raw), raw);
        }

        #[test]
        fn any_text_is_stable_and_what_is_accepted_is_untouched(raw in "\\PC{0,60}|[ -~\t\n\r]{0,60}") {
            let stored = address_as_pasted(&raw);
            prop_assert_eq!(address_as_pasted(&stored), stored.clone());
            if is_http_url(&raw) {
                prop_assert_eq!(&stored, &raw);
            }
        }
    }

    #[test]
    fn mismatched_kind_and_empty_checklist_are_readable() {
        let note_with_todo = read(&format!("{NOTE}[todo]\nstate='open'")).unwrap();
        let keys: Vec<_> = note_with_todo
            .validate()
            .into_iter()
            .map(|p| p.key)
            .collect();
        assert_eq!(keys, ["todo", "todo.state", "todo.stages"]);
        let todo_without_table = read(&NOTE.replace("'note'", "'todo'")).unwrap();
        assert_eq!(todo_without_table.validate()[0].key, "todo");
    }

    #[test]
    fn validation_collects_independent_problems() {
        let extra = "tags=['b','a','a','oops!']\n[todo]\nworkflow='bad slug'\nstate='cancelled'\n[[todo.stages]]\nid='stage1'\nname=''\nstatus='done'\n[[todo.stages]]\nid='stage1'\nname='step'\nnote='bad\\nline'\nstatus='skipped'\n[[resources]]\nid='res123'\nurl='relative'\n[[resources]]\nid='res123'\nurl='https://example.org'";
        let mut item =
            read(&format!("{NOTE}{extra}").replace("'bad\\nline'", "\"bad\\nline\"")).unwrap();
        item.title = "x".repeat(limits::MAX_TITLE_CHARS + 1);
        assert_eq!(
            item.validate()
                .into_iter()
                .map(|p| p.key)
                .collect::<Vec<_>>(),
            [
                "title",
                "todo",
                "tags",
                "tags[3]",
                "todo.workflow",
                "todo.stages[0].name",
                "todo.stages[1].id",
                "resources[0].url",
                "resources[1].id"
            ]
        );
        item.normalize();
        assert_eq!(item.tags, ["a", "b", "oops!"]);
        assert_eq!(item.todo.unwrap().state, TodoState::Cancelled);
    }

    #[test]
    fn size_limit_covers_front_and_body() {
        let limit = limits::MAX_DOC_BYTES as usize;
        for body in [false, true] {
            let mut text = if body {
                frontmatter::join(NOTE, "x")
            } else {
                format!("+++\n{NOTE}#")
            };
            let closing = if body { "" } else { "\n+++\n" };
            text.push_str(&"a".repeat(limit - text.len() - closing.len()));
            text.push_str(closing);
            assert!(Item::parse(text.as_bytes()).is_ok());
            text.push('x');
            assert!(
                matches!(Item::parse(text.as_bytes()), Err(FormatError::Field { key, .. }) if key == "document")
            );
        }
    }

    fn unusual_text() -> impl Strategy<Value = String> {
        prop_oneof![
            any::<String>(),
            prop::sample::select(vec![
                "",
                "\n+++\n",
                "x\r\n+++\n",
                "start\r\n+++\r\nend",
                "head\n''' and \"\"\" and \\ and \0\n",
                "x\t\0\u{7f}",
                "a🦀שלום",
                "a\"b\\c'd",
                "'''\"\"\"\\"
            ])
            .prop_map(str::to_owned)
        ]
    }

    proptest! {
        // Whole-second four-digit UTC times, sorted unique tags, document-sized text,
        // unknown-only extra keys and non-NaN values: model equality is defined on these.
        #[test]
        fn generated_items_round_trip(
            title in unusual_text(), body in unusual_text(), extra in unusual_text(),
            random in any::<u128>(), seconds in -2_000_000_000i64..2_000_000_000,
            statuses in prop::option::of(prop::collection::vec(0usize..5, 1..6)),
            archived in prop::option::of(any::<[u8; 32]>()),
            tags in prop::collection::btree_set("[a-z]{1,5}", 0..6),
            needs in prop::collection::btree_set("[a-z0-9]{6}", 0..6),
            rank in prop::option::of("[A-Za-z0-9]{1,8}"),
            text in prop::option::of(unusual_text()),
            repository in prop::option::of(
                (unusual_text(), prop::option::of(unusual_text()), prop::option::of(unusual_text()))
            ),
        ) {
            let mut item = note();
            item.id = ItemId::from_parts(42, random);
            item.title = title;
            item.body = body;
            item.created = Timestamp::from_second(seconds).unwrap();
            item.tags = tags.into_iter().collect();
            item.extra.insert("x".into(), Value::String(extra));
            if let Some(hash) = archived {
                item.resources.push(Resource {
                    id: "res001".into(), url: "https://example.org/path".into(), file: None,
                    git: None, git_ref: None, git_pin: None,
                    title: Some(item.title.clone()), note: text.clone(), archive: Some(Hash::from_bytes(hash)),
                    archived_at: Some(item.created), extra: item.extra.clone(),
                });
            }
            // Whatever text a repository holds is written and read back as it is: nothing is checked.
            if let Some((git, git_ref, git_pin)) = repository {
                item.resources.push(Resource {
                    id: "res002".into(), url: String::new(), file: None,
                    git: Some(git), git_ref, git_pin,
                    title: None, note: text.clone(), archive: None,
                    archived_at: None, extra: Default::default(),
                });
            }
            if let Some(statuses) = statuses {
                item.kind = Kind::Todo;
                let stages = statuses.into_iter().enumerate().map(|(i, status)| Stage {
                    needs: needs.iter().cloned().collect(),
                    id: format!("{i:06}"), status: StageStatus::ALL[status], name: item.title.clone(),
                    updated: Some(item.created), note: text.clone(), extra: item.extra.clone(),
                }).collect();
                let mut todo = Todo::new(None, stages);
                todo.rank = rank.map(|s| s.parse().unwrap());
                item.todo = Some(todo);
            }
            let bytes = item.to_bytes();
            let parsed = Item::parse(&bytes)?;
            prop_assert_eq!(parsed.to_bytes(), bytes);
            prop_assert_eq!(parsed, item);
        }

        #[test]
        fn readable_noncanonical_files_reach_a_byte_fixed_point(
            body in unusual_text(), text in unusual_text(),
            needs in prop::collection::vec("[abc]", 0..12),
            crlf in any::<bool>(),
        ) {
            let front = format!("{NOTE}tags=['z','a','a']\nx = [nan, {{t = 2026-01-01}}]\n[todo]\nstate='open'\n[[todo.stages]]\nid='stage1'\nname='s'\nstatus='done'\nneeds={}\nnote={}\n", Value::from(needs), basic_string(&text));
            let front = if crlf { front.replace('\n', "\r\n") } else { front };
            let bytes = Item::parse(frontmatter::join(&front, &body).as_bytes())?.to_bytes();
            prop_assert_eq!(Item::parse(&bytes)?.to_bytes(), bytes);
        }

        #[test]
        fn parse_arbitrary_bytes(raw in prop::collection::vec(any::<u8>(), 0..512), text in any::<String>()) {
            let _ = Item::parse(&raw);
            let _ = Item::parse(&[b"+++\n", raw.as_slice()].concat());
            let _ = Item::parse(&[b"+++\n", raw.as_slice(), b"\n+++\n"].concat());
            let _ = read(&text);
        }
    }

    #[test]
    fn schema_two_contents_and_note_normalization() {
        let mut item = read(&format!("{NOTE}tags=['doing']\n[todo]\nstate='open'\nrank='k'\n[[todo.stages]]\nid='stage1'\nname='one'\nstatus='not_started'\nneeds=[]\n[[resources]]\nid='res001'\nurl='https://example.org'\n").replace("'note'", "'todo'")).unwrap();
        assert!(!item.needs_schema_2());
        assert!(
            !String::from_utf8(item.to_bytes())
                .unwrap()
                .contains("needs")
        );
        let todo = item.todo.as_mut().unwrap();
        assert!(!todo.extra.contains_key("rank"));
        assert!(!todo.stages[0].extra.contains_key("needs"));
        todo.stages[0].needs = vec!["b".into(), "b".into(), "a".into()];
        assert!(item.needs_schema_2());
        item.normalize();
        let stage = &mut item.todo.as_mut().unwrap().stages[0];
        assert_eq!(stage.needs, ["a", "b"]);
        stage.needs.clear();
        stage.note = Some("  one \r\n\r".into());
        assert!(item.needs_schema_2());
        item.normalize();
        assert_eq!(
            item.todo.as_ref().unwrap().stages[0].note.as_deref(),
            Some("  one ")
        );
        assert!(!item.needs_schema_2());
        item.resources[0].note = Some(" \n\t".into());
        assert!(item.needs_schema_2());
        assert_eq!(item.validate(), []);
        item.normalize();
        assert_eq!(item.resources[0].note, None);
        assert!(!item.needs_schema_2());
    }

    #[test]
    fn invalid_rank_and_needs_types_name_the_field() {
        for (extension, key) in [
            ("rank='!'", "todo.rank"),
            ("rank=2", "todo.rank"),
            ("needs='a'", "todo.stages[0].needs"),
            ("needs=['a',2]", "todo.stages[0].needs"),
        ] {
            let table = if extension.starts_with("rank") {
                ""
            } else {
                "[[todo.stages]]\nid='stage1'\nname='one'\nstatus='not_started'\n"
            };
            let result = read(&format!("{NOTE}[todo]\nstate='open'\n{table}{extension}"));
            assert!(matches!(result, Err(FormatError::Field {key: k,..}) if k == key));
        }
    }

    #[test]
    fn note_value_forms_keep_the_fence_unambiguous_and_body_exact() {
        let mut item = read(&format!(
            "{NOTE}[[resources]]\nid='res001'\nurl='https://example.org'\n"
        ))
        .unwrap();
        let cases = [
            ("one line", "\"one line\""),
            ("one \\ path", "'one \\ path'"),
            ("two\nlines", "\"\"\"\ntwo\nlines\"\"\""),
            ("two\n\\paths", "'''\ntwo\n\\paths'''"),
            ("one\n+++\ntwo", "\"one\\n+++\\ntwo\""),
            (
                "\"\"\"\r\n+++\r\n'''\\\t\0\u{7f}\n",
                "\"\\\"\\\"\\\"\\r\\n+++\\r\\n'''\\\\\\t\\u0000\\u007F\\n\"",
            ),
        ];
        for (note, value) in cases {
            item.resources[0].note = Some(note.into());
            for body in ["", "\r\n+++\r\n\0\\", "last\n"] {
                item.body = body.into();
                let bytes = item.to_bytes();
                let text = std::str::from_utf8(&bytes).unwrap();
                let (front, preserved) = frontmatter::split(text).unwrap();
                assert!(front.contains(&format!("\nnote = {value}\n")), "{front}");
                assert_eq!(preserved, body);
                assert_eq!(Item::parse(&bytes).unwrap(), item);
            }
        }
    }
}
