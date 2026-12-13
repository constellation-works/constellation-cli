//! One plugin's description in a catalog, `plugins/<name>.toml`:
//! [`PluginEntry`] and its versions, with the version range a version
//! requires ([`VersionRange`]).
//!
//! Every field the format names is required unless documented as optional,
//! and an unknown field is an error: an entry is rejected whole, never
//! half-read (STD-01 R29). The checks that compare fields (the tool's range
//! is present, the file's name matches) are the catalog app's.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;
use std::str::FromStr;

use super::digest::Digest;
use super::plugin::PluginName;
use super::tool::Tool;
use super::version::{BadVersion, Version};

/// `plugins/<name>.toml`: one plugin, as its catalog describes it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginEntry {
    /// The format's version: `1`.
    pub schema: u32,
    /// Its name in the catalog, the file's name without `.toml`.
    pub name: PluginName,
    /// One line on what it does.
    pub summary: String,
    /// The tool it extends.
    pub tool: Tool,
    /// The name the tool will know it by.
    pub namespace: PluginName,
    /// Who wrote it.
    pub author: String,
    /// Its licence.
    pub license: String,
    /// Optional: its page.
    #[serde(default)]
    pub homepage: Option<String>,
    /// Every version on offer, at least one.
    #[serde(rename = "version")]
    pub versions: Vec<EntryVersion>,
}

/// One version of a plugin, pinned to a commit and a digest.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EntryVersion {
    /// The version.
    pub version: Version,
    /// Where its source is: `git+<url>`.
    pub source: String,
    /// The full commit id of the source.
    pub revision: String,
    /// The tree digest of the plugin root at that commit.
    pub digest: Digest,
    /// Whether it needs a build step at install.
    pub builds: bool,
    /// What it needs to run.
    pub requires: Requires,
    /// What it asks to touch: a request, never a grant.
    pub permissions: Permissions,
}

/// `[version.requires]`: what a version needs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Requires {
    /// The range of Orbit versions, for an Orbit plugin.
    #[serde(default)]
    pub orbit: Option<VersionRange>,
    /// The range of Canon versions, for a Canon plugin.
    #[serde(default)]
    pub canon: Option<VersionRange>,
    /// The range of Scribe versions, for a Scribe plugin.
    #[serde(default)]
    pub scribe: Option<VersionRange>,
    /// The range of Formation versions, for a Formation plugin.
    #[serde(default)]
    pub formation: Option<VersionRange>,
    /// Optional: the platforms it runs on; every platform when empty.
    #[serde(default)]
    pub platforms: Vec<Platform>,
    /// Optional: the programs its backend runs.
    #[serde(default)]
    pub programs: Vec<String>,
}

impl Requires {
    /// The range given for `tool`.
    #[must_use]
    pub fn range(&self, tool: Tool) -> Option<&VersionRange> {
        match tool {
            Tool::Orbit => self.orbit.as_ref(),
            Tool::Canon => self.canon.as_ref(),
            Tool::Scribe => self.scribe.as_ref(),
            Tool::Formation => self.formation.as_ref(),
        }
    }

    /// The tools other than `tool` that are given a range.
    #[must_use]
    pub fn other_tools(&self, tool: Tool) -> Vec<Tool> {
        Tool::ALL
            .into_iter()
            .filter(|other| *other != tool && self.range(*other).is_some())
            .collect()
    }
}

/// A platform a plugin runs on, named as Orbit names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Platform {
    /// Linux.
    Linux,
    /// macOS.
    Macos,
}

impl Platform {
    /// The platform's name.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Linux => "linux",
            Self::Macos => "macos",
        }
    }
}

/// `[version.permissions]`: what the author says the plugin asks for. A
/// permission left out is not requested.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Permissions {
    /// Directory roots to read.
    #[serde(default)]
    pub fs_read: Vec<String>,
    /// Directory roots to write.
    #[serde(default)]
    pub fs_write: Vec<String>,
    /// Single existing files to write.
    #[serde(default)]
    pub fs_write_files: Vec<String>,
    /// Network access.
    #[serde(default)]
    pub network: Network,
    /// Environment variables passed through.
    #[serde(default)]
    pub env_pass: Vec<String>,
    /// Orbit tools it calls back into.
    #[serde(default)]
    pub orbit_tools: Vec<String>,
    /// Whether a mutating tool asks to be callable by agents.
    #[serde(default)]
    pub agent_callable: bool,
    /// Whether its backend asks to run outside the sandbox.
    #[serde(default)]
    pub unsandboxed: bool,
}

/// How much network a plugin asks for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Network {
    /// None.
    #[default]
    None,
    /// The loopback interface only.
    Loopback,
    /// Any address.
    Any,
}

impl Network {
    /// The mode's name, as Orbit writes it.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Loopback => "loopback",
            Self::Any => "any",
        }
    }
}

/// A range of versions: comparisons joined by spaces, all of which must
/// hold, such as `>=0.55.0 <1.0.0`. A bare version means exactly it.
#[derive(Clone, PartialEq, Eq)]
pub struct VersionRange {
    bounds: Vec<(Op, Version)>,
}

impl VersionRange {
    /// Whether `version` is in the range.
    #[must_use]
    pub fn contains(&self, version: &Version) -> bool {
        self.bounds.iter().all(|(op, bound)| match op {
            Op::Ge => version >= bound,
            Op::Gt => version > bound,
            Op::Le => version <= bound,
            Op::Lt => version < bound,
            Op::Eq => version == bound,
        })
    }
}

impl fmt::Debug for VersionRange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "VersionRange({self})")
    }
}

impl fmt::Display for VersionRange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut first = true;
        for (op, bound) in &self.bounds {
            if !first {
                f.write_str(" ")?;
            }
            first = false;
            write!(f, "{}{bound}", op.as_str())?;
        }
        Ok(())
    }
}

impl FromStr for VersionRange {
    type Err = BadRange;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let bad = |detail: String| BadRange {
            text: text.to_owned(),
            detail,
        };
        let mut bounds = Vec::new();
        for part in text.split_whitespace() {
            let (op, rest) = [
                (">=", Op::Ge),
                ("<=", Op::Le),
                (">", Op::Gt),
                ("<", Op::Lt),
                ("=", Op::Eq),
            ]
            .into_iter()
            .find_map(|(prefix, op)| part.strip_prefix(prefix).map(|rest| (op, rest)))
            .unwrap_or((Op::Eq, part));
            let version = rest
                .parse::<Version>()
                .map_err(|BadVersion(found)| bad(format!("'{found}' is not a version")))?;
            bounds.push((op, version));
        }
        if bounds.is_empty() {
            return Err(bad(String::from("it is empty")));
        }
        Ok(Self { bounds })
    }
}

impl Serialize for VersionRange {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for VersionRange {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

/// One comparison in a range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    Ge,
    Gt,
    Le,
    Lt,
    Eq,
}

impl Op {
    fn as_str(self) -> &'static str {
        match self {
            Self::Ge => ">=",
            Self::Gt => ">",
            Self::Le => "<=",
            Self::Lt => "<",
            Self::Eq => "=",
        }
    }
}

/// Text that is not a version range.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("'{text}' is not a version range such as \">=0.55.0 <1.0.0\": {detail}")]
pub struct BadRange {
    /// The text given.
    pub text: String,
    /// What is wrong with it.
    pub detail: String,
}
