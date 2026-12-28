//! Serves commands as MCP tools; imports cli, command, error and output.
//!
//! The MCP surface: every leaf command (one with no subcommands) is also
//! a tool, and three deprecated aliases sit beside their `*_add` tools:
//! `hub_register`, `node_register` and `template_register`. The root, the
//! grouping nouns, `mcp` itself and the generated `help` have no tool.
//! The surface is served by the kit's `cw-mcp` on standard input and
//! output from `constellation mcp`.
//!
//! A tool is a second mapping onto the same command, not a second command:
//! its input is the command's own clap `Args` struct (which also derives
//! `Deserialize` and `JsonSchema`; a text argument is read through its
//! type's `FromStr`, as the example's `command/common/input.rs` shows), its description is the
//! command's summary, and its function wraps the input in the CLI's
//! [`Command`] and calls the same handler, [`command::run`], which runs the
//! app through `app::<app>::exec` and the kit's `cw_app::exec`. So the tool
//! holds no rule, store call or file access, and its result is the value
//! `--json` prints ([`Payload::json`]). A failure is the command's own
//! error, with the template's code, which the kit answers as a tool error.
//!
//! The server runs against the runtime `run` started from the environment
//! `main` captured; this module reads no environment and never writes to
//! standard output, which carries the protocol. Warnings are logged and also
//! carried in the tool result's `warnings` field so callers see them whatever
//! the log level.
//!
//! To add a tool for a new leaf command: give its `Args` the same derives as
//! `StatusArgs`, and add one line to [`tools`]. A `--root` the server was
//! started with applies to every call; an `init` call links the guide
//! skill only where its scope allows, as on the command line.

use constellation_core::{APP, Error, Origin, Runtime, State};
use cw_mcp::schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use cw_mcp::{Access, Server, ServerInfo, Tool};
use serde::de::{DeserializeOwned, Error as _};
use serde::{Deserialize, Deserializer};
use serde_json::Value;
use std::borrow::Cow;

use crate::cli::root_command;
use crate::command::{
    self, CatalogAddArgs, CatalogCommand, CatalogFetchArgs, CatalogListArgs, CatalogNameArgs,
    CatalogRemoveArgs, Command, HubAddArgs, HubCommand, HubInitArgs, HubListArgs, HubRemoveArgs,
    HubShowArgs, HubUpdateArgs, InitArgs, InstallArgs, NodeAddArgs, NodeCommand, NodeInitArgs,
    NodeListArgs, NodeRemoveArgs, NodeShowArgs, NodeUpdateArgs, PluginChangeArgs, PluginCommand,
    PluginListArgs, PluginSearchArgs, PluginShowArgs, PluginUninstallArgs, StatusArgs,
    TemplateAddArgs, TemplateCommand, TemplateListArgs, TemplateRemoveArgs, TemplateShowArgs,
    ToolCommand, ToolListArgs, ToolNameArgs, UninstallArgs, UpgradeArgs,
};
use crate::error::{self, TOOL_PANICKED};
use crate::output::{Payload, completion_scripts};

/// Input for the built-in completion generator.
#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "cw_mcp::schemars")]
#[serde(deny_unknown_fields)]
struct CompletionArgs {
    shell: CompletionShell,
}

/// A shell the mounted `completions` command accepts (STD-01 R25). The tool's
/// schema and its parse both read [`completion_shells`].
struct CompletionShell(String);

impl<'de> Deserialize<'de> for CompletionShell {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let shell = String::deserialize(deserializer)?;
        let accepted = completion_shells();
        if accepted.contains(&shell) {
            Ok(Self(shell))
        } else {
            Err(D::Error::custom(format!(
                "unknown shell `{shell}`, expected one of: {}",
                accepted.join(", ")
            )))
        }
    }
}

impl JsonSchema for CompletionShell {
    fn schema_name() -> Cow<'static, str> {
        "CompletionShell".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"type": "string", "enum": completion_shells()})
    }
}

/// The values the mounted `completions` command declares for `shell`.
fn completion_shells() -> Vec<String> {
    root_command()
        .find_subcommand("completions")
        .into_iter()
        .flat_map(clap::Command::get_arguments)
        .filter(|arg| arg.get_id() == "shell")
        .flat_map(clap::Arg::get_possible_values)
        .map(|value| value.get_name().to_owned())
        .collect()
}

/// Serve every tool on standard input and output until the input closes.
pub(crate) fn serve(runtime: Runtime) -> Result<(), Error> {
    server(runtime)?.serve_stdio().map_err(error::mcp_error)
}

/// The server over `runtime`: the program's name and version, and every
/// tool.
///
/// # Errors
///
/// `mcp_tool_list` when the kit refuses the tool list.
pub fn server(runtime: Runtime) -> Result<Server<State>, Error> {
    let info = ServerInfo::new(APP, env!("CARGO_PKG_VERSION"), TOOL_PANICKED);
    Server::new(info, runtime, tools()).map_err(error::mcp_error)
}

/// Commands and their migration aliases, in `tools/list` order.
fn tools() -> Vec<Tool<State>> {
    vec![
        tool::<InitArgs>(&["init"], Access::Mutating, Command::Init),
        tool::<StatusArgs>(&["status"], Access::ReadOnly, Command::Status),
        Tool::new::<CompletionArgs>(
            "completions",
            summary(&["completions"]),
            Access::ReadOnly,
            |_, _, args| {
                let script = cw_cli::completion::script(&args.shell.0, &root_command())
                    .ok_or_else(|| {
                        error::usage_error("completion script could not be generated")
                    })?;
                Ok(serde_json::json!({"script": script}))
            },
        ),
        tool::<HubInitArgs>(&["hub", "init"], Access::Mutating, |args| {
            Command::Hub(HubCommand::Init(Box::new(args)))
        }),
        tool::<HubAddArgs>(&["hub", "add"], Access::Mutating, |args| {
            Command::Hub(HubCommand::Add(Box::new(args)))
        }),
        legacy_register::<HubAddArgs>("hub", |args| Command::Hub(HubCommand::Add(Box::new(args)))),
        tool::<HubListArgs>(&["hub", "list"], Access::ReadOnly, |args| {
            Command::Hub(HubCommand::List(args))
        }),
        tool::<HubShowArgs>(&["hub", "show"], Access::ReadOnly, |args| {
            Command::Hub(HubCommand::Show(args))
        }),
        tool::<HubUpdateArgs>(&["hub", "update"], Access::Mutating, |args| {
            Command::Hub(HubCommand::Update(Box::new(args)))
        }),
        tool::<HubRemoveArgs>(&["hub", "remove"], Access::Mutating, |args| {
            Command::Hub(HubCommand::Remove(args))
        }),
        tool::<NodeInitArgs>(&["node", "init"], Access::Mutating, |args| {
            Command::Node(NodeCommand::Init(Box::new(args)))
        }),
        tool::<NodeAddArgs>(&["node", "add"], Access::Mutating, |args| {
            Command::Node(NodeCommand::Add(Box::new(args)))
        }),
        legacy_register::<NodeAddArgs>("node", |args| {
            Command::Node(NodeCommand::Add(Box::new(args)))
        }),
        tool::<NodeListArgs>(&["node", "list"], Access::ReadOnly, |args| {
            Command::Node(NodeCommand::List(args))
        }),
        tool::<NodeShowArgs>(&["node", "show"], Access::ReadOnly, |args| {
            Command::Node(NodeCommand::Show(args))
        }),
        tool::<NodeUpdateArgs>(&["node", "update"], Access::Mutating, |args| {
            Command::Node(NodeCommand::Update(Box::new(args)))
        }),
        tool::<NodeRemoveArgs>(&["node", "remove"], Access::Mutating, |args| {
            Command::Node(NodeCommand::Remove(args))
        }),
        tool::<TemplateAddArgs>(&["template", "add"], Access::Mutating, |args| {
            Command::Template(TemplateCommand::Add(Box::new(args)))
        }),
        legacy_register::<TemplateAddArgs>("template", |args| {
            Command::Template(TemplateCommand::Add(Box::new(args)))
        }),
        tool::<TemplateListArgs>(&["template", "list"], Access::ReadOnly, |args| {
            Command::Template(TemplateCommand::List(args))
        }),
        tool::<TemplateShowArgs>(&["template", "show"], Access::Mutating, |args| {
            Command::Template(TemplateCommand::Show(args))
        }),
        tool::<TemplateRemoveArgs>(&["template", "remove"], Access::Mutating, |args| {
            Command::Template(TemplateCommand::Remove(args))
        }),
        tool::<ToolListArgs>(&["tool", "list"], Access::ReadOnly, |args| {
            Command::Tool(ToolCommand::List(args))
        }),
        tool::<ToolNameArgs>(&["tool", "show"], Access::ReadOnly, |args| {
            Command::Tool(ToolCommand::Show(args))
        }),
        tool::<InstallArgs>(&["tool", "install"], Access::Mutating, |args| {
            Command::Tool(ToolCommand::Install(args))
        }),
        tool::<UpgradeArgs>(&["tool", "upgrade"], Access::Mutating, |args| {
            Command::Tool(ToolCommand::Upgrade(args))
        }),
        tool::<UninstallArgs>(&["tool", "uninstall"], Access::Mutating, |args| {
            Command::Tool(ToolCommand::Uninstall(args))
        }),
        tool::<CatalogAddArgs>(&["catalog", "add"], Access::Mutating, |args| {
            Command::Catalog(CatalogCommand::Add(args))
        }),
        tool::<CatalogListArgs>(&["catalog", "list"], Access::ReadOnly, |args| {
            Command::Catalog(CatalogCommand::List(args))
        }),
        tool::<CatalogNameArgs>(&["catalog", "show"], Access::ReadOnly, |args| {
            Command::Catalog(CatalogCommand::Show(args))
        }),
        tool::<CatalogFetchArgs>(&["catalog", "fetch"], Access::Mutating, |args| {
            Command::Catalog(CatalogCommand::Fetch(args))
        }),
        tool::<CatalogRemoveArgs>(&["catalog", "remove"], Access::Mutating, |args| {
            Command::Catalog(CatalogCommand::Remove(args))
        }),
        tool::<PluginSearchArgs>(&["plugin", "search"], Access::ReadOnly, |args| {
            Command::Plugin(PluginCommand::Search(args))
        }),
        tool::<PluginShowArgs>(&["plugin", "show"], Access::Mutating, |args| {
            Command::Plugin(PluginCommand::Show(args))
        }),
        tool::<PluginChangeArgs>(&["plugin", "install"], Access::Mutating, |args| {
            Command::Plugin(PluginCommand::Install(args))
        }),
        tool::<PluginChangeArgs>(&["plugin", "upgrade"], Access::Mutating, |args| {
            Command::Plugin(PluginCommand::Upgrade(args))
        }),
        tool::<PluginUninstallArgs>(&["plugin", "uninstall"], Access::Mutating, |args| {
            Command::Plugin(PluginCommand::Uninstall(args))
        }),
        tool::<PluginListArgs>(&["plugin", "list"], Access::ReadOnly, |args| {
            Command::Plugin(PluginCommand::List(args))
        }),
    ]
}

/// The tool for the command at `path`: named by the path joined with `_`,
/// described by the command's summary, and running `wrap(input)` through
/// the command's handler.
fn tool<I>(path: &[&str], access: Access, wrap: fn(I) -> Command) -> Tool<State>
where
    I: DeserializeOwned + JsonSchema + Send + 'static,
{
    Tool::new::<I>(
        path.join("_"),
        summary(path),
        access,
        move |runtime, origin, input| call(runtime, origin, wrap(input)),
    )
}

/// For one release, accept the old tool names with their original schemas.
fn legacy_register<I>(noun: &str, wrap: fn(I) -> Command) -> Tool<State>
where
    I: DeserializeOwned + JsonSchema + Send + 'static,
{
    let warning = format!("{noun}_register is deprecated. Use {noun}_add instead.");
    Tool::new::<I>(
        format!("{noun}_register"),
        warning.clone(),
        Access::Mutating,
        move |runtime, origin, input| {
            let mut result = call(runtime, origin, wrap(input))?;
            attach_warnings(&mut result, vec![Value::String(warning.clone())]);
            Ok(result)
        },
    )
}

/// The command's one-line summary, from its clap declaration (STD-01 R25).
fn summary(path: &[&str]) -> String {
    let mut cmd = root_command();
    for name in path {
        match cmd.find_subcommand(name) {
            Some(sub) => cmd = sub.clone(),
            None => return String::new(),
        }
    }
    cmd.get_about().map(ToString::to_string).unwrap_or_default()
}

/// Run `command` through the same handler the command line uses, settle its
/// audit record, and return what `--json` prints, carrying any skipped-record
/// or audit-write warnings in `warnings` so the log level cannot hide them
/// (STD-02 R31, R32).
fn call(runtime: &Runtime, origin: &Origin, command: Command) -> Result<Value, Error> {
    let (outcome, audit_warning) = command::run(
        command,
        runtime,
        origin,
        || completion_scripts(&root_command()),
        |outcome| outcome,
    );

    let audit_warning = audit_warning.map(|warning| {
        let text = warning.to_string();
        tracing::warn!(warning = ?text, "audit line not written");
        text
    });

    let output = outcome?;
    for warning in &output.warnings {
        tracing::warn!(warning = ?warning, "store warning");
    }

    let mut extra_warnings: Vec<Value> =
        output.warnings.iter().cloned().map(Value::String).collect();

    if let Some(warning) = audit_warning {
        extra_warnings.push(Value::String(warning));
    }

    let mut value = json(&output.payload)?;
    attach_warnings(&mut value, extra_warnings);
    Ok(value)
}

/// Append `extra` to `value["warnings"]` when non-empty, adding the field if
/// the payload does not already carry one.
fn attach_warnings(value: &mut Value, extra: Vec<Value>) {
    if extra.is_empty() {
        return;
    }
    if let Some(object) = value.as_object_mut() {
        match object.get_mut("warnings").and_then(Value::as_array_mut) {
            Some(existing) => existing.extend(extra),
            None => {
                object.insert(String::from("warnings"), Value::Array(extra));
            }
        }
    }
}

/// The payload as the tool's JSON: the same value `--json` prints.
fn json(payload: &Payload) -> Result<Value, Error> {
    serde_json::to_value(payload.json()).map_err(error::encode_error)
}
