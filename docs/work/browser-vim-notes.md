# Browser editor, Vim on: what was measured

This is a list of measured behaviour at `e24ac35`, in Chromium 159 with emulated input (CDP key events,
`Input.insertText`, `Input.imeSetComposition`, touch emulation). It is **not a contract**: the contract is the
short "Vim and input" list in `DESIGN.md` §10.3 "Editor (D35)". WP-121 fixes or keeps each row below, and a row that
it keeps becomes a documented residual or a decided difference. Where the editor changed after the measurement, the
row says so; the bundle (`editor.js`, `vim.js`) of `e24ac35` is the one of `6edca69`, since only tests and `BOARD.md`
changed between them.

Owner's decision of 2026-12-18: browser Vim stays on by default for fine pointers and ships feature-incomplete. The
advanced features in this file (macros, named registers, marks, block mode, the half-typed corner cases) are left to
later versions, and only a row that loses or changes text in ordinary editing is fixed before the release.

"The package" is `@replit/codemirror-vim`, the bundled version. "Vim 9.1" is the editor, and appears only where a
behaviour was measured against it. Everything below applies outside Insert mode with vim on, unless a row says
otherwise.

## (a) Keys that still edit outside Insert mode

The package does not take these keys, so the editor's own key maps run, as they did before this version.

| Key | What it does | Note |
|---|---|---|
| `Ctrl-H` | deletes a character back | |
| `Ctrl-K` | deletes to the end of the line | |
| `Ctrl-T` | transposes two characters | not in Visual mode |
| `Shift-Enter` | splits the line | |
| `Shift-Delete` | deletes the line | |
| `Ctrl-Delete`, `Ctrl-Shift-D` | delete forward | only where the platform sends an editing command with the key (macOS: `deleteForward`); with none, nothing changes (W6-4) |
| `⌘-Enter`, `Alt-Backspace`, `Alt-Delete`, `⌘-Backspace` | edit as the editor's map does | |
| `Alt-Up`, `Alt-Down` | move the lines | |
| `Tab`, every key with `Alt` or `⌘` (`⌘-Z`, `⌘-F`, the `Alt`-arrows) | the editor's meaning | |
| soft keyboard `Backspace` and `Delete` over a Visual selection | remove the selection | |
| `"a` or `qa` followed by `Ctrl-H`, `Ctrl-K` or `Ctrl-T` | the key edits | |
| `d` followed by an `Alt` or `⌘` Backspace or Delete key (`⌘-Backspace`, `Alt-Backspace`, `Alt-Delete`) | removes the whole line (L5-3) | same as the base `2c2f92b`; shortest: `l5x`, then `d`, key, `x` |
| `Ctrl-W` outside Insert mode, vim on | does nothing | measured on macOS |
| `Ctrl-W` over a selection, vim off or in Insert mode | removed by the editor itself (`killSelection`), as `Backspace` removes it, so a selection over several lines never reaches the page's policy | |

With vim off, a bare `Tab`, `Shift-Tab` and `Ctrl-W` act on the text as before (`insertTab`, `insertBacktab`,
`deleteToMark`), and the three give CSP reports. In Insert mode and with vim off no other key changed.

## (b) Decided differences from Vim 9.1

Decided by the owner; they are not findings.

| Keys | The package, as the editor has it | Vim 9.1 |
|---|---|---|
| `r` then `Enter` (Normal, `v`, `V`, block; also a soft Enter) | cancels `r`, changes nothing | `r<CR>` replaces with a line break |
| `d` then `Ctrl-D`, `Enter` or `Delete` (also `c`, `y`, `<`, `>`, `g~`, `gu`, `gU`, with a count or a register) | cancels the operator, nothing else | the key acts as a motion or command of its own |
| `"a` then `Delete` | deletes the character into register `a`, as the package's `"ax` | fills the unnamed register only |
| `z` then `Enter` | the package's `z<CR>`: the text is unchanged, the caret goes to the first non-blank character of the line, and the view scrolls that line to the top (W6-5) | as `z<CR>` |
| block `c` at column 0 | types on the first line only | types on every line |
| a macro replayed after a cancel was recorded | goes on | aborts |

## (c) The package's own oddities

Measured and equal to the base; the editor does not change them.

| What | Detail |
|---|---|
| Visual `C`, and over whole lines (`V`) `c` and `s` | take the line break with the lines: `V`, `c`, then `X` gives `Xfour five six`. In Normal mode `C` and `cc` do not |
| block `c` and `I` | type on the first line only |
| block `d` and a cut | act on the main range only (the browser test's block cells read the main range only: Q4) |
| a composition over a block selection | a commit puts the composed text on the block's first line and removes only the block's part of the cursor's line, so two lines change (a `c` over a block types on every line); a cancel removes only that part, so one line changes |
| `dk` on the last line | leaves a trailing line break |
| a change | takes two undo steps. After a composition over a Visual selection, two `u` (after `Esc`) bring the text back, in Normal mode one |
| `r` or `f` followed by a composition | the composed text is inserted, not taken as the character they wait for |
| an image pasted over a Visual selection | does nothing (it is not handled as a paste of text) |
| the caret after `:%s` | differs from Vim |
| `jVj`, then a cut | leaves an empty last line (as `d` does over the last two lines) |
| `Ctrl-O` | the jump list differs after a touch click |
| `qA` | empties register `a` before it appends (W6-3) |
| a cancel recorded while `b` is recorded after an `@a` | goes to `a` (W6-3) |
| a cancel recorded after `@!` | goes to the unnamed register (W6-3) |
| `@"` with a whole yanked line | throws a page exception |
| `y` then `Backspace` | yanks one character and says "1 lines yanked" (L5-2) |
| Visual `r` then `Esc` | keeps `r` pending; the next character still replaces the selection (L5-2, as in the base) |
| Visual `]` or `[` then `Enter` | the head moves, no text changes (W6-2); in Normal mode the pair cancels |

How the editor and the package meet, as measured:

* A composition (an input method, or a soft keyboard that composes) with vim on and outside Insert mode puts the editor
  in Insert mode first and then runs as in Insert mode: over a Visual selection as `c` does (as `R` does over whole lines
  in line-wise Visual mode), elsewhere at the caret as `i` does. When the browser has already removed a selection that
  spans lines, the package only leaves Visual mode at the caret. A cancelled composition leaves no composed text, the
  removed selection stays removed as after `c`, and the editor stays in Insert mode. A command that waits for its next
  key keeps its own handling (`r`, and in Visual mode any pending key); any other pending key is cancelled first.
* A paste over a Visual selection that is not a block replaces the selected text (the whole lines in line-wise Visual
  mode, where one line break that ends the pasted text is dropped), leaves Visual mode with the caret on the last pasted
  character, and is one undo step. A cut is `d`: when the cut event's handlers have returned (no timer between, so the
  next key already acts in Normal mode) the selection is gone, vim is in Normal mode and the caret is where `d` leaves
  it (the start of the removed text; after a line-wise cut the first non-blank character of the line now there, the last
  line if the last lines were removed), and it is one undo step. A line-wise cut removes the whole lines with their
  line break (`ggVG` leaves no text). The clipboard gets the selected text, which for whole lines is their text with no
  line break after the last one. In Normal mode a paste is the package's own: it inserts after the caret and the editor
  is then in Insert mode. Visual-block mode keeps the package's paste and cut. `S` in every Visual mode changes the
  selected lines as `R` does.
* A soft keyboard's `:` opens the command line and keeps the focus in it: the package ends a composition with a focus
  call that would take it back, and only that call is refused, the one that follows a key read as text outside Insert
  mode while the focus is in the command line or search field. Every other focus call (the search panel closing, the
  status button, the glue after a switch or a tab, the package's own on `Enter` and `Esc` of a prompt) is made. An Enter
  that the keyboard sends as a line break of text, which a one-line field drops, is given to the field as the Enter key;
  so `:w`, `:wq`, `:x`, `:q` and `:q!` followed by the keyboard's Enter act as with a hardware keyboard and no command
  key reaches the text.
* A key the package binds is read by it before any key map of the editor. CodeMirror's key maps share one key handler,
  which stands where the first of them does, so the default key map used to run first.
* Measured on macOS in Normal and Visual mode, the taken keys are the package's: `Enter` (`<CR>`, the line below at its
  first non-blank character; `+` in Visual mode), `Backspace` (`<BS>`, one character back), `Delete` (`<Del>`, `x`), and
  `Ctrl-A`, `Ctrl-B`, `Ctrl-D`, `Ctrl-E`, `Ctrl-F`, `Ctrl-N`, `Ctrl-O`, `Ctrl-P`, `Ctrl-R`, `Ctrl-U`, `Ctrl-V` and
  `Ctrl-Y`; so `Ctrl-D` scrolls half a page where the editor deleted a character, `Ctrl-O` jumps back where it split
  the line, and `Ctrl-V` starts block Visual mode. A soft keyboard's Enter arrives as the text "\n" and is the same
  `<CR>`. The editing command that macOS sends with `Ctrl-D` (`deleteForward`) and with `Ctrl-O` (`insertNewline`,
  `moveBackward`) does not run.

## (c2) What a taken key does while a command is half-typed

Every row: no text changes, nothing stays pending, the mode is the one before the command, a Visual selection stays
selected (`Esc` then leaves Visual mode as it does without a pending command), and a soft keyboard's Enter does the
same. The check is the next `x`, which deletes exactly one character.

| Pending | A taken key does | Detail |
|---|---|---|
| `r`, `f`, `F`, `t`, `T`; `r` in `v`, `V`, block | cancels | next `x` deletes one character |
| an operator (`d`, `c`, `y`, `<`, `>`, `g~`, `gu`, `gU`, also `2d`, `d2`, `"ad`) | cancels, for `Enter`, `Delete`, `Ctrl-A`, `Ctrl-B`, `Ctrl-D`, `Ctrl-E`, `Ctrl-F`, `Ctrl-O`, `Ctrl-R`, `Ctrl-U`, `Ctrl-V`, `Ctrl-Y` | `d` then `Delete` and `c` then `Ctrl-D` delete nothing |
| an operator | `Backspace` is `h`, `Ctrl-N` is `j`, `Ctrl-P` is `k` | `d` then `Backspace` is `dh` |
| `"`, `@`, `q`, `m`, `'`, backtick, also after a count (`2`) or after `"a` | cancels | no register named, no macro replayed, no recording started, mark unchanged |
| `z`, `g` followed by another taken key | cancels | `z` then `Enter` is `z<CR>`, row (b) |
| `]` and `[` (Normal mode), `d'`, `` y` ``, `vli`, `vla` | cancels | `]` and `[` in Visual mode do not (W6-2) |
| a count alone (`3`) | not half-typed | `3` then `Delete` is `3x`; `3` then `Ctrl-D` scrolls |
| a complete register prefix (`"a`) | not half-typed | `"a` then `Delete` fills `a` (row (b)); `"a` then `Enter` moves a line down; in Visual mode the key acts as alone |
| `d"`, `c"`, `y"` | not half-typed | the package ends the operator at the `"`, and the key that follows acts alone |
| `g'`, `` g` ``, `Z` | not half-typed | the package has no such command, so its input is cleared at the second key |

### Recorded cancel

A cancel made while a macro is recorded is recorded as `<Esc>`.

* In Normal mode the macro replays it as a cancel: `qa`, `d`, `Delete`, `x`, `q`, then `@a` on another line deletes one
  character, as the typed keys did (also `c`, `y`, `r`, `f`, `"`, `@`, `m`, `'`, backtick, `2@`, `"a@`, `"ad`, `3d`
  with `Delete`, `Ctrl-D`, `Enter`, `Ctrl-O`, soft Enter and `Esc`).
* **In Visual mode it is not true** (W6-1): the recorded `<Esc>` replays as leaving Visual mode. See (d).
* After `qA` the register holds only the new keys, and the cancel goes to the register that is recorded (W6-3).

## (d) Open items

Each row: the shortest keys, what is seen, and a suggested fix. WP-121 fixes or keeps each.

| Id | Keys | Seen | Suggested fix |
|---|---|---|---|
| W6-1 | `q a v l " Delete x q j @ a` (Normal mode, caret on line 2 column 2; `m`, backtick or `@` can stand in for `"`, `Ctrl-D`, `Enter` or `Ctrl-O` for `Delete`; `vl` is needed) | register `a` is `vl"<Esc>x`; the package's `handleEsc` leaves Visual mode, so `x` removes one character of the selection where typing removed the whole selection. Same at both widths. A regression from `71d6a52` for 27 cells, and not the same on the base for 32 more (`vr`, `Vr`, block `r`, `vl@` then `Enter`) | in `cancelPending` push `<Nop>` instead of `<Esc>`; then reword the comment in `vim.js` ("recorded as a key the package ignores") and add a check: `qa vl " Delete x q`, then `@a`. Block `r` stays wrong with either key (block residual). Cells are on `wp/118b-round12`, unreviewed |
| W6-2 | Visual mode, `v l ]` then `Enter` (or a soft Enter) | the head moves from [2,4] to [2,5]; no text changes. In Normal mode `]` and `[` plus a taken key cancel | add `]` and `[` to the cancel, or document them as the package's behaviour |
| W6-3 | `q a l q`, then `q A d Delete x q`; `@a` while `b` is recorded; `@!` | `qA` empties `a` first (`a` = `d<Esc>x`, the `l` is lost; `71d6a52`: `dx`); with `b` recorded after `@a`, `a` = `d<Esc>xd<Esc>x` and `b` = `@a`; after `@!` the unnamed register = `d<Esc>` | none, unless Vim's `qA` is wanted |
| W6-4 | `Ctrl-Delete` or `Ctrl-Shift-D` in Normal mode | deletes with the macOS editing command `deleteForward`; with none, nothing changes | row (a) already says "where the platform sends an editing command"; or drop the two keys |
| W6-5 | `z` then `Enter` | text unchanged, the caret stays at the first non-blank character, the view scrolls the line to the top (0 → 23 lines at 1280 px, 0 → 26 at 390 px) | none; the move to the first non-blank character matches the package but the cell started there |
| W6-6 | emulated Mac layout, Visual selection from the start of line 2 through the "f" of "  four five six" ([14,17]: the two leading spaces and the "f"), then `^` and space (a `Dead` keydown, the composition "^", a keydown `^` of 229) | "^our five six" is stored, in Normal mode; in Normal mode without a selection the result is "^four five six" | none required, the text after a dead key is not specified; "outside Insert mode" is the accurate scope |
| L5-2 | Visual `r` then `Esc`; `y` then `Backspace` | `r` stays pending; "1 lines yanked" | none, or WP-121 |
| L5-3 | `d` then `⌘-Backspace`, `Alt-Backspace` or `Alt-Delete`, then `x` | the whole line "  four five six\n" is removed; equal to the base | none, or WP-121 (Alt and `⌘` keys were left as they were) |
| Q5 | Visual-mode cells | tested with `v` only | cells on `wp/118b-round12`, green, unreviewed |

## Dead keys

A dead key (a keydown with the key `Dead` before the composition) is a key: it does not put the editor in Insert mode,
and the package reads the composed character as it reads a key. The resulting text is not specified. A composition
with no `Dead` keydown (key `Process`, `Unidentified`, or none) enters Insert mode, also when a click or a composition
end came between the dead key and it. In Insert mode a dead key and its character are typed as text. The key that the
last keydown had is kept per editor, so several editors on a page do not see each other's.

Measured text after a dead key outside Insert mode: `^` then space leaves the `^` ("^four five six"); `^` then `e`
leaves `ê`; a backtick then `z` leaves the backtick. Only the first was measured at `6edca69`; the other two in
rounds 4 and 5. In Visual mode the selection is replaced (W6-6).

## (e) Never run

A real operating system input method, a physical keyboard, a real dead-key layout, a real phone, a true
back-forward-cache restore, Safari, Firefox (Q13: the owner checks them before the release), and a visible
(non-headless) Chrome for the reconnect check. Every key list above was measured with emulated input: hardware key
events and the soft-keyboard events of the browser's test interface.

## Guaranteed by the contract, never measured

These follow from the text of `DESIGN.md` §10.3 "Vim and input" (or from the code), and no cell measured them at
`6edca69`. They are not findings; they are what a later round should show or word away.

1. A composition while `F`, `t`, `T`, `[` or `]` waits, or while a key is pending in a Visual mode. The contract
   leaves these to the package, so it no longer promises them; the code does not enter Insert mode there.
2. A composition while a register or mark name is awaited (`"`, `@`, `q`, `m`, `'`, backtick). The code cancels, then
   enters Insert mode.
3. A register or mark name wait after a count (`2"`, `2@`, `2q`, `2m`) meeting a taken key. The code's `waitsForName`
   does not look at the count.
4. A stale save (409) at `6edca69` itself; last measured at `2c2f92b` (round 4: `b-409`, `reg-409`, `p4-409-vim`).
5. A soft keyboard in Insert mode with vim on, and a soft keyboard's `:`.
6. `⌘-S` saving the form.
7. The kind of the four console errors of `@` then space after `yiw` or `yy` (a page exception or `console.error`).
