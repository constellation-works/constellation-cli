//! Defines persisted record shapes; imports no sibling modules.
//!
//! Record shapes: what the store persists and what reads return.
//!
//! Type definitions only, each with the constructor or parser that enforces
//! its own invariant, serde and `Display`. No function here decides anything
//! about two records, reads the clock or touches a file
//! (`scripts/check-dependency-direction.sh`).

mod config;
mod digest;
mod tool;
mod tool_install;
mod version;
mod workspace_id;

pub use config::{Config, Defaults, SkillConfig};
pub use digest::{BadDigest, Digest};
pub use tool::{Tool, UnknownTool};
pub use tool_install::{Receipt, ToolInstall};
pub use version::{BadVersion, Version};
pub use workspace_id::{BadWorkspaceId, WorkspaceId};
