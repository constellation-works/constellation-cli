//! The four tools this CLI knows: [`Tool`].

use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

/// One of the four tools. The set is fixed and compiled in: a tool's install
/// recipe is code in the binary, never data fetched from a network.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tool {
    /// Orbit: tasks, crews and runs.
    Orbit,
    /// Canon: the engineering standards.
    Canon,
    /// Scribe: session records and preferences.
    Scribe,
    /// Formation: coordinated agent sessions.
    Formation,
}

impl Tool {
    /// Every tool, in the order lists show them.
    pub const ALL: [Self; 4] = [Self::Orbit, Self::Canon, Self::Scribe, Self::Formation];

    /// Every tool's name, in [`Tool::ALL`]'s order: what a command line
    /// accepts.
    pub const NAMES: [&'static str; 4] = ["orbit", "canon", "scribe", "formation"];

    /// The tool's name, which is also its program's name.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Orbit => "orbit",
            Self::Canon => "canon",
            Self::Scribe => "scribe",
            Self::Formation => "formation",
        }
    }
}

impl fmt::Display for Tool {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl FromStr for Tool {
    type Err = UnknownTool;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|tool| tool.name() == text)
            .ok_or_else(|| UnknownTool(text.to_owned()))
    }
}

/// A name that is none of the four tools.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("unknown tool '{0}': expected orbit, canon, scribe or formation")]
pub struct UnknownTool(pub String);
