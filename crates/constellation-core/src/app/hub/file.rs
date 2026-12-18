//! The files a workspace carries that the CLI writes: its own
//! `constellation.toml`, a Hub's `[[node]]` entries and the generated block
//! of its `INDEX.md`, and the Formation house file.

use constellation_store::contract::{
    Manifest, ManifestNode, ManifestTemplate, Tool, WorkspaceId, WorkspaceName, WorkspaceRef,
};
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

/// How [`write_with`] handles an existing manifest at `dir`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WriteMode {
    /// Rewrite `constellation.toml` when its bytes differ.
    Replace,
    /// Publish a missing `constellation.toml` without replacing an
    /// intervening writer.
    CreateMissing,
}

/// The trigger for writing a Hub's manifest and syncing its index.
#[derive(Clone, Copy)]
pub(super) enum HubWrite<'a> {
    /// Setup always syncs the index, even when the manifest needs no write.
    Sync { write: bool, missing: IndexMissing },
    /// Update writes and syncs only when changed or missing.
    ChangedOrMissing(&'a Manifest),
    /// Remove and own-Hub update write only on their caller's condition.
    Changed(bool),
    /// Publish a missing destination manifest without replacing an
    /// intervening writer, then sync the index if present.
    CreateMissing,
}

/// Identity and location used to construct a Hub's node entry.
pub(super) struct NodeEntry<'a> {
    pub id: &'a WorkspaceId,
    pub name: &'a WorkspaceName,
    pub path: &'a Path,
    pub remote: &'a Option<String>,
    pub branch: &'a str,
    pub tools: &'a [Tool],
    pub depends_on: Vec<WorkspaceRef>,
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
            let candidate = if suffix.as_os_str().is_empty() {
                resolved
            } else {
                resolved.join(suffix)
            };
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

/// Check every existing component so a link cannot leave and re-enter the Hub.
pub(super) fn template_place(
    host: &Host,
    hub: &Path,
    relative: &str,
) -> Result<bool, cw_base::Error> {
    use constellation_store::tree::Entry;
    use std::path::Component;
    let Some(root) = host.tree().canonical(hub)? else {
        return Ok(false);
    };
    let mut probe = hub.to_path_buf();
    let mut components = Path::new(relative).components().peekable();
    while let Some(component) = components.next() {
        match component {
            Component::Normal(name) => probe.push(name),
            Component::CurDir => continue,
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return Ok(false),
        }
        let entry = host.tree().entry(&probe)?;
        if components.peek().is_none() && matches!(entry, Entry::Link { .. }) {
            return Ok(false);
        }
        match host.tree().canonical(&probe)? {
            Some(resolved) if !resolved.starts_with(&root) => return Ok(false),
            None if matches!(entry, Entry::Link { .. }) => return Ok(false),
            Some(_) | None => {}
        }
    }
    Ok(true)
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
    let outside = |bytes: &[u8]| rule::splice_index(bytes, "");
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

/// Publish a missing `constellation.toml` in `dir` without replacing an
/// intervening writer.
pub(super) fn create(
    host: &Host,
    dir: &Path,
    found: &Manifest,
    dry_run: bool,
) -> Result<FileReport, Error> {
    let path = dir.join(MANIFEST_FILE);
    let text = manifest::render_manifest(found);
    let change = if dry_run {
        match host.tree().read_shared(&path, MANIFEST_LIMIT)? {
            None => FileChange::WouldCreate,
            Some(held) if held == text.as_bytes() => FileChange::Unchanged,
            Some(held) => {
                let existing = manifest::parse_manifest(&path, &held)?;
                return Err(conflicting_manifest(dir, found, Some(existing)));
            }
        }
    } else {
        let journal = host.machine().staging_dir().join("template-files");
        match host
            .tree()
            .create_shared(&path, text.as_bytes(), false, &journal)?
        {
            Change::Created => FileChange::Created,
            Change::Unchanged => FileChange::Unchanged,
            Change::Kept => {
                let existing = read(host, dir)?;
                return Err(conflicting_manifest(dir, found, existing));
            }
            Change::Replaced => FileChange::Replaced,
            Change::Removed => FileChange::Unchanged,
        }
    };
    Ok(FileReport { path, change })
}

/// Translate an existing manifest observed instead of an absent destination
/// into a conflict error without overwriting it.
fn conflicting_manifest(dir: &Path, expected: &Manifest, observed: Option<Manifest>) -> Error {
    match observed {
        Some(existing) if existing.workspace.id != expected.workspace.id => Error::IdConflict {
            hub: expected.workspace.name.to_string(),
            path: dir.to_path_buf(),
            expected: expected.workspace.id.clone(),
            found: existing.workspace.id,
        },
        Some(_) | None => Error::DestinationOccupied {
            path: dir.join(MANIFEST_FILE),
        },
    }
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

/// Refuse credentials in a manifest before copying or writing it.
pub(super) fn check_credentials(found: &Manifest) -> Result<(), Error> {
    if found.nodes.iter().any(|node| {
        node.remote
            .as_deref()
            .is_some_and(crate::app::catalog::rule::has_credentials)
    }) || found
        .templates
        .iter()
        .any(|template| crate::app::catalog::rule::has_credentials(&template.source))
    {
        return Err(Error::RemoteCredentials);
    }
    Ok(())
}

/// Write a Hub's manifest and sync its index according to the caller's trigger.
pub(super) fn write_hub(
    host: &Host,
    dir: &Path,
    after: &Manifest,
    trigger: HubWrite<'_>,
    dry_run: bool,
) -> Result<Vec<FileReport>, Error> {
    check_credentials(after)?;
    let (mode, sync, missing) = match trigger {
        HubWrite::Sync { write, missing } => (write.then_some(WriteMode::Replace), true, missing),
        HubWrite::ChangedOrMissing(before) => {
            let changed = after != before || read(host, dir)?.is_none();
            (
                changed.then_some(WriteMode::Replace),
                changed,
                IndexMissing::Leave,
            )
        }
        HubWrite::Changed(changed) => (
            changed.then_some(WriteMode::Replace),
            changed,
            IndexMissing::Leave,
        ),
        HubWrite::CreateMissing => (Some(WriteMode::CreateMissing), true, IndexMissing::Leave),
    };
    let mut files = Vec::new();
    match mode {
        Some(WriteMode::Replace) => files.push(self::write(host, dir, after, dry_run)?),
        Some(WriteMode::CreateMissing) => files.push(self::create(host, dir, after, dry_run)?),
        None => {}
    }
    if sync && let Some(index) = sync_index(host, dir, after, missing, dry_run)? {
        files.push(index);
    }
    Ok(files)
}

/// Build a node entry, omitting tools inherited from its Hub.
pub(super) fn node_entry(hub: &Manifest, hub_path: &Path, node: NodeEntry<'_>) -> ManifestNode {
    let hub_tools = hub
        .hub
        .as_ref()
        .map(|found| found.tools.as_slice())
        .unwrap_or_default();
    ManifestNode {
        id: node.id.clone(),
        name: node.name.clone(),
        path: rule::inside(hub_path, node.path),
        remote: node.remote.clone(),
        branch: Some(node.branch.to_owned()),
        tools: if node.tools == hub_tools {
            Vec::new()
        } else {
            node.tools.to_vec()
        },
        depends_on: node.depends_on,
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
/// Only the block's bytes change: the rest of the file is spliced through as
/// bytes, so user text that is not UTF-8 survives. A missing file is created
/// only for [`IndexMissing::Create`]; one without the markers is left alone.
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
        Some(held) => match rule::splice_index(&held, &block) {
            Some(text) => text,
            None => return Ok(None),
        },
        None if missing == IndexMissing::Create => {
            rule::new_index(found.workspace.name.as_str(), &block).into_bytes()
        }
        None => return Ok(None),
    };
    let change = if dry_run {
        match host.tree().read_shared(&path, TEXT_LIMIT)? {
            None => FileChange::WouldCreate,
            Some(held) if held == text => FileChange::Unchanged,
            Some(_) => FileChange::Replaced,
        }
    } else {
        file_change(host.tree().write_shared(&path, &text)?)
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
        let journal = host.machine().staging_dir().join("template-files");
        file_change(host.tree().create_shared(
            &house,
            rule::FORMATION_HOUSE_TEXT.as_bytes(),
            false,
            &journal,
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
        && let Some(text) = rule::name_house_file(&held)
    {
        let change = if dry_run {
            FileChange::Replaced
        } else {
            file_change(host.tree().write_shared(&agents, &text)?)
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
