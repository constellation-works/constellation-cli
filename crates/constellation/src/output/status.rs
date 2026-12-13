//! The `status` payload and its human view: the home directory, the tools,
//! then what to run next.

use constellation_core::app::home::HomeStatus;
use constellation_core::app::status::Report;
use serde::Serialize;

use crate::output::catalog::CatalogRowPayload;
use crate::output::next::NextPayload;
use crate::output::plugin::InstalledPayload;
use crate::output::text::{aligned, or_dash};
use crate::output::tool::ToolRowPayload;
use crate::output::workspace::{WorkspacePayload, failing, nodes_text};

/// What exists and what to do next, as every output mode sees it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct StatusPayload {
    /// The home directory.
    pub(crate) home: HomePayload,
    /// The four tools.
    pub(crate) tools: Vec<ToolRowPayload>,
    /// The plugin catalogs added or fetched; their contents are not read.
    pub(crate) catalogs: Vec<CatalogRowPayload>,
    /// The plugins this CLI installed.
    pub(crate) plugins: Vec<InstalledPayload>,
    /// Every Hub, with its nodes and their checks.
    pub(crate) hubs: Vec<WorkspacePayload>,
    /// Every workspace in no Hub.
    pub(crate) unattached: Vec<WorkspacePayload>,
    /// What to run next, what unblocks the most first.
    pub(crate) next: Vec<NextPayload>,
}

impl From<&Report> for StatusPayload {
    fn from(report: &Report) -> Self {
        Self {
            home: HomePayload::from(&report.home),
            tools: report.tools.iter().map(ToolRowPayload::from).collect(),
            catalogs: report
                .plugins
                .catalogs
                .iter()
                .map(CatalogRowPayload::from)
                .collect(),
            plugins: report
                .plugins
                .installed
                .iter()
                .map(InstalledPayload::from)
                .collect(),
            hubs: report.hubs.iter().map(WorkspacePayload::from).collect(),
            unattached: report
                .unattached
                .iter()
                .map(WorkspacePayload::from)
                .collect(),
            next: report.next.iter().map(NextPayload::from).collect(),
        }
    }
}

/// The home directory's part of `status`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct HomePayload {
    /// Where it is.
    pub(crate) path: String,
    /// `absent`, `incomplete` or `ready`.
    pub(crate) state: &'static str,
    /// Whether `PATH` holds the CLI's programs.
    pub(crate) bin_on_path: bool,
    /// What `init` would still make.
    pub(crate) missing: Vec<String>,
}

impl From<&HomeStatus> for HomePayload {
    fn from(home: &HomeStatus) -> Self {
        Self {
            path: home.path.display().to_string(),
            state: home.state.as_str(),
            bin_on_path: home.bin_on_path,
            missing: home.missing.clone(),
        }
    }
}

/// The home line, the tools and the `NEXT` list, each lined up.
pub(super) fn to_text(status: &StatusPayload) -> String {
    let on_path = if status.home.bin_on_path {
        "bin on PATH"
    } else {
        "bin not on PATH"
    };
    let mut text = aligned(&[vec![
        String::from("HOME"),
        status.home.path.clone(),
        status.home.state.to_owned(),
        on_path.to_owned(),
    ]]);
    text.push('\n');
    let mut rows = vec![
        ["TOOL", "STATE", "VERSION", "SOURCE", "VERIFIED"]
            .map(String::from)
            .to_vec(),
    ];
    for tool in &status.tools {
        rows.push(vec![
            tool.name.to_owned(),
            tool.state.to_owned(),
            or_dash(tool.version.as_deref()),
            or_dash(tool.source_label.as_deref()),
            or_dash(tool.verified.as_deref()),
        ]);
    }
    text.push_str(&aligned(&rows));
    text.push('\n');
    if !status.catalogs.is_empty() {
        let mut rows = vec![["CATALOG", "ORIGIN", "STATE"].map(String::from).to_vec()];
        for catalog in &status.catalogs {
            rows.push(vec![
                catalog.name.clone(),
                catalog.origin.to_owned(),
                catalog.state.to_owned(),
            ]);
        }
        text.push_str(&aligned(&rows));
        text.push('\n');
    }
    if !status.plugins.is_empty() {
        let mut rows = vec![
            ["PLUGIN", "NAMESPACE", "VERSION"]
                .map(String::from)
                .to_vec(),
        ];
        for plugin in &status.plugins {
            rows.push(vec![
                plugin.plugin.clone(),
                plugin.namespace.clone(),
                plugin.version.clone(),
            ]);
        }
        text.push_str(&aligned(&rows));
        text.push('\n');
    }
    if !status.hubs.is_empty() {
        let mut rows = vec![
            ["HUB", "STATE", "DIVISION", "PATH", "CHECKS"]
                .map(String::from)
                .to_vec(),
        ];
        for hub in &status.hubs {
            rows.push(vec![
                hub.name.clone(),
                or_dash(hub.state),
                or_dash(hub.division.as_deref()),
                or_dash(hub.path.as_deref()),
                failing(&hub.checks),
            ]);
        }
        text.push_str(&aligned(&rows));
        text.push('\n');
        for hub in status.hubs.iter().filter(|hub| !hub.nodes.is_empty()) {
            text.push_str(&format!("{}:\n", hub.name));
            text.push_str(&nodes_text(&hub.nodes));
            text.push('\n');
        }
    }
    if !status.unattached.is_empty() {
        text.push_str("In no Hub:\n");
        text.push_str(&nodes_text(&status.unattached));
        text.push('\n');
    }
    if status.next.is_empty() {
        text.push_str("NEXT  nothing to do\n");
        return text;
    }
    let mut rows = vec![["NEXT", "WHY"].map(String::from).to_vec()];
    for next in &status.next {
        rows.push(vec![next.command.clone(), next.why.clone()]);
    }
    text.push_str(&aligned(&rows));
    text
}
