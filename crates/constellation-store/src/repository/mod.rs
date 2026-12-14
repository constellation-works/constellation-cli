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
mod hub;
mod plugin_install;
mod row;
mod template;
mod tool_install;
mod workspace;

use cw_sqlite::Reader;
use cw_sqlite::rusqlite::Connection;
use std::path::{Path, PathBuf};

use crate::error::{BadRecord, Result};

pub use catalog::{Catalogs, CatalogsMut};
pub use hub::{
    Dependencies, DependenciesMut, Hubs, HubsMut, Memberships, MembershipsMut, OrbitBindings,
    OrbitBindingsMut,
};
pub use plugin_install::{PluginInstalls, PluginInstallsMut};
pub use template::{Templates, TemplatesMut};
pub use tool_install::{ToolInstalls, ToolInstallsMut};
pub use workspace::{Workspaces, WorkspacesMut};

/// A rejected registry row and the table containing it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RejectedRecord {
    /// The table holding the row.
    pub table: &'static str,
    /// Its key and the reason it could not be read.
    pub record: BadRecord,
}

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

    /// Every invalid registry row in this snapshot, including its table.
    ///
    /// # Errors
    /// Returns the store error if a query fails.
    pub fn bad_records(&self) -> std::result::Result<Vec<RejectedRecord>, cw_base::Error> {
        let Some(conn) = self.reader.as_deref() else {
            return Ok(Vec::new());
        };
        let mut found = Vec::new();
        found.extend(
            self.tool_installs()
                .bad_records()?
                .into_iter()
                .map(|record| RejectedRecord {
                    table: "tool_install",
                    record,
                }),
        );
        found.extend(
            self.catalogs()
                .bad_records()?
                .into_iter()
                .map(|record| RejectedRecord {
                    table: "catalog",
                    record,
                }),
        );
        found.extend(
            self.plugin_installs()
                .bad_records()?
                .into_iter()
                .map(|record| RejectedRecord {
                    table: "plugin_install",
                    record,
                }),
        );
        found.extend(workspace::rejected_records(conn, &self.path)?);
        found.extend(hub::rejected_records(conn, &self.path)?);
        found.extend(template::rejected_records(conn, &self.path)?);
        Ok(found)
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

    /// The workspaces repository over this snapshot.
    #[must_use]
    pub fn workspaces(&self) -> Workspaces<'_> {
        Workspaces::new(self.reader.as_deref(), &self.path)
    }

    /// The Hubs repository over this snapshot.
    #[must_use]
    pub fn hubs(&self) -> Hubs<'_> {
        Hubs::new(self.reader.as_deref(), &self.path)
    }

    /// The memberships repository over this snapshot.
    #[must_use]
    pub fn memberships(&self) -> Memberships<'_> {
        Memberships::new(self.reader.as_deref(), &self.path)
    }

    /// The dependencies repository over this snapshot.
    #[must_use]
    pub fn dependencies(&self) -> Dependencies<'_> {
        Dependencies::new(self.reader.as_deref(), &self.path)
    }

    /// The Orbit bindings repository over this snapshot.
    #[must_use]
    pub fn orbit_bindings(&self) -> OrbitBindings<'_> {
        OrbitBindings::new(self.reader.as_deref(), &self.path)
    }

    /// The templates repository over this snapshot.
    #[must_use]
    pub fn templates(&self) -> Templates<'_> {
        Templates::new(self.reader.as_deref(), &self.path)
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

    /// The workspaces repository inside this write.
    pub fn workspaces(&mut self) -> WorkspacesMut<'_> {
        WorkspacesMut::new(self.conn, self.path)
    }

    /// The Hubs repository inside this write.
    pub fn hubs(&mut self) -> HubsMut<'_> {
        HubsMut::new(self.conn, self.path)
    }

    /// The memberships repository inside this write.
    pub fn memberships(&mut self) -> MembershipsMut<'_> {
        MembershipsMut::new(self.conn, self.path)
    }

    /// The dependencies repository inside this write.
    pub fn dependencies(&mut self) -> DependenciesMut<'_> {
        DependenciesMut::new(self.conn, self.path)
    }

    /// The Orbit bindings repository inside this write.
    pub fn orbit_bindings(&mut self) -> OrbitBindingsMut<'_> {
        OrbitBindingsMut::new(self.conn, self.path)
    }

    /// The templates repository inside this write.
    pub fn templates(&mut self) -> TemplatesMut<'_> {
        TemplatesMut::new(self.conn, self.path)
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

/// One record's check for its first bad row.
type FirstBad = fn(&Connection, &Path) -> Result<Option<BadRecord>>;

/// The first bad row of any record, for a write's refusal: a bad record is
/// repaired before records are added beside it (STD-02 R31).
pub(crate) fn first_bad(conn: &Connection, path: &Path) -> Result<Option<BadRecord>> {
    let checks: [FirstBad; 6] = [
        tool_install::first_bad,
        catalog::first_bad,
        plugin_install::first_bad,
        workspace::first_bad,
        hub::first_bad,
        template::first_bad,
    ];
    for check in checks {
        if let Some(bad) = check(conn, path)? {
            return Ok(Some(bad));
        }
    }
    Ok(None)
}

fn rejected<T>(
    table: &'static str,
    rows: Vec<std::result::Result<T, BadRecord>>,
) -> Vec<RejectedRecord> {
    row::bad(rows)
        .into_iter()
        .map(|record| RejectedRecord { table, record })
        .collect()
}
