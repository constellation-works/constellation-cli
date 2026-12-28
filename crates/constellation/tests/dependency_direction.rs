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
        "//! App.\nmod run;\nmod sub;\nfn exec() { cw_app::exec::<App>(); }\n",
    )
    .unwrap();
    let nested = apps(temp.path()).join("alpha/sub");
    fs::create_dir_all(&nested).unwrap();
    fs::write(
        nested.join("mod.rs"),
        "mod inner;\nuse super::super::beta::Item;\n",
    )
    .unwrap();
    fs::write(
        nested.join("inner.rs"),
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
        "mod inner;\nuse super::super::beta::Item;\n",
    )
    .unwrap();
    fs::write(
        nested.join("inner.rs"),
        "use super::super::super::beta::Item;\n",
    )
    .unwrap();
    let source = format!(
        "//! App.\nmod run;\nmod sub;\nfn exec() {{ cw_app::exec::<App>(); }}\n{alpha_source}"
    );
    fs::write(apps(temp.path()).join("alpha/mod.rs"), source).unwrap();
    check(temp)
}

/// Write `alpha_source` into `alpha/sub/mod.rs` (depth 2 below `app`) and run the script.
fn run_sub_mod_with(temp: &TempRoot, alpha_source: &str) -> (Option<i32>, String) {
    fs::write(
        apps(temp.path()).join("alpha/mod.rs"),
        "//! App.\nmod run;\nmod sub;\nfn exec() { cw_app::exec::<App>(); }\n",
    )
    .unwrap();
    fs::write(
        apps(temp.path()).join("alpha/run.rs"),
        "use crate::app::beta::Item;\n",
    )
    .unwrap();
    let nested = apps(temp.path()).join("alpha/sub");
    fs::create_dir_all(&nested).unwrap();
    fs::write(nested.join("mod.rs"), format!("mod inner;\n{alpha_source}")).unwrap();
    fs::write(
        nested.join("inner.rs"),
        "use super::super::super::beta::Item;\n",
    )
    .unwrap();
    check(temp)
}

/// Write `alpha_source` into `alpha/sub/inner.rs` (depth 3 below `app`) and run the script.
fn run_nested_with(temp: &TempRoot, alpha_source: &str) -> (Option<i32>, String) {
    fs::write(
        apps(temp.path()).join("alpha/mod.rs"),
        "//! App.\nmod run;\nmod sub;\nfn exec() { cw_app::exec::<App>(); }\n",
    )
    .unwrap();
    fs::write(
        apps(temp.path()).join("alpha/run.rs"),
        "use crate::app::beta::Item;\n",
    )
    .unwrap();
    let nested = apps(temp.path()).join("alpha/sub");
    fs::create_dir_all(&nested).unwrap();
    fs::write(
        nested.join("mod.rs"),
        "mod inner;\nuse super::super::beta::Item;\n",
    )
    .unwrap();
    fs::write(nested.join("inner.rs"), alpha_source).unwrap();
    check(temp)
}

/// Write a local `alpha/beta/rule.rs`, put `mod_source` into `alpha/mod.rs`,
/// and put `deep_source` into `alpha/level/deep/inner.rs` (depth 4 below `app`).
fn run_local_beta_with(
    temp: &TempRoot,
    mod_source: &str,
    deep_source: &str,
) -> (Option<i32>, String) {
    let alpha = apps(temp.path()).join("alpha");
    let local_beta = alpha.join("beta");
    let deep = alpha.join("level/deep");
    fs::create_dir_all(&local_beta).unwrap();
    fs::create_dir_all(&deep).unwrap();
    fs::write(
        local_beta.join("mod.rs"),
        "pub mod rule;\npub use rule::Item;\n",
    )
    .unwrap();
    fs::write(local_beta.join("rule.rs"), "pub struct Item;\n").unwrap();
    fs::write(alpha.join("level/mod.rs"), "pub mod deep;\n").unwrap();
    fs::write(deep.join("mod.rs"), "pub mod inner;\n").unwrap();
    fs::write(deep.join("inner.rs"), deep_source).unwrap();
    let source = format!(
        "//! App.\npub mod beta;\npub mod level;\nmod run;\nfn exec() {{ cw_app::exec::<App>(); }}\n{mod_source}"
    );
    fs::write(alpha.join("mod.rs"), source).unwrap();
    fs::write(alpha.join("run.rs"), "use crate::app::beta::Item;\n").unwrap();
    check(temp)
}

/// Plant sources in the `hub` and `plugin` apps: they may call the `tool`
/// app's helpers, but not spell Orbit's environment or `--root` themselves.
fn check_orbit_addressing_stays_in_tool(temp: &TempRoot) {
    let exec = "//! App.\nmod orbit;\nfn exec() { cw_app::exec::<App>(); }\n";
    for app in ["hub", "plugin"] {
        let dir = apps(temp.path()).join(app);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("mod.rs"), exec).unwrap();
        let source = dir.join("orbit.rs");

        let accepted = concat!(
            "//! Orbit.\n",
            "// Prints `orbit --root <dir>` through the lower app.\n",
            "fn f() { let _ = crate::app::tool::orbit_command(None, \"init\"); }\n",
            "fn g(root: &str) { let _ = format!(\"ORBIT_ROOT={root} orbit init\"); }\n",
        );
        fs::write(&source, accepted).unwrap();
        let (code, stderr) = check(temp);
        assert_eq!(code, Some(0), "accepts in {app}: {stderr}");

        for rejected in [
            "fn f(call: Call) { call.env(ORBIT_ROOT.name_for(APP), \"/r\"); }\n",
            "fn f(root: &str) { let _ = format!(\"orbit --root {root} init\"); }\n",
        ] {
            fs::write(&source, rejected).unwrap();
            let (code, stderr) = check(temp);
            assert_eq!(code, Some(1), "rejects in {app}: {rejected}: {stderr}");
            assert!(
                stderr.contains("how Orbit is addressed is app::tool's"),
                "rejects in {app}: {rejected}: {stderr}"
            );
        }
        fs::remove_dir_all(&dir).unwrap();
    }
}

// One fixture and one script copy for every case: copying the script once per
// test races a sibling test's `exec` of its own copy ("Text file busy").
#[test]
fn apps_call_siblings_only_through_mod_rs() {
    let temp = TempRoot::new("CONSTELLATION").unwrap();
    workspace(&temp);
    check_orbit_addressing_stays_in_tool(&temp);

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

    // Calling a re-exported function that shares a submodule name is allowed.
    let (code, stderr) = run_with(&temp, "fn f() { let _ = crate::app::beta::rule(); }\n");
    assert_eq!(code, Some(0), "{stderr}");

    // A cross-app submodule path as a turbofish type argument is still a
    // submodule path, in first and later argument positions and through a
    // qualified method.
    for source in [
        "fn f() { let _ = parse::<crate::app::beta::rule::Item>(); }\n",
        "fn f() { let _ = parse::<crate::app::beta::rule::Item, u8>(); }\n",
        "fn f() { let _ = parse::<u8, crate::app::beta::rule::Item>(); }\n",
        "fn f() { let _ = parse::<Vec<crate::app::beta::rule::Item>>(); }\n",
        "fn f() { let _ = S::method::<crate::app::beta::rule::Item>(); }\n",
        "use crate::app::beta;\nfn f() { let _ = parse::<beta::rule::Item>(); }\n",
        // A turbofish argument to an allowed re-export call is still checked.
        "fn f() { let _ = crate::app::beta::rule::<crate::app::beta::rule::Item>(); }\n",
        "use crate::app::beta;\nfn f() { let _ = beta::rule::<beta::rule::Item>(); }\n",
    ] {
        let (code, stderr) = run_with(&temp, source);
        assert_eq!(code, Some(1), "rejects {source}: {stderr}");
        assert!(stderr.contains(BOUNDARY), "rejects {source}: {stderr}");
    }

    // Sibling re-exports as turbofish type arguments, and calling a
    // re-exported function with turbofish arguments, remain allowed.
    for source in [
        "fn f() { let _ = parse::<crate::app::beta::Item>(); }\n",
        "fn f() { let _ = parse::<crate::app::beta::Item, u8>(); }\n",
        "fn f() { let _ = crate::app::beta::rule::<String>(); }\n",
        "fn f() { let _ = crate::app::beta::rule::<Vec<String>>(); }\n",
        "use crate::app::beta;\nfn f() { let _ = beta::rule::<String>(); }\n",
    ] {
        let (code, stderr) = run_with(&temp, source);
        assert_eq!(code, Some(0), "accepts {source}: {stderr}");
    }

    // The same turbofish forms through `super`, resolved against the file's
    // module depth.
    for source in [
        "fn f() { let _ = parse::<super::beta::rule::Item>(); }\n",
        "fn f() { let _ = parse::<crate::app::beta::rule::Item>(); }\n",
    ] {
        let (code, stderr) = run_mod_with(&temp, source);
        assert_eq!(code, Some(1), "rejects {source}: {stderr}");
        assert!(stderr.contains(BOUNDARY), "rejects {source}: {stderr}");
    }
    for source in [
        "fn f() { let _ = parse::<super::beta::Item>(); }\n",
        "fn f() { let _ = super::beta::rule::<String>(); }\n",
    ] {
        let (code, stderr) = run_mod_with(&temp, source);
        assert_eq!(code, Some(0), "accepts {source}: {stderr}");
    }
    let source = "fn f() { let _ = parse::<super::super::beta::rule::Item>(); }\n";
    let (code, stderr) = run_sub_mod_with(&temp, source);
    assert_eq!(code, Some(1), "rejects {source}: {stderr}");
    assert!(stderr.contains(BOUNDARY), "rejects {source}: {stderr}");
    let (code, stderr) = run_sub_mod_with(
        &temp,
        "fn f() { let _ = parse::<super::beta::rule::Item>(); }\n",
    );
    assert_eq!(code, Some(0), "accepts same-app turbofish path: {stderr}");
    let (code, stderr) = run_nested_with(
        &temp,
        "fn f() { let _ = parse::<super::super::super::beta::rule::Item>(); }\n",
    );
    assert_eq!(code, Some(1), "rejects nested turbofish path: {stderr}");
    assert!(
        stderr.contains(BOUNDARY),
        "rejects nested turbofish path: {stderr}"
    );

    // In `alpha/sub/mod.rs`, two `super` hops name the app directory, while
    // three hops reach above `app`.
    for source in [
        "use super::super::beta::Item;\n",
        "use super::beta::rule::Item;\n",
    ] {
        let (code, stderr) = run_sub_mod_with(&temp, source);
        assert_eq!(code, Some(0), "accepts {source}: {stderr}");
    }
    for source in [
        "use super::super::beta::rule::Item;\n",
        "use super::super::beta::{self, rule};\n",
        "use super::super::{beta};\n",
    ] {
        let (code, stderr) = run_sub_mod_with(&temp, source);
        assert_eq!(code, Some(1), "rejects {source}: {stderr}");
        assert!(stderr.contains(BOUNDARY), "rejects {source}: {stderr}");
    }

    // In `alpha/sub/inner.rs`, three `super` hops name the app directory.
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
    let (code, stderr) = run_with(&temp, "use super::super::{beta};\n");
    assert_eq!(code, Some(1), "{stderr}");
    assert!(stderr.contains(BOUNDARY), "{stderr}");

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

    // Same-app `super` paths are accepted even when a local module shares a
    // sibling app's name, while paths that actually reach the sibling app are
    // still rejected unless they use its re-exports.
    let (code, stderr) = run_local_beta_with(
        &temp,
        "pub mod child {\n    pub use super::beta::rule::Item;\n    pub use super::{beta};\n}\n",
        "pub use super::super::super::beta::{rule};\npub use super::super::super::beta::rule::Item;\npub use super::super::{beta};\n",
    );
    assert_eq!(code, Some(0), "accepts same-app super paths: {stderr}");

    // Sibling re-exports remain allowed from both the inline child and the deeper module.
    let (code, stderr) = run_local_beta_with(
        &temp,
        "pub mod child {\n    pub use super::super::beta::Item;\n}\npub use super::beta::Item;\n",
        "pub use super::super::super::super::beta::Item;\n",
    );
    assert_eq!(code, Some(0), "accepts sibling re-exports: {stderr}");

    // Genuine cross-app submodule paths inside an inline child are still rejected.
    for mod_source in [
        "pub mod child {\n    pub use super::super::beta::rule::Item;\n}\n",
        "pub mod child {\n    pub use super::super::beta::{self, rule};\n}\n",
        "pub mod child {\n    pub use super::super::{beta};\n}\n",
        "pub mod child {\n    pub use super::beta::rule::Item;\n}\npub use super::beta::rule::Item;\n",
        "pub mod outer {\n    pub mod inner {\n        pub use super::super::super::beta::rule::Item;\n    }\n}\n",
    ] {
        let (code, stderr) = run_local_beta_with(&temp, mod_source, "");
        assert_eq!(code, Some(1), "rejects {mod_source}: {stderr}");
        assert!(stderr.contains(BOUNDARY), "rejects {mod_source}: {stderr}");
    }

    // Deeper nested inline module staying within `alpha` is allowed.
    let (code, stderr) = run_local_beta_with(
        &temp,
        "pub mod outer {\n    pub mod inner {\n        pub use super::super::beta::rule::Item;\n    }\n}\n",
        "",
    );
    assert_eq!(
        code,
        Some(0),
        "accepts nested inline same-app path: {stderr}"
    );

    // Genuine cross-app submodule paths from `alpha/level/deep/inner.rs`
    // (4 hops) are still rejected.
    for deep_source in [
        "pub use super::super::super::super::beta::rule::Item;\n",
        "pub use super::super::super::super::beta::{self, rule};\n",
        "pub use super::super::super::super::{beta};\n",
    ] {
        let (code, stderr) = run_local_beta_with(&temp, "", deep_source);
        assert_eq!(code, Some(1), "rejects {deep_source}: {stderr}");
        assert!(stderr.contains(BOUNDARY), "rejects {deep_source}: {stderr}");
    }
}
