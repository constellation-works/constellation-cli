//! Integration coverage for the module-cycle script.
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

use std::fs;

use support::CommandDeadline;
use support::script::copy_script;

#[test]
fn check_module_cycles_catches_grouped_imports_and_deep_sibling_cycles() {
    let temp = cw_testkit::TempRoot::new("CONSTELLATION").unwrap();
    let root = temp.path();
    let script = copy_script("check-module-cycles.sh", root);

    let src = root.join("crates/demo/src");
    fs::create_dir_all(src.join("driver/sqlite")).unwrap();
    fs::write(
        src.join("lib.rs"),
        "//! Demo.\nmod alpha;\nmod beta;\nmod driver;\nmod gamma;\n",
    )
    .unwrap();
    // Grouped import cycle at top level.
    fs::write(src.join("alpha.rs"), "use crate::{beta, gamma};\n").unwrap();
    fs::write(src.join("beta.rs"), "use crate::alpha::Item;\n").unwrap();
    fs::write(src.join("gamma.rs"), "//! Leaf.\n").unwrap();
    // Third-level sibling cycle under driver/sqlite/.
    fs::write(src.join("driver/mod.rs"), "mod sqlite;\n").unwrap();
    fs::write(
        src.join("driver/sqlite/mod.rs"),
        "mod first;\nmod second;\n",
    )
    .unwrap();
    fs::write(
        src.join("driver/sqlite/first.rs"),
        "use super::second::Row;\n",
    )
    .unwrap();
    fs::write(
        src.join("driver/sqlite/second.rs"),
        "use crate::driver::sqlite::{first};\n",
    )
    .unwrap();

    let out = temp.command(&script).output_with_deadline().unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{stderr}");
    for expected in [
        "demo: top-level modules: alpha -> beta -> alpha",
        "demo: modules of driver/sqlite/: first -> second -> first",
    ] {
        assert!(stderr.contains(expected), "{expected}: {stderr}");
    }
}

#[test]
fn check_module_cycles_catches_cycles_after_char_and_byte_literals() {
    let temp = cw_testkit::TempRoot::new("CONSTELLATION").unwrap();
    let root = temp.path();
    let script = copy_script("check-module-cycles.sh", root);
    let src = root.join("crates/demo/src");
    fs::create_dir_all(&src).unwrap();
    fs::write(src.join("lib.rs"), "mod a; mod b;\n").unwrap();
    fs::write(
        src.join("a.rs"),
        r#"pub const Q: char = '\"'; pub const BYTE_Q: u8 = b'\"'; pub fn f() { crate::b::g(); }"#,
    )
    .unwrap();
    fs::write(
        src.join("b.rs"),
        "use crate::a::Q; pub fn g() { let _ = Q; }\n",
    )
    .unwrap();

    let out = temp.command(&script).output_with_deadline().unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains("demo: top-level modules: a -> b -> a"),
        "{stderr}"
    );
}

#[test]
fn check_module_cycles_resolves_root_reexports() {
    let temp = cw_testkit::TempRoot::new("CONSTELLATION").unwrap();
    let root = temp.path();
    let script = copy_script("check-module-cycles.sh", root);
    let src = root.join("crates/demo/src");
    fs::create_dir_all(&src).unwrap();
    fs::write(
        src.join("lib.rs"),
        "mod alpha; mod beta; pub use beta::{Item as Alias};\n",
    )
    .unwrap();
    fs::write(src.join("alpha.rs"), "use crate::Alias;\n").unwrap();
    fs::write(src.join("beta.rs"), "use crate::alpha::Other;\n").unwrap();
    let out = temp.command(&script).output_with_deadline().unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("alpha -> beta -> alpha"), "{stderr}");
    fs::write(src.join("beta.rs"), "pub struct Item;\n").unwrap();
    let out = temp.command(&script).output_with_deadline().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
