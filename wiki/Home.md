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

`init` creates the home directory (`~/.constellation` by default, or `--root <DIR>` / `$CONSTELLATION_ROOT`), sets up the registry, writes the guide skill, generates shell completions, and prints a line adding `<root>/bin` to `PATH`. Add that line to your shell profile and open a new terminal. Use `--json` (or `--format json`) on any command for machine-readable output.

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

Canon, Scribe, and Formation are detected however you installed them, and `constellation status` prints their setup command when they are uninitialized.

## Create a Hub and a node

A **Hub** is a coordinating repository; a **node** is a repository inside it. Orbit must be installed and initialized first.

```sh
constellation hub init workshop
constellation node init toolkit --hub workshop
constellation hub list
constellation node list --hub workshop
```

Both commands copy the built-in templates and register the directories with Orbit. Nothing is committed automatically; review the generated files and commit them yourself. To adopt existing directories instead, see `constellation hub register --help` and `constellation node register --help`.

## Daily commands

| Goal | Command |
| --- | --- |
| Check what is ready and what comes next | `constellation status` |
| Read the next command in a script | `constellation status --json \| jq -r '.next[0].command'` |
| Inspect the four tools | `constellation tool list` |
| List Hubs or a Hub's nodes | `constellation hub list` / `constellation node list --hub workshop` |
| List built-in and registered templates | `constellation template list` |
| List plugin catalogs or installed plugins | `constellation catalog list` / `constellation plugin list` |

Point an MCP client at `constellation mcp` to expose every leaf command over stdin and stdout. `init` also links the guide skill into existing Claude Code and Codex skill folders.

## Troubleshooting

- **`hub init` says Orbit is not installed or not initialized.** Run `constellation tool install orbit` and `orbit init` first (or pass `--root` matching your scoped `ORBIT_ROOT`).
- **`ORBIT_ROOT ... is outside the scope ...`.** When `CONSTELLATION_ROOT` is set, a scoped run refuses to touch tool homes outside that root. Place `ORBIT_ROOT` inside the same root or unset `CONSTELLATION_ROOT`.
- **A command prints `bin not on PATH`.** Add the `export PATH=...` line printed by `constellation init` to your shell profile and open a new shell.
- **A read fails with `store_wal_unavailable`.** `registry.db` exists without its `-wal` or `-shm` companion files. Run a writing command with the same `--root` to recreate them.

## Reference

[User guide and environment variables](https://github.com/constellation-works/constellation-cli/blob/v0.1.0/docs/usage.md) · [npm install and signals](https://github.com/constellation-works/constellation-cli/blob/v0.1.0/npm/README.md) · [Releases](https://github.com/constellation-works/constellation-cli/releases)
