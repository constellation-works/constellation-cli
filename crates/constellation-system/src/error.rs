//! Defines the crate's errors and their codes; imports no sibling modules.
//!
//! The one error type of the crate, and its translator into the workspace's
//! error type (STD-02 R12). Callers branch on [`Error::code`], never on the
//! message (STD-02 R10).

use cw_base::Kind;
use std::ffi::OsString;
use std::time::Duration;

/// Everything running another program, Git, or a release check can fail
/// with. `#[non_exhaustive]`, so a new variant is not a breaking change.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The program is not on the search path the call allows.
    #[error("{} is not on PATH", program.to_string_lossy())]
    Missing {
        /// The program as the call named it.
        program: OsString,
    },
    /// The program could not be started.
    #[error("cannot run {}", program.to_string_lossy())]
    Spawn {
        /// The program as the call named it.
        program: OsString,
        /// What the operating system said.
        #[source]
        source: std::io::Error,
    },
    /// The program ran past its deadline and was stopped.
    #[error(
        "{} did not finish within {} s and was stopped",
        program.to_string_lossy(),
        deadline.as_secs()
    )]
    TimedOut {
        /// The program.
        program: OsString,
        /// The deadline it ran past.
        deadline: Duration,
    },
    /// The program wrote more than the call accepts and was stopped.
    #[error("{} wrote more than {limit} bytes and was stopped", program.to_string_lossy())]
    OutputLimit {
        /// The program.
        program: OsString,
        /// The limit in bytes.
        limit: usize,
    },
    /// This process was asked to stop while the program ran.
    #[error("interrupted by {signal} while {} ran", program.to_string_lossy())]
    Interrupted {
        /// The program.
        program: OsString,
        /// The signal's name.
        signal: &'static str,
    },
    /// This platform cannot supervise a child.
    #[error("cannot run another program on this platform: only Linux and macOS are supported")]
    Unsupported,
    /// A Git call failed.
    #[error("{}", git_message(.0))]
    Git(cw_git::Error),
    /// A tree name or blob could not be decoded into a stored file.
    #[error("git {call} returned unreadable output")]
    GitUnreadable {
        /// The Git command that supplied the data.
        call: &'static str,
    },
    /// The requested entry is a link or submodule.
    #[error("{path:?} is not a file at the commit")]
    GitNotFile {
        /// The requested path in the tree.
        path: String,
    },
    /// The operating system gave no random bits.
    #[error("the operating system gave no random bits: {0}")]
    Entropy(String),
    /// A signature or release key could not be read, or no trusted key made
    /// the signature.
    #[error("the signature on {list} does not verify: {detail}")]
    Signature {
        /// The signed file's name.
        list: String,
        /// Why.
        detail: String,
    },
    /// The signature was made by a key that is withdrawn or past its last
    /// day.
    #[error("the signature on {list} was made by release key {key}, which is {why}")]
    KeyNotTrusted {
        /// The signed file's name.
        list: String,
        /// The key's id.
        key: &'static str,
        /// `revoked <date>` or `expired <date>`.
        why: String,
    },
}

impl Error {
    /// A stable `snake_case` code for this failure (STD-01 R19). Adding a
    /// code is fine; changing one is a breaking change.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::Missing { .. } => "program_missing",
            Self::Spawn { .. } => "program_start_failed",
            Self::TimedOut { .. } => "program_timed_out",
            Self::OutputLimit { .. } => "program_output_too_large",
            Self::Interrupted { .. } => "interrupted",
            Self::Unsupported => "platform_unsupported",
            Self::Git(_) | Self::GitUnreadable { .. } | Self::GitNotFile { .. } => "git_failed",
            Self::Entropy(_) => "entropy_unavailable",
            Self::Signature { .. } => "signature_invalid",
            Self::KeyNotTrusted { .. } => "signature_key_untrusted",
        }
    }

    /// How this failure is classified. Exhaustive, so a new variant decides
    /// (STD-02 R27).
    #[must_use]
    pub fn kind(&self) -> Kind {
        match self {
            Self::Missing { .. } | Self::Unsupported => Kind::Config,
            Self::Spawn { .. }
            | Self::TimedOut { .. }
            | Self::OutputLimit { .. }
            | Self::Interrupted { .. }
            | Self::Git(_)
            | Self::GitUnreadable { .. }
            | Self::GitNotFile { .. }
            | Self::Entropy(_) => Kind::Io,
            Self::Signature { .. } | Self::KeyNotTrusted { .. } => Kind::Refused,
        }
    }
}

/// The crate's one translator into the workspace's error type.
impl From<Error> for cw_base::Error {
    fn from(err: Error) -> Self {
        Self::new(err.kind(), err.code(), err)
    }
}

/// Keep Git's diagnostic on one line before the terminal escapes controls.
fn git_message(err: &cw_git::Error) -> String {
    if let cw_git::Error::Failed {
        call, code, stderr, ..
    } = err
    {
        let status = code.map_or_else(
            || String::from("signal"),
            |code| format!("exit code {code}"),
        );
        let detail = stderr
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        return format!("git {call} failed ({status}): {detail}");
    }
    err.to_string()
}
