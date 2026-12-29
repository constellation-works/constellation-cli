//! The `catalog` app: the plugin catalogs this machine reads. `add`,
//! `fetch` and `remove` change which catalogs are known and what was
//! fetched; `list` and `show` report them. The catalog named `official` is
//! built in. A catalog is data: it is fetched with Git into an object store
//! under `<home>/catalogs/<name>/` and read from the objects, and nothing in
//! it is ever run.
//!
//! [`exec`] forwards to the kit's chokepoint like every app's. The flows
//! are `add.rs`, `fetch.rs`, `remove.rs` and `list.rs`; `data.rs` reads a
//! fetched catalog and `source.rs` a plugin's pinned source, which the
//! `plugin` app uses through this module's re-exports. The pure rules are `rule/`.

mod add;
pub(crate) mod data;
mod fetch;
mod list;
mod remove;
pub mod rule;
pub mod source;

use constellation_store::contract::{
    CatalogName, CatalogOrigin, Digest, ListedCatalog, PluginEntry,
};
use constellation_store::tree::Entry;
use cw_app::{App, AuditMeta, Finished, Origin};
use cw_base::Kind;
use time::OffsetDateTime;

use crate::app::Listing;
use crate::composition::{Ctx, Runtime};
use crate::host::Host;
use crate::next::{Next, Rank};

pub use data::{Contents, RejectedEntry};
pub(crate) use source::{fetch as fetch_source, staging_dir};

/// What the `catalog` app can be asked to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// Add a third-party catalog under a name of the user's choosing, and
    /// fetch it.
    Add {
        /// Its name on this machine.
        name: CatalogName,
        /// Its Git address, or an absolute path to a local repository.
        url: String,
        /// Fetch it into scratch space, report every entry it would reject
        /// and the digest each version should carry, and record nothing.
        dry_run: bool,
    },
    /// Every known catalog, or with `listed` the official catalog's
    /// directory of third-party ones.
    List {
        /// The listed directory instead.
        listed: bool,
    },
    /// One catalog in detail.
    Show {
        /// Which catalog.
        name: CatalogName,
    },
    /// Fetch one catalog again, or every known one.
    Fetch {
        /// Which catalog; every known one when `None`.
        name: Option<CatalogName>,
        /// Report what would be fetched and fetch nothing.
        dry_run: bool,
    },
    /// Forget a catalog and delete its fetched data.
    Remove {
        /// Which catalog.
        name: CatalogName,
        /// Required: its data is deleted (STD-01 R5).
        confirm: bool,
        /// Report what would be removed and change nothing.
        dry_run: bool,
    },
}

impl Command {
    /// What the audit log records. Reads and dry runs write nothing.
    pub(crate) fn audit(&self) -> Option<AuditMeta> {
        match self {
            Self::List { .. }
            | Self::Show { .. }
            | Self::Add { dry_run: true, .. }
            | Self::Fetch { dry_run: true, .. }
            | Self::Remove { dry_run: true, .. } => None,
            Self::Add { .. } => Some(AuditMeta::new("catalog add")),
            Self::Fetch { .. } => Some(AuditMeta::new("catalog fetch")),
            Self::Remove { .. } => Some(AuditMeta::new("catalog remove")),
        }
    }
}

/// What a `catalog` command produced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// What `add` did or would do.
    Added(Box<AddReport>),
    /// Every known catalog.
    Listed(Listing<Vec<CatalogStatus>>),
    /// The official catalog's directory of third-party catalogs.
    ListedDirectory(Listing<Vec<ListedRow>>),
    /// One catalog.
    Shown(Box<CatalogStatus>),
    /// What `fetch` did or would do, catalog by catalog.
    Fetched(Vec<FetchItem>),
    /// What `remove` did or would do.
    Removed(RemoveReport),
}

/// One catalog as this machine knows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogStatus {
    /// Its name.
    pub name: CatalogName,
    /// Official or third-party.
    pub origin: CatalogOrigin,
    /// Where it is fetched from.
    pub url: String,
    /// The commit last fetched.
    pub revision: Option<String>,
    /// When it was added.
    pub added_at: Option<OffsetDateTime>,
    /// When it was last fetched.
    pub fetched_at: Option<OffsetDateTime>,
    /// Whether its data can be read.
    pub state: CatalogState,
    /// What it holds, when it is fetched and readable.
    pub contents: Option<Contents>,
    /// The command that fetches it, as the user would type it.
    pub fetch_command: String,
}

impl CatalogStatus {
    /// Format only the outgoing report. Fetch and lookup need the original address.
    fn into_report(mut self) -> Self {
        self.url = rule::strip_credentials(&self.url);
        self
    }
}

/// Whether a catalog's data can be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CatalogState {
    /// Fetched and readable.
    Fetched,
    /// Never fetched.
    NotFetched,
    /// Fetched once, and its data under `catalogs/` is gone.
    Missing,
    /// Its data cannot be read.
    Unreadable(String),
}

impl CatalogState {
    /// The state's name in output.
    #[must_use]
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Fetched => "fetched",
            Self::NotFetched => "not fetched",
            Self::Missing => "missing",
            Self::Unreadable(_) => "unreadable",
        }
    }
}

/// One listed third-party catalog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListedRow {
    /// The listing.
    pub listing: ListedCatalog,
    /// The name it is added under here, when a known catalog has its address.
    pub added_as: Option<CatalogName>,
    /// The command that adds it; empty when `problem` is set.
    pub command: String,
    /// Why its address cannot be added, when it cannot: no command is
    /// suggested for it.
    pub problem: Option<String>,
}

impl ListedRow {
    /// Format only the outgoing report. Identity checks and validation need the original address.
    fn into_report(mut self) -> Self {
        self.listing.url = rule::strip_credentials(&self.listing.url);
        self
    }
}

/// What `add` did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AddReport {
    /// The name.
    pub name: CatalogName,
    /// The address.
    pub url: String,
    /// What happened.
    pub result: AddResult,
    /// What the commit fetched holds.
    pub contents: Contents,
    /// For a dry run: each version's digest as fetched from its source.
    pub digests: Vec<DigestCheck>,
}

/// What `add` did to the registry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddResult {
    /// It was fetched and recorded.
    Added,
    /// It was already added from this address.
    Unchanged,
    /// A dry run: nothing was recorded.
    Checked,
}

impl AddResult {
    /// The result's name in output.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Added => "added",
            Self::Unchanged => "unchanged",
            Self::Checked => "checked",
        }
    }
}

/// One version of an entry, fetched from its source by `add --dry-run`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DigestCheck {
    /// The entry's file.
    pub file: String,
    /// The version, as written.
    pub version: String,
    /// The digest the entry carries, when it was accepted.
    pub listed: Option<Digest>,
    /// The digest of the source's plugin root, or why it could not be had.
    pub computed: Result<Digest, String>,
}

/// One catalog of `fetch`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FetchItem {
    /// Its name.
    pub name: CatalogName,
    /// Its address.
    pub url: String,
    /// The commit before.
    pub from: Option<String>,
    /// The commit after, or that would be fetched from.
    pub to: Option<String>,
    /// What happened.
    pub result: FetchResult,
    /// What it holds now.
    pub contents: Option<Contents>,
}

/// What `fetch` did to one catalog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FetchResult {
    /// A newer commit was fetched.
    Fetched,
    /// The commit is the one already fetched.
    Unchanged,
    /// A dry run.
    WouldFetch,
}

impl FetchResult {
    /// The result's name in output.
    #[must_use]
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Fetched => "fetched",
            Self::Unchanged => "unchanged",
            Self::WouldFetch => "would fetch",
        }
    }
}

/// What `remove` did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoveReport {
    /// The name.
    pub name: CatalogName,
    /// Its address.
    pub url: String,
    /// Whether this was a dry run, which removed nothing.
    pub dry_run: bool,
}

/// Why a `catalog` command failed. `#[non_exhaustive]`: it is public
/// (STD-02 R11).
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// `official` names the built-in catalog.
    #[error(
        "the name official belongs to the built-in catalog; add this one under a name of your own"
    )]
    NameReserved,
    /// The address cannot be fetched safely.
    #[error("cannot use '{url}' as a catalog address: {reason}")]
    UrlInvalid {
        /// The address given.
        url: String,
        /// Why.
        reason: String,
    },
    /// The name is taken by a catalog from another address.
    #[error(
        "a catalog named {name} is already added from {url}; pick another name, or remove it first"
    )]
    Exists {
        /// The name.
        name: CatalogName,
        /// Its address.
        url: String,
    },
    /// The catalog changed while the operation was in progress.
    #[error("catalog {name} changed during the operation; run `{command}` and retry")]
    Changed {
        /// The catalog whose state changed.
        name: CatalogName,
        /// The recovery command for this home.
        command: String,
    },
    /// No catalog has that name.
    #[error("no catalog is named {name}; known: {}", known.join(", "))]
    Unknown {
        /// The name asked for.
        name: CatalogName,
        /// The known names.
        known: Vec<String>,
    },
    /// The catalog's data has not been fetched, or is gone.
    #[error("catalog {name} has not been fetched; run `{command}`")]
    NotFetched {
        /// The catalog.
        name: CatalogName,
        /// The command that fetches it.
        command: String,
    },
    /// The catalog's own file is missing or rejected.
    #[error("the catalog is not valid: {detail}; nothing was recorded")]
    Invalid {
        /// What is wrong.
        detail: String,
    },
    /// A fetch failed.
    #[error("cannot fetch catalog {}: {detail}", names.join(", "))]
    FetchFailed {
        /// The catalogs that failed.
        names: Vec<String>,
        /// What went wrong.
        detail: String,
    },
    /// The built-in catalog cannot be removed.
    #[error("the official catalog is built in and cannot be removed")]
    Builtin,
    /// Plugins installed from the catalog still need it.
    #[error("plugins installed from {name} need it: {}; uninstall them first", plugins.join(", "))]
    InUse {
        /// The catalog.
        name: CatalogName,
        /// Its installed plugins.
        plugins: Vec<String>,
    },
    /// The command deletes data and was not confirmed.
    #[error("{action} deletes its fetched data; pass --confirm")]
    ConfirmRequired {
        /// What was asked.
        action: String,
    },
    /// A plugin's source could not be fetched.
    #[error("cannot fetch the plugin source {source_url}: {detail}")]
    SourceFetch {
        /// The source.
        source_url: String,
        /// What Git said.
        detail: String,
    },
    /// A plugin's source holds what is never installed.
    #[error("the plugin source {source_url} is refused: {detail}")]
    SourceRefused {
        /// The source.
        source_url: String,
        /// Why.
        detail: String,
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
            Self::NameReserved => "catalog_name_reserved",
            Self::UrlInvalid { .. } => "catalog_url_invalid",
            Self::Exists { .. } => "catalog_exists",
            Self::Unknown { .. } => "catalog_unknown",
            Self::Changed { .. } => "catalog_changed",
            Self::NotFetched { .. } => "catalog_not_fetched",
            Self::Invalid { .. } => "catalog_invalid",
            Self::FetchFailed { .. } => "catalog_fetch_failed",
            Self::Builtin => "catalog_builtin",
            Self::InUse { .. } => "catalog_in_use",
            Self::ConfirmRequired { .. } => "confirm_required",
            Self::SourceFetch { .. } => "plugin_fetch_failed",
            Self::SourceRefused { .. } => "plugin_source_refused",
            Self::Failed(err) => err.code(),
        }
    }

    /// How this failure is classified.
    #[must_use]
    pub fn kind(&self) -> Kind {
        match self {
            Self::NameReserved
            | Self::Exists { .. }
            | Self::Changed { .. }
            | Self::Invalid { .. }
            | Self::Builtin
            | Self::InUse { .. }
            | Self::SourceRefused { .. } => Kind::Refused,
            Self::UrlInvalid { .. } | Self::ConfirmRequired { .. } => Kind::Usage,
            Self::Unknown { .. } | Self::NotFetched { .. } => Kind::NotFound,
            Self::FetchFailed { .. } | Self::SourceFetch { .. } => Kind::Io,
            Self::Failed(err) => err.kind(),
        }
    }
}

/// The `catalog` app's one translator into the workspace's error type
/// (STD-02 R12).
impl From<Error> for cw_base::Error {
    fn from(err: Error) -> Self {
        if let Error::Failed(inner) = err {
            return inner;
        }
        Self::new(err.kind(), err.code(), err)
    }
}

/// The `catalog` app as the kit's chokepoint sees it.
#[derive(Debug)]
pub(crate) struct CatalogApp;

impl App for CatalogApp {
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
            Command::Add { name, url, dry_run } => {
                add::add(ctx, name, &url, dry_run).map(|report| Outcome::Added(Box::new(report)))
            }
            Command::List { listed: false } => {
                let snapshot = ctx.state().store().read()?;
                let items = list::list_in(ctx.state(), &snapshot)?
                    .into_iter()
                    .map(CatalogStatus::into_report)
                    .collect();
                Ok(Outcome::Listed(Listing::from_snapshot(items, &snapshot)?))
            }
            Command::List { listed: true } => {
                let snapshot = ctx.state().store().read()?;
                let items = list::listed(ctx.state(), &snapshot)?
                    .into_iter()
                    .map(ListedRow::into_report)
                    .collect();
                Ok(Outcome::ListedDirectory(Listing::from_snapshot(
                    items, &snapshot,
                )?))
            }
            Command::Show { name } => list::show(ctx.state(), &name)
                .map(|status| Outcome::Shown(Box::new(status.into_report()))),
            Command::Fetch { name, dry_run } => {
                fetch::fetch(ctx, name.as_ref(), dry_run).map(Outcome::Fetched)
            }
            Command::Remove {
                name,
                confirm,
                dry_run,
            } => {
                if !confirm && !dry_run {
                    return Err(Error::ConfirmRequired {
                        action: format!("catalog remove {name}"),
                    });
                }
                remove::remove(ctx, &name, dry_run).map(Outcome::Removed)
            }
        }
    }

    fn target(outcome: &Outcome) -> Option<String> {
        match outcome {
            Outcome::Added(report) => Some(report.name.to_string()),
            Outcome::Removed(report) => Some(report.name.to_string()),
            Outcome::Listed(_)
            | Outcome::ListedDirectory(_)
            | Outcome::Shown(_)
            | Outcome::Fetched(_) => None,
        }
    }
}

/// Run one `catalog` command through the kit's chokepoint, for the client
/// `origin`.
pub fn exec(runtime: &Runtime, origin: &Origin, command: Command) -> Finished<Outcome> {
    cw_app::exec::<CatalogApp>(runtime, origin, command)
}

/// Every known catalog, the official one first, with what each holds when
/// it is fetched: what the `plugin` app searches.
///
/// # Errors
///
/// The registry's refusals.
pub(crate) fn known(host: &Host) -> Result<Vec<CatalogStatus>, Error> {
    list::list(host)
}

/// The entry of `plugin` in `catalog`, read from what was fetched.
///
/// # Errors
///
/// `catalog_unknown`, `catalog_not_fetched`; the registry's refusals.
pub(crate) fn fetched(host: &Host, name: &CatalogName) -> Result<CatalogStatus, Error> {
    let status = list::show(host, name)?;
    if status.contents.is_none() {
        return Err(Error::NotFetched {
            command: status.fetch_command,
            name: name.clone(),
        });
    }
    Ok(status)
}

/// The known catalogs and the steps `status` suggests for them: fetch a
/// third-party catalog whose data is gone. Reads only.
///
/// # Errors
///
/// The registry's refusals.
pub(crate) fn inspect(
    ctx: &Ctx<'_>,
    snapshot: &constellation_store::Snapshot,
) -> Result<(Vec<CatalogStatus>, Vec<Next>), Error> {
    let host = ctx.state();
    let mut catalogs = Vec::new();
    let mut next = Vec::new();
    for row in snapshot.catalogs().all()? {
        let store = rule::catalog_store(host.machine().home(), &row.name);
        let present = host.tree().entry(&store)? == Entry::Dir;
        let state = match (&row.revision, present) {
            (None, _) => CatalogState::NotFetched,
            (Some(_), true) => CatalogState::Fetched,
            (Some(_), false) => CatalogState::Missing,
        };
        let fetch = fetch_command(host, &row.name);
        let status = CatalogStatus {
            name: row.name,
            origin: row.origin,
            url: row.url,
            revision: row.revision,
            added_at: Some(row.added_at),
            fetched_at: row.fetched_at,
            state,
            contents: None,
            fetch_command: fetch,
        };
        if status.state != CatalogState::Fetched {
            next.push(Next::new(
                Rank::Catalog,
                status.fetch_command.clone(),
                format!("catalog {}'s fetched data is missing", status.name),
            ));
        }
        catalogs.push(status.into_report());
    }
    Ok((catalogs, next))
}

/// The entry named `plugin` in `contents`.
#[must_use]
pub fn entry<'a>(contents: &'a Contents, plugin: &str) -> Option<&'a PluginEntry> {
    contents
        .plugins
        .iter()
        .find(|entry| entry.name.as_str() == plugin)
}

/// The command that fetches `name`, as the user would type it.
pub(crate) fn fetch_command(host: &Host, name: &CatalogName) -> String {
    host.machine().command(&format!("catalog fetch {name}"))
}
