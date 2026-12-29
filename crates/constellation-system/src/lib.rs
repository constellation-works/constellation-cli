//! Exports programs, Git, entropy and release checks; imports error, git, program and release.
//!
//! Other programs, for constellation.
//!
//! - [`program`]: [`Programs`] runs one child to its end under a deadline,
//!   with an environment cleared down to what the call allows, and bounded
//!   output (the kit's `cw_supervise`);
//! - [`git`]: [`Git`], the local queries and object fetches the apps
//!   need, through the kit's `cw_git`;
//! - [`entropy`]: random bits for a new id;
//! - [`release`]: [`ReleaseKeys`], the check of a release checksum list's
//!   signature against the keys compiled in.
//!
//! Nothing here decides anything: which program to run, what its answer
//! means and when to refuse are the core's rules, which reach this crate
//! through the ports the core defines. The crate holds no file access of
//! its own: a child writes to its stdout, and the bytes come back.

// Library code never prints; diagnostics go through `tracing` (STD-02 R15).
#![deny(clippy::print_stderr, clippy::print_stdout)]
// Unit tests use unwrap/expect for fixture setup; production call sites remain linted.
#![cfg_attr(
    test,
    allow(
        clippy::expect_used,
        clippy::unwrap_used,
        reason = "unit tests assert fixture setup"
    )
)]

pub mod entropy;
mod error;
pub mod git;
pub mod program;
pub mod release;
#[cfg(test)]
mod tests;

pub use error::Error;
pub use git::{Git, StoredFile, StoredKind};
pub use program::{Call, Programs, Reply};
pub use release::ReleaseKeys;
