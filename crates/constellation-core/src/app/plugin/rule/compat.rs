//! Which version of an entry is meant, and whether it suits this machine.

use constellation_store::contract::{EntryVersion, Platform, PluginEntry, Version, VersionRange};

/// Whether a version suits this machine, and why not.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Compatibility {
    /// `Some(true)` when it suits, `Some(false)` when it does not, `None`
    /// when the tool it extends is not installed.
    pub compatible: Option<bool>,
    /// Why it does not suit, one reason each.
    pub reasons: Vec<String>,
    /// The tool versions it accepts.
    pub range: Option<VersionRange>,
}

/// The platform of the release target `target`, such as
/// `aarch64-apple-darwin`.
#[must_use]
pub fn platform(target: Option<&str>) -> Option<Platform> {
    let target = target?;
    if target.ends_with("-apple-darwin") {
        Some(Platform::Macos)
    } else if target.contains("-linux-") {
        Some(Platform::Linux)
    } else {
        None
    }
}

/// Whether `version` of `entry` suits a machine with the tool at
/// `installed` (`None` when it is absent) on `platform`.
#[must_use]
pub fn compatibility(
    entry: &PluginEntry,
    version: &EntryVersion,
    installed: Option<&Version>,
    platform: Option<Platform>,
) -> Compatibility {
    let range = version.requires.range(entry.tool).cloned();
    let mut reasons = Vec::new();
    if let (Some(installed), Some(range)) = (installed, &range)
        && !range.contains(installed)
    {
        reasons.push(format!("{} {installed} is outside {range}", entry.tool));
    }
    let platforms = &version.requires.platforms;
    if !platforms.is_empty() && !platform.is_some_and(|here| platforms.contains(&here)) {
        reasons.push(format!(
            "it runs on {} only",
            platforms
                .iter()
                .map(|platform| platform.as_str())
                .collect::<Vec<_>>()
                .join(" and ")
        ));
    }
    Compatibility {
        compatible: installed.map(|_| reasons.is_empty()),
        reasons,
        range,
    }
}

/// The version meant: `wanted` when given, else the newest that suits the
/// machine, else the newest. `None` when `wanted` is not offered.
#[must_use]
pub fn choose<'a>(
    entry: &'a PluginEntry,
    wanted: Option<&Version>,
    installed: Option<&Version>,
    platform: Option<Platform>,
) -> Option<&'a EntryVersion> {
    if let Some(wanted) = wanted {
        return entry
            .versions
            .iter()
            .find(|version| &version.version == wanted);
    }
    let newest = |versions: &mut dyn Iterator<Item = &'a EntryVersion>| {
        versions.max_by(|left, right| left.version.cmp(&right.version))
    };
    newest(&mut entry.versions.iter().filter(|version| {
        compatibility(entry, version, installed, platform).compatible == Some(true)
    }))
    .or_else(|| newest(&mut entry.versions.iter()))
}
