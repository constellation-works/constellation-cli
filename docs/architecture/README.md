---
type: architecture
summary: How one constellation invocation flows end to end through the crates, with a page per crate.
created_date: 2026-11-25
updated_date: 2026-12-28
---

# Architecture overview

This folder describes the code as it is. The layering rules and the
dependency table, which a script enforces, live in one place only: the root
[ARCHITECTURE.md](../../ARCHITECTURE.md). Why the code is shaped this way is
in the feature design docs on the [feature board](../design/FEATURES.md).

## Components

- [constellation](constellation.md): the binary, the command line and the MCP server.
- [constellation-core](constellation-core.md): the apps and composition.
- [constellation-store](constellation-store.md): the data directory and the database.
- [constellation-system](constellation-system.md): the library for other programs under a deadline, Git, random bits and the release signature check.

## Data flow

One command line, from the arguments to the bytes on stdout:

1. **Entry.** `main` in [constellation](constellation.md) reads the arguments and
   asks [constellation-core](constellation-core.md) to capture the environment once
   (`capture_env`). It hands both to `constellation::run`.
2. **Parse and decide.** `run` probes the streams, parses the arguments
   with clap, and lets the kit's `cw-cli` decide the output mode, colour
   and width from the probe and the captured environment, then opens the
   kit's output sink.
3. **Compose.** `constellation_core::start` resolves the data directory from
   `--root` and the environment, opens the store in
   [constellation-store](constellation-store.md), and builds the runtime: the store,
   the clock and the audit log.
4. **Execute.** The command's handler maps the arguments to its app's
   `Command` and calls the app's `exec`, which forwards to the kit's
   chokepoint, `cw_app::exec`. The chokepoint starts the audit record of a
   mutating command, runs the app's flow, and returns the outcome with the
   pending record.
5. **Store.** A flow reads through one `Store::read` snapshot, decides with
   its app's pure rules, and writes in one `Store::write` transaction; the
   record repositories hold the SQL.
6. **Render and settle.** The handler turns the outcome into a payload,
   renders it through the sink (a table, tab-separated lines or JSON), then
   settles the audit record. A failure goes to stderr through the kit's
   error report, with the exit code its kind calls for.

`constellation mcp` takes the same path from step 3. Its Model Context
Protocol (MCP) server offers each command as a tool. A tool's input is its
command's arguments, and the tool calls the same handler, so it reaches the
same `exec` and returns what `--json` prints.

## Exceptions

`completions` is the one command whose path differs. On the command line,
`run` prints the script after parsing, before step 3: it never builds the
runtime, a `Command`, or a `cw_app::exec` call.

The MCP `completions` tool takes its own `shell` input and generates the
scripts directly, without the handler, `command::run`, or `cw_app::exec`.
Its result is an object with a `script` field, while the command line prints
the raw script even with `--json`.

The [constellation](constellation.md) page also names the deprecated
`hub_register`, `node_register` and `template_register` aliases, which call
the same handler as their `*_add` commands, and the `warnings` entry their
results add.
