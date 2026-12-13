//! What makes a parsed plugin entry acceptable beyond its own fields.

use constellation_store::contract::{PluginEntry, Tool};

use super::location::check_url;

/// Why `entry`, read from `plugins/<stem>.toml`, is rejected, or `None`.
#[must_use]
pub fn check_entry(stem: &str, entry: &PluginEntry) -> Option<String> {
    if entry.name.as_str() != stem {
        return Some(format!(
            "its name '{}' is not its file's name '{stem}'",
            entry.name
        ));
    }
    if entry.tool != Tool::Orbit {
        return Some(format!(
            "it extends {}, and only Orbit plugins are accepted",
            entry.tool
        ));
    }
    for (field, text) in [
        ("summary", &entry.summary),
        ("author", &entry.author),
        ("license", &entry.license),
    ] {
        if text.trim().is_empty() {
            return Some(format!("its {field} is empty"));
        }
    }
    if entry.versions.is_empty() {
        return Some(String::from("it offers no version"));
    }
    let mut seen = Vec::new();
    for version in &entry.versions {
        let label = &version.version;
        if seen.contains(&label) {
            return Some(format!("version {label} is listed twice"));
        }
        seen.push(label);
        if version.requires.range(entry.tool).is_none() {
            return Some(format!(
                "version {label} gives no {} range under [version.requires]",
                entry.tool
            ));
        }
        if let Some(other) = version.requires.other_tools(entry.tool).first() {
            return Some(format!(
                "version {label} gives a range for {other}, which it does not extend"
            ));
        }
        if !version.source.starts_with("git+") {
            return Some(format!("version {label}'s source is not a git+ address"));
        }
        if let Some(reason) = check_url(&version.source) {
            return Some(format!(
                "version {label}'s source cannot be fetched: {reason}"
            ));
        }
        if !is_commit(&version.revision) {
            return Some(format!(
                "version {label}'s revision is not a full commit id"
            ));
        }
    }
    None
}

/// Whether `text` is a full commit id: 40 or 64 lowercase hex characters.
/// A tag or branch could be moved after someone inspected it.
#[must_use]
pub fn is_commit(text: &str) -> bool {
    matches!(text.len(), 40 | 64)
        && text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}
