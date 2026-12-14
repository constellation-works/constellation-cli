//! The `catalog` and `plugin` apps against a real registry and a fake
//! repository: a catalog is read from what was fetched, an entry with an
//! unknown field is rejected, the official name is reserved, and a plugin's
//! digest is the tree digest of its plugin root.
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    reason = "integration tests assert fixture setup"
)]
#![expect(
    clippy::disallowed_methods,
    reason = "a test writes a plugin root to compare the two digests"
)]

mod support;

use constellation_core::app::catalog::{self, AddResult, source};
use constellation_core::app::plugin::{self, rule};
use constellation_core::contract::{
    CatalogName, Digest, Platform, PluginEntry, PluginRef, Version, VersionRange,
};
use constellation_store::tree::TreeFile;

use support::World;

const URL: &str = "https://example.com/acme/plugins.git";

fn entry(digest: &str, revision: &str) -> String {
    let version = |version: &str, requires: &str| {
        format!(
            "\n[[version]]\nversion = \"{version}\"\nsource = \"git+https://example.com/acme/notes.git\"\nrevision = \"{revision}\"\ndigest = \"{digest}\"\nbuilds = false\n\n[version.requires]\n{requires}\n\n[version.permissions]\nnetwork = \"none\"\n"
        )
    };
    format!(
        "schema = 1\nname = \"notes\"\nsummary = \"Notes\"\ntool = \"orbit\"\nnamespace = \"notes\"\nauthor = \"Acme\"\nlicense = \"MIT\"\n{}{}",
        version("1.0.0", "orbit = \">=0.55.0 <1.0.0\""),
        version("2.0.0", "orbit = \">=1.0.0\"\nplatforms = [\"linux\"]"),
    )
}

fn plugin_root() -> Vec<(&'static str, &'static [u8], bool)> {
    vec![
        (
            ".orbit-plugin/plugin.yaml",
            b"metadata:\n  name: notes\n  version: 1.0.0\n",
            false,
        ),
        (".orbit-plugin/bin/run", b"#!/bin/sh\n", true),
        ("README.md", b"outside the plugin root\n", false),
    ]
}

fn add(world: &World, dry_run: bool) -> catalog::AddReport {
    let finished = catalog::exec(
        &world.runtime,
        &World::origin(),
        catalog::Command::Add {
            name: "acme".parse().unwrap(),
            url: String::from(URL),
            dry_run,
        },
    );
    let catalog::Outcome::Added(report) = finished.settle().0.unwrap() else {
        panic!("not an add");
    };
    *report
}

#[test]
fn a_catalog_is_added_from_what_was_fetched_and_rejects_unknown_fields() {
    let world = World::new();
    let repository = &world.fakes.repository;
    let source = repository.publish("https://example.com/acme/notes.git", &plugin_root());
    let digest = "sha256:1111111111111111111111111111111111111111111111111111111111111111";
    repository.publish(
        URL,
        &[
            (
                "catalog.toml",
                b"schema = 1\nname = \"acme\"\nowner = \"Acme\"\ncontact = \"x\"\n",
                false,
            ),
            (
                "plugins/notes.toml",
                entry(digest, &source).as_bytes(),
                false,
            ),
            (
                "plugins/odd.toml",
                b"schema = 1\nname = \"odd\"\nextra = 1\n",
                false,
            ),
            ("README.md", b"not an entry\n", false),
        ],
    );

    let checked = add(&world, true);
    assert_eq!(checked.result, AddResult::Checked);
    assert_eq!(checked.digests.len(), 2, "both versions are fetched");
    let computed = checked.digests[0].computed.clone().unwrap();
    assert_ne!(computed.to_string(), digest);

    let added = add(&world, false);
    assert_eq!(added.result, AddResult::Added);
    assert_eq!(added.contents.plugins.len(), 1);
    assert_eq!(added.contents.rejected.len(), 1);
    assert_eq!(added.contents.rejected[0].file, "plugins/odd.toml");
    assert!(added.contents.rejected[0].reason.contains("extra"));
    assert_eq!(add(&world, false).result, AddResult::Unchanged);

    let reserved = catalog::exec(
        &world.runtime,
        &World::origin(),
        catalog::Command::Add {
            name: CatalogName::official(),
            url: String::from(URL),
            dry_run: false,
        },
    );
    assert_eq!(
        reserved.settle().0.unwrap_err().code(),
        "catalog_name_reserved"
    );

    // Search reads what was fetched; the official catalog is reported as
    // not searched, never fetched behind the user's back.
    let fetches = repository.fetches().len();
    let found = plugin::exec(
        &world.runtime,
        &World::origin(),
        plugin::Command::Search {
            query: Some(String::from("NOTES")),
            catalog: None,
        },
    );
    let plugin::Outcome::Found(found) = found.settle().0.unwrap() else {
        panic!("not a search");
    };
    assert_eq!(found.results.len(), 1);
    assert_eq!(found.results[0].plugin.to_string(), "acme/notes");
    assert_eq!(found.unsearched[0].catalog, CatalogName::official());
    assert_eq!(repository.fetches().len(), fetches);
}

#[test]
fn a_dry_run_refuses_a_name_added_from_another_address() {
    let world = World::new();
    let repository = &world.fakes.repository;
    let source = repository.publish("https://example.com/acme/notes.git", &plugin_root());
    let digest = "sha256:1111111111111111111111111111111111111111111111111111111111111111";
    repository.publish(
        URL,
        &[
            (
                "catalog.toml",
                b"schema = 1\nname = \"acme\"\nowner = \"Acme\"\ncontact = \"x\"\n",
                false,
            ),
            (
                "plugins/notes.toml",
                entry(digest, &source).as_bytes(),
                false,
            ),
        ],
    );

    let added = add(&world, false);
    assert_eq!(added.result, AddResult::Added);

    for dry_run in [false, true] {
        let refused = catalog::exec(
            &world.runtime,
            &World::origin(),
            catalog::Command::Add {
                name: "acme".parse().unwrap(),
                url: String::from("https://b.example/plugins.git"),
                dry_run,
            },
        );
        assert_eq!(
            refused.settle().0.unwrap_err().code(),
            "catalog_exists",
            "dry_run = {dry_run}"
        );
    }

    // The same address still checks on a dry run: the Unchanged shortcut
    // stays on the real path.
    assert_eq!(add(&world, true).result, AddResult::Checked);
}

#[test]
fn a_bare_name_means_the_official_catalog() {
    let bare: PluginRef = "notes".parse().unwrap();
    assert_eq!(bare.to_string(), "official/notes");
    let full: PluginRef = "acme/notes".parse().unwrap();
    assert_eq!(full.catalog.as_str(), "acme");
    assert!("official".parse::<CatalogName>().unwrap().is_official());
    assert!("a/b/c".parse::<PluginRef>().is_err());
}

#[test]
fn the_newest_compatible_version_is_chosen() {
    let text = entry(
        "sha256:1111111111111111111111111111111111111111111111111111111111111111",
        "0123456789abcdef0123456789abcdef01234567",
    );
    let parsed: PluginEntry = constellation_store::catalog::parse_entry(text.as_bytes()).unwrap();
    let old: Version = "0.60.0".parse().unwrap();
    let new: Version = "1.2.0".parse().unwrap();
    let chosen = |installed: &Version, platform| {
        rule::choose(&parsed, None, Some(installed), platform)
            .unwrap()
            .version
            .to_string()
    };
    assert_eq!(chosen(&old, Some(Platform::Linux)), "1.0.0");
    assert_eq!(chosen(&new, Some(Platform::Linux)), "2.0.0");
    assert_eq!(
        chosen(&new, Some(Platform::Macos)),
        "2.0.0",
        "none suits: the newest"
    );
    let range: VersionRange = ">=0.55.0 <1.0.0".parse().unwrap();
    assert!(range.contains(&old) && !range.contains(&new));
    assert!("~1.0".parse::<VersionRange>().is_err());
}

#[test]
fn a_plugin_digest_is_the_tree_digest_of_its_plugin_root() {
    let files = vec![
        TreeFile {
            path: String::from("plugin.yaml"),
            bytes: b"metadata: {}\n".to_vec(),
            executable: false,
        },
        TreeFile {
            path: String::from("bin/run"),
            bytes: b"#!/bin/sh\n".to_vec(),
            executable: true,
        },
    ];
    let temp = cw_testkit::TempRoot::new("CONSTELLATION").unwrap();
    let root = temp.path().join("root");
    constellation_store::tree::materialize(&root, &files).unwrap();
    let walked = constellation_store::digest::tree(&root, &[]).unwrap();
    let computed: Digest = source::digest_of(&files);
    assert_eq!(computed, walked.digest);
    assert!(std::fs::metadata(root.join("bin/run")).is_ok());
}

fn plugin_run(interrupt: Option<&'static str>) -> String {
    let world = World::new();
    world.ready_orbit();
    let repo = &world.fakes.repository;
    let url = "https://example.com/acme/notes.git";
    let revision = repo.publish(url, &plugin_root());
    let source = source::fetch(
        world.runtime.state(),
        &world.home.join("objects"),
        url,
        &revision,
    )
    .unwrap();
    let digest = source.digest;
    repo.publish(
        URL,
        &[
            (
                "catalog.toml",
                b"schema = 1\nname = \"acme\"\nowner = \"Acme\"\ncontact = \"x\"\n",
                false,
            ),
            (
                "plugins/notes.toml",
                entry(&digest.to_string(), &revision).as_bytes(),
                false,
            ),
        ],
    );
    add(&world, false);
    let install = || {
        plugin::exec(
            &world.runtime,
            &World::origin(),
            plugin::Command::Install(plugin::Change {
                plugin: "acme/notes".parse().unwrap(),
                version: None,
                digest: Some(digest.clone()),
                confirm: true,
            }),
        )
        .settle()
        .0
    };
    if let Some(step) = interrupt {
        world.runtime.state().interrupt_once(step);
        assert_eq!(install().unwrap_err().code(), "interrupted_step", "{step}");
    }
    install().unwrap();
    let rows = world
        .runtime
        .state()
        .store()
        .read()
        .unwrap()
        .plugin_installs()
        .all()
        .unwrap();
    let server = world.server.lock().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(server.plugins.len(), 1);
    world.normalized((rows, &server.plugins, world.fakes.tree.describe()))
}

#[test]
fn every_plugin_install_step_recovers_without_a_second_handoff() {
    let clean = plugin_run(None);
    for step in [
        "inspect", "fetch", "digest", "manifest", "handoff", "record",
    ] {
        assert_eq!(plugin_run(Some(step)), clean, "{step}");
    }
}
