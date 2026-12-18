//! Where a registered workspace's id comes from, in the design's order:
//! its own `constellation.toml`, an entry in its Hub's manifest (by place,
//! then by remote), a registry row for this path, and else a new id. And
//! the collisions an id can meet: a copy at another existing path, a moved
//! checkout, a row the file outranks.

use constellation_store::contract::{Manifest, ManifestNode, Workspace, WorkspaceId};
use constellation_store::tree::Entry;
use std::path::Path;
use time::OffsetDateTime;

use super::book::Book;
use super::{Error, IdSource, file};
use crate::host::Host;

/// Where a Hub's manifest came from when loaded for setup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum HubOrigin {
    /// Read from the Hub's `constellation.toml` on disk.
    Disk,
    /// Synthesized from registry rows because the Hub's file was missing.
    Registry,
}

/// A Hub's manifest together with where it came from.
#[derive(Clone, Debug)]
pub(super) struct LoadedHubManifest {
    /// The parsed or synthesized manifest.
    pub(super) manifest: Manifest,
    /// Whether it came from disk or the registry.
    pub(super) origin: HubOrigin,
}

/// A registered workspace's id and what was found on the way.
#[derive(Clone, Debug)]
pub(super) struct Found {
    /// The id.
    pub(super) id: WorkspaceId,
    /// Where it came from.
    pub(super) source: IdSource,
    /// The workspace's own manifest, when it has one.
    pub(super) own: Option<Manifest>,
    /// Its entry in its Hub's manifest.
    pub(super) entry: Option<ManifestNode>,
    /// A row at this path under another id, which the file outranks.
    pub(super) replaced: Option<WorkspaceId>,
}

/// The id for the directory `place`.
pub(super) fn find(
    host: &Host,
    now: OffsetDateTime,
    book: &Book,
    place: &Path,
    hub: Option<(&Workspace, &LoadedHubManifest)>,
    new_id: bool,
) -> Result<Found, Error> {
    let own = file::read(host, place)?;
    let (entry, entry_source) = match hub {
        Some((hub_row, loaded)) => (
            entry_for(host, hub_row, &loaded.manifest, place)?,
            match loaded.origin {
                HubOrigin::Disk => IdSource::HubManifest,
                HubOrigin::Registry => IdSource::Registry,
            },
        ),
        None => (None, IdSource::Registry),
    };
    if let (Some(own), Some(entry), Some((hub_row, _))) = (&own, &entry, hub)
        && own.workspace.id != entry.id
        && !new_id
    {
        return Err(Error::IdConflict {
            hub: hub_row.name.to_string(),
            path: place.to_path_buf(),
            expected: entry.id.clone(),
            found: own.workspace.id.clone(),
        });
    }
    let (id, source) = if new_id {
        (host.mint_id(now)?, IdSource::NewId)
    } else if let Some(own) = &own {
        (own.workspace.id.clone(), IdSource::OwnFile)
    } else if let Some(entry) = &entry {
        (entry.id.clone(), entry_source)
    } else if let Some(row) = book.by_path(place) {
        (row.id.clone(), IdSource::Registry)
    } else {
        (host.mint_id(now)?, IdSource::Minted)
    };

    // A row of this id at a path that no longer exists is re-pointed here.
    if let Some(row) = book.by_id(&id)
        && row.path != place
        && host.tree().entry(&row.path)? == Entry::Dir
    {
        return Err(Error::IdDuplicate {
            id,
            path: place.to_path_buf(),
            other: row.path.clone(),
        });
    }
    let replaced = book
        .by_path(place)
        .filter(|row| row.id != id)
        .map(|row| row.id.clone());
    Ok(Found {
        id,
        source,
        own,
        entry,
        replaced,
    })
}

/// The entry of `manifest` for `place`: by its place inside the Hub, else
/// by its Git remote.
fn entry_for(
    host: &Host,
    hub: &Workspace,
    manifest: &Manifest,
    place: &Path,
) -> Result<Option<ManifestNode>, cw_base::Error> {
    let mut eligible = Vec::new();
    for node in &manifest.nodes {
        let path = match node.path.as_deref() {
            Some(relative) => match file::node_place(host, &hub.path, relative)? {
                Some(path) => Some(path),
                None => continue,
            },
            None => None,
        };
        if path.as_deref() == Some(place) {
            return Ok(Some(node.clone()));
        }
        eligible.push(node);
    }
    let Some(remote) = host.repository().origin_url(place).ok().flatten() else {
        return Ok(None);
    };
    let remote = crate::app::catalog::rule::strip_credentials(&remote);
    Ok(eligible
        .into_iter()
        .find(|node| node.remote.as_deref() == Some(remote.as_str()))
        .cloned())
}
