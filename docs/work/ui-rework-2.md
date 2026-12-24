# Rework 2: the design of M11

Written by WP-150 (tier H, documents only) on 2026-12-24 from `docs/work/ui-feedback-2.md`, the owner's
second round. It follows the form of `ui-rework-1.md`. The contract is D46 to D49 and the parts of
`DESIGN.md` marked "**Changed (M11)**"; the plan is `docs/PLAN.md` M11. The owner has seen none of this.

Every statement about present code was read in the code and carries `file:line` (lines of the tree
at `83e90c0`). I could not run anything (no `cargo`, no browser, no terminal), so what a page or a
frame *looks like* today is read from markup and styles, and the owner's report stands where I
could not see it. The look wanted is in the wireframes; each package looks at what it builds
(PLAN.md M11 "Look at it").

## 0. The owner's five points, and what each becomes

| Owner's point | Becomes | Where | Packages |
|---|---|---|---|
| Fix 2: a very big link (753 characters with a JSON query) cannot be added | An address with such characters is stored percent-encoded; no length limit is added; all three front ends | WP-151 (dispatched; §5) | WP-151 |
| Feature 2: the stage graph in the TUI's todo preview | The preview draws the graph whenever the todo has an edge to draw and the drawing fits the pane (else a list) | WP-152 (merged, `8b0cf49`; §5) | WP-152 |
| Fix 1: changing the parent is "janky"; mangled for long titles and deep nesting | A **tree browser**: nested lists with radios, search, the current place shown, a wider view as a page; in the TUI the same tree as an outline | §2, D46 | WP-154, WP-155 |
| Feature 3: an "ad-hoc workflow" in the todo editor | A **todo's own stages**: one page with the graph editor of the Workflows page, saved in one write by one new op; the CLI learns to add, rename, remove and move a todo's stages; the TUI keeps its Stages panel and gets the graph as a focus | §3, D47 | WP-153, WP-156, WP-160 |
| Feature 1: git repositories as a third kind of resource | A **repository resource**, by reference only: an address, an optional branch, tag or commit, an optional folder, an optional web address; `noted` never runs `git` and never contacts the address | §4, D48, D49 | WP-157a, WP-157b, WP-158, WP-159 |
| (the process) | The browser suite for the new pages, run by another model; the last look and the README | §7 | WP-161, WP-162 |

The decisions that the owner may overturn are questions Q30 to Q42 (§8), most important first, each
with the default that the plan builds. **Q30, Q31 and Q40 are asked with preview 1, and the
repositories are not built before the answers (§7).** The six that matter most:

1. **Q30** A repository resource is a reference. The owner has not answered what it is; this is the
   reading with the least that can go wrong (nothing is fetched, no credential is handled).
2. **Q31** The new keys join schema 2; there is no schema 3, and the rule is an order of upgrade that
   nothing fences: every `noted serve` and every syncing device runs an M11 build before the first
   repository is added. A build before M11 (the owner runs such previews and a `noted serve` of one
   today) stops sync at that item, in every round, until it is upgraded; nothing is lost (§4.7 (c)).
3. **Q32** A todo's stages are saved by one new op in one write. It lifts the M10 rule "no op is added",
   item by item (§6.2).
4. **Q33** A repository address that carries a password or a token is refused, not cleaned.
5. **Q42** A todo may start with no ready-made workflow: "Create and edit stages", `noted add --own-stages` and the
   TUI's chooser make a todo with no `workflow` key and one stage "Done", so its stage page does not say "Started
   from workflow 'Simple'". Default yes; it costs one field on `NewItem` and its front-end uses (§3.2).
6. **Q34** The words: "Stages" for a todo's own, "workflow" for the ready-made ones ("ready-made" is taste; the
   owner's word was "canned"); no tab, flag or route is renamed.

## 1. What stays

Everything in AGENTS.md "M10" "What stays" holds, and M11 repeats the ones that bite here: a stale
save keeps the typed text (409 and 422 draw the form again with `data-unsaved`); every write carries the
version its author saw (the item's `hash` for a move, a stage save and a resource edit; that the path is
absent for a create); the byte rules of the body codec travel with every field that moves beside
a text; front ends change the store only through `noted_core::ops`; every action works without a
script and a script adds only a gesture; the CSP; no new dependency; no Node in a Cargo build; the
CodeMirror bundle is not rebuilt; `js/core.js` and `window.noted` are frozen (B142-2 is pending and no
package relies on its outcome); a script finds markup only by `data-` hooks, and M11 declares each new
hook by name and meaning (§6.1); the desktop browser (1280 and 1920 px) and the big terminal (160×45,
120×40) first, the phone and 80×24 only keep working; the three fixture stores do not change; readable
damage never refuses a write (§4.2); prose is not wrapped at 76 characters.

What M11 lifts is listed once, item by item, in §6.2 and in `DESIGN.md` §3 "Changed (M11)".

## 2. A. Choosing a parent in a tree

### 2.1 What is there now

* **Item page.** The side column's Parent row shows the parent's title and two buttons, ↑ and ↓ (reorder
  among siblings, `Placement::Before/After`, `parent_row`, `pages/item.rs:740-785`). The Move pop-over holds
  `layout::picker("parent")`: radios in **one flat list in tree order**, each title prefixed by "— "
  once per level (at most 16), "Root" first, the item and its subtree left out, searchable by the
  picker's `data-pick-search` (`parent_entries` `pages/item.rs:612-631`, `parent_picker` `634-669`).
  A move posts `action=to`, `parent`, `hash` to `POST /items/{id}/move` and places the item last under
  the parent (`placement`, `pages/item.rs:1445-1448`; `save_move` `1491-1523`).
* **Editor page and new-item page.** A native `<select name="parent">` with the same flat list
  (`parent_select` `pages/item.rs:671-685`; `parent_choices` `pages/item_edit.rs:158`); the editor
  saves the parent with the rest in one `ops::save_edited_item`, which keeps the item's `position`
  when the parent does not change.
* **The 409 page of a move** draws `parent_select` too (`pages/item.rs:1558`).
* **TUI.** `m` in the Items view opens a flat prompt: "(root)" and then `"{title} ({id})"` in id order, the
  item's subtree left out, a literal case-insensitive filter, always `Placement::Last`
  (`views/items.rs:989-1003`; the filter is `widgets/prompt.rs:339`, tested by
  `architecture.rs:1521`). `J` and `K` reorder (`views/items.rs:1004-1021`).

What is wrong, in the owner's words "janky" and "mangled": a flat list does not show where an item
is, so a 300-item store is a 300-row list; dashes spend the narrow panel's width on depth, and a title
of 200 characters (the limit, `limits.rs:49`) wraps under them; nothing folds; the current place is
one ticked row somewhere in the list. The `<select>` on the editor page cannot wrap or search at all.

### 2.2 What the owner sees

The component is one function, `parent_tree`, drawn in four places: the Move pop-over of the item page
(1), the Parent field of the editor page's details column (2), the Parent field of the new-item page (3)
and a page of its own, "the wider view" (4).

**(1) Item page at 1280 px, side column (about 340 px), Move pop-over open.** Below 1280 px a
pop-over panel in the side column is in the flow, so the tree pushes the rows below it down. From 1280 px
the open panel is wider than the column (up to `min(30rem, 40vw)`) and lies over the main column at the
column's right edge, with the shadow and border of the M10 overlays; nothing of the main column moves.
(This is CSS anchor positioning inside an `@supports` rule in `parents.css`; a browser without it keeps the
panel in the column, in the flow.) The list scrolls inside the panel, never the page, so [Move] and [Cancel]
stay in view. "Now under" and "Chosen" are one line each, cut at the front, and "Chosen" is hidden while it equals "Now under"
(the drawing below shows both, as when a row other than the current one is ticked):

```
 Parent   Projects › Website › Launch      [↑] [↓] [Move…]
+------------------------------------------------------+
| Move under                                           |
| [ Find a parent…                      ]   3 of 240   |   hidden until the script runs
| Now under: Projects › Website › Launch               |
| Chosen:    Projects › Website › Blog                 |   updated by the script
| +--------------------------------------------------+ |
| | ( ) Top level                                    | |   the list scrolls: 20rem or 40 % of the
| | v ( ) Projects (12)                              | |   window high, whichever is less (22rem
| |   v ( ) Website (5)                              | |   from 1280 px)
| |     v ( ) Launch (2)                  now        | |
| |         ( ) Phase 2 and the long title that wra… | |   one line, cut with "…"
| |     > (o) Blog (3)                               | |   the ticked row is highlighted over
| |   > ( ) Admin tool (4)                           | |   its whole width
| | > ( ) Home (9)                                   | |
| |   (dim) Prepare the launch checklist  — this item| |   no radio, its subtree is not listed
| +--------------------------------------------------+ |
| Wider view                         [Cancel] [Move]   |
+------------------------------------------------------+
```

`v` and `>` are the native triangles of a `<details>` that has the row as its `<summary>`; `(o)` is the
checked radio. Rows:

* A row is: the triangle (a branch only; part of the first line, centred with the radio, about 1rem, a
  leaf keeps the same indent), the radio, a mark for a note or a todo (the one the Items view draws), the
  title (**one line in the three small places, cut with "…**; two lines at most in the wider view; the whole
  title in the `title` attribute), and, on the same line and right-aligned, the number of items below a
  closed branch and the word "now" (neither wraps). The ticked row and the hovered row are highlighted over
  the whole width of the list.
* Indentation is 14 px per level for the first six levels and none beyond. A row at depth seven or
  deeper carries a second small line, "in *parent title*" (one line, cut), so that the place is
  readable although the indentation stopped. This is server-made text, not a style trick.
* The branches on the path to the chosen row are open; the others are closed. The row of the current parent
  carries the word "now" (a word, not only a colour).
* "Now under" and "Chosen" are one line each and cut at the front, so that the end of the path stays in view;
  "Chosen" is hidden while it equals "Now under". Each ancestor in the path is cut at 28 characters and the
  last segment is not, and no more than the last four segments are shown, with "…" in front when ancestors
  are left out. The `title` of the text is the same last four segments with every title whole (none cut at 28
  characters), not the whole path: that keeps the line bounded for a chain of any depth.
* The item itself is listed dimmed at its place with the words "this item" and **no radio**; the
  items below it are not listed (a row says "and 5 below it"). Nothing that would make a cycle can be chosen.
* The list never has more than `limits::MAX_ITEM_ROWS` (2000) rows. The path to the current parent
  is always drawn; the rest fills up in tree order; when rows are left out the panel says what to do
  **by the page**, because only the item page has the wider view and the script's Find searches only the
  rows that were drawn: on the item page "Showing 2000 of 3154 items. Find the rest in the wider view."
  (the wider view's search answers from the whole index, bounded by the same number); on the editor page
  "Showing 2000 of 3154 items. Use the item page to move it under an item that is not listed."; on the
  new-item page "Showing 2000 of 3154 items. Create it, then use Move on its page to put it under an item
  that is not listed."
* **Lost items.** An item that is lost (its parent is gone, or it is in a parent cycle: `Index::lost`) is
  drawn after the roots under a dim row "Lost and found" (a heading: no radio, no triangle) with its subtree,
  at the depth of a root, and can be chosen as a parent like any other row; `parent_entries` lists them today
  (`pages/item.rs:616`) and the Items view draws them there (DESIGN §10.2 "Items"). The TUI outline takes the
  same rows from `Index::items` (`ItemRow::lost`).

**(2) Editor page, details column (about 300 px).** A row "Parent" with the parent's own title on at most
two lines (cut with "…", the path of "Chosen" in its `title`) and a `[Choose…]` pop-over button; the pop-over holds the same tree with the Find field,
without a "Wider view" link, on every draw of the page (the link would leave a page that can hold
unsaved text, and a 409 or 422 draws it again with `data-unsaved`; the editor guards leaving, `data-protect-open`,
but a second way out is not needed, and a page that cannot tell its state does not offer one); the move to a parent
that is not listed is the item page's. The field posts `parent` with the rest of the editor form, as the `<select>` did.

**(3) New-item page.** The same Parent field. The tree has no item to leave out and no "now"; the row of
the `parent` given in the address (`/items/new?parent=ID`) is chosen and its path open. No wider view, for the
reason of (2) and because the item does not exist yet.

**(4) The wider view, `GET /items/{id}/move`, 1280 px and 1920 px.** A page in the main column (about 900 and
1200 px wide) with the same markup. From 900 px it is two columns: the tree on the left (up to 64rem) and a
sticky panel on the right with "Moving TITLE", the Find form, "Now under", "Chosen" and "Move" and "Back to
item" (the tree is two lines per title at most, and the indent stops after six levels, so a title has room);
below 900 px it is one column. (1100 px was asked for as the edge; D39 allows no fourth breakpoint, and the
panel fits from 900 px.) The page is also
what a browser without a script uses to search: the field is a `GET` form (`?q=text`) and the server answers
with the matching rows and their ancestors, all open. A move posts to `POST /items/{id}/move` exactly as the
pop-over does.

### 2.3 Behaviour, state by state

| State | What the owner sees |
|---|---|
| Empty (no other item) | The tree has "Top level" and the dimmed item, and the sentence "There is no other item to move this under". Move is disabled. |
| One level, ten items | Nothing is folded; the path line is one segment. |
| Long titles | A row is one line cut with "…" (the whole title in `title=`; two lines in the wider view); "Now under" and "Chosen" are one line cut at the front, the last four segments of the path, each whole, in `title=`. At 1920 px in the wider view a title of 100 characters fits on one line. |
| Deep (7 levels or more) | The indent stops; the row has its "in …" line; the path line shows the place. |
| Many (over 2000) | The bound and the sentence of the page (above); on the item page the wider view searches the whole index, on the editor and new-item pages nothing does and the sentence says where to go. |
| Lost items | After the roots, under the dim row "Lost and found", each with its subtree, and choosable. |
| Current parent missing | The line says "Unavailable parent (ID)" (the text `item_edit.rs` already tests, `the_page_of_an_item_that_is_gone_shows_the_parent_the_draft_chose`), and no row says "now". |
| Search | Case-insensitive substring of the title. A row stays when it or a row below it matches; the ancestors of a match open; the rest is hidden; "n of N" counts the matches. An empty search restores the folds the owner had. "No item has that in its title" when nothing matches. Esc in the field clears it and does nothing else. |
| Stale (409) | The item changed after the page was drawn. The item page is drawn again with the pop-over open, `data-unsaved`, the chosen radio ticked and its path opened, the plain sentence, and the current version beside it (as now). The `hash` of the form is the one the author saw. |
| Refused (422) | A parent that is a descendant (only a made-up post reaches it) or that no longer exists: the pop-over stays open with the sentence; the choice stays ticked if the row is still offered, otherwise nothing is ticked and "Chosen" says so. Nothing is written. |
| Cancel | Restores only what the pop-over changed: the radio, the Find text and the folds. Nothing outside it. Esc and a click outside only close. |
| No script | All of it except the Find field, the "Chosen" line, the scroll to the chosen row and Cancel's restore; the native triangles, radios and Move work; the wider view's `?q=` replaces the Find field. |

### 2.4 Forms, routes, hooks

* `POST /items/{id}/move`: unchanged (`MoveForm`, `pages/item.rs:32-45`: `hash`, `action` = `to`, `up`, `down`,
  `parent`, `neighbour`). The radios are named `parent`; "Top level" has the value `""`, as the select did.
* `GET /items/{id}/move` (new): the wider view. Query `q`. 404 for an id that is not an item.
* New hooks (named, with meaning): `data-tree` (the root list of the tree), `data-tree-item` (a row, its
  value the item id), `data-tree-search` (the Find field; `hidden` until the script runs), `data-tree-count`
  (the "n of N" text), `data-tree-chosen` (the text of a path line, or of the editor's Parent value, that the
  script rewrites; value `title` on the editor's value), `data-tree-parent` (on a row below the top: the id of
  the row above it, which the script follows to build a path; added in the review round of WP-154). Gone: the value `parent` of
  `data-pick` (the picker component stays for labels and filters).
* Helper `pages::parent_tree::parent_tree(&ParentTree) -> Html`, pure given an `Index`:
  `ParentTree { index, name, chosen, exclude, query }`. It replaces `parent_picker`, `parent_select`
  and `parent_choices`.
* Files: `pages/parent_tree.rs` (new), `css/parents.css` and `js/parents.js` (new, with their lines in `ASSETS`
  and the two `concat!`), and the lines of `pages/item.rs` and `pages/item_edit.rs` that drew the old picker
  and select.

### 2.5 Reused, and new

Reused: the pop-over (`layout::pop`, panel in the flow in the side column and floating elsewhere; the tree's Move
panel is anchored over the main column from 1280 px by `parents.css`), `version_fields`,
the 409/422 redraw with `Typed::Parent` (`pages/item.rs:1510-1525`), the index's `children()`, `roots()`,
`ancestors()` (`index/mod.rs:224-247`), `MAX_ITEM_ROWS`. New: the tree markup, its styles, its script, one
page route, five hooks.

### 2.6 TUI

The Items view is already an outline, so the move prompt becomes that outline (WP-155; the file is
`views/items.rs`, in which WP-152 (merged, `8b0cf49`) changed the preview's lines).

```
 Move “Prepare the launch checklist for the autumn campaign” under
 Find: ▏
   Top level
 > Projects
     Website
       Launch                                   (now)
         Phase 2
     Admin tool
   Home
```

* The prompt stays a `PromptKind::Choice` (`widgets/prompt.rs:34-58`): the view builds one option string per
  row, and the prompt's own filter and keys act on it, so no declaration of the prompt changes. A row is the
  indent (two columns per level up to 12 columns, none beyond), the title cut at 60 characters with "…", and
  the marks. A row at depth seven or deeper ends with "  in PARENT" (the parent's title, cut at 24), the same
  rescue as the browser's second line. An id (` (01JF3Z)`, six characters) is added only to a row whose title
  another row shares.
* "Top level" is the first row. The current parent is selected when the prompt opens and ends with " (now)".
  The item and its subtree are not listed.
* Typing filters, as now: the prompt's literal, case-insensitive substring of the row as drawn
  (`matching`, `widgets/prompt.rs:339`; `architecture.rs:1521` tests it). The rows that match keep their
  indent, so the place stays readable; an ancestor that does not match is not shown. That the match reads the
  whole row, "in PARENT" included, is deliberate: typing a parent's name lists its deep children.
* Enter sends the same `OpRequest::Move` that carries the observed index and the item hash as now,
  `Placement::Last(parent)`. `J` and `K` still reorder. At 80×24 the rows are the same, narrower.
* Parity: the browser's Find, "Now under" and the wider view have their TUI form in the filter, the
  "(now)" mark and the fact that the list is the whole tree. The browser's script-only gestures are
  exempt. The path line is the browser's: a terminal row shows its place by its indent.

### 2.7 Rejected

* Keep the flat list and add width: the list is the problem, not its width.
* A lazy tree fetched with `fetch` from a JSON route: a route and a script for a case the in-memory
  index answers in one page, and the no-script case would need a second design.
* An ARIA `role="tree"` widget: it needs roving focus and key handling in a script; radios in nested lists
  give the same meaning natively and work without a script.
* A modal dialog: the merged pop-over rules say Esc and a click outside only close; a dialog is a
  component of its own.
* Drag and drop in the tree: the Items view has none and the owner asked for a browser, not for drag.
* A "position" choice (first, last, before, after) inside the browser: the ↑ and ↓ buttons exist; Q39.

## 3. B. A todo's own stages

### 3.1 What is there now

* A todo owns its stages. `[[todo.stages]]` is in its file; `create_item` copies a workflow's stages
  into it (`Workflow::instantiate`, `workflow.rs:113`: fresh ids, `not_started`, needs mapped) and keeps the
  slug as `todo.workflow`, which is only the origin (`todo.rs`, `ops.rs:818-842`). Later changes of the
  workflow do not reach existing todos. The slug is also what the Board's and the Items view's
  `workflow` filter reads (`pages/board.rs:229`, `pages/items.rs:306`), so it must keep meaning "started from".
* A todo's stages are edited **one at a time**: the item page's stage forms (`stages::stage_controls`,
  `pages/stages.rs:87`: add, rename, needs, up, down, remove) post to `POST /items/{id}/stages`
  (`app.rs:421`) and reach `ops::edit_stages`, which makes one `StagesEdit` per call
  (`ops/stages.rs`, `ops.rs:101-137`); the TUI's Item view does the same with prompts
  (`views/item.rs:1112-1213`, `OpRequest::EditStages`).
* **The CLI cannot add, rename, remove or move a todo's stage.** `noted todo` has `ls`, `set`, `tick`, `cancel`,
  `reopen`, `needs` and `note` (`cli.rs:400-460`); `noted workflow stage` has `add`, `rename`, `mv`, `rm` but for
  a workflow file. This is a parity gap that D43 did not list (G7, §6.4).
* The graph editor exists for workflows only: `pages/workflows.rs` (one form, one `hash`, the draft drawn by
  the server on `POST /workflows/{slug}/preview`, `ops::save_workflow`), `js/dag.js` (binds the form's
  `stage_key`, `stage_name`, `need` fields and `[data-dag]`, posts the preview to
  `form.getAttribute('action') + '/preview'`, `dag.js:363`) and the TUI's `views/workflows.rs`.
* The stage lock checks a **status change** against waiting (`graph.rs:320-323`); a change of needs is refused
  only for an unknown stage, too many needs (`MAX_STAGE_NEEDS` 32) and a cycle (`graph.rs:329-361`); the last
  stage cannot go (`OpError::LastStage`, D6). Removing a stage drops the needs that name it
  (`clear_removed_stage_needs`, `ops.rs:404`). A stage event is written only for a status change
  (`ops.rs:560`, `editor_events` `947-976`): a removal or a re-link writes none.

### 3.2 What the owner sees

**The words (Q34).** The page, the buttons and the sentences say **Stages** for a todo's own list and
**workflow** for the ready-made lists in the Workflows tab (the owner suggested "canned workflows" and was unsure
about the name, `ui-feedback-2.md:14-16`; "ready-made" is chosen for no reason but taste, and "canned" is a change
of strings; the Workflows page's lead sentence says what they are). Nothing is renamed in the tab, `--workflow`, the routes
or the files.

**Three ways in.** (a) The item page's Stages section gets a header line and a button:

```
 Stages    Started from workflow “Bugfix”                          [Edit stages]
 [graph, as today]
 1 Reproduce   done          …the per-stage forms of M10, unchanged…
```

(b) The editor page's details column, for a todo, gets a row "Stages — 4 stages [Edit stages]" that is a
link to the stage page. (c) The new-item page, for a todo, has two buttons, "Create" and "Create and edit
stages"; the second posts `then=stages` and the server redirects to the stage page of the new todo. The workflow
select stays and gets a last choice, **"None, my own stages"** (value `-`, which is no slug): the todo then has **no
`workflow` key** and one stage, "Done", from the constant `Workflow::simple()` (`workflow.rs:98`) and not from
`todo.default_workflow`, which a store can name anything (it is "simple" with one stage "Done" only in a store that
`Store::init` made, `config.rs:177`). Every todo still has a stage (D6). The stage page of such a todo says "These
stages belong to this todo." and never "Started from workflow 'Simple'"; a todo made from a ready-made workflow keeps
the slug as its origin. This is **Q42**, default yes. What it costs: one field, `NewItem::own_stages` (default
`false`; refused together with `workflow: Some`), one branch of `create_item`, the flag `--own-stages` of
`noted add`, one select option in the browser (`new_item()` maps `-`), one entry in each of the TUI's two workflow
choosers, and three literals of `NewItem` that gain `..Default::default()` (two in tests, one in the editor page's `new_item()`; all
WP-153's, and WP-156 replaces the last by its field). No format, no schema and no sync
change: `todo.workflow` is optional in v1.1 as well. The alternative (every todo starts from the default workflow
and says so) is today's behaviour and costs nothing.

**The stage page, `GET /items/{id}/workflow`, 1280 px:**

```
 Stages of “Ship the autumn release”                                         [Back to item]
 Started from workflow “Bugfix”. These stages belong to this todo; the workflow is not changed.

 +---------- the graph, live ----------+   +----------------- the stages -------------------+
 |  (Reproduce)--(Fix)--(Review)        |   | 1  [Reproduce         ]   done          [^][v][x]|
 |       \--------------(Deploy)        |   |     Needs  ( options ▾ )                       |
 |                                      |   | 2  [Fix               ]   in progress   [^][v][x]|
 +--------------------------------------+   |     Needs  ( Reproduce ✓ ▾ )                   |
 What saving does                           | …                                              |
  - “Review” is dropped, with its status     |                              [Add stage]       |
    (not started).                           +------------------------------------------------+
  - “Deploy” is done but needs “Fix”,
    which is not done.
 [ ] Drop “Review”, which has a note          (only when something with a status or a note goes)
 [Save stages]   [Cancel]
```

* It is the workflow editor of M10 (D42) for one todo: one form, one `hash` (the item's), the graph drawn by the
  server from the draft, direct editing and the options by `js/dag.js` unchanged (it finds the form by
  `form[data-draft]`, the graph by `[data-dag]`, and posts the preview to the form's action plus `/preview`, which
  is `/items/{id}/workflow/preview` here). A node shows the stage's **status** as the item page's graph does.
  The status is read-only here: it is changed on the item page, where the stage lock explains a refusal.
* No description editor. The workflow page has one because a workflow has descriptions; a todo's stage has a
  note, and it stays on the item page (one place edits each value).
* "What saving does" is computed from the draft against the stored todo, by the preview and, without a script,
  by every redraw: stages that go with a status other than `not_started` or with a note; stages that are
  done or in progress and now need an unfinished one (allowed, as `edit_stages` allows it today; shown so the
  owner sees it). When a stage with history goes, the form carries a checkbox `drop` that must be ticked
  (native `required` while it is shown; the server refuses a save without it with 422).

**What happens to history (the contract).** A stage that the draft keeps (same `stage_id`) keeps its status,
its note and its time; its name and needs are the draft's. A stage that the draft adds is `not_started`, no note,
a fresh id. A stage that the draft leaves out is removed with its status and note; the log keeps the earlier
`stage` events (they name the stage by id), and no `stage` event is written for the removal. The order is the draft's.
The todo's `state` is derived as always, and the log gets what every stage op gets through `change()`
(`ops.rs:516-529`): a `state` event when the derived state changes (a draft that removes the last unfinished stage
writes `state open→done`; one that adds a stage to a done todo writes `state done→open`), in the same batch as the
item, and no `labels` event (the shared write path writes one only when the label set changed, and a stage op does
not touch labels). `todo.workflow` is not touched (Q34's "Started from").

**Stale (409) and the three-way rule.** The form carries `was`, one hidden field per stage id that was drawn
(the pattern of the Labels form's `was`). A save that finds another hash is 409: the stage page is drawn again
with the draft (cards, names, needs, order), the **current** status of every kept stage, the current `hash`
beside the draft, `data-unsaved` and the sentence "This todo changed after you opened this page. Your draft is
shown with those changes; check it and save again". Stages in the item now but not in `was` (added elsewhere)
are put back into the draft as cards marked "added elsewhere", so saving cannot drop what the author never
saw; stages in `was` but no longer in the item (removed elsewhere) are left out of the draft and named in the
sentence. 422: the op's refusals in plain sentences ("a stage cannot need itself or a stage that needs it:
Fix, Review", "a todo keeps at least one stage", "a stage name is empty") with the draft kept. Nothing is written.

**No script.** The page is one form like the workflow editor without a script: the actions (add, up, down,
remove, needs) post the form and the server draws it again with what was typed; Save is the last button.

**CLI** (WP-153): `noted todo stage add REF NAME [--after STAGE]`, `rename REF STAGE NAME`, `mv REF STAGE TO`,
`rm REF STAGE`, each one `edit_stages` call with the item hash read at the start (the CLI is one-shot, and each
step is valid by itself); the stage is "its id, its 1-based number or a unique prefix of its name" as
`noted todo set` takes it; `needs` and `note` exist.

**TUI** (WP-160): the Item view's Stages panel is the editor and keeps its prompts, each one request with the item
hash. What it gets is the **graph as a focus**: Tab moves the panel's focus between the list and the graph
(as the Workflows view moves between its panes), the arrow keys and `hjkl` walk to the nearest node along the
edges (`graph_step` of `views/workflows.rs`, moved to `widgets/graph.rs`), and the list's keys (add after,
rename, remove with its confirmation, needs picker, move) apply to the focused node. The graph is drawn by the
rule that WP-152 merged for the preview (`DESIGN.md` §9 "Items"): whenever the todo has an edge to draw (a `needs`
that names a stage of the todo, or a tracker link) and the drawing fits the pane's width; the Item view already
draws it so (`views/item.rs:1460-1500`), WP-160 changes no drawing rule, and where no graph is drawn there is no
graph focus. The browser's one-write draft and live preview are exempt (D43's "live previews");
each TUI edit is complete and valid, so there is no half-saved graph to fear there.

### 3.3 The op, and why it is one

`ops::replace_stages(store, id, drafts: Vec<StageDraft>, expect, actor) -> Result<Option<Change>, OpError>`
(`DESIGN.md` §5.4). A `StageDraft` is `{ key, id: Option<String>, name, needs: Vec<String> }`: `key` is any
string unique in the list (the form's `stage_key`: the stage's id for a kept stage, `new-N` for a new one),
`needs` are keys. Rules, in this order: `expect` is checked as for every item write; a draft with an `id` must
name a stage of the item (else `OpError::UnknownStage`); names are checked as `StagesEdit::Add` checks them;
needs are mapped to ids (an unknown key is `Invalid`); an empty list is `LastStage`; the new stage list goes
through the shared write path with `check_stages` and so `graph::check_change(Some(old), new)`
(`ops.rs:433`) refuses a cycle, too many needs, and (through the lock) nothing else, because no status
changes; an unchanged result writes nothing (`Ok(None)`).

**Why not many `edit_stages` calls.** Every step is valid alone, so no sequence is *forbidden*. The reasons are
three: (1) a stale or failing step in the middle leaves the first k of n steps written, on this device and then
on every other through sync, and the owner's draft is then neither saved nor unsaved; one write is one version
check; (2) each step is a write batch, a journal entry, a sync change and a live refresh of every open page, n
of them for one gesture; (3) turning a draft into steps is a second implementation of what the op already
knows (add before remove when the only stage is replaced; needs of a removed stage; order), and a page is the
wrong place for it. The TUI and the CLI keep `edit_stages` because each of their edits is one gesture.

### 3.4 Rejected

* The graph editor inside the editor page's body form: two editors under one `hash` stale each other, and
  folding the stages into `save_edited_item` makes the shared write path carry the stage graph.
* A mode of the Workflows page (`/workflows/own?item=…`): two hashes in one form.
* Editing a status here, or a note: one place for each.
* A zero-stage todo for "no ready-made workflow": D6. (A todo with one stage and no `workflow` key is Q42.)
* Rewriting `todo.workflow` to `None` when the stages diverge: the Board and Items filters read it, and a
  comparison with the workflow's current stages would have to be computed on every read; "started from" is
  the honest word.
* "Save these stages as a workflow": not in M11 (Q37). The pieces exist (`ops::save_workflow`); it is a
  small package when the owner asks.

## 4. C. Git repositories as resources

### 4.1 What is there now

A resource is a link or a file, told apart by `file.is_some()` (`item.rs:60-77`, `Resource`; `url` is empty for
a file). The same test is written out at: `pages/item.rs:975-997, 1078`, `pages/activity.rs:151` (the label of a
resource falls back to `r.url`), `render.rs:40`, `noted-tui/src/views/item.rs:1002, 1036, 1050, 1076,
1675-1678, 2073`, `views/items.rs:1066-1076` (`links()` offers `Effect::OpenUrl(r.url)` for every
resource), `views/editor.rs:218`, `worker.rs:687` (archive uses `link.url`), `crates/noted/src/cmd/items.rs:169,
219` (`show` prints "link" for every resource without a file), `cmd/archive.rs:14` (skips files) and
`merge/item.rs:196-261`. A third kind would be silently shown as a link with an empty address at each of these
unless the kind is one `match`: that is the first rule of the design (D48), `Resource::kind() -> ResourceKind`.

### 4.2 What the owner sees

**Browser, item page, Resources section at 1280 px:**

```
 Resources                                    [Add link] [Attach file] [Add repository]
 +----------------------------------------------------------------------------------+
 | Repository   noted_rs · example.org                                              |
 | git@example.org:team/noted_rs.git                              [Copy] [Open]     |
 | branch main · folder docs/                                                       |
 | git clone -- 'git@example.org:team/noted_rs.git' 'noted_rs'                      |
 |   && git -C 'noted_rs' checkout 'main' --                                        |
 | The design lives here.                                          [Edit] [Delete]  |
 +----------------------------------------------------------------------------------+
```

* The name is the title, else DIR (`directory()`, below), then the host.
* "Copy" copies the clone command (a gesture of the script; without it the command is in a `<code>` element
  that can be selected). "Open" appears when there is something to open (below). The note is edited as a link's.
* "Add repository" is a pop-over beside "Add link" and "Attach file": Address (required), Title, Branch, tag
  or commit, Folder in the repository, and under "More" Web address. Its Cancel restores only its fields.
  The same fields are in "Edit".
* No other page of the browser lists resources (the Items peek, `pages/items.rs:586-612`, shows the body and the
  stages only), so no other page changes.

**The clone command** is one pure function in the core, `Repository::clone_command()`, so that the page, the TUI
and the CLI show the same text. DIR is derived once (`Repository::directory()`): from the path of the address take
off the trailing `/`, take off one `.git`, and DIR is the text after the last `/`; it is none when that is empty,
`.` or `..` (`https://host/a/repo.git` and `git@host:group/repo` give `repo`, `https://host/a/repo/.git` gives none).
The command is `git clone -- ADDRESS DIR` and, when there is a branch, tag or commit, ` && git -C DIR checkout REF --`
(the closing `--` makes a REF that is no revision fail with "invalid reference" instead of being read as a path); with
no DIR it is `git clone -- ADDRESS` alone, and with a ref and no DIR there is no command, because the `checkout` could
not be placed. **Each of ADDRESS, DIR and REF is always in single quotes**, with an inner `'` written `'\''` (POSIX
quoting, read alike by sh, bash, zsh and fish; always, because a bare word that starts with `=` (zsh) or `~` is expanded; a
`'` is not refused by the checks, so this is what makes it harmless). A folder is shown beside the command, not in it.
The function returns `Option<String>`: **`None` when the stored address or reference fails its check, and when a
reference is stored and DIR is none** (the front ends then say "no clone command: the address names no folder to check
out in", not "fails its check"). Reading is
tolerant, so a hand-edited or merged `git = "--upload-pack=touch x"` is stored, and quoting does not make it safe (it
is still one option of `git clone`); the front ends then show the address as text with "this address fails its
check" and the reason, and no Copy (`DESIGN.md` §5.4). `open_url()` skips a web address that fails its check, so a
`javascript:…` is never an `href`.

**Open.** `Repository::open_url()` is the web address when one is stored, else the address itself when it is an
`http` or `https` one, else none. No list of hosts is kept and nothing is derived from a host name (Q38); an
`ssh` or scp-like address has no Open until the owner types a web address.

**TUI at 160×45 and 120×40.** In the Item view's Resources panel a repository is one row and a second line:

```
 Resources
 > repo  noted_rs · example.org            main  docs/
         git@example.org:team/noted_rs.git
         git clone -- 'git@example.org:team/noted_rs.git' 'noted_rs' && git -C 'noted_rs' checkout 'main' --
   link  Slurm sacctmgr manual             slurm.schedmd.com
   file  design.pdf                        1.2 MB
```

Keys (WP-159 takes the free letters and lists them in §9): add a repository (proposed `g`), edit `r`, note `e`,
remove `d`, open `o` (only when `open_url()` has something), no archive and no save-a-copy `x`/`s`. Each carries the
item hash; the request is `OpRequest::AddRepository`, and `EditResource` takes the repository fields. The command is
drawn in the panel for selecting with the terminal; the TUI puts nothing on the clipboard (Q41). The Items view's
preview's `links()` (`views/items.rs:1061`) lists a repository that has an `open_url()` as a row that opens it; one
with none is only in the Item view's panel, because that list is a list of things to open.

**CLI.** `noted repo ITEM ADDRESS [--ref REF] [--folder DIR] [--web URL] [--title TITLE]` adds one and prints its
id; `noted show` prints `RID repo TITLE ADDRESS [ref REF] [folder DIR]` and the command on the next line; `noted
unlink` removes any kind; `noted archive` skips repositories (as it skips files); `noted show --json` carries
the four keys as they are stored. There is no edit command, as for links; `noted edit` edits the file.

### 4.3 The stored form

`[[resources]]` gets four optional keys, flat (a prefix keeps them apart from a future `path` or `ref` of
another kind):

| Key | Meaning |
|---|---|
| `git` | The address that `git clone` takes. A resource has exactly **one** of `url`, `file`, `git`. |
| `git_ref` | A branch, a tag or a commit. Optional. |
| `git_path` | A folder inside the repository, relative, `/`-separated. Optional. |
| `git_web` | An `http(s)` address to open, as a link's `url`. Optional. |

`url` is empty and not written for a repository, as for a file (`item.rs:413`). The serializer writes `git`,
`git_ref`, `git_path`, `git_web` right after `file` and before `title`. Unknown keys still go to `extra`.

It is schema 2 content (D48, Q31): `Item::needs_schema_2` is true for a resource with `git`, the byte
pre-filter of `store::required_schema` (`store/mod.rs:870`, today `needs`, `file`, `"""`, `'''`, `\`) learns the
bytes `git`, and every op that writes one into a schema 1 store raises `noted.toml` in the same batch
(`ops::schema::raise`). A v1.1 binary refuses the store at open as D44 says. A build before M11, which the owner
may well run (a preview of `noted serve` over schema 2 stores today), reads the item as unreadable (first class of
damage): `url` is missing. A server of such a build answers a client's PUT of the item 422 with the parse error;
`noted-sync` turns a 422 into the error of the whole round (`engine.rs`, `push`), so the later items and every events
document stay behind and the next round stops at the same item, until the server is upgraded or the repository is
removed again; a client of such a build refuses the item in its pull, which runs first. Nothing is lost. The rule is
therefore an order of upgrade (every `noted serve` and every syncing device runs an M11 build before the first
repository is added), written as the README's procedure and repeated in the message that hands over the first
preview that can add one (preview 2, §7); §4.7 "Git resources" (c) has the detail and WP-157a tests it with a remote that answers
422.

Reading is tolerant (D21): a `git` that is not a string is unreadable like a `url` that is not. **The check of an
address is not in `Item::validate`.** Every problem of `validate` is of the first class and refuses every write,
receive and push of the item (`store/mod.rs`, `validate_mutation`; `engine.rs`, `validate`): that is why a stored
`url` that is not `http(s)` blocks every write of its item today (`item.rs:296-306`), and a repository must not
behave so. `validate` reports exactly three problems of a repository (two or more of the three kinds, a part with
no `git`, an `archive` on a repository). `check_address`, `check_ref`, `check_folder` and `check_web` live in
`repository.rs`; the ops call them on the parts they write; a stored failure is a diagnostic of the second class
that `noted doctor` lists and the pages show as text ("this address fails its check", no Copy, no Open), and it never
refuses a write or a transfer: such an item can have its title edited and is written back byte for byte (§4.2
rule 4 of `DESIGN.md`; WP-157a tests the format side, WP-157b the ops).

**Merge.** `same_resource` compares the four keys and `merge_resource` merges each as an optional scalar
(`merge/item.rs:196-261`): both sides changing one the same way is not a conflict, differently is. A result with
two of `url`, `file`, `git` or none is unmergeable and both copies are kept, as D44 (d) says for `file`.

### 4.4 The address (D49)

A repository's address passes `repository::check_address`:

* Forms: `https://`, `http://`, `ssh://`, `git://` with `[user@]host[:port]/path`, or the scp-like
  `[user@]host:path`. Nothing else: no local path, no `file://`, no `ext::`/`fd::` helper (an scp-like path may
  not start with `:`), no scheme that `git` would hand to a program, and not `git+ssh://` or `ssh+git://`
  (git reads them as `ssh://`; the sentence says to write `ssh://`). In the scp-like form a host of one character
  is refused, because git on Windows reads `C:path` as a path on a drive. A host in square brackets (IPv6) is
  accepted in every form (`ssh://[::1]/path`, `[::1]:path`).
* The whole string has no whitespace or control character, no `\ < > " ` { } | ^ # ?` (a `#` or `?` gets the
  sentence "put the branch in the Branch field"), does not start with `-` (an address must never become an
  option of `git clone`), and is at most `limits::MAX_GIT_ADDRESS_BYTES` (1024) bytes. The host is non-empty, made of
  ASCII letters, digits, `-`, `.`, `_` or `[IPv6]`, and does not start with `-`; the path has a non-`/` character.
* **Credentials are refused, not cleaned (Q33).** An `http`, `https` or `git` address with any `user@` or
  `user:password@` part is refused: "an address with a user name, a password or a token is not stored". A
  user name alone is allowed for `ssh://` and scp-like addresses (`git@host:path` is the common form); a `:`
  in it is refused. Cleaning would change what the owner typed and could point at a different repository. **The
  check sees only the user part:** a token typed into the path (`https://host/<token>/repo.git`) is not detected,
  and the Add forms say beside the field "do not put a password or a token in the address".
* `git_ref`: not empty, at most `MAX_GIT_REF_BYTES` (255), no whitespace or control character, none of `~ ^ : ? * [ \`,
  not `..`, not `@{`, does not start with `-` or `/`, does not end with `/`, `.` or `.lock`.
* `git_path`: relative (no leading `/`), no `..` part, no control character, at most `MAX_GIT_PATH_BYTES` (1024); a
  trailing `/` is dropped.
* `git_web`: stored as `item::address_as_pasted` makes it (WP-151: the address bar's form becomes the
  percent-encoded form) and then it must pass `item::is_http_url`, as a link's `url` does; `git` is not put
  through `address_as_pasted`, it is stored byte for byte as typed.
* A title is optional; when given it has the checks of a file's title (one line, at most `MAX_TITLE_CHARS`).

### 4.5 Operations

`ops::add_repository(store, id, NewRepository { address, reference, path, web, title, note }, expect, actor)`
returns the new resource id; `ops::edit_resource` takes a `ResourcePatch` that gains `repository:
Option<RepositoryEdit>` (the whole address, ref, folder and web replaced together, as `url` replaces a link's) beside
`title`; a `url` patch on a repository and a `repository` patch on a link are refused ("a repository has no link
address", "a link is not a repository"). `ops::set_archive` and the archive passes refuse a repository as they
refuse a file. `remove_resource` and `set_resource_note` work unchanged. Each op checks `expect` (the item's
hash) and raises the schema in the same batch. The version table of §5.4 "Resources (v1.3)" gets the rows.

### 4.6 Not done, and why

* No `git ls-remote`, clone, fetch or "last commit": it needs the `git` binary, the network and the owner's
  credentials, on a server that is a different machine from the owner's; a stored "last commit" would be stale the
  moment it is written. A repository is a reference.
* No local clone path: it is a property of a device, not of a synced item (a path in the item would be wrong on
  every other device). If the owner wants it, it is a device-local file, not an item (Q41).
* No host list for "Open": a list is maintained code for a courtesy (Q38).
* No clone from the TUI: `noted` never runs `git` (D48).
* No `git_*` on a link: a link is a link.

## 5. The two packages that are already dispatched

**WP-151, big and raw links (tier H).** Finding (checked): `is_http_url` (`item.rs:808` ff.) refuses a space and
`\ < > " ` { } | ^`, and no length limit exists anywhere for an address (`limits.rs` has none), so the 753-character
address with `configoverride={…}` is refused for its braces and quotes, not for its length. WP-151 makes
`ops::add_resource` and `edit_resource` accept such an address and store it percent-encoded, with the stored format
and the reading validator unchanged, in all three front ends, and writes its own contract sentence. M11's design
needs only this of it: it merges **before** WP-153, WP-154 and WP-157a start, because it owns the link lines of
`ops.rs`, `item.rs` and `pages/item.rs`; and `git_web` goes through the same address function as a link.

**WP-152, the stage graph in the TUI's todo preview (tier M): merged on `main` (`8b0cf49`).** Finding (checked at
`83e90c0`): the graph was drawn only when `wide && (links.parent.is_some() || links.child_count > 0)` and the layout
had edges, else a plain list (`views/items.rs:1927-1951`; those lines have moved). Its rule, as merged and written in
`DESIGN.md` §9 "Items": a todo's stages are drawn as the Item view's graph (statuses, names, `needs` edges, tracker
links, and a dim `Cycle: X needs Y` line under it for each dependency that closes a cycle) whenever the todo has an
edge to draw (a `needs` that names a stage of the todo, or a tracker link) and the drawing fits the pane's width, a
stage name shortened down to 12 columns; otherwise as a list, one stage to a row; a Compact frame's preview obeys
the same rule; the scroll range counts the graph's rows. WP-160 refers to that sentence and has no rule of its own.
M11 needs nothing else of it.

## 6. Underneath

### 6.1 What M11 declares (frozen once merged)

* **Routes:** `GET /items/{id}/move`; `GET /items/{id}/workflow`, `POST /items/{id}/workflow`,
  `POST /items/{id}/workflow/preview`; `POST /items/{id}/repositories`. A repository is edited and deleted by
  the existing `POST /items/{id}/resources/{rid}` and `…/delete`. The field `then` (value `stages`) of `POST /items`;
  the fields `was` and `drop` of the stage form; the fields `git`, `git_ref`, `git_path`, `git_web` of the resource form.
* **Hooks:** `data-tree`, `data-tree-item`, `data-tree-search`, `data-tree-count`, `data-tree-chosen`, `data-tree-parent` (§2.4);
  `data-effects` (the list "What saving does" of the stage page, rewritten by the preview); `data-origin` (the
  line "Started from …"); `data-repo` (a repository card), `data-clone` (the `<code>` that holds the clone command)
  and `data-copy` (the button that copies the text of the `data-clone` in the same card). Gone: the value `parent` of `data-pick`.
* **Modules and files:** `pages/{parent_tree,stage_edit,repositories}.rs`, `css/parents.css`, `js/parents.js`
  (their lines in `ASSETS` and the two `concat!`), `noted-core/src/repository.rs`; the rules of the stage page go into
  `css/workflows.css`, those of the repository card into `css/item.css`, the `data-copy` handler into `js/ui.js`.
* **Core:** `ops::{replace_stages, StageDraft, add_repository, NewRepository, RepositoryEdit}`,
  `ResourcePatch::repository`, `Resource::{git, git_ref, git_path, git_web, kind, repository}`, `ResourceKind`,
  `repository::{Repository, check_address, check_ref, check_folder}`, `limits::{MAX_GIT_ADDRESS_BYTES,
  MAX_GIT_REF_BYTES, MAX_GIT_PATH_BYTES}`.
* **TUI:** `OpRequest::AddRepository` and the repository fields of `EditResource`; the keys of §9 "Resources" and
  "Stages"; `graph_step` moves to `widgets/graph.rs`.
* **CLI:** `noted repo`; `noted todo stage add|rename|mv|rm`.

### 6.2 What M11 lifts, item by item

The M10 rules "no op is added", "no new dependency", "formats are untouched" and "§4.7 is not edited" are
lifted **only** for the following, and a package that finds that it needs more stops and reports it (the pattern
of D43 to D45):

1. (WP-153) `ops::replace_stages` and `StageDraft`: the one new op for a todo's stages (D47).
2. (WP-157a) the keys `git`, `git_ref`, `git_path`, `git_web` of `[[resources]]` (a format change, D48); the byte
   pre-filter and the classifier of `store::required_schema`, `Item::needs_schema_2`; `merge/item.rs`'s two functions;
   `Resource`'s fields, `ResourceKind`, and `repository.rs` as an empty stub with its `pub mod` line. (WP-157b)
   `repository.rs` itself, three constants of `limits`; `ops::add_repository` and the `repository` field of
   `ResourcePatch`.
3. (WP-150, with this design) one new bullet "Git resources (M11, D48)" at the end of `DESIGN.md` §4.7, beside "File
   resources". It is the one line of §4.7 that M11 touches and no package edits it again; "Vim and input" of §10.3
   is not edited.
4. (WP-154, WP-156, WP-158) the routes, fields and hooks of §6.1, and the three page modules.
5. (WP-159, WP-160, WP-153) `OpRequest::AddRepository`, the keys, `noted repo`, `noted todo stage`.

No dependency is added, no fixture changes (a test makes a repository with `ops::add_repository` on a copy of
`store-v12` or `store-basic`), the CodeMirror bundle is not rebuilt, and `js/core.js` is not touched.

### 6.3 Limits and formats

Three constants in `limits.rs` (the pattern of `limits.rs:41-46`). No other limit: the 753-character link is
WP-151's, and a stage list is bounded by `MAX_DOC_BYTES` and `MAX_STAGE_NEEDS` as now. The event format is
unchanged (§4.4): no new kind, no event for a removal or an add of a repository. Sync is unchanged: the blob
collection of a push reads only `archive` and `file` (`noted-sync/src/engine.rs:1211-1214`), and the item travels as
any item.

### 6.4 Parity (D43)

| Action | Browser | TUI | CLI |
|---|---|---|---|
| Move under a parent, browsing and finding | tree browser, wider view | outline prompt with filter and path | `noted mv --parent` (exists) |
| Reorder among siblings | ↑ ↓ (exists) | `J` `K` (exists) | `noted mv --before/--after` (exists) |
| Edit a todo's stages as a whole | stage page, one write | the Stages panel, one edit each; graph focus (WP-160) | `noted todo stage add/rename/mv/rm`, `needs`, `note` (**new: G7**) |
| Add a repository | pop-over | key | `noted repo` |
| Edit a repository | pop-over | key | `noted edit` only, as for a link |
| Remove a repository | pop-over | `d` | `noted unlink` (exists) |
| Open the web address | link | `o` | printed, not opened (the CLI opens nothing) |
| Copy the clone command | button | shown in the panel for selecting | `noted show` prints it |

Exempt, as D43 exempts them: dragging, the live graph and preview of the stage page, the Find field's
live filtering (the TUI filters as you type, which is the same), the copy button. G7 is the one new gap; it is
closed by WP-153. Q29's G1 to G6 stay open and M11 does not touch them.

### 6.5 What changes in the present tests

Listed in `DESIGN.md` §11 "Changed (M11)" with the replacing invariant of each; in short: the item page's tests that
read `[data-pick=parent]` and the "— " prefix (`item_page.rs:251-255, 309, 938-968, 1167-1195, 1577-1625`), the editor
page's tests that read `select[name=parent]` (`item_edit.rs:725-760, 902-977, 1462-1476, 1615`), `browser.mjs:2339-2352`
(`chooseParent`), the TUI's `architecture.rs:1521` (its assertions about the literal match still hold on the new rows),
and the resource tests that count kinds; the `m` case of `items.rs:839` only checks that the key is offered and does
not change, and `ui_parts.rs` uses `"parent"` as the name of a generic picker and stays. Nothing in the fixtures, no
test of sync's wire form, no snapshot outside `items__*` and `item__*` changes.

## 7. Order, size, waves

Seven waves, never more than two packages at once (PLAN.md M11 has the table of files and who owns
them in order). The owner's fixes and a todo's own stages come first; the repositories are built only after he has
seen them and has answered Q30 and Q31.

```
fixes      WP-151 | WP-152 (merged) → WP-154 → WP-155
stages     WP-153 → WP-156 (also after WP-154)
preview 1  the owner's: the fixes, and a todo's own stages in the browser, the TUI and the CLI
repos      WP-151 + WP-153 → WP-157a → WP-157b → WP-158 (also after WP-156),
           WP-159 (also after WP-155, and after WP-160 if it runs)
graph      WP-153 + WP-155 → WP-160 (after preview 1; Q40)
last       WP-154 + WP-156 (+ WP-158) → WP-161
           WP-155 (+ WP-158 + WP-159 + WP-160) → WP-162 (beside WP-161: other files)
waves      1. WP-151 | WP-152 (merged)
           2. WP-153 | WP-154
           3. WP-156 | WP-155                          → preview 1
           4. WP-157a | WP-160 (WP-160 only if Q40 keeps it)
           5. WP-157b
           6. WP-158 | WP-159                          → preview 2
           7. WP-161 | WP-162
```

**Preview 1** (after wave 3) has the fixes (big and raw links, the preview graph in the TUI, the tree browser in the
browser and the outline in the TUI) and feature 3 (the stage page, `noted todo stage`, the option on create) in all
three front ends; the TUI keeps its Stages panel for the edits, and WP-160 is not in it. The message that hands it
over asks Q30, Q31 and Q40; waves 4 to 7 do not start before the answers. If the owner says no to Q30 (or to the
upgrade order of Q31, which would need a design of its own), WP-157a, WP-157b, WP-158 and WP-159 are not built and the
milestone ends with WP-161 (its tree and stage-page cells) and WP-162; nothing built before depends on them. If he
drops WP-160, WP-159 does not wait for it. **Preview 2** (after wave 6) is the first build that can add a repository,
and its message begins with the upgrade rule of Q31. The owner can drop the TUI half of WP-159 without any other
package changing.

## 8. Questions for the owner

Most important first; each has the default the plan builds. They are `DESIGN.md` §12 Q30 to Q42.

| # | Question | Default |
|---|---|---|
| Q30 | What is a repository resource? | A reference: an address, an optional branch, tag or commit, an optional folder, an optional web address. `noted` never runs `git` and never contacts it. |
| Q31 | May the new keys join schema 2 without a schema 3, with an order of upgrade that nothing fences? | Yes: every `noted serve` and every syncing device runs an M11 build before the first repository is added; a build before M11 stops sync at that item until it is upgraded. If the owner wants old builds to keep syncing such a store, M11 needs a schema 3 (a package the size of WP-102a to 102c) and WP-157a stops. |
| Q32 | May a todo's stages be saved by one new op? | Yes (§3.3). The alternative, many `edit_stages` calls, leaves a half-saved list. |
| Q33 | An address with a password or token | Refused with a plain sentence. The alternative is to strip it silently. |
| Q34 | The words | "Stages" for a todo's own, "workflow" for the ready-made lists; no tab, flag, route or file is renamed. The Workflows page's lead sentence says "ready-made". |
| Q35 | Where is the stage page reached from? | The item page's Stages section, the editor page's details column and the new-item page's "Create and edit stages". |
| Q36 | Does the tree browser stay a panel in the side column? | Yes, in the flow, with "Wider view" as a page; no floating wide panel (it would break the merged pop-over rule). **Changed 2026-12-24 (the orchestrator's decision, after the owner's "mangled for long titles/deep nesting"; the owner may still overrule it):** from 1280 px the Move panel lies over the main column, `min(30rem, 40vw)` wide; under 1280 px, and where the browser lacks CSS anchor positioning, it stays in the column, in the flow. |
| Q37 | Save a todo's stages as a ready-made workflow? | Not in M11. The pieces exist; it is a small package when wanted. |
| Q38 | "Open" for a repository | From the stored web address, else from an `http(s)` address; no list of hosts. |
| Q39 | A position choice (first, last, before, after) in the browser | No; the ↑ and ↓ buttons stay, a move places the item last. |
| Q40 | The graph as a focus in the TUI's Stages panel (WP-160) | Yes. It can be dropped without another package changing; decided at preview 1. |
| Q41 | Local clone path, "clone from the TUI", "last commit", clipboard in the TUI | None of them. |
| Q42 | May a todo start with no ready-made workflow? | Yes: "None, my own stages" in the new-item page's select, `noted add --own-stages` and an entry in the TUI's choosers make a todo with no `workflow` key and one stage "Done". The alternative is to start every todo from the default workflow and say "Started from". |

## 9. How a package reads this document

Each package of PLAN.md M11 names its section here and the sections of `DESIGN.md` it owns. Where this document
and `DESIGN.md` differ, `DESIGN.md` wins and the package says so in its report; where the code and the document
differ in a line number, the code wins.
