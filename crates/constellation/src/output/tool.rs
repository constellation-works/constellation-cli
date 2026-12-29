//! The `tool` payloads and their human views: the list as a table, one
//! tool and each write's report as lined-up text.

use constellation_core::app::tool::{
    CompletionsResult, External, InstallReport, Managed, Source, ToolStatus, UninstallReport,
    UpgradeItem, UpgradeReport,
};
use cw_cli::{Cell, Column, Role, Table};
use serde::Serialize;

use crate::output::text::{aligned, field, optional, or_dash};

/// One tool as a list row, in `tool list`, `status` and `tool show`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct ToolRowPayload {
    /// The tool's name.
    pub(crate) name: &'static str,
    /// `absent`, `installed` or `ready`.
    pub(crate) state: &'static str,
    /// The version the program that runs reports.
    pub(crate) version: Option<String>,
    /// `managed`, `altered` (managed, no longer matching its receipt) or
    /// `external`.
    pub(crate) source: Option<&'static str>,
    /// Who installed an external program: `npm`, `homebrew`, `cargo`,
    /// `installer` or `other`.
    pub(crate) owner: Option<&'static str>,
    /// `signature` for a managed install whose receipt matches.
    pub(crate) verified: Option<String>,
    /// Whether this CLI installs it yet.
    pub(crate) manageable: bool,
    /// The program that runs.
    pub(crate) path: Option<String>,
    /// The one command that moves it on.
    pub(crate) next: Option<String>,
    /// The source as the human views word it.
    #[serde(skip)]
    pub(crate) source_label: Option<String>,
}

impl From<&ToolStatus> for ToolRowPayload {
    fn from(status: &ToolStatus) -> Self {
        let (source, owner) = match status.source {
            Some(Source::Managed) => (Some("managed"), None),
            Some(Source::ManagedAltered) => (Some("altered"), None),
            Some(Source::External(owner)) => (Some("external"), Some(owner.as_str())),
            None => (None, None),
        };
        Self {
            name: status.tool.name(),
            state: status.state.as_str(),
            version: status.version.as_ref().map(ToString::to_string),
            source,
            owner,
            verified: status.verified.clone(),
            manageable: status.manageable,
            path: status.path.as_ref().map(|path| path.display().to_string()),
            next: status.next.clone(),
            source_label: status.source.map(Source::label),
        }
    }
}

/// One tool in full, for `tool show`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct ToolDetailPayload {
    /// The list row's fields.
    #[serde(flatten)]
    pub(crate) row: ToolRowPayload,
    /// Why a program that was found does not count as installed.
    pub(crate) problem: Option<String>,
    /// The install this CLI made.
    pub(crate) managed: Option<ManagedPayload>,
    /// Every program on `PATH` this CLI did not install, in `PATH` order.
    pub(crate) externals: Vec<ExternalPayload>,
    /// The tool's own data, which this CLI never writes.
    pub(crate) data_dir: Option<String>,
}

impl From<&ToolStatus> for ToolDetailPayload {
    fn from(status: &ToolStatus) -> Self {
        Self {
            row: ToolRowPayload::from(status),
            problem: status.problem.clone(),
            managed: status.managed.as_ref().map(ManagedPayload::from),
            externals: status.externals.iter().map(ExternalPayload::from).collect(),
            data_dir: status
                .data_dir
                .as_ref()
                .map(|dir| dir.display().to_string()),
        }
    }
}

/// A managed install in `tool show`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct ManagedPayload {
    /// The version linked.
    pub(crate) version: String,
    /// The binary.
    pub(crate) path: String,
    /// Whether it no longer matches its receipt.
    pub(crate) altered: bool,
    /// The release key its receipt names.
    pub(crate) verified_by: Option<String>,
    /// The version kept for a rollback.
    pub(crate) previous_version: Option<String>,
    /// Whether it is the program that runs.
    pub(crate) runs: bool,
}

impl From<&Managed> for ManagedPayload {
    fn from(managed: &Managed) -> Self {
        Self {
            version: managed.version.to_string(),
            path: managed.path.display().to_string(),
            altered: managed.altered,
            verified_by: managed.verified_by.clone(),
            previous_version: managed.previous_version.as_ref().map(ToString::to_string),
            runs: managed.runs,
        }
    }
}

/// An external program in `tool show`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct ExternalPayload {
    /// Where `PATH` finds it.
    pub(crate) path: String,
    /// The file it resolves to.
    pub(crate) resolved: String,
    /// Who installed it.
    pub(crate) owner: &'static str,
    /// Whether it is the program that runs.
    pub(crate) runs: bool,
}

impl From<&External> for ExternalPayload {
    fn from(external: &External) -> Self {
        Self {
            path: external.path.display().to_string(),
            resolved: external.resolved.display().to_string(),
            owner: external.owner.as_str(),
            runs: external.runs,
        }
    }
}

/// What `tool install` did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct InstallPayload {
    /// The tool's name.
    pub(crate) tool: &'static str,
    /// The version linked, or that would be.
    pub(crate) version: String,
    /// The version linked before, kept for a rollback.
    pub(crate) previous: Option<String>,
    /// `installed`, `relinked`, `unchanged`, `would install` or
    /// `would relink`.
    pub(crate) result: &'static str,
    /// The binary.
    pub(crate) path: String,
    /// The archive's address.
    pub(crate) source_url: String,
    /// The release key that verified it.
    pub(crate) verified_by: Option<String>,
    /// The tool's own first-run command, when its setup is not done.
    pub(crate) first_run: Option<String>,
    /// What to run after a version change, which the CLI never runs.
    pub(crate) follow_ups: Vec<String>,
    /// Paths left in place for inspection.
    pub(crate) kept: Vec<String>,
    /// `installed`, `skipped`, or `null` when completions were not run.
    pub(crate) completions: Option<&'static str>,
    /// Why completions were skipped, when `completions` is `skipped`.
    pub(crate) completions_detail: Option<String>,
}

impl InstallPayload {
    /// The stderr line naming what was written (STD-01 R30); none when
    /// nothing was.
    pub(crate) fn notice(&self) -> Option<String> {
        match self.result {
            "installed" => Some(format!(
                "installed {} {} to {}",
                self.tool, self.version, self.path
            )),
            "relinked" => Some(format!(
                "linked {} back to {} at {}; a rollback changes the binary only, so if the newer \
                 version migrated the tool's data, follow the tool's own guidance",
                self.tool, self.version, self.path
            )),
            _ => None,
        }
    }
}

impl From<&InstallReport> for InstallPayload {
    fn from(report: &InstallReport) -> Self {
        let (completions, completions_detail) = completions_fields(report.completions.as_ref());
        Self {
            tool: report.tool.name(),
            version: report.version.to_string(),
            previous: report.previous.as_ref().map(ToString::to_string),
            result: report.result.as_str(),
            path: report.path.display().to_string(),
            source_url: report.source_url.clone(),
            verified_by: report.verified_by.clone(),
            first_run: report.first_run.clone(),
            follow_ups: report.follow_ups.clone(),
            kept: report
                .kept
                .iter()
                .map(|path| path.display().to_string())
                .collect(),
            completions,
            completions_detail,
        }
    }
}

/// What `tool upgrade` did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct UpgradePayload {
    /// Whether anything was applied; `false` for a plan or a dry run.
    pub(crate) applied: bool,
    /// One item per tool considered.
    pub(crate) tools: Vec<UpgradeItemPayload>,
}

impl From<&UpgradeReport> for UpgradePayload {
    fn from(report: &UpgradeReport) -> Self {
        Self {
            applied: report.applied,
            tools: report.items.iter().map(UpgradeItemPayload::from).collect(),
        }
    }
}

/// One tool of `tool upgrade`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct UpgradeItemPayload {
    /// The tool's name.
    pub(crate) name: &'static str,
    /// The version before.
    pub(crate) from: Option<String>,
    /// The version after, when it changes.
    pub(crate) to: Option<String>,
    /// `upgraded`, `would upgrade`, `unchanged`, `would reconcile completions`,
    /// `skipped: external` or `skipped: absent`.
    pub(crate) action: &'static str,
    /// The owner's own command, for an external install.
    pub(crate) command: Option<String>,
    /// What the user has to know to run `command`.
    pub(crate) note: Option<String>,
    /// What to run after it, which the CLI never runs.
    pub(crate) follow_ups: Vec<String>,
    /// Paths left in place for inspection.
    pub(crate) kept: Vec<String>,
    /// `installed`, `skipped`, or `null` when completions were not run.
    pub(crate) completions: Option<&'static str>,
    /// Why completions were skipped, when `completions` is `skipped`.
    pub(crate) completions_detail: Option<String>,
}

impl From<&UpgradeItem> for UpgradeItemPayload {
    fn from(item: &UpgradeItem) -> Self {
        let (command, note) = match &item.action {
            constellation_core::app::tool::UpgradeAction::SkippedExternal {
                command, note, ..
            } => (Some(command.clone()), note.clone()),
            constellation_core::app::tool::UpgradeAction::Unchanged
            | constellation_core::app::tool::UpgradeAction::Upgraded
            | constellation_core::app::tool::UpgradeAction::WouldUpgrade
            | constellation_core::app::tool::UpgradeAction::WouldReconcileCompletions
            | constellation_core::app::tool::UpgradeAction::SkippedAbsent => (None, None),
        };
        let (completions, completions_detail) = completions_fields(item.completions.as_ref());
        Self {
            name: item.tool.name(),
            from: item.from.clone(),
            to: item.to.clone(),
            action: item.action.as_str(),
            command,
            note,
            follow_ups: item.follow_ups.clone(),
            kept: item
                .kept
                .iter()
                .map(|path| path.display().to_string())
                .collect(),
            completions,
            completions_detail,
        }
    }
}

/// What `tool uninstall` did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct UninstallPayload {
    /// The tool's name.
    pub(crate) tool: &'static str,
    /// The version removed, or that would be.
    pub(crate) version: Option<String>,
    /// Whether a managed install was removed; `false` for a dry run.
    pub(crate) removed: bool,
    /// Whether this was a dry run.
    pub(crate) dry_run: bool,
    /// Whether there is a managed install to remove.
    pub(crate) installed: bool,
    /// Unverified paths retained by the uninstall.
    pub(crate) kept: Vec<String>,
    /// The tool's own data, which is never deleted.
    pub(crate) data_dir: Option<String>,
}

impl UninstallPayload {
    /// The stderr line naming what was removed and what was kept.
    pub(crate) fn notice(&self) -> Option<String> {
        if !self.removed {
            return None;
        }
        let kept = self
            .data_dir
            .as_ref()
            .map(|dir| format!("; its data at {dir} is kept"))
            .unwrap_or_default();
        Some(format!(
            "removed {} {}{kept}",
            self.tool,
            self.version.as_deref().unwrap_or("")
        ))
    }
}

impl From<&UninstallReport> for UninstallPayload {
    fn from(report: &UninstallReport) -> Self {
        Self {
            tool: report.tool.name(),
            version: report.version.clone(),
            removed: report.removed && !report.dry_run,
            dry_run: report.dry_run,
            installed: report.removed,
            kept: report
                .kept
                .iter()
                .map(|path| path.display().to_string())
                .collect(),
            data_dir: report
                .data_dir
                .as_ref()
                .map(|dir| dir.display().to_string()),
        }
    }
}

/// The tools as `TOOL  STATE  VERSION  SOURCE  VERIFIED  NEXT`.
pub(super) fn list_table(tools: &[ToolRowPayload]) -> Table {
    let mut table = Table::new([
        Column::new("TOOL"),
        Column::new("STATE"),
        Column::new("VERSION"),
        Column::new("SOURCE"),
        Column::new("VERIFIED"),
        Column::new("NEXT"),
    ]);
    for tool in tools {
        let state = match tool.state {
            "ready" => Role::Ok,
            "installed" => Role::Active,
            _ => Role::Muted,
        };
        table = table.row([
            Cell::new(tool.name),
            Cell::new(tool.state).role(state),
            optional(tool.version.as_deref()),
            optional(tool.source_label.as_deref()),
            optional(tool.verified.as_deref()),
            optional(tool.next.as_deref()),
        ]);
    }
    table
}

/// One tool, a field per line.
pub(super) fn detail_text(tool: &ToolDetailPayload) -> String {
    let row = &tool.row;
    let mut rows = vec![
        field("TOOL", row.name),
        field("STATE", row.state),
        field("VERSION", &or_dash(row.version.as_deref())),
        field("SOURCE", &or_dash(row.source_label.as_deref())),
        field("VERIFIED", &or_dash(row.verified.as_deref())),
        field("PATH", &or_dash(row.path.as_deref())),
    ];
    if let Some(problem) = &tool.problem {
        rows.push(field("PROBLEM", problem));
    }
    if let Some(managed) = &tool.managed {
        let mut text = format!("{} at {}", managed.version, managed.path);
        if managed.altered {
            text.push_str(", altered");
        }
        if let Some(previous) = &managed.previous_version {
            text.push_str(&format!(", previous {previous} kept"));
        }
        if managed.runs {
            text.push_str(", runs");
        }
        rows.push(field("MANAGED", &text));
    }
    for external in &tool.externals {
        let mut text = format!("{} ({})", external.path, external.owner);
        if external.resolved != external.path {
            text = format!(
                "{} -> {} ({})",
                external.path, external.resolved, external.owner
            );
        }
        if external.runs {
            text.push_str(", runs");
        }
        rows.push(field("EXTERNAL", &text));
    }
    let manageable = if row.manageable {
        "yes"
    } else {
        "not yet: this CLI does not install it yet"
    };
    rows.push(field("MANAGEABLE", manageable));
    rows.push(field("DATA", &or_dash(tool.data_dir.as_deref())));
    rows.push(field("NEXT", &or_dash(row.next.as_deref())));
    aligned(&rows)
}

/// What `tool install` did, a field per line.
pub(super) fn install_text(install: &InstallPayload) -> String {
    let mut rows = vec![
        field("TOOL", install.tool),
        field("VERSION", &install.version),
        field("RESULT", install.result),
        field("PREVIOUS", &or_dash(install.previous.as_deref())),
        field("PATH", &install.path),
        field("SOURCE", &install.source_url),
        field("VERIFIED", &or_dash(install.verified_by.as_deref())),
    ];
    if let Some(completions) = install.completions {
        let text = match &install.completions_detail {
            Some(detail) => format!("{completions} ({detail})"),
            None => completions.to_owned(),
        };
        rows.push(field("COMPLETIONS", &text));
    }
    if let Some(first_run) = &install.first_run {
        rows.push(field("NEXT", first_run));
    }
    for path in &install.kept {
        rows.push(field("KEPT", path));
    }
    for follow_up in &install.follow_ups {
        rows.push(field("THEN", follow_up));
    }
    aligned(&rows)
}

fn completions_fields(
    result: Option<&CompletionsResult>,
) -> (Option<&'static str>, Option<String>) {
    match result {
        None => (None, None),
        Some(CompletionsResult::Installed) => (Some("installed"), None),
        Some(CompletionsResult::Skipped { reason }) => (Some("skipped"), Some(reason.clone())),
    }
}

/// What `tool upgrade` did, as `TOOL  FROM  TO  ACTION  NEXT`.
pub(super) fn upgrade_table(upgrade: &UpgradePayload) -> Table {
    let mut table = Table::new([
        Column::new("TOOL"),
        Column::new("FROM"),
        Column::new("TO"),
        Column::new("ACTION"),
        Column::new("NEXT"),
    ]);
    for item in &upgrade.tools {
        let next = item
            .command
            .clone()
            .or_else(|| (!item.follow_ups.is_empty()).then(|| item.follow_ups.join("; ")));
        table = table.row([
            Cell::new(item.name),
            optional(item.from.as_deref()),
            optional(item.to.as_deref()),
            Cell::new(item.action),
            optional(next.as_deref()),
        ]);
        if let Some(note) = &item.note {
            table = table.row([
                Cell::new(item.name),
                optional(None),
                optional(None),
                Cell::new("note"),
                Cell::new(note),
            ]);
        }
        for path in &item.kept {
            table = table.row([
                Cell::new(item.name),
                optional(None),
                optional(None),
                Cell::new("kept"),
                Cell::new(path),
            ]);
        }
    }
    table
}

/// What `tool uninstall` did, a field per line.
pub(super) fn uninstall_text(uninstall: &UninstallPayload) -> String {
    let result = match (uninstall.removed, uninstall.installed) {
        (true, _) => "removed",
        (false, true) => "would remove",
        (false, false) => "not installed by this CLI",
    };
    let mut rows = vec![
        field("TOOL", uninstall.tool),
        field("VERSION", &or_dash(uninstall.version.as_deref())),
        field("RESULT", result),
        field("DATA", &or_dash(uninstall.data_dir.as_deref())),
    ];
    for path in &uninstall.kept {
        rows.push(field("KEPT", path));
    }
    aligned(&rows)
}
