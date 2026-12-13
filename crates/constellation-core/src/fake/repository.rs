//! Git over repositories held in memory.

use constellation_store::digest;
use constellation_system::{StoredFile, StoredKind};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use super::failure;
use crate::port::Repository;

/// Remote repositories held in memory, and the object stores fetched from
/// them. A local question about a checkout (`head`, `branch`) knows no
/// repository, and a clone fails.
#[derive(Debug, Default)]
pub struct FakeRepository {
    state: Mutex<State>,
}

impl FakeRepository {
    /// Commit `files` to the remote `url` as its newest commit, and return
    /// the commit's id. `files` are `(path, bytes, executable)`.
    pub fn publish(&self, url: &str, files: &[(&str, &[u8], bool)]) -> String {
        let stored: Vec<StoredFile> = files
            .iter()
            .map(|(path, bytes, executable)| StoredFile {
                path: (*path).to_owned(),
                kind: if *executable {
                    StoredKind::Executable
                } else {
                    StoredKind::File
                },
                bytes: bytes.to_vec(),
            })
            .collect();
        self.publish_stored(url, stored)
    }

    /// Commit `files`, of any kind, to the remote `url`.
    pub fn publish_stored(&self, url: &str, files: Vec<StoredFile>) -> String {
        let mut state = self.state();
        let mut seed = url.as_bytes().to_vec();
        seed.extend(state.commits.len().to_le_bytes());
        let commit = digest::bytes(&seed).hex()[..40].to_owned();
        state.commits.insert(commit.clone(), files);
        state
            .remotes
            .entry(url.to_owned())
            .or_default()
            .push(commit.clone());
        commit
    }

    /// Every fetch so far, as `(store, url, reference)`.
    pub fn fetches(&self) -> Vec<(PathBuf, String, Option<String>)> {
        self.state().fetches.clone()
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn stored(&self, store: &Path, commit: &str) -> Result<Vec<StoredFile>, cw_base::Error> {
        let state = self.state();
        if !state
            .stores
            .get(store)
            .is_some_and(|commits| commits.contains(commit))
        {
            return Err(git_failed(format!(
                "{commit} is not in {}",
                store.display()
            )));
        }
        Ok(state.commits.get(commit).cloned().unwrap_or_default())
    }
}

impl Repository for FakeRepository {
    fn head(&self, repo: &Path) -> Result<Option<String>, cw_base::Error> {
        Err(git_failed(format!(
            "{} is not a repository",
            repo.display()
        )))
    }

    fn branch(&self, repo: &Path) -> Result<Option<String>, cw_base::Error> {
        Err(git_failed(format!(
            "{} is not a repository",
            repo.display()
        )))
    }

    fn origin_url(&self, repo: &Path) -> Result<Option<String>, cw_base::Error> {
        Err(git_failed(format!(
            "{} is not a repository",
            repo.display()
        )))
    }

    fn clone_at(
        &self,
        url: &str,
        _dest: &Path,
        _reference: Option<&str>,
    ) -> Result<String, cw_base::Error> {
        Err(git_failed(format!("cannot clone {url}")))
    }

    fn fetch(
        &self,
        store: &Path,
        url: &str,
        reference: Option<&str>,
    ) -> Result<String, cw_base::Error> {
        let mut state = self.state();
        state.fetches.push((
            store.to_path_buf(),
            url.to_owned(),
            reference.map(str::to_owned),
        ));
        let commits = state
            .remotes
            .get(url)
            .ok_or_else(|| git_failed(format!("cannot fetch {url}")))?;
        let commit = match reference {
            None => commits.last().cloned(),
            Some(reference) => commits.iter().find(|commit| *commit == reference).cloned(),
        }
        .ok_or_else(|| git_failed(format!("{url} has no {}", reference.unwrap_or("HEAD"))))?;
        state
            .stores
            .entry(store.to_path_buf())
            .or_default()
            .insert(commit.clone());
        Ok(commit)
    }

    fn files(
        &self,
        store: &Path,
        commit: &str,
        dir: &str,
        _limit: u64,
    ) -> Result<Vec<StoredFile>, cw_base::Error> {
        let prefix = if dir.is_empty() {
            String::new()
        } else {
            format!("{dir}/")
        };
        Ok(self
            .stored(store, commit)?
            .into_iter()
            .filter_map(|file| {
                let path = file.path.strip_prefix(&prefix)?.to_owned();
                Some(StoredFile { path, ..file })
            })
            .collect())
    }

    fn file(
        &self,
        store: &Path,
        commit: &str,
        path: &str,
        _limit: u64,
    ) -> Result<Option<Vec<u8>>, cw_base::Error> {
        Ok(self
            .stored(store, commit)?
            .into_iter()
            .find(|file| file.path == path)
            .map(|file| file.bytes))
    }

    /// Succeeds and records nothing: a fake tree has no `.git`.
    fn init(&self, _repo: &Path, _branch: &str) -> Result<(), cw_base::Error> {
        Ok(())
    }

    fn fetch_commit(&self, url: &str, _dest: &Path, _commit: &str) -> Result<(), cw_base::Error> {
        Err(git_failed(format!("cannot fetch {url}")))
    }
}

#[derive(Debug, Default)]
struct State {
    /// Each remote's commits, the newest last.
    remotes: BTreeMap<String, Vec<String>>,
    /// Each commit's files.
    commits: BTreeMap<String, Vec<StoredFile>>,
    /// The commits each object store holds.
    stores: BTreeMap<PathBuf, BTreeSet<String>>,
    /// Every fetch, as `(store, url, reference)`.
    fetches: Vec<(PathBuf, String, Option<String>)>,
}

/// Git's failure, as the system crate reports it.
fn git_failed(message: String) -> cw_base::Error {
    failure(cw_base::Kind::Io, "git_failed", message)
}
