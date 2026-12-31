//! The `catalog` table's schema steps, one named item per step. Each is
//! listed once, in order, in `super::MIGRATIONS`; a step defined here is
//! never edited after it ships.

use cw_sqlite::Step;

/// Version 11: the `catalog` table, a plugin catalog this machine knows
/// (the official one once fetched, or one the user added), and the commit
/// last fetched.
pub(crate) const CREATE_CATALOG: Step = Step::sql(
    "CREATE TABLE catalog (
        name       TEXT PRIMARY KEY CHECK (length(name) > 0),
        url        TEXT NOT NULL,
        origin     TEXT NOT NULL CHECK (origin IN ('official', 'third-party')),
        revision   TEXT,
        added_at   TEXT NOT NULL,
        fetched_at TEXT
    ) STRICT;",
);
