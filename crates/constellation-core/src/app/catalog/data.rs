//! Reading a fetched catalog: its files, read from the Git objects at one
//! commit. Nothing is checked out and nothing in it runs.

use constellation_store::catalog::{
    self as files, CATALOG_FILE, ENTRY_EXTENSION, LISTED_FILE, PLUGINS_DIR,
};
use constellation_store::contract::{CatalogFile, CatalogOrigin, ListedFile, PluginEntry};
use constellation_system::StoredKind;
use std::path::Path;

use super::Error;
use super::rule;
use crate::host::Host;

/// The most bytes one file of a catalog may hold.
const FILE_LIMIT: u64 = 1024 * 1024;

/// A catalog as one commit holds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Contents {
    /// The commit read.
    pub revision: String,
    /// Who publishes it.
    pub file: CatalogFile,
    /// Every entry that was accepted, by name.
    pub plugins: Vec<PluginEntry>,
    /// Every file under `plugins/` that was rejected, and why.
    pub rejected: Vec<RejectedEntry>,
    /// The listed directory: only the official catalog's is read.
    pub listed: Option<ListedFile>,
}

/// A rejected file of a catalog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RejectedEntry {
    /// Its path in the catalog.
    pub file: String,
    /// Why it was rejected.
    pub reason: String,
}

/// One entry's file, as read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct EntryFile {
    /// Its path in the catalog.
    pub(super) file: String,
    /// Its bytes.
    pub(super) bytes: Vec<u8>,
    /// The entry, or why it was rejected.
    pub(super) entry: Result<PluginEntry, String>,
}

/// The catalog at `revision` in the object store `store`. The official
/// origin reads the listed directory too.
///
/// # Errors
///
/// `catalog_invalid` when `catalog.toml` is missing or rejected; the
/// repository's errors.
pub(crate) fn read(
    host: &Host,
    store: &Path,
    revision: &str,
    origin: CatalogOrigin,
) -> Result<Contents, Error> {
    let (file, entries) = read_files(host, store, revision)?;
    let mut plugins = Vec::new();
    let mut rejected = Vec::new();
    for entry in entries {
        match entry.entry {
            Ok(plugin) => plugins.push(plugin),
            Err(reason) => rejected.push(RejectedEntry {
                file: entry.file,
                reason,
            }),
        }
    }
    let listed = match origin {
        CatalogOrigin::Official => {
            match host
                .repository()
                .file(store, revision, LISTED_FILE, FILE_LIMIT)?
            {
                Some(bytes) => match files::parse_listed(&bytes) {
                    Ok(listed) => Some(listed),
                    Err(reason) => {
                        rejected.push(RejectedEntry {
                            file: String::from(LISTED_FILE),
                            reason: reason.0,
                        });
                        None
                    }
                },
                None => None,
            }
        }
        CatalogOrigin::ThirdParty => None,
    };
    plugins.sort_by(|left, right| left.name.cmp(&right.name));
    Ok(Contents {
        revision: revision.to_owned(),
        file,
        plugins,
        rejected,
        listed,
    })
}

/// `catalog.toml` and every entry file at `revision`, each entry parsed and
/// checked.
pub(super) fn read_files(
    host: &Host,
    store: &Path,
    revision: &str,
) -> Result<(CatalogFile, Vec<EntryFile>), Error> {
    let repository = host.repository();
    let Some(bytes) = repository.file(store, revision, CATALOG_FILE, FILE_LIMIT)? else {
        return Err(Error::Invalid {
            detail: format!("it has no {CATALOG_FILE} at its root"),
        });
    };
    let file = files::parse_catalog_file(&bytes).map_err(|reason| Error::Invalid {
        detail: format!("{CATALOG_FILE}: {reason}"),
    })?;
    let mut entries = Vec::new();
    for stored in repository.files(store, revision, PLUGINS_DIR, FILE_LIMIT)? {
        let Some(stem) = stored.path.strip_suffix(ENTRY_EXTENSION) else {
            // Not an entry: a README or the like beside them.
            continue;
        };
        let file = format!("{PLUGINS_DIR}/{}", stored.path);
        let entry = if stem.contains('/') {
            Err(String::from("an entry sits directly under plugins/"))
        } else if !matches!(stored.kind, StoredKind::File | StoredKind::Executable) {
            Err(String::from("it is not a regular file"))
        } else {
            files::parse_entry(&stored.bytes)
                .map_err(|reason| reason.0)
                .and_then(|entry| match rule::check_entry(stem, &entry) {
                    Some(reason) => Err(reason),
                    None => Ok(entry),
                })
        };
        entries.push(EntryFile {
            file,
            bytes: stored.bytes,
            entry,
        });
    }
    entries.sort_by(|left, right| left.file.cmp(&right.file));
    Ok((file, entries))
}
