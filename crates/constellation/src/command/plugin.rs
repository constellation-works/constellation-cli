//! The `plugin` noun: its subcommands, their flags and help, and their
//! handlers. A handler maps the parsed arguments to the `plugin` app's
//! `Command`, calls `app::plugin::exec`, and turns the `Outcome` into a
//! payload (STD-02 R2); rendering happens later, in `output`.

use clap::{Args, Subcommand};
use constellation_core::app::plugin::{self, Change, ChangeResult, Outcome};
use constellation_core::contract::{CatalogName, Digest, PluginRef, Version};
use constellation_core::{AuditWarning, Error, Origin, Runtime};
use cw_mcp::schemars::JsonSchema;
use serde::Deserialize;

use crate::command::common::input;
use crate::output::{
    Output, Payload, PluginChangePayload, PluginDetailPayload, PluginListPayload,
    PluginSearchPayload, PluginUninstallPayload,
};

pub(super) const PLUGIN_EXAMPLES: &str = "\
Examples:
  constellation plugin search notes
  constellation plugin show acme/release-notes
  constellation plugin show release-notes --source
  constellation plugin install acme/release-notes
  constellation plugin list

A plugin's full name is <catalog>/<plugin>; a bare name means the official
catalog's. Installing hands verified bytes to the tool and stops: enabling
the plugin and granting it anything is the tool's own step.";

const SEARCH_EXAMPLES: &str = "\
Examples:
  constellation plugin search
  constellation plugin search notes
  constellation plugin search --catalog acme --json

Reads the fetched catalogs only; catalog fetch updates them.";

const SHOW_EXAMPLES: &str = "\
Examples:
  constellation plugin show release-notes
  constellation plugin show acme/release-notes --version 1.2.0
  constellation plugin show acme/release-notes --source

--source fetches the pinned commit into staging/, computes its digest and
compares its manifest with the entry. Nothing in it runs.";

const INSTALL_EXAMPLES: &str = "\
Examples:
  constellation plugin show acme/release-notes
  constellation plugin install acme/release-notes

Without --confirm it prints the record and the steps and installs nothing.
To install, pass the digest you inspected and confirm:
plugin install acme/release-notes --digest sha256:<hex> --confirm. If the
catalog has changed since, nothing is installed. The plugin stays disabled
until you enable it in the tool with the grants you choose.";

const UPGRADE_EXAMPLES: &str = "\
Examples:
  constellation plugin list
  constellation catalog fetch

Then, for a plugin the list shows, plugin upgrade <catalog>/<plugin> prints
the newer version's record and steps, and with --digest sha256:<hex>
--confirm hands it to the tool. Orbit disables a plugin whose new version
asks for more than you granted.";

const UNINSTALL_EXAMPLES: &str = "\
Examples:
  constellation plugin uninstall acme/release-notes --dry-run
  constellation plugin uninstall acme/release-notes --confirm";

const LIST_EXAMPLES: &str = "\
Examples:
  constellation plugin list
  constellation plugin list --json | jq -r '.installed[].plugin'";

/// Verbs on the `plugin` noun.
#[derive(Debug, Subcommand)]
pub(crate) enum PluginCommand {
    // Declaration order is the completion contract; display_order controls help.
    /// Search the fetched catalogs for plugins
    #[command(display_order = 2, after_help = SEARCH_EXAMPLES)]
    Search(PluginSearchArgs),
    /// Show what a plugin is and what it asks for, before installing it
    #[command(display_order = 1, after_help = SHOW_EXAMPLES, disable_version_flag = true)]
    Show(PluginShowArgs),
    /// Hand a plugin's verified bytes to its tool, disabled
    #[command(display_order = 3, after_help = INSTALL_EXAMPLES, disable_version_flag = true)]
    Install(PluginChangeArgs),
    /// Hand a newer version of an installed plugin to its tool
    #[command(display_order = 4, after_help = UPGRADE_EXAMPLES, disable_version_flag = true)]
    Upgrade(PluginChangeArgs),
    /// Remove a plugin this CLI installed, with its tool's own removal
    #[command(display_order = 5, after_help = UNINSTALL_EXAMPLES)]
    Uninstall(PluginUninstallArgs),
    /// List the plugins this CLI installed and those the tool holds
    #[command(display_order = 0, after_help = LIST_EXAMPLES)]
    List(PluginListArgs),
}

/// Arguments to `plugin search`, and the `plugin_search` tool's input.
#[derive(Debug, Args, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "cw_mcp::schemars")]
pub(crate) struct PluginSearchArgs {
    /// Text to find in a plugin's name, namespace or summary [default: every plugin]
    #[arg(value_name = "QUERY")]
    #[serde(default)]
    pub(crate) query: Option<String>,

    /// Search only this catalog [default: every fetched catalog]
    #[arg(long, value_name = "NAME")]
    #[serde(default, deserialize_with = "input::parsed_option")]
    #[schemars(with = "Option<String>")]
    pub(crate) catalog: Option<CatalogName>,
}

/// Arguments to `plugin show`, and the `plugin_show` tool's input.
#[derive(Debug, Args, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "cw_mcp::schemars")]
pub(crate) struct PluginShowArgs {
    /// The plugin, as <catalog>/<plugin>, or a bare name in the official catalog
    #[arg(value_name = "PLUGIN")]
    #[serde(deserialize_with = "input::parsed")]
    #[schemars(with = "String")]
    pub(crate) plugin: PluginRef,

    /// The version to show [default: the newest that suits this machine]
    #[arg(long, value_name = "VERSION")]
    #[serde(default, deserialize_with = "input::parsed_option")]
    #[schemars(with = "Option<String>")]
    pub(crate) version: Option<Version>,

    /// Fetch the pinned source and compare it with the entry [default: false]
    #[arg(long)]
    #[serde(default)]
    pub(crate) source: bool,
}

/// Arguments to `plugin install` and `plugin upgrade`, and the
/// `plugin_install` and `plugin_upgrade` tools' input.
#[derive(Debug, Args, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "cw_mcp::schemars")]
pub(crate) struct PluginChangeArgs {
    /// The plugin, as <catalog>/<plugin>, or a bare name in the official catalog
    #[arg(value_name = "PLUGIN")]
    #[serde(deserialize_with = "input::parsed")]
    #[schemars(with = "String")]
    pub(crate) plugin: PluginRef,

    /// The version to hand over [default: the newest that suits this machine]
    #[arg(long, value_name = "VERSION")]
    #[serde(default, deserialize_with = "input::parsed_option")]
    #[schemars(with = "Option<String>")]
    pub(crate) version: Option<Version>,

    /// The sha256:<hex> you inspected; required with --confirm [default: none]
    #[arg(long, value_name = "DIGEST")]
    #[serde(default, deserialize_with = "input::parsed_option")]
    #[schemars(with = "Option<String>")]
    pub(crate) digest: Option<Digest>,

    /// Hand it over; else only print the record and steps [default: false]
    #[arg(long)]
    #[serde(default)]
    pub(crate) confirm: bool,
}

/// Arguments to `plugin uninstall`, and the `plugin_uninstall` tool's input.
#[derive(Debug, Args, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "cw_mcp::schemars")]
pub(crate) struct PluginUninstallArgs {
    /// The plugin, as <catalog>/<plugin>, or a bare name in the official catalog
    #[arg(value_name = "PLUGIN")]
    #[serde(deserialize_with = "input::parsed")]
    #[schemars(with = "String")]
    pub(crate) plugin: PluginRef,

    /// Remove it; required, since the tool deletes it [default: false]
    #[arg(long)]
    #[serde(default)]
    pub(crate) confirm: bool,

    /// Report what would be removed and change nothing [default: false]
    #[arg(long)]
    #[serde(default)]
    pub(crate) dry_run: bool,
}

/// Arguments to `plugin list`, and the `plugin_list` tool's input: none of
/// its own.
#[derive(Debug, Args, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "cw_mcp::schemars")]
pub(crate) struct PluginListArgs {}

/// The command a plan was for.
#[derive(Clone, Copy)]
enum PlanVerb {
    /// `plugin install`.
    Install,
    /// `plugin upgrade`.
    Upgrade,
}

/// Run one `plugin` verb through the `plugin` app, pass the payload to
/// `finish`, then settle the audit record.
pub(super) fn run<R>(
    command: PluginCommand,
    runtime: &Runtime,
    origin: &Origin,
    finish: impl FnOnce(Result<Output, Error>) -> R,
) -> (R, Option<AuditWarning>) {
    let verb = if matches!(command, PluginCommand::Upgrade(_)) {
        PlanVerb::Upgrade
    } else {
        PlanVerb::Install
    };
    let (outcome, audit) = plugin::exec(runtime, origin, app_command(command)).into_parts();
    let rendered = finish(outcome.map(|outcome| output(outcome, verb)));
    (rendered, audit.settle())
}

/// The parsed arguments as the app's command.
fn app_command(command: PluginCommand) -> plugin::Command {
    let change = |args: PluginChangeArgs| Change {
        plugin: args.plugin,
        version: args.version,
        digest: args.digest,
        confirm: args.confirm,
    };
    match command {
        PluginCommand::Search(args) => plugin::Command::Search {
            query: args.query,
            catalog: args.catalog,
        },
        PluginCommand::Show(args) => plugin::Command::Show {
            plugin: args.plugin,
            version: args.version,
            source: args.source,
        },
        PluginCommand::Install(args) => plugin::Command::Install(change(args)),
        PluginCommand::Upgrade(args) => plugin::Command::Upgrade(change(args)),
        PluginCommand::Uninstall(args) => plugin::Command::Uninstall {
            plugin: args.plugin,
            confirm: args.confirm,
            dry_run: args.dry_run,
        },
        PluginCommand::List(_args) => plugin::Command::List,
    }
}

/// The app's outcome as the payload every output mode renders, with the
/// line that names what was written (STD-01 R30). `verb` is the command the
/// user ran, for the notice of a plan.
fn output(outcome: Outcome, verb: PlanVerb) -> Output {
    match outcome {
        Outcome::Found(report) => {
            let payload = PluginSearchPayload::from(&report);
            let notice = payload.notice();
            Output {
                notice,
                ..Output::new(Payload::PluginSearch(payload))
            }
        }
        Outcome::Shown(detail) => {
            let notice = detail.source.as_ref().map(|source| {
                format!(
                    "fetched the pinned source into {}; it is safe to delete",
                    source.staged.display()
                )
            });
            Output {
                notice,
                ..Output::new(Payload::Plugin(Box::new(PluginDetailPayload::from(
                    &*detail,
                ))))
            }
        }
        Outcome::Changed(report) => {
            let detail = &report.detail;
            let notice = match report.result {
                ChangeResult::Planned => Some(match verb {
                    PlanVerb::Install => String::from(
                        "nothing was installed; pass --digest and --confirm to install",
                    ),
                    PlanVerb::Upgrade => {
                        String::from("nothing was upgraded; pass --digest and --confirm to upgrade")
                    }
                }),
                ChangeResult::Installed | ChangeResult::Upgraded | ChangeResult::Recorded => {
                    Some(format!(
                        "{} {} {} {} into {} as {}, disabled; recorded in registry.db",
                        report.result.as_str(),
                        detail.plugin,
                        detail.version.version,
                        detail.version.digest,
                        detail.entry.tool,
                        detail.entry.namespace
                    ))
                }
                ChangeResult::Unchanged => None,
            };
            Output {
                notice,
                ..Output::new(Payload::PluginChange(Box::new(PluginChangePayload::from(
                    &*report,
                ))))
            }
        }
        Outcome::Uninstalled(report) => {
            let notice = match (report.removed, report.dry_run) {
                (true, true) => Some(String::from("dry run: nothing was removed")),
                (true, false) => Some(format!("uninstalled {}", report.plugin)),
                (false, _) => None,
            };
            Output {
                notice,
                ..Output::new(Payload::PluginUninstall(PluginUninstallPayload::from(
                    &report,
                )))
            }
        }
        Outcome::Listed(report) => {
            Output::new(Payload::PluginList(PluginListPayload::from(&report.items)))
                .with_rejected(&report.rejected)
        }
    }
}
