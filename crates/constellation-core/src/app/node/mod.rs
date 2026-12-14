//! The `node` app: workspaces in a Hub. A node is made or adopted by the
//! same seven steps as a Hub, through the `hub` app's engine, and is listed
//! in its Hub's manifest and `INDEX.md`. A Hub registered as a node of
//! another makes a parent Hub; the cycle check refuses a Hub that would
//! become its own ancestor.
//!
//! [`exec`] forwards to the kit's chokepoint like every app's.

use cw_app::{App, AuditMeta, Finished, Origin};

use crate::app::hub::{
    self, How, NodeInfo, RemoveReport, Role, SetupReport, SetupRequest, UpdateReport,
    UpdateRequest, WorkspaceDetail,
};
use crate::composition::{Ctx, Runtime};
use crate::host::Host;

/// A `node` command fails as the workspace engine does.
pub use crate::app::hub::Error;

/// What the `node` app can be asked to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// Make a new node in a Hub, or finish one left `pending`.
    Init(Box<SetupRequest>),
    /// Adopt an existing repository as a node of a Hub.
    Register(Box<SetupRequest>),
    /// Every node.
    List {
        /// Only the nodes of this Hub.
        hub: Option<String>,
    },
    /// One node in detail.
    Show {
        /// Its name or id.
        node: String,
    },
    /// Change a node's fields, or move it to another Hub.
    Update(Box<UpdateRequest>),
    /// Take a node out of the registry and its Hub's manifest; its files
    /// stay.
    Remove {
        /// Its name or id.
        node: String,
        /// Required (STD-01 R5).
        confirm: bool,
        /// Report what would be forgotten and write nothing.
        dry_run: bool,
    },
}

impl Command {
    /// What the audit log records. Reads and dry runs write nothing.
    pub(crate) fn audit(&self) -> Option<AuditMeta> {
        match self {
            Self::List { .. } | Self::Show { .. } => None,
            Self::Init(request) | Self::Register(request) if request.dry_run => None,
            Self::Update(request) if request.dry_run => None,
            Self::Remove { dry_run: true, .. } => None,
            Self::Init(_) => Some(AuditMeta::new("node init")),
            Self::Register(_) => Some(AuditMeta::new("node register")),
            Self::Update(_) => Some(AuditMeta::new("node update")),
            Self::Remove { .. } => Some(AuditMeta::new("node remove")),
        }
    }
}

/// What a `node` command produced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// What `init` or `register` did or would do.
    Set(Box<SetupReport>),
    /// Every node.
    Listed(crate::app::Listing<Vec<NodeInfo>>),
    /// One node.
    Shown(Box<WorkspaceDetail>),
    /// What `update` did or would do.
    Updated(Box<UpdateReport>),
    /// What `remove` did or would do.
    Removed(RemoveReport),
}

/// The `node` app as the kit's chokepoint sees it.
#[derive(Debug)]
pub(crate) struct NodeApp;

impl App for NodeApp {
    type State = Host;
    type Command = Command;
    type Outcome = Outcome;
    type Error = Error;

    fn audit(command: &Command) -> Option<AuditMeta> {
        command.audit()
    }

    /// Dispatch only: the error translation is the chokepoint's.
    fn run(ctx: &Ctx<'_>, command: Command) -> Result<Outcome, Error> {
        match command {
            Command::Init(request) => hub::engine::setup(ctx, Role::Node, How::Init, &request)
                .map(|report| Outcome::Set(Box::new(report))),
            Command::Register(request) => {
                hub::engine::setup(ctx, Role::Node, How::Register, &request)
                    .map(|report| Outcome::Set(Box::new(report)))
            }
            Command::List { hub } => {
                let snapshot = ctx.state().store().read()?;
                let items = hub::engine::list_nodes(ctx, hub.as_deref(), &snapshot)?;
                Ok(Outcome::Listed(crate::app::Listing::from_snapshot(
                    items, &snapshot,
                )?))
            }
            Command::Show { node } => hub::engine::show(ctx, Role::Node, &node)
                .map(|detail| Outcome::Shown(Box::new(detail))),
            Command::Update(request) => hub::engine::update(ctx, Role::Node, &request)
                .map(|report| Outcome::Updated(Box::new(report))),
            Command::Remove {
                node,
                confirm,
                dry_run,
            } => {
                if !confirm && !dry_run {
                    return Err(Error::ConfirmRequired {
                        action: format!("node remove {node}"),
                    });
                }
                hub::engine::remove(ctx, Role::Node, &node, dry_run).map(Outcome::Removed)
            }
        }
    }

    fn target(outcome: &Outcome) -> Option<String> {
        match outcome {
            Outcome::Set(report) => Some(report.id.to_string()),
            Outcome::Updated(report) => Some(report.id.to_string()),
            Outcome::Removed(report) => Some(report.id.to_string()),
            Outcome::Listed(_) | Outcome::Shown(_) => None,
        }
    }
}

/// Run one `node` command through the kit's chokepoint, for the client
/// `origin`.
pub fn exec(runtime: &Runtime, origin: &Origin, command: Command) -> Finished<Outcome> {
    cw_app::exec::<NodeApp>(runtime, origin, command)
}
