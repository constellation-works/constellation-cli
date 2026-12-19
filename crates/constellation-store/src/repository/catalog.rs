//! The catalogs repository: rows of the `catalog` table.
//!
//! This module holds the table's SQL and the mapping between a row and
//! [`Catalog`]; the database itself is the driver's
//! (`crate::driver::sqlite`). It returns owned values: nothing borrowed from
//! a connection or a row leaves it.

use cw_sqlite::rusqlite::{Connection, params};
use std::path::Path;

use super::row::{self, Fields};
use crate::contract::{Catalog, CatalogName};
use crate::error::{BadRecord, Result};

/// Every column, in the order the query reads them.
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
        Ok(row::valid(all_rows(conn, self.path)?))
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
        Ok(row::bad(all_rows(conn, self.path)?))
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
        let added_at = row::timestamp(catalog.added_at)?;
        let fetched_at = match catalog.fetched_at {
            Some(at) => Some(row::timestamp(at)?),
            None => None,
        };
        row::execute(
            self.conn,
            self.path,
            action,
            "INSERT INTO catalog (name, url, origin, revision, added_at, fetched_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT (name) DO UPDATE SET
                    url = excluded.url,
                    origin = excluded.origin,
                    revision = excluded.revision,
                    added_at = excluded.added_at,
                    fetched_at = excluded.fetched_at",
            params![
                catalog.name.as_str(),
                catalog.url,
                catalog.origin.as_str(),
                catalog.revision,
                added_at,
                fetched_at,
            ],
        )?;
        Ok(())
    }

    /// Forget the catalog named `name`; `false` when there was none.
    ///
    /// # Errors
    ///
    /// The store's typed `Error` when the statement fails.
    pub fn delete(&mut self, name: &CatalogName) -> std::result::Result<bool, cw_base::Error> {
        let action = "forget a catalog in";
        let removed = row::execute(
            self.conn,
            self.path,
            action,
            "DELETE FROM catalog WHERE name = ?1",
            params![name.as_str()],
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
    Ok(super::rejected("catalog", all_rows(conn, path)?))
}

fn all_rows(
    conn: &Connection,
    path: &Path,
) -> Result<Vec<std::result::Result<Catalog, BadRecord>>> {
    let raws = row::select(
        conn,
        path,
        "read the catalogs in",
        &format!("SELECT {COLUMNS} FROM catalog ORDER BY name"),
        (),
        6,
    )?;
    Ok(raws
        .into_iter()
        .map(|raw| {
            let mut fields = Fields::new(raw, path, 0);
            let name = fields.parsed(0, "name")?;
            let origin = fields.parsed(2, "origin")?;
            let revision = fields.opt_text(3, "revision")?;
            let fetched_at = fields.opt_time(5, "fetched_at")?;
            Ok(Catalog {
                name,
                url: fields.text(1, "url")?,
                origin,
                revision,
                added_at: fields.time(4, "added_at")?,
                fetched_at,
            })
        })
        .collect())
}
