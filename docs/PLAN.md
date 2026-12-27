# noted — execution plan

This plan splits the work described in [`DESIGN.md`](DESIGN.md) into work packages (WPs) that
different models can carry out, several of them in parallel. Each WP names the thinking effort
it needs, what must exist before it starts, the files it owns and how to tell that it is done.

Section references such as "§7.2" and decision ids such as "D12" point into `DESIGN.md`.

---------------------------------------------------------------------------------------------------

## 1. Effort tiers

| Tier | Use for | Typical WP |
|---|---|---|
| **H** (high effort) | Work where a subtle mistake loses data, opens a security hole or forces rework in other WPs: formats, the store, merge, sync, auth, the archiver's fetch rules, architecture skeletons, reviews. | WP-00, WP-12, WP-40, WP-42 |
| **M** (medium effort) | Features with a clear contract and some judgment: views, pages, ops, CLI commands, CSS. | WP-13, WP-21, WP-32 |
| **L** (low effort) | Mechanical work that the contract specifies fully: small parsers, plumbing, fixtures, documentation. | WP-14, WP-15, WP-62 |

A WP may be given to a higher tier than listed, never to a lower one. Every **H** WP that touches
stored data or authentication is reviewed by a second high-effort run before it is merged (see
WP-60 for the review format).

## 2. Rules for every work package

1. **Read first**: `AGENTS.md`, `DESIGN.md` §2 and §3, and the sections the WP lists.
2. **Stay inside "Owns".** A WP changes only its own files, plus `Cargo.toml` entries it needs.
   If another crate's interface is missing something, stop and report; do not edit it.
3. **The contract is `DESIGN.md`.** If the WP cannot be done as specified, or the specification
   is ambiguous, an **H** WP changes `DESIGN.md` in the same change; an **M** or **L** WP
   chooses only where the question is small and local to its own files (and reports the
   choice), and otherwise stops and reports the question.
4. **Use `noted_core::ops` for every mutation** from a front end (D20), and the constants in
   `noted_core::limits` for every bound (D22).
5. **Tests come with the code.** `cargo test --workspace` must pass without network or terminal.
6. **Done means** all of these pass:
   `cargo fmt --all --check`,
   `cargo clippy --workspace --all-targets -- -D warnings`,
   `cargo test --workspace`,
   and the WP's own "Accept" list.
7. **No new dependency** without a line in the dependency table of `DESIGN.md` §3.
8. **Report** at the end: what was built, what was verified and how, and anything left open.

The same rules, written for the agent that carries out a WP, are in [`../AGENTS.md`](../AGENTS.md).
Which model gets which tier, the dispatch prompt, the order of the waves and the state of every
WP are in [`work/BOARD.md`](work/BOARD.md).

---------------------------------------------------------------------------------------------------

## 3. Order and parallelism

`A → B` means B starts after A; `|` separates WPs that can run in parallel.

```
M0  WP-00
M1  WP-10 → WP-11 → WP-12 → WP-13 → WP-16 → WP-17
    WP-10 → WP-14 | WP-15              (beside WP-11 … WP-13; both needed by WP-16)
M2  WP-16 → WP-20 → WP-21 | WP-22 | WP-23 | WP-24
M3  WP-16 → WP-30 → WP-32 | WP-33 | WP-34 | WP-35
    WP-13 → WP-31 → WP-32
M4  WP-11 + WP-15 → WP-40
    WP-30 → WP-41
    WP-40 + WP-41 → WP-42 → WP-43 | WP-44 | WP-45
    WP-43 → WP-46
M5  WP-30 → WP-50
    WP-12 → WP-51
    WP-50 + WP-51 + WP-23 + WP-32 → WP-52
M6  M4 → WP-60 → WP-61
    M4 → WP-62 | WP-63
M7  optional: WP-71 … WP-73, WP-92   (WP-70 is done in M9, WP-74 in M8; WP-90 is withdrawn)
M8  WP-61 → WP-80 → WP-81 | WP-82 | WP-83 → WP-84
    WP-61 → WP-85 → WP-86 | WP-87
    WP-84 + WP-86 + WP-87 → WP-88 → WP-89
    WP-61 → WP-91   (the fix for the first hosted CI run; independent of the rework)
M9  WP-103 | WP-108a, started ahead of the skeleton from WP-100 at `c98f404`, merged before WP-101a
    WP-89 → WP-100 → WP-101a → WP-101b | WP-101c
    WP-108b started early after WP-108a; integrate its reviewed motions before merging WP-101a
    WP-101a … WP-101c (the skeleton) → WP-102a | WP-102b | WP-108d
    WP-102a + WP-102b → WP-102c | WP-105
    WP-102b → WP-104
    WP-102a → WP-106a
    WP-102c + WP-106a → WP-106b → WP-106c
    WP-102c → WP-107a | WP-107b
    WP-102c + WP-105 → WP-107c
    WP-108a → WP-108b → WP-108c
    WP-103 + WP-108a → WP-108d          (WP-108a … WP-108d beside the core)
    the core (WP-102a … WP-107c but WP-106c) → WP-109a | WP-110a | WP-110c | WP-111a
    WP-109a → WP-109b
    WP-103 + the core → WP-110b
    WP-111a → WP-111b → WP-111c
    WP-110a + WP-110c → WP-112 | WP-113b | WP-114
    WP-104 + WP-110a + WP-110b + WP-110c → WP-113a
    WP-104 + WP-111c → WP-115
    WP-108c + WP-108d + WP-111c → WP-116a → WP-116b
    WP-111c → WP-117a | WP-117b
    WP-110b + WP-113a + WP-113b + WP-114 → WP-118a
    WP-112 + WP-118a → WP-118b
    WP-106c + WP-109b + WP-115 + WP-116b + WP-117a + WP-117b + WP-118b → WP-119 | WP-120
    WP-119 + WP-120 → WP-121 → WP-122
M10 WP-122 → WP-131 | WP-132
    WP-131 → WP-133 | WP-134 | WP-135
    WP-132 → WP-136 → WP-140 → WP-141      (the TUI line, beside the web line)
    WP-131 + WP-133 → WP-139
    WP-131 + WP-135 → WP-137
    WP-131 + WP-132 + WP-135 → WP-138
    WP-134 + WP-135 + WP-135b + WP-137 + WP-138 + WP-139 + WP-147 → WP-142
    WP-138 + WP-139 + WP-148 → WP-143
    WP-145 → WP-146 | WP-140         (the core of the resources; beside wave 2; WP-140 also needs WP-136)
    WP-135 + WP-145 → WP-135b
    WP-135b + WP-146 → WP-147
    WP-140 + WP-146 → WP-148
M11 WP-143 → WP-151 | WP-152 | WP-153      (WP-151 and WP-152 were dispatched on their own, WP-152 is merged; M11 starts at WP-153)
    WP-151 | WP-152 → WP-154 → WP-155 (also WP-153)
    WP-153 → WP-156 (also WP-154) | WP-160 (also WP-155; after preview 1; droppable)
    the owner's preview 1 (the fixes and a todo's own stages); the repositories of the first plan
    (WP-157a … WP-159) were never built and are M12
    WP-154 + WP-156 → WP-161
    WP-155 (+ WP-160) → WP-162
M12 WP-151 + WP-153 → WP-171 | WP-172a     (the design, WP-170, is merged first; the M11 packages that share a file: see M12 "Where M12 starts")
    WP-171 + WP-172a → WP-172b → WP-173
    WP-172a → WP-174a → WP-174b
    WP-173 + WP-174b → WP-175 → WP-176                      (preview 1 of M12 after WP-176)
    WP-173 + WP-155 (+ WP-160 if it runs) → WP-177a
    WP-173 + WP-154 + WP-156 → WP-178
    WP-175 + WP-177a → WP-177b
    WP-178 + WP-161 → WP-180
    WP-176 + WP-177b + WP-178 + WP-162 → WP-179                      (preview 2 after WP-179 and WP-180)
```

* M2 (TUI) and M3 (web) are independent of each other and can run at the same time.
* M8 reworks both front ends after the v1 release. Its dashboard line (WP-80 … WP-84) and its
  TUI line (WP-85 … WP-87) are independent of each other.
* WP-40 (merge) needs only WP-11 and WP-15 and can start as soon as the item format exists.
* The first usable tool is the end of M1 (CLI on a local store). The first tool that meets the
  three steps of requirement R5 is the end of M4.
* M9 runs in these waves. A wave starts when the one before it is merged; at most four WPs run
  at once; the WPs of one wave own disjoint files; and two H WPs of one wave that change
  `DESIGN.md` change different sections:
  0. ahead of the skeleton: WP-103 and WP-108a, then WP-108b's early motions (see its handoff);
  1. WP-101a alone (the manifests, the lockfile, the crates, the modules and every declaration);
  2. WP-101b | WP-101c;
  3. WP-102a | WP-102b | WP-108d;
  4. WP-102c | WP-104 | WP-105 | WP-106a;
  5. WP-106b | WP-107a | WP-107b | WP-107c; after this wave the core is merged (the core is
     WP-102a … WP-107c but WP-106c, which no front end needs);
  6. WP-106c | WP-110a | WP-110c | WP-111a;
  7. WP-109a | WP-110b | WP-111b | WP-112;
  8. WP-108c | WP-111c | WP-113a | WP-114;
  9. WP-109b | WP-113b | WP-115 | WP-117a;
  10. WP-116a | WP-117b | WP-118a;
  11. WP-116b | WP-118b;
  12. WP-119 | WP-120, the two independent reviews;
  13. WP-121, split by files into WP-121a, … of at most four at once, then its closure check;
  14. WP-122.

  Where two WPs of M9 change one file, they are in different waves in this order: `graph.rs`
  (102b, 104), `store/mod.rs` (102a, 102c), `noted-sync/src/engine.rs` (102a, 106b, 106c),
  `noted-server/src/api.rs` (101b, 106b), `tests/fixtures/store-v12/` (101c, 102a), the
  fixtures README (101c, 122), the TUI's `app.rs` (101b, 111a, 111b, 111c, 116a, 116b),
  `tests/architecture.rs` and the snapshots (111a, 111b, 111c, then the views),
  `editor/mod.rs` (108b's module line, then 101a, 108c), `views/editor.rs` and
  `tests/editor.rs` (111a … 111c, 116a, 116b), `pages/layout.rs` (101b, 110a, 118a), the
  server's page modules and tests (101b, 110a, 110b, then the page WPs),
  `assets/css/item.css` (101c, 113b), `crates/noted/src/main.rs` (101b, 109b), `skeleton.rs`
  (101b, 109a, 109b), `cmd/{board,label}.rs` (101b, 109a), `cmd/{todo,workflow,items}.rs`
  (101b, 109b) and the README (101b, 109a, 109b, 122). The disjointness was checked
  mechanically: each WP's "Owns" line, with its allowances for forced lines, expanded to paths
  (braces expanded, snapshot prefixes matched against `git ls-files`, new files added by name),
  and the paths of every pair of WPs in one wave intersected: in the original wave plan,
  48 pairs, none shares a path. Starting WP-108b early removes its three wave-3 pairs;
  its module line precedes WP-101a, and its review fixes touch only `motion.rs`. The orchestrator
  runs the same check again when it changes a wave and on the split of WP-121.

| Milestone | Demonstration |
|---|---|
| M0 | `cargo build --workspace` and CI are green; `noted --help` lists the commands of §6. |
| M1 | `noted init`, `add`, `tree`, `todo tick`, `edit`, `doctor` work on a store; the files match §4. |
| M2 | `noted tui` browses the fixture store, shows progress bars, ticks stages. |
| M3 | `noted serve` shows the same store in a phone-sized browser window; stages can be ticked; a second tab updates by itself. |
| M4 | `noted clone` from a server, edits on two offline clones, `noted sync` on both: all three stores are byte-identical and a deliberate conflict is parked. |
| M5 | `noted archive` stores a web page; it opens from the TUI and the dashboard without network. |
| M6 | The review findings are fixed; a release binary runs behind a reverse proxy from the README alone. |
| M8 | `noted serve` opens on a board of cards in four columns; a tap on a card's button moves it; an item page shows its parent, child items and linked items as such, in the look of the Ticket Tracker. `noted tui` looks and feels like the Codex, Claude Code and OpenCode terminal interfaces (little chrome, a dim hint row, composer prompts, a command palette), and `e` edits a body without leaving it. |
| M9 | On a copy of `store-v12`, `noted serve` shows a board of label columns; a card dragged to another column stays there after a reload, and "Move to" does the same without JavaScript. T3's page draws its stages as a graph with the cycle named, a waiting stage cannot be ticked, and its body opens in a highlighting editor with vim keys and a live preview. `noted tui` shows the same board and graph in panels, opens a command section with `:`, edits a stage's text in its own editor with vim on, and edits a workflow's stages. `noted doctor` reports the four findings of T3. A v1.1 binary refuses the store with its own message, and a v1.1 client that syncs with the v1.2 server gets a plain error and changes nothing. |
| M10 | On a copy of `store-v12`, `noted serve` uses the whole window at 1280 and 1920 px: one navigation (Board, Items, Workflows, Labels, Sync); a board whose column headers are edited in place and whose Undo is a small toast that moves nothing; an item page with a side column of pop-overs and curved connectors; an editor with text, live preview and details side by side at window height; Items, one filtered tree in place of Tree, Search and Todos; a workflow editor whose graph is drawn live and edited by dragging. `noted tui` at 160×45 shows the Items view, a Board and an Item that use the width, and a Workflows view with graph, options and description preview. A phone and an 80×24 terminal still reach every action. |
| M11 | On a copy of `store-v12`, the item page's Parent pop-over is an outline of the whole tree that opens a branch, finds by typing and shows where the chosen parent sits, on the editor and new-item pages too; a todo's own stages are edited on one page (graph, needs, statuses read-only) that saves in one write. `noted tui` shows the same outline in its move prompt and the stage graph as a focus in the Stages panel; `noted todo stage` does the same on the command line. A phone and an 80×24 terminal still reach every action. Repositories were planned here as a reference only and are M12. |
| M12 | On a copy of `store-v12`, `noted repo add ITEM git@example.org:group/repo.git#main` stores a repository (an address, a branch, a pin) as a resource of its own and raises the store to schema 3; `noted repo clone` makes a clone under `.noted/repos/` with the `git` on `PATH`, `noted repo update` fetches the branch and pins its tip again, `noted repo status` and `noted repo path` say what this device has, and no command, sync round or page runs `git` unasked. The item page shows the reference, the pin and a command to copy (`noted repo clone ITEM RID` and the plain `git clone`) and says that it cannot see a clone; `noted tui` shows the same in the Resources panel and clones and updates on a key, with progress and a stop. An older build that meets a schema 3 store refuses it with one plain sentence, and nothing is lost. |

---------------------------------------------------------------------------------------------------

## 4. Work packages

### M0 — foundations

**WP-00 — Workspace skeleton and contract freeze** · Tier **H** · After: nothing
* Owns: `Cargo.toml`, `Cargo.lock`, `rustfmt.toml`, `.gitignore`, `.github/workflows/ci.yml`,
  every `crates/*/Cargo.toml`, every `lib.rs`/`main.rs`, stub modules for all files in §3,
  `tests/fixtures/`.
* Do:
  * Create the workspace of §3 with `[workspace.dependencies]` pinned to the table in §3. Each
    crate already lists every dependency its later WPs will use, so that `Cargo.lock` does not
    change again. `[profile.dev]` uses `debug = "line-tables-only"` to keep `target/` small.
  * Declare every public type and function of §5 with the real signatures and `todo!()` bodies,
    so that later WPs compile against each other from the first day. Add `limits.rs` (D22).
  * Write the clap definition of §6 in `crates/noted/src/cli.rs`; every command prints "not
    implemented" and exits 1.
  * Write the two fixture stores of §11 by hand, following §4 exactly.
  * CI as in §11. (`AGENTS.md` already exists; it is the orchestrator's.)
  * Update `DESIGN.md` §5 wherever a signature had to change, and remove the "Status" note that
    says signatures may still move.
* Accept: `cargo build --workspace`, clippy and fmt are clean; `cargo doc` has no warnings;
  `noted --help` and every subcommand's `--help` work; a test parses nothing yet but lists the
  fixture files and checks each path with a regular expression from §4.1.

### M1 — core and command line

**WP-10 — Ids, position keys, hashes, paths** · Tier **M** · After: WP-00
* Owns: `noted-core/src/{id,position,hash,path}.rs`
* Do: §5.1. `PosKey::between` with the three guarantees stated there. `DocPath::parse` accepts
  exactly the shapes of §4.1.
* Accept: property test: 1000 random insertions (front, back, between neighbours) keep keys
  strictly ordered and no key ends in `0`; 200 insertions at the same place give a key shorter
  than 64 characters; `DocPath::parse` rejects `..`, backslashes, absolute paths, upper-case hex,
  wrong lengths and `.noted/…` (table test with at least 30 cases).

**WP-11 — Item format** · Tier **H** · After: WP-10
* Owns: `noted-core/src/{item,frontmatter,todo}.rs`
* Do: §4.2, §4.3, §5.2. Canonical writer with the key order of the §4.2 example; unknown keys
  kept in `extra`; body kept byte for byte, including a missing final newline; CRLF and BOM
  accepted; TOML date-times accepted where a time string is expected. `validate` reports every
  rule of the §4.2 table as a `Problem` with the key name. `normalize` derives `todo.state`.
* Accept: every fixture item parses; `parse(to_bytes(x)) == x` (property test over generated
  items, including unusual titles, empty bodies and bodies that contain `+++` lines);
  `to_bytes(parse(f))` of the canonical fixture files is byte-identical to `f`; `parse` never
  panics on arbitrary bytes; the damaged fixture yields the expected problems; unit tests for
  each row of §4.3.

**WP-12 — Store** · Tier **H** · After: WP-11
* Owns: `noted-core/src/store/`, `noted-core/src/limits.rs`
* Do: §4.1, §4.6 (journal), §5.3 including all rules below the signatures. File watcher with the
  200 ms debounce; `subscribe` delivers changes from this process and, by tailing the journal,
  from others. Blobs: `put_blob` is idempotent and atomic.
* Accept: tests for each `Expect` variant; a write with unchanged bytes journals nothing; eight
  threads and two child processes writing different and identical docs leave a journal with
  strictly increasing, gap-free `seq`; a simulated crash after the rename and before the journal
  append is repaired by `reconcile`; an edit made with `std::fs::write` shows up as a change by
  actor `fs`; `changes_since` returns one entry per path; an invalid item is refused with
  `Invalid`; a doc above the limit with `TooLarge`.

**WP-13 — Index** · Tier **M** · After: WP-12
* Owns: `noted-core/src/index/`
* Do: §5.4 `Index`. Children sorted by (`position`, `id`). Items with a missing parent or in a
  cycle go to `lost` and appear nowhere else. Links are read from the body with
  `pulldown-cmark` (D15). Search: fuzzy on titles with `nucleo-matcher`, then substring on tags
  and body; title hits first.
* Accept: tests on both fixtures (tree shape, `lost`, roll-up numbers computed by hand in the
  test, each `TodoView`, backlinks, broken links); `build` on 10 000 generated items finishes in
  under one second in a release build (an `#[ignore]`d benchmark test that prints the time).

**WP-14 — Workflows and configuration** · Tier **L** · After: WP-10
* Owns: `noted-core/src/{workflow,config}.rs`
* Do: §4.4, §4.5. Unknown keys are errors that name the key and the file. `instantiate` gives
  fresh stage ids. The precedence chain and store discovery of §4.5.
* Accept: the examples of §4.4 and §4.5 parse; a misspelt key is rejected with the key in the
  message; two `instantiate` calls give different ids; discovery tests in a temporary directory
  tree.

**WP-15 — Event log** · Tier **L** · After: WP-10
* Owns: `noted-core/src/events.rs`
* Do: §4.6 event lines: append one, read all (skipping bad lines and unknown types), the types
  listed there.
* Accept: round-trip test per event type; a file with a broken line and an unknown type still
  yields the valid events.

**WP-16 — Operations** · Tier **M** · After: WP-12, WP-13, WP-14, WP-15
* Owns: `noted-core/src/ops.rs`
* Do: every op of §5.4, the resource ops included, D20. Each op sets `updated`, normalizes and
  appends the matching event.
  `create_item` places the item last among its siblings unless told otherwise. `move_item`
  refuses cycles. `edit_stages` never leaves a todo without a stage.
* Accept: a test per op including its stale case (`Expect::Hash` of an older version gives
  `Stale` and changes nothing); moving an item under its own descendant fails; deleting with
  `Subtree` and with `Reparent`; after any sequence of 200 random ops on the fixture,
  `Item::validate` reports nothing for any item (property test).

**WP-17 — Local commands** · Tier **M** · After: WP-16
* Owns: `crates/noted/src/cmd/{init,items,todo,workflow,doctor}.rs`, `crates/noted/src/main.rs`
* Do: the §6 commands that need no network or server: `init`, `add`, `ls`, `tree`, `show`,
  `edit`, `mv`, `rm`, `todo …`, `link` (without `--archive`), `workflow …`, `doctor`. `REF` and
  `STAGE` resolution as specified. `tree` and `todo ls` draw the progress glyphs of §9.
  `--json` output on listing commands. Exit codes and message format of §6.
* Accept: `assert_cmd` tests for each command, for an ambiguous `REF` (exit 1, candidates
  listed) and a usage error (exit 2); `noted doctor` on the damaged fixture lists every problem
  and exits 1; `noted edit` with `EDITOR` set to a script that writes an invalid file reports it
  and leaves the stored item unchanged.

### M2 — terminal UI

**WP-20 — TUI architecture** · Tier **H** · After: WP-16
* Owns: `noted-tui/src/{lib,app,term,keymap,theme,worker}.rs`, `noted-tui/src/widgets/`,
  `crates/noted/src/cmd/tui.rs`
* Do: §5.6 and §9: `State`, `Msg`, `Effect`, the pure `update`, the event loop (keys, resize,
  store changes, worker results), terminal set-up and restoration on exit, panic and Ctrl-C,
  the status line, the one-line prompt and confirm widgets, the progress widget with the
  Unicode and ASCII forms, suspend and resume around `$EDITOR`. Views are stubs that draw their
  name. Provide a test helper that builds a `State` from a fixture and renders to a string.
* Accept: snapshot of the empty frame at 80×24 and 40×12; a `Msg` script switches views and
  quits; a panic inside `view` in a test restores the terminal state flag; the progress widget
  snapshots for 0/5, 3/5, 5/5 and 0/0 in both forms.

**WP-21 — Tree view** · Tier **M** · After: WP-20
* Owns: `noted-tui/src/views/tree.rs`
* Do: §9 Tree: a pure function from (`Index`, expanded set) to rows; rows with indentation,
  kind glyph, title, progress and roll-up; preview pane; expand, collapse, add sibling, add
  child, add todo, rename, move, reorder, delete; "Lost and found" at the end when not empty.
* Accept: snapshots at 100×30 and 50×20 (the preview is hidden below 70 columns); `Msg` scripts
  for each action leave the store in the expected state; selection stays on the same item after
  an outside change reorders the tree.

**WP-22 — Todos view** · Tier **M** · After: WP-20
* Owns: `noted-tui/src/views/todos.rs`
* Do: §9 Todos: the table, the five tabs, the three sort orders, `space` ticks the next open
  stage, a tag filter.
* Accept: a snapshot per tab; ticking the last open stage moves the todo from Open to Done on
  the next frame; long titles are cut with `…` and columns stay aligned with wide characters.

**WP-23 — Item view** · Tier **M** · After: WP-20
* Owns: `noted-tui/src/views/item.rs`
* Do: §9 Item: stages with status selection, stage add, rename and remove, body rendered with
  `tui-markdown`, resources, backlinks, children; `e` edits in `$EDITOR`; `o` opens a link or
  follows a `noted:` link; `y` copies a link (written to the terminal with OSC 52).
* Accept: snapshots of a note and a todo; `Msg` scripts for each stage action; a stale edit
  (the item changed on disk between load and save) shows a message and reloads.

**WP-24 — Search and help** · Tier **L** · After: WP-20
* Owns: `noted-tui/src/views/{search,help}.rs`
* Do: §9 Search and Help. The help text is generated from the keymap, so it cannot drift.
* Accept: snapshot of search results for a query on the fixture; every key in the keymap
  appears in the help snapshot.

### M3 — server and web dashboard

**WP-30 — Server skeleton and security** · Tier **H** · After: WP-16
* Owns: `noted-server/src/{lib,config,app,auth,guard,events,assets}.rs`,
  `noted-server/src/pages/{layout,login}.rs`, `crates/noted/src/cmd/{serve,server_admin}.rs`
* Do: §10.1 in full, D18, D19: configuration, the router with every route of §10.2 wired to a
  handler in the page module that will own it (the WP-00 stubs, which call
  `layout::not_implemented`; make that function draw inside the shared layout), so that later
  page WPs never edit `app.rs`; the store behind
  `spawn_blocking`, sessions, CSRF,
  the Host check, response headers, the sign-in page, `/events` fed by `Store::subscribe`,
  `/static` and `/healthz`, shutdown. `noted server hash-password` and `token create|revoke`.
  Provide extractors (`SignedIn`, `CsrfForm<T>`) that page handlers must use, so a page cannot
  forget a check.
* Accept: router tests: a wrong `Host` gives 403; a POST without or with a wrong CSRF token
  gives 403; a cross-site POST gives 403; a non-loopback bind without users fails to start with
  a message that names the fix; ten bad sign-ins lock the name; a session survives a restart;
  every response has the four headers; `/events` delivers `changed` after a store write from
  another handle; a second signal ends a hanging shutdown.

**WP-31 — Markdown rendering** · Tier **M** · After: WP-13
* Owns: `noted-server/src/render.rs`
* Do: `render_markdown` as described at the end of §10.2.
* Accept: tests: `<script>`, `onclick`, `javascript:` links and `<iframe>` do not survive; a
  `noted:` link to a known item becomes `/items/{id}`, to an unknown one gets class `broken`;
  tables, task lists and footnotes render; an archived resource's link gets the extra link;
  a property test feeds arbitrary text and checks that the output contains no `<script` and no
  attribute that starts with `on`.

**WP-32 — Tree and item pages** · Tier **M** · After: WP-30, WP-31
* Owns: `noted-server/src/pages/{tree,item}.rs`
* Do: the `/tree` and `/items/…` routes of §10.2 except stages and resources: browse, create,
  edit, move, reorder, delete, with the stale-save and validation behaviour stated there.
* Accept: router tests for each route; a stale save returns 409 and the response contains both
  the submitted text and the current text; a title of 201 characters returns 422 with the input
  kept; the pages contain no inline `style` or `script`.

**WP-33 — Todos and workflows pages** · Tier **M** · After: WP-30
* Owns: `noted-server/src/pages/{todos,workflows}.rs`
* Do: `/todos` with its filters, the stage routes, cancel and reopen, the workflow editor
  (rows of stages; blank rows ignored; a workflow in use can still be edited, D8).
* Accept: router tests for each filter and each stage action; editing a workflow leaves an
  existing todo's stages unchanged; the stage endpoint answers a `fetch` request (header
  `Accept: application/json`) with the new progress as JSON and a form post with a redirect.

**WP-34 — Styles and client script** · Tier **M** · After: WP-30
* Owns: `noted-server/assets/{app.css,app.js}`
* Do: §10.3 in full. Agree the class names with WP-32 and WP-33 through `pages/layout.rs`,
  which WP-30 owns and which lists them in a comment.
* Accept: a checklist in the WP report, verified in a real browser at 320, 390, 768 and 1280 px
  width in light and dark mode: no horizontal scroll, tab bar reachable, every control at least
  44 px high, all actions usable with JavaScript disabled, a second tab updates after a change,
  an open edit form is not overwritten. `app.js` passes `node --check`. If a headless browser is
  available, add an `#[ignore]`d test that takes screenshots at these widths.

**WP-35 — Search page, manifest, icon** · Tier **L** · After: WP-30
* Owns: `noted-server/src/pages/search.rs`, `noted-server/assets/{manifest.webmanifest,icon.svg}`
* Do: `/search`, the web manifest and icon of §10.3.
* Accept: router test for a query with and without hits; the manifest is valid JSON with
  `name`, `start_url`, `display` and an icon.

### M4 — sync

**WP-40 — Three-way merge** · Tier **H** · After: WP-11, WP-15
* Owns: `noted-core/src/merge/`
* Do: §7.3 for all four doc kinds, pure and total.
* Accept: the four laws of §11 as property tests; a table of at least 40 named cases covering
  every sentence of §7.3 (for example "stage ticked locally, another stage renamed remotely",
  "same stage set to different statuses", "tag added on both sides", "body edited in different
  paragraphs", "body edited in the same line", "item moved on both sides"); for each conflict
  case the result equals the remote value and `conflicts` names the key.

**WP-41 — Sync API** · Tier **M** · After: WP-30, WP-12
* Owns: `noted-server/src/api.rs`, `noted-core/src/proto.rs`
* Do: §7.1. Bearer-token check; size limits enforced while reading the body; blob uploads are
  hashed while streaming to a temporary file and discarded on mismatch.
* Accept: router tests for every row of the §7.1 table and every listed status code; a request
  without a token gets 401; a path outside §4.1 gets 404 without touching the file system; a
  blob with a wrong hash leaves no file behind.

**WP-42 — Sync engine** · Tier **H** · After: WP-40, WP-41
* Owns: `noted-sync/src/`
* Do: §5.5, §7.2, §7.4: `HttpRemote`, the state file and base copies (written atomically, base
  copy before state), the pull, merge and push loop, parking, `clone_store`, `status`, conflict
  restore and drop, `--dry-run`.
* Accept: against an in-process server on port 0: clone, offline edits on two clones, sync in
  both orders, then all three stores are byte-identical; each row of the §7.2 table has a test;
  a `Remote` double that fails at call number *n*, for every *n* of a scenario, followed by a
  clean sync, reaches the same final state as a run without failure (shows "interruptible");
  a second sync reports zero changes ("idempotent"); a parked conflict can be restored and is
  then pushed; a different `store_id` stops the sync before anything is written.

**WP-43 — Sync commands** · Tier **M** · After: WP-42
* Owns: `crates/noted/src/cmd/sync.rs`
* Do: `clone`, `remote`, `login`, `sync`, `status`, `conflicts` of §6. The token is read from a
  prompt without echo or from stdin, stored with mode 0600, never printed or logged.
* Accept: `assert_cmd` tests against an in-process server; `sync` exits 1 when it parked
  something and prints how to inspect it; `-vv` output does not contain the token.

**WP-44 — Sync in the TUI** · Tier **M** · After: WP-42, WP-20
* Owns: `noted-tui/src/views/sync.rs` (and the sync parts of `worker.rs`, agreed with WP-20)
* Do: §9 Sync view, the status-line states and the auto-sync rules.
* Accept: with a fake worker: snapshots for synced, pending, syncing, offline and conflicts; a
  failed sync leaves editing possible; restore and drop work from the view.

**WP-45 — Sync page** · Tier **L** · After: WP-42, WP-30
* Owns: `noted-server/src/pages/sync.rs`
* Do: the `/sync` routes of §10.2; hidden from the tab bar when the store has no remote.
* Accept: router tests with and without a remote; "sync now" runs on a blocking thread and the
  page shows the report.

**WP-46 — End-to-end scenarios** · Tier **H** · After: WP-43
* Owns: `crates/noted/tests/e2e_*.rs`
* Do: tests that run the real binary and a real server process for the owner's three steps and
  the cases around them: (1) clone the ground truth; (2) stop the server, edit with CLI
  commands, start it again; (3) sync back. Also: two clones with merging edits; two clones with
  a conflicting edit; delete on one and edit on the other; edit a file with a plain `fs::write`
  while the TUI process would be idle; kill `noted sync` mid-way with a signal and rerun.
* Accept: all scenarios pass ten times in a row (`cargo test … -- --test-threads=1` in a loop);
  each ends by comparing all stores byte by byte.

### M5 — resources and archives

**WP-50 — Blob serving** · Tier **L** · After: WP-30
* Owns: `noted-server/src/pages/blobs.rs`
* Do: `GET /blobs/{sha256}` with the serving rules at the end of §8.
* Accept: the route sends the sandbox CSP and `nosniff`, serves HTML inline and an unknown type
  as a download, supports `Range`, and answers 404 for a malformed or unknown hash.

**WP-51 — Archiver** · Tier **H** · After: WP-12
* Owns: `noted-archive/src/`
* Do: §8 steps 1–4, the blob and description doc of step 5, and D16. `ops::set_archive` is
  called by the front ends (WP-52), not here. The HTTP layer is injectable, as in the sync
  engine, so tests use canned responses.
* Accept: tests with canned responses: scripts and handlers removed; stylesheet, image and CSS
  `url()` inlined; an oversized asset skipped with a warning; loopback, private and link-local
  targets refused, also after a redirect and also for an asset; the size and time limits stop a
  never-ending response; a non-HTML response is stored unchanged; the external command is used
  when configured and its failure is reported. One `#[ignore]`d test fetches a real page.

**WP-52 — Archive in the front ends** · Tier **M** · After: WP-50, WP-51, WP-23, WP-32
* Owns: `crates/noted/src/cmd/archive.rs`, the resource parts of `views/item.rs` and
  `pages/item.rs` (agreed with their owners)
* Do: `noted archive`, `noted link --archive`, an archive action in the TUI (runs on the
  worker); on the item page `POST /items/{id}/resources` (add a link) and `POST …/archive`
  (runs on a blocking thread); opening an archived copy from both. Each calls `archive_url`,
  then `ops::set_archive`. Blob sync is already part of WP-42; add an e2e test for it.
* Accept: CLI, TUI and page tests with a canned fetcher; an archive made on one clone opens on
  another clone after both have synced.

### M6 — hardening and release

**WP-60 — Review** · Tier **H** · After: M4 (and again after M5)
* Owns: `docs/review/` (findings only; no code changes)
* Do: independent reviews, each a separate high-effort run: (a) data safety: store, merge, sync;
  (b) security: auth, CSRF, Host check, Markdown sanitizing, archiver, blob serving, token
  handling; (c) conformance: every "must" sentence of `DESIGN.md` against the code and tests;
  (d) UI: both front ends against §9 and §10.3 on real devices or emulation. Each finding has an
  id (`SEC-1`, `SYNC-3`, …), a severity, the evidence and a reproduction.
* Accept: findings files exist; every finding is reproducible from its text.

**WP-61 — Fix wave** · Tier **M**, or **H** for findings marked data-loss or security · After: WP-60
* Owns: whatever the finding names.
* Do: one change per finding with a regression test; where the fix changes the contract, update
  `DESIGN.md` with a "**Changed:**" note that cites the finding id.
* Accept: every finding is closed or explicitly deferred with a reason.

**WP-62 — User documentation** · Tier **L** · After: M4
* Owns: `README.md`
* Do: install, quick start for the three steps of R5, the file formats in brief, the command
  reference generated from `--help`, a server set-up section.
* Accept: a test checks that every command named in the README exists in the clap definition.

**WP-63 — Deployment and releases** · Tier **M** · After: M4
* Owns: `deploy/`, `.github/workflows/release.yml`
* Do: a systemd unit with the hardening options that fit (`ProtectSystem=strict`, a writable
  state directory), reverse-proxy examples that pass `Host` through, a release workflow that
  builds Linux (x86_64, aarch64, musl) and macOS binaries with checksums on a version tag.
* Accept: the binary from the workflow starts on a clean container; the unit starts and stops
  the server cleanly.

### M7 — optional

| WP | Tier | What | After |
|---|---|---|---|
| WP-70 | M | Syntax highlighting of code blocks in the web UI (`syntect` + `two-face`, as in the reference projects). **Done in M9** (D32): WP-103 and WP-110b, and the TUI too (WP-108d, WP-111a, WP-116a) | WP-31 |
| WP-71 | L | `noted export DIR`: a read-only directory tree that mirrors the item tree, and a single-file HTML export | WP-13 |
| WP-72 | M | `julia/Noted.jl`: read a store (TOML and JSON from the standard library and JSON.jl), query todos and events, talk to the sync API; a conformance test compares its summary of the fixture store with `noted tree --json` | WP-17 |
| WP-73 | H | Offline use in the phone browser: a service worker that caches pages and queues stage changes, replayed with hash preconditions | WP-41 |
| WP-74 | M | Editing bodies inside the TUI with `ratatui-textarea`. **Scheduled** as WP-85 and WP-86 of M8 | WP-23 |
| WP-90 | H | Board by workflow: one column per stage of one workflow, and moving a card to any column. Needs stage ids in workflow templates (§4.4) and in `Entry` (the index knows the current stage by name only), and a new operation in `ops` that sets several stages at once (D24). **Withdrawn** in v1.2: the board is label columns, independent of the workflows (D28, R15) | WP-81 |
| WP-92 | H | `Index::apply` without a full scan: one changed item updates its entry and the roll-ups, links and search data that depend on it, with a test that the result equals `Index::build` after every step of a random series of operations. Found by WP-80: the dashboard's cached index still pays one full build for each write (CONF-7: 1.4 s at 10,000 items on macOS/APFS, 0.14 s on Linux/ext4); a page view without a write pays nothing | WP-80 |

### M8 — front-end rework (v1.1)

The reasons are the findings `UX-1` … `UX-25` of [`review/ui-rework.md`](review/ui-rework.md); the
contract is D23–D26 and the "**Changed (v1.1)**" parts of §3, §9, §10.2, §10.3 and §11. Three
rules hold for every WP of this milestone, besides those of §2:

* **Behaviour changes only as the contract says.** Routes, form fields, status codes, stored
  bytes, hashes and events stay as they are unless the contract names a change; in M8 it names
  none, so there looks change and behaviour does not. A test is changed only where it asserts
  what the contract changes (markup, class names or a rendered frame that the WP redesigns, or
  a behaviour that §11 lists as changed); its other assertions stay, and no test is deleted. The
  report lists every changed test with the reason.
* **Look at it.** A report says DONE only after its author has looked at the result: the pages
  in a browser at 390 and 1280 px in light and dark (with `noted-server/tests/shots.mjs` of
  WP-80, on a copy of the fixture store), the frames in a real terminal or as rendered
  snapshots. The report names the screenshot or snapshot files.
* **One vocabulary.** A page uses the components and helpers of `pages/layout.rs` and
  `css/base.css`, and a view those of `theme.rs` and `widgets/`; a WP that misses one says so in
  its report and does not make a private copy.

**WP-80 — Dashboard frame, design system and index** · Tier **H** · After: WP-61
* Owns: `noted-server/src/{lib,app,assets}.rs`, `noted-server/src/pages/layout.rs`,
  `noted-server/assets/css/base.css`, `noted-server/assets/app.js`,
  `noted-server/tests/shots.mjs` (new); it creates
  `pages/board.rs` and `assets/css/{board,item,tree,pages}.css` and removes `assets/app.css`.
  In the other page modules and in the server tests: only the lines that the new frame, a
  changed helper, a renamed class or a `data-` attribute forces.
* Do:
  * §10.3 "the frame" and "the look": the stylesheet as the five files, joined by `assets.rs`
    into the one `/static/app.css`. `base.css` has the tokens, the frame, every component and
    the form controls, and D26. Move the v1 rules that the present pages still need into the
    file of the WP that will replace them, so that every page stays usable until then.
  * `layout.rs`: the frame (header, navigation, "More", tab bar); the helpers every page uses
    (item reference, state and stage badges with their words, kind glyph, progress, tags, due
    date with "overdue", card, filter pills); its module comment lists the classes and the
    `data-` attributes.
  * Routes: `/board` and `POST /items/{id}/advance` wired to stubs (`board::board`,
    `todos::advance`) that call `layout::not_implemented`; `/` redirects to `/board`.
  * §10.2 "Index": handlers get from `AppState` an index that holds every change the store had
    accepted when the request arrived, without a full rebuild when nothing or little changed
    (`Index::apply`). Replace no page's own `Index::build`; the page WPs do that.
  * `app.js` on the `data-` attributes of §10.3; add the attributes to the present pages.
  * `tests/shots.mjs`, the tool with which the page WPs look at their pages: given the URL of a
    running `noted serve`, an output directory and arguments of the form
    `name|/path|width|height[|dark][|touch]`, it writes one PNG each. It drives Chrome over the
    DevTools pipe as `browser.mjs` does (Chrome's own `--screenshot` flag hangs on the
    orchestrator's machine).
  * Update §5.6 where a signature changed.
* Accept: the server tests pass under the first M8 rule; `/static/app.css` holds the five
  files in order under one ETag; router tests for the navigation (the current entry on each
  page, no Sync without a remote, the tab bar); fifty rounds of "create an item, follow the
  redirect" each show the new item; two requests without a change between them get the same
  index (`Arc::ptr_eq`), and a write through a second `Store` handle shows on the next request;
  no class of the stylesheets occurs in `app.js`, and `app.js` passes `node --check`; the opt-in
  browser test, with its selectors updated, passes at 320, 390, 768 and 1280 px in light and
  dark: no horizontal scroll, with touch emulation every control at least 44 × 44 px, without
  it at least 24 × 24 px, no stretched checkbox.

**WP-81 — Board, todo list and stage checklist** · Tier **M** · After: WP-80
* Owns: `noted-server/src/pages/{board,todos}.rs`, `noted-server/assets/css/board.css`,
  `noted-server/tests/board.rs` (new), the todo tests of `tests/todos_workflows.rs`
* Do: §10.2 "Board", "`POST /items/{id}/advance`" and "Todos"; the stage line of §10.3 in
  `stage_controls`, whose signature stays because the item page calls it. The board and the
  list are drawn from the index alone: no todo file is read to list it.
* Accept: router tests on the fixture: every todo that is not cancelled is on exactly one
  column, the one the rule of §10.2 gives, and each header count equals its cards; a table
  test of the column rule with one case per line of it; a card shows parent, current stage,
  progress, child count, due date and tags; each filter alone and two together; the `<select>`s
  offer exactly the values in use; "advance" on a todo that is not started moves it to In
  progress and on its last open stage to Done, with one stage event each; a stale advance
  answers 409 and changes nothing; `next` to another site is refused; the Done column stops at
  20 and links to the rest; a four-stage todo is one row on `/todos` and the page holds no
  stage `<select>`; every stage action of v1 still works from the new line, with and without
  `Accept: application/json`; closes UX-1 … UX-4.

**WP-82 — Item page, tree and forms** · Tier **M** · After: WP-80
* Owns: `noted-server/src/pages/{item,tree}.rs`, `noted-server/assets/css/{item,tree}.css`,
  `noted-server/tests/tree_items.rs`
* Do: §10.2 "Item page", "Forms" and "Tree". The stale-save, deleted-item and delete
  confirmation behaviour of v1 (UI-1, UI-2, §5.4) is kept as it is; this WP moves where things
  are drawn. Take the index from `AppState`.
* Accept: router tests: the item page of a todo with a parent, two children and a backlink
  shows each as an item reference with state and progress, and the body precedes them in the
  document; the child form creates a child and returns to the same page; no ULID occurs in the
  text of any page of this WP; "Archive" is absent for an archived link; "Preview" answers 200
  with the rendered body and the unchanged `hash` and writes nothing; the new-item form has a
  workflow `<select>` for a todo and none for a note; the due date is a date input and a
  malformed date still answers 422 with the input kept; the activity lists the events of the
  item, newest first; `/tree` rows carry kind, state, due date and tags; the v1 tests for 409
  and 422 pass; closes UX-5 … UX-12 (UX-4 with WP-81).

**WP-83 — Workflows, search, sync and sign-in pages** · Tier **L** · After: WP-80
* Owns: `noted-server/src/pages/{workflows,search,sync,login}.rs`,
  `noted-server/assets/css/pages.css`, the workflow tests of `tests/todos_workflows.rs`,
  `tests/{search,sync_page}.rs`
* Do: §10.2 "Workflows"; search hits as item references with the matching text; the Sync page
  and the sign-in form as cards. Take the index from `AppState`.
* Accept: router tests: a workflow card shows its stages in order and the number of todos made
  from it; a new workflow is created from a name and gets the slug the page showed; editing a
  workflow still leaves existing todos unchanged (D8); a search hit links to its item and shows
  its state; the v1 tests of these pages pass; closes UX-13.

**WP-84 — Dashboard browser test** · Tier **M** · After: WP-81, WP-82, WP-83
* Owns: `noted-server/tests/{browser.rs,browser.mjs}`
* Do: rewrite the opt-in browser test for the new pages, selecting by role, label and `data-`
  attribute. Remove from the stylesheets the v1 rules that no page uses any more (the one
  exception to "Owns": deletions only, listed in the report).
* Accept: the test passes at 320, 390, 768 and 1280 px in light and dark, with and without
  touch emulation, and with JavaScript off for every action: no horizontal scroll; the sizes of
  D26; the board has four columns side by side from 900 px and stacked `<details>` below; a tap
  on a card's button moves the card without a page load, and a second tab shows it; an open
  edit form is not replaced by a change elsewhere; a stale stage post shows the comparison
  (UI-1). It writes screenshots of the board, an item, the todo list, the tree and the edit form
  at 390 and 1280 px, light and dark, to `target/dashboard-screenshots/`; closes UX-17.

**WP-85 — TUI frame, theme and Markdown** · Tier **H** · After: WP-61
* Owns: `Cargo.toml`, `Cargo.lock`, `crates/noted-tui/Cargo.toml`,
  `noted-tui/src/{lib,app,term,keymap,theme}.rs`, `noted-tui/src/widgets/`,
  `noted-tui/tests/{architecture.rs,common/}`, every file under `noted-tui/tests/snapshots/`;
  it creates `views/editor.rs` (a stub) and `widgets/markdown.rs`. In the other views: only
  the lines that a changed helper or the `e`/`E` keys force.
* Do:
  * §9 "Model", "Frame", "Prompts", "Command palette", "Colour" and "Text": the header, the
    hint row from the keymap, the message row, the spinner on the tick, prompts as a composer,
    the palette on `Ctrl-P`, the colours with `NO_COLOR`, word wrapping, and
    `widgets::markdown` in the place of the two direct `tui_markdown` calls.
  * The vocabulary of §9 "Regions", "Rows" and "Empty views" as helpers in `theme.rs` and
    `widgets/` (a region heading, a selected-row mark, a row from styled parts, a detail
    line, an empty-view hint), which the views use in WP-87. Until then the views keep their
    content inside the new frame, with the selection drawn by the new helper.
  * The editor's place in the architecture, so that WP-86 touches only `views/editor.rs`:
    `ratatui-textarea` in the workspace (§3); `ViewId::Editor`; `e` opens it and `E` keeps the
    v1 external editor, in the keymap and in the three views; the editor gets every key while
    it is open; bracketed paste reaches the editor and an open prompt; the event loop asks the
    editor for unsaved text on Ctrl-C and SIGINT and writes the draft (§9).
  * A test helper that renders a frame with its styles (§11), beside `render_to_string`.
  * Update §5.6 for `ViewId`, `Msg` and `Effect`.
* Accept: text and styled snapshots of the frame at 120×40, 80×24 and 40×12, also with
  `ui.ascii` and with `NO_COLOR`; at 32×7 the archive preview of SEC-5 still reaches its last
  row; the hint row of every view names only keys that the keymap binds in that view, and a
  message does not remove it; no frame holds a cell in reverse video or with a background
  colour; snapshots of each kind of prompt as a composer; the palette lists exactly the
  bindings of the current view, a typed filter narrows it, `Enter` has the effect of the key
  (shown for one action in each of Tree, Todos and Item), and `Ctrl-P` in the editor does not
  open it; the spinner advances with `Msg::Tick` only while a sync is in flight; Markdown
  tests: a `noted:` link shows the target's title, a
  missing target shows `missing`, an autolink appears once, no line is cut inside a word that
  fits a line, a list item's continuation is indented; every v1 `Msg` script passes;
  `Cargo.lock` gains exactly `ratatui-textarea`, and the Rust 1.88 build of the board's
  procedure passes; closes UX-21, UX-24, UX-25.

**WP-86 — Body editor** · Tier **H** · After: WP-85
* Owns: `noted-tui/src/views/editor.rs`, `noted-tui/tests/editor.rs` (new) and its snapshots
* Do: §9 "Editor" in full.
* Accept: `Msg` scripts on a copy of the fixture: typing and `Ctrl-S` leave a file whose body
  is the text and whose front matter is byte for byte the old one but for `updated`, with one
  event; a save without a change writes nothing; a body with CR LF endings and one without a
  final newline keep them; a stage ticked elsewhere while editing: the save succeeds and both
  changes are in the file; a body changed elsewhere: nothing is written, the text is still in
  the editor, and `Ctrl-O` writes a draft whose bytes are the text; `Esc` with unsaved text
  asks and each of the three answers does what it says; a text over the doc bound is refused
  with the text kept; `q`, `1` and `/` are typed, not obeyed; pasted text with line breaks
  arrives whole; unsaved text is in a draft file after SIGINT; snapshots at 100×30 with the
  preview and at 50×20 without; in a real terminal, edit and save a body of 2,000 lines without
  visible lag; closes UX-20.

**WP-87 — Views in the new look** · Tier **M** · After: WP-85
* Owns: `noted-tui/src/views/{tree,todos,item,search,sync,help}.rs`,
  `noted-tui/tests/{tree,todos,item,search_help,sync}.rs` and their snapshots
* Do: §9 "Regions", "Rows" and "Empty views" in every view: the tree rows from styled parts,
  the preview region, the Todos tab line, header row and colours, the Item header and its five
  regions with `Tab`, children and linked items with state and progress, Search with the
  matched characters marked, Help grouped by where a key applies. What each view shows and
  does stays (§9 table).
* Accept: text and styled snapshots of each view at 100×30 and 50×20; no view draws a border
  or a reversed row; an empty store shows the hint of each view; an ASCII frame of each
  view holds no character outside ASCII; the `NO_COLOR` snapshot of each view still tells
  every state apart; an overdue date is styled as one and a date of today is not; every v1
  `Msg` script of these views passes; closes UX-22, UX-23.

**WP-91 — A stopped server releases the store's web sessions** · Tier **M** · After: WP-61
* Reason: the first hosted CI run (`main` at `37caa4e`, 2026-12-15) failed in the Ubuntu test
  job: `clone_edit_sync_then_inspect_restore_and_drop` (`crates/noted/tests/sync_commands.rs`)
  stops a server and starts one on the same store at once, and the second `start` answered
  "another server owns this store's web sessions". The other three jobs passed. The likely
  cause: `RunningServer::shutdown` returns while a task of the server's runtime
  (`shutdown_background`) still holds the `AppState` and with it the lock file of
  `config::own_sessions`.
* Owns: `noted-server/src/auth.rs`, `noted-server/src/config.rs` (`own_sessions`), in
  `noted-server/src/lib.rs` only `start`, `serve` and `RunningServer` (WP-80 has the rest of
  that file and leaves these alone), `noted-server/tests/restart.rs` (new)
* Do: confirm the cause with a test that fails before the change; then make `shutdown` and
  `wait` return only when the session ownership is released, whatever still holds the state,
  without lengthening the shutdown of §10.1 and without weakening the rule that two running
  servers never share one store's sessions. Do not change the failing test.
* Accept: a test that starts a server, signs in, leaves a request and a blocking store call
  in flight, shuts down and starts again on the same store, 200 times in a row, failing
  before and passing after; a second `start` while the first server still runs is refused as
  before; the session file a stopped server leaves is read by the next one (a signed-in
  cookie still works); `cargo test -p noted --test sync_commands` passes 100 times in a row
  on this Mac and 100 times in a Linux container (`podman`), or the report says plainly that
  the Linux run was not possible.

**WP-88 — Front-end review** · Tier **H** · After: WP-84, WP-86, WP-87
* Owns: `docs/review/ui-2.md` (findings only; no code changes)
* Do: one independent run, in the form of WP-60 (d): both front ends against D23–D26 and the
  v1.1 parts of §9 and §10 in a real browser at phone and desktop width and in a real
  terminal, and each of `UX-1` … `UX-25` checked as closed or not. Also what the rework could
  have broken: the stale-save paths, use without JavaScript, the laptop and phone scenario of
  §11.
* Accept: the findings file exists; every finding is reproducible from its text.

**WP-89 — Fix wave and documentation** · Tier **M** · After: WP-88
* Owns: whatever a finding names; `README.md` (the dashboard and TUI sections, the key list).
* Do: one change per finding with a regression test, as in WP-61; bring the README up to the
  new pages, the board and the editor.
* Accept: every finding is closed or explicitly deferred with a reason; the README test of
  WP-62 passes.

### M9 — labels, stage graphs and editors (v1.2)

The reasons are the owner's requests R11 … R18 (`DESIGN.md` §1); the contract is D27–D38 and
the parts of §3–§12 marked "v1.2" or "**Changed (v1.2)**". The rules of §2 hold, and these
replace the three rules of M8 for every WP of this milestone:

* **Behaviour changes only as the contract says.** M8's "looks change and behaviour does not"
  does not hold here: M9 changes behaviour, but only where `DESIGN.md` says so. §11 "What
  changes in the present tests" lists every test that changes, with the WP that changes it and
  the wave in which it would first fail; each WP makes the changes that name it, so no suite is
  left failing for a later wave. Any other change to a test is a question for the report. A changed assertion is replaced by one that checks what the
  contract now says, and the report names the old and the new invariant. What v1.1 promised
  stays: a stale save keeps the typed text, every write carries the version its author saw, focus
  and keys are routed as §9 says, and front ends change the store only through
  `noted_core::ops`. The look wanted is that of §9 and §10.3; the screenshots of M8 are not a
  target.
* **Look at it.** A WP that changes a page runs `noted-server/tests/shots.mjs` (WP-110c makes
  it ready for v1.2; a WP beside or before WP-110c, such as WP-110a, uses it as it is on its
  base, with one `name|/path|width|height[|dark]` argument per shot) on a copy of
  `tests/fixtures/store-v12/` for each page it changed, at 320, 390 and
  1280 px in light and dark, with the page's `<details>` controls open where it has them,
  looks at every image and names the files in its report. A WP that changes a frame looks at
  each snapshot it changed as rendered, and runs its views in a real terminal at 120×40, 80×24
  and 40×12 with colour, with `NO_COLOR` and with `ui.ascii`. The browser matrix is WP-118b's,
  the look of the whole WP-120's. A step that could not be run (no Chrome, no terminal) is
  named in the report. WP-101a, 101b and 101c, whose binaries still read only schema 1
  (`SCHEMA` is 1 until WP-102a), look at the pages and frames they change on a copy of
  `store-basic`, and check `store-v12` by its paths and counts only (WP-101c's `fixtures.rs`);
  from WP-102a on, `store-v12` is the store to look at. Each of the three runs the gates with
  `--locked` on its own branch; the orchestrator runs them on the union of WP-101b and 101c
  before wave 3. Looking is a condition for reporting DONE, not an Accept item: Accept items
  are tests and commands.
* **One vocabulary.** A page WP edits only its own stylesheet file and its own script file
  (the conventions below name them), takes components from `css/base.css` and helpers from
  `pages/layout.rs`, gets the index from `AppState`, and marks what a script enhances only
  with the `data-` hooks of §10.3. A TUI view draws each panel with `widgets::panel::Panel`
  (this replaces M8's "a view draws no border"), offers its actions through the command
  section (`widgets::command`, `app::available` and the view's `offers`, which replace the key
  line and the floating palette), and takes rows, colours and text from `theme.rs` and
  `widgets/`; no cell is reversed. The word shown to users is "label" (D27).
* **Frozen declarations** (`DESIGN.md` §3). After the skeleton (WP-101a … WP-101c) no WP adds
  or removes a dependency, a module declaration, a route, a public item of §5 or a `data-`
  hook of §10.3, and none changes a public signature, a `Cargo.toml` or `Cargo.lock`. Filling
  in a body, a private helper or a test, also in a `lib.rs`, `mod.rs` or `ops.rs` that the WP
  owns, is ordinary work. The one exception is WP-116b, which removes `ratatui-textarea`. A WP
  that finds a declaration wrong stops and reports it; the orchestrator changes the contract
  and the skeleton. Rule 3 of §2 still lets an H WP settle a question of behaviour in
  `DESIGN.md`; it does not let it change a declaration.
* **Compatibility adapters** (`DESIGN.md` §3). Where the skeleton puts a new item on a path
  that v1.1 code takes, it gives the item a working body that does what v1.1 did, with the
  first line `// v1.1 adapter: WP-NN replaces this body.` The named WP replaces the body and
  removes the line. Every v1.1 test passes after each WP of the skeleton.
* **Stored data.** No WP writes into `store-basic` or `store-damaged`; their bytes and numbers
  stay. A test that needs schema 2 copies `store-v12`, or lets an op raise a copy of
  `store-basic` (§4.7). A blob description stays schema 1, and no device or sync-state file
  changes form. A test that says an op writes nothing, or one item and its event log, checks
  the exact set of paths written.
* **Order.** The waves of §3: at most four WPs at once, the WPs of a wave own disjoint files,
  and a WP starts on a base that holds every WP of the waves before it. "After" in a WP's
  header names what it builds on; the wave there is when it runs. WP-103 and WP-108a were
  started ahead of the skeleton from the contract at `c98f404` and are merged before WP-101a
  (the early WP-108b handoff is below). Then the skeleton runs; then the core (WP-102a …
  WP-107c but WP-106c), with the remaining editor core packages in their waves beside
  it; then the front ends, with WP-106c, which no front end needs, beside the first of them.

A WP marked **second review** touches stored data, the sync protocol, authentication, what a
signed-in browser runs, or the mapping of a front end's requests to ops and their
preconditions: a run of another model reviews it, in the form of WP-60, before it is merged.
These pre-merge reviews look at one package. WP-119 and WP-120 are the two independent reviews
of the whole, after every front end is in; they do not replace a pre-merge review. A tier M
view that sends op requests (WP-115, WP-117a, WP-117b) has no second review but an Accept item
named **data-path check**: every request it sends carries the version the view showed (the
item's hash, the `config` hash, the `seq`), never one read when it sends; every destructive
command asks first and sends nothing on `n`; a stale or failed answer keeps the draft and is
not sent again by itself; one test per request kind shows it. WP-121 fixes what the two
reviews find, by the same rule for second reviews, and ends with a closure check by a run that
fixed nothing.

#### Conventions for agents (M9)

The orchestrator copies this list into `AGENTS.md`, in "Conventions the skeleton set", where it
replaces the bullet "Rework (M8 …)" for the WPs of M9.

* **M9 (WP-101a … WP-122).** `docs/PLAN.md` §4 "M9" has the milestone's rules. Behaviour
  changes only where `DESIGN.md` says so, and §11 "What changes in the present tests" lists
  every test that changes; M8's "looks change and behaviour does not" does not hold in M9.
  What stays: a stale save keeps the typed text; every write carries the version its author
  saw (an item's hash; for a create, that the path is absent; for a bulk op, the `config` hash
  and the read set of its scan; for a card move, the observed index, `seq` and `config` hash);
  keys and focus are routed as §9 says; and front ends change the store only through
  `noted_core::ops`. The look wanted is §9 and §10.3, not the screenshots of M8. When you
  change a test, report the old and the new invariant.
* **Frozen declarations.** After WP-101a … WP-101c, do not add or remove a dependency, a module
  declaration, a route, a public item of `DESIGN.md` §5 or a `data-` hook of §10.3, and do not
  change a public signature, a `Cargo.toml` or `Cargo.lock`. Filling in bodies, private
  helpers and tests is your work, also in a `lib.rs`, `mod.rs` or `ops.rs` that you own. The
  one exception is WP-116b: it removes `ratatui-textarea` from `noted-tui`,
  `[workspace.dependencies]` and `Cargo.lock`. A body gets its inputs through its signature:
  a missing input is a wrong declaration, not a reason for a global, a thread-local or a
  second read of what the caller showed. If a declaration is wrong, stop and report it. For
  WP-101a … WP-101c, and for WP-103, WP-108a and WP-108b ahead of them, the conventions
  "Dependencies are complete" and "Module lists are complete" above do not hold in the files
  they own: they make the declarations that this bullet then freezes.
* **Stubs and adapters.** A stub's first line names the WP that implements it: in Rust as
  before (`// Stub of WP-101a: WP-NN implements this file …`), in CSS and JavaScript
  `/* Stub of WP-101c: WP-NN fills in this file. */`. A file with two implementers names both
  and the items of each; the first leaves the attribute and makes the line name only the
  second. A working v1.1 body on a new item starts with `// v1.1 adapter: WP-NN replaces this
  body.` (`DESIGN.md` §3 "Compatibility adapters"): if NN is your WP, replace the body and
  remove the line; otherwise leave it. An adapter names its WP even when its body will not
  change. In JavaScript only `board.js` and `editor-glue.js` are stubs: `core.js` is real and
  frozen from WP-101c, and `item.js` is the working v1.1 code, which WP-113a extends. The
  names and meanings of the `data-` hooks of §10.3 are frozen from WP-101c; the markup that
  carries them is written by each page's WP.
* **Dependencies and builds.** The features are those of §3: `syntect` with `default-fancy`,
  `two-face` with `syntect-fancy`, no `onig`. The root `Cargo.toml` has the eight
  `opt-level = 3` overrides of §3, checked by `noted-highlight/tests/profile.rs`; keep them.
  No Node in a Cargo build or in the default gates: no build script runs it, and no test that
  runs without `--ignored` does. Node runs in four places only: `tools/web-editor/refresh.sh`
  (the only one that runs npm; WP-101c, and WP-118a when the bundle must change), the opt-in
  browser test (`noted-server/tests/browser.rs` starts `browser.mjs`, `#[ignore]`), the shot
  tool `shots.mjs`, and `node --check` of a script file where an Accept names it. A WP whose
  Accept names `node --check` or the browser test needs Node but not npm; when Node or Chrome
  is missing, its report says which item could not be shown. After any change under
  `tools/web-editor/`, `refresh.sh --check` and `noted-server/tests/editor_bundle.rs` pass.
  The only browser any package runs is Chromium (Google Chrome, or another Chromium that
  `CHROME_BIN` names); Firefox and Safari are the owner's check before the release (Q13),
  and every report that looks at a page says so. `bundled.txt`, made from esbuild's
  metafile, lists the bundled packages; their licence texts come from those packages, and
  two-face's from `licenses/two-face/` of its locked `.crate`. Every bound comes from
  `noted_core::limits`; `noted-highlight` depends on no crate of ours, so its callers pass the
  limits in: `max_line` to `block`, `LineState::new` and `DocState::new`, and the `Budget`.
  `HighlightCache` is the TUI's (`editor/highlight.rs`) and takes `max_line` in its `new`. A WP that changes a manifest also runs
  `cargo +1.88 build --workspace --locked`.
* **Stored data and schema 2** (`DESIGN.md` D37, §4.7). From WP-102a on, `SCHEMA` is 2 and
  `MIN_SCHEMA` 1; in WP-101a, 101b and 101c `SCHEMA` is still 1. A new store is schema 1:
  `StoreConfig::new` and `Store::init` keep writing the v1.1 bytes, and `noted init` raises the
  store only because it then calls `ops::board_init` (not `ops::set_columns`), which sets the
  four default columns and defines their four labels (the bytes are in `DESIGN.md` §4.5). A
  store is schema 2 exactly when schema 2 content was written into it, so a v1.2 server over
  a store that `Store::init` made requires no header, and a test of a refusal that only a
  schema 2 store gives raises its store first. Every op that writes schema 2 content into a schema 1
  store raises `noted.toml` in the same batch (`ops::schema::raise`). Wherever a doc is
  installed (an op, a server PUT, a pull, a restore) the schema never goes down, and no doc
  that needs schema 2 goes under a schema 1 `noted.toml`. A blob description stays schema 1;
  device and sync-state files keep their form. Sync (WP-106b, WP-106c): every `/api/v1`
  request carries `Noted-Schema`; `noted.toml` goes before every other doc and blob, and a 412
  or a missing answer for it stops the round; sync refuses an inconsistent store (§4.7
  "Consistent") until `noted doctor --fix` raises it (WP-109b). Readable damage (§4.2, the
  three classes) is never a reason to refuse a write or a transfer: a diagnostic that v1.1
  gave stays a diagnostic, a new one is not a refusal, and what v1.1 refused (the first
  class) it still refuses. A forbidden transition is refused by the op that makes it (§4.3
  "The lock"). The lock and the one `labels` event per existing item whose label set changed
  (none for a reorder that keeps the set, none on a create) live in the shared write path of
  `ops.rs`, so whole-file edits get them too. Owners: the event format WP-102a, the shared
  write path WP-102c, the server's PUT WP-106b and `restore_conflict` WP-106c. The old binary of the
  compatibility tests is v1.1 built from `8816edc`. The upgrade rule is that every v1.1
  process on a store is stopped before a v1.2 feature is first used in it (Q10), written as
  the README's procedure "Upgrading from v1.1" (WP-122); nothing fences it, and a v1.1 process left running can overwrite schema 2 files with valid v1.1
  bytes (§4.7). A test that says nothing is written, or one item and its log, checks the exact
  paths written.
* **Fixtures.** `tests/fixtures/store-basic/` and `store-damaged/` never change, in bytes or in
  the numbers of their README. `store-v12/` is the schema 2 fixture (14 docs, no blob; its
  numbers are in `tests/fixtures/README.md` and `DESIGN.md` §11). Copy a store before opening
  it. A test that needs schema 2 copies `store-v12` or raises a copy of `store-basic` through
  an op; a test that needs a blob uses `store-basic`. A copy of `store-basic` and a store that
  `Store::init` makes are schema 1 and serve the v1.1 binary; `noted init` raises its store.
  Only WP-102a may change bytes of `store-v12` (to their canonical form), and it reports each
  change. A fixture you think wrong is a question for your report.
* **Server pages.** Each page WP owns the stylesheet files and at most the one script file
  listed here:
  `base.css` and `labels.css` WP-110a, `syntax.css` WP-110b, `board.css` and `js/board.js`
  WP-112, `stages.css` and `js/item.js` WP-113a, `item.css` and `tree.css` WP-113b, `pages.css`
  WP-114, `editor.css` and `editor-glue.js` WP-118a. `js/core.js` and its `window.noted` are
  frozen. A script finds markup only by the `data-` hooks of §10.3 and names no class of the
  stylesheets. Components come from `base.css`; helpers from `pages/layout.rs`, among them
  `version_fields`, `editor_field` and the body codec `lf`/`escape_nuls`/`submitted_text`; the
  index from `AppState`; and each page renders all its Markdown within one
  `render::page_budget()`: `stages::stage_controls` takes the page's `RenderCtx`, and the
  timeline the page's label definitions. A form that can be stale carries the hash it showed;
  a 409 or 422 renders it again with the typed text and `data-unsaved`. A form decides as a
  whole whether it is dirty and how its fields are escaped (`escaped_body` or `escaped_text`;
  the preview gets `escaped_body`), whatever number of editors it holds. `window.noted`
  (`refresh`, `holdsDraft`, `reconcile.item(path, page, saved)`) is frozen. A region that
  `item.js` or `board.js` keeps across a live refresh keeps its hooks (§10.3 "Live stage
  entries"). The browser editor's defaults are those of §10.3 "Defaults"; its look is
  WP-118a's. A helper that one WP may change for its callers (WP-110a's `pages/layout.rs`)
  does not let it write the body of another WP's page.
* **TUI views.** Draw panels with `widgets::panel::Panel`, never your own border. Your view's
  `offers` says which of its actions act now, and `app::available` lists them in the command
  section. Keys are routed in the order of §9 "Keys (v1.2)": the open prompt or command
  section, then the editor, then the view, then the global keys. "A view touches only its own
  file" holds, except for the lines that the frame, routing, worker, graph and editor WPs
  (WP-111a, 111b, 111c, 115, 116a, 116b) list in their Owns. A request carries every version
  its op checks, as the view drew it (for a card move: the observed index, `seq`, the card's
  hash and `config`); the worker never reads one again. Geometry given to the editor's keys
  (the page height last drawn) is not a store effect. Rows, colours, labels and
  wrapped text come from `theme.rs` and `widgets/`; no cell is reversed and none has a
  background colour. Store work goes through an `Effect` and the worker (`perform`, `mutate`),
  never inside `update`. Vim follows `Shared::vim`: `noted tui` resolves `[ui] vim` (default
  on), and `TuiOptions::default()`, which the tests use, has it off. You own only the
  snapshot names your WP lists.
* **Look at it (M9).** A WP that changes a page or a frame, before it reports DONE, looks at
  what it built on a copy of `store-v12`: pages with `noted-server/tests/shots.mjs` at 320,
  390 and 1280 px, light and dark, with their controls open, in Chromium; frames as rendered
  snapshots and in a real terminal at 120×40, 80×24 and 40×12, with colour, `NO_COLOR` and
  `ui.ascii`. Name the files, and name what you could not run. Looking does not replace a
  test, and a picture is not an Accept item; a shot of a page that answers "not implemented"
  shows only that the tool runs. The integrated run of the native and enhanced pages in a
  browser is WP-118b's. A WP that changes neither looks at nothing.
* **Report (M9).** In addition to the usual form: every changed test and snapshot with the
  reason and the invariant that now holds; every environment you skipped; measured times
  beside the spike's where your WP asks for a time; and, for a page, that Safari and Firefox
  were not run (Q13 is the owner's check).

**WP-101a — Skeleton: crates, modules and declarations** · Tier **H** · second review · wave 1
· After: WP-100; runs alone
* Owns: every `Cargo.toml` and `Cargo.lock`; every Rust file that `DESIGN.md` §3 marks v1.2
  except those of WP-103, WP-108a and the real `motion.rs` of early WP-108b (below), which it keeps; and the lines
  of `lib.rs`, `mod.rs` (`editor/mod.rs` included, around WP-108a's two lines) and `ops.rs`
  that declare and re-export them. Not `crates/noted-highlight/`. In any other Rust file,
  tests included, only the lines that a declaration, a rename, a move or a new field, variant
  or item of §5 (v1.2) forces. Not the routes, the CLI, the TUI's event loop, the scripts, the
  stylesheets, the bundle or the fixture (WP-101b, WP-101c).
* Do:
  * Dependencies of §3. WP-103 has already added `syntect` and `two-face` with their features,
    the member `noted-highlight`, the eight `opt-level = 3` overrides and their lockfile
    entries; WP-101a keeps them and makes `noted-highlight` a dependency of `noted-server` and
    `noted-tui` where WP-103 has not. `ratatui-textarea` stays.
  * Every Rust file marked v1.2 in §3 as a declared stub, among them the private modules
    `ops/{schema,stages,workflow,labels,board}.rs` and `merge/{needs,config}.rs`, and every item
    marked v1.2 in §5 with the signature given there and a `todo!()` body, including the
    constants of `limits` with their values (`EDITOR_HISTORY_*` are WP-108a's and there
    already; so are `editor/{buffer,history,motion}.rs`; take the reviewed motions as below).
    The first line names the WP of this section that implements the file, with its
    letter; `graph.rs` names WP-102b (semantics) and WP-104 (`layout`, `Layout::position`,
    `tracker_links`). A new `match` arm that no v1.1 path reaches calls `todo!()`.
  * D38 declaration delta against `2c75bb8`, exact signatures in §5: in `limits.rs` add
    `pub const GRAPH_MAX_CHILDREN: usize = 8;`; in `noted-core/src/graph.rs` add borrowed `TrackerLinks` and `tracker_links`,
    four `Node` variants and `Layout::link_edges`; `layout` gains `has_parent, child_count`.
    `Layout::position(usize)` and prerequisite `Edge` stay. Server `pages/graph.rs:tracker`
    gains `links` and takes `Option<&Layout>`; TUI `widgets/graph.rs:draw_graph` gains `links`
    and selection changes from `Option<usize>` to `Option<Node>`. No re-export needed: use
    `noted_core::graph`. No new `Msg`, action, route or `data-` name. `editor/motion.rs`
    takes WP-108b's reviewed `Range::lines` and `linewise()`; its three column/cursor helpers
    already exist on this skeleton, as does `Theme::border_set` returning `Set<'_>`.
  * The renames of §5 at every use, behaviour unchanged: `BoardState`/`board_state` →
    `WorkState`/`work_state`, `layout::tags` → `layout::labels`, `Prompt::palette` →
    `Prompt::commands`, `Theme::todo`, `RenderCtx::budget`, the `budget` of
    `widgets::markdown::render`, `Layout::editor` (false at every present use) and
    `Info::max_schema` in every struct literal. New config fields are read with their
    defaults, so every v1.1 file still parses; the raw key list of `[ui]` (`UI_KEYS` in
    `config.rs`) gains `vim`, read into `UiConfig::vim` and not yet used; `config::SCHEMA`
    stays 1 (WP-102a raises it).
  * `ops::edit_stages` moves from `ops.rs` into `ops/stages.rs` unchanged, re-exported.
  * The compatibility adapters of §3 that are declarations. `render::page_budget` and
    `Shared::{budget, step_budget}` are written in full as §5 states them and are final (no
    adapter line), on WP-103's `Budget`; so is the pure rename `work_state`. The others start
    with the adapter line naming the WP that replaces them: `layout::labels`; `Theme::todo`,
    `Prompt::commands`; `widgets::markdown::render` and `render_markdown`; the TUI views
    Board and Workflows (`handle` acts on nothing, so no new message reaches a `todo!()`;
    `draw` writes the view's name in the v1.1 frame and does not call the stub
    `Panel::draw`; `offers` false); `offers` of the seven v1.1 views; `app::available`; the
    defaults of every new field of a v1.1 struct.
  * Where an item cannot be declared as §5 writes it, change §5 and report it.
* Accept:
  * the three gates pass with `--locked`, and `cargo +1.88 build --workspace --locked`;
  * the diff of `Cargo.lock` adds no package and changes no version; `cargo tree -i syntect`
    shows only `noted-highlight`, and `cargo tree -i onig` finds no such package;
  * WP-103's and WP-108a's files are unchanged, and their tests and `profile.rs` pass;
  * every v1.1 test passes and keeps its name and what it checks, changed only by the
    renames and the `Info` literals; `cargo test -- --list` before and after shows every
    v1.1 test per crate, and the tests WP-101a adds (adapter tests among them) are listed
    and counted separately in the report;
  * `ViewId::ALL` has nine views, and every v1.1 TUI test, among them those that visit each
    view, passes with Board and Workflows in it;
  * the report lists every stub file and every adapter with the WP its first line names, and
    for each adapter a v1.1 test that reaches it, or, where only a new command or view
    reaches it, a new test of WP-101a that does (beside the v1.1 tests, which stay);
  * no v1.1 script of the TUI reaches a `todo!()` or a panic through a new message, event or
    view.

**WP-101b — Skeleton: routes, commands, TUI plumbing and the server test split** · Tier
**H** · second review · wave 2 · After: WP-101a; beside WP-101c
* Owns: `noted-server/src/app.rs` (the route table, `authorize_api`, `AppState::index_at_head`); in
  `noted-server/src/api.rs`, `require_schema`; in `noted-server/src/pages/`, the moves of §3
  between `{todos,stages,item,layout}.rs` and the handlers that the new routes name;
  `noted-server/tests/todos_workflows.rs` and the files it becomes,
  `tests/{stages,workflows,todos,board}.rs`; `crates/noted/src/{cli,main}.rs`,
  `crates/noted/src/cmd/{label,board}.rs`, and in `cmd/{todo,workflow,items}.rs` the arms of
  the new subcommands and the `--label` flag; `crates/noted/tests/skeleton.rs` (its new
  lines) and the command reference of `README.md`; in `noted-tui/src/app.rs`, `perform` and
  the event loop's local I/O for `Effect::LoadWorkflow`, with its test in
  `noted-tui/tests/architecture.rs`.
* Do:
  * The routes of §7.1 and §10.2 (v1.2) in the route table, each new handler answering
    `layout::not_implemented`. `api::require_schema` with a body that passes every request on
    (adapter, WP-106b), put by `app::router` inside `auth::authorize_api`.
    `AppState::index_at_head` for real: the cache of `index()`, refreshed, with its seq.
  * The moves of §3, each unchanged: the four stage handlers with their form types,
    `StageAnswer` and `stage_controls` from `pages/todos.rs` to `pages/stages.rs`;
    `version_fields` and the body codec (`escape_nuls`, `lf`) to `pages/layout.rs`, with
    `submitted_text(text, escaped)` taken out of `submitted_body` (which stays and calls it).
    `pages::item::show` takes `Query<ShowQuery>` and passes `stage` and its page's `RenderCtx`
    to `stages::stage_controls`, whose new `open` and `ctx` are unused (adapter, WP-113a); the
    comparison page of a refused stage change passes its own `RenderCtx`. On the item page
    give `data-child-items` its stable `id="child-items"` (D38), ready before WP-113a.
  * The split of `tests/todos_workflows.rs` that §11 describes, each test unchanged.
  * The CLI: clap for every command and flag of §6 "v1.2 commands" (`--label`, with `--tag` as
    its alias). Each new command prints `noted: error: not implemented` and exits with 1. Its
    line goes under `NOT_IMPLEMENTED` in `skeleton.rs` and into the command reference of
    `README.md` (the `text` block that `readme_commands.rs` compares with the clap help).
  * `Effect::LoadWorkflow`, answered with `Msg::WorkflowLoaded` through `perform` and through
    the event loop's local I/O by the v1.1 `ops::load_workflow`: real from the start.
* Accept:
  * the three gates pass with `--locked`, on this branch and on its union with WP-101c (the
    orchestrator merges the two and runs them before wave 3); every v1.1 test passes;
  * `cargo test -- --list` shows every test of before under the same name after the split,
    with the same assertions (the binaries differ); the new tests, adapter tests among them,
    are listed and counted separately in the report;
  * every new route answers the not-implemented page, and every v1.1 route, `/api/v1` with
    and without a session included, answers as before with `require_schema` in place;
  * each new command gives the not-implemented error with exit code 1, `--tag` still parses,
    and `readme_commands.rs` passes;
  * the case WP-101b of §11 "TUI": `Effect::LoadWorkflow` answered through `perform` and
    through the event loop with the slug and `Some((workflow, hash))` or `None`.

**WP-101c — Skeleton: scripts, stylesheets, the editor bundle and `store-v12`** · Tier
**H** · second review · wave 2 · After: WP-101a; beside WP-101b
* Owns: `noted-server/assets/app.js` (removed) and `assets/js/{core,board,item}.js` (new);
  `assets/css/{stages,labels,editor,syntax}.css` (new), and in `assets/css/item.css` the stage
  rules it moves out; `assets/editor-glue.js`, `assets/editor.js`, `editor.js.gz` and
  `editor.js.br`; in `noted-server/src/assets.rs` the items of `ASSETS` and the two `concat!`;
  `noted-server/tests/editor_bundle.rs` (new); `tools/web-editor/`; `THIRD_PARTY_NOTICES`;
  `.github/workflows/web-editor.yml`; `tests/fixtures/store-v12/`, its section of
  `tests/fixtures/README.md`, and its paths and counts in `crates/noted-core/tests/fixtures.rs`.
* Do:
  * §10.3 "Scripts": the three script files made from v1.1's `app.js` without changing what
    it does. `core.js` is written in its final form with `window.noted` and is frozen after
    this WP; `item.js` holds `refreshItem` and its helpers (WP-113a's); `board.js` is a stub
    (WP-112's). `/static/app.js` is their `concat!`.
  * The four new stylesheet files, joined into `/static/app.css` in the order of §10.3; the
    v1.1 rules of the stage entries move from `item.css` to `stages.css` unchanged, so that
    each file has one owner later. Stubs name their WP in their first line.
  * The vendored editor (§3, D35): `tools/web-editor/` from `spikes/web-editor/` of branch
    `spike/m9-web` (`c087125`), without its experiments, changed only as §3 and §10.3 say:
    `NotedEditor.mount(textarea, {vim, onSave, onQuit})`, colours as `var(--…)`, the `:`
    commands defined once, `langs.js` with the 18 rows of §5.7 in order (`markdown`, `md`,
    Java from `@codemirror/lang-java`, Lua from the `lua` legacy mode, `cuda`, `cu`, `cuh` as
    aliases of `cpp`; Q11), one line per row as §3 says, and the info-string rule of
    `Lang::from_info` for the Markdown extension's fences; `notices.mjs` from esbuild's
    metafile, `bundled.txt`, and `licenses/two-face/` from the `.crate` of the locked version.
    Then `editor.js` with `.gz` and `.br`, `bundle.sha256`, `THIRD_PARTY_NOTICES`, the
    hash-pin test, `web-editor.yml`, and `Asset::{gzip, br}` with the six `ASSETS`, served
    plain until WP-110c. `editor-glue.js` is a stub (WP-118a's). This needs Node and npm.
  * The fixture `store-v12` exactly as §11 specifies, written by hand in canonical form.
* Accept:
  * the three gates pass with `--locked`, on this branch and on its union with WP-101b;
  * every v1.1 test of the assets passes with the new `ASSETS`, each served plain (no
    `Content-Encoding`) until WP-110c;
  * `tools/web-editor/refresh.sh --check` passes with the Node version of `engines`; the
    hash-pin test passes, with the `langs.js` check against all 18 rows of
    `noted_highlight::LANGUAGES` and the size ceiling of §3 (measured size plus 10 %); the
    report gives the measured size of `editor.js`, `.gz` and `.br`, the number of packages in
    `bundled.txt` and their licences, beside the spike's 971,123 bytes and 36 packages, which
    are a reference only; `bundled.txt` names neither `esbuild` nor an `@esbuild/*` package;
    `GET /static/editor.js` answers 200;
  * each script file passes `node --check` and names no class of the stylesheets; the v1.1
    opt-in browser test passes unchanged in Chromium, its tick in another tab while a detail
    page holds a stage draft included (the call of `reconcile.item` with `saved` false);
  * `fixtures.rs` finds the 14 docs of `store-v12` and the counts that need no v1.2 code
    (docs, items, event logs); `store-basic` and `store-damaged` are unchanged;
  * the report lists every stub file and the WP its first line names.

**WP-102a — Formats and schema 2** · Tier **H** · second review · wave 3 · After: the skeleton
* Owns: `noted-core/src/{item,workflow,config,label,events}.rs`; the schema checks in
  `noted-core/src/store/{mod,blobs}.rs`; in `noted-archive/src/lib.rs` the schema of a blob
  description; in `noted-sync/src/engine.rs` the schema range of `check_info`;
  `noted-sync/tests/transport.rs` (the line §11 names); `noted-core/tests/item_format.rs` and
  the unit tests of its files; the bytes of `store-v12` where they are not canonical (said in
  the report).
* Do: §4.2 (v1.2): `needs`, `rank`, notes of several lines in the three forms of rule 7,
  `normalize`, and `validate` with the classes of §4.2 (the first class only; the readable
  damage is `graph::diagnose`'s). §4.4: ids, `needs` written sorted, `description`, the rules
  that make `Workflow::parse` fail, `instantiate`. §4.5: `[labels.NAME]` with an optional
  colour, `[board]`, `[ui] vim`, `resolve_vim`. §4.6: `EventKind::Labels`. `label.rs` (D27).
  §4.7 and D37: `SCHEMA = 2` and `MIN_SCHEMA` at every use of `SCHEMA` (`store/mod.rs`,
  `store/blobs.rs`, `noted-archive`, `noted-sync/src/engine.rs`), the three `needs_schema_2`
  (on the model's contents; no field records whether a key was present),
  `StoreConfig::new` unchanged (it still writes the schema 1 bytes of v1.1, §4.7),
  `StoreError::Schema` with the message of §4.7 outside the range; the
  blob description stays schema 1; `check_info` accepts `MIN_SCHEMA ..= SCHEMA` (the rest is
  WP-106b's).
* Accept: the case "Formats" of §11 in full, and:
  * every file of `store-v12` is canonical: read and written again, no byte changes;
  * exactly the changes of §11 "What changes in the present tests" that name WP-102a, and no
    other;
  * `store-basic` and `store-damaged` keep their numbers.

**WP-102b — Stage semantics** · Tier **H** · second review · wave 3 · After: the skeleton;
beside WP-102a
* Owns: `noted-core/src/graph.rs` stage semantics only (the layout and link projection are WP-104's),
  `noted-core/src/todo.rs`, `noted-core/tests/graph.rs` (new)
* Do: §4.3 and §5.2 (v1.2), pure functions without a store: `effective_needs`,
  `waiting_for`, `cycle_groups` (the strongly connected parts, without recursion),
  `diagnose` (the readable damage of §4.2), and `check_change(old, new)`, the lock of §4.3:
  it compares the stages by id, refuses only a new forbidden transition, lets old damage pass
  and every repair through, and names the shortest chain that a new need would close.
  `Todo::next_stage` and `is_waiting` on `waiting_for`.
* Accept: the case "Stage semantics" of §11 in full: among others two cycles that share a
  stage, two separate cycles, a duplicated id, each refusal of the lock, each repair step of
  T3, and `cycle_groups` on a chain of 5,000 stages.

**WP-102c — Schema in the store, and the shared write path** · Tier **H** · second review ·
wave 4 · After: WP-102a, WP-102b
* Owns: `noted-core/src/store/{mod,batch}.rs` (the install rules), `noted-core/src/ops.rs` (the
  shared write path), `noted-core/src/ops/schema.rs`, `noted-core/tests/{store,operations}.rs`,
  `noted-core/tests/schema.rs` (new)
* Do: §4.7 in the store: `store::required_schema`, the byte classifier (it also sees an empty
  v1.2 key or table in valid bytes, before empty values are dropped);
  `Store::inconsistent_docs`, the one definition of an inconsistent store (§4.7
  "Consistent"), which doctor, `raise_schema` and
  sync call; `Store::write`, `apply_batch` and
  `install_pull` refuse with `NeedsSchema` and `SchemaDown` (§5.3) before writing and keep
  refusing the first class as before; readable damage never refuses. `ops/schema.rs`:
  `load_config`, `raise_schema` (in the phases of §5.4 "Planning") and the helper `raise`,
  which sets `schema = 2` in the batch's own `noted.toml` entry when there is one. In `ops.rs`, once for every op that
  goes through the shared write path (§5.4 "Rules of the v1.2 ops"): the call of `raise`, the
  stage lock through `graph::check_change`, and one `labels` event for each item whose labels
  changed, so that `set_stage`, `update_item` and `save_edited_item` keep them too.
* Accept: the case "Schema" of §11 in full: the install refusals with nothing written; the
  raise in the same batch, shown through the v1.1 ops and a module test of `raise` on three
  representative batches (no `noted.toml`, a written one, a `Check`), with exact paths and
  bytes and no call of an op of WP-107a … c, whose bodies come a wave later (each proves its
  own first raise), and nothing written when `noted.toml` is stale; `raise_schema` on a
  marker-only and an item-only hand edit of `store-basic`, planned again when the store moved
  and `Stale` after `MAX_PLAN_ATTEMPTS`; the lock for the v1.1 ops; the labels event of
  `update_item` and `save_edited_item` with the exact paths written; a blob description of
  schema 1; and the two changes of present tests that §11 "What changes in the present
  tests" gives WP-102c, each keeping every other assertion: in `noted-core/tests/operations.rs`
  `editor_preserves_whole_draft_and_appends_semantic_events` finds a fifth record, the
  `labels` event, and `normalizing_metadata_preserves_nested_extensions_and_text` finds the
  `state` event second to last and a `labels` event last.

**WP-103 — `noted-highlight`** · Tier **H** · started ahead of the skeleton (merged before
WP-101a) · After: WP-100 at `c98f404`
* Owns: `crates/noted-highlight/` in full, `tests/profile.rs` included; in the root
  `Cargo.toml` the two dependencies of §3 and the eight `opt-level = 3` overrides, and the
  member; their entries in `Cargo.lock` (`noted-highlight` and eleven registry packages); the
  scope table of `DESIGN.md` §5.7 (rows that two-face's grammars need)
* Do: §5.7 in full (D32): the 18 languages and their aliases, fence info strings with the
  Quarto and Pandoc forms (`{python}`, `{.python}`, `.python`, `{julia, echo=false}`),
  `LineState`, `DocState` with fences after a list marker and the `>` count of the opener,
  the `meta.paragraph.list` row of the scope table, a failing fence grammar plain to its
  closing line, `Debug` for `LineState`, `DocState` and `Budget`, the budget and its fallback,
  and `max_line` as the caller passes it (a line over it costs at most `max_line + 1`, is one
  Plain span and leaves the state as it was, except a fence line, which opens or closes its
  fence, in a language only when the language word ends within `max_line`). Nothing panics
  on any input.
* Accept: the case "Highlighting" of §11 in full; no test measures time. The report gives the
  time for 2,000 lines and for 1 MiB in the dev profile, beside the spike's 0.86 s, and the
  times of single long lines that §5.7 `Budget` quotes; it names the position of the
  `meta.paragraph.list` row in the scope table.

**WP-104 — Stage graph layout** · Tier **H** · wave 4 · After: WP-102b
* Owns: `graph::{layout, tracker_links}` and `Layout::position` in `noted-core/src/graph.rs`,
  `noted-core/tests/layout.rs` (new)
* Do: §4.3 (D33, D38): project bounded link data from the supplied index. Layout uses only
  stages (same cycle groups as `cycle_groups`), parent presence and total direct todo children. Return `None` once the
  nodes would pass `GRAPH_MAX_NODES`, decided before any node or bend is allocated (the
  working memory of the count itself is linear in stages and needs); `position` gives
  `None` for an index that is not a stage.
* Accept: the case "Graph layout" of §11 in full, with its proptest: among others two cycles
  sharing a stage, a long edge, T3, and the bound. Check the exact D38 layers and directed
  relation edges at both caps, with empty/independent stages, and the damaged-tree projection.

**WP-105 — Index: board, labels and waiting** · Tier **M** · wave 4 · After: WP-102a, WP-102b
* Owns: `noted-core/src/index/{mod,board,todos}.rs`, `noted-core/tests/index.rs`
* Do: the index items of §5.4 (v1.2): `TodoSummary::{rank, waits_for}`, `current_stage` from
  `next_stage`, and `Index::{board, column_of, labels, labelled}` by D28 and D31: every todo
  on the board, each column's open half by rank and its closed half (done or cancelled) by
  `updated`, newest first, then by id, whatever the ranks (Q9); no caller is promised the
  first place. `Index::apply` keeps them current.
* Accept: the case "Index" of §11 in full: on `store-v12` the board and the label counts of
  §11, ranked open cards before unranked ones and ties by id, the closed half by `updated`
  then id (rows of the same second and one dated in the future), a closed todo that is
  reopened back in the open half at its rank (a cancelled one only when its stages derive
  open), `waits_for` and `current_stage` for
  each todo, and `Index::apply` equal to `Index::build` after every step of a series.

**WP-106a — Merge for schema 2** · Tier **H** · second review · wave 4 · After: WP-102a
* Owns: `noted-core/src/merge/`, `noted-core/tests/merge_{docs,items,laws}.rs`
* Do: §7.3 (v1.2) in `merge/needs.rs` and `merge/config.rs` and the existing modules: `needs`
  as sets, with a cycle that only the merge makes kept (no conflict, nothing parked); stage
  notes by lines like a body; `rank`; labels as the tag set; `noted.toml` by key, with
  `[board] columns` by the list rule and `schema` the higher of two; workflow stages by id,
  with the `*` fallback when the result does not parse. The raw-byte shortcuts of `merge3`
  stay.
* Accept: the case "Merge" of §11 in full: every row of the case table of §7.3 with its exact
  bytes, conflict keys and parked bytes; the columns list in each of its cases; a stage ticked
  on one device while the card is moved on the other merges without a conflict and keeps
  both; the merge laws for readable schema 2 versions.

**WP-106b — Sync for schema 2: transport and admission** · Tier **H** · second review · wave 5
· After: WP-102c, WP-106a
* Owns: `noted-core/src/proto.rs`; `noted-sync/src/{engine,remote,state}.rs` and
  `noted-sync/src/engine/waiting.rs`; `noted-server/src/api.rs`; `noted-sync/tests/sync.rs`;
  `noted-server/tests/sync_api.rs`
* Do: §4.7, §7.1 and §7.2 (v1.2) up to the install. The client sends `SCHEMA_HEADER` with
  every request; `api::require_schema` (the adapter's replacement) answers
  `400 schema_required`; the info route gives `max_schema`. The server's PUT refuses with
  `422 needs_schema` and `422 schema_down` and writes nothing. `check_info` with its three
  checks of `Info`; a push sends `noted.toml` first and a 412 on it ends the round; a pull
  installs `noted.toml` first and runs the preflight of a pulled doc; sync refuses an
  inconsistent local store (`Store::inconsistent_docs` before any transfer) until
  `doctor --fix`; the one retry of a refused pulled doc, with a second refusal attributed by
  evidence (§7.2 "Retry": `Inconsistent { server: true }` only when the server's own
  `noted.toml` does not allow the fetched bytes, else the local store checked again); a dry
  run projects a pulled `noted.toml` and attributes as the real run does. The ops it needs
  for a raise are those of the shared write path (WP-102c), not those of WP-107a … c. It does
  not change `engine/checkpoint.rs`, `clone.rs` or `conflicts.rs` (WP-106c's), nor the arm
  of `engine.rs` where `install_pull` refuses after the checkpoint (it leaves v1.1's error
  return there for WP-106c); a change it needs there is a question for its report.
* Accept: the part of WP-106b in the case "Sync" of §11 in full, among them the config 412
  followed by an item PUT, a request without the header on a raised store, and an idle sync of
  `store-basic` that leaves every synced doc as it was.

**WP-106c — Sync for schema 2: interrupted pull, restore and clone** · Tier **H** · second
review · wave 6 · After: WP-106b
* Owns: `noted-sync/src/{clone,conflicts}.rs`, `noted-sync/src/engine/checkpoint.rs` (it
  does not change hands: WP-106b changes no line of it), in `noted-sync/src/engine.rs` the
  arm where `install_pull` refuses after the checkpoint and the lines of the recovery (after
  WP-106b), `noted-sync/tests/schema.rs` (new)
* Do: §4.7 and §7.2 (v1.2) from the install on: the checkpoints, receipts and parks of a
  raise (a merge refused by the store after its park, detached as §7.2 "A refused install"
  says, with its park kept and listed and never removed by `Checkpoint::cancel`, then
  WP-106b's retry and attribution; the local race of §7.2 "Retry"; a crash before and after
  the adoption of a pulled or pushed `noted.toml`; a recovery whose install the rules refuse,
  which decides as a live refusal does), an interrupted raise that
  finishes on the next run, the two checks of `clone_store` with its staged publish, and
  `restore_conflict`, which gives `SchemaDown` for a parked `noted.toml` of a lower schema,
  keeps the copy and leaves no `restore.json` or `restore.before`.
* Accept: the part of WP-106c in the case "Sync" of §11 in full. The opt-in version matrix
  with v1.1 built from `8816edc` is run once and its result is in the report.

**WP-107a — Ops: stages, needs, texts and workflow stages** · Tier **H** · second review ·
wave 5 · After: WP-102c
* Owns: `noted-core/src/ops/{stages,workflow}.rs`, `noted-core/tests/ops_stages.rs` (new)
* Do: §5.4 (v1.2): `edit_stages` with its new edits (`SetNeeds`, `SetNote`, and `Remove`
  taking the stage out of every `needs`), the rules of `set_stage`, `tick` and `advance` that
  §4.3 changes, `set_resource_note`, and `edit_workflow` with stages addressed by `StageKey`
  (ids given on the first edit of needs).
* Accept: the case WP-107a of §11 "Ops" in full: among others `StageKey::Id` stale when the
  id is gone and `StageKey::Row` stale when the row's stage changed, todos made from the
  template unchanged, and the raise of the first resource note of several lines on a schema 1
  copy of `store-basic` (exact paths and bytes).

**WP-107b — Ops: labels** · Tier **H** · second review · wave 5 · After: WP-102c
* Owns: `noted-core/src/ops/labels.rs`, `noted-core/tests/ops_labels.rs` (new)
* Do: §5.4 (v1.2): `set_labels`; `define_label`, whose colour may be left out or removed;
  `rename_label` and `delete_label` by the rules of "Bulk ops" in the phases of §5.4
  "Planning": the carriers found by a fresh scan whose visitor only collects, the commit in
  one `apply_batch` after it, the config hash the caller showed (`Stale` at once), a new plan
  when the store moved, at most `MAX_PLAN_ATTEMPTS`, one `labels` event per changed item, and
  nothing written by a refused plan. The offline outcomes of §7.3.
* Accept: the case WP-107b of §11 "Ops" in full: among others a rename while another writer
  adds a carrier (found by the next plan), a changed config hash (`Stale`, nothing written),
  the head moving on every plan (`Stale` after `MAX_PLAN_ATTEMPTS`), a rename onto a column
  refused, both offline outcomes, and the raise of the first definition on a schema 1 copy
  of `store-basic` (one `noted.toml`, exact bytes).

**WP-107c — Ops: the board** · Tier **H** · second review · wave 5 · After: WP-102c, WP-105
* Owns: `noted-core/src/ops/board.rs`, `noted-core/tests/ops_board.rs` (new)
* Do: §5.4 (v1.2): `move_card`, which writes the item and, when its labels changed, its event
  log, and nothing else; a move is an intent (card hash, `noted.toml` hash, anchor id) planned
  from the given index and seq, with the head and the neighbours checked in the batch and a
  new plan from the store when the head moved, at most `MAX_PLAN_ATTEMPTS`, also before an
  answer that depends on the index (`NoRank`, `Stale` for the anchor) is returned; each path
  once in the batch; ranks by the gap rule, with `OpError::NoRank` where no rank fits, and
  `Stale` for a changed card, a changed `noted.toml` or an anchor that left the column's open
  half; `Invalid` for an open card anchored to itself; a closed card changes its column
  only (rank kept, slot not used, Q9); neighbours and anchors are open cards; `set_columns`;
  `board_init` by the rules of "Bulk ops".
* Accept: the case WP-107c of §11 "Ops" in full: among others the exact paths written, tied
  ranks with `NoRank`, a drop at the top over a first card ranked `0` (`NoRank` with no
  `before`, nothing written), an anchor that left the column (stale) and one whose text changed (not
  stale), a move from an index behind the head, a `NoRank` of a stale index that the
  current head makes possible, `CardSlot::Rank` restoring a rank
  exactly, a closed card moved with its rank unchanged and no anchor checked, and the raise
  by a move of a card that already needs schema 2 on a schema 1 store (its `noted.toml`
  check made the raise, exact paths and bytes).

**WP-108a — TUI editor core: buffer and history** · Tier **H** · started ahead of the skeleton
(merged before WP-101a) · After: WP-100 at `c98f404`
* Owns: `noted-tui/src/editor/{buffer,history}.rs`; `noted-tui/src/editor/mod.rs` with only
  `pub mod buffer; pub mod history;`; the line `pub mod editor;` in `noted-tui/src/lib.rs`;
  `EDITOR_HISTORY_STEPS` and `EDITOR_HISTORY_BYTES` in `noted-core/src/limits.rs`
* Do: `Buffer` with the line rule of §9 "Bytes kept" (the text split at its break, no
  final-break flag: CR, LF, CR LF, NUL), the public items of §5.6 `editor/buffer.rs`
  (`Pos::advance`, `end`, `clamp`, `is_empty`, `normalize_paste`, clamped and ordered `slice`
  and `replace`, equality without the revision), a `revision` that rises only on a change of
  bytes, and `first_changed` by its rule; `History` of §5.6 with `edit`, `is_open`,
  `can_undo`, `can_redo` and the groups and bounds of §9 "History" within
  `EDITOR_HISTORY_STEPS` and `EDITOR_HISTORY_BYTES`. The grouping is tested through a driver;
  "a movement ends a run" is WP-108c's. No terminal, store or clock.
* Accept: the case WP-108a of §11 "Editor core" in full.

**WP-108b — TUI editor core: motions and text objects** · Tier **M** · started early · After: WP-108a
* Owns: `noted-tui/src/editor/motion.rs` and its original `pub mod motion;` line. WP-101a's
  base took `9fabbb3` while review was open; integrate `f488fb2` and the remaining §11
  counted-`w` and trailing-blank `aw` fixes before merging the skeleton. This is a handoff,
  not another wave-3 implementation.
* Do: `motion`, `range` and `object` of §5.6 for every motion, range and text object of the
  vim table of §9, with counts (a count makes one range), by display width, stepping by
  `Buffer::line` and char boundaries; the empty last line after a final break is a line like
  any other.
* Accept: the case WP-108b of §11 "Editor core" in full, including the inclusive line-pair
  register metadata, three display/resting-position helpers and the §9 motion boundaries.

**WP-108c — TUI editor core: the modal grammar** · Tier **H** · wave 8 · After: WP-108b
* Owns: `noted-tui/src/editor/{mod,vim}.rs`
* Do: `Editor` of §5.6: both key tables of §9 ("Vim keys" and "Without vim"), operators over
  motions and text objects, `.` from a recipe the editor keeps, Visual, search, the `:`
  commands, the register, digits as counts and as text, and the page keys by the `page` that
  `Editor::key` is given. Every change goes through `History::edit` (`1000dd` is one range and
  one `edit`; a linewise put one insertion); without vim the editor ends a run on a movement.
* Accept: the case WP-108c of §11 "Editor core" in full: a table with a row for every entry of
  both key tables, including sticky cells, `$`, the word-end `cw`/`c2w`/`ce` key sequences,
  blocked vertical moves, characterwise
  `de` at EOF and linewise registers from `Range::lines` (not inferred from deletion bytes).

**WP-108d — TUI editor core: highlighting cache** · Tier **H** · wave 3 · After: the skeleton;
WP-103 and WP-108a, both merged ahead of it
* Owns: `noted-tui/src/editor/highlight.rs`
* Do: `HighlightCache` of §5.6 over `DocState`: it works up to the line asked for, keeps the
  unchanged start and end after an edit (one cache per buffer: `first_changed` holds only along
  one buffer's edits), stops where the state meets the stored one, spends
  the budget per line (a line over `max_line` as a completed plain line at a bounded cost; a
  fence line among them still changes the fence state) and checks the deadline between
  lines, so the step bounds the lines begun and a draw highlights at most one line past it.
* Accept: the case WP-108d of §11 "Editor core" in full, the line after a 150 KiB line
  reached and `behind()` false included; no test measures time.

**WP-109a — Command line for v1.2: labels and the board** · Tier **M** · wave 7 · After: the
core (WP-102a … WP-107c but WP-106c)
* Owns: `crates/noted/src/cmd/{label,board,init}.rs`, `crates/noted/tests/v12_labels.rs`
  (new), its lines in `skeleton.rs`, and the lines of the README command reference that its
  changed help forces
* Do: §6 "v1.2 commands" for `label`, `board`, `board init`, `board columns` and `board mv`,
  and the changed `init` (through `ops::board_init`, not `ops::set_columns`, after
  `Store::init`; `board_init` is WP-107c's, merged two waves before), in the two steps that
  §6 "Schema notice" names, `create` and `finish`, so that WP-109b can observe the schema of
  the store `init` created; `main.rs` keeps calling `init`. `--label` with
  `--tag` as its alias is the skeleton's clap and needs no handler change.
* Accept: the part of WP-109a in the case "CLI" of §11 in full: each command on a copy of
  `store-v12` or `store-basic`, with `--json` for `label ls` and `board`; `--tag` and the
  `tags` key of v1.1; `board` with the closed cards of each column under `Closed (N)` and
  `--json` with `open` and `closed`; `board mv --top` over a first card ranked `0` prints the
  `NoRank` message that names the card to move further down; `board init` twice changes
  nothing the second time; `noted init` writes byte for byte the schema 2 `noted.toml` of
  §4.5 (its comment left out, the new store's id in place) through `ops::board_init` on a
  store that `Store::init` made schema 1, and `board init` on a copy of `store-basic` writes
  the same `[board]` and `[labels.*]` tables; a store that `Store::init` makes stays
  schema 1; each command that calls an op passes the hashes (and for
  `board mv` the `seq`) it read once, one test per op; `readme_commands.rs` passes and its
  lines moved to `IMPLEMENTED`.

**WP-109b — Command line for v1.2: stages, workflows and doctor** · Tier **H** · second
review · wave 9 · After: WP-109a
* Owns: `crates/noted/src/cmd/{todo,workflow,doctor,items}.rs`,
  `crates/noted/tests/v12_commands.rs` (new), its lines in `skeleton.rs`, in
  `crates/noted/src/main.rs` the schema notice, and the lines of the README command reference
  that its changed help forces
* Do: §6 "v1.2 commands" for `todo needs`, `todo note`, `workflow stages` and
  `workflow stage`, with the changed `todo ls`, `todo set`, `todo tick`, `show` and `doctor`
  (whose `--fix` raises an inconsistent store with `ops::raise_schema` once, after the scan
  and outside any visitor, keeps the v1.1 repair of a derived `todo.state`, and changes none
  of the new findings, and whose text form names the schema in its first line); the schema
  notice of §6 (Q10) in `main.rs`, by comparing the schema before and after the command
  through the store handle the command opened (`Context::store`, `init`'s `create`), on
  success and on error, with no extra open and no change to an op.
* Accept: the part of WP-109b in the case "CLI" of §11 in full: each command on a copy of
  `store-v12` or `store-basic`, with `--json` for `workflow stages`, `todo ls` and `show`;
  `noted doctor` on `store-v12` reports exactly the four findings of T3 and `--fix` changes
  none of them; `--fix` raises a marker-only and an item-only hand edit and still repairs a
  derived `todo.state`; `doctor`'s first line names the schema before the fix and promises
  nothing about v1.1, and `--json` is unchanged; the schema notice once after a raising
  command (`init`, `label define`, `doctor --fix`), once after a raise followed by an error,
  never after a command that leaves the schema as it was, and no private file written for
  it by `sync --dry-run`; `todo tick` of a waiting stage and
  without `STAGE`; `todo needs` names the chain of a cycle; `readme_commands.rs` passes and
  its lines moved to `IMPLEMENTED`; `crates/noted/tests/local.rs` passes unchanged (§11
  "What changes in the present tests").

**WP-110a — Dashboard frame, helpers and activity** · Tier **H** · wave 6 · After: the core
* Owns: `noted-server/src/pages/{layout,activity}.rs`, `noted-server/assets/css/{base,labels}.css`,
  `noted-server/tests/{frame,activity}.rs` (new). In the other page modules and server tests:
  only the lines that a changed helper or the frame forces.
* Do:
  * the frame of §10.3 (v1.2): "Labels" in the navigation, 1280 px, `/label-colors.css` after
    `/static/app.css`, and `editor-glue.js` where `Layout::editor` is set;
  * the helpers of `layout.rs` (§5.6): `label_pill`, `labels`, `state_words` and `state_badge`,
    `sidebar` by §10.3 "Sidebar", and `editor_field` with the markup of §10.3 "Editor field"
    (its look is WP-118a's). The module comment lists the `data-` hooks of v1.2;
  * `labels.css`: the pill, `--label-edge`, the neutral pill;
  * `activity::timeline` (§10.2 "Activity timeline"), the pills of a `labels` event drawn with
    the definitions it is given.
* Accept: the case WP-110a of §11 "Dashboard" in full: among others the timeline's actor,
  `<time datetime>` and entry link, a removed stage, a stage event beside a state event, and
  one `labels` event under two label definitions;
  the v1.1 server tests pass under the first M9 rule.

**WP-110b — Highlighted Markdown on the server** · Tier **H** · second review · wave 7 ·
After: the core, WP-103
* Owns: `noted-server/src/render.rs`, `noted-server/assets/css/syntax.css`,
  `noted-server/tests/render.rs`; in the page modules other than `pages/{board,todos}.rs`,
  the lines that give a page its one `page_budget()`
* Do: fenced code by `noted-highlight` within the page budget (§5.6 `render.rs`), its language
  from `Lang::from_info` of the whole info string that pulldown-cmark gives, one budget
  for everything a page renders, the ammonia allowlist of §10.3, and `syntax.css` with the
  `--tok-*` tokens and `syn-*` classes of §5.7.
* Accept: the case WP-110b of §11 "Dashboard" in full: among others one budget over body,
  stage notes and resource notes, ammonia dropping any class but `syn-*`, and the contrast
  test of §5.7 for every `--tok-*` in light and dark.

**WP-110c — Precompressed assets and the shot tool** · Tier **M** · second review (of the
bytes served to a signed-in browser: encodings, `Vary`, ETags) · wave 6 · After: the core
* Owns: `noted-server/src/assets.rs` (all but the items of `ASSETS`),
  `noted-server/tests/assets.rs` (new), `noted-server/tests/shots.mjs`
* Do: the encodings of §5.6 `assets.rs` (br, gzip, `Vary`, an ETag per encoding, `q=0`);
  `shots.mjs` on a copy of `store-v12` with the pages of v1.2 (the board, the label pages, T1
  and T3, a stage text page, a workflow) and with `<details>` opened by name, so that the
  page WPs only run it.
* Accept: the case WP-110c of §11 "Dashboard" in full; `shots.mjs` writes the images of the
  v1.2 pages as they are at this point, and the report names them.

**WP-111a — TUI frame: panels, status line and colour** · Tier **H** · wave 6 · After: the core
* Owns: `noted-tui/src/{term,theme}.rs`, in `noted-tui/src/app.rs` the frame (`draw` and the
  layout of the body, the status line),
  `noted-tui/src/widgets/{panel,markdown,archive,progress}.rs`,
  `noted-tui/src/views/{tree,search,sync,help}.rs`,
  `noted-tui/tests/{architecture,tree,search_help,sync}.rs`, `noted-tui/tests/common/`, every
  snapshot under `noted-tui/tests/snapshots/` and `noted-tui/src/snapshots/`; in
  `views/{todos,item,editor,board,workflows}.rs` only the lines that the frame forces; in
  `crates/noted/tests/e2e_scenarios.rs` only the texts of a frame that it waits for.
* Do: §9 (v1.2) "Model", "Frame", "Panels of the views" for Tree, Search, Sync and Help,
  "Rows", "Colour", "Labels" and "Text"; `Theme::{border, border_set, syntax, label}`;
  `widgets::markdown` colours fenced code with `Theme::syntax` while `Shared::budget` lasts.
* Accept: the case WP-111a of §11 "TUI" in full: among others below 60 columns only the
  focused panel, and switching it keeps the selection; all 71 snapshots are looked at and
  listed in the report; every v1.1 `Msg` script passes.

**WP-111b — TUI keys: routing, command section and pick list** · Tier **H** · wave 7 · After:
WP-111a
* Owns: `noted-tui/src/keymap.rs`, in `noted-tui/src/app.rs` the routing of keys and
  `available`, `noted-tui/src/widgets/{command,prompt}.rs`, `offers` and the keys of
  `noted-tui/src/views/{tree,search,sync,help}.rs`, `noted-tui/tests/{architecture,search_help}.rs`,
  and the snapshots `architecture__*`, `search_help__*` and `tree__view_help_*`; in
  `views/{todos,item,editor,board,workflows}.rs` only the lines that the routing forces.
* Do: §9 (v1.2) "Command section", "Prompts" with the pick list, and "Keys (v1.2)":
  `keymap::BINDINGS` is the keys table of §9 (with `T` and `c` in Tree); the routing order;
  `app::available` from each view's `offers`; Help's rows and scrolling; the hint row cut to
  the width.
* Accept: the case WP-111b of §11 "TUI" in full; the three tests of `architecture.rs` that §11
  names keep what they check.

**WP-111c — TUI plumbing: configuration, operations and vim** · Tier **H** · second review
(each request mapped to its op and precondition) · wave 8 · After: WP-111b
* Owns: in `noted-tui/src/app.rs` `Snapshot`, `Shared`, `snapshot` and `mutate`;
  `noted-tui/src/worker.rs`; `crates/noted/src/cmd/tui.rs`; its tests in
  `noted-tui/tests/architecture.rs`; in `views/{todos,item,editor,board,workflows}.rs` only the
  lines that a changed `Shared` forces.
* Do: `Snapshot` and `Shared` carry `noted.toml` and its hash (`ops::load_config`); `mutate`
  sends each new `OpRequest` to its op with the hashes, index and seq that the request carries,
  and never reads a current hash in their place; `Shared::vim` from `TuiOptions`, which
  `noted tui` fills with `config::resolve_vim`; `Shared::timed` true only in `run`.
* Accept: the case WP-111c of §11 "TUI" in full: among others `[ui] vim` local over user over
  default in `noted tui`, and `TuiOptions::default()` with vim off; every v1.1 `Msg` script
  passes.

**WP-112 — Board and todo list** · Tier **H** · second review (`board.js` in the signed-in
origin; move and Undo against other writers) · wave 7 · After: WP-110a, WP-110c
* Owns: `noted-server/src/pages/{board,todos}.rs`, `noted-server/assets/css/board.css`,
  `noted-server/assets/js/board.js`, `noted-server/tests/{board,todos}.rs`
* Do: §10.2 (v1.2) "Board" with the closed half of each column (Q9), Move to, Undo, the
  columns form and the set-up button; the routes `POST /items/{id}/card`, `/board/init` and
  `/board/columns`; the `/todos` part of "Todos, tree, search"; §10.3 "Drag and drop" in
  `js/board.js`, with `data-move-message` and `data-closed`.
* Accept: the case WP-112 of §11 "Dashboard" in full: among others Undo with the redirect's
  hash, GET then a change of the card, the columns or the anchor's column then the POST of
  the old form (409, nothing written), a move then another device's move then Undo (409,
  nothing written, the message without Undo), a `NoRank` drop, a move into an empty column,
  to its top and to its end, the closed half folded with its badges and a closed card moved
  with its rank unchanged; the
  checks of §11 for a new page; `js/board.js` passes `node --check` and names no class of the
  stylesheets. The drag and drop is looked at in Chromium; its browser test is WP-118b's.

**WP-113a — Item page: stages, tracker and stage texts** · Tier **H** · second review · wave 8
· After: WP-104, WP-110a, WP-110b, WP-110c
* Owns: `noted-server/src/pages/{stages,graph}.rs`, `noted-server/assets/css/stages.css`,
  `noted-server/assets/js/item.js`, `noted-server/tests/stages.rs`; in
  `crates/noted/tests/e2e_scenarios.rs` only the lines that read the stage form of the item
  page
* Do: §10.2 (v1.2) the "Stages" section of "Item page" drawn whole by `stage_controls`, with
  the D38 tracker of `pages::graph::tracker` and the navigable list when `layout` gives `None`, its texts
  rendered with the `RenderCtx` it is given (no index or budget of its own); the stage
  routes with the lock's answers; "Stage text and resource note pages" for the stage text,
  with `Layout::editor` and `editor_field`;
  §10.3 "Live stage entries" in `js/item.js`, with the hooks `data-stage-row`,
  `data-stage-summary`, `data-stage-form`, `data-stage-controls` and `data-tracker`.
* Accept: the case WP-113a of §11 "Dashboard" in full: among others the tracker of T1 and T3
  with its nodes as links, a waiting stage refused with "waits for", a reset to `not_started`
  allowed, a cycle refused with its chain; a stage note with a fenced `sh` block saved by the
  plain form, shown again unchanged and drawn highlighted; a body that spends the page's
  budget before a stage's fence, and a `noted:` link in a stage note; a stale text that keeps
  the typed one; a text over the limit refused; the checks of §11 for a new page; `js/item.js` passes
  `node --check` and names no class of the stylesheets. `item.js` handles both calls of
  `reconcile.item` (§10.3): the live update is looked at in Chromium with one stage's options
  open and a typed change, once with another stage ticked in another tab (`saved` false) and
  once in this tab (`saved` true), and the report says how; its browser test is WP-118b's.
  Follow the real child, parent and overflow hrefs and prove no writes as §11 specifies.
  For the 320/390/1280 px Chromium shots, light and dark, move T5 under T1 on the working
  copy and inspect both trackers, including the no-needs child, with stage controls open.

**WP-113b — Item page: sections, sidebar, resources and tree** · Tier **H** · second review
· wave 9 · After: WP-110a, WP-110c
* Owns: `noted-server/src/pages/{item,tree}.rs`, `noted-server/assets/css/{item,tree}.css`,
  `noted-server/tests/tree_items.rs`
* Do: §10.2 (v1.2) "Item page" except its Stages section (which it places by calling
  `stages::stage_controls` with the page's one `RenderCtx`, after the body and before the
  resource notes), with the sidebar and the activity timeline (given the page's label
  definitions); retain `id="child-items"` on `data-child-items`; the resource cards
  and "Stage text and resource note pages" for the resource note; the `/tree` part of "Todos,
  tree, search"; `Layout::editor` and `editor_field` on the item's edit and new forms and on
  the resource note page.
* Accept: the case WP-113b of §11 "Dashboard" in full: among others a resource card with its
  rendered note, its host, its archive state and a local `/blobs/{sha256}` link on a copy of
  `store-basic`; a title-only save that keeps CR LF, a lone CR and NUL; the checks of §11 for
  a new page. Its shots include the sidebar at 900 and 1200 px with Move, Add label and
  Delete open.

**WP-114 — Label, workflow and search pages** · Tier **H** · second review (bulk label
confirmations, workflow stage targets, the generated `/label-colors.css`) · wave 8 · After:
WP-110a, WP-110c
* Owns: `noted-server/src/pages/{labels,workflows,search}.rs`,
  `noted-server/assets/css/pages.css`, `noted-server/tests/{workflows,search}.rs`,
  `noted-server/tests/labels.rs` (new)
* Do: §10.2 (v1.2) "Label pages" with their routes, `/label-colors.css` and
  `POST /items/{id}/labels`; "Workflows" with `stage_id` and `POST /workflows/{slug}/stages`,
  each description an editor field without a preview; pills in search hits.
* Accept: the case WP-114 of §11 "Dashboard" in full: among others `/labels/NAME` 200 for a
  column label that nothing carries, rename and delete with their counts and a stale form
  that writes nothing (409 only for a stale marker or exhausted plans, the submitted input
  kept), a carrier added during a rename taken by the op's next plan and redirected, a
  rename onto a column refused, a neutral rule for a label without a
  colour, an id-less workflow row that keeps its draft on a 409; the checks of §11 for a new
  page; the v1.1 tests pass under the first M9 rule.

**WP-115 — TUI Item view: graph, needs and texts** · Tier **M** · wave 9 · After: WP-104,
WP-111c
* Owns: `noted-tui/src/views/item.rs`, `noted-tui/src/widgets/graph.rs`,
  `noted-tui/tests/item.rs`, and the snapshots `item__*` and `tree__view_item_*`
* Do: §9 "Panels of the views" for Item, and "Item (v1.2)": graph or list with selectable D38
  targets from `Shared::index`. Keep link target ids in private Item state, open via existing
  `Msg::OpenItem`; overflow focuses Children locally. Needs by a
  pick list, the stage and resource panels, and the view's `offers`.
* Accept: the case WP-115 of §11 "TUI" in full: among others T1 Okta's note with its `sh`
  block coloured, and a table over every entry of the command section; every v1.1 script of
  the view passes; the data-path check (M9) for `edit_stages(SetNeeds)`, the stage and
  resource text requests and the stage status changes. Drive Enter both ways and on overflow
  with no writes; inspect the linked-item frames at all three sizes, plain, colour and ASCII.

**WP-116a — TUI editor view: widget and preview** · Tier **H** · second review · wave 10 ·
After: WP-108c, WP-108d, WP-111c
* Owns: `noted-tui/src/views/editor.rs`, `noted-tui/src/widgets/editor.rs`,
  `noted-tui/tests/editor.rs` and the snapshots `editor__*`; in `noted-tui/src/app.rs` only
  `State::animating` and `Msg::RefreshEditorPreview`
* Do: §9 "Editor" on the core of WP-108a … WP-108d for the body, the one target of v1.1: the
  view drives `Editor` in place of the `TextArea`; wrapping, drawing and placing the cursor
  by the motions' per-character display cells (§9, §11); the status line,
  vim from `Shared::vim`, highlighting from `HighlightCache` within `step_budget`, the preview
  of §9 "Preview" (split from 100 columns, `F2`, cached off `update`), and the rules of v1.1
  that stay. Afterwards no source of `noted-tui` uses `ratatui-textarea`; the manifests keep
  it for WP-116b.
* Accept: the part of WP-116a in the case "TUI" of §11 in full: among others the preview open
  by default at 100 columns and following the text after a pause, never an older revision;
  tokens coloured while typing, plain past the step budget, a nested fence as `DocState`
  reads it. The report says how a body of 2,000 lines felt to edit and save in a real
  terminal in the dev profile.

**WP-116b — TUI editor view: targets, saves, retries and the dependency removal** · Tier **H** ·
second review · wave 11 · After: WP-116a; the last WP that changes `noted-tui`'s manifest
* Owns: `noted-tui/src/views/editor.rs`, `noted-tui/tests/editor.rs` (after WP-116a); in
  `noted-tui/src/app.rs` only `Msg::OpenText`. It removes `ratatui-textarea` from
  `noted-tui/Cargo.toml`, `[workspace.dependencies]`, `Cargo.lock` and the dependency table of
  `DESIGN.md` §3.
* Do: every `TextTarget` of §9 "Editor" with its saving rules: the op and the hash it was
  opened with, a stale save found again by `Id` or kept for a `Row`, a gone stage or template
  that keeps the text, a reply that marks saved only the text it carried; unsaved means
  `text()` differs from the bytes loaded or last saved; a new `HighlightCache` whenever the
  editor loads another text. Last, the dependency removal.
* Accept: the part of WP-116b in the case "TUI" of §11 in full: among others T1 Okta's note
  with an added `sh` block saved and drawn coloured in Item; `cargo tree -i ratatui-textarea`
  finds nothing, the lockfile loses exactly that package, and `cargo +1.88 build --workspace
  --locked` passes.

**WP-117a — TUI Board and Todos views** · Tier **M** · wave 9 · After: WP-111c
* Owns: `noted-tui/src/views/{board,todos}.rs`, `noted-tui/tests/todos.rs`,
  `noted-tui/tests/board.rs` (new), and the snapshots `board__*`, `todos__*` and
  `tree__view_todos_*`
* Do: §9 "Board (v1.2)" with its closed halves behind `z` (Q9), and the Todos panel with its
  keys (`#`, `c`); the views' `offers`.
* Accept: the case WP-117a of §11 "TUI" in full, with snapshots at 120×40, 80×24 and 40×12,
  coloured, plain and ASCII; every v1.1 script of Todos passes; the data-path check (M9) for
  `MoveCard` (observed index, `seq`, card hash and `config`), its Undo, `BoardInit`,
  `SetColumns` and `DefineLabel`, and the Todos requests.

**WP-117b — TUI Workflows view** · Tier **M** · wave 10 · After: WP-111c
* Owns: `noted-tui/src/views/workflows.rs`, `noted-tui/tests/workflows.rs` (new), and the
  snapshots `workflows__*`
* Do: §9 "Workflows (v1.2)": the templates, their stages, `EditWorkflow` with `StageKey`, the
  reload after a saved edit, and the view's `offers`.
* Accept: the case WP-117b of §11 "TUI" in full: among others the template loaded again after
  a saved edit and showing the file's stages, and a stale edit of a `Row` stage that keeps the
  draft and is not retried; snapshots at the three sizes, coloured, plain and ASCII; the
  data-path check (M9) for `EditWorkflow` (the workflow hash it showed, each `StageKey` from
  that version), `Remove` asking first.

**WP-118a — Browser editor and live preview** · Tier **H** · second review · wave 10 · After:
WP-110b, WP-113a, WP-113b, WP-114
* Owns: `noted-server/assets/editor-glue.js`, `noted-server/assets/css/editor.css`,
  `noted-server/src/pages/preview.rs`, `noted-server/tests/preview.rs` (new); in
  `pages/layout.rs` the lines of `editor_field`. When the bundle must change, also
  `tools/web-editor/`, the `editor.js*` assets, `bundle.sha256` and `THIRD_PARTY_NOTICES`.
* Do: §10.3 "Editor field" (its look) and "Editor (D35)": defaults and switches, mount, look,
  keys with the whole-form `:q` and one definition of the `:` commands, several editors, the
  live preview, the bytes; `POST /preview` of §10.2.
* Accept: the case WP-118a of §11 "Dashboard" in full; `editor-glue.js` passes `node --check`
  and names no class of the stylesheets; the hash-pin test and, when the bundle changed,
  `refresh.sh --check` pass. The editor is looked at in Chromium with vim on and off and with
  touch emulation; its browser test is WP-118b's.

**WP-118b — The browser test of M9** · Tier **H** · wave 11 · After: WP-112, WP-118a
* Owns: `noted-server/tests/{browser.rs,browser.mjs}`
* Do: §11 "Browser" in full, on a copy of `store-v12` (and of `store-basic` for the blob).
* Accept: the opt-in browser test passes in Chromium at 320, 390, 768 and 1280 px, light and
  dark, with touch emulation on and off, with every item of §11 "Browser" (the report says
  that Firefox and Safari were not run; Q13), among them:
  * the v1.1 checks, with the advance form moved to "Move to" and `/todos`;
  * the sidebar at 900 and 1200 px with its controls open, and a 390 px shot of it;
  * the editor: text stored as typed; the three switches and their remembered choice; a
    bundle that fails to load leaves an editable textarea; `:w`, `:wq`, `:x`, `:q` refused
    on a changed title and on a 409 page, `:q!`; `Esc` kept from the page; two description
    fields of one workflow form that share its Save and its `:q` decision; the preview of a
    stage note that holds a NUL;
  * the live preview: a request when the page opens and after typing, none with the preview
    off, a late answer dropped, scroll in proportion, the plain Preview button without
    JavaScript;
  * the token colours of the editor equal to those of the rendered preview, light and dark;
  * a card dragged across columns and within its column, still there after a reload, and
    Undo;
  * the item page: one stage's options left open with a typed change while another stage is
    ticked elsewhere (the tracker and summary follow, the open form keeps its text and gets
    its 409); tracker stage, child, parent and overflow destinations work without JavaScript;
    refresh the tracker after a neighbour changes without disturbing a protected stage form;
  * a resource card with its rendered note and a working local archive link.
  The report says that Safari and Firefox were not run (Q13).

**WP-119 — Review of the v1.2 data path** · Tier **H** · second model · wave 12 · After:
WP-106c, WP-109b, WP-115, WP-116b, WP-117a, WP-117b, WP-118b (all of sync and every front
end, because forms and keys reach the ops too)
* Owns: `docs/review/m9-data.md` (findings only; no code changes)
* Do: one independent run in the form of WP-60 (a), over formats, merge, ops, sync and the
  CLI, against D27–D31, D37, §4, §7.2 and §7.3:
  * the canonical form of every new key, and reading never failing on readable damage;
  * the schema rules wherever a doc is installed, and the raise in one batch;
  * a v1.1 binary built from `8816edc` on a schema 2 store stops with its message and writes
    nothing; a v1.1 client with a v1.2 server and a v1.2 client with a v1.1 server;
  * what a v1.1 process left running can do to a schema 2 store, against §4.7, the overwrite
    of a schema 2 `noted.toml` or of a workflow with ids by valid v1.1 bytes through a
    retained v1.1 server's PUT included (§4.7 says it is possible and is a loss);
  * the merge laws on schema 2, and the merge-made cycle;
  * no op, form, key or command gets past the stage lock or writes labels without an event;
  * the bulk ops and the board moves against interleaved writers;
  * measured in a release build, the one timing of this review: typing in the TUI editor in a
    paragraph line of 4 KiB of Markdown (the time of one draw, which `HIGHLIGHT_STEP_TIME`
    does not bound, DESIGN.md §5.6 `HighlightCache`); the report gives the times and whether
    a draw is late enough to notice.
* Accept: the findings file exists; every finding can be reproduced from its text.

**WP-120 — Front-end review** · Tier **H** · second model · wave 12 · After: as WP-119; beside
WP-119
* Owns: `docs/review/ui-3.md` (findings only; no code changes)
* Do: one independent run in the form of WP-88:
  * both front ends against R11–R18, D23 (v1.2), D27, D28, D32–D36, D38 and the v1.2 parts of §9
    and §10, in Chromium at phone and desktop width (Firefox and Safari are the owner's
    check, Q13), and in a real terminal at
    120×40, 80×24 and 40×12 with and without colour;
  * each of R11–R18 marked met or not, with the evidence;
  * what M9 could have broken: the stale-save paths, use without JavaScript, the byte rules,
    the laptop and phone scenario of §11, and the keys of v1.1;
  * the command section in every view with the focus on each panel.
* Accept: the findings file exists; every finding can be reproduced from its text.

**WP-121 — Fix wave** · Tier **M**, **H** for a finding in the data path · wave 13 · After:
WP-119, WP-120
* Owns: whatever a finding names. The orchestrator splits the wave by files into WP-121a, …,
  runs the check of §3 on their files, and runs at most four at once.
* Do: one change per finding with a regression test, as in WP-61. Each WP-121x gets its tier
  and its second review by the rule of M9 above (the data path, authentication, what a
  signed-in browser runs, a request's op and precondition), and its size is estimated again
  when it is cut. Last, a closure check by a run that authored no fix, as WP-89e, written to
  `docs/review/m9-closure.md` (a path reserved for it at dispatch): every finding is closed or
  deferred, and the three gates pass on the merged result.
* Accept: every finding is closed, or deferred with a reason; the closure check says so.

**WP-122 — README and fixture notes** · Tier **L** · wave 14 · After: WP-121
* Owns: `README.md`, `tests/fixtures/README.md`
* Do: bring the README up to v1.2:
  * labels and the board, including `noted board init` for an existing store;
  * stage needs and stage texts;
  * both editors and their vim keys: `[ui] vim` (on by default in `noted tui`), the
    browser's three switches;
  * a section "Upgrading from v1.1" (Q10, DESIGN.md §4.7), in these steps: update noted on
    the server and restart it; update noted on every device and close any v1.1 TUI; sync each
    device once; then use the new features, starting with `noted board init`. It says why
    (a v1.1 binary stops on a schema 2 store, and a v1.1 process left running can lose the
    new content), that `noted doctor` names the store's schema in its first line, that the
    command that raises a store says so once, and that v1.1 refuses `[ui] vim` in its
    configuration files;
  * `noted doctor --fix` for a store that got schema 2 content by hand;
  * a body edited in the browser is stored with LF line breaks, and a save that does not
    touch the body keeps it as it is;
  * how to refresh the vendored bundle (`tools/web-editor/refresh.sh`, Node);
  * the state of the owner's Safari and Firefox check (Q13).
  Check the fixtures README against the fixtures as they are.
* Accept: the README tests pass; every command that the README names is in the clap help,
  and every key it names is in the key tables of §9 and is reached by a test of WP-108c,
  WP-111b or the view WPs.

### M10 — desktop-first front ends (v1.3)

The reason is the owner's feedback of 2026-12-18 (`docs/work/ui-feedback-1.md`: items 1 … 7.1 and
the big terminal). The design, with a wireframe, the controls and the hooks of every page and
view, is `docs/work/ui-rework-1.md`: **read it first**. The contract is D39–D42 and the parts of
§3, §5.4, §9, §10, §11 and §12 marked "v1.3" or "**Changed (v1.3)**". The rules of §2 hold, and
these hold for every WP of this milestone:

* **Desktop first.** What is built and looked at first is the browser at 1280 and 1920 px and the
  terminal at 160×45 and 120×40. The phone layout (under 900 px) and the small terminal (under
  120 columns or 28 rows) must keep working: every action stays reachable, nothing is lost,
  nothing overlaps. They are polished later, with the owner, and no WP of M10 spends time on
  their look. The compact rules are the ones outside any media query (D39); a WP does not
  change them except where its entry says so.
* **Behaviour changes only as the contract says.** `DESIGN.md` §11 "Changed (v1.3)" lists every
  test that changes, with the WP that changes it. Each WP makes the changes that name it; any
  other change to a test is a question for the report. A changed assertion is replaced by one
  that checks what the contract now says, and the report names the old and the new invariant.
* **What stays.** A stale save keeps the typed text (409 and 422 draw the form again with
  `data-unsaved`); every write carries the version its author saw: an item's `hash` for every
  value that is edited, for a create that the path is absent, the `config` hash for a column
  edit, the observed index, `seq` and `config` hash for a card move, the workflow's `hash` for a
  workflow save; front ends change the store only through `noted_core::ops` and none is added
  (but see "Resources and files" below: WP-145 and WP-146 add the ops of D44); every action
  works without JavaScript; the CSP (no inline script or style); no new dependency (but
  `multer`, below), no Node in a build, the CodeMirror bundle is not rebuilt; keys and focus are
  routed as §9 says; the byte rules of the body codec travel with every field that moves
  beside the text; file formats, schema and sync are untouched (but the key `file`, below);
  §4.7 and "Vim and input" of §10.3 are not edited (but the bullets "File resources" that
  WP-144 wrote in §4.7).
* **What is unfrozen, and only this** (the lists are `DESIGN.md` D40 and D41): three routes and
  four redirects; one public query in the core (`ItemFilter`, `Index::items`); the modules
  `pages/{dag,items,item_edit}.rs`, `index/items.rs` and `views/items.rs`; the files
  `css/{items,workflows}.css` and `js/{ui,items,dag}.js` and their lines in `ASSETS`;
  `pages::layout::Tab` and the new helpers of `layout.rs`; the TUI's `ViewId` (`Items` replaces
  `Tree`, `Todos`, `Search`), `SizeClass` and `OpRequest::RenameLabel`; the hooks that D41
  lists as new, changed or gone; and the ownership of the shared files below (the full list is
  `DESIGN.md` §3 "what M10 unfreezes"). Every
  other declaration, dependency, `Cargo.toml` and `Cargo.lock` stays frozen, as does
  `js/core.js` and `window.noted`. WP-131 and WP-132 make the declarations; a later WP that
  finds one wrong stops and reports it.
* **Resources and files** (D43 to D45; WP-135b, WP-145 to WP-148): **the one feature that lifts four of
  the rules above.** The owner asked (`docs/work/ui-feedback-1.md`, "Added later the same day:
  resources") for add, edit and delete of resources in both front ends and for a file (a PDF,
  slides) as a resource, and that the two front ends have the same features as a rule (D43,
  the parity table of `ui-rework-1.md` §10). For this feature, and only for what `DESIGN.md` §3
  "Changed (v1.3): what D43 to D45 lift" lists, *no new op* (`edit_resource`, `seal_file`,
  `import_file`, `attach_file`, `clean_file_name`, `media_type_for`), *formats untouched* (the
  key `file` of §4.2, three constants of `limits`) and *no new dependency* (`axum`'s feature
  `multipart`, which adds `multer` and the crates of its tree that `Cargo.lock` lacks (today `spin`); Q27) and *§4.7 is not edited* (the bullets
  "File resources" in it are WP-144's; no other line of §4.7 changes) do not hold. A package that finds it
  needs more than the list stops and reports it. Everything else of "What stays" holds: one
  version on every write, 409 and 422 draw the form again with the typed text, every action
  works without JavaScript, the CSP, every bound from `limits`, scripts find markup by hooks.
  **Where it rides.** Link parity in the browser (edit and delete a link, and *Add link* as a
  pop-over) is a package of its own, **WP-135b**, which runs in wave 3 after WP-135 and owns only
  the Resources lines of the item page; WP-135 itself keeps the panel's v1.2 actions and leaves
  room in each row for the buttons. In the TUI it is a part of WP-140, which owns the files. The
  file artefacts are packages of their own that run after them (WP-147 web, WP-148 TUI and CLI);
  WP-145 and WP-146 are the core. **Batch 1 and its preview do not wait for any of it.**
  **Lines in files that WP-131 froze:** WP-135b adds two route lines to `page_routes` in
  `noted-server/src/app.rs` (`edit_resource`, `delete_resource`) and WP-147 one (`attach_file`)
  with `pub mod files;` in `lib.rs` and the import in `app.rs`, each in the first commit of the
  package and after WP-131 is merged; nothing else of those files. **Fixtures:** none changes; a test that needs a file resource
  makes it with `ops::attach_file` on a copy of `store-v12` or `store-basic` (`DESIGN.md` §11
  "Resources and files"). **Tests that read `DESIGN.md`:** §4.2 has a third example block (a
  file resource); `item_format.rs` and `config.rs` find the two blocks and the seven TOML
  blocks they read by their marker lines, which D44 did not touch, and WP-146 adds the third
  comparison.
* **Shared files have one owner at a time** (the table below). A WP changes a file it does not
  own only where its entry says "the lines that …"; WP-131 alone edits the route table, the
  module lists and `ASSETS`, but for the lines that "Resources and files" above names.
* **Look at it.** A WP that changes a page runs `noted-server/tests/shots.mjs` on a copy of
  `tests/fixtures/store-v12/` at 1280 and 1920 px, light and dark, with the page's pop-overs
  and drawers open, then at 390 px light only to see that it still works; it looks at every
  image and names the files. A WP that changes a frame looks at the snapshots as rendered and
  runs its views in a real terminal at 160×45 and 120×40 with colour, then with `NO_COLOR` and
  `ui.ascii`, then at 80×24 only to see that it still works. A step that could not be run is
  named. The report says that Safari and Firefox were not run (Q13).
* **Report.** As in M9: every changed test and snapshot with reason and invariant, every
  environment skipped, and for a page the browser it was looked at in.

**Order.** At most four WPs run at once and those of one wave own disjoint files (the
orchestrator checks it as for M9). The TUI line runs beside the web line.

```
web   WP-131 → WP-133 | WP-134 | WP-135 → WP-137 | WP-138 | WP-139 → WP-142
core  WP-132 (beside WP-131) → WP-138, WP-136
tui   WP-132 → WP-136 → WP-140 → WP-141
res   WP-145 → WP-146
      WP-135 + WP-145 → WP-135b → WP-147 (also After WP-146) → WP-142
      WP-140 + WP-146 → WP-148 → WP-143
last  WP-138 + WP-139 + WP-148 → WP-143
waves 1. WP-131 | WP-132 (WP-136 may start when WP-132 is merged, beside WP-131)
      2. WP-133 | WP-134 | WP-135 | WP-136
         | WP-145, then WP-146 (the free slot; WP-145 first and alone, it is two hours)
      3. WP-137 | WP-138 | WP-139 | WP-140 | WP-135b | WP-147 (the last two in the first slots that free)
      4. WP-141 | WP-142 | WP-143 | WP-148
```

WP-145 and WP-146 own files that no other package of M10 owns (WP-132 owns `index/` and one line
of `lib.rs`). WP-144 was written after wave 1 was merged, so they run beside wave 2 in the one
slot that it leaves free: WP-145 first and alone, WP-146 when WP-145 is merged (both change
`ops.rs`, so never together). WP-145 is merged before WP-135b and WP-140 start; WP-146 (9 hours
after WP-145's 2, against WP-135's 8) may run about 3 hours into wave 3, and only WP-147 and
WP-148 wait for it. WP-135b and WP-147 are the fifth and sixth packages of wave 3: the
orchestrator starts each in the first slot that frees. WP-135b owns only the Resources lines of
`item.rs`, `item.css` and `item_page.rs`, after WP-135 is merged, and is small; WP-147 starts when
WP-135b and WP-146 are merged (it adds the file card to the same lines), and is merged before
WP-142 starts. WP-148 starts when WP-140 and WP-146 are merged; WP-143 starts when WP-148 is
merged (the README's commands block).

Batches the owner sees: **batch 1** = waves 1 and 2 (the new frame, the Board with in-place
columns and the small Undo, the item page with its side column and curved connectors, the TUI's
Items view); **batch 2** = wave 3 (the editor page, Items in the browser, the workflow editor,
the TUI Board and Item); **batch 3** = wave 4 (the TUI workflow editor, Sync and Help, the
browser suite green again, the other pages and the README).
The resources feature has no batch of its own: **batch 1** shows the Resources panel as it is
(WP-135 keeps its v1.2 actions); **batch 2** brings add, edit and delete of a link in the browser
(WP-135b), the same keys in the TUI (WP-140) and attaching, opening and downloading a file in the
browser (WP-147); **batch 3** brings files in the TUI and the CLI (WP-148). The core packages
WP-145 and WP-146 are not seen by the owner.

**Shared files and who owns them, in order**

| File | Owners in order |
|---|---|
| `noted-server/src/{lib,app,assets}.rs` | WP-131 alone, except the lines named under "Resources and files" above (WP-135b: two routes; WP-147: one route, one module, one import) |
| `pages/layout.rs`, `assets/css/base.css`, `js/ui.js` | WP-131; then only WP-137 (the `editor_field` tabs, UI3-4) and WP-143 (what the shots of the last wave show) |
| `pages/item.rs` (1,692 lines), `tests/tree_items.rs` (1,516 lines) | WP-131 splits each by a pure move (no line of behaviour changes; the tests into `items_tree.rs`, `item_page.rs` and `item_edit.rs`, by the page each case draws, with `copy` and `document` shared through `tests/dashboard_forms/`; `save_edit` moves **whole**, with its `intent=due` and `intent=attributes` branches and the redraw they use, so `item.rs` keeps no write of the edit form) → WP-135 (`item.rs`, `item_page.rs`; the Resources panel keeps its v1.2 actions and each row an action area) → WP-135b (only the lines of the Resources panel: the link card's buttons, the pop-overs *Add link*, *Edit* and *Delete*, the handlers `edit_resource` and `delete_resource`, and their cases) → WP-147 (only the lines of the Resources panel that draw a file card and the Attach pop-over, and their cases) |
| `pages/item_edit.rs`, `tests/item_edit.rs` | WP-131 (receives the edit, create and save code and its cases, a pure move) → **WP-135 in wave 2, only** the lines of the `intent=due` and `intent=attributes` branches of `save_edit`, the redraw they use (the item page with that row's panel open) and their cases → WP-137 (the files) |
| `pages/{stages,graph}.rs`, `css/{item,stages}.css`, `js/item.js` | WP-133 (`graph.rs`, `dag.rs`) → WP-135 → WP-135b (`item.css` only: the rules of the link card's buttons and pop-overs; no script) → WP-138 (one line of `item.js`: the name of the live region) → WP-147 (`item.css` only: the rules of the file card and its pop-over; no script) |
| `pages/board.rs`, `css/board.css`, `js/board.js`, `tests/board.rs` | WP-134 |
| `pages/{tree,todos,search,items}.rs`, `css/{tree,items}.css`, `js/items.js`, `tests/{items_tree,todos,search}.rs` | WP-138 |
| `pages/workflows.rs`, `css/workflows.css`, `js/dag.js`, `tests/workflows.rs` | WP-139 |
| `css/editor.css`, `editor-glue.js`, `pages/preview.rs`, `tests/preview.rs` | WP-137 |
| `pages/{labels,sync,login,blobs}.rs`, `css/{pages,labels}.css`, `tests/{labels,sync_page}.rs` | WP-135 in wave 2, only in `labels.rs` the lines of `LabelsForm` and `set_labels` (the fields `label`, `was`, `new`; the 409 and 422 page with the Labels panel open) and in `tests/labels.rs` the cases of `POST /items/{id}/labels` → WP-147 in wave 3, only in `blobs.rs` the lines of the name header and of the types that are shown (`DESIGN.md` §5.6, §8 "Files") and in `tests/blobs.rs` the three cases that §11 names → WP-143 |
| `tests/browser.mjs`, `tests/shots.mjs`, `tests/browser.rs` | WP-142 alone; others only report which cells they expect to change |
| `tests/{frame,server_security}.rs` | WP-131 (the navigation, the new routes) → WP-135b (the two resource routes) → WP-138 (the lines that request `/tree`, `/todos` or `/search`) → WP-147 (the file route) → WP-142 (the cross-page lines of the browser suite) |
| `tests/{stages,board,labels,sync_page}.rs` | their page's WP (WP-135, WP-134, WP-135 then WP-143, WP-143); WP-138 only the lines that request `/tree`, `/todos` or `/search` |
| `tests/dashboard_forms/mod.rs` | WP-131 (`copy`, `document`) → WP-138 (only the line that requests `/tree`, `/todos` or `/search`: `chapter()` GETs `/todos?view=all&q=chapter` and becomes `/items?kind=todo&state=all&q=chapter`; `workflows.rs` uses it) → WP-142 |
| `noted-core/src/index/{items,mod}.rs` | WP-132 |
| `noted-tui/src/{app,theme,keymap}.rs`, `tests/architecture.rs` | WP-136 → WP-140 (its keys, and the lines of `OpRequest::EditResource` and of the link keys `a`, `r`, `d`, `e` of the Resources panel) → WP-141 (its keys) → WP-148 (the lines of `OpRequest::AttachFile`, `Effect::OpenFile` and the keys `f`, `O`, `s` of the Resources panel) |
| `noted-tui/src/worker.rs`, `tests/common/` | WP-136 (the lines that name `ViewId::Tree`, `Todos`, `Search`) → WP-140 (the arm of `EditResource`) → WP-148 (`Job::{AttachFile, OpenFile}` and the arms of `AttachFile`) |
| `noted-tui/src/views/{tree,todos,search,items}.rs` | WP-136 |
| `noted-tui/src/views/{board,item}.rs`, `widgets/graph.rs` | WP-140 → WP-141 (`graph.rs` only) and WP-148 (`item.rs` only: the lines of the Resources panel for files) |
| `noted-tui/src/views/{workflows,sync,help}.rs` | WP-141 |
| TUI snapshots | WP-136: `tree_*`, `todos_*`, `search_help_search*`, `architecture_*` (new `items_*`); WP-140: `board_*`, `item_*`; WP-141: `workflows_*`, `sync_*`, `search_help_help*`; WP-148: new `item_files_*` |
| `noted-core/src/ops.rs` | WP-145 (`ResourcePatch`, `edit_resource`, their re-export is the module's own `pub`) → WP-146 (the line that declares `ops/files.rs` and re-exports it, the field `file` in `add_resource`, the refusal of a file in `set_archive` and of a `url` for a file in `edit_resource`) |
| `noted-core/tests/resources.rs` | WP-145 alone |
| `noted-core/src/{item,limits}.rs`, `store/mod.rs`, `merge/item.rs`, `ops/files.rs`, `ops/labels.rs`, `tests/{item_format,files,merge_items,schema}.rs`, `noted-sync/src/engine.rs`, `noted-sync/tests/{files,schema,sync}.rs` | WP-146 alone (`labels.rs` and `sync.rs` only the one test literal that builds a `Resource`; `store/mod.rs` only the classifier of `required_schema`; `engine.rs` only the lines that collect a push's blobs; WP-132 owns `index/` and one line of `lib.rs`, nothing here) |
| `noted-server/src/{pages/files.rs,auth.rs}`, `Cargo.toml` (the `axum` line), `Cargo.lock`, `tests/files.rs` | WP-147 alone |
| `crates/noted/src/{cli.rs,cmd/items.rs,cmd/doctor.rs,cmd/archive.rs}`, `tests/files_commands.rs` | WP-148 alone (`archive.rs`: skip a file resource) |
| `README.md` | WP-148 (only the commands block that `readme_commands.rs` compares, for `attach` and `unlink`) → WP-143 (everything else; it starts after WP-148 is merged) |

**WP-131 — Shell, common look and the new declarations** · Tier **H** · second review (the
frame of every signed-in page; scripts in the signed-in origin) · wave 1 · After: M9 merged
* Owns: `noted-server/src/{lib,app,assets}.rs`; `pages/{layout,item,item_edit,dag,items}.rs`
  (the last two as stubs); `assets/css/{base,items,workflows}.css` (the last two as stubs);
  `assets/js/{ui,items,dag}.js` (`ui.js` real, the others stubs); `tests/{frame,assets}.rs`,
  `tests/ui_parts.rs` (new), and `tests/{tree_items,items_tree,item_page,item_edit}.rs` (the split). In the other page modules and tests: only the lines that a
  changed helper or the frame forces.
* Do:
  * **First commit, the declarations** (it says what it freezes): the modules, the files in
    `ASSETS` and the two `concat!` (`app.css`: base, board, item, stages, tree, items,
    workflows, pages, labels, editor, syntax; `app.js`: core, ui, board, item, items, dag);
    the routes `GET /items` (a v1.1 adapter: it redirects to `/tree` until WP-138),
    `GET /items/{id}/peek` and `POST /workflows/{slug}/preview` (adapters answering 404 and 501 until
    WP-138 and WP-139); the redirects of D40 stay with their owners. `item.rs` is split by a
    **pure move**: the edit form, the editor, the create page and `save_edit` (whole, with its
    `intent=due` and `intent=attributes` branches and their redraw) move to `item_edit.rs`
    unchanged, and `tests/tree_items.rs` is split the same way (every test still runs and passes,
    with its name). WP-135 changes the due and attributes lines in `item_edit.rs` in wave 2.
  * **The common look** of `ui-rework-1.md` §1 and §2 in `base.css`: the tokens, with the names and values
    of `DESIGN.md` §10.3 "Tokens" (`--gutter` 16, 24 and 32 px at compact, 900 and 1280 px, `--side`,
    `--measure`, `--col-min`, `--col-max`, `--header-h`, `--control-h`, `--s1…--s6`), the breakpoints 900 / 1280 /
    1920 as the only media queries, the one control height, the four buttons and the rule
    that buttons which belong together sit side by side, `details.pop`, the toast, the side
    column, the table and list rows, the focus ring, light and dark.
  * **The frame** of §2: top-bar navigation Board, Items, Workflows, Labels, Sync, the search
    form (`GET /items?q=`), the user pop-over with Sign out; the compact frame is v1.2's: More
    (Workflows, Labels, Sync, Sign out) in the header and the bottom bar Board, Items, New. The
    1280 px cap goes. The breadcrumb's "Tree" is "Items" (`/items`), and the pages of Tree,
    Todos and Search (still pages until WP-138) mark Items. **Until WP-138 `GET /items` is the
    adapter above and uses nothing of its query:** the search form's `q` and every link to
    `/items?root=…` land on the Tree and the `q` and `root` are dropped, so no test of waves 1 and
    2 asserts what `/items` shows for them; each asserts the `href` or `Location` that its page
    writes (`DESIGN.md` §11 "Changed (v1.3)", WP-131).
  * **Helpers in `layout.rs`:** `pop`, `picker` (with its `was` field), `toast`,
    `side_row`, `button_row`, so that later pages write no markup of their own for these.
  * **`ui.js`:** `data-pop` (one open at a time, Esc and outside click close, focus returns to
    the summary), `data-pick` (search field filters, count read out, Up/Down/Space), `data-toast`
    (10 s, paused by pointer or focus, ✕, Esc); it finds markup only by hooks and keeps no
    state that survives a live refresh (`window.noted.refresh` re-binds it).
* Accept:
  * the three gates pass; every v1.2 test of a page passes except the lines that §11 "Changed
    (v1.3)" names for WP-131 (the navigation, the asset list);
  * `/items`, `/items/ID/peek` and `POST /workflows/{slug}/preview` are in the route table and require a
    session, CSRF and the same origin as their siblings (`server_security.rs` lists them);
  * a test reads every stylesheet and shows that every `@media` is `min-width` 900, 1280 or
    1920, that no stylesheet but `base.css` has a pixel width for the side column, the reading measure
    or a board column, and that the rules outside a query are those of M9 (a hash of the compact
    part, given in the report, so WP-143 can check it again);
  * the item page, editor page and board at 390 px have every control they had;
  * each script passes `node --check` and names no class of the stylesheets;
  * the shots of the frame at 1280 and 1920 px, light and dark, with the user pop-over open.
* Tests that change: `frame.rs` (navigation words and links: the invariant is that every v1.2
  destination is still one click away), `assets.rs` (the asset list and sizes).
* Look at it: the frame on `store-v12` at 1280 and 1920 px, light and dark, with the user pop-over
  open and a picker open on a test page; at 390 px only that the bars still reach Board, Items, New
  and, through More, Workflows, Labels, Sync and Sign out.
* Size: **7 h**. It gates wave 2; its first commit may be merged alone so that WP-132's
  neighbours can start.

**WP-132 — The Items query** · Tier **M** · wave 1 · After: M9 merged · beside WP-131
* Owns: `noted-core/src/index/{items,mod}.rs` (a declaration and the re-export),
  `noted-core/src/lib.rs` (one re-export line), `noted-core/tests/items_query.rs` (new).
* Do: `ItemFilter`, `ItemRows`, `Index::items` and the word and query-string codecs of
  `DESIGN.md` §5.4 "index/items.rs (v1.3)", as one pure function over the index: the matches of
  the text (titles by the fuzzy rule of `Index::search`, then labels and body), the filters,
  the ancestors of every match as unmatched rows, every branch that holds a match open, the
  five sorts, the bound `limit` and `truncated`. `Index::todos` and `Index::search` stay as
  they are (the CLI and the API use them).
* Accept: the case WP-132 of §11: the old Todos views are reproduced by the preset (same ids
  in the same order as `Index::todos` for each of its six views and three sorts on
  `store-v12`); the old Search order is reproduced for `sort=best`; a match under a collapsed
  branch comes with its ancestors; a lost item is a root row after the others, flagged `lost` (as the Tree showed it under "Lost and found", D21), and an unreadable file is never a row; the
  codecs round-trip every filter and refuse an unknown key by ignoring it; no write, no clock
  (`today` is an argument); a 5,000-item store answers within the budget of
  `index_benchmark.rs` (report the time beside it).
* Look at it: nothing (no page, no frame); the report prints the rows of three filters on
  `store-v12` as text.
* Size: **3 h**.

**WP-133 — Connectors** · Tier **H** · wave 2 · After: WP-131
* Owns: `noted-server/src/pages/{dag,graph}.rs`, `noted-server/tests/dag.rs` (new).
* Do: the routing rule of `ui-rework-1.md` §4.2 "Connectors" as a pure function from
  `noted_core::graph::Layout` to the paths of an SVG (`dag::paths`), the node and port
  geometry, and `dag::svg` for the item page's tracker and the workflow preview (with the
  `data-dag*` hooks of D41, inert until WP-139); `graph::tracker` draws with it. The tracker's
  other markup, hooks and links are **kept**.
* Accept: every path of every fixture tracker and of 200 generated DAGs of up to 12 stages
  stays out of every node box (grown by 2 px) and ends on the two ports; two lines in one
  channel never share a lane while there are five or fewer; the output is byte-identical
  on two runs; the v1.2 graph tests pass with the changed assertions named (the `L` polyline
  became a `C` curve: the invariant is that the nodes, links, statuses and the cycle notice
  are the same); a shot of the tracker of the Onboarding todo with the skipped node.
* Look at it: the item page's tracker (the Onboarding todo, with its skipped node) at 1280
  and 1920 px, light and dark; a generated 12-stage graph as a bare SVG in Chromium; at 390 px
  only that the tracker scrolls.
* Size: **4 h**.

**WP-134 — Board: toast Undo and columns in place** · Tier **H** · second review (the card
and column writes against other writers; `board.js` in the signed-in origin) · wave 2 ·
After: WP-131
* Owns: `noted-server/src/pages/board.rs`, `assets/css/board.css`, `assets/js/board.js`,
  `tests/board.rs`.
* Do: `ui-rework-1.md` §4.1: the full-width board with the columns between `--col-min` and `--col-max`, the one-row
  filter bar, the Undo toast (`data-move-message` keeps its meaning and gets `data-toast`;
  the redirect `/board?moved&hash&from&was` and its "has changed since" receipt are kept, and
  with a script the four values leave the address), the column header menus (change label, add,
  remove, rename label, colour link, move left and right, place unsorted for `Unsorted`), the
  drag by the handle with the keyboard alternative, and `POST /board/columns` with the actions
  `change`, `move` and `rename` besides `add`, `remove`, `left`, `right` (`change` takes the
  picker's one choice as `to`, or the name typed for "Create label" in its own field `new`, never
  two fields of one name: `DESIGN.md` §10.2 "Board"). Writes: `ops::set_columns`
  and `ops::rename_label` with `Expect::Hash(config)` and the `config` hash the page showed,
  `ops::board_init`, `ops::move_card` as now. The "Columns" settings box and its
  `data-protect-open` go.
* Accept: the case WP-134 of §11: among others Undo is a form post carrying `hash`, `config`
  and the rank (a stale card gives the receipt without Undo and writes nothing, a stale
  `config` 409 and nothing written), the toast is in no flow (a test of the CSS and a
  Chromium measurement that no card moves), a dragged column and the native "Move left" post
  the same fields and give the same bytes, a duplicate label gives 422 with the menu open and
  the typed value, `rename` shows the count and writes once, a 16th column is refused; the
  checks of §11 for a form page; `node --check`.
* Tests that change: `tests/board.rs` (the settings box and the message markup).
* Look at it: the board at 1280 and 1920 px, light and dark, with a column menu open, the add
  panel open, the toast showing and a column dragged half way (a Chromium script); at 390 px
  only that "Move to" and every column are still reachable.
* Size: **7 h**.

**WP-135 — Item page: side column, pickers and stage options** · Tier **M** · second review
(every write form keeps its `hash`) · wave 2 · After: WP-131 · WP-133 for the tracker
* Owns: `noted-server/src/pages/{item,stages}.rs`, `assets/css/{item,stages}.css`,
  `assets/js/item.js`, `tests/{stages,item_page}.rs`, and, only where its entry names them: in
  `pages/labels.rs` the lines of `LabelsForm` and `set_labels` and in `tests/labels.rs` the cases
  of `POST /items/{id}/labels` (WP-143 owns the files after it, in wave 4); in `pages/item_edit.rs`
  the lines of the `intent=due` and `intent=attributes` branches of `save_edit` and of the redraw
  they use, and in `tests/item_edit.rs` their cases (WP-131 moves `save_edit` there whole, and
  WP-137 owns both files in wave 3).
* Do: `ui-rework-1.md` §4.2: two columns with the sticky side column; its rows State, Labels,
  Due and Parent as pop-overs, **each its own native form with the item `hash`** (a 409 draws
  the page with that panel open and `data-unsaved`); Delete in the `⋯` pop-over (its redirect
  and the links of `item.rs` that name `/tree` go to `/items`, `DESIGN.md` §10.2 "Links the
  server writes"); "Open in Items" (`/items?root=ID`; until WP-138 `/items` is WP-131's adapter and
  uses nothing of its query, so `root` is dropped there, and WP-135's tests assert the `href` of
  that link and the `Location` of the delete redirect, never the page behind them); the stage options as a grid; the changed-elsewhere notice as a toast. The picker for
  labels posts to `POST /items/{id}/labels` with `label` and `was` (D41); the old fields
  still work. The page renders its body with the one renderer the editor's preview uses (UI3-3:
  a NUL in the body shows as the preview shows it).
  The Resources panel keeps its v1.2 actions, and each resource's row leaves room at its right
  end for the buttons that WP-135b adds (D43); WP-135 adds no route, form or handler for them.
* Accept: the case WP-135 of §11: among others every row's write with a stale `hash`
  (409, nothing written, panel open, text kept), the labels picker's difference from `was`
  (a label another writer added after the GET: a post with the stale `hash` is 409 and writes
  nothing; a post with the current `hash` and a `was` that lacks it adds and removes only the
  difference and the label stays; the hash check is never loosened to `Expect::Any`), the same save without JavaScript, Cancel
  writes nothing, Move offers no descendant, a NUL in the body shows in the page and in the
  preview alike, and the hooks of D41 "kept" are all found by `node` tests of `item.js` and
  by the page; `node --check`.
* Tests that change: `item_page.rs` and `stages.rs` where they read the Attributes card, the
  label forms or the move controls (§11 lists them).
* Look at it: the item page at 1280 and 1920 px, light and dark, with the labels, due and parent
  pop-overs open and one stage's options open; at 390 px only that every control is there.
* Size: **8 h**.

**WP-135b — Item page: edit and delete a resource, and Add link as a pop-over** · Tier **M** ·
wave 3 (the first slot that frees) · After: WP-135, WP-145
* Owns: in `noted-server/src/pages/item.rs` only the lines of the Resources panel (`resources`,
  the card's button row, and `resource_form` and `resource_inputs` of *Add link*, as WP-135 left
  them) and the new handlers `edit_resource` and `delete_resource` with their forms; in
  `assets/css/item.css` the rules of that panel; in `tests/item_page.rs` the cases that read the
  old resource list and the new ones; in `app.rs` the two route lines of `POST
  /items/{id}/resources/{rid}` and `…/delete` (the first commit, after WP-135 is merged) and in
  `tests/server_security.rs` their lines (D43, "Resources and files" above). It changes no other
  line of those files, nothing of `pages/item_edit.rs` or `tests/item_edit.rs` (WP-137 owns them
  in this wave) and no script.
* Do: `ui-rework-1.md` §9.1, `DESIGN.md` §10.2 "Resources". **Links only:** the panel is always
  drawn; one card per resource with its buttons in one row, in the action area that WP-135 left
  (Open, Archive or Archived copy, Note, Edit, Delete); *Edit*, *Delete* and *Add link* are
  pop-overs (`pop` and `button_row` of `pages/layout.rs`), **each its own form with the item
  `hash`**; the handlers `edit_resource` (over `ops::edit_resource`, WP-145: a changed address
  drops the archived copy and the pop-over says so, Q26) and `delete_resource` (over
  `ops::remove_resource`) for the routes `POST /items/{id}/resources/{rid}` and `…/delete`; a 409
  or 422 draws the page with that pop-over open, the typed text and `data-unsaved`. A card for a
  resource that has `file` is WP-147's: nothing can make a file resource before WP-147 and
  WP-148, so this package draws links.
* Accept: the case WP-135b of §11 (every *Edit* and *Delete* with a stale `hash` is 409 and
  writes nothing; the same posts without JavaScript; a post without `csrf` is 403); `git diff
  --stat` names only the files above; the three gates.
* Tests that change: the cases of `item_page.rs` that read the old resource list (§11 "What
  changes in the present tests", WP-135b).
* Look at it: the item page at 1280 and 1920 px, light and dark, with a link's *Edit* and
  *Delete* and *Add link* open, on a copy of `store-v12`, in Chromium; at 390 px only that every
  control is there; Safari and Firefox are not run (Q13).
* Size: **3 h**: two for the panel and one for the package's own reading, shots and gates.

**WP-136 — TUI: size classes, frame and the Items view** · Tier **H** · second review (key
routing) · wave 2 (may start in wave 1) · After: WP-132
* Owns: `noted-tui/src/{app,theme,keymap}.rs`, `views/{items,tree,todos,search}.rs`,
  `tests/{architecture,tree,todos,search_help}.rs` (search lines), their snapshots (above), in
  `widgets/{panel,prompt,command}.rs` only the lines that the filter line forces, and in every
  other file of `noted-tui` (`views/{help,board,item,sync,workflows,editor}.rs`, `worker.rs`,
  `tests/{board,editor,sync,workflows}.rs`) only the lines that name `ViewId::Tree`,
  `ViewId::Todos` or `ViewId::Search`: a rename to `ViewId::Items`, nothing else.
* Do: `size_class` and `SizeClass` (`Compact | Wide | Extra`, D39, §5.6 "v1.3") in the frame; the Items view of
  `ui-rework-1.md` §5.2 and `DESIGN.md` §9 "Items" (filter line, list with columns, preview),
  built on `Index::items`; the keys of the table there, `Ctrl-P` kept in the filter line;
  `1` and `2` go to Items (`2` with the Todos preset), `/` focuses the filter line. The
  views Tree, Todos and Search are replaced; their compact layouts live on inside Items.
* Accept: the case WP-136 of §11: every key of the §9 table by a `drive` test (one meaning
  per key; `#` edits labels in Item and Board and filters in Items; `:` is text in the
  filter line and `Ctrl-P` opens the command section there), the v1.1 keys `1`, `2` and `/`
  land in Items, the old Todos views and the Search order reproduced through the query, a
  match under a collapsed branch is shown with its ancestors, wide and extra snapshots at
  120×40, 160×45 and 200×50, the compact snapshots equal in meaning to the Tree's, Todos'
  and Search's of v1.2 (their rows are the same cells under the filter line), no reversed
  cell and no background colour, `ui.ascii` and `NO_COLOR` frames.
* Tests that change: the 52 `tree_*` and `todos_*` snapshots and `search_help_search*`,
  renamed `items_*` where the view moved; the invariant per snapshot is in the report;
  `architecture` for the size classes.
* Look at it: Items at 160×45, 120×40 and 200×50 with colour, `NO_COLOR` and `ui.ascii`, with a
  filter on and the preview shown; at 80×24 and 40×12 only that it still works.
* Size: **8 h**, the largest TUI package.

**WP-137 — Editor page: three panes** · Tier **H** · second review (the byte rules of every
field that moves beside the text) · wave 3 · After: WP-131, WP-135
* Owns: `noted-server/src/pages/{item_edit,preview}.rs`, `assets/css/editor.css`,
  `assets/editor-glue.js`, `tests/{preview,item_edit}.rs`, and in `pages/layout.rs` the lines of
  `editor_field` (the pane tabs, UI3-4).
* Do: `ui-rework-1.md` §4.4: the page as tall as the window, text | preview | details at 1280 px
  and up, the details drawer from 900 px, title, kind, workflow, labels, due and parent as
  fields of the one form (each with its byte rule; the cancel path and "Back to Items" of
  `item_edit.rs` go to `/items`). **Kind and Workflow are create-only:** controls on `/items/new`,
  plain values on the edit page. **Labels and Parent are script-only pickers and unnamed**: they
  write into the `tags` text field and the `parent` `<select>`, the only fields posted, and no
  field is added or renamed. **The save is one write:** `ops::update_item` when `parent` is the
  item's own, and **one** `ops::save_edited_item(store, id, &edited.to_bytes(), hash, actor)` when
  it differs (`DESIGN.md` §10.2 "Editor pages": the item keeps its `position` key, a cycle or an
  unknown parent is a 422 with the typed text); no new op, no change to `ItemPatch`, never two
  writes. Save and Cancel in the bar, the three
  switches as quiet toggles, the alignment rules of 7.1 (same top, height, padding and font
  metrics; scroll sync by fraction; the grid of the frame), the pane tabs renamed Write and
  Read and shown only under 900 px (UI3-4); the stage text and resource note pages use the
  layout without the details column.
* Accept: the case WP-137 of §11: among others one `hash`, one Save: a stale save (409) shows
  every typed field and the body with `data-unsaved`, a title-only save keeps a CRLF and a NUL
  of the body, a labels change beside the text posts through the same form and writes once, a
  changed parent is one `save_edited_item` (the item and its log written once, the `moved` and
  `labels` events, the item's `position` key kept and its place among the new siblings asserted,
  a cycle or an unknown parent 422 with the typed text, nothing written), the edit page has no
  control named `kind` or `workflow`, `:w` saves the whole form and `:q` leaves only when it is clean; the preview is the item
  page's renderer; the bundle is not changed (`editor_bundle.rs` and `refresh.sh --check`
  pass); `node --check`. A Chromium measurement that text and preview have the same top and
  height at 1280 and 1920 px.
* Tests that change: `preview.rs` and `item_edit.rs`; the editor cells of `browser.mjs` are
  WP-142's.
* Look at it: the editor page at 1280 and 1920 px, light and dark, vim on; at 1100 px with the
  details drawer open; the new-item page; at 390 px only that the Write and Read tabs work.
* Size: **6 h**.

**WP-138 — Items in the browser** · Tier **M** · wave 3 · After: WP-131, WP-132, WP-135
* Owns: `noted-server/src/pages/{items,tree,todos,search}.rs`, `assets/css/{items,tree}.css`,
  `assets/js/items.js`, `tests/{items_tree,todos,search}.rs`, in `assets/js/item.js` one line
  (`data-live="todos"` → `"items"`), and in `tests/{frame,server_security,stages,board,labels,sync_page}.rs` and
  `tests/dashboard_forms/mod.rs` (the helper `chapter()`, used by `workflows.rs`)
  only the lines that request `/tree`, `/todos` or `/search` to get a signed-in page that
  answers 200: they request the `/items` address that `to_query` makes of it, every
  assertion unchanged (`DESIGN.md` §11 "Changed (v1.3)").
* Do: `ui-rework-1.md` §4.3: `GET /items` from `Index::items` (filter bar, chips, presets, tree
  or flat list, "Next stage" column), `GET /items/{id}/peek` (the fragment), the redirects of
  D40 (`/tree`, `/tree/ID`, `/todos`, `/search`), the live region `data-live="items"`, `/`
  focuses the search field, the preview pane (the last item; the owner may cut it, Q16).
* Accept: the case WP-138 of §11: every old address redirects with its filters mapped, a match
  with its ancestors, a flat list for any other sort with the breadcrumb, the preview fragment
  needs a session and is escaped, `POST /items` still creates, the page without JavaScript
  filters by its form, the live refresh keeps the typed filter (`data-draft`), the "Next stage"
  form keeps `data-advance-form` and its stale check; `node --check`.
* Tests that change: `items_tree.rs` (tree cases), `todos.rs`, `search.rs`: now check the
  redirect and the same rows on `/items`.
* Look at it: Items at 1280 and 1920 px, light and dark, with filters on, a preset chosen, a
  match under a collapsed branch and the preview pane open; at 390 px only that it still works.
* Size: **6 h**.

**WP-139 — Workflow editor: live graph and direct editing** · Tier **H** · second review (the
one-form decision; the draft against 409 and 422) · wave 3 · After: WP-131, WP-133
* Owns: `noted-server/src/pages/workflows.rs`, `assets/css/workflows.css`, `assets/js/dag.js`,
  `tests/workflows.rs`.
* Do: `ui-rework-1.md` §4.5 and D42: two columns, stage cards with their options open and the
  needs as tick-chips, the description collapsed with the live preview (the editor field and
  `POST /preview`), the graph beside it drawn by `dag::svg` and redrawn by
  `POST /workflows/{slug}/preview`, gestures in `dag.js` (drag from the port, click and Delete, drop
  on empty space, focusable nodes), the needs as fields of the one form (`needs_present`,
  `stage_key` per row and one `need=KEY:KEY` per prerequisite), and the three row buttons as native forms without a script.
* Accept: the case WP-139 of §11: Save writes name, ids, needs, order and descriptions in one
  `ops::save_workflow` with the form's `hash`; a stale form (409) and a cycle (422) draw the
  typed graph again with nothing written; `POST /workflows/{slug}/preview` writes nothing and needs a
  session and CSRF; a post without `needs_present` keeps the needs; the no-script buttons still
  post to `/workflows/{slug}/stages` with their `hash`; `:w` in a description saves the whole
  form, `:q` refuses when only the graph changed; a drop that closes a cycle is refused
  before it is drawn; `node --check`.
* Tests that change: `workflows.rs` (the needs fields, the layout); the Vim cells in
  `browser.mjs` are WP-142's.
* Look at it: the workflow editor at 1280 and 1920 px, light and dark, with a description open,
  a dependency dragged half way, a refused cycle and a stale save; at 390 px only that the
  needs chips and the buttons work.
* Size: **8 h**.

**WP-140 — TUI Board and Item, wide** · Tier **M** · wave 3 · After: WP-136, WP-145
* Owns: `noted-tui/src/views/{board,item}.rs`, `widgets/graph.rs`, `tests/{board,item}.rs`,
  their snapshots, and in `app.rs` and `keymap.rs` the lines of the keys `f`, `r` of the Board
  and, for the Resources panel (D43), the lines of the link keys `a`, `r`, `d`, `e` and of
  `OpRequest::EditResource`, with its arm in `worker.rs`.
* Do: `ui-rework-1.md` §5.3 and §5.4: the Board's wide cards, the Selected panel, `f` and `r`,
  `<` `>` `D` `N` with their hash and `config` as the view drew them; the Item's wide
  layout with the new Details panel; the curved rule in box-drawing characters in
  `widgets/graph.rs`; UI3-1 (`offers` no longer lists `Space` on a done stage). **Resources,
  links only** (D43, `ui-rework-1.md` §9.2, `DESIGN.md` §9 "Resources"): the panel is always
  drawn; with the focus on it `a` adds a link (a prompt for the address, then for the title),
  `r` edits (the prompts hold the stored values and only what changed is sent), `d` asks before
  it deletes, `e` edits the note, `o` opens; each request carries the item's `hash` as drawn and
  a stale answer reloads the item and says it changed meanwhile; `offers` lists a key only
  while it acts; with the focus on Stages the keys keep their v1.2 meaning.
* Accept: the case WP-140 of §11 and its part "Resources and files": every column edit sends the `config` hash of the drawn
  frame (a stale one writes nothing and says so), `r` shows the item count and asks, the
  graph lines never cross a node on the fixtures, wide snapshots at 120×40, 160×45 and
  200×50, compact snapshots unchanged in meaning, no reversed cell, `ui.ascii` and
  `NO_COLOR` frames, `Space` on a done stage is neither offered nor acts.
* Tests that change: 23 snapshots (`board_*`, `item_*`; the `item_*` ones gain the empty
  Resources panel) and the `offers` assertions.
* Look at it: Board and Item at 160×45, 120×40 and 200×50 with colour, `NO_COLOR` and
  `ui.ascii`, the Item with a link, with an archived link and with none; at 80×24 only that they
  still work.
* Size: **8 h**: 6 for the two views and 2 for the Resources panel.

**WP-141 — TUI Workflows, Sync and Help, wide** · Tier **M** · wave 4 · After: WP-140
* Owns: `noted-tui/src/views/{workflows,sync,help}.rs`, `widgets/graph.rs` (the lines that
  Workflows needs), `tests/{workflows,sync,search_help}.rs` (help lines), their snapshots.
* Do: `ui-rework-1.md` §5.5 and §5.6: Workflows with the graph, the options always visible and
  the description preview; `Space` ticks a prerequisite and the graph redraws (each edit its
  own write with the workflow `hash` the view drew); Sync's two columns; Help's two columns;
  UI3-5 (Help offers scroll only where there is something to scroll).
* Accept: the case WP-141 of §11: a stale workflow hash writes nothing and says so, ticking a
  prerequisite that closes a cycle is refused, wide snapshots at 120×40 and 160×45, compact
  snapshots unchanged in meaning, `ui.ascii` and `NO_COLOR` frames, the Help offers match
  what the keys do.
* Tests that change: 18 `workflows_*`, 5 `sync_*` and the Help lines of `search_help_*`.
* Look at it: Workflows, Sync and Help at 160×45, 120×40 and 200×50 with colour, `NO_COLOR`
  and `ui.ascii`; at 80×24 only that they still work.
* Size: **6 h**.

**WP-142 — The browser suite for M10** · Tier **M**, run by **another model than the page
authors** · wave 4 · After: WP-134, WP-135, WP-135b, WP-137, WP-138, WP-139, WP-147
* Owns: `noted-server/tests/{browser.mjs,shots.mjs,browser.rs}`, and `dashboard_forms/` and
  the cross-page lines of `tests/server_security.rs` and `tests/frame.rs`.
* Do: repair the 845 cells of the opt-in suite for the new markup, in this order: the six
  shared helpers first (`vimEditPage`, `previewPage`, `cspTab`, the board helpers and the
  two item helpers), then the families that name moved controls (`board.*`, `item.*`,
  `flow.*`, `sidebar.*`, `resource.*`, `back.*`, `mount.*`, `preview.*`, `editor.*`,
  `vim.*`, `layout.*`); keep what each cell proves and say in the report, per family, what
  it now proves; add cells for the new behaviour that only a browser shows (the toast does
  not move a card, a dragged column, the picker, the DAG gestures, Items' live filter, three
  panes the same height; the Resources panel's Add link, Edit, Delete and Attach pop-overs, with a
  file of a few bytes made in a temporary directory and chosen through the page's file input,
  and a stale save that keeps the typed title); `shots.mjs` gets the 1920 px and drawer shots.
* Accept: the suite runs green in Chromium on a copy of `store-v12` (the number of cells is
  given beside 845 with the reason for each removal); the default `cargo test` is unchanged;
  an `--ignored` run of `browser.rs` passes; what could not be run is named.
* Look at it: only the suite's own shots (1280, 1920 and the 1100 px drawer), in Chromium.
* Size: **11 h**: the estimate of the damage is 150 to 300 red cells, most from six helpers,
  and one more hour for the Resources cells.

**WP-143 — The other pages, the last look and the README** · Tier **M** · wave 4 ·
After: WP-138, WP-139, WP-148
* Owns: `noted-server/src/pages/{labels,sync,login,blobs}.rs`, `assets/css/{pages,labels}.css`,
  `tests/{labels,sync_page}.rs`, `README.md`, `tests/fixtures/README.md` (only if a count
  changes), and the lines of the shared stylesheets that the last shots show to be wrong.
* Do: `ui-rework-1.md` §4.6 (Labels as a table with the new-label pop-over, one label with its
  items as an Items list and its "Back to Items", Sync's two columns, the stage text page); the README's pictures and
  text for the new Items view, the Board, the editor and the keys that changed
  (`ui-rework-1.md` §5.2) and for resources (add, edit and delete a link; attach, open, download
  and save a file; the 64 MiB bound; that deleting keeps the bytes, Q23; the keys of `DESIGN.md`
  §9 "Resources"; the two commands that WP-148 already put in the commands block), "Upgrading"
  unchanged; a look at every page of the server at 1280
  and 1920 px, light and dark, and at 390 px; the compact hash of WP-131 checked again.
* Accept: the cases WP-143 of §11; the README's commands and keys exist; the compact part of
  the stylesheets still has the hash WP-131 gave, or the report says which rule changed and why.
* Look at it: every page of the server on `store-v12` at 1280 and 1920 px, light and dark, and at
  390 px (still works); the README's pictures come from these shots.
* Size: **5 h**.

**WP-145 — Resources: `edit_resource`** · Tier **M** · beside wave 2 (its free slot, first) ·
After: M9 merged and this design merged
* Owns: `noted-core/src/ops.rs` (only the lines that add `ResourcePatch` and `edit_resource`
  beside `add_resource`) and `noted-core/tests/resources.rs` (new).
* Do: `DESIGN.md` §5.4 "Resources (v1.3)", for links. `edit_resource` is one item write through
  the shared write path that checks `expect`. A given address must be an absolute `http` or
  `https` URL (`Item::validate`, key `resources[n].url`); a changed address removes `archive`
  and `archived_at` in the same write (Q26); a title of blanks removes the title; a patch that
  equals what is stored writes nothing and returns `Ok(None)`; an id the item lacks is
  `UnknownResource`. Nothing of files: there is no `file` field yet, so the refusal of a `url`
  for a file resource is WP-146's line.
* Accept: the case WP-145 of §11, each line by a test; `git diff --stat` names the two files;
  the three gates; no other test changes.
* Tests that change: none.
* Look at it: nothing (no page, no frame).
* Size: **2 h**. It gates WP-135b and WP-140; the orchestrator starts it first.

**WP-146 — File resources in the core** · Tier **H** · second review (a stored format, the
schema rule, what an old binary does with the store, what a push sends) · beside wave 2, in the same slot, when WP-145 is merged (both change
`ops.rs`) · After: WP-145
* Owns: the files that the table above gives to WP-146: `noted-core/src/{item,limits}.rs`,
  `store/mod.rs` (the classifier of `required_schema` only), `merge/item.rs`, `ops/files.rs`
  (new), the lines of `ops.rs` and `ops/labels.rs` named there, `noted-core/tests/item_format.rs`,
  `files.rs`, `merge_items.rs` and `schema.rs`, `noted-sync/src/engine.rs` (the lines that collect a push's
  blobs only) and `noted-sync/tests/{files,schema,sync}.rs`; of `docs/DESIGN.md` only what tier H
  allows, listed in the report.
* Do:
  * **The format** (`DESIGN.md` §4.2 "File resources", §4.6 "Blob descriptions of files", §4.7
    "File resources"): `Resource::file` and the reader and writer (`url` is empty for a file; the
    key order of §4.2), the rules of `Item::validate`, `Item::needs_schema_2`, the byte
    classifier of `required_schema`, `same_resource` and `merge_resource` (both compare and merge `file`), the three constants of
    `limits` (§5.1).
  * **The ops** (§5.4): `clean_file_name`, `media_type_for`, `seal_file`, `import_file`,
    `attach_file` and `StoredFile` in `ops/files.rs`; `set_archive` refuses a file and
    `edit_resource` refuses a `url` for one; a stale `attach_file` leaves the bytes and their
    description unreferenced and a retry with the new hash finds the same blob.
  * **Sync** (§5.5, §7.1): a push collects a file's blob as it does an archive's, the bytes
    before their description and both before the item, `noted.toml` before all of them, as today.
  * **The old binary:** the case of `noted-sync/tests/schema.rs` that runs v1.1 (`NOTED_V11`,
    `#[ignore = "requires NOTED_V11 …"]`) on a store with a file resource, in the two steps of §11
    (at open; and the same item under a schema 1 `noted.toml`, which is what a v1.1 process left
    running meets); `DESIGN.md` §4.7(b) says what the v1.1 source predicts, and the report says
    what each step printed, or that it could not be run and why.
* Accept: the case WP-146 of §11, each line by a test; among them that a file round-trips byte
  for byte through upload, sync and download, that the schema is raised in the same batch, that
  a stale attach leaves the bytes and a retry finds them, that the hostile names and the type
  table behave, and that the third block of §4.2 parses and is written back as it is;
  `store-v12` and `store-basic` have the bytes they had; the three gates.
* Tests that change: the three test literals that build a `Resource` gain `file: None`;
  `item_format.rs` gains a third block and no assertion changes (§11).
* Look at it: nothing.
* Size: **9 h**.

**WP-147 — Attach, open and download a file in the browser** · Tier **H** · second review (an
upload of untrusted bytes, a new library, headers built from a name) · wave 3, the sixth
package: the first slot that frees after WP-135b is merged · After: WP-135b, WP-146
* Owns: `noted-server/src/pages/files.rs` (new), `noted-server/src/auth.rs`, the `axum` line of
  `[workspace.dependencies]` in `Cargo.toml`, `Cargo.lock`, `noted-server/tests/files.rs` (new);
  and the lines that the table above names in `lib.rs`, `app.rs`, `pages/{item,blobs}.rs`,
  `css/item.css` and `tests/{item_page,blobs,server_security}.rs`.
* Do: `DESIGN.md` §5.6 "Upload", §8 "Files", §10.2 "Resources", `ui-rework-1.md` §9.1.
  * **The dependency first, and it needs the network.** `axum` gets the feature `multipart`
    (D45), and `Cargo.lock` gains `multer` and the crates of its tree that `Cargo.lock` lacks (today `spin`), and nothing else. An agent has no
    network, so this is the one step that the orchestrator takes part in: the package's first
    commit is the feature on the `axum` line of `Cargo.toml`, and then it stops and reports
    BLOCKED (the dispatch prompt says so); **the orchestrator runs `cargo fetch`** in its
    worktree with the network on, commits the lock, and dispatches the package again. Until then
    WP-147 is blocked. Then, before any other line, the package checks that the workspace builds
    with Rust 1.88 (`cargo +1.88 build --workspace --locked`) and reads `multer`'s licence; if
    either fails it stops and reports (Q27).
  * **The extractor** `auth::CsrfMultipart` and **the handler** `pages::files::attach_file`: the
    order of checks, the route's own body limit, the permits, the timeout and the streaming into
    `Store::blob_writer` of §5.6; then `ops::seal_file` and `ops::attach_file` with the `hash`;
    303, or the item page again (409, 413, 422, 503) with the Attach pop-over open, the typed
    title, `data-unsaved` and "choose the file again".
  * **The page:** the Resources panel's file card (kind word, title, type and size from the
    description, "not here yet" without the blob), *Open* and *Download* (the `download`
    attribute), `data-file`, the *Attach file* pop-over with its own form and `data-upload`.
    No script: a file input needs none and a progress bar is not in this package.
  * **Serving:** the name header and the list of types that are shown (§5.6, §8); the package
    looks whether Chromium draws a PDF under the sandbox and says so in its report (Q24).
* Accept: the case WP-147 of §11, each line by a test, among them: a stale hash keeps the typed
  title and stores the bytes, and the retry with the new hash holds one copy; a body of
  `MAX_BLOB_BYTES + 1` bytes is 413 without being held whole and leaves nothing; a `csrf` that
  comes late is 403 before a temporary file exists; a cut connection leaves nothing; a hostile
  name reaches no header or page raw; the same upload works without JavaScript;
  `cargo +1.88 build --workspace --locked` passes and `Cargo.lock` differs by `multer` and the
  crates of its tree that it lacked (`spin`); the three gates.
* Tests that change: three cases of `blobs.rs` (§11 "What changes in the present tests", WP-147:
  old and new invariant in the report).
* Look at it: the item page with a PDF, a text file and an Office file attached, on a copy of
  `store-v12`, at 1280 and 1920 px, light and dark, with Attach, a file's Edit and Delete open;
  a refused upload (stale, too large) at 1280 px; at 390 px only that every control is there.
  **A real upload of `MAX_BLOB_BYTES + 1` bytes in Chromium**, to the running server, and the
  report says what the browser showed: the redrawn page with the 413 text, or
  `ERR_CONNECTION_RESET` because the server answered before it had read the body. If the
  browser shows the reset, the hint "Up to 64 MiB" beside the file input is the only guard that
  a person sees, and the report says so (a test through a client that reads the answer first
  cannot show it). Safari and Firefox are not run: the file input and the pop-overs are the
  owner's check (Q13).
* Size: **7 h**.

**WP-148 — Files in the TUI and the CLI** · Tier **M** · second review (a path read from what a
person types, a file handed to a system program) · wave 4 · After: WP-140, WP-146
* Owns: `noted-tui/src/views/item.rs` (the lines of the Resources panel for files), the lines of
  `app.rs`, `keymap.rs` and `worker.rs` that the table above names, `noted-tui/tests/files.rs`
  (new) with its snapshots `item_files_*`; `crates/noted/src/cli.rs`, `cmd/items.rs`, `cmd/doctor.rs` and `cmd/archive.rs`,
  `crates/noted/tests/files_commands.rs` (new); of `README.md` only the commands block.
* Do: `DESIGN.md` §5.6 "Resources in the TUI", §6, §9 "Resources", `ui-rework-1.md` §9.2 and §9.3.
  * **The TUI:** `f` asks for a path and then a title and sends `OpRequest::AttachFile` with the
    path as typed and the hash as drawn; the worker (`Job::AttachFile`) expands `~`, runs
    `ops::import_file` and `ops::attach_file` and answers with the messages of §9; `O`
    (`Job::OpenFile`, offered only for the safe types of §5.6) copies a verified file to a private
    temporary directory (mode 0700), named by the cleaned stem and the extension of the type,
    and starts the system's viewer without a shell, the copy going when the TUI exits (Q25); `O`
    and `s` get the bytes through `StoreJobs::open_blob`, which fetches a missing blob under the
    lazy policy; `s` saves; `o` shows text in the TUI; `d` on a file says that the file stays in
    the store; a file row shows its kind, title, type and size, or "not here yet".
  * **The CLI:** `noted attach REF FILE [--title TEXT]`, `noted unlink REF RESOURCE`, the file
    fields of `show --json`, `archive` skipping a file resource, and a `doctor` problem for a
    file whose description is missing and a `note:` for a missing blob under the eager policy or
    without a remote, never for the lazy policy and never a reason to refuse a write; the two lines
    of the README's commands block that `readme_commands.rs` compares.
* Accept: the case WP-148 of §11, both parts, each line by a test; `readme_commands.rs`
  passes; snapshots with a file resource at 160×45 and 120×40, colour and `NO_COLOR` and
  `ui.ascii`, no reversed cell and no background colour; the three gates.
* Tests that change: none (§11).
* Look at it: the Item view with a file resource at 160×45 and 120×40 as rendered snapshots and in
  a real terminal, with colour, then `NO_COLOR` and `ui.ascii`; at 80×24 only that it works; what
  could not be run (starting a viewer where none is installed) is named.
* Size: **7 h**.

**Sizes.** Agent hours of one worker (reading, building, looking, the gates), not elapsed
time: WP-131 7, WP-132 3, WP-133 4, WP-134 7, WP-135 8, WP-135b 3, WP-136 8, WP-137 6, WP-138 6,
WP-139 8, WP-140 8, WP-141 6, WP-142 11, WP-143 5, WP-145 2, WP-146 9, WP-147 7, WP-148 7:
**115 hours** in all, of which **31 are the resources feature** (D43 to D45: WP-145 to WP-148
and WP-135b, the two hours that WP-140 gained and the one that WP-142 gained). With four
workers and the order above, about 15 hours to the end of batch 1 (WP-145 and WP-146 run beside
wave 2 and cost no time on the way), 11 for batch 2 (WP-135b and WP-147 are the fifth and sixth
packages of wave 3) and 12 for batch 3 (WP-143 waits for WP-148), plus the orchestrator's
review between waves. Phone and small terminal are not in it.

**The five Low findings of WP-120** (`ui-3.md`) go with the package that touches the file:
UI3-1 (TUI `Space` on a done stage) WP-140; UI3-2 (the NUL text of §10.3) is corrected in
`DESIGN.md` by WP-130; UI3-3 (the item page drops a NUL; one renderer) WP-135, used by WP-137;
UI3-4 (two buttons called "Preview") WP-137; UI3-5 (Help's scroll offers) WP-141. None is
left for later. The three decisions of the review's "For the rework" are D40 (Board Undo
without JavaScript), D42 (the workflow form) and the "Keys (v1.3)" table of §9.

The orchestrator copies this list into `AGENTS.md`, in "Conventions the skeleton set", as the
bullet "M10", which replaces "M9 …" and "Frozen declarations" for the WPs of M10. WP-144 has
already written the lines for WP-135b and WP-145 to WP-148 into that bullet (its "Unfrozen" and "What stays"
items name `DESIGN.md` §3 "what D43 to D45 lift"); the orchestrator keeps them.

---------------------------------------------------------------------------------------------------

### M11 — the owner's second round: a parent tree and a todo's own stages (repositories are M12)

The reason is the owner's feedback of 2026-12-24 (`docs/work/ui-feedback-2.md`: five points, among
them two fixes that were dispatched on their own, WP-151 and WP-152, the second merged). The design, with a
wireframe, the controls and the hooks of every page and view, is `docs/work/ui-rework-2.md`:
**read it first**. The contract is D46 and D47 and the parts of §3, §5, §6, §9, §10, §11 and §12
(Q32–Q42) marked "M11" or "**Changed (M11)**"; **D48 and D49 and Q30 and Q31 were written for
repositories that were never built and are replaced by M12** (below). The rules of §2 hold, and
the rules of M10 hold unless this section lifts them, item by item (below). These hold for every
WP of this milestone:

* **Desktop first.** As in M10: the browser at 1280 and 1920 px and the terminal at 160×45 and
  120×40 are built and looked at first; the phone layout and the small terminal keep working
  (every action reachable, nothing lost, nothing overlapping) and no WP of M11 spends time on
  their look. The compact rules are the ones outside any media query; a WP does not change them
  except where its entry says so.
* **Behaviour changes only as the contract says.** `DESIGN.md` §11 "Changed (M11)" lists every
  test that changes, with the WP that changes it. Any other change to a test is a question for
  the report. A changed assertion is replaced by one that checks what the contract now says,
  and the report names the old and the new invariant.
* **What stays.** A stale save keeps the typed text (409 and 422 draw the form again with
  `data-unsaved`); every write carries the version its author saw (an item's `hash` for every
  value that is edited, each pop-over its own form; for a create that the path is absent; for the
  stage page the item's `hash` and the stage ids it showed); the byte rules of the body codec
  travel with every field that moves beside the text; front ends change the store only through
  `noted_core::ops`; every action works without JavaScript and a script only adds a gesture to a
  form; the CSP; no new dependency, no Node in a Cargo build, the CodeMirror bundle is not
  rebuilt; scripts find markup only by `data-` hooks; `js/core.js` and `window.noted` are
  frozen; Vim is on by default for fine pointers; keys are routed as §9 says; schema 2 and its
  rules (§4.7) hold, and readable damage is never a reason to refuse a write or a transfer;
  "Vim and input" of §10.3 is not edited; the fixtures do not change.
* **What is unfrozen and what is lifted, and only this** (`DESIGN.md` §3 "Changed (M11): what M11
  unfreezes and lifts" has the lists). *Unfrozen:* four routes (`GET /items/{id}/move`, `GET` and
  `POST /items/{id}/workflow`, `POST /items/{id}/workflow/preview`) and one field (`then`) of
  `POST /items`; the fields `was` and `drop`; the modules `pages/{parent_tree,stage_edit}.rs`,
  `css/parents.css` and `js/parents.js` with their lines in `ASSETS`; the hooks of §10.3 "Hooks of
  M11"; the TUI's keys of §9 "M11"; `noted todo stage` and the flag `--own-stages` of `noted add`.
  *Lifted, item by item* (the pattern of D43 to D45): (1) WP-153: the op `ops::replace_stages`
  and `StageDraft`, and the field `NewItem::own_stages` with the lines of `create_item` that read
  it (Q42); (2) WP-154 and WP-156: the routes, fields and hooks above; (3) WP-153, WP-155 and
  WP-160: the TUI keys, the one chooser entry "None, my own stages" in each of the TUI's two
  workflow choosers (WP-155), the CLI command and the flag `--own-stages` of `noted add`
  (WP-153); the value `-` of the field `workflow` of `POST /items` (WP-156). **Not lifted:** no
  dependency, no fixture, no bundle rebuild, nothing of `js/core.js`, no other declaration,
  route, hook, `Cargo.toml` or `Cargo.lock`. A package that needs more than its list stops and
  reports it. **Repositories** (the keys `git`, `git_ref`, `git_path`, `git_web`,
  `repository.rs`, `ops::add_repository`, `POST /items/{id}/repositories`, `noted repo`, the
  TUI's `OpRequest::AddRepository`) were in this list in the first draft of M11 and **are not
  built**: M12 replaces them, with other keys and a new schema (`DESIGN.md` D48 to D53).
* **Shared files have one owner at a time** (the table below). A WP changes a file it does not
  own only where its entry says "the lines that …". **Lines in files that M10 froze:** each page
  package adds, in the first commit of the package, its `pub mod` line to `lib.rs`, its route
  lines to `page_routes` in `app.rs` and, for WP-154, its lines in `ASSETS` and in the two
  `concat!` of `assets.rs`, and nothing else of those files (the precedent is WP-135b and WP-147).
* **Words (Q34).** "Stages" is a todo's own list and "workflow" the ready-made lists of the
  Workflows tab. No tab, flag, route or file is renamed.
* **Upgrade order (Q31).** Superseded: the owner answered Q31 with a **schema 3**, raised in place
  by the first repository, and its order of upgrade is **M12's** (below). No package of M11 raises
  the schema or reads a key that a build before M11 cannot read.
* **Look at it.** As M10: a WP that changes a page runs `noted-server/tests/shots.mjs` on a copy
  of `tests/fixtures/store-v12/` at 1280 and 1920 px, light and dark, with the page's pop-overs
  and drawers open, then at 900 and 1100 px for the desktop layout's edges, then at 390 px light
  only to see that it still works; it looks at every image and names the files. A WP that
  changes a frame looks at the snapshots as rendered and runs its views in a real terminal at
  160×45 and 120×40 with colour, then with `NO_COLOR` and `ui.ascii`, then at 80×24 only to see
  that it still works. A step that could not be run is named. The report says that Safari and
  Firefox were not run (Q13).
* **Report.** As in M9 and M10: every changed test and snapshot with reason and invariant, every
  environment skipped, the browser or terminal looked at, and for a package that adds a hook,
  route or file, where it is declared.

**Order.** At most two WPs run at once and those of one wave own disjoint files (the
orchestrator checks it as for M10; the table below gives each file one owner at a time, and its
chains hold in the order below). WP-151 and WP-152 were dispatched before this design and are
wave 1: WP-152 is merged (`8b0cf49`), WP-151 is in its review round. M11 relies only on their
order: WP-151 is merged before the packages that name it in "After", because it owns lines of
`ops.rs`, `item.rs` and `pages/item.rs`; WP-152's lines of `views/items.rs` are on `main`.
**The owner saw the fixes and a todo's own stages first. The repositories were not built in M11:
he answered Q30 and Q31 on 2026-12-25 with a request for clones and a new schema, and M12
builds them.**

```
fixes      WP-151 | WP-152 (merged) → WP-154 → WP-155
stages     WP-153 → WP-156 (also after WP-154)
preview 1  the owner's: the fixes, and a todo's own stages in the browser, the TUI and the CLI
graph      WP-153 + WP-155 → WP-160 (after preview 1; Q40)
last       WP-154 + WP-156 → WP-161
           WP-155 (+ WP-160) → WP-162 (beside WP-161: other files)
waves      1. WP-151 | WP-152 (merged)
           2. WP-153 | WP-154
           3. WP-156 | WP-155                          → preview 1
           4. WP-160 (only if Q40 keeps it)
           5. WP-161 | WP-162
```

**Preview 1** (after wave 3) was the owner's first look and the place where he decided. The fixes
(big and raw links, the preview graph in the TUI, the parent tree in the browser and in the TUI)
and feature 3 (a todo's own stages: the stage page, `noted todo stage`, the option on create) are
complete in the browser, the TUI and the CLI. The TUI keeps its Stages panel for the edits and
gets only the chooser's entry "None, my own stages"; WP-160 (the graph as a focus) is not in it.
The orchestrator's message with it asked Q30 (what a repository is), Q31 (the upgrade order) and
Q40 (WP-160, droppable). **The answers to Q30 and Q31 replaced the plan for repositories: they
are M12.** Q42 has a default (yes) and is built in waves 2 and 3; a no before WP-153 starts takes
its hour out of each of WP-153, WP-155 and WP-156. If he drops WP-160 (Q40), wave 4 is empty and
WP-161 and WP-162 start after wave 3. No package of M11 reads or writes a repository key.

**Shared files and who owns them, in order**

| File | Owners in order |
|---|---|
| `noted-server/src/{lib,app,assets}.rs` | only the lines named under "Lines in files that M10 froze": WP-154 (`pub mod parent_tree;`, the route `GET /items/{id}/move`, the lines of `parents.css` and `parents.js` in `ASSETS` and in the two `concat!`) → WP-156 (`pub mod stage_edit;`, the four stage routes) |
| `pages/item.rs`, `tests/item_page.rs` | WP-151 (the link lines) → WP-154 (the lines of the Parent pop-over: `parent_entries`, `parent_picker`, `parent_select`, `parent_row`, `save_move` and the redraw of `move_item`, and the cases of §11) → WP-156 (the Stages section's header: the origin line and "Edit stages") |
| `pages/item_edit.rs`, `tests/item_edit.rs` | WP-153 (**one line**: `..Default::default()` at the end of the `NewItem` literal of `new_item()`, line 542, nothing else; `noted-server` does not compile without it once `NewItem::own_stages` exists, and WP-154 cannot add it first because clippy's `needless_update` refuses it while the field is absent. It is the only line that WP-153 and WP-154 share in wave 2, away from the Parent field; the second to merge keeps both hunks, and if git reports a conflict in the literal it keeps WP-154's lines and `..Default::default()` as the last line of the literal) → WP-154 (`parent_choices` and the Parent field of the editor and new-item pages) → WP-156 (the details row "Stages", the button "Create and edit stages", the field `then` of `ItemForm` and the redirect of `create`, the select's last choice and its mapping in `new_item()`, which replaces WP-153's `..Default::default()` by `own_stages: …` because a literal that names all eight fields fails `needless_update`, `workflow_name` for no workflow) |
| `pages/{parent_tree,stage_edit}.rs`, `tests/{parent_tree,stage_edit}.rs` | WP-154, WP-156, each alone |
| `pages/workflows.rs`, `tests/workflows.rs` | WP-156, only the lines that make the editor's markup shareable (visibility and, at most, one parameter); the Workflows page's output and tests do not change |
| `css/parents.css`, `js/parents.js` | WP-154 alone |
| `css/{workflows,stages}.css` | WP-156 (the stage page's rules and the origin line; appended) |
| `tests/{frame,server_security}.rs` | WP-154 → WP-156 (each the lines of its routes) → WP-161 (the cross-page lines) |
| `tests/browser.mjs`, `tests/shots.mjs`, `tests/browser.rs` | WP-161 alone; others only report which cells they expect to change |
| `noted-server/tests/sync_page.rs`, and the `NewItem` literal at line 43 of `tests/browser.rs` | WP-153 (`..Default::default()` in the literal, nothing else; WP-161 owns the rest of `browser.rs`) |
| `noted-core/src/ops.rs` | WP-151 (the link lines) → WP-153 (the lines that declare and re-export `StageDraft` and `replace_stages`, and the lines of `NewItem` and `create_item` for `own_stages`) |
| `noted-core/src/ops/stages.rs`, `tests/replace_stages.rs` | WP-153 alone |
| `noted-core/src/item.rs` | WP-151 (its link lines), alone |
| `noted-tui/src/{app,keymap,worker}.rs`, `tests/architecture.rs` | WP-155 (the one case of `architecture.rs`) → WP-160 (if it runs; the keymap lines of the graph focus) |
| `noted-tui/src/views/items.rs`, `tests/items.rs`, snapshots `items__*` | WP-152 (the preview graph; merged) → WP-155 (`Action::Move`, its row builder and the chooser's one entry "None, my own stages") |
| `noted-tui/src/views/item.rs`, `views/editor.rs` (line 218), `tests/item.rs`, snapshots `item__*` | WP-155 (the one entry of the workflow chooser) → WP-160 (if it runs; the Stages panel: the graph focus, the graph rule) |
| `noted-tui/src/widgets/graph.rs`, `views/workflows.rs` | WP-160 (`graph_step` moves from `workflows.rs` to `graph.rs` with its tests; the Workflows view calls it there) |
| `crates/noted/src/{cli.rs,cmd/todo.rs}`, `tests/todo_stage_commands.rs` | WP-153 (`todo stage`; `cli.rs` also `AddArgs::own_stages`, and the one line of `cmd/items.rs` `add` that reads it) |
| `crates/noted/tests/skeleton.rs`, `README.md` | WP-153 (its lines of `skeleton.rs`; the commands block for `todo stage`) → WP-162 (everything else of the README) |
| `docs/DESIGN.md` | WP-150 (this design); a tier H package edits it only as tier H allows and lists the change in its report; none edits §4.7 (WP-170 replaced its repository bullet, M12) |

**WP-151 — Big and raw links** · Tier **H** · dispatched before this design (the prompt of the
orchestrator is its entry; the finding is in `ui-rework-2.md` §5) · wave 1, running
* Owns: what its prompt says. M11 relies only on this: it merges **before** WP-153 and
  WP-154 start (it owns lines of `ops.rs`, `item.rs` and `pages/item.rs`).
* Size: its own.

**WP-152 — The stage graph in the TUI's todo preview** · Tier **M** · dispatched before this
design · wave 1, **merged** (`8b0cf49`)
* Owns: nothing now. It changed the preview's lines of `views/items.rs` and its snapshots, and
  wrote the sentence of `DESIGN.md` §9 "Items" (a todo's stages are the Item view's graph
  whenever the todo has an edge to draw and the drawing fits the pane's width, else a list).
  WP-155 and WP-160 start from `main` with it, and WP-160 refers to that sentence.
* Size: its own, spent.

**WP-153 — A todo's stages in one write, and `noted todo stage`** · Tier **H** · second review
(a write that replaces whole lists and so can drop history; the version it checks) · wave 2 ·
After: WP-151 merged and this design merged
* Owns: `noted-core/src/ops/stages.rs` (`StageDraft`, `replace_stages`) and, in `ops.rs`, only
  the lines that declare and re-export them and the lines of `NewItem` and `create_item` for
  `own_stages` (Q42); `noted-core/tests/replace_stages.rs` (new);
  `crates/noted/src/cli.rs` and `cmd/todo.rs` (only `todo stage` and its four subcommands, and
  `AddArgs::own_stages`), the one line of `cmd/items.rs` `add` that reads the flag, and the
  `NewItem` literals of `noted-server/tests/{sync_page,browser}.rs` and the one in `new_item()` of
  `noted-server/src/pages/item_edit.rs` (line 542), each `..Default::default()` and nothing else
  (without the last, `noted-server` does not compile on this branch);
  `crates/noted/tests/todo_stage_commands.rs` (new); the lines of `crates/noted/tests/skeleton.rs`
  and the commands block of `README.md` that name the new commands; of `docs/DESIGN.md` only what
  tier H allows, listed in the report.
* Do: D47, `DESIGN.md` §5.4 "Repositories and a todo's stages" (`replace_stages`) and §6 "M11
  commands" (the first block). `replace_stages` is one item write through the shared write path
  that checks `expect`, in the order of the contract: the stages that the draft names by `id`
  keep status and note, new ones are `not_started`, omitted ones go with their needs, the result
  goes through `check_stages`, an empty list is `LastStage`, an unchanged list writes nothing, no
  `stage` event is written and the `state` event is, when the derived state changes, as `change()`
  gives it to every stage op (D47). `noted todo stage add|rename|mv|rm` are one `edit_stages` call each with
  the hash read first (G7). **Own stages (Q42, D47):** `NewItem::own_stages` (default `false`)
  makes `create_item` write a todo with no `workflow` key and one stage "Done" from
  `Workflow::simple()`, reading neither `todo.default_workflow` nor a workflow document, and
  refuses it together with `workflow: Some` (`Invalid`, key `workflow`); `noted add --own-stages`
  implies `--todo` and conflicts with `--workflow`.
* Accept: the cases "Stage page" (core) and "TUI" (CLI) of §11 "Changed (M11)", each line by a
  test; among them the equivalence of a draft and the steps of `edit_stages`, that a stale
  `expect`, a cycle, an unknown id and an empty list write nothing, and that a kept stage keeps
  its status, note and time; and **the events**: a draft that removes the last unfinished stage of
  an open todo finishes it and the batch is the item and its log with exactly one `state` event
  (`open`→`done`) and no `stage` and no `labels` event, a draft that adds a stage to a done todo
  writes `state done→open`, and a draft that keeps the derived state writes the item and no log
  (the batch's paths are asserted, and the log is the one `edit_stages` writes for the same
  change, except that where steps would write a `state` event and its opposite the draft writes
  none); **own stages**: the case "A todo with its own stages" of §11 (core and CLI lines), among
  them that `create_item` with `own_stages` succeeds on a store whose `todo.default_workflow`
  names a workflow that is not there, and that `workflow: Some` with it is refused;
  `readme_commands.rs` and `skeleton.rs` pass with the new lines;
  `store-v12` and `store-basic` have the bytes they had; `git diff --stat` names only owned
  files; the three gates.
* Tests that change: none (§11).
* Look at it: nothing (no page, no frame); the report shows the output of the four commands on a
  copy of `store-v12`.
* Size: **6 h** (the stages op 5 h, the option on create 1 h). It gates WP-155, WP-156 and WP-160.

**WP-154 — The parent tree in the browser** · Tier **H** · second review (a script in the
signed-in origin; the Parent field of the editor page, which holds unsaved text; the 409 and 422
path of the Move pop-over) · wave 2 · After: WP-151 merged (it owns the link lines of
`pages/item.rs`) and this design merged
* Owns: `noted-server/src/pages/parent_tree.rs` (new), `css/parents.css` and `js/parents.js`
  (new), the lines of `pages/item.rs` and `pages/item_edit.rs` that the table gives it (not the last line of the literal in `new_item()`, which is WP-153's), the
  lines that "Lines in files that M10 froze" names, `tests/parent_tree.rs` (new), the cases of
  `tests/item_page.rs` and `tests/item_edit.rs` that §11 lists, and the lines of
  `tests/{frame,server_security}.rs` that name `GET /items/{id}/move`; of `docs/DESIGN.md` only
  what tier H allows, listed in the report.
* Do: `ui-rework-2.md` §2 and D46, `DESIGN.md` §10.2 "Parent tree" and §10.3 "Hooks of M11".
  `parent_tree` is one pure function used in four places (the item page's Move pop-over, the
  editor page's Parent field, the new-item page's Parent field, the page `GET /items/{id}/move`);
  `parent_picker`, `parent_select` and `parent_choices` go. The write is unchanged. The script
  (`parents.js`) adds Find, the live "Chosen" line, the scroll to the chosen row and Cancel's
  restore, and nothing else; the page is complete without it.
* Accept: the case "Parent tree" of §11, each line by a test, among them the bound
  (`MAX_ITEM_ROWS`, with the sentence of each page), lost items under "Lost and found" and
  choosable (a copy of `store-damaged`), the item and its subtree not offered, "Top level" as the
  value `""`, a gone parent as "Unavailable parent (ID)", a 409 and a 422 with the choice ticked
  and nothing written, the wider view's `?q=`, and that the editor and new-item pages post
  `parent` with their form; `node --check js/parents.js`; no `data-pick=parent` and no inline
  script or style in any page; the three gates; the Chromium suite is `#[ignore]`d and WP-161's.
* Tests that change: those that §11 lists for WP-154, each with its old and its new invariant.
* Look at it: `shots.mjs` on a copy of `store-v12`: the item page with the Parent pop-over open,
  with a branch open and with Find typed; the wider view with and without `?q=`; the editor page
  and the new-item page with "Choose…" open; at 1280 and 1920 px, light and dark, 900 and 1100 px,
  and 390 and 320 px only to see that Move is reachable; a store with a branch of depth eight for
  the "in PARENT" line.
* Size: **8 h**.

**WP-155 — The move outline in the TUI** · Tier **M** · wave 3 · After: WP-153 (it declares
`NewItem::own_stages`) and WP-154 merged (WP-152 is on `main`)
* Owns: `noted-tui/src/views/items.rs` (the arm `Action::Move` and a pure row builder in the same
  file, and the workflow chooser's one entry "None, my own stages", Q42), the same one entry in
  the chooser of `views/item.rs` (the `Pending::Workflow` arm), `tests/items.rs`, the lines of `tests/item.rs` that
  hold the case for that chooser's entry, the one case `parent_choice_filters_by_a_literal_case_insensitive_substring`
  of `tests/architecture.rs`, and the `items__*` snapshots that show the prompt.
* Do: `ui-rework-2.md` §2.6, `DESIGN.md` §9 "M11" (the first bullet). The prompt stays a
  `PromptKind::Choice`; the view builds the outline rows; `OpRequest::Move` is unchanged. The
  workflow chooser of a new todo (in `views/items.rs` and in `views/item.rs`) lists "None, my own
  stages" last; choosing it sets `NewItem::own_stages` and no `workflow` (D47).
* Accept: the TUI case of §11 "Changed (M11)" for the outline, each line by a test, including the
  rows of `store-v12` at 160×45 and 120×40, the filter (the literal match over the row as drawn),
  the observed index and hash in the request, and 80×24; no cell reversed, none with a
  background colour; the chooser's entry and the request it sends (§11 "A todo with its own
  stages"); the three gates.
* Tests that change: the case of `architecture.rs` and the `items__*` snapshots with the prompt
  (no snapshot of the workflow chooser exists today; the new case asserts its entry and request).
* Look at it: the Items view with the move prompt open at 160×45 and 120×40 as rendered snapshots
  and in a real terminal, with colour, `NO_COLOR` and `ui.ascii`; 80×24 only that it works.
* Size: **5 h** (the outline 4 h, the chooser's entry in two files 1 h).

**WP-156 — The stage page in the browser** · Tier **H** · second review (a draft that is saved in
one write; the 409 redraw that must not drop a stage the author never saw; the box `drop`; typed
text) · wave 3 · After: WP-153 and WP-154 merged
* Owns: `noted-server/src/pages/stage_edit.rs` (new), the lines of `pages/item.rs`,
  `pages/item_edit.rs`, `pages/workflows.rs`, `css/{workflows,stages}.css` and
  `lib.rs`/`app.rs` that the table gives it, `tests/stage_edit.rs` (new) and the lines of
  `tests/{frame,server_security}.rs` that name its routes; of `docs/DESIGN.md` only what tier H
  allows.
* Do: `ui-rework-2.md` §3, D47, `DESIGN.md` §10.2 "The stage page" and §5.6. The page is the
  workflow editor of D42 for one todo's stages with the item's `hash` and one `was` per stage
  drawn: the same markup and the same `js/dag.js` (unchanged: it finds `form[data-draft]` and
  `[data-dag]` and posts to the form's action plus `/preview`), the statuses read-only, no
  description editor, "What saving does" and the box `drop`. If sharing the editor's markup needs
  more than visibility and one parameter in `pages/workflows.rs`, the package stops at that point
  and either reports it or writes its own card markup in `stage_edit.rs` and says so; the
  Workflows page's output does not change. Reached from the item page's Stages header, the
  editor page's details column and "Create and edit stages" on the new-item page. **Own stages
  (Q42, D47):** the new-item page's workflow select gets the last choice "None, my own stages"
  (value `-`), `new_item()` maps it to `NewItem::own_stages` (a note with it is 422), the stage
  page of a todo with no workflow says "These stages belong to this todo." (`data-origin`), the
  item page's Stages header says "Own stages" for it, and `workflow_name` of the editor page
  says "None" instead of the store's default workflow when the todo has no workflow (today it
  names the default, `item_edit.rs:144-151`, which would be false for such a todo).
* Accept: the case "Stage page" of §11 (the page), each line by a test, among them: a stale save
  is 409 with the draft and the current statuses, a stage added elsewhere comes back as a card
  and a stage removed elsewhere is named; a save that drops a stage with history needs `drop`;
  the preview writes nothing; a note is 404; the no-script form works; `then=stages` redirects;
  the item page's per-stage forms are unchanged; the browser lines of "A todo with its own stages"
  of §11; the Workflows page's tests pass unchanged; the three gates.
* Tests that change: none beyond §11's list for the item page's Stages header (the new button
  only); `tests/workflows.rs` does not change.
* Look at it: `shots.mjs` on a copy of `store-v12`: the stage page of a todo with a note and a
  stage in progress (the `drop` box and the effects list showing), of a todo with a chain, of a
  todo with one stage; the item page's Stages header; the editor page's details row; the new-item
  page's second button and the select with "None, my own stages" open; at 1280 and 1920 px,
  light and dark, 900 and 1100 px, 390 and 320 px only that every action is reachable.
* Size: **10 h** (the page 9 h, the option on create 1 h).

**WP-157a, WP-157b, WP-158 and WP-159 — repositories: never dispatched, replaced by M12.** The
first plan for repositories (a reference only, stored as schema 2 content, no `git`: the stored
format of WP-157a, the checks and ops of WP-157b, the browser card of WP-158, the TUI and the CLI
of WP-159) was not built. The owner's answers of 2026-12-25 (Q30: clone it; Q31: a new schema is
fine if a store is migrated) replace it, and **M12 builds repositories as WP-171 … WP-180**: the
stored format is WP-172b, the ops WP-173, the TUI WP-177a and WP-177b, the browser WP-178 and the
CLI WP-176. The four entries are removed so that nobody builds from them; the numbers WP-157a to
WP-159 are not used again.

**WP-160 — The stage graph as a focus in the TUI** · Tier **M** · wave 4, after preview 1 · After:
WP-153 and WP-155 merged · droppable (Q40, decided at preview 1; feature 3 is complete in the TUI
without it)
* Owns: `noted-tui/src/views/item.rs` (the Stages panel), `widgets/graph.rs` and the lines of
  `views/workflows.rs` that hold `graph_step` (moved, with their tests), the keymap lines of the
  focus, `tests/{item,workflows}.rs` (the cases that move) and the `item__*` snapshots of the
  Stages panel.
* Do: `ui-rework-2.md` §3.2 (TUI), `DESIGN.md` §9 "M11" (the second bullet). `Tab` moves between
  the list and the graph, the arrows and `hjkl` walk along the edges, and the list's keys act on
  the focused node; the graph is drawn by the rule of `DESIGN.md` §9 "Items" (WP-152, merged:
  an edge to draw and a drawing that fits the width), which the Item view already follows, so
  where none is drawn there is no focus. Every edit stays one `edit_stages` request with the hash as drawn;
  the compact view is v1.2's.
* Accept: the case "Stage graph" of §11, each line by a test; the moved `graph_step` tests keep
  their assertions and pass in `widgets/graph.rs`; snapshots at 160×45 and 120×40; the three
  gates.
* Tests that change: the `item__*` snapshots of the Stages panel; the `graph_step` tests move.
* Look at it: the Item view's Stages panel with the graph focused, at 160×45 and 120×40 as
  rendered snapshots and in a real terminal, with colour, `NO_COLOR` and `ui.ascii`; 80×24 only
  that it works.
* Size: **5 h**.

**WP-161 — The browser suite for the two features** · Tier **M**, written by a model that
wrote none of WP-154 and WP-156 (as WP-142) · wave 5 · After: WP-154 and WP-156 merged
* Owns: `noted-server/tests/{browser.mjs,shots.mjs,browser.rs}` and the cross-page lines of
  `tests/{frame,server_security}.rs`.
* Do: the cells `parent.tree.*` (open a branch, Find, choose, Cancel restores only the radio, the
  Find text and the folds, keyboard only, 320 px still reaches Move), `stages.page.*` (add, rename,
  need, remove with `drop`, preview, a stale save, no script; a todo made with "None, my own
  stages"); `chooseParent` and `parentPop` read the tree (§11). Both families run in a store of
  their own making. The cells `repo.*` of the first plan are not here: M12's WP-180 writes them.
* Accept: with Chromium, the opt-in suite is green, every new cell fails when the feature is
  broken (named: the three mutations the package tried); without Chromium the report says so and
  the cells pass `node --check`; the default gates are unchanged and need no Node.
* Tests that change: `browser.mjs` lines 2339 to 2352 and what reads `[data-pick=parent]` (§11).
* Look at it: the images the suite writes, at 1280 and 1920 px, light and dark; the report names
  every browser it could not run (Safari, Firefox: Q13).
* Size: **7 h** (the `repo.*` cells that made it 9 are WP-180's).

**WP-162 — The last look and the README** · Tier **M** · wave 7, beside WP-161 · After: WP-154,
WP-155 and WP-156 merged and, if it was built, WP-160
* Owns: `README.md` (all but the commands block) and nothing else; a defect that it finds in a file
  that another package owns is reported with the exact place, not fixed.
* Do: the README's text for the tree and a todo's own stages (Q34's words); a look at every frame
  that M11 changed at 160×45, 120×40 and 80×24 with colour, `NO_COLOR` and `ui.ascii`, and at
  every page at 1280 and 1920 px, light and dark. Repositories are M12's WP-179, which writes
  their README text and the order of upgrade.
* Accept: `readme_commands.rs` passes; each claim of the README about M11 is shown by a command
  whose output the report quotes; the report lists what it looked at by file name and what it
  could not run; the three gates.
* Tests that change: none.
* Look at it: as above.
* Size: **4 h**.

**Sizes.** Agent hours of one worker (reading, building, looking, the gates), not elapsed time:
WP-153 6, WP-154 8, WP-155 5, WP-156 10, WP-160 5, WP-161 7, WP-162 4: **45 hours** of work in all
(WP-151 is sized by its own prompt; WP-152 is merged), of which **5 are the stage graph in the TUI**
(WP-160, droppable). The first plan sized the repositories (WP-157a to WP-159) at 26 hours; M12
sizes them again, at 81 with the clone and the schema. With two workers and the order above, the
longer package of each wave sets the time: wave 2 about 8 hours (the rest of wave 1 once WP-151 is
merged) and wave 3 10, so **preview 1 comes after about 18 hours**; then wave 4 5 (WP-160, if it
runs) and wave 5 7, which is **12 more**, 30 in all, plus the orchestrator's review between waves.
Phone and small terminal are not in it.

WP-150 has written the bullet "M11" of `AGENTS.md` (after "M10"): what is unfrozen and lifted,
what stays, the look and the report, in short; the orchestrator keeps it.

### M12 — cloned repositories (the owner's answers to Q30 and Q31)

The reason is the owner's answers of 2026-12-25 (`docs/work/ui-feedback-2.md`, quoted at Q30 and
Q31 of `DESIGN.md` §12): a repository is "a git-cloneably URI (either HTTP(s), SSH, or GH CLI
identifier + possibly a branch)" that `noted` should **clone**, keeping the reference; and a new
schema is fine **if a present store is migrated**. M11's plan for repositories (a reference only,
schema 2, no `git`: WP-157a, WP-157b, WP-158, WP-159) was never built and is **replaced** by this
milestone; M11 keeps the packages that were built (WP-151 … WP-156, WP-160 … WP-162). The design,
with what was tried with `git`, the threat table, the wireframes and the cost of each package, is
`docs/work/repositories.md`: **read it first**. The contract is D48–D53 and the parts of §3, §4.2,
§4.7 (one bullet), §5, §6, §9, §10, §11 and §12 (Q30, Q31, Q43–Q51) marked "M12" or "**Changed
(M12)**". The rules of §2 hold, and the rules of M10 and M11 hold unless this section lifts them,
item by item (below). These hold for every WP of this milestone:

* **Desktop first.** As in M10: the browser at 1280 and 1920 px and the terminal at 160×45 and
  120×40 are built and looked at first; the phone layout and the small terminal keep working
  (every action reachable, nothing lost, nothing overlapping) and no WP of M12 spends time on
  their look. A WP changes a compact rule only where its entry says so.
* **Behaviour changes only as the contract says.** `DESIGN.md` §11 "What changes in the present
  tests (M12)" lists every test that changes and the invariant that holds after it; WP-171 owns
  them all (it runs the search again and names any further hit). Any other change to a test is a
  question for the report. A changed assertion is replaced by one that checks what the contract
  now says, and the report names the old and the new invariant.
* **What stays.** What M10 and M11 say stays, and these six rules of `repositories.md` §1 are the
  ones a review attacks first: **R1** `git` runs only on an explicit command or key (never from
  sync, opening a store, starting the TUI, drawing a page or `noted serve`); **R2** a clone is
  not store data: its path, its commit and its state are never written to the store or synced
  (only the reference and the pin are); **R3** an address, a reference and a pin are untrusted
  wherever they are used, also when they were stored by another device; **R4** `noted` never
  deletes, resets, cleans or edits anything in a clone but its own `.new-ITEMID-RID`, and never
  runs `push`, `commit`, `merge`, `rebase`, `pull`, `reset`, `clean`, `stash`, `gc` or a `config`
  write; **R5** the pin moves only when a person asks (`noted repo update`, the TUI's `u`); **R6**
  the browser shows what is stored, runs no `git`, writes no pin and cannot know whether a clone
  exists. Also: every write carries the version its author saw (an item's `hash`; for a pin the
  `hash` of the item as the front end showed it, checked once at the end of a `git` run that took
  minutes); a stale save keeps the typed text (409 and 422 draw the form again with
  `data-unsaved`); front ends change the store only through `noted_core::ops`; every browser action
  works without JavaScript and a script only adds a gesture to a form; the CSP; the TUI does store
  and process work only through an `Effect` and a worker, never inside `update`; readable damage
  is never a reason to refuse a write or a transfer (a stored address that fails its check is
  read, shown, written back byte for byte, and listed by `doctor`); `js/core.js` and `window.noted`
  are frozen; the CodeMirror bundle is not rebuilt; no Node in a Cargo build; the fixtures do not
  change.
* **What is unfrozen and what is lifted, and only this** (`DESIGN.md` §3 "Changed (M12): what
  M12 unfreezes and lifts" has the lists; `repositories.md` §14 has them with the package that
  declares each). *Unfrozen:* (1) the crate `noted-git` (a new workspace member; the only code
  that starts `git`; one dependency line in `crates/noted/Cargo.toml` and in
  `crates/noted-tui/Cargo.toml` and one package line in `Cargo.lock`; **no external crate**:
  `rustix` and `thiserror` are already in `[workspace.dependencies]`), WP-174a; (2)
  `noted-core/src/repository.rs`, its `pub mod` line and the eleven constants of `limits.rs`,
  WP-172a (a twelfth, `CLONE_MAX_SIZE_CEILING`, was lifted for the second fix of WP-174a); (3) `Resource::{git, git_ref, git_pin, kind, repository}`, `ResourceKind`,
  `Item::needs_schema_3`, `config::SCHEMA = 3` and the levels of `store::required_schema`
  (WP-171, WP-172b); the two variants that gain fields, `StoreError::NeedsSchema { path, needs,
  states }` and `SyncError::Inconsistent { path, needs, server }` (WP-171); (4) `ops::{add_repository,
  edit_repository, pin_repository}` with `NewRepository`, `RepositoryPatch` and `PinChange`
  (WP-173); (5) the routes `POST /items/{id}/repositories` and `POST
  /items/{id}/repositories/{rid}`, `pages/repositories.rs`, the hooks `data-repo`, `data-clone`,
  `data-copy` and `data-pin` (§10.3 "Hooks of M12"), and the lines of `css/item.css` and
  `js/ui.js` (WP-178); (6) the CLI's `noted repo` with six subcommands (WP-176); (7) the TUI's
  `OpRequest::{AddRepository, EditRepository}` (WP-177a), `Effect::{Git, CancelGit}`,
  `Msg::{GitProgress, GitDone}`, `gitjob.rs` and the keys of §9 "Resources (M12)" (WP-177b); (8)
  who owns which shared file at which time (the table below). *Lifted, item by item* (the pattern
  of D43 to D45 and D46 to D49): (a) the keys `git`, `git_ref`, `git_pin` of `[[resources]]`, a
  stored format (WP-172b); (b) the classifier of `store::required_schema`, `ops::schema`,
  `config.rs`'s constants and the engine sites of `noted-sync` that name "schema 2" (WP-171);
  (c) **§4.7**, which M11 closed: WP-170 has replaced its bullet "Git resources (M11, D48)" by
  "Schema 3 and repositories (M12, D50)", and no package edits it again; (d) a new crate and its
  package line of `Cargo.lock` (WP-174a); (e) **`noted-core/src/store/watch.rs`**, closed since M9:
  the paths that the store's watcher watches and only those, so that a clone under `.noted/` costs
  no inotify watch (WP-174a; Q51). **Not lifted:** no external dependency, no fixture (a
  test makes a repository with `ops::add_repository` on a copy of `store-v12` or `store-basic`,
  and a schema 3 store by editing the `noted.toml` of a copy), no bundle rebuild, nothing of
  `js/core.js`, no other declaration, route, hook, `Cargo.toml` or `Cargo.lock` line. A package
  that needs more than its list stops and reports it. **Tests that read `DESIGN.md`:**
  `item_format.rs` and `config.rs` find their blocks by marker lines, which WP-170 kept (§4.2
  has a fourth block, the repository, after "The table has `git` where a link has `url`:"; no
  test read it before WP-172b, which adds the fourth comparison).
* **`git` in tests.** Every case runs without a network and a terminal. The tests of `noted-git`
  that show the hardening run a **real `git`** (2.30 or newer, on `PATH`) against a repository
  that they make in a temporary directory with `git` itself; where `git` is missing they **fail**
  with `these tests need git 2.30 or newer on PATH` (an `#[ignore]` would hide the one layer that
  shows the hardening works). They use `RealGit::for_tests`, which no source outside
  `noted-git/tests` may name (`boundary.rs` reads them). A test never runs `git` against a real
  host, never reads the developer's `~/.gitconfig` (a temporary `HOME`, `GIT_CONFIG_NOSYSTEM`),
  and never leaves a child process (`killall` and `pkill` are not used; a child is stopped
  through its process group by the code under test, which the test checks). Two cases are
  `#[ignore]`d with their reason: `network_clone` (the internet) and the compatibility case with
  the older binary (`NOTED_V12`).
* **Where M12 starts.** M12 is dispatched after M11's design, and a package starts when the M11
  packages that own lines of its files are merged (the tables list each file's owners in order):
  WP-171 and WP-172a after WP-151 and WP-153 (`ops.rs`, `item.rs`, `skeleton.rs`); WP-177a after
  WP-155 and, if it runs, WP-160 (`views/item.rs`, `app.rs`, `keymap.rs`); WP-178 after WP-154
  and WP-156 (`pages/item.rs`, `lib.rs`, `app.rs`, `assets.rs`); WP-180 after WP-161
  (`browser.mjs`); WP-179 after WP-162 (`README.md`). Nothing of M12 changes a file that an M11
  package still has open. If M11 is on `main` when M12 starts, none of this waits.
* **Shared files have one owner at a time** (the table below). A WP changes a file it does not
  own only where its entry says "the lines that …". **Lines in files that M10 froze:** the page
  package adds, in its first commit, its `pub mod` line to `lib.rs`, its route lines to
  `page_routes` in `app.rs` and its lines in `ASSETS` where it has any, and nothing else of
  those files (the precedent of WP-135b, WP-147 and WP-154).
* **Words (Q34).** "Repository" is the kind of resource; "clone" is the working copy on one
  device, which `noted` makes on request; the "pin" is the commit that the reference names, as
  stored, and the clone may be at another one (`repositories.md` §7.5 says what a device shows
  then). "Stages" and "workflow" are as in M11. No tab, flag, route or file is renamed.
* **Upgrade order (Q31).** The first repository raises the store to schema 3 and an older build
  refuses such a store whole, with a plain sentence (`repositories.md` §4.3, §13). The message of
  the orchestrator that hands the owner **preview 1**, which can add a repository, begins with
  this: every `noted serve` and every device that syncs with it must run an M12 build, and every
  older `noted` process on the store must be stopped, before the first repository is added; try
  `noted repo add` on a **copy** of the store first; nothing is converted and nothing is lost,
  and `noted doctor` says which schema a store has (the words are `repositories.md` §13; WP-179
  writes them into the README). Nothing fences an older process that is already running.
* **Look at it.** As M10 and M11: a WP that changes a page runs `noted-server/tests/shots.mjs` on
  a copy of `tests/fixtures/store-v12/` (with a repository made by `ops::add_repository`) at 1280
  and 1920 px, light and dark, with the page's pop-overs open, then at 900 and 1100 px for the
  desktop layout's edges, then at 390 px light only to see that it still works; it looks at every
  image and names the files. A WP that changes a frame looks at the snapshots as rendered and
  runs its views in a real terminal at 160×45 and 120×40 with colour, then with `NO_COLOR` and
  `ui.ascii`, then at 80×24 only to see that it still works. A package that runs `git` says which
  commands it ran against which local repository and shows their output. A step that could not
  be run is named. The report says that Safari and Firefox were not run (Q13).
* **Report.** As in M9 to M11: every changed test and snapshot with reason and invariant, every
  environment skipped, the browser or terminal looked at, the version of `git` that the real-`git`
  tests ran with, and for a package that adds a hook, route or file, where it is declared.

**Order.** Two to three WPs run at once and those of one wave own disjoint files (the
orchestrator checks it as for M10; the table below gives each file one owner at a time, and its
chains hold in the order below). A wave starts when the packages that it names in "After" are
merged, not when the previous wave is complete.

```
schema     WP-171 + WP-172a → WP-172b → WP-173
git        WP-172a → WP-174a → WP-174b
actions    WP-173 + WP-174b → WP-175 → WP-176                      → preview 1
browser    WP-173 → WP-178 → WP-180
TUI        WP-173 → WP-177a ;  WP-175 + WP-177a → WP-177b
last       WP-176 + WP-177b + WP-178 → WP-179 | WP-180 (after WP-178)   → preview 2
waves      1. WP-171 | WP-172a
           2. WP-172b | WP-174a
           3. WP-173 | WP-174b
           4. WP-175 | WP-178 | WP-177a            (WP-178 and WP-177a run no git)
           5. WP-176 | WP-177b                      → preview 1 after WP-176
           6. WP-179 | WP-180                       → preview 2
```

**Preview 1** (after WP-176) is the first build that can add a repository, and its message begins
with the upgrade rule above. The owner can **add a repository and clone and update it from the
command line**: `noted repo add | edit | clone | update | status | path`, `noted show`, `noted
unlink`, `noted doctor`, schema 3, and whatever of the browser card (WP-178) and the TUI panel
(WP-177a) is merged; the TUI's `c`, `u` and `s` (WP-177b) come in the same wave and are in the
preview if merged. The message also asks Q43 to Q47 (each has a default and none blocks; Q48 to Q51 were sent earlier, below) and says
that `noted repo add` is the step that raises his store. The critical path to it is WP-172a (6)
+ WP-172b (7) + WP-173 (6) + WP-175 (8) + WP-176 (6) = **33 agent hours** after the design, with
WP-171, WP-174a and WP-174b beside it (about 35 with the longer package of each wave), plus the
orchestrator's reviews between waves. I do not see a shorter way to a clone from the command
line: it needs the format (172b), the one write (173), the actions (175) and the commands (176).
Between wave 2 and wave 3 `Resource` can carry the three keys and no op writes them: a store
that holds a repository by a hand edit shows it as a link with an empty address in the front ends
for that window, and no preview is made inside it.

**Preview 2** (after WP-180) is everything and the README. Wave 6 is the last look and the
suite. If the owner answers a question of the list against its default, the cost is in the table
of questions below. **Q48 to Q51 change a package that has not started when the design merges**, so
the orchestrator sends them with the merge of this design: **Q50** (an `http://` address: one row of
WP-172a, wave 1), **Q48** (the one that changes the stored format, a key in WP-172b), **Q51**
(the store's watcher, WP-174a) and **Q49** (the user's own filters, WP-174b and WP-175), each with
its default, so that a "no" costs the hours of the table and not a rework. Q43 to Q47 touch only
WP-175, WP-176 and WP-177b (Q44 also the one function `clone_dirs` of WP-172a, which reads the
directory, and the watcher of Q51) and are asked with preview 1, and none blocks.

**Second review.** WP-171, WP-172a, WP-172b, WP-174b (with WP-174a), WP-175 and WP-178 are
reviewed by a second model, in the way of M10 and M11: **WP-172a** for an address that must never
become an option of `git`, **WP-174b** for the processes and the hostile repositories, **WP-175**
for what `noted` does to a clone, **WP-178** for an address typed by a user and a script that
copies a command. WP-180 is written by a model that wrote none of WP-178.

**Shared files and who owns them, in order**

| File | Owners in order |
|---|---|
| `noted-core/src/{config,store/mod}.rs`, `ops/schema.rs`, `tests/schema.rs` | WP-171 (the schema lines, the two variants) → WP-172b (`store/mod.rs`: the classifier's level 3 only) |
| `noted-core/src/ops.rs` | WP-171 (the lines of `commit` that read the schema, and the one pattern at line 1687) → WP-172b (only the lines that build a `Resource`: the three keys as `None`) → WP-173 (`NewRepository`, `RepositoryPatch`, `PinChange`, the three ops, the refusals in `set_archive` and `edit_resource`) |
| `noted-core/src/{item,merge/item}.rs`, `ops/{files,labels}.rs` (the lines that build a `Resource`), `tests/{item_format,merge_items}.rs` | WP-172b alone |
| `noted-core/src/{lib,limits,repository}.rs`, `tests/repository.rs` | WP-172a alone (in `lib.rs` the one line `pub mod repository;`) |
| `noted-core/tests/repositories.rs` | WP-173 alone |
| `noted-sync/src/{engine,conflicts,clone,remote}.rs`, `engine/checkpoint.rs`, `tests/{schema,sync,files,transport}.rs`, `noted-server/tests/sync_api.rs`, `noted-server/src/api.rs` (only if the constants are not enough) | WP-171 (the schema sites and the tests of §11 "What changes in the present tests (M12)") → WP-172b (the new cases in `noted-sync/tests/{schema,sync}.rs`) |
| `crates/noted-git/**` | WP-174a (`Cargo.toml`, `lib.rs`, `env.rs`, `text.rs`, `fake.rs`, the stubs of `real.rs`, `inspect.rs`, `clone.rs`, `update.rs`, `tests/{calls,env,clean,boundary}.rs`) → WP-174b (`real.rs`, `tests/real_git.rs`, the `RealGit` lines of `boundary.rs`) → WP-175 (`inspect.rs`, `clone.rs`, `update.rs`, `tests/actions.rs`, the action cases of `real_git.rs`) |
| `Cargo.lock`, `crates/noted/Cargo.toml`, `crates/noted-tui/Cargo.toml` | WP-174a alone (one dependency line in each manifest, one package line) |
| `noted-core/src/store/watch.rs`, `noted-core/tests/watch.rs` (new) | WP-174a alone (the watched paths, `repositories.md` §5.1a; no public item) |
| `crates/noted/src/{main,cli}.rs`, `cmd/{repo,doctor,items,archive}.rs`, `tests/{repo_commands,files_commands,skeleton}.rs` | WP-171 (`cmd/doctor.rs`: line 165 and the line that names the store's schema) → WP-176 (everything else; `main.rs`: the `mod repo;` line and the schema notice) |
| `noted-tui/src/{app,keymap,worker,lib}.rs`, `tests/architecture.rs` | WP-177a (`OpRequest::{AddRepository, EditRepository}`, their arms of `perform`, `Snapshot::clone_dirs`) → WP-177b (`Effect::{Git, CancelGit}`, `Msg::{GitProgress, GitDone}`, `gitjob.rs` with its `pub mod` line in `lib.rs`, the keys `c`, `u`, `s`, `p`, `y`, `Stop git`) |
| `noted-tui/src/views/{item,items}.rs`, `tests/{item,items,resources}.rs`, snapshots `item__*` | WP-177a (the panel's rows, the keys `g`, `r`, `e`, `d`, the empty line, `links()`) → WP-177b (the state line, the keys of the git worker) |
| `noted-server/src/{lib,app,assets}.rs` | WP-178, only the lines named under "Lines in files that M10 froze" (`pub mod repositories;`, the two routes) |
| `noted-server/src/pages/{repositories,item,activity}.rs`, `css/item.css`, `js/ui.js`, `tests/{repositories,item_page,frame,server_security}.rs` | WP-178 alone (in `item.rs` and `activity.rs` the lines that tell the kinds apart, in `ui.js` the handler of `data-copy`, in `frame.rs` and `server_security.rs` the lines that name its routes) |
| `noted-server/tests/{browser.mjs,shots.mjs,browser.rs}` | WP-180 alone; others only report which cells they expect to change |
| `README.md` | WP-176 (the commands block: the lines that name `repo`) → WP-179 (everything else) |
| `docs/DESIGN.md` | WP-170 (this design); a tier H package edits it only as tier H allows and lists the change in its report; none edits §4.7 |

**WP-171 — Schema levels: schema 3 is a number and a classifier line** · Tier **H** · second
review (what an older build does with a raised store; what sync refuses) · wave 1 · After: this
design, WP-151 and WP-153 merged
* Owns: `noted-core/src/{config,ops,store/mod}.rs` and `ops/schema.rs` (the schema lines only; in
  `ops.rs` the lines of `commit` that read the schema and the one pattern at line 1687);
  `noted-sync/src/{engine,conflicts,clone,remote}.rs` and `engine/checkpoint.rs` (the sites that
  name "schema 2", the two variants' fields and the `Noted-Schema` header); `noted-server/src/api.rs`
  only if the constants are not enough; `crates/noted/src/cmd/doctor.rs` (line 165 and the line
  that names the store's schema); the tests that §11 "What changes in the present tests (M12)"
  names, and `noted-core/tests/schema.rs`, `noted-sync/tests/{schema,sync,files,transport}.rs`,
  `noted-server/tests/sync_api.rs`; of `docs/DESIGN.md` only what tier H allows, listed in the
  report, and never §4.7.
* Do: D50, `DESIGN.md` §4.7 "Schema 3 and repositories" and `repositories.md` §4 (the sites are
  listed in §4.2 there, by file and line). `SCHEMA` is 3 and `MIN_SCHEMA` stays 1; the sentence of
  `StoreError::Schema` is built from the constants (`supports schemas 1 to 3`);
  `required_schema` returns a **level** (1, 2 or 3; the classifier knows no key of level 3 yet,
  and a test-only hook stands in for one until WP-172b, owned by this package and removed by
  WP-172b); `ops::schema::raise` raises to the highest level any doc of the batch needs and never
  down; `raise_schema` (`doctor --fix`) raises to the highest level any doc of the store needs;
  `check_schema` and `inconsistent_docs` compare levels; `StoreError::NeedsSchema { path, needs,
  states }` and `SyncError::Inconsistent { path, needs, server }` with messages built from the
  fields (**the same bytes as today for a level-2 doc**); the engine's checks (`check_info`,
  `check_capacity`, the blob collection and the push) read "needs more than the store declares"
  and not "is 2"; the client sends `Noted-Schema: 3` and says `the local store has schema 3; the
  server supports up to 2; update the server` against an older server before any transfer;
  `Info` states `max_schema: 3`; `doctor` prints `needs schema 3 and noted.toml says 2` for a
  level-3 doc and the old text for level 2. The README sentence and the schema notice of the CLI
  are WP-179 and WP-176's. **Nothing in a present store changes:** no op writes level 3 until
  WP-173.
* Accept: the case "Schema levels" of §11 "Changed (M12): the tests of M12", each line by a test;
  every test of §11 "What changes in the present tests (M12)" changed and named in the report
  with its old and its new invariant, and the search for others repeated (its output in the
  report); the messages of a level-2 doc are the same bytes (`v12_commands.rs:315`,
  `noted-server/tests/files.rs:215` and `sync_api.rs:191` are not edited); the three fixtures
  have the bytes they had; the three gates.
* Tests that change: the list of §11 "What changes in the present tests (M12)", nothing else.
* Look at it: nothing (no page, no frame).
* Size: **6 h**. It gates WP-172b.

**WP-172a — The pure part: checks, limits and `repository.rs`** · Tier **H** · second review (an
address that must never become an option of `git`) · wave 1 · After: this design, WP-151 and
WP-153 merged
* Owns: `noted-core/src/repository.rs` (new) with the one line `pub mod repository;` in `lib.rs`,
  the eleven constants of `limits.rs`, `noted-core/tests/repository.rs` (new); of `docs/DESIGN.md`
  only what tier H allows, listed in the report, and never §4.7.
* Do: D49, `DESIGN.md` §4.2 "Repository resources" (rule 2, the table of forms and refusals), §5.1
  (the constants), §5.4 "Repositories (M12)" (the pure part) and `repositories.md` §6.2 and §8.2:
  `AddressKind`, `RepoInput::parse` (the first `#` splits the branch), `check_address`,
  `check_ref`, `check_pin`, `Repository` with `kind`, `clone_address` (`OWNER/REPO` is GitHub over
  HTTPS, Q43), `host`, `clone_command`, `git_command`, `shell_quote`, `clone_dir_name` and
  `clone_dirs` (the one function with a `readdir`). Pure and without a process, except the one
  cross-check test. The type `Resource::repository()` is WP-172b's (it needs the fields); the
  checks take strings, so nothing here waits for the format.
* Accept: the case "The pure part" of §11, each line by a test: every form of the table accepted
  with its kind and every refusal with its sentence (a leading `-`, a user name or password in
  `http(s)` and `git://`, `file`, `ext::`, `git+ssh://`, a bare path, a control character, `\`,
  a space, an empty host, a host that starts with `-`, a port out of range, brackets that do not
  close, an over-long value); the **cross-check with real `git`** (`git check-ref-format
  --branch` on every accepted ref and every ref of the experiment list that git refuses; a name
  of exactly 40 and of 64 hex digits is refused by ours);
  `shell_quote` read back by `sh -c 'printf %s ARG'`; `clone_command` and `git_command`
  character for character; the eleven constants have the values of §5.1; the three gates.
* Tests that change: none.
* Look at it: nothing.
* Size: **6 h**.

**WP-172b — The stored format and its merge** · Tier **H** · second review (a stored format, the
classifier, the merge) · wave 2 · After: WP-171 and WP-172a merged
* Owns: `noted-core/src/item.rs` (the format), `store/mod.rs` (the classifier's level 3 only; the
  test-only hook of WP-171 goes), `merge/item.rs`, the lines of `ops.rs`, `ops/files.rs` and
  `ops/labels.rs` that build a `Resource` (the three keys as `None`, nothing else),
  `noted-core/tests/{item_format,merge_items,schema}.rs` and `noted-sync/tests/{schema,sync}.rs`
  (the cases below); of `docs/DESIGN.md` only what tier H allows, listed in the report, and never
  §4.7.
* Do: D48, `DESIGN.md` §4.2 "Repository resources" and §5.2 and `repositories.md` §3.
  `Resource::{git, git_ref, git_pin}` and their reader and writer (the key order of §4.2; `url`
  is empty for a repository), `Resource::kind` and `ResourceKind` (the one `match`: `file`, else
  `git`, else link), `Resource::repository()`, `Item::needs_schema_3`, the rules of
  `Item::validate` (two problems of a repository: two of `url`, `file`, `git`; an archive on a
  repository; **there is no address check in `validate`**; **level 3 is "the resource has `git`"
  and a `git_ref` or `git_pin` with no `git` stays in `extra` as today (R170-9): the reader reads
  the two keys as the repository's only when `git` is present**;
  a stored address that fails its check is read, shown and written back byte for byte), the
  classifier's level 3 (the pre-filter finds `git`, `Item::parse` decides), `same_resource` and
  `merge_resource` (**the triple `(git, git_ref, git_pin)` merges as one scalar**; a result with
  two kinds or none is unmergeable and both copies are kept). **Sync:** nothing changes (the item
  travels; a push collects only `archive` and `file` blobs), shown by a round trip. The tests of
  WP-171 that used the hook now write a real repository, by hand, from the fourth block of §4.2.
  **The places that tell kinds apart:** WP-172b searches `crates/*/src` for them (`.file.is_some()`
  and the like; at least `ops.rs:1307`, `:1396`, `merge/item.rs:246`, `pages/item.rs:910-1013`,
  `views/item.rs:1051`, `app.rs:1725`), lists each in the report with the WP that moves it to
  `kind()` (WP-173, WP-177a, WP-178), and changes only those in its own files.
* Accept: the case "Format and merge" of §11, each line by a test: the fourth block of §4.2
  parses and is written back as it is, `Resource::kind` is `Repository`, `needs_schema_3` is
  false for a link, a file and an item whose title or body says `git` or a GitHub address; the
  two problems of `validate` and no other; **a link with `git_ref = "x"` and no `git` parses,
  validates, is not level 3, keeps both keys when written and leaves a schema 1 or 2 store
  `Consistent`**; the key order; an unknown key survives; the
  classifier finds a quoted key `"git"` and an inline table; `merge3` gives both of two sides that
  edit different keys (title and branch), one triple and the conflict record when two sides edit
  the triple differently, and is unmergeable for a whole-file edit that gives a resource two
  kinds; a sync round carries a repository (item only, no `has_blob` call) byte for byte; a store
  at schema 2 plus a repository is `Inconsistent` until `doctor --fix`; an item whose stored `git`
  is `--upload-pack=…` or a `file://` address is read, `validate` reports nothing for it and
  `Store::write` and a sync round carry it byte for byte; the compatibility case with the
  older build (`NOTED_V12`, `#[ignore = "requires NOTED_V12 …"]`: a store at 3 opened by a v1.2
  binary, which says `the store has schema 3; this version of noted supports schemas 1 and 2`),
  shown or reported as not run, with why; the fixtures have the bytes they had; the three gates;
  `cargo +1.88 build --workspace --locked`.
* Tests that change: the literals that build a `Resource` gain the three keys as `None`;
  `item_format.rs` gains a fourth comparison and changes no assertion.
* Look at it: nothing.
* Size: **7 h**. It gates WP-173.

**WP-173 — The three ops** · Tier **M** · wave 3 · After: WP-172b merged
* Owns: the lines of `noted-core/src/ops.rs` that the table gives it (`NewRepository`,
  `RepositoryPatch`, `PinChange`, `add_repository`, `edit_repository`, `pin_repository`, the
  refusals in `set_archive` and `edit_resource`), `noted-core/tests/repositories.rs` (new).
* Do: D48, D53, `DESIGN.md` §5.4 "Repositories (M12)" and `repositories.md` §3.4 and §8.2. Each op
  checks `expect` in the shared write path and goes through `commit`, which raises `noted.toml`
  to level 3 **in the same batch** when it is below. `add_repository` writes the item (no pin,
  no event); `edit_repository` changes address, reference, title and note and **drops the pin in
  the same write when the address or the reference changes**; `pin_repository` is the only way
  to write `git_pin`, takes the address and reference that the caller read, and refuses (no
  write) a resource that is not a repository, a reference that is not the stored one (`the
  reference changed`) and a pin that fails `check_pin`. `set_archive` and `edit_resource` refuse
  a repository; `remove_resource` and `set_resource_note` work as they are.
* Accept: the case "The three ops" of §11, each line by a test, among them: the paths written
  (the item, and `noted.toml` on a schema 2 store: exactly these), a stale `expect` writes
  nothing, a bad address or branch is `Invalid` with its key and sentence, `edit_repository`
  drops the pin on a changed address and keeps it on a changed title, an unchanged patch is
  `Ok(None)`, an item whose stored address fails its check has its title edited and the three
  keys left byte for byte, and **the `grep` test**: no `git_pin` is written in `crates/*/src`
  outside `ops` and `item`. The three gates.
* Tests that change: none.
* Look at it: nothing.
* Size: **6 h**. It gates WP-175, WP-177a and WP-178.

**WP-174a — `noted-git`: the calls, the environment, clean text and `FakeGit`; and the store's watcher** · Tier **H** ·
second review with WP-174b (the two make one reviewed unit) · wave 2 · After: WP-172a merged
* Owns: `crates/noted-git/` (new: `Cargo.toml`, `src/{lib,env,text,fake}.rs`, the stubs `real.rs`
  (WP-174b), `inspect.rs`, `clone.rs`, `update.rs` (WP-175), `tests/{calls,env,clean,boundary}.rs`);
  one dependency line in `crates/noted/Cargo.toml` and in `crates/noted-tui/Cargo.toml`; the
  package line of `Cargo.lock` (made by `cargo build --offline`: no download, and no external
  crate); of `noted-core`, **only** `src/store/watch.rs` and `tests/watch.rs` (new; the one `noted-core`
  file of this package, lifted from M9's freeze: Q51); of `docs/DESIGN.md` only what tier H allows,
  listed in the report.
* Do: D52, `DESIGN.md` §5.8 (rules 1 to 4 are this package's) and `repositories.md` §6 and §8.3. **The declarations** of §5.8
  (`GitRunner`, `GitCall`, `GitArg`, `Mode`, `CallKind`, `GitOutput`, `Cancel`, `Target`,
  `CloneOptions`, `UpdateOptions`, `CloneState`, `CloneOutcome`, `UpdateOutcome`, `GitReport`,
  `GitFailure`, the three action functions) are written in `lib.rs` and the stubs, so that the
  later packages edit no `lib.rs`; a stub body is `todo!()` under the stub attribute of the
  conventions. **The bodies of this package:** the builders of the calls C0 to C10 as pure
  functions that return a `GitCall` (an argument vector, `--` before positionals, the `HARDEN`
  list, `GitArg::value` refusing a leading `-` a second time), the environment (built from
  nothing; the caller's `GIT_DIR`, `GIT_SSH`, `GIT_EXEC_PATH` and `GIT_CONFIG_*` never reach
  `git`; `GIT_ALLOW_PROTOCOL=http:https:ssh`, batch and interactive variants), `choose_mode`,
  `clean_line` (ESC, OSC, 8-bit CSI, every control, bidi controls, `\r` progress, over-long),
  the sentences of §6.9 (`GitFailure`'s `Display`) and `FakeGit` (a queue of answers and a log of
  the calls, a plain item, not behind a feature). If `GitCall` needs a field to name the
  directory that the size watch of WP-174b reads, WP-174a adds it to §5.8 (tier H) and says so.
  **The store's watcher** (D51, `repositories.md` §5.1a, `DESIGN.md` §5.3 "store"): today `watch`
  gives `notify` the store root with `RecursiveMode::Recursive`, which on Linux is one inotify watch
  per directory, `.noted/repos/` included; afterwards it watches the root without recursion, and
  `items/`, `workflows/`, `blobs/` with it when each is a directory, and nothing under `.noted/`.
  `watch_plan(root, is_dir)` (pure) gives the list, `needs_scan(root, paths)` (pure) is the
  callback's rule moved out with today's truth table, and `run` asks for the plan after every scan
  and watches what is new. No public item changes; the failure fallback (periodic scans) stays. It
  is merged before WP-175, the first package that makes a clone.
* Accept: the cases "`noted-git`, with `FakeGit`" of §11 that need no real process, each line by
  a test: the argument vectors as lists, in order, and that every recorded call is one of C0 to
  C10 (the subcommand is on the list of §11; the one `config` call is C6, a read); the environment (`GIT_DIR` of the test
  process is not passed); the mode and the timeout of each call; `GitArg::value`; `clean_line`;
  `choose_mode`; every failure sentence; `boundary.rs`: `noted-git` is a dependency of `noted`
  and `noted-tui` only, and `noted-core`, `noted-sync`, `noted-archive`, `noted-server` and
  `noted-highlight` do not list it; `cargo build --workspace --locked` with the new `Cargo.lock`;
  `cargo +1.88 build --workspace --locked`; the three gates. **The watcher:** the case "The store's
  watcher" of §11 (`watch_plan` exactly as listed, with a recording closure; `needs_scan` with
  today's truth table, written first against the present code; a real watcher gives no wake for
  `.noted/repos/` and one for `items/`; a `workflows/` made later is watched; the Linux-only count
  of `inotify wd:` lines is written and **run where Linux is, the report says if it was not**);
  every present test that subscribes to the change feed passes unchanged.
* Tests that change: none.
* Look at it: nothing.
* Size: **6 h** (5 for the crate, 1 for the watcher).

**WP-174b — `noted-git`: `RealGit`, supervision and the real-`git` tests** · Tier **H** · second
review (processes; hostile repositories) · wave 3 · After: WP-174a merged
* Owns: `crates/noted-git/src/real.rs` (the stub of WP-174a is replaced and its line removed),
  `tests/real_git.rs` (new), the `RealGit` lines of `tests/boundary.rs`.
* Do: D52, `DESIGN.md` §5.8 rules 5 and 6 and `repositories.md` §2, §5.3, §5.4 and §6.3 to
  §6.8. `RealGit::new()` (`GIT_ALLOW_PROTOCOL` exactly `http:https:ssh`) and
  `RealGit::for_tests(TestSetup)` (adds `file`, for tests only); `run`: spawns the child in its
  own **process group**, reads stdout and stderr as bytes without blocking the other, splits
  lines at `\n` and `\r`, hands each cleaned line to the callback, keeps `GIT_MAX_OUTPUT_BYTES`,
  polls the `Cancel` every `GIT_POLL`, stops on a cancel, a timeout or a clone past
  `CLONE_MAX_BYTES` (`TERM` to the group, `CONT`, `GIT_STOP_GRACE`, `KILL`, wait until the child
  has gone) and checks `CLONE_MIN_FREE_BYTES` before a clone call; batch mode gives the child
  `/dev/null` as stdin and pipes; interactive mode gives it the terminal and no timeout. About 150
  lines of `rustix`; `noted-archive/src/command.rs` is the precedent, not a dependency.
* Accept: the real-`git` cases of §11 that show the runner, each line by a test, on a local bare
  repository made by `git` itself and the address `https://example.org/team/repo.git` rewritten
  by `url.….insteadOf` in a temporary `HOME` (**no network**): a hostile template, a repository
  whose own config sets `core.sshCommand` and `core.fsmonitor` to a script that writes a marker
  file (**no marker**), a hostile `.gitmodules` (nothing runs), a source whose `remote:` lines hold
  control characters (the text returned has none), a timeout of one second against an `uploadpack`
  that sleeps and a cancel (**no `git` child is left**, checked through the process group), a
  clone past a size limit of a few KiB, the same clone **without `for_tests` fails with `transport
  'file' not allowed`**, and `RealGit::new()` allows exactly `http:https:ssh`; `network_clone`
  exists and is `#[ignore = "needs the internet and the repository named by NOTED_TEST_REPO"]`;
  the report names the `git` version the tests ran with; the three gates.
* Tests that change: none.
* Look at it: nothing.
* Size: **7 h**.

**WP-175 — `inspect`, `clone` and `update`, and their one write** · Tier **H** · second review
(what `noted` does to a clone, and what it never does) · wave 4 · After: WP-173 and WP-174b merged
* Owns: `crates/noted-git/src/{inspect,clone,update}.rs` (the stubs of WP-174a are replaced and
  their lines removed), `tests/actions.rs` (new), the action cases of `tests/real_git.rs`.
* Do: D51, D52, `DESIGN.md` §5.8 rules 7 to 9 and `repositories.md` §5 and §7. `inspect` is local
  calls only and **never the network** (a clone that does not exist runs no `git`);
  `clone_repository` takes the per-clone lock (`.lock-ITEMID-RID`, `rustix::fs::flock` without
  waiting), checks free space, clones into `.new-ITEMID-RID`, brings it to the pin (`switch
  --detach`) when there is one, renames it into `ITEMID-RID`, **removes its own `.new-…` on a
  failure, a cancel and a timeout** (the one deletion of R4), and for an existing clone brings it
  to the pin only when nothing is lost (no tracked changes; **no rebase, merge, cherry-pick, revert
  or bisect in progress**, which `inspect` reads from six names in `.git` without a git call;
  HEAD on a branch or a ref; **C4 carries
  `--no-overwrite-ignore`**, so git refuses to overwrite an ignored or untracked file and the answer
  is `nothing was moved` with git's line; text on C5's standard error is read as tracked changes:
  `repositories.md` §7.3a; **C7 counts only `refs/heads`, `refs/tags`, `refs/remotes` and
  `refs/noted`**, and C3b writes `refs/noted/pin`, so that a stash or a bisect does not make HEAD
  look safe to leave and `noted`'s own detached HEAD is not refused: §6.4); a clone with no pin pins the HEAD it made; `update_repository` fetches the tip of the reference into
  `refs/noted/tip`, pins it when it differs and moves HEAD under the same rule (`update --to`
  pins a named commit that the clone has or fetches); an `origin` that is not the address is
  `Elsewhere` and nothing moves; **the one write** is `ops::pin_repository` with `Expect::Hash(t.hash)`,
  at most once, after the work, with the `address` and `git_ref` of the `Target`; a stale hash is
  `GitFailure::Stale` and the clone stays. The state sentences of §7.1 and §7.5 are `CloneState`'s
  `Display`.
* Accept: the cases "`noted-git`" of §11 that show the actions, each line by a test: **with
  `FakeGit`** the order of the calls, the one `pin_repository` call and its `Expect::Hash`, a
  stale write, the lock, a failure of each call with its sentence, and **the R1 tests of this
  crate** (a `FakeGit` that panics when called is driven through `Store::open`, `Index::build` and
  `inspect` of a clone that does not exist; none calls it; the process-level half, with a recording
  `git` first on `PATH`, is WP-176's and the TUI's half WP-177b's, because `noted-git` may not
  depend on the binary, the server or `noted-sync`); **with
  `RealGit::for_tests`** a clone at the tip and at an older pin, `update` with a new commit in the
  source (the pin moves, HEAD moves), an annotated tag, a branch and a tag of one name (the
  branch wins), a missing ref (the pin stays), a killed clone (`.new-ITEMID-RID` removed), a
  dirty tree (`update` pins and does not move), **a bisect, a stopped rebase and a merge in progress
  (`update` pins, HEAD stays, the operation is named, no C4 is run)**, a detached HEAD on no ref (does not move, **also
  when only `refs/stash` or `refs/bisect/*` holds it**, and a second `update` and a `clone` whose pin
  came by C3b move `noted`'s own detached HEAD**), **an
  ignored file and an ignored directory that the target commit tracks (still there after `update` and
  `clone`; `nothing was moved`; the pin written by `update`; the lab of `repositories.md` §7.3a rows
  1 and 2 as a test), an untracked file in the way, an unreadable directory (C5 prints
  `Permission denied` and exits 0: not moved)**, an `origin` that is not the address, two processes
  on one clone, **a branch of the clone named like the 40-digit pin (`update --to PIN` and `clone`
  land on the pin), `for-each-ref refs/remotes` unchanged by `update` while `refs/noted/tip`
  moves**; and that no source of `crates/*/src` outside `noted-git` starts `git`. The three gates.
* Tests that change: none.
* Look at it: nothing to draw; the report quotes the `git` commands that the real-`git` cases
  ran against a local repository and what they printed.
* Size: **8 h**. It gates WP-176 and WP-177b.

**WP-176 — `noted repo` and `doctor`** · Tier **M** · wave 5 · After: WP-175 merged
* Owns: `crates/noted/src/{cli,main}.rs` (the line of `repo`, `mod repo;`, the schema notice),
  `cmd/{repo,doctor,items,archive}.rs` (the lines for `repo`, `show`, `unlink` and `archive`; in
  `doctor.rs` the lines that list stored parts that fail their check), `tests/{repo_commands,
  files_commands,skeleton}.rs` (the lines for `repo`), and the lines of `README.md`'s commands
  block that name `repo`.
* Do: D53, `DESIGN.md` §6 "Repository commands (M12)" and `repositories.md` §9. `noted repo add |
  edit | clone | update | status | path`, each as the table says (**`add`, `edit`, `status` with no
  clone and `path` run no `git`**); `ITEM`, and `RID` when the item has exactly one repository;
  `clone` and `update` build a `Target` by reading the item once at the start, choose the mode
  (`--batch`, `--interactive`, or the terminal), print the progress through `clean_line`, and
  call `noted_git`'s actions with `RealGit`; exit codes 0, 1 and 2; the **schema notice**
  (`noted: the store is now schema 3; …`) prints once on standard error for the command that
  raises the store; `show` and `show --json` list a repository; `unlink` of a repository says
  `a clone on a device stays there`; `archive` skips it; `link` refuses an SSH address with `use
  noted repo add`; `doctor` lists a stored value that fails its check with its key, **a `git_ref` or `git_pin` on a
  resource with no `git` as a problem of the second class (R170-9; a scan of `resource.extra`)**, and a
  directory of `.noted/repos` that no resource names and each `.new-*`, and runs **no `git`**.
  The help of `ADDRESS` says "do not put a password or a token in the address"; `add` and `edit`
  of an `http://` address print `noted: note: ` and `repository::HTTP_NOTICE` on standard error.
* Accept: the case "The CLI" of §11, each line by a test, through the binary and a **fake `git`**
  (a shell script that the test writes first on `PATH`, which appends its argument list to a
  file; no network): every subcommand's argument list, exit code and text; `add`, `edit`,
  `status` without a clone and `path` leave the file empty; the notice prints once, and not for
  the second repository; `doctor` lists a stored address `--upload-pack=…`, a `file://` address and
  a branch `-x` each with its key, and a link with a stray `git_pin`; **the R1 test at the level of
  the process** (on a store with a repository and no clone, and on one with a clone directory:
  `noted show`, `noted doctor`, a `noted sync` round against a test server and every page of
  `noted serve` leave the fake `git`'s file empty); `readme_commands.rs` passes; the three gates.
* Tests that change: the lines of `skeleton.rs` that move `repo` from `NOT_IMPLEMENTED` to
  `IMPLEMENTED` (the shared file's rule), and `files_commands.rs`'s `show` cases only if a kind
  count changes (§11).
* Look at it: the commands in a real terminal against a local repository and a copy of
  `store-v12`: `add`, `clone` (interactive and batch), `status`, `update`, `path`, `doctor`;
  the report quotes the output and names what could not be run (a password prompt, a real host).
* Size: **6 h**. **Preview 1 is cut after it.**

**WP-177a — The TUI: the panel, add, edit and copy** · Tier **M** · wave 4 · After: WP-173 and
WP-155 merged (and WP-160, if it runs)
* Owns: `noted-tui/src/{app,keymap,worker}.rs` (the lines of `OpRequest::{AddRepository,
  EditRepository}`, their arms, `Snapshot::clone_dirs`, the keys `g`, `r`, `e`, `d`, `p`, `y`),
  `views/{item,items}.rs` (the Resources panel's rows, the empty line, `links()`), `tests/{item,
  items,resources,architecture}.rs` (the cases of its keys), the `item__*` snapshots with a
  repository.
* Do: D53, `DESIGN.md` §9 "Resources (M12)" and `repositories.md` §10.1, §10.2 and §10.4. A
  repository is a row (`repo`, the title, the host) and two lines (the address and branch; `pin
  4f0b6a5 · clone on this device`), **built without `git`**: the clone line is `clone on this
  device` or `no clone on this device · c clones it` from `Snapshot::clone_dirs` (a `readdir` of
  `.noted/repos`, `noted_core::repository::clone_dirs`); `g` adds (a prompt for the address with
  `#BRANCH`, labelled "no password or token in the address", then the title), `r` edits, `e` and
  `d` as for any resource (`d` says that a clone stays), `p` copies the path and `y` the command
  `noted repo clone ITEM RID` (`Effect::Copy`); `x` and `o` are not offered; each request carries
  the item's hash as drawn; a refusal keeps the prompt and the typed text; a stored value that
  fails its check is drawn as text with the sentence and offers `r`, `e`, `d` only. The keys of
  `c`, `u` and `s` are WP-177b's.
* Accept: the case "The TUI" of §11 for this package, each line by a test (rows with and without
  a pin and a clone directory, the empty line, each key with the hash as drawn, a stale hash
  reloads and says `changed meanwhile`, `x` and `o` not offered); snapshots `item__repository_*`
  at 160×45 and 120×40 with colour, `NO_COLOR` and `ui.ascii`, no reversed cell and no
  background colour; 80×24 and 40×12 only that every row and key is reachable; the three gates.
* Tests that change: the resource cases of `tests/item.rs` that count kinds; the `item__*`
  snapshots without a repository are unchanged.
* Look at it: the Item view with a repository, a link and a file at 160×45 and 120×40 as
  rendered snapshots and in a real terminal, with colour, `NO_COLOR` and `ui.ascii`; 80×24 only
  that it works.
* Size: **5 h**.

**WP-177b — The TUI: the git worker, keys, progress and cancel** · Tier **M** · wave 5 · After:
WP-175 and WP-177a merged
* Owns: `noted-tui/src/gitjob.rs` (new) and its `pub mod` line in `lib.rs`, the lines of
  `app.rs`, `keymap.rs` and `worker.rs` for `Effect::{Git, CancelGit}`, `Msg::{GitProgress,
  GitDone}` and the keys `c`, `u`, `s` and `Stop git`, `views/item.rs` (the state line),
  `tests/{item,resources,architecture}.rs` and their snapshots.
* Do: D53, `DESIGN.md` §9 "Resources (M12)" and `repositories.md` §10.2 and §10.3. `GitWorker`
  is a second thread (a 20-minute clone must not stop every save behind the first worker) that
  takes one `GitRequest` at a time and calls `noted_git`'s actions with an `Arc<dyn GitRunner>`
  that `lib.rs` gives it (`RealGit`; tests give a `FakeGit`; `TuiOptions` does not change);
  progress as `Msg::GitProgress` (cleaned lines, at most ten a second), `Msg::GitDone`; a second
  press while a job runs says `git is busy (Esc stops it)`; `Esc` with the panel focused and
  the command section's `Stop git` cancel; `u` asks first (`fetch REF and pin its tip? (y)`);
  a finished pin write asks for a reload, a stale one reloads and says `changed meanwhile;
  nothing was written; press u again`. **`update` never produces `Effect::Git`** for `Tick`,
  `Reloaded`, a view change, an item open, a sync result or a paste (R1). The child runs in batch
  mode and never touches the TUI's terminal: a failure that needs a password ends with the command
  that `y` copies (Q46's default).
* Accept: the case "The TUI" of §11 for this package, each line by a test: `c`, `u` (after its
  question) and `s` produce `Effect::Git`; the second press says `git is busy`; `Esc` produces
  `CancelGit`; the `GitWorker` with a `FakeGit` answers `GitProgress` and `GitDone`; **no
  `Effect::Git` for any of the messages above**, driven with a `FakeGit` that panics when called;
  snapshots at 160×45 and 120×40 (colour, `NO_COLOR`, `ui.ascii`) for the state line, a running
  job and a failure; the three gates.
* Tests that change: none beyond WP-177a's snapshots.
* Look at it: a clone and an update against a local repository in a real terminal at 160×45 and
  120×40, the progress, the stop and a failure; the report names what could not be run (a
  password prompt, a real host).
* Size: **7 h**.

**WP-178 — The browser: card, forms, hooks and copy** · Tier **H** · second review (an address
typed by a user that is shown as text; a script that copies a command; typed text on a stale
save; no `git`) · wave 4 · After: WP-173, WP-154 and WP-156 merged
* Owns: `noted-server/src/pages/repositories.rs` (new), the lines of `pages/item.rs` and
  `pages/activity.rs` that tell the kinds apart, `css/item.css` and `js/ui.js` (the lines that
  the table gives it), the lines of `lib.rs`, `app.rs` that "Lines in files that M10 froze"
  names, `noted-server/tests/repositories.rs` (new), the cases of `tests/item_page.rs` that count
  kinds and the lines of `tests/{frame,server_security}.rs` that name its routes; of
  `docs/DESIGN.md` only what tier H allows, listed in the report, and never §4.7 and not the
  hooks of §10.3 after the first commit.
* Do: D48, D53, `DESIGN.md` §10.2 "Repositories (M12)" and §10.3 "Hooks of M12", and
  `repositories.md` §11. The Resources section gets "Add repository" (a pop-over with its own
  form and the item's `hash`; the field `address` takes `#BRANCH`, a filled different `branch` is
  a 422, and the hint "Do not put a password or a token in the address" is under it) beside "Add
  link" and "Attach file". A repository's card (`data-repo`) shows the label, the title (else the
  host and path), the address as text, the branch or `default branch`, `pinned 4f0b6a5`
  (`data-pin`; the full id in `title`) or `not pinned yet`, **the command that makes a clone**
  (`code[data-clone="noted"]`: `noted repo clone ITEM RID`), under "Without noted" the plain `git`
  command (`code[data-clone="git"]`), a Copy button for each (`data-copy`, a script gesture,
  absent without the script), the note, Edit (a pop-over that says that changing the address or
  the branch removes the pin) and Delete (whose confirmation says that a clone on a device
  stays). **No Open, no Archive, no download.** The card says, always: `Clones are made on a
  device with noted; this page cannot see them.` A card whose stored value fails its check shows
  the value as text and `this address fails its check: …`, with **no `data-clone` and no
  `data-copy`**. The routes `POST /items/{id}/repositories` and `POST
  /items/{id}/repositories/{rid}` call `ops::add_repository` and `ops::edit_repository` inside
  `AppState::blocking`; delete is the existing route; a 409 and a 422 draw the item page with
  the pop-over open, the typed text and `data-unsaved`. **No route writes a pin**, and
  `noted-server` does not depend on `noted-git` (the test of WP-174a reads the manifest).
* Accept: the case "The browser" of §11, each line by a test (`tower::oneshot`): the pop-over
  posts with the item's hash and creates the card with `data-repo`, `data-pin` and both
  `data-clone` commands, character for character; Edit and its pin drop; Delete and its
  confirmation; 409 and 422 keep the typed text; a bad address is refused with the sentence and
  writes nothing; `#main` with a different `branch` is 422; the card of a stored bad address has
  no `data-clone` and no `data-copy`; a post with a `git_pin` field changes nothing; no other page
  lists a repository; `node --check js/ui.js`; no inline script or style; the three gates.
* Tests that change: the resource cases of `item_page.rs` that count kinds (§11).
* Look at it: `shots.mjs` on a copy of `store-v12` with a repository made by
  `ops::add_repository`: the Resources section with the three buttons, the Add pop-over, a card
  with every part, a card with no pin, a card of a stored bad address, Edit and Delete open,
  "Without noted" open; at 1280 and 1920 px, light and dark, 900 and 1100 px, 390 and 320 px
  only that every action is reachable.
* Size: **8 h**.

**WP-179 — The README and the last look** · Tier **M** · wave 6, beside WP-180 · After: WP-176,
WP-177b, WP-178 and WP-162 merged
* Owns: `README.md` (all but the commands block) and nothing else; a defect that it finds in a
  file that another package owns is reported with the exact place, not fixed.
* Do: the README's text for repositories: what a repository is (an address, a branch or tag, a
  pin), what `noted` does (a clone on request on a device with `git` on `PATH`, never from sync,
  never from `noted serve`; the clone is the device's own and is not synced; `noted repo update`
  is the only thing that moves the pin), what the browser cannot know, and **"Upgrading to schema
  3"** in the three sentences of `repositories.md` §13 (the order, the copy, the old processes);
  a look at every frame and page that M12 changed, at the sizes of M10, and at the commands of
  `noted repo` in a terminal.
* Accept: `readme_commands.rs` passes; each claim of the README about M12 is shown by a command
  whose output the report quotes; the report lists what it looked at by file name and what it
  could not run; the three gates.
* Tests that change: none.
* Look at it: as above.
* Size: **4 h**.

**WP-180 — The browser suite's `repo.*` cells** · Tier **M**, written by a model that wrote none of
WP-178 · wave 6, beside WP-179 · After: WP-178 and WP-161 merged
* Owns: `noted-server/tests/{browser.mjs,shots.mjs,browser.rs}` (the `repo.*` block) and the
  cross-page lines of `tests/{frame,server_security}.rs`.
* Do: the cells `repo.*`: add through the pop-over, the card, Copy puts each of the two commands
  on the clipboard and the toast says so, edit drops the pin (the text on the card), delete, a
  stale save keeps the typed text, a bad address, and no network request leaves the origin; a
  separate block in a store of its own making, as for the cells of M11.
* Accept: with Chromium, the opt-in suite is green and every new cell fails when the feature is
  broken (named: the three mutations the package tried); without Chromium the report says so and
  the cells pass `node --check`; the default gates are unchanged and need no Node.
* Tests that change: none.
* Look at it: the images the suite writes, at 1280 and 1920 px, light and dark; the report names
  every browser it could not run (Safari, Firefox: Q13).
* Size: **6 h**.

**Sizes.** Agent hours of one worker (reading, building, looking, the gates), not elapsed time:
WP-171 6, WP-172a 6, WP-172b 7, WP-173 6, WP-174a 6, WP-174b 7, WP-175 8, WP-176 6, WP-177a 5,
WP-177b 7, WP-178 8, WP-179 4, WP-180 6: **82 hours** of work in all. M11 had sized 26 hours for
a reference only; M12 is bigger because the owner asked for a clone: a process runner in a crate
of its own, a schema, and two front ends that show only what `git` has answered. With three workers and the order above, the longest package of each wave
sets the time: wave 1 6, wave 2 7, wave 3 7, wave 4 8, wave 5 7, wave 6 6, so **about 41 hours of
waves**, and **preview 1 comes after about 35**, plus the orchestrator's review between waves.
Phone and small terminal are not in it.

**Questions for the owner** (`DESIGN.md` §12, Q43 to Q51; most important first; each has a
default so that no package waits):

| # | Question | Default | The other answer costs |
|---|---|---|---|
| Q43 | `OWNER/REPO`: clone from GitHub over HTTPS always, or run `gh repo clone` when `gh` is on `PATH`? | HTTPS always | about 3 h in WP-175 and a second set of tests that could not be run here; two devices could have different `origin`s for one reference |
| Q44 | Where does a clone live? | `STORE/.noted/repos/` | a user-data directory: about 2 h in WP-175 and WP-176; harder to find |
| Q45 | Full history by default? | full clone; `--depth N` per command | shallow or blobless by default: a pin older than the tip cannot be restored; `switch` would need the network |
| Q46 | A password in the TUI: copy the command, or suspend the TUI? | copy (`y`) | about 3 h in WP-177b; a clone becomes a sequence with no progress |
| Q47 | Does removing a repository resource remove the clone? | no (as for files, Q23) | yes: a synced delete from another device would remove work on this one; refused by R1 and R2 |
| Q48 | An Open button for the repository's web page? | none | `git_web` again, or derived for `OWNER/REPO` and GitHub addresses: about 3 h in WP-172b and WP-178 |
| Q49 | Do the user's own `filter.*` programs run on a remote repository's content during `clone` and `update`? | yes, as in their own `git clone`; `noted` does not read `.gitattributes`; `GIT_LFS_SKIP_SMUDGE=1` | no: per-name `-c filter.NAME.…=` read from the clone (a guess of 5 h in WP-174b and WP-175), or `GIT_CONFIG_GLOBAL=/dev/null` (the user's proxy and credential helper are lost) |
| Q50 | Is an `http://` address refused, as `git://` is? | no: accepted with one line of notice (`HTTP_NOTICE`) where a front end writes it | yes, refused with `use https://` (about half an hour in WP-172a); an intranet mirror without TLS cannot be added |
| Q51 | May WP-174a change `store/watch.rs` so that the store's watcher does not watch `.noted/`? | yes: root without recursion, `items/`, `workflows/`, `blobs/` with it; about 1 h in WP-174a | no: a clone costs an inotify watch per directory on Linux, and Q44's default becomes the user-data directory (about 2 h in WP-175 and WP-176) |

WP-170 has written the bullet "M12" of `AGENTS.md` (after "M11"): what is unfrozen and lifted,
what stays, the look and the report, in short; the orchestrator keeps it.

---------------------------------------------------------------------------------------------------

## 5. Risks

| Risk | Where it is handled |
|---|---|
| A sync bug loses edits | Hash preconditions on every write (D9); parking instead of overwriting (D12); the four properties of §7.2 tested with fault injection (WP-42) and with real processes (WP-46). Until WP-60 is done, keep the store in git as a second safety net. |
| Interfaces drift while WPs run in parallel | WP-00 freezes §5 with compiling stubs; rule 2 and rule 3 of §2. |
| Two processes on one store corrupt it | Advisory lock around each write, atomic renames, journal reconcile (WP-12). |
| The server is exposed without protection | It refuses a non-loopback bind without users (D18); Host check; extractors that make the checks hard to forget (WP-30); review (b) of WP-60. |
| The archiver is used to reach internal addresses | Address rules on every request, redirect and asset (WP-51). |
| A dependency moves under the plan | Versions pinned in `[workspace.dependencies]`; `Cargo.lock` committed; MSRV built in CI. |
| The rework (M8) breaks behaviour that v1 and its fix wave established | The first M8 rule (tests keep their behavioural assertions); the data path is untouched (no WP of M8 owns a file of `noted-core` or `noted-sync`); WP-84 repeats the browser checks of v1 and WP-88 the stale-save and laptop-and-phone paths. |
| Several WPs restyle at once and the result is uneven | WP-80 and WP-85 fix the vocabulary first (the third M8 rule); each page WP owns its own stylesheet file, so branches do not collide; WP-88 looks at the whole. |
| The reading of "stages" or of phone offline use is wrong | Q1 and Q2 in `DESIGN.md` §12; answer Q1 before WP-11 starts, because it changes the item format. |
| Schema 2 locks a v1.1 binary out of a store (Q10) | Nothing raises the schema on open (§4.7), and a new store starts at schema 1 (`Store::init`); only an op that writes schema 2 content does, in the same batch (`noted init` among them, through `ops::board_init`), and `doctor --fix` for content written by hand. A v1.2 client refuses a server whose `max_schema` is too low before it transfers anything, a schema 2 server refuses a client that does not state schema 2, and no install lowers the schema or puts schema 2 content under a schema 1 `noted.toml` (WP-102c, WP-106b). WP-106c and WP-119 check both directions with a v1.1 binary built from `8816edc`, the merge that ended M8, because the repository has no tags. The README gives the upgrade rule as the procedure "Upgrading from v1.1" (WP-122); `noted doctor` names the schema in its first line and the CLI command that raises a store says so once (WP-109b, DESIGN.md §6). |
| A v1.1 process left running writes into a schema 2 store | Nothing can stop it (v1.1 cannot be changed), so the upgrade rule says to stop every v1.1 process first (Q10, README). A started waiting stage or a dangling need is a diagnostic that `noted doctor` lists and an ordinary op repairs (§4.2); a label change without an event is not detected. A retained v1.1 server accepts a PUT of valid v1.1 bytes over a schema 2 `noted.toml` or a workflow with ids, which loses the label tables, the columns or the stage ids; v1.2 clients then stop with `SchemaDown`, and the data is restored from a device that has not synced since (§4.7). WP-119 checks this against §4.7. |
| The vendored editor bundle changes unseen | `bundle.sha256`, exact versions, `bundled.txt` and the size bound are checked by a Rust test in every `cargo test` (WP-101c); `refresh.sh --check` runs in `web-editor.yml` whenever the bundle or its sources change. |
| The snapshot churn of M9 hides a regression | WP-111a owns every TUI snapshot and lists all 71 in its report; WP-111b and the view WPs after it own disjoint snapshot prefixes; every v1.1 `Msg` script keeps passing, and a changed assertion names its old and new invariant (the first M9 rule). |
| Highlighting is too slow in the dev profile | The `opt-level = 3` overrides of §3 (WP-101a, with a test that finds them); every caller passes a `Budget` and `max_line`, and past them text is plain and complete (WP-103, WP-108d, WP-110b). |
| The skeleton breaks v1.1 behaviour, or a later WP needs a declaration it lacks | Compatibility adapters keep every v1.1 path working, and every v1.1 test passes after each WP of the skeleton (§3); declarations are frozen after it, and a WP that finds one wrong stops and reports instead of editing it (the M9 rules). |
| Parallel waves collide in shared files | The skeleton (WP-101a … WP-101c) makes every change to the manifests, the lockfile, the module declarations, the routes and the hooks, and moves the stage handlers out of `pages/todos.rs`; the WPs of a wave own disjoint files, checked mechanically (§3). |
| The editor misbehaves in Safari, on an iPhone or in Firefox, where no agent tests (Q13) | Touch screens get the plain textarea by default (§10.3); the owner checks Safari (macOS and iPhone) and Firefox before the release, and the README states the result (WP-122). |
| A desktop rule leaks into the compact layout, or the phone loses a control | Desktop rules only inside `min-width` queries at the end of each sheet (D39); WP-131's test reads every stylesheet and gives a hash of the compact part that WP-143 checks again; every WP shows its page at 390 px and its view at 80×24 (it still works). |
| `item.rs` (1,692 lines) and the shared stylesheets collide between page WPs | WP-131 splits `item.rs` first as a pure move and owns `base.css`, `layout.rs`, the route table and `ASSETS`; the table of owners in M10 gives every other file one owner at a time. |
| The Chromium suite stays red while the pages change | It is opt-in; every WP lists the cells it expects to change; WP-142 repairs them once, by another model, after the last page WP; the Rust page tests are repaired by the WP that changes the page, so the default gates are green after every WP. |
| The merged Items view loses a v1.1 or v1.2 key or address | D40 lists every redirect and `DESIGN.md` §9 "Keys (v1.3)" every key that changes; WP-136 tests each by `drive`; the owner is told in `ui-rework-1.md` §5.2. |
| Dragging and graph gestures hide an action from keyboard and no-script users | Every gesture has a form or a key beside it (D39); dropping one is a question (Q17) whose default is to keep it. |
| The workflow editor writes half a decision | D42: one form, one `hash`, one `ops::save_workflow`; gestures edit the draft only; WP-139's second review. |
| A tree browser with a script puts hidden state or a stale choice into a form | Without the script the browser is a complete form of radios, the script only folds, finds and restores; a 409 and a 422 draw the choice again and nothing is written (D46); WP-154's second review. |
| A todo's stages are saved from a draft that the author never saw in full | `replace_stages` checks `expect` (the item's `hash`) first, so a draft made from an older item is a 409 and nothing is written; the page draws the current stages again and asks for the box `drop` before a stage that has a status or a note goes (D47); WP-153's and WP-156's second reviews. |
| A repository address is read as an option of `git`, or a credential is stored | `check_address` refuses a leading `-`, `file`, `ext::`, `git+ssh://`, a bare path, whitespace, control characters and a user name or password in an `http(s)` address (D49); every call puts `--` before its positionals and `GitArg::value` refuses a leading `-` a second time (D52); the first `#` splits the branch and a branch is checked on its own. Reading is tolerant, so a stored or merged `--upload-pack=…` is read, shown as text and written back byte for byte, offers no command and no Copy, and `noted doctor` lists it; the Add forms say "no password or token in the address" (a token typed into a path cannot be detected); an `http://` address is accepted with one line of notice at every front end that writes it, because over plain HTTP a first clone pins what a man in the middle served (Q50). WP-172a's second review (with the cross-check against `git check-ref-format`) and WP-174b's. |
| `git` runs something that the repository or the user's config carries (a hook, `core.fsmonitor`, a filter, a submodule, `core.sshCommand`, a transport such as `file` or `ext`) | The environment is built from nothing and `GIT_ALLOW_PROTOCOL` is exactly `http:https:ssh`; every call carries the `HARDEN` list (`core.hooksPath=/dev/null`, `core.fsmonitor=false`, `submodule.recurse=false`, `transfer.fsckObjects=true`, `gc.auto=0` and the rest) and `--no-recurse-submodules`; `GIT_SSH_COMMAND` beats `core.sshCommand` of the user and of the clone. The real-`git` tests of WP-174b show it (a repository whose config names a script writes no marker file) and fail, not skip, where `git` is missing. **A `filter.*` program of the user's own configuration still runs on the remote's content, as in their own `git clone` (Q49, `repositories.md` §6.5), and `GIT_LFS_SKIP_SMUDGE=1` keeps git-lfs from downloading (shown on C1 only).** What was not tried (C4 with git-lfs, other `git` versions, a real `ssh`, Windows) is listed in `repositories.md` §2.5. |
| `noted serve`, a sync round or a page draw runs `git` or contacts an address | R1 and R6: `noted-core`, `noted-sync`, `noted-archive`, `noted-server` and `noted-highlight` do not depend on `noted-git` (`noted-git/tests/boundary.rs` reads the manifests) and no source outside it starts `git` (`grep` test, WP-175); the server has no route that writes a pin; the actions are reached by a command or a key only, and tests drive `Store::open`, `Index::build` and every TUI message with a `FakeGit` that panics when called (WP-175, WP-177b), and `show`, `doctor`, a sync round and every page through the binary with a recording `git` first on `PATH` (WP-176). |
| `noted` damages or removes work in a clone | R4: `noted` never deletes, resets, cleans or edits a clone except the `.new-ITEMID-RID` that it made itself, and never runs `push`, `commit`, `merge`, `rebase`, `pull`, `reset`, `clean`, `stash`, `gc` or a `config` write; it moves HEAD only when nothing is lost (no tracked changes, no rebase, merge, cherry-pick, revert or bisect in progress, HEAD on a branch or a ref, and `--no-overwrite-ignore` so that git refuses to overwrite an ignored or untracked file) and otherwise pins and says so; deleting the resource keeps the clone (Q47). WP-175's second review. |
| A clone runs for ever, fills the disk or leaves a process | Timeouts per call (30 minutes for a clone, 10 for a fetch, 30 seconds for local calls), a size watch (`CLONE_MAX_BYTES`) and a free-space check (`CLONE_MIN_FREE_BYTES`), a cancel that sends `TERM`, `CONT` and `KILL` to the process group and waits until the child has gone, and tests that check that no child is left. There is **no idle timeout** (a busy server prints nothing for minutes; not measured against a large one); a stalled transfer is ended by git's `http.lowSpeed*` and ssh's `ServerAlive*`, which were not tried. WP-174b. |
| A clone inside `STORE/.noted/` makes the store's watcher heavy: `noted serve` and the TUI watch the root recursively, so on Linux (inotify, one watch per directory) a clone of thousands of directories uses the user's watch limit and every git write wakes a scan | WP-174a changes `store/watch.rs` to watch the root without recursion and `items/`, `workflows/` and `blobs/` with it, nothing under `.noted/` (`repositories.md` §5.1a; Q51). Read from the source of notify 8.2.2, **not measured** (the lab is macOS); a Linux-only test of the watched directories is written and must be run where Linux is, and the report says if it was not. |
| An older build (the owner runs previews and an older `noted serve` on real stores) meets a schema 3 store | The first repository raises `noted.toml` to schema 3 in the same batch (D50). An older build opening it says `the store has schema 3; this version of noted supports schemas 1 and 2` and writes nothing; an older server answers a schema 3 client with `400 schema_required`, and an M12 client against an older server stops before any transfer with `the local store has schema 3; the server supports up to 2; update the server`. Nothing fences an older process that is already running and writes valid older bytes over a schema 3 file, so the order is: an M12 build on every `noted serve` and syncing device and every older process stopped, before the first repository; `noted repo add` on a **copy** of the store first; `noted doctor` names the schema. The message that hands over preview 1 begins with it, and WP-179 writes the README's "Upgrading to schema 3". The compatibility case runs the old binary (`NOTED_V12`, `#[ignore]`d) and is reported as run or not run. |
| A third kind of resource is shown as a link with an empty address in one of the places that tell kinds apart | `Resource::kind()` is the one `match` (D48); WP-172b searches `crates/*/src` for the places, lists each in its report and changes only its own, and WP-173, WP-177a and WP-178 move the rest. Between waves 2 and 3 a repository written by hand would show as an empty link, and no preview is cut in that window. |
| The clone and the stored pin disagree on a device, or two devices clone one reference to different `origin`s | A device shows the three states of `repositories.md` §7.5 (at the pin, behind it, elsewhere) from local calls only and never moves its clone by itself; `noted repo update` is the only thing that moves the pin and writes it once with `Expect::Hash`; the triple `(git, git_ref, git_pin)` merges as one scalar, so two devices that pin differently park a conflict and do not mix a branch of one with a pin of the other; `OWNER/REPO` is GitHub over HTTPS on every device (Q43). |
