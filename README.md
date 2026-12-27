# noted

`noted` keeps notes, todos and activity in plain files. Notes and todos share one tree, and
each todo can have its own checklist of stages. Use the terminal UI on your laptop, even
offline, and the web dashboard on your phone when online. One binary provides the CLI, terminal
UI, dashboard and sync server.

## Install

**From source:** Install Rust 1.88 or newer and a C toolchain (for `ring`). From the root of a
checkout of this repository, run:

```sh
cargo install --locked --path crates/noted
noted --version
```

Put Cargo's bin directory (usually `$HOME/.cargo/bin`) on your `PATH`. To build without installing,
use `cargo build --locked --release -p noted`; the binary is `target/release/noted`.

**From a release:** On the [Releases page](https://github.com/JBlaschke/noted_rs/releases), download
the archive for your platform and `SHA256SUMS` from the same release:

| Platform | Archive |
| --- | --- |
| Linux, Intel or AMD 64-bit (`x86_64`) | `noted-x86_64-unknown-linux-musl.tar.gz` |
| Linux, ARM 64-bit (`aarch64`) | `noted-aarch64-unknown-linux-musl.tar.gz` |
| macOS, Intel (`x86_64`) | `noted-x86_64-apple-darwin.tar.gz` |
| macOS, Apple silicon (`arm64`) | `noted-aarch64-apple-darwin.tar.gz` |

Use the musl binary on glibc-based Linux distributions too. Run the commands for your OS in the
download directory. They check just the selected archive and extract it only if verification passes.

**Linux:**

```sh
archive="noted-$(uname -m)-unknown-linux-musl.tar.gz"
checksum=$(awk -v archive="$archive" '$2 == archive' SHA256SUMS) &&
  [ -n "$checksum" ] &&
  printf '%s\n' "$checksum" | sha256sum -c - &&
  tar -xzf "$archive"
```

**macOS:**

```sh
arch=$(uname -m)
if [ "$arch" = arm64 ]; then arch=aarch64; fi
archive="noted-$arch-apple-darwin.tar.gz"
checksum=$(awk -v archive="$archive" '$2 == archive' SHA256SUMS) &&
  [ -n "$checksum" ] &&
  printf '%s\n' "$checksum" | shasum -a 256 -c - &&
  tar -xzf "$archive"
```

Each archive contains a single `noted` executable. From the directory containing the extracted
binary, install it and check that it runs:

```sh
sudo install -m 0755 ./noted /usr/local/bin/noted
noted --version
```

## Quick start: clone, edit offline, sync back

First seed the authoritative store. Choose one setup:

- **Local rehearsal:** Use two laptop terminals. In the first (acting as the server), run the
  commands below. Use a new directory, or choose another name if `noted-demo-server` already
  exists. This unauthenticated server is for this machine only.

  ```sh
  noted init "$HOME/noted-demo-server" --name Demo
  cd "$HOME/noted-demo-server"
  noted add 'Trip planning'
  noted add --parent '@Trip planning' --todo 'Book train'
  noted serve --bind 127.0.0.1:7890
  ```

  Leave it running. Open `http://127.0.0.1:7890` on the same machine and check that **Book train**
  is under **Unsorted** on the **Board**. That browser stands in for the phone.
- **Real phone:** Follow [Run a server behind TLS](#run-a-server-behind-tls), which seeds the same
  example. Continue once the public HTTPS dashboard is reachable from your phone, you can sign
  in, and you have the laptop device token.

### 1. Clone onto the laptop

In the **other laptop terminal**, choose a fresh destination (do not run `noted init` there).
For the rehearsal, press Enter at the token prompt. For the deployed server, replace the URL
with its public HTTPS origin and paste the device token at the hidden prompt.

```sh
noted clone http://127.0.0.1:7890 "$HOME/noted-demo-laptop"
cd "$HOME/noted-demo-laptop"
noted tree
```

Run the remaining laptop commands from this directory. In `.noted/local.toml` on the **laptop**,
set `auto_sync = false` inside the existing `[remote]` table; keep the URL and other settings.
This disables TUI sync at startup, on its timer, and after local changes. It does not disable
manual sync or affect the dashboard. Set it before opening the TUI for the exercise.

### 2. Make one edit on each device

Disconnect the laptop from the server (or leave auto-sync off for the loopback rehearsal).
Open the terminal UI:

```sh
noted tui
```

Press `1` for Items. Select **Trip planning**, expand it with `l` if necessary, and select
**Book train** using the arrow keys. Press `r`, replace the title with **Book night train**,
and press Enter to save. The laptop now has the new title but the stage is still open.

On the **online phone** (or the local browser in the rehearsal), open **Items** and find **Book
train** under **Trip planning**. Open it and tick its sole stage in **Stages**. This saves
directly to the server; the item now shows **Done**. The **Open todos** preset
leaves out completed todos, so choose **Done** or **All** there to find it again. On the
**Board** the card stays in its column (**Unsorted**, in this store) and moves into that
column's **Closed** part. The phone still sees the old title; the laptop still has its own
rename and no stage change.

### 3. Reconnect and sync once on the laptop

Press `u` once in the TUI and wait for sync to finish, **or** quit with `q` and run this once
from the laptop store:

```sh
noted sync
```

That one action pulls the phone's stage change, merges it with the offline rename and pushes the
combined result. The laptop tree and the phone dashboard (refresh if needed) now show **Book
night train** with progress **1/1**. There is no sync action on the phone.

### Recover a conflict

If both sides edit the same field differently, the server value wins and `noted sync` reports a
parked conflict. The complete local version is saved in `.noted/conflicts/` on the laptop. Run
`noted conflicts list`, then `noted conflicts show ID` with the listed conflict ID to compare the
parked versions. Choose one:

- `noted conflicts restore ID` replaces the current local document with the **whole** parked
  version and clears the conflict. Review before doing this: it can replace unrelated changes
  already merged into that document. Sync again to send the new local edit to the server.
- `noted conflicts drop ID` discards the parked copy and leaves the current document as it is.

Sync can also keep recovery copies, for example when it pulls a deletion or resumes an
interrupted write. The CLI prints their paths relative to the laptop store. In the TUI, press
`S` and scroll **Recovery paths** with `j`/`k` or the page keys. The last nonempty list stays
available for the rest of the session, even after an idle sync. You can inspect those files
directly, including when there are no parked conflicts.

## Organize your notes and todos

Run item commands in a store, such as the laptop clone above. The CLI also accepts `--store DIR`
if you are working elsewhere. A `REF` is an item ID, a unique ID prefix of at least six characters,
or `@words` matching exactly one title. Quote references with spaces.

Notes and todos can both contain child notes or todos. The tree rolls up the stages of
non-cancelled todos in each subtree. Done and skipped stages count toward completion; a todo
with all stages done or skipped is complete. A due date is overdue if it is before today in the
dashboard server's time zone, or in the laptop's time zone when you're using the TUI there.

### In the dashboard

The dashboard has the tabs **Board**, **Items**, **Workflows** and **Labels**, and **Sync** in a
store that has a remote. The search box in the header searches items.

**Items** is one list of everything. It shows the tree by default and a flat list when you
choose another **Sort**. Narrow it with **Search**, **Kind**, **State**, **Label** and **Due**, or
with the presets **All**, **Open todos**, **Blocked**, **Overdue** and **Done**. A title opens in
the preview beside the list; **Open** there shows the whole item, and **New note** and **New
todo** create one. Old bookmarks to `/todos`, `/tree` and `/search` lead here.

![The Items tab: the tree, the filter bar and the preview of one todo](docs/img/web-items.png)

**Board** has one column per label (a new store gets **todo**, **doing**, **blocked** and
**done**; `noted board init` sets them up in an older one) and an **Unsorted** column for todos
that no column holds. A card sits
in the column whose label it carries. Move a card with **Move to** on the card, or drag it when
scripts are on; **Undo** takes the last move back, and `U` does the same from the keyboard. The
**⋯** menu of a column renames, recolours, moves or removes it, and **+ Add column** adds one.

![The Board tab with the columns todo, doing and blocked](docs/img/web-board.png)

Open an item for its stages, attributes, child and linked items, resources and activity. **Edit**
opens the editor: the Markdown body, its preview and the title, labels, due date and parent, in
one form that you save once.

![The editor page: body, preview and details](docs/img/web-editor.png)

To move an item, press the pencil beside **Parent** on its page. The pop-over holds the whole
tree: open a branch with its triangle, pick a row and press **Move**. **Now under** names the
current parent and **Chosen** your pick. The item itself and everything below it are not offered,
so no choice can make a cycle. **Find a parent…** narrows the rows by title when scripts are on.
**Wider view** shows the same tree as a page, where the search is an ordinary form and works
without scripts. The editor page and the New item page have the same tree behind **Choose…**.

In the TUI, the header tells you where you are and the bottom row hints at the keys. Press `1`
for Items, `2` for open todos by due date, `3` for Board, `4` for Workflows and `S` for Sync;
`Enter` on a row opens the item. `/` filters the items, `Ctrl-P` or `:` opens a searchable
palette of the current view's actions and `u` syncs now. In Items, `z` changes the sort order,
`#` filters by label, `[` and `]` step through the states, `f` cycles the kind and `0` clears every
filter, `m` moves the item under another parent (see below) and `J`/`K` move it among its
siblings. In Board, `h`/`l` choose a column, `H`/`L` move the card to the next column, `J`/`K`
move it within its column, `m` picks a column, `U` undoes the move, and `N`, `f`, `r`, `C`, `D`
add a column, change its label, rename the label, change its colour and remove it. Press `?` for
the view's keys, or `F1` while the filter line has the keyboard (there `?` is part of the query);
`q` quits.

```
 ╭ Items 9 ───────────────────────────────────────╮╭ Operations ──────────────────────────────────╮
 │ / text  kind:todo  state:open  #label … 9 of 9 ││                                              │
 │ › ▸ • Operations                     ▰▱▱▱▱ 2/9 ││                                              │
 │     ⊘ Order spare disks              ▱▱▱▱▱ 0/2 ││                                              │
 │     ○ Renew the TLS certificate      ▱▱▱▱▱ 0/1 ││                                              │
 │     ● Retire the old scratch file s… ▰▰▰▰▰ 2/2 ││                                              │
 │     ⊖ Order a replacement PSU        ▱▱▱▱▱ 0/1 ││                                              │
 │     • Runbook: Slurm hpc reading               ││                                              │
 ╰────────────────────────────────────────────────╯╰──────────────────────────────────────────────╯
 a add · t todo · T child todo · e edit · : commands · ? help
 noted  Cluster board  Items
```

In the TUI, `m` in Items asks for the new parent. The prompt lists the whole tree as an outline,
"Top level" first, with the current parent marked `(now)`. The item itself and everything below
it are left out. Type to filter the rows by their text, press Enter to move the item to the end of
the chosen parent's children, and Esc to cancel. A row with seven or more
ancestors ends with "in PARENT", so that deep rows stay readable.

```
 ╭ new parent of “Onboard new user: A. Lovelace” ─────────────────────────────╮
 │   Top level                                                                │
 │ › Operations (now)                                                         │
 │     Onboard new user: G. Hopper                                            │
 │     Rebuild the login node                                                 │
 │   Order spare disks                                                        │
 │   Renew the TLS certificate                                                │
 │   Retire the old scratch file system                                       │
 │   Order a replacement PSU                                                  │
 │   Runbook: Slurm                                                           │
 │ ›                                                                          │
 ╰───────────────────────────────────────────────────enter accept · esc cancel╯
```

Create a reusable checklist with `noted workflow new trip`. In the editor that opens, replace
the draft with this TOML and save:

```toml
name = "Trip checklist"

[[stages]]
name = "Pick a route"

[[stages]]
name = "Buy tickets"

[[stages]]
name = "Pack"
```

```sh
noted add --parent '@Trip planning' --workflow trip 'Prepare for trip'
noted todo set '@Prepare for trip' 1 in_progress
noted todo tick '@Prepare for trip' 1
noted tree
```

Stage names are yours to choose; stage statuses are `not_started`, `in_progress`, `blocked`,
`done` and `skipped`. Todos copy their stages when created. Later workflow edits affect future
todos only. Without a custom workflow, a new store uses `simple`, with one stage named **Done**.

The stages of a todo belong to that todo, whether they came from a workflow or not. **Stages**
on the item page says where they started, "Started from workflow NAME" or "Own stages", and
**Edit stages** opens the stage page. It shows the stages as cards beside their graph. Rename,
reorder, add and remove stages and tick what each one needs, then press **Save stages**: the
whole list is saved in one change, and **What saving does** says what it will remove. A stage
that has a status other than not started, or a note, goes only when you tick the box for it. A
todo keeps at least one stage. If the todo changed meanwhile, nothing is saved and the page
shows your draft again, marking what differs in the todo now.

To start a todo with no ready-made workflow, choose **None, my own stages** in the workflow list
of the New item page, or press **Create and edit stages** to make the todo and open its stage
page. The todo gets one stage, **Done**, and no workflow. On the command line:

```sh
noted add --own-stages 'Plan the move'
noted todo stage add '@Plan the move' 'Pack the boxes'
noted todo stage add '@Plan the move' 'Book movers' --after 1
noted todo stage rename '@Plan the move' Pack 'Pack the boxes now'
noted todo stage mv '@Plan the move' 'Book movers' 1
noted todo stage rm '@Plan the move' 'Book movers'
```

A stage is named by its ID, its number or a unique start of its name. `noted todo needs` sets
what a stage waits for.

In the TUI, `t` and `T` ask which workflow the new todo starts from; the last choice is **None,
my own stages**. On a terminal of at least 120 columns and 28 rows, the preview of a todo in Items
and the Item view's **Stages** panel draw the stage graph when some stage waits for another and
the drawing fits the pane. In the Item view, `Tab` moves the focus from the stage list into that
graph. There `h`, `j`, `k`, `l` or the arrow keys walk from stage to stage along the edges, and
the keys of the list act on the stage that the graph has selected: `r` renames it, `n` sets its
needs, `s` its status, `Space` ticks it, `a` adds a stage after it, `J` and `K` move it and `d`
removes it (after asking). `Tab` again goes on to the next panel and `Shift-Tab` back to the list.
On a smaller terminal the list works as before and there is no graph focus.

```
 ╭ Stages 1/3 ──────────────────────────────────────────────────────╮
 │     ● Request Okta …─┬─▶› ◐ Provision Slu…─┬─▶  ○ Send welcome … │
 │                      ╰─────────────────────╯                     │
 │                                                                  │
 │   ● Request Okta PAM OPA  done                                   │
 │     └ Confirm the request. …                                     │
 │   ◐ Provision Slurm account  in progress ← Request Okta PAM OPA  │
 │   Waiting for the project code                                   │
 │   ○ Send welcome mail  not started waiting ← Request Okta PAM    │
 │   OPA, Provision Slurm account                                   │
 ╰──────────────────────────────────────────────────────────────────╯
 space tick · s status · n needs · h previous layer · l next layer · tab region · : commands · ? help
```

In the TUI, `e` edits the item's Markdown body. `Ctrl-S` saves (with Vim keys on, which is the
default, `:w` saves too), `F2` toggles the Markdown preview, and `Esc` asks before leaving with
unsaved edits. If the body changes elsewhere, your text stays
in the editor; `Ctrl-O` writes a private draft file and shows its path. Use `E` or `noted edit REF`
to open the whole item file in `$VISUAL`, `$EDITOR` or `vi`. If a change elsewhere prevents the
external editor's save, the error gives you the retained draft path, as with `noted workflow edit`.

Use a Markdown link like `[trip notes](noted:ITEM_ID)` to link to another item by its stable ID.
To attach an external link and save a copy, for example:

```sh
noted link '@Trip planning' https://example.org/ --title 'Example resource'
noted archive '@Trip planning' --url https://example.org/
```

Archiving fetches the URL from the machine running the command; it requires network access.
The built-in archiver removes scripts from HTML; other media such as PDFs are saved as fetched.
The original URL stays attached, and the saved copy can sync with the item. In the TUI's Item
view, `Tab` and `Shift-Tab` move between **Stages**, **Body**, **Children**, **Links** and
**Resources**. In **Resources**, select **archived copy** and press `o`. Press `s` in the preview
to save the complete file to a new path. On a small terminal, press `m` when prompted to read a
long error or draft recovery path. `Esc` closes the details, then closes the preview and returns
to the same archive row. A laptop configured for lazy blobs needs a connection on the first
open and can reopen the cached copy offline.

### Links and files as resources

An item's **Resources** hold links and files. In the dashboard they are cards on the item's page:

![The Resources card of an item: a link and a file](docs/img/web-resources.png)

* **Add link** takes an address, an optional title and, if you like, **Archive now**. A link's
  buttons are **Open**, **Archive**, **Note**, **Edit** (address and title) and **Delete**.
* **Attach file** takes a file of at most 64 MiB and an optional title; without one the card shows
  the file's own name. A file's buttons are **Open** (in a new tab, for types the browser may
  show), **Download**, **Note**, **Edit** (the title) and **Delete**. Each button works without
  scripts, and a stale form keeps what you typed.
* **Delete** asks first. Deleting a file resource removes the card only: the bytes stay in the
  store's `blobs/`.

On the command line, `noted attach` stores a file and `noted unlink` removes a link or a file;
`noted show` prints each resource with the id that `unlink` takes:

```sh
noted attach '@Trip planning' ./tickets.pdf --title 'Train tickets'
noted show '@Trip planning'
noted unlink '@Trip planning' RESOURCE
```

In the TUI's Item view, the **Resources** panel takes these keys on the selected row:

```
 ╭ Resources 2 ───────────────────────────────────────────────────────────────────────────────────╮
 │   [not archived] Sample account guide                                                          │
 │     └ Read the sample guide.                                                                   │
 │ › file  Account checklist  Text 78 bytes                                                       │
 ╰────────────────────────────────────────────────────────────────────────────────────────────────╯
 f attach · a add link · r title · O open · s save · o show · e note · : commands · ? help
```

| Key | What it does |
| --- | --- |
| `f` | Attach a file; it asks for the path. |
| `a` | Add a link. |
| `r` | Edit the selected link (address and title) or the title of the selected file. |
| `d` | Remove the selected resource; it asks first, and a file's bytes stay in the store. |
| `o` | Open a link, or show a file's contents in the terminal; `s` there saves them. |
| `O` | Open the selected file in the system's viewer. |
| `s` | Save a copy of the selected file; it asks for a new path. |

## Files in a store

| Path | What's in it |
| --- | --- |
| `items/ID.md` | Markdown body after `+++`-delimited TOML front matter. The stable ID, `parent` and `position` describe the tree without nested directories. |
| `noted.toml`, `workflows/SLUG.toml` | Shared TOML settings and reusable stage templates. |
| `items/ID.events.jsonl` | Item activity, one JSON object per line. |
| `blobs/` | Archive bytes keyed by SHA-256, with JSON descriptions. |
| `.noted/` | Private per-store state on this device: local TOML settings, credentials, the JSON Lines change journal, JSON sync state, parked conflicts and retained editor drafts. It does not sync. |

Use the CLI's `--json` output for scripts (`noted tree --json`, for example). See
[the format specification](docs/DESIGN.md#4-store-format-schema-1) for details.

## Run a server behind TLS

These steps use a **Linux server with systemd**. Use a DNS name you control in place of
`notes.example.org`, with DNS pointing at the TLS proxy. Install the binary at
`/usr/local/bin/noted` and obtain the `deploy/` examples from the matching source checkout.
Run the following in an admin terminal on the **server**, from that checkout's root. Create the
dedicated system account once (skip `useradd` if the `noted` service user already exists).
`sudo -H -u noted` runs the command with the service user's home directory:

```sh
sudo useradd --system --user-group --home-dir /var/lib/noted --shell /usr/sbin/nologin noted
sudo install -d -m 0700 -o noted -g noted /var/lib/noted
sudo -H -u noted /usr/local/bin/noted init /var/lib/noted --name Demo
sudo -H -u noted /usr/local/bin/noted add --store /var/lib/noted 'Trip planning'
sudo -H -u noted /usr/local/bin/noted add --store /var/lib/noted --parent '@Trip planning' --todo 'Book train'
```

**Dashboard users:** In the server terminal, run the password hashing command and type a strong
password at its hidden prompt. Keep the password for phone sign-in.

```sh
/usr/local/bin/noted server hash-password
```

Create `/var/lib/noted/.noted/server.toml` owned by `noted:noted`, mode `0600`. For a fresh setup,
create the empty file with the command below, then edit it with `sudoedit`. Put the actual public
HTTPS origin and the generated password hash into this TOML. `base_url` belongs at the top level
(above `[[users]]`); it enables secure browser cookies and matches the proxy's public origin.

```sh
sudo install -m 0600 -o noted -g noted /dev/null /var/lib/noted/.noted/server.toml
sudoedit /var/lib/noted/.noted/server.toml
```

```toml
bind = "127.0.0.1:7890"
base_url = "https://notes.example.org"

[[users]]
name = "owner"
password_hash = "PASTE_THE_GENERATED_ARGON2ID_HASH_HERE"

[archive]
allow_private = false
```

**Sync devices:** In a private server terminal, run the following as the service user. The command
stores only the token's hash in the server configuration and prints the raw token once. Transfer
it securely to the laptop (for example via a password manager) for the hidden clone prompt. Use a
different token name for each device.

```sh
sudo -H -u noted /usr/local/bin/noted server token create laptop --config /var/lib/noted/.noted/server.toml
```

Browser users sign in with a password and receive a session cookie. A device token authenticates
sync API requests; it does not sign a user into the dashboard. Both have access to the same store.
Keep raw passwords and tokens out of command arguments, shell history, and recorded terminals.
The laptop saves the token in `.noted/credentials.toml` (mode `0600`); keep it and the server's
`.noted/server.toml` and `.noted/sessions.json` private and out of version control. To revoke a
device after deployment, substitute its token name for `laptop` below. The server reads users
and token hashes at startup. For a replacement token on an existing laptop clone, paste it at
the hidden `noted login` prompt.

```sh
sudo -H -u noted /usr/local/bin/noted server token revoke laptop --config /var/lib/noted/.noted/server.toml
sudo systemctl restart noted.service
```

**Start the service:** From the checkout root on the server, install and start the unit. It runs
as `noted` against `/var/lib/noted`, with the config file at the path used above.

```sh
sudo install -m 0644 deploy/noted.service /etc/systemd/system/noted.service
sudo systemctl daemon-reload
sudo systemctl enable --now noted.service
sudo systemctl status noted.service
```

**Configure the proxy:** Use [deploy/Caddyfile](deploy/Caddyfile) or
[deploy/nginx.conf](deploy/nginx.conf). Set the public hostname and provision a publicly trusted
TLS certificate (Caddy can obtain one automatically when public DNS and ports are ready). Install
the example in your proxy's configuration and reload the proxy. Keep the backend on
`127.0.0.1:7890`; the proxy should preserve the public `Host` and forward the whole site, including
the sync and event endpoints. The phone and laptop connect to the HTTPS origin, never the backend
port. Before cloning, open the public URL on the phone, sign in as `owner` and confirm that
**Book train** appears under **Unsorted** on the **Board**. A running systemd unit by itself does
not verify TLS or login.

## Command reference

Use `noted help` for the full list and `noted todo set --help`, for example, for flags and
arguments of a subcommand. Running `noted` without a subcommand opens the terminal UI.
Global options include `--store DIR`, `-q` for errors only and `-v` for more diagnostics.

<!-- The lines in this block are checked against the binary's --help. -->
```text
noted init — Create a store
noted clone — Create a local store from a server (asks for a token)
noted remote — Configure the remote of this store
noted remote set — Set the URL of the remote
noted remote show — Print the remote
noted remote remove — Remove the remote and its token
noted login — Store an API token for the remote
noted sync — Pull, merge, push
noted status — Show pending local changes, parked conflicts and the last sync
noted conflicts — List, show, restore or drop parked conflicts
noted conflicts list — List the parked conflicts (the default)
noted conflicts show — Show both versions of a parked conflict
noted conflicts restore — Write the parked version back as a new local edit
noted conflicts drop — Remove a parked conflict
noted tui — Open the terminal UI (the default command)
noted serve — Serve the web dashboard and the sync API
noted add — Add a note or a todo
noted ls — List the children of an item, or the root items
noted tree — Draw the tree below an item, or the whole tree
noted show — Show one item
noted edit — Open an item file in $VISUAL, $EDITOR or vi
noted mv — Move an item to a new parent or a new place among its siblings
noted rm — Delete an item
noted todo — List todos and change their stages
noted todo ls — List todos
noted todo set — Set the status of a stage
noted todo tick — Mark a stage done
noted todo cancel — Cancel a todo
noted todo reopen — Reopen a cancelled todo
noted todo needs — Set the prerequisites of a stage
noted todo note — Edit the text of a stage
noted todo stage — Change the stages of a todo
noted todo stage add — Add a stage
noted todo stage rename — Rename a stage
noted todo stage mv — Move a stage to another place
noted todo stage rm — Remove a stage; the last stage of a todo stays
noted label — Manage labels on items and in the store
noted label ls — List defined and carried labels
noted label add — Add labels to an item
noted label remove — Remove labels from an item
noted label define — Create or update a label definition
noted label rename — Rename a label throughout the store
noted label delete — Delete a label throughout the store
noted board — Show the board or arrange its cards
noted board init — Initialize the default board columns
noted board columns — List or set the board columns
noted board mv — Move a card to a column and position
noted link — Add a link to an item
noted attach — Attach a local file to an item as a resource
noted unlink — Remove a link or a file from an item; the file's bytes stay in the store
noted archive — Archive the links of an item into the store
noted repo — Add, clone, update and inspect the git repositories of an item
noted repo add — Add a repository to an item (runs no git)
noted repo edit — Change a repository of an item (runs no git)
noted repo clone — Clone a repository to this device, or move its clone to the pin
noted repo update — Pin the tip of the branch and move the clone to it when nothing is lost
noted repo status — Show where the clone stands against the pin (never uses the network)
noted repo path — Print the directory of the clone and nothing else
noted workflow — List, create and edit workflows
noted workflow ls — List the workflows of the store
noted workflow new — Create a workflow and open it in the editor
noted workflow edit — Open a workflow in the editor
noted workflow stages — List a workflow's stages and prerequisites
noted workflow stage — Change the stages of a workflow
noted workflow stage add — Add a stage
noted workflow stage rename — Rename a stage
noted workflow stage describe — Edit a stage description
noted workflow stage needs — Set a stage's prerequisites
noted workflow stage mv — Move a stage to another row
noted workflow stage rm — Remove a stage
noted doctor — Validate the store, rebuild caches, report lost items
noted server — Manage the users and tokens of a server
noted server hash-password — Ask for a password and print its hash for `password_hash` in the configuration file
noted server token — Create or revoke the API tokens of sync clients
noted server token create — Create a token, print it once and store its hash in the configuration file
noted server token revoke — Remove a token from the configuration file
noted help — Print this message or the help of the given subcommand(s)
```
