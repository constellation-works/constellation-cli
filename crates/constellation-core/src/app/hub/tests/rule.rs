use constellation_store::contract::Tool;
#[cfg(unix)]
use std::ffi::OsString;
#[cfg(unix)]
use std::os::unix::ffi::OsStringExt;
use std::path::Path;
#[cfg(unix)]
use std::path::PathBuf;

use crate::app::hub::rule;

#[test]
fn tool_command_refuses_unrepresentable_orbit_scope_without_cd() {
    let workspace = Path::new("/work/workshop");
    let bad_scope = Path::new("/tmp/bad\0scope");
    let command = rule::tool_command(Tool::Orbit, workspace, "", Err(bad_scope));

    assert!(
        !command.contains("cd "),
        "Orbit refusal emitted cd first: `{command}`"
    );
    assert!(
        command.contains("Cannot render a POSIX shell command for path"),
        "expected refusal in `{command}`"
    );
    assert!(
        command.contains("bad\\0scope"),
        "expected scope path in `{command}`"
    );

    let scribe = rule::tool_command(Tool::Scribe, workspace, "", Err(bad_scope));
    assert_eq!(
        scribe,
        "scribe init --provider <claude-code|codex> --target /work/workshop"
    );
    let canon = rule::tool_command(Tool::Canon, workspace, "", Err(bad_scope));
    assert_eq!(
        canon,
        "cd /work/workshop && canon adopt <ids> --canon-url <url> && canon sync && canon check"
    );
}

#[test]
fn tool_command_refuses_unrepresentable_workspace_path_without_cd() {
    let bad_workspace = Path::new("/work/bad\0dir");
    let command = rule::tool_command(
        Tool::Orbit,
        bad_workspace,
        "",
        Ok("orbit workspace init --mcp"),
    );

    assert!(
        !command.contains("cd "),
        "Orbit refusal emitted cd first: `{command}`"
    );
    assert!(
        command.contains("bad\\0dir"),
        "expected workspace path in `{command}`"
    );
}

#[cfg(unix)]
#[test]
fn template_operands_refuses_non_utf8_hub_for_relative_source() {
    let hub = PathBuf::from(OsString::from_vec(b"/work/hub-\xff".to_vec()));
    let err = rule::template_operands(&hub, "./templates/demo", None, None).unwrap_err();
    assert!(
        err.contains("template add requires a UTF-8 source"),
        "unexpected error: {err}"
    );
    assert!(
        err.contains("hub-"),
        "expected hub path diagnostic in: {err}"
    );
}
