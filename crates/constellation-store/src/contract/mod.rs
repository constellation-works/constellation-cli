//! Defines persisted record shapes; imports no sibling modules.
//!
//! Record shapes: what the store persists and what reads return.
//!
//! Type definitions only, each with the constructor or parser that enforces
//! its own invariant, serde and `Display`. No function here decides anything
//! about two records, reads the clock or touches a file
//! (`scripts/check-dependency-direction.sh`).

mod catalog;
mod config;
mod digest;
mod hub;
mod manifest;
mod plugin;
mod plugin_entry;
mod plugin_manifest;
mod template;
mod tool;
mod tool_install;
mod version;
mod workspace;
mod workspace_id;

pub use catalog::{
    BadName, BadOrigin, Catalog, CatalogFile, CatalogName, CatalogOrigin, ListedCatalog, ListedFile,
};
pub use config::{Config, Defaults, SkillConfig};
pub use digest::{BadDigest, Digest};
pub use hub::{Dependency, DivisionName, Hub, Membership};
pub use manifest::{
    MANIFEST_SCHEMA, Manifest, ManifestHub, ManifestNode, ManifestTemplate, ManifestWorkspace,
    Registration, SnapshotRecord, TemplateManifest, WorkspaceRef,
};
pub use plugin::{PluginInstall, PluginName, PluginRef};
pub use plugin_entry::{
    BadRange, EntryVersion, Network, Permissions, Platform, PluginEntry, Requires, VersionRange,
};
pub use plugin_manifest::{
    ManifestBackend, ManifestFs, ManifestMetadata, ManifestPermissions, ManifestRequires,
    ManifestSpec, ManifestTool, PluginManifest,
};
pub use template::{Template, TemplateKind, TemplateName, UnknownKind};
pub use tool::{Tool, UnknownTool};
pub use tool_install::{Receipt, ToolInstall};
pub use version::{BadVersion, Version};
pub use workspace::{
    BadLabel, BadSlug, Label, OrbitBinding, OrbitWorkspace, StepState, TemplatePin, Workspace,
    WorkspaceName, WorkspaceOrigin, WorkspaceTool,
};
pub use workspace_id::{BadWorkspaceId, WorkspaceId};
