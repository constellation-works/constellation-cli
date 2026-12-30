use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;
use std::time::Duration;

use crate::app::tool::orbit_command;
use crate::next::render_path_command;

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
        let script = format!("set -- {cmd}; printf '%s\\n' \"$@\"");
        let mut command = temp.command("/bin/sh");
        command.args(["-c", &script]);
        let outcome = cw_supervise::Run::new(command, Duration::from_secs(10))
            .combined(cw_supervise::Cap::truncate(64 << 10))
            .run()
            .unwrap();
        assert!(
            matches!(outcome.end, cw_supervise::End::Exited(status) if status.success()),
            "sh failed for `{cmd}`: {:?}\n{}",
            outcome.end,
            String::from_utf8_lossy(&outcome.stdout.bytes)
        );
        let mut words: Vec<Vec<u8>> = outcome
            .stdout
            .bytes
            .split(|byte| *byte == b'\n')
            .map(<[u8]>::to_vec)
            .collect();
        assert_eq!(
            words.pop(),
            Some(Vec::new()),
            "trailing newline for `{cmd}`"
        );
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
fn an_unrepresentable_path_only_prints_a_refusal() {
    let temp = cw_testkit::TempRoot::new("CONSTELLATION").unwrap();
    let path = std::path::Path::new("team's `false` $(printf expanded)");
    let refusal = render_path_command(Err(path));
    let mut command = temp.command("/bin/sh");
    command.args(["-c", &format!("{refusal} && printf ran")]);
    let result = cw_supervise::Run::new(command, Duration::from_secs(10))
        .combined(cw_supervise::Cap::truncate(64 << 10))
        .run()
        .unwrap();

    assert!(matches!(result.end, cw_supervise::End::Exited(status) if status.code() == Some(1)));
    assert_eq!(
        result.stdout.bytes,
        format!("Cannot render a POSIX shell command for path {path:?}\n").as_bytes()
    );
}
