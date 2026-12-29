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

#[cfg(all(test, unix))]
mod tests {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;
    use std::path::PathBuf;
    use std::process::Command;
    use std::time::Duration;

    use super::orbit_command;

    #[test]
    fn shell_quote_path_preserves_non_utf8_bytes_through_sh() {
        let spellings: [Vec<u8>; 5] = [
            b"/tmp/team's registry".to_vec(),
            b"/tmp/registry-\xff".to_vec(),
            b"/tmp/caf\xc3\xa9 team's-\xff\x80 registry".to_vec(),
            b"/tmp/\xff-registry".to_vec(),
            b"/tmp/registry-\xe2\x82".to_vec(),
        ];
        for raw in spellings {
            let path = PathBuf::from(OsString::from_vec(raw.clone()));
            let cmd = orbit_command(Some(&path), "plugin add '/tmp/staged'");
            assert!(!cmd.contains('\u{fffd}'), "lossy command: {cmd}");
            let script = format!("set -- {cmd}; printf '%s\\n' \"$@\"");
            let mut command = Command::new("/bin/sh");
            command.args(["-c", &script]);
            let outcome = cw_supervise::Run::new(command, Duration::from_secs(10))
                .combined(cw_supervise::Cap::truncate(64 << 10))
                .run()
                .unwrap();
            assert!(
                matches!(outcome.end, cw_supervise::End::Exited(status) if status.success()),
                "sh failed for `{cmd}`: {:?}\n{}",
                outcome.end,
                String::from_utf8_lossy(&outcome.stdout.bytes)
            );
            let mut words: Vec<Vec<u8>> = outcome
                .stdout
                .bytes
                .split(|byte| *byte == b'\n')
                .map(<[u8]>::to_vec)
                .collect();
            assert_eq!(
                words.pop(),
                Some(Vec::new()),
                "trailing newline for `{cmd}`"
            );
            assert_eq!(
                words,
                [
                    b"orbit".to_vec(),
                    b"--root".to_vec(),
                    raw,
                    b"plugin".to_vec(),
                    b"add".to_vec(),
                    b"/tmp/staged".to_vec(),
                ],
                "argv mismatch for `{cmd}`"
            );
        }
    }
}

use constellation_store::contract::{Tool, Version};
use constellation_store::tree::Entry;
use constellation_system::{Call, Reply};
use cw_app::{App, AuditMeta, Finished, Origin};
use cw_base::Kind;
use std::path::{Component, Path, PathBuf};

use crate::app::Listing;
use crate::composition::{Ctx, Runtime};
use crate::host::{APP, Host, ORBIT_ROOT};
use crate::next::{Next, Rank, shell_quote};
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
    Listed(Listing<Vec<ToolStatus>>),
    /// One tool.
    Shown(Box<ToolStatus>),
    /// What `install` did or would do.
    Installed(Box<InstallReport>),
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

impl External {
    /// The file that removing this install has to take. For cargo it is the
    /// program in `~/.cargo/bin` even when `PATH` reaches it through a link,
    /// which alone would be left behind; else the entry `PATH` finds.
    fn installed_file(&self) -> &Path {
        match self.owner {
            Owner::Cargo => &self.resolved,
            Owner::Npm | Owner::Homebrew | Owner::Installer | Owner::Other => &self.path,
        }
    }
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
    /// The release asset's address.
    pub source_url: String,
    /// The release key that verified it.
    pub verified_by: Option<String>,
    /// The tool's own first-run command, when its setup is not done.
    pub first_run: Option<String>,
    /// What to run after an upgrade.
    pub follow_ups: Vec<String>,
    /// Leftover paths kept because ownership could not be established.
    pub kept: Vec<PathBuf>,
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
    /// Leftover paths kept because ownership could not be established.
    pub kept: Vec<PathBuf>,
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
        /// What the user has to know to run it.
        note: Option<String>,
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
    /// Unverified paths left in place, including whole versions with uncertain contents.
    pub kept: Vec<PathBuf>,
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
        "{tool} at {} was installed by {owner}{}; this CLI leaves it alone: run `{command}`{}",
        path.display(),
        version.as_ref().map(|version| format!(" (version {version})")).unwrap_or_default(),
        note.as_ref().map(|note| format!(" ({note})")).unwrap_or_default()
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
        /// What the user has to know to run it.
        note: Option<String>,
    },
    /// The managed binary no longer matches its receipt.
    #[error(
        "{tool} at {} no longer matches its receipt; after approval, run `{uninstall}`, inspect the retained version directory, then run `{install}`; if another installation remains on PATH after unlink, reinstall refuses with tool_external before resolving the version or checking that directory, so follow the tool_external remedy first; when no external installation remains, move the retained directory aside first only if the reinstall selects its version, because an install to another version directory leaves it in place",
        path.display(),
    )]
    Altered {
        /// Which tool.
        tool: Tool,
        /// The binary.
        path: PathBuf,
        /// The approved uninstall command for the selected home.
        uninstall: String,
        /// The reinstall command for the selected home.
        install: String,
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
    /// The checksum list names no digest for the release asset.
    #[error("{list} lists no checksum for {asset}; nothing was installed")]
    ChecksumMissing {
        /// The release asset.
        asset: String,
        /// The checksum list.
        list: String,
    },
    /// The asset does not match the signed checksum list.
    #[error(
        "{asset} does not match its signed checksum (expected {expected}, got {actual}); it was deleted and nothing was installed"
    )]
    ChecksumMismatch {
        /// The release asset.
        asset: String,
        /// The digest the list publishes.
        expected: String,
        /// The digest of what arrived.
        actual: String,
    },
    /// A target without sufficient ownership evidence.
    #[error("{} is occupied and was kept. Inspect it before retrying", path.display())]
    Occupied {
        /// The path left untouched.
        path: PathBuf,
    },
    /// The archive holds no binary of the tool's name.
    #[error("{archive} holds no executable {tool}; nothing was installed")]
    BinaryMissing {
        /// Which tool.
        tool: Tool,
        /// The release asset.
        archive: String,
    },
    /// The new binary would not start, or reported another version.
    #[error(
        "the new {tool} binary reported {reported}, not {expected}; nothing was installed and the version in use is unchanged"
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
            Self::Occupied { .. } => "path_occupied",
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
            | Self::Occupied { .. }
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

/// Refusals and underlying failures while resolving Orbit's scoped root.
#[derive(Debug, thiserror::Error)]
pub(crate) enum OrbitRootError {
    /// The selected root is outside the scope.
    #[error(
        "ORBIT_ROOT {} is outside the scope {}: a scoped run changes nothing outside it",
        root.display(),
        scope.display()
    )]
    OutsideScope { root: PathBuf, scope: PathBuf },
    /// The selected root itself is a link.
    #[error(
        "the Orbit root {} is a link, even if it leads inside the scope {}: \
         set ORBIT_ROOT to a real directory inside the scope, or replace the link with one",
        root.display(),
        scope.display()
    )]
    RootLinked { root: PathBuf, scope: PathBuf },
    /// A file or port refused or failed with its own code.
    #[error(transparent)]
    Failed(#[from] cw_base::Error),
}

impl From<OrbitRootError> for cw_base::Error {
    fn from(err: OrbitRootError) -> Self {
        match err {
            err @ OrbitRootError::OutsideScope { .. } => {
                Self::new(Kind::Refused, "plugin_orbit_outside_scope", err)
            }
            err @ OrbitRootError::RootLinked { .. } => {
                Self::new(Kind::Refused, "plugin_orbit_root_linked", err)
            }
            OrbitRootError::Failed(inner) => inner,
        }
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
                Ok(Outcome::Listed(Listing::from_snapshot(items, &snapshot)?))
            }
            Command::Show { tool } => {
                Ok(Outcome::Shown(Box::new(probe::probe(ctx.state(), tool)?)))
            }
            Command::Install {
                tool,
                version,
                dry_run,
            } => install::install(ctx, tool, version, mode(dry_run))
                .map(Box::new)
                .map(Outcome::Installed),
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

/// The Orbit root a call runs with: the user's own, unless the run is
/// scoped (STD-01 R28). A scoped run uses an `ORBIT_ROOT` that lies inside
/// its home, else `<home>/orbit`, and refuses one outside it. A root that is
/// itself a link is refused however it is spelled (`link`, `link/`, `link/.`),
/// whether the link leads outside the home or inside it.
pub(crate) fn orbit_root(host: &Host) -> Result<Option<PathBuf>, OrbitRootError> {
    let machine = host.machine();
    if !machine.scoped() {
        return Ok(machine.dir(&ORBIT_ROOT));
    }
    let home = machine.home();
    let root = scoped_root(host);
    let outside = || OrbitRootError::OutsideScope {
        root: root.clone(),
        scope: home.to_path_buf(),
    };
    if !root.starts_with(home)
        || root
            .components()
            .any(|part| matches!(part, Component::ParentDir))
    {
        return Err(outside());
    }
    let physical_home = physical_path(host, home)?.ok_or_else(&outside)?;
    let physical_root = physical_path(host, &root)?.ok_or_else(&outside)?;
    if !physical_root.starts_with(&physical_home) {
        return Err(outside());
    }
    // Orbit will create its root itself. Do not hand it a final symlink, even
    // one that leads to a directory inside the home.
    if matches!(
        host.tree().entry(&root)?,
        constellation_store::tree::Entry::Link { .. }
    ) {
        return Err(OrbitRootError::RootLinked {
            root: root.clone(),
            scope: home.to_path_buf(),
        });
    }
    Ok(Some(root))
}

/// The registry a scoped run gives Orbit, as spelled and unchecked: an
/// `ORBIT_ROOT` the run was given, else `<home>/orbit`. Lexical spelling
/// only: trailing separators and `.` are dropped so the link check sees the
/// same name for every spelling of one directory. For a command shown to
/// the user; a call to Orbit uses [`orbit_root`], which refuses a root that
/// leaves the scope.
pub(crate) fn scoped_root(host: &Host) -> PathBuf {
    let machine = host.machine();
    machine
        .set_dir(&ORBIT_ROOT)
        .map_or_else(|| machine.home().join("orbit"), Path::to_path_buf)
        .components()
        .collect()
}

/// The scope a printed Orbit command names, given the checked root from
/// [`orbit_root`]: that root when the run is scoped (`--root` or
/// `CONSTELLATION_ROOT`), so a remedy never lands on the user's own
/// `~/.orbit`; none when a bare `orbit` command reaches it.
pub(crate) fn orbit_scope<'a>(host: &Host, root: Option<&'a Path>) -> Option<&'a Path> {
    root.filter(|_| host.machine().scoped())
}

/// `orbit <args>` as the user would type it, naming `scope` as Orbit's
/// `--root`, shell-quoted, when there is one.
pub(crate) fn orbit_command(scope: Option<&Path>, args: &str) -> String {
    match scope {
        Some(root) => format!("orbit --root {} {args}", shell_quote_path(root)),
        None => format!("orbit {args}"),
    }
}

/// `path` as one POSIX shell word. A UTF-8 path is quoted as before; a path
/// that is not UTF-8 (a supported Unix spelling) keeps its exact bytes, so
/// `Path::display` never replaces a byte with U+FFFD in a command the user
/// is told to run (STD-05 R28).
pub(crate) fn shell_quote_path(path: &Path) -> String {
    match path.to_str() {
        Some(text) => shell_quote(text),
        None => shell_quote_non_utf8_path(path),
    }
}

/// The non-UTF-8 spelling of `path` as one shell word: each run of valid
/// UTF-8 is shell-quoted and each invalid byte is a `printf` octal escape in
/// a command substitution, so a POSIX shell reads back the exact bytes. The
/// escapes hold only digits and backslashes, and the valid runs are quoted,
/// so no byte of the path reaches the shell unquoted.
#[cfg(unix)]
fn shell_quote_non_utf8_path(path: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;

    let bytes = path.as_os_str().as_bytes();
    let mut word = String::new();
    let mut segment_start = 0;
    let mut offset = 0;
    while offset < bytes.len() {
        let Err(error) = std::str::from_utf8(&bytes[offset..]) else {
            break;
        };
        let valid_end = offset + error.valid_up_to();
        push_shell_quoted(&mut word, &bytes[segment_start..valid_end]);
        let invalid_end = valid_end + error.error_len().unwrap_or(bytes.len() - valid_end);
        word.push_str("\"$(printf '");
        for byte in &bytes[valid_end..invalid_end] {
            word.push_str(&format!("\\{byte:03o}"));
        }
        word.push_str("')\"");
        offset = invalid_end;
        segment_start = offset;
    }
    push_shell_quoted(&mut word, &bytes[segment_start..]);
    word
}

/// Off Unix there is no byte spelling to preserve here; keep the lossy
/// display, as before.
#[cfg(not(unix))]
fn shell_quote_non_utf8_path(path: &Path) -> String {
    shell_quote(&path.display().to_string())
}

/// Append the valid UTF-8 segment `valid` quoted as one shell word fragment.
fn push_shell_quoted(word: &mut String, valid: &[u8]) {
    let Ok(text) = std::str::from_utf8(valid) else {
        return;
    };
    if !text.is_empty() {
        word.push_str(&shell_quote(text));
    }
}

/// Resolve the existing ancestor and retain missing suffixes; refuse dangling links.
fn physical_path(host: &Host, path: &Path) -> Result<Option<PathBuf>, OrbitRootError> {
    let mut probe = path;
    loop {
        if let Some(resolved) = host.tree().canonical(probe)? {
            let suffix = path
                .strip_prefix(probe)
                .map_err(|_| OrbitRootError::OutsideScope {
                    root: path.to_path_buf(),
                    scope: host.machine().home().to_path_buf(),
                })?;
            return Ok(Some(resolved.join(suffix)));
        }
        if !matches!(
            host.tree().entry(probe)?,
            constellation_store::tree::Entry::Missing
        ) {
            return Ok(None);
        }
        let Some(parent) = probe.parent() else {
            return Ok(None);
        };
        probe = parent;
    }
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
        // A Hub works with Orbit alone, so the other tools can wait.
        let program = match status.tool {
            Tool::Orbit => Rank::ToolProgram,
            Tool::Canon | Tool::Scribe | Tool::Formation => Rank::OptionalTool,
        };
        let (rank, why) = match status.state {
            ToolState::Absent if status.manageable => {
                (program, format!("{} is not installed", status.tool))
            }
            ToolState::Absent => (
                program,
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

/// Pass the user's home and any explicit or validated scoped root. The
/// default config directory is a readiness probe, not an Orbit override:
/// exporting it would make Orbit look for a second store under `~/.orbit`.
pub(crate) fn orbit_env(host: &Host, mut call: Call, root: Option<&std::path::Path>) -> Call {
    let machine = host.machine();
    if let Some(home) = machine.user_home() {
        call = call.env("HOME", home.as_os_str());
    }
    let override_root = if machine.scoped() {
        root
    } else {
        machine.set_dir(&ORBIT_ROOT)
    };
    if let Some(root) = override_root {
        call = call.env(ORBIT_ROOT.name_for(APP), root.as_os_str());
    }
    call
}

/// Prefer Orbit's structured `error` message over a single diagnostic line.
///
/// Checks stdout as a JSON error object, then scans stderr for a top-level
/// JSON object on any line starting with `{` so leading or trailing plain
/// diagnostic lines do not hide the message. Falls back to the first
/// non-tracing stderr line, or `None` when the failure carried no message.
pub(crate) fn orbit_error_detail(reply: &Reply) -> Option<String> {
    json_error(&reply.stdout)
        .or_else(|| stderr_json_error(&reply.stderr))
        .or_else(|| match reply.first_error_line() {
            "" => None,
            line => Some(line.to_owned()),
        })
}

/// The message from an Orbit JSON error response, when present.
fn json_error(bytes: &[u8]) -> Option<String> {
    error_field(&serde_json::from_slice::<serde_json::Value>(bytes).ok()?)
}

/// The `error` string from a top-level JSON object, when present.
fn error_field(value: &serde_json::Value) -> Option<String> {
    value
        .get("error")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
}

/// Extract the top-level `error` string from a JSON object in stderr,
/// ignoring plain diagnostic lines before or after the object.
fn stderr_json_error(stderr: &str) -> Option<String> {
    let mut offset = 0;
    let mut parsed_until = 0;
    for line in stderr.split_inclusive('\n') {
        let line_start = offset;
        offset += line.len();
        if line_start < parsed_until {
            continue;
        }
        let start = line_start + (line.len() - line.trim_start().len());
        if !stderr[start..].starts_with('{') {
            continue;
        }
        let mut values =
            serde_json::Deserializer::from_str(&stderr[start..]).into_iter::<serde_json::Value>();
        if let Some(Ok(value)) = values.next() {
            parsed_until = start + values.byte_offset();
            if let Some(message) = error_field(&value) {
                return Some(message);
            }
        }
    }
    None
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

/// Where a confirmed uninstall records the version it is removing. It sits
/// beside the tool directory, so removing the tree never removes it.
fn uninstall_marker_path(host: &Host, tool: Tool) -> PathBuf {
    host.machine()
        .tools_dir()
        .join(format!(".{}.uninstalling", tool.name()))
}

/// Ensure `path` is a real directory or missing, refusing links, files, and
/// special files without following symlinks.
pub(super) fn ensure_real_dir_or_missing(host: &Host, path: &Path) -> Result<(), Error> {
    if !matches!(host.tree().entry(path)?, Entry::Dir | Entry::Missing) {
        return Err(Error::Occupied {
            path: path.to_path_buf(),
        });
    }
    Ok(())
}

/// Ensure `<home>/completions` and each `<home>/completions/<shell>` directory
/// are real directories or missing, without following symlinks.
pub(super) fn ensure_completions_dirs(host: &Host, completions_dir: &Path) -> Result<(), Error> {
    ensure_real_dir_or_missing(host, completions_dir)?;
    for shell in crate::app::home::Shell::ALL {
        ensure_real_dir_or_missing(host, &completions_dir.join(shell.name()))?;
    }
    Ok(())
}

/// Ensure `<home>/tools`, `<home>/bin`, `<home>/completions`, and each
/// `<home>/completions/<shell>` directory are real directories or missing,
/// without following symlinks.
pub(super) fn ensure_managed_dirs(host: &Host) -> Result<(), Error> {
    let machine = host.machine();
    ensure_real_dir_or_missing(host, &machine.tools_dir())?;
    ensure_real_dir_or_missing(host, &machine.bin_dir())?;
    ensure_completions_dirs(host, &machine.completions_dir())
}

/// Remove any leftover uninstall marker file.
///
/// Called before unpacking a version's tree (so a marker from a finished
/// uninstall never reaches a tree the install is about to write), and again
/// after the managed link is published and on the already-current path,
/// before recording, pruning, or writing completions.
fn clear_uninstall_marker(host: &Host, tool: Tool) -> Result<(), Error> {
    ensure_real_dir_or_missing(host, &host.machine().tools_dir())?;
    let marker = uninstall_marker_path(host, tool);
    if matches!(host.tree().entry(&marker)?, Entry::File { .. }) {
        host.tree().remove_file(&marker)?;
    }
    Ok(())
}
