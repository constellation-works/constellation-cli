//! Computes the SHA-256 of bytes and of a directory tree; imports contract and tree.
//!
//! The two digests the CLI checks what it brings onto the machine with: of
//! bytes ([`bytes`]: a download, a binary) and of a tree ([`tree`]: a
//! template snapshot, a plugin source).
//!
//! The tree digest is a SHA-256 over every path under the root in sorted
//! order with its kind, its executable bit, a link's target and the hash of
//! a file's bytes. Byte for byte, the hashed text is the header
//! `constellation tree 1\n`, then for each entry, sorted by its path's
//! bytes (parts joined with `/`, the root left out):
//!
//! - a directory: `dir <path>\0`;
//! - a file: `file x <path>\0` with an execute bit, else `file - <path>\0`,
//!   then the 32 raw bytes of the SHA-256 of its contents;
//! - a link: `link <path>\0<target>\0`, its target as written, never
//!   followed.
//!
//! Owner, times and any permission but the execute bit are left out, so a
//! copy of the tree on another machine has the same digest. A caller may
//! leave out top-level entries by name ([`TOOL_OWNED`] for a template:
//! `.git/` and `.orbit/`); they are absent from the encoding, as if the
//! tree did not hold them, and the result lists the ones it found.

use sha2::{Digest as _, Sha256};
use std::path::Path;

use crate::contract::Digest;
use crate::tree::{self, Walked, WalkedKind};

/// The top-level directories a template's snapshot and digest leave out:
/// they belong to Git and Orbit, which make their own in a new workspace.
pub const TOOL_OWNED: &[&str] = &[".git", ".orbit"];

/// The first bytes hashed for a tree: names the encoding, so a later one
/// can never produce an equal digest for a different tree.
const TREE_HEADER: &[u8] = b"constellation tree 1\n";

/// A tree's digest, and the top-level names left out of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeDigest {
    /// The digest.
    pub digest: Digest,
    /// The top-level names present and left out, sorted, for the output to
    /// list.
    pub excluded: Vec<String>,
}

/// The SHA-256 digest of `bytes`.
#[must_use]
pub fn bytes(bytes: &[u8]) -> Digest {
    Digest::from_bytes(sha256(bytes))
}

/// The raw SHA-256 of `bytes`: what a walked file carries.
#[must_use]
pub fn sha256(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

/// The digest of the tree under `root`, as the module documentation defines
/// it, leaving out the top-level entries named in `exclude`.
///
/// # Errors
///
/// As [`tree::walk`].
pub fn tree(root: &Path, exclude: &[&str]) -> Result<TreeDigest, cw_base::Error> {
    let walk = tree::walk(root, exclude)?;
    Ok(TreeDigest {
        digest: of_entries(walk.entries),
        excluded: walk.excluded,
    })
}

/// The digest of a walked tree.
#[must_use]
pub fn of_entries(mut entries: Vec<Walked>) -> Digest {
    entries.sort_by(|left, right| left.path.as_bytes().cmp(right.path.as_bytes()));
    let mut hasher = Sha256::new();
    hasher.update(TREE_HEADER);
    for entry in &entries {
        match &entry.kind {
            WalkedKind::Dir => {
                hasher.update(b"dir ");
                hasher.update(entry.path.as_bytes());
                hasher.update([0]);
            }
            WalkedKind::File { executable, sha256 } => {
                hasher.update(if *executable { b"file x " } else { b"file - " });
                hasher.update(entry.path.as_bytes());
                hasher.update([0]);
                hasher.update(sha256);
            }
            WalkedKind::Link { target } => {
                hasher.update(b"link ");
                hasher.update(entry.path.as_bytes());
                hasher.update([0]);
                hasher.update(target.as_bytes());
                hasher.update([0]);
            }
        }
    }
    Digest::from_bytes(hasher.finalize().into())
}
