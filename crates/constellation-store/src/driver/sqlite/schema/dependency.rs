//! The `dependency` table's schema steps, one named item per step. Each is
//! listed once, in order, in `super::MIGRATIONS`; a step defined here is
//! never edited after it ships.

use cw_sqlite::Step;

/// Version 6: the `dependency` table, one workspace needing another, by id.
/// The cycle check runs in the write that adds a row.
pub(crate) const CREATE_DEPENDENCY: Step = Step::sql(
    "CREATE TABLE dependency (
        workspace_id TEXT NOT NULL REFERENCES workspace (id) ON DELETE CASCADE,
        depends_on   TEXT NOT NULL REFERENCES workspace (id) ON DELETE CASCADE,
        PRIMARY KEY (workspace_id, depends_on),
        CHECK (workspace_id <> depends_on)
    ) STRICT;",
);
