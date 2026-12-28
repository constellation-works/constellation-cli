//! The `hub` noun: its subcommands, their flags and help, and their
//! handlers. A handler maps the parsed arguments to the `hub` app's
//! `Command`, calls `app::hub::exec`, and turns the `Outcome` into a
//! payload (STD-02 R2); rendering happens later, in `output`.

use clap::{Args, Subcommand};
use constellation_core::app::hub::{self, Outcome, SetupRequest, UpdateRequest};
use constellation_core::contract::{DivisionName, Label, Tool, WorkspaceName};
use constellation_core::{AuditWarning, Error, Origin, Runtime};
use cw_mcp::schemars::JsonSchema;
use serde::Deserialize;

use crate::command::common::{input, workspace};
use crate::command::tool::{ToolName, tool_parser};
use crate::output::{HubRowPayload, Output, Payload};

pub(super) const HUB_EXAMPLES: &str = "\
Examples:
  constellation hub init workshop
  constellation hub add ~/workshop
  constellation hub list
  constellation hub show workshop
  constellation hub update workshop --description \"Tools and their docs\"";

const INIT_EXAMPLES: &str = "\
Examples:
  constellation hub init workshop
  constellation hub init fieldnotes --division research --description \"Field notes\"
  constellation hub init sandbox --without-orbit
  constellation hub init gallery --template constellation-hub --dry-run

Makes the directory, runs git init, copies the template, writes
constellation.toml and binds Orbit. Nothing is committed. Run again to finish
a Hub that stopped part-way.

The config is config.toml in the home directory, its [defaults] table.";

const ADD_EXAMPLES: &str = "\
Examples:
  constellation hub add ~/fieldnotes --dry-run
  constellation hub add ~/workshop

Writes the manifest, constellation.toml, creating it when missing and
rewriting it when the adopted values differ, and adopts Orbit's workspace at the path.
The managed INDEX.md block is synchronized when the file carries the
markers; a missing INDEX.md is left alone. A listed node is registered
automatically only when its path resolves inside the Hub to an existing
directory on this machine.
For a node with no path, run: constellation node add <path> --hub <hub>.
A copied directory takes --new-id.";

const LIST_EXAMPLES: &str = "\
Examples:
  constellation hub list
  constellation hub list --division research --json";

const SHOW_EXAMPLES: &str = "\
Examples:
  constellation hub show workshop
  constellation hub show fieldnotes --json";

const UPDATE_EXAMPLES: &str = "\
Examples:
  constellation hub update workshop --description \"Tools and their docs\"
  constellation hub update fieldnotes --division field --dry-run
  constellation hub update fieldnotes --label season=spring";

const REMOVE_EXAMPLES: &str = "\
Examples:
  constellation hub remove sandbox --dry-run
  constellation hub remove sandbox --confirm

Forgets the registry rows; files, constellation.toml and Orbit's workspace
stay, so hub add restores the same id.";

/// Verbs on the `hub` noun.
#[derive(Debug, Subcommand)]
pub(crate) enum HubCommand {
    // Declaration order is the completion contract; display_order controls help.
    /// Make a new Hub from a template, or finish one that stopped part-way
    #[command(display_order = 3, after_help = INIT_EXAMPLES)]
    Init(Box<HubInitArgs>),
    /// Adopt an existing directory as a Hub
    #[command(display_order = 2, after_help = ADD_EXAMPLES)]
    Add(Box<HubAddArgs>),
    /// List the Hubs
    #[command(display_order = 0, after_help = LIST_EXAMPLES)]
    List(HubListArgs),
    /// Show one Hub, its nodes and its checks
    #[command(display_order = 1, after_help = SHOW_EXAMPLES)]
    Show(HubShowArgs),
    /// Change a Hub's fields or add tools
    #[command(display_order = 4, after_help = UPDATE_EXAMPLES)]
    Update(Box<HubUpdateArgs>),
    /// Forget a Hub; its files stay
    #[command(display_order = 5, after_help = REMOVE_EXAMPLES)]
    Remove(HubRemoveArgs),
}

/// Arguments to `hub init`, and the `hub_init` tool's input.
#[derive(Debug, Args, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "cw_mcp::schemars")]
pub(crate) struct HubInitArgs {
    /// The Hub's name: lowercase letters, digits and hyphens
    #[arg(value_name = "NAME")]
    #[serde(deserialize_with = "input::parsed")]
    #[schemars(with = "String")]
    pub(crate) name: WorkspaceName,

    /// Where to make the Hub [default: ./<NAME>]
    #[arg(long, value_name = "DIR")]
    #[serde(default)]
    pub(crate) path: Option<String>,

    /// Template to copy [default: config, else constellation-hub]
    #[arg(long, value_name = "NAME")]
    #[serde(default)]
    pub(crate) template: Option<String>,

    /// Use orbit, canon, scribe or formation; repeatable [default: config]
    #[arg(long, value_name = "TOOL", value_parser = tool_parser(), hide_possible_values = true)]
    #[serde(default, deserialize_with = "input::parsed_list")]
    #[schemars(with = "Vec<ToolName>")]
    pub(crate) tool: Vec<Tool>,

    /// Put the Hub in a division, made if unknown [default: none]
    #[arg(long, value_name = "NAME")]
    #[serde(default, deserialize_with = "input::parsed_option")]
    #[schemars(with = "Option<String>")]
    pub(crate) division: Option<DivisionName>,

    /// Identify the Hub now and bind Orbit later [default: false]
    #[arg(long)]
    #[serde(default)]
    pub(crate) without_orbit: bool,

    /// Say what the Hub is for [default: empty]
    #[arg(long, value_name = "TEXT")]
    #[serde(default)]
    pub(crate) description: Option<String>,

    /// Git remote to record [default: empty]
    #[arg(long, value_name = "URL")]
    #[serde(default)]
    pub(crate) remote: Option<String>,

    /// Base branch to record [default: config, else main]
    #[arg(long, value_name = "NAME")]
    #[serde(default)]
    pub(crate) branch: Option<String>,

    /// Add a key=value label; repeat for more [default: none]
    #[arg(long, value_name = "KEY=VALUE")]
    #[serde(default, deserialize_with = "input::parsed_list")]
    #[schemars(with = "Vec<String>")]
    pub(crate) label: Vec<Label>,

    /// List every file and step and write nothing [default: false]
    #[arg(long)]
    #[serde(default)]
    pub(crate) dry_run: bool,
}

impl From<HubInitArgs> for hub::Command {
    fn from(args: HubInitArgs) -> Self {
        Self::Init(Box::new(SetupRequest {
            name: Some(args.name),
            path: args.path,
            template: args.template,
            division: args.division,
            description: args.description,
            remote: args.remote,
            branch: args.branch,
            labels: args.label,
            tools: args.tool,
            without_orbit: args.without_orbit,
            dry_run: args.dry_run,
            ..SetupRequest::default()
        }))
    }
}

/// Arguments to `hub add`, and the `hub_add` tool's input.
#[derive(Debug, Args, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "cw_mcp::schemars")]
pub(crate) struct HubAddArgs {
    /// The directory to adopt
    #[arg(value_name = "PATH")]
    pub(crate) path: String,

    /// Name the Hub [default: its manifest's, else the directory's]
    #[arg(long, value_name = "NAME")]
    #[serde(default, deserialize_with = "input::parsed_option")]
    #[schemars(with = "Option<String>")]
    pub(crate) name: Option<WorkspaceName>,

    /// Put the Hub in this division [default: its manifest's]
    #[arg(long, value_name = "NAME")]
    #[serde(default, deserialize_with = "input::parsed_option")]
    #[schemars(with = "Option<String>")]
    pub(crate) division: Option<DivisionName>,

    /// Use orbit, canon, scribe or formation; repeatable [default: manifest]
    #[arg(long, value_name = "TOOL", value_parser = tool_parser(), hide_possible_values = true)]
    #[serde(default, deserialize_with = "input::parsed_list")]
    #[schemars(with = "Vec<ToolName>")]
    pub(crate) tool: Vec<Tool>,

    /// Say what the Hub is for [default: its manifest's]
    #[arg(long, value_name = "TEXT")]
    #[serde(default)]
    pub(crate) description: Option<String>,

    /// Add a key=value label; repeat for more [default: none]
    #[arg(long, value_name = "KEY=VALUE")]
    #[serde(default, deserialize_with = "input::parsed_list")]
    #[schemars(with = "Vec<String>")]
    pub(crate) label: Vec<Label>,

    /// Give a copied directory an id of its own [default: false]
    #[arg(long)]
    #[serde(default)]
    pub(crate) new_id: bool,

    /// Identify the Hub now and bind Orbit later [default: false]
    #[arg(long)]
    #[serde(default)]
    pub(crate) without_orbit: bool,

    /// Report what would be written and write nothing [default: false]
    #[arg(long)]
    #[serde(default)]
    pub(crate) dry_run: bool,
}

impl From<HubAddArgs> for hub::Command {
    fn from(args: HubAddArgs) -> Self {
        Self::Register(Box::new(SetupRequest {
            name: args.name,
            path: Some(args.path),
            division: args.division,
            description: args.description,
            labels: args.label,
            tools: args.tool,
            new_id: args.new_id,
            without_orbit: args.without_orbit,
            dry_run: args.dry_run,
            ..SetupRequest::default()
        }))
    }
}

/// Arguments to `hub list`, and the `hub_list` tool's input.
#[derive(Debug, Args, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "cw_mcp::schemars")]
pub(crate) struct HubListArgs {
    /// Only the Hubs in this division [default: every Hub]
    #[arg(long, value_name = "NAME")]
    #[serde(default, deserialize_with = "input::parsed_option")]
    #[schemars(with = "Option<String>")]
    pub(crate) division: Option<DivisionName>,
}

impl From<HubListArgs> for hub::Command {
    fn from(args: HubListArgs) -> Self {
        Self::List {
            division: args.division,
        }
    }
}

/// Arguments to `hub show`, and the `hub_show` tool's input.
#[derive(Debug, Args, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "cw_mcp::schemars")]
pub(crate) struct HubShowArgs {
    /// The Hub's name or id
    #[arg(value_name = "HUB")]
    pub(crate) hub: String,
}

impl From<HubShowArgs> for hub::Command {
    fn from(args: HubShowArgs) -> Self {
        Self::Show { hub: args.hub }
    }
}

/// Arguments to `hub update`, and the `hub_update` tool's input.
#[derive(Debug, Args, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "cw_mcp::schemars")]
pub(crate) struct HubUpdateArgs {
    /// The Hub's name or id
    #[arg(value_name = "HUB")]
    pub(crate) hub: String,

    /// Change the name; the id stays [default: unchanged]
    #[arg(long, value_name = "NAME")]
    #[serde(default, deserialize_with = "input::parsed_option")]
    #[schemars(with = "Option<String>")]
    pub(crate) name: Option<WorkspaceName>,

    /// Record where the Hub now sits [default: unchanged]
    #[arg(long, value_name = "DIR")]
    #[serde(default)]
    pub(crate) path: Option<String>,

    /// Change the description [default: unchanged]
    #[arg(long, value_name = "TEXT")]
    #[serde(default)]
    pub(crate) description: Option<String>,

    /// Change the recorded Git remote [default: unchanged]
    #[arg(long, value_name = "URL")]
    #[serde(default)]
    pub(crate) remote: Option<String>,

    /// Change the base branch [default: unchanged]
    #[arg(long, value_name = "NAME")]
    #[serde(default)]
    pub(crate) branch: Option<String>,

    /// Move the Hub to this division [default: unchanged]
    #[arg(long, value_name = "NAME")]
    #[serde(default, deserialize_with = "input::parsed_option")]
    #[schemars(with = "Option<String>")]
    pub(crate) division: Option<DivisionName>,

    /// Set a key=value label; repeat for more [default: none]
    #[arg(long, value_name = "KEY=VALUE")]
    #[serde(default, deserialize_with = "input::parsed_list")]
    #[schemars(with = "Vec<String>")]
    pub(crate) label: Vec<Label>,

    /// Add orbit, canon, scribe or formation; repeatable [default: none]
    #[arg(long, value_name = "TOOL", value_parser = tool_parser(), hide_possible_values = true)]
    #[serde(default, deserialize_with = "input::parsed_list")]
    #[schemars(with = "Vec<ToolName>")]
    pub(crate) tool: Vec<Tool>,

    /// Report what would change and write nothing [default: false]
    #[arg(long)]
    #[serde(default)]
    pub(crate) dry_run: bool,
}

impl From<HubUpdateArgs> for hub::Command {
    fn from(args: HubUpdateArgs) -> Self {
        Self::Update(Box::new(UpdateRequest {
            workspace: args.hub,
            name: args.name,
            path: args.path,
            description: args.description,
            remote: args.remote,
            branch: args.branch,
            division: args.division,
            labels: args.label,
            tools: args.tool,
            dry_run: args.dry_run,
            ..UpdateRequest::default()
        }))
    }
}

/// Arguments to `hub remove`, and the `hub_remove` tool's input.
#[derive(Debug, Args, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "cw_mcp::schemars")]
pub(crate) struct HubRemoveArgs {
    /// The Hub's name or id
    #[arg(value_name = "HUB")]
    pub(crate) hub: String,

    /// Forget the records; required [default: false]
    #[arg(long)]
    #[serde(default)]
    pub(crate) confirm: bool,

    /// Report what would be forgotten and write nothing [default: false]
    #[arg(long)]
    #[serde(default)]
    pub(crate) dry_run: bool,
}

impl From<HubRemoveArgs> for hub::Command {
    fn from(args: HubRemoveArgs) -> Self {
        Self::Remove {
            hub: args.hub,
            confirm: args.confirm,
            dry_run: args.dry_run,
        }
    }
}

/// Run one `hub` verb through the `hub` app, pass the payload to `finish`,
/// then settle the audit record.
pub(super) fn run<R>(
    command: HubCommand,
    runtime: &Runtime,
    origin: &Origin,
    finish: impl FnOnce(Result<Output, Error>) -> R,
) -> (R, Option<AuditWarning>) {
    let command = match command {
        HubCommand::Init(args) => hub::Command::from(*args),
        HubCommand::Add(args) => hub::Command::from(*args),
        HubCommand::List(args) => hub::Command::from(args),
        HubCommand::Show(args) => hub::Command::from(args),
        HubCommand::Update(args) => hub::Command::from(*args),
        HubCommand::Remove(args) => hub::Command::from(args),
    };
    let (outcome, audit) = hub::exec(runtime, origin, command).into_parts();
    let rendered = finish(outcome.map(output));
    (rendered, audit.settle())
}

/// The app's outcome as the payload every output mode renders.
fn output(outcome: Outcome) -> Output {
    match outcome {
        Outcome::Set(report) => workspace::setup(&report),
        Outcome::Listed(hubs) => Output::new(Payload::Hubs(
            hubs.items.iter().map(HubRowPayload::from).collect(),
        ))
        .with_rejected(&hubs.rejected),
        Outcome::Shown(detail) => workspace::detail(&detail),
        Outcome::Updated(report) => workspace::update(&report),
        Outcome::Removed(report) => workspace::remove(&report),
    }
}
