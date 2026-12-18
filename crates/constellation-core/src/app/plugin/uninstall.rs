//! `plugin uninstall`: the tool's own removal, then the record. A plugin
//! this CLI did not record is left to the tool.

use constellation_store::contract::PluginRef;

use super::orbit;
use super::{Error, UninstallReport};
use crate::composition::Ctx;

/// Remove `plugin` from its tool and forget it.
pub(super) fn uninstall(
    ctx: &Ctx<'_>,
    plugin: &PluginRef,
    dry_run: bool,
) -> Result<UninstallReport, Error> {
    let host = ctx.state();
    let Some(record) = host.store().read()?.plugin_installs().get(plugin)? else {
        return Ok(UninstallReport {
            plugin: plugin.clone(),
            namespace: None,
            version: None,
            removed_from_tool: false,
            removed: false,
            dry_run,
        });
    };
    let orbit = orbit::require(host)?;
    if !dry_run {
        orbit::require_ready(host, &orbit)?;
    }
    let held = orbit::held(host, &orbit)?
        .iter()
        .any(|held| held.namespace == record.namespace.as_str());
    if !dry_run {
        if held {
            orbit::remove(host, &orbit, &record.namespace)?;
        }
        super::install::prune(
            host,
            &super::rule::staged_dir(host.machine().home(), plugin, &record.version),
        )?;
        host.store()
            .write(|tx| tx.plugin_installs().delete(plugin).map(|_removed| ()))?;
    }
    Ok(UninstallReport {
        plugin: plugin.clone(),
        namespace: Some(record.namespace),
        version: Some(record.version),
        removed_from_tool: held,
        removed: true,
        dry_run,
    })
}
