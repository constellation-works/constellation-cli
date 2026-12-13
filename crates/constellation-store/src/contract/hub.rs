//! Hubs and how workspaces relate: [`Hub`] (a `hub` row), [`DivisionName`],
//! [`Membership`] (a node in a Hub) and [`Dependency`] (one workspace needing
//! another).

use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;
use time::OffsetDateTime;

use super::workspace::{BadSlug, is_slug};
use super::workspace_id::WorkspaceId;

/// The longest division name.
const DIVISION_MAX: usize = 8;

/// A division: a name shared by several Hubs, one to eight lowercase
/// letters or digits.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DivisionName(String);

impl DivisionName {
    /// The name as written.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for DivisionName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl FromStr for DivisionName {
    type Err = BadSlug;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        if is_slug(text, DIVISION_MAX) && !text.contains('-') {
            Ok(Self(text.to_owned()))
        } else {
            Err(BadSlug {
                what: "division name",
                text: text.to_owned(),
                rule: "1 to 8 lowercase letters or digits",
            })
        }
    }
}

impl Serialize for DivisionName {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for DivisionName {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}

/// A workspace that is a Hub: a `hub` row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hub {
    /// The workspace.
    pub workspace_id: WorkspaceId,
    /// Its division, when it has one.
    pub division: Option<DivisionName>,
}

/// A node in a Hub: a `membership` row. A node has one Hub.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Membership {
    /// The Hub.
    pub hub_id: WorkspaceId,
    /// The node, which may itself be a Hub.
    pub node_id: WorkspaceId,
    /// When it joined.
    pub joined_at: OffsetDateTime,
}

/// One workspace needing another: a `dependency` row.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Dependency {
    /// The workspace that needs.
    pub workspace_id: WorkspaceId,
    /// The workspace it needs.
    pub depends_on: WorkspaceId,
}
