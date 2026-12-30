# Constellation CLI user guide

`constellation` sets up a machine for [Orbit](https://github.com/constellation-works/orbit), [Canon](https://github.com/constellation-works/canon), [Scribe](https://github.com/constellation-works/scribe) and [Formation](https://github.com/constellation-works/formation), and the repositories your coding agents work in. It checks what exists, shows what is missing, and names the next command to run.

This guide follows [Constellation CLI v0.1.0](https://github.com/constellation-works/constellation-cli/releases/tag/v0.1.0).

[Install](#install) · [First setup](#first-setup) · [Hub and node](#create-a-hub-and-a-node) · [The four tools](#the-four-tools) · [Daily commands](#daily-commands) · [Troubleshooting](#troubleshooting)

## Install

Use Node.js 18 or newer, `git`, and `curl` on macOS or Linux with glibc 2.35 or newer, on x64 or arm64.

```sh
npm install --global @orbit-tools/constellation@0.1.0
constellation --version
constellation --help
```

Look for `constellation 0.1.0` in the version output. The npm package downloads the native binary from the GitHub release and checks it against the SHA-256 pinned in the package before writing anything. To update, install `@orbit-tools/constellation@latest` and run `constellation init` again.

## First setup

Check your machine first. `status` writes nothing and works before `init`.

```sh
constellation status
constellation init
constellation status
```

`init` creates the home directory (`~/.constellation` by default, or `--root <DIR>` / `$CONSTELLATION_ROOT`), sets up the registry and `config.toml`, writes the guide skill, writes the shell completion scripts for `bash`, `zsh` and `fish`, and prints a line adding `<root>/bin` to `PATH`. Add that line to your shell profile and open a new terminal. Add `--json` (or `--format json`) for machine-readable output; [Daily commands](#daily-commands) says which commands print JSON.

`init` links the guide skill into your agents' skills folders as a `constellation-guide` link. It links into `<CLAUDE_CONFIG_DIR>/skills` (default `~/.claude/skills`) when Claude Code's folder exists, and into `~/.agents/skills` when Codex's folder exists (`CODEX_HOME`, default `~/.codex`). If neither folder exists, it skips the provider links. When `--root` or `CONSTELLATION_ROOT` is set, it links only into the folder named by `--skill-dir <DIR>`, and makes no link when you give none. Outside a scoped run, `[skill] link = false` in `config.toml` turns the provider links off; a `--skill-dir` link is still made.

## The four tools

Constellation tracks **Orbit** (runs agent tasks), **Canon** (keeps engineering standards), **Scribe** (records opted-in notes), and **Formation** (coordinates agent sessions).

```sh
constellation tool list
constellation tool show orbit
```

If Orbit is missing, install its signed release and run its setup:

```sh
constellation tool install orbit
orbit init
```

That bare `orbit init` is the unscoped setup. In a scoped run, set up the Orbit registry the invocation selects instead; see [Troubleshooting](#troubleshooting).

`constellation status` finds each tool by searching every directory on `PATH` for a program with the tool's name, and reports the first match as the one that runs. If `PATH` has no program of that name, `status` uses the copy that `tool install` linked at `<root>/bin/<tool>`. `SOURCE` shows whether the one found is `managed` or `external (<owner>)`. A tool is `ready` once its own first-run setup is done in its home directory (`ORBIT_ROOT`, `CANON_ROOT`, `SCRIBE_ROOT` or `FORMATION_HOME`); until then, `status` names the next command. Only Orbit can be installed by `tool install`. Canon, Scribe and Formation are detected however you installed them.

## Create a Hub and a node

A **Hub** is a coordinating repository; a **node** is a repository inside it. Both need Orbit installed and initialized first, in the Orbit registry the invocation selects, unless you pass `--without-orbit`, which records the Hub or node and leaves it `pending` until a later setup binds Orbit. For a scoped run — one where `--root` or `CONSTELLATION_ROOT` named the Constellation home — that registry is an explicit in-scope `ORBIT_ROOT` inside the home, or the default nested `<home>/orbit`; see [Troubleshooting](#troubleshooting).

```sh
constellation hub init workshop
constellation node init toolkit --hub workshop
constellation hub list
constellation node list --hub workshop
```

Both commands copy a template and register the directory with Orbit, unless `--without-orbit` is given. The template is `constellation-hub` for `hub init` and `constellation-node` for `node init`, unless `--template <NAME>` names another one, such as a template from `template register`. Nothing is committed automatically; review the generated files and commit them yourself. To adopt existing directories instead, see `constellation hub register --help` and `constellation node register --help`.

`init` writes `config.toml` once and only reads it afterwards; an unknown key is an error. Its `[defaults]` table can change these setup defaults:

- `branch`: the base branch a new Hub records (`--branch` overrides it). Without `--branch`, a node takes its Hub's branch.
- `tools`: the tools a new Hub uses (`--tool` overrides them).
- `hub_template` and `node_template`: the templates used when `--template` is not given.

The `[skill] link` setting, described under [First setup](#first-setup), is the other choice in the file.

## Daily commands

| Goal | Command |
| --- | --- |
| Check what is ready and what comes next | `constellation status` |
| Read the next command in a script | `constellation status --json \| jq -r '.next[0].command'` |
| Inspect the four tools | `constellation tool list` |
| List Hubs or a Hub's nodes | `constellation hub list` / `constellation node list --hub workshop` |
| List built-in and registered templates | `constellation template list` |
| List plugin catalogs or installed plugins | `constellation catalog list` / `constellation plugin list` |
| Print shell completions for `bash`, `zsh` or `fish` | `constellation completions zsh` |

Commands that print a result take `--json` (or `--format json`) and print one JSON document: `init`, `status`, and every subcommand of `hub`, `node`, `template`, `tool`, `catalog` and `plugin`. Other output is text: `completions` prints its script verbatim in any format, `mcp` serves the protocol on stdin and stdout, and `help` and `--version` print text.

`completions` prints the script for `constellation`'s own commands to stdout. `init` writes the same `bash`, `zsh` and `fish` scripts under `completions/` (`zsh/_constellation`, `bash/constellation.bash` and `fish/constellation.fish`).

Point an MCP client at `constellation mcp` to serve tools over stdin and stdout. It has one tool for each command except `mcp` itself and the generated `help`, named with `_` between the words, such as `tool_install` or `hub_init`. The tools are `init`, `status`, `completions` (which returns the script in a JSON `script` field), and every subcommand of `hub`, `node`, `template`, `tool`, `catalog` and `plugin`. The root command and the nouns on their own have no tool. Apart from `completions`, each tool returns the same JSON that `--json` prints.

## Troubleshooting

- **`hub init` or `node init` says Orbit is not installed or not initialized.** Run `constellation tool install orbit` first if Orbit is missing, using the same Constellation home as the failed command. Then set up Orbit in the registry that invocation selected, and retry with that same selection. The Constellation home is not the Orbit registry: the home is `constellation`'s `--root <DIR>` when given, else `$CONSTELLATION_ROOT`, else `~/.constellation`. A run is scoped when either `--root` or `CONSTELLATION_ROOT` named the home. A scoped run selects an explicit in-scope `ORBIT_ROOT` inside that home when `ORBIT_ROOT` is set, and otherwise the default nested Orbit registry, `<home>/orbit`. For a scoped retry, run the setup command the error names — `orbit --root '<registry>' init --non-interactive --machine-name <name> --task-prefix <ABC>` — with `<registry>` as that selected registry. Never run bare `orbit init` for a scoped retry, and never pass the Orbit registry as Constellation's `--root`: bare `orbit init` sets up the shell's registry (such as `~/.orbit`) and leaves the scoped retry blocked, and the registry is not the Constellation home. Keep the original `--root` or `CONSTELLATION_ROOT` on the retry, and the original `ORBIT_ROOT` if it was set. Unscoped, the error names bare `orbit init ...`; run that command as named.
- **`ORBIT_ROOT ... is outside the scope ...`.** When `--root` or `CONSTELLATION_ROOT` is set, a scoped run refuses to touch an Orbit registry outside the Constellation home. Point `ORBIT_ROOT` inside that Constellation home, or unset `ORBIT_ROOT` so the run uses the default nested Orbit registry, `<home>/orbit`.
- **A command prints `bin not on PATH`.** Add the `export PATH=...` line printed by `constellation init` to your shell profile and open a new shell.
- **A strict read of the registry.** The code depends on the registry, not only on whether the WAL sidecars are missing. Keep the same Constellation home throughout (same `--root`, same `CONSTELLATION_ROOT`, or default `~/.constellation` when neither was set). Check for `registry.db-journal` first and leave it intact; never delete it.
  - **Empty registry.** A zero-byte `registry.db` with no nonempty `registry.db-wal` is an empty store. A missing sidecar does not stop the strict read, and `init --dry-run` prints a plan and writes nothing. A nonempty write-ahead log beside a registry shorter than two bytes is damage (`store_corrupt`), not an empty store.
  - **Healthy registry, missing WAL sidecars.** `registry.db` is a database and `registry.db-wal` or `registry.db-shm` is absent (including when a `registry.db-journal` is also present). A strict read, including `init --dry-run`, fails with `store_wal_unavailable` and prints no plan.
    - **No `registry.db-journal`, or clean journal residue:** when no journal is present, or only clean residue remains (such as a zero-header journal left by a committed SQLite `PERSIST`-mode transaction), run an ordinary same-home `constellation init` to restore the missing `-wal` and `-shm` files via its read-before-write check and write transaction; other writing commands may call the strict read first and refuse with `store_wal_unavailable`. Then retry the read.
    - **Hot `registry.db-journal` present (unfinished rollback transaction):** recover the journal before retrying `init`. Normal `init` runs an ordinary read before its write, so it stops with `store_sqlite_error` before any writer can play back the hot journal. Finish or recover the journal with the tool that left it, or trigger SQLite rollback recovery by running one read query on a read-write connection — a bare open and close leaves the journal intact — e.g. `sqlite3 "<home>/registry.db" 'PRAGMA user_version;'` (or, for Rust callers of `constellation-store`, `Store::write` with a no-op closure). Beside a populated registry, a read query leaves clean residue (such as a zero-header `PERSIST`-mode journal) in place, so only a hot journal needs this step; beside a zero-page database, the same query can instead remove the remnant journal. Once recovery clears the hot `registry.db-journal`, retry the same-home `init` to restore WAL mode and missing WAL sidecars, then repeat the read. (If both `-wal` and `-shm` are already present beside a hot `registry.db-journal`, reads fail with `store_sqlite_error` instead of `store_wal_unavailable`, and the same journal-recovery prerequisite applies.)
  - **Both sidecars exist, but the write-ahead log cannot be read without recovery.** The index does not match the log, or a sidecar cannot be read. The strict read still fails with `store_wal_unavailable`, prints no plan, and does not serve the main file alone. Make an unreadable sidecar owner-readable (`chmod 600` on that file) before retrying the read. An ordinary same-home `constellation init` is a write: it restores missing sidecars and rebuilds a log it can open.
  - **Damaged registry.** A strict read can report `store_corrupt` when `registry.db` is not a database, or is damaged while a sidecar is missing and no `registry.db-journal` sits beside it. With a journal beside it, a missing sidecar reports `store_wal_unavailable` instead; the journal may restore the file, so the damage check does not run. In v0.1.0, when no journal is present and a WAL sidecar is missing, a strict read probes the main `registry.db` file: if SQLite finds it damaged or not a database, the read reports `store_corrupt`. Damage in pages the probe does not read can instead leave the result as `store_wal_unavailable`. `init --dry-run` prints no plan. A missing-sidecar error alone does not establish that the main file is healthy. Do not delete `registry.db` without a yes.

## Reference

[User guide and environment variables](https://github.com/constellation-works/constellation-cli/blob/v0.1.0/docs/usage.md) · [npm install and signals](https://github.com/constellation-works/constellation-cli/blob/v0.1.0/npm/README.md) · [Releases](https://github.com/constellation-works/constellation-cli/releases)
