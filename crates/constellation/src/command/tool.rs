//! The `tool` noun: its subcommands, their flags and help, and their
//! handlers. A handler maps the parsed arguments to the `tool` app's
//! `Command`, calls `app::tool::exec`, and turns the `Outcome` into a
//! payload (STD-02 R2); rendering happens later, in `output`.

use clap::builder::{PossibleValuesParser, TypedValueParser};
use clap::{Args, Subcommand};
use constellation_core::app::tool::{self, Outcome, Target, UpgradeAction};
use constellation_core::contract::{Tool, Version};
use constellation_core::{AuditWarning, Error, Origin, Runtime};
use cw_mcp::schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::Deserialize;
use std::borrow::Cow;

use crate::command::common::input;
use crate::error;
use crate::output::{
    InstallPayload, Output, Payload, ToolDetailPayload, ToolRowPayload, UninstallPayload,
    UpgradePayload,
};

pub(super) const TOOL_EXAMPLES: &str = "\
Examples:
  constellation tool list
  constellation tool show orbit
  constellation tool install orbit
  constellation tool upgrade --all --confirm
  constellation tool uninstall orbit --confirm";

const LIST_EXAMPLES: &str = "\
Examples:
  constellation tool list
  constellation tool list --json | jq -r '.tools[] | select(.state == \"absent\") | .name'";

const SHOW_EXAMPLES: &str = "\
Examples:
  constellation tool show orbit
  constellation tool show scribe --json";

const INSTALL_EXAMPLES: &str = "\
Examples:
  constellation tool install orbit
  constellation tool install orbit --version 0.62.0
  constellation tool install orbit --dry-run

Only a release whose checksum list is signed is installed; it is verified
before it ever runs. Installing a kept earlier version is a rollback.";

const UPGRADE_EXAMPLES: &str = "\
Examples:
  constellation tool upgrade orbit
  constellation tool upgrade --all
  constellation tool upgrade --all --confirm

The previous version is kept for a rollback. External installs are left to
their owner's own command.";

const UNINSTALL_EXAMPLES: &str = "\
Examples:
  constellation tool uninstall orbit --dry-run
  constellation tool uninstall orbit --confirm

Removes only what this CLI installed; the tool's own data is never deleted.";

/// Verbs on the `tool` noun.
#[derive(Debug, Subcommand)]
pub(crate) enum ToolCommand {
    /// List the four tools: state, version and where each came from
    #[command(after_help = LIST_EXAMPLES)]
    List(ToolListArgs),
    /// Show one tool in full: every program found and what to run next
    #[command(after_help = SHOW_EXAMPLES)]
    Show(ToolNameArgs),
    /// Install a tool's signed release under the home directory
    #[command(after_help = INSTALL_EXAMPLES, disable_version_flag = true)]
    Install(InstallArgs),
    /// Move managed tools to their latest release
    #[command(after_help = UPGRADE_EXAMPLES)]
    Upgrade(UpgradeArgs),
    /// Remove a tool this CLI installed
    #[command(after_help = UNINSTALL_EXAMPLES)]
    Uninstall(UninstallArgs),
}

/// Arguments to `tool list`, and the `tool_list` tool's input: none of its
/// own.
#[derive(Debug, Args, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "cw_mcp::schemars")]
pub(crate) struct ToolListArgs {}

/// Arguments to `tool show`, and the `tool_show` tool's input.
#[derive(Debug, Args, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "cw_mcp::schemars")]
pub(crate) struct ToolNameArgs {
    /// The tool to show
    #[arg(value_name = "TOOL", value_parser = tool_parser())]
    #[serde(deserialize_with = "input::parsed")]
    #[schemars(with = "ToolName")]
    pub(crate) tool: Tool,
}

/// Arguments to `tool install`, and the `tool_install` tool's input.
#[derive(Debug, Args, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "cw_mcp::schemars")]
pub(crate) struct InstallArgs {
    /// The tool to install
    #[arg(value_name = "TOOL", value_parser = tool_parser())]
    #[serde(deserialize_with = "input::parsed")]
    #[schemars(with = "ToolName")]
    pub(crate) tool: Tool,

    /// The release to install, such as 0.62.0 [default: the latest release]
    #[arg(long, value_name = "VERSION")]
    #[serde(default, deserialize_with = "input::parsed_option")]
    #[schemars(with = "Option<String>")]
    pub(crate) version: Option<Version>,

    /// Report what would be installed and write nothing [default: false]
    #[arg(long)]
    #[serde(default)]
    pub(crate) dry_run: bool,
}

/// Arguments to `tool upgrade`, and the `tool_upgrade` tool's input.
#[derive(Debug, Args, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "cw_mcp::schemars")]
pub(crate) struct UpgradeArgs {
    /// The tool to upgrade; give it or --all [default: none]
    #[arg(
        value_name = "TOOL",
        value_parser = tool_parser(),
        required_unless_present = "all",
        conflicts_with = "all"
    )]
    #[serde(default, deserialize_with = "input::parsed_option")]
    #[schemars(with = "Option<ToolName>")]
    pub(crate) tool: Option<Tool>,

    /// Upgrade every managed tool; without --confirm only print the plan [default: false]
    #[arg(long)]
    #[serde(default)]
    pub(crate) all: bool,

    /// With --all, apply the plan [default: false]
    #[arg(long, requires = "all")]
    #[serde(default)]
    pub(crate) confirm: bool,

    /// Report what would change and write nothing [default: false]
    #[arg(long)]
    #[serde(default)]
    pub(crate) dry_run: bool,
}

impl UpgradeArgs {
    /// Checks clap enforces on the CLI that an MCP caller can still violate
    /// in JSON.
    fn target(&self) -> Result<Target, Error> {
        if self.confirm && !self.all {
            return Err(error::usage_error("--confirm needs --all"));
        }
        match (self.tool, self.all) {
            (Some(tool), false) => Ok(Target::One(tool)),
            (None, true) => Ok(Target::All),
            (Some(_), true) => Err(error::usage_error("a tool cannot be given with --all")),
            (None, false) => Err(error::usage_error("name a tool, or pass --all")),
        }
    }
}

/// Arguments to `tool uninstall`, and the `tool_uninstall` tool's input.
#[derive(Debug, Args, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "cw_mcp::schemars")]
pub(crate) struct UninstallArgs {
    /// The tool to uninstall
    #[arg(value_name = "TOOL", value_parser = tool_parser())]
    #[serde(deserialize_with = "input::parsed")]
    #[schemars(with = "ToolName")]
    pub(crate) tool: Tool,

    /// Remove the files; required, since they are deleted [default: false]
    #[arg(long)]
    #[serde(default)]
    pub(crate) confirm: bool,

    /// Report what would be removed and write nothing [default: false]
    #[arg(long)]
    #[serde(default)]
    pub(crate) dry_run: bool,
}

/// A tool's schema for a tool's input: a string, one of the names the
/// parser accepts (STD-01 R25).
pub(crate) struct ToolName;

impl JsonSchema for ToolName {
    fn schema_name() -> Cow<'static, str> {
        Cow::Borrowed("Tool")
    }

    fn json_schema(_generator: &mut SchemaGenerator) -> Schema {
        json_schema!({ "type": "string", "enum": Tool::NAMES })
    }
}

/// Run one `tool` verb through the `tool` app, pass the payload to
/// `finish`, then settle the audit record.
pub(super) fn run<R>(
    command: ToolCommand,
    runtime: &Runtime,
    origin: &Origin,
    finish: impl FnOnce(Result<Output, Error>) -> R,
) -> (R, Option<AuditWarning>) {
    let plan_only = matches!(
        &command,
        ToolCommand::Upgrade(args) if args.all && !args.confirm && !args.dry_run
    );
    let command = match app_command(command) {
        Ok(command) => command,
        Err(err) => return (finish(Err(err)), None),
    };
    let (outcome, audit) = tool::exec(runtime, origin, command).into_parts();
    let rendered = finish(outcome.map(|outcome| output(outcome, plan_only)));
    (rendered, audit.settle())
}

/// The tool names come from the domain type, so help and parsing cannot
/// drift from it (STD-01 R25).
pub(super) fn tool_parser() -> impl TypedValueParser<Value = Tool> {
    PossibleValuesParser::new(Tool::NAMES).try_map(|value| value.parse::<Tool>())
}

/// The parsed arguments as the app's command.
fn app_command(command: ToolCommand) -> Result<tool::Command, Error> {
    Ok(match command {
        ToolCommand::List(_args) => tool::Command::List,
        ToolCommand::Show(args) => tool::Command::Show { tool: args.tool },
        ToolCommand::Install(args) => tool::Command::Install {
            tool: args.tool,
            version: args.version,
            dry_run: args.dry_run,
        },
        ToolCommand::Upgrade(args) => tool::Command::Upgrade {
            target: args.target()?,
            confirm: args.confirm,
            dry_run: args.dry_run,
        },
        ToolCommand::Uninstall(args) => tool::Command::Uninstall {
            tool: args.tool,
            confirm: args.confirm,
            dry_run: args.dry_run,
        },
    })
}

/// The app's outcome as the payload every output mode renders, with the
/// line that names what was written (STD-01 R30). `plan_only` is an
/// `upgrade --all` without `--confirm`, which says how to apply its plan,
/// names completion reconciliation when confirming would rewrite scripts at
/// the same version, or says that nothing would change.
fn output(outcome: Outcome, plan_only: bool) -> Output {
    match outcome {
        Outcome::Listed(tools) => Output::new(Payload::Tools(
            tools.items.iter().map(ToolRowPayload::from).collect(),
        ))
        .with_rejected(&tools.rejected),
        Outcome::Shown(status) => Output::new(Payload::Tool(ToolDetailPayload::from(&*status))),
        Outcome::Installed(report) => {
            let mut warnings = Vec::new();
            if let Some(tool::CompletionsResult::Skipped { reason }) = &report.completions {
                warnings.push(format!(
                    "skipped completions for {} {}: {reason}",
                    report.tool, report.version
                ));
            }
            let payload = InstallPayload::from(&*report);
            let notice = payload.notice();
            Output {
                notice,
                warnings,
                ..Output::new(Payload::Install(payload))
            }
        }
        Outcome::Upgraded(report) => {
            let mut warnings = Vec::new();
            for item in &report.items {
                if let Some(tool::CompletionsResult::Skipped { reason }) = &item.completions {
                    let version = item
                        .to
                        .as_deref()
                        .or(item.from.as_deref())
                        .map_or_else(String::new, |ver| format!(" {ver}"));
                    warnings.push(format!(
                        "skipped completions for {}{version}: {reason}",
                        item.tool
                    ));
                }
            }
            let wants_upgrade = report
                .items
                .iter()
                .any(|item| item.action == UpgradeAction::WouldUpgrade);
            let wants_reconcile = report
                .items
                .iter()
                .any(|item| item.action == UpgradeAction::WouldReconcileCompletions);
            let notice = if report.applied {
                None
            } else if plan_only && !wants_upgrade && !wants_reconcile {
                Some(String::from("nothing would change"))
            } else if plan_only && !wants_upgrade && wants_reconcile {
                Some(String::from(
                    "nothing was changed; pass --confirm to reconcile completions",
                ))
            } else if plan_only {
                Some(String::from(
                    "nothing was changed; pass --confirm to apply this plan",
                ))
            } else {
                Some(String::from("dry run: nothing was changed"))
            };
            Output {
                notice,
                warnings,
                ..Output::new(Payload::Upgrade(UpgradePayload::from(&report)))
            }
        }
        Outcome::Uninstalled(report) => {
            let payload = UninstallPayload::from(&report);
            let notice = payload.notice();
            Output {
                notice,
                ..Output::new(Payload::Uninstall(payload))
            }
        }
    }
}
