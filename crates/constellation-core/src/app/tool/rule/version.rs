//! Reading a version from a program's answer and a release address.

use constellation_store::contract::{Tool, Version};
use std::str::FromStr;

/// The version `<tool> --version` reported: its first line is
/// `<tool> <version>`, maybe with more after it.
#[must_use]
pub fn version_from_output(tool: Tool, stdout: &[u8]) -> Option<Version> {
    let text = String::from_utf8_lossy(stdout);
    let mut words = text.lines().next()?.split_whitespace();
    if words.next()? != tool.name() {
        return None;
    }
    Version::from_str(words.next()?).ok()
}

/// The version a `releases/latest` address redirected to:
/// `.../releases/tag/v<version>`.
#[must_use]
pub fn latest_from_url(url: &str) -> Option<Version> {
    let tag = url.trim().rsplit_once("/releases/tag/")?.1;
    Version::from_str(tag.trim_end_matches('/')).ok()
}
