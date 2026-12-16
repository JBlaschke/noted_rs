# M9 spike: highlighted bodies, live preview and modal editing

**Decision:** use syntect with two-face's *fancy* dump. Use edtui behind a noted-owned body/command adapter for an **optional Vim-inspired** mode. Keep the preview on by default when both panes fit; render from a revisioned cache, not synchronously on every key. Use the existing keymap and choice composer for a docked command section. Full Vim compatibility, especially operator composition, would change the editor decision.

This is disposable evidence against base `84f007e`, not a patch to merge. No design decisions were edited. The runnable example is `spikes/tui-editor/` (declared as a `noted-tui` example so all candidates use exactly the project's dependency graph). The server experiment changes the actual renderer and embedded CSS on this branch. No terminal, store or web server is needed to run the probes.

## A. Highlighting

### Build, lock and footprint

On an Apple M4 Max, arm64 macOS, in this worktree:

```sh
tc=$(rustup run 1.88.0 rustc --print sysroot)
export PATH="$tc/bin:$PATH" RUSTC="$tc/bin/rustc"
rustc -V                              # rustc 1.88.0
cargo build -p noted-tui --example tui-editor   # first resolution against existing lock
cargo test --locked -p noted-tui --example tui-editor -- --nocapture
cargo test --locked -p noted-server --lib spike_tests -- --nocapture
cargo tree --locked -e features -i syntect
cargo tree --locked -i cc
```

`syntect 5.3.0`, defaults off, `default-fancy`; `two-face 0.5.3+bat-0.27.0`, defaults off, `syntect-fancy`. This follows the [syntax-render engine choice](https://github.com/JBlaschke/syntax-render/blob/main/Cargo.toml) without its image renderer or default onig features. `cargo info edtui` gave **0.11.11**; its optional syntect dependency *also* uses `default-fancy`. Enable only `syntax-highlighting,mouse-support`, not `arboard` or `system-editor`. The build used the locked `ratatui 0.30.2`, `ratatui-core 0.1.2`, widgets `0.3.2`, crossterm `0.29`, textarea `0.9.5`, tui-markdown `0.3.15`.

`git diff 84f007e -- Cargo.lock` / set difference on `(name, version)`: **zero removed or upgraded**; no other resolution needed. Cargo added the following, including distinct versions beside existing bit crates:

| Introduced by | New packages and versions |
|---|---|
| Highlighting | syntect 5.3.0, two-face 0.5.3+bat-0.27.0, fancy-regex 0.16.2, bit-set 0.8.0, bit-vec 0.8.0, bincode 1.3.3, plist 1.10.5, quick-xml 0.42.0, time-macros 0.2.32, yaml-rust 0.4.5, linked-hash-map 0.5.6 |
| Editor | edtui 0.11.11, edtui-jagged 0.1.13, enum_dispatch 0.3.13 |

`cc`'s only reverse build dependency here was `ring`; no onig/onig_sys. The added packages are Rust, **not unsafe-free**: a source scan for unsafe blocks/functions/impls under each added package's `src` found sites in bincode, bit-set, bit-vec, linked-hash-map, time-macros and syntect (an `unsafe fn from_bits_unchecked`). No hits in two-face, edtui, jagged or fancy-regex. Some upstream test material is C/C++ (fancy-regex's UTF-8 test inputs, yaml-rust's handler fixture); no new compiled C library. This was a feature-tree and source inspection on the host, not a formal unsafe audit or cross-target build. Our crates retain `forbid(unsafe_code)`.

`ls -l` of the published assets, bytes on disk: two-face fancy **982,025** (with newlines, the one we use), **980,704** (alternative without); all lazy themes **62,593**. One syntax dump plus themes = **1,044,618 bytes**, before runtime decoding. Syntect's own built-ins are 368,467 / 368,082 and 5,035 respectively; edtui ships another 32,543-byte default theme dump. `with_sets` does not need those defaults. These are asset sizes, not an assertion that all of them survive linking. Review the bundled syntax/theme acknowledgements before distribution.

### What is actually recognized?

`cargo run --locked -p noted-tui --example tui-editor -- bench` took the `md` syntax from `extra_newlines()` (`text.html.markdown`), applied the actual scope-stack operations to a fence and its first source line, and separately called `find_syntax_by_token`:

| Literal fence | Embedded language scope in Markdown | Direct lookup |
|---|---|---|
| rust | `source.rust` | Rust |
| python | `source.python` | Python |
| sh | `source.shell.bash` | Bourne Again Shell |
| c | `source.c` | C |
| cpp | `source.c++` | C++ |
| toml | none | TOML |
| julia | none | Julia |

The last two get Markdown code styling but not their own keyword/string colours. A grammar being in bat's set does not install an embedding rule in Markdown. Use pulldown's fenced-block info string (first token, unknown → plain) for rendered code. For source, either extend the Markdown grammar and regenerate its dump, or override the interior ranges from pulldown's offset iterator with that language's parser; keep highlighting the Markdown delimiters. Test tilde/long/unclosed fences, indentation, language aliases and nested list/quote contexts before calling this full highlighting. No additional Markdown parser needed (D15).

### Latency: source, preview and a keystroke are different costs

Commands, in the 1.88 environment above (one `target/debug`, no release build):

```sh
cargo run --locked -p noted-tui --example tui-editor -- bench
cargo --config spikes/tui-editor/opt.toml run --locked -p noted-tui --example tui-editor -- bench
# Repeat both with `edit-bench` and `preview-bench` in place of `bench`.
```

`measure.rs` repeats headings, inline markup and one-line Rust, Python, TOML, sh and C fences. The source measurements include the Markdown grammar's TOML limitation. First corpus 40,800 bytes, 2,000 lines; second truncated to exactly `MAX_DOC_BYTES`, 1,048,576 bytes, 51,402 lines. Warm language regexes (scope probe first), two-face OneHalfDark, `split_inclusive('\n')`, `HighlightLines`, count/touch all tokens. No file I/O, terminal drawing or dump startup in the full-scan timings. Overrides at level 3 for syntect, two-face, fancy-regex, regex-automata, regex-syntax, aho-corasick, bit-set and bit-vec only. These are wall-clock samples, not throughput guarantees; other builds ran on the machine.

| Work | Plain dev | Selective dev opt-3 |
|---|---:|---:|
| Full 2,000 lines, 12,480 tokens | 9.64 s | 855 ms |
| Full 1 MiB, 320,741 tokens | 258.74 s | 21.36 s |
| Restore checkpoint, edit middle Rust identifier, stop at equal state (mean of 1,000) | 23.58 ms | 1.95 ms |
| edtui insert + 120×40 TestBackend redraw, preview off, line 1,004, warmed viewport (25 keys) | 43.4 ms/key | 3.50 ms/key |
| Existing `widgets::markdown::render` at 59 cols, 2,000 lines, no code highlighting (10 refreshes) | 17.0 ms | 17.1 ms |
| Full live preview prototype, including separately coloured code, 1,600 output rows | 211 ms | 36.8 ms |

**Incremental algorithm:** keep `(ParseState, HighlightState)` at the start of each logical line plus its styled runs; both states are cloneable and comparable. Reuse one `Highlighter`; restore the pair before the edit, process the changed line, compare the outgoing pair to the old one. Reuse the suffix only when *both* state and subsequent text alignment match (shift row keys on insertion/deletion). The custom-widget probe changes a Rust line and asserts exactly one row repainted. A changed opening fence, multiline string or comment may invalidate to EOF. Per-line checkpoints have heap costs; periodic checkpoints plus visible/recent line caches trade replay for space. edtui itself hashes lines up to the viewport, checkpoints every 100 rows, and advances at most 500 offscreen rows per render before temporarily parsing the visible range without prior context. Its key+frame figure is not the isolated one-line figure.

The existing editor already has a cache and coalesces edits until a 50 ms input poll is idle. Keep the last rendered preview visible; do expensive revision-tagged work outside `update`, coalesce obsolete requests and discard stale completions after edit/reload/resize/theme change. Cache block tokens separately from width-dependent wrapping. Never wait 21 seconds to draw the first screen or to type. The 1 MiB input size alone does not bound parse latency or expanded HTML size; plan a work/output budget with a readable plain-code fallback on the server as well.

### Server/CSP and terminal colour

`crates/noted-server/src/render.rs` on this branch retains the link/table/task/footnote transformation, inserts `ClassedHTMLGenerator` only for fenced source, then runs **all output through the existing ammonia builder**. `rust_fence_survives_existing_sanitizer` exercised the real entry point; abbreviated output:

```html
<pre class="syn-code"><code><span class="syn-source syn-rust">…<span class="syn-storage syn-type syn-function syn-rust">fn</span> …&lt;tag&gt;…</span></code></pre>
<p><span class="">ok</span></p>
```

Only two allowlist extensions: `pre` may use `syn-code`; `span` may use the exact class tokens emitted by the generator for this document (obtained from generator markup, *before* combining with raw Markdown HTML). No general `class` attribute permission, no new `code` attributes, no `style`, no script or event attribute. A raw span can borrow an allowed syntax class of the same document; these are styling labels, not trust markers. Test checked that the unrelated class, inline style, handler and script content disappeared and that literal tag text inside code stayed escaped. Existing `sanitized_markup_and_literal_code` and property tests cover other tags, attributes and links. Finite tests, not a sanitizer proof.

`cargo run --quiet -p noted-tui --example tui-editor -- css` generates [`syntax.css`](../../../spikes/tui-editor/syntax.css), 7,039 bytes: `css_for_theme_with_class_style`, `SpacedPrefixed { prefix: "syn-" }` on both sides, OneHalfLight then OneHalfDark in `@media (prefers-color-scheme: dark)`. The spike includes this in `/static/app.css` via `assets.rs`; no new route, inline stylesheet, JS, runtime fetch or CSP change. No browser contrast/visual audit.

TUI: `preview.rs` converts each `(syntect Style, text)` to `Span::styled(text, Style::fg(Color::Rgb(r,g,b)))` (no ANSI-string intermediary); edtui's built-in mapper also uses the foreground RGB only. TestBackend verified that `fn` and `answer` have different cell colours **in both panes**. A themed RGB foreground without its assumed background can be unreadable. Recommend `theme.rs` own capability/palette selection: use an explicit light/dark theme in true-colour mode; for 256 colours use indexed nearest palette entries if a theme/background is known; for unknown/16-colour default, map scopes (comment → dim, keyword → accent/bold, string/number → named colours, other → terminal default), with `NO_COLOR` retaining only weight/underline. Do not quantize a whole theme to 16 literal RGB values or force a panel background. edtui's stock highlighter cannot supply this scope mapper: use its custom `Highlight` ranges for visible rows (character indices, not byte offsets), or add an upstream mapping hook. The small custom widget demonstrates `theme.color()` around tokens. Actual 16/256-colour terminals, grapheme clusters and palette contrast were not visually verified.

## B. Which editor?

### 1. edtui: use the editor, qualify the Vim promise

**Build and ownership:** same Cargo example/build above; no second ratatui generation or compatibility adapter. `EditorEventHandler::vim_mode().on_key_event(key, &mut EditorState)` works directly with noted's crossterm keys. Both objects must persist across events (pending multi-key actions live in the handler). No terminal access or store I/O is required; disable OS clipboard for pure updates. The clipboard is an internal `Rc<RefCell<…>>`: keep editor state on the UI thread, pass an immutable revision to workers. `EditorView::new(&mut state)` updates viewport/highlight cache while drawing; noted's `view(&State, …)` needs a UI-local `RefCell` around the widget state or a separate mutable render-state interface. Cloning the whole editor for each draw would lose viewport state and copy undo history. Page and mouse movement need current layout; `TestBackend` suffices.

`src/events/key.rs` in the published crate has an explicit sequence table. `sample_bindings` drove a fresh state per sequence (`"one two\nnext"`), checked bytes and cursor; this is the distinction between implemented bindings and general Vim grammar:

| Area | Available | Limit / observed result |
|---|---|---|
| Navigation / insertion | `h j k l`, `w b e`, `0 _ $`, `gg G`, `i a I A o O`, find/till, bracket match, paragraph movement | `_` rather than `^`. No numeric count parser: `2l` ended at col 1, not 2. |
| Operators / objects | `x dd dw D cw`, `diw/ciw`, inner quote/bracket/paren forms, visual inner objects; dedicated find/till and big-word actions | Fixed combinations, not arbitrary operator × motion. `daw` left text unchanged (then moved on `w`). No general `aw`, `ip`, `yi…`, `cc`, `C` or `d$` binding. `wciwZ<Esc>` produced `oneZ `, not `one Z`, at EOL. |
| Visual / clipboard | `v` character selection; `V` line selection; `d/x`, `y`, `c`; `yy p P` | `Vd` deleted first line, `yyp` duplicated it. One clipboard, no named/numbered register bank or blockwise Ctrl-V. |
| Repeat / history | `.` replays the last repeatable action **and recorded inserted characters**; `u`, Ctrl-R | `x.` removed two characters; `iZ<Esc>.` on `ab` produced `ZZab`; `xu` + Ctrl-R removed one. The recorder collects `InsertChar`, not a transcript of arbitrary motions/deletions inside an insert session. Undo/redo use full `Vec<Vec<char>>` snapshots, up to 100 on each stack. |
| Search / command line | `/` enters search; Enter accepts, `n`/`N` move matches | `/two<Enter>` selected col 4. No Ex command line; implement `:w :q :wq :x` by dispatching **existing** save/dirty/leave effects, including async failure. No promise of Vim regex/search flags. |

**Rendering/input:** `SyntaxHighlighter::with_sets(theme, theme_set, md_syntax_ref, syntax_set)` accepts our two-face set. Built-in highlighting is syntect default-fancy, experimental API, not a pluggable iterator over arbitrary spans. `state.add_highlight` is a separate range/selection overlay API. `wrap(true)` soft-wraps by character display width; that is not the current word-or-glyph wrap. Tabs are fixed-width expansion, not Vim tab stops. `wide_tab_paste_and_mouse` drew `界\tword` into eight columns at tab width four: `w` at x=6, `r` on row two, clicking x=6 produced data col 2, bracketed `Event::Paste("ONE\nTWO")` inserted both lines. Upstream maps down/up/drag and wheel, paste in normal/insert/visual (not search). Noted already enables bracketed paste; mouse would require terminal capture/restore and a `Msg` route, since `app.rs` drops mouse events. Scalar-indexed lines aren't grapheme editing: test combining accents and ZWJ emoji before promising it.

**Bytes:** upstream `Lines::from` calls `str::lines()`, preserves a final empty row on trailing LF, but normalizes CRLF: `"a\r\nb\0" → "a\nb\0"`. NUL and absence of final LF survive. `exact_edit_roundtrip` tested the wrapper actually used by the prototype: split on CRLF for uniformly CRLF-terminated lines, otherwise split on LF preserving literal CR; keep empty last row; serialize using the remembered separator. Insert + undo restored exact bytes for empty, unterminated, multiple trailing lines, mixed endings, NUL, tab and wide text. Port the existing paste convention deliberately; do not apply paste normalization to loaded bytes. Apply the 1 MiB **document** bound to the serialized document including metadata at save; retain rejected text for correction/draft. edtui's snapshot model can consume roughly 4 MiB just for the scalar values per 1 MiB ASCII undo snapshot (~400 MiB for 100 before row allocations). Measure session RSS and get a bounded-history solution before enabling for large bodies; the parser timings do not test memory exhaustion.

**Maintenance:** MIT, published repository `preiter93/edtui`; crates.io index `pubtime` shows 0.11.8/9 on Nov 15/22 and 0.11.10/11 on Dec 2/6, 2026. Active recently; upstream itself labels the highlighter experimental, declares no MSRV, and compatibility here is for this locked graph. Two-face is MIT OR Apache-2.0 (its grammar/theme payload has upstream notices).

### 2. Keep ratatui-textarea 0.9.5 and add Vim

This is the current working editor. `textarea_modal_dispatch_can_cut_a_word` in `alternatives.rs` builds with the same ratatui: select, `move_cursor(CursorMove::WordForward)`, cut, undo; `one two → two → one two`. `TextArea` gives logical lines, cursor/movement, selection, clipboard, undo/redo, paste and word/glyph wrap. **No API to set per-token styles on buffer text.** `set_style`, cursor/line-number, selection, placeholder and single search-match style are not a list of arbitrary styled ranges. Inspect `ratatui-textarea-0.9.5/src/textarea.rs` public setters. Styling a separate `Paragraph` underneath doesn't survive the editor painting; overlaying afterwards duplicates cursor/selection/scroll/wrap mapping.

Estimate for the requested subset: **900–1,600 production lines** for a modal parser and editor commands over these primitives, plus roughly 600–1,200 test lines; add **300–700** lines and maintenance of a renderer extension/fork for reliable token runs, or a separate viewport implementation. These are estimates, not measured patches. Operators must compute exclusive/inclusive ranges, count prefixes, linewise yanks and puts; `.` must repeat the semantic change including inserted text, and one Vim command must undo as one action. Those costs remain even with insert mode and ordinary paste already working. Least disruptive for a small navigation-only mode, poor fit for *both* requirements here.

### 3. Own the widget and modal language

`custom_widget_stops_at_first_unchanged_boundary` builds a real `Widget` over source rows, syntect checkpoints, styled lines and a minimal normal/insert switch. It inserts a space before `fn`, repaints exactly one line and verifies distinct coloured cells at the shifted coordinates. No third editor dependency. This only proves the rendering/cache seam.

Engineering estimate for a shippable specified subset, **about 1,800–3,200 non-test Rust lines**, plus **1,000–2,000 test lines** (not Vim parity):

| Piece | Rough production lines | Acceptance surface |
|---|---:|---|
| Row edits, cursor/width mapping, scrolling, soft wrap, highlights, byte-preserving I/O | 450–800 | Empty/final lines, CRLF/mixed/NUL, tabs/wide/combining, paste, resize, 1 MiB, edit under a multiline token |
| Modes, `hjkl w b e 0 ^ $ gg G`, counts, `i a I A o O`, ranges `iw aw i" i( ip` | 400–700 | Empty words, punctuation, whitespace and EOF, quotes/nesting, paragraphs, prefix cancellation/counts |
| `x dd dw d$ D cc cw C yy p P`, `v V` + `d y c`, history `u`/Ctrl-R and `.` | 650–1,150 | Character vs linewise ranges, newline joins, last-line deletion/put, grouped changes, redo invalidation, repeats at new positions/counts |
| `/ n N`, `:w :q :wq :x`, asynchronous save/leave, mode hints and preview integration | 300–550 | Search direction/wrap/miss, dirty prompts, delayed stale/error replies, modal Esc and global keys |

Use table-driven buffer/cursor/register/mode/undo traces plus round-trip properties and styled TestBackend frames, not one snapshot per binding. This choice makes bounded undo, theme mapping and command semantics ours but also makes Unicode editing, cursor placement and Vim corner cases ours indefinitely.

### Recommendation and live split proof

Choose **edtui with an adapter** if the feature is “a Vim mode” rather than “every listed sequence has Vim's semantics.” Add the four noted-specific `:` commands, mode indicator, reliable normal/insert Esc routing and targeted corrections for agreed bindings first. Preserve ordinary nonmodal editing as a user choice: its Emacs-style handler is an option, not evidence of drop-in textarea parity. Don't change `e`/`E`, hash-precondition saves, stale retry, unsaved-choice/draft/SIGINT handling; wire the adapter into `views/editor.rs`. The owner does **not** get full operator grammar/counts/text objects, named registers, complete `.` semantics, Ex or word-wrap parity for free. If those are hard acceptance criteria, choose the owned modal widget over accumulating independent edtui key overrides. D25 and §9 would need an explicit revision for either switch.

`cargo run --locked -p noted-tui --example tui-editor` draws actual TestBackend frames (first rows, blank padding elided below). `edit_and_preview` types `wiNew <Esc>`, checks `# New Tasks` in the buffer and `New Tasks` on the right, checks Rust token colours in both insert and normal mode, then presses F2 and confirms the preview disappears.

```text
120×40  left 60 columns           right 60 columns
        # Tasks                   Preview
        ```rust                   Tasks
        fn answer() -> i32 { 42 } fn answer() -> i32 { 42 }
        ```

 80×24  # Tasks                   (full width editor, preview auto-hidden)
        ```rust
        fn answer() -> i32 { 42 }
        ```
```

The current editor already splits at 100 columns and toggles with F2, but preview is off initially and replaces the narrow editor. The prototype keeps the preference while narrow and restores the split on widening. Its preview handles **top-level** fenced code directly and delegates prose to noted's Markdown renderer. For production, add a code-line hook in tui-markdown or an event-aware adapter inside `widgets/markdown.rs` before wrapping; splitting prose into independent fragments can lose cross-block references and doesn't handle nested fences. Preserve noted links, tables, wrapping and scroll anchors. A full highlighted preview at 2,000 lines took 211/37 ms before terminal output (table above); the prototype rebuilds on draw to expose this cost. Default-on needs cached/deferred rendering.

## C. Richer panels and a live command section

This is mainly a frame/focus change. `app::frame_parts` is already the single geometry source for header, status/errors, composer, hints and body/scroll calculations. Tree already has a list/detail split; Item already has focusable regions; Todos has compact detail below 80 columns. `theme.rs` supplies headings, dividers, rows and wrapping. `Prompt::palette` already builds choices from `keymap::available`, filters case-insensitive substrings on each key, and dispatches the selected key. Dock that chooser when focused, show a short command hint otherwise, and retain prompt/search/editor ownership of printable keys. Prefer stronger headings and a divider before costing borders/backgrounds: those would reverse D23 and cost precious narrow-screen rows. Keep wrapped recovery messages readable and preserve the five-row body rule. Estimate 2–4 days for shared geometry/command focus and tests, plus 1–2 days per list/detail view, assuming the existing selection model and no new store operations.

Split ownership: (1) frame/contract WP owns `app.rs`, `theme.rs`, geometry and architecture frame tests; establish an API for the dock and content areas. (2) command WP owns `keymap.rs`, `widgets/prompt.rs` and palette tests; consume the focus API, no second registry. (3) tree/todos/item view WPs own their individual views and snapshots; use a single shared detail renderer, assigned before parallel work. (4) editor WP owns `views/editor.rs`/editor tests; Markdown WP owns `widgets/markdown.rs` and renderer tests. One integration owner updates the shared `tree.rs` cross-view snapshot matrix after layout settles. `tests/snapshots` has **69** files: review nine `architecture__frame_*` at 120×40, 80×24 and 40×12, composer/palette, `tree__view_*` text+styles, editor split, todos/item/search/sync/help. Not every snapshot changes. Also check `frame_sizes_and_styles`, `palette_replays_view_keys_and_the_editor_owns_input`, `view_hints_are_bound_and_survive_messages`, compact/scroll/error tests, ASCII/mono and no-reverse styles. Review the actual resized frames before accepting snapshot updates.

## Verification and limits of the spike

- `cargo fmt --all --check` and `cargo clippy --workspace --all-targets --locked -- -D warnings` passed with the host toolchain (1.100.1). Separately, Clippy 1.88 reported three pre-existing `nonminimal_bool` expressions in `render.rs` and `pages/item.rs` under `-D warnings`; the MSRV compiler built and tested the code successfully.
- `cargo test --workspace --locked` on 1.88: **585 passed, 3 ignored** excluding five nested child-harness invocations counted again in stdout. `cargo test --locked -p noted-tui --example tui-editor`: **6 passed** separately. `rust_fence_survives_existing_sanitizer` also ran standalone with the rendered HTML printed. Frames were inspected from the executable, not just compiled.
- No live terminal/browser QA, Linux/musl build, 1 MiB single-line stress, long-session allocation profile, upstream patch or complete modal conformance suite. Code budgets and WP durations are estimates. The spike did not integrate a replacement widget into the real saving/draft loop or implement a second editor in the browser. Keep these distinct from the measured build, body, styling and latency results.
