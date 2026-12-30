#![expect(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "test writes an executable orbit shim into its isolated TempRoot"
)]

use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::app::tool::{orbit_command, try_orbit_command};
use crate::next::{render_path_command, shell_quote_path};

#[test]
fn shell_quote_path_preserves_non_utf8_bytes_through_sh() {
    let temp = cw_testkit::TempRoot::new("CONSTELLATION").unwrap();
    let spellings: [Vec<u8>; 5] = [
        b"/tmp/team's registry".to_vec(),
        b"/tmp/registry-\xff".to_vec(),
        b"/tmp/caf\xc3\xa9 team's-\xff\x80 registry".to_vec(),
        b"/tmp/\xff-registry".to_vec(),
        b"/tmp/registry-\xe2\x82".to_vec(),
    ];
    for raw in spellings {
        let path = PathBuf::from(OsString::from_vec(raw.clone()));
        let cmd = orbit_command(Some(&path), "plugin add '/tmp/staged'");
        assert!(!cmd.contains('\u{fffd}'), "lossy command: {cmd}");
        let script = format!("set -- {cmd}; printf '%s\\0' \"$@\"");
        let mut command = temp.command("/bin/sh");
        command.args(["-c", &script]);
        let outcome = cw_supervise::Run::new(command, Duration::from_secs(10))
            .stdout(cw_supervise::Cap::truncate(64 << 10))
            .stderr(cw_supervise::Cap::truncate(64 << 10))
            .run()
            .unwrap();
        assert!(
            matches!(outcome.end, cw_supervise::End::Exited(status) if status.success()),
            "sh failed for `{cmd}`: {:?}\n{}",
            outcome.end,
            String::from_utf8_lossy(&outcome.stderr.bytes)
        );
        assert!(
            outcome.stderr.bytes.is_empty(),
            "unexpected stderr for `{cmd}`: {}",
            String::from_utf8_lossy(&outcome.stderr.bytes)
        );
        let mut words: Vec<Vec<u8>> = outcome
            .stdout
            .bytes
            .split(|byte| *byte == 0)
            .map(<[u8]>::to_vec)
            .collect();
        assert_eq!(words.pop(), Some(Vec::new()), "trailing NUL for `{cmd}`");
        assert_eq!(
            words,
            [
                b"orbit".to_vec(),
                b"--root".to_vec(),
                raw,
                b"plugin".to_vec(),
                b"add".to_vec(),
                b"/tmp/staged".to_vec(),
            ],
            "argv mismatch for `{cmd}`"
        );
    }
}

#[test]
fn shell_quote_path_rejects_nul_bytes() {
    let utf8 = Path::new("/tmp/a\0b");
    assert_eq!(shell_quote_path(utf8), Err(utf8));
    assert_eq!(try_orbit_command(Some(utf8), "init"), Err(utf8));

    let non_utf8 = PathBuf::from(OsString::from_vec(b"/tmp/a\xff\0b".to_vec()));
    assert_eq!(shell_quote_path(&non_utf8), Err(non_utf8.as_path()));
    assert_eq!(
        try_orbit_command(Some(&non_utf8), "init"),
        Err(non_utf8.as_path())
    );
}

#[test]
fn orbit_command_keeps_backticks_and_control_chars_on_one_line() {
    let temp = cw_testkit::TempRoot::new("CONSTELLATION").unwrap();
    let root = Path::new("/tmp/tick`touch PWNED`line\nnext");
    let cmd = orbit_command(Some(root), "init --non-interactive");
    assert!(!cmd.contains('`'), "unescaped backtick in `{cmd}`");
    assert!(
        !cmd.chars().any(char::is_control),
        "control char in `{cmd}`"
    );

    let shim = temp.bin().join("orbit");
    std::fs::write(&shim, "#!/bin/sh\nprintf '%s\\0' \"$@\"\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let mut command = temp.command("/bin/sh");
    command.args(["-c", &cmd]);
    let outcome = cw_supervise::Run::new(command, Duration::from_secs(10))
        .stdout(cw_supervise::Cap::truncate(64 << 10))
        .stderr(cw_supervise::Cap::truncate(64 << 10))
        .run()
        .unwrap();
    assert!(
        matches!(outcome.end, cw_supervise::End::Exited(status) if status.success()),
        "sh failed for `{cmd}`: {:?}\n{}",
        outcome.end,
        String::from_utf8_lossy(&outcome.stderr.bytes)
    );
    assert!(
        !temp.elsewhere("PWNED").exists(),
        "substitution ran for `{cmd}`"
    );
    let mut words: Vec<Vec<u8>> = outcome
        .stdout
        .bytes
        .split(|byte| *byte == 0)
        .map(<[u8]>::to_vec)
        .collect();
    assert_eq!(words.pop(), Some(Vec::new()));
    assert_eq!(
        words,
        [
            b"--root".to_vec(),
            b"/tmp/tick`touch PWNED`line\nnext".to_vec(),
            b"init".to_vec(),
            b"--non-interactive".to_vec(),
        ]
    );

    let bare = orbit_command(None, "plugin add '/tmp/tick`echo hi`'");
    assert!(!bare.contains('`'), "unescaped backtick in `{bare}`");
}

#[test]
fn an_unrepresentable_path_only_prints_a_refusal() {
    let temp = cw_testkit::TempRoot::new("CONSTELLATION").unwrap();
    let path = Path::new("team's `false` $(printf expanded)");
    let refusal = render_path_command(Err(path));
    let mut command = temp.command("/bin/sh");
    command.args(["-c", &format!("{refusal} && printf ran")]);
    let result = cw_supervise::Run::new(command, Duration::from_secs(10))
        .stdout(cw_supervise::Cap::truncate(64 << 10))
        .stderr(cw_supervise::Cap::truncate(64 << 10))
        .run()
        .unwrap();

    assert!(matches!(result.end, cw_supervise::End::Exited(status) if status.code() == Some(1)));
    assert!(
        result.stdout.bytes.is_empty(),
        "expected empty stdout, got {:?}",
        String::from_utf8_lossy(&result.stdout.bytes)
    );
    assert_eq!(
        result.stderr.bytes,
        format!("Cannot render a POSIX shell command for path {path:?}\n").as_bytes()
    );
}
