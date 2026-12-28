//! The `hub` and `node` payloads and their human views: the setup report
//! of `init` and `add`, the lists, one workspace in detail, and the
//! reports of `update` and `remove`. Hubs and nodes share one shape.

use constellation_core::app::hub::{
    Check, FileReport, HubInfo, NodeFound, NodeInfo, RemoveReport, SetupReport, StepReport,
    UpdateReport, WorkspaceDetail, WorkspaceRef,
};
use constellation_core::contract::{StepState, TemplatePin};
use cw_cli::{Cell, Column, Role, Table};
use serde::Serialize;
use std::collections::BTreeMap;

use crate::output::next::NextPayload;
use crate::output::text::{aligned, optional, or_dash};

/// The template a workspace was made from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct PinPayload {
    /// Its name.
    pub(crate) name: String,
    /// The digest it had.
    pub(crate) digest: String,
}

impl From<&TemplatePin> for PinPayload {
    fn from(pin: &TemplatePin) -> Self {
        Self {
            name: pin.template.clone(),
            digest: pin.digest.to_string(),
        }
    }
}

/// One step of `init` or `add`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct StepPayload {
    /// `check`, `reserve`, `create`, `identify`, `orbit`, `tools` or `ready`.
    pub(crate) step: &'static str,
    /// `done`, `unchanged`, `skipped`, `pending` or `would do`.
    pub(crate) result: &'static str,
    /// What it acted on.
    pub(crate) detail: Option<String>,
}

impl From<&StepReport> for StepPayload {
    fn from(step: &StepReport) -> Self {
        Self {
            step: step.step.as_str(),
            result: step.result.as_str(),
            detail: step.detail.clone(),
        }
    }
}

/// One file written or kept.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct FilePayload {
    /// Where it is.
    pub(crate) path: String,
    /// `created`, `unchanged`, `kept`, `replaced`, `would create` or
    /// `would keep`.
    pub(crate) change: &'static str,
}

impl From<&FileReport> for FilePayload {
    fn from(file: &FileReport) -> Self {
        Self {
            path: file.path.display().to_string(),
            change: file.change.as_str(),
        }
    }
}

/// One node a Hub's manifest lists, as `hub add` found it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct NodeFoundPayload {
    /// Its name.
    pub(crate) name: String,
    /// Its id.
    pub(crate) id: String,
    /// Where it should be.
    pub(crate) path: Option<String>,
    /// `registered`, `unchanged`, `would register`, `missing` or `refused`.
    pub(crate) result: &'static str,
    /// Why it was refused.
    pub(crate) detail: Option<String>,
}

impl From<&NodeFound> for NodeFoundPayload {
    fn from(node: &NodeFound) -> Self {
        Self {
            name: node.name.clone(),
            id: node.id.to_string(),
            path: node.path.as_ref().map(|path| path.display().to_string()),
            result: node.result.as_str(),
            detail: node.detail.clone(),
        }
    }
}

/// What `init` or `add` did, for a Hub or a node.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct SetupPayload {
    /// `hub` or `node`.
    pub(crate) role: &'static str,
    /// `init` or, for an `add` operation, the original wire value `register`.
    pub(crate) action: &'static str,
    /// The Constellation id.
    pub(crate) id: String,
    /// Where the id came from.
    pub(crate) id_source: &'static str,
    /// The name.
    pub(crate) name: String,
    /// Where it sits.
    pub(crate) path: String,
    /// A node's Hub.
    pub(crate) hub: Option<String>,
    /// The template it was made from.
    pub(crate) template: Option<PinPayload>,
    /// `pending` or `ready`.
    pub(crate) state: &'static str,
    /// It has an id and a registry row.
    pub(crate) identified: bool,
    /// Orbit is bound to it.
    pub(crate) operational: bool,
    /// Its Orbit workspace.
    pub(crate) orbit: Option<String>,
    /// Each step and what it did.
    pub(crate) steps: Vec<StepPayload>,
    /// The files written, kept or planned.
    pub(crate) files: Vec<FilePayload>,
    /// For `hub add`: the nodes its manifest lists.
    pub(crate) nodes: Vec<NodeFoundPayload>,
    /// What to run next.
    pub(crate) next: Vec<NextPayload>,
    /// Whether this was a dry run.
    pub(crate) dry_run: bool,
}

impl SetupPayload {
    /// The stderr line naming what was written (STD-01 R30).
    pub(crate) fn notice(&self) -> Option<String> {
        if self.dry_run {
            return Some(String::from("dry run: nothing was changed"));
        }
        let wrote = self
            .files
            .iter()
            .any(|file| matches!(file.change, "created" | "replaced"))
            || self
                .steps
                .iter()
                .any(|step| step.result == "done" && step.step != "check");
        wrote.then(|| {
            format!(
                "recorded {} {} ({}) in the registry; its files are at {}",
                self.role, self.name, self.id, self.path
            )
        })
    }
}

impl From<&SetupReport> for SetupPayload {
    fn from(report: &SetupReport) -> Self {
        Self {
            role: report.role.as_str(),
            action: report.how.as_str(),
            id: report.id.to_string(),
            id_source: report.id_source.as_str(),
            name: report.name.to_string(),
            path: report.path.display().to_string(),
            hub: report.hub.as_ref().map(ToString::to_string),
            template: report.template.as_ref().map(PinPayload::from),
            state: report.state.as_str(),
            identified: report.identified,
            operational: report.orbit.is_some(),
            orbit: report.orbit.clone(),
            steps: report.steps.iter().map(StepPayload::from).collect(),
            files: report.files.iter().map(FilePayload::from).collect(),
            nodes: report.nodes.iter().map(NodeFoundPayload::from).collect(),
            next: report.next.iter().map(NextPayload::from).collect(),
            dry_run: report.dry_run,
        }
    }
}

/// One Hub as a list row.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct HubRowPayload {
    /// Its id.
    pub(crate) id: String,
    /// Its name.
    pub(crate) name: String,
    /// Its division.
    pub(crate) division: Option<String>,
    /// `pending` or `ready`.
    pub(crate) state: &'static str,
    /// How many nodes it has here.
    pub(crate) nodes: usize,
    /// Its parent Hub.
    pub(crate) parent: Option<String>,
    /// Where it sits.
    pub(crate) path: String,
}

impl From<&HubInfo> for HubRowPayload {
    fn from(hub: &HubInfo) -> Self {
        Self {
            id: hub.id.to_string(),
            name: hub.name.to_string(),
            division: hub.division.as_ref().map(ToString::to_string),
            state: hub.state.as_str(),
            nodes: hub.nodes,
            parent: hub.parent.as_ref().map(ToString::to_string),
            path: hub.path.display().to_string(),
        }
    }
}

/// One node as a list row.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct NodeRowPayload {
    /// Its id.
    pub(crate) id: String,
    /// Its name.
    pub(crate) name: String,
    /// Its Hub.
    pub(crate) hub: Option<String>,
    /// `pending` or `ready`.
    pub(crate) state: &'static str,
    /// Whether it is a Hub too.
    pub(crate) is_hub: bool,
    /// What it needs.
    pub(crate) depends_on: Vec<String>,
    /// Where it sits.
    pub(crate) path: String,
}

impl From<&NodeInfo> for NodeRowPayload {
    fn from(node: &NodeInfo) -> Self {
        Self {
            id: node.id.to_string(),
            name: node.name.to_string(),
            hub: node.hub.as_ref().map(ToString::to_string),
            state: node.state.as_str(),
            is_hub: node.is_hub,
            depends_on: node.depends_on.clone(),
            path: node.path.display().to_string(),
        }
    }
}

/// Another workspace named in a detail.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct RefPayload {
    /// Its id.
    pub(crate) id: String,
    /// Its name.
    pub(crate) name: String,
    /// Its Hub.
    pub(crate) hub: Option<String>,
    /// Whether this machine knows it.
    pub(crate) known: bool,
}

impl From<&WorkspaceRef> for RefPayload {
    fn from(reference: &WorkspaceRef) -> Self {
        Self {
            id: reference.id.to_string(),
            name: reference.name.clone(),
            hub: reference.hub.clone(),
            known: reference.known,
        }
    }
}

/// One check.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct CheckPayload {
    /// The check.
    pub(crate) check: String,
    /// Whether it passes.
    pub(crate) ok: bool,
    /// Why it fails; `null` when it passes (STD-01 R11).
    pub(crate) detail: Option<String>,
}

impl From<&Check> for CheckPayload {
    fn from(check: &Check) -> Self {
        Self {
            check: check.check.clone(),
            ok: check.ok,
            detail: check.detail.clone(),
        }
    }
}

/// One tool a workspace uses.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct ToolUsePayload {
    /// The tool.
    pub(crate) name: &'static str,
    /// `pending` or `ready`.
    pub(crate) state: &'static str,
}

/// One workspace in detail, in `show` and `status`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct WorkspacePayload {
    /// Its id.
    pub(crate) id: String,
    /// Its name.
    pub(crate) name: String,
    /// `hub` or `node`.
    pub(crate) role: &'static str,
    /// `pending` or `ready`; `null` when only a manifest names it.
    pub(crate) state: Option<&'static str>,
    /// It has an id and a registry row.
    pub(crate) identified: bool,
    /// Orbit is bound to it.
    pub(crate) operational: bool,
    /// Where it sits.
    pub(crate) path: Option<String>,
    /// What it is for.
    pub(crate) description: Option<String>,
    /// A Hub's division.
    pub(crate) division: Option<String>,
    /// Its Hub.
    pub(crate) hub: Option<String>,
    /// Its remote.
    pub(crate) remote: Option<String>,
    /// Its base branch.
    pub(crate) branch: Option<String>,
    /// Its Orbit workspace.
    pub(crate) orbit: Option<String>,
    /// The template it was made from.
    pub(crate) template: Option<PinPayload>,
    /// What it needs.
    pub(crate) depends_on: Vec<RefPayload>,
    /// What needs it.
    pub(crate) needed_by: Vec<RefPayload>,
    /// The tools it uses.
    pub(crate) tools: Vec<ToolUsePayload>,
    /// Its labels.
    pub(crate) labels: BTreeMap<String, String>,
    /// The checks.
    pub(crate) checks: Vec<CheckPayload>,
    /// A Hub's nodes.
    pub(crate) nodes: Vec<WorkspacePayload>,
}

impl From<&WorkspaceDetail> for WorkspacePayload {
    fn from(detail: &WorkspaceDetail) -> Self {
        Self {
            id: detail.id.to_string(),
            name: detail.name.clone(),
            role: detail.role.as_str(),
            state: detail.state.map(StepState::as_str),
            identified: detail.identified,
            operational: detail.operational,
            path: detail.path.as_ref().map(|path| path.display().to_string()),
            description: detail.description.clone(),
            division: detail.division.as_ref().map(ToString::to_string),
            hub: detail.hub.clone(),
            remote: detail.remote.clone(),
            branch: detail.branch.clone(),
            orbit: detail.orbit.clone(),
            template: detail.template.as_ref().map(PinPayload::from),
            depends_on: detail.depends_on.iter().map(RefPayload::from).collect(),
            needed_by: detail.needed_by.iter().map(RefPayload::from).collect(),
            tools: detail
                .tools
                .iter()
                .map(|tool| ToolUsePayload {
                    name: tool.tool.name(),
                    state: tool.state.as_str(),
                })
                .collect(),
            labels: detail
                .labels
                .iter()
                .map(|label| (label.key.clone(), label.value.clone()))
                .collect(),
            checks: detail.checks.iter().map(CheckPayload::from).collect(),
            nodes: detail.nodes.iter().map(WorkspacePayload::from).collect(),
        }
    }
}

/// One field `update` changed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct ChangePayload {
    /// The field.
    pub(crate) field: String,
    /// Before.
    pub(crate) old: Option<String>,
    /// After.
    pub(crate) new: Option<String>,
}

/// What `update` did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct UpdatePayload {
    /// `hub` or `node`.
    pub(crate) role: &'static str,
    /// Its id.
    pub(crate) id: String,
    /// Its name now.
    pub(crate) name: String,
    /// Each field changed.
    pub(crate) changes: Vec<ChangePayload>,
    /// The files rewritten.
    pub(crate) files: Vec<FilePayload>,
    /// What to run next.
    pub(crate) next: Vec<NextPayload>,
    /// Whether this was a dry run.
    pub(crate) dry_run: bool,
}

impl UpdatePayload {
    /// The stderr line naming what was written (STD-01 R30).
    pub(crate) fn notice(&self) -> Option<String> {
        if self.dry_run {
            Some(String::from("dry run: nothing was changed"))
        } else if self.changes.is_empty() {
            None
        } else {
            Some(format!(
                "updated {} {} ({}) in the registry and its manifests",
                self.role, self.name, self.id
            ))
        }
    }
}

impl From<&UpdateReport> for UpdatePayload {
    fn from(report: &UpdateReport) -> Self {
        Self {
            role: report.role.as_str(),
            id: report.id.to_string(),
            name: report.name.to_string(),
            changes: report
                .changes
                .iter()
                .map(|change| ChangePayload {
                    field: change.field.clone(),
                    old: change.old.clone(),
                    new: change.new.clone(),
                })
                .collect(),
            files: report.files.iter().map(FilePayload::from).collect(),
            next: report.next.iter().map(NextPayload::from).collect(),
            dry_run: report.dry_run,
        }
    }
}

/// What `remove` did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct RemovePayload {
    /// `hub` or `node`.
    pub(crate) role: &'static str,
    /// Its id.
    pub(crate) id: String,
    /// Its name.
    pub(crate) name: String,
    /// Where it sits; its files stay.
    pub(crate) path: String,
    /// What was forgotten.
    pub(crate) forgotten: Vec<String>,
    /// The files rewritten.
    pub(crate) files: Vec<FilePayload>,
    /// Whether this was a dry run.
    pub(crate) dry_run: bool,
}

impl RemovePayload {
    /// The stderr line naming what was written (STD-01 R30).
    pub(crate) fn notice(&self) -> Option<String> {
        Some(if self.dry_run {
            String::from("dry run: nothing was changed")
        } else {
            format!(
                "forgot {} {} ({}); its files, its constellation.toml and its Orbit workspace stay at {}",
                self.role, self.name, self.id, self.path
            )
        })
    }
}

impl From<&RemoveReport> for RemovePayload {
    fn from(report: &RemoveReport) -> Self {
        Self {
            role: report.role.as_str(),
            id: report.id.to_string(),
            name: report.name.to_string(),
            path: report.path.display().to_string(),
            forgotten: report.forgotten.clone(),
            files: report.files.iter().map(FilePayload::from).collect(),
            dry_run: report.dry_run,
        }
    }
}

/// Count the files by what happened to them.
fn file_counts(files: &[FilePayload]) -> String {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for file in files {
        *counts.entry(file.change).or_default() += 1;
    }
    counts
        .iter()
        .map(|(change, count)| format!("{count} {change}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// `init` or `add`: the summary lines, the steps, the files and the
/// next steps.
pub(super) fn setup_text(setup: &SetupPayload) -> String {
    let mut rows = vec![
        vec![
            String::from(if setup.action == "init" {
                "CREATED"
            } else {
                "REGISTERED"
            }),
            setup.path.clone(),
            match (&setup.template, setup.action) {
                (Some(pin), "init") => format!("from {}, nothing committed", pin.name),
                _ => String::new(),
            },
        ],
        vec![
            String::from("IDENTIFIED"),
            format!("{}  {}", setup.name, setup.id),
            format!("id from {}", setup.id_source),
        ],
        vec![
            String::from("ORBIT"),
            setup.orbit.as_ref().map_or_else(
                || String::from("not operational: Orbit is not bound"),
                |id| format!("bound to {id}"),
            ),
            String::new(),
        ],
    ];
    if let Some(hub) = &setup.hub {
        rows.push(vec![String::from("HUB"), hub.clone(), String::new()]);
    }
    rows.push(vec![
        String::from("STATE"),
        setup.state.to_owned(),
        String::new(),
    ]);
    let mut text = aligned(&rows);
    text.push('\n');
    let mut steps = vec![["STEP", "RESULT", "DETAIL"].map(String::from).to_vec()];
    for step in &setup.steps {
        steps.push(vec![
            step.step.to_owned(),
            step.result.to_owned(),
            or_dash(step.detail.as_deref()),
        ]);
    }
    text.push_str(&aligned(&steps));
    if !setup.files.is_empty() {
        text.push('\n');
        text.push_str(&format!("FILES  {}\n", file_counts(&setup.files)));
        for file in setup
            .files
            .iter()
            .filter(|file| matches!(file.change, "kept" | "replaced" | "would keep"))
        {
            text.push_str(&format!("  {}  {}\n", file.change, file.path));
        }
    }
    if !setup.nodes.is_empty() {
        text.push('\n');
        let mut nodes = vec![
            ["NODE", "RESULT", "PATH", "DETAIL"]
                .map(String::from)
                .to_vec(),
        ];
        for node in &setup.nodes {
            nodes.push(vec![
                node.name.clone(),
                node.result.to_owned(),
                or_dash(node.path.as_deref()),
                or_dash(node.detail.as_deref()),
            ]);
        }
        text.push_str(&aligned(&nodes));
    }
    text.push_str(&next_text(&setup.next));
    text
}

/// The `NEXT` list, or nothing.
fn next_text(next: &[NextPayload]) -> String {
    if next.is_empty() {
        return String::new();
    }
    let mut rows = vec![["NEXT", "WHY"].map(String::from).to_vec()];
    for step in next {
        rows.push(vec![step.command.clone(), step.why.clone()]);
    }
    format!("\n{}", aligned(&rows))
}

/// The state's colour.
fn state_role(state: &str) -> Role {
    if state == "ready" {
        Role::Ok
    } else {
        Role::Active
    }
}

/// `hub list` as a table.
pub(super) fn hub_table(hubs: &[HubRowPayload]) -> Table {
    let mut table = Table::new([
        Column::new("HUB"),
        Column::new("ID"),
        Column::new("DIVISION"),
        Column::new("STATE"),
        Column::new("NODES"),
        Column::new("PARENT"),
        Column::new("PATH"),
    ]);
    for hub in hubs {
        table = table.row([
            Cell::new(&hub.name),
            Cell::new(&hub.id),
            optional(hub.division.as_deref()),
            Cell::new(hub.state).role(state_role(hub.state)),
            Cell::new(hub.nodes.to_string()),
            optional(hub.parent.as_deref()),
            Cell::new(&hub.path),
        ]);
    }
    table
}

/// `node list` as a table.
pub(super) fn node_table(nodes: &[NodeRowPayload]) -> Table {
    let mut table = Table::new([
        Column::new("NODE"),
        Column::new("ID"),
        Column::new("HUB"),
        Column::new("STATE"),
        Column::new("DEPENDS ON"),
        Column::new("PATH"),
    ]);
    for node in nodes {
        let depends = if node.depends_on.is_empty() {
            None
        } else {
            Some(node.depends_on.join(", "))
        };
        table = table.row([
            Cell::new(&node.name),
            Cell::new(&node.id),
            optional(node.hub.as_deref()),
            Cell::new(node.state).role(state_role(node.state)),
            optional(depends.as_deref()),
            Cell::new(&node.path),
        ]);
    }
    table
}

/// References as `name (hub)`, or `-`.
fn refs(list: &[RefPayload]) -> String {
    if list.is_empty() {
        return String::from("-");
    }
    list.iter()
        .map(|reference| {
            let mut text = reference.name.clone();
            if let Some(hub) = &reference.hub {
                text.push_str(&format!(" ({hub})"));
            }
            if !reference.known {
                text.push_str(" [not here]");
            }
            text
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// The failing checks, one line, or `ok`.
pub(super) fn failing(checks: &[CheckPayload]) -> String {
    let failed: Vec<String> = checks
        .iter()
        .filter(|check| !check.ok)
        .map(|check| match &check.detail {
            Some(detail) => format!("{}: {detail}", check.check),
            None => check.check.clone(),
        })
        .collect();
    if failed.is_empty() {
        String::from("ok")
    } else {
        failed.join("; ")
    }
}

/// One workspace, a field per line, then its checks and nodes.
pub(super) fn detail_text(detail: &WorkspacePayload) -> String {
    let field = |name: &str, value: String| vec![name.to_owned(), value];
    let mut rows = vec![
        field("NAME", detail.name.clone()),
        field("ID", detail.id.clone()),
        field("ROLE", detail.role.to_owned()),
        field("STATE", or_dash(detail.state)),
    ];
    if detail.role == "hub" {
        rows.push(field("DIVISION", or_dash(detail.division.as_deref())));
    }
    rows.push(field("HUB", or_dash(detail.hub.as_deref())));
    rows.push(field("PATH", or_dash(detail.path.as_deref())));
    rows.push(field("DESCRIPTION", or_dash(detail.description.as_deref())));
    rows.push(field("REMOTE", or_dash(detail.remote.as_deref())));
    rows.push(field("BRANCH", or_dash(detail.branch.as_deref())));
    rows.push(field(
        "ORBIT",
        match &detail.orbit {
            Some(orbit) if detail.operational => format!("{orbit}, bound"),
            Some(orbit) => format!("{orbit}, not found"),
            None => String::from("not bound"),
        },
    ));
    rows.push(field(
        "TEMPLATE",
        detail.template.as_ref().map_or_else(
            || String::from("-"),
            |pin| format!("{}  {}", pin.name, pin.digest),
        ),
    ));
    rows.push(field("DEPENDS ON", refs(&detail.depends_on)));
    rows.push(field("NEEDED BY", refs(&detail.needed_by)));
    rows.push(field(
        "TOOLS",
        std::iter::once(
            String::from("orbit ")
                + if detail.operational {
                    "ready"
                } else {
                    "pending"
                },
        )
        .chain(
            detail
                .tools
                .iter()
                .map(|tool| format!("{} {}", tool.name, tool.state)),
        )
        .collect::<Vec<_>>()
        .join(", "),
    ));
    if !detail.labels.is_empty() {
        rows.push(field(
            "LABELS",
            detail
                .labels
                .iter()
                .map(|(key, value)| format!("{key}={value}"))
                .collect::<Vec<_>>()
                .join(", "),
        ));
    }
    rows.push(field("CHECKS", failing(&detail.checks)));
    let mut text = aligned(&rows);
    if !detail.nodes.is_empty() {
        text.push('\n');
        text.push_str(&nodes_text(&detail.nodes));
    }
    text
}

/// A Hub's nodes as lined-up rows.
pub(super) fn nodes_text(nodes: &[WorkspacePayload]) -> String {
    let mut rows = vec![
        ["NODE", "STATE", "PATH", "CHECKS"]
            .map(String::from)
            .to_vec(),
    ];
    for node in nodes {
        rows.push(vec![
            node.name.clone(),
            node.state.unwrap_or("not here").to_owned(),
            or_dash(node.path.as_deref()),
            failing(&node.checks),
        ]);
    }
    aligned(&rows)
}

/// `update`'s changes and files.
pub(super) fn update_text(update: &UpdatePayload) -> String {
    if update.changes.is_empty() {
        return format!("{} {}: nothing to change\n", update.role, update.name);
    }
    let mut rows = vec![["FIELD", "FROM", "TO"].map(String::from).to_vec()];
    for change in &update.changes {
        rows.push(vec![
            change.field.clone(),
            or_dash(change.old.as_deref()),
            or_dash(change.new.as_deref()),
        ]);
    }
    let mut text = aligned(&rows);
    for file in &update.files {
        text.push_str(&format!("{}  {}\n", file.change, file.path));
    }
    text.push_str(&next_text(&update.next));
    text
}

/// `remove`'s list.
pub(super) fn remove_text(remove: &RemovePayload) -> String {
    let verb = if remove.dry_run {
        "WOULD FORGET"
    } else {
        "FORGOT"
    };
    let mut rows: Vec<Vec<String>> = remove
        .forgotten
        .iter()
        .map(|line| vec![verb.to_owned(), line.clone()])
        .collect();
    for file in &remove.files {
        rows.push(vec![file.change.to_uppercase(), file.path.clone()]);
    }
    aligned(&rows)
}
