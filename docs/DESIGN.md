# noted — design

`noted` tracks notes, todo items and activities in progress. The data lives in plain files
(Markdown, TOML, JSON). One Rust binary provides a terminal UI, a mobile-ready web dashboard, a
sync server and a command line. A store works fully offline; it can also sync with a server,
which is the ground truth.

This document is the implementer's contract: the decisions (§2), the on-disk formats (§4), the
interfaces between modules (§5) and the behaviour each part must keep (§6–§11). The execution
plan, split into work packages, is [`PLAN.md`](PLAN.md).

**Status.** §5 is frozen as of WP-00. The workspace compiles with every item of §5 declared in
the code with the signature shown here; the bodies are stubs (`todo!()`) until the work package
that owns the file fills them in. The code is the reference: where it and §5 differ, the code
wins and this file is corrected. Changing a public item of §5 means updating this file in the
same change.

**Changed (v1.2):** M9 (labels, stage graphs and editors) adds D27 to D38 and the items of §5
marked "v1.2". The M9 skeleton (WP-101a … WP-101c) declares them in the code with these
signatures, as WP-00 did for v1;
from then on the same rule holds.

**Changed (v1.3):** M10 (the desktop-first front ends) adds D39 to D42, the items of §5 marked
"v1.3" and the parts of §3, §9, §10, §11 and §12 marked "v1.3". It changes the look, the layout
and the front ends' own routes, hooks and views; it does not change a file format, the schema,
the sync protocol, an op or §4. The design for the owner, with a wireframe of every page and
view, is `work/ui-rework-1.md`; where it and this file differ, this file wins.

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

**Added (v1.2):** the owner's requests for M9, given on 2026-12-16.

| # | Requirement (owner's words, shortened) | Reading used here |
|---|---|---|
| R11 | Both text editors highlight syntax fully and show a live Markdown preview, on by default and switchable | D32, D34, D35; §9 "Editor", §10.3 "Editor" |
| R12 | Both editors have a vim mode; in the browser it can be switched off | D34 (TUI, on by default, `[ui] vim`), D35 (browser, a switch) |
| R13 | Workflow stages can be edited in the TUI too | the Workflows view (§9) |
| R14 | The dashboard is less clunky: a wider sidebar that is not cramped when its options open; an activity feed like GitHub's or GitLab's | §10.2 "Item page", "Timeline"; §10.3 "Sidebar" |
| R15 | A board with drag and drop that is independent of the workflow state: GitHub-style labels, columns as label filters; stages as a section under the description with a clickable graph on top, each stage with Markdown text; richer resources | D27, D28, D30, D33; §10.2 |
| R16 | A richer TUI with panels and a live-searched command section, closer to the Codex and Claude terminal interfaces | D36; §9 "Panels", "Command section" |
| R17 | Workflows are a full graph of stage dependencies, shown by the tracker of R15 | D29, D33 |
| R18 | Link parent and child tasks on both their graphs; do not duplicate the DAG | D38: one node per linked todo, child → parent on both trackers; §4.3, §9, §10.2 |

Settled with the owner for M9: labels replace tags as one concept; columns are label filters,
with Unsorted first and Todo, Doing, Blocked and Done in a store that `noted init` makes; an
existing store gets
columns only by an explicit command; a stage with unfinished prerequisites is locked; the
browser editor is a vendored CodeMirror 6 bundle and the page works without JavaScript; the
board and the stages never drive each other. Not in M9: several boards, assignees, milestones,
limits per column, an offline phone.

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
| D1 | **Rust for everything that ships**: one executable `noted` holding CLI, TUI, server and sync client. **Changed:** CONF-9 clarifies release linkage: Linux/musl is statically linked; macOS uses only Apple system libraries and frameworks. Edition 2024, MSRV 1.88, license BSD-3-Clause (as the repository's `LICENSE`). Julia is not on the runtime path; the file formats are the interface for it (WP-72). |
| D2 | **One tree of items.** A todo is an item with `kind = "todo"`, not a separate entity. Todos and notes nest freely. The Todos view is a query over the tree. |
| D3 | **Flat layout, stable ids.** Each item is `items/<ULID>.md`. The tree is in the front matter (`parent`, `position`), not in directories. A move or rename therefore changes one file and never a path, which keeps links and sync simple. Rejected: directories that mirror the tree (a move renames many paths, and concurrent moves conflict). `noted export` can write a mirrored tree for reading (WP-71). |
| D4 | **TOML front matter** between `+++` lines, then the Markdown body. `noted` writes front matter in a fixed key order with `serde` + `toml`. Unknown keys are kept. Comments inside front matter are lost when `noted` rewrites the file; the body is kept byte for byte. Rejected: `toml_edit` for format-preserving writes (three-way merge would need a second code path). |
| D5 | **Sibling order is a fractional key** (`position`, a short string compared bytewise; ties broken by id). Reordering changes only the moved item. Rejected: integer positions and child lists in the parent, which make every reorder touch several files. |
| D6 | **Every todo has at least one stage.** The default workflow on a new store is `simple` (one stage, "Done"). **Changed:** A todo whose only stage is named "Done" has one primary completion control: the dashboard checkbox (§10.3) or the terminal stage glyph and tick key (§9). This follows the copied stages, regardless of template slug (CONF-3). **Changed (v1.2):** the board's "Done" button is gone (D28); the single-stage checkbox on the item page and the tick key stay. |
| D7 | **Stage statuses are fixed**: `not_started`, `in_progress`, `blocked`, `done`, `skipped`. Stage *names* are free and come from workflow templates (D8) or are edited per todo. A todo is `done` when every stage is done or skipped. `cancelled` is set explicitly. **Changed (v1.2):** a stage may need other stages (D29); while one of them is unfinished it is *waiting*, a derived mark that is never stored, and `ops` refuse to move it away from `not_started`. The five statuses and the derived todo state stay as they are. |
| D8 | **Workflows are templates** (`workflows/<slug>.toml`). Creating a todo copies the stage list into the item. Editing a workflow never changes existing todos. **Changed (v1.2):** a template's stages have stable ids and dependencies (`id`, `needs`) in a schema 2 store; creating a todo copies the graph with fresh stage ids and copies each stage's `description` into the stage's `note`, its Markdown text (D30). |
| D9 | **A synced file is a *doc*, keyed by its store-relative path and versioned by the SHA-256 of its bytes.** There are no revision counters. Every write states what it expects to replace (`Expect::Hash`, `Absent` or `Any`); a mismatch is a stale write. The TUI, the web forms and the sync API all use this one mechanism. |
| D10 | **The store keeps a journal** (`.noted/changes.jsonl`): one JSON line per accepted change with a store-wide sequence number. It is the change feed for sync clients and for other local processes. Edits made outside `noted` (an editor, `git checkout`) are found by a reconcile scan and journaled with actor `fs`. |
| D11 | **Sync is state-based with a three-way merge**, driven by the client: pull changes since the last sequence number, merge with the saved base copy, push with hash preconditions, repeat on a stale push. Rejected: git as transport (needs git on every client, cannot serve the web UI, merges front matter by lines); CRDT libraries such as automerge or loro (the stored form would no longer be plain files); last-writer-wins (silently loses edits). |
| D12 | **Server wins, nothing is lost.** Changes to different fields, stages or text regions merge. When both sides changed the same thing, the server's value is used and the whole local version is *parked* under `.noted/conflicts/` for the user to inspect, restore or drop. |
| D13 | **Local-first clients.** The laptop TUI works on a local store, including offline. The phone uses the authoritative server's dashboard online; a form save updates that store immediately. One sync on the laptop (`u` in the TUI or `noted sync`) pulls server edits, merges, and pushes pending local edits. No sync action on the phone is required. |
| D14 | **Web UI is server-rendered** (maud templates, forms, POST-redirect-GET) and works without JavaScript. One small `app.js` adds live refresh over SSE, ticking a stage without a page load and remembered tree state. One hand-written `app.css`, mobile-first, light and dark. No JS framework, no build step, assets embedded with `include_bytes!`. **Changed (v1.1):** the stylesheet is written as several files under `assets/css/` and still served as the one `app.css` (§10.3, D23). **Changed (v1.2):** two more enhancements, still optional: `app.js` adds drag and drop on the board (D28), and a second script, the vendored CodeMirror bundle `editor.js`, replaces a text area by an editor (D35). `app.js` is written as several hand-written files under `assets/js/` and still served as the one `app.js`, as the stylesheet is (§10.3). The bundle is prebuilt and committed, so `cargo build` still needs no Node and no build step; without JavaScript every form works as before. |
| D15 | **One Markdown parser**: `pulldown-cmark` for link extraction (core), HTML (web, sanitized with `ammonia`) and the TUI preview (`tui-markdown`). Rejected for v1: depending on `md-render` for GitHub-exact output (it is unpublished and brings the style bundle); it can be added later behind a feature. **Changed (v1.2):** fenced code is highlighted by `noted-highlight` (D32) in rendered Markdown on both front ends and in the TUI editor; pulldown-cmark still finds the blocks and their info strings. The browser editor highlights with CodeMirror's own grammars (D35). |
| D16 | **Archives are blobs**: `blobs/<aa>/<sha256>` plus a small JSON description. HTML pages are stored as one self-contained file with scripts removed. Rejected: the `monolith` crate as a library (it pins every dependency with `=`, which would dictate versions for the whole workspace). An external command can be configured instead (§8). |
| D17 | **Single tenant.** One server serves one store. Several users and devices may sign in; all of them see the whole store. The actor name is recorded in the journal and the event logs. |
| D18 | **Auth.** Web: password (argon2id) and a session cookie (`HttpOnly; SameSite=Lax`, only a hash stored), CSRF token per session plus a same-origin check. API: bearer tokens (random 32 bytes, only the SHA-256 stored). A loopback bind may run without auth; any other bind refuses to start without it. TLS is the reverse proxy's job. |
| D19 | **Blocking code off the reactor.** The store API is synchronous. The server calls it through `spawn_blocking`. The TUI has no async runtime; sync and archiving run on a worker thread and report over a channel. The HTTP client is `ureq` (blocking, rustls). |
| D20 | **One mutation path.** CLI, TUI and web call the functions in `noted_core::ops` (create, move, set stage status, …). No front end edits an `Item` and saves it on its own. Each op loads, changes, normalizes, saves with `Expect::Hash` and appends an event. |
| D21 | **Tolerant reading, strict writing.** A store that was edited by hand or merged may contain a missing parent, a cycle or a stale derived field. Reading never fails for these: such items are shown under "Lost and found" and `noted doctor` reports them. Writers always normalize. **Changed (v1.2):** the same holds for stage dependencies (§4.3): a dependency on a missing stage or on itself is ignored, a cycle makes its stages wait until it is broken, and a stage that was started while it waits is shown as it is. These are *diagnostics*: reading, writing, sync and merge never refuse a file for them, `noted doctor` lists them, and each can be repaired on its own. The stage lock is a rule of the ops, which compare a todo's stages before and after a change (§4.3), not a property of stored data. A todo with more than one column label is drawn in the first of those columns (§10.2) and listed by doctor. |
| D22 | **Resource bounds**, each with a message: doc 1 MiB, blob 64 MiB, change page 1000 entries, request body = the matching bound, archive fetch 50 MiB and 30 s, at most 5 redirects, at most 5 sync rounds. All are constants in one module and configurable where §4 says so. **Changed (v1.2):** more bounds in `limits`: highlighting 128 KiB of code and 250 ms per rendered page, lines over 4 KiB drawn plain (D32); 64 labels, 16 board columns, 32 dependencies per stage; a preview request is bounded like the item form. |
| D23 | **Front-end look and structure (v1.1).** The dashboard takes its visual language from the Ticket Tracker (the colour tokens, cards, pill badges, pill filters, button variants, a top header with the navigation) and its structure from GitLab's boards and issue pages (a board of cards; an item page with the body in the main column and the attributes in a sidebar; a child-items widget; linked items). D14 still holds: server-rendered, no framework, no build step, usable without JavaScript. The TUI takes its look and feel from the terminal interfaces of Codex, Claude Code and OpenCode: almost no chrome, structure by space, weight and one accent colour, a dim hint row with the keys of the current view, prompts and the editor as a rounded composer, and a command palette (§9). Rejected: a tab bar and a bordered panel around every region (the first v1.1 draft), and OpenCode's background fills, which need to know the terminal's background. The findings behind this are in [`review/ui-rework.md`](review/ui-rework.md). **Changed (v1.2):** for the TUI, "almost no chrome" is replaced by panels (D36): the main regions are rounded panels, the focused one in the accent colour, with a docked command section and a status line. Still no background fills and no reversed rows. For the dashboard, the sidebar of the item page is wider and the activity feed is a timeline (§10.2, §10.3); the rest of D23 holds. |
| D24 | **The board is a query, not a model.** Its columns are Not started, In progress, Blocked and Done, each derived from the stages of the todo (§10.2). Stages stay checklist steps of one todo (D6–D8, Q1); a card changes column because its stages changed, and no board position is stored or synced. Rejected for now: one column per workflow stage with drag and drop, which needs stage ids in workflow templates and a new operation (WP-90). **Changed (v1.2):** replaced by D28. The board's columns are labels (D27) and a card's place is stored; stages and board no longer drive each other. The four derived classes stay as the *work state* of a todo (`WorkState`, formerly `BoardState`), used for glyphs and badges and once by `noted board init` (§6). WP-90 is withdrawn. |
| D25 | **The TUI edits bodies itself** in a multi-line editor built on `ratatui-textarea` (§9). It saves only the body, through `ops::update_item` with the hash it loaded. `$VISUAL`/`$EDITOR` stays available for the whole file. This answers Q6. **Changed (v1.2):** the editor is our own widget (D34), with highlighting and a vim mode; `ratatui-textarea` is removed. The editor also edits stage texts, resource notes and workflow stage descriptions. The save rules (hash-checked, body only, bytes kept, stale retry, drafts) stay. |
| D26 | **Touch sizes follow the pointer.** Controls are at least 44 × 44 CSS px where the primary pointer is coarse (`@media (pointer: coarse)`), and at least 24 × 24 CSS px elsewhere, so that the desktop layout can be dense (§10.3). |
| D27 | **Labels replace tags (v1.2).** An item's labels are its existing `tags` list: the key on disk, the name pattern `^[a-z0-9][a-z0-9_-]{0,31}$` and the set merge stay, so every tag is a label as it stands and no item is rewritten. A label may be defined in `noted.toml` under `[labels.NAME]` with a `color` (`#rrggbb`) and a `description`, both optional (§4.5). A label that an item carries and the config does not define, or defines without a colour, is valid and drawn neutral. A pill always shows the name, so nothing is told by colour alone. Its text is black or white, whichever contrasts more with the label colour (at least 4.5:1 for every colour). A border from the colour tokens keeps a pale or a dark label visible in both themes. The colours reach the page through a generated stylesheet `/label-colors.css`, so the CSP still forbids inline styles. Renaming or deleting a label changes every item that carries it when the op runs (§5.4); an item that another device labels while offline keeps the old name (§7.3). The word shown to users is "label". Rust names that say `tag` today stay; new ones say `label`. Rejected: a new key `labels` on disk (a v1.1 binary would see items without tags, and every item would change on its next save); capitals or spaces in names (they would break the tag pattern that v1.1 checks); a fixed palette of named colours (the owner asked for GitHub-style labels). |
| D28 | **The board is label columns (v1.2).** `[board] columns` in `noted.toml` lists the column labels in order. The board shows every todo. A todo is in the column of the first column label it carries, in column order; a todo with none is in a leading *Unsorted* column. A column has two halves (Q9): its open todos on top, in rank order (D31); then a rule "Closed (N)" that folds, folded when the board is shown; below it the column's closed todos, done or cancelled as on GitHub, ordered by the item's `updated`, newest first, then by id, whatever the ranks (§5.4). A move is `ops::move_card`: one hash-checked write that removes every column label of the todo, adds the target's label and sets the card's rank (D31). Ticking a stage never changes a card's column or rank, and moving a card never changes a stage or the todo's state: ticking the last stage closes the todo, which then shows in the closed half of its column with its Done badge; a cancelled todo shows there with its Cancelled badge; a reopened todo returns to the open half at its rank once its derived state is open (clearing the cancellation of a todo whose stages are all done leaves it done, in the closed half). Closing and reopening write nothing about a card's place. Moving a closed card changes its column only: it keeps its rank, stays closed and shows in the closed half of the target. A card is never placed next to a closed card: anchors and the Up and Down of a column are open cards only. Cards move by drag and drop (`app.js`), by a "Move to" control that works without JavaScript and on a phone, and by keys in the TUI. The message after a move offers Undo. The card's "Done" button is gone. `noted init` creates a schema 1 store and then gives it the columns `todo`, `doing`, `blocked` and `done` with their label definitions through `ops::board_init`, which raises it to schema 2 like any first use (§4.7). An existing store gets columns, and its todos a place, only from `noted board init` or the board page's matching button (§6, §10.2). Rejected: GitLab's closed list at the end (ticking the last stage would move a card to another column); leaving cancelled todos off the board and counting them (replaced by the owner's answer to Q9); a column key apart from labels (settled by the owner); several boards, limits per column, assignees, milestones (not in M9). |
| D29 | **Stages form a graph (v1.2).** A stage may list, in `needs`, the ids of stages of the same todo that it needs. It is *waiting* while one of them is neither done nor skipped. Waiting is derived and never stored. While a stage waits, `ops` set it only to `not_started`, and the refusal names the stages it waits for. A prerequisite may be reopened under a finished dependent: nothing cascades, and the dependent is shown as done and waiting. `ops` refuse a dependency that would close a cycle. The list order stays the display order and need not follow the graph. Rejected: dependencies by stage name (names are free and change); cascading a reopen (it would silently change other stages); dependencies between todos (the item tree and links cover them). |
| D30 | **A stage's text is its `note` (v1.2).** The existing key `note` holds the stage's Markdown and may now have several lines. A v1.1 note is one line of valid Markdown, so nothing is migrated. Where v1.1 showed the note on one line, front ends show its first line. Creating a todo copies each template stage's `description` into the stage's `note`. Rejected: a second key `text` beside `note` (two fields for one purpose); the text as a child item (settled by the owner). |
| D31 | **Card order is an optional rank (v1.2).** `[todo] rank` is a `PosKey` (D5). A column lists its open cards ranked by rank (ties by id), then unranked by id; its closed half by the item's `updated`, newest first, then by id, whatever the ranks (D28), and the rank of a closed card is kept and not shown. A move or a drag within a column sets the card's rank between its new neighbours and changes only that item and its event log, never a neighbour. Where the neighbours leave no rank between them (equal or adjacent ranks, or a first card with the smallest key `0` above a drop at the top), the move is refused with a message that names the neighbours that exist and says which card to move further down first (§5.4). `noted board init` ranks the cards it places in tree order. Rejected: a fixed sort (a drag within a column would not hold); a list of ids per column in `noted.toml` (every move would also change the config and conflict on sync). |
| D32 | **Highlighting is one small crate, `noted-highlight` (v1.2)**, used by the server and the TUI, so that `noted-core` stays free of it. It wraps `syntect` (`default-fancy`: pure Rust regexes, no `onig`) with the syntax set of `two-face`, the engine of syntax-render. It maps scopes to a fixed set of token kinds and returns the tokens of one line from a resumable line state. It resolves a fence's language from the info string and stops at a budget, after which code is drawn plain. Each front end colours the kinds itself. The dashboard writes a class `syn-KIND` per token; the hand-written stylesheet `css/syntax.css` defines the colour tokens `--tok-*`, light and dark, and gives each class one of them; the browser editor's highlight style uses the same tokens (D35), so there is one palette (§5.7, §10.3). The TUI has its own palette of the sixteen named colours. The dev profile builds the highlighting crates with `opt-level = 3` (§3). Rejected: syntect's themes and scope class names (two palettes, a class list that depends on the grammars, and RGB colours in a terminal need a known background); highlighting inside `noted-core`; `tree-sitter` (C, one grammar crate per language). |
| D33 | **The stage graph has one layout (v1.2)**: a pure function in `noted-core` (`graph::layout`) from local stages, parent presence and child count to layers, rows and edges. A long prerequisite edge passes through bends so each segment joins neighbouring layers. The dashboard draws server-rendered SVG with plain links to stage entries and the D38 destinations, no script and no inline style; the TUI draws it with box characters and falls back to a navigable list where it does not fit. Rejected: a layout in each front end; a graph library in the browser for a static picture. |
| D34 | **The TUI editor is our own widget (v1.2).** A pure core in `noted-tui/src/editor/` (a line buffer that keeps the loaded bytes, a modal layer, a grouped history) and a widget that draws it with highlighting from cached line states. Vim keys are on by default; `[ui] vim = false` turns them off, and the editor then works as in v1.1. The least vim set of §9 is complete, with counts and operators over motions and text objects. Rejected: `edtui` (no counts, no general operator and motion grammar, cannot take our colours, keeps up to 100 copies of the buffer for undo); `ratatui-textarea` (cannot colour tokens). |
| D35 | **The browser editor is a vendored CodeMirror 6 bundle (v1.2).** One prebuilt `editor.js` with `@replit/codemirror-vim` and the 18 languages of §5.7 (Q11), committed with its sources, lockfile, refresh script and notices (§3), compiled into the binary. A small hand-written `editor-glue.js` mounts it in a shadow root over a textarea marked `data-editor`, so the CSP stays `default-src 'self'`. The textarea stays the form field; without JavaScript nothing changes. The bundle is loaded only where an editor is switched on and is served precompressed (gzip; brotli where the browser offers it). With a fine pointer the editor, vim keys and the live preview are on. With a coarse pointer the page keeps the plain textarea with vim off, and an "Editor" switch turns the editor on. The browser remembers the three choices. The preview is rendered by the server (`POST /preview`) and highlighted by D32 with the same colour tokens. Rejected: a light-DOM mount with a nonce per response (a weaker policy; it is the fallback if the Safari check, Q13, fails); Monaco or an editor framework (size, web workers); Node in `cargo build`. |
| D36 | **The TUI is drawn in panels (v1.2).** The main regions of a view are rounded panels with their name in the top border. The panel that has the keys has its border and name in the accent colour; the others are dim. A command section docked at the bottom (`:` or `Ctrl-P`) lists the actions of the current view and filters them as one types. A status line under it shows the store, the view, the sync state and the last message. Below 60 columns only the focused panel is shown. Rejected: D23's frame without chrome for the TUI (the owner asked for distinct panels); a palette floating over the view (it hides what it acts on). |
| D37 | **Schema 2, protocol 1 (v1.2).** A store is schema 2 once it holds something a v1.1 binary would misread: label definitions or board columns in `noted.toml`, stage dependencies, a stage or resource note of several lines, or workflow stage ids or dependencies. Every op that writes such a thing into a schema 1 store raises `noted.toml` to `schema = 2` in the same batch; `noted doctor --fix` raises a store that got such a thing by hand. Opening, reading or syncing a store rewrites nothing, and a schema 1 store stays schema 1 until then: a store is schema 2 exactly when schema 2 content was written into it. `Store::init` creates a schema 1 store (the v1.1 bytes), and a store that only it made stays schema 1; `noted init` raises it only because it then calls `ops::board_init`, which sets the four default columns and defines their four labels (§4.5). A v1.2 binary reads schemas 1 and 2. Two rules hold wherever a doc is installed (an op, a server PUT, a pull, a clone, a restore): the schema never goes down, and a doc that needs schema 2 is never installed under a schema 1 `noted.toml` (§4.7). A v1.1 binary that opens a schema 2 store stops with its existing message. A v1.1 process that was already running is not stopped by anything, so the **upgrade rule** is that every v1.1 process on a store is stopped before a v1.2 feature is first used in it (§4.7, Q10). The sync API keeps its routes and bodies, so the protocol stays 1: a v1.2 client states the highest schema it reads in a header on every request, a v1.2 server of a schema 2 store refuses a request that does not state 2 (a v1.1 client reports the refusal as a plain error), `Info` gains `max_schema`, and a push sends `noted.toml` before what depends on it (§7.1, §7.2). Rejected: staying at schema 1 (a v1.1 binary would reject the new `noted.toml` keys with an unclear message and could bypass the stage lock); migrating at open (it rewrites files the user did not touch); protocol 2 (v1.1 clients of schema 1 stores would stop working); a fence against a running v1.1 process (it would need a change to v1.1, which cannot be made). |
| D38 | **Link the trackers of related todos (v1.2).** On each todo's tracker show its direct todo children before its stages and its direct todo parent after them. One node represents each visible neighbour; the arrow points child → parent on both trackers. These are read-only links derived from the acyclic tree projection, never copies of neighbours' stages or cross-item prerequisites. No format, schema, mutation, lock, merge or sync rule changes. §4.3 defines the bounds and layout; §9 and §10.2 define navigation. |
| D39 | **Two layouts, desktop first (v1.3).** The dashboard has a *compact* layout (under 900 px: v1.2's, kept as it is) and, from 900 px, a *desktop* layout that uses the whole window; from 1280 px it is *wide*, from 1920 px *extra* (§10.3). There is one set of URLs and one markup: the width decides. Compact rules are the ones outside any media query; desktop rules are only inside `min-width` queries of 900, 1280 and 1920 px, at the end of each stylesheet, and every other width (gutter, columns, measure) is a token of `base.css` (a custom property cannot stand in a media query, so the three breakpoints are literals, and a test finds no other number in a query). The TUI has a *compact* layout (under 120 columns or under 28 rows: v1.2's, kept), a *wide* one from 120×28 and an *extra* one from 180 columns (§9 "Size classes"). The desktop browser and the big terminal are designed, built and looked at first; the phone and the small terminal must still reach every action and are polished later, with the owner. Every gesture (a drag, a graph gesture, a picker's search) has a form or a key beside it, and every action works without JavaScript. Rejected: a separate mobile site or route set (two templates for one page); a `max-width` query that undoes desktop rules (it leaks into the other layout); markup written twice and hidden by CSS. |
| D40 | **One Items view, kept addresses, and a toast for Undo (v1.3).** Tree, Todos and Search are one view, *Items*: in the browser `GET /items`, in the TUI `ViewId::Items` (§9), both the result of one pure query, `Index::items` (§5.4 "index/items.rs (v1.3)"), so a filter means the same in each. `/tree`, `/tree/{id}`, `/todos` and `/search` answer a 302 to `/items` with their filters mapped (§10.2) and keep doing so (Q21); the v1.1 keys `1`, `2` and `/` of the TUI land in Items. **The Board's Undo is a toast** that takes no room in the page (§10.2 "Board"): the redirect `/board?moved=ID&hash=H&from=COL&was=RANK#card-ID` that v1.2 sends after a card move is **kept**, because without JavaScript it is the only carrier of what Undo needs (the card's new `hash`, its old column and rank); the page draws the same toast from it, scrolled to the card and not to the top, and with a script the four query values leave the address once the toast closes. The receipt "has changed since" stays: a card that was written after the move shows the toast without Undo and Undo writes nothing. Undo is an ordinary card move with the card's `hash` and the `config` hash the page showed. This is decision 2 of the WP-120 review (`ui-3.md`, "For the rework"). |
| D41 | **The `data-` hooks of v1.3.** Scripts find markup only by `data-` hooks (§10.3), and this is the complete list of changes to them. **Kept with their meaning:** every hook of v1.1 and v1.2, among them `data-live`, `data-draft`, `data-unsaved`, `data-editor`, `data-preview`, `data-editor-preview`, `data-card`, `data-card-form`, `data-hash`, `data-column`, `data-board`, `data-closed`, `data-move-message`, `data-advance-form`, `data-protect-focus`, `data-protect-open`, `data-stage-*`, `data-tracker`, `data-tree-node` and `data-cancel`. **New:** `data-pick`, `data-pick-search`, `data-pick-list`, `data-pick-count` (the picker); `data-pop` (a pop-over that Esc and an outside click close); `data-toast`; `data-side` (a side column); `data-column-handle`, `data-column-menu`, `data-add-column` (the board's columns); `data-dag`, `data-dag-node`, `data-dag-edge`, `data-dag-port` (the graph's gestures); `data-items`, `data-filter`, `data-peek` (Items). **Changed:** the live region `data-live="todos"` of the Todos page is `data-live="items"` on the Items list. **Gone with their markup:** `details.board-settings` (the Columns box) with its `data-protect-open`, and the Todos tab row. |
| D42 | **The workflow editor is one form with one hash (v1.3).** `GET /workflows/{slug}` is one form with one `hash`, the workflow file's: the name, and for every stage its id, name, needs, order and description. **Save is one `ops::save_workflow` with `Expect::Hash(hash)`.** The needs are fields of this form (`needs_present`, `stage_key`, `need`, §10.2). Dragging in the graph and the row buttons (up, down, remove, add) change the *draft* only, which is the form's own fields; with a script the graph is drawn again from the draft by `POST /workflows/{slug}/preview`, which writes nothing. A stale save (409) or an invalid one (422, a cycle among them) therefore shows the form again with the typed graph, descriptions and `data-unsaved`, and nothing has to be carried beside it. `:w` in any description editor saves the whole form, `:q` leaves when the whole form is clean (the graph counts), `:q!` leaves anyway. Without a script the up, down and remove buttons stay forms of their own that post to `POST /workflows/{slug}/stages` with the `hash` the page showed (`ops::edit_workflow`, as in v1.2), and the needs are the form's tick boxes. v1.2 had separate forms, with separate versions, for the description, the needs and the rows: a field typed in one could be lost or half saved by another; one form has one decision. This is decision 1 of the WP-120 review. The TUI has no draft: each of its edits is its own write with the workflow `hash` the view drew (§9 "Workflows"). Decision 3 of that review, the TUI keys, is §9 "Keys (v1.3)". |
| D43 | **The TUI and the web dashboard offer the same actions (v1.3, WP-144).** Parity is a rule, not a hope. An action on an item, a stage, a resource, a label, the board or a workflow that one front end offers, the other offers too, through the same `noted_core::ops` function, with the same version check and the same refusals; a stale write keeps what was typed in both (§9, §10.2). **Parity is about actions, not about gestures or layout.** Exempt, each for a stated reason: dragging (a card, a column, a graph node, a stage) is a pointing gesture, and every drag has a key in the TUI and a form in the browser that do the same write; editing in `$EDITOR` is a terminal tool, and the browser has its own editor (D35); login and logout belong to the browser's session, while the TUI and the CLI use the store's own credentials; live previews and the drawn graph are displays, not actions; copying a link is the terminal's OSC 52 and the browser's own clipboard. A package that adds an action to one front end adds it to the other in the same milestone, or adds a row to the parity table of `docs/work/ui-rework-1.md` §10 with the package that closes the gap; that table is checked by the reviewer of every M10 package. The CLI is not a front end in this sense: it gets the commands the owner asked for, and each is an op. Rejected: parity as a goal without a list (v1.2 drifted: the browser could rename a label and delete a resource's archive, the TUI could not; no one decided it); parity of gestures, which would put a drag in a terminal. The owner asked for this on 2026-12-18 (`docs/work/ui-feedback-1.md`). |
| D44 | **A resource is a link or a file (v1.3, WP-144).** A `[[resources]]` table has exactly one of `url` (a link, as in v1.1) and `file` (`"sha256:<64 hex>"`, the hash of a blob, D16). The bytes of a file are a blob with its description (type, size, a cleaned file name, §4.6), so storing, hashing, verifying, serving, sync and the 64 MiB bound already exist; what is new is the key (§4.2), four ops (§5.4) and the front ends' actions. **A file resource is schema 2 content (D37):** the op that writes it raises `noted.toml` in the same batch, and a v1.1 binary refuses the store at open instead of meeting an item it cannot parse (a resource without `url` is "unreadable" to v1.1). v1.2 is not released, so no store outside the project holds schema 2 yet and no schema 3 is needed. **Edit:** `ops::edit_resource` changes a link's address and the title of either kind, with the item's hash; to replace a file, attach the new one and remove the old one. **Attach** is two steps with different guarantees: the bytes and their description are stored first (content-addressed, immutable, harmless when nothing refers to them), then one item write with the hash the author saw adds the resource; a stale hash leaves the bytes unreferenced and says so. **Delete** is `ops::remove_resource`, unchanged: the bytes stay (nothing counts references across items and devices, and a second item or another device may still use them; Q23). **Events:** none, as for `add_resource` today; `archived` stays the archive's. Rejected: a link whose `url` is made up (it would lie, and archives are copies of a page, not of a file); a `[[files]]` table (a second id space, order and panel, and every op twice); keeping the file inside the item (the 1 MiB document bound, D16); deleting bytes with the resource (shared bytes; Q23). This decision lifts, for resources only and as far as the need is shown, three rules of M10: "no new op", "file formats untouched" and (with D45) "no dependency change" (§3 "What D43–D45 lift"). |
| D45 | **A browser upload is a multipart form, streamed to the blob writer and bounded (v1.3, WP-144).** `POST /items/{id}/files` takes `multipart/form-data`, the only encoding in which a plain form (no script) sends a file. The fields come before the file in the document, and the server reads them in that order: `csrf`, `hash`, `title`, then `file`; it refuses (403) when `csrf` is not first or does not match the session's token (constant-time, as `CsrfForm`) and checks the same-site header first, so no byte of a file is read for a forged request. The file part goes chunk by chunk into `Store::blob_writer` (nothing but one chunk is in memory), at most `limits::MAX_BLOB_BYTES`, under `MAX_BLOB_UPLOADS` and `BLOB_UPLOAD_TIMEOUT` as `PUT /api/v1/blobs` has them. **Dependency:** `axum`'s feature `multipart`, which brings `multer 3` (MIT, parser only; its other dependencies are already locked, §3). Rejected: a hand-written multipart parser (about 200 lines of boundary scanning over chunk edges, written for one use; the parser is the part that hostile input reaches); a raw-body `fetch` upload (works only with a script, and every action works without one); `base64` in an urlencoded form (a third more bytes, all in memory, over `MAX_FORM_BYTES`). **What a browser cannot do:** a file input cannot be refilled, so a stale (409) or refused (422, 413) upload shows the page again with the typed title, `data-unsaved` and the words "choose the file again"; the cost is one more choice of the file, and the bytes of a stale upload stay as unreferenced blob. |
| D46 | **A parent is chosen in a tree (M11, WP-150).** The Move pop-over of the item page, the Parent field of the editor page and of the new-item page, and a page of its own, `GET /items/{id}/move`, draw one component, `parent_tree` (`pages/parent_tree.rs`): nested `<details>` lists in tree order from the index, one radio per row (name `parent`; the value is the item id, `""` is the top level), the branches on the path to the chosen row open and the others closed with the number of items below, the current parent marked with the word "now", the item itself dimmed with no radio and its subtree not listed (nothing that would make a cycle can be chosen), and never more than `limits::MAX_ITEM_ROWS` rows (the path to the current parent first; a sentence says when rows are left out and the wider view's search answers from the whole index). As built (M11, WP-150; WP-154) a row is one line in the three small places (the Move pop-over, the Parent field of the editor page and of the new-item page) and two lines at most in the wider view, cut with "…" (the whole title is its `title` attribute), with its "N below" and "now" right-aligned and never wrapping; the indent stops after six levels and a row at depth seven or more has a second line "in PARENT", so that the place stays readable by text; the markup stops nesting at 32 levels (a deeper row is a row of the deepest list, and `data-tree-parent` names the row above it, which the script follows); "Now under" and "Chosen" are one line each, cut at the front so that the end of the path stays in view (no more than the last four segments, with "…" in front when ancestors are left out; their `title` holds the same segments, each whole), and "Chosen" is hidden while it equals "Now under"; the tree's list scrolls inside the panel, so that Move stays in view. A script adds the Find field (a case-insensitive substring of the title; a row stays when it or a row below it matches), the live "Chosen" line and the scroll to the chosen row; without it the native triangles, radios and Move work and the wider view's `?q=` is the search. In the side column the Move panel is in the flow below 1280 px; from 1280 px it is `min(30rem, 40vw)` wide and lies over the main column at the side column's right edge where the browser has CSS anchor positioning, and stays in the column otherwise (the pop-over of the editor and new-item pages stays in its column at every width); no panel is wider than that, and "wider" is the page, in two columns (the tree and a sticky panel) from 900 px and in one below (D39 allows no 1100 px edge). The write is unchanged: `POST /items/{id}/move` with `action=to`, `parent`, `hash` (`ops::move_item`, placed last; ↑ and ↓ stay the reorder), except that a Move to the parent the item already has writes nothing and keeps its place (§10.2); the editor posts `parent` with its form (`ops::save_edited_item`); a 409 draws the item page again with the pop-over open, `data-unsaved` and the chosen radio ticked, a 422 keeps the choice if its row is still offered. The TUI's move prompt becomes an outline of the same tree (a `PromptKind::Choice` whose rows carry their indent; §9). Rejected: a tree fetched lazily (a route and a script for what the index answers in one page), an ARIA `role="tree"` (it needs roving focus in a script), a modal dialog (the pop-over rules), drag in the tree, a position choice in the browser (Q39). |
| D47 | **A todo's stages are saved in one write, from a page of their own (M11, WP-150).** `ops::replace_stages(store, id, drafts, expect, actor)` replaces the whole stage list of a todo in one item write through the shared write path: `expect` is the item's hash; a stage that the draft names by `id` keeps its status, note and time and takes the draft's name and needs; a new stage is `not_started` with a fresh id; a stage that the draft leaves out goes with its status and note (`clear_removed_stage_needs` drops the needs that named it); the order is the draft's; the result passes `check_stages` and so `graph::check_change` (§4.3: an unknown need, too many needs and a cycle are refused; no status changes, so nothing is "waiting"); an empty list is `LastStage` (D6); an unchanged list writes nothing (`Ok(None)`); **no `stage` event** is written, because a `stage` event is for a status change (§4.4) and the log keeps the earlier ones by stage id; **the `state` event is written when the derived state changes**, exactly as every stage op gets it through `change()` (`ops.rs:516-529`, `state_event`: a draft that removes the last unfinished stage of an open todo writes `state open→done`, as `edit_stages` `Remove` does), and the shared write path's `labels` event is written only when the label set changes, which a stage op never does, so there is none. The page `GET /items/{id}/workflow` and `POST /items/{id}/workflow` (with `…/preview`, which draws the draft and writes nothing) is the workflow editor of D42 for one todo's stages: one form, the item's `hash`, the live graph and the direct editing of `js/dag.js` unchanged, the stage's status shown and not edited (the item page edits it, where the lock explains a refusal), no description editor (a stage has a note, edited on the item page). The form carries `was`, the stage ids that the author saw, and a stage that goes with a status other than `not_started` or with a note needs the box `drop` ticked (native `required`; the server refuses a save without it, 422): "What saving does" lists it. A stale save (409) draws the page again with the draft, the **current** status of every kept stage, the current hash beside the draft and `data-unsaved`; a stage that exists in the item and not in `was` is put back as a card marked "added elsewhere", so that saving cannot drop what the author never saw; and a kept card whose name, needs or place differ from the item now carries the line "In the item now: named X · needs A, B · place n" (the differing parts only), whoever made the difference (`was` carries ids only, so the server cannot tell the author's edit from another writer's), and the page says how many cards are marked and that saving again writes the draft over them. **Why one op:** `edit_stages` is one stage per write, each step valid alone, but a stale or refused step in the middle leaves the first k of n written, on this device and then on every other, and the draft neither saved nor unsaved; n batches are n sync changes and n live refreshes of every open page; and turning a draft into steps is a second copy of what the op knows (order, the needs of a removed stage). The TUI and the CLI keep `edit_stages`: each of their edits is one gesture and valid by itself. `todo.workflow` stays the slug the stages were copied from, shown as "Started from"; the Board and the Items filters read it and it is not rewritten. **A todo that starts with its own stages (Q42):** `NewItem::own_stages` (default `false`) makes `create_item` write a todo with **no `workflow` key** and one stage, "Done", from the constant `Workflow::simple()` (`workflow.rs:98`), not from `todo.default_workflow` (which a store can name anything: "simple" is the default only in a store that `Store::init` made, `config.rs:177`) and without reading any workflow document; `workflow: Some(_)` together with `own_stages` is refused (`Invalid`, key `workflow`). The browser's new-item page, `noted add --own-stages` and the TUI's choosers offer it; the stage page of such a todo says "These stages belong to this todo." and never "Started from". A todo made from a ready-made workflow keeps its slug as the record of where it came from, also after its stages differ (D6 holds: the todo has one stage). **Words (Q34):** "Stages" for a todo's own list, "workflow" for the ready-made lists of the Workflows tab; no tab, flag, route or file is renamed. This lifts "no op is added" for this op only (§3 "Changed (M11)"). |
| D48 | **A repository is a git address that `noted` clones on request, and the third kind of resource (M12, WP-170; Q30, Q31; replaces the M11 reference-only D48).** A resource is a link, a file or a repository, told apart by one function, `Resource::kind() -> ResourceKind` (`Link`, `File`, `Repository`). A repository has three keys, flat in `[[resources]]` right after `file` (§4.2): `git`, the address as typed (without `#BRANCH`), `git_ref`, an optional branch or tag, and `git_pin`, the optional commit the reference is pinned to; `url` is empty and not written; exactly one of `url`, `file` and `git`. The owner's word is "clone it, and keep the reference": the reference (`git`, `git_ref`) and the pin (`git_pin`) are **stored and synced**; **the clone is not**. It is a directory of **this device**, `STORE/.noted/repos/ITEMID-RID/` (D51), made on an explicit command or key and never read, copied or mentioned by sync. `git_pin` is written by `ops::pin_repository` only, from the commit that a clone or an update found, with the item's hash the caller saw; **`noted` never moves it on its own**: `noted repo update` fetches the reference's tip and pins it (D51), an edit of the address or the branch drops it. The three keys are merged as one value (§7.3). **`noted serve` never runs `git`**: the crate that starts it, `noted-git`, is not a dependency of `noted-server` or `noted-sync` (D52). The browser shows the reference, the pin and a copy-able clone command, and adds, edits and deletes the reference through `noted_core::ops`; it cannot know whether a clone exists on any device (§10.2). Rejected: a reference that `noted` never follows (the M11 plan: the owner asked for the clone, Q30); a clone inside the synced data (it would be uploaded as blobs or would make `git` run in sync); `git_path` and `git_web` (a clone is of the whole repository, and a web address is one more key to keep right: Q48). |
| D49 | **A repository address is checked when it is written, never when it is read; it is untrusted when it is used (M12, WP-170; Q33).** Four forms, each ASCII only (§4.2 rule 2 has the grammar): `https://` and `http://` with no user part (a credential in the address would be synced and is refused with a plain sentence; **`http://` is accepted with a notice** at every front end that writes one, `repository::HTTP_NOTICE`, because over plain HTTP a credential helper sends its password in the clear and a first clone pins what a man in the middle served, which sync then spreads: Q50), `ssh://` and scp-like `git@host:group/repo.git` with an optional user name that has no colon, and the GitHub shorthand `OWNER/REPO`, which `noted` expands to `https://github.com/OWNER/REPO.git` itself (`gh` is never run: Q43). Each with an optional `#BRANCH` that is **input syntax only**: `RepoInput::parse` splits at the first `#` and the stored value has no `#`. Refused: `git://`, `file://` and any path, `ext::` and every `scheme::`, every other `scheme://`, a value that starts with `-`, a host that starts with `-` or `.`, whitespace, control characters, a quote, more than `limits::MAX_GIT_ADDRESS_BYTES`. The pure functions `repository::check_address`, `check_ref` and `check_pin` are called by the ops on what they write (D21); a stored value that fails its check is read, shown as text and written back unchanged, is a diagnostic of the second class, offers no clone command, and is never given to `git`. **A value is checked again when it is used:** `noted-git` refuses to run on a stored address, reference or pin that fails its check, puts `--` before every positional and never builds an option from a value (D52). A token typed into the path of an `https://` address is a path like any other and is not detected; every Add form says "no password or token in the address". |
| D50 | **Schema 3 is raised in place by the first repository (M12, WP-170; Q31).** The keys of D48 are schema 3 content: `Item::needs_schema_3`, the classifier of `store::required_schema` returns a **level** (1, 2 or 3) and `ops::schema::raise` writes `noted.toml` with the highest level that any document of the batch needs, in the same batch as the item; `config::SCHEMA` is 3, `MIN_SCHEMA` stays 1. **Migration is one number**: opening, reading, syncing and `noted doctor` raise nothing, a store that never holds a repository stays at 1 or 2, and when the first repository is written `noted.toml` goes to `schema = 3` and every other byte stays, so a present store loses nothing. Every build before M12 refuses a schema 3 store with its plain message, opens nothing and changes nothing; there is no machinery for it to keep syncing, and **no downgrade command**. The sync engine says which level a store needs (`SyncError::Inconsistent` names it) and refuses an M12 client at 3 against a server that supports less. The order of upgrade is a rule for people (§4.7): run an M12 build on every `noted serve` and every syncing device before the first repository is added. Rejected: the keys as schema 2 content with an order of upgrade (the M11 plan): an older build **opens** the store, meets one unreadable item, and sync stops at that item in every round (a 422 from the server ends the whole round) until the repository is removed, with three builds in three half states; a second schema constant with its own mechanism; a downgrade command. |
| D51 | **A clone lives in `STORE/.noted/repos/`, is made on request and is never changed except by git's own move to a pin (M12, WP-170).** The directory is `ITEMID-RID` (the item's ULID, `-`, the resource's six-character id), made in `.new-ITEMID-RID` and renamed into place, under an advisory lock per clone; the name never comes from an address or a title. `noted repo clone ITEM [RID]` makes it (a full clone, default branch or `git_ref`) and, when the resource has no pin, pins the commit it cloned; with a pin it checks that commit out detached. `noted repo update` is the one command that moves the pin: it fetches the reference's tip into a private ref `refs/noted/tip`, pins that commit (one `pin_repository` with the hash the caller saw) and moves the clone's HEAD to it **only when that loses nothing** (no tracked changes, no rebase, merge, cherry-pick, revert or bisect in progress (read from `.git` without a git call; `repositories.md` §7.3a), HEAD on a branch or on a commit that a ref holds; git itself refuses to overwrite an ignored or an untracked file: `--no-overwrite-ignore`); otherwise it pins and says the clone was not moved. **The store's watcher does not watch `.noted/`** (the root without recursion, and `items/`, `workflows/` and `blobs/` with it), so a clone costs no inotify watch (§3 "Changed (M12)", WP-174a; Q51). A clone whose `origin` is not the address is refused with both ways out. `noted` never runs `push`, `commit`, `merge`, `rebase`, `pull`, `reset`, `clean`, `stash`, `gc`, `config` (a write; C6 reads one key), `remote` or `submodule`, never edits a file in a clone and never removes a clone: **deleting the resource keeps the clone** (Q23 for files; Q47), and `noted doctor` lists directories that no resource names. `noted repo path` prints the path; the TUI copies it. Rejected: a clone in a user data directory (Q44); one `--depth 1` clone (it cannot hold an older pin); `git pull`; `stash` or `reset --hard` to make an update succeed. |
| D52 | **`git` is started only by `noted-git`, only on an explicit command or key, and as a hardened child (M12, WP-170).** The code is the crate `noted-git`, a dependency of `noted` and `noted-tui` only (a test reads the manifests); R1: no `git` from sync, open, `doctor`, the TUI's start or refresh, a page draw or `noted serve`. The child gets an argument vector (no shell), **`--` before every positional**, every option value as `--option=VALUE`, no value of ours that starts with `-`, a cleared and rebuilt environment with `GIT_ALLOW_PROTOCOL=http:https:ssh` (git refuses `ext`, `file`, `git` and unknown helpers also after an `insteadOf`), `-c core.hooksPath=/dev/null -c core.fsmonitor=false`, `--template=` on clone, no submodule recursion, `transfer.fsckObjects=true`, `GIT_SSH_COMMAND` with `BatchMode=yes`, no prompt (`GIT_TERMINAL_PROMPT=0`, empty `GIT_ASKPASS` and `SSH_ASKPASS`) in batch mode, stdin `/dev/null`, its own process group that is stopped with `TERM`, `CONT` and `KILL` after the call's timeout or a cancel, explicit `--git-dir` and `--work-tree`, and every line of git's output cleaned of control characters before `noted` shows it (§5.8 has the calls, the environment and each threat). The CLI may run git **interactively** (git writes to the terminal and may ask for a password) when stdin and stderr are terminals; the TUI never does and tells the user the CLI command to copy. Rejected: a git library (a second implementation of every transport, and a new dependency); `gh repo clone` (a second program, per-device protocol, untested here: Q43); running git inside `noted-server` (a stored address could then make the server contact it). **The user's own git configuration still applies** (`HOME`, `XDG_CONFIG_HOME`: proxies, credential helpers, `insteadOf`): a `filter.NAME.smudge` that the user defined runs on content whose `.gitattributes` names `NAME`, as in their own `git clone`; `noted` does not read `.gitattributes` (Q49), and `GIT_LFS_SKIP_SMUDGE=1` keeps git-lfs from downloading (shown on C1 with git-lfs 3.8.1; C4 with git-lfs not tried). **Windows is not a target of M12**: macOS and Linux only. |
| D53 | **One path to the store, a runner that tests can fake, and the pin as one versioned write (M12, WP-170).** `noted-core` holds only pure code (`repository.rs`: checks, `RepoInput`, `Repository`, the quoted clone commands) and three ops: `add_repository`, `edit_repository` and `pin_repository`. `noted-git` holds `GitRunner` (a trait), `RealGit`, `FakeGit` (a queue of answers and a log of calls, a plain item so the CLI's and the TUI's tests use it) and the actions `inspect`, `clone_repository` and `update_repository`. An action receives its `Target` from the front end with the item's `hash` as the front end showed it, reads no item, runs git outside every lock of the store, and calls `ops::pin_repository` at most once with `Expect::Hash`; a stale hash is a plain refusal and the clone stays. The pin is the only write of `noted-git` to the store. The CLI (`noted repo add | edit | clone | update | status | path`), the TUI (keys in the Resources panel, a worker of its own for git) and the browser (reference, pin, copy-able commands; no route that writes a pin) change the store only through these ops. Tests need no network: fake-runner tests assert the argument vectors; real-`git` tests run against a local bare repository with `insteadOf` and a runner that allows `file` for that value only (`RealGit::for_tests`); a fake `git` script on `PATH` shows the CLI. |

---------------------------------------------------------------------------------------------------

## 3. Workspace layout

```
Cargo.toml                    workspace; [workspace.dependencies] pins every shared crate
Cargo.lock                    committed; CI builds with --locked
rustfmt.toml                  edition 2024, max_width 100
.github/workflows/ci.yml      the checks of §11
AGENTS.md                     rules and code style for the agents that implement the WPs
crates/noted-core/            model, formats, store, index, merge, ops. No network, no async.
    src/id.rs                 ItemId (ULID), short ids for stages and resources
    src/position.rs           PosKey (fractional keys)
    src/hash.rs               Hash (SHA-256)
    src/path.rs               DocPath, DocKind, path rules (§4.1)
    src/item.rs               Item, Kind, Resource, parse and write, validation, normalize
    src/frontmatter.rs        split/join `+++` front matter
    src/todo.rs               Todo, Stage, StageStatus, TodoState, Progress
    src/workflow.rs           Workflow templates, instantiate
    src/config.rs             noted.toml, .noted/local.toml, the user config, store discovery
    src/events.rs             per-item event log (JSON lines)
    src/store/                mod.rs (Store), fsio.rs (atomic write, lock), journal.rs,
                              reconcile.rs, blobs.rs
    src/index/                mod.rs (Index), tree.rs, todos.rs, links.rs, search.rs;
                              v1.3: items.rs (ItemFilter, Index::items, D40)
    src/merge/                mod.rs (merge3), item.rs, stage_order.rs, toml.rs, jsonl.rs
    src/ops.rs                every mutation the front ends offer (D20)
    src/proto.rs              serde types of the sync API (§7.1)
    src/limits.rs             the bounds of D22
    src/repository.rs         M12 (D49, D53): RepoInput, Repository, check_address/ref/pin, the
                              quoted clone commands; pure, starts no process
    src/label.rs              v1.2: label definitions, Color and contrast (D27)
    src/graph.rs              v1.2: waiting, cycles, tracker links and layout (D29, D33, D38)
    src/index/board.rs        v1.2: the board and label queries (D28, D31)
    src/merge/needs.rs        v1.2, private: `needs` sets and cycles that a merge makes (§7.3)
    src/merge/config.rs       v1.2, private: labels and columns of noted.toml, workflow stages by id (§7.3)
    src/ops/                  v1.2, private: labels.rs, board.rs, stages.rs, workflow.rs, schema.rs
                              (§5.4); v1.3: files.rs (D44, WP-146); `ops.rs` declares them and
                              re-exports their ops
crates/noted-highlight/       v1.2 (D32): lib.rs (TokenKind, Span, `block`, re-exports),
                              lang.rs (the language list, fence resolution), scope.rs (scopes to
                              kinds), line.rs (LineState), doc.rs (DocState: Markdown with
                              fences), budget.rs (Budget)
crates/noted-git/             M12 (D52, D53): the only code that starts `git`. lib.rs (GitRunner,
                              GitCall, Mode, GitError), env.rs (the environment, HARDEN), text.rs
                              (clean_line), real.rs (RealGit, supervision), fake.rs (FakeGit),
                              inspect.rs, clone.rs, update.rs (the actions, §5.8); depends on
                              `noted-core`, `rustix` and `thiserror` only
crates/noted-sync/            remote.rs (Remote trait, HttpRemote), state.rs, engine.rs,
                              conflicts.rs, clone.rs
crates/noted-archive/         fetch.rs, guard.rs (address rules), inline.rs, lib.rs (archive_url)
crates/noted-server/          config.rs, app.rs (state, router), auth.rs, guard.rs (host, CSRF,
                              headers), api.rs (/api/v1), events.rs (SSE), render.rs (Markdown),
                              assets.rs, pages/{layout,board,tree,item,todos,workflows,search,sync,login,blobs}.rs,
                              v1.2: pages/{stages,labels,preview,activity,graph}.rs,
                              v1.3: pages/{item_edit,items,dag}.rs, pages/files.rs (D45, WP-147),
                              M12: pages/repositories.rs (D53, WP-178)
    assets/                   css/{base,board,item,tree,pages}.css (served as one app.css, §10.3),
                              manifest.webmanifest, icon.svg,
                              v1.2: css/{stages,labels,editor,syntax}.css, editor-glue.js, editor.js,
                              editor.js.gz, editor.js.br (D35), js/{core,board,item}.js (v1.1's
                              app.js split, served as one /static/app.js, §10.3),
                              v1.3: css/{items,workflows}.css, js/{ui,items,dag}.js
crates/noted-tui/             app.rs (State, Msg, update), term.rs, keymap.rs, theme.rs, worker.rs,
                              views/{tree,todos,item,editor,search,sync,help}.rs,
                              v1.3: views/items.rs (replaces tree, todos and search, D40),
                              widgets/{archive,markdown,progress,prompt}.rs,
                              v1.2: views/{board,workflows}.rs, widgets/{panel,command,editor,graph}.rs,
                              editor/{mod,buffer,motion,vim,history,highlight}.rs (D34),
                              M12: gitjob.rs (the git worker, D53)
crates/noted/                 the binary: main.rs, cli.rs (clap),
                              cmd/{init,items,todo,workflow,doctor,sync,archive,tui,serve,server_admin}.rs,
                              v1.2: cmd/{label,board}.rs, M12: cmd/repo.rs
tests/fixtures/               committed sample stores and their README (§11); v1.2: store-v12/
tools/web-editor/             v1.2 (D35): the sources of editor.js, not built by cargo (below)
THIRD_PARTY_NOTICES           v1.2: generated licences of the vendored bundle and of two-face's data
docs/                         DESIGN.md, PLAN.md, work/BOARD.md (state of the WPs)
julia/Noted.jl/               optional (WP-72)
```

**Changed (v1.2):** the stage handlers (`set_stage`, `edit_stages`, `set_state`, `advance`) move
from `pages/todos.rs` to `pages/stages.rs` unchanged, with their form types, `StageAnswer` and
`stage_controls`, so that the item page and the board are built by different work packages;
`version_fields`, which both modules use, moves to `pages/layout.rs`, and so does the body
codec of `pages/item.rs` (`lf`, `escape_nuls`, and `submitted_text` taken out of
`submitted_body`, §5.6), which the stage, note and preview forms share. The item page draws its stages by calling `stages::stage_controls`, so the
stages section and the rest of the item page are separate files. WP-101b moves them and
edits the route table. `pages/graph.rs`
draws the stage tracker (SVG), `pages/activity.rs` the timeline, `pages/labels.rs` the label
pages and the generated `/label-colors.css`, and `pages/preview.rs` answers `POST /preview`.

**Changed (v1.3):** `pages/item.rs` is split by a pure move: the edit form, the editor, the
create page and `save_edit` go to `pages/item_edit.rs` unchanged, so that the item page (its
side column) and the editor page (its three panes) are built by different work packages;
`tests/tree_items.rs` is split the same way. `pages/items.rs` answers `GET /items` and
`GET /items/{id}/peek` (D40) and takes over what `pages/{tree,todos,search}.rs` drew, which
stay as the handlers of the redirects. `pages/dag.rs` is the pure routing of the connectors
(`ui-rework-1.md` §4.2) shared by the item page's tracker and the workflow editor's graph.
`css/items.css` and `css/workflows.css` are the sheets of those two pages; `js/ui.js` is the
picker, pop-over and toast; `js/items.js` and `js/dag.js` are the scripts of Items and of the
workflow graph.

**The vendored editor (D35).** `tools/web-editor/` holds:

| File | What it is |
|---|---|
| `package.json` | the packages with exact versions (no `^` or `~`), `"private": true`; scripts `build` and `notices` |
| `package-lock.json` | committed; `npm ci` installs from it |
| `build.mjs` | esbuild: one IIFE, global `NotedEditor`, minified, targets `chrome110`, `firefox110`, `safari16`, `legalComments: "none"`, no source map; writes `crates/noted-server/assets/editor.js`, then `editor.js.gz` (Node `zlib`, gzip level 9) and `editor.js.br` (brotli quality 11), with fixed timestamps so the build is reproducible |
| `src/editor.js` | the entry: `NotedEditor.mount(textarea, options)` (§10.3), the editor's look and its highlight style; every colour is a `var(--…)` of `base.css` or of the `--tok-*` tokens of `syntax.css` |
| `src/langs.js` | the languages and their aliases, exactly the list of §5.7 in its order (`markdown` and `md` included, for a fenced block inside the text, and `java` and `lua`, Q11; the spike lacks them), as one line per row of the form `["NAME", ["ALIAS", …], LOADER],` so that a test without Node can read the names and aliases, and the function that turns a fence's info string into a language by the rule of `Lang::from_info` (`{python}`, `{.python}`, `.python`, `{julia, echo=false}`), which the Markdown extension calls for each fence; Java from `@codemirror/lang-java`, Lua from the `lua` mode of `@codemirror/legacy-modes`, and `cuda`, `cu`, `cuh` as aliases of `cpp` |
| `src/vim.js` | the vim extension and its commands `:w`, `:wq`, `:x`, `:q`, `:q!` (§10.3) |
| `notices.mjs` | writes `bundled.txt`, one `name@version` line per package that has a file among the inputs of esbuild's metafile (sorted; build tools such as `esbuild` and the `@esbuild/*` platform packages are in the lockfile but not in it), then `THIRD_PARTY_NOTICES` from the licence files of exactly those packages, then the two-face syntax and theme licences from `licenses/two-face/` |
| `bundled.txt` | committed; the list above |
| `licenses/two-face/` | the licence files of the syntax and theme data, copied from the `two-face` `.crate` file of the version in `Cargo.lock`, whose checksum `Cargo.lock` holds; `README` names the version and the paths in the crate |
| `refresh.sh` | `npm ci`, `node build.mjs`, `node notices.mjs`, then writes `bundle.sha256`; `refresh.sh --check` does the same into a temporary directory and fails if anything differs from what is committed |
| `bundle.sha256` | SHA-256 lines in `sha256sum` form for `editor.js`, `editor.js.gz`, `editor.js.br`, `package.json`, `package-lock.json`, `build.mjs`, `notices.mjs`, `bundled.txt`, each file of `src/` and of `licenses/two-face/` |

`cargo build` never runs Node, and neither does a test that runs by default (PLAN.md M9
"Dependencies and builds"). The sources start as those of the web spike (branch
`spike/m9-web`, `spikes/web-editor/`) without its experiments (`*-none.js`, `harness/`,
`experiments/`, `sizes.sh`), changed only as this section and §10.3 say; WP-101c needs Node and
npm to build them. The first bundle has the spike's packages (CodeMirror `@codemirror/view
6.44.3`, `@codemirror/state 6.7.6`, `@replit/codemirror-vim 6.4.0`, `@codemirror/lang-markdown
6.5.3`, `@codemirror/legacy-modes 6.5.5`, esbuild 0.28.2) and `@codemirror/lang-java` for
Java (Q11), at the exact version current when WP-101c builds it, with what it brings. The
spike's figures (36 bundled packages of 64 in its lockfile, 26 of them `@esbuild/*`, all MIT;
971,123 bytes minified, without Java) are a reference, not a requirement: WP-101c measures the
size, the bundled packages and the hashes of its own build, commits them and names them in its
report, and each licence is checked to be one that `THIRD_PARTY_NOTICES` can carry. A test in
`noted-server` (no Node) checks the hashes of `bundle.sha256` against the files, that every
version in `package.json` is exact, that every line of `bundled.txt` names a package of
`package-lock.json` at that version, that `THIRD_PARTY_NOTICES` names every package of
`bundled.txt` and the two-face data, that the rows of `src/langs.js` give exactly the names
and aliases of `noted_highlight::LANGUAGES` in its order, and that `editor.js` is at most a
ceiling written in the test: the size WP-101c measured plus 10 %, rounded up to a multiple of
10,000 bytes, with the measured size beside it in a comment. A later change of the bundle that
passes the ceiling raises it in the same commit, with the reason. That the
compressed files hold the same bytes as `editor.js` is shown by `refresh.sh --check`, which
compresses again; the Rust test needs no decompressor. CI has a second
workflow, `.github/workflows/web-editor.yml`, run only when `tools/web-editor/**`, the
`editor.js*` assets or `THIRD_PARTY_NOTICES` change: it installs the Node version named in
`package.json` (`engines`) and runs `refresh.sh --check`.

Dependency direction: `noted-core` ← `noted-sync`, `noted-archive` ← `noted-server`, `noted-tui` ←
`noted`. Nothing depends on a crate to its right. **Changed (M12, D52):** `noted-git` depends on
`noted-core` and is a dependency of `noted-tui` and `noted` only; **`noted-server`, `noted-sync`
and `noted-archive` do not list it**, so that neither a page nor a sync round can start `git`
(`noted-git/tests/boundary.rs` reads the manifests). **Changed (v1.2):** `noted-highlight` depends
on nothing of ours (it takes `&str` and returns token kinds); `noted-server` and `noted-tui`
depend on it. One exception, for tests only: `noted-sync`
has `noted-server` as a dev-dependency, because its tests sync against a real server (§11). Such
tests live under `crates/noted-sync/tests/`, never in a `#[cfg(test)]` module of the library.

Every crate has a `lib.rs` (or `main.rs`) that declares all modules of this layout and
re-exports the items of §5. These files were written by WP-00; a later work package adds no
module and so never needs to edit one that it does not own.
**Changed (v1.2): frozen declarations.** After the M9 skeleton (WP-101a … WP-101c in PLAN.md)
no work package adds or removes a dependency, a module declaration, a route, a public item of
§5 or a `data-` hook of §10.3, and none changes a public signature, `Cargo.toml` or
`Cargo.lock`. Filling in a body, a private helper, a test or the code of a function that a
`lib.rs`, `mod.rs` or `ops.rs` holds is ordinary work of the package that owns the file. The
one exception is the second package of the TUI editor view (WP-116b): it removes `ratatui-textarea`
from `noted-tui`, from `[workspace.dependencies]` and from `Cargo.lock`. A package that finds a
declaration wrong stops and reports it; the orchestrator changes the contract and the
skeleton. Two packages were started ahead of the skeleton from the contract as it stood at
`c98f404` and are merged before WP-101a, which keeps what they wrote and declares the rest
around it: the highlighting package wrote the crate `noted-highlight` in full, with `syntect`
and `two-face` in `[workspace.dependencies]`, the eight overrides below, their lockfile entries
and `tests/profile.rs`; the editor's buffer package wrote `editor/{buffer,history}.rs`, an
`editor/mod.rs` that declares only those two, the line `pub mod editor;` of the TUI's `lib.rs`
and `EDITOR_HISTORY_STEPS` and `EDITOR_HISTORY_BYTES` in `limits`.
WP-108b also started early: the skeleton base includes its motions at `9fabbb3`.
Integrate the reviewed motions (including `f488fb2`) before merging the skeleton;
keep the real module and its tests. §5.6 gives the reviewed declarations.
**Changed (v1.3): what M10 unfreezes, and only this.** For the work packages of M10 the
list below may change, and WP-131 and WP-132 make the changes in code as declarations that
the rest of M10 then takes as frozen, as WP-101a to WP-101c did: (1) the routes `GET /items`,
`GET /items/{id}/peek` and `POST /workflows/{slug}/preview`, and the answers of `/tree`,
`/tree/{id}`, `/todos` and `/search`, which become redirects (§10.2), and the actions and
fields that §10.2 adds to `POST /board/columns`, `POST /items/{id}/labels` and
`POST /workflows/{slug}`; (2) one public query of
`noted-core`: `ItemFilter`, `ItemRow`, `ItemRows`, `ItemState`, `DueFilter`, `ItemSort`,
`Preset`, `Index::items` and the constant `limits::MAX_ITEM_ROWS` (§5.4); (3) the modules `pages/{item_edit,items,dag}.rs`,
`index/items.rs` and `views/items.rs` (WP-136 may fold `views/{tree,todos,search}.rs` into it
and remove their declarations), the files `css/{items,workflows}.css` and `js/{ui,items,dag}.js`
and their lines in `ASSETS` and in the two `concat!` of `assets.rs`;
(4) `pages::layout::Tab`, which becomes `Board, Items, Workflows, Labels, Sync, Add`, and the
new helpers of `pages/layout.rs` (§5.6 "v1.3"); (5) `ViewId` of the TUI, whose `Items` replaces
`Tree`, `Todos` and `Search` (`ViewId::ALL` has seven entries), a `SizeClass` in the frame and
`OpRequest::RenameLabel` (§5.6 "v1.3"); (6) the `data-` hooks that D41 lists as new, changed or gone; (7) who owns
which shared file at which time (PLAN.md M10). A body gets its inputs through its signature as
before. Every other dependency, module declaration, route, public item of §5, signature,
`Cargo.toml` and `Cargo.lock` stays frozen, and so do `js/core.js`, `window.noted` and
§4.7. A package that finds a declaration wrong stops and reports it.
**Changed (v1.1):** WP-80 adds `pages/board.rs` and the `assets/css/` files, WP-85 adds
`views/editor.rs` and `widgets/markdown.rs`, each as a declared stub for the work package that
fills it in. **Changed (v1.2):** the skeleton adds every file marked v1.2 above as a declared
stub, with the items of §5 marked v1.2: WP-101a the crates, modules and signatures, WP-101b the
routes, commands and TUI plumbing, WP-101c the scripts, stylesheets, the bundle and its tools
(real files) and the fixture.
**Changed (v1.3): what D43 to D45 lift, and only this.** The owner asked for resources in both
front ends and for files as resources (`docs/work/ui-feedback-1.md`, 2026-12-18). For
this one feature, and as far as the need is shown, four rules of M10 do not hold: *no new
op* (`edit_resource`, `attach_file`, `seal_file`, `import_file` and the pure `clean_file_name`
and `media_type_for` of §5.4 "Resources (v1.3)"), *file formats untouched* (the key `file` of
§4.2, with its rule in §4.7) and *no dependency change* (the feature `multipart` of `axum`, which
adds `multer` and the crates of its tree that `Cargo.lock` lacks (today `spin`), nothing else) and *§4.7 is not edited* (the bullets "File resources"
in §4.7 are written by WP-144 and no other line of it changes). They are lifted for these packages and these items
only: (1) `Resource::file`, `Item::needs_schema_2` and the byte classifier of
`store::required_schema`, the merge of `file` (`merge/item.rs`) and the blobs that a push
collects (`noted-sync`, §5.5); (2) the module `ops/files.rs`, which `ops.rs` declares and
re-exports, and the three constants of `limits.rs` that its names and types need
(`MAX_FILE_NAME_BYTES`, `MAX_FILE_EXT_BYTES`, `FILE_HEAD_BYTES`, §5.1); (3) the routes `POST /items/{id}/resources/{rid}`, `POST /items/{id}/resources/{rid}/delete`
and `POST /items/{id}/files`, the module `pages/files.rs` and `auth::CsrfMultipart` (§5.6);
(4) the `data-` hooks `data-file` and `data-upload` (§10.2 "Resources"); (5) the TUI's
`OpRequest::{EditResource, AttachFile}`, `Job::{AttachFile, OpenFile}`, `Effect::OpenFile` and
the keys of §9 "Resources";
(6) the CLI's `noted attach` and `noted unlink`; (7) the line `axum = { …, features = ["macros",
"multipart"] }` of `[workspace.dependencies]`, which adds `multer` and the crates of its tree that `Cargo.lock` lacks (today `spin`) to `Cargo.lock`
(an agent has no network: the orchestrator runs `cargo fetch` for it, PLAN.md WP-147). Everything else of "What stays" holds: one
mutation path, a version on every write, 409 and 422 draw the form again with the typed text,
every action works without a script, the CSP, every bound from `limits`, scripts find markup by
`data-` hooks only. A dependency other than `multer` is not lifted (Q27 asks the owner about
`multer`).
**Changed (M11): what M11 unfreezes and lifts, and only this.** The owner's second round
(`docs/work/ui-feedback-2.md`, 2026-12-24; the design is `docs/work/ui-rework-2.md`) asks for a
tree to choose a parent in (D46) and a todo's own stages edited as a graph (D47); it also
planned git repositories as resources (D48, D49), which **M12 replaces** (see "Changed (M12)"
below; nothing of the M11 repository plan was built). **Unfrozen**, for the packages of PLAN.md
M11 and only as listed: (1) the routes `GET /items/{id}/move`, `GET /items/{id}/workflow`,
`POST /items/{id}/workflow` and `POST /items/{id}/workflow/preview`; the field `then` (value
`stages`) of `POST /items`; the fields `was` and `drop` of the stage page (§5.6); (2) the modules
`pages/{parent_tree,stage_edit}.rs`, `css/parents.css`, `js/parents.js` with their lines in
`ASSETS` and in the two `concat!` of `assets.rs`; (3) the `data-` hooks of §10.3 "Hooks of M11"
(new: `data-tree`, `data-tree-item`, `data-tree-search`, `data-tree-count`, `data-tree-chosen`,
`data-effects`, `data-origin`; gone: the value `parent` of `data-pick`); (4) the keys of §9
"Stages", and the one entry "None, my own stages" of the two workflow choosers of the TUI (Q42);
(5) the CLI's `noted todo stage` and the flag `--own-stages` of `noted add`; the value `-` of the
field `workflow` of `POST /items` (Q42); (6) who owns which shared file at which time (PLAN.md
M11). **Lifted, item by item** (the pattern of D43 to D45; the rules "no op is added" and
"formats are untouched" of M10 do not hold for exactly this, and a package that needs more stops
and reports it): `ops::replace_stages` and `StageDraft`, and `NewItem::own_stages` with the lines
of `create_item` that read it (§5.4, Q42; WP-153). **Not lifted:** no dependency is added, no
fixture changes, no Node runs in a Cargo build, the CodeMirror bundle is not rebuilt,
`js/core.js` and `window.noted` are not touched, "Vim and input" of §10.3 is not edited, and no
other declaration, route, hook, `Cargo.toml` or `Cargo.lock` changes. WP-151 (big and raw links)
is dispatched before this design is merged and writes its own sentences, and WP-152 (the stage
graph in the TUI's preview) is merged (`8b0cf49`) and wrote the sentence of §9 "Items"; M11
relies only on what PLAN.md M11 says it needs of them.
**Changed (M12): what M12 unfreezes and lifts, and only this.** The owner answered Q30 and Q31
(`docs/work/ui-feedback-2.md`): a repository is a git address that `noted` **clones on request on
this device**, keeping the reference and the commit it cloned, and a new schema is fine when a
present store is raised in place. The design is `docs/work/repositories.md`; the contract is D48
to D53 and the parts of §4, §5, §6, §9, §10, §11 and §12 marked "M12" or "**Changed (M12)**".
**Unfrozen**, for the packages of PLAN.md M12 and only as listed: (1) the crate **`noted-git`**
(a new member of the workspace, `crates/noted-git/`; the only code that starts `git`), with one
dependency line each in `crates/noted/Cargo.toml` and `crates/noted-tui/Cargo.toml` and its
package line in `Cargo.lock`; **no external crate is added** (`rustix` and `thiserror` are in
`[workspace.dependencies]`); (2) `noted-core/src/repository.rs` with its `pub mod` line, and
the twelve constants of `limits` of §5.1 (the twelfth, `CLONE_MAX_SIZE_CEILING`, was lifted for the second fix of WP-174a); (3) the public items of §5.2 and §5.4 "Repositories (M12)":
`Resource::{git, git_ref, git_pin, kind, repository}`, `ResourceKind`, `Item::needs_schema_3`, the
three ops with `NewRepository`, `RepositoryPatch` and `PinChange`, and `config::SCHEMA = 3` with
the schema levels of `store::required_schema` and `Store::inconsistent_levels` (`inconsistent_docs`
with the level of each doc); (4) the routes `POST /items/{id}/repositories` and
`POST /items/{id}/repositories/{rid}`, the module `pages/repositories.rs`, the hooks `data-repo`,
`data-clone`, `data-copy` and `data-pin` (§10.3 "Hooks of M12") and the lines of `css/item.css`
and `js/ui.js` that the browser package owns; (5) the TUI's `OpRequest::{AddRepository,
EditRepository}`, `Effect::{Git, CancelGit}`, `Msg::{GitProgress, GitDone}`, the module
`gitjob.rs` and the keys of §9 "Resources (M12)"; (6) the CLI's `noted repo`; (7) who owns which
shared file at which time (PLAN.md M12). **Lifted, item by item:** (a) the keys `git`, `git_ref`
and `git_pin` of `[[resources]]` (§4.2, a stored format); (b) the classifier of
`store::required_schema`, `ops::schema`, `config.rs`'s `SCHEMA` and the engine sites of
`noted-sync` that name "schema 2" (D50, §4.7); (c) **§4.7**, which M11 closed: WP-170 replaces its
bullet "Git resources (M11, D48)" by "Schema 3 and repositories (M12, D50)", and no package edits
it again; (d) the new crate and its package line in `Cargo.lock` (no external crate); (e) the TUI
keys and the CLI commands of (5) and (6); (f) **`noted-core/src/store/watch.rs`**, closed since M9:
the paths that the store's watcher watches, and only those (WP-174a; D51, Q51): the store root
without recursion, and `items/`, `workflows/` and `blobs/` with it, each when it is a directory,
and nothing under `.noted/`; no public item, `Store::subscribe` and the rule for which events start
a scan are unchanged. **Not lifted:** no external dependency, no fixture (a
test makes a repository with `ops::add_repository` on a copy of `store-v12` or `store-basic`),
no Node in a Cargo build, the CodeMirror bundle is not rebuilt, `js/core.js` and `window.noted`
are not touched, "Vim and input" of §10.3 is not edited, and no other declaration, route, hook,
`Cargo.toml` or `Cargo.lock` line changes. **`noted-server` and `noted-sync` do not depend on
`noted-git`**, so that `noted serve` and sync cannot run `git` (D52; a test reads the manifests).
**Compatibility adapters (v1.2).** A `todo!()` body is safe only where no v1.1 path reaches it.
Where a rename or a changed signature of §5 puts a new item on a v1.1 path, the skeleton gives
it a working body that does what v1.1 did, so every v1.1 test passes; the package that
implements the item replaces that body. These are: `render::page_budget` and
`Shared::{budget, step_budget}` (as §5.6 states them, final; `noted_highlight::Budget` is the
highlighting package's, real before the skeleton); `layout::labels` (the v1.1 markup of
`tags`, `defs` unused); `Theme::todo` and `Prompt::commands` (the v1.1 bodies under the new
names; `work_state` is a pure rename of `board_state` and final, with no adapter line); `widgets::markdown::render` and
`render_markdown` (the budget passed and unused); `stages::stage_controls` (`open` and `ctx`
unused);
`Effect::LoadWorkflow` (through the v1.1 `ops::load_workflow`, real from the start);
`api::require_schema` (wired by WP-101b, it passes every request on); in the TUI, whose
`update` calls `handle` of every view on every message and whose tests visit every view of
`ViewId::ALL`, the views Board and Workflows (`handle` acts on nothing and no message reaches a
`todo!()` through it, `draw` writes the view's name in the v1.1 frame without
`widgets::panel::Panel`, whose new `draw` is a stub until the frame package, `offers` is
false), `offers` of the seven v1.1 views
(true for every action the view binds, which is what the v1.1 palette listed) and
`app::available` (the list of v1.1's `keymap::available`, which stays); a new
field of a v1.1 struct gets its default wherever v1.1 code builds or reads that struct
(`StoreConfig`, `Info::max_schema`, `TodoSummary`, `Layout::editor` false), and `config::SCHEMA`
stays 1 until the formats package raises it. Every v1.1 test keeps its name and what it
checks through the skeleton, modulo the renames and moves named here and in §11; a test the
skeleton adds for an adapter is counted apart from them.

`[todo] rank` already survives a structural merge as schema-1 extension data. WP-102a keeps
the stored-byte regression green when it moves rank to the typed field; WP-106a keeps the
same optional scalar merge (`todo.rank`) and equality check there.

### Dependencies

Versions are the newest stable releases on crates.io on 2026-12-14 that build with Rust 1.88.
The three TUI helper crates were checked to build on `ratatui-core 0.1`, the core of
`ratatui 0.30`. **Changed (v1.1, D25):** `ratatui-textarea 0.9.5` was added on 2026-12-15. It
declares Rust 1.86, builds on `ratatui-core 0.1` and `ratatui-crossterm 0.1`, and adds no
package to `Cargo.lock` besides itself. **Changed (v1.2, WP-116b):** `ratatui-textarea` is removed again
(D34): the editor is our own widget, and it is the only package that leaves `Cargo.lock`.

| Purpose | Crates |
|---|---|
| formats | `serde 1`, `toml 1.2`, `serde_json 1`, `pulldown-cmark 0.13` (feature `html` only), `base64 0.23` (`data:` URIs of the archiver, tokens) |
| ids, time, hashing | `ulid 3`, `jiff 1.1` (feature `serde`), `sha2 0.11`, `rand 0.10` |
| files | `tempfile 3` (atomic replace), `fs4 1.1` (advisory lock), `notify 8` + `notify-debouncer-mini 0.7` (the releases 9 and 0.8 need Rust 1.91), `directories 6` |
| native OS operations | `rustix 1.1` (exact file names for store lookups; `process` for archive helper groups on macOS and Linux; **M12:** `process` for the process group of a `git` child in `noted-git`, and `fs` for the lock and the free-space check of a clone) |
| Unix signals | `signal-hook 0.3` (already used by crossterm; safely flag process-directed SIGINT so the TUI can restore the terminal outside the handler) |
| merge, search | `diffy 0.5` (three-way text merge), `nucleo-matcher 0.3` (fuzzy match) |
| TUI | `ratatui 0.30`, `crossterm 0.29` (feature `osc52`), `tui-markdown 0.3` (no default features: its code highlighting needs the C library `onig`), `tui-input 0.15`, `unicode-width 0.2` (column widths) |
| server | `axum 0.8` (features `macros`; v1.3: `multipart`, which adds `multer 3`: D45), `tokio 1`, `tokio-stream 0.1` and `futures-util 0.3` (SSE streams), `tokio-util 0.7` (streaming blob bodies), `tower 0.5` (`ServiceExt::oneshot` in tests), `tower-http 0.7`, `maud 0.28` (feature `axum`), `ammonia 4`, `argon2 0.6`, `subtle 2`, `serde_html_form 0.4` (forms with repeated fields, as the workflow editor's) |
| client, archiver | `ureq 3` (features `rustls-no-provider`, `platform-verifier`, `gzip`; no charset conversion of archive or sync payloads), `encoding_rs 0.8` (decode HTML and stylesheets for rewriting), `rustls 0.23` (features `ring`, `std`, `tls12`, `logging`), `url 2`, `dom_query 0.30` (the DOM of the archiver; also parses HTML in server tests), `cssparser 0.38` (tokenize stylesheet references and decode CSS escapes), `regex 1` (MIME parameters; tests) |
| CLI, errors, logs | `clap 4.6` (features `derive`, `env`), `anyhow 1`, `thiserror 2`, `tracing 0.1`, `tracing-subscriber 0.3`, `open 5`, `rpassword 7` (reads a password or token without echo), `whoami 2` (OS user and host name for the actor) |
| tests | `proptest 1`, `insta 1`, `assert_cmd 2`, `predicates 3` |
| highlighting (v1.2, D32) | `syntect 5.3.0` (no default features; feature `default-fancy`: the parser, the syntax-set dump loader and pure Rust `fancy-regex`, without the C library `onig`), `two-face 0.5.3` (no default features; feature `syntect-fancy`: bat's syntax set, which has TOML and Julia, built for `fancy-regex`). Used only by `noted-highlight`. They add eleven packages to `Cargo.lock` (syntect, two-face, fancy-regex, bit-set, bit-vec, bincode, plist, quick-xml, time-macros, yaml-rust, linked-hash-map) and about 1 MB of syntax data to the binary; nothing in the lockfile is upgraded. |

* No OpenSSL and no C library besides what `ring` compiles. `ureq` is built without its default
  TLS provider, which would bring in `aws-lc-rs` (C, needs `cmake`); every `ureq::Agent` is
  given `rustls::crypto::ring::default_provider()` in its `TlsConfig`.
* `Cargo.lock` is committed and is not meant to change: each crate's `Cargo.toml` already lists
  every dependency that its work packages use. Cargo would warn about the ones not used yet, so
  the root manifest has `[workspace.lints.cargo] unused_dependencies = "allow"` and every crate
  `[lints] workspace = true`. Do not remove a dependency to silence a warning.
  **Changed (v1.1):** WP-85 adds `ratatui-textarea` to the workspace and to `noted-tui`; that
  is the only change to `Cargo.lock` in M8.
  **Changed (v1.2):** WP-103, ahead of the skeleton, adds `syntect` and `two-face` and the
  crate `noted-highlight`; WP-101a makes it a dependency of `noted-server` and `noted-tui`
  (unless WP-103 did) and adds no package. `ratatui-textarea` stayed until the TUI editor view was replaced; the second package of that
  view (WP-116b, PLAN.md M9) removed it from `noted-tui`, from `[workspace.dependencies]` and from
  `Cargo.lock` (the package and its one edge from `noted-tui`), the one lockfile change after WP-101a.
* **Changed (v1.2):** the dev profile (and so `cargo test`) builds the highlighting crates
  optimized, because unoptimized highlighting is unusable (2,000 lines: 9.6 s instead of
  0.86 s). The root `Cargo.toml` has, for each of `syntect`, `two-face`, `fancy-regex`,
  `regex-automata`, `regex-syntax`, `aho-corasick`, `bit-set` and `bit-vec`:

  ```toml
  [profile.dev.package.syntect]
  opt-level = 3
  ```
* **Changed (v1.2):** the browser bundle is not a Rust dependency. It is vendored as described
  above, its licences are in `THIRD_PARTY_NOTICES`, and the README says how to refresh it.
  Compression of the editor assets is done once by `refresh.sh`, so the server needs no
  compression crate.
* **Changed (M12, D52):** no external crate is added. `noted-git` is a new package of `Cargo.lock`
  (one line, no download) and a dependency of `noted` and `noted-tui`; its dependencies
  (`noted-core`, `rustix`, `thiserror`) are already in the workspace. **`git` itself is not a
  dependency of the build**: it is the program on the user's `PATH` that `noted repo clone` and
  `noted repo update` start, git 2.30 or newer (the README says so; no test of the default gates
  needs the network, and the tests that start a real `git` need only a local one: §11). A device
  without `git` gets the sentence `git was not found on PATH` from those two commands and loses
  nothing else.
* A new dependency needs a line in this table.

---------------------------------------------------------------------------------------------------

## 4. Store format (schema 3)

**Changed (v1.2):** this section describes schema 2 (D37). What schema 2 adds is marked v1.2: a
stage's `needs` and the todo's `rank` (§4.2), notes of several lines, workflow stage ids and
`needs` (§4.4), the `[board]` and `[labels.NAME]` tables of `noted.toml` (§4.5) and the
`labels` event (§4.6). §4.7 says which of them need `schema = 2` (rank, labels on items and
`labels` events do not) and how the two schemas meet. The layout of §4.1 does not change.
**Changed (M12):** this section describes schema 3 (D50), which adds exactly one thing: a
resource that is a **repository** (§4.2, the keys `git`, `git_ref` and `git_pin`). A store is
schema 3 exactly when such a resource was written into it; every other schema 2 rule stands, and
a store without one stays at its schema. §4.7 has the levels, the upgrade and what an older
build does. The directory `.noted/repos/` of §4.1 is device state and is not part of the format.
The word *clone* in this document means a **git clone of a repository resource** (§5.8) except in
§7 and in "Keep `.noted/` with an interrupted clone" (the first sync of a new device).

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
    .noted/                         device state; never synced
        draft-*/                    private working or rejected editor file (§6)
        local.toml                  device name, remote URL, sync and UI preferences   TOML
        credentials.toml            API token for the remote, mode 0600                TOML
        server.toml                 server-only config: users, tokens (§10.1)          TOML
        sessions.json               web sessions, hashes only (§10.1)                  JSON
        changes.jsonl               journal (D10)                                      JSON lines
        index.json                  cache of file sizes, mtimes and hashes; rebuildable
        lock                        advisory lock file
        sync/state.json             last sequence number, base hash per doc            JSON
        sync/base/<path>            base copies for three-way merge
        sync/inflight.json          current sync step; inflight.bytes holds its remote version when present
        sync/inflight.install       staged pull result or the original file from a delete (§7.2)
        sync/inflight.applied       receipt for the installed write (§7.2)
        sync/unacknowledged.json    unresolved conditional writes by path (§7.2)
        conflicts/<ULID>/           parked local versions (§7.4)
        conflicts/unacknowledged/   exact recovery copies for ambiguous writes (§7.2)
        conflicts/deleted-files/    original files retained after pulled deletions (§7.2)
        conflicts/deleted-events/   event histories retained for a potential restoration (§7.2)
        repos/<ULID>-<rid>/         M12 (D51): a git clone of a repository resource, this device
                                    only, made by `noted repo clone`, never synced, never read by
                                    anything but `noted-git` (§5.8)
        repos/.new-<ULID>-<rid>/    a clone being made; removed on failure, a cancel or a timeout
        repos/.lock-<ULID>-<rid>    advisory lock of one clone
```

**Changed:** SYNC-1, SYNC-2. Keep `.noted/` with an interrupted clone: staged files, retained
drafts and recovery copies can hold versions that are no longer in the public documents.

* `<slug>` matches `^[a-z0-9]+(?:-[a-z0-9]+)*$`. `<ULID>` is 26 characters of Crockford base32,
  upper case. `<aa>` is the first two hex digits of `<sha256>` (lower case).
* Only the paths marked *synced* are docs. `DocPath::parse` accepts exactly these shapes and
  nothing else (no `..`, no backslash, no other directories).
* Text docs are UTF-8 with LF line endings. Readers accept CRLF and a BOM.
* Every write is atomic: write a temporary file in the same directory, flush, rename.

### 4.2 Item file

~~~markdown
+++
id = "01JF3Z8K4T9XQ2M7N5P6R8S0VW"
kind = "todo"
title = "Onboard new user: A. Lovelace"
parent = "01JF3Z7A0000000000000000AB"
position = "U"
tags = ["hpc", "onboarding"]
created = "2026-12-14T09:30:00Z"
updated = "2026-12-14T10:02:11Z"

[todo]
workflow = "new-user-account"
state = "open"
due = "2026-12-20"

[[todo.stages]]
id = "k3f9qz"
name = "Request Okta PAM OPA"
status = "done"
updated = "2026-12-14T09:45:00Z"

[[todo.stages]]
id = "p7m2xa"
name = "Provision Slurm account"
status = "in_progress"
note = "waiting for the project code"

[[resources]]
id = "r8c1dn"
url = "https://slurm.schedmd.com/sacctmgr.html"
title = "sacctmgr manual"
archive = "sha256:9f2c…"
archived_at = "2026-12-14T09:50:00Z"
+++

Account request from the [onboarding notes](noted:01JF3Z7A0000000000000000AB).
~~~

(The `archive` value is shortened here; a real one has 64 hex digits.) This example is a
schema 1 file, and v1.2 writes it byte for byte as it stands
(`crates/noted-core/tests/item_format.rs` reads it from here, unchanged).

**Changed (v1.2):** the same item with the schema 2 keys:

~~~markdown
+++
id = "01JF3Z8K4T9XQ2M7N5P6R8S0VW"
kind = "todo"
title = "Onboard new user: A. Lovelace"
parent = "01JF3Z7A0000000000000000AB"
position = "U"
tags = ["doing", "hpc", "onboarding"]
created = "2026-12-14T09:30:00Z"
updated = "2026-12-14T10:02:11Z"

[todo]
workflow = "new-user-account"
state = "open"
due = "2026-12-20"
rank = "k"

[[todo.stages]]
id = "k3f9qz"
name = "Request Okta PAM OPA"
status = "done"
note = """
Ask in the *okta-requests* channel.

```sh
okta-pam request --role opa
```"""
updated = "2026-12-14T09:45:00Z"

[[todo.stages]]
id = "p7m2xa"
name = "Provision Slurm account"
status = "in_progress"
needs = ["k3f9qz"]
note = "waiting for the project code"

[[todo.stages]]
id = "w4n8ce"
name = "Send welcome mail"
status = "not_started"
needs = ["k3f9qz", "p7m2xa"]

[[resources]]
id = "r8c1dn"
url = "https://slurm.schedmd.com/sacctmgr.html"
title = "sacctmgr manual"
archive = "sha256:9f2c…"
archived_at = "2026-12-14T09:50:00Z"
+++

Account request from the [onboarding notes](noted:01JF3Z7A0000000000000000AB).
~~~

The label `doing` is the todo's board column (D28), `rank` its place in that column (D31),
`needs` the stages a stage waits for (D29), and the first stage has a `note` of several lines
(D30). The third stage is *waiting* (§4.3) until the second one is finished. A test of the
formats package (§11) reads this second block, after the line that ends "schema 2 keys:",
and checks that it parses, validates and is canonical.

**Canonical form.** `Item::to_bytes` writes exactly one form, and a file in that form is not
changed by `Item::parse` followed by `Item::to_bytes`. The items of `tests/fixtures/` are in this
form and define it byte for byte. The writer follows `toml 1.2` value formatting, with the
schema order and framing rules below:

1. The file is a line `+++`, the front matter, a line `+++` and, when the body is not empty,
   one empty line and the body. The fence lines and the front matter end with LF. `parse`
   drops a BOM, accepts CRLF on the fence lines and in the front matter, and does not count the
   one empty line after the closing `+++` as body. Only a line that is exactly `+++` closes
   the front matter, and only the first such line does: a `+++` line inside the body is body
   text.
2. The UTF-8 body is kept byte for byte, including CRLF, NUL and a missing final newline. An item with an empty
   body ends with the closing `+++` line. (Every body in the fixtures ends with a newline.)
   **Changed:** A metadata-only native dashboard save retains the original bytes despite browser
   newline normalization. For bodies containing NUL, the editor shows `\0` for NUL and `\\` for
   a literal backslash; a replacement character is ordinary editable text (DATA-2, CONF-1).
   **Changed (v1.2), stated plainly:** a body that is changed in a browser, in the plain text
   area or in the editor of D35, is stored with LF line endings only: the server turns every CR
   LF and every lone CR of the submitted text into LF. This is the v1.1 behaviour and stays. A
   save that does not change the body (title, labels, stages) keeps its bytes, CR LF and NUL
   included. The TUI editor and `$EDITOR` keep CR LF (§9). The README says this (PLAN.md, M9).
3. Every key is written as `key = value`, with one space on each side of `=` and no alignment.
   There are no comments (D4). Inline tables are used only inside arrays where a table header
   cannot represent them (a mixed array or a table inside a nested array).
4. Order: the top-level keys `id`, `kind`, `title`, `parent`, `position`, `tags`, `created`,
   `updated`, then the unknown top-level keys whose values are not tables, in alphabetical
   order; then `[todo]` with `workflow`, `state`, `due`, `rank` and its unknown keys
   (alphabetical); then one `[[todo.stages]]` table per stage with `id`, `name`, `status`,
   `needs`, `note`, `updated` and its unknown keys; then the unknown sub-tables of `todo`; then
   one `[[resources]]` table
   per resource with `id`, `url`, `file` (v1.3), `title`, `note`, `archive`, `archived_at` and its unknown
   keys; then the unknown top-level tables and arrays of tables, in alphabetical order.
5. One empty line stands before every table header (`[todo]`, `[[todo.stages]]`,
   `[[resources]]`, an unknown table) and nowhere else in the front matter outside string
   values (a note of several lines may hold empty lines).
6. An optional key without a value is left out; so are an empty `tags` array, an empty
   `needs` array and an empty `resources` list. `needs` is written sorted bytewise and without
   duplicates, like `tags`; so a file whose `needs` are `["b", "b", "a"]` is read as it stands
   (§4.3 ignores the repeat) and written as `["a", "b"]`.
7. A string is a basic string (`"…"`, with `\t` and `\uXXXX` escapes for control characters)
   unless it contains `"` or `\`. A string with `"` or `\` and without `'` is a literal string
   (`'…'`), which needs no escapes. The rare other cases (`"` or `\` together with `'`, a
   newline in an unknown key) get the triple-quoted form that `toml::to_string` chooses; the
   serializer decides this except that a multiline value containing a `+++` line uses an
   escaped basic string to avoid writing a closing fence. Non-bare keys use escaped basic
   strings. The fixtures contain the first two value forms.
   **Changed (v1.2):** a stage or resource `note` may have several lines (D30), so the
   multi-line form is now common. The form of a value with a line break is the one the pinned
   `toml 1.2` writer chooses, and that choice is authoritative: this section describes it and
   does not override it. For the notes people write it is a multi-line basic string (`"""`, a
   line break, the lines as they are, `"""` directly after the last character, as in the
   example), a multi-line literal string (`'''`) for a note that holds `\` and no `'''`, and
   escapes where the writer needs them (control characters other than LF and tab, `"""` or
   `'''` inside the note). The one exception is the `+++` rule, unchanged: a value with a line
   that is exactly `+++` (also with a CR before the LF) is written as one escaped basic string
   with `\n`, so the file never holds a closing fence inside the front matter (the reader takes
   the first exact `+++` line and does not look at TOML quoting). The fixture `store-v12` holds
   a note of each of the first two kinds and one with a `+++` line, and so pins their bytes.
   `ops` store a note without its final line breaks, and leave out a note that is empty or only
   white space, so a one-line note stays `note = "…"`.
8. Arrays are written on one line as `["a", "b"]`. Timestamps are strings in the form
   `2026-12-14T09:30:00Z` (UTC, whole seconds, `Z`); dates are strings `2026-12-20`. An
   unknown key keeps its TOML type (an unknown date-time stays a date-time); an unknown inline
   table is rewritten as a `[table]`.

A file that is not in canonical form is still read (D21); it becomes canonical the next time an
op saves the item. `parse` checks the whole file against `MAX_DOC_BYTES` before decoding it
(`FormatError::Field` with key `document` if too large). It preserves stored state, tag order
and fractional seconds so `validate` can diagnose them. Dates may be native TOML dates;
timestamps need a numeric offset or `Z` and are converted to UTC. `normalize` sorts and
deduplicates tags, derives state and drops fractional seconds; `to_bytes` writes sorted unique
tags and whole seconds but serializes the stored state, including a stale state. Thus the
model round-trip applies to representable, document-sized items with canonical tags, sorted
`needs` without repeats and whole-second times; a TOML NaN round-trips in bytes but does not
compare equal to itself. For any readable file whose written form fits the doc limit
(`to_bytes` of the parsed item at most `MAX_DOC_BYTES`), that form is a fixed point: parsing and
writing it again gives the same bytes (tested separately from model equality). The written form
can be longer than the file (unknown arrays are written with `, `, for example), so a readable
file near the limit may have none that fits; an op that would save such an item is refused by
the store with `TooLarge`, and the file keeps its bytes.

Missing or wrongly typed required fields give format errors. A kind/table mismatch, absent
or empty stages, and repeated short ids (including across stages and resources) are readable
and reported by `validate`. The store checks the filename; the index checks parentage.
**Changed (v1.2):** `needs` that is not an array of strings, and `rank` that is not a valid
`PosKey`, are format errors like a bad `position`. A note of several lines is no longer a
problem. A `needs` entry that names no stage of the todo or the stage itself, a repeated
entry, more than 32 entries, a cycle and a started stage that waits are *diagnostics* (§4.3,
D21): `validate` does not report them, so no writer and no receiver refuses an item for them;
`graph::diagnose` and `noted doctor` report them. A todo with two column labels is a
diagnostic too, but it needs the board's columns from `noted.toml`, so the index
(`Index::board`) and `noted doctor` find it with the config, not `graph::diagnose`, which sees
one todo. What `validate` reports is what v1.1 reported, less the one-line note, and writers
keep refusing it.

Three classes of trouble, and who handles each (v1.2):

| Class | What | Handled by |
|---|---|---|
| Unreadable or invalid | bytes that do not parse for their kind, over `MAX_DOC_BYTES`, an id that does not match the path, a problem of `Item::validate`, a workflow or config that its strict parser refuses | refused everywhere a doc is written or received: ops, `Store::write`, `apply_batch`, `install_pull`, the server's PUT, the client's push (as in v1.1); read tolerantly where §4.2 says so |
| Diagnostic | dangling, self or repeated need, more than 32 needs, a cycle, a started stage that waits, a todo with two column labels, a stored repository part that fails its check (address, reference or pin: §4.2 "Repository resources", rule 3) | never a reason to refuse a write, a transfer or a merge result; read, shown and listed by `noted doctor`; each one is repaired by an ordinary op that removes it |
| Forbidden transition | an op that would start a waiting stage, add an unknown or self need, grow a stage's needs past 32 or close a cycle | refused by the op that makes the change, by comparing the todo's stages before and after (§4.3 "The lock"); never checked on stored data |
| Schema order | a doc that needs schema 2 under a schema 1 `noted.toml`; a `noted.toml` that lowers the schema | refused where a doc is installed (§4.7); a file already on disk (a hand edit) is read as it is, listed by doctor and fixed by `doctor --fix`; sync does not push it until then |

| Key | Type | Rules |
|---|---|---|
| `id` | string | Required. Must equal the file name. Never changes. |
| `kind` | `"note"` \| `"todo"` | Required. `todo` requires the `[todo]` table; `note` must not have it. |
| `title` | string | Required, one line, 1–200 characters. |
| `parent` | string | Optional item id. Absent = root item. |
| `position` | string | Required. `PosKey` (§5.1). |
| `tags` | array of strings | Optional. Each `^[a-z0-9][a-z0-9_-]{0,31}$`. Written sorted and without duplicates. **v1.2:** these are the item's labels (D27); a label need not be defined in `noted.toml`. |
| `created`, `updated` | string | Required. RFC 3339, UTC, whole seconds. Readers also accept TOML date-times. |
| `todo.workflow` | string | Optional slug of the template the stages were copied from. Informational. |
| `todo.state` | `"open"` \| `"done"` \| `"cancelled"` | Only `cancelled` is authoritative. Otherwise it is derived from the stages and rewritten on every save, so that `grep 'state *= "open"'` works. |
| `todo.due` | string | Optional date `YYYY-MM-DD`. |
| `todo.rank` | string | **v1.2.** Optional `PosKey`: the card's place in its board column (D31). Absent = after the ranked cards. |
| `todo.stages[]` | tables | At least one (D6). `id`: 6 characters `[a-z0-9]`, unique in the item, random. `name`: 1–200 characters. `status`: D7. Optional `note` (one line) and `updated`. **Changed (v1.2):** `note` is Markdown and may have several lines (D30). Optional `needs`: array of stage ids of the same todo, written sorted and without duplicates; ops keep it to at most `MAX_STAGE_NEEDS` (32) known ids; see §4.3. |
| `resources[]` | tables | `id` as for stages. A link has `url`: absolute `http` or `https` URL; **v1.3:** a file has `file` instead (`sha256:<64 hex>`, below); **M12:** a repository has `git` instead (the address of a git repository, stored as typed, not percent-encoded) with the optional `git_ref` and `git_pin` (below); exactly one of `url`, `file` and `git`. Optional `title`, `note`, `archive` (`sha256:<64 hex>`, links only), `archived_at`. **Changed (v1.2):** `note` is Markdown and may have several lines. **M11 (WP-151):** the *validator* (and the reader) stay as strict as above; what changed is what `add_resource` and `edit_resource` write: an address as the address bar shows it is stored in the percent-encoded form that the validator accepts (§5.4 "An address as it is pasted"). A repository's `git` is not a web address and goes through none of that. |
| anything else | any | Kept as is (`extra` of `Item`, `Todo`, `Stage`, `Resource`) and written after the known keys of its table (rule 4 above). |

**File resources (v1.3, D44).** A resource is a link or a file. A file is a blob (§4.6) that
the item names by its hash, and the table has `file` where a link has `url`:

~~~markdown
+++
id = "01JF3Z8K4T9XQ2M7N5P6R8S0VW"
kind = "note"
title = "Kickoff meeting"
position = "U"
created = "2026-12-14T09:30:00Z"
updated = "2026-12-14T09:40:00Z"

[[resources]]
id = "r2k9vd"
file = "sha256:9f2c…"
title = "Kickoff slides.pptx"
note = "the version after the review"
+++

Slides for the [onboarding notes](noted:01JF3Z7A0000000000000000AB).
~~~

(As above, `9f2c…` stands for 64 hex digits. This block is the third example that a test of
`noted-core` compares with `Item::to_bytes`, WP-146; the two above are compared today.) The rules:

1. **One of two.** A resource has exactly one of `url` and `file`. The reader fails
   (`FormatError::Field`, as for a missing `url` in v1.1) when it has neither; both is a
   problem of `Item::validate` (key `resources[n].file`, "a resource is a link or a file"), so
   the first class of the table above. `file` has the syntax of `archive`: `sha256:` and 64
   lower-case hex digits. A file resource has no `archive` and no `archived_at` (a problem
   otherwise): there is no page to copy, and `ops::set_archive` refuses it. The writer writes
   `url` only for a link and `file` only for a file (today it always writes `url`; WP-146 changes
   that line of `Item::to_bytes`).
2. **The item holds the reference, the blob holds the rest.** The type, the size and the
   original file name are in the blob's description (§4.6), not in the item: the same bytes
   attached twice are one blob, and a description is immutable. The name that is shown is
   `title`; `attach_file` writes the cleaned file name as the title when the author gave none,
   so a page needs no second read to draw its list, and the author can rename it.
3. **Reading is tolerant.** The blob or its description may be missing (a pull in progress, a
   damaged copy, or, under `[remote] blobs = "lazy"`, a blob that was never fetched because no
   one has opened it): the resource is shown by its title as "not here yet" and is never an
   error. `noted doctor` lists a `file` whose **description** is missing as a diagnostic (the
   second class). A missing **blob** is listed only for a store that has no remote or whose
   policy is `eager`, and as a note (`note: …`), not as a problem: `doctor` exits 1 on any
   problem (`cmd/doctor.rs`), and a lazy device lacks every blob until it is opened, an eager
   one between a pull and its fetch. Nothing refuses a write for either. A push of an item
   whose file bytes are missing both here and on the server **stops the push**, as it does for
   an archive today (`upload_blob` answers "blob bytes are missing" and the error ends the
   round, `engine.rs`), and `noted doctor` names the item (as a note, above); nothing is lost,
   and the push goes through again once the bytes or the reference are back. When the server
   has the bytes, the push does not need them here.
4. **Order and schema.** `file` follows `url` (rule 4 above). A file resource is schema 2
   content (D37): `Item::needs_schema_2` is true for it, and the pre-filter of the byte
   classifier in `store::required_schema` (which looks for `needs`, `"""`, `'''` and a
   backslash) also looks for the text `file`, with the authoritative `Item::parse` check
   behind it; so an item with a file resource under a schema 1 `noted.toml` is refused where
   it is installed (§4.7) and raised by any op that writes it.
5. **Unknown keys.** As for links, an unknown key of a file resource survives in `extra`, in
   both versions.

**Repository resources (M12, D48 to D50).** **Changed (M12):** a repository is a git address
that `noted` clones **on request, on one device**, with the branch it follows and the commit it
is pinned to. The three keys are stored and synced; **the clone is not** (§4.1 `repos/`, §5.8).
The table has `git` where a link has `url`:

~~~markdown
+++
id = "01JF3Z8K4T9XQ2M7N5P6R8S0VW"
kind = "note"
title = "Where the design lives"
position = "U"
created = "2026-12-14T09:30:00Z"
updated = "2026-12-14T09:40:00Z"

[[resources]]
id = "r4m7qa"
git = "git@example.org:team/noted_rs.git"
git_ref = "main"
git_pin = "4f0b6a5e2d1c93a87b6e5d4c3b2a190807f6e5d4"
title = "noted source"
note = "the design is in docs/"
+++

The code behind the [onboarding notes](noted:01JF3Z7A0000000000000000AB).
~~~

(This block is the fourth example that a test of `noted-core` compares with `Item::to_bytes`,
WP-172b; it has no `…` to replace. The test finds it by the line before it, "The table has `git`
where a link has `url`:", which must stay unique. The `git_pin` is the 40 digits of a SHA-1
commit; it is an invented value.) The rules:

1. **One of three.** A resource has exactly one of `url`, `file` and `git`. The reader fails
   (`FormatError::Field`) when it has none; more than one is a problem of `Item::validate`
   (key `resources[n].git`, "a resource is a link, a file or a repository"; a resource with
   `file` and `url` and **no** `git` keeps the key `resources[n].file` and the sentence "a
   resource is a link or a file" of rule 1 of the third block, which a v1.3 test asserts and
   M12 does not change). `Resource::kind()`
   decides, in this order: `file` present is a file, else `git` present is a repository, else a
   link. A `git`, `git_ref` or `git_pin` that is not a string is unreadable, like a `url` that is
   not (the first class) **when the resource has `git`**; `git_ref` and `git_pin` of a resource
   with no `git` are unknown keys, of any type, and stay in `extra` (R170-9, rule 3 below).
2. **The keys.** `git` is the address as typed (the ends trimmed), **without** `#BRANCH`: it is
   what `git clone` takes, so it is **not** put through `item::address_as_pasted` (an encoded
   address is another address). `git_ref` is the branch or tag that the reference follows;
   absent means the repository's default branch. `git_pin` is the commit that the reference is
   pinned to, 40 (SHA-1) or 64 (SHA-256) **lower-case hexadecimal** digits; absent means not
   pinned yet. `#BRANCH` is input syntax of the commands and forms (`RepoInput::parse` splits at
   the first `#`); it is never stored. `repository::check_address` accepts exactly four forms,
   each ASCII only, at most `limits::MAX_GIT_ADDRESS_BYTES` bytes: (a) `https://` or `http://`
   with a host (`[A-Za-z0-9]([A-Za-z0-9.-]*[A-Za-z0-9])?`, optional port) and a path of the
   characters `A-Z a-z 0-9 . _ ~ / % + @ -`, **no user part** (a credential in a synced address
   would be shared, so `@` in the authority is refused), no `..` segment; (b) `ssh://` with an
   optional user (`[A-Za-z0-9][A-Za-z0-9._-]*`, so no password), host, optional port and the same
   path; (c) scp-like `[USER@]HOST:PATH`, the path of the same characters, **not starting with
   `-`** and without `..`; (d) the GitHub shorthand `OWNER/REPO`, which `noted` expands to
   `https://github.com/OWNER/REPO.git` itself (`gh` is never run: Q43): exactly one `/`; `OWNER`
   is 1 to 39 of `A-Z a-z 0-9 - _`, starting and ending with a letter or a digit; `REPO` is 1 to
   100 of `A-Z a-z 0-9 . _ -`, starting with a letter, a digit, `_` or `.` (so `.github` is
   one), not `.`, `..` or `.git`, and not ending in `.git.git`; one `.git` at its end is dropped
   before `.git` is added. A host never starts with
   `-` or a dot. **Where a grammar above would let a form slip through, the code is stricter, and
   this is the contract (WP-172a):** an `http`, `https` or `ssh` address has a path (`https://HOST`
   alone is refused), a port is 1 to 65535, a `%` in the path of those three is followed by two
   hexadecimal digits, an escape of a control character (`%00` to `%1F`, `%7F` to `%9F`) is
   refused, an escaped slash or backslash (`%2f`, `%5c`, in either case) in the path of those
   three is refused (git decodes the whole path of an `ssh://` address before it asks the remote
   side, so `..%2fb` arrives as `../b`; the check follows no decoder), a segment that reads `..`
   once `%2e` is decoded is a `..` segment, **a value with `://` is accepted only when the text
   before its first `://` is exactly `https`, `http` or `ssh`** (git reads that text as the name
   of a protocol or of a helper program, whatever it is: `9://x` runs `git-remote-9`, and
   `git@host://x` names the protocol `git@host`), `USER:PASSWORD@` in an `ssh://`
   address is refused with a sentence of its own, a scheme in capital letters (`HTTPS://`) is not
   one of the forms, and `C:\x` and `C:/x` are paths. Refused, each with a sentence that says what
   to type instead: `git://`,
   `file://` and any path, `ext::` and every `scheme::`, every other `scheme://`, a value that
   starts with `-`,
   whitespace, a control character or a quote, `HOST/OWNER/REPO`, an IPv6 literal. `check_ref`
   accepts 1 to `MAX_GIT_REF_BYTES` bytes of `[A-Za-z0-9._/+-]`, not starting with `-`, `.`,
   `/` or `refs/`, not ending with `/`, `.` or `.lock`, without `..`, `//`, `/.` or `.lock/`, not
   `@`, not `HEAD` and not a name of exactly 40 or 64 hexadecimal digits, which is a commit and a
   pin, not a reference (stricter than git on purpose; what it accepts git accepts). `check_pin`
   accepts the hexadecimal digits above. The checks are pure functions of `noted-core`
   (`repository.rs`, §5.2).
3. **Reading is tolerant, writing is strict (D21): which problem is of which class.**
   `Item::validate` reports exactly two problems of a repository, both of the first class
   (§4.2 "Three classes"), and so refuses every write, receive and push of the item as it does
   every problem of `validate`: two or more of `url`, `file` and `git` (rule 1); and `archive` or
   `archived_at` on a repository. **A `git_ref` or `git_pin` on a resource with no `git` is not a
   problem and not level 3 (R170-9):** the reader keeps both keys in `extra`, as a v1.1 and a v1.2
   reader do, a write keeps both keys (after the known ones, in key order, as for any unknown key) and does not raise the store, and `noted doctor`
   lists it as a problem of the second class. **`Item::validate`
   does not check the address, the reference or the pin.** The ops call `check_address`,
   `check_ref` and `check_pin` on the parts they write (§5.4), and a stored part that fails one
   is a diagnostic of the second class. `noted doctor` lists it with its key
   (`resources[n].git`, `.git_ref`, `.git_pin`) and the sentence of the check; every front end
   shows the part as text with "this address fails its check" and offers neither a copy of a
   command nor `clone`; **`noted-git` refuses to run on it** (D49: a stored value is untrusted
   when it is used); nothing refuses a write, a transfer or a merge result for it. An item whose
   stored `git` fails its check is read, shown with that diagnostic, can have its title or note
   edited, and is written back with the address byte for byte; the part is repaired by editing
   that part. A whole-file edit is not checked for these parts either. **A link is different on
   purpose:** a stored `url` that is not an absolute `http(s)` URL is a problem of
   `Item::validate` (first class), so it refuses every write of its item; M12 does not change
   that.
4. **Order and the empty `url`.** The writer writes `git`, `git_ref` and `git_pin` right after
   `file` and before `title`; `url` only for a link, or for a resource that has more than one of
   the keys so that nothing is dropped silently (the rule of `file`).
5. **Schema 3.** A repository is schema 3 content (D50): `Item::needs_schema_3` is true for it
   (a resource has `git`; a `git_ref` or `git_pin` alone does not count, R170-9), and the pre-filter of the byte classifier of
   `store::required_schema` looks for the text `git` **anywhere in the front matter** (the body
   is not searched; it is a substring, not a line that starts with `git =`, because a quoted
   key `"git"`, an inline table and an escaped key must be found as `file` and `needs` are), with
   the authoritative `Item::parse` check behind it. The cost is one `Item::parse` of each item
   that has `git` in its front matter, a github URL or the word "digital" among them; those
   items are not raised, because `Item::needs_schema_3` says no. An item with one under a
   `noted.toml` of a lower schema is refused where it is installed (§4.7) and raised by any op
   that writes it.
6. **Unknown keys.** An unknown key of a repository resource survives in `extra`, in both
   versions. The keys `git_path` and `git_web` that the M11 plan named were never built and are
   not keys of this format; a hand-written one is an unknown key.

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

**Stage dependencies (v1.2, D29).** The stages of a todo and their `needs` form a directed
graph: an edge runs from each needed stage to the stage that needs it.

* The *effective* needs of a stage are its `needs` without entries that name no stage of the
  todo or the stage itself, and without repeats. Only effective needs count anywhere below.
* A stage is **waiting** when one of its effective needs is neither `done` nor `skipped`.
  Waiting is derived on every read and never stored. A *cycle group* is a strongly connected
  component of more than one stage of the graph of effective needs. A stage in a cycle group
  is waiting too, whatever the stages of the group hold, until the cycle is broken.
* The five statuses stay (D7). A waiting stage may hold any status a file gives it: a stage
  that was started before a merge, a hand edit or a v1.1 process added a need is shown as it
  is, marked waiting.
* **The lock** is a rule of the v1.2 ops, not of stored data (D29, D21). Every op that writes a
  todo (`set_stage`, `advance`, `edit_stages`, `save_edited_item`, `update_item`,
  `create_item`, `move_card`, `set_cancelled`) compares the todo's stages before and after the
  change by stage id with `graph::check_change` and refuses, writing nothing:
  * a stage that is new or whose status changed and that now holds any status but
    `not_started` while it waits in the new todo (`OpError::Waiting`, which names the stages
    it waits for);
  * a `needs` entry that is new for its stage and names no stage of the todo or the stage
    itself (`OpError::Invalid`, key `todo.stages[ID].needs`);
  * a stage whose number of distinct ids in `needs` grew and now exceeds `MAX_STAGE_NEEDS`
    (`Invalid`), counting even dangling and self ids. Diagnostics count raw entries, including repeats;
  * a new entry that closes a cycle (`OpError::StageCycle`, which names the stages of one
    such cycle, §5.2).

  Setting a stage to `not_started` and removing a need are always allowed. What a change leaves
  as it was is not checked, so an op on a todo that already holds a dangling need, a cycle or
  a started waiting stage succeeds as long as it adds no new one: an unrelated edit is never
  refused for old damage, and each kind of damage is repaired on its own (T3 of `store-v12`:
  removing Drain's dangling need leaves the cycle, removing one edge of the cycle leaves the
  dangling need, and both writes succeed). Because the rule compares whole todos, the
  whole-file save of `noted edit` and the TUI's `E` is held to it like `set_stage`: a save
  that ticks a prerequisite and starts its dependent at once is allowed, one that adds a need
  and starts the stage at once is refused.
* Reopening a finished stage that others need is allowed and changes nothing else; so is
  resetting any stage to `not_started`. Its dependents keep their status; a finished dependent
  is shown as done and waiting, and a started dependent as started and waiting.
* `Progress`, the derived state and *active*/*blocked* do not look at `needs`. A waiting stage
  counts as what its status says.
* `Todo::next_stage` is the first stage in list order that is not finished and not waiting;
  when every unfinished stage waits, it is the first unfinished one. The ordered list stays the
  display order (§9, §10) and the order of `advance`.
* Removing a stage removes its id from every `needs` of the todo in the same op. A merge, a
  hand edit or a v1.1 process may leave a dangling id; it is ignored as above and stays until
  that stage's needs are set again (the pickers of the front ends and `noted todo needs` offer
  only existing stages, so such a save drops it). `graph::diagnose` and `noted doctor` list
  dangling, self and repeated needs, more than `MAX_STAGE_NEEDS`, each cycle group and each
  started waiting stage. A repeated entry survives only where bytes are copied: a raw
  transfer, a save that writes nothing (a byte-identical draft, §5.4) and the raw-byte
  shortcuts of `merge3` keep the file's bytes and with them the diagnostic. Every canonical
  writing of an item (an op, whatever field it changes, and a structural merge, one that takes
  a stage entry whole from a side included) writes each `needs` sorted and without repeats
  (§4.2 rule 6), and the diagnostic is gone. A repeated need is never a reason to refuse.
* The graph layout (§5.2 `graph::layout`, D33) is deterministic and bounded:
  1. In each cycle group, the edges from a later stage in list order to an earlier one are set
     aside, which leaves no cycle. They are returned marked `broken`, are not drawn as lines,
     and the front ends list them under the graph ("Cycle: A needs C"), in list order of the
     needing stage, then of the needed one.
  2. In the local layout each stage goes to the layer one past the deepest of its remaining
     effective needs (local layer 0 without needs). An edge that spans k > 1 layers gets k − 1
     bend points, one in each layer between.
  3. **Bound.** Count the stages, bends and all D38 nodes below. If the sum exceeds `GRAPH_MAX_NODES` (200),
     `layout` returns `None` before it allocates them (counting is linear in stages and needs),
     and every front end shows the lists instead with the line "Too many dependencies to draw;
     the list shows them all." A chain with an extra edge from the first stage to each later
     one has quadratically many bend points; the bound catches it.
  4. Order in a layer: stages in list order, each bend point after the stages, by its edge (the
     needed stage's index, then the needing one's). Then one pass of the barycentre rule down
     the layers and one up, each a stable sort by the mean row of the node's neighbours in the
     previous layer; a node without such neighbours keeps its row.
  5. Separate parts of the graph and stages without needs or dependents are laid out together
     by the same rule. Do the two ordering passes on the local graph alone.

**Parent and child links (D38).** For a todo present in the displayed index, use the tree
as displayed, not arbitrary `noted:` links or the raw parent chain. If the id is in the
sorted `Index::lost()` (binary search), it has no projected parent. Otherwise resolve
`Entry::parent` with `Index::get`. Keep that parent only if it is a todo. Scan the borrowed
`Index::children(&id)` once, in its existing `(position, id)` order; count only entries
resolved by `get` that are todos. Do not cross a note to reach a grandparent or grandchild.
An unreadable or missing parent gives no link; members of a parent cycle do not link to
each other, but keep their ordinary projected children. An unknown id or a note has no tracker.
Each link names its relation (`Child` or `Parent`), title, `work_state(entry)` and the item's
own `entry.progress.done/total`, including `0/0`; do not read another item's stages or use its roll-up.

Carry at most the first `GRAPH_MAX_CHILDREN` (8) child entry references and one parent;
only count the remaining todos. Never collect, sort, clone titles for, or allocate graph
nodes for the full child set. This bound applies to the tracker; the item's existing
Children section remains the destination for browsing all children. Show the tracker when
there is an effective stage need **or** at least one such relation (Q14).

After arranging the local stages, prepend one layer if there are children: rows `Child(0)`
through `Child(min(count,8)-1)` in tree order, then `MoreChildren(count-8)` only if positive.
Append one layer with `Parent` at row 0 if there is a parent. A relation points **from child
to parent** on both items' trackers. Draw one relation edge from each child row (including
the overflow row) to the lowest stage index in the first local layer, and one from the
lowest stage index in the last local layer to `Parent` if present. These attachment points
stand for the current todo, not prerequisites of the attached stage. With no local needs all
stages share a layer. With no stages and any link, use a singleton local layer `Here` ("This
todo") for both attachment points. With neither stages nor links there are no layers. Keep
relation edges separate, in child-row order then parent last; they need no bends and never
enter cycle breaking, waiting or stage operations. All positions, including `Edge::bends`,
use final layer numbers. Without links the old layout is unchanged.

Include `Here`, each visible child, the overflow and the parent in the pre-allocation count
of rule 3; equality fits. Compare using capped counts and overflow-safe arithmetic even for
`usize::MAX` children. Do not drop links to squeeze in below the bound. On `None` keep the
stage list and the bounded, named link list, including the same overflow destination.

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

**Changed (v1.2):** a template stage may have an `id` and `needs` (D29), and its `description`
is Markdown of any length (D30):

```toml
name = "New user account"
description = "Steps to set up a new cluster user"

[[stages]]
id = "okta"
name = "Request Okta PAM OPA"
description = """
Ask in the *okta-requests* channel."""

[[stages]]
id = "slurm"
name = "Provision Slurm account"
needs = ["okta"]

[[stages]]
id = "mail"
name = "Send welcome mail"
needs = ["okta", "slurm"]
```

* The keys of a template stage, in written order: `id`, `name`, `needs`, `description`.
  `needs` is written sorted bytewise and without repeats, as in an item; an empty `needs` is
  left out.
* `id` is a slug (§4.1) of at most 32 characters, unique in the file. It is optional; a stage
  that another stage needs must have one. `needs` lists ids of the same file. The op that
  first sets `needs` in a workflow gives every stage without an id a fresh `id::short_id`;
  after that, a stage added to that workflow gets one too. Other edits leave a workflow
  without ids as it is, so it stays readable by v1.1. The workflow editors address a stage
  by its id where it has one (`StageKey`, §5.4).
* Unlike an item, a workflow is checked strictly: an unknown or repeated id in `needs`, a stage
  that needs itself, a cycle, a repeated `id` or more than 32 needs make `Workflow::parse` fail
  with `FormatError::Field` (key `stages[N].needs` or `stages[N].id`, N from 0). `workflow.rs`
  checks this on the template's own ids; `graph` reads the stages of a todo and is not used. Such a file is
  in the first class of §4.2 (refused on every write and transfer). A merge never makes one: a
  merged workflow that `Workflow::parse` rejects, a cycle included, takes the remote bytes and
  parks the local ones (§7.3).
* `Workflow::instantiate` gives every stage a fresh `id::short_id`, maps `needs` from template
  ids to the new ids, copies `description` into the stage's `note` (D30) and sets every status
  to `not_started`. The template ids are not stored in the todo.

A workflow or config file that `noted` writes itself (`Workflow::to_bytes`,
`StoreConfig::to_bytes`, `LocalConfig::to_bytes`) has the spacing of an item file: `key = value`,
one empty line before a table header, no comments. The aligned `=` signs and the comments in
the examples of §4.4 and §4.5 are for the reader; both spellings are read.

### 4.5 Config files

```toml
# noted.toml — synced
schema = 1
id     = "01JF3Z0000000000000000ST0R"     # store id; set by `noted init`, never changes
name   = "Johannes' notes"

[todo]
default_workflow = "simple"

[archive]
max_bytes = 52428800
command   = []          # optional external archiver template; the executing host must approve it (§8)
```

**Changed (v1.2):** `noted.toml` of schema 2 as `noted init --name "Johannes' notes"` writes
it: with its one comment left out and the new store's id in place of this one, these are the
exact bytes (§11 "CLI" tests them). `StoreConfig::new` and `Store::init` alone still write the
schema 1 file above, and a store that only they made stays schema 1. `noted init` then calls
`ops::board_init` with the defaults (not `ops::set_columns`), which sets the four columns,
defines their four labels (`default_labels`, colours and descriptions included) and raises the
schema in one write (§4.7, §6). `noted board init` on an upgraded store that defines none of
the four writes the same `[board]` and `[labels.*]` tables, so a new store and an upgraded one
look the same:

```toml
schema = 2
id = "01JF3Z0000000000000000ST0R"
name = "Johannes' notes"

[todo]
default_workflow = "simple"

[archive]
max_bytes = 52428800
command = []

[board]
columns = ["todo", "doing", "blocked", "done"]   # column labels, in order (D28)

[labels.blocked]
color = "#d73a4a"
description = "Waits for something outside"

[labels.doing]
color = "#fbca04"
description = "In progress"

[labels.done]
color = "#0e8a16"
description = "Finished"

[labels.todo]
color = "#c5def5"
description = "Not started"
```

* `StoreConfig::to_bytes` writes `schema`, `id`, `name`, `[todo]`, `[archive]`, then `[board]`
  when it has columns, then one `[labels.NAME]` table per defined label in bytewise order
  of NAME, each with `color` when present, then `description` when present. A definition
  with neither is written as an empty table.
* `[board] columns`: label names (`is_tag`), no repeats. A column label need not be defined
  or carried (a *column-only* label).
* `[labels.NAME]`: NAME is a label name (`is_tag`). `color` is optional, `#` and six hex
  digits; it is read in either case and written in lower case; a label without one is drawn
  neutral. `description` is optional, one line, at most `MAX_LABEL_DESCRIPTION_CHARS` (200)
  characters.
* A config that breaks one of these rules fails `StoreConfig::parse` with `FormatError::Field`
  (key `board.columns`, `labels.NAME.color`, …), like an unknown key: the file is small and
  hand-written, and a merge never makes such a file (§7.3). The counts `MAX_LABELS` (64) and
  `MAX_BOARD_COLUMNS` (16) are checked by `ops` when they write, not when a file is read.
* `schema` must lie in `MIN_SCHEMA ..= SCHEMA` (1 ..= 3; **M12:** 3 is the schema of a store that holds a repository, §4.7). `StoreConfig::parse` refuses any
  other value, and `Store::open` reports it as `StoreError::Schema` (as v1.1 did for anything
  but 1).
* A schema 1 `noted.toml` that holds these tables (a hand edit) is read as it is; the store is
  then *inconsistent* (§4.7): doctor reports it, `noted doctor --fix` raises it to schema 2,
  and sync refuses it until then. An op that writes the first of the tables sets `schema = 2`
  in the same write (D37).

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
config > built-in default. **Changed (v1.2):** `[ui]` gains `vim = true|false`, vim keys in the
TUI editor (D34), in either file; it follows the same order (there is no flag), the default is
true, and the browser keeps its own choices (D35). The example above stays the v1.1 file,
because the v1.1 tests of `config.rs` parse it. A v1.1 binary refuses `[ui] vim` as an unknown
key in either file, whatever the store's schema; the upgrade note of §4.7 says so. Store discovery: `--store`, `NOTED_STORE`, the
nearest ancestor of the working directory that holds a `noted.toml`, then `default_store`.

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

Every JSON line is written compactly (no spaces), with the keys in the order shown above, and
ends with LF. An optional key without a value is left out (`file_name`), except where `null`
carries meaning (`hash` of a deleted doc, `parent` of an item moved to the root, `last_sync`
before the first sync).

Event types (`events::EventKind`); the keys of a type follow `id`, `at`, `actor`, `type`:

| `type` | Further keys | Written when |
|---|---|---|
| `created` | none | the item is created |
| `stage` | `stage` (stage id), `from`, `to` (stage statuses, D7) | a stage changes its status |
| `state` | `from`, `to` (`open`, `done`, `cancelled`) | the derived or stored state of a todo changes |
| `moved` | `parent` (item id, or `null` for the root) | the item gets another parent; reordering among siblings writes no event |
| `archived` | `resource` (resource id) | a resource gets an archived copy |
| `comment` | `text` | a remark is added to the log |
| `labels` | `added`, `removed` (arrays of label names, sorted bytewise; at least one of them not empty) | **v1.2:** an op changes the labels of an existing item |

**Changed (v1.2):** the `labels` event. Every op that changes the label set of an existing
item appends exactly one `labels` event to that item's log in the same batch, whichever op it
is: `set_labels`, `move_card` between columns, `update_item` or `save_edited_item` with other
tags, and `rename_label`/`delete_label`, which append one to each carrier they change. An op
that leaves the set as it was (a reorder within a column, an edit of other fields, a label
added that the item already carries) appends none, and creating an item appends only
`created`. When one save also writes the events of v1.1 (`stage`, `state`, `moved`,
`archived`), the `labels` event comes after them. In the `events` model it is
`EventKind::Labels { added, removed }` (§5.2).

Readers skip unknown types and lines that do not parse. An item needs no event log: a missing
file is an empty log. A v1.1 binary skips `labels` events, so they need no new schema; an
event log is moved by sync as raw bytes, so a record that one binary does not know survives.

**Blob descriptions of files (v1.3, D44).** An attached file gets the description that
`ops::seal_file` writes (§5.4 "Resources (v1.3)"): `size` is the number of bytes, at most
`limits::MAX_BLOB_BYTES`; `file_name` is `ops::clean_file_name(raw)` of the name that the
browser or the path gave; `media_type` is `ops::media_type_for(file_name, head)`, where `head`
is the first `limits::FILE_HEAD_BYTES` (8 KiB). The two functions are pure and give the same answer on every device.

* **The file name** is the part after the last `/` or `\`. The white-space controls (TAB,
  LF, VT, FF, CR, NEL U+0085, U+2028 and U+2029) first become a space; every other control
  character (C0, DEL and C1) is removed, with the bidirectional controls (U+200E, U+200F,
  U+061C, U+202A to U+202E, U+2066 to U+2069), the zero-width characters (U+200B to U+200D,
  U+2060) and U+FEFF; then runs of white space become one space (so a CR LF is one space, and
  `a<LF>b` is `a b`, where `a<NUL>b` is `ab`); spaces and dots at both ends go
  (so `..` and `.` become empty); it is cut to `limits::MAX_FILE_NAME_BYTES` (120) bytes at a character boundary, keeping an
  extension of at most `limits::MAX_FILE_EXT_BYTES` (16) bytes; an empty result is `file`. The function is idempotent. It is
  not a path and never used as one: where a front end offers to save the bytes, the name is a
  suggestion that the person confirms (§9), and a download header carries it as
  `filename*=UTF-8''` with percent-encoding of every byte outside the RFC 8187 `attr-char`
  set, and **only that parameter**: there is no plain `filename="…"` beside it, so no quoted
  string exists in which a quote, a backslash or a line break could be a problem (§8 "Serving
  blobs"). A browser that reads `filename=` and not `filename*=` would name the download by the
  hash; every browser of Q13 reads `filename*`.
* **The media type** is chosen by the name's extension (lower-cased) from this table, and the
  type that the browser claims for the part is ignored, because the client chooses it and the
  type decides whether the bytes are shown or downloaded:

  | Extension | Type |
  |---|---|
  | `pdf` | `application/pdf` |
  | `png`, `jpg` `jpeg`, `gif`, `webp` | `image/png`, `image/jpeg`, `image/gif`, `image/webp` |
  | `svg` | `image/svg+xml` |
  | `txt`, `md` `markdown`, `csv`, `json`, `html` `htm`, `xml` | `text/plain`, `text/markdown`, `text/csv`, `application/json`, `text/html`, `application/xml` |
  | `ppt`, `pptx`, `odp`, `key` | `application/vnd.ms-powerpoint`, `application/vnd.openxmlformats-officedocument.presentationml.presentation`, `application/vnd.oasis.opendocument.presentation`, `application/vnd.apple.keynote` |
  | `doc`, `docx`, `odt` | `application/msword`, `application/vnd.openxmlformats-officedocument.wordprocessingml.document`, `application/vnd.oasis.opendocument.text` |
  | `xls`, `xlsx`, `ods` | `application/vnd.ms-excel`, `application/vnd.openxmlformats-officedocument.spreadsheetml.sheet`, `application/vnd.oasis.opendocument.spreadsheet` |
  | `zip`, `gz` `tgz` | `application/zip`, `application/gzip` |
  | any other, or none | `application/octet-stream` |

  The first bytes must agree for the types that a browser may show (§8): `application/pdf`
  needs `%PDF-`, `image/png` the PNG signature, `image/jpeg` `FF D8 FF`, `image/gif` `GIF87a`
  or `GIF89a`, `image/webp` `RIFF` and `WEBP` at offset 8; otherwise the type is
  `application/octet-stream`, so a page that is called `report.pdf` is not shown as a PDF. A
  `text/*` type whose `head` holds a NUL byte is `application/octet-stream` too. Nothing else
  is sniffed. The table is code in `noted-core`, not a dependency.
* **First description wins.** A description is immutable and named by the hash (`Expect::Absent`):
  the second upload of the same bytes under another name keeps the first name and type; the
  second resource's `title` carries its own name. This is how the archiver's `put_blob` behaves
  already.

### 4.7 Compatibility (v1.2)

* **Versions.** `config::SCHEMA` becomes 2; a v1.2 binary reads stores of schema 1 and 2
  (`config::MIN_SCHEMA = 1`). The sync protocol stays 1 (`proto::PROTOCOL`), and `/api/v1`
  keeps its routes and bodies. `proto::Info` keeps `schema`, the **actual** schema of the
  server's `noted.toml`, and gains `max_schema`, the highest schema the server's binary reads
  (`#[serde(default = "one")]`: a v1.1 server, which does not send it, counts as 1).
  `config::SCHEMA` is the schema of `noted.toml` alone: a blob description keeps
  `"schema":1` (§4.6) and the files under `.noted/` keep theirs, so the archiver writes 1 and
  `BlobMeta::parse` accepts 1 where v1.1 used `config::SCHEMA` for both; no byte changes.
  **Changed (M12, D50):** `config::SCHEMA` becomes 3 and `MIN_SCHEMA` stays 1: an M12 binary
  reads stores of schema 1, 2 and 3, and `Info::max_schema` of an M12 server is 3. The message
  of `StoreError::Schema` is built from the two constants (`the store has schema 4; this version
  of noted supports schemas 1 to 3`), so that a later schema is one constant and one line of the
  classifier. Everything below that says "schema 2" as the highest is true of a store at 2; the
  bullet "Schema 3 and repositories" at the end of this section says what level 3 changes in
  each rule.
* **Schema 2 content.** A doc *needs schema 2* (`store::required_schema`, §5.3) when it is
  `noted.toml` with a label definition or board columns, an item with a stage whose `needs`
  is not empty or a stage or resource note with a line break, or a workflow with a stage `id`
  or `needs`. Labels on items, `rank` and `labels` events do not: a v1.1 binary reads them as
  tags, an unknown key it keeps and an unknown event it skips. In `noted.toml` and in a
  workflow a v1.2 key or table counts when it is present, also empty (`[board]` without
  columns, `[labels]`, `needs = []` or `id` on a workflow stage), because v1.1 refuses these
  files by the presence of the key; in an item a stage's `needs` counts only when it is not
  empty, because v1.1 keeps it as an unknown key. The writer never writes an empty `[board]`,
  an empty `needs` or an empty `[labels]` (§4.2, §4.4, §4.5). The three `needs_schema_2` of
  the models (§5.2) judge contents (a need, a note with a line break, a stage id, a defined
  label, a column), since an empty key and an absent one parse to the same model;
  `required_schema` is the byte classifier: on valid bytes of `noted.toml` or a workflow it
  also looks at the keys and tables the parsed TOML holds before empty values are dropped.
  Installs, doctor and sync use `required_schema`; no model records whether a key was
  present.
* **Consistent.** A store is *consistent* when no doc it stores needs a schema above the one
  its `noted.toml` states: every item, workflow and `noted.toml` itself, changed since the
  last sync or not (a label table that a hand edit put into a schema 1 `noted.toml` makes the
  store inconsistent by itself). There is one check, `Store::inconsistent_docs` (§5.3), and
  `doctor`, `raise_schema` and sync all use it, so "inconsistent" means the same everywhere.
  It reads every doc of the store once, as the reconcile of `Store::open` does, and parses
  only an item whose front matter contains `needs`, `"""`, `'''` or a backslash (no other
  item can hold a need or a note of several lines), and every workflow and `noted.toml`. On
  the 10,000 items of `noted-core/tests/index_benchmark.rs` that is one read of each file and
  almost no parse, less than the one `Index::build` measured there; it runs only while
  `noted.toml` states 1 (a schema 2 store is consistent by definition, `SCHEMA` being 2).
  **Changed (M12):** it runs while `noted.toml` states less than `SCHEMA` (1 or 2), and compares
  levels (the bullet "Schema 3 and repositories").
* **Nothing is rewritten on open.** Opening, reconcile, indexing, reading, `doctor` without
  `--fix`, rendering a page and syncing never change a file to raise the schema or to add the
  new keys. A file changes only when an op changes it, and then it is written in the schema 2
  canonical form, which for a file without the new keys is the schema 1 form byte for byte.
* **When a store becomes schema 2.** Every op that writes a doc that needs schema 2 into a
  schema 1 store writes `noted.toml` with `schema = 2` in the same batch (`Store::apply_batch`,
  hash-checked): defining a label, setting board columns, `board init`, giving a stage
  `needs`, writing a note of several lines, saving a workflow with stage ids or `needs`, and
  also the paths that reach such content indirectly: creating a todo from a workflow with
  `needs` or with a described stage of several lines, `update_item`, and the whole-file saves
  `save_edited_item` and `save_workflow`. They all use one helper (`ops` private, §5.4) that
  asks `store::required_schema` of every doc the batch writes. A new store is schema 1:
  `StoreConfig::new` and `Store::init` write the v1.1 bytes (no labels, no columns), and a
  store that only they made stays schema 1; `noted init` then calls `ops::board_init`, which
  sets the four default columns, defines their four labels (§4.5) and raises the schema like
  any first use. So a store is schema 2 exactly when schema 2 content was written
  into it, and a v1.2 server over a store that `Store::init` made requires no header (below).
  `noted doctor --fix` raises an inconsistent store (a hand edit put the content there); it
  is the only way the schema rises without new content being written.
* **Install rules.** Wherever a doc is installed into a store, by an op, `Store::write`
  (server PUT, restore of a parked conflict), `Store::apply_batch` or `Store::install_pull`
  (pull, fast-forward included), the store checks under its writer lock, against the
  `noted.toml` that the same batch writes or else the one on disk:
  * a `noted.toml` whose schema is below the current one is refused (`StoreError::SchemaDown`);
  * a doc that needs schema 2 while that `noted.toml` states 1 is refused
    (`StoreError::NeedsSchema`).

  `merge3` keeps its raw-byte shortcuts (§7.3), so a merge may produce a lower `noted.toml`;
  the install refuses it. A file that is already on disk is never refused for these rules:
  reconcile records a hand edit as it is.

  A pulled doc that is still refused with `NeedsSchema` after the client took the server's
  `noted.toml` (§7.2 step 3 "Retry") is attributed by evidence, not by the refusal. When the
  server's own `noted.toml` does not allow the fetched bytes, the server's store is
  inconsistent: sync stops with `SyncError::Inconsistent { path, server: true }`, whose
  message names the doc and says to run `noted doctor --fix` on the server's store. When it
  allows them, the refusal came from the local side (a local `noted.toml` lowered or changed
  during the sync): the client checks its own store again and stops with
  `Inconsistent { path, server: false }` or `NeedsSchema`, adopting nothing. A clone
  checks the fetched `noted.toml` by the same rule before it writes it into the staging
  directory (`required_schema` of the marker above the schema it states is the same refusal),
  and then installs every other doc through `install_pull` as a pull does; a refused clone
  leaves no store at its destination.
* **A v1.2 binary with a schema 1 store** reads it as it is, shows no columns on the board
  (one Unsorted column, with the button of §10.2) and leaves it schema 1 until such an op.
  With an inconsistent store it reads and shows everything; `noted doctor` reports "PATH needs
  schema 2 and noted.toml says 1" for each doc of `Store::inconsistent_docs`, and sync stops
  before any transfer until `doctor --fix`.
* **A v1.1 binary that opens a schema 2 store** stops at open with its own message
  (`StoreError::Schema`, "the store has schema 2; this version of noted supports schema 1").
* **A v1.1 process that was already open** (a TUI, a server, a long command) when the store
  became schema 2 checked the schema only when it opened the store; nothing in v1.1 checks it
  again before a write, and v1.1 cannot be changed. What it can and cannot do, from the v1.1
  code (`8816edc`):
  * Every read of `noted.toml` re-parses the file and fails with the schema message: the TUI's
    refresh, creating a todo from the default workflow, archiving, and the server's `info`
    (so its own sync clients stop with an error).
  * Its own ops read `noted.toml` or the workflow before they change it and fail on schema 2
    bytes (the schema message, or the workflow parser's refusal of ids), and its strict checks
    refuse to write a schema 2 `noted.toml`, a workflow with stage ids or an item with a note
    of several lines.
  * But it checks only the bytes it is given, never those they replace (`store/mod.rs`
    `validate`). So a retained v1.1 **server** writes a `PUT /api/v1/docs` of valid v1.1 bytes
    at the current hash, which its own GET gives (any client with a token can send it): a
    schema 1 `noted.toml` with the same store id replaces the schema 2 one, and the label
    tables and the columns are gone and the schema is 1 again; a workflow without ids or
    `needs` replaces one that had them. That is a loss of data, not a diagnostic. What remains
    is on devices that have not synced since (their copies, bases and conflict copies). A
    v1.2 client then stops at the install with `SchemaDown` and keeps its own copy; a v1.2
    binary over the server's store finds it inconsistent where items still need schema 2
    (`noted doctor --fix` raises it again); the lost tables and stage ids are written again
    by hand or copied from a device that still has them.
  * It can still change other items through its own ops. It keeps `rank`, `needs` and any
    other unknown key and writes them back. It can start a stage that waits (it knows no
    lock) and delete a stage that others need (leaving a dangling need); each is a
    diagnostic of §4.2: readable, shown, listed by doctor and repairable. It can change tags,
    so labels, without a `labels` event; nothing detects that afterwards: the labels are
    right and the activity timeline lacks the entry.

  Hence the **upgrade rule** (D37, Q10): stop every v1.1 process on a store, the server and
  every TUI included, before a v1.2 feature is first used in it. The rule is what prevents
  the loss above; nothing else does. The README carries the rule as a procedure,
  "Upgrading from v1.1": (1) update noted on the server and restart it; (2) update noted on
  every device and close any v1.1 TUI that is still open; (3) sync each device once; (4) then
  use the new features, starting with `noted board init` for the columns. It adds the note
  that v1.1 refuses `[ui] vim` in `.noted/local.toml` and the user config (§4.5). No fence
  against a running v1.1 process is built. Two things help a person follow the rule, and
  neither changes an op: `noted doctor` names the store's schema in its first line, and a CLI
  command after which the store's schema is 2 where it was 1 says so once on standard error
  (§6 "Schema notice"). The dashboard and the TUI say nothing extra.
* **Sync.** The client and the server both enforce the schema:
  * A v1.2 client sends `Noted-Schema: 2` (its `config::SCHEMA`) on every request to
    `/api/v1`, a clone included.
  * A v1.2 server whose `noted.toml` states 2 refuses a request that lacks the header or states
    less (the check is per request, inside the bearer guard so a bad token is a 401 first,
    before the handler touches the store; a malformed or repeated header counts as 1; a
    value at least the store's schema passes, §7.1):
    `400 {"error":{"code":"schema_required","message":"this store has schema 2; update noted to sync it"}}`.
    A v1.1 client reports it as a plain error and discards its checkpoint for a refused write,
    as for any 400. A v1.1 write that passed the check while a raise commits can still land;
    it has the effects of a v1.1 process above.
  * The client refuses, before any transfer, a remote whose `protocol` is not 1 or whose
    `schema` lies outside `MIN_SCHEMA ..= SCHEMA`, and a local store whose schema is above the
    remote's `max_schema` (`SyncError::Unsupported`; the message says to update the server).
    It also refuses, before any transfer, a local store that is inconsistent: while the local
    `noted.toml` states 1 it calls `Store::inconsistent_docs`, over every doc and not only those
    it would push, and stops with `SyncError::Inconsistent { path, server: false }` for the
    first, whose message says to run `noted doctor --fix`. Nothing is fetched, pushed or
    pulled, and the base and cursor do not change.
  * The other side is held by the install rules: a pulled or cloned doc that needs schema 2
    under a `noted.toml` that states 1 is refused (above), with the message that names the
    server's store. The client's `check_info` checks only what `Info` states (protocol, schema,
    `max_schema`, store id); it cannot see a doc. A server does not scan its store per request.
  * A push sends `noted.toml` before every blob, workflow, item and log, and a stale,
    refused or unanswered `noted.toml` push ends the round; a pull installs `noted.toml` before anything that needs it (§7.2).
  * A v1.2 server never raises the schema on its own: only an op does, from a page, or a
    pushed `noted.toml`.

  The version matrix (§11): a v1.1 client and a v1.2 server sync while the server's store is
  schema 1, and are refused once it is 2; a v1.2 client and a v1.1 server sync while the local
  store is schema 1, and the client refuses once it is 2, even when the server's store is
  still 1; a v1.2 client and server keep an untouched schema 1 store at schema 1.
* **Fixtures.** The fixtures of v1.1 stay schema 1 and are read unchanged; `tests/fixtures/
  store-v12` is a schema 2 store with labels, columns, ranks, `needs`, a cycle as a hand edit
  leaves it, a dangling need and notes of several lines (§11).
* **File resources (v1.3, D44).** v1.2 is not released, so schema 2 may still take the key `file`
  without a schema 3, and the existing rules carry the rest: (a) an op that writes a file
  resource into a schema 1 store raises `noted.toml` in the same batch, and a pulled or
  installed item with one under a schema 1 `noted.toml` is refused (above); `store-v12`
  contains none and does not change, and no fixture tree is added (a test makes its store with
  `ops::attach_file`, §11). (b) **A v1.1 binary** that is started on a store that holds one
  refuses it at open: `Store::open` parses `noted.toml` first, and v1.1's `StoreConfig::parse`
  refuses every `schema` but its own; v1.1's `parse_config` turns that into `StoreError::Schema`,
  which prints `the store has schema 2; this version of noted supports schema 1` (the text
  `schema 2 is not supported, this noted reads schema 1` is the inner config error that it
  replaces), as for any schema 2 content; nothing is read or written. Behind that
  gate: a v1.1 process that was started before the store was raised (the upgrade rule, Q10)
  meets the item with `file` and no `url`; v1.1's `read_resource` requires `url`, so the table
  is a `FormatError` and `Item::parse` fails for the **whole item**. The item is unreadable,
  never shown without the resource, and no op rewrites what it cannot read, so the reference is
  not dropped silently; a pull refuses it, and a v1.1 server answers a v1.2 client's PUT of it
  422 with the parse error (`api.rs` `validate` parses before it validates). This is read from
  the v1.1 source (`8816edc`); the run of §11 "Resources and files" (WP-146) confirms it and
  its report says what the binary printed. (c) **A
  pre-release v1.2 build** from before WP-146 reads the same item as unreadable, the first
  class of damage; such builds have no stores that matter. (d) **Merge** (§7.3) matches
  resources by `id`; `file` is a scalar like `url`, and `same_resource` compares it (WP-146). A
  whole-file edit (`ops::save_edited_item`, `noted edit`, the TUI's `$EDITOR`, a hand edit that
  sync then carries) can change a resource's kind or its hash, so the two sides need not agree
  on the kind. A merge whose result has both keys or neither is unmergeable (a conflict, as
  `merge/item.rs` makes of any item that `validate` refuses, and both copies are kept), never a
  silent choice. (e) **Sync** sends the bytes of a `file` before its description and
  the description before the item, exactly as for an `archive` (§7.1). A pull fetches the
  blob of every description it has under the eager policy (the default); under
  `[remote] blobs = "lazy"` a blob is fetched when it is opened, as an archive's is
  (`GET /blobs/{sha256}` and the TUI's `StoreJobs::open_blob`). (f) **Nothing removes a blob.** `remove_resource`, an
  item's deletion, `doctor` and sync leave the bytes in `blobs/`; no count of references
  exists across items and devices, and an unreferenced blob costs disk on every device and the
  server for good: deleting under `blobs/` by hand frees nothing for long (an eager sync fetches
  the blob again) and can stop a push (rule 3 of §4.2), so there is no way to reclaim it until a
  clean-up command exists (Q23).
* **Schema 3 and repositories (M12, D50; written by WP-170; no package edits this bullet).** The
  owner's answer to Q31 is that a new schema is fine when a present store is raised in place and
  loses nothing. **(a) Levels.** A doc has a *level*, 1, 2 or 3: `store::required_schema` returns
  it. Level 3 is exactly an item with a repository resource (`Item::needs_schema_3`: a resource that
  has `git`, §4.2; a `git_ref` or `git_pin` with no `git` is an unknown key and not level 3); nothing else is level 3, and no other rule of level 2
  changes. A doc *needs schema N* when its level is N or more. Every rule above that raises,
  checks or refuses by "schema 2" is a rule by level: an op that writes a doc raises
  `noted.toml` in the same batch to the highest level of any doc of the batch, when that is
  above the store's (`ops::schema::raise`; never down); `Store::inconsistent_docs` runs while
  `noted.toml` states less than `SCHEMA` and compares levels; `noted doctor` says `PATH needs
  schema 3 and noted.toml says 2` and `doctor --fix` raises to the highest level any doc needs;
  `StoreError::NeedsSchema` and `SyncError::Inconsistent` name the level; the install rules
  refuse a doc whose level is above the `noted.toml` they check against (an item with a
  repository under `schema = 1` or `2` is refused where it is installed, a clone included).
  **(b) Migration is one number.** A store that never gets a repository stays at 1 or 2, and
  every build, old or new, keeps working on it: opening, reading, syncing, rendering a page and
  `doctor` without `--fix` raise nothing. The first repository (`noted repo add`, the TUI's or
  the browser's Add) writes the item and `noted.toml` with `schema = 3` **in one batch**; every
  other byte of every file stays and nothing is converted or lost. A new store is still schema 1
  (`Store::init` and `StoreConfig::new` keep the v1.1 bytes). There is **no downgrade command**:
  a store with no repository left can be lowered by hand (`schema = 2` in `noted.toml`), which
  `doctor` accepts as consistent and the design does not promise. The CLI's schema notice
  (§6) prints `noted: the store is now schema 3; versions of noted before this one can no
  longer open it` once for the command that raised it. **(c) What a build before M12 does**
  (read from the code of `main` at `bcb8cb4`, and where the older build is v1.1 from `8816edc`,
  from that source; the run of the compatibility case, `NOTED_V12`, `#[ignore]`, WP-173,
  says what the binary printed, or that it could not be run):

  | Situation | What happens |
  |---|---|
  | An older build **opens** a store at 3 | `Store::open` parses `noted.toml` first; `parse_config` gives `StoreError::Schema { found: 3 }`, printed `the store has schema 3; this version of noted supports schemas 1 and 2` (`store/mod.rs:142`; a v1.1 build says `supports schema 1`). Nothing is read or written; every command refuses, `noted serve` too. |
  | An older **client** syncs with an M12 server whose store is 3 | every `/api/v1` request carries `Noted-Schema` (`remote.rs:156`), and the server's `require_schema` (`api.rs:25-59`; `/info` is under it, `app.rs:467,548`) answers a value below the store's with `400 schema_required` before anything else: the client prints `the server answered 400: this store has schema 3; update noted to sync it` and has transferred nothing, so its cursor and base do not move. (A client of v1.1 sends no header, counts as 1, and gets the same answer.) |
  | An **M12 client** whose store is 3 syncs with an **older server** | `check_capacity` against `Info.max_schema` (an older server's is 2; one that sends none counts as 1): `the local store has schema 3; the server supports up to 2; update the server`, before any transfer. |
  | An M12 client at schema 2 with an older server at 2 | syncs as today; it stops syncing exactly when a repository is first added on its side. |
  | An older process that **was already running** when an M12 build raised the store | **nothing fences it** (as for Q10): it checked the schema at its start. It reads an item with a repository as unreadable (`read_resource` requires `url` unless `file` is present: `missing resources[0].url`, `item.rs:743`; the item is the first class of damage, never shown without the resource, never rewritten, a pull refuses it, and a server answers a PUT of it 422), and it can still write other schema 2 files that are valid for it. It cannot write a repository, and nothing is lost. |

  **(d) The rule is an order, for people, and nothing fences it:** every `noted serve` and every
  device that syncs with it runs an M12 build, and every older `noted` process on the store is
  stopped, before the first repository is added. The README states it as "Upgrading to schema 3"
  (WP-179) and the message that hands the owner the first preview that can add a repository
  repeats it; `docs/work/repositories.md` §13 has the three sentences. If the order is broken the
  failures are plain refusals that lose nothing. **(e) Why schema 3 and not schema 2 content with
  an order** (the M11 plan, which was not built): an older build would **open** such a store and
  meet one item it cannot read, and `noted-sync` turns the server's 422 for that item into the
  error of the whole round (`push` in `engine.rs`), so every later item waits, in every round,
  with three builds in three half states, until the repository is removed; a schema refuses
  once, before anything is read or written. **(f) Merge** (§7.3) matches resources by `id` and
  merges the triple `(git, git_ref, git_pin)` as one value; a whole-file edit can change a
  resource's kind, and a merge whose result has two of `url`, `file` and `git`, or none, is
  unmergeable (both copies are kept), never a silent choice. **(g) Sync** sends nothing but the
  item: a repository has no blob (the blob collection reads only `archive` and `file`), and
  **the clone is never synced and sync never runs `git`**. **(h)** `ops::set_archive` and
  `noted archive` refuse and skip a repository as they do a file; `noted doctor` lists a stored
  address, reference or pin that fails its check as a diagnostic of the second class (§4.2 rule
  3). **(i) Fixtures:** `store-basic`, `store-damaged` and `store-v12` do not change and hold no
  repository; a test makes one with `ops::add_repository` on a copy.
---------------------------------------------------------------------------------------------------

## 5. Interfaces

Frozen as of WP-00. The blocks below show the public items of each module as they are declared
in the code: real signatures, bodies left out. How to read them:

**Changed:** CONF-5 aligns the interface descriptions with the declarations at
`3f505320a86d056ee7740537725badc2068596ca`.

* `Debug` and `Clone` are common on data types; consult the type declaration for its traits. Plain data types
  also derive `PartialEq` (and `Eq` when they hold no `toml::Table`); the small `Copy` enums and
  value types derive `Hash`; the types that are written as JSON or TOML derive `Serialize` and
  `Deserialize`. Error types derive `thiserror::Error`.
* The four value types (`ItemId`, `PosKey`, `Hash`, `DocPath`) implement `Display`, `FromStr`,
  `TryFrom<String>` and `From<T> for String`; serde reads and writes the string form.
* The module that holds an item is named in a comment; the file is `src/<module>.rs` (§3).
  The public interfaces below use module paths; implementation modules, including the ops
  submodules and `merge::{needs,config,stage_order}`, are private. Each crate root also re-exports its main items (the `pub use` lines
  of its `lib.rs`): `noted-core` the types of the value, model, store, index and merge modules
  (`noted_core::Item`, `noted_core::Store`), `noted-sync` everything of §5.5 but the `state`
  module (`noted_sync::sync`), the other crates what a caller outside the crate needs. `ops`,
  `proto`, `events`, `config`, `frontmatter` and `limits` are used by module path
  (`noted_core::ops::create_item`).
* The handlers of the API (`api.rs`) and of the pages are shown with the types of their
  extractors, without the parameter patterns.
* A work package fills in bodies. It may add private items and `pub(crate)` helpers freely. A
  new public item, or a change to one shown here, is a change of this section.

### 5.1 `noted-core`: values

```rust
// id.rs
pub struct ItemId(/* ulid::Ulid */);      // Copy, Ord = creation order
pub struct IdError(pub String);           // the rejected text
impl ItemId {
    pub fn generate() -> ItemId;                                    // current time, fresh random bits
    pub fn from_parts(timestamp_ms: u64, random: u128) -> ItemId;   // for tests and fixed ids
    pub fn timestamp_ms(&self) -> u64;
}
// Display: 26 chars of Crockford base32, upper case. FromStr accepts exactly that form.
pub fn short_id() -> String;              // 6 chars [a-z0-9], random; for stages and resources
pub fn is_short_id(s: &str) -> bool;

// position.rs
pub struct PosKey(/* String */);          // non-empty, chars 0-9 A-Z a-z; Ord = byte order
pub struct PosKeyError(pub String);
impl PosKey {
    pub fn between(a: Option<&PosKey>, b: Option<&PosKey>) -> PosKey;   // requires a < b when both given
    pub fn as_str(&self) -> &str;
}
// Strictly between the supplied bounds when a nonempty key not ending in '0' fits.
// Otherwise (including unordered bounds) append 'U' to the lower bound, or return "U"
// without a lower bound. For example, between(A, A0) == AU; placement handles this in §5.4.
// between(None, None) == "U". FromStr accepts any non-empty string of the alphabet, also one
// that ends in '0' (D21).

// hash.rs
pub struct Hash(/* [u8; 32] */);          // Copy, Ord. Display / FromStr: exactly 64 lower-case hex digits
pub struct HashError(pub String);
impl Hash {
    pub fn of(bytes: &[u8]) -> Hash;
    pub fn from_bytes(bytes: [u8; 32]) -> Hash;
    pub fn as_bytes(&self) -> &[u8; 32];
}
pub struct Hasher(/* sha2::Sha256 */);    // Default; for bytes that arrive in pieces
impl Hasher {
    pub fn new() -> Hasher;
    pub fn update(&mut self, bytes: &[u8]);
    pub fn finish(self) -> Hash;
}

// path.rs
pub struct DocPath(/* String */);         // validated, '/'-separated (§4.1); Ord; usable as a JSON map key
pub enum DocKind { Config, Workflow, Item, Events, BlobMeta }           // Copy
pub struct PathError { pub input: String, pub reason: String }
impl DocPath {
    pub fn parse(s: &str) -> Result<DocPath, PathError>;   // exactly the synced shapes of §4.1
    pub fn kind(&self) -> DocKind;
    pub fn config() -> DocPath;                                         // noted.toml
    pub fn item(id: &ItemId) -> DocPath;                                // items/<id>.md
    pub fn events(id: &ItemId) -> DocPath;                              // items/<id>.events.jsonl
    pub fn workflow(slug: &str) -> Result<DocPath, PathError>;          // workflows/<slug>.toml
    pub fn blob_meta(h: &Hash) -> DocPath;                              // blobs/<aa>/<sha256>.json
    pub fn as_str(&self) -> &str;
    pub fn item_id(&self) -> Option<ItemId>;               // of an Item or Events path
    pub fn workflow_slug(&self) -> Option<&str>;
    pub fn blob_hash(&self) -> Option<Hash>;
}
pub fn is_slug(s: &str) -> bool;          // ^[a-z0-9]+(?:-[a-z0-9]+)*$

// limits.rs: the bounds of D22 and every other fixed number, as `pub const`s. Front ends take
// their limits from here and define none of their own.
//   MAX_DOC_BYTES (1 MiB), MAX_BLOB_BYTES (64 MiB), MAX_CHANGE_PAGE (1000), MAX_FORM_BYTES,
//   ARCHIVE_MAX_BYTES (50 MiB), ARCHIVE_MAX_ASSET_BYTES (5 MiB), ARCHIVE_PREVIEW_BYTES (32 KiB), ARCHIVE_TIMEOUT (30 s),
//   MAX_REDIRECTS (5), MAX_SYNC_ROUNDS (5), AUTO_SYNC_IDLE (10 s), AUTO_SYNC_INTERVAL (5 min),
//   MAX_TITLE_CHARS (200), MAX_STAGE_NAME_CHARS (200), MAX_TAG_CHARS (32), SHORT_ID_LEN (6),
//   MIN_REF_PREFIX (6), RECONCILE_DEBOUNCE (200 ms), SESSION_LIFETIME (30 days),
//   LOGIN_MAX_FAILURES (10), LOGIN_LOCK (15 min), LOGIN_MAX_CONCURRENT (2),
//   SHUTDOWN_GRACE (8 s), SSE_KEEP_ALIVE (15 s)
// v1.2: MAX_LABELS (64), MAX_BOARD_COLUMNS (16), MAX_STAGE_NEEDS (32),
//   MAX_LABEL_DESCRIPTION_CHARS (200), HIGHLIGHT_MAX_BYTES (128 KiB of code per page or per
//   editor draw), HIGHLIGHT_PAGE_TIME (250 ms per rendered page or preview),
//   HIGHLIGHT_MAX_LINE_BYTES (4 KiB), HIGHLIGHT_STEP_TIME (8 ms of editor highlighting per
//   draw), EDITOR_HISTORY_STEPS (1000 undo steps), EDITOR_HISTORY_BYTES (4 MiB of text
//   held for undo; the oldest steps go first), BOARD_COLUMN_CARDS (50 cards drawn per half of a
//   column, open and closed each, on the dashboard's board), GRAPH_MAX_NODES (200 nodes of all
//   kinds in a drawn tracker), GRAPH_MAX_CHILDREN (8 individual child links, §4.3; usize),
//   MAX_PLAN_ATTEMPTS (5 plans of one op whose journal head moved
//   while it planned: `move_card`, the bulk ops and `raise_schema`, §5.4)
// v1.3 (D44): MAX_FILE_NAME_BYTES (120; usize), MAX_FILE_EXT_BYTES (16; usize) and
//   FILE_HEAD_BYTES (8 KiB; usize: what `media_type_for` and the magic-byte check read, §4.6)
// M12 (D48 to D52; the M11 plan's three constants were never built): MAX_GIT_ADDRESS_BYTES
//   (512; usize) and MAX_GIT_REF_BYTES (200; usize), the bounds of a stored address and reference
//   (§4.2); GIT_CLONE_TIMEOUT (30 min), GIT_FETCH_TIMEOUT (10 min), GIT_LOCAL_TIMEOUT (30 s),
//   GIT_STOP_GRACE (3 s) and GIT_POLL (100 ms), all `Duration`: the limits of a `git` child
//   (§5.8); GIT_MAX_OUTPUT_BYTES (256 KiB; usize) kept of one call's output; GIT_MESSAGE_LINES
//   (12; usize) lines of git's text in an error; CLONE_MAX_BYTES (2 GiB; u64) at which a
//   running clone is stopped and CLONE_MIN_FREE_BYTES (512 MiB; u64) needed to start one;
//   CLONE_MAX_SIZE_CEILING (64 GiB; u64) that `--max-size` may raise that size to
```

### 5.2 `noted-core`: model

```rust
// item.rs
pub enum Kind { Note, Todo }              // Copy, Default = Note; serde: "note" | "todo"
pub struct Item {                         // PartialEq
    pub id: ItemId, pub kind: Kind, pub title: String,
    pub parent: Option<ItemId>, pub position: PosKey, pub tags: Vec<String>,
    pub created: jiff::Timestamp, pub updated: jiff::Timestamp,
    pub todo: Option<Todo>, pub resources: Vec<Resource>,
    pub extra: toml::Table,               // unknown top-level keys
    pub body: String,
}
pub struct Resource {                     // PartialEq
    pub id: String, pub url: String, pub title: Option<String>, pub note: Option<String>,
    pub file: Option<Hash>,               // v1.3 (D44): a file resource; `url` is then "" (the reader sets it so)
    pub git: Option<String>,              // M12 (D48): a repository's address as typed; `url` is then "" (the reader sets it so)
    pub git_ref: Option<String>,          // M12: the branch or tag it follows; None: the default branch
    pub git_pin: Option<String>,          // M12: the commit it is pinned to (40 or 64 lower-case hex); None: not pinned
    pub archive: Option<Hash>,            // stored as "sha256:<64 hex>"
    pub archived_at: Option<jiff::Timestamp>,
    pub extra: toml::Table,               // unknown keys of this [[resources]] table
}
pub struct Problem { pub key: String, pub message: String }   // Display: "<key>: <message>"; serde
pub enum FormatError {                    // PartialEq, Eq
    NotUtf8,
    NoFrontMatter,                        // the file does not start with a `+++` line
    Unterminated,                         // no closing `+++` line
    Toml { message: String, line: Option<usize> },   // line: 1-based line of the file
    Field { key: String, reason: String },           // a key is missing, has the wrong type or (workflow, config) is unknown
}
impl Item {
    pub fn parse(bytes: &[u8]) -> Result<Item, FormatError>;   // tolerant (D21)
    pub fn to_bytes(&self) -> Vec<u8>;                         // canonical; round-trip domain in §4.2
    pub fn normalize(&mut self);                               // sort/dedupe tags, derive state, truncate timestamp fractions
    pub fn validate(&self) -> Vec<Problem>;                    // every broken rule of the §4.2 table
    pub fn resource(&self, id: &str) -> Option<&Resource>;
}
pub fn is_tag(s: &str) -> bool;           // ^[a-z0-9][a-z0-9_-]{0,31}$

// frontmatter.rs
pub const FENCE: &str = "+++";
pub fn split(text: &str) -> Result<(&str, &str), FormatError>;   // (front matter, body)
pub fn join(front: &str, body: &str) -> String;

// todo.rs
pub enum TodoState { Open, Done, Cancelled }                             // Copy; serde snake_case
pub enum StageStatus { NotStarted, InProgress, Blocked, Done, Skipped }  // Copy, Default = NotStarted
pub struct Stage {                        // PartialEq
    pub id: String, pub name: String, pub status: StageStatus,
    pub note: Option<String>, pub updated: Option<jiff::Timestamp>,
    pub extra: toml::Table,
}
pub struct Todo {                         // PartialEq
    pub workflow: Option<String>, pub state: TodoState,
    pub due: Option<jiff::civil::Date>, pub stages: Vec<Stage>,
    pub extra: toml::Table,
}
pub struct Progress { pub done: u32, pub total: u32, pub in_progress: u32, pub blocked: u32 }  // Copy, Default, serde
impl TodoState   { pub fn as_str(&self) -> &'static str; }               // also Display
impl StageStatus {
    pub const ALL: [StageStatus; 5];                                      // in the order above
    pub fn as_str(&self) -> &'static str;                                 // also Display
    pub fn is_finished(&self) -> bool;                                    // Done or Skipped
}
impl Stage { pub fn new(name: &str) -> Stage; }                           // fresh id, not started
impl Todo {
    pub fn new(workflow: Option<String>, stages: Vec<Stage>) -> Todo;     // state derived
    pub fn progress(&self) -> Progress;
    pub fn derived_state(&self) -> TodoState;                             // §4.3
    pub fn is_active(&self) -> bool;
    pub fn is_blocked(&self) -> bool;
    pub fn next_stage(&self) -> Option<&Stage>;                           // first stage that is not finished
    pub fn stage(&self, id: &str) -> Option<&Stage>;
}
impl Progress { pub fn add(&mut self, other: Progress); pub fn is_empty(&self) -> bool; }

// workflow.rs
pub const SIMPLE: &str = "simple";        // slug of the workflow that `init` writes
pub struct StageDef { pub name: String, pub description: Option<String> }
pub struct Workflow { pub name: String, pub description: Option<String>, pub stages: Vec<StageDef> }
impl Workflow {
    pub fn parse(bytes: &[u8]) -> Result<Workflow, FormatError>;         // unknown keys are errors
    pub fn to_bytes(&self) -> Vec<u8>;
    pub fn simple() -> Workflow;                                          // one stage named "Done"
    pub fn instantiate(&self) -> Vec<Stage>;                              // fresh ids, all not_started
}

// events.rs (§4.6)
pub type EventId = ItemId;
pub struct Event { pub id: EventId, pub at: jiff::Timestamp, pub actor: String, pub kind: EventKind }
pub enum EventKind {                      // serde: tag "type", snake_case
    Created,
    Stage { stage: String, from: StageStatus, to: StageStatus },
    State { from: TodoState, to: TodoState },
    Moved { parent: Option<ItemId> },
    Archived { resource: String },
    Comment { text: String },
}
impl Event {
    pub fn new(kind: EventKind, actor: &str) -> Event;                    // fresh id, current time
    pub fn to_line(&self) -> String;                                      // one JSON line with its newline
}
pub fn parse(bytes: &[u8]) -> Vec<Event>;                                 // skips what it cannot read
pub fn append(existing: &[u8], event: &Event) -> Vec<u8>;

// config.rs (§4.5)
pub const SCHEMA: u32 = 1;
pub const STATE_DIR: &str = ".noted";
pub const ENV_STORE: &str = "NOTED_STORE";
pub const ENV_CONFIG: &str = "NOTED_CONFIG";
pub struct StoreConfig { pub schema: u32, pub id: ItemId, pub name: String,
                         pub todo: TodoConfig, pub archive: ArchiveConfig }       // noted.toml
pub struct TodoConfig { pub default_workflow: String }
pub struct ArchiveConfig { pub max_bytes: u64, pub command: Vec<String> }
pub struct LocalConfig { pub device: String, pub remote: Option<RemoteConfig>, pub ui: UiConfig }  // .noted/local.toml
pub struct RemoteConfig { pub url: String, pub auto_sync: bool, pub interval: Duration, pub blobs: BlobPolicy }
pub enum BlobPolicy { Eager, Lazy }       // Copy, Default = Eager; serde snake_case
pub struct UiConfig { pub ascii: Option<bool> }
pub struct UserConfig { pub default_store: Option<PathBuf>, pub ui: UiConfig }    // <config dir>/noted/config.toml
pub enum ConfigError {                    // not Clone
    Io { path: PathBuf, source: std::io::Error },
    Format { path: PathBuf, source: FormatError },
    NoStore,
}
impl StoreConfig {
    pub fn new(id: ItemId, name: &str) -> StoreConfig;
    pub fn parse(bytes: &[u8]) -> Result<StoreConfig, FormatError>;
    pub fn to_bytes(&self) -> Vec<u8>;
}
impl LocalConfig {
    pub fn new(device: &str) -> LocalConfig;
    pub fn parse(bytes: &[u8]) -> Result<LocalConfig, FormatError>;
    pub fn to_bytes(&self) -> Vec<u8>;
    pub fn load(store_dir: &Path) -> Result<LocalConfig, ConfigError>;
    pub fn save(&self, store_dir: &Path) -> Result<(), ConfigError>;
}
impl UserConfig {
    pub fn parse(bytes: &[u8]) -> Result<UserConfig, FormatError>;
    pub fn default_path() -> Option<PathBuf>;
    pub fn load() -> Result<UserConfig, ConfigError>;                     // a missing file gives the defaults
}
pub fn find_store(start: &Path) -> Option<PathBuf>;                       // nearest ancestor with a noted.toml
pub fn discover_store(flag: Option<&Path>, env: Option<&Path>, cwd: &Path, user: &UserConfig)
    -> Result<PathBuf, ConfigError>;                                      // the order of §4.5
pub fn resolve_ascii(flag: bool, local: &LocalConfig, user: &UserConfig) -> bool;
pub fn default_device() -> String;        // the host name, reduced to [a-z0-9-]
pub fn os_user() -> String;               // reduced to [a-z0-9_-]; "user" when unknown
pub fn actor(device: &str) -> String;     // "<OS user>@<device>"
```

`Item`, `Todo`, `Stage` and `Resource` have no serde derives: `Item::parse` and `Item::to_bytes`
are the only way in and out, so that the canonical form of §4.2 has one writer.

**v1.2 (WP-101a declares these; D27–D31, D33, D37, D38).** Changed and new items of the model. A field
added to a struct is shown with the struct's other fields left out (`..`).

```rust
// todo.rs
pub struct Stage { .., pub needs: Vec<String>, .. }       // after `status`; as read (order and repeats
                                                          // kept for diagnose), written sorted and
                                                          // without repeats (§4.2)
pub struct Todo  { .., pub rank: Option<PosKey>, .. }     // after `due` (D31)
impl Todo {
    pub fn next_stage(&self) -> Option<&Stage>;           // changed: skips waiting stages (§4.3)
    pub fn is_waiting(&self, stage: &str) -> bool;        // = !graph::waiting_for(..).is_empty()
}
impl Item {
    pub fn needs_schema_2(&self) -> bool;                 // a stage with needs, a note with a line break (§4.7); v1.3: a file
    pub fn needs_schema_3(&self) -> bool;                 // M12 (D50): a resource with `git` (R170-9: `git_ref` or `git_pin` alone do not count)
}
pub enum ResourceKind { Link, File, Repository }          // M12; Copy
impl Resource {                           // M12 (D48): the one place that tells the kinds apart
    pub fn kind(&self) -> ResourceKind;                   // file, else repository (`git` present), else link (§4.2 rule 1)
    pub fn repository(&self) -> Option<Repository<'_>>;   // Some when `git` is set (repository.rs, §5.4)
}
// `Stage::note` keeps its type; it is Markdown and may have several lines (D30).
// `Item::normalize` also sorts and dedupes every `needs`, removes the final line breaks of
// every stage and resource note and drops a note that is empty or only white space.
// `Item::validate` reports what it reported in v1.1 except a note of several lines; it does
// not report the `needs` diagnostics of §4.2 (they are `graph::diagnose`'s).

// graph.rs (D29, D33, D38): pure, no store. A stage id that several stages carry (a hand edit that
// `validate` reports) names the first of them in list order.
pub fn effective_needs<'a>(todo: &'a Todo, stage: &str) -> Vec<&'a str>;   // §4.3, in list order
pub fn waiting_for<'a>(todo: &'a Todo, stage: &str) -> Vec<&'a Stage>;     // unfinished effective needs and,
                                                                           // for a stage in a cycle group, the
                                                                           // rest of the group; list order
pub fn cycle_groups(todo: &Todo) -> Vec<Vec<usize>>;      // §4.3: each group's stage indexes in list order;
                                                          // groups by first member; linear in stages + needs
pub enum Diagnostic {                                     // §4.2 class 2; stage ids as in the file
    DanglingNeed { stage: String, need: String }, SelfNeed { stage: String },
    RepeatedNeed { stage: String, need: String }, TooManyNeeds { stage: String, count: usize },
    Cycle { stages: Vec<String> },                        // one per cycle group, ids in list order
    StartedWhileWaiting { stage: String },                // a status other than not_started while waiting
}
pub fn diagnose(todo: &Todo) -> Vec<Diagnostic>;          // in list order of the stage, groups last
pub enum Refusal {                                        // why `check_change` refuses (§4.3 "The lock")
    Waiting { stage: String, waits_for: Vec<String> },    // ids of the unfinished needs, list order
    UnknownNeed { stage: String, need: String },          // names no stage, or the stage itself
    TooManyNeeds { stage: String },
    Cycle { stages: Vec<String> },                        // the witness below
}
pub fn check_change(old: Option<&Todo>, new: &Todo) -> Result<(), Refusal>;   // old None = a new todo;
                                                          // compares by stage id; first refusal in list order
// The cycle witness: for the first new need, in list order of the needing stage S and then
// of the needed stage T, that closes a cycle, the ids of S and of the shortest chain of needs
// from T back to S, found breadth first with needs taken in list order.
// Bounded view of the existing index, shared by both renderers. No store I/O.
pub struct TrackerLinks<'a> { pub parent: Option<&'a Entry>, pub children: Vec<&'a Entry>, pub child_count: usize }
pub fn tracker_links<'a>(index: &'a Index, item: &ItemId) -> TrackerLinks<'a>; // §4.3; count includes hidden todos
pub struct Layout { pub layers: Vec<Vec<Node>>, pub edges: Vec<Edge>, pub link_edges: Vec<(Node, Node)> }
pub enum Node { Stage(usize), Bend(usize), Child(usize), MoreChildren(usize), Here, Parent }
// Copy; stage index, edge index, visible child index, hidden count, current todo, direct parent.
// link_edges are directed (from, to); locate either endpoint by its Node in layers.
// Only `edges` refers to stage prerequisites. `position(stage)` remains stage-specific.
pub struct Edge {
    pub from: usize, pub to: usize,                       // stage indexes: `from` is needed by `to`
    pub bends: Vec<(usize, usize)>,                       // (layer, row) of each Bend, in layer order
    pub broken: bool,                                     // set aside to break a cycle; no bends
}
impl Layout { pub fn position(&self, stage: usize) -> Option<(usize, usize)>; }   // (layer, row); None
                                                          // for an index that is not a stage
pub fn layout(stages: &[Stage], has_parent: bool, child_count: usize) -> Option<Layout>; // total child todos
                                                          // pure; §4.3; None over GRAPH_MAX_NODES, decided
                                                          // before the nodes are allocated

// workflow.rs
pub struct StageDef { pub id: Option<String>, pub name: String,
                      pub needs: Vec<String>, pub description: Option<String> }   // §4.4
impl Workflow { pub fn needs_schema_2(&self) -> bool; }  // a stage with an id or needs (§4.7); contents
                                                          // only: `needs = []` is required_schema's
// `Workflow::parse` checks the rules of §4.4; `instantiate` maps `needs` to the fresh ids and
// copies `description` into `note`.

// events.rs (§4.6)
pub enum EventKind { .., Labels { added: Vec<String>, removed: Vec<String> } }   // after Comment;
                                                          // serde "labels"; both sorted; `parse` skips a
                                                          // record with both empty

// label.rs (D27)
pub struct Color(/* [u8; 3] */);          // Copy, Eq, Hash; Display "#rrggbb" lower case; FromStr "#" + 6 hex, any case
pub struct ColorError(pub String);
pub enum Ink { Black, White }             // Copy; the text colour on a label
impl Color {
    pub fn rgb(&self) -> [u8; 3];
    pub fn luminance(&self) -> f64;       // WCAG 2 relative luminance
    pub fn contrast(&self, other: Color) -> f64;          // WCAG ratio, 1.0 ..= 21.0
    pub fn ink(&self) -> Ink;             // the higher contrast against this colour; a tie gives Black
}
pub struct LabelDef { pub color: Option<Color>, pub description: Option<String> }   // None: drawn neutral
pub struct BoardConfig { pub columns: Vec<String> }       // Default: no columns
pub const DEFAULT_COLUMNS: [&str; 4] = ["todo", "doing", "blocked", "done"];
pub fn default_labels() -> Vec<(String, LabelDef)>;       // the four definitions of §4.5, by name

// config.rs
pub const SCHEMA: u32 = 2;                // was 1; WP-101a leaves it at 1, WP-102a raises it
                                          // together with every use (§4.7, §7.2 step 1)
pub const MIN_SCHEMA: u32 = 1;            // the oldest schema this binary reads
pub struct StoreConfig { .., pub board: BoardConfig,
                         pub labels: std::collections::BTreeMap<String, LabelDef> }
pub struct UiConfig { pub ascii: Option<bool>, pub vim: Option<bool> }
impl StoreConfig {
    pub fn new(id: ItemId, name: &str) -> StoreConfig;    // unchanged: schema 1, no labels, no columns (§4.7)
    pub fn needs_schema_2(&self) -> bool;                 // holds labels or columns (§4.7); contents only:
                                                          // an empty [board] or [labels] is required_schema's
}
pub fn resolve_vim(local: &LocalConfig, user: &UserConfig) -> bool;      // §4.5 order; default true
// `StoreError::Schema { found }` is now raised for a schema outside MIN_SCHEMA ..= SCHEMA; its
// message names both ends: "the store has schema 3; this version of noted supports schemas 1 and 2".
// `parse_config` in store/mod.rs makes that a range check (v1.1 compared with SCHEMA).
```

### 5.3 `noted-core`: store

```rust
// store/mod.rs
pub const ACTOR_FS: &str = "fs";          // actor of changes found on disk by reconcile
pub enum Expect { Any, Absent, Hash(Hash) }                               // Copy
pub struct BatchDoc { pub path: DocPath, pub expected: Option<Hash>, pub action: BatchAction }
pub enum BatchAction { Check, Write(Vec<u8>), Delete }
pub struct Change { pub seq: u64, pub path: DocPath, pub hash: Option<Hash>,   // hash None = deleted
                    pub at: jiff::Timestamp, pub actor: String }               // serde: a journal line (§4.6)
pub struct ChangePage { pub seq: u64, pub more: bool, pub changes: Vec<Change> }   // serde
pub enum StoreError {                     // not Clone
    Stale { path: DocPath, current: Option<Hash> },    // `expect` does not hold; current None = absent
    Invalid { path: DocPath, reason: String },         // the bytes are not valid for the doc's kind
    TooLarge { limit: u64 },
    BlobMismatch { expected: Hash, found: Hash },      // a blob does not have the hash it was announced with
    NotAStore(PathBuf),
    Schema { found: u32 },                             // noted.toml has a schema this binary does not know
    // v1.2 (§4.7 "Install rules"); both are refused before anything changes:
    NeedsSchema { path: DocPath, needs: u32, states: u32 },   // PATH needs schema `needs` and noted.toml states less
                                                       // M12 (D50): `needs` and `states` are new; the message
                                                       // `PATH needs schema 2 and noted.toml states 1` is the
                                                       // same bytes for a level 2 doc, so no test of text changes
    SchemaDown { from: u32, to: u32 },                 // a noted.toml that would lower the schema
    Io(std::io::Error),                                // #[from]
}
pub fn required_schema(path: &DocPath, bytes: &[u8]) -> u32;   // v1.2: 2 when the doc parses and needs
                                                               // schema 2 (§4.7), else 1; M12 (D50): the
                                                               // level, 1, 2 or 3 (3: an item with a
                                                               // repository); never fails;
                                                               // the byte classifier: for noted.toml and
                                                               // a workflow also a v1.2 key or table
                                                               // present in the parsed TOML, empty too

pub struct Store { /* Arc */ }            // Send + Sync; cheap to clone
impl Store {
    pub fn init(dir: &Path, name: &str) -> Result<Store, StoreError>;
    pub fn open(dir: &Path) -> Result<Store, StoreError>;      // runs reconcile()
    pub fn open_for_preview(dir: &Path) -> Result<Store, StoreError>;
    pub fn preview_snapshot(&self) -> Result<PreviewSnapshot, StoreError>;
    pub fn discover(start: &Path) -> Option<PathBuf>;          // = config::find_store
    pub fn dir(&self) -> &Path;
    pub fn state_dir(&self) -> PathBuf;                        // <store>/.noted
    pub fn config(&self) -> Result<StoreConfig, StoreError>;
    pub fn read(&self, path: &DocPath) -> Result<Option<(Vec<u8>, Hash)>, StoreError>;
    pub fn visit_items(&self, visit: impl FnMut(DocPath, Result<(Vec<u8>, Hash), StoreError>) -> Result<(), StoreError>) -> Result<(), StoreError>;
    pub fn write(&self, path: &DocPath, bytes: &[u8], expect: Expect, actor: &str) -> Result<Change, StoreError>;
    pub fn delete(&self, path: &DocPath, expect: Expect, actor: &str) -> Result<Change, StoreError>;
    // **Changed:** SYNC-1: rename slot held under the sync lock (§7.2).
    pub fn pull_stage(&self) -> PathBuf;
    pub fn pull_receipt(&self) -> PathBuf;
    pub fn install_pull(&self, path: &DocPath, result: Option<Hash>, expect: Expect, actor: &str) -> Result<Change, StoreError>;
    pub fn plan_head(&self) -> Result<u64, StoreError>;
    pub fn apply_batch(&self, expected_head: Option<u64>, docs: &[BatchDoc], actor: &str)
        -> Result<Option<Vec<Change>>, StoreError>;
    pub fn list(&self) -> Result<Vec<(DocPath, Hash)>, StoreError>;         // ordered by path
    pub fn inconsistent_docs(&self) -> Result<Vec<(DocPath, Hash)>, StoreError>;
                                                // v1.2: every doc, noted.toml included, that needs a schema
                                                // above the one noted.toml states, with the hash read; by
                                                // path; empty for a schema 2 store (§4.7 "Consistent")
                                                // (**M12:** empty for a store at `SCHEMA`, 3; at 2 it still
                                                // scans, for a doc of level 3)
    pub fn inconsistent_levels(&self) -> Result<Vec<(DocPath, Hash, u32)>, StoreError>;
                                                // M12 (WP-171): the same docs, in the same order, with the
                                                // level each needs (`required_schema`: 2 or 3);
                                                // `inconsistent_docs` is this without the level. Sync and
                                                // `doctor` print the level, and neither can read it from
                                                // the hash
    pub fn head_seq(&self) -> u64;                                          // 0 for an empty journal
    pub fn changes_since(&self, seq: u64, limit: usize) -> Result<ChangePage, StoreError>;
    pub fn feed_info(&self) -> Result<(StoreConfig, u64), StoreError>;
    pub fn feed_changes(&self, since: u64, limit: usize) -> Result<ChangePage, StoreError>;
    pub fn reconcile(&self) -> Result<Vec<Change>, StoreError>;
    pub fn subscribe(&self) -> std::sync::mpsc::Receiver<Change>;   // changes by this and other processes
    pub fn put_blob(&self, bytes: &[u8]) -> Result<Hash, StoreError>;
    pub fn blob_writer(&self) -> Result<BlobWriter, StoreError>;    // a blob that arrives in pieces
    pub fn has_blob(&self, h: &Hash) -> bool;
    pub fn open_blob(&self, h: &Hash) -> Result<Option<std::fs::File>, StoreError>;
    pub fn blob_meta(&self, h: &Hash) -> Result<Option<BlobMeta>, StoreError>;
}

// store/blobs.rs
pub struct BlobMeta { pub schema: u32, pub sha256: Hash, pub size: u64,
                      pub media_type: String, pub file_name: Option<String> }   // serde (§4.6)
impl BlobMeta {
    pub fn parse(bytes: &[u8]) -> Result<BlobMeta, FormatError>;
    pub fn to_bytes(&self) -> Vec<u8>;                         // one JSON line with its newline
}
pub struct BlobWriter { /* temporary file, Hasher, size */ }   // not Clone; implements std::io::Write
impl BlobWriter {
    pub fn finish(self, expect: Option<&Hash>) -> Result<Hash, StoreError>;   // BlobMismatch discards the bytes
    pub fn finish_with_status(self, expect: Option<&Hash>) -> Result<(Hash, bool), StoreError>;
    pub fn size(&self) -> u64;
}

// store/fsio.rs
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()>;   // temporary file, flush, rename
```

The items of `store/journal.rs` and `store/reconcile.rs` and the lock in `store/fsio.rs` are
`pub(crate)`: they belong to WP-12 and are no part of the contract.

Rules:

* `init` creates `dir` when it is missing and refuses a directory that already holds a store. It
  writes `noted.toml` with a fresh id, `workflows/simple.toml`, `.gitignore` and `.noted/`.
* `open_for_preview` opens without creating private files, recovering or reconciling. It
  refuses a pending store operation that requires recovery by a normal open. `sync --dry-run`
  uses this opening path and only read-only operations on the resulting store handle.
  After remote info it takes a short shared observation (`PreviewSnapshot`: store id, durable
  journal head and live document hashes). Preview checks later local document reads against
  these hashes and verifies the observation again before reporting. No store writer lock
  spans a network call. An intervening edit or interrupted operation can require a retry.
* `write` validates the bytes for the doc's kind (an item must parse and its `id` must match the
  path), takes the advisory lock, checks `expect` against the file on disk, replaces the file
  atomically, appends the journal line and releases the lock. A write whose bytes equal the
  current file is accepted and journals nothing; it returns the newest change of that path.
* `delete` with `Expect::Absent` is refused as `Stale` when the doc exists.
* **Changed (v1.2):** what "validates" means is the first class of §4.2: parse, size, id and
  path, `Item::validate`, the strict workflow and config parsers; the `needs` diagnostics are
  not part of it (they no longer come from `validate`). Then `write`, `apply_batch` and
  `install_pull` apply the two install rules of §4.7 under the writer lock, against the
  `noted.toml` that the batch writes or else the one on disk, and refuse with `NeedsSchema` or
  `SchemaDown` before changing any doc. **Changed (M12):** a doc is refused when its *level*
  (`required_schema`) is above the schema the `noted.toml` states, whatever the two numbers. Reconcile records whatever is on disk, as before.
  `parse_config` accepts every schema in `MIN_SCHEMA ..= SCHEMA`.
* `changes_since(n, limit)` returns, per path, only the newest change with `seq > n`, ordered by
  `seq`, at most `limit` and at most `limits::MAX_CHANGE_PAGE`.
* `reconcile` compares every doc on disk with the newest journal entry for its path and journals
  the differences with actor `fs` (`ACTOR_FS`). `list` and `reconcile` hash the bytes of every
  doc on each scan. Even size, inode and subsecond mtime and ctime together can stay unchanged
  across an in-place edit. The schema-1 `index.json` records scan results; comparing it to the
  fresh scan avoids an unnecessary cache rewrite. Reconcile runs at `open` and, debounced by
  200 ms, when the file watcher reports a change under the store. The watcher starts with the
  first `subscribe`. **Changed (M12):** it watches the store root without recursion and `items/`,
  `workflows/` and `blobs/` with it (each when it is a directory), and **nothing under `.noted/`**:
  a clone of D51 lives there, and on Linux every watched directory is an inotify watch. The set is
  a pure function, asked again after every scan so that a directory made later is watched; a watch
  that fails falls back to periodic scans as before, and the rule for which events start a scan is
  unchanged (`repositories.md` §5.1a).
* `put_blob` and `BlobWriter::finish` are idempotent and atomic. Neither writes the description
  doc; the caller writes `DocPath::blob_meta(h)` with `Store::write`. `finish_with_status`
  performs the same finish and returns `(hash, published)`: `true` if this writer installed or
  repaired the blob, `false` if verified bytes were already present. Writers stream outside
  the store lock; verifying the destination and publishing are one locked operation.
* Several processes may use one store at once (TUI, `noted serve`, CLI). An individual write or
  a complete batch holds one filesystem lock. Other processes learn changes by tailing the journal.
* Crash between a single file rename and journal append: reconcile accounts for the change.
  For an item, the next locked journal access accounts for it before using the head as a tree guard.

Details for store callers:

* Operations submit one `BatchDoc` per distinct path. Compare the caller's `Expect` to the bytes
  read for planning, and submit **that read's hash**, including for `Expect::Any`; `None` means
  observed absence. Use `Check` for unmodified dependencies. A write carries the complete new
  bytes (including the preserved prefix of an event log). The store cannot infer which inputs
  an operation used. Under the lock it validates and compares every entry before changing any
  doc or journaling even an external observation. Duplicate paths are `Invalid`. A mismatch
  returns `Stale { path, current }` with the observed disk hash or absence. Write/delete rules
  below also apply to batches. `Ok(Some(changes))` returns the latest change per mutation in
  input order, including no-ops. Checks do not journal or return a change.
* When a decision depends on the tree (including absence of children), call `plan_head()`
  **before** building a fresh index from the same store. Pass `Some(head)` to `apply_batch`.
  A head taken after building an index cannot certify it. Preserve caller-supplied preconditions
  across replans (including the saved delete root hash in §5.4). If path checks pass but any
  journaled change occurred, `Ok(None)` means discard the plan and rescan. This conservative
  guard serializes cooperating noted writers, including additions outside the read set. It does
  not lock external editors: an unjournaled external change outside the checked paths might not
  invalidate a scan. Operations independent of a scan pass `None` for the head.
* A multi-document commit stages only changed documents. Before publishing the commit decision,
  an I/O failure rolls installed changes back; if interrupted, recovery resumes this undo.
  A write consumes its staged new file and a delete moves its old file into staging. Undo
  restores only installed changes that still have their installed hash (or absence); a later
  external edit is left for reconcile. Undo of a delete restores the moved **original inode**
  if the live path is still absent. An editor can save through an open descriptor while that
  inode is in staging; its current bytes return to the store and reconcile records them as `fs`.
  A separately recreated live name wins. Undo of a replacement instead verifies the private
  backup copy against its pre-operation hash before restoring it.
  A marker repair is installed first and undone last, so
  reopening can recover the other docs before restoring a previously damaged or absent marker.
  After the commit decision, recovery appends only missing
  journal lines, retaining their original sequences and actors; it never reinstalls doc bytes.
  A post-decision I/O error can therefore mean the operation committed. Retry the **same plan**
  after recovery and inspect current versions on `Stale`; blindly planning a fresh event would
  be a new operation. A check failure or head mismatch makes no changes of its own. Completing
  a previous interrupted writer is independent of the new plan.
* `open`, locked journal accesses and item visits recover pending work under the lock before
  proceeding. Raw filesystem access and `Store::read` see individual file replacements, not
  a multi-file snapshot. A concurrent external edit racing a byte comparison and rename does
  not participate in the lock. Recovery covers process exit and retryable filesystem errors,
  not power-loss ordering of directory metadata, disk corruption, or a store split over mounts
  that disallow renames between staging and the docs.
* Private `.noted/operation.json` names a pending single item (no payload copy), or records
  the multi-document intent, store id, before/after hashes and journal entries. Only the latter
  uses `.noted/operation-files/` for numbered payloads and the `committed` decision. These files
  are local, not synced. No migration is needed for stores without them. Writers using this
  protocol recover before proceeding; an older binary does not understand a pending operation.
  After retiring the intent, leftover staging is inactive and reclaimed on open or before reuse.
* `write` checks `MAX_DOC_BYTES` first. It accepts the supplied bytes verbatim, including
  noncanonical formatting, if the typed document is valid. Items must pass `Item::validate`;
  parent existence and cycles are index/ops concerns. Event logs are bounded opaque bytes at
  the store boundary: copies, appends and merges preserve unknown fields, unknown event types
  and unreadable lines (including non-UTF-8). Authors use `Event::new`, `to_line` and `append`
  for new events. A blob description must name its path hash, use
  schema 1, fit the blob size bound and name a media type without parameters. A description
  can arrive before the blob. Archive creators use `Expect::Absent` for immutable descriptions;
  sync can replace independently created descriptions with the remote bytes (§7.3).
* `noted.toml` is required. Deleting it, or writing a config with an id other than the one
  captured by `init`/`open`, returns `Invalid { path, reason }` (HTTP 422), before checking
  `expect`. This holds even if an editor removed or damaged the marker. A same-id repair or
  edit uses the normal hash precondition (`Stale`/412 on mismatch); it cannot replace a
  readable marker of a different store. An invalid incoming config, including an unsupported
  schema, is `Invalid`. `open` and `config` return `Schema` for an unsupported on-disk
  schema. To bootstrap a clone with an existing store id, install its `noted.toml` before `open`.
  Init checks the journal and initializes the scan cache under the lock before publishing the
  marker. An interrupted setup without a marker can be retried. If the journal already knows
  the marker, restore that store's missing marker instead of assigning a new id with `init`.
* Preconditions apply even to identical bytes. If an otherwise successful mutation finds an
  unjournaled disk state, it records that state as `fs` first. Deleting an absent path with
  `Any` or `Absent` returns its last tombstone, or an unjournaled `Change` with `seq = 0` and
  `hash = None` if the path has no history. Neither case appends a duplicate tombstone.
* A page's `seq` is the last returned sequence, or the requested cursor if the page is empty;
  `limit = 0` returns no changes and reports whether any are pending. Use a positive limit to
  advance. A subscription instead receives each journal entry after registration, in order.
  `head_seq` returns the last known sequence on I/O failure. If subscription setup fails its
  receiver is disconnected; if native file notifications are unavailable, scans continue by timer.
* Scans consider regular files in the synced layout and do not follow symlinks. `list` and
  direct access require the exact spelling of every path component. On a case-insensitive
  filesystem a differently spelled entry counts as absent; a write that would overwrite it
  or use an aliased directory returns `Invalid` once its precondition has passed. Names come
  from current directory entries; directory timestamps do not validate a spelling or a miss.
  On Linux, large batches reuse directory positions to check names of docs and staged files.
  Each existing component is checked live; a missing or obsolete position is not proof of absence.
  `list` and `reconcile` hash even malformed and oversized docs; `read` returns the raw bytes
  up to the doc limit, and `TooLarge` above it. A torn journal line without its final LF is discarded
  under the lock; an invalid complete line or sequence gap is an error. Only an explicit
  `"hash":null` is a tombstone; omitting `hash` is invalid.
  For other damaged docs, including changes advertised by reconcile, strict mutation returns
  `Invalid { path, reason }` or `TooLarge { limit }` as applicable. Sync must report the failed
  path (using the requested path for `TooLarge`), keep the bytes and leave its base and cursor
  unadvanced for that change.
* For a full index build, `visit_items` streams regular `items/<ULID>.md` files in a single
  traversal, in unspecified order. Buffered directory entries are only candidates: each open
  checks the current spelling of the leaf and its ancestors. An entry that an editor has
  renamed away is skipped. The callback receives the exact doc path and the bounded
  raw bytes and hash, or a read error such as `TooLarge` for that item. It may record an
  unreadable item and continue, or return an error to stop the pass. Traversal/open errors
  stop the pass. The store holds its advisory lock during the visit; the callback must not
  reenter operations that take that lock. Individual lookups continue to use `read`.
* Exceeding the blob size limit in `Write` returns an I/O error and makes that writer's
  `finish` return `TooLarge`. Dropping or failing to finish a writer discards its temporary file.
  `open_blob` checks the bytes against the requested hash and rewinds the verified file;
  a corrupt blob returns `BlobMismatch` and `has_blob` is false so a verified upload can repair it.

### 5.4 `noted-core`: index, ops, merge, proto

```rust
// index/mod.rs
pub struct Entry {                        // serde; the front matter without stages and resources
    pub id: ItemId, pub kind: Kind, pub title: String, pub tags: Vec<String>,
    pub parent: Option<ItemId>,           // as stored, also when no such item exists
    pub position: PosKey, pub created: jiff::Timestamp, pub updated: jiff::Timestamp,
    pub todo: Option<TodoSummary>,        // None for a note
    pub progress: Progress,               // of this item alone; all zero for a note
    pub hash: Hash,                       // of the item file: the `expect` of the next op
}
pub struct TodoSummary {                  // serde
    pub state: TodoState,                 // the derived state (§4.3), not the stored one
    pub workflow: Option<String>, pub due: Option<jiff::civil::Date>,
    pub active: bool, pub blocked: bool,
    pub current_stage: Option<String>,    // name of the first stage that is not done or skipped
}
pub struct Unreadable { pub path: DocPath, pub error: FormatError }
pub enum RefError {
    NotFound(String),
    Ambiguous { reference: String, candidates: Vec<ItemId> },   // candidates in id order
    TooShort(String),                     // an id prefix shorter than limits::MIN_REF_PREFIX
}
pub struct Index { /* private */ }        // Default = the index of an empty store
impl Index {
    pub fn build(store: &Store) -> Result<Index, StoreError>;           // never fails for a damaged item
    pub fn apply(&mut self, store: &Store, change: &Change) -> Result<(), StoreError>;  // may rebuild in v1
    pub fn get(&self, id: &ItemId) -> Option<&Entry>;
    pub fn entries(&self) -> Vec<&Entry>;                   // every entry in id order, lost items included
    pub fn roots(&self) -> &[ItemId];                       // sorted by (position, id)
    pub fn children(&self, id: &ItemId) -> &[ItemId];       // sorted by (position, id); empty for an unknown id
    pub fn lost(&self) -> &[ItemId];                        // missing parent or cycle (D21), in id order
    pub fn unreadable(&self) -> &[Unreadable];              // item files that do not parse
    pub fn ancestors(&self, id: &ItemId) -> Vec<ItemId>;    // from the root down to the parent
    pub fn rollup(&self, id: &ItemId) -> Progress;          // §4.3
    pub fn todos(&self, filter: &TodoFilter) -> Vec<ItemId>;
    pub fn backlinks(&self, id: &ItemId) -> &[ItemId];      // items whose body links to id, in id order
    pub fn links(&self, id: &ItemId) -> &[ItemId];          // noted: links in the body of id, broken ones too
    pub fn search(&self, query: &str, limit: usize) -> Vec<SearchHit>; // A body snippet is plain text.
    pub fn resolve(&self, reference: &str) -> Result<ItemId, RefError>;   // REF of §6
}

// todo.rs
pub fn date_in_zone(now: jiff::Timestamp, zone: &jiff::tz::TimeZone) -> jiff::civil::Date;
pub fn local_date(now: jiff::Timestamp) -> jiff::civil::Date;

// index/todos.rs
pub enum BoardState { NotStarted, InProgress, Blocked, Done, Cancelled }
pub fn board_state(entry: &Entry) -> Option<BoardState>;
pub enum TodoView { Active, Blocked, Open, Done, Cancelled, All }   // Copy, Default = Open, serde snake_case
pub enum TodoSort { Due, Updated, Tree }                            // Copy, Default = Due, serde snake_case
pub struct TodoFilter {                   // Default; serde (the query string of /todos)
    pub view: TodoView, pub tag: Option<String>, pub workflow: Option<String>,
    pub text: Option<String>,             // the title contains this text, any case
    pub sort: TodoSort,
}
impl TodoView { pub fn as_str(&self) -> &'static str; }   // "active", …
impl TodoSort { pub fn as_str(&self) -> &'static str; }   // "due", "updated", "tree"

// index/search.rs
pub fn title_match_positions(title: &str, query: &str) -> Option<Vec<usize>>;
pub enum HitField { Title, Tag, Body }    // Copy
pub struct SearchHit {
    pub id: ItemId, pub field: HitField,
    pub score: u32,                       // higher is better; comparable only within one field
    pub snippet: Option<String>,          // the tag, or the body line that matched (about 120 chars)
}

// index/links.rs
pub struct Links { pub items: Vec<ItemId>, pub urls: Vec<String> }
pub fn extract(body: &str) -> Links;      // noted: links and http(s) links; not inside code

// ops.rs: each op returns the Change of the item file; `expect` is the hash the caller last saw
pub enum Placement {                      // Copy; Default = Last(None)
    First(Option<ItemId>),                // first child of the parent; None = first root item
    Last(Option<ItemId>),
    Before(ItemId),                       // sibling directly before the given item
    After(ItemId),
}
pub struct NewItem {                      // Default
    pub kind: Kind, pub title: String, pub place: Placement, pub tags: Vec<String>, pub body: String,
    pub workflow: Option<String>,         // todo only; None = the store's todo.default_workflow
    pub own_stages: bool,                 // todo only; M11 (Q42): no workflow, one stage "Done"; refused with workflow: Some
    pub due: Option<jiff::civil::Date>,   // todo only
}
pub struct ItemPatch {                    // Default; None leaves a field as it is
    pub title: Option<String>, pub tags: Option<Vec<String>>, pub body: Option<String>,
    pub due: Option<Option<jiff::civil::Date>>,   // Some(None) removes the date; refused for a note
}
pub enum DeleteMode { Subtree, Reparent }                 // Copy
pub enum StagesEdit {
    Add { name: String, after: Option<String> },          // after the stage with that id; None = at the end
    Rename { stage: String, name: String },
    SetNote { stage: String, note: Option<String> },
    Move { stage: String, to: usize },                    // 0-based place, counted after its removal
    Remove { stage: String },                             // refused for the only stage (D6)
}
pub struct NewResource { pub url: String, pub title: Option<String>, pub note: Option<String> }   // Default
pub enum OpError {                        // not Clone
    Store(StoreError),                    // #[from]; a stale `expect` arrives as Store(Stale)
    NotFound(ItemId),
    Unreadable { path: DocPath, error: FormatError },
    NotATodo(ItemId),
    UnknownStage { item: ItemId, stage: String },
    UnknownResource { item: ItemId, resource: String },
    UnknownWorkflow(String),
    Invalid(Vec<Problem>),                // the result would break a rule of §4.2
    Cycle { item: ItemId },               // a move under itself or a descendant
    LastStage,
}
impl OpError { pub fn is_stale(&self) -> bool; }

pub fn load_item(store: &Store, id: &ItemId) -> Result<(Item, Hash), OpError>;
pub fn create_item(store: &Store, index: &Index, new: NewItem, actor: &str) -> Result<(ItemId, Change), OpError>;
pub fn update_item(store: &Store, id: &ItemId, patch: ItemPatch, expect: Expect, actor: &str)
    -> Result<Change, OpError>;
pub fn save_edited_item(store: &Store, id: &ItemId, bytes: &[u8], expected: Hash, actor: &str)
    -> Result<Option<Change>, OpError>;
pub fn move_item(store: &Store, index: &Index, id: &ItemId, to: Placement, expect: Expect, actor: &str)
    -> Result<Change, OpError>;
pub fn delete_item(store: &Store, index: &Index, id: &ItemId, mode: DeleteMode, actor: &str)
    -> Result<Vec<Change>, OpError>;
pub fn set_stage(store: &Store, id: &ItemId, stage: &str, status: StageStatus, expect: Expect, actor: &str)
    -> Result<Change, OpError>;
pub fn edit_stages(store: &Store, id: &ItemId, edit: StagesEdit, expect: Expect, actor: &str)
    -> Result<Change, OpError>;
pub fn set_cancelled(store: &Store, id: &ItemId, cancelled: bool, expect: Expect, actor: &str)
    -> Result<Change, OpError>;
pub fn add_resource(store: &Store, id: &ItemId, new: NewResource, expect: Expect, actor: &str)
    -> Result<(String, Change), OpError>;
pub fn remove_resource(store: &Store, id: &ItemId, resource: &str, expect: Expect, actor: &str)
    -> Result<Change, OpError>;
pub fn set_archive(store: &Store, id: &ItemId, resource: &str, blob: &Hash, title: Option<&str>,
                   expect: Expect, actor: &str) -> Result<Change, OpError>;
pub fn load_workflow(store: &Store, slug: &str) -> Result<Option<(Workflow, Hash)>, OpError>;
pub fn list_workflows(store: &Store) -> Result<Vec<(String, Workflow)>, OpError>;   // (slug, workflow), in slug order
pub fn save_workflow(store: &Store, slug: &str, workflow: &Workflow, expect: Expect, actor: &str)
    -> Result<Change, OpError>;

// merge/mod.rs
pub struct Merged { pub bytes: Vec<u8>, pub conflicts: Vec<Conflict> }   // PartialEq, Eq
pub struct Conflict {                     // serde (meta.json of a parked conflict, §7.4)
    pub key: String,                      // "title", "todo.stages[k3f9qz].status", "body", or "*" for the whole doc
    pub local: Option<String>,            // the local value as text; None = the local side removed it
    pub remote: Option<String>,           // the remote value, which is the one in `bytes`
}
pub fn merge3(kind: DocKind, base: Option<&[u8]>, local: &[u8], remote: &[u8]) -> Merged;   // pure (§7.3)

// proto.rs: the JSON of §7.1; all serde
pub use crate::store::{Change, ChangePage};
pub const PROTOCOL: u32 = 1;
pub const API_PREFIX: &str = "/api/v1";
pub struct Info { pub protocol: u32, pub store_id: ItemId, pub name: String,
                  pub schema: u32, pub seq: u64, pub version: String }
pub struct ChangesQuery { pub since: u64, pub limit: Option<usize> }      // defaults: 0, MAX_CHANGE_PAGE
pub struct Written { pub seq: u64, pub hash: Option<Hash> }               // hash absent after a DELETE
pub struct ErrorBody { pub error: ErrorDetail,
                       pub current: Option<Option<Hash>> }                // only in a 412; null = the doc is absent
pub struct ErrorDetail { pub code: String, pub message: String }
pub mod code {                            // the values of ErrorDetail::code, with their status
    pub const UNAUTHORIZED: &str = "unauthorized";                        // 401
    pub const NOT_FOUND: &str = "not_found";                              // 404
    pub const STALE: &str = "stale";                                      // 412
    pub const TOO_LARGE: &str = "too_large";                              // 413
    pub const UPLOAD_BUSY: &str = "upload_busy";                          // 503
    pub const UPLOAD_TIMEOUT: &str = "upload_timeout";                    // 408
    pub const INVALID: &str = "invalid";                                  // 422
    pub const PRECONDITION_REQUIRED: &str = "precondition_required";      // 428
    pub const BAD_REQUEST: &str = "bad_request";                          // 400
    pub const INTERNAL: &str = "internal";                                // 500
}
pub struct Hello { pub seq: u64 }                                         // data of the SSE event `hello`
pub struct Changed { pub seq: u64, pub paths: Vec<DocPath> }              // `changed`; paths only on GET /events
```

Rules of the index:

* A lost item (`lost`) is in no other list. Each is the root of its own subtree: `children`
  works below it, and an item whose parent is lost is not lost itself. The members of a parent
  cycle are not children of one another.
* An unreadable item file is in no list; `get` does not know its id.
* `ancestors` is empty for a root, a lost and an unknown item.
* `todos` orders by `filter.sort`: `Due` = by due date, todos without one last, ties in tree
  order; `Updated` = newest first; `Tree` = depth first, lost items last.
* `search` matches fuzzily on titles, then by substring on tags and body; title hits come first,
  the best first.
* `resolve` accepts a full id, a unique id prefix of at least 6 characters (any case), or
  `@words` when exactly one title contains every word (any case).

Rules of the ops:

* `save_edited_item` accepts the complete edited item file and checks the source hash. A
  byte-identical valid draft returns `Ok(None)` and leaves even noncanonical source bytes,
  timestamps and the journal untouched. A saved edit returns `Ok(Some(change))` for the item
  file. A changed draft must keep the filename id; a changed parent must exist and its
  live ancestor chain must be acyclic and exclude the edited item. Set `updated`, normalize and
  validate as for other writes. Preserve representable edited fields, including TOML extensions,
  and the exact body. Append the §4.6 events for retained stages whose status changed, todo state
  transitions, a changed parent, and resources gaining or changing an archive. Ordinary text or
  extension edits add no event. Stale and invalid drafts leave the item and log unchanged.
* Each op loads the doc, changes it, sets `updated`, normalizes, validates (`OpError::Invalid`),
  saves with the caller's `expect` and appends the matching event of §4.6 to the item's event
  log. An op that has no matching event type (a new title, a stage rename) appends none. A stale
  `expect` gives `OpError::Store(StoreError::Stale { .. })` and changes nothing.
* `create_item` and `move_item` take the index to find the position key between the new
  neighbours. `create_item` has no `expect`: the id is fresh. Check the resulting order by
  `(position, id)`, excluding the moved item when finding its neighbours. With tied or
  hand-written keys, using a neighbour's key may still put the item in the exact place by id.
  If no valid key can put that id there without reordering other items, return `Invalid` for
  `position` before writing. Do not silently place the item elsewhere.
  `Before` and `After` refer to the anchor under its parent in the caller's index. If it
  disappeared or changed parent, return `Stale` for the anchor; guard that relationship
  through commit, including after any replan.
  If the usual position key makes the normalized item too large, use a shorter fitting key
  (including a neighbour's key when the id fits) before rejecting it for size. This also
  applies to children positioned during reparenting.
* `move_item` refuses to put an item under itself or a descendant (`Cycle`). `delete_item` with
  `DeleteMode::Subtree` deletes descendants too; `DeleteMode::Reparent` moves the children to
  the deleted item's parent, in its place, first. Both also delete the event logs. The returned
  changes are those of every item file the op touched (deleted or moved). `delete_item` gets
  the root's expected hash from the supplied `Index` entry. A form or view with its own saved
  hash checks it against that same snapshot before calling. Check the affected item versions
  before changing children or logs; a stale delete must leave the subtree intact.
* `set_cancelled(false)` reopens a todo; its state is then derived again (§4.3).
* `remove_resource` leaves an archived blob in the store. `set_archive` sets `archive` and
  `archived_at`, and the resource's title to `title` when it has none. Re-recording the same
  blob in the same recorded second adds no archive event; refreshing it in a later second does.
* `save_workflow` creates or replaces `workflows/<slug>.toml`; existing todos are not changed
  (D8). `list_workflows` leaves out files that do not parse.

**v1.2 (WP-101a declares these; D24, D27–D31, D37).**

```rust
// index/mod.rs
pub struct TodoSummary { .., pub rank: Option<PosKey>,
                         pub waits_for: Vec<String> }     // names of what `current_stage` waits for,
                                                          // list order; empty when it is ready (§4.3)
// `current_stage` is now the name of `Todo::next_stage`; it waits only when every unfinished
// stage waits, so a non-empty `waits_for` is the card's "waiting for A, B" (§10.2).

// index/todos.rs: renamed, not removed (D24)
pub enum WorkState { NotStarted, InProgress, Blocked, Done, Cancelled }   // Copy; was BoardState
pub fn work_state(entry: &Entry) -> Option<WorkState>;                   // was board_state; None for a note
// `BoardState` and `board_state` are removed; WP-101a renames every use (the crate root
// re-export, `pages/layout.rs`, `cmd/items.rs`, `theme.rs`, `views/item.rs`).

// index/board.rs (D28, D31)
pub struct Board {
    pub columns: Vec<Column>,             // Unsorted first, then [board] columns in order
}
pub struct Column {
    pub label: Option<String>,            // None = Unsorted
    pub open: Vec<ItemId>,                // open todos: ranked by (rank, id), then unranked by id
    pub closed: Vec<ItemId>,              // done or cancelled (derived state, §4.3): by
}                                         // `Entry::updated`, newest first, then by id, not rank
pub struct LabelUse { pub name: String, pub items: usize, pub todos: usize }
impl Index {
    pub fn board(&self, columns: &[String]) -> Board;     // every todo, open or closed (Q9)
    pub fn column_of(&self, id: &ItemId, columns: &[String]) -> Option<Option<String>>;
                                                          // None = not a todo; Some(None) = Unsorted
    pub fn labels(&self) -> Vec<LabelUse>;                // every label an item carries, by name
    pub fn labelled(&self, label: &str) -> Vec<ItemId>;   // items carrying it, in tree order
}
// No close time is stored and none is added: `updated` is the time of the item's last write,
// which for a card not written since it closed is when it closed; a later write of a closed
// card (a move, a label, a note) counts as newer and can move it up its closed half. `updated`
// has whole seconds and may come from another device's clock (a merge keeps the later one),
// so a card written in the same second as another, or a card dated in the future, can stay
// above it: no write promises a closed card the first place.

// ops.rs
pub enum StagesEdit {
    ..,                                                   // Add, Rename, SetNote, Move, Remove as before
    SetNeeds { stage: String, needs: Vec<String> },       // replaces the stage's needs (§4.3)
}
// SetNote takes Markdown of several lines. Remove also takes the stage out of every `needs`.
pub enum CardSlot {                       // where a card goes in its target column
    Top, End,                             // before the first / after the last ranked card
    Before(ItemId), After(ItemId),        // next to a card of that column
    Rank(Option<PosKey>),                 // exactly this rank (Undo, §10.2)
}
pub enum StageKey { Id(String), Row(usize) }   // a workflow stage: its id, or its 0-based row when
                                               // the workflow has no ids (§4.4)
pub enum WorkflowEdit {                   // `expect` guards the file
    Add { name: String, after: Option<StageKey> },        // None = at the end
    Rename { stage: StageKey, name: String },
    Describe { stage: StageKey, description: Option<String> },
    SetNeeds { stage: StageKey, needs: Vec<StageKey> },
    Move { stage: StageKey, to: usize },
    Remove { stage: StageKey },           // refused for the only stage; removed from every needs
}
pub enum OpError {
    ..,                                   // the variants above stay
    Waiting { stage: String, waits_for: Vec<String> },   // names; "stage X waits for A and B"
    StageCycle { stages: Vec<String> },   // names along the witness cycle (§5.2 check_change)
    UnknownLabel(String),                 // neither defined, carried nor a column
    LabelExists(String),                  // the target of a rename is defined, carried or a column
    NotAColumn(String),                   // a move to a label that is not a board column
    NoRank { before: Option<ItemId>, after: Option<ItemId> },
                                          // no (rank, id) fits between the neighbours that exist
                                          // (None: no card on that side); the message names them
                                          // and says which card to move further down (§5.4)
}
pub fn load_config(store: &Store) -> Result<(StoreConfig, Hash), OpError>;
pub fn set_labels(store: &Store, id: &ItemId, add: &[String], remove: &[String], expect: Expect,
                  actor: &str) -> Result<Change, OpError>;
pub fn move_card(store: &Store, index: &Index, seq: u64, id: &ItemId, column: Option<&str>,
                 slot: CardSlot, expect: Expect, config: &Hash, actor: &str)
    -> Result<Change, OpError>;                           // index: holds every change through journal
                                                          // seq `seq`; expect, config and the slot's
                                                          // anchor: what the user was shown (rules below)
pub fn define_label(store: &Store, name: &str, def: LabelDef, expect: Expect, actor: &str)
    -> Result<Change, OpError>;                           // create or change a definition
pub fn rename_label(store: &Store, from: &str, to: &str, config: &Hash, actor: &str)
    -> Result<Vec<Change>, OpError>;                      // fresh scan inside (rules below)
pub fn delete_label(store: &Store, name: &str, config: &Hash, actor: &str)
    -> Result<Vec<Change>, OpError>;
pub fn set_columns(store: &Store, columns: &[String], expect: Expect, actor: &str)
    -> Result<Change, OpError>;
pub fn board_init(store: &Store, config: &Hash, actor: &str) -> Result<Vec<Change>, OpError>;
pub fn edit_workflow(store: &Store, slug: &str, edit: WorkflowEdit, expect: Expect, actor: &str)
    -> Result<Change, OpError>;
pub fn raise_schema(store: &Store, actor: &str) -> Result<Option<Change>, OpError>;
                                                          // `doctor --fix` (§6): None when
                                                          // Store::inconsistent_docs is empty; in ops/schema.rs

// proto.rs
pub struct Info { .., #[serde(default = "one")] pub max_schema: u32 }    // §4.7; `schema` stays the
                                                          // actual schema of the server's noted.toml
pub const SCHEMA_HEADER: &str = "Noted-Schema";           // sent by a v1.2 client on every request (§4.7)
```

Rules of the v1.2 ops:

The ops live in `ops.rs` and, from v1.2, in the private modules that the skeleton declares
under `ops/`; `ops.rs` re-exports them, so the paths above stay `noted_core::ops::…`:
`ops/schema.rs` has `load_config`, `raise_schema` and the helper `raise`; `ops/stages.rs` has
`edit_stages` (moved there from `ops.rs` unchanged by the skeleton) and `set_resource_note`;
`ops/workflow.rs` has `edit_workflow`; `ops/labels.rs` has `set_labels`, `define_label`,
`rename_label` and `delete_label`; `ops/board.rs` has `move_card`, `set_columns` and
`board_init`; v1.3: `ops/files.rs` has `seal_file`, `import_file`, `attach_file`,
`clean_file_name`, `media_type_for` and `StoredFile`, while `ResourcePatch` and `edit_resource`
stay in `ops.rs` beside `add_resource` (§5.4 "Resources (v1.3)"). The shared write path of v1.1 (`change`, `create_item`, `update_item`,
`save_edited_item` and the rest) stays in `ops.rs`; the lock, the labels event and the schema
raise are added there once, for every op that goes through it.

* **Planning.** An op that plans from more than the docs it was given (`move_card`, the bulk
  ops, `raise_schema`) runs in four phases, and only the last holds the store lock for a
  write:
  1. *Observe.* It takes `plan_head()` (head H) and reads `noted.toml`, and checks what the
     user was shown: `noted.toml` against `config` (and for `move_card` the card against
     `expect`). A mismatch here is `Stale` at once: the user decided on something that
     changed, and planning again would not make it what they saw.
  2. *Collect.* It reads its evidence: a scan of every item with `visit_items`,
     `Store::inconsistent_docs`, or an index. Each of these takes and releases the store
     lock itself. A visitor only collects paths, bytes and hashes; it calls no op, no
     `apply_batch` and nothing else that takes the lock, which is not re-entrant.
  3. *Plan.* With no lock held, it computes every doc it will write, `noted.toml` among them
     as one entry with all its edits, the raise included (below).
  4. *Commit.* One `apply_batch(Some(H), …)`, each doc with the hash read in phase 1 or 2.
     The store checks the hashes, then the head, under one lock.

  `Ok(None)` (the head moved) and a `Stale` for a doc read in phase 2 mean that the store
  moved while the op planned; the op starts again at phase 1, which catches a changed
  `noted.toml` or card as `Stale` at once. After `MAX_PLAN_ATTEMPTS` plans in all it gives
  `Stale` (for the card in `move_card`, else for `noted.toml`, with the current hash). A
  refused plan writes nothing. The v1.1 tree ops keep their loop (`tree_commit`). A writer
  that ignores the lock (a hand edit, another program) moves the head only once reconcile
  journals it (`Store::open`, the watcher of the server and the TUI); before that the commit
  still sees it in every doc the batch writes or checks, because the hash check reads the
  file. The op's result holds for the store at the head it planned at and for those docs; a
  hand edit elsewhere during the op is a later change, which the next op or `doctor` reads.
* **Schema.** Every op builds its batch and then calls the private helper `ops::schema::raise`,
  which asks `store::required_schema` of every doc the batch writes. When one needs more than
  `noted.toml` states (**M12:** the highest level of any doc of the batch, 2 or 3, above the
  store's; never down), the helper sets `schema` to that level in the `noted.toml` of the batch: a
  batch names each path once (`apply_batch` refuses a repeated path), so when the op already
  writes `noted.toml` (the label, column and board ops) the helper changes those bytes; when
  the batch holds it as a `Check` (`move_card`) the helper makes that check a write with the
  same hash; otherwise it adds `noted.toml` with only `schema` changed, hash-checked against
  the bytes the op read (or read now when the op did not read it). A stale `noted.toml`
  gives `Stale` and changes nothing. This covers every
  path of §4.7, `create_item` from a template, `update_item`, `save_edited_item` and
  `save_workflow` included. The returned `Change` is the one of the item or workflow file (the
  Vec ops return every change). `raise_schema` is the same check over every doc of the store
  (`Store::inconsistent_docs`, `noted.toml` included), in the phases above with no `config`
  (nothing was shown, so every mismatch is planned again): when one needs more than `noted.toml`
  states, it writes `noted.toml` with `schema` set to the highest level any doc needs and nothing else,
  hash-checked against the bytes it read; otherwise it writes nothing and returns `None`.
* **The lock** (§4.3). Every op that writes a todo calls `graph::check_change(old, new)` on
  the todo it read and the one it will write, and maps a refusal to `Waiting`, `Invalid` (key
  `todo.stages[ID].needs`) or `StageCycle`; `create_item` passes `None` as old.
  `save_edited_item` is held to the same rule. `advance` (the page and CLI action that
  finishes `next_stage`) refuses with `Waiting` when every unfinished stage waits. None of
  them refuses a todo for a diagnostic it already had (§4.2).
* `edit_stages(SetNeeds)` sorts and dedupes the list, then the lock applies; old entries that
  dangle are dropped by it (§4.3). `SetNote` stores the note as §4.2 rule 7 says.
* **Labels events** (§4.6): every op that changes the label set of an existing item appends
  one `labels` event with what it added and removed, in the same batch as the item; one that
  does not, appends none. `set_labels` applies `remove`, then `add`, and checks each name with
  `is_tag`. A label that is not defined is allowed (D27).
* **`move_card`** refuses a note (`NotATodo`) and a column that is not in `[board] columns`
  (`NotAColumn`). It removes every column label from the todo, adds `column` (none for
  Unsorted) and sets `rank` from `slot`. It writes the todo and, when the labels changed, its
  event log, and nothing else: no neighbour, no stage, no state (D28).
  * *A closed card* (done or cancelled, by the derived state of the version at `expect`)
    changes its column only (Q9): the op removes the column labels and adds `column` as
    above, keeps `rank` as it is and does not use `slot`, so it checks no anchor, reads no
    neighbour and cannot give `NoRank`. The move sets `updated`, and the card takes its place
    in the target's closed half by that time (`Column::closed`). When it is reopened and its
    derived state is open it returns to the open half at the rank it kept.
  * *Intent.* A move states what the user decided on what they were shown: this card
    (`expect`, the hash of the version shown), into this column of the columns shown
    (`config`, the hash of that `noted.toml`), at the top, at the end, before or after that
    card (the anchor's id), or at exactly this rank (`Rank`, Undo). Only these values come
    from the page or the request; the rank is planned from the store as it is when the move
    is written. A handler, the CLI or the TUI's worker passes the values that its form,
    arguments or request carry, and never reads "the current hash" of the card or of
    `noted.toml` in their place.
  * *Stale.* The move writes nothing and gives `Stale` when the card is not at `expect`, when
    `noted.toml` is not at `config` (read and compared first, before any planning), or when
    the anchor is not an open card of the target column in the index the move is planned from
    (it was moved to another column, closed or deleted; `Stale` for the anchor's file with its
    current hash). A change to the anchor's text, or another card that arrived in the column
    meanwhile, does not make it stale: "before A" means before A where A now is.
  * *Neighbours.* The column's open cards in the index the move is planned from, ordered by
    `(rank, id)` with the moved card left out; closed cards are never neighbours. `Top` is before the first ranked card, `End`
    after the last ranked card, `Before(a)`/`After(a)` next to `a`. A slot among unranked
    cards (below the last ranked card, or `Before` an unranked card) means after the last
    ranked card: the nearest place that changes only this item (D31). `Rank(r)` sets exactly
    `r` (Undo) and has no neighbours.
  * *The gap rule.* With neighbours `(l, il)` and `(r, ir)` (either may be missing), the op
    tries, in this order, `PosKey::between(l, r)`, `l` and `r`, and takes the first key `k`
    for which `(l, il) < (k, id) < (r, ir)` holds in the `(rank, id)` order; a missing
    neighbour imposes nothing. If none of those three fits, it tries the least key above `l`
    (`l` followed by `0`, or `0` if there is no lower neighbour) against the same bounds.
    If that does not fit either, the op refuses with `NoRank { before, after }`,
    each the id of that neighbour or `None` where there is none, and writes nothing. It
    happens with tied ranks `(U, id1)`, `(U, id2)` and an id outside `id1 .. id2`, with
    adjacent keys such as `A` and `A0` and ids that do not fit, and at the top of a column
    whose first card has the smallest key `0` and a smaller id than the moved card (no key
    sorts below `0`, so `before` is `None`). The message says to move `after` further down
    first: `no place between B and A; move A further down first`, or `no place above A; move
    A further down first`. Moving `after` to the end of its column always gives it a fresh
    rank (a key after the last ranked card always fits, so `after` is never `None` from this
    rule; the message for it, `no place below B; move B further up first`, exists for
    completeness); the drop may then meet the next tied card and name it, and fits after at
    most as many such moves as there are tied cards. The move itself still changes only its
    own item. If the key that fits makes the item too large, the v1.1 rule for positions
    applies (a shorter fitting key, else `Invalid`).
  * *Planning and the head.* The first plan uses `index`, which holds every change through
    journal seq `seq` (it may hold later ones). The plan is written in one `apply_batch` with
    `Some(seq)` as the head, in this order: the card with `expect`; `noted.toml` as a `Check`
    with `config`; the anchor and each neighbour that the rank was computed from as a `Check`
    with its hash in that index, each path once (the anchor of `Before(a)` or `After(a)` is
    usually a neighbour too, and `apply_batch` refuses a repeated path); the event log when
    the labels changed. When the head moved
    (`Ok(None)`) or the `Check` of the anchor or a neighbour fails, the op plans again in the
    phases of "Planning": `plan_head()`, the card against `expect` and `noted.toml` against
    `config` (`Stale` at once when either changed), the index built at that head
    (`Index::build`, as `tree_commit` does) and a new plan; after `MAX_PLAN_ATTEMPTS` plans in
    all it gives `Stale` for the card with its current hash. A refused plan writes nothing.
    An answer that depends on the index (`Stale` for the anchor, `NoRank`, or no rank within
    the item's size limit) uses a check-only batch at the plan's head. It checks `config`, the
    card, the anchor and the rank endpoints, each path once. A missing anchor is checked for
    absence; an unreadable anchor is observed at its path and a now-readable one is replanned.
    A changed card or config is stale; if the head or other evidence changed the op plans again,
    with the original `expect`, `config` and anchor id, so an anchor or a gap that the store
    has made possible since is used; these plans count toward `MAX_PLAN_ATTEMPTS`. An open
    card whose `Before` or `After` names the card itself is refused with `Invalid` (key
    `rank`, "cannot place a card beside itself") before any planning, as v1.1's `move_item`
    refuses its position; a closed card does not use the slot. So the
    rank always comes from the column as it is at the write, the op reads only the card,
    `noted.toml`, the anchor and the neighbours on the first plan, and it scans the store only
    when the store moved on under it.
* `define_label` and `set_columns` change only `noted.toml`; they refuse more than
  `MAX_LABELS` definitions or `MAX_BOARD_COLUMNS` columns, a bad name and a repeated column
  (`Invalid`). `define_label` with `color: None` keeps or makes a definition without a colour.
* **Bulk ops** (`rename_label`, `delete_label`, `board_init`). `config` is the hash of the
  `noted.toml` the caller showed (the label page's or the board's form carries it; the TUI
  takes it from its snapshot). The op runs in the phases of "Planning":
  1. takes `plan_head()`, reads `noted.toml` and refuses with `Stale` for it, writing
     nothing, when its hash is not `config`: the user decided on a definition and a column
     list that changed;
  2. finds its carriers by a fresh scan of every item (`visit_items`), not from an index,
     keeping each carrier's bytes and hash and reading its event log after the scan;
  3. checks collisions on that scan and refuses before writing anything (below), and plans
     the new `noted.toml`, every carrier and each carrier's event log;
  4. writes them in one `apply_batch` with `Some(head)`, each item and log with the hash read
     in step 2 and `noted.toml` with `config`.

  A head mismatch (`Ok(None)`: some noted writer changed the store meanwhile) or a `Stale`
  for a carrier or its log starts again at step 1, at most `MAX_PLAN_ATTEMPTS` plans in all,
  so a carrier added meanwhile is found and a changed `noted.toml` is caught by step 1 as
  `Stale`. Every refused attempt writes nothing: items, `noted.toml` and logs keep their
  bytes. The guarantee
  covers the carriers that exist when the op runs; an item that another device labels offline
  keeps the old name (§7.3). The number of items shown for confirmation ("Renames it in 12
  items") is information, not a precondition.
  * `rename_label(from, to)`: refuses `to == from` (`Invalid`), a bad `to` (`Invalid`), a `to`
    that is defined, carried by an item of the scan or a column (`LabelExists`), and a `from`
    that is none of these (`UnknownLabel`). It moves the definition to `to`, replaces `from` by
    `to` in the columns at the same place, and on each carrier replaces the label (one
    `labels` event each: added `to`, removed `from`). A column-only label is renamed in the
    columns alone.
  * `delete_label(name)`: refuses a name that is none of the three (`UnknownLabel`). It
    removes the definition and the column, and takes the label off each carrier (one `labels`
    event each). Its cards go to Unsorted.
  * `board_init`: when `[board] columns` is empty it sets `DEFAULT_COLUMNS` and defines those
    of them that are not defined (`default_labels`). Then every todo of the scan that is not
    cancelled and carries no column label gets the label of its `WorkState` (`todo`, `doing`,
    `blocked`, `done`) when that label is a column, and a rank after the last rank of any card
    in that column, open or closed, in tree order (one `labels` event each). A cancelled todo has no such state: it stays in
    Unsorted, in its closed half. The batch checks every item path whose hash the scan read,
    even if its bytes did not parse or its id did not match the filename: a repair can
    change the tree order. Run twice, the second run writes nothing.
* `edit_workflow` loads the workflow, resolves each `StageKey` in it (an `Id` that is not
  there, or a `Row` out of range, gives `Stale` for the workflow), changes, checks (§4.4) and
  saves it under `expect`; existing todos do not change (D8). `SetNeeds` first gives every
  stage without an id a fresh one, so `Row` keys of the same edit resolve to those ids. A
  caller that gets `Stale` may resolve `Id` keys again in the fresh file and retry; it never
  retries an edit with a `Row` key by itself, because a row may now be another stage.
  `save_workflow` stays for whole files (the CLI and tests).

**v1.3 (WP-132 declares these; D40).** One pure query serves the Items view of the browser and
of the TUI. Nothing in `ops` changes, and nothing is written.

```rust
// index/items.rs (v1.3); re-exported from the crate root
pub enum ItemState { All, Open, Active, Blocked, Done, Cancelled }   // Copy, Default = All, serde snake_case
pub enum DueFilter { Any, Overdue, ThisWeek, Dated, Undated }        // Copy, Default = Any, serde `any overdue week dated none`
pub enum ItemSort { Tree, Best, Due, Updated, Title }                // Copy, Default = Tree, serde snake_case
pub enum Preset { All, OpenTodos, Blocked, Overdue, Done }           // Copy; the links of the Items bar
pub struct ItemFilter {                   // Default (= Preset::All); serde (the query string of /items)
    pub text: Option<String>,             // titles fuzzily, then labels and body, as `Index::search`
    pub kind: Option<Kind>,               // None = notes and todos
    pub state: ItemState,                 // any state other than All leaves out notes
    pub labels: Vec<String>,              // every one must be on the item
    pub workflow: Option<String>,         // todos made from this workflow
    pub due: DueFilter,
    pub sort: ItemSort,
    pub root: Option<ItemId>,             // only this item and what is below it
}
pub struct ItemRow {
    pub id: ItemId,
    pub depth: usize,                     // 0 for a root of the rows; 0 for every row of a flat list
    pub matched: bool,                    // false: shown only because a match is below it
    pub open: bool,                       // a match is below it: a front end that remembers folds opens it
    pub has_children: bool,               // in the index, whatever the filter shows
    pub lost: bool,                       // a lost item (D21) or a row below one: drawn after the others
}
pub struct ItemRows { pub rows: Vec<ItemRow>, pub matches: usize, pub total: usize, pub truncated: bool }
impl ItemFilter {
    pub fn preset(preset: Preset) -> ItemFilter;
    pub fn is_default(&self) -> bool;     // no filter and the tree sort: the page shows every item
    pub fn from_query(query: &str) -> ItemFilter;   // /items: q, kind, state, label (repeated), workflow, due, sort, root
    pub fn to_query(&self) -> String;               // only what differs from the default, in that order, percent-encoded
    pub fn from_words(words: &str) -> ItemFilter;   // the TUI's filter line: free text, kind:, state:, #label, workflow:, due:, sort:
    pub fn to_words(&self) -> String;               // text in double quotes when it holds `:` or starts with `#`
}
impl Index {
    pub fn items(&self, filter: &ItemFilter, today: jiff::civil::Date, limit: usize) -> ItemRows;
}
// limits.rs
pub const MAX_ITEM_ROWS: usize = 2000;    // what the page and the TUI pass as `limit`; the page says "first 2000 of N"
```

Rules of the query:

* **One function, two front ends.** The page and the TUI call `Index::items` and decide
  nothing about what a filter means. `today` is an argument: the query reads no clock. `limit`
  bounds `rows`, with `truncated` set when more were selected; `total` counts every readable
  item, `matches` the rows with `matched` set before the limit.
* **Which items match.** All of: the `text` (titles by the fuzzy rule of `title_match_positions`,
  then a label or a line of the body by substring, as `Index::search`; none given matches all);
  `kind`; `state` (the derived state of §4.3, the sets of `TodoView`: `Open` = not done and not
  cancelled, `Active`, `Blocked`, `Done`, `Cancelled`; a note matches only `All`); every label
  of `labels` on the item; the `workflow`; the `due` filter (`Overdue`: a due date before
  `today` on a todo that is neither done nor cancelled; `ThisWeek`: from `today` through
  `today` plus six days; `Dated`, `Undated`); and `root`: the item itself and its descendants.
* **Tree sort.** Rows are in tree order (by position, then id). With any filter other than
  the default, a match comes with all its ancestors (up to `root`), which are rows with
  `matched` false and `open` true, and every branch that holds a match is `open`. A match is
  never dropped because its branch is folded: folding is the front end's state, and the rows of
  a folded branch are still returned. A lost item (D21) is a root row after the others with
  `lost` true, and the rows below it are `lost` too, as the Tree drew them under "Lost and
  found". An unreadable file is no row (the page and `noted doctor` show it).
* **Other sorts** give a flat list of the matches only (`depth` 0, `matched` true, no
  ancestors): `Best` in the order of `Index::search` over the whole index (title hits first, the
  best first), and as `Tree` when there is no `text`; `Due` by due date with undated last, ties in
  tree order; `Updated` newest first; `Title` by title without case, ties by id.
* **The old views are presets.** `Preset::OpenTodos` is `kind=todo`, `state=open`, `sort=due`;
  `Blocked` and `Done` are the same with their state; `Overdue` is `kind=todo`, `due=overdue`,
  `sort=due`. For the same state, label and workflow and no text, the ids and their order are
  those of `Index::todos` for each of `TodoView` and `TodoSort`, and with a text and
  `sort=best` those of `Index::search`; the two older queries stay as they are for the CLI and
  the API. The one difference: `Todos` matched a text as a substring of the title, `Items` as
  `Index::search` does (fuzzy first), so a `/todos?q=` redirect can show more rows.
* **The codecs round-trip.** `from_query(to_query(f)) == f` for every filter, and
  `from_words(to_words(f)) == f` for every filter whose `root` is `None`. An unknown key, an
  unknown value and a malformed label are ignored, never an error (the address is the user's);
  `labels` is sorted and has no repeats; an empty `text` is `None`.

**Resources (v1.3; D43, D44; WP-145 declares `edit_resource`, WP-146 the rest).** The two
steps of the owner's request ("edit and delete a resource in both front ends", "a file as a
resource") are four ops, two pure functions and one new field. Every op takes the version its
author saw and refuses a stale one (`OpError::is_stale`); none appends an event (`add_resource`
and `remove_resource` do not either; `archived` stays the archive's).

```rust
// ops.rs (edit_resource) and ops/files.rs, which `ops` declares and re-exports
pub struct ResourcePatch {                // Default
    pub url: Option<String>,              // None: unchanged. A link's address; refused (Invalid) for a file
    pub title: Option<Option<String>>,    // None: unchanged; Some(None), or Some(Some("")) after trim: no title; refused (Invalid) for a file
}
pub fn edit_resource(store: &Store, id: &ItemId, resource: &str, patch: ResourcePatch, expect: Expect,
                     actor: &str) -> Result<Option<Change>, OpError>;   // Ok(None): the patch changes nothing, nothing is written

pub struct StoredFile {                   // Debug, Clone, PartialEq, Eq
    pub blob: Hash, pub size: u64, pub media_type: String,
    pub file_name: String,                // this upload's cleaned name (the stored description may be the first upload's)
}
pub fn clean_file_name(raw: &str) -> String;                              // pure, idempotent (§4.6)
pub fn media_type_for(file_name: &str, head: &[u8]) -> &'static str;      // pure (§4.6); `head`: the first FILE_HEAD_BYTES
pub fn seal_file(store: &Store, writer: BlobWriter, raw_name: &str, head: &[u8]) -> Result<StoredFile, OpError>;
pub fn import_file(store: &Store, path: &Path) -> Result<StoredFile, OpError>;
pub fn attach_file(store: &Store, id: &ItemId, file: &StoredFile, title: Option<String>, expect: Expect,
                   actor: &str) -> Result<(String, Change), OpError>;     // the new resource's id, as add_resource
```

* **`edit_resource`** changes the address of a link and the title of a link or a file, in one
  item write that checks `expect`. `UnknownResource` for an id that the item lacks. A new
  `url` must be an absolute `http` or `https` address (`Item::validate`); **the archived copy
  of the old address is dropped**: `archive` and `archived_at` are removed in the same write,
  because the copy is of a page that the link no longer names (the blob stays, the front ends
  say "archive it again" and offer it). A patch that equals the stored values writes nothing
  and returns `Ok(None)`, so Save without an edit is not a stale write waiting to happen.
  Reason for one op with two fields: both are one form (§10.2) and one prompt pair (§9), and
  one hash decides both. A resource's note is `set_resource_note`, as before.
* **An address as it is pasted (M11, WP-151).** `add_resource` and `edit_resource` rewrite the
  address they are given before they validate it and store the result, so that every front end
  takes what the address bar shows: the browser forms (the server receives the characters as
  typed, the field removes only CR and LF and trims ASCII white space, so the rule does the
  rest), `noted link`, the TUI's two address prompts (a paste into one drops CR, LF and TAB;
  every other single-line prompt turns them into spaces as before) and `noted archive --url`,
  which matches typed text against a stored address by the same rule. The rule is one pure
  function, `noted_core::item::address_as_pasted(raw: &str) -> String` (`item.rs`, beside
  `is_http_url`, which does not change; public so that a command can match typed text against a
  stored address), and `add_resource` and `edit_resource` apply it to the text of
  `NewResource::url` and `ResourcePatch::url` alone:

  | input | stored | why |
  |---|---|---|
  | white space or an ASCII control character around (any Unicode white space), a tab or a line break anywhere | dropped | a wrapped or padded paste |
  | a space inside the path, query or fragment | `%20` | what a browser sends |
  | each of `"` `<` `>` `` ` `` `{` `}` `\|` `^` `\` after the authority, and any other white space or control character there | `%XX` of its UTF-8 bytes, upper-case hex | the validator refuses exactly these. WHATWG's parser encodes only some of them in each component (a query keeps `{` `}` `|` `^` `` ` `` as typed) and reads `\` as `/` in a path; the rule encodes all nine everywhere (a server decodes them to what was typed) and does not turn `\` into `/` |
  | a `%` that is not followed by two hex digits | `%25` | it can only be a literal percent sign; refusing would turn a harmless paste into an error, and `%25` decodes back to what was typed |
  | a valid escape (`%7b`, `%2F`), non-ASCII text, `'`, `(`, `)`, `*`, `;`, `,`, `~`, `!`, `$`, query order, tracking parameters | unchanged | nothing is decoded, re-cased, re-ordered or cleaned |
  | scheme, authority (a space, a control character or `{` before the first `/`, `?` or `#`), no `://` | unchanged, then refused as today | the rule does not repair a host or a scheme |

  An address that `is_http_url` accepts is stored byte for byte, and the rule is idempotent: its
  output is returned unchanged, and (when the scheme and authority are valid) it passes
  `is_http_url`. `edit_resource` compares the *rewritten* address with the stored one: equal means
  no change (`Ok(None)`, nothing written, the archived copy kept); different writes it and drops
  the archive as above, unless the stored address too gives the same address when the rule is
  applied to it (a readable address that came by sync or a hand edit and only needs rewriting):
  that one is written in the rule's form and keeps its copy. `noted archive --url` finds every
  link whose stored address is the typed text or the form the rule gives it (the two name the
  same address). A refused address writes nothing and gives `Invalid` with the key `resources[n].url` as
  before; a stale `expect` is still answered first. Reading, whole-file edits, the server's PUT
  and sync are as strict and as tolerant as they were.
  **A title** of a resource is one line of at most `limits::MAX_TITLE_CHARS` (200) characters:
  `edit_resource` and `attach_file` refuse more, or a line break, as `Invalid` with the key
  `resources[n].title` (`Item::validate` checks no resource title length today and still does
  not: reading is tolerant). `edit_resource` also refuses to remove or blank the title of a
  **file** resource (`Invalid`, the same key): a file resource always has a name to show. That
  covers the places that draw a resource by `title` or else `url`, which is empty for a file
  (`pages/activity.rs`, `pages/item.rs` in the note page's heading, `noted-tui`'s `views/item.rs`,
  `views/editor.rs`, `views/items.rs`, which replaced `views/tree.rs`): none of them meets an untitled file that an op wrote. A
  file resource that a hand edit leaves untitled is drawn with an empty name next to its kind
  word and is not damage (`noted doctor` does not list it).
* **`seal_file`** finishes a `BlobWriter` (`Store::blob_writer`; the writer refuses more than
  `MAX_BLOB_BYTES` and discards its bytes when dropped), refuses zero bytes (`Invalid`, key
  `file`, "the file is empty": a browser sends an empty part when no file is chosen), and
  writes the description (§4.6) with `Expect::Absent`; a `Stale` there means the description
  exists and wins. It checks no item and is not a version-checked op: bytes and description
  are content-addressed, immutable and harmless without a reference. It returns what the
  caller needs to attach. A web upload streams into the writer (D45) and calls this;
  `import_file` is the same for a path.
* **`import_file`** takes a local path. It calls `std::fs::metadata(path)` (a symlink is
  followed) **before it opens anything**, and a path that is not a regular file (a directory, a
  device, a socket, a pipe) is `Invalid`, key `file`, with the path in the message: opening a
  FIFO for reading blocks until a writer appears, so the kind is never learnt from `open`. It
  opens only a regular file and checks again on the opened file (`File::metadata`) that it is
  regular and within the bound (`StoreError::TooLarge` above `MAX_BLOB_BYTES`, before any read,
  and again while copying, since a file can grow); a path swapped for a pipe between the two
  calls is not defended against. It copies in 64 KiB pieces into a `BlobWriter`, the first
  `FILE_HEAD_BYTES` kept as `head`, then `seal_file` with the path's last component as the raw name. An
  unreadable file is `Invalid` with the system's reason, never a panic. It runs on a worker
  thread in the TUI and in the CLI's main thread; it reads nothing but `path`.
* **`attach_file`** is one item write that checks `expect`: it adds a resource with `file` set,
  `title` as given or else `file.file_name`, no note, and raises `noted.toml` to schema 2 in
  the same batch when needed (the shared write path, §4.7). The blob must be in the store
  (`Store::has_blob`), else `Invalid`. **What is left when it is stale:** the bytes and the
  description from `seal_file` or `import_file`, unreferenced; the caller reports "the item
  changed; the file is stored, attach it again" and a retry with the new hash finds the same
  blob (no second copy). The caller may keep the `StoredFile` to retry without a re-upload;
  the web cannot, because a file input cannot be refilled (D45).
* **Delete** is `remove_resource`, unchanged, for a link and for a file. It leaves the blob
  (D44, Q23). `set_archive` refuses a file resource (`Invalid`, key `resources[n].archive`).
* **A file may be attached to several items**, and to the same item twice: the blob is one,
  the resources are two.
* **`OpError` is not extended.** Too large is `OpError::Store(StoreError::TooLarge { .. })`
  (HTTP 413 on an upload, 422 elsewhere, as `Issue::op` maps it today), a stale write is
  `Store(Stale)`, everything the author can fix is `Invalid(problems)` with the key `file` or
  `resources[n].…`, an I/O failure is `Store(Io)`.

| Op | Version it checks | Writes | A stale `expect` leaves |
|---|---|---|---|
| `edit_resource` | the item's hash | the item (and `noted.toml` never: no schema 2 content is new) | nothing |
| `seal_file` | none (immutable, content-addressed) | blob, description | n/a |
| `import_file` | none | as `seal_file` | n/a |
| `attach_file` | the item's hash | the item, `noted.toml` when raised | the blob and description, unreferenced |
| `remove_resource` | the item's hash | the item | nothing; the blob stays |

**A todo's stages (M11, D47; WP-153 declares `replace_stages`).** Every op takes the version its author saw and refuses a stale one
(`OpError::is_stale`); none appends an event. `OpError` is not extended: what the author can
fix is `Invalid(problems)` with the key of the part, a stale write is `Store(Stale)`.

```rust
// ops/stages.rs (WP-153)
pub struct StageDraft {                   // Debug, Clone, PartialEq, Eq
    pub key: String,                      // unique in the list, not empty: the form's `stage_key`
    pub id: Option<String>,               // Some: a stage that the item has; None: a new stage
    pub name: String,
    pub needs: Vec<String>,               // the `key`s of other drafts
}
pub fn replace_stages(store: &Store, id: &ItemId, drafts: Vec<StageDraft>, expect: Expect, actor: &str)
    -> Result<Option<Change>, OpError>;   // Ok(None): the result is what is stored, nothing is written
**Repositories (M12; D48 to D53; WP-172a declares `repository.rs`, WP-172b `ResourceKind` and the
format, WP-173 the ops).** The M11 declarations of this place (`Repository` with four parts,
`check_folder`, `check_web`, `RepositoryEdit`, `ResourcePatch::repository`, `open_url`) were never
built and are replaced. Every op takes the version its author saw and refuses a stale one
(`OpError::is_stale`); none appends an event. `OpError` is not extended: what the author can fix
is `Invalid(problems)` with the key of the part, a stale write is `Store(Stale)`.

```rust
// repository.rs (WP-172a; pure: no I/O, no process, no environment, except clone_dirs' readdir)
pub enum AddressKind { Https, Http, Ssh, ScpLike, GitHub }       // Copy
pub const HTTP_NOTICE: &str;     // one line, no full stop; printed by every front end that writes an `http` address (D49, Q50):
                                 // "this address uses http, which is not encrypted: what is fetched can be read and changed on
                                 //  the way, and the pin made from it is synced; use https if the host has it"
pub struct RepoInput { pub address: String, pub git_ref: Option<String> }   // Debug, Clone, PartialEq, Eq
impl RepoInput { pub fn parse(text: &str) -> Result<RepoInput, RepoError>; }  // trims, splits at the FIRST '#', checks both
pub struct RepoError(/* a lower-case sentence, no full stop */);              // Display, Error
pub fn check_address(address: &str) -> Result<AddressKind, RepoError>;        // D49, §4.2 rule 2
pub fn check_ref(git_ref: &str) -> Result<(), RepoError>;                     // §4.2 rule 2
pub fn check_pin(pin: &str) -> Result<(), RepoError>;                         // 40 or 64 lower-case hex
pub struct Repository<'a> { pub address: &'a str, pub git_ref: Option<&'a str>, pub pin: Option<&'a str> }
impl Repository<'_> {                     // each None when a stored part fails its check
    pub fn kind(&self) -> Result<AddressKind, RepoError>;
    pub fn clone_address(&self) -> Option<String>;        // what git receives: the address, or https://github.com/OWNER/REPO.git
    pub fn host(&self) -> Option<&str>;                   // for a title when there is none
    pub fn clone_command(&self, item: &ItemId, rid: &str) -> Option<String>;  // `noted repo clone 'ITEM' 'RID'`
    pub fn git_command(&self) -> Option<String>;          // the plain git commands of §10.2, for a person without noted
}
pub fn shell_quote(value: &str) -> String;                // single quotes always, an inner ' written '\''
pub fn clone_dir_name(item: &ItemId, rid: &str) -> Option<String>;    // `ITEMID-RID`; None unless both parse
pub fn clone_dirs(store: &Store) -> BTreeSet<String>;     // the names under .noted/repos; a readdir, no process

// ops.rs (WP-173), beside `edit_resource`
pub struct NewRepository { pub input: RepoInput, pub title: Option<String>, pub note: Option<String> }
pub struct RepositoryPatch {              // Default
    pub address: Option<String>,          // None: unchanged
    pub git_ref: Option<Option<String>>,  // None: unchanged; Some(None): the default branch
    pub title: Option<Option<String>>, pub note: Option<Option<String>>,   // as ResourcePatch::title
}
pub struct PinChange { pub address: String, pub git_ref: Option<String>, pub pin: Option<String> }
                                          // the reference the pin was found for; pin Some: set, None: clear
pub fn add_repository(store: &Store, id: &ItemId, new: NewRepository, expect: Expect, actor: &str)
    -> Result<(String, Change), OpError>;         // the new resource's id, as add_resource
pub fn edit_repository(store: &Store, id: &ItemId, resource: &str, patch: RepositoryPatch, expect: Expect,
    actor: &str) -> Result<Option<Change>, OpError>;   // Ok(None): nothing changes, nothing is written
pub fn pin_repository(store: &Store, id: &ItemId, resource: &str, change: PinChange, expect: Expect,
    actor: &str) -> Result<Option<Change>, OpError>;
```

* **`replace_stages`** (D47) is one item write through the shared write path. In this order:
  `expect` is checked as for every item write; the item must be a todo (`NotATodo`); then the
  draft is checked. **The refusals of a draft, in the order they are made** (the first problem
  only is reported, and nothing is written; `n` is the row of the draft, because a new stage has
  no id to name):

  1. an empty list: `LastStage`, no key;
  2. a `key` that is empty or used twice: `Invalid`, key `todo.stages[n].key`;
  3. an `id` that the item lacks: `UnknownStage`, no key (it carries the id);
  4. an `id` that two drafts name: `Invalid`, key `todo.stages[n].id` (`Item::validate` would
     refuse it with the same key; the draft check makes the sentence);
  5. row by row, `Invalid` with the key `todo.stages[n].needs` for a need that names no draft,
     for a need on the stage's own key, and for more than `MAX_STAGE_NEEDS` distinct needs; the
     last two are `graph::check_change`'s refusals (§5.2) made by row before any id exists, and
     they keep its rule that stored damage is not a refusal (§4.3 "The lock"): a kept stage that
     already needs itself, or already has more needs than the limit, is not refused for that
     unless the draft adds to them (a draft that has more distinct needs than the stage had).
     A need in a draft must be the `key` of a row of the same draft: a stored need that names no
     stage of the item is not echoed into a draft, because it is refused as an unknown key
     (`Invalid`, key `todo.stages[n].needs` with `n` the row that holds it), so a page builds
     each row's needs only from the rows it draws;
  6. a name is trimmed and checked by `Item::validate` in the shared write path, which refuses
     it when it is empty, has a line break or is over `MAX_STAGE_NAME_CHARS` (key
     `todo.stages[n].name`; `edit_stages` has no check of its own either);
  7. a cycle: `OpError::StageCycle { stages: Vec<String> }`, from `check_stages` below. `stages`
     holds the trimmed names of the stages along the cycle, in order, with the first name again
     at the end (its message is `stage cycle: A -> B -> A`). It has **no key and no row**, and
     names may repeat (two stages may both be named "Review"), so a front end shows the sentence
     and marks no row for it.

  The result then goes through `check_stages` and so `graph::check_change(Some(old), new)`
  (§5.2), as `edit_stages` does. The draft checks of row 5 make the same refusals first and by
  row, so a draft reaches `check_stages` only for a cycle; the key `todo.stages[ID].needs` that
  `check_stages` gives an unknown need or too many needs is the one of `edit_stages`, which has
  no rows. No status changes, so nothing is `Waiting`. The new list is the drafts in their order: a stage with an `id`
  keeps its `status` and `note` (and the keys of its table that this version does not know)
  and takes the draft's `name` and `needs` (mapped from keys to
  ids, then sorted and deduplicated as `Item::normalize` does), and its `updated` is set to now
  only when its name or needs changed, as `Rename` and `SetNeeds` set it; a stage with no `id`
  is `not_started`, with no note, a fresh id and `updated` now, as `Add` makes it. "Changed"
  is decided on the normal form of what is stored: the stored needs sorted, without repeats and
  without the stages that the draft removes (the shared write path drops those), and the stored
  name trimmed. So a draft that removes a stage that others need does not move the `updated` of
  those others when nothing else of them changed, and the item is the one the same steps of
  `edit_stages` write. A stage that is removed takes its status and note with it, and every
  need that named it is dropped by the shared write path (`clear_removed_stage_needs`).
  `todo.workflow` is not touched and `todo.state` is derived as always.
  **`Ok(None)`** is returned when the draft, in that normal form (names trimmed, needs sorted
  and without repeats, removed ids dropped), equals the stored list in the same normal form;
  nothing is written then, also when the stored bytes are not in normal form (hand-edited
  needs out of order or given twice, a padded name). Any other draft writes the whole list, and
  then `replace_stages` does two things that `edit_stages` and the other writes do not (they
  keep both; §4.3 allows removing a need): for **every stage it keeps, whether or not the draft
  changed that stage**, it writes the draft's trimmed name, which trims a padded stored name, and
  the draft's needs, which drops a stored need that names no stage of the item (a draft holds
  only needs that name its rows). The two differ in what counts as a change. Dropping such a need
  **is** a change of that stage's needs, because "changed" is decided on the stored needs with
  only the removed stages taken out: that stage's `updated` is set to the time of the write.
  Trimming a name is **not** a change: `updated` stays, and a padded name alone leaves a draft
  that is equal in all else `Ok(None)`, the name staying padded on disk until a write of the list
  trims it. So a todo that has a stored need naming no stage never gets `Ok(None)` from a draft
  that does not hold that need, as a page draws it: the first save from the stage page writes the
  item once, and the next is `Ok(None)`. With `Expect::Any`, a draft that became equal to the stored list
  between the op's two reads of the item is written as a save that changes nothing in meaning;
  every front end passes the hash it showed, so none sees this.
  **Events** are those of every stage op, because `replace_stages` goes through `change()` as
  `edit_stages` does: no `stage` event (no status changes, §4.4); one `state` event (`from`, `to`)
  when the derived state of the todo changes (a draft that removes the last unfinished stage
  finishes the todo: `state open→done`; a draft that adds a stage to a done todo reopens it:
  `state done→open`), appended to the item's log in the same batch; and no `labels` event, which
  the shared write path writes only when the label set changed and `replace_stages` does not
  touch labels (a done todo keeps its column label, D28). **The page asks the author before a stage that has a status
  other than `not_started` or a note goes (the box `drop`, D47); the op does not, as
  `edit_stages` `Remove` does not.** Nothing is saved partly: a refusal anywhere writes nothing.
* **`add_repository`** is one item write that checks `expect`: it adds a resource with `git` and
  `git_ref` from `input`, `title` and `note` as given, **no pin**, no `url`, no `file`, and raises
  `noted.toml` to schema 3 in the same batch when the store is below it (the shared write path,
  §4.7). White space at both ends of every text is trimmed and a blank part is absent; then
  `check_address` and `check_ref` (`Invalid`, keys `resources[n].git`, `.git_ref`); a title is one
  line of at most `MAX_TITLE_CHARS` characters and optional (`Invalid`, key `resources[n].title`).
  `git` is stored as typed. A repository that equals one already on the item is added again: the
  author may want two titles, and the op does not guess. None of the three ops appends an event
  of its own; the shared write path's `state` event for a todo whose stored state is stale is
  appended as for `add_resource`.
* **`edit_repository`** changes the address, the reference, the title and the note in one write
  that checks `expect`. `UnknownResource` for an id the item lacks, `Invalid` (key
  `resources[n].git`, "a link is not a repository") for one that is not a repository. A new
  address or reference passes the checks above. **When the address or the reference changes, the
  pin is dropped in the same write** (a pin names a commit of the old reference; the front ends
  say so before the save). A patch that equals the stored values writes nothing and returns
  `Ok(None)`. An address or reference of the patch is compared with the stored one after both
  are trimmed, a blank reference being absent, so a form that sends back a stored part that has
  white space at an end, or a blank stored reference, changes nothing and keeps the stored bytes
  and the pin (R173-1). A patch that touches only the title or the note checks no stored part and
  leaves the three keys as they are, even when one fails its check (§4.2 rule 3). The write
  expects the hash that the op's own first read saw, also under `Expect::Any`: a write that lands
  between the two is `Stale`, here and in `pin_repository`.
* **`pin_repository`** is the only op that writes `git_pin`, one write that checks `expect`. It
  refuses (nothing is written): an absent resource (`UnknownResource`), a resource that is not a
  repository (`Invalid`), an `address` or `git_ref` of the `PinChange` that is not the stored one
  (`Invalid`, key `resources[n].git`, `the reference changed`), so that a commit found for one
  reference cannot be written under another, and a pin that fails `check_pin` (`Invalid`, key
  `resources[n].git_pin`). `pin: None` clears the pin. A change that equals the stored pin writes
  nothing and returns `Ok(None)`. Callers: `noted-git`'s actions (§5.8), the CLI, the TUI's git
  job; **the browser has no way to write a pin** (R6).
* **`set_archive` and `edit_resource` refuse a repository** (`Invalid`: an archive of a git
  address is not offered, and `edit_resource` is for links and files); `remove_resource` and
  `set_resource_note` work unchanged for every kind. `update_item` is untouched.
* **`Repository::clone_command()`** returns `None` when a stored part fails its check (reading is
  tolerant, §4.2 rule 3, so a hand-edited or merged `git = "--upload-pack=…"` is stored, shown
  and passed to this function, and quoting would not make it safe: `'--upload-pack=touch x'` is
  still one option of `git clone`); the page, the TUI and the CLI then show the address as text
  with the diagnostic and offer no Copy. Otherwise it is `noted repo clone 'ITEM' 'RID'` with the
  full item id (unambiguous). **`git_command()`** is for a person who has no noted: the GitHub
  form expanded by `clone_address()`, DIR the last path segment without `.git` (else `repo`: when
  that is empty or does not start with a letter, a digit or `_`, so that `.`, `.hidden` and `-x`
  are never a directory name), and with `shell_quote` on every value:
  `git clone --branch='REF' -- 'ADDRESS' 'DIR' && git -C 'DIR' switch --detach -- 'PIN^{commit}'`,
  the branch part only with a reference and the `switch` part only with a pin (`^{commit}` is
  inside the quotes: it makes git read the pin as an object id, so a branch or tag of the clone
  that is named like it cannot take its place). **Quoting, stated
  once:** every value is written in single quotes, always and not only when it holds a special
  character, with every inner `'` written `'\''` (a bare word that starts with `=` (zsh) or `~`
  is expanded, and one rule needs no list of safe characters); it is POSIX quoting, read alike by
  sh, bash and zsh for any value, and by fish for a value without `\`, the one character that
  fish reads inside quotes; every value of these two functions has passed a check that refuses
  `\`, so the text is read alike by all four (PowerShell and cmd are not covered). ADDRESS and DIR follow `--`, REF cannot start with `-`
  (`check_ref`) and is joined to `--branch=`. Both functions are pure; the browser, the TUI and
  the CLI print their text.

| Op | Version it checks | Writes | A stale `expect` leaves |
|---|---|---|---|
| `replace_stages` | the item's hash | the item | nothing |
| `add_repository` | the item's hash | the item, `noted.toml` when raised to 3 | nothing |
| `edit_repository` | the item's hash | the item (the pin dropped when the address or reference changes) | nothing |
| `pin_repository` | the item's hash, and the address and reference it names | the item | nothing; the clone stays |

### 5.5 `noted-sync`

```rust
// remote.rs
pub trait Remote {                        // HttpRemote and, in tests, an in-process double
    fn url(&self) -> &str;                // the base URL, as stored in local.toml and state.json
    fn info(&self) -> Result<proto::Info, RemoteError>;
    fn changes(&self, since: u64, limit: usize) -> Result<proto::ChangePage, RemoteError>;
    fn get_doc(&self, path: &DocPath) -> Result<Option<(Vec<u8>, Hash)>, RemoteError>;   // None = absent or deleted
    fn put_doc(&self, path: &DocPath, bytes: &[u8], expect: Expect) -> Result<proto::Written, RemoteError>;
    fn delete_doc(&self, path: &DocPath, expect: Expect) -> Result<proto::Written, RemoteError>;
    fn has_blob(&self, h: &Hash) -> Result<bool, RemoteError>;
    fn get_blob(&self, h: &Hash, out: &mut dyn std::io::Write) -> Result<bool, RemoteError>;   // false = no such blob
    fn put_blob(&self, h: &Hash, body: &mut dyn std::io::Read, size: u64) -> Result<(), RemoteError>;
}
pub enum RemoteError {                    // not Clone
    Stale { path: DocPath, current: Option<Hash> },        // 412
    Unauthorized,                                          // 401
    Rejected { status: u16, code: String, message: String },   // another error answer (413, 422, 428, 5xx, …)
    Transport(String),                    // the server was not reached: DNS, connection, TLS, timeout
    Protocol(String),                     // an answer this client does not understand, or a call the protocol forbids
    Io(std::io::Error),                   // #[from]; reading the body to send or writing the received one
}
pub struct HttpRemote { /* url, token, ureq::Agent */ }   // Clone; custom Debug prints only the URL
impl HttpRemote {
    pub fn new(url: &str, token: Option<&str>) -> Result<HttpRemote, RemoteError>;   // connects to nothing yet
}
impl Remote for HttpRemote { /* … */ }
pub fn open_remote(store: &Store)
    -> Result<HttpRemote, SyncError>;   // URL from local.toml, token from credentials.toml
pub fn fetch_blob(store: &Store, remote: &dyn Remote, hash: &Hash) -> Result<bool, SyncError>;

// engine.rs
pub struct SyncOptions { pub dry_run: bool, pub blobs: BlobPolicy, pub actor: String }
pub struct SyncReport {                   // Default; serde
    pub pulled: usize,                    // docs taken from the server (merges not counted)
    pub pushed: usize,
    pub merged: usize,
    pub parked: Vec<Parked>,              // the local versions that lost a conflict in this run
    pub recovery: BTreeSet<PathBuf>,      // **Changed:** SYNC-2: store-relative recovery locations
    pub rounds: u32,
    pub pending: Vec<DocPath>,            // local/base differences, active unacknowledged or stale writes
    pub actions: Vec<SyncAction>,         // what happened per doc, in order
    pub dry_run: bool,
}
pub struct SyncAction { pub path: DocPath, pub kind: ActionKind }               // serde
pub enum ActionKind { Pulled, DeletedLocal, Merged, Parked, Pushed, DeletedRemote }   // Copy; serde snake_case
pub struct SyncStatus {                   // serde; read without contacting the server
    pub remote: Option<String>, pub last_sync: Option<jiff::Timestamp>, pub last_seq: u64,
    pub pending: Vec<DocPath>,            // local/base differences and active unacknowledged writes
    pub parked: Vec<Parked>,              // oldest first
}
pub enum SyncError {                      // not Clone
    NoRemote,
    WrongStore { local: ItemId, remote: ItemId },
    Unsupported { what: &'static str, found: u32, supported: u32 },   // what: "protocol" or "schema";
                                          // v1.2 adds "server schema": the local store's schema is
                                          // above the server's `max_schema` (§4.7, §7.2 step 1)
    Inconsistent { path: DocPath, needs: u32, server: bool },   // v1.2: PATH needs schema 2 under a noted.toml
                                          // that states 1; M12 (D50): `needs` is the level, 2 or 3, and the
                                          // message `PATH needs schema N; run noted doctor --fix …` says it;
                                          // server false: the local store (checked
                                          // before any transfer, and again after a retry that the
                                          // server's noted.toml allows), true: the server's own
                                          // noted.toml does not allow a doc it served (pulled or
                                          // cloned); "run `noted doctor --fix`" (on the server's
                                          // store) (§4.7, §7.2 "Retry")
    Remote(RemoteError),                  // #[from]
    Store(StoreError),                    // #[from]
    State { path: PathBuf, reason: String },   // a file under .noted/ that sync owns cannot be understood
    NoSuchConflict(String),
    NotEmpty(PathBuf),                    // clone_store into a directory that is not empty
    Io(std::io::Error),                   // #[from]
}
pub fn sync(store: &Store, remote: &dyn Remote, opts: &SyncOptions) -> Result<SyncReport, SyncError>;   // §7.2
pub fn status(store: &Store) -> Result<SyncStatus, SyncError>;

// state.rs (not re-exported at the crate root: `noted_sync::state::…`)
pub struct SyncState {                    // serde: .noted/sync/state.json (§4.6)
    pub schema: u32, pub remote: String, pub store_id: ItemId, pub last_seq: u64,
    pub last_sync: Option<jiff::Timestamp>, pub docs: BTreeMap<DocPath, DocState>,
}
pub struct DocState { pub hash: Hash }    // serde
impl SyncState {
    pub fn load(store: &Store) -> Result<Option<SyncState>, SyncError>;   // None = never synced
    pub fn save(&self, store: &Store) -> Result<(), SyncError>;           // atomic
}
pub fn read_base(store: &Store, path: &DocPath) -> Result<Option<Vec<u8>>, SyncError>;
pub fn write_base(store: &Store, path: &DocPath, bytes: Option<&[u8]>) -> Result<(), SyncError>;   // None removes it
pub fn load_token(store: &Store) -> Result<Option<String>, SyncError>;    // .noted/credentials.toml
pub fn save_token(store: &Store, token: Option<&str>) -> Result<(), SyncError>;   // mode 0600; None removes it

// conflicts.rs (§7.4)
pub struct Parked {                       // serde: meta.json, plus the directory name as `id`
    pub id: String, pub path: DocPath, pub at: jiff::Timestamp,
    pub base: Option<Hash>, pub local: Hash, pub remote: Hash,
    pub conflicts: Vec<Conflict>,
}
pub struct ParkedContent { pub meta: Parked, pub local: Vec<u8>, pub remote: Vec<u8> }
pub fn conflicts(store: &Store) -> Result<Vec<Parked>, SyncError>;        // oldest first
pub fn read_conflict(store: &Store, id: &str) -> Result<ParkedContent, SyncError>;
pub fn restore_conflict(store: &Store, id: &str, actor: &str) -> Result<Change, SyncError>;
pub fn drop_conflict(store: &Store, id: &str) -> Result<(), SyncError>;

// clone.rs
pub fn clone_store(remote: &dyn Remote, dir: &Path, device: &str) -> Result<Store, SyncError>;
```

Rules:

* `put_doc` sends `Expect::Hash` as `If-Match` and `Expect::Absent` as `If-None-Match: *`;
  `Expect::Any` is not allowed by the protocol and gives `RemoteError::Protocol` without a
  request. `delete_doc` needs `Expect::Hash`.
* `HttpRemote::get_blob` checks the size and hash while streaming. Bytes written to its output
  before an error are provisional. Eager sync and lazy open share `remote::fetch_blob`: `true`
  means verified content is available locally (no network for a cache hit); `false` means the
  server lacks it. The helper publishes only after a successful GET and blob writer hash check,
  including with other `Remote` implementations. It changes no doc, base or cursor.
* `HttpRemote::new` takes the base URL without `/api/v1`. `token` is `None` for a server that
  runs without auth on loopback. The agent is built with the `ring` provider (§3).
* `save_token(Some(...))` binds the token to the currently configured canonical base URL
  (`remote` and `token` in the private credentials file); it requires a configured remote.
  `open_remote` reads that URL once and uses a token only for an exact match. On remote change
  or for a legacy token-only file, log in again to replace the binding. `save_token(None)`
  clears it even after remote removal. Redirects do not carry credentials.
  Opening or displaying an endpoint rejects its bound bearer token anywhere in the canonical
  URL, either literally or after URL percent decoding. Other escaped path bytes keep their
  original formatting. Server error fields containing the token in either form are redacted.
* A changes page is bounded by entry count, not the document byte limit. The HTTP client
  decodes it while reading and can request fewer entries at the same cursor when a page
  exceeds its transport memory budget.
* A failed `sync` leaves done what was done; running it again continues from the hashes on disk.
  A dry run writes nothing on either side and reports in `actions` what would happen.
* `write_base` precedes `SyncState::save`. Sync serializes its per-path checkpoint, bases, state
  and parked versions with a device-state lock independent of the store writer lock. On restart
  it finishes an interrupted base/state replacement using the checkpoint's saved remote bytes.
* `restore_conflict` writes the parked local version over the current doc as a new local edit
  and removes the parked conflict; the next sync pushes it.
* `clone_store` wants `dir` missing or empty. It writes every doc and blob of the remote, the
  sync state and a `.noted/local.toml` that names `device` and `remote.url()`. It does not store
  the token; the caller does that with `save_token`.
* Tests that need a server use `noted_server::start` with port 0 and live under
  `crates/noted-sync/tests/` (§3).
* **Changed (M12, D50):** `HttpRemote` sends `proto::SCHEMA_HEADER: 3`, the constant
  `config::SCHEMA` (`remote.rs:156`). The checks below that say "while the local `noted.toml`
  states 1" run **while it states less than `SCHEMA`** and compare levels; `check_info` accepts
  `Info.schema` in `MIN_SCHEMA ..= SCHEMA`; `check_capacity` compares the local schema with
  `Info.max_schema`. **Sync never runs `git` and never reads or writes a clone** (§4.7, D51): a
  repository is a plain item. The blob collection reads only `archive` and `file`.
* **Changed (v1.2, §4.7):** `HttpRemote` sends `proto::SCHEMA_HEADER: 2` on every request.
  The private `check_info` becomes `check_info(info, local: Option<(ItemId, u32)>)`: the local
  store's id and schema for `sync` (read from the same snapshot as a dry run's), `None` for
  `clone_store`, which has no local store; the wrong-store check stays; it reads no doc.
  Before the first transfer of a sync, while the local `noted.toml` states 1, the engine calls
  `Store::inconsistent_docs` and stops with `Inconsistent { path, server: false }` for the
  first; the per-doc `validate` of a push asks `required_schema` again, so a doc changed
  after that check is still refused. A pulled doc still refused with `NeedsSchema` after the
  server's `noted.toml` was taken stops the sync with `Inconsistent { path, server: true }`
  only when that `noted.toml` does not allow the fetched bytes; otherwise the local store is
  checked again and the sync stops with `Inconsistent { path, server: false }` or
  `NeedsSchema` (§7.2 "Retry"). The message of `Inconsistent` for a doc of level 2 is "PATH needs
  schema 2; run `noted doctor --fix` on the server store" (the local store on the local side); for a doc that
  needs schema 3 or more it is "PATH needs schema 3; the server store needs a version of noted
  that has repositories before `noted doctor --fix` can raise it", because the build that runs
  the server's store is not known and may not know level 3 (M12, WP-171); on the local side it is
  "PATH needs schema 3; run `noted doctor --fix` on the local store", because the build that says
  so has repositories (R172b-4). Neither check looks at the `needs` diagnostics: a dangling need or a cycle is pushed
  and pulled like any valid item (§4.2). `restore_conflict` goes through `Store::write`, so restoring a parked
  `noted.toml` of a lower schema is refused with `SchemaDown`, and the parked copy stays; it
  checks the install rules on the parked bytes before it writes `restore.before` or
  `restore.json`, so a refused restore leaves neither behind, and when the store refuses
  later (a race) it removes the `restore.json` it wrote, as it does on `Stale`. "Writes
  nothing" for sync means no synced doc, base or cursor; the private recovery files under
  `.noted/` (parks, `conflicts/unacknowledged/`, `restore.*`) follow the rules of §7.2.
  `clone_store` checks the fetched `noted.toml` before it writes it into the staging
  directory (its `required_schema` above the schema it states is `Inconsistent { path,
  server: true }`), installs every other doc through the pull and its install rules, and, as
  in v1.1, publishes the staged clone by rename only when every doc is installed; a failed,
  refused or racing clone leaves no store at `dir`.

### 5.6 `noted-archive`, `noted-server`, `noted-tui`

#### `noted-archive`

```rust
// lib.rs
pub struct ArchiveOptions { pub max_bytes: u64, pub timeout: Duration, pub allow_private: bool,
                            pub command: Vec<String>, pub user_agent: String }
// Default: the bounds of D22, public addresses only, the built-in archiver, "noted/<version>"
impl ArchiveOptions {
    pub fn from_config(config: &ArchiveConfig, allow_private: bool) -> ArchiveOptions;   // §8: use only host-approved argv
}
pub struct Archived { pub blob: Hash, pub media_type: String, pub title: Option<String>, pub warnings: Vec<String> }
pub enum ArchiveError {                   // not Clone; no successful archive, blob bytes may already exist
    BadUrl(String),                       // reason without rejected input
    Forbidden { url: String, addr: std::net::IpAddr },     // the address rules of §8 step 1
    Resolve { host: String, reason: String },
    ResolverBusy,                         // all archive resolver workers are occupied (§8)
    TooManyRedirects,
    TooLarge { limit: u64 },
    Timeout(Duration),
    Http { url: String, status: u16 },
    Fetch { url: String, reason: String },                 // connection, TLS or a broken answer
    Command(String),                      // the external archiver did not start, failed or wrote no output
    Store(StoreError),                    // #[from]
    Io(std::io::Error),                   // #[from]
}
pub fn archive_url(store: &Store, url: &str, opts: &ArchiveOptions)
    -> Result<Archived, ArchiveError>;   // §8, steps 1–5
pub fn archive_url_with(store: &Store, url: &str, opts: &ArchiveOptions, fetcher: &dyn Fetch)
    -> Result<Archived, ArchiveError>;    // the same with the HTTP layer of the caller (tests)

// fetch.rs
pub struct FetchRequest { pub url: Url, pub addrs: Vec<IpAddr>,           // addrs: resolved and checked already
                          pub max_bytes: u64, pub timeout: Duration, pub user_agent: String }
pub struct FetchResponse { pub status: u16, pub location: Option<String>,
                           pub content_type: Option<String>, pub body: Vec<u8> }
pub trait Fetch: Send + Sync {
    fn resolve(&self, host: &str) -> Result<Vec<IpAddr>, ArchiveError>;   // an IP literal resolves to itself
    fn resolve_with_timeout(&self, host: &str, timeout: Duration) -> Result<Vec<IpAddr>, ArchiveError>; // defaults to resolve; blocking resolvers override
    fn get(&self, request: &FetchRequest) -> Result<FetchResponse, ArchiveError>;   // one GET; follows no redirect
    fn get_counted(&self, request: &FetchRequest) -> Result<FetchResponse, FetchFailure>; // default delegates to get
}
pub struct FetchFailure { pub error: ArchiveError, pub body_bytes: u64 }   // Debug, not Clone; charge on failure
pub struct HttpFetcher { /* private */ }  // Default; the system resolver and ureq
impl HttpFetcher { pub fn new() -> HttpFetcher; }
impl Fetch for HttpFetcher { /* … */ }

// guard.rs
pub fn is_public(addr: IpAddr) -> bool;
pub fn check(url: &Url, addrs: &[IpAddr], allow_private: bool) -> Result<(), ArchiveError>;

// inline.rs
pub struct Asset { pub media_type: String, pub body: Vec<u8> }
pub struct Inlined { pub html: String, pub title: Option<String>, pub warnings: Vec<String> }
pub fn readable_html(bytes: &[u8]) -> String; // inert body text for terminal preview
pub fn inline_html(html: &str, source: &Url, at: jiff::Timestamp,
                   fetch_asset: &mut dyn FnMut(&Url) -> Result<Asset, String>) -> Inlined;   // pure but for the callback
```

The fetcher must connect to one of `FetchRequest::addrs` and must not resolve the host again:
the addresses were checked, a second lookup could give others. Redirects are followed by the
archiver, hop by hop, each one resolved and checked. `inline_html` calls `fetch_asset` once per
distinct absolute asset URL; an `Err` holds the warning for that asset, which becomes inert.

#### `noted-server`

```rust
// lib.rs
pub struct ServeConfig { pub store: Store, pub bind: String, pub config: ServerConfig,
                         pub allow_hosts: Vec<String>, pub open_browser: bool }
pub struct RunningServer { /* private */ }                               // not Clone
impl RunningServer {
    pub fn local_addr(&self) -> SocketAddr;                              // the real port when the bind had port 0
    pub fn url(&self) -> String;                                         // public HTTPS origin, else local HTTP URL
    pub async fn shutdown(self) -> anyhow::Result<()>;                   // as on SIGTERM (§10.1), then waits
    pub async fn wait(self) -> anyhow::Result<()>;
}
pub async fn start(cfg: ServeConfig) -> anyhow::Result<RunningServer>;   // binds, then returns
pub async fn serve(cfg: ServeConfig) -> anyhow::Result<()>;              // start + Ctrl-C / SIGTERM + wait

// config.rs (§10.1)
pub const DEFAULT_BIND: &str = "127.0.0.1:7890";
pub const FILE_NAME: &str = "server.toml";
pub struct ServerConfig {                 // Default; serde; unknown keys are errors
    pub bind: Option<String>, pub base_url: Option<String>, pub allow_hosts: Vec<String>,
    pub users: Vec<UserEntry>, pub tokens: Vec<TokenEntry>, pub archive: ArchiveSection,
}
pub struct UserEntry { pub name: String, pub password_hash: String }     // argon2id, PHC form
pub struct TokenEntry { pub name: String, pub sha256: String }           // 64 lower-case hex digits
pub struct ArchiveSection { pub allow_private: bool, pub max_bytes: Option<u64> } // defaults: false, 50 MiB
impl ServerConfig {
    pub fn parse(bytes: &[u8]) -> Result<ServerConfig, FormatError>;
    pub fn to_bytes(&self) -> Vec<u8>;
    pub fn load(path: &Path) -> Result<ServerConfig, ConfigError>;       // a missing file gives the defaults
    pub fn save(&self, path: &Path) -> Result<(), ConfigError>;          // atomic, mode 0600
}
pub fn resolve_path(flag: Option<&Path>, env: Option<&Path>, store_dir: &Path) -> PathBuf;
// --config, else NOTED_CONFIG, else <store>/.noted/server.toml

// app.rs
pub struct AppState { /* Arc */ }         // Clone; no Debug
impl AppState {
    pub fn new(cfg: &ServeConfig) -> anyhow::Result<AppState>;           // checks D18, builds the index; binds nothing
    pub fn store(&self) -> &Store;                                       // use it only inside `blocking`
    pub fn config(&self) -> &ServerConfig;
    pub async fn index(&self) -> Result<Arc<Index>, StoreError>;          // fresh through the journal head; D19
    pub async fn index_at_head(&self) -> Result<(Arc<Index>, u64), StoreError>;
                                                                         // v1.2: index() and the journal seq it
                                                                         // holds every change through (move_card)
    pub fn dashboard(&self) -> pages::layout::Dashboard;                // store name and remote navigation
    pub async fn blocking<T, F>(&self, f: F) -> T
        where F: FnOnce(&Store, &Index) -> T + Send + 'static, T: Send + 'static;   // D19
    pub fn has_remote(&self) -> bool;
    pub fn remote(&self) -> Result<Arc<dyn Remote + Send + Sync>, SyncError>;
    pub fn fetcher(&self) -> Arc<dyn Fetch>;
    pub fn with_remote(self, remote: Arc<dyn Remote + Send + Sync>) -> AppState;    // tests
    pub fn with_fetcher(self, fetcher: Arc<dyn Fetch>) -> AppState;                 // tests
}
pub fn routes() -> Router<AppState>;      // every route of §7.1 and §10.2; complete since WP-00
pub fn router(state: AppState) -> Router; // routes + state + the layers of §10.1
pub async fn root() -> Redirect;                                         // GET /  →  /board
pub async fn healthz(State(state): State<AppState>) -> Response;         // GET /healthz

// auth.rs
pub const SESSION_COOKIE: &str = "noted_session";
pub const CSRF_FIELD: &str = "csrf";
pub struct SignedIn { pub actor: String, pub csrf: String }              // extractor (FromRequestParts)
pub struct BearerAuth { pub actor: String }                              // shared API identity extractor; rejection 401
pub struct CsrfForm<T>(pub T);                                           // extractor (FromRequest), T: DeserializeOwned
pub struct NoFields {}                                                   // the T of a form with no field but csrf
pub struct AuthError(pub String);
pub fn hash_password(password: &str) -> Result<String, AuthError>;       // argon2id, PHC form
pub fn verify_password(hash: &str, password: &str) -> bool;
pub fn new_token() -> (String, String);                                  // (token, its SHA-256 in hex)
pub fn check_token(state: &AppState, token: Option<&str>) -> Option<String>;   // the name of the token

// guard.rs
pub async fn host_check(State(state): State<AppState>, req: Request, next: Next) -> Response;   // middleware
pub async fn security_headers(req: Request, next: Next) -> Response;                            // middleware
pub fn host_allowed(host: &str, allowed: &[String], loopback: bool) -> bool;
pub fn same_site(headers: &HeaderMap) -> bool;

// render.rs
pub struct RenderCtx<'a> { pub index: &'a Index, pub resources: &'a [Resource] }   // Copy
pub fn render_markdown(body: &str, ctx: &RenderCtx<'_>) -> String;       // sanitized HTML

// assets.rs, events.rs
pub struct Asset { pub name: &'static str, pub media_type: &'static str, pub bytes: &'static [u8] }
pub const ASSETS: [Asset; 4];             // app.css, app.js, manifest.webmanifest, icon.svg
pub async fn asset(Path(name): Path<String>, headers: HeaderMap) -> Response;            // GET /static/{name}
pub async fn page_events(State(state): State<AppState>, user: SignedIn, headers: HeaderMap) -> Response; // GET /events
pub fn stream(state: &AppState, with_paths: bool) -> Response;           // the SSE response of both event routes

// api.rs: one handler per route of §7.1
pub use crate::auth::BearerAuth as Bearer; // WP-41 opts in to dispatch with this alias, replacing its stub struct and extractor
pub enum ApiError { Unauthorized, NotFound, PreconditionRequired, BadRequest(String),
                    UploadBusy, UploadTimeout, Store(StoreError) }   // IntoResponse: the error body of §7.1
pub async fn info(State<AppState>, Bearer) -> Result<Response, ApiError>;
type WirePath = Result<Path<String>, PathRejection>;   // rejected path → JSON 404
pub async fn changes(State<AppState>, Bearer, Result<Query<ChangesQuery>, QueryRejection>) -> Result<Response, ApiError>; // rejected query → JSON 400
pub async fn get_doc(State<AppState>, Bearer, WirePath) -> Result<Response, ApiError>;
pub async fn put_doc(State<AppState>, Bearer, WirePath, HeaderMap, Body) -> Result<Response, ApiError>;
pub async fn delete_doc(State<AppState>, Bearer, WirePath, HeaderMap) -> Result<Response, ApiError>;
pub async fn get_blob(State<AppState>, Bearer, WirePath, Method, HeaderMap) -> Result<Response, ApiError>;   // GET and HEAD
pub async fn put_blob(State<AppState>, Bearer, WirePath, Body) -> Result<Response, ApiError>;
pub async fn events(State<AppState>, Bearer) -> Result<Response, ApiError>;

// pages/layout.rs
pub enum Tab { Board, Tree, Todos, Search, Sync, Workflows, Add }               // Copy
pub struct Dashboard { pub name: Arc<str>, pub has_remote: bool }
pub struct Layout<'a> { pub title: &'a str, pub tab: Option<Tab>,
                        pub user: Option<&'a SignedIn>, pub store: Dashboard }
pub fn page(layout: &Layout<'_>, content: maud::Html) -> maud::Html;    // the frame of §10.3
pub fn csrf_field(user: &SignedIn) -> maud::Html;
pub fn progress(progress: Progress) -> maud::Html;
pub enum BoardState { NotStarted, InProgress, Blocked, Done, Cancelled }
pub fn board_state(entry: &Entry) -> Option<BoardState>;                // None for a note
pub fn state_words(state: BoardState) -> &'static str;
pub fn stage_words(status: StageStatus) -> &'static str;
pub fn state_badge(state: BoardState) -> maud::Html;
pub fn stage_badge(status: StageStatus) -> maud::Html;
pub fn kind_glyph(kind: Kind) -> maud::Html;
pub fn item_ref(index: &Index, entry: &Entry) -> maud::Html;
pub fn breadcrumb(index: &Index, id: &ItemId, title: &str) -> maud::Html;
pub fn tags(values: &[String]) -> maud::Html;
pub fn due_date(due: Option<jiff::civil::Date>, today: jiff::civil::Date) -> maud::Html;
pub fn card(content: maud::Html) -> maud::Html;
pub fn filter_pill(href: &str, label: &str, current: bool) -> maud::Html;
pub enum PageError { NotFound, BadRequest(String), Op(OpError), Store(StoreError),
                     Sync(SyncError), Archive(ArchiveError) }            // IntoResponse: an error page
pub fn not_implemented(what: &str, tab: Tab, store: Dashboard) -> Response;                          // 501; the body of a stub handler
```

The page handlers. Each is
`pub async fn name(State<AppState>, SignedIn, …) -> Result<Response, PageError>`; the table shows
the extractors that follow `SignedIn`. The form and query types are structs of the same module
with one public `String`, `Option<String>` or `Vec<String>` field per form field; the handler
parses the values and answers a bad one with the form and status 422.
**Changed:** `ItemForm` also has a default-false `bool`, `escaped_body`. The edit form sends
`escaped_body=true` only for the reversible NUL representation of §4.2 and carries it through
validation and stale comparisons (DATA-2, CONF-1).
**Changed (v1.3):** `ItemForm` also has `clear: Option<String>`, the field of the Due pop-over's
"Clear" button (`name=clear`, `value=1`). It is read only with `intent=due`: when present it
wins over a typed `due` (the date is removed, and a stale save draws the form again with the
date field empty); absent, `due` is read as before.

| Module | Handler | Route | Further extractors |
|---|---|---|---|
| `pages::login` | `login_form` | `GET /login` | no `SignedIn`; `Query<LoginQuery>` (`next`) |
| | `login` | `POST /login` | no `SignedIn`; `Request` (check origin, then extract `axum::Form<LoginForm>`: `name`, `password`, `next`) |
| | `logout` | `POST /logout` | `HeaderMap` (identifies the cookie to revoke), `CsrfForm<NoFields>` |
| `pages::board` | `board` | `GET /board` | WP-81 adds the filters; initially a framed 501 |
| `pages::tree` | `tree` | `GET /tree` | |
| | `subtree` | `GET /tree/{id}` | `Path<String>` |
| `pages::item` | `show` | `GET /items/{id}` | `Path<String>` |
| | `new_form` | `GET /items/new` | `Query<NewQuery>` (`parent`, `kind`) |
| | `create` | `POST /items` | `CsrfForm<ItemForm>` (`hash`, `parent`, `kind`, `workflow`, `title`, `tags`, `due`, `body`; M11: `then`, the value `stages` redirects a created todo to `/items/{id}/workflow`, any other value or none to the item as before) |
| | `edit_form` | `GET /items/{id}/edit` | `Path<String>` |
| | `update` | `POST /items/{id}` | `Path<String>`, `CsrfForm<ItemForm>` |
| | `move_item` | `POST /items/{id}/move` | `Path<String>`, `CsrfForm<MoveForm>` (`hash`, `action` = `up`, `down` or `to`, `parent`) |
| | `delete` | `POST /items/{id}/delete` | `Path<String>`, `CsrfForm<DeleteForm>` (`hash`, `mode` = `subtree` or `reparent`) |
| | `add_resource` | `POST /items/{id}/resources` | `Path<String>`, `CsrfForm<ResourceForm>` (`hash`, `url`, `title`, `archive`); body by WP-52 |
| | `archive_resource` | `POST /items/{id}/resources/{rid}/archive` | `Path<(String, String)>`, `CsrfForm<ArchiveForm>` (`hash`); body by WP-52 |
| | `edit_resource` | `POST /items/{id}/resources/{rid}` | v1.3 (D44). `Path<(String, String)>`, `CsrfForm<ResourceEditForm>` (`hash`, `url` for a link, `title`); `ops::edit_resource`; redirect to `/items/{id}#resource-{rid}`; 409 and 422 draw the item page with the resource's edit pop-over open, the typed text and `data-unsaved` |
| | `delete_resource` | `POST /items/{id}/resources/{rid}/delete` | v1.3. `Path<(String, String)>`, `CsrfForm<DeleteResourceForm>` (`hash`); `ops::remove_resource`; the confirmation is a pop-over with its own form and button, so it works without a script |
| `pages::files` | `attach_file` | `POST /items/{id}/files` | v1.3 (D45). `Path<String>`, `CsrfMultipart` (below): the fields `csrf`, `hash`, `title`, in that order, then the part `file`; seal, then attach; redirect to `/items/{id}#resource-{rid}` |
| `pages::parent_tree` | `move_page` | `GET /items/{id}/move` | M11 (D46). `Path<String>`, `Query<MoveQuery>` (`q`). The wider view: the same `parent_tree` component as a page, not a pop-over: the tree, and from 900 px a second column with the panel that holds "Moving TITLE", the "Now under" and "Chosen" paths, the Find field (a `GET` form) and the buttons; 404 for an id that is not an item; the form posts to `POST /items/{id}/move`, which is unchanged |
| `pages::stage_edit` | `form` | `GET /items/{id}/workflow` | M11 (D47). `Path<String>`. The stage page of a todo (404 for a note: `NotATodo`) |
| | `save` | `POST /items/{id}/workflow` | M11. `Path<String>`, `CsrfForm<StageEditForm>`: the item's `hash`, repeated `was`, the parallel fields of the workflow editor (`stage_key`, `stage_name`, `need` as `KEY:KEY2`, the flag `needs_present`, `action`, `add_stage`, `remove_need`; none of `description`), the box `drop`; `ops::replace_stages`; redirect to `/items/{id}`; 409 and 422 draw the page again with the typed draft, the current status of every kept stage and `data-unsaved`; a save that drops a stage with history and no `drop` is 422 |
| | `preview` | `POST /items/{id}/workflow/preview` | M11. The fields of `save`, `hash` and `was` included and not checked; 200 `text/html; charset=utf-8`: the graph fragment and the list "What saving does" (`dag::svg` with the statuses); writes nothing |
| `pages::repositories` | `add_repository` | `POST /items/{id}/repositories` | **Changed (M12, D48, D53).** `Path<String>`, `CsrfForm<RepositoryForm>` (`hash`, `address`, `branch`, `title`, `note`; a `#BRANCH` in `address` is allowed and a different filled `branch` with it is 422 `two branches given`); `ops::add_repository`; redirect to `/items/{id}#resource-{rid}`; 409 and 422 draw the item page with the Add repository pop-over open, the typed text and `data-unsaved`. The M11 row (fields `git_path`, `git_web`) was never built |
| | `edit_repository` | `POST /items/{id}/repositories/{rid}` | M12. `Path<(String, String)>`, `CsrfForm<RepositoryForm>` (the same fields); `ops::edit_repository` (the pin is dropped when the address or the branch changes; the pop-over says so); redirect and 409/422 as `add_repository`, the Edit pop-over open. **No route writes a pin** (R6), and none runs `git` or contacts an address: `noted-server` does not depend on `noted-git` (§3, D53). A repository is deleted by `delete_resource` above (`ops::remove_resource` works for every kind; the confirmation says that a clone on a device stays) |
| `pages::todos` | `list` | `GET /todos` | `Query<TodosQuery>` (`view`, `tag`, `workflow`, `q`, `sort`) |
| | `advance` | `POST /items/{id}/advance` | WP-81 adds the versioned action; initially a CSRF-checked 501 |
| | `set_stage` | `POST /items/{id}/stages/{sid}` | `Path<(String, String)>`, `HeaderMap`, `CsrfForm<StageForm>` (`hash`, `status`) |
| | `edit_stages` | `POST /items/{id}/stages` | `Path<String>`, `CsrfForm<StagesForm>` (`hash`, `action` = `add`, `rename`, `note`, `up`, `down` or `remove`, `stage`, `text`) |
| | `set_state` | `POST /items/{id}/state` | `Path<String>`, `CsrfForm<StateForm>` (`hash`, `action` = `cancel` or `reopen`) |
| `pages::workflows` | `list` | `GET /workflows` | |
| | `show` | `GET /workflows/{slug}` | `Path<String>` |
| | `save` | `POST /workflows/{slug}` | `Path<String>`, `CsrfForm<WorkflowForm>` (`hash`, `name`, `description`, repeated `stage_name`, `stage_description`) |
| `pages::search` | `search` | `GET /search` | `Query<SearchQuery>` (`q`) |
| `pages::sync` | `status` | `GET /sync` | |
| | `run` | `POST /sync/run` | `CsrfForm<NoFields>` |
| | `conflict` | `POST /sync/conflicts/{id}` | `Path<String>`, `CsrfForm<ConflictForm>` (`action` = `restore` or `drop`) |
| `pages::blobs` | `blob` | `GET /blobs/{sha256}` | `Path<String>`, `HeaderMap` |

Rules of the server:

* `app::routes` names every handler. A work package fills in handler bodies in its own page
  module and never edits the route table. Until then a page handler answers
  `layout::not_implemented` (501).
* The API route layer authenticates once, returns JSON 401 on failure, and supplies the
  verified `BearerAuth` identity to each handler. While `api::Bearer` is the skeleton's
  separate type, an authenticated API request returns 501. Once WP-41 implements its handlers,
  its `Bearer` alias above enables dispatch without changing any other server module.
* `SignedIn` rejects a `GET` with a redirect to `/login?next=<path>` and anything else with 401.
  Without configured users on a loopback bind every request is signed in as the OS user.
* `CsrfForm<T>` reads a URL-encoded body of at most `limits::MAX_FORM_BYTES` with
  `serde_html_form` (a repeated field fills a `Vec`). It rejects with 403 when the request is
  cross-site (`guard::same_site`) or the field `csrf` is not the session's token (compared in
  constant time), 401 without a session, 413 for a larger body and 422 when the fields do not
  fit `T`. `T` does not declare the `csrf` field. `POST /login` has no session yet, so it takes
  the request and checks `same_site` before extracting `axum::Form`.
* Every form that changes an item carries `hash`, the hash of the item the page was made from;
  the handler passes it as `Expect::Hash`. A stale save is answered with the form again and
  status 409, an invalid input with 422; neither is a `PageError`.
* `set_stage` answers a request with `Accept: application/json` with `todos::StageAnswer`
  `{hash, stage, status, state, progress}`, and a form post with a redirect to the item.
* Store, sync and archive calls run inside `AppState::blocking` (D19).
* **Upload (v1.3, D45).** `auth::CsrfMultipart` is the extractor of `POST /items/{id}/files`; it
  is declared in `auth.rs` and does what `CsrfForm` does before it reads the body, in this
  order: the session (401), `request_same_site` (403), the content type `multipart/form-data`
  with a boundary (415), then `axum::extract::Multipart`; the first part must be named `csrf`
  and equal the session's token in constant time (403, and nothing of the file read), later
  `hash` and `title` (each at most `MAX_FORM_BYTES`, one occurrence), and `file` last. A file
  before `hash` is a 400 ("fields come first"). The route carries its own
  `DefaultBodyLimit::max(MAX_BLOB_BYTES + MAX_FORM_BYTES)` (the router's layer is
  `MAX_FORM_BYTES`); the handler counts the bytes of `file` itself and stops at
  `MAX_BLOB_BYTES` (413). It takes one of `MAX_BLOB_UPLOADS` permits without waiting (503 "busy,
  try again" otherwise) and writes each chunk to `Store::blob_writer` through
  `AppState::blocking` (as `api::put_blob` does). The whole request is under one deadline of
  `BLOB_UPLOAD_TIMEOUT`, which starts when the extractor starts to read the body: wherever the
  body stalls (in the preamble, a header block, the `csrf` part, between parts or in the file) the
  answer is 408 "the upload took too long". A refusal, a body that ends early and a timeout
  remove the temporary file and free the permit before the answer is sent, and nothing else was
  written; a request that is cancelled because the client went away has them removed and freed
  on a thread of its own. An empty file name or zero bytes is 422 "choose a file". The handler
  then calls `ops::seal_file` (name from the part's file name, `head` from the first chunks) and
  `ops::attach_file` with the `hash`. Answers: 303 on success; 409 (stale), 422, 413 and 503
  draw the item page again with the Attach pop-over open, the typed `title`, `data-unsaved`
  and the words "choose the file again" (§10.2); a forged request is a bare 403. Four
  details that the list above leaves out: the page's hidden `revision-…` control posts an
  empty text part, so a text part of another name is read within `MAX_FORM_BYTES` and dropped
  (a part of another name that carries a file name is a 400); the handler reads to the closing
  boundary before it calls `ops::seal_file`, so a body that is cut after the file names nothing
  in the store; a `hash`, `title` or other text part of more than `MAX_FORM_BYTES` is a bare 413
  "a field is too large", not a page drawn again (the oversized value is the typed text, and
  the page's own controls do not send one); and the extractor bounds what the multipart reader
  holds. `multer` keeps the preamble and every header block in memory until it sees their end,
  and reads its source until the source is pending, with no limit of its own, so the body that
  the extractor hands it (`auth::Metered`) is cut into pieces of at most 32 KiB, is pending
  after 32 KiB in a row, and is counted: every byte that the reader has taken and has not
  handed on as a piece of a field or of the file (the preamble, the header blocks, the
  boundaries, and what it has read ahead) counts, and when that is more than `MAX_FORM_BYTES`
  the body fails and the rest of the request is not read. The answer is a bare 413 "too much
  data before the next part", also while the token is read (not a 403). What the reader holds
  is therefore at most `MAX_FORM_BYTES` and one piece, however a body is shaped, and a body
  that is always ready (a fast peer, a test stream) is not read ahead into memory.
* **`GET /blobs/{sha256}` (v1.3)** changes today's answer in two ways, for every blob and so
  for archived copies too, and in nothing else (the session, the sandbox policy, `nosniff`, the
  stored type as `Content-Type`, ranges, `HEAD` and the error answers are as before):
  (1) **a blob whose description has a `file_name`** gets `Content-Disposition: inline;
  filename*=UTF-8''NAME` for a type that is shown and `attachment; filename*=UTF-8''NAME` for the
  rest (§4.6 gives the encoding); the name is passed through `clean_file_name` again when it is
  served, because a description may come from a peer or a hand edit and today's tests put a name
  with a quote and a line break in every one; a blob **without** a `file_name` keeps exactly
  today's headers (none when shown, `attachment` otherwise); (2) **the types that are shown**
  are the list of §8 "Files", so `image/svg+xml` and every other `image/*` outside it become
  downloads (SEC-4 showed every `image/*`, under the sandbox; an image format that can carry
  script is not shown, whatever the sandbox does; Q24). `pages/blobs.rs` is changed by WP-147;
  §11 lists the three assertions of `blobs.rs` that change with it.
* HTML is written with `maud::Html` (`Markup` is its deprecated name).

**v1.2 (WP-101a declares these, WP-101c the items of `assets.rs`; D27, D28, D32, D33, D35).**

```rust
// assets.rs
pub struct Asset { .., pub gzip: Option<&'static [u8]>, pub br: Option<&'static [u8]> }   // precompressed forms
pub const ASSETS: [Asset; 6];             // + editor-glue.js, editor.js (with editor.js.gz and editor.js.br)
// app.js is `concat!` of `assets/js/{core,board,item}.js`, as app.css is of `assets/css/`.
// `asset` answers with the `br` form when `Accept-Encoding` allows br, else gzip when it allows
// gzip, else the plain bytes; `Content-Encoding` accordingly; `Vary: Accept-Encoding` on every
// asset that has a compressed form; the ETag is the content hash of the bytes sent, so each
// encoding has its own. `Cache-Control: no-cache` as before. A q=0 entry is a refusal.

// api.rs
pub async fn require_schema(State(state): State<AppState>, request: Request, next: Next) -> Response;
// the schema check of §7.1 for every route under /api/v1; `app::router` puts it inside
// `auth::authorize_api`, so it runs after authentication and before the handler

// render.rs
pub struct RenderCtx<'a> { .., pub budget: &'a std::cell::RefCell<noted_highlight::Budget> }
pub fn render_markdown(body: &str, ctx: &RenderCtx<'_>) -> String;    // unchanged signature;
// a fenced block whose language resolves (§5.7: `Lang::from_info` of the whole info string of
// `CodeBlockKind::Fenced`, so `{python}` and `{julia, echo=false}` resolve as in the editor) is
// written as
// <pre class="syn-code"><code><span class="syn-KIND">…</span>…</code></pre>, its lines past the
// budget as plain text in the same element (§5.7 "Budget and fallback"); a block without a known
// language is <pre><code> as before. The ammonia allowlist gains exactly these classes (§10.3).
pub fn page_budget() -> noted_highlight::Budget;   // limits::HIGHLIGHT_PAGE_TIME, HIGHLIGHT_MAX_BYTES;
                                                   // one per page, shared by every text rendered on it

// pages/layout.rs
pub enum Tab { .., Labels }               // after Workflows
pub use noted_core::{WorkState, work_state};             // replaces BoardState, board_state
pub fn state_words(state: WorkState) -> &'static str;
pub fn state_badge(state: WorkState) -> maud::Html;
pub fn label_pill(name: &str, def: Option<&LabelDef>, href: Option<&str>) -> maud::Html;
                                                         // <a|span class="label l-NAME">; `l-NAME` only
                                                         // when def has a colour, else neutral (§10.2)
pub fn labels(values: &[String], defs: &BTreeMap<String, LabelDef>) -> maud::Html;
                                                         // replaces `tags`: pills linking to /labels/NAME;
                                                         // defs: the page's StoreConfig::labels
pub struct Layout<'a> { .., pub editor: bool }            // the page has an editor field: the frame
                                                         // links /static/editor-glue.js (§10.3);
                                                         // WP-101a sets false at every present use
pub struct EditorField<'a> {              // a Markdown text area that editor-glue.js may enhance
    pub name: &'a str,                    // the form field: "body", "text"
    pub value: &'a str,
    pub label: &'a str,                   // the visible <label>
    pub preview: bool,                    // a live preview (bodies, stage texts, notes; not workflow descriptions)
    pub item: Option<&'a ItemId>,         // the item whose archived resources the preview links
    pub rows: u32,                        // at least 16 for a body, 8 for a stage text or note
}
pub fn editor_field(field: &EditorField<'_>) -> maud::Html;          // the markup of §10.3
pub fn sidebar(sections: maud::Html) -> maud::Html;                  // the wider item sidebar (§10.2)
pub fn lf(text: &str) -> String;                          // CR LF and CR to LF; v1.1's, moved unchanged
pub fn escape_nuls(text: &str) -> String;                 // the body codec of v1.1, moved here from
pub fn submitted_text(text: &str, escaped: bool)          // pages/item.rs by WP-101b, so that the item,
    -> Result<String, String>;                            // stage, note and preview forms share it: CR LF
                                                          // and CR to LF, then `\0`/`\\` decoded when
                                                          // `escaped`; Err is the message of a 422.
                                                          // `escape_nuls` and `lf` move unchanged;
                                                          // `submitted_text` is v1.1's private
                                                          // `submitted_body(&ItemForm) -> Result<String,
                                                          // Issue>` with the form's two fields as
                                                          // arguments, and `submitted_body` stays in
                                                          // item.rs as a call of it (`Issue::invalid`)

// pages/activity.rs
pub fn timeline(item: &Item, events: &[Event], index: &Index,
    labels: &BTreeMap<String, LabelDef>, now: &jiff::ZonedDateTime)
    -> maud::Html;                                       // §10.2; `item` is the loaded item whose log this
                                                         // is: its kind, and its stages and resources by id,
                                                         // so an event of a removed stage says "a removed stage";
                                                         // `labels`: the page's StoreConfig::labels, for the
                                                         // pills of a `labels` event (`label_pill`)

// pages/graph.rs (D33, D38)
pub fn tracker(item: &ItemId, todo: &Todo, links: &TrackerLinks<'_>, layout: Option<&noted_core::graph::Layout>)
    -> maud::Html;                                       // §10.2 SVG if Some; link list also on None

// pages/stages.rs
pub(crate) fn stage_controls(user: &SignedIn, item: &Item, hash: Hash, open: Option<&str>,
    ctx: &RenderCtx<'_>) -> maud::Html;                   // moved from pages/todos.rs; v1.2: the item
                                                          // page's whole "Stages" section, tracker and
                                                          // entries (§10.2), so pages/item.rs only places
                                                          // it; `open`: the stage id of `?stage=`; `ctx`:
                                                          // the page's one RenderCtx (its index for
                                                          // `noted:` links and tracker_links, the item's resources, the
                                                          // page's budget after the body spent from it);
                                                          // it never builds an index or a budget of its own

// pages/labels.rs
pub fn label_css(config: &StoreConfig) -> String;        // the body of GET /label-colors.css

// pages/board.rs
#[derive(Serialize)]
pub struct CardAnswer {                   // the JSON answer of a card move (§10.2)
    pub hash: String,                     // the item's hash after the move
    pub column: Option<String>,           // where it is now; None = Unsorted
    pub from: Option<String>,             // the column it was drawn in; None = Unsorted
    pub was: Option<String>,              // its rank before the move; None = no rank
}
// The redirect after a move carries the same four values as query fields `moved` (the id),
// `hash`, `from` and `was`; the Undo form takes its `hash` from there, never from the index
// (§10.2 "Undo").
```

New and moved page handlers (same form as the table above):

| Module | Handler | Route | Further extractors |
|---|---|---|---|
| `pages::board` | `board` | `GET /board` | `Query<BoardQuery>` (`tag`, `workflow`, `q`, `parent`, and for the Undo message `moved`, `hash`, `from`, `was`) |
| | `move_card` | `POST /items/{id}/card` | `Path<String>`, `HeaderMap`, `CsrfForm<CardForm>` (`hash`, `config`, `column`, `slot` = `top`, `end`, `before`, `after` or `rank`, `anchor`, `rank`, `next`) |
| | `init` | `POST /board/init` | `CsrfForm<InitForm>` (`hash` of `noted.toml`) |
| | `columns` | `POST /board/columns` | `CsrfForm<ColumnsForm>` (`hash` of `noted.toml`, `action` = `add`, `left`, `right` or `remove`, `column`) |
| `pages::labels` | `list` | `GET /labels` | |
| | `show` | `GET /labels/{name}` | `Path<String>` |
| | `define` | `POST /labels` | `CsrfForm<LabelForm>` (`hash`, `name`, `color`, `description`) |
| | `edit` | `POST /labels/{name}` | `Path<String>`, `CsrfForm<LabelEditForm>` (`hash`, `action` = `save`, `rename` or `delete`, `name`, `color`, `description`) |
| | `colors` | `GET /label-colors.css` | `HeaderMap` |
| | `set_labels` | `POST /items/{id}/labels` | `Path<String>`, `CsrfForm<LabelsForm>` (`hash`, repeated `add` and `remove`, `next`) |
| `pages::stages` | `advance`, `set_stage`, `edit_stages`, `set_state` | as before | moved from `pages::todos` unchanged with their form types and `StageAnswer` (now `stages::StageAnswer`); `StagesForm` gains repeated `need`, the action `needs` and a default-false `bool` `escaped_text` (as `ItemForm::escaped_body`); `note` takes several lines |
| | `text_form` | `GET /items/{id}/stages/{sid}/text` | `Path<(String, String)>` |
| `pages::item` | `show` | `GET /items/{id}` | `Path<String>`, `Query<ShowQuery>` (`stage`: the stage entry to open) |
| | `note_form` | `GET /items/{id}/resources/{rid}/note` | `Path<(String, String)>` |
| | `set_note` | `POST /items/{id}/resources/{rid}/note` | `Path<(String, String)>`, `CsrfForm<NoteForm>` (`hash`, `text`, default-false `escaped_text`) |
| `pages::preview` | `preview` | `POST /preview` | `Query<PreviewQuery>` (`item`), `CsrfForm<PreviewForm>` (`body`, `escaped_body`) |
| `pages::workflows` | `save` | `POST /workflows/{slug}` | as before; `WorkflowForm` gains repeated `stage_id`, parallel to `stage_name`, and a default-false `bool` `escaped_text` for the workflow and stage descriptions |
| | `edit_stages` | `POST /workflows/{slug}/stages` | `Path<String>`, `CsrfForm<WorkflowStagesForm>` (`hash`, `action` = `needs`, `up` or `down`, `stage`, repeated `need`) |

`pages::todos` keeps `list`. Status codes and answers of the new routes are in §10.2. `ops`
gains one more function for the resource note:

```rust
// ops (v1.2), in ops/stages.rs
pub fn set_resource_note(store: &Store, id: &ItemId, resource: &str, note: Option<String>,
                         expect: Expect, actor: &str) -> Result<Change, OpError>;   // §4.2 rule 7
```

#### `noted-tui`

**Changed:** SEC-5, CONF-5, DATA-1. An archive open job and its success or failure carry the
same request id. Only the latest still-pending open may present its result. Another key,
navigation, an editor outcome or a reported local failure abandons the pending presentation;
it does not cancel verification or cache repair. A successful preview retains the footer,
including an editor's recovery path.

**Changed:** SEC-5, DATA-1, CONF-5. `BlobSaved` identifies both successful and failed exports
so an export can report its outcome alongside an already displayed recovery error.

```rust
// app.rs
pub struct TuiOptions { pub ascii: bool, pub actor: String, pub no_auto_sync: bool }   // Default
pub enum ViewId { Tree, Todos, Item, Editor, Search, Sync, Help }                // Copy, Default = Tree
impl ViewId { pub const ALL: [ViewId; 7]; }                              // in the order above
pub struct State {                        // Default
    pub shared: Shared,
    pub view: ViewId,                     // the view that is drawn and gets the keys
    pub back: Vec<Destination>,           // view and optional item location, newest last
    pub prompt: Option<Prompt>,           // gets every key while it is open
    pub quit: bool,
    pub tree: views::tree::TreeState, pub todos: views::todos::TodosState,
    pub editor: views::editor::EditorState,
    pub item: views::item::ItemState, pub search: views::search::SearchState,
    pub sync: views::sync::SyncState, pub help: views::help::HelpState,
}
pub struct Shared {                       // Default; views read it and write only `message`
    pub store_name: String, pub index: Arc<Index>,
    pub workflows: Vec<(String, Workflow)>, pub default_workflow: String,
    pub seq: u64, pub actor: String, pub theme: Theme, pub size: (u16, u16),
    pub zone: jiff::tz::TimeZone,        // system zone in run, UTC in test helpers
    pub now: jiff::Timestamp,             // the time of the last Msg::Tick; update reads no clock
    pub sync: SyncIndicator, pub message: Option<Message>, pub auto_sync_interval: Option<Duration>,
}
pub enum SyncIndicator { NoRemote, Unknown, Synced, Pending(usize), Syncing, Offline, Conflicts(usize) }   // Unknown: remote configured, status not yet known
pub struct Message { pub text: String, pub error: bool, /* private footer presentation */ }
impl Message { pub fn info(text: impl Into<String>) -> Message; pub fn error(text: impl Into<String>) -> Message; }
pub struct Snapshot { pub store_name: String, pub index: Arc<Index>, pub workflows: Vec<(String, Workflow)>,
                      pub default_workflow: String, pub seq: u64 }       // PartialEq compares the index by pointer
pub struct ItemLoaded { pub id: ItemId, pub result: Result<ItemDetail, String> }
pub struct ItemDetail { pub item: Item, pub hash: Hash, pub local_blobs: Vec<Hash>, pub files: Vec<FileState> }
pub struct FileState { pub blob: Hash, pub description: Option<(String, u64)>, pub file_name: Option<String>, pub here: bool }
                      // what the store holds of one file resource, read with the item, so that `update` and
                      // `offers` decide on the stored type and size without touching the file system
pub struct ObservedIndex(pub Arc<Index>); // pointer equality; retained when opening a tree prompt
pub enum OpRequest {                      // one variant per function of ops that the TUI uses (D20)
    Create(ObservedIndex, NewItem),
    Update { id: ItemId, patch: ItemPatch, expect: Expect },
    Move { observed: ObservedIndex, id: ItemId, to: Placement, expect: Expect },
    Delete { observed: ObservedIndex, id: ItemId, mode: DeleteMode },
    SetStage { id: ItemId, stage: String, status: StageStatus, expect: Expect },
    EditStages { id: ItemId, edit: StagesEdit, expect: Expect },
    SetCancelled { id: ItemId, cancelled: bool, expect: Expect },
    AddResource { id: ItemId, new: NewResource, expect: Expect },
    RemoveResource { id: ItemId, resource: String, expect: Expect },
}
pub struct OpDone { pub owner: ViewId, pub request: OpRequest, pub result: Result<OpOk, OpFailed> }
pub struct OpOk { pub created: Option<ItemId>, pub resource: Option<String>, pub changes: Vec<Change> }   // Default
pub struct OpFailed { pub stale: bool, pub message: String }
pub struct JobFailed { pub offline: bool, pub message: String }
pub enum ConflictAction { Show, Restore, Drop }                           // Copy
pub enum Msg {                            // PartialEq
    BlobOpened { request: u64, result: Result<String, String> }, // verified preview or failure for this request
    BlobSaved(Result<(), String>),        // outcome of an explicit export
    Key(crossterm::event::KeyEvent),
    Paste(String),                        // one bracketed paste
    OpenEditor(ItemId, Hash),             // the observed revision
    RefreshEditorPreview,                 // flush pending Markdown rendering after input goes idle
    DraftWritten(Result<std::path::PathBuf, String>),
    Resize { width: u16, height: u16 },
    Tick(jiff::Timestamp),                // 120 ms while animating; also drives scheduled sync
    Reloaded(Box<Snapshot>),              // the store changed, or Effect::Reload was carried out
    Failed(String),                       // local effect error, shown on the status line
    ItemLoaded(Box<ItemLoaded>),
    OpDone(Box<OpDone>),
    Edited { id: ItemId, result: Result<(), String> },
    PromptDone { owner: ViewId, tag: &'static str, answer: Answer },
    Go(ViewId),                           // the current view is remembered for Back
    OpenItem(ItemId),
    Back,
    SyncStarted,
    SyncDone(Box<Result<SyncReport, JobFailed>>),
    SyncStatus(Box<Result<SyncStatus, JobFailed>>),
    ConflictDone { id: String, action: ConflictAction, result: Result<Option<Box<ParkedContent>>, JobFailed> },
    ArchiveDone { id: ItemId, resource: String, result: Result<Vec<String>, JobFailed> },   // Ok: warnings
    Quit,
}
pub enum Effect {                         // PartialEq
    Msg(Box<Msg>),                        // fed back into update before it returns; the event loop never sees it
    Reload,                               // answered with Msg::Reloaded
    LoadItem(ItemId),                     // answered with Msg::ItemLoaded
    Op { owner: ViewId, request: Box<OpRequest> },   // answered with Msg::OpDone
    WriteDraft(String),                   // answered with DraftWritten; private, unsynced body
    Edit(ItemId, Hash),                   // observed item hash; answered with Msg::Edited
    OpenUrl(String),
    OpenBlob(Hash),                       // update assigns a request id and emits Job::OpenBlob
    Copy(String),                         // OSC 52
    Job(Job),                             // the worker thread; answered with the message the Job names
}
pub fn update(state: &mut State, msg: Msg) -> Vec<Effect>;   // pure: no clock, no file, no terminal
pub fn view(state: &State, frame: &mut ratatui::Frame);
pub fn run(store: Store, opts: TuiOptions) -> anyhow::Result<()>;
impl State { pub fn new(snapshot: Snapshot, opts: &TuiOptions, has_remote: bool) -> State; }
pub fn snapshot(store: &Store) -> anyhow::Result<Snapshot>;
pub fn perform(store: &Store, actor: &str, effect: &Effect) -> Option<Msg>;   // Reload, LoadItem, Op, WriteDraft; else None
pub fn drive(state: &mut State, store: &Store, msgs: impl IntoIterator<Item = Msg>) -> Vec<Effect>;   // test helper
pub fn render_styled(state: &State, width: u16, height: u16) -> String; // per-row runs of styled cells
pub fn render_to_string(state: &State, width: u16, height: u16) -> String;                            // test helper

// views/{tree,todos,item,search,sync,help}.rs: the same three items in each
pub struct TreeState { /* private */ }    // TodosState, ItemState, SearchState, SyncState, HelpState; Default
pub fn handle(state: &mut State, msg: &Msg) -> Option<Vec<Effect>>;
pub fn draw(state: &State, frame: &mut Frame, area: Rect);   // area: the frame without the status line

// worker.rs
pub enum Job {
    OpenBlob { request: u64, hash: Hash }, // verify locally or fetch and verify; return BlobOpened
    SaveBlob(Hash, PathBuf),              // write verified bytes to a new destination
    Sync,                                 // answered with Msg::SyncStarted, then Msg::SyncDone
    Status,                               // Msg::SyncStatus
    Conflict { id: String, action: ConflictAction },                     // Msg::ConflictDone
    Archive { id: ItemId, resource: String, expect: Expect },            // archive_url, then ops::set_archive; Msg::ArchiveDone
}
pub trait Jobs: Send + 'static {          // tests pass a fake
    fn run(&mut self, job: Job, progress: &std::sync::mpsc::Sender<Msg>) -> Msg;
}
pub struct StoreJobs { /* store, actor */ }
impl StoreJobs { pub fn new(store: Store, actor: &str) -> StoreJobs;
  // `with_environment(store, actor, home, directory, launcher)` gives the home directory, the process directory
  // and the `Launcher` (`Arc<dyn Fn(&str, &[OsString]) -> io::Result<()>>`) as data, for a test that must not
  // start a viewer; `new` reads them from the process and its launcher starts `open` or `xdg-open`
}
impl Jobs for StoreJobs { /* … */ }
pub struct Worker { /* private */ }       // not Clone; the thread ends when it is dropped
impl Worker {
    pub fn spawn(jobs: Box<dyn Jobs>, results: Sender<Msg>) -> Worker;
    pub fn submit(&self, job: Job);       // jobs run one after the other
}

// keymap.rs: the one table that the views and Help read
pub enum Action { Up, Down, Collapse, Expand, First, Last, Open, Back, AddSibling, AddStage, AddChild, AddTodo,
                  Rename, Edit, ExternalEdit, Tick, SetStatus, Move, ReorderDown, ReorderUp, Delete, OpenLink, CopyLink,
                  SyncNow, NextTab, PrevTab, Sort, FilterTag, EditTags, Archive, Restore,
                  ViewTree, ViewTodos, ViewSearch, ViewSync, ViewHelp, Palette, PageUp, PageDown, PanLeft, PanRight, Quit }   // Copy
pub enum Scope { Global, Views(&'static [ViewId]) }                      // Copy
pub struct Binding { pub keys: &'static str, pub action: Action, pub scope: Scope, pub help: &'static str }
pub const BINDINGS: &[Binding];           // the keys of §9
pub fn action(view: ViewId, key: KeyEvent) -> Option<Action>;            // the view's own bindings only
pub fn global_action(key: KeyEvent) -> Option<Action>;
pub fn bindings_for(view: ViewId) -> Vec<&'static Binding>;              // its own first, then the global ones

// term.rs
pub struct Term { /* private */ }         // not Clone; dropping it restores the terminal
impl Term {
    pub fn enter() -> io::Result<Term>;   // raw mode, alternate screen, panic hook
    pub fn suspend(&mut self) -> io::Result<()>;
    pub fn resume(&mut self) -> io::Result<()>;
}
pub fn is_active() -> bool;
pub fn restore();                         // safe to call twice
pub fn osc52(text: &str) -> String;
pub fn editor_command(visual: Option<&OsStr>, editor: Option<&OsStr>) -> io::Result<Vec<OsString>>;
pub fn run_editor(path: &Path) -> io::Result<()>;

// theme.rs
pub struct Theme { pub ascii: bool, pub no_color: bool }      // Copy, Default
impl Theme {
    pub fn stage(&self, status: StageStatus) -> &'static str;            // ○ ◐ ⊘ ● ⊖   or   [ ] [~] [!] [x] [-]
    pub fn todo(&self, state: BoardState) -> Span<'static>;
    pub fn kind(&self, kind: Kind) -> &'static str;
    pub fn fold(&self, expanded: Option<bool>) -> &'static str;          // None = no children
    pub fn bar_cells(&self) -> (&'static str, &'static str);             // ▰ ▱   or   # .
    pub fn ellipsis(&self) -> &'static str;
    pub fn selected(&self) -> Style;
    pub fn dim(&self) -> Style;
    pub fn error(&self) -> Style;
    pub fn status(&self, status: StageStatus) -> Style;
}

// widgets/progress.rs
pub const CELLS: u16 = 5;
pub fn bar(progress: Progress, cells: u16, theme: &Theme) -> String;     // "▰▰▰▱▱"; empty for 0/0
pub fn label(progress: Progress) -> String;                              // "3/5"; empty for 0/0

// widgets/prompt.rs
pub struct Prompt { pub owner: ViewId, pub tag: &'static str, pub title: String, pub kind: PromptKind, /* private filter and palette keys */ }
pub enum PromptKind {
    Line { text: String, cursor: usize },                                // cursor: a character index
    Confirm,
    Choice { options: Vec<String>, selected: usize },
}
pub enum Answer { Text(String), Yes, Choice(usize), Cancelled }
impl Prompt {
    pub fn line(owner: ViewId, tag: &'static str, title: &str, initial: &str) -> Prompt;
    pub fn confirm(owner: ViewId, tag: &'static str, title: &str) -> Prompt;
    pub fn choice(owner: ViewId, tag: &'static str, title: &str, options: Vec<String>, selected: usize) -> Prompt;
}
pub fn handle_key(prompt: &mut Prompt, key: KeyEvent) -> Option<Answer>;   // Some: answered or cancelled
pub fn draw(prompt: &Prompt, theme: &Theme, frame: &mut Frame, area: Rect);
```

How a message travels through `update` (also at the top of `app.rs`):

1. `update` applies what concerns the whole program: `Resize`, `Tick`, `Reloaded`, the sync
   indicator, `Go`, `OpenItem`, `Back`, `Quit`.
2. A `Msg::Key` goes to the open prompt, if there is one. Else it goes to the `handle` of the
   current view; when that returns `None`, the global keys of the keymap apply.
3. A `Msg::PromptDone` goes to the `handle` of the view that opened the prompt (`owner`); the
   view tells its prompts apart by `tag`.
4. Every other message goes to the `handle` of every view, current or not, in the order of
   `ViewId::ALL`.
5. `Effect::Msg` values in the result are fed back into `update` before it returns.

Rules of the TUI:

* Each view owns its file: its `XState` (it adds the fields it needs, each with a default), its
  `handle` and its `draw`. A view reads `state.shared`, writes its own field of `State`,
  `shared.message` and `state.prompt`, and asks for everything else with an `Effect`. It changes
  the view with `Effect::Msg(Msg::Go(..))` or `Msg::OpenItem`, never by writing `state.view`.
  Until a renderer is implemented the frame shows the view name. An implemented view adds
  `pub(crate) const READY: bool = true;` in its `impl XState` to enable its `draw` in place.
  `OpenItem` switches views and requests `LoadItem`; the Item view receives both messages.
  `OpenEditor` switches views with the displayed id and hash. Editor receives every unclaimed
  key without global fallback and whole `Paste` messages. It can use `WriteDraft` or return
  unsaved text for the event loop to retain and report on interruption.
  After a pause in input, the loop sends `Msg::RefreshEditorPreview` if an edit made the
  displayed Markdown stale. Movement and consecutive keystrokes reuse the rendered preview.
  `DraftWritten` reports a successful draft with its full path, wrapped like a recovery error.
* `handle` returns `None` for a key the view has no use for. For other messages `None` and
  `Some(vec![])` mean the same.
* Mutations go through `Effect::Op` (D20): the event loop calls `ops` with `shared.actor` and
  answers with `Msg::OpDone` to every view; `owner` says who asked. `OpFailed::stale` asks the
  view to reload and say so. The store change itself arrives as `Msg::Reloaded`.
  Retain the index and target(s) used to offer a tree choice or confirmation until the answer;
  do not substitute the latest `shared.index`. A stale path can be a dependency, not the target.
  After an op (even a failed one), refresh without retrying. An editor receives a temporary
  copy of the full observed file and the result goes through `ops::save_edited_item`.
* The large payloads of `Msg` and `Effect` are boxed, so that a message stays small.
* Sync, conflicts and archiving run as `Effect::Job` on the worker thread (D19).
  `shared.auto_sync_interval` is `None` if there is no remote or automatic sync is disabled.
  WP-44's Sync handler receives startup and subsequent ticks and reloads even when hidden;
  manual `u` queues `Job::Sync` whenever a remote exists, independently of the interval.
  `JobFailed::offline` is set for `RemoteError::Transport`; the status line then shows `offline`.
* Tests need no terminal: `drive` feeds messages into `update` and carries out the store
  effects with `perform`; `render_to_string` draws into a `ratatui` test backend.

**v1.2 (WP-101a declares these; D25, D27, D28, D32–D34, D36).** Added and changed items; the
behaviour is in §9.

```rust
// app.rs
pub struct TuiOptions { .., pub vim: bool }                  // config::resolve_vim; Default false, `noted tui` passes the setting
pub enum ViewId { Tree, Todos, Board, Item, Editor, Search, Workflows, Sync, Help }   // + Board, Workflows
impl ViewId { pub const ALL: [ViewId; 9]; }                  // in the order above
pub struct State { .., pub board: views::board::BoardState,  // the view's state, not the removed core type
                   pub workflows: views::workflows::WorkflowsState }
pub struct Shared { ..,
    pub config: StoreConfig, pub config_hash: Hash,         // noted.toml as loaded with the snapshot
    pub vim: bool,                                           // from TuiOptions
    pub timed: bool,                                         // true in `run`; false in State::new, so tests read no clock
}
impl Shared {
    pub fn budget(&self) -> noted_highlight::Budget;         // timed: Budget::new(HIGHLIGHT_MAX_BYTES, HIGHLIGHT_PAGE_TIME);
                                                             // else Budget::bytes(HIGHLIGHT_MAX_BYTES)
    pub fn step_budget(&self) -> noted_highlight::Budget;    // the same with HIGHLIGHT_STEP_TIME (the editor, per draw)
}
pub struct Snapshot { .., pub config: StoreConfig, pub config_hash: Hash }   // ops::load_config
pub enum TextTarget {                                        // Clone, PartialEq; a text the editor edits besides a body
    StageNote { id: ItemId, stage: String },                 // saved with edit_stages(SetNote)
    ResourceNote { id: ItemId, resource: String },           // ops::set_resource_note
    StageDescription { slug: String, stage: StageKey },      // edit_workflow(Describe); the hash is the workflow file's;
                                                             // Id when the stage has one, else Row (§9 "Saving")
}
pub struct WorkflowLoaded { pub slug: String, pub result: Result<Option<(Workflow, Hash)>, String> }
                                                             // Ok(None): no such template (ops::load_workflow)
pub enum OpRequest { ..,
    SetLabels { id: ItemId, add: Vec<String>, remove: Vec<String>, expect: Expect },
    MoveCard { observed: ObservedIndex, seq: u64, id: ItemId, column: Option<String>, slot: CardSlot,
               expect: Expect, config: Hash },              // observed, seq: Shared::index and Shared::seq;
                                                             // expect, config: the card's and noted.toml's
                                                             // hashes as drawn (§5.4 move_card)
    SetColumns { columns: Vec<String>, expect: Expect },
    DefineLabel { name: String, def: LabelDef, expect: Expect },
    BoardInit { config: Hash },                              // the noted.toml hash as drawn
    SetResourceNote { id: ItemId, resource: String, note: Option<String>, expect: Expect },
    EditWorkflow { slug: String, edit: WorkflowEdit, expect: Expect },
}
pub enum Msg { ..,
    OpenText { target: Box<TextTarget>, hash: Hash },       // like OpenEditor, for a TextTarget
    WorkflowLoaded(Box<WorkflowLoaded>),
}
pub enum Effect { ..,
    LoadWorkflow(String),                                    // ops::load_workflow; answered with Msg::WorkflowLoaded,
                                                             // by `perform` and by the event loop's local I/O, as LoadItem
}
impl State { pub fn animating(&self) -> bool; }              // now public; also true while the editor's highlighting is behind
pub fn available(state: &State) -> Vec<&'static Binding>;   // what the command section lists: the bindings of
                                                             // the current view whose action `offers` accepts,
                                                             // then the global ones, `Palette` left out
// `perform` also answers Effect::LoadWorkflow. A Msg::Key is routed as §9 "Keys (v1.2)" says:
// the open prompt or command section, then the editor, then the current view, then the global keys.

// views/board.rs, views/workflows.rs: the three items of every view (BoardState, WorkflowsState)
// Every view (all nine) gains a fourth item, so that the command section lists only what acts now:
pub fn offers(state: &State, action: Action) -> bool;        // true when `handle` would act on a key of this
                                                             // action now: by the focused panel and the selection

// keymap.rs: Action gains
//   ViewBoard, ViewWorkflows, AddChildTodo, CancelReopen, EditNeeds, PrevColumn, NextColumn,
//   CardLeft, CardRight, ColumnLeft, ColumnRight, AddColumn, RemoveColumn, LabelColor,
//   BoardInit, UndoMove, ToggleClosed
// `Palette` keeps its name and gets the keys `: Ctrl-P` (the command section, §9).

// theme.rs
impl Theme {
    pub fn todo(&self, state: WorkState) -> Span<'static>;  // was BoardState
    pub fn border(&self, focused: bool) -> Style;            // accent when focused, else dim
    pub fn border_set(&self) -> ratatui::symbols::border::Set<'_>;   // rounded; `+ - |` with ascii
    pub fn syntax(&self, kind: TokenKind) -> Style;          // the palette of §9
    pub fn label(&self, def: Option<&LabelDef>) -> Style;    // the nearest named colour, §9
}

// widgets/panel.rs
pub struct Panel<'a> {
    pub name: &'a str, pub count: Option<String>,            // "Stages", Some("2/4")
    pub title_style: Option<ratatui::style::Style>,          // None: ordinary title; Some: style the name only
    pub focused: bool,
    pub bottom: Option<Line<'a>>,                            // right-aligned in the bottom border (the editor's position)
}
impl Panel<'_> { pub fn draw(&self, theme: &Theme, frame: &mut Frame, area: Rect) -> Rect; }   // the inner area
pub const NARROW: u16 = 60;                                  // below this width only the focused panel is drawn

// widgets/command.rs: the command section (§9)
pub fn height(state: &State, body: u16) -> u16;              // 1 when closed; open: its rows plus the input line
pub fn draw(state: &State, frame: &mut Frame, area: Rect);   // the hint row, an open prompt, or the command list

// widgets/prompt.rs
pub enum PromptKind { .., Pick { options: Vec<String>, picked: Vec<bool>, selected: usize } }   // Space toggles
pub enum Answer { .., Picked(Vec<usize>) }                   // the picked indexes, ascending
impl Prompt {
    pub fn pick(owner: ViewId, tag: &'static str, title: &str, options: Vec<String>, picked: Vec<bool>) -> Prompt;
    pub fn commands(state: &State) -> Prompt;                // was `palette`; the same list and filter
}

// widgets/graph.rs (D33, D38)
pub fn draw_graph(todo: &Todo, links: &TrackerLinks<'_>, layout: &Layout, selected: Option<Node>, theme: &Theme, width: u16)
    -> Option<Vec<Line<'static>>>;                           // None when it does not fit `width`; then the list
pub fn needs_suffix(todo: &Todo, stage: usize, theme: &Theme) -> Option<Span<'static>>;   // "← Draft, Data"

// widgets/markdown.rs
pub fn render(body: &str, index: &Index, theme: &Theme, width: u16, budget: &mut Budget)
    -> Vec<Line<'static>>;                                   // + budget: fenced code highlighted while it lasts

// widgets/editor.rs
pub fn draw(editor: &Editor, cache: &RefCell<HighlightCache>, theme: &Theme, budget: &mut Budget,
            frame: &mut Frame, area: Rect) -> Option<Position>;   // the cursor cell, if visible

// editor/: the pure core (D34): no terminal, no store, no clock
// editor/buffer.rs
pub struct Pos { pub line: usize, pub col: usize }           // Debug, Clone, Copy, Eq, Ord, Hash, Default; col is a
                                                             // byte offset at a char boundary
impl Pos {
    pub fn advance(self, text: &str) -> Pos;                 // where `text` ("\n" form) inserted at self ends
}
pub struct Buffer { /* the lines, the line break, the revision */ }   // Clone, Debug, Default; PartialEq and Eq ignore the revision
impl Buffer {
    pub fn new(text: &str) -> Buffer;                        // the text split at its line break (§9 "Bytes kept"); no final-break flag
    pub fn text(&self) -> String;                            // the lines joined with the break; Buffer::new(t).text() == t for every t
    pub fn line_count(&self) -> usize;                       // the number of breaks plus one: "a\n" has 2, "" has 1
    pub fn line(&self, n: usize) -> &str;                    // without its break; "" past the last line
    pub fn len(&self) -> usize;                              // bytes of text()
    pub fn is_empty(&self) -> bool;                          // text() is ""
    pub fn end(&self) -> Pos;                                // the end of the last line
    pub fn clamp(&self, pos: Pos) -> Pos;                    // a missing line → end(); a column past its line's end → that end;
                                                             // a column inside a character → that character's start
    pub fn slice(&self, from: Pos, to: Pos) -> String;       // endpoints clamped and ordered; lines joined with "\n"
    pub fn replace(&mut self, from: Pos, to: Pos, text: &str) -> Pos;   // endpoints clamped and ordered; `text` uses
                                                             // "\n"; returns its end
    pub fn revision(&self) -> u64;                           // rises by one per `replace` that changes a byte: an empty
                                                             // replacement, or one by identical text, is no change
    pub fn first_changed(&self, since: u64) -> Option<usize>;   // every line below the answer has the index and text it
                                                             // had at `since`; None = no change since; it may be
                                                             // conservative, and after lines were removed at the end it
                                                             // may be line_count() or more; it holds along the edits of
                                                             // one buffer
}
pub fn normalize_paste(text: &str) -> std::borrow::Cow<'_, str>;   // CR LF and lone CR become LF
// editor/motion.rs: the rules are §9 "Motions and ranges"
pub enum Motion { Left, Right, Up, Down, WordNext, WordBack, WordEnd, LineStart, FirstNonBlank, LineEnd,
                  FirstLine, LastLine, Line(usize), SearchNext, SearchPrev }   // Copy; Line(n) is 1-based (nG)
pub enum TextObject { InnerWord, AWord, InnerQuote(char), InnerParen, InnerParagraph }   // Copy
pub struct Range { pub from: Pos, pub to: Pos, pub lines: Option<(usize, usize)> }   // Copy; `to` exclusive;
                                                             // `lines`: for a linewise range its first and
                                                             // last selected line, else None
impl Range { pub fn linewise(&self) -> bool; }               // lines.is_some()
pub fn motion(buffer: &Buffer, at: Pos, motion: Motion, count: usize, search: Option<&str>) -> Pos;
                                                             // an insertion position (a line's end included)
pub fn range(buffer: &Buffer, at: Pos, motion: Motion, count: usize, search: Option<&str>) -> Range;
                                                             // ordered; vim's exclusive and inclusive rules
pub fn object(buffer: &Buffer, at: Pos, object: TextObject) -> Option<Range>;   // None: no such object here
pub fn display_col(buffer: &Buffer, at: Pos) -> usize;       // the first cell of `at` (clamped), from 0; linear
                                                             // in the line
pub fn at_display_col(buffer: &Buffer, line: usize, wanted: usize) -> Pos;   // on `line` (clamped) the character
                                                             // that covers cell `wanted`, or the line's end past it
pub fn normal_pos(buffer: &Buffer, at: Pos) -> Pos;          // Normal mode's resting place: `at` clamped, and on a
                                                             // non-empty line's end its last character
// Motions step through lines by `Buffer::line` and through a line by char boundaries; display
// width (§9 "Motions and ranges": per character, the same in the widget) is the motions' and
// the widget's, never the buffer's. A count makes one range: `1000dd` is one `Range` and one
// `History::edit`.
// editor/history.rs
pub struct History { /* groups of replacements, bounded by limits::EDITOR_HISTORY_* */ }   // Default (those bounds), Clone, Debug
impl History {
    #[cfg(test)]
    pub(crate) fn with_limits(max_steps: usize, max_bytes: usize) -> History;
                                                             // other bounds, for the unit tests of
                                                             // noted-tui only; everything else uses
                                                             // Default
    pub fn begin(&mut self, cursor: Pos);                    // a group: one vim command or one insert session; ends an
                                                             // open group first
    pub fn edit(&mut self, buffer: &mut Buffer, from: Pos, to: Pos, text: &str) -> Pos;
                                                             // the one call by which the editor changes text with
                                                             // history: clamps and orders the range, takes the removed
                                                             // text, replaces and records; outside a group it is a group
                                                             // of its own; returns the end of `text`; a change of no
                                                             // bytes records nothing and keeps redo
    pub fn record(&mut self, from: Pos, removed: &str, inserted: &str);   // a change already made: `from` is the
                                                             // ordered, clamped start (a wrong one cannot panic but
                                                             // makes the undo meaningless); both texts in "\n" form;
                                                             // outside a group a group of its own with `from` as its
                                                             // cursor; no byte changed: nothing recorded, redo kept;
                                                             // any other change drops the redo side
    pub fn end(&mut self);                                   // a group without changes is dropped
    pub fn undo(&mut self, buffer: &mut Buffer) -> Option<Pos>;   // closes an open group first; the cursor given to
                                                             // `begin`, clamped
    pub fn redo(&mut self, buffer: &mut Buffer) -> Option<Pos>;   // closes an open group first; the end of the group's
                                                             // last change, clamped
    pub fn is_open(&self) -> bool;
    pub fn can_undo(&self) -> bool;                          // the open group counts when it holds a change
    pub fn can_redo(&self) -> bool;
}
// The bounds count the undo groups, the redo groups and the open group, in bytes of removed and
// inserted text in "\n" form, and drop the oldest groups first. A group that alone exceeds the byte
// bound is not kept: its changes are dropped as they come, so memory stays within the bound, and
// when it ends no older group is kept either: they could not be undone across a change that was
// not recorded.
// editor/vim.rs: the modal grammar; editor/mod.rs:
pub enum Mode { Normal, Insert, Visual, VisualLine }        // Copy; always Insert when vim is off
pub enum Command { Save, Quit, SaveQuit, ForceQuit, Draft, Preview, Leave }   // Copy; what the view carries out
pub enum Outcome { None, Changed, Command(Command), Message(String) }
pub struct Editor { /* buffer, cursor, mode, pending keys, register, history, search, the `:` line */ }   // Clone
impl Editor {
    pub fn new(text: &str, vim: bool) -> Editor;
    pub fn key(&mut self, key: KeyEvent, page: usize) -> Outcome;   // the key tables of §9; `page` is the number
                                                             // of text rows last drawn (at least 1), for the page keys
    pub fn paste(&mut self, text: &str) -> Outcome;          // CR LF and CR become LF, inserted at the cursor
    pub fn buffer(&self) -> &Buffer;
    pub fn cursor(&self) -> Pos;
    pub fn mode(&self) -> Mode;
    pub fn status(&self) -> String;                          // "NORMAL", "INSERT 2d", "VISUAL"; "" when vim is off
    pub fn command_line(&self) -> Option<&str>;              // ":wq" or "/word" while it is typed
    pub fn selection(&self) -> Option<Range>;
}
// editor/highlight.rs
pub struct HighlightCache { /* per line: its text's hash, the DocState at its start, its spans */ }
// One cache serves one buffer: `first_changed` holds only along the edits of one buffer, so the
// view makes a new cache whenever the editor loads another text (another target, or the text
// read again after a stale save).
impl HighlightCache {
    pub fn new(max_line: usize) -> HighlightCache;           // limits::HIGHLIGHT_MAX_LINE_BYTES
    pub fn spans(&mut self, buffer: &Buffer, line: usize, budget: &mut Budget) -> Option<&[Span]>;   // None: not reached yet, draw plain
    pub fn behind(&self) -> bool;                            // the last `spans` call returned None for lack of budget
}
// The cache works up to the line asked for, never past it. After an edit it keeps the lines
// before `first_changed` and, aligned from the end by the hash of their text, the unchanged
// lines after the edit. It highlights again from the first changed line and stops at the first
// line of that unchanged end whose incoming DocState equals the stored one; from there the
// stored spans hold. Each line takes min(its length, max_line) plus one byte from the budget: a
// line longer than max_line is a completed plain line (one Plain span; the DocState after it
// is the one before it, except that a fence line opens or closes its fence, §5.7), so it costs
// at most max_line + 1, less than a fresh draw's budget (HIGHLIGHT_MAX_BYTES), and the lines
// after it are reached. The deadline is checked between lines: a slow line finishes, the next
// one waits for the next draw; so each draw with lines left takes at least one, and the line
// asked for is reached after finitely many draws. HIGHLIGHT_STEP_TIME therefore bounds the
// lines begun in a draw, not the time of one line: a draw highlights at most one line past its
// deadline, which under the 4 KiB line limit can take tens of milliseconds (§5.7 `Budget`).
// widgets/editor.rs maps a Pos to a cell by display width: a tab to the next multiple of four,
// a control character as its two-cell caret form, a wide character two cells.
```

**v1.3 (WP-131 and WP-136 declare these; D39–D42).** Added and changed items of the front ends.
Where the code and these argument lists differ after the declaring package, the code wins and
the package's report says how.

```rust
// noted-server: pages/layout.rs
pub enum Tab { Board, Items, Workflows, Labels, Sync, Add }      // Copy; was Board, Tree, Todos, Search,
                                                                 // Sync, Workflows, Labels, Add. Items marks
                                                                 // `/items` and the three old addresses' targets
pub fn pop(summary: maud::Html, panel: maud::Html, open: bool) -> maud::Html;
                                                                 // <details class="pop" data-pop>; `open`: a form
                                                                 // that was refused draws its panel open
pub struct PickOption<'a> { pub value: &'a str, pub label: maud::Html, pub picked: bool }
pub enum PickKind<'a> {                                          // how the choice reaches the server (§10.3 "Picker")
    Own { was: &'a [&'a str], new_field: Option<&'a str> },      // the picker is the field of its own form: the boxes are
                                                                 // named `field`, one hidden `was` per value of `was`,
                                                                 // `new_field`: the name of a "New label" text field
    Into,                                                        // inside a larger form: unnamed, script-only boxes that
}                                                                // write into that form's own field `field`
pub fn picker(field: &str, options: &[PickOption<'_>], multi: bool, kind: PickKind<'_>)
    -> maud::Html;                                               // data-pick: a search field, the list of checkboxes
                                                                 // (radios when !multi), the count read out
pub fn toast(text: maud::Html, undo: Option<maud::Html>) -> maud::Html;   // the fixed box of §10.3, `role="status"`,
                                                                 // `data-toast`; `undo`: the Undo form, if any
pub fn side_row(label: &str, value: maud::Html, edit: Option<maud::Html>) -> maud::Html;   // a row of `data-side`
pub fn button_row(buttons: Vec<maud::Html>) -> maud::Html;       // buttons that belong together, side by side
// `Layout` keeps its fields. `editor_field` is unchanged except for its pane tabs: they are
// named Write and Read (UI3-4).

// noted-server: pages/dag.rs (pure; WP-133 fills it, WP-131 declares it)
pub struct EdgePath { pub from: noted_core::graph::Node, pub to: noted_core::graph::Node,
                      pub d: String, pub dashed: bool }          // `d`: an SVG path, absolute coordinates
pub fn paths(layout: &noted_core::graph::Layout) -> Vec<EdgePath>;   // §10.3 "Connectors"; one per edge, link
                                                                 // edges dashed; the same input gives the same bytes
pub struct DagNode<'a> { pub node: noted_core::graph::Node, pub caption: &'a str,
                         pub status: Option<noted_core::StageStatus>, pub href: Option<&'a str>,
                         pub key: Option<&'a str>,               // the row's `stage_key`: the value of `data-dag-node`,
                                                                 // `data-dag-port` and the ends of `data-dag-edge`
                         pub name: Option<&'a str>,              // the accessible name of a link (else the caption)
                         pub detail: Option<&'a str>,            // a second line under the caption
                         pub class: &'a str }                    // classes besides the status class
                                                                 // (`DagNode::new(node, caption)` sets the rest to none)
pub fn svg(layout: &noted_core::graph::Layout, nodes: &[DagNode<'_>], editable: bool) -> maud::Html;
                                                                 // the <svg> of the tracker and of the workflow graph;
                                                                 // `editable` adds the `data-dag*` hooks and the ports
pub fn svg_marked(layout: &noted_core::graph::Layout, nodes: &[DagNode<'_>], editable: bool, marker: &str)
    -> maud::Html;                                               // `svg` with the id of the arrowhead's <marker>
                                                                 // (`svg` is `arrow`; the tracker's is `arrow-{item id}`)
// pages/graph.rs: `tracker` draws through `dag::svg` and keeps its signature and its hooks.

// noted-server: pages/items.rs, pages/item_edit.rs
pub async fn list(State<AppState>, SignedIn, RawQuery) -> Result<Response, PageError>;              // GET /items
pub async fn peek(State<AppState>, SignedIn, Path<String>) -> Result<Response, PageError>;          // GET /items/{id}/peek
// pages/workflows.rs
pub async fn preview(State<AppState>, SignedIn, Path<String>, CsrfForm<WorkflowForm>)
    -> Result<Response, PageError>;                              // POST /workflows/{slug}/preview: writes nothing
// `WorkflowForm` gains `needs_present: bool`, `stage_key: Vec<String>` and `need: Vec<String>` (§10.2).
// `list` takes the raw query string, not a typed `Query`: axum's `Query` cannot fill a `Vec` from a
// repeated `label` and answers an unknown value with a 400, where §10.2 drops what it does not know.
// The string is parsed by `ItemFilter::from_query` (`noted-core`, WP-132), `open` (an item id: the
// preview pane) is read from the same string. `pages::{tree,todos,search}` keep their handler
// names and answer the redirects of §10.2.

// noted-tui: app.rs
pub enum ViewId { Items, Board, Item, Editor, Workflows, Sync, Help }   // Copy, Default = Items; `Items` replaces
impl ViewId { pub const ALL: [ViewId; 7]; }                      // Tree, Todos and Search; in the order above
pub struct State { .., pub items: views::items::ItemsState }     // replaces `tree`, `todos` and `search`
pub enum SizeClass { Compact, Wide, Extra }                      // Copy, PartialEq, Debug
pub const WIDE_COLS: u16 = 120; pub const WIDE_ROWS: u16 = 28; pub const EXTRA_COLS: u16 = 180;
pub fn size_class(size: (u16, u16)) -> SizeClass;                // Compact when columns < WIDE_COLS or rows < WIDE_ROWS;
                                                                 // Extra from EXTRA_COLS columns; else Wide. Pure.
impl Shared { pub fn class(&self) -> SizeClass; }                // size_class(self.size)
pub enum OpRequest { ..,
    RenameLabel { from: String, to: String, config: Hash },      // ops::rename_label; `config`: the noted.toml hash as drawn
}
// views/items.rs: the five items of every view (ItemsState, handle, draw, offers, …) and
// `Prompt` kinds the filter line needs; `Msg::Go(ViewId::Items)` is what `1`, `2` and `/` send.
// `Msg`, `Effect` and `OpDone` are unchanged: a filter is state, not a store effect.
```

Rules of the v1.3 front ends: nothing here is a store effect except what `ops` already offers.
A request still carries every version its op checks, as the view drew it (§9). The browser's
new routes need a session, a same-origin check and, for the POST, the CSRF token, like their
siblings (§10.1), and a fragment answer (`peek`, `preview`) has `Cache-Control: no-store`.

**Resources in the TUI (v1.3, D43, D44; WP-140 declares the link requests, WP-148 the file ones).**

```rust
pub enum OpRequest { ..,
    EditResource { id: ItemId, resource: String, patch: ResourcePatch, expect: Expect },   // ops::edit_resource
    AttachFile { id: ItemId, path: String, title: Option<String>, expect: Expect },        // ops::import_file, then ops::attach_file
}                                         // AddResource and RemoveResource (v1.1) are sent by the Item view at last
pub enum Job { ..,
    AttachFile { id: ItemId, path: String, title: Option<String>, expect: Expect },        // perform: expand, import, attach; Msg::OpDone
    OpenFile { request: u64, hash: Hash },                                                 // verify, copy to a private temporary directory, spawn the system opener
}
pub enum Effect { ..,
    OpenFile(Hash),                       // update assigns a request id and emits Job::OpenFile
}
```

`path` is the text that was typed, untouched: `update` never reads the file system or the
environment. The worker expands a leading `~` or `~/` with the value of the environment variable
`HOME` (`std::env::var_os`); when it is unset or empty the `~` stays as typed and the answer is
`no such file: PATH`. No dependency is added for it (`directories` is a dependency of
`noted-core`, not of `noted-tui`, and a lift of §3 is not made for one path). It
resolves a relative path against the process's directory, strips one pair of matching quotes
and the backslash before a space (a path dropped on the terminal arrives that way), and
answers a failure as a message (`no such file: PATH`, `PATH is a directory`, `PATH is larger
than 64 MiB`, `PATH is empty`; `OpFailed` as for every op), never a panic. A stale `expect`
answers "changed meanwhile; the file is stored, press `f` again" and reloads the item.
`OpenFile` and the `s` save get the bytes through `StoreJobs::open_blob`
(`noted-tui/src/worker.rs`, which `Job::Preview` uses already): it verifies the hash and, under
`[remote] blobs = "lazy"`, **fetches a blob that is missing from the remote when its
description is in the store** (a pull brings every description), on the worker thread like any
job. The answer "not here yet" with the reason is for the case where that fails (no remote, the
eager policy where sync brings the bytes, the remote lacks them, no network); no new op is
needed. `OpenFile` acts **only on a file whose stored type** is one of the table of §4.6 other
than `application/octet-stream`, `text/html`, `application/xml` and `image/svg+xml` (the types
that the browser may show or that open in a viewer; the rest is a type that a program may run or
interpret); it copies the verified bytes into a new directory below the user's temporary
directory (created with mode 0700) and names the copy by **the cleaned stem of the stored name
and the extension that belongs to the type** (the first one that §4.6's table lists for it:
`pdf` for `application/pdf`, `jpg` for `image/jpeg`, `pptx` for the Open XML presentation, …),
never the stored extension; it starts `open` (macOS) or `xdg-open` (Linux) on the copy with no
shell, and removes the directory when the TUI exits; a crash leaves it. The opener chooses the
program by the extension, and the stored name may come from a peer, a token holder or a hand
edit (§4.6, "first description wins"); a copy that `noted` writes has no quarantine mark, so the
system would not ask before it ran a `.terminal`, `.command` or `.webloc` file, a `.jar` or a
`.desktop` file (Q25). `update` and `offers` decide from the description's type, so a type that
is not on the list never reaches the worker.

**The move outline in the TUI (M11, D46; WP-155 and WP-160 declare nothing) and repositories
(M12, D48, D52, D53; WP-177a declares the two requests and the snapshot field, WP-177b the git
job).** The M11 `OpRequest::AddRepository` over `ResourcePatch::repository` and `Effect::OpenUrl`
for a repository were never built and are replaced.

```rust
pub enum OpRequest { ..,
    AddRepository  { id: ItemId, new: NewRepository, expect: Expect },                        // ops::add_repository; Msg::OpDone
    EditRepository { id: ItemId, resource: String, patch: RepositoryPatch, expect: Expect },  // ops::edit_repository
}                                         // note and delete: SetResourceNote and RemoveResource (v1.1), unchanged
pub struct Snapshot { .., pub clone_dirs: BTreeSet<String> }   // M12: `repository::clone_dirs`, a readdir made with the snapshot
pub enum GitRequest {                     // gitjob.rs; the types are those of noted-git (§5.8)
    Clone(Target, CloneOptions), Update(Target, UpdateOptions), Status(Target),
}
pub enum Effect { ..,
    Git(Box<GitRequest>),                 // update assigns the id; answered with Msg::GitProgress and Msg::GitDone
    CancelGit(u64),                       // sets the job's Cancel
}
pub enum Msg { ..,
    GitProgress(u64, String),             // a cleaned line (`clean_line`, then the view's `printable`), at most ten a second
    GitDone(u64, GitAnswer),              // gitjob.rs: the action's Result<GitReport, GitFailure> behind an Arc (Msg stays
                                          // Clone + PartialEq) and the CloneState read after a `c` or `u` that worked
}
```

`AddRepository` and `EditRepository` are performed by `perform` on the store worker like
`AddResource`: nothing is read from the file system, the network or the environment, and `update`
only builds the request from the typed texts and the item's hash as drawn. **A git request is
not a store job:** `noted-tui/src/gitjob.rs` holds `GitWorker`, a second thread that takes one
`GitRequest` at a time (a clone of twenty minutes must not stop every save behind it on the one
thread of `Worker::spawn`), built by `app::run` with `GitWorker::spawn(store, runner, results)` and
an `Arc<dyn GitRunner>` (`RealGit`; tests pass `FakeGit`; `TuiOptions` does not change). `update` never produces `Effect::Git` for `Msg::Tick`,
`Msg::Reloaded`, a view change, the opening of an item, a sync result or a paste: only the keys of
§9 "Resources (M12)" do (R1, tested with a `FakeGit` that panics when called). The `Target` is built
by `update` from the item as drawn (its address, reference, pin and `hash`); the worker never reads
an item again. After a `c` or `u` that worked, the same job calls `inspect` once (local calls only,
still on the key that was pressed), and that `CloneState` travels in the `GitAnswer`. A stale pin write comes back as `GitFailure::Stale`; the view reloads the item and
says so. The move prompt, `OpRequest::Move` and the stage requests are the ones that exist.
The TUI does not open a repository's address in a browser (M12 has no web address, Q48).


---------------------------------------------------------------------------------------------------

### 5.7 `noted-highlight` (v1.2, D32)

The crate depends only on `syntect` and `two-face`; it takes text and returns token kinds. The
syntax set (two-face, newline form) is loaded once, on first use. Nothing in it panics on any
input. A grammar error in `block` or `LineState` leaves the rest of that block plain. In
`DocState` a fence whose grammar fails is plain up to its closing line, and Markdown goes on
after it; only a failure of the Markdown state leaves the rest of the document plain.

```rust
// lib.rs
pub enum TokenKind {                      // Copy, Eq, Hash, Debug
    Plain, Comment, Keyword, String, Number, Function, Type, Property, Mark,
    Heading, Link, Emphasis, Strong, Quote, Code, Inserted, Deleted,
}
impl TokenKind {
    pub const ALL: [TokenKind; 17];
    pub fn name(self) -> &'static str;    // "plain", "comment", …, lower case
    pub fn class(self) -> &'static str;   // "syn-comment", …; "" for Plain, which gets no element
}
pub struct Span { pub start: usize, pub end: usize, pub kind: TokenKind }   // Copy, Eq; bytes of one line
// The spans of a line cover it exactly, in order, without gaps; neighbours of one kind are joined.
// An empty line has none.
pub fn block(lang: Lang, code: &str, max_line: usize, budget: &mut Budget) -> Vec<Vec<Span>>;
// a fenced block: one entry per line of `code` (split on "\n"; a "\r" before it is Plain);
// a line the budget does not cover, and every line after it, is one Plain span; a line longer
// than `max_line` bytes is one Plain span, leaves the state as it was and costs max_line + 1,
// as every line costs min(its length, max_line) + 1. The crate does not depend on noted-core: every
// caller passes limits::HIGHLIGHT_MAX_LINE_BYTES as `max_line`.

// lang.rs
pub struct Lang(/* private */);           // Copy, Eq, Debug
pub const LANGUAGES: &[(&str, &[&str])];  // (name, aliases) of the table below, in its order
impl Lang {
    pub fn markdown() -> Lang;
    pub fn by_name(name: &str) -> Option<Lang>;   // a name or alias, ASCII case-insensitive
    pub fn from_info(info: &str) -> Option<Lang>; // a fence's whole info string: after leading
                                                  // white space one `{` and then one `.` are
                                                  // skipped when present, and the language is
                                                  // the word that follows, up to white space,
                                                  // `{`, `}` or `,` (`rust`, `{python}`,
                                                  // `{.python}`, `.python`, `{julia, echo=false}`);
                                                  // then `by_name`; None = plain
    pub fn name(self) -> &'static str;
}

// line.rs
pub struct LineState { /* syntect parse and scope state, or failed */ }   // Clone, PartialEq, Eq, Debug
impl LineState {
    pub fn new(lang: Lang, max_line: usize) -> LineState;
    pub fn line(&mut self, line: &str) -> Vec<Span>;   // one line without its line break; a line
                                                       // longer than `max_line` bytes is one Plain
                                                       // span and leaves the state as it was
}

// doc.rs: a Markdown document whose fences hold other languages (the TUI editor)
pub struct DocState { /* the Markdown LineState, the open fence and its LineState */ }   // Clone, PartialEq, Eq, Debug
impl DocState {
    pub fn new(max_line: usize) -> DocState;
    pub fn line(&mut self, line: &str) -> Vec<Span>;   // a line longer than `max_line` bytes is one
                                                       // Plain span and costs at most max_line + 1;
                                                       // it leaves the state as it was, except that
                                                       // a fence line opens or closes its fence
                                                       // ("Fences in a document")
}

// budget.rs
pub struct Budget { /* bytes left, deadline */ }   // Debug
impl Budget {
    pub fn new(bytes: usize, time: std::time::Duration) -> Budget;   // the deadline is now + time
    pub fn bytes(bytes: usize) -> Budget;                            // no deadline; reads no clock (tests)
    pub fn take(&mut self, bytes: usize) -> bool;  // before highlighting that many bytes; false once
                                                   // bytes or time are spent, and from then on
}
// The deadline is checked by `take`, between lines: it is not a pre-emption, and a slow line
// finishes before the budget says no. So a time budget bounds the lines begun, not the time of
// one line. Measured in the dev profile under the 4 KiB line limit: a 4 KiB prose line of
// Markdown 62–77 ms, a 3.8 KB line of minified JavaScript 55 ms, a pathological line up to
// 0.7 s (4,000 backticks through `block` in Markdown; `DocState` reads that line as a fence in
// 0.04 ms). The limit is not lowered and no timeout is added; WP-119 measures the editor's
// case in a release build.
```

**Languages.** One list for the server, the TUI and the browser editor (`tools/web-editor/src/
langs.js` has the same names and aliases); each maps to a syntax of two-face's set:

| Name | Aliases |
|---|---|
| `rust` | `rs` |
| `python` | `py`, `python3` |
| `c` | `h` |
| `cpp` | `c++`, `cc`, `cxx`, `hpp`, `hh`, `cuda`, `cu`, `cuh` |
| `javascript` | `js`, `jsx`, `mjs`, `node` |
| `typescript` | `ts`, `tsx` |
| `html` | `htm`, `xml` |
| `css` | |
| `json` | `jsonc`, `json5` |
| `yaml` | `yml` |
| `sql` | `postgres`, `postgresql`, `psql`, `pgsql` |
| `julia` | `jl` |
| `shell` | `sh`, `bash`, `zsh`, `console`, `sh-session` |
| `toml` | |
| `diff` | `patch` |
| `markdown` | `md` |
| `java` | |
| `lua` | |

These are 18 languages (Q11). CUDA has a grammar neither in two-face nor in CodeMirror, so
`cuda`, `cu` and `cuh` are aliases of `cpp`: CUDA sources are coloured as C++, and the words of
CUDA that C++ lacks (`__global__`, `threadIdx` and the like) are drawn as identifiers. In the
browser Java comes from `@codemirror/lang-java` and Lua from the `lua` mode of
`@codemirror/legacy-modes` (§3).

**Scopes to kinds** (`scope.rs`). For each token, the scopes of its stack are tried from the
innermost outwards; for each scope the first row whose selector equals the scope or is a prefix
of it followed by `.` gives the kind. No match on any scope gives `Plain`. The rows, in order:

| Selectors | Kind |
|---|---|
| `comment`, `punctuation.definition.comment` | Comment |
| `markup.inserted` / `markup.deleted` | Inserted / Deleted |
| `markup.heading`, `entity.name.section` | Heading |
| `markup.underline.link`, `string.other.link`, `meta.link` | Link |
| `markup.bold` / `markup.italic` / `markup.quote` / `markup.raw` | Strong / Emphasis / Quote / Code |
| `string`, `punctuation.definition.string` | String |
| `constant.numeric`, `constant.language`, `constant.character`, `constant.other`, `support.constant` | Number |
| `keyword.operator` | Mark |
| `keyword`, `storage` | Keyword |
| `entity.name.function`, `support.function`, `variable.function` | Function |
| `entity.other.attribute-name`, `support.type.property-name`, `variable.other.member`, `variable.other.property` | Property |
| `entity.name.type`, `entity.name.class`, `entity.name.struct`, `entity.name.enum`, `entity.name.trait`, `entity.name.namespace`, `entity.name.tag`, `entity.other.inherited-class`, `support.type`, `support.class` | Type |
| `meta.paragraph.list` | Plain |
| `punctuation`, `markup.list` | Mark |

A row whose kind is Plain ends the search like any other: the text of a Markdown list item is
inside `meta.paragraph.list`, so it is plain, while its bullet or number
(`punctuation.definition.list_item`, inside `markup.list`) is Mark; without that row all of
a list item's text would be Mark. The highlighting work package may add rows that two-face's
grammars need and lists them here.

**Fences in a document** (`DocState`). On a line outside a fence, after leading spaces and `>`
quote markers, one list marker (`-`, `+`, `*`, or 1 to 9 digits followed by `.` or `)`)
followed by at least one space is skipped; when the text then begins with three or more
backticks or tildes, the line opens a fence (a backtick fence's info string holds no backtick),
so ``- ```rust`` opens one. Its info string gives the language (`Lang::from_info`). The lines up
to the closing line are highlighted in that language, or plain when there is none. The closing
line has, after leading spaces, exactly as many `>` markers as the opening line and then the
same character at least as often, then only white space; no list marker is skipped on it. A
line with fewer `>` markers than the opening line ends the fence before that line, which is
then read as a line outside a fence. Both fence lines are `Mark`. After the closing line the
Markdown state is the one from before the opening line. An unclosed fence runs to the end. A
fence line is recognised from the start of the line whatever its length: an opening or closing
line longer than `max_line` changes the fence state as above, is one Plain span and costs at
most `max_line + 1`; any other line longer than `max_line` leaves the state as it was. An
opening line longer than `max_line` selects a language only when the language word of its info
string (the word `Lang::from_info` reads) ends within the first `max_line` bytes of the line;
otherwise the fence opens with no language and its lines are plain, so the word is never read
past the bound. The rule
works by line, so in rare cases the editor's colours differ from the rendered page; the text is
never affected. Known and accepted: a fence line inside an indented code block, and a fence line
indented by four or more spaces, which opens a fence here where CommonMark reads indented code.
Rendered Markdown (server and TUI preview) finds fences with pulldown-cmark and calls `block`
with `Lang::from_info` of the whole info string that pulldown-cmark gives
(`CodeBlockKind::Fenced`), so a page colours the same fences as the editor; an indented code
block has no language and is not coloured.

**Budget and fallback.** `HIGHLIGHT_MAX_BYTES` and `HIGHLIGHT_PAGE_TIME` bound one rendered page
or preview: one budget for the page, shared by its body, stage texts and resource notes in the
order they are rendered. `HIGHLIGHT_MAX_BYTES` and `HIGHLIGHT_STEP_TIME` bound one draw of the
editor; the editor's cache keeps what earlier draws did, so a long text is coloured over several
draws, never past the last visible line. The lines of a fenced block that the budget covers are
coloured; from the first line it does not cover the block is plain, readable and complete, in
the same `pre.syn-code` (server) or panel (TUI). Nothing waits for highlighting.

**Colours.** Each front end maps kinds to colours: the TUI in `theme.rs` (§9), the dashboard in
`css/syntax.css`, which defines `--tok-comment`, `--tok-keyword`, `--tok-string`,
`--tok-number`, `--tok-function`, `--tok-type`, `--tok-property`, `--tok-mark`,
`--tok-heading` and `--tok-link` for light and dark and one rule per class:

| Kind | Dashboard | TUI | TUI with `NO_COLOR` |
|---|---|---|---|
| Comment | `--tok-comment`, italic | dim, italic | dim, italic |
| Keyword | `--tok-keyword` | magenta | bold |
| String, Code | `--tok-string` | green | — |
| Number | `--tok-number` | yellow | — |
| Function | `--tok-function` | blue | — |
| Type | `--tok-type` | cyan | — |
| Property | `--tok-property` | blue | — |
| Mark | `--tok-mark` | dim | dim |
| Heading | `--tok-heading`, bold | bold | bold |
| Link | `--tok-link`, underline | cyan, underlined | underlined |
| Emphasis / Strong | italic / bold | italic / bold | italic / bold |
| Quote | `--tok-comment`, italic | dim, italic | dim, italic |
| Inserted / Deleted | `--ok` / `--bad` | green / red | — |

Every `--tok-*` colour, `--ok` and `--bad` have a contrast of at least 4.5:1 against `--card` and
`--bg` in both themes; a test computes it from `base.css` and `syntax.css`.


### 5.8 `noted-git` (M12, D52, D53)

The one crate that starts `git`. It depends on `noted-core`, `rustix` (features `process`, `fs`;
already in `[workspace.dependencies]`) and `thiserror`, and on no git library. **`noted`
(the CLI) and `noted-tui` list it; `noted-core`, `noted-sync`, `noted-archive`, `noted-server`
and `noted-highlight` do not**, so no page of `noted serve` and no sync round can call it; a test
reads the manifests and `cmd/serve.rs` (`noted-git/tests/boundary.rs`). The full text of every
rule, the experiments behind it and the threat table are `docs/work/repositories.md` §5 to §8.

```rust
pub trait GitRunner: Send + Sync {
    fn run(&self, call: &GitCall, cancel: &Cancel, line: &mut dyn FnMut(&str)) -> Result<GitOutput, GitError>;
}
pub struct RealGit { /* private */ }      // RealGit::new(): GIT_ALLOW_PROTOCOL = `http:https:ssh`, exactly, and the call's env as it is;
                                          // RealGit::for_tests(TestSetup { home }): `#[doc(hidden)]`, for tests only; after `audit` it
                                          // sets HOME = home, GIT_ALLOW_PROTOCOL = `http:https:ssh:file`, GIT_CONFIG_NOSYSTEM = 1
                                          // and drops XDG_CONFIG_HOME (rule 5, "As built")
pub struct FakeGit { /* a queue of answers, a log of the calls */ }   // not behind a feature: other crates' tests use it
                                          // new(), with_answers(..), push(a), calls(), kinds(), unused(); `run` logs, runs `audit`
                                          // (a call that is not C0 to C10 is `GitError::NotAllowed`, the answer stays), then answers
pub struct FakeAnswer { pub result: Result<GitOutput, GitError>, pub progress: Vec<String>, pub expect: Option<CallKind> }
                                          // ok(stdout), code(n, stderr), signalled(stderr), error(e), .with_progress(..), .expecting(kind)
pub enum Mode { Batch, Interactive }      // Copy; choose_mode(flag, stdin_is_tty, stderr_is_tty) -> Mode, pure
pub enum CallKind { Version, Clone, HasCommit, FetchTip, FetchCommit, Switch, State, Origin, Orphan, Ancestor, Count, Shallow }
pub struct GitArg(/* OsString */);        // GitArg::flag(&'static str); GitArg::value(&str) refuses a leading '-'
pub struct GitCall { pub kind: CallKind, pub args: Vec<GitArg>, pub dir: PathBuf,
                     pub env: Vec<(OsString, OsString)>, pub mode: Mode, pub timeout: Duration,
                     pub size_watch: Option<SizeWatch> }   // WP-174a: `Some` on C1 in batch mode only, else `None`
pub struct SizeWatch { pub dir: PathBuf, pub max_bytes: u64 }   // the directory whose size WP-174b's supervisor reads (`N`) and its limit
pub struct GitOutput { pub code: Option<i32>, pub stdout: Vec<u8>, pub stderr_tail: Vec<String> }
pub struct Cancel(/* Arc<AtomicBool> */); // new(), cancel(), is_cancelled()
pub enum GitError { Spawn(String), Io(String), Stopped, TimedOut(Duration), TooBig(u64),
                    NotAllowed(String), NoAnswer }   // what a runner returns; `From<GitError> for GitFailure`
pub fn clean_line(raw: &str) -> String;   // pure: CSI, OSC, every control, bidi controls, 300 characters (§6.7 of the design doc)
pub fn explain(output: &GitOutput, ctx: &Explain<'_>) -> GitFailure;   // WP-174a: the sentence of §6.9 for a failed call (Explain: host, git_ref, item, rid)
pub fn check_version(stdout: &[u8]) -> Result<(u32, u32), GitFailure>;  // WP-174a: C0's answer; below 2.30 is refused with a sentence
// GitCall::args_lossy() -> Vec<String> and GitCall::env_value(name) -> Option<&OsStr> are for tests and logs; GitArg::as_os_str()

pub struct Target { pub item: ItemId, pub rid: String, pub address: String,
                    pub git_ref: Option<String>, pub pin: Option<String>, pub hash: Hash }
pub struct CloneOptions { pub depth: Option<u32>, pub max_bytes: Option<u64>, pub mode: Mode }
pub struct UpdateOptions { pub to: Option<String>, pub mode: Mode }
pub enum CloneState { NoClone, Broken, Elsewhere { origin: String, expected: String }, NoPin { flags: CloneFlags },
                      AtPin { commit: String, branch: Option<String>, flags: CloneFlags },
                      Behind { by: u64, flags: CloneFlags }, Ahead { by: u64, flags: CloneFlags },
                      Diverged { head: String, pin: String, flags: CloneFlags },
                      PinMissing { pin: String, flags: CloneFlags } }   // Display writes the sentence (WP-174a)
pub struct CloneFlags { pub tracked_changes: bool, pub head_on_no_ref: bool, pub shallow: bool,
                        pub operation: Option<Operation> }   // Copy, Default; what is true of a clone that has one
pub enum Operation { Rebase, Merge, CherryPick, Revert, Bisect }   // Display: "a rebase", "a merge", …
pub enum CloneOutcome { Cloned { commit: String, pinned: bool }, Moved { commit: String }, AlreadyAtPin, NotMoved(String), PinMissing }
pub enum UpdateOutcome { Pinned { commit: String, moved: bool }, AlreadyTip, PinnedNotMoved { commit: String, why: String } }
pub enum GitReport { Cloned(CloneOutcome), Updated(UpdateOutcome), State(CloneState) }
pub enum GitFailure { BadValue(String), Busy, Git(String), Stopped, TimedOut(Duration), TooBig(u64),
                      Stale, NotAllowed(String), Store(OpError) }   // Display: the sentence of §6.9 of the design doc
pub fn inspect(runner: &dyn GitRunner, store_dir: &Path, t: &Target, cancel: &Cancel) -> Result<CloneState, GitFailure>;
pub fn clone_repository(runner: &dyn GitRunner, store: &Store, t: &Target, opts: CloneOptions,
    cancel: &Cancel, progress: &mut dyn FnMut(&str)) -> Result<CloneOutcome, GitFailure>;
pub fn update_repository(runner: &dyn GitRunner, store: &Store, t: &Target, opts: UpdateOptions,
    cancel: &Cancel, progress: &mut dyn FnMut(&str)) -> Result<UpdateOutcome, GitFailure>;

// WP-174a: the builders of C0 to C10 and the environment (pure; none starts a process)
pub struct Calls { /* the clone's name ITEMID-RID, STORE/.noted/repos, the two environments */ }
impl Calls { // `mode` is that of the network calls (C1, C3, C3b); every other call is batch
             pub fn new(store_dir: &Path, item: &ItemId, rid: &str, mode: Mode) -> Result<Calls, GitFailure>;   // this process's environment
             pub fn with_lookup(store_dir: &Path, item: &ItemId, rid: &str, mode: Mode,
                                lookup: &dyn Fn(&str) -> Option<OsString>) -> Result<Calls, GitFailure>;   // tests
             pub fn version(&self) -> GitCall;                                                              // C0
             pub fn clone_new(&self, repo: &Repository<'_>, depth: Option<u32>, max_bytes: Option<u64>) -> Result<GitCall, GitFailure>;  // C1; a max_bytes of 0 or above CLONE_MAX_SIZE_CEILING is BadValue
             pub fn has_commit(&self, at: Place, commit: &str) -> Result<GitCall, GitFailure>;              // C2
             pub fn fetch_tip(&self, at: Place, source: TipSource<'_>) -> Result<GitCall, GitFailure>;      // C3
             pub fn fetch_commit(&self, at: Place, pin: &str) -> Result<GitCall, GitFailure>;               // C3b
             pub fn switch(&self, at: Place, commit: &str) -> Result<GitCall, GitFailure>;                  // C4
             pub fn status(&self, at: Place) -> Result<GitCall, GitFailure>;                                // C5
             pub fn origin(&self, at: Place) -> Result<GitCall, GitFailure>;                                // C6
             pub fn orphan(&self, at: Place) -> Result<GitCall, GitFailure>;                                // C7
             pub fn ancestor(&self, at: Place, ancestor: &str, descendant: &str) -> Result<GitCall, GitFailure>;  // C8
             pub fn count(&self, at: Place, from: &str, to: &str) -> Result<GitCall, GitFailure>;           // C9 (FROM..TO)
             pub fn shallow(&self, at: Place) -> Result<GitCall, GitFailure>;                               // C10
             /* repos_dir, clone_dir, new_dir, lock_path: the paths of item 7 */ }
pub enum Place { Clone, New }   pub enum TipSource<'a> { Branch(&'a str), Tag(&'a str), Head }
pub fn command_env(mode: Mode, state_dir: &Path, lookup: &dyn Fn(&str) -> Option<OsString>) -> Vec<(OsString, OsString)>;
pub fn process_env(mode: Mode, state_dir: &Path) -> Vec<(OsString, OsString)>;   // command_env fed from std::env::var_os
pub fn audit(call: &GitCall) -> Result<(), String>;   // Ok only for a call that Calls could have built (C0 to C10) or a stricter one: its place, environment values, mode, time limit, size watch and arguments; the values of the copied names (PATH, HOME, USER, LOGNAME, TMPDIR, XDG_CONFIG_HOME, SSH_AUTH_SOCK, the proxy and CA names) are not checked, and PATH chooses the git and the ssh that run; RealGit and FakeGit run it first
```

Two choices of WP-174a that the list above shows. The flags of a clone (`CloneFlags`, one value
carried by every variant that describes a clone that exists) replace `AtPin`'s `tracked_changes`,
so that `Behind`, `Ahead`, `Diverged`, `PinMissing` and `NoPin` can say them too. `GitCall::size_watch`
is the only field that tells the supervisor which directory to measure. `command_env` takes the caller's
environment as a lookup because setting a variable of this process needs `unsafe`, which the crate
forbids; a test passes a table and reads the result.

1. **Arguments.** A call is an argument vector, never a shell string. Every value that comes from a
   store, a typed text or a directory is a `GitArg::value`, which refuses a leading `-` a second
   time after the pure checks of §4.2; positionals follow `--`; an option with a value is one
   argument `--option=VALUE`. A call that cannot be built is `GitFailure::BadValue`, and git is not started.
2. **Environment.** `GitCall::env` is built from nothing and copies only `PATH`, `HOME`, `USER`,
   `LOGNAME`, `TMPDIR`, `XDG_CONFIG_HOME`, `SSH_AUTH_SOCK`, the proxy variables, `SSL_CERT_FILE` and
   `SSL_CERT_DIR`; the caller's `GIT_DIR`, `GIT_SSH`, `GIT_EXEC_PATH`, `GIT_CONFIG_*` and the like
   never reach git. It sets `GIT_ALLOW_PROTOCOL=http:https:ssh`, `LC_ALL=C`, `GIT_OPTIONAL_LOCKS=0`,
   `GIT_LFS_SKIP_SMUDGE=1`, `GIT_CEILING_DIRECTORIES`, and, in batch mode, `GIT_TERMINAL_PROMPT=0`,
   empty `GIT_ASKPASS` and `SSH_ASKPASS`, `GCM_INTERACTIVE=never` and a `GIT_SSH_COMMAND` with
   `BatchMode=yes` (interactive: the same without the three that stop a prompt). The ceiling is
   `STORE/.noted`, the parent of the working directory, and git reads the value as a list split at `:`, so
   with a `:` in the store's path it holds two entries and the ceiling does not hold; what holds instead
   is that every call but C0 and C1 names its repository with `--git-dir`, and that `clone` and `--version` discover none.
3. **Options of every call** (`HARDEN`, after the global `--git-dir` and `--work-tree`):
   `-c core.hooksPath=/dev/null -c core.fsmonitor=false -c core.askPass= -c submodule.recurse=false
   -c transfer.fsckObjects=true -c fetch.fsckObjects=true -c gc.auto=0 -c maintenance.auto=false
   -c advice.detachedHead=false -c color.ui=never -c http.lowSpeedLimit=1000
   -c http.lowSpeedTime=60`. No `filter.*` key is among them on purpose: the user's own filters
   run (Q49; `repositories.md` §6.5).
4. **The calls** (and no other; `D` is `STORE/.noted/repos/ITEMID-RID`, `N` its `.new-` twin, `G(X)`
   is `--git-dir=X/.git --work-tree=X`; the working directory is `STORE/.noted/repos`):

   | # | Call | Arguments after `git` | Network |
   |---|---|---|---|
   | C0 | version | `--version` (below 2.30: refused with a sentence) | no |
   | C1 | clone | `HARDEN clone --no-recurse-submodules --template= --origin=origin --progress [--branch=REF] [--depth=N] -- ADDR N` | yes |
   | C2 | has commit | `G(X) HARDEN rev-parse --verify --quiet --end-of-options COMMIT^{commit}` | no |
   | C3 | fetch the tip | `G(X) HARDEN fetch --no-recurse-submodules --no-tags --refmap= --progress -- origin +refs/heads/REF:refs/noted/tip`; if the branch is missing `+refs/tags/REF:…`; with no reference `+HEAD:refs/noted/tip` | yes |
   | C3b | fetch a commit | `G(X) HARDEN fetch --no-recurse-submodules --no-tags --refmap= --progress -- origin +PIN:refs/noted/pin` | yes |
   | C4 | move | `G(X) HARDEN switch --quiet --detach --no-recurse-submodules --no-overwrite-ignore -- COMMIT^{commit}` | no |
   | C5 | state | `G(X) HARDEN status --porcelain=v2 --branch -z --untracked-files=no --ignore-submodules=all` | no |
   | C6 | origin | `G(X) HARDEN config --local --includes --get-all -z remote.origin.url` | no |
   | C7 | orphan test | `G(X) HARDEN for-each-ref --contains=HEAD --count=1 --format=%(refname) refs/heads refs/tags refs/remotes refs/noted` | no |
   | C8 | ancestor | `G(X) HARDEN merge-base --is-ancestor A B` | no |
   | C9 | count | `G(X) HARDEN rev-list --count A..B` | no |
   | C10 | shallow | `G(X) HARDEN rev-parse --is-shallow-repository` | no |

   C6 reads every value of the key that `fetch origin` can read from the clone's own configuration
   (`--local --includes --get-all`: `.git/config` and the files that its `include` and `includeIf`
   lines name; with `-z` each value ends in a NUL, so one value is the same bytes as `--get -z`
   gave): more than one value means the clone is not the address's, because `fetch origin` uses
   the first value and `--get` reads the last. C6 does not see, by design, the global and system
   configuration with the files they include (a `remote.origin.url` there is the person's own,
   Q49) and a `url.<x>.insteadOf` in any configuration, also the clone's own, which redirects
   `fetch origin` while C6 shows the stored value; a person who can write the clone's
   `.git/config` can send `fetch` elsewhere, and C6 is a check against a directory that holds
   another repository, not a guard against that person. Where `fetch` and C6 differ otherwise, C6
   shows the clone as elsewhere and never as the address's: a second value (also the same one
   twice), a url that only `.git/config.worktree` (`extensions.worktreeConfig`) or only a legacy
   `.git/remotes/origin` file holds (C6 answers rc 1, none) and a `url` without a value all show it
   so, an `include` of a file that is missing is skipped by git and by C6 alike, and one that is
   unreadable or malformed makes every `git` call on the clone fail, C6 with them.

   `noted` never runs `push`, `commit`, `merge`, `rebase`, `pull`, `reset`, `clean`, `stash`, `gc`,
   `prune`, `remote`, `submodule`, `lfs`, or `config` with a write (C6 reads `remote.origin.url` and
   nothing else), never edits a file in a clone
   and never deletes anything in it. It removes only the `N` it made (R4).
5. **Time.** C1 has `GIT_CLONE_TIMEOUT`, C3 and C3b `GIT_FETCH_TIMEOUT`, every other call
   `GIT_LOCAL_TIMEOUT` (batch mode only; interactive has none). `Cancel` is polled every
   `GIT_POLL`. A cancel, a timeout or a clone that grows past its size limit (`CLONE_MAX_BYTES`, or
   the `--max-size` of the command, from 1 byte up to `CLONE_MAX_SIZE_CEILING`; `clone_new` builds
   no other and `audit` passes no other) sends `TERM` to
   the child's **process group**, then `CONT`, waits `GIT_STOP_GRACE`, then `KILL`, then waits for the
   child; `N` is then removed (by the action of WP-175, not by the runner, which knows `N` only as
   `SizeWatch::dir`). The supervisor is `noted-git`'s own (`real.rs`, `rustix`).

   *As built (WP-174b), what the text above leaves open.* **Order of `run`:** `audit` (a refusal is
   `NotAllowed`, nothing is started); a `Cancel` that is already set is `Stopped`, nothing is
   started; for C1 less than `CLONE_MIN_FREE_BYTES` free on the volume of `call.dir` is
   `NotAllowed("not enough free space for a clone …")` (a volume that cannot be asked does not
   refuse); then the child starts. **Environment:** the child gets `GitCall::env` after
   `env_clear()` and nothing else; only a runner of tests changes it, and only after `audit`
   (`TestSetup { home }`: `HOME`, `GIT_ALLOW_PROTOCOL` with `file` added, `GIT_CONFIG_NOSYSTEM=1`,
   no `XDG_CONFIG_HOME`, so that a test reads no configuration of the machine; git cannot allow
   `file` for one address only, so the runner of tests allows it and the address reaches a local
   repository through `insteadOf` in that `HOME`). A test of `tests/boundary.rs` fails when a
   source of another crate names `for_tests` or `TestSetup`. **Batch:** the child leads a process
   group of its own, stdin is `/dev/null`, stdout and stderr are pipes that one supervisor thread
   reads without blocking (neither read waits for the other); the callback runs on the caller's
   thread, in `catch_unwind`, behind a queue of 64 lines, so a slow callback delays neither the
   timeout nor the stop (progress lines beyond the queue are dropped; `stdout` and `stderr_tail`
   are not); a panic of the callback stops the child the same way and is resumed once the child is
   gone. A line is cut at 4096 bytes; `stderr_tail` keeps the last lines that fit in
   `GIT_MAX_OUTPUT_BYTES` (the oldest go). `stdout` is kept up to `GIT_MAX_OUTPUT_BYTES`; a child
   that prints more is not stopped for it (it ends by itself and leaves no lock behind), the rest
   is read and dropped, and the call ends in `GitError::Io("the answer on standard output was
   longer than 256 KiB and was not used")`: no part of such an answer is returned, and an answer
   of exactly the limit is. **C5** (`status`) alone is the exception: it returns the first
   `GIT_MAX_OUTPUT_BYTES` of its answer, because its reader takes an answer as long as the limit
   as tracked changes (the `# branch.*` headers come first, so a cut loses only entries); every
   other call is an error. `SizeWatch` is summed (for every entry the larger of its length and
   the blocks the volume gave it, so that a tree of many small files counts as the space it
   takes; links not followed) every 2 s within 250 ms, and once more after a clone exits; more
   than `max_bytes` stops the child (`TooBig`). **Stop:** `TERM` to the group, `CONT`, both
   pipes are read every 5 ms while it waits, after `GIT_STOP_GRACE` `KILL` to the group, then
   until the child is reaped and the group is empty (at most 5 s more, else `GitError::Io`). A
   stopped child is not an exited one. Stopped by `Cancel`, the clock or the size, a call returns
   `Stopped`, `TimedOut(timeout)` or `TooBig(max_bytes)`; a child that ends by itself returns its
   `GitOutput`. When it left a process in its group, that process gets the same stop (`TERM`,
   `CONT`, `GIT_STOP_GRACE`, `KILL`, then at most 5 s for the group to empty), so a successful
   call can return that much later than the child's exit (measured 3.3 s to 3.7 s for a member
   that ignores `TERM`); only after that does the supervisor keep reading for at most 1 s, so that a
   process outside the group that holds a pipe does not hold the call. A zero `timeout` means
   none. **Interactive:** no group, no pipes, the terminal is inherited, no timeout; only
   `Cancel` stops it (`TERM` and `CONT` to the child, the same grace, `KILL`). **Not reached:** a
   process that leaves the group (`setsid`, or `set -m` in a script) gets no group signal, and
   nothing bounds it: it runs on after the call until it ends by itself, because a timeout
   bounds the call and not that process, and interactive mode has none. The leader is `KILL`ed
   only when the call is stopped. `HARDEN` switches `gc.auto` and `maintenance.auto` off only so
   that git itself does not start such a process (an automatic `gc` or `maintenance` detaches
   itself); `tests/real_git.rs` shows the case of a member in a group of its own.
6. **Output** is bytes, decoded lossily, split at `\n` and `\r`, and every line that `noted`
   prints, draws or logs goes through `clean_line`. Interactive mode is the one exception.
7. **A clone** is made in `N`, then renamed to `D`; a lock file `.noted/repos/.lock-ITEMID-RID`
   (`rustix::fs::flock`, an advisory lock taken without waiting, which the kernel drops on exit) keeps two processes off one clone;
   free space of at least `CLONE_MIN_FREE_BYTES` is checked first.
8. **One write.** An action runs git **outside every lock of the store** and writes to the store
   **at most once**: `ops::pin_repository(store, &t.item, &t.rid, PinChange { address, git_ref, pin }, Expect::Hash(t.hash), ACTOR)`,
   with the `address` and `git_ref` of its `Target`. It reads no item. `clone` writes a pin only
   for a resource that has none (the HEAD it cloned); `update` and `update --to` are the only
   actions that move one. **The pin is the only write of this crate to the store.**
9. **What `clone` and `update` do** is `docs/work/repositories.md` §7.2 and §7.3; what a device
   shows when the synced pin differs from its clone is §7.5 there. In short: `clone` brings a clone
   to the pin and moves HEAD only when nothing is lost (no tracked changes; **no rebase, merge,
   cherry-pick, revert or bisect in progress**, found by `symlink_metadata` of six names in `.git`
   and no git call; HEAD on a branch, or on a ref); `update` fetches the tip of the reference, pins it when it differs, and moves HEAD under
   the same rule. C4 carries `--no-overwrite-ignore` (without it git overwrote an ignored file or
   directory that the target tracks), so a C4 that git refuses is `nothing was moved` with git's
   first line and the pin of `update` stays written; any text on C5's standard error is read as
   tracked changes (`repositories.md` §7.3a). C4 names `COMMIT^{commit}`, so that a branch of the
   clone named like the pin does not take over (git read the branch first and moved to its commit
   with exit code 0), and C3 and C3b carry `--refmap=`, so that a fetch does not also move
   `refs/remotes/origin/*` (`repositories.md` §6.2a and §6.4). C7 counts only branches, tags, remote-tracking refs and
   `noted`'s own `refs/noted/tip` and `refs/noted/pin` (not `refs/stash` or `refs/bisect/*`, which
   do not keep work; `repositories.md` §6.4), so C3b writes `refs/noted/pin`.

    *As built (WP-175), what rules 7 to 9 leave open.*

    * **C7 runs before the fetch (tier H).** "HEAD is held by no ref" is the verdict of the `inspect`
      state read *before* C3. A forced `+…:refs/noted/tip` fetch, after the host rewrote history,
      moves `refs/noted/tip` off the commit that `noted`'s own detached HEAD sits on and leaves
      that commit with no ref (git 2.54.0); a C7 run after it would call `noted`'s own HEAD the
      person's. After the fetch C5 and the six names are read again, and a detached HEAD at the
      same commit as before keeps the verdict taken before (`history_rewritten_upstream_…`). That
      verdict is not taken again after the fetch: a person who removes the only ref that holds a
      detached HEAD while the fetch runs gets the move, and the commit is then held only by the
      reflog of HEAD (a stronger re-check is not built).
    * **Order of an action.** The directory of the calls, C0, the checks of the stored values
      (the address alone, then the reference, then the pin, then the three together), the lock
      (`Busy` is `another noted process is working on this clone`, after C0 and before any other
      call), then `inspect`'s reads. The lock file is opened with `O_NOFOLLOW` and no `git` child
      inherits it (close-on-exec; a test starts a child while it is held). `inspect` itself runs
      no `git` for a clone that does not exist, not even C0, and never touches the network.
    * **A cancel.** A new clone is made in `N` and every call that can fail or be stopped runs
      before the rename, so a failure, cancel, timeout or size stop removes `N` (a real directory
      that is a direct child of `.noted/repos`; a link of that name is neither followed nor
      removed) and leaves no clone and no pin; after the last call the rename and the write are
      a moment and a cancel is too late. An `update` that is stopped before its pin is written
      leaves the pin and the clone as they were; after the write a failed or stopped move is
      `PinnedNotMoved`. A `.new-ITEMID-RID` found at the start is removed by the next clone of the
      same resource; one that is not a directory stops it. A link that is put at `.new-ITEMID-RID`
      while `git clone` runs is never followed by `noted`; if that clone is then stopped, git's own
      cleanup of the directory it was given follows it. A `clone` whose pin write is refused as
      stale (the item changed while git ran) keeps its clone and answers `NotMoved("the clone is
      made at COMMIT; the item changed while git was running, so the pin was not written; noted
      repo update pins the tip")`, with COMMIT the short id; the `Stale` failure of `update` is as
      before.
    * **The directories that an action reads.** `X` (the clone) and `X/.git` are read by
      `symlink_metadata` in `find` at the start of every state read of `inspect`, `clone` and
      `update`, before the first call that runs inside `X` (C0 does not): a link or a file at
      either is a broken clone, and nothing follows it. `.new-ITEMID-RID` (`N`) is read
      before `git clone` starts (`clear_stale`: a real directory is removed, a link or a file
      stops the action), again right after `git clone` returns and right before the rename
      (`check_new`: anything but a real directory stops the action and nothing at that name is
      removed). A swap after a check is followed by the later calls of the same action, and `update`
      does not read `X` again after its fetch (`recheck` runs C5 and C4 against what is at `X`
      then). A local actor who can write `.noted/repos` can do the same by hand, and can write the
      clone, its configuration and the pin directly.
    * **What C5 does not see.** A file marked `assume-unchanged` or `skip-worktree` is not in its
      answer, and a changed submodule is left out by `--ignore-submodules=all`, so none of them is
      `tracked changes`. C4 never changes a submodule (`--no-recurse-submodules`) and git's own
      check in C4 refuses to overwrite a file of the first two kinds (git 2.54.0: `Your local
      changes to the following files would be overwritten by checkout`): the move is then
      `NotMoved` for `clone` and `PinnedNotMoved` for `update`, with the line git gave, and the
      file is as it was.
    * **The reader of C6.** `inspect` reads the standard output of C6 as a list of values, each
      ended by a NUL, and compares exactly one value with the address. Anything else is
      `Elsewhere` and never the address's: two or more values (also the same one twice), one
      empty value, no NUL at all, bytes after the last NUL; exit code 1 (no value) stays
      `Elsewhere` with `(none)`. For two or more values `origin` is `more than one address (N):`
      and the first three values in the order git printed them, each through `clean_line`, an empty
      one as `(empty)`, then `, and K more`, so that the sentence reads `the clone's origin is more
      than one address (2): A, B; the reference says R` and never shows only the value that equals
      the address; for an answer that is not a list it is `an answer of git that is not a list of
      addresses` with the bytes, a NUL written `\0`. `clone` and `update` then stop after C0 and
      C6 (no C3, C3b or C4, no pin). For several values and for an answer that is not a list the
      sentence offers only to move the directory away: `git remote set-url` stops on several values
      in the clone's own file and leaves an included one, so it cannot make the clone the
      address's; for one empty value it offers both ways out, as for any other address.
    * **C6 and a rewrite rule (a written limit).** What C6 reads and what it does not see is in
      the paragraph under the table of calls. For `update` it means: a `url.X.insteadOf` rule that
      git reads (the person's own, which D52 keeps, or the clone's) sends `fetch origin` to another
      address while C6 shows the stored one, and `update` then pins what that address gives. That
      stays, as that paragraph says. Whether a rule in the clone's own configuration should make
      the state `Elsewhere` is the owner's question.
    * **Output past the bound.** Only C5 comes back cut: the runner keeps the first
      `GIT_MAX_OUTPUT_BYTES` of its stdout and says nothing, and C5 prints its headers first, so a
      cut loses only entries after them and an answer as long as the bound is read as tracked
      changes. Every other call whose stdout passes the bound is a `GitError::Io` of the runner,
      and the action stops with `git could not be run: the answer on standard output was longer
      than 256 KiB and was not used`, having written nothing. Of the calls that are read only C6
      could meet it, and only for values that together are longer than the bound (C6 is
      `--get-all`; a configuration edited by hand); C7 has `--count=1`, and C2, C8, C9 and C10
      print one id, nothing, one number and one word.
    * **Texts and values.** The actor of the write is `"git"` (`noted-core` has no actor for this
      crate). A commit that `update --to` cannot find is `the commit XXXXXXX is not in the clone
      and the host did not give it: …`. A commit is looked for by C2, then C3 and C2, then C3b
      and C2 (a C3b that exits with a failure is not followed by a C2). A refused C4 (exit code 1
      or 128) is `nothing was moved: git said …` for `clone` and `git said: …` in the brackets of
      `update`; a HEAD that is not where `inspect` saw it after the fetch is `the clone changed
      while git was running` (`update` only: it has pinned, and says so; a `clone` that fetched
      reads the state again and decides on that). Every text that git gave goes through
      `clean_line` before it is put in a failure or an outcome.
    * **The R1 tests are split.** `noted-git/tests/actions.rs` drives `Store::open`, `Index::build`,
      `ops::load_item`, `Store::inconsistent_docs`, `ops::edit_repository` and `inspect` on a missing
      clone with a recording `git` first on `PATH` and a `FakeGit` that panics when called, and reads
      every `Command::new(` of `crates/*/src` against a list in which none is `git`; the process-level
      half (`noted show`, `doctor`, `sync`, a page of the server, with the same recording `git`) is
      WP-176's, which owns the binary.
10. **Tests.** `FakeGit` shows the vectors, the environment, the mode, the order and the single write
    (WP-174a: `tests/calls.rs` the vector of each of C0 to C10 and what `GitArg::value` refuses, `tests/env.rs`
    the environment of each mode and that no caller variable leaks, `tests/clean.rs` `clean_line` and the
    sentences, `tests/boundary.rs` the manifests);
    `tests/real_git.rs` (WP-174b) runs `RealGit::for_tests(TestSetup { home })` against a local
    repository in a temporary directory, with a temporary `HOME`, no network and no read of the
    developer's `~/.gitconfig` or of the system configuration, and needs `git` 2.30 or newer on
    `PATH` (where it is missing or older the tests fail with `these tests need git 2.30 or newer on
    PATH`; they are not ignored); every case that must leave no process asserts it by signal 0 to
    the recorded process group; `network_clone` is the one test that is `#[ignore]`d.

---------------------------------------------------------------------------------------------------

## 6. Command line

The definition is `crates/noted/src/cli.rs` (clap derive); `noted help` and `--help` on every
command print it.

```
noted                                  same as `noted tui`
noted init [DIR] [--name NAME]         create a store
noted clone URL [DIR]                  create a local store from a server (asks for a token)
noted remote set URL | show | remove   configure the remote of this store
noted login                            store an API token for the remote
noted sync [--dry-run]                 pull, merge, push
noted status [--json]                  pending local changes, parked conflicts, last sync
noted conflicts [list [--json] | show ID | restore ID | drop ID]
noted tui [--ascii]
noted serve [--bind ADDR] [--config FILE] [--allow-host NAME]… [-b]
noted add [--parent REF] [--todo] [--workflow SLUG | --own-stages] [--tag TAG]… TITLE
noted ls [REF] [--json] | tree [REF] [--json] | show REF [--json] | edit REF
noted mv REF (--parent REF | --root | --before REF | --after REF)
noted rm REF [-r]
noted todo ls [--view active|blocked|open|done|cancelled|all] [--tag TAG] [--json]
noted todo set REF STAGE STATUS | tick REF [STAGE] | cancel REF | reopen REF
noted link REF URL [--title TEXT] [--archive]
noted attach REF FILE [--title TEXT]          (v1.3, D44) a local file as a resource
noted unlink REF RESOURCE                      (v1.3) remove a link or a file resource; the bytes stay
noted archive REF [--url URL | --all]
noted workflow ls [--json] | new SLUG | edit SLUG
noted doctor [--fix] [--json]          validate the store, rebuild caches, report lost items
noted server [--config FILE] hash-password | token create NAME | token revoke NAME
```

* `REF` is an item id, a unique prefix of at least 6 characters, or `@title words` when exactly
  one title contains every word (`Index::resolve`). `STAGE` is a stage id, a 1-based number or a
  unique name prefix. `STATUS` is `not_started`, `in_progress`, `blocked`, `done` or `skipped`
  (`not-started` and `in-progress` are accepted too).
* `add --workflow` implies `--todo`. A todo without `--workflow` gets the store's
  `todo.default_workflow`. **M11 (Q42):** `add --own-stages` implies `--todo` and makes a todo with
  no workflow and one stage "Done" (D47); it conflicts with `--workflow` (clap's usage error).
* `mv` takes exactly one of its four flags: `--parent` makes the item the last child of that
  item, `--root` the last root item; `--before` and `--after` put it next to the named item,
  under that item's parent.
* `rm` refuses an item that has children unless `-r` (`--recursive`) is given.
* `tick` marks the given stage done; without `STAGE` it marks the first stage that is not done
  or skipped.
* `edit` and the TUI editor capture the source hash and open `$VISUAL`, `$EDITOR` or `vi` on a
  temporary copy of the complete item file. On exit they submit its bytes and the captured hash
  to `save_edited_item`. Invalid or stale edits leave the real item and its log unchanged; an
  invalid draft is reported and reopened on request.
  **Changed:** (DATA-1, UI-5) On a stale CLI item/workflow or TUI item save, keep the exact
  draft in its private device-local directory and report its path. Never retry against a newer hash.
  **Changed:** (CONF-4) CLI and TUI use the same editor argv. An existing executable path may
  contain spaces. Otherwise whitespace separates arguments, single or double quotes group text,
  and all other characters are literal. The draft path is appended as one argument; no shell runs.
* `archive` without a flag archives every link of the item that has no archived copy; `--url`
  only that link; `--all` every link again.
* `attach REF FILE [--title TEXT]` (v1.3, D44) reads the item's hash first (as `link` does),
  runs `ops::import_file` and then `ops::attach_file` with that hash, and prints
  `attached r2k9vd: Kickoff slides.pptx (application/vnd.openxmlformats-officedocument.presentationml.presentation, 2.4 MB)`.
  A stale hash (the item changed while a large file was copied) exits 1 with "the item changed
  while the file was copied; the file is stored, run the command again": the second run finds
  the same blob. A file that is missing, a directory, empty or over 64 MiB exits 1 with the
  message of the op. `unlink REF RESOURCE` runs `ops::remove_resource` for the id that `show`
  prints (no prefix matching) and, for a file, adds "the file stays in the store". `show`
  lists a link as `ID link TITLE URL`, a file resource as `ID file TITLE TYPE SIZE` and, with `--json`, as an object with
  `file` (the hash), `media_type`, `size` and no `url`; `ls --json` is unchanged. `link`
  refuses nothing new; `archive` skips file resources. Both new commands are one line of
  `cli.rs` and one function of `cmd/items.rs`, and are not in the TUI or web (they are
  there as keys and forms, D43).
* `conflicts` without a subcommand is `conflicts list`.
* Global flags, accepted before or after the command: `--store DIR`, `-q` (errors only), `-v`
  (repeatable; not together with `-q`). `--json` exists on the listing commands shown above.
* Exit codes: 0 success, 1 runtime error (including a sync that parked conflicts), 2 usage error.
* Errors are printed to stderr as `noted: error: …`. Diagnostics go through `tracing` to stderr
  in the form `noted: warning: …`.
* Until its work package is done, a command prints `noted: error: not implemented` and exits
  with 1. `crates/noted/tests/skeleton.rs` lists every command as implemented or not; the work
  package that implements a command moves its line.

**v1.2 commands (D27–D31).** `cmd/label.rs` holds `label`, `cmd/board.rs` holds `board`; the
stage and workflow commands join `cmd/todo.rs` and `cmd/workflow.rs`:

```
noted label ls [--json]                         every label, defined or carried
noted label add REF LABEL… | remove REF LABEL…  put labels on an item or take them off
noted label define NAME [--color HEX] [--description TEXT]   create or change a definition
noted label rename OLD NEW | delete NAME        in noted.toml, the columns and every item
noted board [--json]                            the board: its columns and their cards
noted board init                                default columns for this store, todos sorted in
noted board columns [LABEL…]                    print the columns, or set them in this order
noted board mv REF (COLUMN | --unsorted) [--top | --before REF | --after REF]
noted todo needs REF STAGE [NEEDED…]            set the stages that STAGE waits for
noted todo note REF STAGE [TEXT]                set a stage's text
noted workflow stages SLUG [--json]             a workflow's stages with their ids and needs
noted workflow stage SLUG add NAME [--after N] | rename N NAME | describe N [TEXT]
                          | needs N [M…] | mv N TO | rm N
```

* `add` and `todo ls` take `--label LABEL` for `--tag TAG`; `--tag` stays as an alias, and
  the JSON key of every listing stays `tags`. `LABEL` is a label name (`is_tag`); a name that is
  not valid gives a usage error.
* `label ls` prints one line per label that is defined or carried: name, colour (`-` when not
  defined), the number of items and of todos that carry it, `column` when it is a board column,
  and the description. `--json` prints `[{name, color, description, items, todos, column}]`
  (`color` and `description` null when not defined). Labels are sorted by name.
* `label add` and `label remove` call `ops::set_labels`. Adding a label that is not defined is
  allowed (D27) and prints nothing extra.
* `label define` calls `ops::define_label`. A new definition without `--color` has no colour
  and is drawn neutral (§4.5); for an existing one, a flag that is not given keeps its value,
  and `--color none` removes the colour. `HEX` is `#` and six hex digits, either case.
* `label rename` and `label delete` read `noted.toml` (`ops::load_config`), call
  `ops::rename_label` and `ops::delete_label` with its hash, and print the number of items
  changed. `rename` refuses a target that is defined, carried or a column (`noted: error:
  label done exists`) and a target equal to the source; there is no merge of two labels. The
  change covers the items that carry the label when the command runs (§5.4 "Bulk ops").
* `board` prints the columns of `Index::board` in order: a heading `Unsorted (N)`, then
  `LABEL (N)` per column (N its open cards), each followed by its open cards as in `todo ls`
  (short id, title, progress) and, when it has closed cards, `  Closed (M)` and those cards in
  their order with their state (`done` or `cancelled`) after the title. The CLI folds
  nothing. `--json` prints `{columns: [{label, open: [id…], closed: [id…]}]}` (`label` null
  for Unsorted).
* `board init` calls `ops::board_init` with the hash of the `noted.toml` it reads first and
  prints the number of todos sorted in. On a store that has columns it only sorts todos
  without a column label; run twice, it changes nothing.
* `board columns` without labels prints the columns one per line; with labels it calls
  `ops::set_columns`. Labels that become columns need not be defined. There is no command to
  clear the columns; `noted.toml` is the place for that.
* `board mv` calls `ops::move_card`: `COLUMN` is a column label, `--unsorted` the Unsorted
  column; the card goes to the end of the ranked cards unless `--top`, `--before` or `--after`
  (an open card of that column) says otherwise. A closed card changes its column only and
  keeps its rank (§5.4); the place flags are not used for it. It takes `plan_head()`, builds the index, reads the
  card and `noted.toml` (`ops::load_config`) once, and passes the index with that seq and the
  two hashes (§5.4). It changes no stage (D28) and no other card; when no rank fits it prints
  the message of `NoRank` (`noted: error: no place above 01J…; move 01J… further down
  first`).
* `todo needs` calls `edit_stages(SetNeeds)`: STAGE and every NEEDED are `STAGE` arguments as
  above; with no NEEDED, STAGE waits for nothing. An unknown stage, the stage itself and a cycle
  are refused (`noted: error: stage Draft would close a cycle: Draft, Review, Draft`, the
  witness of §5.2).
* `todo note` calls `edit_stages(SetNote)`. With `TEXT` that is the note (`""` removes it).
  Without `TEXT` the editor of `edit` opens on the current note in a temporary file; on exit the
  file's text is saved against the item's hash captured before, and a stale save keeps the draft
  as for `edit`.
* `todo set` and `todo tick` refuse to give a waiting stage any status but `not_started`,
  naming what it waits for (`noted: error: stage Send welcome mail waits for Request Okta PAM
  OPA and Provision Slurm account`); setting it back to `not_started` is allowed.
  **Changed (v1.2):** `tick` without `STAGE` finishes `Todo::next_stage` (§4.3), which skips
  waiting stages; when every unfinished stage waits it refuses as above.
* `show` lists after each stage what it needs (`needs: Draft, Data`), marks a waiting stage
  `waiting` and prints a stage note of several lines indented below its stage; its JSON gains
  `needs` (ids) and `waiting` per stage and `rank`. The stage list is in list order (§4.3).
* `workflow stages` prints the stages of the workflow in order: number, `id` (or `-`), name and
  `needs` by id. `workflow stage` calls `ops::edit_workflow`; `N` and `M` are 1-based stage
  numbers, a template `id` or a unique name prefix, turned into `StageKey::Id` for a stage
  that has an id and `StageKey::Row` otherwise; `TO` is a 1-based number. `describe` without
  `TEXT` opens the editor like `todo note`. Existing todos do not change (D8).
* `doctor` also lists, per todo, the diagnostics of `graph::diagnose` (§4.2: dangling,
  self and repeated needs, too many needs, cycle groups, started waiting stages), todos with
  more than one column label (§7.3) and every doc of `Store::inconsistent_docs`, `noted.toml`
  itself included (§4.7). It scans first and fixes after the scan, never inside a visitor.
  `--fix` then raises such an inconsistent store to schema 2 (**M12:** to the highest level any
  doc needs, 2 or 3; `ops::raise_schema`, once: one
  hash-checked write of `noted.toml`, in the phases of §5.4 "Planning") and keeps the v1.1
  repair of a derived `todo.state` (an `ops::update_item` with an empty patch and the hash it
  read, for an item whose only problems are `todo.state`). It changes none of the new
  findings, because which edge or label to drop is the user's choice; each is repaired by
  the ordinary op on that todo.
* `doctor` (text form) prints as its first line the schema that `Store::config` reads before
  the scan and before any fix: `schema 1` or `schema 2: this store needs noted 1.2 or later`
  (**M12:** or `schema 3: this store needs a version of noted that has repositories`).
  The line for schema 1 promises nothing about v1.1: a schema 1 `noted.toml` with schema 2
  content (an empty `[board]` added by hand, say) is one that v1.1 refuses, and the finding
  that follows says so. The problems or `no problems found` follow as in v1.1. `--json` is unchanged,
  a list of the problems as strings (`[]` when there are none), because v1.1 tests and
  scripts read it whole.
* **Schema notice (Q10).** The binary observes the schema through the store handle that the
  command itself opens, in the command's own opening mode, and never opens a store for the
  notice: the first `Store::config` of the handle that `Context::store` or
  `Context::store_and_index` gives the command, and for `init` that of the handle `Store::init`
  returned for the directory `init` resolved (schema 1, read before `ops::board_init`). When
  the command ends, with success or with an error, it reads `Store::config` once more through
  the same handle. When it was 1 and is now 2 it prints once on standard error `noted: the
  store is now schema 2; noted 1.1 can no longer open it` and nothing else changes: the exit
  code, the error message and standard output are those of the command. Any command can do
  this, `init`, `board init`, `label define`, `todo needs`, a note of several lines,
  `doctor --fix` and a `sync` that pulled a `noted.toml` of schema 2 among them, also one that
  fails after the raise; **Changed (M12, D50):** the same observation prints a second sentence
  when the schema was 1 or 2 and is now 3, on standard error, once: `noted: the store is now
  schema 3; versions of noted before this one can no longer open it` (`noted repo add` is the
  command that does it; for a rise from 1 to 3 in one command both lines print, 2 then 3, 2's first); no op returns whether it raised the schema and no op signature
  changes. Nothing is observed, and no store is opened, for a command that opened none before
  it ended, for `init`'s default store (only the directory it creates counts), `clone`,
  `noted` without a command and `noted tui`, `serve`, the server administration commands and
  `sync --dry-run` (whose preview handle writes nothing, so it cannot raise; it writes no
  private file for the notice either). The TUI and the dashboard say nothing extra (§4.7).
  When the first or the second read fails, nothing is printed. `cmd/init.rs` exposes its two
  steps for this, `create` (resolve the directory, `Store::init`, return the handle) and
  `finish` (`ops::board_init` on that handle); `init` runs both.
* `init` creates the store with `Store::init` (schema 1, the v1.1 bytes) and then calls
  `ops::board_init` (not `ops::set_columns`) with the hash of that `noted.toml`; on a store
  without todos it writes only `noted.toml`: the four columns, their four label definitions
  and `schema = 2`, the bytes of the schema 2 example of §4.5 (§4.7). A crash between the two
  leaves a valid schema 1 store, which `noted board init` completes.

**M11 commands (D47; WP-153).** One line of `cli.rs` and a function of `cmd/todo.rs`; it prints
nothing new on the schema notice above. (The M11 command `noted repo REF ADDRESS` was never built;
M12 replaces it, below.)

```
noted todo stage add REF NAME [--after STAGE] | rename REF STAGE NAME | mv REF STAGE TO | rm REF STAGE
```

* `todo stage …` closes the gap G7 of §9 "M11" (Parity): a todo's own stages can be added,
  renamed, moved and removed from the command line, as `noted workflow stage` does for a
  workflow. Each command reads the item's hash first (as `link` does) and makes one
  `ops::edit_stages` call (`Add`, `Rename`, `Move`, `Remove`), so each step is valid by itself
  and a stale hash exits 1 with the op's message and writes nothing; `STAGE` is a stage id, a
  1-based number or a unique name prefix, as for `todo set`; `TO` is a 1-based place; `add`
  prints `added STAGEID: NAME` and `rm` of the only stage exits 1 with the op's sentence ("a todo
  needs at least one stage", `OpError::LastStage`). `ops::replace_stages` has no command: it is the browser's one-write save of a
  draft, and the CLI's steps are single. `todo needs` and `todo note` are the v1.2 commands
  that set needs and a note.

**Repository commands (M12, D48, D50 to D53; WP-176).** One command with six subcommands, in
`cli.rs` and `cmd/repo.rs`, the form of `noted label` and `noted workflow`; the only commands of
the binary that start `git`, through `noted-git` (§5.8). `ITEM` is an item reference; `RID` is the
resource's six-character id and may be left out when the item has exactly one repository (with
two the error names both: `item 01J… has 2 repositories; name one: r4m7qa (noted source), k2x9pd (docs)`).

```
noted repo add ITEM ADDRESS[#BRANCH] [--title TEXT] [--note TEXT]
noted repo edit ITEM [RID] [--address A] [--branch B | --no-branch] [--title TEXT] [--note TEXT]
noted repo clone ITEM [RID] [--depth N] [--max-size SIZE] [--batch | --interactive]
noted repo update ITEM [RID] [--to COMMIT] [--batch | --interactive]
noted repo status ITEM [RID]
noted repo path ITEM [RID]
```

* `add` and `edit` read the item's hash first (as `link` does), call `ops::add_repository` or
  `ops::edit_repository` and **run no git**. The help of `ADDRESS` says "do not put a password or a
  token in the address". A bad address or branch is refused with the sentence of its check
  (`noted: error: …`, exit 1) and nothing is written; `add` prints `added repository RID to item ID`;
  `edit` of an address or branch prints `the pin was dropped; noted repo update pins again`; for an
  `http://` address `add` and `edit` also print `noted: note: ` and `HTTP_NOTICE` on standard error. `add` is
  the command that raises a store to schema 3 and so the one that prints the schema notice above.
* `clone` and `update` are `noted_git::clone_repository` and `update_repository` (§5.8): the
  CLI reads the item once at the start, builds the `Target` with its hash, passes `RealGit`, and
  prints the cleaned progress (one rewritten line on a terminal, one line per ten percent and at most
  one a second otherwise; in interactive mode git writes its own). `--batch` and `--interactive` follow
  `choose_mode` (interactive when stdin and stderr are terminals, never with `--batch`).
  `--max-size` takes `500M` or `8G` (up to 64 GiB). `update --to COMMIT` pins a commit of the
  user's choice, 40 or 64 hex digits, never a name.
  **An interrupt** (SIGINT, SIGTERM or SIGHUP) during `clone` or `update` stops `git`, waits until
  it has gone, removes the unfinished `.new-ITEMID-RID` and ends with `noted: error: stopped` and
  exit code 1; the pin is not written. A second signal while git is stopping changes nothing. In
  interactive mode only the child is signalled, as §5.8 says (R176-1).
* `status` runs `noted_git::inspect`: local calls only, **never the network**, no git at all when
  there is no clone. `path` prints the clone's directory and nothing else, runs no git, and exits 1
  with `no clone on this device (noted repo clone …)` when there is none.
* **Exit codes:** 0 the command did what it was asked (including `already at the pin`); 1 it failed
  or refused (`noted: error: …`); 2 a usage error. A script that wants to know whether a clone is at
  its pin reads `status`.
* There is no `noted repo remove`: `unlink ITEM RID` removes a resource of any kind and, for a
  repository, prints `removed repository TITLE; a clone on a device stays there`; **the clone is
  never deleted by `noted`** (Q47). `archive` skips a repository as it skips a file; `link` stays for
  `http(s)` addresses (a repository address given to it is refused with `use noted repo add`).
  `show` lists a repository as `ID repo TITLE ADDRESS [branch REF] [pin SHORT]` followed by the line
  `  clone COMMAND` (`Repository::clone_command()`; when that is `None` the line is `  this address
  fails its check: SENTENCE` and there is no command), and with `--json` as an object with `git`,
  `git_ref` and `git_pin` as stored and no `url`; `ls --json` is unchanged.
* `doctor` runs no git (R1). It adds a **problem** (the second class, §4.2 rule 3) for a stored
  address, branch or pin that fails its check (`items/….md: resources[0].git: the address has a user
  name or password`), one for a `git_ref` or `git_pin` on a resource that has no `git` (R170-9:
  `resources[0].git_ref: a repository key on a resource that has no git; it is kept and not used`), the finding `PATH needs schema 3 and noted.toml says 2` for a store that
  holds a repository under a lower schema, and a **note** for each directory of `.noted/repos/` that
  no resource names (`may be removed with rm -r`) and for each `.new-*` an interrupted clone left.
  When `.noted/repos` itself is a link, `doctor` prints one note (`PATH is a link; its entries are
  not listed, and noted does not look behind it`) and no `rm -r` advice (R176-4).

---------------------------------------------------------------------------------------------------

## 7. Sync

### 7.1 HTTP API (`/api/v1`, protocol 1)

All routes need `Authorization: Bearer <token>` unless the server runs without auth on loopback.
Errors are `{"error":{"code":"…","message":"…"}}`.

| Method and path | Request | Response |
|---|---|---|
| `GET /api/v1/info` | | `{protocol, store_id, name, schema, seq, version, max_schema}` (`max_schema` v1.2, §4.7) |
| `GET /api/v1/changes?since=N&limit=M` | | `{seq, more, changes:[{seq, path, hash\|null, at, actor}]}` |
| `GET /api/v1/docs/{*path}` | | bytes, `ETag: "<hash>"`; 404 when absent or deleted |
| `PUT /api/v1/docs/{*path}` | bytes; `If-Match: "<hash>"` or `If-None-Match: *` | 200 `{seq, hash}`; 412 `{current: hash\|null}`; 422 invalid; 428 no precondition; 413 too large |
| `DELETE /api/v1/docs/{*path}` | `If-Match: "<hash>"` | 200 `{seq}`; 412 |
| `HEAD` / `GET /api/v1/blobs/{sha256}` | | 200 or 404; `GET` supports `Range` |
| `PUT /api/v1/blobs/{sha256}` | bytes | 201 or 200 if present; 422 when the hash does not match |
| `GET /api/v1/events` | | SSE: `hello {seq}`, `changed {seq}`, keep-alive comment every 15 s |

**Changed:** SEC-7: a server reserves one of two blob upload slots before creating a temporary
writer (503 `upload_busy` if full). The body has a five-minute absolute deadline (408
`upload_timeout`); between chunks no blocking worker waits for the network. Only a complete,
hash-verified body is installed. On error or cancellation the temporary writer is discarded;
in-flight disk work retains its slot through cleanup. Closing and unlinking an unfinished file
run off the HTTP reactor. Cancellation hands the file and its slot to a per-server cleanup
thread whose lifetime includes draining abandoned uploads at HTTP runtime shutdown.

`info` and `changes` use `Store::feed_info` and `feed_changes`: short shared observations
that refuse pending store operations and leave private files untouched. They sync unread
journal bytes before publishing complete lines to the feed and subscribers, ignoring an
unterminated tail until a writer can repair it. An independent watcher may still reconcile.
The other handlers map to `read`, `write`, `delete` and the
blob functions. `If-None-Match: *` is `Expect::Absent`. A doc that was deleted counts as absent.
A missing or unknown token is a 401. A path that `DocPath::parse` rejects is a 404, answered
before the file system is touched.

**Changed (v1.2, §4.7):** the schema. The routes and bodies above stay; three answers are new.

* Every request may carry `Noted-Schema: N`, the highest schema the client reads; without it
  the client counts as 1, and so does a value that is not one decimal `u32` (malformed, empty,
  or the header given more than once): the check fails closed. A request passes when its value
  is at least the schema that the server's `noted.toml` states (not an exact comparison with
  2, so a later client with 3 passes). `api::require_schema` runs inside the bearer guard
  (`auth::authorize_api`): a request without a valid token is a 401 first, whatever its
  header. When the server's `noted.toml` states 2, every route under `/api/v1`, every method
  and `GET /api/v1/events` included (the dashboard's same-origin `/events` is not under it),
  answers a request with a lower or missing value, before the handler touches the store, with
  `400 {"error":{"code":"schema_required","message":"this store has schema 2; update noted to sync it"}}`.
  It is a 400 so that a v1.1 client reports it as a plain error and retires a refused write's
  checkpoint (v1.1 does that for 400, 401, 403, 404, 412, 413, 422 and 428).
* A PUT of a doc that needs schema 2 while the server's `noted.toml` states 1 is `422
  needs_schema`; a PUT of a `noted.toml` that lowers the schema is `422 schema_down`
  (`StoreError::NeedsSchema`, `SchemaDown`). Neither changes anything.
* `info` sends `schema` (what the server's `noted.toml` states) and `max_schema` (what its
  binary reads, 2).

### 7.2 Client algorithm

`sync(store, remote)`; base = the entry in `state.json` plus the copy under `sync/base/`.

1. `info`. Stop if `store_id` differs from the local `noted.toml` (wrong server), or if
   `protocol` or `schema` is newer than this binary supports.
   **Changed (v1.2):** `protocol` must be 1; the remote `schema` must lie in
   `MIN_SCHEMA ..= SCHEMA`; and the local store's schema must not exceed the remote's
   `max_schema` (1 when the server does not send it), else `Unsupported { what: "server
   schema" }`, whose message says to update the server. `check_info` was an exact equality and
   becomes these three checks; `clone_store` makes the first two. The local schema is read
   again before the push of step 3, and the third check repeated, when a pull or an op raised
   it. After `info` and before the pull, while the local `noted.toml` states 1, the engine
   calls `Store::inconsistent_docs` (§4.7 "Consistent"): every doc, also one equal to its
   base, so a hand edit that lowered only `noted.toml` under an unchanged item with a note of
   several lines is found. The first such doc stops the sync with `Inconsistent { path,
   server: false }` before any transfer; no checkpoint is written, and the base and cursor do
   not change. The per-doc `validate` of step 3 repeats the check, for a hand edit made
   during the sync. A store whose `noted.toml` states 2 skips the scan.
   If the URL changed for the same store, or `info.seq < last_seq`, the saved cursor no longer
   identifies the remote timeline. Keep the bases but scan from zero; for each base path missing
   from the complete feed, confirm that the document is absent and apply the same rows below.
   Remember a rescan in progress until its new cursor is saved, even if the rebuilt head passes
   the old cursor before restart. A same-URL replacement whose head is already equal or greater
   cannot generally be distinguished from continued history with this protocol.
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

   **Changed:** SYNC-2: an item deletion includes its event log. When an edited item survives
   a server delete, keep its local log for the conditional push, even if unchanged from base.
   Decide event tombstones after item changes, including missing paths in a rescan; do not
   commit a cursor past a deferred tombstone. When a remote item edit reverses a local item
   deletion, restore a still-missing log from its exact base bytes before restoring the item.
   Newer log revisions still use the table above. A stale item DELETE defers its companion
   log DELETE. An uncontested item deletion still removes both live documents. **Changed:**
   SYNC-2: protocol 1 cannot condition a log DELETE on item absence. Before sending it,
   save and report the exact confirmed log under `.noted/conflicts/deleted-events/STORE-ID/PATH/HASH`.
   Retain all versions; `latest.json` identifies a candidate for a companion deletion, retired
   on agreement on a present log or an explicit standalone local log deletion. If an incoming
   item restores a missing item and log after the base was removed, recover that copy.
   A log tombstone arriving while the item is live can be a delayed companion DELETE even
   if the item already agreed with the server: save and report that clone's copies before
   clearing its base (the deleting client may be older), and conditionally republish a live log.
   This conservative rule also covers a standalone remote log deletion for a live item.

   When a GET disagrees with the advertised hash (including absence), discard the observation
   and re-read the feed from before the unresolved change. A newer journaled revision may
   supersede it. Do not adopt the mismatched bytes or commit a cursor past the unresolved path;
   stop with a path-specific error on repeated disagreement.

   Local writes in this step use `Expect::Hash(L)`; when that fails (another process edited the
   file meanwhile) the path is evaluated again. The order for one path is: park (if needed),
   write the local file, write the base copy, then `state.json`. Before replacing the local file,
   save enough information to recognize the planned merge result and finish adopting its remote
   base after an interruption. Re-merging an already merged body against the old base can give
   different bytes or a spurious conflict. Recovery must also preserve edits made after the
   interruption. **Changed:** SYNC-1: before publishing a pull checkpoint, stage the exact
   result (or clear the slot for a delete). Under the ordinary store checks and writer lock,
   rename the staged file into place, or rename the deleted doc into the slot. Only this
   delete-slot appearance establishes the deletion. **Changed:** SYNC-1: for a write, clear
   any old receipt before publishing its plan. Under the store lock, publish the receipt
   after the checked rename (or checked identical write) and before the journal append.
   **Changed:** SYNC-1: a matching receipt for this plan proves the write even if an obsolete
   file occupies the slot. If the receipt is missing or mismatched, or a slot contradicts it,
   preserve and report the current version, confirmed base, checkpoint remote version (absence
   distinct from empty), any verified staged result and any published park. With a receipt,
   adopt the remote base and keep later live edits. Without one, a result already live needs
   no second write; otherwise re-plan from the confirmed base. To finish an unchanged parked
   draft, reuse only staged bytes with the planned hash, or recompute and verify that result
   from the park and base. The slot and document must be on
   the same filesystem. For legacy pull plans that lack this witness, save the base, current
   local and checkpoint remote bytes (or absence) as recovery copies before applying the old
   recovery rules. Preview inspects the same evidence without consuming it.
   **Changed:** SYNC-1: a pulled deletion confirms its rename before moving the original
   inode from staging to `.noted/conflicts/deleted-files/STORE-ID/PATH/ID`. Compare its
   bytes with the pre-delete hash and report the recovery file for a changed version,
   or its directory for an unchanged or legacy inode. Keep the inode even on a match: an
   already-open editor can still save through it. A separately recreated live file is
   never overwritten by either edit. Recovery files may be removed by the user.
   Record the page's `seq` only after every change on that page succeeds.
   A published park retains its id on recovery. If the process stopped between parking and
   writing and the draft has since changed, keep the parked copy and evaluate the new draft.
   An unacknowledged PUT or DELETE records the canonical endpoint and completed pull cursor.
   On the same timeline, a later change for that path matching the sent hash (or a tombstone
   for DELETE) establishes the new base, even if the local file was edited again. A live GET
   alone cannot establish this: it may see a replacement before the server journals it.
   An empty feed does not cancel a request. Before freeing the in-flight slot, retain its path,
   original precondition, target and feed position in `sync/unacknowledged.json`. Ordinary pull
   checks each journal entry against these attempts **before** applying the table, even on a
   later invocation. A match advances only the base: a local reversion to the original bytes
   or a recreation after DELETE is still a local edit. Push only the current working version,
   conditionally. Status and the report include an unresolved path in `pending` while its
   precondition holds; it does not block other paths or consume extra rounds by itself.

   Hashes do not identify the author of a revision. The feed may coalesce away the target, an
   independent writer may produce identical bytes, and an older request can become applicable
   again if its precondition recurs. Keep at most `MAX_SYNC_ROUNDS` distinct outstanding targets
   per path (deduplicate retries and retain the newest attempts); a matching target does not
   acknowledge other targets. Never infer a match across a known timeline change, from an
   evicted attempt, or from a legacy checkpoint without a position. Where attribution fails,
   use the last confirmed base and the ordinary merge rules.

   Before adopting an apparent acknowledgment, preserve **both** the verified remote version
   and the current local version under `.noted/conflicts/unacknowledged/PATH/SHA256`. This
   keeps an independent writer's identical bytes recoverable even after a later push replaces
   them. A target matching under a different precondition is also preserved, but the normal
   merge and conflict-parking rules still apply. The directory also holds the original
   precondition and working bytes displaced or acknowledged while at risk. A DELETE or a
   missing local file is represented by `absent`,
   an empty marker distinct from the hash of a zero-byte document. Copies are bounded by the
   document limit and identical versions share one file.
   These are recovery copies, not parked merge conflicts. To restore one, copy it back to its
   document path (or delete that document for `absent`) and sync the resulting local edit.
   Dry-run projects resolution without creating, consuming or changing recovery files.
3. **Push.** For each doc whose local hash differs from its base: `put_doc` with
   `Expect::Hash(B)` (`Absent` when there is no base) or `delete_doc`. On success base := the
   pushed hash. A definitive pre-write refusal (bad request, authentication, forbidden host,
   missing route, precondition, size or validation) retires only the request that was refused.
   Report its error; for a valid 412 remember the stale path for the next round. Earlier
   unanswered requests remain outstanding. A transport failure, malformed success or 5xx
   does not establish refusal. Order: blob bytes that the server lacks, then
   `BlobMeta`, `Config`, `Workflow`, `Item`, `Events` (v1.2: `Config` first, below). Check blobs referenced by changed items
   (a resource's `archive` and, v1.3, its `file`) even when their descriptions are already agreed. A confirmed invalid or oversized stored
   blob (`422 invalid` or `413 too_large`) can be repaired with the ordinary verified PUT from
   a verified local copy. Confirm the diagnostic without downloading the damaged blob.

   **Changed (v1.2, §4.7): `noted.toml` first, both ways.**
   * *Push.* When `noted.toml` is among the docs to push, it is sent first, before blob bytes
     and blob descriptions too. When it is not acknowledged (412, another refusal, a
     transport error, no answer) or not sent (the local file changed between the plan and the
     send, where v1.1's `push_path` returns without sending), the round pushes nothing after
     it: no blob, workflow, item or log. The stop is made by the round's loop, not inside the
     push of one path. With 412 it goes to step 4, so the next round pulls and merges
     `noted.toml` before any doc that depends on it is sent; a request without an answer is
     an unacknowledged write (above), not a 412, and the sync stops with the error; so does
     any other refusal. So the server never receives a doc that needs schema 2 before the
     `noted.toml` that allows it. A crash after the server acknowledged `noted.toml` and
     before the client adopted it is recovered as any acknowledged push (the feed confirms
     it); the dependent docs follow in the next sync. A server left at schema 2 with no doc
     that needs it is consistent and stays so: the schema never goes down.
   * *Pull.* When `info.schema` is above the local schema, step 2 begins by taking
     `noted.toml` (GET, the rows of the table above, install) before it reads the feed, so a
     raise and the docs that need it may lie on different pages or arrive after a restart.
   * *Preflight.* Before it writes the pull stage, a checkpoint or a park for a change, the
     client checks the planned result against the install rules with the `noted.toml` it
     would be installed under: the local one, or in a dry run the one projected so far (a dry
     run projects `noted.toml` as it projects any doc). A result that needs schema 2 under a
     `noted.toml` that states 1 is refused as `NeedsSchema`, a `noted.toml` below the local
     schema as `SchemaDown`, before anything is written for that change: no stage, no
     checkpoint, no park, and neither that path's base nor the cursor moves. The store still
     enforces both rules under its writer lock.
   * *A refused install.* `install_pull` checks `expect` before the install rules, so a
     refusal for them means the local file was the draft the plan read at that check; the
     store's writer lock ends with the call and the sync lock does not exclude ops, so
     another writer may replace the file before the client acts on the refusal. When the
     store refuses after the checkpoint was written (the local `noted.toml` changed between
     the preflight and the install), the client detaches the attempt without adopting it: it
     removes the stage, the receipt and the checkpoint of this attempt before it takes
     `noted.toml` for the retry, and moves neither the base nor the cursor. A park that the
     attempt published is kept under its id (it may be the only copy of the draft) and is
     listed like any park (`SyncStatus.parked`, `noted sync conflicts`, and
     `SyncReport.parked` when the sync completes); the `Stale` cleanup, which removes the
     park, is not used for a schema refusal. A retry that parks the same local bytes again
     makes a second park; both are listed.
   * *Retry.* On `NeedsSchema` (from the preflight or from the store), for example an item
     that needs schema 2 on an earlier page of the feed than the `noted.toml` that raised the
     server (`info` saw 1), the client takes `noted.toml` at once, the same way and with its
     own checkpoint, and plans that change again, once. A refused `noted.toml` is not retried
     as its own prerequisite; its refusal goes straight to the attribution. A second refusal
     is attributed by evidence: the server's `noted.toml` as the retry saw it (fetched, or the
     base copy when `R == B`) against the fetched bytes of the path. When that marker does
     not allow them (the doc's `required_schema` above the schema the marker states, or the
     marker's own `required_schema` above it), the server's store is inconsistent: the sync
     stops with `Inconsistent { path, server: true }` (§4.7). When it allows them, the
     refusal came from the local side (its `noted.toml` was lowered by hand or changed during
     the sync, and the table above kept it): the client runs `Store::inconsistent_docs` again
     and stops with `Inconsistent { path, server: false }` for the first doc it lists, or with
     `Store(NeedsSchema { path })` for the refused path when it lists none. Either way the
     refused path is not adopted, its base stays and the cursor stays before the change, so a
     sync after the repair (on the server or here) takes it. A dry run makes the same retry
     and the same attribution against its projected `noted.toml` and stops with the same
     error.
     `SchemaDown` on any install (a lower remote `noted.toml`, also a merge result that the
     raw-byte shortcuts of §7.3 gave) stops the sync with the error; nothing is installed.
   * *Recovery.* A checkpoint of an install that a crash left is recovered as in v1.1: with a
     confirmed receipt the install happened and is adopted (a receipt is evidence of the
     install, never of a refusal); a recovered `noted.toml` is adopted before any change of
     the feed is planned. Without a receipt, when the recovery's install (`resume_park`) is
     refused by the install rules, or the interrupted run had been refused already, the
     recovery makes the decision of a live refusal: the step counts as not applied, stage,
     receipt and checkpoint are cleared, the park is kept and listed (the draft may have been
     replaced since, so the park can be its only copy), nothing is adopted, and the change is
     planned again from the saved cursor by this sync's pull, preflight and `noted.toml` first
     included.
4. If any push returned 412 and fewer than 5 rounds ran, go to step 2. Otherwise finish and
   report. At completion `pending` includes the current local/base differences (projected in
   a dry run), still-applicable unacknowledged writes and any unresolved last-round stale pushes.
5. Blobs: with `blobs = "eager"`, fetch every blob whose description doc exists locally and
   whose bytes do not.

If a reconciled doc cannot be transferred because it fails strict validation or exceeds a
size limit, report the path and cause. Keep the failing path's previous base and the original
bytes available for repair and retry. An unsuccessful pull does not advance the page cursor;
an unsuccessful push does not adopt the rejected version.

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
differently takes the **remote** value and adds a `Conflict`. If a structural merge cannot
represent the result without loss, including exceeding `MAX_DOC_BYTES`, return the original
remote bytes and one `*` conflict so the sync engine parks the original local bytes.
TOML NaNs compare alike, including in item extensions: the canonical writer emits `nan`.

* **Item.** Parse the three versions. For scalar keys (`title`, `parent`, `position`, `kind`,
  `todo.workflow`, `todo.due`, each key of `extra`): take the side that differs from the base.
  `tags`: a set; apply both sides' additions and removals. `updated`: the later one.
  `todo.stages` and `resources`: match entries by `id`; an entry changed on one side takes that
  side; an entry changed on both merges key by key; an entry removed on one side and unchanged on
  the other is removed; removed on one side and changed on the other is kept. Resource order
  is remote first, then local-only entries in local order. **v1.3:** a resource's `url` and
  `file` are scalars like `title`, and `same_resource` compares `file` as it compares `url`. A
  whole-file edit (`ops::save_edited_item`, `noted edit`, the TUI's `$EDITOR`, a hand edit that
  sync carries) can change a resource's kind or its hash, so the two sides need not agree on the
  kind: a merge whose result has both `url` and `file` or neither is unmergeable (a conflict, the
  item fails `validate` and both copies are kept), never a silent choice. **Changed:** SYNC-3: compare the
  relative order of each pair of shared checklist ids with the base and take a change by
  either side. Jointly added ids must agree on their relative position. Place additions
  and explicitly repositioned survivors in their gaps between the shared ids; independent
  additions to the same gap use remote then local order. A stage retained against deletion
  has a placement edit only if it crossed an id present in all three checklists. Otherwise
  its inherited gap is optional: it may follow all positioned entries, even if other stages
  were added or removed on the side that retained it.
  Cyclic pair choices or incompatible gaps use remote order followed by local-only survivors,
  and report `todo.stages.order`, parking the complete local file. `todo.state`: `cancelled` follows
  the scalar rule, then `normalize()` derives the rest. Body: equal to the base on one side →
  the other side; else `diffy::merge(base, local, remote)`; if that reports a conflict the body
  is the remote body and a `Conflict` is added. If any version does not parse as an item, the
  result is the remote bytes with a `Conflict`. Different item ids or ambiguous short ids are
  unmergeable. `created` follows the scalar rule. Merge the presence of cancellation (absent
  in an empty base), not the derived `open`/`done` values. Removing `[todo]` versus editing
  it conflicts on `todo`: the remote kind and table stay together. If the normalized result's
  bytes do not parse and pass `Item::validate`, use the `*` fallback.
* **Events (`.jsonl`).** The union of the three logs by event `id`, sorted by (`at` as an
  instant, `id`). Eligible lines are events accepted by the §4.6 reader, or JSON objects of
  unknown type with a valid id, timestamp and string actor and type. As in the reader, the
  last occurrence of a repeated JSON key is used. No per-event conflicts. For duplicate ids
  take the last eligible line in base, local, remote traversal order. Keep the winning line's
  contents, including unknown keys. Append distinct nonempty ineligible lines in byte order;
  keep a leading blank line if needed so an opaque BOM is not read as a document BOM. Union
  uses LF line separators.
* **Config and Workflow (TOML).** Top-level keys follow the scalar rule (`[[stages]]` of a
  workflow counts as one value). Unreadable TOML or a merged result rejected by the matching
  `StoreConfig::parse` or `Workflow::parse` uses the `*` fallback.
* **BlobMeta.** Immutable; if the two differ, the remote bytes, no conflict.

**Changed (v1.2): the new fields (D27–D31).** `merge3` keeps its signature and stays the only
public item; the rules below live in the private modules `merge/needs.rs` (items) and
`merge/config.rs` (`noted.toml` and workflows), like `stage_order`. Everything above holds;
these rules add to it.

* **Labels** are the `tags` set and merge as before: both sides' additions and removals apply.
* **`todo.rank`** follows the scalar rule.
* **`needs` of a stage** is a set: within a stage entry that both sides changed, the additions
  and removals of both apply (as `tags`). An entry changed on one side only takes that side,
  `needs` included.
* **`note` of a stage or a resource** treats an absent note as empty. Equal to the base on
  one side → the other side. Unambiguously separate line edits combine, even on adjacent
  lines; incompatible replacements of the same lines conflict. Where line alignment or
  insertion placement is ambiguous, use `diffy::merge`. A conflict keeps the entire remote
  note and adds a `Conflict` with key `todo.stages[ID].note` or `resources[ID].note`.
* **`updated` of a stage.** A stage edit records its time even when two devices changed
  different lines or fields. If both sides set the timestamp to a new instant, keep the later
  of the two without a conflict. Otherwise the optional scalar rule applies, including for a
  one-sided correction or removal, or a removal against an edit.
* **A cycle in the merged todo is kept**, whether a side had it or only the merge made it: no
  conflict, nothing parked. It is a diagnostic (§4.2): its stages wait, the graph sets one edge
  aside and lists it, `noted doctor` reports it, and removing a need, which every op allows,
  breaks it. Example: the remote A has a dangling need on B (B is not in the remote todo),
  the local side added B needing A; neither input has an effective cycle, the merge has A↔B,
  and that is the result.
* **The final check** (`Item::validate` must be empty, or the `*` fallback) is unchanged. It
  no longer reports the `needs` diagnostics (§4.2), so a dangling id, a self need, more than
  `MAX_STAGE_NEEDS` and a cycle stay in the result for `noted doctor` and the user. A repeated
  entry stays only in the result of a raw-byte shortcut, which is a side's bytes; a structural
  result is written by `normalize` and `to_bytes`, so each `needs` in it is sorted and without
  repeats, a stage entry taken whole from one side included (§4.3).
* **`noted.toml`.** `schema` takes the higher of the two values, never a conflict. The raw-byte
  shortcuts above come first and stay, so a side that equals the base can give a lower
  `noted.toml`; the install refuses it (§4.7), not the merge. Each `[labels.NAME]` is an
  entry matched by NAME, like a stage: added on one side → kept; added on both → its keys by
  the scalar rule against an empty base; changed on one side → that side; changed on both →
  key by key (`color`, `description`); removed on one side and unchanged on the other →
  removed; removed on one side and changed on the other → kept. `[todo]` and `[archive]` stay
  one value each.
* **`[board] columns`** is a list that merges by name:
  1. The *shared order* of a version is its list restricted to the names that all three
     versions hold. The *lead* is the local list when only the local side changed the shared
     order, else the remote list. When both sides changed it, and differently, the lead is the
     remote list and a `Conflict` with key `board.columns` is added.
  2. The result is the lead list without every name that the other side removed (in the base,
     not in that side), followed by the names that the other side added (not in the base, not
     yet in the result) in that side's order.

  So `[todo]` with `lab` appended here and `ops` there gives `[todo, ops, lab]`, no conflict;
  a removal on either side applies; a reorder on one side is taken. The result has no
  repeats; it may hold more than `MAX_BOARD_COLUMNS` columns, which ops check only when they
  write (§4.5).
* **Workflow.** When every stage of the base, local and remote workflow has an `id`, `stages`
  merges by `id` like the stages of an item: `name` by the scalar rule, `description` like a
  note, `needs` as a set, the order by the SYNC-3 rule. Otherwise `stages` stays one value. A
  result that `Workflow::parse` rejects (an unknown need, a cycle, a repeated id) takes the `*`
  fallback, so a merged workflow is always valid.

The cases that the tests spell out (§11), each with its exact result bytes, its conflict keys
and, where there is a conflict, the exact parked local bytes:

| Case | Result |
|---|---|
| Two devices each define a label (`work` here, `home` there) | both definitions, no conflict; if both define `work` with different colours, the remote colour and a conflict `labels.work.color` |
| Both move the same card | to the same column: one column label; to different columns: the todo carries both labels (the set merge), is drawn in the first of them in column order (D28) with both pills, and `noted doctor` lists it; `rank` follows the scalar rule, so different ranks give the remote rank and a conflict `todo.rank` that parks the local file, whose restore is the local move. The next move removes every column label but the target's |
| Stage B gains a need on A here; A is deleted there | A is removed (deleted on one side, unchanged on the other); B keeps the need on A as a dangling id, ignored (§4.3), listed by doctor and dropped when B's needs are next set; no conflict. When A was also changed here, A is kept (removed there, changed here) and the need holds |
| Each side adds one edge of a cycle (A needs B here, B needs A there) | both needs (set merge); the cycle is kept, no conflict, nothing parked; A and B wait, the graph lists "Cycle: B needs A", doctor reports it |
| Stage text changed on both sides at different instants | Independent edits to different lines combine, including adjacent lines; incompatible edits to the same lines keep the remote text and add a conflict `todo.stages[ID].note`. Both cases keep the later stage timestamp |
| Each side adds a column (`lab` here, `ops` there) | `[todo, ops, lab]`, no conflict; both sides reorder the shared columns differently: the remote order with both sides' additions and removals, a conflict `board.columns`, the local `noted.toml` parked |
| A renames `lab` to `work` offline; B adds `lab` to another item | A's rename covers its own carriers; B's item keeps `lab`, now a valid label without a definition (drawn neutral, listed on `/labels`); no conflict. A delete against a concurrent change of the definition keeps the changed definition (removed on one side, changed on the other) |
| `noted.toml`: the base and the local side at schema 2, the remote at 1 | the raw shortcut gives the remote bytes; the pull's install refuses them with `SchemaDown` and stops (§7.2); nothing is installed. Both shortcut directions are tested |

A ticked stage and a moved card touch different keys (`status` against `tags` and `rank`), so
they always merge without a conflict (D28).

### 7.4 Parked conflicts

`.noted/conflicts/<ULID>/` holds `meta.json` (`path`, `at`, the three hashes, the list of
`Conflict`s), `local` (the bytes that lost) and `remote` (the bytes that won at that time).
`restore` writes `local` over the current doc as a new local edit; the next sync pushes it, so
the user decides when the server should change. `drop` removes the directory. The TUI status
bar, `noted status` and the Sync page show the number of parked conflicts.

---------------------------------------------------------------------------------------------------

## 8. Resources and archives

**Changed:** SEC-6: dashboard downloads use the lesser of the synced byte budget and the
host's `server.toml` `[archive].max_bytes` (default 50 MiB). At most two dashboard archiving
jobs run per process; both archive forms return 503 before mutation when busy. Plain link
adds need no slot. At most four system archive lookups may be outstanding per process. A
timed-out lookup holds its slot until the resolver returns; excess lookups fail immediately.

`archive_url`:

**Changed:** SEC-8. Reject userinfo before resolving an archive entry, redirect or asset.
Requests retain their query; generated provenance and URL diagnostics use only the HTTP(S)
origin and path. Malformed input is described without quoting it. Archive CLI progress
identifies the resource by id. This boundary concerns values generated by noted: it does
not rewrite the stored link, navigation targets, embedded data, helper output or opaque
downloaded bytes to remove information independently supplied by their origin.

1. Accept only `http` and `https`. Resolve the host. Unless `allow_private`, refuse loopback,
   private, link-local and unique-local addresses, for the first request and for every redirect
   (the server may be asked to fetch on a user's behalf; it must not become a way to read its
   own network).
2. Fetch with the time and size bounds of D22 and at most 5 redirects. Count decoded body
   bytes across requests, including partial reads. A pre-body connection failure costs zero;
   where a failed fetch cannot account for consumed bytes, charge its request allowance.
3. An enabled external command replaces the built-in HTTP download after the initial URL and
   address check. Run its argument vector directly, replacing the whole arguments `{url}` and
   `{out}` with the URL and a temporary HTML output path. Use the helper's single-file HTML as
   written. Bound elapsed time and output size as for the built-in archiver. On Linux and
   macOS the helper gets its own process group. Stop remaining members before reaping its
   leader, including on timeout, excess output or failure. A program that deliberately
   detaches from the group is outside this supervision.
4. Otherwise, for `text/html`: parse; remove `<script>`, event-handler attributes and
   `<meta http-equiv=refresh>`; replace stylesheet links by `<style>` and CSS `url()`s, images
   and icons by `data:` URIs (each subject to the address rules, skipped with a warning when it
   fails or exceeds 5 MiB). Recursively inline quoted and `url()` CSS imports as UTF-8
   stylesheet data URLs, keeping the original import order and qualifiers. Resolve each
   sheet's references against its final URL. Limit nesting to `MAX_REDIRECTS` external
   stylesheets along any branch; replace failed, cyclic or deeper imports with empty sheets and a
   warning. Add a comment with the source URL and time. Other media types are
   stored as fetched.
5. `put_blob` and write the description doc; this is where `archive_url` returns. A failed
   description write can leave unreferenced blob bytes; never delete these shared bytes on error. The caller
   then runs `ops::set_archive`, which sets `archive` and `archived_at` on the resource and
   appends an `archived` event.

`noted.toml` syncs between devices, so it can suggest a program but cannot authorize running it
on another host. To enable `archive.command`, the operator sets `NOTED_ARCHIVE_COMMAND` on the
executing host to the same JSON argument array, for example
`["monolith","-I","-j","{url}","-o","{out}"]`. `ArchiveOptions::from_config` selects the template
only if the two nonempty arrays match element for element; otherwise it selects the built-in
archiver. This compares the program and every argument before substitution. Trusted library callers
may supply `ArchiveOptions.command` directly. Never construct a shell command from a resource URL.

An external program controls its own network requests. The dashboard uses the built-in fetcher
when its server config has `archive.allow_private = false`, so the address checks apply to every
request made on a dashboard user's behalf. With private fetching enabled, a dashboard still
requires the host-approved command above to run an external program.

**Changed:** SEC-4. Every dashboard archive response with blob content (including ranges,
synced copies and helper output) carries a sandbox and a default-deny resource CSP. Only inline
styles and embedded data images, stylesheets, fonts and media are allowed. Failed builtin
asset loads become placeholders or are removed. Ordinary hyperlinks remain explicit links.
Archived files are served from `/blobs/{sha256}` with `X-Content-Type-Options: nosniff` and the stored media type;
anything that is not HTML, an image, PDF or plain text is sent as a download.

---------------------------------------------------------------------------------------------------

### Files (v1.3, D44, D45)

A file resource (§4.2) is a blob that a person put there, not one that the archiver fetched,
and §8's rules for the archiver (hosts, redirects, `archive.max_bytes`) do not apply to it: no
address is resolved and nothing is fetched. What applies:

* **Bound and cost.** A file is at most `limits::MAX_BLOB_BYTES` (64 MiB; Q22), the same bound
  sync uses, so no file that the dashboard accepts is one that sync refuses. At most
  `MAX_BLOB_UPLOADS` uploads run at once and one takes at most `BLOB_UPLOAD_TIMEOUT`; the
  bytes are written to a temporary file of the store while they arrive, hashed on the way, and
  renamed into `blobs/` only when complete (`BlobWriter`). Nothing is kept in memory but a chunk.
* **Not examined.** The bytes are not scanned, converted or unpacked; the server makes no
  thumbnail and no text index of them. The type is chosen from the name and the first bytes
  (§4.6), never from what the client claims.
* **Serving** is `GET /blobs/{sha256}` as §8's SEC-4 says, with two changes, for every blob and
  so for an archived copy too (§5.6 gives the exact rule). The name of the
  file is sent, when the description has one: `Content-Disposition: inline; filename*=UTF-8''NAME` for a type that is shown,
  `attachment; filename*=UTF-8''NAME` for the rest, encoded as §4.6 says (`filename*` only). **Which
  types are shown in the browser** (Q24): `application/pdf`, `image/png`, `image/jpeg`,
  `image/gif`, `image/webp`, `text/plain` and `text/html`, always under
  `Content-Security-Policy: sandbox` and `nosniff`. Everything else is a download:
  `image/svg+xml` (an image format that can carry script), every Office and OpenDocument
  type, archives and `application/octet-stream`, and so is a file that is called `.pdf` or
  `.png` but whose first bytes disagree (its stored type is `application/octet-stream`).
  Whether Chromium's PDF viewer draws a PDF under `sandbox` is not known from reading; the
  package that builds the route looks, and if it does not, sends a PDF as a download and says
  so in its report.
* **Who can read it.** A person with a session of the dashboard, a token of the API or the
  files of the store. A file is as private as the item that names it and no more: another
  item that attaches the same bytes shares the blob, and a link to `/blobs/{sha256}` works for
  everyone who is signed in.
* **Delete** removes the reference and not the bytes (D44, Q23). The disk cost of a removed
  attachment stays, on every device and the server, until a clean-up exists that can tell, across
  devices, that nothing refers to it; none exists, deleting under `blobs/` by hand does not free
  it (sync fetches it again) and can stop a push, and the confirmation says "the file stays in the
  store".

## 9. Terminal UI

`noted tui` opens the store, builds the index, and redraws when the store reports a change.

**Changed:** SEC-5. Open the archived copy from the tree's link picker or the item's separate
archived-copy row to read it offline. A missing or corrupt lazy copy is fetched and verified
before presentation. Text archives have a scrollable terminal preview; HTML is reduced to
body text without resolving links or assets. The preview reads the first 32 KiB and indicates
truncation. Other types are save-only. `s` in the preview asks for a new path and exports the
complete verified bytes without overwriting a file or launching a viewer. `Esc` returns to
the underlying view. The original link remains separately selectable. Scrolling uses the rows
available below the controls and above the actual footer, including wrapped errors.
If the error would leave fewer than two rows for the preview, the footer shows a compact
hint. `m` opens the full error at the current width; the same scroll keys, including `End`,
read it. `m` or `Esc` returns to the same archive position. Saving reports the latest export
outcome alongside an existing error without replacing its recovery path.

| View | Content |
|---|---|
| **Tree** (`1`) | left: the item tree with a kind glyph, title and, for todos and for notes with todos below, a progress bar and `3/5`; right: preview of the selected item (stages, then rendered body) |
| **Todos** (`2`) | table: status glyph, title, progress bar, `done/total`, current stage name, due date, tags; tabs Active, Blocked, Open, Done, All; sort by due date, updated or tree order |
| **Item** (`Enter`) | title, path in the tree, tags; stages with status; body; resources with archive state; backlinks; children |
| **Editor** (`e`) | the body of one item in a multi-line editor (v1.1, see "Editor" below) |
| **Search** (`/`) | fuzzy match over titles, then tags and body text; `Enter` opens |
| **Sync** (`S`) | remote, last sync, pending docs, parked conflicts with show, restore and drop, and retained recovery paths |
| **Help** (`?`) | key list for the current view |
| **Board** (`3`, v1.2) | the board's columns side by side, the cards in each (D28; "Board" below) |
| **Workflows** (`4`, v1.2) | the workflow templates and the stages of the selected one, editable ("Workflows" below) |

**Changed (v1.2):** "tags" in this table reads "labels" (D27). Item shows the stage graph and
the stage texts, and edits needs, stage texts and resource notes ("Item" below).

**Changed (v1.3, D39, D40):** Tree (`1`), Todos (`2`) and Search (`/`) are one view, **Items**
("Items" below): `1` and `/` open it, `2` opens it with the Todos preset. `ViewId::Items`
replaces `Tree`, `Todos` and `Search`, and wherever this document says "Tree", "Todos" or
"Search" for a view, an item of the table or a panel, it now means Items with that filter. Every
view has a wide layout from 120×28 ("Size classes" below); the compact layouts are v1.2's.

**Changed:** (UI-4) Search keeps printable characters, including `?`, in the query. `F1`
opens Search Help; the Search footer lists its own shortcuts and `Esc` from Help resumes the query.
The initial hint follows the view. **Changed (v1.1):** the hint row is independent of the last
message; clearing a message leaves the current view's hints.

**Changed:** (UI-7) Following an item link remembers the source item and selected link. `Esc`
loads its current version and restores the selection if still present; another `Esc` goes back again.

**Changed:** (UI-8) Below 80 columns Todos uses compact rows and shows the selected row's
stage, due date and tags below the list when there is room for three detail lines.

**Changed:** (UI-9) Item Help directs title rename and whole-item deletion to Tree. It lists
stage creation for todos and stage mutations for a selected stage, with their stage scope explicit.

**Changed:** SYNC-1, SYNC-2: a sync that reports recovery locations points to `S` in the status
line. Below the parked conflicts, `S` lists every store-relative path from the last nonempty
recovery report in this session. Long paths wrap and scroll with the arrow or page keys.
Refreshing status or running an idle sync keeps the list. The paths are read-only; show,
restore and drop apply only to parked conflicts.

**Changed (v1.2, D36; it replaces the frame of v1.1, D23):** the frame and the look. The content
of each view stays as the table says; this is how it is drawn. The mock-ups below are the
reference.

* **Model.** The look and feel are those of the terminal interfaces of Codex, Claude Code and
  OpenCode, with the main regions of a view in panels. A panel is a rounded border (`+ - |`
  with `ui.ascii`) with the panel's name in bold and a dim count in its top border
  (`╭ Stages 1/3 ─`). The *focused* panel, the one that has the keys, has its border and name in
  the accent colour; the others are dim. Inside a panel, space, weight (bold and dim) and the
  accent colour give the structure, not more boxes. Secondary text (paths, dates, counts,
  hints) is dim. Nothing is drawn in reverse video across a whole row and nothing has a
  background colour. A view draws its panels with `widgets::panel::Panel` and no other border.
* **Frame.** From top to bottom: the panels of the view, the command section, the status line.
  From 60 columns the frame keeps one empty column at the left and the right.
  * The status line is the last row: `noted` in the accent colour and bold, the store name dim,
    then where the user is (`Tree`, `Todos · Active`, `Item · ` and the title, `Board · doing`,
    cut with `…`); right-aligned the last message and then the sync state with its glyph:
    `✓ synced`, `↑ 3 pending`, `○ offline`, `! 2 conflicts`, and while a sync runs a spinner
    and `syncing`. There is no header row and no tab bar.
  * A message starts with `✓` (green) for something done, `!` (red) for an error and `•`
    otherwise. One that fits beside the place and the sync state is drawn in the status line;
    a longer one is wrapped onto its own rows above the command section, so it never hides the
    hints. Clearing a message leaves the hints of the current view.
  * The command section and then the status line are dropped when the body would otherwise
    have fewer than five rows; the rules for the archive preview and for wrapped errors (SEC-5)
    hold on what remains.
  * A tick of 120 ms redraws the frame only while a sync or a fetch is in flight (it advances
    the spinner, `| / - \` with `ui.ascii`) or while the editor's highlighting is behind
    (`State::animating`); an idle TUI redraws nothing.
* **Command section (D36).** Closed, it is one row, the hint row: dim, the keys themselves in
  normal weight: `a add · t todo · e edit · space tick · : commands · ? help`. Its entries come
  from the keymap for the current view and its focused panel, or from what has the keys (an
  open prompt, the editor), the most useful first. It is cut at the width between two entries;
  `: commands · ? help` are always the last two (`? help` alone where both do not fit); in
  Search, where `:` and `?` are text, they are `Ctrl-P commands · F1 help`.
  * `:` or `Ctrl-P` opens it (`Action::Palette`). In Search `:` is text, so only `Ctrl-P` opens
    it; the editor has no command section, because there `:` is vim's command line and every
    other key is text or movement.
  * Open, it is a panel across the width above the status line, named `Commands` with the
    number of matching actions (`Commands 4 of 31`), and it has the keys. It lists each action
    that a key would do now: `app::available` (the view's `offers` by its focused panel and
    selection, then the global actions), `Palette` left out. A row is the action's help text and, right-aligned
    and dim, its key. The last row inside the panel is the input line, `: ` and the typed text;
    the keys are in the bottom border: `enter run · ↑/↓ choose · esc close`.
  * Typing filters the list at once: a row stays when every typed word occurs in its help text
    or equals its key, ignoring case, and the rows keep the keymap's order. `Up` and `Down`
    choose; after each change of the text the first row is chosen. `Enter` closes the section
    and does what the key would have done, by the same path as the key. `Esc`, and `Backspace`
    on an empty input, close it. With no match the list says `no command matches`, dim.
  * The section is at most half of the body high and shows at least three rows of actions; it
    scrolls to keep the chosen row in view. The panels above get the rest of the height;
    nothing is drawn over a panel. With fewer than six rows for Commands, it omits the border
    so the options and filter keep their rows. With two rows it shows just the selection and
    filter. If the selection cannot be shown, Enter does nothing; resizing keeps the filter,
    selection and focus. The five-row view and archive error reader keep their space.
  * The list is built from the keymap, so it cannot name an action that a key does not have,
    and every action of the view can be found in it.
* **Prompts.** A one-line input, a confirmation, a choice and (v1.2) a pick list open in the
  command section in the same way: a panel with the question in its top border, its keys in the
  bottom border (`enter accept · esc cancel`) and `› ` before the typed text in its last row.
  The options of a choice or a pick list are listed above the input line and filtered by what
  is typed; the selected one is marked as a selected row. A pick list puts `[x]` or `[ ]` before
  each option. In it `Space` toggles the selected option and is not typed, and `Enter` answers
  with every picked option, also those the filter hides (`Answer::Picked`).
* **Panels of the views.**
  * Tree: the tree, named `Tree` with the number of top-level items, and from 70 columns the
    preview of the selected item beside it, named with its title. The preview never takes the
    keys.
  * Todos: one panel, `Todos` and the number of rows. Its first row is the tabs, one line of
    words separated by ` · `, the current one bold in the accent colour; the detail rows of UI-8
    come below the list.
  * Item: above the panels, without a border, the title in bold and one dim line with the state,
    the path in the tree, the due date, the labels, the workflow and the last change. Then the
    panels Stages, Body, Children, Links and Resources, each as high as its content; the view
    scrolls as a whole and keeps the focused panel in view. A panel with nothing in it is left
    out, except Stages of a todo (`No stages · a adds one`). `Tab` and `Shift-Tab` move the focus
    between the panels, `j`/`k` move within the focused one.
  * Board, Workflows and the editor: below. Search, Sync and Help: one panel each, named after
    the view; Search has the query in its first row.
  * Below `NARROW` (60) columns only the focused panel is drawn: in Item with the title lines
    above it, in Board the focused column, in the editor the text or, after `F2`, the preview.
* **Rows.** The selected row has `›` in the accent colour in its first column and its title in
  bold (`>` with `ui.ascii`); every other row has a space there. A tree row is built from
  styled parts: selection mark, fold marker, for a note the kind glyph, for a todo its state
  glyph in its place, title, progress bar with `3/5`, and as far as the width allows the due
  date, dim, and the labels. The Todos table has a dim header row. A child or linked item is
  shown with its state glyph, title and progress. A detail that belongs to the row above it
  starts with a dim `└` (`` `- `` with `ui.ascii`).
* **Empty views.** A view with nothing to show says what is missing and which key adds it
  (`No todos yet · t adds one`), dim, in the middle of the body.
* **Colour.** Only the sixteen named terminal colours, so that the terminal's own palette
  decides the shades, and no background colour at all, because the terminal's background is
  not known: in progress blue, blocked red, done green, skipped and cancelled dim, an overdue
  date red, the accent (the name `noted`, the selection mark, the focused panel's border and
  name, the current tab, links, the border of an open prompt) cyan; labels and code as below.
  With a non-empty `NO_COLOR` no colour is sent, only bold, dim, italic and underline. Nothing
  is told by colour alone: the glyph or the text says it too, and every snapshot has to be
  readable without styles. A due date is overdue when it is before today in the laptop's time
  zone.
* **Labels (D27).** A label is drawn as its name (`hpc`), never as a colour alone, in the colour
  `Theme::label` gives for its definition: the nearest, by distance in RGB, of the twelve named
  colours that are neither black nor white, taken at the xterm defaults (red `#cd0000`, green
  `#00cd00`, yellow `#cdcd00`, blue `#0000ee`, magenta `#cd00cd`, cyan `#00cdcd`, and the bright
  ones `#ff0000`, `#00ff00`, `#ffff00`, `#5c5cff`, `#ff00ff`, `#00ffff`; a tie goes to the first
  in this order). A label without a colour, and every label under `NO_COLOR`, is dim. Labels are
  separated by one space.
* **Text.** Text is wrapped between words by display width; a word longer than the line is
  cut at a grapheme boundary. In a rendered body headings are bold without `#` markers and have
  an empty row before them unless first; the continuation lines of a list item or a quote keep
  their indent. Fenced code whose language `Lang::from_info` knows is coloured by
  `Theme::syntax` (§5.7) while `Shared::budget` lasts; other code, and code past the budget,
  is dim. A `noted:` link shows as `→` and the title of its target (`->` with `ui.ascii`;
  `missing` and the id when there is no such item), an autolink shows its address once, any
  other link as `text (address)`.

**Mock-ups (v1.2).** A store like the fixtures; the names and numbers are illustrations, and the
snapshot tests are taken of the fixtures themselves (§11). Styles are not shown: the focused
panel's border, `noted` and `›` are in the accent colour, the other borders, counts and the hint
row dim.

Tree, 120×40, after `:` and `todo` (the command section is open):

```text
 ╭ Tree 3 ──────────────────────────────────────╮╭ Cluster operations ────────────────────────────────────────────────╮
 │ › ▸ • Cluster operations          ▰▰▱▱▱ 8/15 ││ Everything about running the cluster.                              │
 │   ▸ • Reading list                           ││                                                                    │
 │     ○ Read the "Slurm accounting"… ▱▱▱▱▱ 0/1 ││ - → Onboarding of new users                                        │
 │                                              ││ - the next → Maintenance window in January                         │
 │                                              ││                                                                    │
 │                                              ││                                                                    │
 │                                              ││                                                                    │
 │                                              ││                                                                    │
 │                                              ││                                                                    │
 │                                              ││                                                                    │
 │                                              ││                                                                    │
 │                                              ││                                                                    │
 │                                              ││                                                                    │
 │                                              ││                                                                    │
 │                                              ││                                                                    │
 │                                              ││                                                                    │
 │                                              ││                                                                    │
 │                                              ││                                                                    │
 │                                              ││                                                                    │
 │                                              ││                                                                    │
 │                                              ││                                                                    │
 │                                              ││                                                                    │
 │                                              ││                                                                    │
 │                                              ││                                                                    │
 │                                              ││                                                                    │
 │                                              ││                                                                    │
 │                                              ││                                                                    │
 │                                              ││                                                                    │
 │                                              ││                                                                    │
 ╰──────────────────────────────────────────────╯╰────────────────────────────────────────────────────────────────────╯
 ╭ Commands 4 of 31 ──────────────────────────────────────────────────────────────────────────────────────────────────╮
 │   add a todo (asks for a workflow)                                                                               t │
 │ › add a todo below this one                                                                                      T │
 │   cancel the todo, or reopen it (asks first)                                                                     c │
 │   todos                                                                                                          2 │
 │ : todo                                                                                                             │
 │                                                                                                                    │
 ╰─────────────────────────────────────────────────────────────────────────────── enter run · ↑/↓ choose · esc close ─╯
 noted  Cluster notes  Tree                                                                                 ↑ 3 pending
```

Tree, 80×24:

```text
 ╭ Tree 3 ──────────────────────────────────╮╭ Cluster operations ────────────╮
 │ › ▸ • Cluster operations      ▰▰▱▱▱ 8/15 ││ Everything about running the   │
 │   ▸ • Reading list                       ││ cluster.                       │
 │     ○ Read the "Slurm accoun…  ▱▱▱▱▱ 0/1 ││                                │
 │                                          ││ - → Onboarding of new users    │
 │                                          ││ - the next → Maintenance       │
 │                                          ││   window in January            │
 │                                          ││                                │
 │                                          ││                                │
 │                                          ││                                │
 │                                          ││                                │
 │                                          ││                                │
 │                                          ││                                │
 │                                          ││                                │
 │                                          ││                                │
 │                                          ││                                │
 │                                          ││                                │
 │                                          ││                                │
 │                                          ││                                │
 │                                          ││                                │
 │                                          ││                                │
 ╰──────────────────────────────────────────╯╰────────────────────────────────╯
 a add · t todo · T child todo · e edit · space tick · : commands · ? help
 noted  Cluster notes  Tree                               ✓ saved   ↑ 3 pending
```

Tree, 40×12 (only the focused panel):

```text
╭ Tree 3 ──────────────────────────────╮
│ › ▸ • Cluster operations  ▰▰▱▱▱ 8/15 │
│   ▸ • Reading list                   │
│     ○ Read the "Slurm…     ▱▱▱▱▱ 0/1 │
│                                      │
│                                      │
│                                      │
│                                      │
│                                      │
╰──────────────────────────────────────╯
a add · t todo · : commands · ? help
noted  Cluster notes  Tree   ↑ 3 pending
```

Item, 80×24, the Stages panel focused:

```text
 Onboard new user: A. Lovelace
 ◐ open · Cluster operations › Onboarding · due 2026-12-20 · doing hpc
 ╭ Stages 1/3 ────────────────────────────────────────────────────────────────╮
 │ ● Request Okta PAM OPA ─┬▶ ◐ Provision Slurm acc… ─┬▶ ○ Send welcome mail  │
 │                         ╰──────────────────────────╯                       │
 │                                                                            │
 │   ● Request Okta PAM OPA                                                   │
 │     └ Ask in the okta-requests channel. …                                  │
 │ › ◐ Provision Slurm account    ← Request Okta PAM OPA                      │
 │     └ waiting for the project code                                         │
 │   ○ Send welcome mail          waiting ← Request Okta PAM OPA, Provision … │
 ╰────────────────────────────────────────────────────────────────────────────╯
 ╭ Body ──────────────────────────────────────────────────────────────────────╮
 │ Account request from the → Onboarding notes.                               │
 ╰────────────────────────────────────────────────────────────────────────────╯
 ╭ Resources 1 ───────────────────────────────────────────────────────────────╮
 │ sacctmgr manual  slurm.schedmd.com                     archived 2026-12-14 │
 ╰────────────────────────────────────────────────────────────────────────────╯




 space tick · s status · n needs · e stage text · : commands · ? help
 noted  Cluster notes  Item · Onboard new user: A. Lovelace         ↑ 3 pending
```

Board, 80×24, after `L` moved a card from todo to doing:

```text
 ╭ todo 2 ────────────────╮╭ doing 2 ───────────────╮╭ blocked 1 ─────────────╮
 │ ○ Renew the TLS c… 0/1 ││ › ◐ Onboard new u… 1/3 ││ ⊘ Order spare dis… 0/2 │
 │ ○ Read the "Slurm… 0/1 ││     hpc onboarding     ││   hardware             │
 │   reading              ││   ◐ Maintenance w… 2/5 ││                        │
 │ ▸ Closed (1)           ││                        ││                        │
 │                        ││                        ││                        │
 │                        ││                        ││                        │
 │                        ││                        ││                        │
 │                        ││                        ││                        │
 │                        ││                        ││                        │
 │                        ││                        ││                        │
 │                        ││                        ││                        │
 │                        ││                        ││                        │
 │                        ││                        ││                        │
 │                        ││                        ││                        │
 │                        ││                        ││                        │
 │                        ││                        ││                        │
 │                        ││                        ││                        │
 │                        ││                        ││                        │
 │                        ││                        ││                        │
 ╰────────────────────────╯╰────────────────────────╯╰────────────────────────╯
                                                                       done 0 ›
 h/l column · H/L move · J/K order · m move to · : commands · ? help
 noted  Cluster notes  Board · doing    ✓ moved to doing · U undo   ↑ 3 pending
```

Board, 40×12 (only the focused column):

```text
╭ doing 2 ─────────────────────────────╮
│ › ◐ Onboard new user: A. Lov…    1/3 │
│     hpc onboarding                   │
│   ◐ Maintenance window           2/5 │
│                                      │
│                                      │
│                                      │
│                                      │
╰──────────────────────────────────────╯
‹ todo 2                     blocked 1 ›
h/l column · m move to · ? help
noted  Cluster notes  Board  ↑ 3 pending
```

Editor, 100×16, vim on, the preview beside the text:

```text
 ╭ Onboard new user: A. Lovelace ● ──────────────╮╭ Preview ──────────────────────────────────────╮
 │ # Steps                                       ││ Steps                                         │
 │                                               ││                                               │
 │ Ask in the *okta-requests* channel:           ││ Ask in the okta-requests channel:             │
 │                                               ││                                               │
 │ ```sh                                         ││ okta-pam request --role opa                   │
 │ okta-pam request --role opa                   ││                                               │
 │ ```                                           ││                                               │
 │                                               ││                                               │
 │                                               ││                                               │
 │                                               ││                                               │
 │                                               ││                                               │
 │                                               ││                                               │
 ╰───────────────────────────────── NORMAL  6:9 ─╯╰───────────────────────────────────────────────╯
 :w save · :q leave · i insert · F2 preview · ctrl-o draft · u undo
 noted  Cluster notes  Editor · Onboard new user: A. Lovelace                           ↑ 3 pending
```

**Item (v1.2: stages as a graph, D29, D30, D33, D38).**

* When any stage has an effective need or the todo has a tracker link, the Stages panel
  begins with the tracker. Use `tracker_links` on `Shared::index`; pass its parent presence
  and total child count to `layout`. `widgets::graph::draw_graph` draws each stage node as the
  stage's status glyph and name (cut with `…`), each prerequisite edge with `─ ┬ ╰ ╯ │` and an arrow `▶`
  into the stage that needs the other (`- + ' |` and `>` with `ui.ascii`). The selected stage's
  node is bold and in the accent colour. When the graph does not fit the panel's width there is
  no graph; the list says the same. Edges set aside to break a cycle (§4.3) are listed under
  the graph, dim: `Cycle: Request Okta PAM OPA needs Send welcome mail`. Then an empty row and
  the list. Draw the link arrows left to right as §4.3 specifies; label the nodes `Child:`
  or `Parent:` with title, work state and `done/total`; overflow reads `+N more children`.
  Preserve the relation, state and count in the list even if the title must wrap.
* Use one selection for the graph and list. In Stages, `j`/`k` select visible children in
  index order, overflow, stages in their list order, then parent (and back); skip bends and
  `Here`. Retain the usual initial stage selection when there is one; otherwise select the
  first link. Mark the selected node and its row with `›` (`>` in ASCII), including without
  colour. The same bounded link rows work at 40 columns and when `layout` is `None`.
  `Enter` on a linked item sends the existing `Msg::OpenItem` with its displayed id; on
  overflow focus this item's Children panel and select its first child row. No op or new
  message. Keep the selection by target id across refresh, not by child ordinal; if gone,
  use the initial selection. Stage actions (`Space`, `s`, `n`, `e` on a stage, etc.) retain
  their targets; never offer or dispatch a stage edit on a relation row.
* The list keeps the stages' order. A row is the status glyph, the name and, dim, `← ` and the
  names of the stage's effective needs (`needs_suffix`); a waiting stage has `waiting` before
  them, so that the word, not the colour, says it. Under the selected stage its note is
  rendered in full; under every other stage the first line of its note, cut with `…` (D30).
* `n` on a stage opens a pick list of the other stages, its needs picked; `Enter` saves the
  picked ones with `edit_stages(SetNeeds)`. A cycle is refused with the stages it would close
  (`StageCycle`). `Space` and `s` on a waiting stage are refused by `ops` with the stages it
  waits for (`OpError::Waiting`); the message says `stage X waits for A and B`. `s` may set a
  waiting stage back to `not_started` (§4.3).
* `e` opens the editor on what the focused panel holds: the selected stage's note (Stages), the
  selected resource's note (Resources), else the body. On a tracker relation or overflow `e`
  is unavailable. The hint row says which (`e stage
  text`, `e note`, `e edit`).
* A resource row shows the first line of its note under the resource, dim, after `└`.
* `T` adds a todo as the last child of the open item (asks for a workflow); `c` cancels the
  todo or reopens it, after a confirmation, with `set_cancelled`.

**Board (v1.2, D28, D31).** `3` shows the board.

* Its panels are the columns of `Index::board` with the `[board] columns` of `Shared::config`:
  Unsorted first, drawn only when it holds a card, open or closed, then the columns in order,
  each named with its label in the label's colour and its number of open cards. The columns
  share the width, each at least 26 columns wide. Columns that do not fit are named with their
  open counts in a dim line under the panels (`‹ todo 2`, `done 0 ›`), and the focused one is
  always drawn. Below 60 columns only the focused column.
* A card is a row with the todo's state glyph (`Theme::todo`), its title and `done/total`, and
  under it, dim, its labels other than the column's and its due date.
* **Closed cards (Q9).** Under a column's open cards, when it has closed ones, a dim rule row
  `▸ Closed (N)` (`> Closed (N)` with `ui.ascii`). The closed half is folded when the view
  opens; `z` unfolds the closed half of every column (`▾ Closed (N)`, `v` with `ui.ascii`) and
  folds it again, and the choice holds for the rest of the run of `noted tui`. Unfolded, the
  closed cards follow the rule in the order of `Column::closed`, each with its glyph (`●` done,
  `⊖` cancelled; `[x]`, `[-]`) and a dim title, so the glyph and the rule, not a colour, say
  that a card is closed and how. `offers(ToggleClosed)` is true when a column has a closed
  card; Help lists `z` from the key table. `j`/`k`, `g`/`G` go through the open cards and, unfolded, on through
  the closed ones; the rule row is not selectable. Folding with a closed card selected selects
  the column's last open card, or none.
* WP-117a passes `Theme::label` as the panel's `title_style` for a column label. WP-111a's
  `Panel::draw` keeps focus indication, border and count styles independent of that name.
* With no columns the view says `No board columns yet · I sets up todo, doing, blocked and
  done`.
* `h`/`l` and `Left`/`Right` focus the previous or next column; `j`/`k`, `g`/`G` move within
  it; `Enter` opens the card in Item. `H`/`L` move the card to the top of the previous or next
  column, `J`/`K` one place down or up in its column, and `m` to the top of a column chosen
  from a list (Unsorted included). On a closed card `H`, `L` and `m` change its column only
  (§5.4: it keeps its rank and goes to the target's closed half, placed there by `updated`) and `J`/`K` do nothing
  (`offers` is false, so the command section does not list them); neighbours are open cards. Each move is one `OpRequest::MoveCard` with the hash of the
  version drawn, `Shared::config_hash`, and `Shared::index` with `Shared::seq` (`CardSlot::Top`,
  or `After`/`Before` the neighbour drawn); the worker passes them to `ops::move_card` as they
  are. The message after a move is `moved to COLUMN · U undo`; `U` puts the card back into its
  column at its old rank (`CardSlot::Rank`), with the hash the move returned, until another op
  runs. A stale move or undo writes nothing and says so.
* `Space` ticks the card's next open stage, `c` cancels or reopens it, `#` edits its labels,
  `e`, `E` and `y` work as in Todos. Ticking never changes a card's column or rank: ticking
  the last stage or cancelling puts it in the closed half, reopening back in the open half at
  its rank once its derived state is open, with the selection on it when that half is shown.
* Column keys: `<` and `>` move the focused column one place, `N` asks for a label name and adds
  that label as a column after the focused one, `D` takes the focused column off the board
  (asks first; its label stays on the todos, which then show in another column label they carry
  or in Unsorted), and `C` asks for the colour of the column's label (`#rrggbb`, empty removes
  it) and saves it with `define_label`, keeping the description. Each is one hash-checked write
  of `noted.toml` with `Shared::config_hash` (`SetColumns`, `DefineLabel`); on Unsorted they say
  `Unsorted is not a column`.
* `I` (asks first) sends `OpRequest::BoardInit` with `Shared::config_hash` as drawn, which runs
  `ops::board_init` (§6 `noted board init`): on a board without columns it sets up todo, doing,
  blocked and done; then it places each Unsorted card that is not cancelled by its work state.

**Workflows (v1.2).** `4` shows the workflow templates.

* Two panels: `Workflows` with their number, one row per template (its name, its slug dim, and
  its number of stages); and the stages of the selected template, named with its name: per
  stage its number, its name and, dim, `← ` and the names of the stages it needs, and under it
  the first line of its description. There is no graph here; every todo made from the template
  shows one.
* A template is read when it is selected (`Effect::LoadWorkflow`, answered by
  `Msg::WorkflowLoaded` with its slug and the template and the hash of its file, or with none
  when the template is gone). A reply for a slug that is no longer selected is dropped; a gone
  template says `template SLUG is gone` and leaves the list to the next reload. `Enter` or
  `Tab` focuses the stages.
* With the stages focused: `a` adds a stage after the selected one (asks for the name), `r`
  renames it, `e` edits its description in the editor, `n` picks its needs, `J`/`K` move it,
  `d` removes it (asks first; refused for the only stage). Each is one
  `OpRequest::EditWorkflow` with the hash of the loaded file; the first edit of needs gives
  every stage an id (§4.4). Editing a template changes no todo made from it. Creating a
  template stays with `noted workflow new` and the dashboard.

**Size classes (v1.3, D39).** `Shared::class()` (§5.6 "v1.3") is `Compact` under 120 columns
*or* under 28 rows, `Wide` from 120 columns and 28 rows, and `Extra` from 180 columns and 28
rows. It is a pure function of `Shared::size`, so a test sets any size.

* **Compact is v1.2's frame and layouts, kept as they are**, with their own rules: one panel
  below `NARROW` (60 columns), the Tree's preview from 70 columns, the editor's preview from
  100. A short terminal is compact whatever its width (160×24 is compact). Nothing in this
  section changes a compact frame except Items, which replaces Tree, Todos and Search, and the
  Board's `f` and `r`, which work in both classes.
* **Wide** draws the layouts of this section. **Extra** draws the same panels with other
  ratios (the preview gets 50 % instead of 45 %, and the stage list of Workflows 50 columns instead of 40);
  it adds no panel and no content.
* A view draws from `Shared::class()` and, within a class, from the width of its own area; it
  compares no width with a literal except the three rules above. The frame (§9 "Frame": the
  panels, the command section, the status line) is the same in every class; the command section
  is at most half of the body (D36). `Editor` has no wide layout: its preview beside the text
  from 100 columns and `F2` are unchanged.
* The look rules of D36 hold in every class: panels by `widgets::panel::Panel`, no reversed
  cell, no background colour, the sixteen named colours, `NO_COLOR` and `ui.ascii` variants.
* A resize keeps the selection, the filter, the focus and the open prompt, and draws the new
  class (the frames at 120×40, 160×45 and 200×50 are the ones that tests snapshot).

**Items (v1.3, D40).** `1` and `/` show the items; it replaces the Tree, Todos and Search views.

* **State.** `ItemsState` holds the `ItemFilter` (§5.4), the text of the filter line, the
  expanded branches (a set of ids, kept for the run; a branch starts folded, as the Tree's did,
  and the ancestors of the selection are expanded), the selection by id, the preview's scroll
  and the focus (`Filter`, `List`, `Preview`). Every draw takes its rows from
  `Shared::index.items(&filter, today, MAX_ITEM_ROWS)` with `today` the date of `Shared::now` in
  `Shared::zone`; the view builds no rows of its own and decides nothing about a filter. The
  selection is kept by item id across a reload, as the Tree kept it.
* **Wide.** Panels from top to bottom and left to right: `Filter` across the width (three
  rows: one input line), then `Items` on the left and the preview on the right, named with the
  selected item's title; the preview has 45 % of the width (50 % when Extra), at least 40
  columns, and never takes the keys. Its content is the Tree's preview of v1.2 (state line,
  labels, rendered body), and for a todo its stages: as the Item view's graph (statuses, names,
  `needs` edges, tracker links, and a dim `Cycle: X needs Y` line under it for each dependency
  that closes a cycle) whenever the todo has an edge to draw (a `needs` that names a stage of
  the todo, or a tracker link) and the drawing fits the pane's width, a stage name shortened
  down to 12 columns; otherwise as a list, one stage to a row. A Compact frame's preview obeys
  the same rule. The scroll range of the preview counts the graph's rows.
  ```
  ╭ Filter ───────────────────────────────────────────────────────────────────────────────────╮
  │ / slurm_            kind:todo  state:open  #hpc  due:any  sort:tree               12 of 31 │
  ╰───────────────────────────────────────────────────────────────────────────────────────────╯
  ╭ Items 4 ───────────────────────────────────────────╮╭ Onboard new user: A. Lovelace ───────╮
  │ › ▾ • Operations                      ▰▰▱▱▱ 2/9    ││ ◐ in progress · onboarding · 2 Jan   │
  │   › ◐ Onboard new user: A. Lov…  doing  2 Jan  1/3  ││ #doing #hpc                          │
  ╰────────────────────────────────────────────────────╯╰──────────────────────────────────────╯
  ```
* **The filter line** is one line of words: free text and `kind:note|todo`, `state:open`,
  `#label`, `workflow:SLUG`, `due:overdue|week|dated|none`, `sort:tree|best|due|updated|title`
  (`ItemFilter::from_words` and `to_words`). Every key of "Keys (v1.3)" that sets a filter
  changes the same `ItemFilter`, and the line shows the canonical words. At the right of the
  line, dim: `12 of 31` (matches of total; `12+ of 31` when truncated). Typing re-reads the
  words and redraws at once.
* **The list** is `ItemRows`. With `sort:tree` it is the tree: fold marker, kind glyph (the
  state glyph for a todo), title, indented by `depth`. A row with `matched` false is dim.
  A folded branch hides its rows unless `open` is set (a match is below it). With any other
  sort it is flat: the title and, dim, the parent's title (`in Operations`), and the `Next
  stage` of Todos is `Space` as before. Columns after the title appear only while the title
  keeps 24 columns, in this order: progress (`▰▱▱ 1/3`), due date (`2 Jan`), the state word
  (`todo`, `doing`, `blocked`, `done`, `cancelled`, none for a note), the labels (`#hpc`,
  cut with `…`).
* **Compact** (under 120×28): the Tree's layout of v1.2 with the filter as one row above the
  list, in a panel named `Items` whose first row is the filter line; the preview from 70
  columns, one panel under 60. Rows are the Tree's (glyph, title, `done/total`); in a flat list
  below 80 columns the selected row's stage, due date and labels are shown below the list in up
  to three dim lines when there is room (UI-8).
* **Rows the view does not draw:** an unreadable file (§4.2); a lost item and its subtree are
  drawn after the others under a dim row `Lost and found`.
* The status line says `Items` and, after ` · `, the filter's words when it is not the default.
* The actions of the Tree and Todos stay as the "Keys (v1.3)" table says: they act on the
  selected row, with the hash of the version drawn.

**Board (v1.3, D28).**

* **Wide.** The columns share the width: each is `(width − 2) / n` columns wide but at least 26
  and at most 40; with fewer columns than that fills, the rest of the row stays empty. Columns
  that do not fit are named in the dim line under the panels as in v1.2, and the focused one
  is always drawn. A card is two or three lines: the title (wrapped to two lines, the second
  cut with `…`), then, dim, the labels other than the column's, the progress and the due
  date. Compact keeps v1.2's two-line card.
* **Selected panel.** From 34 rows, a panel `Selected` of eight rows is drawn across the width
  above the command section: the focused card's title in bold, its state, workflow and due
  date, its labels, and its stages (glyph and name, up to four, then `+N more`). It never takes
  the keys. With no card it says `No card selected`.
* **Columns in place.** The keys of v1.2 stay (`<`, `>`, `N`, `D`, `C`, `I`, `U`), and two are
  new, in both classes: `f` asks which label the focused column is (a choice prompt of the
  defined labels and the labels an item carries that are not columns; a name that does not
  exist can be typed and is offered as new) and saves `SetColumns` with the columns changed in
  place; `r` renames the column's label: it asks for the new name, then asks `Rename doing to
  active on 3 items?` (the number is `Index::labelled(label).len()`, information only), and
  sends `OpRequest::RenameLabel { from, to, config }` with `Shared::config_hash`. Each of the
  two is one write that carries the `config` hash the view drew; a stale one writes nothing and
  says so. On Unsorted they say `Unsorted is not a column`, and `offers` is false there.
* `I` stays in the command section, behind its question. `U` undo and its one-line message
  are unchanged.

**Item (v1.3).**

* **Wide.** Two columns below the title line: on the left (58 %) the panels Stages and Body, on
  the right (42 %) Details, Resources, Children and Links, each as high as its content, the
  view scrolling as a whole as in v1.2. The line under the title that v1.2 drew (state, path,
  due, labels, workflow, last change) becomes the panel **Details**, one row each: `State`,
  `Labels`, `Due`, `Workflow`, `Parent` (its path), `Progress`, `Changed`. Details has no keys of
  its own: the item-wide keys (`#`, `c`, `y`) work in it as in every panel, and `Tab` visits it
  between Stages and Resources. A panel with nothing in it is left out, as in v1.2.
* **The tracker's lines** are drawn by the rule of §10.3 "Connectors" in box-drawing
  characters: a line leaves the right of its prerequisite and enters the left of its
  dependent; between neighbouring layers it bends inside the gap (`─╮`, `╰─▶`); a line that
  skips layers runs through the empty bend cells, never through a node. `ui.ascii` keeps
  `- + ' |` and `>`. When the graph does not fit, the list says the same, as in v1.2.
* UI3-1: `offers` for `Space` on a stage that is already done is false (the key does nothing
  there, and the command section and Help do not list it).
* Compact is v1.2's.

**Resources (v1.3, D43, D44; the keys act when the Resources panel has the focus).** Add, edit
and delete are in the TUI as they are in the browser. The panel is **always drawn**, also with
no resource, because it is where the actions are (the rule "a panel with nothing in it is left
out" does not apply to it): its empty line says `No resources. a adds a link, f attaches a
file.` The keys follow the routing of §9 "Keys (v1.2)" (the panel that has the focus decides;
`a`, `r` and `s` mean add, rename and choose a status for a stage while Stages has it), and
they are added to `keymap::BINDINGS` by WP-140 (the link keys) and WP-148 (the file keys);
this paragraph, and not the table "Keys (v1.3)", lists them:

| Key | Does | Request (every one carries the item's hash as drawn) |
|---|---|---|
| `a` | add a link: a prompt for the address, then for the title (empty: none) | `OpRequest::AddResource` |
| `f` | attach a file: a prompt for its path, then for the title (empty: the file's name) | `OpRequest::AttachFile` (`Job::AttachFile`: `ops::import_file`, `ops::attach_file`) |
| `r` | edit the selected resource: for a link the address, then the title, each prefilled; for a file the title | `OpRequest::EditResource` |
| `e` | edit the note, as in v1.2 | `OpRequest::SetResourceNote` |
| `d` | delete the selected resource, asks first (`y` only, as every confirmation): "remove link TITLE?"; for a file "remove file TITLE? The file stays in the store." | `OpRequest::RemoveResource` |
| `o` | a link: the address in the system browser, as today. A file whose type is `text/*`, `application/json` or `application/xml`: the verified text preview that archives have, with `s` to save. Any other type: the message "PDF, 1.2 MB: O opens it, s saves a copy" for a type that `O` acts on, and "TYPE, SIZE: s saves a copy" for one that it does not | `Effect::OpenUrl`, `Effect::OpenBlob` |
| `O` | a file whose stored type is one of the safe list of §5.6 (§4.6's table without `application/octet-stream`, `text/html`, `application/xml` and `image/svg+xml`): open it with the system viewer through a copy in a private temporary directory, named by the cleaned stem (its dots become `_`) and the one extension that belongs to the type (`Effect::OpenFile`, "Resources in the TUI" in §5.6); the copy goes when the TUI exits, and a copy made after the TUI has ended is removed at once and starts nothing. For any other type `O` is **not offered** (`offers` is false) and its key says "`s` saves a copy" | `Job::OpenFile` |
| `s` | a file: save a copy; the prompt is prefilled with `./NAME` and, as `f`, expands a leading `~`; an existing path is refused, never overwritten | `Job::SaveBlob`, as the preview's `s` |
| `x` | archive the selected link, as in v1.2; `offers` is false on a file | `Job::Archive` |

Rules. A prompt is one line, `Esc` cancels, and nothing is written before the last answer. The
path of `f` is read by the worker, never by `update` (§5.6). A missing, empty or too large file
is a message in the status line and the prompt stays open with what was typed. A stale hash
(`OpFailed::stale`) reloads the item and says "changed meanwhile"; for `f` it says that the
file is stored and `f` again attaches it without a second copy. A resource whose bytes are not in the
store is listed as "TITLE (file PDF 1.2 MB, not here yet)", with the type and size when its
description is there and as "TITLE (file, not here yet)" when it is not. `o`, `O` and `s` first
try to get the bytes (`StoreJobs::open_blob`: under the lazy policy a missing blob is fetched
from the remote when its description is in the store, §5.6) and say "not here yet" with the
reason only when that fails, instead of failing; `offers` is true for `r`, `d` and `e`, and for
`o`, `O` and `s` whenever the description is there (a lazy device lists every file as not here
yet until it is opened). Every row shows the kind (`link` or `file`), the
title, and for a file its type and size (`PDF 1.2 MB`), the way the browser's card does (§10.2).
Each key is an entry of the command section only while its `offers` is true. A drag of a file
onto the terminal pastes its path and works as a typed path. Rejected: a file picker widget
(a directory browser for one path is more code than the prompt and slower for a person who
knows the path or has dropped it); a `$EDITOR` handshake for the title (one line).

**Workflows (v1.3).**

* **Wide.** Three columns: `Workflows` (28 columns), `Stages` (40; 50 when Extra), and the
  right column with the rest, holding three panels: `Graph` (the layout of §5.2 `graph::layout`
  for the selected template, drawn by `widgets::graph` as the Item's tracker is, at most 40 % of
  the body, at least six rows), `Options` (the selected stage: `Name`, and `Needs` as a
  checklist of every other stage, always visible, no key to open it), and `Description` (the
  selected stage's description rendered, a preview that never takes the keys). Compact is v1.2's
  two panels.
* **Selection.** The stage list, the graph and Options share one selection: `h`/`l` and
  `j`/`k` in Graph move between nodes in layer and row order, and `Enter` there focuses Options.
  `Tab` and `Shift-Tab` visit Workflows, Stages, Graph and Options.
* **Editing the DAG.** In Options, `j`/`k` move over the checklist and `Space` ticks or unticks
  a prerequisite. Each tick is one `OpRequest::EditWorkflow` (`SetNeeds`) with the hash of the
  loaded file; the graph is drawn again from the answer. A tick that closes a cycle is refused
  with the stages of the cycle (`StageCycle`) and nothing is written; a stale hash writes
  nothing and says so. `n` on a stage (v1.2) keeps working and does the same in one pick list.
  The TUI has no draft: there is nothing to save or lose (D42).
* `e` opens the description in the editor view, which shows its preview beside the text from
  100 columns (D34, kept).

**Sync and Help (v1.3).** Wide Sync: the list of parked conflicts on the left (40 columns) and
the selected one's detail on the right, with `Left`/`Right` panning as before; the retained
recovery paths stay under the list. Wide Help: the key groups in two columns instead of one
long list; `Up`/`Down`/`PgUp`/`PgDn` scroll the whole of it, and the scroll keys are offered
only where there is something to scroll (UI3-5).

**Changed (v1.2, D34): Editor.** `e` opens the body of an item in the editor view as in v1.1
(Tree, Todos, Board, Item). In Item it opens instead the selected stage's note or resource's
note when that panel has the focus, and in Workflows the selected stage's description
(`Msg::OpenText` with a `TextTarget`). `E` opens the whole file in `$VISUAL`, `$EDITOR` or `vi`
as in v1.1. While the editor is open it gets every key, so `q`, `1`, `/` and the other global
keys are text.

* **Drawing.** The text is in a panel that fills the body, named with what is edited: the item's
  title, `Stage · NAME`, `Note · TITLE` (of the resource) or `SLUG · NAME` (a stage
  description). A `●` follows the name when the text differs from the stored one, and `changed
  elsewhere` when the stored one changed after the editor loaded it. The bottom border shows,
  right-aligned and dim, `Editor::status` (`NORMAL`, `NORMAL 2d` while a count or an operator is
  pending, `INSERT`, `VISUAL`, `V-LINE`; nothing without vim) and the line and column, 1-based,
  the column in characters (`6:9`). Lines wrap between words by display width, per character
  as "Motions and ranges" below says; `j`/`k` move by text line. A tab is drawn as spaces
  to the next multiple of four; another control character,
  a CR kept inside a line included, as its caret form (`^M`, `^@`), dim.
* **Highlighting (D32).** The text is Markdown: `HighlightCache` colours it by `Theme::syntax`
  with `DocState`, fenced code in its language (§5.7). Each draw goes on from the first line
  without a state up to the last visible line, within `Shared::step_budget`; a line not reached
  yet is drawn plain and coloured on a later tick while `State::animating` holds, with no key
  needed. After an edit the cache highlights again from `Buffer::first_changed` and stops where
  the old state is met again on an unchanged line, as §5.6 `HighlightCache` says, so typing at
  the top of a long text costs about one screen. A line over `HIGHLIGHT_MAX_LINE_BYTES` stays
  plain and costs that many bytes plus one, so the lines after it are reached and coloured
  and the animation ends; a fence line among them still opens or closes its fence (§5.7).
  `Shared::step_budget` bounds the lines a draw begins, not the time of one line: a draw
  highlights at most one line past `HIGHLIGHT_STEP_TIME`, and one long line (a 4 KiB
  paragraph line of Markdown takes tens of milliseconds in the dev profile) can make that
  draw late. No timeout is added; WP-119 measures it in a release build.
* **Bytes kept (D4).** The buffer is the text split at its line break. When there is at least
  one LF and every LF follows a CR, the break is CR LF and the CRs are not part of the lines;
  else the break is LF and a CR stays in its line as a character. There is no final-break flag:
  `"a\n"` is two lines, `a` and an empty one, `""` is one empty line, the number of lines is the
  number of breaks plus one, and `text()` joins the lines with the break, so
  `Buffer::new(t).text() == t` for every `t` and a save of untouched lines changes none of their
  bytes, NUL and lone CR included. The break is decided when the text is loaded and kept for the
  session; a new line (`Enter`, `o`, a paste) gets it. Every break, the last included, is
  reached by ordinary ranges and can be deleted, inserted and undone like any other, and the
  empty last line after a final break is a line in every mode, as in v1.1's editor and in
  CodeMirror. Whether a text is unsaved is decided by comparing `text()` with the bytes loaded
  (after a save, the bytes saved). A paste turns CR LF and lone CR into LF before it is
  inserted (`normalize_paste`).
* **History.** `u`/`Ctrl-R` (vim) and `Ctrl-U`/`Ctrl-R` (without vim) undo and redo one group.
  Undo puts the cursor where it was when the group began, redo at the end of the group's last
  change, both clamped to the text. With vim a group is one Normal-mode command, or one stay in
  Insert mode. Without vim a group is a run of typed characters, or of deletions by one key,
  with nothing else between; any other edit (`Enter`, a cut, a put, a paste, replacing a
  selection) is a group of its own, and a movement ends a run (the editor ends the group; the
  history knows no keys). Replacing a selection by a typed character is two groups, the
  removal and the typing, as in v1.1. Beginning a group ends an open one, undo and redo close
  an open group first, and a group without changes is dropped. A change of no bytes (an empty
  replacement, or one by identical text) is no change: it records nothing and keeps redo. It
  keeps at most `EDITOR_HISTORY_STEPS` groups and `EDITOR_HISTORY_BYTES` of removed and
  inserted text in LF form, counting undo, redo and the open group, and drops the oldest
  groups first; a group that alone exceeds the byte bound is not kept, and then no older group
  is either. `.` repeats from a recipe that the editor keeps (the command, its count and its
  inserted text), not from the history, where the group may have been dropped. One unnamed register holds what was deleted or yanked; the
  editor does not touch the system clipboard.

**Vim keys** (the default; `[ui] vim = false` turns them off). The editor opens in Normal mode.
This is the least set of D34, and all of it works with counts:

| Mode | Keys | What they do |
|---|---|---|
| Normal | `h` `j` `k` `l`, arrows | left, down, up, right; `h` and `l` stay in the line; `j` and `k` keep the wanted column |
| | `w` `b` `e` | next word start, previous word start, word end; a word is a run of letters, digits and `_`, or a run of other non-blank characters; an empty line is a stop for `w` and `b` |
| | `0` `^` `$`, `Home` `End` | line start, first non-blank character, line end |
| | `gg` `G`, N`G` | first line, last line (the empty line after a final break included), line N, each at its first non-blank character |
| | `PgUp` `PgDn` | a page up or down |
| | `1`–`9`, then digits | a count for the motion or command that follows |
| | `i` `a` `I` `A` `o` `O` | Insert before the cursor, after it, at the first non-blank, at the line end, on a new line below, above; `o` on the last line adds a break at its end and a line after it, also when the last line is empty |
| | `x` | delete the character under the cursor |
| | `dd` `cc` `yy` | delete, change, yank whole lines; N`dd` is one range and one change; `dd` on the last line removes it with the break before it, and on the only line empties it |
| | `D` `C` | as `d$`, `c$` |
| | `d` `c` `y` + motion | delete, change or yank over the motion (`dw`, `d$`, `c2w`, `dG`, `d/word`); see “Motions and ranges” below for counted `w`, `cw` and a vertical motion that cannot move |
| | `d` `c` `y` + object | `iw` the word (on blanks the blanks), `aw` the word with its following blanks; `i"`, `i'`, `` i` `` inside quotes on the line; `i(`, `i)`, `ib` inside parentheses, across lines; `ip` the paragraph (the rules below) |
| | `p` `P` | put the register after or before the cursor; whole lines go below or above, as one insertion: below a line, a break at its end and then the lines; above, the lines each followed by a break at its start |
| | `u` `Ctrl-R` | undo, redo |
| | `.` | repeat the last change with its inserted text; a new count replaces its count |
| | `v` `V` | Visual, Visual line |
| | `/` text `Enter` | search forward for the literal text, case-sensitive, from beyond the cursor, wrapping at the end; `n` `N` next, previous |
| | `:` | the command line, shown in the hint row: `:w` save, `:q` leave, `:wq` and `:x` save and leave, `:q!` leave without saving; `Esc` cancels; another command gives `not an editor command: …` |
| | `Esc` | clears a pending count or operator; nothing else |
| Insert | text, `Enter`, `Tab`, `Backspace`, `Delete`, arrows, `Home`, `End`, `PgUp`, `PgDn` | as usual; `Tab` inserts spaces to the next multiple of four, as in v1.1 |
| | `Esc` | back to Normal, the cursor one character to the left, as in vim |
| Visual | the motions above | extend the selection, by characters or (Visual line) by whole lines |
| | `d` `x` `c` `y` | delete, delete, change, yank the selection |
| | `Esc`, `v`, `V` | back to Normal, or the other kind of Visual |
| every mode | `Ctrl-S` | save |
| | `Ctrl-O` | write a draft |
| | `F2` | show or hide the preview |
| | a paste | inserted at the cursor (in Normal and Visual after the cursor), one undo group |

A key that the table does not give a meaning in Normal or Visual mode does nothing and clears
what is pending. `:q` with text that differs from the stored text writes nothing and says
`unsaved changes · :w saves · :q! discards`; `:q!` leaves at once and the text is gone.

**Motions and ranges** (`editor/motion.rs`, WP-108b, and the grammar, WP-108c). The rules of
the table above, stated once:

* **Positions and counts.** A motion gives an insertion position, which may be a line's end;
  in Normal and Visual mode the cursor then rests at `normal_pos` (on a non-empty line's end,
  its last character). A count of 0 is 1, and a count is clamped to the text: a motion goes
  as far as the text allows (`100j` to the last line, `9w` before the last word to the
  text's end), and a search counts on around the wrap.
* **The wanted column.** Over consecutive vertical moves (`j`, `k`, the arrows, `PgUp`,
  `PgDn`) the editor keeps the display column the first of them started from and places the
  cursor with `at_display_col`; any other motion or edit sets it anew. After `$` it is the
  line's end, so each `j` then goes to the end of its line.
* **Widths** are per character: `unicode-width` of each `char` (0 for a combining or
  zero-width character), a tab to the next multiple of 4 counted from the start of the line,
  another control character two cells (its caret form). The editor widget (§9 "Editor",
  WP-116a) draws and places the cursor by the same rule, so the wanted column does not drift.
* **Words.** A line break is a blank between words. An empty line is a stop for `w` and `b`;
  `e` passes it.
* **Exclusive and inclusive.** `e` and `$` are inclusive: the character at the end is in the
  range. `h`, `l`, `w`, `b`, `0`, `^` and the searches are exclusive. An exclusive range
  whose end is at column 0 of a later line than its start ends at the end of the line before
  instead, and is linewise when it starts at or before the first non-blank character of its
  line (vim's rule).
  For an operator's `w`, if the **last counted step** crosses a break, stop at the end of
  the line that step started on (so `dw` on its last word does not join lines); from an
  empty line stop at the next line's start, then apply the column-0 rule above. If a step
  has already reached the actual empty last line and the count asks for another, that step
  cannot advance: keep the endpoint there and apply the column-0 rule. Do not shorten the
  previous step. Delete and yank use the same range and selected line identities.
* **Linewise ranges.** Vertical and line-jump motions (`j`, `k`, `gg`, `G`, N`G`) are
  linewise, as are `dd`, `cc`, `yy`, `ip` and Visual line. A linewise range runs from the
  start of its first line to the start of the line after its last, so it holds the break
  after its last line; when its last line is the text's last, it holds the break before its
  first line instead (none when it starts at line 0). It is deleted with one `History::edit`
  over `from..to`, and `lines` names its first and last line for the register.
* **The grammar's rules.** On a non-blank, counted `cw` includes the current word's end as
  its first end, even when the cursor is already on that scalar. For count N, continue for
  N−1 more word ends. A literal `ce` at the current word's end advances to the next end;
  `cw` with count one does not. On a blank, use the ordinary counted operator `w` range. An
  operator with `j` or `k` that cannot move does nothing (`range` itself gives the one line).
* **Objects.** `iw` on a blank is the run of blanks; `aw` on a word is the word and the blanks
  after it, or, when none follow, the blanks before it. On blanks, `aw` starts at the run's
  beginning and includes the next word, even on a later line. If an actual empty line is
  reached first, stop at its start. If neither stop exists, return `None`: the buffer and
  register stay unchanged. On an empty line both objects are `None`. A quote
  object needs an enclosing pair on the cursor's line, the quotes paired from the line's
  start; ignore a delimiter immediately preceded by an **odd** run of backslashes (an even
  run leaves it a delimiter). The cursor may be on either quote. A parenthesis
  object takes the innermost pair around the cursor, or the one whose `(` is under it,
  nesting across lines; a pair ahead of the cursor is not looked for. A blank line is an
  empty or white-space-only line; a paragraph is a run of non-blank lines, and `ip` on a
  blank line is the run of blank lines.
* **Search** is literal and case-sensitive, starts beyond the cursor (before it for `N`),
  wraps at the end, and counts overlapping matches each. A search with no pattern, an empty
  one, one that holds a line break or one that does not occur leaves the cursor where it is.

**Differences from vim, recorded** (the review of WP-108b, compared with nvim 0.13):

* a blank line is empty or white space only, as Markdown has it (vim: empty only);
* counts are clamped to the text, never refused;
* `i(` and `ib` do not look ahead on the line for a pair after the cursor;
* overlapping matches of a search count each;
* on a wanted column inside a tab or a wide character, the cursor is on that character;
* `de`, `ye` and `ce` all use the same characterwise `WordEnd` range. On the `b` in
  `a\nb\n` it covers `b\n` with `lines = None`. Neovim can promote **delete** here to a
  linewise register. We deliberately keep the common range and register kind; an EOF `e`
  does not silently change a subsequent put into a whole-line put.

**Without vim** (`[ui] vim = false`). The editor is always in Insert mode and has the keys of
v1.1 (`ratatui-textarea`'s defaults):

| Keys | What they do |
|---|---|
| text, `Enter`, `Ctrl-M`, `Tab` | insert; `Tab` inserts spaces to the next multiple of four |
| arrows, `Ctrl-B` `Ctrl-F` `Ctrl-P` `Ctrl-N` | a character or a line |
| `Home` `Ctrl-A` `Ctrl-Alt-B`, `End` `Ctrl-E` `Ctrl-Alt-F` | line start, line end |
| `Ctrl-Left` `Alt-B`, `Ctrl-Right` `Alt-F` | previous, next word |
| `Ctrl-Up` `Alt-P` `Alt-[`, `Ctrl-Down` `Alt-N` `Alt-]` | previous, next paragraph |
| `Alt-<` `Ctrl-Alt-P`, `Alt->` `Ctrl-Alt-N` | first, last line |
| `PgUp` `Alt-V`, `PgDn` `Ctrl-V` | a page |
| `Shift` with a movement | select |
| `Backspace` `Ctrl-H`, `Delete` `Ctrl-D` | delete a character back, forward |
| `Ctrl-W` `Alt-H` `Alt-Backspace`, `Alt-D` `Alt-Delete` | delete a word back, forward |
| `Ctrl-K`, `Ctrl-J` | delete to the line end, to the line start |
| `Ctrl-X`, `Ctrl-Y` | cut the selection, put what was last cut or deleted |
| `Ctrl-U`, `Ctrl-R` | undo, redo |
| `Ctrl-S`, `Ctrl-O`, `F2` | save, write a draft, show or hide the preview |
| `Esc` | leave; with unsaved text it first asks: save, discard or keep editing |

**Saving and leaving** (both modes; the rules of v1.1 for every target):

* A save writes only the edited text, hash-checked against the version the editor loaded: a body
  with `ops::update_item` (`ItemPatch::body`, `Expect::Hash`), a stage note with
  `edit_stages(SetNote)` and the item's hash, a resource note with `set_resource_note`, a stage
  description with `edit_workflow(Describe)` and the hash of the workflow file. An empty note or
  description is removed. After a save the editor continues on the new version. Saving text
  that equals the stored text writes nothing.
* A stale save: the target is read again. When its stored text is still the one the editor
  started from (a stage was ticked or a label changed elsewhere), the save is repeated once on
  the new version and the other change is kept. When the text changed elsewhere too, nothing is
  written; the text stays in the editor and the message says `body changed elsewhere; text kept
  here (ctrl-o writes a draft)` (`note` or `description` for the other targets). A rejected
  save (a bound, or `Invalid`) leaves the text in the editor with the reason.
* The target is found again by identity, never by position: a body by the item's id, a
  resource note by the item's id and the resource's id, a stage note by the item's id and the
  stage id, a stage description by `StageKey::Id`. A stage
  description whose stage had no id when the editor opened (`StageKey::Row`) is never saved
  again by itself after a stale save: the text stays, with `the template changed; text kept
  here (ctrl-o writes a draft)`. The same message, with `the template is gone`, when
  `load_workflow` finds no template, and `the stage is gone` when the stage id is no longer
  there. The editor keeps the target, the loaded hash and the loaded text from opening to the
  last reply; a reply marks as saved only the text it carried, so text typed while a save was on
  its way stays unsaved (`●`).
* A change of the target elsewhere never replaces the text; the top border says so.
* `Ctrl-O` writes the text to a draft file in the draft directory and shows its path. Unsaved
  text is never dropped without a word: on Ctrl-C and on SIGINT it is written to a draft file
  and the path is printed after the terminal is restored.
* `:q`, `:wq`, `:x`, `:q!` (vim) or `Esc` (without vim) return to the view the editor was opened
  from.
* **Preview (R11, D34).** The rendered text (`widgets::markdown::render` with
  `Shared::budget`) is in a panel named `Preview`. From 100 columns the editor opens split, the
  text on the left and the preview on the right; `F2` hides or shows the preview, and that
  choice holds for the rest of the run of `noted tui`. Below 100 columns the editor opens on the
  text; `F2` switches the one panel between the text and the preview, and the keys still edit
  the text. A resize across 100 columns shows the split when the choice is "shown", and below
  100 the text again. The same in both vim modes. The preview is rendered off `update`, cached
  by the target, `Buffer::revision`, the width, `Shared::seq` (the index its `noted:` links
  resolve in) and the theme, and follows the text when typing pauses
  (`Msg::RefreshEditorPreview`); a rendering for another target, revision, width, seq or theme
  is never drawn, so a new index or theme renders it again with the text unchanged.

**Keys (v1.2).** `keymap::BINDINGS` holds exactly this table; Help and the command section are
built from it. No key has two actions in one view (a test checks it, §11). "Lists" are Tree,
Todos, Board, Item, Workflows, Search and Sync; in Search only named keys act, since the query
takes every character. The editor's keys are the two tables of "Editor" above, not this one.

A key goes to the first of these that is there, and no further (`app.rs` routing, §5.6):

1. an open prompt or the open command section, which takes every key: in a confirmation `n`
   cancels, and a cancelled prompt carries nothing out;
2. the editor, when it is the view: `:` starts vim's command line, `Ctrl-P` without vim moves
   up a line, digits are counts or text;
3. the current view, by its focused panel: Search takes every printable character into its
   query, `:`, `c`, `T`, `n`, `3` and `4` included, and there `Ctrl-P` opens the command section
   and `F1` Help;
4. the global keys of the table.

So outside text input `:` and `Ctrl-P` open the command section and `3` and `4` change the view,
and `c`, `T` and `n` act only in the views the table names. The command section lists
`app::available`: the actions the view `offers` now, by its focused panel and selection, then
the global ones; `Enter` carries one out by the same `handle` as its key.

| Keys | Where | Action |
|---|---|---|
| `j` `Down`, `k` `Up`, `g` `Home`, `G` `End` | lists | move down, up, to the first and last row (Board: in the column) |
| `Down`, `Up`, `Home`, `End` | Help | scroll a row down, up, to the top, to the end, as in v1.1 |
| `Enter` | lists | open (Workflows: focus the stages) |
| `h` `Left`, `l` `Right` | Tree | collapse, expand |
| | Board | previous, next column (v1.2) |
| `a` | Tree | add a note after this one |
| | Item, Workflows | add a stage |
| `A` | Tree, Item | add a note below this one |
| `t` | Tree, Item | add a todo (asks for a workflow) |
| `T` | Tree, Item | add a todo below this one (v1.2) |
| `r` | Tree, Todos | rename |
| | Item, Workflows | rename the selected stage |
| `e` | Tree, Todos, Board | edit the body |
| | Item | edit the body, the stage text or the resource note, by the focused panel |
| | Workflows | edit the stage description (v1.2) |
| `E` | Tree, Todos, Board, Item | edit in `$EDITOR` |
| `Space` | Tree, Todos, Board | tick the stage, or the next open stage |
| | Item | mark the selected stage done |
| `s` | Todos, Item | choose a stage status |
| `n` | Item, Workflows | choose the stage's needs (v1.2) |
| `c` | Tree, Todos, Board, Item | cancel the todo, or reopen it (asks first; v1.2) |
| `m` | Tree | move to a new parent |
| | Board | move the card to a column (v1.2) |
| `J`, `K` | Tree, Item, Workflows | move one place down, up |
| | Board | move the card one place down, up |
| `H`, `L` | Board | move the card to the previous, next column (v1.2) |
| `<`, `>` | Board | move the column left, right (v1.2) |
| `N` | Board | add a column (v1.2) |
| `D` | Board | remove the column (asks first; v1.2) |
| `C` | Board | the colour of the column's label (v1.2) |
| `I` | Board | set up the board (asks first; v1.2) |
| `U` | Board | undo the last move (v1.2) |
| `d` | Tree, Todos, Item, Workflows | delete the item, stage or resource (asks first) |
| | Sync | drop the parked version (asks first) |
| `o` | Tree, Item | open a resource or link |
| `y` | Tree, Todos, Board, Item | copy a `noted:` link |
| `Tab`, `S-Tab` | Todos | next, previous tab |
| | Item, Workflows | next, previous panel |
| `z` | Todos | change the sort order |
| | Board | show or hide the closed cards of every column (v1.2) |
| `#` | Todos | filter by label |
| | Item, Board | edit the labels |
| `x` | Item | archive the selected link |
| `R` | Sync | restore the parked version |
| `Left`, `Right` | Sync | pan a conflict detail |
| `PgUp`, `PgDn` | Sync, Help | a page |
| `u` | everywhere | sync now |
| `1` `2` `3` `4` | everywhere | Tree, Todos, Board, Workflows (`3`, `4`: v1.2) |
| `/` | everywhere | search |
| `S` | everywhere | the Sync view |
| `?` | everywhere | help (`F1` in Search) |
| `:` `Ctrl-P` | everywhere | the command section (`:` is v1.2; not in Search) |
| `Esc` | everywhere | back |
| `q` | everywhere | quit |

`#` in Item and Board opens a one-line prompt with the labels, space-separated; an empty line
removes them all. It saves the difference with `OpRequest::SetLabels` and the hash of the
version shown (CONF-2).

**Changed:** (UI-6) A confirmation accepts only `y`/`Y` as affirmative; `Enter`, `Esc` and
`n`/`N` cancel. The prompt shows that `Enter` means no.

**Keys (v1.3, D39, D40).** `keymap::BINDINGS` holds the table of v1.2 with exactly the changes
below, and Help and the command section are built from it. "Lists" now are Items, Board, Item,
Workflows and Sync. **One meaning per key in a view, and a key that changes meaning between
views is listed here.** The routing of v1.2 is unchanged (the open prompt or command section,
then the editor, then the view by its focused panel, then the global keys), with `Items` in the
place of `Search`: **when the filter line has the focus it takes every printable character**,
`:`, `?`, `#`, `/`, `[`, `]` and digits included, and there `Ctrl-P` opens the command section
and `F1` Help, as in Search. This is decision 3 of the WP-120 review.

| Keys | Where | v1.3 | Was (v1.2) |
|---|---|---|---|
| `/` | everywhere | go to Items and focus the filter line | opened the Search view |
| `Enter` | filter line | apply, and move the focus to the list | (Search) run |
| `Esc` | filter line | leave the line, keep the filter | (Search) back |
| `Esc` | Items list | clear the filter if it is not the default; otherwise back | back |
| `1` | everywhere | Items (its filter as it was) | Tree |
| `2` | everywhere | Items with the Todos preset (`kind:todo state:open sort:due`) | Todos |
| `3` `4` | everywhere | Board, Workflows | the same |
| `Tab`, `S-Tab` | Items | next, previous panel: filter, list, preview | Todos: next, previous tab |
| `[` `]` | Items | previous, next state: open, active, blocked, done, cancelled, all (round) | unused |
| `f` | Items | kind: any, note, todo | unused |
| | Board | change which label the column is | unused |
| `z` | Items | sort: tree, best match (only with a text), due, updated, title | Todos: due, updated, tree |
| `0` | Items | clear every filter | unused |
| `#` | Items | filter by label (a one-line prompt, labels separated by spaces) | Todos: the same; Tree: unused (v1.2 binds `EditTags` in Item and Board only, `keymap.rs`) |
| `r` | Items | rename the item | Tree, Todos: rename |
| | Board | rename the column's label (asks first) | unused |
| `h` `Left`, `l` `Right`, `J`, `K`, `m` | Items, tree sort | collapse, expand, move up or down, move to a parent | Tree: the same; they act only in the tree sort (`offers`) |
| `s` | Items, on a todo | choose a stage status | Todos: the same |
| `a` `A` `t` `T` `e` `E` `Space` `c` `d` `o` `y` | Items | as in the Tree | the same |
| `Tab`, `S-Tab` | Workflows (Wide) | next, previous panel: Workflows, Stages, Graph, Options | Tab: next tab or section (two panels) |
| `h` `l`, `j` `k` | Workflows, Graph | move between the graph's nodes in layer and row order; the stage list and Options follow | unused there (there was no Graph panel) |
| `Enter` | Workflows, Graph | focus Options, on the selected stage | Workflows: open (`Action::Open`) |
| `j` `k` | Workflows, Options | move over the Needs checklist | unused there (there was no Options panel) |
| `Space` | Workflows, Options | tick or untick the prerequisite: one `OpRequest::EditWorkflow` (`SetNeeds`) with the hash drawn | unused in Workflows |

Everything else of the v1.2 table is unchanged, with "Tree", "Todos" and "Search" in its
**Where** column reading "Items". In Item and Board `#` still edits the labels (the saved
difference carries the hash of the version shown, CONF-2); in Items it filters, and `Help`
says which. The v1.1 keys `1`, `2` and `/` keep working: they land in Items. The keys `[` `]`
`f` `z` `0` are not text outside the filter line; with the line focused they are text.

**Changed (v1.3):** the status glyphs and the rules after the table are unchanged.

* Status glyphs: `○` not started, `◐` in progress, `⊘` blocked, `●` done, `⊖` skipped;
  progress `▰▰▰▱▱`. With `ui.ascii` or `--ascii`: `[ ] [~] [!] [x] [-]` and `###..`.
* The terminal is restored on exit, on panic, on Ctrl-C and on process-directed Unix SIGINT (from
  M12 also on SIGTERM and SIGHUP: §9 "Resources (M12)", "Leaving while git runs").
  The input loop never waits for a snapshot: journal notifications and explicit reloads are
  coalesced on a background store worker. A failed read remains pending for a paced retry,
  including when no further journal notification arrives. Only the read is retried.
* A status line shows the store name, the sync state (`synced`, `3 pending`, `syncing…`,
  `offline`, `2 conflicts`) and the last message. **Changed (v1.2):** it is the last row of
  the frame ("Frame" above).
* Auto-sync (when `remote.auto_sync`): at start, every `interval`, and 10 s after the last local
  change. With `remote.auto_sync = false` in the laptop's `.noted/local.toml`, `u` still runs
  the full pull, merge and push. A failed sync shows `offline` and never blocks editing.
* The body is not edited inside the TUI in v1; one-line prompts cover titles, tags and stage
  names. **Changed (v1.1, D25):** the body is edited in the editor view described above.
  **Changed:** (CONF-2) In Item, `#` edits the item's space-separated tags; an empty line clears
  them. The save uses the version displayed when the prompt opened. In Todos, `#` filters rows.
  **Changed (v1.2):** the editor also edits stage texts, resource notes and workflow stage
  descriptions, and `#` edits labels in Item and Board as the key table says.

**M11: the move outline and the stage graph as a focus (D46, D47;
`ui-rework-2.md` §2.6 and §3.2 have the pictures; the repository bullet of M11 was never built and is
replaced by "Resources (M12)" below).** The routing of "Keys (v1.2)" is
unchanged; the keys below are added to `keymap::BINDINGS` by the package named, and the table
"Keys (v1.3)" is not edited.

* **The move prompt is an outline (D46; WP-155).** `m` in the Items view (`Action::Move`,
  `views/items.rs` line 989; the Item and Board views have no parent prompt, the Board's `m`
  chooses a column) opens a `PromptKind::Choice` as now (`widgets/prompt.rs`), whose rows are
  today the flat list "(root)" and "TITLE (ID)" in index order; nothing of the prompt's
  declaration changes. The view builds one option string per row of the whole tree in outline
  order, except the item and its subtree: "Top level" first, then each row as two columns of
  indent per level up to twelve columns and none beyond, the title cut at 60 characters with
  "…", and the mark " (now)" on the current parent, which is selected when the prompt opens. A
  row at depth seven or more ends with "  in PARENT" (the parent's title, cut at 24); a title
  that another row shares gets its id (` (01JF3Z)`, six characters). Typing filters by the
  prompt's own literal, case-insensitive substring of the row as drawn (`matching`), the rows
  that match keep their indent and an ancestor that does not match is not shown; because the
  match reads the whole row, typing a parent's name lists its deep children. Enter sends the
  same `OpRequest::Move` as now, with the observed index, the item's hash as drawn and
  `Placement::Last(parent)`; Enter on the current parent's row sends nothing and says "already
  under TITLE" (for the top level, "already at the top level"), because `Placement::Last` there
  would be a reorder nobody asked for. `J` and `K` still reorder. The browser's Find field, "Now under"
  and wider view have their form in the filter, the "(now)" mark and the whole list; the
  path line and the browser's script gestures are exempt (a terminal row shows its place by its
  indent).
* **The stage graph is a focus (D47; WP-160).** The Item view's Stages panel keeps every prompt
  and request it has (`edit_stages`, one stage each, each with the item's hash as drawn), and
  gets the graph as a second focus: `Tab` moves the panel's focus between the list and the
  graph, the arrow keys and `hjkl` walk to the nearest node along the edges (`graph_step`,
  moved from `views/workflows.rs` to `widgets/graph.rs` with its tests), and the list's keys
  (add after, rename, remove with its confirmation, the needs picker, move) apply to the
  focused node. The graph is drawn by the rule of §9 "Items" for the preview (WP-152, merged):
  whenever the todo has an edge to draw and the drawing fits the pane's width; the Item view
  already draws it by that rule (`views/item.rs`), so WP-160 changes no drawing rule, and where
  no graph is drawn there is no graph focus and the keys do what they do today; `offers` for the
  new keys is false in compact mode, which keeps v1.2's list. `ops::replace_stages` has no TUI request: each edit here is one
  complete, valid gesture, so there is no draft to save (Q40 lets the owner drop this part
  without changing anything else).
* **Repositories** are "Resources (M12)", below this list.
* **Parity (M11).** The table of `ui-rework-1.md` §10 gets one new gap and closes it in the
  same milestone: **G7**, the command line could not add, rename, remove or move a todo's own
  stages (`noted todo` has `ls`, `set`, `tick`, `cancel`, `reopen`, `needs` and `note`); WP-153
  adds `noted todo stage` (§6). Every other action of M11 is in the browser, the TUI and the
  CLI as `ui-rework-2.md` §6.4 lists (the exemptions are those of D43: dragging, live graphs and
  previews, live filtering and the copy button). G1 to G6 of Q29 stay open.

**Resources (M12): repositories in the TUI (D48, D52, D53; `docs/work/repositories.md` §10; WP-177a
the panel, the two ops and the copy keys, WP-177b the git worker and its keys).** The routing of
"Keys (v1.2)" is unchanged; the keys below are added to `keymap::BINDINGS` by the package named,
which checks them against the existing ones, and the table "Keys (v1.3)" is not edited. In the
Resources panel a repository is a row of three lines, drawn with `widgets::panel::Panel` and the
theme (no new colour, no reversed cell; `ui.ascii` and `NO_COLOR` as for every row):

```
╭ Resources 2 ─────────────────────────────────────────────────────────────╮
│  link   Design notes                                       example.org   │
│  repo   noted source                                       example.org   │
│         git@example.org:team/noted_rs.git  main                          │
│         pin 4f0b6a5 · clone on this device · s checks it                 │
╰──────────────────────────────────────────────────────────────────────────╯
```

The kind word is `repo`; the title is the title, else the host. The third line is **built
without git** (R1): the pin from the item, and `clone on this device` or `no clone on this device ·
c clones it` from `Snapshot.clone_dirs`. After an `s`, `c` or `u` of this session the line shows
the state sentence of `CloneState` instead, with `(checked just now)` until the next reload of the
item (the one reload that the finished job itself asks for does not count, unless it changed the
address, the branch or the pin that the sentence was read for). A stored value that fails its check is drawn as text with `this address fails its check: …`
and no action except `r`, `e` and `d` is offered. The panel's empty line reads `No resources. a
adds a link, g a repository, f attaches a file.` With the panel focused, each key is an entry of
the command section only while its `offers` is true, and each request carries the item's hash as
drawn:

| Key | Does | Request or effect |
|---|---|---|
| `g` | add a repository: prompts for the address (`#BRANCH` allowed; the label says "no password or token in the address"), then the title (empty: none); for an `http://` address the message that reports the add ends with `HTTP_NOTICE` (`r` too) | `OpRequest::AddRepository` |
| `r` | edit the selected repository: the address (with `#BRANCH`, prefilled), then the title | `OpRequest::EditRepository` |
| `c` | clone, or bring an existing clone to the pin (`clone_repository`) | `Effect::Git(GitRequest::Clone)` |
| `u` | update: asks first (`fetch REF and pin its tip? (y)`, because it writes the pin), then `update_repository` | `Effect::Git(GitRequest::Update)` |
| `s` | the state of the clone (`inspect`; local only) | `Effect::Git(GitRequest::Status)` |
| `p` | copy the path of the clone (OSC 52) | `Effect::Copy` |
| `y` | copy the command `noted repo clone ITEM RID`, the way to do the same clone where git may ask for a password | `Effect::Copy` |
| `e`, `d` | edit the note; remove (asks first: `remove repository TITLE? A clone on a device stays there.`), as for any resource | `OpRequest::SetResourceNote`, `OpRequest::RemoveResource` |

`x` (archive) and `o` (open) are not offered on a repository, and `s` means "save a copy" on a
file and "state" on a repository (the panel's `offers` tells them apart, as for `x`). A refused
address or branch is the status line's sentence and the prompt stays open with what was typed; a
stale hash reloads the item and says `changed meanwhile`. **Git while the TUI runs.** There is
one git job at a time (a second press says `git is busy (Esc stops it)`), on the `GitWorker` of
§5.6; the status line shows the cleaned progress (`cloning example.org:team/noted_rs.git:
Receiving objects 41%`); `Esc` with the panel focused cancels it (a prompt, an editor or a pop-up
gets `Esc` first), and the command section has `Stop git` (the key `X`) while a job runs, so it can
be stopped from another view; a stopped clone removes its `.new-` directory and says `stopped; nothing was
kept`. `GitDone` shows the report in the status line and asks for `Effect::Reload` after every
finished `c` or `u`, also one that wrote no pin (the list of clones is read with the snapshot). A
running job and its progress are drawn as a notice and the report with the done marker; a progress
line does not replace another action's error. The sentences are those of `noted repo` (§6), except
that a pin that could not be fetched ends `u pins the tip`; `y` and `p` say what they copied.
**Leaving while git runs:** `q`, `:q`, Ctrl-C, SIGTERM and SIGHUP cancel the job and wait for it
before the process ends (`stopping git` is drawn first where the terminal still lives), so no `git`
and no `.new-` directory is left. When the main loop does not see the signal within a second (a
closed terminal), a signal thread stops git, restores the terminal and exits with 128 plus the
signal; while the terminal is suspended for `$EDITOR` it only stops git, and `noted` waits for the
editor, saves the edit and quits. **Git never asks for a password here:** the child is in batch mode (stdin `/dev/null`,
no prompt, `BatchMode`), so nothing is written to or read from the TUI's terminal; the failure
sentence ends in the command, and `y` copies it (Q46 offers suspending the TUI instead). In the
Items view's preview `links()` lists no repository (it lists things to open, and M12 has no web
address).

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

* **Changed:** SEC-1: no-auth requires a loopback listener and exclusively local Host names,
  including the bind name, public origin and configuration/CLI allowlists. Proxies must preserve
  the external Host; do not forward public traffic to a no-auth service.
* A local-only bind with no `[[users]]` runs without sign-in (actor = the OS user name). The
  first page establishes a random HttpOnly cookie; the form token is derived from it with a
  process-local secret. A fresh browser or a server restart needs a fresh form. These local
  identities are never promoted to password-authenticated sessions. API access without a
  bearer is allowed only on loopback when both users and tokens are empty. A non-loopback
  bind with no `[[users]]` refuses to start. Server configuration is loaded at startup.
  A configured `base_url` must be an HTTPS origin; omitting it permits ordinary local HTTP.
  **Changed:** SEC-2: a non-local listener or Host requires a non-local HTTPS `base_url`.
  Restrict the plain backend to the terminating proxy or a protected network. The browser
  launch and `RunningServer::url` use that HTTPS origin. A sync bearer requires HTTPS except
  on direct HTTP to a loopback IP literal or `localhost` (pinned to loopback, no proxy).
  **Changed:** SEC-1/SEC-2: the configured HTTPS origin uses URL scheme and IDNA
  canonicalization. Its Host matches by effective HTTPS port: an absent port and `:443`
  are equivalent; a non-default port must match. A path other than `/` or credentials,
  query or fragment are invalid in the configured origin.
* Every request passes the Host check: on loopback the names `localhost`, `127.0.0.1`, `[::1]`,
  `*.localhost`; otherwise the bind host, the host of `base_url` and `allow_hosts`. Others get
  403.
* Every response carries `X-Content-Type-Options: nosniff`, `X-Frame-Options: DENY`,
  `Referrer-Policy: same-origin` and `Content-Security-Policy: default-src 'self'` (pages use no
  inline script and no inline style; progress widths are set with `<progress>`).
  **Changed (v1.2):** the policy stays (D35). Label colours come from `/label-colors.css`, the
  stage tracker is SVG styled by classes, and the editor styles itself in a shadow root.
* Sign-in: argon2id check on a blocking thread, at most two at once; unknown names cost the same
  work; ten failures lock a name for 15 minutes; a new session row per sign-in. Sessions last 30
  days and live in memory plus `.noted/sessions.json` (hashes only). Each row is bound to its
  configured credential, so removing the user or changing the hash invalidates it on restart.
  **Changed:** SEC-3: under the session ownership lock, startup prunes expired and unmatched
  sessions and atomically persists the result before serving. A persistence failure prevents
  startup; restoring a previous credential does not revive its removed sessions.
  Accepted PHCs use Argon2id v19 with exactly `m=19456,t=2,p=1`, a valid PHC salt, and a
  32-byte output, as produced by `noted server hash-password`. Startup rejects other work
  factors. Unknown names are checked against a configured PHC at the same cost.
* Only one dashboard at a time owns a store's session file. An advisory lock on
  `.noted/sessions.json.lock` covers the server lifetime. Token admin commands likewise
  lock `CONFIG.lock` across their entire read/modify/save. The lock files persist; closing
  the descriptor or process exit releases ownership. Other store writers need neither lock.
  Logout and expiry end already-open authenticated browser event streams.
* Every POST needs the session's CSRF token (compared in constant time) and must not be
  cross-site (`Sec-Fetch-Site`, when present, is `same-origin` or `none`; `Origin`, when
  present, matches `Host`, effective port and the configured public scheme, HTTP by default;
  at least one of the two is required). Sign-in
  has only the cross-site check.
* Shutdown on SIGINT or SIGTERM: stop accepting, close SSE streams, finish requests for up to
  8 s. A second signal exits at once.

### 10.2 Pages

| Method and path | Purpose |
|---|---|
| `GET /` | redirect to `/board` (v1: `/tree`) |
| `GET /board?tag=&workflow=&q=&parent=` | v1.1: the board, todos as cards in the columns Not started, In progress, Blocked, Done (D24) |
| `GET /tree`, `GET /tree/{id}` | tree browser; the second form shows the subtree of one item |
| `GET /items/{id}` | item page: breadcrumb, stages, rendered body, resources, backlinks, children |
| `POST /items/{id}/advance` | v1.1: mark the first open stage done (the one-tap action of a card or list row) |
| `GET /items/new?parent=&kind=` , `POST /items` | create |
| `GET /items/{id}/edit`, `POST /items/{id}` | edit title, tags, due date, body |
| `POST /items/{id}/move`, `POST /items/{id}/delete` | move, reorder, delete |
| `POST /items/{id}/stages/{sid}` | set a stage status |
| `POST /items/{id}/stages` | add, rename, reorder, remove stages |
| `POST /items/{id}/state` | cancel or reopen |
| `POST /items/{id}/resources`, `POST /items/{id}/resources/{rid}/archive` | add a link; archive it |
| `POST /items/{id}/resources/{rid}`, `POST /items/{id}/resources/{rid}/delete`, `POST /items/{id}/files` | v1.3 (D44, D45): edit a link or a file's title; delete a resource; attach a file (multipart). |
| `POST /items/{id}/repositories`, `POST /items/{id}/repositories/{rid}` | M12 (D48, D53): add and edit a repository (address, branch, title, note); the edit drops the pin when the address or the branch changes; no route writes a pin or runs `git` |
| `GET /items/{id}/move?q=` | M11 (D46): the wider parent browser, a page; `POST /items/{id}/move` is unchanged |
| `GET /items/{id}/workflow`, `POST /items/{id}/workflow`, `POST /items/{id}/workflow/preview` | M11 (D47): a todo's own stages as a graph editor; one save, one hash; the preview writes nothing |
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
  **Changed:** Enhanced stage forms display the comparison returned by the first rejected POST,
  keeping other open forms and their observed hashes intact (UI-1). In v1.2 an explicit
  Apply that is refused again updates this same comparison. Returning to the open forms
  or applying successfully resumes enhanced stage submissions and live refresh. Focus returns
  to the control that opened the comparison, or its replacement after refresh: a checkbox
  remains the same checkbox after it flips, and Advance remains the same action when it names
  the next stage. If the action is gone or disabled, the status message receives focus. Focus
  the user moved elsewhere stays there. A refused write is never resent automatically.
  **Changed:** If the observed item has been deleted, a move answers 409 with the submitted
  destination, action and version and explains that there is no current item (UI-2).
  A delete confirmation also identifies the affected item versions (§5.4). If a child was
  edited or added since the form was shown, the user must see the new state before confirming
  an operation that would delete that child or move it to a different parent.
* Validation errors re-render the form with status 422, the messages and the input.
* Redirects are server-built site-relative paths. `next` on sign-in must be a local path.
* Markdown: `pulldown-cmark` with tables, task lists, strikethrough and footnotes; `noted:` links
  rewritten to `/items/{id}` (class `broken` when unknown); raw HTML passed through `ammonia`
  with its default allowlist; links to archived resources get an "archived copy" link.

**Changed (v1.1, D23, D24):** what the pages show. The routes, the form fields and the 409 and
422 behaviour above are unchanged unless a line here says otherwise.

* **Item reference.** Wherever a page names another item (a parent, a child, a link, a
  backlink, a card, a search hit) it shows the same element: the kind glyph, for a todo its
  state as a badge, the title as a link, and the progress when the item or its subtree has
  stages. Board cards and todo rows use the parent's linked title and one progress bar for
  the todo's own stages; on the board the column supplies the state and every card is a todo.
  No page shows an item id as text.
* **Board** (`/board`). **Replaced in v1.2** by the board of the v1.2 text below; the rule
  that follows is now the *work state* (`work_state`) used for badges. The column of a todo
  follows from its index entry (`TodoSummary` and `Entry::progress`, §5.4), by the first line
  that holds:
  1. **Done**: its derived state is done;
  2. **Blocked**: it is blocked (a blocked stage and none in progress);
  3. **In progress**: it is active (a stage in progress), or at least one of its stages is
     done or skipped, so that ticking the first stage of a todo moves its card;
  4. **Not started**: every other open todo.

  A cancelled todo is on no column; `/todos?view=cancelled` lists them. The rule is one pure
  function of the entry. A column header has the name and the number of cards. Not started,
  In progress and Blocked are ordered by due date (none last), then tree order. Done shows the
  20 most recently changed, then a link to `/todos?view=done` with the full number.
  * A card: the title, the parent's linked title when there is one, the name of the
    current stage, the progress of its own stages, the number of children with their roll-up
    when it has any, the due date (with the word "overdue" when it is past) and the tags.
  * A card that is not done has one button, labelled with the current stage, that posts to
    `/items/{id}/advance`. There is no drag and drop and no stored position (D24).
  * The filters are a tag and a workflow (each a `<select>` of the values in use) and a text;
    `parent` limits the board to the subtree of one item, which the page names with a link
    that clears it.
  * From 900 px the columns are side by side. Below, they are stacked, each a `<details>`
    with its count in the summary; Done is closed at first.
* **`POST /items/{id}/advance`** carries the item's `hash`, sets the first stage that is
  neither done nor skipped to done with `ops::set_stage`, and redirects to the page it was
  sent from (`next`, checked to be a local path as on sign-in, so that the filters of the
  board survive). A stale post answers 409 and shows the todo as it is now
  with a fresh button. A todo without an open stage answers 422.
* **Todos** (`/todos`). One row per todo: state badge, title, parent, current stage, progress,
  due date, tags and the advance button. No stage editor is on this page. The views are pill
  links with their counts; tag and workflow are `<select>`s of the values in use; the sort
  order is a `<select>` with words ("Due date", "Last change", "Tree order").
* **Item page.** (**Changed in v1.2** below: the stages move to the main column, the sidebar
  keeps the attributes.) A header with the breadcrumb, the title, the kind, the state badge and
  "Edit". From 900 px two columns, below that one column in this order:
  1. *stages* (todo only): a compact checklist, see §10.3, headed by "This todo 2/4";
  2. *body*, rendered;
  3. *child items*: the number of children and the roll-up of the subtree ("This subtree"),
     one item reference per child with its due date, a form that adds a child (title, note or
     todo, workflow) without leaving the page, and a link to the board of this subtree when
     there are todos below;
  4. *linked items*: the items this body links to and the items that link here, each an item
     reference, the two groups named;
  5. *resources*, with "Archive" offered only for a link that has no archived copy;
  6. *activity*: the item's event log (who, when, what), newest first, in a closed
     `<details>`;
  7. *attributes*: parent (an item reference, and "Move" in a `<details>`), due date, tags as
     pill links to `/todos?tag=`, workflow, created, last change, cancel or reopen, delete.

  From 900 px the stages and the attributes form the right column (a sidebar) and the rest the
  main column. The tree is no longer drawn beside the item: the breadcrumb, the parent and the
  child items are the way around.
* **Forms.** The workflow is a `<select>` of the store's workflows and is offered only for a
  todo. The due date is `<input type="date">`. A parent is chosen from the items in tree
  order, indented, by title. The body field is at least 16 lines high in a monospace font.
  "Preview" is a second submit button of the edit and the new-item form: it saves nothing and
  shows the form again with the rendered body under it. Every form has "Cancel", a link back.
* **Tree** (`/tree`). A row has the fold marker, the item reference, the due date and the tags.
  The header offers New note and New todo for top-level items.
* **Workflows.** One card per workflow: name, description, its stages in order and the number
  of todos made from it. A new workflow is created from a name; the page derives the slug.
* **Index.** A page handler takes the index from `AppState` and never builds one. The index a
  handler gets contains every change the store had accepted when the request arrived, so the
  page after a redirect shows the write that caused it.

**Changed (v1.2, D27–D31, D35):** routes. The routes above stay, with their fields and
answers, except where this table says otherwise. Every POST is checked by `CsrfForm` as before
(403 cross-site or a wrong token, 401 without a session, 413 over `MAX_FORM_BYTES`, 422 when the
fields do not fit); the table gives the other answers. "Redirect" is 303 to a server-built path.

| Method and path | Fields | Answers |
|---|---|---|
| `GET /` | | redirect to `/board`, as in v1.1 |
| `GET /board` | query `tag`, `workflow`, `q`, `parent`; after a move `moved`, `hash`, `from`, `was` | 200: the board (below) |
| `POST /items/{id}/card` | `hash` (of the card shown), `config` (of the `noted.toml` whose columns were shown), `column` (a column label; empty = Unsorted), `slot` (`top`, `end`, `before`, `after`, `rank`), `anchor` (a card id, for `before` and `after`), `rank` (a `PosKey`, empty = none, for `rank`), `next` (a local path, default `/board`) | `ops::move_card` with these values and the index and seq of `AppState::index_at_head` (§5.4: the card or `noted.toml` changed, or the anchor left the column's open half, is 409; a closed card changes its column only and its `slot` is not used). Redirect to `next` with `moved`, `hash` (the hash the move returned), `from` and `was` added; with `Accept: application/json` 200 and `board::CardAnswer` `{hash, column, from, was}` (`column` and `from` null for Unsorted, `was` the old rank or null). 404 unknown item; 409 stale; 422 a note, not a column (`NotAColumn`), a bad slot, anchor or rank. 409 and 422 show the board as it is now with the reason (JSON callers get the same page and status) |
| `POST /board/init` | `hash` (of the `noted.toml` shown) | `ops::board_init` with that hash, redirect to `/board`. 409 when `noted.toml` is not at `hash`, or the store kept changing while the op planned (§5.4 "Bulk ops"); nothing is written |
| `POST /board/columns` | `hash` (of `noted.toml`), `action` (`add`, `left`, `right`, `remove`), `column` | `ops::set_columns`: `add` appends the label, `left`/`right` move it one place, `remove` takes it off the board (the label stays on the items). Redirect to `/board`. 409 stale `noted.toml`; 422 a bad name, a repeated column, more than `MAX_BOARD_COLUMNS`, an unknown column |
| `GET /labels` | | 200: the label list and the New label form |
| `POST /labels` | `hash` (of `noted.toml`), `name`, `color`, `description` | `ops::define_label` for a name that has no definition yet. Redirect to `/labels/{name}`. 409 stale; 422 a bad name, colour or description, more than `MAX_LABELS`, a name already defined. Both show the form again with the input |
| `GET /labels/{name}` | | 200 for a defined label, one that an item carries, or a board column; 404 otherwise, a bad name included |
| `POST /labels/{name}` | `hash`, `action` (`save`, `rename`, `delete`), `color` and `description` (`save`), `name` (`rename`: the new name) | `save`: `define_label` keeps or creates the definition, redirect to `/labels/{name}`; `rename`: `ops::rename_label`, redirect to `/labels/{new}`; `delete`: `ops::delete_label`, redirect to `/labels`. 409 only when `hash` is not the hash of `noted.toml` now (the marker shown is stale) or when the op gives `Stale` after `MAX_PLAN_ATTEMPTS` plans; a carrier added or changed during the call is taken by the op's next plan and the route redirects as on success; 422 a bad colour or name, `LabelExists`. 409 and 422 show the page again with the submitted input (colour, description, new name) and the reason; 404 an unknown label |
| `GET /label-colors.css` | | 200 `text/css; charset=utf-8`, the body of `labels::label_css`, ETag the content hash, `Cache-Control: no-cache`; 304 when `If-None-Match` matches |
| `POST /items/{id}/labels` | `hash`, repeated `add`, repeated `remove`, `next` | `ops::set_labels`. Redirect to `next`, default the item. 409 stale, 422 a bad name: the item page with the reason and the input |
| `GET /items/{id}` | query `stage` (v1.2: a stage id) | 200; the entry of that stage is open (below) |
| `POST /items/{id}/stages` | v1.2: `action` also `needs` with repeated `need` (stage ids); `text` of `note` may have several lines, with `escaped_text` as `escaped_body` (below) | as before; the redirect goes to `/items/{id}?stage={sid}#stage-{sid}`. A `needs` that closes a cycle is 422 with the stages of the cycle (`StageCycle`); a `note` form that is stale or invalid comes back as the stage text page |
| `POST /items/{id}/stages/{sid}` | as before | as before; v1.2: a status other than `not_started` for a waiting stage is 422, "waits for A and B" (`Waiting`) |
| `POST /items/{id}/advance` | as before | as before; 422 also when every unfinished stage waits |
| `GET /items/{id}/stages/{sid}/text` | | 200: the stage text page; 404 unknown item or stage |
| `GET /items/{id}/resources/{rid}/note` | | 200: the resource note page; 404 unknown item or resource |
| `POST /items/{id}/resources/{rid}/note` | `hash`, `text`, `escaped_text` | `ops::set_resource_note` (empty text removes the note). Redirect to `/items/{id}#resource-{rid}`. 409 stale: the page with the typed text next to the current note; 422 too long |
| `POST /items/{id}/resources/{rid}` | `hash`, `url` (a link only), `title` | v1.3. `ops::edit_resource`. Redirect to `/items/{id}#resource-{rid}`. Changing the address of an archived link removes its archived copy (§5.4), and the Edit pop-over says so before it is saved. 409 stale and 422 (not an `http(s)` address, a `url` for a file, an empty title for a file, a title of more than `MAX_TITLE_CHARS` characters or with a line break): the item page again with that resource's Edit pop-over open, the typed values and `data-unsaved` |
| `POST /items/{id}/resources/{rid}/delete` | `hash` | v1.3. `ops::remove_resource`. Redirect to `/items/{id}#resources`. 409 stale: the item page again with that resource's Delete pop-over open and "the item changed; look again and delete". The pop-over's text says, for a file, "The file stays in the store" |
| `POST /items/{id}/files` | `multipart/form-data`: `csrf`, `hash`, `title` (optional), then `file` | v1.3. §5.6 "Upload": `ops::seal_file`, then `ops::attach_file` with `hash`. 303 to `/items/{id}#resource-{rid}`. 409 stale: the page again with the Attach pop-over open, the typed title, `data-unsaved` and "choose the file again" (the bytes are stored; the second try finds them); 413 too large: the same, "larger than 64 MiB"; 422 no file or empty file; 503 busy; 400 a field after the file |
| `POST /preview` | query `item` (optional), `body`, `escaped_body` | 200 `text/html; charset=utf-8`, `Cache-Control: no-store`: the fragment `render_markdown` makes of `body` with `page_budget()`, its `noted:` links resolved against the index and, with `item`, that item's archived resources; no page frame. 422 a bad `\0` escape, with the reason as a fragment. An unknown `item` renders as if none was given |
| `POST /workflows/{slug}` | v1.2: repeated `stage_id`, parallel to `stage_name` | check the submitted workflow hash first. Preserve ids and needs using the row rules below; a stage whose row is gone is removed from every `needs` |
| `POST /workflows/{slug}/stages` | `hash`, `action` (`needs`, `up`, `down`), `stage` (0-based), repeated `need` (0-based) | `ops::edit_workflow`. Redirect to `/workflows/{slug}#stage-{n}`. 409 stale, 422 a cycle or more than `MAX_STAGE_NEEDS`, with the workflow page and the reason |

**Resources (v1.3, D43 to D45).** The item page's Resources panel (`ui-rework-1.md` §4.2, built
by WP-135b for links, on the rows that WP-135 leaves room in, and by WP-147 for files) lists one
card per resource (`id="resource-{rid}"`)
and is always drawn, so that its two add buttons are always there. A card shows, from the left:
a kind word (`Link` or `File`), the name (a link's title or host; a file's title, else the name
in its description), muted under it for a link the host and for a file the type and size
(`PDF · 2.4 MB`, from the description; "not here yet" when the blob or the description is
missing; under `blobs = "lazy"` *Open* of a file whose bytes are missing fetches them, as it does
for an archived copy, `pages/blobs.rs`), the note rendered as Markdown, and the buttons **side by side in one row**: for a
link *Open* (the address, `rel="noopener noreferrer"`, in a new tab), *Archive* or *Archived
copy*, *Note*, *Edit*, *Delete*; for a file *Open* (`/blobs/{sha256}`; the browser shows or
downloads it by §8), *Download* (the same address with the `download` attribute), *Note*,
*Edit*, *Delete*. *Edit* and *Delete* are pop-overs (`data-pop`, the helper `layout::pop`),
**each with its own form and its own `hash`**, so that a pop-over works without a script and a
409 draws the page with that pop-over open. *Edit* holds the address (links only) and the title
and, for a link that has an archived copy, the sentence "Changing the address removes the
archived copy." *Delete* holds one sentence ("Remove this link?" or "Remove this file? The
file stays in the store.") and a button. Under the cards two more pop-overs: *Add link* (the
form of v1.1) and *Attach file*, a form with `method="post"`, `enctype="multipart/form-data"`
and the fields in this order: hidden `csrf`, hidden `hash`, `title` (optional, "Name; empty:
the file's name"), `<input type="file" name="file" required>`, and the hint "Up to 64 MiB". The
order is the contract (D45): a browser sends the fields in document order. **Hooks (D41's
list gains two):** `data-file` on a file's card (its value the hash), `data-upload` on the
Attach form. A script finds markup only by them; the first cut has none for uploads (no
progress bar), and the form is complete without one. Safari and Firefox are the owner's
check (Q13) for the file input and the pop-overs.

The query fields `tag` of `/board` and `/todos` keep their name, so v1.1 links still work; the
pages call them "Label". The item form keeps its field `tags`, labelled "Labels".

**Changed (v1.2):** what the pages show. The v1.1 text above holds where this says nothing.

* **Labels (D27).** A label is drawn as a pill: `layout::label_pill`, a link to
  `/labels/NAME` with the class `label` and, when the label is defined with a colour, `l-NAME`
  (a label without a colour is neutral, §5.6 `label_pill`). The name is
  always the text of the pill. `/label-colors.css` gives each `l-NAME` its colour as background
  and `Color::ink` as text colour, so the text has a contrast of at least 4.5:1 in both themes;
  `css/labels.css` gives every pill a 1 px edge in `--label-edge` (light `rgb(0 0 0 / 0.2)`,
  dark `rgb(255 255 255 / 0.25)`), so that a pale label on a light page and a dark one on a dark
  page keep their outline. A label that is not defined is drawn with `--card`, `--fg` and
  `--line`. Pills replace the tag text of v1.1 on cards, rows, the tree, search hits and the
  item page.
* **Label pages.** `/labels` lists every defined label and every label an item carries, by
  name: the pill, the description, the number of items and of todos that carry it (a link to
  its page), and "Board column" when it is one. Under the list, "New label": name, colour
  (`<input type="color">`, first `#ededed`) and description. `/labels/NAME` shows the pill and
  the description, a form for colour and description ("Save"; for a label without a definition
  it reads "Define"), "Rename" and "Delete" each in a `<details>` that says what it does
  ("Renames it in 12 items and on the board", "Removes it from 12 items and from the board; the
  items stay"), then links to the board and the todos filtered by it, then the items that carry
  it as item references in tree order.
* **Board (D28, D31)** (`/board`). The columns of `Index::board` with the `[board] columns` of
  the config: Unsorted first, drawn only when it holds a card, open or closed, then the columns
  in order, each headed by its label pill and its number of open cards. Each half of a column
  (below) draws its first `BOARD_COLUMN_CARDS` cards and then "N more", a link to the label's
  page; in Unsorted, which has no label, "N more" is plain text. A column's pill links to its label's page, which exists
  for every column, also one whose label is neither defined nor carried.
  * Above the columns: the filters of v1.1 (Label, Workflow, text, `parent`) and "Columns", a
    `<details>` with one line per column ("←", "→", "Remove") and "Add column": a label name
    with a `<datalist>` of the labels in use and defined.
  * With no columns the page says "This board has no columns yet" and offers "Set up the
    board" (`POST /board/init` with the hash of the `noted.toml` shown), which says what it
    does: "Adds the columns todo, doing, blocked
    and done and puts each todo in the column of its state." With columns and a todo in
    Unsorted that is not cancelled the same button reads "Place unsorted todos by their
    state".
  * A card: the title, the parent's linked title, the work state badge (`state_badge`) unless
    Not started, the name of `Todo::next_stage` or "waiting for A, B" when every open stage
    waits, the progress of its own stages, the number of children with their roll-up, the due
    date ("overdue" when past) and its labels other than the column's. A card has no stage
    button.
  * **Closed cards (Q9).** A column's card list (`data-column`) holds its open cards. After it,
    when the column has closed cards, comes the closed half: a `<details data-closed>`, closed
    when the page is drawn, whose `<summary>` is a rule with "Closed (N)", and in it the
    closed cards in the order of `Column::closed`. A closed card is drawn as an open one with
    its badge, "Done" or "Cancelled" (`state_badge`, text, never a colour alone), and a muted
    title. It works without JavaScript; `board.js` keeps open what the user opened (§10.3).
  * **Move to.** Every card has "Move to", a `<details>` with one submit button per other
    column (Unsorted included) and, on an open card, "Up" and "Down" in its own column (a
    closed card has neither, and no card is placed next to a closed one). They post the card
    form:
    `slot=top` to another column, `before` or `after` the neighbour for Up and Down, with the
    card's `hash`, the `config` hash of the `noted.toml` the page was drawn from and the page
    as `next`. This is the way without JavaScript and on a phone.
  * **Undo.** After a move the board shows "Moved TITLE to COLUMN" with "Undo", a form that
    posts the card back: `column` = `from`, `slot=rank`, `rank` = `was`, `hash` = the hash the
    move returned, `config` = the hash of the `noted.toml` the page was drawn from, and `next`
    without the four move fields. The hash comes from the redirect
    (`hash`) or, with JavaScript, from `CardAnswer.hash`, and never from the index: so when
    anything changed the card after the move (another device moved it again), Undo is a 409 and
    writes nothing. The message and its form are shown when `moved` names a card on the board
    whose current hash is `hash`. On a mismatch, the four redirect fields do not identify the
    historical destination: the native page says "TITLE has changed since the move" (the id
    if the item is gone), without Undo. An enhanced message that already knows the destination
    may keep "Moved TITLE to COLUMN; it has changed since". A reload of the same address
    checks the receipt again. Undo restores the
    column the card was drawn in and its rank (`Rank(None)` included); a second column label
    that the card carried before the move (D21) is not restored. Without JavaScript the
    move's redirect carries `moved`, `hash`, `from` and `was`; with it, `board.js` builds the
    same message from `CardAnswer` (§10.3), and a live refresh of the board keeps the message
    and its hash.
  * The order within a column is the rank (D31); the page says nothing else about it. Due dates
    no longer order the columns.
  * From 900 px the columns are side by side, each 272 px wide, in a region that scrolls
    sideways when they do not fit; the page itself does not. Below 900 px they are stacked, each
    a `<details>` with its pill and count in the summary, open unless it has no open card.
* **Item page (v1.2, D29, D30, D33, D38).** The header is as in v1.1 with the labels as pills after
  the state badge. The main column, top to bottom:
  1. *body*, rendered (fenced code highlighted, §5.7), with "Edit";
  2. *stages* (todo only), a section headed "Stages" with "This todo 2/4" and its progress bar:
     * the **tracker**, when any stage has an effective need or the todo has a tracker link:
       resolve `tracker_links(ctx.index, &item.id)` once and pass the bounded result and
       optional layout to `pages::graph::tracker`. Draw the SVG left to right. A stage node
       is a rounded box with the stage's status glyph and name (cut at 24 characters with `…`; the full name in its
       `<title>`), and is a link to `/items/{id}?stage={sid}#stage-{sid}`. A prerequisite edge is a path
       from a need to the stage that needs it, through its bends, ending in an arrow. The
       classes of the nodes and edges give the colours (`s-done`, `s-in-progress`, …, `waiting`,
       `current` for `next_stage`); the status is also in the glyph. The SVG has no `style`
       attribute and no script; its marker ids carry the item id. Each node is 200 × 36 px with
       48 px between layers and 16 px between rows, and the SVG is drawn at that size in a
       region that scrolls sideways when it is wider than the column (§10.3). Edges set aside
       to break a cycle are not drawn; under the tracker, muted: "Cycle: A needs C" (§4.3);
       D38 relation arrows use a distinct stroke pattern. A link node is a native SVG
       `<a href="/items/ID">` with visible `Parent:` or `Child:`, title cut to fit, work-state
       words and `done/total`. Give it a keyboard-accessible name including the relation,
       uncut title, state and progress; keep the SVG links exposed to assistive technology.
       `Here` is unlinked. `+N more children` is an ordinary link to `/items/{id}#child-items`.
       Below the SVG, include the same named item and overflow links in a wrapping HTML list;
       on an over-bound layout omit the SVG and keep the explanation, link list and stage
       entries. All destinations work with scripts disabled and at 320 px;
     * the **stage entries**, in the stages' order, each a `<details id="stage-{sid}">`. Its
       summary is one line: the stage checkbox of v1.1, the name, the status badge when the
       status is neither `not_started` nor `done`, and, muted, "waiting for A, B" when it waits
       (its checkbox is then disabled and says so) or else the first line of its note. Open,
       it shows the note rendered (highlighted), "Needs: A, B", "Edit text" (a link to the stage
       text page) and "Options" (v1.1's status, rename, up, down, remove, and v1.2 "Needs": one
       checkbox per other stage). At first the entry of `next_stage` is open, or the one the
       query `stage` names, and the others are closed. "Add stage" follows the last entry;
  3. *child items*, as v1.1; `id="child-items"` on the existing `data-child-items` region;
  4. *linked items*, as v1.1;
  5. *resources*, one card per resource (`id="resource-{rid}"`), the full width of the column:
     the title (or the URL) as a link to the URL, under it the host, muted; the note rendered
     as Markdown; then the archive state: "Archived copy" (a link to `/blobs/{sha256}`), the
     date of `archived_at`, size and media type from the blob, or "Not archived" with
     "Archive"; and "Edit note". Nothing is loaded from the resource's site: no favicon, no
     preview image. "Add link" follows the last card;
  6. *activity*: the timeline (below), open.

  The page makes one `RenderCtx` (the index of `AppState`, the item's resources, one
  `page_budget()`) and renders with it, in this order, the body, the stages section (it passes
  the same `RenderCtx` to `stage_controls`) and the resource notes; a stage text's `noted:`
  link is known or broken by that index. The comparison page of a refused stage change (v1.1,
  moved to `pages/stages.rs`) does the same for the current version it shows.

  The sidebar (from 900 px, §10.3) holds the attributes and nothing else: the state badge with
  "Cancel" or "Reopen"; "Labels": the pills, each with a remove button (`POST
  /items/{id}/labels`, `remove`), and "Add label", an input with a `<datalist>` of the labels in
  use and defined (`add`); due date; workflow; parent with "Move"; created; last change;
  "Delete". Below 900 px the sidebar comes after the body.
* **Stage text and resource note pages.** `GET /items/{id}/stages/{sid}/text` shows the item's
  title, the stage's name, status and needs, and a form with the item's `hash`, `action=note`,
  `stage` and `text` as an editor field (`layout::editor_field`, 8 rows, preview against this
  item), "Save" and "Cancel" (back to the entry). The resource note page is the same for a
  resource (`hash`, `text`). A 409 shows the typed text in the form and the current text
  beside it, as the body form does; a 422 shows the reason. An empty text removes the note.
  A note that holds NUL is shown and sent as the body is (§4.2 rule 2, DATA-2): `\0` and `\\`
  in the field, `escaped_text=true` in the form, decoded by the body's codec
  (`layout::submitted_text`, §5.6), so a save never stores U+FFFD for a NUL; the preview is
  HTML, whose parser drops a literal NUL, and shows U+FFFD for it (§11 "Browser"; UI3-2). A
  browser save of a changed note stores LF line breaks, as for the body. Both pages set
  `Layout::editor`.
* **Activity timeline** (`pages::activity::timeline`). The caller supplies one `now` in the server zone;
  the timeline uses its date for headings and its zone for every event's date and clock time.
  The item's events, newest first, under
  day headings ("Today", "Yesterday", "Monday 14 December 2026", in the server's time zone). An
  event is a row on a vertical line: an icon (a glyph, `aria-hidden`), the actor in bold, one
  sentence, and the time (`<time datetime>`, `10:02`). The sentence names what changed and
  links to it:

  | `type` | Sentence |
  |---|---|
  | `created` | created this note, or created this todo |
  | `stage` | started STAGE, marked STAGE done, marked STAGE blocked, skipped STAGE, reset STAGE (by `to`); STAGE links to its entry, or reads "a removed stage" |
  | `state` | finished the todo, cancelled the todo, reopened the todo (by `from` and `to`) |
  | `moved` | moved it under PARENT (an item reference), or to the top level |
  | `archived` | archived RESOURCE (a link to its card) |
  | `comment` | commented, with the text below as plain text |
  | `labels` | added A and B, removed C (pills by `layout::label_pill` with the definitions `timeline` is given, so a label's colour is the page's) |

  Events of the same actor and the same `type`, next to each other in the log and on the same
  day, are folded into the first of them: its sentence ends "and N more", and a `<details>`
  below it lists the others. A stage crossing from unfinished to done or skipped can explain
  an open → done state event ("marked Send welcome mail done, which finished the todo"); the
  reverse crossing can explain done → open. For the same actor, instant and direction, fold a
  stage and its compatible state when the state immediately follows the stage in the original
  log. Also fold a reordered or nonadjacent pair if the original log has exactly one eligible
  stage and exactly one eligible state for that actor, instant and direction. Otherwise leave
  unpaired records visible without attributing a consequence. Cancellation and reopening from
  cancellation are never attributed to a stage. Unknown types are skipped, as in §4.6.
* **Workflows.** The page of a workflow keeps its form (name, description, a row per stage) with
  the row's id hidden; each stage description is an editor field (8 rows, no preview). If any
  description contains NUL, the form sends `escaped_text=true` and escapes the workflow
  description and every stage description with `layout::escape_nuls`. On submit, all those
  fields use `layout::submitted_text` with that flag; when absent, backslashes are literal.
  A rejected form keeps the typed fields and their submitted escape mode. Under
  each row of an existing stage: "Needs" (one checkbox per other stage, "Save needs") and "Up"
  and "Down", posted to `POST /workflows/{slug}/stages`. The list of workflows shows per stage
  its needs, muted, after its name ("← A, B").
  A v1.1 submission may omit `stage_id` when the observed template has no ids. If any stage
  has an id, every submitted row (including the blank add row) has one `stage_id`, one
  `stage_name` and one `stage_description`. Missing or extra fields are 422. A nonempty id
  names one observed stage, at most once, independent of its submitted order. A blank id at
  an observed id-less row keeps that row's absent id and its needs. An explicit blank id on
  a new row gets a fresh id in an id-bearing workflow. A blank id cannot silently replace an
  omitted id at its old row: remove the old row explicitly or append the new row. A refused
  form preserves the submitted field vectors, even when incomplete: retry never guesses ids.
  As in v1.1, `GET /workflows?slug=SLUG` without a name redirects to `/workflows/SLUG`
  for any valid slug. If the template is absent, that URL returns the New workflow form
  (200, empty observed hash) without writing. Of two forms that observed absence, only the
  first can create; the other keeps its draft and empty version on 409, including on retry.
  Deleting the target of a held stage action or item label form makes its observed hash stale:
  409 keeps the target, version and submitted fields, even without a current item or template.
  A carrier-only label that disappears with no change to the marker remains an unknown label:
  a held rename returns 404 with its submitted destination and version, without defining it.
* **Todos, tree, search.** Labels are pills. The filter of `/todos` is called "Label". A todo
  row keeps its advance button, labelled with `next_stage`; when every open stage waits there
  is no button and the row says "waiting".
* **Preview.** "Preview" stays a second submit button of the item's edit and new forms, as in
  v1.1. The stage text, resource note and workflow forms have no such button. With JavaScript
  the live preview of §10.3 shows the rendering while the text is typed.

**Changed (v1.3, D39–D42): routes.** The routes above stay with their fields and answers unless
this table says otherwise. Every POST is checked by `CsrfForm` as before, and the two fragment
answers (`peek`, `preview`) need a session (401 without one) and a same-origin request and
carry `Cache-Control: no-store`.

| Method and path | Fields | Answers |
|---|---|---|
| `GET /items` | query `q`, `kind` (`note`, `todo`), `state` (`open`, `active`, `blocked`, `done`, `cancelled`, `all`), `label` (repeated), `workflow`, `due` (`overdue`, `week`, `dated`, `none`), `sort` (`tree`, `best`, `due`, `updated`, `title`), `root` (an item id), `open` (an item id: the preview pane) | 200: the Items page (below). The filter is `ItemFilter::from_query` of the query: an unknown key, value or label is dropped, never a 422, and the page is drawn for what is left. A `root` or `open` that names no item gives the page and the line "No such item", never a 404 |
| `GET /items/{id}/peek` | | 200 `text/html; charset=utf-8`: the fragment of the preview pane (below), rendered with `page_budget()`. 404 an unknown item, with a fragment that says so |
| `GET /tree`, `GET /tree/{id}`, `GET /todos`, `GET /search` | the old query | 302 to a server-built `/items` address made by `ItemFilter::to_query` (rules below); no page |
| `POST /board/columns` | `hash` (of `noted.toml`), `action`, `column`, and by action `to`, `new`, `anchor` | `ops::set_columns` with `Expect::Hash(hash)`, except `rename`. Actions: `add` (append `column`), `left`, `right`, `remove` as in v1.2; **new** `change` (the column `column` becomes the label `to`, or the label named in `new` when the picker's "Create label" was used, in the same place; exactly one of `to` and `new` is set, and each is a single value, never repeated; a label without a definition is allowed, one that is already a column is 422), `move` (the column goes before the column `anchor`, at the end when `anchor` is empty; `Unsorted` is no column and cannot be named) and `rename` (`ops::rename_label(column, to, hash)`: the label is renamed on every item and on the board; 422 `LabelExists`). Redirect to `/board`. 409 a stale `noted.toml`; 422 a bad name, a repeated column, more than `MAX_BOARD_COLUMNS`, an unknown column, or neither of `to` and `new` (or both) for `change`, or a missing `to` for `rename`. Both show the board as it is now with the reason and the menu of that column open with the typed values (`data-protect-open`) |
| `POST /items/{id}/labels` | `hash`, repeated `add`, repeated `remove`, `next`; **new:** repeated `label` (the set ticked in a picker), repeated `was` (the set the picker showed), `new` (one label name typed in "New label", or empty) | `ops::set_labels`. The names added are `add`, the names of `label` that are not in `was`, and `new`; the names removed are `remove` and the names of `was` that are not in `label`. A form with no `label`, `was` or `new` is v1.2's. A name both added and removed is 422. Redirect to `next`, default the item. 409 stale, 422 a bad name: the item page with the reason, the input, and the Labels panel open |
| `POST /workflows/{slug}/preview` | the fields of `POST /workflows/{slug}` below, `hash` included and not checked | 200 `text/html; charset=utf-8`: the graph fragment (`dag::svg`, `editable` true, with the line "Cycle: A needs C" under it when the draft has one) of the stages in the draft's order and with the draft's needs. **Writes nothing**: no op is called and nothing is read from the store but the index for `noted:` links. A draft that would not save because of a cycle is still drawn; 422 only for a field that cannot be read (a bad `\0` escape), with the reason as a fragment. The slug may be one that does not exist yet |
| `POST /workflows/{slug}` | v1.3: `stage_key` (parallel to `stage_name`), `needs_present` (`1`), repeated `need` | **one write, `ops::save_workflow` with `Expect::Hash(hash)`** (D42). Every row has a `stage_key` that is unique in the form: the stage's id when it has one, else a key the page made (`row-N`, `new-N`); the add row has the key `new`. Each `need` is `KEY:KEY2`, meaning the row `KEY` needs the row `KEY2`. With `needs_present` the form carries every need, and a row without a `need` has none; without it the needs stay as they are (v1.2). A `need` with an unknown key, the same key on both sides or a repeat, or more than `MAX_STAGE_NEEDS` for a row, is 422; a `need` that names a row with an empty name (ignored, as the row is) is dropped; a cycle is 422 with the stages of the cycle (`StageCycle`). 409 and 422 draw the form again with the typed fields, needs and order, and `data-unsaved` |
| `POST /workflows/{slug}/stages` | as in v1.2 | as in v1.2; since v1.3 it is the no-script path of the row buttons (D42) |

The redirects (302; every other query key is dropped; a value the old page did not know is
dropped as it did; the address is always `to_query` of the mapped filter, so it is canonical):

* `/tree` → `/items`; `/tree/{id}` → `/items?root={id}` (the id as written, even when it names
  no item).
* `/todos?view=V&tag=T&workflow=W&q=Q&sort=S` → `kind=todo`, `state=V` (default `open`; the
  views are `active`, `blocked`, `open`, `done`, `cancelled`, `all`), `label=T`, `workflow=W`,
  `q=Q`, `sort=S` (default `due`; `due`, `updated`, `tree`), so `/todos` is
  `/items?kind=todo&state=open&sort=due`.
* `/search?q=Q` → `/items?q=Q&sort=best`: the order of the old page is kept.
* `POST` to these four addresses is 405, as it was. A request without a session is sent to
  the login with `next` set to the address as written, as the pages were, and after the login
  the redirect answers. Nothing links to them any more except a v1.1 or v1.2 bookmark, and the
  login's default destination `/tree` (Q21).
* **Links the server writes.** The links, cancel paths and redirects that v1.2 wrote to
  `/tree`, `/tree/{id}` or `/todos` are written as `/items` addresses by the package that owns
  the file (PLAN.md, M10): the breadcrumb's "Tree" is "Items", "Browse subtree" is "Open in
  Items" (`/items?root=ID`), "Back to tree" is "Back to Items", and the redirect after a
  delete and a cancelled new item go to `/items`. A link that is not changed yet still works
  through the redirect. The login's default destination stays `/tree` (it answers with the
  redirect: one more hop, no behaviour to test); a `next` that a client sends is kept as sent.

**Changed (v1.3, D39–D42): what the pages show.** The text above holds where this says nothing.
Every page has the frame and the common parts of §10.3, and every action keeps its form post.

* **Frame (D39).** One header bar: "noted" with the store's name, the navigation (Board, Items,
  Workflows, Labels, and Sync when the store has a remote) with the current entry marked, a
  search field (a `GET /items` form with one field `q`; it is the whole of "search" in the bar,
  Q19), the "New item" button, and the signed-in name as a pop-over whose panel holds "Sign
  out" (a `POST /logout` form). "Todos", "Tree" and "Search" are no entries any more: `Tab::Items`
  marks Items for `/items`, and the pages that the three old addresses led to are Items.
  Compact (under 900 px) is v1.2's frame: the header with "More" (Workflows, Labels, Sync and
  Sign out) and the bottom bar, which is Board, Items and New, Items standing for Todos, Tree
  and Search; it has no search field (Items has its own).
* **Board (D40, D41).**
  * **Filters.** One row: the Label filter (a picker, `tag`), the Workflow filter (a picker),
    the text field `q`, and a chip "In: TITLE ✕" while `parent` limits the board. It is a `GET
    /board` form with the fields of v1.2 (`tag`, `workflow`, `q`, `parent`) and a button without a
    script. Each picker is a pop-over (`layout::pop`, wrapped in `data-protect-focus` so that a
    live refresh leaves it open while the focus is in it) whose panel is a `layout::picker` of
    radios named `tag` or `workflow`, with "Any" (the value `""`) first and the summary "Label:
    hpc" or "Label: Any". With a script a choice applies at once (`board.js` submits the form on
    the change of such a radio: `layout::picker` gives its boxes no `data-autosubmit`, which
    `core.js` reads from the changed control). The row of pills of v1.1 and v1.2 is gone.
  * **Columns.** Each column header shows, in this order, a drag handle (`data-column-handle`,
    for a column other than Unsorted), the label's pill, the number of open cards and a menu.
    The `<summary>` of the column holds only the label's name and the number: a `summary` is a
    button to assistive technology and holds nothing to press. The handle and the pill as a link
    to `/labels/NAME` are drawn in a `div.column-tools` that follows the summary, which the
    desktop layout sets over the header (in the compact layout it is hidden, and "Colour and
    description…" of the menu is the way to the label's page). The menu (`data-column-menu`, on the element that holds the menu and not on the pop-over inside it; the
    pop-over is a `<details class="pop">` and is the one that is also `data-protect-open`). The menu
    of a column holds, each a form with the `hash` of the `noted.toml` the page showed: **Label**
    (a picker with one choice and, for a name that has no match, "Create label NAME"; Save =
    `change`; the chosen label is posted as `to`, and a name typed for "Create label" is posted
    in a field of its own, `new`, never as a second `to`), **Rename label…** (a text field, the count "3 items carry it", [Rename]
    [Cancel] = `rename`), **Colour and description…** (a link to `/labels/NAME`), **Move left**
    and **Move right** (`left`, `right`) and **Remove column** (asks inside the panel: "The
    label and its items stay", [Remove] [Cancel] = `remove`). The menu of Unsorted holds only
    "Place unsorted todos by their state…" with the number of todos and [Place] [Cancel]
    (`POST /board/init`). After the last column a dashed "Add column" (`data-add-column`, on the element that holds it and not on the pop-over inside it) opens
    the same panel with a picker of the labels that are not columns, [Add] [Cancel] (`add`). A
    board with no columns keeps "Set up the board" of v1.2. The Columns box of v1.2 (its
    `<details>`, its one form per column and the loose "Place unsorted todos" button) is gone.
  * **Drag.** The handle of a column is draggable where the pointer is fine (`board.js`): a drop
    between two headers posts `action=move` with `column` and `anchor` (the next column's label,
    empty at the end), the `hash` of the `noted.toml` the page showed and nothing else; with the
    handle focused `←` and `→` post `left` and `right`. A card drag is v1.2's, with the same fields
    as the native card form (`hash`, `config`, `column`, `slot`, `anchor`, `next`). Without a
    script the menu's buttons do it.
  * **Width.** The columns share the width, each at least 264 px and at most 380 px, and scroll
    sideways inside the board region with their header row in view when they do not fit. Compact
    is v1.2's stacked `<details>`.
  * **Undo (D40).** After a move the page shows a **toast** (`data-toast`, inside the element `data-move-message` that holds it):
    "Moved TITLE to COLUMN" (the title cut at 40 characters) with "Undo" (the v1.2 form, the same
    fields) and "✕". It is fixed at the bottom left, out of the flow, so nothing moves; its
    region exists empty from the load as `role="status"`, and the text is put into it when a
    card moves. It stays 10 seconds; the time stops while the pointer is over it or the focus is
    in it and starts again when they leave; with `prefers-reduced-motion` it vanishes without a
    fade. `U` (a plain `u`, outside a field: not with Shift or Caps Lock, not with Ctrl, Alt or
    Meta) presses Undo. The element that holds the toast follows the board, outside every region
    that a live refresh replaces, so the toast is the first stop in the tab order after the
    board. "Undo" and "✕" keep their width (no line break inside a button). A reload of `/board?moved=ID&hash=H&from=COL&was=RANK`
    checks the receipt as in v1.2. **Without JavaScript** the same address is the whole of it:
    the server draws the toast from the four values, the browser scrolls to `#card-ID`, a CSS
    animation hides the toast after 10 seconds, and "TITLE has changed since the move" has no
    Undo, as in v1.2. With JavaScript, closing or timing out the toast removes the four values
    from the address (`history.replaceState`), so a reload does not draw it again, and a live
    refresh keeps it and its hash as v1.2 does. A 409 or 422 of a move, an Undo or a column
    edit, and the "changed elsewhere" notice of a live refresh, use the same toast box without
    Undo.
* **Item page (D29, D30, D33, D38; v1.3).**
  * **Layout.** Header: breadcrumb, title, "Edit" (primary, the editor page) and "⋯" (a pop-over
    with "Delete…", which asks inside the panel; `POST /items/{id}/delete` as before). From 900
    px the main column and the **side column** (`aside`, `data-side`) side by side; the main
    column holds the rendered body, the stages section, the child items, the linked items, the
    resources and the activity, in the v1.2 order.
  * **Side column.** Rows of "label, value, ✎": **State**, **Labels**, **Due** and **Parent**
    are pop-overs; **Workflow**, **Progress**, **Created**, **Updated** and "Linked here" are
    plain values, and "Browse subtree" is "Open in Items" (`/items?root=ID`). **Each pop-over is
    one native form with the item's `hash`, so each change has its own version, its own 409
    and its own write:** State (`POST /items/{id}/state`, cancel or reopen, with a one-line
    confirmation), Labels (the picker of §10.3 with `POST /items/{id}/labels`: `label`, `was`,
    `new`), Due (`POST /items/{id}` with `intent=due` and `due`, v1.2's due form; [Save] [Clear]
    [Cancel]; "Clear" posts `clear=1` and wins over a typed date) and Parent (`POST /items/{id}/move` with `action=to` and `parent`, as in v1.2,
    with the tree of "Parent tree" below (M11, D46), which leaves out the item and its
    descendants; the row also has "↑" and "↓", the `up` and `down` actions with their
    `neighbour`). A refused form (409, 422) draws the page
    with that row's panel open, the typed values and `data-unsaved`; the others stay closed. A
    live refresh keeps an open panel (`data-protect-open`) and replaces the rest
    (`data-item-values`, kept).
  * **Stage entries and the tracker** keep their markup, hooks and rules of v1.2. The options
    of an open stage are a grid (status, name and needs side by side; the buttons in one row);
    the tracker's lines are drawn by `dag::paths` (§10.3 "Connectors"); `pages::graph::tracker`
    keeps its signature and `data-tracker`.
  * The page's body, stage texts and resource notes are rendered by one `RenderCtx` as in v1.2,
    and a NUL looks the same here as in the editor's preview (UI3-3: both call
    `render_markdown` with the text the codec of §4.2 gives).
* **Items (D40)** (`/items`).
  * **The bar.** The title "Items" and "New item" (the same menu of v1.2, note or todo). One row
    of filters: a search field (`q`), Kind, State, Label (a picker, several), Due and Sort (each
    a `<select>`, the values above in words: "Overdue", "This week", "Has a date", "No date";
    "Tree order", "Best match", "Due date", "Last change", "Title"). Presets (links: All, Open
    todos, Blocked, Overdue, Done: `ItemFilter::preset`), chips for what is set, each with ✕,
    and "Clear all". It is a `GET /items` form (`data-filter`) with an "Apply" button without a
    script; with a script it applies 250 ms after the last change, and the list is replaced
    (the live region `data-live="items"`, `data-items`). **There is no Workflow control:**
    `workflow` is a filter of the address only (the redirect of `/todos?workflow=W`, a link, the
    TUI's `workflow:SLUG`), drawn as the chip "Workflow: NAME ✕" while it is set (the slug as
    written when no workflow has it, and then the list is empty). The chip holds a hidden field
    `workflow` in the form, so that changing another filter keeps it; its ✕ is a link to the same
    query without it, and "Clear all" drops it too.
  * **The list.** The rows of `Index::items(filter, today, MAX_ITEM_ROWS)`. Under `sort=tree`:
    the tree with fold markers (`data-tree-node`, kept, folds remembered in `localStorage` as
    in v1.1) and, for a filter, the matches with their ancestors (muted) and the branches that
    hold a match open; under another sort: a flat list, each row with its parent's title.
    Columns on a grid: the item reference (glyph, badge and title), progress, due date, labels;
    in a flat list also the "Next stage" button of v1.1's Todos (`data-advance-form`, kept) as
    the last column. A lost item is drawn after the others under "Lost and found". The line
    above the list says "12 of 31 items" and, when `truncated`, "first 2000; narrow the filter".
    From 1280 px the labels sit in their own column; below, under the title.
  * **Preview pane** (from 1280 px, needs a script; Q16). A click on a row's empty part selects
    it and puts `GET /items/{id}/peek` in the pane (`data-peek`) and `open=ID` in the address
    (`history.replaceState`); the title stays a link. The fragment: the labels as pills, the
    state badge, due date and progress, the body rendered, the stages as a list with their
    glyphs, and "Open". `/items?open=ID` opens the pane with that item on a load. The pane is
    never the way to an action: every action is on the item page.
  * `/` (outside a field) focuses the search field.
* **Editor pages (D35, v1.3).** `GET /items/{id}/edit` and `GET /items/new` are one page that is
  as tall as the window from 900 px: a bar of 48 px (back link and breadcrumb, "● unsaved",
  the three switches, **Save** and **Cancel** side by side), then the panes down to the bottom
  edge, each scrolling by itself, the window not at all: **text | preview | details** from 1280
  px. The details column is as wide as the item page's side column (`--side`, §10.3: 300 px,
  340 px from 1280, 360 px from 1920) and holds the form fields: **Title** (a text field),
  **Kind** and **Workflow**, **Labels** (the field `tags`), **Due** (`due`, a date field) and
  **Parent** (`parent`), in the order of the item page's side column. **Kind and Workflow are
  create-only** (`ItemForm.kind` and `workflow` are "Create only" in v1.2, and no op changes
  either of an item that exists): on `/items/new` they are controls (a radio pair; a `<select>`
  for a todo only); on `/items/{id}/edit` they are plain values, with no input and no name, as
  the item page shows them. **Parent is the tree of "Parent tree" below (M11, D46):** a row with the parent's own title on
  at most two lines (the path in its `title`) and a "Choose…" pop-over of the details column whose radios are named `parent`;
  they are posted with or without a script, and no other control of the page posts `parent`.
  **Labels is the one script-only, unnamed picker:** with a script its summary is the pills and
  its picker (§10.3 "Picker", kind `Into`) writes into the value of the `tags` text field;
  without a script the text field is the control. With a script the field stays in the form and
  is the only thing posted for the labels, but is not shown (the `hidden` attribute); the summary
  is drawn from the picker's rows, which the server draws (a label's pill as the item page draws
  it), and follows every change of the field (a tick, Cancel, typing): a word that no row has
  shows as typed, and no label shows as "None". The picker's own inputs carry no `name`, so the
  only fields that are posted are the ones listed next. The page is **one form with one `hash`** (the
  item's), with the fields `title`, `tags`, `due`, `parent`, `kind`, `workflow`, `body`,
  `escaped_body`, `hash` and `intent`; no field is added or renamed (`kind` and `workflow` are
  posted by the create page only).
  **The save is one write.** On an edit page the title, labels, due date and body are applied to
  the stored item as v1.2 applied them (`patch`), and then:
  * **`parent` absent, or equal to the item's parent** (an empty value is the root): the save is
    `ops::update_item(ItemPatch)` with `Expect::Hash(hash)`, as in v1.2 (`ItemPatch` has no
    parent, and none is added).
  * **`parent` differs:** the save is **one** `ops::save_edited_item(store, id,
    &edited.to_bytes(), hash, actor)` with `hash` the form's, where `edited` is the stored item
    with the same title, labels, due date and body applied and `parent` set. The op checks the
    item against `hash`, checks the parent against the live index, and writes the item, the
    `moved` event and, if the labels changed, the `labels` event in one batch, with the new
    parent and its ancestors as dependencies of that batch: never two writes, and a stale save
    writes nothing. No op is added and `ItemPatch` is not changed. The edit page's Parent tree
    keeps the item's present parent ticked (an unknown one as the row "Unavailable parent (ID)")
    and leaves out the item and its descendants (`parent_tree` with `exclude`), so a save that
    does not touch it posts the present parent and is no move.
  * **The item's place among its new siblings.** `save_edited_item` calls `prepare` with no
    placement window and never computes a `position`: `edited` carries the `position` key the
    item had, so the item keeps that key, byte for byte, under the new parent (`ops.rs`,
    `save_edited_item`: `prepare(..., None)`; `move_item` is the op that calls `gap(...)`). Its
    place is where `(position, id)` sorts it among the new siblings, the order the index uses:
    first, in the middle or last, by chance of the old key. It is not "last", which is what
    `ops::move_item` with `Placement::Last` gives and what the item page's Parent row uses.
    That is the rule, and not a defect to hide: whoever wants a place on purpose uses the item
    page's Parent row and its `↑` and `↓`.
  * **Refusals.** The item's hash not being the form's is `StoreError::Stale`: **409**. A parent
    that is the item or one of its descendants (`OpError::Cycle`), a parent that is not an item
    (`OpError::NotFound`), a field that is not valid (`OpError::Invalid`, `StoreError::TooLarge`)
    and a stage rule of §4.3 "The lock" (`OpError::Waiting`, `StageCycle`: the edit page changes
    no stage, so only a stored todo that already breaks it can cause one) are **422**. Both 409
    and 422 draw the editor again with every typed field, `data-unsaved` and nothing written
    (`Issue::op`); every other store error is a `PageError`, as for any save.
  The byte rules of §10.3 "Bytes" apply to the body as before, and a save that changes only
  the title, labels, due date or parent keeps the body's CR LF, lone CR, final newline and NUL
  as v1.2 did (`lf`/`submitted_text`). A 409 shows the form again with the typed text and the
  current version beside it; a 422 shows the reason; both set `data-unsaved`. From 900 to 1279 px
  the details column is a "Details" button in the bar and a drawer over the preview; below 900
  px the page is v1.2's (one column, the pane tabs **Write** and **Read**).
* **Workflows (D42).** The list is a table (name, slug, stages with their needs, "Used by N
  todos", "Edit") and a "New workflow" button. `GET /workflows/{slug}` is **one form** with one
  `hash` (empty for a new workflow): the name and the description, and for each stage a card
  with `stage_id`, `stage_key`, `stage_name`, the needs as tick boxes (`need`; one box per
  other stage, never collapsed), "↑", "↓" and "✕" and `stage_description` as an editor field
  (collapsed to its first line, shown as plain words without Markdown marks, with the live
  preview of §10.3 beside it when open; 8 rows). The preview is beside the text wherever the
  card can hold two halves (900 to 1279 px, where the stages are one column, and from 1920 px);
  from 1280 to 1919 px the stage list is 9 parts of 20 and the preview is under the text. The
  workflow's own description is a plain text box (a one-line caption that the list and the TUI
  show as it is): no editor, no preview. A blank add row follows the last card (key `new`).
  From 1280 px the stages are on the left and the **graph** (`data-dag`, drawn by `dag::svg` of
  the draft) on the right, sticky and as tall as the window; the script draws the picture up to
  1.5 times its own size where the column has room, and shrinks it to the column where it has
  not; under 1280 px the graph is above the stages. From 1920 px the name and the description
  use the width of the form. **Save** posts the whole form; **Cancel** goes back.
  * **With a script** the graph is the way to edit: pressing a node's port (`data-dag-port`)
    and releasing on another node makes that node need the first (a drop that would close a
    cycle is refused before it is drawn); a click on an edge (`data-dag-edge`) then Delete or
    its ✕ removes it; "Add stage" or a release on empty space adds a stage (that needs the one
    dragged from, its name focused); a node (`data-dag-node`) is focusable and Enter selects
    its card. Each gesture, and "↑", "↓" and "✕", **edit the draft** (the form's own fields:
    `stage_key` rows, `need` ticks, order) and redraw the graph through `POST
    /workflows/{slug}/preview`; none of them writes. The page is `data-draft`: no refresh
    replaces it. A stale or invalid save keeps the draft. `:w` in a description saves the form,
    `:q` leaves when the whole form is clean (the graph counts) and `:q!` leaves anyway.
    When a redraw fails (the network, a 5xx) the draft stays, the toast says "The graph was not
    updated", and the old picture is **out of date**: the script sets `aria-busy="true"` on the
    picture's region, the page dims it and says so above it, and until a redraw succeeds none of
    its lines can be chosen and no drag starts from its ports. The next change redraws, and a
    success removes the mark.
  * **Without a script** "↑", "↓" and "✕" are forms of their own (`POST
    /workflows/{slug}/stages`, each with the `hash` shown), the need boxes are part of the main
    form, and the graph is the server's picture at the time of the page. **One exception:** the
    page drawn again after a refused save (409, 422) shows the typed draft, whose rows are not
    the stored ones in number or order and whose `hash` is not the current one, so a row button
    that posted on its own would act on another stage than the one shown and drop the typed
    text. That page draws no row forms and its row buttons stay hidden (with a script they edit
    the draft as everywhere); a reader without a script removes a stage by emptying its name,
    ticks needs, saves, and moves a row on the page that the save or the "Reload workflow" link
    gives. (A move on the refused page itself would be a new field of the main form, which this
    version does not add.)
  * The old page's per-row "Save needs" button and its separate needs form are gone.
  * **Slug.** `show`, `save`, `POST /workflows/{slug}/stages` and `POST
    /workflows/{slug}/preview` all check the slug as a workflow's (`DocPath::workflow`) and
    answer **400** for one that cannot be; a slug that is valid but has no workflow yet is fine
    (a new workflow's page previews before its first save).
  * **Size of a post.** A save or a preview holds at most `GRAPH_MAX_NODES` (200) stage rows,
    not counting the blank add row (key `new`, no name): a card offers a chip for every other
    row, so a page drawn from a post grows with the square of its rows. More is **422** before
    anything is built from the form, and before its `hash` is looked at: a save answers a plain
    page with the reason and a "Reload workflow" link, and does not draw the form again, so a
    post that big does not keep its typed text (a page never posts that many rows for a
    workflow of up to 200 stages); a preview answers the reason as a fragment. A stored
    workflow with more stages is still shown and its "↑", "↓" and "✕" still work (they post no
    draft), but a save of its form is refused. A need is checked per stage by the op
    (`MAX_STAGE_NEEDS`) and costs no more than the form's size.
* **Other pages.** Labels (`/labels`) is the table component full width (pill, description,
  colour, counts, "Edit"); "New label" is a pop-over beside the heading. `/labels/NAME` is two
  columns from 1280 px: its forms on the left, the items that carry it (the Items list for
  `label=NAME`) on the right. Sync: status on the left, conflicts on the right, "Restore" and
  "Drop" side by side. The stage text and resource note pages are the editor page's layout
  without the details column. Login and the error pages are a centred card, as now.
* **Preview and pane names (UI3-4).** The pane tabs of the editor field below 900 px are
  **Write** and **Read**; the switch stays "Preview", and v1.1's second submit button
  "Preview" is the no-script path, as before.

**Parent tree, the stage page (M11, D46, D47; `ui-rework-2.md` §2 and §3 have the wireframes) and
repositories (M12, D48, D53; `docs/work/repositories.md` §11).**

* **Parent tree (D46).** One function, `parent_tree(&ParentTree) -> Html`
  (`ParentTree { index, name, chosen, exclude, query, place }`, pure given an `Index`; `place` is
  `Place::{Item, Editor, New, Wide}`, which page it is drawn in, and decides the sentence for rows
  that are left out), draws the
  component in three places and one page. (1) The item page's Parent pop-over (side column; in
  the flow below 1280 px, from 1280 px an overlay of up to `min(30rem, 40vw)` that lies over the
  main column at the right edge of the side column, with the shadow and border of the M10
  overlays, so that nothing of the main column moves; where it does not fit under the pencil it
  takes the top of the window; the overlay is `parents.css` with CSS anchor positioning inside
  an `@supports` rule, and a browser without it keeps the panel in the column, in the flow, as
  below 1280 px): the Find field, the lines "Now under" and "Chosen", the tree,
  the link "Wider view" (`GET /items/{id}/move`), [Cancel] and [Move] (`action=to`). The tree's
  list scrolls inside the panel (`max-height` of `min(20rem, 40vh)`, `min(22rem, 40vh)` from
  1280 px), never the page, so that [Move] and [Cancel] stay in view while the panel is open,
  and the panel opens with the chosen row aligned to a row boundary. (2) The editor page's
  Parent field: a row with the parent's own title on at most two lines (cut with "…"; its `title`
  is the path of the "Chosen" line, with the `title` of that line as given below) and a "Choose…" pop-over with the same tree and no "Wider view" (the page
  may hold unsaved text), its radios posted with the page's one form; the pop-over stays in its
  column. (3) The new-item page's Parent field, as (2) with no item to leave out and no "now";
  the `parent` of the address is chosen and its path open. (4) The wider view, a page in the
  main column with the same markup and no "Wider view" link, whose Find field is a `GET` form
  (`?q=`) that makes the server draw the matching rows with their ancestors, all open; it posts
  to `POST /items/{id}/move`. From 900 px it is two columns: the tree on the left (as wide as
  the main column allows, up to 64rem) and a panel on the right, `position: sticky`, with
  "Moving TITLE", the Find form, "Now under", "Chosen" and the buttons [Move] and "Back to
  item" (`div.ptree-panel`; the list and the sentences of the tree are one `div.ptree-body`);
  below 900 px it is one column and the buttons come after the tree. (A breakpoint of 1100 px
  was asked for and is not used: D39 allows 900, 1280 and 1920 px only, and the panel fits
  beside the tree from 900 px with a width of 15 to 22rem.) Without a script the panel is the
  server's drawing. The markup is nested lists:
  `div[data-tree]` holds a `ul`; a row is `li[data-tree-item=ID]` with a radio `name=parent`
  (`value` the id; the first row, "Top level", has the value `""`) and its label; a branch is a
  `details` whose `summary` is the row, closed unless it is on the path to the chosen row or
  holds a match. Rows: the title (**one line in the three small places, cut with "…"; two
  lines at most in the wider view**; the whole title is its `title` attribute), a mark for a
  todo, the number of items below a closed branch and the word "now" on the current parent (both
  stay on the first line, right-aligned, and never wrap), and from depth seven (a root is at
  depth 0) a second line "in PARENT" (the parent's title, one line, cut). **A row is
  highlighted over its whole width**, from the left edge of the list to the right (the
  "N below" inside), when it is ticked and when it is hovered (the `--selected` and `--hover`
  colours of `base.css`); the focus ring stays on the row. The fold triangle is part of the
  first line of its row, centred with the radio (a glyph of about 1rem, 44 px only under a
  coarse pointer) and turns when the branch is open; a leaf keeps the same indent, so the
  titles of one level line up. **The markup stops nesting at 32 levels**
  (`NEST` in `parent_tree.rs`): a row at depth 32 or deeper is a row of the list of the deepest
  branch, in outline order, with its "in PARENT" line, so that every row at any stored depth is
  a real `label` with its radio (a browser's parser flattens markup nested past 512 elements,
  about 165 levels of this tree, and a flattened label cannot be ticked); every row below the
  top carries the id of the row above it as `data-tree-parent`, which the script follows, never
  the elements around a row. The server walks the tree with an explicit stack and one pass over
  the outline, so a chain of any length (tested at 5,000) is drawn without recursion; when the
  path to the chosen row is longer than `MAX_ITEM_ROWS` the rows nearest to the chosen row are
  kept, and the chosen row itself always is. The item itself is a dimmed row "this item" with no radio, and the line
  "and N below it" in place of its subtree. An item that is lost (its parent is gone, or it is in a parent cycle: `Index::lost`) is drawn after the roots under a dim row "Lost and found" (a heading: no radio, no triangle) with its subtree, at the depth of a root, and **can be chosen as a parent like any other row** (its row has a radio that can be ticked, as `parent_entries` listed it; `ops::move_item` still refuses a parent whose own chain ends in a gone parent or runs in a cycle (`check_parent`: `NotFound` or `Cycle`), so a Move to a lost item is a 422 that keeps the row ticked and writes nothing, as before) and as the Items view draws it (§10.2 "Items": after the others under "Lost and found"); the TUI outline gets the same rows from `Index::items` (`ItemRow::lost`). At most `MAX_ITEM_ROWS` rows are
  drawn (the path to the current parent first, then tree order); when rows are left out the
  panel says, by page, because Find searches only the rows that were drawn and only the item
  page has the wider view: on the item page "Showing 2000 of N items. Find the rest in the wider
  view."; on the editor page "Showing 2000 of N items. Use the item page to move it under an
  item that is not listed."; on the new-item page "Showing 2000 of N items. Create it, then use
  Move on its page to put it under an item that is not listed."; on the wider view "Showing 2000
  of N items. Search by title above to find the rest." and, when a search matches more than
  fit, "Showing R rows for M matches. Type more of the title to narrow them." **States:** no other item: "Top level" and the dimmed row, with the sentence
  "There is no other item to move this under" and [Move] disabled; a current parent that is
  gone: the line "Unavailable parent (ID)" and no row marked "now" (the sentence the present
  tests read); a search with no match: "No item has that in its title". **Script (a gesture,
  nothing else):** the Find field (`data-tree-search`, `hidden` until the script runs) filters
  case-insensitively by the title, a row stays when it or a row below it matches and the
  branches with a match open; `data-tree-count` reads "n of N"; `data-tree-chosen` is rewritten
  with the path of the ticked radio (each ancestor cut at 28 characters, the last segment
  whole, and no more than the last four segments, with "…" in front when ancestors are left
  out or the row above is not among the rows that were drawn: the server draws "Now under" and
  "Chosen" the same way). **"Now under" and "Chosen" are one line each**, in the pop-over, the
  editor and the new-item page, cut at the front so that the end of the path stays in view (the
  `title` of the text is not the whole path: it holds the same last four segments, each title
  whole and none cut at 28 characters, with "…" in front when ancestors are left out, which
  keeps the line bounded for a chain of any depth), and "Chosen" is `hidden` while it equals "Now under"
  (nothing chosen yet: only "Now under" shows; the script shows it again at the first tick that
  differs); a search closes again the branches that an earlier, wider search
  opened and that no longer hold a match, and keeps the ones that were open before it began;
  the chosen row is scrolled into view when the panel opens; Esc in the field clears it
  and does nothing else. [Cancel] restores only what the pop-over changed: the checked radio,
  the Find text and the folds; Esc and a click outside only close. **Without a script:** the
  native triangles, radios and Move work, and the wider view's `?q=` searches. **A stale save
  (409)** draws the item page again with the Parent pop-over open, `data-unsaved`, the chosen
  radio ticked with its path open, the plain sentence and the current version beside it, as now;
  **422** (a made-up post that names a descendant, or a parent that is gone) keeps the pop-over
  open with the sentence and the choice ticked while its row is offered; nothing is written in
  either. The fallback page of a move of an item that is gone draws the same tree.
  **A Move to the parent the item already has** (the pop-over and the wider view post
  `action=to` with the parent unchanged) writes nothing and returns to the item page as after a
  move: the handler checks the version first (a stale form is a 409 as before), then compares
  the posted parent with the parent of the item it has read, with no second read; the page has
  no way to carry a notice, so there is none. Without this check `Placement::Last` would have
  rewritten the item and sent it to the end of its siblings. The editor's save with its parent
  unchanged goes through `update_item` and never changes the item's place among its siblings;
  the new-item page has no stored place and creates the item last under the parent it names,
  as every create does.
* **The stage page (D47).** `GET /items/{id}/workflow` is a page in the main column: the heading
  "Stages of TITLE" with "Back to item", the line "Started from workflow NAME. These stages
  belong to this todo; the workflow is not changed." (`data-origin`; for a todo with no
  workflow, "These stages belong to this todo."), then the editor of D42: the graph (`data-dag`, with each node's
  status as the item page's graph draws it, read-only) beside the cards of the stages (name,
  needs options, up, down, remove, "Add stage"), the list "What saving does" (`data-effects`,
  rewritten by the preview), the box `drop` where a stage with a status other than
  `not_started` or with a note goes ("Drop STAGE, which has a note"; native `required` while it
  is shown), [Save stages] and [Cancel] (a link to the item). The form is one `form[data-draft]`
  with the item's `hash`, one `was` per stage id that was drawn, and the field names of the
  workflow editor that `js/dag.js` binds (`stage_key`, `stage_name`, `need`, `needs_present`,
  `add_stage`, `remove_need`, `action`); it has no description field. **A blank name removes the
  stage:** a card whose name is empty (typed so, or stored so) is a stage that saving removes; a
  stored one carries the line "This stage has no name: type one, or saving removes it", "What
  saving does" and the box `drop` call it "the stage with no name", and "Nothing is removed" is
  said only when no stage is left out; a stored need on a stage that is no longer in the list is
  not drawn, and "What saving does" says in one line per stage that saving drops it. **States:** a todo with one
  stage: the stage's "✕" is disabled and the server answers `LastStage` as 422 "a todo needs at
  least one stage"; a note: 404 with the sentence "only a todo has stages"; stale (409): the
  page again with the typed draft, the current status of every kept stage, the current hash
  beside it, `data-unsaved`, a stage that exists in the item and not in `was` put back as a card
  marked "added elsewhere", a kept card whose name, needs or place differ from the item now
  marked "In the item now: named X · needs A, B · place n" (the differing parts only; the sentence
  says how many cards are marked and that saving again writes the draft over them) and a stage
  in `was` that is gone left out and named in the sentence; refused (422): the op's sentence in plain words with the draft kept, a stage named as "Stage N (NAME)" by its card number and never by the op's `todo.stages[N]`, and `aria-invalid` on the field of that card that it names; `drop` carries stage ids only, and a form that no page of ours drew (a `stage_key` that two cards share, a `need` that names a key no card has) is 422 with the draft drawn again, as on the Workflows page ("repeated stage key", "unknown stage key in need"); at `GRAPH_MAX_NODES` (200) stages the page draws no blank card and "Add stage" is off with the reason beside the cards, a post that names more than 200 stages (a row with no name is a stage that goes and does not count, so a script that takes one away and adds one still saves; a script can still add more) is 422 with the form drawn again and every typed text in it (the needs as hidden fields, no graph) and a post of more than 400 rows (`2 * GRAPH_MAX_NODES`, the rows with no name included) is 422 with a plain page and no form, and a todo that already holds more has no form, only the sentence that points to `noted todo stage`; no script: the
  workflow editor's no-script form (each action posts the form and the server draws it again),
  Save the last button. **Reached from** the item page's Stages section (a "Stages" header line
  with the origin, "Started from workflow NAME" or, for a todo with no workflow, "Own stages",
  and the button "Edit stages"), the editor page's details column (a row "Stages
  — N stages" with the link "Edit stages", for a todo that exists) and the new-item page (a second
  submit button "Create and edit stages" posting `then=stages`, for a todo; the workflow select
  stays and gets a last choice "None, my own stages" (value `-`, which is no slug, so it cannot
  clash with one; the server maps it to `own_stages`, D47, Q42); every todo has a stage, D6). The item page's per-stage
  forms (`stages::stage_controls`) stay as they are.
* **Repositories (M12, D48, D53; WP-178; replaces the M11 bullet, which was not built).**
  **What the server knows:** what is stored, the address, the branch or tag, the pin, the title
  and the note. **It runs no `git`, contacts no address and cannot see a clone** (`noted-server`
  does not depend on `noted-git`): whether a clone exists on any device, where, at which commit and
  whether it is clean are facts of a device that no store holds (R2, R6). The card says it in one
  sentence, always: `Clones are made on a device with noted; this page cannot see them.`
  The item page's Resources section gets the third button "Add repository" beside "Add link" and
  "Attach file": a pop-over from `pages::layout::pop` with its own form (`POST
  /items/{id}/repositories`) that carries the item's `hash`: Address (required, `name=address`; a
  `#BRANCH` is allowed; the hint "Do not put a password or a token in the address" stands under
  it, and a second line "an http address is not encrypted: use https if the host has it"), Branch or tag (`name=branch`, optional), Title and Note. A repository card (`data-repo`)
  shows: the label "Repository"; the title (else the host and path of the address); the address as
  text (with `HTTP_NOTICE` as one more line when the address is `http`; no new hook);
  `branch main` or `default branch`; `pinned 4f0b6a5` (the whole id in a `title` attribute,
  in `data-pin`) or `not pinned yet`; **the command that makes a clone**, `code[data-clone="noted"]`:
  `noted repo clone ITEMID RID` (`Repository::clone_command()`, the full item id); under a
  `<details>` "Without noted", `code[data-clone="git"]`, `Repository::git_command()` (every value
  in single quotes, `'` written `'\''`, §5.4); a Copy button for each (`data-copy="noted"` or
  `"git"`, a script gesture that copies the text of the `[data-clone]` of the same `[data-repo]` and
  says so in the toast, absent without the script: the text is selectable); the note; and Edit and
  Delete (pop-overs with their own forms: Edit has the fields of Add and says "Changing the
  address or the branch removes the pin."; Delete's confirmation says "Remove this repository from
  the item? A clone on a device stays there."). **No Open** (M12 has no web address, Q48), no
  Archive, no download. A card whose stored address, branch or pin fails its check (a hand edit or a
  merge: `clone_command()` is `None`) is drawn with the value as text, the sentence "this address
  fails its check" with the reason, no `code[data-clone]`, no Copy, and Edit and Delete as usual: a
  command is never built from a value that failed. A 409 or 422 draws the item page again with the
  pop-over open, the typed text and `data-unsaved`; every action is a form and works without a
  script. A `#` in the address together with a different filled `branch` is 422 `two branches
  given`. **No route writes a pin**, and the page renders its Markdown within one
  `render::page_budget()`. The browser lists an item's resources only on the item page (the Items
  peek shows none), so no other page changes.

### 10.3 Layout and mobile rules

* Mobile-first CSS. Below 900 px: one column, a top bar with the page title and a bottom tab bar
  (Tree, Todos, Search, Sync or Workflows, Add). From 900 px: the tree in a sidebar, the item
  beside it.
  **Changed (v1.1, D23):** the frame. A header carries the name "noted" with the store name
  and, from 900 px, the navigation (Board, Todos, Tree, Search, Workflows, and Sync when the
  store has a remote) with the current entry marked, a "New item" button, the user name and
  "Sign out". Below 900 px the navigation is the bottom tab bar (Board, Todos, Tree, Search,
  New) and the header keeps Workflows, Sync and "Sign out" in a "More" `<details>`. The page
  title is the `<h1>` of the content. The content is at most 1100 px wide and centred; the
  board may use the full width. From 900 px the item page has two columns (§10.2); no page
  draws the tree in a sidebar.
* **Changed (v1.1, D23):** the look is the Ticket Tracker's.
  * The tokens `--bg`, `--fg`, `--muted`, `--card`, `--line`, `--accent`, `--accent-fg`,
    `--ok`, `--warn`, `--bad`, `--info` and `--radius` (8 px), with its light and dark values
    (the table below). The text is `system-ui` at 15 px with a line height of 1.5.

    | Token | Light | Dark | Token | Light | Dark |
    |---|---|---|---|---|---|
    | `--bg` | `#f6f7f9` | `#14171c` | `--accent-fg` | `#fff` | `#0b1526` |
    | `--fg` | `#1d2330` | `#e8ebf0` | `--ok` | `#1d7a46` | `#5ad38a` |
    | `--muted` | `#5d6675` | `#a3abb8` | `--warn` | `#9a5b00` | `#f0b35a` |
    | `--card` | `#fff` | `#1d2129` | `--bad` | `#b3261e` | `#ff7b72` |
    | `--line` | `#dfe3ea` | `#2f3540` | `--info` | `#2a5d9f` | `#8ab4f8` |
    | `--accent` | `#1f5fbf` | `#6ea8ff` | | | |

  * The components, each one class that every page uses: `card` (a bordered, rounded block on
    `--card`), `badge` (a pill with a glyph and a word), `btn` with `secondary`, `danger` and
    `small`, `filters` (pill links, the current one marked), `values` (a `<dl>` of attribute
    names and values), `msgbox`, `errors` and `flash`, tables with a muted header row, and the
    progress bar (a styled `<progress>`, 8 px high, filled with `--ok`).
  * A status is shown as a badge with its glyph and its words, never as the stored
    identifier: `○ Not started`, `◐ In progress`, `⊘ Blocked`, `● Done`, `⊖ Skipped`; for a
    todo `Not started`, `In progress`, `Blocked`, `Done`, `Cancelled`, by the rule of the
    board (§10.2). The colour (`--muted`,
    `--info`, `--bad`, `--ok`, `--warn`) repeats what the glyph and the words say.
    A due date is overdue when it is before today in the server’s time zone.
  * The stylesheet is written as `assets/css/base.css` (tokens, frame, components, forms),
    `board.css`, `item.css`, `tree.css` and `pages.css`, and served as the one
    `/static/app.css`, the files joined in this order.
* `<meta name="viewport" content="width=device-width, initial-scale=1">`. No horizontal scroll
  at 320 px width. Touch targets at least 44 × 44 CSS px. No action is reachable only by hover.
  Inputs use a font size of at least 16 px (so iOS does not zoom).
  **Changed:** At 320 px, a wide Markdown table may scroll sideways inside its own keyboard-
  focusable region. A visible hint explains how to reach later columns; the surrounding prose
  and page fit the viewport, and links keep their touch targets (UI-3).
  **Changed (v1.1, D26):** the 44 × 44 px minimum and the 16 px input font apply where
  `@media (pointer: coarse)` matches. With a fine pointer a control is at least 24 × 24 px.
  A native checkbox or radio button is never stretched: its label carries the target size.
* A stage is a row with a native `<select>` for the status and a one-tap "Done" button. Progress
  is a `<progress>` element with the text `3/5` beside it.
  **Changed:** For D6’s single "Done" stage, one native submit button drawn and announced as a
  checkbox marks it done, or returns it to `not_started` when checked. “Stage options” shows the
  exact status and opens the full selector and stage editor without JavaScript (CONF-3).
  **Changed:** Label the item rollup “This subtree” and its own stage progress “This todo”,
  including after an enhanced stage update (UI-10).
  **Changed (v1.1, D23):** a stage is one line: a submit button drawn and announced as a
  checkbox (it marks the stage done, or returns a done stage to `not_started`), the stage
  name, and the status badge when the status is neither `not_started` nor `done`. "Options",
  a `<details>` on the same line, holds the status `<select>` with "Set status", rename, move
  up and down, and remove. "Add stage" follows the last line. The line fits a 280 px column.
  The single "Done" stage of D6 is this same line (CONF-3).
* Colours come from CSS custom properties; `prefers-color-scheme` selects light or dark. Status
  is never shown by colour alone (glyph or text too).
* Without JavaScript every action is a form post and a page load. With it: `/events` refreshes
  the visible lists and shows "changed elsewhere" on an open edit form instead of replacing it;
  stage changes use `fetch` and update the row; tree expand state is kept in `localStorage`.
  **Changed (v1.1):** `app.js` finds what it enhances by `data-` attributes, never by a class
  that the stylesheet uses: `data-live` (a region that is fetched again and replaced after a
  change elsewhere), `data-draft` (a form whose content is never replaced), `data-stage-form`
  and `data-advance-form` (posted with `fetch`; the live regions of the page are then fetched
  again, so a card changes its column without a page load) and `data-autosubmit` (a filter
  `<select>` that submits its form on change; the form keeps its button for use without
  JavaScript). `data-kind-options` marks the fallback submit button for changing the new item's kind where `kind` is one control (v1.2's `<select>`); JavaScript hides it and submits its intent on kind change. **Changed (v1.3, WP-137):** on the create page `kind` is a radio pair, and `core.js` listens on one control (`form.elements.kind` of a pair is a `RadioNodeList`, which has no `addEventListener`), so that page does not carry `data-kind-options`; `editor-glue.js` finds the button as `button[name=intent][value=configure]`, hides it and submits it when a radio changes. On an item, `data-item-heading`, `data-item-values`, `data-activity-count`,
  `data-activity-list`, `data-item-body`, `data-child-items`, `data-linked-items`,
  `data-resource-list` and `data-state-form` refresh alongside the stages. Kept
  forms retain their original versions. On native Back, an unchanged version (including expected
  absence) keeps the draft; a changed version shows fresh fields or refuses to save the restored
  fields against that version. Hidden tabs close their event stream; on return they
  reconnect and refresh through the same path as a change elsewhere.
  `pages/layout.rs` lists the attributes in its module comment.
* A web manifest and icon allow "Add to Home Screen". There is no service worker in v1.

**Changed (v1.2, D23, D27, D28, D35):** layout, scripts and the editor. Every rule above holds
for the v1.2 pages unless a line here says otherwise: the CSP and its ban on inline script and
style, no request to another origin, the 320 px width, the touch sizes and the 16 px inputs of
D26, nothing reachable only by hover, nothing told by colour alone, and every action available
as a form post without JavaScript.

* **Frame.** The navigation gains "Labels" after "Workflows" (below 900 px in "More"). The
  content is at most 1280 px wide (was 1100). Every page links `/label-colors.css` after
  `/static/app.css`.
* **Sidebar.** From 900 px the item page is the main column and a sidebar 320 px wide, 360 px
  from 1200 px (v1.1: about 280 px). In the sidebar nothing stands side by side except a pill
  and its remove button: a section is a heading over its values, and a `<details>` that opens
  in it (Move, Add label, Delete) shows its fields under its summary across the full width, a
  label above each input, the buttons on their own line.
* **Stylesheet.** `/static/app.css` is `base.css`, `board.css`, `item.css`, `stages.css`,
  `tree.css`, `pages.css`, `labels.css`, `editor.css` and `syntax.css`, joined in this order.
  `stages.css` has the stage entries and the tracker (the item page's other parts stay in
  `item.css`, so the two packages of the item page own one file each); `labels.css` has the
  pill and `--label-edge`; `editor.css` the editor field, its switches, the split and
  the preview region; `syntax.css` the `--tok-*` tokens and the `syn-*` classes (§5.7). The
  ammonia allowlist gains the class `syn-code` on `pre` and the `syn-*` classes of
  `TokenKind::class` on `span`, and nothing else.
* **Weakened (v1.2), on purpose:** the exception of UI-3, a region that scrolls sideways inside
  a page that does not, now also covers the stage tracker at every width and the board's
  columns from 900 px. Each such region can be focused with the keyboard, has a name, and has
  the visible hint of UI-3. Every tracker destination is also in its link list or stage entries,
  and every column can also be reached below 900 px, where the columns are stacked.
* **Precompressed assets.** `/static/editor.js` is sent as brotli or gzip as `Accept-Encoding`
  allows (§5.6); browsers offer brotli only over HTTPS, so a local HTTP dashboard gets gzip.
* **Scripts.** `/static/app.js` is `assets/js/core.js`, `board.js` and `item.js`, joined in
  this order, as `app.css` is. The M9 skeleton makes them from v1.1's `app.js` without changing
  what it does: `refreshItem` and its helpers move to `item.js`, the rest is `core.js`. Each
  file is one IIFE. `core.js` sets, before anything else, the one shared object
  `window.noted = {refresh, holdsDraft, reconcile: {}}`: `refresh()` fetches the live regions
  again (v1.1's `refresh`), and `holdsDraft(node)` is v1.1's test. After it has fetched a page
  while the page is protected, `core.js` calls `noted.reconcile.item(path, page, saved)` when
  `item.js` has set it, where v1.1 called `refreshItem`: on an item's own page once, with
  that page's path, whether or not this tab saved anything (a change made elsewhere or in
  another tab included); on any other page once for each item whose write this tab had
  acknowledged. `saved` is true when a write of this tab to that item was acknowledged since
  the last refresh (v1.1's `acknowledged.has(path)` inside `refreshItem`); `item.js` then
  also replaces the item's actions and the stage forms that hold no draft. `core.js`
  dispatches `noted:refreshed` on `main` after it has replaced any region. The draft
  bookkeeping stays in `core.js` and `item.js` keeps none of its own: `holdsDraft(node)` is
  true when the node holds a form typed into since the page loaded, or is or contains a
  `data-draft` form, a form with `data-unsaved`, an open `data-protect-open` or a focused
  `data-protect-focus`; a page with a `data-unsaved` form is protected as one with a draft
  is. v1.1 markup has no `data-unsaved`, so this changes nothing on its pages. A stage
  comparison pauses refresh while its panel is connected. When `item.js` dismisses it,
  it calls `refresh()` to resume; a definite 409 or 422 does not put later submissions in
  native fallback mode. `core.js` and its shared object are frozen for page packages like a
  declaration of §5; `board.js` belongs to the board's package and `item.js`
  to the item page's (PLAN.md, M9). Both listen on `main` (event delegation), so a replaced
  region needs no new listeners; `board.js` sets `draggable` on the cards of `data-board` at
  load and again on `noted:refreshed`. An editor field is always inside a `data-draft` form,
  which no refresh replaces, so the editor is never mounted twice on one field.
* **Live stage entries.** `item.js` updates an item whose page holds a draft part by part, as
  v1.1 did, with the hooks below: the entry (`data-stage-row`, its stage id) is matched by id
  and kept in place when it holds a draft; inside it the summary (`data-stage-summary`, which
  holds the quick form `data-stage-form`) is replaced unless it holds a draft; the open
  controls (`data-stage-controls`, the Options `<details>` with `data-protect-open`) are kept
  while open or holding a draft, so they still submit the hash they were opened with and get
  the 409 of that hash, with the typed text kept; the tracker (`data-tracker`) and the
  timeline (`data-activity-count`, `data-activity-list`) are replaced. Keep a `data-tracker`
  container even when empty: a neighbour added, renamed, moved or removed can change the
  tracker without a new version of the current item. Replace its contents (graph and list)
  from the fresh page, including transitions to/from empty; keep the hook and `child-items`
  destination and preserve protected stage drafts, focus in their controls and observed hashes.
* **`data-` attributes (v1.2),** added to those of v1.1 and listed in the module comment of
  `pages/layout.rs`:

  | Attribute | On | Used by |
  |---|---|---|
  | `data-board` | the region of the board's columns (also `data-live`) | `board.js`: drag and drop |
  | `data-column` | a column's list of open cards; the value is its label, empty for Unsorted | `board.js` |
  | `data-card`, `data-hash` | a card; the item id and the hash of the version shown | `board.js` |
  | `data-card-form` | a card's "Move to" form; `board.js` takes `csrf`, `config` (the hash of the `noted.toml` shown) and `next` from it | `board.js` |
  | `data-closed` | a column's closed half, the `<details>` after its `data-column`; the value is the column's label, empty for Unsorted | `board.js`: keeps it open across a live refresh and, in the tab, across loads |
  | `data-move-message` | the element that holds the toast (`data-toast`) with the move message and its Undo; it keeps the move's hash across a live refresh | `board.js` |
  | `data-editor` | a `<textarea>` that the editor may enhance | `editor-glue.js` |
  | `data-preview` | the same textarea: the URL of `POST /preview` for it | `editor-glue.js` |
  | `data-editor-preview` | the empty, hidden region where its preview goes | `editor-glue.js` |
  | `data-cancel` | the Cancel link of a form with an editor field | `editor-glue.js` (`:q`) |
  | `data-unsaved` | a form that the server renders again after a 409 or 422, with typed text that is not stored | `editor-glue.js` (`:q`), `core.js` (a draft) |
  | `data-stage-row` | a stage entry, the `<details id="stage-{sid}">`; the value is the stage id | `item.js` |
  | `data-stage-summary` | the entry's `<summary>`: checkbox form, name, badge, waiting line | `item.js` |
  | `data-stage-form` | the quick form in the summary (v1.1 name) | `core.js` (posted with `fetch`), `item.js` |
  | `data-stage-controls` | the entry's Options `<details>` (also `data-protect-open`) | `item.js` |
  | `data-tracker` | stable region for the SVG, cycle line and relation links, empty when none apply | `item.js` |

* **Drag and drop (D28).** Where the primary pointer is fine, `board.js` makes the cards of
  `data-board` draggable. A drop between two cards posts the card form with `slot=after` and
  the card above as `anchor`, at the top of a column (or into an empty one) `slot=top`; a drop
  on the card's own place posts nothing. The post carries what the page showed: the dragged
  card's `data-hash` as `hash` and the `config` of its `data-card-form`; nothing is read from
  the server first. It posts with `fetch` and `Accept: application/json`, the card marked
  `aria-busy`. On 200 the card stays where it was dropped with the new `data-hash`, the move
  message of §10.2 with Undo appears in `data-move-message` (built from `CardAnswer`), and the
  live regions are fetched again. On any other answer the board region is fetched again and
  the message says "The card was not moved", with "it changed elsewhere" for a 409. Undo posts
  its form the same way. Keyboard and touch users move cards with "Move to"; a drag never
  starts on a link or button inside the card. A drop between two cards whose ranks leave no
  place (§5.4 `NoRank`) is a 422 and gets "The card was not moved" with the message that names
  the neighbours that exist and the card to move further down first. After a reload the card stands where it was dropped, also within a column.
  The closed half is no drop target: an open card dropped into it is dropped after the
  column's last open card (`slot=after` that card, `slot=top` when there is none). A closed
  card is draggable too; dropped into another column it posts `slot=top`, which the op does
  not use (§5.4), and on 200 the board region is fetched again, so it shows in that
  column's closed half, placed by `updated`; dropped in its own column it posts nothing. `board.js` remembers the
  labels of the columns whose `data-closed` is open in `sessionStorage` (`noted.board.closed`)
  and opens them again after a live refresh or a load in the same tab; without JavaScript or
  without `sessionStorage` every load starts folded.
* **Editor field.** `layout::editor_field` writes a wrapper `editor-field` with the `<label>`
  (a header `<span class="editor-head">` with the field's label text, then the `<textarea>`: the
  field's `name`, at least `rows` rows, monospace, `data-editor`, and `data-preview="/preview"`
  or `"/preview?item=ID"` when it has a preview) and, with a preview, a pane
  `<div class="editor-preview" hidden>` after the label: a header `<p class="editor-head"
  hidden>` ("Preview") and an empty `<div data-editor-preview hidden>` styled as rendered
  Markdown. (v1.3: from 900 px the two headers are the 36 px pane headers of §10.3 "The editor
  page"; the preview's is `hidden` in the markup and drawn only from 900 px, the label's text
  is the label of the textarea at every width.) The helper emits no `<input>`, `<button>` or `<script>`. A form with an
  editor field has `data-draft` and a Cancel link with `data-cancel`. Without JavaScript this is
  the whole field: a textarea in a form.
* **Editor (D35).** A page with an editor field (`editor` set in its `Layout`) also loads
  `/static/editor-glue.js` (`defer`); no other page does. For each `textarea[data-editor]` the
  glue adds, before the field, three switches, `<button aria-pressed>`: "Editor", "Vim" (shown
  while the editor is on) and "Preview" (when the textarea has `data-preview`). (v1.3: on the
  editor page the switches go into the bar's group `div[role=group][aria-label="Editor
  settings"]`, which the page writes empty; the glue adds the same group before the field on
  every other page.)
  * **Defaults.** Where `(pointer: fine)` matches: editor, vim and preview on. Elsewhere: the
    plain textarea, vim off, preview on. The browser keeps each choice in `localStorage` under
    `noted.editor.rich`, `noted.editor.vim` and `noted.editor.preview` (`"on"` or `"off"`); a
    kept choice wins over the default. Without `localStorage` the defaults hold and the
    switches act on the page only.
  * **Mount.** With the editor on, the glue loads `/static/editor.js` once (a `<script src>` it
    adds) and calls `NotedEditor.mount(textarea, {vim, insert, onSave, onQuit})`. The bundle hides the
    textarea, puts a host element after it, attaches an open shadow root and mounts CodeMirror
    in it with its styles as an adopted `CSSStyleSheet`, so that no `<style>` element and no
    style attribute needs the CSP to allow it. It returns `{setVim(on), destroy(), focus()}`.
    Each change writes the whole text into the textarea and fires `input` on it, so the form
    always submits what is shown and `app.js` sees a draft. Turning the editor off calls
    `destroy()`, shows the textarea with the same text and keeps the focus. When the bundle
    cannot be loaded or mounted, the textarea stays and the switch reads "Editor not loaded".
    The mount takes over the textarea's text and its selection, and the focus when the textarea
    or the "Editor" switch that asked for it holds it (never from another field or button).
    `insert` (default `false`, used only with `vim`) starts the editor in vim Insert mode with
    the carried selection kept, so that the first key typed replaces a selection and every key
    continues at the caret as text; `Esc` then gives Normal mode as usual. The glue passes
    `insert: true` exactly when the user typed into this textarea (a trusted `input` event)
    since the current `configure` began waiting for the bundle and the textarea still holds the
    focus at the mount: the text typed while the bundle loaded is thus never run as vim
    commands. It also passes `insert: true` when, at its first `configure` of a textarea in
    this page life, the textarea holds the focus and its `value` differs from its
    `defaultValue` (text typed before the glue could listen, or a restored draft that holds the
    focus: no page sets `autofocus`, and browsers do not restore the focus with form state, so
    in practice only typing gives this) and it still holds the focus at the mount; its text is
    then kept as it is. Without such typing (a textarea only focused or clicked, a mount asked for by the
    "Editor" switch with the focus on that button, vim turned on later by the "Vim" switch, a
    409 or 422 page whose text equals `defaultValue`, a restored draft that does not hold the
    focus, or a field typed in and then left for another) the
    editor starts in Normal mode, the default of a vim editor; with vim off, `insert` has no
    effect. Of several editors on one page (the stage descriptions of a workflow), only the
    focused, edited one starts in Insert. The editor's undo history starts at the mount, so `u` never removes text typed
    before it. A composition in progress at the mount is committed as typed by the focus move,
    not lost or repeated. A mount does not move what the user looks at: the editor's box is as
    high as the textarea's own (its rows plus padding and border), the replaced textarea and
    the editor's host take no part in scroll anchoring (`overflow-anchor: none`, so that the
    browser does not keep a node in place that is about to leave the layout), and the glue
    never writes the page's scroll position (it only aligns the scroll of the Preview region to
    the editor's). The one legitimate difference is a text longer than the
    rows: the editor then grows to its text (up to the limit of "Look") where the textarea
    would scroll, and only what lies below it moves, by that growth. The same holds when the
    "Editor" switch turns the editor off and on. The controls that the glue itself adds
    (the switch row, and on a narrow screen the Write/Read tabs, v1.3) are new content above the
    field and push it down by their height; the topmost content in view stays.
    Text typed, pasted or yanked (macOS `Ctrl-Y`), a line break, or a deletion over a selection
    that spans lines (a cancelable `beforeinput` outside a composition) is made by the editor as
    the same change of the document, because the browser's own edit joins the lines and writes
    a `style` attribute that the page's policy refuses and reports. It changes who writes the
    DOM and never what an input means: the text (empty for a deletion, a line feed for a line
    break) first goes, as CodeMirror's own reader of the DOM offers it, to every input handler
    of the editor, and the editor changes the selection itself only when none takes it. Vim
    reads the commands of a soft keyboard in such a handler, so `>` over a Visual selection
    indents it; otherwise a line break is made as `Enter` makes it and a deletion removes the
    selection. The text of a yank is the `data` of the event, or the plain text of its
    `dataTransfer` when `data` is empty; Chromium gives `data` as a string (the kill ring's
    text, empty when the ring is empty, in which case the selection is removed as the browser
    removes it) and no `dataTransfer`; the `dataTransfer` branch was exercised only by an event
    dispatched from the page, not by a key. The kill ring is filled by a kill in another field
    of the page (macOS `Ctrl-K` in the title field); `Ctrl-K` of CodeMirror's own keymap does not
    fill it. macOS `Ctrl-W` ("delete to mark", which sends no cancelable event) removes a
    selection as `Backspace` does, without the system's kill ring, as `Ctrl-K` of CodeMirror's
    macOS keymap already does; with vim on and outside Insert mode it changes nothing, as in
    vim.
    What is left to the browser over a selection that spans lines,
    and what each does: a composition (neither cancelled nor repeated; Chromium removes the
    selection by itself before its first composition event, and no report was seen); a drag of
    the selection (CodeMirror's own handler; no report was seen); and the editing commands
    `insertTab` and `insertBacktab`, which no key of Chromium on macOS sends to a page:
    its view drops every command whose name starts with `insert` that a key's binding produces
    ("we ignore commands that insert characters", `render_widget_host_view_cocoa.mm`), so
    `Tab`, `Shift-Tab` and `Option-Tab` (`insertTabIgnoringFieldEditor:`) only move the focus
    as in the textarea. The harness can send `insertTab` and `insertBacktab` as commands of a key
    event (`Input.dispatchKeyEvent` with `commands`); the browser then dispatches no cancelable
    `beforeinput` for `insertTab` (and `insertText` with `data` null for `insertBacktab`),
    inserts a tab itself and the policy's report follows (four reports in the measured cell);
    `insertTabIgnoringFieldEditor` sent the same way changes nothing and dispatches no event.
    Those two are the only cells that still report, and no key reaches them. Every other editing
    command of macOS that was tried gave no report.
  * **Look.** Markdown, fenced code in its language (the bundle's 18 languages and the aliases of
    §5.7, `md` included, CUDA as C++, the language taken from the info string by the rule of
    `Lang::from_info`, so `{python}` is Python as on the rendered page; others plain), the text
    of a list item plain and its bullet or number as a mark, as in §5.7,
    lines wrapped, no line numbers, the textarea's font: monospace 14 px, 16 px where the
    pointer is coarse. At least as high as the textarea's box with its rows (the same height as
    the textarea, to the pixel), it grows with the text up to
    70 % of the window's height and then scrolls. Every colour is a `var(--…)` of `base.css` or
    a `--tok-*` of `syntax.css`, so the editor, the preview and the saved page share one
    palette in light and dark (D32): a keyword, a string, a comment, a number and a heading
    have the same computed colour in the editor as in the rendered page (§11).
  * **Keys.** With vim on: the keys of `@replit/codemirror-vim`, and `:w` saves the form
    (`form.requestSubmit(save)` with its Save button, so the server sees the same submitter as
    a click), `:wq` and `:x` do the same (a save leaves the page), `:q` follows `data-cancel`
    when the whole form is clean and otherwise says "unsaved changes · :w saves · :q!
    discards" in vim's command line, and `:q!` follows `data-cancel`. The form is clean when it
    has no `data-unsaved` and every field still has its first value (`defaultValue`,
    `defaultChecked`, `defaultSelected`), this editor's text and every other field of the form
    alike; so a title typed elsewhere in the form, or a 409 page that shows typed text, makes
    `:q` refuse. With vim on, `Esc` stays in the editor and never reaches the page. With vim on
    or off, `Ctrl-S` and `⌘-S` save the form, except while the focus is in vim's command line,
    its search prompt or the editor's `⌘-F` field: there the key goes to that field and does
    not save (the same on the base; WP-120).
    * **Vim and input.** What the editor shows is what the form submits and what Save stores:
      the textarea and the editor never differ, and a stale save keeps the typed text. With vim
      off, and in Insert mode with vim on, typing, paste, cut, undo, an input-method composition
      and a soft keyboard edit as in a plain textarea. Outside Insert mode, with vim on:
      * Text that arrives as input is never dropped silently and never lands as stray text of a
        command, except after a dead key, while a command waits for its character (`r`, `f`,
        `F`, `t`, `T`, `[`, `]`) and while any key is pending in a Visual mode: there the
        composition is left to the package. A composition enters Insert mode first (cancelling a
        pending operator) and then runs as in Insert mode: at the caret as `i` does, over a
        character-wise Visual selection as the package's `c` does, and over whole lines as `R`
        does (the line break stays); over a block selection the composed text goes onto one
        line, and which part of the block is removed is the package's. A cancelled one leaves no
        composed text. A paste of text over a Visual selection that is not a block replaces it,
        and a cut of such a selection acts as the package's `d`; each ends in Normal mode. In
        block Visual mode a paste and a cut are the package's own, and a paste that holds no
        text (an image) changes nothing. A soft keyboard's `:` and Enter are keys, not text.
      * A key that the package binds reaches it before any key map of the editor. So `Enter`,
        `Backspace`, `Delete`, `Ctrl-A`, `Ctrl-B`, `Ctrl-D`, `Ctrl-E`, `Ctrl-F`, `Ctrl-N`,
        `Ctrl-O`, `Ctrl-P`, `Ctrl-R`, `Ctrl-U`, `Ctrl-V` and `Ctrl-Y` (the taken keys) act as
        the package's keys and not as the editor's editing keys: `Enter` adds no line break and
        `Ctrl-D` deletes no character. `Ctrl-S` and `⌘-S` save the form (not in a prompt, above).
      * A half-typed command that a taken key meets is cancelled and nothing else happens: no
        text changes, nothing stays pending, the mode is the one before, and a Visual selection
        stays selected. Half-typed is a command that waits for a character (`r`, `f`, `F`, `t`,
        `T`; `r` in every Visual mode), for a register or mark name (`"`, `@`, `q`, `m`, `'`,
        backtick, also after a count) or for a motion (`d`, `c`, `y`, `>`, `g~`, also with a
        count or a register), and `g` and `z` (`z` then `Enter` is the package's `z<CR>`, which
        changes no text). Not half-typed, so that the key acts as it does alone: a count alone
        and a complete register prefix (`"a` then `Delete` is the package's `"ax`). After an
        operator `Backspace`, `Ctrl-N` and `Ctrl-P` stay the motions `h`, `j` and `k`.
      * None of the behaviour above gives a Content-Security-Policy report or a page exception;
        some of the package's own commands do (the notes list `@"`). Everything else is the
        behaviour of the Vim package (`@replit/codemirror-vim`, the bundled version),
        which differs from Vim in places; `docs/work/browser-vim-notes.md` lists what was
        measured, and that list is not part of this contract.
  * **Several editors.** The bundle defines its `:` commands once, when it loads. Each command
    finds the editor it was typed in from the CodeMirror instance that vim passes to it, and
    calls that mount's `onSave` or `onQuit`; `destroy()` forgets the mount. The spike's
    `defineEx` per mount is not used. A mount's `onSave` and `onQuit` act on the form that
    holds its textarea, so several editor fields of one form (the stage descriptions of a
    workflow, one form with one `hash` and one Save button, §10.2) share one decision: `:w`
    in any of them submits that form once with its Save button and every field's text, and
    `:q` in any of them refuses while any field of the form is changed, the other editors'
    texts included. This holds also after one of them was turned off and on again.
  * **Live preview.** With preview on, the glue posts to the textarea's `data-preview` URL
    250 ms after the last change and when the page opens: `csrf` from the form, the text as
    `body`, and `escaped_body=true` when the form has `escaped_body` or `escaped_text` set
    (the stage and resource note forms call the flag `escaped_text`; the preview's field is
    `escaped_body` whatever the form calls it), so the preview decodes `\0` and `\\` as the
    save of that form does. It aborts the request before it
    (`AbortController`) and puts the answer into `data-editor-preview`. A failed request keeps
    the last preview and adds "Preview not updated", muted. From 900 px the text and the
    preview are side by side, each half the width (v1.3: of what the details column leaves,
    §10.3 "The editor page"); below 900 px, "Write" and "Read" choose which one is
    shown (v1.3, UI3-4: the tab was called "Preview", like the switch beside it). The preview follows the text's scroll in proportion. With preview off the
    region is hidden and nothing is posted. An answer is shown only when it is the answer to
    the last request sent and the preview is still on; a late answer to an aborted request or
    one that arrives after the switch was turned off is dropped.
  * **Bytes.** The textarea is the form field, with the editor or without, so the server sees
    what v1.1 saw. The browser sends line breaks as CR LF; the server's `lf()` turns them into
    LF, and a form whose text after `lf()` equals `lf()` of the stored text leaves that text out
    of the write. So a save of the title, the labels or the due date keeps CR LF, a lone CR, a
    missing final newline and NUL in the body, and a stage text or resource note that was not
    changed is not written. A changed text is stored with LF only (§4.2, README). A body with NUL
    uses the `\0` form of v1.1 in the textarea and in the editor.
  * **Safari and Firefox.** The shadow-root mount was checked in the spike in Chrome and
    Firefox; the packages run Chromium only. The owner checks the editor in Safari on macOS,
    on an iPhone and in Firefox before the release (Q13); if it fails there, the
    fallback of D35 (a light-DOM mount with a nonce per response) is built.

**Changed (v1.3, D39–D41): layouts, tokens and common parts.** Every rule above holds unless a
line here says otherwise: the CSP and its ban on inline script and style, no request to another
origin, 320 px without sideways scroll (except the regions named), the touch sizes and 16 px
inputs of D26, nothing reachable only by hover, nothing told by colour alone, every action a
form post without JavaScript.

* **Breakpoints.** Compact is every rule outside a media query. Desktop (from 900 px), wide
  (from 1280 px) and extra (from 1920 px) are `@media (min-width: …)` blocks at the end of each
  stylesheet; no `max-width`, `height` or other feature is used, so a rule never has to be
  undone. A tablet in landscape gets the desktop layout with the 44 px targets of
  `(pointer: coarse)`.
* **Tokens (`base.css`).** Space `--s1` … `--s6` = 4, 8, 12, 16, 24, 32 px. `--gutter` 16 px,
  24 px from 900 px, 32 px from 1280 px. `--header-h` 52 px. `--control-h` 32 px (44 px where
  the pointer is coarse). `--measure` 76 ch (a token that no rule uses since the owner's `a6e8465`, below). `--side` the
  side column: 300 px, 340 px from 1280 px, 360 px from 1920 px (the item page's side column, the
  editor page's details column and its drawer). `--col-min` 264 px and
  `--col-max` 380 px (the board's columns). Added to the colour tokens, light and dark:
  `--hover` (`#eef1f6`, `#232831`), `--selected` (`#e3ecfb`, `#1f2e48`) and `--shadow`
  (`0 6px 24px rgb(0 0 0 / .14)`, `0 6px 24px rgb(0 0 0 / .5)`); `--fg` on `--hover` and on
  `--selected` has a contrast of at least 4.5:1 in both themes, and a package that changes a
  value says what it measured.
* **Type.** 15 px on 1.5 for the body; 12 px meta, 13 px small, 17 px h3, 20 px h2, 26 px h1
  from 900 px (v1.2's below); code 13.5 px in the system monospace stack; the editor and the
  preview use the same sizes.
* **Page grid.** The content has no maximum width from 900 px (v1.2's 1280 px cap is dropped);
  between the gutters each page uses its own grid: Board, Items and the editor pages the full
  width, the item page a main column and `--side`. Prose is not capped (the owner's change `a6e8465`, 2026-12-21: rendered Markdown uses the width of its column; before it was capped at `--measure`).
* **Controls.** A text field, search field, `<select>`, date field and `<textarea>` row share
  `--control-h`, a 6 px radius and the same padding. The focus ring is 2 px in `--accent` with
  a 2 px offset, never removed. Buttons are `btn` (primary), `btn secondary`, `btn quiet`
  (text only), `btn danger` (quiet with red text; filled only inside a confirmation) and
  `small`; **buttons that belong together stand side by side, the primary first**
  (`layout::button_row`), and wrap only below 320 px.
* **Pop-over** (`layout::pop`). `<details class="pop" data-pop>`: the summary is the value in
  its compact form and has an accessible name; the panel opens under it, 260 to 360 px wide, at
  most 60 % of the window high, scrolling, with `--shadow` (the Move panel of the parent tree is
  the one exception from 1280 px: §10.2 "Parent tree"). With a script one is open at a time,
  Esc and a click outside close it and the focus returns to the summary. A panel that holds a
  form is also `data-protect-open`. In the compact layout the panel stays in the flow, a plain
  disclosure.
* **Picker** (`layout::picker`). A `data-pick` block inside a pop-over's panel, or inside a
  larger form: a search field (`data-pick-search`), the list (`data-pick-list`) of checkboxes
  (radios when one choice) with the option's text in the `<label>`, the line "N of M"
  (`data-pick-count`, `aria-live="polite"`) and, when asked for, "New label" (a text field).
  Typing filters the list by a case-folded substring of the option's text; it never removes an
  option that is ticked. All options are in the markup. The choice reaches the server in one of
  two ways, `PickKind`, because the form parser (`serde_html_form`) refuses a repeated key for a
  field that is not a `Vec` and a refusal is a 400, not a redraw that keeps the typed text:
  **`Own`**: the picker is the field of its own form (the item page's Labels, the Board's label
  and column pickers) whose handler reads the field as a `Vec`. The boxes carry the field's name
  and the option's name as value; one hidden `was` per value of `was`, the set the page showed
  ticked; the "New label" field has a name of its own, which is no other field's of that form
  (the Board's `to`, for one). **Save** is the form's submit button and writes once; **Cancel**
  is a link to the same page and, with a script, also closes the panel and puts the ticks back.
  **`Into`**: the picker sits inside a larger form whose fields stay as they are (the editor's
  `tags`, one comma-separated text field). Its boxes have no name
  and the block is `hidden` until a script shows it; the script writes the ticked values into
  the form's own field of that name, which stays the only thing posted. Without a script that
  form shows its v1.2 field and nothing else, and no key is ever repeated. Without a script an
  `Own` list is a scrolling box of plain checkboxes or radios (only the search field is hidden,
  as it does nothing). A 409 or 422 draws it again with the panel open and the typed state (the
  ticks and the new name).
* **Toast** (`layout::toast`). One `<div data-toast role="status" aria-live="polite">`
  per page, in the page's markup from the load (empty when there is nothing), fixed at the
  bottom left, out of the flow, at most 28 rem wide. It never takes focus. A script puts text in
  it, starts a 10 second timer that stops while the pointer is over it or the focus is in it,
  and closes it with "✕" or Esc when it has the focus; the page's own markup of the toast (a
  server-drawn one, §10.2 "Undo") hides itself by a CSS animation of the same 10 seconds.
  With `prefers-reduced-motion` it vanishes without a fade.
* **Side column** (`layout::side_row`). An `aside` with `data-side`: rows of the label (13 px,
  `--muted`), the value (a pop-over summary or text) and, where it can be edited, a pencil "✎"
  with an accessible name. From 900 px it is sticky under the header and scrolls by itself when
  it is taller than the window; in the compact layout it follows the main column.
* **Tables and lists.** 36 px rows on a grid whose columns line up, a hover tint (`--hover`), a
  selected tint (`--selected`), and a sticky header on a long list.
* **Icons.** Unicode glyphs only (✎ ⋯ ✕ ⠿ ▾ ↑ ↓ ←), each with an accessible name; no icon font or
  image is added.
* **Frame.** The header is `--header-h` high from 900 px: the name, the navigation, the search
  field, "New item" and the user pop-over (§10.2). From 900 to 1279 px the search field shrinks to
  an icon button that opens the same field in a pop-over. The compact header and bottom bar are
  v1.2's with the entries of §10.2.
* **Stylesheet.** `/static/app.css` is `base.css`, `board.css`, `item.css`, `stages.css`,
  `tree.css`, `items.css`, `pages.css`, `workflows.css`, `labels.css`, `editor.css` and
  `syntax.css`, joined in this order. `items.css` has the Items page and the preview pane,
  `workflows.css` the workflow editor (the list stays in `pages.css`); `tree.css` keeps the
  tree rows that `items.css` reuses. A script finds markup only by the `data-` hooks below.
* **Scripts.** `/static/app.js` is `core.js`, `ui.js`, `board.js`, `item.js`, `items.js` and
  `dag.js`, joined in this order, each one IIFE listening on `main` or `document` by delegation.
  `core.js`, `window.noted` and the draft rules are unchanged. `ui.js` does the pop-over, the
  picker and the toast; `board.js` the columns' drag, `U` and the cleaning of the address;
  `items.js` the filter's debounce, the preview pane and `/`; `dag.js` the graph's gestures.
  `editor-glue.js` and `editor.js` stay separate (D35), and the bundle is not rebuilt.
* **Connectors** (`pages::dag::paths`, one function for the item page's tracker and the
  workflow editor's graph). From `noted_core::graph::Layout`, whose long edges already pass
  one empty bend cell per skipped layer:
  1. a node is 200 × 36 px, layers are 248 px apart (a 48 px channel) and rows 52 px apart;
  2. an edge leaves the right edge of its prerequisite at mid-height and enters the left edge
     of its dependent at mid-height, ending in an arrow;
  3. between two neighbouring layers it is one cubic Bézier with horizontal tangents at both
     ends, inside the channel, where no node can be; it ends 4 px before the dependent's edge
     and a straight run to the port carries the arrowhead;
  4. an edge that skips layers enters each bend cell on its left, runs straight across it at
     the bend's row and leaves on its right, so it passes above or below the nodes of that
     layer and never through one;
  5. lines in one channel get their own lane, five lanes, and the sixth line takes the first
     lane again. The lanes lie in the part of the channel where a curve's steep run keeps 2 px
     from every box (11 to 36 px from the source layer): 8 px apart for up to four lines, 6.25 px
     for five. Lines that turn down come first, from the lowest source row up and the farthest
     target first, then the lines that turn up, from the highest source row down; each line
     then bends before the ones it would cross;
  6. the class of an edge is the prerequisite's status as in v1.2; link (relation) edges are
     dashed;
  7. the function is pure: the same layout gives the same bytes. Its test samples every path
     against every node box grown by 2 px on the fixtures and on generated DAGs of up to 12
     stages. A layout over `GRAPH_MAX_NODES` draws no SVG, as in v1.2.
  The SVG has no `style` attribute and no script, as in v1.2. In the workflow editor
  `dag::svg(.., editable = true)` adds the hooks and a port on the right of each node.
* **The editor page** (§10.2). From 900 px the page is `100dvh` high: header, bar (48 px), panes.
  Each pane has a header of 36 px of the same height; the text and the preview have the same
  inner padding (16 px), the same font size and, for code, the same monospace face; the
  panes start and end at the same edges. The outer edges of the panes are the gutters', and the
  details column ends at the header's right edge. The editor (CodeMirror) and the textarea fill
  their pane's height and scroll inside it, so on this page the textarea, the editor and the
  preview have the same height to the pixel and "grows with the text" of "Look" above does not
  apply (it still does on the workflow page; the stage text and resource note pages have this
  page's layout, §10.2 "Other pages", and fill their pane too). The scroll of the
  preview follows the text's in proportion; a package may follow by source line if the renderer
  gives lines, and must keep the proportion where it does not (Q15). Below 900 px the page is
  v1.2's: one column, "Write" and "Read" (UI3-4).
* **Weakened (v1.3), on purpose:** the exception of UI-3 for a region that scrolls sideways
  inside a page that does not now also covers the workflow editor's graph at every width, with
  the same name, the keyboard focus and the hint; every gesture has the need boxes of the form
  beside it, and a keyboard user reaches every node with `Tab`.
* **`data-` attributes (v1.3, D41),** added to those of v1.1 and v1.2 and listed in the module
  comment of `pages/layout.rs`:

  | Attribute | On | Used by |
  |---|---|---|
  | `data-pop` | a `<details class="pop">` | `ui.js` |
  | `data-pick` | the picker's wrapper; the field's name as value | `ui.js` |
  | `data-pick-search`, `data-pick-list`, `data-pick-count` | the picker's search field, its list, its "N of M" line | `ui.js` |
  | `data-toast` | the toast box, `role="status"`, present from the load | `ui.js`, `board.js` |
  | `data-side` | the side column of the item page | `item.js` |
  | `data-column-handle` | a board column header's drag handle (a focusable button; the column's label as value) | `board.js` |
  | `data-column-menu` | the element that holds a column's menu, not the pop-over inside it (that is a `<details class="pop">` and carries `data-protect-open`); the label as value | `board.js`, `core.js` (protect) |
  | `data-add-column` | the element that holds the "Add column" control, not the `<details class="pop">` inside it | `board.js` |
  | `data-dag` | the region of the graph's SVG (the tracker's keeps `data-tracker`) | `dag.js` |
  | `data-dag-node` | a node; the row's `stage_key` as value | `dag.js` |
  | `data-dag-edge` | an edge's path; `KEY:KEY2` as value | `dag.js` |
  | `data-dag-port` | a node's port; the `stage_key` as value | `dag.js` |
  | `data-items` | the Items list (also `data-live="items"`) | `items.js` |
  | `data-filter` | the Items filter form | `items.js` |
  | `data-peek` | the preview pane's region; the open item's id as value | `items.js` |

  **Changed:** `data-live="todos"` of v1.1's Todos list is `data-live="items"` on `data-items`
  (the one line in `item.js` that names it changes with it). **Gone with their markup:** the
  Columns `<details class="board-settings">` and its `data-protect-open`, and the Todos tab
  row. Every other hook of v1.1 and v1.2 keeps its meaning (D41).
* **Hooks of M11 (D46 to D48),** declared by WP-150 and frozen with the first package that
  writes the markup (a package that finds one wrong stops and reports it):

  | Attribute | On | Used by |
  |---|---|---|
  | `data-tree` | the root list of the parent tree; the name of its radios (`parent`) as value | `parents.js` |
  | `data-tree-item` | a row (`li`) of the tree; the item's id as value, `""` for "Top level" | `parents.js` |
  | `data-tree-search` | the Find field; `hidden` until the script runs | `parents.js` |
  | `data-tree-count` | the "n of N" text, `aria-live="polite"` | `parents.js` |
  | `data-tree-chosen` | the "Chosen" path that the script rewrites (its text, and its `title`: the last four segments of the path, each title whole, with "…" in front when ancestors are left out); with the value `title` (R154, the editor's Parent value) the title of the ticked row only as its text, and the same path as its `title` | `parents.js` |
  | `data-tree-parent` | a row (`li`) below the top of the tree; the id of the row above it as value (R154-1: the markup stops nesting at 32 levels, so the elements around a row are not its ancestors) | `parents.js` |
  | `data-origin` | the line "Started from …" (or "These stages belong to this todo.") of the stage page | tests |
  | `data-effects` | the list "What saving does" of the stage page; it is part of the preview fragment, beside the graph's `data-dag`, so `dag.js` replaces it with the graph (`drawing.innerHTML`) and reads nothing of its content. Its presence is read once, when `dag.js` starts, to tell the stage page from the Workflows page: on the stage page the only stage left cannot be removed (D6), and a preview that answers 422 and so draws no list does not change that | `dag.js` (presence, at start), tests |

  **Gone:** the value `parent` of `data-pick` (the picker stays for labels and filters). The three
  hooks `data-repo`, `data-clone` and `data-copy` that this table listed were never used by any
  markup or script; M12 declares them again, with these meanings, below.
  `data-draft`, `data-unsaved`, `data-dag` and the other hooks of the workflow editor are
  those of v1.3 and the stage page uses them as the Workflows page does; `js/dag.js` is not
  changed (it posts the form to its `action` plus `/preview` and replaces the content of the
  region around `[data-dag]`, which is why the effects list is in the fragment).
* **Hooks of M12 (D48, D53),** declared by WP-170 and frozen with WP-178's first commit, which writes
  the markup (a package that finds one wrong stops and reports it):

  | Attribute | On | Used by |
  |---|---|---|
  | `data-repo` | a repository's card; the resource id as value | tests, `ui.js` |
  | `data-clone` | the `code` that holds a command; the value `noted` or `git` | tests, `ui.js` |
  | `data-copy` | the Copy button; the same value says which command; the script copies the text of the `data-clone` with that value in the same `data-repo` | `ui.js` |
  | `data-pin` | the element that holds the pin's text; the full id in its `title` | tests |

  `js/ui.js` finds all four by these hooks and names no class; the Copy gesture is a line of
  `ui.js` (WP-178 owns it). `js/core.js` and `window.noted` do not change.
* **Looking at it.** A page of v1.3 is looked at first at 1280 and 1920 px, in light and dark,
  with its controls open; 900 and 1100 px for the desktop layout's edges; 390 and 320 px only
  to see that every action is still reachable (the compact layout is polished later, with the
  owner). The Chromium suite's default window is 1280 px wide (§11).

---------------------------------------------------------------------------------------------------

## 11. Tests

* `cargo test --workspace` needs no network and no terminal. Tests that fetch from the internet
  are `#[ignore]` and say why.
* Property tests (`proptest`): `PosKey::between` ordering; `Item::parse(to_bytes(x)) == x`;
  `Item::parse` never panics on arbitrary bytes; `merge3` laws: `merge3(b, x, b) == x`,
  `merge3(b, b, y) == y`, `merge3(b, x, x) == x` on arbitrary bytes, without conflicts;
  for readable versions of the same doc kind the result always parses. For valid, storable
  item versions of the same id the result must also pass the item writer's checks. A shortcut or `*`
  fallback can deliberately return unreadable input bytes unchanged.
* Store tests: stale writes, two threads and two processes writing, a kill between rename and
  journal append, reconcile after an outside edit.
* Sync tests run against a real `noted-server` on port 0 in the same process, and against a
  `Remote` double that fails at a chosen call, to show the four properties of §7.2.
* Laptop and phone scenario (WP-46): clone the server store onto the laptop with auto-sync off.
  Rename a todo in the offline TUI and tick a stage of that todo through the server's ordinary
  web form. Before sync, each store contains only its own edit. Reconnect and run **one** manual
  TUI sync. The laptop and a fresh GET of the dashboard must both show the new title and stage
  progress, without any phone sync action; synced docs and event logs agree byte for byte. In
  the same-field conflict case, the server value wins and the complete local version can be
  recovered from the laptop (§7.4).
* Server tests drive the router with `tower::ServiceExt::oneshot` and check status, headers and
  parsed HTML; they cover the Host check, CSRF, stale saves and the no-auth refusal.
  **Changed:** The opt-in browser test waits for the dashboard script after native navigation
  before exercising enhanced controls (UI-11).
* TUI tests feed `Msg` sequences to `update` and snapshot `view` on ratatui's `TestBackend` with
  `insta`.
  **Changed (v1.1):** besides the text snapshot there is a styled one, which records the
  colour and the modifiers of each run of cells, so that a lost colour fails a test. Every
  view also has a test that its ASCII frame holds no character outside ASCII.
* **Changed (v1.1):** a redesign changes what a page or a frame looks like, not what it does.
  A test may be changed where it asserts markup, class names or a rendered frame; what it
  asserts about status codes, stored bytes, hashes and events stays. The opt-in browser test
  checks the sizes of D26 with touch emulation on and off.
* CLI tests use `assert_cmd` on a temporary store.
* Fixtures: `tests/fixtures/store-basic/` (a dozen items, two workflows, one archive) and
  `store-damaged/` (missing parent, cycle, bad front matter, stale `state`).
  `tests/fixtures/README.md` lists every item, the trees, the progress numbers that tests may
  rely on and each defect of the damaged store. The items that parse are in the canonical form
  of §4.2. No `.noted/` directory is committed: it is device state, and `Store::open` creates
  it. A test copies a fixture to a temporary directory before it opens or changes it.
  `crates/noted-core/tests/fixtures.rs` checks every fixture path against the shapes of §4.1
  and the blob against its hash and description.
* CI (`.github/workflows/ci.yml`), every build with `--locked`: a `lint` job with
  `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings` and
  `RUSTDOCFLAGS=-Dwarnings cargo doc --workspace --no-deps`; a `test` job with
  `cargo test --workspace` on Linux and macOS; an `msrv` job with `cargo build --workspace` on
  Rust 1.88.

**Changed (v1.2):** the tests of M9. The rules above hold; this says what is added and what
changes.

* **Fixture `tests/fixtures/store-v12/`** (WP-101c; its README section lists the numbers below,
  `crates/noted-core/tests/fixtures.rs` checks its paths and counts). A schema 2 store, written
  by hand in canonical form, with no blob and no `.noted/`:
  * `noted.toml`: `schema = 2`, name `Cluster board`, default workflow `simple`, `[board]
    columns = ["todo", "doing", "blocked", "done"]`, the four definitions of §4.5 and `hpc`
    (`#1d76db`, "High-performance computing").
  * `workflows/simple.toml` as `noted init` writes it (no ids) and `workflows/onboarding.toml`,
    the v1.2 example of §4.4.
  * Nine items (short names; titles in quotes):

    | Item | Kind, place | Labels, rank | Stages (status; needs) |
    |---|---|---|---|
    | N1 "Operations" | note, root | | |
    | T1 "Onboard new user: A. Lovelace" | todo, under N1 | `doing`, `hpc`; `U` | from `onboarding`: Okta done, Slurm in progress (Okta), Mail not started (Okta, Slurm); a resource with a note of two lines |
    | T2 "Onboard new user: G. Hopper" | todo, under N1 | `hpc`, `todo`; none | from `onboarding`, all not started |
    | T3 "Rebuild the login node" | todo, under N1 | `blocked`, `doing`; `k` | Drain done (`zzzzzz`, dangling); Reinstall in progress (Test); Test not started (Reinstall) |
    | T4 "Order spare disks" | todo, root | `blocked`, `hardware` | Quote blocked; Order not started (Quote) |
    | T5 "Renew the TLS certificate" | todo, root | none | Done not started |
    | T6 "Retire the old scratch file system" | todo, root | `done` | two stages, both done |
    | T7 "Order a replacement PSU" | todo, root, `state = "cancelled"` | `todo` | Done not started |
    | N2 "Runbook: Slurm" | note, root | `hpc`, `reading` | none; its body has fenced `rust`, `sh`, `julia`, `toml` and `nosuchlang` blocks |

  * Stage notes of the three multi-line kinds of §4.2 rule 7: T1 Okta, a multi-line basic
    string with a fenced `sh` block; T2 Slurm, a multi-line literal string (it holds `\`); T3
    Test, an escaped basic string (it holds a `+++` line). T1 Slurm has a one-line note.
  * Event logs for T1 (`created`, `stage` events, one `labels` event) and T3 (one event of an
    unknown type, which readers skip).
  * The numbers tests may rely on: 14 docs (1 config, 2 workflows, 9 items, 2 event logs). The
    board: Unsorted T5; `todo` T2, and T7 closed (cancelled); `doing` T1, T3 (T3 also carries
    `blocked` and is drawn in the first of its columns, D21); `blocked` T4; `done` no open
    card, and T6 closed (done). Labels in use:
    `blocked` 2, `doing` 2, `done` 1, `hardware` 1 (not defined), `hpc` 3, `reading` 1 (not
    defined), `todo` 2. Waiting stages: T1 Mail; T2 Slurm and Mail; T3 Reinstall and Test (a
    cycle); T4 Order. T3's layout sets aside one edge: "Cycle: Reinstall needs Test". `noted
    doctor` reports four things, all of T3: the dangling id, the cycle, the started waiting
    stage Reinstall and the two column labels; it reports nothing else.
  * `store-basic` and `store-damaged` stay schema 1 and unchanged; their numbers hold.

Each case below names the package that writes it (PLAN.md, M9) and the file it goes in. A case
is accepted only by its owner; a later package may extend it, never weaken it.

* **Formats** (WP-102a; `noted-core/tests/item_format.rs`, unit tests of `item.rs`,
  `workflow.rs`, `config.rs`, `label.rs`, `events.rs`):
  * `Item::parse(to_bytes(x)) == x` by proptest over the domain of §4.2 (sorted `needs` without
    repeats, canonical labels, whole seconds), with `needs`, `rank`, labels and notes of several
    lines holding `"`, `\`, `'`, `'''`, `"""`, a `+++` line (also CR LF), control characters, NUL
    and no final line break;
  * for any readable file whose written form fits `MAX_DOC_BYTES`, writing the parsed item is
    a fixed point, tested apart from model equality; a compact file just below the limit with
    an unknown array `[0,0,…]` whose written form does not fit: `update_item` with an empty
    patch is `TooLarge` and the file keeps its bytes; `["b", "b", "a"]` reads as it stands, `validate` says nothing of it (class 2;
    `graph::diagnose` reports the repeat, a case of WP-102b), and the bytes written are
    `["a", "b"]`, also by `update_item` of the title alone; a byte-identical
    `save_edited_item` of that file writes nothing and keeps the repeat;
  * the second `~~~markdown` block of §4.2 (the v1.2 item) parses, validates and is canonical;
    the first (v1.1) block keeps its test in `item_format.rs` unchanged;
  * byte fixtures for each value form of rule 7, an empty `needs` left out, the key order of
    rule 4, a lower-case colour, and a schema 1 `noted.toml` written as v1.1 wrote it;
  * `StoreConfig` and `Workflow` round trips; one failing case per rule of §4.4; workflow
    `needs` written sorted; `instantiate` maps `needs` to fresh ids and copies `description`
    into `note`;
  * `Item::needs_schema_2`, `Workflow::needs_schema_2` and `StoreConfig::needs_schema_2` for
    each kind of content of §4.7 and for none, on models built or parsed with that content
    (an empty `[board]`, `[labels]` or workflow `needs = []` is the byte classifier's case,
    WP-102c);
  * `EventKind::Labels` round trip with its order of keys, and an unknown event type still
    read and skipped;
  * `Color` parse and display; `Color::ink` reaches 4.5:1 for every colour (proptest); a
    `[labels.NAME]` without `color` reads and writes.
* **Stage semantics** (WP-102b; `noted-core/tests/graph.rs`, todos built in code):
  `effective_needs`, `waiting_for`, `cycle_groups`, `diagnose` and `check_change` on a chain, a
  diamond, two separate parts, a dangling need, a self need, a repeat, two cycles that share a
  stage (one group), two separate cycles (two groups), a duplicated stage id (the first wins)
  and T3. `check_change`: each refusal of §4.3 "The lock", old damage not refused, the repair
  steps of T3 each allowed, reset to `not_started` and removing a need always allowed, the
  witness of a closing need (shortest chain, list order). `next_stage` skips waiting stages and
  falls back to the first unfinished one. `cycle_groups` on 5,000 stages in a chain finishes
  (no time is measured).
* **Schema** (WP-102c; `noted-core/tests/{store,schema}.rs`, `tests/operations.rs` for the
  op-wide rules):
  * opening, reading and indexing a copy of `store-basic` change no byte; schemas 1 and 2
    open; `schema = 3` is refused with the message of §4.7;
  * `Store::write`, `apply_batch` and `install_pull` give `NeedsSchema` for schema 2 content
    under a schema 1 `noted.toml` and `SchemaDown` for a `noted.toml` that lowers the schema,
    and write nothing; hand-made schema 2 content already on disk is read;
  * `required_schema` on bytes: 2 for an empty `[board]`, an empty `[labels]` and a workflow
    stage with `needs = []`, 1 for an item stage with `needs = []`;
  * `Store::inconsistent_docs` on a schema 1 copy of `store-basic` with one hand edit each:
    a `[labels.x]` table, an empty `[board]` and an empty `[labels]` in `noted.toml` name
    `noted.toml`; a workflow stage with `needs = []` or an `id` names the workflow; an item
    stage with `needs = []` names nothing, one with a need or a note of several lines names
    the item; a store synced at schema 2 whose `noted.toml` alone was lowered to 1 by hand
    names the unchanged item with a note of several lines; a schema 2 store gives nothing;
  * `ops::raise_schema` on a copy of `store-basic` with a stage `needs` written by hand (item
    only) and on one with a label table written by hand into its schema 1 `noted.toml`
    (marker only): one write of `noted.toml` with `schema = 2`, no other byte changes (the
    hand-written table kept); on a consistent store it writes nothing; with `noted.toml`
    changed between its read and its commit it plans again and raises the new bytes; with
    the head moving on every plan it gives `Stale` after `MAX_PLAN_ATTEMPTS` plans and writes
    nothing;
  * `ops::schema::raise`: the first op that writes schema 2 content adds `schema = 2` to the
    same batch; with a stale `noted.toml` it writes nothing (no item, no event, no config);
    `update_item`, `save_edited_item`, `create_item` from a template and `save_workflow` each
    raise on a copy of `store-basic` (exact paths and bytes); a module test of `raise` on
    three representative batches of a schema 1 store: one without `noted.toml` gets a
    hash-checked `noted.toml` with only `schema` changed, one that writes `noted.toml` gets
    `schema = 2` in that same entry (no repeated path), and one that holds `noted.toml` as a
    `Check` gets that check turned into a write with the same hash. WP-102c calls no op of
    WP-107a … c (their bodies come a wave later); the first use of each of those ops is
    tested by its own package under "Ops" below;
  * `Store::init` gives a schema 1 store whose `noted.toml` equals the bytes of
    `StoreConfig::new`, and a v1.2 op that writes no schema 2 content leaves it schema 1;
  * the lock in the shared write path: `set_stage` and `save_edited_item` that start a waiting
    stage are refused with `Waiting` and write nothing; `update_item` (which changes no stage)
    on a todo that already has a started waiting stage (retained damage, §4.2) is not refused,
    and neither is a label-only edit of it by `update_item` or `save_edited_item`; the lock
    looks at the final todo: a `save_edited_item` that finishes a prerequisite and starts its
    dependent in the same save is allowed, one that adds an unmet need and starts the
    dependent in the same save is refused with nothing written, and reopening a finished
    stage that others need is allowed and changes no other stage;
  * the labels event in the shared write path: `update_item` and `save_edited_item` that change
    the labels append exactly one `labels` event with the right `added` and `removed`, and
    write exactly the item and its event log; one whose label set does not change (the labels
    reordered or written again, or only the body changed) appends none and writes the item
    alone; `save_edited_item` of identical bytes writes nothing, as in v1.1;
  * an archived blob's description says `"schema":1`.
* **Graph layout** (WP-104; `noted-core/tests/layout.rs`): `layout` on a chain, a diamond, a
  long edge (its bends), two separate parts, a cycle (the broken edge, no bends), two cycles
  sharing a stage, a duplicated id and T3 ("Reinstall needs Test"); a chain of N stages with an
  extra need from the first to each later one gives `None` once the nodes would pass
  `GRAPH_MAX_NODES`, decided before allocation; `position` of an index that is not a stage is
  `None`; a proptest: every stage placed once, every unbroken edge joins neighbouring layers
  through one bend per layer, the broken edges are exactly the later-to-earlier edges inside
  cycle groups, and two runs give equal results. For D38 test parent only, children only and
  both against exact layers, rows, shifted stage and bend positions, and ordered `link_edges`.
  Include zero stages (`Here` only with links), independent stages with no needs, exactly 8,
  9 and `usize::MAX` children (one accurate overflow), and a layout with bends, children,
  overflow and parent at exactly 200 nodes, then 201 (`None`). The relation edge count is
  visible child rows plus parent presence, independent of local fan-out. Prove the bounded
  `tracker_links` projection on a temporary index with interleaved notes, tied positions,
  a note parent, missing parent, parent cycle and an ordinary child of a cycle member;
  check both directions, own progress rather than roll-up, exact total and retained prefix.
* **Index** (WP-105; `noted-core/tests/index.rs`): `board` and `column_of` on `store-v12` give
  the numbers above; `labels` and `labelled` the label counts; ranked open cards before
  unranked ones, ties by id; the closed half by `updated`, newest first, ties by id, whatever
  the ranks, with two closed cards of the same `updated` second ordered by id and a closed
  card dated in the future above one written now; a todo whose last stage is ticked moves to
  its column's closed half and, set back, returns to the open half at its rank; a cancelled
  and a reopened todo likewise, and a cancelled todo whose stages are all done stays in the
  closed half (as done) when its cancellation is cleared; `waits_for` and `current_stage` for each todo; after every step of a series
  of v1.1 ops and direct writes, `Index::apply` equals `Index::build` in these fields.
* **Merge** (WP-106a; `noted-core/tests/merge_{docs,items,laws}.rs`): every row of the case
  table of §7.3 with its exact result bytes, conflict keys and parked bytes; `needs` as sets
  (A→B→A with a dangling need: the kept cycle); a repeated need in two separate tests: local
  `needs = ["b", "b"]` on stage A and a remote equal to the base gives the local bytes by the
  raw shortcut, repeat and diagnostic kept, while the same local with a remote that changed
  only the title gives a structural result whose A has `needs = ["b"]`, also when the remote
  renamed A as well; a stage note by lines; `[board] columns` by the
  list rule (additions on both sides, a removal on either, a one-sided reorder taken, both
  reordering to the same order: that order and no conflict, both reordering differently: the
  remote order and a conflict); `schema` the higher of two; a `noted.toml`
  whose raw shortcut gives the lower schema in both directions (the merge returns it; the
  install refuses it, WP-106b); workflow stages by id and the `*` fallback for a result that
  `Workflow::parse` rejects; a stage ticked on one device while the card is moved (labels and
  `rank`) on the other merges without a conflict and keeps both; the merge laws of §11 for
  readable schema 2 versions.
* **Sync** (with a real server; WP-106b in `noted-sync/tests/sync.rs` and the server's API
  tests in `noted-server/tests/sync_api.rs`: the header, `check_info`, the two inconsistent
  stores as far as a pull goes, the order of push and pull and the PUT's refusals, the first
  case of the checkpoints of a raise (a refused preflight), the dry run of a raise and the
  idle sync; WP-106c in `noted-sync/tests/schema.rs`, and in the unit tests of
  `engine/checkpoint.rs` where a case needs a test point: the clone, the interrupted raise,
  the other checkpoint cases (a refusal by the store, its retry and its detach), the
  recovery, `restore_conflict` and the version matrix):
  * every request of a v1.2 client carries `Noted-Schema: 2`; a schema 2 server answers a
    request without it, with 1, with `two`, with an empty value or with the header twice
    `400 schema_required` with the message of §7.1, on every route of `/api/v1` (`events`
    included) and every method, and passes `3`; a request with a bad token and no header is
    a 401, on a schema 1 and a schema 2 store; a v1.1
    client built from `8816edc` (the opt-in version matrix, WP-106c) reports it as a plain error;
    refused at `info` it writes and clears no checkpoint, and refused at a write after its
    `info` passed (the server was raised meanwhile) it clears that write's checkpoint only,
    while an older unanswered attempt stays in `sync/unacknowledged.json`;
  * `check_info`: a server whose `max_schema` is below the local schema is refused before
    anything is written; an `Info` without `max_schema` counts as 1; it reads no doc;
  * a local inconsistent store, each case of "Schema" above (also the one where only the
    marker changed): `Inconsistent { server: false }` naming the doc, after `info` and
    before any other request; no checkpoint, base, cursor or synced byte changes;
  * a server's inconsistent store (a schema 1 server store with a hand-edited item that needs
    schema 2, and one with a hand-added label table in its `noted.toml`): for the item the
    pull takes `noted.toml` once, is refused again, and finds that the server's marker does
    not allow the item; the marker itself is refused at once and not retried; both stop
    with `Inconsistent { server: true }`, whose
    message names the server's store and `noted doctor --fix`; nothing is installed, and
    base and cursor stay before the change; a dry run of the same sync stops with the same
    error and writes nothing; `clone_store` of either leaves no store at its destination;
  * push sends `noted.toml` first, before blob bytes; a `412` on it, no answer to it, and a
    `noted.toml` changed between the plan and the send each end the round with nothing else
    sent, no blob included (the config 412 then an item PUT case, and a refused `noted.toml`
    with a blob to upload); pull installs `noted.toml` before any doc; a PUT of a
    schema 2 doc under a schema 1 server config is `422 needs_schema`, one that lowers the
    schema `422 schema_down`, both written nowhere;
  * `clone_store` of a schema 2 server; a clone of a server holding `store-v12`, one finding
    of T3 repaired by an op (the dangling need removed) and a sync, with the other three
    findings still there: nothing is refused and both stores end equal; an interrupted raise
    (the process stops between the config and the item) finishes on the next run; `restore_conflict` of a parked `noted.toml`
    of schema 1 into a schema 2 store is `SchemaDown`, writes nothing, leaves no
    `restore.json` or `restore.before`, and keeps the parked copy;
  * the checkpoints of a raise: a feed with an item that needs schema 2 on its first page and
    the `noted.toml` that raised the server on its second (`info` saw 1): the item's
    preflight refuses before any stage, checkpoint or park, `noted.toml` is taken, the item is
    installed and the cursor ends after page 2; a merge whose result needs schema 2, refused
    by the store after its park (a hand edit lowers the local `noted.toml` at the `Park` point
    of the checkpoint tests): stage, receipt and checkpoint are gone, the park stays under its
    id and `status` lists it, and the local file is unchanged; the same refusal with the item
    replaced by another writer after the refusal and before the detach (a test point of
    `engine/checkpoint.rs`), then the process stopped and started again: the newer live bytes
    and the parked draft are both there, with the path's base and the cursor from before the
    change; the retry takes the server's `noted.toml` (equal to the base, so the
    lowered local one stays) and is refused again, and since the server's marker allows the
    item the sync stops with `Inconsistent { server: false }` naming an unchanged item with a
    note of several lines elsewhere in the local store (without that item: `NeedsSchema` for
    the merged path), with that path's base, the cursor and the synced bytes unchanged; the
    server's `doctor` finds nothing, and a sync after the local `doctor --fix` completes; a crash
    before and after the adoption of a pulled `noted.toml` (with and without a receipt) and
    of a pushed one; a recovery whose install the rules refuse keeps the park and plans the
    change again from the cursor; a dry run of a raise projects `noted.toml`, reports the
    item as pulled and writes nothing;
  * an idle sync of a copy of `store-basic` leaves every synced doc byte for byte as it was
    ("unchanged" compares synced docs, not `.noted/`);
  * the opt-in version matrix (`#[ignore]`, needs the v1.1 binary built from `8816edc`): v1.1
    client and v1.2 server, v1.2 client and v1.1 server, v1.1 opening a schema 2 store.
* **Ops** (`noted-core/tests/ops_{stages,labels,board}.rs`):
  * WP-107a: `set_stage` gives `Waiting` for each status but `not_started` and may reset to
    `not_started` (`todo tick` and `advance` are actions of the CLI and the page, tested by
    WP-109b and WP-113a); `SetNeeds` sorts,
    dedupes and refuses an unknown id, itself, more than `MAX_STAGE_NEEDS` and a cycle (the
    witness); `Remove` takes the stage out of every `needs`; `SetNote` and
    `set_resource_note` store the three note forms; `edit_workflow` gives ids on the first
    `needs`, addresses a stage by `StageKey::Id` (stale when the id is gone) and by
    `StageKey::Row` (stale when the row's stage changed), and leaves todos unchanged (D8);
    `set_resource_note` with the first note of several lines on a copy of `store-basic` (not
    on `store-v12`, which is schema 2 already) writes the item and `noted.toml` with
    `schema = 2` in one batch (exact paths and bytes);
  * WP-107b: `set_labels`, `define_label` (no colour, `--color none`), `rename_label` and
    `delete_label`: one `labels` event per item whose labels changed; a rename onto a column
    name or the same name is refused; rename and delete change every carrier present at run
    time and `noted.toml` in one batch; a stale config hash is `Stale` at once with nothing
    written, also when `noted.toml` changes while the op plans; a carrier added or changed
    between the scan and the commit is found by the next plan and changed too; with the head
    moving on every plan, `Stale` after `MAX_PLAN_ATTEMPTS` plans and nothing written; the
    visitor of the scan calls nothing that takes the store lock; the offline outcomes of §7.3 (rename against
    a new carrier, delete against a changed definition); `define_label` refuses more than its
    limits; `define_label` on a schema 1 copy of `store-basic` writes one `noted.toml` with
    the definition and `schema = 2` (one path, exact bytes);
  * WP-107c: `move_card` writes the item and, when its labels changed, its event log, and
    nothing else (exact paths; a reorder in one column writes no event); no stage and no state
    change; it refuses a note and a label that is not a column; a closed card (T7 cancelled,
    T6 done) moved to another column with any slot changes its column labels only, keeps its
    rank byte for byte, and is neither stale for a gone anchor nor refused with `NoRank`; a
    closed card is never a neighbour (a move to the top of a column whose only other card is
    closed and ranked `0` fits) and never an anchor (an anchor closed since the index was
    taken is stale); `Stale`,
    writing nothing, for a changed card, a changed `noted.toml` (config hash) and an anchor
    that left the column's open half (moved to another, closed, deleted); not stale for an anchor whose
    text changed or a card that arrived in the column after the index was taken, where the
    card lands next to the anchor as it now is; a move given an index whose seq is behind the
    head (a neighbour moved through `ops` meanwhile) plans again and its rank fits the column
    as stored; a move to `Top` given an index from before `id1`, the column's only ranked card
    at `(0, id1)`, was moved to `End`: the stale index has no gap, the head is checked before
    `NoRank` is returned, and the new plan fits and writes. With the head unchanged, a hand
    edit of that endpoint to `U` also makes the move fit; an oversized replacement of the
    anchor gives `Stale` at its path with its live hash and no writes. `Before(a)` with `a` also the right
    neighbour puts `a` in the batch once; an open card `Before` or `After` itself is `Invalid`
    and writes nothing; a module test of the private planning loop gives `Stale` after
    `MAX_PLAN_ATTEMPTS` plans when the head moves on every plan; the gap rule, including tied ranks `(U, id1)`, `(U, id2)` with an id outside them
    (`NoRank` naming both) and adjacent keys; when neither endpoint fits by id, the gap
    from `A` to `A00` uses `A0`, and the gap above `00` uses `0`; a column whose only ranked card is `(0, id1)`
    and a card `id2 > id1` moved to `Top` and to `Before(id1)`: `NoRank { before: None,
    after: Some(id1) }`, and neither card nor any event log is written; after `id1` is moved
    to `End` the same drop fits; `CardSlot::Rank` restores a rank exactly (Undo);
    `move_card` of a card that already needs schema 2 (a need written by hand) on a schema 1
    copy of `store-basic` writes the item and `noted.toml`, its check turned into the raise
    (exact paths and bytes), and raises it once;
    `set_columns` refuses more than its limits and a stale config hash; `board_init` on
    `store-basic` places every open todo by its work state, refuses a stale config hash, and a
    second run writes nothing.
* **Highlighting** (WP-103; `noted-highlight/tests/`): the language list and its aliases
  (the 18 rows of §5.7 in order, `md` and `markdown` included, `java`, `lua`, and `cuda`,
  `cu`, `cuh` resolving to `cpp`) are pinned; fence info strings resolve as §5.7 says,
  `{python}`, `{.python}`, `.python` and `{julia, echo=false}` included; one
  sample per language gives the kinds a snapshot pins; tokens from a resumed `LineState` equal
  those of a run from the start (proptest over split points); spans cover each line exactly;
  past the budget and over `max_line` the text is plain and complete, and a line over
  `max_line` leaves the state as it was, except a fence line over it, which opens or closes
  its fence and is charged at most `max_line + 1`, and opens it in a language only when the
  language word ends within `max_line` (one opener each side of the bound); `DocState` with open, closed, unclosed,
  tilde, quoted, nested and slow fences, a fence after a list marker (``- ```rust``,
  ``1. ```rust``, ``10) ```rust``; ``-```rust`` without the space opens none), a closing line
  with another number of `>` markers than the opener (no closer), a quoted fence ended by a
  line with fewer `>` markers, a fence whose grammar fails (plain to its closing line,
  Markdown after it) and a fence line indented by four spaces (opens a fence, as accepted);
  `- text` gives Mark for `-` and Plain for `text`; `LineState`, `DocState` and `Budget`
  implement `Debug`; the scope table maps each row of §5.7. `tests/profile.rs` (WP-103) checks the `opt-level = 3` overrides of §3. No test
  measures time.
* **Editor core** (`noted-tui/src/editor/`, module tests; no terminal, store or clock):
  * WP-108a: `Buffer::new(t).text() == t` (proptest, CR, LF, CR LF, NUL, with and without a
    final break); `"a\n"` has two lines and `""` one, and the last break is deleted, inserted
    and undone through ordinary ranges; `clamp` (a missing line, a column past the end, a
    column inside a character), `end`, `is_empty`, `Pos::advance` and `normalize_paste`;
    `slice` and `replace` with unordered and out-of-range endpoints; equality ignores the
    revision; an empty or identical replacement keeps the revision, records nothing and keeps
    redo; `first_changed` (every line below the answer as it was at `since`, `None` when no
    line differs); through a driver, the history groups of §9 (typed run, deletion run, a
    selection replace is two groups), `begin` ending an open group, undo and redo closing one,
    a group without changes dropped, undo's cursor the one given to `begin` and redo's the end
    of the group's last change; the bounds `EDITOR_HISTORY_STEPS` and `EDITOR_HISTORY_BYTES`
    counting undo, redo and the open group, and a group over the byte bound dropping every
    older one;
  * WP-108b: every motion, range and text object of the vim table, with counts, on text with
    wide characters, tabs and control characters (cursor to cell by display width), and on a
    text whose last line is the empty line after a final break; a count of 1000 gives one
    range. Check both ordered ends and inclusive `lines`, including identical deletion bounds
    for different line selections at EOF. Cover the column-0 and counted last-word exceptions,
    empty-line stops, odd/even escapes, blank paragraphs, nested parentheses, clamped counts
    and overlapping literal search both ways. In `head\ntail\n` from `t`, operator `w` takes
    `tail` with `lines = None`; counts 2 and 1000 take `tail\n` with `lines = Some((1, 1))`.
    Deleting that line leaves `head\n`, including its final empty line; from `a` in `tail`,
    count 2 takes only `ail`, characterwise. From the first space in `a  `, `aw` is `None`
    and `iw` takes both spaces; in `a  \n\nb` and `a  \nb`, `aw` takes `  \n` and `  \nb`
    respectively;
  * WP-108c: a table-driven test with a row for every entry of both key tables of §9 (start
    text and cursor, keys, expected text, cursor, mode and register), with rows for `G`, `dd`,
    `o` and `p` on the empty last line, `1000dd` undone by one `u`, a movement that ends a run
    without vim (real keys), and `.` after its group was dropped from the history: operators over motions,
    `.`, Visual, search, the `:` commands, digits as counts and as text; `Editor::key` with a
    page of 10 and of 30 rows moves by that page. Drive real keys from `a` in `a b cc dd`:
    `cwX<Esc>` gives `X b cc dd`; `c2wX<Esc>` and `ceX<Esc>` each give `X cc dd`. From `t`
    in `cat bat song`, `cwX<Esc>` gives `caX bat song`; from the first blank in `a  b`, it
    gives `aXb`. From `t` in `head\ntail\n`, `yw` yanks characterwise `tail`, `y2w` yanks
    just the line `tail`. With a populated register, `daw` on trailing blanks without a stop
    changes neither text nor register. Check `dj`/`dk`
    at their limits (no edit, register or history change), EOF linewise yank/delete and put
    using `lines`, and `de`/`ye`/`ce` on the `b` in `a\nb\n` (characterwise register `b\n`).
    Check the wanted cell across a short line and back, and `$` then consecutive vertical moves;
  * WP-108d: `HighlightCache` after any edit equals a fresh run (proptest); an edit near the
    top re-highlights only to the met state (counted in lines, not time); `behind()` after a
    `None`; a line over `max_line` is plain. A text of 900 KiB with a line of 150 KiB placed
    where the first call's budget runs out (short lines before it leave less than
    `max_line` of it) and a fenced `rust` block after it: asking for a line after the long
    one, each call with a fresh `Budget::bytes(HIGHLIGHT_MAX_BYTES)`, returns `None` on the
    first call and `Some` on the second, `behind()` is then false, the long line is one Plain span and the
    block after it is coloured as without the long line; the measure is the number of calls,
    not time.
* **Dashboard** (`noted-server/tests/`, with `oneshot`):
  * WP-110a (`tests/frame.rs`, `tests/activity.rs`): the navigation with "Labels";
    `/label-colors.css` linked after `/static/app.css`; `editor-glue.js` only where
    `Layout::editor` is set; `label_pill` with `l-NAME` only for a defined label with a colour;
    `sidebar` markup; `editor_field` markup as §10.3 "Editor field" says, with and without a
    preview; `state_words` and `state_badge` for each `WorkState`; the timeline's sentences,
    day headings and folding for a log with each event type, a removed stage, and a stage
    event beside a state event; each entry with its actor, a `<time datetime>` and, for a
    stage or resource that still exists, a link to its entry; the same log with a `labels`
    event drawn under two label definitions (one with a colour for the label: the pill has
    `l-NAME`; one without: the neutral pill). At `now = 2026-12-16T12:00Z`, a `02:00Z` event
    that day is Today at 02:00 in UTC and Yesterday at 18:00 in America/Los_Angeles.
    When several transitions share an actor and instant, adjacent compatible stage/state pairs
    fold, but an earlier standalone finish, a standalone reopen and a later nonfinal stage keep their own rows.
    When Item switches to this timeline, replace `legacy_activity_skips_typed_labels_before_counting`:
    the typed labels row then appears and counts once;
  * WP-110b (`tests/render.rs`): the fences of N2 (`rust`, `sh`, `julia`, `toml` highlighted,
    `nosuchlang` plain); a `{python}` and a `{julia, echo=false}` fence highlighted, and a fence
    inside a list item; past the page budget the rest of a block is plain inside the same
    `pre.syn-code`, and one budget covers body, stage notes and resource notes; ammonia keeps
    `syn-code` and the `syn-*` classes and drops any other class that v1.1's allowlist does not
    keep (`a.broken` and the other v1.1 classes stay); the contrast test of §5.7 for
    every `--tok-*` in light and dark;
  * WP-110c (`tests/assets.rs`): an asset request with `br`, `gzip`, both, none and `q=0` gets
    the right bytes, `Content-Encoding`, `Vary` and ETag, and a 304; `/static/app.css` holds
    the nine files in order and `/static/app.js` the three; `shots.mjs` runs on a copy of
    `store-v12` (opt-in);
  * WP-112 (`tests/{board,todos}.rs`): the board's columns and "N more" (also in Unsorted,
    plain text), for each half on its own; the closed half (Q9): a `<details data-closed>`
    without `open`, "Closed (N)", T7 with "Cancelled" and T6 with "Done", the closed cards in
    `updated` order, no "cancelled todos are not shown"; a closed card's "Move to" has no Up
    and Down, and its post moves it to the other column's closed half with its rank unchanged; a card's content and no stage button; each "Move to" without JavaScript
    redirects with `moved`, `hash`, `from`, `was`, writes the item (and its log when the labels
    changed) and no stage; GET `/board`, then a change through `ops` (the card, the columns, or
    the anchor to another column), then the POST of the form read from that GET is 409 and
    leaves `noted.toml`, every item and every log as they were, while a change of the anchor's
    title between GET and POST does not stop the move; the form and the set-up button carry
    the `noted.toml` hash of the page, and a set-up post with an old hash is 409; `CardAnswer` with `Accept: application/json`; Undo with the
    redirect's hash restores column and rank; move → another device's move → Undo is 409 and
    writes nothing, and the board then shows the message without Undo; a `NoRank` drop is 422
    with the neighbours named; a move into an empty column, to its top and to its end; the
    set-up button; the columns form and its 409 and 422s; a column's pill links to
    `/labels/NAME` (that page answering 200 for a column is WP-114's case); `/todos` with
    "Label", pills, the advance button and "waiting";
  * WP-113a (`tests/stages.rs`): the stages section of T1 and T3: the tracker (nodes as links
    to entries, edges, the cycle line, no `style`, marker ids with the item id), an empty
    tracker region on unmodified T5, the list fallback when `layout` is `None`. On a copy,
    put T5 under T1: follow the rendered child href with GET, then the parent href back;
    assert the destination ids, accessible names, state/progress and no copied stages. Add
    enough todo children for overflow; follow its href and resolve the fragment to the
    current item's actual children, including omitted todos. Repeat using the over-bound
    HTML list; assert no changed paths or journal advance across navigation. Also check
    a stage-less linked todo. Stage entries: the entry of `next_stage` open, or the one
    `stage` names; a waiting stage's checkbox disabled and a post to start it 422 "waits for";
    `advance` 422 when every open stage waits, writing no path; a reset to `not_started`
    allowed; needs saved and
    a cycle 422 with the witness; the stage text page (200, 404, save, 409 with typed and
    current text, 413/422 for a long text, empty removes, a note with NUL through
    `escaped_text`, the editor field with `editor-glue.js` linked); a note with a fenced `sh`
    block saved by the plain form, shown again unchanged in the form and rendered with `syn-*`
    spans in the entry; on the item page, a body that spends the page's whole budget before
    that stage leaves the stage's block plain and complete (the budget is the page's, not a
    second one), and a stage note's `noted:` link to an existing item is a link and one to a
    missing item has `broken`; the moved stage tests;
  * WP-113b (`tests/tree_items.rs`): the item page's sections in order and the sidebar with the
    attributes only; resource cards (rendered note, host, archive state, a local
    `/blobs/{sha256}` link on a copy of `store-basic`, which has the blob; nothing from another
    origin); the resource note page as the stage text page; a title-only save keeps CR LF, a
    lone CR and NUL, a changed body is stored with LF only; `/tree` rows with pills; the edit,
    new and note pages link `editor-glue.js` and no other item page does;
  * WP-114 (`tests/{labels,workflows,search}.rs`): every label route with each answer of §10.2,
    `/labels/NAME` 200 for a column label that no item carries and that is not defined;
    rename and delete with counts, a stale form writing nothing (409 with the submitted new
    name kept), a carrier added through `ops` between the GET and the POST of a rename
    renamed too and the POST redirected, a rename onto a column refused;
    `/label-colors.css` with `Color::ink`, an ETag and a 304, neutral for a label without a
    colour; workflow rows by `stage_id`, a new row's id, a removed row leaving every `needs`,
    a mixed-id native no-change save preserving exact bytes and absent ids, missing or misaligned
    vectors refusing even on resubmit; stale stage and label forms after target deletion (409)
    and a rename after the last carrier leaves (404) keeping their inputs and writing nothing;
    an id-less row keeping its draft on 409, needs/up/down with their 409 and 422; todos made
    from the workflow unchanged; a form with NUL in one description and a literal `\0` in
    another saves both, a missing escape flag keeps a literal `\0`, and a bad escape returns
    422 with the typed descriptions and no write; search hits with pills;
  * WP-118a (`tests/preview.rs`): `POST /preview` 200 with `no-store`; 401 without a session,
    403 without CSRF or from another site, 415 for another content type, 413 for an encoded
    body over the limit, 422 for a bad `\0` escape; with `escaped_body=true` a NUL (sent as
    `\0`), a literal `\0` (sent as `\\0`) and CR LF give the same text as the save of the
    stage note form with `escaped_text=true` (one test posts both), and an invalid escape is
    422 on both; an unknown `item` renders as none; hostile
    Markdown is escaped; code is highlighted; a page without JavaScript reaches the preview by
    its form button;
  * every new page (each page package for its pages): the CSP header of §10.1, no `style`
    attribute outside SVG presentation attributes, no `<script>` without `src`, no `src` or
    stylesheet `href` to another origin, and the `data-` hooks of §10.3 it is said to carry.
* **Browser** (opt-in, `#[ignore]` as before; Chromium and Node; no package runs Firefox or
  Safari, which are the owner's check, Q13). Each
  page package looks at its own pages with `shots.mjs` (PLAN.md M9 "Look at it"); the browser
  test itself is WP-118b's and runs once all pages are in (`tests/browser.mjs`):
  * the v1.1 checks of WP-84, with the advance form on `/board` (gone in v1.2) replaced: the
    live update, the reconnect, use without JavaScript and the stale form are checked on the
    card's "Move to" form and on the advance button of `/todos`;
  * at 320, 390, 768 and 1280 px, light and dark, touch emulation on and off: no CSP violation
    with the editor on and off; no horizontal scroll at 320 px; sidebar 320 px from 900 and
    360 px from 1200 with Move, Add label and Delete open, their fields stacked across the
    width; a 390 px shot with them open;
  * the editor: text typed is stored as typed; the three switches and their remembered choice;
    a bundle that fails to load leaves an editable textarea; `:w` through the Save button,
    `:wq`, `:x`, `:q` refused when the title alone changed, refused on a 409 page, `:q!`
    leaves; `Esc` does not reach the page; two description fields of one workflow form: a change
    in the first makes `:q` in the second refuse, `:w` in the second saves both texts with one
    POST, also after one was turned off and on; on a stage note page whose note holds a NUL
    (`escaped_text=true`), the preview shows the NUL's replacement character and not the two
    characters `\0`;
  * the live preview: a request when the page opens, after typing, none with preview off, a
    late answer dropped, scroll in proportion, the plain Preview button without JavaScript;
  * token colours: for a keyword, a string, a comment, a number and a heading, the computed
    colour in the editor equals the one in the rendered preview, in light and dark;
  * the board: a card dragged to another column, and within its column, is there after a
    reload; Undo puts it back; "Move to" without JavaScript; a closed half opened stays open
    after a live refresh and a reload, and a dragged closed card shows in the target's closed
    half;
  * the item page: options of one stage left open with a typed change, another stage ticked
    elsewhere (another tab, nothing acknowledged in this one): the tracker and that stage's
    summary follow live, the open form keeps its text and, submitted, gets the 409 of its
    original hash; the same with the other stage ticked in this tab (acknowledged): the
    tracker, the summaries and the stage forms without a draft follow, the open form is kept.
    After a second refusal, Return focuses the original control and its next submission stays
    enhanced. After successful Apply, focus follows the replaced quick checkbox or advance
    button even when its displayed value changes; a sibling draft keeps its original hash;
    a page rendered again with `data-unsaved` is not replaced by a change made elsewhere and
    says "changed elsewhere"; a stage node opens its entry without JavaScript. Follow child,
    parent and overflow links by keyboard without JS at phone width. With JS and Options
    holding a draft, change a linked child's title elsewhere: graph and link list follow,
    draft and original hash survive. Add/remove the only link on a no-needs todo: the
    tracker appears/disappears while its hook and the children anchor survive;
  * a resource card with a rendered note and a working local archive link.
  Safari is not covered (Q13).
* **TUI** (`noted-tui/tests/`, driving `update`, snapshots with `insta`):
  * WP-111a: verify a styled panel name leaves the focused border and count styles intact,
    and has no colour with `NO_COLOR`; text and styled snapshots of the frame at 120×40, 80×24 and 40×12, with
    `ui.ascii` and `NO_COLOR`; rounded panels, the focused one in the accent colour; below 60
    columns only the focused panel, and switching it keeps the selection; the status line; no
    reversed cell and no background colour; fenced code in a rendered body coloured within the
    budget and plain after it;
  * WP-111b: the routing order of §9 "Keys (v1.2)": a confirmation's `n` cancels and replays
    nothing; Search takes `:cTn34` as text, opens Commands on `Ctrl-P` and Help on `F1`, and
    its hint row ends `Ctrl-P commands · F1 help`;
    outside text input `:` opens Commands and `3`/`4` change the view; Help scrolls with
    `Down`, `Up`, `Home`, `End`, `PgUp`, `PgDn`; the command section lists `app::available`
    for the focused panel and selection, filters by words ignoring case, an empty filter
    lists all, `Enter` replays through `handle` (one action each in Tree, Todos and Item), `Esc`
    and `Backspace` on an empty input close it; a pick list toggles with `Space`; no key has
    two actions in one view;
  * WP-101b: `Effect::LoadWorkflow` answered through `perform` and through the event loop's
    local I/O with the slug and `Some((workflow, hash))` or `None` (it calls the v1.1
    `ops::load_workflow`, so the skeleton wires it for real);
  * WP-111c: `Snapshot` and `Shared` carry `noted.toml` and its hash after a refresh; the new
    `OpRequest`s reach their ops in `mutate` with the hashes, index and seq they carry (a
    `MoveCard` queued before a change of its card or of `noted.toml` gives `Stale` in the
    worker and writes nothing; `mutate` reads no current hash); `noted tui` resolves `[ui] vim` local over user
    over default, and `TuiOptions::default()` has vim off;
  * WP-115: Item snapshots of T1 and T3 (graph, cycle line, list when the graph does not fit)
    at the three sizes, coloured, plain and ASCII; also draw the copied T1 with T5 moved
    under it. Drive real Item selection and Enter from parent to child and back, including
    the no-needs case and narrow/over-bound list. With >8 children select overflow and
    assert focus and actual child id in Children. Verify no op or changed paths on any
    navigation; the same stage keys still act only on the selected stage. Include the linked
    copy in the M9 frame checks. T1 Okta's note drawn with its `sh` block coloured; `n` saves
    `SetNeeds` with the hash shown; the messages for `Waiting` and
    `StageCycle`, the `Waiting` one from a real status write on a waiting stage of T1 through
    the worker, after which the store holds the same paths and bytes as before; `s` may reset to `not_started`; `e` sends `Msg::OpenText` for the focused
    stage or resource with the hash shown (the editor that opens is WP-116b's); `T`, `c` and `#`;
    `Tab`; the command section of Item, for each panel, lists what `offers` accepts and each
    entry replays through `handle` (a table over every entry);
  * WP-116a (the body, as in v1.1): every script of `tests/editor.rs` passes,
    `composer_and_preview_frames` changed as below; after it no `noted-tui` source names
    `ratatui_textarea`; at 100 columns the editor opens split with the preview, below 100 on the text, `F2`
    switches the preference or the pane, a resize keeps the rule; the preview is cached by
    target, revision, width, seq and theme and never computed in `update`, follows the text
    after `Msg::RefreshEditorPreview`, a preview of an older revision is not shown, and a
    new index in which a `noted:` link of the unchanged text now resolves renders it again; a styled
    snapshot while typing in a fenced `rust` block shows its tokens coloured, with a spent
    step budget the lines not reached are plain and `animating()` is true until they are, and
    a nested fence is drawn as `DocState` reads it;
    vim scripts beside the old ones; `:` and `Ctrl-P` in the editor open no command section (§9);
    snapshots at 100×30 and 50×20; compare drawn cursor cells with the motions' display columns
    on a wrapped line with a tab, a control, a wide character and a combining mark;
  * WP-116b: a stale save of an `Id`
    target finds the stage again, also when two stages with empty descriptions exchanged rows
    elsewhere (the text goes to the stage with that id, not to the row), of an `Id` whose
    stage was deleted keeps the text (`the stage is gone`), of a `Row` target keeps the text
    and is not retried, of a gone template keeps the text; a reply marks saved only the text it carried; each
    `TextTarget` saves through its op with the hash it was opened with (T1 Okta's note, a
    fenced `sh` block added, saved and then drawn coloured in Item); a text is unsaved while
    `text()` differs from the bytes loaded or last saved; each text loaded (another target,
    or the text read again after a stale save) gets a new `HighlightCache`; then the
    dependency removal of §3;
  * WP-117a: Board on `store-v12`: `▸ Closed (1)` under `todo` and `done`, folded; `z`
    unfolds every column and shows T7 with `⊖` and T6 with `●` (`[-]`, `[x]` with ASCII), and
    folds again; folding with a closed card selected selects the last open card; `J`/`K` on a
    closed card send nothing and are not offered; `H` on it sends `MoveCard`; Board `H`, `L`,
    `J`, `K`, `m` send `MoveCard` with the card's hash shown,
    `Shared::config_hash`, `Shared::index` and `Shared::seq`; `I` sends `BoardInit` with
    `Shared::config_hash`; `U` sends `Rank` with the hash the move returned; a stale move and a `NoRank` say so; the column
    keys; Todos `#` and `c`; snapshots of Board on `store-v12` and without columns; the
    command section of Board and of Todos, for each panel, lists what `offers` accepts and each
    entry replays through `handle`;
  * WP-117b: selecting a template sends `LoadWorkflow`, a reply for another slug is dropped, a
    gone template says so; `a`, `r`, `n`, `J`, `K`, `d` send `EditWorkflow` with the loaded
    hash and `StageKey::Id` where the stage has an id; after a saved edit the view loads the
    template again and shows the file's stages; a stale edit of a `Row` stage keeps the draft
    and is not retried; `e` sends `Msg::OpenText` with `StageDescription`; the command section
    of Workflows as for
    Board; snapshots of Workflows.
* **CLI** (WP-109a in `crates/noted/tests/v12_labels.rs`: labels, the board and `init`;
  WP-109b in `crates/noted/tests/v12_commands.rs`: stage needs and texts, workflow stages,
  `show`, `todo`, `doctor` and the schema notice): each command of §6 for labels, the
  board, stage needs and texts and workflow stages, on a copy of `store-v12` or `store-basic`,
  with `--json` for the listings that advertise it (`label ls`, `board`, `workflow stages`,
  `todo ls`, `show`); `board` prints `Closed (1)` with T7 `cancelled` under `todo` and with
  T6 `done` under `done`, and `--json` gives `open` and `closed` per column;
  `--tag` still works as an alias and v1.1 JSON keeps `tags`; `noted init DIR --name
  "Johannes' notes"` writes byte for byte the schema 2 example of §4.5 with its comment left
  out and the new store's id in place (the one test of these bytes), and `board init` on a
  copy of `store-basic` writes the same `[board]` and `[labels.*]` tables; `board init` twice
  changes nothing the second time; `noted doctor` on `store-v12`
  reports exactly the four findings of T3, and `--fix` changes none of them; `--fix` raises a
  copy of `store-basic` that got a label table in `noted.toml` by hand (marker only) and one
  that got a stage `needs` by hand (item only), each with one write of `noted.toml`, and still
  repairs a stale derived `todo.state` as v1.1 does; `todo tick` of a waiting stage of T1
  prints the "waits for" error, exits with 1 and writes no path, and `todo tick` without
  `STAGE` finishes `next_stage`, skipping the waiting stages; `board mv --top`
  over a first card ranked `0` with a smaller id prints `no place above ID; move ID further
  down first` and exits with 1; `todo needs` names the witness of a cycle; `doctor` prints
  `schema 2: …` first on `store-v12` and `schema 1` first on `store-basic` and on a copy
  with an empty `[board]` added by hand (then the finding), and its `--json` is the list of
  problems alone; the schema notice (Q10) on standard error, once, after `label define` and
  after `doctor --fix` on a copy of `store-basic` (marker-only hand edit), after `init` in an
  empty directory (a configured default store, a copy without `.noted/`, is not opened and
  stays without it), and not after a
  second `label define`, a command that fails without writing, or any command on
  `store-v12`; a unit test of the notice in `main.rs`: a command that raises and then returns
  an error prints the notice once and keeps its error and exit code; `sync --dry-run` on a
  copy of `store-basic` without `.noted/` prints no notice and leaves no `.noted/`; the exit
  code and standard output of each are as without the notice.
* **What changes in the present tests.** Where M9 changes what a page or a frame shows, the
  assertions about markup, class names and frames change; those about status codes, stored
  bytes, hashes and events stay, except where §10.2 changes a route's answer. Every other
  change is listed here, with the WP that makes it (the file is in its "Owns") and the wave in
  which the test would first fail without it; no other test changes, no test is `#[ignore]`d
  to pass, no suite is left failing for a later wave, and the fixture files of `store-basic`
  and `store-damaged` do not change. The list comes from a search of `crates/*/src` and
  `crates/*/tests` for `SCHEMA` and the schema number, the key lists of the config files and
  the live examples of §4, the bindings per view, the fixture count, `info` and `Store::init`.
  * *Unchanged, on purpose.* A store made by `Store::init` or `StoreConfig::new` stays schema 1
    (§4.7), so the test files that make one (about thirty) keep their meaning, among them
    `config.rs` `store_config_new_round_trips_and_matches_the_fixture_spacing` (still equal to
    `store-basic/noted.toml`), `noted-server/tests/sync_api.rs` (`info` gives
    `(1, 1, "fixture")`, requests without the header answer 200),
    `tests/server_security.rs:58–64,778–782` (an authenticated `info` without the header) and
    `tests/restart.rs:96–102,118–120` (412 on a stale PUT without the header): a v1.2 server
    over a schema 1 store requires no header. The new answers (401 first, then 400 without the
    header on a raised store) are new tests of WP-106b. The live examples that `config.rs`
    reads (`# noted.toml — synced`, `# .noted/local.toml — this device only`) stay the v1.1
    files (§4.5), `blink` stays an unknown `[ui]` key, and `tests/item_format.rs` reads the
    first `~~~markdown` block of §4.2, which stays the v1.1 example. `noted/tests/local.rs`
    keeps every line: its `show --json` checks read single keys, its `todo tick` ticks todos
    without needs, and its `noted init` stores (now schema 2) meet only v1.2 binaries and give
    `doctor --json` `[]`. The first line that `doctor` adds is in the text form only, which
    `local.rs` checks with `contains`, and the schema notice goes to standard error, which no
    present test of a store command reads whole (`server_commands.rs` checks an empty
    standard error only for `server` commands, which open no store); `e2e_scenarios.rs` and `sync_commands.rs` run v1.2 binaries only.
  * WP-101a, wave 1: `BoardState`/`board_state` become `WorkState`/`work_state` at every use
    (`index/todos.rs` `board_state_from_stages` keeps its table under the new name); every
    struct literal of `proto::Info` gains `max_schema` (`noted-server/src/api.rs`,
    `noted-sync/tests/transport.rs`, `noted-sync/src/engine/checkpoint.rs`,
    `noted-server/tests/sync_page.rs`); `config.rs` `UI_KEYS` gains `vim` (no test changes).
  * WP-101b, wave 2: the split of `noted-server/tests/todos_workflows.rs` by module, each test
    unchanged: the tests of the four stage handlers go to a new `tests/stages.rs`, the workflow
    tests to `tests/workflows.rs`, the todo list tests to `tests/todos.rs`, the board test to
    `tests/board.rs`, and the old file is removed. `cargo test -- --list` shows every test of
    before under the same name after, with the same assertions, only the binaries differing;
    a test the skeleton adds (an adapter test, a new command's not-implemented test) is
    counted separately, not in place of one. New lines under `NOT_IMPLEMENTED` in
    `noted/tests/skeleton.rs`.
  * WP-101c, wave 2: `noted-core/tests/fixtures.rs`
    `the_fixture_directory_holds_only_the_two_stores` lists `store-v12` too, and the file gains
    the paths and counts of `store-v12`.
  * WP-102a, wave 3: `config.rs:754–758`
    (`store_config_rejects_other_schemas_and_bad_workflow_slugs`) refuses 3 instead of 2;
    `config.rs:1322–1329` (the fixtures' schema equals `SCHEMA`) checks 1, the schema the
    fixtures have; `workflow.rs:347–358` (instantiate) expects a described stage's `note` to be
    its description; the workflow `STAGE_KEYS` gain `id` and `needs`.
    In `item.rs`, `validation_collects_independent_problems` keeps all its expected
    diagnostics except `todo.stages[1].note`: §4.2 now permits multiline notes.
    `noted-sync/tests/transport.rs:235` (`unsupported_info_stops_before_creating_local_sync_state`)
    refuses an `Info` of schema 3 instead of 2, since 2 is now read.
  * WP-102c, wave 4 (the `labels` event of the shared write path, §4.6):
    `noted-core/tests/operations.rs` `editor_preserves_whole_draft_and_appends_semantic_events`
    (lines 57–120) finds five records instead of four, the fifth a `labels` event with what the
    save added and removed against the original's tags;
    `normalizing_metadata_preserves_nested_extensions_and_text` (lines 395–436) finds the
    `state` event second to last and a `labels` event last. Each keeps every other assertion.
  * WP-110a, wave 6: in the server's page tests, the lines that the frame (the "Labels" link,
    `/label-colors.css`) and the changed helpers (`layout::labels` as pills, `state_badge`)
    force, markup only. WP-110c, wave 6: `tests/shots.mjs` (the v1.2 pages).
  * WP-111a, wave 6: all 71 TUI snapshots change, since every frame gains panels and the
    status line (the nine `architecture__frame_*`, the four `architecture__composer_*`,
    `editor__composer_50x20`, `editor__preview_100x30`, `editor__preview_style`, and those of
    `tree`, `todos`, `item`, `sync`, `search_help` and `app`). `frame_sizes_and_styles` and
    `view_hints_are_bound_and_survive_messages` (`tests/architecture.rs`) keep what they check
    with the status line in place of the hint row. WP-111a also updates six frame expectations
    in `noted-tui/tests/item.rs`. `opens_resources_body_urls_and_noted_links`,
    `broken_body_link_is_visible_and_stays_on_the_item`, `prompt_keeps_its_original_item_and_stage`
    and `late_loads_do_not_replace_the_current_revision` check the same item title on the first
    row, since the header is gone. `end_reaches_final_archive_row_above_wrapped_export_error`
    checks the store name on the bottom status line when it fits. In
    `late_open_leaves_navigation_prompt_and_recovery_message_alone` only that line's busy
    indicator changes after a late fetch; keep the comparison of the whole frame. All six keep
    their key and message sequences, store effects and recovery checks. A WP that changes a
    snapshot afterwards owns its prefix (PLAN.md) and looks at it.
  * WP-110b, wave 7: `tests/render.rs`, highlighted code in place of plain `<pre>`.
  * WP-111b, wave 7: `keymap.rs` `lowercase_a_is_scoped_to_tree_and_item` expects
    `Workflows → AddStage` beside Tree and Item (§9 "Keys (v1.2)") and keeps its release-event
    and single-binding checks; `no_view_binds_a_key_twice` stays as it is.
    `palette_replays_view_keys_and_the_editor_owns_input` (`tests/architecture.rs`) keeps what
    it checks with the command section in place of the palette; the composers open in it.
    Outside WP-111b’s own snapshot prefixes, it updates only the closed hint row (and that
    row’s styled cells) of the existing empty, Tree, Item, Todos, Sync and Search frames when the contextual entries or width require it. Outside Search
    the suffix uses `:`; Search retains `Ctrl-P commands · F1 help`. Snapshot names, view
    bodies, status rows and scripted store checks stay the same. In `architecture.rs`,
    `view_hints_are_bound_and_survive_messages` keeps its bound-key and message checks with
    the new suffix. The skeleton test `skeleton_views_offer_their_bound_actions_and_draw_without_effects`
    now checks the bound actions each view offers in context, with `Palette` left out, and
    keeps the placeholder checks. In `search_help.rs`, `generated_help_snapshots_cover_every_binding`
    includes Board and Workflows and still checks every key and help text. Help scrolls by
    physical rows and `narrow_help_wraps_and_scrolls_through_the_last_binding` checks both ends.
    In `noted-tui/tests/sync.rs`, `sync_hints_follow_the_selected_row` retains its no-remote,
    parked-conflict and recovery-row checks in the hints, Commands and Help; its non-Search
    suffix changes from `Ctrl-P commands · ? help` to `: commands · ? help`.
    `other_view_hint_rows_are_unchanged` still checks the four complete rows: the same new
    suffix outside Search, contextual entries instead of unconditional ones, and the existing
    `Ctrl-P commands · F1 help` in Search. With WP-115, the fixture root's Body panel omits
    `o open`: the panel has no selected link or resource to open.
    `other_view_palettes_keep_their_executable_entries`
    checks the opened Commands list against `app::available` in keymap order instead of every
    scoped binding; executable examples remain, and `Palette` and unavailable actions are absent.
  * WP-112, wave 7: `tests/board.rs` (columns by label, no card button, the moves);
    `tests/todos.rs` where `/todos` gains the advance form. In `tests/stages.rs`,
    `advance_versions_events_and_local_return` reads the native advance form and the todo's
    state badge from its `/todos?view=all` row instead of a state column on `/board`.
    It keeps both transitions, the shown hash, event, return-path and stale-response checks,
    and the final 422 when all stages are done. Two test identities transfer:
    `pages::board::tests::board_placeholders_use_native_session_and_csrf` →
    `board::native_routes_require_a_session_and_csrf` (lib to integration; the same 401/403
    guard, now real operations instead of 501); `board::done_column_lists_twenty_newest_and_links_to_full_count` →
    `board::halves_have_independent_limits_and_closed_order` (instead of twenty workflow-completed
    cards, `BOARD_COLUMN_CARDS` = 50 per open or closed half; newest-closed ordering is retained,
    with full-set links for labelled columns and plain overflow text in Unsorted). The lines of the opt-in
    `tests/browser.mjs` that use the advance form on `/board` (252–255, 284–301 and 489) move
    to "Move to" and `/todos` in WP-118b, wave 11; no default gate runs that file before.
  * `crates/noted/tests/e2e_scenarios.rs` drives the real binaries through a terminal and reads
    the phone's HTML. It keeps its key presses (`r`, `u`, `q`, Ctrl-C) and every check of
    files and logs. Where the frame changes a text it waits for (`empty tree`,
    `Task laptop ..... 0/1`), WP-111a changes that line in wave 6; where the item page changes
    the single-stage form it submits (`<button name="status" value="done"`, an action under
    `/stages/`), WP-113a changes that line in wave 8.
  * WP-113a, wave 8: `tests/stages.rs`, the stage entries' markup. WP-113b, wave 9:
    `tests/tree_items.rs`, the item page's sections and sidebar. WP-114, wave 8:
    `tests/workflows.rs` (the form with `stage_id`) and `tests/search.rs` (pills in hits).
  * WP-117a (wave 9) and WP-117b (wave 10): each replaces its own placeholder check in
    `skeleton_views_offer_their_bound_actions_and_draw_without_effects` (`tests/architecture.rs`).
    Board on `store-basic` shows the no-columns setup message; moving the selection writes
    nothing. Workflows shows the fixture templates; selecting another template may request its
    load but does not mutate the store. Both keep the per-view key-binding and availability
    checks. A line containing only the placeholder view name is no longer required.
  * WP-116a, wave 10: `noted-tui/tests/editor.rs` keeps every script: `TuiOptions::default()`
    has vim off, so they run with the keys of the table without vim; the scripts with vim are
    new tests beside them. One script changes: `composer_and_preview_frames` (lines 339–350)
    pressed `F2` to show the preview at 100 columns; it now checks that the preview is there
    without `F2` and that `F2` hides it. Its narrow assertion (50×20, `Preview` shown and no
    `noted:`) first selects the preview pane explicitly with `F2` at that width, since below
    100 columns the editor shows the text.
  * The rest: no change.

**Changed (v1.3):** the tests of M10 (PLAN.md, M10). The rules above hold, and so does the
fixture `store-v12` as it is: no fixture file changes in M10, and every number that a case
below needs is read from `Index::todos`, `Index::search` or the fixture's README, not typed
anew. Each case names the package that writes it and the file it goes in. A case is accepted
only by its owner; a later package may extend it, never weaken it. Every case runs without a
network and without a terminal or a browser, except where it says `node` (a `node --check` or
a script run under Node, no npm) or Chromium (the opt-in suite, `#[ignore]`).

* **Pure query** (WP-132; `noted-core/tests/items_query.rs`, on `store-v12`, on `store-basic`
  and on a generated store):
  * for each of the six `TodoView`s and three `TodoSort`s, `Index::items` of the preset
    (`kind=todo`, that state, that sort, a label, a workflow or none) gives the ids of
    `Index::todos` in the same order; with a text and `sort=best` it gives the ids of
    `Index::search` in the same order (the one deliberate difference, a text in a todo
    filter matching fuzzily, is tested as such);
  * a match below a collapsed branch is returned with every ancestor (`matched` false, `open`
    true) up to `root`, and a branch that holds a match is `open`; a filter that matches
    nothing returns no row; `root` limits to the item and its descendants, and an id that
    names no item returns no row;
  * a lost item (a copy of `store-basic` with a parent removed by hand, D21) is a root row
    after the others with `lost` true, the rows below it are `lost`, and an unreadable file is
    never a row;
  * the five sorts on the fixture; `Due` puts undated last with ties in tree order; `Title`
    ignores case; `Best` with no text is the tree order;
  * `ThisWeek` and `Overdue` at the day before, on and after a due date (`today` is an argument:
    the test never reads the clock); a done or cancelled todo is never overdue;
  * `limit` of 3 gives three rows and `truncated`, `matches` counts what was selected before
    the limit and `total` every readable item;
  * `from_query(to_query(f)) == f` and `from_words(to_words(f)) == f` for generated filters,
    `to_query` of the default is the empty string and writes only what differs, in the order of
    §5.4; an unknown key, an unknown value, a malformed label and an empty `text` are ignored;
    `to_words` quotes a text that holds `:` or starts with `#`;
  * the query writes nothing (the store's bytes before and after are equal) and a store of
    5,000 items answers within the budget of `index_benchmark.rs`; the report prints the time
    beside it.
* **The shell** (WP-131; `noted-server/tests/{frame,assets,ui_parts,server_security}.rs`):
  * every signed-in page (`/board`, `/items`, `/workflows`, `/labels`, and `/sync` on a store with
    a remote) has the header with Board, Items, Workflows, Labels (and Sync) in this order, the
    entry of its own page marked `aria-current`, the search form `GET /items` with the one field
    `q`, "New item", and the user pop-over whose panel holds the `POST /logout` form; the
    compact frame has the header's "More" with Workflows, Labels, Sync and Sign out and the
    bottom bar Board, Items and New; no page has an entry named Todos, Tree or Search;
  * `Tab::Items` marks Items on `/items`; every destination of v1.2 is one click away from
    every page: the three old pages through Items, the others through their entries;
  * `ui_parts.rs` renders `pop`, `picker`, `toast`, `side_row` and `button_row`: the hooks of
    D41 are on the right elements; the picker's boxes carry the field's name and the option's
    name as value, its `<label>` holds the option's text, one hidden `was` per option shown
    ticked, a "N of M" line with `aria-live="polite"`, and with 300 options every one is in the
    markup; a name with `<`, `&` and `"` is escaped in the text and in the value; the toast box
    is `role="status"`, present and empty; the primary button is first in a `button_row`; a
    pop-over that holds a form is `data-protect-open`;
  * the stylesheets: every `@media` in every file is `(min-width: 900px)`, `(min-width: 1280px)`
    or `(min-width: 1920px)`; no file but `base.css` has a pixel width on the side column, the
    pane, the prose or a board column; no rule outside a query is inside a `max-width` query of
    v1.2 (there are none); the rules outside any query (the compact part) have a hash, which
    the report gives and WP-143 checks again;
  * `app.css` and `app.js` are the files of §10.3 in that order (`assets.rs`), and each script
    passes `node --check` and has no `.class` selector (`ui_parts.rs` reads the three new ones
    and finds only `data-` hooks);
  * `GET /items`, `GET /items/{id}/peek` and `POST /workflows/{slug}/preview` answer 401
    without a session (a redirect to the login for the page, 401 for the fragments), the two
    POSTs answer 403 without a CSRF token, and a request with another `Origin` is refused
    (`server_security.rs` lists them beside their siblings);
  * the split: every test of `tree_items.rs` before is found after under its name in one of
    `items_tree.rs`, `item_page.rs` and `item_edit.rs`, with no line of an assertion changed;
  * the item page, the editor page and the board at 390 px have every control they had
    (a list of hooks and form actions, taken before the change and compared after).
* **Connectors** (WP-133; `noted-server/tests/dag.rs`, and `stages.rs` unchanged):
  * for every tracker of the fixtures and for 200 generated DAGs of up to 12 stages (a fixed
    seed), every path sampled every 4 px stays out of every node box grown by 2 px, starts on
    the right-middle of its prerequisite and ends on the left-middle of its dependent;
  * two lines in one channel never share a lane while there are five or fewer, and the sixth
    takes the first lane again; an edge that skips layers passes through the bend cells at the
    bend's row; the output is byte-identical on two runs and on a reordered input that gives the
    same layout;
  * the paths keep `tracker-edge`, `s-done` and the other status classes, the relation edges
    keep `relation-edge`, the hit areas keep `rect.tracker-hit[height='44']`, the marker keeps
    `arrow-ID`, and the SVG has no `style`, `script` or `on*` attribute, so
    `stages.rs::dependency_edges_disclosures_and_versioned_locks` passes unchanged; a layout over
    `GRAPH_MAX_NODES` draws no SVG and the list of v1.2 instead; the cycle notice of T3 is the
    same words;
  * `dag::svg(.., editable = true)` adds `data-dag`, `data-dag-node`, `data-dag-edge` and
    `data-dag-port` with the values of §10.3 and nothing else.
* **The board** (WP-134; `noted-server/tests/board.rs`):
  * a move writes the card as in v1.2 and redirects to `/board?moved=ID&hash=H&from=COL&was=RANK#card-ID`;
    the page draws `[data-toast]` with "Moved TITLE to COLUMN" and the Undo form with `hash`,
    `config`, `column` (the column it came from), `slot` = `rank`, `rank` (the old rank) and `next`
    (no `anchor`: Undo puts the card back at a rank, not next to a card), and
    `[data-move-message]` is the element that holds the toast (the test reads
    `[data-move-message] [data-toast]`); a reload after another write to the card draws the
    toast without Undo and says that the card changed; an Undo of a card that changed writes
    nothing; a stale `config` is 409 with nothing written;
  * the toast's CSS has `position: fixed`, and no rule of the page makes a card, a column or a
    heading depend on it; a Chromium measurement (an `--ignored` cell of `browser.rs`, run by
    WP-142 and by WP-134 once) shows that no card or header moves by a pixel when the toast
    appears or goes;
  * each column's menu holds the forms of §10.2 with the `hash` of `noted.toml`; `change`
    writes one `set_columns` batch with the column in the same place, with the label in `to` or
    the typed name in `new` (the form's picker has no input that is also named `to`; both set, or
    neither, is 422 with the typed value kept); `change` to a name that is a column, `add` of a repeat, a 16th column and an unknown column are 422 with the
    board drawn, that column's menu open (`data-protect-open`) and the typed value kept;
    a stale `hash` is 409 with the same drawing and nothing written;
  * `rename` shows the count "N items carry it", writes through `ops::rename_label` once with
    the `config` hash (one `labels` event per item whose set changed, none for the others),
    and `LabelExists` is 422;
  * a dragged column and the native "Move left" or "Move right" post the same fields (`hash`,
    `action`, `column`, and `anchor` for `move`) and give the same bytes of `noted.toml`;
    `move` with `anchor` empty goes to the end; `Unsorted` cannot be moved or removed;
  * the Unsorted menu's "Place" posts `/board/init` as before; a board without columns keeps
    "Set up the board"; the Columns box, `details.board-settings` and its `data-protect-open`
    are gone;
  * the filter bar is a `GET /board` form with the v1.2 fields; the Label and Workflow filters
    are pickers of one choice (radios named `tag` and `workflow`, "Any" first), no `<select>`;
    with a script a choice applies at once (`board.js`);
  * `node --check board.js`; a `node` test of the drop target between headers finds the anchor.
* **The item page** (WP-135; `noted-server/tests/{item_page,stages}.rs`):
  * each of State, Labels, Due and Parent is a form of its own with the item's `hash`; with a
    stale `hash` each answers 409, nothing is written, the page is drawn with that row's panel
    open, the typed values and `data-unsaved`, and the other panels closed; with a bad value
    (a label of 33 characters, a due date that is not a date) each answers 422 the same way;
  * Labels: a post with `label`, `was` and `new` adds what is in `label` and not in `was`, and
    the new name, and removes what is in `was` and not in `label`, in one `ops::set_labels`.
    Another writer's label is checked twice, and the hash check is never loosened for it (the
    write is `Expect::Hash`, never `Expect::Any`, in `set_labels` of `pages/labels.rs`): (1) the
    test adds a label through the store between the GET and the POST, and a post with the page's
    stale `hash` is 409 and writes nothing (the item's bytes and its log are unchanged); (2) a post
    with the current `hash`, and a `was` that lacks that other label, adds and removes only the
    difference, and the other writer's label stays; the v1.2
    forms with `add` and `remove` give the same bytes; a name both added and removed is 422; the
    event of a write is one `labels` event;
  * the same posts work with no script (the tests post the form fields as a browser does);
    Cancel is a link and writes nothing;
  * Parent: the tree (M11, D46) offers no descendant of the item and not the item; `action=to`,
    `up` and `down` are as v1.2 (`tree_actions_respect_original_confirmations_and_neighbours`
    moves to `item_page.rs` unchanged);
  * Due: Save writes `due` with `intent=due`, Clear writes none; the body's CR LF, lone CR,
    final newline and NUL are kept (the codec of §4.2);
  * the side column holds the rows of §10.2 in that order, "Open in Items" links
    `/items?root=ID`, and "Delete…" is behind "⋯" and asks inside the panel;
  * the stage options of v1.2 keep their forms, hooks and `data-stage-*` markup;
  * a NUL in the body shows on the item page as it shows in `POST /preview` (both call
    `render_markdown` on the text of the codec, UI3-3);
  * every hook that D41 keeps (`data-item-values`, `data-protect-open`, `data-draft`,
    `data-unsaved`, `data-live`, `data-stage-*`, `data-tracker`) is on the page, found by name
    in a `node` test of `item.js` run on the page's HTML as in v1.2; `node --check`.
* **The Items query's TUI view** (WP-136; `noted-tui/tests/{architecture,tree,todos,search_help}.rs`,
  new `items.rs` if a file is wanted):
  * the table "Keys (v1.3)" of §9 by `drive`: every key has one meaning in each view, `#` edits
    labels in Item and Board and filters in Items, `:` is text in the filter line and `Ctrl-P`
    opens the command section there, `1` and `2` go to Items (`2` with the Todos preset) and
    `/` focuses the filter line;
  * the filter line's words are `ItemFilter::from_words`; a filter with `state:blocked` shows
    the rows of `Index::todos` for `Blocked`; `sort:best` with text the order of
    `Index::search`; a match under a collapsed branch is shown with its ancestors;
  * `size_class` of the sizes 119×40, 120×27, 120×28, 179×40 and 180×40 (`Compact`, `Compact`,
    `Wide`, `Wide`, `Extra`); the frame at 40×12, 80×24, 120×40, 160×45 and 200×50;
  * snapshots at 120×40, 160×45 and 200×50 of the list with a filter on and the preview shown;
    the compact snapshots of Items are the rows of the old Tree, Todos and Search frames under
    the filter line (the invariant is in the report per snapshot); in every frame no cell is
    reversed and none has a background colour, and the `NO_COLOR` and `ui.ascii` frames
    have no style and no non-ASCII character;
  * `ViewId::ALL` has seven entries and `no_view_binds_a_key_twice` passes; Tree, Todos and
    Search are gone from the views; `e2e_scenarios.rs` passes with `empty tree` and
    `Task laptop ..... 0/1` unless the compact text changed, and then only those two lines
    change, in this package.
* **The editor page** (WP-137; `noted-server/tests/{preview,item_edit}.rs`):
  * one form with one `hash`: a save with a changed title, labels, due date and body writes once
    with `Expect::Hash(hash)` (`ops::update_item`; no `moved` event); a stale save is 409 and
    shows every typed field and the body with `data-unsaved` and the current version beside it;
    a 422 shows the reason and every typed field; nothing is written in either case;
  * the parent (§10.2 "Editor pages"): a save whose `parent` is the item's own writes through
    `ops::update_item` and no `moved` event; a save whose `parent` differs, with a new title and
    a new label beside it, is **one** `ops::save_edited_item` with the form's `hash`: the test
    counts the paths written (the item, its log, nothing else of the item's), the log has the
    `moved` event and the one `labels` event, and a second write is never made. **The place:** the
    item keeps its `position` key byte for byte under the new parent, so its place among the new
    siblings is where `(position, id)` sorts it: the test makes one parent whose children have
    keys before and after the item's and asserts both places, and that it is not last as
    `ops::move_item` with `Placement::Last` would put it. A forged `parent` that is the item or
    one of its descendants is 422 (`OpError::Cycle`), an id that is no item is 422
    (`OpError::NotFound`): each draws the editor with every typed field and `data-unsaved`, and
    the store is unchanged byte for byte; a stale `hash` with a changed `parent` is 409 and
    writes nothing; the edit page's Parent tree (M11, D46) offers neither the item nor a descendant and
    keeps an unknown present parent as the row "Unavailable parent (ID)";
  * Kind and Workflow are create-only: the HTML of `/items/{id}/edit` has no control named
    `kind` or `workflow` (the values are text), the HTML of `/items/new` has both, and a post to
    an item that exists with `kind` or `workflow` changes neither;
  * a save that changes only the title, the labels, the due date or the parent keeps the
    body's CR LF, lone CR, final newline and NUL exactly (`lf`, `escape_nuls`,
    `submitted_text`), including when the body is posted escaped (`escaped_body`); the details
    fields add no field that needs a byte rule of their own (`tags`, `due`, `parent` and
    `title` are single-line values, a line break or NUL in one is a 422, never written);
  * the Labels picker is script-only and unnamed and the Parent tree is named by its radios: the
    form's controls that have a `name` are exactly `title`, `tags`, `due`, `parent` (the radios),
    `body`, `hash`, `intent` and, on `/items/new`, `kind` and `workflow` (the test reads the
    page's HTML); a labels change beside the
    text through the picker's value in `tags` writes once; `:w`
    saves the whole form and `:q` leaves only when the whole form is clean (`node` test of
    `editor-glue.js` with a stub editor);
  * the pane tabs are "Write" and "Read" (there is no tab called "Preview", UI3-4), the switch is
    "Preview", and the no-script submit button "Preview" remains and renders the draft;
  * the preview is `POST /preview` as before, and the preview of a body with a NUL is the item
    page's (UI3-3);
  * the new-item page (`/items/new`) has the same layout and a create still checks that the
    path is absent;
  * the stage text and resource note pages have no details column and keep their forms;
  * `editor_bundle.rs` and `tools/web-editor/refresh.sh --check` pass unchanged; `node --check`;
  * the heights: in Chromium (an `--ignored` cell) the text pane, the preview pane and the
    details column have the same top and the same height at 1280 and 1920 px, and the text and
    the preview have the same font size and padding.
* **Items in the browser** (WP-138; `noted-server/tests/{items_tree,todos,search}.rs`):
  * `GET /items` draws `Index::items` of the filter in the query: the rows of the old Tree for
    no filter, the rows of the old Todos for each view and sort, the hits of the old Search for
    `q` with `sort=best`; the chips, the presets and "Clear all" carry the filter and no other
    key; `workflow` has a chip with a hidden field and no control (a request with
    `workflow=simple&kind=todo` draws the chip, and its ✕ links to the query that keeps
    `kind=todo` and has no `workflow`); an unknown value is dropped and the page is drawn;
  * `/tree` → `/items`, `/tree/ID` → `/items?root=ID`, `/todos?view=blocked&tag=hpc&workflow=simple&sort=updated`
    → `/items?kind=todo&state=blocked&label=hpc&workflow=simple&sort=updated`, `/todos` →
    `/items?kind=todo&state=open&sort=due`, `/search?q=slurm` → `/items?q=slurm&sort=best`, each
    a 302 with no other key and `POST` to them is 405;
  * a match below a collapsed branch is shown with its ancestors, muted, and its branch open;
    under any other sort the list is flat with the parent's title; a lost item is drawn after
    the others under "Lost and found"; over `MAX_ITEM_ROWS` the page says so;
  * "Next stage" in a flat list posts the advance form of v1.1 (`data-advance-form`, its `hash`)
    and a stale one is 409 as in `label_pills_and_versioned_advance`;
  * `GET /items/{id}/peek` answers 200 with the fragment (labels, state, due, progress, the body
    rendered with `page_budget()`, the stages, "Open"), 404 for an unknown id, and escapes a title
    and a label that hold markup; it writes nothing;
  * the page without a script filters by its form's "Apply" button; `data-live="items"`
    is on `data-items`, the filter form is `data-draft` so a live refresh keeps what was typed
    (`node` test of `items.js` with a stub of `window.noted`); `/` focuses the search field;
    `POST /items` still creates an item (as v1.2's `POST /items`); `node --check`;
  * the tree's fold markers (`data-tree-node`) and their `localStorage` key are those of
    v1.1.
* **The workflow editor** (WP-139; `noted-server/tests/workflows.rs`):
  * the page is one form with one `hash` (the workflow file's; empty for a new workflow), and
    **Save writes the name, the description, every stage's id, name, description, needs and
    order in one `ops::save_workflow` with `Expect::Hash(hash)`**; a second save with the
    first's `hash` is 409 with nothing written and the typed draft (rows, needs, order) drawn
    again with `data-unsaved`; a cycle is 422 with the cycle named and the typed graph drawn,
    nothing written; a need on a row that was removed in the same form is dropped; a repeat, an
    unknown key, a self-need and more than `MAX_STAGE_NEEDS` are 422;
  * a post without `needs_present` keeps every stage's needs (the v1.2 form still works), and
    with it a row with no `need` has none;
  * `POST /workflows/{slug}/preview` answers 200 with the graph of the draft (the draft's order
    and needs, a cycle noted under the graph), writes nothing (the store's bytes before and
    after are equal and no journal record is added), answers 401 without a session and 403
    without a CSRF token, and works for a slug that does not exist yet;
  * the three row buttons ("↑", "↓", "✕") are forms of their own with the `hash` shown and post
    to `/workflows/{slug}/stages` as before (the cases of
    `workflow_graph_actions_and_template_rows_keep_ids_needs_and_observed_versions` keep their
    posts); the old per-row "Save needs" button is gone;
  * the descriptions share one escape mode and keep their line endings as in
    `all_descriptions_share_one_escape_mode_and_unchanged_line_endings_survive`;
  * `:w` in a description saves the form; `:q` refuses when only the graph changed, `:q!`
    leaves (`node` test of `dag.js` and `editor-glue.js` with stubs); a drop that would close a
    cycle is refused before it is drawn (`node` test of the check); the keyboard reaches every
    node with `Tab`, `Enter` selects its card, `Delete` removes the focused edge; `node --check`.
* **TUI Board and Item** (WP-140; `noted-tui/tests/{board,item}.rs`):
  * every column edit (`<`, `>`, `D`, `N`, `r`) is an `OpRequest` that carries the `config` hash
    of the frame that was drawn; a frame older than the store writes nothing and the status
    line says so; `r` shows "N items carry it" before it asks and writes through
    `ops::rename_label`; a card move carries the observed index, `seq`, the card's hash and
    `config` as in v1.2 (`snapshot_keeps_observed_config_hash_and_test_budgets_are_byte_bounded`
    unchanged);
  * the Selected panel from 34 rows, `f` for the label filter, and `Tab` on the Item panels as
    §9 lists; in the Item's wide layout the Details panel has the values of the side column;
  * the curved rule of `widgets/graph.rs` never crosses a node on the fixtures, in colour,
    `NO_COLOR` and `ui.ascii`;
  * UI3-1: on a done stage `offers` lists no `Space` and the key does nothing;
  * snapshots at 120×40, 160×45 and 200×50; the compact ones keep their meaning (the
    invariant is in the report per snapshot); no reversed cell and no background colour.
* **TUI Workflows, Sync and Help** (WP-141; `noted-tui/tests/{workflows,sync,search_help}.rs`):
  * `Space` on a prerequisite ticks it and the graph is drawn again from the draft; each edit
    is one request that carries the workflow `hash` the view drew; a stale one writes nothing
    and says so; ticking a prerequisite that closes a cycle is refused before a request is made
    and the line says which stages;
  * Sync's two columns and Help's two columns at 120×40, 160×45 and 200×50, the compact
    frames unchanged in meaning, `NO_COLOR` and `ui.ascii` frames;
  * UI3-5: Help offers scrolling only where there is something to scroll, and
    `generated_help_snapshots_cover_every_binding` still checks every key and text;
    `sync_offers_only_pages_that_can_scroll_and_replays_the_same_distance` keeps its meaning.
* **The browser suite** (WP-142; `noted-server/tests/{browser.mjs,shots.mjs,browser.rs}`,
  opt-in and `#[ignore]`d):
  * the suite runs green in Chromium on a copy of `store-v12`; each family names what its cells
    prove now; the number of cells is given beside 845 with the reason for each cell that goes;
  * new cells for what only a browser shows: the toast moves no card, a dragged column posts
    `move`, the picker filters and keeps a ticked option, the DAG's gestures, Items' live filter
    and the preview pane, text and preview and details the same height at 1280 and 1920 px,
    the drawer at 1100 px, the Write/Read tabs at 390 px, `U` undoes a move;
  * the suite's default window stays 1280 × 844 px (`openTab`), the wide layout; the cells that
    look at a layout that differs from 1920 px run there too, and `shots.mjs` gains 1920 px
    and the 1100 px drawer;
  * the default `cargo test --workspace` is unchanged by this package (no test of the default
    run starts Node or a browser).
* **The other pages** (WP-143; `noted-server/tests/{labels,sync_page}.rs` and the README):
  * `/labels` is a table with the new-label pop-over; `/labels/NAME` lists the items that carry
    the label with `ItemFilter { labels: [NAME] }`; Sync shows its conflicts and its status and
    posts "Restore" and "Drop" with the versions of v1.2; the login page, the error pages and the
    stage text page keep their forms;
  * the compact part of the stylesheets has the hash that WP-131 gave, or the report names the
    rule that changed and why;
  * every command and key that the README names exists (a test reads the README's code spans of
    the form `noted …` against the CLI's subcommands, and its key lists against
    `Keymap`), and "Upgrading from v1.1" is unchanged.
* **Resources and files** (WP-135b, WP-145 to WP-148, D43 to D45; the files are named per case). The
  fixtures do not change: `store-v12` has no blob and no file resource and stays as it is, and
  `store-basic` stays schema 1. **A test that needs a file resource makes it**: it copies
  `store-v12` (schema 2) or `store-basic` (schema 1; `attach_file` raises it), writes a file of
  known bytes into the test's own temporary directory (a small one; for the bound a sparse file
  made with `set_len`, or a streamed body that is never held whole), and calls `ops::import_file`
  and `ops::attach_file`; no file of the repository is the bytes of an attachment, and no test
  needs the network.
  * **WP-145** (`noted-core/tests/resources.rs` new):
    `edit_resource` changes the address and the title in one write with the hash seen; a stale
    hash is `is_stale` and writes nothing; an unknown id is `UnknownResource`; an address that is
    not an `http` or `https` URL (a space, a control character, `javascript:`) is `Invalid` with
    the key `resources[n].url` and writes nothing; a patch that equals the stored values returns
    `Ok(None)` and the file's bytes and `updated` are as they were; a new address removes
    `archive` and `archived_at` and leaves the blob; `title: Some(None)` and `Some(Some("  "))` remove
    the title of a link and are `Invalid` (key `resources[n].title`, nothing written) for a file
    resource; a title of 201 characters and a title with a line feed are `Invalid` for either kind
    (`attach_file` too, in WP-146's case); exactly one path is written (the item) and no event line; no other resource of the
    item and no other item changes.
  * **WP-146** (`noted-core/tests/{item_format,files,merge_items,schema}.rs`,
    `noted-sync/tests/{files,schema}.rs`):
    * *Format:* the third block of §4.2 "File resources" parses, validates to `[]` and
      `to_bytes()` equals it, as the two blocks that `item_format.rs` reads today; a resource with
      `url` and `file`, with neither, with `file` and `archive`, and with `file = "md5:…"` or
      63 hex digits is each the stated error and `Item::validate` names the key; an unknown key of
      a file resource survives in `extra` and is written back in its place; the order is
      `id`, `url`, `file`, `title`, `note`, `archive`, `archived_at`, `extra`.
    * *Schema:* `Item::needs_schema_2` is true for a file resource; the byte classifier of
      `store::required_schema` finds an item whose only schema 2 content is `file` (no `needs`, no
      triple quote, no backslash); `attach_file` on a copy of `store-basic` raises `noted.toml`
      to 2 in the same batch (the batch's paths are exactly the item and `noted.toml`); on a copy
      of `store-v12` it writes the item alone; a pull or a PUT of a file item under a schema 1
      `noted.toml` is refused; the 14 documents of `store-v12` have the bytes they had.
    * *Ops:* `import_file` gives the blob whose hash is the SHA-256 of the bytes and a description
      with `size`, `media_type`, `file_name`; a missing path, a directory, a FIFO (Unix; made
      with `mkfifo`, and the case finishes: it does not hang), an empty file and a file
      of `MAX_BLOB_BYTES + 1` bytes (sparse, refused on its size before any byte is read) are each
      refused with the message of §5.4 and leave no temporary file in the store; a file that grows
      while it is copied is refused at the bound; `attach_file` with a stale `expect` leaves the
      item as it was and the blob and description in place, and a second `attach_file` with the new
      hash adds the resource and `blobs/` still holds one copy; the same bytes attached to two items
      under two names are one blob with the first name, two resources with their own titles;
      `remove_resource` of a file leaves the blob; `set_archive` and an `edit_resource` with a
      `url` on a file resource are `Invalid`; `attach_file` of a blob that is not in the store is
      `Invalid`.
    * *Names and types:* `clean_file_name` of `../../etc/passwd`, `C:\temp\a.pdf`, a name with
      NUL (removed), a line feed and a CR LF pair (one space each), U+202E, U+200B and U+FEFF
      (removed), `...`, `.`, an empty string, a name of 300
      bytes of two-byte characters (cut at a character boundary, extension kept) and a name that
      is only spaces; it is idempotent over these and over generated strings, never contains `/`,
      `\`, a control or bidirectional character, and never exceeds 120 bytes; `media_type_for`
      gives each row of §4.6's table, `application/octet-stream` for `x.pdf` whose first bytes are
      not `%PDF-`, for `x.png` with a JPEG head and for `x.txt` with a NUL, `image/svg+xml` for
      `x.svg`, and the same answer for upper and lower case extensions.
    * *Merge:* two devices that attach different files to one item keep both resources (remote
      first); both edit the title of one file resource, the scalar rule; one removes it and the
      other changes its title, the change is kept (§7.3); one side changes only `file` (a whole-file
      edit that names another hash) and the other changes the title: the result has the new `file`
      and the new title, once each; one side changes only `file` and the other removes the
      resource: the resource is kept with the new `file`; one side turns a link into a file
      (`url` removed, `file` added) while the other edits that link's `url`: when the local side
      made the file, the remote side's `url` wins the scalar rule, the result would carry both
      keys, and the merge is unmergeable, the sync engine parks the local bytes as a conflict and
      both copies are kept (`merge/item.rs` `unmergeable`); when the remote side made the file,
      the remote values are consistent, so the result is the remote resource (valid, no `url`)
      with one conflict on `resources[id].url` that keeps the local address, and nothing is
      unmergeable; every merged result that is not a conflict passes `Item::validate`.
    * *Sync* (`noted-sync/tests/files.rs`, the server of `noted-server` as a dev-dependency):
      **a file round-trips byte for byte through upload, sync and download**: store A imports a
      file of 3 MiB of non-text bytes and attaches it; A pushes; a second store B pulls; B's
      `open_blob` returns the same bytes, the same SHA-256 and the same description, and B's item
      has the same `file`; the bytes were sent before their description and the description before
      the item (the order of the requests); a push of an item whose file bytes are missing both locally and on the server
      stops the push with the error that a missing `archive` blob gives today ("blob bytes are
      missing": the whole round, not only that item, as `engine.rs` does), loses nothing and goes
      through once the bytes are back; with the bytes on the server and not here, the same push
      succeeds; an item
      that a v1.2 server holds under a schema 1 `noted.toml` is refused.
    * *Old binary* (`noted-sync/tests/schema.rs`, `#[ignore = "requires NOTED_V11 …"]` like its
      neighbours): the v1.1 binary on a store that holds a file resource refuses it at open (it prints
      `the store has schema 2; this version of noted supports schema 1`, exit 1) and no file of the
      store has changed (a hash over every file before and after); a second step puts the same item
      under a schema 1 `noted.toml` by hand (the state that a v1.1 process left running meets) and
      runs `noted show` and `noted doctor` on it: the item is unreadable because `url` is missing,
      is never shown without its resource, and again no document, blob or marker has changed (v1.1
      rewrites only its own `.noted/index.json` and `.noted/changes.jsonl`). The report says what both
      steps printed; the source predicts them and the run confirms them or corrects §4.7(b). This
      case is the owner's check that a v1.1 process does not lose the reference.
  * **WP-135b** (`noted-server/tests/item_page.rs`, wave 3; links only, WP-135 adds no button
    for them):
    * the Resources panel is drawn with no resource and has *Add link*, a pop-over with its own
      form and the item's `hash`; with one resource it has a card with the buttons in one row,
      in the action area that WP-135 left, `id="resource-{rid}"` and the note rendered once;
    * *Edit* and *Delete* are forms with their own `hash`; each, posted with a stale `hash`, is 409,
      writes nothing, draws the page with that resource's pop-over open, the typed address and title
      and `data-unsaved`; a bad address is 422 with the same redraw; the same posts work without
      JavaScript; a post without `csrf` is 403 and writes nothing;
    * a changed address removes the archived copy and the *Edit* pop-over says so only for a link
      that has one; *Delete* of an archived link leaves its blob; no other resource of the item and
      no other item changes (the paths written are exactly the item's).
  * **WP-140, the link part** (`noted-tui/tests/item.rs`): with the focus on Resources, `a`
    prompts for the address and then the title and sends `OpRequest::AddResource` with the item's
    hash as drawn; `r` prompts with the stored address and title and sends `EditResource` with
    only what changed; `d` asks first, `n` and `Esc` send nothing and `y` sends `RemoveResource`;
    every request carries the hash drawn and a stale answer reloads the item and says "changed
    meanwhile"; with the focus on Stages the same keys still mean add, rename and delete a stage
    (§9 "Keys (v1.2)"); `offers` lists a key only while it acts; the panel with no resource shows
    its empty line; snapshots with a link, an archived link and none, at 160×45, 120×40 and
    80×24, colour and `NO_COLOR` and `ui.ascii`, with no reversed cell and no background colour.
  * **WP-147** (`noted-server/tests/{files,blobs,item_page,server_security}.rs`):
    * *Upload:* a good file is 303 to the card; the stored bytes equal the sent ones; the
      description's `file_name` is the cleaned name and the card's title the given name or that
      one; on a copy of `store-basic` `noted.toml` is raised in the same batch (the paths written are
      the blob, its description, the item and `noted.toml`); the form in the page has
      `enctype="multipart/form-data"` and its fields in the order `csrf`, `hash`, `title`, `file`.
    * *Refusals:* a stale `hash` is 409, the page has the Attach pop-over open, the typed title,
      `data-unsaved` and "choose the file again", the item is unchanged and the bytes are stored;
      the same upload with the current hash is 303 and `blobs/` still holds one copy; a body of
      `MAX_BLOB_BYTES + 1` bytes, streamed and never held whole, is 413 with the page redrawn,
      leaves no temporary file and no description, and the next request works; no `file` part and
      an empty file are 422 "choose a file"; a `file` part before `hash` is 400; a missing, wrong
      or late `csrf` is 403 and no temporary file was created; a cross-site `Origin` is 403; no
      session is the sign-in redirect; `application/x-www-form-urlencoded` is 415; a body that ends
      before its closing boundary and one that a timeout cuts (a gated reader) leave nothing in
      the store and `noted doctor` is clean; with `MAX_BLOB_UPLOADS` uploads held open the next is
      503 and the held ones still finish.
    * *Names and types:* a part named `../../x\u{202e}fdp.exe` is stored under the cleaned name and
      no header, page or path holds the raw one; `GET /blobs/{sha256}` of a real PDF is
      `inline` with `filename*=UTF-8''…`, the sandbox policy and `nosniff`; of a file named `.pdf`
      whose bytes are not a PDF it is `application/octet-stream` and `attachment`; of `.svg`, of
      `.docx` and of `.html` with a script it is `attachment` for the first two and, for
      `.html`, `inline` in the sandbox as archives are today; no `Content-Disposition` holds a CR,
      an LF, a `"` or a byte above 0x7E outside the `filename*` value; a range request of a file is
      as for an archive.
    * *Build:* `cargo +1.88 build --workspace --locked` passes and `Cargo.lock` differs by `multer`
      (and the crates of its tree that the lockfile lacks) and nothing else; `cargo test` and
      `clippy` pass; `refresh.sh --check` and `editor_bundle.rs` are untouched.
    * *Hooks:* `data-file` carries the hash on the card of a file and `data-upload` is on the
      form; the markup has no class named in a script.
  * **WP-148, the CLI** (`noted/tests/files_commands.rs` new): `noted attach` prints the line of
    §6, `--title` sets the title, a missing file, a directory, an empty file and a file over 64 MiB
    exit 1 with the op's message and write nothing; `noted unlink REF RID` removes a link or a
    file resource, prints it, exits 1 for an unknown id, touches no other item and leaves the
    blob; `noted show --json` of a file has `file`, `media_type`, `size` and no `url`; `noted
    archive` skips a file resource; `noted doctor` lists a file whose description is
    missing as a problem (exit 1, no write refused) and, for a store without a remote or with
    the eager policy, a missing blob as a `note:` line that does not make it fail; under
    `blobs = "lazy"` it lists no missing blob; the commands are in
    `noted --help` and in the README's commands (`readme_commands.rs` reads them).
  * **WP-148, the TUI** (`noted-tui/tests/files.rs`, new, with its snapshots `item_files_*`): `f` prompts for a path and then a title and
    sends `AttachFile` with the typed path **unchanged** and the item's hash as drawn (the case uses
    a path that does not exist: `update` never reads the file system); the worker, given a
    temporary directory as `HOME`, expands `~` and `~/x` (with `HOME` unset the answer is `no such
    file`), a relative path, one pair of quotes and
    `\ ` before a space; it answers a missing file, a directory, an empty file and a file over 64 MiB with the
    messages of §9 and the prompt stays open with what was typed; a stale hash answers "changed
    meanwhile; the file is stored, press f again" and `f` with the same path attaches the same
    blob; the row of the new file shows the kind, title, type and size; `O` opens only a file whose
    bytes verify and says so for one that does not, and only a file of the safe types of §5.6: for
    `application/octet-stream`, `text/html`, `application/xml` and `image/svg+xml` it is not
    offered and says "`s` saves a copy", and a description that names `evil.command` with the type
    `application/pdf` gives the copy `evil.pdf` (never the stored extension); `s` prefills `./NAME` with the cleaned name and
    refuses an existing path; `o` on a text type shows the verified preview and on a PDF the
    message of §9; `d` on a file asks with "The file stays in the store"; a file whose bytes are
    missing is listed as not here yet, `offers` lists `r`, `d` and `e` and, with its description
    present, `o`, `O` and `s` too, and the worker answers "not here yet" with its reason when
    the store has no remote (the lazy fetch is `open_blob`'s existing code and has no case of its
    own here); the temporary
    copy of `O` is in a directory of mode 0700 and is removed when the TUI exits; snapshots as for
    WP-140 with a file resource.
* **What changes in the present tests (v1.3).** The assertions about markup, class names,
  navigation words and frames change; those about status codes, stored bytes, hashes and
  events stay, except where §10.2 changes a route's answer. Every other change is listed here
  with the WP that makes it and the wave in which the test would first fail without it; no
  other test changes, no test is `#[ignore]`d to pass, no suite is left red for a later wave,
  and the fixtures do not change. The list comes from a search of `crates/*/tests` and
  `crates/*/src` for `/tree`, `/todos`, `/search`, `ViewId::Tree`, `ViewId::Todos`,
  `ViewId::Search`, `Tab::Todos`, `Tab::Tree`, `Tab::Search`, `board-settings`, `data-live="todos"`,
  `"Preview"` and the stylesheet and script names.
  * *Unchanged, on purpose.* `item_format.rs` and `config.rs` read §4.2, the schema 2 block and the
    TOML examples of `DESIGN.md`, which M10 does not edit except that D44 adds a third example
    to §4.2 (the two that the tests read are byte for byte as before, and WP-146 adds the third
    comparison); `sync_api.rs`, `restart.rs`,
    `activity.rs`, `render.rs`, `editor_bundle.rs`, every test of `noted-core`
    (but `items_query.rs`, which is new, and the cases that "Resources and files" below lists)
    and of `noted-sync` (the same), `noted/tests/local.rs`,
    `sync_commands.rs` and `server_commands.rs`; the v1.2 forms of `POST /items/{id}/labels`
    and `POST /workflows/{slug}`, which keep working (D42, §10.2); `stages.rs`'s tracker cases
    (the classes stay, WP-133); `preview.rs`'s three codec cases.
  * WP-131, wave 1: until WP-138 `/tree`, `/todos` and `/search` still draw pages (marked
    Items) and `GET /items` is an adapter that redirects to `/tree`, so `frame.rs`
    `signed_in_frame_has_labels_and_orders_stylesheets` keeps its five paths and its selectors
    (Workflows is followed by Labels in both navigations, the two stylesheets are linked in
    order, `app.js` is deferred, the editor script is not on these pages) and gains the checks of
    the shell case above. `assets.rs` `plain_assets_serve_their_source_files_in_order` lists the
    files of §10.3 in order. `dashboard_navigation_tracks_each_page` (in the split file) expects
    the bottom bar `["Board", "Items", "New"]` where it expected `["Board", "Todos", "Tree",
    "Search", "New"]`, and the entry marked in the header and in the bar to be `/items` for
    `/tree`, the item page, its edit page, `/todos` and `/search` (it kept `/board`,
    `/workflows` and `/items/new` as they are, and "More" for `/workflows`); it keeps its check
    that exactly one entry is marked and that `/sync` is absent without a remote. In
    `search.rs` (lines 124 and 218) `nav a[href='/search'][aria-current='page']` becomes
    `nav a[href='/items'][aria-current='page']`, the frame forcing it; every other assertion of
    those cases stays. `server_security.rs` lists the three new routes. The pure move of
    `item.rs` and `tree_items.rs` changes no assertion. The adapter uses nothing of its query, so
    the frame's search `q` and the item page's "Open in Items" (`root`) have no effect before
    WP-138, and **no test of waves 1 and 2 asserts what `/items` shows for a `q` or a `root`**:
    each asserts the `href` or `Location` its page writes, and WP-138 asserts the page.
  * WP-133, wave 2: none (the tracker's classes stay); a test that reads the old polyline's `d`
    attribute, if the search finds one, changes in this package to read the path's end points.
  * WP-134, wave 2: `board.rs` `columns_round_trip_and_refusals` keeps its posts and gains the
    new actions (the old rows stay); `board_columns_metadata_filters_and_options` reads the
    menus in place of the Columns box; the message cases (`move_and_undo_an_unranked_open_card`,
    `receipt_restores_the_shown_rank_and_cannot_undo_another_move`,
    `native_move_and_undo_redirect_keep_submitted_query_and_fragment`) keep every post,
    redirect, hash and write and read `[data-toast]` where they read the message box;
    `board_scroll_region_is_a_named_tab_stop_with_keyboard_instructions` keeps the scroll
    region's name, tab stop and instructions.
  * WP-135, wave 2: `item_page.rs` (`main_sections_sidebar_forms_and_editor_assets`,
    `fixture_item_links_resources_and_progress`, `item_reference_and_badges_share_the_board_vocabulary`,
    `issue_relationships_child_creation_tree_rows_and_activity`) read the side column where they
    read the Attributes card and the sidebar, with the same values; the label and move
    forms are read as native forms with the `hash`; `stages.rs` keeps every post.
  * WP-136, wave 2: the 52 snapshots `tree_*` and `todos_*` and the `search_help_search*` ones
    become `items_*` (new names; the old are removed in the same commit), `architecture`'s
    nine frame and four composer snapshots change where the frame gains the size class;
    `keymap.rs` `lowercase_a_is_scoped_to_tree_and_item` expects `Items` where it expected
    `Tree` and keeps the release-event and single-binding checks; `no_view_binds_a_key_twice`
    stays; `script_switches_views_answers_prompt_and_quits` and
    `tree_actions_keep_the_index_that_prompted_the_choice` keep their keys and store
    effects with `ViewId::Items`; in `board.rs`, `editor.rs`, `sync.rs` and `workflows.rs` the
    lines that name `ViewId::Tree`, `Todos` or `Search` become `ViewId::Items`, nothing else;
    `skeleton_views_offer_their_bound_actions_and_draw_without_effects` checks seven views.
  * WP-137, wave 3: `preview.rs` `native_preview_button_renders_the_draft` and
    `preview_form` keep the no-script button; `item_edit.rs` reads the details fields in the
    one form; the pane tabs are read as "Write" and "Read"; `frame.rs`
    `editor_field_preserves_form_values_and_only_marks_requested_previews` keeps what it checks
    with the new tab names.
  * WP-138, wave 3: every request that asks for `/tree`, `/todos` or `/search` only to get a
    signed-in page that answers 200 asks for the address that `to_query` makes of it instead,
    with every assertion unchanged: `frame.rs` (`/todos?view=all` of
    `native_forms_key_history_to_the_version_they_submit` and the three paths of
    `signed_in_frame_has_labels_and_orders_stylesheets`), `server_security.rs` (the `get("/tree")`
    that expect 200, at about lines 329, 344, 391, 495, 652 and 691), `stages.rs` (`/todos` at
    about lines 58 and 1013), `board.rs` (`/todos` at about lines 117, 851 and 868),
    `labels.rs` (`/search?q=slurm`) and `sync_page.rs` (`/tree`); a test of the login
    redirect (`/login?next=%2Ftree`) keeps asking for the address it names, and a `next` field
    posted to an old address stays as posted. The tree cases of `items_tree.rs`
    (`damaged_tree_shows_lost_items_children_and_backlinks`,
    `fifty_redirects_and_searches_observe_every_creation`) read `/items`, with the same rows;
    `todos.rs` (`label_pills_and_versioned_advance`, `filters_and_sort_orders`) and `search.rs` read
    `/items` for what they read on `/todos` and `/search`, and check each old address as a
    redirect; `search.rs` `manifest_and_its_icon_are_served_by_the_router` is untouched;
    `item.js`'s one line, `data-live="todos"` → `"items"`, is read by `item.js`'s `node` test.
  * Links the pages write (§10.2 "Links the server writes"), each in the wave of the package
    that owns the file: `layout.rs` (the breadcrumb's "Tree" is "Items" and links `/items`,
    WP-131), `item.rs` ("Browse subtree" is "Open in Items" with `/items?root=ID`, WP-135),
    `item_edit.rs` and the delete handler (the "Back to tree" links are "Back to Items" and the
    cancel path and the redirect after a delete are `/items`, WP-137 for `item_edit.rs`, WP-135
    for `item.rs`), `labels.rs` (its "Back to tree", WP-143). `login.rs` keeps its default
    destination `/tree`, which answers with the redirect: no test of the login changes
    (`server_security.rs:483` keeps `/tree`). No present test reads these link texts; a test
    that does changes in the same package with the same invariant.
  * WP-139, wave 3: `workflows.rs` cases that post `stage_name`, `stage_id` and the needs of a
    row read the needs fields of the one form; the cases that post the three row buttons keep
    their posts; the list page is read as the table.
  * WP-140, wave 3: the 23 snapshots `board_*` and `item_*` and the `offers` assertions in
    `item.rs` (UI3-1: `Space` on a done stage).
  * WP-141, wave 4: the 18 `workflows_*`, the 5 `sync_*` snapshots and the Help lines of
    `search_help_*`; `sync_offers_only_pages_that_can_scroll_and_replays_the_same_distance` and
    `narrow_help_wraps_and_scrolls_through_the_last_binding` keep their meaning.
  * WP-142, wave 4: `browser.mjs`, `shots.mjs` and `browser.rs` as above; the cross-page lines
    of `server_security.rs` and `frame.rs` that name the old navigation.
  * WP-143, wave 4: `labels.rs`, `sync_page.rs`, markup only.
  * **Resources and files** (D43 to D45), each with the invariant that holds after it:
    * WP-146, beside wave 2: the three test literals that build a `Resource` (`noted-sync/tests/sync.rs`,
      and the tests of `noted-core/src/item.rs` and `noted-core/src/ops/labels.rs`) gain
      `file: None`; the three bodies that build one (`add_resource`, the reader, `merge_resource`) set
      the field: the same item bytes as before, the same assertions.
      `item_format.rs` gains a third block and changes no assertion. `store-v12` and
      `store-basic` are not touched.
    * WP-135b, wave 3: the cases of `item_page.rs` that read the old resource list, which has no
      buttons for edit and delete and is left out when empty, read the card and the panel that
      is always drawn; the invariant is that a link is shown with its title or host, its note and
      its archived copy as before, and that the write of each button is one op with the hash seen.
    * WP-140, wave 3: the `item_*` snapshots without a resource gain the empty Resources panel
      (the rule "a panel with nothing in it is left out" does not apply to it, §9); they are among
      the 23 that WP-140 already changes and the invariant is the same cell for cell outside that
      panel.
    * WP-147, wave 3: three cases of `noted-server/tests/blobs.rs`, because the answer of
      `GET /blobs/{sha256}` gains the name (§5.6). `archived_fixture_requires_session_and_serves_html_inline`
      asserted that the inline archive has no `Content-Disposition`: it asserts `inline;
      filename*=UTF-8''NAME` with the cleaned file name of the archive's description.
      `inline_types_and_download_fallbacks` gives every description the name
      `../untrusted".html` + CR LF + `X-Injected: yes` and asserted no header for a shown type
      and exactly `attachment` for a download: it asserts `inline; filename*=…` and `attachment;
      filename*=…` with the cleaned name `untrusted%22.html%20X-Injected%3A%20yes`, and that no
      header value holds CR, LF, a raw `"` or a byte above 0x7E; its table keeps every row and
      gains `image/svg+xml` as a download and `image/jpeg`, `image/gif` and `image/webp` as shown.
      `single_ranges_head_and_empty_blobs` asserted exactly `attachment` for the empty blob: it
      asserts `attachment; filename*=…` (its other assertions, the 416 answers without the
      header among them, are unchanged). Invariant that holds in all three: status, sandbox
      policy, `nosniff`, `Content-Type`, length, ranges and bytes as before; a blob without a
      `file_name` has the headers it had (new case: a description with no name).
    * WP-142, wave 4: the `resource.*` family of `browser.mjs` reads the new pop-overs; its cells
      keep proving that a link is added, archived and noted, and gain Edit, Delete and Attach.
  * The rest: no change.

**Changed (M11):** the tests of M11 (PLAN.md, M11; `docs/work/ui-rework-2.md` §6.5). The rules
above hold. No fixture file changes (a todo's stages are tested with the fixture's todos; the repository
cases of the M11 plan were never built and are the tests of M12, below), every case runs
without a network, a terminal or a browser except the Chromium suite (`#[ignore]`) and
`node --check`, a case is accepted only by its owner and a later package may extend it, never
weaken it. Each case below names the package and the file it goes in.

* **Parent tree** (WP-154; `noted-server/tests/parent_tree.rs`, new, and the cases that change
  below): the markup of `parent_tree` on `store-v12` and on a generated store of 3,000 items:
  `div[data-tree]` holds nested `ul`/`li[data-tree-item]`; every row but the item itself has one
  radio `name=parent` and the first has the value `""`; the item has no radio and its subtree no
  row ("and N below it"); the branches on the path to the chosen row are open and the others
  closed with their count; the current parent is marked "now"; a parent that is gone gives
  "Unavailable parent (ID)" and no "now"; a title with markup characters is escaped; a title of
  400 characters is cut with its whole text in the `title` attribute; a row at depth seven has
  its "in PARENT" line and a row at depth six has none; the rows never exceed `MAX_ITEM_ROWS`,
  the path to the current parent is in them, and the sentence says how many are left out, with
  the words of the page (the wider view on the item page; "Use the item page …" on the editor
  page; "Create it, then use Move …" on the new-item page, which has no "Wider view" link and no
  sentence that names Find); on a copy of `store-damaged` the orphan and the two cycles are drawn
  after the roots under "Lost and found", the heading has no radio, and each lost item has one
  that can be ticked (a Move to it is refused by `ops::move_item` with a 422 that keeps the row
  ticked and writes nothing); the
  wider view `GET /items/{id}/move?q=` draws only the matching rows and their ancestors, all
  open, and "No item has that in its title" for none; 404 for an id that is not an item; `POST
  /items/{id}/move` is the existing route and these cases post to it with the radio's value: to a
  parent, to `""`, to a descendant (422 with the pop-over open and its sentence, nothing
  written; a descendant has no row, so no radio is ticked), to a gone parent (422 with the
  pop-over open, its row "Unavailable parent (ID)" ticked, nothing written), with a stale hash (409 with `data-unsaved`, the choice and
  its path open, nothing written); the editor and new-item pages hold the same markup in their
  details column and post `parent` with their form (the `hash` of the item, unchanged
  semantics of `save_edited_item`); no markup carries a script, an inline style or a `data-pick=parent`.
  `parents.js`: `node --check`; the Chromium suite gains `parent.tree.*` cells (open a branch,
  find, choose, cancel restores the radio, the Find text and the folds and only those, keyboard
  only, 320 px still reaches Move), written by WP-161.
* **Stage page** (WP-153 core, WP-156 browser; `noted-core/tests/replace_stages.rs`,
  `noted-server/tests/stage_edit.rs`, both new): `replace_stages` on a copy of `store-v12`: a
  stage kept by `id` keeps its status, note and time when its name and needs are unchanged and
  has `updated` now when either changed; a new stage is `not_started` with a fresh id; a removed
  stage takes its status and note and the needs that named it with it; the order is the draft's;
  an unchanged draft is `Ok(None)` and writes nothing; one stage removed from a one-stage todo is
  `LastStage`; an empty key, a repeated key, an unknown id, a repeated id, a need on no draft, a
  cycle, a need on itself and more than `MAX_STAGE_NEEDS` write nothing and say why; a stale
  `expect` writes nothing; a note is `NotATodo`; the item's hash, the log and `todo.workflow`
  are as before except the stages (no `stage` event; a `state` event exactly when the derived
  state changes: a draft that removes the last unfinished stage of an open todo writes `state
  open→done` and one that adds a stage to a done todo writes `state done→open`, in the same batch;
  no `labels` event); the same drafts that `edit_stages` would produce step by step give the same
  item bytes (the equivalence case; the log may differ, because steps can write a `state` event
  and its opposite where the draft writes only the net change: remove the last unfinished stage
  and add another is two events in steps and none in one write); the schema is raised
  when a need is new. The page: `GET` draws the editor with the statuses read-only, `data-origin`,
  `data-effects` and the item's `hash` and one `was` per stage; `POST …/preview` writes nothing
  and answers the fragment with the effects list; `POST` redirects to the item and the item's
  stages are the draft's; a save that drops a stage with a status or a note without `drop` is
  422 and writes nothing, with it it writes; a stale save is 409 with the draft, the current
  statuses, a stage added elsewhere as a card marked "added elsewhere" and a stage removed
  elsewhere named; a cycle is 422 with the sentence and the draft; no script: each action posts
  and draws again; `then=stages` on `POST /items` redirects a created todo to the page and
  anything else to the item; a note is 404; every case also runs with the form's fields in the
  order the Workflows page posts them.
* **A todo with its own stages** (Q42; WP-153 core and CLI, WP-155 TUI, WP-156 browser;
  `noted-core/tests/replace_stages.rs`, `noted/tests/todo_stage_commands.rs`, `noted-tui/tests/items.rs`,
  `noted-server/tests/stage_edit.rs`): `create_item` with `own_stages` on a copy of `store-v12`
  writes a todo that has no `workflow` key and one stage "Done", and succeeds on a store whose
  `todo.default_workflow` names a workflow that is not there (it reads neither); with
  `workflow: Some(_)` it is `Invalid` (key `workflow`) and writes nothing; for a note the flag is
  ignored as `workflow` is; a todo made with `workflow: Some("simple")` keeps `workflow = "simple"`
  after `replace_stages` changes its stages; v1.1 reads the file, because `workflow` is an `Option`
  there too (`8816edc`, `item.rs:635`) and the todo `01M8S1XAQ5Y1WSVDHG0MDZ67K9` of `store-basic`
  has none (no new test); `noted add --own-stages`
  implies `--todo`, conflicts with `--workflow` and prints the id; the new-item page offers
  "None, my own stages" (value `-`), posts it, and the stage page of the new todo says "These
  stages belong to this todo." with `data-origin` and no "Started from"; a made-up post with
  `workflow=-` for a note is 422; the TUI's chooser lists the entry last and sends
  `own_stages: true` in `OpRequest::Create`; the Board's and the Items page's Workflow filters
  list no entry for it and a filter on a slug does not match it.
* **TUI** (WP-155, WP-160; `noted-tui/tests/items.rs`, `item.rs`, `architecture.rs`):
  *outline* (WP-155): the rows of the move prompt for `store-v12` as `render_to_string` at
  160×45 and 120×40 (indent, "(now)", "Top level", the item and its subtree absent, "in PARENT"
  at depth seven, an id for a shared title); typing filters by the row as drawn, the matching
  rows keep their indent, an ancestor that does not match is not shown and typing a parent's name
  lists its deep children; Enter sends `OpRequest::Move` with the observed index, the hash as
  drawn and `Placement::Last`, except that Enter on the current parent's row ("(now)", or "Top
  level" for a root item) sends no request, writes nothing and says "already under TITLE" or
  "already at the top level" as information; with `ui.ascii` and `NO_COLOR` no cell has a colour that the
  theme does not give; 80×24 still shows every row narrower.
  *Stage graph* (WP-160): `Tab` moves the focus between the
  list and the graph, the arrows and `hjkl` walk along the edges as `graph_step` does (the
  tests of `graph_step` move with it to `widgets/graph.rs` and keep their assertions), a list
  key acts on the focused node, no graph focus where no graph is drawn (the rule of §9 "Items");
  `noted todo stage add|rename|mv|rm` (WP-153; `noted/tests/todo_stage_commands.rs`,
  new): each is one `edit_stages` call, a stale hash and the last stage are exit 1 with the
  op's message and nothing written.
* **What changes in the present tests (M11).** Only the tests that read the parent control
  change; each is changed by the package named, in the wave
  in which it would first fail, with the invariant that holds after it. The list comes from a
  search of `crates/*/tests` and `crates/*/src` at `83e90c0` for `data-pick=parent`,
  `[data-pick='parent']`, `select[name=parent]`, `input[name=parent]`, `"— "`, `parent_picker`,
  `parent_select`, `parent_choices` and `PickKind` with `parent`; WP-154 repeats it before it
  reports and names any further hit.
  * *Compile-only.* `NewItem` gains `own_stages`; the three literals that do not end in
    `..Default::default()` (`noted-server/tests/sync_page.rs:157`, `noted-server/tests/browser.rs:43`,
    `noted-server/src/pages/item_edit.rs:542`) gain `..Default::default()` and nothing else, **all three in WP-153**:
    without the third `noted-server` does not compile on WP-153's branch, and WP-154 cannot add it
    first, because clippy's `needless_update` refuses `..Default::default()` while the field is
    absent. WP-156 replaces the third by its own `own_stages: …` in `new_item()`, because a literal
    that names all eight fields and ends in `..Default::default()` fails `needless_update`. No
    assertion changes. The count at `14d5e87`: `grep -rn "NewItem *{" crates --include='*.rs'`
    (`src` and `tests` of all seven crates) finds 59 lines, of which one is the definition
    (`ops.rs:59`), one a pattern (`noted-tui/src/views/item.rs:124`, `NewItem { place, .. }`, which
    compiles as it is) and 57 literals; read one by one, 54 of those have a `..` and exactly these
    three do not. WP-153 repeats the grep before it reports and names any further hit.
  * *Unchanged, on purpose.* The fixtures; `item_format.rs`'s three blocks and `config.rs`'s;
    `ui_parts.rs`, whose picker cases
    use the string `"parent"` only as the name of a generic picker (the component stays for
    labels and filters); every test of `noted-sync` except the one test literal; the
    event tests; every TUI snapshot outside `items__*` and `item__*`; `board.rs`'s `m` cases (the
    Board's `m` moves a card to a column and `tests/item.rs`'s `m` is the archive preview's scroll;
    neither is the parent prompt).
  * WP-154, wave 2: `item_page.rs` `tree_actions_respect_original_confirmations_and_neighbours`
    (251, 255: the picker lists `[data-pick=parent] input` and its text has the old "— " prefix),
    `deleted_move_shows_destination_without_writing` (309: `select[name=parent] option[selected]`
    in the fallback page), `parent_form`, `each_side_form_refuses_a_stale_hash_and_a_bad_value_with_its_panel_open`
    (938 to 968), `cancel_is_a_link_that_writes_nothing_and_the_parent_picker_leaves_out_the_subtree`
    (1167 to 1195) and `parent_is_a_searchable_single_choice_list_that_redraws_the_typed_choice`
    (1577 to 1625); `item_edit.rs` `the_parent_select_leaves_out_the_item_and_its_subtree_and_names_an_unknown_parent`
    (725 to 760), `the_pickers_hold_the_rows_that_a_script_shows_in_the_summaries` (902 to 977),
    `the_summaries_of_labels_and_parent_follow_a_pick_and_a_cancel` (1615, driver) and the lines 1462
    and 1476 of the case that builds a driver page. Invariants that hold after them, in place of
    "a flat radio list in a `data-pick`" and "a `select`": the chosen parent is the one radio
    `name=parent` that is checked, with its path open; the item and its subtree are not offered
    (no radio for them); "Top level" is the radio with the value `""`; a gone parent is named
    "Unavailable parent (ID)"; a stale or refused post draws the pop-over open with the choice
    ticked and `data-unsaved`; the write is the same `ops::move_item` with `Placement::Last` and the
    hash seen; the editor posts the same `parent` field to `save_edited_item`. The status codes,
    stored bytes, hashes and events that these cases assert stay.
  * WP-155, wave 3: `noted-tui/tests/architecture.rs`
    `parent_choice_filters_by_a_literal_case_insensitive_substring` (1521) reads the rows as the
    outline draws them; the invariant that stays is the literal, case-insensitive match of the
    prompt's `matching` over the row as drawn (a title is still a substring of its row, "DER sPaRe"
    still lists "Order spare disks" and "disk Order" still lists nothing, and Enter on no match
    still does nothing), with `Msg::Paste` and typed keys; `items.rs`'s `m` case (839) only
    checks that the key is offered and does not change; the `items__*` snapshots that show the
    move prompt are re-rendered (cell for cell outside the prompt).
  * WP-161, wave 7: `browser.mjs` `chooseParent` (2339 to 2352) and `parentPop`, which read
    `[data-pick=parent]`, read the tree: open the pop-over, optionally Find, tick the row by its
    `data-tree-item`, press Move; the cells keep proving that a parent is chosen from the item
    page and from the editor, that Cancel writes nothing and that a stale save keeps the choice.
  * The rest: no change.

**Changed (M12): the tests of M12** (PLAN.md, M12; `docs/work/repositories.md` §12). The rules above
hold. **No fixture file changes**: a test makes a repository with `ops::add_repository` on a copy of
`store-v12` or `store-basic`, and a store at schema 3 by editing the `noted.toml` of a copy (WP-171,
before any op writes level 3). Every case runs without a network, a terminal or a browser, except
the Chromium suite (`#[ignore]`), `node --check`, and the **real-`git` tests**, which run a local
`git` (2.30 or newer, on `PATH`) against a repository made in a temporary directory with `git`
itself; where `git` is missing they **fail** with `these tests need git 2.30 or newer on PATH`
(an `#[ignore]` would hide the one layer that shows the hardening works). Two cases are
`#[ignore]`d, each with its reason: `network_clone` (needs the internet and `NOTED_TEST_REPO`) and
the compatibility case with the older binary (`NOTED_V12`). A case is accepted only by its owner and
a later package may extend it, never weaken it.

* **Schema levels** (WP-171; `noted-core/tests/schema.rs`, `noted-sync/tests/schema.rs`,
  `noted-server/tests/sync_api.rs`): `config::SCHEMA == 3`, `MIN_SCHEMA == 1`; a copy of `store-v12`
  whose `noted.toml` says 3 opens, syncs with a server that says 3, `doctor` prints `schema 3: …`
  and finds nothing, and one that says 4 is `StoreError::Schema` with `the store has schema 4; this
  version of noted supports schemas 1 to 3`; `required_schema` of **every doc of the three fixtures**
  equals what it was (a table, so that the classifier's new line cannot change an old answer);
  `ops::schema::raise` raises to the highest level of the batch and never down (a fake level-3 doc
  stands in until WP-172b, through a test-only hook of the classifier that WP-171 owns); `Store::write`
  and `install_pull` refuse a doc of level 3 under `schema = 2` with `NeedsSchema { needs: 3, states: 2 }`
  and under `schema = 3` accept it, and the message of a level-2 doc is the same bytes as before;
  `raise_schema` (`doctor --fix`) raises to the highest level; a client with header 2 against a
  store at 3 is `400 schema_required`, one with header 3 is served, an M12 client at 3 against a
  server that says `max_schema: 2` stops with `the local store has schema 3; the server supports up
  to 2; update the server` before any transfer (the cursor and the base unchanged), and `Info` of
  an M12 server says `max_schema: 3`.
* **The pure part** (WP-172a; `noted-core/tests/repository.rs`): `check_address` on the table of
  §4.2 rule 2 (every form accepted, with the kind it gives; every refusal with its sentence: a leading `-`,
  a user name or password in `http(s)` and `git://`, `file`, `ext::`, `git://`, `ftp`, a bare path,
  a control character, a `\`, a space, an empty host, a host that starts with `-`, a port out of
  range, a `[::1]` form, an over-long value); `check_ref` (the accepted alphabet, every refusal of
  `git check-ref-format --branch` plus ours, among them a name of exactly 40 and of 64 hex digits) with the **cross-check against real `git`** (the one
  pure test that runs a process: every accepted ref passes `git check-ref-format --branch`, every
  ref of the experiment list that git refuses is refused by ours); `check_pin` (40 and 64 lower-case
  hex only); `http://` is `Ok(AddressKind::Http)` and `HTTP_NOTICE` is one line with no full stop and
  nothing that `clean_line` removes; `RepoInput::parse` (first `#`); `clone_address` (`OWNER/REPO` is `https://github.com/OWNER/REPO.git`);
  `shell_quote` (a value with `'`, a space, `$(…)`, a newline, a leading `-`: the quoted text read
  back by `sh -c 'printf %s ARG'`, a test that runs `sh`); `clone_command` and `git_command`
  character for character; `clone_dir_name`; `clone_dirs` on a temporary directory; the eleven
  constants have the values of §5.1.
* **Format and merge** (WP-172b; `item_format.rs`, `noted-core/tests/merge.rs`, `noted-sync/tests/sync.rs`):
  the third block of `item_format.rs` becomes four: the block after "The table has `git` where a link
  has `url`:" parses, `validate()` is `[]`, `to_bytes()` is identical, `resource.git` is set with no
  `url`, `Resource::kind` is `Repository`, `item.needs_schema_3()`; `needs_schema_3` is false for a
  link, a file and an item whose title or body says `git` or a github URL; two of `url`, `file`,
  `git`, or `archive` on a repository, are problems of `validate` and nothing else of a repository is;
  **a link with `git_ref = "x"` and no `git` (R170-9) parses, `validate()` is `[]`, `needs_schema_3`
  is false, `required_schema` is the level it was before M12, `to_bytes()` is identical when the
  input has `git_pin` and `git_ref` after the known keys in that order (where the writer puts unknown keys) and keeps both otherwise, a store at
  schema 1 or 2 with such an item is `Consistent` and a sync round carries it, and `noted doctor`
  lists it as a problem of the second class**; a stored address that fails its check is read,
  shown, **written back byte for byte** and is not a problem of `validate`; the classifier finds a
  quoted key `"git"` and an inline table, and does not raise on `github` in a title; `merge3` of
  two sides that edit different keys of one repository (title and branch) gives both, of two that
  edit the triple differently gives one value as a whole and the conflict record for the other, of
  one that removes the resource and one that edits it gives the rule of resources; a whole-file
  edit that gives a resource two kinds is unmergeable and keeps both copies; a sync round that
  carries a repository pushes the item and no blob (`has_blob` calls: none for it) and pulls it
  into a second store, byte for byte; a store at schema 2 plus a repository is `Inconsistent`
  until `doctor --fix`.
* **The three ops** (WP-173; `noted-core/tests/repositories.rs`, new): `add_repository` writes
  exactly the item (`items/ID.md`) and, on a schema 2 store, `noted.toml` with `schema = 3` **in the same batch**
  (the paths written are checked), no event of its own, no pin; a stale `expect` writes nothing; a bad address
  or branch is `Invalid` with the key and the sentence and writes nothing; two equal repositories are
  two resources; `edit_repository` changes address, branch, title and note, **drops the pin when
  the address or the branch changes** and keeps it when only the title or note does, writes nothing
  for an unchanged patch (`Ok(None)`), refuses a link (`Invalid`), edits the title of an item whose
  stored address fails its check and leaves the three keys; `pin_repository` sets, clears and
  leaves unchanged, refuses an address or branch that is not the stored one (`the reference
  changed`), a pin that fails `check_pin`, a link, an unknown id; `set_archive` and `edit_resource`
  refuse a repository; `remove_resource` and `set_resource_note` work; the one op that writes a
  pin is `pin_repository` (a `grep` test of `crates/*/src` for `git_pin` writes outside `ops`/`item`).
* **The store's watcher** (WP-174a; `noted-core/src/store/watch.rs` unit tests,
  `noted-core/tests/watch.rs`, new): `watch_plan` on a root with `items/`, `workflows/`, `blobs/` and
  `.noted/repos/A-B/.git/objects/ab/` is the root with `NonRecursive` and the three directories with
  `Recursive`, in that order, and the closure that asks "is a directory" is asked those three names
  and nothing else; with `workflows/` absent, three entries; `needs_scan` has today's truth table
  (true for the root, `noted.toml`, `items/…`, `workflows/…`, `blobs/…`; false for
  `.noted/index.json`, `.noted/repos/A-B/.git/HEAD`, `README.md` and a path outside the root),
  written first against the present code; on a real watcher, files and directories made under
  `.noted/repos/` give no wake within 2 s, a write under `items/` gives one within 10 s, and a
  `workflows/` made after the start is watched after the next scan; on Linux only (not run on
  macOS; the report says so) the `inotify wd:` lines of `/proc/self/fdinfo/*` do not grow when 200
  directories are made under `.noted/repos/` and grow when 20 are made under `items/`; every
  present test of the change feed passes unchanged.
* **`noted-git`** (WP-174a with `FakeGit`; WP-174b with `RealGit`; WP-175 the actions;
  `noted-git/tests/{calls,env,clean,actions,real_git,boundary}.rs`): *With `FakeGit`:* the argument
  vectors of C0 to C10 **as lists**, in order, with `--` and the `HARDEN` list; the environment
  (§5.8 rule 2) and that `GIT_DIR`, `GIT_SSH`, `GIT_EXEC_PATH` of the caller are **not** passed; the
  mode, the timeout of each call; **every call that any action records is one of C0 to C10: the
  subcommand is one of `--version`, `clone`, `rev-parse`, `fetch`, `switch`, `status`, `config`,
  `for-each-ref`, `merge-base`, `rev-list`, and the one `config` call has the vector of C6, which
  reads a key (so "never `config`" is "never a `config` write", and the test does not fail on C6
  or get weakened to pass)**; `GitArg::value` refuses a leading `-`; `clean_line` on ESC, OSC,
  8-bit CSI, bidi controls, `\r` progress and an over-long line; `choose_mode`; every failure sentence
  of §6.9 of the design doc; the order of the actions and **the one `pin_repository` call with
  `Expect::Hash(t.hash)`**, a stale write (`GitFailure::Stale`, the clone kept); **the R1 tests, in
  three parts, none of which calls `git`**: WP-175 (`actions.rs`, which owns no binary and has no
  dev-dependency on the other crates) drives `Store::open`, `Index::build`, `ops::load_item`,
  `Store::inconsistent_docs`, `ops::edit_repository` and `inspect` on a missing clone with a
  recording `git` first on `PATH` and with a `FakeGit` that panics when called, and reads
  `crates/*/src` to show that no source outside `noted-git` starts a process that is `git`; WP-176
  owns the process-level half (the recording `git` on `PATH` through `noted show`, `noted doctor`,
  `noted sync` and every page of `noted serve`); WP-177b the TUI's `Tick`, `Reloaded`, view
  changes, item opening and pastes. *With `RealGit::for_tests`* (no network:
  the address is `https://example.org/team/repo.git`, rewritten to a local bare repository by
  `url.….insteadOf` in a temporary `HOME`, and `file` is allowed for that runner only): a clone at the tip
  and at an older pin; `update` with a new commit in the source (the pin moves, HEAD moves); an
  annotated tag; a branch and a tag of one name (the branch wins); a missing ref (the pin stays); a
  hostile template and a repository whose own config sets `core.sshCommand` and `core.fsmonitor` to
  a script that writes a marker file (**no marker is written**); a hostile `.gitmodules` (nothing
  runs, no submodule directory); a source whose `remote:` lines hold control characters (the text
  returned has none); a killed clone and a timeout of one second against a `uploadpack` that sleeps
  (`.new-ITEMID-RID` removed and **no `git` child left**, checked by the process group); a cancel; a
  clone past a size limit of a few KiB; a dirty tree (`update` pins and does not move); **a clone with `BISECT_LOG` (after `git bisect start`), with a stopped rebase (`rebase-merge/`) and with a merge in progress (`MERGE_HEAD`): `update` pins, HEAD stays, the sentence names the operation, and no C4 is run (the recorded calls)**; a detached HEAD
  on no ref (does not move; **also when only `refs/stash` or `refs/bisect/*` holds the commit**);
  **a second `update` moves the HEAD that the first one detached at the tip, and a `clone` that
  fetched its pin by id leaves a clone that a later `update` can move (C7 names `refs/noted/*`); a
  commit made on top of it is refused**; **an ignored file and an ignored directory that the target commit tracks
  are still there after `update` and after `clone` of an existing clone, the answer is `nothing was
  moved` with git's line, and the pin of `update` is written** (`repositories.md` §7.3a, rows 1 and 2),
  an untracked file in the way gives the same answer, and a clone whose `sub/` is unreadable (C5 prints
  `Permission denied` and exits 0) is not moved; **a branch of the clone named like the 40-digit pin
  (`git branch PIN HEAD~1`): `update --to PIN` and `clone` land on the pin, not on that commit; and
  `for-each-ref refs/remotes` lists the same ids before and after `update` while `refs/noted/tip`
  moved**; an `origin` that is not the address (`Elsewhere`); two processes on one
  clone (the lock); **without `for_tests`, the same clone fails with `transport 'file' not allowed`**.
  `boundary.rs` reads the manifests (`noted-git` is a dependency of `noted` and `noted-tui` only), the
  sources of `noted` and `noted-tui` (neither names `for_tests`), `cmd/serve.rs` (names no git item), and
  asserts `RealGit::new()` allows exactly `http:https:ssh`.
* **The CLI** (WP-176; `noted/tests/repo_commands.rs`, new): `noted repo` through the binary with
  a **fake `git`**: a shell script that the test writes first on `PATH`, which appends its argument
  list to a file and answers like the cases of §6.9 (a fixture; no network): `add`, `edit` (the pin
  dropped, said; `add` of an `http://` address prints the notice line on standard error and an
  `https://` address does not), `clone`, `update`, `update --to`, `status`, `path`, their exit codes and texts; `add`
  and `edit` and `status` without a clone and `path` run **no git** (the file stays empty); the
  schema notice for 2 to 3 prints once, on standard error, and not for the second repository; `show`
  and `show --json`; `unlink` (the sentence about the clone); `archive` skips; `link` refuses a
  repository address; `doctor` lists a stored bad address with its key, a stray `git_ref` or `git_pin` on a link (R170-9), a directory of
  `.noted/repos` that no resource names and a `.new-*`; the help of `ADDRESS` says "do not put a
  password or a token in the address".
* **The browser** (WP-178; `noted-server/tests/repositories.rs`, new, `tower::oneshot`): the Add
  pop-over posts to `POST /items/{id}/repositories` with the item's hash and creates the card
  (`data-repo`, title, address, branch, `data-pin`, `code[data-clone="noted"]` with the text of
  `clone_command`, the "Without noted" `<details>` with `code[data-clone="git"]` with the text of
  `git_command`, the sentence `Clones are made on a device with noted; this page cannot see them.`,
  no Open, no Archive, no download); the Edit pop-over posts to `…/repositories/{rid}`; Delete is
  the existing route and its confirmation says that a clone stays; a 409 and a 422 draw the item
  page with the pop-over open, the typed text and `data-unsaved`; a bad address is refused with the
  sentence of the check and writes nothing; `#main` and a filled different `branch` is 422; an edit
  of the address drops the pin; the card of a stored bad address is text with "this address fails
  its check" and **no `data-clone` and no `data-copy`**; **no route writes a pin** (a post with a
  `git_pin` field changes nothing); the server's tests drive `noted-server` with a `FakeGit` that
  panics: not reachable, because the crate does not link it (`boundary.rs`); no other page lists a
  repository; `data-copy` is a script gesture (without the script the button is absent), `ui.js`
  passes `node --check`.
* **The TUI** (WP-177a, WP-177b; `noted-tui/tests/{item,resources,architecture}.rs`): the panel's
  rows with and without a pin and a clone directory (`Snapshot.clone_dirs`), the empty line, `g`,
  `r`, `e`, `d`, `p`, `y` with the hash as drawn, `x` and `o` not offered, a refusal keeps the
  prompt and the typed text, a stale hash reloads and says `changed meanwhile`; `OpRequest::AddRepository`
  and `EditRepository` are performed by `perform`; `c`, `u` (after its question), `s` produce
  `Effect::Git`; a second press while a job runs says `git is busy`; `Esc` produces `CancelGit`; the
  `GitWorker` with a `FakeGit` answers `GitProgress` (at most ten a second) and `GitDone`; **no
  `Effect::Git` for `Tick`, `Reloaded`, a view change, an item open, a sync result or a paste**;
  snapshots `item__repository_*` at 160×45 and 120×40 with colour, `NO_COLOR` and `ui.ascii`; 80×24
  and 40×12 only that every row and key is reachable.
* **The browser suite** (WP-180; `noted-server/tests/browser.mjs`, `#[ignore]`, Chromium): the
  `repo.*` cells: add through the pop-over, the card, Copy puts each of the two commands on the
  clipboard and the toast says so, edit drops the pin (the text on the card), delete, a stale
  save keeps the typed text, and no network request leaves the origin; at 1280 and 1920 px, light
  and dark.
* **What changes in the present tests (M12).** A search of `crates/*/tests` and `crates/*/src` at `bcb8cb4`
  for `schema = 3`, `max_schema`, `supports schemas`, `NeedsSchema`, `Inconsistent`, `(2, 2)` and
  `SCHEMA`; WP-171 repeats it before it reports and names any further hit. Each is changed by WP-171,
  in the wave in which it first fails, with the invariant that holds after it:
  * `noted-core/tests/schema.rs:105-108` and `item_format.rs:130-142`: they wrote `schema = 3` and
    expected `supports schemas 1 and 2`. 3 is valid now: they write 4 and expect `supports schemas 1
    to 3`. Invariant: a schema above the maximum is refused whole, with a plain sentence, and nothing
    is read or written.
  * `noted-sync/tests/transport.rs:238` and `noted-sync/tests/schema.rs:188`: a server that answers
    `schema: 3` is no longer unsupported; they answer 4 (and the fake server of `schema.rs` states a
    `max_schema` of its own, so the case it shows is named). Invariant: a server whose store is above what
    the client supports is refused before any transfer.
  * `noted-sync/src/engine.rs:1435` `info_accepts_only_supported_actual_store_schemas`: `[1, 2]`
    accepted and `[0, 3]` refused with `supported: 2` become `[1, 2, 3]` and `[0, 4]` with `3`.
  * `noted-sync/tests/sync.rs:766` and `noted-server/tests/sync_api.rs:76,161`: `(info.schema,
    info.max_schema)` of `(2, 2)` and `(1, 2)` become `(2, 3)` and `(1, 3)`. Invariant: `Info` states the
    store's schema and the highest this build supports.
  * Every test that destructures `NeedsSchema { path }` or `Inconsistent { path, server }` gains the
    new fields, written out as the values that hold (`needs: 2` and, for `NeedsSchema`, `states: 1`; WP-171)
    (`noted-core/src/ops.rs:1687`, `noted-core/tests/schema.rs:255,624`, `noted-sync/tests/sync.rs:988,1743`,
    `files.rs:455,525`, `schema.rs:231`, `engine/checkpoint.rs:830,834,922,926,1082,1115`): the refused path is
    still the one asserted; the message of a level-2 doc is the same bytes, so `v12_commands.rs:315`,
    `noted-server/tests/files.rs:215` and `sync_api.rs:191` do not change.
  * Unchanged, on purpose: the fixtures and every test that writes `schema = 2` (2 is valid); the
    v1.1 compatibility cases (`NOTED_V11`); `noted-core/src/ops.rs:1644`, which compares with the constant (its assertion is now the literal 2);
    every snapshot outside `item__*` resource panels; the three blocks of `item_format.rs`
    and the two of `config.rs`.

---------------------------------------------------------------------------------------------------

## 12. Open questions for the owner

Each has a default so that work is not blocked. Changing one later costs most where noted.

| # | Question | Default used | Cost of changing later |
|---|---|---|---|
| Q1 | Are stages checklist steps of a todo, or kanban columns an item moves through? | checklist steps (D6, D7). **Answered 2026-12-15:** still checklist steps; the board's columns are the todo states (D24), and stage columns are a later package (WP-90). **Changed (v1.2):** still checklist steps, now with dependencies (D29); the board's columns are labels (D28), not states, and WP-90 is withdrawn. Closed | high: model, both UIs |
| Q2 | Must the phone work offline, or is online use of the server's dashboard enough? | online only; offline is WP-73 | medium: adds a service worker and a browser-side store |
| Q3 | One shared store per server, or separate stores per user? | one store, several sign-ins (D17) | medium: routing and auth |
| Q4 | Flat `items/<id>.md`, or directories that mirror the tree? | flat (D3), plus an export command | high: store, sync, links |
| Q5 | Is losing comments inside front matter on rewrite acceptable? | yes (D4) | low |
| Q6 | Should the TUI edit bodies itself, or is `$EDITOR` enough? | `$EDITOR`. **Answered 2026-12-15:** the TUI edits bodies itself and keeps `$EDITOR` (D25). **Changed (v1.2):** with its own editor and vim keys (D34), which also edits stage texts, resource notes and stage descriptions. Closed | low: add a text-area widget |
| Q7 | Should the Ticket Tracker's `AGENTS.md` style guide be copied into this public repository? | not copied (it is in a private repository); `AGENTS.md` here was written for this project | none: replace the "Code style" section |
| Q8 | Is a Julia package wanted at all? | optional, last (WP-72) | none |
| Q9 | Should finished todos stay on the board? | yes: a todo stays in the column its labels give it, finished or not; only cancelled todos are left out and counted. **Answered 2026-12-16:** every todo stays on the board. A column shows its open todos on top and below a rule "Closed (N)", folded when the board is shown and working without JavaScript, its closed todos (done or cancelled, each with its badge), ordered by `updated`, newest first, then by id. Moving a closed card changes its column only; a reopened card returns to the open half at its rank when its derived state is open; closing and reopening write nothing about place; anchors and Up and Down are open cards only; `BOARD_COLUMN_CARDS` applies to each half; the TUI folds the closed half behind `z` (D28, D31, §5.4, §6, §9, §10.2, §10.3). Closed | low: a filter on the board query |
| Q10 | Is it acceptable that a store stops opening in v1.1 once a v1.2 feature is used in it, and that the upgrade rule is a rule for people, not a fence: every v1.1 process on a store (the server and every TUI included) is stopped before a v1.2 feature is first used in it? | yes: the first label definition, board column, stage dependency or note of several lines raises the store to schema 2, and v1.1 binaries then stop with a plain message at open; the server is updated first, then every device (§4.7). A v1.1 process left running can start a waiting stage or change labels without an event (diagnostics that doctor lists) and can overwrite schema 2 files with valid v1.1 bytes, which loses the new content (§4.7). **Answered 2026-12-16:** the rule stays, with no fence, as a procedure: the README's "Upgrading from v1.1" (update and restart the server; update every device and close any v1.1 TUI; sync each device once; then use the new features, starting with `noted board init`) and the note that v1.1 refuses `[ui] vim` in its configuration files. `noted doctor` names the store's schema in its first line, and a CLI command that raises the store says so once on standard error, found by comparing the schema before and after; no op changes, and the dashboard and the TUI say nothing extra (§4.7, §6). Closed | medium: a third schema with a down-conversion; a fence needs a change to v1.1, which cannot be made |
| Q11 | Are the 16 languages of §5.7 enough? | yes: both editors, the preview and the saved pages colour those 16 and leave other fences plain. **Answered 2026-12-16:** the list must hold C and C++, CUDA, Python, Rust, Julia, JSON, YAML, TOML, Java, JavaScript, TypeScript and Lua, so Java (`@codemirror/lang-java` in the browser) and Lua (the `lua` legacy mode) are added: 18 languages. CUDA has no grammar in two-face or CodeMirror: `cuda`, `cu` and `cuh` are aliases of `cpp`, and CUDA is coloured as C++. The bundle's size, packages and hashes are what WP-101c measures, not the spike's numbers (D35, §3, §5.7, §10.3). Closed | low: a row in the list of §5.7 and a rebuild of the bundle, which grows |
| Q12 | Is one step of undo enough for the board? | yes: the message after a move has Undo; there is no history of moves, and label changes elsewhere have no undo. **Answered 2026-12-16:** yes, one step, as specified (§10.2, §10.3, §9). Closed | low: a move history in the browser |
| Q13 | Does the browser editor work in Safari (on macOS and on an iPhone) and in Firefox? **The owner checks this before the release** (D35, §10.3). | assumed yes; agents check Chromium only (§11 "Browser"); **the owner checks Safari and Firefox** before the release | medium: the light-DOM mount of D35 with a nonce per response, a weaker CSP |
| Q14 | Should a todo with related todos but no effective stage needs show the tracker? | yes: an effective need **or** a direct todo link shows it, even with zero stages (D38). With neither, show the ordinary stages section alone. | low: visibility in the two views and their tests; no stored change |
| Q15 | What did item 7.1 of the owner's feedback mean? The text stops after "not aligned with the" (`docs/work/ui-feedback-1.md`). | all four readings, none of which excludes another: the text and the preview are not aligned **with each other** (top, height, padding, font; §10.3 "The editor page"); **their scroll** (the preview follows the text in proportion); **the page grid** (the panes use the frame's gutters and end at its edges); and **the item page** (the details column has the order and the width of the item page's side column). WP-137 builds them. | low: one reading is a small part of WP-137; a different one may add a day |
| Q16 | Does the owner want the preview pane of the Items page (1280 px and up, needs a script; D40, §10.2)? | yes; it is the last item of WP-138 and is cut if it slips. It is never the way to an action (every action is on the item page) | low: the route `GET /items/{id}/peek`, one script function and one region; nothing else uses them |
| Q17 | May M10 drop a no-script fallback to save time (the column drag, the graph's gestures, the picker's search)? | no: every action stays a form post, and a gesture is a script on top of it (D39, D42). Nothing is dropped unless the owner says so; it would save about 6 hours in all | low to medium: a gesture without its form is a regression to restore |
| Q18 | May a column's label be renamed from the Board, on every item that carries it? | yes: from the column's menu, after the count "N items carry it" and with the `config` hash; the Labels page keeps its rename (`ops::rename_label`) | low: remove the menu item and `action=rename` |
| Q19 | Does the top bar get a search field that goes to Items? | yes: a plain `GET /items` form with one field `q` (D40); "Search" is no navigation entry | low: one form in the frame |
| Q20 | Where does the TUI's wide layout start? | at 120 columns and 28 rows (`WIDE_COLS`, `WIDE_ROWS`), the Board's Selected panel at 34 rows, the extra class at 180 columns (D39, §9); below, the layouts of v1.2 | low: three constants and the snapshots at the edges |
| Q21 | Do `/tree`, `/tree/{id}`, `/todos`, `/search` and the keys `1`, `2` and `/` keep redirecting to Items for good? | yes: the redirects cost nothing, and a v1.1 or v1.2 bookmark keeps working (D40, §10.2); the login's default destination is still `/tree` | low: remove four routes and their tests |
| Q22 | Is 64 MiB the right limit for an attached file? | 64 MiB (`limits::MAX_BLOB_BYTES`, the bound that sync already enforces; D44, D45, §8). A larger file makes no sense to push: 64 MiB inside `BLOB_UPLOAD_TIMEOUT` (300 s) needs about 1.8 Mbit/s | low to lower it; medium to raise it (the constant, the route's body limit, sync's bound and the upload time all move together) |
| Q23 | What does deleting a file resource do with its bytes, and is a clean-up command wanted later? | (1) nothing: the reference goes, the blob and its description stay, and the confirmation says "The file stays in the store" (D44, §4.7, §8). No clean-up package in M10. (2) *Yes or no: a clean-up command (`noted doctor --prune-blobs` or the like) as a later package?* default no; about 4 agent hours for a local one that lists first and deletes only on `--yes` (it cannot know what another device still needs, so it removes only what no item on this device refers to; the server's copy stays), and more for one that reaches the server, which needs a blob-delete route and so a decision about the protocol | of the default, in plain words: **every attached file stays on every device and on the server for good, also after the resource is removed.** Deleting files under `blobs/` by hand frees nothing for long (an eager sync fetches them again) and can stop sync (a push of an item whose file is missing here and on the server stops, every round, until it is fixed). Getting the space back needs the clean-up command of (2), which does not exist. Of adding that command later: low, it changes no stored format (its estimate is in (2)) |
| Q24 | Which file types does the browser show instead of downloading? | PDF, PNG, JPEG, GIF, WebP, plain text and HTML, always in the sandbox of §8; SVG, Office files, archives and every other type download. WP-147 looks at whether Chromium draws a PDF under the sandbox and says so | low: a table in `pages/blobs.rs` |
| Q25 | May the TUI start the system's viewer on a copy of a file (`O`, §9)? | yes, for a short list of types only (PDF, the common images, plain text, Markdown, CSV and JSON, Office and Open Document files, zip and gzip): `open` or `xdg-open`, no shell, on a copy in a private temporary directory that goes when the TUI exits, named by the file's name and the extension that belongs to the **type**. **Why a list:** the opener picks the program by the extension, and the stored name can come from another device, a token holder or the server; a name such as `.terminal`, `.command`, `.webloc` or `.jar` (macOS), or `.desktop` (Linux), would make the system run something, and a copy that `noted` writes has no quarantine mark, so the system would not ask the way it asks for a browser download. Office and Open Document files can carry macros: by default their program asks before it runs one, but the protected view that a download gets is not given to a copy that `noted` writes, so the owner may take that family off the list (`s` only). For every other type `O` is not offered and `s` saves a copy that the person opens himself. `o` shows text in the TUI itself | low: remove the key or a family; the risk is in widening the list |
| Q26 | Does changing a link's address drop its archived copy? | yes: the copy is of the old page; its blob stays and the page offers to archive again (§5.4) | low: one rule in `edit_resource` |
| Q27 | May `axum`'s `multipart` feature (the library `multer`, MIT, `multer 3`) be a dependency? | yes, the one new library of the feature (D45): without it a plain upload needs a hand-written parser of untrusted bytes, or a script (Q17), or base64 in a form (a third larger and held whole, so 64 MiB is out of reach under `MAX_FORM_BYTES`). WP-147 first checks that it builds with Rust 1.88 and reads its licence, after the orchestrator has run `cargo fetch` (the agents work offline, and neither `multer` nor `spin` is in `Cargo.lock` or the local cache today); Rust crate notices are not in `THIRD_PARTY_NOTICES` today | medium: the alternatives above |
| Q28 | May a file be replaced in place, keeping its id, title and note? | no: attach the new file and remove the old one (two steps, §5.4) | low: one more op that is `attach_file` with an existing id |
| Q29 | Are the six gaps outside resources of the parity table (`ui-rework-1.md` §10: the TUI cannot set a due date, describe, rename or delete a label that is no column, create a workflow or edit its name and description) closed in M10? | no: they are listed and sized (about 7 agent hours: 1 + 3 + 3) for a later round with the owner; D43 treats them as open defects, not as exceptions | low: each is a prompt and an `OpRequest` of an op that already exists |
| Q30 | What is a repository resource (M11, D48; **M12**: D48 again)? | **Answered 2026-12-25 (owner, verbatim in `docs/work/ui-feedback-2.md`): "It's a git-cloneably URI (either HTTP(s), SSH, or GH CLI identifier + possibly a branch -- e.g. `#main`). Please clone it, and keep the reference in case folks want to refer to a different version, etc. So I care about vendoring + easily finding related repos (and resources)."** So a repository is an address that `git clone` takes, an optional branch or tag and a **pin** (the commit that was cloned); the three spellings are `http(s)`, SSH (`ssh://` and scp-like) and `OWNER/REPO` (GitHub over HTTPS, Q43), each with an optional `#BRANCH`. `noted` clones it **on request, on the device, with the `git` on `PATH`** (`noted repo clone`, the TUI's `c`); the clone is the device's own and never travels through `noted sync`; sync, `noted serve`, opening a store and drawing a page never run `git` and never contact the address (D52, D53, R1 to R6). The M11 reading (a reference only, Q30's default) is **not built and is replaced**. Answers on how, 2026-12-25: laptop only; no automatic `git pull` from `sync`; `noted` never moves the pin on its own (`noted repo update` does); whichever `git` is on `PATH`, no library | high if `noted serve` should run `git` too (credentials on the server's machine, a second threat model) or the clone should sync (a store of tens of megabytes per repository, a conflict model for a working tree): not planned |
| Q31 | May a schema 3 hold repositories? | **Answered 2026-12-25 (owner, verbatim in `docs/work/ui-feedback-2.md`): "New schema is fine if there is a way to migrate an old one. I have started using noted, so migration is a prerequisite for using a new schema. Yet this is early days, so I don't want to be bogged down with schema hacking (that will carry forward technical debt)."** So **yes: schema 3** (D50, §4.7 "Schema 3 and repositories"): a store is raised **in place, by the one mechanism of schema 2**, in the same batch as the first repository written to it, and loses nothing; opening, syncing and `doctor` never raise it by themselves; there is no downgrade and no layer that keeps an older build syncing with a raised store: an older build refuses it whole, with a plain sentence, on open and in sync (§4.7 table). The rule for people, as Q10's is, is the README's "Upgrading to schema 3" (WP-179): every `noted serve` and every device that syncs with it runs an M12 build, and every older process on the store is stopped, before the first repository is added; try `noted repo add` on a copy first. The M11 plan (the same keys as schema 2 content, with an order of upgrade that nothing fences) is **rejected**: it made an item unreadable (the first class) for an older build, and sync stopped at it in both directions | medium: a rise of `SCHEMA` and the levels of the classifier are done once (WP-171); going back to schema 2 content would mean a second format and the M11 stuck-round rule |
| Q32 | May a todo's stages be saved by one new op (`ops::replace_stages`, D47)? | yes; the alternative, one `edit_stages` call per step, leaves the first k of n steps written when the k+1th is stale or refused, makes n sync changes and n live refreshes, and a second copy of what the op knows | medium: the page would post steps, or the op would become a loop in the page (WP-153, WP-156) |
| Q33 | An address with a user name, a password or a token (D49) | refused with a plain sentence for `http`, `https` and `git`, a user name alone is allowed for `ssh` and scp-like addresses; a token typed into the path is not detected and the forms say so beside the field; the alternative is to strip it silently, which stores another address than the one typed **Holds in M12** (§4.2 rule 2; the two answers of Q30 and Q31 do not change it: the address of a repository is the one value that a clone uses, so nothing secret goes into it, and `noted-git` refuses a stored one that fails the check) | low: a rule of `check_address` and its test |
| Q34 | The words | "Stages" for a todo's own list and "workflow" for the ready-made lists of the Workflows tab (the owner suggested thinking of the current workflows as "canned workflows" and was unsure about the name, `ui-feedback-2.md:14-16`; "ready-made" is chosen for no reason but taste, and "canned" is a change of strings if the owner prefers it); no tab, flag, route or file is renamed, and the Workflows page's lead sentence says "ready-made" | low: strings only; a rename of the tab, the flags and the routes is a package of its own |
| Q35 | Where is the stage page reached from? | the item page's Stages section ("Edit stages"), the editor page's details column and the new-item page's "Create and edit stages" | low: links and a second submit button |
| Q36 | Does the tree browser stay a panel in the side column, with "Wider view" as a page (D46)? | yes, in the flow; no floating wide panel, because it would break the merged pop-over rule; the editor and new-item pages have no "Wider view" while a draft may be unsaved. **Changed 2026-12-24 (the orchestrator's decision, after the owner's "mangled for long titles/deep nesting"; the owner may still overrule it):** from 1280 px the item page's Move panel lies over the main column, `min(30rem, 40vw)` wide, anchored to the side column's right edge (§10.2 "Parent tree"); under 1280 px, and where the browser lacks CSS anchor positioning, it stays in the column, in the flow | medium: a wider panel is a second layout of the pop-over component and of the 900 px rules |
| Q37 | Save a todo's stages as a ready-made workflow? | not in M11; the pieces exist (`ops::save_workflow`, the page's list) and it is a small package when wanted | low: one button, one op call |
| Q38 | What does "Open" do for a repository? | **Replaced by Q48 (M12).** There is no web address and no Open: the address is shown as text and a copy button gives the clone command | low: see Q48 |
| Q39 | A position choice (first, last, before, after) when moving in the browser | no: the "↑" and "↓" buttons stay and a move places the item last, as `POST /items/{id}/move` does | low: a field of a route that already takes `neighbour` |
| Q40 | The graph as a second focus in the TUI's Stages panel (WP-160) | yes; it can be dropped, with the graph rule of v1.3 kept, without any other package changing; decided at preview 1, and WP-160 is built after it (PLAN M11 "Order") | low |
| Q41 | A local clone path, "clone from the TUI", the last commit of a repository and a clipboard in the TUI | **Replaced (M12).** The owner asked for a clone, so `noted repo clone` and the TUI's `c` exist (D52); the path of a clone is the device's own, found by `noted repo path` and `Snapshot.clone_dirs` and **never stored** (R2); the pin is the commit that `noted` cloned and the stored "last commit" (D48); a terminal clipboard is OSC 52 through `Effect::Copy`, which exists (`p` and `y`, §9 "Resources (M12)"), and a terminal that ignores it loses only the copy | none: built in M12 |
| Q42 | May a todo start with no ready-made workflow (D47)? | yes: "Create and edit stages", `noted add --own-stages` and the TUI's chooser make a todo with no `workflow` key and one stage "Done", so that its stage page never says "Started from workflow 'Simple'"; a todo made from a ready-made workflow keeps the slug as its origin. The alternative (every todo starts from the store's default workflow and says so) is today's behaviour. It is built in waves 2 and 3, so it is asked before WP-153 starts | low: one field `NewItem::own_stages`, one branch of `create_item`, one CLI flag, one option in the browser's select and one entry in each of the TUI's two choosers; a store's old todos are untouched and v1.1 reads the file (`workflow` is an `Option` in v1.1 too) |
| Q43 | `OWNER/REPO` (the GH CLI's form, D48): clone from GitHub over HTTPS always, or run `gh repo clone` when `gh` is on `PATH`? (**M12**; asked at preview 1; the owner named the form and did not say which) | **HTTPS always**: `https://github.com/OWNER/REPO.git`, `gh` is never run (`docs/work/repositories.md` §6.2). One protocol on every device, nothing to find on `PATH`, one `origin` | `gh` path: about 3 hours in WP-175 and a second set of tests that cannot run without the network; the protocol becomes a setting of each device, so two devices can have different `origin`s for one reference |
| Q44 | Where does a clone live? (M12) | **`STORE/.noted/repos/ITEMID-RID/`** (D51): beside the store, in the hidden directory `noted` already owns, found by `noted repo path`; never synced (`.noted/` is device-local) | A user-data directory (`~/.local/share/noted/repos/STORE-ID/…`): safe from a store that a file-sync tool (iCloud, Dropbox) copies, harder to find, and it needs no change of the store's watcher (Q51); about 2 hours in WP-175 and WP-176. The default costs 1 hour of WP-174a for the watcher and a store folder that a sync tool copies |
| Q45 | Full history by default? (M12) | **Full clone**; `--depth N` on the CLI for one device (`noted repo clone`) | Shallow or blobless by default: a pin older than the tip cannot be restored on a shallow clone; a blobless clone makes `switch` need the network (it breaks R1's line between local and network calls) |
| Q46 | When `git` wants a password inside the TUI: copy the command (`y`), or suspend the TUI and give `git` the terminal? (M12) | **Copy**: the child runs in batch mode and never touches the TUI's terminal (§9 "Resources (M12)") | Suspending: about 3 hours in WP-177b (as `Effect::Edit` does for `$EDITOR`); a clone then is a sequence the TUI cannot show progress for |
| Q47 | Does removing a repository resource remove its clone? (M12) | **No**, as for files (Q23): the reference goes and the clone stays; the confirmations say so, and `doctor` lists a clone that no resource names | Yes: a synced delete from another device would remove work on this one; refused by R1, R2 and R4 unless the owner insists |
| Q48 | An Open button for the repository's web page? (M12; replaces Q38) | **None**: the address is shown as text and Copy gives the command | `git_web` again, or a page derived for `OWNER/REPO` and `https://github.com/…`: about 3 hours in WP-172b and WP-178, and one more key to merge |
| Q49 | Do the user's own `filter.*` programs run on a remote repository's content during `clone` and `update`? (M12, from the review of WP-170) | **Yes**, as in their own `git clone`: `noted` does not read `.gitattributes`, and `GIT_LFS_SKIP_SMUDGE=1` keeps git-lfs from downloading | No: read the fresh clone's `.gitattributes` and pass `-c filter.NAME.{smudge,clean,process}=` per name (a two-step clone, a parser in `noted-git`; not designed, about 5 hours in WP-174b and WP-175), or `GIT_CONFIG_GLOBAL=/dev/null` (1 hour, and the user's proxy, credential helper, `insteadOf` and git-lfs configuration are lost: a clone behind a proxy or of a private repository then fails) |
| Q50 | Is an `http://` address refused, as `git://` is? (M12, from the review of WP-170) | **No**: accepted with one line of notice at every front end that writes one (D49); an intranet mirror or a lab server is `http://` | Yes, refused with `use https://` (one table row, one sentence, three front ends' tests: about half an hour in WP-172a); an intranet mirror without TLS cannot be added, and no pin can come from a man in the middle over plain HTTP |
| Q51 | May WP-174a change `noted-core/src/store/watch.rs`, closed since M9, so that the store's watcher does not watch `.noted/`? (M12, from the review of WP-170) | **Yes**: the root without recursion and `items/`, `workflows/`, `blobs/` with it, nothing under `.noted/` (§5.3 store, D51); no Linux cost for a clone | No: the file stays closed, a clone costs one inotify watch per directory on Linux (read in notify 8.2.2's source, not measured), a full `fs.inotify.max_user_watches` turns the live refresh into scans every 200 ms, and Q44's default should become the user-data directory (about 2 hours in WP-175 and WP-176) |
