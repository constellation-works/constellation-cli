//! Asking Orbit, the one tool a plugin can extend today: its version, the
//! plugins it holds, and the three commands that add, upgrade and remove
//! one. Never `--enable`, `--grant` or `--allow-build`: enabling a plugin
//! and granting what it may touch stay the user's act in Orbit.

use constellation_store::contract::{PluginName, Tool, Version};
use constellation_system::{Call, Reply};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use super::Error;
use crate::app::tool::{self, ToolState, ToolStatus};
use crate::host::{APP, Host, ORBIT_ROOT};

/// How long a question to Orbit may take.
const QUESTION_DEADLINE: Duration = Duration::from_secs(30);

/// How long Orbit may take to install, upgrade or remove a plugin.
const CHANGE_DEADLINE: Duration = Duration::from_secs(300);

/// The most bytes Orbit's plugin list may hold.
const LIST_LIMIT: usize = 4 * 1024 * 1024;

/// Orbit as installed here: its program and version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Orbit {
    /// The program that runs.
    pub(super) program: PathBuf,
    /// The version it reports.
    pub(super) version: Version,
    /// Whether the selected root has completed setup.
    pub(super) ready: bool,
}

/// A plugin Orbit holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeldPlugin {
    /// Its namespace.
    pub namespace: String,
    /// Its version.
    pub version: String,
    /// The source Orbit recorded.
    pub source: Option<String>,
}

/// Orbit's program and version, or `None` when it is not installed.
pub(super) fn find(host: &Host) -> Result<Option<Orbit>, Error> {
    let snapshot = host.store().read()?;
    find_in(host, &snapshot)
}

pub(super) fn find_in(
    host: &Host,
    snapshot: &constellation_store::Snapshot,
) -> Result<Option<Orbit>, Error> {
    let root = orbit_root(host)?;
    let status: ToolStatus =
        tool::orbit_status_in(host, snapshot, root.as_deref()).map_err(cw_base::Error::from)?;
    Ok(match (status.state, status.path, status.version) {
        (ToolState::Installed | ToolState::Ready, Some(program), Some(version)) => Some(Orbit {
            program,
            version,
            ready: status.state == ToolState::Ready,
        }),
        _ => None,
    })
}

/// Orbit, or the refusal naming the command that installs it.
pub(super) fn require(host: &Host) -> Result<Orbit, Error> {
    find(host)?.ok_or_else(|| Error::ToolAbsent {
        tool: Tool::Orbit,
        command: host.machine().command("tool install orbit"),
    })
}

/// Every plugin Orbit holds: `orbit plugin list --json`.
pub(super) fn held(host: &Host, orbit: &Orbit) -> Result<Vec<HeldPlugin>, Error> {
    if !orbit.ready {
        return Ok(Vec::new());
    }
    let call = call(
        host,
        orbit,
        QUESTION_DEADLINE,
        &["plugin", "list", "--json"],
    )?
    .stdout_limit(LIST_LIMIT);
    let reply = run(host, &call)?;
    let value: serde_json::Value =
        serde_json::from_slice(&reply.stdout).map_err(|err| Error::OrbitFailed {
            command: call.display(),
            detail: format!("its reply is not JSON: {err}"),
        })?;
    let records = value.as_array().ok_or_else(|| Error::OrbitFailed {
        command: call.display(),
        detail: String::from("its reply is not a list"),
    })?;
    Ok(records
        .iter()
        .filter_map(|record| {
            let text = |field: &str| record.get(field)?.as_str().map(str::to_owned);
            Some(HeldPlugin {
                namespace: text("name")?,
                version: text("version").unwrap_or_default(),
                source: text("source"),
            })
        })
        .collect())
}

pub(super) fn require_ready(host: &Host, orbit: &Orbit) -> Result<(), Error> {
    if orbit.ready {
        return Ok(());
    }
    let root = orbit_root(host)?;
    let scope = host.machine().scoped().then_some(root.as_deref()).flatten();
    let prefix = scope.map_or_else(
        || "orbit".to_owned(),
        |root| {
            format!(
                "orbit --root {}",
                crate::next::shell_quote(&root.display().to_string())
            )
        },
    );
    let init = format!("{prefix} init --non-interactive --machine-name <name> --task-prefix <ABC>");
    Err(Error::OrbitNotReady { init })
}

/// `orbit plugin add <dir>`: Orbit installs the verified bytes, disabled.
pub(super) fn add(host: &Host, orbit: &Orbit, dir: &Path) -> Result<(), Error> {
    let call = call(host, orbit, CHANGE_DEADLINE, &["plugin", "add"])?.arg(dir);
    run(host, &call).map(|_reply| ())
}

/// `orbit plugin upgrade <namespace> <dir>`: Orbit reviews what the new
/// version asks for and disables the plugin when it asks for more.
pub(super) fn upgrade(
    host: &Host,
    orbit: &Orbit,
    namespace: &PluginName,
    dir: &Path,
) -> Result<(), Error> {
    let call = call(
        host,
        orbit,
        CHANGE_DEADLINE,
        &["plugin", "upgrade", namespace.as_str()],
    )?
    .arg(dir);
    run(host, &call).map(|_reply| ())
}

/// `orbit plugin remove <namespace> --confirm`: the user confirmed the
/// removal to this CLI.
pub(super) fn remove(host: &Host, orbit: &Orbit, namespace: &PluginName) -> Result<(), Error> {
    let call = call(
        host,
        orbit,
        CHANGE_DEADLINE,
        &["plugin", "remove", namespace.as_str(), "--confirm"],
    )?;
    run(host, &call).map(|_reply| ())
}

/// A call to Orbit with the user's home and Orbit's root, which Orbit reads
/// its own state from. A scoped run (`--root` or `CONSTELLATION_ROOT`) gives
/// Orbit a root inside the scope, so it never touches the user's own.
fn call(host: &Host, orbit: &Orbit, deadline: Duration, args: &[&str]) -> Result<Call, Error> {
    let mut call = Call::new(orbit.program.as_os_str(), deadline);
    for arg in args {
        call = call.arg(arg);
    }
    let machine = host.machine();
    if let Some(home) = machine.user_home() {
        call = call.env("HOME", home.as_os_str());
    }
    if let Some(root) = orbit_root(host)? {
        call = call.env(ORBIT_ROOT.name_for(APP), root.as_os_str());
    }
    Ok(call)
}

/// The Orbit root a call runs with: the user's own, unless the run is
/// scoped (STD-01 R28). A scoped run uses an `ORBIT_ROOT` that lies inside
/// its home, else `<home>/orbit`, and refuses one outside it. A root that is
/// itself a link is refused however it is spelled (`link`, `link/`, `link/.`),
/// whether the link leads outside the home or inside it.
pub(crate) fn orbit_root(host: &Host) -> Result<Option<PathBuf>, Error> {
    let machine = host.machine();
    if !machine.scoped() {
        return Ok(machine.dir(&ORBIT_ROOT));
    }
    let home = machine.home();
    let root = scoped_root(host);
    let outside = || Error::OrbitOutsideScope {
        root: root.clone(),
        scope: home.to_path_buf(),
    };
    if !root.starts_with(home)
        || root
            .components()
            .any(|part| matches!(part, Component::ParentDir))
    {
        return Err(outside());
    }
    let physical_home = physical_path(host, home)?.ok_or_else(&outside)?;
    let physical_root = physical_path(host, &root)?.ok_or_else(&outside)?;
    if !physical_root.starts_with(&physical_home) {
        return Err(outside());
    }
    // Orbit will create its root itself. Do not hand it a final symlink, even
    // one that leads to a directory inside the home.
    if matches!(
        host.tree().entry(&root)?,
        constellation_store::tree::Entry::Link { .. }
    ) {
        return Err(Error::OrbitRootLinked {
            root: root.clone(),
            scope: home.to_path_buf(),
        });
    }
    Ok(Some(root))
}

/// The registry a scoped run gives Orbit, as spelled and unchecked: an
/// `ORBIT_ROOT` the run was given, else `<home>/orbit`. Lexical spelling
/// only: trailing separators and `.` are dropped so the link check sees the
/// same name for every spelling of one directory. For a command shown to
/// the user; a call to Orbit uses [`orbit_root`], which refuses a root that
/// leaves the scope.
pub(crate) fn scoped_root(host: &Host) -> PathBuf {
    let machine = host.machine();
    machine
        .set_dir(&ORBIT_ROOT)
        .map_or_else(|| machine.home().join("orbit"), Path::to_path_buf)
        .components()
        .collect()
}

/// Resolve the existing ancestor and retain missing suffixes; refuse dangling links.
fn physical_path(host: &Host, path: &Path) -> Result<Option<PathBuf>, Error> {
    let mut probe = path;
    loop {
        if let Some(resolved) = host.tree().canonical(probe)? {
            let suffix = path
                .strip_prefix(probe)
                .map_err(|_| Error::OrbitOutsideScope {
                    root: path.to_path_buf(),
                    scope: host.machine().home().to_path_buf(),
                })?;
            return Ok(Some(resolved.join(suffix)));
        }
        if !matches!(
            host.tree().entry(probe)?,
            constellation_store::tree::Entry::Missing
        ) {
            return Ok(None);
        }
        let Some(parent) = probe.parent() else {
            return Ok(None);
        };
        probe = parent;
    }
}

/// Run `call`, refusing a non-zero exit with Orbit's first line of error.
fn run(host: &Host, call: &Call) -> Result<Reply, Error> {
    let reply = host.runner().run(call)?;
    if reply.success() {
        Ok(reply)
    } else {
        Err(Error::OrbitFailed {
            command: call.display(),
            detail: stdout_error(&reply).unwrap_or_else(|| match reply.first_error_line() {
                "" => format!("it exited {}", exit(reply.code)),
                line => line.to_owned(),
            }),
        })
    }
}

/// The message from an Orbit JSON error response, when present.
fn stdout_error(reply: &Reply) -> Option<String> {
    serde_json::from_slice::<serde_json::Value>(&reply.stdout)
        .ok()?
        .get("error")?
        .as_str()
        .map(str::to_owned)
}

fn exit(code: Option<i32>) -> String {
    code.map_or_else(|| String::from("on a signal"), |code| code.to_string())
}
