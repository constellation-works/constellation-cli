//! The `membership` table's schema steps, one named item per step. Each is
//! listed once, in order, in `super::MIGRATIONS`; a step defined here is
//! never edited after it ships.

use cw_sqlite::Step;

/// Version 5: the `membership` table, a node in a Hub. A node has one Hub
/// (`node_id` is unique) and is never its own Hub. The check that no Hub
/// becomes its own ancestor runs in the write that adds a row.
pub(crate) const CREATE_MEMBERSHIP: Step = Step::sql(
    "CREATE TABLE membership (
        hub_id    TEXT NOT NULL REFERENCES hub (workspace_id) ON DELETE CASCADE,
        node_id   TEXT NOT NULL UNIQUE REFERENCES workspace (id) ON DELETE CASCADE,
        joined_at TEXT NOT NULL,
        PRIMARY KEY (hub_id, node_id),
        CHECK (hub_id <> node_id)
    ) STRICT;",
);
