# Recovery: home directory and registry

Codes from the home directory, the registry and the store's files.

## Home directory and registry

| Code | Meaning | Fix |
|---|---|---|
| `no_data_dir` | Neither `--root`, `CONSTELLATION_ROOT` nor `HOME` names a home | Pass `--root <dir>` |
| `store_permissions` | The home directory or the registry is open to other users | `chmod 700 <home>` and `chmod 600 <home>/registry.db`, then re-run |
| `store_locked` | Another `constellation` command holds the home directory | Wait for it to finish, then re-run |
| `store_too_new` | The registry was written by a newer `constellation` | Upgrade the CLI; never delete the registry for this |
| `store_corrupt` | The registry cannot be read: it is damaged or is not a database | Show the user the error; do not delete `registry.db` without their yes |
| `store_bad_record` | One or more registry rows are invalid, so registry writes are refused. Reads still return the valid records, and `status` reports the rejected rows alongside the valid results | Show the user the error, which names the rejected row; do not delete `registry.db` without their yes |
| `config_invalid` | `config.toml` does not parse | Show the user the line the error names; the file is theirs to fix |
| `path_occupied` | Where `init` would write, or a `hub/node update --path` dest taken post-read (same id, different bytes) | Kept; inspect it. Another id is `id_conflict`. Pick another path with their yes |
| `io_error` | A file could not be read or written | Check the path the error names exists and is writable |
| `store_wal_unavailable` | The registry exists without its `registry.db-wal` or `registry.db-shm`, or they need recovery | Run a command that writes to this store, with the same `--root`, then read again; the next write creates the missing files |
| `store_missing` | No current command reports this code. A registry that does not exist yet reads as empty, and a writing command creates it | Nothing to fix for this code; run a writing command with the same `--root` to create the registry, and confirm the home with `constellation status` |
| `store_not_wal` | The registry could not switch to WAL mode (`io`), or SQLite preflight or snapshot inspection found a rollback journal beside it (`refused`) | Show the user the error. Leave `registry.db-journal` intact for recovery. For a WAL mode failure, check whether the filesystem supports WAL |
| `store_read_only` | This process cannot write the database | Check the named path and permissions with the user |
| `store_transaction_ended` | A write or migration ended its own transaction and may have committed | Inspect the registry state before retrying and report the error to the maintainers |
| `store_unsettled` | A newer build's migration is in the registry's write-ahead log and may not have taken effect yet | Upgrade the CLI; nothing was written |
| `store_check_failed` | No current command reports this code; no command runs the registry integrity check that could raise it | Nothing to fix for this code; do not delete `registry.db` without their yes |
| `store_migration_failed` | A registry migration step failed and was rolled back; earlier pending steps stay applied | Show the user the error, which names the step |
| `store_sqlite_error` | The database failed in a way no other store code names | Show the user the error text |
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
