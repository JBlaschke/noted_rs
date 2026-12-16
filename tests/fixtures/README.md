# Fixture stores

Three stores in the format of `docs/DESIGN.md` §4, written by hand. Tests read them where they
are and copy them to a temporary directory before they write. Do not change a file here without
changing this README: tests of several work packages rely on the numbers below.

Rules that hold for all stores:

* Every item file that parses is in the canonical form of §4.2: `Item::to_bytes(Item::parse(f))`
  is `f`, byte for byte. These files define that form.
* Every id is a valid ULID whose time part is the `created` time of the item or the `at` time of
  the event. All files are UTF-8 with LF line endings and a final newline;
  `tests/fixtures/.gitattributes` keeps git from converting them.
* **No `.noted/` file is committed.** Everything in `.noted/` is device state that `noted`
  writes itself: `Store::open` creates the directory, and its reconcile scan fills the journal
  (`changes.jsonl`, one entry per doc, actor `fs`) and the cache `index.json`. Committed copies
  would hold hashes and modification times that go stale with every edit of a fixture, and the
  store's own `.gitignore` excludes the directory. A test that needs a device name, a remote,
  a base copy or a parked conflict writes those files into its temporary copy.
* `crates/noted-core/tests/fixtures.rs` checks the paths, the file counts and the blob hash.

Ids are shortened to their first ten characters in the trees below; the full ids are the file
names.

## `store-basic`

A valid store: 12 items, 2 workflows, 7 event logs, 1 archived page. It has 23 docs (1 config,
2 workflows, 12 items, 7 event logs, 1 blob description) and 1 blob.

Store id `01M6DMBEVAF3CDF7Y8388PS6GG`, name `Cluster notes`, default workflow `simple`.

### Tree

Siblings are in the order (`position`, `id`). `own` is the progress of the item alone (done/total
of its stages), `roll-up` the sum over the non-cancelled todos of its subtree, itself included,
written as done/total with the number of stages in progress and blocked.

```
id          position  kind  title                                 state      own   roll-up (in progress, blocked)
01M6DN6WYE  F         note  Cluster operations                    -          -     8/15 (2, 2)
01M6DPMPN2    U       note  Onboarding                            -          -     7/12 (1, 1)
01M9SY6DNV      F     todo  Onboard new user: A. Lovelace         open       1/4   1/4  (1, 0)   active
01M9SZEPVB        U   note  Project code request                  -          -     0/0
01M9DEGG4Q      U     todo  Onboard new user: G. Hopper           open       2/4   2/4  (0, 1)   blocked
01M7Q2QA2T      k     todo  Onboard new user: K. Johnson          done       4/4   4/4  (0, 0)
01M8S1XAQ5    k       todo  Maintenance window in January         open       1/3   1/3  (1, 1)   active
01M8XTP8BS      U     todo  Order a replacement PSU               cancelled  0/1   0/0
01M6PD0RJ7  U         note  Reading list                          -          -     0/0
01M6PDA7KK    U       note  Slurm account policy                  -          -     0/0
01M6PDACVJ    U       note  Storage quota – notes                 -          -     0/0
01M9FFQXW3  k         todo  Read the "Slurm accounting" chapter   open       0/1   0/1  (0, 0)
```

The sum over the three roots is 8/16 (2 in progress, 2 blocked).

### Todo views

| View | Todos |
|---|---|
| active | `01M9SY6DNV` (Lovelace), `01M8S1XAQ5` (Maintenance: a stage in progress wins over a blocked one) |
| blocked | `01M9DEGG4Q` (Hopper) |
| open | `01M9SY6DNV`, `01M9DEGG4Q`, `01M8S1XAQ5`, `01M9FFQXW3` |
| done | `01M7Q2QA2T` (Johnson: three stages done, one skipped) |
| cancelled | `01M8XTP8BS` (PSU: its stage is not started; it counts in no roll-up) |
| all | the six above |

Due dates: Lovelace 2026-12-20, Maintenance 2027-01-12; the others have none.

Tags: `hpc` (4 items), `onboarding` (4), `maintenance` (1), `slurm` (2), `storage` (1),
`reading` (1).

### Links

| From | To |
|---|---|
| `01M6DN6WYE` Cluster operations | `01M6DPMPN2` Onboarding, `01M8S1XAQ5` Maintenance |
| `01M6DPMPN2` Onboarding | `01M6PDA7KK` Slurm account policy (written as `<noted:…>`) |
| `01M9SY6DNV` Lovelace | `01M6DPMPN2` Onboarding |
| `01M8S1XAQ5` Maintenance | `01M8XTP8BS` PSU |
| `01M6PDACVJ` Storage quota | `01M9SY6DNV` Lovelace, `01M3VNBWX1GF2843HFHAGFV84E` (**broken**: no such item) |
| `01M9FFQXW3` Chapter | `01M8S1XAQ5` Maintenance |

Backlinks follow from the table: Onboarding has 2, Maintenance 2, Lovelace 1, Policy 1, PSU 1.

### Resources and the archive

* Lovelace has two resources. `r8c1dn` (`https://slurm.schedmd.com/sacctmgr.html`) is archived
  as the blob `4c3a0d1273d48bc09510b822cd326ac1a29604d65beb72f5d29b1b8727f62a78`: 424 bytes of
  `text/html`, file name `sacctmgr.html`. The blob is a stand-in written for the tests, not the
  real page. The body of the item links to the same URL, so the UIs offer the archived copy
  there. `j2v6ys` has a note and no archive.
* Chapter has one resource, `u7b3fa`, without an archive.

### What else the items cover

* A tie: Policy and Storage quota have the same parent and the same `position` (`U`); the id
  decides, so Policy comes first.
* Id prefixes: `01M6PD` (6 characters) matches three items (Reading list, Policy, Storage
  quota), `01M6PDA` two; every other 6-character prefix is unique.
* Unknown keys, which are kept and written after the known keys: top-level `color` and `pinned`
  in Storage quota; `estimate_hours` in the `[todo]` table and `owner` in the second stage of
  Maintenance.
* Quoting: the title of Chapter contains `"` and is written as a literal string (`'…'`); the
  title of Storage quota contains a non-ASCII character.
* Project code request has an empty body: the file ends with the closing `+++` line.
* The body of Policy contains `+++` lines inside a code block.
* Maintenance has stages of its own and no `workflow`; PSU and Chapter use `simple`; the three
  onboarding todos use `new-user-account`.
* All five stage statuses occur.
* Event logs: the six todos and Storage quota have one (25 events in all); the five other notes
  have none, which is valid. Every event type occurs: `created` (7), `stage` (13), `state` (2),
  `moved` (1), `archived` (1), `comment` (1). Actors are `jo@laptop` and `sam`.

## `store-damaged`

A store with the defects that D21 says a reader must survive: 13 item files, of which 10 parse.
It has 16 docs (1 config, 1 workflow, 13 items, 1 event log) and no blob.

Store id `01M7W2Y823BDDF3D0K9XYEJFCR`, name `Damaged store`.

### Defects

| # | Defect | Item | Expected |
|---|---|---|---|
| 1 | missing parent | `01M7YRRV47` Orphan: its parent `01M6B8TER0YD1GNTSKF69634DV` does not exist | in `Index::lost` |
| 2 | cycle of two | `01M81EKCZ9` Cycle, first half and `01M81GWN9J` Cycle, second half: each is the parent of the other | both in `lost`; neither is a child of the other |
| 3 | cycle of one | `01M83PPHJ9` Its own parent | in `lost` |
| 4 | bad front matter: invalid TOML | `01M86CH475`: the string in line 4 of the file is not closed | `FormatError::Toml`; in `Index::unreadable` |
| 5 | bad front matter: no closing `+++` | `01M86FYZEZ` | `FormatError::Unterminated`; in `unreadable` |
| 6 | bad front matter: no `position` | `01M86KCVBV` | `FormatError::Field` with key `position`; in `unreadable` |
| 7 | stale `state`: stored `open`, stages done and skipped | `01M88YXV21` | read as `done`; `Item::validate` reports `todo.state`; `normalize` writes `done` |
| 8 | stale `state`: stored `done`, one stage not started | `01M892BPMG` | read as `open`; `Item::validate` reports `todo.state`; `normalize` writes `open` |
| 9 | event log with a line that is not JSON (line 2) and an event of the unknown type `renamed` (line 3) | `01M7W4N5KC` Healthy todo (the item file is valid) | `events::parse` returns 2 events: `created` and `comment` |

The items of defects 1 to 3 and 7 to 9 have no other defect: apart from the stale `state`, their
files are canonical and `validate` reports nothing else. `noted doctor` reports defects 1 to 8
and exits with 1.

### Tree

```
id          position  kind  title                              state (derived)  own   roll-up (in progress, blocked)
01M7W37D0Y  U         note  Healthy root                       -                -     3/5 (0, 0)
01M7W4N5KC    F       todo  Healthy todo                       open             0/1   0/1 (0, 0)
01M88YXV21    U       todo  Stale state: stored open, is done  done             2/2   2/2 (0, 0)
01M892BPMG    k       todo  Stale state: stored done, is open  open             1/2   1/2 (0, 0)

lost (in id order), each the root of its own subtree:
01M7YRRV47  U         note  Orphan                             -                -     1/2 (1, 0)
01M7YTFRPJ    U       todo  Child of the orphan                open             1/2   1/2 (1, 0)   active
01M81EKCZ9  U         note  Cycle, first half                  -                -     0/0
01M81K5WSD    U       note  Below the cycle                    -                -     0/0
01M81GWN9J  U         note  Cycle, second half                 -                -     0/0
01M83PPHJ9  U         note  Its own parent                     -                -     0/0

unreadable: 01M86CH475, 01M86FYZEZ, 01M86KCVBV
```

* `Index::roots` is `[01M7W37D0Y]`; `Index::lost` is `[01M7YRRV47, 01M81EKCZ9, 01M81GWN9J,
  01M83PPHJ9]`.
* Child of the orphan and Below the cycle have a parent that exists, so they are not lost
  themselves: they are children of a lost item and are reached through it.
* The index has 10 entries. Todo views: open `01M7W4N5KC`, `01M892BPMG`, `01M7YTFRPJ`; active
  `01M7YTFRPJ`; done `01M88YXV21`; blocked and cancelled none.
* The two halves of the cycle link to each other in their bodies, so each has one backlink.

## `store-v12`

Schema 2, `Cluster board`: 14 docs (1 config, 2 workflows, 9 items, 2 event logs), no blob
or device state. The workflows are `simple` and `onboarding`. The logs belong to T1 (creation,
two stage changes and one label change) and T3 (one unknown event).

| Key | Item id | Title | Parent |
|---|---|---|---|
| N1 | `01M8RQKRF80000000000000001` | Operations | root |
| T1 | `01M8RQKSEG0000000000000002` | Onboard new user: A. Lovelace | N1 |
| T2 | `01M8RQKTDR0000000000000003` | Onboard new user: G. Hopper | N1 |
| T3 | `01M8RQKVD00000000000000004` | Rebuild the login node | N1 |
| T4 | `01M8RQKWC80000000000000005` | Order spare disks | root |
| T5 | `01M8RQKXBG0000000000000006` | Renew the TLS certificate | root |
| T6 | `01M8RQKYAR0000000000000007` | Retire the old scratch file system | root |
| T7 | `01M8RQKZA00000000000000008` | Order a replacement PSU | root |
| N2 | `01M8RQM0980000000000000009` | Runbook: Slurm | root |

* Board: Unsorted T5; `todo` T2 and closed T7 (cancelled); `doing` T1 (`U`), T3 (`k`);
  `blocked` T4; `done` only closed T6 (done).
* Label counts: `blocked` 2, `doing` 2, `done` 1, `hardware` 1, `hpc` 3, `reading` 1,
  `todo` 2. Only `hardware` and `reading` are undefined.
* Waiting: T1 Mail; T2 Slurm and Mail; T3 Reinstall and Test; T4 Order. T3 has the four
  diagnostics: dangling `zzzzzz`, cycle (Reinstall needs Test), started waiting Reinstall,
  and two column labels. It has no other damage.
* Stage note spellings: T1 Okta has a basic multiline `sh` fence, T2 Slurm a literal
  multiline path, and T3 Test an escaped `+++` line. T1 has a two-line resource note;
  N2 has Rust, shell, Julia, TOML and unrecognised fences.
