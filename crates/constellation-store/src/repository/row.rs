//! What the catalog and plugin-install repositories share about a row:
//! reading text as raw bytes, so a malformed row becomes a bad record
//! rather than failing the query (STD-02 R32), and timestamps as RFC 3339.

use cw_sqlite::rusqlite::Row;
use cw_sqlite::rusqlite::types::ValueRef;
use std::path::Path;
use time::format_description::well_known::Rfc3339;
use time::{OffsetDateTime, UtcOffset};

use crate::error::Error;

/// The text in column `index`, as bytes.
pub(super) fn raw_text(row: &Row<'_>, index: usize) -> cw_sqlite::rusqlite::Result<Vec<u8>> {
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

/// The text in column `index`, as bytes, or `None` for a null.
pub(super) fn nullable_text(
    row: &Row<'_>,
    index: usize,
) -> cw_sqlite::rusqlite::Result<Option<Vec<u8>>> {
    match row.get_ref(index)? {
        ValueRef::Null => Ok(None),
        ValueRef::Integer(_) | ValueRef::Real(_) | ValueRef::Text(_) | ValueRef::Blob(_) => {
            raw_text(row, index).map(Some)
        }
    }
}

/// `at` as the registry writes a time: RFC 3339 in UTC.
pub(super) fn rfc3339(at: OffsetDateTime) -> Result<String, Error> {
    at.to_offset(UtcOffset::UTC)
        .format(&Rfc3339)
        .map_err(|source| Error::Timestamp { source })
}

/// A time the registry wrote.
pub(super) fn parse_time(text: &str) -> Result<OffsetDateTime, String> {
    OffsetDateTime::parse(text, &Rfc3339).map_err(|err| err.to_string())
}

/// A failed statement, as the store's error.
pub(super) fn sqlite(action: &'static str, path: &Path, err: cw_sqlite::rusqlite::Error) -> Error {
    Error::Sqlite(cw_sqlite::Error::sqlite(action, path, err))
}
