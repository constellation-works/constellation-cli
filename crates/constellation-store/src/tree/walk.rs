//! Walking a directory tree for its digest.

use std::fs;
use std::path::Path;

use super::Entry;
use crate::error::{Error, Result};

/// One entry under a walked root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Walked {
    /// The path relative to the root, its parts joined with `/`.
    pub path: String,
    /// What is there.
    pub kind: WalkedKind,
}

/// What a walked entry is, with what the digest takes from it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WalkedKind {
    /// A directory.
    Dir,
    /// A regular file: its execute bit and the SHA-256 of its bytes.
    File {
        /// Whether any execute bit is set.
        executable: bool,
        /// The SHA-256 of its bytes.
        sha256: [u8; 32],
    },
    /// A symbolic link and its target as written. It is never followed.
    Link {
        /// The target, as UTF-8.
        target: String,
    },
}

/// A walked tree: its entries, and the top-level names it left out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Walk {
    /// Every entry under the root, the root itself left out, in no set
    /// order.
    pub entries: Vec<Walked>,
    /// The top-level names that were present and left out, sorted.
    pub excluded: Vec<String>,
}

/// Every entry under `root`, leaving out any top-level entry named in
/// `exclude` and everything below it, which [`Walk::excluded`] then lists.
/// A template's `.git/` and `.orbit/` are left out this way: they belong
/// to Git and Orbit.
///
/// # Errors
///
/// `path_not_utf8` for a name or link target that is not UTF-8;
/// `path_occupied` for a socket, device or pipe; `io_error`.
pub fn walk(root: &Path, exclude: &[&str]) -> std::result::Result<Walk, cw_base::Error> {
    let mut walk = Walk {
        entries: Vec::new(),
        excluded: Vec::new(),
    };
    walk_dir(root, "", exclude, &mut walk)?;
    walk.excluded.sort();
    Ok(walk)
}

/// The entries of `dir`, whose path under the root is `prefix`, and below.
fn walk_dir(dir: &Path, prefix: &str, exclude: &[&str], walk: &mut Walk) -> Result<()> {
    let entries = fs::read_dir(dir).map_err(|source| super::io_error("list", dir, source))?;
    for listed in entries {
        let listed = listed.map_err(|source| super::io_error("list", dir, source))?;
        let full = listed.path();
        let name = listed
            .file_name()
            .into_string()
            .map_err(|_not_utf8| Error::NotUtf8 { path: full.clone() })?;
        if prefix.is_empty() && exclude.contains(&name.as_str()) {
            walk.excluded.push(name);
            continue;
        }
        let path = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        match super::inspect(&full)? {
            Entry::Dir => {
                walk.entries.push(Walked {
                    path: path.clone(),
                    kind: WalkedKind::Dir,
                });
                walk_dir(&full, &path, exclude, walk)?;
            }
            Entry::File { executable } => walk.entries.push(Walked {
                path,
                kind: WalkedKind::File {
                    executable,
                    sha256: super::hash_file(&full)?,
                },
            }),
            Entry::Link { target } => {
                let target = target
                    .into_os_string()
                    .into_string()
                    .map_err(|_not_utf8| Error::NotUtf8 { path: full.clone() })?;
                walk.entries.push(Walked {
                    path,
                    kind: WalkedKind::Link { target },
                });
            }
            other @ (Entry::Other | Entry::Missing) => return Err(super::occupied(&full, &other)),
        }
    }
    Ok(())
}
