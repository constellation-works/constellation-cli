//! `tool uninstall`: take off a tool this CLI installed. It never deletes
//! the tool's data directory and never touches an external install.

use constellation_store::contract::Tool;
use constellation_store::tree::Entry;

use super::install::Mode;
use super::{Error, ToolState, UninstallReport, rule};
use crate::composition::Ctx;

/// Largest marker file read back; a version string is far smaller.
const MARKER_LIMIT: u64 = 256;

/// Where a confirmed uninstall records the version it is removing. It sits
/// beside the tool directory, so removing the tree never removes it.
fn marker_path(host: &crate::host::Host, tool: Tool) -> std::path::PathBuf {
    host.machine()
        .tools_dir()
        .join(format!(".{}.uninstalling", tool.name()))
}

/// Remove completions, then the managed link, then the tool's directory and
/// row, so a failed completion or link removal leaves the installed binary
/// runnable and retryable. A marker written before the unlink proves a
/// confirmed uninstall started, so a retry after the link is gone but the
/// tree survived can finish; a registry row alone never authorizes that.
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

    let snapshot = host.store().read()?;
    let status = super::probe::probe_in(host, tool, &snapshot)?;
    let data_dir = match status.data_dir.clone() {
        Some(dir) if !matches!(host.tree().entry(&dir)?, Entry::Missing) => Some(dir),
        Some(_) | None => None,
    };
    let tool_dir = host.machine().tools_dir().join(tool.name());
    // Older uninstalls could remove both link and tree before failing to
    // remove completions. A matching row identifies that leftover cleanup;
    // never use the row alone as authority to delete a surviving tree.
    let pending = if status.managed.is_none() && host.tree().entry(&tool_dir)? == Entry::Missing {
        snapshot
            .tool_installs()
            .get(tool)?
            .filter(|row| row.path == tool_dir.join(row.version.to_string()).join(tool.name()))
    } else {
        None
    };
    let marker = marker_path(host, tool);
    let marked = host
        .tree()
        .read_file(&marker, MARKER_LIMIT)?
        .map(|bytes| String::from_utf8_lossy(&bytes).trim().to_owned());
    let resumed = if status.managed.is_none() && pending.is_none() && marked.is_some() {
        snapshot.tool_installs().get(tool)?.filter(|row| {
            marked.as_deref() == Some(row.version.to_string().as_str())
                && row.path == tool_dir.join(row.version.to_string()).join(tool.name())
        })
    } else {
        None
    };
    drop(snapshot);
    let resuming = resumed.is_some();
    let pending = pending.or(resumed);
    let version = status
        .managed
        .as_ref()
        .map(|managed| managed.version.to_string())
        .or_else(|| pending.as_ref().map(|row| row.version.to_string()));
    let Some(version) = version else {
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
        super::install::remove_completions(host, tool)?;
        if status.managed.is_some() {
            let link = host.machine().bin_dir().join(tool.name());
            host.tree().write_file(&marker, version.as_bytes())?;
            if let Err(err) = host.tree().remove_link(&link) {
                // The binary stays linked, so nothing is half-removed; a
                // leftover marker would only matter once the link is gone.
                let _ = host.tree().remove_file(&marker);
                return Err(err.into());
            }
        }
        if status.managed.is_some() || resuming {
            host.tree().remove_tree(&tool_dir)?;
        }
        host.store()
            .write(|tx| tx.tool_installs().delete(tool).map(|_removed| ()))?;
        host.tree().remove_file(&marker)?;
    }
    Ok(UninstallReport {
        tool,
        version: Some(version),
        removed: true,
        dry_run: mode == Mode::Plan,
        data_dir,
    })
}
