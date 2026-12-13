//! Maps command arguments to apps and payloads; imports error and output.
//!
//! Command dispatch: the noun enum and one module per noun.
//!
//! Each noun maps to exactly one app in `constellation-core`, and lives in its own
//! module with its subcommands, flags, help and handlers; a noun that
//! outgrows one file becomes a directory with one file per verb. Cross-cutting
//! behaviour (the audit log) attaches once, in the kit's chokepoint that
//! every app's `exec` forwards to (STD-02 R24), not here.
//!
//! To add a noun: a module here with its `Args` and `run`, a variant on
//! [`Command`] and its arm in [`run`], its group in `cli::GROUPS`, its
//! payload and view in `output/`, and one line per verb in `mcp::tools`.

mod catalog;
mod common;
mod init;
mod plugin;
mod status;
mod tool;

use clap::Subcommand;
use constellation_core::{AuditWarning, Error, Origin, Runtime};

use crate::output::Output;

pub(crate) use catalog::{
    CatalogAddArgs, CatalogCommand, CatalogFetchArgs, CatalogListArgs, CatalogNameArgs,
    CatalogRemoveArgs,
};
pub(crate) use init::InitArgs;
pub(crate) use plugin::{
    PluginChangeArgs, PluginCommand, PluginListArgs, PluginSearchArgs, PluginShowArgs,
    PluginUninstallArgs,
};
pub(crate) use status::StatusArgs;
pub(crate) use tool::{
    InstallArgs, ToolCommand, ToolListArgs, ToolNameArgs, UninstallArgs, UpgradeArgs,
};

/// Top-level nouns.
#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// Create the home directory, its registry and the guide skill
    #[command(after_help = init::INIT_EXAMPLES)]
    Init(InitArgs),
    /// Show what exists and what to do next
    #[command(after_help = status::STATUS_EXAMPLES)]
    Status(StatusArgs),
    /// Install, inspect and remove Orbit, Canon, Scribe and Formation
    #[command(subcommand, after_help = tool::TOOL_EXAMPLES)]
    Tool(ToolCommand),
    /// Add, fetch and remove the plugin catalogs this machine reads
    #[command(subcommand, after_help = catalog::CATALOG_EXAMPLES)]
    Catalog(CatalogCommand),
    /// Find, inspect and install plugins for the tools
    #[command(subcommand, after_help = plugin::PLUGIN_EXAMPLES)]
    Plugin(PluginCommand),
}

/// Run one command against `runtime` for the client `origin`, render its
/// outcome with `finish`, then settle its audit record: the line follows the
/// output, and a line that could not be written comes back as the warning.
pub(crate) fn run<R>(
    command: Command,
    runtime: &Runtime,
    origin: &Origin,
    finish: impl FnOnce(Result<Output, Error>) -> R,
) -> (R, Option<AuditWarning>) {
    match command {
        Command::Init(args) => init::run(args, runtime, origin, finish),
        Command::Status(args) => status::run(args, runtime, origin, finish),
        Command::Tool(command) => tool::run(command, runtime, origin, finish),
        Command::Catalog(command) => catalog::run(command, runtime, origin, finish),
        Command::Plugin(command) => plugin::run(command, runtime, origin, finish),
    }
}
