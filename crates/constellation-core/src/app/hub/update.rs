//! `hub update` and `node update`: change only the fields given, in the
//! registry and in every manifest that carries them, and run the tool step
//! for the workspace's tools. The id never changes.

use constellation_store::contract::{
    Dependency, Hub, Label, Manifest, Membership, StepState, Tool, Workspace, WorkspaceId,
    WorkspaceTool,
};
use constellation_store::tree::Entry as TreeEntry;
use std::collections::BTreeMap;

use super::book::{Book, Extras};
use super::setup::{hub_manifest_unchecked, place, record_tools};
use super::{Error, FieldChange, FileReport, Role, UpdateReport, UpdateRequest, file, rule};
use crate::app::tool::{self, ToolState};
use crate::composition::Ctx;
use crate::next::{Next, Rank};

/// The workspace as `update` leaves it.
struct Applied {
    row: Workspace,
    division: Option<constellation_store::contract::DivisionName>,
    old_hub: Option<Workspace>,
    new_hub: Option<Workspace>,
    added_dependencies: Vec<WorkspaceId>,
    labels: Vec<Label>,
    tools: Vec<Tool>,
    is_hub: bool,
}

/// Apply `request` to the workspace it names.
pub(crate) fn update(
    ctx: &Ctx<'_>,
    role: Role,
    request: &UpdateRequest,
) -> Result<UpdateReport, Error> {
    if request
        .remote
        .as_deref()
        .is_some_and(crate::remote::has_credentials)
    {
        return Err(Error::RemoteCredentials);
    }
    let host = ctx.state();
    let book = Book::read(host)?;
    let row = book
        .find(&request.workspace)
        .cloned()
        .ok_or_else(|| Error::Unknown {
            text: request.workspace.clone(),
            known: book.names(),
        })?;
    let is_hub = book.is_hub(&row.id);
    match role {
        Role::Hub if !is_hub => {
            return Err(Error::NotAHub {
                name: row.name.to_string(),
                known: book.hub_names(),
            });
        }
        Role::Node if is_hub && book.membership(&row.id).is_none() && request.hub.is_none() => {
            return Err(Error::NotANode {
                name: row.name.to_string(),
            });
        }
        Role::Hub | Role::Node => {}
    }
    let extras = Extras::read(host, &row.id)?;
    let mut changes = Vec::new();
    let mut next_row = row.clone();

    if let Some(name) = &request.name
        && name != &row.name
    {
        if let Some(other) = book.by_name(name.as_str()) {
            return Err(Error::NameTaken {
                name: name.to_string(),
                holder: other.path.clone(),
            });
        }
        changes.push(change(
            "name",
            Some(row.name.to_string()),
            Some(name.to_string()),
        ));
        next_row.name = name.clone();
    }
    if let Some(text) = &request.path {
        let path = place(host, text)?;
        if path != row.path {
            if host.tree().entry(&path)? != TreeEntry::Dir {
                return Err(Error::PathMissing { path });
            }
            if let Some(other) = book.by_path(&path) {
                return Err(Error::PathRegistered {
                    path,
                    holder: other.name.to_string(),
                });
            }
            if let Some(own) = file::read(host, &path)?
                && own.workspace.id != row.id
            {
                return Err(Error::IdConflict {
                    hub: row.name.to_string(),
                    path,
                    expected: row.id.clone(),
                    found: own.workspace.id,
                });
            }
            changes.push(change(
                "path",
                Some(row.path.display().to_string()),
                Some(path.display().to_string()),
            ));
            next_row.path = path;
        }
    }
    set_text(
        &mut changes,
        "description",
        &mut next_row.description,
        request.description.as_ref(),
        str::to_owned,
    );
    set_text(
        &mut changes,
        "remote",
        &mut next_row.remote,
        request.remote.as_ref(),
        crate::remote::strip_credentials,
    );
    if let Some(branch) = &request.branch
        && branch != &row.branch
    {
        changes.push(change(
            "branch",
            Some(row.branch.clone()),
            Some(branch.clone()),
        ));
        next_row.branch = branch.clone();
    }

    let old_division = book.hub(&row.id).and_then(|found| found.division.clone());
    let mut division = old_division.clone();
    if let Some(given) = &request.division {
        if role != Role::Hub && !is_hub {
            return Err(Error::NotAHub {
                name: row.name.to_string(),
                known: book.hub_names(),
            });
        }
        if Some(given) != old_division.as_ref() {
            changes.push(change(
                "division",
                old_division.as_ref().map(ToString::to_string),
                Some(given.to_string()),
            ));
            division = Some(given.clone());
        }
    }

    let old_hub = book.hub_of(&row.id).cloned();
    let mut new_hub = old_hub.clone();
    if let Some(text) = &request.hub {
        let hub = super::setup::resolve_hub(&book, Some(text), None, None)?;
        if let Some(chain) = rule::hub_cycle(&book.memberships, &row.id, &hub.id) {
            return Err(Error::HubCycle {
                chain: chain
                    .iter()
                    .map(|id| {
                        book.by_id(id)
                            .map_or_else(|| id.to_string(), |found| found.name.to_string())
                    })
                    .collect(),
            });
        }
        if old_hub.as_ref().map(|found| &found.id) != Some(&hub.id) {
            changes.push(change(
                "hub",
                old_hub.as_ref().map(|found| found.name.to_string()),
                Some(hub.name.to_string()),
            ));
            new_hub = Some(hub);
        }
    }

    let mut added_dependencies: Vec<WorkspaceId> = Vec::new();
    for text in &request.dependencies {
        let known = book.find(text).ok_or_else(|| Error::DependencyUnknown {
            text: text.clone(),
            known: book.names(),
        })?;
        if let Some(chain) = rule::dependency_cycle(&book.dependencies, &row.id, &known.id) {
            return Err(Error::DependencyCycle {
                chain: chain
                    .iter()
                    .map(|id| {
                        book.by_id(id)
                            .map_or_else(|| id.to_string(), |found| found.name.to_string())
                    })
                    .collect(),
            });
        }
        let present = book
            .dependencies
            .iter()
            .any(|found| found.workspace_id == row.id && found.depends_on == known.id);
        if !present && !added_dependencies.contains(&known.id) {
            changes.push(change("dependency", None, Some(known.name.to_string())));
            added_dependencies.push(known.id.clone());
        }
    }

    let mut labels: BTreeMap<String, String> = extras
        .labels
        .iter()
        .map(|label| (label.key.clone(), label.value.clone()))
        .collect();
    for label in &request.labels {
        let old = labels.insert(label.key.clone(), label.value.clone());
        if old.as_ref() != Some(&label.value) {
            changes.push(change(
                &format!("label {}", label.key),
                old,
                Some(label.value.clone()),
            ));
        }
    }

    let mut tools: Vec<Tool> = extras.tools.iter().map(|found| found.tool).collect();
    for tool in rule::listed_tools(request.tools.iter().copied()) {
        if tool::status(host, tool)
            .map_err(cw_base::Error::from)?
            .state
            == ToolState::Absent
        {
            return Err(Error::ToolAbsent { tool });
        }
        if !tools.contains(&tool) {
            changes.push(change("tool", None, Some(tool.to_string())));
            tools.push(tool);
        }
    }
    let tools = rule::listed_tools(tools);

    let labels: Vec<Label> = labels
        .into_iter()
        .map(|(key, value)| Label { key, value })
        .collect();
    let plan = Applied {
        row: next_row,
        division,
        old_hub,
        new_hub,
        added_dependencies,
        labels,
        tools,
        is_hub,
    };
    // A pending Orbit step will be reported below. Validate its registry
    // before writing anything, using the same checks as workspace binding.
    let orbit_root = if !request.dry_run
        && extras
            .tools
            .iter()
            .any(|entry| entry.tool == Tool::Orbit && entry.state == StepState::Pending)
    {
        tool::orbit_root(host).map_err(cw_base::Error::from)?
    } else {
        None
    };
    let orbit_scope = tool::orbit_scope(host, orbit_root.as_deref());
    let orbit_mcp = tool::try_orbit_command(orbit_scope, "workspace init --mcp");
    // Check every affected manifest before writing any of them.
    if !request.dry_run {
        write_files(ctx, &book, &row, &plan, true)?;
    }
    let files = write_files(ctx, &book, &row, &plan, request.dry_run)?;
    if !request.dry_run {
        apply(ctx, &row, &plan)?;
        if plan.tools.contains(&Tool::Formation) {
            file::formation_house(host, &plan.row.path, false)?;
        }
        record_tools(host, &plan.row.id, &plan.row.path, &plan.tools)?;
    }
    let mut next = Vec::new();
    if !request.dry_run {
        for found in Extras::read(host, &row.id)?.tools {
            if found.state == StepState::Pending && found.tool != Tool::Formation {
                next.push(Next::new(
                    Rank::WorkspaceTool,
                    rule::tool_command(
                        found.tool,
                        &plan.row.path,
                        "",
                        orbit_mcp.as_deref().map_err(|path| *path),
                    ),
                    format!("{}'s step in {} is not done", found.tool, plan.row.name),
                ));
            }
        }
    }
    Ok(UpdateReport {
        role,
        id: row.id.clone(),
        name: plan.row.name.clone(),
        changes,
        files,
        next,
        dry_run: request.dry_run,
    })
}

/// One field's change.
fn change(field: &str, old: Option<String>, new: Option<String>) -> FieldChange {
    FieldChange {
        field: field.to_owned(),
        old,
        new,
    }
}

/// Set an optional text field when a new value is given. The report shows
/// the old value through `shown`, so a legacy remote's credentials never
/// reach the response.
fn set_text(
    changes: &mut Vec<FieldChange>,
    field: &str,
    slot: &mut Option<String>,
    given: Option<&String>,
    shown: fn(&str) -> String,
) {
    if let Some(given) = given
        && slot.as_ref() != Some(given)
    {
        changes.push(change(
            field,
            slot.as_deref().map(shown),
            Some(given.clone()),
        ));
        *slot = Some(given.clone());
    }
}

/// The registry's rows.
fn apply(ctx: &Ctx<'_>, old: &Workspace, plan: &Applied) -> Result<(), Error> {
    let host = ctx.state();
    host.store().write(|tx| {
        if plan.row != *old {
            tx.workspaces().put(&Workspace {
                updated_at: ctx.now(),
                ..plan.row.clone()
            })?;
        }
        if plan.is_hub {
            tx.hubs().put(&Hub {
                workspace_id: plan.row.id.clone(),
                division: plan.division.clone(),
            })?;
        }
        if let Some(hub) = &plan.new_hub
            && plan.old_hub.as_ref().map(|found| &found.id) != Some(&hub.id)
        {
            tx.memberships().put(&Membership {
                hub_id: hub.id.clone(),
                node_id: plan.row.id.clone(),
                joined_at: ctx.now(),
            })?;
        }
        for depends_on in &plan.added_dependencies {
            tx.dependencies().put(&Dependency {
                workspace_id: plan.row.id.clone(),
                depends_on: depends_on.clone(),
            })?;
        }
        let labels = tx.workspaces().labels(&plan.row.id)?;
        if labels != plan.labels {
            tx.workspaces().clear_labels(&plan.row.id)?;
            for label in &plan.labels {
                tx.workspaces().put_label(&plan.row.id, label)?;
            }
        }
        let tools = tx.workspaces().tools(&plan.row.id)?;
        for tool in &plan.tools {
            if !tools.iter().any(|found| found.tool == *tool) {
                tx.workspaces().put_tool(
                    &plan.row.id,
                    WorkspaceTool {
                        tool: *tool,
                        state: StepState::Pending,
                    },
                )?;
            }
        }
        Ok(())
    })?;
    Ok(())
}

/// Every manifest that carries what changed: the workspace's own, its old
/// and new Hub's, and those of Hubs whose nodes name it as a dependency.
fn write_files(
    ctx: &Ctx<'_>,
    book: &Book,
    old: &Workspace,
    plan: &Applied,
    dry_run: bool,
) -> Result<Vec<FileReport>, Error> {
    let host = ctx.state();
    let mut files = Vec::new();
    let row = &plan.row;

    let (mut own, missing_at_destination, was_missing) = match file::read(host, &row.path)? {
        Some(found) if found.workspace.id == row.id => (found, false, false),
        Some(found) => {
            return Err(Error::IdConflict {
                hub: row.name.to_string(),
                path: row.path.clone(),
                expected: row.id.clone(),
                found: found.workspace.id,
            });
        }
        None => {
            let mut found = hub_manifest_unchecked(host, book, old)?;
            if !plan.is_hub {
                found.hub = None;
            }
            // Only a path move targets a new destination whose manifest is missing;
            // an absent checkout on an unchanged path must not create or write one
            // when the node's own manifest fields did not change.
            (found, row.path != old.path, true)
        }
    };
    let before = own.clone();
    own.workspace.name = row.name.clone();
    own.workspace.description = row.description.clone();
    own.labels = plan
        .labels
        .iter()
        .map(|label| (label.key.clone(), label.value.clone()))
        .collect();
    if plan.is_hub {
        own.hub = Some(constellation_store::contract::ManifestHub {
            division: plan.division.clone(),
            tools: plan.tools.clone(),
        });
    }
    let write_own = missing_at_destination || own != before;
    if plan.is_hub {
        let trigger = if write_own && was_missing {
            file::HubWrite::CreateMissing
        } else {
            file::HubWrite::Changed(write_own)
        };
        files.extend(file::write_hub(host, &row.path, &own, trigger, dry_run)?);
    } else if write_own {
        file::check_credentials(&own)?;
        let report = if was_missing {
            file::create(host, &row.path, &own, dry_run)?
        } else {
            file::write(host, &row.path, &own, dry_run)?
        };
        files.push(report);
    }

    // The Hub it leaves.
    if let Some(old_hub) = &plan.old_hub
        && plan.new_hub.as_ref().map(|found| &found.id) != Some(&old_hub.id)
    {
        let mut found = hub_manifest_unchecked(host, book, old_hub)?;
        let before = found.clone();
        file::drop_node(&mut found.nodes, &row.id);
        files.extend(file::write_hub(
            host,
            &old_hub.path,
            &found,
            file::HubWrite::ChangedOrMissing(&before),
            dry_run,
        )?);
    }
    // The Hub it is in now.
    if let Some(hub) = &plan.new_hub {
        let mut found = hub_manifest_unchecked(host, book, hub)?;
        let before = found.clone();
        let existing = found.nodes.iter().find(|node| node.id == row.id).cloned();
        let mut depends_on = existing
            .as_ref()
            .map(|node| node.depends_on.clone())
            .unwrap_or_default();
        for id in book
            .dependencies
            .iter()
            .filter(|dependency| dependency.workspace_id == row.id)
            .map(|dependency| &dependency.depends_on)
            .chain(plan.added_dependencies.iter())
        {
            if let Some(known) = book.by_id(id)
                && !depends_on.iter().any(|found| &found.id == id)
            {
                depends_on.push(constellation_store::contract::WorkspaceRef {
                    id: known.id.clone(),
                    name: known.name.clone(),
                });
            }
        }
        depends_on.sort();
        let entry = file::node_entry(
            &found,
            &hub.path,
            file::NodeEntry {
                id: &row.id,
                name: &row.name,
                path: &row.path,
                remote: &row.remote,
                branch: &row.branch,
                tools: &plan.tools,
                depends_on,
            },
        );
        file::put_node(&mut found.nodes, entry);
        rename_refs(&mut found, &row.id, &row.name);
        files.extend(file::write_hub(
            host,
            &hub.path,
            &found,
            file::HubWrite::ChangedOrMissing(&before),
            dry_run,
        )?);
    }

    // A rename reaches every Hub entry that names it as a dependency.
    if row.name != old.name {
        for hub in book
            .workspaces
            .iter()
            .filter(|found| book.is_hub(&found.id))
        {
            if plan
                .new_hub
                .as_ref()
                .is_some_and(|found| found.id == hub.id)
            {
                continue;
            }
            let mut found = match file::read(host, &hub.path) {
                Ok(Some(found)) if found.workspace.id == hub.id => found,
                Ok(_) | Err(_) => continue,
            };
            let before = found.clone();
            rename_refs(&mut found, &row.id, &row.name);
            if found != before {
                files.extend(file::write_hub(
                    host,
                    &hub.path,
                    &found,
                    file::HubWrite::ChangedOrMissing(&before),
                    dry_run,
                )?);
            }
        }
    }
    Ok(files)
}

/// Every `depends_on` naming `id` renamed to `name`.
fn rename_refs(
    found: &mut Manifest,
    id: &WorkspaceId,
    name: &constellation_store::contract::WorkspaceName,
) {
    for node in &mut found.nodes {
        for reference in &mut node.depends_on {
            if &reference.id == id {
                reference.name = name.clone();
            }
        }
    }
}
