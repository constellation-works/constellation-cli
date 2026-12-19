//! The plugin installs repository: rows of the `plugin_install` table.
//!
//! This module holds the table's SQL and the mapping between a row and
//! [`PluginInstall`]; the database itself is the driver's
//! (`crate::driver::sqlite`). It returns owned values: nothing borrowed from
//! a connection or a row leaves it.

use cw_sqlite::rusqlite::{Connection, params};
use std::path::Path;

use super::row::{self, Fields};
use crate::contract::{PluginInstall, PluginRef};
use crate::error::{BadRecord, Result};

/// Every column, in the order the query reads them.
const COLUMNS: &str = "catalog, name, namespace, tool, version, source, revision, digest, \
                       verified_at, installed_at";

/// Plugin installs as one read saw them. A store that does not exist yet
/// has no connection and reads as empty.
#[derive(Clone, Copy, Debug)]
pub struct PluginInstalls<'a> {
    conn: Option<&'a Connection>,
    path: &'a Path,
}

impl<'a> PluginInstalls<'a> {
    pub(crate) fn new(conn: Option<&'a Connection>, path: &'a Path) -> Self {
        Self { conn, path }
    }

    /// Every valid install, by catalog and name.
    ///
    /// # Errors
    ///
    /// The store's typed `Error` when the query fails, translated into
    /// `cw_base::Error`.
    pub fn all(&self) -> std::result::Result<Vec<PluginInstall>, cw_base::Error> {
        let Some(conn) = self.conn else {
            return Ok(Vec::new());
        };
        Ok(row::valid(all_rows(conn, self.path)?))
    }

    /// The valid install of `plugin`, if any.
    ///
    /// # Errors
    ///
    /// As for [`PluginInstalls::all`].
    pub fn get(
        &self,
        plugin: &PluginRef,
    ) -> std::result::Result<Option<PluginInstall>, cw_base::Error> {
        Ok(self
            .all()?
            .into_iter()
            .find(|install| &install.plugin_ref() == plugin))
    }

    /// Every row that failed validation, isolated from the valid ones
    /// (STD-02 R32).
    ///
    /// # Errors
    ///
    /// As for [`PluginInstalls::all`].
    pub fn bad_records(&self) -> std::result::Result<Vec<BadRecord>, cw_base::Error> {
        let Some(conn) = self.conn else {
            return Ok(Vec::new());
        };
        Ok(row::bad(all_rows(conn, self.path)?))
    }
}

/// Plugin installs inside one write.
#[derive(Debug)]
pub struct PluginInstallsMut<'a> {
    conn: &'a Connection,
    path: &'a Path,
}

impl<'a> PluginInstallsMut<'a> {
    pub(crate) fn new(conn: &'a Connection, path: &'a Path) -> Self {
        Self { conn, path }
    }

    /// Every valid install as this write sees it.
    ///
    /// # Errors
    ///
    /// As for [`PluginInstalls::all`].
    pub fn all(&self) -> std::result::Result<Vec<PluginInstall>, cw_base::Error> {
        PluginInstalls::new(Some(self.conn), self.path).all()
    }

    /// Store `install`, replacing the row of its catalog and name.
    ///
    /// # Errors
    ///
    /// The store's typed `Error` when the statement fails.
    pub fn put(&mut self, install: &PluginInstall) -> std::result::Result<(), cw_base::Error> {
        let action = "store a plugin install in";
        let verified_at = row::timestamp(install.verified_at)?;
        let installed_at = row::timestamp(install.installed_at)?;
        row::execute(
            self.conn,
            self.path,
            action,
            "INSERT INTO plugin_install (
                    catalog, name, namespace, tool, version, source, revision, digest,
                    verified_at, installed_at
                 )
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                 ON CONFLICT (catalog, name) DO UPDATE SET
                    namespace = excluded.namespace,
                    tool = excluded.tool,
                    version = excluded.version,
                    source = excluded.source,
                    revision = excluded.revision,
                    digest = excluded.digest,
                    verified_at = excluded.verified_at,
                    installed_at = excluded.installed_at",
            params![
                install.catalog.as_str(),
                install.name.as_str(),
                install.namespace.as_str(),
                install.tool.name(),
                install.version.to_string(),
                install.source,
                install.revision,
                install.digest.to_string(),
                verified_at,
                installed_at,
            ],
        )?;
        Ok(())
    }

    /// Forget the install of `plugin`; `false` when there was none.
    ///
    /// # Errors
    ///
    /// The store's typed `Error` when the statement fails.
    pub fn delete(&mut self, plugin: &PluginRef) -> std::result::Result<bool, cw_base::Error> {
        let action = "forget a plugin install in";
        let removed = row::execute(
            self.conn,
            self.path,
            action,
            "DELETE FROM plugin_install WHERE catalog = ?1 AND name = ?2",
            params![plugin.catalog.as_str(), plugin.plugin.as_str()],
        )?;
        Ok(removed > 0)
    }
}

/// The first bad row, for a write's refusal.
pub(crate) fn first_bad(conn: &Connection, path: &Path) -> Result<Option<BadRecord>> {
    Ok(row::bad(all_rows(conn, path)?).into_iter().next())
}

pub(super) fn rejected_records(
    conn: &Connection,
    path: &Path,
) -> Result<Vec<super::RejectedRecord>> {
    Ok(super::rejected("plugin_install", all_rows(conn, path)?))
}

fn all_rows(
    conn: &Connection,
    path: &Path,
) -> Result<Vec<std::result::Result<PluginInstall, BadRecord>>> {
    let raws = row::select(
        conn,
        path,
        "read the plugin installs in",
        &format!("SELECT {COLUMNS} FROM plugin_install ORDER BY catalog, name"),
        (),
        10,
    )?;
    Ok(raws
        .into_iter()
        .map(|raw| {
            let mut fields = Fields::with_key_joined(raw, path, &[0, 1], "/");
            if fields.is_null(2) {
                return Err(fields.bad("namespace", "it is empty"));
            }
            Ok(PluginInstall {
                catalog: fields.parsed(0, "catalog")?,
                name: fields.parsed(1, "name")?,
                namespace: fields.parsed(2, "namespace")?,
                tool: fields.parsed(3, "tool")?,
                version: fields.parsed(4, "version")?,
                source: fields.text(5, "source")?,
                revision: fields.text(6, "revision")?,
                digest: fields.parsed(7, "digest")?,
                verified_at: fields.time(8, "verified_at")?,
                installed_at: fields.time(9, "installed_at")?,
            })
        })
        .collect())
}
