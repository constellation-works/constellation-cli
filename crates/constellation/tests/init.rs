//! `init` through the built binary: the home directory and the guide skill,
//! a second run that changes nothing, the scope `--root` sets, and a home
//! that cannot be written (STD-01 R5, R28, R31).
#![cfg_attr(
    test,
    allow(
        clippy::expect_used,
        clippy::unwrap_used,
        reason = "integration tests assert fixture setup"
    )
)]
#![expect(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "a test reads what the binary wrote and sets up a read-only folder"
)]

mod support;

use std::path::Path;

use support::Fixture;
use support::release::present;

fn json(bytes: &[u8]) -> serde_json::Value {
    serde_json::from_slice(bytes).expect("one JSON document")
}

#[test]
fn init_writes_the_home_and_the_guide_and_a_second_run_is_unchanged() {
    let fx = Fixture::new();
    let skills = fx.elsewhere("skills/.keep").parent().unwrap().to_path_buf();
    let skills_arg = skills.to_str().unwrap();
    let root = fx.root();
    let root_arg = root.to_str().unwrap();

    let out = fx.ok(&[
        "--root",
        root_arg,
        "init",
        "--skill-dir",
        skills_arg,
        "--json",
    ]);
    let report = json(&out.stdout);
    assert_eq!(report["dry_run"], false);
    assert!(support::text(&out.stderr).contains("export PATH="));
    for name in [
        "registry.db",
        "config.toml",
        "bin",
        "tools",
        "templates",
        "catalogs",
        "completions",
    ] {
        assert!(present(&root.join(name)), "{name} is missing");
    }
    for (rel, shell) in [
        ("completions/zsh/_constellation", "zsh"),
        ("completions/bash/constellation.bash", "bash"),
        ("completions/fish/constellation.fish", "fish"),
    ] {
        let written = std::fs::read(root.join(rel)).unwrap();
        let expected = fx.ok(&["completions", shell]).stdout;
        assert_eq!(
            written, expected,
            "{rel} differs from `constellation completions {shell}`"
        );
    }

    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../skills/constellation-guide");
    let written = root.join("skills/constellation-guide");
    for name in [
        "SKILL.md",
        "references/glossary.md",
        "references/setup.md",
        "references/recovery.md",
    ] {
        assert_eq!(
            std::fs::read(written.join(name)).unwrap(),
            std::fs::read(source.join(name)).unwrap(),
            "{name} differs from the skill's source"
        );
    }
    assert_eq!(
        std::fs::read_link(skills.join("constellation-guide")).unwrap(),
        written
    );
    let home: Vec<_> = std::fs::read_dir(fx.home()).unwrap().collect();
    assert!(home.is_empty(), "a scoped init wrote into HOME: {home:?}");

    let again = json(
        &fx.ok(&[
            "--root",
            root_arg,
            "init",
            "--skill-dir",
            skills_arg,
            "--json",
        ])
        .stdout,
    );
    for step in again["steps"].as_array().unwrap() {
        assert_eq!(step["result"], "unchanged", "{step}");
    }

    let status = json(&fx.ok(&["--root", root_arg, "status", "--json"]).stdout);
    assert_eq!(status["home"]["state"], "ready");
}

#[test]
fn a_dry_run_writes_nothing() {
    let fx = Fixture::new();
    let out = fx.ok(&["init", "--dry-run", "--json"]);
    assert_eq!(json(&out.stdout)["dry_run"], true);
    assert!(!present(&fx.root()));
}

#[cfg(unix)]
#[test]
fn a_home_that_cannot_be_written_fails_with_a_code_and_status_still_reads() {
    use std::os::unix::fs::PermissionsExt;
    let fx = Fixture::new();
    let parent = fx.elsewhere("locked/.keep").parent().unwrap().to_path_buf();
    std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o500)).unwrap();
    let root = parent.join("home");
    let root_arg = root.to_str().unwrap();

    let out = fx.run(&["--root", root_arg, "init", "--json"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    assert!(json(&out.stderr)["code"].is_string());
    assert!(!present(&root));

    let status = json(&fx.ok(&["--root", root_arg, "status", "--json"]).stdout);
    assert_eq!(status["home"]["state"], "absent");
    std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o700)).unwrap();
}
