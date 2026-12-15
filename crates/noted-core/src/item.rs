//! Items: the model of one `items/<ULID>.md` file, its validation and normalization (§4.2, §5.2).

use std::fmt;

use jiff::{Timestamp, civil::Date};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use toml::{Table, Value};

use crate::frontmatter;
use crate::hash::Hash;
use crate::id::ItemId;
use crate::limits;
use crate::position::PosKey;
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

/// One `[[resources]]` entry: an external link and, optionally, its archived copy.
#[derive(Debug, Clone, PartialEq)]
pub struct Resource {
    /// Short id (6 characters of `[a-z0-9]`), unique in the item.
    pub id: String,
    /// Absolute `http` or `https` URL.
    pub url: String,
    /// Optional title.
    pub title: Option<String>,
    /// Optional one-line note.
    pub note: Option<String>,
    /// The blob that holds the archived copy; written as `sha256:<64 hex>`.
    pub archive: Option<Hash>,
    /// When the copy was archived.
    pub archived_at: Option<jiff::Timestamp>,
    /// Unknown keys of this `[[resources]]` table, kept as they are.
    pub extra: toml::Table,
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
        let table = front.parse::<Table>().map_err(|e| FormatError::Toml {
            line: e.span().map(|span| {
                2 + front
                    .bytes()
                    .take(span.start)
                    .filter(|&b| b == b'\n')
                    .count()
            }),
            message: e.message().into(),
        })?;
        let mut fields = Fields {
            table,
            prefix: String::new(),
        };
        Ok(Item {
            id: fields.required("id")?,
            kind: fields.required("kind")?,
            title: fields.required("title")?,
            parent: fields.optional("parent")?,
            position: fields.required("position")?,
            tags: fields.optional("tags")?.unwrap_or_default(),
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

    /// Writes the canonical form of §4.2. `Item::parse(&x.to_bytes()) == Ok(x)`.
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
        if !self.tags.is_empty() {
            let mut tags: Vec<_> = self.tags.iter().map(String::as_str).collect();
            tags.sort_unstable();
            tags.dedup();
            out.value("tags", &Value::from(tags));
        }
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

    /// Makes the item fit to be written: sorts the tags and removes duplicates, derives
    /// `todo.state` (§4.3).
    pub fn normalize(&mut self) {
        todo!()
    }

    /// Every rule of the §4.2 table that this item breaks; empty for a valid item.
    pub fn validate(&self) -> Vec<Problem> {
        todo!()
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
        self.scalars(&todo.extra);
        for stage in &todo.stages {
            self.header("todo.stages", true);
            self.string("id", &stage.id);
            self.string("name", &stage.name);
            self.string("status", stage.status.as_str());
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
        self.string("url", &resource.url);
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
        workflow: fields.optional("workflow")?,
        state: fields.required("state")?,
        due,
        stages: fields.entries("stages", read_stage)?,
        extra: fields.table,
    })
}

fn read_stage(mut fields: Fields) -> Result<Stage, FormatError> {
    Ok(Stage {
        id: fields.required("id")?,
        name: fields.required("name")?,
        status: fields.required("status")?,
        note: fields.optional("note")?,
        updated: fields.time("updated")?,
        extra: fields.table,
    })
}

fn read_resource(mut fields: Fields) -> Result<Resource, FormatError> {
    let archive = fields
        .optional::<String>("archive")?
        .map(|s| {
            s.strip_prefix("sha256:")
                .and_then(|hex| hex.parse().ok())
                .ok_or_else(|| {
                    field(
                        &format!("{}archive", fields.prefix),
                        "expected sha256: followed by a SHA-256 hash",
                    )
                })
        })
        .transpose()?;
    Ok(Resource {
        id: fields.required("id")?,
        url: fields.required("url")?,
        title: fields.optional("title")?,
        note: fields.optional("note")?,
        archive,
        archived_at: fields.time("archived_at")?,
        extra: fields.table,
    })
}

/// Whether `s` is a valid tag: `^[a-z0-9][a-z0-9_-]{0,31}$`.
pub fn is_tag(s: &str) -> bool {
    todo!()
}
