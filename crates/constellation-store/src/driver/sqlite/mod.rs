//! The database: where it lives and how long a call waits for it,
//! handed out as one `cw_sqlite::Db` over the steps in [`schema`].
//!
//! The kit's `cw_sqlite` is the mechanism (private files, WAL, one
//! `IMMEDIATE` write transaction, a read-only reader, versioned migrations);
//! this driver holds only what is this project's: the file name here and the
//! schema steps in `schema/`. It runs no record's query: each record's SQL and
//! row mapping live in its repository under `crate::repository`; the one read
//! it makes is the damage probe in `damage`.

mod damage;
mod schema;

use cw_sqlite::Db;
use std::path::Path;
use std::time::Duration;

pub(crate) use damage::find as find_damage;

/// The database's file name under the data directory. SQLite keeps
/// its `-wal` and `-shm` files beside it.
pub(crate) const STORE_FILE: &str = "registry.db";

/// The store format this build writes: the number of schema steps.
#[must_use]
pub fn current_format() -> u32 {
    u32::try_from(schema::MIGRATIONS.len()).unwrap_or(u32::MAX)
}

/// The database under `root`, waiting up to `lock_wait` for another
/// connection. Opens nothing: each read or write opens its own connection.
pub(crate) fn open(root: &Path, lock_wait: Duration) -> Db {
    Db::new(root.join(STORE_FILE), schema::MIGRATIONS).lock_wait(lock_wait)
}
