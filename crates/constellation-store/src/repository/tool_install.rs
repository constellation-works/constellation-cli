//! The tool installs repository: rows of the `tool_install` table.
//!
//! This module holds the table's SQL and the mapping between a row and
//! [`ToolInstall`]; the database itself is the driver's
//! (`crate::driver::sqlite`). It returns owned values: nothing borrowed from
//! a connection or a row leaves it.

use cw_sqlite::rusqlite::{Connection, params};
use std::path::{Path, PathBuf};

use super::row::{self, Fields};
use crate::contract::{Tool, ToolInstall};
use crate::error::{BadRecord, Result};

/// Every column, in the order the query reads them.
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
        Ok(row::valid(all_rows(conn, self.path)?))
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
        Ok(row::bad(all_rows(conn, self.path)?))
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
        let removed = row::execute(
            self.conn,
            self.path,
            action,
            "DELETE FROM tool_install WHERE tool = ?1",
            params![tool.name()],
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
    Ok(super::rejected("tool_install", all_rows(conn, path)?))
}

fn all_rows(
    conn: &Connection,
    path: &Path,
) -> Result<Vec<std::result::Result<ToolInstall, BadRecord>>> {
    let raws = row::select(
        conn,
        path,
        "read the tool installs in",
        &format!("SELECT {COLUMNS} FROM tool_install ORDER BY tool"),
        (),
        8,
    )?;
    let mut installs: Vec<_> = raws
        .into_iter()
        .map(|raw| {
            let mut fields = Fields::new(raw, path, 0);
            let tool = fields.parsed(0, "tool")?;
            let version = fields.parsed(1, "version")?;
            let digest = fields.parsed(3, "digest")?;
            let previous_version = fields.opt_parsed(6, "previous_version")?;
            let installed_at = fields.time(7, "installed_at")?;
            Ok(ToolInstall {
                tool,
                version,
                path: PathBuf::from(fields.text(2, "path")?),
                digest,
                source_url: fields.text(4, "source_url")?,
                verified_by: fields.text(5, "verified_by")?,
                previous_version,
                installed_at,
            })
        })
        .collect();
    installs.sort_by_key(|install| install.as_ref().map(|install| install.tool).ok());
    Ok(installs)
}

fn put(conn: &Connection, path: &Path, install: &ToolInstall) -> Result<()> {
    let installed_at = row::timestamp(install.installed_at)?;
    let action = "store a tool install in";
    row::execute(
        conn,
        path,
        action,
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
        params![
            install.tool.name(),
            install.version.to_string(),
            install.path.to_string_lossy(),
            install.digest.to_string(),
            install.source_url,
            install.verified_by,
            install.previous_version.as_ref().map(ToString::to_string),
            installed_at,
        ],
    )?;
    Ok(())
}
