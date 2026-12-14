//! The Hub repositories: rows of the `hub` and `division` tables
//! ([`Hubs`]), of `membership` ([`Memberships`]), of `dependency`
//! ([`Dependencies`]) and of `orbit_binding` ([`OrbitBindings`]): how
//! workspaces relate to each other and to this machine's Orbit.
//!
//! This module holds the tables' SQL and row mappings. It returns owned
//! values. The cycle checks are the apps' rules, run inside the write that
//! adds a row.

use cw_sqlite::rusqlite::{Connection, params};
use std::path::Path;

use super::row::{self, Fields};
use crate::contract::{Dependency, Hub, Membership, OrbitBinding, WorkspaceId};
use crate::error::{BadRecord, Result};

type Rows<T> = Vec<std::result::Result<T, BadRecord>>;

/// Hubs as one read saw them.
#[derive(Clone, Copy, Debug)]
pub struct Hubs<'a> {
    conn: Option<&'a Connection>,
    path: &'a Path,
}

impl<'a> Hubs<'a> {
    pub(crate) fn new(conn: Option<&'a Connection>, path: &'a Path) -> Self {
        Self { conn, path }
    }

    /// Every valid Hub.
    ///
    /// # Errors
    ///
    /// The store's typed `Error` when the query fails.
    pub fn all(&self) -> std::result::Result<Vec<Hub>, cw_base::Error> {
        let Some(conn) = self.conn else {
            return Ok(Vec::new());
        };
        Ok(row::valid(hubs(conn, self.path)?))
    }

    /// The Hub row of `id`, if it is a Hub.
    ///
    /// # Errors
    ///
    /// As [`Hubs::all`].
    pub fn get(&self, id: &WorkspaceId) -> std::result::Result<Option<Hub>, cw_base::Error> {
        Ok(self.all()?.into_iter().find(|hub| &hub.workspace_id == id))
    }
}

/// Hubs inside one write.
#[derive(Debug)]
pub struct HubsMut<'a> {
    conn: &'a Connection,
    path: &'a Path,
}

impl<'a> HubsMut<'a> {
    pub(crate) fn new(conn: &'a Connection, path: &'a Path) -> Self {
        Self { conn, path }
    }

    /// Every valid Hub as this write sees it.
    ///
    /// # Errors
    ///
    /// As [`Hubs::all`].
    pub fn all(&self) -> std::result::Result<Vec<Hub>, cw_base::Error> {
        Hubs::new(Some(self.conn), self.path).all()
    }

    /// Store `hub`, adding its division when it is new.
    ///
    /// # Errors
    ///
    /// The store's typed `Error` when a statement fails.
    pub fn put(&mut self, hub: &Hub) -> std::result::Result<(), cw_base::Error> {
        if let Some(division) = &hub.division {
            row::execute(
                self.conn,
                self.path,
                "store a division in",
                "INSERT INTO division (name) VALUES (?1) ON CONFLICT (name) DO NOTHING",
                params![division.as_str()],
            )?;
        }
        row::execute(
            self.conn,
            self.path,
            "store a Hub in",
            "INSERT INTO hub (workspace_id, division) VALUES (?1, ?2)
             ON CONFLICT (workspace_id) DO UPDATE SET division = excluded.division",
            params![
                hub.workspace_id.as_str(),
                hub.division.as_ref().map(|division| division.as_str())
            ],
        )?;
        Ok(())
    }
}

/// Memberships as one read saw them.
#[derive(Clone, Copy, Debug)]
pub struct Memberships<'a> {
    conn: Option<&'a Connection>,
    path: &'a Path,
}

impl<'a> Memberships<'a> {
    pub(crate) fn new(conn: Option<&'a Connection>, path: &'a Path) -> Self {
        Self { conn, path }
    }

    /// Every valid membership.
    ///
    /// # Errors
    ///
    /// The store's typed `Error` when the query fails.
    pub fn all(&self) -> std::result::Result<Vec<Membership>, cw_base::Error> {
        let Some(conn) = self.conn else {
            return Ok(Vec::new());
        };
        Ok(row::valid(memberships(conn, self.path)?))
    }
}

/// Memberships inside one write.
#[derive(Debug)]
pub struct MembershipsMut<'a> {
    conn: &'a Connection,
    path: &'a Path,
}

impl<'a> MembershipsMut<'a> {
    pub(crate) fn new(conn: &'a Connection, path: &'a Path) -> Self {
        Self { conn, path }
    }

    /// Every valid membership as this write sees it.
    ///
    /// # Errors
    ///
    /// As [`Memberships::all`].
    pub fn all(&self) -> std::result::Result<Vec<Membership>, cw_base::Error> {
        Memberships::new(Some(self.conn), self.path).all()
    }

    /// Store `membership`, replacing the node's earlier one.
    ///
    /// # Errors
    ///
    /// The store's typed `Error` when a statement fails.
    pub fn put(&mut self, membership: &Membership) -> std::result::Result<(), cw_base::Error> {
        row::execute(
            self.conn,
            self.path,
            "store a membership in",
            "INSERT INTO membership (hub_id, node_id, joined_at) VALUES (?1, ?2, ?3)
             ON CONFLICT (node_id) DO UPDATE SET
                hub_id = excluded.hub_id, joined_at = excluded.joined_at",
            params![
                membership.hub_id.as_str(),
                membership.node_id.as_str(),
                row::timestamp(membership.joined_at)?,
            ],
        )?;
        Ok(())
    }

    /// Take `node` out of its Hub; `false` when it was in none.
    ///
    /// # Errors
    ///
    /// The store's typed `Error` when the statement fails.
    pub fn delete(&mut self, node: &WorkspaceId) -> std::result::Result<bool, cw_base::Error> {
        Ok(row::execute(
            self.conn,
            self.path,
            "forget a membership in",
            "DELETE FROM membership WHERE node_id = ?1",
            params![node.as_str()],
        )? > 0)
    }
}

/// Dependencies as one read saw them.
#[derive(Clone, Copy, Debug)]
pub struct Dependencies<'a> {
    conn: Option<&'a Connection>,
    path: &'a Path,
}

impl<'a> Dependencies<'a> {
    pub(crate) fn new(conn: Option<&'a Connection>, path: &'a Path) -> Self {
        Self { conn, path }
    }

    /// Every valid dependency.
    ///
    /// # Errors
    ///
    /// The store's typed `Error` when the query fails.
    pub fn all(&self) -> std::result::Result<Vec<Dependency>, cw_base::Error> {
        let Some(conn) = self.conn else {
            return Ok(Vec::new());
        };
        Ok(row::valid(dependencies(conn, self.path)?))
    }
}

/// Dependencies inside one write.
#[derive(Debug)]
pub struct DependenciesMut<'a> {
    conn: &'a Connection,
    path: &'a Path,
}

impl<'a> DependenciesMut<'a> {
    pub(crate) fn new(conn: &'a Connection, path: &'a Path) -> Self {
        Self { conn, path }
    }

    /// Every valid dependency as this write sees it.
    ///
    /// # Errors
    ///
    /// As [`Dependencies::all`].
    pub fn all(&self) -> std::result::Result<Vec<Dependency>, cw_base::Error> {
        Dependencies::new(Some(self.conn), self.path).all()
    }

    /// Forget every dependency `workspace` has, not those on it.
    ///
    /// # Errors
    ///
    /// The store's typed `Error` when the statement fails.
    pub fn clear(&mut self, workspace: &WorkspaceId) -> std::result::Result<(), cw_base::Error> {
        row::execute(
            self.conn,
            self.path,
            "forget dependencies in",
            "DELETE FROM dependency WHERE workspace_id = ?1",
            params![workspace.as_str()],
        )?;
        Ok(())
    }

    /// Store `dependency`; one already there is left as it is.
    ///
    /// # Errors
    ///
    /// The store's typed `Error` when the statement fails.
    pub fn put(&mut self, dependency: &Dependency) -> std::result::Result<(), cw_base::Error> {
        row::execute(
            self.conn,
            self.path,
            "store a dependency in",
            "INSERT INTO dependency (workspace_id, depends_on) VALUES (?1, ?2)
             ON CONFLICT (workspace_id, depends_on) DO NOTHING",
            params![
                dependency.workspace_id.as_str(),
                dependency.depends_on.as_str()
            ],
        )?;
        Ok(())
    }
}

/// Orbit bindings as one read saw them.
#[derive(Clone, Copy, Debug)]
pub struct OrbitBindings<'a> {
    conn: Option<&'a Connection>,
    path: &'a Path,
}

impl<'a> OrbitBindings<'a> {
    pub(crate) fn new(conn: Option<&'a Connection>, path: &'a Path) -> Self {
        Self { conn, path }
    }

    /// Every valid binding.
    ///
    /// # Errors
    ///
    /// The store's typed `Error` when the query fails.
    pub fn all(&self) -> std::result::Result<Vec<OrbitBinding>, cw_base::Error> {
        let Some(conn) = self.conn else {
            return Ok(Vec::new());
        };
        Ok(row::valid(bindings(conn, self.path)?))
    }

    /// The binding of `id`, if any.
    ///
    /// # Errors
    ///
    /// As [`OrbitBindings::all`].
    pub fn get(
        &self,
        id: &WorkspaceId,
    ) -> std::result::Result<Option<OrbitBinding>, cw_base::Error> {
        Ok(self
            .all()?
            .into_iter()
            .find(|binding| &binding.workspace_id == id))
    }
}

/// Orbit bindings inside one write.
#[derive(Debug)]
pub struct OrbitBindingsMut<'a> {
    conn: &'a Connection,
    path: &'a Path,
}

impl<'a> OrbitBindingsMut<'a> {
    pub(crate) fn new(conn: &'a Connection, path: &'a Path) -> Self {
        Self { conn, path }
    }

    /// Every valid binding as this write sees it.
    ///
    /// # Errors
    ///
    /// As [`OrbitBindings::all`].
    pub fn all(&self) -> std::result::Result<Vec<OrbitBinding>, cw_base::Error> {
        OrbitBindings::new(Some(self.conn), self.path).all()
    }

    /// Store `binding`, replacing the workspace's earlier one and any other
    /// workspace's claim on the same Orbit workspace, which can no longer be
    /// true.
    ///
    /// # Errors
    ///
    /// The store's typed `Error` when a statement fails.
    pub fn put(&mut self, binding: &OrbitBinding) -> std::result::Result<(), cw_base::Error> {
        row::execute(
            self.conn,
            self.path,
            "store an Orbit binding in",
            "DELETE FROM orbit_binding WHERE orbit_workspace = ?1 AND workspace_id <> ?2",
            params![binding.orbit_workspace, binding.workspace_id.as_str()],
        )?;
        row::execute(
            self.conn,
            self.path,
            "store an Orbit binding in",
            "INSERT INTO orbit_binding (workspace_id, orbit_workspace, bound_at) VALUES (?1, ?2, ?3)
             ON CONFLICT (workspace_id) DO UPDATE SET
                orbit_workspace = excluded.orbit_workspace, bound_at = excluded.bound_at",
            params![
                binding.workspace_id.as_str(),
                binding.orbit_workspace,
                row::timestamp(binding.bound_at)?,
            ],
        )?;
        Ok(())
    }

    /// Forget the binding of `id`; `false` when there was none.
    ///
    /// # Errors
    ///
    /// The store's typed `Error` when the statement fails.
    pub fn delete(&mut self, id: &WorkspaceId) -> std::result::Result<bool, cw_base::Error> {
        Ok(row::execute(
            self.conn,
            self.path,
            "forget an Orbit binding in",
            "DELETE FROM orbit_binding WHERE workspace_id = ?1",
            params![id.as_str()],
        )? > 0)
    }
}

/// The first bad row of the four tables, for a write's refusal.
pub(crate) fn first_bad(conn: &Connection, path: &Path) -> Result<Option<BadRecord>> {
    let mut found = row::bad(hubs(conn, path)?);
    found.extend(row::bad(memberships(conn, path)?));
    found.extend(row::bad(dependencies(conn, path)?));
    found.extend(row::bad(bindings(conn, path)?));
    Ok(found.into_iter().next())
}

pub(super) fn rejected_records(
    conn: &Connection,
    path: &Path,
) -> Result<Vec<super::RejectedRecord>> {
    let mut found = super::rejected("hub", hubs(conn, path)?);
    found.extend(super::rejected("membership", memberships(conn, path)?));
    found.extend(super::rejected("dependency", dependencies(conn, path)?));
    found.extend(super::rejected("orbit_binding", bindings(conn, path)?));
    Ok(found)
}

fn hubs(conn: &Connection, path: &Path) -> Result<Rows<Hub>> {
    let raws = row::select(
        conn,
        path,
        "read the Hubs in",
        "SELECT workspace_id, division FROM hub ORDER BY workspace_id",
        (),
        2,
    )?;
    Ok(raws
        .into_iter()
        .map(|raw| {
            let mut fields = Fields::new(raw, path, 0);
            Ok(Hub {
                workspace_id: fields.parsed(0, "workspace_id")?,
                division: fields.opt_parsed(1, "division")?,
            })
        })
        .collect())
}

fn memberships(conn: &Connection, path: &Path) -> Result<Rows<Membership>> {
    let raws = row::select(
        conn,
        path,
        "read the memberships in",
        "SELECT node_id, hub_id, joined_at FROM membership ORDER BY hub_id, node_id",
        (),
        3,
    )?;
    Ok(raws
        .into_iter()
        .map(|raw| {
            let mut fields = Fields::with_key(raw, path, &[1, 0]);
            let node_id = fields.parsed(0, "node_id")?;
            Ok(Membership {
                hub_id: fields.parsed(1, "hub_id")?,
                node_id,
                joined_at: fields.time(2, "joined_at")?,
            })
        })
        .collect())
}

fn dependencies(conn: &Connection, path: &Path) -> Result<Rows<Dependency>> {
    let raws = row::select(
        conn,
        path,
        "read the dependencies in",
        "SELECT workspace_id, depends_on FROM dependency ORDER BY workspace_id, depends_on",
        (),
        2,
    )?;
    Ok(raws
        .into_iter()
        .map(|raw| {
            let mut fields = Fields::with_key(raw, path, &[0, 1]);
            Ok(Dependency {
                workspace_id: fields.parsed(0, "workspace_id")?,
                depends_on: fields.parsed(1, "depends_on")?,
            })
        })
        .collect())
}

fn bindings(conn: &Connection, path: &Path) -> Result<Rows<OrbitBinding>> {
    let raws = row::select(
        conn,
        path,
        "read the Orbit bindings in",
        "SELECT workspace_id, orbit_workspace, bound_at FROM orbit_binding ORDER BY workspace_id",
        (),
        3,
    )?;
    Ok(raws
        .into_iter()
        .map(|raw| {
            let mut fields = Fields::new(raw, path, 0);
            Ok(OrbitBinding {
                workspace_id: fields.parsed(0, "workspace_id")?,
                orbit_workspace: fields.text(1, "orbit_workspace")?,
                bound_at: fields.time(2, "bound_at")?,
            })
        })
        .collect())
}
