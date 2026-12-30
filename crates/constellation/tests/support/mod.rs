//! Shared fixture for the integration tests: the kit's private temp root
//! (`cw_testkit::TempRoot`) and the template's own parts on top of it, the
//! binary's name, the records the goldens are seeded with, and store files
//! written by hand.
//!
//! Every child runs through `TempRoot::command`: a cleared environment with
//! only `HOME`, `PATH`, `CONSTELLATION_ROOT` and `GIT_CEILING_DIRECTORIES`
//! pointing into the fixture, so no test can read or write the real home or
//! inherit the developer's `CONSTELLATION_*`, `NO_COLOR` or `TERM` (STD-03 R20).
#![expect(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "a test sets up fixture files and runs the built binary; production code may not"
)]
// Each integration-test binary compiles this module and uses a different
// subset of it.
#![allow(
    dead_code,
    reason = "each integration target uses a different subset of the fixture"
)]

pub(crate) mod catalog;
pub(crate) mod orbit_inventory;
pub(crate) mod release;
pub(crate) mod script;

use cw_testkit::TempRoot;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

/// Maximum time a test waits for a child or its pipe readers.
const CHILD_TIMEOUT: Duration = Duration::from_secs(120);

/// The binary under test, exactly as cargo built it (STD-01 R24).
pub const BIN: &str = env!("CARGO_BIN_EXE_constellation");

/// The binary's environment prefix: the kit points `CONSTELLATION_ROOT` at the
/// fixture's data root.
pub const PREFIX: &str = "CONSTELLATION";

/// The `--json` fields that hold a command, or a list of them, for the user.
const COMMAND_FIELDS: [&str; 8] = [
    "command",
    "fetch",
    "first_run",
    "follow_ups",
    "install",
    "next",
    "refresh_command",
    "validate",
];

/// Root and folder names that carry what a POSIX shell would expand or
/// split (STD-05 R28): a space, each quote, a command substitution, a
/// backquoted command, a backslash and a parameter. A substitution that
/// runs writes `PWNED` in the folder `Fixture::posix_sh` runs from.
pub const HOSTILE_NAMES: [&str; 6] = [
    "with space",
    "it's",
    "say \"hi\"",
    "sub$(touch PWNED)st",
    "tick`touch PWNED`k",
    "back\\slash$HOME",
];

/// The kit's temporary home and data root, deleted on drop.
pub struct Fixture {
    temp: TempRoot,
}

impl Fixture {
    pub fn new() -> Self {
        Self {
            temp: TempRoot::new(PREFIX).expect("create temp root"),
        }
    }

    /// The directory first on the child's `PATH`, for stand-in programs.
    pub fn bin(&self) -> PathBuf {
        self.temp.bin()
    }

    /// The data directory the binary is pointed at (not created).
    pub fn root(&self) -> PathBuf {
        self.temp.app_root()
    }

    pub fn home(&self) -> PathBuf {
        self.temp.home()
    }

    /// A path inside the fixture but outside both the home and the data
    /// root. Its folder exists, so a test can write the file directly.
    pub fn elsewhere(&self, name: &str) -> PathBuf {
        let path = self.temp.elsewhere(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("create the elsewhere folder");
        }
        path
    }

    /// `program` run in the fixture with the kit's isolated environment.
    pub fn command(&self, program: impl AsRef<std::ffi::OsStr>) -> Command {
        self.temp.command(program)
    }

    /// The binary with `args`, in the kit's isolated environment.
    pub fn cmd(&self, args: &[&str]) -> Command {
        let mut cmd = self.command(BIN);
        cmd.args(args);
        cmd
    }

    /// Run to completion and capture everything.
    pub fn run(&self, args: &[&str]) -> Output {
        self.cmd(args).output_with_deadline().expect("run binary")
    }

    /// Run and require exit 0.
    pub fn ok(&self, args: &[&str]) -> Output {
        let out = self.run(args);
        assert_eq!(
            out.status.code(),
            Some(0),
            "{args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        out
    }

    /// An existing, empty folder `name` in the fixture's `elsewhere` tree,
    /// owner-only at every level from the `elsewhere` tree down to it: the
    /// binary refuses a `--root` whose ancestor is group- or other-writable
    /// (STD-05 R8). Each level is set after it is made, so the umask cannot
    /// leave one of them group-writable.
    pub fn private_folder(&self, name: &str) -> PathBuf {
        let folder = self
            .elsewhere(&format!("{name}/.keep"))
            .parent()
            .expect("the folder")
            .to_path_buf();
        let tree = self.temp.path().join("elsewhere");
        make_private(&tree);
        let mut level = tree.clone();
        let relative = folder
            .strip_prefix(&tree)
            .expect("the folder is in the elsewhere tree");
        for part in relative.components() {
            level.push(part);
            make_private(&level);
        }
        folder
    }

    /// `script` run by `/bin/sh -c` from a folder of the fixture's own, with
    /// the kit's isolated environment. Its `PATH` is `bin` (where a test's
    /// stand-in programs go) followed by the system's program folders.
    pub fn posix_sh(&self, script: &str) -> Output {
        let dir = self
            .elsewhere("sh-cwd/.keep")
            .parent()
            .expect("the sh folder")
            .to_path_buf();
        self.command("/bin/sh")
            .current_dir(dir)
            .arg("-c")
            .arg(script)
            .output_with_deadline()
            .expect("run /bin/sh")
    }
}

/// A command whose output is collected with a deadline.
pub trait CommandDeadline {
    /// Run with an empty standard input: a child that reads it, such as `mcp`,
    /// ends instead of waiting on the terminal the tests run in. A test that
    /// writes to its child spawns it and hands it to a [`ChildGuard`].
    fn output_with_deadline(&mut self) -> std::io::Result<Output>;
}

impl CommandDeadline for Command {
    fn output_with_deadline(&mut self) -> std::io::Result<Output> {
        let child = self
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let output = ChildGuard::new(child).finish();
        if self.get_program() == BIN {
            assert_printed_commands_paste(&output.stdout);
            assert_printed_commands_paste(&output.stderr);
        }
        Ok(output)
    }
}

/// A spawned child that is killed and reaped if the test ends early.
pub struct ChildGuard(Option<Child>);

impl ChildGuard {
    pub fn new(child: Child) -> Self {
        Self(Some(child))
    }

    pub fn child(&mut self) -> &mut Child {
        self.0.as_mut().expect("child not yet finished")
    }

    /// Read one line without letting an unresponsive child hang the test.
    pub fn read_line(&mut self) -> String {
        let stdout = self.child().stdout.take().expect("piped stdout");
        let (send, recv) = std::sync::mpsc::sync_channel(1);
        std::thread::spawn(move || {
            let mut line = String::new();
            let result = BufReader::new(stdout).read_line(&mut line).map(|_| line);
            let _ = send.send(result);
        });
        recv.recv_timeout(CHILD_TIMEOUT)
            .expect("child output timed out")
            .expect("read child output")
    }

    /// Wait for the child and drain both pipes concurrently, with one deadline.
    pub fn finish(self) -> Output {
        self.finish_with_timeout(CHILD_TIMEOUT)
    }

    pub fn finish_with_timeout(mut self, timeout: Duration) -> Output {
        let child = self.child();
        drop(child.stdin.take());
        let (send, recv) = std::sync::mpsc::sync_channel(2);
        for (index, pipe) in [
            child
                .stdout
                .take()
                .map(|pipe| Box::new(pipe) as Box<dyn Read + Send>),
            child
                .stderr
                .take()
                .map(|pipe| Box::new(pipe) as Box<dyn Read + Send>),
        ]
        .into_iter()
        .enumerate()
        {
            let send = send.clone();
            std::thread::spawn(move || {
                let mut data = Vec::new();
                let result = match pipe {
                    Some(mut pipe) => pipe.read_to_end(&mut data).map(|_| data),
                    None => Ok(data),
                };
                let _ = send.send((index, result));
            });
        }
        drop(send);
        let deadline = Instant::now() + timeout;
        let status = loop {
            match child.try_wait().expect("poll child") {
                Some(status) => break status,
                None if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
                None => {
                    panic!("child timed out");
                }
            }
        };
        let mut streams = [Vec::new(), Vec::new()];
        for _ in 0..2 {
            let (index, result) = recv
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .expect("child pipe timed out");
            streams[index] = result.expect("read child pipe");
        }
        let [stdout, stderr] = streams;
        Output {
            status,
            stdout,
            stderr,
        }
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            reap(&mut child);
        }
    }
}

fn reap(child: &mut Child) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match child.try_wait() {
            Ok(Some(_)) | Err(_) => return,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            Ok(None) => return,
        }
    }
}

/// Whether `line` means something else to a shell that reads no comments, as
/// interactive zsh does by default: an unquoted word in it starts with `#`.
pub fn needs_a_shell_comment(line: &str) -> bool {
    let (mut single, mut double, mut escaped, mut starts) = (false, false, false, true);
    for ch in line.chars() {
        if escaped {
            escaped = false;
            starts = false;
            continue;
        }
        match ch {
            '\\' if !single => escaped = true,
            '\'' if !double => single = !single,
            '"' if !single => double = !double,
            '#' if starts => return true,
            _ => {}
        }
        starts = !single && !double && (ch.is_whitespace() || ";&|()".contains(ch));
    }
    false
}

/// Every run of the binary in a test is looked through: no command it prints
/// in a JSON document, as a next step or as advice in a failure, needs a
/// shell comment.
fn assert_printed_commands_paste(stream: &[u8]) {
    if let Ok(document) = serde_json::from_slice(stream) {
        for command in printed_commands(&document) {
            assert!(!needs_a_shell_comment(&command), "{command}");
        }
    }
}

/// The commands a JSON document holds: its command fields at any depth, and
/// what a failure's message or hint quotes in backticks. A step from a
/// template's own `next` is left out: it is the template author's line,
/// printed as written.
fn printed_commands(value: &serde_json::Value) -> Vec<String> {
    use serde_json::Value;

    match value {
        Value::Array(items) => items.iter().flat_map(printed_commands).collect(),
        Value::Object(fields) if is_template_step(fields) => Vec::new(),
        Value::Object(fields) => fields
            .iter()
            .flat_map(|(key, field)| field_commands(key, field))
            .collect(),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => Vec::new(),
    }
}

/// The commands the field `key` of a JSON document holds.
fn field_commands(key: &str, field: &serde_json::Value) -> Vec<String> {
    let holds_commands = COMMAND_FIELDS.contains(&key);
    if let Some(text) = field.as_str() {
        if key == "error" || key == "hint" {
            return text
                .split('`')
                .skip(1)
                .step_by(2)
                .map(str::to_owned)
                .collect();
        }
        return holds_commands
            .then(|| text.to_owned())
            .into_iter()
            .collect();
    }
    if holds_commands && let Some(items) = field.as_array() {
        return items
            .iter()
            .flat_map(|item| {
                item.as_str()
                    .map_or_else(|| printed_commands(item), |text| vec![text.to_owned()])
            })
            .collect();
    }
    printed_commands(field)
}

/// Whether a `next` entry is one a template declared, as its reason says.
fn is_template_step(fields: &serde_json::Map<String, serde_json::Value>) -> bool {
    fields
        .get("why")
        .and_then(serde_json::Value::as_str)
        .is_some_and(|why| why.contains("'s own setup, run in "))
}

/// Publish an executable without ever opening its inode for writing in the
/// multithreaded test process. The single-purpose `cp` child creates the inode;
/// an inherited writer to the input or an older destination cannot hold it busy.
/// The copy is owned by a [`ChildGuard`] and waited on for [`CHILD_TIMEOUT`], so
/// a stalled copy fails the test instead of blocking it (STD-03 R18, R22).
#[cfg(unix)]
pub fn write_executable(path: &Path, contents: impl AsRef<[u8]>) {
    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT: AtomicU64 = AtomicU64::new(0);
    let temp = TempRoot::new(PREFIX).expect("create executable input root");
    let input = temp.path().join("input");
    std::fs::write(&input, contents).expect("write executable input");
    let name = format!(
        ".constellation-executable-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let staged = path.parent().expect("executable has parent").join(name);
    let mut copy = ChildGuard::new(
        temp.command("cp")
            .arg(&input)
            .arg(&staged)
            .spawn()
            .expect("launch executable copy"),
    );
    let deadline = Instant::now() + CHILD_TIMEOUT;
    let status = loop {
        if let Some(status) = copy.child().try_wait().expect("poll executable copy") {
            break status;
        }
        assert!(
            Instant::now() < deadline,
            "executable copy did not finish within {CHILD_TIMEOUT:?}: {}",
            path.display()
        );
        std::thread::sleep(Duration::from_millis(10));
    };
    assert!(status.success(), "copy executable: {status}");
    std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o700))
        .expect("set executable mode");
    std::fs::rename(&staged, path).expect("publish executable");
}

pub fn text(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec()).expect("utf-8 output")
}

/// Make `path` owner-only (`0700` for a directory, `0600` for a file), as
/// the binary itself creates store state (STD-05 R8).
pub fn make_private(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = if path.is_dir() { 0o700 } else { 0o600 };
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
            .expect("set owner-only mode");
    }
    #[cfg(not(unix))]
    let _ = path;
}

/// Make `path` executable for its owner and readable by all (`0755`): a
/// stand-in program a test writes.
#[cfg(unix)]
pub fn make_executable(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
        .expect("make the stand-in executable");
}

/// Replace the database with bytes that are not one, and drop its
/// `-wal` and `-shm`, whose committed pages would otherwise still be read.
pub fn corrupt_store(root: &Path) {
    for sidecar in ["registry.db-wal", "registry.db-shm"] {
        match std::fs::remove_file(root.join(sidecar)) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => panic!("remove {sidecar}: {err}"),
        }
    }
    std::fs::write(root.join("registry.db"), b"not a database").expect("corrupt store");
}

/// Run raw SQL on the database under `root`, for state the binary
/// never writes (a bad record).
pub fn execute(root: &Path, sql: &str) {
    constellation_store::test_support::execute(&constellation_store::Store::open(root), sql)
        .expect("run test SQL");
}

/// Every entry directly in `root` with its bytes (empty for a directory)
/// and modification time: what an observation must leave as it found it
/// (STD-01 R31).
pub fn state_of(root: &Path) -> Vec<(String, Vec<u8>, std::time::SystemTime)> {
    let mut entries: Vec<_> = std::fs::read_dir(root)
        .expect("list the data directory")
        .map(|entry| {
            let entry = entry.expect("read a directory entry");
            let meta = entry.metadata().expect("read metadata");
            let bytes = if meta.is_file() {
                std::fs::read(entry.path()).expect("read a file")
            } else {
                Vec::new()
            };
            (
                entry.file_name().to_string_lossy().into_owned(),
                bytes,
                meta.modified().expect("read the modification time"),
            )
        })
        .collect();
    entries.sort();
    entries
}

/// Leave only the main database file in `root`, with every record in it, as
/// a copy of that one file would be: the log is folded in, then the
/// `-wal` and `-shm` are removed.
pub fn drop_sidecars(root: &Path) {
    constellation_store::test_support::checkpoint(&constellation_store::Store::open(root))
        .expect("checkpoint the store");
    for sidecar in ["registry.db-wal", "registry.db-shm"] {
        match std::fs::remove_file(root.join(sidecar)) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => panic!("remove {sidecar}: {err}"),
        }
    }
}

/// Initialize Orbit inside the same private root as the scoped CLI.
pub fn prepare_scoped_orbit(root: &Path) {
    let orbit = root.join("orbit");
    std::fs::create_dir_all(&orbit).expect("prepare scoped Orbit");
    make_private(root);
    make_private(&orbit);
    std::fs::write(orbit.join("config.toml"), "").expect("prepare scoped Orbit");
}
