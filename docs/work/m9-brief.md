# M9 (v1.2): brief for the design

Written by the orchestrator on 2026-12-16 for WP-100 (the M9 contract) and its reviewer. It
says what is settled, what the design decides, and what the design must hand back. Where this
brief and `DESIGN.md` differ, the design changes `DESIGN.md`.

## 1. What the owner asked for

1. The text editor in the browser and in the TUI has full syntax highlighting (as in
   <https://github.com/JBlaschke/syntax-render>) and a live Markdown preview that can be
   switched off and is on by default.
2. The text editor has a vim mode, in the TUI and in the browser; in the browser it can be
   switched off.
3. In the TUI the workflow stages are editable too.
4. The dashboard is still clunky: (a) the sidebar is too narrow, cramped above all when its
   options are expanded; (b) the activity feed should look more like GitHub's or GitLab's.
5. The board has no drag and drop, and its "Done" button is mean: an accidental click is hard
   to undo. (a) The board is independent of the workflow state: GitHub-style labels, and the
   columns are label filters. (b) Workflow stages are a section below the description, like
   child items, with a stage tracker on top in the form of a clickable DAG, so that a stage can
   carry expressive Markdown with full syntax highlighting. (c) Linked resources are less
   cramped and rendered more richly.
6. The TUI looks richer, possibly with distinct panels, and leans further into the Codex and
   Claude terminal interfaces with a live-searched command section.
7. Workflows are a full DAG (stage dependencies), which the graphical tracker of 5(b) shows.

## 2. Settled

Answered by the owner:

* **Labels replace tags.** One concept. Every existing tag is a label as it stands. A label
  may have a colour and a description, defined in the synced `noted.toml`. A label that an
  item carries and the config does not define is valid and drawn neutral.
* **Board columns are label filters.** `noted.toml` lists the column labels in order. A todo
  without any column label is in a leading "Unsorted" column. Moving a card from one column
  to another removes the label of the first and adds the label of the second, as one
  hash-checked operation in `noted_core::ops`. A new store starts with Todo, Doing, Blocked
  and Done. An existing store gets columns, and its todos a place, only by an explicit
  command; opening or syncing a store never rewrites items for this.
* **A stage with unfinished prerequisites is locked.** It is shown as waiting and cannot be
  started or ticked until every stage it needs is done or skipped; the refusal names the
  stages it waits for.
* **CodeMirror 6 is vendored** for the browser editor as a prebuilt, committed bundle that is
  compiled into the binary. `cargo build` needs no Node. Without JavaScript the textarea stays.

Decided by the orchestrator (the owner was told and did not object):

* The card's "Done" button goes. Cards move by drag and drop, and by a "Move to" control that
  works on a phone and without JavaScript. A move can be undone from the message that
  confirms it.
* The board and the stages do not drive each other: ticking a stage never moves a card, and
  moving a card never changes a stage or the todo's state. `todo.state` stays derived from the
  stages (D7), and `cancelled` stays explicit.
* A stage's Markdown text is stored in the todo's own file, not as a child item.
* Vim mode: in the browser off by default where the primary pointer is coarse and remembered
  per browser; in the TUI on by default with a switch in `[ui]`.
* **The TUI editor is our own widget** (a line buffer, a modal layer, cached highlight
  states), not `edtui`. The spike found that `edtui 0.11.11` has no counts and no general
  operator-with-motion grammar (`2l`, `d$`, `cc`, `C`, `daw`, `ip` fail), misplaces `ciw` at
  the end of a line, cannot take our colour mapping, and keeps up to 100 whole-buffer undo
  snapshots. The owner asked for a vim mode, and those are the first keys a vim user presses.
  `ratatui-textarea` cannot colour tokens at all. The least set of keys is in §4 below.
* **Highlighting is `syntect` (`default-fancy`, no `onig`) with `two-face`'s syntax set**, the
  engine of `syntax-render`, in the editors and in rendered Markdown, in both front ends.
* Not in M9: several boards, assignees, milestones, limits per column, an offline phone,
  WP-92.

## 3. What the spikes found

`docs/work/spikes/m9-tui-editor.md` (branch `spike/m9-tui`) and
`docs/work/spikes/m9-web-editor.md` (branch `spike/m9-web`) hold the evidence. In short:

* `syntect 5.3.0` and `two-face 0.5.3` build with Rust 1.88 against the present lockfile with
  nothing upgraded and no C library. They add 11 packages and about 1 MB of syntax and theme
  data.
* Highlighting in an unoptimized build is unusable (2,000 lines: 9.6 s). With `opt-level = 3`
  for the highlighting crates in the dev profile it is 0.86 s for 2,000 lines, 21 s for 1 MiB,
  and 2 ms for one edited line from a cached line state. So: the profile override, line-state
  caching, work off the `update` path, and a budget with a plain fallback, on the server too.
* The Markdown grammar highlights fenced `rust`, `python`, `sh`, `c` and `cpp` in their own
  colours, and not `julia` or `toml`. Fenced code needs its language resolved from the info
  string by our code.
* On the server, `ClassedHTMLGenerator` output passes the existing `ammonia` sanitizer when
  `pre.syn-code` and the generator's own `span` classes are allowed; a stylesheet for light
  and dark is generated from two themes (7 kB). No change to the CSP.
* In the TUI a theme's RGB colours are safe only in true colour with a known background.
  `theme.rs` maps scopes to its own small palette for 16 and 256 colours and for `NO_COLOR`.
* A highlighted preview of 2,000 lines costs 37 ms: render it from a cache keyed by revision,
  never inside `update`.
* Panels and a docked command section are a change of frame and focus: `app::frame_parts` is
  the one source of geometry, `Prompt::palette` already filters `keymap::available` live. Of
  the 69 snapshots most frame, tree, todos and item ones change.

The browser editor (added on 2026-12-16 when the spike reported; the orchestrator looked at
its screenshots at 1280 and 390 px):

* A prebuilt CodeMirror 6 bundle with `@replit/codemirror-vim` enhances the edit textarea. The
  textarea stays the form field: submit, the `preview` intent, the hidden `hash`, the 409 page
  and the draft tracking of `app.js` work as before, and without JavaScript the page is
  unchanged.
* **CSP.** Mounted in the light DOM the editor is unstyled under `default-src 'self'`
  (CodeMirror injects a `<style>` element). Mounted in a **shadow root** it uses an adopted
  stylesheet: no violation, no nonce, no change to the policy, in Chrome and in Firefox 162.
  The vim command line and the search panels work (their styles are set through CSSOM).
* **Size.** One file, 971 kB minified, 333 kB gzip, 276 kB brotli, of which vim is 40 kB gzip
  and the 16 languages 105 kB. The build is reproducible (same SHA-256 from three builds).
  The server does not compress today. Splitting the bundle is not worth it.
* **Languages.** Lezer grammars: Rust, Python, C and C++, JavaScript and TypeScript, HTML, CSS,
  JSON, YAML, SQL. Legacy stream modes: Julia, shell, TOML, diff.
* **Bytes.** Typed text is stored as typed. A save that does not touch the body keeps CR LF, a
  lone CR, a missing final newline and NUL. A save that does touch the body stores LF only:
  that is the server's `lf()` of today and is the same from a plain textarea.
* **Preview.** `POST /preview` (CSRF-checked, the fragment `render.rs` produces) with a 250 ms
  debounce and the older request aborted: 50 ms for 2,100 lines in a debug build, 6 ms in a
  release build. Proportional scroll following is cheap; exact following needs source
  positions through the sanitizer.
* **Phone.** Only Chrome's touch emulation was run. CodeMirror has a steady stream of Android
  keyboard and iOS selection issues, and a history of Safari selection bugs inside shadow
  roots (the last fixed in `@codemirror/view` 6.39.14; the bundle pins 6.44.3). **No Safari,
  on macOS or iOS, was run.**
* Everything in the bundle is MIT; the minifier strips the notices, so a generated notice file
  travels with the repository.

Decided by the orchestrator from this:

* The editor mounts in a shadow root and the CSP stays `default-src 'self'`. The light-DOM
  mount with a per-response nonce is the fallback and is not built unless the Safari check
  fails.
* Under `pointer: coarse` the page opens with the plain textarea and vim off; an "Editor"
  switch turns the editor on. With a fine pointer the editor, vim and the live preview are on.
  The three choices are remembered in `localStorage`.
* One bundle, loaded only on pages with an editor and only when the editor is on. It is
  served precompressed (the design chooses the encodings; browsers offer `br` only over
  HTTPS, so `gzip` must be covered).
* Sources and the refresh script live in `tools/web-editor/`; the output is
  `crates/noted-server/assets/editor.js`; `THIRD_PARTY_NOTICES` at the repository root is
  generated (and also covers the syntax and theme data of `two-face`); a test without Node
  pins the hashes of the bundle, the lockfile and the sources, and the bundle's size.
* Layout: editor and preview side by side from 900 px, a Write/Preview switch below; the
  server's own Preview button stays as the fallback. Scroll following is proportional.
* The preview and the saved page are highlighted by the server (`syntect`); the editor by
  CodeMirror. The two use one palette: the same colour tokens of `base.css` for the same
  kinds of token, in light and in dark.
* Stage texts and resource notes use the same editor through the same `data-` attributes.
* `:w`, `:wq` and `:x` save the form; `:q` refuses with unsaved changes; `:q!` follows Cancel.
  With vim on, `Esc` does not reach the page.
* That a body edit in the browser stores LF only is kept and is written into §4.2 and the
  README.
* A check in Safari on macOS and on an iPhone is the owner's, before the release.

## 4. What the design decides

For each: one choice, the reason in a sentence, what was rejected. Leanings are the
orchestrator's and may be overruled with a reason.

**Formats and compatibility**
* The key on disk for labels (`tags` kept, or `labels` written and `tags` still read), label
  names (today's tag pattern must stay valid), the label and board tables of `noted.toml`.
* Stage dependencies in an item (`needs` by stage id) and in a workflow file (stable stage
  ids there); the stage's Markdown text; what becomes of the one-line `note`. Canonical form
  (§4.2 rules 4 and 7) for each new key, with the `+++` rule for multi-line strings.
* Schema and protocol: whether schema stays 1. Whatever is chosen, an old store opens without
  a migration step, nothing is rewritten by opening, a new binary and an old one never
  corrupt each other's data (config files reject unknown keys today: say what an old binary
  does with a new `noted.toml`, and make it fail plainly). Fixtures and their counts follow.
* Tolerant reading (D21): a dependency on a missing stage, a cycle, a status that the lock
  would have refused. Reading never fails; `validate` and `noted doctor` report.
* What "current", "active", "blocked" and the roll-up of §4.3 mean in a DAG, and whether a
  prerequisite may be reopened under a finished dependent. Lean: allowed, nothing cascades.
* Merge (§7.3): `needs` as a set per stage, the stage text by `diffy` like the body, a cycle
  that only the merge creates, labels as today's tag set, the label and board tables of the
  config (today a config table is one value: two devices that each add a label must not
  conflict), workflow stages by id.
* Order of cards in a column. Lean: an optional stored rank (`PosKey`), so that a drag within
  a column holds and changes one file; else a fixed sort, said plainly on the page.
* Whether finished and cancelled todos stay on the board (GitLab: lists of open issues, a
  closed list at the end).

**Shared code**
* Where highlighting lives (lean: a small new crate used by the server and the TUI, so that
  `noted-core` stays light), its interface (tokens by line with a resumable state; fenced
  language resolution; the budget), and the language list that tests pin.
* Where the layout of the stage graph lives. Lean: a pure function in `noted-core` that turns
  stages and dependencies into layers, rows and edges, drawn as server-rendered SVG with
  links (no script, no inline style) on the dashboard and with box characters in the TUI.

**Dashboard**
* The item page: description, then the stage tracker and the stages as a section of
  expandable entries (status, what it waits for, rendered Markdown, edit in place), then child
  items; resources as roomy cards (title, host, note as Markdown, archive state and a way to
  the archived copy). No request to another origin, ever (CSP; no favicons from the network).
* The board: columns from the config, drag and drop in `app.js` over the same form posts,
  "Move to", undo, column management, labels as coloured pills (status never by colour alone;
  contrast in light and dark for a free colour), a label filter.
* The label pages: list, create, edit, delete, and what a delete or rename does to items.
* The sidebar width and its behaviour when sections are open; the activity feed as a
  timeline grouped by day with an icon, the actor, a sentence and a link per event, and
  related events folded.
* The editor: what the spike recommends; the preview endpoint; where the vim and preview
  switches live; stage texts and resource notes use the same editor.

**TUI**
* The frame: panels (what is bordered, focus, the narrow layouts at 80×24 and 40×12), the
  status line, the command section (how it opens, what it lists, live filtering, arguments).
  D23's "almost no chrome" for the TUI is replaced; say what replaces it.
* The editor: modes, the keys, the `:` commands, the preview split, non-vim mode, and the
  rules that stay (hash-checked save, stale retry, drafts, bytes kept). Least vim set:
  `h j k l w b e 0 ^ $ gg G`, counts, `i a I A o O`, `x dd dw d$ D cc cw C yy p P`, operators
  `d c y` with motions and with the text objects `iw aw i" i( ip`, `u`, `Ctrl-R`, `v` and `V`
  with `d y c`, `/ n N`, `.`, `:w :q :wq :x :q!`.
* Stages in the Item view: the graph, dependencies and stage text editable; a Workflows view
  that edits templates (point 3); labels and the board in the Todos view; and the gaps found
  earlier: a key for a child todo, keys to cancel and reopen.

**Command line**
* Commands for labels, the board (among them the explicit placing of existing todos), stage
  dependencies and stage text, and workflow stages with ids and dependencies.

## 5. What the design hands back

* `docs/DESIGN.md`: decisions D27 and later; the decisions they change marked "**Changed
  (v1.2)**" (at least D6–D8, D14, D15, D23, D24, D25); §3 (crates, modules, dependencies with
  the reason for each new one), §4, §5 (signatures, so that packages can be written against
  them), §6, §7.3, §9, §10, §11. Q1 and the other open questions it answers are closed.
* `docs/PLAN.md`: a section "M9" in the form of M8, with the milestone's own rules and the
  work packages from WP-101 on: tier, "After", Owns, Do, Accept. Packages of one wave own
  disjoint files. A skeleton package comes first and alone: it adds the dependencies and the
  lockfile, the new crate and modules as stubs, the stylesheet files, the vendored bundle and
  the fixtures, so that no later package touches `Cargo.toml`, a `lib.rs` or the lockfile.
  The core packages (formats, ops, merge, index) come before any front end. The last packages
  are an independent review of both front ends, a fix wave and the README.
* Not `docs/work/BOARD.md`: the orchestrator writes the waves from the plan.
* A report in the form of `AGENTS.md`, listing every decision of §4 above with its choice.

## 6. After the contract review (2026-12-16)

The review of WP-100 is [`../review/m9-contract.md`](../review/m9-contract.md): 9 blockers, 11
major and 3 minor findings, `M9C-1` … `M9C-23`. Its verdict stands: the contract is revised
before WP-101 is dispatched. Every finding is fixed as the review proposes unless this section
says otherwise. Where the review leaves a choice open, the orchestrator chose:

* **M9C-1, the stage lock and old processes.** The lock is a rule of the v1.2 operations, on
  every path that changes a status (`set_stage` and the whole-file save), not an invariant of
  stored data. A started stage that waits can arrive by a hand edit, a merge or a v1.1
  process that was still open; it is readable, shown as such and reported by `doctor` (D21).
  The upgrade rule: every v1.1 process on a store (server, TUI) is stopped before a v1.2
  feature is first used in it. No fence against a local v1.1 process is built. §4.7 says
  truthfully, from the code, what such a process can and cannot do to a schema 2 store, and
  the README carries the rule. `[ui] vim` in a local or user config is part of the same note.
* **M9C-2, sync.** (a) A v1.2 client states the highest schema it reads with every API
  request, and a v1.2 server whose store is schema 2 refuses a request that does not state
  at least 2, with a status and body that a v1.1 client reports as a plain error. (b) A push
  sends `noted.toml` first; if that push is stale the round ends there and the next round
  merges. A pull installs `noted.toml` first. (c) The receiver, server and client alike,
  refuses a document that needs schema 2 while its `noted.toml` says 1, and refuses a
  `noted.toml` that lowers the schema; restoring a parked config cannot lower it either.
  (d) Schema 2 content that reached a schema 1 store by hand is readable; `doctor` reports
  it, `doctor --fix` raises the schema (an explicit act), and sync refuses until then.
  (e) The raw-byte shortcuts of `merge3` stay; "never lower" is enforced where a
  `noted.toml` is installed.
* **M9C-3, merge.** `needs` merge as sets. A cycle that only the merge creates is kept: no
  conflict, nothing parked; it is reported and drawn like a hand-made one, and removing a
  need is always allowed. Additions to `board.columns` by two devices never conflict;
  the author writes the one rule for the list (additions and removals of both sides apply;
  an order changed on one side is taken; orders changed differently on both sides take the
  remote order and report `board.columns`).
* **M9C-4, validation.** Three classes, as the review proposes: unreadable bytes are errors
  everywhere; readable diagnostics (a dangling or self need, a cycle, a started waiting
  stage, two column labels) are never a reason to refuse a write or a transfer; a forbidden
  transition is refused by the op, which compares the old and the new stages by id. An item
  that already carries such damage can still be edited, and each kind of damage can be
  repaired on its own. The store's and the sync engine's validators get owners.
* **M9C-5, bulk operations.** Renaming or deleting a label and `board init` find their
  carriers by a fresh scan inside the transaction, checked by the batch's own hashes and the
  expected head; the form or the TUI carries the hash of `noted.toml` it showed. A mismatch
  writes nothing (items, config and logs unchanged) and is a stale result. The count shown
  for confirmation is information, not a precondition. A move relative to an anchor card is
  stale when the anchor or the columns changed.
* **M9C-6, M9C-7.** As proposed: Undo posts exactly the hash that the move returned, carried
  in the redirect; a workflow stage is addressed by its id, and a row without an id keeps
  its draft and is not retried by itself.
* **M9C-8, M9C-9.** As proposed. The order rule reads: after the skeleton no package adds a
  dependency, a module declaration, a route or a public signature; filling in bodies in a
  `lib.rs` or `mod.rs` is ordinary work. The one exception stays WP-116 (it removes
  `ratatui-textarea` from the manifests and the lockfile).
* **M9C-10.** One `labels` event per item whose labels changed, whichever op changed them
  (`update_item` included); a reorder that changes no label appends none; a bulk rename or
  delete appends one per carrier. "One file" becomes "one item and its event log".
* **M9C-11.** A move never changes a second item and never fails without a reason the user
  can act on; the author chooses between a stated refusal and the nearest place that can be
  represented, and gives the way out for tied ranks.
* **M9C-13.** From 100 columns the editor opens split, with the preview on. Below, it opens
  on the text. `F2` switches the preference where the split fits and the pane where it does
  not.
* **M9C-17.** The guarantee of a rename or delete covers the carriers that exist when it
  runs; what two offline devices produce is written down and tested, and no rename record
  is stored. A label definition may have no colour (drawn neutral).
* **M9C-23.** `app.js` is written as several files under `assets/js/` and served as the one
  `/static/app.js`, as the stylesheet is, so that the board and the item page have one owner
  each for their script. The `data-` hooks they share are fixed in §10.3 by the contract.
* **Sizes.** The review's table is taken: WP-101, 102, 106, 107, 108, 110, 111, 113, 117 and
  118 are split, with letter suffixes so that the numbers stay (`WP-101a` …). The skeleton
  declares the private modules that let two halves of one file run side by side
  (for example `ops/`). At most four packages run at once, as before.
* **Owner.** Nothing in the review needs the owner beyond Q9–Q13. The upgrade rule of M9C-1
  goes to the owner with Q10.

## 7. After the closure check (2026-12-16)

The closure check of revision `2f9578f` is the section "Closure check" of
[`../review/m9-contract.md`](../review/m9-contract.md): of `M9C-1` … `M9C-23`, 11 closed and
12 partly closed; new findings `M9C-24` … `M9C-37` (5 blockers, 7 major, 2 minor). The wave
arithmetic holds (39 packages, 14 waves, 47 pairs, no shared path). Every remainder in the
closure table and every new finding is fixed as the review proposes unless this section says
otherwise. The orchestrator's choices:

* **A new store stays schema 1 (changes §4.7, answers most of M9C-27).** `StoreConfig::new`
  and `Store::init` keep writing the v1.1 bytes: schema 1, no labels, no columns. The command
  `noted init` then sets the four default columns through `ops::set_columns`, which raises
  the schema like any other first use. One rule remains: a store is schema 2 exactly when
  schema 2 content was written into it. About thirty test files call `Store::init` and stay
  as they are; a v1.2 server over such a store requires no header, so the present headerless
  tests keep their meaning. Tests of the new refusals raise a store explicitly.
* **M9C-27, the rest.** The author goes through the present tests once more by search (the
  schema constant, the config key whitelists and live examples, key bindings per view, the
  fixture count, `info`), and §11 lists every present test that changes, with the package
  that changes it in its Owns and the wave that first needs it. The forbidden transition is
  tested with `set_stage` and `save_edited_item`; `update_item` with retained damage and
  label-only edits.
* **M9C-24, what a move carries.** A move states an intent: this card, into this column, at
  the top, at the end, or before or after that card. It carries what the user saw: the
  card's hash, the hash of `noted.toml` (the columns) and the anchor's id. It is stale when
  the card or `noted.toml` changed or the anchor is no longer in that column; a change to
  the anchor's text, or another card that arrived in the column, does not make it stale, and
  "before A" means before A where A now is. The rank is computed from the store as it is at
  the write, not from what the page showed: the op works from an index at the store's head
  and the batch checks that head and the neighbours it used; when the head moved, the caller
  takes the current index and plans again (a bounded number of times, not a result the user
  sees). No scan of the whole store per move. The form, the drop request, `/board/init`
  (the hash of `noted.toml`) and the TUI's `MoveCard` and `BoardInit` requests carry these
  values themselves; a handler or the worker never reads "the current hash" in their place.
  This replaces the sentence of §6 "stale when the anchor or the columns changed".
* **M9C-25, an inconsistent store.** One meaning: no doc needs a schema above the one in
  `noted.toml`, over all stored docs, not only changed ones. A client whose `noted.toml`
  states 1 checks all its docs before any transfer (from the index or the store's own
  records; say which, and the cost on 10,000 items). The other side is covered by the
  install rules: a pulled or cloned doc that needs schema 2 under a marker that states 1 is
  refused, with a message that names the server's store and `noted doctor --fix`; clone
  installs its marker and docs through the same rules; `check_info` checks only what `Info`
  states. A server does not scan per request. A key or table of v1.2 that is present and
  empty counts as schema 2 content, as v1.1's parsers count it; the writer never writes one.
* **M9C-26.** The page's `RenderCtx` (index, resources, the one budget) is passed to the
  stage section, and the timeline gets the label definitions.
* **M9C-28.** As proposed: the upgrade rule stays, no fence; §4.7 says that a retained v1.1
  server can replace `noted.toml` or a workflow with valid v1.1 bytes, and WP-119 covers it.
* **M9C-29.** `NoRank` names the neighbours that exist (either may be absent), and the
  message says which card to move later; a move still changes one item only.
* **M9C-30.** As proposed. A refused install retires its tentative step without losing a
  parked draft and without advancing base or cursor; dry-run projects the marker too.
* **M9C-34.** The phases are named as proposed. A mismatch with what the user was shown
  (the `noted.toml` hash) is `Stale` at once; a head that moved during planning is planned
  again up to a limit in `noted_core::limits`, then `Stale`. `doctor --fix` scans first and
  commits once, outside the visitor, and keeps its v1.1 repair of a derived `todo.state`.
* **M9C-35, tiers and second reviews.** As the reviewer recommends: WP-112, WP-114 and
  WP-111c get a second review; WP-108b is M; WP-110c is M and keeps its review of the served
  bytes; WP-115, WP-117a and WP-117b stay M, each with a named check of observed versions,
  destructive commands and retries.
* **Further splits.** WP-106b (transport and admission | interrupted pull, restore, clone),
  WP-109 (labels and board, M | stages, workflows and doctor, H with second review) and
  WP-116 (widget and preview | targets, saves, retries and the dependency removal, last).
* **M9C-37.** No Node in a Cargo build or in the default gates; the opt-in browser test and
  the shot tool run Node, and only `refresh.sh` runs npm. WP-110a looks at its pages with
  `shots.mjs` as it is on its base.
* **Firefox.** The automated browser test is Chromium only. Firefox and Safari are not run
  by any package; reports say so, and both are with the owner's check (Q13).
* **Where this ends.** The next check covers `M9C-24` … `M9C-37` and the remainders only.
  The contract is merged when no blocker and no major finding on the data path is left;
  what remains goes into the prompt of the package it concerns, whose tier H author may
  correct the contract (`AGENTS.md` rule 3).

## 8. The owner's answers to Q9–Q12 (2026-12-16)

Settled by the owner; they go into the contract with the second revision.

* **Q9, closed todos on the board.** Yes, they stay, in a lower half of their column: open
  cards on top, then a rule that folds ("Closed (N)"), and below it the closed cards. The
  orchestrator's reading of the details:
  * closed means done or cancelled, as on GitHub; a cancelled card carries its Cancelled
    badge. This replaces "cancelled todos are hidden and counted" (D28);
  * the lower half is folded when the page opens; it is a `<details>`, so it works without
    JavaScript, and the script may remember which columns are unfolded;
  * the closed half is ordered by when the card was closed, newest first (the author says
    from which stored value), not by rank; a rank is kept and not shown there;
  * a drop or "Move to" on a closed card changes its column only; it lands in the closed
    half of the target. A card that is reopened returns to the open half at its rank;
    nothing about a card's place is written when it is closed or reopened;
  * the limit of cards drawn per column holds for each half on its own;
  * the TUI's Board view shows the same two halves, the lower one folded behind a key.
* **Q10, v1.1 and schema 2.** No strong opinion; "a pragmatic migration process". So the
  rule stays as written (the first v1.2 feature raises the store to schema 2, v1.1 then
  refuses to open it, no fence against a running v1.1 process) and gets a procedure
  instead of machinery:
  * the README has "Upgrading from v1.1" in a few steps: install v1.2 on the server and
    restart it; install v1.2 on every device and close any open v1.1 TUI; sync each device
    once; then use the new features, starting with `noted board init` for the columns;
  * `noted doctor` states the store's schema in its first line, and the CLI command that
    raises a store to schema 2 says so once on standard error ("the store is now schema 2;
    noted 1.1 can no longer open it"). The CLI learns it by comparing the schema before and
    after its command; no op signature changes for this. The dashboard and the TUI say
    nothing extra.
* **Q11, languages.** The list must hold C and C++, CUDA, Python, Rust, Julia, JSON, YAML,
  TOML, Java, JavaScript, TypeScript and Lua. Against the 16 of §5.7 that adds **Java** and
  **Lua** (both are in two-face's set and usable with `fancy-regex`; the browser bundle
  takes `@codemirror/lang-java` and the `lua` legacy mode), which makes 18. **CUDA** has a
  grammar neither in two-face 0.5.3 nor in CodeMirror: `cuda`, `cu` and `cuh` are aliases
  of `cpp`, so CUDA sources are coloured as C++ and its own keywords as identifiers. The
  bundle's size and hash pins are what WP-101c measures, not the spike's numbers.
* **Q12, undo.** One step of undo for a board move, as specified.

## 9. After the second closure check (2026-12-16)

The reviewer's second check of the contract (`a33427b`; section "Second closure check" of
[`../review/m9-contract.md`](../review/m9-contract.md)) leaves no blocker. Of M9C-24 … 37,
9 are closed and 5 partly closed; of the twelve earlier remainders, 10 are closed. Four
major findings on the data path must be fixed in the contract before WP-101a (M9C-38 … 41);
eight more (M9C-42 … 49, one major off the data path, seven minor) may go to package prompts.
The orchestrator's choices:

* **M9C-38, repeated `needs`:** as proposed. Bytes that are copied (raw transfer, a save
  that changes nothing, the merge shortcuts) keep a repeated need and its diagnostic; every
  canonical writing of an item or workflow, a structural merge included, writes each `needs`
  sorted and without repeats. Two separate tests.
* **M9C-39, who is inconsistent after a refused pull:** as proposed. The server is named
  only on evidence (its marker and the fetched bytes disagree); otherwise the client checks
  its own store again and reports the local inconsistency or a concurrent change, without
  adopting the path or moving its cursor.
* **M9C-40, the parked draft:** as proposed. A refused install detaches the attempt (stage,
  receipt, checkpoint) and keeps a published park, or removes it only under the writer lock
  after verifying that the same draft is still live; recovery after a restart decides the
  same way.
* **M9C-41, what `noted init` writes:** this changes §7. `noted init` is `Store::init`
  (schema 1, the v1.1 bytes) followed by `ops::board_init` with the defaults: the four
  columns and their four label definitions, so that a new store and an upgraded store on
  which `noted board init` ran look the same, colours included. `ops::set_columns` is not
  what `init` calls. One byte result, stated once and tested once.
* **M9C-42 … 49:** the author writes the reviewer's sentences into the contract in the same
  round where they are plain text changes (who proves the three raise cases, the order of
  the closed half by `updated` then id, the two annotations of the code built ahead, the
  409 wording of the label route, the skeleton gates); the rest goes into the prompts of the
  packages named in the review.
* **End.** After this round the reviewer looks at the four data-path fixes only. If they
  hold, the contract is merged; no further full check.

## 10. Parent and child links in the stage graph; the motions review (2026-12-16)

**The owner's idea, confirmed on 2026-12-16 ("Mine: add it now"):** "the todo DAG should link
to parent/child tasks. I.e. if I'm the child of a parent, then there should be an arrow on
both's DAGs pointing to said parent/child (don't duplicate the DAG). So this way we get a DAG
of a DAG (so a DAG)..."

The orchestrator's reading, for the contract (D38); the author settles the details and lists
what stays open as Q14 with a default:

* **Display and navigation only.** The links are derived from the tree, as the index has it.
  Nothing is stored; no format, schema, merge, sync, op or lock changes; a link never makes a
  stage wait.
* **Which items.** The todo's direct parent, when that is a todo, and its direct children
  that are todos. A linked todo is one **link node**: its title (cut to fit), its work state
  and its progress; never its stages (no copy of the other graph).
* **One edge, drawn in both graphs, in one direction:** from the child to the parent (the
  child is a piece of the parent's work). In the child's graph the parent is a node after the
  last layer; in the parent's graph the children are nodes before the first layer. The number
  of drawn edges is bounded by the links, not by links times stages.
* **Bounds.** Link nodes count towards `GRAPH_MAX_NODES`; at most a fixed number of children
  are drawn (a new limit), then one "+N more" node that leads to the item's children.
* **Pure layout.** `graph::layout` stays a pure function without store or index: it is given
  what it needs about the links (whether there is a parent, how many children), and the front
  ends put titles and states on the nodes from the index they already hold.
* **When the graph shows.** Today the tracker is drawn when a stage has an effective need.
  Default for Q14: it is also drawn when the todo has a link.
* **Following a link.** Dashboard: the node is a plain link inside the `<svg>`, working
  without JavaScript. TUI: the node can be selected in the graph and Enter goes to the item.
  Both name the relation in text, not by position or colour alone.

**The review of WP-108b** (motions, `9fabbb3`, compared with nvim 0.13 over about 27,600
cases): no panic, no broken clamp, cost linear; "merge after the listed fixes" (M-1 … M-11).
Choices:

* M-1, M-2, M-3: fixed in `motion.rs` as vim does it (an exclusive motion that ends at column
  0; `dw` on the last word of a line does not join lines; an empty line is a stop for `w` and
  `b`).
  At the `t` in `head\ntail\n`, `dw` takes `tail` characterwise; `d2w` and `y2w`
  reach the final empty line and select the line `tail` linewise.
* M-4: `cw` is the grammar's (WP-108c). On a non-blank the current word's end counts as
  the first end even if the cursor is already on it. At `a` in `a b cc dd`, `cwX<Esc>`
  leaves `X b cc dd`, while `c2wX<Esc>` and `ceX<Esc>` leave `X cc dd` (Neovim 0.13).
  On a blank, use the ordinary counted `w` operator range.
* M-5: `iw` on blanks is the run of blanks; `aw` on blanks is the blanks and the next word;
  `aw` from blanks stops at an intervening empty line; without a next word or an empty-line
  stop it leaves both text and register unchanged. `aw` on a last word without following
  blanks takes the blanks before it; on an empty line both objects are `None`, which is a
  no-op. `ip` on a blank line is the run of blank lines. A blank
  line is an empty or whitespace-only line, as Markdown has it: a recorded difference from
  vim, which takes only empty lines.
* M-8: counts clamp (recorded). An operator with `j` or `k` that cannot move (`dj` on the
  last line, `dk` on the first) does nothing: the grammar's rule (WP-108c).
* M-7, M-9, M-10, M-11: kept and recorded (no forward search for `i(`; overlapping search
  matches count; the cell chosen inside a tab; `display_col` is linear in the line).
* A linewise range names its lines: `Range { from, to, lines: Option<(usize, usize)> }`
  replaces `linewise: bool` (with `Range::linewise()`), because the two byte forms of a
  linewise deletion at the end of the text cannot be told apart, and the register needs the
  lines.
* Widths are per character (`unicode-width` of each `char`), in `motion.rs` and in the editor
  widget alike (WP-116a), so that the wanted column does not drift.
