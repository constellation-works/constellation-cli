//! A workspace's files and template snapshots. Workspace files other people
//! and programs read use ordinary permissions (`0644`, `0755` for an
//! executable, `0755` directories); snapshot files in local state are
//! owner-only and read-only (`0400`, `0500` for an executable, `0700`
//! directories).
//!
//! Nothing here decides which file to write or what a refusal means; those
//! are the apps' rules.

use std::fs;
use std::io::{self, Read as _, Write as _};
use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use super::walk::{WalkedKind, walk};
use super::{Change, Entry, inspect, io_error, occupied, sibling};
use crate::error::{Error, Result};

static NEXT_STAGED_FILE: AtomicU64 = AtomicU64::new(0);

/// The bytes of the regular file at `path`, at most `limit` of them, or
/// `None` when nothing is there. A link is not followed.
///
/// # Errors
///
/// `path_occupied` for a directory, link or special file;
/// `store_too_large` past `limit`; `io_error`.
pub fn read_shared(
    path: &Path,
    limit: u64,
) -> std::result::Result<Option<Vec<u8>>, cw_base::Error> {
    match inspect(path)? {
        Entry::Missing => Ok(None),
        Entry::File { .. } => Ok(Some(read_capped(path, limit)?)),
        found @ (Entry::Dir | Entry::Link { .. } | Entry::Other) => {
            Err(occupied(path, &found).into())
        }
    }
}

/// Make the file at `path` hold `bytes`, atomically, `0644`: `Created`,
/// `Unchanged` or `Replaced`.
///
/// # Errors
///
/// `path_occupied` when a directory, link or special file is there;
/// `io_error`.
pub fn write_shared(path: &Path, bytes: &[u8]) -> std::result::Result<Change, cw_base::Error> {
    let change = match inspect(path)? {
        Entry::Missing => Change::Created,
        Entry::File { .. } => {
            let cap = u64::try_from(bytes.len())
                .unwrap_or(u64::MAX)
                .saturating_add(1);
            if read_capped(path, cap).is_ok_and(|held| held == bytes) {
                return Ok(Change::Unchanged);
            }
            Change::Replaced
        }
        found @ (Entry::Dir | Entry::Link { .. } | Entry::Other) => {
            return Err(occupied(path, &found).into());
        }
    };
    let fresh = sibling(path, ".partial");
    if !matches!(inspect(&fresh)?, Entry::Missing) {
        fs::remove_file(&fresh).map_err(|source| io_error("remove", &fresh, source))?;
    }
    write_new(&fresh, bytes, 0o644)?;
    fs::rename(&fresh, path).map_err(|source| io_error("rename", path, source))?;
    Ok(change)
}

/// Write `bytes` to `path` only when nothing is there, `0755` when
/// `executable` and `0644` otherwise: `Created`; `Unchanged` when the same
/// bytes are there; `Kept` when anything else is, which is left alone.
///
/// # Errors
///
/// `io_error`.
pub fn create_shared(
    path: &Path,
    bytes: &[u8],
    executable: bool,
) -> std::result::Result<Change, cw_base::Error> {
    create_shared_with_writer(path, bytes, executable, write_staged_file)
}

/// Create a template file with the writer separated so a failed partial write
/// can be exercised deterministically in the tree tests.
pub(crate) fn create_shared_with_writer(
    path: &Path,
    bytes: &[u8],
    executable: bool,
    write: impl FnOnce(&mut fs::File, &Path, &[u8], u32) -> Result<()>,
) -> std::result::Result<Change, cw_base::Error> {
    create_shared_with_writer_inner(path, bytes, executable, write, &NEXT_STAGED_FILE)
}

/// Create a template file using an isolated staged-file sequence.
#[cfg(test)]
pub(crate) fn create_shared_with_sequence(
    path: &Path,
    bytes: &[u8],
    executable: bool,
    staged_sequence: &AtomicU64,
) -> std::result::Result<Change, cw_base::Error> {
    create_shared_with_writer_inner(path, bytes, executable, write_staged_file, staged_sequence)
}

fn create_shared_with_writer_inner(
    path: &Path,
    bytes: &[u8],
    executable: bool,
    write: impl FnOnce(&mut fs::File, &Path, &[u8], u32) -> Result<()>,
    staged_sequence: &AtomicU64,
) -> std::result::Result<Change, cw_base::Error> {
    match inspect(path)? {
        Entry::Missing => {
            let mode = if executable { 0o755 } else { 0o644 };
            let (staged, mut file) = open_staged_file(path, mode, staged_sequence)?;
            if let Err(source) = write(&mut file, &staged, bytes, mode) {
                drop(file);
                let _ = fs::remove_file(&staged);
                return Err(source.into());
            }
            drop(file);
            if let Err(source) = fs::hard_link(&staged, path) {
                let already_exists = source.kind() == io::ErrorKind::AlreadyExists;
                let _ = fs::remove_file(&staged);
                if !already_exists {
                    return Err(io_error("link", path, source).into());
                }
                return match inspect(path)? {
                    Entry::Missing => Err(io_error("link", path, source).into()),
                    Entry::File { .. } => Ok(existing_template_file_change(path, bytes)),
                    Entry::Dir | Entry::Link { .. } | Entry::Other => Ok(Change::Kept),
                };
            }
            fs::remove_file(&staged).map_err(|source| io_error("remove", &staged, source))?;
            Ok(Change::Created)
        }
        Entry::File { .. } => Ok(existing_template_file_change(path, bytes)),
        Entry::Dir | Entry::Link { .. } | Entry::Other => Ok(Change::Kept),
    }
}

/// Classify an existing regular file without replacing it.
fn existing_template_file_change(path: &Path, bytes: &[u8]) -> Change {
    let cap = u64::try_from(bytes.len())
        .unwrap_or(u64::MAX)
        .saturating_add(1);
    if read_capped(path, cap).is_ok_and(|held| held == bytes) {
        Change::Unchanged
    } else {
        Change::Kept
    }
}

/// Reserve a unique file in the directory of `path` for a staged create. The
/// staged name does not build on the basename, so a basename at the
/// filesystem's component limit can still be staged and published.
fn open_staged_file(
    path: &Path,
    mode: u32,
    staged_sequence: &AtomicU64,
) -> Result<(PathBuf, fs::File)> {
    let mut last_candidate = PathBuf::new();
    for _attempt in 0..32 {
        let sequence = staged_sequence.fetch_add(1, Ordering::Relaxed);
        let name = format!(".cw-staged.{}.{}.partial", std::process::id(), sequence);
        let staged = path.with_file_name(name);
        if staged == path {
            last_candidate = staged;
            continue;
        }
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(mode)
            .open(&staged)
        {
            Ok(file) => return Ok((staged, file)),
            Err(source) if source.kind() == io::ErrorKind::AlreadyExists => {
                last_candidate = staged;
            }
            Err(source) => return Err(io_error("create", &staged, source)),
        }
    }
    Err(io_error(
        "create",
        &last_candidate,
        io::Error::new(
            io::ErrorKind::AlreadyExists,
            "could not reserve a unique staged file name",
        ),
    ))
}

/// Write and secure the already-open staged template file.
fn write_staged_file(file: &mut fs::File, path: &Path, bytes: &[u8], mode: u32) -> Result<()> {
    file.write_all(bytes)
        .and_then(|()| file.sync_all())
        .map_err(|source| io_error("write", path, source))?;
    // The process umask may have cleared bits the mode asked for.
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
        .map_err(|source| io_error("set the permissions of", path, source))
}

/// Make the directory `path` and its missing parents, `0755`: `Created`,
/// or `Unchanged` when it is there.
///
/// # Errors
///
/// `path_occupied` when something that is not a directory is there;
/// `io_error`.
pub fn ensure_shared_dir(path: &Path) -> std::result::Result<Change, cw_base::Error> {
    match inspect(path)? {
        Entry::Dir => Ok(Change::Unchanged),
        Entry::Missing => {
            use std::os::unix::fs::DirBuilderExt as _;
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o755)
                .create(path)
                .map_err(|source| io_error("create", path, source))?;
            Ok(Change::Created)
        }
        found @ (Entry::File { .. } | Entry::Link { .. } | Entry::Other) => {
            Err(occupied(path, &found).into())
        }
    }
}

/// The path with every link resolved, or `None` when nothing is there.
///
/// # Errors
///
/// `io_error` when it cannot be resolved for another reason.
pub fn canonical(path: &Path) -> std::result::Result<Option<PathBuf>, cw_base::Error> {
    match fs::canonicalize(path) {
        Ok(resolved) => Ok(Some(resolved)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(source) => Err(io_error("resolve", path, source).into()),
    }
}

/// Copy the tree under `from` to `dest`, which must not exist, leaving out
/// the top-level names in `exclude`, and make every file read-only: a
/// template snapshot. The copy is made in `<dest>.partial` and renamed into
/// place when whole, so `dest` is complete or absent. Links are copied as
/// links, never followed. `Unchanged` when `dest` is already there: a
/// snapshot never changes.
///
/// # Errors
///
/// `path_not_utf8`, `path_occupied`, `io_error`.
pub fn store_snapshot(
    from: &Path,
    dest: &Path,
    exclude: &[&str],
) -> std::result::Result<Change, cw_base::Error> {
    match inspect(dest)? {
        Entry::Dir => return Ok(Change::Unchanged),
        Entry::Missing => {}
        found @ (Entry::File { .. } | Entry::Link { .. } | Entry::Other) => {
            return Err(occupied(dest, &found).into());
        }
    }
    let partial = sibling(dest, ".partial");
    if matches!(inspect(&partial)?, Entry::Dir) {
        fs::remove_dir_all(&partial).map_err(|source| io_error("remove", &partial, source))?;
    }
    super::make_private_dir(&partial)?;
    let mut entries = walk(from, exclude)?.entries;
    entries.sort_by(|left, right| left.path.cmp(&right.path));
    for entry in &entries {
        let source = from.join(&entry.path);
        let target = partial.join(&entry.path);
        match &entry.kind {
            WalkedKind::Dir => super::make_private_dir(&target)?,
            WalkedKind::File { executable, .. } => {
                let bytes = fs::read(&source).map_err(|err| io_error("read", &source, err))?;
                write_new(&target, &bytes, if *executable { 0o500 } else { 0o400 })?;
            }
            WalkedKind::Link { target: points_to } => {
                std::os::unix::fs::symlink(points_to, &target)
                    .map_err(|source| io_error("link", &target, source))?;
            }
        }
    }
    fs::rename(&partial, dest).map_err(|source| io_error("rename", dest, source))?;
    Ok(Change::Created)
}

/// Make a link at `link` to `target` when nothing is there: `Created`;
/// `Unchanged` when that link is there; `Kept` when anything else is.
///
/// # Errors
///
/// `io_error`.
pub fn link_shared(link: &Path, target: &Path) -> std::result::Result<Change, cw_base::Error> {
    super::link(link, target)
}

/// Write a new file at `path` with `mode`.
fn write_new(path: &Path, bytes: &[u8], mode: u32) -> Result<()> {
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(path)
        .map_err(|source| io_error("create", path, source))?;
    write_staged_file(&mut file, path, bytes, mode)
}

/// At most `limit` bytes of the file at `path`.
fn read_capped(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let file = fs::File::open(path).map_err(|source| io_error("read", path, source))?;
    let mut bytes = Vec::new();
    file.take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|source| io_error("read", path, source))?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > limit {
        return Err(Error::FileTooLarge {
            path: path.to_path_buf(),
            limit,
        });
    }
    Ok(bytes)
}

/// Remove the regular file at `path`: `Removed`, or `Unchanged` when
/// nothing is there. A link or directory is left alone.
///
/// # Errors
///
/// `path_occupied` when something that is not a file is there; `io_error`.
pub fn remove_file(path: &Path) -> std::result::Result<Change, cw_base::Error> {
    match inspect(path)? {
        Entry::Missing => Ok(Change::Unchanged),
        Entry::File { .. } => {
            fs::remove_file(path).map_err(|source| io_error("remove", path, source))?;
            Ok(Change::Removed)
        }
        found @ (Entry::Dir | Entry::Link { .. } | Entry::Other) => {
            Err(occupied(path, &found).into())
        }
    }
}
