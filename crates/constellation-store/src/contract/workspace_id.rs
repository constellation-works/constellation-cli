//! A workspace's Constellation id: [`WorkspaceId`].

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;
use std::str::FromStr;

/// The prefix every id carries.
const PREFIX: &str = "cws_";

/// Crockford's base-32 alphabet, as ULID writes it.
const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// The characters of a ULID.
const ULID_LEN: usize = 26;

/// The largest time a ULID holds: 48 bits of milliseconds.
const MAX_MILLIS: u64 = (1 << 48) - 1;

/// A workspace's id: `cws_` and a ULID, such as
/// `cws_01JF4T7Q2M8XK3V9B6N5RDWHPA`. Made once, by the first `init` or
/// `register`, and kept in the workspace's `constellation.toml`; it never
/// changes, whatever the folder or the name.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WorkspaceId(String);

impl WorkspaceId {
    /// The id for the time `millis` (milliseconds since the Unix epoch) and
    /// 80 random bits. Which time and which bits is the caller's rule.
    ///
    /// # Errors
    ///
    /// [`BadWorkspaceId`] when `millis` does not fit in 48 bits.
    pub fn from_parts(millis: u64, random: [u8; 10]) -> Result<Self, BadWorkspaceId> {
        if millis > MAX_MILLIS {
            return Err(BadWorkspaceId(format!("time {millis} ms")));
        }
        let mut value = u128::from(millis) << 80;
        for (index, byte) in random.iter().enumerate() {
            value |= u128::from(*byte) << (8 * (9 - index));
        }
        let mut text = String::with_capacity(PREFIX.len() + ULID_LEN);
        text.push_str(PREFIX);
        for position in (0..ULID_LEN).rev() {
            let index = usize::try_from((value >> (5 * position)) & 0x1f).unwrap_or(0);
            text.push(char::from(ALPHABET[index]));
        }
        Ok(Self(text))
    }

    /// The id as written.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for WorkspaceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "WorkspaceId({})", self.0)
    }
}

impl fmt::Display for WorkspaceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl FromStr for WorkspaceId {
    type Err = BadWorkspaceId;

    /// `cws_` and 26 Crockford base-32 characters, uppercase, the first at
    /// most `7` (a ULID holds 128 bits).
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let bad = || BadWorkspaceId(text.to_owned());
        let ulid = text.strip_prefix(PREFIX).ok_or_else(bad)?;
        let valid = ulid.len() == ULID_LEN
            && ulid.bytes().all(|byte| ALPHABET.contains(&byte))
            && ulid.as_bytes().first().is_some_and(|first| *first <= b'7');
        if valid {
            Ok(Self(text.to_owned()))
        } else {
            Err(bad())
        }
    }
}

impl Serialize for WorkspaceId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for WorkspaceId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

/// Text that is not a workspace id.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("'{0}' is not a workspace id: expected cws_ and a 26-character ULID")]
pub struct BadWorkspaceId(pub String);
