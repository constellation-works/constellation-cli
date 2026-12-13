//! The workspaces repository: rows of the `workspace` table, with the
//! `label` and `workspace_tool` rows that belong to each.
//!
//! This module holds the tables' SQL and the mapping between a row and
//! [`Workspace`], [`Label`] and [`WorkspaceTool`]. It returns owned values.

use cw_sqlite::rusqlite::{Connection, params};
use std::path::{Path, PathBuf};

use super::row::{self, Fields};
use crate::contract::{Label, StepState, TemplatePin, Tool, Workspace, WorkspaceId, WorkspaceTool};
use crate::error::{BadRecord, Result};

/// Every column, in the order [`into_workspace`] reads them.
const COLUMNS: &str = "id, name, path, remote, branch, description, origin, state, template, \
                       template_digest, created_at, updated_at";

/// Workspaces as one read saw them. A store that does not exist yet reads
/// as empty.
#[derive(Clone, Copy, Debug)]
pub struct Workspaces<'a> {
    conn: Option<&'a Connection>,
    path: &'a Path,
}

impl<'a> Workspaces<'a> {
    pub(crate) fn new(conn: Option<&'a Connection>, path: &'a Path) -> Self {
        Self { conn, path }
    }

    /// Every valid workspace, by name.
    ///
    /// # Errors
    ///
    /// The store's typed `Error` when the query fails.
    pub fn all(&self) -> std::result::Result<Vec<Workspace>, cw_base::Error> {
        let Some(conn) = self.conn else {
            return Ok(Vec::new());
        };
        Ok(row::valid(all_rows(conn, self.path)?))
    }

    /// The valid workspace `id`, if any.
    ///
    /// # Errors
    ///
    /// As [`Workspaces::all`].
    pub fn get(&self, id: &WorkspaceId) -> std::result::Result<Option<Workspace>, cw_base::Error> {
        Ok(self
            .all()?
            .into_iter()
            .find(|workspace| &workspace.id == id))
    }

    /// The labels of `id`, by key.
    ///
    /// # Errors
    ///
    /// As [`Workspaces::all`].
    pub fn labels(&self, id: &WorkspaceId) -> std::result::Result<Vec<Label>, cw_base::Error> {
        let Some(conn) = self.conn else {
            return Ok(Vec::new());
        };
        Ok(row::valid(labels(conn, self.path, id)?))
    }

    /// The tools `id` uses, in tool order.
    ///
    /// # Errors
    ///
    /// As [`Workspaces::all`].
    pub fn tools(
        &self,
        id: &WorkspaceId,
    ) -> std::result::Result<Vec<WorkspaceTool>, cw_base::Error> {
        let Some(conn) = self.conn else {
            return Ok(Vec::new());
        };
        Ok(row::valid(tools(conn, self.path, Some(id))?))
    }

    /// Every row of the three tables that failed validation (STD-02 R32).
    ///
    /// # Errors
    ///
    /// As [`Workspaces::all`].
    pub fn bad_records(&self) -> std::result::Result<Vec<BadRecord>, cw_base::Error> {
        let Some(conn) = self.conn else {
            return Ok(Vec::new());
        };
        Ok(first_bad_all(conn, self.path)?)
    }
}

/// Workspaces inside one write.
#[derive(Debug)]
pub struct WorkspacesMut<'a> {
    conn: &'a Connection,
    path: &'a Path,
}

impl<'a> WorkspacesMut<'a> {
    pub(crate) fn new(conn: &'a Connection, path: &'a Path) -> Self {
        Self { conn, path }
    }

    /// Every valid workspace as this write sees it.
    ///
    /// # Errors
    ///
    /// As [`Workspaces::all`].
    pub fn all(&self) -> std::result::Result<Vec<Workspace>, cw_base::Error> {
        self.read().all()
    }

    /// The workspace `id` as this write sees it.
    ///
    /// # Errors
    ///
    /// As [`Workspaces::all`].
    pub fn get(&self, id: &WorkspaceId) -> std::result::Result<Option<Workspace>, cw_base::Error> {
        self.read().get(id)
    }

    /// The labels of `id` as this write sees them.
    ///
    /// # Errors
    ///
    /// As [`Workspaces::all`].
    pub fn labels(&self, id: &WorkspaceId) -> std::result::Result<Vec<Label>, cw_base::Error> {
        self.read().labels(id)
    }

    /// The tools of `id` as this write sees them.
    ///
    /// # Errors
    ///
    /// As [`Workspaces::all`].
    pub fn tools(
        &self,
        id: &WorkspaceId,
    ) -> std::result::Result<Vec<WorkspaceTool>, cw_base::Error> {
        self.read().tools(id)
    }

    /// This write as a read.
    fn read(&self) -> Workspaces<'_> {
        Workspaces::new(Some(self.conn), self.path)
    }

    /// Store `workspace`, replacing the row of its id. A name or path
    /// another row holds fails the statement: the caller checks first.
    ///
    /// # Errors
    ///
    /// The store's typed `Error` when the statement fails.
    pub fn put(&mut self, workspace: &Workspace) -> std::result::Result<(), cw_base::Error> {
        let (template, digest) = match &workspace.template {
            Some(pin) => (Some(pin.template.clone()), Some(pin.digest.to_string())),
            None => (None, None),
        };
        row::execute(
            self.conn,
            self.path,
            "store a workspace in",
            "INSERT INTO workspace (
                id, name, path, remote, branch, description, origin, state, template,
                template_digest, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
             ON CONFLICT (id) DO UPDATE SET
                name = excluded.name, path = excluded.path, remote = excluded.remote,
                branch = excluded.branch, description = excluded.description,
                origin = excluded.origin, state = excluded.state,
                template = excluded.template, template_digest = excluded.template_digest,
                updated_at = excluded.updated_at",
            params![
                workspace.id.as_str(),
                workspace.name.as_str(),
                workspace.path.to_string_lossy(),
                workspace.remote,
                workspace.branch,
                workspace.description,
                workspace.origin.as_str(),
                workspace.state.as_str(),
                template,
                digest,
                row::timestamp(workspace.created_at)?,
                row::timestamp(workspace.updated_at)?,
            ],
        )?;
        Ok(())
    }

    /// Forget the workspace `id` and every row that belongs to it; `false`
    /// when there was none.
    ///
    /// # Errors
    ///
    /// The store's typed `Error` when the statement fails.
    pub fn delete(&mut self, id: &WorkspaceId) -> std::result::Result<bool, cw_base::Error> {
        let removed = row::execute(
            self.conn,
            self.path,
            "forget a workspace in",
            "DELETE FROM workspace WHERE id = ?1",
            params![id.as_str()],
        )?;
        Ok(removed > 0)
    }

    /// Set the label `label.key` of `id` to `label.value`.
    ///
    /// # Errors
    ///
    /// The store's typed `Error` when the statement fails.
    pub fn put_label(
        &mut self,
        id: &WorkspaceId,
        label: &Label,
    ) -> std::result::Result<(), cw_base::Error> {
        row::execute(
            self.conn,
            self.path,
            "store a label in",
            "INSERT INTO label (workspace_id, key, value) VALUES (?1, ?2, ?3)
             ON CONFLICT (workspace_id, key) DO UPDATE SET value = excluded.value",
            params![id.as_str(), label.key, label.value],
        )?;
        Ok(())
    }

    /// Forget every label of `id`.
    ///
    /// # Errors
    ///
    /// The store's typed `Error` when the statement fails.
    pub fn clear_labels(&mut self, id: &WorkspaceId) -> std::result::Result<(), cw_base::Error> {
        row::execute(
            self.conn,
            self.path,
            "forget labels in",
            "DELETE FROM label WHERE workspace_id = ?1",
            params![id.as_str()],
        )?;
        Ok(())
    }

    /// Forget every tool `id` uses.
    ///
    /// # Errors
    ///
    /// The store's typed `Error` when the statement fails.
    pub fn clear_tools(&mut self, id: &WorkspaceId) -> std::result::Result<(), cw_base::Error> {
        row::execute(
            self.conn,
            self.path,
            "forget workspace tools in",
            "DELETE FROM workspace_tool WHERE workspace_id = ?1",
            params![id.as_str()],
        )?;
        Ok(())
    }

    /// Record that `id` uses `tool.tool`, in `tool.state`.
    ///
    /// # Errors
    ///
    /// The store's typed `Error` when the statement fails.
    pub fn put_tool(
        &mut self,
        id: &WorkspaceId,
        tool: WorkspaceTool,
    ) -> std::result::Result<(), cw_base::Error> {
        row::execute(
            self.conn,
            self.path,
            "store a workspace tool in",
            "INSERT INTO workspace_tool (workspace_id, tool, state) VALUES (?1, ?2, ?3)
             ON CONFLICT (workspace_id, tool) DO UPDATE SET state = excluded.state",
            params![id.as_str(), tool.tool.name(), tool.state.as_str()],
        )?;
        Ok(())
    }
}

type Rows<T> = Vec<std::result::Result<T, BadRecord>>;

/// The first bad row of the three tables, for a write's refusal.
pub(crate) fn first_bad(conn: &Connection, path: &Path) -> Result<Option<BadRecord>> {
    Ok(first_bad_all(conn, path)?.into_iter().next())
}

fn first_bad_all(conn: &Connection, path: &Path) -> Result<Vec<BadRecord>> {
    let mut found = row::bad(all_rows(conn, path)?);
    found.extend(row::bad(all_labels(conn, path)?));
    found.extend(row::bad(tools(conn, path, None)?));
    Ok(found)
}

fn all_rows(conn: &Connection, path: &Path) -> Result<Rows<Workspace>> {
    let raws = row::select(
        conn,
        path,
        "read the workspaces in",
        &format!("SELECT {COLUMNS} FROM workspace ORDER BY name"),
        (),
        12,
    )?;
    Ok(raws
        .into_iter()
        .map(|raw| into_workspace(Fields::new(raw, path, 0)))
        .collect())
}

fn into_workspace(mut fields: Fields<'_>) -> std::result::Result<Workspace, BadRecord> {
    let id = fields.parsed(0, "id")?;
    let name = fields.parsed(1, "name")?;
    let path = PathBuf::from(fields.text(2, "path")?);
    let remote = fields.opt_text(3, "remote")?;
    let branch = fields.text(4, "branch")?;
    let description = fields.opt_text(5, "description")?;
    let origin = fields.parsed(6, "origin")?;
    let state = fields.parsed::<StepState>(7, "state")?;
    let template = match (
        fields.opt_text(8, "template")?,
        fields.opt_parsed(9, "template_digest")?,
    ) {
        (Some(template), Some(digest)) => Some(TemplatePin { template, digest }),
        (None, None) => None,
        (Some(_), None) | (None, Some(_)) => {
            return Err(fields.bad("template", "a template without its digest, or the reverse"));
        }
    };
    Ok(Workspace {
        id,
        name,
        path,
        remote,
        branch,
        description,
        origin,
        state,
        template,
        created_at: fields.time(10, "created_at")?,
        updated_at: fields.time(11, "updated_at")?,
    })
}

fn labels(conn: &Connection, path: &Path, id: &WorkspaceId) -> Result<Rows<Label>> {
    let raws = row::select(
        conn,
        path,
        "read the labels in",
        "SELECT workspace_id, key, value FROM label WHERE workspace_id = ?1 ORDER BY key",
        params![id.as_str()],
        3,
    )?;
    Ok(raws
        .into_iter()
        .map(|raw| into_label(Fields::new(raw, path, 0)))
        .collect())
}

fn all_labels(conn: &Connection, path: &Path) -> Result<Rows<Label>> {
    let raws = row::select(
        conn,
        path,
        "read the labels in",
        "SELECT workspace_id, key, value FROM label ORDER BY workspace_id, key",
        (),
        3,
    )?;
    Ok(raws
        .into_iter()
        .map(|raw| into_label(Fields::new(raw, path, 0)))
        .collect())
}

fn into_label(mut fields: Fields<'_>) -> std::result::Result<Label, BadRecord> {
    let _owner: WorkspaceId = fields.parsed(0, "workspace_id")?;
    Ok(Label {
        key: fields.text(1, "key")?,
        value: fields.text(2, "value")?,
    })
}

fn tools(conn: &Connection, path: &Path, id: Option<&WorkspaceId>) -> Result<Rows<WorkspaceTool>> {
    let raws = match id {
        Some(id) => row::select(
            conn,
            path,
            "read the workspace tools in",
            "SELECT workspace_id, tool, state FROM workspace_tool WHERE workspace_id = ?1",
            params![id.as_str()],
            3,
        )?,
        None => row::select(
            conn,
            path,
            "read the workspace tools in",
            "SELECT workspace_id, tool, state FROM workspace_tool",
            (),
            3,
        )?,
    };
    let mut rows: Rows<WorkspaceTool> = raws
        .into_iter()
        .map(|raw| {
            let mut fields = Fields::new(raw, path, 0);
            let _owner: WorkspaceId = fields.parsed(0, "workspace_id")?;
            Ok(WorkspaceTool {
                tool: fields.parsed::<Tool>(1, "tool")?,
                state: fields.parsed(2, "state")?,
            })
        })
        .collect();
    rows.sort_by_key(|row| row.as_ref().map(|tool| tool.tool).ok());
    Ok(rows)
}
