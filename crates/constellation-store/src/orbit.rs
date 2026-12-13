//! Reads the text of `orbit workspace list --json`; imports contract and error.
//!
//! Orbit prints a JSON array with one object per workspace. Only the three
//! fields the binding needs are read, and fields Orbit adds later are
//! ignored: the output is another program's, not this one's contract.

use crate::contract::OrbitWorkspace;
use crate::error::Error;

/// The workspaces in `text`, the output of `orbit workspace list --json`.
///
/// # Errors
///
/// `orbit_output_invalid` when `text` is not that list.
pub fn parse_workspace_list(text: &[u8]) -> Result<Vec<OrbitWorkspace>, cw_base::Error> {
    Ok(serde_json::from_slice(text).map_err(|source| Error::OrbitOutput { source })?)
}
