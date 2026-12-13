//! The `division` table's schema steps, one named item per step. Each is
//! listed once, in order, in `super::MIGRATIONS`; a step defined here is
//! never edited after it ships.

use cw_sqlite::Step;

/// Version 3: the `division` table, a name shared by several Hubs: one to
/// eight lowercase letters or digits.
pub(crate) const CREATE_DIVISION: Step = Step::sql(
    "CREATE TABLE division (
        name        TEXT PRIMARY KEY CHECK (
            length(name) BETWEEN 1 AND 8 AND name NOT GLOB '*[^a-z0-9]*'
        ),
        description TEXT
    ) STRICT;",
);
