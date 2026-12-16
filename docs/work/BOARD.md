# noted — work board

The work items are the work packages of [`../PLAN.md`](../PLAN.md). This board records who gets
each one, in which order, and where it stands. Only the orchestrator edits this file.

## Models

| Tier | Model and effort | Used for |
|---|---|---|
| **H+** | `sllm/codex/gpt-6.2-astra#xhigh` | The three WPs where a subtle mistake loses data: store (WP-12), merge (WP-40), sync engine (WP-42) |
| **H** | `sllm/codex/gpt-6.2-astra#high` | Other tier-H WPs: skeleton, item format, TUI and server architecture, archiver, end-to-end tests |
| **M** | `sllm/codex/gpt-6.2-astra#medium` | Tier-M WPs: views, pages, ops, commands, styles |
| **L** | `sllm/codex/gpt-6.2-sol#medium` | Tier-L WPs: small parsers, plumbing, documentation |
| **R** | `sllm/codex/gpt-6.2-sol#high` | Reviews (WP-60) and the second look at H+ WPs: a different model from the one that wrote the code |

**From M9 on** (the owner asked on 2026-12-16 for models of both vendors): the tiers keep their
meaning, and each WP names its model. The author and the reviewer of a WP are never of the same
vendor.

| Tier | OpenAI | Anthropic | Leaning |
|---|---|---|---|
| **H+** | `sllm/codex/gpt-6.2-astra#xhigh` | `sllm/claude/claude-opus-5-5#xhigh` | formats, merge and sync: OpenAI writes, Anthropic reviews; the design: Anthropic writes, OpenAI reviews |
| **H** | `sllm/codex/gpt-6.2-astra#high` | `sllm/claude/claude-opus-5-5#high` | architecture of a front end, the editors |
| **M** | `sllm/codex/gpt-6.2-astra#medium` | `sllm/claude/claude-sonnet-5-5#high` | pages and views: the look to Anthropic, ops and commands to OpenAI |
| **L** | `sllm/codex/gpt-6.2-sol#medium` | `sllm/claude/claude-haiku-5-5#high` | documentation, fixtures |
| **R** | `sllm/codex/gpt-6.2-sol#high` | `sllm/claude/claude-opus-5-5#medium` | the other vendor than the author |

Escalation: a WP that comes back PARTIAL or BLOCKED for a reason other than a missing
dependency or a contract question is sent again one tier higher, with the first report attached.
A WP is never sent to a lower tier than listed.

## Procedure

For each WP whose dependencies are merged:

1. **Prepare.** `git worktree add -b wp/NN .worktrees/wp-NN main` (`.worktrees/` is ignored).
2. **Dispatch** a `general` sub-agent with the model of the WP's tier and the prompt below.
3. **Check** when it reports: read the report; in the worktree run the three gates of
   `AGENTS.md` again; look at `git diff --stat main...wp/NN` for files outside "Owns"; read the
   diff of anything that touches formats, the store, merge, sync or auth. For H+ WPs, dispatch a
   tier-R reviewer on the branch before merging.
4. **Merge** with `git merge --no-ff wp/NN` into `main`, run the gates on `main`, update this
   board, remove the worktree (the branch stays).
5. **Send back** instead of merging when a gate fails or an "Accept" item is not shown: same
   session, with the exact failure.

At most four WPs run at once (each worktree has its own `target/`). Nothing is pushed.

For the minimum-version build on this Mac, set `tc=$(rustup run 1.88.0 rustc --print sysroot)`
and run `PATH="$tc/bin:$PATH" RUSTC="$tc/bin/rustc" "$tc/bin/cargo" build --workspace --locked`.
Check the `rustc` version recorded in the target directory's `.rustc_info.json`. Selecting
Cargo with `rustup run` alone used the newer Homebrew compiler in earlier local gate runs.

### Dispatch prompt

```
You are implementing work package WP-NN (<title>) of the `noted` project.

Worktree directory: <absolute path>      (work only here)
Branch: wp/NN                            (already checked out there; commit only on it)
Tier: <H+|H|M|L>

Read first, in the worktree: AGENTS.md; docs/DESIGN.md §2, §3 and <sections>; the WP-NN entry
in docs/PLAN.md. Then follow AGENTS.md exactly.

Already merged and usable: <WPs>. Still stubs (`todo!()`), not yours to fill: <modules>.
<notes specific to this WP, if any>

Finish when every "Accept" item of WP-NN holds and the three gates pass, commit, and end with
the report in the form AGENTS.md gives.
```

## Waves

Each wave starts when the WPs it needs are merged. WPs on one line run in parallel.

| Wave | WPs | Needs |
|---|---|---|
| 0 | WP-00 | |
| 1 | WP-10 | WP-00 |
| 2 | WP-11, WP-14, WP-15 | WP-10 |
| 3 | WP-12, WP-40 | WP-11 (WP-40 also WP-15) |
| 4 | WP-13, WP-51 | WP-12 |
| 5 | WP-16, WP-31 | WP-13 (WP-16 also WP-14, WP-15) |
| 6 | WP-17, WP-20, WP-30 | WP-16 |
| 7 | WP-21, WP-22, WP-23, WP-24 | WP-20 |
| 8 | WP-32, WP-33, WP-34, WP-35 | WP-30 (WP-32 also WP-31) |
| 9 | WP-41, WP-50 | WP-30 |
| 10 | WP-42 | WP-40, WP-41 |
| 11 | WP-43, WP-44, WP-45 | WP-42 |
| 12 | WP-46, WP-52 | WP-43; WP-50, WP-51, WP-23, WP-32 |
| 13 | WP-60 (four reviews), WP-62, WP-63 | wave 12 |
| 14 | WP-61 | WP-60 |
| 15 | WP-80, WP-85, WP-91 | WP-61 |
| 16 | WP-81, WP-82, WP-83; WP-86, WP-87 | WP-80; WP-85 |
| 17 | WP-84 | WP-81, WP-82, WP-83 |
| 18 | WP-88 | WP-84, WP-86, WP-87 |
| 19 | WP-89a | WP-88 |
| 20 | WP-89b, WP-89c | WP-89a |
| 21 | WP-89d, closure check of WP-89 | WP-89b, WP-89c |
| 22 | WP-89e | closure check |

Waves 7, 8 and 9 overlap in time; the limit of four running WPs decides the order. The optional
WPs (WP-70 … WP-73, WP-90, WP-92) are not scheduled. Waves 15 to 19 are M8, the front-end rework the
owner asked for after wave 14; WP-74 became WP-85 and WP-86. In wave 16 the limit of four puts
WP-83 behind the first of the others to finish.

Notes for M8 dispatch prompts:

* Every prompt quotes the three M8 rules of `PLAN.md` §4 and names `docs/review/ui-rework.md`
  with the finding ids the WP closes.
* The Ticket Tracker is the model for the look but is a private repository: a prompt describes
  what to take from it (§10.3 has the tokens and the components) and gives no path to it.
* A WP that reports DONE without having named its screenshots or snapshots is sent back.

## Status

All 34 scheduled work packages are merged locally. Of the 33 findings from the final review,
31 are closed. The [WP-61 report](WP-61.md) records the fixes and the two deferrals: the
one-second index build on macOS/APFS (CONF-7) and hosted CI and tagged release evidence (CONF-8).

Merge `4ac0b1f` passed 527 tests each on macOS and arm64 Linux, with three opt-ins skipped per
platform. The Chromium dashboard test passed separately. Format, locked Clippy, rustdoc with
warnings denied and pinned Rust 1.88 builds for macOS and Linux/musl passed. The README source
install also succeeded with the lockfile and no network. The four local packages and `SHA256SUMS` are in
`target/release-verification/4ac0b1fc5d96/`. No tag or release was published.

M8 (WP-80 … WP-89) started on 2026-12-15: the owner reviewed the v1 front ends and asked for a
rework. Findings: [`../review/ui-rework.md`](../review/ui-rework.md).

M9 (v1.2) started on 2026-12-16 with a request of the owner in seven points: (1) syntax
highlighting in both editors and a live Markdown preview, on by default; (2) a vim mode in both
editors, switchable in the browser; (3) stages editable in the TUI, workflows included; (4) a
wider sidebar and a GitHub/GitLab-like activity feed on the dashboard; (5) a board with drag and
drop whose columns are label filters, independent of the stages, with stages as a section
below the description under a clickable stage graph, and roomier, richer linked resources;
(6) a richer TUI with distinct panels and a live-searched command section; (7) workflows as a
full DAG (stage dependencies). Two spikes run first (`spike/m9-tui`: `syntect` + `two-face`
and the TUI editor, `gpt-6.2-astra#high`; `spike/m9-web`: CodeMirror 6 with vim under the CSP,
`claude-sonnet-5-5#high`); their reports go to `docs/work/spikes/`. Then the design package
(D27 and later, the changed sections, the M9 entries of `PLAN.md`), its review, and the waves.

M8 was finished on 2026-12-16 with the merge of WP-89e (`8816edc`): the second review
[`../review/ui-2.md`](../review/ui-2.md) and its closure check are in the repository; local
`main` is ahead of `origin/main` (`37caa4e`) and is not pushed, so hosted CI has not yet run on
WP-91 or on M8 (CONF-8).

The owner pushed `main` at `37caa4e` on 2026-12-15, so hosted CI has now run once (part of
CONF-8): "fmt, clippy, doc", "test (macos-latest)" and "build with Rust 1.88" passed;
"test (ubuntu-latest)" failed in one test, `clone_edit_sync_then_inspect_restore_and_drop`,
with "another server owns this store's web sessions" on a restart inside the test. WP-91 fixes
it. Local `main` is ahead of `origin/main` again; nothing was pushed by the orchestrator.

States: `todo`, `running`, `review`, `sent back`, `merged`, `blocked`.

| WP | Title | Tier | Sections to read | State | Notes |
|---|---|---|---|---|---|
| WP-00 | Workspace skeleton and contract freeze | H | all | merged | `c598910`. One run was cut off by a connection timeout and resumed. Gates re-run by the orchestrator: ok (13 tests). |
| WP-10 | Ids, position keys, hashes, paths | M | §4.1, §5.1 | merged | `74995a4`; long-key follow-up `e56666f`. `PosKey::between` preserves the `a` + `U` fallback for impossible gaps and handles long keys iteratively. On `main`: 234 tests passed (one opt-in benchmark), fmt, Clippy, docs and the locked Rust 1.88 macOS build passed. |
| WP-11 | Item format | H | §4.2, §4.3, §5.2 | merged | `ce7f8aa`. All 22 readable fixture items are byte-stable. Gates passed (80 tests on `wp/11`, 156 on `main`); locked Rust 1.88 macOS build passed. `parse` preserves stored state and body bytes; operations normalize before writing. |
| WP-12 | Store | H+ | §4.1, §4.6, §5.3 | merged | `1ec5472`; checked batches `7accf2e`; same-size external-edit detection `9383863`; grouped durable imports `680ea1e` (Sol approved `eceeaa8`). Imports still hash live bytes. Subscribers see only durable journal lines, including after a torn write or a retryable sync failure. Fmt, Clippy, docs, pinned Rust 1.88 build and 344 tests passed on `main` (344 also on arm64 Linux; two ignored on each). |
| WP-13 | Index | M | §5.4, §4.2, §4.3 | merged | `8719dc0`. Fixtures verify tree shape, damaged items, rollups, todo views, links and search. The unchanged full 10k benchmark at `7ce9cbb` passed on native Linux/ext4 (six builds, 130.5–139.2 ms); this Mac/APFS missed the target. Integrated: fmt, Clippy, docs, Rust 1.88 macOS build, 228 tests passed and one opt-in benchmark. |
| WP-14 | Workflows and configuration | L | §4.4, §4.5 | merged | `d5aa3fd`; discovery fix `161df8a`. Both §4.5 examples parse. Discovery requires an exactly spelled regular `noted.toml`; a two-store probe with WP-12 confirmed discovery and open agree on a case-insensitive filesystem. On `main`: fmt, Clippy, docs, 192 tests and the locked Rust 1.88 macOS build passed. |
| WP-15 | Event log | L | §4.6 | merged | Gates re-run by the orchestrator: ok (66 tests). `to_line` writes `at` in whole seconds; a `moved` line without a `parent` key is skipped; extra keys of a known type are ignored. |
| WP-16 | Operations | M | §5.4, §4.2–§4.4, §4.6 | merged | `7ed6e01`, Sol approved `44380e9`. Version-checked item and history updates, full-file editor saves, stale sibling anchors, silent archive retries, and ordered reparenting of size-limited children. On integrated `main`: 301 distinct tests passed, two opt-ins ignored, fmt, Clippy, docs and a locked macOS build with confirmed rustc 1.88.0. |
| WP-17 | Local commands | M | §6, §9 (glyphs) | merged | `c6fc6bd`. The offline CLI milestone works through the real binary: init, custom workflows, nested notes/todos, stage edits, tree progress, resources, editor saves and doctor. Closing an unchanged workflow preserves hand-written TOML and the journal. On `main`: fmt, Clippy, docs and confirmed Rust 1.88 build passed; 311 distinct tests passed on each of macOS and arm64 Linux, two opt-ins ignored. |
| WP-20 | TUI architecture | H | §5.6, §9 | merged | `9f65073`, Sol approved `8e659a6`; editor follow-up `1d034a5`. A blocked or failed refresh leaves the UI responsive. Quit, Ctrl-C and SIGINT restore the terminal. An invalid editor draft can be reopened on request with the same file and original hash; a stale retry preserves the outside edit. Fmt, Clippy, docs, pinned Rust 1.88 build and 380 tests passed on `main` (380 also on arm64 Linux; two ignored on each). |
| WP-21 | Tree view | M | §9 | merged | `7256e89`. The integrated default TUI rejected a stale rename after another process ticked a stage, then saved a fresh rename with both stage IDs intact, progress 1/2 and one stage event. Fmt, Clippy, docs, pinned Rust 1.88 build and 353 tests passed on `main` (353 also on arm64 Linux; two ignored on each). |
| WP-22 | Todos view | M | §9 | merged | `c56a180`. In a real terminal a renamed todo moved from Open to Done on one Space press and opened at 1/1 with exactly one stage event. A separate delayed-reply check kept an open rename intact and applied both ticks on different rows. Fmt, Clippy, docs, pinned Rust 1.88 build and 391 tests passed on `main` (391 also on arm64 Linux; two ignored on each). |
| WP-23 | Item view | M | §9 | merged | `d109787`. In a real terminal the tree opened its selected todo, a stage rename rejected a concurrent tick, `a` added a stage and the external editor saved Markdown with the terminal restored. Fmt, Clippy, docs, pinned Rust 1.88 build and 366 tests passed on `main` (366 also on arm64 Linux, two ignored on each). |
| WP-24 | Search and help | L | §9 | merged | `55e516e`. In a real terminal, `q12/jk` entered the search field, Enter opened the matching todo, Help showed the Item bindings and Esc returned to the same query. Tree, Item, Todos, Search and Help passed together; 401 tests passed on both macOS and arm64 Linux (two ignored each), along with fmt, Clippy, docs and the pinned Rust 1.88 build. |
| WP-30 | Server skeleton and security | H | §5.6, §10 | merged | `05ec9ca`, Sol approved `ed40982`. A store request blocked through shutdown now allows immediate restart; session writes retain exclusive ownership until they finish. On integrated `main`, 390 px Chrome signed in and out through HTTPS with JavaScript disabled, and an EventSource probe received the item and history paths from a CLI stage tick. Fmt, Clippy, docs, pinned Rust 1.88 build and 342 distinct tests passed (342 also on arm64 Linux; two opt-ins ignored on each). Dashboard pages and automatic refresh are separate WPs. |
| WP-31 | Markdown rendering | M | §10.2 | merged | `26a91c9`. DOM tests verify item and archived-copy links, footnotes, tables, checklists, and stripping unsafe markup. On `main`: fmt, Clippy, docs, 232 tests passed (one opt-in benchmark) and the locked Rust 1.88 macOS build passed. |
| WP-32 | Tree and item pages | M | §10.2, §10.3 | merged | `b28713f`. In 390 px Chrome over HTTPS with JavaScript off, a child appeared in its subtree and breadcrumb; ordinary forms retained a 201-character invalid title and a stale body. When the item was deleted while editing, its draft remained available at 409 without recreating the item. Fmt, Clippy, docs, pinned Rust 1.88 build and 396 tests passed on `main` (396 also on arm64 Linux; two ignored on each). |
| WP-33 | Todos and workflows pages | M | §10.2, §10.3, §4.4 | merged | `0f35583`. At 390 px with JavaScript disabled, Chrome posted Done over HTTPS; a fresh filtered page showed 1/1 and the server recorded one stage event for the signed-in user. The browser also defined a two-stage workflow, saved unchanged hand-written TOML byte for byte, and edited the template without changing an existing todo. Fmt, Clippy, docs, pinned Rust 1.88 build and 370 tests passed on `main` (370 also on arm64 Linux, two ignored on each). |
| WP-34 | Styles and client script | M | §10.3 | merged | `8ec2636`. At 320–1280 px in light and dark, long links fit and controls measured at least 44×44 px. Done showed 1/1 without replacing an unsaved stage-name draft or its observed hash. Two tabs refreshed; a third kept its draft on 409. While a stage POST was delayed, the next button visibly disabled and worked again after the reply. Integrated: fmt, Clippy, docs, Rust 1.88 build, 408 tests passed on macOS and arm64 Linux (three ignored each); the opt-in Chrome test passed separately. |
| WP-35 | Search page, manifest, icon | L | §10.2, §10.3 | merged | `f3f791b`. In Chrome with scripts disabled, a query containing `+` and `Δ` showed the title hit before the body hit, opened the right note and handled a miss. The manifest's start URL and icon loaded on the same origin. Integrated: fmt, Clippy, docs, pinned Rust 1.88 build, 408 tests passed on macOS and arm64 Linux (two ignored each). |
| WP-40 | Three-way merge | H+ | §7.3, §4.2–§4.6, §11 | merged | `e3fc4c3`. Independent Sol re-review approved `8750098` after fixes to typed validation and event union. On `main`: fmt, Clippy, docs, 188 workspace tests and the locked Rust 1.88 macOS build passed. |
| WP-41 | Sync API | M | §7.1, §5.3 | merged | `f80f6b8`. An outside stage tick invalidated an HTTP edit; a fresh conditional rename kept progress 1/1 and opaque history bytes round-tripped. Two simultaneous uploads of a new blob returned exactly one 201 and one 200; the full file and range bytes matched. Sol approved atomic publication at `d3c8b31`. Fmt, Clippy, docs, pinned Rust 1.88 build and 379 tests passed on `main` (379 also on arm64 Linux; two ignored on each). |
| WP-42 | Sync engine | H+ | §5.5, §7 | merged | `703b6d0`; Sol approved `7078732` after 17 independent probes. Real processes recovered after lost replies, delayed PUT/DELETE, an interrupted merge and a rebuilt journal (34 → 8). When a second clone independently saved or deleted the same bytes as an unanswered write, both versions remained recoverable after the next push. A 401 followed by a local revert left no false pending entry. Integrated: 449 tests passed on macOS and arm64 Linux (three ignored each); fmt, Clippy, docs, pinned Rust 1.88 and the opt-in Chrome test passed. |
| WP-43 | Sync commands | M | §6, §7 | merged | `74b09c9`; actual CLI clone/sync passed TLS 1.3, interrupted writes and a 34 → 8 journal rebuild. No-echo login restored terminal settings and saved credentials as 0600. Follow-up `991040d` makes previews read-only on both stores and checks displayed endpoints for literal and percent-encoded credentials. Sol approved `3e4bb4f` after 64 targeted tests and independent process checks. The live TUI, served-clone dashboard and offline CLI retained legitimate escaped URLs and made no status request to the upstream. |
| WP-44 | Sync in the TUI | M | §9, §5.5 | merged | `c96a7f5` includes WP-43/45/52 and fixes the test worker's exhaustive match on the new archive-open job. With scheduling off, one `u` synced both devices. `S` showed both conflicting titles, `R` recovered the exact file, and another `u` published it. Cancelling a drop preserved the conflict; confirming it touched neither journal. With scheduling on, startup pulled changes, the first push came 10.13 s after the last of two renames, and the interval recovered an offline edit. Integrated: 469 tests passed on macOS and arm64 Linux (three ignored each), fmt, Clippy, docs, Rust 1.88 and the opt-in Chrome test passed. |
| WP-45 | Sync page | L | §10.2, §5.5 | merged | `bde77c3`; `a864b00` passed 451 tests on both platforms (three ignored each), fmt, locked Clippy, docs and Rust 1.88. In no-JS Chrome the served clone's native Sync form merged a local rename and an upstream stage tick. Restore recovered the exact draft locally; the next explicit form submission published it. Drop removed a second parked copy without changing docs or the upstream journal. The authoritative dashboard had no Sync tab and returned 404 for `/sync`. |
| WP-46 | End-to-end scenarios | H | §6, §7, §11 | merged | `cb7b592`. Six real-process scenarios in `c138b64` compare every public path and byte and check a no-op repeat. Independent branch gates: 466 distinct tests on macOS and arm64 Linux, three ignored each, six scenarios green ten times on each OS, fmt, Clippy, docs and Rust 1.88. Signed-in 390 px no-JS Chrome showed the offline rename at 1/3 after one `u`; macOS WebKit passed at 1/1. The same `u` pulled a changed workflow template: only new todos used the new stage names. Conflicts preserved the independent body edit and the exact local file. A separate clone with 1,006 docs and a sync spanning 1,004 server changes converged across two feed pages. |
| WP-50 | Blob serving | L | §8 | merged | `2eff9e0`. Signed-in Chrome followed the archived-copy link from a note with JavaScript off. HTTPS full and partial HTML responses matched the stored bytes, with sandbox and nosniff headers. Integrated: 405 tests passed on both macOS and arm64 Linux (two ignored each), plus fmt, Clippy, docs and the pinned Rust 1.88 build. |
| WP-51 | Archiver | H | §8, §5.6 | merged | `95391f3`; helper-exit follow-up `c9a841c` (Sol approved `dcf8311`). The formerly intermittent oversize error passed 300 owner and 150 independent macOS runs, and ordinary wrapper workers were cleaned up on success and failure. At the follow-up merge, 303 workspace tests passed on each of macOS and arm64 Linux (two opt-ins ignored). |
| WP-52 | Archive in the front ends | M | §8, §6, §9, §10.2 | merged | `3beb4a0`. Real `noted clone` and `noted sync` carried an archive from laptop A to laptop B; both laptops and the server retained the same public files and exactly one archive event. No-JS Chrome fetched a lazy page and its image on first tap and reopened them offline. The Linux TUI repaired damaged bytes on `o`; the dashboard repaired them on a range request. Cancelling a download allowed immediate server restart. Integrated: 463 tests passed on macOS and arm64 Linux (three ignored each), plus fmt, Clippy, docs and Rust 1.88. |
| WP-60 | Review | R | all | merged | `3f50532` merges the four [independent reports](../review/): 11 UI, 8 security, 5 data safety and 9 conformance findings. The orchestrator reproduced the lost handwritten reversion after a failed pull, lost history in both directions of edit-vs-delete, and lost checklist order on an unrelated title edit. Both `5b12586` and the merge passed 480 tests on macOS and arm64 Linux (three ignored on each); fmt, locked Clippy and rustdoc passed, as did the merged Rust 1.88 build on macOS. |
| WP-61 | Fix wave | M or H | per finding | merged | `4ac0b1f` merges `fdfe648`. All four packages built from the merge passed checksums, architecture and linkage checks. On clean UBI 9.9 the packaged README walkthrough combined the offline rename and the phone’s Done at 1/1 after one laptop `u`. Caddy and nginx each passed HTTPS sign-in, edits, sync, events and a range read. The three-stage trial kept existing stage IDs at 1/3 and used the edited template for a new todo at 0/3. |
| WP-62 | User documentation | L | §6, §10.1 | merged | `1c0c191`. The unmodified guide ran as a nonroot administrator on clean UBI 9.9: the authenticated phone's ordinary **Done** and the offline TUI rename **Book train → Book night train** converged at **1/1** with one laptop `u`. All public bytes matched, the note survived restart, and token revocation and replacement worked. Source install and both macOS release selections passed. Integrated: 480 tests passed on macOS and arm64 Linux (three ignored each), fmt, locked Clippy, rustdoc and pinned Rust 1.88 builds for macOS and Linux/musl. |
| WP-63 | Deployment and releases | M | §10.1 | merged | `89d2645`. All four archives passed checksum and single-executable validation, including a fresh build from the merge. Both macOS packages ran and linked only Apple OS libraries; both Linux builds were static. The x86_64 Linux binary synced under QEMU. On UBI 9.9 the unit started, restarted and stopped. Each proxy passed HTTPS sign-in, a native stage POST, one sync, live events, blob transfer and a range read. The owner's 64 MiB upload passed on both. Integrated: 479 tests passed on macOS and arm64 Linux; fmt, Clippy, docs and Rust 1.88 passed. No tag or hosted workflow has run. |
| WP-80 | Dashboard frame, design system and index | H | §10, §5.6, D23, D26 | merged | `8738028`. Header navigation from 900 px, tab bar and "More" below; five stylesheets served as one; the shared helpers of `pages/layout.rs`; `/` opens `/board` (a stub until WP-81). `AppState::index()` is now async and catches up with the journal before a page is served; unchanged requests share one `Arc`. The orchestrator looked at the item, board and tree screenshots at 1280 and 390 px, light and dark. Reported PARTIAL for one point, accepted as it is: one changed item still costs a full `Index::build`, because `Index::apply` in `noted-core` rebuilds (WP-92, optional). Six tests changed for the frame, listed in the report. On `main` with WP-91: fmt, Clippy and 536 tests passed, three opt-ins ignored; the Chromium test passed in the worktree. |
| WP-81 | Board, todo list and stage checklist | M | §10.2, §10.3, §4.3, D24 | merged | `842d200`. `/board` with four columns (stacked `<details>` on a phone), `/todos` as one row per todo, the advance action with its hash, the compact stage checklist on the item page. Sent back once: three exceptions to "Owns" for consequences the plan had not assigned (the `/board` status in `tree_items.rs`, the stage form's page in `noted-sync/tests/sync.rs`, and `Badge::render` in `layout.rs`, which emitted two `class` attributes so that the browser dropped the status colour). Six tests changed, listed in the report. Gates re-run in the worktree: 541 tests. |
| WP-82 | Item page, tree and forms | M | §10.2, §10.3 | merged | `d100201`. Item page in two columns from 900 px with child items, linked items, resources, activity and an attribute sidebar; tree rows with state, progress, due date and tags; "Preview" on the forms. Two tests changed, listed in the report. Gates re-run in the worktree: 538 tests. |
| WP-83 | Workflows, search, sync and sign-in pages | L | §10.2, §10.3, §4.4 | merged | `a0bb0be`. Workflow cards with stages and todo counts, name-first creation with a derived slug, search hits as item references, Sync and sign-in as cards. No existing test changed. Gates re-run in the worktree: 539 tests. On `main` with WP-81 and WP-82: fmt, Clippy and 556 tests passed, three opt-ins ignored. The orchestrator looked at the combined board, todo list, item page (1280, 390 and 320 px) and tree; what it saw is in the decision log for WP-88. |
| WP-84 | Dashboard browser test | M | §10.2, §10.3, §11 | merged (the open assertion passes since WP-89b) | `5e3305d`. The opt-in Chromium test rewritten for the new pages, selecting by role, label and `data-` attribute: widths 320 to 1280 px, light and dark, touch on and off, every mutating action once without JavaScript, live card movement in two tabs, drafts and stale posts. Reported PARTIAL and merged as it is: the test fails on one assertion, a defect of the pages and not of the test (kept for WP-89): at 390 px with an add-stage draft open, ticking the only stage of a todo updates the checkbox and both progress displays, but the state badge in the item header still reads "Not started". The orchestrator ran the opt-in test: exactly that one failure, 27 s; the three gates pass (556 tests). No CSS rule was deleted. |
| WP-85 | TUI frame, theme and Markdown | H | §9, §5.6, §11, D23, D25 | merged | `7d3b19c`. Header, hint row from the keymap, message row, spinner, composer prompts, palette on `Ctrl-P`, `widgets::markdown`, the helpers of `theme.rs`, and the editor plumbing (`ViewId::Editor`, `e`/`E`, bracketed paste, draft on interrupt) with `views/editor.rs` as a stub. `Cargo.lock` gained only `ratatui-textarea` 0.9.5; the Rust 1.88 build passed per the report. Sent back once for the test gate (see the decision log). Gates re-run in the worktree (540 tests) and on `main` (546). The orchestrator read the tree, item, todos and palette snapshots. |
| WP-86 | Body editor | H | §9, §5.4 (`update_item`), D25 | merged | `0d9bbf2`. `e` opens a soft-wrapped editor in a composer with selection, undo and redo, multi-line paste and a Markdown preview on `F2`; `Ctrl-S` saves through `ops::update_item` on the worker, `Ctrl-O` writes a draft. Per the report: a 2,000-line body in a real terminal had a median key-to-frame time of 9 ms, and Ctrl-C and SIGINT left the unsaved bytes in a draft. 16 lines of `app.rs` changed and §5.6 gained `Msg::RefreshEditorPreview`. No existing test changed. Gates re-run in the worktree: 566 tests. The orchestrator read the two text snapshots. |
| WP-87 | Views in the new look | M | §9, §11 | merged | `6cd38c2`. The six views drawn with the helpers of `theme.rs`: styled tree rows and a borderless preview, Todos with a tab line and aligned columns, Item with region headings and `Tab`, Search with the matched characters underlined, Help grouped. Stopped twice to ask, three exceptions granted (see the decision log): the nine frame snapshots and three composer snapshots of WP-85, two row literals in `e2e_scenarios.rs`, and `title_match_positions` in `noted-core` (§5.4). Five tests changed for rendered frames, listed in the report. Gates re-run in the worktree (561 tests) and on `main` with WP-84 and WP-86: fmt, Clippy and 571 tests passed, three opt-ins ignored. The orchestrator read the tree, todos and item snapshots; what it saw is in the decision log for WP-88. |
| WP-88 | Front-end review | R | §9, §10, §11, D23–D26 | merged | `5e89662`. Reviewer: `sllm/claude/claude-opus-5-5#high` (the authors were `gpt-6.2-astra` and `gpt-6.2-sol`). [`docs/review/ui-2.md`](../review/ui-2.md): 23 findings, 2 high (UI2-1: a live update on an item page with an open draft leaves the header badge, the activity count and the attributes stale; UI2-20: a multi-line paste into the TUI editor loses its line breaks when the terminal sends CR), 10 medium, 11 low. Of UX-1 … UX-25: 20 closed, 3 partly (UX-6, UX-20, UX-24). Every lead of the orchestrator was confirmed except the `shots.mjs` profile error. Not looked at: WebKit, a terminal's own paste (tmux stood in). The branch held the one file; nothing was left running. |
| WP-89 | Fix wave and documentation | M | per finding | merged (89a–89e) | The split follows the files, as in WP-61. **89a** (M, `gpt-6.2-astra#medium`), first: the rules both front ends must share, in `noted-core`: the board state (UI2-22), the date that decides "overdue" (UI2-26), plain-text search snippets (UI2-12). **89a is merged** (`59ae969`): `noted_core::{BoardState, board_state}` (the server's `layout.rs` re-exports it), `todo::{date_in_zone, local_date}`, and body snippets of `Index::search` as plain text; one expected text in `noted-server/tests/search.rs` and four Search snapshots of the TUI changed with it; gates on `main`: 574 tests. **89c is merged** (`d992a88`, TUI, `gpt-6.2-astra#medium`): UI2-20 … UI2-27 closed; pasted text keeps its lines for CR, CR LF and LF (in tmux a three-line CR paste was saved and compared byte for byte), one glyph per row, `Theme::todo` takes the `BoardState`, the zone is in `State`, tree bars in a column, Item regions in the order of §9. It stopped at UI2-25 and was allowed to change the region-navigation keys of eleven test scripts in `tests/item.rs` (listed in its report; every other key and assertion kept). Deferred: `Ctrl-U` in a line prompt. **89b is merged** (`8cd7a38`, dashboard, `gpt-6.2-astra#high`): UI2-1 … UI2-11, UI2-13, UI2-14, UI2-26 and UI2-30 closed, each with a test; the item page refreshes badge, attributes and activity around kept drafts, a hidden tab closes its event stream; after its report the orchestrator read the screenshots and sent back two layout points (the `/todos` rows as shared grid tracks, the phone breadcrumb's left edge), both done. Gates on `main` with all three: fmt, Clippy, rustdoc and 586 tests pass, three opt-ins ignored; the opt-in browser test passes (25 s). **89d is merged** (`2cf8b14`, README, `gpt-6.2-sol#medium`): the quick start goes through the Board, the guide covers the Board, the Todos views, the palette, the body editor and the Item regions; it rehearsed the quick start on loopback as written (the new title at 1/1 on both sides after one `u`); `readme_commands` passes on `main`. **The closure check is merged** (`96449e7`, `sllm/claude/claude-opus-5-5#medium`, a last section in [`ui-2.md`](../review/ui-2.md)): every finding reproduced in the running program on `8cd7a38`: 25 closed, 4 partly (UI2-7 phone rows, UI2-12 no snippet for a title hit, UI2-27 long address, UI2-27 Sync hints), 1 deferred (`Ctrl-U`), none open; drafts were never overwritten, "Apply" did exactly the submitted action, forged moves were refused; four new findings: UI2-42 (medium, raw hashes on the item and workflow conflict pages, older than WP-89), UI2-40, UI2-41, UI2-43 (low). **89e is merged** (`8816edc`, `gpt-6.2-astra#medium`): no page shows a version hash as text, and the item, move, delete and workflow conflict pages show the current content as labelled values beside the kept draft (UI2-42); the fields of a refused todo action are hidden inputs, and "Apply" on a todo finished elsewhere says `all stages of this todo are already done` with only the way back (UI2-41); a phone tree row is at most two lines, without tags below 768 px, and a row without a second line is centred (UI2-7); the new-item form changes kind at once with JavaScript and keeps the button without it (`data-kind-options`, §10.3); `noted todo ls` and `noted tree` take the glyph from `board_state` (UI2-43); the Sync view's hint row, Help and palette offer "show" and "restore" only for a selected parked conflict (UI2-27). For the last one its ownership was extended to the filter in `keymap.rs`, one line of `widgets/prompt.rs` and the Sync setup of `generated_help_snapshots_cover_every_binding` (a parked conflict so that every binding is still covered; no assertion removed). Gates on `main` at `8816edc`: fmt, Clippy, rustdoc, 589 tests (three opt-ins ignored), the opt-in browser test and `e2e_scenarios` pass. **WP-89 and M8 are done.** Left as they are: `Ctrl-U` in a line prompt, UI2-40, no snippet for a title hit, the long address in the 80×24 preview, the stage name "Done" of the default workflow (see the decision log). |
| WP-91 | A stopped server releases the store's web sessions | M | §10.1, §5.6 | merged | `508f768`. The cause was the one suspected: after `shutdown_background` a task can still hold the `AppState`, and with it the session lock. The server thread now releases the lock before `shutdown` or `wait` reports the end, and a late session write of the stopped server is refused instead of overwriting the next server's file. Per the report, the new restart test failed before the fix and passed 200 restarts on macOS and on two-CPU arm64 Linux (`podman`), and `sync_commands` passed 100 runs on each. The orchestrator read the diff and re-ran the gates on macOS (532 tests in the worktree). Hosted CI has not run on the fix: nothing was pushed. |

## Open risks

| Since | Risk | Closed by |
|---|---|---|
| WP-61 sync | An interrupted pull could lose a later outside edit, and the TUI clipped its recovery paths. A delayed log deletion could erase a surviving note’s history; an unrelated checklist insertion could override a compatible move. | Sol approved `99b5548` as integrated in `81e24ed`: seven interrupted-write cases kept exact versions and a 40×8 terminal showed all four recovery paths after an idle sync. Delayed and cross-page deletes retained exact histories; mixed v1 peers and an upgrade during a failed pull passed. Sol approved `1ef8452` in eight checklist cases, including exact parking for incompatible moves. |
| WP-61 archive | A wrapped footer could hide the end of an archive or its controls altogether, and a late lazy-open result could cover a prompt. | `10fca07`, Sol approved. At 32×7, End reaches the archive’s last row and `m` shows the complete draft recovery path without losing the reading position. Late fetches leave prompts intact. Both OSes passed 509 tests, three ignored each; real terminals repaired and reopened an offline archive, exported exact bytes and refused overwrite. |
| WP-61 access | At `8b4f7aa` a default HTTPS port, uppercase scheme and internationalized hostname regressed. Cancellation could also remove a temporary upload file on the async reactor. | `edf6b55`: six legitimate HTTPS origin/Host spellings passed real sign-in; cancellation and timeout tests verified off-reactor cleanup and permit release. Both OSes passed 490 tests, three ignored each. Caddy and nginx on UBI 9.9 passed sign-in, the stage form, live events, one sync, a 2 MiB blob and a range read; a separate authenticated sync transferred the full 64 MiB intact and wrote nothing on repeat. |
| WP-46 | On merged `cb7b592`, a macOS repetition hit a 20-second clone timeout on run six. Its cause was not established. | All 475 distinct workspace tests and ten consecutive six-scenario runs passed on each platform, with the original assertions and timeouts. In the diagnostic macOS rerun (8.7–49.5 s per suite), a separately sampled slow clone was making ordinary file writes. Fmt, Clippy, docs and Rust 1.88 passed. |
| WP-42/43 | Preview used to record handwritten edits, observe an interrupted batch, or repair a torn server journal. Status could display a credential embedded in an endpoint. | Fixed in `991040d`: 479 distinct tests passed on macOS and arm64 Linux, three ignored each; fmt, locked Clippy, docs and the pinned Rust 1.88 build passed. The reviewer verified read-only refusals on late/interrupted changes, byte-identical server trees on success and wrong-store refusal, durable feed publication, safe offline status and no deadlock on same-store sync. |
| WP-00 | Locked Rust 1.88.0 workspace builds passed on macOS and arm64 Linux. At `c6fc6bd`, both Cargo and rustc were pinned for macOS and an arm64 Linux/musl cross-build; the latter ran the CLI in a Linux guest. At `b28713f`, the stable x86_64/musl release had no dynamic runtime dependencies; it ran `init`, `add`, `todo tick`, `tree`, `doctor` and served the dashboard and sync API under QEMU user-mode on an arm64 Linux guest. An earlier native Debian 12 build covered glibc/ext4. Hosted x86_64 Ubuntu has not run. | the hosted `ubuntu-latest` `msrv` job on the first push |
| WP-00 | The CI workflow was read, never run. | the first push |
| WP-00 | `tui-markdown` is built without its highlighting feature (it needs the C library `onig`), so the TUI preview has no code highlighting. | accepted; revisit with WP-70 |
| WP-13 / CONF-7 | The 10k full index meets the one-second target on Linux/ext4; macOS/APFS remains over budget. At `3f50532` the unmodified release benchmark measured 1.402 s first / 1.474 s repeat, with all 10,000 entries correct. An earlier run took 3.227 s / 1.312 s; reading and hashing without parsing took 1.656 s. Bounded concurrency and an alternate path lookup showed no reliable win. | Open. A combined reconcile and index pass could reduce total startup on existing stores. It would not establish sub-second standalone `Index::build` on APFS. |
| WP-12/13 | On APFS, journaling each imported file separately once took 91.433 s inside `Store::open` for 10k items. | Grouped durability merged in `680ea1e`. Paired release opens of 10k notes: 84.209 → 1.464 s; a separate run measured 1.680 s. A second comparison on 1,500 mixed note/event files measured 16.454 → 0.628 s and matched every journal sequence, path, actor and hash. Timings exclude fixture creation and vary with filesystem caches. Standalone `Index::build` is separate and remains above one second on APFS. |
| WP-12 | Exact external-edit detection scans all doc bytes. On a warm store with 128 × 256 KiB event docs, unchanged `reconcile` went from 4.6–4.8 ms to 22.7–23.0 ms on APFS and from 1.06 to 15.39 ms on arm64 Linux/ext4. With 1,024 × 4 KiB docs, ext4 went from 9.12 to 10.98 ms. APFS measurements used independently compiled release binaries checked against the same-stamp regression. | Larger stores should be profiled if scans affect UI responsiveness; matching stat stamps cannot certify the saved content. |

## Decisions taken while orchestrating

| Date | Decision |
|---|---|
| 2026-12-14 | The owner asked for implementation without answering Q1–Q8 of `DESIGN.md` §12, so the defaults stated there are used. Q1 (stages are checklist steps) is the costly one to change later. |
| 2026-12-14 | Q7: the Ticket Tracker's `AGENTS.md` is in a private repository and was not copied. `AGENTS.md` here was written for this project by the orchestrator, so WP-00 does not own it. |
| 2026-12-15 | At the owner's request, use the OpenAI models above for resumed and future WPs and reviews. WP-00, WP-10 and WP-15 had already merged under the previous assignments. |
| 2026-12-15 | After the local v1 release the owner asked for a rework of both front ends: the dashboard in the look of the Ticket Tracker with GitLab's board and issue pages as the model, and an editor in the TUI. The owner chose a status board first (D24), a text-area dependency for the editor (D25) and the 44 px rule for touch only (D26). `ratatui-textarea 0.9.5` was checked in a scratch crate against `ratatui 0.30` and `crossterm 0.29`: it builds, renders and takes keys, and adds only itself to the lockfile. |
| 2026-12-15 | The owner named the terminal interfaces of Codex, Claude Code and OpenCode as the look and feel for the TUI. The first v1.1 draft of §9 (a tab bar and a bordered panel around every region) was replaced before any WP started: almost no chrome, a dim hint row, prompts and the editor as a rounded composer, a command palette on `Ctrl-P`, a spinner while a sync runs. OpenCode's background fills were not taken, because the TUI uses only the named terminal colours and does not know the terminal's background. |
| 2026-12-15 | The owner allows Claude models for reviews, with a model and thinking level that fit the review. Tier R may therefore be a Claude model; the rule that the reviewer is a different model from the author stays. Implementation stays on the OpenAI models above. |
| 2026-12-15 | The owner reported that hosted CI failed. One Ubuntu test failed on a server restart inside the test (see Status). It is fixed as its own small package, WP-91, beside wave 15, and not inside WP-80, which owns the rest of `noted-server/src/lib.rs`: the fix is about behaviour and M8 is about looks. |
| 2026-12-15 | With the owner's permission the build caches (`target/`) of the eleven finished v1 worktrees were deleted, 33 GB; the worktrees, branches and the verified packages under the main `target/` were kept. |
| 2026-12-15 | WP-85 owned the TUI snapshots but not the test sources that assert the frame, so its test gate could not pass. It was given `noted-tui/tests/{item,search_help,sync,todos,tree}.rs` and the PTY decoder of `noted/tests/e2e_scenarios.rs` for frame assertions and the `e` to `E` key only; behavioural assertions stay. |
| 2026-12-15 | WP-87 stopped before writing anything: `architecture.rs::frame_sizes_and_styles` (WP-85) snapshots a whole Tree view, so the Tree redesign of §9 cannot pass it. WP-87 may regenerate the nine `architecture__frame_*.snap` files; the test source stays, and only the view body may differ in them, not the header, message or hint row. |
| 2026-12-15 | WP-87 asked twice more and was given: the two Tree-row literals that `e2e_scenarios.rs` waits for, and one pure function in `noted-core`, `title_match_positions`, because `SearchHit` does not say which characters the fuzzy matcher chose and `nucleo-matcher` is a dependency of the core only. `search`, `SearchHit` and the ranking are unchanged; the atom is built by one function for both. |
| 2026-12-16 | M9, answered by the owner before the design: **labels replace tags** (one concept; the existing tags become labels, each with an optional colour and description in `noted.toml`); **board columns are label filters**, a store starts with Todo, Doing, Blocked and Done, todos without a column label sit in a leading \"Unsorted\" column, and existing todos are placed by an explicit command, never by themselves; **a stage with unfinished prerequisites is locked** (shown as waiting; it cannot be started or ticked until they are done or skipped); **CodeMirror 6 is vendored** as a prebuilt, committed bundle (npm only to refresh it; the textarea stays without JavaScript). This replaces D24 and answers Q1 anew; D14's \"no build step\" becomes \"no build step in `cargo build`\". |
| 2026-12-16 | After the closure check, decided not to change: UI2-40 (seven visible windows of one browser on one server: the limit of six connections holds for plain HTTP/1.1 only, and behind the TLS proxy of the README HTTP/2 multiplexes the streams; sharing one stream between windows is not worth its risk for drafts and frozen tabs); a snippet for a title hit (the title with its marked characters is the reason for the hit); the long address in the 80×24 preview (it fills the line before it is cut, as chosen); the stage name "Done" of the default workflow, which reads like a state beside `0/1` (D6; a question for the owner). |
| 2026-12-15 | Choices of the orchestrator for the fix wave where `ui-2.md` left one: a TUI row has one glyph (a todo shows its state glyph and no kind glyph; §9 "Rows" changes); the Item regions follow the order of §9, so `Tab` scripts in tests change their count; "today" is the civil date of the rendering machine (the server for the dashboard, the laptop for the TUI), and the TUI keeps the zone in `State` so that `update` stays pure and snapshots use UTC; timestamps on pages are in the server's zone inside `<time>`; a tree row of the dashboard has no "Add child" button (the item page has it); `Ctrl-U` in a line prompt stays as it is, because it is undo in the editor. Noted on 89a: a literal `<em>` in a body line is dropped from the snippet and leaves two spaces. |
| 2026-12-15 | Seen by the orchestrator in the merged TUI snapshots (wave 16), for WP-88 to confirm or dismiss: in the Tree a todo's kind glyph `○` is the glyph of "not started", so a row reads `○ ○ title`; the Tree's progress bars follow the titles and do not form a column; the Item header shows a raw RFC 3339 timestamp; the Todos header labels its columns "Bar" and "Done"; "overdue" is decided by the UTC date of the tick, which may differ from what the dashboard and the CLI use. |
| 2026-12-15 | Seen by the orchestrator on the merged dashboard (wave 16), for WP-88 to confirm or dismiss and WP-89 to fix: a board card and a todo row show the todo's progress twice (after the title and again as "This todo"); a card repeats the state badge of its column; "Cancel todo" is a filled primary button beside "Add stage"; created and last change are raw RFC 3339 timestamps; on a phone the breadcrumb wraps with the kind glyph pushed to the right edge; every tree row carries an outlined "Add child" button. `shots.mjs` wrote its files but ended with an error while removing its temporary Chrome profile (`rmdir … Default`), once. |
| 2026-12-15 | The board's "In progress" column also holds an open todo with a finished stage and none in progress, unlike the Active view of v1: otherwise ticking the first stage would leave the card in the first column. The first column is named "Not started" so that it is not taken for the Open view, which lists every open todo. |
| 2026-12-15 | Event logs are copied and merged as bounded bytes: opaque lines and unknown fields/types survive replication and appends. Newly authored events use the typed writer (§4.6). For other rejected docs, §7.2 requires an error with the path, keeping bytes and sync state available for retry. |
