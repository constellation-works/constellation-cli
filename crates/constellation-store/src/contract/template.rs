//! A registered template: [`Template`] (a `template` row), its
//! [`TemplateName`] and [`TemplateKind`].

use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;
use time::OffsetDateTime;

use super::digest::Digest;
use super::workspace::{BadSlug, is_slug};

/// The longest template name.
const NAME_MAX: usize = 64;

/// A template's name: one to 64 lowercase letters, digits and hyphens. The
/// `constellation-` prefix is the built-in templates'; refusing it at
/// registration is the template app's rule.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TemplateName(String);

impl TemplateName {
    /// The name as written.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for TemplateName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl FromStr for TemplateName {
    type Err = BadSlug;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        if is_slug(text, NAME_MAX) {
            Ok(Self(text.to_owned()))
        } else {
            Err(BadSlug {
                what: "template name",
                text: text.to_owned(),
                rule: "1 to 64 lowercase letters, digits and hyphens, starting with a letter or \
                       digit",
            })
        }
    }
}

impl Serialize for TemplateName {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for TemplateName {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}

/// What a template makes: a Hub or a node.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TemplateKind {
    /// A Hub.
    Hub,
    /// A node.
    Node,
}

impl TemplateKind {
    /// Both kinds, in the order lists show them.
    pub const ALL: [Self; 2] = [Self::Hub, Self::Node];

    /// Both kinds' names: what a command line accepts.
    pub const NAMES: [&'static str; 2] = ["hub", "node"];

    /// The kind's name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Hub => "hub",
            Self::Node => "node",
        }
    }
}

impl fmt::Display for TemplateKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for TemplateKind {
    type Err = UnknownKind;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|kind| kind.as_str() == text)
            .ok_or_else(|| UnknownKind(text.to_owned()))
    }
}

/// A name that is neither kind.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("unknown template kind '{0}': expected hub or node")]
pub struct UnknownKind(pub String);

/// A registered template: a `template` row pointing at its snapshot,
/// `templates/sha256-<digest>/`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Template {
    /// Its name.
    pub name: TemplateName,
    /// What it makes.
    pub kind: TemplateKind,
    /// Where it was read from: a directory, or `git+<url>`.
    pub source: String,
    /// The directory inside the source the template is, when not its root.
    pub subdir: Option<String>,
    /// The reference a Git source was resolved from, such as a branch.
    pub reference: Option<String>,
    /// The full commit a Git source was pinned to; `None` for a directory.
    pub revision: Option<String>,
    /// The digest of the snapshot.
    pub digest: Digest,
    /// What it is for.
    pub summary: Option<String>,
    /// When it was registered or last refreshed.
    pub registered_at: OffsetDateTime,
}
