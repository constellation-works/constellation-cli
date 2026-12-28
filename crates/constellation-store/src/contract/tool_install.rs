//! A tool this CLI installed: [`ToolInstall`] (a `tool_install` row) and
//! [`Receipt`] (the `receipt.json` beside the binary).

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use time::OffsetDateTime;

use super::digest::Digest;
use super::tool::Tool;
use super::version::Version;

/// The version of a tool this CLI installed and links from `bin/`. It is an
/// index: what the CLI owns is decided by the [`Receipt`] beside the
/// binary, and the row is rebuilt from the receipts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolInstall {
    /// Which tool.
    pub tool: Tool,
    /// The version `bin/<tool>` points at.
    pub version: Version,
    /// The installed binary, `<home>/tools/<tool>/<version>/<tool>`.
    pub path: PathBuf,
    /// The binary's digest, as its receipt records it.
    pub digest: Digest,
    /// The address the release asset came from.
    pub source_url: String,
    /// How it was verified: the id of the release key whose signature on the
    /// checksum list matched.
    pub verified_by: String,
    /// The version the link pointed at before, kept for a rollback.
    pub previous_version: Option<Version>,
    /// When this version was linked.
    pub installed_at: OffsetDateTime,
}

/// What `receipt.json` beside an installed binary records. The CLI owns a
/// binary under `tools/` exactly when its digest matches this receipt.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    /// Which tool.
    pub tool: Tool,
    /// The version the binary reported.
    pub version: Version,
    /// The binary's digest.
    pub digest: Digest,
    /// Each payload file by relative path. Older receipts record only the binary.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<BTreeMap<String, Digest>>,
    /// Digest of the payload including directories and executable bits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tree: Option<Digest>,
    /// The address the release asset came from.
    pub source_url: String,
    /// How it was verified: `signature`.
    pub verified: String,
    /// The id of the release key whose signature matched.
    pub key: String,
    /// When it was verified, RFC 3339.
    #[serde(with = "time::serde::rfc3339")]
    pub verified_at: OffsetDateTime,
}
