//! Runs another program to its end under a deadline; imports error.
//!
//! [`Programs`] runs one [`Call`] through the kit's `cw_supervise`: the
//! child starts with an environment cleared down to `PATH` (and, for a
//! call that fetches, the proxy and certificate variables), its stdout is
//! capped, and it is stopped at its deadline with its process group. It is
//! the one module of the workspace that starts a process.

use cw_supervise::{Cap, End, Run};
use std::ffi::{OsStr, OsString};
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

use crate::error::Error;

/// The variables every child gets, when the invocation has them.
const ALWAYS: &[&str] = &["PATH"];

/// The variables a fetching child gets besides [`ALWAYS`]: proxies and
/// certificate locations, which `curl` and `git` read.
const NETWORK: &[&str] = &[
    "http_proxy",
    "https_proxy",
    "HTTPS_PROXY",
    "all_proxy",
    "ALL_PROXY",
    "no_proxy",
    "NO_PROXY",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "CURL_CA_BUNDLE",
];

/// How much of a child's stderr is kept, for an error message.
const STDERR_CAP: usize = 16 * 1024;

/// Runs other programs with the invocation's variables, filtered per call.
#[derive(Clone, Debug, Default)]
pub struct Programs {
    vars: Vec<(OsString, OsString)>,
}

impl Programs {
    /// A runner whose children may see `vars`: the invocation's environment,
    /// which each call filters further. Pass every variable the invocation
    /// has; nothing outside the allow lists reaches a child.
    pub fn new<I>(vars: I) -> Self
    where
        I: IntoIterator<Item = (OsString, OsString)>,
    {
        Self {
            vars: vars.into_iter().collect(),
        }
    }

    /// The names a call's child may see: [`ALWAYS`], and for a fetching call
    /// [`NETWORK`] too. For the core, which reads exactly these.
    pub fn allowed_names() -> impl Iterator<Item = &'static str> {
        ALWAYS.iter().chain(NETWORK).copied()
    }

    /// Run `call` to its end. A non-zero exit is an answer, not an error:
    /// the caller reads [`Reply::code`].
    ///
    /// # Errors
    ///
    /// `program_missing`, `program_start_failed`, `program_timed_out`,
    /// `program_output_too_large`, `interrupted`, `platform_unsupported`.
    pub fn run(&self, call: &Call) -> Result<Reply, cw_base::Error> {
        let mut command = Command::new(&call.program);
        command.args(&call.args);
        let mut allowed: Vec<&str> = ALWAYS.to_vec();
        if call.network {
            allowed.extend(NETWORK);
        }
        if let Some(dir) = &call.dir {
            command.current_dir(dir);
        }
        cw_supervise::env::Allow::names(allowed)
            .apply_from(&mut command, self.vars.iter().cloned());
        command.envs(call.vars.iter().map(|(name, value)| (name, value)));
        let outcome = Run::new(command, call.deadline)
            .stdout(Cap::kill(call.stdout_limit))
            .stderr(Cap::truncate(STDERR_CAP))
            .run()
            .map_err(|err| start_error(&call.program, err))?;
        let program = call.program.clone();
        match outcome.end {
            End::Exited(status) => Ok(Reply {
                code: status.code(),
                stdout: outcome.stdout.bytes,
                stderr: String::from_utf8_lossy(&outcome.stderr.bytes).into_owned(),
            }),
            End::TimedOut => Err(Error::TimedOut {
                program,
                deadline: call.deadline,
            }
            .into()),
            End::OutputLimit => Err(Error::OutputLimit {
                program,
                limit: call.stdout_limit,
            }
            .into()),
            End::Interrupted(signal) => Err(Error::Interrupted {
                program,
                signal: signal.name(),
            }
            .into()),
        }
    }
}

/// One run of a program: what to run, with which arguments, for how long,
/// and how much output to accept.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub struct Call {
    /// A name looked up on the allowed `PATH`, or a path.
    pub program: OsString,
    /// The arguments, passed as they are: no shell sees them.
    pub args: Vec<OsString>,
    /// When the child is stopped.
    pub deadline: Duration,
    /// The most stdout bytes accepted; past it the child is stopped.
    pub stdout_limit: usize,
    /// Whether the child fetches over the network, and so gets the proxy
    /// and certificate variables.
    pub network: bool,
    /// Variables the caller sets for this child on top of the allowed ones,
    /// such as the home directory a tool reads its own state from.
    pub vars: Vec<(OsString, OsString)>,
    /// The directory the child starts in; the invocation's when `None`.
    pub dir: Option<PathBuf>,
}

impl Call {
    /// A run of `program` with no arguments, a 1 MiB stdout limit, and no
    /// network variables.
    pub fn new(program: impl Into<OsString>, deadline: Duration) -> Self {
        Self {
            program: program.into(),
            args: Vec::new(),
            deadline,
            stdout_limit: 1 << 20,
            network: false,
            vars: Vec::new(),
            dir: None,
        }
    }

    /// The command line, for a message: the program and its arguments.
    #[must_use]
    pub fn display(&self) -> String {
        std::iter::once(&self.program)
            .chain(&self.args)
            .map(|part| part.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Start the child in `dir`.
    pub fn in_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.dir = Some(dir.into());
        self
    }

    /// Append one argument.
    pub fn arg(mut self, arg: impl AsRef<OsStr>) -> Self {
        self.args.push(arg.as_ref().to_os_string());
        self
    }

    /// Accept up to `bytes` of stdout.
    pub fn stdout_limit(mut self, bytes: usize) -> Self {
        self.stdout_limit = bytes;
        self
    }

    /// Set the variable `name` to `value` for the child.
    pub fn env(mut self, name: impl Into<OsString>, value: impl Into<OsString>) -> Self {
        self.vars.push((name.into(), value.into()));
        self
    }

    /// Give the child the proxy and certificate variables.
    pub fn network(mut self) -> Self {
        self.network = true;
        self
    }
}

/// How a child ended, with what it wrote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reply {
    /// The exit code; `None` when a signal ended it.
    pub code: Option<i32>,
    /// Everything it wrote to stdout.
    pub stdout: Vec<u8>,
    /// The start of what it wrote to stderr, as text.
    pub stderr: String,
}

impl Reply {
    /// Whether it exited 0.
    #[must_use]
    pub fn success(&self) -> bool {
        self.code == Some(0)
    }

    /// The first non-empty, non-tracing line of stderr, trimmed, for a message.
    #[must_use]
    pub fn first_error_line(&self) -> &str {
        self.stderr
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty() && !is_tracing_line(line))
            .unwrap_or("")
    }
}

/// Whether `line` starts with a tracing level, optionally preceded by a timestamp.
fn is_tracing_line(line: &str) -> bool {
    let mut words = line.split_whitespace();
    let Some(first) = words.next() else {
        return false;
    };
    if is_tracing_level(first) {
        return true;
    }
    let Some(level) = words.next() else {
        return false;
    };
    time::OffsetDateTime::parse(first, &time::format_description::well_known::Rfc3339).is_ok()
        && is_tracing_level(level)
}

/// Whether `word` is one of the levels printed by tracing.
fn is_tracing_level(word: &str) -> bool {
    matches!(word, "TRACE" | "DEBUG" | "INFO" | "WARN" | "ERROR")
}

/// The crate's error for a child that did not start.
fn start_error(program: &OsStr, err: cw_supervise::Error) -> cw_base::Error {
    match err {
        cw_supervise::Error::Spawn { source, .. }
            if source.kind() == std::io::ErrorKind::NotFound =>
        {
            Error::Missing {
                program: program.to_os_string(),
            }
            .into()
        }
        cw_supervise::Error::Spawn { source, .. } => Error::Spawn {
            program: program.to_os_string(),
            source,
        }
        .into(),
        cw_supervise::Error::Unsupported => Error::Unsupported.into(),
    }
}
