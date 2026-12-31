//! `init` and `add`, for a Hub or a node: the seven steps. Step 1
//! checks everything that could refuse and writes nothing; each later step
//! is skipped when its result is already there, so a re-run after a
//! failure finishes the work and a second run changes nothing. Identity is
//! written at step 4 and Orbit bound at step 5, so a failure in Orbit never
//! costs the workspace its id.

use constellation_store::contract::{
    Config, Dependency, DivisionName, Hub, Label, MANIFEST_SCHEMA, Manifest, ManifestHub,
    ManifestTemplate, ManifestWorkspace, Membership, OrbitBinding, StepState, TemplatePin, Tool,
    Workspace, WorkspaceId, WorkspaceName, WorkspaceOrigin, WorkspaceRef, WorkspaceTool,
};
use constellation_store::tree::Entry as TreeEntry;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::book::{Book, Extras};
use super::file::IndexMissing;
use super::identity::{HubOrigin, LoadedHubManifest};
use super::orbit::{self, Orbit};
use super::{
    Error, FileChange, FileReport, How, IdSource, NodeFound, NodeResult, Role, SetupReport,
    SetupRequest, Step, StepReport, StepResult, file, identity, rule,
};
use crate::app::home;
use crate::app::template::{self, Entry, Resolved, Values};
use crate::app::tool::{self, ToolState};
use crate::composition::Ctx;
use crate::host::Host;
use crate::next::{Next, Rank, render_path_command, shell_quote, shell_quote_path};

/// What step 5 may do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum OrbitMode {
    /// Adopt Orbit's workspace at the path, or make one.
    Bind,
    /// Adopt one when Orbit has it; otherwise leave the step pending.
    AdoptOnly,
    /// `--without-orbit`: leave it for later.
    Skip,
}

/// Everything step 1 decided.
#[derive(Clone, Debug)]
struct Plan {
    role: Role,
    how: How,
    id: WorkspaceId,
    id_source: IdSource,
    name: WorkspaceName,
    path: PathBuf,
    existing: Option<Workspace>,
    replaced: Option<WorkspaceId>,
    hub: Option<Workspace>,
    is_hub: bool,
    division: Option<DivisionName>,
    description: Option<String>,
    remote: Option<String>,
    branch: String,
    labels: Vec<Label>,
    tools: Vec<Tool>,
    dependencies: Vec<WorkspaceId>,
    dependency_refs: Vec<WorkspaceRef>,
    template: Option<Resolved>,
    pin: Option<TemplatePin>,
    own: Option<Manifest>,
    new_id: bool,
    orbit: Orbit,
    mode: OrbitMode,
    rerun: String,
}

/// Where the Orbit binding stands after a setup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Binding {
    /// Not bound: Orbit was skipped or could not be used.
    Unbound,
    /// Bound to a workspace Orbit already had.
    Held,
    /// Bound to a workspace this run made.
    Made,
}

/// Run `init` or `add` for `role`.
pub(crate) fn setup(
    ctx: &Ctx<'_>,
    role: Role,
    how: How,
    request: &SetupRequest,
) -> Result<SetupReport, Error> {
    let mode = if request.without_orbit {
        OrbitMode::Skip
    } else {
        OrbitMode::Bind
    };
    let mut report = run(ctx, role, how, request, mode)?;
    if role == Role::Hub && how == How::Register {
        report.nodes = restore_nodes(ctx, &report)?;
    }
    Ok(report)
}

/// The seven steps.
fn run(
    ctx: &Ctx<'_>,
    role: Role,
    how: How,
    request: &SetupRequest,
    mode: OrbitMode,
) -> Result<SetupReport, Error> {
    #[cfg(feature = "test-support")]
    ctx.state().checkpoint("check")?;
    let plan = check(ctx, role, how, request, mode)?;
    if request.dry_run {
        return dry_run(ctx, &plan);
    }
    let failed = |step: Step, state: StepState| {
        let rerun = plan.rerun.clone();
        move |err: Error| Error::StepFailed {
            step,
            state,
            rerun,
            cause: Box::new(err),
        }
    };
    let mut steps = vec![StepReport {
        step: Step::Check,
        result: StepResult::Done,
        detail: None,
    }];
    let mut files = Vec::new();

    #[cfg(feature = "test-support")]
    ctx.state().checkpoint("reserve")?;
    #[cfg(feature = "test-support")]
    ctx.state().setup_reserve_checkpoint();
    let initial_state = plan
        .existing
        .as_ref()
        .map_or(StepState::Pending, |row| row.state);
    let (reserved, preserved_state) =
        reserve(ctx, &plan).map_err(failed(Step::Reserve, initial_state))?;
    steps.push(StepReport {
        step: Step::Reserve,
        result: if reserved {
            StepResult::Done
        } else {
            StepResult::Unchanged
        },
        detail: Some(plan.id.to_string()),
    });

    #[cfg(feature = "test-support")]
    ctx.state().checkpoint("create")?;
    if plan.how == How::Init {
        let (result, made) = create(ctx, &plan).map_err(failed(Step::Create, preserved_state))?;
        steps.push(StepReport {
            step: Step::Create,
            result,
            detail: plan
                .template
                .as_ref()
                .map(|found| format!("from {}", found.name)),
        });
        files.extend(made);
    } else {
        steps.push(StepReport {
            step: Step::Create,
            result: StepResult::Skipped,
            detail: None,
        });
    }

    #[cfg(feature = "test-support")]
    ctx.state().checkpoint("identify")?;
    let written = identify(ctx, &plan).map_err(failed(Step::Identify, preserved_state))?;
    steps.push(StepReport {
        step: Step::Identify,
        result: changed(&written),
        detail: None,
    });
    files.extend(written);

    #[cfg(feature = "test-support")]
    ctx.state().checkpoint("orbit")?;
    let (result, bound_at_bind, made_orbit) =
        bind(ctx, &plan).map_err(failed(Step::Orbit, preserved_state))?;
    steps.push(StepReport {
        step: Step::Orbit,
        result,
        detail: bound_at_bind.clone(),
    });

    #[cfg(feature = "test-support")]
    ctx.state().checkpoint("tools")?;
    let tool_files = tools(ctx, &plan).map_err(failed(Step::Tools, preserved_state))?;
    let tool_rows = Extras::read(ctx.state(), &plan.id)?.tools;
    steps.push(StepReport {
        step: Step::Tools,
        result: if plan.tools.is_empty() {
            StepResult::Skipped
        } else {
            changed(&tool_files)
        },
        detail: None,
    });
    files.extend(tool_files);

    #[cfg(feature = "test-support")]
    ctx.state().checkpoint("ready")?;
    #[cfg(feature = "test-support")]
    ctx.state().setup_ready_checkpoint();
    let (marked, bound) = ready(ctx, &plan).map_err(failed(Step::Ready, preserved_state))?;
    let state = if bound.is_some() {
        StepState::Ready
    } else {
        StepState::Pending
    };
    // The binding may have changed since step 5; report the value that the
    // final transaction used to decide the workspace state.
    if let Some(orbit_step) = steps.iter_mut().find(|step| step.step == Step::Orbit) {
        orbit_step.detail.clone_from(&bound);
        if orbit_step.result == StepResult::Pending && bound.is_some() {
            orbit_step.result = StepResult::Unchanged;
        }
    }
    steps.push(StepReport {
        step: Step::Ready,
        result: match (state, marked) {
            (StepState::Pending, _) => StepResult::Pending,
            (StepState::Ready, true) => StepResult::Done,
            (StepState::Ready, false) => StepResult::Unchanged,
        },
        detail: None,
    });

    let binding = match (&bound, made_orbit && bound == bound_at_bind) {
        (None, _) => Binding::Unbound,
        (Some(_), false) => Binding::Held,
        (Some(_), true) => Binding::Made,
    };
    let next = next_steps(ctx.state(), &plan, binding, &tool_rows);
    Ok(SetupReport {
        role: plan.role,
        how: plan.how,
        id: plan.id.clone(),
        id_source: plan.id_source,
        name: plan.name.clone(),
        path: plan.path.clone(),
        hub: plan.hub.as_ref().map(|hub| hub.name.clone()),
        template: plan.pin.clone(),
        steps,
        files,
        orbit: bound,
        state,
        identified: true,
        nodes: Vec::new(),
        next,
        dry_run: false,
    })
}

/// `Done` when any file changed, else `Unchanged`.
fn changed(files: &[FileReport]) -> StepResult {
    if files
        .iter()
        .any(|found| matches!(found.change, FileChange::Created | FileChange::Replaced))
    {
        StepResult::Done
    } else {
        StepResult::Unchanged
    }
}

/// Step 1: everything that could refuse, with nothing written.
fn check(
    ctx: &Ctx<'_>,
    role: Role,
    how: How,
    request: &SetupRequest,
    mode: OrbitMode,
) -> Result<Plan, Error> {
    let host = ctx.state();
    let book = Book::read(host)?;
    let config = home::config(host)?;
    let machine = host.machine();
    let role_name = role.as_str();

    let (name_given, path, hub) = match how {
        How::Init => {
            let name = request
                .name
                .clone()
                .ok_or(Error::NameRequired { role: role_name })?;
            let hub = match role {
                Role::Node => Some(resolve_hub(
                    &book,
                    request.hub.as_deref(),
                    machine.cwd(),
                    None,
                )?),
                Role::Hub => None,
            };
            let path = match (&request.path, &hub) {
                (Some(text), _) => place(host, text)?,
                (None, Some(hub)) => {
                    place_of(host, &hub.path.join("codebases").join(name.as_str()))?
                }
                (None, None) => {
                    let cwd = machine.cwd().ok_or_else(|| Error::PathRelative {
                        text: name.to_string(),
                    })?;
                    place_of(host, &cwd.join(name.as_str()))?
                }
            };
            (Some(name), path, hub)
        }
        How::Register => {
            let text = request.path.clone().unwrap_or_else(|| String::from("."));
            let path = place(host, &text)?;
            if host.tree().entry(&path)? != TreeEntry::Dir {
                return Err(Error::PathMissing { path });
            }
            let hub = match role {
                Role::Node => Some(resolve_hub(
                    &book,
                    request.hub.as_deref(),
                    machine.cwd(),
                    Some(&path),
                )?),
                Role::Hub => None,
            };
            (request.name.clone(), path, hub)
        }
    };
    let hub_manifest = hub
        .as_ref()
        .map(|hub| hub_manifest(host, &book, hub))
        .transpose()?;
    if let Some(hub) = &hub
        && hub.path == path
    {
        return Err(Error::HubCycle {
            chain: vec![hub.name.to_string(), hub.name.to_string()],
        });
    }

    let found = match how {
        How::Register => Some(identity::find(
            host,
            ctx.now(),
            &book,
            &path,
            hub.as_ref().zip(hub_manifest.as_ref()),
            request.new_id,
        )?),
        How::Init => None,
    };
    // A new `init` has no file yet (the target must be empty); one that
    // resumes a row reads its file after the role checks below.
    let mut own = found.as_ref().and_then(|found| found.own.clone());
    let entry = found.as_ref().and_then(|found| found.entry.clone());
    if let Some(manifest) = &own {
        file::check_credentials(manifest)?;
    }
    let registered = found.as_ref().and_then(|found| book.by_id(&found.id));
    let update_advice = registered
        .filter(|row| match role {
            Role::Hub => book.is_hub(&row.id),
            Role::Node => book.membership(&row.id).is_some(),
        })
        .map(|row| {
            let command = machine.command(&format!("{role_name} update {}", row.name));
            format!(", or use `{command}` with the desired flag to change the field")
        })
        .unwrap_or_default();

    // The name, and the row this command resumes or refreshes.
    let (name, existing) = match how {
        How::Init => {
            let name = name_given.ok_or(Error::NameRequired { role: role_name })?;
            let existing = match book.by_name(name.as_str()) {
                Some(row) if row.path != path => {
                    return Err(Error::NameTaken {
                        name: name.to_string(),
                        holder: row.path.clone(),
                    });
                }
                Some(row) => Some(row.clone()),
                None => None,
            };
            if let Some(row) = book.by_path(&path)
                && row.name != name
            {
                return Err(Error::PathRegistered {
                    path,
                    holder: row.name.to_string(),
                });
            }
            (name, existing)
        }
        How::Register => {
            let found = found
                .as_ref()
                .ok_or(Error::NameRequired { role: role_name })?;
            let existing = registered.cloned();
            if let (Some(given), Some(own)) = (&name_given, &own)
                && given != &own.workspace.name
                && !request.new_id
            {
                return Err(Error::ManifestDiffers {
                    field: "name",
                    given: given.to_string(),
                    held: own.workspace.name.to_string(),
                    path: path.join(constellation_store::manifest::MANIFEST_FILE),
                    update_advice,
                });
            }
            let name = name_given
                .or_else(|| own.as_ref().map(|own| own.workspace.name.clone()))
                .or_else(|| entry.as_ref().map(|entry| entry.name.clone()))
                .or_else(|| existing.as_ref().map(|row| row.name.clone()))
                .or_else(|| {
                    path.file_name()
                        .and_then(|base| base.to_str())
                        .and_then(|base| base.parse().ok())
                })
                .ok_or_else(|| Error::NameUnreadable { path: path.clone() })?;
            if let Some(row) = book.by_name(name.as_str())
                && row.id != found.id
            {
                return Err(Error::NameTaken {
                    name: name.to_string(),
                    holder: row.path.clone(),
                });
            }
            (name, existing)
        }
    };
    if let Some(row) = &existing {
        let is_hub = book.is_hub(&row.id);
        let is_node = book.membership(&row.id).is_some();
        if how == How::Init && role == Role::Hub && !is_hub && is_node {
            return Err(Error::RoleDiffers {
                name: name.to_string(),
                actual: "node",
                wanted: "hub",
            });
        }
        if how == How::Init && role == Role::Node && is_hub {
            return Err(Error::RoleDiffers {
                name: name.to_string(),
                actual: "hub",
                wanted: "node",
            });
        }
    }

    if let (How::Init, Some(row)) = (how, &existing) {
        own = resumed_manifest(host, &book, row, role)?;
    }

    // A new init lays a template over nothing.
    if how == How::Init && existing.is_none() {
        match host.tree().entry(&path)? {
            TreeEntry::Missing => {}
            TreeEntry::Dir if host.tree().list(&path)?.is_empty() => {}
            TreeEntry::Dir => {
                let manifest_path = path.join(constellation_store::manifest::MANIFEST_FILE);
                let name_flag = match host.tree().entry(&manifest_path)? {
                    TreeEntry::Missing => format!(" --name {name}"),
                    TreeEntry::File { .. }
                    | TreeEntry::Dir
                    | TreeEntry::Link { .. }
                    | TreeEntry::Other => String::new(),
                };
                let hub = hub
                    .as_ref()
                    .map_or_else(String::new, |hub| format!(" --hub {}", hub.name));
                let skip_orbit = if request.without_orbit {
                    " --without-orbit"
                } else {
                    ""
                };
                let command = render_path_command(shell_quote_path(&path).and_then(|place| {
                    machine.try_command(&format!(
                        "{role_name} add {place}{name_flag}{hub}{skip_orbit}"
                    ))
                }));
                return Err(Error::TargetNotEmpty {
                    path,
                    remedy: format!("to adopt it run `{command}`"),
                });
            }
            TreeEntry::File { .. } | TreeEntry::Link { .. } | TreeEntry::Other => {
                return Err(Error::TargetNotEmpty {
                    path,
                    remedy: String::from("choose a missing or empty directory for --path"),
                });
            }
        }
    }

    let id = match (&found, &existing) {
        (Some(found), _) => found.id.clone(),
        (None, Some(row)) => row.id.clone(),
        (None, None) => host.mint_id(ctx.now())?,
    };
    let extras = match &existing {
        Some(row) => Extras::read(host, &row.id)?,
        None => Extras::default(),
    };

    // The template, checked against its digest now.
    let (template, pin) = match how {
        How::Init => {
            let recorded = existing.as_ref().and_then(|row| row.template.clone());
            if let (Some(recorded), Some(given)) = (&recorded, &request.template)
                && &recorded.template != given
            {
                return Err(Error::TemplateDiffers {
                    name: name.to_string(),
                    recorded: recorded.template.clone(),
                    given: given.clone(),
                });
            }
            let wanted = request
                .template
                .clone()
                .or_else(|| recorded.as_ref().map(|pin| pin.template.clone()))
                .unwrap_or_else(|| default_template(&config, role));
            let resolved = template::resolve(host, &wanted, role.kind())?;
            if template_entry(host, Some(&resolved))?
                .as_ref()
                .is_some_and(|entry| crate::remote::has_credentials(&entry.source))
            {
                return Err(Error::RemoteCredentials);
            }
            let pin = recorded.unwrap_or_else(|| TemplatePin {
                template: resolved.name.clone(),
                digest: resolved.digest.clone(),
            });
            (Some(resolved), Some(pin))
        }
        How::Register => (
            None,
            own.as_ref()
                .and_then(|own| own.origin.clone())
                .or_else(|| existing.as_ref().and_then(|row| row.template.clone())),
        ),
    };

    // Tools: what was recorded, what the files say, and what was asked.
    let hub_tools: Vec<Tool> = hub_manifest
        .as_ref()
        .and_then(|found| found.manifest.hub.as_ref())
        .map(|found| found.tools.clone())
        .unwrap_or_default();
    let mut tools: Vec<Tool> = extras.tools.iter().map(|found| found.tool).collect();
    match role {
        Role::Hub => {
            if let Some(found) = own.as_ref().and_then(|own| own.hub.as_ref()) {
                tools.extend(found.tools.iter().copied());
            }
        }
        Role::Node => {
            if let Some(entry) = &entry {
                tools.extend(entry.tools.iter().copied());
            }
        }
    }
    if request.tools.is_empty() {
        if existing.is_none() && tools.is_empty() {
            match (role, how) {
                (Role::Hub, How::Init) => tools.extend(config.defaults.tools.iter().copied()),
                (Role::Node, _) if entry.is_none() => tools.extend(hub_tools.iter().copied()),
                (Role::Hub, How::Register) | (Role::Node, _) => {}
            }
        }
    } else {
        tools.extend(request.tools.iter().copied());
    }
    let tools = rule::listed_tools(tools);
    let orbit = Orbit::find(host)?;
    for tool in rule::listed_tools(request.tools.iter().copied()) {
        let state = if tool == Tool::Orbit {
            orbit.state
        } else {
            tool::status(host, tool)
                .map_err(cw_base::Error::from)?
                .state
        };
        if state == ToolState::Absent {
            return Err(Error::ToolAbsent { tool });
        }
    }
    if mode == OrbitMode::Bind {
        orbit.require(role_name)?;
    }

    // The fields: a flag, else the workspace's own file, else the row.
    let own_hub = own.as_ref().and_then(|own| own.hub.as_ref());
    let division = differ(
        "division",
        request.division.as_ref().map(ToString::to_string),
        own_hub
            .and_then(|found| found.division.as_ref())
            .map(ToString::to_string),
        &path,
        &update_advice,
        how,
    )?
    .and_then(|text| text.parse::<DivisionName>().ok())
    .or_else(|| {
        existing
            .as_ref()
            .and_then(|row| book.hub(&row.id))
            .and_then(|found| found.division.clone())
    });
    let description = differ(
        "description",
        request.description.clone(),
        own.as_ref()
            .and_then(|own| own.workspace.description.clone()),
        &path,
        &update_advice,
        how,
    )?
    .or_else(|| existing.as_ref().and_then(|row| row.description.clone()));
    if request
        .remote
        .as_deref()
        .is_some_and(crate::remote::has_credentials)
    {
        return Err(Error::RemoteCredentials);
    }
    let git_remote = || {
        host.repository()
            .origin_url(&path)
            .ok()
            .flatten()
            .map(|url| crate::remote::strip_credentials(&url))
    };
    let remote = request
        .remote
        .clone()
        .or_else(|| entry.as_ref().and_then(|entry| entry.remote.clone()))
        .or_else(|| existing.as_ref().and_then(|row| row.remote.clone()))
        .or_else(|| (how == How::Register).then(git_remote).flatten());
    if remote
        .as_deref()
        .is_some_and(crate::remote::has_credentials)
    {
        return Err(Error::RemoteCredentials);
    }
    let branch = request
        .branch
        .clone()
        .or_else(|| entry.as_ref().and_then(|entry| entry.branch.clone()))
        .or_else(|| existing.as_ref().map(|row| row.branch.clone()))
        .or_else(|| {
            (how == How::Register)
                .then(|| host.repository().branch(&path).ok().flatten())
                .flatten()
        })
        .or_else(|| hub.as_ref().map(|hub| hub.branch.clone()))
        .unwrap_or_else(|| config.defaults.branch.clone());
    let labels = merge_labels(
        &extras.labels,
        own.as_ref().map(|own| &own.labels),
        &request.labels,
        &path,
        &update_advice,
        how,
    )?;

    // Dependencies: the Hub's entry's, and those asked, which must be known.
    let mut dependency_refs: Vec<WorkspaceRef> = entry
        .as_ref()
        .map(|entry| entry.depends_on.clone())
        .unwrap_or_default();
    for known in book.depends_on(&id) {
        push_ref(&mut dependency_refs, known);
    }
    for text in &request.dependencies {
        let Some(known) = book.find(text) else {
            return Err(Error::DependencyUnknown {
                text: text.clone(),
                known: book.names(),
            });
        };
        if let Some(chain) = rule::dependency_cycle(&book.dependencies, &id, &known.id) {
            return Err(Error::DependencyCycle {
                chain: names(&book, &chain, &id, &name),
            });
        }
        push_ref(&mut dependency_refs, known);
    }
    let dependencies: Vec<WorkspaceId> = dependency_refs
        .iter()
        .filter(|found| {
            book.by_id(&found.id).is_some()
                && rule::dependency_cycle(&book.dependencies, &id, &found.id).is_none()
        })
        .map(|found| found.id.clone())
        .collect();

    // A Hub joining a Hub must not become its own ancestor.
    let is_hub =
        role == Role::Hub || book.is_hub(&id) || own.as_ref().is_some_and(|own| own.hub.is_some());
    if let Some(hub) = &hub
        && let Some(chain) = rule::hub_cycle(&book.memberships, &id, &hub.id)
    {
        return Err(Error::HubCycle {
            chain: names(&book, &chain, &id, &name),
        });
    }

    let rerun = rerun(host, role, how, &name, &path, hub.as_ref());
    let (replaced, new_id) = match &found {
        Some(found) => (found.replaced.clone(), found.source == IdSource::NewId),
        None => (None, false),
    };
    Ok(Plan {
        role,
        how,
        id,
        id_source: found
            .as_ref()
            .map_or(IdSource::Minted, |found| found.source),
        name,
        path,
        existing,
        replaced,
        hub,
        is_hub,
        division,
        description,
        remote,
        branch,
        labels,
        tools,
        dependencies,
        dependency_refs,
        template,
        pin,
        own,
        new_id,
        orbit,
        mode,
        rerun,
    })
}

/// A flag's value against the file's: on `add` a different value is
/// refused, since the file wins.
fn differ(
    field: &'static str,
    given: Option<String>,
    held: Option<String>,
    path: &Path,
    update_advice: &str,
    how: How,
) -> Result<Option<String>, Error> {
    match (given, held) {
        (Some(given), Some(held)) if given != held && how == How::Register => {
            Err(Error::ManifestDiffers {
                field,
                given,
                held,
                path: path.join(constellation_store::manifest::MANIFEST_FILE),
                update_advice: update_advice.to_owned(),
            })
        }
        (Some(given), _) => Ok(Some(given)),
        (None, held) => Ok(held),
    }
}

/// The labels: the row's, the file's over them, then the flags'.
fn merge_labels(
    recorded: &[Label],
    held: Option<&BTreeMap<String, String>>,
    given: &[Label],
    path: &Path,
    update_advice: &str,
    how: How,
) -> Result<Vec<Label>, Error> {
    let mut out: BTreeMap<String, String> = recorded
        .iter()
        .map(|label| (label.key.clone(), label.value.clone()))
        .collect();
    if let Some(held) = held {
        out.extend(held.clone());
    }
    for label in given {
        if how == How::Register
            && let Some(value) = held.and_then(|held| held.get(&label.key))
            && value != &label.value
        {
            return Err(Error::ManifestDiffers {
                field: "label",
                given: label.to_string(),
                held: format!("{}={value}", label.key),
                path: path.join(constellation_store::manifest::MANIFEST_FILE),
                update_advice: update_advice.to_owned(),
            });
        }
        out.insert(label.key.clone(), label.value.clone());
    }
    Ok(out
        .into_iter()
        .map(|(key, value)| Label { key, value })
        .collect())
}

/// Add `known` to `refs` once.
fn push_ref(refs: &mut Vec<WorkspaceRef>, known: &Workspace) {
    if !refs.iter().any(|found| found.id == known.id) {
        refs.push(WorkspaceRef {
            id: known.id.clone(),
            name: known.name.clone(),
        });
    }
}

/// The names along `chain`, `id` read as `name` when it is not registered.
fn names(
    book: &Book,
    chain: &[WorkspaceId],
    id: &WorkspaceId,
    name: &WorkspaceName,
) -> Vec<String> {
    chain
        .iter()
        .map(|link| {
            if link == id {
                name.to_string()
            } else {
                book.by_id(link)
                    .map_or_else(|| link.to_string(), |found| found.name.to_string())
            }
        })
        .collect()
}

/// The built-in or configured template for `role`.
fn default_template(config: &Config, role: Role) -> String {
    match role {
        Role::Hub => config.defaults.hub_template.clone(),
        Role::Node => config.defaults.node_template.clone(),
    }
}

/// The Hub named `text`, else the innermost Hub holding the current
/// directory, else the one holding `path`.
pub(super) fn resolve_hub(
    book: &Book,
    text: Option<&str>,
    cwd: Option<&Path>,
    path: Option<&Path>,
) -> Result<Workspace, Error> {
    if let Some(text) = text {
        let found = book.find(text).ok_or_else(|| Error::Unknown {
            text: text.to_owned(),
            known: book.hub_names(),
        })?;
        if !book.is_hub(&found.id) {
            return Err(Error::NotAHub {
                name: found.name.to_string(),
                known: book.hub_names(),
            });
        }
        return Ok(found.clone());
    }
    cwd.and_then(|cwd| book.hub_containing(cwd))
        .or_else(|| path.and_then(|path| book.hub_containing(path)))
        .cloned()
        .ok_or_else(|| Error::HubRequired {
            known: book.hub_names(),
        })
}

/// The manifest of the workspace `row` that an `init` resumes: its file
/// when it holds `row`'s id, nothing for a node whose file is missing, and
/// for a Hub whose file is missing the manifest the registry supports, so
/// the restored file keeps its members. A malformed file or another
/// workspace's id declines before anything is written.
fn resumed_manifest(
    host: &Host,
    book: &Book,
    row: &Workspace,
    role: Role,
) -> Result<Option<Manifest>, Error> {
    match file::read(host, &row.path)? {
        Some(found) if found.workspace.id != row.id => Err(Error::HubIdConflict {
            path: row.path.clone(),
            expected: row.id.clone(),
            found: found.workspace.id,
        }),
        Some(found) => Ok(Some(found)),
        None if role == Role::Hub && book.is_hub(&row.id) => {
            registry_manifest(host, book, row).map(Some)
        }
        None => Ok(None),
    }
}

/// Load the Hub's manifest together with whether it came from disk or was
/// synthesized from the registry, without the credential check.
fn load_hub_manifest_unchecked(
    host: &Host,
    book: &Book,
    hub: &Workspace,
) -> Result<LoadedHubManifest, Error> {
    match read_hub_manifest_unchecked(host, hub)? {
        Some(manifest) => Ok(LoadedHubManifest {
            manifest,
            origin: HubOrigin::Disk,
        }),
        None => Ok(LoadedHubManifest {
            manifest: registry_manifest(host, book, hub)?,
            origin: HubOrigin::Registry,
        }),
    }
}

/// The Hub's manifest and its origin, or one made from the registry when its
/// file is missing, refused when it carries credentials.
pub(super) fn hub_manifest(
    host: &Host,
    book: &Book,
    hub: &Workspace,
) -> Result<LoadedHubManifest, Error> {
    let loaded = load_hub_manifest_unchecked(host, book, hub)?;
    file::check_credentials(&loaded.manifest)?;
    Ok(loaded)
}

/// The Hub's manifest as [`hub_manifest`] reads it, without the credential
/// check. An edit that replaces or drops the entry holding a legacy remote
/// loads it this way and must validate the manifest it will write before any
/// durable effect (`file::check_credentials`, which `file::write_hub` also
/// runs), so a clean replacement can repair what the strict load refuses.
pub(super) fn hub_manifest_unchecked(
    host: &Host,
    book: &Book,
    hub: &Workspace,
) -> Result<Manifest, Error> {
    load_hub_manifest_unchecked(host, book, hub).map(|loaded| loaded.manifest)
}

/// Validate the on-disk identity before merging any node into this Hub.
fn read_hub_manifest(host: &Host, hub: &Workspace) -> Result<Option<Manifest>, Error> {
    let found = read_hub_manifest_unchecked(host, hub)?;
    if let Some(found) = &found {
        file::check_credentials(found)?;
    }
    Ok(found)
}

/// The Hub's file when it holds the Hub's id, without the credential check.
fn read_hub_manifest_unchecked(host: &Host, hub: &Workspace) -> Result<Option<Manifest>, Error> {
    let Some(found) = file::read(host, &hub.path)? else {
        return Ok(None);
    };
    if found.workspace.id != hub.id {
        return Err(Error::HubIdConflict {
            path: hub.path.clone(),
            expected: hub.id.clone(),
            found: found.workspace.id,
        });
    }
    Ok(Some(found))
}

/// The manifest the registry supports for `hub`: its members, their
/// dependencies and the templates its rows were pinned to.
fn registry_manifest(host: &Host, book: &Book, hub: &Workspace) -> Result<Manifest, Error> {
    let extras = Extras::read(host, &hub.id)?;
    let snapshot = host.store().read()?;
    let mut manifest = Manifest {
        schema: MANIFEST_SCHEMA,
        workspace: ManifestWorkspace {
            id: hub.id.clone(),
            name: hub.name.clone(),
            description: hub.description.clone(),
        },
        origin: hub.template.clone(),
        hub: Some(ManifestHub {
            division: book.hub(&hub.id).and_then(|found| found.division.clone()),
            tools: extras.tools.iter().map(|found| found.tool).collect(),
        }),
        labels: extras
            .labels
            .iter()
            .map(|label| (label.key.clone(), label.value.clone()))
            .collect(),
        nodes: Vec::new(),
        templates: Vec::new(),
    };
    for node in book.members(&hub.id) {
        let tools: Vec<_> = Extras::of(&snapshot, &node.id)?
            .tools
            .iter()
            .map(|item| item.tool)
            .collect();
        let depends_on = book
            .depends_on(&node.id)
            .iter()
            .map(|item| WorkspaceRef {
                id: item.id.clone(),
                name: item.name.clone(),
            })
            .collect();
        let entry = file::node_entry(
            &manifest,
            &hub.path,
            file::NodeEntry {
                id: &node.id,
                name: &node.name,
                path: &node.path,
                remote: &node.remote,
                branch: &node.branch,
                tools: &tools,
                depends_on,
            },
        );
        manifest.nodes.push(entry);
    }
    // The registry records template use only as workspace origin pins.
    for workspace in std::iter::once(hub).chain(book.members(&hub.id)) {
        if let Some(pin) = &workspace.template
            && let Ok(name) = pin.template.parse()
            && let Some(row) = snapshot.templates().get(&name)?
            && row.digest == pin.digest
        {
            file::put_template(
                &mut manifest.templates,
                ManifestTemplate {
                    name: row.name,
                    kind: row.kind,
                    source: row.source,
                    subdir: row.subdir,
                    revision: row.revision,
                    digest: row.digest,
                },
            );
        }
    }
    Ok(manifest)
}

/// `text` as an absolute, real place on this machine.
pub(super) fn place(host: &Host, text: &str) -> Result<PathBuf, Error> {
    let machine = host.machine();
    let absolute =
        template::absolute(text, machine.cwd(), machine.user_home()).ok_or_else(|| {
            Error::PathRelative {
                text: text.to_owned(),
            }
        })?;
    place_of(host, &absolute)
}

/// `absolute` with its links resolved: the longest part that exists is
/// made real and the rest added.
pub(super) fn place_of(host: &Host, absolute: &Path) -> Result<PathBuf, Error> {
    let absolute = template::normalize(absolute);
    for ancestor in absolute.ancestors() {
        if let Some(real) = host.tree().canonical(ancestor)? {
            let rest = absolute.strip_prefix(ancestor).unwrap_or(Path::new(""));
            return Ok(if rest.as_os_str().is_empty() {
                real
            } else {
                real.join(rest)
            });
        }
    }
    Ok(absolute)
}

/// The command that resumes a setup of `name` at `path`, made by `how` as
/// `role`. Only `node init` and `node add` take `--hub`: a Hub is
/// resumed by the `hub` form, which keeps the membership already recorded
/// when it sits in another Hub.
pub(super) fn rerun(
    host: &Host,
    role: Role,
    how: How,
    name: &WorkspaceName,
    path: &Path,
    hub: Option<&Workspace>,
) -> String {
    let hub = match role {
        Role::Node => hub.map_or_else(String::new, |hub| format!(" --hub {}", hub.name)),
        Role::Hub => String::new(),
    };
    render_path_command(shell_quote_path(path).and_then(|place| {
        let args = match how {
            How::Init => format!("{} init {name}{hub} --path {place}", role.as_str()),
            How::Register => format!("{} add {place}{hub}", role.as_str()),
        };
        host.machine().try_command(&args)
    }))
}

/// Step 2: the id, name and path reserved as a row, with the Hub,
/// membership, dependency, label and tool rows. Returns whether anything
/// changed and the workspace state preserved by the reservation.
fn reserve(ctx: &Ctx<'_>, plan: &Plan) -> Result<(bool, StepState), Error> {
    let host = ctx.state();
    let now = ctx.now();
    let desired = Workspace {
        id: plan.id.clone(),
        name: plan.name.clone(),
        path: plan.path.clone(),
        remote: plan.remote.clone(),
        branch: plan.branch.clone(),
        description: plan.description.clone(),
        origin: plan.existing.as_ref().map_or(
            match plan.how {
                How::Init => WorkspaceOrigin::Init,
                How::Register => WorkspaceOrigin::Register,
            },
            |row| row.origin,
        ),
        // Only a placeholder: the live row's state is read in the
        // transaction below, since another retry may have moved it since
        // `check` read `plan.existing`.
        state: StepState::Pending,
        template: plan.pin.clone(),
        created_at: plan.existing.as_ref().map_or(now, |row| row.created_at),
        updated_at: now,
    };
    Ok(host.store().write(|tx| {
        let before = Book::in_tx(tx)?;
        let mut changed = false;
        if let Some(old) = &plan.replaced {
            tx.workspaces().delete(old)?;
            changed = true;
        }
        let state = before
            .by_id(&plan.id)
            .map_or(StepState::Pending, |row| row.state);
        let desired = Workspace {
            state,
            ..desired.clone()
        };
        let same = before.by_id(&plan.id).is_some_and(|row| {
            Workspace {
                updated_at: row.updated_at,
                ..desired.clone()
            } == *row
        });
        if !same {
            tx.workspaces().put(&desired)?;
            changed = true;
        }
        if plan.is_hub {
            let division = plan.division.clone().or_else(|| {
                plan.own
                    .as_ref()
                    .and_then(|own| own.hub.as_ref())
                    .and_then(|found| found.division.clone())
            });
            let hub = Hub {
                workspace_id: plan.id.clone(),
                division,
            };
            if before.hub(&plan.id) != Some(&hub) {
                tx.hubs().put(&hub)?;
                changed = true;
            }
        }
        if let Some(hub) = &plan.hub {
            let current = before.membership(&plan.id);
            if current.map(|found| &found.hub_id) != Some(&hub.id) {
                tx.memberships().put(&Membership {
                    hub_id: hub.id.clone(),
                    node_id: plan.id.clone(),
                    joined_at: now,
                })?;
                changed = true;
            }
        }
        let mut current: Vec<WorkspaceId> = before
            .dependencies
            .iter()
            .filter(|found| found.workspace_id == plan.id)
            .map(|found| found.depends_on.clone())
            .collect();
        let mut wanted = plan.dependencies.clone();
        current.sort();
        wanted.sort();
        wanted.dedup();
        if current != wanted {
            tx.dependencies().clear(&plan.id)?;
            for depends_on in &wanted {
                tx.dependencies().put(&Dependency {
                    workspace_id: plan.id.clone(),
                    depends_on: depends_on.clone(),
                })?;
            }
            changed = true;
        }
        let mut labels = tx.workspaces().labels(&plan.id)?;
        labels.sort();
        if labels != plan.labels {
            tx.workspaces().clear_labels(&plan.id)?;
            for label in &plan.labels {
                tx.workspaces().put_label(&plan.id, label)?;
            }
            changed = true;
        }
        let tools = tx.workspaces().tools(&plan.id)?;
        for tool in &plan.tools {
            if !tools.iter().any(|found| found.tool == *tool) {
                tx.workspaces().put_tool(
                    &plan.id,
                    WorkspaceTool {
                        tool: *tool,
                        state: StepState::Pending,
                    },
                )?;
                changed = true;
            }
        }
        Ok((changed, state))
    })?)
}

/// The placeholders' values for this workspace.
fn values(plan: &Plan) -> Values {
    Values {
        name: plan.name.to_string(),
        id: plan.id.to_string(),
        description: plan.description.clone().unwrap_or_default(),
        branch: plan.branch.clone(),
        hub: plan
            .hub
            .as_ref()
            .map_or_else(|| plan.name.to_string(), |hub| hub.name.to_string()),
    }
}

/// Step 3: the directory, `git init`, and the template's files, each
/// written only where nothing is.
fn create(ctx: &Ctx<'_>, plan: &Plan) -> Result<(StepResult, Vec<FileReport>), Error> {
    let host = ctx.state();
    let tree = host.tree();
    let mut any = tree.ensure_shared_dir(&plan.path)? == constellation_store::tree::Change::Created;
    if tree.entry(&plan.path.join(".git"))? == TreeEntry::Missing {
        host.repository().init(&plan.path, &plan.branch)?;
        any = true;
    }
    let mut files = Vec::new();
    let Some(resolved) = &plan.template else {
        return Ok((StepResult::Skipped, files));
    };
    let journal = host.machine().staging_dir().join("template-files");
    for entry in resolved.filled(&values(plan)) {
        match entry {
            Entry::Dir(relative) => {
                if tree.ensure_shared_dir(&plan.path.join(relative))?
                    == constellation_store::tree::Change::Created
                {
                    any = true;
                }
            }
            Entry::File {
                path,
                bytes,
                executable,
            } => {
                let target = plan.path.join(&path);
                if let Some(parent) = target.parent() {
                    tree.ensure_shared_dir(parent)?;
                }
                let change =
                    file::file_change(tree.create_shared(&target, &bytes, executable, &journal)?);
                let change = if change == FileChange::Kept
                    && target == plan.path.join("INDEX.md")
                    && plan.role == Role::Hub
                    && matches!(tree.entry(&target)?, TreeEntry::File { .. })
                    && file::planned(host, &target, &bytes)? == FileChange::Unchanged
                {
                    FileChange::Unchanged
                } else {
                    change
                };
                any |= change == FileChange::Created;
                files.push(FileReport {
                    path: target,
                    change,
                });
            }
            Entry::Link { path, target } => {
                let link = plan.path.join(&path);
                if let Some(parent) = link.parent() {
                    tree.ensure_shared_dir(parent)?;
                }
                let change = file::file_change(tree.link_shared(&link, Path::new(&target))?);
                any |= change == FileChange::Created;
                files.push(FileReport { path: link, change });
            }
        }
    }
    Ok((
        if any {
            StepResult::Done
        } else {
            StepResult::Unchanged
        },
        files,
    ))
}

/// The workspace's own manifest as this setup leaves it.
fn own_manifest(plan: &Plan) -> Manifest {
    let mut found = match &plan.own {
        Some(own) if own.workspace.id == plan.id || plan.new_id => own.clone(),
        Some(_) | None => Manifest {
            schema: MANIFEST_SCHEMA,
            workspace: ManifestWorkspace {
                id: plan.id.clone(),
                name: plan.name.clone(),
                description: None,
            },
            origin: None,
            hub: None,
            labels: BTreeMap::new(),
            nodes: Vec::new(),
            templates: Vec::new(),
        },
    };
    found.workspace = ManifestWorkspace {
        id: plan.id.clone(),
        name: plan.name.clone(),
        description: plan.description.clone(),
    };
    found.origin = match plan.how {
        How::Init => plan.pin.clone(),
        How::Register => found.origin.or_else(|| plan.pin.clone()),
    };
    if plan.role == Role::Hub {
        found.hub = Some(ManifestHub {
            division: plan.division.clone(),
            tools: plan.tools.clone(),
        });
    }
    found.labels = plan
        .labels
        .iter()
        .map(|label| (label.key.clone(), label.value.clone()))
        .collect();
    found
}

/// The `[[template]]` entry for a registered template this setup used.
fn template_entry(
    host: &Host,
    resolved: Option<&Resolved>,
) -> Result<Option<ManifestTemplate>, Error> {
    let Some(resolved) = resolved else {
        return Ok(None);
    };
    let Ok(name) = resolved.name.parse() else {
        return Ok(None);
    };
    let Some(row) = host.store().read()?.templates().get(&name)? else {
        return Ok(None);
    };
    Ok(Some(ManifestTemplate {
        name: row.name,
        kind: row.kind,
        source: row.source,
        subdir: row.subdir,
        revision: row.revision,
        digest: row.digest,
    }))
}

/// Step 4: the workspace's own `constellation.toml`; for a node, its entry
/// in the Hub's manifest; and `INDEX.md`'s generated block.
fn identify(ctx: &Ctx<'_>, plan: &Plan) -> Result<Vec<FileReport>, Error> {
    let host = ctx.state();
    identify_files(host, plan, false)
}

/// The files of step 4, written or, for a dry run, planned.
fn identify_files(host: &Host, plan: &Plan, dry_run: bool) -> Result<Vec<FileReport>, Error> {
    let mut files = Vec::new();
    let mut own = own_manifest(plan);
    let template = template_entry(host, plan.template.as_ref())?;
    if plan.role == Role::Hub
        && let Some(entry) = template.clone()
    {
        file::put_template(&mut own.templates, entry);
    }
    let write_own = match plan.how {
        How::Init => true,
        How::Register => plan.own.as_ref() != Some(&own),
    };
    if plan.role == Role::Hub {
        files.extend(file::write_hub(
            host,
            &plan.path,
            &own,
            file::HubWrite::Sync {
                write: write_own,
                missing: if plan.how == How::Init {
                    IndexMissing::Create
                } else {
                    IndexMissing::Leave
                },
            },
            dry_run,
        )?);
    } else if write_own {
        files.push(file::write(host, &plan.path, &own, dry_run)?);
    }
    if let Some(hub) = &plan.hub {
        // Reserve ends before Identify. Another node may have joined since Check.
        // Keep the same lock through publication of both files (STD-03 R6).
        let _guard = (!dry_run)
            .then(|| host.store().hub_manifest_guard(&hub.id))
            .transpose()?;
        let found = read_hub_manifest(host, hub)?;
        let mut hub_file = match &found {
            Some(current) => current.clone(),
            None => registry_manifest(host, &Book::read(host)?, hub)?,
        };
        let mut refs = plan.dependency_refs.clone();
        refs.sort();
        let entry = file::node_entry(
            &hub_file,
            &hub.path,
            file::NodeEntry {
                id: &plan.id,
                name: &plan.name,
                path: &plan.path,
                remote: &plan.remote,
                branch: &plan.branch,
                tools: &plan.tools,
                depends_on: refs,
            },
        );
        file::put_node(&mut hub_file.nodes, entry);
        if let Some(entry) = template {
            file::put_template(&mut hub_file.templates, entry);
        }
        let write = found.as_ref() != Some(&hub_file);
        files.extend(file::write_hub(
            host,
            &hub.path,
            &hub_file,
            file::HubWrite::Sync {
                write,
                missing: IndexMissing::Leave,
            },
            dry_run,
        )?);
    }
    Ok(files)
}

/// Step 5: the Orbit binding. Returns the result, Orbit's id when bound,
/// and whether this run made Orbit's workspace.
fn bind(ctx: &Ctx<'_>, plan: &Plan) -> Result<(StepResult, Option<String>, bool), Error> {
    let host = ctx.state();
    let book = Book::read(host)?;
    let held = book
        .binding(&plan.id)
        .map(|found| found.orbit_workspace.clone());
    if plan.mode == OrbitMode::Skip {
        return Ok((StepResult::Skipped, held, false));
    }
    let known = match (plan.mode, plan.orbit.list(host)) {
        (_, Ok(known)) => known,
        (OrbitMode::AdoptOnly, Err(_)) => return Ok((StepResult::Pending, held, false)),
        (OrbitMode::Bind | OrbitMode::Skip, Err(err)) => return Err(err),
    };
    let mut made = false;
    let found = match orbit::at_path(host, &known, &plan.path)? {
        Some(found) => found.clone(),
        None if plan.mode == OrbitMode::AdoptOnly => {
            return Ok((StepResult::Pending, held, false));
        }
        None => {
            if let Some(other) = known.iter().find(|found| found.name == plan.name.as_str()) {
                return Err(Error::OrbitNameTaken {
                    name: plan.name.to_string(),
                    path: other
                        .repo_root
                        .clone()
                        .unwrap_or_else(|| String::from("an unknown path")),
                    init: plan.orbit.command("workspace init --name <other>"),
                    here: plan.path.clone(),
                });
            }
            plan.orbit
                .init(host, &plan.path, plan.name.as_str(), &plan.branch)?;
            made = true;
            let known = plan.orbit.list(host)?;
            orbit::at_path(host, &known, &plan.path)?
                .cloned()
                .ok_or_else(|| Error::OrbitFailed {
                    action: String::from("orbit workspace init"),
                    detail: format!(
                        "it succeeded, but Orbit lists no workspace at {} afterwards",
                        plan.path.display()
                    ),
                })?
        }
    };
    if held.as_deref() == Some(found.id.as_str()) {
        return Ok((StepResult::Unchanged, Some(found.id), made));
    }
    host.store().write(|tx| {
        tx.orbit_bindings().put(&OrbitBinding {
            workspace_id: plan.id.clone(),
            orbit_workspace: found.id.clone(),
            bound_at: ctx.now(),
        })
    })?;
    Ok((StepResult::Done, Some(found.id), made))
}

/// Step 6: each tool's workspace step. Only `init` writes a file, the
/// Formation house file; the rest is counted from what is there.
fn tools(ctx: &Ctx<'_>, plan: &Plan) -> Result<Vec<FileReport>, Error> {
    let host = ctx.state();
    let mut files = Vec::new();
    if plan.how == How::Init && plan.tools.contains(&Tool::Formation) {
        files.extend(file::formation_house(host, &plan.path, false)?);
    }
    record_tools(host, &plan.id, &plan.path, &plan.tools)?;
    Ok(files)
}

/// Count each of `tools` done or pending in `path` and record it.
pub(super) fn record_tools(
    host: &Host,
    id: &WorkspaceId,
    path: &Path,
    tools: &[Tool],
) -> Result<(), Error> {
    let current = Extras::read(host, id)?.tools;
    let mut wanted = Vec::new();
    for tool in tools {
        let done = file::any_present(host, path, rule::done_markers(*tool))?;
        let state = if done {
            StepState::Ready
        } else {
            StepState::Pending
        };
        if !current
            .iter()
            .any(|found| found.tool == *tool && found.state == state)
        {
            wanted.push(WorkspaceTool { tool: *tool, state });
        }
    }
    if !wanted.is_empty() {
        host.store().write(|tx| {
            for found in &wanted {
                tx.workspaces().put_tool(id, *found)?;
            }
            Ok(())
        })?;
    }
    Ok(())
}

/// Step 7: decide the row's state from the binding in the same write.
fn ready(ctx: &Ctx<'_>, plan: &Plan) -> Result<(bool, Option<String>), Error> {
    let host = ctx.state();
    Ok(host.store().write(|tx| {
        let bound = tx
            .orbit_bindings()
            .all()?
            .into_iter()
            .find(|binding| binding.workspace_id == plan.id)
            .map(|binding| binding.orbit_workspace);
        let state = if bound.is_some() {
            StepState::Ready
        } else {
            StepState::Pending
        };
        let Some(row) = tx.workspaces().get(&plan.id)? else {
            return Ok((false, bound));
        };
        if row.state == state {
            return Ok((false, bound));
        }
        tx.workspaces().put(&Workspace {
            state,
            updated_at: ctx.now(),
            ..row
        })?;
        Ok((true, bound))
    })?)
}

/// What to run next after this setup.
fn next_steps(
    host: &Host,
    plan: &Plan,
    binding: Binding,
    tool_rows: &[WorkspaceTool],
) -> Vec<Next> {
    let mut next = Vec::new();
    if let Some(resolved) = &plan.template {
        for filled in resolved.next(&values(plan)) {
            let mut why = format!(
                "{}'s own setup, run in {}",
                resolved.name,
                plan.path.display()
            );
            // Escaped, so a value stays on the line and drives no terminal.
            for (placeholder, value) in &filled.apart {
                why.push_str(&format!("; {placeholder} is {value:?}"));
            }
            next.push(Next::new(Rank::Workspace, filled.command, why));
        }
    }
    if binding == Binding::Unbound {
        if plan.orbit.program.is_none() {
            next.push(Next::new(
                Rank::ToolProgram,
                host.machine().command("tool install orbit"),
                "Orbit is not installed",
            ));
        }
        next.push(Next::new(
            Rank::Workspace,
            plan.rerun.clone(),
            format!("{} is identified; this binds Orbit and finishes", plan.name),
        ));
    }
    let orbit_mcp = plan.orbit.try_command("workspace init --mcp");
    let orbit_mcp = orbit_mcp.as_deref().map_err(|path| *path);
    if binding == Binding::Made {
        next.push(Next::new(
            Rank::WorkspaceTool,
            rule::tool_command(Tool::Orbit, &plan.path, "", orbit_mcp),
            "gives agents Orbit's tools here; it edits client files you should review",
        ));
    }
    let update = host.machine().command(&format!(
        "{} update {} --tool formation",
        plan.role.as_str(),
        plan.name
    ));
    for row in tool_rows {
        if row.state == StepState::Pending {
            next.push(Next::new(
                Rank::WorkspaceTool,
                rule::tool_command(row.tool, &plan.path, &update, orbit_mcp),
                format!("{}'s step in {} is not done", row.tool, plan.name),
            ));
        }
    }
    if plan.how == How::Init && host.repository().head(&plan.path).ok().flatten().is_none() {
        next.push(Next::new(
            Rank::Review,
            commit_command(&plan.path, &plan.name),
            "review the new tree and commit it; this command never commits",
        ));
    }
    next
}

/// The command that commits a new tree.
pub(super) fn commit_command(path: &Path, name: &WorkspaceName) -> String {
    render_path_command(
        shell_quote_path(path).map(|place| {
            format!("git -C {place} add -A && git -C {place} commit -m \"Start {name}\"")
        }),
    )
}

/// The report of a dry run: what each step would do, and every file.
fn dry_run(ctx: &Ctx<'_>, plan: &Plan) -> Result<SetupReport, Error> {
    let host = ctx.state();
    let mut files = Vec::new();
    let mut steps = vec![StepReport {
        step: Step::Check,
        result: StepResult::Done,
        detail: None,
    }];
    steps.push(StepReport {
        step: Step::Reserve,
        result: if plan.existing.is_some() {
            StepResult::Unchanged
        } else {
            StepResult::Would
        },
        detail: Some(format!("{} ({})", plan.id, plan.id_source.as_str())),
    });
    if let Some(resolved) = &plan.template {
        for entry in resolved.filled(&values(plan)) {
            let (path, bytes) = match &entry {
                Entry::Dir(_) => continue,
                Entry::File { path, bytes, .. } => (plan.path.join(path), bytes.clone()),
                Entry::Link { path, target } => (plan.path.join(path), target.clone().into_bytes()),
            };
            let change = match host.tree().entry(&path)? {
                TreeEntry::Missing => FileChange::WouldCreate,
                TreeEntry::File { .. } => file::planned(host, &path, &bytes)?,
                TreeEntry::Dir | TreeEntry::Link { .. } | TreeEntry::Other => FileChange::WouldKeep,
            };
            files.push(FileReport { path, change });
        }
        steps.push(StepReport {
            step: Step::Create,
            result: StepResult::Would,
            detail: Some(format!("from {}", resolved.name)),
        });
    } else {
        steps.push(StepReport {
            step: Step::Create,
            result: StepResult::Skipped,
            detail: None,
        });
    }
    let identify = identify_files(host, plan, true)?;
    steps.push(StepReport {
        step: Step::Identify,
        result: if identify
            .iter()
            .all(|found| found.change == FileChange::Unchanged)
        {
            StepResult::Unchanged
        } else {
            StepResult::Would
        },
        detail: None,
    });
    files.extend(identify);
    let orbit_detail = match plan.mode {
        OrbitMode::Skip => None,
        OrbitMode::Bind | OrbitMode::AdoptOnly => match plan.orbit.list(host) {
            Ok(known) => Some(match orbit::at_path(host, &known, &plan.path)? {
                Some(found) => format!("adopt {}", found.id),
                None if plan.mode == OrbitMode::AdoptOnly => String::from("Orbit has none here"),
                None => plan.orbit.command(&format!(
                    "workspace init --name {} --base-branch {}",
                    shell_quote(plan.name.as_str()),
                    shell_quote(&plan.branch)
                )),
            }),
            Err(err) => Some(err.to_string()),
        },
    };
    steps.push(StepReport {
        step: Step::Orbit,
        result: if plan.mode == OrbitMode::Skip {
            StepResult::Skipped
        } else {
            StepResult::Would
        },
        detail: orbit_detail,
    });
    if plan.how == How::Init && plan.tools.contains(&Tool::Formation) {
        files.extend(file::formation_house(host, &plan.path, true)?);
    }
    steps.push(StepReport {
        step: Step::Tools,
        result: if plan.tools.is_empty() {
            StepResult::Skipped
        } else {
            StepResult::Would
        },
        detail: None,
    });
    steps.push(StepReport {
        step: Step::Ready,
        result: if plan.mode == OrbitMode::Skip {
            StepResult::Pending
        } else {
            StepResult::Would
        },
        detail: None,
    });
    let book = Book::read(host)?;
    Ok(SetupReport {
        role: plan.role,
        how: plan.how,
        id: plan.id.clone(),
        id_source: plan.id_source,
        name: plan.name.clone(),
        path: plan.path.clone(),
        hub: plan.hub.as_ref().map(|hub| hub.name.clone()),
        template: plan.pin.clone(),
        steps,
        files,
        orbit: book
            .binding(&plan.id)
            .map(|found| found.orbit_workspace.clone()),
        state: plan
            .existing
            .as_ref()
            .map_or(StepState::Pending, |row| row.state),
        identified: plan.existing.is_some(),
        nodes: Vec::new(),
        next: Vec::new(),
        dry_run: true,
    })
}

/// `hub add`'s second half: each node the Hub's manifest lists that
/// sits on this machine is registered as `node add` would, adopting
/// Orbit's workspace where Orbit knows it and never making one.
fn restore_nodes(ctx: &Ctx<'_>, report: &SetupReport) -> Result<Vec<NodeFound>, Error> {
    let host = ctx.state();
    let Some(manifest) = file::read(host, &report.path)? else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for node in &manifest.nodes {
        let place = match node.path.as_deref() {
            Some(relative) => file::node_place(host, &report.path, relative)?,
            None => None,
        };
        let mut found = NodeFound {
            name: node.name.to_string(),
            id: node.id.clone(),
            path: place.clone(),
            result: NodeResult::Missing,
            detail: None,
        };
        let Some(place) = place else {
            out.push(found);
            continue;
        };
        if host.tree().entry(&place)? != TreeEntry::Dir {
            out.push(found);
            continue;
        }
        let book = Book::read(host)?;
        if let Some(row) = book.by_id(&node.id)
            && row.path == place
            && book.hub_of(&node.id).is_some_and(|hub| hub.id == report.id)
        {
            found.result = NodeResult::Unchanged;
            out.push(found);
            continue;
        }
        if report.dry_run {
            found.result = NodeResult::Would;
            out.push(found);
            continue;
        }
        let request = SetupRequest {
            path: Some(place.display().to_string()),
            hub: Some(report.id.to_string()),
            ..SetupRequest::default()
        };
        match run(
            ctx,
            Role::Node,
            How::Register,
            &request,
            OrbitMode::AdoptOnly,
        ) {
            Ok(_) => found.result = NodeResult::Registered,
            Err(err) => {
                found.result = NodeResult::Refused;
                found.detail = Some(err.to_string());
            }
        }
        out.push(found);
    }
    // A node restored before the one it needs gets that dependency now.
    if !report.dry_run {
        let candidates: Vec<Dependency> = manifest
            .nodes
            .iter()
            .flat_map(|node| {
                node.depends_on.iter().map(move |reference| Dependency {
                    workspace_id: node.id.clone(),
                    depends_on: reference.id.clone(),
                })
            })
            .collect();
        let refused = host.store().write(|tx| {
            let mut book = Book::in_tx(tx)?;
            let mut refused = Vec::new();
            for dependency in &candidates {
                if book.by_id(&dependency.workspace_id).is_none()
                    || book.by_id(&dependency.depends_on).is_none()
                    || book.dependencies.contains(dependency)
                {
                    continue;
                }
                if rule::dependency_cycle(
                    &book.dependencies,
                    &dependency.workspace_id,
                    &dependency.depends_on,
                )
                .is_some()
                {
                    refused.push(dependency.clone());
                } else {
                    tx.dependencies().put(dependency)?;
                    book.dependencies.push(dependency.clone());
                }
            }
            Ok(refused)
        })?;
        for dependency in refused {
            if let Some(found) = out
                .iter_mut()
                .find(|node| node.id == dependency.workspace_id)
            {
                let detail = format!(
                    "dependency on {} refused: dependency cycle",
                    dependency.depends_on
                );
                match &mut found.detail {
                    Some(existing) => {
                        existing.push_str("; ");
                        existing.push_str(&detail);
                    }
                    None => found.detail = Some(detail),
                }
            }
        }
    }
    Ok(out)
}
