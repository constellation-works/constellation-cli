//! The `hub` table's schema steps, one named item per step. Each is listed
//! once, in order, in `super::MIGRATIONS`; a step defined here is never
//! edited after it ships.

use cw_sqlite::Step;

/// Version 4: the `hub` table, a workspace that is a Hub, with its division
/// when it has one.
pub(crate) const CREATE_HUB: Step = Step::sql(
    "CREATE TABLE hub (
        workspace_id TEXT PRIMARY KEY REFERENCES workspace (id) ON DELETE CASCADE,
        division     TEXT REFERENCES division (name)
    ) STRICT;",
);
