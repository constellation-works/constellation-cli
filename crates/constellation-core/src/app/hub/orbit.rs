//! The Orbit binding: which Orbit workspace sits at a path, found by
//! asking Orbit (`orbit workspace list --json`), and `orbit workspace init`
//! when it has none. Orbit's is the only tool command the CLI runs in a
//! workspace; its id is kept only in the registry.

use constellation_store::contract::OrbitWorkspace;
use constellation_system::Call;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::Error;
use crate::app::tool::{self, ToolState};
use crate::host::Host;
use crate::next::shell_quote;

/// How long an Orbit command may take.
const DEADLINE: Duration = Duration::from_secs(30);

/// The most bytes Orbit's workspace list may print.
const LIST_LIMIT: usize = 4 * 1024 * 1024;

/// Orbit as one command found it.
#[derive(Clone, Debug)]
pub(super) struct Orbit {
    /// The program that runs, when one does.
    pub(super) program: Option<PathBuf>,
    /// How far it is set up.
    pub(super) state: ToolState,
    root: Option<PathBuf>,
    /// The registry a scoped run selects; `None` when Orbit's own default
    /// applies and a bare `orbit` command reaches it.
    scope: Option<PathBuf>,
}

impl Orbit {
    /// Orbit on this machine.
    pub(super) fn find(host: &Host) -> Result<Self, cw_base::Error> {
        let snapshot = host.store().read()?;
        Self::find_in(host, &snapshot)
    }

    pub(super) fn find_in(
        host: &Host,
        snapshot: &constellation_store::Snapshot,
    ) -> Result<Self, cw_base::Error> {
        let root = crate::app::plugin::orbit::orbit_root(host).map_err(cw_base::Error::from)?;
        let status =
            tool::orbit_status_in(host, snapshot, root.as_deref()).map_err(cw_base::Error::from)?;
        let scope = host.machine().scoped().then(|| root.clone()).flatten();
        Ok(Self {
            program: (status.state != ToolState::Absent)
                .then_some(status.path)
                .flatten(),
            state: status.state,
            root,
            scope,
        })
    }

    /// Refuse when Orbit cannot be used: not installed, or never set up.
    pub(super) fn require(&self, role: &'static str) -> Result<&Path, Error> {
        match (&self.program, self.state) {
            (Some(program), ToolState::Ready) => Ok(program),
            (Some(_), ToolState::Installed) => Err(Error::OrbitNotReady {
                role,
                init: self
                    .command("init --non-interactive --machine-name <name> --task-prefix <ABC>"),
            }),
            (None, _) | (Some(_), ToolState::Absent) => Err(Error::OrbitAbsent { role }),
        }
    }

    /// `orbit <args>` as the user would type it to reach the registry this
    /// run binds in: with `--root <dir>`, shell-quoted, when the run is
    /// scoped (`--root` or `CONSTELLATION_ROOT`), so the remedy never lands
    /// on the user's own `~/.orbit`.
    pub(super) fn command(&self, args: &str) -> String {
        scoped_command(self.scope.as_deref(), args)
    }

    /// Every workspace Orbit knows; `Err` with a reason when it cannot say.
    pub(super) fn list(&self, host: &Host) -> Result<Vec<OrbitWorkspace>, Error> {
        let Some(program) = &self.program else {
            return Err(Error::OrbitAbsent { role: "workspace" });
        };
        let call = Call::new(program.as_os_str(), DEADLINE)
            .arg("workspace")
            .arg("list")
            .arg("--json")
            .stdout_limit(LIST_LIMIT);
        let call = tool::orbit_env(host, call, self.root.as_deref());
        let reply = host.runner().run(&call)?;
        if !reply.success() {
            return Err(Error::OrbitFailed {
                action: String::from("orbit workspace list --json"),
                detail: reply.first_error_line().to_owned(),
            });
        }
        Ok(constellation_store::orbit::parse_workspace_list(
            &reply.stdout,
        )?)
    }

    /// `orbit workspace init --name <name> --base-branch <branch>` in `dir`.
    pub(super) fn init(
        &self,
        host: &Host,
        dir: &Path,
        name: &str,
        branch: &str,
    ) -> Result<(), Error> {
        let program = self.require("workspace")?;
        let call = Call::new(program.as_os_str(), DEADLINE)
            .arg("workspace")
            .arg("init")
            .arg("--name")
            .arg(name)
            .arg("--base-branch")
            .arg(branch)
            .in_dir(dir);
        let call = tool::orbit_env(host, call, self.root.as_deref());
        let reply = host.runner().run(&call)?;
        if reply.success() {
            Ok(())
        } else {
            let mut detail = reply.first_error_line().to_owned();
            if detail.is_empty() {
                detail = format!("exited {}", reply.code.unwrap_or(-1));
            }
            Err(Error::OrbitFailed {
                action: self.command(&format!(
                    "workspace init --name {} --base-branch {}",
                    shell_quote(name),
                    shell_quote(branch)
                )),
                detail,
            })
        }
    }
}

/// `orbit <args>` for the registry this run selects, as `Orbit::command`
/// spells it, for a step that holds no `Orbit` (the `Host` suffices).
pub(super) fn command(host: &Host, args: &str) -> String {
    let scope = host
        .machine()
        .scoped()
        .then(|| crate::app::plugin::orbit::scoped_root(host));
    scoped_command(scope.as_deref(), args)
}

/// `orbit <args>`, naming `scope` as Orbit's `--root` when there is one.
pub(super) fn scoped_command(scope: Option<&Path>, args: &str) -> String {
    match scope {
        Some(root) => format!(
            "orbit --root {} {args}",
            shell_quote(&root.display().to_string())
        ),
        None => format!("orbit {args}"),
    }
}

/// The Orbit workspace at `path` among `known`, comparing real paths.
pub(super) fn at_path<'a>(
    host: &Host,
    known: &'a [OrbitWorkspace],
    path: &Path,
) -> Result<Option<&'a OrbitWorkspace>, cw_base::Error> {
    let here = host
        .tree()
        .canonical(path)?
        .unwrap_or_else(|| path.to_path_buf());
    for found in known {
        let Some(root) = &found.repo_root else {
            continue;
        };
        let root = Path::new(root);
        let real = host
            .tree()
            .canonical(root)?
            .unwrap_or_else(|| root.to_path_buf());
        if real == here {
            return Ok(Some(found));
        }
    }
    Ok(None)
}
