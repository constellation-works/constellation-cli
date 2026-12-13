//! The user's choices in `config.toml`: [`Config`].

use serde::{Deserialize, Serialize};

use super::tool::Tool;

/// `config.toml`: defaults and nothing the registry records. Written once
/// by `init`, then only read; an unknown key is a load error.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// What new workspaces get unless a flag says otherwise.
    #[serde(default)]
    pub defaults: Defaults,
    /// How the guide skill is offered to providers.
    #[serde(default)]
    pub skill: SkillConfig,
}

/// `[defaults]`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Defaults {
    /// The base branch for new workspaces.
    pub branch: String,
    /// The tools a new Hub uses unless `--tool` says otherwise.
    pub tools: Vec<Tool>,
    /// The template `hub init` uses unless `--template` says otherwise.
    pub hub_template: String,
    /// The template `node init` uses unless `--template` says otherwise.
    pub node_template: String,
}

impl Default for Defaults {
    fn default() -> Self {
        Self {
            branch: String::from("main"),
            tools: Vec::new(),
            hub_template: String::from("constellation-hub"),
            node_template: String::from("constellation-node"),
        }
    }
}

/// `[skill]`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct SkillConfig {
    /// Whether `init` links the guide into each provider's skills folder.
    pub link: bool,
}

impl Default for SkillConfig {
    fn default() -> Self {
        Self { link: true }
    }
}
