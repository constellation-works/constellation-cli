//! `tool uninstall`: take off a tool this CLI installed. It never deletes
//! the tool's data directory and never touches an external install.

use constellation_store::contract::Tool;
use constellation_store::tree::Entry;

use super::install::Mode;
use super::{Error, ToolState, UninstallReport, rule};
use crate::composition::Ctx;

/// Remove the link, then the tool's directory under `tools/`, then the
/// row.
pub(super) fn uninstall(ctx: &Ctx<'_>, tool: Tool, mode: Mode) -> Result<UninstallReport, Error> {
    let _guard = super::mutation_guard(ctx, tool, mode)?;
    let host = ctx.state();
    let recipe = rule::recipe(tool);
    for other in Tool::ALL {
        if rule::recipe(other).needs.contains(&tool)
            && super::probe::probe(host, other)?.state != ToolState::Absent
        {
            return Err(Error::Needed { tool, by: other });
        }
    }

    let status = super::probe::probe(host, tool)?;
    let data_dir = match status.data_dir.clone() {
        Some(dir) if !matches!(host.tree().entry(&dir)?, Entry::Missing) => Some(dir),
        Some(_) | None => None,
    };
    let Some(managed) = status.managed.clone() else {
        if let Some((external, owner)) = super::probe::first_external(&status) {
            return Err(Error::External {
                tool,
                path: external.path.clone(),
                version: status.version.as_ref().map(ToString::to_string),
                owner: owner.as_str(),
                command: owner.remove_command(&recipe, &external.path),
            });
        }
        return Ok(UninstallReport {
            tool,
            version: None,
            removed: false,
            dry_run: mode == Mode::Plan,
            data_dir,
        });
    };

    if mode == Mode::Apply {
        let link = host.machine().bin_dir().join(tool.name());
        if matches!(host.tree().entry(&link)?, Entry::Link { .. }) {
            host.tree().remove_link(&link)?;
        }
        host.tree()
            .remove_tree(&host.machine().tools_dir().join(tool.name()))?;
        super::install::remove_completions(host, tool)?;
        host.store()
            .write(|tx| tx.tool_installs().delete(tool).map(|_removed| ()))?;
    }
    Ok(UninstallReport {
        tool,
        version: Some(managed.version.to_string()),
        removed: true,
        dry_run: mode == Mode::Plan,
        data_dir,
    })
}
