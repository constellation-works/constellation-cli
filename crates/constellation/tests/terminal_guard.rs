//! Integration coverage for the terminal ownership script.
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
fn check_terminal_guard_ignores_import_examples_in_literals() {
    let temp = cw_testkit::TempRoot::new("CONSTELLATION").unwrap();
    let root = temp.path();
    let script = copy_script("check-terminal-guard.sh", root);
    let source_dir = root.join("crates/constellation/src");
    fs::create_dir_all(&source_dir).unwrap();
    let source = source_dir.join("examples.rs");
    fs::write(
        &source,
        r####"const EXAMPLE: &str = "/* use std::io::stdout; */";
const RAW: &str = r###"// use std::io::stderr;
use std::io::stdout;"###;
const BYTES: &[u8] = b"use std::io::stderr;";
"####,
    )
    .unwrap();
    let out = temp.command(&script).output_with_deadline().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    fs::write(
        &source,
        "use std::io::{stdout, stderr};\nconst COLOR: &str = \"NO_COLOR\";\n",
    )
    .unwrap();
    let out = temp.command(&script).output_with_deadline().unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("examples.rs:1:"), "{stderr}");
    assert!(stderr.contains("examples.rs:2:"), "{stderr}");
}

#[test]
fn check_terminal_guard_catches_imported_stdout_and_stderr() {
    let temp = cw_testkit::TempRoot::new("CONSTELLATION").unwrap();
    let root = temp.path();
    let script = copy_script("check-terminal-guard.sh", root);

    fs::create_dir_all(root.join("crates/constellation/src")).unwrap();
    fs::write(
        root.join("crates/constellation/src/cli.rs"),
        "use std::io::{Write, stdout};\nfn write_out() { let _ = stdout(); }\n",
    )
    .unwrap();
    fs::write(
        root.join("crates/constellation/src/error.rs"),
        "use std::io::{stderr as err_stream};\nfn write_err() { let _ = err_stream(); }\n",
    )
    .unwrap();

    let out = temp.command(&script).output_with_deadline().unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains("crates/constellation/src/cli.rs"),
        "expected cli.rs in {stderr}"
    );
    assert!(
        stderr.contains("crates/constellation/src/error.rs"),
        "expected error.rs in {stderr}"
    );
}

#[test]
fn check_terminal_guard_preserves_rust_literals_while_stripping_comments() {
    let temp = cw_testkit::TempRoot::new("CONSTELLATION").unwrap();
    let root = temp.path();
    let script = copy_script("check-terminal-guard.sh", root);
    let source_dir = root.join("crates/constellation/src");
    fs::create_dir_all(&source_dir).unwrap();

    let fixtures = [
        (
            "plain_block.rs",
            r##"const GLOB: &str = "/*";
use std::io::stdout;
const COLOR: &str = "NO_COLOR";
"##,
        ),
        (
            "plain_url.rs",
            r##"const URL: &str = "https://example.com"; const COLOR: &str = "NO_COLOR";
"##,
        ),
        (
            "raw_block.rs",
            r####"const GLOB: &str = r###"/*"###;
use std::io::stderr;
"####,
        ),
        (
            "byte_url.rs",
            r##"const URL: &[u8] = b"https://example.com"; const COLOR: &str = "NO_COLOR";
"##,
        ),
        (
            "raw_byte_block.rs",
            r####"const GLOB: &[u8] = br##"/*"##;
use std::io::stdout;
"####,
        ),
        (
            "char_quote.rs",
            r##"const QUOTE: char = '"';
use std::io::stdout;
"##,
        ),
        (
            "byte_char_quote.rs",
            r##"const QUOTE: u8 = b'"';
use std::io::stderr;
"##,
        ),
        (
            "comments.rs",
            "// \"NO_COLOR\" and use std::io::stdout;\n/* \"TERM\" */\n",
        ),
    ];
    for (name, source) in fixtures {
        fs::write(source_dir.join(name), source).unwrap();
    }

    let out = temp.command(&script).output_with_deadline().unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{stderr}");
    for name in [
        "plain_block.rs",
        "plain_url.rs",
        "raw_block.rs",
        "byte_url.rs",
        "raw_byte_block.rs",
        "char_quote.rs",
        "byte_char_quote.rs",
    ] {
        assert!(stderr.contains(name), "expected {name} in {stderr}");
    }
    assert!(
        stderr.contains("plain_block.rs:2:use std::io::stdout;"),
        "expected stdout import after the plain block marker in {stderr}"
    );
    assert!(
        stderr.contains("plain_block.rs:3:const COLOR: &str = \"NO_COLOR\";"),
        "expected NO_COLOR after the plain block marker in {stderr}"
    );
    assert!(
        stderr.lines().any(|line| {
            line.contains("plain_url.rs:1:")
                && line.contains("\"https://example.com\"")
                && line.contains("\"NO_COLOR\"")
        }),
        "expected NO_COLOR after the same-line URL in {stderr}"
    );
    assert!(
        !stderr.contains("comments.rs"),
        "comments must remain ignored: {stderr}"
    );
}
