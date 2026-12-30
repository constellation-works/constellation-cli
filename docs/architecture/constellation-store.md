---
type: architecture
summary: "The constellation-store library as it is: the home directory's registry and its schema steps, one repository per record, the record shapes, the file tree, digests, config and receipts."
created_date: 2026-11-25
updated_date: 2026-12-28
---

# constellation-store

The [shared rules](../../ARCHITECTURE.md#module-rules) and [dependency table](../../ARCHITECTURE.md#crates) apply to this component.
Why it is shaped
this way is in the feature design docs listed on the
[feature board](../design/FEATURES.md).

## What it owns

- The home directory's registry (`registry.db`) and its owner-only check.
- Every other file the CLI reads or writes under the home directory and
  in a tool's install: the file tree (`tree`), the tree and byte digests
  (`digest`), and the text of config.toml (`config`) and receipt.json
  (`receipt`).
- The schema: one module per table and the one ordered list of steps.
- One repository per record: its SQL and its row mapping.
- The record shapes (`contract`) and the invariants each type keeps on
  itself.
- The store's stable code for each of the kit's file and database errors.

## Main modules

- [store.rs](../../crates/constellation-store/src/store.rs): `Store::open`,
  `read` (a snapshot) and `write` (one transaction).
- [driver/sqlite/](../../crates/constellation-store/src/driver/sqlite/): the
  database file, `open`, and `schema/` with its `MIGRATIONS`.
- [repository/](../../crates/constellation-store/src/repository/): `Snapshot`,
  `Tx`, and one module per record. The module is private: `Snapshot` and
  `Tx` reach callers through the crate root's re-exports.
- [contract/](../../crates/constellation-store/src/contract/): the record
  shapes.
- [error.rs](../../crates/constellation-store/src/error.rs): the store's error
  codes and bad-record reports.
- [tree/](../../crates/constellation-store/src/tree/): entries, private
  directories, owner-only files, links swapped by rename, staged directories
  published by rename, removal, program lookup on a search path, the
  release-archive unpack and the tree walk.
- [digest.rs](../../crates/constellation-store/src/digest.rs): the SHA-256 of
  bytes and of a directory tree, with `.git` and `.orbit` left out and
  reported. The encoding is written in the module's documentation.
- [config.rs](../../crates/constellation-store/src/config.rs) and
  [receipt.rs](../../crates/constellation-store/src/receipt.rs): the text of
  config.toml and receipt.json.
- [manifest.rs](../../crates/constellation-store/src/manifest.rs): the text of
  a workspace's constellation.toml, written by this CLI in one canonical
  form, of a template's constellation-template.toml and of the record
  beside a snapshot. [orbit.rs](../../crates/constellation-store/src/orbit.rs):
  the JSON `orbit workspace list --json` prints.
- [catalog.rs](../../crates/constellation-store/src/catalog.rs): the text of
  a plugin catalog's files (its own file, the listed directory and one
  entry per plugin), read strictly, and of a plugin's own manifest, read
  leniently for comparison.

## Dependencies

The kit's `cw-base`, `cw-fs` (bounded reads and atomic writes) and
`cw-sqlite` (the database, and `rusqlite` only through its re-export);
`libc` for private directory creation, `sha2`, `flate2`
and `tar` for digests and archives, `toml` and `serde_json` for the TOML
and JSON files, and `yaml_serde` for a plugin's manifest. It holds no rule of
any app. The complete list is in its
[Cargo manifest](../../crates/constellation-store/Cargo.toml); the table in
[ARCHITECTURE.md](../../ARCHITECTURE.md#crates) is the internal and kit
dependency view.

## Entry points

- `Store::open(root)`, then `read()` and `write(|tx| …)`.
- `snapshot.<record>()` and `tx.<record>()`: the only way to a record.
- The `test-support` feature: raw SQL for other crates' tests.

## `constellation-store`

```
lib.rs               Exports the store and its public modules; imports driver, error, repository and store.
store.rs             Opens the store, runs reads and writes; imports contract, driver, error and repository.
driver/              Sets up each storage mechanism; imports no sibling modules.
  mod.rs             one module per storage mechanism
  sqlite/mod.rs      the database: STORE_FILE (registry.db), open() -> cw_sqlite::Db; no record query, no schema statement
  sqlite/schema/
    mod.rs           MIGRATIONS: the one append-only ordered list of every table's steps, each named
repository/          Holds record queries and row mappings; imports contract and error.
  mod.rs             Snapshot (one reader; path() and format()), Tx (one write transaction)
contract/            Defines persisted record shapes; imports no sibling modules.
error.rs             Defines store errors and bad-record reports; imports contract.
config.rs            Reads the text of config.toml; imports contract and error.
receipt.rs           Reads and writes the text of receipt.json; imports contract and error.
catalog.rs           Reads the text of a catalog's files and of a plugin's manifest; imports contract.
manifest.rs          Reads and writes constellation.toml and the template files; imports contract and error.
orbit.rs             Reads the text of `orbit workspace list --json`; imports contract and error.
digest.rs            Computes the SHA-256 of bytes and of a directory tree; imports contract and tree.
tree/                Reads and changes the home directory's files outside the database; imports contract and error.
  mod.rs             entry, ensure_dir, read_file, write_file, create_file, link, swap_link, remove_*, publish_dir, list, programs
  unpack.rs          a gzip tar into <dest>.partial, then renamed; refuses links, escapes and oversize
  walk.rs            every entry under a root, sorted, with top-level names left out
  materialize.rs     files read from Git objects written under a new directory; refuses escapes and duplicates
  shared.rs          a workspace's own files (0644/0755, never owner-only) and read-only template snapshots
test_support.rs      Provides raw SQL for tests behind a feature; imports driver, error and store.
```

- **A driver sets one storage mechanism up once and returns a handle; a
  repository is one record's use of it.** `driver/sqlite/` holds only this
  project's part of SQLite and returns the kit's `cw_sqlite::Db`; the kit is
  the mechanism. Its `mod.rs` holds the file name and `open()`, with no
  query and no schema statement. Its `schema/` holds one module per table,
  each exporting that table's steps as named items, and in `schema/mod.rs`
  the one append-only `MIGRATIONS` list naming every step in order. A step
  added later to an earlier table goes at the end of that list; per-table
  lists are never concatenated, so no shipped step is renumbered (STD-03
  R23). A step that changes two tables lives in the file of the table it
  creates or alters, and `schema/mod.rs` still sets its place in the order.
  A statement that changes the schema appears only under `schema/`.
  A record's repository (`repository/<record>.rs`) holds its SQL and the
  mapping between a row and the contract types, run on the reader `Store::read` opened or the
  transaction `Store::write` began. There is no file-system driver, and no audit
  repository: the audit log is `cw-app`'s.
- **The record-access seam.** A caller reaches a record only through
  `snapshot.<record>()` in a read and `tx.<record>()` in a write. The
  `repository` module is private: its types reach a caller only through the
  crate root's re-exports.
  `Snapshot::path()` exposes the database path, and `Snapshot::format()` its
  format; `Store::root()` and `Store::path()` expose the store paths to apps.
  The public store error's `Sqlite` variant carries `cw_sqlite::Error`, but no
  `rusqlite` type or connection/document borrow escapes. Repository calls
  return owned values.
- **A second driver.** There is no trait per repository and no driver chosen
  at run time. When a second storage mechanism is added, `driver/<other>/`
  sets it up, and `repository/<record>.rs` becomes
  `repository/<record>/mod.rs` (the record's public surface, unchanged for
  the core), `<record>/sqlite.rs` and `<record>/<other>.rs`.
- One repository per record, never per command. The store holds no rule of
  any app: no next-id rule, no list selection, no validation beyond what a
  contract type enforces on itself.
- `contract/` holds shapes only: type definitions, the constructor or
  parser that enforces the type's own invariant, serde and `Display`. No
  function that decides across records, no `check_*`, no clock, no file and
  no SQLite.
- A write refuses a store holding bad records, so a bad record is repaired
  before records are added beside it; checks a flow wants before the data
  directory or the database exists run on its own read first.
- `Store` is one concrete type.
- **Files outside the database.** `tree/` is the store's one module with
  direct `std::fs` access (a module-level `#![expect]`), for what `cw-fs`
  does not do: links, executable bits, directory walks and unpacking. It
  refuses to follow a link where it reads or writes, writes files
  owner-only, and replaces a link by renaming a new one over it. Nothing
  else in the store names `std::fs`.
- **Private directory modes.** For a newly created child, `mkdirat` requests
  `0700`. If its validated mode is already `0700`, no update is needed.
  Otherwise Linux changes the validated `O_PATH` descriptor through
  `/proc/self/fd`; macOS changes an `O_SEARCH` descriptor. On macOS, when
  a missing owner execute bit prevents `O_SEARCH`, a readable child (`0600`
  or `0400`) is changed through an `O_RDONLY` descriptor. If that open also
  fails with permission denied (as for `0200` or `0000`), the store validates
  the name with `fstatat` and changes it with `fchmodat`, both without following
  symlinks. A replacement between those calls can receive `0700` even if it
  was not owner-only; the later identity check detects a changed inode only
  after the update. Other Unix targets use a read descriptor when permissions
  allow it. The store reopens the child and checks its device, inode and mode;
  an existing child is opened without changing its mode. Since `mkdirat` returns
  no descriptor, a replacement before validation can be mistaken for the new
  directory.
