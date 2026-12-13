//! The `orbit_binding` table's schema steps, one named item per step. Each
//! is listed once, in order, in `super::MIGRATIONS`; a step defined here is
//! never edited after it ships.

use cw_sqlite::Step;

/// Version 2: the `orbit_binding` table, this machine's Orbit workspace
/// (`ws_<name>`) for one workspace. It lives only in the registry and is
/// found again by asking Orbit which workspace sits at the path; it is never
/// a key.
pub(crate) const CREATE_ORBIT_BINDING: Step = Step::sql(
    "CREATE TABLE orbit_binding (
        workspace_id    TEXT PRIMARY KEY REFERENCES workspace (id) ON DELETE CASCADE,
        orbit_workspace TEXT NOT NULL UNIQUE CHECK (length(orbit_workspace) > 0),
        bound_at        TEXT NOT NULL
    ) STRICT;",
);
