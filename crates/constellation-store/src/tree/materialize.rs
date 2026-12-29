//! Writing a tree of files read from somewhere else, such as a plugin's
//! source read from Git objects.

use std::fs;
use std::io::Write as _;
use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
use std::path::Path;

use super::{Change, Entry, inspect, io_error, make_private_dir, occupied};
use crate::error::{Error, Result};

/// One file of a tree to write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeFile {
    /// Its path under the tree's root, parts joined with `/`.
    pub path: String,
    /// Its bytes.
    pub bytes: Vec<u8>,
    /// Whether it is executable.
    pub executable: bool,
}

/// Write `files` under `dest`, which must not exist: `Created`. Directories
/// are owner-only, files `0600`, executables `0700`, and the bytes are
/// written as they are. A path that is absolute, empty, holds `.` or `..`,
/// or names one file twice is refused before anything is written.
///
/// # Errors
///
/// `tree_entry_refused` for such a path; `path_occupied` when `dest` is
/// there; `io_error`.
pub fn materialize(dest: &Path, files: &[TreeFile]) -> std::result::Result<Change, cw_base::Error> {
    let mut seen = std::collections::BTreeSet::new();
    for file in files {
        check(&file.path)?;
        if !seen.insert(file.path.as_str()) {
            return Err(refused(&file.path, "is named twice").into());
        }
    }
    match inspect(dest)? {
        Entry::Missing => {}
        found @ (Entry::File { .. } | Entry::Dir | Entry::Link { .. } | Entry::Other) => {
            return Err(occupied(dest, &found).into());
        }
    }
    make_private_dir(dest)?;
    for file in files {
        let path = dest.join(&file.path);
        if let Some(parent) = path.parent() {
            make_private_dir(parent)?;
        }
        let mode = if file.executable { 0o700 } else { 0o600 };
        let mut handle = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(mode)
            .open(&path)
            .map_err(|source| io_error("create", &path, source))?;
        handle
            .write_all(&file.bytes)
            .and_then(|()| handle.sync_all())
            .map_err(|source| io_error("write", &path, source))?;
        // The process umask may have cleared bits the mode asked for.
        handle
            .set_permissions(fs::Permissions::from_mode(mode))
            .map_err(|source| io_error("set the permissions of", &path, source))?;
    }
    Ok(Change::Created)
}

/// Refuse a path that could leave the root or is not a plain relative path.
fn check(path: &str) -> Result<()> {
    if path.is_empty() || path.starts_with('/') || path.contains('\0') || path.contains('\\') {
        return Err(refused(path, "is not a relative path"));
    }
    if path
        .split('/')
        .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return Err(refused(path, "has an empty, '.' or '..' part"));
    }
    Ok(())
}

fn refused(path: &str, reason: &'static str) -> Error {
    Error::TreeRefused {
        entry: path.to_owned(),
        reason,
    }
}
