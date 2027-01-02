---
type: architecture
summary: The crates, their allowed and forbidden edges, the shared layering rules, dependency table, and links to component architecture.
created_date: 2026-09-26
updated_date: 2027-01-02
---

# Architecture

The layer model that `scripts/check-dependency-direction.sh` enforces
(STD-02 R1, R6). A lower layer never imports a higher one. Adding a crate or
an edge changes this file and that script in the same commit. Every crate
and top-level module has its place in the linked component pages, and every
path written in code formatting exists (`scripts/check-architecture-map.sh`, STD-02 R43).

## Crates

```
constellation  ->  constellation-core  ->  constellation-store
   |            |   |              |   |    |
   |            |   +--> cw-base <-+   |    +--> cw-fs -> cw-base
   |            |   |                  +--> cw-sqlite -> cw-fs, cw-base
   |            |   +--> constellation-system
   |            |          +--> cw-supervise, cw-git, cw-base
   |            +--> cw-app -> cw-fs, cw-base
   +--> cw-cli -> cw-app, cw-base
   +--> cw-mcp -> cw-app, cw-base
```

`cw-base`, `cw-fs`, `cw-sqlite`, `cw-supervise`, `cw-git`, `cw-app`, `cw-cli` and `cw-mcp` are the cw-kit, with `cw-testkit` (test isolation, a
dev-dependency only), all from
[constellation-works/satellites](https://github.com/constellation-works/satellites),
each pinned to its own crates.io release in the root `Cargo.toml` and moved together.

| Crate | Kind | Owns | Internal and kit dependencies | Banned |
|-------|------|------|-------------------------------|--------|
| `constellation` | binary | CLI and MCP surfaces | `constellation-core`, `cw-cli`, `cw-mcp`; `cw-testkit`, `cw-mcp`, `constellation-store`, `constellation-system` (dev only) | `constellation-store` (normal), other kit crates, `rusqlite`, `libsqlite3-sys`, `tracing-subscriber`, terminal crates, `rustix` |
| `constellation-core` | library | apps, the host and its ports, composition | `constellation-store`, `constellation-system`, `cw-base`, `cw-app`; `cw-testkit`, `cw-fs`, `cw-supervise`, `constellation-store` (dev only) | `cw-fs` (normal), `cw-sqlite`, `cw-cli`, `cw-mcp`, `rusqlite`, `libsqlite3-sys`, `clap`, `tracing-subscriber`, terminal crates, `tempfile`, `rustix` |
| `constellation-store` | library | the registry, record shapes, the home directory's files, digests | `cw-base`, `cw-fs`, `cw-sqlite`; `cw-testkit` (dev only) | `cw-cli`, `cw-mcp`, `clap`, `tracing-subscriber`, terminal crates, `tempfile`, `rustix`, `rusqlite`, `libsqlite3-sys` |
| `constellation-system` | library | other programs, Git, random bits, release keys | `cw-base`, `cw-supervise`, `cw-git` | `cw-fs`, `cw-sqlite`, `cw-app`, `cw-cli`, `cw-mcp`, `rusqlite`, `libsqlite3-sys`, `clap`, `tracing-subscriber`, terminal crates, `tempfile`, `rustix` |

`scripts/check-dependency-direction.sh` checks these edges against Cargo metadata.
The external crates in a Banned cell, `libsqlite3-sys` included, are refused as a
crate's direct normal or build dependency. A dev-dependency on an external crate
is not refused: a dev edge to `libsqlite3-sys`, `tempfile` or `home` passes for
every crate above, and dev edges are checked only for kit crates (`cw-*`).

The module rows name allowed sibling imports; external crates are governed by the
crate table above. Submodule imports are also subject to the module rules below.

## Components

- [constellation](docs/architecture/constellation.md)
- [constellation-core](docs/architecture/constellation-core.md)
- [constellation-store](docs/architecture/constellation-store.md)
- [constellation-system](docs/architecture/constellation-system.md)

## The cw-kit (`cw-base`, `cw-fs`, `cw-sqlite`, `cw-app`)

Not part of this workspace: crates from
[constellation-works/satellites](https://github.com/constellation-works/satellites)
at the pinned crates.io versions. Each crate's README there is its contract.

- `cw-base`: `Error` wraps a unit's typed error whole, with a `Kind` and the
  project's stable code. Its `Display` and source chain are the typed
  error's own; `downcast_ref` gives the typed error back. `Kind` is
  exhaustive on purpose (`Usage`, `NotFound`, `Refused`, `Busy`, `Corrupt`,
  `Incompatible`, `Config`, `Io`, `Internal`), so a new kind breaks every
  surface's match until it decides.
- `cw-fs`: atomic write, append, bounded read, listing, removal, private
  directories, owner-only checks and one advisory lock with a deadline;
  mechanism only, knowing no record and no file name. Its `Error` has a
  `Kind` and no code: the store wraps it as `Error::Fs` and names a code for
  every variant.
- `cw-sqlite`: one private SQLite database: WAL, owner-only files, a
  read-only reader per read (opt-in strict, which creates and changes no file),
  one `IMMEDIATE` write transaction per write, and
  an append-only list of migrations keyed on `PRAGMA user_version`;
  mechanism only, knowing no table. It bundles SQLite and re-exports
  `rusqlite`. Its `Error` has a `Kind` and no code: the store wraps it as
  `Error::Sqlite` and names a code for every variant.
- `cw-app`: the command path, mechanism only. `App` (what a program supplies:
  state, commands, which are audited, how to run one, what an outcome acted
  on), `exec` (the chokepoint) returning `Finished` (render, then `settle()`;
  a failed outcome append is an `AuditWarning` value), `Runtime` and `Ctx` (the
  state, the clock, the origin), `Env::capture()` (the only read of the
  process environment; `Env::from_vars` for tests) and `env.app(name)` (the
  program's variables and data directory), and `AuditLog`
  (`<root>/audit.jsonl` under `<root>/.audit.lock`, identifiers only,
  versioned lines; starts fail closed and outcomes fail open).

## Module rules

Three mechanisms hold these rules, each where it is exact:

- **Cargo's package graph** (`scripts/check-dependency-direction.sh`, from
  `cargo metadata`): the crate edges in the table above, including the
  external crates a crate may not take as a normal or build dependency.
- **clippy** (`clippy.toml`, with `clippy::disallowed_methods` and
  `clippy::disallowed_types` denied in `[workspace.lints.clippy]`): file
  access, the process environment and spawning or ending a process. Clippy
  resolves each call to its path, so an alias (`use std::env;` then
  `env::var(..)`, a renamed import, a re-export) is refused too, in every
  target, tests included. An exemption is a module-level
  `#![expect(..., reason = "...")]`, never an allow.
- **grep** over non-test sources (the same script): module-to-module rules,
  `crate::` imports (grouped ones too), `std::net`, and names that are not
  paths clippy can resolve. `rusqlite` and `cw_sqlite` are refused outside
  `constellation-store` in tests too. The same script runs
  `scripts/check-module-cycles.sh`, which reads the `crate::`, `super::`
  and `self::` paths (including grouped `use` trees) into an import graph
  and fails on a cycle at any module level (STD-02 R6, R39); code both ends
  need moves to the lower module.

By clippy, in every crate:

- By default, no `std::fs` function, no `std::path::Path` I/O method and no
  `std::fs` file, directory, metadata or permission type: the store owns the
  home directory and reaches it through `cw-fs`, and through its one `tree`
  module for links, executable bits, walks and archives. Under STD-02 §R47, a
  non-store library unit whose subject is other files may keep that access
  in one module of its unit. It uses root-relative paths, refuses absolute
  paths, `..` and links, takes its root from composition without discovering
  it, reads no environment, and carries a module-level `#![expect]` whose
  reason cites §R47 for the clippy file-access ban.
- No `std::env` function (`var`, `var_os`, `vars`, `vars_os`, `set_var`,
  `remove_var`, `current_dir`, `set_current_dir`, `home_dir`, `temp_dir`,
  `current_exe`, `args`, `args_os`) and no `Env::capture`: the environment
  is read once, in the core's `environment.rs`, and the arguments once, in the
  binary's `main.rs`; those are the two exemptions in production code.
- No `Command::output`, `status` or `spawn`, no `CommandExt::exec`, no
  `std::process::Child`, `exit` or `abort`: every child process is
  `constellation-system`'s, through the kit's `cw_supervise` (a deadline, a
  cleared environment, capped output) and `cw_git`.
- Tests: an integration test file that sets up fixtures or runs the built
  binary expects the file and process bans for its whole module. A unit-test
  module keeps its file set-up in a `fixture` submodule that carries the
  expectation, so the tests themselves still cannot read the environment.

By the package graph: the store, the core and the system crate take no
path-finding crate (`dirs`, `dirs-next`, `directories`, `home`) as a normal or
build dependency, on top of their banned lists above. A dev-dependency on one
is not refused.

By grep:

- `constellation-store`: nothing names `std::net`, `tempfile` or `rustix`, and
  `rusqlite` only as `cw_sqlite::rusqlite`.
  A statement that changes the schema (`CREATE`, `ALTER` or `DROP` of a
  table, index, view or trigger, `PRAGMA user_version`, a `Step`) appears
  only under `driver/sqlite/schema/`, and only `schema/mod.rs` declares a
  list of steps. No public item names a `rusqlite` or
  `cw_sqlite` type. Nothing names the audit log, its lock or `cw_app`.
  `contract/` imports no `driver`, `repository`, `Store`, file access
  or SQLite, and defines no `check_*` function and reads no clock. There is
  no db module and no file-system driver.
- `constellation-core`: no `std::net`, `tempfile`, `rustix`, `cw_fs`,
  `cw_sqlite` or `rusqlite` anywhere. A record is reached through
  `snapshot.<record>()` or `tx.<record>()`; the store's `repository` module
  is private, so no repository path compiles here (visibility, not a grep).
  Every app's `mod.rs` forwards to `cw_app::exec::<`. No
  common, shared or util app. An app's `rule` names no
  `composition`, `cw_app`, `Ctx`, `Store`, `Snapshot` or `Tx`.
- Every crate: no source calls an app's `run` (`…App::run`) or writes the
  audit log (`AuditLog::new`, `.append(`, `cw_app::Pending`).
- `constellation`: nothing names `constellation_store`, `cw_base`, `cw_fs`, `cw_sqlite`, `cw_app` or `rusqlite`. `command/` names no `Env`, `Store`,
  `Ctx`, `Runtime::` or `start(`: it receives
  the runtime, never builds it. `output/` imports no `cli` or
  `command`.
- Only `constellation/src/output/` touches stdout, stderr, `IsTerminal` or the
  color/format variables (`scripts/check-terminal-guard.sh`), and it does
  so only through `cw-cli`. The MCP server's stdio is `cw-mcp`'s, and
  nothing in `mcp/` writes to a stream.
- Every crate: module, source directory and source file names are singular
  (`scripts/check-singular-names.sh`, STD-12 R1), and the source style that
  stable rustfmt cannot check holds
  (`docs/standards/STD-12-source-style/checks/source_style.py`, run via
  `docs/standards/check.sh`, STD-12 R12, R13, R16, R19, R21, R22, R26, R27).
