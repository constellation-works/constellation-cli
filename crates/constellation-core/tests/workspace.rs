//! Resume every Hub and node setup boundary against the real registry.

#![allow(clippy::unwrap_used, reason = "fixture setup and expected outcomes")]

mod support;

use constellation_core::app::{hub, node};
use constellation_core::contract::Tool;
use std::path::Path;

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
