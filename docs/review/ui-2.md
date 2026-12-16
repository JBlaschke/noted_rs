# WP-88 — Front-end review after the M8 rework

Reviewed commit `b99f6f6` (WP-80 … WP-87 merged) on macOS against `DESIGN.md` §§2 (D14, D21,
D23–D26), 9, 10 and 11, the findings of `ui-rework.md` and the owner's goal: a dashboard that
looks like a ticket tracker with GitLab's structure, and a TUI that feels like Codex, Claude Code
or OpenCode. I ran the debug binary on fresh fixture copies. The dashboard was checked in
headless Chrome at 320, 390, 768 and 1280 px in light and dark, with touch emulation at phone
widths, with curl (no JavaScript) and with DevTools scripts. The TUI was checked in tmux at
120×40, 100×30, 80×24 and 50×20, with and without `NO_COLOR=1` and with `--ascii`. The
severities follow `ui.md`: **high** loses or misstates user work or state, **medium** interrupts
a workflow or misleads, **low** is a local layout, wording or consistency issue.

## Reproduction setup

```sh
cargo build -p noted --locked
noted="$PWD/target/debug/noted"
scratch=$(mktemp -d)
cp -R tests/fixtures/store-basic "$scratch/web"
"$noted" --store "$scratch/web" serve --bind 127.0.0.1:7811     # no password on loopback
node crates/noted-server/tests/shots.mjs http://127.0.0.1:7811 target/review-shots \
  'board-390|/board|390|1800|touch' 'board-1280|/board|1280|1100' 'board-1280d|/board|1280|1100|dark'
```

* Screenshots (not committed) are named `<page>-<width>[d].png` in `target/review-shots/`:
  pages `board`, `todos`, `todos-done`, `todos-all`, `tree`, `todo` (Lovelace), `maint`,
  `note`, `onb`, `edit`, `new`, `wfs`, `wf`, `search` and `sync`, at widths `320`, `390`, `390d`,
  `768`, `1280` and `1280d`. Also `signin-390` and `signin-1280d`, `live-draft-tick-390` and
  `stage-409-390`. The 320 and 390 shots use touch emulation.
* Sign-in page: a copy with one `[[users]]` entry in `.noted/server.toml`, the hash taken from
  `noted server hash-password` with a fake password.
* Sync page: `echo "" | noted clone http://127.0.0.1:7811 "$scratch/laptop"`, then the same
  title edited in both stores, `noted --store "$scratch/laptop" sync`, and
  `noted --store "$scratch/laptop" serve --bind 127.0.0.1:7812` (one parked conflict, pending
  changes).
* TUI: `tmux -L r new-session -d -s t -x 120 -y 40 "$noted --store $scratch/tui tui"`, then
  `tmux -L r send-keys` and `tmux -L r capture-pane -p` (`-e` to see the styles).
* Fixture ids: Lovelace `01M9SY6DNVZS8JAG15ZS5YMNRZ` (stage `p7m2xa` in progress), Johnson
  `01M7Q2QA2TPJ05ZW666J0EXH48` (done), Onboarding `01M6DPMPN23TA05G041K85P5Y0`, Storage quota
  `01M6PDACVJXRW5NF17ZW1HRZZ7`.
* Tests run: `cargo test -p noted-server --locked --test browser -- --ignored` **fails**
  (UI2-1); `cargo test -p noted --locked --test e2e_scenarios offline_tui_and_phone` passes.

## The findings of `ui-rework.md`

`ui-rework.md` numbers UX-1 … UX-17 and UX-20 … UX-25; there is no UX-18 or UX-19.

| Id | State | Evidence |
|---|---|---|
| UX-1 | closed | `/todos` is one row per todo with badge, progress, stage, due date, tags (`todos-1280`); no stage editor on the page. |
| UX-2 | closed | Tag and workflow are `<select>`s; sort reads "Due date", "Last change", "Tree order". |
| UX-3 | closed | `/board` has the four columns of D24, stacked `<details>` below 900 px (`board-390`). |
| UX-4 | closed | Stages are a compact checklist in the sidebar; the body is the first card (`maint-1280`). |
| UX-5 | closed | Parent in Attributes with progress; children and backlinks with badge and progress; inline "Add child note/todo". |
| UX-6 | partly | Badges and tag pills are in; "This todo:" keeps a colon, and at 390 px the breadcrumb still has a wide gap after "Tree" (UI2-6). |
| UX-7 | closed | "Archive link" only when `r.archive` is `None` (`item.rs:523`); the checkbox is 13 px inside a 44 px label. |
| UX-8 | closed | The Move `<select>` lists titles, no ULIDs (UI2-13 on what it still lacks). |
| UX-9 | closed | Tree rows carry kind, badge, progress, due date, tags and an action; see UI2-7 for the new problems. |
| UX-10 | closed | The sidebar tree is gone. |
| UX-11 | closed | 16-row body, Preview and Cancel, `type=date` (`edit-1280`). |
| UX-12 | closed | Workflow is a `<select>`, absent for a note (`/items/new?kind=note` has no `workflow` field); see UI2-11. |
| UX-13 | closed | `/workflows` is cards; no slug field, no "Open editor" (`wfs-1280`). |
| UX-14 | closed | Desktop navigation in the top bar, tab bar only on phones (`board-1280`, `board-390`). |
| UX-15 | closed | Cards, badges and status colours; 24 px with a fine pointer, 44 px with touch: no control under 44 px at 320 px touch on ten pages. |
| UX-16 | closed | No `Index::build` in `pages/`; pages take the index from `AppState`. |
| UX-17 | closed | `app.js` and `browser.mjs` select by `data-` hooks (`[data-stage-row]`, `[data-stages]`). |
| UX-20 | partly | The composer editor exists with undo, F2 and Ctrl-S, but a multi-line paste loses its line breaks (UI2-20). |
| UX-21 | closed | Header line, bold title, dim secondary text, `›` selection, no reversed rows. |
| UX-22 | closed | Tree rows are styled parts with state colours; see UI2-21 for the glyph. |
| UX-23 | closed | Regions with headings, blank lines between them, state glyphs on children and links; order differs (UI2-25). |
| UX-24 | partly | `noted:` → title and autolinks once are fixed; a URL in the narrow preview is still cut at `/` (UI2-27). |
| UX-25 | closed | Each view has its own hint row; a message takes its own line above it. |

## Dashboard

### UI2-1 — High — A live update after your own stage tick leaves the item header and attributes stale

**Where:** `crates/noted-server/assets/app.js`, `refreshItem`; the item page.

**Seen:** This is the known WP-84 failure, and `browser.mjs:356` still fails with it. When the
page is *protected* (a typed draft, an open `[data-protect-open]` `<details>` such as a stage's
"Options", or focus in a `[data-protect-focus]` form), a tick that the server acknowledged
replaces only `[data-item-actions]`, `[data-subtree-progress]`, `[data-stages] > p`, the stage
rows and the stage forms. My probe on a one-stage todo at 390 px:

| What was open | Header badge | "This todo" | Activity count | Last change |
|---|---|---|---|---|
| nothing | `● Done` ✓ | 1/1 ✓ | 3 ✓ | new ✓ |
| text typed into "Stage name" | `○ Not started` ✗ | 1/1 ✓ | 1 ✗ | old ✗ |
| a stage's "Options" open | `○ Not started` ✗ | 1/1 ✓ | 1 ✗ | old ✗ |

The page then says "stage saved — open forms kept their original versions" but the title area
contradicts the checklist (`live-draft-tick-390`). The title, the breadcrumb, the child and
linked items and the attributes are never refreshed on a protected page either. A change made
elsewhere while a page is protected updates nothing and says "changed elsewhere — reload to see
the current version". §10.3 allows that, but a phone user who keeps "Options" open never sees
the new state. Board and Todos were not affected: after an advance on the board, a second tab
moved the card at once.

**Expected:** §10.3: an acknowledged stage write refreshes what it changes without disturbing
open forms. The header badge follows "by the rule of the board" (§10.3), so it changes with the
stages.

**Reproduce:** `noted --store "$store" add --todo Probe`; open `/items/<id>` at 390 px; type
"x" into "Stage name"; tap the stage checkbox. Or run the browser test above.

**Fix:** In `pages/item.rs` mark the header badge and the attributes `<dl>` with a hook (for
example `data-item-state` and `data-item-values`), add the two names and the activity
`<summary>` to the `parts` list in `refreshItem`, and list the hooks in DESIGN §10.3.

### UI2-2 — Medium — A card and a todo row show the todo's progress twice

**Where:** `pages/todos.rs:269` (shared card and row), `board-1280`, `todos-1280`.

**Seen:** Lovelace's card has `▰ 1/4` under the title and again "This todo ▰ 1/4 · 1 child".
The row on `/todos` has the same pair. The second line is labelled "This todo" although §10.2
asks for "the number of children with their roll-up", that is, the subtree. A card for a todo
without children has no second line, so neighbouring cards have different shapes.

**Expected:** One own-progress bar; for a todo with children, "1 child · subtree 1/4" (the
roll-up) on the meta line, as GitLab shows "1 of 4 child items".

**Reproduce:** Open `/board` or `/todos`.

**Fix:** In `todos.rs` drop the "This todo" span from the card and row, and print the child
count with the subtree roll-up that the item page already shows as "This subtree" (or only
the count when it equals the own progress).

### UI2-3 — Medium — Buttons do not show their weight: "Cancel todo" and "Archive link" are primary

**Where:** `pages/todos.rs:163` (`button name="action" value="cancel"`), `pages/item.rs:525`.

**Seen:** "Cancel todo" is a filled blue button right under the filled "Add stage", in the
stages card (`todo-1280`, `maint-1280`). It ends the todo, yet it looks like the main action of
the page. "Archive link" is filled blue in every resource row.

**Expected:** §10.3 `btn` with `secondary`, `danger` and `small`; §10.2 puts "cancel or
reopen" in *attributes*, not under the stages.

**Reproduce:** Open `/items/01M9SY6DNVZS8JAG15ZS5YMNRZ` at 1280 px.

**Fix:** Give the cancel button `.btn.secondary` and move it into the attributes card in
`item.rs`; give "Archive link" `.btn.secondary.small`.

### UI2-4 — Medium — An item body shows a `noted:` autolink as the raw item id

**Where:** the Onboarding note, `onb-1280`; the Markdown renderer used by `item.rs`.

**Seen:** The body has `<noted:01M6PDA7KKGRYA73KWT64FVA0J>`; the page shows the link text
`noted:01M6PDA7KKGRYA73KWT64FVA0J`.

**Expected:** §10.2 "No page shows an item id as text"; §9 renders a `noted:` link as its
target's title. The TUI does: `→ Slurm account policy`.

**Reproduce:** Open `/items/01M6DPMPN23TA05G041K85P5Y0`.

**Fix:** In the body renderer, when an autolink's destination is `noted:<id>`, use the title
from the index as the link text (`missing` and the id when the item is gone, as in the TUI).

### UI2-5 — Low — Created and Last change are raw RFC 3339

**Where:** `pages/item.rs:629` (`dd { (item.created) }`).

**Seen:** `2026-12-01T15:00:00Z` in Attributes (`maint-1280`). The TUI item header does the
same (UI2-23).

**Expected:** A ticket tracker shows "1 Dec 2026, 15:00" or "3 days ago" with the exact time
in a tooltip.

**Fix:** A `layout::timestamp(ts)` helper that writes `<time datetime=…>` with the date and
time in words and the RFC 3339 value in `title`.

### UI2-6 — Medium — The item header on a phone: title above the breadcrumb, glyph pushed to the right

**Where:** `pages/item.rs` header, `assets/css/item.css`; `todo-390`, `todo-390d`.

**Seen:** The `<h1>` comes before the breadcrumb. At 390 px the breadcrumb wraps over three
lines, "Tree" is followed by a wide gap, and the `☑` kind glyph is pushed to the right edge
on a line of its own, apart from the badge and "Edit".

**Expected:** §10.2 "A header with the breadcrumb, the title, the kind, the state badge and
'Edit'", in that order. GitLab puts the breadcrumb on top and the title with its status pill
below it.

**Reproduce:** Open `/items/01M9SY6DNVZS8JAG15ZS5YMNRZ` at 390 px.

**Fix:** Put the breadcrumb `nav` before the `<h1>` in `item.rs`. Place the kind glyph, badge
and "Edit" in one flex row under the title in `item.css`, and let the breadcrumb wrap as
inline text (no `justify-content: space-between` on it).

### UI2-7 — Medium — Tree rows: an "Add child" button on every row, and phone rows that fall apart

**Where:** `pages/tree.rs:24`, `assets/css/tree.css` (`.tree-row > .btn { margin-left: auto }`);
`tree-1280`, `tree-320`.

**Seen:** Every row ends in an outlined "Add child" button, so the page is a column of
identical buttons. At 320 and 390 px a row breaks over three to five lines: the fold marker
`▼` lands on a line below the title, the badge, progress and tags each wrap, and the root
"Read the Slurm accounting chapter" is indented differently from the other roots.

**Expected:** A tree that reads like GitLab's file tree or group list: one line per item, the
action on hover or focus (D26 requires it to be reachable without hover, so: on the selected
row, or in a row menu).

**Reproduce:** Open `/tree` at 1280 and 320 px.

**Fix:** In `tree.rs` replace the per-row button with one "Add child" link in a row menu or
on the focused/open row. In `tree.css` keep the marker and title on the first line
(`flex-wrap: nowrap` for marker and ref) and wrap only the meta parts.

### UI2-8 — Medium — The stale-todo comparison shows internals, with and without JavaScript

**Where:** `pages/todos.rs` `submit_change` and its comparison (around line 440), used by
advance, stage status, stage edits and cancel/reopen.

**Seen:** A stale `POST /items/{id}/advance` answers 409 with `<h1>Todo</h1>`, "item changed",
"Submitted version: 0000…0000" (the raw hash), a visible text input labelled **next** that holds
`/board`, and "Apply to current version". A stale stage status with JavaScript shows the same
block in place (`stage-409-390`): the raw 64-digit hash, a text field labelled **status**
holding `blocked`, and a box whose left edge clips the first letter ("tem changed") and whose
"Options" links run off the right edge at 390 px. The stale *edit* page, in contrast, is clear
("item or tree changed since this form was opened", "Current version", "Submitted draft").

**Expected:** §10.2: a stale post "shows the todo as it is now with a fresh button"; §10.3:
statuses in words, never the stored identifier. No hash and no raw field should be visible.

**Reproduce:** With curl, take the csrf and cookie from `/board`, then
`curl -b jar -H 'Origin: http://127.0.0.1:7811' --data-urlencode csrf=… --data-urlencode hash=0000…
--data-urlencode next=/board http://127.0.0.1:7811/items/01M9SY6DNVZS8JAG15ZS5YMNRZ/advance`.

**Fix:** In `todos.rs` render the submitted fields (`next`, `status`, `action`) as hidden inputs
and describe them in words ("You set *Provision Slurm account* to ⊘ Blocked"), drop the
"Submitted version" line, title the block with the todo, and say "This todo changed since the
page was loaded". Give the comparison block the card padding in `item.css`.

### UI2-9 — Low — An invalid due date shows the parser's message

**Where:** `pages/item.rs` edit form (422).

**Seen:** `due=2026-13-45` gives a 422 that keeps all input (good) but the alert reads
"failed to parse two digit integer as month: parameter 'month' is not in the required range of
1..=12".

**Expected:** AGENTS.md: plain sentences for users, such as "due date: 2026-13-45 is not a
date (use YYYY-MM-DD)".

**Fix:** Map the `jiff` parse error to that sentence where `ItemForm.due` is parsed in `item.rs`.

### UI2-10 — Low — A card repeats its column's badge, and cards differ in shape

**Where:** `todos.rs` card; `board-1280`, `board-390`.

**Seen:** Each card starts with `☑` and the same badge as its column header, for example
"◐ In progress" inside the In progress column. At 390 px the Blocked card puts the badge and the
title on one line while the others stack them.

**Expected:** A board card in GitLab or Linear shows the title, labels and assignee; the column
says the state.

**Fix:** Omit the badge and kind glyph on the board card (keep them on `/todos`), and give
`.card` a fixed grid in `board.css`.

### UI2-11 — Low — "No workflow" creates a todo with the default workflow

**Where:** `pages/item.rs:712` (`workflow_select`).

**Seen:** The new-todo form offers "No workflow"; the todo is saved with `workflow = "simple"`
and a "Done" stage (`todo.default_workflow`, D6). The same form also shows a secondary "Update
kind options" button, and at 390 px "Cancel" wraps onto its own line (`new-390`).

**Expected:** The label says what happens.

**Fix:** Label the empty option "Default (Simple)", using the store's `default_workflow` name.

### UI2-12 — Low — Search snippets show raw Markdown (dashboard and TUI)

**Where:** `pages/search.rs`, `crates/noted-tui/src/views/search.rs`.

**Seen:** `/search?q=slurm` and the TUI show "Create the account with `` `sacctmgr` ``; see
`<https://slurm.schedmd.com/sacctmgr.html>`". The hit "Slurm account policy" has no snippet at
all.

**Fix:** Strip inline Markdown (code ticks, autolink brackets, link targets) from the snippet
text in `noted_core`'s snippet helper, or in both views.

### UI2-13 — Low — The Move list cannot show depth and offers the item itself

**Where:** `pages/item.rs:456`.

**Seen:** Options are indented with spaces, which browsers collapse inside `<option>`, so the
list is flat. Lovelace's own Move list offers Lovelace.

**Fix:** Indent with `"\u{2003}"` or a prefix such as `— `, and leave out the item and its
subtree.

### UI2-14 — Low — Smaller dashboard issues

* A failed sign-in clears the name field (`login.rs`); keep `value=(form.name)`.
* `/todos` at 1280 px: the advance button wraps to a second line on two rows, so the rows
  have different heights (`todos-1280`); give the button column `white-space: nowrap`.
* The Sync page's "Drop" discards a parked version without confirmation, and it has the same
  weight as "Restore locally" (`sync-1280`); use `.danger` and a `<details>` confirmation as
  for delete.
* `/login` on a loopback server without users redirects to `/tree`, while `/` and the nav
  start at the board.

## TUI

### UI2-20 — High — A multi-line paste into the editor loses its line breaks

**Where:** `crates/noted-tui/src/views/editor.rs:246` (`Msg::Paste` → `insert_str(text)`).

**Seen:** Pasting three lines with tmux's bracketed paste (`paste-buffer -p`, which sends
line breaks as CR, as xterm, iTerm2 and Terminal.app do) gives one line: "pasted line onepasted
line two  indented three". With LF line breaks (`paste-buffer -p -r`) the lines are kept.
`Ctrl-U` undid the joined paste in one step.

**Expected:** §9 Editor: "bracketed paste". A paste of a list or a code block keeps its lines.

**Reproduce:** In tmux, `e` on Lovelace, then `tmux load-buffer file.txt; tmux paste-buffer -p`.

**Fix:** In `editor.rs` (and in `prompt.paste`), normalise `\r\n` and lone `\r` to `\n` before
`insert_str`.

### UI2-21 — Medium — The todo kind glyph equals the "not started" glyph

**Where:** `crates/noted-tui/src/theme.rs` `kind()`; Tree.

**Seen:** `○ ○ Read the "Slurm accounting" chapter`, and with `--ascii` `[ ] [ ] Read …`. A
todo in progress reads `○ ◐`, which looks like two states.

**Expected:** §9 Rows: kind glyph, then state glyph. The two need different shapes; the
dashboard uses `☑` for the kind.

**Fix:** Use `☐`/`▢` or no kind glyph for a todo (its state glyph already marks it), and
`t` in ASCII.

### UI2-22 — Medium — TUI and dashboard disagree on a todo's state

**Where:** `theme.rs:222` (`todo(state, active, blocked)`); Tree, Todos.

**Seen:** After stages 1 and 2 of Lovelace are done and 3 and 4 not started, the dashboard
shows "◐ In progress" (board rule 3, "at least one of its stages is done or skipped") but the
TUI shows `○` in Tree and Todos. It was seen in the laptop-and-phone run below.

**Expected:** One rule on both front ends (§10.2 board rule, D24).

**Fix:** Use the same pure function as the board column (from `noted_core`, or move it there)
in `theme.todo`.

### UI2-23 — Medium — The Item header line hides its last fields and shows a raw timestamp

**Where:** `crates/noted-tui/src/views/item.rs` header.

**Seen:** At 120 columns: "open · Cluster operations / Onboarding / Onboard new user: A.
Lovelace · 2026-12-20 · #hpc #onboarding · new-user-acc…". The path repeats the title just
above it, so the workflow is cut and the last change never shows. When it shows (a note), it is
`2026-11-05T18:05:00Z`. The stage rows print the stored values `in_progress` and `not_started`.

**Expected:** §9: "the state, the path in the tree, the due date, the tags, the workflow and the
last change". Stored identifiers are not words for users (the dashboard rule of §10.3).

**Fix:** In `item.rs` drop the item's own title from the path and print the last change as a
short date. In the stage rows print "in progress", "not started" or nothing (the glyph says it).

### UI2-24 — Low — Tree progress does not form a column; Todos headers "Bar" and "Done"

**Where:** `views/tree.rs`, `views/todos.rs`.

**Seen:** At 100 and 120 columns each bar follows its title, so bars zig-zag; at 80 columns,
where titles are cut, they line up. The Todos header names its columns "Bar" and "Done" (the
column holds `1/4`).

**Fix:** Pad tree titles to the widest visible title (capped) before the bar. Head the two
Todos columns "Progress" (spanning bar and count), or leave the bar column without a heading.

### UI2-25 — Low — Item regions are out of the specified order

**Where:** `views/item.rs`.

**Seen:** Stages, Body, Resources, Links, Children (snapshot `item__todo.snap` and the running
program).

**Expected:** §9: "the regions Stages, Body, Children, Links and Resources".

**Fix:** Reorder the regions in `item.rs` and update the snapshots.

### UI2-26 — Low — "Overdue" depends on the clock's zone and the page

**Where:** `views/todos.rs:431` (UTC date), `pages/tree.rs:13` and `pages/item.rs:381,566`
(UTC), `pages/todos.rs:274` (`jiff::ZonedDateTime::now()`, the server's local zone); the CLI
`todo ls` has no overdue mark.

**Seen:** Between local midnight and UTC midnight, a todo due "today" is overdue on the board
and in the TUI but not yet on the item page, or the other way round in zones west of UTC.

**Expected:** A due date is a civil date; one "today" per front end, the user's local date.

**Fix:** One `today()` helper (local zone) used by `layout::due_date`'s callers and by the TUI
`Tick` handler.

### UI2-27 — Low — Smaller TUI issues

* In the narrow tree preview (80×24) the URL wraps over three lines as `https:/`,
  `/slurm.schedmd.com` and `/sacctmgr.html`, cut between the two slashes of `https://`
  (UX-24 part). Break a URL only before `/` after the host, or let it overflow and cut.
* The header reads "! 1 conflicts"; use "1 conflict".
* `Ctrl-U` in the search prompt inserts nothing and clears nothing; readline users expect it
  to clear the line.
* Sync view without a remote still lists `u sync · enter show · R restore`.
* A body heading keeps its `##` markers (bold, so §9 is met; Codex and Claude Code drop them).

## Behaviour

### UI2-30 — Medium — The seventh dashboard tab does not load

**Where:** `assets/app.js` (`EventSource('/events')`), plain HTTP/1.1.

**Seen:** Opening `/board` in seven tabs of one Chrome profile: tabs 1–6 load, tab 7 stays
blank (`document.readyState` of `about:blank`, no `<h1>`) after 2.5 s. Each tab holds one
`/events` stream, and Chrome allows six HTTP/1.1 connections per host. On a laptop with a few
item pages open, the next link appears to hang.

**Expected:** §11: the dashboard is used from a laptop and a phone at once; opening a page never
waits for others to close.

**Reproduce:** Run a seven-tab script, or open seven tabs by hand on `http://127.0.0.1:7811/board`.

**Fix:** In `app.js` close the `EventSource` on `visibilitychange` to hidden and reopen it (and
refresh once) when visible, or share one stream across tabs through a `BroadcastChannel` leader.

### What the behaviour checks confirmed

* Stale edit without JS: 409, the typed title and body kept, "Current version" with the other
  title, "Apply to current version". Stale stage without JS: 409 with both versions. With JS the
  stale stage shows the comparison in place on the first click (`stage-409-390`; its wording:
  UI2-8).
* Invalid date: 422 with all fields kept and "Submitted date: 2026-13-45" (wording: UI2-9).
* Preview writes nothing (the file's hash is unchanged). `next=https://evil.example/` → 400.
  Advance on a done todo → 422.
* The editor's stale save: the text stays, the border says "changed elsewhere", the message
  offers `ctrl-o`, and `Ctrl-O` writes a draft and prints its path. `Esc` with unsaved text asks
  Save / Discard / Keep editing, with Keep editing preselected. `Ctrl-C` with unsaved text quits
  and prints the draft path (§9). `E` with `$VISUAL` edited the file and the tree updated.
* Laptop and phone (§11): a clone at 100×30 in the TUI, a rename with `r`, a stage ticked
  through the dashboard form, then one `u`: the TUI shows the new title and 2/4, and the
  dashboard shows the new title. `offline_tui_and_phone_form_converge_after_one_u` passes.
* No page scrolls sideways at 320 px; all inputs are 16 px with touch; `NO_COLOR=1` sends no
  colour codes; `--ascii` draws only ASCII.
* The lead "`shots.mjs` fails while removing its profile" did not reproduce: every run in this
  review (the full page set, Sync, sign-in) ended without error.

## What is good

The rework did what `ui-rework.md` asked. The board, the Todos table and the two-column item page
now read like a tracker, with badges, pills and progress from one set of components; dark mode
and 320 px work on every page; and every form still works without JavaScript, including the
stale-save comparisons. The TUI's composer editor, prompts, palette and region layout give it
the calm, typographic look of the agent CLIs it was modelled on, and the editor's draft safety
(stale save, `Esc`, `Ctrl-C`) is complete.

## Fix first

1. UI2-1 — live refresh of the header and attributes (fails the browser test).
2. UI2-20 — CR in pasted text.
3. UI2-22 — one todo-state rule for TUI and dashboard.
4. UI2-4 — no item id in a rendered body.
5. UI2-3 — button weights; "Cancel todo" out of the stages card.
6. UI2-2 — one progress per card and row; the roll-up for children.
7. UI2-6 — breadcrumb before the title; header row on phones.
8. UI2-7 — tree rows: no per-row button, one-line phone rows.
9. UI2-8 — no hash and no `next` field on the stale advance page.
10. UI2-21 — distinct todo kind glyph.

## Closure check after WP-89

Commit checked: `8cd7a38` (merge of WP-89b on `wp/89-check`), debug build. Every row below
was reproduced in the running program: the dashboard through curl and headless Chrome
(DevTools, 390 px touch and 1280 px, light and dark), the TUI in tmux at 100×30, 80×24 and
50×20. `cargo test -p noted-server --test browser -- --ignored` passes.

| Id | Verdict | Evidence |
|---|---|---|
| UI2-1 | closed | Own tick on a probe todo at 390 px, with nothing open, with "x" in Stage name and with Options open: badge, Attributes State, "Activity · 3" and Last change update every time; the typed "x" stays, and adding it afterwards gives 409 with the file unchanged. A CLI change while Edit attributes and a stage note are open updates the header and keeps both drafts; their save gives 409, never an overwrite. Two tabs agree after a tick; without JS tick, attributes and advance work |
| UI2-2 | closed | One bar per card and row, plus "1 child · subtree 1/4" (`board-1280`, `todos-1280`) |
| UI2-3 | closed | "Cancel todo" is `.btn.secondary` in Attributes; "Archive link" is `.btn.secondary.small` |
| UI2-4 | closed | The body autolink renders as `<a href="/items/01M6PDA7KK…">Slurm account policy</a>` |
| UI2-5 | closed | `<time datetime="2026-12-01T15:00:00Z" …>1 Dec 2026, 15:00</time>` |
| UI2-6 | closed | Breadcrumb above the title; glyph, badge and Edit on one row at 390 and 1280 px |
| UI2-7 | partly | No per-row button, and "New note"/"New todo" sit in the header; at 320 px a row still spans 3–4 lines (title, badge and bar, date, tags), though the marker stays on the first line |
| UI2-8 | closed | Without JS, stale advance, stage status, rename and cancel/reopen show the todo title, "This todo changed since the page was loaded", "You set "Send welcome mail" to ⊘ Blocked" and hidden `hash`/`next`. Apply did exactly the submitted change; reusing the old hash gave 409 again. With JS the block fits 390 px (left 13, right 376) and Apply set exactly that stage to blocked |
| UI2-9 | closed | 422 "due date: 2026-13-45 is not a date (use YYYY-MM-DD)" |
| UI2-10 | closed | Cards have no badge and no kind glyph |
| UI2-11 | closed | The empty option reads "Default (Simple)" ("Update kind options" and the wrapped Cancel at 390 px remain; see below) |
| UI2-12 | partly | Snippets are plain text on both front ends ("Create the account with sacctmgr; see https://…"); the "Slurm account policy" hit still has no snippet on either, although its body says "One Slurm account per project." |
| UI2-13 | closed | Options are indented with "— "; Onboarding's list omits itself and its subtree; forged posts with `parent` = itself, a child and a grandchild get 422 "cannot move item … under itself or one of its descendants" |
| UI2-14 sign-in | closed | A wrong password keeps `value="tester"` and shows "incorrect name or password" |
| UI2-14 `/todos` | closed | Advance buttons stay on one line at 1280 px |
| UI2-14 Drop | closed | `/sync` on a clone with a parked conflict: "Restore locally" is secondary, `<summary>Drop` opens "Confirm: Drop" (`.btn.danger`) |
| UI2-14 `/login` | closed | `/login` on loopback without users → 303 `/board` |
| UI2-20 | closed | `paste-buffer -p` (CR) and `-p -r` (LF), and a CR LF buffer, keep their lines; a CR LF body saved with CR LF endings and LF bodies stay LF (`od -c` of the file); one `Ctrl-U` undoes a paste. In a line prompt the line breaks become spaces |
| UI2-21 | closed | One glyph per row: `▸ ◐ Onboard new user…`; `--ascii`: `[~]`, `[!]`, `[x]`, `[ ]` |
| UI2-22 | closed | The 6 fixture todos plus 8 made ones (one done, one skipped, one blocked, all done, cancelled, done+blocked, active+blocked, untouched) show the same state on `/todos?view=all` and in the TUI Todos "All" |
| UI2-23 | closed | "◐ in progress · Cluster operations / Onboarding · 2026-12-20 · #hpc #onboarding · new-user-account", then "2026-12-14 10:02"; the stage rows say "in progress", "not started" |
| UI2-24 | closed | Tree bars form one column at 100 and 80 columns; Todos headers "Title Progress Stage Due Tags" |
| UI2-25 | closed | Stages, Body, Children, Links, Resources; `Tab`/`Shift-Tab` reach each region at 100×30 and 50×20, stop at the ends, and keep the selected row on screen |
| UI2-26 | closed | At 00:19 UTC, a todo due 2026-12-15 is "· overdue" on Board, Todos, Tree and the item page with server `TZ=Asia/Tokyo` and Europe/London, and on none of them with `TZ=America/Los_Angeles`; the TUI paints the due date red under Tokyo and dim under Los Angeles |
| UI2-27 URL | partly | No longer cut between the slashes, but the URL fills the line and breaks inside the host: "sacctmgr; see https://slurm.sch" / "edmd.com/sacctmgr.html." (80×24 tree preview) |
| UI2-27 conflicts | closed | Header "! 1 conflict" after one parked conflict |
| UI2-27 `Ctrl-U` | deferred | As decided |
| UI2-27 sync hints | partly | Without a remote, Help omits sync and the footer no longer offers `u`, but the Sync view's footer still reads "enter show · R restore · esc back" under "No remote configured" |
| UI2-27 `##` | closed | "## A heading" renders as bold "A heading" |
| UI2-30 | closed | Eight tabs in one window load and the returning tab catches up (browser test). With `visibilitychange` driven in the page, the stream closes when hidden and on return the page refreshes, or, with a draft, shows "changed elsewhere" and keeps it. Seven visible windows: UI2-40 |

§11 laptop and phone, by hand: `noted clone` of the server, rename in the TUI with `r` ("↑ 1
pending"), a stage of the same todo ticked through the dashboard form (303), then one `u`:
"pulled 1, merged 1, pushed 1", the TUI shows the new title and 2/3, and the dashboard shows the
new title.

### UI2-40 — Low — Seven visible dashboard windows still block the seventh

**Where:** `assets/app.js` (`connect`/`disconnect` on `visibilitychange`).

**Seen:** `/board` in six visible windows of one Chrome profile loads (`!document.hidden`,
`complete`, `<h1>` Board). In a seventh visible window `Page.navigate` does not return within
10 s. Six open `/events` streams would explain this. Tabs behind others in one window are fine.

**Expected:** §11: opening a page never waits for others to close.

**Reproduce:** Headless Chrome over DevTools: seven `Target.createTarget {newWindow: true}` with
focus emulation, each navigated to `http://127.0.0.1:7811/board`.

**Smallest fix:** Share one stream between windows through a `BroadcastChannel` leader, or
close the stream of a window without focus after a short delay.

### UI2-41 — Low — "Apply" on a todo finished elsewhere shows a raw `next` field

**Where:** `pages/todos.rs` `submit_change` (non-409 branch, line 479).

**Seen:** A stale advance gives 409. If the todo has meanwhile become all done, "Apply to current
version" answers 422 "stage: no open stage", a visible text input labelled **next** holding
`/board`, and the Apply button again. Every other 422 of this page does the same (e.g. a
malformed hash shows a field labelled **action** holding `reopen`).

**Expected:** §10.3: no stored identifier or raw field visible; a sentence a user can act on.

**Reproduce:** `./post.sh … /items/01M7Q2QA2TPJ05ZW666J0EXH48/advance hash=<current> next=/board`
on K. Johnson (4/4).

**Smallest fix:** Always render the submitted fields hidden; for "no open stage" say "All
stages are already done" and offer only "Back to todo".

### UI2-42 — Medium — The item edit and move conflict pages show raw hashes

**Where:** `pages/item.rs:777`, `:781`, `:1055`, `:1182` (also `workflows.rs:292`).

**Seen:** A stale item edit shows "Current version" followed by the 64-digit hash and
"Submitted version: <hash>". A plain 422 (invalid date) shows the same "Current version" block
with the hash although nothing is stale. This was already there before WP-89; the todo
comparison (UI2-8) no longer does it.

**Expected:** §10.3, as UI2-8: no hash visible.

**Reproduce:** Open an item's Edit, change it with `noted todo set` elsewhere, save; or save
with `due=2026-13-45`.

**Smallest fix:** Drop the `p { (hash) }` and "Submitted version" lines; show "Current version"
only on 409.

### UI2-43 — Low — `noted todo ls` uses another state rule

**Where:** CLI `todo ls` (crate `noted`).

**Seen:** "S one-done" and "S one-skipped" (1/4) print `○`; the dashboard and the TUI show
◐ In progress.

**Expected:** D24, §10.2: one rule (`board_state`) on every front end.

**Reproduce:** `noted todo ls --view all` next to `/todos?view=all`.

**Smallest fix:** Take the glyph from `noted_core::index::todos::board_state`.

**Looks finished.** At 1280 px, in both themes, the board, Todos, item and maintenance pages
look finished, and so does the TUI at 100×30 and 50×20 (calm regions, aligned bars, one glyph
per row, footers that fit). At 390 px most pages work. Five things do not look finished:
(1) tree rows at 320–390 px spanning 3–4 lines (UI2-7);
(2) raw hashes on the item conflict page (UI2-42);
(3) the new-item form at 390 px, with a stray "Update kind options" button and "Cancel"
wrapping onto its own line;
(4) a todo with the default workflow reads "○ Not started · 0/1 Done" with a "✓ Done" button
on Board and Todos and "Done" in the TUI Stage column, so its stage name looks like a state;
(5) the Sync view footer without a remote (UI2-27).
