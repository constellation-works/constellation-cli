//! `status`: each subject's part and the steps it suggests, from reads only.

use super::{Error, Outcome, Report};
use crate::app::{home, tool};
use crate::composition::Ctx;
use crate::next;

/// What exists and what to do next. Creates nothing, not even the home
/// directory.
pub(super) fn show(ctx: &Ctx<'_>) -> Result<Outcome, Error> {
    let (home, mut steps) = home::inspect(ctx).map_err(cw_base::Error::from)?;
    let (tools, tool_steps) = tool::inspect(ctx).map_err(cw_base::Error::from)?;
    steps.extend(tool_steps);
    Ok(Outcome::Shown(Report {
        home,
        tools,
        next: next::ordered(steps),
    }))
}
