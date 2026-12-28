---
type: architecture
summary: "The constellation binary crate as it is: the command line, each command's view, and the MCP server."
reader: a developer tracing the constellation CLI and MCP surface
question: "What does the `constellation` component own?"
created_date: 2026-11-25
updated_date: 2026-12-28
---

# constellation

The `constellation` component owns the CLI command surface, each command's view, and the MCP server.
The [shared rules](../../ARCHITECTURE.md#module-rules) and [dependency table](../../ARCHITECTURE.md#crates) apply to this component.
Why it is shaped this way is in the feature design docs listed on the
[feature board](../design/FEATURES.md).

## What it owns

- The one read of the arguments, in `main`.
- The command tree: every command's arguments, help and examples, declared
  once with clap.
- The mapping from parsed arguments to an app's `Command`, and from its
  `Outcome` to a payload.
- Each command's human view (a table or a detail text) and its JSON.
- The remedy printed for an error, and the surface's own failures.
- The MCP server: one tool per callable leaf command, plus the three
  deprecated `*_register` aliases, with protocol output handled by
  `cw-mcp`.
- CLI payloads and error output go through the kit's `cw-cli` sink.
  `cw-cli` initializes logging separately, outside the sink.

## Main modules

- [main.rs](../../crates/constellation/src/main.rs): reads the arguments, has
  the core capture the environment, calls `run`.
- [lib.rs](../../crates/constellation/src/lib.rs): `run`, the wiring from the
  arguments to the rendered result.
- [cli.rs](../../crates/constellation/src/cli.rs): the root command, the global
  flags and the flat root help.
- [command/](../../crates/constellation/src/command/): one module per noun, its
  arguments and its handlers.
- [mcp/](../../crates/constellation/src/mcp/): the tool list and the server.
- [output/](../../crates/constellation/src/output/): the payloads and each
  command's view.
- [error.rs](../../crates/constellation/src/error.rs): the remedies and the
  surface's own error codes.

## Dependencies

`constellation-core`, and the kit's `cw-cli` (the terminal, the sink, error
rendering, logging and help) and `cw-mcp` (the MCP server). It names no
store, database or file primitive. The complete list is in its
[Cargo manifest](../../crates/constellation/Cargo.toml); the table in
[ARCHITECTURE.md](../../ARCHITECTURE.md#crates) is the internal and kit
dependency view.

## Entry points

- The `constellation` executable: `main`, then `constellation::run`.
- `constellation mcp`: the MCP server on stdin and stdout.
- For tests, the library exports `run`, `every_command` (the command tree)
  and `mcp_server` (the server over a runtime).

## `constellation` (binary)

```
main.rs              Captures the environment and arguments and runs the CLI; imports the CLI and core crates.
lib.rs               Wires parsing, output, runtime and dispatch; imports cli, command, error, mcp and output.
cli.rs               Declares the root command and global flags; imports command and error.
command/             Maps command arguments to apps and payloads; imports error and output.
  <noun>.rs          arguments -> app::<app>::Command; exec; Outcome -> payload; render, then settle
  common/            command machinery two or more commands share
mcp/                 Serves commands as MCP tools; imports cli, command, error and output.
  mod.rs             tools(): each leaf command's Args as the input (completions excepted: its own CompletionArgs; grouping nouns, `mcp` and `help` have no tool), its summary as the description (three register aliases excepted, each beside its `*_add` tool), its handler as the call through `call` (completions excepted: a direct closure); server, serve
output/              Renders payloads and command views through the kit; imports error.
  mod.rs             module wiring and re-exports only
  common/            output machinery two or more commands share
    terminal.rs      the terminal decision and the sink built from it
    payload.rs       the payloads every mode renders
    render.rs        finish, emit and audit warnings through the sink
    error.rs         error and usage-error rendering
  status.rs          the status payload and its table
  next.rs            the next-step payload status and the workspace reports share
error.rs             Defines surface failures and remedies; imports no sibling modules.
```

A command handler maps the parsed arguments to the app's `Command`, calls
`constellation_core::app::<app>::exec` with the runtime and the `Origin`, turns
the `Outcome` into an output payload, has it rendered, and then settles the
audit record, handing back any `AuditWarning`. It opens no store, resolves
no path, reads no environment variable and decides nothing about a record.
`main` reads the arguments and has the core capture the environment once
(`constellation_core::capture_env()`, over the kit's `Env::capture()`), the only
read of the process environment; no read of it lives in this crate
(STD-02 R7). The presentation variables
(`CONSTELLATION_FORMAT`, `CONSTELLATION_LOG`, `NO_COLOR`, `CLICOLOR_FORCE`, `TERM`,
`COLUMNS`) are interpreted by `cw-cli` alone: `lib.rs` probes the streams
once and the kit's `Terminal::decide` makes the one decision about colour,
width and mode from that probe and the captured `Env`. The template keeps no
terminal detection, colour decision, sink, table layout or logging setup of
its own. Errors reach stderr and the exit code only through the kit's
`Sink::report`, which returns the `Exit` the error's kind calls for; the
template supplies only the remedy (`error.rs`).

## MCP surface

The MCP surface maps the callable leaf commands — every command with no subcommands — and is not a separate command set. It offers no tool for the root, for `mcp` itself, for the generated `help`, or for a grouping noun (`hub`, `node`, `template`, `tool`, `catalog`, `plugin`) on its own. Tool names join the command path with `_` (`hub_init`, `template_add`). Each tool except `completions` takes its command's clap `Args` type, which derives `Deserialize` and `JsonSchema`. That single declaration drives the parser, `--help`, and tool schema (STD-01 R25), and the tool description uses the command summary (the deprecated aliases excepted). The `completions` tool is the exception: it has its own input type, as [MCP exceptions](#mcp-exceptions) describes.

Startup is its own path: `run` composes the runtime with `constellation_core::start`, then matches the `mcp` invocation and returns through `mcp::serve` before `command::run`. The server therefore runs against that runtime, reads no environment variables of its own, and writes no stdout outside the protocol. Each later tool call except `completions` goes through `mcp::call`, which wraps its input in the CLI `Command` and calls the same handler as the command line, which reaches the core through `app::<app>::exec` and the kit's `cw_app::exec`, with an `Origin` recording the `mcp` surface and client name so audit entries distinguish the surfaces. Those tools contain no rule, store call, or file access. The `completions` tool is the exception: its direct closure in `tools()` calls `cw_cli::completion::script` with the root command, bypassing `mcp::call`, `Command`, `command::run` and `cw_app::exec`, as [MCP exceptions](#mcp-exceptions) describes.

A successful handler tool's structured content is the value `--json` prints (`Payload::json`), plus applicable warnings. `mcp::call` appends the outcome's store warnings (records omitted from the snapshot), then an audit warning when the call's audit line could not be written, to a JSON-object payload's `warnings` array — creating that array when the payload has none and appending to it when it does — and logs each warning as well. On the command line those warnings go to stderr and stay out of the `--json` payload. The `*_register` aliases append their migration notice after those warnings. Failures use the command's error and code, which `cw-mcp` returns as a tool error.

To add a tool for a leaf command, derive `Deserialize` and `JsonSchema` on its `Args` and add one line to `tools()` in `mcp/mod.rs`. The name-parity test (`every_command_is_a_tool_whose_parameters_are_its_arguments` in `crates/constellation/tests/mcp.rs`) fails if a leaf command lacks a tool or if a tool's advertised property names differ from its command's non-global argument names (`help` and `version` actions filtered out; the three `*_register` aliases are expected beside their `*_add` tools with the same property names). That assertion compares names only — not property types, required fields, descriptions or defaults. The separate tools-list golden (`tools_list_matches_its_golden` against `crates/constellation/tests/goldens/mcp/tools-list.json`) snapshots the whole advertised tools-list schema — names, descriptions, annotations and full input schemas — so a schema-detail change fails there.

### MCP exceptions

`completions` is the one tool that does not take its command's arguments or call its handler. On the command line, it is a subcommand that `cli.rs` mounts from `cw_cli::completion::command()`. `run` prints its script through the sink after parsing, before `constellation_core::start`, so it never builds a runtime or a `Command`.

The MCP `completions` tool takes its own `CompletionArgs` input, a `shell`. Both the schema's values and the parse read them from the `completions` command mounted on the root command (STD-01 R25). Its direct closure in `tools()` ignores the runtime and origin and calls `cw_cli::completion::script` directly with the root command, without `mcp::call`, `Command`, `command::run`, or `cw_app::exec`, so no warnings attach. Its result is an object with a `script` field, while the command line prints the raw script even with `--json`.

`hub_register`, `node_register` and `template_register` are deprecated aliases for `hub_add`, `node_add` and `template_add`, with the same arguments and handler. Each alias has a deprecation description (`<noun>_register is deprecated. Use <noun>_add instead.`) instead of the command summary, and appends a `warnings` entry with that notice after any store or audit warnings from the same call (`legacy_register` in `mcp/mod.rs`).
