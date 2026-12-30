//! Wires parsing, output, runtime and dispatch; imports cli, command, error, mcp and output.
//!
//! `constellation`: the command-line surface over `constellation-core`.
//!
//! `run` is wiring only: parse, let the kit (cw-cli) make the one terminal
//! decision and open the output sink, start logging, start the core's
//! runtime (the home directory, the registry, the clock, the audit log, the
//! machine's ports),
//! hand the command to its app through the kit's chokepoint, render the
//! result, then settle its audit record and print a failed audit write as a
//! warning. See ARCHITECTURE.md for the layers and docs/design/0-constellation-cli/
//! for the design.

// Nothing in this crate uses `print!`: the output module writes to locked
// handles so a closed pipe is an error value, not a panic (STD-01 R13).
#![deny(clippy::print_stderr, clippy::print_stdout)]
// Unit tests use unwrap/expect for fixture setup; production call sites remain linted.
#![cfg_attr(
    test,
    allow(
        clippy::expect_used,
        clippy::unwrap_used,
        reason = "unit tests assert fixture setup"
    )
)]

mod cli;
mod command;
mod error;
mod mcp;
mod output;

use constellation_core::{APP, Env, Origin, Surface};
use cw_cli::{Logging, Probe};
use std::ffi::OsString;
use std::process::ExitCode;

use cli::Invocation;

pub use cli::every_command;
pub use mcp::server as mcp_server;

/// The Markdown table of every environment variable the CLI reads: the
/// kit's, which the kit declares and lists (`KIT_VARS`), then the CLI's own,
/// the machine's (`PATH`, each tool's home, each provider's folder), which
/// go in the slice passed to `table`. `docs/usage.md` holds this table, and
/// a golden test keeps the two equal.
#[must_use]
pub fn env_table() -> String {
    constellation_core::env::table(
        constellation_core::APP,
        constellation_core::host::MACHINE_VARS,
    )
}

/// Run the CLI against `args`, the process arguments, and `env`, the
/// environment `main` captured once.
#[must_use]
pub fn run(args: &[OsString], env: &Env) -> ExitCode {
    // One probe of the streams; the kit decides colour, width and mode
    // from it and the captured environment.
    let probe = Probe::detect();
    let help_width = output::decide(env, probe, None).width();

    let parsed = match cli::Cli::parse_args(args, help_width) {
        Ok(parsed) => parsed,
        Err(err) => {
            let requested = cli::raw_requested_format(args);
            return output::finish_parse_error(&err, env, probe, requested);
        }
    };

    let (global, migration) = match &parsed {
        cli::Parsed::Cli(cli, migration) => (&cli.global, migration.as_deref()),
        cli::Parsed::Completions { global, .. } => (global, None),
    };
    let mut sink = output::sink(output::decide(env, probe, global.requested_format()));
    if let Err(err) = global.check() {
        return output::finish(&mut sink, Err(err), migration, None);
    }

    Logging::from_env(env, APP).init();

    let (cli, migration) = match parsed {
        cli::Parsed::Cli(cli, migration) => (cli, migration),
        cli::Parsed::Completions {
            matches, command, ..
        } => return output::finish_completions(&mut sink, &matches, &command),
    };

    let runtime = match constellation_core::start(env, cli.global.root.as_deref()) {
        Ok(runtime) => runtime,
        Err(err) => return output::finish(&mut sink, Err(err), migration.as_deref(), None),
    };

    // The actor is the user the environment claims; the audit line records
    // it only when it reads as an identifier.
    let origin = Origin::new(Surface::CLI, env.user().map(str::to_owned));

    let command = match cli.command {
        Invocation::Run(command) => command,
        // The server names each call's origin itself, from the client.
        Invocation::Mcp(_args) => {
            return match mcp::serve(runtime) {
                Ok(()) => ExitCode::SUCCESS,
                Err(err) => output::fail(&mut sink, &err),
            };
        }
    };

    let (code, warning) = command::run(
        command,
        &runtime,
        &origin,
        || output::completion_scripts(&cli::root_command()),
        |outcome| {
            output::finish(
                &mut sink,
                outcome,
                migration.as_deref(),
                Some(runtime.state().machine()),
            )
        },
    );

    if let Some(warning) = warning {
        output::audit_warning(&mut sink, &warning);
    }

    code
}

#[cfg(test)]
mod tests;
