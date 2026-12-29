//! Defines store errors and bad-record reports; imports contract.
//!
//! The store's one error type, and the bad-record report a read carries.
//!
//! Callers branch on the variant (or on [`Error::code`]), never on the message
//! (STD-02 R10). `Display` carries only this layer's sentence; the underlying
//! cause stays on [`std::error::Error::source`], so a surface can print the
//! whole chain once without repeating it. The one translator into the
//! workspace's error type is the `From` impl at the end of this file
//! (STD-02 R12).

use cw_base::Kind;
use std::fmt;
use std::path::PathBuf;

/// Where a bad record sits in the database, identified by its row's key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RecordLocator {
    /// The row's key, as text: a tool's name, for a row keyed on it.
    Key(String),
}

impl fmt::Display for RecordLocator {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Key(key) => write!(f, "'{key}'"),
        }
    }
}

/// Why a stored record failed validation.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum BadRecordReason {
    /// A field held a value that does not decode or parse: invalid UTF-8
    /// bytes, a timestamp that is not RFC 3339, or tags that are not a JSON
    /// array of strings.
    #[error("invalid field '{field}': {detail}")]
    InvalidField {
        /// The offending field name.
        field: &'static str,
        /// What was wrong with its value.
        detail: String,
    },
}

/// One invalid record isolated while loading a store (STD-02 R32).
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("bad record at {locator} in {}: {reason}", path.display())]
pub struct BadRecord {
    /// The database holding the record.
    pub path: PathBuf,
    /// The record the row holds, identified by its key.
    pub locator: RecordLocator,
    /// Why the record was rejected.
    pub reason: BadRecordReason,
}

impl BadRecord {
    /// This record as the store's refusal (`store_bad_record`), in the
    /// workspace's error type: what an app returns when a command would
    /// read or rewrite it.
    #[must_use]
    pub fn refusal(&self) -> cw_base::Error {
        Error::BadRecord(self.clone()).into()
    }
}

/// Everything a [`crate::Store`] operation can fail with. Failures of an
/// app's own rules (an unknown id, an exhausted id space) are the app's
/// errors in `constellation-core`, not variants here.
///
/// It never leaves the crate as itself: every public operation returns
/// `cw_base::Error`, translated by the `From` impl below, and a caller that
/// needs a variant gets it back with `downcast_ref::<Error>()`.
/// `#[non_exhaustive]`, so adding a variant is not a breaking change.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// A file operation on the data directory or the database's own files
    /// failed or was refused. The kit's error carries a
    /// kind and no code: the store names the code ([`Error::code`]).
    #[error(transparent)]
    Fs(#[from] cw_fs::Error),
    /// Opening, migrating, reading or writing the database failed or
    /// was refused. The kit's error carries a kind and no code: the store
    /// names the code ([`Error::code`]).
    #[error(transparent)]
    Sqlite(#[from] cw_sqlite::Error),
    /// Serializing a record's field failed before anything was written.
    #[error("cannot encode {what}")]
    Encode {
        /// What was being serialized.
        what: &'static str,
        /// What the serializer rejected.
        #[source]
        source: serde_json::Error,
    },
    /// One or more records in the store failed validation.
    #[error(transparent)]
    BadRecord(#[from] BadRecord),
    /// A file operation on the file tree failed.
    #[error("cannot {action} {}", path.display())]
    Io {
        /// What was being done: `create`, `read`, `link`, `rename`.
        action: &'static str,
        /// The path it was done to.
        path: PathBuf,
        /// What the operating system said.
        #[source]
        source: std::io::Error,
    },
    /// Something other than what a step expects is at a path, and the step
    /// refuses to replace it.
    #[error("{} holds {found}; it was left alone", path.display())]
    Occupied {
        /// The path.
        path: PathBuf,
        /// What is there: `a file`, `a directory`, `a link`.
        found: &'static str,
    },
    /// A name or link target under a walked tree is not UTF-8.
    #[error("{} has a name that is not UTF-8", path.display())]
    NotUtf8 {
        /// The entry.
        path: PathBuf,
    },
    /// An archive holds an entry whose name becomes empty after
    /// normalization (such as `.`, even as a directory), that would leave
    /// its directory, or that is not a regular file or directory. The
    /// destination stays absent; its `.partial` sibling is removed on a
    /// best-effort basis.
    #[error("archive entry '{entry}' {reason}")]
    ArchiveRefused {
        /// The entry's path as the archive names it.
        entry: String,
        /// Why it was refused.
        reason: &'static str,
    },
    /// A tree to write names a path that is not a plain relative path under
    /// its root. Nothing of it was written.
    #[error("tree entry '{entry}' {reason}")]
    TreeRefused {
        /// The entry's path as given.
        entry: String,
        /// Why it was refused.
        reason: &'static str,
    },
    /// An archive unpacks to more than the limit. The destination stays absent;
    /// its `.partial` sibling is removed on a best-effort basis.
    #[error("the archive unpacks to more than {limit} bytes")]
    ArchiveTooLarge {
        /// The limit in bytes.
        limit: u64,
    },
    /// The bytes are not a gzip-compressed tar archive.
    #[error("the archive cannot be read")]
    ArchiveUnreadable {
        /// What the reader said.
        #[source]
        source: std::io::Error,
    },
    /// `config.toml` does not hold the expected shape.
    #[error("{} is not valid: {detail}", path.display())]
    Config {
        /// The file.
        path: PathBuf,
        /// What the parser said.
        detail: String,
    },
    /// A `receipt.json` does not hold a receipt.
    #[error("{} is not a receipt", path.display())]
    Receipt {
        /// The file.
        path: PathBuf,
        /// What the parser said.
        #[source]
        source: serde_json::Error,
    },
    /// `orbit workspace list --json` printed something else.
    #[error("orbit workspace list --json printed something that is not its workspace list")]
    OrbitOutput {
        /// What the parser said.
        #[source]
        source: serde_json::Error,
    },
    /// A file is larger than its reader accepts.
    #[error("{} is larger than {limit} bytes", path.display())]
    FileTooLarge {
        /// The file.
        path: PathBuf,
        /// The most bytes accepted.
        limit: u64,
    },
    /// A `constellation.toml` is not a workspace manifest.
    #[error("{} is not a valid workspace manifest: {detail}", path.display())]
    Manifest {
        /// The file.
        path: PathBuf,
        /// What the parser said.
        detail: String,
    },
    /// A `constellation-template.toml` is not a template manifest.
    #[error("{} is not a valid template manifest: {detail}", path.display())]
    TemplateManifest {
        /// The file.
        path: PathBuf,
        /// What the parser said.
        detail: String,
    },
    /// The record beside a template snapshot cannot be read.
    #[error("{} is not a valid snapshot record: {detail}", path.display())]
    SnapshotRecord {
        /// The file.
        path: PathBuf,
        /// What the parser said.
        detail: String,
    },
    /// A record could not be written as TOML.
    #[error("cannot encode {what}: {detail}")]
    Toml {
        /// What was being written.
        what: &'static str,
        /// What the encoder said.
        detail: String,
    },
    /// A record's timestamp could not be formatted as RFC 3339 before
    /// anything was written.
    #[error("cannot format a record's timestamp as RFC 3339")]
    Timestamp {
        /// What the formatter rejected.
        #[source]
        source: time::error::Format,
    },
}

impl Error {
    /// A stable `snake_case` code for this failure, for machine output
    /// (STD-01 R19). Adding a code is fine; changing one is a breaking change.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            // The kit's file failures get the store's codes here.
            Self::Fs(source) | Self::Sqlite(cw_sqlite::Error::File(source)) => fs_code(source),
            // The kit's database failures get the store's codes here.
            Self::Sqlite(cw_sqlite::Error::Missing { .. }) => "store_missing",
            Self::Sqlite(cw_sqlite::Error::WalUnavailable { .. }) => "store_wal_unavailable",
            Self::Sqlite(cw_sqlite::Error::Locked { .. }) => "store_locked",
            Self::Sqlite(cw_sqlite::Error::Corrupt { .. }) => "store_corrupt",
            Self::Sqlite(cw_sqlite::Error::CheckFailed { .. }) => "store_check_failed",
            Self::Sqlite(cw_sqlite::Error::Incompatible { .. }) => "store_too_new",
            Self::Sqlite(cw_sqlite::Error::Unsettled { .. }) => "store_unsettled",
            Self::Sqlite(
                cw_sqlite::Error::NotWal { .. } | cw_sqlite::Error::RollbackJournal { .. },
            ) => "store_not_wal",
            Self::Sqlite(cw_sqlite::Error::ReadOnly { .. }) => "store_read_only",
            Self::Sqlite(cw_sqlite::Error::TransactionEnded { .. }) => "store_transaction_ended",
            Self::Sqlite(cw_sqlite::Error::Migration { .. }) => "store_migration_failed",
            Self::Sqlite(cw_sqlite::Error::Sqlite { .. }) => "store_sqlite_error",
            Self::Encode { .. } | Self::Timestamp { .. } => "encode_error",
            Self::BadRecord(_) => "store_bad_record",
            Self::Io { .. } => "io_error",
            Self::Occupied { .. } => "path_occupied",
            Self::NotUtf8 { .. } => "path_not_utf8",
            Self::ArchiveRefused { .. } => "archive_refused",
            Self::ArchiveTooLarge { .. } => "archive_too_large",
            Self::TreeRefused { .. } => "tree_entry_refused",
            Self::ArchiveUnreadable { .. } => "archive_unreadable",
            Self::Config { .. } => "config_invalid",
            Self::Receipt { .. } => "receipt_invalid",
            Self::OrbitOutput { .. } => "orbit_output_invalid",
            Self::FileTooLarge { .. } => "file_too_large",
            Self::Manifest { .. } => "manifest_invalid",
            Self::TemplateManifest { .. } => "template_manifest_invalid",
            Self::SnapshotRecord { .. } => "snapshot_record_invalid",
            Self::Toml { .. } => "encode_error",
        }
    }

    /// How this failure is classified, for the workspace's error type.
    /// Exhaustive, so a new variant decides (STD-02 R27).
    #[must_use]
    pub fn kind(&self) -> Kind {
        match self {
            Self::Fs(source) => source.kind(),
            Self::Sqlite(source) => source.kind(),
            Self::Encode { .. } | Self::Timestamp { .. } | Self::Toml { .. } => Kind::Internal,
            Self::Manifest { .. } | Self::TemplateManifest { .. } | Self::SnapshotRecord { .. } => {
                Kind::Corrupt
            }
            Self::BadRecord(_) | Self::Receipt { .. } | Self::OrbitOutput { .. } => Kind::Corrupt,
            Self::Io { .. } => Kind::Io,
            Self::Occupied { .. }
            | Self::NotUtf8 { .. }
            | Self::ArchiveRefused { .. }
            | Self::ArchiveTooLarge { .. }
            | Self::TreeRefused { .. }
            | Self::FileTooLarge { .. } => Kind::Refused,
            Self::ArchiveUnreadable { .. } => Kind::Corrupt,
            Self::Config { .. } => Kind::Config,
        }
    }
}

/// The store's one translator into the workspace's error type, the kit's
/// `cw_base::Error` (STD-02 R12).
impl From<Error> for cw_base::Error {
    fn from(err: Error) -> Self {
        Self::new(err.kind(), err.code(), err)
    }
}

/// `Result` with this crate's [`Error`].
pub(crate) type Result<T, E = Error> = std::result::Result<T, E>;

/// The store's code for each of the kit's file errors, met on the data
/// directory or the database's own files.
fn fs_code(source: &cw_fs::Error) -> &'static str {
    match source {
        cw_fs::Error::Io { .. } => "io_error",
        cw_fs::Error::Locked { .. } => "store_locked",
        cw_fs::Error::Symlink { .. } => "store_symlink",
        cw_fs::Error::ForeignOwner { .. } => "store_foreign_owner",
        cw_fs::Error::Permissions { .. } => "store_permissions",
        cw_fs::Error::NotRegular { .. } => "store_not_regular",
        cw_fs::Error::TooLarge { .. } => "store_too_large",
        cw_fs::Error::Reentrant { .. } => "store_lock_reentrant",
    }
}
