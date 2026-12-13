//! The files that travel with a workspace or a template: [`Manifest`]
//! (`constellation.toml`), [`TemplateManifest`]
//! (`constellation-template.toml`) and [`SnapshotRecord`] (the record beside
//! a template snapshot).

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use time::OffsetDateTime;

use super::digest::Digest;
use super::hub::DivisionName;
use super::template::{TemplateKind, TemplateName};
use super::tool::Tool;
use super::workspace::{TemplatePin, WorkspaceName};
use super::workspace_id::WorkspaceId;

/// The one schema version the files here are written in.
pub const MANIFEST_SCHEMA: u32 = 1;

/// `constellation.toml`: one workspace's identity, committed at its root.
/// A Hub's copy also lists its nodes and the templates its team uses.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    /// The file's schema version: [`MANIFEST_SCHEMA`].
    pub schema: u32,
    /// The workspace itself.
    pub workspace: ManifestWorkspace,
    /// The template `init` copied, when it made the workspace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<TemplatePin>,
    /// Present exactly when the workspace is a Hub.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hub: Option<ManifestHub>,
    /// Free `key = value` metadata.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub labels: BTreeMap<String, String>,
    /// A Hub's nodes.
    #[serde(default, rename = "node", skip_serializing_if = "Vec::is_empty")]
    pub nodes: Vec<ManifestNode>,
    /// The templates a Hub's team uses, pinned by digest.
    #[serde(default, rename = "template", skip_serializing_if = "Vec::is_empty")]
    pub templates: Vec<ManifestTemplate>,
}

/// `[workspace]`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestWorkspace {
    /// The Constellation id.
    pub id: WorkspaceId,
    /// The name.
    pub name: WorkspaceName,
    /// What it is for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// `[hub]`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestHub {
    /// The Hub's division.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub division: Option<DivisionName>,
    /// The tools the Hub uses besides Orbit, which is always used.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<Tool>,
}

/// One `[[node]]` of a Hub.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestNode {
    /// The node's Constellation id.
    pub id: WorkspaceId,
    /// Its name, for readers and for a machine that does not know the id.
    pub name: WorkspaceName,
    /// Its place inside the Hub, `/`-separated; absent when it sits
    /// elsewhere, so a manifest never carries one person's absolute paths.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Its Git remote.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote: Option<String>,
    /// Its base branch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// The tools it uses besides Orbit.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<Tool>,
    /// The workspaces it needs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub depends_on: Vec<WorkspaceRef>,
}

/// A workspace named by id, with its name for readers.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceRef {
    /// Its Constellation id.
    pub id: WorkspaceId,
    /// Its name.
    pub name: WorkspaceName,
}

/// One `[[template]]` of a Hub: a template its team uses.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestTemplate {
    /// Its name.
    pub name: TemplateName,
    /// What it makes.
    pub kind: TemplateKind,
    /// Where it is read from.
    pub source: String,
    /// The directory inside the source, when not its root.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subdir: Option<String>,
    /// The commit a Git source is pinned to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    /// The digest registration must give.
    pub digest: Digest,
}

/// `constellation-template.toml` at a template's root: optional, never
/// copied into a workspace.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TemplateManifest {
    /// The file's schema version: [`MANIFEST_SCHEMA`].
    pub schema: u32,
    /// What it makes.
    #[serde(default)]
    pub kind: Option<TemplateKind>,
    /// What it is for.
    #[serde(default)]
    pub summary: Option<String>,
    /// The files whose placeholders are filled in, `/`-separated.
    #[serde(default)]
    pub substitute: Vec<String>,
    /// Commands printed as next steps, placeholders filled; never run.
    #[serde(default)]
    pub next: Vec<String>,
}

/// The record kept beside a snapshot, `templates/sha256-<hex>.toml`: every
/// name registered to it, so the registry's `template` rows can be rebuilt.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnapshotRecord {
    /// The file's schema version: [`MANIFEST_SCHEMA`].
    pub schema: u32,
    /// The snapshot's digest.
    pub digest: Digest,
    /// Every name that points at the snapshot.
    #[serde(default, rename = "registration")]
    pub registrations: Vec<Registration>,
}

/// One name registered to a snapshot.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Registration {
    /// The template's name.
    pub name: TemplateName,
    /// What it makes.
    pub kind: TemplateKind,
    /// Where it was read from.
    pub source: String,
    /// The directory inside the source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subdir: Option<String>,
    /// The reference a Git source was resolved from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    /// The commit a Git source was pinned to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    /// What it is for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// When it was registered.
    #[serde(with = "time::serde::rfc3339")]
    pub registered_at: OffsetDateTime,
}
