//! How a version's requested permissions read, for a person deciding.

use constellation_store::contract::{Network, Permissions};

/// One phrase per permission requested, such as `read the workspace` or
/// `no network`. Network is always named, since none is a choice too.
#[must_use]
pub fn describe(permissions: &Permissions) -> Vec<String> {
    let mut phrases = Vec::new();
    if !permissions.fs_read.is_empty() {
        phrases.push(format!("read {}", places(&permissions.fs_read)));
    }
    if !permissions.fs_write.is_empty() {
        phrases.push(format!("write {}", places(&permissions.fs_write)));
    }
    if !permissions.fs_write_files.is_empty() {
        phrases.push(format!(
            "write the files {}",
            places(&permissions.fs_write_files)
        ));
    }
    phrases.push(String::from(match permissions.network {
        Network::None => "no network",
        Network::Loopback => "loopback network only",
        Network::Any => "any network",
    }));
    if !permissions.env_pass.is_empty() {
        phrases.push(format!(
            "see the variables {}",
            permissions.env_pass.join(", ")
        ));
    }
    if !permissions.orbit_tools.is_empty() {
        phrases.push(format!("call {}", permissions.orbit_tools.join(", ")));
    }
    if permissions.agent_callable {
        phrases.push(String::from("let agents call its mutating tools"));
    }
    if permissions.unsandboxed {
        phrases.push(String::from("run outside the sandbox"));
    }
    phrases
}

/// Paths with Orbit's placeholders in words.
fn places(paths: &[String]) -> String {
    paths
        .iter()
        .map(|path| match path.as_str() {
            "{{workspace}}" => String::from("the workspace"),
            "{{plugin_state}}" => String::from("its own state"),
            "{{plugin_root}}" => String::from("its own files"),
            other => other.to_owned(),
        })
        .collect::<Vec<_>>()
        .join(" and ")
}
