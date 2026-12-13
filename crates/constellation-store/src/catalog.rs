//! Reads the text of a catalog's files and of a plugin's manifest; imports contract.
//!
//! A catalog repository's layout ([`CATALOG_FILE`], [`LISTED_FILE`],
//! [`PLUGINS_DIR`]), an Orbit plugin's ([`PLUGIN_ROOT`], [`MANIFEST_FILE`]),
//! and their parsers. Bytes in, typed values out: Git reads the bytes and
//! nothing here touches a file or runs anything.
//!
//! A catalog's own files (`catalog.toml`, `listed.toml`, an entry) are
//! read strictly: a missing or unknown field rejects the whole file. A
//! plugin's `plugin.yaml` is Orbit's format, so the fields this CLI does not
//! compare are ignored.

use crate::contract::{CatalogFile, ListedFile, PluginEntry, PluginManifest};

/// The file at a catalog's root that says who publishes it.
pub const CATALOG_FILE: &str = "catalog.toml";

/// The file in the official catalog listing known third-party catalogs.
pub const LISTED_FILE: &str = "listed.toml";

/// The directory of plugin entries, one `<name>.toml` each.
pub const PLUGINS_DIR: &str = "plugins";

/// The extension of a plugin entry's file.
pub const ENTRY_EXTENSION: &str = ".toml";

/// The directory in a plugin's source that Orbit installs: its plugin root.
pub const PLUGIN_ROOT: &str = ".orbit-plugin";

/// The manifest in the plugin root.
pub const MANIFEST_FILE: &str = "plugin.yaml";

/// The one format version of a catalog's files this CLI reads.
pub const SCHEMA: u32 = 1;

/// Why a file was rejected: one line, from the parser.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct Rejected(pub String);

/// What one version of an entry is pinned to, as written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pin {
    /// The version, as written.
    pub version: String,
    /// The source.
    pub source: String,
    /// The revision.
    pub revision: String,
}

/// `catalog.toml`'s text.
///
/// # Errors
///
/// [`Rejected`] when it is not UTF-8 TOML of the expected shape, has an
/// unknown or missing field, or another schema.
pub fn parse_catalog_file(text: &[u8]) -> Result<CatalogFile, Rejected> {
    let file: CatalogFile = toml_of(text)?;
    schema(file.schema)?;
    Ok(file)
}

/// `listed.toml`'s text.
///
/// # Errors
///
/// As [`parse_catalog_file`].
pub fn parse_listed(text: &[u8]) -> Result<ListedFile, Rejected> {
    let file: ListedFile = toml_of(text)?;
    schema(file.schema)?;
    Ok(file)
}

/// A plugin entry's text.
///
/// # Errors
///
/// As [`parse_catalog_file`].
pub fn parse_entry(text: &[u8]) -> Result<PluginEntry, Rejected> {
    let entry: PluginEntry = toml_of(text)?;
    schema(entry.schema)?;
    Ok(entry)
}

/// Every `source` and `revision` an entry's versions name, read leniently:
/// what an author's entry should be pinned to, even when it is rejected (a
/// missing digest, say). A version without both is left out.
#[must_use]
pub fn entry_pins(text: &[u8]) -> Vec<Pin> {
    let Ok(text) = std::str::from_utf8(text) else {
        return Vec::new();
    };
    let Ok(table) = toml::from_str::<toml::Table>(text) else {
        return Vec::new();
    };
    let Some(versions) = table.get("version").and_then(toml::Value::as_array) else {
        return Vec::new();
    };
    versions
        .iter()
        .filter_map(|version| {
            let field = |name: &str| version.get(name)?.as_str().map(str::to_owned);
            Some(Pin {
                version: field("version")?,
                source: field("source")?,
                revision: field("revision")?,
            })
        })
        .collect()
}

/// A plugin's `plugin.yaml`.
///
/// # Errors
///
/// [`Rejected`] when it is not UTF-8 YAML, or a compared field has the
/// wrong type.
pub fn parse_manifest(text: &[u8]) -> Result<PluginManifest, Rejected> {
    let text = std::str::from_utf8(text).map_err(|err| Rejected(err.to_string()))?;
    yaml_serde::from_str(text).map_err(|err| Rejected(err.to_string()))
}

fn toml_of<T: serde::de::DeserializeOwned>(text: &[u8]) -> Result<T, Rejected> {
    let text = std::str::from_utf8(text).map_err(|err| Rejected(err.to_string()))?;
    toml::from_str(text).map_err(|err| Rejected(err.message().trim().to_owned()))
}

fn schema(found: u32) -> Result<(), Rejected> {
    if found == SCHEMA {
        Ok(())
    } else {
        Err(Rejected(format!(
            "schema {found} is not one this program reads (expected {SCHEMA})"
        )))
    }
}
