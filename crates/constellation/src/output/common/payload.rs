//! The machine-output contract (STD-01 R6, R10, R11).
//!
//! Every rendering — table, tab-separated, JSON — is derived from these
//! structs, so the human and machine views cannot disagree about what exists.
//! The JSON field names and types are a public contract: renaming, removing
//! or retyping one is a breaking change, pinned by the output goldens. This
//! shape is deliberately separate from the store's persisted document.

use serde::Serialize;

use crate::output::status::StatusPayload;

/// What a command produced, before rendering: the payload for stdout and
/// the lines for stderr.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Output {
    /// What goes to stdout.
    pub(crate) payload: Payload,
    /// One stderr line, printed in every mode when present (STD-01 R12):
    /// for a write, the record and the file it went to (R30); for a list,
    /// what was searched when nothing matched (R16) or that it was cut
    /// (R34).
    pub(crate) notice: Option<String>,
    /// One stderr warning per bad record isolated while reading the store.
    pub(crate) warnings: Vec<String>,
}

impl Output {
    /// `payload` with no notice and no warning.
    pub(crate) fn new(payload: Payload) -> Self {
        Self {
            payload,
            notice: None,
            warnings: Vec::new(),
        }
    }
}

/// The payload a command produced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Payload {
    /// The store's status.
    Status(StatusPayload),
}

impl Payload {
    /// What `--json` prints for this payload, and what an MCP tool returns:
    /// one value, so the two surfaces cannot disagree (STD-01 R6, R10).
    pub(crate) fn json(&self) -> Json<'_> {
        match self {
            Self::Status(status) => Json::Status(status),
        }
    }
}

/// A payload's machine form: each variant serializes as its own shape.
#[derive(Debug, Serialize)]
#[serde(untagged)]
pub(crate) enum Json<'a> {
    /// The status object.
    Status(&'a StatusPayload),
}
