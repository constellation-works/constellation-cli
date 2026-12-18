//! The `plugin` app: find a plugin in the known catalogs, read what it is
//! and what it asks for, and hand its verified bytes to the tool it extends.
//! `search`, `show` and `list` read; `show --source` fetches the pinned
//! source into `staging/` and reads its manifest as a file; `install`,
//! `upgrade` and `uninstall` change what the tool holds. Nothing here
//! enables a plugin or grants it anything: that is the tool's own step.
//!
//! [`exec`] forwards to the kit's chokepoint like every app's. The flows
//! are `find.rs` (search and show), `install.rs` (install and upgrade, the
//! six steps), `uninstall.rs` and `list.rs`; `orbit.rs` asks Orbit. The pure
//! rules are `rule/`.

mod find;
mod install;
mod list;
mod orbit;
pub mod rule;
mod uninstall;

use constellation_store::contract::{
    CatalogName, CatalogOrigin, Digest, EntryVersion, PluginEntry, PluginInstall, PluginName,
    PluginRef, Tool, Version,
};
use cw_app::{App, AuditMeta, Finished, Origin};
use cw_base::Kind;
use std::path::PathBuf;

use crate::app::catalog;
use crate::composition::{Ctx, Runtime};
use crate::host::Host;
use crate::next::Next;

pub use orbit::HeldPlugin;
pub use rule::{Compatibility, Difference};

/// What the `plugin` app can be asked to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// The plugins of every fetched catalog, or one catalog's, whose name,
    /// namespace or summary holds `query`.
    Search {
        /// Words to look for; every plugin when `None`.
        query: Option<String>,
        /// Only this catalog.
        catalog: Option<CatalogName>,
    },
    /// One plugin as its catalog describes it.
    Show {
        /// Which plugin.
        plugin: PluginRef,
        /// Which version; the newest that suits this machine by default.
        version: Option<Version>,
        /// Fetch the pinned source into `staging/`, compute its digest and
        /// compare its manifest with the entry.
        source: bool,
    },
    /// Hand a plugin's verified bytes to its tool.
    Install(Change),
    /// Hand a newer version of an installed plugin to its tool.
    Upgrade(Change),
    /// Remove a plugin with its tool's own removal, and forget it.
    Uninstall {
        /// Which plugin.
        plugin: PluginRef,
        /// Required: the tool deletes the plugin (STD-01 R5).
        confirm: bool,
        /// Report what would be removed and change nothing.
        dry_run: bool,
    },
    /// Every plugin this CLI installed, and every one the tool holds.
    List,
}

impl Command {
    /// What the audit log records. Reads and plans write nothing.
    pub(crate) fn audit(&self) -> Option<AuditMeta> {
        match self {
            Self::Search { .. }
            | Self::Show { .. }
            | Self::List
            | Self::Install(Change { confirm: false, .. })
            | Self::Upgrade(Change { confirm: false, .. })
            | Self::Uninstall { dry_run: true, .. } => None,
            Self::Install(_) => Some(AuditMeta::new("plugin install")),
            Self::Upgrade(_) => Some(AuditMeta::new("plugin upgrade")),
            Self::Uninstall { .. } => Some(AuditMeta::new("plugin uninstall")),
        }
    }
}

/// What `install` and `upgrade` are given.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    /// Which plugin.
    pub plugin: PluginRef,
    /// Which version; the newest that suits this machine by default.
    pub version: Option<Version>,
    /// The digest the user inspected; required with `confirm`.
    pub digest: Option<Digest>,
    /// Do it; without it the record and the steps are reported.
    pub confirm: bool,
}

/// What a `plugin` command produced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// What `search` found.
    Found(SearchReport),
    /// One plugin in detail.
    Shown(Box<Detail>),
    /// What `install` or `upgrade` did or would do.
    Changed(Box<ChangeReport>),
    /// What `uninstall` did or would do.
    Uninstalled(UninstallReport),
    /// Every plugin installed.
    Listed(crate::app::Listing<ListReport>),
}

/// What `search` found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchReport {
    /// The matching plugins: the official catalog's first.
    pub results: Vec<SearchRow>,
    /// The catalogs that could not be searched, and the command that
    /// fetches each.
    pub unsearched: Vec<Unsearched>,
}

/// One plugin found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchRow {
    /// Its full name.
    pub plugin: PluginRef,
    /// Its catalog's origin.
    pub origin: CatalogOrigin,
    /// The tool it extends.
    pub tool: Tool,
    /// The version `install` would choose.
    pub version: Version,
    /// Whether that version suits this machine; `None` when the tool is
    /// absent.
    pub compatible: Option<bool>,
    /// What it does.
    pub summary: String,
}

/// A catalog `search` could not read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unsearched {
    /// The catalog.
    pub catalog: CatalogName,
    /// Why.
    pub reason: String,
    /// The command that fetches it.
    pub command: String,
}

/// One plugin as its catalog describes it, and what this machine has.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Detail {
    /// Its full name.
    pub plugin: PluginRef,
    /// Its catalog's origin.
    pub origin: CatalogOrigin,
    /// Its catalog's address.
    pub catalog_url: String,
    /// The catalog commit it was read from.
    pub catalog_revision: String,
    /// The entry.
    pub entry: PluginEntry,
    /// The version meant.
    pub version: EntryVersion,
    /// The tool's installed version; `None` when it is absent.
    pub tool_version: Option<Version>,
    /// Whether the version suits this machine.
    pub compatibility: Compatibility,
    /// Who holds its namespace on this machine.
    pub namespace: NamespaceState,
    /// What it requests, one phrase each.
    pub requested: Vec<String>,
    /// What this CLI recorded installing, when it did.
    pub installed: Option<PluginInstall>,
    /// The command that installs this version, or upgrades to it for an
    /// upgrade plan.
    pub install_command: String,
    /// What the user does after installing.
    pub then: String,
    /// With `--source`: what the pinned source holds.
    pub source: Option<SourceCheck>,
}

/// Who holds a namespace in the tool.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NamespaceState {
    /// No plugin has it.
    Free,
    /// This plugin, installed by this CLI.
    Installed,
    /// Another plugin: another catalog's, or one installed outside this CLI.
    Taken {
        /// Who: a full name, or the source the tool recorded.
        by: String,
    },
    /// The tool is absent, so nothing can be said.
    Unknown,
}

impl NamespaceState {
    /// The state's name in output.
    #[must_use]
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Free => "free",
            Self::Installed => "installed",
            Self::Taken { .. } => "taken",
            Self::Unknown => "unknown",
        }
    }
}

/// What `show --source` found at the pinned commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceCheck {
    /// Where the plugin root was written.
    pub staged: PathBuf,
    /// Its tree digest.
    pub digest: Digest,
    /// Whether it equals the entry's.
    pub matches: bool,
    /// Every field on which the manifest and the entry disagree.
    pub differences: Vec<Difference>,
    /// Every permission the manifest requests that the entry left out.
    pub unlisted: Vec<String>,
    /// Why the manifest could not be read, when it could not.
    pub manifest_problem: Option<String>,
    /// The tool's command that shows the effective sandbox without
    /// starting the plugin.
    pub validate_command: String,
}

/// What `install` or `upgrade` did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangeReport {
    /// The plugin, as `show` reports it.
    pub detail: Detail,
    /// What happened.
    pub result: ChangeResult,
    /// The steps, in order.
    pub steps: Vec<String>,
    /// The version installed before an upgrade.
    pub from: Option<Version>,
    /// What the user does next.
    pub next: String,
}

/// What `install` or `upgrade` did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeResult {
    /// Nothing: `--confirm` was not given.
    Planned,
    /// The tool installed it.
    Installed,
    /// The tool upgraded it.
    Upgraded,
    /// It was installed at this version and digest already.
    Unchanged,
    /// The tool held it from an interrupted install, and the record was
    /// written.
    Recorded,
}

impl ChangeResult {
    /// The result's name in output.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Planned => "planned",
            Self::Installed => "installed",
            Self::Upgraded => "upgraded",
            Self::Unchanged => "unchanged",
            Self::Recorded => "recorded",
        }
    }
}

/// What `uninstall` did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UninstallReport {
    /// The plugin.
    pub plugin: PluginRef,
    /// Its namespace, when it was recorded.
    pub namespace: Option<PluginName>,
    /// Its version, when it was recorded.
    pub version: Option<Version>,
    /// Whether the tool removed it (or would, for a dry run).
    pub removed_from_tool: bool,
    /// Whether the record was removed (or would be).
    pub removed: bool,
    /// Whether this was a dry run.
    pub dry_run: bool,
}

/// Every plugin installed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListReport {
    /// The plugins this CLI installed.
    pub installed: Vec<ListRow>,
    /// The plugins the tool holds that this CLI did not install.
    pub outside: Vec<HeldPlugin>,
    /// Whether the tool could be asked.
    pub tool_present: bool,
}

/// One plugin this CLI installed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListRow {
    /// The record.
    pub install: PluginInstall,
    /// What the tool holds under its namespace: `None` when it holds
    /// nothing there, or the tool is absent.
    pub held: Option<HeldPlugin>,
}

/// What `status` reports about plugins.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginsStatus {
    /// The catalogs added or fetched; their contents are not read.
    pub catalogs: Vec<catalog::CatalogStatus>,
    /// The plugins this CLI installed.
    pub installed: Vec<PluginInstall>,
}

/// Why a `plugin` command failed. `#[non_exhaustive]`: it is public
/// (STD-02 R11).
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The catalog has no such plugin.
    #[error("catalog {catalog} has no plugin named {plugin}")]
    Unknown {
        /// The catalog.
        catalog: CatalogName,
        /// The name asked for.
        plugin: PluginName,
    },
    /// The catalog's entry for the plugin was rejected.
    #[error("catalog {catalog}'s entry for {plugin} is rejected: {reason}")]
    EntryRejected {
        /// The catalog.
        catalog: CatalogName,
        /// The plugin.
        plugin: PluginName,
        /// Why.
        reason: String,
    },
    /// The entry does not offer that version.
    #[error("{plugin} has no version {version}; offered: {}", offered.join(", "))]
    VersionUnknown {
        /// The plugin.
        plugin: String,
        /// The version asked for.
        version: String,
        /// What the entry offers.
        offered: Vec<String>,
    },
    /// `--confirm` without `--digest`.
    #[error("installing needs the digest you inspected; run `{command}` and pass its --digest")]
    DigestRequired {
        /// The command that shows it.
        command: String,
    },
    /// The entry's digest is not the one the user inspected.
    #[error(
        "{plugin} now lists digest {listed}, not {given}; the catalog changed since you looked, so inspect it again"
    )]
    DigestChanged {
        /// The plugin and version, as `<catalog>/<plugin> <version>`.
        plugin: String,
        /// The digest given.
        given: Digest,
        /// The digest the entry lists.
        listed: Digest,
    },
    /// The fetched source differs from the entry: nothing reached the tool.
    #[error(
        "{plugin} fetched with digest {fetched}, not the listed {listed}; the fetch was deleted and nothing was installed"
    )]
    DigestMismatch {
        /// The plugin and version, as `<catalog>/<plugin> <version>`.
        plugin: String,
        /// The digest listed.
        listed: Digest,
        /// The digest fetched.
        fetched: Digest,
    },
    /// The plugin needs a build step, which is not supported.
    #[error("{plugin} needs a build step, which this CLI does not install")]
    NeedsBuild {
        /// The plugin and version, as `<catalog>/<plugin> <version>`.
        plugin: String,
    },
    /// The version does not suit this machine.
    #[error("{plugin} does not suit this machine: {}", reasons.join("; "))]
    Incompatible {
        /// The plugin and version, as `<catalog>/<plugin> <version>`.
        plugin: String,
        /// Why.
        reasons: Vec<String>,
    },
    /// The tool the plugin extends is not installed.
    #[error("{tool} is not installed; run `{command}` first")]
    ToolAbsent {
        /// The tool.
        tool: Tool,
        /// The command that installs it.
        command: String,
    },
    /// Another plugin holds the namespace in the tool.
    #[error("{tool} already has a plugin under the namespace {namespace}, from {by}")]
    NamespaceTaken {
        /// The tool.
        tool: Tool,
        /// The namespace.
        namespace: PluginName,
        /// Who holds it.
        by: String,
    },
    /// The plugin is installed already; `upgrade` changes its version.
    #[error("{plugin} is installed; run `{command}` to change it")]
    Installed {
        /// The plugin, at the version installed.
        plugin: String,
        /// The upgrade command.
        command: String,
    },
    /// `upgrade` of a plugin this CLI did not install.
    #[error("{plugin} is not installed by this CLI; run `{command}`")]
    NotInstalled {
        /// The plugin.
        plugin: String,
        /// The install command.
        command: String,
    },
    /// The command deletes a plugin and was not confirmed.
    #[error("{action} removes the plugin from {tool}; pass --confirm")]
    ConfirmRequired {
        /// What was asked.
        action: String,
        /// The tool.
        tool: Tool,
    },
    /// A scoped run was given an Orbit root outside its scope.
    #[error(
        "ORBIT_ROOT {} is outside the scope {}: a scoped run changes nothing outside it",
        root.display(),
        scope.display()
    )]
    OrbitOutsideScope {
        /// The Orbit root named.
        root: PathBuf,
        /// The scoped home.
        scope: PathBuf,
    },
    /// A scoped run was given an Orbit root that is a link, though to a place
    /// inside its scope.
    #[error(
        "the Orbit root {} is a link, even if it leads inside the scope {}: \
         set ORBIT_ROOT to a real directory inside the scope, or replace the link with one",
        root.display(),
        scope.display()
    )]
    OrbitRootLinked {
        /// The Orbit root named, without a trailing separator.
        root: PathBuf,
        /// The scoped home.
        scope: PathBuf,
    },
    /// Orbit has not been initialized.
    #[error("Orbit is not ready; run `{init}` first")]
    OrbitNotReady {
        /// The initialization command.
        init: String,
    },
    /// The tool refused or failed.
    #[error("`{command}` failed: {detail}")]
    OrbitFailed {
        /// The command run.
        command: String,
        /// What it said.
        detail: String,
    },
    /// The registry, a file or a port refused or failed, with its own code.
    #[error(transparent)]
    Failed(#[from] cw_base::Error),
    /// A catalog refused or failed, with its own code.
    #[error(transparent)]
    Catalog(#[from] catalog::Error),
}

impl Error {
    /// A stable `snake_case` code for this failure (STD-01 R19).
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::Unknown { .. } => "plugin_unknown",
            Self::EntryRejected { .. } => "plugin_entry_rejected",
            Self::VersionUnknown { .. } => "plugin_version_unknown",
            Self::DigestRequired { .. } => "digest_required",
            Self::DigestChanged { .. } => "plugin_digest_changed",
            Self::DigestMismatch { .. } => "plugin_digest_mismatch",
            Self::NeedsBuild { .. } => "plugin_needs_build",
            Self::Incompatible { .. } => "plugin_incompatible",
            Self::ToolAbsent { .. } => "plugin_tool_absent",
            Self::NamespaceTaken { .. } => "plugin_namespace_taken",
            Self::Installed { .. } => "plugin_installed",
            Self::NotInstalled { .. } => "plugin_not_installed",
            Self::ConfirmRequired { .. } => "confirm_required",
            Self::OrbitOutsideScope { .. } => "plugin_orbit_outside_scope",
            Self::OrbitRootLinked { .. } => "plugin_orbit_root_linked",
            Self::OrbitNotReady { .. } => "orbit_not_ready",
            Self::OrbitFailed { .. } => "orbit_failed",
            Self::Failed(err) => err.code(),
            Self::Catalog(err) => err.code(),
        }
    }

    /// How this failure is classified.
    #[must_use]
    pub fn kind(&self) -> Kind {
        match self {
            Self::Unknown { .. } | Self::VersionUnknown { .. } | Self::NotInstalled { .. } => {
                Kind::NotFound
            }
            Self::DigestRequired { .. } | Self::ConfirmRequired { .. } => Kind::Usage,
            Self::EntryRejected { .. }
            | Self::DigestChanged { .. }
            | Self::DigestMismatch { .. }
            | Self::NeedsBuild { .. }
            | Self::Incompatible { .. }
            | Self::ToolAbsent { .. }
            | Self::NamespaceTaken { .. }
            | Self::OrbitOutsideScope { .. }
            | Self::OrbitRootLinked { .. }
            | Self::OrbitNotReady { .. }
            | Self::Installed { .. } => Kind::Refused,
            Self::OrbitFailed { .. } => Kind::Io,
            Self::Failed(err) => err.kind(),
            Self::Catalog(err) => err.kind(),
        }
    }
}

impl From<crate::app::tool::OrbitRootError> for Error {
    fn from(err: crate::app::tool::OrbitRootError) -> Self {
        match err {
            crate::app::tool::OrbitRootError::OutsideScope { root, scope } => {
                Self::OrbitOutsideScope { root, scope }
            }
            crate::app::tool::OrbitRootError::RootLinked { root, scope } => {
                Self::OrbitRootLinked { root, scope }
            }
            crate::app::tool::OrbitRootError::Failed(err) => Self::Failed(err),
        }
    }
}

/// The `plugin` app's one translator into the workspace's error type
/// (STD-02 R12).
impl From<Error> for cw_base::Error {
    fn from(err: Error) -> Self {
        if let Error::Failed(inner) = err {
            return inner;
        }
        if let Error::Catalog(inner) = err {
            return inner.into();
        }
        Self::new(err.kind(), err.code(), err)
    }
}

/// The `plugin` app as the kit's chokepoint sees it.
#[derive(Debug)]
pub(crate) struct PluginApp;

impl App for PluginApp {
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
            Command::Search { query, catalog } => {
                find::search(ctx.state(), query.as_deref(), catalog.as_ref()).map(Outcome::Found)
            }
            Command::Show {
                plugin,
                version,
                source,
            } => find::show(ctx.state(), &plugin, version.as_ref(), source)
                .map(|detail| Outcome::Shown(Box::new(detail))),
            Command::Install(change) => {
                install::install(ctx, &change).map(|report| Outcome::Changed(Box::new(report)))
            }
            Command::Upgrade(change) => {
                install::upgrade(ctx, &change).map(|report| Outcome::Changed(Box::new(report)))
            }
            Command::Uninstall {
                plugin,
                confirm,
                dry_run,
            } => {
                if !confirm && !dry_run {
                    return Err(Error::ConfirmRequired {
                        action: format!("plugin uninstall {plugin}"),
                        tool: Tool::Orbit,
                    });
                }
                uninstall::uninstall(ctx, &plugin, dry_run).map(Outcome::Uninstalled)
            }
            Command::List => {
                let snapshot = ctx.state().store().read()?;
                let items = list::list(ctx.state(), &snapshot)?;
                Ok(Outcome::Listed(crate::app::Listing::from_snapshot(
                    items, &snapshot,
                )?))
            }
        }
    }

    fn target(outcome: &Outcome) -> Option<String> {
        match outcome {
            Outcome::Changed(report) => Some(report.detail.plugin.to_string()),
            Outcome::Uninstalled(report) => Some(report.plugin.to_string()),
            Outcome::Found(_) | Outcome::Shown(_) | Outcome::Listed(_) => None,
        }
    }
}

/// Run one `plugin` command through the kit's chokepoint, for the client
/// `origin`.
pub fn exec(runtime: &Runtime, origin: &Origin, command: Command) -> Finished<Outcome> {
    cw_app::exec::<PluginApp>(runtime, origin, command)
}

/// The known catalogs, the plugins this CLI installed, and the steps
/// `status` suggests: fetch a third-party catalog whose data is gone. Reads
/// only; Orbit is not asked.
///
/// # Errors
///
/// The registry's refusals.
pub(crate) fn inspect(
    ctx: &Ctx<'_>,
    snapshot: &constellation_store::Snapshot,
) -> Result<(PluginsStatus, Vec<Next>), Error> {
    let (catalogs, next) = catalog::inspect(ctx, snapshot)?;
    let installed = snapshot.plugin_installs().all()?;
    Ok((
        PluginsStatus {
            catalogs,
            installed,
        },
        next,
    ))
}
