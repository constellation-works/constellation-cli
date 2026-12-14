//! The `catalog` payloads and their human views: the list as a table, one
//! catalog and each write's report as lined-up text.

use constellation_core::app::catalog::{
    AddReport, CatalogState, CatalogStatus, Contents, DigestCheck, FetchItem, FetchResult,
    ListedRow, RejectedEntry, RemoveReport,
};
use cw_cli::{Cell, Column, Role, Table};
use serde::Serialize;

use crate::output::text::{aligned, field, optional, or_dash, timestamp};

/// One catalog as a list row, in `catalog list`, `catalog show` and
/// `status`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct CatalogRowPayload {
    /// Its name.
    pub(crate) name: String,
    /// `official` or `third-party`.
    pub(crate) origin: &'static str,
    /// Where it is fetched from.
    pub(crate) url: String,
    /// `fetched`, `not fetched`, `missing` or `unreadable`.
    pub(crate) state: &'static str,
    /// The commit last fetched.
    pub(crate) revision: Option<String>,
    /// When it was last fetched, RFC 3339.
    pub(crate) fetched_at: Option<String>,
    /// How many plugins it offers, when it was read.
    pub(crate) plugins: Option<usize>,
    /// How many of its entries were rejected, when it was read.
    pub(crate) rejected: Option<usize>,
    /// Why its data cannot be read.
    pub(crate) problem: Option<String>,
}

impl From<&CatalogStatus> for CatalogRowPayload {
    fn from(status: &CatalogStatus) -> Self {
        Self {
            name: status.name.to_string(),
            origin: status.origin.as_str(),
            url: status.url.clone(),
            state: status.state.as_str(),
            revision: status.revision.clone(),
            fetched_at: status.fetched_at.map(timestamp),
            plugins: status
                .contents
                .as_ref()
                .map(|contents| contents.plugins.len()),
            rejected: status
                .contents
                .as_ref()
                .map(|contents| contents.rejected.len()),
            problem: match &status.state {
                CatalogState::Unreadable(problem) => Some(problem.clone()),
                CatalogState::Fetched | CatalogState::NotFetched | CatalogState::Missing => None,
            },
        }
    }
}

/// One catalog in full, for `catalog show`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct CatalogDetailPayload {
    /// The list row's fields.
    #[serde(flatten)]
    pub(crate) row: CatalogRowPayload,
    /// Who publishes it, as its `catalog.toml` says.
    pub(crate) owner: Option<String>,
    /// How to reach them.
    pub(crate) contact: Option<String>,
    /// When it was added, RFC 3339.
    pub(crate) added_at: Option<String>,
    /// What it offers.
    pub(crate) entries: Vec<EntryPayload>,
    /// What it holds that was rejected.
    pub(crate) rejections: Vec<RejectedPayload>,
    /// The command that fetches it again.
    pub(crate) fetch: String,
}

impl From<&CatalogStatus> for CatalogDetailPayload {
    fn from(status: &CatalogStatus) -> Self {
        let contents = status.contents.as_ref();
        Self {
            row: CatalogRowPayload::from(status),
            owner: contents.map(|contents| contents.file.owner.clone()),
            contact: contents.map(|contents| contents.file.contact.clone()),
            added_at: status.added_at.map(timestamp),
            entries: contents.map(entries).unwrap_or_default(),
            rejections: contents.map(rejections).unwrap_or_default(),
            fetch: status.fetch_command.clone(),
        }
    }
}

/// One plugin a catalog offers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct EntryPayload {
    /// Its name in the catalog.
    pub(crate) name: String,
    /// The tool it extends.
    pub(crate) tool: &'static str,
    /// Every version offered, newest first.
    pub(crate) versions: Vec<String>,
    /// What it does.
    pub(crate) summary: String,
}

/// A rejected file of a catalog.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct RejectedPayload {
    /// Its path in the catalog.
    pub(crate) file: String,
    /// Why.
    pub(crate) reason: String,
}

impl From<&RejectedEntry> for RejectedPayload {
    fn from(rejected: &RejectedEntry) -> Self {
        Self {
            file: rejected.file.clone(),
            reason: rejected.reason.clone(),
        }
    }
}

/// What `catalog add` did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct CatalogAddPayload {
    /// Its name here.
    pub(crate) name: String,
    /// Its address.
    pub(crate) url: String,
    /// `added`, `unchanged` or `checked` (a dry run).
    pub(crate) result: &'static str,
    /// The commit fetched.
    pub(crate) revision: String,
    /// Who publishes it.
    pub(crate) owner: String,
    /// What it offers.
    pub(crate) entries: Vec<EntryPayload>,
    /// What it holds that was rejected.
    pub(crate) rejections: Vec<RejectedPayload>,
    /// For a dry run: each version's digest, fetched from its source.
    pub(crate) digests: Vec<DigestPayload>,
}

impl From<&AddReport> for CatalogAddPayload {
    fn from(report: &AddReport) -> Self {
        Self {
            name: report.name.to_string(),
            url: report.url.clone(),
            result: report.result.as_str(),
            revision: report.contents.revision.clone(),
            owner: report.contents.file.owner.clone(),
            entries: entries(&report.contents),
            rejections: rejections(&report.contents),
            digests: report.digests.iter().map(DigestPayload::from).collect(),
        }
    }
}

/// One version's digest, as `catalog add --dry-run` computed it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct DigestPayload {
    /// The entry's file.
    pub(crate) file: String,
    /// The version.
    pub(crate) version: String,
    /// The digest the entry carries, when it was accepted.
    pub(crate) listed: Option<String>,
    /// The digest the entry should carry, when the source could be read.
    pub(crate) computed: Option<String>,
    /// Whether the two agree; `null` when either is missing.
    pub(crate) matches: Option<bool>,
    /// Why the source could not be read.
    pub(crate) problem: Option<String>,
}

impl From<&DigestCheck> for DigestPayload {
    fn from(check: &DigestCheck) -> Self {
        let computed = check.computed.as_ref().ok();
        Self {
            file: check.file.clone(),
            version: check.version.clone(),
            listed: check.listed.as_ref().map(ToString::to_string),
            computed: computed.map(ToString::to_string),
            matches: check
                .listed
                .as_ref()
                .zip(computed)
                .map(|(listed, computed)| listed == computed),
            problem: check.computed.as_ref().err().cloned(),
        }
    }
}

/// One catalog in the official catalog's listed directory.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct ListedPayload {
    /// The name its listing suggests.
    pub(crate) name: String,
    /// Who publishes it.
    pub(crate) owner: String,
    /// Its address.
    pub(crate) url: String,
    /// The name it is added under here, when it is.
    pub(crate) added_as: Option<String>,
    /// The command that adds it; empty when `problem` is given.
    pub(crate) command: String,
    /// Why its address cannot be added, when it cannot.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) problem: Option<String>,
}

impl From<&ListedRow> for ListedPayload {
    fn from(row: &ListedRow) -> Self {
        Self {
            name: row.listing.name.to_string(),
            owner: row.listing.owner.clone(),
            url: row.listing.url.clone(),
            added_as: row.added_as.as_ref().map(ToString::to_string),
            command: row.command.clone(),
            problem: row.problem.clone(),
        }
    }
}

/// What `catalog fetch` did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct CatalogFetchPayload {
    /// One item per catalog.
    pub(crate) catalogs: Vec<FetchItemPayload>,
}

impl From<&[FetchItem]> for CatalogFetchPayload {
    fn from(items: &[FetchItem]) -> Self {
        Self {
            catalogs: items.iter().map(FetchItemPayload::from).collect(),
        }
    }
}

/// One catalog of `catalog fetch`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct FetchItemPayload {
    /// Its name.
    pub(crate) name: String,
    /// Its address.
    pub(crate) url: String,
    /// The commit before.
    pub(crate) from: Option<String>,
    /// The commit after.
    pub(crate) to: Option<String>,
    /// `fetched`, `unchanged`, `would fetch` or `failed`.
    pub(crate) result: &'static str,
    /// How many plugins it offers now.
    pub(crate) plugins: Option<usize>,
    /// How many of its entries were rejected.
    pub(crate) rejected: Option<usize>,
}

impl From<&FetchItem> for FetchItemPayload {
    fn from(item: &FetchItem) -> Self {
        Self {
            name: item.name.to_string(),
            url: item.url.clone(),
            from: item.from.clone(),
            to: item.to.clone(),
            result: item.result.as_str(),
            plugins: item
                .contents
                .as_ref()
                .map(|contents| contents.plugins.len()),
            rejected: item
                .contents
                .as_ref()
                .map(|contents| contents.rejected.len()),
        }
    }
}

/// What `catalog remove` did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct CatalogRemovePayload {
    /// Its name.
    pub(crate) name: String,
    /// Its address.
    pub(crate) url: String,
    /// Whether it was removed; `false` for a dry run.
    pub(crate) removed: bool,
    /// Whether this was a dry run.
    pub(crate) dry_run: bool,
}

impl From<&RemoveReport> for CatalogRemovePayload {
    fn from(report: &RemoveReport) -> Self {
        Self {
            name: report.name.to_string(),
            url: report.url.clone(),
            removed: !report.dry_run,
            dry_run: report.dry_run,
        }
    }
}

/// The catalogs as `CATALOG  ORIGIN  STATE  PLUGINS  REVISION  URL`.
pub(super) fn list_table(catalogs: &[CatalogRowPayload]) -> Table {
    let mut table = Table::new([
        Column::new("CATALOG"),
        Column::new("ORIGIN"),
        Column::new("STATE"),
        Column::new("PLUGINS"),
        Column::new("REVISION"),
        Column::new("URL"),
    ]);
    for catalog in catalogs {
        let state = match catalog.state {
            "fetched" => Role::Ok,
            "not fetched" => Role::Muted,
            _ => Role::Warn,
        };
        table = table.row([
            Cell::new(&catalog.name),
            Cell::new(catalog.origin),
            Cell::new(catalog.state).role(state),
            optional(catalog.plugins.map(|count| count.to_string()).as_deref()),
            optional(catalog.revision.as_deref().map(short)),
            Cell::new(&catalog.url),
        ]);
    }
    table
}

/// The listed directory as `NAME  OWNER  ADDED  URL`.
pub(super) fn listed_table(rows: &[ListedPayload]) -> Table {
    let mut table = Table::new([
        Column::new("NAME"),
        Column::new("OWNER"),
        Column::new("ADDED AS"),
        Column::new("URL"),
    ]);
    for row in rows {
        table = table.row([
            Cell::new(&row.name),
            Cell::new(&row.owner),
            optional(row.added_as.as_deref()),
            Cell::new(&row.url),
        ]);
    }
    table
}

/// One catalog, a field per line, then its plugins and rejections.
pub(super) fn detail_text(catalog: &CatalogDetailPayload) -> String {
    let row = &catalog.row;
    let mut rows = vec![
        field("CATALOG", &row.name),
        field("ORIGIN", row.origin),
        field("URL", &row.url),
        field("STATE", row.state),
        field("REVISION", &or_dash(row.revision.as_deref())),
        field("FETCHED", &or_dash(row.fetched_at.as_deref())),
        field("OWNER", &or_dash(catalog.owner.as_deref())),
    ];
    if let Some(contact) = &catalog.contact {
        rows.push(field("CONTACT", contact));
    }
    if let Some(problem) = &row.problem {
        rows.push(field("PROBLEM", problem));
    }
    if row.state != "fetched" {
        rows.push(field("NEXT", &catalog.fetch));
    }
    let mut text = aligned(&rows);
    text.push_str(&entries_text(&catalog.entries, &catalog.rejections));
    text
}

/// What `catalog add` did, a field per line, then the entries, the
/// rejections and, for a dry run, the digests.
pub(super) fn add_text(add: &CatalogAddPayload) -> String {
    let mut text = aligned(&[
        field("CATALOG", &add.name),
        field("URL", &add.url),
        field("RESULT", add.result),
        field("REVISION", &add.revision),
        field("OWNER", &add.owner),
    ]);
    text.push_str(&entries_text(&add.entries, &add.rejections));
    if !add.digests.is_empty() {
        let mut rows = vec![
            ["FILE", "VERSION", "LISTED", "COMPUTED"]
                .map(String::from)
                .to_vec(),
        ];
        for digest in &add.digests {
            let computed = match (&digest.computed, digest.matches) {
                (Some(computed), Some(false)) => format!("{computed} (differs)"),
                (Some(computed), _) => computed.clone(),
                (None, _) => or_dash(digest.problem.as_deref()),
            };
            rows.push(vec![
                digest.file.clone(),
                digest.version.clone(),
                or_dash(digest.listed.as_deref()),
                computed,
            ]);
        }
        text.push('\n');
        text.push_str(&aligned(&rows));
    }
    text
}

/// What `catalog fetch` did, as `CATALOG  RESULT  FROM  TO  PLUGINS`.
pub(super) fn fetch_table(fetch: &CatalogFetchPayload) -> Table {
    let mut table = Table::new([
        Column::new("CATALOG"),
        Column::new("RESULT"),
        Column::new("FROM"),
        Column::new("TO"),
        Column::new("PLUGINS"),
    ]);
    for item in &fetch.catalogs {
        let role = if item.result == FetchResult::Fetched.as_str() {
            Role::Ok
        } else {
            Role::Neutral
        };
        table = table.row([
            Cell::new(&item.name),
            Cell::new(item.result).role(role),
            optional(item.from.as_deref().map(short)),
            optional(item.to.as_deref().map(short)),
            optional(item.plugins.map(|count| count.to_string()).as_deref()),
        ]);
    }
    table
}

/// What `catalog remove` did, a field per line.
pub(super) fn remove_text(remove: &CatalogRemovePayload) -> String {
    let result = if remove.removed {
        "removed"
    } else {
        "would remove"
    };
    aligned(&[
        field("CATALOG", &remove.name),
        field("URL", &remove.url),
        field("RESULT", result),
    ])
}

/// A commit id's first twelve characters.
pub(crate) fn short(revision: &str) -> &str {
    revision.get(..12).unwrap_or(revision)
}

/// A catalog's plugins, newest version first.
fn entries(contents: &Contents) -> Vec<EntryPayload> {
    contents
        .plugins
        .iter()
        .map(|entry| {
            let mut versions: Vec<_> = entry
                .versions
                .iter()
                .map(|offered| &offered.version)
                .collect();
            versions.sort_by(|left, right| right.cmp(left));
            EntryPayload {
                name: entry.name.to_string(),
                tool: entry.tool.name(),
                versions: versions.into_iter().map(ToString::to_string).collect(),
                summary: entry.summary.clone(),
            }
        })
        .collect()
}

/// A catalog's rejected files.
fn rejections(contents: &Contents) -> Vec<RejectedPayload> {
    contents
        .rejected
        .iter()
        .map(RejectedPayload::from)
        .collect()
}

/// The `PLUGIN` and `REJECTED` blocks of a detail view.
fn entries_text(entries: &[EntryPayload], rejections: &[RejectedPayload]) -> String {
    let mut text = String::new();
    if !entries.is_empty() {
        let mut rows = vec![
            ["PLUGIN", "TOOL", "VERSIONS", "SUMMARY"]
                .map(String::from)
                .to_vec(),
        ];
        for entry in entries {
            rows.push(vec![
                entry.name.clone(),
                entry.tool.to_owned(),
                entry.versions.join(", "),
                entry.summary.clone(),
            ]);
        }
        text.push('\n');
        text.push_str(&aligned(&rows));
    }
    if !rejections.is_empty() {
        let mut rows = vec![["REJECTED", "WHY"].map(String::from).to_vec()];
        for rejected in rejections {
            rows.push(vec![rejected.file.clone(), rejected.reason.clone()]);
        }
        text.push('\n');
        text.push_str(&aligned(&rows));
    }
    text
}
