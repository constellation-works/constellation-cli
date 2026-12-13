//! The `workspace` table's schema steps, one named item per step. Each is
//! listed once, in order, in `super::MIGRATIONS`; a step defined here is
//! never edited after it ships.

use cw_sqlite::Step;

/// Version 1: the `workspace` table, one row per workspace this machine
/// knows, keyed on its Constellation id (`cws_` and a 26-character ULID).
/// Name and path are unique across the registry; the path is absolute.
/// `template` and `template_digest` are both set, for a workspace `init`
/// made from a template, or both null.
pub(crate) const CREATE_WORKSPACE: Step = Step::sql(
    "CREATE TABLE workspace (
        id              TEXT PRIMARY KEY CHECK (length(id) = 30 AND substr(id, 1, 4) = 'cws_'),
        name            TEXT NOT NULL UNIQUE CHECK (length(name) BETWEEN 1 AND 64),
        path            TEXT NOT NULL UNIQUE CHECK (substr(path, 1, 1) = '/'),
        remote          TEXT,
        branch          TEXT NOT NULL CHECK (length(branch) > 0),
        description     TEXT,
        origin          TEXT NOT NULL CHECK (origin IN ('init', 'register')),
        state           TEXT NOT NULL CHECK (state IN ('pending', 'ready')),
        template        TEXT,
        template_digest TEXT CHECK (
            template_digest IS NULL
            OR (length(template_digest) = 71 AND substr(template_digest, 1, 7) = 'sha256:')
        ),
        created_at      TEXT NOT NULL,
        updated_at      TEXT NOT NULL,
        CHECK ((template IS NULL) = (template_digest IS NULL))
    ) STRICT;",
);
