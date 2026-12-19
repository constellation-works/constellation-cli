//! `status`: each subject's part and the steps it suggests, from reads only.

use super::{Error, Outcome, Report};
use crate::app::home;
use crate::app::hub;
use crate::app::plugin;
use crate::app::tool;
use crate::composition::Ctx;
use crate::next;

/// What exists and what to do next. Creates nothing, not even the home
/// directory.
pub(super) fn show(ctx: &Ctx<'_>) -> Result<Outcome, Error> {
    let snapshot = ctx.state().store().read()?;
    let rejected = snapshot.bad_records()?;
    let (home, mut steps) = home::inspect(ctx).map_err(cw_base::Error::from)?;
    let (tools, tool_steps) = tool::inspect(ctx, &snapshot).map_err(cw_base::Error::from)?;
    steps.extend(tool_steps);
    let (plugins, plugin_steps) = plugin::inspect(ctx, &snapshot).map_err(cw_base::Error::from)?;
    steps.extend(plugin_steps);
    let (hubs, unattached, hub_steps) =
        hub::inspect(ctx, &snapshot).map_err(cw_base::Error::from)?;
    steps.extend(hub_steps);
    Ok(Outcome::Shown(Report {
        home,
        tools,
        plugins,
        hubs,
        unattached,
        rejected,
        next: next::ordered(steps),
    }))
}
