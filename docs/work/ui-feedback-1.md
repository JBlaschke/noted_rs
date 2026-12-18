# Owner's UI feedback, round 1 (2026-12-18)

Given by the owner after looking at the preview of `main` at `e24ac35` (both front ends merged, demo
store copied from `tests/fixtures/store-v12`). The text below is the owner's, unedited. It is the
input of the desktop-first rework (M10); it is not a contract. Where a sentence is cut off, it was cut
off in the message.

## Priorities stated before the feedback (same day)

> Vim should be on by default -- in order to speed up things, we can compromise and have a
> feature-incomplete vim; leaving some more advanced vim features to future implementations

> Moreover there are still many many rough edges on the UI. I would like to be able to review the
> next "version" so I can give feedback on the UI. Many of the things you're working on are in
> service of hardening the backend. I would like to defer that until the frontend is usable (e.g. by
> having a decent UI). Backend improvements can happen during beta testing.

## The feedback

> Ok here is some feedback on the UIs (both web and TUI). Overall they are still quite ameteurish,
> and this is to improve that.
>
> 1. In general I think it's trying to be both desktop and phone at once. Let's split that up. The
>    desktop version needs to be able to make use of the whole screen.
> 2. The workflow editor should let you see and edit the DAG directly. The Worfklow editor is also
>    really long and narrow (trying to apply the phone layour to the desktop?). Make better use of
>    horizontal space. Same goes for the TUI. Only use narrow layour on narrow terminals. When
>    editign the workflow, show a live DAG preview. Don't collapse "stage uptions". Instead collapse
>    the description editor (which also should have a live MD preview).
> 3. Tree, search, and todos should be merged into one itneractive veiw -- like the gitlab projects
>    area.
> 4. In "board" the undo message is huge and jumps to the top. Make it unintrusive.
> 5. The columns, "place unsorted todos by their state" and filter should make better use of
>    horizontal space. Use the same approach as gitlab: instead of having a clunky settings thingie
>    for where which column goes, lets make each column editable (i.e. which filter, etc) and and
>    option to add remove and drag columns
> 6. The item/todo viewer is also clunky:
>    6.a The DAG preview should make sure of curved connectors to curve past existing elements --
>    the current view had straight jagged lines.
>    6.b adding labels (and their remove buttons) is clunky. Just have a label list which can be
>    edited (clicking on it drops down a searchable lable list  -- remove labels by unselecting
>    them) like gitlab
>    6.c same deal with editing dule date. Also save and cancel buttons are stacked not side by
>    side -- which looks bad
>    6.d move menu equally clunky
> 7. the editor should look more like hackmd -- right now title, kind, workflow, labels, due date
>    are all on top of each other making bad use of horizontal space. Instead they should be off to
>    the side (except on phone). Again like with Gitlab or Github issues. Or like hackmd
>    7.1 The markdown editor and live preview are not alinged with the
>
> Most of these comments are for the web interface. The TUI, while fewer issues with alignment etc
> also doesn't make good use of horizontal space. On smaller terminal screens your minimalist
> layour works well. But on bigger screens it's a waste of space. In general let's use this
> approach: make the desktop web browser + the TUI on a big terminal look good. And then we can
> work togther how to make it work on phone + little terminal

## How it is read (the orchestrator's reading; the owner corrects it)

* **Order of work:** the desktop browser (1280 px and wider) and a big terminal (120×40 and wider)
  are designed and built first. A phone and a small terminal keep working (nothing is lost or
  unreachable there) but are not polished in this round; they are worked out with the owner after.
* **1:** one set of pages and URLs, two layouts: a desktop layout that uses the whole width (several
  panes side by side), and the present narrow layout below a breakpoint.
* **3:** one "Items" view in each front end: a filter bar (text search, kind, state, label, sort) over
  the collapsible tree; a filter shows the matches with their parents; "Todos" becomes a preset of
  that filter.
* **5:** no separate column settings: each column's heading edits that column (name, label filter),
  with add, remove and drag to reorder, as on a GitLab issue board.
* **6.b–6.d, 7:** labels, due date, workflow, kind and Move live in a right-hand side column, each
  a compact value that opens a small pop-over (searchable where it is a list), as on a GitLab or
  GitHub issue; the editor page is the text and its preview side by side with that side column.
* **7.1** is cut off after "not alinged with the"; asked.

## Added later the same day: resources

The owner's text, unedited:

> Also i just noticed that it's not clear if the TUI can edit / add resources. For the record, I
> would like to have feature parity between the TUI and the web interface (so in this case I would
> like to be able to edit, add, and delete resources. While I am talking about resources, I would
> like to be able to upload file artefacts (e.g. pdfs, presentations, etc) to the resources
> section. That should be reasonably easy to realize as the project is just a file system folder

### What the code does today (orchestrator's reading at `d1b48b3`, not a contract)

A resource is a link: `[[resources]]` with a required absolute `http(s)` `url`, optional `title`
and `note`, and an optional archived copy (`archive`, a content-addressed blob).

| | add a link | edit URL or title | edit the note | delete | archive | attach a file |
|---|---|---|---|---|---|---|
| `noted_core::ops` | `add_resource` | no op | `set_resource_note` | `remove_resource` | `set_archive` | no |
| CLI | `noted link` | no | no | no | `noted archive`, `link --archive` | no |
| Web | `POST /items/{id}/resources` | no | the note page | no route | yes | no |
| TUI | no view sends `OpRequest::AddResource` | no | `e` on a resource | no view sends `OpRequest::RemoveResource` | `a` | no |

For file artefacts the store already has what holds the bytes: blobs up to 64 MiB
(`limits::MAX_BLOB_BYTES`) with a description (media type, file name), carried by sync and served
at `GET /blobs/{sha256}` in a sandbox (a PDF is shown inline). What is missing: a resource that
is a file and not a link (`url` is required, and an item without it does not parse, so this is a
change of the stored format), an upload in the browser (a multipart form; `axum`'s `multipart`
feature is not enabled), and adding a local file from the TUI and the CLI.

**Requirement recorded:** the TUI and the web dashboard offer the same actions (parity is the
rule, resources the first case): add, edit and delete a resource in both, and attach a file as a
resource in both. Design: WP-144.
