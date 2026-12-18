//! The official catalog's address and where fetched data is kept. The Git
//! address rules a catalog or a plugin's source is checked with live in
//! `remote` and are re-exported here.

use constellation_store::contract::CatalogName;
use std::path::{Path, PathBuf};

pub use crate::remote::{check_url, git_url, has_credentials, strip_credentials};

/// Where the official catalog is published. The one place its address is
/// written: the catalog named `official` is always fetched from here.
pub const OFFICIAL_URL: &str = "https://github.com/constellation-works/plugins";

/// `<home>/catalogs`: one fetched catalog per directory.
#[must_use]
pub fn catalogs_dir(home: &Path) -> PathBuf {
    home.join("catalogs")
}

/// `<home>/catalogs/<name>`: the catalog's object store.
#[must_use]
pub fn catalog_store(home: &Path, name: &CatalogName) -> PathBuf {
    catalogs_dir(home).join(name.as_str())
}
