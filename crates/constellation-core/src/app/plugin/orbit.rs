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
    let status: ToolStatus = tool::status(host, Tool::Orbit).map_err(cw_base::Error::from)?;
    Ok(match (status.state, status.path, status.version) {
        (ToolState::Installed | ToolState::Ready, Some(program), Some(version)) => {
            Some(Orbit { program, version })
        }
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
/// its home, else `<home>/orbit`, and refuses one outside it.
fn orbit_root(host: &Host) -> Result<Option<PathBuf>, Error> {
    let machine = host.machine();
    if !machine.scoped() {
        return Ok(machine.dir(&ORBIT_ROOT));
    }
    let home = machine.home();
    match machine.set_dir(&ORBIT_ROOT) {
        Some(root)
            if root.starts_with(home)
                && !root
                    .components()
                    .any(|part| matches!(part, Component::ParentDir)) =>
        {
            Ok(Some(root.to_path_buf()))
        }
        Some(root) => Err(Error::OrbitOutsideScope {
            root: root.to_path_buf(),
            scope: home.to_path_buf(),
        }),
        None => Ok(Some(home.join("orbit"))),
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
            detail: match reply.first_error_line() {
                "" => format!("it exited {}", exit(reply.code)),
                line => line.to_owned(),
            },
        })
    }
}

fn exit(code: Option<i32>) -> String {
    code.map_or_else(|| String::from("on a signal"), |code| code.to_string())
}
