//! Every bound of the system in one place (D22). Front ends take their limits from here.

use std::time::Duration;

/// Largest doc (item, event log, workflow, config, blob description) in bytes: 1 MiB.
pub const MAX_DOC_BYTES: u64 = 1 << 20;
/// Largest blob in bytes: 64 MiB.
pub const MAX_BLOB_BYTES: u64 = 64 << 20;
/// Most simultaneous blob uploads to one server, including unfinished disk writes.
pub const MAX_BLOB_UPLOADS: usize = 2;
/// Absolute time budget for receiving a blob body.
pub const BLOB_UPLOAD_TIMEOUT: Duration = Duration::from_secs(300);
/// Most entries in one page of changes.
pub const MAX_CHANGE_PAGE: usize = 1000;
/// Largest form body the web pages accept, in bytes (a doc plus the other fields).
pub const MAX_FORM_BYTES: u64 = MAX_DOC_BYTES + (64 << 10);

/// Default for `archive.max_bytes`: the most an archive fetch may download, 50 MiB.
pub const ARCHIVE_MAX_BYTES: u64 = 50 << 20;
/// Largest single asset (image, stylesheet, icon) that the archiver inlines: 5 MiB.
pub const ARCHIVE_MAX_ASSET_BYTES: u64 = 5 << 20;
/// Time allowed for one archive, including its assets or the external command.
pub const ARCHIVE_TIMEOUT: Duration = Duration::from_secs(30);
/// Most dashboard archive jobs admitted at once per process.
pub const ARCHIVE_MAX_CONCURRENT: usize = 2;
/// Most outstanding system archive lookups per process, including timed-out callers.
pub const ARCHIVE_MAX_RESOLVERS: usize = 4;
/// Most redirects followed for one fetched URL.
pub const MAX_REDIRECTS: u32 = 5;

/// Maximum source bytes interpreted for a terminal archive preview. Export retains the rest.
pub const ARCHIVE_PREVIEW_BYTES: u64 = 32 << 10;

/// Most pull-and-push rounds of one `sync` call.
pub const MAX_SYNC_ROUNDS: u32 = 5;
/// Idle time after the last local change before the TUI syncs by itself.
pub const AUTO_SYNC_IDLE: Duration = Duration::from_secs(10);
/// Default for `remote.interval`.
pub const AUTO_SYNC_INTERVAL: Duration = Duration::from_secs(300);

/// Most bytes of a cleaned file name that a file resource keeps: 120.
pub const MAX_FILE_NAME_BYTES: usize = 120;
/// Most bytes of a file name's extension that the cleaning keeps when it cuts a long name: 16.
pub const MAX_FILE_EXT_BYTES: usize = 16;
/// Bytes at the start of a file that decide its media type: 8 KiB.
pub const FILE_HEAD_BYTES: usize = 8 * 1024;

/// Most characters in an item title.
pub const MAX_TITLE_CHARS: usize = 200;
/// Most characters in a stage name.
pub const MAX_STAGE_NAME_CHARS: usize = 200;
/// Most characters in a tag.
pub const MAX_TAG_CHARS: usize = 32;
/// Length of the short ids of stages and resources.
pub const SHORT_ID_LEN: usize = 6;
/// Fewest characters of an id prefix that the command line accepts as an item reference.
pub const MIN_REF_PREFIX: usize = 6;

/// Quiet time after a file-watcher event before the store reconciles.
pub const RECONCILE_DEBOUNCE: Duration = Duration::from_millis(200);
/// Rescan even without a native notification, to recover from lost filesystem events.
pub const WATCH_RESCAN_INTERVAL: Duration = Duration::from_secs(5);

/// Lifetime of a web session.
pub const SESSION_LIFETIME: Duration = Duration::from_secs(30 * 24 * 60 * 60);
/// Failed sign-ins after which a name is locked.
pub const LOGIN_MAX_FAILURES: u32 = 10;
/// How long a name stays locked.
pub const LOGIN_LOCK: Duration = Duration::from_secs(15 * 60);
/// Most password checks that run at the same time.
pub const LOGIN_MAX_CONCURRENT: usize = 2;
/// Time the server gives open requests at shutdown.
pub const SHUTDOWN_GRACE: Duration = Duration::from_secs(8);
/// Interval of the keep-alive comment on SSE streams.
pub const SSE_KEEP_ALIVE: Duration = Duration::from_secs(15);

/// Maximum label definitions.
pub const MAX_LABELS: usize = 64;
/// Maximum configured board columns.
pub const MAX_BOARD_COLUMNS: usize = 16;
/// Maximum prerequisites of a stage.
pub const MAX_STAGE_NEEDS: usize = 32;
/// Maximum characters in a label description.
pub const MAX_LABEL_DESCRIPTION_CHARS: usize = 200;
/// Code bytes highlighted per page or editor draw.
pub const HIGHLIGHT_MAX_BYTES: usize = 128 * 1024;
/// Highlighting deadline for one page.
pub const HIGHLIGHT_PAGE_TIME: Duration = Duration::from_millis(250);
/// Longest line highlighted.
pub const HIGHLIGHT_MAX_LINE_BYTES: usize = 4 * 1024;
/// Highlighting deadline for one editor draw.
pub const HIGHLIGHT_STEP_TIME: Duration = Duration::from_millis(8);

/// Most undo groups the TUI editor keeps; the oldest go first.
pub const EDITOR_HISTORY_STEPS: usize = 1000;
/// Most bytes of removed and inserted text the TUI editor keeps for undo: 4 MiB.
pub const EDITOR_HISTORY_BYTES: usize = 4 * 1024 * 1024;

/// Maximum cards drawn per half-column.
pub const BOARD_COLUMN_CARDS: usize = 50;
/// Maximum visible child todos in the tracker, before the overflow row.
pub const GRAPH_MAX_CHILDREN: usize = 8;
/// Maximum nodes in a graph, including bends and item relations.
pub const GRAPH_MAX_NODES: usize = 200;
/// Most rows the Items page and the TUI ask of `Index::items`; the page says "first 2000 of N".
pub const MAX_ITEM_ROWS: usize = 2000;
/// Maximum plans for one operation.
pub const MAX_PLAN_ATTEMPTS: usize = 5;

/// Most bytes of a stored repository address (`git`); an HTTPS address with a deep path is under 200.
pub const MAX_GIT_ADDRESS_BYTES: usize = 512;
/// Most bytes of a stored branch or tag name (`git_ref`).
pub const MAX_GIT_REF_BYTES: usize = 200;
/// Time a `git clone` gets in batch mode.
pub const GIT_CLONE_TIMEOUT: Duration = Duration::from_secs(30 * 60);
/// Time a `git fetch` gets in batch mode.
pub const GIT_FETCH_TIMEOUT: Duration = Duration::from_secs(10 * 60);
/// Time every `git` command that does not use the network gets.
pub const GIT_LOCAL_TIMEOUT: Duration = Duration::from_secs(30);
/// Time between the `TERM` and the `KILL` that stop a `git` child.
pub const GIT_STOP_GRACE: Duration = Duration::from_secs(3);
/// Tick of the supervisor that watches a `git` child.
pub const GIT_POLL: Duration = Duration::from_millis(100);
/// Bytes of one `git` command's output that are kept; the rest is read and dropped: 256 KiB.
pub const GIT_MAX_OUTPUT_BYTES: usize = 256 * 1024;
/// Lines of git's own text shown in an error.
pub const GIT_MESSAGE_LINES: usize = 12;
/// Size at which a running clone is stopped: 2 GiB.
pub const CLONE_MAX_BYTES: u64 = 2 * 1024 * 1024 * 1024;
/// Most that `--max-size` may raise the size at which a running clone is stopped to: 64 GiB.
pub const CLONE_MAX_SIZE_CEILING: u64 = 64 * 1024 * 1024 * 1024;
/// Free space needed to start a clone: 512 MiB.
pub const CLONE_MIN_FREE_BYTES: u64 = 512 * 1024 * 1024;
