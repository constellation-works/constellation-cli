//! The `catalog` app's pure rules: the built-in catalog, the addresses a
//! catalog may be fetched from, where a catalog's data lives, and what makes
//! a plugin entry acceptable.

mod entry;
mod location;

pub use entry::{check_entry, is_commit};
pub use location::{
    OFFICIAL_URL, catalog_store, catalogs_dir, check_url, git_url, has_credentials,
    strip_credentials,
};
