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

/// A stored address that carries credentials.
const LEGACY_URL: &str = "https://user:hunter2@example.com/acme/plugins.git";

/// A second command against `world`'s home, run by a hook on the thread
/// that holds the first command's locks, or on a thread of its own.
struct Rival {
    home: std::path::PathBuf,
    user_home: std::path::PathBuf,
    path: std::path::PathBuf,
    ports: constellation_core::host::Ports,
}

impl Rival {
    fn new(world: &World) -> Self {
        Self {
            home: world.home.clone(),
            user_home: world.user_home.clone(),
            path: world.path_dir.clone(),
            ports: world.fakes.ports(),
        }
    }

    /// `catalog add acme <URL>`, as its outcome or its error code.
    fn add(self) -> Result<AddResult, String> {
        use constellation_core::Runtime;
        use constellation_core::host::{Host, Machine};
        use constellation_store::Store;

        let machine = Machine::new(&self.home, Some(&self.user_home), vec![self.path]);
        let runtime = Runtime::new(
            &self.home,
            Host::new(Store::open(&self.home), machine, self.ports),
        );
        let finished = catalog::exec(
            &runtime,
            &World::origin(),
            catalog::Command::Add {
                name: "acme".parse().unwrap(),
                url: String::from(URL),
                dry_run: false,
            },
        );
        match finished.settle().0 {
            Ok(catalog::Outcome::Added(report)) => Ok(report.result),
            Ok(_) => panic!("not an add"),
            Err(err) => Err(err.code().to_owned()),
        }
    }

    /// `catalog remove acme --confirm`, as its error code when it fails.
    fn remove(self) -> Result<(), String> {
        use constellation_core::Runtime;
        use constellation_core::host::{Host, Machine};
        use constellation_store::Store;

        let machine = Machine::new(&self.home, Some(&self.user_home), vec![self.path]);
        let runtime = Runtime::new(
            &self.home,
            Host::new(Store::open(&self.home), machine, self.ports),
        );
        catalog::exec(
            &runtime,
            &World::origin(),
            catalog::Command::Remove {
                name: "acme".parse().unwrap(),
                confirm: true,
                dry_run: false,
            },
        )
        .settle()
        .0
        .map(|_| ())
        .map_err(|err| err.code().to_owned())
    }
}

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
    let computed: Digest = constellation_store::digest::of_files(&files, &[]);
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

fn publish_catalog(world: &World) {
    world.fakes.repository.publish(
        URL,
        &[(
            "catalog.toml",
            b"schema = 1\nname = \"acme\"\nowner = \"Acme\"\ncontact = \"x\"\n",
            false,
        )],
    );
}

#[test]
fn add_refuses_an_address_added_before_its_write() {
    let world = World::new();
    publish_catalog(&world);
    world.runtime.state().before_catalog_write(|store| {
        let row = constellation_store::contract::Catalog {
            name: "acme".parse().unwrap(),
            url: "https://other.example/catalog.git".into(),
            origin: constellation_store::contract::CatalogOrigin::ThirdParty,
            revision: None,
            added_at: time::OffsetDateTime::UNIX_EPOCH,
            fetched_at: None,
        };
        store.write(|tx| tx.catalogs().put(&row)).unwrap();
    });
    let result = catalog::exec(
        &world.runtime,
        &World::origin(),
        catalog::Command::Add {
            name: "acme".parse().unwrap(),
            url: URL.into(),
            dry_run: false,
        },
    )
    .settle()
    .0;
    assert_eq!(result.unwrap_err().code(), "catalog_exists");
    assert_eq!(
        world
            .runtime
            .state()
            .store()
            .read()
            .unwrap()
            .catalogs()
            .get(&"acme".parse().unwrap())
            .unwrap()
            .unwrap()
            .url,
        "https://other.example/catalog.git"
    );
}

#[test]
fn remove_refuses_an_install_recorded_before_its_write() {
    let world = World::new();
    publish_catalog(&world);
    add(&world, false);
    world.runtime.state().before_catalog_write(|store| {
        let install = constellation_store::contract::PluginInstall {
            catalog: "acme".parse().unwrap(),
            name: "notes".parse().unwrap(),
            namespace: "notes".parse().unwrap(),
            tool: "orbit".parse().unwrap(),
            version: "1.0.0".parse().unwrap(),
            source: URL.into(),
            revision: "0123456789abcdef0123456789abcdef01234567".into(),
            digest: "sha256:1111111111111111111111111111111111111111111111111111111111111111"
                .parse()
                .unwrap(),
            verified_at: time::OffsetDateTime::UNIX_EPOCH,
            installed_at: time::OffsetDateTime::UNIX_EPOCH,
        };
        store
            .write(|tx| tx.plugin_installs().put(&install))
            .unwrap();
    });
    let result = catalog::exec(
        &world.runtime,
        &World::origin(),
        catalog::Command::Remove {
            name: "acme".parse().unwrap(),
            confirm: true,
            dry_run: false,
        },
    )
    .settle()
    .0;
    assert_eq!(result.unwrap_err().code(), "catalog_in_use");
    assert!(
        world
            .runtime
            .state()
            .store()
            .read()
            .unwrap()
            .catalogs()
            .get(&"acme".parse().unwrap())
            .unwrap()
            .is_some()
    );
}

#[test]
fn fetch_rejects_a_revision_recorded_before_its_write() {
    let world = World::new();
    publish_catalog(&world);
    add(&world, false);
    let competing_revision = "b".repeat(40);
    let recorded_revision = competing_revision.clone();
    world.runtime.state().before_catalog_write(move |store| {
        store
            .write(|tx| {
                let mut row = tx.catalogs().get(&"acme".parse().unwrap())?.unwrap();
                row.revision = Some(recorded_revision);
                tx.catalogs().put(&row)
            })
            .unwrap();
    });
    let error = catalog::exec(
        &world.runtime,
        &World::origin(),
        catalog::Command::Fetch {
            name: Some("acme".parse().unwrap()),
            dry_run: false,
        },
    )
    .settle()
    .0
    .unwrap_err();
    assert_eq!(error.code(), "catalog_changed");
    let row = world
        .runtime
        .state()
        .store()
        .read()
        .unwrap()
        .catalogs()
        .get(&"acme".parse().unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(row.revision.as_deref(), Some(competing_revision.as_str()));
}

#[test]
fn fetch_reports_unchanged_and_new_revisions_without_competition() {
    let world = World::new();
    publish_catalog(&world);
    add(&world, false);
    let fetch = || {
        let catalog::Outcome::Fetched(items) = catalog::exec(
            &world.runtime,
            &World::origin(),
            catalog::Command::Fetch {
                name: Some("acme".parse().unwrap()),
                dry_run: false,
            },
        )
        .settle()
        .0
        .unwrap() else {
            panic!("not a fetch")
        };
        items
    };
    let first = fetch();
    assert_eq!(first[0].result, catalog::FetchResult::Unchanged);
    let previous = first[0].to.clone();
    let revision = world.fakes.repository.publish(
        URL,
        &[(
            "catalog.toml",
            b"schema = 1\nname = \"acme\"\nowner = \"New Owner\"\ncontact = \"x\"\n",
            false,
        )],
    );
    let second = fetch();
    assert_eq!(second[0].result, catalog::FetchResult::Fetched);
    assert_eq!(second[0].from, previous);
    assert_eq!(second[0].to.as_deref(), Some(revision.as_str()));
}

#[test]
fn fetch_refuses_a_catalog_removed_before_its_write() {
    let world = World::new();
    publish_catalog(&world);
    add(&world, false);
    world.runtime.state().before_catalog_write(|store| {
        store
            .write(|tx| tx.catalogs().delete(&"acme".parse().unwrap()).map(|_| ()))
            .unwrap();
    });
    let result = catalog::exec(
        &world.runtime,
        &World::origin(),
        catalog::Command::Fetch {
            name: Some("acme".parse().unwrap()),
            dry_run: false,
        },
    )
    .settle()
    .0;
    assert_eq!(result.unwrap_err().code(), "catalog_unknown");
    assert!(
        world
            .runtime
            .state()
            .store()
            .read()
            .unwrap()
            .catalogs()
            .get(&"acme".parse().unwrap())
            .unwrap()
            .is_none()
    );
}

#[test]
fn bulk_fetch_does_not_recreate_a_catalog_removed_before_its_target_starts() {
    let world = World::new();
    world.fakes.repository.publish(
        catalog::rule::OFFICIAL_URL,
        &[(
            "catalog.toml",
            b"schema = 1\nname = \"official\"\nowner = \"Official\"\ncontact = \"x\"\n",
            false,
        )],
    );
    publish_catalog(&world);
    add(&world, false);
    let store = world.home.join("catalogs/acme");
    assert!(world.fakes.tree.describe().contains_key(&store));
    // The first target's write checkpoint runs after bulk fetch captured both
    // catalogs and before it starts on `acme`.
    let rival = Rival::new(&world);
    let removed = std::sync::Arc::new(std::sync::Mutex::new(None));
    let slot = std::sync::Arc::clone(&removed);
    world
        .runtime
        .state()
        .before_catalog_write(move |_| *slot.lock().unwrap() = Some(rival.remove()));
    let error = catalog::exec(
        &world.runtime,
        &World::origin(),
        catalog::Command::Fetch {
            name: None,
            dry_run: false,
        },
    )
    .settle()
    .0
    .unwrap_err();
    assert_eq!(removed.lock().unwrap().take(), Some(Ok(())));
    assert_eq!(error.code(), "catalog_fetch_failed");
    assert!(error.to_string().contains("acme"), "{error}");
    let row = world
        .runtime
        .state()
        .store()
        .read()
        .unwrap()
        .catalogs()
        .get(&"acme".parse().unwrap())
        .unwrap();
    assert!(row.is_none());
    assert!(!world.fakes.tree.describe().contains_key(&store));
}

#[test]
fn removal_competes_after_orbit_handoff_before_install_record() {
    use constellation_core::Runtime;
    use constellation_core::host::{Host, Machine};
    use constellation_store::Store;
    use std::sync::{Arc, Mutex};

    let world = World::new();
    world.ready_orbit();
    let repo = &world.fakes.repository;
    let url = "https://example.com/acme/notes.git";
    let revision = repo.publish(url, &plugin_root());
    let digest = source::fetch(
        world.runtime.state(),
        &world.home.join("objects"),
        url,
        &revision,
    )
    .unwrap()
    .digest;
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
    let home = world.home.clone();
    let user_home = world.user_home.clone();
    let path = world.path_dir.clone();
    let ports = world.fakes.ports();
    let outcome = Arc::new(Mutex::new(None));
    let captured = Arc::clone(&outcome);
    world.runtime.state().before_plugin_record(move |_| {
        let machine = Machine::new(&home, Some(&user_home), vec![path]);
        let runtime = Runtime::new(&home, Host::new(Store::open(&home), machine, ports));
        let result = catalog::exec(
            &runtime,
            &World::origin(),
            catalog::Command::Remove {
                name: "acme".parse().unwrap(),
                confirm: true,
                dry_run: false,
            },
        )
        .settle()
        .0;
        *captured.lock().unwrap() = Some(result.map(|_| ()).map_err(|err| err.code().to_owned()));
    });
    let result = plugin::exec(
        &world.runtime,
        &World::origin(),
        plugin::Command::Install(plugin::Change {
            plugin: "acme/notes".parse().unwrap(),
            version: None,
            digest: Some(digest),
            confirm: true,
        }),
    )
    .settle()
    .0;
    assert!(result.is_ok());
    assert_eq!(
        outcome
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .as_ref()
            .unwrap_err(),
        "store_lock_reentrant"
    );
    assert_eq!(world.server.lock().unwrap().plugins.len(), 1);
    let snapshot = world.runtime.state().store().read().unwrap();
    assert!(
        snapshot
            .catalogs()
            .get(&"acme".parse().unwrap())
            .unwrap()
            .is_some()
    );
    assert_eq!(snapshot.plugin_installs().all().unwrap().len(), 1);
}

#[test]
fn unused_catalog_can_be_removed() {
    let world = World::new();
    publish_catalog(&world);
    add(&world, false);
    catalog::exec(
        &world.runtime,
        &World::origin(),
        catalog::Command::Remove {
            name: "acme".parse().unwrap(),
            confirm: true,
            dry_run: false,
        },
    )
    .settle()
    .0
    .unwrap();
    assert!(
        world
            .runtime
            .state()
            .store()
            .read()
            .unwrap()
            .catalogs()
            .get(&"acme".parse().unwrap())
            .unwrap()
            .is_none()
    );
}

#[test]
fn concurrent_first_official_fetch_reports_retryable_change() {
    let world = World::new();
    let url = catalog::rule::OFFICIAL_URL;
    world.fakes.repository.publish(
        url,
        &[(
            "catalog.toml",
            b"schema = 1\nname = \"official\"\nowner = \"Official\"\ncontact = \"x\"\n",
            false,
        )],
    );
    world.runtime.state().before_catalog_write(|store| {
        let row = constellation_store::contract::Catalog {
            name: CatalogName::official(),
            url: catalog::rule::OFFICIAL_URL.into(),
            origin: constellation_store::contract::CatalogOrigin::Official,
            revision: None,
            added_at: time::OffsetDateTime::UNIX_EPOCH,
            fetched_at: None,
        };
        store.write(|tx| tx.catalogs().put(&row)).unwrap();
    });
    let error = catalog::exec(
        &world.runtime,
        &World::origin(),
        catalog::Command::Fetch {
            name: Some(CatalogName::official()),
            dry_run: false,
        },
    )
    .settle()
    .0
    .unwrap_err();
    assert_eq!(error.code(), "catalog_changed");
    assert!(error.to_string().contains("retry"));
    assert!(!error.to_string().contains("remove"));
}

#[test]
fn bulk_fetch_reports_state_change_detail_for_recovery() {
    let world = World::new();
    let url = catalog::rule::OFFICIAL_URL;
    world.fakes.repository.publish(
        url,
        &[(
            "catalog.toml",
            b"schema = 1\nname = \"official\"\nowner = \"Official\"\ncontact = \"x\"\n",
            false,
        )],
    );
    world.runtime.state().before_catalog_write(|store| {
        let row = constellation_store::contract::Catalog {
            name: CatalogName::official(),
            url: catalog::rule::OFFICIAL_URL.into(),
            origin: constellation_store::contract::CatalogOrigin::Official,
            revision: None,
            added_at: time::OffsetDateTime::UNIX_EPOCH,
            fetched_at: None,
        };
        store.write(|tx| tx.catalogs().put(&row)).unwrap();
    });

    let error = catalog::exec(
        &world.runtime,
        &World::origin(),
        catalog::Command::Fetch {
            name: None,
            dry_run: false,
        },
    )
    .settle()
    .0
    .unwrap_err();
    let detail = error.to_string();

    assert_eq!(error.code(), "catalog_fetch_failed");
    assert_eq!(world.fakes.repository.fetches().len(), 1);
    assert!(detail.contains("catalog official changed during the operation"));
    assert!(detail.contains("constellation catalog show official"));
    assert!(detail.contains("retry"));
}

#[test]
fn same_address_replacement_is_preserved_by_fetch_and_remove() {
    for remove in [false, true] {
        let world = World::new();
        publish_catalog(&world);
        add(&world, false);
        world.runtime.state().before_catalog_write(|store| {
            store
                .write(|tx| {
                    let mut row = tx.catalogs().get(&"acme".parse().unwrap())?.unwrap();
                    row.added_at = time::OffsetDateTime::UNIX_EPOCH;
                    tx.catalogs().put(&row)
                })
                .unwrap();
        });
        let command = if remove {
            catalog::Command::Remove {
                name: "acme".parse().unwrap(),
                confirm: true,
                dry_run: false,
            }
        } else {
            catalog::Command::Fetch {
                name: Some("acme".parse().unwrap()),
                dry_run: false,
            }
        };
        let error = catalog::exec(&world.runtime, &World::origin(), command)
            .settle()
            .0
            .unwrap_err();
        assert_eq!(error.code(), "catalog_changed");
        assert!(error.to_string().contains("retry"));
        let row = world
            .runtime
            .state()
            .store()
            .read()
            .unwrap()
            .catalogs()
            .get(&"acme".parse().unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(row.url, URL);
        assert_eq!(row.added_at, time::OffsetDateTime::UNIX_EPOCH);
    }
}

#[test]
fn removal_that_loses_target_reports_known_catalogs() {
    let world = World::new();
    publish_catalog(&world);
    add(&world, false);
    world.runtime.state().before_catalog_write(|store| {
        store
            .write(|tx| tx.catalogs().delete(&"acme".parse().unwrap()).map(|_| ()))
            .unwrap();
    });
    let error = catalog::exec(
        &world.runtime,
        &World::origin(),
        catalog::Command::Remove {
            name: "acme".parse().unwrap(),
            confirm: true,
            dry_run: false,
        },
    )
    .settle()
    .0
    .unwrap_err();
    assert_eq!(error.code(), "catalog_unknown");
    assert!(error.to_string().contains("official"));
}

/// What `catalog show acme` reports: its state and whether it read plugins.
fn shown(world: &World) -> Result<(catalog::CatalogState, bool), String> {
    let finished = catalog::exec(
        &world.runtime,
        &World::origin(),
        catalog::Command::Show {
            name: "acme".parse().unwrap(),
        },
    );
    match finished.settle().0 {
        Ok(catalog::Outcome::Shown(status)) => Ok((status.state, status.contents.is_some())),
        Ok(_) => panic!("not a show"),
        Err(err) => Err(err.code().to_owned()),
    }
}

/// A competing `catalog add acme` run at a checkpoint of another command
/// that owns the catalog's objects: on that command's own thread, where it
/// is refused at once, or on a thread of its own, where it waits.
fn compete(
    world: &World,
    inline: bool,
) -> (
    impl FnOnce() -> Result<AddResult, String>,
    impl FnOnce(&constellation_store::Store) + Send + 'static,
) {
    use std::sync::{Arc, Mutex};

    let slot = Arc::new(Mutex::new(None));
    let rival = Rival::new(world);
    let armed = Arc::clone(&slot);
    let action = move |_: &constellation_store::Store| {
        // Either way a handle settles it, so both runs read it alike.
        let handle = if inline {
            let result = rival.add();
            std::thread::spawn(move || result)
        } else {
            std::thread::spawn(move || rival.add())
        };
        *armed.lock().unwrap() = Some(handle);
    };
    let settle = move || {
        let handle = slot.lock().unwrap().take().expect("the checkpoint ran");
        handle.join().unwrap()
    };
    (settle, action)
}

#[test]
fn a_name_re_added_after_removal_commits_keeps_a_readable_store() {
    for inline in [true, false] {
        let world = World::new();
        publish_catalog(&world);
        add(&world, false);
        let (settle, action) = compete(&world, inline);
        world.runtime.state().before_catalog_cleanup(action);
        catalog::exec(
            &world.runtime,
            &World::origin(),
            catalog::Command::Remove {
                name: "acme".parse().unwrap(),
                confirm: true,
                dry_run: false,
            },
        )
        .settle()
        .0
        .unwrap();
        let competitor = settle();
        if inline {
            // Between the removal's commit and its cleanup no add records a
            // store the cleanup then deletes: the catalog is simply gone.
            assert_eq!(shown(&world), Err(String::from("catalog_unknown")));
            assert_eq!(competitor, Err(String::from("store_lock_reentrant")));
        } else {
            // An add that waits for the removal keeps a readable store.
            assert_eq!(shown(&world), Ok((catalog::CatalogState::Fetched, true)));
            assert_eq!(competitor, Ok(AddResult::Added));
        }
    }
}

#[test]
fn a_failed_first_fetch_keeps_objects_another_attempt_published() {
    for inline in [true, false] {
        let world = World::new();
        publish_catalog(&world);
        let (settle, action) = compete(&world, inline);
        world.runtime.state().before_catalog_fetch(action);
        // The first add's address has nothing published, so its fetch fails.
        let failed = catalog::exec(
            &world.runtime,
            &World::origin(),
            catalog::Command::Add {
                name: "acme".parse().unwrap(),
                url: String::from("https://example.com/acme/missing.git"),
                dry_run: false,
            },
        )
        .settle()
        .0
        .unwrap_err();
        assert_eq!(failed.code(), "catalog_fetch_failed");
        let competitor = settle();
        if inline {
            // While the failing add owns the store, no other add records a
            // store the failure then deletes.
            assert_eq!(shown(&world), Err(String::from("catalog_unknown")));
            assert_eq!(competitor, Err(String::from("store_lock_reentrant")));
        } else {
            // An add that waits publishes after the failed add cleaned up,
            // and keeps its objects.
            assert_eq!(shown(&world), Ok((catalog::CatalogState::Fetched, true)));
            assert_eq!(competitor, Ok(AddResult::Added));
        }
    }
}

#[test]
fn a_failed_add_retry_keeps_an_existing_catalog_without_a_revision() {
    let world = World::new();
    // A valid pending third-party row: no revision, and objects at its path
    // that this attempt did not create. Nothing is published at its address.
    let name: CatalogName = "acme".parse().unwrap();
    let row = constellation_store::contract::Catalog {
        name: name.clone(),
        url: String::from(URL),
        origin: constellation_store::contract::CatalogOrigin::ThirdParty,
        revision: None,
        added_at: time::OffsetDateTime::UNIX_EPOCH,
        fetched_at: None,
    };
    world
        .runtime
        .state()
        .store()
        .write(|tx| tx.catalogs().put(&row))
        .unwrap();
    let marker = world.home.join("catalogs/acme/objects/marker");
    world.fakes.tree.put_file(&marker, b"kept", false);

    let error = catalog::exec(
        &world.runtime,
        &World::origin(),
        catalog::Command::Add {
            name: name.clone(),
            url: String::from(URL),
            dry_run: false,
        },
    )
    .settle()
    .0
    .unwrap_err();
    assert_eq!(error.code(), "catalog_fetch_failed");
    assert_eq!(world.fakes.tree.file(&marker), Some(b"kept".to_vec()));
    let kept = world
        .runtime
        .state()
        .store()
        .read()
        .unwrap()
        .catalogs()
        .get(&name)
        .unwrap()
        .unwrap();
    assert_eq!(kept, row);
}

/// A fetched `acme` whose stored address was recorded with credentials, as
/// one added before catalog addresses were checked, and a published
/// repository at that address that a fetch would succeed against.
fn legacy_credential_world() -> (World, constellation_store::contract::Catalog) {
    let world = World::new();
    publish_catalog(&world);
    add(&world, false);
    world.fakes.repository.publish(
        LEGACY_URL,
        &[(
            "catalog.toml",
            b"schema = 1\nname = \"acme\"\nowner = \"Acme\"\ncontact = \"x\"\n",
            false,
        )],
    );
    let name: CatalogName = "acme".parse().unwrap();
    let row = world
        .runtime
        .state()
        .store()
        .write(|tx| {
            let mut row = tx.catalogs().get(&name)?.unwrap();
            row.url = LEGACY_URL.to_owned();
            tx.catalogs().put(&row)?;
            Ok(row)
        })
        .unwrap();
    (world, row)
}

#[test]
fn fetch_refuses_a_stored_address_with_credentials_before_any_fetch_or_write() {
    for (name, dry_run) in [
        (Some("acme"), false),
        (None, false),
        (Some("acme"), true),
        (None, true),
    ] {
        let (world, before) = legacy_credential_world();
        let acme_fetches = || {
            world
                .fakes
                .repository
                .fetches()
                .iter()
                .filter(|(store, _, _)| store.ends_with("catalogs/acme"))
                .count()
        };
        let fetches = acme_fetches();
        let error = catalog::exec(
            &world.runtime,
            &World::origin(),
            catalog::Command::Fetch {
                name: name.map(|name| name.parse().unwrap()),
                dry_run,
            },
        )
        .settle()
        .0
        .unwrap_err();
        let shown = format!("{error} {error:?}");
        assert!(!shown.contains("hunter2"), "{name:?} {dry_run}: {shown}");
        assert!(!shown.contains("user:"), "{name:?} {dry_run}: {shown}");
        let expected = if name.is_some() {
            "catalog_url_invalid"
        } else {
            "catalog_fetch_failed"
        };
        assert_eq!(error.code(), expected, "{name:?} {dry_run}");
        assert_eq!(
            acme_fetches(),
            fetches,
            "{name:?} {dry_run}: Git was asked to fetch"
        );
        let after = world
            .runtime
            .state()
            .store()
            .read()
            .unwrap()
            .catalogs()
            .get(&"acme".parse().unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(after, before, "{name:?} {dry_run}");
        assert!(
            world
                .fakes
                .tree
                .describe()
                .contains_key(&world.home.join("catalogs/acme")),
            "{name:?} {dry_run}: fetched content was removed"
        );
    }
}

#[test]
fn bulk_dry_run_refusal_omits_fetched_suffix() {
    let (world, _) = legacy_credential_world();
    world.fakes.repository.publish(
        catalog::rule::OFFICIAL_URL,
        &[(
            "catalog.toml",
            b"schema = 1\nname = \"official\"\nowner = \"Official\"\ncontact = \"x\"\n",
            false,
        )],
    );
    let error = catalog::exec(
        &world.runtime,
        &World::origin(),
        catalog::Command::Fetch {
            name: None,
            dry_run: true,
        },
    )
    .settle()
    .0
    .unwrap_err();
    assert_eq!(error.code(), "catalog_fetch_failed");
    let detail = error.to_string();
    assert!(
        !detail.contains("hunter2"),
        "dry run leaked credentials: {detail}"
    );
    assert!(
        !detail.contains("; fetched:"),
        "dry run must not claim any catalog was fetched: {detail}"
    );
    assert!(
        !detail.contains("fetched: official"),
        "dry run planned official but fetched nothing: {detail}"
    );

    let error = catalog::exec(
        &world.runtime,
        &World::origin(),
        catalog::Command::Fetch {
            name: None,
            dry_run: false,
        },
    )
    .settle()
    .0
    .unwrap_err();
    assert_eq!(error.code(), "catalog_fetch_failed");
    let detail = error.to_string();
    assert!(
        !detail.contains("hunter2"),
        "fetch leaked credentials: {detail}"
    );
    assert!(
        detail.contains("; fetched: official"),
        "a real fetch must still report what succeeded: {detail}"
    );
}

#[test]
fn changed_catalog_remedy_retains_the_selected_home() {
    use constellation_core::host::{Host, Machine};
    use constellation_core::{Env, Runtime};
    use constellation_store::Store;

    for flag in [false, true] {
        let world = World::new();
        let selected = world.temp.path().join("selected home's registry");
        let env = Env::from_vars([("CONSTELLATION_ROOT", selected.as_os_str())]);
        let machine = Machine::from_env(&env, &selected, flag.then_some(selected.as_path()));
        let runtime = Runtime::new(
            &selected,
            Host::new(Store::open(&selected), machine, world.fakes.ports()),
        );
        world.fakes.repository.publish(
            catalog::rule::OFFICIAL_URL,
            &[(
                "catalog.toml",
                b"schema = 1\nname = \"official\"\nowner = \"Official\"\ncontact = \"x\"\n",
                false,
            )],
        );
        runtime.state().before_catalog_write(|store| {
            let row = constellation_store::contract::Catalog {
                name: CatalogName::official(),
                url: catalog::rule::OFFICIAL_URL.into(),
                origin: constellation_store::contract::CatalogOrigin::Official,
                revision: None,
                added_at: time::OffsetDateTime::UNIX_EPOCH,
                fetched_at: None,
            };
            store.write(|tx| tx.catalogs().put(&row)).unwrap();
        });
        let error = catalog::exec(
            &runtime,
            &World::origin(),
            catalog::Command::Fetch {
                name: Some(CatalogName::official()),
                dry_run: false,
            },
        )
        .settle()
        .0
        .unwrap_err();
        let quoted = selected.display().to_string().replace('\'', "'\\''");
        assert!(
            error.to_string().contains(&format!(
                "constellation catalog show official --root '{quoted}'"
            )),
            "{error}"
        );
        assert!(!world.home.exists());
    }
}

/// A NUL byte cannot be a directory, so the registry stays on `store` while
/// the machine home (and therefore the staged path) may still name one.
fn runtime_for(
    world: &World,
    store: &std::path::Path,
    machine: constellation_core::host::Machine,
) -> constellation_core::Runtime {
    use constellation_core::Runtime;
    use constellation_core::host::Host;
    use constellation_store::Store;
    use cw_base::Clock;
    use time::macros::datetime;

    Runtime::new(
        store,
        Host::new(Store::open(store), machine, world.fakes.ports()),
    )
    .with_clock(Clock::fixed(datetime!(2026-12-12 12:00 UTC)))
}

fn publish_notes(world: &World) {
    let revision = world
        .fakes
        .repository
        .publish("https://example.com/acme/notes.git", &plugin_root());
    let digest = "sha256:1111111111111111111111111111111111111111111111111111111111111111";
    world.fakes.repository.publish(
        URL,
        &[
            (
                "catalog.toml",
                b"schema = 1\nname = \"acme\"\nowner = \"Acme\"\ncontact = \"x\"\n",
                false,
            ),
            (
                "plugins/notes.toml",
                entry(digest, &revision).as_bytes(),
                false,
            ),
        ],
    );
}

fn add_notes(runtime: &constellation_core::Runtime) {
    let catalog::Outcome::Added(report) = catalog::exec(
        runtime,
        &World::origin(),
        catalog::Command::Add {
            name: "acme".parse().unwrap(),
            url: String::from(URL),
            dry_run: false,
        },
    )
    .settle()
    .0
    .unwrap() else {
        panic!("not an add");
    };
    assert_eq!(report.result, AddResult::Added);
}

fn plan_notes(runtime: &constellation_core::Runtime, upgrade: bool) -> plugin::ChangeReport {
    let change = plugin::Change {
        plugin: "acme/notes".parse().unwrap(),
        version: Some("1.0.0".parse().unwrap()),
        digest: None,
        confirm: false,
    };
    let command = if upgrade {
        plugin::Command::Upgrade(change)
    } else {
        plugin::Command::Install(change)
    };
    let plugin::Outcome::Changed(report) = plugin::exec(runtime, &World::origin(), command)
        .settle()
        .0
        .unwrap()
    else {
        panic!("not a plan");
    };
    assert_eq!(report.result, plugin::ChangeResult::Planned);
    assert_eq!(report.steps.len(), 6, "{:?}", report.steps);
    *report
}

fn record_older_notes(runtime: &constellation_core::Runtime) {
    let row = constellation_store::contract::PluginInstall {
        catalog: "acme".parse().unwrap(),
        name: "notes".parse().unwrap(),
        namespace: "notes".parse().unwrap(),
        tool: "orbit".parse().unwrap(),
        version: "0.9.0".parse().unwrap(),
        source: String::from(URL),
        revision: String::from("0123456789abcdef0123456789abcdef01234567"),
        digest: "sha256:2222222222222222222222222222222222222222222222222222222222222222"
            .parse()
            .unwrap(),
        verified_at: time::OffsetDateTime::UNIX_EPOCH,
        installed_at: time::OffsetDateTime::UNIX_EPOCH,
    };
    runtime
        .state()
        .store()
        .write(|tx| tx.plugin_installs().put(&row))
        .unwrap();
}

fn hold_notes(world: &World) {
    world
        .server
        .lock()
        .unwrap()
        .plugins
        .push(serde_json::json!({"name": "notes", "version": "0.9.0"}));
}

/// The command inside a plan's hand step, after the outer prose is removed.
fn hand_command(step: &str, upgrade: bool) -> &str {
    let suffix = if upgrade {
        "`; Orbit disables it if it asks for more"
    } else {
        "`"
    };
    step.strip_prefix("run `")
        .and_then(|rest| rest.strip_suffix(suffix))
        .unwrap_or_else(|| panic!("plan step lost outer prose: {step}"))
}

fn assert_unrepresentable_hand(step: &str, upgrade: bool, path: &std::path::Path) {
    let inner = hand_command(step, upgrade);
    assert!(
        inner.contains("Cannot render a POSIX shell command for path"),
        "{inner}"
    );
    let rendered = format!("{path:?}");
    assert!(
        inner.contains(&rendered),
        "path {rendered} missing from {inner}"
    );
    assert!(
        !inner.contains('`') && !inner.chars().any(char::is_control),
        "{inner}"
    );
}

#[test]
fn install_and_upgrade_plans_keep_outer_prose_for_an_unrepresentable_staged_path() {
    let world = World::new();
    world.ready_orbit();
    let home = world.home.join("staged\0bad");
    let machine = constellation_core::host::Machine::new(
        &home,
        Some(&world.user_home),
        vec![world.path_dir.clone()],
    );
    let runtime = runtime_for(&world, &world.home, machine);
    publish_notes(&world);
    add_notes(&runtime);

    let staged = rule::staged_dir(
        &home,
        &"acme/notes".parse().unwrap(),
        &"1.0.0".parse().unwrap(),
    );
    let install = plan_notes(&runtime, false);
    assert_unrepresentable_hand(&install.steps[4], false, &staged);
    assert!(
        install.next.starts_with("then "),
        "a representable follow-up keeps the then prefix: {}",
        install.next
    );

    hold_notes(&world);
    record_older_notes(&runtime);
    let upgrade = plan_notes(&runtime, true);
    assert_unrepresentable_hand(&upgrade.steps[4], true, &staged);
    assert!(upgrade.next.starts_with("then "), "{}", upgrade.next);
}

#[test]
fn install_and_upgrade_plans_keep_outer_prose_for_an_unrepresentable_scope() {
    let world = World::new();
    let scope = world.home.join("scope\0bad");
    let machine = constellation_core::host::Machine::new(
        &world.home,
        Some(&world.user_home),
        vec![world.path_dir.clone()],
    )
    .with_root_flag()
    .with_dir(&constellation_core::host::ORBIT_ROOT, &scope);
    let runtime = runtime_for(&world, &world.home, machine);
    publish_notes(&world);
    add_notes(&runtime);
    world.put_program(&world.path_dir.join("orbit"), None, "orbit 0.60.0");
    world
        .fakes
        .tree
        .put_file(&scope.join("config.toml"), b"", false);

    let install = plan_notes(&runtime, false);
    assert_unrepresentable_hand(&install.steps[4], false, &scope);
    assert!(
        install
            .next
            .starts_with("cannot render a POSIX shell command for path "),
        "{}",
        install.next
    );
    assert!(
        install.next.contains(&format!("{scope:?}")),
        "{}",
        install.next
    );
    assert!(
        !install.next.contains("printf "),
        "follow-up refusal must stay prose: {}",
        install.next
    );
    assert!(
        !install.next.starts_with("then "),
        "unrepresentable ORBIT_ROOT is not a then command: {}",
        install.next
    );

    hold_notes(&world);
    record_older_notes(&runtime);
    let upgrade = plan_notes(&runtime, true);
    assert_unrepresentable_hand(&upgrade.steps[4], true, &scope);
    assert!(!upgrade.next.starts_with("then "), "{}", upgrade.next);
}

#[test]
fn plan_steps_escape_backticks_and_newlines_inside_delimiters() {
    let world = World::new();
    // The store creates this directory at mode 0700. Creating it first would
    // leave a looser parent, which the private-root check refuses.
    let home = world.home.join("staged`touch PWNED`\nline");
    let scope = home.join("scope`id`\nroot");
    let machine = constellation_core::host::Machine::new(
        &home,
        Some(&world.user_home),
        vec![world.path_dir.clone()],
    )
    .with_root_flag()
    .with_dir(&constellation_core::host::ORBIT_ROOT, &scope);
    let runtime = runtime_for(&world, &home, machine);
    publish_notes(&world);
    add_notes(&runtime);
    world.put_program(&world.path_dir.join("orbit"), None, "orbit 0.60.0");
    world
        .fakes
        .tree
        .put_file(&scope.join("config.toml"), b"", false);

    let install = plan_notes(&runtime, false);
    let install_inner = hand_command(&install.steps[4], false);
    assert!(
        !install_inner.contains('`') && !install_inner.chars().any(char::is_control),
        "{install_inner}"
    );
    assert!(
        install_inner.contains("plugin add"),
        "escaped command dropped the verb: {install_inner}"
    );
    assert!(install.next.starts_with("then "), "{}", install.next);

    hold_notes(&world);
    record_older_notes(&runtime);
    let upgrade = plan_notes(&runtime, true);
    let upgrade_inner = hand_command(&upgrade.steps[4], true);
    assert!(
        !upgrade_inner.contains('`') && !upgrade_inner.chars().any(char::is_control),
        "{upgrade_inner}"
    );
    assert!(
        upgrade_inner.contains("plugin upgrade"),
        "escaped command dropped the verb: {upgrade_inner}"
    );
    assert!(upgrade.next.starts_with("then "), "{}", upgrade.next);
}
