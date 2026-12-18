//! Integration coverage for pre-tag release-note verification.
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
    reason = "a test sets up fixture files and runs a copied gate script"
)]

mod support;

use std::fs;
use std::path::Path;

use support::CommandDeadline;
use support::script::copy_script;

const VERSION: &str = "1.2.3";

fn check_notes(
    temp: &cw_testkit::TempRoot,
    root: &Path,
    script: &Path,
    contents: &str,
) -> std::process::Output {
    let changelog = root.join("CHANGELOG.md");
    fs::write(&changelog, contents).unwrap();

    temp.command("bash")
        .arg(script)
        .arg(VERSION)
        .current_dir(root)
        .output_with_deadline()
        .unwrap()
}

#[test]
fn pre_tag_release_note_check_validates_the_target_section_without_release_state() {
    let temp = cw_testkit::TempRoot::new("CONSTELLATION").unwrap();
    let root = temp.path();
    let script = copy_script("check-release-notes.sh", root);
    copy_script("extract-release-note.py", root);

    let missing = check_notes(
        &temp,
        root,
        &script,
        "## 1.2.2 - 2026-12-17\n\nNotes for another version.\n",
    );
    let missing_stderr = String::from_utf8_lossy(&missing.stderr);
    assert_eq!(missing.status.code(), Some(1), "{missing_stderr}");
    assert!(
        missing_stderr.contains("no CHANGELOG.md section found for version 1.2.3"),
        "{missing_stderr}"
    );

    let empty = check_notes(&temp, root, &script, "## 1.2.3 - 2026-12-17\n\n## 1.2.4\n");
    let empty_stderr = String::from_utf8_lossy(&empty.stderr);
    assert_eq!(empty.status.code(), Some(1), "{empty_stderr}");
    assert!(
        empty_stderr.contains("CHANGELOG.md section for version 1.2.3 is empty"),
        "{empty_stderr}"
    );

    let too_long = format!("## 1.2.3\n\n{}", "x".repeat(125_000));
    let oversized = check_notes(&temp, root, &script, &too_long);
    let oversized_stderr = String::from_utf8_lossy(&oversized.stderr);
    assert_eq!(oversized.status.code(), Some(1), "{oversized_stderr}");
    assert!(
        oversized_stderr.contains("at or over the 125,000-character release notes limit"),
        "{oversized_stderr}"
    );

    let valid = check_notes(
        &temp,
        root,
        &script,
        "## 1.2.3 - 2026-12-17\n\nA valid release note.\n",
    );
    assert_eq!(
        valid.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&valid.stderr)
    );
    assert!(valid.stdout.is_empty(), "pre-tag check should be quiet");
}
