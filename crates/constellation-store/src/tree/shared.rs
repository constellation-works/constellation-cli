//! A workspace's files and template snapshots. Workspace files other people
//! and programs read use ordinary permissions (`0644`, `0755` for an
//! executable, `0755` directories); snapshot files in local state are
//! owner-only and read-only (`0400`, `0500` for an executable, `0700`
//! directories).
//!
//! Nothing here decides which file to write or what a refusal means; those
//! are the apps' rules.

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use std::fs::{self, TryLockError};
use std::io::{self, Read as _, Write as _};
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _, PermissionsExt as _};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use super::walk::{WalkedKind, walk};
use super::{Change, Entry, inspect, io_error, occupied, sibling};
use crate::error::{Error, Result};

/// Schema version of a template staging owner record.
const STAGE_RECORD_SCHEMA: u32 = 1;

/// Prefix of every template staging file created in a workspace directory.
const STAGE_FILE_PREFIX: &str = ".cw-staged.";

/// Suffix of every template staging file created in a workspace directory.
const STAGE_FILE_SUFFIX: &str = ".partial";

/// Suffix of a committed template staging owner record in the journal.
const STAGE_RECORD_SUFFIX: &str = ".stage";

/// Prefix of an uncommitted owner record while it is written and locked.
const STAGE_RECORD_TMP_PREFIX: &str = ".tmp.";

/// Maximum size in bytes of a template staging owner record.
const STAGE_RECORD_LIMIT: u64 = 64 * 1024;

static NEXT_STAGED_FILE: AtomicU64 = AtomicU64::new(0);

/// Canonicalized target identity for a staged template file.
struct TargetIdentity {
    dir: PathBuf,
    dir_text: String,
    name: String,
}

/// Durable ownership record for an in-flight template staging file.
#[derive(Debug, Deserialize, Serialize)]
struct StageRecord {
    schema: u32,
    target_dir: String,
    target_name: String,
    staged_name: String,
    expected_sha256: String,
    expected_len: u64,
}

/// Cleanup guard while reserving a locked owner record before creating the
/// workspace stage file (STD-03 R4).
struct RecordPathCleanup<'a> {
    tmp_path: Option<PathBuf>,
    record_path: Option<PathBuf>,
    _lock: &'a fs::File,
}

impl RecordPathCleanup<'_> {
    fn set_committed(&mut self, record_path: PathBuf) {
        self.tmp_path = None;
        self.record_path = Some(record_path);
    }

    fn disarm(&mut self) {
        self.tmp_path = None;
        self.record_path = None;
    }
}

impl Drop for RecordPathCleanup<'_> {
    fn drop(&mut self) {
        if let Some(path) = self.record_path.take() {
            let _ = fs::remove_file(path);
        }
        if let Some(path) = self.tmp_path.take() {
            let _ = fs::remove_file(path);
        }
    }
}

/// Cleanup guard for an active staged file and its owner record (STD-03 R4).
///
/// Both paths are unlinked before the file handles holding their advisory
/// locks drop, so concurrent recovery never observes an unlocked path belonging
/// to a finishing attempt.
struct ActiveStage {
    staged_path: Option<PathBuf>,
    record_path: Option<PathBuf>,
    staged_file: fs::File,
    _record_file: fs::File,
}

impl ActiveStage {
    fn remove_staged(&mut self) -> Result<()> {
        if let Some(path) = self.staged_path.as_ref() {
            fs::remove_file(path).map_err(|source| io_error("remove", path, source))?;
            self.staged_path = None;
        }
        Ok(())
    }

    fn remove_record(&mut self) -> Result<()> {
        if let Some(path) = self.record_path.as_ref() {
            fs::remove_file(path).map_err(|source| io_error("remove", path, source))?;
            self.record_path = None;
        }
        Ok(())
    }
}

impl Drop for ActiveStage {
    fn drop(&mut self) {
        if let Some(path) = self.staged_path.take() {
            let _ = fs::remove_file(path);
        }
        if let Some(path) = self.record_path.take() {
            let _ = fs::remove_file(path);
        }
    }
}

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
/// Stage ownership and liveness records are written to `journal`, an
/// owner-only directory outside the workspace tree. Before creating or
/// publishing `path`, abandoned stages recorded in `journal` for `path` whose
/// owner has exited and whose bytes are provably recoverable are removed;
/// live stages, unrelated files and stages whose ownership or liveness cannot
/// be established are preserved.
///
/// # Errors
///
/// `io_error`, `path_occupied`, `path_not_utf8`, or a store permission error
/// on `journal`.
pub fn create_shared(
    path: &Path,
    bytes: &[u8],
    executable: bool,
    journal: &Path,
) -> std::result::Result<Change, cw_base::Error> {
    create_shared_inner(path, bytes, executable, journal, write_staged_file)
}

/// Create a template file with the writer separated so failed or interrupted
/// partial writes can be exercised deterministically in tests.
///
/// # Errors
///
/// Returns any error from stage reconciliation, reservation, `write`, or
/// publication.
#[cfg(any(test, feature = "test-support"))]
pub fn create_shared_with_writer(
    path: &Path,
    bytes: &[u8],
    executable: bool,
    journal: &Path,
    write: impl FnOnce(&mut fs::File, &Path, &[u8], u32) -> Result<()>,
) -> std::result::Result<Change, cw_base::Error> {
    create_shared_inner(path, bytes, executable, journal, write)
}

/// Shared implementation of staged create with a pluggable writer.
fn create_shared_inner(
    path: &Path,
    bytes: &[u8],
    executable: bool,
    journal: &Path,
    write: impl FnOnce(&mut fs::File, &Path, &[u8], u32) -> Result<()>,
) -> std::result::Result<Change, cw_base::Error> {
    let target = canonical_target(path)?;
    reconcile_stages(&target, bytes, journal)?;
    match inspect(path)? {
        Entry::Missing => {
            let mode = if executable { 0o755 } else { 0o644 };
            let (staged, mut active) = open_staged_file(&target, bytes, mode, journal)?;
            if let Err(source) = write(&mut active.staged_file, &staged, bytes, mode) {
                drop(active);
                let _ = super::prune_empty(journal);
                return Err(source.into());
            }
            if let Err(source) = fs::hard_link(&staged, path) {
                let already_exists = source.kind() == io::ErrorKind::AlreadyExists;
                drop(active);
                let _ = super::prune_empty(journal);
                if !already_exists {
                    return Err(io_error("link", path, source).into());
                }
                return match inspect(path)? {
                    Entry::Missing => Err(io_error("link", path, source).into()),
                    Entry::File { .. } => Ok(existing_template_file_change(path, bytes)),
                    Entry::Dir | Entry::Link { .. } | Entry::Other => Ok(Change::Kept),
                };
            }
            active.remove_staged()?;
            active.remove_record()?;
            drop(active);
            let _ = super::prune_empty(journal);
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

/// Resolve `path`'s parent directory without following a symlink at `path`.
fn canonical_target(path: &Path) -> Result<TargetIdentity> {
    let parent = path.parent().ok_or_else(|| {
        io_error(
            "inspect",
            path,
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "target path has no parent directory",
            ),
        )
    })?;
    let name = path
        .file_name()
        .ok_or_else(|| {
            io_error(
                "inspect",
                path,
                io::Error::new(io::ErrorKind::InvalidInput, "target path has no file name"),
            )
        })?
        .to_str()
        .ok_or_else(|| Error::NotUtf8 {
            path: path.to_path_buf(),
        })?
        .to_owned();
    let dir = fs::canonicalize(parent).map_err(|source| io_error("resolve", parent, source))?;
    let dir_text = dir
        .to_str()
        .ok_or_else(|| Error::NotUtf8 { path: dir.clone() })?
        .to_owned();
    Ok(TargetIdentity {
        dir,
        dir_text,
        name,
    })
}

/// Reconcile abandoned stages recorded in `journal` for `target` before
/// creating or publishing `target` (STD-03 R9, R29).
fn reconcile_stages(target: &TargetIdentity, expected_bytes: &[u8], journal: &Path) -> Result<()> {
    match inspect(journal)? {
        Entry::Missing => return Ok(()),
        Entry::Dir => {
            cw_fs::inspect_dir(journal)?;
        }
        found @ (Entry::File { .. } | Entry::Link { .. } | Entry::Other) => {
            return Err(occupied(journal, &found));
        }
    }
    let expected_sha256 = sha256_hex(expected_bytes);
    #[cfg(test)]
    run_before_journal_list();
    let entries = match read_journal_dir(journal) {
        Ok(entries) => entries,
        // Another writer pruned the journal it left empty after the inspection
        // above. A missing journal records no stage, so there is nothing to reconcile.
        Err(source) if source.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(source) => return Err(io_error("list", journal, source)),
    };
    for entry in entries {
        let entry = entry.map_err(|source| io_error("list", journal, source))?;
        let name = entry.file_name();
        let Some(name_text) = name.to_str() else {
            continue;
        };
        if let Some(token) = name_text.strip_prefix(STAGE_RECORD_TMP_PREFIX) {
            reconcile_tmp_record(&entry.path(), token, target, journal)?;
        } else if name_text.ends_with(STAGE_RECORD_SUFFIX) {
            reconcile_one_record(&entry.path(), target, expected_bytes, &expected_sha256)?;
        }
    }
    let _ = super::prune_empty(journal);
    Ok(())
}

fn read_journal_dir(journal: &Path) -> io::Result<fs::ReadDir> {
    #[cfg(test)]
    if JOURNAL_LIST_DENIED.with(|failure| failure.replace(false)) {
        return Err(io::Error::from(io::ErrorKind::PermissionDenied));
    }
    fs::read_dir(journal)
}

/// Reclaim an uncommitted owner record (`.tmp.<token>`) left by an attempt
/// that died while publishing it, only when it is provably this target's, no
/// writer holds it, and nothing else refers to it (STD-03 R29).
///
/// Two abandoned shapes are recoverable. The attempt died after linking the
/// record to `<token>.stage` and before unlinking the temporary name: both
/// names share one inode, and removing the temporary name leaves the
/// committed record to the normal reconcile. Or it died before linking: the
/// temporary name is the only name and no workspace stage can exist yet.
fn reconcile_tmp_record(
    tmp_path: &Path,
    token: &str,
    target: &TargetIdentity,
    journal: &Path,
) -> Result<()> {
    let staged_name = format!("{STAGE_FILE_PREFIX}{token}{STAGE_FILE_SUFFIX}");
    if !is_valid_stage_name(&staged_name) {
        return Ok(());
    }
    let lstat = match tmp_metadata(tmp_path, "initial") {
        Ok(meta) => meta,
        Err(source) if source.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(source) => {
            tracing::warn!(
                path = %tmp_path.display(),
                error = %source,
                "preserving unreadable temporary stage record"
            );
            return Ok(());
        }
    };
    // A writer creates the file empty and locks it before writing, so an
    // empty file may belong to a live writer that has not locked it yet.
    if !lstat.file_type().is_file() || lstat.len() == 0 {
        tracing::warn!(path = %tmp_path.display(), "preserving unowned temporary stage record");
        return Ok(());
    }
    let tmp_file = match fs::OpenOptions::new().read(true).write(true).open(tmp_path) {
        Ok(file) => file,
        Err(source) if source.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(source) => {
            tracing::warn!(
                path = %tmp_path.display(),
                error = %source,
                "preserving unreadable temporary stage record"
            );
            return Ok(());
        }
    };
    match tmp_lock(&tmp_file) {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => return Ok(()),
        Err(TryLockError::Error(source)) => {
            tracing::warn!(
                path = %tmp_path.display(),
                error = %source,
                "preserving temporary stage record with unknown liveness"
            );
            return Ok(());
        }
    }
    let path_meta = match tmp_metadata(tmp_path, "identity") {
        Ok(meta) => meta,
        Err(source) if source.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(source) => {
            tracing::warn!(
                path = %tmp_path.display(),
                error = %source,
                "preserving unreadable temporary stage record"
            );
            return Ok(());
        }
    };
    let tmp_meta = match tmp_file_metadata(&tmp_file, "file") {
        Ok(meta) => meta,
        Err(source) => {
            tracing::warn!(
                path = %tmp_path.display(),
                error = %source,
                "preserving unreadable temporary stage record"
            );
            return Ok(());
        }
    };
    if !path_meta.file_type().is_file()
        || path_meta.dev() != tmp_meta.dev()
        || path_meta.ino() != tmp_meta.ino()
    {
        return Ok(());
    }
    let Some(record) = read_stage_record(tmp_path, &tmp_file) else {
        return Ok(());
    };
    if record.target_dir != target.dir_text || record.target_name != target.name {
        return Ok(());
    }
    if record.staged_name != staged_name {
        tracing::warn!(
            path = %tmp_path.display(),
            staged = %record.staged_name,
            "preserving temporary stage record with mismatched stage name"
        );
        return Ok(());
    }
    let tmp_meta = match tmp_file_metadata(&tmp_file, "file_final") {
        Ok(meta) => meta,
        Err(source) => {
            tracing::warn!(
                path = %tmp_path.display(),
                error = %source,
                "preserving unreadable temporary stage record"
            );
            return Ok(());
        }
    };
    let committed = journal.join(format!("{token}{STAGE_RECORD_SUFFIX}"));
    let owned = match tmp_metadata(&committed, "committed") {
        Ok(meta) => {
            meta.file_type().is_file()
                && meta.dev() == tmp_meta.dev()
                && meta.ino() == tmp_meta.ino()
        }
        Err(source) if source.kind() == io::ErrorKind::NotFound => {
            if tmp_meta.nlink() != 1 {
                false
            } else {
                let staged = target.dir.join(&staged_name);
                match tmp_metadata(&staged, "staged") {
                    Ok(_) => false,
                    Err(source) if source.kind() == io::ErrorKind::NotFound => true,
                    Err(source) => {
                        tracing::warn!(
                            path = %staged.display(),
                            record = %tmp_path.display(),
                            error = %source,
                            "preserving temporary stage record with unreachable stage path"
                        );
                        return Ok(());
                    }
                }
            }
        }
        Err(source) => {
            tracing::warn!(
                path = %committed.display(),
                record = %tmp_path.display(),
                error = %source,
                "preserving temporary stage record with unreachable committed path"
            );
            return Ok(());
        }
    };
    if !owned {
        tracing::warn!(path = %tmp_path.display(), "preserving ambiguous temporary stage record");
        return Ok(());
    }
    remove_if_present(tmp_path)
}

// Test-only injection keeps races deterministic without affecting other threads.
#[cfg(test)]
thread_local! {
    pub(crate) static TMP_FAILURE: std::cell::Cell<Option<&'static str>> =
        const { std::cell::Cell::new(None) };
    pub(crate) static JOURNAL_LIST_DENIED: std::cell::Cell<bool> =
        const { std::cell::Cell::new(false) };
}

// Test-only seam: runs once in the calling thread after the journal is inspected
// and before it is listed, so a test can change the journal at that exact point.
#[cfg(test)]
thread_local! {
    pub(crate) static BEFORE_JOURNAL_LIST: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
fn run_before_journal_list() {
    let hook = BEFORE_JOURNAL_LIST.with(|slot| slot.borrow_mut().take());
    if let Some(hook) = hook {
        hook();
    }
}

fn tmp_metadata(path: &Path, operation: &'static str) -> io::Result<fs::Metadata> {
    #[cfg(test)]
    if operation == "initial" && TMP_FAILURE.with(|failure| failure.get() == Some("missing")) {
        return Err(io::Error::from(io::ErrorKind::NotFound));
    }
    #[cfg(test)]
    if TMP_FAILURE.with(|failure| failure.get() == Some(operation)) {
        return Err(io::Error::other("injected inspection failure"));
    }
    let _ = operation;
    fs::symlink_metadata(path)
}

fn tmp_file_metadata(file: &fs::File, operation: &str) -> io::Result<fs::Metadata> {
    #[cfg(test)]
    if TMP_FAILURE.with(|failure| failure.get() == Some(operation)) {
        return Err(io::Error::other("injected inspection failure"));
    }
    let _ = operation;
    file.metadata()
}

fn tmp_lock(file: &fs::File) -> std::result::Result<(), TryLockError> {
    #[cfg(test)]
    if TMP_FAILURE.with(|failure| failure.get() == Some("lock")) {
        return Err(TryLockError::Error(io::Error::other(
            "injected lock failure",
        )));
    }
    file.try_lock()
}

/// Inspect one owner record and reclaim its workspace stage only when both
/// non-liveness and positive ownership are established (STD-03 R29).
fn reconcile_one_record(
    record_path: &Path,
    target: &TargetIdentity,
    expected_bytes: &[u8],
    expected_sha256: &str,
) -> Result<()> {
    let record_lstat = match fs::symlink_metadata(record_path) {
        Ok(meta) => meta,
        Err(source) if source.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(source) => {
            tracing::warn!(
                path = %record_path.display(),
                error = %source,
                "preserving unreadable stage record"
            );
            return Ok(());
        }
    };
    if !record_lstat.file_type().is_file() {
        tracing::warn!(path = %record_path.display(), "preserving non-regular stage record");
        return Ok(());
    }
    let record_file = match fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(record_path)
    {
        Ok(file) => file,
        Err(source) if source.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(source) => {
            tracing::warn!(
                path = %record_path.display(),
                error = %source,
                "preserving inaccessible stage record"
            );
            return Ok(());
        }
    };
    match record_file.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => return Ok(()),
        Err(TryLockError::Error(source)) => {
            tracing::warn!(
                path = %record_path.display(),
                error = %source,
                "preserving stage record with unknown liveness"
            );
            return Ok(());
        }
    }
    if !same_regular_file(record_path, &record_file) {
        return Ok(());
    }
    let Some(record) = read_stage_record(record_path, &record_file) else {
        return Ok(());
    };
    if record.target_dir != target.dir_text || record.target_name != target.name {
        return Ok(());
    }
    if record.staged_name == target.name
        || !is_valid_stage_name(&record.staged_name)
        || !record_path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .is_some_and(|token| {
                record.staged_name == format!("{STAGE_FILE_PREFIX}{token}{STAGE_FILE_SUFFIX}")
            })
    {
        tracing::warn!(
            path = %record_path.display(),
            staged = %record.staged_name,
            "preserving stage record with invalid stage name"
        );
        return Ok(());
    }
    let staged_path = target.dir.join(&record.staged_name);
    let staged_lstat = match fs::symlink_metadata(&staged_path) {
        Ok(meta) => meta,
        Err(source) if source.kind() == io::ErrorKind::NotFound => {
            remove_if_present(record_path)?;
            return Ok(());
        }
        Err(source) => {
            tracing::warn!(
                path = %staged_path.display(),
                error = %source,
                "preserving unreachable stage file"
            );
            return Ok(());
        }
    };
    if !staged_lstat.file_type().is_file() {
        tracing::warn!(path = %staged_path.display(), "preserving non-regular stage path");
        return Ok(());
    }
    let staged_file = match fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&staged_path)
    {
        Ok(file) => file,
        Err(source) if source.kind() == io::ErrorKind::NotFound => {
            remove_if_present(record_path)?;
            return Ok(());
        }
        Err(source) => {
            tracing::warn!(
                path = %staged_path.display(),
                error = %source,
                "preserving unreadable stage file"
            );
            return Ok(());
        }
    };
    match staged_file.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => return Ok(()),
        Err(TryLockError::Error(source)) => {
            tracing::warn!(
                path = %staged_path.display(),
                error = %source,
                "preserving stage file with unknown liveness"
            );
            return Ok(());
        }
    }
    if !same_regular_file(&staged_path, &staged_file) {
        return Ok(());
    }
    let Ok(staged_meta) = staged_file.metadata() else {
        return Ok(());
    };
    let Some(staged_bytes) = read_open_capped(&staged_file, record.expected_len) else {
        tracing::warn!(
            path = %staged_path.display(),
            "preserving stage file exceeding recorded length or unreadable"
        );
        return Ok(());
    };
    if !stage_is_reclaimable(
        &staged_meta,
        &staged_bytes,
        &record,
        target,
        expected_bytes,
        expected_sha256,
    ) {
        tracing::warn!(path = %staged_path.display(), "preserving ambiguous stage file");
        return Ok(());
    }
    remove_if_present(&staged_path)?;
    remove_if_present(record_path)?;
    drop(staged_file);
    drop(record_file);
    Ok(())
}

/// Decide whether a locked stage file holds only provably recoverable staged
/// template bytes for `record` and `target` (STD-03 R29).
fn stage_is_reclaimable(
    staged_meta: &fs::Metadata,
    staged_bytes: &[u8],
    record: &StageRecord,
    target: &TargetIdentity,
    expected_bytes: &[u8],
    expected_sha256: &str,
) -> bool {
    let matches_full_record = u64::try_from(staged_bytes.len()).ok() == Some(record.expected_len)
        && sha256_hex(staged_bytes) == record.expected_sha256;
    if staged_meta.nlink() == 1 {
        let matches_expected_prefix =
            record.expected_sha256 == expected_sha256 && expected_bytes.starts_with(staged_bytes);
        return staged_bytes.is_empty() || matches_expected_prefix || matches_full_record;
    }
    if !matches_full_record {
        return false;
    }
    let target_path = target.dir.join(&target.name);
    fs::symlink_metadata(&target_path).is_ok_and(|target_meta| {
        target_meta.file_type().is_file()
            && target_meta.dev() == staged_meta.dev()
            && target_meta.ino() == staged_meta.ino()
    })
}

/// Reserve an owner-recorded, lock-backed file in `target.dir` for a staged
/// create. The owner record is locked and published in `journal` before the
/// workspace stage file is created, and the staged name is fixed-length so a
/// target basename at the filesystem component limit can still be staged.
fn open_staged_file(
    target: &TargetIdentity,
    bytes: &[u8],
    mode: u32,
    journal: &Path,
) -> Result<(PathBuf, ActiveStage)> {
    ensure_private_journal_dir(journal)?;
    let expected_sha256 = sha256_hex(bytes);
    let expected_len = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    let mut last_candidate = PathBuf::new();
    for _attempt in 0..32 {
        let sequence = NEXT_STAGED_FILE.fetch_add(1, Ordering::Relaxed);
        let token = stage_token(&target.dir_text, &target.name, sequence);
        let staged_name = format!("{STAGE_FILE_PREFIX}{token}{STAGE_FILE_SUFFIX}");
        let staged = target.dir.join(&staged_name);
        if staged_name == target.name {
            last_candidate = staged;
            continue;
        }
        let tmp_record = journal.join(format!("{STAGE_RECORD_TMP_PREFIX}{token}"));
        let record_path = journal.join(format!("{token}{STAGE_RECORD_SUFFIX}"));

        let record_file = match fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp_record)
        {
            Ok(file) => file,
            Err(source) if source.kind() == io::ErrorKind::AlreadyExists => {
                last_candidate = tmp_record;
                continue;
            }
            Err(source) if source.kind() == io::ErrorKind::NotFound => {
                // A concurrent finished attempt may have pruned the empty journal dir.
                ensure_private_journal_dir(journal)?;
                last_candidate = tmp_record;
                continue;
            }
            Err(source) => return Err(io_error("create", &tmp_record, source)),
        };
        if let Err(source) = record_file.try_lock() {
            let _ = fs::remove_file(&tmp_record);
            return Err(io_error("lock", &tmp_record, lock_error_to_io(source)));
        }

        let mut cleanup = RecordPathCleanup {
            tmp_path: Some(tmp_record.clone()),
            record_path: None,
            _lock: &record_file,
        };
        let record = StageRecord {
            schema: STAGE_RECORD_SCHEMA,
            target_dir: target.dir_text.clone(),
            target_name: target.name.clone(),
            staged_name,
            expected_sha256: expected_sha256.clone(),
            expected_len,
        };
        let encoded = serde_json::to_vec(&record).map_err(|source| Error::Encode {
            what: "template stage record",
            source,
        })?;
        (&record_file)
            .write_all(&encoded)
            .and_then(|()| record_file.sync_all())
            .map_err(|source| io_error("write", &tmp_record, source))?;

        match fs::hard_link(&tmp_record, &record_path) {
            Ok(()) => {
                fs::remove_file(&tmp_record)
                    .map_err(|source| io_error("remove", &tmp_record, source))?;
                cleanup.set_committed(record_path.clone());
            }
            Err(source) if source.kind() == io::ErrorKind::AlreadyExists => {
                last_candidate = record_path;
                continue;
            }
            Err(source) => return Err(io_error("link", &record_path, source)),
        }
        sync_dir_best_effort(journal);

        match fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .mode(mode)
            .open(&staged)
        {
            Ok(staged_file) => {
                if let Err(source) = staged_file.try_lock() {
                    let _ = fs::remove_file(&staged);
                    return Err(io_error("lock", &staged, lock_error_to_io(source)));
                }
                cleanup.disarm();
                drop(cleanup);
                let active = ActiveStage {
                    staged_path: Some(staged.clone()),
                    record_path: Some(record_path),
                    staged_file,
                    _record_file: record_file,
                };
                return Ok((staged, active));
            }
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

/// Ensure `journal` exists as an owner-only directory (STD-05 R8, R9).
fn ensure_private_journal_dir(journal: &Path) -> Result<()> {
    match inspect(journal)? {
        Entry::Missing => {
            super::make_private_dir(journal)?;
            cw_fs::inspect_dir(journal)?;
            Ok(())
        }
        Entry::Dir => {
            cw_fs::inspect_dir(journal)?;
            Ok(())
        }
        found @ (Entry::File { .. } | Entry::Link { .. } | Entry::Other) => {
            Err(occupied(journal, &found))
        }
    }
}

/// Generate a fixed-length hex token for one staging attempt.
fn stage_token(target_dir: &str, target_name: &str, sequence: u64) -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos());
    let mut hasher = Sha256::new();
    hasher.update(std::process::id().to_le_bytes());
    hasher.update(sequence.to_le_bytes());
    hasher.update(nanos.to_le_bytes());
    hasher.update(target_dir.as_bytes());
    hasher.update([0]);
    hasher.update(target_name.as_bytes());
    let digest: [u8; 32] = hasher.finalize().into();
    hex_encode(&digest[..16])
}

/// Compute lowercase hex SHA-256 of `bytes`.
fn sha256_hex(bytes: &[u8]) -> String {
    let digest: [u8; 32] = Sha256::digest(bytes).into();
    hex_encode(&digest)
}

/// Encode `bytes` as lowercase ASCII hex.
fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(char::from(HEX[usize::from(*byte >> 4)]));
        out.push(char::from(HEX[usize::from(*byte & 0x0f)]));
    }
    out
}

/// Verify that `path` is still a regular file referring to the same inode as
/// the open handle `file`, without following symlinks.
fn same_regular_file(path: &Path, file: &fs::File) -> bool {
    let Ok(path_meta) = fs::symlink_metadata(path) else {
        return false;
    };
    if !path_meta.file_type().is_file() {
        return false;
    }
    let Ok(file_meta) = file.metadata() else {
        return false;
    };
    path_meta.dev() == file_meta.dev() && path_meta.ino() == file_meta.ino()
}

/// Parse a locked owner record; returns `None` when unreadable, oversized,
/// corrupt or for an unknown schema version.
fn read_stage_record(record_path: &Path, record_file: &fs::File) -> Option<StageRecord> {
    let Some(bytes) = read_open_capped(record_file, STAGE_RECORD_LIMIT) else {
        tracing::warn!(
            path = %record_path.display(),
            "preserving unreadable or oversized stage record"
        );
        return None;
    };
    match serde_json::from_slice::<StageRecord>(&bytes) {
        Ok(record) if record.schema == STAGE_RECORD_SCHEMA => Some(record),
        Ok(record) => {
            tracing::warn!(
                path = %record_path.display(),
                schema = record.schema,
                "preserving stage record with unsupported schema"
            );
            None
        }
        Err(source) => {
            tracing::warn!(
                path = %record_path.display(),
                error = %source,
                "preserving corrupt stage record"
            );
            None
        }
    }
}

/// Read at most `limit` bytes from an open file handle starting at offset 0.
fn read_open_capped(file: &fs::File, limit: u64) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    file.take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .ok()?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > limit {
        return None;
    }
    Some(bytes)
}

/// Confirm `name` is a single safe stage filename in the target directory.
fn is_valid_stage_name(name: &str) -> bool {
    let Some(token) = name
        .strip_prefix(STAGE_FILE_PREFIX)
        .and_then(|rest| rest.strip_suffix(STAGE_FILE_SUFFIX))
    else {
        return false;
    };
    !token.is_empty()
        && token.bytes().all(|byte| byte.is_ascii_hexdigit())
        && matches!(
            Path::new(name).components().collect::<Vec<_>>().as_slice(),
            [Component::Normal(_)]
        )
}

/// Remove `path`, treating an already-missing path as done.
fn remove_if_present(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(source) if source.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(source) => Err(io_error("remove", path, source)),
    }
}

/// Flush a directory's metadata on a best-effort basis after publishing a record.
fn sync_dir_best_effort(dir: &Path) {
    if let Ok(handle) = fs::File::open(dir) {
        let _ = handle.sync_all();
    }
}

/// Convert `TryLockError` into an `io::Error`.
fn lock_error_to_io(err: TryLockError) -> io::Error {
    match err {
        TryLockError::WouldBlock => io::Error::new(
            io::ErrorKind::WouldBlock,
            "stage lock is held by another process",
        ),
        TryLockError::Error(source) => source,
    }
}

/// Write and secure the already-open staged template file.
fn write_staged_file(file: &mut fs::File, path: &Path, bytes: &[u8], mode: u32) -> Result<()> {
    file.write_all(bytes)
        .and_then(|()| file.sync_all())
        .map_err(|source| io_error("write", path, source))?;
    // The process umask may have cleared bits the mode asked for.
    file.set_permissions(fs::Permissions::from_mode(mode))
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
