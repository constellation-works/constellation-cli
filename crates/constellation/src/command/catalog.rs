//! The `catalog` noun: its subcommands, their flags and help, and their
//! handlers. A handler maps the parsed arguments to the `catalog` app's
//! `Command`, calls `app::catalog::exec`, and turns the `Outcome` into a
//! payload (STD-02 R2); rendering happens later, in `output`.

use clap::{Args, Subcommand};
use constellation_core::app::catalog::{self, AddResult, FetchResult, Outcome};
use constellation_core::contract::CatalogName;
use constellation_core::{AuditWarning, Error, Origin, Runtime};
use cw_mcp::schemars::JsonSchema;
use serde::Deserialize;

use crate::command::common::input;
use crate::output::{
    CatalogAddPayload, CatalogDetailPayload, CatalogFetchPayload, CatalogRemovePayload,
    CatalogRowPayload, ListedPayload, Output, Payload,
};

pub(super) const CATALOG_EXAMPLES: &str = "\
Examples:
  constellation catalog fetch official
  constellation catalog list --listed
  constellation catalog add acme https://example.com/acme/plugins.git
  constellation catalog list

A catalog is data: it is fetched with Git and nothing in it is ever run.
The catalog named official is built in.";

const ADD_EXAMPLES: &str = "\
Examples:
  constellation catalog add acme https://example.com/acme/plugins.git --dry-run
  constellation catalog add acme https://example.com/acme/plugins.git

The name is yours to choose, and official is reserved. --dry-run is how an
author checks a catalog before publishing it, from a URL or an absolute
path: every entry it would reject, and the digest each version should carry.";

const LIST_EXAMPLES: &str = "\
Examples:
  constellation catalog list
  constellation catalog list --listed
  constellation catalog list --json | jq -r '.catalogs[].name'";

const SHOW_EXAMPLES: &str = "\
Examples:
  constellation catalog show official
  constellation catalog show acme --json";

const FETCH_EXAMPLES: &str = "\
Examples:
  constellation catalog fetch
  constellation catalog fetch official
  constellation catalog fetch acme --dry-run

A catalog changes only here. A failed fetch keeps what was fetched before.";

const REMOVE_EXAMPLES: &str = "\
Examples:
  constellation catalog remove acme --dry-run
  constellation catalog remove acme --confirm
  constellation catalog add acme https://example.com/acme/plugins.git

Refused while plugins installed from it are recorded. Adding it again
fetches it afresh.";

/// Verbs on the `catalog` noun.
#[derive(Debug, Subcommand)]
pub(crate) enum CatalogCommand {
    // Declaration order is the completion contract; display_order controls help.
    /// Add a third-party plugin catalog under a name you choose, and fetch it
    #[command(display_order = 2, after_help = ADD_EXAMPLES)]
    Add(CatalogAddArgs),
    /// List the known catalogs, or the official catalog's listed directory
    #[command(display_order = 0, after_help = LIST_EXAMPLES)]
    List(CatalogListArgs),
    /// Show one catalog: where it comes from, its commit and its plugins
    #[command(display_order = 1, after_help = SHOW_EXAMPLES)]
    Show(CatalogNameArgs),
    /// Fetch one catalog again, or every known one
    #[command(display_order = 3, after_help = FETCH_EXAMPLES)]
    Fetch(CatalogFetchArgs),
    /// Forget a third-party catalog and delete its fetched data
    #[command(display_order = 4, after_help = REMOVE_EXAMPLES)]
    Remove(CatalogRemoveArgs),
}

/// Arguments to `catalog add`, and the `catalog_add` tool's input.
#[derive(Debug, Args, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "cw_mcp::schemars")]
pub(crate) struct CatalogAddArgs {
    /// The name to give the catalog: lowercase letters, digits and hyphens; not official
    #[arg(value_name = "NAME")]
    #[serde(deserialize_with = "input::parsed")]
    #[schemars(with = "String")]
    pub(crate) name: CatalogName,

    /// The catalog's Git address, or an absolute path to a local repository
    #[arg(value_name = "URL")]
    pub(crate) url: String,

    /// Check every entry and print each version's digest; record nothing [default: false]
    #[arg(long)]
    #[serde(default)]
    pub(crate) dry_run: bool,
}

/// Arguments to `catalog list`, and the `catalog_list` tool's input.
#[derive(Debug, Args, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "cw_mcp::schemars")]
pub(crate) struct CatalogListArgs {
    /// List the third-party catalogs the official one names instead [default: false]
    #[arg(long)]
    #[serde(default)]
    pub(crate) listed: bool,
}

/// Arguments to `catalog show`, and the `catalog_show` tool's input.
#[derive(Debug, Args, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "cw_mcp::schemars")]
pub(crate) struct CatalogNameArgs {
    /// The catalog to show
    #[arg(value_name = "NAME")]
    #[serde(deserialize_with = "input::parsed")]
    #[schemars(with = "String")]
    pub(crate) name: CatalogName,
}

/// Arguments to `catalog fetch`, and the `catalog_fetch` tool's input.
#[derive(Debug, Args, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "cw_mcp::schemars")]
pub(crate) struct CatalogFetchArgs {
    /// The catalog to fetch [default: every known catalog]
    #[arg(value_name = "NAME")]
    #[serde(default, deserialize_with = "input::parsed_option")]
    #[schemars(with = "Option<String>")]
    pub(crate) name: Option<CatalogName>,

    /// Report what would be fetched and fetch nothing [default: false]
    #[arg(long)]
    #[serde(default)]
    pub(crate) dry_run: bool,
}

/// Arguments to `catalog remove`, and the `catalog_remove` tool's input.
#[derive(Debug, Args, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "cw_mcp::schemars")]
pub(crate) struct CatalogRemoveArgs {
    /// The catalog to remove
    #[arg(value_name = "NAME")]
    #[serde(deserialize_with = "input::parsed")]
    #[schemars(with = "String")]
    pub(crate) name: CatalogName,

    /// Remove it; required, since its fetched data is deleted [default: false]
    #[arg(long)]
    #[serde(default)]
    pub(crate) confirm: bool,

    /// Report what would be removed and change nothing [default: false]
    #[arg(long)]
    #[serde(default)]
    pub(crate) dry_run: bool,
}

/// Run one `catalog` verb through the `catalog` app, pass the payload to
/// `finish`, then settle the audit record.
pub(super) fn run<R>(
    command: CatalogCommand,
    runtime: &Runtime,
    origin: &Origin,
    finish: impl FnOnce(Result<Output, Error>) -> R,
) -> (R, Option<AuditWarning>) {
    let (outcome, audit) = catalog::exec(runtime, origin, app_command(command)).into_parts();
    let rendered = finish(outcome.map(output));
    (rendered, audit.settle())
}

/// The parsed arguments as the app's command.
fn app_command(command: CatalogCommand) -> catalog::Command {
    match command {
        CatalogCommand::Add(args) => catalog::Command::Add {
            name: args.name,
            url: args.url,
            dry_run: args.dry_run,
        },
        CatalogCommand::List(args) => catalog::Command::List {
            listed: args.listed,
        },
        CatalogCommand::Show(args) => catalog::Command::Show { name: args.name },
        CatalogCommand::Fetch(args) => catalog::Command::Fetch {
            name: args.name,
            dry_run: args.dry_run,
        },
        CatalogCommand::Remove(args) => catalog::Command::Remove {
            name: args.name,
            confirm: args.confirm,
            dry_run: args.dry_run,
        },
    }
}

/// The app's outcome as the payload every output mode renders, with the
/// line that names what was written (STD-01 R30).
fn output(outcome: Outcome) -> Output {
    match outcome {
        Outcome::Added(report) => {
            let notice = match report.result {
                AddResult::Added => Some(format!(
                    "added catalog {} from {} at {}",
                    report.name, report.url, report.contents.revision
                )),
                AddResult::Checked => Some(String::from("dry run: nothing was recorded")),
                AddResult::Unchanged => None,
            };
            Output {
                notice,
                ..Output::new(Payload::CatalogAdd(CatalogAddPayload::from(&*report)))
            }
        }
        Outcome::Listed(catalogs) => Output::new(Payload::Catalogs(
            catalogs.items.iter().map(CatalogRowPayload::from).collect(),
        ))
        .with_rejected(&catalogs.rejected),
        Outcome::ListedDirectory(rows) => {
            let notice = rows
                .items
                .is_empty()
                .then(|| String::from("the official catalog lists no third-party catalog"));
            Output {
                notice,
                ..Output::new(Payload::Listed(
                    rows.items.iter().map(ListedPayload::from).collect(),
                ))
            }
            .with_rejected(&rows.rejected)
        }
        Outcome::Shown(status) => {
            Output::new(Payload::Catalog(CatalogDetailPayload::from(&*status)))
        }
        Outcome::Fetched(items) => {
            let fetched: Vec<String> = items
                .iter()
                .filter(|item| item.result == FetchResult::Fetched)
                .map(|item| item.name.to_string())
                .collect();
            let notice = if items
                .iter()
                .any(|item| item.result == FetchResult::WouldFetch)
            {
                Some(String::from("dry run: nothing was fetched"))
            } else if fetched.is_empty() {
                None
            } else {
                Some(format!("fetched {}", fetched.join(", ")))
            };
            Output {
                notice,
                ..Output::new(Payload::CatalogFetch(CatalogFetchPayload::from(&items[..])))
            }
        }
        Outcome::Removed(report) => {
            let notice = if report.dry_run {
                Some(String::from("dry run: nothing was removed"))
            } else {
                Some(format!(
                    "removed catalog {} and its fetched data",
                    report.name
                ))
            };
            Output {
                notice,
                ..Output::new(Payload::CatalogRemove(CatalogRemovePayload::from(&report)))
            }
        }
    }
}
