//! The `init` command: create the home directory, its registry, the
//! default config and the guide skill, and link the skill where agents
//! find it. The handler maps the arguments to the `home` app's `Command`,
//! calls `app::home::exec`, and turns the `Outcome` into a payload
//! (STD-02 R2).

use clap::Args;
use constellation_core::app::home::{self, CompletionScript, Outcome};
use constellation_core::{AuditWarning, Error, Origin, Runtime};
use cw_mcp::schemars::JsonSchema;
use serde::Deserialize;
use std::path::PathBuf;

use crate::output::{InitPayload, Output, Payload};

pub(super) const INIT_EXAMPLES: &str = "\
Examples:
  constellation init
  constellation init --dry-run
  constellation --root ~/scratch init --skill-dir ~/scratch/skills

A completed non-dry-run init appends a start and an outcome to the audit
log, audit.jsonl. A second run leaves the setup files and registry records
unchanged and reports completed steps unchanged. Extra guide entries remain
in place. A listable extra entry gets its own kept step only when it does not
obstruct a shipped file. A file or link at a directory prefix of a shipped
file stays in place, and each blocked shipped file gets a kept step naming
the obstruction. An entry whose name cannot be listed gets no step, and a
scoped run without --skill-dir reports its guide link skipped.
A successful --dry-run reports each step and writes nothing, including audit
records. A zero-byte registry.db with no nonempty registry.db-wal is an empty
store: --dry-run prints a plan even when the WAL sidecars are absent. A
nonempty write-ahead log beside a registry shorter than two bytes is damage
and fails with store_corrupt. A healthy registry that lacks registry.db-wal
or registry.db-shm, and a registry whose sidecars both exist but whose
write-ahead log cannot be read without recovery, fail --dry-run with
store_wal_unavailable and print no plan. Make an unreadable sidecar readable
again. Leave any registry.db-journal intact: without one, or with clean
journal residue, an ordinary same-home `constellation init` restores missing
sidecars and rebuilds a log it can open; with a hot registry.db-journal,
recover it first before retrying init. The damage check runs only when a
sidecar is missing, and skips when a registry.db-journal sits beside it: the
journal may restore the file, so a missing sidecar fails with
store_wal_unavailable. Without a journal, a file that is not a database fails
with store_corrupt; other damage fails with store_corrupt when
registry.db-wal is absent or empty, and with store_wal_unavailable when
registry.db-wal has content.
Under --root the guide is linked only into --skill-dir.";

/// Arguments to `init`, and the `init` tool's input.
#[derive(Debug, Args, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "cw_mcp::schemars")]
pub(crate) struct InitArgs {
    /// Also link the guide skill into this skills folder [default: none]
    #[arg(long, value_name = "DIR")]
    #[serde(default)]
    pub(crate) skill_dir: Option<PathBuf>,

    /// Report each step and write nothing [default: false]
    #[arg(long)]
    #[serde(default)]
    pub(crate) dry_run: bool,
}

/// Run `init` through the `home` app, pass the payload to `finish`, then
/// settle the audit record.
pub(super) fn run<R>(
    args: InitArgs,
    runtime: &Runtime,
    origin: &Origin,
    completions: Vec<CompletionScript>,
    finish: impl FnOnce(Result<Output, Error>) -> R,
) -> (R, Option<AuditWarning>) {
    let command = home::Command::Init {
        skill_dir: args.skill_dir,
        dry_run: args.dry_run,
        completions,
    };
    let (outcome, audit) = home::exec(runtime, origin, command).into_parts();
    let rendered = finish(outcome.map(output));
    (rendered, audit.settle())
}

/// The app's outcome as the payload every output mode renders, and the
/// line that says where the CLI's programs go when `PATH` lacks it.
fn output(outcome: Outcome) -> Output {
    match outcome {
        Outcome::Initialized(report) => {
            let notice = if report.bin_on_path {
                None
            } else {
                Some(format!(
                    "add the CLI's programs to PATH in your shell profile: {}",
                    report.path_line
                ))
            };
            Output {
                notice,
                ..Output::new(Payload::Init(InitPayload::from(&report)))
            }
        }
    }
}
