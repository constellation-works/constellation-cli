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

`constellation mcp` shares step 3, then takes its own startup path. After
`constellation_core::start` builds the runtime, `run` matches the `mcp`
invocation and returns through `mcp::serve` — the kit's `cw-mcp` server on
stdin and stdout — before `command::run`. Serving is per-call dispatch from
there: each tool except `completions` wraps its input in the CLI
`Command` (through `mcp::call`) and calls the same handler as the
command line, so it reaches the same `exec`. The `completions` tool
instead runs a direct closure in `tools()` that calls
`cw_cli::completion::script` with the root command, bypassing
`mcp::call`, the handler and `exec`.

The callable inventory is the leaf commands — every command with no
subcommands — named by their path joined with `_` (for example,
`template_add`): `init`, `status` and `completions`; each `hub` and `node`
verb (`init`, `add`, `list`, `show`, `update`, `remove`); each `template`
verb (`add`, `list`, `show`, `remove`); each `tool` verb (`list`, `show`,
`install`, `upgrade`, `uninstall`); each `catalog` verb (`add`, `list`,
`show`, `fetch`, `remove`); and each `plugin` verb (`search`, `show`,
`install`, `upgrade`, `uninstall`, `list`). The root, `mcp` itself, the
generated `help`, and the grouping nouns (`hub`, `node`, `template`,
`tool`, `catalog`, `plugin` on their own) have no tool. Three deprecated
aliases sit beside the `*_add` tools: `hub_register`, `node_register` and
`template_register` (see [constellation](constellation.md#mcp-exceptions)).

A successful tool's structured content is its command's `--json` payload,
plus any warnings the command line sends to stderr: store warnings for
records omitted from the snapshot and, for a mutating call, an audit
warning when its audit line could not be written. Those warnings are
appended to the payload object's `warnings` array (created when the
payload has none); the register aliases then append their migration
notice. `completions` is the exception: its structured content is only
`{"script": ...}`, with no handler call and no warnings.

## Exceptions

Two invocations leave the step 4–6 path, at different points.

`mcp` leaves after step 3, as above: the server starts from the composed
runtime and returns through `mcp::serve` without `command::run` for the
`mcp` invocation itself; only later tool calls except `completions`
enter the handler (through `mcp::call`), while `completions` dispatches
directly to `cw_cli::completion::script` (below).

`completions` leaves before step 3. On the command line, `run` prints the
script after parsing: it never builds the runtime, a `Command`, or a
`cw_app::exec` call, and prints the raw script even with `--json`.

The MCP `completions` tool likewise takes its own `shell` input, limited to
the values the mounted command declares, and dispatches through its direct
closure in `tools()` in `mcp/mod.rs`, which calls
`cw_cli::completion::script` with the root command directly, without
`mcp::call`, the handler, `command::run`, or `cw_app::exec`. Its result is an
object with a `script` field, while the command line prints the raw script
even with `--json`.
