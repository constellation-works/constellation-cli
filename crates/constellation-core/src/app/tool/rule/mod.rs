//! The `tool` app's pure rules: each tool's recipe, who owns a program
//! found on the machine, and how a version is read and resolved.

mod owner;
mod recipe;
mod version;

pub use owner::{Owner, owner_of};
pub use recipe::{Recipe, ReleaseLayout, recipe};
pub use version::{latest_from_url, version_from_output};
