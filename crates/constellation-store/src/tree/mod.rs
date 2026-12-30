//! Reads and changes the home directory's files outside the database; imports contract and error.
//!
//! The file tree: every file the CLI manages in the home directory beside
//! `registry.db`, and the few it touches outside it, through one module
//! (STD-02 R47). The guide skill's files, `config.toml`, the links in
//! `bin/` and in a provider's skills folder, the unpacked tools under
//! `tools/` and their receipts, and the programs found on `PATH`.
//!
//! The kit's `cw_fs` writes and reads private files (`0700` directories,
//! `0600` files, refusing links and loose permissions); it has no link, no
//! executable file and no directory walk, so this module uses `std::fs` for
//! those and only those. Nothing here decides anything: which file to write,
//! which link to swap and what a refusal means are an app's rules.
#![expect(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "the file tree's links, executables, walks and archive unpacking: cw_fs has no \
              link, no executable file and no walk (STD-02 R47)"
)]

mod materialize;
mod shared;
mod unpack;
mod walk;

use sha2::{Digest as _, Sha256};
use std::ffi::{CStr, CString, OsStr};
use std::fs;
use std::io::{self, Read as _};
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
use std::os::unix::io::{AsRawFd as _, FromRawFd as _, OwnedFd, RawFd};
use std::path::{Path, PathBuf};

use crate::contract::Digest;
use crate::error::{Error, Result};

pub use materialize::{TreeFile, materialize};
#[cfg(test)]
pub(crate) use shared::{BEFORE_JOURNAL_LIST, JOURNAL_LIST_DENIED, TMP_FAILURE};
pub use shared::{
    canonical, create_shared, ensure_shared_dir, link_shared, read_shared, remove_file,
    store_snapshot, write_shared,
};
pub use unpack::unpack;
pub use walk::{Walk, Walked, WalkedKind, walk};

#[cfg(any(test, feature = "test-support"))]
pub use shared::create_shared_with_writer;

/// One durability or publication event recorded while flushing a tree.
#[cfg(test)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FlushEvent {
    FileSync { path: PathBuf, mode: u32 },
    DirSync { path: PathBuf, mode: u32 },
    Rename { from: PathBuf, to: PathBuf },
}

// Test-only seams: the mode each file's flush saw, the ordered sequence of
// file/directory flushes and renames, and injected failures for mode, file
// sync, and directory sync steps.
#[cfg(test)]
thread_local! {
    pub(crate) static BEFORE_PRIVATE_DIR_CREATE: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::RefCell::new(None) };
    pub(crate) static AFTER_PRIVATE_DIR_CREATE: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::RefCell::new(None) };
    pub(crate) static BEFORE_PRIVATE_DIR_CHMOD: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::RefCell::new(None) };
    pub(crate) static FLUSHED_MODES: std::cell::RefCell<Vec<u32>> =
        const { std::cell::RefCell::new(Vec::new()) };
    pub(crate) static FLUSH_EVENTS: std::cell::RefCell<Vec<FlushEvent>> =
        const { std::cell::RefCell::new(Vec::new()) };
    pub(crate) static FINISH_FAILURE: std::cell::Cell<Option<&'static str>> =
        const { std::cell::Cell::new(None) };
}

/// Owner-only mode requested when creating private directories (`0700`).
const PRIVATE_DIR_MODE: libc::mode_t = 0o700;

/// What is at a path, without following a link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Entry {
    /// Nothing.
    Missing,
    /// A regular file.
    File {
        /// Whether any execute bit is set.
        executable: bool,
    },
    /// A directory.
    Dir,
    /// A symbolic link, and where it points as written.
    Link {
        /// The link's target, unresolved.
        target: PathBuf,
    },
    /// A socket, device or pipe.
    Other,
}

/// What a step did to the tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    /// It made what was missing.
    Created,
    /// What was there already matched.
    Unchanged,
    /// It replaced what differed.
    Replaced,
    /// Something else was there, and it was left alone.
    Kept,
    /// It removed what was there.
    Removed,
}

/// A program found on a search path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Program {
    /// Where it was found: the directory joined with its name.
    pub path: PathBuf,
    /// The file it is after every link is followed.
    pub resolved: PathBuf,
}

/// What is at `path`, without following a link.
///
/// # Errors
///
/// `io_error` when the path cannot be inspected.
pub fn entry(path: &Path) -> std::result::Result<Entry, cw_base::Error> {
    Ok(inspect(path)?)
}

/// Make the directory `path` and any missing parent, owner-only. An
/// existing directory is left as it is. Before success, ancestor directories
/// within the same filesystem are flushed so entries left by an earlier failed
/// creation are durable, stopping at a mount boundary or a traverse-only host
/// ancestor that cannot be opened read-only for `fsync`.
///
/// # Errors
///
/// `path_occupied` when something that is not a directory is there;
/// `io_error` when it cannot be made or a required creation parent or owned
/// writable ancestor cannot be flushed.
pub fn ensure_dir(path: &Path) -> std::result::Result<Change, cw_base::Error> {
    let change = match inspect(path)? {
        Entry::Dir => Change::Unchanged,
        Entry::Missing => {
            make_private_dir(path)?;
            Change::Created
        }
        found @ (Entry::File { .. } | Entry::Link { .. } | Entry::Other) => {
            return Err(occupied(path, &found).into());
        }
    };
    let resolved = fs::canonicalize(path).map_err(|source| io_error("resolve", path, source))?;
    let target_dev = fs::symlink_metadata(&resolved)
        .map_err(|source| io_error("inspect", &resolved, source))?
        .dev();
    for ancestor in resolved.ancestors().skip(1) {
        #[cfg(test)]
        injected_failure("ancestor_dir_sync", "sync", ancestor)?;
        if let Ok(meta) = fs::symlink_metadata(ancestor)
            && meta.file_type().is_dir()
            && meta.dev() != target_dev
        {
            break;
        }
        match open_dir_for_sync(ancestor) {
            Ok(dir) => sync_dir_handle(&dir, ancestor)?,
            Err(err) if is_traverse_only_ancestor(ancestor, &err) => break,
            Err(err) => return Err(err.into()),
        }
    }
    Ok(change)
}

/// The bytes of the regular file at `path`, at most `limit` of them, or
/// `None` when nothing is there.
///
/// # Errors
///
/// The kit's refusals of a link, another user's file or one open to
/// others; `store_too_large` past `limit`; `path_occupied` for a directory.
pub fn read_file(path: &Path, limit: u64) -> std::result::Result<Option<Vec<u8>>, cw_base::Error> {
    match inspect(path)? {
        Entry::Missing => Ok(None),
        Entry::File { .. } | Entry::Link { .. } => Ok(Some(
            cw_fs::read(path, cw_fs::Cap::bytes(limit)).map_err(Error::Fs)?,
        )),
        found @ (Entry::Dir | Entry::Other) => Err(occupied(path, &found).into()),
    }
}

/// Make the file at `path` hold `bytes`, atomically: `Created` when it was
/// missing, `Unchanged` when it already held them, `Replaced` otherwise.
///
/// # Errors
///
/// `path_occupied` when a directory or link is there; the kit's file errors.
pub fn write_file(path: &Path, bytes: &[u8]) -> std::result::Result<Change, cw_base::Error> {
    let change = match inspect(path)? {
        Entry::Missing => Change::Created,
        Entry::File { .. } => {
            let held = cw_fs::read(path, cw_fs::Cap::bytes(cap_for(bytes))).map_err(Error::Fs);
            if held.is_ok_and(|held| held == bytes) {
                return Ok(Change::Unchanged);
            }
            Change::Replaced
        }
        found @ (Entry::Dir | Entry::Link { .. } | Entry::Other) => {
            return Err(occupied(path, &found).into());
        }
    };
    cw_fs::write_atomic(path, bytes).map_err(Error::Fs)?;
    Ok(change)
}

/// Write `bytes` to `path` only when nothing is there: `Created`, else
/// `Unchanged` when it holds the same bytes and `Kept` when it differs.
///
/// # Errors
///
/// `path_occupied` when a directory or link is there; the kit's file errors.
pub fn create_file(path: &Path, bytes: &[u8]) -> std::result::Result<Change, cw_base::Error> {
    match inspect(path)? {
        Entry::Missing => {
            cw_fs::create_new(path, bytes).map_err(Error::Fs)?;
            Ok(Change::Created)
        }
        Entry::File { .. } => {
            let held = cw_fs::read(path, cw_fs::Cap::bytes(cap_for(bytes))).map_err(Error::Fs);
            Ok(if held.is_ok_and(|held| held == bytes) {
                Change::Unchanged
            } else {
                Change::Kept
            })
        }
        found @ (Entry::Dir | Entry::Link { .. } | Entry::Other) => {
            Err(occupied(path, &found).into())
        }
    }
}

/// Point a new link at `link` to `target` when nothing is there:
/// `Created`; `Unchanged` when a link to `target` is already there; `Kept`
/// when anything else is, which is left alone.
///
/// # Errors
///
/// `io_error` when the link cannot be made.
pub fn link(link: &Path, target: &Path) -> std::result::Result<Change, cw_base::Error> {
    match inspect(link)? {
        Entry::Missing => {
            make_link(link, target)?;
            Ok(Change::Created)
        }
        Entry::Link { target: held } if held == target => Ok(Change::Unchanged),
        Entry::File { .. } | Entry::Dir | Entry::Link { .. } | Entry::Other => Ok(Change::Kept),
    }
}

/// Point the link at `link` to `target` by renaming a new link over it, so
/// a reader sees the old target or the new one, never neither. Flush `link`'s
/// parent directory before returning so the link entry survives a crash
/// (STD-03 R5), including when `link` already points to `target` after an
/// earlier failed flush. If the post-rename parent flush fails, `link`
/// already names `target` and the call returns `io_error`.
///
/// # Errors
///
/// `path_occupied` when a file or directory is at `link`; `io_error`.
pub fn swap_link(link: &Path, target: &Path) -> std::result::Result<Change, cw_base::Error> {
    let change = match inspect(link)? {
        Entry::Link { target: held } if held == target => {
            sync_parent_dir(link)?;
            return Ok(Change::Unchanged);
        }
        Entry::Link { .. } => Change::Replaced,
        Entry::Missing => Change::Created,
        found @ (Entry::File { .. } | Entry::Dir | Entry::Other) => {
            return Err(occupied(link, &found).into());
        }
    };
    let fresh = sibling(link, ".swap");
    if !matches!(inspect(&fresh)?, Entry::Missing) {
        fs::remove_file(&fresh).map_err(|source| io_error("remove", &fresh, source))?;
    }
    make_link(&fresh, target)?;
    #[cfg(test)]
    record_rename(&fresh, link);
    fs::rename(&fresh, link).map_err(|source| io_error("rename", link, source))?;
    sync_parent_dir(link)?;
    Ok(change)
}

/// Remove the link at `link`: `Removed`, or `Unchanged` when nothing is
/// there.
///
/// # Errors
///
/// `path_occupied` when a file or directory is there; `io_error`.
pub fn remove_link(link: &Path) -> std::result::Result<Change, cw_base::Error> {
    match inspect(link)? {
        Entry::Missing => Ok(Change::Unchanged),
        Entry::Link { .. } => {
            fs::remove_file(link).map_err(|source| io_error("remove", link, source))?;
            Ok(Change::Removed)
        }
        found @ (Entry::File { .. } | Entry::Dir | Entry::Other) => {
            Err(occupied(link, &found).into())
        }
    }
}

/// Remove the directory `dir` and everything in it: `Removed`, or
/// `Unchanged` when nothing is there. A link is never followed.
///
/// # Errors
///
/// `path_occupied` when something that is not a directory is there;
/// `io_error`.
pub fn remove_tree(dir: &Path) -> std::result::Result<Change, cw_base::Error> {
    match inspect(dir)? {
        Entry::Missing => Ok(Change::Unchanged),
        Entry::Dir => {
            fs::remove_dir_all(dir).map_err(|source| io_error("remove", dir, source))?;
            Ok(Change::Removed)
        }
        found @ (Entry::File { .. } | Entry::Link { .. } | Entry::Other) => {
            Err(occupied(dir, &found).into())
        }
    }
}

/// Rename the fully written directory `staged` to `dest`, which must not
/// exist, so `dest` is whole or absent: `Created`. Every directory in
/// `staged` (deepest first, then `staged` itself) is flushed before the
/// rename, and `dest`'s parent directory is flushed after it (STD-03 R5).
/// Nothing is removed or replaced; a refused or failed rename leaves
/// `staged` for its owner. If the post-rename parent flush fails, `dest` is
/// already published and the call returns `io_error`. The caller holds the
/// lock that keeps another writer from making `dest`.
///
/// # Errors
///
/// `path_occupied` when anything is at `dest` or its parent is a link; `io_error`.
pub fn publish_dir(staged: &Path, dest: &Path) -> std::result::Result<Change, cw_base::Error> {
    refuse_linked_parent(dest)?;
    match inspect(dest)? {
        Entry::Missing => {}
        found @ (Entry::File { .. } | Entry::Dir | Entry::Link { .. } | Entry::Other) => {
            return Err(occupied(dest, &found).into());
        }
    }
    sync_tree_dirs(staged)?;
    #[cfg(test)]
    record_rename(staged, dest);
    fs::rename(staged, dest).map_err(|source| io_error("rename", dest, source))?;
    sync_parent_dir(dest)?;
    Ok(Change::Created)
}

/// Refuse a symbolic-link parent before publishing anything into it.
pub(crate) fn refuse_linked_parent(dest: &Path) -> Result<()> {
    if let Some(parent) = dest.parent().filter(|path| !path.as_os_str().is_empty()) {
        let found = inspect(parent)?;
        if matches!(found, Entry::Link { .. }) {
            return Err(occupied(parent, &found));
        }
    }
    Ok(())
}

/// The names in the directory `dir`, sorted; empty when it is missing.
/// A name that is not UTF-8 is left out.
///
/// # Errors
///
/// `path_occupied` when `dir` is not a directory; `io_error`.
pub fn list(dir: &Path) -> std::result::Result<Vec<String>, cw_base::Error> {
    match inspect(dir)? {
        Entry::Missing => return Ok(Vec::new()),
        Entry::Dir => {}
        found @ (Entry::File { .. } | Entry::Link { .. } | Entry::Other) => {
            return Err(occupied(dir, &found).into());
        }
    }
    let entries = fs::read_dir(dir).map_err(|source| io_error("list", dir, source))?;
    let mut names = Vec::new();
    for found in entries {
        let found = found.map_err(|source| io_error("list", dir, source))?;
        if let Some(name) = found.file_name().to_str() {
            names.push(name.to_owned());
        }
    }
    names.sort();
    Ok(names)
}

/// The SHA-256 digest of the regular file at `path`.
///
/// # Errors
///
/// `path_occupied` when it is not a regular file; `io_error`.
pub fn file_digest(path: &Path) -> std::result::Result<Digest, cw_base::Error> {
    match inspect(path)? {
        Entry::File { .. } => Ok(Digest::from_bytes(hash_file(path)?)),
        found @ (Entry::Missing | Entry::Dir | Entry::Link { .. } | Entry::Other) => {
            Err(occupied(path, &found).into())
        }
    }
}

/// Every program named `name` in `dirs`, in order: a file with an execute
/// bit, reached by following links. A directory that cannot be read is
/// skipped, as a shell skips it.
#[must_use]
pub fn programs(dirs: &[PathBuf], name: &OsStr) -> Vec<Program> {
    let mut found: Vec<Program> = Vec::new();
    for dir in dirs {
        let path = dir.join(name);
        let runs = fs::metadata(&path)
            .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0);
        if !runs || found.iter().any(|program| program.path == path) {
            continue;
        }
        let resolved = fs::canonicalize(&path).unwrap_or_else(|_unresolved| path.clone());
        found.push(Program { path, resolved });
    }
    found
}

/// What is at `path`, without following a link.
pub(crate) fn inspect(path: &Path) -> Result<Entry> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Entry::Missing),
        Err(source) => return Err(io_error("inspect", path, source)),
    };
    let kind = meta.file_type();
    Ok(if kind.is_symlink() {
        let target = fs::read_link(path).map_err(|source| io_error("read link", path, source))?;
        Entry::Link { target }
    } else if kind.is_dir() {
        Entry::Dir
    } else if kind.is_file() {
        Entry::File {
            executable: meta.permissions().mode() & 0o111 != 0,
        }
    } else {
        Entry::Other
    })
}

/// Make `path` and its missing parents, each owner-only whatever the umask.
pub(crate) fn make_private_dir(path: &Path) -> Result<()> {
    if path.as_os_str().is_empty() {
        return Err(io_error(
            "create",
            path,
            io::Error::new(io::ErrorKind::NotFound, "empty directory path"),
        ));
    }
    match inspect(path)? {
        Entry::Dir => return Ok(()),
        Entry::Missing => {}
        found @ (Entry::File { .. } | Entry::Link { .. } | Entry::Other) => {
            return Err(occupied(path, &found));
        }
    }

    let mut missing = Vec::new();
    let mut current = path;
    while !current.as_os_str().is_empty() && matches!(inspect(current)?, Entry::Missing) {
        let Some(name) = current.file_name() else {
            return Err(io_error(
                "create",
                current,
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "missing directory path has no component name",
                ),
            ));
        };
        missing.push((name.to_os_string(), current.to_path_buf()));
        let Some(parent) = current.parent() else {
            break;
        };
        current = parent;
    }
    if missing.is_empty() {
        return match inspect(path)? {
            Entry::Dir => Ok(()),
            Entry::Missing => Err(io_error(
                "create",
                path,
                io::Error::new(io::ErrorKind::NotFound, "directory vanished"),
            )),
            found @ (Entry::File { .. } | Entry::Link { .. } | Entry::Other) => {
                Err(occupied(path, &found))
            }
        };
    }

    let anchor = if current.as_os_str().is_empty() {
        Path::new(".")
    } else {
        current
    };
    let canonical_anchor =
        fs::canonicalize(anchor).map_err(|source| io_error("resolve", anchor, source))?;
    let mut parent_dir = open_anchor_dir(&canonical_anchor, anchor)?;

    for (name, display_path) in missing.into_iter().rev() {
        parent_dir = create_or_open_private_child(&parent_dir, &name, &display_path)?;
    }
    Ok(())
}

/// Give the new file `file`, at `path`, its final `mode` and flush it. The
/// umask may have cleared bits the mode asked for, so the mode is set on the
/// open descriptor before the flush: the flush then makes it durable with the
/// contents, before the tree is published (STD-03 R5).
///
/// # Errors
///
/// `io_error` when the mode cannot be set or the flush fails.
pub(crate) fn finish_file(file: &fs::File, path: &Path, mode: u32) -> Result<()> {
    #[cfg(test)]
    injected_failure("mode", "set the permissions of", path)?;
    file.set_permissions(fs::Permissions::from_mode(mode))
        .map_err(|source| io_error("set the permissions of", path, source))?;
    #[cfg(test)]
    {
        injected_failure("sync", "sync", path)?;
        let flushed = file
            .metadata()
            .map_err(|source| io_error("read", path, source))?;
        let mode = flushed.permissions().mode() & 0o777;
        FLUSHED_MODES.with(|modes| {
            modes.borrow_mut().push(mode);
        });
        FLUSH_EVENTS.with(|events| {
            events.borrow_mut().push(FlushEvent::FileSync {
                path: path.to_path_buf(),
                mode,
            });
        });
    }
    file.sync_all()
        .map_err(|source| io_error("sync", path, source))
}

/// Record a directory rename in the test flush event log.
#[cfg(test)]
pub(crate) fn record_rename(from: &Path, to: &Path) {
    FLUSH_EVENTS.with(|events| {
        events.borrow_mut().push(FlushEvent::Rename {
            from: from.to_path_buf(),
            to: to.to_path_buf(),
        });
    });
}

/// Open an existing directory read-only without following a symbolic link so
/// it can be flushed with `fsync`.
fn open_dir_for_sync(path: &Path) -> Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    options.custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC);
    options
        .open(path)
        .map_err(|source| io_error("open", path, source))
}

/// Whether opening `ancestor` for `fsync` failed only because it is a
/// traverse-only or foreign-owned unreadable host ancestor rather than a
/// writable directory owned by this user.
fn is_traverse_only_ancestor(ancestor: &Path, err: &Error) -> bool {
    let Error::Io {
        action: "open",
        source,
        ..
    } = err
    else {
        return false;
    };
    if source.kind() != io::ErrorKind::PermissionDenied {
        return false;
    }
    let Ok(meta) = fs::symlink_metadata(ancestor) else {
        return false;
    };
    if !meta.file_type().is_dir() {
        return false;
    }
    let mode = meta.permissions().mode() & 0o777;
    let traverse_only = mode & 0o400 == 0 && mode & 0o200 == 0 && mode & 0o100 != 0;
    meta.uid() != current_euid() || traverse_only
}

/// Flush the open directory descriptor `dir`, at `path`, so its entries and
/// metadata (including final mode) are durable (STD-03 R5).
pub(crate) fn sync_dir_handle(dir: &fs::File, path: &Path) -> Result<()> {
    #[cfg(test)]
    {
        let mode = dir
            .metadata()
            .map_err(|source| io_error("read", path, source))?
            .permissions()
            .mode()
            & 0o777;
        FLUSH_EVENTS.with(|events| {
            events.borrow_mut().push(FlushEvent::DirSync {
                path: path.to_path_buf(),
                mode,
            });
        });
    }
    dir.sync_all()
        .map_err(|source| io_error("sync", path, source))
}

/// Open and flush the directory at `path` without following a symbolic link.
fn sync_dir(path: &Path) -> Result<()> {
    let dir = open_dir_for_sync(path)?;
    sync_dir_handle(&dir, path)
}

/// Flush every directory inside `root` (deepest first) and then `root` itself,
/// without following symbolic links, so directory entries and final modes are
/// durable before the tree is renamed into place (STD-03 R5).
///
/// # Errors
///
/// `io_error` when a directory cannot be opened, listed, inspected or flushed.
pub(crate) fn sync_tree_dirs(root: &Path) -> Result<()> {
    let mut order = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        // Confirm the directory itself is not a symbolic link before listing it.
        match inspect(&dir)? {
            Entry::Dir => {}
            found @ (Entry::Missing | Entry::File { .. } | Entry::Link { .. } | Entry::Other) => {
                return Err(io_error(
                    "open",
                    &dir,
                    io::Error::new(
                        io::ErrorKind::InvalidInput,
                        format!("expected directory, found {found:?}"),
                    ),
                ));
            }
        }
        let mut subdirs = Vec::new();
        let entries = fs::read_dir(&dir).map_err(|source| io_error("list", &dir, source))?;
        for entry in entries {
            let entry = entry.map_err(|source| io_error("list", &dir, source))?;
            let child = entry.path();
            let meta = fs::symlink_metadata(&child)
                .map_err(|source| io_error("inspect", &child, source))?;
            if meta.file_type().is_dir() {
                subdirs.push(child);
            }
        }
        subdirs.sort();
        pending.extend(subdirs);
        order.push(dir);
    }
    for dir in order.into_iter().rev() {
        #[cfg(test)]
        injected_failure("tree_dir_sync", "sync", &dir)?;
        sync_dir(&dir)?;
    }
    Ok(())
}

/// Flush `dest`'s parent directory without following a symbolic link at the
/// parent itself, so a rename into that directory survives a crash (STD-03 R5).
///
/// # Errors
///
/// `io_error` when the parent directory cannot be opened or flushed.
pub(crate) fn sync_parent_dir(dest: &Path) -> Result<()> {
    let parent = match dest.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        Some(_) | None => Path::new("."),
    };
    #[cfg(test)]
    injected_failure("parent_dir_sync", "sync", parent)?;
    sync_dir(parent)
}

/// The injected failure of `step`, when the test asks for one.
#[cfg(test)]
fn injected_failure(step: &'static str, action: &'static str, path: &Path) -> Result<()> {
    if FINISH_FAILURE.with(std::cell::Cell::get) == Some(step) {
        return Err(io_error(action, path, io::Error::other("injected failure")));
    }
    Ok(())
}

/// Create one missing child directory inside `parent_dir` and return a
/// descriptor for it. An existing child is opened without changing its mode.
///
/// A new child already at `0700` needs no mode update. Otherwise Linux changes
/// the validated `O_PATH` descriptor through `/proc/self/fd`; macOS uses the
/// validated `O_SEARCH` descriptor, or the fallback described below when it
/// cannot search the child. Other Unix targets use an opened read descriptor
/// when permissions allow it. The child is then reopened and its device,
/// inode and mode checked.
///
/// `mkdirat` returns no descriptor, so a replacement before validation can be
/// mistaken for the new directory. The macOS name-based fallback also permits
/// a replacement between validation and the mode update; see
/// `finish_macos_unsearchable_child`.
fn create_or_open_private_child(
    parent_dir: &fs::File,
    name: &OsStr,
    display_path: &Path,
) -> Result<fs::File> {
    let c_name = c_component_name(name, display_path)?;
    #[cfg(test)]
    run_before_private_dir_create();
    match mkdir_at(parent_dir.as_raw_fd(), &c_name) {
        Ok(()) => {
            let child = (|| {
                #[cfg(test)]
                run_after_private_dir_create();
                let parent_meta = parent_dir
                    .metadata()
                    .map_err(|source| io_error("inspect", display_path, source))?;
                let child_dir = match open_child_dir_for_identity(parent_dir.as_raw_fd(), &c_name) {
                    Ok(child) => child,
                    #[cfg(target_os = "macos")]
                    Err(source) if source.kind() == io::ErrorKind::PermissionDenied => {
                        return finish_macos_unsearchable_child(
                            parent_dir.as_raw_fd(),
                            &c_name,
                            &parent_meta,
                            display_path,
                        );
                    }
                    Err(source) => return Err(io_error("open", display_path, source)),
                };
                let child_meta = child_dir
                    .metadata()
                    .map_err(|source| io_error("inspect", display_path, source))?;
                validate_created_dir(&parent_meta, &child_meta, display_path)?;
                #[cfg(test)]
                run_before_private_dir_chmod();
                if child_meta.permissions().mode() & 0o777 != 0o700 {
                    set_dir_mode_0700(&child_dir, display_path)?;
                    let updated_meta = child_dir
                        .metadata()
                        .map_err(|source| io_error("inspect", display_path, source))?;
                    if updated_meta.permissions().mode() & 0o777 != 0o700 {
                        return Err(io_error(
                            "set the permissions of",
                            display_path,
                            io::Error::new(
                                io::ErrorKind::InvalidData,
                                "directory mode did not become 0700",
                            ),
                        ));
                    }
                }
                verify_and_open_child_dir_by_id(
                    parent_dir.as_raw_fd(),
                    &c_name,
                    child_meta.dev(),
                    child_meta.ino(),
                    display_path,
                )
            })()?;
            let parent_path = display_path
                .parent()
                .filter(|path| !path.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            #[cfg(test)]
            injected_failure("create_parent_dir_sync", "sync", parent_path)?;
            // The anchor can be an O_PATH/O_SEARCH descriptor, which cannot be
            // synced. Reopen the same directory through its descriptor.
            let dot = c".";
            let sync_parent = open_dir_at(
                parent_dir.as_raw_fd(),
                dot,
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
            )
            .map_err(|source| io_error("open", parent_path, source))?;
            sync_dir_handle(&sync_parent, parent_path)?;
            Ok(child)
        }
        Err(source) if source.kind() == io::ErrorKind::AlreadyExists => {
            open_existing_child_dir(parent_dir.as_raw_fd(), &c_name, display_path)
        }
        Err(source) => Err(io_error("create", display_path, source)),
    }
}

/// Convert a single path component into a NUL-terminated C string.
fn c_component_name(name: &OsStr, display_path: &Path) -> Result<CString> {
    CString::new(name.as_bytes()).map_err(|_nul| {
        io_error(
            "create",
            display_path,
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "directory name contains NUL byte",
            ),
        )
    })
}

/// Create directory `name` inside `parent_fd` with requested mode `0700`.
fn mkdir_at(parent_fd: RawFd, name: &CStr) -> io::Result<()> {
    // SAFETY: `parent_fd` is an open directory descriptor borrowed for the
    // duration of the call, and `name` is a valid NUL-terminated C string.
    let status = unsafe { libc::mkdirat(parent_fd, name.as_ptr(), PRIVATE_DIR_MODE) };
    if status == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Open directory `name` inside `parent_fd` with `flags` (without `O_CREAT`).
fn open_dir_at(parent_fd: RawFd, name: &CStr, flags: libc::c_int) -> io::Result<fs::File> {
    // SAFETY: `parent_fd` is an open directory descriptor borrowed for the
    // duration of the call, `name` is a valid NUL-terminated C string, and
    // `O_CREAT` is not set so `openat` reads no variadic mode argument.
    let raw_fd = unsafe { libc::openat(parent_fd, name.as_ptr(), flags) };
    if raw_fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `openat` returned a newly opened, owned file descriptor.
    let owned = unsafe { OwnedFd::from_raw_fd(raw_fd) };
    Ok(fs::File::from(owned))
}

/// Open the canonicalized nearest existing ancestor directory without
/// following symlinks.
fn open_anchor_dir(canonical_anchor: &Path, display_path: &Path) -> Result<fs::File> {
    #[cfg(target_os = "macos")]
    {
        let c_anchor = c_component_name(canonical_anchor.as_os_str(), display_path)?;
        open_dir_at(
            libc::AT_FDCWD,
            &c_anchor,
            libc::O_SEARCH | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
        .map_err(|source| io_error("open", display_path, source))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let mut options = fs::OpenOptions::new();
        options.read(true);
        #[cfg(target_os = "linux")]
        let flags = libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
        #[cfg(not(target_os = "linux"))]
        let flags = libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
        options.custom_flags(flags);
        options
            .open(canonical_anchor)
            .map_err(|source| io_error("open", display_path, source))
    }
}

/// Open a newly created child directory without following symlinks and without
/// requiring owner read permission (which a restrictive umask may clear).
fn open_child_dir_for_identity(parent_fd: RawFd, name: &CStr) -> io::Result<fs::File> {
    #[cfg(target_os = "linux")]
    let flags = libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    #[cfg(target_os = "macos")]
    let flags = libc::O_SEARCH | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    open_dir_at(parent_fd, name, flags)
}

/// Handle a newly created directory on macOS when `O_SEARCH` returned `EACCES`
/// because the umask cleared the owner execute bit (`0600`, `0400`, `0200`, or
/// `0000`).
///
/// Readable children are validated and changed through an `O_RDONLY` descriptor.
/// If opening also fails with permission denied, `fstatat` validates the name
/// without following links and `fchmodat` changes that name without following
/// links. A replacement between those calls can receive `0700`, even if it was
/// not owner-only; the subsequent reopen and identity check detects a changed
/// inode only after the mode update.
#[cfg(target_os = "macos")]
fn finish_macos_unsearchable_child(
    parent_fd: RawFd,
    name: &CStr,
    parent_meta: &fs::Metadata,
    display_path: &Path,
) -> Result<fs::File> {
    // Readable modes (0600, 0400, e.g. umask 0177) can still be bound to an
    // open descriptor via `O_RDONLY | O_DIRECTORY | O_NOFOLLOW`.
    match open_dir_at(
        parent_fd,
        name,
        libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
    ) {
        Ok(child_dir) => {
            let child_meta = child_dir
                .metadata()
                .map_err(|source| io_error("inspect", display_path, source))?;
            validate_created_dir(parent_meta, &child_meta, display_path)?;
            #[cfg(test)]
            run_before_private_dir_chmod();
            set_dir_mode_0700(&child_dir, display_path)?;
            let updated_meta = child_dir
                .metadata()
                .map_err(|source| io_error("inspect", display_path, source))?;
            if updated_meta.permissions().mode() & 0o777 != 0o700 {
                return Err(io_error(
                    "set the permissions of",
                    display_path,
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        "directory mode did not become 0700",
                    ),
                ));
            }
            return verify_and_open_child_dir_by_id(
                parent_fd,
                name,
                child_meta.dev(),
                child_meta.ino(),
                display_path,
            );
        }
        Err(source) if source.kind() == io::ErrorKind::PermissionDenied => {}
        Err(source) => return Err(io_error("open", display_path, source)),
    }

    // Modes lacking both owner read and execute (0200, 0000) cannot be opened
    // on macOS; validate with `fstatat(AT_SYMLINK_NOFOLLOW)` and update with
    // `fchmodat(AT_SYMLINK_NOFOLLOW)` before re-opening and verifying identity.
    let child_stat =
        lstat_at(parent_fd, name).map_err(|source| io_error("inspect", display_path, source))?;
    let stat_mode = u32::from(child_stat.st_mode);
    let is_dir = stat_mode & u32::from(libc::S_IFMT) == u32::from(libc::S_IFDIR);
    let same_device = u64::try_from(child_stat.st_dev).ok() == Some(parent_meta.dev());
    let owned_by_self = child_stat.st_uid == current_euid();
    let no_group_or_other = stat_mode & 0o077 == 0;
    if !is_dir || !same_device || !owned_by_self || !no_group_or_other {
        return Err(io_error(
            "set the permissions of",
            display_path,
            io::Error::new(
                io::ErrorKind::InvalidData,
                "created directory failed identity validation before permission update",
            ),
        ));
    }
    #[cfg(test)]
    run_before_private_dir_chmod();
    fchmod_at_nofollow(parent_fd, name)
        .map_err(|source| io_error("set the permissions of", display_path, source))?;
    verify_and_open_child_dir_by_id(
        parent_fd,
        name,
        parent_meta.dev(),
        child_stat.st_ino,
        display_path,
    )
}

/// Inspect `name` inside `parent_fd` without following symlinks.
#[cfg(target_os = "macos")]
fn lstat_at(parent_fd: RawFd, name: &CStr) -> io::Result<libc::stat> {
    let mut stat_buf = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: `parent_fd` is an open directory descriptor borrowed for the
    // duration of the call, `name` is a valid NUL-terminated C string, and
    // `stat_buf` is valid writable storage for `libc::stat`.
    let status = unsafe {
        libc::fstatat(
            parent_fd,
            name.as_ptr(),
            stat_buf.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    };
    if status != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `fstatat` returned 0 and initialized `stat_buf`.
    Ok(unsafe { stat_buf.assume_init() })
}

/// Set mode `0700` on `name` inside `parent_fd` without following symlinks.
#[cfg(target_os = "macos")]
fn fchmod_at_nofollow(parent_fd: RawFd, name: &CStr) -> io::Result<()> {
    // SAFETY: `parent_fd` is an open directory descriptor borrowed for the
    // duration of the call, and `name` is a valid NUL-terminated C string.
    let status = unsafe {
        libc::fchmodat(
            parent_fd,
            name.as_ptr(),
            PRIVATE_DIR_MODE,
            libc::AT_SYMLINK_NOFOLLOW,
        )
    };
    if status == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Open a pre-existing real directory without following symlinks and without
/// altering its permissions.
fn open_existing_child_dir(parent_fd: RawFd, name: &CStr, display_path: &Path) -> Result<fs::File> {
    #[cfg(target_os = "linux")]
    let flags = libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    #[cfg(target_os = "macos")]
    let flags = libc::O_SEARCH | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    open_dir_at(parent_fd, name, flags).map_err(|source| io_error("create", display_path, source))
}

/// Effective user id of the running process.
fn current_euid() -> u32 {
    // SAFETY: `geteuid` has no preconditions and cannot fail.
    unsafe { libc::geteuid() }
}

/// Current process umask read from `/proc/self/status` without mutating
/// process-wide state.
#[cfg(target_os = "linux")]
fn process_umask() -> Option<u32> {
    let status = fs::read_to_string("/proc/self/status").ok()?;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("Umask:") {
            return u32::from_str_radix(rest.trim(), 8).ok();
        }
    }
    None
}

/// Process umask inspection fallback on platforms without `/proc/self/status`.
#[cfg(not(target_os = "linux"))]
fn process_umask() -> Option<u32> {
    None
}

/// Validate that `child_meta` can belong to the `0700` directory just created
/// inside `parent_meta` before mutating permissions (STD-05 R7).
fn validate_created_dir(
    parent_meta: &fs::Metadata,
    child_meta: &fs::Metadata,
    display_path: &Path,
) -> Result<()> {
    let mode = child_meta.permissions().mode() & 0o777;
    let same_device = child_meta.dev() == parent_meta.dev();
    let owned_by_self = child_meta.uid() == current_euid();
    let no_group_or_other = mode & 0o077 == 0;
    let matches_umask = match process_umask() {
        // A parent default POSIX ACL may keep 0700 even under a restrictive
        // umask; when mode is already 0700 no chmod is performed.
        Some(umask) if mode != 0o700 => mode == (0o700 & !umask),
        Some(_) | None => true,
    };
    if !child_meta.file_type().is_dir()
        || !same_device
        || !owned_by_self
        || !no_group_or_other
        || !matches_umask
    {
        return Err(io_error(
            "set the permissions of",
            display_path,
            io::Error::new(
                io::ErrorKind::InvalidData,
                "created directory failed identity validation before permission update",
            ),
        ));
    }
    Ok(())
}

/// Set mode `0700` on the open directory descriptor `child_dir` without
/// re-resolving `display_path`.
fn set_dir_mode_0700(child_dir: &fs::File, display_path: &Path) -> Result<()> {
    #[cfg(target_os = "linux")]
    {
        // Linux rejects `fchmod` on `O_PATH` descriptors; `/proc/self/fd/<fd>`
        // targets the exact open kernel object bound to `child_dir`.
        let fd_path = PathBuf::from(format!("/proc/self/fd/{}", child_dir.as_raw_fd()));
        fs::set_permissions(&fd_path, fs::Permissions::from_mode(0o700))
            .map_err(|source| io_error("set the permissions of", display_path, source))
    }
    #[cfg(not(target_os = "linux"))]
    {
        child_dir
            .set_permissions(fs::Permissions::from_mode(0o700))
            .map_err(|source| io_error("set the permissions of", display_path, source))
    }
}

/// Re-open `name` inside `parent_fd` with `O_RDONLY | O_DIRECTORY | O_NOFOLLOW`
/// and confirm it still resolves to `(expected_dev, expected_ino)` with mode
/// `0700` (STD-05 R7).
fn verify_and_open_child_dir_by_id(
    parent_fd: RawFd,
    name: &CStr,
    expected_dev: u64,
    expected_ino: u64,
    display_path: &Path,
) -> Result<fs::File> {
    let verified = open_dir_at(
        parent_fd,
        name,
        libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
    )
    .map_err(|source| io_error("inspect", display_path, source))?;
    let verified_meta = verified
        .metadata()
        .map_err(|source| io_error("inspect", display_path, source))?;
    if !verified_meta.file_type().is_dir()
        || verified_meta.dev() != expected_dev
        || verified_meta.ino() != expected_ino
        || verified_meta.permissions().mode() & 0o777 != 0o700
    {
        return Err(io_error(
            "create",
            display_path,
            io::Error::new(
                io::ErrorKind::InvalidData,
                "created directory changed identity after permission update",
            ),
        ));
    }
    #[cfg(test)]
    injected_failure("dir_sync", "sync", display_path)?;
    sync_dir_handle(&verified, display_path)?;
    Ok(verified)
}

#[cfg(test)]
fn run_before_private_dir_create() {
    let hook = BEFORE_PRIVATE_DIR_CREATE.with(|slot| slot.borrow_mut().take());
    if let Some(hook) = hook {
        hook();
    }
}

#[cfg(test)]
fn run_after_private_dir_create() {
    let hook = AFTER_PRIVATE_DIR_CREATE.with(|slot| slot.borrow_mut().take());
    if let Some(hook) = hook {
        hook();
    }
}

#[cfg(test)]
fn run_before_private_dir_chmod() {
    let hook = BEFORE_PRIVATE_DIR_CHMOD.with(|slot| slot.borrow_mut().take());
    if let Some(hook) = hook {
        hook();
    }
}

/// The SHA-256 of the file at `path`, read in pieces.
pub(crate) fn hash_file(path: &Path) -> Result<[u8; 32]> {
    let mut file = fs::File::open(path).map_err(|source| io_error("read", path, source))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; 64 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|source| io_error("read", path, source))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hasher.finalize().into())
}

/// `path` with `suffix` added to its file name, in the same directory.
pub(crate) fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(suffix);
    path.with_file_name(name)
}

/// The store's error for a failed file operation.
pub(crate) fn io_error(action: &'static str, path: &Path, source: io::Error) -> Error {
    Error::Io {
        action,
        path: path.to_path_buf(),
        source,
    }
}

/// The store's refusal of `found` at `path`.
pub(crate) fn occupied(path: &Path, found: &Entry) -> Error {
    let found = match found {
        Entry::Missing => "nothing",
        Entry::File { .. } => "a file",
        Entry::Dir => "a directory",
        Entry::Link { .. } => "a link",
        Entry::Other => "a special file",
    };
    Error::Occupied {
        path: path.to_path_buf(),
        found,
    }
}

/// Make a symbolic link at `link` pointing to `target`.
fn make_link(link: &Path, target: &Path) -> Result<()> {
    std::os::unix::fs::symlink(target, link).map_err(|source| io_error("link", link, source))
}

/// A read cap that admits a file one byte longer than `bytes`, so a longer
/// file reads as different rather than failing.
fn cap_for(bytes: &[u8]) -> u64 {
    u64::try_from(bytes.len())
        .unwrap_or(u64::MAX)
        .saturating_add(1)
}

/// Remove one empty scratch directory without touching concurrent contents.
///
/// # Errors
///
/// Returns an I/O error for failures other than missing or occupied directories.
pub fn prune_empty(dir: &Path) -> std::result::Result<(), cw_base::Error> {
    match fs::remove_dir(dir) {
        Ok(()) => Ok(()),
        Err(err)
            if matches!(
                err.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::DirectoryNotEmpty
            ) =>
        {
            Ok(())
        }
        Err(err) => Err(io_error("remove empty directory", dir, err).into()),
    }
}
