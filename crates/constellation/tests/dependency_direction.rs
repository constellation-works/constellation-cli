//! Integration coverage for the app boundary in the dependency-direction script:
//! an app calls a sibling app only through the exports of its `mod.rs`.
#![cfg_attr(
    test,
    allow(
        clippy::expect_used,
        clippy::unwrap_used,
        reason = "integration tests assert fixture setup"
    )
)]
#![cfg(unix)]
#![expect(
    clippy::disallowed_methods,
    reason = "a test sets up fixture files and runs the built binary; production code may not"
)]

mod support;

use cw_testkit::TempRoot;
use std::fs;
use std::path::{Path, PathBuf};

use support::CommandDeadline;
use support::script::{copy_script, isolated_path};

/// What the script says when an app names a sibling app's submodule.
const BOUNDARY: &str = "reaches into a submodule of the beta app";

/// The `constellation-core` app tree of the fixture workspace.
fn apps(root: &Path) -> PathBuf {
    root.join("crates/constellation-core/src/app")
}

/// A one-crate workspace named like the real core, with a `beta` app that has a
/// `rule` submodule and re-exports `Item`, and an `alpha` app whose `run.rs`
/// each case writes.
fn workspace(temp: &TempRoot) {
    let root = temp.path();
    copy_script("check-dependency-direction.sh", root);
    copy_script("check-module-cycles.sh", root);
    fs::write(
        root.join("Cargo.toml"),
        "[workspace]\nmembers = [\"crates/constellation-core\"]\nresolver = \"2\"\n",
    )
    .unwrap();
    let krate = root.join("crates/constellation-core");
    fs::create_dir_all(krate.join("src")).unwrap();
    fs::write(
        krate.join("Cargo.toml"),
        "[package]\nname = \"constellation-core\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .unwrap();
    fs::write(krate.join("src/lib.rs"), "//! Core.\npub mod app;\n").unwrap();
    // The script insists on the store's one ordered list of schema steps.
    let schema = root.join("crates/constellation-store/src/driver/sqlite/schema");
    fs::create_dir_all(&schema).unwrap();
    fs::write(schema.join("mod.rs"), "//! Schema.\n").unwrap();
    let app = apps(root);
    fs::create_dir_all(app.join("alpha")).unwrap();
    fs::create_dir_all(app.join("beta")).unwrap();
    fs::write(
        app.join("mod.rs"),
        "//! Apps.\npub mod alpha;\npub mod beta;\n",
    )
    .unwrap();
    let exec = "//! App.\nmod run;\nfn exec() { cw_app::exec::<App>(); }\n";
    fs::write(app.join("alpha/mod.rs"), exec).unwrap();
    fs::write(
        app.join("beta/mod.rs"),
        "//! App.\npub mod rule;\npub use rule::Item;\nfn exec() { cw_app::exec::<App>(); }\n",
    )
    .unwrap();
    fs::write(app.join("beta/rule.rs"), "//! Rule.\npub struct Item;\n").unwrap();
}

/// Run the script in the fixture and return its exit code and stderr.
fn check(temp: &TempRoot) -> (Option<i32>, String) {
    let out = temp
        .command(temp.path().join("scripts/check-dependency-direction.sh"))
        .env("PATH", isolated_path(temp))
        .output_with_deadline()
        .unwrap();
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// Write `alpha_source` as the `alpha` app's flow and run the script.
fn run_with(temp: &TempRoot, alpha_source: &str) -> (Option<i32>, String) {
    fs::write(
        apps(temp.path()).join("alpha/mod.rs"),
        "//! App.\nmod run;\nfn exec() { cw_app::exec::<App>(); }\n",
    )
    .unwrap();
    let nested = apps(temp.path()).join("alpha/sub");
    fs::create_dir_all(&nested).unwrap();
    fs::write(
        nested.join("mod.rs"),
        "use super::super::super::beta::Item;\n",
    )
    .unwrap();
    fs::write(apps(temp.path()).join("alpha/run.rs"), alpha_source).unwrap();
    check(temp)
}

/// Write `alpha_source` into the alpha app's `mod.rs` and run the script.
fn run_mod_with(temp: &TempRoot, alpha_source: &str) -> (Option<i32>, String) {
    fs::write(
        apps(temp.path()).join("alpha/run.rs"),
        "use crate::app::beta::Item;\n",
    )
    .unwrap();
    let nested = apps(temp.path()).join("alpha/sub");
    fs::create_dir_all(&nested).unwrap();
    fs::write(
        nested.join("mod.rs"),
        "use super::super::super::beta::Item;\n",
    )
    .unwrap();
    let source =
        format!("//! App.\nmod run;\nfn exec() {{ cw_app::exec::<App>(); }}\n{alpha_source}");
    fs::write(apps(temp.path()).join("alpha/mod.rs"), source).unwrap();
    check(temp)
}

/// Write `alpha_source` into a nested alpha module and run the script.
fn run_nested_with(temp: &TempRoot, alpha_source: &str) -> (Option<i32>, String) {
    fs::write(
        apps(temp.path()).join("alpha/mod.rs"),
        "//! App.\nmod run;\nfn exec() { cw_app::exec::<App>(); }\n",
    )
    .unwrap();
    fs::write(
        apps(temp.path()).join("alpha/run.rs"),
        "use crate::app::beta::Item;\n",
    )
    .unwrap();
    let nested = apps(temp.path()).join("alpha/sub");
    fs::create_dir_all(&nested).unwrap();
    fs::write(nested.join("mod.rs"), alpha_source).unwrap();
    check(temp)
}

// One fixture and one script copy for every case: copying the script once per
// test races a sibling test's `exec` of its own copy ("Text file busy").
#[test]
fn apps_call_siblings_only_through_mod_rs() {
    let temp = TempRoot::new("CONSTELLATION").unwrap();
    workspace(&temp);

    for source in [
        "use crate::app::beta::Item;\n",
        "use crate::app::beta::{self, Item};\n",
        "use crate::app::beta;\nfn f() { let _ = beta::Item; }\n",
        "use super::run;\n",
    ] {
        let (code, stderr) = run_with(&temp, source);
        assert_eq!(code, Some(0), "accepts {source}: {stderr}");
    }

    for source in [
        // Direct path.
        "pub fn f() { let _ = crate::app::beta::rule::Item; }\n",
        "use crate::app::beta::rule::Item;\n",
        "use crate::app::beta::rule;\n",
        "use crate::app::beta;\nfn f() { let _ = beta::rule::Item; }\n",
        // Grouped import.
        "use crate::app::beta::{self, rule};\n",
        "use crate::app::beta::{\n    Item,\n    rule::Other,\n};\n",
    ] {
        let (code, stderr) = run_with(&temp, source);
        assert_eq!(code, Some(1), "rejects {source}: {stderr}");
        assert!(stderr.contains(BOUNDARY), "rejects {source}: {stderr}");
    }

    // The app root can use the sibling's re-exports through `super`, but may
    // not reach into its submodules or hide the sibling path in a group.
    let (code, stderr) = run_with(&temp, "use crate::app::beta::Item;\n");
    assert_eq!(code, Some(0), "{stderr}");
    for source in ["use super::beta::Item;\n", "use super::beta::{Item};\n"] {
        let (code, stderr) = run_mod_with(&temp, source);
        assert_eq!(code, Some(0), "accepts {source}: {stderr}");
    }

    for source in [
        "use super::beta::rule::Item;\n",
        "use super::beta::{self, rule};\n",
        "use super::{beta};\n",
    ] {
        let (code, stderr) = run_mod_with(&temp, source);
        assert_eq!(code, Some(1), "rejects {source}: {stderr}");
        assert!(stderr.contains(BOUNDARY), "rejects {source}: {stderr}");
    }

    // In a nested module, three `super` hops name the app directory.
    for source in [
        "use super::super::super::beta::rule::Item;\n",
        "use super::super::super::beta::{self, rule};\n",
        "use super::super::super::{beta};\n",
    ] {
        let (code, stderr) = run_nested_with(&temp, source);
        assert_eq!(code, Some(1), "rejects {source}: {stderr}");
        assert!(stderr.contains(BOUNDARY), "rejects {source}: {stderr}");
    }

    // An app-level group would hide the sibling's path from the checks.
    let (code, stderr) = run_with(&temp, "use crate::app::{beta};\n");
    assert_eq!(code, Some(1), "{stderr}");
    assert!(
        stderr.contains("import each sibling app on its own path"),
        "{stderr}"
    );

    // Test code is not scanned.
    let (code, stderr) = run_nested_with(&temp, "use super::super::super::beta::Item;\n");
    assert_eq!(code, Some(0), "{stderr}");
    let tests = apps(temp.path()).join("alpha/tests");
    fs::create_dir_all(&tests).unwrap();
    fs::write(tests.join("run.rs"), "use crate::app::beta::rule::Item;\n").unwrap();
    let (code, stderr) = run_mod_with(&temp, "use super::beta::Item;\n");
    assert_eq!(code, Some(0), "{stderr}");
    let (code, stderr) = run_with(&temp, "use crate::app::beta::Item;\n");
    assert_eq!(code, Some(0), "{stderr}");
}
