//! The `status` command: what exists and what to do next. The handler
//! maps the arguments to the `status` app's `Command`, calls
//! `app::status::exec`, and turns the `Outcome` into a payload (STD-02 R2).

use clap::Args;
use constellation_core::app::status::{self, Outcome};
use constellation_core::{AuditWarning, Error, Origin, Runtime};
use cw_mcp::schemars::JsonSchema;
use serde::Deserialize;

use crate::output::{Output, Payload, StatusPayload};

pub(super) const STATUS_EXAMPLES: &str = "\
Examples:
  constellation status
  constellation status --json
  constellation status --json | jq -r '.next[0].command'

Writes nothing and works before init. NEXT lists what to run, what
unblocks the most first.";

/// Arguments to `status`, and the `status` tool's input: none of its own;
/// the global flags apply.
#[derive(Debug, Args, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "cw_mcp::schemars")]
pub(crate) struct StatusArgs {}

/// Run `status` through the `status` app against `runtime` for `origin`,
/// pass the payload to `finish`, then settle the (empty) audit record.
pub(super) fn run<R>(
    _args: StatusArgs,
    runtime: &Runtime,
    origin: &Origin,
    finish: impl FnOnce(Result<Output, Error>) -> R,
) -> (R, Option<AuditWarning>) {
    let (outcome, audit) = status::exec(runtime, origin, status::Command::Show).into_parts();
    let rendered = finish(outcome.map(output));
    (rendered, audit.settle())
}

/// The app's outcome as the payload every output mode renders.
fn output(outcome: Outcome) -> Output {
    match outcome {
        Outcome::Shown(report) => Output::new(Payload::Status(StatusPayload::from(&report)))
            .with_rejected(&report.rejected),
    }
}
