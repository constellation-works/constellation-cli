//! Structured examples shared by the scoped Orbit fixtures and build notes.

use constellation_core::next::shell_quote;
use cw_testkit::Goldens;
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Debug, PartialEq, Eq, Serialize)]
struct Observation {
    role: &'static str,
    selector: &'static str,
    example: String,
}

/// All observations for one integration test binary, in stable row order.
#[derive(Default)]
pub(crate) struct Inventory(BTreeMap<&'static str, Observation>);

impl Inventory {
    /// Record a normalized command and require repeated observations to agree.
    #[track_caller]
    pub(crate) fn record(&mut self, surface: &'static str, role: &'static str, example: &str) {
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
        let observed = Observation {
            role,
            selector,
            example: example.to_owned(),
        };
        if let Some(previous) = self.0.get(surface) {
            assert_eq!(
                previous, &observed,
                "conflicting observations for {surface}"
            );
        } else {
            self.0.insert(surface, observed);
        }
    }
}

/// Replace a fixture path's whole shell spelling after checking its selection.
pub(crate) fn normalize_path(example: &str, path: &Path, placeholder: &str) -> String {
    let word = shell_quote(path.to_str().expect("UTF-8 fixture path"));
    assert_eq!(example.matches(&word).count(), 1, "{example}");
    example.replace(&word, placeholder)
}

/// Compare the whole inventory for a test binary, or regenerate its golden.
#[track_caller]
pub(crate) fn check(fixture: &str, inventory: &Inventory) {
    let actual = serde_json::to_string_pretty(&inventory.0).expect("serialize Orbit inventory");
    let goldens = Goldens::new(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/goldens"));
    goldens.assert(
        format!("output/orbit-command-inventory/{fixture}.json"),
        &format!("{actual}\n"),
    );
}
