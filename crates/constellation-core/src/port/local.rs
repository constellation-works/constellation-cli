//! The ports over the store's file tree and the system crate: what a real
//! invocation runs against.

use constellation_store::contract::{Digest, Tool};
use constellation_store::digest::{self, TreeDigest};
use constellation_store::tree::{self, Change, Entry, Program, TreeFile, Walk};
use constellation_system::release::ReleaseKeys;
use constellation_system::{Call, Git, Programs, Reply, StoredFile, entropy};
use std::path::{Path, PathBuf};
use time::Date;

use super::{Entropy, FileTree, Repository, Runner, Verifier};

/// The home directory's real files, through the store's `tree`.
#[derive(Clone, Copy, Debug, Default)]
pub struct LocalTree;

impl FileTree for LocalTree {
    fn entry(&self, path: &Path) -> Result<Entry, cw_base::Error> {
        tree::entry(path)
    }

    fn ensure_dir(&self, path: &Path) -> Result<Change, cw_base::Error> {
        tree::ensure_dir(path)
    }

    fn read_file(&self, path: &Path, limit: u64) -> Result<Option<Vec<u8>>, cw_base::Error> {
        tree::read_file(path, limit)
    }

    fn write_file(&self, path: &Path, bytes: &[u8]) -> Result<Change, cw_base::Error> {
        tree::write_file(path, bytes)
    }

    fn create_file(&self, path: &Path, bytes: &[u8]) -> Result<Change, cw_base::Error> {
        tree::create_file(path, bytes)
    }

    fn link(&self, link: &Path, target: &Path) -> Result<Change, cw_base::Error> {
        tree::link(link, target)
    }

    fn swap_link(&self, link: &Path, target: &Path) -> Result<Change, cw_base::Error> {
        tree::swap_link(link, target)
    }

    fn remove_link(&self, link: &Path) -> Result<Change, cw_base::Error> {
        tree::remove_link(link)
    }

    fn remove_tree(&self, dir: &Path) -> Result<Change, cw_base::Error> {
        tree::remove_tree(dir)
    }

    /// Remove a directory only if empty.
    ///
    /// # Errors
    ///
    /// Returns an I/O error when the directory cannot be removed.
    fn prune_empty(&self, dir: &Path) -> Result<(), cw_base::Error> {
        tree::prune_empty(dir)
    }

    fn list(&self, dir: &Path) -> Result<Vec<String>, cw_base::Error> {
        tree::list(dir)
    }

    fn unpack(&self, archive: &[u8], dest: &Path) -> Result<Change, cw_base::Error> {
        tree::unpack(archive, dest)
    }

    fn publish_dir(&self, staged: &Path, dest: &Path) -> Result<Change, cw_base::Error> {
        tree::publish_dir(staged, dest)
    }

    fn file_digest(&self, path: &Path) -> Result<Digest, cw_base::Error> {
        tree::file_digest(path)
    }

    fn tree_digest(&self, root: &Path, exclude: &[&str]) -> Result<TreeDigest, cw_base::Error> {
        digest::tree(root, exclude)
    }

    fn programs(&self, dirs: &[PathBuf], name: &str) -> Vec<Program> {
        tree::programs(dirs, name.as_ref())
    }

    fn materialize(&self, dest: &Path, files: &[TreeFile]) -> Result<Change, cw_base::Error> {
        tree::materialize(dest, files)
    }

    fn walk(&self, root: &Path, exclude: &[&str]) -> Result<Walk, cw_base::Error> {
        tree::walk(root, exclude)
    }

    fn read_shared(&self, path: &Path, limit: u64) -> Result<Option<Vec<u8>>, cw_base::Error> {
        tree::read_shared(path, limit)
    }

    fn write_shared(&self, path: &Path, bytes: &[u8]) -> Result<Change, cw_base::Error> {
        tree::write_shared(path, bytes)
    }

    fn create_shared(
        &self,
        path: &Path,
        bytes: &[u8],
        executable: bool,
        journal: &Path,
    ) -> Result<Change, cw_base::Error> {
        tree::create_shared(path, bytes, executable, journal)
    }

    fn ensure_shared_dir(&self, path: &Path) -> Result<Change, cw_base::Error> {
        tree::ensure_shared_dir(path)
    }

    fn link_shared(&self, link: &Path, target: &Path) -> Result<Change, cw_base::Error> {
        tree::link_shared(link, target)
    }

    fn remove_file(&self, path: &Path) -> Result<Change, cw_base::Error> {
        tree::remove_file(path)
    }

    fn canonical(&self, path: &Path) -> Result<Option<PathBuf>, cw_base::Error> {
        tree::canonical(path)
    }

    fn store_snapshot(
        &self,
        from: &Path,
        dest: &Path,
        exclude: &[&str],
    ) -> Result<Change, cw_base::Error> {
        tree::store_snapshot(from, dest, exclude)
    }
}

/// Real children, through the system crate.
#[derive(Clone, Debug, Default)]
pub struct LocalRunner(pub Programs);

impl Runner for LocalRunner {
    fn run(&self, call: &Call) -> Result<Reply, cw_base::Error> {
        self.0.run(call)
    }
}

/// The release keys compiled into this program.
#[derive(Clone, Copy, Debug, Default)]
pub struct LocalVerifier;

impl Verifier for LocalVerifier {
    fn verify(
        &self,
        tool: Tool,
        list_name: &str,
        list: &[u8],
        signature: &[u8],
        today: Date,
    ) -> Result<String, cw_base::Error> {
        let keys = match tool {
            Tool::Orbit => ReleaseKeys::orbit(),
            Tool::Canon => ReleaseKeys::canon(),
            Tool::Scribe => ReleaseKeys::scribe(),
            Tool::Formation => ReleaseKeys::formation(),
        };
        keys.verify(list_name, list, signature, today)
            .map(str::to_owned)
    }
}

/// The operating system's random bits.
#[derive(Clone, Copy, Debug, Default)]
pub struct LocalEntropy;

impl Entropy for LocalEntropy {
    fn random_80(&self) -> Result<[u8; 10], cw_base::Error> {
        entropy::random_80()
    }
}

/// Real Git, through the system crate.
#[derive(Clone, Debug, Default)]
pub struct LocalRepository(pub Git);

impl Repository for LocalRepository {
    fn head(&self, repo: &Path) -> Result<Option<String>, cw_base::Error> {
        self.0.head(repo)
    }

    fn branch(&self, repo: &Path) -> Result<Option<String>, cw_base::Error> {
        self.0.branch(repo)
    }

    fn origin_url(&self, repo: &Path) -> Result<Option<String>, cw_base::Error> {
        self.0.origin_url(repo)
    }

    fn fetch(
        &self,
        store: &Path,
        url: &str,
        reference: Option<&str>,
    ) -> Result<String, cw_base::Error> {
        self.0.fetch(store, url, reference)
    }

    fn files(
        &self,
        store: &Path,
        commit: &str,
        dir: &str,
        limit: u64,
    ) -> Result<Vec<StoredFile>, cw_base::Error> {
        self.0.files(store, commit, dir, limit)
    }

    fn file(
        &self,
        store: &Path,
        commit: &str,
        path: &str,
        limit: u64,
    ) -> Result<Option<Vec<u8>>, cw_base::Error> {
        self.0.file(store, commit, path, limit)
    }

    fn init(&self, repo: &Path, branch: &str) -> Result<(), cw_base::Error> {
        self.0.init(repo, branch)
    }
}
