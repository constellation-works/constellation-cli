//! A plugin's names ([`PluginName`], [`PluginRef`]) and a plugin this CLI
//! handed to a tool ([`PluginInstall`], a `plugin_install` row).

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;
use std::str::FromStr;
use time::OffsetDateTime;

use super::catalog::{BadName, CatalogName, is_name};
use super::digest::Digest;
use super::tool::Tool;
use super::version::Version;

/// The longest plugin name or namespace.
const MAX_NAME: usize = 64;

/// A plugin's name in its catalog, or the namespace a tool knows it by:
/// lowercase letters, digits and hyphens, starting with a letter, as Orbit
/// names a plugin.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PluginName(String);

impl PluginName {
    /// The name as written.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for PluginName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PluginName({})", self.0)
    }
}

impl fmt::Display for PluginName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl FromStr for PluginName {
    type Err = BadName;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        if is_name(text, MAX_NAME) {
            Ok(Self(text.to_owned()))
        } else {
            Err(BadName {
                what: "plugin",
                text: text.to_owned(),
                max: MAX_NAME,
            })
        }
    }
}

impl Serialize for PluginName {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for PluginName {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

/// A plugin as a user names it: `<catalog>/<plugin>`, or a bare
/// `<plugin>`, which only ever means the official catalog's.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PluginRef {
    /// The catalog; `official` for a bare name.
    pub catalog: CatalogName,
    /// The plugin in it.
    pub plugin: PluginName,
}

impl fmt::Display for PluginRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.catalog, self.plugin)
    }
}

impl FromStr for PluginRef {
    type Err = BadName;

    /// `<catalog>/<plugin>` or `<plugin>`; a bare name resolves only in the
    /// official catalog.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text.split_once('/') {
            Some((catalog, plugin)) => Ok(Self {
                catalog: catalog.parse()?,
                plugin: plugin.parse()?,
            }),
            None => Ok(Self {
                catalog: CatalogName::official(),
                plugin: text.parse()?,
            }),
        }
    }
}

/// A plugin this CLI verified and handed to its tool: a `plugin_install`
/// row. Not rebuilt: the tool that holds the plugin still lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginInstall {
    /// The catalog it came from.
    pub catalog: CatalogName,
    /// Its name in that catalog.
    pub name: PluginName,
    /// The namespace the tool knows it by.
    pub namespace: PluginName,
    /// The tool it extends.
    pub tool: Tool,
    /// The version installed.
    pub version: Version,
    /// Where its source came from.
    pub source: String,
    /// The full commit fetched.
    pub revision: String,
    /// The tree digest of its plugin root, as verified.
    pub digest: Digest,
    /// When the fetched bytes matched the digest.
    pub verified_at: OffsetDateTime,
    /// When the tool took it.
    pub installed_at: OffsetDateTime,
}

impl PluginInstall {
    /// The full name, `<catalog>/<plugin>`.
    #[must_use]
    pub fn plugin_ref(&self) -> PluginRef {
        PluginRef {
            catalog: self.catalog.clone(),
            plugin: self.name.clone(),
        }
    }
}
