//! A tool's release version: [`Version`].

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::cmp::Ordering;
use std::fmt;
use std::str::FromStr;

/// A release version, `MAJOR.MINOR.PATCH` with an optional `-pre` suffix,
/// as the tools tag their releases (`v0.60.0` is tag `v` and version
/// `0.60.0`). Ordered by the three numbers, then a release after any of
/// its pre-releases.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Version {
    numbers: [u64; 3],
    pre: Option<String>,
}

impl Version {
    /// The release tag: `v` and the version.
    #[must_use]
    pub fn tag(&self) -> String {
        format!("v{self}")
    }
}

impl fmt::Debug for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Version({self})")
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [major, minor, patch] = self.numbers;
        write!(f, "{major}.{minor}.{patch}")?;
        if let Some(pre) = &self.pre {
            write!(f, "-{pre}")?;
        }
        Ok(())
    }
}

impl FromStr for Version {
    type Err = BadVersion;

    /// `1.2.3` or `1.2.3-rc.1`; a leading `v` is accepted.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let bad = || BadVersion(text.to_owned());
        let bare = text.strip_prefix('v').unwrap_or(text);
        let (core, pre) = match bare.split_once('-') {
            Some((core, pre)) => (core, Some(pre)),
            None => (bare, None),
        };
        if let Some(pre) = pre
            && (pre.is_empty()
                || !pre
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'.' || byte == b'-'))
        {
            return Err(bad());
        }
        let mut numbers = [0_u64; 3];
        let mut parts = core.split('.');
        for number in &mut numbers {
            let part = parts.next().ok_or_else(bad)?;
            if part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()) {
                return Err(bad());
            }
            *number = part.parse().map_err(|_overflow| bad())?;
        }
        if parts.next().is_some() {
            return Err(bad());
        }
        Ok(Self {
            numbers,
            pre: pre.map(str::to_owned),
        })
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        self.numbers
            .cmp(&other.numbers)
            .then_with(|| match (&self.pre, &other.pre) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
                // Break precedence ties by spelling so ordering remains consistent
                // with the derived equality of the original prerelease strings.
                (Some(mine), Some(theirs)) => {
                    compare_pre_release(mine, theirs).then_with(|| mine.cmp(theirs))
                }
            })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Serialize for Version {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Version {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

/// Text that is not a release version.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("'{0}' is not a release version: expected MAJOR.MINOR.PATCH, such as 0.60.0")]
pub struct BadVersion(pub String);

fn compare_pre_release(left: &str, right: &str) -> Ordering {
    let mut left_identifiers = left.split('.');
    let mut right_identifiers = right.split('.');
    loop {
        match (left_identifiers.next(), right_identifiers.next()) {
            (Some(left_identifier), Some(right_identifier)) => {
                let left_numeric = !left_identifier.is_empty()
                    && left_identifier.bytes().all(|byte| byte.is_ascii_digit());
                let right_numeric = !right_identifier.is_empty()
                    && right_identifier.bytes().all(|byte| byte.is_ascii_digit());
                let ordering = match (left_numeric, right_numeric) {
                    (true, true) => {
                        let left_number = left_identifier.trim_start_matches('0');
                        let right_number = right_identifier.trim_start_matches('0');
                        left_number
                            .len()
                            .cmp(&right_number.len())
                            .then_with(|| left_number.cmp(right_number))
                    }
                    (true, false) => Ordering::Less,
                    (false, true) => Ordering::Greater,
                    (false, false) => left_identifier.cmp(right_identifier),
                };
                if ordering != Ordering::Equal {
                    return ordering;
                }
            }
            (Some(_), None) => return Ordering::Greater,
            (None, Some(_)) => return Ordering::Less,
            (None, None) => return Ordering::Equal,
        }
    }
}
