//! The `tool` app against a real registry and fakes for every other port:
//! verified installs, failures that change nothing, upgrades, rollbacks,
//! uninstalls and external installs left alone (STD-02 R20).
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    reason = "integration tests assert fixture setup"
)]
#![expect(
    clippy::disallowed_methods,
    reason = "a test checks that a dry run created no registry file"
)]

mod support;

use constellation_core::Error;
use constellation_core::app::tool::{
    self, Command, InstallResult, Outcome, Source, Target, ToolState, UpgradeAction,
};
use constellation_core::contract::{Tool, Version};
use std::str::FromStr;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use support::World;

/// How long a worker may take to say it started.
const STARTED_DEADLINE: Duration = Duration::from_secs(5);

/// How long a mutation is watched for finishing while it should be blocked.
const HELD_WINDOW: Duration = Duration::from_millis(300);

/// How long a mutation may take to finish once nothing blocks it.
const FINISH_DEADLINE: Duration = Duration::from_secs(5);

/// A way to make one step of an install fail.
type Failure = Box<dyn Fn(&World)>;

fn run(world: &World, command: Command) -> Result<Outcome, Error> {
    tool::exec(&world.runtime, &World::origin(), command)
        .settle()
        .0
}

fn install(world: &World, version: Option<&str>) -> Result<Outcome, Error> {
    run(
        world,
        Command::Install {
            tool: Tool::Orbit,
            version: version.map(|text| Version::from_str(text).unwrap()),
            dry_run: false,
        },
    )
}

/// The tree under the home directory, with the home's path written
/// `<home>`, to compare two worlds.
fn relative_tree(world: &World) -> Vec<(std::path::PathBuf, String)> {
    let home = world.home.display().to_string();
    world
        .fakes
        .tree
        .describe()
        .into_iter()
        .filter_map(|(path, text)| {
            let relative = path.strip_prefix(&world.home).ok()?.to_path_buf();
            Some((relative, text.replace(&home, "<home>")))
        })
        .collect()
}

fn linked(world: &World) -> Option<String> {
    world
        .fakes
        .tree
        .describe()
        .get(&world.home.join("bin/orbit"))
        .cloned()
}

#[test]
fn install_links_a_verified_release_and_a_second_run_changes_nothing() {
    let world = World::new();
    world.publish("0.60.0");
    let Outcome::Installed(report) = install(&world, None).unwrap() else {
        panic!()
    };
    assert_eq!(report.result, InstallResult::Installed);
    assert_eq!(report.version.to_string(), "0.60.0");
    assert_eq!(report.verified_by.as_deref(), Some("fake-release-key"));
    let binary = world.home.join("tools/orbit/0.60.0/orbit");
    assert_eq!(linked(&world), Some(format!("link {}", binary.display())));
    assert!(
        world
            .fakes
            .tree
            .file(&world.home.join("tools/orbit/0.60.0/receipt.json"))
            .is_some()
    );
    assert!(
        world
            .fakes
            .tree
            .file(&world.home.join("tools/orbit/.incoming/orbit-checksums.txt"))
            .is_none()
    );

    let tree = world.fakes.tree.describe();
    let rows = world.rows();
    let Outcome::Installed(again) = install(&world, None).unwrap() else {
        panic!()
    };
    assert_eq!(again.result, InstallResult::Unchanged);
    assert_eq!(
        world.fakes.tree.describe(),
        tree,
        "the second run changed the tree"
    );
    assert_eq!(world.rows(), rows, "the second run changed the registry");

    let Outcome::Shown(status) = run(&world, Command::Show { tool: Tool::Orbit }).unwrap() else {
        panic!()
    };
    assert_eq!(status.state, ToolState::Installed);
    assert_eq!(status.source, Some(Source::Managed));
    assert_eq!(status.verified.as_deref(), Some("signature"));
}

#[test]
fn a_changed_byte_a_bad_signature_or_a_wrong_version_leaves_the_linked_version_running() {
    for (case, code) in [
        ("archive", "checksum_mismatch"),
        ("signature", "signature_invalid"),
        ("version", "version_mismatch"),
    ] {
        let world = World::new();
        world.publish("0.59.0");
        install(&world, Some("0.59.0")).unwrap();
        let before = linked(&world);
        let rows = world.rows();
        world.publish("0.60.0");
        let target = world.runtime.state().machine().target().unwrap();
        match case {
            "archive" => world.tamper("0.60.0", &format!("orbit-{target}.tar.gz")),
            "signature" => world.tamper("0.60.0", "orbit-checksums.txt.sig"),
            _ => {
                world
                    .server
                    .lock()
                    .unwrap()
                    .reports
                    .insert(String::from("0.60.0"), String::from("0.59.9"));
            }
        }
        let err = install(&world, Some("0.60.0")).unwrap_err();
        assert_eq!(err.code(), code, "{case}: {err}");
        assert_eq!(linked(&world), before, "{case}: the link moved");
        assert_eq!(world.rows(), rows, "{case}: the registry changed");
        let incoming = world.home.join("tools/orbit/.incoming");
        assert!(
            !world
                .fakes
                .tree
                .describe()
                .keys()
                .any(|path| path.starts_with(&incoming)),
            "{case}: the download was kept"
        );
    }
}

#[test]
fn each_failed_step_resumes_to_the_same_end_as_a_clean_run() {
    let clean = World::new();
    clean.publish("0.60.0");
    install(&clean, None).unwrap();
    let expected_rows = clean.rows();
    let target = clean.runtime.state().machine().target().unwrap();

    let failures: Vec<(&str, Failure)> = vec![
        (
            "resolve",
            Box::new(|world: &World| {
                world
                    .server
                    .lock()
                    .unwrap()
                    .failing
                    .push(String::from("/releases/latest"))
            }),
        ),
        (
            "list",
            Box::new(|world: &World| {
                world
                    .server
                    .lock()
                    .unwrap()
                    .failing
                    .push(String::from("orbit-checksums.txt"))
            }),
        ),
        (
            "signature",
            Box::new(|world: &World| {
                world
                    .server
                    .lock()
                    .unwrap()
                    .failing
                    .push(String::from(".sig"))
            }),
        ),
        (
            "archive",
            Box::new(move |world: &World| {
                world
                    .server
                    .lock()
                    .unwrap()
                    .failing
                    .push(format!("orbit-{target}.tar.gz"))
            }),
        ),
        (
            "version",
            Box::new(|world: &World| {
                world
                    .server
                    .lock()
                    .unwrap()
                    .reports
                    .insert(String::from("0.60.0"), String::from("9.9.9"));
            }),
        ),
    ];
    let interrupts = ["unpack", "receipt", "link", "registry", "prune"]
        .into_iter()
        .map(|step| {
            let inject: Failure = Box::new(move |world| world.runtime.state().interrupt_once(step));
            (step, inject)
        });
    for (step, fail) in failures.into_iter().chain(interrupts) {
        let world = World::new();
        world.publish("0.60.0");
        fail(&world);
        install(&world, None).unwrap_err();
        {
            let mut server = world.server.lock().unwrap();
            server.failing.clear();
            server.reports.clear();
        }
        install(&world, None).unwrap();
        let tree = relative_tree(&world);
        let clean_tree = relative_tree(&clean);
        assert_eq!(tree, clean_tree, "{step}: the resumed run ended elsewhere");
        assert_eq!(
            world
                .rows()
                .replace(&world.home.display().to_string(), "<home>"),
            expected_rows.replace(&clean.home.display().to_string(), "<home>"),
            "{step}: the registry differs"
        );
    }
}

#[test]
fn upgrade_keeps_the_previous_version_and_install_of_it_relinks_without_a_download() {
    let world = World::new();
    world.publish("0.59.0");
    install(&world, Some("0.59.0")).unwrap();
    world.publish("0.60.0");
    let Outcome::Upgraded(report) = run(
        &world,
        Command::Upgrade {
            target: Target::One(Tool::Orbit),
            confirm: false,
            dry_run: false,
        },
    )
    .unwrap() else {
        panic!()
    };
    assert_eq!(report.items[0].action, UpgradeAction::Upgraded);
    assert_eq!(
        report.items[0].follow_ups,
        vec!["orbit workspace sync --all", "orbit clock repair"]
    );
    assert!(
        world
            .fakes
            .tree
            .file(&world.home.join("tools/orbit/0.59.0/orbit"))
            .is_some()
    );

    let downloads = world.downloads();
    let Outcome::Installed(back) = install(&world, Some("0.59.0")).unwrap() else {
        panic!()
    };
    assert_eq!(back.result, InstallResult::Relinked);
    assert_eq!(
        back.previous.map(|version| version.to_string()).as_deref(),
        Some("0.60.0")
    );
    assert_eq!(world.downloads(), downloads, "a rollback downloaded again");

    world.publish("0.61.0");
    world.server.lock().unwrap().latest = String::from("0.61.0");
    run(
        &world,
        Command::Upgrade {
            target: Target::One(Tool::Orbit),
            confirm: false,
            dry_run: false,
        },
    )
    .unwrap();
    let kept = world.fakes.tree.describe();
    assert!(
        kept.contains_key(&world.home.join("tools/orbit/0.59.0")),
        "the previous version was deleted"
    );
    assert!(
        !kept.contains_key(&world.home.join("tools/orbit/0.60.0")),
        "an older version was kept"
    );
}

#[test]
fn upgrade_all_without_confirm_only_plans() {
    let world = World::new();
    world.publish("0.59.0");
    install(&world, Some("0.59.0")).unwrap();
    world.publish("0.60.0");
    let tree = world.fakes.tree.describe();
    let Outcome::Upgraded(plan) = run(
        &world,
        Command::Upgrade {
            target: Target::All,
            confirm: false,
            dry_run: false,
        },
    )
    .unwrap() else {
        panic!()
    };
    assert!(!plan.applied);
    assert_eq!(plan.items[0].action, UpgradeAction::WouldUpgrade);
    assert_eq!(plan.items[1].action, UpgradeAction::SkippedAbsent);
    assert_eq!(world.fakes.tree.describe(), tree);
}

#[test]
fn uninstall_needs_confirm_removes_only_its_own_files_and_waits_for_dependents() {
    let world = World::new();
    world.publish("0.60.0");
    install(&world, None).unwrap();
    let err = run(
        &world,
        Command::Uninstall {
            tool: Tool::Orbit,
            confirm: false,
            dry_run: false,
        },
    )
    .unwrap_err();
    assert_eq!(err.code(), "confirm_required");

    let formation = world.path_dir.join("formation");
    world.put_program(&formation, None, "formation 0.4.0");
    let err = run(
        &world,
        Command::Uninstall {
            tool: Tool::Orbit,
            confirm: true,
            dry_run: false,
        },
    )
    .unwrap_err();
    assert_eq!(err.code(), "tool_needed");

    let world = World::new();
    world.publish("0.60.0");
    install(&world, None).unwrap();
    let Outcome::Uninstalled(report) = run(
        &world,
        Command::Uninstall {
            tool: Tool::Orbit,
            confirm: true,
            dry_run: false,
        },
    )
    .unwrap() else {
        panic!()
    };
    assert!(report.removed);
    assert_eq!(linked(&world), None);
    assert!(
        !world
            .fakes
            .tree
            .describe()
            .keys()
            .any(|path| path.starts_with(world.home.join("tools/orbit")))
    );
    assert_eq!(world.rows(), "[]");
}

#[test]
fn an_external_install_is_reported_and_never_touched() {
    let world = World::new();
    world.publish("0.60.0");
    let npm = world
        .user_home
        .join(".npm-global/lib/node_modules/@orbit-tools/cli/bin/orbit");
    world.put_program(&npm, Some(&world.path_dir.join("orbit")), "orbit 0.58.0");
    let tree = world.fakes.tree.describe();

    let Outcome::Shown(status) = run(&world, Command::Show { tool: Tool::Orbit }).unwrap() else {
        panic!()
    };
    assert_eq!(status.state, ToolState::Installed);
    assert_eq!(
        status.source.map(Source::label).as_deref(),
        Some("external (npm)")
    );

    let refused = [
        install(&world, None).unwrap_err(),
        run(
            &world,
            Command::Upgrade {
                target: Target::One(Tool::Orbit),
                confirm: false,
                dry_run: false,
            },
        )
        .unwrap_err(),
        run(
            &world,
            Command::Uninstall {
                tool: Tool::Orbit,
                confirm: true,
                dry_run: false,
            },
        )
        .unwrap_err(),
    ];
    for err in refused {
        assert_eq!(err.code(), "tool_external", "{err}");
    }
    assert!(refused_text_names_owner(
        &install(&world, None).unwrap_err().to_string()
    ));
    assert_eq!(
        world.fakes.tree.describe(),
        tree,
        "an external install was touched"
    );
    assert_eq!(world.downloads(), 0);
}

fn refused_text_names_owner(text: &str) -> bool {
    text.contains("npm") && text.contains("npm install --global @orbit-tools/cli@latest")
}

#[test]
fn a_tool_whose_releases_are_not_signed_is_not_yet_manageable() {
    let world = World::new();
    let err = run(
        &world,
        Command::Install {
            tool: Tool::Scribe,
            version: None,
            dry_run: false,
        },
    )
    .unwrap_err();
    assert_eq!(err.code(), "tool_not_manageable");
    assert!(
        err.to_string()
            .contains("npm install --global @orbit-tools/scribe"),
        "{err}"
    );
    assert!(world.calls().is_empty(), "a refused install ran a program");
}

#[test]
fn a_dry_run_install_writes_nothing() {
    let world = World::new();
    world.publish("0.60.0");
    let Outcome::Installed(plan) = run(
        &world,
        Command::Install {
            tool: Tool::Orbit,
            version: None,
            dry_run: true,
        },
    )
    .unwrap() else {
        panic!()
    };
    assert_eq!(plan.result, InstallResult::WouldInstall);
    assert!(world.fakes.tree.describe().is_empty());
    assert!(!world.home.join("registry.db").exists());
    assert_eq!(world.downloads(), 0);
}

/// The four commands that mutate a managed tool, each of which must own the
/// tool's lock first.
fn mutations() -> [Command; 4] {
    [
        Command::Install {
            tool: Tool::Orbit,
            version: Some(Version::from_str("0.61.0").unwrap()),
            dry_run: false,
        },
        Command::Upgrade {
            target: Target::One(Tool::Orbit),
            confirm: false,
            dry_run: false,
        },
        Command::Upgrade {
            target: Target::All,
            confirm: true,
            dry_run: false,
        },
        Command::Uninstall {
            tool: Tool::Orbit,
            confirm: true,
            dry_run: false,
        },
    ]
}

/// Run `command` on a worker thread while the test either holds Orbit's tool
/// lock (`hold`) or does not, and list every way it broke the locking
/// contract: finished or changed installed state before the lock was
/// released, finished before the release, or failed afterwards.
///
/// With `hold` false nothing blocks the worker, which is what a mutation
/// that bypassed acquisition looks like: [`a_mutation_that_skips_the_lock_is_caught`]
/// checks that this function reports it, so the regression below does not
/// rest on the worker being scheduled inside its watch window.
///
/// Both queues hold one message and each side sends once, so a send never
/// meets a full queue; if one did (a second send), the sender refuses by
/// panicking instead of waiting. Every wait on the worker has a deadline.
fn lock_violations(command: Command, hold: bool, window: Duration) -> Vec<String> {
    let world = World::new();
    world.publish("0.60.0");
    install(&world, Some("0.60.0")).unwrap();
    world.publish("0.61.0");
    world.server.lock().unwrap().latest = String::from("0.61.0");
    let before_tree = world.fakes.tree.describe();
    let before_rows = world.rows();
    let guard = hold.then(|| {
        cw_fs::Lock::acquire(
            &world.home.join("tool-orbit.lock"),
            "test holder",
            Duration::from_secs(1),
        )
        .unwrap()
    });
    let mut violations = Vec::new();
    std::thread::scope(|scope| {
        let guard = guard;
        let (started_tx, started_rx) = mpsc::sync_channel::<()>(1);
        let (done_tx, done_rx) = mpsc::sync_channel::<(Instant, Result<Outcome, Error>)>(1);
        let world_ref = &world;
        scope.spawn(move || {
            started_tx.try_send(()).expect("start queue is full");
            let result = run(world_ref, command);
            done_tx
                .try_send((Instant::now(), result))
                .expect("done queue is full");
        });
        if started_rx.recv_timeout(STARTED_DEADLINE).is_err() {
            violations.push(String::from("the worker did not start in time"));
        }
        let mut finished = done_rx.recv_timeout(window).ok();
        if finished.is_some() {
            violations.push(String::from(
                "the mutation finished while the lock was held",
            ));
        }
        if world.fakes.tree.describe() != before_tree {
            violations.push(String::from(
                "the file tree changed while the lock was held",
            ));
        }
        if world.rows() != before_rows {
            violations.push(String::from("the registry changed while the lock was held"));
        }
        let released = Instant::now();
        drop(guard);
        let Some((at, result)) = finished
            .take()
            .or_else(|| done_rx.recv_timeout(FINISH_DEADLINE).ok())
        else {
            violations.push(String::from(
                "the mutation did not finish after the release",
            ));
            return;
        };
        if hold && at < released {
            violations.push(String::from("the mutation finished before the release"));
        }
        if let Err(err) = result {
            violations.push(format!("the mutation failed: {err}"));
        }
    });
    violations
}

#[test]
fn mutations_wait_for_the_tool_lock_before_touching_installed_state() {
    for command in mutations() {
        let label = format!("{command:?}");
        assert_eq!(
            lock_violations(command, true, HELD_WINDOW),
            Vec::<String>::new(),
            "{label}"
        );
    }
}

#[test]
fn a_mutation_that_skips_the_lock_is_caught() {
    // Nothing holds the lock, so each mutation runs at once, as one that
    // never acquired it would. The watch window is long enough that the
    // worker's scheduling cannot hide it.
    for command in mutations() {
        let label = format!("{command:?}");
        let violations = lock_violations(command, false, FINISH_DEADLINE);
        for expected in [
            "the mutation finished while the lock was held",
            "the file tree changed while the lock was held",
            "the registry changed while the lock was held",
        ] {
            assert!(
                violations.iter().any(|found| found == expected),
                "{label}: {expected:?} not reported in {violations:?}"
            );
        }
    }
}
