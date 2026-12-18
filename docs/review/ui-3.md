# WP-120 — Front-end review of v1.2 (M9)

Reviewed commit `e24ac35` (WP-118b merged) on macOS 26 (Darwin 25.6) against `DESIGN.md`
R11–R18, D23 (v1.2), D27, D28, D32–D36, D38, the v1.2 parts of §9 and §10, and §11 "Browser"
with the laptop-and-phone scenario. Only the debug binary was used, always on fresh copies of
`tests/fixtures/store-v12`. Pages were looked at in headless Google Chrome 159 (the only
browser run), and frames in tmux 3 (a real pty). Severities: **high** loses or misstates user
work or state; **medium** interrupts a workflow or misleads; **low** is a local layout, wording
or consistency issue.

## Requirements R11–R18

| Req | Verdict | Evidence |
|---|---|---|
| R11 highlighting and live preview, on by default, switchable | **met** | TUI: fenced code coloured and the preview beside the text at 120 columns, `F2` switches it (`frames/editor-120x40-color.ansi`, `editor-f2-*`); below 100 columns the editor opens on the text (`editor-80x24-color.txt`). Browser: the CodeMirror bundle with preview on at both pointers, the preview request on open and after typing (`logs/browser_filtered.log`: `editor.switches-and-remembered-choice.*`, `csp.*.editor-on`) |
| R12 vim mode in both editors, switchable in the browser | **met** | TUI opens in `NORMAL` (`[ui] vim` default on, `frames/editor-*`); `[ui] vim = false` gives the v1.1 keys (area 4). Browser: the "Vim" switch, its kept choice (`editor.switches-and-remembered-choice.mouse/touch`), Vim on and off store what is typed (`logs/browser_vim.log`) |
| R13 workflow stages editable in the TUI | **met** | Workflows view: `r` renamed a stage, `onboarding.toml` holds the new name and the needs of both later stages show it (`frames/workflows-rename-120x40.txt`); `a r e n J d` offered on a stage (`logs/cmds.log`) |
| R14 a wider, uncramped sidebar; a GitHub-like activity feed | **met** | `shots/t1-1280-*`, `t1-tall-1280-light.png` (sidebar ~360 px with "Add label", "Edit due date" open), `t1-tall-390-dark.png` (sidebar after the body); the timeline has day headings, actor, sentence, time and folded "and N more" rows |
| R15 label board with drag and drop; stages section with a clickable graph; Markdown stage text; richer resources | **met** (drag by mouse not re-run here, see area 2) | `shots/board-*`, `t1-*`, `stage-*`; native move and Undo (`logs/bytes_undo.log`); `board.move-to-live-update-and-stale-form` passed (`logs/browser_filtered.log`) |
| R16 TUI panels and a live-searched command section | **met** | `frames/*-cmd-*` at three sizes; `logs/cmds.log` (Tree, Todos, Board, Workflows, Item with each panel focused, Search); one inconsistency, UI3-1 |
| R17 workflows as a full dependency graph shown by the tracker | **met** | `shots/workflow-*` (graph on the workflow page), `frames/item-120x40-color.txt` and `frames/workflows-120x40-color.txt` (`←` needs) |
| R18 parent and child todos linked on both graphs, no duplicated DAG | **met** | A child todo added by the CLI: TUI shows `Child: … 0/1 ──▶` before T1's stages and `──▶ Parent: … 1/3` after the child's stages; `j` selects the link, it offers `open` and no stage edit, `Enter` opens the other item (`frames/item-t1-child-120x40.txt`, `item-child-parent-selected-120x40.txt`, `item-t1-child-40x12.txt`); the page draws the same nodes and links (`shots/t1-child-1280-light.png`, `child-390-dark.png`) |

## Findings at a glance

New: **0 high, 0 medium, 5 low** (UI3-1 … UI3-5, below in their areas). Carried items are
UI3-C1 … UI3-C28 (section 7 and the appendix). Those that were re-checked are as described
or better; none is worse than its note and none became high. No break of browser Vim
guarantee 1 or 4 was seen.

| Id | Severity | One line |
|---|---|---|
| UI3-1 | low | TUI Item: `Space` on a done stage is offered and rewrites the item (only `updated` moves) with "item changed; reloading" |
| UI3-2 | low (document) | `DESIGN.md` 5377 says a NUL never turns into U+FFFD on a preview; 6401 and the code show U+FFFD |
| UI3-3 | low | The item page drops a body's NUL silently; the preview of the same text shows U+FFFD |
| UI3-4 | low (document) | On a phone two adjacent buttons are both named "Preview" (the switch and the pane tab) |
| UI3-5 | low | TUI Help lists `scroll up`, `first line`, `previous page` at its first line, where they do nothing |

Not run, by anyone in this review: **Safari and Firefox** (Q13 is the owner's check), a real
phone, a physical keyboard on a phone, a real input method or dead-key layout, a true
back-forward-cache restore, and a visible (non-headless) Chrome.

## Reproduction setup

```sh
export CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0
cargo build --offline --locked -p noted
noted="$PWD/target/debug/noted"
scratch=$(mktemp -d)
cp -R tests/fixtures/store-v12 "$scratch/s"
"$noted" --store "$scratch/s" -v serve --bind 127.0.0.1:0   # the port is in the log line "listening on …"
tmux -L r new-session -d -s t -x 120 -y 40 "TERM=xterm-256color $noted --store $scratch/s tui"
```

* Fixture ids (`tests/fixtures/README.md`): T1 Lovelace `01M8RQKSEG0000000000000002`
  (stages `s20001` done, `s20002` in progress, `s20003` waiting; resource `ref001`), T4 Order
  spare disks `01M8RQKWC80000000000000005`, T5 TLS `01M8RQKXBG0000000000000006`, N2 Runbook
  `01M8RQM0980000000000000009`.
* Evidence lives in `target/wp120/` (not committed): `logs/` (probe output), `frames/`
  (`*.txt` plain and `*.ansi` with styles, from `tmux capture-pane`), `shots/` (PNG), and
  `probes/` (the scripts: `stale.py`, `bytes_undo.py`, `stale_lib.py`, `tt.sh` the tmux driver,
  `cmds.sh` the command-section survey, `frames.sh` the size and mode matrix, `vimprobe.mjs`
  a Chromium session over the pipe protocol).
  The two-device probes are the earlier waves' `target/m9-wave4/phone_laptop.py` with the
  helpers of `target/m9-wave6`, `m9-wave9`, `m9-wave10`.

## 1. Laptop and phone, and stale saves

### Checked and found right

* **§11 laptop-and-phone, CLI sync.** `phone_laptop.py noted --fixed --label-events`: the
  phone ticks a stage by a native form, the offline laptop renames a stage, changes its rank
  and a label; one `noted sync` leaves both peers identical, exactly two data paths changed,
  the prerequisite kept (`logs/phone_laptop.log`).
* **§11 with real devices.** `--native-devices`: a 120×40 TUI saved fenced Markdown while the
  server was suspended; a JavaScript-disabled 390 px Chromium page ticked a stage by touch;
  one manual sync brought both edits to both stores; only the item and the phone's log
  changed; the reloaded phone showed the laptop note (`logs/native_devices.log`).
* **§11 with both editors.** `--body-editor-pair` (Vim TUI editor, touch CodeMirror phone):
  independent Julia code lines in one body combined in one sync; with `--same-line` the
  conflict named `body`, was parked and kept both texts (`logs/body_pair.log`).
* **Stale and invalid web forms without JavaScript** (`probes/stale.py`, plain HTTP with the
  cookie and `Origin`, `logs/stale.log`, 19 of 19): item edit 409 keeps typed title and body,
  has `data-unsaved`, shows the current version, and its re-sent form saves the typed text;
  item edit 422 (empty title); stage text 409 with the current note beside it; resource note
  409; item labels 409; a stage status button 409; label page save 409 and new label 409;
  workflow form 409 after a save; card move with a stale `config` 409 and nothing written;
  board columns 409; new item 422 keeps the body. Each "elsewhere" change was a CLI
  `label add`, which changes the item hash but not the edited field.
* **Board move and Undo without JavaScript** (`probes/bytes_undo.py`, `logs/bytes_undo.log`):
  a native move redirects to `/board?moved=…&hash=…&from=doing&was=U`, the message says
  "Moved … to blocked" with an Undo form carrying `column=doing`, `slot=rank`, `rank=U`; Undo
  restores column and rank; reloading the first receipt after that says the card "has changed
  since" and offers no Undo.
* **TUI editor, stale save** (120×40, Vim on, `frames/editor-stale-120x40.txt`,
  `frames/editor-conflict-120x40.txt`): a stage note typed while a label was added by the CLI
  is saved once on the new version and the label is kept (§9 "Saving and leaving"); typed
  while the same note was changed by `noted todo note`, nothing is written, the top border says
  `● changed elsewhere` and the message `note changed elsewhere; text kept here (ctrl-o writes a
  draft)`; `Ctrl-O` writes `.noted/draft-…/body.md` and shows its path
  (`frames/editor-ctrl-o-120x40.txt`; the file name `body.md` for a note is the carried WP-116b
  note, UI3-C8).
* **TUI board move and Undo** (120×40, `frames/board-moved-120x40.txt`): `L` moves the card,
  the status line says `✓ moved to todo · U undo`, `U` undoes it (`✓ move undone`).

No findings in this area.

## 2. The requirements in use (R11–R18)

### Checked and found right

* **Browser editor, filtered runs of the browser test** (`BROWSER_ONLY=… cargo test … --test
  browser -- --ignored`, never the whole suite): `logs/browser_filtered.log` 33 of 33 (CSP at
  390 and 1280 px, light and dark, mouse and touch, editor on and off; the switches and their
  kept choice; a bundle that fails three ways leaves an editable textarea; `:q` refused on a
  409 page and `:q!` leaves; `flow.advance.stale`; `item.sibling-draft`; `mount.409`; the plain
  Preview button without JavaScript; `board.move-to-live-update-and-stale-form`;
  `back.restored-draft-*`) and `logs/browser_vim.log` 32 of 32 (`editor.stored-as-typed` at
  390 touch and 1280 mouse and touch, Vim on, Vim off and the plain textarea; `:w`, `:wq`,
  `:x` save like the Save button; Ctrl-S and ⌘-S save; cuts in Visual mode; Normal- and
  Visual-mode Enter and Backspace change no text).
* **TUI editor (D34).** Vim on by default, the mode and `r:c` in the bottom border, a dirty
  `●` in the top border; `[ui] vim = false` restores the v1.1 editor keys (area 4). The
  preview is beside the text from 100 columns, `F2` toggles it (`frames/editor-f2-*`).
* **Workflows view (R13).** List and Stages panels, `Tab` between them, a rename written to
  the workflow file and reflected in the needs of the later stages
  (`frames/workflows-rename-120x40.txt`).
* **Tracker links (D38, R18).** See the table at the top. With the parent node selected the
  command section offers `open` and no stage action (§9 4589–4592).
* **Board (D27, D28).** Label columns, Unsorted first, columns as label filters; the board at
  40 columns shows one column with `‹`/`›` neighbours (`frames/board-40x12-color.txt`).

### Findings

#### UI3-1 (low): TUI Item, `Space` on a done stage is offered and rewrites the item

* **Expected:** the command section "lists each action that a key would do now" (§9 "Command
  section", 4302–4304), and an edit that changes nothing writes nothing, as the editor's
  "Saving text that equals the stored text writes nothing" (§9 4872–4873) and the refused
  attempts of §5.4 do.
* **Observed:** with the done stage `s20001` of T1 selected (the selection when T1 opens), the
  command section lists `mark the selected stage done  Space`. Pressing `Space` rewrites
  `items/01M8RQKSEG…2.md` with only `updated` changed (`2026-12-01T12:00:24Z` → the current
  time), appends to `.noted/changes.jsonl`, adds no event, and the status line says
  `• item changed; reloading`, which reads as a change from elsewhere. The new `updated` also
  counts for the closed-half order of the board (§5.4, 2041–2043) once the todo is closed.
* **Where:** TUI Item view, Stages panel (the view's `offers` and the `Space` handler); the
  same shape as the carried browser item UI3-C1.
* **Reproduce:** copy `store-v12`; `noted --store S tui`; `2`, `Enter` on "Onboard new user:
  A. Lovelace"; `:` shows the entry; `Esc`, `Space`; `git diff --no-index` the item against the
  fixture.
* **Evidence:** `frames/item-space-done-120x40.txt`; the diff is in the transcript of this
  review (one line, `updated`).

## 3. Without JavaScript, and the byte rules

### Checked and found right

* Every stale or invalid form of area 1 was posted without JavaScript; each re-rendered with
  the typed text, `data-unsaved` and the current version (`logs/stale.log`).
* **CRLF, NUL, lone CR, no final newline** (`probes/bytes_undo.py`, `logs/bytes_undo.log`): a
  body with `\r\n`, a NUL, a lone `\r` and no final newline is shown in the textarea with
  `\0` and `escaped_body=true`; a title-only save sent with browser CRLF keeps the body bytes
  exactly (the log line marked `BAD` is a probe artifact: the probe compared from the blank
  line after `+++`, which the reader takes as the separator; the stored body equals the one
  written); a changed body is stored with LF only and the NUL kept (`layout::lf` and
  `submitted_text`); an unchanged stage text save writes nothing; a bad escape in a preview
  gives a 422 fragment with the rule.
* The plain Preview button works without JavaScript (`preview.plain-button-without-javascript`).
* **Every action has a native path** (`logs/nojs_forms.log`, the forms of the item page,
  board, todos, a workflow, labels, tree and search without JavaScript): on T1 every button
  is inside a form, 0 outside; stage tick and status, name, needs, order, add; child note and
  todo; resource archive and add; cancel; label add and remove; due date; move; delete with
  its confirmation. Board: filter with a Filter button, column order/remove/add, "Place
  unsorted todos by their state", a card form per card with one button per column and
  Up/Down. Todos: advance. Workflow: the stage-options buttons sit inside the workflow form
  and post their own form through `form="stage-options-N"`.
* Native board move, Undo and the stale receipt (area 1).

### Findings

#### UI3-2 (low, document): `DESIGN.md` contradicts itself on a NUL in the preview

* **Expected:** one rule. §10.3 5376–5377: "so a NUL never turns into U+FFFD on a save or a
  preview". §11 6400–6402: "the preview shows the NUL's replacement character and not the two
  characters `\0`".
* **Observed:** the code follows 6401: `POST /preview` with `escaped_body=true` and `a\0b`
  answers `<p>a�b …</p>` (`preview.rs` 59–62, "HTML parsing drops literal NUL"). The save keeps
  the NUL. The code is right; 5377 should say that the *save* never stores U+FFFD and the
  preview *shows* one.
* **Where:** `docs/DESIGN.md` 5377.
* **Reproduce:** on a served copy, `POST /preview` with the session cookie, `Origin`, `csrf`,
  `escaped_body=true` and `body=a\0b`.
* **Evidence:** `logs/bytes_undo.log`, last lines.

#### UI3-3 (low): the item page drops a NUL of the body without a trace

* **Expected:** the page shows what is stored, and the preview "against this item" renders
  as the page does; for a NUL §11 6401 wants the replacement character in the preview.
* **Observed:** with a body `nul here:\0 end`, `GET /items/N2` renders `<p>nul here: end</p>`:
  the NUL is gone, with neither U+FFFD nor `\0`. The preview of the same text shows `�`, and
  the edit form shows `\0`. A reader of the page cannot tell that the body holds a NUL.
* **Where:** the item page's body render (`pages/item.rs`; only the `pre` of the raw view
  escapes NULs, 1236); the preview replaces NUL before rendering (`preview.rs` 61), the page
  does not.
* **Reproduce:** copy `store-v12`, write `nul here:\0 end` as N2's body, run `noted ls`, serve,
  `curl /items/01M8RQM0980000000000000009`.
* **Evidence:** `logs/nul_item_page.log`.

## 4. TUI command section and keys

### Checked and found right

* **Command section in every view, with the focus on each panel** (`probes/cmds.sh`,
  `logs/cmds.log`, 120 columns): Tree (first, todo, last row), Todos (first row, Done tab),
  Board (Unsorted, a todo column, an empty done column), Workflows (list and stages), Item
  (Stages on a done, an in-progress and a waiting stage; Resources; the third panel, whose
  entries are the body and children actions), Search (opened with `Ctrl-P`, since `:` is text
  there; 7 entries, transcript). Movement entries drop at the first and last rows, Unsorted
  has no column actions, an empty column has no card actions, a relation node offers `open`
  and no stage action; the count `N of N` matches the list. The one entry that does not act
  now is UI3-1. (The first log entry, "1 of 26", is a probe artifact: a second `:` was typed
  into the open filter.) The command sections of Sync and Help were not opened.
* **At 80×24 and 40×12** the section keeps its rows and bottom border keys; at 40 columns the
  hint row shortens to `… · : commands · ? help` (`frames/*-cmd-80x24-*`, `*-cmd-40x12-*`).
* **Focus:** `Tab` and `Shift-Tab` move between panels in Item and Workflows, and the hint row
  follows the focused panel.
* **v1.1 keys:** `2 3 4`, `?`, `S` and `Esc` reach their views at every size and mode
  (`frames.sh`); `/` opens Search and `u` answers `this store has no remote` (transcript).
  With `[ui] vim = false` the editor takes the v1.1 keys: typed text, `Enter`, `Ctrl-A`,
  `Ctrl-K` (kills the line), `Ctrl-U` (brought it back), `Home`, `Alt-F`, then `Ctrl-S` saves
  (`✓ body saved`) and `Esc` leaves (transcript; `frames/prompt-novim-80x24.txt` for the
  one-row prompt). `1` and `q` were not pressed on their own.
* **Carried, now verified for the new edit targets:** `Ctrl-C` with a stage-note draft open
  restores the terminal and prints `draft retained at …/.noted/draft-…/body.md`, and the
  draft holds the typed text; a save while another process holds `.noted/lock` (Python
  `flock` for 8 s) keeps the TUI responsive, the typed text stays marked unsaved, and the
  save completes after the release (`✓ note saved`, the text in the item file).
* **Todos tabs** cycle Active → Blocked → Open → Done → All with `Tab`; the view opens on
  Open. `DESIGN.md` 4231 names the tabs but no first tab, so this is not a finding.

* **Confirmations and prompts** (`logs/confirm.log`): in Todos `c` asks `cancel todo?` with
  `[y] yes   [n/Enter] no`; `n` and `Enter` write nothing, `y` cancels (`state =
  "cancelled"`) and the row leaves the Open tab; in Item `#` opens `edit labels
  (space-separated)` prefilled, `s` on a stage opens the five-status choice with the current
  one selected. In Todos `#` is the label filter, as its hint row says.
* **Sync and Help command sections** (`logs/confirm.log`): Sync lists `back` and the global
  actions only (9 of 9); Help lists its scroll actions, `back` and the globals (15 of 15).

Not checked here: every key of the Vim set.

### Findings

#### UI3-5 (low): Help offers scroll actions that do nothing at the top

* **Expected:** the command section lists only what a key would do now (§9 4302–4304); the
  other views drop their movement entries at the ends (Tree's first row has no `move up`).
* **Observed:** Help opened at its first line lists `scroll up Up`, `first line Home` and
  `previous page PgUp`, which do nothing there.
* **Where:** the Help view's `offers`.
* **Reproduce:** copy `store-v12`, `noted tui` at 120×40, `?`, `:`.
* **Evidence:** `logs/confirm.log`, "Help commands".

## 5. The look: pages and frames

### Checked and found right

* **Pages** (`shots/`, 49 + 4 shots by `shots.mjs`: the `--v12` matrix of board, labels, a
  label, T1, T3, a stage text and a workflow at 320, 390 and 1280 px, light and dark, phone
  widths with touch and every disclosure open; plus item edit, todos, tree, new item,
  workflows, tall T1 pages and the D38 child): no horizontal scroll at 320 px (the tool
  checks it), the header and bottom navigation fit, the sidebar comes after the body below
  900 px, the timeline and the tracker read at every width, dark pages keep contrast.
* **Frames** (`frames.sh`: tree, tree commands, todos, board, board commands, workflows, item,
  resources, editor, editor with `F2`, help, sync; at 120×40, 80×24 and 40×12; colour,
  `NO_COLOR=1`, `[ui] ascii = true`): no frame has a reversed cell or a background colour; no
  `NO_COLOR` frame has a colour code; no ASCII frame has a non-ASCII byte (the carried `·`
  under `ui.ascii`, UI3-C11, is not reproduced in these frames); panels are rounded, the
  focused one in the accent colour; at 40×12 the item header stacks and the tracker becomes
  the list (`item-40x12-*`).

### Findings

#### UI3-4 (low, document): two adjacent buttons named "Preview" on a phone

* **Expected:** controls with distinct names. §10.3 5644–5645 names a switch "Preview"; 5864
  names the narrow-screen pane tabs "Write" and "Preview".
* **Observed:** on the edit page at 390 px (touch) the switch row "Editor · Preview" sits right
  above the tabs "Write · Preview": two buttons with the same text, one a pressed toggle
  (`aria-pressed`), one a pane choice. A screen reader and a reader in a hurry cannot tell
  them apart. The code follows the document.
* **Where:** `DESIGN.md` 5644 and 5864; `editor-glue.js`.
* **Reproduce:** serve a copy, open `/items/01M8RQKSEG0000000000000002/edit` at 390 px with
  touch emulation.
* **Evidence:** `shots/edit-390-light.png`.

## 6. Browser Vim: the five guarantees

| # | Guarantee | Result | Evidence |
|---|---|---|---|
| 1 | shown = submitted = stored; a stale save keeps the text | **holds** | `editor.stored-as-typed.*` (9 cells), `vim.{w,wq,x}.saves-like-the-save-button`, `mount.409`, `vim.q.refused-on-a-409-page`; `vimprobe.mjs` at 1280 mouse and 390 touch: after `dd p u u yy p u cw A o x u` and `:w` the stored body equals the text shown (`logs/vimprobe.log`) |
| 2 | Vim off and Insert mode edit like a textarea | **holds** | `editor.stored-as-typed.*.vim-off`, `…textarea.*`, `vim-normal-keys.control.insert-mode-*` (`logs/browser_vim.log`) |
| 3 | switches persist per §10.3 Defaults; the bundle loads only with the editor on | **holds** | `editor.switches-and-remembered-choice.mouse/touch`, `csp.*.editor-off` vs `editor-on`, `editor.bundle-fails.*` (`logs/browser_filtered.log`); the touch shot shows textarea, Vim off, preview on (`shots/edit-390-light.png`) |
| 4 | Normal-mode basics lose no text | **holds** | `vimprobe.mjs` (`dd`, `p`, `yy`, `u`, `cw`, `A`, `o`, `x`) at both widths; `vim-normal-keys.*` (12 cells); Visual cuts (`vim-clipboard.cut.*`) |
| 5 | no CSP report and no page exception | **holds** | `csp.*` 16 cells; `vimprobe.mjs` saw no `securitypolicyviolation`, exception or console error |

In `vimprobe.mjs` two lines first read `BAD` and were probe errors, fixed and re-run: the drawn
`.cm-line`s are only the visible ones, and the Vim panel shows "1 lines yanked" rather than a
mode after `yy`.

## 7. Carried items

Severity as given here; "confirmed" means re-shown in this review, "not re-checked" means it
was taken as described. Browser Vim items are in the appendix.

| Id | Item | Severity | Status here |
|---|---|---|---|
| UI3-C1 | A browser Save of an unchanged item form rewrites the item and moves `updated` | low | **confirmed** on T1 and T2 (303, only `updated` differs); the TUI has the same shape (UI3-1) |
| UI3-C2 | A Save on a store that cannot write (full disk) answers a 500 page; the text survives only through Back | medium | not re-checked |
| UI3-C3 | A textarea resized by its handle takes the rows height when the editor mounts | low | not re-checked |
| UI3-C4 | The late switch row and the phone Write/Preview tabs push a focused field down 40–51 px; at 390 px with the Vim prompt open, Preview/Write leave focus on Write | low | not re-checked (the rows are seen in `shots/edit-390-light.png`) |
| UI3-C5 | Desktop Board: `scrollLeft` reset 188 → 0 on a peer change at 1280 px | low | not re-checked |
| UI3-C6 | The hidden TUI prompt (`target/m9-wave11/idle_draft.rs`: refused edits routed while Commands is open, the next idle tick) | low | not re-run (the probe needs a build against the TUI crate) |
| UI3-C7 | Ctrl-C with a draft open, and a held store lock, for the new edit targets | — | **verified right** (area 4) |
| UI3-C8 | The Ctrl-O draft of a note or description is named `body.md` | low | **confirmed** (`frames/editor-ctrl-o-120x40.txt`) |
| UI3-C9 | A retried save refused a second time shows `items/….md was changed in the meantime` | low | not re-checked |
| UI3-C10 | After `:q!` during a description check, Workflows shows the old version until its next reload | low | not re-checked |
| UI3-C11 | `·` stays with `ui.ascii` | low | **not reproduced** in 36 ASCII frames (12 screens × 3 sizes) |
| UI3-C12 | The `:q` unsaved message is not visible at 40×12 | low | **not reproduced**: shown over two rows (`frames/editor-q-unsaved-40x12.txt`) |
| UI3-C13 | The non-vim prompt has one extra `›` row | low | **not reproduced** for the new-item prompt at 80×24 (`frames/prompt-novim-80x24.txt`) |
| UI3-C14 | No test checks the path in a save's reply, or the hash when a `Row` description opens | low | not re-checked (test gap) |
| UI3-C15 | `DESIGN.md` 4846 names `ratatui-textarea` | low (document) | **confirmed** |

## Appendix: Browser Vim, known differences, carried

From `repair-closure-review-6.md`, the browser test's reviews and the orchestrator's list.
None of these blocks; WP-121 fixes them in one batch or documents them as residuals.

| Id | Difference | Severity | Status |
|---|---|---|---|
| UI3-C16 | W6-1: a cancel recorded in a Visual-mode macro replays as `<Esc>` and leaves Visual mode (`q a v l " Delete x q j @ a`) | medium | **confirmed**: typed, `x` removed two characters of line 2; `@a` on line 3 removed one (`logs/w6-1.log`) |
| UI3-C17 | W6-2: Visual `]` or `[` then Enter moves the caret instead of cancelling | low | not re-checked |
| UI3-C18 | W6-3: `qA` empties `a` before appending; keys go to `a` while `b` is recorded after an `@a` (the package's registers) | low | not re-checked |
| UI3-C19 | W6-4: Ctrl-Delete and Ctrl-Shift-D "still edit" only when the platform sends an editing command (wording) | low | not re-checked |
| UI3-C20 | W6-5: the `z<CR>` sentence does not say that the view scrolls (wording) | low | not re-checked |
| UI3-C21 | W6-6: a dead key in Visual mode changes text (emulated input only) | low | not re-checked |
| UI3-C22 | L5-2: Visual `r` then Esc keeps `r` pending; the `r.esc` controls differ on replay | low | not re-checked |
| UI3-C23 | L5-3: as in the repair review, unchanged | low | not re-checked (not described in the inputs given to this review) |
| UI3-C24 | Q4, Q5: block cells read only the main range; the Visual clause tested with `v` only (cells on `wp/118b-round12`, unreviewed) | low (test) | not re-checked |
| UI3-C25 | Keys that still edit outside Insert mode: Ctrl-H/K/T, Shift-Enter, Shift-Delete, Ctrl-Delete, Ctrl-Shift-D, ⌘-Enter, Alt-Backspace, Alt-Delete, ⌘-Backspace, Alt-Up/Down, a soft Backspace/Delete over a Visual selection, `"a`/`qa` + Ctrl-H/K/T, Tab (with CSP reports also with Vim off); `d` then an Alt-delete key removes the line | medium | not re-checked; the plain Normal/Visual Enter and Backspace cells pass |
| UI3-C26 | Ctrl-S/⌘-S do not save from inside the `:`, `/` or ⌘-F prompt | low | not re-checked |
| UI3-C27 | Decided differences from Vim 9.1 (not findings): `r<CR>` cancels; `d<C-d>`, `d<CR>`, `d<Del>` cancel; `"a<Del>` fills `a`; block `c` at column 0 types on the first line only; a replayed macro goes on after a recorded cancel | — | decided |
| UI3-C28 | The Vim package's own oddities: Visual `C` and line-wise `c`/`s` eat the line break; block `c`/`I` type on the first line only, block `d` acts on the main range only; `dk` on the last line leaves a trailing line break; two undo steps per change; `r`/`f` + a composition inserts text; stray text after a dead key outside Insert mode; an image paste over Visual does nothing; the caret after `:%s`; `jVj` cut leaves an empty last line; Ctrl-O's jumplist after a touch click; `y` Backspace says "1 lines yanked"; `@"` with a whole yanked line throws a page exception | low (the `@"` page exception: medium) | not re-checked |

## Known from the owner (2026-12-18)

Given by the owner after this review started; the M10 desktop-first rework starts from them.
They are not findings of this review and were not looked for again.

1. The pages try to be desktop and phone at once; the desktop must use the whole screen (two layouts, desktop first).
2. The workflow editor is long and narrow; the DAG should be seen and edited directly with a live preview; stage options open, the description editor collapsed, with a live preview; the same in the TUI.
3. Tree, Search and Todos become one interactive view with a filter bar.
4. The Board's Undo message is huge and jumps to the top.
5. The Board's column settings, "Place unsorted todos by their state" and filter are clunky; columns to be edited, added, removed and dragged in place.
6. Item page: jagged straight graph connectors; label, due date and Move controls clunky; compact values with searchable drop-downs in a side column wanted.
7. The editor page stacks the fields above the text (want them to the side); the editor and the live preview are not aligned.
8. The TUI wastes horizontal space on a big terminal (the small-terminal layouts are fine).

Phone and small-terminal looks are postponed. From this point the review stopped looking at the
look at 320/390 px and at 40×12 and 80×24; what was written before (area 5, UI3-4) stays.

## For the rework

What the desktop-first redesign should know so that it keeps what is true today.

* **Hooks.** `data-live` (every page), `data-editor`, `data-preview`, `data-editor-preview`,
  `data-unsaved`, `data-draft`, `data-move-message`, `data-card`/`data-card-form`/`data-hash`,
  `data-advance-form`, `data-protect-focus`/`data-protect-open` are what `core.js`,
  `item.js`, `board.js` and the glue find; markup moved to a side column must keep them
  (§10.3; `logs/nojs_forms.log` lists them per page).
* **Every write is a native form carrying its version.** Item values are separate forms, each
  with the item `hash` (labels add/remove, due, move, state, stages); a combined side panel
  with drop-downs must keep a stale check per change and the 409 re-render with the typed
  values and `data-unsaved` (`logs/stale.log`).
* **Board Undo without JavaScript** lives in the redirect `/board?moved=ID&hash=H&from=COL&was=RANK`
  and its receipt ("has changed since", no Undo when stale). Moving the message (owner point 4)
  must keep this route state.
* **Columns edited in place** (owner 5) must still send the `config` hash like `POST
  /board/columns`; a dragged card posts the same fields as the native card form (`hash`,
  `config`, `next`, `slot`, `column`).
* **The workflow form is one decision.** One `hash`, one Save for the name and every
  description; `:w`/`:q` in any of its editors act on the whole form (§10.3); the stage
  options post their own forms through `form="stage-options-N"` from inside it. A direct DAG
  editor (owner 2) that splits it changes these rules and needs a DESIGN change, not only CSS.
* **Byte rules travel with every field.** Moving title, labels and due date beside the text
  (owner 7) must keep the form-wide `escaped_body`/`escaped_text` decision and
  `lf`/`escape_nuls`/`submitted_text`; a title-only save keeps CRLF and NUL in the body today.
* **One renderer for page and preview.** The item page and the preview treat a NUL differently
  (UI3-3); aligning editor and preview (owner 7) is the moment to use one path.
* **Narrow-only controls.** The Write/Preview pane tabs exist only below 900 px; from 900 px
  only the "Preview" switch hides the preview. When the phone look is redone the tabs must
  stay reachable, and their name should not repeat the switch's (UI3-4).
* **TUI: keys that change meaning by view.** In Search `:` is text, so the command section
  opens with `Ctrl-P`; in Todos `Tab` cycles the tabs and `#` is the label filter, while in
  Item `#` edits labels. A merged Tree/Search/Todos view with a filter bar (owner 3) must
  choose one meaning and keep `Ctrl-P`.
* **TUI `offers` that are wrong today:** UI3-1 (`Space` on a done stage), UI3-5 (Help scroll at
  the top). A wider layout (owner 8) re-routes focus between more panels; `offers` by focused
  panel is the place these go wrong.
* **TUI editor width rules.** The preview appears beside the text from 100 columns and `F2`
  toggles it; the command section takes at most half the body. A wide layout should keep
  both rules rather than add a third.
* **Unchanged saves write.** A browser Save of an unchanged form (UI3-C1) and TUI `Space` on a
  done stage (UI3-1) rewrite the item and move `updated`, which orders closed cards. Autosave
  or extra Save buttons in the rework would multiply this.

## Not reviewed

* Browser: drag and drop by mouse and by touch was not re-run (only the native move and the
  `board.move-to` cell); the live refresh between two tabs beyond the board cell; the label
  and workflow pages' JavaScript paths beyond `flow.advance.stale`; every carried Vim row
  except UI3-C16.
* TUI: the command section at 80×24 and 40×12 in views other than Tree and Board (the small
  looks are postponed by the owner); the Vim key set beyond the stale and leave paths; the
  archive error reader; a real conflict parked by sync in the TUI.
* The owner's eight points (above) were not reviewed as findings.
* Environments not run: Safari, Firefox (Q13, the owner's check), a real phone, a physical
  keyboard, a real IME or dead-key layout, a true bfcache restore, a visible Chrome, any
  terminal other than tmux 3 with `TERM=xterm-256color` (no Terminal.app, iTerm2, Linux
  console or Windows).
