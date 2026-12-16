# Spike M9: web editor (CodeMirror 6 + vim) — findings

Branch `spike/m9-web` (never merged). Date of the runs: 2026-12-16, macOS, Chrome (headless, DevTools pipe),
Firefox 162 (WebDriver BiDi, smoke only), node 26.15.0, npm 11.21.3, Rust debug and release builds of `noted`.

**Verdict.** The working assumption holds: one vendored, prebuilt CodeMirror 6 + vim bundle enhances the
edit `<textarea>`, with **no CSP change**, with the data fidelity of today's form, and without JavaScript the
page is unchanged. Three conditions: (1) mount the editor in a **Shadow DOM** (that is what makes the CSP
result work; it has a Safari history, see E and Risks), (2) **default to the plain textarea under
`pointer: coarse`**, (3) the bundle is large (971 KB minified, 333 KB gzip) and the server does not compress.

Everything below was run; "not checked" is stated where it was not.

## 0. What was built on the branch (prototype, throw-away)

| Path | What |
|---|---|
| `spikes/web-editor/` | `package.json` (exact versions), `package-lock.json`, `build.mjs` (esbuild), `src/*.js`, `sizes.sh`, `notices.mjs`, `refresh.sh`, `bundle.sha256`, `THIRD_PARTY_NOTICES.txt`, `experiments/split.mjs`, `harness/*.mjs` (browser runs) |
| `crates/noted-server/assets/editor.js` | the built bundle (global `NotedEditor`, IIFE, 971,123 bytes) |
| `crates/noted-server/assets/editor-boot.js` | glue (166 lines): toolbar, localStorage, lazy load of `editor.js`, live preview, scroll sync, save keys |
| `crates/noted-server/assets/css/item.css` | `.editor-*` rules and `--tok-*` colour tokens (light and dark) |
| `crates/noted-server/src/pages/item.rs` | `data-editor`/`data-preview` on the form, `POST /preview` handler (`item::preview`), +50 lines |
| `crates/noted-server/src/{app.rs,assets.rs}` | route, two more assets |
| `crates/noted-server/src/guard.rs` | **spike only**: `NOTED_SPIKE_CSP` env overrides the CSP header (so other policies can be tried without a rebuild); `NOTED_SPIKE_NONCE` (in `item.rs`) adds `data-nonce` to the form. Do not merge these two. |

`cargo test -p noted-server --locked` passes with the prototype (all result lines `ok`). fmt and clippy were not run (spike).

Run the browser checks: `cargo build -p noted --locked && cd spikes/web-editor/harness && node editor.mjs [typed fidelity keys stale nojs preview shots phone]`,
`sh -c "node csp.mjs default|nonce|style-inline|style-elem-nonce [--light]"`, `node firefox.mjs`.
Results of the last run: `editor.mjs` every scenario PASS (about 60 checks), `csp.mjs` as in B, `firefox.mjs` 13/13.

## A. The bundle

### Build

`spikes/web-editor/`: `npm ci --ignore-scripts && node build.mjs --out ../../crates/noted-server/assets/editor.js`
(`refresh.sh` does this plus notices and the hash file). esbuild 0.28.2, `format: iife`, `target: chrome110, firefox110, safari16`,
`legalComments: none`, no source map.

Exact versions (`package.json`; `package-lock.json` pins the rest):

```
@codemirror/commands 6.11.2     @codemirror/lang-cpp 6.0.3      @codemirror/lang-css 6.3.1
@codemirror/lang-html 6.4.12    @codemirror/lang-javascript 6.2.5   @codemirror/lang-json 6.0.2
@codemirror/lang-markdown 6.5.3 @codemirror/lang-python 6.2.1   @codemirror/lang-rust 6.0.2
@codemirror/lang-sql 6.10.0     @codemirror/lang-yaml 6.1.4     @codemirror/language 6.13.1
@codemirror/legacy-modes 6.5.5  @codemirror/search 6.7.3        @codemirror/state 6.7.6
@codemirror/view 6.44.3         @lezer/highlight 1.2.5          @replit/codemirror-vim 6.4.0
dev only: esbuild 0.28.2
transitive in the bundle (lockfile): autocomplete 6.20.4, @lezer/markdown 1.8.3, @lezer/common 1.5.7, @lezer/lr 1.4.14, style-mod, w3c-keyname, crelt, @marijn/find-cluster-break, @replit/codemirror-vim-core ...
```

(`@codemirror/state` is 6.7.6: the 6.6.1 the brief expected does not exist in the registry.) 36 packages end up in the bundle;
`npm ci` reports 0 vulnerabilities.

### Languages (fenced code in Markdown, resolved by info string)

| From Lezer grammars (`@lezer/*` via `@codemirror/lang-*`) | From `@codemirror/legacy-modes` (`StreamLanguage`, regex tokenizer, no syntax tree) |
|---|---|
| Rust, Python, C and C++, JavaScript/JSX, TypeScript/TSX, HTML (with embedded CSS/JS), CSS, JSON, YAML, SQL (standard + PostgreSQL) | Julia, shell (bash/zsh/sh/console), TOML, diff |

Markdown itself is Lezer (`@lezer/markdown`). The aliases are in `src/langs.js` (`rs`, `py`, `c++`, `js`, `ts`, `sh`, `bash`, `jl`, `yml`, `patch` ...).
Julia and the shell have no Lezer grammar of equal quality in the CodeMirror org; legacy modes are the standard choice and are small (9 KB for all four).

### Sizes (bytes, `sh sizes.sh`; gzip -9; brotli default)

| Variant | minified | gzip | brotli |
|---|---:|---:|---:|
| **full** (core + md + 16 languages + vim) | 971,123 | 333,326 | 276,267 |
| no vim | 843,757 | 292,814 | 242,182 |
| no languages (vim kept) | 676,128 | 228,085 | 194,011 |
| core only (no vim, no languages) | 547,183 | 187,223 | 159,581 |

Vim costs 127 KB min / 40 KB gzip. The 16 languages cost 295 KB min / 105 KB gzip. Core (state, view, commands, search, markdown, highlight style) is 547 KB min.

Largest contributors (bytes in output): `@codemirror/view` 169,601; `@lezer/cpp` 103,128; `@replit/codemirror-vim-core` 95,418;
`@lezer/rust` 83,115; `@lezer/javascript` 77,870; `@codemirror/state` 47,200; `@lezer/python` 37,434; `@lezer/markdown` 36,658; `lang-sql` 32,048.
The C/C++, Rust and JavaScript grammars are 264 KB of the 971 KB. (Dropping TypeScript is not possible; it shares the JavaScript grammar.)

The app serves assets with `Cache-Control: no-cache` plus a content-hash ETag (`assets.rs`), so the bundle is downloaded once per version and revalidated with a 304
afterwards. The server does **not** compress (no layer in `app.rs`; `Caddyfile` and `nginx.conf` of the repo enable no compression): on a plain deployment the first edit page
costs 971 KB on the wire, against 15 KB for all CSS and 13 KB for `app.js`. See "Compression" below.

### Is lazy loading worth it?

The glue already lazy-loads `editor.js` (only edit pages with a `data-editor` form load `editor-boot.js`, and `editor.js` is fetched only when the editor is on).
So users who switch the editor off, and every phone by default, never fetch it. Splitting the bundle further (`experiments/split.mjs`, esbuild `splitting`, ESM, dynamic `import()`):

| Chunk | minified | gzip |
|---|---:|---:|
| core + markdown + commands/search + lr + autocomplete | 413,341 | 137,271 |
| vim | 122,939 | 39,169 |
| Rust / C+C++ / JavaScript / Python / SQL / HTML / CSS / YAML | 83,742 / 103,952 / 86,947 / 44,642 / 32,359 / 28,686 / 28,195 / 13,376 | 29,518 / 33,240 / 33,635 / 18,553 / 12,962 / 11,410 / 12,499 / 5,827 |
| JSON, Julia, shell, TOML, diff | 2.5 / 5.4 / 2.6 / 1.2 / 0.3 KB | 1.5 / 2.1 / 1.2 / 0.6 / 0.3 KB |

Sum of the chunks (971,204 min, about 340 KB gzip) is the same as the single file. Lazy loading would save at most the 40 KB gzip of vim for users with vim off and
part of the 164 KB gzip of the languages for notes that contain no code block. Cost: ESM chunks under `/static/` (the assets table is a fixed list of files, so 17 more entries or a
directory), `import()` of a same-origin file is allowed by `default-src 'self'`, but the refresh script, the hash pin and the asset list all get bigger, and a fenced block would highlight late.
**Not worth it for a first version**; one file. Worth it only if the size is a problem after compression (below) — then split off the languages first (164 KB gzip, 17 files),
not vim (40 KB).

### Compression

Precompress at refresh time and embed `editor.js.br` (276 KB) next to `editor.js`, serving it when `Accept-Encoding` has `br` — a small change in `assets.rs`, no dependency.
(A `tower-http` compression layer would add a crate; not tried.) Not built in the spike.

### Licences

Everything in the bundle is **MIT**: all `@codemirror/*`, `@lezer/*`, `style-mod`, `w3c-keyname`, `crelt`, `@marijn/find-cluster-break` (copyright lines "Copyright (C) 2016/2018/2020/2024 by Marijn Haverbeke and others", per package in `THIRD_PARTY_NOTICES.txt`), and `@replit/codemirror-vim` / `-vim-core` ("Copyright (C) 2018-2021 by Marijn Haverbeke and others"). esbuild (MIT) is dev-only and not in the output.
The repo is BSD-3 (`LICENSE`), which is compatible. MIT requires the copyright and permission notice to travel with copies, and `legalComments: none` removes them from the bundle,
so the repo needs a **third-party notice file**: `spikes/web-editor/THIRD_PARTY_NOTICES.txt` is generated by `notices.mjs` from the esbuild metafile (36 packages, 11 distinct licence
texts, 15 KB) and lists name, version and licence text per package. Ship it as `THIRD_PARTY_NOTICES` in the repository root (and in the release archive; optionally serve it at `/static/`).
It should be regenerated by `refresh.sh`, never edited by hand.

### Reproducibility

```
node build.mjs --out dist/a.js ; node build.mjs --out dist/b.js ; shasum -a 256 dist/a.js dist/b.js assets/editor.js
fb6d6ef8599c6c9bc74f125da446697066f92510700de32a2fa80ae49c72e162  (all three)
```

Earlier in the spike three builds (two in place, one from a fresh `npm ci` in another directory) also agreed, and `refresh.sh` (full `npm ci` + build) reproduced the committed bytes.
No absolute path is embedded (`grep /Users/` finds nothing). Reproducibility depends on the lockfile and on esbuild's version, both pinned.

## B. Content-Security-Policy

Present policy (`guard.rs`): `default-src 'self'` (nothing else). Procedure: serve the bundle from `noted serve`, open `/items/<id>/edit` in headless Chrome, record
`securitypolicyviolation` events and console messages, check that the editor is styled (computed style of `.cm-editor`, `.cm-scroller`), open the vim command line (`:`) and the vim search (`/Slurm`),
and Cmd-F (CodeMirror search panel).

| Mount | Policy | Result |
|---|---|---|
| light DOM (`?light`) | present (`default-src 'self'`) | **fails**: 2+ violations `style-src-elem` blocked `inline` from `/static/editor.js`; console `Applying inline style violates ... 'default-src 'self''`; editor unstyled (`.cm-scroller` display `block`, border `0px`, no background) |
| light DOM | `default-src 'self'; style-src-elem 'self' 'nonce-N'` plus `EditorView.cspNonce.of(N)` | 0 violations, 0 console messages, styled |
| light DOM | `default-src 'self'; style-src 'self' 'nonce-N'` | 0 / 0, styled |
| light DOM | `default-src 'self'; style-src 'self' 'unsafe-inline'` | 0 / 0, styled (but weakens) |
| **shadow root (default)** | **present policy, unchanged** | **0 violations, 0 console messages, styled** (`adoptedStyleSheets.length` 1, no `<style>` element) |
| shadow root | each of the policies above | same: 0 / 0 |

Why: CodeMirror's `style-mod` injects its CSS as a `<style>` element in `document.head`. When the editor lives in a shadow root, `style-mod` uses a constructable stylesheet
(`adoptedStyleSheets`), which is not subject to `style-src-elem`. No nonce, no policy change.

Answers:

* **Does CM work unchanged?** Not in the light DOM under the present CSP; yes in a shadow root.
* **Smallest working policy.** For a shadow-root mount: none, the present policy. For a light-DOM mount: `style-src-elem 'self' 'nonce-N'` with a fresh nonce per response, set on CM via `EditorView.cspNonce`
  (the glue reads it from `data-nonce` on the form). What it weakens: nothing that is not already controlled by the server; it opens inline `<style>` only to elements carrying the nonce, but needs a per-response nonce
  in `guard.rs` and in `layout`, and it makes cached pages impossible (none are cached today).
* **`style=` attributes.** The vim command line (`.cm-vim-panel`) and the search panel set inline styles with `element.style.x = ...` (CSSOM). That is not blocked by CSP (`style-src-attr` governs parsed attributes, not CSSOM);
  confirmed: no violation in any variant. `style-src-attr` is therefore not needed.
* **Vim command line and search panel.** Both work under the present policy in the shadow mount: `:` opens `.cm-vim-panel`, `/Slurm` moves the cursor to "Slurm", Cmd-F opens `.cm-search` (5 inputs, 6 buttons). 0 violations.
* **Other CSP surfaces.** The editor runs from `/static/editor.js` (script `'self'`); no `eval`, no `Function`, no inline script, no other origin, no `blob:` or `data:`. The glue is a separate asset, not inline.
* Firefox 162 (WebDriver BiDi smoke, `firefox.mjs`): shadow root + adopted stylesheet, 0 CSP violations, typing, Esc, Ctrl-S and `:w` as in Chrome.

Screenshots (read): `target/spike-shots/csp-*.png` (not committed).

## C. Enhancement and data

### The prototype

`<form data-editor data-preview="/preview?item=ID" data-draft>` with the unchanged textarea `name=body`. `editor-boot.js` (deferred) builds a toolbar and, when the editor is on, loads
`/static/editor.js`, hides the textarea (it stays in the DOM and the form), mounts CodeMirror in a shadow root, and on every document change copies the text into the textarea and dispatches a bubbling `input`
event. All form actions, the hidden `hash`, `csrf`, `escaped_body` and the server's Preview button are the existing ones.

* **Toolbar.** Above the text: `Write | Preview` tabs (below 900 px), a "Live preview" checkbox (from 900 px), "Editor" and "Vim keys" checkboxes (Vim is shown only while the editor is on).
* **Remembered.** `localStorage` keys `noted.editor.rich`, `.vim`, `.preview`. Defaults: rich = vim = `!matchMedia('(pointer: coarse)').matches`, preview = true. No cookie, no server state.
* **Phone default.** Under `pointer: coarse` the editor and vim are off: the page shows the plain textarea (checked at 390×844 touch emulation: `rich false, vim false, editorMounted false, textareaVisible true`); the "Editor" checkbox turns it on.
* **Keys.** Ctrl-S / Cmd-S → `form.requestSubmit()`. vim `:w`, `:wq`, `:x` save; `:q` with unsaved changes stays and shows "unsaved changes: use :q! to discard" (dirty = differs from the value at load); `:q!` follows the Cancel link without saving.
  `Esc` is stopped from propagating while vim is on (it must not close anything: with vim on the page saw 0 Escape events, without vim 1) and it never leaves the page.
* **Without JavaScript**: the HTML has no editor markup (the toolbar, panes and host are created by the script), the textarea is visible at its normal width (690 px), the server's Preview button renders the preview and Save stores the body.
  Checked with `Emulation.setScriptExecutionDisabled`.

### What the browser runs showed (Chrome, `harness/editor.mjs`; `PASS` for each)

| Check | Result |
|---|---|
| Typed text (`<b>&amp;`, quotes, backslash, Polish, CJK, emoji; via `Input.insertText` and key events) | stored byte for byte; the textarea mirrors the editor after every change; 77 `input` events reached the `app.js` draft tracking |
| Markdown list continuation (CM keymap) | works: Enter after `- one` gives `- ` |
| **CRLF body**, edit title only | stored body unchanged byte for byte (`one\r\ntwo\r\nthree\r\n`) |
| **no final newline**, edit title only | unchanged |
| **lone CR**, **U+2028**, **U+0001**, **zero-width space**, edit title only | unchanged |
| **NUL** body (`escaped_body`) | editor shows the escaped text `left\0mid \\ back` (the same text a plain textarea shows), the hidden `escaped_body` stays, title-only save keeps the stored NUL, and a body edit stores a real NUL: identical to the plain textarea |
| Body edit on the CRLF / lone-CR bodies | stored with LF only, **identically** from the editor and from the plain textarea (the server's `lf()`) |
| Stale save: the 409 page | re-renders the form with the draft inside the editor, hidden `hash`, `data-draft` present |
| "Apply to current version" | saves the draft |
| `Preview` intent / failing live preview | the hidden server Preview button is shown again with a short message (checked with a bad csrf: 403) |

Why title-only saves are safe: `patch()` in `item.rs` sends a body only when `lf(item.body) != submitted body`. The editor never changes that decision, because the textarea's value is whatever was loaded
until the user types.

**What the server does today about line ends.** `lf()` replaces `\r\n` and `\r` with `\n` on every submit, and the hidden-field comparison uses the LF form. Browsers serialise textarea newlines
as CRLF in a form POST, so a plain textarea already forces CRLF → LF on any body edit. The prototype therefore does not change any behaviour; a stored CRLF body is normalised to LF on the first body edit
whichever way it is edited. That is existing behaviour, worth a line in the user documentation.

**What CodeMirror does with line separators.** The default line separator split is `\r\n|\r|\n` (so a lone CR shows as a line break, as in the `odd` case where the editor showed LF-only text),
the document is always LF inside, and `doc.toString()` yields LF. U+2028/U+2029 are not line breaks for CM; they stay in the text (confirmed unchanged in the stored body of the `odd` case) and are drawn as
special-character placeholders by CM's default `specialChars` (documented behaviour; the placeholder was not looked at). A control character like U+0001 likewise survived the round trip (stored unchanged).

### Not covered / caveats

* The editor never saw a body larger than 124 KB (the 2,000-line case). `MAX_DOC_BYTES` bodies were not tried in the editor.
* The `data-draft` leave-page warning uses the existing `input` listener on `main`; checked only that the events arrive.
* Undo history is per editor, and the textarea's own native undo is lost when the editor is on (expected).

## D. Live preview

* **Endpoint.** `POST /preview?item=ID` (CsrfForm, same `ItemForm` as the edit form), body rendered by `render_markdown` (ammonia-sanitised), returned as an HTML fragment `200 text/html`. A bad `csrf`
  returns 403 with an empty body (no redirect). The NUL escape is decoded as in `save_edit`. About 50 lines in `item.rs`.
* **Client.** Debounce 250 ms; `AbortController` cancels the in-flight request when a newer one starts. Checked: three edits 300 ms apart start three requests and abort the first two; four keystrokes
  within the window send one request; the preview shows the newest text. Fetch errors fall back to the server Preview button.
* **Round trip, 2,121-line body (123,902 bytes, 171,351 bytes of HTML), loopback, 10 requests:**

  | Build | min | median | p95 | max |
  |---|---:|---:|---:|---:|
  | debug | 48.9 ms | 49.7 ms | 52.1 ms | 60.8 ms |
  | release | 5.2 ms | 5.8 ms | 6.8 ms | 6.9 ms |

  Replacing the DOM of the preview pane takes a median of 2.1 ms. The debounce (250 ms) dominates, not the server or the DOM. Over a real network add the network round trip and 171 KB of HTML
  (uncompressed; 125 KB bodies are rare).
* **Layout.** From 900 px: Write and Preview side by side (checked at 1280: both 528 px high, 106 px and 646 px from the left, `scrollWidth` 1280). Below 900 px: a Write/Preview two-way switch
  (tabs `display: flex`, the preview hidden until selected; at 899 px verified). On a phone the preview tab shows the rendered body (checked at 390 px).
* **Scroll sync.** Proportional (scroll ratio editor → preview) is a few lines and works for the 2,000-line body (editor 0.5005, preview 0.5005 at mid scroll). It drifts around images, tables and long code
  blocks. **Cheap:** proportional sync, one direction. **Not cheap:** exact sync by block needs source positions in the HTML. `render.rs` uses `pulldown-cmark` and `ammonia`; block start offsets from `Parser::into_offset_iter()` would have to be emitted as a
  `data-line` attribute on block elements and allowed through the ammonia attribute list, then the client maps CodeMirror's top line to the nearest block (and the other way for clicks). Probably a day of work with tests; not tried.

## E. Phone

Chrome touch emulation, 390×844 (`Emulation.setTouchEmulationEnabled`, `setEmitTouchEventsForMouse`, `(pointer: coarse)` true): the page defaults to the plain textarea with vim off.
After tapping the "Editor" checkbox the CodeMirror editor mounts; typing (`Input.insertText`) reaches the editor and the textarea; a double tap selects a word (`quick`); the Write/Preview switch
works; toolbar and button targets are all ≥ 44 px high (list of offenders empty); no horizontal scroll at 390 px (`scrollWidth` 390) nor at 320 px (editor 261 px wide). Screenshots read:
`phone-390-editor.png`, `phone-390-preview.png`, `phone-320-editor.png`.

**Emulation is not a phone.** It does not run iOS Safari, the iOS keyboard (autocorrect, autocapitalise, swipe, dictation), Gboard composition or the native selection handles. Nothing here was run on a real
iOS or Android device or in desktop Safari.

What the CodeMirror docs, changelog and issue tracker say (looked up 2026-12-16):

* CM6 is a `contenteditable` editor and takes over input. Marijn Haverbeke: "Mobile Safari on iOS isn't much better" than Android
  ([ProseMirror forum, Contenteditable on Android is the Absolute Worst](https://discuss.prosemirror.net/t/contenteditable-on-android-is-the-absolute-worst/3810)): on-screen Android keyboards (Gboard, Samsung, LG) use compositions and often send no key events.
* Changelog of `@codemirror/view` (<https://codemirror.net/docs/changelog/>) shows a steady stream of mobile fixes: 6.43.2 (2026-06) iOS shift-modifier on virtual Enter/Backspace; 6.38.5 Safari 26 scroll-on-focus;
  6.26.0 iOS autocorrect on Enter in two events; 6.23.0 iOS select-all; 6.1.2 iOS composition aborted by scroll; 0.17.2 Android Enter in a composition.
* Open or recent Android issues in `codemirror/dev` (GitHub, **archived 2026-04-15**; I did not check where development continues): #1675 selection drag handle gets stuck (open, Feb 2026), #1663 unusual scrolling on some devices (open),
  #1556 Android screen-reader navigation by lines (open), #1504 Samsung keyboards' predictive text breaks the editor state (closed Nov 2025), #1584 Heliboard + Firefox Mobile (closed), #1503 Gboard spacebar cursor swipe (closed), #1471 Swift keyboard adds spaces (closed).
  <https://github.com/codemirror/dev/issues?q=is%3Aissue+label%3Amobile+OR+android+OR+ios>
* iOS: [#1538](https://github.com/codemirror/dev/issues/1538) — since `view` 6.35.1 the native selection handles disappeared on iOS, because CM sets `caret-color: transparent` (it draws its own cursor);
  fixed by drawing handles in the selection layer in 2026-03 (an option can disable them). My pinned `view` 6.44.3 is newer than that fix; not seen on a device. Also #1682 (Shift+Enter loses its modifier, closed Mar 2026),
  #1677 (pinch zoom cursor jump), #1639 (tap on line padding jumps), #1601 (twitchy scrolling with line wrapping on iOS; closed).
* **Shadow DOM on Safari** (this matters because the CSP result depends on it): [#414](https://github.com/codemirror/dev/issues/414) "Safari's selection is broken in shadow roots" (2021) — Safari
  `getSelection()` does not see into shadow roots, CM uses a `beforeinput` workaround; marijnh in 2021: "Safari still doesn't implement any reasonable way to get the selection inside a shadow root ... I'm not sure how we can work around it", later partly fixed;
  as late as 2023 "Safari 16.4.1 still has the bug". [Forum thread, Feb 2026](https://discuss.codemirror.net/t/unable-to-select-all-copy-with-safari-shadowdom-rendering/9675): Select All + Copy in a shadow root in Safari copied only the rendered part of the document;
  regression in `view` 6.39.11, fixed in 6.39.14 (mine is 6.44.3). So it is a supported but fragile configuration on Safari.

**Recommendation.** Keep the plain `<textarea>` as the default under `pointer: coarse` (what the prototype does), and offer the editor through the "Editor" checkbox with the choice remembered. A phone user with a
hardware keyboard or a tablet can turn it on; nobody is pushed into the least tested path. On a desktop Safari (fine pointer) the editor is on by default and mounts in a shadow root: that is the
untested combination, so see the risks and the fallback (light DOM + nonce: an estimated 20 lines in `guard.rs` and the layout; the bundle already supports it, the spike's `?light` and `data-nonce` hooks select it).

## F. Alternatives (not built; estimates)

* **A hand-written highlighted overlay on the textarea** (transparent textarea over a `<pre>` that shows tokens, same font metrics, scroll sync) plus a hand-written vim layer. Highlighting needs a tokenizer per language: either
  ports of the grammars (the 16 languages are the 295 KB of the bundle) or a Rust tokenizer on the server called per keystroke (a dependency such as `syntect` or `tree-sitter-highlight`, a round trip per change).
  Pitfalls: wrapping and tab widths must match in two layers, the overlay desyncs on mobile (momentum scroll, the keyboard resizing the viewport, IME composition), native selection and caret colours stay (good) but
  find, undo of programmatic edits and markdown list continuation are all hand-written. A vim layer is the large part: motions, operators, text objects, registers, visual modes, dot-repeat, counts, `:` commands,
  search. `@replit/codemirror-vim` is about 95 KB minified for this and still has gaps; a hand-written layer reaches "hjkl, w/b, dd, yy, p, i/a" in days and the long tail takes weeks. What it keeps: the real textarea
  (native IME, selection handles, spell check, autocorrect, accessibility, no Shadow DOM issue, no CSP issue as the overlay is plain DOM with classes), size of a few KB. What it lacks: a real vim, multi-line
  structure awareness (nested code in markdown needs the markdown parse), and maintenance falls on the project. Cost estimate: 1 to 2 weeks for overlay + a small vim subset, open-ended for a good vim.
* **Server-side highlighting only.** Highlight fenced code in the rendered Markdown (the view page and the live preview) with a Rust highlighter; the edit field stays a plain textarea. Zero JavaScript, no CSP
  question, no phone risk, no bundle, no vim and no highlighting while typing. A dependency in the Rust build (`syntect` with `fancy-regex`/`onig`, or `tree-sitter-highlight` plus grammar crates for the same 16 languages; binary growth in the
  low megabytes; not measured here), and `ammonia` needs to allow the `class` or `style` of the spans. It is the cheapest thing that makes the *rendered* note nicer.

**When the working assumption is the wrong choice.**
1. If Safari (macOS/iOS) selection, copy or composition problems in a shadow root show up in the Safari test that this spike could not run **and** the nonce route is rejected (per-response nonce in `guard.rs`)
   — then the fallback is server-side highlighting plus the plain textarea (no editor at all), or the overlay approach.
2. If 330 KB gzip (971 KB raw without compression) per refresh of the bundle is unacceptable for the intended hosts and precompressed serving is not wanted.
3. If the project does not accept a vendored 1 MB generated file and a node toolchain for the refresher.
4. If most editing is on phones: the editor would be off by default and the value is small; the server preview alone is enough.
5. If users rely on native textarea behaviour that a contenteditable replaces (native undo, autocorrect and dictation details, accessibility tooling): the plain textarea is the more predictable tool.

## Recommendation

Go, with the shape the prototype has:

1. Vendor one prebuilt bundle `crates/noted-server/assets/editor.js` (IIFE, 971 KB min, full variant) + `editor-boot.js` glue, loaded only on edit pages, `editor.js` only when the editor is on.
2. Mount in a shadow root so the CSP stays `default-src 'self'`.
3. Editor and vim default on for `pointer: fine`, off for `pointer: coarse`; choices in `localStorage`; the textarea always remains the source of truth for the form.
4. `POST /preview` for the live preview (250 ms debounce, abort), proportional scroll sync; layout side by side from 900 px, two-way switch below.
5. Keep the server's own Preview button as the fallback (it stays in the markup).
6. Add precompressed serving (`.br`) in `assets.rs` or accept 333 KB gzip only behind a compressing proxy.

### Risks

| Risk | Level | Note |
|---|---|---|
| Safari + shadow root (selection, copy, composition) | **medium, unchecked** | history in #414; fixed by view ≥ 6.39.14 per the forum. Test on Safari macOS and iOS before shipping; fallback is light DOM + nonce (works in Chrome, tested) |
| Android keyboards and iOS selection handles | medium | the phone default is the plain textarea, which removes most of the exposure |
| Bundle size (971 KB raw, no compression today) | medium | precompress (276 KB brotli); not blocking for a self-hosted single user app |
| Supply chain and licence upkeep | low | exact pins, `npm ci --ignore-scripts`, lockfile hash pinned by a test, MIT notices generated |
| CodeMirror upstream moves (GitHub repo archived 2026-04-15) | low | the bundle is vendored; a refresh is a deliberate act |
| Stored CRLF bodies become LF on first body edit | existing behaviour | not new; mention in docs |
| Vim fidelity (`@replit/codemirror-vim` is not Vim) | low | optional, off on phones; `:w`, `:wq`, `:q`, `:q!` are glue code of this spike |

### How to vendor it

* **Source and refresh script:** `tools/web-editor/` (move of `spikes/web-editor/`: `package.json`, `package-lock.json`, `build.mjs`, `src/`, `notices.mjs`, `refresh.sh`, `.gitignore` for `node_modules/` and `dist/`). Only whoever refreshes needs node/npm; `cargo build` never runs it.
* **Output files:** `crates/noted-server/assets/editor.js` (committed), `THIRD_PARTY_NOTICES` at the repository root (committed, generated), `tools/web-editor/bundle.sha256` (committed, generated).
* **Do not commit** `node_modules/` or `dist/` (they are ignored on this branch).
* **What a test should pin** (a `noted-server` test, no network, no node): (1) `sha256(assets/editor.js)` equals the line in `bundle.sha256`; (2) `sha256(package-lock.json)`, `build.mjs` and `src/*.js` equal the lines in the same file —
  so editing the sources or the lockfile without rebuilding fails; (3) `package.json` has exact versions (no `^` or `~`); (4) `THIRD_PARTY_NOTICES` mentions every package name in the lockfile that is in the bundle (the list in the metafile);
  (5) the asset is registered in `assets.rs` and `ASSETS.len()` matches; (6) the page CSP header stays `default-src 'self'` (the existing header test).
  A CI job (not `cargo test`) may run `refresh.sh` and `git diff --exit-code`.
* **Compiled in:** `include_bytes!("../assets/editor.js")` as the prototype does; one binary.
* **Rules for the glue:** keep `editor-boot.js` free of inline script; no inline `style=` in the HTML the server renders; `.editor-*` CSS in `item.css`, tokens (`--tok-*`) next to the colour tokens in `base.css` in the real change.
* **What to rework for a real merge:** remove `NOTED_SPIKE_CSP`, `NOTED_SPIKE_NONCE`, `?light`; move tests from the harness into `crates/noted-server/tests/` for what needs no browser (`POST /preview`: csrf, 403, sanitisation, NUL, size limit) and keep
  a browser script for the rest (editor mount, CSP, keys, fidelity); document the `:q`/`:w` behaviour; add a size test on the bundle (fail above, say, 1.1 MB).

## What could not be checked

* Real iOS Safari, real Android Chrome/Firefox, desktop Safari (Safari.app is installed on the machine; Safari automation was not enabled and I did not change system settings). Firefox was checked on desktop only, by a smoke test.
* Screen readers and the accessibility of the editor (CodeMirror documents its accessibility limits; the textarea stays reachable only through the toggle).
* Files over 124 KB, very long lines, and the performance of CodeMirror on a 1 MB body (the server limit is `MAX_DOC_BYTES`).
* Gzip and brotli were measured with local tools; no server in this repository serves them, so the transfer sizes over the wire were not measured.
* The notice text was generated and the licences read (`LICENSE` files in `node_modules`); no legal review.
* `cargo fmt`, `clippy` and the full workspace test run were not done for the prototype (only `cargo test -p noted-server`).
* The `:q` dirty check and the `:q!` link are spike glue and were checked in Chrome only.
