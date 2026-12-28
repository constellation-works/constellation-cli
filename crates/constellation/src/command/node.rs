//! The `node` noun: its subcommands, their flags and help, and their
//! handlers. A handler maps the parsed arguments to the `node` app's
//! `Command`, calls `app::node::exec`, and turns the `Outcome` into a
//! payload (STD-02 R2); rendering happens later, in `output`.

use clap::{Args, Subcommand};
use constellation_core::app::hub::{SetupRequest, UpdateRequest};
use constellation_core::app::node::{self, Outcome};
use constellation_core::contract::{Label, Tool, WorkspaceName};
use constellation_core::{AuditWarning, Error, Origin, Runtime};
use cw_mcp::schemars::JsonSchema;
use serde::Deserialize;

use crate::command::common::{input, workspace};
use crate::command::tool::{ToolName, tool_parser};
use crate::output::{NodeRowPayload, Output, Payload};

pub(super) const NODE_EXAMPLES: &str = "\
Examples:
  constellation node init toolkit --hub workshop
  constellation node init lantern --hub workshop --dependency toolkit
  constellation node add ~/workshop/codebases/toolkit --hub workshop
  constellation node list --hub workshop
  constellation node show lantern";

const INIT_EXAMPLES: &str = "\
Examples:
  constellation node init toolkit --hub workshop
  constellation node init lantern --hub workshop --dependency toolkit --label tier=product
  constellation node init beacon --hub workshop --template constellation-node --dry-run

Makes <hub>/codebases/<NAME> from a template, writes its constellation.toml,
adds it to the Hub's manifest and INDEX.md, and binds Orbit. Nothing is
committed. The config is config.toml in the home directory, its [defaults]
table.";

const ADD_EXAMPLES: &str = "\
Examples:
  constellation node add ~/workshop/codebases/toolkit --hub workshop
  constellation node add ~/fieldnotes --hub workshop --dry-run
  constellation node add ~/fieldnotes --hub workshop

Writes the node's manifest, constellation.toml, creating it when missing and
rewriting it when the adopted values differ. It adds the node to its
parent Hub's manifest: a missing manifest is created from the registry,
and an existing one is rewritten when reconciliation changes it. The
parent Hub's managed INDEX.md block is synchronized when the file carries
the markers, whether or not the manifest is written; a missing INDEX.md is
left alone. A Hub registered as a node makes a parent Hub. A copied
directory takes --new-id.";

const LIST_EXAMPLES: &str = "\
Examples:
  constellation node list
  constellation node list --hub workshop --json";

const SHOW_EXAMPLES: &str = "\
Examples:
  constellation node show toolkit
  constellation node show toolkit --json";

const UPDATE_EXAMPLES: &str = "\
Examples:
  constellation node update lantern --dependency toolkit --label tier=product
  constellation node update lantern --description \"A lamp for the workshop\"
  constellation node update lantern --branch trunk --dry-run";

const REMOVE_EXAMPLES: &str = "\
Examples:
  constellation node remove fieldnotes --dry-run
  constellation node remove fieldnotes --confirm

Takes the node out of the registry and its Hub's manifest; its files and its
constellation.toml stay. A Hub removed as a node stays a Hub.";

/// Verbs on the `node` noun.
#[derive(Debug, Subcommand)]
pub(crate) enum NodeCommand {
    // Declaration order is the completion contract; display_order controls help.
    /// Make a new node in a Hub from a template, or finish one
    #[command(display_order = 3, after_help = INIT_EXAMPLES)]
    Init(Box<NodeInitArgs>),
    /// Adopt an existing repository as a node of a Hub
    #[command(display_order = 2, after_help = ADD_EXAMPLES)]
    Add(Box<NodeAddArgs>),
    /// List the nodes
    #[command(display_order = 0, after_help = LIST_EXAMPLES)]
    List(NodeListArgs),
    /// Show one node, what it needs, what needs it and its checks
    #[command(display_order = 1, after_help = SHOW_EXAMPLES)]
    Show(NodeShowArgs),
    /// Change a node's fields, add dependencies or tools, or move it
    #[command(display_order = 4, after_help = UPDATE_EXAMPLES)]
    Update(Box<NodeUpdateArgs>),
    /// Take a node out of the registry and its Hub; its files stay
    #[command(display_order = 5, after_help = REMOVE_EXAMPLES)]
    Remove(NodeRemoveArgs),
}

/// Arguments to `node init`, and the `node_init` tool's input.
#[derive(Debug, Args, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "cw_mcp::schemars")]
pub(crate) struct NodeInitArgs {
    /// The node's name: lowercase letters, digits and hyphens
    #[arg(value_name = "NAME")]
    #[serde(deserialize_with = "input::parsed")]
    #[schemars(with = "String")]
    pub(crate) name: WorkspaceName,

    /// Hub name or id [default: the Hub holding the current directory]
    #[arg(long, value_name = "HUB")]
    #[serde(default)]
    pub(crate) hub: Option<String>,

    /// Where to make the node [default: <hub>/codebases/<NAME>]
    #[arg(long, value_name = "DIR")]
    #[serde(default)]
    pub(crate) path: Option<String>,

    /// Template to copy [default: config, else constellation-node]
    #[arg(long, value_name = "NAME")]
    #[serde(default)]
    pub(crate) template: Option<String>,

    /// Add a workspace it needs, by name or id; repeatable [default: none]
    #[arg(long, value_name = "WORKSPACE")]
    #[serde(default)]
    pub(crate) dependency: Vec<String>,

    /// Use orbit, canon, scribe or formation; repeatable [default: Hub's]
    #[arg(long, value_name = "TOOL", value_parser = tool_parser(), hide_possible_values = true)]
    #[serde(default, deserialize_with = "input::parsed_list")]
    #[schemars(with = "Vec<ToolName>")]
    pub(crate) tool: Vec<Tool>,

    /// Identify the node now and bind Orbit later [default: false]
    #[arg(long)]
    #[serde(default)]
    pub(crate) without_orbit: bool,

    /// Say what the node is for [default: empty]
    #[arg(long, value_name = "TEXT")]
    #[serde(default)]
    pub(crate) description: Option<String>,

    /// Git remote to record [default: empty]
    #[arg(long, value_name = "URL")]
    #[serde(default)]
    pub(crate) remote: Option<String>,

    /// Base branch to record [default: the Hub's branch]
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

impl From<NodeInitArgs> for node::Command {
    fn from(args: NodeInitArgs) -> Self {
        Self::Init(Box::new(SetupRequest {
            name: Some(args.name),
            hub: args.hub,
            path: args.path,
            template: args.template,
            dependencies: args.dependency,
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

/// Arguments to `node add`, and the `node_add` tool's input.
#[derive(Debug, Args, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "cw_mcp::schemars")]
pub(crate) struct NodeAddArgs {
    /// The repository to adopt
    #[arg(value_name = "PATH")]
    pub(crate) path: String,

    /// Hub name or id [default: the Hub of this directory, else PATH's]
    #[arg(long, value_name = "HUB")]
    #[serde(default)]
    pub(crate) hub: Option<String>,

    /// Name the node [default: its manifest's, else the directory's]
    #[arg(long, value_name = "NAME")]
    #[serde(default, deserialize_with = "input::parsed_option")]
    #[schemars(with = "Option<String>")]
    pub(crate) name: Option<WorkspaceName>,

    /// Add a workspace it needs, by name or id; repeatable [default: none]
    #[arg(long, value_name = "WORKSPACE")]
    #[serde(default)]
    pub(crate) dependency: Vec<String>,

    /// Use orbit, canon, scribe or formation; repeatable [default: Hub's]
    #[arg(long, value_name = "TOOL", value_parser = tool_parser(), hide_possible_values = true)]
    #[serde(default, deserialize_with = "input::parsed_list")]
    #[schemars(with = "Vec<ToolName>")]
    pub(crate) tool: Vec<Tool>,

    /// Say what the node is for [default: its manifest's]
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

    /// Identify the node now and bind Orbit later [default: false]
    #[arg(long)]
    #[serde(default)]
    pub(crate) without_orbit: bool,

    /// Report what would be written and write nothing [default: false]
    #[arg(long)]
    #[serde(default)]
    pub(crate) dry_run: bool,
}

impl From<NodeAddArgs> for node::Command {
    fn from(args: NodeAddArgs) -> Self {
        Self::Register(Box::new(SetupRequest {
            name: args.name,
            hub: args.hub,
            path: Some(args.path),
            dependencies: args.dependency,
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

/// Arguments to `node list`, and the `node_list` tool's input.
#[derive(Debug, Args, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "cw_mcp::schemars")]
pub(crate) struct NodeListArgs {
    /// Only the nodes of this Hub, by name or id [default: every node]
    #[arg(long, value_name = "HUB")]
    #[serde(default)]
    pub(crate) hub: Option<String>,
}

impl From<NodeListArgs> for node::Command {
    fn from(args: NodeListArgs) -> Self {
        Self::List { hub: args.hub }
    }
}

/// Arguments to `node show`, and the `node_show` tool's input.
#[derive(Debug, Args, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "cw_mcp::schemars")]
pub(crate) struct NodeShowArgs {
    /// The node's name or id
    #[arg(value_name = "NODE")]
    pub(crate) node: String,
}

impl From<NodeShowArgs> for node::Command {
    fn from(args: NodeShowArgs) -> Self {
        Self::Show { node: args.node }
    }
}

/// Arguments to `node update`, and the `node_update` tool's input.
#[derive(Debug, Args, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "cw_mcp::schemars")]
pub(crate) struct NodeUpdateArgs {
    /// The node's name or id
    #[arg(value_name = "NODE")]
    pub(crate) node: String,

    /// Change the name; the id stays [default: unchanged]
    #[arg(long, value_name = "NAME")]
    #[serde(default, deserialize_with = "input::parsed_option")]
    #[schemars(with = "Option<String>")]
    pub(crate) name: Option<WorkspaceName>,

    /// Record where the node now sits [default: unchanged]
    #[arg(long, value_name = "DIR")]
    #[serde(default)]
    pub(crate) path: Option<String>,

    /// Move the node to this Hub, by name or id [default: unchanged]
    #[arg(long, value_name = "HUB")]
    #[serde(default)]
    pub(crate) hub: Option<String>,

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

    /// Add a workspace it needs, by name or id; repeatable [default: none]
    #[arg(long, value_name = "WORKSPACE")]
    #[serde(default)]
    pub(crate) dependency: Vec<String>,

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

impl From<NodeUpdateArgs> for node::Command {
    fn from(args: NodeUpdateArgs) -> Self {
        Self::Update(Box::new(UpdateRequest {
            workspace: args.node,
            name: args.name,
            path: args.path,
            hub: args.hub,
            description: args.description,
            remote: args.remote,
            branch: args.branch,
            dependencies: args.dependency,
            labels: args.label,
            tools: args.tool,
            dry_run: args.dry_run,
            ..UpdateRequest::default()
        }))
    }
}

/// Arguments to `node remove`, and the `node_remove` tool's input.
#[derive(Debug, Args, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "cw_mcp::schemars")]
pub(crate) struct NodeRemoveArgs {
    /// The node's name or id
    #[arg(value_name = "NODE")]
    pub(crate) node: String,

    /// Forget the records; required [default: false]
    #[arg(long)]
    #[serde(default)]
    pub(crate) confirm: bool,

    /// Report what would be forgotten and write nothing [default: false]
    #[arg(long)]
    #[serde(default)]
    pub(crate) dry_run: bool,
}

impl From<NodeRemoveArgs> for node::Command {
    fn from(args: NodeRemoveArgs) -> Self {
        Self::Remove {
            node: args.node,
            confirm: args.confirm,
            dry_run: args.dry_run,
        }
    }
}

/// Run one `node` verb through the `node` app, pass the payload to
/// `finish`, then settle the audit record.
pub(super) fn run<R>(
    command: NodeCommand,
    runtime: &Runtime,
    origin: &Origin,
    finish: impl FnOnce(Result<Output, Error>) -> R,
) -> (R, Option<AuditWarning>) {
    let command = match command {
        NodeCommand::Init(args) => node::Command::from(*args),
        NodeCommand::Add(args) => node::Command::from(*args),
        NodeCommand::List(args) => node::Command::from(args),
        NodeCommand::Show(args) => node::Command::from(args),
        NodeCommand::Update(args) => node::Command::from(*args),
        NodeCommand::Remove(args) => node::Command::from(args),
    };
    let (outcome, audit) = node::exec(runtime, origin, command).into_parts();
    let rendered = finish(outcome.map(output));
    (rendered, audit.settle())
}

/// The app's outcome as the payload every output mode renders.
fn output(outcome: Outcome) -> Output {
    match outcome {
        Outcome::Set(report) => workspace::setup(&report),
        Outcome::Listed(nodes) => Output::new(Payload::Nodes(
            nodes.items.iter().map(NodeRowPayload::from).collect(),
        ))
        .with_rejected(&nodes.rejected),
        Outcome::Shown(detail) => workspace::detail(&detail),
        Outcome::Updated(report) => workspace::update(&report),
        Outcome::Removed(report) => workspace::remove(&report),
    }
}
