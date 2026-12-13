//! How a plugin's own manifest differs from its catalog entry.

use constellation_store::contract::{EntryVersion, PluginEntry, PluginManifest, VersionRange};
use std::collections::BTreeSet;

/// One field on which the catalog entry and the manifest disagree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Difference {
    /// The field, as the entry names it.
    pub field: &'static str,
    /// What the catalog says.
    pub catalog: String,
    /// What the manifest says.
    pub manifest: String,
}

/// Every difference between `version` of `entry` and `manifest`, and every
/// permission the manifest requests that the entry left out.
#[must_use]
pub fn compare(
    entry: &PluginEntry,
    version: &EntryVersion,
    manifest: &PluginManifest,
) -> (Vec<Difference>, Vec<String>) {
    let mut differences = Vec::new();
    let mut differ = |field: &'static str, catalog: String, manifest: String| {
        if catalog != manifest {
            differences.push(Difference {
                field,
                catalog,
                manifest,
            });
        }
    };
    let text = |value: Option<&String>| value.cloned().unwrap_or_else(|| String::from("-"));
    let spec = &manifest.spec;
    differ(
        "namespace",
        entry.namespace.to_string(),
        text(manifest.metadata.name.as_ref()),
    );
    differ(
        "version",
        version.version.to_string(),
        text(manifest.metadata.version.as_ref()),
    );
    let range = version
        .requires
        .range(entry.tool)
        .map_or_else(|| String::from("-"), ToString::to_string);
    let manifest_range = spec.requires.orbit.as_ref().map_or_else(
        || String::from("-"),
        |text| {
            text.parse::<VersionRange>()
                .map_or_else(|_bad| text.clone(), |range| range.to_string())
        },
    );
    differ("requires.orbit", range, manifest_range);
    let platforms: Vec<String> = version
        .requires
        .platforms
        .iter()
        .map(|platform| platform.as_str().to_owned())
        .collect();
    differ(
        "requires.platforms",
        set(&platforms),
        set(&spec.requires.platforms),
    );
    differ(
        "requires.programs",
        set(&version.requires.programs),
        set(&spec.requires.programs),
    );
    differ("builds", version.builds.to_string(), spec.build.to_string());

    let listed = &version.permissions;
    let asked = &spec.permissions;
    let agent_callable = spec.tools.iter().any(|tool| tool.agent_callable);
    let unsandboxed = spec.backend.sandbox.as_deref() == Some("none");
    let network = asked
        .network
        .clone()
        .unwrap_or_else(|| String::from("none"));
    let fields: [(&'static str, String, String); 8] = [
        (
            "permissions.fs_read",
            set(&listed.fs_read),
            set(&asked.fs.read),
        ),
        (
            "permissions.fs_write",
            set(&listed.fs_write),
            set(&asked.fs.write),
        ),
        (
            "permissions.fs_write_files",
            set(&listed.fs_write_files),
            set(&asked.fs.write_files),
        ),
        (
            "permissions.network",
            listed.network.as_str().to_owned(),
            network.clone(),
        ),
        (
            "permissions.env_pass",
            set(&listed.env_pass),
            set(&asked.env_pass),
        ),
        (
            "permissions.orbit_tools",
            set(&listed.orbit_tools),
            set(&asked.orbit_tools),
        ),
        (
            "permissions.agent_callable",
            listed.agent_callable.to_string(),
            agent_callable.to_string(),
        ),
        (
            "permissions.unsandboxed",
            listed.unsandboxed.to_string(),
            unsandboxed.to_string(),
        ),
    ];
    for (field, catalog, manifest) in fields {
        differ(field, catalog, manifest);
    }

    let mut unlisted = Vec::new();
    let mut beyond = |kind: &str, listed: &[String], asked: &[String]| {
        for item in asked {
            if !listed.contains(item) {
                unlisted.push(format!("{kind} {item}"));
            }
        }
    };
    beyond("read", &listed.fs_read, &asked.fs.read);
    beyond("write", &listed.fs_write, &asked.fs.write);
    beyond(
        "write the file",
        &listed.fs_write_files,
        &asked.fs.write_files,
    );
    beyond("see the variable", &listed.env_pass, &asked.env_pass);
    beyond("call", &listed.orbit_tools, &asked.orbit_tools);
    if rank(&network) > rank(listed.network.as_str()) {
        unlisted.push(format!("{network} network"));
    }
    if agent_callable && !listed.agent_callable {
        unlisted.push(String::from("let agents call its mutating tools"));
    }
    if unsandboxed && !listed.unsandboxed {
        unlisted.push(String::from("run outside the sandbox"));
    }
    (differences, unlisted)
}

/// A list compared as a set, written sorted.
fn set(items: &[String]) -> String {
    let sorted: BTreeSet<&str> = items.iter().map(String::as_str).collect();
    if sorted.is_empty() {
        String::from("-")
    } else {
        sorted.into_iter().collect::<Vec<_>>().join(", ")
    }
}

/// How much network a mode allows; an unknown mode counts as the most.
fn rank(network: &str) -> u8 {
    match network {
        "none" => 0,
        "loopback" => 1,
        _ => 2,
    }
}
