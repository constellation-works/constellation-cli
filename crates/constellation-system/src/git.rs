//! Asks Git about a repository, clones one, and fetches one as data; imports error.
//!
//! [`Git`]: the few repository questions and the clone the apps need,
//! through the kit's `cw_git`. A question about a local repository runs
//! sealed (no user configuration, no hooks, no network); a clone runs with
//! the user's environment, because it fetches, but with hooks and
//! submodules off.
//!
//! A fetch of data (a plugin catalog, a plugin's source) goes into a bare
//! object store this crate makes, with hooks, submodules and background
//! maintenance turned off in that store's own configuration, which outranks
//! the user's. Its files are then read from the objects ([`Git::files`],
//! [`Git::file`]), so nothing is checked out: no filter, attribute or hook
//! of the fetched tree ever applies, and no file in it is ever run.

use cw_git::{Call, EntryKind, Rev};
use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

use crate::error::Error;

/// How long a question about a local repository may take.
const QUESTION_DEADLINE: Duration = Duration::from_secs(30);

/// How long a clone may take.
const CLONE_DEADLINE: Duration = Duration::from_secs(300);

/// The ref a fetch writes in an object store.
const FETCHED_REF: &str = "refs/constellation/fetched";

/// The transports a fetch may use; `ext::` and other remote helpers that run
/// a command are never allowed, whatever the user's configuration says.
const FETCH_PROTOCOLS: &str = "file:git:http:https:ssh";

/// The settings an object store carries in its own configuration, which
/// outranks the user's: no hook, no submodule and no background job runs.
const STORE_CONFIG: &[(&str, &str)] = &[
    ("core.hooksPath", "/dev/null"),
    ("core.fsmonitor", "false"),
    ("fetch.recurseSubmodules", "false"),
    ("submodule.recurse", "false"),
    ("gc.auto", "0"),
    ("maintenance.auto", "false"),
];

/// Git, found on the allowed `PATH`, with the invocation's variables for a
/// clone.
#[derive(Clone, Debug, Default)]
pub struct Git {
    search_path: Option<OsString>,
    vars: Vec<(OsString, OsString)>,
}

impl Git {
    /// Git found on `search_path`; `vars` is the invocation's environment,
    /// which only a clone sees, less Git's repository variables.
    pub fn new<I>(search_path: Option<OsString>, vars: I) -> Self
    where
        I: IntoIterator<Item = (OsString, OsString)>,
    {
        Self {
            search_path,
            vars: vars.into_iter().collect(),
        }
    }

    /// The commit `HEAD` names in the repository at `repo`, or `None` when
    /// it has no commit yet.
    ///
    /// # Errors
    ///
    /// `git_failed` when `repo` is not a repository or Git fails.
    pub fn head(&self, repo: &Path) -> Result<Option<String>, cw_base::Error> {
        let rev = Rev::new("HEAD").map_err(Error::Git)?;
        let call = Call::new("rev-parse")
            .flag("--verify")
            .flag("--quiet")
            .rev(&rev)
            .exits(&[0, 1]);
        let reply = self.sealed(repo).run(&call).map_err(Error::Git)?;
        Ok((reply.code == 0).then(|| first_line(&reply.stdout)))
    }

    /// The branch checked out in `repo`, or `None` when `HEAD` is detached.
    ///
    /// # Errors
    ///
    /// `git_failed` when `repo` is not a repository or Git fails.
    pub fn branch(&self, repo: &Path) -> Result<Option<String>, cw_base::Error> {
        let call = Call::new("symbolic-ref")
            .flag("--quiet")
            .flag("--short")
            .flag("HEAD")
            .exits(&[0, 1]);
        let reply = self.sealed(repo).run(&call).map_err(Error::Git)?;
        Ok((reply.code == 0).then(|| first_line(&reply.stdout)))
    }

    /// The address of the remote `origin` in `repo`, or `None` when it has
    /// none.
    ///
    /// # Errors
    ///
    /// `git_failed` when `repo` is not a repository or Git fails.
    pub fn origin_url(&self, repo: &Path) -> Result<Option<String>, cw_base::Error> {
        // `git remote get-url` exits 2 for a remote that does not exist.
        let call = Call::new("remote")
            .flag("get-url")
            .flag("origin")
            .exits(&[0, 2]);
        let reply = self.sealed(repo).run(&call).map_err(Error::Git)?;
        let url = first_line(&reply.stdout);
        Ok((reply.code == 0 && !url.is_empty()).then_some(url))
    }

    /// Clone `url` into `dest`, which must not exist, at `reference` (a
    /// branch or tag) or the remote's default, and return the commit it
    /// checked out. Shallow, with hooks off and no submodules.
    ///
    /// # Errors
    ///
    /// `git_failed` when the clone fails.
    pub fn clone_at(
        &self,
        url: &str,
        dest: &Path,
        reference: Option<&str>,
    ) -> Result<String, cw_base::Error> {
        let parent = dest.parent().unwrap_or(dest);
        let mut call = Call::new("clone")
            .value("--config", "core.hooksPath=/dev/null")
            .flag("--no-recurse-submodules")
            .value("--depth", "1")
            .deadline(CLONE_DEADLINE);
        if let Some(reference) = reference {
            call = call.value("--branch", reference);
        }
        let call = call.path(url).path(dest.as_os_str());
        cw_git::Git::operator(parent, self.vars.iter().cloned())
            .run(&call)
            .map_err(Error::Git)?;
        self.head(dest)?
            .ok_or_else(|| Error::Git(cw_git::Error::Unreadable { call: "clone" }).into())
    }

    /// Fetch `reference` (a branch, a tag or a full commit id; the remote's
    /// default branch when `None`) from `url` into the bare object store at
    /// `store`, making the store when it is missing, and return the commit
    /// fetched. Shallow, with no tags, no submodules and no hooks; nothing
    /// is checked out. The parent of `store` must exist.
    ///
    /// # Errors
    ///
    /// `git_failed` when the store cannot be made or the fetch fails.
    pub fn fetch(
        &self,
        store: &Path,
        url: &str,
        reference: Option<&str>,
    ) -> Result<String, cw_base::Error> {
        let parent = store.parent().unwrap_or(store);
        let init = Call::new("init")
            .flag("--bare")
            .flag("--quiet")
            .value("--template", "")
            .path(store.as_os_str());
        cw_git::Git::sealed(parent, self.search_path.clone())
            .deadline(QUESTION_DEADLINE)
            .run(&init)
            .map_err(Error::Git)?;
        let sealed = self.sealed(store);
        for (key, value) in STORE_CONFIG {
            let call = Call::new("config").flag(key).flag(value);
            sealed.run(&call).map_err(Error::Git)?;
        }
        let refspec = format!("+{}:{FETCHED_REF}", reference.unwrap_or("HEAD"));
        let fetch = Call::new("fetch")
            .flag("--quiet")
            .flag("--no-tags")
            .flag("--no-recurse-submodules")
            .flag("--no-auto-gc")
            .flag("--no-auto-maintenance")
            .value("--depth", "1")
            .deadline(CLONE_DEADLINE)
            .path(url)
            .path(refspec);
        let vars = self
            .vars
            .iter()
            .cloned()
            .chain([("GIT_ALLOW_PROTOCOL".into(), FETCH_PROTOCOLS.into())]);
        cw_git::Git::operator(store, vars)
            .run(&fetch)
            .map_err(Error::Git)?;
        let rev = Rev::new(FETCHED_REF).map_err(Error::Git)?;
        Ok(sealed.commit(&rev).map_err(Error::Git)?.as_str().to_owned())
    }

    /// Every file under `dir` (the root when empty) at `commit` in the
    /// object store `store`, each at most `limit` bytes, read from the
    /// objects. A submodule is listed with no bytes; a directory is implied
    /// by the paths under it.
    ///
    /// # Errors
    ///
    /// `git_failed` when the commit is not in the store, a path is not
    /// UTF-8, a file is larger than `limit`, or Git fails.
    pub fn files(
        &self,
        store: &Path,
        commit: &str,
        dir: &str,
        limit: u64,
    ) -> Result<Vec<StoredFile>, cw_base::Error> {
        let git = self.sealed(store);
        let commit = git
            .commit(&Rev::new(commit).map_err(Error::Git)?)
            .map_err(Error::Git)?;
        let entries = git.entries(&commit, dir).map_err(Error::Git)?;
        let blobs: Vec<_> = entries
            .iter()
            .filter(|entry| entry.kind != EntryKind::Submodule)
            .map(|entry| entry.object.clone())
            .collect();
        let mut bytes = git.blobs(&blobs, limit).map_err(Error::Git)?.into_iter();
        entries
            .into_iter()
            .map(|entry| {
                let path = String::from_utf8(entry.path).map_err(|_not_utf8| {
                    Error::Git(cw_git::Error::Unreadable { call: "ls-tree" })
                })?;
                let (kind, content) = match entry.kind {
                    EntryKind::File => (StoredKind::File, bytes.next()),
                    EntryKind::Executable => (StoredKind::Executable, bytes.next()),
                    EntryKind::Link => (StoredKind::Link, bytes.next()),
                    EntryKind::Submodule => (StoredKind::Submodule, Some(Vec::new())),
                };
                let content =
                    content.ok_or(Error::Git(cw_git::Error::Unreadable { call: "cat-file" }))?;
                Ok(StoredFile {
                    path,
                    kind,
                    bytes: content,
                })
            })
            .collect::<Result<_, Error>>()
            .map_err(Into::into)
    }

    /// The bytes of the regular file at `path` at `commit` in the object
    /// store `store`, at most `limit`, or `None` when nothing is there.
    ///
    /// # Errors
    ///
    /// `git_failed` when the commit is not in the store, `path` is a
    /// directory, a link or a submodule, the file is larger than `limit`, or
    /// Git fails.
    pub fn file(
        &self,
        store: &Path,
        commit: &str,
        path: &str,
        limit: u64,
    ) -> Result<Option<Vec<u8>>, cw_base::Error> {
        let git = self.sealed(store);
        let commit = git
            .commit(&Rev::new(commit).map_err(Error::Git)?)
            .map_err(Error::Git)?;
        let Some(entry) = git.entry(&commit, path).map_err(Error::Git)? else {
            return Ok(None);
        };
        if !matches!(entry.kind, EntryKind::File | EntryKind::Executable) {
            return Err(Error::Git(cw_git::Error::NotFile {
                path: path.to_owned(),
            })
            .into());
        }
        let mut blobs = git.blobs(&[entry.object], limit).map_err(Error::Git)?;
        Ok(blobs.pop())
    }

    /// Make `repo`, an existing directory, a new repository whose first
    /// branch is `branch`. Nothing is committed.
    ///
    /// # Errors
    ///
    /// `git_failed` when Git fails.
    pub fn init(&self, repo: &Path, branch: &str) -> Result<(), cw_base::Error> {
        let call = Call::new("init")
            .flag("--quiet")
            .value("--initial-branch", branch);
        self.sealed(repo).run(&call).map_err(Error::Git)?;
        Ok(())
    }

    /// Fetch exactly `commit` from `url` into `dest`, which must not exist,
    /// and check it out, detached. Shallow, with hooks off and no
    /// submodules: what a pinned template or plugin source is read from.
    ///
    /// # Errors
    ///
    /// `git_failed` when Git fails, or what was checked out is not `commit`.
    pub fn fetch_commit(&self, url: &str, dest: &Path, commit: &str) -> Result<(), cw_base::Error> {
        let parent = dest.parent().unwrap_or(dest);
        let init = Call::new("init").flag("--quiet").path(dest.as_os_str());
        self.sealed(parent).run(&init).map_err(Error::Git)?;
        // Fetch runs no hook; the checkout below is sealed, which runs none.
        let fetch = Call::new("fetch")
            .flag("--quiet")
            .flag("--no-tags")
            .flag("--no-recurse-submodules")
            .value("--depth", "1")
            .deadline(CLONE_DEADLINE)
            .path(url)
            .path(commit);
        cw_git::Git::operator(dest, self.vars.iter().cloned())
            .run(&fetch)
            .map_err(Error::Git)?;
        let rev = Rev::new(commit).map_err(Error::Git)?;
        let checkout = Call::new("checkout")
            .flag("--quiet")
            .flag("--detach")
            .rev(&rev);
        self.sealed(dest).run(&checkout).map_err(Error::Git)?;
        match self.head(dest)? {
            Some(head) if head == commit => Ok(()),
            Some(_) | None => {
                Err(Error::Git(cw_git::Error::Unreadable { call: "checkout" }).into())
            }
        }
    }

    /// Sealed Git at `repo`.
    fn sealed(&self, repo: &Path) -> cw_git::Git {
        cw_git::Git::sealed(repo, self.search_path.clone()).deadline(QUESTION_DEADLINE)
    }
}

/// One file of a commit's tree, read from the objects.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredFile {
    /// Its path under the directory read, parts joined with `/`.
    pub path: String,
    /// What it is.
    pub kind: StoredKind,
    /// Its bytes; a link's target; empty for a submodule.
    pub bytes: Vec<u8>,
}

/// What a file of a commit's tree is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoredKind {
    /// A regular file.
    File,
    /// An executable file.
    Executable,
    /// A symbolic link.
    Link,
    /// A submodule: a commit of another repository, never fetched.
    Submodule,
}

/// The first line of `stdout`, trimmed.
fn first_line(stdout: &[u8]) -> String {
    String::from_utf8_lossy(stdout)
        .lines()
        .next()
        .unwrap_or("")
        .trim()
        .to_owned()
}
