//! The `home` app: the home directory, created by `init` and inspected by
//! `status`.
//!
//! [`exec`] forwards to the kit's chokepoint like every app's. The flows
//! are `init.rs` (create or complete the home directory) and `inspect.rs`
//! (what `status` reports about it, and the steps it suggests). The guide
//! skill's files are compiled in (`skill.rs`).

mod init;
mod inspect;
pub mod skill;

use cw_app::{App, AuditMeta, Finished, Origin};
use cw_base::Kind;
use std::path::{Path, PathBuf};

use crate::composition::{Ctx, Runtime};
use crate::host::Host;
use crate::next::{render_path_command, shell_quote_path};

pub(crate) use inspect::inspect;

/// What the `home` app can be asked to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// Create the home directory, or finish what an earlier run left
    /// undone: the registry, the directories, `config.toml`, the guide
    /// skill and its links.
    Init {
        /// Link the guide skill into this folder, as well as or instead of
        /// each provider's.
        skill_dir: Option<PathBuf>,
        /// Report the steps and write nothing.
        dry_run: bool,
        /// Completion scripts for this CLI itself, written under
        /// `completions/`.
        completions: Vec<CompletionScript>,
    },
}

impl Command {
    /// What the audit log records: `init`, unless it is a dry run, which
    /// writes nothing.
    pub(crate) fn audit(&self) -> Option<AuditMeta> {
        match self {
            Self::Init { dry_run: true, .. } => None,
            Self::Init { dry_run: false, .. } => Some(AuditMeta::new("init")),
        }
    }
}

/// A shell whose completion scripts are managed under `<home>/completions/`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shell {
    /// Zsh (`completions/zsh/_<program>`).
    Zsh,
    /// Bash (`completions/bash/<program>.bash`).
    Bash,
    /// Fish (`completions/fish/<program>.fish`).
    Fish,
}

impl Shell {
    /// Every supported shell, in the order scripts are generated.
    pub const ALL: [Self; 3] = [Self::Zsh, Self::Bash, Self::Fish];

    /// The shell name passed to `completions <shell>` and used as the
    /// subdirectory under `completions/`.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Zsh => "zsh",
            Self::Bash => "bash",
            Self::Fish => "fish",
        }
    }

    /// The file name for `program`'s completion script in this shell's
    /// folder.
    #[must_use]
    pub fn file_name(self, program: &str) -> String {
        match self {
            Self::Zsh => format!("_{program}"),
            Self::Bash => format!("{program}.bash"),
            Self::Fish => format!("{program}.fish"),
        }
    }

    /// Where `program`'s completion script lives under `completions_dir`.
    #[must_use]
    pub fn script_path(self, completions_dir: &Path, program: &str) -> PathBuf {
        completions_dir
            .join(self.name())
            .join(self.file_name(program))
    }
}

/// One generated completion script for this CLI, to write under
/// `<home>/completions/`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompletionScript {
    /// Target shell.
    pub shell: Shell,
    /// Script contents as printed by `completions <shell>`.
    pub script: Vec<u8>,
}

/// What a `home` command produced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// `init` ran, or planned its steps.
    Initialized(InitReport),
}

/// What `init` did, step by step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InitReport {
    /// The home directory.
    pub home: PathBuf,
    /// Whether this was a dry run: each step says what it would do.
    pub dry_run: bool,
    /// Every step, in order.
    pub steps: Vec<Step>,
    /// The shell line that adds `<home>/bin` to `PATH`. `init` never edits a
    /// shell profile.
    pub path_line: String,
    /// Whether `<home>/bin` is on `PATH` already.
    pub bin_on_path: bool,
}

/// One step of `init`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    /// What it is about: `registry`, `directory`, `config`, `skill`, `link`,
    /// `completions`.
    pub what: &'static str,
    /// The path it acted on.
    pub path: PathBuf,
    /// What it did, or would do.
    pub result: StepResult,
    /// Why, when the result needs a reason, or where a replaced guide
    /// file's previous bytes are saved.
    pub detail: Option<String>,
}

/// What one step did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepResult {
    /// It made what was missing.
    Created,
    /// What was there already matched.
    Unchanged,
    /// It replaced what differed.
    Replaced,
    /// It brought the registry to this build's format.
    Migrated,
    /// Something else was there, and it was left alone.
    Kept,
    /// It did not apply to this run.
    Skipped,
}

impl StepResult {
    /// The result's name in output.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Unchanged => "unchanged",
            Self::Replaced => "replaced",
            Self::Migrated => "migrated",
            Self::Kept => "kept",
            Self::Skipped => "skipped",
        }
    }
}

/// The home directory as `status` reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HomeStatus {
    /// The home directory.
    pub path: PathBuf,
    /// Whether it is set up.
    pub state: HomeState,
    /// Whether `<home>/bin` is on `PATH`.
    pub bin_on_path: bool,
    /// What `init` would still do, one line each.
    pub missing: Vec<String>,
}

/// How far the home directory is set up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HomeState {
    /// There is no registry yet.
    Absent,
    /// The registry exists, and something `init` makes is missing or stale.
    Incomplete,
    /// Everything `init` makes is there and current.
    Ready,
}

impl HomeState {
    /// The state's name in output.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Absent => "absent",
            Self::Incomplete => "incomplete",
            Self::Ready => "ready",
        }
    }
}

/// Why a `home` command failed. `#[non_exhaustive]`: it is public
/// (STD-02 R11).
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The registry, a file or a port refused or failed, with its own code.
    #[error(transparent)]
    Failed(#[from] cw_base::Error),
}

impl Error {
    /// A stable `snake_case` code for this failure (STD-01 R19).
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::Failed(err) => err.code(),
        }
    }

    /// How this failure is classified.
    #[must_use]
    pub fn kind(&self) -> Kind {
        match self {
            Self::Failed(err) => err.kind(),
        }
    }
}

/// The `home` app's one translator into the workspace's error type
/// (STD-02 R12).
impl From<Error> for cw_base::Error {
    fn from(err: Error) -> Self {
        match err {
            Error::Failed(inner) => inner,
        }
    }
}

/// The `home` app as the kit's chokepoint sees it.
#[derive(Debug)]
pub(crate) struct HomeApp;

impl App for HomeApp {
    type State = Host;
    type Command = Command;
    type Outcome = Outcome;
    type Error = Error;

    fn audit(command: &Command) -> Option<AuditMeta> {
        command.audit()
    }

    /// Dispatch only: the error translation is the chokepoint's.
    fn run(ctx: &Ctx<'_>, command: Command) -> Result<Outcome, Error> {
        match command {
            Command::Init {
                skill_dir,
                dry_run,
                completions,
            } => init::init(ctx, skill_dir.as_deref(), &completions, dry_run)
                .map(Outcome::Initialized),
        }
    }

    fn target(_outcome: &Outcome) -> Option<String> {
        None
    }
}

/// Run one `home` command through the kit's chokepoint, for the client
/// `origin`.
pub fn exec(runtime: &Runtime, origin: &Origin, command: Command) -> Finished<Outcome> {
    cw_app::exec::<HomeApp>(runtime, origin, command)
}

/// The line that adds `<home>/bin` to `PATH`. The folder is quoted for a
/// POSIX shell, so it stays literal; `$PATH` is still expanded without a
/// trailing separator when empty or unset (STD-05 R28). A folder that
/// contains the platform `PATH` separator cannot be placed in `PATH` and
/// fails before exporting.
fn path_line(host: &Host) -> String {
    let bin_dir = host.machine().bin_dir();
    if std::env::join_paths([&bin_dir]).is_err() {
        return render_path_command(Err(&bin_dir));
    }
    render_path_command(
        shell_quote_path(&bin_dir).map(|bin| format!("export PATH={bin}${{PATH:+\":$PATH\"}}")),
    )
}

/// Whether `<home>/bin` is on `PATH`.
fn bin_on_path(host: &Host) -> bool {
    let bin = host.machine().bin_dir();
    host.machine().search_path().contains(&bin)
}

/// The user's choices in `config.toml`, or the defaults when there is none:
/// what new workspaces get unless a flag says otherwise.
///
/// # Errors
///
/// `config_invalid` when the file is there and is not a config.
pub(crate) fn config(host: &Host) -> Result<constellation_store::contract::Config, cw_base::Error> {
    let path = host
        .machine()
        .home()
        .join(constellation_store::config::CONFIG_FILE);
    match host.tree().read_file(&path, inspect::CONFIG_LIMIT)? {
        Some(text) => constellation_store::config::parse_config(&path, &text),
        None => Ok(constellation_store::contract::Config::default()),
    }
}
