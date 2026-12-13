//! The `workspace_tool` table's schema steps, one named item per step. Each
//! is listed once, in order, in `super::MIGRATIONS`; a step defined here is
//! never edited after it ships.

use cw_sqlite::Step;

/// Version 9: the `workspace_tool` table, a tool a workspace uses and
/// whether its workspace step is done.
pub(crate) const CREATE_WORKSPACE_TOOL: Step = Step::sql(
    "CREATE TABLE workspace_tool (
        workspace_id TEXT NOT NULL REFERENCES workspace (id) ON DELETE CASCADE,
        tool         TEXT NOT NULL CHECK (tool IN ('orbit', 'canon', 'scribe', 'formation')),
        state        TEXT NOT NULL CHECK (state IN ('pending', 'ready')),
        PRIMARY KEY (workspace_id, tool)
    ) STRICT;",
);
