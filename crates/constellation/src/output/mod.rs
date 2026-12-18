//! Renders payloads and command views through the kit; imports error.
//!
//! The output layer: what this program shows, written through the kit.
//!
//! The mechanism is cw-cli's: one terminal decision ([`Terminal`]), the sink
//! that is the only path to stdout and stderr ([`Sink`]), error rendering
//! with the exit code from the error's kind ([`Sink::report`]), and the
//! table layout. stdout carries the payload and nothing else; notices,
//! warnings and errors go to stderr in every mode (STD-01 R12), and a closed
//! reader ends the writes, not the command (STD-01 R13). What stays here is
//! the program's own: its payloads, each command's human view (a table, or
//! the detail text of one record), and the colour role of each value.
//! `text` lines up the columns of a detail view; it imports nothing here,
//! so every view and `common` may use it.

mod catalog;
mod common;
mod init;
mod next;
mod plugin;
mod status;
mod template;
mod text;
mod tool;
mod workspace;

pub(crate) use catalog::{
    CatalogAddPayload, CatalogDetailPayload, CatalogFetchPayload, CatalogRemovePayload,
    CatalogRowPayload, ListedPayload,
};
pub(crate) use common::error::{fail, finish_parse_error};
pub(crate) use common::payload::{Output, Payload};
pub(crate) use common::render::{audit_warning, completion_scripts, finish, finish_completions};
pub(crate) use common::terminal::{decide, sink};
pub(crate) use init::InitPayload;
pub(crate) use plugin::{
    PluginChangePayload, PluginDetailPayload, PluginListPayload, PluginSearchPayload,
    PluginUninstallPayload,
};
pub(crate) use status::StatusPayload;
pub(crate) use template::{
    TemplateDetailPayload, TemplateRegisterPayload, TemplateRemovePayload, TemplateRowPayload,
};
pub(crate) use tool::{
    InstallPayload, ToolDetailPayload, ToolRowPayload, UninstallPayload, UpgradePayload,
};
pub(crate) use workspace::{
    HubRowPayload, NodeRowPayload, RemovePayload, SetupPayload, UpdatePayload, WorkspacePayload,
};

#[cfg(test)]
mod tests;
