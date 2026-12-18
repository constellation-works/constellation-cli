//! Exports the apps, host, ports and runtime; imports composition, environment and host.
//!
//! The constellation apps as a library.
//!
//! - [`app`]: one module per subject a user names on the command line
//!   (`status`, and any other), each implementing the kit's
//!   [`cw_app::App`] with its `Command`, `Outcome`, `Error`, flows and pure
//!   rules, and one `exec` that forwards to the kit's chokepoint,
//!   [`cw_app::exec`];
//! - `composition`: [`start`] builds the [`Runtime`] every command runs
//!   against from the environment `main` captured ([`Env`]): the data
//!   directory, the store, the clock and the audit log there;
//! - `environment`: [`capture_env`], the one read of the process environment,
//!   which `main` calls once;
//! - [`host`]: [`host::Host`], the runtime's state: the registry, the
//!   machine's facts and the ports;
//! - [`port`]: the traits the apps reach the machine through, and their real
//!   implementations over the store's file tree and the system crate;
//! - [`next`]: one step of `status`'s `next` list and its order;
//! - `remote`: the Git address rules the apps check an address with (the
//!   `git+` prefix, the allowed schemes, credential stripping); crate-private,
//!   and the `catalog` app's `rule` re-exports them;
//! - `fake` (feature `test-support`): fakes of every port, for tests here
//!   and in the surfaces.
//!
//! The command path is the kit's `cw-app`: its chokepoint starts the audit
//! record of a mutating command, runs it and returns a [`Finished`]; the
//! surface renders the result, then settles the record, and prints an
//! [`AuditWarning`] when the line could not be written. The audit log
//! (`<root>/audit.jsonl`) is written only by the kit.
//!
//! The variables the kit reads are declared once in the kit, and [`env`]
//! re-exports those declarations with the type a program declares its own
//! with and the table that documents them, so a surface names no variable
//! as a string.
//!
//! Persistence is the `constellation-store` crate; the record shapes it defines
//! are re-exported as [`contract`]. The one error type is the kit's,
//! `cw-base`, re-exported as [`Error`] and [`Kind`]. A surface so
//! names only this crate. This crate never parses arguments and never touches
//! the terminal. Anything another surface (an MCP server, a desktop app)
//! would need to see the same records belongs here, not in the CLI crate.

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

pub mod app;
mod composition;
mod environment;
#[cfg(feature = "test-support")]
pub mod fake;
pub mod host;
pub mod next;
pub mod port;
mod remote;

pub use composition::{Runtime, State, start};
pub use constellation_store::RejectedRecord;
pub use constellation_store::contract;
pub use constellation_store::tree::Change;
pub use cw_app::env;
pub use cw_app::{AuditWarning, Env, EnvVar, Finished, Origin, Surface};
pub use cw_base::{Error, Kind};
pub use environment::capture_env;
pub use host::APP;
