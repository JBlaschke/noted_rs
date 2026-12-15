# Front-end review for the v1.1 rework

The owner asked for this review on 2026-12-15, after the local v1 release: the dashboard and the
TUI work, but both are thin form-and-list layers over the store. Reviewed at `37caa4e`. The
dashboard was rendered with headless Chrome from `target/debug/noted` against a copy of
`tests/fixtures/store-basic` at 1280 px and 390 px; the TUI was read from its code and its
committed snapshots. Nothing here is a defect against the v1 contract: v1 specified these pages
and frames. The findings are what the contract change of D23–D26 (`DESIGN.md` §2) answers.

Targets named by the owner: the look of the Ticket Tracker (cards, pill badges, pill filters, a
header with the navigation), and GitLab's boards and issue pages (cards in columns; parent,
child items and linked items shown as such).

For the TUI the owner named the terminal interfaces of Codex, Claude Code and OpenCode as the
look and feel to aim for (D23, `DESIGN.md` §9 "Model").

Decisions of the owner: a status board first (D24); a text-area dependency for the TUI editor
(D25); the 44 px rule only for touch (D26).

## Reproduction

```sh
cargo build --locked
scratch=$(mktemp -d) && cp -R tests/fixtures/store-basic "$scratch/store"
target/debug/noted --store "$scratch/store" serve --bind 127.0.0.1:0     # dashboard
target/debug/noted --store "$scratch/store" tui                          # TUI
```

The todo used below is `01M9SY6DNVZS8JAG15ZS5YMNRZ` ("Onboard new user: A. Lovelace").

## Dashboard

| Id | Where | Finding | Closed by |
|---|---|---|---|
| UX-1 | `/todos` | No overview: every todo is drawn with its full stage editor, so one four-stage todo is about 1,150 px tall. No due date, tags, current stage or parent on the list. | WP-81 |
| UX-2 | `/todos` | Tag and Workflow filters are free-text inputs; View and Sort show the stored lower-case values. | WP-81 |
| UX-3 | all | There is no board: nothing shows at a glance which todos are open, in progress, blocked or done. | WP-81 |
| UX-4 | item page | The stage controls come first and take a heading, a `<select>`, "Set status", "Done" and "Edit stage" each; the body starts below about 850 px. | WP-81, WP-82 |
| UX-5 | item page | The parent appears only in the breadcrumb. Children and backlinks are plain bullet lists at the bottom without state or progress; "Add child" is in a separate "Organize" section at the very end. | WP-82 |
| UX-6 | item page | Statuses are shown as `not_started` and `in_progress`; tags are comma text; the label reads "open This todo:"; the breadcrumb has a stray gap after "Tree". | WP-80, WP-82 |
| UX-7 | item page | "Archive link" is offered for a link that already has an archived copy. The "Archive now" checkbox is stretched to 44 × 44 px by the global minimum-size rule. | WP-80, WP-82 |
| UX-8 | item page | The parent `<select>` of "Move" lists every item with its ULID. | WP-82 |
| UX-9 | `/tree` | A bare list of underlined links with progress bars: no kind or state, no due dates or tags, no action on a row. At desktop width the page is mostly empty. | WP-82 |
| UX-10 | sidebar tree | From 900 px each progress bar wraps onto its own line, and the current item is not marked. | WP-80 (the sidebar tree is removed) |
| UX-11 | edit form | The body field is four lines high; no preview, no "Cancel"; the due date is a text input. | WP-82 |
| UX-12 | new-item form | The workflow is a free-text slug field and is shown for a note too. | WP-82 |
| UX-13 | `/workflows` | A bullet list, a "Workflow slug" field and "Open editor". | WP-83 |
| UX-14 | frame | The top bar holds only the title and "Sign out"; the bottom tab bar is the only navigation on a desktop too. | WP-80 |
| UX-15 | stylesheet | `app.css` is 4 KB: no cards, badges or status colours. The 44 px rule applies with a mouse too, which makes every page chunky and misaligns "Done". | WP-80 |
| UX-16 | every page | Each handler calls `Index::build`, eleven call sites, although `AppState` keeps an index; the Todos page then loads every todo file again. At 10,000 items that is the 1.4 s of CONF-7 on each page view. | WP-80 (the index), WP-81 to WP-83 (its use) |
| UX-17 | `app.js`, `tests/browser.mjs` | Both select by the classes of the current markup (`.todo-stages`, `.stage-row`), so any redesign breaks them. | WP-80, WP-84 |

## TUI

| Id | Where | Finding | Closed by |
|---|---|---|---|
| UX-20 | body | No editor: `e` suspends to `$VISUAL`/`$EDITOR`/`vi` on a draft of the whole file. Prompts are one line. | WP-85, WP-86 |
| UX-21 | theme | `Theme` has reverse, dim and three colours. No header and no visual hierarchy: nothing is bold or dim on purpose, the selection is a reversed row, and the current view is not shown anywhere. | WP-85 |
| UX-22 | Tree | A row is one unstyled string, so the status colours never appear in the tree. | WP-87 |
| UX-23 | Item | A flat run of lines: the section names ("Body", "Resources", "Links") look like content, the title is not bold, sections have no space between them. Links and children are ids or bare titles without state. | WP-87 |
| UX-24 | Markdown | A `noted:` link shows the raw ULID, an autolink is printed twice ("url (url)"), and lines are cut in the middle of a word (`theme::wrap`). | WP-85 |
| UX-25 | footer | The status line lists nothing for the current view (`a`, `t`, `e`, `Space`); a message replaces what little is there. | WP-85 |

## Not in this rework

* One board column per workflow stage, and drag and drop: the index knows the current stage by
  name only and templates have no stage ids, so this needs a format change and a new operation
  (WP-90, not scheduled).
* Offline use in the phone browser (WP-73) and code highlighting (WP-70) stay optional.
