//! Asking Orbit, the one tool a plugin can extend today: its version, the
//! plugins it holds, and the three commands that add, upgrade and remove
//! one. Never `--enable`, `--grant` or `--allow-build`: enabling a plugin
//! and granting what it may touch stay the user's act in Orbit.

use constellation_store::contract::{PluginName, Tool, Version};
use constellation_system::{Call, Reply};
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::Error;
use crate::app::tool::{self, ToolState, ToolStatus};
use crate::host::Host;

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
    Ok(tool::orbit_env(host, call, orbit_root(host)?.as_deref()))
}

/// Resolve the shared Orbit root while preserving the plugin error API.
pub(super) fn orbit_root(host: &Host) -> Result<Option<PathBuf>, Error> {
    tool::orbit_root(host).map_err(Error::from)
}

/// Prefer Orbit's structured error over a single diagnostic line.
fn run(host: &Host, call: &Call) -> Result<Reply, Error> {
    let reply = host.runner().run(call)?;
    if reply.success() {
        Ok(reply)
    } else {
        Err(Error::OrbitFailed {
            command: call.display(),
            detail: json_error(&reply.stdout)
                .or_else(|| stderr_error(&reply))
                .unwrap_or_else(|| match reply.first_error_line() {
                    "" => format!("it exited {}", exit(reply.code)),
                    line => line.to_owned(),
                }),
        })
    }
}

/// The message from an Orbit JSON error response, when present.
fn json_error(bytes: &[u8]) -> Option<String> {
    serde_json::from_slice::<serde_json::Value>(bytes)
        .ok()?
        .get("error")?
        .as_str()
        .map(str::to_owned)
}

/// Keep the whole JSON object after any leading tracing diagnostics.
fn stderr_error(reply: &Reply) -> Option<String> {
    let first = reply.first_error_line();
    if !first.starts_with('{') {
        return None;
    }
    let payload = reply
        .stderr
        .lines()
        .skip_while(|line| line.trim() != first)
        .collect::<Vec<_>>()
        .join("\n");
    json_error(payload.as_bytes())
}

fn exit(code: Option<i32>) -> String {
    code.map_or_else(|| String::from("on a signal"), |code| code.to_string())
}
