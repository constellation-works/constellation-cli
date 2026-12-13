//! The next-step payload: one command to run and why, as `status` and the
//! workspace reports list it.

use constellation_core::next::Next;
use serde::Serialize;

/// One step to run.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct NextPayload {
    /// The command, as it is run.
    pub(crate) command: String,
    /// Why it is next.
    pub(crate) why: String,
}

impl From<&Next> for NextPayload {
    fn from(next: &Next) -> Self {
        Self {
            command: next.command.clone(),
            why: next.why.clone(),
        }
    }
}
