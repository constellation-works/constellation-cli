//! What `list`, `show` and `status` read about Hubs and nodes: the rows,
//! and the checks against the files and Orbit. Reads only; the one program
//! run is `orbit workspace list --json`, once per command.

use constellation_store::contract::{
    DivisionName, OrbitWorkspace, StepState, Workspace, WorkspaceOrigin,
};
use constellation_store::tree::Entry as TreeEntry;
use std::path::Path;

use super::book::{Book, Extras};
use super::orbit::{self, Orbit};
use super::setup::{commit_command, rerun};
use super::{
    Check, Error, How, HubInfo, NodeInfo, Role, ToolUse, WorkspaceDetail, WorkspaceRef, file, rule,
};
use crate::app::tool::{self, ToolState};
use crate::composition::Ctx;
use crate::host::Host;
use crate::next::{Next, Rank, render_path_command, shell_quote, shell_quote_path};

/// Every Hub with its nodes, every workspace in no Hub, and the steps they
/// suggest.
type Inspected = (Vec<WorkspaceDetail>, Vec<WorkspaceDetail>, Vec<Next>);

/// Every Hub, optionally of one division.
pub(super) fn list_hubs(
    _ctx: &Ctx<'_>,
    division: Option<&DivisionName>,
    snapshot: &constellation_store::Snapshot,
) -> Result<Vec<HubInfo>, Error> {
    let book = Book::of(snapshot)?;
    Ok(book
        .workspaces
        .iter()
        .filter_map(|row| {
            let hub = book.hub(&row.id)?;
            if division.is_some_and(|wanted| hub.division.as_ref() != Some(wanted)) {
                return None;
            }
            Some(HubInfo {
                id: row.id.clone(),
                name: row.name.clone(),
                division: hub.division.clone(),
                path: row.path.clone(),
                state: row.state,
                nodes: book.members(&row.id).len(),
                parent: book.hub_of(&row.id).map(|found| found.name.clone()),
            })
        })
        .collect())
}

/// Every node, optionally of one Hub.
pub(crate) fn list_nodes(
    _ctx: &Ctx<'_>,
    hub: Option<&str>,
    snapshot: &constellation_store::Snapshot,
) -> Result<Vec<NodeInfo>, Error> {
    let book = Book::of(snapshot)?;
    let wanted = match hub {
        Some(text) => Some(super::setup::resolve_hub(&book, Some(text), None, None)?.id),
        None => None,
    };
    Ok(book
        .workspaces
        .iter()
        .filter(|row| book.membership(&row.id).is_some() || !book.is_hub(&row.id))
        .filter(|row| {
            wanted
                .as_ref()
                .is_none_or(|id| book.hub_of(&row.id).is_some_and(|hub| &hub.id == id))
        })
        .map(|row| NodeInfo {
            id: row.id.clone(),
            name: row.name.clone(),
            hub: book.hub_of(&row.id).map(|found| found.name.clone()),
            path: row.path.clone(),
            state: row.state,
            is_hub: book.is_hub(&row.id),
            depends_on: book
                .depends_on(&row.id)
                .iter()
                .map(|found| found.name.to_string())
                .collect(),
        })
        .collect())
}

/// One Hub or node in detail, with its checks.
pub(crate) fn show(ctx: &Ctx<'_>, role: Role, text: &str) -> Result<WorkspaceDetail, Error> {
    let host = ctx.state();
    let snapshot = host.store().read()?;
    let book = Book::of(&snapshot)?;
    let row = book.find(text).ok_or_else(|| Error::Unknown {
        text: text.to_owned(),
        known: book.names(),
    })?;
    if role == Role::Hub && !book.is_hub(&row.id) {
        return Err(Error::NotAHub {
            name: row.name.to_string(),
            known: book.hub_names(),
        });
    }
    let known = orbit_list(host, &book, &snapshot)?;
    let mut next = Vec::new();
    detail(host, &book, &known, row, &mut next, &snapshot)
}

/// What `status` reports: every Hub with its nodes, every workspace in no
/// Hub, and the steps they suggest.
pub(crate) fn inspect(
    ctx: &Ctx<'_>,
    snapshot: &constellation_store::Snapshot,
) -> Result<Inspected, Error> {
    let host = ctx.state();
    let book = Book::of(snapshot)?;
    let known = orbit_list(host, &book, snapshot)?;
    let mut next = Vec::new();
    let mut hubs = Vec::new();
    let mut loose = Vec::new();
    for row in &book.workspaces {
        if book.is_hub(&row.id) {
            hubs.push(detail(host, &book, &known, row, &mut next, snapshot)?);
        } else if book.membership(&row.id).is_none() {
            loose.push(detail(host, &book, &known, row, &mut next, snapshot)?);
            next.push(Next::new(
                Rank::Workspace,
                host.machine()
                    .command(&format!("node update {} --hub <hub>", row.name)),
                format!("{} is in no Hub", row.name),
            ));
        }
    }
    Ok((hubs, loose, next))
}

/// Orbit's workspaces, or why they cannot be read; not asked when no
/// workspace is registered.
fn orbit_list(
    host: &Host,
    book: &Book,
    snapshot: &constellation_store::Snapshot,
) -> Result<Result<Vec<OrbitWorkspace>, String>, Error> {
    if book.workspaces.is_empty() {
        return Ok(Ok(Vec::new()));
    }
    let found = Orbit::find_in(host, snapshot)?;
    if found.state != ToolState::Ready {
        return Ok(Err(String::from(match found.state {
            ToolState::Absent => "Orbit is not installed",
            ToolState::Installed | ToolState::Ready => "Orbit is installed but not initialised",
        })));
    }
    Ok(found.list(host).map_err(|err| err.to_string()))
}

/// One check.
fn check(name: &str, ok: bool, detail: Option<String>) -> Check {
    Check {
        check: name.to_owned(),
        ok,
        detail: if ok { None } else { detail },
    }
}

/// A failed metadata probe refuses a template registration command without
/// preventing the rest of the Hub report from being built.
fn template_place_safe(host: &Host, hub: &Path, relative: &str) -> bool {
    file::template_place(host, hub, relative).unwrap_or_default()
}

/// A workspace in detail, its checks made and its steps added to `next`.
fn detail(
    host: &Host,
    book: &Book,
    known: &Result<Vec<OrbitWorkspace>, String>,
    row: &Workspace,
    next: &mut Vec<Next>,
    snapshot: &constellation_store::Snapshot,
) -> Result<WorkspaceDetail, Error> {
    let is_hub = book.is_hub(&row.id);
    let hub = book.hub_of(&row.id);
    let extras = Extras::of(snapshot, &row.id)?;
    let mut checks = Vec::new();

    let present = host.tree().entry(&row.path)? == TreeEntry::Dir;
    checks.push(check(
        "path",
        present,
        Some(format!("{} is missing", row.path.display())),
    ));
    let own = if present {
        file::read(host, &row.path)
    } else {
        Ok(None)
    };
    let own = match own {
        Ok(found) => {
            if present {
                let held = found.as_ref().map(|found| found.workspace.id.clone());
                checks.push(check(
                    "identity",
                    held.as_ref() == Some(&row.id),
                    Some(match &held {
                        Some(other) => format!("constellation.toml holds {other}, not {}", row.id),
                        None => String::from("constellation.toml is missing"),
                    }),
                ));
            }
            found
        }
        Err(err) => {
            checks.push(check("identity", false, Some(err.to_string())));
            checks.push(check("manifest", false, Some(err.to_string())));
            None
        }
    };

    // A Hub's manifest against the registry's nodes.
    let mut node_details = Vec::new();
    if is_hub && let Some(found) = &own {
        let members = book.members(&row.id);
        let mut problems = Vec::new();
        for node in &found.nodes {
            if !members.iter().any(|member| member.id == node.id) {
                problems.push(format!("{} is listed but not registered here", node.name));
                node_details.push(absent_node(host, row, node, next)?);
            }
        }
        for member in &members {
            if !found.nodes.iter().any(|node| node.id == member.id) {
                problems.push(format!(
                    "{} is a node here but not in the manifest",
                    member.name
                ));
            }
        }
        checks.push(check(
            "manifest",
            problems.is_empty(),
            Some(problems.join("; ")),
        ));
        let mut missing = Vec::new();
        let mut refused = Vec::new();
        let rows = snapshot.templates().all()?;
        for listed in &found.templates {
            let held = rows
                .iter()
                .any(|known| known.name == listed.name && known.digest == listed.digest);
            if !held {
                missing.push(listed.name.to_string());
                let physical = if let Some(relative) = listed.source.strip_prefix("./") {
                    let source_ok = template_place_safe(host, &row.path, relative);
                    let combined = match listed.subdir.as_deref() {
                        Some(subdir) if relative.is_empty() => subdir.to_owned(),
                        Some(subdir) => format!("{relative}/{subdir}"),
                        None => relative.to_owned(),
                    };
                    source_ok && template_place_safe(host, &row.path, &combined)
                } else {
                    true
                };
                let operands = if physical {
                    rule::template_operands(
                        &row.path,
                        &listed.source,
                        listed.revision.as_deref(),
                        listed.subdir.as_deref(),
                    )
                } else {
                    Err(String::from(
                        "its path is unavailable, is not physically inside the Hub, or is a link",
                    ))
                };
                match operands {
                    Ok(operands) => next.push(Next::new(
                        Rank::Missing,
                        host.machine().command(&format!(
                            "template add {} {operands} --digest {}",
                            listed.name, listed.digest
                        )),
                        format!("{}'s manifest lists the template {}", row.name, listed.name),
                    )),
                    Err(reason) => refused.push(format!("{} ({reason})", listed.name)),
                }
            }
        }
        if !found.templates.is_empty() {
            checks.push(check(
                "template",
                missing.is_empty(),
                Some(if refused.is_empty() {
                    format!(
                        "not registered here with the listed digest: {}",
                        missing.join(", ")
                    )
                } else {
                    format!(
                        "not registered here with the listed digest: {}; no command is \
                         suggested for: {}",
                        missing.join(", "),
                        refused.join("; ")
                    )
                }),
            ));
        }
    } else if own.is_some() {
        checks.push(check("manifest", true, None));
    }

    // Orbit.
    let binding = book
        .binding(&row.id)
        .map(|found| found.orbit_workspace.clone());
    let orbit_ok = match (&binding, known) {
        (None, _) => Err(String::from("Orbit is not bound")),
        (Some(_), Err(reason)) => Err(reason.clone()),
        (Some(bound), Ok(list)) => match orbit::at_path(host, list, &row.path)? {
            Some(found) if &found.id == bound => Ok(()),
            Some(found) => Err(format!(
                "Orbit's workspace here is {}, not {bound}",
                found.id
            )),
            None => Err(format!(
                "Orbit lists no workspace at {}",
                row.path.display()
            )),
        },
    };
    checks.push(check("orbit", orbit_ok.is_ok(), orbit_ok.clone().err()));

    // Tools.
    let mut tools = Vec::new();
    for found in &extras.tools {
        let installed = tool::status_in(host, found.tool, snapshot)
            .map_err(cw_base::Error::from)?
            .state
            != ToolState::Absent;
        let done = present && file::any_present(host, &row.path, rule::done_markers(found.tool))?;
        let ok = installed && done;
        checks.push(check(
            &format!("tool:{}", found.tool),
            ok,
            Some(if installed {
                format!("{}'s step here is not done", found.tool)
            } else {
                format!("{} is not installed", found.tool)
            }),
        ));
        if installed && !done && present {
            let update = host.machine().command(&format!(
                "{} update {} --tool formation",
                if is_hub { "hub" } else { "node" },
                row.name
            ));
            let orbit_scope = orbit::scope(host);
            let orbit_mcp = tool::try_orbit_command(orbit_scope.as_deref(), "workspace init --mcp");
            next.push(Next::new(
                Rank::WorkspaceTool,
                rule::tool_command(
                    found.tool,
                    &row.path,
                    &update,
                    orbit_mcp.as_deref().map_err(|path| *path),
                ),
                format!("{}'s step in {} is not done", found.tool, row.name),
            ));
        }
        tools.push(ToolUse {
            tool: found.tool,
            state: if done {
                StepState::Ready
            } else {
                StepState::Pending
            },
        });
    }

    // Dependencies, as the Hub's entry for this workspace lists them.
    let entry = hub.and_then(|hub| {
        file::read(host, &hub.path)
            .ok()
            .flatten()
            .and_then(|found| found.nodes.into_iter().find(|node| node.id == row.id))
    });
    let mut depends_on: Vec<WorkspaceRef> = Vec::new();
    for reference in entry
        .as_ref()
        .map(|entry| entry.depends_on.clone())
        .unwrap_or_default()
    {
        let known_row = book.by_id(&reference.id);
        depends_on.push(WorkspaceRef {
            id: reference.id.clone(),
            name: known_row.map_or_else(
                || reference.name.to_string(),
                |found| found.name.to_string(),
            ),
            hub: known_row
                .and_then(|found| book.hub_of(&found.id))
                .map(|found| found.name.to_string()),
            known: known_row.is_some(),
        });
    }
    for found in book.depends_on(&row.id) {
        if !depends_on.iter().any(|reference| reference.id == found.id) {
            depends_on.push(WorkspaceRef {
                id: found.id.clone(),
                name: found.name.to_string(),
                hub: book.hub_of(&found.id).map(|hub| hub.name.to_string()),
                known: true,
            });
        }
    }
    if !depends_on.is_empty() {
        let unknown: Vec<String> = depends_on
            .iter()
            .filter(|reference| !reference.known)
            .map(|reference| reference.name.clone())
            .collect();
        checks.push(check(
            "dependency",
            unknown.is_empty(),
            Some(format!("not known here: {}", unknown.join(", "))),
        ));
    }
    let needed_by = book
        .needed_by(&row.id)
        .iter()
        .map(|found| WorkspaceRef {
            id: found.id.clone(),
            name: found.name.to_string(),
            hub: book.hub_of(&found.id).map(|hub| hub.name.to_string()),
            known: true,
        })
        .collect();

    // Next steps for this workspace.
    if row.state == StepState::Pending {
        let (role, how) = (
            if is_hub { Role::Hub } else { Role::Node },
            match row.origin {
                WorkspaceOrigin::Init => How::Init,
                WorkspaceOrigin::Register => How::Register,
            },
        );
        let command = rerun(host, role, how, &row.name, &row.path, hub);
        let stopped = checks
            .iter()
            .find(|found| !found.ok && found.check == "orbit")
            .map_or("setup", |_| "orbit");
        next.push(Next::new(
            Rank::Workspace,
            command,
            format!("{} is identified and stopped at {stopped}", row.name),
        ));
    }
    if present
        && row.origin == WorkspaceOrigin::Init
        && host.repository().head(&row.path).ok().flatten().is_none()
    {
        next.push(Next::new(
            Rank::Review,
            commit_command(&row.path, &row.name),
            format!(
                "{} has no commit yet: review the tree and commit it",
                row.name
            ),
        ));
    }

    if is_hub {
        for member in book.members(&row.id) {
            let found = detail(host, book, known, member, next, snapshot)?;
            node_details.insert(
                node_details
                    .iter()
                    .position(|existing| existing.name > found.name)
                    .unwrap_or(node_details.len()),
                found,
            );
        }
    }

    Ok(WorkspaceDetail {
        id: row.id.clone(),
        name: row.name.to_string(),
        role: if is_hub { Role::Hub } else { Role::Node },
        path: Some(row.path.clone()),
        description: row.description.clone(),
        state: Some(row.state),
        identified: true,
        operational: orbit_ok.is_ok(),
        division: book.hub(&row.id).and_then(|found| found.division.clone()),
        hub: hub.map(|found| found.name.to_string()),
        remote: row.remote.clone(),
        branch: Some(row.branch.clone()),
        orbit: binding,
        template: row.template.clone(),
        depends_on,
        needed_by,
        tools,
        labels: extras.labels,
        checks,
        nodes: node_details,
    })
}

/// A node the Hub's manifest lists that this machine has not registered.
fn absent_node(
    host: &Host,
    hub: &Workspace,
    node: &constellation_store::contract::ManifestNode,
    next: &mut Vec<Next>,
) -> Result<WorkspaceDetail, Error> {
    let place = match node.path.as_deref() {
        Some(relative) => file::node_place(host, &hub.path, relative)?,
        None => None,
    };
    let present = match &place {
        Some(place) => host.tree().entry(place)? == TreeEntry::Dir,
        None => false,
    };
    let register = |place: &str| {
        host.machine()
            .try_command(&format!("node add {place} --hub {}", hub.name))
    };
    let remote_problem = node.remote.as_deref().and_then(rule::remote_problem);
    let remote = node.remote.as_deref().filter(|_| remote_problem.is_none());
    match (&place, present, remote) {
        (Some(place), true, _) => next.push(Next::new(
            Rank::Missing,
            render_path_command(shell_quote_path(place).and_then(|place| register(&place))),
            format!(
                "{}'s manifest lists {}, which is here but not registered",
                hub.name, node.name
            ),
        )),
        (Some(place), false, Some(remote)) => next.push(Next::new(
            Rank::Missing,
            render_path_command(shell_quote_path(place).and_then(|place| {
                let register = register(&place)?;
                Ok(format!(
                    "git clone -- {} {place} && {register}",
                    shell_quote(remote)
                ))
            })),
            format!(
                "{}'s manifest lists {}, which is not on this machine",
                hub.name, node.name
            ),
        )),
        (None, _, _) | (Some(_), false, None) => next.push(Next::new(
            Rank::Missing,
            host.machine()
                .command(&format!("node add <path> --hub {}", hub.name)),
            format!(
                "{}'s manifest lists {}, kept outside the Hub",
                hub.name, node.name
            ),
        )),
    }
    let mut checks = vec![check(
        "path",
        false,
        Some(match &place {
            Some(place) if present => format!("{} is not registered here", place.display()),
            Some(place) => format!("{} is missing", place.display()),
            None => String::from("not on this machine"),
        }),
    )];
    if let Some(reason) = remote_problem {
        checks.push(check(
            "remote",
            false,
            Some(format!(
                "the manifest's remote is not cloned from here: {reason}"
            )),
        ));
    }
    Ok(WorkspaceDetail {
        id: node.id.clone(),
        name: node.name.to_string(),
        role: Role::Node,
        path: place.clone(),
        description: None,
        state: None,
        identified: false,
        operational: false,
        division: None,
        hub: Some(hub.name.to_string()),
        remote: node.remote.clone(),
        branch: node.branch.clone(),
        orbit: None,
        template: None,
        depends_on: Vec::new(),
        needed_by: Vec::new(),
        tools: Vec::new(),
        labels: Vec::new(),
        checks,
        nodes: Vec::new(),
    })
}
