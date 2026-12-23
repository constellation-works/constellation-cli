//! The `init` payload and its human view: one row per step, what it did.

use constellation_core::app::home::{InitReport, Step};
use cw_cli::{Cell, Column, Role, Table};
use serde::Serialize;

/// What `init` did, as every output mode sees it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct InitPayload {
    /// The home directory.
    pub(crate) home: String,
    /// Whether this was a dry run, which wrote nothing.
    pub(crate) dry_run: bool,
    /// Each step, in order.
    pub(crate) steps: Vec<StepPayload>,
    /// The line that adds the CLI's programs to `PATH`.
    pub(crate) path_line: String,
    /// Whether `PATH` already holds them.
    pub(crate) bin_on_path: bool,
}

impl From<&InitReport> for InitPayload {
    fn from(report: &InitReport) -> Self {
        Self {
            home: report.home.display().to_string(),
            dry_run: report.dry_run,
            steps: report.steps.iter().map(StepPayload::from).collect(),
            path_line: report.path_line.clone(),
            bin_on_path: report.bin_on_path,
        }
    }
}

/// One step of `init`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct StepPayload {
    /// What the step makes.
    pub(crate) step: &'static str,
    /// Where.
    pub(crate) path: String,
    /// `created`, `unchanged`, `replaced`, `migrated`, `kept` or `skipped`.
    pub(crate) result: &'static str,
    /// Why, for a step kept or skipped, and where the previous bytes of a
    /// replaced guide file are saved; `null` otherwise.
    pub(crate) detail: Option<String>,
}

impl From<&Step> for StepPayload {
    fn from(step: &Step) -> Self {
        Self {
            step: step.what,
            path: step.path.display().to_string(),
            result: step.result.as_str(),
            detail: step.detail.clone(),
        }
    }
}

/// The steps as `STEP  PATH  RESULT  DETAIL`.
pub(super) fn to_table(init: &InitPayload) -> Table {
    let mut table = Table::new([
        Column::new("STEP"),
        Column::new("PATH"),
        Column::new("RESULT"),
        Column::new("DETAIL"),
    ]);
    for step in &init.steps {
        let role = match step.result {
            "kept" | "skipped" => Role::Warn,
            "unchanged" => Role::Muted,
            _ => Role::Ok,
        };
        let detail = step.detail.as_ref().map_or_else(
            || Cell::absent().role(Role::Muted),
            |detail| Cell::new(detail.clone()),
        );
        table = table.row([
            Cell::new(step.step),
            Cell::new(step.path.clone()),
            Cell::new(step.result).role(role),
            detail,
        ]);
    }
    table
}
