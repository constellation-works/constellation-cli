//! Unpacking a release archive into a directory of its own.

use flate2::read::GzDecoder;
use std::fs;
use std::io::{self, Read as _};
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Component, Path, PathBuf};

use super::{Change, Entry};
use crate::error::{Error, Result};

/// The most bytes an archive may unpack to: no release is near it, and a
/// crafted archive cannot fill the disk.
const UNPACKED_LIMIT: u64 = 1 << 30;

/// Unpack the gzip-compressed tar `archive` into `dest`, which must not
/// exist. Entries go into `<dest>.partial` first, which is renamed to `dest`
/// when every entry is in, so `dest` is whole or absent. Only regular files
/// and directories are accepted, each inside `dest` under a usable relative
/// name: an absolute path, a `..`, a name that becomes empty after
/// normalization (such as `.`), a link or a device refuses the whole
/// archive. A file with an execute bit is given mode `0700`, any other
/// `0600`, and created directories are given `0700`. Modes are set
/// explicitly after creation so the process umask cannot clear owner bits.
/// Every directory in the staging tree (deepest first, then `<dest>.partial`
/// itself) is flushed before the rename, and `dest`'s parent directory is
/// flushed after it (STD-03 R5). If the post-rename parent flush fails,
/// `dest` is already published and the call returns `io_error`.
///
/// # Errors
///
/// `path_occupied` when `dest` exists or its parent is a link; `archive_refused` for an entry that
/// would leave `dest`, whose name becomes empty after normalization, or is
/// not a file or directory; `archive_too_large`; `archive_unreadable` when
/// the bytes are not a gzip tar; `io_error`.
pub fn unpack(archive: &[u8], dest: &Path) -> std::result::Result<Change, cw_base::Error> {
    match super::inspect(dest)? {
        Entry::Missing => {}
        found @ (Entry::File { .. } | Entry::Dir | Entry::Link { .. } | Entry::Other) => {
            return Err(super::occupied(dest, &found).into());
        }
    }
    super::refuse_linked_parent(dest)?;
    let staging = super::sibling(dest, ".partial");
    if !matches!(super::inspect(&staging)?, Entry::Missing) {
        fs::remove_dir_all(&staging)
            .map_err(|source| super::io_error("remove", &staging, source))?;
    }
    super::make_private_dir(&staging)?;
    match unpack_into(archive, &staging).and_then(|()| super::sync_tree_dirs(&staging)) {
        Ok(()) => {
            #[cfg(test)]
            super::record_rename(&staging, dest);
            fs::rename(&staging, dest).map_err(|source| super::io_error("rename", dest, source))?;
            super::sync_parent_dir(dest)?;
            Ok(Change::Created)
        }
        Err(err) => {
            // Best effort: a failed unpack leaves nothing behind.
            let _ = fs::remove_dir_all(&staging);
            Err(err.into())
        }
    }
}

/// Every entry of `archive`, checked and written under `root`.
fn unpack_into(archive: &[u8], root: &Path) -> Result<()> {
    let mut reader = tar::Archive::new(GzDecoder::new(archive));
    let entries = reader.entries().map_err(unreadable)?;
    let mut total: u64 = 0;
    for entry in entries {
        let mut entry = entry.map_err(unreadable)?;
        let name = entry.path().map_err(unreadable)?.into_owned();
        let relative = inside(&name)?;
        let kind = entry.header().entry_type();
        let target = root.join(&relative);
        if kind.is_dir() {
            super::make_private_dir(&target)?;
            continue;
        }
        if !kind.is_file() {
            return Err(refused(&name, "is not a regular file or a directory"));
        }
        total = total.saturating_add(entry.size());
        if total > UNPACKED_LIMIT {
            return Err(Error::ArchiveTooLarge {
                limit: UNPACKED_LIMIT,
            });
        }
        let executable = entry.header().mode().is_ok_and(|mode| mode & 0o111 != 0);
        if let Some(parent) = target.parent() {
            super::make_private_dir(parent)?;
        }
        write_entry(&mut entry, &target, executable)?;
    }
    Ok(())
}

/// The path of an entry as a relative path of normal parts, or the refusal.
fn inside(name: &Path) -> Result<PathBuf> {
    let mut relative = PathBuf::new();
    for part in name.components() {
        match part {
            Component::Normal(part) => relative.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(refused(name, "would land outside the directory"));
            }
        }
    }
    if relative.as_os_str().is_empty() {
        return Err(refused(name, "has no name"));
    }
    Ok(relative)
}

/// Copy one entry's bytes into a new file at `target`.
fn write_entry(entry: &mut impl io::Read, target: &Path, executable: bool) -> Result<()> {
    let mode = if executable { 0o700 } else { 0o600 };
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(target)
        .map_err(|source| super::io_error("create", target, source))?;
    io::copy(&mut entry.take(UNPACKED_LIMIT), &mut file)
        .map_err(|source| super::io_error("write", target, source))?;
    super::finish_file(&file, target, mode)
}

/// The refusal of the entry `name`.
fn refused(name: &Path, reason: &'static str) -> Error {
    Error::ArchiveRefused {
        entry: name.display().to_string(),
        reason,
    }
}

/// The error for bytes that are not a gzip tar.
fn unreadable(source: io::Error) -> Error {
    Error::ArchiveUnreadable { source }
}
