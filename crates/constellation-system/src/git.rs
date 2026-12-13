//! Asks Git about a repository and clones one; imports error.
//!
//! [`Git`]: the few repository questions and the clone the apps need,
//! through the kit's `cw_git`. A question about a local repository runs
//! sealed (no user configuration, no hooks, no network); a clone runs with
//! the user's environment, because it fetches, but with hooks and
//! submodules off.

use cw_git::{Call, Rev};
use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

use crate::error::Error;

/// How long a question about a local repository may take.
const QUESTION_DEADLINE: Duration = Duration::from_secs(30);

/// How long a clone may take.
const CLONE_DEADLINE: Duration = Duration::from_secs(300);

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

    /// Sealed Git at `repo`.
    fn sealed(&self, repo: &Path) -> cw_git::Git {
        cw_git::Git::sealed(repo, self.search_path.clone()).deadline(QUESTION_DEADLINE)
    }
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
