//! Holds record queries and row mappings; imports contract and error.
//!
//! One repository per record.
//!
//! A repository is named for the record it holds, never for a command: it
//! gets, lists and puts records and decides nothing about them. It is one
//! record's use of a driver's handle (`crate::driver`): a record's
//! repository holds its SQL and row mapping and runs it on the connection
//! the store passes it. A caller reaches a record only through
//! `snapshot.<record>()` in a read and `tx.<record>()` in a write, so it
//! composes repositories in one read or one write, and no connection, path
//! or borrowed document crosses into its hands.

mod catalog;
mod plugin_install;
mod row;
mod tool_install;

use cw_sqlite::Reader;
use cw_sqlite::rusqlite::Connection;
use std::path::{Path, PathBuf};

use crate::error::{BadRecord, Result};

pub use catalog::{Catalogs, CatalogsMut};
pub use plugin_install::{PluginInstalls, PluginInstallsMut};
pub use tool_install::{ToolInstalls, ToolInstallsMut};

/// The store as one read saw it: one read-only connection holding one read
/// transaction, so every repository call on it sees the same version.
#[derive(Debug)]
pub struct Snapshot {
    /// `None` when the store does not exist yet: it reads as empty.
    reader: Option<Reader>,
    path: PathBuf,
}

impl Snapshot {
    pub(crate) fn new(reader: Option<Reader>, path: PathBuf) -> Self {
        Self { reader, path }
    }

    /// The database this read opened.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The database's schema version, the store format, or `None` when the
    /// store holds no database yet.
    #[must_use]
    pub fn format(&self) -> Option<u32> {
        self.reader.as_ref().map(Reader::version)
    }

    /// The tool installs repository over this snapshot.
    #[must_use]
    pub fn tool_installs(&self) -> ToolInstalls<'_> {
        ToolInstalls::new(self.reader.as_deref(), &self.path)
    }

    /// The catalogs repository over this snapshot.
    #[must_use]
    pub fn catalogs(&self) -> Catalogs<'_> {
        Catalogs::new(self.reader.as_deref(), &self.path)
    }

    /// The plugin installs repository over this snapshot.
    #[must_use]
    pub fn plugin_installs(&self) -> PluginInstalls<'_> {
        PluginInstalls::new(self.reader.as_deref(), &self.path)
    }
}

/// The store inside one write transaction.
#[derive(Debug)]
pub struct Tx<'a> {
    conn: &'a Connection,
    path: &'a Path,
}

impl<'a> Tx<'a> {
    pub(crate) fn new(conn: &'a Connection, path: &'a Path) -> Self {
        Self { conn, path }
    }

    /// The tool installs repository inside this write.
    pub fn tool_installs(&mut self) -> ToolInstallsMut<'_> {
        ToolInstallsMut::new(self.conn, self.path)
    }

    /// The catalogs repository inside this write.
    pub fn catalogs(&mut self) -> CatalogsMut<'_> {
        CatalogsMut::new(self.conn, self.path)
    }

    /// The plugin installs repository inside this write.
    pub fn plugin_installs(&mut self) -> PluginInstallsMut<'_> {
        PluginInstallsMut::new(self.conn, self.path)
    }
}

/// The first bad row of any record, for a write's refusal.
pub(crate) fn first_bad(conn: &Connection, path: &Path) -> Result<Option<BadRecord>> {
    if let Some(bad) = tool_install::first_bad(conn, path)? {
        return Ok(Some(bad));
    }
    if let Some(bad) = catalog::first_bad(conn, path)? {
        return Ok(Some(bad));
    }
    plugin_install::first_bad(conn, path)
}
