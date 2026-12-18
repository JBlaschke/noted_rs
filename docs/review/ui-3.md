# WP-120 — Front-end review of v1.2 (M9)

Reviewed commit `e24ac35` (WP-118b merged) on macOS 26 (Darwin 25.6) against `DESIGN.md`
R11–R18, D23 (v1.2), D27, D28, D32–D36, D38, the v1.2 parts of §9 and §10, and §11 "Browser"
with the laptop-and-phone scenario. Only the debug binary was used, always on fresh copies of
`tests/fixtures/store-v12`. Pages were looked at in headless Google Chrome 159 (the only
browser run), and frames in tmux 3 (a real pty). Severities: **high** loses or misstates user
work or state; **medium** interrupts a workflow or misleads; **low** is a local layout, wording
or consistency issue.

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
  `probes/` (the scripts: `stale.py`, `bytes_undo.py`, `stale_lib.py`, `tt.sh` the tmux driver).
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
