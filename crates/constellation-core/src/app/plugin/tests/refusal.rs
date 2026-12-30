use constellation_store::contract::{
    CatalogOrigin, Digest, EntryVersion, Permissions, PluginEntry, Requires, Tool, Version,
};
use std::path::Path;

use crate::app::plugin::{ChangeResult, Compatibility, Detail, NamespaceState, find, install};

fn sample_detail(then: String) -> Detail {
    let version = EntryVersion {
        version: "1.0.0".parse::<Version>().unwrap(),
        source: String::from("https://example.com/notes.git"),
        revision: String::from("0123456789abcdef0123456789abcdef01234567"),
        digest: Digest::from_hex(&"a".repeat(64)).unwrap(),
        builds: false,
        requires: Requires {
            orbit: Some(">=0.55.0 <1.0.0".parse().unwrap()),
            canon: None,
            scribe: None,
            formation: None,
            platforms: Vec::new(),
            programs: Vec::new(),
        },
        permissions: Permissions::default(),
    };
    let entry = PluginEntry {
        schema: 1,
        name: "notes".parse().unwrap(),
        summary: String::from("Notes plugin"),
        tool: Tool::Orbit,
        namespace: "notes".parse().unwrap(),
        author: String::from("Author"),
        license: String::from("MIT"),
        homepage: None,
        versions: vec![version.clone()],
    };
    Detail {
        plugin: "acme/notes".parse().unwrap(),
        origin: CatalogOrigin::Official,
        catalog_url: String::from("https://example.com/catalog.git"),
        catalog_revision: String::from("fedcba9876543210fedcba9876543210fedcba98"),
        entry,
        version,
        tool_version: None,
        compatibility: Compatibility {
            compatible: Some(true),
            reasons: Vec::new(),
            range: None,
        },
        namespace: NamespaceState::Free,
        requested: Vec::new(),
        installed: None,
        install_command: String::from("constellation plugin install acme/notes"),
        then,
        source: None,
    }
}

#[test]
fn install_and_upgrade_steps_keep_outer_prose_for_unrepresentable_paths() {
    let detail = sample_detail(String::from("orbit plugin show notes"));
    let good = Path::new("/tmp/good");
    let bad_staged = Path::new("/tmp/staged\0bad");
    let bad_scope = Path::new("/tmp/scope\0bad");

    for (staged, scope, label) in [
        (bad_staged, Some(good), "staged"),
        (good, Some(bad_scope), "scope"),
    ] {
        let install_step = &install::steps(&detail, staged, scope, false)[4];
        let inner = install_step
            .strip_prefix("run `")
            .and_then(|rest| rest.strip_suffix('`'))
            .unwrap_or_else(|| panic!("{label} install step lost prose: `{install_step}`"));
        assert!(
            inner.contains("Cannot render a POSIX shell command for path"),
            "{label} install step missing refusal: `{install_step}`"
        );
        assert!(
            !inner.contains('`') && !inner.chars().any(char::is_control),
            "{label} install step broke delimiters: `{install_step}`"
        );

        let upgrade_step = &install::steps(&detail, staged, scope, true)[4];
        let inner = upgrade_step
            .strip_prefix("run `")
            .and_then(|rest| rest.strip_suffix("`; Orbit disables it if it asks for more"))
            .unwrap_or_else(|| panic!("{label} upgrade step lost prose: `{upgrade_step}`"));
        assert!(
            inner.contains("Cannot render a POSIX shell command for path"),
            "{label} upgrade step missing refusal: `{upgrade_step}`"
        );
        assert!(
            !inner.contains('`') && !inner.chars().any(char::is_control),
            "{label} upgrade step broke delimiters: `{upgrade_step}`"
        );
    }
}

#[test]
fn install_and_upgrade_steps_escape_backticks_and_newlines_inside_delimiters() {
    let detail = sample_detail(String::from("orbit plugin show notes"));
    let staged = Path::new("/tmp/staged`touch PWNED`\nline");
    let scope = Path::new("/tmp/scope`id`\nroot");
    let step = &install::steps(&detail, staged, Some(scope), true)[4];
    let inner = step
        .strip_prefix("run `")
        .and_then(|rest| rest.strip_suffix("`; Orbit disables it if it asks for more"))
        .unwrap_or_else(|| panic!("upgrade step lost prose: `{step}`"));
    assert!(!inner.contains('`'), "unescaped backtick in `{step}`");
    assert!(
        !inner.chars().any(char::is_control),
        "control char in `{step}`"
    );
}

#[test]
fn follow_up_refusal_is_prose_without_a_then_prefix() {
    let bad_root = Path::new("/tmp/bad\0root");
    let refusal = find::follow_up_refusal(bad_root, "notes");
    assert!(refusal.starts_with(find::CANNOT_RENDER_PREFIX), "{refusal}");
    assert!(refusal.contains("bad\\0root"), "{refusal}");
    assert!(!refusal.contains("printf "), "{refusal}");

    let detail = sample_detail(refusal.clone());
    let changed = install::report(detail, ChangeResult::Installed, Vec::new(), None);
    assert_eq!(changed.next, refusal);
    assert!(!changed.next.starts_with("then "), "{changed:?}");

    let normal = sample_detail(String::from("orbit plugin show notes"));
    let changed = install::report(normal, ChangeResult::Installed, Vec::new(), None);
    assert_eq!(changed.next, "then orbit plugin show notes");
}
