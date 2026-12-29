//! Integration coverage for the shared Rust layout check and local singular-name check.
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
use support::script::{copy_script, git, repo_root};

/// Source that breaches STD-12 R21, R22 and R26, one breach per marked line.
const STYLE_BREACHES: &str = "\
//! Breaches.

pub struct Gadget {
    id: u32,
}

const BETWEEN: u32 = 1;

impl Gadget {
    pub fn get(&self) -> u32 {
        self.id
    }

    pub fn new() -> Self {
        Self { id: BETWEEN }
    }
}

pub struct Widget {
    id: u32,
}

impl Widget {
    pub fn get(&self) -> u32 {
        self.id
    }

    pub fn set(&mut self, id: u32) {
        self.id = id;
    }

    pub fn into_id(self) -> u32 {
        self.id
    }

    pub fn with_id(mut self, id: u32) -> Self {
        self.id = id;
        self
    }
}

impl crate::Project for Widget {}

impl Default for Widget {
    fn default() -> Self {
        Self { id: 0 }
    }
}

mod inner {
    use super::super::Thing;

    // super::super in a comment is allowed.
    pub fn name() -> &'static str {
        \"super::super in a string is allowed\"
    }
}
";

/// Source that follows STD-12 R21, R22 and R26.
const STYLE_ALLOWED: &str = "\
//! Allowed forms.

pub struct Gadget {
    id: u32,
}

impl Gadget {
    const LIMIT: u32 = 3;

    pub fn new() -> Self {
        Self { id: Self::LIMIT }
    }

    fn private_new() -> Self {
        Self { id: 0 }
    }

    pub fn helper() -> u32 {
        0
    }

    pub fn with_id(mut self, id: u32) -> Self {
        self.id = id;
        self
    }

    pub fn get(&self) -> u32 {
        self.id
    }

    fn private_get(&self) -> u32 {
        self.id
    }

    pub fn set(&mut self, id: u32) {
        self.id = id;
    }

    pub fn into_id(self) -> u32 {
        self.id
    }
}

impl std::fmt::Debug for Gadget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(\"Gadget\")
    }
}

impl From<Gadget> for u32 {
    fn from(gadget: Gadget) -> Self {
        gadget.id
    }
}

impl From<Other> for Gadget {
    fn from(other: Other) -> Self {
        Self { id: other.0 }
    }
}

impl crate::Project for Gadget {}

pub struct Other(u32);

impl From<Other> for cw::Error {
    fn from(other: Other) -> Self {
        Self::new(other.0)
    }
}

mod inner {
    use crate::Thing;
    use super::Other;

    impl Other {
        pub fn new() -> Self {
            Self(0)
        }
    }
}
";

/// Source whose `mod` block follows STD-12@10 R12: consecutive declarations with no blank line
/// between them, and the block set off from the module documentation, the `use` items and the
/// items.
const MOD_BLOCK_ALLOWED: &str = "\
//! Module blocks.

mod alpha;
mod beta;
mod gamma;
#[cfg(test)]
mod tests;

use std::fmt;

pub fn run() {}
";

/// A run of `mod` declarations with a blank line inside it, which STD-12@10 R12 forbids.
const MOD_BLOCK_SPACED: &str = "\
//! Module blocks.

mod alpha;
mod beta;

mod gamma;

pub fn run() {}
";

/// An inline module is an item: it ends the run, so the blank lines around it are required.
const MOD_RUN_ENDED_BY_INLINE: &str = "\
//! Module blocks.

mod alpha;

mod beta {
    pub fn run() {}
}

mod gamma;
";

/// Source whose `mod` block runs into the `use` items; one line breaches STD-12 R12.
const MOD_BLOCK_INTO_USE: &str = "\
//! Module block into use.

mod alpha;
mod beta;
use std::fmt;

pub fn run() {}
";

/// Source whose `mod` block runs into an item; one line breaches STD-12 R12.
const MOD_BLOCK_INTO_ITEM: &str = "\
//! Module block into an item.

mod alpha;
mod beta;
pub fn run() {}
";

/// Source whose `use` items follow STD-12 R27, each of the four groups present.
const USE_GROUPS_ALLOWED: &str = "\
//! All four groups.

mod child;

use std::fmt;
use serde::Serialize;

use crate::Thing;
use child::Item;
use super::Other;

pub use child::Public;
pub(crate) use child::Crate;

#[cfg(feature = \"test-support\")]
pub use child::Support;

pub fn run() {}
";

/// Source whose `use` items follow STD-12 R27 with the inside, the re-export
/// and the test-support groups absent and then present in turn.
const USE_GROUPS_OMITTED: &str = "\
//! Omitted groups.

use crate::Thing;

#[cfg(feature = \"test-support\")]
pub use crate::Support;

pub fn run() {}
";

/// Run the shared STD-12 layout checker over a scratch repository holding
/// `source` as `src/lib.rs`: its exit code and standard output.
fn source_style(source: &str) -> (Option<i32>, String) {
    let temp = cw_testkit::TempRoot::new("CONSTELLATION").unwrap();
    let root = temp.path();
    let checker = repo_root().join("docs/standards/STD-12-source-style/checks/source_style.py");
    git(&temp, root, &["init", "-q"]);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/lib.rs"), source).unwrap();
    let out = temp
        .command("python3")
        .args(["-I", "-B"])
        .arg(checker)
        .current_dir(root)
        .output_with_deadline()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.is_empty(),
        "shared layout checker stderr should be empty: {stderr}"
    );
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
    )
}

/// Run the local singular-names gate over a scratch repository holding `files`:
/// its exit code, standard output, and standard error.
fn singular_names(files: &[(&str, &str)]) -> (Option<i32>, String, String) {
    let temp = cw_testkit::TempRoot::new("CONSTELLATION").unwrap();
    let root = temp.path();
    let script = copy_script("check-singular-names.sh", root);
    copy_script("check-source-style.py", root);
    git(&temp, root, &["init", "-q"]);
    for (path, content) in files {
        let full = root.join(path);
        fs::create_dir_all(full.parent().unwrap()).unwrap();
        fs::write(full, content).unwrap();
    }
    let out = temp.command(&script).output_with_deadline().unwrap();
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn check_source_style_names_each_adjacency_member_order_and_super_breach() {
    let (code, stdout) = source_style(STYLE_BREACHES);
    assert_eq!(code, Some(1), "{stdout}");
    for expected in [
        // An item between a type and its impl: the impl, not the type, is named.
        "STD-12 §R21 src/lib.rs:9: this impl of `Gadget` does not directly follow the type",
        // Members out of order: a constructor after a `&self` method.
        "STD-12 §R22 src/lib.rs:14: a constructor comes after a `&self` method",
        "STD-12 §R22 src/lib.rs:36: a `with_*` method comes after a method taking `self` by value",
        // A project trait impl above a standard-library one.
        "STD-12 §R21 src/lib.rs:44: impls of `Widget`: inherent, then standard-library traits",
        "STD-12 §R26 src/lib.rs:51: `super::super`: name the item from `crate::`",
    ] {
        assert!(stdout.contains(expected), "{expected}: {stdout}");
    }
    assert_eq!(
        stdout.matches("STD-12 §R26 ").count(),
        1,
        "a comment and a string naming the path are allowed: {stdout}"
    );
}

#[test]
fn check_source_style_accepts_adjacent_ordered_impls_and_one_level_of_super() {
    let (code, stdout) = source_style(STYLE_ALLOWED);
    assert_eq!(code, Some(0), "{stdout}");
    assert!(stdout.is_empty(), "{stdout}");
}

#[test]
fn check_source_style_reads_consecutive_mod_declarations_as_one_block() {
    let (code, stdout) = source_style(MOD_BLOCK_ALLOWED);
    assert_eq!(code, Some(0), "{stdout}");
    assert!(stdout.is_empty(), "{stdout}");
}

#[test]
fn check_source_style_rejects_a_blank_line_inside_a_run_of_mod_declarations() {
    let (code, stdout) = source_style(MOD_BLOCK_SPACED);
    assert_eq!(code, Some(1), "{stdout}");
    assert!(
        stdout.contains("STD-12 §R12 src/lib.rs:6: blank line inside a run of mod declarations"),
        "{stdout}"
    );
    assert_eq!(stdout.matches("STD-12 §R12 ").count(), 1, "{stdout}");
}

#[test]
fn check_source_style_ends_a_mod_run_at_an_inline_module() {
    let (code, stdout) = source_style(MOD_RUN_ENDED_BY_INLINE);
    assert_eq!(code, Some(0), "{stdout}");
    assert!(stdout.is_empty(), "{stdout}");
}

#[test]
fn check_source_style_rejects_a_mod_block_that_runs_into_a_use_or_an_item() {
    let (code, stdout) = source_style(MOD_BLOCK_INTO_USE);
    assert_eq!(code, Some(1), "{stdout}");
    assert!(
        stdout.contains("STD-12 §R12 src/lib.rs:5: no blank line before this use block"),
        "{stdout}"
    );
    assert_eq!(stdout.matches("STD-12 §R12 ").count(), 1, "{stdout}");

    let (code, stdout) = source_style(MOD_BLOCK_INTO_ITEM);
    assert_eq!(code, Some(1), "{stdout}");
    assert!(
        stdout.contains("STD-12 §R12 src/lib.rs:5: no blank line before this top-level item"),
        "{stdout}"
    );
    assert_eq!(stdout.matches("STD-12 §R12 ").count(), 1, "{stdout}");
}

#[test]
fn check_source_style_accepts_ordered_use_groups_with_absent_groups() {
    for source in [USE_GROUPS_ALLOWED, USE_GROUPS_OMITTED] {
        let (code, stdout) = source_style(source);
        assert_eq!(code, Some(0), "{stdout}");
        assert!(stdout.is_empty(), "{stdout}");
    }
}

#[test]
fn check_source_style_names_each_mixed_out_of_order_or_split_use_group() {
    let order =
        "the groups run outside the crate, inside the crate, re-exports, test-support re-exports";
    let test_support = "#[cfg(feature = \"test-support\")]\npub use crate::Support;\n";
    // Each case is a `use` block, the line in it that breaches and the diagnostic.
    for (block, line, message) in [
        (
            "use crate::Thing;\nuse std::fmt;\n".to_owned(),
            2,
            format!("outside-crate import follows inside-crate imports; {order}"),
        ),
        (
            "pub use crate::Thing;\n\nuse crate::Other;\n".to_owned(),
            3,
            format!("inside-crate import follows re-export imports; {order}"),
        ),
        (
            format!("{test_support}\npub use crate::Thing;\n"),
            4,
            format!("re-export import follows test-support re-export imports; {order}"),
        ),
        (
            "use std::fmt;\nuse crate::Thing;\n".to_owned(),
            2,
            "outside-crate and inside-crate imports share a run; \
             separate each group with a blank line"
                .to_owned(),
        ),
        (
            "use crate::Thing;\npub use crate::Other;\n".to_owned(),
            2,
            "inside-crate and re-export imports share a run; \
             separate each group with a blank line"
                .to_owned(),
        ),
        (
            format!("pub use crate::Thing;\n{test_support}"),
            2,
            "re-export and test-support re-export imports share a run; \
             separate each group with a blank line"
                .to_owned(),
        ),
        (
            "use std::io;\n\nuse std::fs;\n".to_owned(),
            3,
            "outside-crate imports are split by a blank line; one group is one run".to_owned(),
        ),
    ] {
        let (code, stdout) = source_style(&format!("//! Breach.\n\n{block}"));
        let expected = format!("STD-12 §R27 src/lib.rs:{}: {message}", line + 2);
        assert_eq!(code, Some(1), "{block}: {stdout}");
        assert!(stdout.contains(&expected), "{expected}: {stdout}");
        assert_eq!(
            stdout.matches("STD-12 §R27 ").count(),
            1,
            "{block}: {stdout}"
        );
    }
}

#[test]
fn check_singular_names_accepts_singular_and_allowed_names_and_skips_generated_files() {
    let (code, stdout, stderr) = singular_names(&[
        ("Cargo.toml", "[package]\nname = \"sample\"\n"),
        (
            "src/lib.rs",
            "//! Sample.\n\nmod status;\nmod widget;\n#[cfg(test)]\nmod tests;\n",
        ),
        ("src/status.rs", "//! Status.\n"),
        ("src/widget.rs", "//! Widget.\n"),
        ("src/widget/tests/mod.rs", "//! Unit tests.\n"),
        ("src/widgets.rs", "// @generated\npub struct Generated;\n"),
        ("tests/integration.rs", "//! Integration tests.\n"),
        ("examples/demo.rs", "fn main() {}\n"),
        ("benches/bench.rs", "fn main() {}\n"),
    ]);
    assert_eq!(code, Some(0), "stdout: {stdout}\nstderr: {stderr}");
    assert!(stderr.is_empty(), "{stderr}");
    assert!(stdout.contains("singular-names: ok"), "{stdout}");
}

#[test]
fn check_singular_names_rejects_plural_paths_and_attributed_mod_declarations() {
    let (code, _stdout, stderr) = singular_names(&[
        ("Cargo.toml", "[package]\nname = \"sample\"\n"),
        (
            "src/lib.rs",
            "//! Sample.\n\nmod widgets;\n#[path = \"helper.rs\"] mod helpers;\n",
        ),
        ("src/widgets.rs", "//! Widgets.\n"),
        ("src/gadgets/mod.rs", "//! Gadgets.\n"),
    ]);
    assert_eq!(code, Some(1), "{stderr}");
    for expected in [
        "src/lib.rs:3: R1: module `widgets`: name it in the singular",
        "src/lib.rs:4: R1: module `helpers`: name it in the singular",
        "src/widgets.rs: R1: name it in the singular",
        "src/gadgets/: R1: name it in the singular",
    ] {
        assert!(stderr.contains(expected), "{expected}: {stderr}");
    }
}

#[test]
fn check_source_style_python_refuses_removed_style_mode() {
    let temp = cw_testkit::TempRoot::new("CONSTELLATION").unwrap();
    let root = temp.path();
    let script = copy_script("check-source-style.py", root);
    let out = temp
        .command("python3")
        .args(["-I"])
        .arg(&script)
        .arg("style")
        .current_dir(root)
        .output_with_deadline()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(2), "{stderr}");
    assert!(stderr.contains("only `names` mode"), "{stderr}");
}
