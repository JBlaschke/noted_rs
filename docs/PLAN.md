# noted — execution plan

This plan splits the work described in [`DESIGN.md`](DESIGN.md) into work packages (WPs) that
different models can carry out, several of them in parallel. Each WP names the thinking effort
it needs, what must exist before it starts, the files it owns and how to tell that it is done.

Section references such as "§7.2" and decision ids such as "D12" point into `DESIGN.md`.

---------------------------------------------------------------------------------------------------

## 1. Effort tiers

| Tier | Use for | Typical WP |
|---|---|---|
| **H** (high effort) | Work where a subtle mistake loses data, opens a security hole or forces rework in other WPs: formats, the store, merge, sync, auth, the archiver's fetch rules, architecture skeletons, reviews. | WP-00, WP-12, WP-40, WP-42 |
| **M** (medium effort) | Features with a clear contract and some judgment: views, pages, ops, CLI commands, CSS. | WP-13, WP-21, WP-32 |
| **L** (low effort) | Mechanical work that the contract specifies fully: small parsers, plumbing, fixtures, documentation. | WP-14, WP-15, WP-62 |

A WP may be given to a higher tier than listed, never to a lower one. Every **H** WP that touches
stored data or authentication is reviewed by a second high-effort run before it is merged (see
WP-60 for the review format).

## 2. Rules for every work package

1. **Read first**: `AGENTS.md`, `DESIGN.md` §2 and §3, and the sections the WP lists.
2. **Stay inside "Owns".** A WP changes only its own files, plus `Cargo.toml` entries it needs.
   If another crate's interface is missing something, stop and report; do not edit it.
3. **The contract is `DESIGN.md`.** If the WP cannot be done as specified, or the specification
   is ambiguous, an **H** WP changes `DESIGN.md` in the same change; an **M** or **L** WP
   chooses only where the question is small and local to its own files (and reports the
   choice), and otherwise stops and reports the question.
4. **Use `noted_core::ops` for every mutation** from a front end (D20), and the constants in
   `noted_core::limits` for every bound (D22).
5. **Tests come with the code.** `cargo test --workspace` must pass without network or terminal.
6. **Done means** all of these pass:
   `cargo fmt --all --check`,
   `cargo clippy --workspace --all-targets -- -D warnings`,
   `cargo test --workspace`,
   and the WP's own "Accept" list.
7. **No new dependency** without a line in the dependency table of `DESIGN.md` §3.
8. **Report** at the end: what was built, what was verified and how, and anything left open.

The same rules, written for the agent that carries out a WP, are in [`../AGENTS.md`](../AGENTS.md).
Which model gets which tier, the dispatch prompt, the order of the waves and the state of every
WP are in [`work/BOARD.md`](work/BOARD.md).

---------------------------------------------------------------------------------------------------

## 3. Order and parallelism

`A → B` means B starts after A; `|` separates WPs that can run in parallel.

```
M0  WP-00
M1  WP-10 → WP-11 → WP-12 → WP-13 → WP-16 → WP-17
    WP-10 → WP-14 | WP-15              (beside WP-11 … WP-13; both needed by WP-16)
M2  WP-16 → WP-20 → WP-21 | WP-22 | WP-23 | WP-24
M3  WP-16 → WP-30 → WP-32 | WP-33 | WP-34 | WP-35
    WP-13 → WP-31 → WP-32
M4  WP-11 + WP-15 → WP-40
    WP-30 → WP-41
    WP-40 + WP-41 → WP-42 → WP-43 | WP-44 | WP-45
    WP-43 → WP-46
M5  WP-30 → WP-50
    WP-12 → WP-51
    WP-50 + WP-51 + WP-23 + WP-32 → WP-52
M6  M4 → WP-60 → WP-61
    M4 → WP-62 | WP-63
M7  optional: WP-70 … WP-74, WP-90, WP-92
M8  WP-61 → WP-80 → WP-81 | WP-82 | WP-83 → WP-84
    WP-61 → WP-85 → WP-86 | WP-87
    WP-84 + WP-86 + WP-87 → WP-88 → WP-89
    WP-61 → WP-91   (the fix for the first hosted CI run; independent of the rework)
```

* M2 (TUI) and M3 (web) are independent of each other and can run at the same time.
* M8 reworks both front ends after the v1 release. Its dashboard line (WP-80 … WP-84) and its
  TUI line (WP-85 … WP-87) are independent of each other.
* WP-40 (merge) needs only WP-11 and WP-15 and can start as soon as the item format exists.
* The first usable tool is the end of M1 (CLI on a local store). The first tool that meets the
  three steps of requirement R5 is the end of M4.

| Milestone | Demonstration |
|---|---|
| M0 | `cargo build --workspace` and CI are green; `noted --help` lists the commands of §6. |
| M1 | `noted init`, `add`, `tree`, `todo tick`, `edit`, `doctor` work on a store; the files match §4. |
| M2 | `noted tui` browses the fixture store, shows progress bars, ticks stages. |
| M3 | `noted serve` shows the same store in a phone-sized browser window; stages can be ticked; a second tab updates by itself. |
| M4 | `noted clone` from a server, edits on two offline clones, `noted sync` on both: all three stores are byte-identical and a deliberate conflict is parked. |
| M5 | `noted archive` stores a web page; it opens from the TUI and the dashboard without network. |
| M6 | The review findings are fixed; a release binary runs behind a reverse proxy from the README alone. |
| M8 | `noted serve` opens on a board of cards in four columns; a tap on a card's button moves it; an item page shows its parent, child items and linked items as such, in the look of the Ticket Tracker. `noted tui` looks and feels like the Codex, Claude Code and OpenCode terminal interfaces (little chrome, a dim hint row, composer prompts, a command palette), and `e` edits a body without leaving it. |

---------------------------------------------------------------------------------------------------

## 4. Work packages

### M0 — foundations

**WP-00 — Workspace skeleton and contract freeze** · Tier **H** · After: nothing
* Owns: `Cargo.toml`, `Cargo.lock`, `rustfmt.toml`, `.gitignore`, `.github/workflows/ci.yml`,
  every `crates/*/Cargo.toml`, every `lib.rs`/`main.rs`, stub modules for all files in §3,
  `tests/fixtures/`.
* Do:
  * Create the workspace of §3 with `[workspace.dependencies]` pinned to the table in §3. Each
    crate already lists every dependency its later WPs will use, so that `Cargo.lock` does not
    change again. `[profile.dev]` uses `debug = "line-tables-only"` to keep `target/` small.
  * Declare every public type and function of §5 with the real signatures and `todo!()` bodies,
    so that later WPs compile against each other from the first day. Add `limits.rs` (D22).
  * Write the clap definition of §6 in `crates/noted/src/cli.rs`; every command prints "not
    implemented" and exits 1.
  * Write the two fixture stores of §11 by hand, following §4 exactly.
  * CI as in §11. (`AGENTS.md` already exists; it is the orchestrator's.)
  * Update `DESIGN.md` §5 wherever a signature had to change, and remove the "Status" note that
    says signatures may still move.
* Accept: `cargo build --workspace`, clippy and fmt are clean; `cargo doc` has no warnings;
  `noted --help` and every subcommand's `--help` work; a test parses nothing yet but lists the
  fixture files and checks each path with a regular expression from §4.1.

### M1 — core and command line

**WP-10 — Ids, position keys, hashes, paths** · Tier **M** · After: WP-00
* Owns: `noted-core/src/{id,position,hash,path}.rs`
* Do: §5.1. `PosKey::between` with the three guarantees stated there. `DocPath::parse` accepts
  exactly the shapes of §4.1.
* Accept: property test: 1000 random insertions (front, back, between neighbours) keep keys
  strictly ordered and no key ends in `0`; 200 insertions at the same place give a key shorter
  than 64 characters; `DocPath::parse` rejects `..`, backslashes, absolute paths, upper-case hex,
  wrong lengths and `.noted/…` (table test with at least 30 cases).

**WP-11 — Item format** · Tier **H** · After: WP-10
* Owns: `noted-core/src/{item,frontmatter,todo}.rs`
* Do: §4.2, §4.3, §5.2. Canonical writer with the key order of the §4.2 example; unknown keys
  kept in `extra`; body kept byte for byte, including a missing final newline; CRLF and BOM
  accepted; TOML date-times accepted where a time string is expected. `validate` reports every
  rule of the §4.2 table as a `Problem` with the key name. `normalize` derives `todo.state`.
* Accept: every fixture item parses; `parse(to_bytes(x)) == x` (property test over generated
  items, including unusual titles, empty bodies and bodies that contain `+++` lines);
  `to_bytes(parse(f))` of the canonical fixture files is byte-identical to `f`; `parse` never
  panics on arbitrary bytes; the damaged fixture yields the expected problems; unit tests for
  each row of §4.3.

**WP-12 — Store** · Tier **H** · After: WP-11
* Owns: `noted-core/src/store/`, `noted-core/src/limits.rs`
* Do: §4.1, §4.6 (journal), §5.3 including all rules below the signatures. File watcher with the
  200 ms debounce; `subscribe` delivers changes from this process and, by tailing the journal,
  from others. Blobs: `put_blob` is idempotent and atomic.
* Accept: tests for each `Expect` variant; a write with unchanged bytes journals nothing; eight
  threads and two child processes writing different and identical docs leave a journal with
  strictly increasing, gap-free `seq`; a simulated crash after the rename and before the journal
  append is repaired by `reconcile`; an edit made with `std::fs::write` shows up as a change by
  actor `fs`; `changes_since` returns one entry per path; an invalid item is refused with
  `Invalid`; a doc above the limit with `TooLarge`.

**WP-13 — Index** · Tier **M** · After: WP-12
* Owns: `noted-core/src/index/`
* Do: §5.4 `Index`. Children sorted by (`position`, `id`). Items with a missing parent or in a
  cycle go to `lost` and appear nowhere else. Links are read from the body with
  `pulldown-cmark` (D15). Search: fuzzy on titles with `nucleo-matcher`, then substring on tags
  and body; title hits first.
* Accept: tests on both fixtures (tree shape, `lost`, roll-up numbers computed by hand in the
  test, each `TodoView`, backlinks, broken links); `build` on 10 000 generated items finishes in
  under one second in a release build (an `#[ignore]`d benchmark test that prints the time).

**WP-14 — Workflows and configuration** · Tier **L** · After: WP-10
* Owns: `noted-core/src/{workflow,config}.rs`
* Do: §4.4, §4.5. Unknown keys are errors that name the key and the file. `instantiate` gives
  fresh stage ids. The precedence chain and store discovery of §4.5.
* Accept: the examples of §4.4 and §4.5 parse; a misspelt key is rejected with the key in the
  message; two `instantiate` calls give different ids; discovery tests in a temporary directory
  tree.

**WP-15 — Event log** · Tier **L** · After: WP-10
* Owns: `noted-core/src/events.rs`
* Do: §4.6 event lines: append one, read all (skipping bad lines and unknown types), the types
  listed there.
* Accept: round-trip test per event type; a file with a broken line and an unknown type still
  yields the valid events.

**WP-16 — Operations** · Tier **M** · After: WP-12, WP-13, WP-14, WP-15
* Owns: `noted-core/src/ops.rs`
* Do: every op of §5.4, the resource ops included, D20. Each op sets `updated`, normalizes and
  appends the matching event.
  `create_item` places the item last among its siblings unless told otherwise. `move_item`
  refuses cycles. `edit_stages` never leaves a todo without a stage.
* Accept: a test per op including its stale case (`Expect::Hash` of an older version gives
  `Stale` and changes nothing); moving an item under its own descendant fails; deleting with
  `Subtree` and with `Reparent`; after any sequence of 200 random ops on the fixture,
  `Item::validate` reports nothing for any item (property test).

**WP-17 — Local commands** · Tier **M** · After: WP-16
* Owns: `crates/noted/src/cmd/{init,items,todo,workflow,doctor}.rs`, `crates/noted/src/main.rs`
* Do: the §6 commands that need no network or server: `init`, `add`, `ls`, `tree`, `show`,
  `edit`, `mv`, `rm`, `todo …`, `link` (without `--archive`), `workflow …`, `doctor`. `REF` and
  `STAGE` resolution as specified. `tree` and `todo ls` draw the progress glyphs of §9.
  `--json` output on listing commands. Exit codes and message format of §6.
* Accept: `assert_cmd` tests for each command, for an ambiguous `REF` (exit 1, candidates
  listed) and a usage error (exit 2); `noted doctor` on the damaged fixture lists every problem
  and exits 1; `noted edit` with `EDITOR` set to a script that writes an invalid file reports it
  and leaves the stored item unchanged.

### M2 — terminal UI

**WP-20 — TUI architecture** · Tier **H** · After: WP-16
* Owns: `noted-tui/src/{lib,app,term,keymap,theme,worker}.rs`, `noted-tui/src/widgets/`,
  `crates/noted/src/cmd/tui.rs`
* Do: §5.6 and §9: `State`, `Msg`, `Effect`, the pure `update`, the event loop (keys, resize,
  store changes, worker results), terminal set-up and restoration on exit, panic and Ctrl-C,
  the status line, the one-line prompt and confirm widgets, the progress widget with the
  Unicode and ASCII forms, suspend and resume around `$EDITOR`. Views are stubs that draw their
  name. Provide a test helper that builds a `State` from a fixture and renders to a string.
* Accept: snapshot of the empty frame at 80×24 and 40×12; a `Msg` script switches views and
  quits; a panic inside `view` in a test restores the terminal state flag; the progress widget
  snapshots for 0/5, 3/5, 5/5 and 0/0 in both forms.

**WP-21 — Tree view** · Tier **M** · After: WP-20
* Owns: `noted-tui/src/views/tree.rs`
* Do: §9 Tree: a pure function from (`Index`, expanded set) to rows; rows with indentation,
  kind glyph, title, progress and roll-up; preview pane; expand, collapse, add sibling, add
  child, add todo, rename, move, reorder, delete; "Lost and found" at the end when not empty.
* Accept: snapshots at 100×30 and 50×20 (the preview is hidden below 70 columns); `Msg` scripts
  for each action leave the store in the expected state; selection stays on the same item after
  an outside change reorders the tree.

**WP-22 — Todos view** · Tier **M** · After: WP-20
* Owns: `noted-tui/src/views/todos.rs`
* Do: §9 Todos: the table, the five tabs, the three sort orders, `space` ticks the next open
  stage, a tag filter.
* Accept: a snapshot per tab; ticking the last open stage moves the todo from Open to Done on
  the next frame; long titles are cut with `…` and columns stay aligned with wide characters.

**WP-23 — Item view** · Tier **M** · After: WP-20
* Owns: `noted-tui/src/views/item.rs`
* Do: §9 Item: stages with status selection, stage add, rename and remove, body rendered with
  `tui-markdown`, resources, backlinks, children; `e` edits in `$EDITOR`; `o` opens a link or
  follows a `noted:` link; `y` copies a link (written to the terminal with OSC 52).
* Accept: snapshots of a note and a todo; `Msg` scripts for each stage action; a stale edit
  (the item changed on disk between load and save) shows a message and reloads.

**WP-24 — Search and help** · Tier **L** · After: WP-20
* Owns: `noted-tui/src/views/{search,help}.rs`
* Do: §9 Search and Help. The help text is generated from the keymap, so it cannot drift.
* Accept: snapshot of search results for a query on the fixture; every key in the keymap
  appears in the help snapshot.

### M3 — server and web dashboard

**WP-30 — Server skeleton and security** · Tier **H** · After: WP-16
* Owns: `noted-server/src/{lib,config,app,auth,guard,events,assets}.rs`,
  `noted-server/src/pages/{layout,login}.rs`, `crates/noted/src/cmd/{serve,server_admin}.rs`
* Do: §10.1 in full, D18, D19: configuration, the router with every route of §10.2 wired to a
  handler in the page module that will own it (the WP-00 stubs, which call
  `layout::not_implemented`; make that function draw inside the shared layout), so that later
  page WPs never edit `app.rs`; the store behind
  `spawn_blocking`, sessions, CSRF,
  the Host check, response headers, the sign-in page, `/events` fed by `Store::subscribe`,
  `/static` and `/healthz`, shutdown. `noted server hash-password` and `token create|revoke`.
  Provide extractors (`SignedIn`, `CsrfForm<T>`) that page handlers must use, so a page cannot
  forget a check.
* Accept: router tests: a wrong `Host` gives 403; a POST without or with a wrong CSRF token
  gives 403; a cross-site POST gives 403; a non-loopback bind without users fails to start with
  a message that names the fix; ten bad sign-ins lock the name; a session survives a restart;
  every response has the four headers; `/events` delivers `changed` after a store write from
  another handle; a second signal ends a hanging shutdown.

**WP-31 — Markdown rendering** · Tier **M** · After: WP-13
* Owns: `noted-server/src/render.rs`
* Do: `render_markdown` as described at the end of §10.2.
* Accept: tests: `<script>`, `onclick`, `javascript:` links and `<iframe>` do not survive; a
  `noted:` link to a known item becomes `/items/{id}`, to an unknown one gets class `broken`;
  tables, task lists and footnotes render; an archived resource's link gets the extra link;
  a property test feeds arbitrary text and checks that the output contains no `<script` and no
  attribute that starts with `on`.

**WP-32 — Tree and item pages** · Tier **M** · After: WP-30, WP-31
* Owns: `noted-server/src/pages/{tree,item}.rs`
* Do: the `/tree` and `/items/…` routes of §10.2 except stages and resources: browse, create,
  edit, move, reorder, delete, with the stale-save and validation behaviour stated there.
* Accept: router tests for each route; a stale save returns 409 and the response contains both
  the submitted text and the current text; a title of 201 characters returns 422 with the input
  kept; the pages contain no inline `style` or `script`.

**WP-33 — Todos and workflows pages** · Tier **M** · After: WP-30
* Owns: `noted-server/src/pages/{todos,workflows}.rs`
* Do: `/todos` with its filters, the stage routes, cancel and reopen, the workflow editor
  (rows of stages; blank rows ignored; a workflow in use can still be edited, D8).
* Accept: router tests for each filter and each stage action; editing a workflow leaves an
  existing todo's stages unchanged; the stage endpoint answers a `fetch` request (header
  `Accept: application/json`) with the new progress as JSON and a form post with a redirect.

**WP-34 — Styles and client script** · Tier **M** · After: WP-30
* Owns: `noted-server/assets/{app.css,app.js}`
* Do: §10.3 in full. Agree the class names with WP-32 and WP-33 through `pages/layout.rs`,
  which WP-30 owns and which lists them in a comment.
* Accept: a checklist in the WP report, verified in a real browser at 320, 390, 768 and 1280 px
  width in light and dark mode: no horizontal scroll, tab bar reachable, every control at least
  44 px high, all actions usable with JavaScript disabled, a second tab updates after a change,
  an open edit form is not overwritten. `app.js` passes `node --check`. If a headless browser is
  available, add an `#[ignore]`d test that takes screenshots at these widths.

**WP-35 — Search page, manifest, icon** · Tier **L** · After: WP-30
* Owns: `noted-server/src/pages/search.rs`, `noted-server/assets/{manifest.webmanifest,icon.svg}`
* Do: `/search`, the web manifest and icon of §10.3.
* Accept: router test for a query with and without hits; the manifest is valid JSON with
  `name`, `start_url`, `display` and an icon.

### M4 — sync

**WP-40 — Three-way merge** · Tier **H** · After: WP-11, WP-15
* Owns: `noted-core/src/merge/`
* Do: §7.3 for all four doc kinds, pure and total.
* Accept: the four laws of §11 as property tests; a table of at least 40 named cases covering
  every sentence of §7.3 (for example "stage ticked locally, another stage renamed remotely",
  "same stage set to different statuses", "tag added on both sides", "body edited in different
  paragraphs", "body edited in the same line", "item moved on both sides"); for each conflict
  case the result equals the remote value and `conflicts` names the key.

**WP-41 — Sync API** · Tier **M** · After: WP-30, WP-12
* Owns: `noted-server/src/api.rs`, `noted-core/src/proto.rs`
* Do: §7.1. Bearer-token check; size limits enforced while reading the body; blob uploads are
  hashed while streaming to a temporary file and discarded on mismatch.
* Accept: router tests for every row of the §7.1 table and every listed status code; a request
  without a token gets 401; a path outside §4.1 gets 404 without touching the file system; a
  blob with a wrong hash leaves no file behind.

**WP-42 — Sync engine** · Tier **H** · After: WP-40, WP-41
* Owns: `noted-sync/src/`
* Do: §5.5, §7.2, §7.4: `HttpRemote`, the state file and base copies (written atomically, base
  copy before state), the pull, merge and push loop, parking, `clone_store`, `status`, conflict
  restore and drop, `--dry-run`.
* Accept: against an in-process server on port 0: clone, offline edits on two clones, sync in
  both orders, then all three stores are byte-identical; each row of the §7.2 table has a test;
  a `Remote` double that fails at call number *n*, for every *n* of a scenario, followed by a
  clean sync, reaches the same final state as a run without failure (shows "interruptible");
  a second sync reports zero changes ("idempotent"); a parked conflict can be restored and is
  then pushed; a different `store_id` stops the sync before anything is written.

**WP-43 — Sync commands** · Tier **M** · After: WP-42
* Owns: `crates/noted/src/cmd/sync.rs`
* Do: `clone`, `remote`, `login`, `sync`, `status`, `conflicts` of §6. The token is read from a
  prompt without echo or from stdin, stored with mode 0600, never printed or logged.
* Accept: `assert_cmd` tests against an in-process server; `sync` exits 1 when it parked
  something and prints how to inspect it; `-vv` output does not contain the token.

**WP-44 — Sync in the TUI** · Tier **M** · After: WP-42, WP-20
* Owns: `noted-tui/src/views/sync.rs` (and the sync parts of `worker.rs`, agreed with WP-20)
* Do: §9 Sync view, the status-line states and the auto-sync rules.
* Accept: with a fake worker: snapshots for synced, pending, syncing, offline and conflicts; a
  failed sync leaves editing possible; restore and drop work from the view.

**WP-45 — Sync page** · Tier **L** · After: WP-42, WP-30
* Owns: `noted-server/src/pages/sync.rs`
* Do: the `/sync` routes of §10.2; hidden from the tab bar when the store has no remote.
* Accept: router tests with and without a remote; "sync now" runs on a blocking thread and the
  page shows the report.

**WP-46 — End-to-end scenarios** · Tier **H** · After: WP-43
* Owns: `crates/noted/tests/e2e_*.rs`
* Do: tests that run the real binary and a real server process for the owner's three steps and
  the cases around them: (1) clone the ground truth; (2) stop the server, edit with CLI
  commands, start it again; (3) sync back. Also: two clones with merging edits; two clones with
  a conflicting edit; delete on one and edit on the other; edit a file with a plain `fs::write`
  while the TUI process would be idle; kill `noted sync` mid-way with a signal and rerun.
* Accept: all scenarios pass ten times in a row (`cargo test … -- --test-threads=1` in a loop);
  each ends by comparing all stores byte by byte.

### M5 — resources and archives

**WP-50 — Blob serving** · Tier **L** · After: WP-30
* Owns: `noted-server/src/pages/blobs.rs`
* Do: `GET /blobs/{sha256}` with the serving rules at the end of §8.
* Accept: the route sends the sandbox CSP and `nosniff`, serves HTML inline and an unknown type
  as a download, supports `Range`, and answers 404 for a malformed or unknown hash.

**WP-51 — Archiver** · Tier **H** · After: WP-12
* Owns: `noted-archive/src/`
* Do: §8 steps 1–4, the blob and description doc of step 5, and D16. `ops::set_archive` is
  called by the front ends (WP-52), not here. The HTTP layer is injectable, as in the sync
  engine, so tests use canned responses.
* Accept: tests with canned responses: scripts and handlers removed; stylesheet, image and CSS
  `url()` inlined; an oversized asset skipped with a warning; loopback, private and link-local
  targets refused, also after a redirect and also for an asset; the size and time limits stop a
  never-ending response; a non-HTML response is stored unchanged; the external command is used
  when configured and its failure is reported. One `#[ignore]`d test fetches a real page.

**WP-52 — Archive in the front ends** · Tier **M** · After: WP-50, WP-51, WP-23, WP-32
* Owns: `crates/noted/src/cmd/archive.rs`, the resource parts of `views/item.rs` and
  `pages/item.rs` (agreed with their owners)
* Do: `noted archive`, `noted link --archive`, an archive action in the TUI (runs on the
  worker); on the item page `POST /items/{id}/resources` (add a link) and `POST …/archive`
  (runs on a blocking thread); opening an archived copy from both. Each calls `archive_url`,
  then `ops::set_archive`. Blob sync is already part of WP-42; add an e2e test for it.
* Accept: CLI, TUI and page tests with a canned fetcher; an archive made on one clone opens on
  another clone after both have synced.

### M6 — hardening and release

**WP-60 — Review** · Tier **H** · After: M4 (and again after M5)
* Owns: `docs/review/` (findings only; no code changes)
* Do: independent reviews, each a separate high-effort run: (a) data safety: store, merge, sync;
  (b) security: auth, CSRF, Host check, Markdown sanitizing, archiver, blob serving, token
  handling; (c) conformance: every "must" sentence of `DESIGN.md` against the code and tests;
  (d) UI: both front ends against §9 and §10.3 on real devices or emulation. Each finding has an
  id (`SEC-1`, `SYNC-3`, …), a severity, the evidence and a reproduction.
* Accept: findings files exist; every finding is reproducible from its text.

**WP-61 — Fix wave** · Tier **M**, or **H** for findings marked data-loss or security · After: WP-60
* Owns: whatever the finding names.
* Do: one change per finding with a regression test; where the fix changes the contract, update
  `DESIGN.md` with a "**Changed:**" note that cites the finding id.
* Accept: every finding is closed or explicitly deferred with a reason.

**WP-62 — User documentation** · Tier **L** · After: M4
* Owns: `README.md`
* Do: install, quick start for the three steps of R5, the file formats in brief, the command
  reference generated from `--help`, a server set-up section.
* Accept: a test checks that every command named in the README exists in the clap definition.

**WP-63 — Deployment and releases** · Tier **M** · After: M4
* Owns: `deploy/`, `.github/workflows/release.yml`
* Do: a systemd unit with the hardening options that fit (`ProtectSystem=strict`, a writable
  state directory), reverse-proxy examples that pass `Host` through, a release workflow that
  builds Linux (x86_64, aarch64, musl) and macOS binaries with checksums on a version tag.
* Accept: the binary from the workflow starts on a clean container; the unit starts and stops
  the server cleanly.

### M7 — optional

| WP | Tier | What | After |
|---|---|---|---|
| WP-70 | M | Syntax highlighting of code blocks in the web UI (`syntect` + `two-face`, as in the reference projects) | WP-31 |
| WP-71 | L | `noted export DIR`: a read-only directory tree that mirrors the item tree, and a single-file HTML export | WP-13 |
| WP-72 | M | `julia/Noted.jl`: read a store (TOML and JSON from the standard library and JSON.jl), query todos and events, talk to the sync API; a conformance test compares its summary of the fixture store with `noted tree --json` | WP-17 |
| WP-73 | H | Offline use in the phone browser: a service worker that caches pages and queues stage changes, replayed with hash preconditions | WP-41 |
| WP-74 | M | Editing bodies inside the TUI with `ratatui-textarea`. **Scheduled** as WP-85 and WP-86 of M8 | WP-23 |
| WP-90 | H | Board by workflow: one column per stage of one workflow, and moving a card to any column. Needs stage ids in workflow templates (§4.4) and in `Entry` (the index knows the current stage by name only), and a new operation in `ops` that sets several stages at once (D24) | WP-81 |
| WP-92 | H | `Index::apply` without a full scan: one changed item updates its entry and the roll-ups, links and search data that depend on it, with a test that the result equals `Index::build` after every step of a random series of operations. Found by WP-80: the dashboard's cached index still pays one full build for each write (CONF-7: 1.4 s at 10,000 items on macOS/APFS, 0.14 s on Linux/ext4); a page view without a write pays nothing | WP-80 |

### M8 — front-end rework (v1.1)

The reasons are the findings `UX-1` … `UX-25` of [`review/ui-rework.md`](review/ui-rework.md); the
contract is D23–D26 and the "**Changed (v1.1)**" parts of §3, §9, §10.2, §10.3 and §11. Three
rules hold for every WP of this milestone, besides those of §2:

* **Looks change, behaviour does not.** Routes, form fields, status codes, stored bytes, hashes
  and events stay as they are unless the contract names a change. A test is changed only where
  it asserts markup, class names or a rendered frame that the WP redesigns; its other
  assertions stay, and no test is deleted. The report lists every changed test with the reason.
* **Look at it.** A report says DONE only after its author has looked at the result: the pages
  in a browser at 390 and 1280 px in light and dark (with `noted-server/tests/shots.mjs` of
  WP-80, on a copy of the fixture store), the frames in a real terminal or as rendered
  snapshots. The report names the screenshot or snapshot files.
* **One vocabulary.** A page uses the components and helpers of `pages/layout.rs` and
  `css/base.css`, and a view those of `theme.rs` and `widgets/`; a WP that misses one says so in
  its report and does not make a private copy.

**WP-80 — Dashboard frame, design system and index** · Tier **H** · After: WP-61
* Owns: `noted-server/src/{lib,app,assets}.rs`, `noted-server/src/pages/layout.rs`,
  `noted-server/assets/css/base.css`, `noted-server/assets/app.js`,
  `noted-server/tests/shots.mjs` (new); it creates
  `pages/board.rs` and `assets/css/{board,item,tree,pages}.css` and removes `assets/app.css`.
  In the other page modules and in the server tests: only the lines that the new frame, a
  changed helper, a renamed class or a `data-` attribute forces.
* Do:
  * §10.3 "the frame" and "the look": the stylesheet as the five files, joined by `assets.rs`
    into the one `/static/app.css`. `base.css` has the tokens, the frame, every component and
    the form controls, and D26. Move the v1 rules that the present pages still need into the
    file of the WP that will replace them, so that every page stays usable until then.
  * `layout.rs`: the frame (header, navigation, "More", tab bar); the helpers every page uses
    (item reference, state and stage badges with their words, kind glyph, progress, tags, due
    date with "overdue", card, filter pills); its module comment lists the classes and the
    `data-` attributes.
  * Routes: `/board` and `POST /items/{id}/advance` wired to stubs (`board::board`,
    `todos::advance`) that call `layout::not_implemented`; `/` redirects to `/board`.
  * §10.2 "Index": handlers get from `AppState` an index that holds every change the store had
    accepted when the request arrived, without a full rebuild when nothing or little changed
    (`Index::apply`). Replace no page's own `Index::build`; the page WPs do that.
  * `app.js` on the `data-` attributes of §10.3; add the attributes to the present pages.
  * `tests/shots.mjs`, the tool with which the page WPs look at their pages: given the URL of a
    running `noted serve`, an output directory and arguments of the form
    `name|/path|width|height[|dark][|touch]`, it writes one PNG each. It drives Chrome over the
    DevTools pipe as `browser.mjs` does (Chrome's own `--screenshot` flag hangs on the
    orchestrator's machine).
  * Update §5.6 where a signature changed.
* Accept: the server tests pass under the first M8 rule; `/static/app.css` holds the five
  files in order under one ETag; router tests for the navigation (the current entry on each
  page, no Sync without a remote, the tab bar); fifty rounds of "create an item, follow the
  redirect" each show the new item; two requests without a change between them get the same
  index (`Arc::ptr_eq`), and a write through a second `Store` handle shows on the next request;
  no class of the stylesheets occurs in `app.js`, and `app.js` passes `node --check`; the opt-in
  browser test, with its selectors updated, passes at 320, 390, 768 and 1280 px in light and
  dark: no horizontal scroll, with touch emulation every control at least 44 × 44 px, without
  it at least 24 × 24 px, no stretched checkbox.

**WP-81 — Board, todo list and stage checklist** · Tier **M** · After: WP-80
* Owns: `noted-server/src/pages/{board,todos}.rs`, `noted-server/assets/css/board.css`,
  `noted-server/tests/board.rs` (new), the todo tests of `tests/todos_workflows.rs`
* Do: §10.2 "Board", "`POST /items/{id}/advance`" and "Todos"; the stage line of §10.3 in
  `stage_controls`, whose signature stays because the item page calls it. The board and the
  list are drawn from the index alone: no todo file is read to list it.
* Accept: router tests on the fixture: every todo that is not cancelled is on exactly one
  column, the one the rule of §10.2 gives, and each header count equals its cards; a table
  test of the column rule with one case per line of it; a card shows parent, current stage,
  progress, child count, due date and tags; each filter alone and two together; the `<select>`s
  offer exactly the values in use; "advance" on a todo that is not started moves it to In
  progress and on its last open stage to Done, with one stage event each; a stale advance
  answers 409 and changes nothing; `next` to another site is refused; the Done column stops at
  20 and links to the rest; a four-stage todo is one row on `/todos` and the page holds no
  stage `<select>`; every stage action of v1 still works from the new line, with and without
  `Accept: application/json`; closes UX-1 … UX-4.

**WP-82 — Item page, tree and forms** · Tier **M** · After: WP-80
* Owns: `noted-server/src/pages/{item,tree}.rs`, `noted-server/assets/css/{item,tree}.css`,
  `noted-server/tests/tree_items.rs`
* Do: §10.2 "Item page", "Forms" and "Tree". The stale-save, deleted-item and delete
  confirmation behaviour of v1 (UI-1, UI-2, §5.4) is kept as it is; this WP moves where things
  are drawn. Take the index from `AppState`.
* Accept: router tests: the item page of a todo with a parent, two children and a backlink
  shows each as an item reference with state and progress, and the body precedes them in the
  document; the child form creates a child and returns to the same page; no ULID occurs in the
  text of any page of this WP; "Archive" is absent for an archived link; "Preview" answers 200
  with the rendered body and the unchanged `hash` and writes nothing; the new-item form has a
  workflow `<select>` for a todo and none for a note; the due date is a date input and a
  malformed date still answers 422 with the input kept; the activity lists the events of the
  item, newest first; `/tree` rows carry kind, state, due date and tags; the v1 tests for 409
  and 422 pass; closes UX-5 … UX-12 (UX-4 with WP-81).

**WP-83 — Workflows, search, sync and sign-in pages** · Tier **L** · After: WP-80
* Owns: `noted-server/src/pages/{workflows,search,sync,login}.rs`,
  `noted-server/assets/css/pages.css`, the workflow tests of `tests/todos_workflows.rs`,
  `tests/{search,sync_page}.rs`
* Do: §10.2 "Workflows"; search hits as item references with the matching text; the Sync page
  and the sign-in form as cards. Take the index from `AppState`.
* Accept: router tests: a workflow card shows its stages in order and the number of todos made
  from it; a new workflow is created from a name and gets the slug the page showed; editing a
  workflow still leaves existing todos unchanged (D8); a search hit links to its item and shows
  its state; the v1 tests of these pages pass; closes UX-13.

**WP-84 — Dashboard browser test** · Tier **M** · After: WP-81, WP-82, WP-83
* Owns: `noted-server/tests/{browser.rs,browser.mjs}`
* Do: rewrite the opt-in browser test for the new pages, selecting by role, label and `data-`
  attribute. Remove from the stylesheets the v1 rules that no page uses any more (the one
  exception to "Owns": deletions only, listed in the report).
* Accept: the test passes at 320, 390, 768 and 1280 px in light and dark, with and without
  touch emulation, and with JavaScript off for every action: no horizontal scroll; the sizes of
  D26; the board has four columns side by side from 900 px and stacked `<details>` below; a tap
  on a card's button moves the card without a page load, and a second tab shows it; an open
  edit form is not replaced by a change elsewhere; a stale stage post shows the comparison
  (UI-1). It writes screenshots of the board, an item, the todo list, the tree and the edit form
  at 390 and 1280 px, light and dark, to `target/dashboard-screenshots/`; closes UX-17.

**WP-85 — TUI frame, theme and Markdown** · Tier **H** · After: WP-61
* Owns: `Cargo.toml`, `Cargo.lock`, `crates/noted-tui/Cargo.toml`,
  `noted-tui/src/{lib,app,term,keymap,theme}.rs`, `noted-tui/src/widgets/`,
  `noted-tui/tests/{architecture.rs,common/}`, every file under `noted-tui/tests/snapshots/`;
  it creates `views/editor.rs` (a stub) and `widgets/markdown.rs`. In the other views: only
  the lines that a changed helper or the `e`/`E` keys force.
* Do:
  * §9 "Model", "Frame", "Prompts", "Command palette", "Colour" and "Text": the header, the
    hint row from the keymap, the message row, the spinner on the tick, prompts as a composer,
    the palette on `Ctrl-P`, the colours with `NO_COLOR`, word wrapping, and
    `widgets::markdown` in the place of the two direct `tui_markdown` calls.
  * The vocabulary of §9 "Regions", "Rows" and "Empty views" as helpers in `theme.rs` and
    `widgets/` (a region heading, a selected-row mark, a row from styled parts, a detail
    line, an empty-view hint), which the views use in WP-87. Until then the views keep their
    content inside the new frame, with the selection drawn by the new helper.
  * The editor's place in the architecture, so that WP-86 touches only `views/editor.rs`:
    `ratatui-textarea` in the workspace (§3); `ViewId::Editor`; `e` opens it and `E` keeps the
    v1 external editor, in the keymap and in the three views; the editor gets every key while
    it is open; bracketed paste reaches the editor and an open prompt; the event loop asks the
    editor for unsaved text on Ctrl-C and SIGINT and writes the draft (§9).
  * A test helper that renders a frame with its styles (§11), beside `render_to_string`.
  * Update §5.6 for `ViewId`, `Msg` and `Effect`.
* Accept: text and styled snapshots of the frame at 120×40, 80×24 and 40×12, also with
  `ui.ascii` and with `NO_COLOR`; at 32×7 the archive preview of SEC-5 still reaches its last
  row; the hint row of every view names only keys that the keymap binds in that view, and a
  message does not remove it; no frame holds a cell in reverse video or with a background
  colour; snapshots of each kind of prompt as a composer; the palette lists exactly the
  bindings of the current view, a typed filter narrows it, `Enter` has the effect of the key
  (shown for one action in each of Tree, Todos and Item), and `Ctrl-P` in the editor does not
  open it; the spinner advances with `Msg::Tick` only while a sync is in flight; Markdown
  tests: a `noted:` link shows the target's title, a
  missing target shows `missing`, an autolink appears once, no line is cut inside a word that
  fits a line, a list item's continuation is indented; every v1 `Msg` script passes;
  `Cargo.lock` gains exactly `ratatui-textarea`, and the Rust 1.88 build of the board's
  procedure passes; closes UX-21, UX-24, UX-25.

**WP-86 — Body editor** · Tier **H** · After: WP-85
* Owns: `noted-tui/src/views/editor.rs`, `noted-tui/tests/editor.rs` (new) and its snapshots
* Do: §9 "Editor" in full.
* Accept: `Msg` scripts on a copy of the fixture: typing and `Ctrl-S` leave a file whose body
  is the text and whose front matter is byte for byte the old one but for `updated`, with one
  event; a save without a change writes nothing; a body with CR LF endings and one without a
  final newline keep them; a stage ticked elsewhere while editing: the save succeeds and both
  changes are in the file; a body changed elsewhere: nothing is written, the text is still in
  the editor, and `Ctrl-O` writes a draft whose bytes are the text; `Esc` with unsaved text
  asks and each of the three answers does what it says; a text over the doc bound is refused
  with the text kept; `q`, `1` and `/` are typed, not obeyed; pasted text with line breaks
  arrives whole; unsaved text is in a draft file after SIGINT; snapshots at 100×30 with the
  preview and at 50×20 without; in a real terminal, edit and save a body of 2,000 lines without
  visible lag; closes UX-20.

**WP-87 — Views in the new look** · Tier **M** · After: WP-85
* Owns: `noted-tui/src/views/{tree,todos,item,search,sync,help}.rs`,
  `noted-tui/tests/{tree,todos,item,search_help,sync}.rs` and their snapshots
* Do: §9 "Regions", "Rows" and "Empty views" in every view: the tree rows from styled parts,
  the preview region, the Todos tab line, header row and colours, the Item header and its five
  regions with `Tab`, children and linked items with state and progress, Search with the
  matched characters marked, Help grouped by where a key applies. What each view shows and
  does stays (§9 table).
* Accept: text and styled snapshots of each view at 100×30 and 50×20; no view draws a border
  or a reversed row; an empty store shows the hint of each view; an ASCII frame of each
  view holds no character outside ASCII; the `NO_COLOR` snapshot of each view still tells
  every state apart; an overdue date is styled as one and a date of today is not; every v1
  `Msg` script of these views passes; closes UX-22, UX-23.

**WP-91 — A stopped server releases the store's web sessions** · Tier **M** · After: WP-61
* Reason: the first hosted CI run (`main` at `37caa4e`, 2026-12-15) failed in the Ubuntu test
  job: `clone_edit_sync_then_inspect_restore_and_drop` (`crates/noted/tests/sync_commands.rs`)
  stops a server and starts one on the same store at once, and the second `start` answered
  "another server owns this store's web sessions". The other three jobs passed. The likely
  cause: `RunningServer::shutdown` returns while a task of the server's runtime
  (`shutdown_background`) still holds the `AppState` and with it the lock file of
  `config::own_sessions`.
* Owns: `noted-server/src/auth.rs`, `noted-server/src/config.rs` (`own_sessions`), in
  `noted-server/src/lib.rs` only `start`, `serve` and `RunningServer` (WP-80 has the rest of
  that file and leaves these alone), `noted-server/tests/restart.rs` (new)
* Do: confirm the cause with a test that fails before the change; then make `shutdown` and
  `wait` return only when the session ownership is released, whatever still holds the state,
  without lengthening the shutdown of §10.1 and without weakening the rule that two running
  servers never share one store's sessions. Do not change the failing test.
* Accept: a test that starts a server, signs in, leaves a request and a blocking store call
  in flight, shuts down and starts again on the same store, 200 times in a row, failing
  before and passing after; a second `start` while the first server still runs is refused as
  before; the session file a stopped server leaves is read by the next one (a signed-in
  cookie still works); `cargo test -p noted --test sync_commands` passes 100 times in a row
  on this Mac and 100 times in a Linux container (`podman`), or the report says plainly that
  the Linux run was not possible.

**WP-88 — Front-end review** · Tier **H** · After: WP-84, WP-86, WP-87
* Owns: `docs/review/ui-2.md` (findings only; no code changes)
* Do: one independent run, in the form of WP-60 (d): both front ends against D23–D26 and the
  v1.1 parts of §9 and §10 in a real browser at phone and desktop width and in a real
  terminal, and each of `UX-1` … `UX-25` checked as closed or not. Also what the rework could
  have broken: the stale-save paths, use without JavaScript, the laptop and phone scenario of
  §11.
* Accept: the findings file exists; every finding is reproducible from its text.

**WP-89 — Fix wave and documentation** · Tier **M** · After: WP-88
* Owns: whatever a finding names; `README.md` (the dashboard and TUI sections, the key list).
* Do: one change per finding with a regression test, as in WP-61; bring the README up to the
  new pages, the board and the editor.
* Accept: every finding is closed or explicitly deferred with a reason; the README test of
  WP-62 passes.

---------------------------------------------------------------------------------------------------

## 5. Risks

| Risk | Where it is handled |
|---|---|
| A sync bug loses edits | Hash preconditions on every write (D9); parking instead of overwriting (D12); the four properties of §7.2 tested with fault injection (WP-42) and with real processes (WP-46). Until WP-60 is done, keep the store in git as a second safety net. |
| Interfaces drift while WPs run in parallel | WP-00 freezes §5 with compiling stubs; rule 2 and rule 3 of §2. |
| Two processes on one store corrupt it | Advisory lock around each write, atomic renames, journal reconcile (WP-12). |
| The server is exposed without protection | It refuses a non-loopback bind without users (D18); Host check; extractors that make the checks hard to forget (WP-30); review (b) of WP-60. |
| The archiver is used to reach internal addresses | Address rules on every request, redirect and asset (WP-51). |
| A dependency moves under the plan | Versions pinned in `[workspace.dependencies]`; `Cargo.lock` committed; MSRV built in CI. |
| The rework (M8) breaks behaviour that v1 and its fix wave established | The first M8 rule (tests keep their behavioural assertions); the data path is untouched (no WP of M8 owns a file of `noted-core` or `noted-sync`); WP-84 repeats the browser checks of v1 and WP-88 the stale-save and laptop-and-phone paths. |
| Several WPs restyle at once and the result is uneven | WP-80 and WP-85 fix the vocabulary first (the third M8 rule); each page WP owns its own stylesheet file, so branches do not collide; WP-88 looks at the whole. |
| The reading of "stages" or of phone offline use is wrong | Q1 and Q2 in `DESIGN.md` §12; answer Q1 before WP-11 starts, because it changes the item format. |
