//! The tool installs repository: rows of the `tool_install` table.
//!
//! This module holds the table's SQL and the mapping between a row and
//! [`ToolInstall`]; the database itself is the driver's
//! (`crate::driver::sqlite`). It returns owned values: nothing borrowed from
//! a connection or a row leaves it.

use cw_sqlite::rusqlite::types::ValueRef;
use cw_sqlite::rusqlite::{Connection, Row, params};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use time::format_description::well_known::Rfc3339;
use time::{OffsetDateTime, UtcOffset};

use crate::contract::{Digest, Tool, ToolInstall, Version};
use crate::error::{BadRecord, BadRecordReason, Error, RecordLocator, Result};

/// Every column, in the order [`StoredRow::read`] reads them.
const COLUMNS: &str = "tool, version, path, digest, source_url, verified_by, previous_version, \
                       installed_at";

/// Tool installs as one read saw them. A store that does not exist yet has
/// no connection and reads as empty.
#[derive(Clone, Copy, Debug)]
pub struct ToolInstalls<'a> {
    conn: Option<&'a Connection>,
    path: &'a Path,
}

impl<'a> ToolInstalls<'a> {
    pub(crate) fn new(conn: Option<&'a Connection>, path: &'a Path) -> Self {
        Self { conn, path }
    }

    /// Every valid install, in tool order.
    ///
    /// # Errors
    ///
    /// The store's typed `Error` when the query fails, translated into
    /// `cw_base::Error`.
    pub fn all(&self) -> std::result::Result<Vec<ToolInstall>, cw_base::Error> {
        let Some(conn) = self.conn else {
            return Ok(Vec::new());
        };
        Ok(all_rows(conn, self.path)?
            .into_iter()
            .filter_map(std::result::Result::ok)
            .collect())
    }

    /// The valid install of `tool`, if any.
    ///
    /// # Errors
    ///
    /// As for [`ToolInstalls::all`].
    pub fn get(&self, tool: Tool) -> std::result::Result<Option<ToolInstall>, cw_base::Error> {
        Ok(self.all()?.into_iter().find(|install| install.tool == tool))
    }

    /// Every row that failed validation, isolated from the valid ones
    /// (STD-02 R32).
    ///
    /// # Errors
    ///
    /// As for [`ToolInstalls::all`].
    pub fn bad_records(&self) -> std::result::Result<Vec<BadRecord>, cw_base::Error> {
        let Some(conn) = self.conn else {
            return Ok(Vec::new());
        };
        Ok(bad(all_rows(conn, self.path)?))
    }
}

/// Tool installs inside one write.
#[derive(Debug)]
pub struct ToolInstallsMut<'a> {
    conn: &'a Connection,
    path: &'a Path,
}

impl<'a> ToolInstallsMut<'a> {
    pub(crate) fn new(conn: &'a Connection, path: &'a Path) -> Self {
        Self { conn, path }
    }

    /// The valid install of `tool` as this write sees it.
    ///
    /// # Errors
    ///
    /// As for [`ToolInstalls::all`].
    pub fn get(&self, tool: Tool) -> std::result::Result<Option<ToolInstall>, cw_base::Error> {
        ToolInstalls::new(Some(self.conn), self.path).get(tool)
    }

    /// Store `install`, replacing the row of its tool.
    ///
    /// # Errors
    ///
    /// The store's typed `Error` when the statement fails.
    pub fn put(&mut self, install: &ToolInstall) -> std::result::Result<(), cw_base::Error> {
        Ok(put(self.conn, self.path, install)?)
    }

    /// Forget the install of `tool`; `false` when there was none.
    ///
    /// # Errors
    ///
    /// The store's typed `Error` when the statement fails.
    pub fn delete(&mut self, tool: Tool) -> std::result::Result<bool, cw_base::Error> {
        let action = "forget a tool install in";
        let removed = self
            .conn
            .prepare_cached("DELETE FROM tool_install WHERE tool = ?1")
            .and_then(|mut statement| statement.execute(params![tool.name()]))
            .map_err(|err| sqlite(action, self.path, err))?;
        Ok(removed > 0)
    }
}

/// One row as SQLite holds it, before the contract types check it. Text is
/// read as raw bytes, so a malformed row becomes a [`BadRecord`] rather
/// than failing the query (STD-02 R32).
struct StoredRow {
    tool: Vec<u8>,
    version: Vec<u8>,
    path: Vec<u8>,
    digest: Vec<u8>,
    source_url: Vec<u8>,
    verified_by: Vec<u8>,
    previous_version: Option<Vec<u8>>,
    installed_at: Vec<u8>,
}

impl StoredRow {
    fn read(row: &Row<'_>) -> cw_sqlite::rusqlite::Result<Self> {
        Ok(Self {
            tool: raw_text(row, 0)?,
            version: raw_text(row, 1)?,
            path: raw_text(row, 2)?,
            digest: raw_text(row, 3)?,
            source_url: raw_text(row, 4)?,
            verified_by: raw_text(row, 5)?,
            previous_version: match row.get_ref(6)? {
                ValueRef::Null => None,
                ValueRef::Integer(_)
                | ValueRef::Real(_)
                | ValueRef::Text(_)
                | ValueRef::Blob(_) => Some(raw_text(row, 6)?),
            },
            installed_at: raw_text(row, 7)?,
        })
    }

    /// The install this row holds, or the bad record it is isolated as.
    fn into_install(self, db: &Path) -> std::result::Result<ToolInstall, BadRecord> {
        let key = String::from_utf8_lossy(&self.tool).into_owned();
        let bad = |field: &'static str, detail: String| BadRecord {
            path: db.to_path_buf(),
            locator: RecordLocator::Key(key.clone()),
            reason: BadRecordReason::InvalidField { field, detail },
        };
        let text = |field: &'static str, bytes: Vec<u8>| {
            String::from_utf8(bytes).map_err(|err| bad(field, err.to_string()))
        };
        let tool = Tool::from_str(&text("tool", self.tool)?)
            .map_err(|err| bad("tool", err.to_string()))?;
        let version = Version::from_str(&text("version", self.version)?)
            .map_err(|err| bad("version", err.to_string()))?;
        let digest = Digest::from_str(&text("digest", self.digest)?)
            .map_err(|err| bad("digest", err.to_string()))?;
        let previous_version = match self.previous_version {
            Some(bytes) => Some(
                Version::from_str(&text("previous_version", bytes)?)
                    .map_err(|err| bad("previous_version", err.to_string()))?,
            ),
            None => None,
        };
        let installed_at =
            OffsetDateTime::parse(&text("installed_at", self.installed_at)?, &Rfc3339)
                .map_err(|err| bad("installed_at", err.to_string()))?;
        Ok(ToolInstall {
            tool,
            version,
            path: PathBuf::from(text("path", self.path)?),
            digest,
            source_url: text("source_url", self.source_url)?,
            verified_by: text("verified_by", self.verified_by)?,
            previous_version,
            installed_at,
        })
    }
}

/// The first bad row, for a write's refusal.
pub(crate) fn first_bad(conn: &Connection, path: &Path) -> Result<Option<BadRecord>> {
    Ok(bad(all_rows(conn, path)?).into_iter().next())
}

fn bad(rows: Vec<std::result::Result<ToolInstall, BadRecord>>) -> Vec<BadRecord> {
    rows.into_iter()
        .filter_map(std::result::Result::err)
        .collect()
}

/// Every row, each an install or the bad record it was isolated as.
fn all_rows(
    conn: &Connection,
    path: &Path,
) -> Result<Vec<std::result::Result<ToolInstall, BadRecord>>> {
    let action = "read the tool installs in";
    let mut statement = conn
        .prepare_cached(&format!("SELECT {COLUMNS} FROM tool_install ORDER BY tool"))
        .map_err(|err| sqlite(action, path, err))?;
    let rows = statement
        .query_map((), StoredRow::read)
        .map_err(|err| sqlite(action, path, err))?;
    let mut installs: Vec<_> = rows
        .map(|row| {
            row.map(|row| row.into_install(path))
                .map_err(|err| sqlite(action, path, err))
        })
        .collect::<Result<_>>()?;
    installs.sort_by_key(|install| install.as_ref().map(|install| install.tool).ok());
    Ok(installs)
}

fn put(conn: &Connection, path: &Path, install: &ToolInstall) -> Result<()> {
    let installed_at = install
        .installed_at
        .to_offset(UtcOffset::UTC)
        .format(&Rfc3339)
        .map_err(|source| Error::Timestamp { source })?;
    let action = "store a tool install in";
    conn.prepare_cached(
        "INSERT INTO tool_install (
            tool, version, path, digest, source_url, verified_by, previous_version, installed_at
         )
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         ON CONFLICT (tool) DO UPDATE SET
            version = excluded.version,
            path = excluded.path,
            digest = excluded.digest,
            source_url = excluded.source_url,
            verified_by = excluded.verified_by,
            previous_version = excluded.previous_version,
            installed_at = excluded.installed_at",
    )
    .and_then(|mut statement| {
        statement.execute(params![
            install.tool.name(),
            install.version.to_string(),
            install.path.to_string_lossy(),
            install.digest.to_string(),
            install.source_url,
            install.verified_by,
            install.previous_version.as_ref().map(ToString::to_string),
            installed_at,
        ])
    })
    .map_err(|err| sqlite(action, path, err))?;
    Ok(())
}

fn sqlite(action: &'static str, path: &Path, err: cw_sqlite::rusqlite::Error) -> Error {
    Error::Sqlite(cw_sqlite::Error::sqlite(action, path, err))
}

fn raw_text(row: &Row<'_>, index: usize) -> cw_sqlite::rusqlite::Result<Vec<u8>> {
    match row.get_ref(index)? {
        ValueRef::Text(bytes) => Ok(bytes.to_vec()),
        other @ (ValueRef::Null | ValueRef::Integer(_) | ValueRef::Real(_) | ValueRef::Blob(_)) => {
            Err(cw_sqlite::rusqlite::Error::InvalidColumnType(
                index,
                String::from("text"),
                other.data_type(),
            ))
        }
    }
}
