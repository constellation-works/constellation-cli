//! The `tool` app: the four tools on this machine. `list` and `show`
//! report them; `install`, `upgrade` and `uninstall` manage the ones this
//! CLI supports, under the home directory, and never touch an
//! external install.
//!
//! [`exec`] forwards to the kit's chokepoint like every app's. The flows
//! are `probe.rs` (what is on the machine), `install.rs`, `upgrade.rs` and
//! `uninstall.rs`; the pure rules (each tool's recipe, owners, versions)
//! are `rule/`.

mod install;
mod probe;
pub mod rule;
mod uninstall;
mod upgrade;

use constellation_store::contract::{Tool, Version};
use constellation_system::Call;
use cw_app::{App, AuditMeta, Finished, Origin};
use cw_base::Kind;
use std::path::PathBuf;

use crate::composition::{Ctx, Runtime};
use crate::host::{APP, Host, ORBIT_ROOT};
use crate::next::{Next, Rank};
use install::Mode;
use rule::Owner;

pub use upgrade::Target;

/// What the `tool` app can be asked to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// Every tool, as found on this machine.
    List,
    /// One tool in detail.
    Show {
        /// Which tool.
        tool: Tool,
    },
    /// Install a tool's signed release under the home directory.
    Install {
        /// Which tool.
        tool: Tool,
        /// The version; the latest release when `None`.
        version: Option<Version>,
        /// Report the steps and write nothing.
        dry_run: bool,
    },
    /// Move a managed tool, or every one, to its latest release.
    Upgrade {
        /// One tool, or `--all`.
        target: Target,
        /// For `--all`: apply the plan instead of printing it.
        confirm: bool,
        /// Report the steps and write nothing.
        dry_run: bool,
    },
    /// Take off a tool this CLI installed.
    Uninstall {
        /// Which tool.
        tool: Tool,
        /// Required: the command removes files (STD-01 R5).
        confirm: bool,
        /// Report the steps and write nothing.
        dry_run: bool,
    },
}

impl Command {
    /// What the audit log records. Reads, dry runs and an unconfirmed
    /// `upgrade --all` write nothing, so they record nothing.
    pub(crate) fn audit(&self) -> Option<AuditMeta> {
        match self {
            Self::List | Self::Show { .. } => None,
            Self::Install { dry_run: true, .. }
            | Self::Upgrade { dry_run: true, .. }
            | Self::Uninstall { dry_run: true, .. }
            | Self::Upgrade {
                target: Target::All,
                confirm: false,
                ..
            } => None,
            Self::Install { .. } => Some(AuditMeta::new("tool install")),
            Self::Upgrade { .. } => Some(AuditMeta::new("tool upgrade")),
            Self::Uninstall { .. } => Some(AuditMeta::new("tool uninstall")),
        }
    }
}

/// What a `tool` command produced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Every tool.
    Listed(crate::app::Listing<Vec<ToolStatus>>),
    /// One tool.
    Shown(Box<ToolStatus>),
    /// What `install` did or would do.
    Installed(InstallReport),
    /// What `upgrade` did or would do.
    Upgraded(UpgradeReport),
    /// What `uninstall` did or would do.
    Uninstalled(UninstallReport),
}

/// One tool as found on this machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolStatus {
    /// Which tool.
    pub tool: Tool,
    /// Absent, installed or ready.
    pub state: ToolState,
    /// The version the program that runs reports.
    pub version: Option<Version>,
    /// Where the program that runs came from.
    pub source: Option<Source>,
    /// `signature` when the program that runs is a managed install whose
    /// receipt matches.
    pub verified: Option<String>,
    /// The program that runs: the first on `PATH`, else `<home>/bin/<tool>`.
    pub path: Option<PathBuf>,
    /// Why a program that was found does not count as installed.
    pub problem: Option<String>,
    /// The install this CLI made, when `bin/<tool>` points at one.
    pub managed: Option<Managed>,
    /// Every program on `PATH` this CLI did not install, in `PATH` order.
    pub externals: Vec<External>,
    /// Whether this CLI installs it yet.
    pub manageable: bool,
    /// The tool's own home directory, which this CLI never writes.
    pub data_dir: Option<PathBuf>,
    /// The one command that moves it on.
    pub next: Option<String>,
}

/// How far a tool is set up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolState {
    /// No program found, or none that runs.
    Absent,
    /// The program runs: `--version` exits 0.
    Installed,
    /// The tool's own first-run setup is done.
    Ready,
}

impl ToolState {
    /// The state's name in output.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Absent => "absent",
            Self::Installed => "installed",
            Self::Ready => "ready",
        }
    }
}

/// Where a program came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// This CLI installed it, and its receipt matches.
    Managed,
    /// This CLI installed it, and it no longer matches its receipt.
    ManagedAltered,
    /// Something else installed it.
    External(Owner),
}

impl Source {
    /// The source's name in output: `managed`, `managed, altered` or
    /// `external (<owner>)`.
    #[must_use]
    pub fn label(self) -> String {
        match self {
            Self::Managed => String::from("managed"),
            Self::ManagedAltered => String::from("managed, altered"),
            Self::External(owner) => format!("external ({})", owner.as_str()),
        }
    }
}

/// An install this CLI made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Managed {
    /// The version `bin/<tool>` points at.
    pub version: Version,
    /// The binary.
    pub path: PathBuf,
    /// Whether the binary no longer matches its receipt.
    pub altered: bool,
    /// The release key its receipt names, when the receipt matches.
    pub verified_by: Option<String>,
    /// The version kept for a rollback, from the registry.
    pub previous_version: Option<Version>,
    /// Whether it is the program that runs.
    pub runs: bool,
}

/// A program on `PATH` this CLI did not install.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct External {
    /// Where `PATH` finds it.
    pub path: PathBuf,
    /// The file it resolves to.
    pub resolved: PathBuf,
    /// Who installed it, from the resolved path.
    pub owner: Owner,
    /// Whether it is the program that runs.
    pub runs: bool,
}

/// What `install` did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstallReport {
    /// Which tool.
    pub tool: Tool,
    /// The version now linked, or that would be.
    pub version: Version,
    /// The version linked before, kept for a rollback.
    pub previous: Option<Version>,
    /// What happened.
    pub result: InstallResult,
    /// The binary.
    pub path: PathBuf,
    /// The archive's address.
    pub source_url: String,
    /// The release key that verified it.
    pub verified_by: Option<String>,
    /// The tool's own first-run command, when its setup is not done.
    pub first_run: Option<String>,
    /// What to run after an upgrade.
    pub follow_ups: Vec<String>,
    /// Whether shell completion scripts were written or skipped.
    pub completions: Option<CompletionsResult>,
}

/// What installing shell completion scripts for a tool did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CompletionsResult {
    /// Zsh, bash and fish completion scripts were written under `completions/`.
    Installed,
    /// This tool version has no `completions` command, so scripts were skipped.
    Skipped {
        /// Why generating completions was skipped.
        reason: String,
    },
}

/// What `install` did to the link.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstallResult {
    /// The version was already linked.
    Unchanged,
    /// It was downloaded, verified and linked.
    Installed,
    /// A kept version was checked against its receipt and linked again.
    Relinked,
    /// A dry run: it would download, verify and link.
    WouldInstall,
    /// A dry run: it would link a kept version again.
    WouldRelink,
}

impl InstallResult {
    /// The result's name in output.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unchanged => "unchanged",
            Self::Installed => "installed",
            Self::Relinked => "relinked",
            Self::WouldInstall => "would install",
            Self::WouldRelink => "would relink",
        }
    }
}

/// What `upgrade` did, tool by tool.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpgradeReport {
    /// Whether anything was applied; `false` for a plan.
    pub applied: bool,
    /// One item per tool considered.
    pub items: Vec<UpgradeItem>,
}

/// One tool of an upgrade.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpgradeItem {
    /// Which tool.
    pub tool: Tool,
    /// The version before.
    pub from: Option<String>,
    /// The version after, when it changes.
    pub to: Option<String>,
    /// What happened to it.
    pub action: UpgradeAction,
    /// What to run after it, which the CLI never runs.
    pub follow_ups: Vec<String>,
    /// Whether shell completion scripts were written or skipped.
    pub completions: Option<CompletionsResult>,
}

/// What happened to one tool of an upgrade.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpgradeAction {
    /// Already at the latest release.
    Unchanged,
    /// Upgraded.
    Upgraded,
    /// It would be upgraded.
    WouldUpgrade,
    /// Already at the latest release, but confirming would rewrite its
    /// completion scripts.
    WouldReconcileCompletions,
    /// An external install, left to its owner.
    SkippedExternal {
        /// Its owner.
        owner: &'static str,
        /// The owner's own upgrade command.
        command: String,
    },
    /// Not installed.
    SkippedAbsent,
}

impl UpgradeAction {
    /// The action's name in output.
    #[must_use]
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Unchanged => "unchanged",
            Self::Upgraded => "upgraded",
            Self::WouldUpgrade => "would upgrade",
            Self::WouldReconcileCompletions => "would reconcile completions",
            Self::SkippedExternal { .. } => "skipped: external",
            Self::SkippedAbsent => "skipped: absent",
        }
    }
}

/// What `uninstall` did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UninstallReport {
    /// Which tool.
    pub tool: Tool,
    /// The version removed, or that would be.
    pub version: Option<String>,
    /// Whether a managed install was (or, in a dry run, would be)
    /// removed; `false` when there was none.
    pub removed: bool,
    /// Whether this was a dry run, which removed nothing.
    pub dry_run: bool,
    /// The tool's own data, which is never deleted; `None` when it does
    /// not exist.
    pub data_dir: Option<PathBuf>,
}

/// Why a `tool` command failed. `#[non_exhaustive]`: it is public
/// (STD-02 R11).
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// This CLI does not install the tool yet.
    #[error("{tool} is not yet manageable by this CLI; install it with `{command}`")]
    NotManageable {
        /// Which tool.
        tool: Tool,
        /// Its own install command.
        command: String,
    },
    /// No release of the tool is built for this platform.
    #[error("{tool} publishes no release for this platform")]
    NoRelease {
        /// Which tool.
        tool: Tool,
    },
    /// Another channel installed the tool; this CLI never touches it.
    #[error(
        "{tool} at {} was installed by {owner}{}; this CLI leaves it alone: run `{command}`",
        path.display(),
        version.as_ref().map(|version| format!(" (version {version})")).unwrap_or_default()
    )]
    External {
        /// Which tool.
        tool: Tool,
        /// Where it is.
        path: PathBuf,
        /// The version it reports.
        version: Option<String>,
        /// Who installed it.
        owner: &'static str,
        /// The owner's own command for what was asked.
        command: String,
    },
    /// The managed binary no longer matches its receipt.
    #[error(
        "{tool} at {} no longer matches its receipt; uninstall it, then install it again",
        path.display()
    )]
    Altered {
        /// Which tool.
        tool: Tool,
        /// The binary.
        path: PathBuf,
    },
    /// The tool is not installed by this CLI.
    #[error("{tool} is not installed by this CLI")]
    NotInstalled {
        /// Which tool.
        tool: Tool,
    },
    /// Another installed tool needs this one.
    #[error("{by} needs {tool}; uninstall {by} first")]
    Needed {
        /// The tool asked about.
        tool: Tool,
        /// The installed tool that needs it.
        by: Tool,
    },
    /// The command removes files and was not confirmed.
    #[error("{action} removes files; pass --confirm")]
    ConfirmRequired {
        /// What was asked.
        action: String,
    },
    /// The latest release could not be found.
    #[error("cannot find {tool}'s latest release: {detail}")]
    ReleaseUnresolved {
        /// Which tool.
        tool: Tool,
        /// What went wrong.
        detail: String,
    },
    /// A download failed.
    #[error("cannot download {url}: {detail}")]
    Download {
        /// The address.
        url: String,
        /// What `curl` said.
        detail: String,
    },
    /// The checksum list names no digest for the archive.
    #[error("{list} lists no checksum for {asset}; nothing was installed")]
    ChecksumMissing {
        /// The archive.
        asset: String,
        /// The checksum list.
        list: String,
    },
    /// The archive does not match the signed checksum list.
    #[error(
        "{asset} does not match its signed checksum (expected {expected}, got {actual}); it was deleted and nothing was installed"
    )]
    ChecksumMismatch {
        /// The archive.
        asset: String,
        /// The digest the list publishes.
        expected: String,
        /// The digest of what arrived.
        actual: String,
    },
    /// The archive holds no binary of the tool's name.
    #[error("{archive} holds no executable {tool}; nothing was installed")]
    BinaryMissing {
        /// Which tool.
        tool: Tool,
        /// The archive.
        archive: String,
    },
    /// The new binary would not start, or reported another version.
    #[error(
        "the new {tool} binary reported {reported}, not {expected}; it was left unlinked and the version in use is unchanged"
    )]
    VersionMismatch {
        /// Which tool.
        tool: Tool,
        /// The version asked for.
        expected: String,
        /// What it reported, or why it did not.
        reported: String,
    },
    /// The registry, a file or a port refused or failed, with its own code.
    #[error(transparent)]
    Failed(#[from] cw_base::Error),
}

impl Error {
    /// A stable `snake_case` code for this failure (STD-01 R19).
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotManageable { .. } => "tool_not_manageable",
            Self::NoRelease { .. } => "platform_unsupported",
            Self::External { .. } => "tool_external",
            Self::Altered { .. } => "tool_altered",
            Self::NotInstalled { .. } => "tool_not_installed",
            Self::Needed { .. } => "tool_needed",
            Self::ConfirmRequired { .. } => "confirm_required",
            Self::ReleaseUnresolved { .. } => "release_unresolved",
            Self::Download { .. } => "download_failed",
            Self::ChecksumMissing { .. } => "checksum_missing",
            Self::ChecksumMismatch { .. } => "checksum_mismatch",
            Self::BinaryMissing { .. } => "archive_without_binary",
            Self::VersionMismatch { .. } => "version_mismatch",
            Self::Failed(err) => err.code(),
        }
    }

    /// How this failure is classified.
    #[must_use]
    pub fn kind(&self) -> Kind {
        match self {
            Self::NotManageable { .. }
            | Self::External { .. }
            | Self::Altered { .. }
            | Self::Needed { .. }
            | Self::ChecksumMissing { .. }
            | Self::ChecksumMismatch { .. }
            | Self::BinaryMissing { .. }
            | Self::VersionMismatch { .. } => Kind::Refused,
            Self::NoRelease { .. } => Kind::Config,
            Self::NotInstalled { .. } => Kind::NotFound,
            Self::ConfirmRequired { .. } => Kind::Usage,
            Self::ReleaseUnresolved { .. } | Self::Download { .. } => Kind::Io,
            Self::Failed(err) => err.kind(),
        }
    }
}

/// The `tool` app's one translator into the workspace's error type
/// (STD-02 R12).
impl From<Error> for cw_base::Error {
    fn from(err: Error) -> Self {
        if let Error::Failed(inner) = err {
            return inner;
        }
        Self::new(err.kind(), err.code(), err)
    }
}

/// The `tool` app as the kit's chokepoint sees it.
#[derive(Debug)]
pub(crate) struct ToolApp;

impl App for ToolApp {
    type State = Host;
    type Command = Command;
    type Outcome = Outcome;
    type Error = Error;

    fn audit(command: &Command) -> Option<AuditMeta> {
        command.audit()
    }

    /// Dispatch only: the error translation is the chokepoint's.
    fn run(ctx: &Ctx<'_>, command: Command) -> Result<Outcome, Error> {
        let mode = |dry_run: bool| if dry_run { Mode::Plan } else { Mode::Apply };
        match command {
            Command::List => {
                let snapshot = ctx.state().store().read()?;
                let items = list_in(ctx.state(), &snapshot)?;
                Ok(Outcome::Listed(crate::app::Listing::from_snapshot(
                    items, &snapshot,
                )?))
            }
            Command::Show { tool } => {
                Ok(Outcome::Shown(Box::new(probe::probe(ctx.state(), tool)?)))
            }
            Command::Install {
                tool,
                version,
                dry_run,
            } => install::install(ctx, tool, version, mode(dry_run)).map(Outcome::Installed),
            Command::Upgrade {
                target,
                confirm,
                dry_run,
            } => upgrade::upgrade(ctx, target, confirm, mode(dry_run)).map(Outcome::Upgraded),
            Command::Uninstall {
                tool,
                confirm,
                dry_run,
            } => {
                if !confirm && !dry_run {
                    return Err(Error::ConfirmRequired {
                        action: format!("tool uninstall {tool}"),
                    });
                }
                uninstall::uninstall(ctx, tool, mode(dry_run)).map(Outcome::Uninstalled)
            }
        }
    }

    fn target(outcome: &Outcome) -> Option<String> {
        match outcome {
            Outcome::Installed(report) => Some(report.tool.to_string()),
            Outcome::Uninstalled(report) => Some(report.tool.to_string()),
            Outcome::Listed(_) | Outcome::Shown(_) | Outcome::Upgraded(_) => None,
        }
    }
}

/// Run one `tool` command through the kit's chokepoint, for the client
/// `origin`.
pub fn exec(runtime: &Runtime, origin: &Origin, command: Command) -> Finished<Outcome> {
    cw_app::exec::<ToolApp>(runtime, origin, command)
}

/// One tool as found on this machine, for another app: the `plugin` app
/// reads Orbit's version and program from it, the `hub` app whether a tool
/// is installed. Runs only `<tool> --version`.
///
/// # Errors
///
/// The registry's and the file tree's refusals.
pub(crate) fn status(host: &Host, tool: Tool) -> Result<ToolStatus, Error> {
    probe::probe(host, tool)
}

/// Every tool as found on this machine, and the steps `status` suggests for
/// them.
pub(crate) fn status_in(
    host: &Host,
    tool: Tool,
    snapshot: &constellation_store::Snapshot,
) -> Result<ToolStatus, Error> {
    probe::probe_in(host, tool, snapshot)
}

/// Probe Orbit with a scope-checked registry directory.
pub(crate) fn orbit_status_in(
    host: &Host,
    snapshot: &constellation_store::Snapshot,
    root: Option<&std::path::Path>,
) -> Result<ToolStatus, Error> {
    probe::probe_in_with_dir(host, Tool::Orbit, snapshot, root)
}

/// Inspect tools in a shared registry snapshot.
pub(crate) fn inspect(
    ctx: &Ctx<'_>,
    snapshot: &constellation_store::Snapshot,
) -> Result<(Vec<ToolStatus>, Vec<Next>), Error> {
    let tools = list_in(ctx.state(), snapshot)?;
    let mut next = Vec::new();
    for status in &tools {
        let Some(command) = &status.next else {
            continue;
        };
        let (rank, why) = match status.state {
            ToolState::Absent if status.manageable => (
                Rank::ToolProgram,
                format!("{} is not installed", status.tool),
            ),
            ToolState::Absent => (
                Rank::ToolProgram,
                format!(
                    "{} is not installed, and not yet manageable by this CLI",
                    status.tool
                ),
            ),
            ToolState::Installed | ToolState::Ready => (
                Rank::ToolSetup,
                format!("{} is installed but its own setup has not run", status.tool),
            ),
        };
        next.push(Next::new(rank, command.clone(), why));
    }
    Ok((tools, next))
}

/// `call` with the user's home and Orbit's root, which Orbit reads its own
/// state from: every call to Orbit's own commands carries them.
pub(crate) fn orbit_env(host: &Host, mut call: Call, root: Option<&std::path::Path>) -> Call {
    let machine = host.machine();
    if let Some(home) = machine.user_home() {
        call = call.env("HOME", home.as_os_str());
    }
    if let Some(root) = root {
        call = call.env(ORBIT_ROOT.name_for(APP), root.as_os_str());
    }
    call
}

/// Every tool, in order.
fn list_in(
    host: &Host,
    snapshot: &constellation_store::Snapshot,
) -> Result<Vec<ToolStatus>, Error> {
    Tool::ALL
        .into_iter()
        .map(|tool| probe::probe_in(host, tool, snapshot))
        .collect()
}

// Plans are read-only; applying a change owns the tool until completion.
fn mutation_guard(
    ctx: &Ctx<'_>,
    tool: Tool,
    mode: Mode,
) -> Result<Option<constellation_store::ToolGuard>, Error> {
    if mode == Mode::Apply {
        Ok(Some(ctx.state().store().tool_guard(tool)?))
    } else {
        Ok(None)
    }
}
