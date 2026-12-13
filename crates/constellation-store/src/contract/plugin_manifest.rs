//! The parts of an Orbit plugin's own manifest, `.orbit-plugin/plugin.yaml`,
//! that a catalog entry repeats: [`PluginManifest`].
//!
//! The format is Orbit's, so a field this CLI does not compare is ignored,
//! not refused. Reading it runs nothing.

use serde::de::IgnoredAny;
use serde::{Deserialize, Deserializer};

/// What `plugin show --source` compares with the catalog entry.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct PluginManifest {
    /// `metadata`.
    #[serde(default)]
    pub metadata: ManifestMetadata,
    /// `spec`.
    #[serde(default)]
    pub spec: ManifestSpec,
}

/// `metadata`: the namespace and version.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct ManifestMetadata {
    /// The namespace.
    #[serde(default)]
    pub name: Option<String>,
    /// The version.
    #[serde(default)]
    pub version: Option<String>,
}

/// `spec`: what the plugin needs, asks for and builds.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct ManifestSpec {
    /// `spec.requires`.
    #[serde(default)]
    pub requires: ManifestRequires,
    /// `spec.permissions`.
    #[serde(default)]
    pub permissions: ManifestPermissions,
    /// `spec.backend`.
    #[serde(default)]
    pub backend: ManifestBackend,
    /// `spec.tools`.
    #[serde(default)]
    pub tools: Vec<ManifestTool>,
    /// Whether `spec.build` is declared: the plugin builds at install.
    #[serde(default, deserialize_with = "present")]
    pub build: bool,
}

/// `spec.requires`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct ManifestRequires {
    /// The Orbit version range, as written.
    #[serde(default)]
    pub orbit: Option<String>,
    /// The platforms.
    #[serde(default)]
    pub platforms: Vec<String>,
    /// The host programs the backend runs.
    #[serde(default)]
    pub programs: Vec<String>,
}

/// `spec.permissions`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct ManifestPermissions {
    /// `fs`.
    #[serde(default)]
    pub fs: ManifestFs,
    /// `network`: `none`, `loopback` or `any`.
    #[serde(default)]
    pub network: Option<String>,
    /// `env_pass`.
    #[serde(default)]
    pub env_pass: Vec<String>,
    /// `orbit_tools`.
    #[serde(default)]
    pub orbit_tools: Vec<String>,
}

/// `spec.permissions.fs`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct ManifestFs {
    /// Roots to read.
    #[serde(default)]
    pub read: Vec<String>,
    /// Roots to write.
    #[serde(default)]
    pub write: Vec<String>,
    /// Single files to write.
    #[serde(default)]
    pub write_files: Vec<String>,
}

/// `spec.backend`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct ManifestBackend {
    /// `default` or `none`.
    #[serde(default)]
    pub sandbox: Option<String>,
}

/// One of `spec.tools`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct ManifestTool {
    /// The verb.
    #[serde(default)]
    pub name: Option<String>,
    /// Whether a mutating tool asks to be callable by agents.
    #[serde(default)]
    pub agent_callable: bool,
}

/// `true` for any value that is there.
fn present<'de, D: Deserializer<'de>>(deserializer: D) -> Result<bool, D::Error> {
    IgnoredAny::deserialize(deserializer).map(|_ignored| true)
}
