//! The `template` noun: its subcommands, their flags and help, and their
//! handlers. A handler maps the parsed arguments to the `template` app's
//! `Command`, calls `app::template::exec`, and turns the `Outcome` into a
//! payload (STD-02 R2); rendering happens later, in `output`.

use clap::builder::{PossibleValuesParser, TypedValueParser};
use clap::{Args, Subcommand};
use constellation_core::app::template::{self, Outcome, RegisterRequest};
use constellation_core::contract::{Digest, TemplateKind, TemplateName};
use constellation_core::{AuditWarning, Error, Origin, Runtime};
use cw_mcp::schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::Deserialize;
use std::borrow::Cow;

use crate::command::common::input;
use crate::output::{
    Output, Payload, TemplateDetailPayload, TemplateRegisterPayload, TemplateRemovePayload,
    TemplateRowPayload,
};

pub(super) const TEMPLATE_EXAMPLES: &str = "\
Examples:
  constellation template list
  constellation template show constellation-node
  constellation template add studio-hub ~/templates/studio-hub
  constellation template add service git+https://example.com/acme/templates.git#main --kind node
  constellation template remove service --confirm";

const ADD_EXAMPLES: &str = "\
Examples:
  constellation template add studio-hub ~/templates/studio-hub --kind hub
  constellation template add service git+https://example.com/acme/templates.git#main --kind node
  constellation template add studio-hub ~/templates/studio-hub --refresh

Reads the source once and keeps a read-only snapshot named by its digest; a
Git reference is pinned to a full commit, and --digest sha256:<hex> refuses
any other tree. Nothing in it runs. .git/ and .orbit/ are left out; a
constellation.toml or a link leaving the tree is refused. The manifest is the
template's own constellation-template.toml.";

const LIST_EXAMPLES: &str = "\
Examples:
  constellation template list
  constellation template list --kind node --json";

const SHOW_EXAMPLES: &str = "\
Examples:
  constellation template show service
  constellation template show service --files
  constellation template show service --check-source";

const REMOVE_EXAMPLES: &str = "\
Examples:
  constellation template remove service --dry-run
  constellation template remove service --confirm

Workspaces already made from it are untouched.";

/// Verbs on the `template` noun.
#[derive(Debug, Subcommand)]
pub(crate) enum TemplateCommand {
    // Declaration order is the completion contract; display_order controls help.
    /// Keep a directory or Git repository as a template snapshot
    #[command(display_order = 2, after_help = ADD_EXAMPLES)]
    Add(Box<TemplateAddArgs>),
    /// List the templates, built in and registered
    #[command(display_order = 0, after_help = LIST_EXAMPLES)]
    List(TemplateListArgs),
    /// Show one template: source, digest and what could run later
    #[command(display_order = 1, after_help = SHOW_EXAMPLES)]
    Show(TemplateShowArgs),
    /// Forget a registered template and delete its snapshot
    #[command(display_order = 3, after_help = REMOVE_EXAMPLES)]
    Remove(TemplateRemoveArgs),
}

impl From<TemplateCommand> for template::Command {
    fn from(command: TemplateCommand) -> Self {
        match command {
            TemplateCommand::Add(args) => Self::Register(Box::new(RegisterRequest {
                name: args.name,
                source: args.source,
                kind: args.kind,
                summary: args.summary,
                subdir: args.subdir,
                revision: args.revision,
                refresh: args.refresh,
                digest: args.digest,
                dry_run: args.dry_run,
            })),
            TemplateCommand::List(args) => Self::List { kind: args.kind },
            TemplateCommand::Show(args) => Self::Show {
                name: args.name,
                files: args.files,
                check_source: args.check_source,
            },
            TemplateCommand::Remove(args) => Self::Remove {
                name: args.name,
                confirm: args.confirm,
                dry_run: args.dry_run,
            },
        }
    }
}

/// Arguments to `template add`, and the `template_add` tool's
/// input.
#[derive(Debug, Args, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "cw_mcp::schemars")]
pub(crate) struct TemplateAddArgs {
    /// The name to register it under; constellation- is reserved
    #[arg(value_name = "NAME")]
    #[serde(deserialize_with = "input::parsed")]
    #[schemars(with = "String")]
    pub(crate) name: TemplateName,

    /// Where the template is: a directory, or git+<url>[#<reference>]
    #[arg(value_name = "SOURCE")]
    pub(crate) source: String,

    /// Kind of template [default: its manifest's]
    #[arg(long, value_name = "KIND", value_parser = kind_parser())]
    #[serde(default, deserialize_with = "input::parsed_option")]
    #[schemars(with = "Option<KindName>")]
    pub(crate) kind: Option<TemplateKind>,

    /// Say what the template is for [default: its manifest's]
    #[arg(long, value_name = "TEXT")]
    #[serde(default)]
    pub(crate) summary: Option<String>,

    /// The template's directory in the source [default: the source's root]
    #[arg(long, value_name = "DIR")]
    #[serde(default)]
    pub(crate) subdir: Option<String>,

    /// The full commit to pin a Git source to [default: the reference's commit]
    #[arg(long, value_name = "COMMIT")]
    #[serde(default)]
    pub(crate) revision: Option<String>,

    /// Read the source again and take a new snapshot [default: false]
    #[arg(long)]
    #[serde(default)]
    pub(crate) refresh: bool,

    /// Require this digest of the tree, sha256:<hex> [default: any]
    #[arg(long, value_name = "DIGEST")]
    #[serde(default, deserialize_with = "input::parsed_option")]
    #[schemars(with = "Option<String>")]
    pub(crate) digest: Option<Digest>,

    /// Report what would be registered and write nothing [default: false]
    #[arg(long)]
    #[serde(default)]
    pub(crate) dry_run: bool,
}

/// Arguments to `template list`, and the `template_list` tool's input.
#[derive(Debug, Args, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "cw_mcp::schemars")]
pub(crate) struct TemplateListArgs {
    /// Only templates of this kind [default: both]
    #[arg(long, value_name = "KIND", value_parser = kind_parser())]
    #[serde(default, deserialize_with = "input::parsed_option")]
    #[schemars(with = "Option<KindName>")]
    pub(crate) kind: Option<TemplateKind>,
}

/// Arguments to `template show`, and the `template_show` tool's input.
#[derive(Debug, Args, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "cw_mcp::schemars")]
pub(crate) struct TemplateShowArgs {
    /// The template's name
    #[arg(value_name = "NAME")]
    #[serde(deserialize_with = "input::parsed")]
    #[schemars(with = "String")]
    pub(crate) name: TemplateName,

    /// List every file [default: false]
    #[arg(long)]
    #[serde(default)]
    pub(crate) files: bool,

    /// Read the source again to see if it moved [default: false]
    #[arg(long)]
    #[serde(default)]
    pub(crate) check_source: bool,
}

/// Arguments to `template remove`, and the `template_remove` tool's input.
#[derive(Debug, Args, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "cw_mcp::schemars")]
pub(crate) struct TemplateRemoveArgs {
    /// The template's name
    #[arg(value_name = "NAME")]
    #[serde(deserialize_with = "input::parsed")]
    #[schemars(with = "String")]
    pub(crate) name: TemplateName,

    /// Delete the snapshot; required [default: false]
    #[arg(long)]
    #[serde(default)]
    pub(crate) confirm: bool,

    /// Report what would be removed and write nothing [default: false]
    #[arg(long)]
    #[serde(default)]
    pub(crate) dry_run: bool,
}

/// A template kind's schema: a string, one of the names the parser
/// accepts (STD-01 R25).
pub(crate) struct KindName;

impl JsonSchema for KindName {
    fn schema_name() -> Cow<'static, str> {
        Cow::Borrowed("TemplateKind")
    }

    fn json_schema(_generator: &mut SchemaGenerator) -> Schema {
        json_schema!({ "type": "string", "enum": TemplateKind::NAMES })
    }
}

/// The kinds come from the domain type, so help and parsing cannot drift
/// from it (STD-01 R25).
fn kind_parser() -> impl TypedValueParser<Value = TemplateKind> {
    PossibleValuesParser::new(TemplateKind::NAMES).try_map(|value| value.parse::<TemplateKind>())
}

/// Run one `template` verb through the `template` app, pass the payload to
/// `finish`, then settle the audit record.
pub(super) fn run<R>(
    command: TemplateCommand,
    runtime: &Runtime,
    origin: &Origin,
    finish: impl FnOnce(Result<Output, Error>) -> R,
) -> (R, Option<AuditWarning>) {
    let (outcome, audit) =
        template::exec(runtime, origin, template::Command::from(command)).into_parts();
    let rendered = finish(outcome.map(output));
    (rendered, audit.settle())
}

/// The app's outcome as the payload every output mode renders.
fn output(outcome: Outcome) -> Output {
    match outcome {
        Outcome::Registered(report) => {
            let payload = TemplateRegisterPayload::from(&report);
            let notice = payload.notice();
            Output {
                notice,
                ..Output::new(Payload::TemplateRegister(payload))
            }
        }
        Outcome::Listed(templates) => Output::new(Payload::Templates(
            templates
                .items
                .iter()
                .map(TemplateRowPayload::from)
                .collect(),
        ))
        .with_rejected(&templates.rejected),
        Outcome::Shown(detail) => {
            Output::new(Payload::Template(TemplateDetailPayload::from(&*detail)))
        }
        Outcome::Removed(report) => {
            let payload = TemplateRemovePayload::from(&report);
            let notice = payload.notice();
            Output {
                notice,
                ..Output::new(Payload::TemplateRemove(payload))
            }
        }
    }
}
