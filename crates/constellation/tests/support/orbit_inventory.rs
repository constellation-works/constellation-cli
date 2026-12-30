//! Structured examples shared by the scoped Orbit fixtures and build notes.

use constellation_core::next::shell_quote;
use serde_json::{Value, json};
use std::path::Path;

/// Replace a fixture path's whole shell spelling after checking its selection.
pub(crate) fn normalize_path(example: &str, path: &Path, placeholder: &str) -> String {
    let word = shell_quote(path.to_str().expect("UTF-8 fixture path"));
    assert_eq!(example.matches(&word).count(), 1, "{example}");
    example.replace(&word, placeholder)
}

/// Compare one observed example, including its role, with the docs fixture.
#[track_caller]
pub(crate) fn check(surface: &str, role: &str, example: &str) {
    let inventory: Value = serde_json::from_str(include_str!(
        "../goldens/output/orbit-command-inventory.json"
    ))
    .expect("valid Orbit command inventory");
    let orbit = example
        .split_once(" && ")
        .map_or(example, |(_, command)| command);
    let selector = if orbit.starts_with("orbit --root ") {
        "--root"
    } else if orbit.starts_with("ORBIT_ROOT=") {
        "ORBIT_ROOT"
    } else {
        assert!(orbit.starts_with("orbit "), "{orbit}");
        "bare"
    };
    let observed = json!({"role": role, "selector": selector, "example": example});
    assert_eq!(
        inventory[surface], observed,
        "orbit-command-inventory.json differs from the CLI fixture for {surface}"
    );
}
