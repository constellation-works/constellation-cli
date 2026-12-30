//! The `tool` commands through the built binary, against a stand-in
//! release server: a verified install, a tampered release refused, release
//! plans for each tool, an external install left alone, uninstall, and the
//! removal command a refused external install prints, which POSIX `sh`
//! passes as one literal operand (STD-01 R5, R19, R30; STD-02 R20; STD-05
//! R28).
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
    reason = "a test reads what the binary installed"
)]

mod support;

use support::CommandDeadline;
use support::Fixture;
use support::orbit_inventory;
use support::release::{present, target};

#[cfg(unix)]
const MANAGED_DIRS: [&str; 6] = [
    "tools",
    "bin",
    "completions",
    "completions/zsh",
    "completions/bash",
    "completions/fish",
];

fn json(bytes: &[u8]) -> serde_json::Value {
    serde_json::from_slice(bytes).expect("one JSON document")
}

#[test]
fn occupied_version_is_reported_without_changing_its_contents() {
    let fx = Fixture::new();
    fx.ok(&["init"]);
    fx.publish_orbit("0.60.0");
    let dir = fx.root().join("tools/orbit/0.60.0");
    std::fs::create_dir_all(&dir).unwrap();
    let notes = dir.join("notes");
    std::fs::write(&notes, "keep").unwrap();
    let out = fx.run(&["tool", "install", "orbit", "--json"]);
    assert!(!out.status.success());
    let err = json(&out.stderr);
    assert_eq!(err["code"], "path_occupied");
    assert!(
        err["error"]
            .as_str()
            .unwrap()
            .contains(dir.to_str().unwrap())
    );
    assert_eq!(std::fs::read_to_string(notes).unwrap(), "keep");
}

#[test]
fn kept_paths_survive_install_and_upgrade_in_both_views() {
    for json_view in [false, true] {
        let fx = Fixture::new();
        fx.ok(&["init"]);
        let incoming = fx.root().join("tools/orbit/.incoming");
        std::fs::create_dir_all(&incoming).unwrap();
        let notes = incoming.join("notes");
        std::fs::write(&notes, "keep").unwrap();
        for (version, verb) in [("0.59.0", "install"), ("0.60.0", "upgrade")] {
            fx.publish_orbit(version);
            let mut args = vec!["tool", verb, "orbit"];
            if json_view {
                args.push("--json");
            }
            let out = fx.ok(&args);
            if json_view {
                let value = json(&out.stdout);
                let row = if verb == "install" {
                    &value
                } else {
                    &value["tools"][0]
                };
                assert_eq!(row["kept"], serde_json::json!([incoming]));
            } else {
                let text = support::text(&out.stdout);
                assert!(text.to_lowercase().contains("kept"), "{text}");
                assert!(text.contains(incoming.to_str().unwrap()), "{text}");
            }
            assert_eq!(std::fs::read_to_string(&notes).unwrap(), "keep");
        }
    }
}

#[test]
fn orbit_command_inventory_matches_golden() {
    let mut inventory = orbit_inventory::Inventory::default();
    install_verifies_links_and_records_and_a_second_run_changes_nothing(&mut inventory);
    orbit_inventory::check("tool", &inventory);
}

fn install_verifies_links_and_records_and_a_second_run_changes_nothing(
    inventory: &mut orbit_inventory::Inventory,
) {
    let fx = Fixture::new();
    fx.publish_orbit("0.60.0");
    let out = fx.ok(&["tool", "install", "orbit", "--json"]);
    let report = json(&out.stdout);
    assert_eq!(report["result"], "installed");
    assert_eq!(report["version"], "0.60.0");
    assert_eq!(report["verified_by"], "test-release-key");
    assert_eq!(report["completions"], "installed");
    inventory.record(
        "Orbit tool first-run recipe",
        "Runnable command",
        report["first_run"].as_str().unwrap(),
    );
    let notice = support::text(&out.stderr);
    assert!(notice.contains("installed orbit 0.60.0 to "), "{notice}");

    let root = fx.root();
    let binary = root.join("tools/orbit/0.60.0/orbit");
    assert_eq!(std::fs::read_link(root.join("bin/orbit")).unwrap(), binary);
    let receipt = json(&std::fs::read(root.join("tools/orbit/0.60.0/receipt.json")).unwrap());
    assert_eq!(receipt["verified"], "signature");
    assert_no_attempts(&root);
    for (rel, shell) in [
        ("completions/zsh/_orbit", "zsh"),
        ("completions/bash/orbit.bash", "bash"),
        ("completions/fish/orbit.fish", "fish"),
    ] {
        assert_eq!(
            std::fs::read_to_string(root.join(rel)).unwrap(),
            format!("# orbit 0.60.0 {shell} completions\n")
        );
    }

    let again = json(&fx.ok(&["tool", "install", "orbit", "--json"]).stdout);
    assert_eq!(again["result"], "unchanged");

    let shown = json(&fx.ok(&["tool", "show", "orbit", "--json"]).stdout);
    assert_eq!(shown["state"], "installed");
    assert_eq!(shown["source"], "managed");
    assert_eq!(shown["verified"], "signature");
    assert_eq!(shown["managed"]["runs"], true);
    inventory.record(
        "Orbit tool first-run recipe",
        "Runnable command",
        shown["next"].as_str().unwrap(),
    );
}

#[test]
fn a_tampered_release_is_refused_and_nothing_is_linked() {
    let fx = Fixture::new();
    fx.publish_orbit("0.60.0");
    fx.tamper("0.60.0", &format!("orbit-{}.tar.gz", target()));
    let out = fx.run(&["tool", "install", "orbit", "--json"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    assert_eq!(json(&out.stderr)["code"], "checksum_mismatch");
    let root = fx.root();
    assert!(!present(&root.join("bin/orbit")));
    assert!(!present(&root.join("tools/orbit/0.60.0")));
    assert_no_attempts(&root);

    let fx = Fixture::new();
    fx.publish_orbit("0.60.0");
    fx.tamper("0.60.0", "orbit-checksums.txt.sig");
    let out = fx.run(&["tool", "install", "orbit", "--json"]);
    assert_eq!(json(&out.stderr)["code"], "signature_invalid");
    assert!(!present(&fx.root().join("bin/orbit")));
    assert_no_attempts(&fx.root());
}

fn assert_no_attempts(root: &std::path::Path) {
    for entry in std::fs::read_dir(root.join("tools/orbit")).unwrap() {
        let name = entry.unwrap().file_name();
        assert!(
            name != ".incoming" && !name.as_encoded_bytes().starts_with(b".incoming-"),
            "leftover attempt {name:?}"
        );
    }
}

#[test]
fn every_tool_is_manageable_and_plans_its_own_release_asset() {
    let fx = Fixture::new();
    let list = json(&fx.ok(&["tool", "list", "--json"]).stdout);
    for tool in ["orbit", "canon", "scribe", "formation"] {
        let entry = list["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["name"] == tool)
            .unwrap();
        assert_eq!(entry["manageable"], true, "{entry}");
        let plan = json(
            &fx.ok(&[
                "tool",
                "install",
                tool,
                "--version",
                "0.60.0",
                "--dry-run",
                "--json",
            ])
            .stdout,
        );
        let suffix = if tool == "orbit" { ".tar.gz" } else { "" };
        assert_eq!(
            plan["source_url"],
            format!(
                "https://github.com/constellation-works/{tool}/releases/download/v0.60.0/{tool}-{}{suffix}",
                target()
            )
        );
    }
    assert!(!present(&fx.root().join("tools")));
}

#[test]
fn orbit_signatures_cannot_authorize_other_tools() {
    for tool in ["canon", "scribe", "formation"] {
        let fx = Fixture::new();
        fx.publish_with_orbit_key(tool, "0.60.0");
        let out = fx.run(&["tool", "install", tool, "--json"]);
        assert_eq!(out.status.code(), Some(1), "{tool}");
        assert_eq!(json(&out.stderr)["code"], "signature_invalid", "{tool}");
        assert!(!present(&fx.root().join(format!("bin/{tool}"))));
        assert!(!present(&fx.root().join(format!("tools/{tool}/0.60.0"))));
    }
}

#[test]
fn an_external_install_is_reported_and_never_touched() {
    let fx = Fixture::new();
    fx.publish_orbit("0.60.0");
    let external = fx.external_program("orbit", "orbit 0.58.0");
    let before = std::fs::read(&external).unwrap();

    let shown = json(&fx.ok(&["tool", "show", "orbit", "--json"]).stdout);
    assert_eq!(shown["state"], "installed");
    assert_eq!(shown["source"], "external");
    assert_eq!(shown["version"], "0.58.0");

    for args in [
        &["tool", "install", "orbit", "--json"][..],
        &["tool", "upgrade", "orbit", "--json"][..],
        &["tool", "uninstall", "orbit", "--confirm", "--json"][..],
    ] {
        let out = fx.run(args);
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        assert_eq!(json(&out.stderr)["code"], "tool_external", "{args:?}");
    }
    assert_eq!(std::fs::read(&external).unwrap(), before);
    assert!(!present(&fx.root().join("tools")));
}

#[cfg(unix)]
#[test]
fn upgrade_all_skips_external_tool_when_version_probe_fails_or_is_unparseable() {
    for (case, script) in [
        ("failing_exit", "#!/bin/sh\necho 'boom' >&2\nexit 1\n"),
        (
            "unparseable_output",
            "#!/bin/sh\necho 'not a version line'\n",
        ),
    ] {
        let fx = Fixture::new();
        fx.publish_orbit("0.60.0");
        let bin = fx.bin();
        std::fs::create_dir_all(&bin).unwrap();
        let external = bin.join("orbit");
        support::write_executable(&external, script);
        let before = std::fs::read(&external).unwrap();

        // Tool discovery must see the fixture bin alone: the kit's PATH
        // appends /usr/bin and /bin, where a host `canon` (likewise
        // `scribe` or `formation`) would be found as an external install
        // and break the absent-row assertions (STD-04 R7).
        let run_ok = |args: &[&str]| {
            let out = fx
                .cmd(args)
                .env("PATH", &bin)
                .output_with_deadline()
                .expect("run binary");
            assert_eq!(
                out.status.code(),
                Some(0),
                "{args:?} failed: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            out
        };

        let plan_out = run_ok(&["tool", "upgrade", "--all", "--json"]);
        let plan = json(&plan_out.stdout);
        assert_eq!(plan["applied"], false, "{case}: {plan}");
        let tools = plan["tools"].as_array().unwrap();
        let orbit = tools.iter().find(|row| row["name"] == "orbit").unwrap();
        assert_eq!(orbit["action"], "skipped: external", "{case}: {orbit}");
        assert_eq!(orbit["from"], serde_json::Value::Null, "{case}: {orbit}");
        assert_eq!(orbit["to"], serde_json::Value::Null, "{case}: {orbit}");
        assert_eq!(orbit["command"], "orbit update", "{case}: {orbit}");
        let canon = tools.iter().find(|row| row["name"] == "canon").unwrap();
        assert_eq!(canon["action"], "skipped: absent", "{case}: {canon}");
        assert_eq!(canon["from"], serde_json::Value::Null, "{case}: {canon}");
        assert_eq!(canon["to"], serde_json::Value::Null, "{case}: {canon}");
        assert_eq!(canon["command"], serde_json::Value::Null, "{case}: {canon}");

        let text_out = support::text(&run_ok(&["tool", "upgrade", "--all"]).stdout);
        assert!(text_out.contains("skipped: external"), "{case}: {text_out}");
        assert!(text_out.contains("orbit update"), "{case}: {text_out}");
        assert!(text_out.contains("skipped: absent"), "{case}: {text_out}");

        let confirmed_out = run_ok(&["tool", "upgrade", "--all", "--confirm", "--json"]);
        let confirmed = json(&confirmed_out.stdout);
        assert_eq!(confirmed["applied"], true, "{case}: {confirmed}");
        let confirmed_tools = confirmed["tools"].as_array().unwrap();
        let orbit = confirmed_tools
            .iter()
            .find(|row| row["name"] == "orbit")
            .unwrap();
        assert_eq!(orbit["action"], "skipped: external", "{case}: {orbit}");
        assert_eq!(orbit["from"], serde_json::Value::Null, "{case}: {orbit}");
        assert_eq!(orbit["to"], serde_json::Value::Null, "{case}: {orbit}");
        assert_eq!(orbit["command"], "orbit update", "{case}: {orbit}");
        let canon = confirmed_tools
            .iter()
            .find(|row| row["name"] == "canon")
            .unwrap();
        assert_eq!(canon["action"], "skipped: absent", "{case}: {canon}");
        assert_eq!(canon["command"], serde_json::Value::Null, "{case}: {canon}");

        assert_eq!(std::fs::read(&external).unwrap(), before, "{case}");
        assert!(!present(&fx.root().join("tools")), "{case}");
        assert!(!present(&fx.root().join("bin")), "{case}");
    }
}

#[cfg(unix)]
#[test]
fn uninstall_preserves_and_reports_unknown_entries() {
    for as_json in [true, false] {
        let fx = Fixture::new();
        fx.publish_orbit("0.60.0");
        fx.ok(&["tool", "install", "orbit"]);
        let root = fx.root().join("tools/orbit");
        let attempt = root.join(".incoming-abandoned");
        std::fs::create_dir(&attempt).unwrap();
        let note = attempt.join("unverified");
        std::fs::write(&note, "mine").unwrap();
        let link = root.join("0.58.0");
        std::os::unix::fs::symlink(&attempt, &link).unwrap();
        let plan = fx.ok(&["tool", "uninstall", "orbit", "--dry-run", "--json"]);
        assert!(present(&fx.root().join("bin/orbit")));
        assert!(present(&root.join("0.60.0/orbit")));
        let mut args = vec!["tool", "uninstall", "orbit", "--confirm"];
        if as_json {
            args.push("--json");
        }
        let out = fx.ok(&args);
        assert_eq!(std::fs::read_to_string(&note).unwrap(), "mine");
        assert_eq!(std::fs::read_link(&link).unwrap(), attempt);
        assert!(!present(&root.join("0.60.0")));
        assert!(!present(&fx.root().join("bin/orbit")));
        let expected = serde_json::json!([attempt, link]);
        assert_eq!(json(&plan.stdout)["kept"], expected);
        if as_json {
            assert_eq!(json(&out.stdout)["kept"], expected);
        } else {
            let text = support::text(&out.stdout);
            assert!(text.contains("KEPT"));
            for path in [&attempt, &link] {
                assert!(text.contains(path.to_str().unwrap()), "{text}");
            }
        }
    }
}

#[cfg(unix)]
#[test]
fn uninstall_preserves_a_linked_tool_directory_without_following_it() {
    let fx = Fixture::new();
    fx.publish_orbit("0.60.0");
    fx.ok(&["tool", "install", "orbit"]);
    let root = fx.root().join("tools/orbit");
    let outside = fx.home().join("moved");
    std::fs::rename(&root, &outside).unwrap();
    std::os::unix::fs::symlink(&outside, &root).unwrap();
    let out = fx.ok(&["tool", "uninstall", "orbit", "--confirm", "--json"]);
    assert_eq!(json(&out.stdout)["kept"], serde_json::json!([root]));
    assert_eq!(std::fs::read_link(root).unwrap(), outside);
    assert!(present(&outside.join("0.60.0/orbit")));
    assert!(!present(&fx.root().join("bin/orbit")));
}

#[test]
fn uninstall_needs_confirm_and_removes_only_what_it_installed() {
    let fx = Fixture::new();
    fx.publish_orbit("0.60.0");
    fx.ok(&["tool", "install", "orbit"]);
    let orbit_data = fx.home().join(".orbit");
    std::fs::create_dir_all(&orbit_data).unwrap();

    let out = fx.run(&["tool", "uninstall", "orbit", "--json"]);
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(json(&out.stderr)["code"], "confirm_required");
    assert!(present(&fx.root().join("bin/orbit")));

    let plan = json(
        &fx.ok(&["tool", "uninstall", "orbit", "--dry-run", "--json"])
            .stdout,
    );
    assert_eq!(plan["removed"], false);
    assert!(present(&fx.root().join("bin/orbit")));

    let out = fx.ok(&["tool", "uninstall", "orbit", "--confirm", "--json"]);
    assert_eq!(json(&out.stdout)["removed"], true);
    assert!(support::text(&out.stderr).contains("is kept"));
    assert!(!present(&fx.root().join("bin/orbit")));
    assert!(!present(&fx.root().join("tools/orbit")));
    for rel in [
        "completions/zsh/_orbit",
        "completions/bash/orbit.bash",
        "completions/fish/orbit.fish",
    ] {
        assert!(!present(&fx.root().join(rel)), "{rel} remained");
    }
    assert!(orbit_data.is_dir(), "the tool's own data was deleted");
    let listed = json(&fx.ok(&["tool", "list", "--json"]).stdout);
    assert_eq!(listed["tools"][0]["state"], "absent");

    std::fs::remove_dir(&orbit_data).unwrap();
    fx.ok(&["tool", "install", "orbit"]);
    let out = fx.ok(&["tool", "uninstall", "orbit", "--confirm", "--json"]);
    assert_eq!(json(&out.stdout)["data_dir"], serde_json::Value::Null);
    let notice = support::text(&out.stderr);
    assert!(
        !notice.contains("data"),
        "names a data dir that does not exist: {notice}"
    );
}

#[test]
fn upgrade_all_without_confirm_says_when_nothing_would_change() {
    let fx = Fixture::new();
    fx.publish_orbit("0.59.0");
    fx.ok(&["tool", "install", "orbit"]);
    let notice = support::text(&fx.ok(&["tool", "upgrade", "--all"]).stderr);
    assert!(notice.contains("nothing would change"), "{notice}");
    assert!(!notice.contains("--confirm"), "{notice}");

    fx.publish_orbit("0.60.0");
    let notice = support::text(&fx.ok(&["tool", "upgrade", "--all"]).stderr);
    assert!(notice.contains("pass --confirm"), "{notice}");
    assert!(
        std::fs::read_link(fx.root().join("bin/orbit"))
            .unwrap()
            .ends_with("0.59.0/orbit")
    );
}

#[test]
fn upgrade_replaces_completions_and_missing_completions_command_skips_and_warns() {
    let fx = Fixture::new();
    let zshrc = fx.home().join(".zshrc");
    let bashrc = fx.home().join(".bashrc");
    std::fs::write(&zshrc, "# user zshrc\n").unwrap();
    std::fs::write(&bashrc, "# user bashrc\n").unwrap();

    // Version without a `completions` command: install succeeds, skips and
    // reports on stderr and JSON, without touching shell startup files.
    fx.publish_orbit_without_completions("0.59.0");
    let out = fx.ok(&["tool", "install", "orbit", "--json"]);
    let report = json(&out.stdout);
    assert_eq!(report["result"], "installed");
    assert_eq!(report["completions"], "skipped");
    assert!(report["completions_detail"].is_string(), "{report}");
    let stderr = support::text(&out.stderr);
    assert!(
        stderr.contains("warning: skipped completions for orbit 0.59.0"),
        "{stderr}"
    );
    for rel in [
        "completions/zsh/_orbit",
        "completions/bash/orbit.bash",
        "completions/fish/orbit.fish",
    ] {
        assert!(!present(&fx.root().join(rel)), "{rel} should not exist");
    }

    // Upgrading to a version with `completions` writes all three scripts.
    fx.publish_orbit("0.60.0");
    let out = fx.ok(&["tool", "upgrade", "orbit", "--json"]);
    let upgrade = json(&out.stdout);
    assert_eq!(upgrade["tools"][0]["action"], "upgraded");
    assert_eq!(upgrade["tools"][0]["completions"], "installed");
    for (rel, shell) in [
        ("completions/zsh/_orbit", "zsh"),
        ("completions/bash/orbit.bash", "bash"),
        ("completions/fish/orbit.fish", "fish"),
    ] {
        assert_eq!(
            std::fs::read_to_string(fx.root().join(rel)).unwrap(),
            format!("# orbit 0.60.0 {shell} completions\n")
        );
    }

    // Upgrading again replaces the scripts with the new version's output.
    fx.publish_orbit("0.61.0");
    let out = fx.ok(&["tool", "upgrade", "--all", "--confirm", "--json"]);
    let upgrade = json(&out.stdout);
    assert_eq!(upgrade["tools"][0]["action"], "upgraded");
    assert_eq!(upgrade["tools"][0]["completions"], "installed");
    for (rel, shell) in [
        ("completions/zsh/_orbit", "zsh"),
        ("completions/bash/orbit.bash", "bash"),
        ("completions/fish/orbit.fish", "fish"),
    ] {
        assert_eq!(
            std::fs::read_to_string(fx.root().join(rel)).unwrap(),
            format!("# orbit 0.61.0 {shell} completions\n")
        );
    }

    // Shell startup files were never touched.
    assert_eq!(std::fs::read_to_string(&zshrc).unwrap(), "# user zshrc\n");
    assert_eq!(std::fs::read_to_string(&bashrc).unwrap(), "# user bashrc\n");
}

#[test]
fn upgrade_repairs_stale_completions_after_write_failure_without_writing_in_plan_mode() {
    let fx = Fixture::new();
    fx.publish_orbit("0.59.0");
    fx.ok(&["tool", "install", "orbit"]);
    fx.publish_orbit("0.60.0");

    let root = fx.root();
    let zsh_path = root.join("completions/zsh/_orbit");
    let bash_path = root.join("completions/bash/orbit.bash");
    let fish_path = root.join("completions/fish/orbit.fish");

    // Obstruct the bash completion script after 0.59.0 scripts are in place.
    std::fs::remove_file(&bash_path).unwrap();
    std::fs::create_dir_all(&bash_path).unwrap();

    let out = fx.run(&["tool", "upgrade", "orbit", "--json"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(json(&out.stderr)["code"], "path_occupied");
    assert_eq!(
        std::fs::read_link(root.join("bin/orbit")).unwrap(),
        root.join("tools/orbit/0.60.0/orbit")
    );
    assert_eq!(
        std::fs::read_to_string(&zsh_path).unwrap(),
        "# orbit 0.60.0 zsh completions\n"
    );
    assert_eq!(
        std::fs::read_to_string(&fish_path).unwrap(),
        "# orbit 0.59.0 fish completions\n"
    );

    // Clear the obstruction and verify plan modes write nothing.
    std::fs::remove_dir(&bash_path).unwrap();
    for args in [
        &["tool", "upgrade", "orbit", "--dry-run", "--json"][..],
        &["tool", "upgrade", "--all", "--json"][..],
        &[
            "tool",
            "upgrade",
            "--all",
            "--confirm",
            "--dry-run",
            "--json",
        ][..],
    ] {
        let plan = json(&fx.ok(args).stdout);
        assert_eq!(plan["applied"], false, "{args:?}");
        assert_eq!(
            plan["tools"][0]["action"], "would reconcile completions",
            "{args:?}"
        );
        assert!(!present(&bash_path), "{args:?}");
        assert_eq!(
            std::fs::read_to_string(&fish_path).unwrap(),
            "# orbit 0.59.0 fish completions\n",
            "{args:?}"
        );
    }

    // The bulk preview names completion reconciliation instead of claiming
    // nothing would change, and leaves the scripts alone.
    let notice = support::text(&fx.ok(&["tool", "upgrade", "--all"]).stderr);
    assert!(notice.contains("reconcile completions"), "{notice}");
    assert!(!notice.contains("nothing would change"), "{notice}");
    assert!(!present(&bash_path));
    assert_eq!(
        std::fs::read_to_string(&fish_path).unwrap(),
        "# orbit 0.59.0 fish completions\n"
    );
    assert_eq!(
        std::fs::read_link(root.join("bin/orbit")).unwrap(),
        root.join("tools/orbit/0.60.0/orbit")
    );

    // Confirming the bulk operation repairs the scripts at the same version.
    let repaired = json(
        &fx.ok(&["tool", "upgrade", "--all", "--confirm", "--json"])
            .stdout,
    );
    assert_eq!(repaired["applied"], true);
    assert_eq!(repaired["tools"][0]["action"], "unchanged");
    assert_eq!(repaired["tools"][0]["completions"], "installed");
    assert_eq!(
        std::fs::read_link(root.join("bin/orbit")).unwrap(),
        root.join("tools/orbit/0.60.0/orbit")
    );
    for (path, shell) in [
        (&zsh_path, "zsh"),
        (&bash_path, "bash"),
        (&fish_path, "fish"),
    ] {
        assert_eq!(
            std::fs::read_to_string(path).unwrap(),
            format!("# orbit 0.60.0 {shell} completions\n")
        );
    }

    // Repeat the upgrade: all scripts match the active version.
    let retried = json(&fx.ok(&["tool", "upgrade", "orbit", "--json"]).stdout);
    assert_eq!(retried["applied"], true);
    assert_eq!(retried["tools"][0]["action"], "unchanged");
    assert_eq!(retried["tools"][0]["completions"], "installed");
    for (path, shell) in [
        (&zsh_path, "zsh"),
        (&bash_path, "bash"),
        (&fish_path, "fish"),
    ] {
        assert_eq!(
            std::fs::read_to_string(path).unwrap(),
            format!("# orbit 0.60.0 {shell} completions\n")
        );
    }

    // Verify `upgrade --all --confirm` also repairs after a failure.
    fx.publish_orbit("0.61.0");
    std::fs::remove_file(&bash_path).unwrap();
    std::fs::create_dir_all(&bash_path).unwrap();
    let failed = fx.run(&["tool", "upgrade", "--all", "--confirm", "--json"]);
    assert_eq!(failed.status.code(), Some(1));
    assert_eq!(json(&failed.stderr)["code"], "path_occupied");
    std::fs::remove_dir(&bash_path).unwrap();
    assert!(!present(&bash_path));
    assert_eq!(
        std::fs::read_to_string(&fish_path).unwrap(),
        "# orbit 0.60.0 fish completions\n"
    );

    let all_retried = json(
        &fx.ok(&["tool", "upgrade", "--all", "--confirm", "--json"])
            .stdout,
    );
    assert_eq!(all_retried["applied"], true);
    assert_eq!(all_retried["tools"][0]["completions"], "installed");
    for (path, shell) in [
        (&zsh_path, "zsh"),
        (&bash_path, "bash"),
        (&fish_path, "fish"),
    ] {
        assert_eq!(
            std::fs::read_to_string(path).unwrap(),
            format!("# orbit 0.61.0 {shell} completions\n")
        );
    }

    // Upgrading to a release without `completions` where removing a stale
    // script fails cleans up the remaining stale script on retry and includes
    // the active version in the skipped-completions warning.
    fx.publish_orbit_without_completions("0.62.0");
    std::fs::remove_file(&bash_path).unwrap();
    std::fs::create_dir_all(&bash_path).unwrap();
    let failed = fx.run(&["tool", "upgrade", "orbit", "--json"]);
    assert_eq!(failed.status.code(), Some(1));
    assert_eq!(json(&failed.stderr)["code"], "path_occupied");
    assert!(!present(&zsh_path));
    assert!(present(&fish_path));

    std::fs::remove_dir(&bash_path).unwrap();
    let plan = json(
        &fx.ok(&["tool", "upgrade", "orbit", "--dry-run", "--json"])
            .stdout,
    );
    assert_eq!(plan["applied"], false);
    assert!(present(&fish_path));

    let out = fx.ok(&["tool", "upgrade", "orbit", "--json"]);
    let skipped = json(&out.stdout);
    assert_eq!(skipped["applied"], true);
    assert_eq!(skipped["tools"][0]["action"], "unchanged");
    assert_eq!(skipped["tools"][0]["completions"], "skipped");
    assert!(!present(&fish_path));
    let stderr = support::text(&out.stderr);
    assert!(
        stderr.contains("warning: skipped completions for orbit 0.62.0:"),
        "{stderr}"
    );
}

#[cfg(unix)]
#[test]
fn an_external_removal_command_names_its_path_as_one_literal_operand() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    for name in support::HOSTILE_NAMES
        .map(str::as_bytes)
        .into_iter()
        .chain([b"team's \xff tools".as_slice(), b"team's tools\n"])
    {
        let name = OsStr::from_bytes(name);
        let fx = Fixture::new();
        fx.publish_orbit("0.60.0");
        let dir = fx.private_folder("external").join(name);
        if let Err(err) = std::fs::create_dir(&dir) {
            // APFS may reject non-UTF-8 names with EILSEQ. The core's
            // shell round-trip test needs no such directory.
            #[cfg(target_os = "macos")]
            if name.to_str().is_none() && err.raw_os_error() == Some(92) {
                continue;
            }
            panic!("create external tool directory {dir:?}: {err}");
        }
        let external = dir.join("orbit");
        std::fs::write(&external, "#!/bin/sh\necho 'orbit 0.58.0'\n").unwrap();
        support::make_executable(&external);

        // A stand-in `rm` first on the child's PATH records the operands
        // it receives, ending each operand with NUL.
        let argv = fx.elsewhere("rm-argv/argv.txt");
        let rm = fx.bin().join("rm");
        std::fs::write(
            &rm,
            format!("#!/bin/sh\nprintf '%s\\0' \"$@\" > '{}'\n", argv.display()),
        )
        .unwrap();
        support::make_executable(&rm);

        let path = std::env::join_paths([fx.bin(), dir]).unwrap();
        let json_out = fx
            .cmd(&["tool", "uninstall", "orbit", "--confirm", "--json"])
            .env("PATH", &path)
            .output_with_deadline()
            .unwrap();
        assert_eq!(json_out.status.code(), Some(1), "{name:?}");
        let err = json(&json_out.stderr);
        assert_eq!(err["code"], "tool_external", "{name:?}: {err}");
        let out = fx
            .cmd(&["tool", "uninstall", "orbit", "--confirm"])
            .env("PATH", path)
            .output_with_deadline()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{name:?}");
        let message = support::text(&out.stderr);
        let (_, quoted) = message
            .trim_end()
            .rsplit_once("run `")
            .expect("the refusal names its command");
        let command = quoted
            .strip_suffix('`')
            .expect("the command ends the refusal");

        let ran = fx.posix_sh(command);
        assert!(
            ran.status.success(),
            "{name:?}: `{command}`: {}",
            support::text(&ran.stderr)
        );
        assert!(
            !fx.elsewhere("sh-cwd/PWNED").exists(),
            "{name:?}: `{command}` ran a substitution"
        );
        assert_eq!(
            std::fs::read(&argv).unwrap(),
            [b"--\0", external.as_os_str().as_bytes(), b"\0"].concat(),
            "{name:?}: `{command}` did not pass the path as one operand"
        );
    }
}

#[cfg(unix)]
#[test]
fn the_removal_command_for_a_cargo_program_removes_it_however_it_got_there() {
    for linked in [false, true] {
        let fx = Fixture::new();
        // The owner is judged from the resolved path, so the home is too.
        let home = std::fs::canonicalize(fx.home()).unwrap();
        let cargo_bin = home.join(".cargo/bin");
        std::fs::create_dir_all(&cargo_bin).unwrap();
        // Copied there, as `make install` does: Cargo has no record of it.
        let program = cargo_bin.join("orbit");
        support::write_executable(&program, "#!/bin/sh\necho 'orbit 0.58.0'\n");
        let found = if linked {
            let dir = fx.private_folder("linked");
            std::os::unix::fs::symlink(&program, dir.join("orbit")).unwrap();
            dir
        } else {
            cargo_bin
        };

        let path = format!("{}:{}", fx.bin().display(), found.display());
        let out = fx
            .cmd(&["tool", "uninstall", "orbit", "--confirm", "--json"])
            .env("HOME", &home)
            .env("PATH", path)
            .output_with_deadline()
            .unwrap();
        let err = json(&out.stderr);
        assert_eq!(err["code"], "tool_external", "{err}");
        let message = err["error"].as_str().unwrap();
        assert!(message.contains("installed by cargo"), "{message}");
        let command = message
            .rsplit_once("run `")
            .and_then(|(_, rest)| rest.strip_suffix('`'))
            .expect("the refusal ends in its command");

        let ran = fx.posix_sh(command);
        assert!(
            ran.status.success(),
            "`{command}`: {}",
            support::text(&ran.stderr)
        );
        assert!(!present(&program), "`{command}` left the program");
    }
}

#[cfg(unix)]
fn assert_path_occupied(out: &std::process::Output, expected: &std::path::Path, label: &str) {
    assert!(!out.status.success(), "{label}: expected refusal");
    let err = json(&out.stderr);
    assert_eq!(err["code"], "path_occupied", "{label}: {err}");
    assert!(
        err["error"]
            .as_str()
            .unwrap()
            .contains(expected.to_str().unwrap()),
        "{label}: expected {} in {err}",
        expected.display()
    );
}

#[cfg(unix)]
fn snapshot_dir(dir: &std::path::Path) -> Vec<(std::path::PathBuf, Option<Vec<u8>>)> {
    fn walk(
        base: &std::path::Path,
        current: &std::path::Path,
        out: &mut Vec<(std::path::PathBuf, Option<Vec<u8>>)>,
    ) {
        let mut entries: Vec<_> = std::fs::read_dir(current)
            .unwrap()
            .map(|entry| entry.unwrap())
            .collect();
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let path = entry.path();
            let rel = path.strip_prefix(base).unwrap().to_path_buf();
            let meta = std::fs::symlink_metadata(&path).unwrap();
            if meta.file_type().is_symlink() {
                let target = std::fs::read_link(&path).unwrap();
                out.push((rel, Some(target.as_os_str().as_encoded_bytes().to_vec())));
            } else if meta.is_dir() {
                out.push((rel, None));
                walk(base, &path, out);
            } else {
                out.push((rel, Some(std::fs::read(&path).unwrap())));
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out
}

#[cfg(unix)]
#[test]
fn install_refuses_non_directory_managed_dirs_without_mutating_outside() {
    for rel in MANAGED_DIRS {
        for kind in ["symlink", "file"] {
            let label = format!("install {rel} ({kind})");
            let fx = Fixture::new();
            fx.ok(&["init"]);
            fx.publish_orbit("0.60.0");
            let target_path = fx.root().join(rel);
            if present(&target_path) {
                std::fs::remove_dir_all(&target_path).unwrap();
            }
            if let Some(parent) = target_path.parent() {
                std::fs::create_dir_all(parent).unwrap();
            }

            let outside = fx.elsewhere(&format!("outside-{kind}/sentinel"));
            let outside_dir = outside.parent().unwrap().to_path_buf();
            std::fs::write(&outside, "keep").unwrap();
            let before = if kind == "symlink" {
                std::os::unix::fs::symlink(&outside_dir, &target_path).unwrap();
                Some(snapshot_dir(&outside_dir))
            } else {
                std::fs::write(&target_path, "occupy").unwrap();
                None
            };

            let out = fx.run(&["tool", "install", "orbit", "--json"]);
            assert_path_occupied(&out, &target_path, &label);

            if let Some(before) = before {
                assert_eq!(
                    std::fs::read_link(&target_path).unwrap(),
                    outside_dir,
                    "{label}"
                );
                assert_eq!(snapshot_dir(&outside_dir), before, "{label}");
            } else {
                assert_eq!(
                    std::fs::read_to_string(&target_path).unwrap(),
                    "occupy",
                    "{label}"
                );
            }
            if rel != "tools" {
                assert!(!present(&fx.root().join("tools/orbit/0.60.0")), "{label}");
            }
            if rel != "bin" {
                assert!(!present(&fx.root().join("bin/orbit")), "{label}");
            }
        }
    }
}

#[cfg(unix)]
#[test]
fn install_without_completions_refuses_symlinked_completions_without_removing_outside() {
    for (rel, script) in [
        ("completions", "zsh/_orbit"),
        ("completions/zsh", "_orbit"),
        ("completions/bash", "orbit.bash"),
        ("completions/fish", "orbit.fish"),
    ] {
        let fx = Fixture::new();
        fx.ok(&["init"]);
        fx.publish_orbit_without_completions("0.60.0");
        let target_path = fx.root().join(rel);
        if present(&target_path) {
            std::fs::remove_dir_all(&target_path).unwrap();
        }
        std::fs::create_dir_all(target_path.parent().unwrap()).unwrap();
        let external_script = fx.elsewhere(&format!("ext/{script}"));
        let outside_dir = if rel == "completions" {
            external_script
                .parent()
                .unwrap()
                .parent()
                .unwrap()
                .to_path_buf()
        } else {
            external_script.parent().unwrap().to_path_buf()
        };
        std::fs::write(&external_script, "external completion\n").unwrap();
        let before = snapshot_dir(&outside_dir);
        std::os::unix::fs::symlink(&outside_dir, &target_path).unwrap();

        let out = fx.run(&["tool", "install", "orbit", "--json"]);
        assert_path_occupied(&out, &target_path, rel);
        assert_eq!(snapshot_dir(&outside_dir), before, "{rel}");
        assert!(!present(&fx.root().join("tools/orbit/0.60.0")), "{rel}");
        assert!(!present(&fx.root().join("bin/orbit")), "{rel}");
    }
}

#[cfg(unix)]
#[test]
fn upgrade_refuses_non_directory_managed_dirs_without_mutating_outside() {
    for rel in MANAGED_DIRS {
        let fx = Fixture::new();
        fx.publish_orbit("0.59.0");
        fx.ok(&["tool", "install", "orbit"]);
        fx.publish_orbit("0.60.0");

        let target_path = fx.root().join(rel);
        let outside_dir = fx
            .elsewhere("outside/.keep")
            .parent()
            .unwrap()
            .to_path_buf();
        std::fs::rename(&target_path, &outside_dir).unwrap();
        std::fs::write(outside_dir.join("sentinel"), "keep").unwrap();
        let before = snapshot_dir(&outside_dir);
        std::os::unix::fs::symlink(&outside_dir, &target_path).unwrap();

        let out = fx.run(&["tool", "upgrade", "orbit", "--json"]);
        assert_path_occupied(&out, &target_path, rel);
        assert_eq!(
            std::fs::read_link(&target_path).unwrap(),
            outside_dir,
            "{rel}"
        );
        assert_eq!(snapshot_dir(&outside_dir), before, "{rel}");
        if rel != "tools" {
            assert!(!present(&fx.root().join("tools/orbit/0.60.0")), "{rel}");
        }
        if rel != "bin" {
            assert!(
                std::fs::read_link(fx.root().join("bin/orbit"))
                    .unwrap()
                    .ends_with("0.59.0/orbit"),
                "{rel}"
            );
        }
    }

    // Plan mode at the active version must also refuse before reading scripts
    // through symlinked completions directories.
    for rel in ["completions", "completions/bash"] {
        let fx = Fixture::new();
        fx.publish_orbit("0.59.0");
        fx.ok(&["tool", "install", "orbit"]);

        let target_path = fx.root().join(rel);
        let outside_dir = fx
            .elsewhere("outside/.keep")
            .parent()
            .unwrap()
            .to_path_buf();
        std::fs::rename(&target_path, &outside_dir).unwrap();
        let before = snapshot_dir(&outside_dir);
        std::os::unix::fs::symlink(&outside_dir, &target_path).unwrap();

        let out = fx.run(&["tool", "upgrade", "orbit", "--dry-run", "--json"]);
        assert_path_occupied(&out, &target_path, &format!("plan {rel}"));
        assert_eq!(snapshot_dir(&outside_dir), before, "plan {rel}");
    }
}

#[cfg(unix)]
#[test]
fn uninstall_refuses_non_directory_managed_dirs_without_mutating_outside() {
    for rel in MANAGED_DIRS {
        let fx = Fixture::new();
        fx.publish_orbit("0.60.0");
        fx.ok(&["tool", "install", "orbit"]);

        let target_path = fx.root().join(rel);
        let outside_dir = fx
            .elsewhere("outside/.keep")
            .parent()
            .unwrap()
            .to_path_buf();
        std::fs::rename(&target_path, &outside_dir).unwrap();
        std::fs::write(outside_dir.join("sentinel"), "keep").unwrap();
        let before = snapshot_dir(&outside_dir);
        std::os::unix::fs::symlink(&outside_dir, &target_path).unwrap();

        let out = fx.run(&["tool", "uninstall", "orbit", "--confirm", "--json"]);
        assert_path_occupied(&out, &target_path, rel);
        assert_eq!(
            std::fs::read_link(&target_path).unwrap(),
            outside_dir,
            "{rel}"
        );
        assert_eq!(snapshot_dir(&outside_dir), before, "{rel}");
        if rel != "tools" {
            assert!(
                present(&fx.root().join("tools/orbit/0.60.0/orbit")),
                "{rel}"
            );
        }
        if rel != "bin" {
            assert!(present(&fx.root().join("bin/orbit")), "{rel}");
        }
        if rel != "completions" && rel != "completions/zsh" {
            assert!(present(&fx.root().join("completions/zsh/_orbit")), "{rel}");
        }
    }

    for rel in MANAGED_DIRS {
        let fx = Fixture::new();
        fx.ok(&["init"]);
        fx.publish_orbit("0.60.0");
        let target_path = fx.root().join(rel);
        if present(&target_path) {
            std::fs::remove_dir_all(&target_path).unwrap();
        }
        std::fs::create_dir_all(target_path.parent().unwrap()).unwrap();
        std::fs::write(&target_path, "occupy").unwrap();

        let out = fx.run(&["tool", "uninstall", "orbit", "--confirm", "--json"]);
        assert_path_occupied(&out, &target_path, &format!("file {rel}"));
        assert_eq!(
            std::fs::read_to_string(&target_path).unwrap(),
            "occupy",
            "file {rel}"
        );
    }
}

#[cfg(unix)]
fn extract_backtick_commands(message: &str) -> Vec<&str> {
    let mut parts = message.split('`');
    let _ = parts.next();
    let mut commands = Vec::new();
    while let (Some(command), Some(_)) = (parts.next(), parts.next()) {
        commands.push(command);
    }
    commands
}

#[cfg(unix)]
#[test]
fn altered_tool_recovery_commands_target_the_selected_home() {
    for mode in ["root_flag", "env_override"] {
        let fx = Fixture::new();
        fx.publish_orbit("0.60.0");
        let other = fx.private_folder("other-home");
        let selected = fx.private_folder("team's \"alt\" $(touch PWNED) home");
        let sh_cwd = fx.elsewhere("sh-cwd/.keep").parent().unwrap().to_path_buf();

        let run_other = fx
            .cmd(&["tool", "install", "orbit", "--json"])
            .env("CONSTELLATION_ROOT", &other)
            .output_with_deadline()
            .unwrap();
        assert_eq!(
            run_other.status.code(),
            Some(0),
            "{mode}: {}",
            support::text(&run_other.stderr)
        );
        let other_link = std::fs::read_link(other.join("bin/orbit")).unwrap();
        let other_tools = snapshot_dir(&other.join("tools/orbit"));

        let install_selected = |args: &[&str]| {
            let mut cmd = fx.cmd(args);
            match mode {
                "root_flag" => {
                    cmd.arg("--root")
                        .arg(&selected)
                        .env("CONSTELLATION_ROOT", &other);
                }
                "env_override" => {
                    cmd.env("CONSTELLATION_ROOT", &selected);
                }
                _ => unreachable!(),
            }
            cmd.output_with_deadline().unwrap()
        };

        let installed = install_selected(&["tool", "install", "orbit", "--json"]);
        assert_eq!(
            installed.status.code(),
            Some(0),
            "{mode}: {}",
            support::text(&installed.stderr)
        );

        let version_dir = selected.join("tools/orbit/0.60.0");
        let binary = version_dir.join("orbit");
        support::write_executable(&binary, b"altered binary");

        let refused = install_selected(&["tool", "install", "orbit", "--json"]);
        assert_eq!(refused.status.code(), Some(1), "{mode}");
        let err = json(&refused.stderr);
        assert_eq!(err["code"], "tool_altered", "{mode}: {err}");
        let message = err["error"].as_str().unwrap();
        let commands = extract_backtick_commands(message);
        assert_eq!(commands.len(), 2, "{mode}: {message}");
        let uninstall_cmd = commands[0];
        let install_cmd = commands[1];

        let upgrade_refused = install_selected(&["tool", "upgrade", "orbit", "--json"]);
        assert_eq!(upgrade_refused.status.code(), Some(1), "{mode}");
        let upgrade_err = json(&upgrade_refused.stderr);
        assert_eq!(upgrade_err["code"], "tool_altered", "{mode}: {upgrade_err}");
        assert_eq!(upgrade_err["error"], err["error"], "{mode}");

        assert!(
            uninstall_cmd.starts_with("constellation tool uninstall orbit --confirm --root "),
            "{mode}: uninstall command dropped selected home: {uninstall_cmd}"
        );
        assert!(
            install_cmd.starts_with("constellation tool install orbit --root "),
            "{mode}: install command dropped selected home: {install_cmd}"
        );

        let run_in_sh = |command: &str| {
            let rewritten = format!(
                "'{bin}'{rest}",
                bin = support::BIN.replace('\'', "'\\''"),
                rest = command
                    .strip_prefix("constellation")
                    .expect("command invokes constellation"),
            );
            fx.command("/bin/sh")
                .current_dir(&sh_cwd)
                .env("CONSTELLATION_ROOT", &other)
                .arg("-c")
                .arg(&rewritten)
                .output_with_deadline()
                .unwrap()
        };

        let uninstalled = run_in_sh(uninstall_cmd);
        assert_eq!(
            uninstalled.status.code(),
            Some(0),
            "{mode}: `{uninstall_cmd}` failed: {}",
            support::text(&uninstalled.stderr)
        );
        assert!(
            !sh_cwd.join("PWNED").exists(),
            "{mode}: `{uninstall_cmd}` ran a substitution"
        );
        assert!(!present(&selected.join("bin/orbit")), "{mode}");
        assert!(present(&version_dir), "{mode}");
        assert_eq!(
            std::fs::read_link(other.join("bin/orbit")).unwrap(),
            other_link,
            "{mode}: uninstall touched the other home"
        );
        assert_eq!(
            snapshot_dir(&other.join("tools/orbit")),
            other_tools,
            "{mode}: uninstall mutated the other home"
        );

        let aside = selected.join("tools/orbit/retained-0.60.0");
        std::fs::rename(&version_dir, &aside).unwrap();

        let reinstalled = run_in_sh(install_cmd);
        assert_eq!(
            reinstalled.status.code(),
            Some(0),
            "{mode}: `{install_cmd}` failed: {}",
            support::text(&reinstalled.stderr)
        );
        assert!(
            !sh_cwd.join("PWNED").exists(),
            "{mode}: `{install_cmd}` ran a substitution"
        );
        assert_eq!(
            std::fs::read_link(selected.join("bin/orbit")).unwrap(),
            binary,
            "{mode}"
        );
        assert_eq!(
            std::fs::read(aside.join("orbit")).unwrap(),
            b"altered binary",
            "{mode}"
        );
        let shown = install_selected(&["tool", "show", "orbit", "--json"]);
        assert_eq!(shown.status.code(), Some(0), "{mode}");
        let shown_json = json(&shown.stdout);
        assert_eq!(shown_json["source"], "managed", "{mode}: {shown_json}");
        assert_eq!(shown_json["verified"], "signature", "{mode}: {shown_json}");
        assert_eq!(
            std::fs::read_link(other.join("bin/orbit")).unwrap(),
            other_link,
            "{mode}: reinstall touched the other home"
        );
        assert_eq!(
            snapshot_dir(&other.join("tools/orbit")),
            other_tools,
            "{mode}: reinstall mutated the other home"
        );
    }
}

#[cfg(unix)]
#[test]
fn install_refuses_symlinked_tool_parent_before_publishing_version() {
    let fx = Fixture::new();
    fx.ok(&["init"]);
    fx.publish_orbit("0.60.0");
    let outside = fx.elsewhere("linked-tool/sentinel");
    std::fs::write(&outside, "keep").unwrap();
    let parent = fx.root().join("tools/orbit");
    std::fs::create_dir_all(parent.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(outside.parent().unwrap(), &parent).unwrap();
    let out = fx.run(&["tool", "install", "orbit", "--json"]);
    assert_path_occupied(&out, &parent, "linked tool parent");
    assert!(!outside.parent().unwrap().join("0.60.0").exists());
    assert_eq!(std::fs::read_to_string(outside).unwrap(), "keep");
}
