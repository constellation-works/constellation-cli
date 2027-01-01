//! End-to-end tests of `hub`, `node` and `template` through the built
//! binary: the converging setup steps, identity across homes and copies,
//! cycles, template snapshots and their digest checks, and reads that write
//! nothing. Orbit is the fixture's stand-in, which records every call; Git
//! is the real one.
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
    clippy::disallowed_types,
    reason = "a test sets up fixture files and runs the built binary; production code may not"
)]

mod support;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Output;

use support::{CommandDeadline, Fixture, needs_a_shell_comment, orbit_inventory};

/// Chained links that each stay inside a tree by their spelling, and
/// together leave it: `sub/up` is the root, so `docs` is the root's parent.
const CHAINED: [(&str, &str); 2] = [("sub/up", ".."), ("docs", "sub/up/..")];

/// A remote whose credentials an older release stored.
const LEGACY_REMOTE: &str = "https://user:secret@example.com/node.git";

/// A `git+` remote whose credentials an older release stored.
const LEGACY_GIT_REMOTE: &str = "git+https://user:secret@example.com/node.git";

/// A fixture with Orbit installed and set up, and a work directory.
struct World {
    fx: Fixture,
    orbit: PathBuf,
    work: PathBuf,
}

impl World {
    fn new() -> Self {
        let fx = Fixture::new();
        let orbit = fx.stub_orbit("0.60.0");
        let home = fx.home();
        fs::create_dir_all(home.join(".orbit")).unwrap();
        fs::write(home.join(".orbit/config.toml"), "").unwrap();
        support::prepare_scoped_orbit(&fx.root());
        let work = fx.elsewhere("work/x").with_file_name("");
        fs::create_dir_all(&work).unwrap();
        Self { fx, orbit, work }
    }

    /// The binary with `args`, run in the work directory.
    fn run(&self, args: &[&str]) -> Output {
        self.run_in(&self.work, args)
    }

    /// The binary with `args`, run in `dir`.
    fn run_in(&self, dir: &Path, args: &[&str]) -> Output {
        self.fx
            .cmd(args)
            .current_dir(dir)
            .output_with_deadline()
            .expect("run binary")
    }

    /// Run and require exit 0; the JSON document printed.
    fn ok(&self, args: &[&str]) -> serde_json::Value {
        let mut all = vec!["--json"];
        all.extend_from_slice(args);
        let out = self.run(&all);
        assert_eq!(
            out.status.code(),
            Some(0),
            "{args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).expect("one JSON document")
    }

    /// Run and require a failure; the error's code.
    fn fails(&self, args: &[&str]) -> String {
        let mut all = vec!["--json"];
        all.extend_from_slice(args);
        let out = self.run(&all);
        assert_ne!(out.status.code(), Some(0), "{args:?} succeeded");
        let value: serde_json::Value = serde_json::from_slice(&out.stderr).expect("a JSON error");
        value["code"].as_str().unwrap().to_owned()
    }

    fn calls(&self, verb: &str) -> Vec<String> {
        self.fx
            .orbit_calls(&self.orbit)
            .into_iter()
            .filter(|call| call.starts_with(verb))
            .collect()
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.work.join(rel)
    }
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|err| panic!("read {}: {err}", path.display()))
}

/// Every file under `dir`, with its bytes, sorted.
fn tree(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(next) = stack.pop() {
        for entry in fs::read_dir(&next).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else {
                out.push((path.clone(), fs::read(&path).unwrap_or_default()));
            }
        }
    }
    out.sort();
    out
}

#[test]
fn listings_report_invalid_registry_rows_and_keep_valid_hubs() {
    let world = World::new();
    let good = world.ok(&["hub", "init", "good", "--without-orbit"]);
    let child = world.ok(&["node", "init", "child", "--hub", "good", "--without-orbit"]);
    let good_id = good["id"].as_str().unwrap();
    let child_id = child["id"].as_str().unwrap();
    let broken = world.ok(&["hub", "init", "broken", "--without-orbit"]);
    let broken_id = broken["id"].as_str().unwrap();
    support::execute(
        &world.fx.root(),
        "UPDATE workspace SET name = 'Bad Name' WHERE name = 'broken'",
    );
    support::execute(
        &world.fx.root(),
        "UPDATE membership SET joined_at = 'not-a-date'",
    );
    support::execute(
        &world.fx.root(),
        "INSERT INTO catalog (name, url, origin, added_at) VALUES ('broken-catalog', 'https://example.org', 'third-party', 'not-a-date')",
    );
    for args in [
        vec!["--json", "status"],
        vec!["--json", "hub", "list"],
        vec!["--json", "node", "list"],
        vec!["--json", "template", "list"],
        vec!["--json", "tool", "list"],
        vec!["--json", "catalog", "list"],
        vec!["--json", "plugin", "list"],
    ] {
        let output = world.run(&args);
        assert!(output.status.success(), "{:?}", output);
        let body: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        if args.contains(&"status") || args.contains(&"hub") {
            assert!(body.to_string().contains("good"), "{body}");
        }
        let warning = String::from_utf8_lossy(&output.stderr);
        for text in [
            "incomplete",
            "workspace",
            broken_id,
            "name",
            "catalog",
            "broken-catalog",
            "added_at",
            "membership",
            good_id,
            child_id,
            "joined_at",
        ] {
            assert!(
                warning.contains(text),
                "{args:?}: missing {text}: {warning}"
            );
        }
    }
}

#[test]
fn hub_init_makes_a_ready_hub_and_running_it_twice_changes_nothing() {
    let world = World::new();
    let first = world.ok(&["hub", "init", "workshop", "--description", "Tools"]);
    assert_eq!(first["state"], "ready");
    let hub = world.path("workshop");
    assert!(hub.join(".git").is_dir());
    let manifest = read(&hub.join("constellation.toml"));
    assert!(manifest.contains("name = \"workshop\""));
    assert!(manifest.contains("template = \"constellation-hub\""));
    assert!(read(&hub.join("INDEX.md")).contains("<!-- constellation:nodes:begin -->"));
    assert_eq!(
        world.calls("workspace init"),
        ["workspace init --name workshop --base-branch main"]
    );
    // Orbit ran in the new directory.
    let made = read(&world.orbit.join("workspaces.tsv"));
    let made_at = made.trim_end().split('\t').nth(1).unwrap();
    assert_eq!(
        Path::new(made_at).canonicalize().unwrap(),
        hub.canonicalize().unwrap()
    );

    let before = tree(&hub);
    let id = first["id"].clone();
    let second = world.ok(&["hub", "init", "workshop", "--description", "Tools"]);
    assert_eq!(second["id"], id);
    assert_eq!(tree(&hub), before, "a second run rewrote a file");
    assert_eq!(
        world.calls("workspace init").len(),
        1,
        "Orbit was asked twice"
    );
}

#[test]
fn hub_init_tracks_artifacts_and_ignores_scratch_only_at_the_root() {
    let world = World::new();
    world.ok(&["hub", "init", "workshop", "--without-orbit"]);
    let hub = world.path("workshop");
    for dir in ["tmp", "worktrees"] {
        assert!(!hub.join(dir).exists());
    }
    let guide = read(&hub.join("AGENTS.md"));
    assert!(guide.contains(r"## Where files go

- `artifacts/`: finished results worth keeping, and proposals put to the Hub's owner for a decision; see [artifacts/README.md](artifacts/README.md) for the folder layout and naming rule. Tracked in Git, so no secrets.
- `tmp/`: drafts, logs and build output. Ignored by Git. Delete yours when the work is done.
- `worktrees/<task>/`: one Git worktree per piece of work, so two agents never share a checkout. Ignored by Git. Remove yours once the work has landed.

Nothing that matters may exist only in `tmp/` or `worktrees/`."));
    let readme = read(&hub.join("artifacts/README.md"));
    assert!(readme.contains("artifacts/<yyyy-mm-dd or group>/<subject>/"));
    assert!(readme.contains("exact Formation group name"));
    assert!(
        !readme.contains("shift"),
        "artifacts/README.md uses a second term for the non-date directory: {readme}"
    );
    assert!(readme.contains("proposal"));
    assert!(readme.contains("public"));
    assert!(readme.contains("secrets"));

    let nested_artifact = "artifacts/2026-12-29/startup-time/report.md";
    let nested_proposal = "artifacts/example-group/decision/proposal.md";
    for (rel, body) in [
        (nested_artifact, "# Startup time\n"),
        (nested_proposal, "# Decision proposal\n"),
    ] {
        let path = hub.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, body).unwrap();
    }

    let ignored = world.fx.git(
        &hub,
        &[
            "check-ignore",
            "--no-index",
            "--",
            "codebases/node",
            "tmp/log",
            "worktrees/task",
            "nested/tmp/log",
            "nested/worktrees/task",
            "artifacts/README.md",
            nested_artifact,
            nested_proposal,
        ],
    );
    assert_eq!(
        ignored.lines().collect::<Vec<_>>(),
        ["codebases/node", "tmp/log", "worktrees/task"]
    );
    world.fx.git(
        &hub,
        &[
            "add",
            "artifacts/README.md",
            nested_artifact,
            nested_proposal,
        ],
    );
    assert_eq!(
        world
            .fx
            .git(&hub, &["ls-files", "artifacts"])
            .lines()
            .collect::<Vec<_>>(),
        [nested_artifact, "artifacts/README.md", nested_proposal]
    );
}

#[test]
fn hub_add_and_node_init_leave_hub_file_guidance_out() {
    let world = World::new();
    let hub = world.path("existing");
    fs::create_dir(&hub).unwrap();
    fs::write(hub.join(".gitignore"), "local/\n").unwrap();
    world.ok(&["hub", "add", "existing", "--without-orbit"]);
    assert_eq!(read(&hub.join(".gitignore")), "local/\n");
    assert!(!hub.join("AGENTS.md").exists());
    assert!(!hub.join("artifacts").exists());

    world.ok(&[
        "node",
        "init",
        "toolkit",
        "--hub",
        "existing",
        "--without-orbit",
    ]);
    let node = hub.join("codebases/toolkit");
    assert!(!node.join("artifacts").exists());
    assert!(!node.join(".gitignore").exists());
    assert!(!read(&node.join("AGENTS.md")).contains("## Where files go"));
}

/// A passing check carries `"detail": null` rather than omitting the key
/// (STD-01 R11): a consumer reads the same keys on every check.
#[test]
fn a_passing_check_serializes_a_null_detail() {
    let world = World::new();
    world.ok(&["hub", "init", "workshop", "--without-orbit"]);
    let shown = world.ok(&["hub", "show", "workshop"]);
    let checks = shown["checks"].as_array().unwrap();
    let path = checks
        .iter()
        .find(|check| check["check"] == "path")
        .expect("a path check");
    assert_eq!(path["ok"], true, "{path}");
    let fields = path.as_object().unwrap();
    assert!(
        fields.contains_key("detail"),
        "a passing check omitted detail: {path}"
    );
    assert!(path["detail"].is_null(), "{path}");
}

#[test]
fn dry_run_reports_identified_only_when_registered() {
    let world = World::new();
    let before = world.ok(&["hub", "init", "workshop", "--dry-run"]);
    assert_eq!(before["identified"], false);
    assert_eq!(before["dry_run"], true);
    assert!(
        !world.path("workshop").exists(),
        "a dry run wrote the workspace"
    );

    let done = world.ok(&["hub", "init", "workshop"]);
    assert_eq!(done["identified"], true);

    let after = world.ok(&["hub", "init", "workshop", "--dry-run"]);
    assert_eq!(after["identified"], true);
    assert_eq!(after["dry_run"], true);
    assert_eq!(after["id"], done["id"]);
    assert_eq!(after["state"], "ready");

    let node_before = world.ok(&["node", "init", "toolkit", "--hub", "workshop", "--dry-run"]);
    assert_eq!(node_before["identified"], false);
    let node_done = world.ok(&["node", "init", "toolkit", "--hub", "workshop"]);
    assert_eq!(node_done["identified"], true);
    let node_after = world.ok(&["node", "init", "toolkit", "--hub", "workshop", "--dry-run"]);
    assert_eq!(node_after["identified"], true);
    assert_eq!(node_after["dry_run"], true);
    assert_eq!(node_after["id"], node_done["id"]);
}

#[test]
fn a_failed_orbit_step_leaves_the_hub_pending_and_a_rerun_finishes_it() {
    let world = World::new();
    fs::write(world.orbit.join("fail-init"), "").unwrap();
    assert_eq!(world.fails(&["hub", "init", "workshop"]), "orbit_failed");
    let listed = world.ok(&["hub", "list"]);
    let hub = &listed["hubs"][0];
    assert_eq!(hub["state"], "pending");
    let id = hub["id"].as_str().unwrap().to_owned();
    assert!(read(&world.path("workshop/constellation.toml")).contains(&id));

    fs::remove_file(world.orbit.join("fail-init")).unwrap();
    let done = world.ok(&["hub", "init", "workshop"]);
    assert_eq!(done["state"], "ready");
    assert_eq!(done["id"], id.as_str());
}

#[test]
fn a_failed_orbit_list_keeps_a_ready_hub_ready_and_explains_the_retry() {
    let world = World::new();
    let ready = world.ok(&["hub", "init", "workshop"]);
    assert_eq!(ready["state"], "ready");
    let id = ready["id"].as_str().unwrap().to_owned();

    fs::write(world.orbit.join("fail-list"), "").unwrap();
    let failed = world.run(&["--json", "hub", "init", "workshop"]);
    assert_ne!(
        failed.status.code(),
        Some(0),
        "retry unexpectedly succeeded"
    );
    let error: serde_json::Value = serde_json::from_slice(&failed.stderr).expect("a JSON error");
    assert_eq!(error["code"], "orbit_failed");
    let message = error["error"].as_str().unwrap();
    assert!(
        message.contains("error: workspace registry unavailable"),
        "{message}"
    );
    let retry = message
        .split('`')
        .nth(1)
        .unwrap_or_else(|| panic!("no retry command in {message}"));
    assert!(retry.contains("hub init workshop"), "{retry}");
    assert!(message.contains("the workspace remains ready"), "{message}");

    let listed = world.ok(&["hub", "list"]);
    let preserved = listed["hubs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|hub| hub["id"] == id)
        .expect("the Hub row remains registered");
    assert_eq!(preserved["state"], "ready");
}

#[test]
fn without_orbit_identifies_now_and_a_later_run_binds() {
    let world = World::new();
    let first = world.ok(&["hub", "init", "solo", "--without-orbit"]);
    assert_eq!(first["state"], "pending");
    assert!(world.calls("workspace init").is_empty());
    let second = world.ok(&["hub", "init", "solo"]);
    assert_eq!(second["state"], "ready");
    assert_eq!(second["id"], first["id"]);
    assert_eq!(world.calls("workspace init").len(), 1);
}

#[test]
fn a_new_home_registers_the_same_hub_and_nodes_with_the_same_ids() {
    let world = World::new();
    let hub = world.ok(&["hub", "init", "workshop"]);
    let node = world.ok(&["node", "init", "toolkit", "--hub", "workshop"]);
    world.ok(&[
        "node",
        "init",
        "lantern",
        "--hub",
        "workshop",
        "--dependency",
        "toolkit",
    ]);
    let manifest = read(&world.path("workshop/constellation.toml"));
    assert!(manifest.contains("path = \"codebases/toolkit\""));
    assert!(manifest.contains("depends_on = [{ id = "));
    assert!(read(&world.path("workshop/INDEX.md")).contains("| toolkit |"));

    let other = world.fx.private_folder("homes/other");
    support::prepare_scoped_orbit(&other);
    let other = other.to_str().unwrap();
    let path = world.path("workshop");
    let again = world.ok(&["--root", other, "hub", "add", path.to_str().unwrap()]);
    assert_eq!(again["id"], hub["id"]);
    let nodes = world.ok(&["--root", other, "node", "list", "--hub", "workshop"]);
    let toolkit = nodes["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == "toolkit")
        .expect("toolkit restored");
    assert_eq!(toolkit["id"], node["id"]);
    let lantern = world.ok(&["--root", other, "node", "show", "lantern"]);
    assert_eq!(lantern["depends_on"][0]["name"], "toolkit");
    assert_eq!(
        world.calls("workspace init").len(),
        3,
        "registering adopted, never made"
    );
}

#[test]
fn hub_add_refuses_cyclic_manifest_dependencies() {
    for self_cycle in [true, false] {
        let world = World::new();
        world.ok(&["hub", "init", "workshop", "--without-orbit"]);
        let alpha = world.ok(&[
            "node",
            "init",
            "alpha",
            "--hub",
            "workshop",
            "--without-orbit",
        ]);
        let beta = world.ok(&[
            "node",
            "init",
            "beta",
            "--hub",
            "workshop",
            "--without-orbit",
        ]);
        let manifest_path = world.path("workshop/constellation.toml");
        let mut manifest = read(&manifest_path);
        let target = if self_cycle { &alpha } else { &beta };
        let line = "path = \"codebases/alpha\"";
        manifest = manifest.replace(
            line,
            &format!(
                "{line}\ndepends_on = [{{ id = \"{}\", name = \"{}\" }}]",
                target["id"].as_str().unwrap(),
                if self_cycle { "alpha" } else { "beta" }
            ),
        );
        if !self_cycle {
            let line = "path = \"codebases/beta\"";
            manifest = manifest.replace(
                line,
                &format!(
                    "{line}\ndepends_on = [{{ id = \"{}\", name = \"alpha\" }}]",
                    alpha["id"].as_str().unwrap()
                ),
            );
        }
        fs::write(&manifest_path, manifest).unwrap();
        let other = world.fx.private_folder("homes/cycle");
        support::prepare_scoped_orbit(&other);
        let root = other.to_str().unwrap();
        let hub = world.path("workshop");
        for _ in 0..2 {
            let report = world.ok(&[
                "--root",
                root,
                "hub",
                "add",
                hub.to_str().unwrap(),
                "--without-orbit",
            ]);
            let nodes = report["nodes"].as_array().unwrap();
            assert!(
                nodes
                    .iter()
                    .any(|node| node["detail"].as_str().is_some_and(|detail| detail
                        .contains("dependency")
                        && detail.contains("cycle"))),
                "{report}"
            );
            let alpha = world.ok(&["--root", root, "node", "show", "alpha"]);
            let beta = world.ok(&["--root", root, "node", "show", "beta"]);
            // needed_by reads stored edges. depends_on also lists manifest references.
            let alpha_users = alpha["needed_by"].as_array().unwrap();
            let beta_users = beta["needed_by"].as_array().unwrap();
            if self_cycle {
                assert!(alpha_users.is_empty(), "{alpha}");
            } else {
                assert_eq!(alpha_users.len() + beta_users.len(), 1, "{alpha} {beta}");
            }
        }
    }
}

#[test]
fn hub_add_and_show_continue_past_a_node_occupied_by_a_file() {
    let world = World::new();
    world.ok(&["hub", "init", "workshop"]);
    world.ok(&["node", "init", "toolkit", "--hub", "workshop"]);
    let lantern = world.ok(&["node", "init", "lantern", "--hub", "workshop"]);
    let hub = world.path("workshop");
    let occupied = hub.join("codebases/toolkit");
    fs::rename(&occupied, world.path("saved-toolkit")).unwrap();
    fs::write(&occupied, "ordinary file").unwrap();

    let other = world.fx.private_folder("homes/file-node");
    support::prepare_scoped_orbit(&other);
    let root = other.to_str().unwrap();
    let registered = world.ok(&["--root", root, "hub", "add", hub.to_str().unwrap()]);
    let nodes = registered["nodes"].as_array().unwrap();
    let file_node = nodes.iter().find(|node| node["name"] == "toolkit").unwrap();
    assert_eq!(file_node["result"], "missing");
    let eligible = nodes.iter().find(|node| node["name"] == "lantern").unwrap();
    assert_eq!(eligible["result"], "registered");
    assert_eq!(eligible["id"], lantern["id"]);

    let shown = world.ok(&["--root", root, "hub", "show", "workshop"]);
    let nodes = shown["nodes"].as_array().unwrap();
    let file_node = nodes.iter().find(|node| node["name"] == "toolkit").unwrap();
    assert_eq!(file_node["identified"], false);
    assert_eq!(file_node["operational"], false);
    let eligible = nodes.iter().find(|node| node["name"] == "lantern").unwrap();
    assert_eq!(eligible["id"], lantern["id"]);
    assert_eq!(eligible["identified"], true);
    assert_eq!(fs::read(&occupied).unwrap(), b"ordinary file");
}

#[test]
fn hub_add_refuses_manifest_paths_through_an_external_link() {
    let world = World::new();
    world.ok(&["hub", "init", "workshop"]);
    world.ok(&["node", "init", "toolkit", "--hub", "workshop"]);
    let hub = world.path("workshop");
    let outside = world.path("toolkit");
    fs::rename(hub.join("codebases/toolkit"), &outside).unwrap();
    fs::remove_file(outside.join("constellation.toml")).unwrap();
    fs::remove_dir(hub.join("codebases")).unwrap();
    std::os::unix::fs::symlink("..", hub.join("codebases")).unwrap();
    let other = world.fx.private_folder("homes/other");
    support::prepare_scoped_orbit(&other);
    let root = other.to_str().unwrap();
    world.ok(&["--root", root, "hub", "add", hub.to_str().unwrap()]);
    assert!(!outside.join("constellation.toml").exists());
    let nodes = world.ok(&["--root", root, "node", "list", "--hub", "workshop"]);
    assert!(nodes["nodes"].as_array().unwrap().is_empty());
    let shown = world.ok(&["--root", root, "hub", "show", "workshop"]);
    let node = &shown["nodes"][0];
    assert!(node["path"].is_null());
    let moved = world.path("moved-toolkit");
    fs::rename(&outside, &moved).unwrap();
    let absent = world.ok(&["--root", root, "hub", "show", "workshop"]);
    assert!(absent["nodes"][0]["path"].is_null());
    fs::rename(&moved, &outside).unwrap();
    let registered = world.ok(&[
        "--root",
        root,
        "node",
        "add",
        outside.to_str().unwrap(),
        "--hub",
        "workshop",
        "--name",
        "other",
    ]);
    assert_ne!(registered["id"], node["id"]);
}

#[test]
fn hub_add_accepts_internal_intermediate_links_but_not_final_links() {
    let world = World::new();
    world.ok(&["hub", "init", "workshop"]);
    let node = world.ok(&["node", "init", "toolkit", "--hub", "workshop"]);
    let hub = world.path("workshop");
    fs::rename(hub.join("codebases"), hub.join("storage")).unwrap();
    std::os::unix::fs::symlink("storage", hub.join("codebases")).unwrap();
    let other = world.fx.private_folder("homes/inside");
    support::prepare_scoped_orbit(&other);
    let root = other.to_str().unwrap();
    world.ok(&["--root", root, "hub", "add", hub.to_str().unwrap()]);
    let nodes = world.ok(&["--root", root, "node", "list", "--hub", "workshop"]);
    assert_eq!(nodes["nodes"][0]["id"], node["id"]);

    fs::rename(hub.join("storage/toolkit"), hub.join("storage/real")).unwrap();
    std::os::unix::fs::symlink("real", hub.join("storage/toolkit")).unwrap();
    let third = world.fx.private_folder("homes/final-link");
    support::prepare_scoped_orbit(&third);
    let root = third.to_str().unwrap();
    world.ok(&["--root", root, "hub", "add", hub.to_str().unwrap()]);
    let nodes = world.ok(&["--root", root, "node", "list", "--hub", "workshop"]);
    assert!(nodes["nodes"].as_array().unwrap().is_empty());
}

#[test]
fn a_home_under_a_group_writable_ancestor_is_refused() {
    // STD-05 R8: a --root is trusted only when no ancestor lets another user
    // replace it. The ancestor's mode is set explicitly, so the umask cannot
    // change which case this is.
    let world = World::new();
    world.ok(&["hub", "init", "workshop"]);
    let loose = world
        .fx
        .elsewhere("loose/.keep")
        .parent()
        .unwrap()
        .to_path_buf();
    fs::set_permissions(&loose, fs::Permissions::from_mode(0o775)).unwrap();
    let home = loose.join("home");
    support::prepare_scoped_orbit(&home);
    let root = home.to_str().unwrap();
    assert_eq!(
        world.fails(&[
            "--root",
            root,
            "hub",
            "add",
            world.path("workshop").to_str().unwrap(),
        ]),
        "audit_start_failed"
    );
}

#[test]
fn a_copied_directory_is_refused_until_it_takes_an_id_of_its_own() {
    let world = World::new();
    let hub = world.ok(&["hub", "init", "workshop"]);
    world.ok(&["node", "init", "toolkit", "--hub", "workshop"]);
    let copy = world.path("copy");
    fs::create_dir_all(&copy).unwrap();
    fs::copy(
        world.path("workshop/codebases/toolkit/constellation.toml"),
        copy.join("constellation.toml"),
    )
    .unwrap();
    let copy_text = copy.to_str().unwrap();
    assert_eq!(
        world.fails(&[
            "node", "add", copy_text, "--hub", "workshop", "--name", "copy"
        ]),
        "id_duplicate"
    );
    let fresh = world.ok(&[
        "node", "add", copy_text, "--hub", "workshop", "--name", "copy", "--new-id",
    ]);
    assert_ne!(fresh["id"], hub["id"]);
    assert!(read(&copy.join("constellation.toml")).contains(fresh["id"].as_str().unwrap()));
}

#[test]
fn dependency_and_hub_cycles_are_refused() {
    let world = World::new();
    world.ok(&["hub", "init", "workshop"]);
    world.ok(&["hub", "init", "portfolio"]);
    world.ok(&["node", "init", "toolkit", "--hub", "workshop"]);
    world.ok(&[
        "node",
        "init",
        "lantern",
        "--hub",
        "workshop",
        "--dependency",
        "toolkit",
    ]);
    assert_eq!(
        world.fails(&["node", "update", "toolkit", "--dependency", "lantern"]),
        "dependency_cycle"
    );
    let workshop = world.path("workshop");
    world.ok(&[
        "node",
        "add",
        workshop.to_str().unwrap(),
        "--hub",
        "portfolio",
    ]);
    let portfolio = world.path("portfolio");
    assert_eq!(
        world.fails(&[
            "node",
            "add",
            portfolio.to_str().unwrap(),
            "--hub",
            "workshop"
        ]),
        "hub_cycle"
    );
}

#[test]
fn a_flag_that_disagrees_with_the_workspace_file_is_refused() {
    let world = World::new();
    world.ok(&["hub", "init", "workshop", "--description", "Tools"]);
    let other = world.fx.private_folder("homes/other");
    support::prepare_scoped_orbit(&other);
    let path = world.path("workshop");
    assert_eq!(
        world.fails(&[
            "--root",
            other.to_str().unwrap(),
            "hub",
            "add",
            path.to_str().unwrap(),
            "--description",
            "Something else",
        ]),
        "manifest_differs"
    );
}

#[test]
fn init_refuses_a_directory_with_content() {
    let world = World::new();
    fs::create_dir_all(world.path("busy")).unwrap();
    fs::write(world.path("busy/notes.txt"), "mine\n").unwrap();
    assert_eq!(world.fails(&["hub", "init", "busy"]), "target_not_empty");
    assert_eq!(read(&world.path("busy/notes.txt")), "mine\n");
}

#[test]
fn busy_workspace_recovery_passes_the_path_and_selected_home_to_sh() {
    for role in ["hub", "node"] {
        let world = World::new();
        let selected = world.fx.private_folder("selected home's registry");
        let root = selected.to_str().unwrap();
        let run = |args: &[&str]| {
            world
                .fx
                .cmd(args)
                .arg("--json")
                .env("CONSTELLATION_ROOT", &selected)
                .current_dir(&world.work)
                .output_with_deadline()
                .unwrap()
        };
        let hub = run(&["hub", "init", "parent", "--without-orbit"]);
        assert!(hub.status.success(), "{}", support::text(&hub.stderr));
        let path = if role == "node" {
            world.path("busy 'dir' $HOME\n")
        } else {
            world.path("busy 'dir' $HOME")
        };
        fs::create_dir(&path).unwrap();
        fs::write(path.join("notes.txt"), "mine\n").unwrap();
        let path = fs::canonicalize(&path).unwrap();
        let mut args = vec![
            role,
            "init",
            "busy",
            "--path",
            path.to_str().unwrap(),
            "--without-orbit",
        ];
        if role == "node" {
            args.extend(["--hub", "parent"]);
        }
        let refused = run(&args);
        let err: serde_json::Value = serde_json::from_slice(&refused.stderr).unwrap();
        assert_eq!(err["code"], "target_not_empty", "{err}");
        let command = err["error"]
            .as_str()
            .unwrap()
            .rsplit_once("run `")
            .and_then(|(_, command)| command.strip_suffix('`'))
            .expect("the refusal ends in its adoption command");
        support::write_executable(
            &world.fx.bin().join("constellation"),
            "#!/bin/sh\nprintf '%s\\0' \"$@\"\n",
        );
        let words = world.fx.posix_sh(command);
        assert!(words.status.success(), "{}", support::text(&words.stderr));
        let words: Vec<&[u8]> = words
            .stdout
            .strip_suffix(b"\0")
            .unwrap()
            .split(|&byte| byte == 0)
            .collect();
        let mut expected = vec![
            role.as_bytes(),
            b"add",
            path.as_os_str().as_encoded_bytes(),
            b"--name",
            b"busy",
        ];
        if role == "node" {
            expected.extend([b"--hub".as_slice(), b"parent"]);
        }
        expected.extend([b"--without-orbit".as_slice(), b"--root", root.as_bytes()]);
        assert_eq!(words, expected, "{command}");
        assert_eq!(read(&path.join("notes.txt")), "mine\n");
    }
}

#[test]
fn busy_workspace_recovery_runs_as_printed_with_or_without_a_manifest() {
    for role in ["hub", "node"] {
        for existing_name in [None, Some("other")] {
            let world = World::new();
            let selected = world.fx.private_folder("selected home's registry");
            let root = selected.to_str().unwrap();
            let run = |args: &[&str]| {
                world
                    .fx
                    .cmd(args)
                    .arg("--json")
                    .env("CONSTELLATION_ROOT", &selected)
                    .current_dir(&world.work)
                    .output_with_deadline()
                    .unwrap()
            };
            let hub = run(&["hub", "init", "parent", "--without-orbit"]);
            assert!(hub.status.success(), "{}", support::text(&hub.stderr));
            let path = if role == "node" {
                world.path("busy 'dir' $HOME\n")
            } else {
                world.path("busy 'dir' $HOME")
            };
            fs::create_dir(&path).unwrap();
            fs::write(path.join("notes.txt"), "mine\n").unwrap();
            let path = fs::canonicalize(&path).unwrap();
            let expected_id = existing_name.map(|name| {
                let seed_args = if role == "node" {
                    world.ok(&["hub", "init", "seed-parent", "--without-orbit"]);
                    vec![
                        role,
                        "init",
                        name,
                        "--hub",
                        "seed-parent",
                        "--without-orbit",
                    ]
                } else {
                    vec![role, "init", name, "--without-orbit"]
                };
                let seed = world.ok(&seed_args);
                let seed_manifest = if role == "node" {
                    world
                        .path("seed-parent/codebases")
                        .join(name)
                        .join("constellation.toml")
                } else {
                    world.path(name).join("constellation.toml")
                };
                fs::copy(seed_manifest, path.join("constellation.toml")).unwrap();
                seed["id"].as_str().unwrap().to_owned()
            });
            let mut args = vec![
                role,
                "init",
                "busy",
                "--path",
                path.to_str().unwrap(),
                "--without-orbit",
            ];
            if role == "node" {
                args.extend(["--hub", "parent"]);
            }
            let refused = run(&args);
            let err: serde_json::Value = serde_json::from_slice(&refused.stderr).unwrap();
            assert_eq!(err["code"], "target_not_empty", "{err}");
            let command = err["error"]
                .as_str()
                .unwrap()
                .rsplit_once("run `")
                .and_then(|(_, command)| command.strip_suffix('`'))
                .expect("the refusal ends in its adoption command");
            std::os::unix::fs::symlink(support::BIN, world.fx.bin().join("constellation")).unwrap();
            let ran = world.fx.posix_sh(command);
            assert!(
                ran.status.success(),
                "{role} existing={existing_name:?} {command}: {}",
                support::text(&ran.stderr)
            );
            let expected_name = existing_name.unwrap_or("busy");
            let shown = world.ok(&["--root", root, role, "show", expected_name]);
            assert_eq!(shown["name"], expected_name, "{shown}");
            assert_eq!(
                Path::new(shown["path"].as_str().unwrap()),
                path.as_path(),
                "{shown}"
            );
            if let Some(id) = expected_id {
                assert_eq!(shown["id"], id, "{shown}");
            }
            assert_eq!(read(&path.join("notes.txt")), "mine\n");
        }
    }
}

#[test]
fn manifest_conflict_recovery_names_the_registered_workspace_and_selected_home() {
    let world = World::new();
    let selected = world.fx.private_folder("selected home's registry");
    let root = selected.to_str().unwrap();
    world.ok(&[
        "--root",
        root,
        "hub",
        "init",
        "workshop",
        "--description",
        "Tools",
        "--without-orbit",
    ]);
    let path = world.path("workshop");
    let refused = world.run(&[
        "--root",
        root,
        "--json",
        "hub",
        "add",
        path.to_str().unwrap(),
        "--description",
        "Something else",
        "--without-orbit",
    ]);
    let err: serde_json::Value = serde_json::from_slice(&refused.stderr).unwrap();
    assert_eq!(err["code"], "manifest_differs", "{err}");
    let message = err["error"].as_str().unwrap();
    let command = message.split('`').nth(1).expect("the update command");
    std::os::unix::fs::symlink(support::BIN, world.fx.bin().join("constellation")).unwrap();
    let ran = world
        .fx
        .posix_sh(&format!("{command} --json --description 'New tools'"));
    assert!(
        ran.status.success(),
        "{command}: {}",
        support::text(&ran.stderr)
    );
    assert!(read(&path.join("constellation.toml")).contains("New tools"));
}

#[test]
fn missing_tool_hints_keep_the_selected_home() {
    let fx = Fixture::new();
    let selected = fx.private_folder("team's home");
    let run = |args: &[&str]| {
        fx.cmd(args)
            .arg("--root")
            .arg(&selected)
            .arg("--json")
            .env("PATH", fx.bin())
            .current_dir(fx.elsewhere("sh-cwd/.keep").parent().unwrap())
            .output_with_deadline()
            .unwrap()
    };
    let refused = run(&["hub", "init", "fresh"]);
    let err: serde_json::Value = serde_json::from_slice(&refused.stderr).unwrap();
    assert_eq!(err["code"], "orbit_absent", "{err}");
    let command = err["hint"].as_str().expect("the install hint");
    let words = fx.posix_sh(&format!("set -- {command}; printf '%s\\0' \"$@\""));
    assert!(words.status.success(), "{}", support::text(&words.stderr));
    assert_eq!(
        words.stdout,
        [
            b"constellation\0tool\0install\0orbit\0--root\0",
            selected.as_os_str().as_encoded_bytes(),
            b"\0"
        ]
        .concat()
    );

    let refused = run(&["hub", "init", "fresh", "--tool", "canon", "--without-orbit"]);
    let err: serde_json::Value = serde_json::from_slice(&refused.stderr).unwrap();
    assert_eq!(err["code"], "tool_absent", "{err}");
    assert_eq!(
        err["hint"],
        format!(
            "{}, or the tool's own install command",
            command.replacen("install orbit", "install <tool>", 1)
        )
    );
}

/// A template directory with a script, excluded directories, and the
/// manifest naming what it makes.
fn template_dir(world: &World) -> PathBuf {
    let dir = world.path("templates/studio");
    fs::create_dir_all(dir.join(".orbit")).unwrap();
    fs::create_dir_all(dir.join(".git")).unwrap();
    fs::create_dir_all(dir.join("scripts")).unwrap();
    fs::write(dir.join(".orbit/state"), "x").unwrap();
    fs::write(dir.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    fs::write(
        dir.join("constellation-template.toml"),
        "schema = 1\nkind = \"hub\"\nsummary = \"Studio\"\nsubstitute = [\"README.md\"]\nnext = [\"sh scripts/setup.sh {{name}}\"]\n",
    )
    .unwrap();
    fs::write(dir.join("README.md"), "# {{name}}\n").unwrap();
    let script = dir.join("scripts/setup.sh");
    fs::write(&script, "#!/bin/sh\ntouch RAN\n").unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    dir
}

#[test]
fn register_aliases_warn_only_for_the_verb_and_keep_json_clean() {
    let world = World::new();
    world.ok(&["hub", "init", "workshop"]);
    world.ok(&["hub", "init", "register"]);
    world.ok(&["node", "init", "toolkit", "--hub", "workshop"]);
    let source = template_dir(&world);
    for (noun, operands) in [
        ("hub", vec!["register"]),
        (
            "node",
            vec!["workshop/codebases/toolkit", "--hub", "workshop"],
        ),
        ("template", vec!["register", source.to_str().unwrap()]),
    ] {
        let run = |verb| {
            let mut args = vec![noun, "--json", verb];
            args.extend_from_slice(&operands);
            args.push("--dry-run");
            let out = world.run(&args);
            assert!(out.status.success(), "{args:?}: {out:?}");
            let payload: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
            (payload, String::from_utf8(out.stderr).unwrap())
        };
        let (current, quiet) = run("add");
        assert!(!quiet.contains("deprecated"), "{quiet}");
        let (legacy, warning) = run("register");
        assert_eq!(legacy, current);
        if noun != "template" {
            assert_eq!(current["action"], "register");
        }
        assert!(warning.contains(&format!("{noun} register")), "{warning}");
        assert!(warning.contains(&format!("{noun} add")), "{warning}");
    }
}

#[test]
fn register_alias_errors_keep_one_json_document_with_the_replacement() {
    let world = World::new();
    let out = world.run(&["--json", "hub", "register", "missing"]);
    assert!(!out.status.success());
    assert!(out.stdout.is_empty());
    let error: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(error["code"], "path_missing");
    let hint = error["hint"].as_str().unwrap();
    assert!(
        hint.contains("hub register") && hint.contains("hub add"),
        "{hint}"
    );
}

#[test]
fn a_template_is_snapshotted_used_without_running_and_checked_at_every_use() {
    let world = World::new();
    let dir = template_dir(&world);
    let source = dir.to_str().unwrap();
    let registered = world.ok(&["template", "add", "studio", source]);
    let excluded: Vec<_> = registered["excluded"]
        .as_array()
        .unwrap()
        .iter()
        .map(|name| name.as_str().unwrap().to_owned())
        .collect();
    assert_eq!(excluded, [".git", ".orbit"]);
    let snapshot = PathBuf::from(registered["snapshot"].as_str().unwrap());
    assert!(!snapshot.join(".git").exists() && !snapshot.join(".orbit").exists());
    let shown = world.ok(&["template", "show", "studio", "--files"]);
    assert_eq!(shown["verified"], true);

    let made = world.ok(&["hub", "init", "gallery", "--template", "studio"]);
    assert_eq!(made["state"], "ready");
    let gallery = world.path("gallery");
    assert_eq!(read(&gallery.join("README.md")), "# gallery\n");
    assert!(gallery.join("scripts/setup.sh").exists());
    assert!(!gallery.join("RAN").exists(), "a template script ran");
    let next: Vec<_> = made["next"]
        .as_array()
        .unwrap()
        .iter()
        .map(|step| step["command"].as_str().unwrap().to_owned())
        .collect();
    assert!(next.contains(&String::from("sh scripts/setup.sh gallery")));

    let node_dir = world.path("templates/node");
    fs::create_dir_all(&node_dir).unwrap();
    fs::write(
        node_dir.join("constellation-template.toml"),
        "schema = 1\nkind = \"node\"\nsummary = \"Studio node\"\nsubstitute = [\"README.md\"]\nnext = []\n",
    )
    .unwrap();
    fs::write(node_dir.join("README.md"), "# {{name}}\n").unwrap();
    fs::write(node_dir.join("node-only.txt"), "node\n").unwrap();
    let node_source = node_dir.to_str().unwrap();
    let node_registered = world.ok(&["template", "add", "studio-node", node_source]);
    let node_snapshot = PathBuf::from(node_registered["snapshot"].as_str().unwrap());
    let node_shown = world.ok(&["template", "show", "studio-node", "--files"]);
    assert_eq!(node_shown["verified"], true);
    let node = world.ok(&[
        "node",
        "init",
        "toolkit",
        "--hub",
        "gallery",
        "--template",
        "studio-node",
    ]);
    assert_eq!(node["state"], "ready");
    assert_eq!(
        read(&world.path("gallery/codebases/toolkit/README.md")),
        "# toolkit\n"
    );
    assert_eq!(
        world.ok(&["template", "remove", "studio-node", "--confirm"])["snapshot_removed"],
        true
    );
    assert!(!node_snapshot.exists());

    let readme = snapshot.join("README.md");
    fs::set_permissions(&readme, fs::Permissions::from_mode(0o644)).unwrap();
    fs::write(&readme, "# edited\n").unwrap();
    assert_eq!(
        world.fails(&["hub", "init", "other", "--template", "studio"]),
        "template_corrupt"
    );
    assert!(!world.path("other").exists());
    let refreshed = world.ok(&["template", "add", "studio", source, "--refresh"]);
    assert_eq!(refreshed["digest"], registered["digest"]);
    world.ok(&["hub", "init", "other", "--template", "studio"]);
    assert_eq!(
        world.ok(&["template", "remove", "studio", "--confirm"])["snapshot_removed"],
        true
    );
    assert!(!snapshot.exists());
}

/// Register a `kind` template as `name` whose `next` is `commands`, with a
/// script that writes each of its arguments, NUL-terminated, to `ARGS`.
fn register_next(world: &World, name: &str, kind: &str, commands: &[&str]) {
    let dir = world.path(&format!("templates/{name}"));
    fs::create_dir_all(dir.join("scripts")).unwrap();
    // TOML literal strings: the commands are written as they are.
    let next: Vec<_> = commands
        .iter()
        .map(|command| format!("'''{command}'''"))
        .collect();
    fs::write(
        dir.join("constellation-template.toml"),
        format!(
            "schema = 1\nkind = \"{kind}\"\nsummary = \"Next\"\nnext = [{}]\n",
            next.join(", ")
        ),
    )
    .unwrap();
    fs::write(
        dir.join("scripts/record.sh"),
        "printf '%s\\0' \"$@\" > ARGS\n",
    )
    .unwrap();
    world.ok(&["template", "add", name, dir.to_str().unwrap()]);
}

/// The template's own steps of a setup report, as `(command, why)`.
fn own_steps(report: &serde_json::Value) -> Vec<(String, String)> {
    report["next"]
        .as_array()
        .unwrap()
        .iter()
        .map(|step| {
            (
                step["command"].as_str().unwrap().to_owned(),
                step["why"].as_str().unwrap().to_owned(),
            )
        })
        .filter(|(_, why)| why.contains("'s own setup"))
        .collect()
}

/// Run `command` with POSIX `sh` in `dir`; the arguments its script got.
fn sh_args(world: &World, dir: &Path, command: &str) -> Vec<String> {
    let out = world
        .fx
        .command("sh")
        .args(["-c", command])
        .current_dir(dir)
        .output_with_deadline()
        .expect("run sh");
    assert!(
        out.status.success(),
        "{command:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!dir.join("PWNED").exists(), "{command:?} ran a value");
    read(&dir.join("ARGS"))
        .split_terminator('\0')
        .map(str::to_owned)
        .collect()
}

#[test]
fn next_commands_keep_description_and_branch_as_literal_shell_words() {
    let world = World::new();
    let command =
        "sh scripts/record.sh {{name}} {{description}} --base={{branch}} {{id}} {{hub}} end";
    register_next(&world, "words", "hub", &[command]);
    register_next(&world, "words-node", "node", &[command]);
    // A Git branch holds no space; it may hold quotes, `;` and `$(...)`.
    let branch = r#"b';$(touch${IFS}PWNED)""#;
    // `{{branch}}` here is text, not a placeholder to fill again.
    let description = r#"it's "a" tool; $(touch PWNED) `touch PWNED` {{branch}}"#;

    let hub = world.ok(&[
        "hub",
        "init",
        "gallery",
        "--template",
        "words",
        "--description",
        description,
        "--branch",
        branch,
    ]);
    let node = world.ok(&[
        "node",
        "init",
        "toolkit",
        "--hub",
        "gallery",
        "--template",
        "words-node",
        "--description",
        description,
        "--branch",
        branch,
    ]);
    for (report, name) in [(&hub, "gallery"), (&node, "toolkit")] {
        let steps = own_steps(report);
        assert_eq!(steps.len(), 1, "{steps:?}");
        let dir = PathBuf::from(report["path"].as_str().unwrap());
        assert_eq!(
            sh_args(&world, &dir, &steps[0].0),
            [
                name,
                description,
                &format!("--base={branch}"),
                report["id"].as_str().unwrap(),
                "gallery",
                "end",
            ]
        );
    }

    // An absent description stays an argument of its own.
    let bare = world.ok(&["hub", "init", "bare", "--template", "words"]);
    let args = sh_args(&world, &world.path("bare"), &own_steps(&bare)[0].0);
    assert_eq!(args[1], "");
    assert_eq!(args.last().unwrap(), "end");
}

#[test]
fn next_commands_present_apart_the_values_a_command_cannot_hold() {
    let world = World::new();
    // Each of these reads a single-quoted word as something else.
    let commands = [
        r#"sh scripts/record.sh {{name}} "{{description}}" '{{branch}}'"#,
        "sh scripts/record.sh {{name}} # {{description}}",
        "sh scripts/record.sh {{name}} `echo {{description}}`",
    ];
    register_next(&world, "quoting", "hub", &commands);
    register_next(
        &world,
        "plain",
        "hub",
        &["sh scripts/record.sh {{description}}"],
    );
    let branch = "b;$(touch${IFS}PWNED)";

    let report = world.ok(&[
        "hub",
        "init",
        "gallery",
        "--template",
        "quoting",
        "--description",
        "a; $(touch PWNED) 'b'",
        "--branch",
        branch,
    ]);
    let steps = own_steps(&report);
    assert_eq!(steps.len(), commands.len(), "{steps:?}");
    for ((command, why), written) in steps.iter().zip(commands) {
        assert_eq!(*command, written.replace("{{name}}", "gallery"));
        assert!(
            why.contains(r#"{{description}} is "a; $(touch PWNED) 'b'""#),
            "{why}"
        );
        sh_args(&world, &world.path("gallery"), command);
    }
    assert!(
        steps[0]
            .1
            .contains(&format!("{{{{branch}}}} is \"{branch}\"")),
        "{}",
        steps[0].1
    );

    // A control character is never put in a command, quoted or not.
    let report = world.ok(&[
        "hub",
        "init",
        "lines",
        "--template",
        "plain",
        "--description",
        "a\ntouch PWNED\u{1b}[2J",
    ]);
    let (command, why) = own_steps(&report).remove(0);
    assert_eq!(command, "sh scripts/record.sh {{description}}");
    assert!(
        why.contains(r#"{{description}} is "a\ntouch PWNED\u{1b}[2J""#),
        "{why}"
    );
    assert!(!why.chars().any(char::is_control), "{why:?}");
}

/// A hub asks for a node template: the stable code, and the eligible hub
/// templates named on the error's own line, not wrapped across lines.
#[test]
fn a_template_of_the_wrong_kind_names_the_eligible_ones_on_one_line() {
    let world = World::new();
    let dir = template_dir(&world);
    world.ok(&["template", "add", "studio", dir.to_str().unwrap()]);

    let args: &[&str] = &["hub", "init", "gallery", "--template", "constellation-node"];
    assert_eq!(world.fails(args), "template_kind_mismatch");

    let out = world.run(args);
    assert_ne!(out.status.code(), Some(0), "{args:?} succeeded");
    let text = String::from_utf8(out.stderr).unwrap();
    let error = text
        .lines()
        .find(|line| line.starts_with("error: "))
        .expect("an error line");
    assert!(
        error.ends_with("hub templates: constellation-hub, studio"),
        "the remedy should stay on the error line, got:\n{text}"
    );
    assert!(
        !world.path("gallery").exists(),
        "a refused setup wrote a directory"
    );
}

#[test]
#[cfg(target_os = "linux")]
fn template_add_refuses_relative_sources_that_resolve_to_non_utf8() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let world = World::new();
    let cwd = world.work.join(OsStr::from_bytes(b"team\xff"));
    let source = cwd.join("source");
    fs::create_dir_all(&source).unwrap();
    fs::write(source.join("README.md"), "template\n").unwrap();

    let out = world.run_in(
        &cwd,
        &[
            "--json", "template", "add", "service", "./source", "--kind", "node",
        ],
    );
    assert_ne!(
        out.status.code(),
        Some(0),
        "template add registered the source"
    );
    let error: serde_json::Value = serde_json::from_slice(&out.stderr).expect("a JSON error");
    assert_eq!(error["code"], "template_source_not_utf8");
    assert_eq!(
        world.fails(&["template", "show", "service"]),
        "template_not_found"
    );
}

#[test]
fn the_suggested_refresh_takes_a_subdir_or_spaced_source_as_written() {
    let world = World::new();
    // The suggestion names `constellation`, so the binary is on `PATH` by
    // that name, as it is for a user.
    std::os::unix::fs::symlink(support::BIN, world.fx.bin().join("constellation")).unwrap();
    let root = world.fx.root();
    let root = root.to_str().unwrap();
    for (name, place, subdir) in [
        ("seeded", "templates/seeded", Some("seed")),
        ("spaced", "my templates/it's here", None),
    ] {
        let source = world.path(place);
        let dir = subdir.map_or_else(|| source.clone(), |sub| source.join(sub));
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("constellation-template.toml"),
            "schema = 1\nkind = \"node\"\nsummary = \"Refreshed\"\nsubstitute = []\nnext = []\n",
        )
        .unwrap();
        fs::write(dir.join("README.md"), "first\n").unwrap();
        let mut register = vec!["--root", root, "template", "add", name];
        register.push(place);
        if let Some(subdir) = subdir {
            register.extend_from_slice(&["--subdir", subdir]);
        }
        let first = world.ok(&register);
        assert_eq!(first["source"], source.to_str().unwrap());
        fs::write(dir.join("README.md"), "second\n").unwrap();

        let out = world.run(&register);
        assert_eq!(
            out.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let text = String::from_utf8(out.stdout).unwrap();
        let command = text
            .split('`')
            .nth(1)
            .unwrap_or_else(|| panic!("no suggested command in {text}"));
        assert!(command.ends_with(&format!("--root {root}")), "{command}");
        if subdir.is_some() {
            assert!(command.contains("--subdir seed --refresh"), "{command}");
        } else {
            assert!(
                command.contains("/my templates/it'\\''s here'"),
                "{command}"
            );
        }

        let ran = world
            .fx
            .command("sh")
            .args(["-c", command])
            .current_dir(world.fx.home())
            .output_with_deadline()
            .expect("run the suggested command");
        assert_eq!(
            ran.status.code(),
            Some(0),
            "`{command}` failed: {}",
            String::from_utf8_lossy(&ran.stderr)
        );
        let shown = world.ok(&["--root", root, "template", "show", name]);
        assert_ne!(
            shown["digest"], first["digest"],
            "`{command}` did not refresh"
        );
        let again = world.ok(&register);
        assert_eq!(again["result"], "unchanged");
        assert_eq!(again["source_changed"], false);
    }
}

#[test]
fn a_template_holding_identity_or_an_escaping_link_is_refused() {
    let world = World::new();
    let dir = template_dir(&world);
    std::os::unix::fs::symlink("/etc/hosts", dir.join("hosts")).unwrap();
    assert_eq!(
        world.fails(&["template", "add", "studio", dir.to_str().unwrap()]),
        "template_link_escapes"
    );
    fs::remove_file(dir.join("hosts")).unwrap();
    fs::write(dir.join("constellation.toml"), "schema = 1\n").unwrap();
    assert_eq!(
        world.fails(&["template", "add", "studio", dir.to_str().unwrap()]),
        "template_has_identity"
    );
    assert_eq!(
        world.fails(&[
            "template",
            "add",
            "constellation-mine",
            dir.to_str().unwrap()
        ]),
        "template_name_reserved"
    );
}

#[test]
fn chained_and_cyclic_links_that_leave_a_template_are_refused() {
    let world = World::new();
    let dir = template_dir(&world);
    let source = dir.to_str().unwrap();
    fs::create_dir_all(dir.join("sub")).unwrap();
    for (link, target) in CHAINED {
        std::os::unix::fs::symlink(target, dir.join(link)).unwrap();
    }
    assert_eq!(
        world.fails(&["template", "add", "studio", source]),
        "template_link_escapes"
    );
    // The same chain, deeper: every hop stays inside by its spelling.
    fs::remove_file(dir.join("docs")).unwrap();
    fs::create_dir_all(dir.join("a/b/c")).unwrap();
    std::os::unix::fs::symlink("../../..", dir.join("a/b/c/up")).unwrap();
    std::os::unix::fs::symlink("a/b/c/up/../../../..", dir.join("docs")).unwrap();
    assert_eq!(
        world.fails(&["template", "add", "studio", source]),
        "template_link_escapes"
    );
    // A cycle never resolves.
    fs::remove_file(dir.join("docs")).unwrap();
    fs::remove_file(dir.join("a/b/c/up")).unwrap();
    std::os::unix::fs::symlink("two", dir.join("one")).unwrap();
    std::os::unix::fs::symlink("one", dir.join("two")).unwrap();
    assert_eq!(
        world.fails(&["template", "add", "studio", source]),
        "template_link_escapes"
    );
    assert!(!world.path("gallery").exists());
}

#[test]
fn links_between_files_inside_a_template_still_register_and_materialize() {
    let world = World::new();
    let dir = template_dir(&world);
    fs::write(dir.join("AGENTS.md"), "# agents\n").unwrap();
    std::os::unix::fs::symlink("AGENTS.md", dir.join("CLAUDE.md")).unwrap();
    // A link that goes up and back down is still inside.
    fs::create_dir_all(dir.join("sub")).unwrap();
    std::os::unix::fs::symlink("..", dir.join("sub/up")).unwrap();
    std::os::unix::fs::symlink("sub/up/AGENTS.md", dir.join("GEMINI.md")).unwrap();
    world.ok(&["template", "add", "studio", dir.to_str().unwrap()]);
    world.ok(&["hub", "init", "gallery", "--template", "studio"]);
    let gallery = world.path("gallery");
    assert_eq!(read(&gallery.join("CLAUDE.md")), "# agents\n");
    assert_eq!(read(&gallery.join("GEMINI.md")), "# agents\n");
    assert!(
        fs::symlink_metadata(gallery.join("CLAUDE.md"))
            .unwrap()
            .is_symlink()
    );
}

#[test]
fn a_git_template_with_chained_links_that_leave_it_is_refused() {
    let world = World::new();
    let repo = world.path("source");
    let bare = world.path("templates.git");
    world.fx.repository(
        &repo,
        &[
            ("seed/README.md", "hello", false),
            ("seed/sub/keep", "x", false),
        ],
    );
    for (link, target) in CHAINED {
        std::os::unix::fs::symlink(target, repo.join("seed").join(link)).unwrap();
    }
    world.fx.repository(&repo, &[]);
    world
        .fx
        .git(&world.work, &["clone", "--bare", "source", "templates.git"]);
    let url = format!("git+file://{}", bare.display());
    assert_eq!(
        world.fails(&[
            "template", "add", "unsafe", &url, "--subdir", "seed", "--kind", "hub"
        ]),
        "template_link_escapes"
    );
    // The same chain inside a tree that is only the subdirectory is fine
    // while it stays in: `sub/up` alone points at the root.
    fs::remove_file(repo.join("seed/docs")).unwrap();
    world.fx.repository(&repo, &[]);
    world
        .fx
        .git(&repo, &["push", "-f", bare.to_str().unwrap(), "HEAD:main"]);
    world.ok(&[
        "template", "add", "safe", &url, "--subdir", "seed", "--kind", "hub",
    ]);
}

#[test]
fn the_formation_house_file_is_never_written_through_a_link_out_of_the_workspace() {
    let world = World::new();
    let formation = world.fx.bin().join("formation");
    fs::create_dir_all(world.fx.bin()).unwrap();
    fs::write(&formation, "#!/bin/sh\necho formation 1.0.0\n").unwrap();
    fs::set_permissions(&formation, fs::Permissions::from_mode(0o755)).unwrap();
    world.ok(&["hub", "init", "workshop"]);
    let hub = world.path("workshop");
    let outside = world.path("outside");
    fs::create_dir_all(&outside).unwrap();
    fs::remove_dir_all(hub.join("docs")).unwrap();
    std::os::unix::fs::symlink("../outside", hub.join("docs")).unwrap();
    assert_eq!(
        world.fails(&["hub", "update", "workshop", "--tool", "formation"]),
        "path_leaves_workspace"
    );
    assert!(fs::read_dir(&outside).unwrap().next().is_none());
    // The link is the final part of `docs/domain`, and dangling.
    fs::remove_file(hub.join("docs")).unwrap();
    fs::create_dir_all(hub.join("docs")).unwrap();
    std::os::unix::fs::symlink("../../outside/absent", hub.join("docs/domain")).unwrap();
    assert_eq!(
        world.fails(&["hub", "update", "workshop", "--tool", "formation"]),
        "path_leaves_workspace"
    );
    assert!(fs::read_dir(&outside).unwrap().next().is_none());
    fs::remove_file(hub.join("docs/domain")).unwrap();
    world.ok(&["hub", "update", "workshop", "--tool", "formation"]);
    assert!(hub.join("docs/domain/formation-house.md").exists());
}

#[test]
fn reads_write_nothing() {
    let world = World::new();
    world.ok(&["hub", "init", "workshop"]);
    world.ok(&["node", "init", "toolkit", "--hub", "workshop"]);
    let root = world.fx.root();
    let hub = world.path("workshop");
    let before = (support::state_of(&root), tree(&hub));
    for args in [
        &["hub", "list"][..],
        &["hub", "show", "workshop"],
        &["node", "list"],
        &["node", "show", "toolkit"],
        &["template", "list"],
        &["template", "show", "constellation-hub", "--files"],
        &["status"],
        &["hub", "init", "lab", "--dry-run"],
    ] {
        world.ok(args);
    }
    assert_eq!((support::state_of(&root), tree(&hub)), before);
    assert!(!world.path("lab").exists());
}

/// A `[[node]]` of a Hub's manifest for a node this machine has not
/// registered, as a hostile clone could write it.
fn ghost_node(id: &str, name: &str, remote: &str) -> String {
    format!(
        "\n[[node]]\nid = \"cws_01JF4T7Q2M8XK3V9B6N5RDWH{id}\"\nname = \"{name}\"\n\
         path = \"codebases/{name}\"\nremote = {remote:?}\n"
    )
}

/// A `[[template]]` of a Hub's manifest that this machine has not registered.
fn listed_template(name: &str, source: &str, revision: &str, subdir: &str) -> String {
    let revision = if revision.is_empty() {
        String::new()
    } else {
        format!("revision = {revision:?}\n")
    };
    let subdir = if subdir.is_empty() {
        String::new()
    } else {
        format!("subdir = {subdir:?}\n")
    };
    format!(
        "\n[[template]]\nname = \"{name}\"\nkind = \"node\"\nsource = {source:?}\n{revision}{subdir}\
         digest = \"sha256:{}\"\n",
        "0".repeat(64)
    )
}

#[cfg(target_os = "linux")]
#[test]
fn manifest_node_commands_keep_the_exact_physical_path() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::symlink;

    let world = World::new();
    world.ok(&["hub", "init", "workshop"]);
    let hub = world.path("workshop");
    let physical = hub.join(OsStr::from_bytes(b"team's \xff $(touch PWNED)"));
    fs::create_dir_all(physical.join("present")).unwrap();
    symlink(&physical, hub.join("alias")).unwrap();
    let manifest = hub.join("constellation.toml");
    let remote = "https://example.com/node.git";
    fs::write(
        &manifest,
        format!(
            "{}{}{}",
            read(&manifest),
            ghost_node("AA", "present", remote).replace("codebases/", "alias/"),
            ghost_node("AB", "missing", remote).replace("codebases/", "alias/"),
        ),
    )
    .unwrap();
    let steps = next_commands(&world.ok(&["status"]));
    let recorder = b"#!/bin/sh\nprintf '%s\\0' \"$@\"\n";
    support::write_executable(&world.fx.bin().join("git"), recorder);
    support::write_executable(&world.fx.bin().join("constellation"), recorder);

    for (node, clones) in [("present", false), ("missing", true)] {
        let step = steps
            .iter()
            .find(|step| step.contains("node add") && step.contains(node))
            .unwrap_or_else(|| panic!("no registration command for {node}: {steps:?}"));
        let target = physical.join(node);
        let target = target.as_os_str().as_bytes();
        let mut want = Vec::new();
        if clones {
            want.extend([b"clone".as_slice(), b"--", remote.as_bytes(), target]);
        }
        let root = world.fx.root();
        want.extend([
            b"node".as_slice(),
            b"add",
            target,
            b"--hub",
            b"workshop",
            b"--root",
            root.as_os_str().as_bytes(),
        ]);
        let result = world.fx.posix_sh(step);
        assert!(
            result.status.success(),
            "`{step}`: {}",
            support::text(&result.stderr)
        );
        let words: Vec<_> = result
            .stdout
            .strip_suffix(b"\0")
            .unwrap()
            .split(|byte| *byte == 0)
            .collect();
        assert_eq!(words, want, "`{step}`");
        assert!(!world.fx.elsewhere("sh-cwd/PWNED").exists());
    }
}

#[test]
fn manifest_values_reach_a_next_command_only_checked_and_quoted() {
    let world = World::new();
    world.ok(&["hub", "init", "workshop"]);
    let path = world.path("workshop/constellation.toml");
    let commit = "2b51a84dd46992aa072bab79bdcb19720c7e7bae";
    let mut manifest = read(&path);
    for (id, name, remote) in [
        ("AA", "opt-flag", "--upload-pack=touch-pwned"),
        ("AB", "spaced", "https://example.com/x.git; touch pwned"),
        ("AC", "newline", "https://example.com/x.git\ntouch pwned"),
        ("AD", "helper", "ext::sh -c touch% pwned"),
        (
            "AE",
            "meta",
            "https://example.com/$(touch${IFS}pwned)`id`;x.git",
        ),
        ("AF", "plain", "https://example.com/plain.git"),
    ] {
        manifest.push_str(&ghost_node(id, name, remote));
    }
    for (name, source, revision, subdir) in [
        ("escape", "./../../etc", "", ""),
        ("absolute", "./", "", "/etc"),
        (
            "spaced",
            "git+https://example.com/t.git; touch pwned",
            "",
            "",
        ),
        ("option", "git+--upload-pack=touch-pwned", "", ""),
        (
            "branch",
            "git+https://example.com/t.git",
            "main; touch pwned",
            "",
        ),
        ("up", "git+https://example.com/t.git", "", "../x"),
        ("dash", "git+https://example.com/t.git", "", "-x"),
        (
            "meta",
            "git+https://example.com/$(touch${IFS}pwned).git",
            commit,
            "a b",
        ),
        ("inside", "./templates/service", "", ""),
    ] {
        manifest.push_str(&listed_template(name, source, revision, subdir));
    }
    fs::write(&path, manifest).unwrap();

    let status = world.ok(&["status"]);
    let commands: Vec<&str> = status["next"]
        .as_array()
        .unwrap()
        .iter()
        .map(|step| step["command"].as_str().unwrap())
        .collect();
    let hub = world.path("workshop");
    let hub = hub.canonicalize().unwrap();
    let hub = hub.display();
    let wanted = [
        format!(
            "git clone -- 'https://example.com/$(touch${{IFS}}pwned)`id`;x.git' {hub}/codebases/meta \
             && constellation node add {hub}/codebases/meta --hub workshop"
        ),
        format!(
            "git clone -- https://example.com/plain.git {hub}/codebases/plain \
             && constellation node add {hub}/codebases/plain --hub workshop"
        ),
        format!(
            "constellation template add meta \
             'git+https://example.com/$(touch${{IFS}}pwned).git#{commit}' --subdir 'a b' \
             --digest sha256:{}",
            "0".repeat(64)
        ),
        format!(
            "constellation template add inside {hub}/templates/service \
             --digest sha256:{}",
            "0".repeat(64)
        ),
    ];
    for command in &wanted {
        let command = format!("{command} --root {}", world.fx.root().display());
        assert!(
            commands.contains(&command.as_str()),
            "{command}\nmissing from {commands:#?}"
        );
    }
    let offered: Vec<&&str> = commands
        .iter()
        .filter(|command| command.contains("git clone") || command.contains("template add"))
        .collect();
    assert_eq!(
        offered.len(),
        wanted.len(),
        "a refused value still got a command: {commands:#?}"
    );
    let shown = world.ok(&["hub", "show", "workshop"]);
    let remote_problems: Vec<&str> = shown["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|node| {
            node["checks"]
                .as_array()
                .unwrap()
                .iter()
                .any(|check| check["check"] == "remote" && check["ok"] == false)
        })
        .map(|node| node["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        remote_problems,
        ["opt-flag", "spaced", "newline", "helper"],
        "{shown}"
    );
    let template_check = shown["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|check| check["check"] == "template")
        .unwrap();
    let detail = template_check["detail"].as_str().unwrap();
    for refused in [
        "escape", "absolute", "spaced", "option", "branch", "up", "dash",
    ] {
        assert!(
            detail.contains(&format!("{refused} (")),
            "{refused} not reported in {detail}"
        );
    }
    assert!(!detail.contains("meta ("), "{detail}");
    assert!(!detail.contains("inside ("), "{detail}");
}

#[test]
fn node_removal_retries_after_a_malformed_hub_manifest() {
    let world = World::new();
    world.ok(&["hub", "init", "workshop", "--without-orbit"]);
    let node = world.ok(&[
        "node",
        "init",
        "toolkit",
        "--hub",
        "workshop",
        "--without-orbit",
    ]);
    let id = node["id"].as_str().unwrap();
    let manifest_path = world.path("workshop/constellation.toml");
    let manifest = read(&manifest_path);
    assert!(manifest.contains(id));
    let node_path = world.path("workshop/codebases/toolkit");
    let files = tree(&node_path);

    fs::write(&manifest_path, "this is [not a manifest").unwrap();
    assert_eq!(
        world.fails(&["node", "remove", "toolkit", "--confirm"]),
        "manifest_invalid"
    );
    assert_eq!(world.ok(&["node", "show", "toolkit"])["id"], id);
    let members = world.ok(&["node", "list", "--hub", "workshop"]);
    assert!(
        members["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["id"] == id)
    );
    assert_eq!(tree(&node_path), files);

    fs::write(&manifest_path, manifest).unwrap();
    world.ok(&["node", "remove", "toolkit", "--confirm"]);
    let members = world.ok(&["node", "list", "--hub", "workshop"]);
    assert!(
        members["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["id"] != id)
    );
    assert!(!read(&manifest_path).contains(id));
    assert_eq!(tree(&node_path), files);
}

#[test]
fn remove_forgets_the_records_and_register_restores_the_id() {
    let world = World::new();
    world.ok(&["hub", "init", "workshop"]);
    let node = world.ok(&["node", "init", "toolkit", "--hub", "workshop"]);
    assert_eq!(
        world.fails(&["node", "remove", "toolkit"]),
        "confirm_required"
    );
    world.ok(&["node", "remove", "toolkit", "--confirm"]);
    assert!(!read(&world.path("workshop/constellation.toml")).contains("toolkit"));
    let path = world.path("workshop/codebases/toolkit");
    assert!(path.join("constellation.toml").exists());
    let back = world.ok(&["node", "add", path.to_str().unwrap(), "--hub", "workshop"]);
    assert_eq!(back["id"], node["id"]);
}

#[test]
fn the_built_in_templates_are_the_trees_in_the_repository() {
    let world = World::new();
    let templates = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates");
    for name in ["constellation-hub", "constellation-node"] {
        let dir = templates.join(name);
        let mut on_disk: Vec<String> = tree(&dir)
            .into_iter()
            .map(|(path, _)| {
                path.strip_prefix(&dir)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()
            })
            .filter(|path| path != "constellation-template.toml")
            .collect();
        on_disk.sort();
        let shown = world.ok(&["template", "show", name, "--files"]);
        let mut compiled: Vec<String> = shown["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|file| file["path"].as_str().unwrap().to_owned())
            .collect();
        compiled.sort();
        // The manifest describes the tree; it is not copied.
        assert_eq!(compiled, on_disk, "{name} drifted from templates/{name}");
    }
    world.ok(&["hub", "init", "workshop"]);
    assert_eq!(
        fs::read(world.path("workshop/CLAUDE.md")).unwrap(),
        fs::read(templates.join("constellation-hub/CLAUDE.md")).unwrap()
    );
}

#[test]
fn bare_git_template_preserves_links_and_checks_the_current_source() {
    let world = World::new();
    let repo = world.path("source");
    let bare = world.path("templates.git");
    world
        .fx
        .repository(&repo, &[("seed/README.md", "hello", false)]);
    std::os::unix::fs::symlink("README.md", repo.join("seed/guide")).unwrap();
    let revision = world.fx.repository(&repo, &[]);
    world
        .fx
        .git(&world.work, &["clone", "--bare", "source", "templates.git"]);
    let url = format!("git+file://{}", bare.display());
    let local = world.ok(&[
        "template",
        "add",
        "local",
        repo.join("seed").to_str().unwrap(),
        "--kind",
        "hub",
    ]);
    let remote = world.ok(&[
        "template", "add", "remote", &url, "--subdir", "seed", "--kind", "hub",
    ]);
    assert_eq!(remote["revision"], revision);
    assert_eq!(remote["digest"], local["digest"]);
    let show = ["template", "show", "remote", "--check-source"];
    let staging = world.fx.root().join("staging");
    world.ok(&["init"]);
    fs::remove_dir(staging.join("templates")).unwrap();
    assert_eq!(fs::read_dir(&staging).unwrap().count(), 0);
    assert_eq!(world.ok(&show)["source_changed"], false);
    assert!(staging.is_dir(), "initialized staging was removed");
    assert_eq!(fs::read_dir(staging.join("templates")).unwrap().count(), 0);
    assert_eq!(world.ok(&show)["source_changed"], false);
    assert_eq!(fs::read_dir(staging.join("templates")).unwrap().count(), 0);
    let sibling = staging.join("templates/other");
    fs::create_dir_all(&sibling).unwrap();
    fs::write(sibling.join("keep"), "keep").unwrap();
    world
        .fx
        .repository(&repo, &[("seed/README.md", "edited", false)]);
    world
        .fx
        .git(&repo, &["push", bare.to_str().unwrap(), "HEAD:main"]);
    assert_eq!(world.ok(&show)["source_changed"], true);
    assert_eq!(fs::read_to_string(sibling.join("keep")).unwrap(), "keep");
    fs::remove_dir_all(&sibling).unwrap();
    let pin = format!("{url}#{revision}");
    let pinned = world.ok(&[
        "template", "add", "pinned", &pin, "--subdir", "seed", "--kind", "hub",
    ]);
    assert_eq!(pinned["digest"], local["digest"]);
    fs::create_dir_all(&sibling).unwrap();
    fs::write(sibling.join("keep"), "keep").unwrap();
    std::os::unix::fs::symlink("../outside", repo.join("seed/escape")).unwrap();
    world.fx.repository(&repo, &[]);
    world
        .fx
        .git(&repo, &["push", bare.to_str().unwrap(), "HEAD:main"]);
    assert_eq!(world.fails(&show), "template_link_escapes");
    assert!(staging.is_dir());
    assert_eq!(fs::read_to_string(sibling.join("keep")).unwrap(), "keep");
    fs::remove_dir_all(&sibling).unwrap();
    assert_eq!(fs::read_dir(staging.join("templates")).unwrap().count(), 0);
    assert_eq!(world.fails(&show), "template_link_escapes");
    assert!(staging.is_dir());
    assert_eq!(fs::read_dir(staging.join("templates")).unwrap().count(), 0);
    assert_eq!(
        world.fails(&[
            "template", "add", "unsafe", &url, "--subdir", "seed", "--kind", "hub"
        ]),
        "template_link_escapes"
    );
}

#[test]
fn git_template_accepts_the_same_subdir_spellings_as_a_directory() {
    let world = World::new();
    let repo = world.path("source");
    let bare = world.path("templates.git");
    world.fx.repository(
        &repo,
        &[
            ("a/b/README.md", "hello", false),
            ("a/b/sub/note", "v1", false),
        ],
    );
    world
        .fx
        .git(&world.work, &["clone", "--bare", "source", "templates.git"]);
    let dir_source = repo.to_str().unwrap();
    let git_url = format!("git+file://{}", bare.display());
    let spellings = [
        ("dot-slash", "./a/b"),
        ("double-slash", "a//b"),
        ("inner-dot", "a/./b"),
        ("trailing-slash", "a/b/"),
        ("trailing-dot", "a/b/."),
    ];
    let sources = [("dir", dir_source), ("git", git_url.as_str())];
    let mut git_names = Vec::new();
    for (source_kind, source) in sources {
        for (suffix, subdir) in spellings {
            let canonical_first = format!("{source_kind}-{suffix}-canonical-first");
            let canonical = world.ok(&[
                "template",
                "add",
                &canonical_first,
                source,
                "--subdir",
                "a/b",
                "--kind",
                "hub",
            ]);
            let alternate = world.ok(&[
                "template",
                "add",
                &canonical_first,
                source,
                "--subdir",
                subdir,
                "--kind",
                "hub",
            ]);
            assert_eq!(alternate["result"], "unchanged", "{source_kind} {subdir}");
            assert_eq!(alternate["subdir"], "a/b", "{source_kind} {subdir}");
            assert_eq!(
                alternate["digest"], canonical["digest"],
                "{source_kind} {subdir}"
            );

            let alternate_first = format!("{source_kind}-{suffix}-alternate-first");
            let alternate = world.ok(&[
                "template",
                "add",
                &alternate_first,
                source,
                "--subdir",
                subdir,
                "--kind",
                "hub",
            ]);
            assert_eq!(alternate["subdir"], "a/b", "normalized new row {subdir}");
            let canonical = world.ok(&[
                "template",
                "add",
                &alternate_first,
                source,
                "--subdir",
                "a/b",
                "--kind",
                "hub",
            ]);
            assert_eq!(canonical["result"], "unchanged", "{source_kind} {subdir}");
            assert_eq!(canonical["subdir"], "a/b", "{source_kind} {subdir}");
            if source_kind == "git" {
                git_names.extend([canonical_first, alternate_first]);
            }
        }

        let mismatch_name = format!("{source_kind}-mismatch");
        world.ok(&[
            "template",
            "add",
            &mismatch_name,
            source,
            "--subdir",
            "a/b",
            "--kind",
            "hub",
        ]);
        assert_eq!(
            world.fails(&[
                "template",
                "add",
                &mismatch_name,
                source,
                "--subdir",
                "a/c",
                "--kind",
                "hub",
            ]),
            "template_source_differs",
            "different {source_kind} subdirectory"
        );

        let legacy_name = format!("{source_kind}-legacy");
        world.ok(&[
            "template",
            "add",
            &legacy_name,
            source,
            "--subdir",
            "a/b",
            "--kind",
            "hub",
        ]);
        let legacy_subdir = "a//./b/";
        support::execute(
            &world.fx.root(),
            &format!("UPDATE template SET subdir = '{legacy_subdir}' WHERE name = '{legacy_name}'"),
        );
        let legacy_again = world.ok(&[
            "template",
            "add",
            &legacy_name,
            source,
            "--subdir",
            "a/b",
            "--kind",
            "hub",
        ]);
        assert_eq!(
            legacy_again["result"], "unchanged",
            "legacy {source_kind} row"
        );
        assert_eq!(
            legacy_again["subdir"], legacy_subdir,
            "no legacy row rewrite"
        );

        let root_name = format!("{source_kind}-root");
        let root = world.ok(&["template", "add", &root_name, source, "--kind", "hub"]);
        assert_eq!(root["subdir"], serde_json::Value::Null);
        let root_dot = world.ok(&[
            "template", "add", &root_name, source, "--subdir", ".", "--kind", "hub",
        ]);
        assert_eq!(
            root_dot["result"], "unchanged",
            "root spelling {source_kind}"
        );
        assert_eq!(root_dot["subdir"], serde_json::Value::Null);
        assert_eq!(root_dot["digest"], root["digest"]);
    }
    world
        .fx
        .repository(&repo, &[("a/b/README.md", "updated", false)]);
    world
        .fx
        .git(&repo, &["push", bare.to_str().unwrap(), "HEAD:main"]);
    for git_name in git_names {
        assert_eq!(
            world.ok(&["template", "show", &git_name, "--check-source"])["source_changed"],
            true,
            "changed check-source for {git_name}"
        );
    }
    for source in [dir_source, git_url.as_str()] {
        for bad in ["../a/b", "a/../b", "/a/b"] {
            assert_eq!(
                world.fails(&[
                    "template", "add", "bad", source, "--subdir", bad, "--kind", "hub"
                ]),
                "template_subdir_invalid",
                "{source} {bad}"
            );
        }
    }
}

#[test]
fn a_file_at_the_staging_parent_is_refused_before_anything_is_staged() {
    let world = World::new();
    let repo = world.path("source");
    let bare = world.path("templates.git");
    world
        .fx
        .repository(&repo, &[("seed/README.md", "hello", false)]);
    world
        .fx
        .git(&world.work, &["clone", "--bare", "source", "templates.git"]);
    let url = format!("git+file://{}", bare.display());
    world.ok(&[
        "template", "add", "remote", &url, "--subdir", "seed", "--kind", "hub",
    ]);
    let staging = world.fx.root().join("staging");
    fs::create_dir_all(&staging).unwrap();
    let parent = staging.join("templates");
    if parent.is_dir() {
        fs::remove_dir(&parent).unwrap();
    }
    fs::write(&parent, "occupied").unwrap();
    let out = world.run(&["--json", "template", "show", "remote", "--check-source"]);
    assert_ne!(out.status.code(), Some(0), "the check ran over a file");
    let error = String::from_utf8(out.stderr).unwrap();
    let value: serde_json::Value = serde_json::from_str(&error).expect("a JSON error");
    assert_eq!(value["code"], "path_occupied", "{error}");
    assert!(error.contains(&parent.display().to_string()), "{error}");
    assert_eq!(fs::read_to_string(&parent).unwrap(), "occupied");
}

#[test]
fn usage_and_failed_setup_have_readable_single_causes() {
    let world = World::new();
    let usage = world.run(&["hub", "init", "--wrong"]);
    let text = String::from_utf8(usage.stderr).unwrap();
    assert!(text.contains("\nUsage:") && !text.contains("\\n"), "{text}");
    fs::write(world.orbit.join("fail-init"), "").unwrap();
    let out = world.run(&["hub", "init", "workshop"]);
    let error = String::from_utf8(out.stderr).unwrap();
    assert_eq!(
        error.matches("base branch main does not exist").count(),
        1,
        "{error}"
    );
    assert!(error.contains("again"), "{error}");
}

#[test]
fn only_generated_index_edits_count_as_unchanged() {
    let world = World::new();
    let init = ["hub", "init", "workshop"];
    world.ok(&init);
    world.ok(&["node", "init", "toolkit", "--hub", "workshop"]);
    let index = world.path("workshop/INDEX.md");
    let before = read(&index);
    let rerun = || {
        let report = world.ok(&init);
        let files = report["files"].as_array().unwrap();
        files
            .iter()
            .find(|file| {
                file["path"]
                    .as_str()
                    .unwrap()
                    .ends_with("/workshop/INDEX.md")
            })
            .unwrap()["change"]
            .clone()
    };
    assert_eq!(rerun(), "unchanged");
    assert_eq!(read(&index), before);
    fs::write(&index, format!("My notes\n{before}")).unwrap();
    assert_eq!(rerun(), "kept");
    assert!(read(&index).starts_with("My notes"));
}

#[test]
fn a_node_add_keeps_non_utf8_bytes_outside_the_index_block() {
    let world = World::new();
    world.ok(&["hub", "init", "workshop"]);
    let index = world.path("workshop/INDEX.md");
    let mut bytes = b"Notes caf\xE9\n".to_vec();
    bytes.extend(fs::read(&index).unwrap());
    fs::write(&index, &bytes).unwrap();
    world.ok(&["node", "init", "toolkit", "--hub", "workshop"]);
    let after = fs::read(&index).unwrap();
    assert!(after.starts_with(b"Notes caf\xE9\n"), "user bytes changed");
    assert!(String::from_utf8_lossy(&after).contains("| toolkit |"));
}

/// The rows of an `INDEX.md`'s generated block, after checking that the
/// file holds exactly one pair of markers.
fn index_rows(text: &str) -> Vec<&str> {
    let begin = "<!-- constellation:nodes:begin -->";
    let end = "<!-- constellation:nodes:end -->";
    assert_eq!(text.matches(begin).count(), 1, "{text}");
    assert_eq!(text.matches(end).count(), 1, "{text}");
    let block = &text[text.find(begin).unwrap()..text.find(end).unwrap()];
    block.lines().filter(|line| line.starts_with('|')).collect()
}

#[test]
fn a_crafted_node_entry_stays_on_one_row_and_keeps_the_index_markers_whole() {
    let world = World::new();
    world.ok(&["hub", "init", "workshop"]);
    let index = world.path("workshop/INDEX.md");
    let manifest = world.path("workshop/constellation.toml");
    // A path and a remote with newlines, table pipes, link brackets, a row of
    // their own and the closing marker, as a hostile clone could write them.
    let path = "codebases/a|b\n| owned | x | y |\n<!-- constellation:nodes:end --> injected [x](y)";
    let remote = "https://example.com/a|b\n<!-- constellation:nodes:end -->\nrun this";
    let mut text = read(&manifest);
    text.push_str(&format!(
        "\n[[node]]\nid = \"cws_01JF4T7Q2M8XK3V9B6N5RDWHAA\"\nname = \"hostile\"\n\
         path = {path:?}\nremote = {remote:?}\n"
    ));
    fs::write(&manifest, text).unwrap();
    world.ok(&["node", "init", "toolkit", "--hub", "workshop"]);

    let shown_path = concat!(
        r"codebases/a\|b \| owned \| x \| y \| ",
        "&lt;!-- constellation:nodes:end --&gt; injected ",
        r"\[x\]\(y\)",
    );
    let shown_remote = r"https://example.com/a\|b &lt;!-- constellation:nodes:end --&gt; run this";
    let hostile_row = format!("| hostile | [{shown_path}]({shown_path}) | {shown_remote} |");
    let text = read(&index);
    // The header, its rule, and one row per node.
    let rows = index_rows(&text);
    assert_eq!(rows.len(), 4, "{text}");
    assert!(rows.contains(&hostile_row.as_str()), "{text}");
    assert!(
        text.lines()
            .filter(|line| line.contains("injected"))
            .all(|line| line.starts_with("| hostile |")),
        "{text}"
    );

    // A later sync replaces the same block: the text before it is kept, and
    // the hostile node still fills one row.
    fs::write(&index, format!("My notes\n{text}")).unwrap();
    world.ok(&["node", "init", "second", "--hub", "workshop"]);
    let again = read(&index);
    assert!(again.starts_with("My notes\n"), "{again}");
    let rows = index_rows(&again);
    assert_eq!(rows.len(), 5, "{again}");
    assert!(rows.contains(&hostile_row.as_str()), "{again}");
    assert!(
        again
            .lines()
            .filter(|line| line.contains("injected"))
            .all(|line| line.starts_with("| hostile |")),
        "{again}"
    );
}

#[test]
fn a_formation_line_keeps_non_utf8_bytes_in_agents_md() {
    let world = World::new();
    let formation = world.fx.bin().join("formation");
    fs::create_dir_all(world.fx.bin()).unwrap();
    fs::write(&formation, "#!/bin/sh\necho formation 1.0.0\n").unwrap();
    fs::set_permissions(&formation, fs::Permissions::from_mode(0o755)).unwrap();
    world.ok(&["hub", "init", "workshop"]);
    let agents = world.path("workshop/AGENTS.md");
    let mut bytes = b"Notes caf\xE9\n".to_vec();
    bytes.extend(fs::read(&agents).unwrap());
    fs::write(&agents, &bytes).unwrap();
    world.ok(&["hub", "update", "workshop", "--tool", "formation"]);
    let after = fs::read(&agents).unwrap();
    assert!(after.starts_with(b"Notes caf\xE9\n"), "user bytes changed");
    assert!(String::from_utf8_lossy(&after).contains("docs/domain/formation-house.md"));
}

#[test]
fn git_errors_show_the_exit_code_and_diagnostic_as_text() {
    let world = World::new();
    let url = format!("git+file://{}", world.path("absent.git").display());
    let out = world.run(&["template", "add", "missing", &url, "--kind", "hub"]);
    assert!(!out.status.success());
    let error = String::from_utf8(out.stderr).unwrap();
    assert!(
        error.contains("exit code 128") && error.contains("absent.git"),
        "{error}"
    );
    assert!(
        !error.contains("Some(") && !error.contains("\\n"),
        "{error}"
    );
}

#[test]
fn scoped_binding_uses_only_the_selected_orbit_root() {
    for flag in [false, true] {
        let world = World::new();
        let scoped = world.fx.root().join("orbit");
        let root = world.fx.root();
        let mut prefix = Vec::new();
        if flag {
            prefix.extend(["--root", root.to_str().unwrap()]);
        }
        let mut hub = prefix.clone();
        hub.extend(["hub", "init", "scoped"]);
        world.ok(&hub);
        let mut node = prefix.clone();
        node.extend(["node", "init", "child", "--hub", "scoped"]);
        world.ok(&node);
        let mut discovery = prefix;
        discovery.extend(["hub", "show", "scoped"]);
        world.ok(&discovery);
        let calls = world.fx.orbit_calls(&world.orbit);
        let roots = world.fx.orbit_roots(&world.orbit);
        assert_eq!(calls.len(), roots.len());
        assert!(calls.iter().any(|call| call.starts_with("workspace list")));
        assert!(calls.iter().any(|call| call.starts_with("workspace init")));
        assert!(
            roots.iter().all(|root| root == scoped.to_str().unwrap()),
            "{calls:?} {roots:?}"
        );
    }
}

#[test]
fn scoped_binding_refuses_an_outside_orbit_root_before_workspace_effects() {
    for flag in [false, true] {
        for dry in [false, true] {
            let world = World::new();
            let outside = world.fx.elsewhere("outside-orbit/config.toml");
            fs::write(&outside, "sentinel").unwrap();
            let mut args = vec!["--json"];
            let root = world.fx.root();
            if flag {
                args.extend(["--root", root.to_str().unwrap()]);
            }
            args.extend(["hub", "init", "refused"]);
            if dry {
                args.push("--dry-run");
            }
            let output = world
                .fx
                .cmd(&args)
                .env("ORBIT_ROOT", outside.parent().unwrap())
                .current_dir(&world.work)
                .output_with_deadline()
                .unwrap();
            assert!(!output.status.success());
            assert!(String::from_utf8_lossy(&output.stderr).contains("plugin_orbit_outside_scope"));
            assert!(!world.path("refused").exists());
            assert!(world.fx.orbit_calls(&world.orbit).is_empty());
            assert_eq!(fs::read_to_string(outside).unwrap(), "sentinel");
        }
    }
}

#[test]
fn unscoped_binding_uses_the_users_orbit_root() {
    for explicit in [false, true] {
        let world = World::new();
        let root = if explicit {
            let root = world.fx.elsewhere("ordinary-orbit/config.toml");
            fs::write(&root, "").unwrap();
            root.parent().unwrap().to_path_buf()
        } else {
            world.fx.home().join(".orbit")
        };
        let mut command = world.fx.cmd(&["--json", "hub", "init", "ordinary"]);
        command
            .env_remove("CONSTELLATION_ROOT")
            .current_dir(&world.work);
        if explicit {
            command.env("ORBIT_ROOT", &root);
        }
        let output = command.output_with_deadline().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let calls = world.fx.orbit_calls(&world.orbit);
        let roots = world.fx.orbit_roots(&world.orbit);
        assert_eq!(calls.len(), roots.len());
        assert!(calls.iter().any(|call| call.starts_with("workspace list")));
        assert!(calls.iter().any(|call| call.starts_with("workspace init")));
        let expected = if explicit {
            root.to_str().unwrap()
        } else {
            "unset"
        };
        assert!(roots.iter().all(|value| value == expected), "{roots:?}");
    }
}

/// The command between backticks that an error's message says to run.
fn named_remedy(stderr: &[u8]) -> (String, String) {
    let error: serde_json::Value = serde_json::from_slice(stderr).expect("a JSON error");
    let message = error["error"].as_str().unwrap().to_owned();
    let command = message
        .split('`')
        .nth(1)
        .unwrap_or_else(|| panic!("no command in {message}"))
        .to_owned();
    (error["code"].as_str().unwrap().to_owned(), command)
}

/// The steps a `--json` report lists as commands.
fn next_commands(report: &serde_json::Value) -> Vec<String> {
    report["next"]
        .as_array()
        .unwrap()
        .iter()
        .map(|step| step["command"].as_str().unwrap().to_owned())
        .collect()
}

/// Extract the Orbit action from a setup step's failure.
fn failed_orbit_action(message: &str) -> &str {
    let (_, failure) = message
        .split_once("(orbit) failed: ")
        .unwrap_or_else(|| panic!("no Orbit step failure in {message}"));
    let (action, _) = failure
        .split_once(" failed: ")
        .unwrap_or_else(|| panic!("no Orbit action in {message}"));
    action
}

#[test]
fn orbit_command_inventory_matches_golden() {
    let mut inventory = orbit_inventory::Inventory::default();
    scoped_orbit_setup_remedy_names_the_selected_registry_and_unblocks_the_retry(&mut inventory);
    a_scoped_retry_registers_the_directory_it_runs_in(&mut inventory);
    scoped_name_taken_remedy_names_the_selected_registry(&mut inventory);
    missing_post_init_registration_is_a_diagnostic_label(&mut inventory);
    orbit_inventory::check("workspace", &inventory);
}

fn scoped_orbit_setup_remedy_names_the_selected_registry_and_unblocks_the_retry(
    inventory: &mut orbit_inventory::Inventory,
) {
    for flag in [false, true] {
        let world = World::new();
        let scope = world.fx.private_folder("scope dir").join("my root");
        support::prepare_scoped_orbit(&scope);
        let registry = scope.join("orbit");
        fs::remove_file(registry.join("config.toml")).unwrap();
        // The private home's own Orbit is set up: a bare `orbit init` would
        // not be the remedy for the registry this run needs.
        assert!(world.fx.home().join(".orbit/config.toml").exists());
        let quoted = format!("'{}'", registry.display());
        let bind = |args: &[&str]| {
            let mut all = vec!["--json"];
            if flag {
                all.extend(["--root", scope.to_str().unwrap()]);
            }
            all.extend_from_slice(args);
            let mut command = world.fx.cmd(&all);
            if !flag {
                command.env("CONSTELLATION_ROOT", &scope);
            }
            command
                .current_dir(&world.work)
                .output_with_deadline()
                .expect("run binary")
        };

        let blocked = bind(&["hub", "init", "workshop"]);
        assert_ne!(blocked.status.code(), Some(0));
        let (code, remedy) = named_remedy(&blocked.stderr);
        assert_eq!(code, "orbit_not_ready");
        assert_eq!(
            remedy,
            format!(
                "orbit --root {quoted} init --non-interactive --machine-name <name> --task-prefix <ABC>"
            )
        );
        inventory.record(
            "Hub and node setup remedy",
            "Runnable command",
            &orbit_inventory::normalize_path(&remedy, &registry, "<orbit-root>"),
        );
        assert!(
            world
                .fx
                .orbit_calls(&world.orbit)
                .iter()
                .all(|call| !call.contains("workspace init"))
        );

        // With the placeholders filled in, the remedy unblocks the retry.
        let remedy = remedy.replace("<name>", "box").replace("<ABC>", "ABC");
        let ran = world
            .fx
            .command("sh")
            .args(["-c", &remedy])
            .current_dir(&world.work)
            .output_with_deadline()
            .expect("run the remedy");
        assert!(
            ran.status.success(),
            "{}",
            String::from_utf8_lossy(&ran.stderr)
        );
        assert!(registry.join("config.toml").exists());

        let dry = bind(&["hub", "init", "workshop", "--dry-run"]);
        assert!(dry.status.success(), "{}", support::text(&dry.stderr));
        let dry: serde_json::Value = serde_json::from_slice(&dry.stdout).unwrap();
        let orbit = dry["steps"]
            .as_array()
            .unwrap()
            .iter()
            .find(|step| step["step"] == "orbit")
            .expect("the dry-run Orbit step");
        assert_eq!(orbit["result"], "would do");
        assert!(world.calls("workspace init").is_empty());
        inventory.record(
            "Scoped setup dry-run Orbit step",
            "Display-only detail",
            &orbit_inventory::normalize_path(
                orbit["detail"].as_str().unwrap(),
                &registry,
                "<orbit-root>",
            ),
        );

        let made = bind(&["hub", "init", "workshop"]);
        assert!(
            made.status.success(),
            "{}",
            String::from_utf8_lossy(&made.stderr)
        );
        let made: serde_json::Value = serde_json::from_slice(&made.stdout).unwrap();
        let node = bind(&["node", "init", "child", "--hub", "workshop"]);
        assert!(
            node.status.success(),
            "{}",
            String::from_utf8_lossy(&node.stderr)
        );
        let node: serde_json::Value = serde_json::from_slice(&node.stdout).unwrap();
        let mcp = format!("&& orbit --root {quoted} workspace init --mcp");
        for (surface, report) in [("Hub setup MCP step", made), ("Node setup MCP step", node)] {
            let command = next_commands(&report)
                .into_iter()
                .find(|command| command.starts_with("cd ") && command.ends_with(&mcp))
                .unwrap_or_else(|| panic!("no scoped Orbit MCP command in {report}"));
            let workspace = Path::new(report["path"].as_str().unwrap());
            let normalized = orbit_inventory::normalize_path(&command, workspace, "<workspace>");
            inventory.record(
                surface,
                "Runnable command",
                &orbit_inventory::normalize_path(&normalized, &registry, "<orbit-root>"),
            );
        }
        let roots = world.fx.orbit_roots(&world.orbit);
        assert!(
            roots.iter().all(|root| root == registry.to_str().unwrap()),
            "{roots:?}"
        );
    }
}

#[test]
fn unscoped_orbit_setup_remedy_stays_bare() {
    let world = World::new();
    let ready = world.fx.home().join(".orbit/config.toml");
    fs::remove_file(&ready).unwrap();
    let bind = || {
        world
            .fx
            .cmd(&["--json", "hub", "init", "ordinary"])
            .env_remove("CONSTELLATION_ROOT")
            .current_dir(&world.work)
            .output_with_deadline()
            .expect("run binary")
    };
    let blocked = bind();
    assert_ne!(blocked.status.code(), Some(0));
    let (code, remedy) = named_remedy(&blocked.stderr);
    assert_eq!(code, "orbit_not_ready");
    assert_eq!(
        remedy,
        "orbit init --non-interactive --machine-name <name> --task-prefix <ABC>"
    );
    let remedy = remedy.replace("<name>", "box").replace("<ABC>", "ABC");
    let ran = world
        .fx
        .command("sh")
        .args(["-c", &remedy])
        .current_dir(&world.work)
        .output_with_deadline()
        .expect("run the remedy");
    assert!(
        ran.status.success(),
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    assert!(ready.exists());
    let made = bind();
    assert!(
        made.status.success(),
        "{}",
        String::from_utf8_lossy(&made.stderr)
    );
    let made: serde_json::Value = serde_json::from_slice(&made.stdout).unwrap();
    assert!(
        next_commands(&made)
            .iter()
            .any(|command| command.starts_with("cd ")
                && command.ends_with("&& orbit workspace init --mcp"))
    );
}

#[test]
fn unscoped_recovery_uses_the_effective_absolute_registry() {
    for original in ["absolute", "relative", "unset"] {
        let world = World::new();
        fs::write(world.orbit.join("separate-registries"), "").unwrap();
        fs::write(world.orbit.join("fail-init"), "").unwrap();
        let default_root = world.fx.home().join(".orbit");
        let override_root = world
            .fx
            .elsewhere("override/config.toml")
            .parent()
            .unwrap()
            .to_path_buf();
        fs::write(override_root.join("config.toml"), "").unwrap();
        let ambient = world
            .fx
            .elsewhere("ambient/config.toml")
            .parent()
            .unwrap()
            .to_path_buf();
        let effective = if original == "absolute" {
            &override_root
        } else {
            &default_root
        };
        let mut command = world.fx.cmd(&["--json", "hub", "init", "workshop"]);
        command
            .env_remove("CONSTELLATION_ROOT")
            .current_dir(&world.work);
        match original {
            "absolute" => {
                command.env("ORBIT_ROOT", &override_root);
            }
            "relative" => {
                command.env("ORBIT_ROOT", "relative-orbit");
            }
            _ => {}
        }
        let failed = command.output_with_deadline().expect("run binary");
        assert_ne!(failed.status.code(), Some(0));
        let error: serde_json::Value = serde_json::from_slice(&failed.stderr).unwrap();
        assert_eq!(error["code"], "orbit_failed");
        let message = error["error"].as_str().unwrap();
        let action = message[message.find("orbit workspace init").unwrap()..]
            .split(" failed: ")
            .next()
            .unwrap();
        let roots = world.fx.orbit_roots(&world.orbit);
        assert!(
            !roots.is_empty()
                && roots.iter().all(|root| if original == "absolute" {
                    Path::new(root) == effective
                } else {
                    root == "unset"
                }),
            "{original}: {roots:?}"
        );
        fs::remove_file(world.orbit.join("fail-init")).unwrap();
        let target = world.path("workshop");

        // A bare retry inherits a different registry and registers there. Its
        // shell starts in the workspace with a logical `PWD`, as a user's does:
        // without one `sh` reports the physical directory (macOS temp roots
        // sit behind the `/var` -> `/private/var` link).
        let bare = world
            .fx
            .command("sh")
            .args(["-c", action])
            .env("ORBIT_ROOT", &ambient)
            .env("PWD", &target)
            .current_dir(&target)
            .output_with_deadline()
            .unwrap();
        assert!(
            bare.status.success(),
            "{}",
            String::from_utf8_lossy(&bare.stderr)
        );
        assert!(ambient.join("workspaces.tsv").exists());
        assert!(!effective.join("workspaces.tsv").exists());

        // Explicitly selecting the effective absolute path overrides that shell.
        let retry = world
            .fx
            .command("sh")
            .args(["-c", action])
            .env("ORBIT_ROOT", effective)
            .env("PWD", &target)
            .current_dir(&target)
            .output_with_deadline()
            .unwrap();
        assert!(
            retry.status.success(),
            "{}",
            String::from_utf8_lossy(&retry.stderr)
        );
        assert_eq!(
            read(&effective.join("workspaces.tsv")).trim(),
            format!("workshop\t{}", target.display())
        );
    }
}

fn a_scoped_retry_registers_the_directory_it_runs_in(inventory: &mut orbit_inventory::Inventory) {
    let world = World::new();
    let registry = world.fx.root().join("orbit");
    let registry_text = registry.to_str().unwrap().to_owned();
    fs::write(world.orbit.join("fail-init"), "").unwrap();

    // The scoped run fails in Orbit's init step.
    let failed = world
        .fx
        .cmd(&["--json", "hub", "init", "workshop"])
        .current_dir(&world.work)
        .output_with_deadline()
        .expect("run binary");
    assert_ne!(failed.status.code(), Some(0));
    let error: serde_json::Value = serde_json::from_slice(&failed.stderr).expect("a JSON error");
    assert_eq!(error["code"], "orbit_failed");
    // The action keeps the registry but names no directory.
    let action = failed_orbit_action(error["error"].as_str().unwrap());
    assert!(action.starts_with("orbit --root "), "{action}");
    assert!(
        action.contains("workspace init --name workshop --base-branch "),
        "{action}"
    );
    let target = world.path("workshop");
    assert!(
        target.is_dir(),
        "the failed init leaves {}",
        target.display()
    );

    // The stand-in records the directory it runs in.
    fs::remove_file(world.orbit.join("fail-init")).unwrap();
    let roots = || world.fx.orbit_roots(&world.orbit);
    let registered = || {
        let tsv = fs::read_to_string(world.orbit.join("workspaces.tsv")).unwrap();
        let last = tsv.lines().last().unwrap().to_owned();
        let mut parts = last.splitn(2, '\t');
        (
            parts.next().unwrap().to_owned(),
            parts.next().unwrap().to_owned(),
        )
    };

    // A retry from outside the target workspace reaches the right registry
    // (`--root` kept) but registers the invocation directory instead.
    let outside = world
        .fx
        .command("sh")
        .args(["-c", action])
        .current_dir(&world.work)
        .output_with_deadline()
        .expect("run the scoped remedy");
    assert!(
        outside.status.success(),
        "{}",
        String::from_utf8_lossy(&outside.stderr)
    );
    assert_eq!(
        roots().last().map(String::as_str),
        Some(registry_text.as_str()),
        "{:?}",
        roots()
    );
    inventory.record(
        "Failed workspace init action",
        "Runnable command",
        &orbit_inventory::normalize_path(action, &registry, "<orbit-root>"),
    );
    let (name, root) = registered();
    assert_eq!(name, "workshop");
    // The shell reports the physical directory; compare physical paths (macOS
    // temp dirs sit behind the `/var` -> `/private/var` link).
    let real_work = world.work.canonicalize().unwrap();
    assert_eq!(
        root.trim_end_matches('/'),
        real_work.to_str().unwrap().trim_end_matches('/'),
        "the outside retry registers its invocation directory"
    );

    // With only the outside registration, a Constellation rerun surfaces
    // the name collision instead of binding the target.
    let collision = world.run(&["--json", "hub", "init", "workshop"]);
    assert_ne!(collision.status.code(), Some(0));
    let collision: serde_json::Value =
        serde_json::from_slice(&collision.stderr).expect("a JSON error");
    assert_eq!(collision["code"], "orbit_name_taken");

    // Reset the registry so the target case starts from independent state.
    fs::remove_file(world.orbit.join("workspaces.tsv")).unwrap();

    // The same command from the target workspace's directory registers it.
    let inside = world
        .fx
        .command("sh")
        .args(["-c", action])
        .current_dir(&target)
        .output_with_deadline()
        .expect("run the scoped remedy");
    assert!(
        inside.status.success(),
        "{}",
        String::from_utf8_lossy(&inside.stderr)
    );
    let (name, root) = registered();
    assert_eq!(name, "workshop");
    let real_target = target.canonicalize().unwrap();
    assert_eq!(
        root.trim_end_matches('/'),
        real_target.to_str().unwrap().trim_end_matches('/'),
        "the inside retry registers the target workspace"
    );

    // Re-running Constellation with only the target registration binds it.
    let done = world.ok(&["hub", "init", "workshop"]);
    assert_eq!(done["state"], "ready");

    // A later discovery failure still points back at Constellation, not at
    // the bare listing.
    fs::write(world.orbit.join("fail-list"), "").unwrap();
    let blocked = world.run(&["--json", "hub", "init", "workshop"]);
    assert_ne!(blocked.status.code(), Some(0));
    let blocked: serde_json::Value = serde_json::from_slice(&blocked.stderr).expect("a JSON error");
    assert_eq!(blocked["code"], "orbit_failed");
    let blocked = blocked["error"].as_str().unwrap();
    let label = failed_orbit_action(blocked);
    inventory.record("Failed workspace discovery", "Diagnostic label", label);
    let retry = blocked
        .split('`')
        .nth(1)
        .unwrap_or_else(|| panic!("no retry command in {blocked}"));
    assert!(retry.contains("hub init workshop"), "{retry}");
}

/// An unscoped retry retains its external Orbit registry without adding a scope.
#[test]
fn a_copied_unscoped_retry_reapplies_only_orbit_root() {
    let world = World::new();
    fs::write(world.orbit.join("separate-registries"), "").unwrap();
    fs::write(world.orbit.join("fail-init"), "").unwrap();
    let config = world.fx.elsewhere("external-orbit/config.toml");
    fs::write(&config, "").unwrap();
    let registry = config.parent().unwrap();
    let failed = world
        .fx
        .cmd(&["--json", "hub", "init", "workshop"])
        .env_remove("CONSTELLATION_ROOT")
        .env("ORBIT_ROOT", registry)
        .current_dir(&world.work)
        .output_with_deadline()
        .unwrap();
    let error: serde_json::Value = serde_json::from_slice(&failed.stderr).unwrap();
    assert_eq!(error["code"], "orbit_failed");
    let message = error["error"].as_str().unwrap();
    let retry = message.rsplit('`').nth(1).unwrap();
    assert!(
        retry.starts_with("constellation hub init workshop"),
        "{retry}"
    );
    assert!(!retry.contains("--root"), "{retry}");
    fs::remove_file(world.orbit.join("fail-init")).unwrap();
    let command = retry.replacen("constellation", &format!("{} --json", support::BIN), 1);
    let run = |scoped: bool| {
        let mut shell = world.fx.command("sh");
        shell
            .args(["-c", &command])
            .env("ORBIT_ROOT", registry)
            .current_dir(&world.work);
        if scoped {
            shell.env("CONSTELLATION_ROOT", world.fx.home().join(".constellation"));
        } else {
            shell.env_remove("CONSTELLATION_ROOT");
        }
        shell.output_with_deadline().unwrap()
    };
    let refused = run(true);
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("plugin_orbit_outside_scope"));
    let done = run(false);
    assert!(
        done.status.success(),
        "{}",
        String::from_utf8_lossy(&done.stderr)
    );
    let tsv = fs::read_to_string(registry.join("workspaces.tsv")).unwrap();
    assert!(tsv.starts_with("workshop\t"), "{tsv}");
}

/// The printed Constellation retry of a failed scoped setup, which carries
/// no `CONSTELLATION_ROOT` or `ORBIT_ROOT`: a copied command has to bring
/// both selectors itself (`recovery.md`, `orbit_failed`).
#[test]
fn a_copied_scoped_retry_reapplies_both_selectors() {
    let world = World::new();
    fs::write(world.orbit.join("separate-registries"), "").unwrap();
    fs::write(world.orbit.join("fail-init"), "").unwrap();
    let home = world.fx.root();
    let custom = home.join("custom-orbit");
    fs::create_dir_all(&custom).unwrap();
    fs::write(custom.join("config.toml"), "").unwrap();
    support::make_private(&custom);
    let scoped_list = || {
        let out = world
            .fx
            .cmd(&["--json", "hub", "list"])
            .current_dir(&world.work)
            .output_with_deadline()
            .expect("run binary");
        String::from_utf8_lossy(&out.stdout).into_owned()
    };

    // The original run is scoped by `CONSTELLATION_ROOT` and an absolute
    // `ORBIT_ROOT` inside it, both set for this invocation only.
    let failed = world
        .fx
        .cmd(&["--json", "hub", "init", "workshop"])
        .env("ORBIT_ROOT", &custom)
        .current_dir(&world.work)
        .output_with_deadline()
        .expect("run binary");
    assert_ne!(failed.status.code(), Some(0));
    let error: serde_json::Value = serde_json::from_slice(&failed.stderr).expect("a JSON error");
    assert_eq!(error["code"], "orbit_failed");
    let message = error["error"].as_str().unwrap().to_owned();
    let retry = message
        .rsplit('`')
        .nth(1)
        .unwrap_or_else(|| panic!("no retry command in {message}"))
        .to_owned();
    assert!(
        retry.starts_with("constellation hub init workshop"),
        "{retry}"
    );
    // The home is retained; the separate Orbit selector must still be supplied.
    assert!(
        retry.contains(&format!("--root {}", home.display())),
        "{retry}"
    );
    assert!(!retry.contains("ROOT="), "{retry}");
    let run_retry = |prefix: &str, scoped: bool| {
        let command = format!(
            "{prefix}{}",
            retry.replacen("constellation", support::BIN, 1)
        );
        let mut shell = world.fx.command("sh");
        shell.args(["-c", &command]).current_dir(&world.work);
        if !scoped {
            // A shell that did not inherit the invocation's assignments.
            shell
                .env_remove("CONSTELLATION_ROOT")
                .env_remove("ORBIT_ROOT");
        }
        shell.output_with_deadline().expect("run the retry")
    };
    fs::remove_file(world.orbit.join("fail-init")).unwrap();

    // Reapply the separate Orbit selector in a shell without the original environment.
    let prefix = format!("ORBIT_ROOT='{}' ", custom.display());
    let done = run_retry(&prefix, false);
    assert!(
        done.status.success(),
        "{}",
        String::from_utf8_lossy(&done.stderr)
    );
    let tsv = fs::read_to_string(custom.join("workspaces.tsv")).unwrap();
    assert!(tsv.starts_with("workshop\t"), "{tsv}");
    assert!(scoped_list().contains("\"ready\""), "{}", scoped_list());
}

fn scoped_name_taken_remedy_names_the_selected_registry(
    inventory: &mut orbit_inventory::Inventory,
) {
    let world = World::new();
    fs::write(world.orbit.join("workspaces.tsv"), "workshop\t/elsewhere\n").unwrap();
    let out = world.run(&["--json", "hub", "init", "workshop"]);
    assert_ne!(out.status.code(), Some(0));
    let (code, remedy) = named_remedy(&out.stderr);
    assert_eq!(code, "orbit_name_taken");
    let registry = world.fx.root().join("orbit");
    assert_eq!(
        remedy,
        format!(
            "orbit --root {} workspace init --name <other>",
            registry.display()
        )
    );
    inventory.record(
        "Workspace name collision remedy",
        "Runnable command",
        &orbit_inventory::normalize_path(&remedy, &registry, "<orbit-root>"),
    );
}

fn missing_post_init_registration_is_a_diagnostic_label(
    inventory: &mut orbit_inventory::Inventory,
) {
    let world = World::new();
    fs::write(world.orbit.join("init-without-registration"), "").unwrap();
    let out = world.run(&["--json", "hub", "init", "workshop"]);
    assert!(!out.status.success());
    let error: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(error["code"], "orbit_failed");
    let error = error["error"].as_str().unwrap();
    assert!(error.contains("it succeeded, but Orbit lists no workspace"));
    let label = failed_orbit_action(error);
    inventory.record("Failed post-init lookup", "Diagnostic label", label);
}

#[test]
fn missing_hub_manifest_recovers_registered_members_for_setup_and_update() {
    for update in [false, true] {
        let world = World::new();
        world.ok(&["hub", "init", "workshop", "--without-orbit"]);
        let first = world.ok(&[
            "node",
            "init",
            "alpha",
            "--hub",
            "workshop",
            "--without-orbit",
        ]);
        let second = world.ok(&[
            "node",
            "init",
            "beta",
            "--hub",
            "workshop",
            "--dependency",
            "alpha",
            "--without-orbit",
        ]);
        let path = world.path("workshop/constellation.toml");
        fs::remove_file(&path).unwrap();
        if update {
            world.ok(&["node", "update", "beta", "--description", "Changed"]);
        } else {
            world.ok(&[
                "node",
                "init",
                "gamma",
                "--hub",
                "workshop",
                "--without-orbit",
            ]);
        }
        let manifest = read(&path);
        assert!(
            manifest.contains(first["id"].as_str().unwrap()),
            "{manifest}"
        );
        assert!(
            manifest.contains(second["id"].as_str().unwrap()),
            "{manifest}"
        );
        assert!(manifest.contains("depends_on = [{ id = "), "{manifest}");
        assert!(
            manifest.contains("path = \"codebases/alpha\""),
            "{manifest}"
        );
    }
}

#[test]
fn conflicting_hub_manifest_refuses_setup_and_update_without_writes() {
    let world = World::new();
    let hub = world.ok(&["hub", "init", "workshop", "--without-orbit"]);
    world.ok(&[
        "node",
        "init",
        "alpha",
        "--hub",
        "workshop",
        "--without-orbit",
    ]);
    let other = world.ok(&["hub", "init", "other", "--without-orbit"]);
    let path = world.path("workshop/constellation.toml");
    let conflicting = read(&world.path("other/constellation.toml"));
    fs::write(&path, &conflicting).unwrap();
    let before = tree(&world.path("workshop"));
    for args in [
        vec![
            "node",
            "init",
            "gamma",
            "--hub",
            "workshop",
            "--without-orbit",
        ],
        vec!["node", "update", "alpha", "--description", "Changed"],
    ] {
        let mut json_args = vec!["--json"];
        json_args.extend(args);
        let output = world.run(&json_args);
        assert!(!output.status.success());
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(error.contains(hub["id"].as_str().unwrap()), "{error}");
        assert!(error.contains(other["id"].as_str().unwrap()), "{error}");
        assert_eq!(tree(&world.path("workshop")), before);
    }
}

/// What the registry lists for Hubs and nodes.
fn registry(world: &World) -> [serde_json::Value; 2] {
    [world.ok(&["hub", "list"]), world.ok(&["node", "list"])]
}

/// Every record of the audit log, one JSON object per line.
fn audit_records(world: &World) -> Vec<serde_json::Value> {
    read(&world.fx.root().join("audit.jsonl"))
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn hub_init_rerun_declines_a_foreign_or_malformed_manifest_without_workspace_writes() {
    let world = World::new();
    let hub = world.ok(&["hub", "init", "workshop", "--without-orbit"]);
    world.ok(&[
        "node",
        "init",
        "alpha",
        "--hub",
        "workshop",
        "--without-orbit",
    ]);
    let other = world.ok(&["hub", "init", "other", "--without-orbit"]);
    let path = world.path("workshop/constellation.toml");
    let foreign = read(&world.path("other/constellation.toml"));
    for (held, code) in [
        (foreign.as_str(), "id_conflict"),
        ("this is [not a manifest", "manifest_invalid"),
    ] {
        fs::write(&path, held).unwrap();
        let tree_before = tree(&world.path("workshop"));
        let registry_before = registry(&world);
        let audit_before = audit_records(&world).len();
        let out = world.run(&["--json", "hub", "init", "workshop", "--without-orbit"]);
        assert!(!out.status.success());
        let error: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
        assert_eq!(error["code"], code, "{error}");
        if code == "id_conflict" {
            let text = error.to_string();
            assert!(text.contains(hub["id"].as_str().unwrap()), "{text}");
            assert!(text.contains(other["id"].as_str().unwrap()), "{text}");
        }
        assert_eq!(read(&path), held, "the manifest was rewritten");
        assert_eq!(tree(&world.path("workshop")), tree_before);
        assert_eq!(registry(&world), registry_before);
        // A non-dry-run `init` is audited even when it refuses: the start
        // is appended before the check, and the outcome names the code.
        let appended = audit_records(&world).split_off(audit_before);
        let [start, outcome] = appended.as_slice() else {
            panic!("expected a start and an outcome, got {appended:?}");
        };
        assert_eq!(start["phase"], "started", "{start}");
        assert_eq!(start["command"], "hub init", "{start}");
        assert_eq!(outcome["phase"], "outcome", "{outcome}");
        assert_eq!(outcome["id"], start["id"], "{outcome}");
        assert_eq!(outcome["status"], "failure", "{outcome}");
        assert_eq!(outcome["error_code"], code, "{outcome}");
    }
}

#[test]
fn hub_init_rerun_refuses_a_malformed_id_until_the_original_is_restored() {
    let world = World::new();
    let hub = world.ok(&["hub", "init", "workshop", "--without-orbit"]);
    let id = hub["id"].as_str().unwrap().to_owned();
    let path = world.path("workshop/constellation.toml");
    let original = read(&path);
    let malformed = original.replace(&format!("id = \"{id}\""), "id = \"bad\"");
    assert_ne!(malformed, original, "the id line was not found");
    fs::write(&path, &malformed).unwrap();
    let tree_before = tree(&world.path("workshop"));
    let registry_before = registry(&world);

    let out = world.run(&["--json", "hub", "init", "workshop", "--without-orbit"]);
    assert!(!out.status.success());
    let error: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(error["code"], "manifest_invalid", "{error}");
    assert_eq!(read(&path), malformed, "the manifest was rewritten");
    assert_eq!(tree(&world.path("workshop")), tree_before);
    assert_eq!(registry(&world), registry_before);

    // Only the id changes back; the rest of the otherwise valid file is kept.
    let restored = malformed.replace("id = \"bad\"", &format!("id = \"{id}\""));
    fs::write(&path, &restored).unwrap();
    assert_eq!(read(&path), original);
    let retried = world.ok(&["hub", "init", "workshop", "--without-orbit"]);
    assert_eq!(retried["id"].as_str(), Some(id.as_str()));
}

#[test]
fn hub_init_rerun_recovers_a_malformed_member_id_from_the_same_registry() {
    let world = World::new();
    let root_path = world.fx.root();
    let root = root_path.to_str().unwrap();
    let hub = world.ok(&["--root", root, "hub", "init", "workshop", "--without-orbit"]);
    let member = world.ok(&[
        "--root",
        root,
        "node",
        "init",
        "alpha",
        "--hub",
        "workshop",
        "--without-orbit",
    ]);
    let path = world.path("workshop/constellation.toml");
    let original = read(&path);
    let member_id = member["id"].as_str().unwrap();
    let hub_id = hub["id"].as_str().unwrap();
    assert_ne!(member_id, hub_id);
    let malformed = original.replacen(&format!("id = \"{member_id}\""), "id = \"bad\"", 1);
    assert_ne!(malformed, original, "the member ID line was not found");
    fs::write(&path, &malformed).unwrap();

    let out = world.run(&[
        "--json",
        "--root",
        root,
        "hub",
        "init",
        "workshop",
        "--without-orbit",
    ]);
    assert!(!out.status.success());
    let error: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(error["code"], "manifest_invalid", "{error}");

    let rows = world.ok(&["--root", root, "node", "list"]);
    let listed = rows["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == "alpha")
        .expect("the member is listed in this registry");
    assert_eq!(listed["id"], member["id"]);
    let listed_id = listed["id"].as_str().unwrap();
    let restored = malformed.replacen("id = \"bad\"", &format!("id = \"{listed_id}\""), 1);
    assert_eq!(restored, original, "only the member entry ID is restored");
    assert!(restored.contains(&format!("[workspace]\nid = \"{hub_id}\"")));
    fs::write(&path, restored).unwrap();

    let retried = world.ok(&["--root", root, "hub", "init", "workshop", "--without-orbit"]);
    assert_eq!(retried["id"], hub["id"]);
}

#[test]
fn hub_init_rerun_restores_a_missing_manifest_with_its_members_and_index() {
    let world = World::new();
    let hub_dir = template_dir(&world);
    world.ok(&["template", "add", "studio", hub_dir.to_str().unwrap()]);
    let node_dir = world.path("templates/node");
    fs::create_dir_all(&node_dir).unwrap();
    fs::write(
        node_dir.join("constellation-template.toml"),
        "schema = 1\nkind = \"node\"\nsummary = \"Studio node\"\nsubstitute = []\nnext = []\n",
    )
    .unwrap();
    fs::write(node_dir.join("README.md"), "node\n").unwrap();
    world.ok(&["template", "add", "studio-node", node_dir.to_str().unwrap()]);
    let legacy_node_dir = world.path("templates/legacy-node");
    fs::create_dir_all(&legacy_node_dir).unwrap();
    fs::write(
        legacy_node_dir.join("constellation-template.toml"),
        "schema = 1\nkind = \"node\"\nsummary = \"Legacy node\"\nsubstitute = []\nnext = []\n",
    )
    .unwrap();
    fs::write(legacy_node_dir.join("README.md"), "legacy node\n").unwrap();
    world.ok(&[
        "template",
        "add",
        "legacy-node",
        legacy_node_dir.to_str().unwrap(),
    ]);
    world.ok(&[
        "hub",
        "init",
        "gallery",
        "--template",
        "studio",
        "--without-orbit",
    ]);
    let first = world.ok(&[
        "node",
        "init",
        "alpha",
        "--hub",
        "gallery",
        "--template",
        "studio-node",
        "--without-orbit",
    ]);
    let second = world.ok(&[
        "node",
        "init",
        "beta",
        "--hub",
        "gallery",
        "--template",
        "legacy-node",
        "--dependency",
        "alpha",
        "--without-orbit",
    ]);
    let path = world.path("gallery/constellation.toml");
    let index = world.path("gallery/INDEX.md");
    let manifest_before = read(&path);
    let index_before = read(&index);
    assert!(manifest_before.contains("name = \"studio\""));
    assert!(manifest_before.contains("name = \"studio-node\""));
    assert!(manifest_before.contains("name = \"legacy-node\""));
    assert!(index_before.contains("alpha") && index_before.contains("beta"));

    world.ok(&["template", "remove", "legacy-node", "--confirm"]);
    let registry_after_template_removal = registry(&world);

    // The manifest is gone and the generated index block is empty.
    fs::remove_file(&path).unwrap();
    let begin = index_before
        .find("<!-- constellation:nodes:begin -->")
        .unwrap();
    let end = index_before
        .find("<!-- constellation:nodes:end -->")
        .unwrap();
    let stale = format!(
        "{}<!-- constellation:nodes:begin -->\n{}",
        &index_before[..begin],
        &index_before[end..]
    );
    fs::write(&index, &stale).unwrap();

    world.ok(&["hub", "init", "gallery", "--without-orbit"]);

    let manifest = read(&path);
    assert!(
        manifest.contains(&format!(
            "id = \"{}\"\nname = \"alpha\"",
            first["id"].as_str().unwrap()
        )),
        "{manifest}"
    );
    assert!(
        manifest.contains(&format!(
            "id = \"{}\"\nname = \"beta\"",
            second["id"].as_str().unwrap()
        )),
        "{manifest}"
    );
    assert!(
        manifest.contains(&format!(
            "depends_on = [{{ id = \"{}\", name = \"alpha\" }}]",
            first["id"].as_str().unwrap()
        )),
        "{manifest}"
    );
    assert!(manifest.contains("name = \"studio\""), "{manifest}");
    assert!(manifest.contains("name = \"studio-node\""), "{manifest}");
    assert!(
        !manifest.contains("name = \"legacy-node\""),
        "removed template registration was restored: {manifest}"
    );
    assert_eq!(read(&index), index_before, "the index is not regenerated");
    assert_eq!(registry(&world), registry_after_template_removal);
    let settled = tree(&world.path("gallery"));
    world.ok(&["hub", "init", "gallery", "--without-orbit"]);
    assert_eq!(tree(&world.path("gallery")), settled);
}

#[test]
fn missing_hub_manifest_uses_refreshed_own_template_but_keeps_origin_pin() {
    let world = World::new();
    let dir = template_dir(&world);
    let source = dir.to_str().unwrap();
    let original = world.ok(&["template", "add", "studio", source]);
    world.ok(&[
        "hub",
        "init",
        "gallery",
        "--template",
        "studio",
        "--without-orbit",
    ]);
    fs::write(dir.join("new-file.txt"), "from refreshed snapshot\n").unwrap();
    let refreshed = world.ok(&["template", "add", "studio", source, "--refresh"]);
    assert_ne!(original["digest"], refreshed["digest"]);
    let path = world.path("gallery/constellation.toml");
    fs::remove_file(&path).unwrap();

    world.ok(&["hub", "init", "gallery", "--without-orbit"]);
    let manifest = read(&path);
    let origin = manifest
        .split("[origin]")
        .nth(1)
        .unwrap()
        .split("\n[")
        .next()
        .unwrap();
    let entry = manifest
        .split("[[template]]")
        .nth(1)
        .unwrap()
        .split("\n[")
        .next()
        .unwrap();
    assert!(
        origin.contains(&format!(
            "digest = \"{}\"",
            original["digest"].as_str().unwrap()
        )),
        "{manifest}"
    );
    assert!(entry.contains("name = \"studio\""), "{manifest}");
    assert!(
        entry.contains(&format!(
            "digest = \"{}\"",
            refreshed["digest"].as_str().unwrap()
        )),
        "{manifest}"
    );
    assert_eq!(
        read(&world.path("gallery/new-file.txt")),
        "from refreshed snapshot\n"
    );
}

#[test]
fn missing_hub_manifest_with_removed_own_template_is_not_written() {
    let world = World::new();
    let dir = template_dir(&world);
    world.ok(&["template", "add", "studio", dir.to_str().unwrap()]);
    world.ok(&[
        "hub",
        "init",
        "gallery",
        "--template",
        "studio",
        "--without-orbit",
    ]);
    world.ok(&["template", "remove", "studio", "--confirm"]);
    let path = world.path("gallery/constellation.toml");
    fs::remove_file(&path).unwrap();
    let before = tree(&world.path("gallery"));
    assert_eq!(
        world.fails(&["hub", "init", "gallery", "--without-orbit"]),
        "template_unknown"
    );
    assert!(!path.exists());
    assert_eq!(tree(&world.path("gallery")), before);
}

#[test]
fn scoped_update_validates_the_pending_orbit_registry() {
    use std::os::unix::fs::symlink;

    for node in [false, true] {
        for case in ["default", "override", "outside", "linked", "ancestor"] {
            let world = World::new();
            use constellation_store::contract::{StepState, Tool, WorkspaceTool};
            let hub = world.ok(&["hub", "init", "workshop"]);
            let created = if node {
                world.ok(&["node", "init", "child", "--hub", "workshop"])
            } else {
                hub
            };
            let scope = world.fx.root();
            // Current setup omits Orbit from listed tools. Exercise a stored
            // pending row, which update still reads when building its advice.
            let id = created["id"].as_str().unwrap().parse().unwrap();
            constellation_store::Store::open(&scope)
                .write(|tx| {
                    tx.workspaces().put_tool(
                        &id,
                        WorkspaceTool {
                            tool: Tool::Orbit,
                            state: StepState::Pending,
                        },
                    )
                })
                .unwrap();
            let registry = match case {
                "default" => scope.join("orbit"),
                "override" => scope.join("custom registry"),
                "outside" => world.fx.elsewhere("other/registry"),
                "linked" => {
                    let path = scope.join("linked");
                    symlink(scope.join("orbit"), &path).unwrap();
                    path
                }
                "ancestor" => {
                    let path = scope.join("escape");
                    let outside = world.fx.elsewhere("other/registry");
                    symlink(outside.parent().unwrap(), &path).unwrap();
                    path.join("registry")
                }
                _ => unreachable!(),
            };
            let args = if node {
                [
                    "--json",
                    "node",
                    "update",
                    "child",
                    "--description",
                    "Changed",
                ]
            } else {
                [
                    "--json",
                    "hub",
                    "update",
                    "workshop",
                    "--description",
                    "Changed",
                ]
            };
            let mut command = world.fx.cmd(&args);
            if case != "default" {
                command.env("ORBIT_ROOT", &registry);
            }
            let output = command
                .current_dir(&world.work)
                .output_with_deadline()
                .unwrap();
            if matches!(case, "default" | "override") {
                assert!(
                    output.status.success(),
                    "{}",
                    String::from_utf8_lossy(&output.stderr)
                );
                let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
                let quoted = if case == "override" {
                    format!("'{}'", registry.display())
                } else {
                    registry.display().to_string()
                };
                let expected = format!("&& orbit --root {quoted} workspace init --mcp");
                assert!(
                    next_commands(&report)
                        .iter()
                        .any(|command| command.ends_with(&expected)),
                    "{report}"
                );
            } else {
                assert!(
                    !output.status.success(),
                    "{}",
                    String::from_utf8_lossy(&output.stdout)
                );
                let error: serde_json::Value = serde_json::from_slice(&output.stderr).unwrap();
                let code = if case == "linked" {
                    "plugin_orbit_root_linked"
                } else {
                    "plugin_orbit_outside_scope"
                };
                assert_eq!(error["code"], code, "{error}");
                let message = if case == "linked" {
                    format!(
                        "the Orbit root {} is a link, even if it leads inside the scope {}: set ORBIT_ROOT to a real directory inside the scope, or replace the link with one",
                        registry.display(),
                        scope.display()
                    )
                } else {
                    format!(
                        "ORBIT_ROOT {} is outside the scope {}: a scoped run changes nothing outside it",
                        registry.display(),
                        scope.display()
                    )
                };
                assert_eq!(error["error"], message, "{error}");
                assert!(
                    !error.to_string().contains("workspace init --mcp"),
                    "{error}"
                );
                assert!(String::from_utf8_lossy(&output.stdout).is_empty());
            }
        }
    }
}

#[test]
fn template_subdir_physical_containment() {
    let world = World::new();
    let base = template_dir(&world);
    let outside = world.path("outside");
    fs::create_dir_all(outside.join("seed")).unwrap();
    fs::write(outside.join("seed/secret"), "outside").unwrap();
    fs::create_dir_all(base.join("safe")).unwrap();
    fs::write(base.join("safe/file"), "inside").unwrap();
    std::os::unix::fs::symlink(&outside, base.join("escape")).unwrap();
    std::os::unix::fs::symlink("safe", base.join("final-link")).unwrap();
    let source = base.to_str().unwrap();
    for subdir in ["escape/seed", "final-link", "final-link/."] {
        assert_eq!(
            world.fails(&[
                "template", "add", "bad", source, "--subdir", subdir, "--kind", "hub"
            ]),
            "template_subdir_invalid"
        );
    }
    world.ok(&[
        "template", "add", "good", source, "--subdir", "safe", "--kind", "hub",
    ]);
    fs::rename(base.join("safe"), base.join("old-safe")).unwrap();
    std::os::unix::fs::symlink(&outside, base.join("safe")).unwrap();
    for args in [&["template", "list"][..], &["template", "show", "good"][..]] {
        let value = world.ok(args);
        assert!(!value.to_string().contains("outside"));
    }
    let again = world.ok(&[
        "template", "add", "good", source, "--subdir", "safe", "--kind", "hub",
    ]);
    assert!(again["source_changed"].is_null());
}

#[test]
fn hub_template_physical_containment() {
    let world = World::new();
    world.ok(&["hub", "init", "workshop"]);
    let hub = world.path("workshop");
    let outside = world.path("outside");
    fs::create_dir_all(outside.join("seed")).unwrap();
    fs::create_dir_all(hub.join("templates/safe")).unwrap();
    fs::write(hub.join("occupied"), "ordinary file").unwrap();
    std::os::unix::fs::symlink(&outside, hub.join("escape")).unwrap();
    std::os::unix::fs::symlink(&outside, hub.join("templates/link")).unwrap();
    let path = hub.join("constellation.toml");
    let mut manifest = read(&path);
    for (name, source, subdir) in [
        ("escaped", "./escape/seed", ""),
        ("nested", "./templates", "link/seed"),
        ("final", "./escape", ""),
        ("file-parent", "./occupied/seed", ""),
        ("safe", "./templates/safe", ""),
    ] {
        manifest.push_str(&listed_template(name, source, "", subdir));
    }
    fs::write(path, manifest).unwrap();
    let shown = world.ok(&["hub", "show", "workshop"]);
    assert!(
        shown.to_string().contains("no command is suggested"),
        "{shown}"
    );
    let template_check = shown["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|check| check["check"] == "template")
        .unwrap();
    assert_eq!(template_check["ok"], false, "{shown}");
    assert!(
        template_check["detail"]
            .as_str()
            .unwrap()
            .contains("file-parent (its path is unavailable"),
        "{shown}"
    );
    for required_check in ["path", "identity", "manifest", "orbit", "template"] {
        assert!(
            shown["checks"]
                .as_array()
                .unwrap()
                .iter()
                .any(|check| check["check"] == required_check),
            "{required_check} check missing from {shown}"
        );
    }
    let value = world.ok(&["status"]);
    let commands = value["next"].to_string();
    assert!(!commands.contains("template add escaped"), "{value}");
    assert!(!commands.contains("template add nested"), "{value}");
    assert!(!commands.contains("template add final"), "{value}");
    assert!(!commands.contains("template add file-parent"), "{value}");
    assert!(commands.contains("template add safe"), "{value}");
    let workshop = value["hubs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|hub| hub["name"] == "workshop")
        .unwrap();
    for required_check in ["path", "identity", "manifest", "orbit", "template"] {
        assert!(
            workshop["checks"]
                .as_array()
                .unwrap()
                .iter()
                .any(|check| check["check"] == required_check),
            "{required_check} check missing from {value}"
        );
    }
    assert!(
        workshop["checks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|check| check["check"] == "template"
                && check["detail"]
                    .as_str()
                    .is_some_and(|detail| detail.contains("file-parent (its path is unavailable"))),
        "{value}"
    );
    assert!(
        value.to_string().contains("no command is suggested"),
        "{value}"
    );
}

#[test]
fn credential_urls_are_refused_before_template_fetch() {
    let world = World::new();
    for url in [
        "git+https://user:secret@example.com/repo",
        "git+http://user@example.com/repo",
        "git+ssh://git:secret@example.com/repo",
    ] {
        assert_eq!(
            world.fails(&["template", "add", "unsafe", url, "--kind", "node"]),
            "template_source_invalid"
        );
    }
}

/// Model an older registry without contacting a remote.
fn save_template_source(world: &World, source: &str) {
    support::execute(
        &world.fx.root(),
        &format!("UPDATE template SET source = '{source}' WHERE name = 'studio'"),
    );
}

#[test]
fn template_reports_preserve_paths_and_ssh_users_without_credentials() {
    let world = World::new();
    let dir = template_dir(&world);
    let local = dir.to_str().unwrap();
    world.ok(&["template", "add", "studio", local]);
    let ssh = "git+ssh://git@example.com/node.git";
    for (saved, expected) in [
        (None, local),
        (Some(LEGACY_GIT_REMOTE), "git+https://example.com/node.git"),
        (Some("git+ssh://git:secret@example.com/node.git"), ssh),
        (Some(ssh), ssh),
    ] {
        if let Some(source) = saved {
            save_template_source(&world, source);
        }
        for args in [&["template", "list"][..], &["template", "show", "studio"]] {
            let plain = world.run(args);
            assert!(plain.status.success());
            assert!(String::from_utf8_lossy(&plain.stdout).contains(expected));
            assert!(!String::from_utf8_lossy(&plain.stderr).contains("secret"));
            let report = world.ok(args);
            let row = match report["templates"].as_array() {
                Some(rows) => rows.iter().find(|row| row["name"] == "studio").unwrap(),
                None => &report,
            };
            assert_eq!(row["source"], expected);
            assert!(!report.to_string().contains("secret"));
            assert!(!String::from_utf8_lossy(&plain.stdout).contains("secret"));
        }
    }
}

#[test]
fn template_conflict_preserves_safe_source_and_subdirectory_in_cli_errors() {
    let world = World::new();
    let dir = template_dir(&world);
    let parent = dir.parent().unwrap().to_str().unwrap();
    world.ok(&["template", "add", "studio", parent, "--subdir", "studio"]);
    let clean = "git+https://example.com/node.git";
    for (saved, expected) in [
        (None, parent),
        (
            Some("git+ssh://git:secret@example.com/node.git"),
            "git+ssh://git@example.com/node.git",
        ),
        (Some(LEGACY_GIT_REMOTE), clean),
    ] {
        if let Some(source) = saved {
            save_template_source(&world, source);
        }
        let args = ["template", "add", "studio", clean, "--subdir", "studio"];
        let plain = world.run(&args);
        let structured = world.run(&[&["--json"][..], &args].concat());
        let error: serde_json::Value = serde_json::from_slice(&structured.stderr).unwrap();
        assert_eq!(error["code"], "template_source_differs");
        for out in [plain, structured] {
            assert!(!out.status.success());
            assert!(out.stdout.is_empty());
            let text = String::from_utf8(out.stderr).unwrap();
            assert!(!text.contains("secret"));
            assert!(text.contains(&format!("{expected} (--subdir studio)")));
        }
    }
}

#[test]
fn template_conflict_uses_the_safe_source_over_mcp() {
    let world = World::new();
    let dir = template_dir(&world);
    world.ok(&["template", "add", "studio", dir.to_str().unwrap()]);
    save_template_source(&world, LEGACY_GIT_REMOTE);
    let mut harness = template_harness(&world);
    let clean = "git+https://example.com/node.git";
    let reply = harness
        .request(&serde_json::json!({
            "jsonrpc":"2.0", "id":2, "method":"tools/call",
            "params":{"name":"template_add","arguments":{"name":"studio","source":clean}}
        }))
        .unwrap();
    harness.close().unwrap().unwrap();
    assert_eq!(reply["result"]["isError"], true);
    assert_eq!(
        reply["result"]["structuredContent"]["code"],
        "template_source_differs"
    );
    assert!(!reply.to_string().contains("secret"));
    assert!(reply.to_string().contains(clean));
}

fn template_harness(world: &World) -> cw_mcp::testing::Harness {
    let home = world.fx.home();
    let env = constellation_core::Env::from_vars([("HOME", home.as_os_str())]);
    let runtime = constellation_core::start(&env, Some(&world.fx.root())).unwrap();
    let mut harness =
        cw_mcp::testing::Harness::start(constellation::mcp_server(runtime).unwrap()).unwrap();
    harness.initialize("template-test").unwrap();
    harness
}

#[test]
fn template_reports_match_cli_over_mcp() {
    use serde_json::json;

    let world = World::new();
    let dir = template_dir(&world);
    world.ok(&["template", "add", "studio", dir.to_str().unwrap()]);
    save_template_source(&world, LEGACY_GIT_REMOTE);
    let mut harness = template_harness(&world);
    for (id, name, arguments, args) in [
        (2, "template_list", json!({}), &["template", "list"][..]),
        (
            3,
            "template_show",
            json!({"name":"studio"}),
            &["template", "show", "studio"],
        ),
    ] {
        let reply = harness
            .request(&json!({
                "jsonrpc":"2.0", "id":id, "method":"tools/call",
                "params":{"name":name, "arguments":arguments}
            }))
            .unwrap();
        assert_eq!(reply["result"]["isError"], false);
        assert!(!reply.to_string().contains("secret"));
        assert_eq!(reply["result"]["structuredContent"], world.ok(args));
    }
    harness.close().unwrap().unwrap();
}

#[test]
fn legacy_template_credentials_refuse_init_before_effects() {
    for kind in ["hub", "node"] {
        let world = World::new();
        let dir = template_dir(&world);
        if kind == "node" {
            let manifest = dir.join("constellation-template.toml");
            fs::write(
                &manifest,
                read(&manifest).replace("kind = \"hub\"", "kind = \"node\""),
            )
            .unwrap();
            world.ok(&["hub", "init", "parent", "--without-orbit"]);
        }
        world.ok(&["template", "add", "studio", dir.to_str().unwrap()]);
        support::execute(
            &world.fx.root(),
            "UPDATE template SET source = 'git+https://user:secret@example.com/repo' WHERE name = 'studio'",
        );
        let before_db = fs::read(world.fx.root().join("registry.db")).unwrap();
        let before_hub = (kind == "node").then(|| tree(&world.path("parent")));
        let args = if kind == "hub" {
            vec![
                "hub",
                "init",
                "new",
                "--template",
                "studio",
                "--without-orbit",
            ]
        } else {
            vec![
                "node",
                "init",
                "new",
                "--hub",
                "parent",
                "--template",
                "studio",
                "--without-orbit",
            ]
        };
        assert_eq!(world.fails(&args), "remote_credentials");
        let target = if kind == "hub" {
            "new"
        } else {
            "parent/codebases/new"
        };
        assert!(!world.path(target).exists());
        assert_eq!(
            fs::read(world.fx.root().join("registry.db")).unwrap(),
            before_db
        );
        if let Some(before) = before_hub {
            assert_eq!(tree(&world.path("parent")), before);
        }
        support::execute(
            &world.fx.root(),
            &format!(
                "UPDATE template SET source = '{}' WHERE name = 'studio'",
                dir.display()
            ),
        );
        world.ok(&args);
        assert!(world.path(target).join("README.md").exists());
    }
}

#[test]
fn legacy_template_credentials_refuse_check_source_before_staging_or_fetch() {
    let world = World::new();
    let dir = template_dir(&world);
    world.ok(&["template", "add", "studio", dir.to_str().unwrap()]);
    let staging = world.fx.root().join("staging");
    fs::create_dir_all(&staging).unwrap();
    if staging.join("templates").is_dir() {
        fs::remove_dir(staging.join("templates")).unwrap();
    }
    for url in [
        "git+https://user:secret@example.com/repo.git",
        "git+ssh://git:secret@example.com/repo.git",
    ] {
        support::execute(
            &world.fx.root(),
            &format!("UPDATE template SET source = '{url}' WHERE name = 'studio'"),
        );
        let out = world.run(&["--json", "template", "show", "studio", "--check-source"]);
        assert_ne!(out.status.code(), Some(0), "{url} was checked");
        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);
        let value: serde_json::Value = serde_json::from_str(&stderr).expect("a JSON error");
        assert_eq!(value["code"], "template_source_invalid", "{url}: {stderr}");
        assert!(!stdout.contains("secret"), "{url}: {stdout}");
        assert!(!stderr.contains("secret"), "{url}: {stderr}");
        assert!(!stderr.contains("user:"), "{url}: {stderr}");
        assert!(
            !staging.join("templates").exists(),
            "{url}: staging was created"
        );
    }
}

#[test]
fn discovered_origins_do_not_persist_credentials() {
    for (origin, clean) in [
        (
            "https://user:secret@example.com/hub.git",
            "https://example.com/hub.git",
        ),
        (
            "http://user:secret@example.com/hub.git",
            "http://example.com/hub.git",
        ),
        (
            "ssh://git:secret@example.com/hub.git",
            "ssh://git@example.com/hub.git",
        ),
        (
            "ssh://git@example.com/hub.git",
            "ssh://git@example.com/hub.git",
        ),
        ("git@example.com:org/hub.git", "git@example.com:org/hub.git"),
    ] {
        let world = World::new();
        let hub = world.path("hub");
        world.fx.repository(
            &hub,
            &[(
                "INDEX.md",
                "<!-- constellation:nodes:begin -->\n<!-- constellation:nodes:end -->\n",
                false,
            )],
        );
        world.fx.git(&hub, &["remote", "add", "origin", origin]);
        let report = world.ok(&["hub", "add", hub.to_str().unwrap(), "--without-orbit"]);
        assert!(!report.to_string().contains("secret"));
        let node = world.path("node");
        world.fx.repository(&node, &[]);
        world.fx.git(&node, &["remote", "add", "origin", origin]);
        world.ok(&[
            "node",
            "add",
            node.to_str().unwrap(),
            "--hub",
            "hub",
            "--without-orbit",
        ]);
        for path in [
            world.fx.root().join("registry.db"),
            hub.join("constellation.toml"),
            hub.join("INDEX.md"),
        ] {
            let bytes = fs::read(path).unwrap();
            let text = String::from_utf8_lossy(&bytes);
            assert!(!text.contains("secret"), "{text}");
            assert!(text.contains(clean), "{text}");
        }
    }
}

#[test]
fn explicit_remote_credentials_are_refused() {
    let world = World::new();
    world.ok(&["hub", "init", "hub", "--without-orbit"]);
    world.ok(&["node", "init", "node", "--hub", "hub", "--without-orbit"]);
    let repo = world.path("adopt");
    world.fx.repository(&repo, &[]);
    for remote in [
        "https://user:secret@example.com/repo",
        "http://user@example.com/repo",
        "ssh://git:secret@example.com/repo",
    ] {
        for args in [
            vec!["hub", "init", "other", "--remote", remote],
            vec!["node", "init", "other", "--hub", "hub", "--remote", remote],
            vec![
                "hub",
                "add",
                repo.to_str().unwrap(),
                "--remote",
                remote,
                "--without-orbit",
            ],
            vec![
                "node",
                "add",
                repo.to_str().unwrap(),
                "--hub",
                "hub",
                "--remote",
                remote,
                "--without-orbit",
            ],
            vec!["hub", "update", "hub", "--remote", remote],
            vec!["node", "update", "node", "--remote", remote],
        ] {
            let error = world.fails(&args);
            assert!(
                error == "remote_credentials" || (args.contains(&"add") && error == "usage_error"),
                "{args:?}: {error}"
            );
        }
    }
}

#[test]
fn manifest_credentials_are_not_copied_or_suggested() {
    for entry in [
        ghost_node("AA", "unsafe", "https://user:secret@example.com/repo"),
        listed_template("unsafe", "git+ssh://git:secret@example.com/repo", "", ""),
    ] {
        let world = World::new();
        world.ok(&["hub", "init", "hub", "--without-orbit"]);
        let path = world.path("hub/constellation.toml");
        fs::write(&path, format!("{}{entry}", read(&path))).unwrap();
        let report = world.ok(&["hub", "show", "hub"]);
        let next = report["next"].to_string();
        assert!(!next.contains("secret"), "{next}");
        assert_eq!(
            world.fails(&["node", "init", "new", "--hub", "hub", "--without-orbit"]),
            "remote_credentials"
        );
        assert!(
            !world.path("hub/INDEX.md").exists()
                || !read(&world.path("hub/INDEX.md")).contains("secret")
        );
    }
}

/// A Hub with a node whose remote, in the registry and the Hub's manifest,
/// carries credentials, as an older release stored it. `second` adds another
/// such node that no repair of the first touches.
fn legacy_world(second: bool) -> World {
    legacy_world_with(second, LEGACY_REMOTE)
}

/// [`legacy_world`] with `remote` as the credential-bearing remote.
fn legacy_world_with(second: bool, remote: &str) -> World {
    let world = World::new();
    world.ok(&["hub", "init", "hub", "--without-orbit"]);
    let mut names = vec!["node"];
    if second {
        names.push("other");
    }
    for name in &names {
        world.ok(&["node", "init", name, "--hub", "hub", "--without-orbit"]);
    }
    for name in names {
        support::execute(
            &world.fx.root(),
            &format!("UPDATE workspace SET remote = '{remote}' WHERE name = '{name}'"),
        );
        let path = world.path("hub/constellation.toml");
        let text = read(&path);
        let marker = format!("name = \"{name}\"\n");
        let at = text.find(&marker).unwrap() + marker.len();
        let line_end = at + text[at..].find('\n').unwrap() + 1;
        let mut edited = text.clone();
        edited.insert_str(line_end, &format!("remote = {remote:?}\n"));
        fs::write(&path, edited).unwrap();
    }
    world
}

/// The registry's remote for the node `name`.
fn registry_remote(world: &World, name: &str) -> String {
    let shown = world.ok(&["node", "show", name]);
    shown["remote"].as_str().unwrap_or_default().to_owned()
}

#[test]
fn node_update_replaces_the_only_legacy_credential_remote() {
    for missing_manifest in [false, true] {
        let world = legacy_world(false);
        if missing_manifest {
            fs::remove_file(world.path("hub/constellation.toml")).unwrap();
        }
        let report = world.ok(&[
            "node",
            "update",
            "node",
            "--remote",
            "https://example.com/node.git",
        ]);
        assert!(!report.to_string().contains("secret"), "{report}");
        assert!(
            !report.to_string().contains("user"),
            "the userinfo is redacted: {report}"
        );
        let manifest = read(&world.path("hub/constellation.toml"));
        assert!(!manifest.contains("secret"), "{manifest}");
        assert!(
            manifest.contains("https://example.com/node.git"),
            "{manifest}"
        );
        assert!(!read(&world.path("hub/INDEX.md")).contains("secret"));
        assert_eq!(
            registry_remote(&world, "node"),
            "https://example.com/node.git"
        );
    }
}

#[test]
fn node_update_refuses_credentials_in_its_own_manifest_before_moving() {
    let world = World::new();
    world.ok(&["hub", "init", "parent", "--without-orbit"]);
    world.ok(&["node", "init", "node", "--hub", "parent", "--without-orbit"]);

    let node = world.path("parent/codebases/node");
    let own_manifest = node.join("constellation.toml");
    let manifest = format!(
        "{}{}",
        read(&own_manifest),
        listed_template("unsafe", LEGACY_GIT_REMOTE, "", "")
    );
    fs::write(&own_manifest, manifest).unwrap();

    let destination = world.path("moved-node");
    fs::create_dir_all(&destination).unwrap();
    let before_node = tree(&node);
    let before_destination = tree(&destination);
    let before_parent = tree(&world.path("parent"));
    let before_registry = support::state_of(&world.fx.root())
        .into_iter()
        .filter(|(name, _, _)| name.starts_with("registry.db"))
        .collect::<Vec<_>>();

    assert_eq!(
        world.fails(&[
            "node",
            "update",
            "node",
            "--path",
            destination.to_str().unwrap(),
            "--description",
            "Changed",
        ]),
        "remote_credentials"
    );
    assert_eq!(tree(&node), before_node, "the old node stays intact");
    assert_eq!(
        tree(&destination),
        before_destination,
        "the destination stays empty"
    );
    assert_eq!(
        tree(&world.path("parent")),
        before_parent,
        "the parent manifest stays intact"
    );
    assert_eq!(
        support::state_of(&world.fx.root())
            .into_iter()
            .filter(|(name, _, _)| name.starts_with("registry.db"))
            .collect::<Vec<_>>(),
        before_registry,
        "the registry stays intact"
    );
}

#[test]
fn node_update_path_only_creates_identity_and_dry_run_is_read_only() {
    let world = World::new();
    world.ok(&["hub", "init", "parent", "--without-orbit"]);
    let node = world.ok(&["node", "init", "node", "--hub", "parent", "--without-orbit"]);
    let destination = world.path("parent/codebases/moved-node");
    fs::create_dir_all(&destination).unwrap();
    let before_files = tree(&world.path("parent"));
    let before_registry = support::state_of(&world.fx.root())
        .into_iter()
        .filter(|(name, _, _)| name.starts_with("registry.db"))
        .collect::<Vec<_>>();
    let path = destination.to_str().unwrap();
    let dry = world.ok(&["node", "update", "node", "--path", path, "--dry-run"]);
    // The CLI resolves aliases such as /var on macOS. Only the directory
    // exists during the dry run, so resolve it before appending the filename.
    let manifest_path = destination
        .canonicalize()
        .unwrap()
        .join("constellation.toml");
    assert!(
        dry["files"].as_array().unwrap().iter().any(|file| {
            file["path"] == manifest_path.to_str().unwrap() && file["change"] == "would create"
        }),
        "{dry}"
    );
    assert_eq!(tree(&world.path("parent")), before_files);
    assert_eq!(
        support::state_of(&world.fx.root())
            .into_iter()
            .filter(|(name, _, _)| name.starts_with("registry.db"))
            .collect::<Vec<_>>(),
        before_registry
    );

    world.ok(&["node", "update", "node", "--path", path]);
    assert!(read(&manifest_path).contains(node["id"].as_str().unwrap()));
    assert!(
        read(&world.path("parent/constellation.toml")).contains("path = \"codebases/moved-node\"")
    );
    let shown = world.ok(&["node", "show", "node"]);
    let identity = shown["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|check| check["check"] == "identity")
        .unwrap();
    assert_eq!(identity["ok"], true, "{shown}");
}

#[test]
fn hub_as_node_update_path_only_creates_manifest_and_dry_run_is_read_only() {
    let world = World::new();
    world.ok(&["hub", "init", "parent", "--without-orbit"]);
    let child = world.ok(&[
        "hub",
        "init",
        "child",
        "--division",
        "platform",
        "--without-orbit",
    ]);
    let leaf = world.ok(&["node", "init", "leaf", "--hub", "child", "--without-orbit"]);
    let child_path = world.path("child");
    world.ok(&[
        "node",
        "add",
        child_path.to_str().unwrap(),
        "--hub",
        "parent",
        "--without-orbit",
    ]);

    for (verb, dest_rel) in [
        ("node", "parent/codebases/moved-child"),
        ("hub", "parent/codebases/moved-child-again"),
    ] {
        let destination = world.path(dest_rel);
        fs::create_dir_all(&destination).unwrap();
        let before_files = tree(&world.path("parent"));
        let before_registry = support::state_of(&world.fx.root())
            .into_iter()
            .filter(|(name, _, _)| name.starts_with("registry.db"))
            .collect::<Vec<_>>();
        let path = destination.to_str().unwrap();
        let dry = world.ok(&[verb, "update", "child", "--path", path, "--dry-run"]);
        let manifest_path = destination
            .canonicalize()
            .unwrap()
            .join("constellation.toml");
        assert!(
            dry["files"].as_array().unwrap().iter().any(|file| {
                file["path"] == manifest_path.to_str().unwrap() && file["change"] == "would create"
            }),
            "{verb} dry run missing would create: {dry}"
        );
        assert_eq!(tree(&world.path("parent")), before_files);
        assert_eq!(
            support::state_of(&world.fx.root())
                .into_iter()
                .filter(|(name, _, _)| name.starts_with("registry.db"))
                .collect::<Vec<_>>(),
            before_registry
        );

        world.ok(&[verb, "update", "child", "--path", path]);
        let written = read(&manifest_path);
        assert!(written.contains(child["id"].as_str().unwrap()), "{written}");
        assert!(written.contains("division = \"platform\""), "{written}");
        assert!(written.contains(leaf["id"].as_str().unwrap()), "{written}");
        assert!(written.contains("name = \"leaf\""), "{written}");
        let relative = dest_rel.strip_prefix("parent/").unwrap();
        assert!(
            read(&world.path("parent/constellation.toml"))
                .contains(&format!("path = \"{relative}\"")),
            "{}",
            read(&world.path("parent/constellation.toml"))
        );
        let shown = world.ok(&["node", "show", "child"]);
        let identity = shown["checks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|check| check["check"] == "identity")
            .unwrap();
        assert_eq!(identity["ok"], true, "{shown}");
        let manifest_check = shown["checks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|check| check["check"] == "manifest")
            .unwrap();
        assert_eq!(manifest_check["ok"], true, "{shown}");
    }
}

#[test]
fn hub_as_node_update_branch_only_with_missing_checkout_updates_parent_and_registry() {
    let world = World::new();
    world.ok(&["hub", "init", "parent", "--without-orbit"]);
    world.ok(&["hub", "init", "child", "--without-orbit"]);
    let checkout = world.path("child");
    world.ok(&[
        "node",
        "add",
        checkout.to_str().unwrap(),
        "--hub",
        "parent",
        "--without-orbit",
    ]);
    let parent_dir = world.path("parent").canonicalize().unwrap();
    let parent_manifest = parent_dir.join("constellation.toml");
    let own_manifest = checkout.canonicalize().unwrap().join("constellation.toml");
    fs::remove_dir_all(&checkout).unwrap();

    let dry = world.ok(&[
        "node",
        "update",
        "child",
        "--branch",
        "release",
        "--dry-run",
    ]);
    let dry_files = dry["files"].as_array().unwrap();
    assert!(
        dry_files.iter().any(|file| {
            file["path"] == parent_manifest.to_str().unwrap() && file["change"] == "replaced"
        }),
        "{dry}"
    );
    assert!(
        !dry_files.iter().any(|file| {
            file["path"] == own_manifest.to_str().unwrap() || file["change"] == "would create"
        }),
        "{dry}"
    );
    assert!(!checkout.exists());

    let applied = world.ok(&["node", "update", "child", "--branch", "release"]);
    assert!(
        !applied["files"]
            .as_array()
            .unwrap()
            .iter()
            .any(|file| file["path"] == own_manifest.to_str().unwrap()),
        "{applied}"
    );
    assert!(!checkout.exists());
    assert!(read(&parent_manifest).contains("branch = \"release\""));
    assert_eq!(world.ok(&["node", "show", "child"])["branch"], "release");
}

#[test]
fn node_update_branch_only_with_missing_checkout_updates_parent_and_registry() {
    let world = World::new();
    world.ok(&["hub", "init", "parent", "--without-orbit"]);
    world.ok(&["node", "init", "node", "--hub", "parent", "--without-orbit"]);
    let checkout = world.path("parent/codebases/node");
    let parent_dir = world.path("parent").canonicalize().unwrap();
    let parent_manifest = parent_dir.join("constellation.toml");
    let own_manifest = parent_dir.join("codebases/node/constellation.toml");
    fs::remove_dir_all(&checkout).unwrap();

    let before_files = tree(&world.path("parent"));
    let before_registry = support::state_of(&world.fx.root())
        .into_iter()
        .filter(|(name, _, _)| name.starts_with("registry.db"))
        .collect::<Vec<_>>();

    let dry = world.ok(&["node", "update", "node", "--branch", "release", "--dry-run"]);
    assert!(
        dry["changes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|change| change["field"] == "branch" && change["new"] == "release"),
        "{dry}"
    );
    let dry_files = dry["files"].as_array().unwrap();
    assert!(
        dry_files.iter().any(|file| {
            file["path"] == parent_manifest.to_str().unwrap() && file["change"] == "replaced"
        }),
        "{dry}"
    );
    assert!(
        !dry_files.iter().any(|file| {
            file["path"] == own_manifest.to_str().unwrap() || file["change"] == "would create"
        }),
        "{dry}"
    );
    assert!(!checkout.exists());
    assert_eq!(tree(&world.path("parent")), before_files);
    assert_eq!(
        support::state_of(&world.fx.root())
            .into_iter()
            .filter(|(name, _, _)| name.starts_with("registry.db"))
            .collect::<Vec<_>>(),
        before_registry
    );

    let applied = world.ok(&["node", "update", "node", "--branch", "release"]);
    assert!(
        !applied["files"]
            .as_array()
            .unwrap()
            .iter()
            .any(|file| file["path"] == own_manifest.to_str().unwrap()),
        "{applied}"
    );
    assert!(!checkout.exists());
    assert!(read(&parent_manifest).contains("branch = \"release\""));
    assert_eq!(world.ok(&["node", "show", "node"])["branch"], "release");
}

#[test]
fn node_update_path_only_refuses_credentials_in_its_manifest() {
    let world = World::new();
    world.ok(&["hub", "init", "parent", "--without-orbit"]);
    world.ok(&["node", "init", "node", "--hub", "parent", "--without-orbit"]);
    let manifest = world.path("parent/codebases/node/constellation.toml");
    fs::write(
        &manifest,
        format!(
            "{}{}",
            read(&manifest),
            listed_template("unsafe", LEGACY_GIT_REMOTE, "", "")
        ),
    )
    .unwrap();
    let destination = world.path("moved-node");
    fs::create_dir_all(&destination).unwrap();
    let before = tree(&world.path("parent"));
    let before_registry = support::state_of(&world.fx.root())
        .into_iter()
        .filter(|(name, _, _)| name.starts_with("registry.db"))
        .collect::<Vec<_>>();
    assert_eq!(
        world.fails(&[
            "node",
            "update",
            "node",
            "--path",
            destination.to_str().unwrap()
        ]),
        "remote_credentials"
    );
    assert_eq!(tree(&world.path("parent")), before);
    assert!(tree(&destination).is_empty());
    assert_eq!(
        support::state_of(&world.fx.root())
            .into_iter()
            .filter(|(name, _, _)| name.starts_with("registry.db"))
            .collect::<Vec<_>>(),
        before_registry
    );
}

#[test]
fn node_update_moves_a_clean_manifest_to_an_empty_path() {
    let world = World::new();
    world.ok(&["hub", "init", "parent", "--without-orbit"]);
    let node = world.ok(&["node", "init", "node", "--hub", "parent", "--without-orbit"]);

    let destination = world.path("parent/codebases/moved-node");
    fs::create_dir_all(&destination).unwrap();
    world.ok(&[
        "node",
        "update",
        "node",
        "--path",
        destination.to_str().unwrap(),
        "--description",
        "Changed",
    ]);

    let manifest = read(&destination.join("constellation.toml"));
    assert!(
        manifest.contains(node["id"].as_str().unwrap()),
        "{manifest}"
    );
    assert!(manifest.contains("description = \"Changed\""), "{manifest}");
    let parent_manifest = read(&world.path("parent/constellation.toml"));
    assert!(
        parent_manifest.contains("path = \"codebases/moved-node\""),
        "{parent_manifest}"
    );
}

#[test]
fn hub_and_node_path_only_update_refuses_foreign_manifest_at_destination() {
    let world = World::new();
    world.ok(&["hub", "init", "parent", "--without-orbit"]);
    world.ok(&["hub", "init", "child", "--without-orbit"]);
    let child_dir = world.path("child");
    world.ok(&[
        "node",
        "add",
        child_dir.to_str().unwrap(),
        "--hub",
        "parent",
        "--without-orbit",
    ]);
    world.ok(&[
        "node",
        "init",
        "worker",
        "--hub",
        "parent",
        "--without-orbit",
    ]);

    let foreign_world = World::new();
    foreign_world.ok(&["hub", "init", "foreign", "--without-orbit"]);
    let foreign_dir = world.path("parent/codebases/foreign");
    fs::create_dir_all(&foreign_dir).unwrap();
    fs::copy(
        foreign_world.path("foreign/constellation.toml"),
        foreign_dir.join("constellation.toml"),
    )
    .unwrap();
    fs::copy(
        foreign_world.path("foreign/INDEX.md"),
        foreign_dir.join("INDEX.md"),
    )
    .unwrap();
    let foreign_before = tree(&foreign_dir);
    let parent_before = tree(&world.path("parent"));
    let registry_before = support::state_of(&world.fx.root())
        .into_iter()
        .filter(|(name, _, _)| name.starts_with("registry.db"))
        .collect::<Vec<_>>();

    let dest = foreign_dir.to_str().unwrap();
    for args in [
        vec!["hub", "update", "child", "--path", dest, "--dry-run"],
        vec!["hub", "update", "child", "--path", dest],
        vec!["node", "update", "child", "--path", dest, "--dry-run"],
        vec!["node", "update", "child", "--path", dest],
        vec!["node", "update", "worker", "--path", dest, "--dry-run"],
        vec!["node", "update", "worker", "--path", dest],
    ] {
        assert_eq!(world.fails(&args), "id_conflict", "{args:?}");
        assert_eq!(tree(&foreign_dir), foreign_before, "{args:?}");
        assert_eq!(tree(&world.path("parent")), parent_before, "{args:?}");
        assert_eq!(
            support::state_of(&world.fx.root())
                .into_iter()
                .filter(|(name, _, _)| name.starts_with("registry.db"))
                .collect::<Vec<_>>(),
            registry_before,
            "{args:?}"
        );
    }
}

/// The `old` value of the report's `remote` change, when it has one.
fn remote_change_old(report: &serde_json::Value) -> Option<String> {
    report["changes"]
        .as_array()?
        .iter()
        .find(|change| change["field"] == "remote")
        .and_then(|change| change["old"].as_str().map(str::to_owned))
}

#[test]
fn node_update_redacts_a_legacy_git_remote_in_dry_run_and_apply() {
    let clean = "https://example.com/node.git";
    let redacted = "git+https://example.com/node.git";
    for missing_manifest in [false, true] {
        let world = legacy_world_with(false, LEGACY_GIT_REMOTE);
        if missing_manifest {
            fs::remove_file(world.path("hub/constellation.toml")).unwrap();
        }
        let hub = world.path("hub");
        let before_files = tree(&hub);

        let dry = world.ok(&["node", "update", "node", "--remote", clean, "--dry-run"]);
        assert!(!dry.to_string().contains("secret"), "{dry}");
        assert_eq!(remote_change_old(&dry).as_deref(), Some(redacted), "{dry}");
        assert_eq!(tree(&hub), before_files, "a dry run writes nothing");

        assert_eq!(
            world.fails(&[
                "node",
                "update",
                "node",
                "--remote",
                "git+https://user:other@example.com/node.git",
            ]),
            "remote_credentials",
            "a new credential-bearing remote is still refused"
        );

        let applied = world.ok(&["node", "update", "node", "--remote", clean]);
        assert!(!applied.to_string().contains("secret"), "{applied}");
        assert_eq!(
            remote_change_old(&applied).as_deref(),
            Some(redacted),
            "{applied}"
        );
        let manifest = read(&hub.join("constellation.toml"));
        assert!(!manifest.contains("secret"), "{manifest}");
        assert!(manifest.contains(clean), "{manifest}");
        assert!(!read(&hub.join("INDEX.md")).contains("secret"));
        assert_eq!(registry_remote(&world, "node"), clean);
    }
}

#[test]
fn node_remove_drops_the_only_legacy_credential_entry() {
    for missing_manifest in [false, true] {
        let world = legacy_world(false);
        if missing_manifest {
            fs::remove_file(world.path("hub/constellation.toml")).unwrap();
        }
        let report = world.ok(&["node", "remove", "node", "--confirm"]);
        assert!(!report.to_string().contains("secret"), "{report}");
        let manifest = read(&world.path("hub/constellation.toml"));
        assert!(!manifest.contains("secret"), "{manifest}");
        assert!(!manifest.contains("name = \"node\""), "{manifest}");
        assert_eq!(world.fails(&["node", "show", "node"]), "workspace_unknown");
    }
}

#[test]
fn legacy_credentials_that_would_remain_refuse_before_any_change() {
    let world = legacy_world(true);
    let hub = world.path("hub");
    let before_files = tree(&hub);
    let before_store = support::state_of(&world.fx.root())
        .into_iter()
        .filter(|(name, _, _)| name.starts_with("registry.db"))
        .map(|(name, bytes, _)| (name, bytes))
        .collect::<Vec<_>>();
    let clean = "https://example.com/node.git";
    for args in [
        vec!["node", "remove", "node", "--confirm"],
        vec!["node", "update", "node", "--remote", clean],
    ] {
        assert_eq!(world.fails(&args), "remote_credentials", "{args:?}");
        assert_eq!(tree(&hub), before_files, "{args:?}");
    }
    let after_store = support::state_of(&world.fx.root())
        .into_iter()
        .filter(|(name, _, _)| name.starts_with("registry.db"))
        .map(|(name, bytes, _)| (name, bytes))
        .collect::<Vec<_>>();
    assert_eq!(
        after_store.iter().find(|(name, _)| name == "registry.db"),
        before_store.iter().find(|(name, _)| name == "registry.db"),
        "the registry is unchanged"
    );
    assert!(
        read(&hub.join("constellation.toml")).contains(LEGACY_REMOTE),
        "the manifest keeps its entries"
    );
}

/// Two credential-bearing entries with the Hub manifest missing: the retry
/// rebuilds the manifest from the registry, so fixing one entry still
/// refuses before the missing file is written. Restoring the manifest with
/// clean addresses lets each repair land.
#[test]
fn legacy_credentials_with_a_missing_manifest_refuse_before_any_write() {
    let world = legacy_world(true);
    let hub = world.path("hub");
    let manifest_path = hub.join("constellation.toml");
    let restored = read(&manifest_path).replace(LEGACY_REMOTE, "https://example.com/node.git");
    fs::remove_file(&manifest_path).unwrap();
    let before_files = tree(&hub);
    let before_store = support::state_of(&world.fx.root())
        .into_iter()
        .filter(|(name, _, _)| name.starts_with("registry.db"))
        .map(|(name, bytes, _)| (name, bytes))
        .collect::<Vec<_>>();
    let clean = "https://example.com/node.git";
    for args in [
        vec!["node", "update", "node", "--remote", clean],
        vec!["node", "remove", "node", "--confirm"],
    ] {
        assert_eq!(world.fails(&args), "remote_credentials", "{args:?}");
        assert!(
            !manifest_path.exists(),
            "{args:?}: the missing manifest stays missing"
        );
        assert_eq!(tree(&hub), before_files, "{args:?}");
    }
    let after_store = support::state_of(&world.fx.root())
        .into_iter()
        .filter(|(name, _, _)| name.starts_with("registry.db"))
        .map(|(name, bytes, _)| (name, bytes))
        .collect::<Vec<_>>();
    assert_eq!(
        after_store.iter().find(|(name, _)| name == "registry.db"),
        before_store.iter().find(|(name, _)| name == "registry.db"),
        "the registry is unchanged"
    );

    fs::write(&manifest_path, restored).unwrap();
    world.ok(&["node", "update", "node", "--remote", clean]);
    assert_eq!(registry_remote(&world, "node"), clean);
    world.ok(&["node", "update", "other", "--remote", clean]);
    assert_eq!(registry_remote(&world, "other"), clean);
    assert!(
        !read(&manifest_path).contains("secret"),
        "the restored manifest stays clean"
    );
}

/// Removing a nested Hub forgets only its membership: the Hub stays
/// registered, its workspace files stay, and only its Hub entry goes.
#[test]
fn node_remove_of_a_nested_hub_drops_membership_and_keeps_the_hub() {
    let world = World::new();
    world.ok(&["hub", "init", "parent", "--without-orbit"]);
    world.ok(&["hub", "init", "child", "--without-orbit"]);
    let child_path = world.path("child");
    world.ok(&[
        "node",
        "add",
        child_path.to_str().unwrap(),
        "--hub",
        "parent",
        "--without-orbit",
    ]);
    support::execute(
        &world.fx.root(),
        &format!("UPDATE workspace SET remote = '{LEGACY_REMOTE}' WHERE name = 'child'"),
    );
    let manifest_path = world.path("parent/constellation.toml");
    let text = read(&manifest_path);
    let marker = "name = \"child\"\n";
    let at = text.find(marker).unwrap() + marker.len();
    let line_end = at + text[at..].find('\n').unwrap() + 1;
    let mut edited = text.clone();
    edited.insert_str(line_end, &format!("remote = {LEGACY_REMOTE:?}\n"));
    fs::write(&manifest_path, edited).unwrap();

    let report = world.ok(&["node", "remove", "child", "--confirm"]);
    assert!(!report.to_string().contains("secret"), "{report}");
    assert!(
        report["forgotten"]
            .as_array()
            .unwrap()
            .iter()
            .any(|line| line
                .as_str()
                .is_some_and(|line| line.contains("membership in parent"))),
        "{report}"
    );
    let members = world.ok(&["node", "list", "--hub", "parent"]);
    assert!(members["nodes"].as_array().unwrap().is_empty(), "{members}");
    let shown = world.ok(&["hub", "show", "child"]);
    assert_eq!(shown["name"], "child", "{shown}");
    assert!(
        !read(&manifest_path).contains("secret"),
        "the entry is gone"
    );
    assert!(
        !read(&manifest_path).contains("name = \"child\""),
        "the entry is gone"
    );
    assert!(
        child_path.join("constellation.toml").exists(),
        "the nested Hub's files stay"
    );
}

#[test]
fn node_add_reports_registry_when_both_manifests_are_missing() {
    let world = World::new();
    world.ok(&["hub", "init", "workshop", "--without-orbit"]);
    let adopted = world.path("workshop/codebases/adopted");
    fs::create_dir_all(&adopted).unwrap();
    let first = world.ok(&[
        "node",
        "add",
        adopted.to_str().unwrap(),
        "--hub",
        "workshop",
        "--without-orbit",
    ]);
    let id = first["id"].as_str().unwrap().to_owned();
    let hub_manifest = world.path("workshop/constellation.toml");
    let own_manifest = adopted.join("constellation.toml");
    assert!(hub_manifest.exists(), "the Hub manifest exists");
    assert!(own_manifest.exists(), "the node manifest exists");

    // Both manifests missing: the registry still holds the node, so the
    // re-registration keeps the id, rebuilds both files and reports the
    // registry as the identity source.
    fs::remove_file(&own_manifest).unwrap();
    fs::remove_file(&hub_manifest).unwrap();
    let rebuilt = world.ok(&[
        "node",
        "add",
        adopted.to_str().unwrap(),
        "--hub",
        "workshop",
        "--without-orbit",
    ]);
    assert_eq!(rebuilt["id"].as_str().unwrap(), id, "{rebuilt}");
    assert_eq!(
        rebuilt["id_source"].as_str().unwrap(),
        "registry",
        "{rebuilt}"
    );
    assert!(hub_manifest.exists(), "the Hub manifest was rebuilt");
    assert!(own_manifest.exists(), "the node manifest was rebuilt");

    // On-disk Hub entry only: the node file is missing but the Hub manifest
    // still lists it, so the source is the Hub manifest.
    fs::remove_file(&own_manifest).unwrap();
    let from_hub = world.ok(&[
        "node",
        "add",
        adopted.to_str().unwrap(),
        "--hub",
        "workshop",
        "--without-orbit",
    ]);
    assert_eq!(from_hub["id"].as_str().unwrap(), id, "{from_hub}");
    assert_eq!(
        from_hub["id_source"].as_str().unwrap(),
        "hub manifest",
        "{from_hub}"
    );
    assert!(own_manifest.exists(), "the node manifest was rebuilt");

    // On-disk node identity only: the Hub manifest is missing but the node
    // file still holds the id, so the source is the node manifest.
    fs::remove_file(&hub_manifest).unwrap();
    let from_own = world.ok(&[
        "node",
        "add",
        adopted.to_str().unwrap(),
        "--hub",
        "workshop",
        "--without-orbit",
    ]);
    assert_eq!(from_own["id"].as_str().unwrap(), id, "{from_own}");
    assert_eq!(
        from_own["id_source"].as_str().unwrap(),
        "constellation.toml",
        "{from_own}"
    );
    assert!(hub_manifest.exists(), "the Hub manifest was rebuilt");
}

#[test]
fn node_add_without_hub_takes_the_hub_of_this_directory_before_the_paths() {
    let world = World::new();
    world.ok(&["hub", "init", "alpha", "--without-orbit"]);
    world.ok(&["hub", "init", "beta", "--without-orbit"]);

    // Standing in Hub alpha, a repository that lies in Hub beta is adopted
    // by alpha: the directory's Hub is the default, not the path's.
    let inside_beta = world.path("beta/codebases/adopted");
    fs::create_dir_all(&inside_beta).unwrap();
    let from_alpha = world.run_in(
        &world.path("alpha"),
        &[
            "--json",
            "node",
            "add",
            inside_beta.to_str().unwrap(),
            "--without-orbit",
        ],
    );
    assert_eq!(
        from_alpha.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&from_alpha.stderr)
    );
    let registered: serde_json::Value =
        serde_json::from_slice(&from_alpha.stdout).expect("one JSON document");
    let id = registered["id"].as_str().unwrap().to_owned();
    let alpha_nodes = world.ok(&["node", "list", "--hub", "alpha"]);
    assert!(
        alpha_nodes["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|node| node["id"] == id),
        "{alpha_nodes}"
    );
    let beta_nodes = world.ok(&["node", "list", "--hub", "beta"]);
    assert!(
        beta_nodes["nodes"].as_array().unwrap().is_empty(),
        "{beta_nodes}"
    );

    // Outside every Hub, the path's Hub is the default.
    let second_in_beta = world.path("beta/codebases/second");
    fs::create_dir_all(&second_in_beta).unwrap();
    let from_outside = world.ok(&[
        "node",
        "add",
        second_in_beta.to_str().unwrap(),
        "--without-orbit",
    ]);
    let second_id = from_outside["id"].as_str().unwrap().to_owned();
    let beta_nodes = world.ok(&["node", "list", "--hub", "beta"]);
    assert!(
        beta_nodes["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|node| node["id"] == second_id),
        "{beta_nodes}"
    );
}

#[test]
fn orbit_list_json_stderr_reports_error_in_hub_init_and_show() {
    let world = World::new();
    let ready = world.ok(&["hub", "init", "workshop"]);
    assert_eq!(ready["state"], "ready");

    for marker in ["fail-list-json-stderr", "fail-list-json-stderr-surrounded"] {
        fs::write(world.orbit.join(marker), "").unwrap();

        let failed = world.run(&["--json", "hub", "init", "other"]);
        assert_ne!(failed.status.code(), Some(0), "{marker}: init succeeded");
        let error: serde_json::Value =
            serde_json::from_slice(&failed.stderr).expect("a JSON error");
        assert_eq!(error["code"], "orbit_failed", "{marker}: {error}");
        let message = error["error"].as_str().unwrap();
        assert!(
            message.contains("workspace registry unavailable"),
            "{marker}: {message}"
        );
        assert!(!message.contains("failed: {"), "{marker}: {message}");
        assert!(!message.contains("leading note"), "{marker}: {message}");
        assert!(!message.contains("trailing note"), "{marker}: {message}");

        let shown = world.ok(&["hub", "show", "workshop"]);
        let check = shown["checks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|check| check["check"] == "orbit")
            .expect("an orbit check");
        assert_eq!(check["ok"], false, "{marker}: {check}");
        let detail = check["detail"].as_str().unwrap();
        assert!(
            detail.contains("workspace registry unavailable"),
            "{marker}: {detail}"
        );
        assert!(!detail.contains("failed: {"), "{marker}: {detail}");
        assert!(!detail.contains("leading note"), "{marker}: {detail}");
        assert!(!detail.contains("trailing note"), "{marker}: {detail}");

        fs::remove_file(world.orbit.join(marker)).unwrap();
    }
}

#[test]
fn orbit_init_json_stderr_reports_error() {
    let world = World::new();
    fs::write(world.orbit.join("fail-init-json-stderr"), "").unwrap();

    let failed = world.run(&["--json", "hub", "init", "workshop"]);
    assert_ne!(failed.status.code(), Some(0), "init succeeded");
    let error: serde_json::Value = serde_json::from_slice(&failed.stderr).expect("a JSON error");
    assert_eq!(error["code"], "orbit_failed", "{error}");
    let message = error["error"].as_str().unwrap();
    assert!(
        message.contains("base branch main does not exist"),
        "{message}"
    );
    assert!(!message.contains("failed: {"), "{message}");
}

#[test]
fn orbit_empty_failures_keep_current_messages() {
    let world = World::new();
    fs::write(world.orbit.join("fail-init-empty"), "").unwrap();

    let init_failed = world.run(&["--json", "hub", "init", "workshop"]);
    assert_ne!(init_failed.status.code(), Some(0), "init succeeded");
    let init_error: serde_json::Value =
        serde_json::from_slice(&init_failed.stderr).expect("a JSON error");
    assert_eq!(init_error["code"], "orbit_failed", "{init_error}");
    let init_message = init_error["error"].as_str().unwrap();
    assert!(init_message.contains("failed: exited 7"), "{init_message}");

    fs::remove_file(world.orbit.join("fail-init-empty")).unwrap();
    let ready = world.ok(&["hub", "init", "workshop"]);
    assert_eq!(ready["state"], "ready");

    fs::write(world.orbit.join("fail-list-empty"), "").unwrap();
    let list_failed = world.run(&["--json", "hub", "init", "other"]);
    assert_ne!(list_failed.status.code(), Some(0), "list succeeded");
    let list_error: serde_json::Value =
        serde_json::from_slice(&list_failed.stderr).expect("a JSON error");
    assert_eq!(list_error["code"], "orbit_failed", "{list_error}");
    let list_message = list_error["error"].as_str().unwrap();
    assert!(
        list_message.contains("orbit workspace list --json failed: ;"),
        "{list_message}"
    );

    let shown = world.ok(&["hub", "show", "workshop"]);
    let check = shown["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|check| check["check"] == "orbit")
        .expect("an orbit check");
    assert_eq!(check["ok"], false, "{check}");
    assert_eq!(
        check["detail"].as_str().unwrap(),
        "orbit workspace list --json failed: "
    );
}

#[test]
fn corrupt_template_remedy_retains_selected_home() {
    let world = World::new();
    let selected = world.fx.home().join("selected home's registry");
    let source = template_dir(&world);
    let source = source.to_str().unwrap();
    for flag in [false, true] {
        let run = |args: &[&str]| {
            let mut command = world.fx.cmd(args);
            command.current_dir(&world.work);
            if flag {
                command.args(["--root", selected.to_str().unwrap()]);
            } else {
                command.env("CONSTELLATION_ROOT", &selected);
            }
            command.output_with_deadline().unwrap()
        };
        let registered = run(&["--json", "template", "add", "studio", source]);
        assert!(
            registered.status.success(),
            "{}",
            String::from_utf8_lossy(&registered.stderr)
        );
        let value: serde_json::Value = serde_json::from_slice(&registered.stdout).unwrap();
        let snapshot = PathBuf::from(value["snapshot"].as_str().unwrap());
        let readme = snapshot.join("README.md");
        fs::set_permissions(&readme, fs::Permissions::from_mode(0o644)).unwrap();
        fs::write(readme, "damaged").unwrap();
        let failed = run(&["--json", "hub", "init", "other", "--template", "studio"]);
        let error: serde_json::Value = serde_json::from_slice(&failed.stderr).unwrap();
        assert_eq!(error["code"], "template_corrupt");
        let quoted = selected.display().to_string().replace('\'', "'\\''");
        assert!(
            error["hint"]
                .as_str()
                .unwrap()
                .contains(&format!("--root '{quoted}'")),
            "{error}"
        );
        assert!(
            error["error"].as_str().unwrap().contains(&format!(
                "constellation template add studio <source> --refresh --root '{quoted}'"
            )),
            "{error}"
        );
        let refreshed = run(&["--json", "template", "add", "studio", source, "--refresh"]);
        assert!(
            refreshed.status.success(),
            "{}",
            String::from_utf8_lossy(&refreshed.stderr)
        );
    }
    assert!(!world.fx.root().join("templates").exists());
}

/// Every command a tool's recipe and owners can give as advice.
fn tool_advice() -> Vec<String> {
    use constellation_core::app::tool::rule::{Owner, recipe};
    use constellation_core::contract::Tool;

    let mut commands = Vec::new();
    for tool in [Tool::Orbit, Tool::Canon, Tool::Scribe, Tool::Formation] {
        let recipe = recipe(tool);
        commands.push(recipe.own_install());
        commands.push(recipe.first_run.to_owned());
        commands.extend(recipe.follow_ups.iter().map(|line| (*line).to_owned()));
        for owner in [
            Owner::Npm,
            Owner::Homebrew,
            Owner::Cargo,
            Owner::Installer,
            Owner::Other,
        ] {
            commands.push(owner.upgrade_command(&recipe));
            commands.push(owner.remove_command(&recipe, Path::new("/opt/a #b/it's")));
        }
    }
    commands
}

#[test]
fn no_printed_command_needs_a_shell_comment_and_workspace_steps_run_as_written() {
    let world = World::new();
    let log = world.fx.elsewhere("canon-log/calls");
    fs::create_dir_all(world.fx.bin()).unwrap();
    for tool in ["scribe", "canon", "formation"] {
        support::write_executable(
            &world.fx.bin().join(tool),
            format!(
                "#!/bin/sh\n[ \"$1\" = --version ] && {{ echo '{tool} 1.0.0'; exit 0; }}\n\
                 printf '%s: %s\\n' \"$PWD\" \"$*\" >> '{}'\n",
                log.display()
            ),
        );
    }
    let place = world.fx.private_folder("my #work").join("workshop");
    let mut reports = vec![world.ok(&["status"])];
    reports.push(world.ok(&[
        "hub",
        "init",
        "workshop",
        "--path",
        place.to_str().unwrap(),
        "--tool",
        "scribe",
        "--tool",
        "canon",
        "--tool",
        "formation",
    ]));
    reports.push(world.ok(&["node", "init", "child", "--hub", "workshop"]));
    for args in [
        &["hub", "update", "workshop", "--description", "Changed"][..],
        &["node", "update", "child", "--description", "Changed"],
        &["hub", "show", "workshop"],
        &["node", "show", "child"],
        &["status"],
    ] {
        reports.push(world.ok(args));
    }
    let steps: Vec<String> = reports
        .iter()
        .filter(|report| report["next"].is_array())
        .flat_map(next_commands)
        .collect();
    for command in steps.iter().chain(&tool_advice()) {
        assert!(!needs_a_shell_comment(command), "{command}");
    }

    let step = |part: &str| {
        steps
            .iter()
            .find(|command| command.contains(part))
            .unwrap_or_else(|| panic!("no {part} step in {steps:?}"))
    };
    let orbit = step("workspace init --mcp");
    let ran = world.fx.posix_sh(orbit);
    assert!(
        ran.status.success(),
        "`{orbit}`: {}",
        String::from_utf8_lossy(&ran.stderr)
    );
    let canon = step("canon adopt")
        .replace("<ids>", "STD-01")
        .replace("<url>", "canon-url");
    let ran = world.fx.posix_sh(&canon);
    assert!(
        ran.status.success(),
        "`{canon}`: {}",
        String::from_utf8_lossy(&ran.stderr)
    );
    let place = fs::canonicalize(&place).unwrap();
    let expected: String = ["adopt STD-01 --canon-url canon-url", "sync", "check"]
        .iter()
        .map(|args| format!("{}: {args}\n", place.display()))
        .collect();
    assert_eq!(fs::read_to_string(&log).unwrap(), expected, "`{canon}`");
}
