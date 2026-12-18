//! Holds the application name, registry, machine and ports; imports next and port.
//!
//! [`Host`] is the runtime's state: the registry ([`Store`]), the facts of
//! this machine and invocation ([`Machine`]) and the ports ([`Ports`]). A
//! real invocation builds it in `composition` from the captured
//! environment; a test builds it with fakes (`crate::fake`).

use constellation_store::Store;
use constellation_store::contract::WorkspaceId;
use constellation_system::{Git, Programs};
use cw_app::{Env, EnvVar};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use time::OffsetDateTime;

use crate::next::shell_quote;
use crate::port::{
    Entropy, FileTree, LocalEntropy, LocalRepository, LocalRunner, LocalTree, LocalVerifier,
    Repository, Runner, Verifier,
};

/// The application name used to resolve configuration and paths.
pub const APP: &str = "constellation";

/// `PATH`: where tools are looked up, and the search path every program the
/// CLI runs gets.
pub const PATH: EnvVar = EnvVar::global(
    "PATH",
    "Where tools are looked up; every program the CLI runs gets it.",
);

/// `PWD`: the directory the command started in, which relative paths are
/// read against. `capture_env` sets it from the process itself.
pub const PWD: EnvVar = EnvVar::global(
    "PWD",
    "The directory relative paths are read against; set from the process at start.",
);

/// `ORBIT_ROOT`: Orbit's home directory, else `~/.orbit`.
pub const ORBIT_ROOT: EnvVar = EnvVar::global(
    "ORBIT_ROOT",
    "Orbit's home directory, read to tell whether Orbit is set up.",
)
.with_default("~/.orbit");

/// `CANON_ROOT`: Canon's home directory, else `~/.canon`.
pub const CANON_ROOT: EnvVar = EnvVar::global(
    "CANON_ROOT",
    "Canon's home directory, read to tell whether Canon is set up.",
)
.with_default("~/.canon");

/// `SCRIBE_ROOT`: Scribe's home directory, else `~/.scribe`.
pub const SCRIBE_ROOT: EnvVar = EnvVar::global(
    "SCRIBE_ROOT",
    "Scribe's home directory, read to tell whether Scribe is set up.",
)
.with_default("~/.scribe");

/// `FORMATION_HOME`: Formation's home directory, else `~/.formation`.
pub const FORMATION_HOME: EnvVar = EnvVar::global(
    "FORMATION_HOME",
    "Formation's home directory, read to tell whether Formation is set up.",
)
.with_default("~/.formation");

/// `CLAUDE_CONFIG_DIR`: Claude Code's folder, else `~/.claude`.
pub const CLAUDE_CONFIG_DIR: EnvVar = EnvVar::global(
    "CLAUDE_CONFIG_DIR",
    "Claude Code's folder; init links the guide skill into its skills/.",
)
.with_default("~/.claude");

/// `CODEX_HOME`: Codex's folder, else `~/.codex`.
pub const CODEX_HOME: EnvVar = EnvVar::global(
    "CODEX_HOME",
    "Codex's folder; when it exists, init links the guide into ~/.agents/skills/.",
)
.with_default("~/.codex");

/// The variables the core reads besides the kit's, in the order the usage
/// table lists them.
pub const MACHINE_VARS: &[EnvVar] = &[
    PATH,
    PWD,
    ORBIT_ROOT,
    CANON_ROOT,
    SCRIBE_ROOT,
    FORMATION_HOME,
    CLAUDE_CONFIG_DIR,
    CODEX_HOME,
];

/// The variables a clone sees besides `PATH` and the proxies: what Git
/// needs to reach a remote as the user.
const GIT_VARS: &[&str] = &["HOME", "USER", "SSH_AUTH_SOCK", "GIT_SSH_COMMAND"];

#[cfg(feature = "test-support")]
type CatalogWriteAction = Box<dyn FnOnce(&Store) + Send>;

#[cfg(feature = "test-support")]
#[derive(Default)]
struct CatalogWriteHook(std::sync::Mutex<Option<CatalogWriteAction>>);

#[cfg(feature = "test-support")]
impl std::fmt::Debug for CatalogWriteHook {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("CatalogWriteHook")
    }
}

/// What every command runs against.
#[derive(Debug)]
pub struct Host {
    store: Store,
    machine: Machine,
    ports: Ports,
    #[cfg(feature = "test-support")]
    fault: std::sync::Mutex<Option<&'static str>>,
    #[cfg(feature = "test-support")]
    before_catalog_write: CatalogWriteHook,
    #[cfg(feature = "test-support")]
    before_plugin_record: CatalogWriteHook,
    #[cfg(feature = "test-support")]
    before_catalog_fetch: CatalogWriteHook,
    #[cfg(feature = "test-support")]
    before_catalog_cleanup: CatalogWriteHook,
    #[cfg(feature = "test-support")]
    before_setup_reserve: CatalogWriteHook,
    #[cfg(feature = "test-support")]
    before_setup_ready: CatalogWriteHook,
}

impl Host {
    /// The state over `store`, for `machine`, through `ports`.
    #[must_use]
    pub fn new(store: Store, machine: Machine, ports: Ports) -> Self {
        Self {
            store,
            machine,
            ports,
            #[cfg(feature = "test-support")]
            fault: std::sync::Mutex::default(),
            #[cfg(feature = "test-support")]
            before_catalog_write: CatalogWriteHook::default(),
            #[cfg(feature = "test-support")]
            before_plugin_record: CatalogWriteHook::default(),
            #[cfg(feature = "test-support")]
            before_catalog_fetch: CatalogWriteHook::default(),
            #[cfg(feature = "test-support")]
            before_catalog_cleanup: CatalogWriteHook::default(),
            #[cfg(feature = "test-support")]
            before_setup_reserve: CatalogWriteHook::default(),
            #[cfg(feature = "test-support")]
            before_setup_ready: CatalogWriteHook::default(),
        }
    }

    /// Inject one interruption into this test host, leaving other runs alone.
    #[cfg(feature = "test-support")]
    pub fn interrupt_once(&self, step: &'static str) {
        *self
            .fault
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(step);
    }

    #[cfg(feature = "test-support")]
    pub(crate) fn checkpoint(&self, step: &'static str) -> Result<(), cw_base::Error> {
        let mut fault = self
            .fault
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if *fault == Some(step) {
            *fault = None;
            return Err(cw_base::Error::new(
                cw_base::Kind::Refused,
                "interrupted_step",
                std::io::Error::other(step),
            ));
        }
        Ok(())
    }

    /// Run a test action immediately before the next catalog write.
    #[cfg(feature = "test-support")]
    pub fn before_catalog_write(&self, action: impl FnOnce(&Store) + Send + 'static) {
        *self
            .before_catalog_write
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Box::new(action));
    }

    #[cfg(feature = "test-support")]
    pub(crate) fn catalog_write_checkpoint(&self) {
        let action = self
            .before_catalog_write
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(action) = action {
            action(&self.store);
        }
    }

    /// Run a test action after Orbit accepts a plugin and before its record.
    #[cfg(feature = "test-support")]
    pub fn before_plugin_record(&self, action: impl FnOnce(&Store) + Send + 'static) {
        *self
            .before_plugin_record
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Box::new(action));
    }

    #[cfg(feature = "test-support")]
    pub(crate) fn plugin_record_checkpoint(&self) {
        let action = self
            .before_plugin_record
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(action) = action {
            action(&self.store);
        }
    }

    /// Run a test action once a catalog fetch owns the catalog's object
    /// store, before it fetches.
    #[cfg(feature = "test-support")]
    pub fn before_catalog_fetch(&self, action: impl FnOnce(&Store) + Send + 'static) {
        set_hook(&self.before_catalog_fetch, action);
    }

    #[cfg(feature = "test-support")]
    pub(crate) fn catalog_fetch_checkpoint(&self) {
        run_hook(&self.before_catalog_fetch, &self.store);
    }

    /// Run a test action after a catalog removal commits, before it deletes
    /// the catalog's object store.
    #[cfg(feature = "test-support")]
    pub fn before_catalog_cleanup(&self, action: impl FnOnce(&Store) + Send + 'static) {
        set_hook(&self.before_catalog_cleanup, action);
    }

    #[cfg(feature = "test-support")]
    pub(crate) fn catalog_cleanup_checkpoint(&self) {
        run_hook(&self.before_catalog_cleanup, &self.store);
    }

    /// Run a test action once setup's check has read the registry, before
    /// its reservation.
    #[cfg(feature = "test-support")]
    pub fn before_setup_reserve(&self, action: impl FnOnce(&Store) + Send + 'static) {
        set_hook(&self.before_setup_reserve, action);
    }

    #[cfg(feature = "test-support")]
    pub(crate) fn setup_reserve_checkpoint(&self) {
        run_hook(&self.before_setup_reserve, &self.store);
    }

    /// Run a test action after setup reads the binding, before finalization.
    #[cfg(feature = "test-support")]
    pub fn before_setup_ready(&self, action: impl FnOnce(&Store) + Send + 'static) {
        set_hook(&self.before_setup_ready, action);
    }

    #[cfg(feature = "test-support")]
    pub(crate) fn setup_ready_checkpoint(&self) {
        run_hook(&self.before_setup_ready, &self.store);
    }

    /// The registry.
    #[must_use]
    pub fn store(&self) -> &Store {
        &self.store
    }

    /// This machine and invocation.
    #[must_use]
    pub fn machine(&self) -> &Machine {
        &self.machine
    }

    /// The files beside the registry.
    #[must_use]
    pub fn tree(&self) -> &dyn FileTree {
        self.ports.tree.as_ref()
    }

    /// Other programs.
    #[must_use]
    pub fn runner(&self) -> &dyn Runner {
        self.ports.runner.as_ref()
    }

    /// The release signature check.
    #[must_use]
    pub fn verifier(&self) -> &dyn Verifier {
        self.ports.verifier.as_ref()
    }

    /// Git.
    #[must_use]
    pub fn repository(&self) -> &dyn Repository {
        self.ports.repository.as_ref()
    }

    /// A new workspace id for the time `now`: `cws_` and a ULID of its
    /// milliseconds and 80 random bits.
    ///
    /// # Errors
    ///
    /// `entropy_unavailable`.
    pub fn mint_id(&self, now: OffsetDateTime) -> Result<WorkspaceId, cw_base::Error> {
        let millis = u64::try_from(now.unix_timestamp_nanos() / 1_000_000).unwrap_or(0);
        let random = self.ports.entropy.random_80()?;
        WorkspaceId::from_parts(millis, random)
            .map_err(|err| cw_base::Error::new(cw_base::Kind::Internal, "clock_out_of_range", err))
    }
}

/// The ports a [`Host`] reaches the machine through.
#[derive(Clone, Debug)]
pub struct Ports {
    /// The files beside the registry.
    pub tree: Arc<dyn FileTree>,
    /// Other programs.
    pub runner: Arc<dyn Runner>,
    /// The release signature check.
    pub verifier: Arc<dyn Verifier>,
    /// Random bits.
    pub entropy: Arc<dyn Entropy>,
    /// Git.
    pub repository: Arc<dyn Repository>,
}

impl Ports {
    /// The real machine, with the variables of `env` each port allows.
    #[must_use]
    pub fn local(env: &Env) -> Self {
        let pick = |names: &mut dyn Iterator<Item = &str>| -> Vec<(OsString, OsString)> {
            names
                .filter_map(|name| {
                    env.var(name)
                        .map(|value| (name.into(), value.to_os_string()))
                })
                .collect()
        };
        let program_vars = pick(&mut Programs::allowed_names());
        let git_vars = pick(&mut Programs::allowed_names().chain(GIT_VARS.iter().copied()));
        let search_path = env.var(PATH.name_for(APP).as_str()).map(ToOwned::to_owned);
        Self {
            tree: Arc::new(LocalTree),
            runner: Arc::new(LocalRunner(Programs::new(program_vars))),
            verifier: Arc::new(LocalVerifier),
            entropy: Arc::new(LocalEntropy),
            repository: Arc::new(LocalRepository(Git::new(search_path, git_vars))),
        }
    }
}

/// The facts of this machine and invocation the apps decide with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Machine {
    home: PathBuf,
    root_flag: Option<PathBuf>,
    scoped: bool,
    user_home: Option<PathBuf>,
    search_path: Vec<PathBuf>,
    target: Option<&'static str>,
    dirs: BTreeMap<String, PathBuf>,
    cwd: Option<PathBuf>,
}

impl Machine {
    /// The machine as `env` describes it, for the home directory `home`.
    /// `root_flag` is the `--root` the surface was given; a run is scoped
    /// when it or `CONSTELLATION_ROOT` named the home (STD-01 R28).
    #[must_use]
    pub fn from_env(env: &Env, home: &Path, root_flag: Option<&Path>) -> Self {
        let scoped = root_flag.is_some() || env.app(APP).root().is_some();
        let search_path = env
            .var(PATH.name_for(APP).as_str())
            .map(|value| {
                std::env::split_paths(value)
                    .filter(|dir| dir.is_absolute())
                    .collect()
            })
            .unwrap_or_default();
        let dirs = [
            ORBIT_ROOT,
            CANON_ROOT,
            SCRIBE_ROOT,
            FORMATION_HOME,
            CLAUDE_CONFIG_DIR,
            CODEX_HOME,
        ]
        .iter()
        .filter_map(|var| {
            let value = env.var(var.name_for(APP).as_str())?;
            let path = PathBuf::from(value);
            path.is_absolute().then_some((var_key(var), path))
        })
        .collect();
        let cwd = env
            .var(PWD.name_for(APP).as_str())
            .map(PathBuf::from)
            .filter(|dir| dir.is_absolute());
        Self {
            home: home.to_path_buf(),
            root_flag: root_flag.map(Path::to_path_buf),
            scoped,
            user_home: env.home().map(Path::to_path_buf),
            search_path,
            target: native_target(),
            dirs,
            cwd,
        }
    }

    /// A machine for a test: no variables but these.
    #[must_use]
    pub fn new(home: &Path, user_home: Option<&Path>, search_path: Vec<PathBuf>) -> Self {
        Self {
            home: home.to_path_buf(),
            root_flag: None,
            scoped: false,
            user_home: user_home.map(Path::to_path_buf),
            search_path,
            target: native_target(),
            dirs: BTreeMap::new(),
            cwd: None,
        }
    }

    /// The same machine, started in `dir`.
    #[must_use]
    pub fn with_cwd(mut self, dir: &Path) -> Self {
        self.cwd = Some(dir.to_path_buf());
        self
    }

    /// The same machine with `var` set to `dir`.
    #[must_use]
    pub fn with_dir(mut self, var: &EnvVar, dir: &Path) -> Self {
        self.dirs.insert(var_key(var), dir.to_path_buf());
        self
    }

    /// The same machine, scoped as `--root <home>` makes it.
    #[must_use]
    pub fn with_root_flag(mut self) -> Self {
        self.root_flag = Some(self.home.clone());
        self.scoped = true;
        self
    }

    /// The same machine with another release target, or none.
    #[must_use]
    pub fn with_target(mut self, target: Option<&'static str>) -> Self {
        self.target = target;
        self
    }

    /// The directory the command started in, when known.
    #[must_use]
    pub fn cwd(&self) -> Option<&Path> {
        self.cwd.as_deref()
    }

    /// `<home>/templates`: registered template snapshots.
    #[must_use]
    pub fn templates_dir(&self) -> PathBuf {
        self.home.join("templates")
    }

    /// `<home>/staging`: sources being read before they are kept.
    #[must_use]
    pub fn staging_dir(&self) -> PathBuf {
        self.home.join("staging")
    }

    /// The CLI's home directory.
    #[must_use]
    pub fn home(&self) -> &Path {
        &self.home
    }

    /// `<home>/bin`: one link per managed tool.
    #[must_use]
    pub fn bin_dir(&self) -> PathBuf {
        self.home.join("bin")
    }

    /// `<home>/tools`: managed binaries, one directory per tool and version.
    #[must_use]
    pub fn tools_dir(&self) -> PathBuf {
        self.home.join("tools")
    }

    /// `<home>/completions`: shell completion scripts for this CLI and managed
    /// tools.
    #[must_use]
    pub fn completions_dir(&self) -> PathBuf {
        self.home.join("completions")
    }

    /// Whether `--root` or `CONSTELLATION_ROOT` named the home: such a run
    /// writes nothing outside it (STD-01 R28).
    #[must_use]
    pub fn scoped(&self) -> bool {
        self.scoped
    }

    /// The user's home directory, `HOME`.
    #[must_use]
    pub fn user_home(&self) -> Option<&Path> {
        self.user_home.as_deref()
    }

    /// `PATH`, its absolute directories in order.
    #[must_use]
    pub fn search_path(&self) -> &[PathBuf] {
        &self.search_path
    }

    /// The release target this program runs on, such as
    /// `aarch64-apple-darwin`, or `None` on a platform no tool ships for.
    #[must_use]
    pub fn target(&self) -> Option<&'static str> {
        self.target
    }

    /// The directory `var` names, else its default under the user's home.
    #[must_use]
    pub fn dir(&self, var: &EnvVar) -> Option<PathBuf> {
        if let Some(dir) = self.dirs.get(&var_key(var)) {
            return Some(dir.clone());
        }
        let default = var.default()?.strip_prefix("~/")?;
        Some(self.user_home.as_ref()?.join(default))
    }

    /// The directory `var` was explicitly set to, with no default.
    #[must_use]
    pub fn set_dir(&self, var: &EnvVar) -> Option<&Path> {
        self.dirs.get(&var_key(var)).map(PathBuf::as_path)
    }

    /// `constellation <args>` as the user would type it in this invocation:
    /// with `--root <dir>` when the flag named the home. The directory is
    /// shell-quoted, so a path with spaces or quotes stays one argument.
    #[must_use]
    pub fn command(&self, args: &str) -> String {
        match &self.root_flag {
            Some(root) => format!(
                "constellation {args} --root {}",
                shell_quote(&root.display().to_string())
            ),
            None => format!("constellation {args}"),
        }
    }
}

/// The key a variable's directory is kept under: its name.
fn var_key(var: &EnvVar) -> String {
    var.name_for(APP)
}

/// The release target of the running binary.
fn native_target() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => Some("aarch64-apple-darwin"),
        ("macos", "x86_64") => Some("x86_64-apple-darwin"),
        ("linux", "aarch64") => Some("aarch64-unknown-linux-gnu"),
        ("linux", "x86_64") => Some("x86_64-unknown-linux-gnu"),
        _ => None,
    }
}

/// Arm `hook` with `action`, replacing any action not yet run.
#[cfg(feature = "test-support")]
fn set_hook(hook: &CatalogWriteHook, action: impl FnOnce(&Store) + Send + 'static) {
    *hook
        .0
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Box::new(action));
}

/// Run and disarm `hook`'s action, if one is armed.
#[cfg(feature = "test-support")]
fn run_hook(hook: &CatalogWriteHook, store: &Store) {
    let action = hook
        .0
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take();
    if let Some(action) = action {
        action(store);
    }
}
