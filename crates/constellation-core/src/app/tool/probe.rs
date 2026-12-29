//! What is on the machine for one tool: every program found, which one
//! runs, who owns it, its version and whether its own setup is done. Reads
//! only, and runs nothing but `<tool> --version`.

use constellation_store::contract::{Digest, Receipt, Tool, Version};
use constellation_store::digest;
use constellation_store::receipt::{self, RECEIPT_FILE};
use constellation_store::tree::{Entry, Program, WalkedKind};
use constellation_system::Call;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::rule::{self, Owner, Recipe};
use super::{Error, External, Managed, Source, ToolState, ToolStatus};
use crate::host::{CANON_ROOT, FORMATION_HOME, Host, ORBIT_ROOT, SCRIBE_ROOT};

/// How long `<tool> --version` may take.
pub(super) const PROBE_DEADLINE: Duration = Duration::from_secs(30);

/// The most bytes a receipt may hold.
const RECEIPT_LIMIT: u64 = 64 * 1024;

/// Everything about `tool` on this machine.
pub(super) fn probe(host: &Host, tool: Tool) -> Result<ToolStatus, Error> {
    let snapshot = host.store().read()?;
    probe_in(host, tool, &snapshot)
}

/// Probe using the caller's registry snapshot.
pub(super) fn probe_in(
    host: &Host,
    tool: Tool,
    snapshot: &constellation_store::Snapshot,
) -> Result<ToolStatus, Error> {
    probe_in_with_dir(host, tool, snapshot, None)
}

/// Probe using a previously checked data directory for Orbit binding.
pub(super) fn probe_in_with_dir(
    host: &Host,
    tool: Tool,
    snapshot: &constellation_store::Snapshot,
    data_dir: Option<&Path>,
) -> Result<ToolStatus, Error> {
    let recipe = rule::recipe(tool);
    let machine = host.machine();
    let managed = managed_in(host, tool, snapshot)?;
    let managed_program = host
        .tree()
        .programs(&[machine.bin_dir()], tool.name())
        .into_iter()
        .next();

    let mut externals = Vec::new();
    let mut runs: Option<(PathBuf, Option<Source>)> = None;
    for program in host.tree().programs(machine.search_path(), tool.name()) {
        let is_managed = is_managed_program(host, &program, managed_program.as_ref());
        let source = if is_managed {
            managed.as_ref().map(source_of)
        } else {
            let owner = rule::owner_of(&program.resolved, machine.user_home());
            externals.push(External {
                path: program.path.clone(),
                resolved: program.resolved.clone(),
                owner,
                runs: runs.is_none(),
            });
            Some(Source::External(owner))
        };
        if runs.is_none() {
            runs = Some((program.path.clone(), source));
        }
    }
    if runs.is_none()
        && let Some(found) = &managed
    {
        runs = Some((found.path.clone(), Some(source_of(found))));
    }
    let managed_runs = runs.as_ref().is_some_and(|(_, source)| {
        matches!(source, Some(Source::Managed | Source::ManagedAltered))
    });
    let managed = managed.map(|found| Managed {
        runs: managed_runs,
        ..found
    });

    let mut status = ToolStatus {
        tool,
        state: ToolState::Absent,
        version: None,
        source: None,
        verified: None,
        path: None,
        problem: None,
        managed,
        externals,
        manageable: recipe.signed,
        data_dir: data_dir
            .map(Path::to_path_buf)
            .or_else(|| machine.dir(data_dir_var(tool))),
        next: None,
    };
    if let Some((path, source)) = runs {
        match run_version(host, tool, &path) {
            Ok(version) => {
                status.state = if ready(host, &recipe, status.data_dir.as_deref())? {
                    ToolState::Ready
                } else {
                    ToolState::Installed
                };
                status.version = Some(version);
            }
            Err(problem) => status.problem = Some(problem),
        }
        status.verified =
            matches!(source, Some(Source::Managed)).then(|| String::from("signature"));
        status.source = source;
        status.path = Some(path);
    }
    status.next = next(host, &recipe, &status);
    Ok(status)
}

/// Read the managed link without running or following its target during removal.
pub(super) fn managed_target(host: &Host, tool: Tool) -> Result<Option<(Version, PathBuf)>, Error> {
    let machine = host.machine();
    let link = machine.bin_dir().join(tool.name());
    let Entry::Link { target } = host.tree().entry(&link)? else {
        return Ok(None);
    };
    let tools = machine.tools_dir().join(tool.name());
    let Some(version_dir) = target
        .parent()
        .filter(|dir| dir.parent() == Some(tools.as_path()))
    else {
        return Ok(None);
    };
    let version = version_dir
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| name.parse::<Version>().ok());
    let Some(version) = version else {
        return Ok(None);
    };
    Ok(Some((version, target)))
}

/// The install `bin/<tool>` points at, checked against its receipt.
fn managed_in(
    host: &Host,
    tool: Tool,
    snapshot: &constellation_store::Snapshot,
) -> Result<Option<Managed>, Error> {
    let Some((version, target)) = managed_target(host, tool)? else {
        return Ok(None);
    };
    let Some(version_dir) = target.parent() else {
        return Ok(None);
    };
    let row = snapshot.tool_installs().get(tool)?;
    let receipt_ok = matched(host, tool, &version, version_dir, &target).map(|receipt| receipt.key);
    Ok(Some(Managed {
        version,
        path: target.clone(),
        altered: receipt_ok.is_none(),
        verified_by: receipt_ok,
        previous_version: row.and_then(|row| row.previous_version),
        runs: false,
    }))
}

/// Describe the payload only. A receipt cannot vouch for its own bytes.
pub(super) fn inventory(
    host: &Host,
    dir: &Path,
) -> Result<(BTreeMap<String, Digest>, Digest), Error> {
    let walk = host.tree().walk(dir, &[RECEIPT_FILE])?;
    let mut files = BTreeMap::new();
    for entry in &walk.entries {
        match &entry.kind {
            WalkedKind::File { sha256, .. } => {
                files.insert(entry.path.clone(), Digest::from_bytes(*sha256));
            }
            WalkedKind::Dir => {}
            WalkedKind::Link { .. } => {
                return Err(Error::Occupied {
                    path: dir.join(&entry.path),
                });
            }
        }
    }
    Ok((files, digest::of_entries(walk.entries)))
}

/// Read the binary evidence used by status and rollback, including old receipts.
fn matched(
    host: &Host,
    tool: Tool,
    version: &Version,
    dir: &Path,
    binary: &Path,
) -> Option<Receipt> {
    let tree = host.tree();
    let path = dir.join(RECEIPT_FILE);
    if tree.entry(dir).ok()? != Entry::Dir
        || !matches!(tree.entry(&path).ok()?, Entry::File { .. })
        || !matches!(tree.entry(binary).ok()?, Entry::File { executable: true })
        || binary != dir.join(tool.name())
    {
        return None;
    }
    let text = tree.read_file(&path, RECEIPT_LIMIT).ok()??;
    let receipt = receipt::parse_receipt(&path, &text).ok()?;
    (receipt.tool == tool
        && receipt.version == *version
        && receipt.verified == "signature"
        && !receipt.key.is_empty()
        && tree.file_digest(binary).ok()? == receipt.digest)
        .then_some(receipt)
}

/// The signing key of a matching binary receipt.
pub(super) fn receipt_matches(
    host: &Host,
    tool: Tool,
    version: &Version,
    dir: &Path,
    binary: &Path,
) -> Option<String> {
    let receipt = matched(host, tool, version, dir, binary)?;
    if receipt.files.is_none() && receipt.tree.is_none() {
        return Some(receipt.key);
    }
    inventory_matches(host, dir, &receipt).then_some(receipt.key)
}

/// Only a matching full inventory permits deletion. Incomplete reads fail closed.
pub(super) fn owns_tree(host: &Host, tool: Tool, version: &Version, dir: &Path) -> bool {
    let Some(receipt) = matched(host, tool, version, dir, &dir.join(tool.name())) else {
        return false;
    };
    inventory_matches(host, dir, &receipt)
}

fn inventory_matches(host: &Host, dir: &Path, receipt: &Receipt) -> bool {
    let (Some(files), Some(tree)) = (&receipt.files, &receipt.tree) else {
        return false;
    };
    inventory(host, dir).is_ok_and(|(found, digest)| &found == files && &digest == tree)
}

/// The version `path --version` reports, run with a cleared environment.
pub(super) fn run_version(host: &Host, tool: Tool, path: &Path) -> Result<Version, String> {
    let call = Call::new(path.as_os_str(), PROBE_DEADLINE).arg("--version");
    let reply = host.runner().run(&call).map_err(|err| err.to_string())?;
    if !reply.success() {
        return Err(format!(
            "{} --version exited {}: {}",
            path.display(),
            reply
                .code
                .map_or_else(|| String::from("by a signal"), |code| code.to_string()),
            reply.first_error_line()
        ));
    }
    rule::version_from_output(tool, &reply.stdout)
        .ok_or_else(|| format!("{} --version gave no version", path.display()))
}

/// Whether the tool's own first-run setup is done.
fn ready(host: &Host, recipe: &Recipe, data_dir: Option<&Path>) -> Result<bool, Error> {
    let Some(dir) = data_dir else {
        return Ok(false);
    };
    let marker = match recipe.ready_marker {
        Some(name) => dir.join(name),
        None => dir.to_path_buf(),
    };
    Ok(host.tree().entry(&marker)? != Entry::Missing)
}

/// The one step that moves `status` on.
fn next(host: &Host, recipe: &Recipe, status: &ToolStatus) -> Option<String> {
    match status.state {
        ToolState::Absent if recipe.signed => Some(
            host.machine()
                .command(&format!("tool install {}", recipe.tool)),
        ),
        ToolState::Absent => Some(recipe.own_install()),
        ToolState::Installed => Some(recipe.first_run.to_owned()),
        ToolState::Ready => None,
    }
}

/// Whether the program found on `PATH` is the managed one: `<home>/bin` is
/// on `PATH`, or it resolves to the file the link resolves to.
fn is_managed_program(host: &Host, program: &Program, managed: Option<&Program>) -> bool {
    program.path.parent() == Some(host.machine().bin_dir().as_path())
        || managed.is_some_and(|managed| managed.resolved == program.resolved)
}

/// The source a managed install is shown as.
fn source_of(managed: &Managed) -> Source {
    if managed.altered {
        Source::ManagedAltered
    } else {
        Source::Managed
    }
}

/// The owner of the first external program, for a refusal.
pub(super) fn first_external(status: &ToolStatus) -> Option<(&External, Owner)> {
    status
        .externals
        .first()
        .map(|external| (external, external.owner))
}

/// The variable that names `tool`'s own home directory, with its default.
pub(super) fn data_dir_var(tool: Tool) -> &'static cw_app::EnvVar {
    match tool {
        Tool::Orbit => &ORBIT_ROOT,
        Tool::Canon => &CANON_ROOT,
        Tool::Scribe => &SCRIBE_ROOT,
        Tool::Formation => &FORMATION_HOME,
    }
}
