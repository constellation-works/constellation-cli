//! Provides fakes of every port for tests; imports host and port.
//!
//! Fakes of every port (feature `test-support`), so an app's rules run
//! with no file outside the registry, no program and no network: an
//! in-memory [`FakeTree`], a [`FakeRunner`] that answers each call from a
//! function and records it, a [`FakeVerifier`] that trusts [`sign`]'s
//! signatures, [`FixedEntropy`] and a [`FakeRepository`]. [`Fakes`] holds
//! them all and builds the [`Ports`] a [`crate::host::Host`] takes.
//!
//! [`FakeTree::unpack`] reads the archive format [`archive`] writes, not a
//! gzip tar: the archive's own checks are the store's, tested there.

mod tree;

use constellation_store::contract::Tool;
use constellation_store::digest;
use constellation_system::{Call, Reply};
use std::fmt;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use time::Date;

use crate::host::Ports;
use crate::port::{Entropy, Repository, Runner, Verifier};

pub use tree::{FakeTree, archive};

/// The key id [`FakeVerifier`] reports.
pub const FAKE_KEY: &str = "fake-release-key";

/// Every fake, kept for the test to inspect.
#[derive(Clone, Debug)]
pub struct Fakes {
    /// The files.
    pub tree: Arc<FakeTree>,
    /// The programs.
    pub runner: Arc<FakeRunner>,
}

impl Fakes {
    /// Fakes whose programs answer with `answer`.
    pub fn new(
        answer: impl Fn(&Call) -> Result<Reply, cw_base::Error> + Send + Sync + 'static,
    ) -> Self {
        Self {
            tree: Arc::new(FakeTree::default()),
            runner: Arc::new(FakeRunner::new(answer)),
        }
    }

    /// The ports over these fakes.
    #[must_use]
    pub fn ports(&self) -> Ports {
        Ports {
            tree: Arc::<FakeTree>::clone(&self.tree),
            runner: Arc::<FakeRunner>::clone(&self.runner),
            verifier: Arc::new(FakeVerifier),
            entropy: Arc::new(FixedEntropy([7; 10])),
            repository: Arc::new(FakeRepository),
        }
    }
}

/// The function a [`FakeRunner`] answers with.
type Answer = Box<dyn Fn(&Call) -> Result<Reply, cw_base::Error> + Send + Sync>;

/// Programs that answer from a function and record every call.
pub struct FakeRunner {
    calls: Mutex<Vec<Call>>,
    answer: Answer,
}

impl FakeRunner {
    /// A runner answering each call with `answer`.
    pub fn new(
        answer: impl Fn(&Call) -> Result<Reply, cw_base::Error> + Send + Sync + 'static,
    ) -> Self {
        Self {
            calls: Mutex::new(Vec::new()),
            answer: Box::new(answer),
        }
    }

    /// Every call so far, in order.
    #[must_use]
    pub fn calls(&self) -> Vec<Call> {
        self.calls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl fmt::Debug for FakeRunner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FakeRunner")
            .field("calls", &self.calls())
            .finish_non_exhaustive()
    }
}

impl Runner for FakeRunner {
    fn run(&self, call: &Call) -> Result<Reply, cw_base::Error> {
        self.calls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(call.clone());
        (self.answer)(call)
    }
}

/// A signature check that trusts exactly [`sign`]'s signatures.
#[derive(Clone, Copy, Debug, Default)]
pub struct FakeVerifier;

impl Verifier for FakeVerifier {
    fn verify(
        &self,
        _tool: Tool,
        list_name: &str,
        list: &[u8],
        signature: &[u8],
        _today: Date,
    ) -> Result<String, cw_base::Error> {
        if signature == sign(list).as_slice() {
            Ok(FAKE_KEY.to_owned())
        } else {
            Err(failure(
                cw_base::Kind::Refused,
                "signature_invalid",
                format!("the signature on {list_name} does not verify"),
            ))
        }
    }
}

/// The same ten bytes every time.
#[derive(Clone, Copy, Debug)]
pub struct FixedEntropy(pub [u8; 10]);

impl Entropy for FixedEntropy {
    fn random_80(&self) -> Result<[u8; 10], cw_base::Error> {
        Ok(self.0)
    }
}

/// Git that knows no repository.
#[derive(Clone, Copy, Debug, Default)]
pub struct FakeRepository;

impl Repository for FakeRepository {
    fn head(&self, repo: &Path) -> Result<Option<String>, cw_base::Error> {
        Err(not_a_repository(repo))
    }

    fn branch(&self, repo: &Path) -> Result<Option<String>, cw_base::Error> {
        Err(not_a_repository(repo))
    }

    fn origin_url(&self, repo: &Path) -> Result<Option<String>, cw_base::Error> {
        Err(not_a_repository(repo))
    }

    fn clone_at(
        &self,
        url: &str,
        _dest: &Path,
        _reference: Option<&str>,
    ) -> Result<String, cw_base::Error> {
        Err(failure(
            cw_base::Kind::Io,
            "git_failed",
            format!("cannot clone {url}"),
        ))
    }
}

/// What a fake failure carries.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct FakeError(pub String);

/// The signature [`FakeVerifier`] trusts for `list`.
#[must_use]
pub fn sign(list: &[u8]) -> Vec<u8> {
    format!("fake signature over {}", digest::bytes(list)).into_bytes()
}

/// A reply that exited with `code` after writing `stdout`.
#[must_use]
pub fn reply(code: i32, stdout: impl Into<Vec<u8>>) -> Reply {
    Reply {
        code: Some(code),
        stdout: stdout.into(),
        stderr: String::new(),
    }
}

/// A failure of `kind` with `code`, for a fake to return.
#[must_use]
pub fn failure(kind: cw_base::Kind, code: &'static str, message: String) -> cw_base::Error {
    cw_base::Error::new(kind, code, FakeError(message))
}

/// Git's refusal of a directory that is not a repository.
fn not_a_repository(repo: &Path) -> cw_base::Error {
    failure(
        cw_base::Kind::Io,
        "git_failed",
        format!("{} is not a repository", repo.display()),
    )
}
