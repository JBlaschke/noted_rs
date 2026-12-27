# Instructions for agents working on `noted`

`noted` tracks notes, todos and activities in plain files, with a terminal UI, a web dashboard
and sync against a server. It is built as a set of work packages (WPs), each carried out by one
agent. An orchestrator dispatches the WPs, checks the results and merges them.

Read this file first, every time.

## Where things are

| File | What it is |
|---|---|
| `docs/DESIGN.md` | The contract: decisions (§2), layout and dependencies (§3), file formats (§4), interfaces (§5), behaviour (§6–§11). |
| `docs/PLAN.md` | The work packages: what each owns, what it must do, how it is accepted. |
| `docs/work/BOARD.md` | The state of every WP. Only the orchestrator edits it. |

## Your assignment

Your prompt names one WP, a **worktree directory** and a **branch**. Before you write anything:

1. Read this file, `docs/DESIGN.md` §2 and §3, the sections your prompt lists, and your WP's
   entry in `docs/PLAN.md`.
2. Read the code your WP builds on. Signatures already in the code are the contract; where the
   code and `DESIGN.md` §5 differ, the code wins and you mention the difference in your report.

## Rules

1. **Work only in your worktree directory.** Give every shell command that directory as its
   working directory and use absolute paths inside it for every file you read or write. The
   main checkout and other worktrees belong to others: never read results from them, never
   write to them.
2. **Stay inside "Owns".** Change only the files your WP owns. You may add a dependency to a
   crate's `Cargo.toml` only if it is already in `[workspace.dependencies]`. Never edit
   `docs/PLAN.md` or `docs/work/BOARD.md`.
3. **The contract is `docs/DESIGN.md`.** If your WP cannot be done as specified, or the
   specification is ambiguous or contradicts itself:
   * tier **H**: choose, change `docs/DESIGN.md` in the same branch, and list the change in
     your report;
   * tier **M** or **L**: if the question is small and local to your own files, choose the
     simplest reading and list it under "Assumptions" in your report; otherwise stop and report
     the question. Do not change another WP's files to get unblocked.
4. **One mutation path.** Front ends (CLI, TUI, web) change the store only through
   `noted_core::ops`. Every bound comes from `noted_core::limits`.
5. **Do not replace a stub that is not yours.** Other modules may still contain `todo!()`
   bodies. If your tests need behaviour that is not there yet, say so in your report; do not
   implement it and do not work around it with a private copy.
6. **Tests come with the code.** They need no network and no terminal. Tests that need the
   internet are `#[ignore]`d with the reason. Do not weaken, delete or `#[ignore]` a test to
   make it pass; do not add `#[allow(...)]` to silence clippy without a comment that says why.
7. **No new dependency** unless `docs/DESIGN.md` §3 lists it. Tier **H** may add a line there
   (and to `[workspace.dependencies]`) with the reason in the report; others stop and ask.
8. **Never push, never merge, never touch `main`, never rewrite history, never delete a
   branch or worktree.** Commit only on your branch.
9. **No secrets and no personal data** in code, tests, fixtures or logs. Tokens and passwords
   in tests are obviously fake values.

## Done means

Run these in your worktree; all must pass before you report success:

```
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

and every item of your WP's "Accept" list holds, each one shown by a test or by a command whose
output you looked at. Then commit on your branch. Use short imperative subjects that begin with
the WP id, for example `WP-12: journal reconcile after a crash`. Several commits are fine. Leave
the worktree clean (`git status --short` prints nothing).

If a gate fails because of code outside your WP, do not fix that code: report it.

Commit as you go (after each part that compiles), not only at the end: a run can be cut off, and
only what is committed is kept. Intermediate commits need not pass the gates; the last one must.

## Conventions the skeleton set

* **Stub files** start with `// Stub of WP-00: WP-NN implements this file and removes this
  attribute.` and `#![allow(unused_variables, dead_code)]`. When you implement a file, remove
  both lines. A file with that comment naming another WP is not yours.
* **Dependencies are complete.** Every crate already lists what its WPs will use, and CI builds
  with `--locked`. Do not add or remove a dependency and do not change `Cargo.lock`. If you
  truly need one that is missing, that is a question for your report (tier H: rule 7).
* **Module lists are complete.** Every file of `DESIGN.md` §3 exists and is declared. You should
  not need to edit a `lib.rs`, `mod.rs`, the server's route table (`app::routes`) or the TUI's
  `app.rs` unless your WP owns it.
* **Shared test files** that any WP may edit for its own lines only:
  `crates/noted/tests/skeleton.rs` (a WP that implements a command moves its line from
  `NOT_IMPLEMENTED` to `IMPLEMENTED`), and `tests/fixtures/` together with its `README.md` and
  the counts in `crates/noted-core/tests/fixtures.rs` (only when a fixture is wrong; say so in
  the report).
* **Fixtures.** `tests/fixtures/README.md` lists the trees and the numbers tests may rely on.
  Copy a store to a temporary directory before opening it: `Store::open` creates `.noted/`.
* **rustdoc.** Text such as `<store>` in a doc comment or in clap help is read as an HTML tag
  and fails `cargo doc -D warnings`; write `STORE` or use backticks. A link to the type `Hash`
  is ``[`struct@Hash`]``.
* **M9 (WP-101a … WP-122).** `docs/PLAN.md` §4 "M9" has the milestone's rules. Behaviour
  changes only where `DESIGN.md` says so, and §11 "What changes in the present tests" lists
  every test that changes; M8's "looks change and behaviour does not" does not hold in M9.
  What stays: a stale save keeps the typed text; every write carries the version its author
  saw (an item's hash; for a create, that the path is absent; for a bulk op, the `config` hash
  and the read set of its scan; for a card move, the observed index, `seq` and `config` hash);
  keys and focus are routed as §9 says; and front ends change the store only through
  `noted_core::ops`. The look wanted is §9 and §10.3, not the screenshots of M8. When you
  change a test, report the old and the new invariant.
* **Frozen declarations.** After WP-101a … WP-101c, do not add or remove a dependency, a module
  declaration, a route, a public item of `DESIGN.md` §5 or a `data-` hook of §10.3, and do not
  change a public signature, a `Cargo.toml` or `Cargo.lock`. Filling in bodies, private
  helpers and tests is your work, also in a `lib.rs`, `mod.rs` or `ops.rs` that you own. The
  one exception is WP-116b: it removes `ratatui-textarea` from `noted-tui`,
  `[workspace.dependencies]` and `Cargo.lock`. A body gets its inputs through its signature:
  a missing input is a wrong declaration, not a reason for a global, a thread-local or a
  second read of what the caller showed. If a declaration is wrong, stop and report it. For
  WP-101a … WP-101c, and for WP-103, WP-108a and WP-108b ahead of them, the conventions
  "Dependencies are complete" and "Module lists are complete" above do not hold in the files
  they own: they make the declarations that this bullet then freezes.
* **Stubs and adapters.** A stub's first line names the WP that implements it: in Rust as
  before (`// Stub of WP-101a: WP-NN implements this file …`), in CSS and JavaScript
  `/* Stub of WP-101c: WP-NN fills in this file. */`. A file with two implementers names both
  and the items of each; the first leaves the attribute and makes the line name only the
  second. A working v1.1 body on a new item starts with `// v1.1 adapter: WP-NN replaces this
  body.` (`DESIGN.md` §3 "Compatibility adapters"): if NN is your WP, replace the body and
  remove the line; otherwise leave it. An adapter names its WP even when its body will not
  change. In JavaScript only `board.js` and `editor-glue.js` are stubs: `core.js` is real and
  frozen from WP-101c, and `item.js` is the working v1.1 code, which WP-113a extends. The
  names and meanings of the `data-` hooks of §10.3 are frozen from WP-101c; the markup that
  carries them is written by each page's WP.
* **Dependencies and builds.** The features are those of §3: `syntect` with `default-fancy`,
  `two-face` with `syntect-fancy`, no `onig`. The root `Cargo.toml` has the eight
  `opt-level = 3` overrides of §3, checked by `noted-highlight/tests/profile.rs`; keep them.
  No Node in a Cargo build or in the default gates: no build script runs it, and no test that
  runs without `--ignored` does. Node runs in four places only: `tools/web-editor/refresh.sh`
  (the only one that runs npm; WP-101c, and WP-118a when the bundle must change), the opt-in
  browser test (`noted-server/tests/browser.rs` starts `browser.mjs`, `#[ignore]`), the shot
  tool `shots.mjs`, and `node --check` of a script file where an Accept names it. A WP whose
  Accept names `node --check` or the browser test needs Node but not npm; when Node or Chrome
  is missing, its report says which item could not be shown. After any change under
  `tools/web-editor/`, `refresh.sh --check` and `noted-server/tests/editor_bundle.rs` pass.
  The only browser any package runs is Chromium (Google Chrome, or another Chromium that
  `CHROME_BIN` names); Firefox and Safari are the owner's check before the release (Q13),
  and every report that looks at a page says so. `bundled.txt`, made from esbuild's
  metafile, lists the bundled packages; their licence texts come from those packages, and
  two-face's from `licenses/two-face/` of its locked `.crate`. Every bound comes from
  `noted_core::limits`; `noted-highlight` depends on no crate of ours, so its callers pass the
  limits in: `max_line` to `block`, `LineState::new` and `DocState::new`, and the `Budget`.
  `HighlightCache` is the TUI's (`editor/highlight.rs`) and takes `max_line` in its `new`. A WP that changes a manifest also runs
  `cargo +1.88 build --workspace --locked`.
* **Stored data and schema 2** (`DESIGN.md` D37, §4.7). From WP-102a on, `SCHEMA` is 2 and
  `MIN_SCHEMA` 1; in WP-101a, 101b and 101c `SCHEMA` is still 1. A new store is schema 1:
  `StoreConfig::new` and `Store::init` keep writing the v1.1 bytes, and `noted init` raises the
  store only because it then calls `ops::board_init` (not `ops::set_columns`), which sets the
  four default columns and defines their four labels (the bytes are in `DESIGN.md` §4.5). A
  store is schema 2 exactly when schema 2 content was written into it, so a v1.2 server over
  a store that `Store::init` made requires no header, and a test of a refusal that only a
  schema 2 store gives raises its store first. Every op that writes schema 2 content into a schema 1
  store raises `noted.toml` in the same batch (`ops::schema::raise`). Wherever a doc is
  installed (an op, a server PUT, a pull, a restore) the schema never goes down, and no doc
  that needs schema 2 goes under a schema 1 `noted.toml`. A blob description stays schema 1;
  device and sync-state files keep their form. Sync (WP-106b, WP-106c): every `/api/v1`
  request carries `Noted-Schema`; `noted.toml` goes before every other doc and blob, and a 412
  or a missing answer for it stops the round; sync refuses an inconsistent store (§4.7
  "Consistent") until `noted doctor --fix` raises it (WP-109b). Readable damage (§4.2, the
  three classes) is never a reason to refuse a write or a transfer: a diagnostic that v1.1
  gave stays a diagnostic, a new one is not a refusal, and what v1.1 refused (the first
  class) it still refuses. A forbidden transition is refused by the op that makes it (§4.3
  "The lock"). The lock and the one `labels` event per existing item whose label set changed
  (none for a reorder that keeps the set, none on a create) live in the shared write path of
  `ops.rs`, so whole-file edits get them too. Owners: the event format WP-102a, the shared
  write path WP-102c, the server's PUT WP-106b and `restore_conflict` WP-106c. The old binary of the
  compatibility tests is v1.1 built from `8816edc`. The upgrade rule is that every v1.1
  process on a store is stopped before a v1.2 feature is first used in it (Q10), written as
  the README's procedure "Upgrading from v1.1" (WP-122); nothing fences it, and a v1.1 process left running can overwrite schema 2 files with valid v1.1
  bytes (§4.7). A test that says nothing is written, or one item and its log, checks the exact
  paths written.
* **Fixtures.** `tests/fixtures/store-basic/` and `store-damaged/` never change, in bytes or in
  the numbers of their README. `store-v12/` is the schema 2 fixture (14 docs, no blob; its
  numbers are in `tests/fixtures/README.md` and `DESIGN.md` §11). Copy a store before opening
  it. A test that needs schema 2 copies `store-v12` or raises a copy of `store-basic` through
  an op; a test that needs a blob uses `store-basic`. A copy of `store-basic` and a store that
  `Store::init` makes are schema 1 and serve the v1.1 binary; `noted init` raises its store.
  Only WP-102a may change bytes of `store-v12` (to their canonical form), and it reports each
  change. A fixture you think wrong is a question for your report.
* **Server pages.** Each page WP owns the stylesheet files and at most the one script file
  listed here:
  `base.css` and `labels.css` WP-110a, `syntax.css` WP-110b, `board.css` and `js/board.js`
  WP-112, `stages.css` and `js/item.js` WP-113a, `item.css` and `tree.css` WP-113b, `pages.css`
  WP-114, `editor.css` and `editor-glue.js` WP-118a. `js/core.js` and its `window.noted` are
  frozen. A script finds markup only by the `data-` hooks of §10.3 and names no class of the
  stylesheets. Components come from `base.css`; helpers from `pages/layout.rs`, among them
  `version_fields`, `editor_field` and the body codec `lf`/`escape_nuls`/`submitted_text`; the
  index from `AppState`; and each page renders all its Markdown within one
  `render::page_budget()`: `stages::stage_controls` takes the page's `RenderCtx`, and the
  timeline the page's label definitions. A form that can be stale carries the hash it showed;
  a 409 or 422 renders it again with the typed text and `data-unsaved`. A form decides as a
  whole whether it is dirty and how its fields are escaped (`escaped_body` or `escaped_text`;
  the preview gets `escaped_body`), whatever number of editors it holds. `window.noted`
  (`refresh`, `holdsDraft`, `reconcile.item(path, page, saved)`) is frozen. A region that
  `item.js` or `board.js` keeps across a live refresh keeps its hooks (§10.3 "Live stage
  entries"). The browser editor's defaults are those of §10.3 "Defaults"; its look is
  WP-118a's. A helper that one WP may change for its callers (WP-110a's `pages/layout.rs`)
  does not let it write the body of another WP's page.
* **TUI views.** Draw panels with `widgets::panel::Panel`, never your own border. Your view's
  `offers` says which of its actions act now, and `app::available` lists them in the command
  section. Keys are routed in the order of §9 "Keys (v1.2)": the open prompt or command
  section, then the editor, then the view, then the global keys. "A view touches only its own
  file" holds, except for the lines that the frame, routing, worker, graph and editor WPs
  (WP-111a, 111b, 111c, 115, 116a, 116b) list in their Owns. A request carries every version
  its op checks, as the view drew it (for a card move: the observed index, `seq`, the card's
  hash and `config`); the worker never reads one again. Geometry given to the editor's keys
  (the page height last drawn) is not a store effect. Rows, colours, labels and
  wrapped text come from `theme.rs` and `widgets/`; no cell is reversed and none has a
  background colour. Store work goes through an `Effect` and the worker (`perform`, `mutate`),
  never inside `update`. Vim follows `Shared::vim`: `noted tui` resolves `[ui] vim` (default
  on), and `TuiOptions::default()`, which the tests use, has it off. You own only the
  snapshot names your WP lists.
* **Look at it (M9).** A WP that changes a page or a frame, before it reports DONE, looks at
  what it built on a copy of `store-v12`: pages with `noted-server/tests/shots.mjs` at 320,
  390 and 1280 px, light and dark, with their controls open, in Chromium; frames as rendered
  snapshots and in a real terminal at 120×40, 80×24 and 40×12, with colour, `NO_COLOR` and
  `ui.ascii`. Name the files, and name what you could not run. Looking does not replace a
  test, and a picture is not an Accept item; a shot of a page that answers "not implemented"
  shows only that the tool runs. The integrated run of the native and enhanced pages in a
  browser is WP-118b's. A WP that changes neither looks at nothing.
* **Report (M9).** In addition to the usual form: every changed test and snapshot with the
  reason and the invariant that now holds; every environment you skipped; measured times
  beside the spike's where your WP asks for a time; and, for a page, that Safari and Firefox
  were not run (Q13 is the owner's check).
* **M10 (WP-131 … WP-143, and WP-145 … WP-148).** `docs/PLAN.md` M10 has the milestone's rules, `docs/work/ui-rework-1.md`
  the design, and the contract is D39–D42 and the parts of `DESIGN.md` marked "v1.3" or
  "**Changed (v1.3)**". For these WPs this bullet replaces "M9", "Frozen declarations", "Look at
  it (M9)" and "Report (M9)"; "Stubs and adapters", "Dependencies and builds", "Stored data and
  schema 2", "Fixtures", "Server pages" and "TUI views" hold except where it says otherwise.
  * **Unfrozen, and only this.** Three routes (`GET /items`, `GET /items/{id}/peek`,
    `POST /workflows/{slug}/preview`) and the four 302 redirects `/tree`, `/tree/{id}`, `/todos`,
    `/search`; the actions `change`, `move` and `rename` of `POST /board/columns` (with the field
    `new` of `change`), the fields
    `label`, `was`, `new` of `POST /items/{id}/labels`, `clear` of `POST /items/{id}`
    (`ItemForm::clear`, the Clear button of the Due pop-over) and `stage_key`, `needs_present`, `need` of
    `POST /workflows/{slug}`; `ItemFilter`, `ItemRows`, `Index::items` and `limits::MAX_ITEM_ROWS`
    (`noted-core`, `index/items.rs`); the modules `pages/{dag,items,item_edit}.rs` and
    `views/items.rs`; the files `css/{items,workflows}.css` and `js/{ui,items,dag}.js` with their
    lines in `ASSETS` and the two `concat!`; `pages::layout::Tab` (`Items` in place of `Tree`,
    `Todos` and `Search`) and the helpers `pop`, `picker`, `toast`, `side_row`, `button_row`; the TUI's
    `ViewId` (`Items` in place of `Tree`, `Todos` and `Search`), `SizeClass` with `size_class` and
    `OpRequest::RenameLabel`; the `data-` hooks that D41 lists as new, changed or gone; and who
    owns a shared file (the table of PLAN.md M10). Every other declaration, dependency,
    `Cargo.toml`, `Cargo.lock`, route and `data-` hook stays frozen, and so do `js/core.js` and
    `window.noted`. WP-131 and WP-132 make the declarations (the first commit of WP-131 says what
    it freezes); a WP that finds one wrong stops and reports it.
  * **Resources and files (WP-135b, WP-145 … WP-148).** The one feature that lifts four rules of this
    bullet, and only as `DESIGN.md` §3 "Changed (v1.3): what D43 to D45 lift" lists, item by
    item: (WP-145) `ops::edit_resource` and `ResourcePatch`; (WP-146) `Resource::file`,
    `Item::needs_schema_2` and the classifier of `store::required_schema`, the merge of `file`,
    the blobs that a push collects, `ops/files.rs` (`seal_file`, `import_file`, `attach_file`,
    `clean_file_name`, `media_type_for`, `StoredFile`) and three constants of `limits`;
    (WP-135b) the routes `POST /items/{id}/resources/{rid}` and `…/delete`; (WP-147) the route
    `POST /items/{id}/files`, `pages/files.rs`, `auth::CsrfMultipart`, the hooks `data-file` and
    `data-upload`, and `axum`'s feature `multipart` (it adds `multer` and the crates of its tree that `Cargo.lock` lacks (today `spin`) to `Cargo.lock`, and the
    orchestrator runs `cargo fetch` for it, because an agent has no network); (WP-140,
    WP-148) `OpRequest::{EditResource, AttachFile}`, `Job::{AttachFile, OpenFile}`,
    `Effect::OpenFile`, the keys of §9 "Resources", `noted attach` and `noted unlink`. The
    lines that WP-135b and WP-147 add to `app.rs` and `lib.rs` are in PLAN.md M10 "Resources and
    files". No fixture changes: a test that needs a file resource makes it with
    `ops::attach_file` on a copy of `store-v12` or `store-basic`. A package that finds that it
    needs more than the list stops and reports it; every other rule below holds.
  * **What stays.** A stale save keeps the typed text (409 and 422 draw the form again with
    `data-unsaved`); every write carries the version its author saw (an item's `hash` for every
    value that is edited, each pop-over its own form; for a create that the path is absent; the
    `config` hash for a column edit; the observed index, `seq`, `config` hash and card hash for a
    card move; the workflow's `hash` for a workflow save) and the byte rules of the body codec
    travel with every field that moves beside the text; front ends change the store only through
    `noted_core::ops`, and none is added; every action works without JavaScript and a script only
    adds a gesture to a form (dropping a fallback is a question, Q17); the CSP (no inline script
    or style, no request to another origin); no new dependency, no Node in a Cargo build, the
    CodeMirror bundle is not rebuilt; scripts find markup only by `data-` hooks; Vim is on by
    default for fine pointers; keys are routed as §9 says; formats, schema 2 and sync are
    untouched, and `DESIGN.md` §4.7 and "Vim and input" of §10.3 are not edited. The bullet
    "Resources and files" above is the only exception to "none is added" (ops), "no new
    dependency", "formats are untouched" and "§4.7 is not edited".
  * **Shared files and tests.** A WP changes a file it does not own only where its entry says
    "the lines that …". Behaviour changes only as §11 "Changed (v1.3)" says, and a changed
    assertion is replaced by one that checks what the contract now says; the report names the old
    and the new invariant.
  * **Look at it.** The browser first: 1280 and 1920 px, light and dark, with the page's
    pop-overs, menus and drawers open, on a copy of `store-v12` with `noted-server/tests/shots.mjs`,
    in Chromium; 900 and 1100 px for the desktop layout's edges. The terminal first: 160×45 and
    120×40 (and 200×50 where the view has an extra layout) as rendered snapshots and in a real
    terminal, with colour, then `NO_COLOR` and `ui.ascii`. The phone (390 px) and 80×24 only "still
    work": every action is reachable and nothing overlaps; their look is polished later with the
    owner, and no WP of M10 spends time on it (the compact rules are the ones outside any media
    query, and a WP changes them only where its entry says so). Name the files; name every step
    that could not be run; say that Safari and Firefox were not run (Q13).
  * **Report.** As M9's: every changed test and snapshot with its reason and the invariant that
    now holds, every environment skipped, the browser or terminal looked at, and for a package
    that adds a hook, route or file, where it is declared.
* **M11 (WP-151 … WP-162).** `docs/PLAN.md` M11 has the milestone's rules, `docs/work/ui-rework-2.md`
  the design, and the contract is D46 and D47, Q32–Q42 and the parts of `DESIGN.md` marked "M11" or
  "**Changed (M11)**" (D48, D49, Q30 and Q31 were written for repositories that were never built
  and are replaced by M12, below). For these WPs the bullet "M10" holds, with the changes below;
  "M9" and "Frozen declarations" do not apply.
  * **Unfrozen, and only this** (`DESIGN.md` §3 "Changed (M11): what M11 unfreezes and lifts"
    lists it). Four routes (`GET /items/{id}/move`, `GET` and `POST /items/{id}/workflow`,
    `POST /items/{id}/workflow/preview`) and the field `then` of
    `POST /items`; the value `-` of its field `workflow`; the fields `was` and `drop`;
    the modules `pages/{parent_tree,stage_edit}.rs`; `css/parents.css` and `js/parents.js` with
    their lines in `ASSETS` and the two `concat!`; the hooks of §10.3 "Hooks of M11"; the
    TUI's keys of §9 "M11" and the entry "None, my own stages" of the two workflow choosers;
    `noted todo stage` and the flag `--own-stages` of `noted add`; the value `parent` of `data-pick` is
    gone. Each page WP adds its `pub mod` line, its route lines and, for WP-154, its asset
    lines in the first commit and changes nothing else of `lib.rs`, `app.rs` and `assets.rs`.
    Every other declaration, dependency, `Cargo.toml`, `Cargo.lock`, route, hook, fixture and
    `js/core.js` stays frozen, and the CodeMirror bundle is not rebuilt.
  * **Lifted, item by item** (the pattern of D43 to D45; the owner of each is the WP named):
    (WP-153) `ops::replace_stages` and `StageDraft`, and `NewItem::own_stages` with the lines of
    `create_item` that read it (Q42); (WP-153, WP-155, WP-160) the TUI request, keys and
    chooser entry, `noted todo stage` and the flag `--own-stages`. `DESIGN.md` §4.7 and "Vim and
    input" of §10.3 are not edited by a package of M11, and the example blocks that
    `item_format.rs` and `config.rs` read from §4 keep their marker lines. (The repositories of
    the first plan of M11, WP-157a to WP-159, were never built; M12 builds them anew.) A package
    that needs more than its list stops and reports it.
  * **What stays.** What M10 says stays, and: a stale save keeps the typed text and the stage
    page and the Parent pop-over redraw with it (409, 422, `data-unsaved`); every write carries
    the version its author saw (an item's `hash`; for the stage page also the item's `hash` with
    one `was` per stage drawn); a script only adds a gesture to a form; no front end gets a
    second path to the store; readable damage is never a reason to refuse a write or a
    transfer; "Stages" is a todo's own list and "workflow" the ready-made ones (Q34).
  * **Look at it and report.** As M10: the browser at 1280 and 1920 px (and 900 and 1100) with
    the pop-overs and the new page's controls open, and the terminal at 160×45 and 120×40, on a
    copy of `store-v12`; the phone and 80×24 only still work; Safari and Firefox are not run
    (Q13). The report adds the old and the new invariant of every test of `DESIGN.md` §11
    "What changes in the present tests (M11)" that the package changed, and says which step it
    could not run.
* **M12 (WP-171 … WP-180).** `docs/PLAN.md` M12 has the milestone's rules, `docs/work/repositories.md`
  the design (read it first: what was tried with `git`, the threats, the packages), and the contract
  is D48–D53, Q30, Q31, Q43–Q51 and the parts of `DESIGN.md` marked "M12" or "**Changed (M12)**".
  For these WPs the bullet "M11" holds (and through it "M10"), with the changes below; "M9" and
  "Frozen declarations" do not apply.
  * **Unfrozen and lifted, and only this** (`DESIGN.md` §3 "Changed (M12): what M12 unfreezes and
    lifts" lists it item by item, `repositories.md` §14 with the package that declares each).
    Unfrozen: the crate `noted-git` and one dependency line for it in each of
    `crates/noted/Cargo.toml` and `crates/noted-tui/Cargo.toml` (WP-174a); `noted-core/src/repository.rs`
    and eleven constants of `limits` (WP-172a), with a twelfth, `CLONE_MAX_SIZE_CEILING`
    (the second fix of WP-174a); `Resource::{git, git_ref, git_pin, kind,
    repository}`, `ResourceKind`, `Item::needs_schema_3` and `config::SCHEMA = 3` (WP-171,
    WP-172b); `ops::{add_repository, edit_repository, pin_repository}` (WP-173); two routes under
    `/items/{id}/repositories`, `pages/repositories.rs` and the hooks of §10.3 "Hooks of M12"
    (WP-178); `noted repo` (WP-176); the TUI's `OpRequest::{AddRepository, EditRepository}`,
    `Effect::{Git, CancelGit}`, `Msg::{GitProgress, GitDone}` and the keys of §9 "Resources (M12)"
    (WP-177a, WP-177b). Lifted: the keys `git`, `git_ref`, `git_pin` of `[[resources]]` (a stored
    format, WP-172b); the classifier of `store::required_schema`, `ops::schema` and the sites of
    `noted-sync` that name "schema 2" (WP-171); §4.7, which WP-170 has written ("Schema 3 and
    repositories (M12, D50)") and no package edits again; `noted-core/src/store/watch.rs`, closed
    since M9, only for the paths the store's watcher watches (the root without recursion and
    `items/`, `workflows/`, `blobs/` with it, nothing under `.noted/`, so that a clone costs no
    inotify watch; WP-174a, Q51). **Not lifted:** no external
    dependency, no fixture, nothing of `js/core.js`, no bundle rebuild, no other route, hook,
    `Cargo.toml` or `Cargo.lock` line. A package that needs more than its list stops and reports it.
  * **What stays** (`repositories.md` §1, R1 to R6: a review attacks these first). `git` runs only
    on an explicit command or key, never from sync, opening a store, starting the TUI, drawing a
    page or `noted serve`; a clone is device-local and is not store data (only the reference and
    the pin are stored and synced); an address, a branch and a pin are untrusted wherever they are
    used and never become an option of `git`; `noted` deletes, resets or cleans nothing in a clone
    except its own `.new-ITEMID-RID` and never runs `push`, `commit`, `merge`, `rebase`, `pull`,
    `reset`, `clean`, `stash`, `gc` or a `config` write; the pin moves only when a person asks and
    is written once, by `ops::pin_repository` with the item's hash as read; the browser shows
    what is stored, runs no `git` and cannot know whether a clone exists. Only `noted-git` starts
    `git` (`noted-core`, `noted-sync`, `noted-archive`, `noted-server` and `noted-highlight` do
    not depend on it; a test reads the manifests). From WP-171 on `SCHEMA` is 3 and `MIN_SCHEMA`
    1, and the bullet "Stored data and schema 2" holds for schema 2 content as before. Schema 3
    is raised in place by the first repository, in the same batch; an older build refuses such a
    store with one sentence;
    nothing fences an older process that is already running (the order of upgrade is in PLAN.md
    M12 and in the README). Readable damage is never a reason to refuse a write or a transfer: a
    stored address that fails its check is read, shown, written back byte for byte and listed by
    `doctor`.
  * **`git` in tests.** The tests of `noted-git` that show the hardening run a real `git` (2.30 or
    newer) against a repository that they make in a temporary directory, with a temporary `HOME`
    and no network; where `git` is missing they fail with a sentence, they are not ignored. Two
    cases are `#[ignore]`d with their reason (`network_clone`, and the compatibility case with
    the older binary). A test never runs `git` against a real host, never reads the developer's
    `~/.gitconfig`, never leaves a child process, and never uses `killall` or `pkill`.
  * **Look at it and report.** As M11 (browser first at 1280 and 1920 px, terminal first at
    160×45 and 120×40, on a copy of `store-v12`; phone and 80×24 only still work; Safari and
    Firefox are not run, Q13). A package that runs `git` names the commands it ran against which
    local repository and what they printed; the report adds the `git` version of its real-`git`
    tests and the old and the new invariant of every test of `DESIGN.md` §11 "What changes in the
    present tests (M12)" that WP-171 changed, and says which step it could not run.
* **Server.** Fill in handler bodies in your page module. Form structs do not declare `csrf`
  (`CsrfForm<T>` checks it). A stale save (409) or invalid input (422) renders the form again
  and is not a `PageError`. Store, sync and archive calls go inside `AppState::blocking`. Use
  `maud::Html`.
* **TUI.** The routing rules are at the top of `crates/noted-tui/src/app.rs`. A view touches
  only its own file and its own state struct, and changes the current view with
  `Effect::Msg(Msg::Go(..))`. `drive` and `render_to_string` are the test helpers.
* **HTTP client.** A `ureq` agent gets `rustls::crypto::ring::default_provider()` in its
  `TlsConfig`; no default provider is installed. The archive fetcher connects to one of
  `FetchRequest::addrs` and never resolves the host a second time.
* **Tests that start a server from `noted-sync`** go under `crates/noted-sync/tests/`
  (`noted-server` is only a dev-dependency there).

## Report

End with a report in this form. It is read by the orchestrator, who has not seen your work.

```
WP-NN <title>: DONE | PARTIAL | BLOCKED
Branch: wp/NN, commits: <short hashes>
Built: <what now exists, 3-8 lines>
Accept:
  - <accept item>: <how it was shown: test name or command>   (one line per item)
Gates: fmt <ok|fail>, clippy <ok|fail>, test <ok|fail> (<n> passed, <n> ignored)
Assumptions: <choices you made where the contract was silent, or "none">
Contract changes: <edits to docs/DESIGN.md, or "none">
Open: <what is not done, known defects, questions, or "none">
```

Say plainly when something failed, was skipped or was not verified. A report of PARTIAL with an
exact list of what is missing is worth more than DONE with a gap.

## Code style

* Formatting is whatever `cargo fmt` produces with the repository's `rustfmt.toml`. Do not
  format by hand against it.
* Edition 2024, MSRV 1.88. Every crate has `#![forbid(unsafe_code)]`.
* Library crates return typed errors (`thiserror`); `anyhow` is used only in the binary crate
  and at the top of `noted-server` and `noted-tui` as `DESIGN.md` §5.6 shows. No `unwrap()` or
  `expect()` on anything that comes from a file, the network or the user; in tests they are
  fine.
* Reading is tolerant, writing is strict (D21): never panic on stored data.
* Names follow `DESIGN.md`. Do not rename a public item of §5.
* Public items get a one-line doc comment. Other comments only where the code alone does not
  show why.
* Keep modules small and functions pure where the design calls them pure (`merge3`, the TUI
  `update`, tree row building), so that they are tested without a store, terminal or network.
* Tests: unit tests beside the code in `#[cfg(test)] mod tests`; tests that need the fixtures
  or several crates go under the crate's `tests/`. Fixture stores are copied to a temporary
  directory before a test writes to them.
* Text shown to users: plain sentences, no trailing full stop in one-line errors, lower-case
  first letter, as `noted: error: item 01J… not found`.
