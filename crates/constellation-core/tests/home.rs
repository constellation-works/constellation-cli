//! The `home` app against a real registry and a fake file tree: `init`
//! converges, a dry run writes nothing, and the guide skill is linked only
//! where it may be.
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    reason = "integration tests assert fixture setup"
)]
#![expect(
    clippy::disallowed_methods,
    reason = "a test reads the skill's source files and checks for the registry file"
)]

mod support;

use constellation_core::app::home::{
    self, Command, CompletionScript, InitReport, Outcome, Shell, StepResult, skill,
};
use constellation_core::host::CLAUDE_CONFIG_DIR;
use std::path::{Path, PathBuf};

use support::World;

fn sample_completions() -> Vec<CompletionScript> {
    Shell::ALL
        .into_iter()
        .map(|shell| CompletionScript {
            shell,
            script: format!("# constellation {} completions\n", shell.name()).into_bytes(),
        })
        .collect()
}

fn init(world: &World, skill_dir: Option<PathBuf>, dry_run: bool) -> InitReport {
    let finished = home::exec(
        &world.runtime,
        &World::origin(),
        Command::Init {
            skill_dir,
            dry_run,
            completions: sample_completions(),
        },
    );
    let Outcome::Initialized(report) = finished.settle().0.unwrap();
    report
}

fn result_of(report: &InitReport, path: &Path) -> StepResult {
    report
        .steps
        .iter()
        .find(|step| step.path == path)
        .unwrap()
        .result
}

#[test]
fn init_makes_the_home_and_a_second_run_reports_every_step_unchanged() {
    let world = World::new();
    let first = init(&world, None, false);
    assert_eq!(
        result_of(&first, &world.home.join("registry.db")),
        StepResult::Created
    );
    assert_eq!(
        result_of(&first, &world.home.join("config.toml")),
        StepResult::Created
    );
    assert_eq!(
        result_of(
            &first,
            &world.home.join("skills/constellation-guide/SKILL.md")
        ),
        StepResult::Created
    );
    assert_eq!(
        result_of(&first, &world.home.join("completions/zsh/_constellation")),
        StepResult::Created
    );
    assert_eq!(
        result_of(
            &first,
            &world.home.join("completions/bash/constellation.bash")
        ),
        StepResult::Created
    );
    assert_eq!(
        result_of(
            &first,
            &world.home.join("completions/fish/constellation.fish")
        ),
        StepResult::Created
    );
    assert!(
        first
            .path_line
            .contains(&world.home.join("bin").display().to_string())
    );
    assert!(!first.bin_on_path);

    let tree = world.fakes.tree.describe();
    let second = init(&world, None, false);
    for step in &second.steps {
        assert!(
            matches!(step.result, StepResult::Unchanged | StepResult::Skipped),
            "{step:?}"
        );
    }
    assert_eq!(world.fakes.tree.describe(), tree);
}

#[test]
fn init_keeps_a_config_the_user_changed_and_restores_a_changed_skill() {
    let world = World::new();
    init(&world, None, false);
    let config = world.home.join("config.toml");
    world
        .fakes
        .tree
        .put_file(&config, b"[skill]\nlink = false\n", false);
    let skill_md = world.home.join("skills/constellation-guide/SKILL.md");
    world.fakes.tree.put_file(&skill_md, b"edited", false);
    let zsh_comp = world.home.join("completions/zsh/_constellation");
    world.fakes.tree.put_file(&zsh_comp, b"stale", false);
    let report = init(&world, None, false);
    assert_eq!(result_of(&report, &config), StepResult::Kept);
    assert_eq!(result_of(&report, &skill_md), StepResult::Replaced);
    assert_eq!(result_of(&report, &zsh_comp), StepResult::Replaced);
    assert_eq!(
        world.fakes.tree.file(&config).unwrap(),
        b"[skill]\nlink = false\n"
    );
}

#[test]
fn init_removes_skill_files_this_build_no_longer_ships_and_keeps_the_links() {
    let claude = PathBuf::from("/fake/claude");
    let world = World::with_machine(|machine| machine.with_dir(&CLAUDE_CONFIG_DIR, &claude));
    world
        .fakes
        .tree
        .put_file(&claude.join("settings.json"), b"{}", false);
    init(&world, None, false);
    let guide = world.home.join("skills/constellation-guide");
    let old_reference = guide.join("references/retired.md");
    let old_asset = guide.join("assets/form.md");
    world.fakes.tree.put_file(&old_reference, b"old", false);
    world.fakes.tree.put_file(&old_asset, b"old", false);

    let plan = init(&world, None, true);
    assert_eq!(result_of(&plan, &old_reference), StepResult::Removed);
    assert!(
        world.fakes.tree.file(&old_reference).is_some(),
        "a dry run removed a file"
    );

    let tree = world.fakes.tree.describe();
    let report = init(&world, None, false);
    assert_eq!(result_of(&report, &old_reference), StepResult::Removed);
    assert_eq!(
        result_of(&report, &guide.join("assets")),
        StepResult::Removed
    );
    assert_eq!(
        result_of(&report, &guide.join("SKILL.md")),
        StepResult::Unchanged
    );
    let after = world.fakes.tree.describe();
    assert!(
        !after
            .keys()
            .any(|path| path.starts_with(guide.join("assets")))
    );
    assert!(!after.contains_key(&old_reference));
    let link = claude.join("skills/constellation-guide");
    assert_eq!(
        after.get(&link),
        tree.get(&link),
        "the provider link changed"
    );
    for (name, text) in skill::FILES {
        assert_eq!(
            world.fakes.tree.file(&guide.join(name)).unwrap(),
            text.as_bytes()
        );
    }

    let again = init(&world, None, false);
    assert!(
        again
            .steps
            .iter()
            .all(|step| step.result != StepResult::Removed)
    );
}

#[test]
fn a_dry_run_writes_nothing() {
    let world = World::new();
    let report = init(&world, None, true);
    assert!(report.dry_run);
    assert_eq!(
        result_of(&report, &world.home.join("registry.db")),
        StepResult::Created
    );
    assert!(world.fakes.tree.describe().is_empty());
    assert!(!world.home.exists(), "a dry run created the home directory");
}

#[test]
fn the_guide_is_linked_into_a_provider_folder_and_a_foreign_entry_is_kept() {
    let claude = PathBuf::from("/fake/claude");
    let world = World::with_machine(|machine| machine.with_dir(&CLAUDE_CONFIG_DIR, &claude));
    world
        .fakes
        .tree
        .put_file(&claude.join("settings.json"), b"{}", false);
    let report = init(&world, None, false);
    let link = claude.join("skills/constellation-guide");
    assert_eq!(result_of(&report, &link), StepResult::Created);

    let world = World::with_machine(|machine| machine.with_dir(&CLAUDE_CONFIG_DIR, &claude));
    world
        .fakes
        .tree
        .put_file(&link.join("SKILL.md"), b"someone else's", false);
    let report = init(&world, None, false);
    assert_eq!(result_of(&report, &link), StepResult::Kept);
    assert_eq!(
        world.fakes.tree.file(&link.join("SKILL.md")).unwrap(),
        b"someone else's"
    );
}

#[test]
fn a_scoped_run_links_only_into_skill_dir() {
    let claude = PathBuf::from("/fake/claude");
    let world = World::with_machine(|machine| {
        machine
            .with_dir(&CLAUDE_CONFIG_DIR, &claude)
            .with_root_flag()
    });
    world
        .fakes
        .tree
        .put_file(&claude.join("settings.json"), b"{}", false);
    let report = init(&world, None, false);
    assert!(
        report
            .steps
            .iter()
            .any(|step| step.result == StepResult::Skipped)
    );
    assert!(
        !world
            .fakes
            .tree
            .describe()
            .contains_key(&claude.join("skills"))
    );

    let skills = world.temp.path().join("skills");
    let report = init(&world, Some(skills.clone()), false);
    assert_eq!(
        result_of(&report, &skills.join("constellation-guide")),
        StepResult::Created
    );
    assert!(
        !world
            .fakes
            .tree
            .describe()
            .contains_key(&claude.join("skills"))
    );
}

#[test]
fn the_embedded_skill_matches_its_source_byte_for_byte() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../skills/constellation-guide");
    for (name, text) in skill::FILES {
        let on_disk = std::fs::read(source.join(name)).unwrap();
        assert_eq!(on_disk, text.as_bytes(), "{name} differs from its source");
    }
    let mut on_disk: Vec<String> = Vec::new();
    for dir in ["", "references"] {
        for entry in std::fs::read_dir(source.join(dir)).unwrap() {
            let entry = entry.unwrap();
            if entry
                .path()
                .extension()
                .is_some_and(|extension| extension == "md")
            {
                let name = entry.file_name().into_string().unwrap();
                on_disk.push(if dir.is_empty() {
                    name
                } else {
                    format!("{dir}/{name}")
                });
            }
        }
    }
    on_disk.sort();
    let mut embedded: Vec<String> = skill::FILES
        .iter()
        .map(|(name, _)| (*name).to_owned())
        .collect();
    embedded.sort();
    assert_eq!(on_disk, embedded, "a skill file is not compiled in");
}
