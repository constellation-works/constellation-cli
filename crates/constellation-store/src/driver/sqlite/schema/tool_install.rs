//! The `tool_install` table's schema steps, one named item per step. Each is
//! listed once, in order, in `super::MIGRATIONS`; a step defined here is
//! never edited after it ships.

use cw_sqlite::Step;

/// Version 10: the `tool_install` table, the version of a tool this CLI
/// installed and links from `bin/`. It is an index: ownership is the
/// receipt beside the binary, and the row is rebuilt from the receipts.
pub(crate) const CREATE_TOOL_INSTALL: Step = Step::sql(
    "CREATE TABLE tool_install (
        tool             TEXT PRIMARY KEY CHECK (tool IN ('orbit', 'canon', 'scribe', 'formation')),
        version          TEXT NOT NULL CHECK (length(version) > 0),
        path             TEXT NOT NULL CHECK (substr(path, 1, 1) = '/'),
        digest           TEXT NOT NULL CHECK (
            length(digest) = 71 AND substr(digest, 1, 7) = 'sha256:'
        ),
        source_url       TEXT NOT NULL,
        verified_by      TEXT NOT NULL,
        previous_version TEXT,
        installed_at     TEXT NOT NULL
    ) STRICT;",
);
