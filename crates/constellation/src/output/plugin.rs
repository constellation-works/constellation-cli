//! The `plugin` payloads and their human views: search and the list as
//! tables, one plugin and each write's report as lined-up text.

use constellation_core::app::plugin::{
    ChangeReport, Detail, HeldPlugin, ListReport, NamespaceState, SearchReport, SearchRow,
    SourceCheck, UninstallReport,
};
use constellation_core::contract::PluginInstall;
use cw_cli::{Cell, Column, Role, Table};
use serde::Serialize;

use crate::output::catalog::short;
use crate::output::text::{aligned, field, optional, or_dash, timestamp};

/// What `plugin search` found.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct PluginSearchPayload {
    /// The matching plugins, the official catalog's first.
    pub(crate) plugins: Vec<SearchRowPayload>,
    /// The catalogs that could not be searched.
    pub(crate) unsearched: Vec<UnsearchedPayload>,
}

impl PluginSearchPayload {
    /// The stderr line naming the catalogs not searched (STD-01 R16).
    pub(crate) fn notice(&self) -> Option<String> {
        let unsearched: Vec<String> = self
            .unsearched
            .iter()
            .map(|catalog| {
                format!(
                    "{} ({}; run `{}`)",
                    catalog.catalog, catalog.reason, catalog.command
                )
            })
            .collect();
        match (self.plugins.is_empty(), unsearched.is_empty()) {
            (_, false) => Some(format!("not searched: {}", unsearched.join(", "))),
            (true, true) => Some(String::from("no plugin matched in the fetched catalogs")),
            (false, true) => None,
        }
    }
}

impl From<&SearchReport> for PluginSearchPayload {
    fn from(report: &SearchReport) -> Self {
        Self {
            plugins: report.results.iter().map(SearchRowPayload::from).collect(),
            unsearched: report
                .unsearched
                .iter()
                .map(|catalog| UnsearchedPayload {
                    catalog: catalog.catalog.to_string(),
                    reason: catalog.reason.clone(),
                    command: catalog.command.clone(),
                })
                .collect(),
        }
    }
}

/// One plugin found.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct SearchRowPayload {
    /// Its full name, `<catalog>/<plugin>`.
    pub(crate) plugin: String,
    /// `official` or `third-party`.
    pub(crate) origin: &'static str,
    /// The tool it extends.
    pub(crate) tool: &'static str,
    /// The version `install` would choose.
    pub(crate) version: String,
    /// Whether it suits this machine; `null` when the tool is absent.
    pub(crate) compatible: Option<bool>,
    /// What it does.
    pub(crate) summary: String,
}

impl From<&SearchRow> for SearchRowPayload {
    fn from(row: &SearchRow) -> Self {
        Self {
            plugin: row.plugin.to_string(),
            origin: row.origin.as_str(),
            tool: row.tool.name(),
            version: row.version.to_string(),
            compatible: row.compatible,
            summary: row.summary.clone(),
        }
    }
}

/// A catalog `search` could not read.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct UnsearchedPayload {
    /// The catalog.
    pub(crate) catalog: String,
    /// Why.
    pub(crate) reason: String,
    /// The command that fetches it.
    pub(crate) command: String,
}

/// One plugin in full, for `plugin show` and the install plan.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct PluginDetailPayload {
    /// Its full name.
    pub(crate) plugin: String,
    /// `official` or `third-party`.
    pub(crate) origin: &'static str,
    /// Its catalog.
    pub(crate) catalog: String,
    /// Its catalog's address.
    pub(crate) catalog_url: String,
    /// The catalog commit it was read from.
    pub(crate) catalog_revision: String,
    /// What it does.
    pub(crate) summary: String,
    /// The tool it extends.
    pub(crate) tool: &'static str,
    /// The tool's installed version; `null` when it is absent.
    pub(crate) tool_version: Option<String>,
    /// The name the tool will know it by.
    pub(crate) namespace: String,
    /// `free`, `installed`, `taken` or `unknown` (the tool is absent).
    pub(crate) namespace_state: &'static str,
    /// Who holds the namespace, when it is taken.
    pub(crate) namespace_holder: Option<String>,
    /// The version shown.
    pub(crate) version: String,
    /// Every version offered.
    pub(crate) versions: Vec<String>,
    /// Whether it suits this machine; `null` when the tool is absent.
    pub(crate) compatible: Option<bool>,
    /// Why it does not suit.
    pub(crate) incompatible: Vec<String>,
    /// The tool versions it accepts.
    pub(crate) requires: Option<String>,
    /// The platforms it runs on; empty for any.
    pub(crate) platforms: Vec<&'static str>,
    /// The programs it needs.
    pub(crate) programs: Vec<String>,
    /// Its pinned source.
    pub(crate) source: String,
    /// Its pinned commit.
    pub(crate) revision: String,
    /// The digest of its plugin root at that commit.
    pub(crate) digest: String,
    /// Its author.
    pub(crate) author: String,
    /// Its license.
    pub(crate) license: String,
    /// Its homepage.
    pub(crate) homepage: Option<String>,
    /// What its author says it requests, one phrase each.
    pub(crate) requested: Vec<String>,
    /// Whether it needs a build step.
    pub(crate) builds: bool,
    /// What this CLI recorded installing, when it did.
    pub(crate) installed: Option<InstalledPayload>,
    /// The command that installs this version.
    pub(crate) install: String,
    /// What the user does after installing.
    pub(crate) then: String,
    /// With `--source`: what the pinned source holds.
    pub(crate) source_check: Option<SourceCheckPayload>,
}

impl From<&Detail> for PluginDetailPayload {
    fn from(detail: &Detail) -> Self {
        let version = &detail.version;
        let requires = &version.requires;
        let mut versions: Vec<_> = detail
            .entry
            .versions
            .iter()
            .map(|offered| &offered.version)
            .collect();
        versions.sort_by(|left, right| right.cmp(left));
        Self {
            plugin: detail.plugin.to_string(),
            origin: detail.origin.as_str(),
            catalog: detail.plugin.catalog.to_string(),
            catalog_url: detail.catalog_url.clone(),
            catalog_revision: detail.catalog_revision.clone(),
            summary: detail.entry.summary.clone(),
            tool: detail.entry.tool.name(),
            tool_version: detail.tool_version.as_ref().map(ToString::to_string),
            namespace: detail.entry.namespace.to_string(),
            namespace_state: detail.namespace.as_str(),
            namespace_holder: match &detail.namespace {
                NamespaceState::Taken { by } => Some(by.clone()),
                NamespaceState::Free | NamespaceState::Installed | NamespaceState::Unknown => None,
            },
            version: version.version.to_string(),
            versions: versions.into_iter().map(ToString::to_string).collect(),
            compatible: detail.compatibility.compatible,
            incompatible: detail.compatibility.reasons.clone(),
            requires: detail.compatibility.range.as_ref().map(ToString::to_string),
            platforms: requires
                .platforms
                .iter()
                .map(|platform| platform.as_str())
                .collect(),
            programs: requires.programs.clone(),
            source: version.source.clone(),
            revision: version.revision.clone(),
            digest: version.digest.to_string(),
            author: detail.entry.author.clone(),
            license: detail.entry.license.clone(),
            homepage: detail.entry.homepage.clone(),
            requested: detail.requested.clone(),
            builds: version.builds,
            installed: detail.installed.as_ref().map(InstalledPayload::from),
            install: detail.install_command.clone(),
            then: detail.then.clone(),
            source_check: detail.source.as_ref().map(SourceCheckPayload::from),
        }
    }
}

/// A plugin this CLI recorded installing.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct InstalledPayload {
    /// Its full name.
    pub(crate) plugin: String,
    /// The tool that holds it.
    pub(crate) tool: &'static str,
    /// Its namespace in the tool.
    pub(crate) namespace: String,
    /// The version installed.
    pub(crate) version: String,
    /// The digest verified.
    pub(crate) digest: String,
    /// The commit installed.
    pub(crate) revision: String,
    /// When its bytes were verified, RFC 3339.
    pub(crate) verified_at: String,
    /// When the tool installed it, RFC 3339.
    pub(crate) installed_at: String,
}

impl From<&PluginInstall> for InstalledPayload {
    fn from(install: &PluginInstall) -> Self {
        Self {
            plugin: install.plugin_ref().to_string(),
            tool: install.tool.name(),
            namespace: install.namespace.to_string(),
            version: install.version.to_string(),
            digest: install.digest.to_string(),
            revision: install.revision.clone(),
            verified_at: timestamp(install.verified_at),
            installed_at: timestamp(install.installed_at),
        }
    }
}

/// What `plugin show --source` found.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct SourceCheckPayload {
    /// Where the plugin root was written.
    pub(crate) staged: String,
    /// Its tree digest.
    pub(crate) digest: String,
    /// Whether it equals the entry's.
    pub(crate) matches: bool,
    /// Every field on which the manifest and the entry disagree.
    pub(crate) differences: Vec<DifferencePayload>,
    /// Every permission the manifest requests that the entry left out.
    pub(crate) unlisted: Vec<String>,
    /// Why the manifest could not be read.
    pub(crate) manifest_problem: Option<String>,
    /// The tool's command that shows the effective sandbox without starting
    /// the plugin.
    pub(crate) validate: String,
}

impl From<&SourceCheck> for SourceCheckPayload {
    fn from(check: &SourceCheck) -> Self {
        Self {
            staged: check.staged.display().to_string(),
            digest: check.digest.to_string(),
            matches: check.matches,
            differences: check
                .differences
                .iter()
                .map(|difference| DifferencePayload {
                    field: difference.field,
                    catalog: difference.catalog.clone(),
                    manifest: difference.manifest.clone(),
                })
                .collect(),
            unlisted: check.unlisted.clone(),
            manifest_problem: check.manifest_problem.clone(),
            validate: check.validate_command.clone(),
        }
    }
}

/// One field on which the manifest and the entry disagree.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct DifferencePayload {
    /// The field, as the entry names it.
    pub(crate) field: &'static str,
    /// What the catalog says.
    pub(crate) catalog: String,
    /// What the manifest says.
    pub(crate) manifest: String,
}

/// What `plugin install` or `plugin upgrade` did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct PluginChangePayload {
    /// `planned`, `installed`, `upgraded`, `unchanged` or `recorded`.
    pub(crate) result: &'static str,
    /// The version installed before an upgrade.
    pub(crate) from: Option<String>,
    /// The plugin, as `plugin show` reports it.
    #[serde(flatten)]
    pub(crate) detail: PluginDetailPayload,
    /// The steps, in order.
    pub(crate) steps: Vec<String>,
    /// What the user does next.
    pub(crate) next: String,
}

impl From<&ChangeReport> for PluginChangePayload {
    fn from(report: &ChangeReport) -> Self {
        Self {
            result: report.result.as_str(),
            from: report.from.as_ref().map(ToString::to_string),
            detail: PluginDetailPayload::from(&report.detail),
            steps: report.steps.clone(),
            next: report.next.clone(),
        }
    }
}

/// What `plugin uninstall` did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct PluginUninstallPayload {
    /// Its full name.
    pub(crate) plugin: String,
    /// Its namespace, when it was recorded.
    pub(crate) namespace: Option<String>,
    /// Its version, when it was recorded.
    pub(crate) version: Option<String>,
    /// Whether this CLI had recorded it.
    pub(crate) installed: bool,
    /// Whether the tool removed it; `false` for a dry run.
    pub(crate) removed_from_tool: bool,
    /// Whether the record was removed; `false` for a dry run.
    pub(crate) removed: bool,
    /// Whether this was a dry run.
    pub(crate) dry_run: bool,
}

impl From<&UninstallReport> for PluginUninstallPayload {
    fn from(report: &UninstallReport) -> Self {
        Self {
            plugin: report.plugin.to_string(),
            namespace: report.namespace.as_ref().map(ToString::to_string),
            version: report.version.as_ref().map(ToString::to_string),
            installed: report.removed,
            removed_from_tool: report.removed_from_tool && !report.dry_run,
            removed: report.removed && !report.dry_run,
            dry_run: report.dry_run,
        }
    }
}

/// Every plugin installed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct PluginListPayload {
    /// The plugins this CLI installed.
    pub(crate) installed: Vec<ListRowPayload>,
    /// The plugins the tool holds that this CLI did not install.
    pub(crate) outside: Vec<HeldPayload>,
    /// Whether the tool could be asked.
    pub(crate) tool_present: bool,
}

impl From<&ListReport> for PluginListPayload {
    fn from(report: &ListReport) -> Self {
        Self {
            installed: report
                .installed
                .iter()
                .map(|row| {
                    let state = match (&row.held, report.tool_present) {
                        (_, false) => "unknown",
                        (None, true) => "missing",
                        (Some(held), true) if held.version == row.install.version.to_string() => {
                            "installed"
                        }
                        (Some(_), true) => "changed",
                    };
                    ListRowPayload {
                        install: InstalledPayload::from(&row.install),
                        state,
                        tool_version: row.held.as_ref().map(|held| held.version.clone()),
                    }
                })
                .collect(),
            outside: report.outside.iter().map(HeldPayload::from).collect(),
            tool_present: report.tool_present,
        }
    }
}

/// One plugin this CLI installed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct ListRowPayload {
    /// The record.
    #[serde(flatten)]
    pub(crate) install: InstalledPayload,
    /// `installed`, `changed` (the tool holds another version), `missing`
    /// (the tool holds nothing under its namespace) or `unknown` (the tool
    /// is absent).
    pub(crate) state: &'static str,
    /// The version the tool holds.
    pub(crate) tool_version: Option<String>,
}

/// A plugin the tool holds that this CLI did not install.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct HeldPayload {
    /// Its namespace.
    pub(crate) namespace: String,
    /// Its version.
    pub(crate) version: String,
    /// The source the tool recorded.
    pub(crate) source: Option<String>,
}

impl From<&HeldPlugin> for HeldPayload {
    fn from(held: &HeldPlugin) -> Self {
        Self {
            namespace: held.namespace.clone(),
            version: held.version.clone(),
            source: held.source.clone(),
        }
    }
}

/// The results as `PLUGIN  ORIGIN  TOOL  VERSION  COMPATIBLE  SUMMARY`.
pub(super) fn search_table(search: &PluginSearchPayload) -> Table {
    let mut table = Table::new([
        Column::new("PLUGIN"),
        Column::new("ORIGIN"),
        Column::new("TOOL"),
        Column::new("VERSION"),
        Column::new("COMPATIBLE"),
        Column::new("SUMMARY"),
    ]);
    for row in &search.plugins {
        table = table.row([
            Cell::new(&row.plugin),
            Cell::new(row.origin),
            Cell::new(row.tool),
            Cell::new(&row.version),
            compatible(row.compatible),
            Cell::new(&row.summary),
        ]);
    }
    table
}

/// One plugin, a field per line, as a person reads it before choosing.
pub(super) fn detail_text(detail: &PluginDetailPayload) -> String {
    let mut rows = detail_rows(detail);
    rows.push(field("INSTALL", &detail.install));
    rows.push(field("THEN", &detail.then));
    let mut text = aligned(&rows);
    if let Some(check) = &detail.source_check {
        text.push('\n');
        text.push_str(&source_text(check, &detail.digest));
    }
    text
}

/// What `plugin install` or `plugin upgrade` did, with the steps for a plan.
pub(super) fn change_text(change: &PluginChangePayload) -> String {
    let mut rows = vec![field("RESULT", change.result)];
    if let Some(from) = &change.from {
        rows.push(field("FROM", from));
    }
    rows.extend(detail_rows(&change.detail));
    if change.result == "planned" {
        rows.push(field("INSTALL", &change.detail.install));
        for (index, step) in change.steps.iter().enumerate() {
            rows.push(field(&format!("STEP {}", index + 1), step));
        }
    }
    rows.push(field("NEXT", &change.next));
    aligned(&rows)
}

/// What `plugin uninstall` did, a field per line.
pub(super) fn uninstall_text(uninstall: &PluginUninstallPayload) -> String {
    let result = match (uninstall.installed, uninstall.dry_run) {
        (false, _) => "not installed by this CLI",
        (true, true) => "would uninstall",
        (true, false) => "uninstalled",
    };
    aligned(&[
        field("PLUGIN", &uninstall.plugin),
        field("NAMESPACE", &or_dash(uninstall.namespace.as_deref())),
        field("VERSION", &or_dash(uninstall.version.as_deref())),
        field("RESULT", result),
    ])
}

/// The plugins as `PLUGIN  NAMESPACE  VERSION  STATE  DIGEST`, then those
/// the tool holds without a record.
pub(super) fn list_text(list: &PluginListPayload) -> String {
    let mut rows = vec![
        ["PLUGIN", "NAMESPACE", "VERSION", "STATE", "VERIFIED"]
            .map(String::from)
            .to_vec(),
    ];
    for row in &list.installed {
        rows.push(vec![
            row.install.plugin.clone(),
            row.install.namespace.clone(),
            row.install.version.clone(),
            row.state.to_owned(),
            row.install.verified_at.clone(),
        ]);
    }
    let mut text = if list.installed.is_empty() {
        String::from("PLUGIN  none installed by this CLI\n")
    } else {
        aligned(&rows)
    };
    if !list.outside.is_empty() {
        let mut rows = vec![
            ["OUTSIDE THIS CLI", "VERSION", "SOURCE"]
                .map(String::from)
                .to_vec(),
        ];
        for held in &list.outside {
            rows.push(vec![
                held.namespace.clone(),
                held.version.clone(),
                or_dash(held.source.as_deref()),
            ]);
        }
        text.push('\n');
        text.push_str(&aligned(&rows));
    }
    if !list.tool_present {
        text.push_str("\nORBIT  not installed: what it holds is unknown\n");
    }
    text
}

/// The fields `show` and the install report share.
fn detail_rows(detail: &PluginDetailPayload) -> Vec<Vec<String>> {
    let origin = format!(
        "{}, from catalog {} ({} @ {})",
        detail.origin,
        detail.catalog,
        detail.catalog_url,
        short(&detail.catalog_revision)
    );
    let tool = match &detail.tool_version {
        Some(version) => format!("{}, installed {version}", detail.tool),
        None => format!("{}, not installed", detail.tool),
    };
    let namespace = match (detail.namespace_state, &detail.namespace_holder) {
        ("free", _) => format!("{}, free on this machine", detail.namespace),
        ("installed", _) => format!("{}, installed from here", detail.namespace),
        (_, Some(holder)) => format!("{}, taken by {holder}", detail.namespace),
        _ => format!(
            "{}, unknown until {} is installed",
            detail.namespace, detail.tool
        ),
    };
    let mut needs = vec![
        detail
            .requires
            .as_ref()
            .map_or_else(String::new, |range| format!("{} {range}", detail.tool)),
    ];
    if !detail.platforms.is_empty() {
        needs.push(detail.platforms.join(" and "));
    }
    if !detail.programs.is_empty() {
        needs.push(format!("needs {}", detail.programs.join(", ")));
    }
    needs.retain(|need| !need.is_empty());
    let compatible = match detail.compatible {
        Some(true) => format!("yes ({})", needs.join(", ")),
        Some(false) => format!("no: {}", detail.incompatible.join("; ")),
        None => format!("- ({}; {} is not installed)", needs.join(", "), detail.tool),
    };
    let mut rows = vec![
        field("PLUGIN", &detail.plugin),
        field("ORIGIN", &origin),
        field("SUMMARY", &detail.summary),
        field("TOOL", &tool),
        field("NAMESPACE", &namespace),
        field("VERSION", &detail.version),
        field("COMPATIBLE", &compatible),
        field(
            "SOURCE",
            &format!("{} @ {}", detail.source, short(&detail.revision)),
        ),
        field("DIGEST", &detail.digest),
        field("AUTHOR", &format!("{}, {}", detail.author, detail.license)),
    ];
    if let Some(homepage) = &detail.homepage {
        rows.push(field("HOMEPAGE", homepage));
    }
    rows.push(field("REQUESTED", &detail.requested.join(", ")));
    rows.push(field("BUILDS", if detail.builds { "yes" } else { "no" }));
    if let Some(installed) = &detail.installed {
        rows.push(field(
            "INSTALLED",
            &format!(
                "{} {}, verified {}",
                installed.version, installed.digest, installed.verified_at
            ),
        ));
    }
    rows
}

/// What `--source` found, a field per line.
fn source_text(check: &SourceCheckPayload, listed: &str) -> String {
    let digest = if check.matches {
        format!("{} (matches the entry)", check.digest)
    } else {
        format!("{} (DIFFERS from the listed {listed})", check.digest)
    };
    let mut rows = vec![field("STAGED", &check.staged), field("FETCHED", &digest)];
    if let Some(problem) = &check.manifest_problem {
        rows.push(field("MANIFEST", problem));
    } else if check.differences.is_empty() {
        rows.push(field("MANIFEST", "agrees with the entry"));
    }
    for difference in &check.differences {
        rows.push(field(
            "DIFFERS",
            &format!(
                "{}: catalog {}, manifest {}",
                difference.field, difference.catalog, difference.manifest
            ),
        ));
    }
    for unlisted in &check.unlisted {
        rows.push(field("UNLISTED", unlisted));
    }
    rows.push(field("SANDBOX", &check.validate));
    aligned(&rows)
}

/// `yes`, `no`, or a muted `-` when the tool is absent.
fn compatible(value: Option<bool>) -> Cell {
    match value {
        Some(true) => Cell::new("yes").role(Role::Ok),
        Some(false) => Cell::new("no").role(Role::Warn),
        None => optional(None),
    }
}
