//! The `status` app: what exists and what to do next, from reads only.
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    reason = "integration tests assert fixture setup"
)]
#![expect(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "a test sets up fixture files and checks that status created none"
)]

mod support;

use constellation_core::app::home::HomeState;
use constellation_core::app::status::{self, Command, Outcome, Report};
use constellation_core::app::tool::ToolState;
use constellation_core::app::{home, tool};
use constellation_core::contract::Tool;

use support::World;

fn status(world: &World) -> Result<Report, constellation_core::Error> {
    let (outcome, warning) = status::exec(&world.runtime, &World::origin(), Command::Show).settle();
    assert!(warning.is_none(), "status wrote an audit line: {warning:?}");
    outcome.map(|Outcome::Shown(report)| report)
}

#[test]
fn before_init_status_says_init_first_and_creates_nothing() {
    let world = World::new();
    let report = status(&world).unwrap();
    assert_eq!(report.home.state, HomeState::Absent);
    assert!(
        report.next[0].command.ends_with("constellation init"),
        "{:?}",
        report.next
    );
    assert!(
        report
            .next
            .iter()
            .any(|next| next.command == "constellation tool install orbit")
    );
    assert!(
        report
            .next
            .iter()
            .any(|next| next.command == "npm install --global @orbit-tools/scribe")
    );
    assert!(!world.home.exists(), "status created the home directory");
    assert!(world.fakes.tree.describe().is_empty());
}

#[test]
fn after_init_and_install_status_moves_on_to_first_run_setup() {
    let world = World::new();
    let init = home::Command::Init {
        skill_dir: None,
        dry_run: false,
        completions: Vec::new(),
    };
    home::exec(&world.runtime, &World::origin(), init)
        .settle()
        .0
        .unwrap();
    world.publish("0.60.0");
    let install = tool::Command::Install {
        tool: Tool::Orbit,
        version: None,
        dry_run: false,
    };
    tool::exec(&world.runtime, &World::origin(), install)
        .settle()
        .0
        .unwrap();

    let report = status(&world).unwrap();
    assert_eq!(report.home.state, HomeState::Ready);
    assert_eq!(report.tools[0].state, ToolState::Installed);
    let commands: Vec<&str> = report
        .next
        .iter()
        .map(|next| next.command.as_str())
        .collect();
    assert!(
        !commands.iter().any(|command| command.contains("init"))
            || commands
                .iter()
                .any(|command| command.starts_with("orbit init")),
        "{commands:?}"
    );
    assert!(commands[0].starts_with("export PATH="), "{commands:?}");
    assert_eq!(
        commands[1..],
        [
            "orbit init --non-interactive --machine-name <name> --task-prefix <ABC>",
            "npm install --global @orbit-tools/canon",
            "npm install --global @orbit-tools/scribe",
            "npm install --global @orbit-tools/formation",
        ]
    );

    let orbit_home = world.user_home.join(".orbit/config.toml");
    world.fakes.tree.put_file(&orbit_home, b"", false);
    let report = status(&world).unwrap();
    assert_eq!(report.tools[0].state, ToolState::Ready);
}

#[cfg(unix)]
#[test]
fn status_refuses_a_home_directory_open_to_others() {
    use std::os::unix::fs::PermissionsExt;
    let world = World::new();
    std::fs::create_dir(&world.home).unwrap();
    std::fs::set_permissions(&world.home, std::fs::Permissions::from_mode(0o777)).unwrap();
    let err = status(&world).unwrap_err();
    assert_eq!(err.code(), "store_permissions", "got {err:?}");
}
