//! Gives random bits from the operating system; imports error.
//!
//! The 80 random bits of a new workspace id, from the operating system's
//! source.

use crate::error::Error;

/// Ten random bytes.
///
/// # Errors
///
/// `entropy_unavailable` when the operating system gives none.
pub fn random_80() -> Result<[u8; 10], cw_base::Error> {
    let mut bytes = [0_u8; 10];
    getrandom::fill(&mut bytes).map_err(|err| Error::Entropy(err.to_string()))?;
    Ok(bytes)
}
