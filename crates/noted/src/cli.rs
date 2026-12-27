//! The command line of `docs/DESIGN.md` §6 as a clap definition. Parsing only: the commands
//! are in `cmd/`.

use std::path::PathBuf;

use clap::{ArgAction, Args, Parser, Subcommand, ValueEnum};
use noted_core::{StageStatus, TodoView};

/// Notes, todos and activities in plain files.
#[derive(Debug, Parser)]
#[command(
    name = "noted",
    version,
    propagate_version = true,
    max_term_width = 100
)]
#[command(
    after_help = "REF is an item id, a unique id prefix of at least 6 characters, or \
    @WORDS when exactly one title contains every word.\n\
    Exit codes: 0 success, 1 runtime error, 2 usage error."
)]
pub struct Cli {
    /// The flags that every command takes.
    #[command(flatten)]
    pub global: Global,
    /// The command; none is the same as `tui`.
    #[command(subcommand)]
    pub command: Option<Command>,
}

impl Cli {
    /// Parses command lines from the binary or the command-reference checks.
    pub fn try_parse_from<I, T>(args: I) -> clap::error::Result<Self>
    where
        I: IntoIterator<Item = T>,
        T: Into<std::ffi::OsString>,
    {
        let args = args.into_iter().map(Into::into).collect::<Vec<_>>();
        Self::from_args(&args)
    }

    /// Parses the first operand of `workflow stage` as a slug, even if it names an action.
    pub fn from_args(args: &[std::ffi::OsString]) -> clap::error::Result<Self> {
        use clap::{CommandFactory, FromArgMatches};
        // An external subcommand consumes the slug and leaves its tail untouched, including
        // help flags. Clap consumes global options (and their values) before the slug itself.
        let stage = clap::Command::new("stage")
            .disable_help_subcommand(true)
            .allow_external_subcommands(true);
        let probe = Global::augment_args(clap::Command::new("noted"))
            .subcommand(clap::Command::new("workflow").subcommand(stage));
        let matches = probe.try_get_matches_from(args).ok();
        let operand = matches
            .as_ref()
            .and_then(|m| m.subcommand_matches("workflow"))
            .and_then(|m| m.subcommand_matches("stage"))
            .and_then(|m| m.subcommand());
        let Some((slug, tail)) = operand else {
            let cli = <Self as Parser>::try_parse_from(args)?;
            if let Some(Command::Board(board)) = &cli.command {
                // Clap checks conflicts at one command level. Check the board list/action
                // split and globals from different levels after parsing the entire command.
                let conflict = if board.json && board.command.is_some() {
                    Some("--json cannot be used with a board action")
                } else if cli.global.quiet && cli.global.verbose != 0 {
                    Some("--quiet cannot be used with --verbose")
                } else {
                    None
                };
                if let Some(message) = conflict {
                    return Err(
                        Self::command().error(clap::error::ErrorKind::ArgumentConflict, message)
                    );
                }
            }
            return Ok(cli);
        };
        // Feed the derived grammar an unambiguous positional; the real spelling is
        // retained below. Only the slug is replaced, never an option value or action.
        let tail_len = tail
            .get_many::<std::ffi::OsString>("")
            .map_or(0, |values| values.len());
        let mut normalized = args.to_vec();
        normalized[args.len() - tail_len - 1] = "workflow-slug".into();
        let matches = Self::command()
            .mut_subcommand("workflow", |wf| {
                wf.mut_subcommand("stage", |stage| {
                    stage.subcommand_help_heading("Stage actions")
                })
            })
            .try_get_matches_from(normalized)?;
        let mut cli = Self::from_arg_matches(&matches)?;
        if let Some(Command::Workflow(WorkflowArgs {
            command: WorkflowCommand::Stage { slug: parsed, .. },
        })) = &mut cli.command
        {
            *parsed = slug.to_owned();
        }
        Ok(cli)
    }
}

/// The global flags.
#[derive(Debug, Clone, Default, Args)]
pub struct Global {
    /// The store directory [default: $NOTED_STORE, else the nearest noted.toml upwards]
    #[arg(long, global = true, value_name = "DIR")]
    pub store: Option<PathBuf>,
    /// Print errors only
    #[arg(short, long, global = true, conflicts_with = "verbose")]
    pub quiet: bool,
    /// Print more diagnostics; repeat for still more (-vv, -vvv)
    #[arg(short, long, global = true, action = ArgAction::Count)]
    pub verbose: u8,
}

/// The commands of §6.
#[derive(Debug, Subcommand)]
pub enum Command {
    /// Create a store
    Init(InitArgs),
    /// Create a local store from a server (asks for a token)
    Clone(CloneArgs),
    /// Configure the remote of this store
    Remote(RemoteArgs),
    /// Store an API token for the remote
    Login,
    /// Pull, merge, push
    Sync(SyncArgs),
    /// Show pending local changes, parked conflicts and the last sync
    Status(StatusArgs),
    /// List, show, restore or drop parked conflicts
    Conflicts(ConflictsArgs),
    /// Open the terminal UI (the default command)
    Tui(TuiArgs),
    /// Serve the web dashboard and the sync API
    Serve(ServeArgs),
    /// Add a note or a todo
    Add(AddArgs),
    /// List the children of an item, or the root items
    Ls(ListArgs),
    /// Draw the tree below an item, or the whole tree
    Tree(ListArgs),
    /// Show one item
    Show(ShowArgs),
    /// Open an item file in $VISUAL, $EDITOR or vi
    Edit(EditArgs),
    /// Move an item to a new parent or a new place among its siblings
    Mv(MvArgs),
    /// Delete an item
    Rm(RmArgs),
    /// List todos and change their stages
    Todo(TodoArgs),
    /// Manage labels on items and in the store
    Label(LabelArgs),
    /// Show the board or arrange its cards
    Board(BoardArgs),
    /// Add a link to an item
    Link(LinkArgs),
    /// Attach a local file to an item as a resource
    Attach(AttachArgs),
    /// Remove a link or a file from an item; the file's bytes stay in the store
    Unlink(UnlinkArgs),
    /// Archive the links of an item into the store
    Archive(ArchiveArgs),
    /// Add, clone, update and inspect the git repositories of an item
    Repo(RepoArgs),
    /// List, create and edit workflows
    Workflow(WorkflowArgs),
    /// Validate the store, rebuild caches, report lost items
    Doctor(DoctorArgs),
    /// Manage the users and tokens of a server
    Server(ServerArgs),
}

/// `noted init`
#[derive(Debug, Args)]
pub struct InitArgs {
    /// The directory of the new store [default: the current directory]
    #[arg(value_name = "DIR")]
    pub dir: Option<PathBuf>,
    /// The name of the store [default: the name of the directory]
    #[arg(long, value_name = "NAME")]
    pub name: Option<String>,
}

/// `noted clone`
#[derive(Debug, Args)]
pub struct CloneArgs {
    /// The base URL of the server
    #[arg(value_name = "URL")]
    pub url: String,
    /// The directory of the new store [default: the name of the store on the server]
    #[arg(value_name = "DIR")]
    pub dir: Option<PathBuf>,
}

/// `noted remote`
#[derive(Debug, Args)]
pub struct RemoteArgs {
    /// What to do with the remote.
    #[command(subcommand)]
    pub command: RemoteCommand,
}

/// The subcommands of `noted remote`.
#[derive(Debug, Subcommand)]
pub enum RemoteCommand {
    /// Set the URL of the remote
    Set {
        /// The base URL of the server
        #[arg(value_name = "URL")]
        url: String,
    },
    /// Print the remote
    Show,
    /// Remove the remote and its token
    Remove,
}

/// `noted sync`
#[derive(Debug, Args)]
pub struct SyncArgs {
    /// Report what would happen; change nothing on either side
    #[arg(long)]
    pub dry_run: bool,
}

/// `noted status`
#[derive(Debug, Args)]
pub struct StatusArgs {
    /// Print JSON
    #[arg(long)]
    pub json: bool,
}

/// `noted conflicts`
#[derive(Debug, Args)]
pub struct ConflictsArgs {
    /// What to do; none is the same as `list`.
    #[command(subcommand)]
    pub command: Option<ConflictsCommand>,
}

/// The subcommands of `noted conflicts`.
#[derive(Debug, Subcommand)]
pub enum ConflictsCommand {
    /// List the parked conflicts (the default)
    List {
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
    /// Show both versions of a parked conflict
    Show {
        /// The id of the parked conflict
        #[arg(value_name = "ID")]
        id: String,
    },
    /// Write the parked version back as a new local edit
    Restore {
        /// The id of the parked conflict
        #[arg(value_name = "ID")]
        id: String,
    },
    /// Remove a parked conflict
    Drop {
        /// The id of the parked conflict
        #[arg(value_name = "ID")]
        id: String,
    },
}

/// `noted tui`
#[derive(Debug, Default, Args)]
pub struct TuiArgs {
    /// Draw with ASCII characters only
    #[arg(long)]
    pub ascii: bool,
}

/// `noted serve`
#[derive(Debug, Args)]
pub struct ServeArgs {
    /// The address to listen on [default: `bind` of the configuration file, else
    /// 127.0.0.1:7890]
    #[arg(long, value_name = "ADDR")]
    pub bind: Option<String>,
    /// The server configuration file [default: $NOTED_CONFIG, else
    /// .noted/server.toml in the store]
    #[arg(long, value_name = "FILE")]
    pub config: Option<PathBuf>,
    /// Accept this Host name too (reverse proxy, tunnel); may be repeated
    #[arg(long, value_name = "NAME")]
    pub allow_host: Vec<String>,
    /// Open the dashboard in the browser
    #[arg(short = 'b', long)]
    pub browser: bool,
}

/// `noted add`
#[derive(Debug, Args)]
pub struct AddArgs {
    /// The parent of the new item [default: a root item]
    #[arg(long, value_name = "REF")]
    pub parent: Option<String>,
    /// Make a todo
    #[arg(long)]
    pub todo: bool,
    /// The workflow whose stages the todo gets; implies --todo [default: `todo.default_workflow`
    /// of the store]
    #[arg(long, value_name = "SLUG")]
    pub workflow: Option<String>,
    /// Make a todo with no workflow and the one stage "Done"; implies --todo
    #[arg(long, conflicts_with = "workflow")]
    pub own_stages: bool,
    /// A label; may be repeated
    #[arg(long = "label", visible_alias = "tag", value_name = "LABEL", value_parser = label_name)]
    pub tags: Vec<String>,
    /// The title
    #[arg(value_name = "TITLE")]
    pub title: String,
}

/// `noted ls` and `noted tree`
#[derive(Debug, Args)]
pub struct ListArgs {
    /// The item to start from [default: the roots]
    #[arg(value_name = "REF")]
    pub item: Option<String>,
    /// Print JSON
    #[arg(long)]
    pub json: bool,
}

/// `noted show`
#[derive(Debug, Args)]
pub struct ShowArgs {
    /// The item
    #[arg(value_name = "REF")]
    pub item: String,
    /// Print JSON
    #[arg(long)]
    pub json: bool,
}

/// `noted edit`
#[derive(Debug, Args)]
pub struct EditArgs {
    /// The item
    #[arg(value_name = "REF")]
    pub item: String,
}

/// `noted mv`
#[derive(Debug, Args)]
pub struct MvArgs {
    /// The item to move
    #[arg(value_name = "REF")]
    pub item: String,
    /// Where it goes.
    #[command(flatten)]
    pub to: MvTarget,
}

/// The target of `noted mv`: exactly one of the four.
#[derive(Debug, Args)]
#[group(required = true, multiple = false)]
pub struct MvTarget {
    /// Make it the last child of this item
    #[arg(long, value_name = "REF")]
    pub parent: Option<String>,
    /// Make it the last root item
    #[arg(long)]
    pub root: bool,
    /// Put it directly before this item, under the same parent
    #[arg(long, value_name = "REF")]
    pub before: Option<String>,
    /// Put it directly after this item, under the same parent
    #[arg(long, value_name = "REF")]
    pub after: Option<String>,
}

/// `noted rm`
#[derive(Debug, Args)]
pub struct RmArgs {
    /// The item
    #[arg(value_name = "REF")]
    pub item: String,
    /// Delete the items below it too; without this flag an item that has children is refused
    #[arg(short = 'r', long)]
    pub recursive: bool,
}

/// `noted todo`
#[derive(Debug, Args)]
pub struct TodoArgs {
    /// What to do.
    #[command(subcommand)]
    pub command: TodoCommand,
}

/// The subcommands of `noted todo`.
#[derive(Debug, Subcommand)]
pub enum TodoCommand {
    /// List todos
    Ls {
        /// Which todos to list
        #[arg(long, value_enum, default_value_t = ViewArg::Open)]
        view: ViewArg,
        /// Only todos with this label
        #[arg(long = "label", visible_alias = "tag", value_name = "LABEL", value_parser = label_name)]
        tag: Option<String>,
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
    /// Set the status of a stage
    Set {
        /// The todo
        #[arg(value_name = "REF")]
        item: String,
        /// The stage: its id, its 1-based number or a unique prefix of its name
        #[arg(value_name = "STAGE")]
        stage: String,
        /// The new status
        #[arg(value_enum, value_name = "STATUS")]
        status: StatusArg,
    },
    /// Mark a stage done
    Tick {
        /// The todo
        #[arg(value_name = "REF")]
        item: String,
        /// The stage [default: the first unfinished stage that is not waiting]
        #[arg(value_name = "STAGE")]
        stage: Option<String>,
    },
    /// Cancel a todo
    Cancel {
        /// The todo
        #[arg(value_name = "REF")]
        item: String,
    },
    /// Reopen a cancelled todo
    Reopen {
        /// The todo
        #[arg(value_name = "REF")]
        item: String,
    },
    /// Set the prerequisites of a stage
    Needs {
        #[arg(value_name = "REF")]
        item: String,
        stage: String,
        needed: Vec<String>,
    },
    /// Edit the text of a stage
    Note {
        #[arg(value_name = "REF")]
        item: String,
        stage: String,
        text: Option<String>,
    },
    /// Change the stages of a todo
    Stage {
        /// What to do.
        #[command(subcommand)]
        command: TodoStageCommand,
    },
}

/// The subcommands of `noted todo stage`; each is one edit of the todo's own stage list.
#[derive(Debug, Subcommand)]
pub enum TodoStageCommand {
    /// Add a stage
    Add {
        /// The todo
        #[arg(value_name = "REF")]
        item: String,
        /// The name of the new stage
        #[arg(value_name = "NAME")]
        name: String,
        /// Put it after this stage: its id, its 1-based number or a unique prefix of its name
        /// [default: at the end]
        #[arg(long, value_name = "STAGE")]
        after: Option<String>,
    },
    /// Rename a stage
    Rename {
        /// The todo
        #[arg(value_name = "REF")]
        item: String,
        /// The stage: its id, its 1-based number or a unique prefix of its name
        #[arg(value_name = "STAGE")]
        stage: String,
        /// The new name
        #[arg(value_name = "NAME")]
        name: String,
    },
    /// Move a stage to another place
    Mv {
        /// The todo
        #[arg(value_name = "REF")]
        item: String,
        /// The stage: its id, its 1-based number or a unique prefix of its name
        #[arg(value_name = "STAGE")]
        stage: String,
        /// The 1-based place it takes
        #[arg(value_name = "TO")]
        to: usize,
    },
    /// Remove a stage; the last stage of a todo stays
    Rm {
        /// The todo
        #[arg(value_name = "REF")]
        item: String,
        /// The stage: its id, its 1-based number or a unique prefix of its name
        #[arg(value_name = "STAGE")]
        stage: String,
    },
}

/// The values of `noted todo ls --view`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ViewArg {
    /// Open, with a stage in progress
    Active,
    /// Open, with a blocked stage and none in progress
    Blocked,
    /// Every open todo
    Open,
    /// Done
    Done,
    /// Cancelled
    Cancelled,
    /// Every todo
    All,
}

impl From<ViewArg> for TodoView {
    fn from(view: ViewArg) -> TodoView {
        match view {
            ViewArg::Active => TodoView::Active,
            ViewArg::Blocked => TodoView::Blocked,
            ViewArg::Open => TodoView::Open,
            ViewArg::Done => TodoView::Done,
            ViewArg::Cancelled => TodoView::Cancelled,
            ViewArg::All => TodoView::All,
        }
    }
}

/// The values of `STATUS` in `noted todo set`, written as in the files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
#[value(rename_all = "snake_case")]
pub enum StatusArg {
    /// Not started
    #[value(alias = "not-started")]
    NotStarted,
    /// In progress
    #[value(alias = "in-progress")]
    InProgress,
    /// Blocked
    Blocked,
    /// Done
    Done,
    /// Skipped
    Skipped,
}

impl From<StatusArg> for StageStatus {
    fn from(status: StatusArg) -> StageStatus {
        match status {
            StatusArg::NotStarted => StageStatus::NotStarted,
            StatusArg::InProgress => StageStatus::InProgress,
            StatusArg::Blocked => StageStatus::Blocked,
            StatusArg::Done => StageStatus::Done,
            StatusArg::Skipped => StageStatus::Skipped,
        }
    }
}

fn label_name(value: &str) -> Result<String, String> {
    noted_core::item::is_tag(value)
        .then(|| value.to_owned())
        .ok_or_else(|| format!("invalid label {value:?}"))
}

/// `noted label`
#[derive(Debug, Args)]
pub struct LabelArgs {
    #[command(subcommand)]
    pub command: LabelCommand,
}

/// Operations on labels and their definitions.
#[derive(Debug, Subcommand)]
pub enum LabelCommand {
    /// List defined and carried labels
    Ls {
        #[arg(long)]
        json: bool,
    },
    /// Add labels to an item
    Add(LabelChange),
    /// Remove labels from an item
    Remove(LabelChange),
    /// Create or update a label definition
    Define {
        #[arg(value_parser = label_name)]
        name: String,
        #[arg(long, value_name = "HEX")]
        color: Option<String>,
        #[arg(long, value_name = "TEXT")]
        description: Option<String>,
    },
    /// Rename a label throughout the store
    Rename {
        #[arg(value_parser = label_name)]
        old: String,
        #[arg(value_parser = label_name)]
        new: String,
    },
    /// Delete a label throughout the store
    Delete {
        #[arg(value_parser = label_name)]
        name: String,
    },
}

/// Item and labels for an add or remove command.
#[derive(Debug, Args)]
pub struct LabelChange {
    #[arg(value_name = "REF")]
    pub item: String,
    #[arg(required = true, value_name = "LABEL", value_parser = label_name)]
    pub labels: Vec<String>,
}

/// `noted board`
#[derive(Debug, Args)]
pub struct BoardArgs {
    #[arg(long)]
    pub json: bool,
    #[command(subcommand)]
    pub command: Option<BoardCommand>,
}

/// Operations on board columns and cards.
#[derive(Debug, Subcommand)]
pub enum BoardCommand {
    /// Initialize the default board columns
    Init,
    /// List or set the board columns
    Columns {
        #[arg(value_name = "LABEL", value_parser = label_name)]
        labels: Vec<String>,
    },
    /// Move a card to a column and position
    Mv {
        #[arg(value_name = "REF")]
        item: String,
        #[arg(required_unless_present = "unsorted", conflicts_with = "unsorted", value_parser = label_name)]
        column: Option<String>,
        #[arg(long)]
        unsorted: bool,
        #[arg(long, group = "place")]
        top: bool,
        #[arg(long, group = "place", value_name = "REF")]
        before: Option<String>,
        #[arg(long, group = "place", value_name = "REF")]
        after: Option<String>,
    },
}

/// `noted link`
#[derive(Debug, Args)]
pub struct LinkArgs {
    /// The item
    #[arg(value_name = "REF")]
    pub item: String,
    /// The http or https URL
    #[arg(value_name = "URL")]
    pub url: String,
    /// A title for the link
    #[arg(long, value_name = "TEXT")]
    pub title: Option<String>,
    /// Archive the link at once
    #[arg(long)]
    pub archive: bool,
}

/// `noted attach`
#[derive(Debug, Args)]
pub struct AttachArgs {
    /// The item
    #[arg(value_name = "REF")]
    pub item: String,
    /// The file to store and attach, at most 64 MiB
    #[arg(value_name = "FILE")]
    pub file: PathBuf,
    /// A title for the resource [default: the name of the file]
    #[arg(long, value_name = "TEXT")]
    pub title: Option<String>,
}

/// `noted unlink`
#[derive(Debug, Args)]
pub struct UnlinkArgs {
    /// The item
    #[arg(value_name = "REF")]
    pub item: String,
    /// The id of the resource, as `noted show` prints it
    #[arg(value_name = "RESOURCE")]
    pub resource: String,
}

/// `noted archive`
#[derive(Debug, Args)]
pub struct ArchiveArgs {
    /// The item
    #[arg(value_name = "REF")]
    pub item: String,
    /// Archive only the link with this URL [default: every link that has no archived copy]
    #[arg(long, value_name = "URL", conflicts_with = "all")]
    pub url: Option<String>,
    /// Archive every link again, also those that have an archived copy
    #[arg(long)]
    pub all: bool,
}

/// `noted repo`
#[derive(Debug, Args)]
pub struct RepoArgs {
    /// What to do.
    #[command(subcommand)]
    pub command: RepoCommand,
}

/// The subcommands of `noted repo`.
#[derive(Debug, Subcommand)]
pub enum RepoCommand {
    /// Add a repository to an item (runs no git)
    Add {
        /// The item
        #[arg(value_name = "ITEM")]
        item: String,
        /// The address, `https://HOST/OWNER/REPO.git`, `git@HOST:OWNER/REPO.git` or `OWNER/REPO`
        /// for GitHub, with `#BRANCH` for a branch or tag; do not put a password or a token in
        /// the address
        #[arg(value_name = "ADDRESS[#BRANCH]")]
        address: String,
        /// A title for the repository
        #[arg(long, value_name = "TEXT")]
        title: Option<String>,
        /// A note about the repository
        #[arg(long, value_name = "TEXT")]
        note: Option<String>,
    },
    /// Change a repository of an item (runs no git)
    Edit {
        /// The item
        #[arg(value_name = "ITEM")]
        item: String,
        /// The id of the repository, as `noted show` prints it; left out when there is one
        #[arg(value_name = "RID")]
        rid: Option<String>,
        /// The new address; do not put a password or a token in the address
        #[arg(long, value_name = "ADDRESS")]
        address: Option<String>,
        /// The new branch or tag
        #[arg(long, value_name = "BRANCH", conflicts_with = "no_branch")]
        branch: Option<String>,
        /// Use the default branch of the repository
        #[arg(long)]
        no_branch: bool,
        /// The new title; empty removes it
        #[arg(long, value_name = "TEXT")]
        title: Option<String>,
        /// The new note; empty removes it
        #[arg(long, value_name = "TEXT")]
        note: Option<String>,
    },
    /// Clone a repository to this device, or move its clone to the pin
    Clone {
        /// The item
        #[arg(value_name = "ITEM")]
        item: String,
        /// The id of the repository; left out when there is one
        #[arg(value_name = "RID")]
        rid: Option<String>,
        /// Fetch only this many commits
        #[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..))]
        depth: Option<u32>,
        /// Stop when the clone grows past this size, as 500M or 8G (up to 64G) [default: 2G]
        #[arg(long, value_name = "SIZE", value_parser = clone_size)]
        max_size: Option<u64>,
        /// Never ask for a password or a host key
        #[arg(long, conflicts_with = "interactive")]
        batch: bool,
        /// Let git use the terminal, to ask for a password or a host key
        #[arg(long)]
        interactive: bool,
    },
    /// Pin the tip of the branch and move the clone to it when nothing is lost
    Update {
        /// The item
        #[arg(value_name = "ITEM")]
        item: String,
        /// The id of the repository; left out when there is one
        #[arg(value_name = "RID")]
        rid: Option<String>,
        /// Pin this commit (40 or 64 hex digits) instead of the tip
        #[arg(long, value_name = "COMMIT")]
        to: Option<String>,
        /// Never ask for a password or a host key
        #[arg(long, conflicts_with = "interactive")]
        batch: bool,
        /// Let git use the terminal, to ask for a password or a host key
        #[arg(long)]
        interactive: bool,
    },
    /// Show where the clone stands against the pin (never uses the network)
    Status {
        /// The item
        #[arg(value_name = "ITEM")]
        item: String,
        /// The id of the repository; left out when there is one
        #[arg(value_name = "RID")]
        rid: Option<String>,
    },
    /// Print the directory of the clone and nothing else
    Path {
        /// The item
        #[arg(value_name = "ITEM")]
        item: String,
        /// The id of the repository; left out when there is one
        #[arg(value_name = "RID")]
        rid: Option<String>,
    },
}

/// A size as `500M` or `8G` (binary units, `K`, `M` or `G`, a plain number is bytes), more than
/// 0 and at most `limits::CLONE_MAX_SIZE_CEILING`.
fn clone_size(text: &str) -> Result<u64, String> {
    use noted_core::limits::CLONE_MAX_SIZE_CEILING;
    let text = text.trim();
    let digits = text.trim_end_matches(|c: char| !c.is_ascii_digit());
    let unit = text[digits.len()..].to_ascii_uppercase();
    let factor: u64 = match unit.as_str() {
        "" | "B" => 1,
        "K" | "KB" | "KIB" => 1 << 10,
        "M" | "MB" | "MIB" => 1 << 20,
        "G" | "GB" | "GIB" => 1 << 30,
        _ => return Err("not a size; write a number and K, M or G, as 500M or 8G".into()),
    };
    let number: u64 = digits
        .parse()
        .map_err(|_| "not a size; write a number and K, M or G, as 500M or 8G".to_string())?;
    let bytes = number
        .checked_mul(factor)
        .filter(|bytes| *bytes <= CLONE_MAX_SIZE_CEILING)
        .ok_or_else(|| format!("a size limit is at most {}G", CLONE_MAX_SIZE_CEILING >> 30))?;
    if bytes == 0 {
        return Err("a size limit is more than 0; write a size as 500M or 8G".into());
    }
    Ok(bytes)
}

/// `noted workflow`
#[derive(Debug, Args)]
pub struct WorkflowArgs {
    /// What to do.
    #[command(subcommand)]
    pub command: WorkflowCommand,
}

/// The subcommands of `noted workflow`.
#[derive(Debug, Subcommand)]
pub enum WorkflowCommand {
    /// List the workflows of the store
    Ls {
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
    /// Create a workflow and open it in the editor
    New {
        /// The slug: lower-case letters, digits and hyphens
        #[arg(value_name = "SLUG")]
        slug: String,
    },
    /// Open a workflow in the editor
    Edit {
        /// The slug
        #[arg(value_name = "SLUG")]
        slug: String,
    },
    /// List a workflow's stages and prerequisites
    Stages {
        slug: String,
        #[arg(long)]
        json: bool,
    },
    /// Change the stages of a workflow
    Stage {
        slug: String,
        #[command(subcommand)]
        command: WorkflowStageCommand,
    },
}

/// Edits to a workflow stage, addressed by number, id or name prefix.
#[derive(Debug, Subcommand)]
pub enum WorkflowStageCommand {
    /// Add a stage
    Add {
        name: String,
        #[arg(long, value_name = "N")]
        after: Option<String>,
    },
    /// Rename a stage
    Rename { n: String, name: String },
    /// Edit a stage description
    Describe { n: String, text: Option<String> },
    /// Set a stage's prerequisites
    Needs { n: String, m: Vec<String> },
    /// Move a stage to another row
    Mv { n: String, to: usize },
    /// Remove a stage
    Rm { n: String },
}

/// `noted doctor`
#[derive(Debug, Args)]
pub struct DoctorArgs {
    /// Repair what can be repaired without losing anything
    #[arg(long)]
    pub fix: bool,
    /// Print JSON
    #[arg(long)]
    pub json: bool,
}

/// `noted server`
#[derive(Debug, Args)]
pub struct ServerArgs {
    /// The server configuration file [default: $NOTED_CONFIG, else
    /// .noted/server.toml in the store]
    #[arg(long, global = true, value_name = "FILE")]
    pub config: Option<PathBuf>,
    /// What to do.
    #[command(subcommand)]
    pub command: ServerCommand,
}

/// The subcommands of `noted server`.
#[derive(Debug, Subcommand)]
pub enum ServerCommand {
    /// Ask for a password and print its hash for `password_hash` in the configuration file
    HashPassword,
    /// Create or revoke the API tokens of sync clients
    Token {
        /// What to do.
        #[command(subcommand)]
        command: TokenCommand,
    },
}

/// The subcommands of `noted server token`.
#[derive(Debug, Subcommand)]
pub enum TokenCommand {
    /// Create a token, print it once and store its hash in the configuration file
    Create {
        /// A name for the token, for example the device that will use it
        #[arg(value_name = "NAME")]
        name: String,
    },
    /// Remove a token from the configuration file
    Revoke {
        /// The name of the token
        #[arg(value_name = "NAME")]
        name: String,
    },
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::*;

    fn leaves(command: &clap::Command, prefix: &str, out: &mut Vec<String>) {
        let name = format!("{prefix}{}", command.get_name());
        let mut subcommands = command.get_subcommands().peekable();
        if subcommands.peek().is_none() {
            out.push(name);
            return;
        }
        for sub in subcommands {
            leaves(sub, &format!("{name} "), out);
        }
    }

    #[test]
    fn definition_is_consistent() {
        Cli::command().debug_assert();
    }

    #[test]
    fn commands_are_those_of_the_design() {
        let mut found = Vec::new();
        leaves(&Cli::command(), "", &mut found);
        let expected = [
            "noted init",
            "noted clone",
            "noted remote set",
            "noted remote show",
            "noted remote remove",
            "noted login",
            "noted sync",
            "noted status",
            "noted conflicts list",
            "noted conflicts show",
            "noted conflicts restore",
            "noted conflicts drop",
            "noted tui",
            "noted serve",
            "noted add",
            "noted ls",
            "noted tree",
            "noted show",
            "noted edit",
            "noted mv",
            "noted rm",
            "noted todo ls",
            "noted todo set",
            "noted todo tick",
            "noted todo cancel",
            "noted todo reopen",
            "noted todo needs",
            "noted todo note",
            "noted todo stage add",
            "noted todo stage rename",
            "noted todo stage mv",
            "noted todo stage rm",
            "noted label ls",
            "noted label add",
            "noted label remove",
            "noted label define",
            "noted label rename",
            "noted label delete",
            "noted board init",
            "noted board columns",
            "noted board mv",
            "noted link",
            "noted attach",
            "noted unlink",
            "noted archive",
            "noted repo add",
            "noted repo edit",
            "noted repo clone",
            "noted repo update",
            "noted repo status",
            "noted repo path",
            "noted workflow ls",
            "noted workflow new",
            "noted workflow edit",
            "noted workflow stages",
            "noted workflow stage add",
            "noted workflow stage rename",
            "noted workflow stage describe",
            "noted workflow stage needs",
            "noted workflow stage mv",
            "noted workflow stage rm",
            "noted doctor",
            "noted server hash-password",
            "noted server token create",
            "noted server token revoke",
        ];
        assert_eq!(found, expected);
    }

    #[test]
    fn usage_of_section_6_parses() {
        for line in [
            "noted",
            "noted init",
            "noted init dir --name Work",
            "noted clone https://notes.example dir",
            "noted remote set https://notes.example",
            "noted remote show",
            "noted remote remove",
            "noted login",
            "noted sync --dry-run",
            "noted status",
            "noted conflicts",
            "noted conflicts list",
            "noted conflicts show 01J",
            "noted conflicts restore 01J",
            "noted conflicts drop 01J",
            "noted tui --ascii",
            "noted serve --bind 0.0.0.0:80 --config f.toml --allow-host a --allow-host b -b",
            "noted add --parent 01JABC --todo --workflow paper --tag a --tag b Title",
            "noted ls",
            "noted ls 01JABC --json",
            "noted tree 01JABC",
            "noted show 01JABC",
            "noted edit 01JABC",
            "noted mv 01JABC --parent 01JDEF",
            "noted mv 01JABC --root",
            "noted mv 01JABC --before 01JDEF",
            "noted mv 01JABC --after 01JDEF",
            "noted rm 01JABC -r",
            "noted todo ls --view active --tag x",
            "noted add --label a --tag b Title",
            "noted todo ls --label x --json",
            "noted label ls --json",
            "noted label add REF a b",
            "noted label define work --color #112233 --description Test",
            "noted board --json",
            "noted board columns a b",
            "noted board mv REF work --top",
            "noted board mv REF work --after OTHER",
            "noted board mv REF --unsorted --before OTHER",
            "noted todo needs REF STAGE a b",
            "noted todo note REF STAGE text",
            "noted todo stage add REF Review --after 2",
            "noted todo stage add REF Review",
            "noted todo stage rename REF 2 Review",
            "noted todo stage mv REF Review 1",
            "noted todo stage rm REF Review",
            "noted add --own-stages Title",
            "noted add --own-stages --parent 01JABC --tag a Title",
            "noted workflow stages paper --json",
            "noted workflow stage paper add Draft --after Review",
            "noted workflow stage paper describe Review text",
            "noted workflow stage paper needs Review 1 2",
            "noted todo set 01JABC 2 in_progress",
            "noted todo set 01JABC draft in-progress",
            "noted todo tick 01JABC",
            "noted todo tick 01JABC k3f9qz",
            "noted todo cancel 01JABC",
            "noted todo reopen 01JABC",
            "noted link 01JABC https://example.org --title Example --archive",
            "noted attach 01JABC slides.pptx --title Kickoff",
            "noted attach 01JABC slides.pptx",
            "noted unlink 01JABC r2k9vd",
            "noted archive 01JABC",
            "noted archive 01JABC --url https://example.org",
            "noted archive 01JABC --all",
            "noted workflow ls",
            "noted workflow new paper",
            "noted workflow edit paper",
            "noted doctor --fix",
            "noted server hash-password",
            "noted server token create laptop",
            "noted server token revoke laptop --config f.toml",
            "noted --store dir -vv ls",
            "noted ls --store dir -q",
        ] {
            if let Err(err) = Cli::try_parse_from(line.split(' ')) {
                panic!("{line}: {err}");
            }
        }
    }

    #[test]
    fn workflow_slugs_can_equal_stage_commands() {
        let actions = WorkflowStageCommand::augment_subcommands(clap::Command::new("stage"));
        for slug in actions
            .get_subcommands()
            .map(|action| action.get_name())
            .chain(["help"])
        {
            let args = [
                "noted", "--store", "example", "workflow", "stage", slug, "rename", "1", "Draft",
                "-q",
            ]
            .map(std::ffi::OsString::from);
            let cli = Cli::from_args(&args).unwrap();
            assert!(cli.global.quiet);
            assert_eq!(cli.global.store, Some(PathBuf::from("example")));
            assert!(matches!(cli.command, Some(Command::Workflow(WorkflowArgs {
                command: WorkflowCommand::Stage { slug: found, command: WorkflowStageCommand::Rename { n, name } }
            })) if found == slug && n == "1" && name == "Draft"));
        }
    }

    #[test]
    fn usage_errors_are_refused() {
        for line in [
            "noted mv 01JABC",
            "noted mv 01JABC --before 01JDEF --after 01JGHI",
            "noted mv 01JABC --parent 01JDEF --root",
            "noted archive 01JABC --all --url https://example.org",
            "noted todo set 01JABC 1 finished",
            "noted todo ls --view someday",
            "noted todo ls --label BAD",
            "noted add --label BAD Title",
            "noted add --own-stages --workflow paper Title",
            "noted todo stage",
            "noted todo stage add REF",
            "noted todo stage rename REF 2",
            "noted todo stage mv REF 1",
            "noted todo stage mv REF 1 second",
            "noted todo stage rm REF",
            "noted label add REF",
            "noted board mv REF",
            "noted board mv REF work --unsorted",
            "noted board mv REF work --top --before OTHER",
            "noted board --json init",
            "noted attach 01JABC",
            "noted unlink 01JABC",
            "noted add",
            "noted -q -v ls",
            "noted frobnicate",
        ] {
            assert!(Cli::try_parse_from(line.split(' ')).is_err(), "{line}");
        }
    }
}
