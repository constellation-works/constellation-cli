//! The plugin installs repository: rows of the `plugin_install` table.
//!
//! This module holds the table's SQL and the mapping between a row and
//! [`PluginInstall`]; the database itself is the driver's
//! (`crate::driver::sqlite`). It returns owned values: nothing borrowed from
//! a connection or a row leaves it.

use cw_sqlite::rusqlite::{Connection, Row, params};
use std::path::Path;
use std::str::FromStr;

use super::row::{nullable_text, parse_time, raw_text, sqlite, timestamp};
use crate::contract::{CatalogName, Digest, PluginInstall, PluginName, PluginRef, Tool, Version};
use crate::error::{BadRecord, BadRecordReason, RecordLocator, Result};

/// Every column, in the order [`StoredRow::read`] reads them.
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
        Ok(all_rows(conn, self.path)?
            .into_iter()
            .filter_map(std::result::Result::ok)
            .collect())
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
        Ok(bad(all_rows(conn, self.path)?))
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
        let verified_at = timestamp(install.verified_at)?;
        let installed_at = timestamp(install.installed_at)?;
        self.conn
            .prepare_cached(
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
            )
            .and_then(|mut statement| {
                statement.execute(params![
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
                ])
            })
            .map_err(|err| sqlite(action, self.path, err))?;
        Ok(())
    }

    /// Forget the install of `plugin`; `false` when there was none.
    ///
    /// # Errors
    ///
    /// The store's typed `Error` when the statement fails.
    pub fn delete(&mut self, plugin: &PluginRef) -> std::result::Result<bool, cw_base::Error> {
        let action = "forget a plugin install in";
        let removed = self
            .conn
            .prepare_cached("DELETE FROM plugin_install WHERE catalog = ?1 AND name = ?2")
            .and_then(|mut statement| {
                statement.execute(params![plugin.catalog.as_str(), plugin.plugin.as_str()])
            })
            .map_err(|err| sqlite(action, self.path, err))?;
        Ok(removed > 0)
    }
}

/// One row as SQLite holds it, before the contract types check it.
struct StoredRow {
    catalog: Vec<u8>,
    name: Vec<u8>,
    namespace: Option<Vec<u8>>,
    tool: Vec<u8>,
    version: Vec<u8>,
    source: Vec<u8>,
    revision: Vec<u8>,
    digest: Vec<u8>,
    verified_at: Vec<u8>,
    installed_at: Vec<u8>,
}

impl StoredRow {
    fn read(row: &Row<'_>) -> cw_sqlite::rusqlite::Result<Self> {
        Ok(Self {
            catalog: raw_text(row, 0)?,
            name: raw_text(row, 1)?,
            namespace: nullable_text(row, 2)?,
            tool: raw_text(row, 3)?,
            version: raw_text(row, 4)?,
            source: raw_text(row, 5)?,
            revision: raw_text(row, 6)?,
            digest: raw_text(row, 7)?,
            verified_at: raw_text(row, 8)?,
            installed_at: raw_text(row, 9)?,
        })
    }

    /// The install this row holds, or the bad record it is isolated as.
    fn into_install(self, db: &Path) -> std::result::Result<PluginInstall, BadRecord> {
        let key = format!(
            "{}/{}",
            String::from_utf8_lossy(&self.catalog),
            String::from_utf8_lossy(&self.name)
        );
        let bad = |field: &'static str, detail: String| BadRecord {
            path: db.to_path_buf(),
            locator: RecordLocator::Key(key.clone()),
            reason: BadRecordReason::InvalidField { field, detail },
        };
        let text = |field: &'static str, bytes: Vec<u8>| {
            String::from_utf8(bytes).map_err(|err| bad(field, err.to_string()))
        };
        let namespace = self
            .namespace
            .ok_or_else(|| bad("namespace", String::from("it is empty")))?;
        Ok(PluginInstall {
            catalog: CatalogName::from_str(&text("catalog", self.catalog)?)
                .map_err(|err| bad("catalog", err.to_string()))?,
            name: PluginName::from_str(&text("name", self.name)?)
                .map_err(|err| bad("name", err.to_string()))?,
            namespace: PluginName::from_str(&text("namespace", namespace)?)
                .map_err(|err| bad("namespace", err.to_string()))?,
            tool: Tool::from_str(&text("tool", self.tool)?)
                .map_err(|err| bad("tool", err.to_string()))?,
            version: Version::from_str(&text("version", self.version)?)
                .map_err(|err| bad("version", err.to_string()))?,
            source: text("source", self.source)?,
            revision: text("revision", self.revision)?,
            digest: Digest::from_str(&text("digest", self.digest)?)
                .map_err(|err| bad("digest", err.to_string()))?,
            verified_at: parse_time(&text("verified_at", self.verified_at)?)
                .map_err(|detail| bad("verified_at", detail))?,
            installed_at: parse_time(&text("installed_at", self.installed_at)?)
                .map_err(|detail| bad("installed_at", detail))?,
        })
    }
}

/// The first bad row, for a write's refusal.
pub(crate) fn first_bad(conn: &Connection, path: &Path) -> Result<Option<BadRecord>> {
    Ok(bad(all_rows(conn, path)?).into_iter().next())
}

fn bad(rows: Vec<std::result::Result<PluginInstall, BadRecord>>) -> Vec<BadRecord> {
    rows.into_iter()
        .filter_map(std::result::Result::err)
        .collect()
}

/// Every row, each an install or the bad record it was isolated as.
fn all_rows(
    conn: &Connection,
    path: &Path,
) -> Result<Vec<std::result::Result<PluginInstall, BadRecord>>> {
    let action = "read the plugin installs in";
    let mut statement = conn
        .prepare_cached(&format!(
            "SELECT {COLUMNS} FROM plugin_install ORDER BY catalog, name"
        ))
        .map_err(|err| sqlite(action, path, err))?;
    let rows = statement
        .query_map((), StoredRow::read)
        .map_err(|err| sqlite(action, path, err))?;
    rows.map(|row| {
        row.map(|row| row.into_install(path))
            .map_err(|err| sqlite(action, path, err))
    })
    .collect()
}
