# noted — design

`noted` tracks notes, todo items and activities in progress. The data lives in plain files
(Markdown, TOML, JSON). One Rust binary provides a terminal UI, a mobile-ready web dashboard, a
sync server and a command line. A store works fully offline; it can also sync with a server,
which is the ground truth.

This document is the implementer's contract: the decisions (§2), the on-disk formats (§4), the
interfaces between modules (§5) and the behaviour each part must keep (§6–§11). The execution
plan, split into work packages, is [`PLAN.md`](PLAN.md).

**Status.** Nothing is implemented yet. Signatures in §5 are the intended contract; work package
WP-00 makes them compile and may adjust details. After WP-00 they are frozen: changing one means
updating this file in the same change.

---------------------------------------------------------------------------------------------------

## 1. Requirements and how they are read

| # | Requirement (owner's words, shortened) | Reading used here |
|---|---|---|
| R1 | Track notes, todo items, activities in progress | One tree of *items*. An item is a note or a todo. "In progress" is a todo with a stage in progress (§4.3). |
| R2 | Storage is Markdown, TOML and JSON | Markdown = item bodies. TOML = everything a person edits (front matter, workflows, config). JSON = everything a machine writes (journal, sync state, event logs, API). §4 |
| R3 | A TUI and a web dashboard; the web UI is mobile-ready | `noted tui` (ratatui) and `noted serve` (server-rendered HTML, mobile-first CSS). §9, §10 |
| R4 | Run locally with local storage, and connect to a server | Every client works on a local store. A store may have one *remote*. The same `noted serve` runs on a laptop and on a VM. |
| R5 | Server is the ground truth; get its state, work offline, sync back | `noted clone`, then offline edits, then `noted sync`: pull, three-way merge, push. On a real conflict the server's version wins and the local version is parked for recovery. §7 |
| R6 | Notes form a tree, refer to other items and to external resources | `parent` + `position` in front matter; `noted:<id>` links; `[[resources]]` entries. §4.2 |
| R7 | Option to download/archive external resources (HTML artefacts) | `noted archive`: fetch, inline into one HTML file, store as a content-addressed blob. §8 |
| R8 | Todos have stages that can be defined and later ticked off | Workflow templates define stage names; a todo holds a snapshot of them; each stage has a status. §4.3, §4.4 |
| R9 | Browse items and todos; todos show progress | Tree view and Todos view in both UIs, with a progress bar per todo and a roll-up per subtree. |
| R10 | Rust and Julia may be used | Rust for everything that ships (D1). Julia is an optional reader/client package (WP-72). |

Two readings are assumptions, not facts from the request. They are listed again in §12:

* "Stages" are checklist-like steps of one todo, as in the Ticket Tracker's ticket steps, not
  kanban columns.
* "Local storage should be allowed to sync to the web dashboard" means a local store pushes to
  the server whose dashboard then shows it, and the dashboard of a local `noted serve` has a
  Sync page. It does not mean the phone browser stores data offline (that is optional, WP-73).

### What is taken from the reference projects

* **md_render_rs**: axum server with Server-Sent Events and content-hash change detection; the
  Host-header allowlist against DNS rebinding (its D19); CSP `sandbox` for untrusted HTML served
  from the same origin (its D20); atomic file replacement; self-contained HTML export with
  inlined assets (the model for the archiver); embedded assets with a content-hash ETag;
  `tracing` output conventions and exit codes 0/1/2; an injectable HTTP transport so tests need
  no network; a design document with a decision table and an interface section that parallel
  implementers work against, followed by review waves.
* **syntax-render**: one library behind a CLI and a local web UI; a `preferences.toml` with the
  precedence CLI flag > preferences > default; unknown keys rejected so typos are not silently
  ignored; loopback-only by default.
* **Ticket Tracker**: the step model (five statuses; a ticket is done when every step is done or
  skipped; cancel and reopen); request types as templates that are *copied* into a ticket, so
  editing a template never rewrites history; a progress bar per ticket; a stale-write check per
  step; an append-only event log; server-rendered pages without a JS framework and
  POST-redirect-GET; sessions, CSRF token plus same-origin check, strict CSP; deployment behind
  a TLS reverse proxy with a systemd unit. Its README also documents the cost of shipping Julia
  as a binary (550–690 MB, more than 8 GB of RAM to build, no cross-compilation), which is the
  main reason for D1.

### Existing tools

Listed from general knowledge, not re-checked for this document. None combines plain
Markdown/TOML/JSON storage, staged todos, a TUI, a mobile web UI and server-as-truth sync, which
is why this is a new tool and not an integration.

| Tool | Close in | Differs in |
|---|---|---|
| Taskwarrior + TaskChampion sync server | CLI/TUI todos, offline work, sync server | storage is a database, no notes tree, no web UI |
| Obsidian, Logseq, zk, nb | Markdown files, links, trees or outlines | no staged todos; sync is a paid service, git or a file-sync tool |
| Joplin | notes + todos, sync, conflict copies kept for the user | database storage, simple checkboxes only |
| Trilium, SilverBullet | tree notes, self-hosted server, web UI | no TUI; Trilium stores in SQLite |
| org-mode | outlines, todo states, plain text | Emacs only, no server |

---------------------------------------------------------------------------------------------------

## 2. Decisions

| # | Decision |
|---|---|
| D1 | **Rust for everything that ships**: one static binary `noted` holding CLI, TUI, server and sync client. Edition 2024, MSRV 1.88, license BSD-3-Clause (as the repository's `LICENSE`). Julia is not on the runtime path; the file formats are the interface for it (WP-72). |
| D2 | **One tree of items.** A todo is an item with `kind = "todo"`, not a separate entity. Todos and notes nest freely. The Todos view is a query over the tree. |
| D3 | **Flat layout, stable ids.** Each item is `items/<ULID>.md`. The tree is in the front matter (`parent`, `position`), not in directories. A move or rename therefore changes one file and never a path, which keeps links and sync simple. Rejected: directories that mirror the tree (a move renames many paths, and concurrent moves conflict). `noted export` can write a mirrored tree for reading (WP-71). |
| D4 | **TOML front matter** between `+++` lines, then the Markdown body. `noted` writes front matter in a fixed key order with `serde` + `toml`. Unknown keys are kept. Comments inside front matter are lost when `noted` rewrites the file; the body is kept byte for byte. Rejected: `toml_edit` for format-preserving writes (three-way merge would need a second code path). |
| D5 | **Sibling order is a fractional key** (`position`, a short string compared bytewise; ties broken by id). Reordering changes only the moved item. Rejected: integer positions and child lists in the parent, which make every reorder touch several files. |
| D6 | **Every todo has at least one stage.** A todo created without a workflow gets the stages of the built-in `simple` workflow (one stage, "Done") and is drawn as a single checkbox. This removes the special case "todo without stages". |
| D7 | **Stage statuses are fixed**: `not_started`, `in_progress`, `blocked`, `done`, `skipped`. Stage *names* are free and come from workflow templates (D8) or are edited per todo. A todo is `done` when every stage is done or skipped. `cancelled` is set explicitly. |
| D8 | **Workflows are templates** (`workflows/<slug>.toml`). Creating a todo copies the stage list into the item. Editing a workflow never changes existing todos. |
| D9 | **A synced file is a *doc*, keyed by its store-relative path and versioned by the SHA-256 of its bytes.** There are no revision counters. Every write states what it expects to replace (`Expect::Hash`, `Absent` or `Any`); a mismatch is a stale write. The TUI, the web forms and the sync API all use this one mechanism. |
| D10 | **The store keeps a journal** (`.noted/changes.jsonl`): one JSON line per accepted change with a store-wide sequence number. It is the change feed for sync clients and for other local processes. Edits made outside `noted` (an editor, `git checkout`) are found by a reconcile scan and journaled with actor `fs`. |
| D11 | **Sync is state-based with a three-way merge**, driven by the client: pull changes since the last sequence number, merge with the saved base copy, push with hash preconditions, repeat on a stale push. Rejected: git as transport (needs git on every client, cannot serve the web UI, merges front matter by lines); CRDT libraries such as automerge or loro (the stored form would no longer be plain files); last-writer-wins (silently loses edits). |
| D12 | **Server wins, nothing is lost.** Changes to different fields, stages or text regions merge. When both sides changed the same thing, the server's value is used and the whole local version is *parked* under `.noted/conflicts/` for the user to inspect, restore or drop. |
| D13 | **Local-first clients.** The TUI and the CLI always work on a local store and sync it. There is no "remote-only" TUI mode. A phone uses the server's dashboard online. |
| D14 | **Web UI is server-rendered** (maud templates, forms, POST-redirect-GET) and works without JavaScript. One small `app.js` adds live refresh over SSE, ticking a stage without a page load and remembered tree state. One hand-written `app.css`, mobile-first, light and dark. No JS framework, no build step, assets embedded with `include_bytes!`. |
| D15 | **One Markdown parser**: `pulldown-cmark` for link extraction (core), HTML (web, sanitized with `ammonia`) and the TUI preview (`tui-markdown`). Rejected for v1: depending on `md-render` for GitHub-exact output (it is unpublished and brings the style bundle); it can be added later behind a feature. |
| D16 | **Archives are blobs**: `blobs/<aa>/<sha256>` plus a small JSON description. HTML pages are stored as one self-contained file with scripts removed. Rejected: the `monolith` crate as a library (it pins every dependency with `=`, which would dictate versions for the whole workspace). An external command can be configured instead (§8). |
| D17 | **Single tenant.** One server serves one store. Several users and devices may sign in; all of them see the whole store. The actor name is recorded in the journal and the event logs. |
| D18 | **Auth.** Web: password (argon2id) and a session cookie (`HttpOnly; SameSite=Lax`, only a hash stored), CSRF token per session plus a same-origin check. API: bearer tokens (random 32 bytes, only the SHA-256 stored). A loopback bind may run without auth; any other bind refuses to start without it. TLS is the reverse proxy's job. |
| D19 | **Blocking code off the reactor.** The store API is synchronous. The server calls it through `spawn_blocking`. The TUI has no async runtime; sync and archiving run on a worker thread and report over a channel. The HTTP client is `ureq` (blocking, rustls). |
| D20 | **One mutation path.** CLI, TUI and web call the functions in `noted_core::ops` (create, move, set stage status, …). No front end edits an `Item` and saves it on its own. Each op loads, changes, normalizes, saves with `Expect::Hash` and appends an event. |
| D21 | **Tolerant reading, strict writing.** A store that was edited by hand or merged may contain a missing parent, a cycle or a stale derived field. Reading never fails for these: such items are shown under "Lost and found" and `noted doctor` reports them. Writers always normalize. |
| D22 | **Resource bounds**, each with a message: doc 1 MiB, blob 64 MiB, change page 1000 entries, request body = the matching bound, archive fetch 50 MiB and 30 s, at most 5 redirects, at most 5 sync rounds. All are constants in one module and configurable where §4 says so. |

---------------------------------------------------------------------------------------------------

## 3. Workspace layout

```
Cargo.toml                    workspace; [workspace.dependencies] pins every shared crate
AGENTS.md                     rules and code style for the agents that implement the WPs
crates/noted-core/            model, formats, store, index, merge, ops. No network, no async.
    src/id.rs                 ItemId (ULID), short ids for stages and resources
    src/position.rs           PosKey (fractional keys)
    src/hash.rs               Hash (SHA-256)
    src/path.rs               DocPath, DocKind, path rules (§4.1)
    src/item.rs               Item, Kind, Resource, validation, normalize
    src/frontmatter.rs        split/join `+++` front matter, parse and write an Item
    src/todo.rs               Todo, Stage, StageStatus, TodoState, Progress
    src/workflow.rs           Workflow templates, instantiate
    src/config.rs             noted.toml and .noted/local.toml
    src/events.rs             per-item event log (JSON lines)
    src/store/                mod.rs (Store), fsio.rs (atomic write, lock), journal.rs,
                              reconcile.rs, blobs.rs
    src/index/                mod.rs (Index), tree.rs, todos.rs, links.rs, search.rs
    src/merge/                mod.rs (merge3), item.rs, toml.rs, jsonl.rs
    src/ops.rs                every mutation the front ends offer (D20)
    src/proto.rs              serde types of the sync API (§7.1)
    src/limits.rs             the bounds of D22
crates/noted-sync/            remote.rs (Remote trait, HttpRemote), state.rs, engine.rs,
                              conflicts.rs, clone.rs
crates/noted-archive/         fetch.rs, guard.rs (address rules), inline.rs, lib.rs (archive_url)
crates/noted-server/          config.rs, app.rs (state, router), auth.rs, guard.rs (host, CSRF,
                              headers), api.rs (/api/v1), events.rs (SSE), render.rs (Markdown),
                              assets.rs, pages/{layout,tree,item,todos,workflows,search,sync,login,blobs}.rs
    assets/                   app.css, app.js, manifest.webmanifest, icon.svg
crates/noted-tui/             app.rs (State, Msg, update), term.rs, keymap.rs, theme.rs, worker.rs,
                              views/{tree,todos,item,search,sync,help}.rs, widgets/{progress,prompt}.rs
crates/noted/                 the binary: main.rs, cli.rs (clap), cmd/*.rs
tests/fixtures/               committed sample stores (§11)
docs/                         DESIGN.md, PLAN.md, work/BOARD.md (state of the WPs)
julia/Noted.jl/               optional (WP-72)
```

Dependency direction: `noted-core` ← `noted-sync`, `noted-archive` ← `noted-server`, `noted-tui` ←
`noted`. Nothing depends on a crate to its right.

### Dependencies

Versions are the newest stable releases on crates.io on 2026-12-14. The three TUI helper crates
were checked to build on `ratatui-core 0.1`, the core of `ratatui 0.30`.

| Purpose | Crates |
|---|---|
| formats | `serde 1`, `toml 1.2`, `serde_json 1`, `pulldown-cmark 0.13` |
| ids, time, hashing | `ulid 3`, `jiff 1.1`, `sha2 0.11`, `rand 0.10` |
| files | `tempfile 3` (atomic replace), `fs4 1.1` (advisory lock), `notify 9` + `notify-debouncer-mini 0.8`, `directories 6` |
| merge, search | `diffy 0.5` (three-way text merge), `nucleo-matcher 0.3` (fuzzy match) |
| TUI | `ratatui 0.30`, `crossterm 0.29`, `tui-markdown 0.3`, `tui-input 0.15` |
| server | `axum 0.8`, `tokio 1`, `tower-http 0.7`, `maud 0.28` (feature `axum`), `ammonia 4`, `argon2 0.6`, `subtle 2` |
| client, archiver | `ureq 3` (rustls, platform verifier), `url 2`, `html5ever`/`dom_query` only if WP-51 needs a DOM |
| CLI, errors, logs | `clap 4.6`, `anyhow 1`, `thiserror 2`, `tracing 0.1`, `tracing-subscriber 0.3`, `open 5` |
| tests | `proptest 1`, `insta 1`, `assert_cmd 2` |

No OpenSSL and no C library besides what `ring` compiles. A new dependency needs a line in this
table.

---------------------------------------------------------------------------------------------------

## 4. Store format (schema 1)

### 4.1 Layout

```
<store>/
    noted.toml                      store config                        TOML   synced
    workflows/<slug>.toml           workflow templates                  TOML   synced
    items/<ULID>.md                 one item: front matter + body       TOML+Markdown  synced
    items/<ULID>.events.jsonl       that item's event log               JSON lines     synced
    blobs/<aa>/<sha256>             attachment or archive, raw bytes    —      synced (as blob)
    blobs/<aa>/<sha256>.json        description of that blob            JSON   synced
    .gitignore                      contains `.noted/`
    .noted/                         device state; never synced, safe to lose except conflicts/
        local.toml                  device name, remote URL, sync and UI preferences   TOML
        credentials.toml            API token for the remote, mode 0600                TOML
        server.toml                 server-only config: users, tokens (§10.1)          TOML
        sessions.json               web sessions, hashes only (§10.1)                  JSON
        changes.jsonl               journal (D10)                                      JSON lines
        index.json                  cache of file sizes, mtimes and hashes; rebuildable
        lock                        advisory lock file
        sync/state.json             last sequence number, base hash per doc            JSON
        sync/base/<path>            base copies for three-way merge
        conflicts/<ULID>/           parked local versions (§7.4)
```

* `<slug>` matches `^[a-z0-9]+(?:-[a-z0-9]+)*$`. `<ULID>` is 26 characters of Crockford base32,
  upper case. `<aa>` is the first two hex digits of `<sha256>` (lower case).
* Only the paths marked *synced* are docs. `DocPath::parse` accepts exactly these shapes and
  nothing else (no `..`, no backslash, no other directories).
* Text docs are UTF-8 with LF line endings. Readers accept CRLF and a BOM.
* Every write is atomic: write a temporary file in the same directory, flush, rename.

### 4.2 Item file

~~~markdown
+++
id       = "01JF3Z8K4T9XQ2M7N5P6R8S0VW"
kind     = "todo"
title    = "Onboard new user: A. Lovelace"
parent   = "01JF3Z7A0000000000000000AB"
position = "U"
tags     = ["hpc", "onboarding"]
created  = "2026-12-14T09:30:00Z"
updated  = "2026-12-14T10:02:11Z"

[todo]
workflow = "new-user-account"
state    = "open"
due      = "2026-12-20"

[[todo.stages]]
id      = "k3f9qz"
name    = "Request Okta PAM OPA"
status  = "done"
updated = "2026-12-14T09:45:00Z"

[[todo.stages]]
id     = "p7m2xa"
name   = "Provision Slurm account"
status = "in_progress"
note   = "waiting for the project code"

[[resources]]
id          = "r8c1dn"
url         = "https://slurm.schedmd.com/sacctmgr.html"
title       = "sacctmgr manual"
archive     = "sha256:9f2c…"
archived_at = "2026-12-14T09:50:00Z"
+++

Account request from the [onboarding notes](noted:01JF3Z7A0000000000000000AB).
~~~

| Key | Type | Rules |
|---|---|---|
| `id` | string | Required. Must equal the file name. Never changes. |
| `kind` | `"note"` \| `"todo"` | Required. `todo` requires the `[todo]` table; `note` must not have it. |
| `title` | string | Required, one line, 1–200 characters. |
| `parent` | string | Optional item id. Absent = root item. |
| `position` | string | Required. `PosKey` (§5.1). |
| `tags` | array of strings | Optional. Each `^[a-z0-9][a-z0-9_-]{0,31}$`. Written sorted and without duplicates. |
| `created`, `updated` | string | Required. RFC 3339, UTC, whole seconds. Readers also accept TOML date-times. |
| `todo.workflow` | string | Optional slug of the template the stages were copied from. Informational. |
| `todo.state` | `"open"` \| `"done"` \| `"cancelled"` | Only `cancelled` is authoritative. Otherwise it is derived from the stages and rewritten on every save, so that `grep 'state *= "open"'` works. |
| `todo.due` | string | Optional date `YYYY-MM-DD`. |
| `todo.stages[]` | tables | At least one (D6). `id`: 6 characters `[a-z0-9]`, unique in the item, random. `name`: 1–200 characters. `status`: D7. Optional `note` (one line) and `updated`. |
| `resources[]` | tables | `id` as for stages. `url`: absolute `http` or `https` URL. Optional `title`, `note`, `archive` (`sha256:<64 hex>`), `archived_at`. |
| anything else | any | Kept as is and written after the known keys. |

Links in the body:

* `[text](noted:<ULID>)` and `<noted:<ULID>>` refer to another item. The index records them as
  backlinks. A link to an unknown id is drawn as broken, never an error.
* Any `http(s)` link is an external link. When its URL equals a `resources[].url` with an
  `archive`, the UIs add a link to the archived copy.

### 4.3 Todo semantics

* `Progress { done, total, in_progress, blocked }` where `done` counts stages that are `done` or
  `skipped`. The fraction shown is `done / total`.
* State: `cancelled` if stored as such; else `done` if `done == total`; else `open`.
* A todo is **active** ("in progress") when it is open and at least one stage is `in_progress`,
  and **blocked** when it is open and at least one stage is `blocked` and none is `in_progress`.
* Roll-up of an item = the sum of `Progress` over all non-cancelled todos in its subtree,
  itself included.
* Reopening a cancelled todo sets `state` back to the derived value.

### 4.4 Workflow file

```toml
name        = "New user account"
description = "Steps to set up a new cluster user"

[[stages]]
name        = "Request Okta PAM OPA"
description = "optional help text, shown when the stage is selected"

[[stages]]
name = "Provision Slurm account"
```

`noted init` writes `workflows/simple.toml` (one stage named "Done"). Unknown keys are rejected
in workflow and config files (they are small and hand-written; a typo should be reported).

### 4.5 Config files

```toml
# noted.toml — synced
schema = 1
id     = "01JF3Z0000000000000000STOR"     # store id; set by `noted init`, never changes
name   = "Johannes' notes"

[todo]
default_workflow = "simple"

[archive]
max_bytes = 52428800
command   = []          # optional external archiver, e.g. ["monolith", "-I", "-j", "{url}", "-o", "{out}"]
```

```toml
# .noted/local.toml — this device only
device = "laptop"

[remote]
url       = "https://notes.example.org"
auto_sync = true
interval  = "5m"
blobs     = "eager"     # or "lazy": fetch a blob only when it is opened

[ui]
ascii = false
```

User-wide defaults live in `<config dir>/noted/config.toml` (`default_store`, `[ui]`).
Precedence: flag > environment (`NOTED_STORE`, `NOTED_CONFIG`) > `.noted/local.toml` > user
config > built-in default. Store discovery: `--store`, `NOTED_STORE`, the nearest ancestor of
the working directory that holds a `noted.toml`, then `default_store`.

### 4.6 JSON files

```jsonc
// .noted/changes.jsonl — one line per accepted change; hash null = deleted
{"seq":412,"path":"items/01JF3Z8K4T9XQ2M7N5P6R8S0VW.md","hash":"9a0b…","at":"2026-12-14T10:02:11Z","actor":"johannes@laptop"}

// items/<ULID>.events.jsonl — one line per event; ids are ULIDs
{"id":"01JF40…","at":"2026-12-14T09:45:00Z","actor":"johannes@laptop","type":"stage","stage":"k3f9qz","from":"in_progress","to":"done"}

// blobs/<aa>/<sha256>.json — immutable
{"schema":1,"sha256":"9f2c…","size":48213,"media_type":"text/html","file_name":"sacctmgr.html"}

// .noted/sync/state.json
{"schema":1,"remote":"https://notes.example.org","store_id":"01JF3Z…","last_seq":412,
 "last_sync":"2026-12-14T10:05:00Z","docs":{"items/01JF3Z8K4T9XQ2M7N5P6R8S0VW.md":{"hash":"9a0b…"}}}
```

Event types: `created`, `stage` (`stage`, `from`, `to`), `state` (`from`, `to`), `moved`
(`parent`), `archived` (`resource`), `comment` (`text`). Readers skip unknown types and lines
that do not parse.

---------------------------------------------------------------------------------------------------

## 5. Interfaces

### 5.1 `noted-core`: values

```rust
pub struct ItemId(/* Ulid */);            // Display / FromStr: 26 chars, upper case; Ord = creation order
pub fn short_id() -> String;              // 6 chars [a-z0-9], for stages and resources

pub struct PosKey(/* String */);          // chars 0-9 A-Z a-z; Ord = byte order
impl PosKey {
    pub fn between(a: Option<&PosKey>, b: Option<&PosKey>) -> PosKey;   // requires a < b when both given
}
// Guarantees: a < between(a, b) < b; the result is not empty and does not end in '0';
// between(None, None) == "U".

pub struct Hash(/* [u8; 32] */);          // Display / FromStr: 64 lower-case hex digits
impl Hash { pub fn of(bytes: &[u8]) -> Hash; }

pub struct DocPath(/* String */);         // validated, '/'-separated (§4.1)
pub enum DocKind { Config, Workflow, Item, Events, BlobMeta }
impl DocPath {
    pub fn parse(s: &str) -> Result<DocPath, PathError>;
    pub fn kind(&self) -> DocKind;
    pub fn item(id: &ItemId) -> DocPath;  pub fn events(id: &ItemId) -> DocPath;
    pub fn workflow(slug: &str) -> Result<DocPath, PathError>;  pub fn blob_meta(h: &Hash) -> DocPath;
}
```

### 5.2 `noted-core`: model

```rust
pub enum Kind { Note, Todo }
pub struct Item {
    pub id: ItemId, pub kind: Kind, pub title: String,
    pub parent: Option<ItemId>, pub position: PosKey, pub tags: Vec<String>,
    pub created: jiff::Timestamp, pub updated: jiff::Timestamp,
    pub todo: Option<Todo>, pub resources: Vec<Resource>,
    pub extra: toml::Table,               // unknown keys
    pub body: String,
}
impl Item {
    pub fn parse(bytes: &[u8]) -> Result<Item, FormatError>;   // tolerant (D21)
    pub fn to_bytes(&self) -> Vec<u8>;                         // canonical; parse(to_bytes(x)) == x
    pub fn normalize(&mut self);                               // sort tags, derive todo.state
    pub fn validate(&self) -> Vec<Problem>;                    // what `doctor` reports
}
pub enum TodoState { Open, Done, Cancelled }
pub enum StageStatus { NotStarted, InProgress, Blocked, Done, Skipped }
pub struct Stage { pub id: String, pub name: String, pub status: StageStatus,
                   pub note: Option<String>, pub updated: Option<jiff::Timestamp> }
pub struct Todo { pub workflow: Option<String>, pub state: TodoState,
                  pub due: Option<jiff::civil::Date>, pub stages: Vec<Stage> }
pub struct Progress { pub done: u32, pub total: u32, pub in_progress: u32, pub blocked: u32 }
impl Todo { pub fn progress(&self) -> Progress; pub fn is_active(&self) -> bool; pub fn is_blocked(&self) -> bool; }
pub struct Resource { pub id: String, pub url: String, pub title: Option<String>, pub note: Option<String>,
                      pub archive: Option<Hash>, pub archived_at: Option<jiff::Timestamp> }
pub struct Workflow { pub name: String, pub description: Option<String>, pub stages: Vec<StageDef> }
impl Workflow { pub fn instantiate(&self) -> Vec<Stage>; }     // fresh ids, all not_started
```

### 5.3 `noted-core`: store

```rust
pub enum Expect { Any, Absent, Hash(Hash) }
pub struct Change { pub seq: u64, pub path: DocPath, pub hash: Option<Hash>,
                    pub at: jiff::Timestamp, pub actor: String }
pub struct ChangePage { pub seq: u64, pub more: bool, pub changes: Vec<Change> }
pub enum StoreError { Stale { path: DocPath, current: Option<Hash> }, Invalid { path: DocPath, reason: String },
                      TooLarge { limit: u64 }, NotAStore(PathBuf), Schema { found: u32 }, Io(std::io::Error) }

impl Store {                              // Send + Sync; cheap to clone
    pub fn init(dir: &Path, name: &str) -> Result<Store, StoreError>;
    pub fn open(dir: &Path) -> Result<Store, StoreError>;      // runs reconcile()
    pub fn discover(start: &Path) -> Option<PathBuf>;
    pub fn read(&self, path: &DocPath) -> Result<Option<(Vec<u8>, Hash)>, StoreError>;
    pub fn write(&self, path: &DocPath, bytes: &[u8], expect: Expect, actor: &str) -> Result<Change, StoreError>;
    pub fn delete(&self, path: &DocPath, expect: Expect, actor: &str) -> Result<Change, StoreError>;
    pub fn list(&self) -> Result<Vec<(DocPath, Hash)>, StoreError>;
    pub fn head_seq(&self) -> u64;
    pub fn changes_since(&self, seq: u64, limit: usize) -> Result<ChangePage, StoreError>;
    pub fn reconcile(&self) -> Result<Vec<Change>, StoreError>;
    pub fn subscribe(&self) -> std::sync::mpsc::Receiver<Change>;   // changes by this and other processes
    pub fn put_blob(&self, bytes: &[u8]) -> Result<Hash, StoreError>;
    pub fn has_blob(&self, h: &Hash) -> bool;
    pub fn open_blob(&self, h: &Hash) -> Result<Option<std::fs::File>, StoreError>;
}
```

Rules:

* `write` validates the bytes for the doc's kind (an item must parse and its `id` must match the
  path), takes the advisory lock, checks `expect` against the file on disk, replaces the file
  atomically, appends the journal line and releases the lock. A write whose bytes equal the
  current file is accepted and journals nothing.
* `changes_since(n)` returns, per path, only the newest change with `seq > n`, ordered by `seq`.
* `reconcile` compares every doc on disk with the newest journal entry for its path and journals
  the differences with actor `fs`. `index.json` (size and mtime per file) lets it skip hashing
  unchanged files. It runs at `open` and, debounced by 200 ms, when the file watcher reports a
  change under the store.
* Several processes may use one store at once (TUI, `noted serve`, CLI). The lock is held only
  for one write. Other processes learn about a change by tailing the journal.
* Crash between the file rename and the journal append: the next `reconcile` journals it.

### 5.4 `noted-core`: index, ops, merge

```rust
impl Index {
    pub fn build(store: &Store) -> Result<Index, StoreError>;
    pub fn apply(&mut self, store: &Store, change: &Change) -> Result<(), StoreError>;  // may rebuild in v1
    pub fn get(&self, id: &ItemId) -> Option<&Entry>;       // Entry: id, kind, title, tags, parent, progress, hash
    pub fn roots(&self) -> &[ItemId];                       // sorted by (position, id)
    pub fn children(&self, id: &ItemId) -> &[ItemId];
    pub fn lost(&self) -> &[ItemId];                        // missing parent or cycle (D21)
    pub fn rollup(&self, id: &ItemId) -> Progress;
    pub fn todos(&self, filter: &TodoFilter) -> Vec<ItemId>;  // TodoFilter: view, tag, workflow, text, sort
    pub fn backlinks(&self, id: &ItemId) -> &[ItemId];
    pub fn search(&self, query: &str, limit: usize) -> Vec<SearchHit>;
}
pub enum TodoView { Active, Blocked, Open, Done, Cancelled, All }

// ops.rs — each returns the new Change; `expect` is the hash the caller last saw
pub fn create_item(store: &Store, new: NewItem, actor: &str) -> Result<(ItemId, Change), OpError>;
pub fn update_item(store: &Store, id: &ItemId, patch: ItemPatch, expect: Expect, actor: &str) -> Result<Change, OpError>;
pub fn move_item(store: &Store, index: &Index, id: &ItemId, to: Placement, expect: Expect, actor: &str) -> Result<Change, OpError>;
pub fn delete_item(store: &Store, index: &Index, id: &ItemId, mode: DeleteMode, actor: &str) -> Result<Vec<Change>, OpError>;
pub fn set_stage(store: &Store, id: &ItemId, stage: &str, status: StageStatus, expect: Expect, actor: &str) -> Result<Change, OpError>;
pub fn edit_stages(store: &Store, id: &ItemId, edit: StagesEdit, expect: Expect, actor: &str) -> Result<Change, OpError>;
pub fn set_cancelled(store: &Store, id: &ItemId, cancelled: bool, expect: Expect, actor: &str) -> Result<Change, OpError>;
pub fn add_resource(..) / remove_resource(..) / set_archive(..) -> Result<Change, OpError>;

// merge
pub struct Merged { pub bytes: Vec<u8>, pub conflicts: Vec<Conflict> }   // Conflict: what, local value, remote value
pub fn merge3(kind: DocKind, base: Option<&[u8]>, local: &[u8], remote: &[u8]) -> Merged;
```

`move_item` refuses to put an item under itself or a descendant. `delete_item` with
`DeleteMode::Subtree` deletes descendants too; `DeleteMode::Reparent` moves the children to the
deleted item's parent first. Both also delete the event logs.

### 5.5 `noted-sync`

```rust
pub trait Remote {                         // HttpRemote (ureq) and, in tests, an in-process double
    fn info(&self) -> Result<proto::Info, RemoteError>;
    fn changes(&self, since: u64, limit: usize) -> Result<proto::ChangePage, RemoteError>;
    fn get_doc(&self, path: &DocPath) -> Result<Option<(Vec<u8>, Hash)>, RemoteError>;
    fn put_doc(&self, path: &DocPath, bytes: &[u8], expect: Expect) -> Result<proto::Written, RemoteError>;
    fn delete_doc(&self, path: &DocPath, expect: Expect) -> Result<proto::Written, RemoteError>;
    fn has_blob(&self, h: &Hash) -> Result<bool, RemoteError>;
    fn get_blob(&self, h: &Hash, out: &mut dyn std::io::Write) -> Result<bool, RemoteError>;
    fn put_blob(&self, h: &Hash, body: &mut dyn std::io::Read, size: u64) -> Result<(), RemoteError>;
}
pub struct SyncOptions { pub dry_run: bool, pub blobs: BlobPolicy, pub actor: String }
pub struct SyncReport { pub pulled: usize, pub pushed: usize, pub merged: usize, pub parked: Vec<Parked>, pub rounds: u32 }
pub fn sync(store: &Store, remote: &dyn Remote, opts: &SyncOptions) -> Result<SyncReport, SyncError>;
pub fn clone_store(remote: &dyn Remote, dir: &Path, device: &str) -> Result<Store, SyncError>;
pub fn status(store: &Store) -> Result<SyncStatus, SyncError>;  // remote, last_sync, pending paths, parked
pub fn conflicts(store: &Store) -> Result<Vec<Parked>, SyncError>;
pub fn restore_conflict(store: &Store, id: &str, actor: &str) -> Result<Change, SyncError>;
pub fn drop_conflict(store: &Store, id: &str) -> Result<(), SyncError>;
```

### 5.6 `noted-archive`, `noted-server`, `noted-tui`

```rust
// noted-archive
pub struct ArchiveOptions { pub max_bytes: u64, pub timeout: Duration, pub allow_private: bool,
                            pub command: Vec<String>, pub user_agent: String }
pub struct Archived { pub blob: Hash, pub media_type: String, pub title: Option<String>, pub warnings: Vec<String> }
pub fn archive_url(store: &Store, url: &str, opts: &ArchiveOptions) -> Result<Archived, ArchiveError>;

// noted-server
pub struct ServeConfig { pub store: Store, pub bind: String, pub config: ServerConfig,
                         pub allow_hosts: Vec<String>, pub open_browser: bool }
pub async fn start(cfg: ServeConfig) -> anyhow::Result<RunningServer>;   // binds, then returns
pub async fn serve(cfg: ServeConfig) -> anyhow::Result<()>;              // start + Ctrl-C / SIGTERM + wait
pub fn render_markdown(body: &str, ctx: &RenderCtx) -> String;           // sanitized HTML

// noted-tui
pub fn run(store: Store, opts: TuiOptions) -> anyhow::Result<()>;
pub fn update(state: &mut State, msg: Msg) -> Vec<Effect>;               // pure; tested without a terminal
pub fn view(state: &State, frame: &mut ratatui::Frame);
```

---------------------------------------------------------------------------------------------------

## 6. Command line

```
noted                                  same as `noted tui`
noted init [DIR] [--name NAME]         create a store
noted clone URL [DIR]                  create a local store from a server (asks for a token)
noted remote set URL | show | remove   configure the remote of this store
noted login                            store an API token for the remote
noted sync [--dry-run]                 pull, merge, push
noted status                           pending local changes, parked conflicts, last sync
noted conflicts [list | show ID | restore ID | drop ID]
noted tui
noted serve [--bind ADDR] [--config FILE] [--allow-host NAME] [-b]
noted add [--parent REF] [--todo] [--workflow SLUG] [--tag TAG]… TITLE
noted ls [REF] | tree [REF] | show REF | edit REF | mv REF --parent REF [--before REF | --after REF] | rm REF [-r]
noted todo ls [--view active|blocked|open|done|cancelled|all] [--tag TAG]
noted todo set REF STAGE STATUS | tick REF [STAGE] | cancel REF | reopen REF
noted link REF URL [--title TEXT] [--archive]
noted archive REF [--url URL | --all]
noted workflow ls | new SLUG | edit SLUG
noted doctor [--fix]                   validate the store, rebuild caches, report lost items
noted server hash-password | token create NAME | token revoke NAME
```

* `REF` is an item id, a unique prefix of at least 6 characters, or `@title words` when exactly
  one title matches. `STAGE` is a stage id, a 1-based number or a unique name prefix.
* `tick` marks the given stage done; without `STAGE` it marks the first stage that is not done
  or skipped.
* `edit` opens `$VISUAL`, `$EDITOR` or `vi` on the item file and re-validates on exit; an
  invalid file is reported and reopened on request.
* Global flags: `--store DIR`, `-q`, `-v` (repeatable), `--json` on the listing commands.
* Exit codes: 0 success, 1 runtime error (including a sync that parked conflicts), 2 usage error.
* Diagnostics go through `tracing` in the form `noted: warning: …`.

---------------------------------------------------------------------------------------------------

## 7. Sync

### 7.1 HTTP API (`/api/v1`, protocol 1)

All routes need `Authorization: Bearer <token>` unless the server runs without auth on loopback.
Errors are `{"error":{"code":"…","message":"…"}}`.

| Method and path | Request | Response |
|---|---|---|
| `GET /api/v1/info` | | `{protocol, store_id, name, schema, seq, version}` |
| `GET /api/v1/changes?since=N&limit=M` | | `{seq, more, changes:[{seq, path, hash\|null, at, actor}]}` |
| `GET /api/v1/docs/{*path}` | | bytes, `ETag: "<hash>"`; 404 when absent or deleted |
| `PUT /api/v1/docs/{*path}` | bytes; `If-Match: "<hash>"` or `If-None-Match: *` | 200 `{seq, hash}`; 412 `{current: hash\|null}`; 422 invalid; 428 no precondition; 413 too large |
| `DELETE /api/v1/docs/{*path}` | `If-Match: "<hash>"` | 200 `{seq}`; 412 |
| `HEAD` / `GET /api/v1/blobs/{sha256}` | | 200 or 404; `GET` supports `Range` |
| `PUT /api/v1/blobs/{sha256}` | bytes | 201 or 200 if present; 422 when the hash does not match |
| `GET /api/v1/events` | | SSE: `hello {seq}`, `changed {seq}`, keep-alive comment every 15 s |

The handlers are thin: they map to `Store::changes_since`, `read`, `write`, `delete` and the
blob functions. `If-None-Match: *` is `Expect::Absent`. A doc that was deleted counts as absent.
A missing or unknown token is a 401. A path that `DocPath::parse` rejects is a 404, answered
before the file system is touched.

### 7.2 Client algorithm

`sync(store, remote)`; base = the entry in `state.json` plus the copy under `sync/base/`.

1. `info`. Stop if `store_id` differs from the local `noted.toml` (wrong server), or if
   `protocol` or `schema` is newer than this binary supports.
2. **Pull.** Request `changes?since=last_seq` page by page. For each change of path `p` with
   remote hash `R` (`null` = deleted), local hash `L` (`null` = absent) and base hash `B`
   (`null` = no base), the first matching row applies:

   | Condition | Action |
   |---|---|
   | `L == R` | adopt: base := R |
   | `R == B` (nothing new, for example the echo of an own push) | nothing; a local change is pushed in step 3 |
   | `L == B` (no local change) | take the remote: write or delete the local file, base := R |
   | `R == null`, `L != B` (deleted there, edited here) | keep the local file, base := none (it is pushed as a new doc) |
   | `L == null`, `R != null` (deleted here, edited there) | restore the remote file, base := R |
   | otherwise (both changed) | fetch the remote bytes, `merge3(kind, base bytes, local, remote)`, write the result, base := R; park the local bytes if `conflicts` is not empty |

   Local writes in this step use `Expect::Hash(L)`; when that fails (another process edited the
   file meanwhile) the path is evaluated again. The order for one path is: park (if needed),
   write the local file, write the base copy, then `state.json`. After each page, `state.json`
   also records the page's `seq`.
3. **Push.** For each doc whose local hash differs from its base: `put_doc` with
   `Expect::Hash(B)` (`Absent` when there is no base) or `delete_doc`. On success base := the
   pushed hash. On 412 remember the path. Order: blob bytes that the server lacks, then
   `BlobMeta`, `Config`, `Workflow`, `Item`, `Events`.
4. If any push returned 412 and fewer than 5 rounds ran, go to step 2. Otherwise finish and
   report.
5. Blobs: with `blobs = "eager"`, fetch every blob whose description doc exists locally and
   whose bytes do not.

Properties the tests must show (§11):

* **Idempotent.** Running `sync` twice in a row changes nothing the second time.
* **Interruptible.** Killing the process at any point and running `sync` again converges to the
  same result, because every decision is made from hashes on disk.
* **Convergent.** After both of two clients have synced twice with no further edits, both stores
  and the server hold the same bytes for every doc.
* **Nothing lost.** Every local edit is either on the server or parked.

`--dry-run` performs step 1 and the comparisons of steps 2 and 3 and prints what would happen.

### 7.3 Three-way merge

`merge3` is pure and never fails. Three shortcuts on the raw bytes come first: `local == remote`
→ that; `remote == base` → `local`; `local == base` → `remote`. Only then are the versions
parsed. With `base == None` the base is treated as empty. A value that both sides changed
differently takes the **remote** value and adds a `Conflict`.

* **Item.** Parse the three versions. For scalar keys (`title`, `parent`, `position`, `kind`,
  `todo.workflow`, `todo.due`, each key of `extra`): take the side that differs from the base.
  `tags`: a set; apply both sides' additions and removals. `updated`: the later one.
  `todo.stages` and `resources`: match entries by `id`; an entry changed on one side takes that
  side; an entry changed on both merges key by key; an entry removed on one side and unchanged on
  the other is removed; removed on one side and changed on the other is kept; order = the remote
  order, then entries only the local side has, in local order. `todo.state`: `cancelled` follows
  the scalar rule, then `normalize()` derives the rest. Body: equal to the base on one side →
  the other side; else `diffy::merge(base, local, remote)`; if that reports a conflict the body
  is the remote body and a `Conflict` is added. If any version does not parse as an item, the
  result is the remote bytes with a `Conflict`.
* **Events (`.jsonl`).** The union of lines by event `id`, sorted by (`at`, `id`). Never a
  conflict.
* **Config and Workflow (TOML).** Top-level keys follow the scalar rule (`[[stages]]` of a
  workflow counts as one value).
* **BlobMeta.** Immutable; if the two differ, the remote bytes, no conflict.

### 7.4 Parked conflicts

`.noted/conflicts/<ULID>/` holds `meta.json` (`path`, `at`, the three hashes, the list of
`Conflict`s), `local` (the bytes that lost) and `remote` (the bytes that won at that time).
`restore` writes `local` over the current doc as a new local edit; the next sync pushes it, so
the user decides when the server should change. `drop` removes the directory. The TUI status
bar, `noted status` and the Sync page show the number of parked conflicts.

---------------------------------------------------------------------------------------------------

## 8. Resources and archives

`archive_url`:

1. Accept only `http` and `https`. Resolve the host. Unless `allow_private`, refuse loopback,
   private, link-local and unique-local addresses, for the first request and for every redirect
   (the server may be asked to fetch on a user's behalf; it must not become a way to read its
   own network).
2. Fetch with the time and size bounds of D22 and at most 5 redirects.
3. If `archive.command` is set, run it with `{url}` and `{out}` replaced, bounded by the same
   timeout, and use its output file.
4. Otherwise, for `text/html`: parse; remove `<script>`, event-handler attributes and
   `<meta http-equiv=refresh>`; replace stylesheet links by `<style>` and CSS `url()`s, images
   and icons by `data:` URIs (each subject to the address rules, skipped with a warning when it
   fails or exceeds 5 MiB); add a comment with the source URL and time. Other media types are
   stored as fetched.
5. `put_blob` and write the description doc; this is where `archive_url` returns. The caller
   then runs `ops::set_archive`, which sets `archive` and `archived_at` on the resource and
   appends an `archived` event.

Archived files are served from `/blobs/{sha256}` with
`Content-Security-Policy: sandbox`, `X-Content-Type-Options: nosniff` and the stored media type;
anything that is not HTML, an image, PDF or plain text is sent as a download.

---------------------------------------------------------------------------------------------------

## 9. Terminal UI

`noted tui` opens the store, builds the index, and redraws when the store reports a change.

| View | Content |
|---|---|
| **Tree** (`1`) | left: the item tree with a kind glyph, title and, for todos and for notes with todos below, a progress bar and `3/5`; right: preview of the selected item (stages, then rendered body) |
| **Todos** (`2`) | table: status glyph, title, progress bar, `done/total`, current stage name, due date, tags; tabs Active, Blocked, Open, Done, All; sort by due date, updated or tree order |
| **Item** (`Enter`) | title, path in the tree, tags; stages with status; body; resources with archive state; backlinks; children |
| **Search** (`/`) | fuzzy match over titles, then tags and body text; `Enter` opens |
| **Sync** (`S`) | remote, last sync, pending docs, parked conflicts with show, restore and drop |
| **Help** (`?`) | key list for the current view |

Keys: `j`/`k` and arrows move; `h`/`l` collapse and expand; `g`/`G` first and last; `a` add
sibling, `A` add child, `t` add todo (asks for a workflow); `r` rename; `e` open in `$EDITOR`
(the TUI suspends); `space` tick the selected stage or, on a todo row, its next open stage; `s`
choose a stage status; `m` move (pick a new parent), `J`/`K` reorder among siblings; `d` delete
(confirm); `o` open a resource or link; `y` copy a `noted:` link; `u` run sync now; `q` quit.

* Status glyphs: `○` not started, `◐` in progress, `⊘` blocked, `●` done, `⊖` skipped;
  progress `▰▰▰▱▱`. With `ui.ascii` or `--ascii`: `[ ] [~] [!] [x] [-]` and `###..`.
* The terminal is restored on exit, on panic and on Ctrl-C.
* A status line shows the store name, the sync state (`synced`, `3 pending`, `syncing…`,
  `offline`, `2 conflicts`) and the last message.
* Auto-sync (when `remote.auto_sync`): at start, every `interval`, and 10 s after the last local
  change. A failed sync shows `offline` and never blocks editing.
* The body is not edited inside the TUI in v1; one-line prompts cover titles, tags and stage
  names.

---------------------------------------------------------------------------------------------------

## 10. Web dashboard and server

### 10.1 Server configuration

`--config FILE`, else `NOTED_CONFIG`, else `<store>/.noted/server.toml`. Unknown keys rejected.

```toml
bind        = "127.0.0.1:7890"
base_url    = "https://notes.example.org"   # public URL; turns on Secure cookies
allow_hosts = []                            # extra Host names (reverse proxy, tunnel)

[[users]]
name          = "johannes"
password_hash = "$argon2id$…"               # from `noted server hash-password`

[[tokens]]
name   = "laptop"
sha256 = "…"                                # from `noted server token create laptop`

[archive]
allow_private = false
```

* A loopback bind with no `[[users]]` runs without sign-in (actor = the OS user name). A
  non-loopback bind with no `[[users]]` refuses to start.
* Every request passes the Host check: on loopback the names `localhost`, `127.0.0.1`, `[::1]`,
  `*.localhost`; otherwise the bind host, the host of `base_url` and `allow_hosts`. Others get
  403.
* Every response carries `X-Content-Type-Options: nosniff`, `X-Frame-Options: DENY`,
  `Referrer-Policy: same-origin` and `Content-Security-Policy: default-src 'self'` (pages use no
  inline script and no inline style; progress widths are set with `<progress>`).
* Sign-in: argon2id check on a blocking thread, at most two at once; unknown names cost the same
  work; ten failures lock a name for 15 minutes; a new session row per sign-in. Sessions last 30
  days and live in memory plus `.noted/sessions.json` (hashes only).
* Every POST needs the session's CSRF token (compared in constant time) and must not be
  cross-site (`Sec-Fetch-Site` is `same-origin` or `none`, or `Origin` matches `Host`). Sign-in
  has only the cross-site check.
* Shutdown on SIGINT or SIGTERM: stop accepting, close SSE streams, finish requests for up to
  8 s. A second signal exits at once.

### 10.2 Pages

| Method and path | Purpose |
|---|---|
| `GET /` | redirect to `/tree` |
| `GET /tree`, `GET /tree/{id}` | tree browser; the second form shows the subtree of one item |
| `GET /items/{id}` | item page: breadcrumb, stages, rendered body, resources, backlinks, children |
| `GET /items/new?parent=&kind=` , `POST /items` | create |
| `GET /items/{id}/edit`, `POST /items/{id}` | edit title, tags, due date, body |
| `POST /items/{id}/move`, `POST /items/{id}/delete` | move, reorder, delete |
| `POST /items/{id}/stages/{sid}` | set a stage status |
| `POST /items/{id}/stages` | add, rename, reorder, remove stages |
| `POST /items/{id}/state` | cancel or reopen |
| `POST /items/{id}/resources`, `POST /items/{id}/resources/{rid}/archive` | add a link; archive it |
| `GET /todos?view=&tag=&workflow=&q=&sort=` | todo list with progress bars |
| `GET /search?q=` | search |
| `GET /workflows`, `GET /workflows/{slug}`, `POST /workflows/{slug}` | define stage templates |
| `GET /sync`, `POST /sync/run`, `POST /sync/conflicts/{id}` | only when the store has a remote: status, sync now, restore or drop |
| `GET /blobs/{sha256}` | archived artefact (§8) |
| `GET /login`, `POST /login`, `POST /logout` | session |
| `GET /events` | SSE: `changed {seq, paths}` |
| `GET /static/{name}` | embedded assets, content-hash ETag, `Cache-Control: no-cache` |
| `GET /healthz` | 200 and the store's `seq` |

* Every form that changes an item carries the item's `hash`. A stale save answers 409 with the
  user's input next to the current version, so nothing typed is lost.
* Validation errors re-render the form with status 422, the messages and the input.
* Redirects are server-built site-relative paths. `next` on sign-in must be a local path.
* Markdown: `pulldown-cmark` with tables, task lists, strikethrough and footnotes; `noted:` links
  rewritten to `/items/{id}` (class `broken` when unknown); raw HTML passed through `ammonia`
  with its default allowlist; links to archived resources get an "archived copy" link.

### 10.3 Layout and mobile rules

* Mobile-first CSS. Below 900 px: one column, a top bar with the page title and a bottom tab bar
  (Tree, Todos, Search, Sync or Workflows, Add). From 900 px: the tree in a sidebar, the item
  beside it.
* `<meta name="viewport" content="width=device-width, initial-scale=1">`. No horizontal scroll
  at 320 px width. Touch targets at least 44 × 44 CSS px. No action is reachable only by hover.
  Inputs use a font size of at least 16 px (so iOS does not zoom).
* A stage is a row with a native `<select>` for the status and a one-tap "Done" button. Progress
  is a `<progress>` element with the text `3/5` beside it.
* Colours come from CSS custom properties; `prefers-color-scheme` selects light or dark. Status
  is never shown by colour alone (glyph or text too).
* Without JavaScript every action is a form post and a page load. With it: `/events` refreshes
  the visible lists and shows "changed elsewhere" on an open edit form instead of replacing it;
  stage changes use `fetch` and update the row; tree expand state is kept in `localStorage`.
* A web manifest and icon allow "Add to Home Screen". There is no service worker in v1.

---------------------------------------------------------------------------------------------------

## 11. Tests

* `cargo test --workspace` needs no network and no terminal. Tests that fetch from the internet
  are `#[ignore]` and say why.
* Property tests (`proptest`): `PosKey::between` ordering; `Item::parse(to_bytes(x)) == x`;
  `Item::parse` never panics on arbitrary bytes; `merge3` laws: `merge3(b, x, b) == x`,
  `merge3(b, b, y) == y`, `merge3(b, x, x) == x`, and the result always parses.
* Store tests: stale writes, two threads and two processes writing, a kill between rename and
  journal append, reconcile after an outside edit.
* Sync tests run against a real `noted-server` on port 0 in the same process, and against a
  `Remote` double that fails at a chosen call, to show the four properties of §7.2.
* Server tests drive the router with `tower::ServiceExt::oneshot` and check status, headers and
  parsed HTML; they cover the Host check, CSRF, stale saves and the no-auth refusal.
* TUI tests feed `Msg` sequences to `update` and snapshot `view` on ratatui's `TestBackend` with
  `insta`.
* CLI tests use `assert_cmd` on a temporary store.
* Fixtures: `tests/fixtures/store-basic/` (a dozen items, two workflows, one archive) and
  `store-damaged/` (missing parent, cycle, bad front matter, stale `state`).
* CI: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
  `RUSTDOCFLAGS=-Dwarnings cargo doc --workspace --no-deps`, tests on Linux and macOS, and a
  build with Rust 1.88.

---------------------------------------------------------------------------------------------------

## 12. Open questions for the owner

Each has a default so that work is not blocked. Changing one later costs most where noted.

| # | Question | Default used | Cost of changing later |
|---|---|---|---|
| Q1 | Are stages checklist steps of a todo, or kanban columns an item moves through? | checklist steps (D6, D7) | high: model, both UIs |
| Q2 | Must the phone work offline, or is online use of the server's dashboard enough? | online only; offline is WP-73 | medium: adds a service worker and a browser-side store |
| Q3 | One shared store per server, or separate stores per user? | one store, several sign-ins (D17) | medium: routing and auth |
| Q4 | Flat `items/<id>.md`, or directories that mirror the tree? | flat (D3), plus an export command | high: store, sync, links |
| Q5 | Is losing comments inside front matter on rewrite acceptable? | yes (D4) | low |
| Q6 | Should the TUI edit bodies itself, or is `$EDITOR` enough? | `$EDITOR` | low: add a text-area widget |
| Q7 | Should the Ticket Tracker's `AGENTS.md` style guide be copied into this public repository? | not copied (it is in a private repository); `AGENTS.md` here was written for this project | none: replace the "Code style" section |
| Q8 | Is a Julia package wanted at all? | optional, last (WP-72) | none |
