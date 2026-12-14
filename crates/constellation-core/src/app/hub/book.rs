//! The registry's workspaces as one value read once: rows, Hubs,
//! memberships, dependencies and Orbit bindings, with the lookups every
//! flow needs.

use constellation_store::contract::{
    Dependency, Hub, Label, Membership, OrbitBinding, Workspace, WorkspaceId, WorkspaceTool,
};
use constellation_store::{Snapshot, Tx};
use std::path::Path;

use crate::host::Host;

/// The registry's workspaces as one read saw them.
#[derive(Clone, Debug, Default)]
pub(super) struct Book {
    /// Every workspace, by name.
    pub(super) workspaces: Vec<Workspace>,
    /// Every Hub.
    pub(super) hubs: Vec<Hub>,
    /// Every membership.
    pub(super) memberships: Vec<Membership>,
    /// Every dependency.
    pub(super) dependencies: Vec<Dependency>,
    /// Every Orbit binding.
    pub(super) bindings: Vec<OrbitBinding>,
}

impl Book {
    /// The registry now.
    pub(super) fn read(host: &Host) -> Result<Self, cw_base::Error> {
        Self::of(&host.store().read()?)
    }

    /// The registry as `snapshot` sees it.
    pub(super) fn of(snapshot: &Snapshot) -> Result<Self, cw_base::Error> {
        Ok(Self {
            workspaces: snapshot.workspaces().all()?,
            hubs: snapshot.hubs().all()?,
            memberships: snapshot.memberships().all()?,
            dependencies: snapshot.dependencies().all()?,
            bindings: snapshot.orbit_bindings().all()?,
        })
    }

    /// The registry as the write `tx` sees it.
    pub(super) fn in_tx(tx: &mut Tx<'_>) -> Result<Self, cw_base::Error> {
        Ok(Self {
            workspaces: tx.workspaces().all()?,
            hubs: tx.hubs().all()?,
            memberships: tx.memberships().all()?,
            dependencies: tx.dependencies().all()?,
            bindings: tx.orbit_bindings().all()?,
        })
    }

    /// The workspace named `text`, or whose id is `text`.
    pub(super) fn find(&self, text: &str) -> Option<&Workspace> {
        self.workspaces
            .iter()
            .find(|found| found.name.as_str() == text || found.id.as_str() == text)
    }

    /// The workspace `id`.
    pub(super) fn by_id(&self, id: &WorkspaceId) -> Option<&Workspace> {
        self.workspaces.iter().find(|found| &found.id == id)
    }

    /// The workspace named `name`.
    pub(super) fn by_name(&self, name: &str) -> Option<&Workspace> {
        self.workspaces
            .iter()
            .find(|found| found.name.as_str() == name)
    }

    /// The workspace at `path`.
    pub(super) fn by_path(&self, path: &Path) -> Option<&Workspace> {
        self.workspaces.iter().find(|found| found.path == path)
    }

    /// Whether `id` is a Hub.
    pub(super) fn is_hub(&self, id: &WorkspaceId) -> bool {
        self.hubs.iter().any(|hub| &hub.workspace_id == id)
    }

    /// The Hub row of `id`.
    pub(super) fn hub(&self, id: &WorkspaceId) -> Option<&Hub> {
        self.hubs.iter().find(|hub| &hub.workspace_id == id)
    }

    /// The Hub `id` is a node of.
    pub(super) fn hub_of(&self, id: &WorkspaceId) -> Option<&Workspace> {
        self.memberships
            .iter()
            .find(|membership| &membership.node_id == id)
            .and_then(|membership| self.by_id(&membership.hub_id))
    }

    /// The membership of `id`.
    pub(super) fn membership(&self, id: &WorkspaceId) -> Option<&Membership> {
        self.memberships
            .iter()
            .find(|membership| &membership.node_id == id)
    }

    /// The nodes of the Hub `id`, by name.
    pub(super) fn members(&self, id: &WorkspaceId) -> Vec<&Workspace> {
        self.workspaces
            .iter()
            .filter(|found| {
                self.memberships
                    .iter()
                    .any(|membership| &membership.hub_id == id && membership.node_id == found.id)
            })
            .collect()
    }

    /// What `id` needs, by name.
    pub(super) fn depends_on(&self, id: &WorkspaceId) -> Vec<&Workspace> {
        self.workspaces
            .iter()
            .filter(|found| {
                self.dependencies.iter().any(|dependency| {
                    &dependency.workspace_id == id && dependency.depends_on == found.id
                })
            })
            .collect()
    }

    /// What needs `id`, by name.
    pub(super) fn needed_by(&self, id: &WorkspaceId) -> Vec<&Workspace> {
        self.workspaces
            .iter()
            .filter(|found| {
                self.dependencies.iter().any(|dependency| {
                    &dependency.depends_on == id && dependency.workspace_id == found.id
                })
            })
            .collect()
    }

    /// The Orbit binding of `id`.
    pub(super) fn binding(&self, id: &WorkspaceId) -> Option<&OrbitBinding> {
        self.bindings
            .iter()
            .find(|binding| &binding.workspace_id == id)
    }

    /// The names of every workspace.
    pub(super) fn names(&self) -> Vec<String> {
        self.workspaces
            .iter()
            .map(|found| found.name.to_string())
            .collect()
    }

    /// The names of every Hub.
    pub(super) fn hub_names(&self) -> Vec<String> {
        self.workspaces
            .iter()
            .filter(|found| self.is_hub(&found.id))
            .map(|found| found.name.to_string())
            .collect()
    }

    /// The Hub whose directory holds `path`, the innermost when Hubs nest.
    pub(super) fn hub_containing(&self, path: &Path) -> Option<&Workspace> {
        self.workspaces
            .iter()
            .filter(|found| self.is_hub(&found.id) && path.starts_with(&found.path))
            .max_by_key(|found| found.path.components().count())
    }
}

/// The labels and tools of one workspace, read once.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Extras {
    /// Its labels.
    pub(super) labels: Vec<Label>,
    /// Its tools.
    pub(super) tools: Vec<WorkspaceTool>,
}

impl Extras {
    /// The labels and tools of `id`.
    pub(super) fn read(host: &Host, id: &WorkspaceId) -> Result<Self, cw_base::Error> {
        let snapshot = host.store().read()?;
        Self::of(&snapshot, id)
    }

    pub(super) fn of(snapshot: &Snapshot, id: &WorkspaceId) -> Result<Self, cw_base::Error> {
        Ok(Self {
            labels: snapshot.workspaces().labels(id)?,
            tools: snapshot.workspaces().tools(id)?,
        })
    }
}
