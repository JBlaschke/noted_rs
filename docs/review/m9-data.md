# WP-119: M9 data-path review

Reviewed branch `wp/119` at base `dff3c04` (`main`). Every reproduction ran on macOS with
disposable stores under a temporary directory, copied from `tests/fixtures/store-basic` or
`tests/fixtures/store-v12`. The v1.2 binary is the dev build `target/debug/noted` of that base.
The v1.1 binary is `target/m9-wave3/compat/8816edc/noted`, built from `8816edc`. Servers ran
as `noted --store DIR -v serve --bind 127.0.0.1:0`, with clones using the blank loopback token.
The probe scripts and their logs are in `target/wp119/` (untracked): `lib.py` holds the shared
helpers (temporary stores, a server on port 0, file snapshots by hash), and each `eN_*.py`
writes `eN*.log`. A finding's **Reproduce** names the script and gives the commands for a
manual run.

Severity: **High** loses or silently changes stored data, or breaks the sync promise;
**Medium** is a wrong refusal, an untrue contract sentence or a recoverable wrong state;
**Low** is everything else.

## Area 1: schema 1 and schema 2 sides, and every install path

### M9D-1: a lower `noted.toml` installs over a current one that is not valid TOML

**Severity: Medium (the schema goes down; recoverable wrong state).**

- **Expected:** D37 and §4.7 "Install rules": wherever a doc is installed, "a `noted.toml`
  whose schema is below the current one is refused (`StoreError::SchemaDown`)". The schema
  never goes down.
- **Observed:** On a schema 2 store whose `noted.toml` holds `schema = 2`, the board columns
  and four label tables, followed by one line of broken TOML (a hand edit), a v1.2 server
  accepted `PUT /api/v1/docs/noted.toml` of the store's original schema 1 bytes at the
  current hash (`200`). Afterwards the store is schema 1, the column and label tables are
  gone, `noted doctor` prints `schema 1` and `no problems found`, and the v1.1 binary opens
  the store again. With a damaged file that is still valid TOML (`name = 5`), the same PUT is
  refused with `422 schema_down`, as it should be. So the rule holds against a current file
  that `StoreConfig::parse` refuses, but not against one that the TOML parser refuses.
- **Code:** `crates/noted-core/src/store/mod.rs:578–597` (`check_doc`) sets `prior_schema`
  only from `declared_schema(&bytes)`. `declared_schema` (`:785–792`) deserializes the whole
  file as TOML, so a syntax error anywhere gives `None`. `check_schema` (`:891–894`) checks
  `SchemaDown` only when `prior_schema` is `Some`. The comment at `:593` ("a damaged current
  config can still be repaired with validated bytes") explains the repair path, but nothing
  keeps the repair from also lowering the schema. The same holds for `Store::write` from
  `restore_conflict`. A pull cannot reach it, because sync parses the local marker before it
  does anything (`noted-sync/src/engine.rs:170`).
- **Reproduce:** `target/wp119/e5_install_edges.py` part (a), log `e5.log`. By hand: copy
  `store-basic` to `S`, keep a copy of `S/noted.toml` as `old.toml`, run
  `noted --store S board init`, and start `noted --store S serve --bind 127.0.0.1:0`. Append
  `[[[ not toml` to `S/noted.toml`. Then run
  `curl -s -D- -H 'Noted-Schema: 2' ORIGIN/api/v1/docs/noted.toml` for the `ETag`, followed by
  `curl -X PUT -H 'Noted-Schema: 2' -H 'If-Match: ETAG' --data-binary @old.toml ORIGIN/api/v1/docs/noted.toml`.
  The PUT answers 200 and `head -1 S/noted.toml` is `schema = 1`.
- **Note:** Two simple repairs would work: read the schema with a line scan of the `schema`
  key when the TOML parser fails, or refuse every replacement of an unreadable marker by a
  lower declared schema. Either one is a contract choice for the owner of `store/mod.rs`.

### M9D-2: §4.7's repair after a retained v1.1 server erases the copy on the devices it relies on

**Severity: Medium (an untrue contract sentence; it leads the user to a second loss).**

- **Expected:** §4.7, "A v1.1 process that was already open": after a retained v1.1 server
  replaces `noted.toml` with v1.1 bytes, "what remains is on devices that have not synced
  since (their copies, bases and conflict copies). A v1.2 client then stops at the install
  with `SchemaDown` and keeps its own copy; … `noted doctor --fix` raises it again; the lost
  tables and stage ids are written again by hand or copied from a device that still has
  them."
- **Observed:** Up to the server repair, the text is true. A v1.2 laptop that had pushed its
  label table stopped with `cannot lower schema from 2 to 1` and kept its tables. After
  `noted doctor --fix` on the server's store, that store's `noted.toml` is schema 2 but has
  neither the label table nor the columns. The laptop's next sync answered `Pulled noted.toml`
  with `1 pulled, 0 pushed, 0 merged, 0 pending`, and `[labels.urgent]` was in no file of the
  laptop store any more: not live, not in the sync base, not in a parked conflict. That is the
  merge law working as written: the laptop's `noted.toml` equals its base, so the remote
  bytes are taken (`merge3`'s raw shortcut). The document's repair order (fix the server, then
  copy the tables "from a device that still has them") removes the copy from every device
  that syncs after the fix. Neither `doctor --fix` nor the sync says so.
- **Code:** `crates/noted-core/src/merge/mod.rs:48` (`Some(local) == base` takes the remote),
  `crates/noted-core/src/ops/schema.rs` (`raise_schema` raises the marker it finds, which
  correctly does not bring back the lost tables). This is a finding against `docs/DESIGN.md`
  §4.7 (and the README procedure that WP-122 writes from it), not against the code.
- **Reproduce:** `target/wp119/e4_retained_v11.py`, part (b), log `e4b.log`. By hand: copy
  `store-basic` to `S`, serve it with v1.2, and clone it to `L`. On `L` run `board init`,
  `label define urgent --color '#ff0000'` and `sync`. Stop the server, and write the original
  schema 1 `noted.toml` of `store-basic` over `S/noted.toml`: these are the bytes the retained
  v1.1 PUT installs (part (a) shows the PUT itself). Serve `S` again, `noted --store L remote
  set ORIGIN`, and run `noted --store L sync`: it fails with `SchemaDown`, and `L` still has
  the tables. Stop the server and run `noted --store S doctor --fix`. Serve `S` again and run
  `noted --store L sync`: the result is `1 pulled`, and `grep -rl 'labels.urgent' L` finds
  nothing.
- **Note:** The document should give the order: before any device syncs after the repair,
  copy `noted.toml` and the workflows from a device that still holds them (or set them again
  on the server first). The README's "Upgrading from v1.1" should carry the same order.

### M9D-3: a v1.1 binary on a schema 2 store without `.noted/` creates `.noted/lock` before it stops

**Severity: Low.**

- **Expected:** §4.7: "A v1.1 binary that opens a schema 2 store stops at open with its own
  message." The review brief asks that it write nothing.
- **Observed:** On a fresh copy of `store-v12` (no `.noted/`), every v1.1 command tried (`ls`,
  `tree`, `doctor`, `doctor --fix`, `add x`, `todo ls`, `status`, `sync`, `tui`) exits 1 with
  `noted: error: the store has schema 2; this version of noted supports schema 1`. Before it
  stops, the first one creates `.noted/` and an empty `.noted/lock`. On a store that v1.2 has
  already opened, the same commands (and `serve`) write no file at all. Doc files are never
  touched. The v1.1 code cannot change, so the fix is a sentence in §4.7 ("it writes nothing
  but, on a store that has no `.noted/`, the empty lock file").
- **Code:** v1.1 `crates/noted-core/src/store/mod.rs` at `8816edc`, `Store::open`, takes the
  writer lock (creating `.noted/lock`) before it parses `noted.toml`.
- **Reproduce:** `target/wp119/e2_matrix.py` part (c), log `e2.log`. By hand: copy
  `store-v12` to `S` and run `V11 --store S ls`. It exits 1, and `find S/.noted` lists `.noted`
  and `.noted/lock` (0 bytes).

### Area 1: tested and found correct

- **v1.1 client, v1.2 server** (`e1_v11_client.py`, `e1.log`). A v1.1 clone and syncs work
  while the server is schema 1. After `board init` on the server, the v1.1 sync answers
  `the server answered 400: this store has schema 2; update noted to sync it`. Its only
  writes were its own local edit, the journal and the index. Its pending edit stays pending,
  and after the laptop moves to the v1.2 binary, one sync pulls `noted.toml` first, pushes the
  pending title, and both stores converge byte for byte. The v1.1 binary then refuses the
  laptop store. A v1.1 clone of a schema 2 server fails with the same 400 and leaves no
  destination (`e2.log` (a)).
- **v1.2 client, v1.1 server** (`e2.log` (b)). Clone, sync and a schema 1 edit work. After a
  local `board init`, the client refuses before any transfer with `the local store has schema
  2; the server supports up to 1; update the server`, and the server's docs are unchanged
  (only the v1.1 server's own `.noted/index.json` changed, which it rewrites on its own).
- **A retained v1.1 server** (`e4.log` (a)). While the store is schema 2, its `info` answers
  500. Its `GET` gives the current hash, and a `PUT` of the v1.1 `noted.toml` and of an
  id-less workflow at that hash both answer 200 and replace the schema 2 files. Afterwards
  v1.2 `doctor` prints `schema 1`, `no problems found`. This is exactly the loss that §4.7
  describes. The upgrade rule (Q10) is the only guard, as documented.
- **Inconsistent server** (`e6_inconsistent_server.py`, `e6.log` (a)). For a schema 1 server
  with a hand-added `needs`, v1.2 `doctor` names the item. A v1.2 clone stops with
  `items/… needs schema 2; run noted doctor --fix on the server store` and leaves no
  destination. A v1.2 pull stops with the same message, and its only write is the private
  `.noted/sync/rescan` marker. A v1.1 clone succeeds and keeps `needs` as an unknown key, as
  §4.7 says.
- **`noted.toml` merge across a raise** (`e6.log` (b), (c)). A schema 1 laptop with a pending
  `name` edit, syncing after the server ran `board init`, merges to schema 2 with the laptop's
  name and the server's tables, prints the schema notice, and converges. A laptop that defined
  a label while the server changed `name` on schema 1 merges and pushes to schema 2 with both
  edits. The merged file has sorted keys (`schema` after `name`), as v1.1's TOML merge did. It
  becomes the `to_bytes` order at the next op.
- **Server PUT install rules** (`e5.log` (a2), (b)). Lowering a schema 2 marker that parses as
  TOML gives `422 schema_down`. A workflow with `needs = []` under schema 1 gives
  `422 needs_schema` ("presence counts" holds). A workflow `id = ""` gives `422 invalid`. A
  workflow stage `description` of two lines is accepted under schema 1 and is not schema 2
  content, as §4.7 lists. v1.1 accepts that workflow and creates a todo from it without a note
  (it does not copy descriptions). v1.2 creates the todo with a two-line note and raises the
  store in the same write.
- **Item classifier** (read). `required_schema` pre-filters an item's front matter on
  `needs`, `"""`, `'''` and a backslash. A note with a line break needs one of these in TOML,
  because a bare CR or LF is not allowed in a one-line string and every escape uses `\`, so
  the pre-filter misses no schema 2 item.

## Area 2: merge laws and the stage lock on schema 2

No finding. What was tried:

- **Cycles that a merge makes** (`e7_merge_lock.py`, `e7.log`; a copy of `store-v12` with T5
  given three stages A, B, C without needs, a server and a clone). (a) The laptop adds
  "A needs B" and the server adds "B needs A": the sync merges both needs with no conflict and
  nothing parked, the stores converge byte for byte, and `doctor` reports `stage cycle:
  aaaaaa, bbbbbb` (§7.3 table row "Each side adds one edge of a cycle"). (b) The laptop starts
  C and the server gives C a need on A: the result keeps C `in_progress` with the need, and
  `doctor` reports `stage cccccc started while waiting` (D21: shown as it is, no refusal).
  After the merge, the lock holds: `todo set X cccccc done` answers `stage Gamma waits for
  Alpha`, `todo set X aaaaaa in_progress` answers `stage Alpha waits for Beta`, and
  `todo needs X bbbbbb` (remove the need, which every op allows) breaks the cycle and
  removes that diagnostic. (c) A workflow cycle that only the merge makes (the laptop has
  Extra needing mail, the server has okta needing Extra) takes the remote bytes and parks the
  local ones, so the merged workflow is valid (§4.4, §7.3 "Workflow"). (d) A parent cycle that
  only the merge makes (T4 under T5 on one side, T5 under T4 on the other): both items are
  listed by `doctor` as `parent cycle` and shown under Lost and found. T4's page names T5 only
  in its activity and in the form's options, never as a tracker link (§4.3 "members of a
  parent cycle do not link to each other", D38).
- **Whole-file saves** (`e8_whole_file.py`, `e8.log`; `noted edit` with a scripted `VISUAL`).
  Adding a need that closes a cycle and starting the stage in the same save is refused
  (`stage Request Okta PAM OPA waits for …`), nothing is written, and the draft is offered
  again. Ticking a prerequisite and starting its dependent in one save is allowed (the lock
  compares the stages before and after). Starting `mail` while `slurm` is open is refused. A tag
  change by hand writes the item and one `labels` event (`added ["urgent-x"], removed
  ["todo"]`). A tag reorder that keeps the set writes only the item, with no event.
- **Page forms** (`e12_forms_lock.py`, `e12.log`). `POST /items/{id}/stages/{sid}` to start or
  finish a waiting stage answers 422 `waits for …`. `POST /items/{id}/stages` with `needs`
  closing a cycle answers 422 with the witness, and a self need or an unknown need also answer
  422. In all of these the exact path set written is empty. `advance` starts only a stage that
  does not wait, and on T3 (the only next stage waits) it answers 422. A started stage that
  waits may be set back to `not_started` (D29). Cancel and reopen leave the stages as they
  are. The item form with changed tags writes one `labels` event. With the same set
  reordered, it writes the item without an event (the known "unchanged save rewrites" issue,
  below). The labels form writes one event.
- **No path around `ops`** (read). The stage lock and the `labels` event live only in
  `prepare_with_reader` (`crates/noted-core/src/ops.rs:319–391`). Every item-writing op reaches
  it, `move_card` (`ops/board.rs`), `board_init` and the label bulk ops (`ops/labels.rs`)
  included. The TUI, the pages and the CLI have no store write of their own (`grep` for
  `apply_batch`, `Store::write` and `write_doc` outside `noted-core` finds none). The raw
  writers are the sync PUT, the pull and `restore_conflict`, which install bytes and, as §4.3
  and §7.3 say, check neither the lock nor the events.
- **Labels event bookkeeping** (read, `ops.rs:338–354`). The "before" set filters stored tags
  through `is_tag`, and stored duplicates fold into a set, so a hand-made `["a", "a"]`
  normalized to `["a"]` gives no event. An invalid stored tag stays invalid after `normalize`
  and is refused by validation, as in v1.1 (first class). There is no spurious event.

## Area 3: bulk ops and board moves against interleaved writers

No finding. What was tried (each with three rounds):

- **`label rename` and `board init` against concurrent creates** (`e9_bulk_interleave.py`,
  `e9.log`; a copy of `store-basic`, three writers each adding 12 todos). Every item that
  existed when the bulk op's batch committed (by journal `seq`) was changed by it, and every
  item created afterwards was left alone. All 36 adds per round succeeded. `board init`
  raised the store and printed the schema notice. Times were 0.7–2.1 s.
- **`label rename` against concurrent tag toggles on the items it covers**
  (`e13_bulk_vs_edits.py` (a), `e13.log`; a copy of `store-v12`, `old` defined, 12 carriers,
  three writers alternating `label remove`/`label add old`). The rename succeeded every round,
  and `noted.toml` holds `[labels.new]` and no `[labels.old]`. Every item that still carries
  `old` at the end was last written after the rename's batch. No item has two rename events.
- **Concurrent `board mv`** (`e10_moves.py`, `e10.log`). Ten moves into `doing` at once, half
  with `--top`, while a writer moves three of the cards in the tree. All ten succeeded. Each
  card has exactly one column label and one `labels` event, and the ten ranks are distinct.
- **`board mv` against a column that comes and goes** (`e13_bulk_vs_edits.py` (b)). Eight moves
  ran while a writer alternately removed and restored `doing`. Every refusal was `doing is not
  a column`, every card reported as moved is in `doing`, and no card ended with two column
  labels.
- The refusal on exhausted plans (`MAX_PLAN_ATTEMPTS` = 5) did not occur under this load.
  It was read, not provoked (`ops/labels.rs`, `ops/board.rs` `retry_plan`).

## Area 4: the v1.1 binary and server

Findings M9D-2 and M9D-3 above belong here as well. The version matrix (v1.1 client against a
v1.2 server and the reverse, a v1.1 binary on a schema 2 store, a retained v1.1 server's PUT of
`noted.toml` and of a workflow) is in "Area 1: tested and found correct". Also tried:

- **A retained v1.1 server's PUT of items** (`e11_v11_items.py`, `e11.log`; a copy of
  `store-basic`, a v1.1 server started at schema 1, then `board init` by v1.2). The PUT accepts
  an item whose second stage gains `needs` and is started (200; v1.1 keeps `needs` as an
  unknown key). It also accepts a changed tag set (200), with no `labels` event, because a PUT
  is a raw install, not an op. It refuses a stage note of two lines (`expected one line`), which
  is the v1.1 rule. Afterwards v1.2 `doctor` finds no problem: a valid v1.1 write leaves the
  store consistent. This is what §4.7 says a retained v1.1 process can do ("can overwrite
  schema 2 files with valid v1.1 bytes"). The upgrade rule is the only guard (Q10, known).
- **Is §4.7 true?** Yes for every sentence that was tested, apart from the repair order of the
  retained-server paragraph (M9D-2) and the claim that a v1.1 binary "writes nothing" (M9D-3,
  `.noted/lock` on a store without `.noted/`).

## Area 5: canonical forms and the classes of §4.2

No finding. What was tried (`e14_canonical.py`, `e14.log`; `e14b_damage.py`, `e14b.log`):

- `noted init --name "Johannes' notes"` writes exactly the schema 2 bytes of §4.5, with the
  new store's id in place.
- `label define zed --color #ABCDEF` stores `color = "#abcdef"`. A definition with neither key
  is written as an empty `[labels.bare]` table, and `[labels.*]` tables come in bytewise name
  order after `[board]`. `--color red`, a description of 201 characters and a description of
  two lines are refused. Deleting every label, the four columns included, leaves the file
  ending at `[archive]`: no empty `[board]` and no empty `[labels]`. A hand-written
  `noted.toml` with an upper-case colour is read, and the next op writes it in lower case.
- `todo needs T2 s30003 s30002 s30001 s30002` stores `needs = ["s30001", "s30002"]` (sorted,
  no repeats). `todo needs T2 s30003` with nothing removes the key. `board mv` writes
  `rank = "U"` and one column label.
- **First class** (refused everywhere). Through the server's PUT, a stage `needs = "x"` and a
  `rank = "!!"` answer 422 `invalid`. A hand-written `rank = "!!"` on disk is read
  tolerantly: `ls` works, `doctor` names the key, and ops cannot address the item (`no item
  matches`), as for any unreadable item in v1.1. A `noted.toml` with `color = "red"` makes the
  store unopenable for every command, `doctor` included, with
  `noted.toml is not valid: labels.blocked.color: expected #rrggbb` (as v1.1 did for an
  unknown key in `noted.toml`; §4.5 says so).
- **Diagnostics** (never refused). Through the PUT, a self need, a dangling need, a repeated
  need and two column labels are each accepted (200) and listed by `doctor`. The store-v12
  fixture with its four diagnostics clones and converges (e7). A merge result with a cycle and
  a started waiting stage is installed (e7). An ordinary op on the diagnosed todo succeeds
  and writes the `needs` it keeps sorted and without repeats (`["nosuch", "s60001"]`). As
  §4.3 says, it does not drop a dangling or self need it did not touch.
- **Forbidden transitions**: see area 2. **Schema order**: see area 1 (and M9D-1).

## Area 6: timing of one TUI editor draw while typing in a 4 KiB line

No finding. A draw is late against `HIGHLIGHT_STEP_TIME` (8 ms), as DESIGN §5.6
`HighlightCache` and §5.7 `Budget` say it can be. It is not noticeably late.

- **Method.** This was the one `--release` build: `cargo build --release --offline --locked -p
  noted-tui`, 1 min 34 s. `target/wp119/t1_draw.rs` is linked against the release rlibs of
  `noted_tui`, `noted_core`, `ratatui` and `crossterm` by `target/wp119/link_release.py`.
  It works on a copy of `store-basic`. For each case it sets the body of "Cluster operations"
  through `ops::update_item` and opens the editor with `drive` (`Msg::Reloaded`, then
  `Msg::OpenEditor`). It sets `shared.timed = true`, so the real `step_budget` and its 8 ms
  deadline apply. It then times
  `Terminal<TestBackend>::draw(|f| view(&ui, f))` after each of 40 typed characters (every
  fifth a space), first at the end of the long line and then at its middle (column 2000).
  Each timed draw is followed by a second draw with no edit, which shows whether work is left
  over. Command:
  `LINE=4000 python3 target/wp119/link_release.py . target/wp119/t1_draw.rs noted_core,noted_tui,ratatui,crossterm STORE_COPY`.
  The log is `target/wp119/t1.log`. Each line starts at 4,000 bytes and stays under the
  4 KiB limit while the 80 characters are typed. Apple Silicon (aarch64), macOS, rustc 1.100.1.
- **Results** (µs per draw after one typed character, over 40 characters):

  | case | size | at | min | median | p90 | max | DESIGN (dev profile) |
  |---|---|---|---|---|---|---|---|
  | prose paragraph, Markdown with `*em*` and `` `code` `` | 120×40 | end | 21,540 | 22,527 | 22,842 | 22,918 | 62–77 ms |
  | | 120×40 | middle | 21,873 | 22,971 | 23,630 | 23,796 | |
  | | 80×24 | end | 20,908 | 22,427 | 23,114 | 23,363 | |
  | | 80×24 | middle | 22,105 | 22,894 | 23,278 | 23,486 | |
  | minified JS in a `js` fence | 120×40 | end | 12,448 | 13,032 | 14,046 | 14,448 | 55 ms (3.8 KB) |
  | | 120×40 | middle | 12,584 | 13,100 | 13,656 | 15,804 | |
  | | 80×24 | end | 12,676 | 12,877 | 13,107 | 13,566 | |
  | | 80×24 | middle | 12,660 | 13,013 | 13,402 | 13,814 | |
  | 4,000 backticks | 120×40 | end / middle | 78 / 480 | 81 / 541 | 84 / 578 | 198 / 587 | up to 0.7 s (through `block`) |
  | | 80×24 | end / middle | 48 / 482 | 48 / 492 | 51 / 504 | 55 / 571 | |

  Opening the editor (the first draw) took 22–31 ms for prose and 13–56 ms for JS. No
  redraw without an edit took more than 2 ms in any case (0 of 40 each time), so a typed
  character's work finishes in its own draw. At 80×24 the preview is not shown, and the
  times match 120×40, where it is. So the time is the source highlighting of the one long
  line, not the preview, which waits for its debounce.
- **Reading.** Each character makes the cache highlight the whole changed line again. One
  line is not divided, so one draw costs one line. In release that is about 2.8× the step
  time for prose (about 23 ms) and 1.6× for JS (about 13 ms). Prose is slightly over one
  60 Hz frame (16.7 ms), and far under the 50–100 ms at which typing latency is felt. Key
  repeat (about 30 per second, one key per 33 ms) keeps up. The pathological backtick line
  does not reach `block` in the editor: `DocState` reads it as a fence line, as §5.7 says,
  and it costs under 0.6 ms. With `LINE` unset (4,096 bytes), the first typed character
  takes the line past `HIGHLIGHT_MAX_LINE_BYTES`. It is then drawn plain, at about 80 µs
  per draw (first run, not kept in the log). That matches "a line longer than max_line is a
  completed plain line".
- **DESIGN.** The §5.6 and §5.7 sentences ("at most one line past its deadline … tens of
  milliseconds") hold in release. Their figures are dev-profile figures, and in release
  they are about 3–4 times smaller. A note of the release figures beside them would help a
  reader, but it is not required.

## Known issues, classified

These were given as known. They were not investigated again.

| issue | class | why |
|---|---|---|
| A browser Save of an unchanged form rewrites the file and moves `updated` | Low | No content is lost. The cost is one extra version, a moved `updated` and one sync transfer. DESIGN promises "writes nothing" for a byte-identical whole-file save (§5.4, and line ~730) and for the TUI editor ("saving text that equals the stored text writes nothing", §9). I found no such sentence for a browser form Save; if one is wanted, it belongs in §10. |
| On a full disk the Save answers a 500 page; the typed text survives only through Back | Low | Nothing stored is lost or changed. Only 409 and 422 render the form again with the typed text (AGENTS "Server pages"), and an I/O error is a `PageError` by that rule. The typed text is at risk only if the user leaves the page some other way than Back. |
| `ops::move_card` refuses a stale move independently of the page | Correct (not a defect) | It is the one mutation path checking the observed index, `seq` and `config` hash (e10 confirmed refusals under interleaved moves). |
| CONF-7 deferred | Not ours | Out of WP-119's scope by assignment. |
| Times are whole seconds, so two writes in one second can have the same bytes and hash | Low | An `Expect::Hash` check cannot tell the two apart, but they are byte-identical, so nothing written is lost; an ABA within one second is the residual risk. |
| Q10: the upgrade rule is not fenced | Accepted risk (documented) | D37 and §4.7 state it plainly. M9D-2 and M9D-3 are the concrete consequences this review found. The mitigation is the README procedure (WP-122). |

## Not reviewed

- The browser editor's Vim keys (WP-120), and `wp/118a-r3` and `wp/118b`: out of scope.
- `MAX_PLAN_ATTEMPTS` exhaustion in the bulk ops: the code was read, but five consecutive
  losing plans were not provoked.
- The TUI's routing of a stale save, and the web pages' look: not data-path, not run.
  No browser was run; Firefox and Safari were not run either (Q13).
- Sync over TLS and the archive fetcher: no network, not run.
- Timing in a real terminal (the probe uses `TestBackend`, without terminal output cost), and
  on other machines.
