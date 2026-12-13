//! The `label` table's schema steps, one named item per step. Each is listed
//! once, in order, in `super::MIGRATIONS`; a step defined here is never
//! edited after it ships.

use cw_sqlite::Step;

/// Version 7: the `label` table, free `key=value` metadata on a workspace.
pub(crate) const CREATE_LABEL: Step = Step::sql(
    "CREATE TABLE label (
        workspace_id TEXT NOT NULL REFERENCES workspace (id) ON DELETE CASCADE,
        key          TEXT NOT NULL CHECK (length(key) > 0),
        value        TEXT NOT NULL,
        PRIMARY KEY (workspace_id, key)
    ) STRICT;",
);
