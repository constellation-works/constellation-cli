# Recovery: home directory and registry

Use this reference to diagnose home directory and registry errors and recover
the selected registry.

## Home directory and registry

For WAL or hot-journal recovery, use the home selected by the failed command
(`--root`, then `CONSTELLATION_ROOT`, then `~/.constellation`). Before running
any step marked **Writes to the selected home**, get explicit approval from
the owner of that Constellation home. Name the exact `<home>/registry.db` path
and describe the planned recovery writes in the approval request.

| Code | Meaning | Fix |
|---|---|---|
| `no_data_dir` | Neither `--root`, `CONSTELLATION_ROOT` nor `HOME` names a home | Pass `--root <dir>` |
| `store_permissions` | The home directory or the registry is open to other users | `chmod 700 <home>` and `chmod 600 <home>/registry.db`, then re-run |
| `store_locked` | Another `constellation` command holds the home directory | Wait for it to finish, then re-run |
| `store_too_new` | The registry was written by a newer `constellation` | Upgrade the CLI; never delete the registry for this |
| `store_corrupt` | The registry cannot be read: it is damaged or is not a database. A strict read reports this code when a nonempty `registry.db-wal` sits beside a registry shorter than two bytes, and when a sidecar is missing and no `registry.db-journal` sits beside the registry — except that with content in `registry.db-wal`, only a file that is not a database reads as `store_corrupt`, and other damage reads as `store_wal_unavailable`. With a journal beside a damaged registry, a missing sidecar is `store_wal_unavailable` instead | Show the user the error; do not delete `registry.db` without their yes |
| `store_bad_record` | One or more registry rows are invalid, so registry writes are refused. Reads still return the valid records, and `status` reports the rejected rows alongside the valid results | Show the user the error, which names the rejected row; do not delete `registry.db` without their yes |
| `config_invalid` | `config.toml` does not parse | Show the user the line the error names; the file is theirs to fix |
| `path_occupied` | Where `init` would write, or a `hub/node update --path` dest taken post-read (same id, different bytes) | Kept; inspect it. Another id is `id_conflict`. Pick another path with their yes |
| `io_error` | A file could not be read or written | Check the path the error names exists and is writable |
| `store_wal_unavailable` | A strict read of a healthy registry whose `registry.db-wal` or `registry.db-shm` is missing, or of a registry whose sidecars both exist but whose write-ahead log cannot be used as it is (the index needs recovery, or a sidecar cannot be read). Also when `registry.db-journal` is present while either sidecar is missing. A zero-byte registry with no nonempty write-ahead log is not this code (it reads as empty). A damaged registry with no `registry.db-journal` beside it and a sidecar missing is `store_corrupt` when it is not a database or `registry.db-wal` is absent or empty, and `store_wal_unavailable` for other damage with content in `registry.db-wal`; the damage check does not run beside a journal | Leave any `registry.db-journal` intact. For a hot (unfinished) journal, follow [Hot rollback journal recovery](#hot-rollback-journal-recovery). **Writes to the selected home.** If the journal is absent or contains only clean residue (such as a zero-header journal left by a committed SQLite `PERSIST`-mode transaction), make any unreadable sidecar owner-readable, then run `constellation --root "<home>" init` (or `constellation init` with the same `CONSTELLATION_ROOT` or default home). This restores missing sidecars and rebuilds a log it can open (other writing commands may call the strict read first and refuse with `store_wal_unavailable`). Retry the strict read afterward |
| `store_missing` | No current command reports this code. A registry that does not exist yet reads as empty, and so does a zero-byte `registry.db` with no nonempty write-ahead log (the strict read answers before it looks for sidecars). A writing command creates the registry | Nothing to fix for this code; run a writing command with the same `--root` to create the registry, and confirm the home with `constellation status` |
| `store_not_wal` | A write could not switch the registry to WAL mode, leaving it in another journal mode (`io`). No current command reports this code for a rollback journal; only the unused shared SQLite preflight and detached-snapshot APIs map a `-journal` refusal to it (`refused`) | Show the user the error. Check whether the filesystem supports WAL; the home may need to move to a local filesystem, with their yes. If a `registry.db-journal` is ever present beside the registry, leave it intact for recovery |
| `store_read_only` | This process cannot write the database | Check the named path and permissions with the user |
| `store_transaction_ended` | A write or migration ended its own transaction and may have committed | Inspect the registry state before retrying and report the error to the maintainers |
| `store_unsettled` | A newer build's migration is in the registry's write-ahead log and may not have taken effect yet | Upgrade the CLI; nothing was written |
| `store_check_failed` | No current command reports this code; no command runs the registry integrity check that could raise it | Nothing to fix for this code; do not delete `registry.db` without their yes |
| `store_migration_failed` | A registry migration step failed and was rolled back; earlier pending steps stay applied | Show the user the error, which names the step |
| `store_sqlite_error` | The database failed in a way no other store code names (`io`), including a rollback-mode registry with a hot (unfinished) `registry.db-journal` on an ordinary read or on a strict read that finds both `registry.db-wal` and `registry.db-shm` | Show the user the error text. If a hot `registry.db-journal` is present, follow [Hot rollback journal recovery](#hot-rollback-journal-recovery) |
| `store_symlink` | A home or registry path is a symbolic link, which is never followed | Replace the link with the file or directory it points to, with the user's yes |
| `store_foreign_owner` | The home or registry belongs to another user | Show the user the error, which names the owner and this process's user |
| `store_not_regular` | Where a regular file is required, something else is there | Show the user what the error says is there; remove or replace it with their yes |
| `store_too_large` | A capped private read (`config.toml`, a template snapshot record, or another private store file) is larger than its size limit | Show the user the error, which names the file and the limit |
| `store_lock_reentrant` | This thread already holds the lock it asked for | Show the user the error |
| `encode_error` | A record could not be encoded before anything was written | Show the user the error; nothing was written |
| `clock_out_of_range` | A new workspace id's timestamp is out of range | Show the user the error; check the machine clock, then re-run |
| `file_too_large` | A capped shared read (a workspace manifest or another shared file) is larger than its size limit | Show the user the error, which names the file and the limit |
| `path_not_utf8` | A name or link target under a walked tree is not UTF-8 | Rename the entry the error names to a UTF-8 name, with the user's yes |
| `tree_entry_refused` | A tree to write names a path that is not a plain relative path under its root, or names one path twice. An unsupported entry in a Git template also reports this code: see `tree_entry_refused` in [`recovery-templates.md`](recovery-templates.md) | Show the user the entry the error names |
| `snapshot_record_invalid` | The record beside a template snapshot cannot be read | Show the user the error, which names the file |

## Hot rollback journal recovery

A hot `registry.db-journal` holds an unfinished rollback transaction. Leave
it intact for SQLite. The [bundled SQLite observations](#bundled-sqlite-recovery-observations)
show how the read error depends on the sidecars present before recovery.

**Writes to the selected home.** For Rust callers of `constellation-store`, `Store::write` with a no-op closure replays the hot journal, switches back to WAL, and keeps both sidecars in one call.

From the shell:

1. **Writes to the selected home.** Finish or recover the journal with the tool that left it, or trigger SQLite rollback recovery with a read query on a read-write connection (a bare open and close leaves the journal intact):
   - `sqlite3 "<home>/registry.db" 'PRAGMA user_version;'`
   - `python3 -c 'import sqlite3, sys; c = sqlite3.connect(sys.argv[1]); c.execute("PRAGMA user_version").fetchone(); c.close()' "<home>/registry.db"`

   Wait for the tool or command to finish so its SQLite connection is closed
   before running step 2.
2. **Writes to the selected home.** Run `constellation --root "<home>" init` (or `constellation init` with the same `CONSTELLATION_ROOT` or default home) to restore WAL mode and both sidecars.
3. Retry the strict read (e.g. `constellation --root "<home>" status --json`).

With a nonempty WAL, an external SQLite build's persistent WAL setting can
change what happens on close. Builds with persistent WAL disabled can remove
both sidecars when the last connection closes. Builds that keep WAL files on
close, such as macOS's system `/usr/bin/sqlite3`, can leave both in place. Run
step 2 in either case.

## Bundled SQLite recovery observations

These fixtures use the SQLite bundled with Constellation and a populated
registry. The nonempty WAL fixture contains residual bytes with no valid
frames. The after-query column records the sidecars after the read-write
`PRAGMA user_version` connection closes. The after-`init` column records the
sidecars after the registry read and write that `init` uses. A strict read
succeeded afterward in every fixture.

The query on clean `PERSIST` residue is shown for comparison. Run the approved
`init` step directly for clean residue.

<!-- BEGIN GENERATED REGISTRY RECOVERY -->

| Initial journal | Initial WAL / SHM | Strict read | Read before write | Rollback replay on `user_version` | WAL / SHM after query closes | WAL / SHM after `init` |
|---|---|---|---|---|---|---|
| Clean `PERSIST` residue | missing / missing | `store_wal_unavailable` | Reads current format | No | missing / missing | 0 bytes / nonempty |
| Hot rollback journal | missing / missing | `store_wal_unavailable` | `store_sqlite_error` | Yes | missing / missing | 0 bytes / nonempty |
| Hot rollback journal | missing / nonempty | `store_wal_unavailable` | `store_sqlite_error` | Yes | missing / nonempty | 0 bytes / nonempty |
| Hot rollback journal | 0 bytes / 0 bytes | `store_sqlite_error` | `store_sqlite_error` | Yes | 0 bytes / 0 bytes | 0 bytes / nonempty |
| Hot rollback journal | 0 bytes / nonempty | `store_sqlite_error` | `store_sqlite_error` | Yes | 0 bytes / nonempty | 0 bytes / nonempty |
| Hot rollback journal | nonempty / missing | `store_wal_unavailable` | `store_sqlite_error` | Yes | missing / missing | 0 bytes / nonempty |
| Hot rollback journal | nonempty / 0 bytes | `store_sqlite_error` | `store_sqlite_error` | Yes | missing / missing | 0 bytes / nonempty |
| Hot rollback journal | nonempty / nonempty | `store_sqlite_error` | `store_sqlite_error` | Yes | missing / missing | 0 bytes / nonempty |

<!-- END GENERATED REGISTRY RECOVERY -->
