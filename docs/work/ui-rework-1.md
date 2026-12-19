# Desktop-first rework: the design (M10, v1.3)

Written 2026-12-18 by WP-130 for the owner. It answers `ui-feedback-1.md`. Nothing here is built yet.
The contract changes are in `DESIGN.md` (D39–D42, §9, §10, §11, §12) and the work packages in
`PLAN.md` ("M10"). Where this text and `DESIGN.md` differ, `DESIGN.md` wins. §9 and §10 were
added later the same day by WP-144, for the owner's request about resources and parity.

**Order of work (yours):** the desktop browser (1280 px and wider) and a big terminal (120×40 and
wider) first. A phone and a small terminal must keep working — nothing lost or unreachable — but
are not polished now; we do that together afterwards.

**What I looked at:** the present pages at 1280, 1440 and 1920 px (board, item, editor, workflow,
tree, todos, search; `target/wp130/shots/`) and the TUI at 160×45 (tree, board, workflows, item,
editor). Every wireframe below is drawn from what is there today plus your feedback. The pictures
are sketches of proportions, not of pixels.

## 0. Your feedback, and where it is answered

| # | You said | Answered in | Built by |
|---|---|---|---|
| 1 | Desktop and phone are mixed; split them; desktop uses the whole screen | §1 (two layouts), §2 (common look), every page | WP-131 shell; each page package |
| 2 | Workflow editor: edit the DAG directly, live DAG preview, not long and narrow, stage options open, description collapsed with live Markdown preview; same in the TUI | §4.5 (web), §5.5 (TUI), §4.2 "Connectors" | WP-139 (web), WP-133 (routing), WP-141 (TUI) |
| 3 | Tree, Search, Todos become one view like GitLab's projects list | §4.3 (web), §5.2 (TUI) | WP-132 (query), WP-138 (web), WP-136 (TUI) |
| 4 | Board: Undo is huge and jumps to the top | §4.1 "Undo" | WP-134 |
| 5 | Board: columns, "place unsorted", filter use the width; edit columns in place, add, remove, drag | §4.1 "Columns" | WP-134 (web), WP-140 (TUI) |
| 6.a | Connectors curve past nodes | §4.2 "Connectors" | WP-133 |
| 6.b | Labels: one list, searchable drop-down, untick to remove | §4.2 "Side column" | WP-135 |
| 6.c | Due date the same; Save and Cancel side by side | §4.2 "Side column", §2 "Buttons" | WP-131 (buttons), WP-135 |
| 6.d | Move menu | §4.2 "Side column" | WP-135 |
| 7 | Editor like HackMD; title, kind, workflow, labels, due to the side | §4.4 | WP-137 |
| 7.1 | "Editor and live preview are not aligned with the …" (cut off) | §4.4 "Alignment", Question 1 | WP-137 |
| TUI | Wastes width on a big terminal; small ones are fine | §1.3, §5 | WP-136, WP-140, WP-141 |
| R | Added later: add, edit and delete resources in both front ends; a file (PDF, slides) as a resource | §9 | WP-145, WP-146 (core), WP-135b, WP-140 (links), WP-147, WP-148 (files) |
| P | Added later: the TUI and the web offer the same actions, as a rule | §10, D43 | every package's reviewer checks its rows |

## 1. Two layouts, one set of URLs (item 1)

### 1.1 The web: four widths

There is one set of URLs and one markup. The width decides the layout.

| Width | Name | What it is |
|---|---|---|
| under 900 px | compact | The v1.2 layout, **kept as it is** (bottom tab bar, one column, Write/Preview tabs). Not polished now. |
| 900–1279 px | desktop | Top-bar navigation; the page uses the full width; two columns where a page has a side column; a third pane folds into a button. |
| 1280–1919 px | wide | The layouts of §4: up to three panes side by side. This is the look we design for. |
| 1920 px and up | extra | The same layouts with more air: side column 360 px (`--side`). The gutter is already 32 px from 1280 px and board columns are at most `--col-max` (380 px). Nothing new appears. |

* **Gutter** (`--gutter`) 16 px compact, 24 px from 900 px and 32 px from 1280 px, so the page
  header, the content and the top bar share one left and one right edge. The 1280 px cap on page
  width goes. The names and values of every token are those of `DESIGN.md` §10.3 "Tokens", which
  wins where this file differs.
* **Reading width:** rendered Markdown (descriptions, comments, previews) is at most **76
  characters** wide (`--measure`), left-aligned in its pane. Lists, tables, the board and the editor
  text are not capped.
* **How CSS and markup keep the two apart** (these are rules, and a test checks the first two):
  1. Compact rules are the ones **outside** any media query. Desktop rules are only inside
     `@media (min-width: 900px | 1280px | 1920px)` and sit at the end of each stylesheet under
     one comment `/* desktop */`. There is no `max-width` query and no other breakpoint.
  2. Widths are numbers in `base.css` only (`--gutter`, `--side`, `--measure`, `--col-min`,
     `--col-max`); a page's stylesheet says `var(--side)`, never `320px`.
  3. The markup is written once, in the order that reads well when compact (main part first, side
     column after). Wide layouts place it with CSS grid. No content is duplicated and hidden.
  4. What exists only wide (drag handles, DAG gestures, the Items preview pane, side-by-side
     preview) is added by a script or is a `hidden` element that a script shows. The compact page
     has the same actions through forms.
  5. Touch is not a layout: a tablet in landscape gets the desktop layout with 44 px targets
     (`pointer: coarse`, as today).

### 1.2 What does not change underneath

Pages write only through `noted_core::ops`, and every write carries the version its author saw. A
stale save (409) or invalid input (422) shows the form again with the typed text and
`data-unsaved`. Every action works without JavaScript: a pop-over is a `<details>` holding a plain
form, drag and graph gestures have a form beside them. The CSP stays (no inline script or style);
no dependency, no Node in a build, the CodeMirror bundle is not rebuilt. Vim stays on by default
for fine pointers (§10.3 "Defaults"). File formats, schema and sync are not touched.

### 1.3 The TUI: two layouts

* **Compact: under 120 columns or under 28 rows.** Today's layouts exactly, with their own rules
  (one panel under 60 columns, Tree preview from 70, editor preview from 100).
* **Wide: 120 columns and 28 rows or more.** The layouts of §5. The 120×40 and 160×45 frames are
  the ones we look at.
* **Extra: 180 columns and more.** Only the split ratios change (more to the preview); no new panel.
* One draw function per view asks `Shared::class()` (`Compact | Wide | Extra`, in the frame); a view
  never compares widths itself except for the rules above.

## 2. The common look (`base.css`)

One set of parts, used by every page, written once in `base.css` (WP-131). Later packages use the
parts and add no look of their own for these.

* **Space:** 4 px steps: 4, 8, 12, 16, 24, 32 (`--s1` … `--s6`).
* **Type:** 15 px body on 1.5; 12 px meta; 13 px small; 17 px h3; 20 px h2; 26 px h1 on desktop
  (as today below 900). Code 13.5 px in the system mono stack. Same sizes in the editor and the preview.
* **Controls:** text field, search field, select, date, textarea share one height (32 px; 44 px on
  touch), 6 px radius, 1 px line, the same padding. Focus ring: 2 px accent, 2 px offset, never removed.
* **Buttons:** *primary* (filled), *secondary* (outlined), *quiet* (text only), *danger* (quiet,
  red text; filled only inside a confirmation). **Buttons that belong together sit side by side,
  primary first: [Save] [Cancel].** They wrap only under 320 px.
* **Pop-over:** `<details class="pop">`. The summary shows the value in compact form; the panel
  opens under it (260–360 px wide, at most 60 % of the window tall, scrolls), with a shadow. Esc and
  a click outside close it (script); the panel has a search field when it holds a list. Compact
  width: the panel stays in the flow (the plain disclosure of today).
* **Toast:** a fixed box at the bottom left, `role="status"`, never in the flow (§4.1).
* **Side column:** `aside` with rows "label (small, muted) — value — edit pencil". A row's value is a
  pop-over summary.
* **Tables and lists:** 36 px rows, aligned grid columns, a hover tint, a sticky header on long ones.
* **Light and dark:** the tokens in `:root` and in `prefers-color-scheme`, plus `--shadow`,
  `--hover`, `--selected`. Every package looks at both.
* **No new icons:** Unicode glyphs as now (✎ ⋯ ✕ ⠿ ▾); each has an accessible name.

### The frame (every page)

```
┌────────────────────────────────────────────────────────────────────────────────────────────────┐
│ noted  Cluster board     Board  Items  Workflows  Labels  Sync    [search items…]  [+ New item] me ▾ │  52 px
├────────────────────────────────────────────────────────────────────────────────────────────────┤
│  page header: breadcrumb · title · the page's actions on the right                              │
│  page body: the page's own grid, edge to edge between the gutters                               │
└────────────────────────────────────────────────────────────────────────────────────────────────┘
```

* Nav: **Board, Items, Workflows, Labels, Sync** ("Todos", "Tree" and "Search" go into Items).
* The search field is a plain `GET /items?q=` form (works without a script).
* "me ▾" is a pop-over holding the signed-in name and **Sign out** (a POST form).
* At 900–1279 px the search field shrinks to an icon button; compact keeps today's bar.

## 3. The picker: one searchable list for every value (items 5, 6.b, 6.d, 7)

Labels, Move, workflow, a column's label and the Items filters all use one component, written
once (WP-131), so they look and behave alike.

```
  Labels   (doing) (hpc)  ✎          ← the summary: the value, compact. Click it or the pencil.
  ┌──────────────────────────────┐
  │ [ search labels…           ]  │  ← focused on open; typing filters the list below
  │ ☑ doing                       │
  │ ☑ hpc                         │
  │ ☐ blocked                     │
  │ ☐ hardware        3 of 12 ▸   │  ← "3 of 12" is read out (aria-live)
  │ New label  [               ]  │  ← no match: type a new name here (also the no-script path)
  │ [Save] [Cancel]               │
  └──────────────────────────────┘
```

* **Click by click:** click the value → the panel opens, the search field has focus → type to
  filter → click a row (or Up/Down and Space) to tick or untick → **Save** writes once and closes;
  **Cancel** closes and throws the change away; Esc or a click outside only closes, and the ticks
  and typed text stay (`DESIGN.md` §10.3).
* **One write per Save** with the version the page showed. A checkbox picker sends the full set
  that is ticked plus the set the page showed (`was`); the server works out the difference.
* **Without a script:** the `<details>` opens by click, the list is plain checkboxes or radio
  buttons in a scrolling box, Save is a form post, Cancel is a link to the same page.
* **Stale or invalid (409/422):** the page comes back with the panel open, the typed state kept
  and `data-unsaved`, as every form does today.

## 4. The web pages

### 4.1 Board (items 4, 5)

```
Board · Cluster board          [Label ▾ any] [Workflow ▾ any] [search cards…      ]  ☐ Show closed
┌ Unsorted 1 ⋯ ┐ ┌⠿ (todo) 1 ⋯ ┐ ┌⠿ (doing) 2 ⋯ ┐ ┌⠿ (blocked) 1 ⋯┐ ┌⠿ (done) 0 ⋯ ┐  ┌ ─ ─ ─ ─ ─ ┐
│ ○ Renew the  │ │ ○ Onboard…  │ │ ◐ Onboard…   │ │ ⊘ Order       │ │ ▸ Closed 1  │  │ + Add      │
│   TLS cert   │ │   (hpc) 0/3 │ │   (hpc) 1/3  │ │   spare disks │ │             │  │   column   │
│   0/1        │ │ ▸ Closed 1  │ │ ◐ Rebuild    │ │   (hardware)  │ │             │  └ ─ ─ ─ ─ ─ ┘
│              │ │             │ │   login node │ │               │ │             │
└──────────────┘ └─────────────┘ └──────────────┘ └───────────────┘ └─────────────┘
                                                  ┌──────────────────────────────┐
                                                  │ Moved “Order spare disks” to blocked   Undo  ✕ │ ← toast, bottom left
                                                  └──────────────────────────────┘
```

**Width.** Columns share the width, at least 264 px and at most 380 px. More columns than fit
scroll sideways with the header row staying in view. At 1280 px four columns fit; at 1920 px six or
seven. Compact keeps today's one-column-at-a-time board (§1.1).

**The filter bar** is one row: label filter (a picker), workflow filter (a picker), a text field,
"Show closed". "In: Operations ✕" appears as a chip when the board is limited to a subtree. It is
a `GET /board` form (the same query `tag, workflow, q, parent`); with a script it applies as you
change it. The row of filter pills goes.

**Undo (item 4).**
* **What shows:** one line, bottom left, fixed: `Moved “Order spare disks” to blocked   [Undo]  [✕]`.
  The title is cut at 40 characters. It never takes space in the page, so nothing moves.
* **How long:** 10 seconds. The timer stops while the pointer is over it or focus is inside; it
  restarts when they leave. With reduced motion it simply disappears, with no fade.
* **Mouse:** click Undo (a plain form post carrying the card's `hash` and the `config` hash).
  ✕ or the timer closes it.
* **Keyboard:** the toast is the first stop after the moved card in the tab order, and **`U`**
  (outside a text field) presses Undo, as in the TUI.
* **Screen reader:** the region exists, empty, from the page load, `role="status"`, polite; the
  text is put into it when a card moves, so it is read once. Focus does not move.
* **Without a script:** the redirect `/board?moved=ID&hash=H&from=COL&was=RANK#card-ID` still carries
  everything (**kept**), the server renders the same toast box from it, and the browser scrolls to
  the card (no jump to the top). A CSS animation hides it after 10 s. "Has changed since" stays: if
  the card changed, the toast says so and has no Undo button. With a script, closing or timing out
  also removes the four query values from the address (`history.replaceState`), so a reload does
  not bring it back.
* The hook `data-move-message` **stays** (same meaning); only its box changes.

**Columns (item 5).** A column is a label (D28). Its header is what you edit:

```
┌⠿ (doing) 2 ⋯┐         click the pill or ⋯ ─►  ┌ Column “doing” ─────────────────┐
                                                │ Label  [ doing            ▾ ]    │  picker, §3
                                                │ [Save] [Cancel]                  │
                                                │ ──────────────────────────────── │
                                                │ Rename label…   (3 items carry it) │
                                                │ Colour and description…           │
                                                │ ‹ Move left        Move right ›   │
                                                │ Remove column                     │
                                                └──────────────────────────────────┘
```

* **Which filter:** the Label picker swaps this column's label for another (one `set_columns`).
  Typing a name that does not exist offers "Create label …": a column may name a label that has no
  definition yet (`set_columns` only needs a valid name), colour comes later.
* **Rename label…** shows an inline field with [Rename] [Cancel] and the number of items that carry
  the label; it renames the label everywhere (`ops::rename_label`). Question 4.
* **Colour and description…** opens the label's own page (`/labels/doing`), unchanged.
* **Add:** the dashed "+ Add column" at the right end opens the same panel with a picker of the
  labels that are not columns yet, [Add] [Cancel].
* **Remove:** asks inside the panel ("Remove the column? The label and its items stay.") with
  [Remove] [Cancel]. `Unsorted` has none of these four; its menu has only
  **Place unsorted todos by their state…** with the count and [Place] [Cancel] (`ops::board_init`).
* **Drag:** grab the ⠿ at the left of a header, drop between columns; a vertical line shows where.
  With the handle focused, `←`/`→` move it one place. The menu's *Move left/right* are the same
  action as native buttons (the form fallback). `Unsorted` does not move and stays first.
* **What goes out:** each edit is one form post to `/board/columns` with the `config` hash the
  page showed: `action=change|add|remove|move|rename` (new actions `change`, `move`, `rename`;
  `add`, `remove`, `left`, `right` as today). They call `ops::set_columns(…, Expect::Hash(config))`
  and, for `rename`, `ops::rename_label(from, to, config)`; "Place by state" calls
  `ops::board_init(config)`. A stale `config` hash answers 409 and the board is drawn again
  with the typed menu open; a duplicate or invalid label answers 422 the same way.
* **Gone:** the "Columns" settings box, its row-per-column forms, and the loose "Place unsorted
  todos" button.

### 4.2 Item page (item 6)

```
Operations / Onboard new user: A. Lovelace
Onboard new user: A. Lovelace                                              [Edit]  [⋯]
┌ main ───────────────────────────────────────────────────────┐ ┌ side ─────────────────────────┐
│ No description yet                                  [Edit]   │ │ State     ◐ In progress  ✎    │
│ ┌ Stages 1/3 ─────────────────────────────────────────────┐ │ │ Labels    (doing) (hpc)  ✎    │
│ │ ┌─────────┐      ┌────────────┐      ┌──────────┐        │ │ │ Due       2 Jan 2027     ✎    │
│ │ │● Request├──┬──▶│◐ Provision ├─────▶│○ Welcome │        │ │ │ Workflow  New user account    │
│ │ └─────────┘  ╰───╯└────────────┘      └──────────┘        │ │ │ Parent    Operations     ✎    │
│ │ (the curve runs round "Provision"; see Connectors)        │ │ │ Progress  ▰▱▱▱▱ 1/3           │
│ │ ● Request Okta PAM OPA      done     Status [Done ▾]      │ │ │ Created   1 Dec · Updated 3 d │
│ │   Name [..................]  Needs ☐ Provision ☐ Welcome   │ │ │ Linked here  2 items          │
│ │   [Save] [Move up] [Move down] [Remove]                   │ │ └───────────────────────────────┘
│ └───────────────────────────────────────────────────────────┘ │
│ Child items · Resources · Activity                            │
└───────────────────────────────────────────────────────────────┘
```

**Width.** Main column fills what is left; the side column is 300 px at 900–1279, 340 px at
1280–1919, 360 px from 1920, sticky under the page header. Prose is capped at 76 characters.
Compact: the side column comes after the main part, as today.

**Header:** title, breadcrumb, **Edit** (primary, goes to the editor page), and a **⋯** pop-over
with *Delete…* (danger; it asks inside the panel). The "changed elsewhere" flash becomes a toast.

**Side column (6.b, 6.c, 6.d).** Every row is one pop-over (§3) and **one native form with the
item `hash`**, so each change keeps its own stale check and its own 409 page.

| Row | Summary shows | Panel holds | Write |
|---|---|---|---|
| State | badge | "Cancel todo" / "Reopen" with a one-line confirm, [Confirm] [Cancel] | `ops::set_cancelled` (as today) |
| Labels | the pills | picker of all labels, tick = on the item, "New label" field, [Save] [Cancel] | `ops::set_labels(add, remove)` from `was` |
| Due | the date, "overdue" in red, or "No due date" | date field, [Save] [Clear] [Cancel] side by side | `ops::update_item` (the due patch), as today |
| Parent | parent title | searchable list of possible parents (tree order, indented, self and descendants left out), [Move] [Cancel]; the row also has ↑ ↓ small quiet buttons for the place among siblings | `ops::move_item`, as today (it goes last among its new siblings) |

Workflow, progress, created, updated and "linked here" are plain values. The "Browse subtree"
link becomes "Open in Items" (`/items?root=ID`).

**Stage entries** keep their logic; only the layout changes: the options of the selected stage are
a grid (status, name, needs side by side; buttons in one row) and not a stack. The live refresh and
`data-stage-*` hooks stay.

**Connectors (6.a).** The tracker is a server-drawn SVG, as now. What changes is where the lines
go. A pure function in the server (`pages/dag.rs`, WP-133) turns `noted_core::graph::Layout` into
paths, and the workflow editor's preview uses the same function. The layout already puts
every long edge through one empty "bend" cell per skipped layer; the rule uses that:

1. Nodes are 200×36 px, columns 248 px apart (a 48 px channel), rows 52 px apart (a 16 px lane).
2. A line leaves the **right** edge of its prerequisite at mid-height and enters the **left** edge
   of its dependent at mid-height, with an arrow.
3. Between two neighbouring columns it is one S-curve (a cubic Bézier with horizontal tangents at
   both ends). It stays inside the 48 px channel, where no node can be.
4. An edge that skips columns enters each bend cell on its left, runs **straight across** the
   cell at the bend's row, and leaves on its right, then curves in the next channel. The bend
   cell is empty by construction, so the line passes above or below the nodes of that column, never through.
5. Lines in one channel get their own lane: the S-curve's middle is shifted 8 px per line (up
   to five lines), in order of source row then target row, so they do not lie on each other.
6. Colour by the prerequisite's status (as now); relation lines (parent, children) are dashed.
7. The function is pure and deterministic, and its test samples every path against every node
   box (grown by 2 px) on the fixtures and on generated DAGs of up to 12 stages.

Today's picture, a straight diagonal through "Provision Slurm account", is exactly case 4.
No dependency and no script: it is the same `<svg>` the page has now.

**Resources.** The panel under "Child items" is drawn in §9: one card per link or file with its
buttons in one row, and two buttons under the cards, *Add link* and *Attach file*.

### 4.3 Items: Tree, Search and Todos in one view (item 3)

```
Items                                                                                [+ New item]
[🔍 search titles, text, labels…      ] [Kind ▾] [State ▾] [Label ▾] [Due ▾] [Sort: tree ▾]
Presets:  All · Open todos · Blocked · Overdue · Done          kind:todo ✕  state:open ✕   Clear all
────────────────────────────────────────────────────────────────────────────────────────────────
12 of 31 items          Expand all · Collapse all
┌ list ────────────────────────────────────────────────────────┐ ┌ preview (1280 px and up) ───────┐
│ ▾ ▤ Operations                              ▰▰▱▱▱ 2/9         │ │ Onboard new user: A. Lovelace   │
│   ▾ ◐ Onboard new user: A. Lovelace  ◐ doing  2 Jan  (hpc)    │ │ ◐ in progress · due 2 Jan 2027  │
│     ○ Provision Slurm account  …                              │ │ (doing) (hpc)        ▰▱▱▱▱ 1/3  │
│   ▸ ○ Onboard new user: G. Hopper    ○ todo   —      (hpc)    │ │ ─────────────────────────────── │
│ ▸ ▤ Runbooks (muted: it has matches inside)                   │ │ First lines of the body…        │
│                                                               │ │ Stages  ● Request  ◐ Provision  │
│                                                               │ │ [Open]                          │
└───────────────────────────────────────────────────────────────┘ └─────────────────────────────────┘
```

**Like GitLab's projects list:** one filter bar over one list, the filter is in the address, and
the list answers at once.

* **The bar:** the text field searches titles first (fuzzy), then labels and body text (the old
  Search). *Kind* (note, todo), *State* (open, active, blocked, done, cancelled, all; a state
  leaves out notes), *Label* (a picker, several allowed, all must match), *Due* (overdue, this
  week, has a date, none), *Sort* (tree, best match, due, updated, title). Chips under the bar show
  what is on, each with ✕; "Clear all" resets. **There is no Workflow control** in the bar:
  `workflow` is a filter of the address (the old `/todos?workflow=`, a link, the TUI's
  `workflow:SLUG`). It shows as a chip "Workflow: NAME ✕" with a hidden field in the form, so
  that the other filters keep it (`DESIGN.md` §10.2 "Items"). The Board's bar has a workflow picker.
* **Presets** are links that set the same fields: *All*, *Open todos* (`kind=todo`, `state=open`,
  `sort=due`: today's Todos), *Blocked*, *Overdue*, *Done*. "Todos" as a page is gone.
* **The list:** with `sort=tree` (the default) it is the collapsible tree. A filter shows the
  matches **with their ancestors**: ancestors that do not match are muted, every branch that holds a
  match is open. With any other sort it is a flat list of matches, each with its breadcrumb, and
  the "Next stage" button of today's Todos in a last column (it keeps `data-advance-form`).
* **Columns line up** in a grid: title, state, progress, due, labels. Under 1280 px the labels
  drop under the title.
* **Preview (optional, 1280 px and up, needs the script):** clicking a row's empty area selects it
  and fills the right pane from `GET /items/{id}/peek` (a fragment: pills, the first lines of the
  body, the stages, [Open]); the title is still a normal link to the item page. Reload keeps it
  through `open=ID`. Cut it first if time runs short (Question 2).
* **Keys:** `/` jumps to the search field (outside a field).
* **Without a script:** the bar is a `GET /items` form with [Apply]; every row is a link; presets
  are links. With a script the text field applies after you stop typing for 250 ms and the list is
  replaced in place (the live region `data-live="items"`).
* **Old addresses keep working** (a redirect, 302): `/tree` → `/items`, `/tree/ID` →
  `/items?root=ID`, `/todos?view=&tag=&workflow=&q=&sort=` → the same filters on `/items` with
  `kind=todo` (and today's defaults, `state=open`, `sort=due`), `/search?q=X` → `/items?q=X&sort=best` (the old order).
  The links that the server's own pages wrote to them (the breadcrumb's "Tree", "Browse subtree",
  "Back to tree", the redirect after a delete) point to `/items` from now on, each changed by the
  package that owns the page; the login's default destination stays `/tree` and redirects.
* **The query is shared:** the web page and the TUI both call one pure function in `noted-core`
  (`ItemFilter` and `Index::items`, WP-132), so they cannot disagree about what a filter means.

### 4.4 The editor page (item 7, 7.1)

```
┌ ← Operations / Onboard new user: A. Lovelace   ● unsaved   [Editor][Vim][Preview]  [Save] [Cancel] ┐ 48 px
├──────────────────────────────────┬──────────────────────────────────┬─────────────────────────────┤
│ Write                            │ Preview                          │ Details                     │ 36 px headers,
├──────────────────────────────────┼──────────────────────────────────┤ Title                       │ same height
│ 1  ## Request                    │ Request                          │ [Onboard new user: A. Lov…] │
│ 2                                │ ────────                         │ Kind        todo            │
│ 3  Confirm the request.          │ Confirm the request.             │ Labels      (doing) (hpc) ✎ │
│ 4                                │                                  │ Due         [2 Jan 2027]    │
│ 5  ```sh                         │ printf approved                  │ Workflow    New user access │
│ 6  printf approved               │                                  │ Parent      Operations    ✎ │
│ 7  ```                           │                                  │                              │
│                                  │                                  │ NORMAL  Ln 3, Col 1  ·  12 words │
└──────────────────────────────────┴──────────────────────────────────┴─────────────────────────────┘
        both panes scroll on their own; the window itself does not scroll
        (an item that exists: Kind and Workflow are values; on the new-item page they are controls)
```

* **The page is as tall as the window.** Under the top bar, a 48 px bar, then three panes down to
  the bottom edge. Only the panes scroll.
* **Text | preview | details** at 1280 px and up: text and preview share what the details column
  leaves, half each; the column is as wide as the item page's side column (`--side`: 340 px from
  1280, 360 px from 1920; the drawer below 1280 is 300 px). At 900–1279 px the details column becomes a
  **Details** button in the bar that opens it as a drawer over the preview; text and preview stay
  side by side. Under 900 px the page is today's: stacked, with the Write/Preview tabs (renamed
  **Write** and **Read**, so no two buttons are both called "Preview"; UI3-4).
* **Title, kind, workflow, labels, due, parent** are in the details column. **Kind and workflow
  are create-only** (no op changes either of an item that exists): on the new-item page kind is a
  radio pair and workflow a select that shows only for a todo; on the edit page both are plain
  values, as the item page shows them. Labels and parent are the pickers of §3, now part of the
  form and **script-only and unnamed**: they write into the `tags` text field and the `parent`
  `<select>`, which are what the page posts and what it shows without a script. Due is a date
  field. The title is a plain field. No separate saves.
* **The parent is part of the one save.** When the submitted `parent` is the item's own, the save
  is `update_item`; when it differs, it is **one** `ops::save_edited_item` with the item's `hash`
  (never two writes, no new op). That op does not compute a place: the item keeps its `position`
  key under the new parent, so it lands wherever that key sorts among its new siblings, not last;
  the item page's Parent row (`↑`, `↓`) is the way to a chosen place. A cycle or an unknown parent
  is a 422 with the typed text (`DESIGN.md` §10.2 "Editor pages").
* **One form, one Save** as today: the item `hash`, the title, the body and the side fields go
  together; the byte rules (`escaped_body`, `escaped_text`, `lf`, `escape_nuls`, `submitted_text`)
  apply to every field that moves beside the text. A title-only save keeps CRLF and NULs in the
  body, as now. `:w` saves the form, `:q` leaves when clean, `:q!` leaves anyway (**kept**).
* **Save and Cancel** are in the bar, side by side. Cancel goes back to the item.
* **Vim** is on by default on fine pointers (kept). The three switches live in the bar as quiet
  toggles, with the same names and memory as now.
* **Alignment (7.1).** Your sentence stops at "aligned with the". I designed for all four readings
  I could think of, and ask which one you meant (Question 1):
  1. *with each other:* text and preview start at the same top edge, end at the same bottom edge,
     with identical 36 px headers, the same inner padding (16 px) and the same font size; the
     preview's code blocks use the editor's monospace face.
  2. *in scroll:* when you scroll or move the cursor in the text, the preview follows to the
     matching place. First version: same fraction of the way down; better, by source line, if the
     Markdown renderer can give line numbers (checked in WP-137).
  3. *with the page grid:* the panes' outer edges are the gutters' edges, the same as the top bar and
     every other page; the details column's right edge is the top bar's right edge.
  4. *with the item page:* the same side column order (State, Labels, Due, Workflow, Parent) and width.
* **The preview** is rendered by the same code as the item page (one renderer, UI3-3), so a NUL
  and everything else look the same in both.
* **Without a script:** a plain `<textarea>`, the side fields as plain inputs and radios, the
  Save and Cancel as a native form; the preview is the "Preview" button of today (`POST /preview`).

### 4.5 Workflows: list and editor (item 2)

The list `/workflows` gets the table component (name, slug, stages, todos using it, [Edit]) and a
"New workflow" button; otherwise **kept**. The editor:

```
Workflows / New user account                                      ● unsaved    [Save] [Cancel]
Name [New user account                ]    Slug onboarding    Used by 2 todos
Description [Everything a new person needs in their first week              ]
┌ Stages (list) ─────────────────────────────────┐ ┌ Graph (live) ─────────────────────────────────┐
│ ┌ 1 ──────────────────────────────────────────┐│ │                                               │
│ │ Name [Request Okta PAM OPA     ] [↑][↓][✕]  ││ │  ┌───────────┐     ┌────────────┐   ┌──────┐ │
│ │ Needs  (none)                                ││ │  │Request   ●├──┬─▶│Provision   ├──▶│Send  │ │
│ │ ▸ Description  Ask in the *okta-requests*…   ││ │  └───────────┘  ╰─────────────────╯   └──────┘ │
│ └──────────────────────────────────────────────┘│ │                                               │
│ ┌ 2 ──────────────────────────────────────────┐│ │ Drag from a stage's right dot to another     │
│ │ Name [Provision Slurm account  ] [↑][↓][✕]  ││ │ stage to make it wait for it. Click a line   │
│ │ Needs  [✓ Request Okta PAM OPA]              ││ │ and press Delete to remove it. [+ Add stage] │
│ │ ▾ Description                                ││ └───────────────────────────────────────────────┘
│ │  ┌ text ──────────────┐┌ preview ───────────┐││ ┌ stage preview (sticky) ───────────────────────┐
│ │  │ Provision with …   ││ Provision with …   │││ │ the selected stage as the item page shows it  │
│ └──────────────────────────────────────────────┘│ └───────────────────────────────────────────────┘
│ [+ Add stage]                                   │
└─────────────────────────────────────────────────┘
```

**The workflow's own description** is a field of the same form (`description`, v1.2's text area,
kept, with no editor and no live preview) under the name. It is saved by the same Save, under the
same `hash`, and it follows the form's byte rule for descriptions (`escaped_text`), like every
stage description.

**Width.** Two columns at 1280 px and up: the stage list takes 45 % and the graph column 55 %,
sticky and as tall as the window (list scrolls, graph stays). At 900–1279 px the graph sits above
the list. Compact is today's single column (kept).

**Stage options are not collapsed.** Every stage is a card with its name, its needs (a row of
tick-chips of all other stages), and ↑ ↓ ✕ visible. **The description editor is collapsed** into
one line (its first line of text); opening it shows the text and its **live preview** side by
side (1280 px and up) or stacked, with the same editor field and the same preview request as
the editor page.

**The graph is edited directly.** It is the same SVG as the item page (§4.2 "Connectors"), drawn
from the form's current fields:
* *Add a dependency:* press on a stage's **right dot**, drag, release on another stage (valid
  targets light up; a drop that would close a cycle is refused and the line snaps back).
* *Remove one:* click the line (it thickens, an ✕ shows in its middle), press Delete or click the ✕.
* *New stage:* **[+ Add stage]**, or release a drag on empty space: a new stage that needs the one
  you dragged from, its name field focused.
* *Select:* click a stage; its card scrolls into view. Focus a stage with Tab (each is
  focusable) and press Enter for the same.
* *Keyboard and no script:* the needs chips on each card do the same, one box per dependency,
  and the graph redraws as you tick. The form is the fallback for every gesture.

**One decision, one Save (the form rule of v1.2 stays).**
* The whole editor is **one form with one `hash`** (the workflow file's). **Save writes the
  name, every stage's id, name, needs, order and description, in one `ops::save_workflow` with
  `Expect::Hash(hash)`.** The needs are now fields of this form (`needs_present=1`, a `stage_key` per
  row and one `need=KEY:KEY` per prerequisite); a post without `needs_present` leaves the needs as they
  are, the v1.2 shape.
* **Gestures and the ↑ ↓ ✕ buttons change the draft only** (with a script): they edit the
  form's fields and the graph is redrawn through `POST /workflows/{slug}/preview`, which writes nothing.
  So a 409 or 422 shows the form again with the typed DAG and `data-unsaved`, with nothing extra to carry.
* `:w` in any description editor saves the **whole form**; `:q` leaves when the whole form is
  clean (the DAG counts), `:q!` leaves anyway. Unchanged from §10.3 except that "the whole form"
  now includes the graph.
* **Without a script** the ↑ ↓ ✕ buttons stay native forms of their own (`/workflows/{slug}/stages`,
  `ops::edit_workflow`, each with the `hash` the page showed, **kept as in v1.2**), and the needs
  chips are part of the main form. A script turns the three buttons into draft edits.
* The graph without a script is the server's picture at the time the page was drawn.

### 4.6 The other pages

They get the frame (§2) and the common parts; nothing else is redesigned now.

| Page | At 1280 px and up |
|---|---|
| Labels `/labels` | the table component full width (pill, description, colour, items, [Edit]); the "new label" form becomes a pop-over beside the heading |
| One label `/labels/NAME` | two columns: the form on the left, the items that carry it (an Items list) on the right |
| Sync `/sync` | status on the left, conflicts on the right, each with [Restore] [Drop] side by side |
| Stage text `/items/ID/stages/SID/text` | the editor page's layout without the details column |
| Login, errors | centred card, as now |

## 5. The TUI on a big terminal (item 8)

The frame is **kept**: two lines at the bottom (key hints, status line). All panels are drawn with
`widgets::panel::Panel`, no cell is reversed, none has a background colour, colours are the sixteen
named ones, `NO_COLOR` and `ui.ascii` keep their variants. Everything below is the **wide** class
(120 columns and 28 rows or more; §1.3). Drawn here at about 100 columns for 160; the 120×40 and
160×45 frames are the ones we look at.

### 5.1 Summary

| View | What it does with extra width | From |
|---|---|---|
| Items (new; replaces Tree, Todos, Search) | filter line on top; list with columns; preview beside | 120×28 |
| Board | wider two-line cards, more columns in view, a "Selected" panel below | 120×28 (panel from 34 rows) |
| Item | Stages left; Details, Resources, Children, Links stacked on the right | 120×28 |
| Workflows | list, stages, and a right column of graph, options and description preview | 120×28 |
| Editor | **kept:** the preview already sits beside the text from 100 columns, `F2` toggles it | 100 columns |
| Sync | conflict list left, detail right | 120×28 |
| Help | key groups in two columns | 120×28 |

### 5.2 Items

```
╭ Filter ────────────────────────────────────────────────────────────────────────────────────────╮
│ / slurm_            kind:todo  state:open  #hpc  due:any  sort:tree                  12 of 31  │
╰────────────────────────────────────────────────────────────────────────────────────────────────╯
╭ Items ───────────────────────────────────────────────────╮╭ Onboard new user: A. Lovelace ───────╮
│ › ▾ • Operations                          ▰▰▱▱▱ 2/9      ││ ◐ in progress · onboarding · 2 Jan   │
│   › ◐ Onboard new user: A. Lov… doing hpc 2 Jan ▰▱▱▱▱ 1/3 ││ #doing #hpc                          │
│     ○ Provision Slurm account                            ││ ──────────────────────────────────── │
│   ▸ ○ Onboard new user: G. Hopper   hpc   —   ▱▱▱▱▱ 0/3  ││ (the body, rendered)                 │
│ ▸ • Runbooks  (muted: matches inside)                    ││ Stages 1/3                           │
│                                                          ││  ● Request ─┬▶ ◐ Provision ─┬▶ ○ Welc │
╰──────────────────────────────────────────────────────────╯╰──────────────────────────────────────╯
 / filter · # label · [ ] state · f kind · z sort · Enter open · : commands · ? help
```

* The list is the Tree with the filter applied: matches with their ancestors (muted), or a flat
  list when the sort is not `tree`. Its rows gain columns as width allows: state word, due, labels,
  progress. The preview (the Tree's today) gets 45 % at wide, 50 % from 180 columns.
* The filter line is **one line of words**: free text and `kind:todo`, `state:open`, `#label`,
  `due:overdue`, `sort:due`. Typing them and the keys below set the same thing.
* Compact (under 120×28): the Tree's compact layout with the filter line as one row above the
  list; the preview from 70 columns as today.

**Keys.** One meaning per key. In the filter line `:` is text and **`Ctrl-P` opens the command
section** (kept); everywhere else `:` and `Ctrl-P` open it.

| Key | Items | Was |
|---|---|---|
| `/` | focus the filter line; from any view go to Items and focus it | opened the Search view |
| `Enter` / `Esc` in the line | apply and go to the list / leave the line, keep the filter | (Search) |
| `Esc` in the list | clear a filter first; with none, go back | back |
| `Tab`, `S-Tab` | next, previous panel (filter, list, preview) | Todos: next tab |
| `[` `]` | previous, next state (open, active, blocked, done, cancelled, all) | unused |
| `f` | kind: any, note, todo | unused |
| `#` | filter by label (a one-line prompt) | Todos: same; Item, Board: edit labels (**unchanged** there) |
| `z` | sort: tree, best, due, updated, title | Todos: due, updated, tree |
| `0` | clear every filter | unused |
| `1` | Items | Tree |
| `2` | Items with the Todos preset (`kind:todo state:open sort:due`) | Todos |
| `h` `l`, `a A t T r e E Space s c m J K d o y` | as in the Tree | the same |

`3` and `4` do not change. The v1.1 keys `1`, `2` and `/` keep working; they land in Items.

### 5.3 Board

```
╭ Unsorted 1 ─────────╮╭ todo 1 ──────────────╮╭ doing 2 ─────────────╮╭ blocked 1 ───────────╮╭ done 0 ───────╮
│ › ○ Renew the TLS   ││   ○ Onboard new user: ││   ◐ Onboard new user: ││   ⊘ Order spare disks ││ ▸ Closed (1)   │
│     certificate     ││     A. Lovelace       ││     A. Lovelace       ││     #hardware    0/2  ││                │
│     #— 0/1 · 2 Jan  ││     #hpc  ▱▱▱▱▱ 0/3   ││     #hpc  ▰▱▱▱▱ 1/3   ││                       ││                │
╰─────────────────────╯╰───────────────────────╯╰───────────────────────╯╰───────────────────────╯╰────────────────╯
╭ Selected ──────────────────────────────────────────────────────────────────────────────────────────────────────╮
│ ○ Renew the TLS certificate · not started · simple · due 2 Jan                                                 │
│ Stages 0/1   ○ Done                                                                                            │
╰────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
 h l column · H L move card · N add · < > move column · f label · r rename · D remove · U undo · : commands
```

* Column width = the window split between the columns, 26 to 40 characters (`DESIGN.md` §9 "Board"); more columns than fit
  scroll one column at a time. Cards are two or three lines (title wrapped, then labels, progress,
  due) instead of title and a label line. The **Selected** panel (8 rows) appears from 34 rows.
* **Columns in place** (item 5): `N` add (a label prompt with the list), `<` `>` move the column,
  `D` remove it (asks), `C` its colour (kept), and new: **`f`** change which label the column is
  (a prompt with the list), **`r`** rename that label (a prompt, says how many items carry it, asks).
  `I` (set up the board and place unsorted todos) stays in the command section, behind a question.
  Writes: `ops::set_columns` with the `config` hash the view drew; `ops::rename_label` likewise.
* Undo (`U`) is **kept**: one line in the status line, as now.

### 5.4 Item

```
 Onboard new user: A. Lovelace
╭ Stages 1/3 ───────────────────────────────────────────────╮╭ Details ─────────────────────────────╮
│   › ● Request ─┬▶ ◐ Provision ─┬▶ ○ Send welcome mail      ││ State    ◐ in progress               │
│                ╰───────────────╯                           ││ Labels   #doing #hpc            #    │
│ › ● Request Okta PAM OPA   done                            ││ Due      2 Jan 2027                  │
│   Confirm the request.                                     ││ Workflow New user account            │
│   ◐ Provision Slurm account  in progress ← Request Okta…   ││ Parent   Operations                  │
│ …                                                          │╰──────────────────────────────────────╯
╰────────────────────────────────────────────────────────────╯╭ Resources 1 ─────────────────────────╮
                                                              │ [not archived] Sample account guide  │
                                                              ╰──────────────────────────────────────╯
                                                              ╭ Children 3 ──────────────────────────╮
```

The panels the view has today are re-flowed, with one new panel, **Details**: the two header
lines as rows. `Tab` visits Stages, Details, Resources, Children. The tracker's lines use the
curved rule of §4.2 in box-drawing characters (`ui.ascii` keeps its variant). The "mark done"
offer on a stage that is already done is dropped (UI3-1, folded into WP-140).

### 5.5 Workflows

```
╭ Workflows 2 ──────╮╭ Stages 3 ──────────────────────────╮╭ Graph ───────────────────────────────────╮
│ › New user account ││ › 1. Request Okta PAM OPA           ││ Request ─┬▶ Provision ─┬▶ Send welcome    │
│   Simple           ││      Ask in the *okta-requests*…    ││          ╰─────────────╯                 │
│                    ││   2. Provision Slurm account        │╰──────────────────────────────────────────╯
│                    ││   3. Send welcome mail              │╭ Options: Request Okta PAM OPA ───────────╮
│                    ││                                     ││ Name   Request Okta PAM OPA              │
│                    ││                                     ││ Needs  [ ] Provision  [ ] Send welcome   │
│                    ││                                     │╰──────────────────────────────────────────╯
│                    ││                                     │╭ Description (preview) ───────────────────╮
│                    ││                                     ││ Ask in the okta-requests channel.        │
╰────────────────────╯╰─────────────────────────────────────╯╰──────────────────────────────────────────╯
```

* Widths: list 28, stages 40 (50 from 180 columns, the Extra class), the rest for the right column (graph on top, options, description
  preview). The **options are always visible** (not behind a key); `e` opens the description in
  the editor view, which shows its preview beside the text from 100 columns (kept).
* **The DAG in the TUI is edited through the options:** focus Options (`Tab`), `Space` ticks or
  unticks a prerequisite in the checklist, and the Graph redraws at once; selecting a stage in
  the stage list or in the Graph selects the same stage (`h` `l` `j` `k` in the Graph move between nodes,
  `Enter` jumps to Options). Each TUI edit is its own write with the workflow `hash` the view
  drew (as today); the TUI has no draft form.

### 5.6 Sync and Help

Sync: the list of conflicts on the left (40 columns), the detail on the right; panning with
`Left`/`Right` stays for long lines. Help: the key groups in two columns instead of one long list;
scroll offers only what moves (UI3-5, folded into WP-141).

## 6. What changes underneath

**Routes** (`DESIGN.md` D40, §10.1). New: `GET /items` (the Items view; `POST /items` still
creates), `GET /items/{id}/peek` (fragment for the preview pane), `POST /workflows/{slug}/preview` (the
graph fragment, the same rules as `POST /preview`: session, CSRF, same origin, no-store, nothing
written). Changed: `GET /tree`, `/tree/{id}`, `/todos`, `/search` answer a redirect to `/items`;
`POST /board/columns` takes the actions `change`, `move`, `rename` besides today's; `POST
/items/{id}/labels` also takes the picker's `label` and `was` fields.

**`data-` hooks** (D41, §10.3). **Kept with the same meaning:** all of today's (`data-live`,
`data-draft`, `data-unsaved`, `data-editor`, `data-preview`, `data-editor-preview`, `data-card`,
`data-card-form`, `data-hash`, `data-column`, `data-board`, `data-closed`, `data-move-message`,
`data-advance-form`, `data-protect-open`, `data-protect-focus`, `data-stage-*`, `data-tracker`,
`data-tree-node`, `data-cancel` and the rest of the v1.1 and v1.2 lists). **New:** `data-pick`,
`data-pick-search`, `data-pick-list`, `data-pick-count` (the picker); `data-pop` (a pop-over that
closes on Esc); `data-column-handle`, `data-column-menu`, `data-add-column` (board);
`data-dag`, `data-dag-node`, `data-dag-edge`, `data-dag-port` (graph editing); `data-items`,
`data-filter`, `data-peek` (Items); `data-side` (a side column). **Changed:** the live region
`data-live="todos"` on the Todos page becomes `data-live="items"` on the Items list (the one line
in `item.js` that names it changes with it). **Gone with their markup:** the Columns settings box
(`details.board-settings`, which carried `data-protect-open`) and the Todos tab row.

**Ops.** None is added to `noted-core::ops`. Used: `set_columns`, `rename_label`, `board_init`,
`move_card` (Board); `set_labels`, `update_item`, `move_item`, `set_cancelled` (item side
column); `save_workflow`, `edit_workflow` (workflow editor). What `noted-core` gains is **one
pure query**, `ItemFilter` and `Index::items` (WP-132), with no write.

**Files.** One owner at a time for the big shared ones; the order is in `PLAN.md` M10. In short:
`base.css`, `layout.rs`, `app.rs` routes, `pages/mod.rs` and the asset lists are WP-131's alone;
`item.rs` is split by WP-131 (a pure move) into `item.rs` (show, WP-135) and `item_edit.rs`
(edit and create, WP-137); `core.js` stays frozen.

**Findings of the front-end review (WP-120, `ui-3.md`)**, three of them design decisions, and
where each is written:
1. *The workflow form is one decision:* §4.5 "One decision, one Save" and `DESIGN.md` D42.
2. *Board Undo without JavaScript:* §4.1 "Undo" (the redirect and its receipt are kept) and D40.
3. *TUI keys that change meaning by view:* §5.2 "Keys" (one meaning per key, `Ctrl-P` kept, every
   changed key listed) and `DESIGN.md` §9.

The five Low findings are folded into the package that touches the same file: UI3-1 (TUI `Space`
on a done stage) into WP-140, UI3-5 (Help scroll offers) into WP-141, UI3-3 (a NUL on the item page)
into WP-135, UI3-4 (two buttons called "Preview") into WP-137, UI3-2 (the NUL text in §10.3) is
corrected in `DESIGN.md` by this work package.

**Tests.** Rust page tests: each page package changes its own and reports old and new invariant
(`DESIGN.md` §11, "Changed (v1.3)"). The Chromium suite (97 check sites, 845 cells) is opt-in and
is repaired once, by WP-142, a different model. My estimate of the damage: **board** (9 sites)
and the three `flow.move-to` sites, because the toast and the column header replace the message
and the settings box; **item, sidebar, resource, back** (16 sites) and **flow.advance** (6),
because the side column and the `/todos` redirect move things; **editor** families (`mount`,
`preview`, `editor`, `vim`; about 38 sites and most of the Vim cells) only through their helpers
(`vimEditPage`, `previewPage`, `cspTab`), because the hooks stay but the window default of 1280 px
now shows three panes and the switch row moves. Expect 150 to 300 of the 845 cells red on the first run, most from
six helper functions. The Rust tests stay green throughout; the opt-in run is red until WP-142.

## 7. Order of work and size

Sizes are agent hours of one worker (reading, building, looking, the gates), not elapsed time.
The owner sees **batches**; the plan and the contract name the same work as **waves**:
batch 1 = waves 1 and 2 (WP-131 and WP-132, then WP-133 to WP-136), batch 2 = wave 3 (WP-137 to
WP-140), batch 3 = wave 4 (WP-141 to WP-143). `docs/PLAN.md` M10 has the table and the order, and
`DESIGN.md` §11 "Changed (v1.3)" names each package's tests by its wave; where they differ from
this file, they win.

| Batch | You see | Packages (hours) |
|---|---|---|
| **1** | the new frame and look, the Board with in-place columns and the small Undo, the item page with the side column and curved connectors; the TUI's Items view on a big terminal | WP-131 shell (7) → then in parallel WP-133 connectors (4), WP-134 Board (7), WP-135 item page (8), WP-136 TUI frame and Items (8); WP-132 Items query (3) runs beside WP-131 |
| **2** | the editor page, Items in the browser, the workflow editor with the live DAG; the TUI Board and Item on a big terminal | WP-137 editor (6), WP-138 Items (6), WP-139 workflow editor (8), WP-140 TUI Board and Item (6) |
| **3** | the TUI workflow editor, Sync and Help wide; the browser suite green again; polish and README pictures | WP-141 TUI Workflows, Sync, Help (6), WP-142 browser suite (10), WP-143 final look and docs (5) |

**Total about 115 agent hours** (the plan, `docs/PLAN.md` M10, has the sizes; the first estimate
here was 66 and the work packages turned out larger once the test damage was counted). With
four workers at a time, three batches: about 15 hours to the end of batch 1, 11 for batch 2 and
12 for batch 3, plus your reviews between them. Phone and small terminal come after batch 3,
with you.

**Resources (§9, §10) are in those numbers**: 31 of the 115 hours. The part of it that is not in
the table above: WP-145 `edit_resource` (2) and WP-146 file resources in the core (9) run beside
batch 1 and you do not see them; WP-135 stays at 8 hours and keeps the Resources panel as it is,
with room in each row for the buttons; add, edit and delete of a link in the browser are a small
package of their own in batch 2, WP-135b (3); WP-140 grows from 6 to 8 and brings the same keys
in the TUI; WP-147 attach, open and download a file in the browser (7) is in batch 2 as well;
WP-148 files in the TUI and the CLI (7) in batch 3; WP-142 gains one hour and WP-143 a
paragraph of the README. Batch 1 does not wait for any of it. The questions it adds are
Q22 to Q29 of `DESIGN.md` §12.

## 8. Questions for the owner

Each has a default; I build the default unless you say otherwise. They are Q15 to Q21 of
`docs/DESIGN.md` §12, in this order (1 is Q15, … 7 is Q21).

1. **7.1 is cut off after "not alinged with the …".** Which did you mean: the other pane, the
   scroll, the page grid, or the item page? *Default: all four (§4.4).*
2. **Items preview pane** (1280 px and up, needs the script): do you want it? It is the last item
   of WP-138. *Default: build it; cut it if it slips.*
3. **Dropping a no-script fallback** (drag of columns, graph gestures, picker search) would save
   about 6 hours in all. *Default: keep every fallback.* Nothing is dropped unless you say so.
4. **Renaming a column's label from the Board** renames it on every item that carries it (the
   count is shown first and it asks). *Default: allowed from the column menu; also in the Labels page.*
5. **A search field in the top bar** that goes to Items. *Default: yes.*
6. **TUI "wide" starts at 120 columns × 28 rows** and the Board's Selected panel at 34 rows.
   *Default: as stated.* The old layouts stay below.
7. **Old addresses `/tree`, `/todos`, `/search` and the keys `1`, `2`, `/`** redirect for good.
   *Default: keep the redirects for ever (they cost nothing).*

## 9. Resources: add, edit, delete, and files (D43 to D45)

You asked for three things: the same actions in the TUI and the browser (§10), add, edit and
delete of resources in both, and a file (a PDF, slides) as a resource, attached by upload in the
browser and from a local path in the TUI and on the command line. Today a link can be added
and archived in the browser only, a link's note can be edited in both, and nothing can be edited
or deleted anywhere. A file is a new kind of resource, next to the link (D44).

### 9.1 The web: the Resources panel (item page, main column, 1280 px)

```
┌ Resources (3) ───────────────────────────────────────────────────────────┐
│ Link   sacctmgr manual                                                    │
│        slurm.schedmd.com · archived 14 Dec                                │
│        [Open ↗] [Archived copy] [Note] [Edit] [Delete]                    │
│ ───────────────────────────────────────────────────────────────────────── │
│ File   Kickoff slides.pptx                                                │
│        PowerPoint · 2.4 MB                                                │
│        the version after the review                                       │
│        [Open] [Download] [Note] [Edit] [Delete]                           │
│ ───────────────────────────────────────────────────────────────────────── │
│ File   Budget 2027.pdf                                                    │
│        PDF · 1.2 MB                                                       │
│        [Open] [Download] [Note] [Edit] [Delete]                           │
│                                                                           │
│ [Add link]   [Attach file]                                                │
└───────────────────────────────────────────────────────────────────────────┘
```

* **One card per resource**, `id="resource-{rid}"`, kind word first (*Link*, *File*), then the
  name, muted under it the host (a link) or the type and size (a file), then the note as
  Markdown, then **the buttons side by side in one row** (they wrap below 600 px). *Open* of a
  link is the address in a new tab; *Open* of a file is `/blobs/{sha256}`, which the browser
  shows for a PDF, an image and plain text and downloads for everything else (DESIGN §8); *Download*
  is the same address with the `download` attribute. *Delete* is the one danger button.
* **The panel is always there**, with no card: "No resources yet." and the two buttons.
* **Edit, Delete, Add link and Attach file are pop-overs (§3), each with its own form and its own
  item `hash`.** None needs a script; a 409 draws the page with that pop-over open and the typed
  text. A file whose bytes or description are not in the store yet shows "not here yet" in place of
  the type and has no *Open* and *Download*.

```
┌ Edit link ─────────────────────────┐   ┌ Delete ────────────────────────────┐
│ Address [https://slurm.schedmd… ]  │   │ Remove this file? The file stays   │
│ Title   [sacctmgr manual        ]  │   │ in the store.                      │
│ Changing the address removes the   │   │ [Remove]  [Cancel]                 │
│ archived copy.                     │   └────────────────────────────────────┘
│ [Save]  [Cancel]                   │
└────────────────────────────────────┘
┌ Attach file ───────────────────────────────────────────────────────────────┐
│ Name (optional; empty: the file's name)  [                                ] │
│ File  [Choose file]  kickoff.pptx                                           │
│ Up to 64 MiB. The file is stored in the store and syncs with it.            │
│ [Attach]  [Cancel]                                                          │
└─────────────────────────────────────────────────────────────────────────────┘
```

A file *Edit* holds the title only; a link's holds the address and the title, and the sentence
about the archived copy appears only when the link has one (DESIGN §5.4 `edit_resource`; Q26).

**When an upload is refused** the page is drawn again with the *Attach file* pop-over open, the
reason above the form and the typed name kept; the file input cannot be filled again by a page, so
it says so:

```
┌ Attach file ───────────────────────────────────────────────────────────────┐
│ ⚠ kickoff.mov is larger than 64 MiB. Choose a smaller file.                 │
│ Name  [Kickoff recording        ]   (kept)                                  │
│ File  [Choose file]  none — choose the file again                           │
│ [Attach]  [Cancel]                                                          │
└─────────────────────────────────────────────────────────────────────────────┘
```

The same frame carries "the item changed; the file is stored, choose it again and attach" for a
stale hash, "choose a file" for an empty one and "busy, try again" when two uploads already run.
No progress bar in the first cut: the form is complete without a script (a bar is a later `data-upload`
script, DESIGN §10.2).

### 9.2 The TUI: the Resources panel and its prompts (Item view, 160×45)

```
┌ Resources ───────────────────────────────────────────────────────────────┐
│ ▸ link  sacctmgr manual                      slurm.schedmd.com  archived  │
│   file  Kickoff slides.pptx                  PPTX               2.4 MB    │
│   file  Budget 2027.pdf                      PDF                1.2 MB    │
│   file  Old plan                             not here yet                 │
└───────────────────────────────────────────────────────────────────────────┘
 a add link   f attach file   r edit   e note   d remove   o open   O view   s save   x archive
```

The last line is the command section, which lists only what acts on the selected row (`x`
archive is missing on a file, `o O s` on a file whose bytes are not here). The panel is drawn with
no resource too: "No resources. a adds a link, f attaches a file." The prompts are one line each
and `Esc` cancels:

```
attach file — path: ~/Downloads/kickoff.pptx▏
title (empty: the file's name): ▏
```

Messages (status line): `attached r2k9vd: Kickoff slides.pptx`, `no such file: ~/x.pptx`,
`~/big.mov is larger than 64 MiB`, `~/Downloads is a directory`, `changed meanwhile; the file is
stored, press f again`. Removal asks first (`remove file Kickoff slides.pptx? The file stays in
the store. y/n`). Every row names its kind in words, so the panel reads without colour,
under `NO_COLOR` and with `ui.ascii` (`>` for `▸`). On a small terminal the panel is the same list
without the host or the size column. The keys, the requests and the rules are DESIGN §9
"Resources".

### 9.3 The command line

`noted attach REF FILE [--title TEXT]` and `noted unlink REF RESOURCE`, one line each in
`noted --help`; `show` lists a file as `r2k9vd file Kickoff slides.pptx PowerPoint 2.4 MB`
(DESIGN §6). The command line is not a front end in the sense of D43 and gets only these two.

### 9.4 What I decided for you, and what it costs

* **A file is stored as a blob and named by the item** (not copied into the item): the item stays
  a small text file, the bytes sync once however many items name them, and an older build refuses
  such a store instead of losing the reference (D44, DESIGN §4.7). v1.2 is not released, so no
  schema 3 is needed.
* **The bound is 64 MiB**, the bound sync already has (Q22). A browser upload is a multipart form
  (D45), which needs one new library, `multer`, through a feature of `axum` that is already a
  dependency (Q27).
* **Deleting a file resource keeps its bytes** (Q23), because nothing can tell across devices that
  no other item refers to them. The confirmation says so. The cost is disk on every device and the
  server for good, and the owner cannot get it back by deleting under `blobs/` (sync fetches it
  again, and a push can stop); a clean-up command is a later package that the owner may ask for
  (Q23).
* **Changing a link's address drops its archived copy** (Q26): the copy shows the old page.
* **Which types open in the browser** (Q24): PDF, the common image types, plain text and HTML, all
  inside the same sandbox as archives today. Everything else, SVG and Office files included, is a
  download.
* **The TUI opens a file** with `O` through a private temporary copy and the system viewer, only
  for a short list of types (PDF, images, text, Office files, zip), because the stored name must
  not choose what the system runs (Q25); for every other type `s` saves a copy. With `o` it shows
  text in the preview that archives already have.

## 10. Parity: what each front end can do today (D43)

D43: an action that one front end offers on an item, a stage, a resource, a label, the board or a
workflow, the other offers too, through the same `noted_core::ops` function, with the same
version check and the same refusals. The shape (a key against a form, a drag against a button)
may differ. **Exempt**, because the medium decides: dragging, `$EDITOR`, the sign-in and sign-out of
the dashboard, the live previews, the graph and the peek, and the copy of a link (OSC 52 in the
terminal, the clipboard in a browser). The command line is not a front end here and offers more
(`init`, `remote`, `token`, `doctor`, `export`, `archive --all`, `serve`): it is listed nowhere below.

The table is read from the code at `5711376` (the routes of `app::page_routes`, the keys of
`keymap::BINDINGS`, the `OpRequest` that a view sends). **A package that adds or removes an
action changes its row in the same commit, and its reviewer checks the table against the code.**
"M10" in the last column means a package that is already in the plan for another reason.

| # | Action | Web | TUI | Closed by |
|---|---|---|---|---|
| 1 | Create a note or a todo | `POST /items` | `a` `A` `t` `T` | — |
| 2 | Edit the title; the body | item form; editor page | `r`; `e` (`E` is exempt) | — |
| 3 | **Set or clear the due date** | item form, side column | **no**: shown, never edited (no view sends `ItemPatch.due`) | gap G1 |
| 4 | Labels of an item | `POST /items/{id}/labels` | `#` | — |
| 5 | Move under another parent; reorder | `POST /items/{id}/move` | `m`; `J` `K` | — |
| 6 | Delete (with the subtree or reparenting) | `POST /items/{id}/delete` | `d` | — |
| 7 | Cancel or reopen a todo | `POST /items/{id}/state` | `c` | — |
| 8 | Filter, search, sort | `/tree`, `/todos`, `/search` | `1` `2` `/` | M10 (both become Items) |
| 9 | Stage: add, rename, remove, reorder | `POST /items/{id}/stages` | `a` `r` `d` `J` `K` | — |
| 10 | Stage: needs; status; tick; advance | `…/stages`, `…/stages/{sid}`, `…/advance` | `n`; `s`; `Space` | — |
| 11 | Stage: note of several lines | `…/stages/{sid}/text` | `e` | — |
| 12 | **Resource: add a link** | `POST /items/{id}/resources` | **no**: `OpRequest::AddResource` exists, no key sends it | WP-140 |
| 13 | Resource: archive a link | `…/resources/{rid}/archive` | `x` | — |
| 14 | Resource: edit its note | `…/resources/{rid}/note` | `e` | — |
| 15 | **Resource: edit a link's address or title** | **no** | **no** | WP-145 (op), WP-135b, WP-140 |
| 16 | **Resource: delete** | **no** | **no** (`OpRequest::RemoveResource` exists, no key) | WP-135b, WP-140 |
| 17 | Resource: open a link; read an archived copy | link; `/blobs/{sha256}` | `o` (system browser; verified preview, `s` saves) | — |
| 18 | **Resource: attach a file** | **no** | **no** | WP-146, WP-147, WP-148 |
| 19 | **Resource: open or save a file** | **no** | **no** | WP-147, WP-148 |
| 20 | **Resource: edit a file's title or note; delete a file** | **no** | **no** | with 15, 16 |
| 21 | Label: define, set its colour | `POST /labels`, `POST /labels/{name}` `save` | `C` on the Board (a column's label) | — |
| 22 | **Label: describe it; define one that is no column** | `…/labels/{name}` `save` | **no** | gap G2 |
| 23 | **Label: rename** | `…/labels/{name}` `rename` | **no**; from WP-140 `r` on a column's label only | gap G3 (open for a label that is no column) |
| 24 | **Label: delete** | `…/labels/{name}` `delete` | **no** | gap G4 |
| 25 | Board: set up; add, remove, move a column | `/board/init`, `/board/columns` | `I`; `N` `D` `<` `>` | — |
| 26 | **Board: rename or change a column's label** | **no** | **no** | M10 (WP-134 web, WP-140 TUI) |
| 27 | Board: move a card; undo | `POST /items/{id}/card` | `m` `H` `L` `J` `K`; `U` | — |
| 28 | **Board: filter by a label** | query `tag` | **no** | M10 (WP-140 `f`) |
| 29 | Board: show or hide closed cards | `<details>` per column | `z` | — |
| 30 | Workflow: read; stages (add, rename, describe, needs, reorder, remove) | `/workflows`, `POST /workflows/{slug}/stages` | Workflows view | — |
| 31 | **Workflow: create; edit its name and description** | `POST /workflows/{slug}` | **no** (only the command line: `noted workflow new`) | gaps G5 (create), G6 (name, description) |
| 32 | Sync now; status; restore or drop a parked conflict | `/sync`, `/sync/run`, `/sync/conflicts/{id}` | `u`, `S`; `R`, `d` | — |

**Count.** 13 rows have a gap (in bold): 6 about resources (12, 15, 16, 18, 19, 20), 2 outside
resources that M10 closes anyway (26, 28) and 5 outside resources that nothing closes (3, 22,
23, 24, 31). In numbers:

* **Resources: 6 rows, closed by this plan** (WP-145 to WP-148, with the link parts in WP-135b
  and inside WP-140).
* **Outside resources and already planned for another reason: 2 rows** (26, 28), closed by WP-134
  and WP-140 as the plan stands.
* **Outside resources and not closed: 6 gaps**, all of them *the browser can, the TUI cannot*:
  **G1** due date (row 3), **G2** a label's description, and a label that is no column (22),
  **G3** rename of a label that is no column (23; partly closed by WP-140), **G4** delete of a
  label (24), **G5** create a workflow (31), **G6** edit a workflow's name and description (31).
  Nothing is *the TUI can, the browser cannot*, except what is exempt above.

I have **not** designed the closing of G1 to G6: the owner's request was about resources, and
each is a small prompt and an `OpRequest` of an op that already exists (about 7 agent hours in all:
the due date 1, the labels 3, the workflows 3). It is Q29; the default is a later round with you.
Nothing in M10 refuses to ship because of them.
