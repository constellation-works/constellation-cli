//! Captures the process environment once using the application name; imports host.
//!
//! The one read of the process environment (STD-02 R7: no read of the
//! environment lives in the CLI crate).
//!
//! [`capture_env`] takes the kit's snapshot once; `main` calls it and hands
//! the [`Env`] down, and everything after is a pure function of that value.
//! `clippy.toml` refuses every other read of the process, and this module is
//! its one exemption for the environment.
//!
//! The current directory is part of that snapshot: it is captured as
//! `PWD` (`host::PWD`), set from the process itself rather than trusted
//! from the shell, so a relative path a user typed is read against the
//! directory the command really started in.
#![expect(
    clippy::disallowed_methods,
    reason = "the one read of the process environment: cw_app::Env::capture() and the current \
              directory"
)]

use cw_app::Env;

use crate::host::{APP, PWD};

/// The process environment, captured once, with `PWD` set to the current
/// directory (left unset when it cannot be read). Call it only from
/// `main`; a test builds its `Env` with `Env::from_vars`.
#[must_use]
pub fn capture_env() -> Env {
    let name = PWD.name_for(APP);
    let cwd = std::env::current_dir().ok();
    Env::from_vars(
        std::env::vars_os()
            .filter(|(key, _)| key.as_os_str() != name.as_str())
            .chain(cwd.map(|dir| (name.clone().into(), dir.into_os_string()))),
    )
}
