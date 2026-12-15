//! Exports the store and its public modules; imports driver, error, repository and store.
//!
//! The constellation home directory as a library.
//!
//! - [`config`] and [`receipt`]: the text of `config.toml` and of a
//!   `receipt.json`;
//! - [`catalog`]: the text of a plugin catalog's files and of a plugin's
//!   manifest;
//! - [`manifest`]: the text of `constellation.toml`, of a template's
//!   `constellation-template.toml` and of the record beside a snapshot;
//! - [`orbit`]: the text of `orbit workspace list --json`;
//! - [`tree`]: every other file the CLI manages, links and unpacked tools
//!   included, and the programs found on a search path;
//! - [`digest`]: the SHA-256 of bytes and of a directory tree;
//! - `driver`: one module per storage mechanism, each holding only this
//!   project's part of it. `driver::sqlite` names the database, its
//!   lock wait and its schema steps, and hands out the kit's
//!   `cw_sqlite::Db`; it holds no query;
//! - `repository` (private): one repository per record, read through a
//!   [`Snapshot`] and written through a [`Tx`] inside [`Store::write`]; the
//!   repository of a record held in the database holds its SQL and row
//!   mapping, and a caller reaches it only through those two types;
//! - [`contract`]: the record shapes;
//! - the crate's typed [`Error`], and its one translator into the
//!   workspace's error type.
//!
//! It reaches the database only through the kit's `cw_sqlite` and the
//! data directory through the kit's `cw_fs`; only [`tree`] names
//! `std::fs`, for the links, executables and walks `cw_fs` does not have.
//! No type of either crate, no path but
//! [`Store::root`] and [`Store::path`], and no borrow from a
//! connection is in its public surface.
//!
//! The store holds no audit code and no audit file: the audit log is the
//! kit's (`cw_app`), written by the command path in `constellation-core`.
//!
//! The store holds no rule of any app: no next-id rule, no list selection,
//! no validation beyond what a contract type enforces on itself. It never
//! parses arguments, never touches the terminal and never decides where data
//! lives: the caller resolves the data directory and hands it to
//! [`Store::open`] (STD-02 R3).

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

pub mod catalog;
pub mod config;
pub mod contract;
pub mod digest;
mod driver;
mod error;
pub mod manifest;
pub mod orbit;
pub mod receipt;
mod repository;
mod store;
#[cfg(feature = "test-support")]
pub mod test_support;
pub mod tree;

pub use driver::sqlite::{STORE_FILE, current_format};
pub use error::{BadRecord, BadRecordReason, Error, RecordLocator, Result};
pub use repository::{
    Catalogs, CatalogsMut, Dependencies, DependenciesMut, Hubs, HubsMut, Memberships,
    MembershipsMut, OrbitBindings, OrbitBindingsMut, PluginInstalls, PluginInstallsMut,
    RejectedRecord, Snapshot, Templates, TemplatesMut, ToolInstalls, ToolInstallsMut, Tx,
    Workspaces, WorkspacesMut,
};
pub use store::{CatalogObjectGuard, CatalogPluginGuard, HubManifestGuard, Store, ToolGuard};

#[cfg(test)]
mod tests;
