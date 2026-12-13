//! The `plugin_install` table's schema steps, one named item per step. Each
//! is listed once, in order, in `super::MIGRATIONS`; a step defined here is
//! never edited after it ships.

use cw_sqlite::Step;

/// Version 12: the `plugin_install` table, a plugin this CLI handed to a
/// tool after verifying its digest. Not rebuilt: the tool still lists it.
pub(crate) const CREATE_PLUGIN_INSTALL: Step = Step::sql(
    "CREATE TABLE plugin_install (
        catalog      TEXT NOT NULL,
        name         TEXT NOT NULL,
        tool         TEXT NOT NULL CHECK (tool IN ('orbit', 'canon', 'scribe', 'formation')),
        version      TEXT NOT NULL,
        source       TEXT NOT NULL,
        revision     TEXT NOT NULL,
        digest       TEXT NOT NULL CHECK (
            length(digest) = 71 AND substr(digest, 1, 7) = 'sha256:'
        ),
        verified_at  TEXT NOT NULL,
        installed_at TEXT NOT NULL,
        PRIMARY KEY (catalog, name)
    ) STRICT;",
);

/// Version 13: the namespace the tool knows a plugin by, which its removal
/// and upgrade name. Null only in a row written before this step, which no
/// release ever wrote; the repository reads such a row as a bad record.
pub(crate) const ADD_PLUGIN_INSTALL_NAMESPACE: Step = Step::sql(
    "ALTER TABLE plugin_install ADD COLUMN namespace TEXT
        CHECK (namespace IS NULL OR length(namespace) > 0);",
);
