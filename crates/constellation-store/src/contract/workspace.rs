//! A workspace this machine knows and the facts kept beside it:
//! [`Workspace`] (a `workspace` row), its [`Label`]s, the tools it uses
//! ([`WorkspaceTool`]) and its [`OrbitBinding`].

use serde::{Deserialize, Serialize};
use std::fmt;
use std::path::PathBuf;
use std::str::FromStr;
use time::OffsetDateTime;

use super::digest::Digest;
use super::tool::Tool;
use super::workspace_id::WorkspaceId;

/// The longest workspace name.
const NAME_MAX: usize = 64;

/// A workspace's name: one to 64 lowercase letters, digits and hyphens,
/// starting with a letter or digit. Unique in one registry.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WorkspaceName(String);

impl WorkspaceName {
    /// The name as written.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for WorkspaceName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl FromStr for WorkspaceName {
    type Err = BadSlug;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        if is_slug(text, NAME_MAX) {
            Ok(Self(text.to_owned()))
        } else {
            Err(BadSlug {
                what: "workspace name",
                text: text.to_owned(),
                rule: "1 to 64 lowercase letters, digits and hyphens, starting with a letter or \
                       digit",
            })
        }
    }
}

impl Serialize for WorkspaceName {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for WorkspaceName {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}

/// Text that is not a valid name of its kind.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("'{text}' is not a valid {what}: expected {rule}")]
pub struct BadSlug {
    /// What kind of name.
    pub what: &'static str,
    /// The text given.
    pub text: String,
    /// What the name must be.
    pub rule: &'static str,
}

/// How a workspace entered the registry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkspaceOrigin {
    /// `init` created it from a template.
    Init,
    /// `add` adopted an existing directory. Stored as `register`.
    Register,
}

impl WorkspaceOrigin {
    /// The origin as the registry writes it.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Init => "init",
            Self::Register => "register",
        }
    }
}

impl FromStr for WorkspaceOrigin {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text {
            "init" => Ok(Self::Init),
            "register" => Ok(Self::Register),
            other => Err(format!("unknown origin '{other}'")),
        }
    }
}

/// Whether the command that made a record has finished every step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepState {
    /// A step is still to do.
    Pending,
    /// Every step is done.
    Ready,
}

impl StepState {
    /// The state as the registry writes it.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Ready => "ready",
        }
    }
}

impl FromStr for StepState {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text {
            "pending" => Ok(Self::Pending),
            "ready" => Ok(Self::Ready),
            other => Err(format!("unknown state '{other}'")),
        }
    }
}

/// The template a workspace was made from, and the digest it had.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TemplatePin {
    /// The template's name.
    pub template: String,
    /// The digest of the tree that was copied.
    pub digest: Digest,
}

/// A workspace this machine knows: a `workspace` row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Workspace {
    /// Its Constellation id, which never changes.
    pub id: WorkspaceId,
    /// Its name, unique in the registry.
    pub name: WorkspaceName,
    /// Where it is on this machine: absolute, unique in the registry.
    pub path: PathBuf,
    /// Its Git remote, when it has one.
    pub remote: Option<String>,
    /// Its base branch.
    pub branch: String,
    /// What it is for.
    pub description: Option<String>,
    /// How it entered the registry.
    pub origin: WorkspaceOrigin,
    /// Whether the command that made it finished.
    pub state: StepState,
    /// The template `init` copied, when it made the workspace.
    pub template: Option<TemplatePin>,
    /// When the row was made.
    pub created_at: OffsetDateTime,
    /// When the row last changed.
    pub updated_at: OffsetDateTime,
}

/// One `key=value` label on a workspace.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Label {
    /// The key: non-empty, no `=`.
    pub key: String,
    /// The value.
    pub value: String,
}

impl FromStr for Label {
    type Err = BadLabel;

    /// `key=value`, the key non-empty.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text.split_once('=') {
            Some((key, value)) if !key.trim().is_empty() => Ok(Self {
                key: key.trim().to_owned(),
                value: value.to_owned(),
            }),
            Some(_) | None => Err(BadLabel(text.to_owned())),
        }
    }
}

impl fmt::Display for Label {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}={}", self.key, self.value)
    }
}

/// Text that is not a `key=value` label.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("'{0}' is not a label: expected key=value")]
pub struct BadLabel(pub String);

/// A tool a workspace uses, and whether its workspace step is done.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorkspaceTool {
    /// Which tool.
    pub tool: Tool,
    /// Whether its step in the workspace is counted done.
    pub state: StepState,
}

/// This machine's Orbit workspace for one workspace: an `orbit_binding` row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OrbitBinding {
    /// The workspace.
    pub workspace_id: WorkspaceId,
    /// Orbit's id for it, `ws_<name>`.
    pub orbit_workspace: String,
    /// When it was bound.
    pub bound_at: OffsetDateTime,
}

/// One workspace as `orbit workspace list --json` prints it: the fields the
/// binding reads.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct OrbitWorkspace {
    /// Orbit's id, `ws_<name>`.
    pub id: String,
    /// Orbit's name for it.
    pub name: String,
    /// The repository it sits in, when Orbit knows one.
    #[serde(default)]
    pub repo_root: Option<String>,
}

/// Whether `text` is 1 to `max` lowercase letters, digits and hyphens,
/// starting with a letter or digit.
pub(crate) fn is_slug(text: &str, max: usize) -> bool {
    !text.is_empty()
        && text.len() <= max
        && text
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        && text
            .bytes()
            .next()
            .is_some_and(|first| first.is_ascii_lowercase() || first.is_ascii_digit())
}
