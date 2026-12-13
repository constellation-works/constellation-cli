//! The machine-output contract (STD-01 R6, R10, R11).
//!
//! Every rendering — table, tab-separated, JSON — is derived from these
//! structs, so the human and machine views cannot disagree about what exists.
//! The JSON field names and types are a public contract: renaming, removing
//! or retyping one is a breaking change, pinned by the output goldens. This
//! shape is deliberately separate from the store's persisted document.

use serde::Serialize;

use crate::output::catalog::{
    CatalogAddPayload, CatalogDetailPayload, CatalogFetchPayload, CatalogRemovePayload,
    CatalogRowPayload, ListedPayload,
};
use crate::output::init::InitPayload;
use crate::output::plugin::{
    PluginChangePayload, PluginDetailPayload, PluginListPayload, PluginSearchPayload,
    PluginUninstallPayload,
};
use crate::output::status::StatusPayload;
use crate::output::tool::{
    InstallPayload, ToolDetailPayload, ToolRowPayload, UninstallPayload, UpgradePayload,
};

/// What a command produced, before rendering: the payload for stdout and
/// the lines for stderr.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Output {
    /// What goes to stdout.
    pub(crate) payload: Payload,
    /// One stderr line, printed in every mode when present (STD-01 R12):
    /// for a write, the record and the file it went to (R30); for a list,
    /// what was searched when nothing matched (R16) or that it was cut
    /// (R34).
    pub(crate) notice: Option<String>,
    /// One stderr warning per bad record isolated while reading the store.
    pub(crate) warnings: Vec<String>,
}

impl Output {
    /// `payload` with no notice and no warning.
    pub(crate) fn new(payload: Payload) -> Self {
        Self {
            payload,
            notice: None,
            warnings: Vec::new(),
        }
    }
}

/// The payload a command produced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Payload {
    /// What `init` did.
    Init(InitPayload),
    /// What exists and what to do next.
    Status(StatusPayload),
    /// Every tool.
    Tools(Vec<ToolRowPayload>),
    /// One tool in full.
    Tool(ToolDetailPayload),
    /// What `tool install` did.
    Install(InstallPayload),
    /// What `tool upgrade` did.
    Upgrade(UpgradePayload),
    /// What `tool uninstall` did.
    Uninstall(UninstallPayload),
    /// Every known catalog.
    Catalogs(Vec<CatalogRowPayload>),
    /// The official catalog's listed directory.
    Listed(Vec<ListedPayload>),
    /// One catalog in full.
    Catalog(CatalogDetailPayload),
    /// What `catalog add` did.
    CatalogAdd(CatalogAddPayload),
    /// What `catalog fetch` did.
    CatalogFetch(CatalogFetchPayload),
    /// What `catalog remove` did.
    CatalogRemove(CatalogRemovePayload),
    /// What `plugin search` found.
    PluginSearch(PluginSearchPayload),
    /// One plugin in full.
    Plugin(Box<PluginDetailPayload>),
    /// What `plugin install` or `plugin upgrade` did.
    PluginChange(Box<PluginChangePayload>),
    /// What `plugin uninstall` did.
    PluginUninstall(PluginUninstallPayload),
    /// Every plugin installed.
    PluginList(PluginListPayload),
}

impl Payload {
    /// What `--json` prints for this payload, and what an MCP tool returns:
    /// one value, so the two surfaces cannot disagree (STD-01 R6, R10).
    pub(crate) fn json(&self) -> Json<'_> {
        match self {
            Self::Init(init) => Json::Init(init),
            Self::Status(status) => Json::Status(status),
            Self::Tools(tools) => Json::Tools { tools },
            Self::Tool(tool) => Json::Tool(tool),
            Self::Install(install) => Json::Install(install),
            Self::Upgrade(upgrade) => Json::Upgrade(upgrade),
            Self::Uninstall(uninstall) => Json::Uninstall(uninstall),
            Self::Catalogs(catalogs) => Json::Catalogs { catalogs },
            Self::Listed(listed) => Json::Listed { listed },
            Self::Catalog(catalog) => Json::Catalog(catalog),
            Self::CatalogAdd(add) => Json::CatalogAdd(add),
            Self::CatalogFetch(fetch) => Json::CatalogFetch(fetch),
            Self::CatalogRemove(remove) => Json::CatalogRemove(remove),
            Self::PluginSearch(search) => Json::PluginSearch(search),
            Self::Plugin(plugin) => Json::Plugin(plugin),
            Self::PluginChange(change) => Json::PluginChange(change),
            Self::PluginUninstall(uninstall) => Json::PluginUninstall(uninstall),
            Self::PluginList(list) => Json::PluginList(list),
        }
    }
}

/// A payload's machine form: each variant serializes as its own shape.
#[derive(Debug, Serialize)]
#[serde(untagged)]
pub(crate) enum Json<'a> {
    /// The `init` report.
    Init(&'a InitPayload),
    /// The status object.
    Status(&'a StatusPayload),
    /// The tool list, under `tools`.
    Tools {
        /// Every tool.
        tools: &'a [ToolRowPayload],
    },
    /// One tool.
    Tool(&'a ToolDetailPayload),
    /// The `tool install` report.
    Install(&'a InstallPayload),
    /// The `tool upgrade` report.
    Upgrade(&'a UpgradePayload),
    /// The `tool uninstall` report.
    Uninstall(&'a UninstallPayload),
    /// The catalog list, under `catalogs`.
    Catalogs {
        /// Every known catalog.
        catalogs: &'a [CatalogRowPayload],
    },
    /// The listed directory, under `listed`.
    Listed {
        /// Every listed catalog.
        listed: &'a [ListedPayload],
    },
    /// One catalog.
    Catalog(&'a CatalogDetailPayload),
    /// The `catalog add` report.
    CatalogAdd(&'a CatalogAddPayload),
    /// The `catalog fetch` report.
    CatalogFetch(&'a CatalogFetchPayload),
    /// The `catalog remove` report.
    CatalogRemove(&'a CatalogRemovePayload),
    /// The `plugin search` results.
    PluginSearch(&'a PluginSearchPayload),
    /// One plugin.
    Plugin(&'a PluginDetailPayload),
    /// The `plugin install` or `plugin upgrade` report.
    PluginChange(&'a PluginChangePayload),
    /// The `plugin uninstall` report.
    PluginUninstall(&'a PluginUninstallPayload),
    /// The `plugin list` report.
    PluginList(&'a PluginListPayload),
}
