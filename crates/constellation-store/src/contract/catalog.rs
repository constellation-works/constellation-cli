//! A plugin catalog: its name ([`CatalogName`]), its origin, its registry
//! row ([`Catalog`]) and the two files a catalog repository holds about
//! itself ([`CatalogFile`], [`ListedFile`]).

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;
use std::str::FromStr;
use time::OffsetDateTime;

/// The name of the catalog built into the CLI.
const OFFICIAL: &str = "official";

/// The longest catalog name.
const MAX_NAME: usize = 32;

/// A catalog's name on this machine: lowercase letters, digits and
/// hyphens, starting with a letter, at most 32 characters. The user picks
/// it at `catalog add`; `official` names the built-in catalog.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CatalogName(String);

impl CatalogName {
    /// The built-in catalog's name, `official`.
    #[must_use]
    pub fn official() -> Self {
        Self(String::from(OFFICIAL))
    }

    /// Whether this names the built-in catalog.
    #[must_use]
    pub fn is_official(&self) -> bool {
        self.0 == OFFICIAL
    }

    /// The name as written.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for CatalogName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "CatalogName({})", self.0)
    }
}

impl fmt::Display for CatalogName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl FromStr for CatalogName {
    type Err = BadName;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        if is_name(text, MAX_NAME) {
            Ok(Self(text.to_owned()))
        } else {
            Err(BadName {
                what: "catalog",
                text: text.to_owned(),
                max: MAX_NAME,
            })
        }
    }
}

impl Serialize for CatalogName {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for CatalogName {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

/// Text that is not a valid name.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error(
    "'{text}' is not a valid {what} name: use lowercase letters, digits and single hyphens, \
     starting with a letter, at most {max} characters"
)]
pub struct BadName {
    /// What the name was for: `catalog` or `plugin`.
    pub what: &'static str,
    /// The text given.
    pub text: String,
    /// The longest name allowed.
    pub max: usize,
}

/// Who publishes a catalog, as far as this CLI can tell.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CatalogOrigin {
    /// The catalog built into the CLI.
    Official,
    /// Any catalog the user added, whoever wrote it.
    ThirdParty,
}

impl CatalogOrigin {
    /// The origin as the registry and output write it.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Official => "official",
            Self::ThirdParty => "third-party",
        }
    }
}

impl fmt::Display for CatalogOrigin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for CatalogOrigin {
    type Err = BadOrigin;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text {
            "official" => Ok(Self::Official),
            "third-party" => Ok(Self::ThirdParty),
            other => Err(BadOrigin(other.to_owned())),
        }
    }
}

/// Text that is no catalog origin.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("'{0}' is not a catalog origin: expected official or third-party")]
pub struct BadOrigin(pub String);

/// A catalog this machine knows: a `catalog` row. The fetched data is a Git
/// repository under `<home>/catalogs/<name>/`; this row is its index and is
/// rebuilt from there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Catalog {
    /// Its name on this machine.
    pub name: CatalogName,
    /// The Git address it is fetched from.
    pub url: String,
    /// Official or third-party.
    pub origin: CatalogOrigin,
    /// The full commit last fetched; `None` before the first fetch.
    pub revision: Option<String>,
    /// When it was added (for `official`, first fetched).
    pub added_at: OffsetDateTime,
    /// When it was last fetched.
    pub fetched_at: Option<OffsetDateTime>,
}

/// `catalog.toml` at a catalog's root: who publishes it. Every field is
/// required and an unknown one is an error.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CatalogFile {
    /// The format's version: `1`.
    pub schema: u32,
    /// The name the publisher suggests. The user's own name at `catalog add`
    /// is the one used.
    pub name: String,
    /// Who publishes it.
    pub owner: String,
    /// How to reach them: an address or a page.
    pub contact: String,
}

/// `listed.toml` in the official catalog: the directory of known
/// third-party catalogs. A listing says a catalog exists; it is not a review.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListedFile {
    /// The format's version: `1`.
    pub schema: u32,
    /// Every listed catalog.
    #[serde(default, rename = "catalog")]
    pub catalogs: Vec<ListedCatalog>,
}

/// One listed third-party catalog.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListedCatalog {
    /// The name its publisher suggests for `catalog add`.
    pub name: CatalogName,
    /// Who publishes it.
    pub owner: String,
    /// Its Git address.
    pub url: String,
}

/// Whether `text` is a name: a lowercase letter, then lowercase letters,
/// digits and single hyphens, no trailing hyphen, at most `max` bytes.
pub(crate) fn is_name(text: &str, max: usize) -> bool {
    let bytes = text.as_bytes();
    bytes.first().is_some_and(u8::is_ascii_lowercase)
        && bytes.len() <= max
        && bytes
            .iter()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'-')
        && !text.ends_with('-')
        && !text.contains("--")
}
