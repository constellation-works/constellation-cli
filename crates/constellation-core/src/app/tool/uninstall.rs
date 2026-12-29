//! `tool uninstall`: take off a tool this CLI installed. It never deletes
//! the tool's data directory and never touches an external install.

use constellation_store::contract::{Tool, Version};
use constellation_store::tree::Entry;
use std::path::{Path, PathBuf};

use super::install::Mode;
use super::{Error, ToolState, UninstallReport, probe, rule};
use crate::composition::Ctx;
use crate::host::Host;

/// Largest marker file read back; a version string is far smaller.
const MARKER_LIMIT: u64 = 256;

/// Read a valid uninstall version from the marker file, if present. Only a
/// regular file whose trimmed contents parse as a canonical `Version`
/// authorizes resuming an interrupted uninstall.
fn read_marker(host: &Host, marker: &Path) -> Result<Option<Version>, Error> {
    if !matches!(host.tree().entry(marker)?, Entry::File { .. }) {
        return Ok(None);
    }
    let Some(bytes) = host.tree().read_file(marker, MARKER_LIMIT)? else {
        return Ok(None);
    };
    let Ok(text) = std::str::from_utf8(&bytes) else {
        return Ok(None);
    };
    let trimmed = text.trim();
    let Ok(version) = trimmed.parse::<Version>() else {
        return Ok(None);
    };
    Ok((version.to_string() == trimmed).then_some(version))
}

/// Only matching, complete version inventories authorize removal. A retry
/// reads the current contents again, even if an earlier removal got partway.
fn clean_versions(host: &Host, tool: Tool, dir: &Path, mode: Mode) -> Result<Vec<PathBuf>, Error> {
    let tree = host.tree();
    let names = match tree.list(dir) {
        Ok(names) => names,
        Err(_) => return Ok(vec![dir.to_owned()]),
    };
    let mut kept = Vec::new();
    // list omits non-UTF-8 names. Check for unlisted entries without descending
    // into known directories. Report their parent when a name cannot be shown.
    let listed: Vec<_> = names.iter().map(String::as_str).collect();
    if tree.entry(dir)? != Entry::Missing
        && !tree
            .walk(dir, &listed)
            .is_ok_and(|walk| walk.entries.is_empty())
    {
        kept.push(dir.to_owned());
    }
    for name in names {
        let path = dir.join(&name);
        let owned = name.parse::<Version>().is_ok_and(|version| {
            version.to_string() == name && probe::owns_tree(host, tool, &version, &path)
        });
        if !owned {
            kept.push(path);
        } else if mode == Mode::Apply {
            tree.remove_tree(&path)?;
        }
    }
    if mode == Mode::Apply && kept.is_empty() {
        tree.prune_empty(dir)?;
    }
    Ok(kept)
}

/// The marker permits resuming after unlink, even with a missing or stale
/// registry row. Neither the marker nor the row proves ownership of files.
pub(super) fn uninstall(ctx: &Ctx<'_>, tool: Tool, mode: Mode) -> Result<UninstallReport, Error> {
    let _guard = super::mutation_guard(ctx, tool, mode)?;
    let host = ctx.state();
    super::ensure_managed_dirs(host)?;
    let recipe = rule::recipe(tool);
    for other in Tool::ALL {
        if rule::recipe(other).needs.contains(&tool)
            && probe::probe(host, other)?.state != ToolState::Absent
        {
            return Err(Error::Needed { tool, by: other });
        }
    }

    let tools = host.machine().tools_dir();
    let bin = host.machine().bin_dir();
    let snapshot = host.store().read()?;
    let managed = probe::managed_target(host, tool)?;
    let data_dir = match host.machine().dir(probe::data_dir_var(tool)) {
        Some(dir) if !matches!(host.tree().entry(&dir)?, Entry::Missing) => Some(dir),
        Some(_) | None => None,
    };
    let tool_dir = tools.join(tool.name());
    let marker = super::uninstall_marker_path(host, tool);
    let marked = if managed.is_none() {
        read_marker(host, &marker)?
    } else {
        None
    };
    // Older uninstalls could remove both link and tree before failing to
    // remove completions. A matching row identifies that leftover cleanup;
    // never use the row alone as authority to delete a surviving tree.
    let pending =
        if managed.is_none() && marked.is_none() && host.tree().entry(&tool_dir)? == Entry::Missing
        {
            snapshot
                .tool_installs()
                .get(tool)?
                .filter(|row| row.path == tool_dir.join(row.version.to_string()).join(tool.name()))
        } else {
            None
        };
    drop(snapshot);
    let resuming = marked.is_some();
    let version = managed
        .as_ref()
        .map(|(version, _)| version.to_string())
        .or_else(|| marked.as_ref().map(ToString::to_string))
        .or_else(|| pending.as_ref().map(|row| row.version.to_string()));
    let Some(version) = version else {
        let status = probe::probe(host, tool)?;
        if let Some((external, owner)) = probe::first_external(&status) {
            return Err(Error::External {
                tool,
                path: external.path.clone(),
                version: status.version.as_ref().map(ToString::to_string),
                owner: owner.as_str(),
                command: owner.remove_command(&recipe, external.installed_file()),
                note: None,
            });
        }
        return Ok(UninstallReport {
            tool,
            kept: if host.tree().entry(&tool_dir)? == Entry::Missing {
                Vec::new()
            } else {
                vec![tool_dir]
            },
            version: None,
            removed: false,
            dry_run: mode == Mode::Plan,
            data_dir,
        });
    };

    if mode == Mode::Apply {
        super::install::remove_completions(host, tool)?;
        if managed.is_some() {
            super::ensure_real_dir_or_missing(host, &tools)?;
            super::ensure_real_dir_or_missing(host, &bin)?;
            let link = bin.join(tool.name());
            host.tree().write_file(&marker, version.as_bytes())?;
            if let Err(err) = host.tree().remove_link(&link) {
                // The binary stays linked, so nothing is half-removed; a
                // leftover marker would only matter once the link is gone.
                let _ = host.tree().remove_file(&marker);
                return Err(err.into());
            }
        }
    }
    let kept = if managed.is_some() || resuming {
        clean_versions(host, tool, &tool_dir, mode)?
    } else {
        Vec::new()
    };
    if mode == Mode::Apply {
        host.store()
            .write(|tx| tx.tool_installs().delete(tool).map(|_removed| ()))?;
        super::clear_uninstall_marker(host, tool)?;
    }
    Ok(UninstallReport {
        tool,
        kept,
        version: Some(version),
        removed: true,
        dry_run: mode == Mode::Plan,
        data_dir,
    })
}
