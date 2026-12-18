//! The `hub` app: Hubs, and the workspace engine that `node` shares.
//!
//! [`exec`] forwards to the kit's chokepoint like every app's. A Hub and a
//! node are both workspaces, made or adopted by the same seven steps
//! (`setup.rs`), with one identity (`identity.rs`), one committed
//! `constellation.toml` (`file.rs`) and an optional Orbit binding
//! (`orbit.rs`). The registry as one value is `book.rs`; changes after
//! setup are `update.rs` and `remove.rs`; what `list`, `show` and `status`
//! read is `report.rs`. The pure rules (cycles, the `INDEX.md` block,
//! relative places, the next steps' text) are `rule.rs`.

mod book;
mod file;
mod identity;
mod orbit;
mod remove;
mod report;
mod rule;
mod setup;
mod update;

/// The engine `node` runs its commands through.
pub(crate) mod engine {
    pub(crate) use super::remove::remove;
    pub(crate) use super::report::{list_nodes, show};
    pub(crate) use super::setup::setup;
    pub(crate) use super::update::update;
}

use constellation_store::contract::{
    DivisionName, Label, StepState, TemplatePin, Tool, WorkspaceId, WorkspaceName,
};
use cw_app::{App, AuditMeta, Finished, Origin};
use cw_base::Kind;
use std::path::PathBuf;

use crate::app::template;
use crate::composition::{Ctx, Runtime};
use crate::host::Host;
use crate::next::Next;

pub(crate) use report::inspect;

/// What the `hub` app can be asked to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// Make a new Hub, or finish one an earlier run left `pending`.
    Init(Box<SetupRequest>),
    /// Adopt an existing directory as a Hub, and the nodes its manifest
    /// lists that sit on this machine.
    Register(Box<SetupRequest>),
    /// Every Hub.
    List {
        /// Only the Hubs in this division.
        division: Option<DivisionName>,
    },
    /// One Hub in detail.
    Show {
        /// Its name or id.
        hub: String,
    },
    /// Change a Hub's fields.
    Update(Box<UpdateRequest>),
    /// Forget a Hub and its memberships; its files stay.
    Remove {
        /// Its name or id.
        hub: String,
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
            Self::Init(_) => Some(AuditMeta::new("hub init")),
            Self::Register(_) => Some(AuditMeta::new("hub register")),
            Self::Update(_) => Some(AuditMeta::new("hub update")),
            Self::Remove { .. } => Some(AuditMeta::new("hub remove")),
        }
    }
}

/// What `init` or `register` was asked, for a Hub or a node.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SetupRequest {
    /// The workspace's name: required by `init`; `register` reads it from
    /// the workspace's manifest or its directory when not given.
    pub name: Option<WorkspaceName>,
    /// `init`: where to make it. `register`: the directory to adopt.
    pub path: Option<String>,
    /// A node's Hub, by name or id.
    pub hub: Option<String>,
    /// `init`: the template to copy.
    pub template: Option<String>,
    /// A Hub's division.
    pub division: Option<DivisionName>,
    /// What it is for.
    pub description: Option<String>,
    /// Its Git remote.
    pub remote: Option<String>,
    /// Its base branch.
    pub branch: Option<String>,
    /// Free metadata.
    pub labels: Vec<Label>,
    /// The tools it uses besides Orbit.
    pub tools: Vec<Tool>,
    /// A node's dependencies, by name or id.
    pub dependencies: Vec<String>,
    /// `register`: give a copied directory an id of its own.
    pub new_id: bool,
    /// Identify it now and bind Orbit later.
    pub without_orbit: bool,
    /// Report what would happen and write nothing.
    pub dry_run: bool,
}

/// What `update` was asked, for a Hub or a node.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UpdateRequest {
    /// The workspace, by name or id.
    pub workspace: String,
    /// A new name.
    pub name: Option<WorkspaceName>,
    /// Where it now sits.
    pub path: Option<String>,
    /// A new description.
    pub description: Option<String>,
    /// A new remote.
    pub remote: Option<String>,
    /// A new base branch.
    pub branch: Option<String>,
    /// A Hub's new division.
    pub division: Option<DivisionName>,
    /// A node's new Hub, by name or id.
    pub hub: Option<String>,
    /// Labels to set.
    pub labels: Vec<Label>,
    /// Tools to add.
    pub tools: Vec<Tool>,
    /// Dependencies to add, by name or id.
    pub dependencies: Vec<String>,
    /// Report what would change and write nothing.
    pub dry_run: bool,
}

/// Which of the two kinds of workspace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// A workspace that coordinates others.
    Hub,
    /// A workspace in a Hub.
    Node,
}

impl Role {
    /// The role's name in output and commands.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Hub => "hub",
            Self::Node => "node",
        }
    }

    /// The template kind it is made from.
    pub(crate) fn kind(self) -> constellation_store::contract::TemplateKind {
        match self {
            Self::Hub => constellation_store::contract::TemplateKind::Hub,
            Self::Node => constellation_store::contract::TemplateKind::Node,
        }
    }
}

/// How a workspace came to this machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum How {
    /// Made by `init` from a template.
    Init,
    /// Adopted by `register`.
    Register,
}

impl How {
    /// The verb's name.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Init => "init",
            Self::Register => "register",
        }
    }
}

/// What `init` or `register` produced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// What `init` or `register` did or would do.
    Set(Box<SetupReport>),
    /// Every Hub.
    Listed(crate::app::Listing<Vec<HubInfo>>),
    /// One Hub.
    Shown(Box<WorkspaceDetail>),
    /// What `update` did or would do.
    Updated(Box<UpdateReport>),
    /// What `remove` did or would do.
    Removed(RemoveReport),
}

/// Where a registered workspace's id came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IdSource {
    /// Made now: `init`, or nothing recorded one.
    Minted,
    /// The workspace's own `constellation.toml`.
    OwnFile,
    /// An entry in its Hub's manifest.
    HubManifest,
    /// A registry row for this path.
    Registry,
    /// Made now by `--new-id`, replacing a copied file's.
    NewId,
}

impl IdSource {
    /// The source's name in output.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Minted => "new",
            Self::OwnFile => "constellation.toml",
            Self::HubManifest => "hub manifest",
            Self::Registry => "registry",
            Self::NewId => "new (--new-id)",
        }
    }
}

/// One of the seven steps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Everything that could refuse, before any write.
    Check,
    /// The id, name and path reserved as a `pending` row.
    Reserve,
    /// The directory, `git init` and the template's files.
    Create,
    /// `constellation.toml`, the Hub's manifest and `INDEX.md`.
    Identify,
    /// The Orbit binding.
    Orbit,
    /// Each tool's workspace step.
    Tools,
    /// The row marked `ready`.
    Ready,
}

impl Step {
    /// The step's name in output.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Check => "check",
            Self::Reserve => "reserve",
            Self::Create => "create",
            Self::Identify => "identify",
            Self::Orbit => "orbit",
            Self::Tools => "tools",
            Self::Ready => "ready",
        }
    }

    /// The step's number, 1 to 7.
    #[must_use]
    pub fn number(self) -> u8 {
        match self {
            Self::Check => 1,
            Self::Reserve => 2,
            Self::Create => 3,
            Self::Identify => 4,
            Self::Orbit => 5,
            Self::Tools => 6,
            Self::Ready => 7,
        }
    }
}

/// What one step did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepResult {
    /// It changed something.
    Done,
    /// Its result was already there.
    Unchanged,
    /// It does not apply to this command.
    Skipped,
    /// It is left for later: Orbit not bound.
    Pending,
    /// A dry run: it would change something.
    Would,
}

impl StepResult {
    /// The result's name in output.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Done => "done",
            Self::Unchanged => "unchanged",
            Self::Skipped => "skipped",
            Self::Pending => "pending",
            Self::Would => "would do",
        }
    }
}

/// One step and what it did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StepReport {
    /// Which step.
    pub step: Step,
    /// What it did.
    pub result: StepResult,
    /// What it acted on.
    pub detail: Option<String>,
}

/// What happened to one file a command writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileChange {
    /// Written now.
    Created,
    /// Already there with these bytes.
    Unchanged,
    /// Already there with other bytes, and kept.
    Kept,
    /// The CLI's own file, rewritten.
    Replaced,
    /// A dry run: it would be written.
    WouldCreate,
    /// A dry run: something is there already and would be kept.
    WouldKeep,
}

impl FileChange {
    /// The change's name in output.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Unchanged => "unchanged",
            Self::Kept => "kept",
            Self::Replaced => "replaced",
            Self::WouldCreate => "would create",
            Self::WouldKeep => "would keep",
        }
    }
}

/// One file a command wrote or would write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileReport {
    /// Where it is.
    pub path: PathBuf,
    /// What happened to it.
    pub change: FileChange,
}

/// One node a Hub's manifest lists, as `hub register` found it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeFound {
    /// Its name in the manifest.
    pub name: String,
    /// Its id in the manifest.
    pub id: WorkspaceId,
    /// Where it should be, when the manifest says.
    pub path: Option<PathBuf>,
    /// What happened.
    pub result: NodeResult,
    /// Why it was refused.
    pub detail: Option<String>,
}

/// What `hub register` did with one node of the manifest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeResult {
    /// Recorded now.
    Registered,
    /// Already recorded.
    Unchanged,
    /// A dry run: it would be recorded.
    Would,
    /// Not on this machine.
    Missing,
    /// Its directory holds another id, or it could not be recorded.
    Refused,
}

impl NodeResult {
    /// The result's name in output.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Registered => "registered",
            Self::Unchanged => "unchanged",
            Self::Would => "would register",
            Self::Missing => "missing",
            Self::Refused => "refused",
        }
    }
}

/// What `init` or `register` did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetupReport {
    /// Hub or node.
    pub role: Role,
    /// Init or register.
    pub how: How,
    /// Its id.
    pub id: WorkspaceId,
    /// Where the id came from.
    pub id_source: IdSource,
    /// Its name.
    pub name: WorkspaceName,
    /// Where it sits.
    pub path: PathBuf,
    /// A node's Hub.
    pub hub: Option<WorkspaceName>,
    /// The template it was made from.
    pub template: Option<TemplatePin>,
    /// Each step and what it did.
    pub steps: Vec<StepReport>,
    /// The files written or kept.
    pub files: Vec<FileReport>,
    /// The Orbit workspace it is bound to.
    pub orbit: Option<String>,
    /// `pending` or `ready`.
    pub state: StepState,
    /// It has an id and a registry row.
    pub identified: bool,
    /// For `hub register`: the nodes its manifest lists.
    pub nodes: Vec<NodeFound>,
    /// What to run next.
    pub next: Vec<Next>,
    /// Whether this was a dry run.
    pub dry_run: bool,
}

/// One Hub, as `list` shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HubInfo {
    /// Its id.
    pub id: WorkspaceId,
    /// Its name.
    pub name: WorkspaceName,
    /// Its division.
    pub division: Option<DivisionName>,
    /// Where it sits.
    pub path: PathBuf,
    /// `pending` or `ready`.
    pub state: StepState,
    /// How many nodes it has here.
    pub nodes: usize,
    /// Its own parent Hub.
    pub parent: Option<WorkspaceName>,
}

/// One node, as `node list` shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeInfo {
    /// Its id.
    pub id: WorkspaceId,
    /// Its name.
    pub name: WorkspaceName,
    /// Its Hub.
    pub hub: Option<WorkspaceName>,
    /// Where it sits.
    pub path: PathBuf,
    /// `pending` or `ready`.
    pub state: StepState,
    /// Whether it is a Hub too.
    pub is_hub: bool,
    /// The names of what it needs.
    pub depends_on: Vec<String>,
}

/// One check `status` and `show` make on a workspace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Check {
    /// `path`, `identity`, `manifest`, `orbit`, `tool:<name>`, `dependency`
    /// or `template`.
    pub check: String,
    /// Whether it passes.
    pub ok: bool,
    /// Why it fails.
    pub detail: Option<String>,
}

/// One tool a workspace uses, and whether its workspace step is done.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolUse {
    /// Which tool.
    pub tool: Tool,
    /// `pending` or `ready`.
    pub state: StepState,
}

/// Another workspace, named for a reader.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkspaceRef {
    /// Its id.
    pub id: WorkspaceId,
    /// Its name.
    pub name: String,
    /// Its Hub's name, when it has one.
    pub hub: Option<String>,
    /// Whether this machine knows it.
    pub known: bool,
}

/// One workspace in detail, as `show` and `status` report it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkspaceDetail {
    /// Its id.
    pub id: WorkspaceId,
    /// Its name.
    pub name: String,
    /// Hub or node (a Hub that is also a node is a Hub).
    pub role: Role,
    /// Where it sits; `None` for a node only a manifest names.
    pub path: Option<PathBuf>,
    /// What it is for.
    pub description: Option<String>,
    /// `pending` or `ready`; `None` when not registered here.
    pub state: Option<StepState>,
    /// It has an id and a registry row.
    pub identified: bool,
    /// Orbit is bound to it.
    pub operational: bool,
    /// A Hub's division.
    pub division: Option<DivisionName>,
    /// Its Hub, when it is a node.
    pub hub: Option<String>,
    /// Its remote.
    pub remote: Option<String>,
    /// Its base branch.
    pub branch: Option<String>,
    /// Its Orbit workspace.
    pub orbit: Option<String>,
    /// The template it was made from.
    pub template: Option<TemplatePin>,
    /// What it needs.
    pub depends_on: Vec<WorkspaceRef>,
    /// What needs it.
    pub needed_by: Vec<WorkspaceRef>,
    /// The tools it uses.
    pub tools: Vec<ToolUse>,
    /// Its labels.
    pub labels: Vec<Label>,
    /// The checks.
    pub checks: Vec<Check>,
    /// A Hub's nodes.
    pub nodes: Vec<WorkspaceDetail>,
}

/// What `update` changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateReport {
    /// Hub or node.
    pub role: Role,
    /// Its id.
    pub id: WorkspaceId,
    /// Its name after the update.
    pub name: WorkspaceName,
    /// Each field changed: its name, the old value and the new.
    pub changes: Vec<FieldChange>,
    /// The files rewritten.
    pub files: Vec<FileReport>,
    /// What to run next.
    pub next: Vec<Next>,
    /// Whether this was a dry run.
    pub dry_run: bool,
}

/// One field `update` changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldChange {
    /// The field.
    pub field: String,
    /// Its value before.
    pub old: Option<String>,
    /// Its value after.
    pub new: Option<String>,
}

/// What `remove` forgot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoveReport {
    /// Hub or node.
    pub role: Role,
    /// Its id.
    pub id: WorkspaceId,
    /// Its name.
    pub name: WorkspaceName,
    /// Where it sits; its files stay.
    pub path: PathBuf,
    /// What was forgotten, one line each.
    pub forgotten: Vec<String>,
    /// The files rewritten (a Hub's manifest and `INDEX.md`).
    pub files: Vec<FileReport>,
    /// Whether this was a dry run.
    pub dry_run: bool,
}

/// Why a `hub` or `node` command failed. `#[non_exhaustive]`: it is public
/// (STD-02 R11).
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// A remote contains credentials.
    #[error("embedded credentials are refused; use a Git credential helper or SSH agent")]
    RemoteCredentials,
    /// `init` was given no name.
    #[error("name the workspace: {role} init <name>")]
    NameRequired {
        /// Hub or node.
        role: &'static str,
    },
    /// `register` could not tell the workspace's name.
    #[error("{} is not a usable workspace name; pass --name", path.display())]
    NameUnreadable {
        /// The directory.
        path: PathBuf,
    },
    /// A relative path with no current directory to read it against.
    #[error("cannot read the relative path {text}: pass an absolute one")]
    PathRelative {
        /// The text given.
        text: String,
    },
    /// The name belongs to another workspace.
    #[error("the name {name} is taken by the workspace at {}", holder.display())]
    NameTaken {
        /// The name.
        name: String,
        /// Where its holder sits.
        holder: PathBuf,
    },
    /// The path belongs to another workspace.
    #[error("{} is registered to {holder}", path.display())]
    PathRegistered {
        /// The path.
        path: PathBuf,
        /// The workspace there.
        holder: String,
    },
    /// The id is registered at another path that still exists.
    #[error(
        "{id} is already registered at {}, which still exists; this is a copy: \
         pass --new-id to give {} an id of its own",
        other.display(), path.display()
    )]
    IdDuplicate {
        /// The id.
        id: WorkspaceId,
        /// The path being registered.
        path: PathBuf,
        /// Where the id is registered.
        other: PathBuf,
    },
    /// The Hub's manifest names another id for this directory.
    #[error(
        "{hub}'s manifest names {expected} for {}, but its constellation.toml \
         holds {found}; decide which file is right before registering",
        path.display()
    )]
    IdConflict {
        /// The Hub.
        hub: String,
        /// The directory.
        path: PathBuf,
        /// The manifest's id.
        expected: WorkspaceId,
        /// The directory's id.
        found: WorkspaceId,
    },
    /// A workspace's file belongs to a different workspace.
    #[error(
        "The workspace at {} is registered as {expected}, but its constellation.toml holds {found}; \
         decide which file is right before continuing", path.display()
    )]
    HubIdConflict {
        /// The workspace directory.
        path: PathBuf,
        /// Registry identity.
        expected: WorkspaceId,
        /// File identity.
        found: WorkspaceId,
    },
    /// Another writer already holds the destination manifest path.
    #[error("{} holds another file; it was left alone", path.display())]
    DestinationOccupied {
        /// The destination manifest path.
        path: PathBuf,
    },
    /// `init` was pointed at a directory with content.
    #[error(
        "{} is not empty: a template is never laid over existing content; to \
         adopt it run `constellation {role} register {}`",
        path.display(), path.display()
    )]
    TargetNotEmpty {
        /// The directory.
        path: PathBuf,
        /// Hub or node.
        role: &'static str,
    },
    /// `register` was pointed at something that is not a directory.
    #[error("{} is not a directory", path.display())]
    PathMissing {
        /// The path.
        path: PathBuf,
    },
    /// A path the CLI would write goes through a link out of the workspace.
    #[error(
        "{} resolves to {}, outside the workspace {}; a link in the workspace leaves it",
        path.display(), resolved.display(), root.display()
    )]
    PathLeavesWorkspace {
        /// The path to write.
        path: PathBuf,
        /// Where its nearest existing part really is.
        resolved: PathBuf,
        /// The workspace.
        root: PathBuf,
    },
    /// A flag disagrees with the workspace's own `constellation.toml`.
    #[error(
        "--{field} {given} disagrees with {}, which says {held}; the file wins: \
         change it with `constellation {role} update`",
        path.display()
    )]
    ManifestDiffers {
        /// The flag.
        field: &'static str,
        /// The flag's value.
        given: String,
        /// The file's value.
        held: String,
        /// The file.
        path: PathBuf,
        /// Hub or node.
        role: &'static str,
    },
    /// The workspace exists with the other role.
    #[error("{name} is registered as a {actual}, not a {wanted}")]
    RoleDiffers {
        /// The workspace.
        name: String,
        /// Its role.
        actual: &'static str,
        /// The role asked for.
        wanted: &'static str,
    },
    /// A resumed `init` names another template.
    #[error("{name} was started from {recorded}; a resumed init cannot switch to {given}")]
    TemplateDiffers {
        /// The workspace.
        name: String,
        /// The template it was started from.
        recorded: String,
        /// The template named now.
        given: String,
    },
    /// A tool named in `--tool` is not installed.
    #[error("{tool} is not installed; install it before naming it in --tool")]
    ToolAbsent {
        /// The tool.
        tool: Tool,
    },
    /// Orbit is not installed.
    #[error("Orbit is not installed, and a {role} needs it to operate")]
    OrbitAbsent {
        /// Hub or node.
        role: &'static str,
    },
    /// Orbit is installed but its first run has not happened.
    #[error(
        "Orbit is installed but not initialised, and a {role} needs it to operate; \
         run `{init}`"
    )]
    OrbitNotReady {
        /// Hub or node.
        role: &'static str,
        /// The command that sets Orbit up, on the registry this run binds in.
        init: String,
    },
    /// Orbit uses the name at another path.
    #[error(
        "Orbit already has a workspace named {name} at {path}; run `{init}` in {} \
         and run this again to adopt it",
        here.display()
    )]
    OrbitNameTaken {
        /// The name.
        name: String,
        /// Where Orbit's workspace of that name sits.
        path: String,
        /// The command that makes the workspace under another name, on the
        /// registry this run binds in.
        init: String,
        /// The directory being bound.
        here: PathBuf,
    },
    /// Orbit failed or printed something unexpected.
    #[error("{action} failed: {detail}")]
    OrbitFailed {
        /// What was run.
        action: String,
        /// Orbit's first error line.
        detail: String,
    },
    /// No workspace has the name or id.
    #[error("no workspace is named {text}; known: {}", or_none(known))]
    Unknown {
        /// The text given.
        text: String,
        /// The registered names.
        known: Vec<String>,
    },
    /// The workspace is not a Hub.
    #[error("{name} is not a Hub; Hubs: {}", or_none(known))]
    NotAHub {
        /// The workspace.
        name: String,
        /// The registered Hubs.
        known: Vec<String>,
    },
    /// The workspace is not in a Hub.
    #[error("{name} is not a node of any Hub")]
    NotANode {
        /// The workspace.
        name: String,
    },
    /// `node` without `--hub` outside every Hub.
    #[error(
        "pass --hub: the current directory is inside no registered Hub; Hubs: {}",
        or_none(known)
    )]
    HubRequired {
        /// The registered Hubs.
        known: Vec<String>,
    },
    /// A dependency names no known workspace.
    #[error(
        "no workspace is named {text}, so it cannot be a dependency; known: {}",
        or_none(known)
    )]
    DependencyUnknown {
        /// The text given.
        text: String,
        /// The registered names.
        known: Vec<String>,
    },
    /// A dependency would close a cycle.
    #[error("{} would be a cycle of dependencies", chain.join(" -> "))]
    DependencyCycle {
        /// The names around the cycle.
        chain: Vec<String>,
    },
    /// A Hub would become its own ancestor.
    #[error("{} would be a cycle of Hubs", chain.join(" -> "))]
    HubCycle {
        /// The names around the cycle.
        chain: Vec<String>,
    },
    /// The command forgets records and was not confirmed.
    #[error("{action} forgets registry records; pass --confirm")]
    ConfirmRequired {
        /// What was asked.
        action: String,
    },
    /// A step after the check failed; earlier steps are kept.
    #[error(
        "step {} ({}) failed: {cause}; the workspace remains {}: fix it and \
         run `{rerun}` again",
        step.number(), step.as_str(), state.as_str()
    )]
    StepFailed {
        /// Which step.
        step: Step,
        /// The state preserved when setup reserved the workspace.
        state: StepState,
        /// The command that resumes.
        rerun: String,
        /// Why.
        cause: Box<Error>,
    },
    /// The template could not be used.
    #[error(transparent)]
    Template(#[from] template::Error),
    /// The registry, a file or a port refused or failed, with its own code.
    #[error(transparent)]
    Failed(#[from] cw_base::Error),
}

impl Error {
    /// A stable `snake_case` code for this failure (STD-01 R19).
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::RemoteCredentials => "remote_credentials",
            Self::NameRequired { .. } => "name_required",
            Self::NameUnreadable { .. } => "name_unreadable",
            Self::PathRelative { .. } => "path_relative",
            Self::NameTaken { .. } => "name_taken",
            Self::PathRegistered { .. } => "path_registered",
            Self::IdDuplicate { .. } => "id_duplicate",
            Self::IdConflict { .. } | Self::HubIdConflict { .. } => "id_conflict",
            Self::DestinationOccupied { .. } => "path_occupied",
            Self::TargetNotEmpty { .. } => "target_not_empty",
            Self::PathLeavesWorkspace { .. } => "path_leaves_workspace",
            Self::PathMissing { .. } => "path_missing",
            Self::ManifestDiffers { .. } => "manifest_differs",
            Self::RoleDiffers { .. } => "role_differs",
            Self::TemplateDiffers { .. } => "template_differs",
            Self::ToolAbsent { .. } => "tool_absent",
            Self::OrbitAbsent { .. } => "orbit_absent",
            Self::OrbitNotReady { .. } => "orbit_not_ready",
            Self::OrbitNameTaken { .. } => "orbit_name_taken",
            Self::OrbitFailed { .. } => "orbit_failed",
            Self::Unknown { .. } => "workspace_unknown",
            Self::NotAHub { .. } => "not_a_hub",
            Self::NotANode { .. } => "not_a_node",
            Self::HubRequired { .. } => "hub_required",
            Self::DependencyUnknown { .. } => "dependency_unknown",
            Self::DependencyCycle { .. } => "dependency_cycle",
            Self::HubCycle { .. } => "hub_cycle",
            Self::ConfirmRequired { .. } => "confirm_required",
            Self::StepFailed { cause, .. } => cause.code(),
            Self::Template(err) => err.code(),
            Self::Failed(err) => err.code(),
        }
    }

    /// How this failure is classified.
    #[must_use]
    pub fn kind(&self) -> Kind {
        match self {
            Self::RemoteCredentials
            | Self::NameRequired { .. }
            | Self::NameUnreadable { .. }
            | Self::PathRelative { .. }
            | Self::HubRequired { .. }
            | Self::ConfirmRequired { .. } => Kind::Usage,
            Self::NameTaken { .. }
            | Self::PathRegistered { .. }
            | Self::IdDuplicate { .. }
            | Self::IdConflict { .. }
            | Self::HubIdConflict { .. }
            | Self::DestinationOccupied { .. }
            | Self::TargetNotEmpty { .. }
            | Self::PathLeavesWorkspace { .. }
            | Self::ManifestDiffers { .. }
            | Self::RoleDiffers { .. }
            | Self::TemplateDiffers { .. }
            | Self::ToolAbsent { .. }
            | Self::OrbitAbsent { .. }
            | Self::OrbitNotReady { .. }
            | Self::OrbitNameTaken { .. }
            | Self::NotAHub { .. }
            | Self::NotANode { .. }
            | Self::DependencyCycle { .. }
            | Self::HubCycle { .. } => Kind::Refused,
            Self::PathMissing { .. } | Self::Unknown { .. } | Self::DependencyUnknown { .. } => {
                Kind::NotFound
            }
            Self::OrbitFailed { .. } => Kind::Io,
            Self::StepFailed { cause, .. } => cause.kind(),
            Self::Template(err) => err.kind(),
            Self::Failed(err) => err.kind(),
        }
    }
}

/// The `hub` app's one translator into the workspace's error type
/// (STD-02 R12).
impl From<Error> for cw_base::Error {
    fn from(err: Error) -> Self {
        if let Error::Failed(inner) = err {
            return inner;
        }
        if let Error::Template(inner) = err {
            return inner.into();
        }
        Self::new(err.kind(), err.code(), err)
    }
}

/// The `hub` app as the kit's chokepoint sees it.
#[derive(Debug)]
pub(crate) struct HubApp;

impl App for HubApp {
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
            Command::Init(request) => setup::setup(ctx, Role::Hub, How::Init, &request)
                .map(|report| Outcome::Set(Box::new(report))),
            Command::Register(request) => setup::setup(ctx, Role::Hub, How::Register, &request)
                .map(|report| Outcome::Set(Box::new(report))),
            Command::List { division } => {
                let snapshot = ctx.state().store().read()?;
                let items = report::list_hubs(ctx, division.as_ref(), &snapshot)?;
                Ok(Outcome::Listed(crate::app::Listing::from_snapshot(
                    items, &snapshot,
                )?))
            }
            Command::Show { hub } => {
                report::show(ctx, Role::Hub, &hub).map(|detail| Outcome::Shown(Box::new(detail)))
            }
            Command::Update(request) => update::update(ctx, Role::Hub, &request)
                .map(|report| Outcome::Updated(Box::new(report))),
            Command::Remove {
                hub,
                confirm,
                dry_run,
            } => {
                if !confirm && !dry_run {
                    return Err(Error::ConfirmRequired {
                        action: format!("hub remove {hub}"),
                    });
                }
                remove::remove(ctx, Role::Hub, &hub, dry_run).map(Outcome::Removed)
            }
        }
    }

    fn target(outcome: &Outcome) -> Option<String> {
        target_of(outcome)
    }
}

/// `items` joined, or `none`.
fn or_none(items: &[String]) -> String {
    if items.is_empty() {
        String::from("none")
    } else {
        items.join(", ")
    }
}

/// The workspace an outcome acted on, for the audit line.
fn target_of(outcome: &Outcome) -> Option<String> {
    match outcome {
        Outcome::Set(report) => Some(report.id.to_string()),
        Outcome::Updated(report) => Some(report.id.to_string()),
        Outcome::Removed(report) => Some(report.id.to_string()),
        Outcome::Listed(_) | Outcome::Shown(_) => None,
    }
}

/// Run one `hub` command through the kit's chokepoint, for the client
/// `origin`.
pub fn exec(runtime: &Runtime, origin: &Origin, command: Command) -> Finished<Outcome> {
    cw_app::exec::<HubApp>(runtime, origin, command)
}
