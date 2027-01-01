//! The `template` app: the trees `hub init` and `node init` copy. Two are
//! built in; a user registers their own from a directory or a Git
//! repository, and each is kept as an unchanging, digest-checked snapshot
//! under `templates/sha256-<digest>/`.
//!
//! [`exec`] forwards to the kit's chokepoint like every app's. The flows are
//! `register.rs`, `report.rs` (`list` and `show`), `remove.rs` and
//! `resolve.rs` (a template opened for use, its digest checked again); the
//! pure rules are `rule.rs`, and the built-in trees `builtin.rs`.

mod builtin;
mod register;
mod remove;
mod report;
mod resolve;
mod rule;

use constellation_store::contract::{Digest, TemplateKind, TemplateName};
use cw_app::{App, AuditMeta, Finished, Origin};
use cw_base::Kind;
use std::path::PathBuf;
use time::OffsetDateTime;

use crate::app::Listing;
use crate::composition::{Ctx, Runtime};
use crate::host::Host;

pub(crate) use resolve::{Entry, Resolved, resolve};
pub(crate) use rule::{Values, absolute, is_commit, normalize, subdir_ok};

/// What the `template` app can be asked to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// Read a source once and keep it as a snapshot under a name.
    Register(Box<RegisterRequest>),
    /// Every template, built in and registered.
    List {
        /// Only templates of this kind.
        kind: Option<TemplateKind>,
    },
    /// One template in detail.
    Show {
        /// Its name.
        name: TemplateName,
        /// List every file.
        files: bool,
        /// Read the source again and say whether it has moved on.
        check_source: bool,
    },
    /// Forget a registered template and delete its snapshot.
    Remove {
        /// Its name.
        name: TemplateName,
        /// Required: the snapshot is deleted (STD-01 R5).
        confirm: bool,
        /// Report what would be removed and write nothing.
        dry_run: bool,
    },
}

impl Command {
    /// What the audit log records. Reads and dry runs write nothing.
    pub(crate) fn audit(&self) -> Option<AuditMeta> {
        match self {
            Self::List { .. } | Self::Show { .. } => None,
            Self::Register(request) if request.dry_run => None,
            Self::Remove { dry_run: true, .. } => None,
            Self::Register(_) => Some(AuditMeta::new("template add")),
            Self::Remove { .. } => Some(AuditMeta::new("template remove")),
        }
    }
}

/// What `template add` was asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegisterRequest {
    /// The name to register under.
    pub name: TemplateName,
    /// A directory, or `git+<url>[#<reference>]`.
    pub source: String,
    /// What it makes, when its manifest does not say.
    pub kind: Option<TemplateKind>,
    /// What it is for, when its manifest does not say.
    pub summary: Option<String>,
    /// The directory inside the source the template is.
    pub subdir: Option<String>,
    /// The full commit to pin a Git source to.
    pub revision: Option<String>,
    /// Read the source again and take a new snapshot.
    pub refresh: bool,
    /// The digest the tree must have.
    pub digest: Option<Digest>,
    /// Report what would be registered and write nothing.
    pub dry_run: bool,
}

/// What a `template` command produced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// What `add` did or would do.
    Registered(RegisterReport),
    /// Every template.
    Listed(Listing<Vec<TemplateInfo>>),
    /// One template.
    Shown(Box<TemplateDetail>),
    /// What `remove` did or would do.
    Removed(RemoveReport),
}

/// Where a template comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TemplateOrigin {
    /// Compiled into this program.
    BuiltIn,
    /// Registered by the user.
    Registered,
}

impl TemplateOrigin {
    /// The origin's name in output.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::BuiltIn => "built-in",
            Self::Registered => "registered",
        }
    }
}

/// One template, as `list` shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TemplateInfo {
    /// Its name.
    pub name: String,
    /// What it makes.
    pub kind: TemplateKind,
    /// Built in or registered.
    pub origin: TemplateOrigin,
    /// Where it was read from; `None` for a built-in one.
    pub source: Option<String>,
    /// The directory inside the source.
    pub subdir: Option<String>,
    /// The reference a Git source was resolved from.
    pub reference: Option<String>,
    /// The commit a Git source was pinned to.
    pub revision: Option<String>,
    /// The snapshot's digest.
    pub digest: Digest,
    /// What it is for.
    pub summary: Option<String>,
    /// When it was registered.
    pub registered_at: Option<OffsetDateTime>,
    /// For a directory source: whether it no longer has the snapshot's
    /// digest. `None` when not compared (a Git source, or a missing one).
    pub source_changed: Option<bool>,
}

/// One template in detail, for `show`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TemplateDetail {
    /// What `list` shows.
    pub info: TemplateInfo,
    /// The snapshot, for a registered template.
    pub snapshot: Option<PathBuf>,
    /// Whether the snapshot still has its digest.
    pub verified: bool,
    /// How many files it holds.
    pub file_count: usize,
    /// How many of them are executable.
    pub executables: usize,
    /// How many are CI workflows.
    pub ci_workflows: usize,
    /// How many are agent instruction files.
    pub agent_files: usize,
    /// The files whose placeholders are filled.
    pub substitutes: Vec<String>,
    /// The commands printed after `init`.
    pub next: Vec<String>,
    /// Every file, when asked for.
    pub files: Option<Vec<TemplateFile>>,
    /// For `--check-source`: whether the source has moved on.
    pub source_changed: Option<bool>,
}

/// One file of a template.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TemplateFile {
    /// Its path, `/`-separated.
    pub path: String,
    /// Whether it is executable.
    pub executable: bool,
    /// A link's target.
    pub link: Option<String>,
    /// Whether it is a CI workflow.
    pub ci_workflow: bool,
    /// Whether it is an agent instruction file.
    pub agent_instructions: bool,
}

/// What `add` did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegisterReport {
    /// The name.
    pub name: TemplateName,
    /// What it makes.
    pub kind: TemplateKind,
    /// The source, as recorded.
    pub source: String,
    /// The directory inside the source.
    pub subdir: Option<String>,
    /// The reference a Git source was resolved from.
    pub reference: Option<String>,
    /// The commit it was pinned to.
    pub revision: Option<String>,
    /// The snapshot's digest.
    pub digest: Digest,
    /// Where the snapshot is.
    pub snapshot: PathBuf,
    /// What happened.
    pub result: RegisterResult,
    /// For an unchanged registration: whether the source has moved on.
    pub source_changed: Option<bool>,
    /// For an unchanged registration whose source has moved on: the
    /// command that takes it, runnable as written (STD-02 R26).
    pub refresh_command: Option<String>,
    /// The top-level directories left out of the snapshot.
    pub excluded: Vec<String>,
}

/// What `add` did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegisterResult {
    /// A new name was registered.
    Registered,
    /// The name points at a new snapshot.
    Refreshed,
    /// The name was registered already from this source.
    Unchanged,
    /// A dry run: it would register.
    WouldRegister,
    /// A dry run: it would refresh.
    WouldRefresh,
}

impl RegisterResult {
    /// The result's name in output.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Registered => "registered",
            Self::Refreshed => "refreshed",
            Self::Unchanged => "unchanged",
            Self::WouldRegister => "would register",
            Self::WouldRefresh => "would refresh",
        }
    }
}

/// What `remove` did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoveReport {
    /// The name.
    pub name: TemplateName,
    /// The snapshot's digest.
    pub digest: Digest,
    /// Whether the snapshot was (or would be) deleted: no other name
    /// points at it.
    pub snapshot_removed: bool,
    /// Whether this was a dry run.
    pub dry_run: bool,
}

/// Why a `template` command failed. `#[non_exhaustive]`: it is public
/// (STD-02 R11).
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The name belongs to the built-in templates.
    #[error(
        "'{name}' starts with constellation-, which belongs to the built-in templates; pick another name"
    )]
    NameReserved {
        /// The name.
        name: TemplateName,
    },
    /// The name is registered from another source.
    #[error("{name} is already registered from {existing}; pick another name")]
    SourceDiffers {
        /// The name.
        name: TemplateName,
        /// Its source.
        existing: String,
    },
    /// A relative directory with no current directory to read it against.
    #[error("cannot read the relative source {source_text}: pass an absolute directory")]
    RelativeSource {
        /// The text given.
        source_text: String,
    },
    /// The resolved directory cannot be stored exactly in the registry.
    #[error("template add requires a UTF-8 source, found {path:?}; use a UTF-8 directory path")]
    SourceNotUtf8 {
        /// The resolved directory.
        path: PathBuf,
    },
    /// A Git source contains credentials.
    #[error("embedded credentials are refused; use a Git credential helper or SSH agent")]
    SourceInvalid,
    /// `--subdir` leaves the source.
    #[error("--subdir {subdir} must name a directory inside the source")]
    BadSubdir {
        /// The text given.
        subdir: String,
    },
    /// `--revision` is not a full commit.
    #[error("--revision {revision} is not a full commit id")]
    BadRevision {
        /// The text given.
        revision: String,
    },
    /// The source directory is not there.
    #[error("{} is not a directory", path.display())]
    SourceMissing {
        /// The directory.
        path: PathBuf,
    },
    /// The tree holds a workspace's identity file.
    #[error(
        "{source_text} holds constellation.toml, one workspace's identity: it is a copied workspace, not a template"
    )]
    HoldsIdentity {
        /// The source.
        source_text: String,
    },
    /// A Git entry cannot be represented by a template.
    #[error("unsupported Git template entry {entry}: {reason}")]
    UnsupportedEntry {
        /// Path in the source.
        entry: String,
        /// Why this entry cannot be used.
        reason: &'static str,
    },
    /// A link points outside the template.
    #[error("{entry} is a link to {target}, outside the template")]
    LinkEscapes {
        /// The link.
        entry: String,
        /// Where it points.
        target: String,
    },
    /// Neither the manifest nor `--kind` says what the template makes.
    #[error(
        "the template has no constellation-template.toml naming its kind: pass --kind hub or --kind node"
    )]
    KindMissing,
    /// `--kind` disagrees with the template's manifest.
    #[error("--kind {given} disagrees with the template's manifest, which says {declared}")]
    KindConflict {
        /// The flag.
        given: TemplateKind,
        /// The manifest's.
        declared: TemplateKind,
    },
    /// The tree's digest is not the one asked for.
    #[error("the tree's digest is {actual}, not {expected}; nothing was stored")]
    DigestMismatch {
        /// The digest asked for.
        expected: Digest,
        /// The tree's.
        actual: Digest,
    },
    /// A registered Git template is pinned to another commit than `--revision`.
    #[error(
        "{name} is registered at {recorded}, not {given}; nothing was stored: pass --refresh to pin it to {given}"
    )]
    RevisionDiffers {
        /// The name.
        name: TemplateName,
        /// The commit it is pinned to.
        recorded: String,
        /// The commit `--revision` named.
        given: String,
    },
    /// A snapshot no longer has its digest.
    #[error(
        "the snapshot of {name} no longer matches its digest (expected {expected}, found {actual}); run `{command}`"
    )]
    Corrupt {
        /// The template.
        name: String,
        /// Its recorded digest.
        expected: Digest,
        /// What the snapshot hashes to.
        actual: Digest,
        /// The recovery command for this home.
        command: String,
    },
    /// No template has the name.
    #[error("no template is named {name}; {kind} templates: {}", known.join(", "))]
    Unknown {
        /// The name.
        name: String,
        /// The kind wanted.
        kind: TemplateKind,
        /// The templates of that kind.
        known: Vec<String>,
    },
    /// The template makes the other kind.
    #[error(
        "{name} is a {actual} template, not a {wanted} one; {wanted} templates: \
         {}", known.join(", ")
    )]
    WrongKind {
        /// The name.
        name: String,
        /// Its kind.
        actual: TemplateKind,
        /// The kind wanted.
        wanted: TemplateKind,
        /// The templates of the kind wanted.
        known: Vec<String>,
    },
    /// A built-in template cannot be removed.
    #[error("{name} is built into this program and cannot be removed")]
    BuiltIn {
        /// The name.
        name: TemplateName,
    },
    /// No registered template has the name.
    #[error("no registered template is named {name}")]
    NotFound {
        /// The name.
        name: TemplateName,
    },
    /// The command deletes files and was not confirmed.
    #[error("{action} deletes the snapshot; pass --confirm")]
    ConfirmRequired {
        /// What was asked.
        action: String,
    },
    /// The registry, a file or a port refused or failed, with its own code.
    #[error(transparent)]
    Failed(#[from] cw_base::Error),
}

impl Error {
    /// A stable `snake_case` code for this failure (STD-01 R19).
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::NameReserved { .. } => "template_name_reserved",
            Self::SourceDiffers { .. } => "template_source_differs",
            Self::RelativeSource { .. } => "template_source_relative",
            Self::SourceNotUtf8 { .. } => "template_source_not_utf8",
            Self::SourceInvalid => "template_source_invalid",
            Self::BadSubdir { .. } => "template_subdir_invalid",
            Self::BadRevision { .. } => "template_revision_invalid",
            Self::SourceMissing { .. } => "template_source_missing",
            Self::HoldsIdentity { .. } => "template_has_identity",
            Self::UnsupportedEntry { .. } => "tree_entry_refused",
            Self::LinkEscapes { .. } => "template_link_escapes",
            Self::KindMissing => "template_kind_missing",
            Self::KindConflict { .. } => "template_kind_conflict",
            Self::DigestMismatch { .. } => "template_digest_mismatch",
            Self::RevisionDiffers { .. } => "template_revision_differs",
            Self::Corrupt { .. } => "template_corrupt",
            Self::Unknown { .. } => "template_unknown",
            Self::WrongKind { .. } => "template_kind_mismatch",
            Self::BuiltIn { .. } => "template_builtin",
            Self::NotFound { .. } => "template_not_found",
            Self::ConfirmRequired { .. } => "confirm_required",
            Self::Failed(err) => err.code(),
        }
    }

    /// How this failure is classified.
    #[must_use]
    pub fn kind(&self) -> Kind {
        match self {
            Self::NameReserved { .. }
            | Self::SourceDiffers { .. }
            | Self::HoldsIdentity { .. }
            | Self::UnsupportedEntry { .. }
            | Self::LinkEscapes { .. }
            | Self::KindConflict { .. }
            | Self::DigestMismatch { .. }
            | Self::RevisionDiffers { .. }
            | Self::WrongKind { .. }
            | Self::BuiltIn { .. } => Kind::Refused,
            Self::RelativeSource { .. }
            | Self::SourceNotUtf8 { .. }
            | Self::SourceInvalid
            | Self::BadSubdir { .. }
            | Self::BadRevision { .. }
            | Self::KindMissing
            | Self::ConfirmRequired { .. } => Kind::Usage,
            Self::SourceMissing { .. } | Self::Unknown { .. } | Self::NotFound { .. } => {
                Kind::NotFound
            }
            Self::Corrupt { .. } => Kind::Corrupt,
            Self::Failed(err) => err.kind(),
        }
    }
}

/// The `template` app's one translator into the workspace's error type
/// (STD-02 R12).
impl From<Error> for cw_base::Error {
    fn from(err: Error) -> Self {
        if let Error::Failed(inner) = err {
            return inner;
        }
        Self::new(err.kind(), err.code(), err)
    }
}

/// The `template` app as the kit's chokepoint sees it.
#[derive(Debug)]
pub(crate) struct TemplateApp;

impl App for TemplateApp {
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
            Command::Register(request) => {
                register::register(ctx, *request).map(Outcome::Registered)
            }
            Command::List { kind } => {
                let snapshot = ctx.state().store().read()?;
                let items = report::list(ctx.state(), kind, &snapshot)?;
                Ok(Outcome::Listed(Listing::from_snapshot(items, &snapshot)?))
            }
            Command::Show {
                name,
                files,
                check_source,
            } => report::show(
                ctx,
                &name,
                if check_source {
                    report::SourceCheck::Check
                } else {
                    report::SourceCheck::Recorded
                },
            )
            .map(|mut detail| {
                if !files {
                    detail.files = None;
                }
                detail
            })
            .map(|detail| Outcome::Shown(Box::new(detail))),
            Command::Remove {
                name,
                confirm,
                dry_run,
            } => {
                if !confirm && !dry_run {
                    return Err(Error::ConfirmRequired {
                        action: format!("template remove {name}"),
                    });
                }
                remove::remove(ctx, &name, dry_run).map(Outcome::Removed)
            }
        }
    }

    fn target(outcome: &Outcome) -> Option<String> {
        match outcome {
            Outcome::Registered(report) => Some(report.name.to_string()),
            Outcome::Removed(report) => Some(report.name.to_string()),
            Outcome::Listed(_) | Outcome::Shown(_) => None,
        }
    }
}

/// Run one `template` command through the kit's chokepoint, for the client
/// `origin`.
pub fn exec(runtime: &Runtime, origin: &Origin, command: Command) -> Finished<Outcome> {
    cw_app::exec::<TemplateApp>(runtime, origin, command)
}
