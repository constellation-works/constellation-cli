//! Reads and writes the text of receipt.json; imports contract and error.
//!
//! The `receipt.json` beside an installed binary ([`Receipt`]): its name,
//! the parser and the writer. Text in, text out: the file tree reads and
//! writes the bytes.

use std::path::Path;

use crate::contract::Receipt;
use crate::error::Error;

/// The file name of the receipt beside an installed binary.
pub const RECEIPT_FILE: &str = "receipt.json";

/// The receipt in `text`, read from `path`.
///
/// # Errors
///
/// `receipt_invalid` when `text` is not a receipt.
pub fn parse_receipt(path: &Path, text: &[u8]) -> Result<Receipt, cw_base::Error> {
    Ok(
        serde_json::from_slice(text).map_err(|source| Error::Receipt {
            path: path.to_path_buf(),
            source,
        })?,
    )
}

/// `receipt` as the text of `receipt.json`, ending in a line break.
///
/// # Errors
///
/// `encode_error` when it cannot be written as JSON.
pub fn render_receipt(receipt: &Receipt) -> Result<Vec<u8>, cw_base::Error> {
    let mut text = serde_json::to_vec_pretty(receipt).map_err(|source| Error::Encode {
        what: "a receipt",
        source,
    })?;
    text.push(b'\n');
    Ok(text)
}
