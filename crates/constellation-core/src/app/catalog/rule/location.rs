//! The official catalog's address, the addresses a catalog or a plugin's
//! source may be fetched from, and where fetched data is kept.

use constellation_store::contract::CatalogName;
use std::path::{Path, PathBuf};

/// Where the official catalog is published. The one place its address is
/// written: the catalog named `official` is always fetched from here.
pub const OFFICIAL_URL: &str = "https://github.com/constellation-works/plugins";

/// The schemes a Git address may use. Anything else, `ext::` above all,
/// could run a command and is refused before Git sees it.
const SCHEMES: &[&str] = &["https://", "http://", "ssh://", "git://", "file://"];

/// `<home>/catalogs`: one fetched catalog per directory.
#[must_use]
pub fn catalogs_dir(home: &Path) -> PathBuf {
    home.join("catalogs")
}

/// `<home>/catalogs/<name>`: the catalog's object store.
#[must_use]
pub fn catalog_store(home: &Path, name: &CatalogName) -> PathBuf {
    catalogs_dir(home).join(name.as_str())
}

/// The address as Git takes it: a leading `git+` dropped.
#[must_use]
pub fn git_url(address: &str) -> &str {
    ascii_prefix(address, "git+").map_or(address, |(_, rest)| rest)
}

/// Remove credentials from a discovered Git URL, preserving SSH usernames
/// and a leading `git+`, so a legacy remote keeps the address it was.
#[must_use]
pub fn strip_credentials(address: &str) -> String {
    let (lead, url) = ascii_prefix(address, "git+").unwrap_or(("", address));
    let scheme = [
        ("https://", false),
        ("http://", false),
        ("ssh://", true),
        ("git://", false),
        ("file://", false),
    ]
    .into_iter()
    .find_map(|(scheme, ssh)| {
        let (actual, rest) = ascii_prefix(url, scheme)?;
        Some((actual, rest, ssh))
    });
    let Some((scheme, rest, ssh)) = scheme else {
        return address.to_owned();
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, suffix) = rest.split_at(end);
    let Some((userinfo, host)) = authority.rsplit_once('@') else {
        return address.to_owned();
    };
    if ssh {
        if let Some((user, _)) = userinfo.split_once(':') {
            format!("{lead}{scheme}{user}@{host}{suffix}")
        } else {
            address.to_owned()
        }
    } else {
        format!("{lead}{scheme}{host}{suffix}")
    }
}

/// Match an ASCII prefix without folding the rest of the URL, returning its
/// original spelling and the remaining text.
fn ascii_prefix<'a>(value: &'a str, prefix: &str) -> Option<(&'a str, &'a str)> {
    let actual = value.get(..prefix.len())?;
    if actual.eq_ignore_ascii_case(prefix) {
        Some((actual, &value[prefix.len()..]))
    } else {
        None
    }
}

/// Whether an address carries credentials that must not be persisted.
#[must_use]
pub fn has_credentials(address: &str) -> bool {
    let url = git_url(address);
    strip_credentials(url) != url
}

/// Why `address` cannot be fetched, or `None` when it can: an `https`,
/// `http`, `ssh`, `git` or `file` address, `user@host:path`, or an absolute
/// local path. A relative path is refused, since it would depend on where
/// the command runs.
#[must_use]
pub fn check_url(address: &str) -> Option<String> {
    let url = git_url(address);
    if url.is_empty() || url.chars().any(|ch| ch.is_control() || ch.is_whitespace()) {
        return Some(String::from(
            "it is empty or holds a space or control character",
        ));
    }
    if has_credentials(url) {
        return Some(String::from(
            "embedded credentials are refused; use a Git credential helper or SSH agent",
        ));
    }
    if url.starts_with('-') {
        return Some(String::from("it starts with '-'"));
    }
    if SCHEMES
        .iter()
        .any(|scheme| ascii_prefix(url, scheme).is_some_and(|(_, rest)| !rest.is_empty()))
        || url.starts_with('/')
    {
        return None;
    }
    if url.contains("://") || url.contains("::") {
        return Some(String::from(
            "its scheme is not one of https, http, ssh, git or file",
        ));
    }
    if let Some((user_host, path)) = url.split_once(':')
        && !user_host.is_empty()
        && !user_host.contains('/')
        && !path.is_empty()
    {
        return None;
    }
    Some(String::from(
        "it is neither an address such as https://host/repo.git nor an absolute path",
    ))
}
