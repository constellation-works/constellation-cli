//! Resume every Hub and node setup boundary against the real registry.

#![allow(clippy::unwrap_used, reason = "fixture setup and expected outcomes")]

mod support;

use constellation_core::app::{hub, node, status, template};
use constellation_core::contract::{Digest, TemplateKind, Tool};
use std::path::{Path, PathBuf};

use support::World;

fn setup(world: &World, child: bool) -> Result<(), constellation_core::Error> {
    let request = Box::new(hub::SetupRequest {
        name: Some(if child { "toolkit" } else { "workshop" }.parse().unwrap()),
        hub: child.then(|| "workshop".to_owned()),
        tools: vec![Tool::Formation],
        ..Default::default()
    });
    if child {
        node::exec(
            &world.runtime,
            &World::origin(),
            node::Command::Init(request),
        )
        .settle()
        .0
        .map(|_| ())
    } else {
        hub::exec(
            &world.runtime,
            &World::origin(),
            hub::Command::Init(request),
        )
        .settle()
        .0
        .map(|_| ())
    }
}

fn state(child: bool, interrupt: Option<&'static str>) -> String {
    let mut world = World::with_machine(|machine| machine.with_cwd(Path::new("/work")));
    world.ready_orbit();
    world.put_program(&world.path_dir.join("formation"), None, "formation 0.4.0");
    if child {
        setup(&world, false).unwrap();
        world.second_identity();
    }
    if let Some(step) = interrupt {
        world.runtime.state().interrupt_once(step);
        assert_eq!(
            setup(&world, child).unwrap_err().code(),
            "interrupted_step",
            "{step}"
        );
    }
    setup(&world, child).unwrap();
    let snapshot = world.runtime.state().store().read().unwrap();
    let bindings = snapshot.orbit_bindings().all().unwrap();
    let server = world.server.lock().unwrap();
    assert_eq!(bindings.len(), 1 + usize::from(child));
    assert_eq!(server.workspaces.len(), bindings.len());
    world.normalized((
        snapshot.workspaces().all().unwrap(),
        snapshot.hubs().all().unwrap(),
        snapshot.memberships().all().unwrap(),
        bindings,
        &server.workspaces,
        world.fakes.tree.describe(),
    ))
}

#[test]
fn every_hub_and_node_step_resumes_to_the_same_tree_and_registry() {
    for child in [false, true] {
        let clean = state(child, None);
        for step in [
            "check", "reserve", "create", "identify", "orbit", "tools", "ready",
        ] {
            assert_eq!(
                state(child, Some(step)),
                clean,
                "child={child}, step={step}"
            );
        }
    }
}

fn register_template(world: &World, name: &str, source: &str) -> Digest {
    let finished = template::exec(
        &world.runtime,
        &World::origin(),
        template::Command::Register(Box::new(template::RegisterRequest {
            name: name.parse().unwrap(),
            source: source.to_owned(),
            kind: Some(TemplateKind::Hub),
            summary: None,
            subdir: None,
            revision: None,
            refresh: false,
            digest: None,
            dry_run: false,
        })),
    );
    let template::Outcome::Registered(report) = finished.settle().0.unwrap() else {
        panic!("register did not report registered");
    };
    report.digest
}

fn remove_template(world: &World, name: &str, dry_run: bool) -> template::RemoveReport {
    let finished = template::exec(
        &world.runtime,
        &World::origin(),
        template::Command::Remove {
            name: name.parse().unwrap(),
            confirm: !dry_run,
            dry_run,
        },
    );
    let template::Outcome::Removed(report) = finished.settle().0.unwrap() else {
        panic!("remove did not report removed");
    };
    report
}

#[test]
fn remove_dry_run_predicts_a_snapshot_kept_for_a_record_only_ghost() {
    let world = World::new();
    let source: PathBuf = world.home.join("template-source");
    world
        .fakes
        .tree
        .put_file(&source.join("README.md"), b"hello\n", false);
    let source_text = source.display().to_string();
    let digest = register_template(&world, "other", &source_text);
    let ghost_digest = register_template(&world, "ghost", &source_text);
    assert_eq!(
        digest, ghost_digest,
        "both names share one snapshot for the test"
    );
    let ghost_name: constellation_core::contract::TemplateName = "ghost".parse().unwrap();
    world
        .runtime
        .state()
        .store()
        .write(|tx| tx.templates().delete(&ghost_name))
        .unwrap();
    let templates = world.runtime.state().machine().templates_dir();
    let snapshot = templates.join(format!("sha256-{}", digest.hex()));
    let record = templates.join(format!("sha256-{}.toml", digest.hex()));
    assert!(
        world.fakes.tree.describe().contains_key(&snapshot),
        "the snapshot exists before the dry run"
    );
    assert!(
        world.fakes.tree.describe().contains_key(&record),
        "the record exists before the dry run"
    );
    let tree_before = world.fakes.tree.describe();
    let dry = remove_template(&world, "other", true);
    assert!(dry.dry_run, "the prediction is a dry run");
    assert_eq!(dry.digest, digest, "the prediction is for this snapshot");
    assert!(
        !dry.snapshot_removed,
        "the record names a ghost with no row, so the snapshot is kept"
    );
    assert_eq!(
        world.fakes.tree.describe(),
        tree_before,
        "a dry run writes nothing"
    );
    let real = remove_template(&world, "other", false);
    assert!(!real.dry_run, "the real run is not a dry run");
    assert_eq!(
        dry.snapshot_removed, real.snapshot_removed,
        "the dry run predicts the real run"
    );
    assert!(
        !real.snapshot_removed,
        "the real run keeps a snapshot its record still names"
    );
    assert!(
        world.fakes.tree.describe().contains_key(&snapshot),
        "the real run keeps the snapshot"
    );
    assert!(
        world.fakes.tree.file(&record).is_some(),
        "the real run keeps the record"
    );
    let rows = world
        .runtime
        .state()
        .store()
        .read()
        .unwrap()
        .templates()
        .all()
        .unwrap();
    assert!(
        !rows.iter().any(|row| row.name.as_str() == "other"),
        "the real run forgets the removed name"
    );
}

#[test]
fn template_kind_mismatch_renders_on_one_line() {
    let err = template::Error::WrongKind {
        name: "my-hub".to_owned(),
        actual: TemplateKind::Hub,
        wanted: TemplateKind::Node,
        known: vec!["alpha".to_owned(), "beta".to_owned()],
    };
    let message = err.to_string();
    assert!(
        !message.contains('\n') && !message.contains('\r'),
        "the message stays on one line, got: {message:?}"
    );
    assert!(
        message.contains("alpha, beta"),
        "the message lists the known templates, got: {message:?}"
    );
}

/// The `hub` verb takes no `--hub`, so a pending Hub inside another Hub is
/// resumed by the form that setup accepts, and `status` prints that one.
#[test]
fn status_resumes_a_pending_nested_hub_with_a_command_setup_accepts() {
    let mut world = World::with_machine(|machine| machine.with_cwd(Path::new("/work")));
    world.ready_orbit();
    let init = |world: &World, name: &str| {
        hub::exec(
            &world.runtime,
            &World::origin(),
            hub::Command::Init(Box::new(hub::SetupRequest {
                name: Some(name.parse().unwrap()),
                path: Some(format!("/work space/{name}")),
                without_orbit: name == "workshop",
                ..Default::default()
            })),
        )
        .settle()
        .0
        .unwrap();
    };
    init(&world, "portfolio");
    world.second_identity();
    init(&world, "workshop");
    node::exec(
        &world.runtime,
        &World::origin(),
        node::Command::Register(Box::new(hub::SetupRequest {
            path: Some(String::from("/work space/workshop")),
            hub: Some(String::from("portfolio")),
            without_orbit: true,
            ..Default::default()
        })),
    )
    .settle()
    .0
    .unwrap();

    let (shown, _) = status::exec(&world.runtime, &World::origin(), status::Command::Show).settle();
    let status::Outcome::Shown(report) = shown.unwrap();
    let steps: Vec<&str> = report
        .next
        .iter()
        .map(|next| next.command.as_str())
        .filter(|command| command.starts_with("constellation hub ") && command.contains("workshop"))
        .collect();
    assert_eq!(
        steps,
        ["constellation hub init workshop --path '/work space/workshop'"],
        "{:?}",
        report.next
    );
    assert!(
        report
            .next
            .iter()
            .all(|next| !next.command.contains("hub init") || !next.command.contains("--hub")),
        "no hub command is printed with --hub: {:?}",
        report.next
    );

    // The printed command is accepted and resumes the setup.
    let request = hub::SetupRequest {
        name: Some("workshop".parse().unwrap()),
        path: Some(String::from("/work space/workshop")),
        without_orbit: true,
        ..Default::default()
    };
    hub::exec(
        &world.runtime,
        &World::origin(),
        hub::Command::Init(Box::new(request)),
    )
    .settle()
    .0
    .unwrap();
    let snapshot = world.runtime.state().store().read().unwrap();
    assert_eq!(snapshot.memberships().all().unwrap().len(), 1);
}
