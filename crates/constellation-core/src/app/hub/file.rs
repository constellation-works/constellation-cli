//! The files a workspace carries that the CLI writes: its own
//! `constellation.toml`, a Hub's `[[node]]` entries and the generated block
//! of its `INDEX.md`, and the Formation house file.

use constellation_store::contract::{Manifest, ManifestNode, ManifestTemplate, WorkspaceId};
use constellation_store::manifest::{self, MANIFEST_FILE, MANIFEST_LIMIT};
use constellation_store::tree::Change;
use std::path::{Path, PathBuf};

use super::rule;
use super::{Error, FileChange, FileReport};
use crate::host::Host;

/// The most bytes `INDEX.md` or `AGENTS.md` may hold for the CLI to edit.
const TEXT_LIMIT: u64 = 1024 * 1024;

/// What [`sync_index`] does when the Hub has no `INDEX.md`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum IndexMissing {
    /// Write a new one: the Hub is being made.
    Create,
    /// Leave it missing: the user removed it.
    Leave,
}

/// Resolve a manifest node path physically, including its nearest existing
/// ancestor when the node is absent. A final link is never a node directory.
pub(super) fn node_place(
    host: &Host,
    hub: &Path,
    relative: &str,
) -> Result<Option<PathBuf>, cw_base::Error> {
    let Some(place) = rule::under(hub, relative) else {
        return Ok(None);
    };
    let Some(root) = host.tree().canonical(hub)? else {
        return Ok(None);
    };
    if matches!(
        host.tree().entry(&place)?,
        constellation_store::tree::Entry::Link { .. }
    ) {
        return Ok(None);
    }
    let mut probe = place.as_path();
    loop {
        if let Some(resolved) = host.tree().canonical(probe)? {
            if !resolved.starts_with(&root) {
                return Ok(None);
            }
            let Ok(suffix) = place.strip_prefix(probe) else {
                return Ok(None);
            };
            let candidate = resolved.join(suffix);
            return Ok((candidate != root).then_some(candidate));
        }
        if matches!(
            host.tree().entry(probe)?,
            constellation_store::tree::Entry::Link { .. }
        ) {
            return Ok(None);
        }
        let Some(parent) = probe.parent() else {
            return Ok(None);
        };
        probe = parent;
    }
}

/// The manifest in `dir`, or `None` when it has none.
///
/// # Errors
///
/// `manifest_invalid` when the file does not parse; the tree's errors.
pub(super) fn read(host: &Host, dir: &Path) -> Result<Option<Manifest>, cw_base::Error> {
    let path = dir.join(MANIFEST_FILE);
    match host.tree().read_shared(&path, MANIFEST_LIMIT)? {
        Some(text) => Ok(Some(manifest::parse_manifest(&path, &text)?)),
        None => Ok(None),
    }
}

/// Compare the user-owned parts of two complete, marked index files.
fn same_index(current: &[u8], seed: &[u8]) -> bool {
    let outside = |bytes: &[u8]| rule::splice_index(std::str::from_utf8(bytes).ok()?, "");
    matches!((outside(current), outside(seed)), (Some(left), Some(right)) if left == right)
}

/// What writing `bytes` at `path` would do, without writing.
pub(super) fn planned(
    host: &Host,
    path: &Path,
    bytes: &[u8],
) -> Result<FileChange, cw_base::Error> {
    Ok(match host.tree().read_shared(path, TEXT_LIMIT)? {
        None => FileChange::WouldCreate,
        Some(held) if held == bytes => FileChange::Unchanged,
        Some(held) if path.ends_with("INDEX.md") && same_index(&held, bytes) => {
            FileChange::Unchanged
        }
        Some(_) => FileChange::WouldKeep,
    })
}

/// Write `found` as the manifest in `dir`: the CLI's own file, so it is
/// rewritten when it differs.
pub(super) fn write(
    host: &Host,
    dir: &Path,
    found: &Manifest,
    dry_run: bool,
) -> Result<FileReport, cw_base::Error> {
    let path = dir.join(MANIFEST_FILE);
    let text = manifest::render_manifest(found);
    let change = if dry_run {
        match host.tree().read_shared(&path, MANIFEST_LIMIT)? {
            None => FileChange::WouldCreate,
            Some(held) if held == text.as_bytes() => FileChange::Unchanged,
            Some(_) => FileChange::Replaced,
        }
    } else {
        file_change(host.tree().write_shared(&path, text.as_bytes())?)
    };
    Ok(FileReport { path, change })
}

/// `change` as a file report's change.
pub(super) fn file_change(change: Change) -> FileChange {
    match change {
        Change::Created => FileChange::Created,
        Change::Replaced => FileChange::Replaced,
        Change::Kept => FileChange::Kept,
        Change::Unchanged | Change::Removed => FileChange::Unchanged,
    }
}

/// `nodes` with `entry` in place of the entry of the same id, or added.
pub(super) fn put_node(nodes: &mut Vec<ManifestNode>, entry: ManifestNode) {
    match nodes.iter_mut().find(|node| node.id == entry.id) {
        Some(slot) => *slot = entry,
        None => nodes.push(entry),
    }
}

/// `nodes` without the entry of `id`.
pub(super) fn drop_node(nodes: &mut Vec<ManifestNode>, id: &WorkspaceId) {
    nodes.retain(|node| &node.id != id);
}

/// `templates` with `entry` in place of the entry of the same name, or
/// added.
pub(super) fn put_template(templates: &mut Vec<ManifestTemplate>, entry: ManifestTemplate) {
    match templates.iter_mut().find(|found| found.name == entry.name) {
        Some(slot) => *slot = entry,
        None => templates.push(entry),
    }
}

/// Rewrite the generated block of the Hub's `INDEX.md` from its manifest.
/// A missing file is created only for [`IndexMissing::Create`]; one
/// without the markers is left alone.
pub(super) fn sync_index(
    host: &Host,
    hub_dir: &Path,
    found: &Manifest,
    missing: IndexMissing,
    dry_run: bool,
) -> Result<Option<FileReport>, cw_base::Error> {
    let path = hub_dir.join("INDEX.md");
    let block = rule::index_block(&found.nodes);
    let text = match host.tree().read_shared(&path, TEXT_LIMIT)? {
        Some(held) => {
            let held = String::from_utf8_lossy(&held).into_owned();
            match rule::splice_index(&held, &block) {
                Some(text) => text,
                None => return Ok(None),
            }
        }
        None if missing == IndexMissing::Create => {
            rule::new_index(found.workspace.name.as_str(), &block)
        }
        None => return Ok(None),
    };
    let change = if dry_run {
        match host.tree().read_shared(&path, TEXT_LIMIT)? {
            None => FileChange::WouldCreate,
            Some(held) if held == text.as_bytes() => FileChange::Unchanged,
            Some(_) => FileChange::Replaced,
        }
    } else {
        file_change(host.tree().write_shared(&path, text.as_bytes())?)
    };
    Ok(Some(FileReport { path, change }))
}

/// Write the Formation house file when it is missing, and name it in
/// `AGENTS.md` when that file is there and does not name it.
pub(super) fn formation_house(
    host: &Host,
    dir: &Path,
    dry_run: bool,
) -> Result<Vec<FileReport>, Error> {
    let mut out = Vec::new();
    let house = dir.join(rule::FORMATION_HOUSE);
    stays_inside(host, dir, &house)?;
    let change = if dry_run {
        planned(host, &house, rule::FORMATION_HOUSE_TEXT.as_bytes())?
    } else {
        if let Some(parent) = house.parent() {
            host.tree().ensure_shared_dir(parent)?;
        }
        file_change(host.tree().create_shared(
            &house,
            rule::FORMATION_HOUSE_TEXT.as_bytes(),
            false,
        )?)
    };
    out.push(FileReport {
        path: house,
        change,
    });
    let agents = dir.join("AGENTS.md");
    // A link (AGENTS.md is often one to CLAUDE.md) is left alone.
    let regular = matches!(
        host.tree().entry(&agents)?,
        constellation_store::tree::Entry::File { .. }
    );
    if regular
        && let Some(held) = host.tree().read_shared(&agents, TEXT_LIMIT)?
        && let Some(text) = rule::name_house_file(&String::from_utf8_lossy(&held))
    {
        let change = if dry_run {
            FileChange::Replaced
        } else {
            file_change(host.tree().write_shared(&agents, text.as_bytes())?)
        };
        out.push(FileReport {
            path: agents,
            change,
        });
    }
    Ok(out)
}

/// Refuse `path` when the part of it that exists resolves outside `root`:
/// a link in `docs` or `docs/domain` must not carry a write out of the
/// workspace (STD-05 R6). Only existing parts are resolved; the missing
/// names are appended as spelled.
fn stays_inside(host: &Host, root: &Path, path: &Path) -> Result<(), Error> {
    let Some(inside) = host.tree().canonical(root)? else {
        return Ok(());
    };
    let mut probe = path.to_path_buf();
    loop {
        if let Some(resolved) = host.tree().canonical(&probe)? {
            if resolved.starts_with(&inside) {
                return Ok(());
            }
            return Err(Error::PathLeavesWorkspace {
                path: path.to_path_buf(),
                resolved,
                root: root.to_path_buf(),
            });
        }
        // A dangling link is not "missing": resolve what it points at.
        if let constellation_store::tree::Entry::Link { .. } = host.tree().entry(&probe)? {
            return Err(Error::PathLeavesWorkspace {
                path: path.to_path_buf(),
                resolved: probe,
                root: root.to_path_buf(),
            });
        }
        if !probe.pop() || probe == root {
            return Ok(());
        }
    }
}

/// Whether any of `markers` is in `dir`.
pub(super) fn any_present(
    host: &Host,
    dir: &Path,
    markers: &[&str],
) -> Result<bool, cw_base::Error> {
    for marker in markers {
        if host.tree().entry(&dir.join(marker))? != constellation_store::tree::Entry::Missing {
            return Ok(true);
        }
    }
    Ok(false)
}
