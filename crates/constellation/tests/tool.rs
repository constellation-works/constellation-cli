//! The `tool` commands through the built binary, against a stand-in
//! release server: a verified install, a tampered release refused, a tool
//! not yet manageable, an external install left alone, and uninstall
//! (STD-01 R5, R19, R30; STD-02 R20).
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

use support::Fixture;
use support::release::{present, target};

fn json(bytes: &[u8]) -> serde_json::Value {
    serde_json::from_slice(bytes).expect("one JSON document")
}

#[test]
fn install_verifies_links_and_records_and_a_second_run_changes_nothing() {
    let fx = Fixture::new();
    fx.publish_orbit("0.60.0");
    let out = fx.ok(&["tool", "install", "orbit", "--json"]);
    let report = json(&out.stdout);
    assert_eq!(report["result"], "installed");
    assert_eq!(report["version"], "0.60.0");
    assert_eq!(report["verified_by"], "test-release-key");
    assert_eq!(
        report["first_run"],
        "orbit init --non-interactive --machine-name <name> --task-prefix <ABC>"
    );
    let notice = support::text(&out.stderr);
    assert!(notice.contains("installed orbit 0.60.0 to "), "{notice}");

    let root = fx.root();
    let binary = root.join("tools/orbit/0.60.0/orbit");
    assert_eq!(std::fs::read_link(root.join("bin/orbit")).unwrap(), binary);
    let receipt = json(&std::fs::read(root.join("tools/orbit/0.60.0/receipt.json")).unwrap());
    assert_eq!(receipt["verified"], "signature");
    assert!(!present(&root.join("tools/orbit/.incoming")));

    let again = json(&fx.ok(&["tool", "install", "orbit", "--json"]).stdout);
    assert_eq!(again["result"], "unchanged");

    let shown = json(&fx.ok(&["tool", "show", "orbit", "--json"]).stdout);
    assert_eq!(shown["state"], "installed");
    assert_eq!(shown["source"], "managed");
    assert_eq!(shown["verified"], "signature");
    assert_eq!(shown["managed"]["runs"], true);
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
    assert!(!present(&root.join("tools/orbit/.incoming")));

    let fx = Fixture::new();
    fx.publish_orbit("0.60.0");
    fx.tamper("0.60.0", "orbit-checksums.txt.sig");
    let out = fx.run(&["tool", "install", "orbit", "--json"]);
    assert_eq!(json(&out.stderr)["code"], "signature_invalid");
    assert!(!present(&fx.root().join("bin/orbit")));
}

#[test]
fn a_tool_whose_releases_are_not_signed_is_refused_with_its_own_install_command() {
    let fx = Fixture::new();
    fx.publish_orbit("0.60.0");
    let out = fx.run(&["tool", "install", "scribe", "--json"]);
    assert_eq!(out.status.code(), Some(1));
    let err = json(&out.stderr);
    assert_eq!(err["code"], "tool_not_manageable");
    assert!(
        err["error"]
            .as_str()
            .unwrap()
            .contains("npm install --global @orbit-tools/scribe"),
        "{err}"
    );
    assert!(!present(&fx.root().join("tools")));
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
