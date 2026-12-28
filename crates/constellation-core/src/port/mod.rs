//! Declares what the apps need from outside the registry; imports no sibling modules.
//!
//! The ports (STD-02 R42): what the apps need from the machine, declared by
//! the core that calls them and implemented at its edge. The registry is the
//! project's own storage and stays the concrete `Store`; everything else an
//! app touches goes through one of these traits, so its rules run against
//! fakes in a test (`crate::fake`).
//!
//! - [`FileTree`]: the files the CLI manages beside the registry, links and
//!   unpacked tools included, and the programs on a search path;
//! - [`Runner`]: another program, run to its end under a deadline;
//! - [`Verifier`]: the check of a release checksum list's signature;
//! - [`Entropy`]: random bits for a new id;
//! - [`Repository`]: questions to Git about a repository and a
//!   fetch of data read back from the objects.
//!
//! `local` implements each over the store's file tree and the system crate.

mod local;

use constellation_store::contract::{Digest, Tool};
use constellation_store::digest::TreeDigest;
use constellation_store::tree::{Change, Entry, Program, TreeFile, Walk};
use constellation_system::{Call, Reply, StoredFile};
use std::fmt::Debug;
use std::path::{Path, PathBuf};
use time::Date;

pub use local::{LocalEntropy, LocalRepository, LocalRunner, LocalTree, LocalVerifier};

/// The files the CLI manages outside the registry. Every method is the
/// store's `tree` function of the same name; see there for its contract.
pub trait FileTree: Debug + Send + Sync {
    /// What is at `path`, without following a link.
    ///
    /// # Errors
    ///
    /// `io_error`.
    fn entry(&self, path: &Path) -> Result<Entry, cw_base::Error>;

    /// Make the directory `path` and its missing parents.
    ///
    /// # Errors
    ///
    /// `path_occupied`, `io_error`.
    fn ensure_dir(&self, path: &Path) -> Result<Change, cw_base::Error>;

    /// The bytes of the file at `path`, at most `limit`, or `None`.
    ///
    /// # Errors
    ///
    /// The store's file refusals; `path_occupied`.
    fn read_file(&self, path: &Path, limit: u64) -> Result<Option<Vec<u8>>, cw_base::Error>;

    /// Make the file at `path` hold `bytes`.
    ///
    /// # Errors
    ///
    /// `path_occupied`; the store's file errors.
    fn write_file(&self, path: &Path, bytes: &[u8]) -> Result<Change, cw_base::Error>;

    /// Write `bytes` to `path` only when nothing is there.
    ///
    /// # Errors
    ///
    /// `path_occupied`; the store's file errors.
    fn create_file(&self, path: &Path, bytes: &[u8]) -> Result<Change, cw_base::Error>;

    /// Make a link at `link` to `target` when nothing is there.
    ///
    /// # Errors
    ///
    /// `io_error`.
    fn link(&self, link: &Path, target: &Path) -> Result<Change, cw_base::Error>;

    /// Point the link at `link` to `target` atomically.
    ///
    /// # Errors
    ///
    /// `path_occupied`, `io_error`.
    fn swap_link(&self, link: &Path, target: &Path) -> Result<Change, cw_base::Error>;

    /// Remove the link at `link`.
    ///
    /// # Errors
    ///
    /// `path_occupied`, `io_error`.
    fn remove_link(&self, link: &Path) -> Result<Change, cw_base::Error>;

    /// Remove the directory `dir` and everything in it.
    ///
    /// # Errors
    ///
    /// `path_occupied`, `io_error`.
    fn remove_tree(&self, dir: &Path) -> Result<Change, cw_base::Error>;

    /// Remove a directory only if empty.
    ///
    /// # Errors
    ///
    /// Returns an I/O error when the directory cannot be removed.
    fn prune_empty(&self, dir: &Path) -> Result<(), cw_base::Error>;

    /// The names in `dir`, sorted; empty when it is missing.
    ///
    /// # Errors
    ///
    /// `path_occupied`, `io_error`.
    fn list(&self, dir: &Path) -> Result<Vec<String>, cw_base::Error>;

    /// Unpack the gzip tar `archive` into `dest`, which must not exist.
    ///
    /// # Errors
    ///
    /// `archive_refused`, `archive_unreadable`, `archive_too_large`,
    /// `path_occupied`, `io_error`.
    fn unpack(&self, archive: &[u8], dest: &Path) -> Result<Change, cw_base::Error>;

    /// The SHA-256 digest of the regular file at `path`.
    ///
    /// # Errors
    ///
    /// `path_occupied`, `io_error`.
    fn file_digest(&self, path: &Path) -> Result<Digest, cw_base::Error>;

    /// The digest of the tree under `root`, as the store's `digest` module
    /// defines it, leaving out the top-level names in `exclude` (a
    /// template passes `digest::TOOL_OWNED`).
    ///
    /// # Errors
    ///
    /// `path_not_utf8`, `path_occupied`, `io_error`.
    fn tree_digest(&self, root: &Path, exclude: &[&str]) -> Result<TreeDigest, cw_base::Error>;

    /// Every program named `name` in `dirs`, in order.
    fn programs(&self, dirs: &[PathBuf], name: &str) -> Vec<Program>;

    /// Write `files` under `dest`, which must not exist.
    ///
    /// # Errors
    ///
    /// `tree_entry_refused`, `path_occupied`, `io_error`.
    fn materialize(&self, dest: &Path, files: &[TreeFile]) -> Result<Change, cw_base::Error>;

    /// Rename the fully written directory `staged` to `dest`, which must
    /// not exist.
    ///
    /// # Errors
    ///
    /// `path_occupied`, `io_error`.
    fn publish_dir(&self, staged: &Path, dest: &Path) -> Result<Change, cw_base::Error>;

    /// Every entry under `root`, leaving out the top-level names in
    /// `exclude`, which the result lists.
    ///
    /// # Errors
    ///
    /// `path_not_utf8`, `path_occupied`, `io_error`.
    fn walk(&self, root: &Path, exclude: &[&str]) -> Result<Walk, cw_base::Error>;

    /// The bytes of a workspace's or template's file at `path`, at most
    /// `limit`, or `None`. A link is not followed.
    ///
    /// # Errors
    ///
    /// `path_occupied`, `file_too_large`, `io_error`.
    fn read_shared(&self, path: &Path, limit: u64) -> Result<Option<Vec<u8>>, cw_base::Error>;

    /// Make a workspace's file at `path` hold `bytes`, `0644`.
    ///
    /// # Errors
    ///
    /// `path_occupied`, `io_error`.
    fn write_shared(&self, path: &Path, bytes: &[u8]) -> Result<Change, cw_base::Error>;

    /// Write a workspace's file at `path` only when nothing is there,
    /// recording stage ownership in `journal` so interrupted writes recover
    /// safely on retry.
    ///
    /// # Errors
    ///
    /// `io_error`, `path_occupied`, `path_not_utf8`, or a store permission
    /// error on `journal`.
    fn create_shared(
        &self,
        path: &Path,
        bytes: &[u8],
        executable: bool,
        journal: &Path,
    ) -> Result<Change, cw_base::Error>;

    /// Make a workspace's directory `path` and its missing parents, `0755`.
    ///
    /// # Errors
    ///
    /// `path_occupied`, `io_error`.
    fn ensure_shared_dir(&self, path: &Path) -> Result<Change, cw_base::Error>;

    /// Make a link in a workspace when nothing is at `link`.
    ///
    /// # Errors
    ///
    /// `io_error`.
    fn link_shared(&self, link: &Path, target: &Path) -> Result<Change, cw_base::Error>;

    /// Remove the regular file at `path`.
    ///
    /// # Errors
    ///
    /// `path_occupied`, `io_error`.
    fn remove_file(&self, path: &Path) -> Result<Change, cw_base::Error>;

    /// `path` with every link resolved, or `None` when nothing is there.
    ///
    /// # Errors
    ///
    /// `io_error`.
    fn canonical(&self, path: &Path) -> Result<Option<PathBuf>, cw_base::Error>;

    /// Copy the tree under `from` to `dest` as a read-only snapshot,
    /// leaving out the top-level names in `exclude`.
    ///
    /// # Errors
    ///
    /// `path_not_utf8`, `path_occupied`, `io_error`.
    fn store_snapshot(
        &self,
        from: &Path,
        dest: &Path,
        exclude: &[&str],
    ) -> Result<Change, cw_base::Error>;
}

/// Another program, run to its end.
pub trait Runner: Debug + Send + Sync {
    /// Run `call`. A non-zero exit is an answer in the [`Reply`].
    ///
    /// # Errors
    ///
    /// The system crate's codes: `program_missing`, `program_timed_out` and
    /// the rest.
    fn run(&self, call: &Call) -> Result<Reply, cw_base::Error>;
}

/// The check of a release checksum list's signature.
pub trait Verifier: Debug + Send + Sync {
    /// The id of the release key of `tool` whose signature over `list`
    /// verifies on `today`. `list_name` names the list in a refusal.
    ///
    /// # Errors
    ///
    /// `signature_invalid`, `signature_key_untrusted`.
    fn verify(
        &self,
        tool: Tool,
        list_name: &str,
        list: &[u8],
        signature: &[u8],
        today: Date,
    ) -> Result<String, cw_base::Error>;
}

/// Random bits.
pub trait Entropy: Debug + Send + Sync {
    /// Ten random bytes: the random part of a new workspace id.
    ///
    /// # Errors
    ///
    /// `entropy_unavailable`.
    fn random_80(&self) -> Result<[u8; 10], cw_base::Error>;
}

/// Questions to Git about a repository and reads from fetched objects.
pub trait Repository: Debug + Send + Sync {
    /// The commit `HEAD` names in `repo`, or `None` before the first commit.
    ///
    /// # Errors
    ///
    /// `git_failed`.
    fn head(&self, repo: &Path) -> Result<Option<String>, cw_base::Error>;

    /// The branch checked out in `repo`, or `None` when detached.
    ///
    /// # Errors
    ///
    /// `git_failed`.
    fn branch(&self, repo: &Path) -> Result<Option<String>, cw_base::Error>;

    /// The address of `repo`'s `origin` remote, or `None`.
    ///
    /// # Errors
    ///
    /// `git_failed`.
    fn origin_url(&self, repo: &Path) -> Result<Option<String>, cw_base::Error>;

    /// Fetch `reference` (a branch, tag or full commit; the default branch
    /// when `None`) from `url` into the bare object store at `store`, made
    /// when missing, and return the commit fetched. Data only: nothing is
    /// checked out and no hook or submodule runs.
    ///
    /// # Errors
    ///
    /// `git_failed`.
    fn fetch(
        &self,
        store: &Path,
        url: &str,
        reference: Option<&str>,
    ) -> Result<String, cw_base::Error>;

    /// Every file under `dir` at `commit` in the object store `store`, each
    /// at most `limit` bytes, read from the objects.
    ///
    /// # Errors
    ///
    /// `git_failed`.
    fn files(
        &self,
        store: &Path,
        commit: &str,
        dir: &str,
        limit: u64,
    ) -> Result<Vec<StoredFile>, cw_base::Error>;

    /// The regular file at `path` at `commit` in the object store `store`,
    /// at most `limit` bytes, or `None`.
    ///
    /// # Errors
    ///
    /// `git_failed`.
    fn file(
        &self,
        store: &Path,
        commit: &str,
        path: &str,
        limit: u64,
    ) -> Result<Option<Vec<u8>>, cw_base::Error>;

    /// Make the existing directory `repo` a new repository on `branch`.
    ///
    /// # Errors
    ///
    /// `git_failed`.
    fn init(&self, repo: &Path, branch: &str) -> Result<(), cw_base::Error>;
}
