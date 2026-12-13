//! A plugin's source as an entry pins it: fetched at its commit into an
//! object store under `staging/`, its plugin root read from the objects,
//! and its tree digest computed the way a template's is. Nothing in it is
//! checked out or run.

use constellation_store::catalog::PLUGIN_ROOT;
use constellation_store::contract::Digest;
use constellation_store::digest;
use constellation_store::tree::{TreeFile, Walked, WalkedKind};
use constellation_system::{StoredFile, StoredKind};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use super::Error;
use super::rule;
use crate::host::Host;

/// The most bytes one file of a plugin's source may hold.
const FILE_LIMIT: u64 = 64 * 1024 * 1024;

/// A plugin root read from a fetched commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    /// The commit fetched.
    pub revision: String,
    /// The plugin root's files, ready to write.
    pub files: Vec<TreeFile>,
    /// Their tree digest.
    pub digest: Digest,
}

/// `<home>/staging`: plugin sources being verified. Safe to delete.
#[must_use]
pub fn staging_dir(home: &Path) -> PathBuf {
    home.join("staging")
}

/// Fetch `source` at `revision` into the object store `objects` (its
/// parent made if missing) and read its plugin root. The store is left for
/// the caller to remove.
///
/// # Errors
///
/// `plugin_fetch_failed` when the fetch fails; `plugin_source_refused` when
/// the commit has no plugin root, or the root holds a link or a submodule
/// (Orbit installs neither); the repository's and file tree's errors.
pub fn fetch(host: &Host, objects: &Path, source: &str, revision: &str) -> Result<Source, Error> {
    if let Some(parent) = objects.parent() {
        host.tree().ensure_dir(parent)?;
    }
    let url = rule::git_url(source);
    let fetched = host
        .repository()
        .fetch(objects, url, Some(revision))
        .map_err(|err| Error::SourceFetch {
            source_url: source.to_owned(),
            detail: err.to_string(),
        })?;
    if fetched != revision {
        return Err(Error::SourceRefused {
            source_url: source.to_owned(),
            detail: format!("fetching {revision} gave {fetched}"),
        });
    }
    let stored = host
        .repository()
        .files(objects, revision, PLUGIN_ROOT, FILE_LIMIT)?;
    let files = plugin_files(source, stored)?;
    let digest = digest_of(&files);
    Ok(Source {
        revision: fetched,
        files,
        digest,
    })
}

/// The plugin root's files, refusing what Orbit would not install.
fn plugin_files(source: &str, stored: Vec<StoredFile>) -> Result<Vec<TreeFile>, Error> {
    let refused = |detail: String| Error::SourceRefused {
        source_url: source.to_owned(),
        detail,
    };
    if stored.is_empty() {
        return Err(refused(format!(
            "the commit has no {PLUGIN_ROOT}/ directory"
        )));
    }
    stored
        .into_iter()
        .map(|file| match file.kind {
            StoredKind::File | StoredKind::Executable => Ok(TreeFile {
                executable: file.kind == StoredKind::Executable,
                path: file.path,
                bytes: file.bytes,
            }),
            StoredKind::Link => Err(refused(format!(
                "{PLUGIN_ROOT}/{} is a link, which Orbit refuses in a plugin root",
                file.path
            ))),
            StoredKind::Submodule => Err(refused(format!(
                "{PLUGIN_ROOT}/{} is a submodule, which is never fetched",
                file.path
            ))),
        })
        .collect()
}

/// The tree digest of `files` written under an empty root: each file, and
/// each directory its path implies.
#[must_use]
pub fn digest_of(files: &[TreeFile]) -> Digest {
    let mut dirs = BTreeSet::new();
    let mut entries = Vec::new();
    for file in files {
        let mut prefix = String::new();
        let parts: Vec<&str> = file.path.split('/').collect();
        if let Some((_name, parents)) = parts.split_last() {
            for part in parents {
                if !prefix.is_empty() {
                    prefix.push('/');
                }
                prefix.push_str(part);
                dirs.insert(prefix.clone());
            }
        }
        entries.push(Walked {
            path: file.path.clone(),
            kind: WalkedKind::File {
                executable: file.executable,
                sha256: digest::sha256(&file.bytes),
            },
        });
    }
    entries.extend(dirs.into_iter().map(|path| Walked {
        path,
        kind: WalkedKind::Dir,
    }));
    digest::of_entries(entries)
}
