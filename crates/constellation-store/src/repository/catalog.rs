//! The catalogs repository: rows of the `catalog` table.
//!
//! This module holds the table's SQL and the mapping between a row and
//! [`Catalog`]; the database itself is the driver's
//! (`crate::driver::sqlite`). It returns owned values: nothing borrowed from
//! a connection or a row leaves it.

use cw_sqlite::rusqlite::{Connection, Row, params};
use std::path::Path;
use std::str::FromStr;
use time::OffsetDateTime;

use super::row::{nullable_text, raw_text, sqlite, timestamp};
use crate::contract::{Catalog, CatalogName, CatalogOrigin};
use crate::error::{BadRecord, BadRecordReason, RecordLocator, Result};

/// Every column, in the order [`StoredRow::read`] reads them.
const COLUMNS: &str = "name, url, origin, revision, added_at, fetched_at";

/// Catalogs as one read saw them. A store that does not exist yet has no
/// connection and reads as empty.
#[derive(Clone, Copy, Debug)]
pub struct Catalogs<'a> {
    conn: Option<&'a Connection>,
    path: &'a Path,
}

impl<'a> Catalogs<'a> {
    pub(crate) fn new(conn: Option<&'a Connection>, path: &'a Path) -> Self {
        Self { conn, path }
    }

    /// Every valid catalog, in name order.
    ///
    /// # Errors
    ///
    /// The store's typed `Error` when the query fails, translated into
    /// `cw_base::Error`.
    pub fn all(&self) -> std::result::Result<Vec<Catalog>, cw_base::Error> {
        let Some(conn) = self.conn else {
            return Ok(Vec::new());
        };
        Ok(all_rows(conn, self.path)?
            .into_iter()
            .filter_map(std::result::Result::ok)
            .collect())
    }

    /// The valid catalog named `name`, if any.
    ///
    /// # Errors
    ///
    /// As for [`Catalogs::all`].
    pub fn get(&self, name: &CatalogName) -> std::result::Result<Option<Catalog>, cw_base::Error> {
        Ok(self
            .all()?
            .into_iter()
            .find(|catalog| &catalog.name == name))
    }

    /// Every row that failed validation, isolated from the valid ones
    /// (STD-02 R32).
    ///
    /// # Errors
    ///
    /// As for [`Catalogs::all`].
    pub fn bad_records(&self) -> std::result::Result<Vec<BadRecord>, cw_base::Error> {
        let Some(conn) = self.conn else {
            return Ok(Vec::new());
        };
        Ok(bad(all_rows(conn, self.path)?))
    }
}

/// Catalogs inside one write.
#[derive(Debug)]
pub struct CatalogsMut<'a> {
    conn: &'a Connection,
    path: &'a Path,
}

impl<'a> CatalogsMut<'a> {
    pub(crate) fn new(conn: &'a Connection, path: &'a Path) -> Self {
        Self { conn, path }
    }

    /// Every valid catalog as this write sees it.
    ///
    /// # Errors
    ///
    /// As for [`Catalogs::all`].
    pub fn all(&self) -> std::result::Result<Vec<Catalog>, cw_base::Error> {
        Catalogs::new(Some(self.conn), self.path).all()
    }

    /// The valid catalog named `name` as this write sees it.
    ///
    /// # Errors
    ///
    /// As for [`Catalogs::all`].
    pub fn get(&self, name: &CatalogName) -> std::result::Result<Option<Catalog>, cw_base::Error> {
        Catalogs::new(Some(self.conn), self.path).get(name)
    }

    /// Store `catalog`, replacing the row of its name.
    ///
    /// # Errors
    ///
    /// The store's typed `Error` when the statement fails.
    pub fn put(&mut self, catalog: &Catalog) -> std::result::Result<(), cw_base::Error> {
        let action = "store a catalog in";
        let added_at = timestamp(catalog.added_at)?;
        let fetched_at = match catalog.fetched_at {
            Some(at) => Some(timestamp(at)?),
            None => None,
        };
        self.conn
            .prepare_cached(
                "INSERT INTO catalog (name, url, origin, revision, added_at, fetched_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT (name) DO UPDATE SET
                    url = excluded.url,
                    origin = excluded.origin,
                    revision = excluded.revision,
                    added_at = excluded.added_at,
                    fetched_at = excluded.fetched_at",
            )
            .and_then(|mut statement| {
                statement.execute(params![
                    catalog.name.as_str(),
                    catalog.url,
                    catalog.origin.as_str(),
                    catalog.revision,
                    added_at,
                    fetched_at,
                ])
            })
            .map_err(|err| sqlite(action, self.path, err))?;
        Ok(())
    }

    /// Forget the catalog named `name`; `false` when there was none.
    ///
    /// # Errors
    ///
    /// The store's typed `Error` when the statement fails.
    pub fn delete(&mut self, name: &CatalogName) -> std::result::Result<bool, cw_base::Error> {
        let action = "forget a catalog in";
        let removed = self
            .conn
            .prepare_cached("DELETE FROM catalog WHERE name = ?1")
            .and_then(|mut statement| statement.execute(params![name.as_str()]))
            .map_err(|err| sqlite(action, self.path, err))?;
        Ok(removed > 0)
    }
}

/// One row as SQLite holds it, before the contract types check it.
struct StoredRow {
    name: Vec<u8>,
    url: Vec<u8>,
    origin: Vec<u8>,
    revision: Option<Vec<u8>>,
    added_at: Vec<u8>,
    fetched_at: Option<Vec<u8>>,
}

impl StoredRow {
    fn read(row: &Row<'_>) -> cw_sqlite::rusqlite::Result<Self> {
        Ok(Self {
            name: raw_text(row, 0)?,
            url: raw_text(row, 1)?,
            origin: raw_text(row, 2)?,
            revision: nullable_text(row, 3)?,
            added_at: raw_text(row, 4)?,
            fetched_at: nullable_text(row, 5)?,
        })
    }

    /// The catalog this row holds, or the bad record it is isolated as.
    fn into_catalog(self, db: &Path) -> std::result::Result<Catalog, BadRecord> {
        let key = String::from_utf8_lossy(&self.name).into_owned();
        let bad = |field: &'static str, detail: String| BadRecord {
            path: db.to_path_buf(),
            locator: RecordLocator::Key(key.clone()),
            reason: BadRecordReason::InvalidField { field, detail },
        };
        let text = |field: &'static str, bytes: Vec<u8>| {
            String::from_utf8(bytes).map_err(|err| bad(field, err.to_string()))
        };
        let time = |field: &'static str, bytes: Vec<u8>| {
            super::row::parse_time(&text(field, bytes)?).map_err(|detail| bad(field, detail))
        };
        let name = CatalogName::from_str(&text("name", self.name)?)
            .map_err(|err| bad("name", err.to_string()))?;
        let origin = CatalogOrigin::from_str(&text("origin", self.origin)?)
            .map_err(|err| bad("origin", err.to_string()))?;
        let revision = match self.revision {
            Some(bytes) => Some(text("revision", bytes)?),
            None => None,
        };
        let fetched_at: Option<OffsetDateTime> = match self.fetched_at {
            Some(bytes) => Some(time("fetched_at", bytes)?),
            None => None,
        };
        Ok(Catalog {
            name,
            url: text("url", self.url)?,
            origin,
            revision,
            added_at: time("added_at", self.added_at)?,
            fetched_at,
        })
    }
}

/// The first bad row, for a write's refusal.
pub(crate) fn first_bad(conn: &Connection, path: &Path) -> Result<Option<BadRecord>> {
    Ok(bad(all_rows(conn, path)?).into_iter().next())
}

fn bad(rows: Vec<std::result::Result<Catalog, BadRecord>>) -> Vec<BadRecord> {
    rows.into_iter()
        .filter_map(std::result::Result::err)
        .collect()
}

/// Every row, each a catalog or the bad record it was isolated as.
fn all_rows(
    conn: &Connection,
    path: &Path,
) -> Result<Vec<std::result::Result<Catalog, BadRecord>>> {
    let action = "read the catalogs in";
    let mut statement = conn
        .prepare_cached(&format!("SELECT {COLUMNS} FROM catalog ORDER BY name"))
        .map_err(|err| sqlite(action, path, err))?;
    let rows = statement
        .query_map((), StoredRow::read)
        .map_err(|err| sqlite(action, path, err))?;
    rows.map(|row| {
        row.map(|row| row.into_catalog(path))
            .map_err(|err| sqlite(action, path, err))
    })
    .collect()
}
