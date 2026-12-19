//! What the record repositories share about a row: reading its text as raw
//! bytes, so a malformed row becomes a bad record rather than failing the
//! query (STD-02 R32), timestamps as RFC 3339, and the store's error for a
//! failed statement.

use cw_sqlite::rusqlite::types::ValueRef;
use cw_sqlite::rusqlite::{Connection, Params, Row};
use std::path::Path;
use std::str::FromStr;
use time::format_description::well_known::Rfc3339;
use time::{OffsetDateTime, UtcOffset};

use crate::error::{BadRecord, BadRecordReason, Error, RecordLocator, Result};

struct Cell {
    bytes: Vec<u8>,
    non_text: Option<&'static str>,
}

/// One stored row's columns, as raw text, before the contract types check
/// them.
pub(crate) struct Raw {
    cells: Vec<Option<Cell>>,
}

impl Raw {
    /// Every column of `row`, `count` of them.
    pub(crate) fn read(row: &Row<'_>, count: usize) -> cw_sqlite::rusqlite::Result<Self> {
        let mut cells = Vec::with_capacity(count);
        for index in 0..count {
            let (bytes, non_text) = match row.get_ref(index)? {
                ValueRef::Null => {
                    cells.push(None);
                    continue;
                }
                ValueRef::Text(bytes) => (bytes.to_vec(), None),
                ValueRef::Blob(bytes) => (bytes.to_vec(), Some("blob")),
                ValueRef::Integer(value) => (value.to_string().into_bytes(), Some("integer")),
                ValueRef::Real(value) => (value.to_string().into_bytes(), Some("real")),
            };
            cells.push(Some(Cell { bytes, non_text }));
        }
        Ok(Self { cells })
    }
}

/// Reads one [`Raw`] row into a record, naming the row in a refusal.
pub(crate) struct Fields<'a> {
    raw: Raw,
    db: &'a Path,
    key: String,
}

impl<'a> Fields<'a> {
    /// The fields of `raw`, in the database `db`, its key the text of column
    /// `key_index`.
    pub(crate) fn new(raw: Raw, db: &'a Path, key_index: usize) -> Self {
        Self::with_key(raw, db, &[key_index])
    }

    /// Construct a locator from every column of a composite key.
    pub(crate) fn with_key(raw: Raw, db: &'a Path, indexes: &[usize]) -> Self {
        Self::with_key_joined(raw, db, indexes, ", ")
    }

    /// Construct a locator with a chosen separator between key columns.
    pub(crate) fn with_key_joined(
        raw: Raw,
        db: &'a Path,
        indexes: &[usize],
        separator: &str,
    ) -> Self {
        let key = indexes
            .iter()
            .map(|index| {
                raw.cells
                    .get(*index)
                    .and_then(Option::as_ref)
                    .map(|cell| String::from_utf8_lossy(&cell.bytes).into_owned())
                    .unwrap_or_default()
            })
            .collect::<Vec<_>>()
            .join(separator);
        Self { raw, db, key }
    }

    /// Whether the column is null, without consuming it.
    pub(crate) fn is_null(&self, index: usize) -> bool {
        self.raw.cells.get(index).is_none_or(Option::is_none)
    }

    /// The refusal of `field` for `detail`.
    pub(crate) fn bad(&self, field: &'static str, detail: impl Into<String>) -> BadRecord {
        BadRecord {
            path: self.db.to_path_buf(),
            locator: RecordLocator::Key(self.key.clone()),
            reason: BadRecordReason::InvalidField {
                field,
                detail: detail.into(),
            },
        }
    }

    /// Column `index` as text, or `None` when it is null.
    pub(crate) fn opt_text(
        &mut self,
        index: usize,
        field: &'static str,
    ) -> std::result::Result<Option<String>, BadRecord> {
        match self.raw.cells.get_mut(index).and_then(Option::take) {
            None => Ok(None),
            Some(Cell {
                non_text: Some(kind),
                ..
            }) => Err(self.bad(field, format!("expected text, found {kind}"))),
            Some(Cell {
                bytes,
                non_text: None,
            }) => String::from_utf8(bytes)
                .map(Some)
                .map_err(|err| self.bad(field, err.to_string())),
        }
    }

    /// Column `index` as text, which must not be null.
    pub(crate) fn text(
        &mut self,
        index: usize,
        field: &'static str,
    ) -> std::result::Result<String, BadRecord> {
        self.opt_text(index, field)?
            .ok_or_else(|| self.bad(field, "missing"))
    }

    /// Column `index` parsed by `T`'s `FromStr`.
    pub(crate) fn parsed<T>(
        &mut self,
        index: usize,
        field: &'static str,
    ) -> std::result::Result<T, BadRecord>
    where
        T: FromStr,
        T::Err: std::fmt::Display,
    {
        let text = self.text(index, field)?;
        text.parse()
            .map_err(|err: T::Err| self.bad(field, err.to_string()))
    }

    /// Column `index` parsed by `T`'s `FromStr`, or `None` when it is null.
    pub(crate) fn opt_parsed<T>(
        &mut self,
        index: usize,
        field: &'static str,
    ) -> std::result::Result<Option<T>, BadRecord>
    where
        T: FromStr,
        T::Err: std::fmt::Display,
    {
        match self.opt_text(index, field)? {
            None => Ok(None),
            Some(text) => text
                .parse()
                .map(Some)
                .map_err(|err: T::Err| self.bad(field, err.to_string())),
        }
    }

    /// Column `index` as an RFC 3339 time.
    pub(crate) fn time(
        &mut self,
        index: usize,
        field: &'static str,
    ) -> std::result::Result<OffsetDateTime, BadRecord> {
        let text = self.text(index, field)?;
        OffsetDateTime::parse(&text, &Rfc3339).map_err(|err| self.bad(field, err.to_string()))
    }

    /// Column `index` as an optional RFC 3339 time.
    pub(crate) fn opt_time(
        &mut self,
        index: usize,
        field: &'static str,
    ) -> std::result::Result<Option<OffsetDateTime>, BadRecord> {
        self.opt_text(index, field)?
            .map(|text| {
                OffsetDateTime::parse(&text, &Rfc3339)
                    .map_err(|err| self.bad(field, err.to_string()))
            })
            .transpose()
    }
}

/// Every row `sql` selects, each read as `count` raw columns.
pub(crate) fn select<P: Params>(
    conn: &Connection,
    db: &Path,
    action: &'static str,
    sql: &str,
    params: P,
    count: usize,
) -> Result<Vec<Raw>> {
    let mut statement = conn
        .prepare_cached(sql)
        .map_err(|err| sqlite(action, db, err))?;
    let rows = statement
        .query_map(params, |row| Raw::read(row, count))
        .map_err(|err| sqlite(action, db, err))?;
    rows.map(|row| row.map_err(|err| sqlite(action, db, err)))
        .collect()
}

/// Run one statement that changes rows, returning how many it changed.
pub(crate) fn execute<P: Params>(
    conn: &Connection,
    db: &Path,
    action: &'static str,
    sql: &str,
    params: P,
) -> Result<usize> {
    conn.prepare_cached(sql)
        .and_then(|mut statement| statement.execute(params))
        .map_err(|err| sqlite(action, db, err))
}

/// `time` as the registry writes it: RFC 3339 in UTC.
pub(crate) fn timestamp(time: OffsetDateTime) -> Result<String> {
    time.to_offset(UtcOffset::UTC)
        .format(&Rfc3339)
        .map_err(|source| Error::Timestamp { source })
}

/// The valid records of `rows`.
pub(crate) fn valid<T>(rows: Vec<std::result::Result<T, BadRecord>>) -> Vec<T> {
    rows.into_iter()
        .filter_map(std::result::Result::ok)
        .collect()
}

/// The bad records of `rows`.
pub(crate) fn bad<T>(rows: Vec<std::result::Result<T, BadRecord>>) -> Vec<BadRecord> {
    rows.into_iter()
        .filter_map(std::result::Result::err)
        .collect()
}

/// The store's error for a failed statement.
pub(crate) fn sqlite(action: &'static str, db: &Path, err: cw_sqlite::rusqlite::Error) -> Error {
    Error::Sqlite(cw_sqlite::Error::sqlite(action, db, err))
}
