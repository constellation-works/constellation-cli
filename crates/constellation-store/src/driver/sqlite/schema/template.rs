//! The `template` table's schema steps, one named item per step. Each is
//! listed once, in order, in `super::MIGRATIONS`; a step defined here is
//! never edited after it ships.

use cw_sqlite::Step;

/// Version 8: the `template` table, a registered template pointing at its
/// snapshot (`templates/sha256-<digest>/`). `revision` is the full commit a
/// Git source was pinned to, null for a directory; `reference` is the name
/// it was resolved from, such as a branch. Built-in templates have no row.
pub(crate) const CREATE_TEMPLATE: Step = Step::sql(
    "CREATE TABLE template (
        name          TEXT PRIMARY KEY CHECK (length(name) > 0),
        kind          TEXT NOT NULL CHECK (kind IN ('hub', 'node')),
        source        TEXT NOT NULL,
        subdir        TEXT,
        reference     TEXT,
        revision      TEXT CHECK (revision IS NULL OR length(revision) IN (40, 64)),
        digest        TEXT NOT NULL CHECK (
            length(digest) = 71 AND substr(digest, 1, 7) = 'sha256:'
        ),
        summary       TEXT,
        registered_at TEXT NOT NULL
    ) STRICT;",
);
