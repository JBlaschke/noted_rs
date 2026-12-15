# WP-60(d) — Terminal and dashboard review

Reviewed the integrated M4/M5 milestone `cb7b592` on macOS against `DESIGN.md` §§2, 6, 9,
10.2, 10.3 and 11. I used the built binary with isolated stores, native keyboard PTYs, Chromium
at phone and desktop widths, and the native macOS WebKit engine at 390 CSS px. The findings below
distinguish required behavior, usability judgments and a test reliability issue. High denotes
unrecoverable user work; medium denotes an interrupted workflow or a destructive decision with
an unclear default; low denotes a localized layout, clarity or test reliability issue.

## Reproduction setup

Run from a clean checkout. Use a fresh scratch copy for each finding unless noted.

```sh
cargo build --locked
noted="$PWD/target/debug/noted"
scratch=$(mktemp -d)
cp -R "$PWD/tests/fixtures/store-basic" "$scratch/store"
store="$scratch/store"
```

For dashboard reproductions, run `"$noted" --store "$store" -v serve --bind 127.0.0.1:0`
and open the printed loopback address in a fresh browser profile. The fixture needs no password
on loopback. Leave the server running for the reproduction and use the same `noted` and `store`
paths in a second terminal when a second writer is needed. For PTY reproductions, start
`"$noted" --store "$store" tui` in a terminal.

## Contractual findings

### UI-1 — Medium — The enhanced stage form hides its stale-save comparison

**Observed:** The first click gets HTTP 409, leaves the selected value and its old hash intact,
and says `changed elsewhere — reload to see the current version`. No current version or recovery
form is shown. Reloading discards the pending selection. A second click on the same **Set status**
button navigates to the proper 409 comparison. With JS off, the comparison appears on the first
click. `crates/noted-server/assets/app.js` handles 409 by ignoring the returned HTML and switching
future submissions to native navigation.

**Required:** §10.2 says a stale save displays the user's input next to the current version. The
enhancement in §10.3 should preserve the native form's recovery on the failing submission.

**Reproduce:** In a JS-enabled tab open the Lovelace todo (`/items/01M9SY6DNVZS8JAG15ZS5YMNRZ`).
In the **Provision Slurm account** stage (`p7m2xa`), select `blocked` but do not submit. In a second tab
at the same URL click **Done** on that same stage; confirm it now says `done`. Back in the first
tab, click **Set status** once and inspect the banner, unchanged selection and HTTP 409 in the
Network panel. Click again and compare the new page's **Submitted change** and **Current version**.

### UI-2 — Medium — A move draft is lost when its item was removed

**Observed:** A native move after deletion responds with a bare 404 and drops the selected
parent. The guard loads the item with `?` before handling the form hash in
`crates/noted-server/src/pages/item.rs::move_item`. The regular edit and resource forms already
handle the analogous missing-current case explicitly.

**Required:** Under D9 and §10.2 an observed version that's gone is a stale save: show 409 with
the submitted input and explain there is no current item.

**Reproduce:** Run `id=$("$noted" --store "$store" add 'Disposable move')`. Disable JS and open
`/items/$id`. In **Organize**, choose **Cluster operations** as **New parent**. Run
`"$noted" --store "$store" rm "$id"` in the second terminal. Click **Move** on the still-open page.
The response says `not found`, with no selected parent or recovery context.

### UI-3 — Low — A Markdown table requires horizontal scrolling at 320 px

**Observed:** At 320 CSS px the page and `main` fit the viewport, but the rendered Markdown
region scrolls horizontally. An eight-column table with linked cells measured 296 px visible and
386 px of scroll content in Chromium. `app.css` gives anchors a 44 px minimum and makes
`.markdown` an overflow container; the general layout test measures the root and `main`, not
the nested scroller.

**Required:** §10.3 says no horizontal scrolling at 320 px. If wide content is intended to be an
exception, define that exception explicitly and make the overflow discoverable on a phone.

**Reproduce:** At a 320 px phone width, use **Edit item** on any note and paste the following
Markdown. Save and swipe the table sideways, or inspect
`[document.querySelector('.markdown').clientWidth, document.querySelector('.markdown').scrollWidth]`.

```markdown
| Area | Owner | Date | Status | Ticket | Budget | Notes | Result |
| --- | --- | --- | --- | --- | --- | --- | --- |
| [Area](/tree) | [Owner](/tree) | [Date](/tree) | [Status](/tree) | [Ticket](/tree) | [Budget](/tree) | [Notes](/tree) | [Result](/tree) |
```

### UI-4 — Low — Search advertises Help but consumes `?`

**Observed:** The Search view's footer advertises `? help`, but `?` is inserted into the search.
`1`, `2`, `S` and `q` are also passed through to the query. Keeping characters available for
search is useful, but leaving Search first only gets you the preceding view's Help. The keymap
marks Help global while `crates/noted-tui/src/views/search.rs` handles printable keys first.

**Required:** §9 defines a Help view for the current view and binds it to `?`. Reserve a Help key
that works in Search, or document and display a Search-specific binding if `?` stays query text.

**Reproduce:** Start the TUI, press `/`, then `?` while the footer advertises it. The first row
becomes `/ ?`. Press `Esc` and then `?`: Help opens for Tree, not Search.

## Usability findings

### UI-5 — High — A stale external edit deletes the user's full-file draft

**Observed:** The TUI correctly rejects a save when another writer changes the item in the
editor's absence, then immediately removes the temporary file. Its message says the item changed
in the meantime. The file no longer exists and there is no path to reopen, copy or compare the
user's work. `crates/noted-tui/src/app.rs::edit_draft` only reopens validation failures. §6
specifically promises a reopen for invalid drafts and protects the stored item on a stale save;
it does not explicitly promise retention of stale drafts. The impact is loss of the entire
unsaved contribution, even when the other edit touched only a resource.

**Expected for recovery:** Keep a retrievable draft or offer to reopen/export it before discarding
it; keep the original precondition until the user deliberately reconciles the edits.

**Reproduce:** Create a single-note store and open the editor:

```sh
draft_store="$scratch/edit-race"
"$noted" --store "$draft_store" init
id=$("$noted" --store "$draft_store" add 'Draft race')
VISUAL=vi "$noted" --store "$draft_store" tui
```

Press `e`, append a unique line, and use `:f` to note the draft path before closing. In another
terminal, using the same paths and id, run
`"$noted" --store "$draft_store" link "$id" https://example.invalid/ --title 'Other edit'`
(no archive). Save and exit the editor. The resource remains on the real note, the appended line
is missing, the path reported by `:f` is gone, and the TUI offers no recovery.

### UI-6 — Medium — The delete prompt silently treats Enter as Yes

**Observed:** The prompt shows `[y] yes   [n] no` without an indicated default. Enter confirms,
including for recursive deletion in Tree. `crates/noted-tui/src/widgets/prompt.rs` applies this
generic confirmation behavior. §9 requires confirmation but does not specify the default.

**Expected for clarity:** Make a destructive confirmation explicitly affirmative, or visibly
indicate the default and make the default non-destructive.

**Reproduce:** In a disposable copy, put the Tree cursor on **Cluster operations**. Press `d` and
read the prompt, then press Enter without typing `y`. Cluster operations and its subtree vanish.

### UI-7 — Low — Following an item link loses the source item in Back navigation

**Observed:** `o` correctly follows a `noted:` link from Item to Item. `Esc` takes the reader back to
the earlier Tree or Search view, losing the source item's scroll and selected link. The history in
`crates/noted-tui/src/app.rs` only records changes of view type. §9 does not define a history stack.

**Expected for navigation:** Keep the source item and selection as a Back destination when
following an item link, or make the current Back behavior clear.

**Reproduce:** Press `/`, search for **Storage quota**, and press Enter. Press Tab to reach its
**Links** section and `o` on the Lovelace link. Once the Lovelace item is shown, `Esc` returns to
the **Storage quota** search query rather than to its item and selected link.

### UI-8 — Low — The narrow Todos table drops due dates and tags

**Observed:** At 40×24, the fixture shows the status, a clipped title, progress and part of the stage
column; **Due** is reduced to an ellipsis and **Tags** does not appear. None of the displayed dates
or tags is readable in that table, and it offers no way to scroll columns or flip to those fields.
At 100×24 the same Todos view shows them. §9 specifies the fields but no minimum terminal width.

**Expected for narrow terminals:** Use an alternate row layout, reveal metadata for the selected
row, or indicate what was omitted. The narrow Tree already has an explicit fallback for its preview.

**Reproduce:** Set a terminal to 40 columns by 24 rows; use `tui --ascii` on `store-basic` and
press `2`. Compare the Lovelace due date and tags before and after widening the terminal to 100.

### UI-9 — Low — Item Help describes actions unavailable on a note

**Observed:** Item Help shows `a add a stage`, `r rename` and `d delete (asks first)` on an ordinary
note. Those keys silently do nothing there. On a todo Item, `r` edits the selected stage name,
whereas `r` in Tree edits the item title. Help is built from `keymap.rs`, while the Item handler
checks the current target and never handles rename/delete of the item itself.

**Expected for clarity:** Describe stage-only scope in Item Help and direct users to Tree for
title rename or item deletion. §9 gives the key names but leaves the action scopes implicit.

**Reproduce:** Open an ordinary note with Enter in Tree, press `?`, and inspect the bindings.
Return with `Esc` and press `r`. No prompt or message appears; `Esc` back to Tree and `r` there
opens **rename item**.

### UI-10 — Low — Two progress counters on a todo have no scope labels

**Observed:** The item page prints a meter for the subtree after the title and another next to the
todo state. On the fixture Lovelace todo they both say `1/4`; with a nested unfinished todo the
first changes to `1/5`, but the second stays `1/4`. Neither says what it counts. The separate
totals are useful; labeling them **This subtree** and **This todo** would explain the difference.
The contract requires progress and roll-ups; the label wording is a usability judgment.

**Reproduce:** Open Lovelace from the Tree at 320 px. Note the two meters above the first stage.
Run `"$noted" --store "$store" add --parent 01M9SY6DNVZS8JAG15ZS5YMNRZ --todo 'Child checklist'`
and reload. Compare `1/5` near the title with `open 1/4` above the stages.

## Verification issue

### UI-11 — Low — The opt-in browser test races the dashboard script after creation

**Observed:** `dashboard_screenshots` failed in two runs on Chromium 159, after its responsive
matrix and earlier cross-tab checks passed. `browser.mjs` waits for the newly created item heading
before typing a draft and immediately clicking **Done**. The heading can exist before the deferred
script is active. The click then takes the native navigation path; the test's next evaluation sees
`ReferenceError: stageName is not defined`. In a scratch diagnostic run with the same browser
steps, waiting for `.live-message` and document readiness at that point let the rest pass, including
draft retention and the two delayed clicks. The diagnostic does not substitute for the original
test or its deep-tree setup.

**Expected of the test:** Wait for the enhanced path before testing its preservation of a second
form. Keep the separate no-JS coverage of native submission.

**Reproduce:** With Node and Chromium installed (set `CHROME_BIN` if needed), run
`cargo test -p noted-server --test browser dashboard_screenshots -- --ignored --nocapture`.
Inspect `crates/noted-server/tests/browser.mjs` at the **Phone checklist** step if the run passes
on a faster machine; the failure is timing dependent.

## Verified paths

- **Laptop + authoritative phone (§11).** Chromium at 390 px, signed in through a local
  TLS-terminating proxy, posted **Done** with page scripts disabled. A disconnected laptop PTY
  renamed the same todo. Before sync each side saw only its own edit; after one laptop `u`, a fresh
  phone GET and the laptop showed the new title and `1/3`. Synced docs, including event history,
  matched byte for byte. Custom stage ids/order stayed intact and only the chosen stage changed.
  A 390 px WebKit view independently exercised the signed-in native-form scenario at `1/1`.
  The committed `offline_tui_and_phone_form_converge_after_one_u` in `e2e_scenarios` passed and
  checks the same store and history invariants.
- **Conflicts, templates and scheduling.** A conflicting title kept the phone title and parked
  the complete laptop item. `S` showed both versions; `R` recovered the exact draft locally and
  the next explicit `u` published it. On a served clone the native **Sync now**, restore and drop
  forms worked; the authoritative site offered **Workflows** and returned 404 for `/sync`.
  Updating a workflow on the phone synced back without rewriting an existing todo, and a new
  offline todo used the new stages. PTY runs also checked startup sync, interval retry after
  reconnect, an editable TUI while offline, and the 10-second debounce from the last local change.
- **TUI navigation and mutation.** Native PTY keys collapsed and expanded the fixture tree,
  showed the `8/15` root roll-up and a wide preview, searched across views and followed a link to
  the Lovelace item. Todos showed due date/tags at 100 columns, sorted with `z`, and moved a
  completed todo from Open to Done after one Space press. Item view rejected a stale stage
  rename, added a stage, saved a body via a suspended editor and reopened the exact invalid draft
  on request. A stale Tree rename left the other writer's stage change intact. Terminal settings
  were restored on `q`, Ctrl-C and a process-directed `SIGINT`; for the latter I also checked the
  alternate-screen exit sequence. Panic restoration was covered by
  `panic_inside_view_restores_terminal_before_unwind` in the normal test gate.
- **Web layout, controls and links.** Viewed 320 px light and 1280 px dark screenshots and
  exercised native forms at 320/390/768/1280 in both palettes. In the fixture matrix the top title
  and bottom tabs fit the screen, visible standard control rectangles were at least 44×44 CSS px,
  and inputs measured at least 16 px. The sidebar appeared beside the item at 900 px and was
  hidden at 899 px. A separate 320 px pointer probe disclosed a branch, remembered it
  across navigation and opened an item. Desktop Enter followed the Markdown link; the target's
  backlink pointed to its source.
- **Web mutations, preconditions and live update.** At 320 px with JS disabled, ordinary forms
  added, annotated, renamed, reordered, skipped and removed a stage, cancelled and reopened a
  todo, moved it between parents and siblings, and performed both confirmed delete modes. An
  invalid due field returned 422 with the entered value and title. The browser test observed a
  successful enhanced Done update without navigation, the affected item leaving a second tab's
  Active list, a third tab keeping its draft and original hash, and a regular stale edit comparing
  both versions on 409. It also kept an in-progress stage note and delete confirmation through an
  outstanding refresh. `tree_actions_respect_original_confirmations_and_neighbours` and
  `deleted_item_retains_the_open_edit_without_writing` exercised stale confirmations and
  deleted-item edit recovery.
- **Resource actions.** A signed-in phone browser submitted both archive variants with JS off
  against a local fixture source. The archived HTML with image still opened after that source
  stopped. A stale resource form retained its title and URL on 409. The committed
  `fixture_item_links_resources_and_progress` and
  `resource_forms_recover_from_refusal_and_edit_during_download` covered presentation and
  recovery. A real TUI PTY accepted Help while a fixture archiver was held, then displayed the
  link and stored copy after completion.

## Qualifications

- Phone frames were emulated and the 390 px WebKit run was on macOS, not physical iOS. There
  was no physical Android/iOS, software keyboard, VoiceOver/TalkBack, pinch zoom or home-screen
  install test. This is not a full accessibility audit. Touch target dimensions came from the
  browser; the independent navigation probe used pointer coordinates and keyboard events.
- All remote and archiving checks used local fixtures, disposable profiles and fake credentials.
  Phone offline writes are outside v1; the laptop alone was offline. I did not test a public TLS
  deployment, an internet archive fetch, Linux/Windows terminals, or system clipboard acceptance
  of OSC 52 on different terminal emulators.
- The normal workspace test gate skips the interactive browser test; the separate opt-in result
  is recorded in UI-11. No finding relies on the ignored local harness files to reproduce it.
- Encrypted credential storage and dry-run behavior were out of this UI review (WP-43).

Workspace gates: `cargo fmt --all --check` and `cargo clippy --workspace --all-targets -- -D warnings`
passed. `cargo test --workspace` passed with 478 passed, 0 failed and 3 ignored.
