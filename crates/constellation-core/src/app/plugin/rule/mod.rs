//! The `plugin` app's pure rules: which version of an entry is meant, whether
//! it suits this machine, how its requested permissions read, how its own
//! manifest differs from the catalog's description, and where its source is
//! staged.

mod compat;
mod manifest;
mod permission;

use constellation_store::contract::{PluginRef, Version};
use std::path::{Path, PathBuf};

use crate::app::catalog::source::staging_dir;

pub use compat::{Compatibility, choose, compatibility, platform};
pub use manifest::{Difference, compare};
pub use permission::describe;

/// `<home>/staging/<catalog>/<plugin>/<version>`: where a plugin's verified
/// source is written before its tool takes it. Outside every workspace.
#[must_use]
pub fn staged_dir(home: &Path, plugin: &PluginRef, version: &Version) -> PathBuf {
    staging_dir(home)
        .join(plugin.catalog.as_str())
        .join(plugin.plugin.as_str())
        .join(version.to_string())
}

/// The object store a source is fetched into, beside its staged directory.
#[must_use]
pub fn objects_dir(staged: &Path) -> PathBuf {
    let mut name = staged.file_name().unwrap_or_default().to_os_string();
    name.push(".git");
    staged.with_file_name(name)
}
