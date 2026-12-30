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
    reason = "the fixture checks a registry path and runs an isolated test child"
)]

mod support;

use constellation_core::Error;
use constellation_core::app::tool::{
    self, Command, CompletionsResult, InstallResult, Outcome, Source, Target, ToolState,
    UpgradeAction,
};
use constellation_core::contract::{Digest, Tool, Version};
use constellation_core::fake::{FakeTree, failure};
use constellation_core::host::Host;
use constellation_core::port::FileTree;
use constellation_store::Store;
use constellation_store::digest::TreeDigest;
use constellation_store::tree::{Change, Entry, Program, TreeFile, Walk};
use std::path::{Path, PathBuf};
use std::process::{Command as Process, Stdio};
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use support::World;

/// Where a probe child records its grandchild, in the child's own `TMPDIR`.
const GRANDCHILD_PID: &str = "grandchild.pid";

/// A way to make one step of an install fail.
type Failure = Box<dyn Fn(&World)>;

/// The world and, in order, the armed failures of the managed link, the
/// tool's tree and the uninstall marker.
type FailingWorld = (World, Arc<AtomicBool>, Arc<AtomicBool>, Arc<AtomicBool>);

/// Recorded `(link, target)` calls observed by `FailingLinkTree::swap_link`.
type SwapCalls = Arc<Mutex<Vec<(PathBuf, PathBuf)>>>;

/// The world, the armed failure for `swap_link` parent sync, and recorded calls.
type SwapSyncWorld = (World, Arc<AtomicBool>, SwapCalls);

/// `FakeTree` wrapper that fails `remove_link` on `target`, `remove_tree`
/// on `tree` or its immediate children, `remove_file` on `marker`, and
/// post-rename sync on `swap_link` for `target` while armed.
#[derive(Debug)]
struct FailingLinkTree {
    inner: Arc<FakeTree>,
    target: PathBuf,
    fail_unlink: Arc<AtomicBool>,
    fail_swap_sync: Arc<AtomicBool>,
    swap_calls: SwapCalls,
    tree: PathBuf,
    fail_tree: Arc<AtomicBool>,
    marker: PathBuf,
    fail_marker: Arc<AtomicBool>,
}

impl FileTree for FailingLinkTree {
    fn entry(&self, path: &Path) -> Result<Entry, cw_base::Error> {
        self.inner.entry(path)
    }

    fn ensure_dir(&self, path: &Path) -> Result<Change, cw_base::Error> {
        self.inner.ensure_dir(path)
    }

    fn read_file(&self, path: &Path, limit: u64) -> Result<Option<Vec<u8>>, cw_base::Error> {
        self.inner.read_file(path, limit)
    }

    fn write_file(&self, path: &Path, bytes: &[u8]) -> Result<Change, cw_base::Error> {
        self.inner.write_file(path, bytes)
    }

    fn create_file(&self, path: &Path, bytes: &[u8]) -> Result<Change, cw_base::Error> {
        self.inner.create_file(path, bytes)
    }

    fn link(&self, link: &Path, target: &Path) -> Result<Change, cw_base::Error> {
        self.inner.link(link, target)
    }

    fn swap_link(&self, link: &Path, target: &Path) -> Result<Change, cw_base::Error> {
        let change = self.inner.swap_link(link, target)?;
        if link == self.target {
            self.swap_calls
                .lock()
                .unwrap()
                .push((link.to_path_buf(), target.to_path_buf()));
            if self.fail_swap_sync.load(Ordering::Relaxed) {
                return Err(failure(
                    cw_base::Kind::Io,
                    "io_error",
                    format!(
                        "cannot sync {}: injected parent directory sync failure",
                        link.parent().unwrap_or(link).display()
                    ),
                ));
            }
        }
        Ok(change)
    }

    fn remove_link(&self, link: &Path) -> Result<Change, cw_base::Error> {
        if self.fail_unlink.load(Ordering::Relaxed) && link == self.target {
            return Err(failure(
                cw_base::Kind::Io,
                "io_error",
                format!("cannot unlink {}: permission denied", link.display()),
            ));
        }
        self.inner.remove_link(link)
    }

    fn remove_tree(&self, dir: &Path) -> Result<Change, cw_base::Error> {
        if self.fail_tree.load(Ordering::Relaxed)
            && (dir == self.tree || dir.parent() == Some(self.tree.as_path()))
        {
            return Err(failure(
                cw_base::Kind::Io,
                "io_error",
                format!("cannot remove {}: device busy", dir.display()),
            ));
        }
        self.inner.remove_tree(dir)
    }

    fn prune_empty(&self, dir: &Path) -> Result<(), cw_base::Error> {
        self.inner.prune_empty(dir)
    }

    fn list(&self, dir: &Path) -> Result<Vec<String>, cw_base::Error> {
        self.inner.list(dir)
    }

    fn unpack(&self, archive: &[u8], dest: &Path) -> Result<Change, cw_base::Error> {
        self.inner.unpack(archive, dest)
    }

    fn file_digest(&self, path: &Path) -> Result<Digest, cw_base::Error> {
        self.inner.file_digest(path)
    }

    fn tree_digest(&self, root: &Path, exclude: &[&str]) -> Result<TreeDigest, cw_base::Error> {
        self.inner.tree_digest(root, exclude)
    }

    fn programs(&self, dirs: &[PathBuf], name: &str) -> Vec<Program> {
        self.inner.programs(dirs, name)
    }

    fn materialize(&self, dest: &Path, files: &[TreeFile]) -> Result<Change, cw_base::Error> {
        self.inner.materialize(dest, files)
    }

    fn publish_dir(&self, staged: &Path, dest: &Path) -> Result<Change, cw_base::Error> {
        self.inner.publish_dir(staged, dest)
    }

    fn walk(&self, root: &Path, exclude: &[&str]) -> Result<Walk, cw_base::Error> {
        self.inner.walk(root, exclude)
    }

    fn read_shared(&self, path: &Path, limit: u64) -> Result<Option<Vec<u8>>, cw_base::Error> {
        self.inner.read_shared(path, limit)
    }

    fn write_shared(&self, path: &Path, bytes: &[u8]) -> Result<Change, cw_base::Error> {
        self.inner.write_shared(path, bytes)
    }

    fn create_shared(
        &self,
        path: &Path,
        bytes: &[u8],
        executable: bool,
        journal: &Path,
    ) -> Result<Change, cw_base::Error> {
        self.inner.create_shared(path, bytes, executable, journal)
    }

    fn ensure_shared_dir(&self, path: &Path) -> Result<Change, cw_base::Error> {
        self.inner.ensure_shared_dir(path)
    }

    fn link_shared(&self, link: &Path, target: &Path) -> Result<Change, cw_base::Error> {
        self.inner.link_shared(link, target)
    }

    fn remove_file(&self, path: &Path) -> Result<Change, cw_base::Error> {
        if self.fail_marker.load(Ordering::Relaxed) && path == self.marker {
            return Err(failure(
                cw_base::Kind::Io,
                "io_error",
                format!("cannot remove {}: permission denied", path.display()),
            ));
        }
        self.inner.remove_file(path)
    }

    fn canonical(&self, path: &Path) -> Result<Option<PathBuf>, cw_base::Error> {
        self.inner.canonical(path)
    }

    fn store_snapshot(
        &self,
        from: &Path,
        dest: &Path,
        exclude: &[&str],
    ) -> Result<Change, cw_base::Error> {
        self.inner.store_snapshot(from, dest, exclude)
    }
}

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

fn world_with_failing_unlink() -> (World, Arc<AtomicBool>) {
    let (world, fail_unlink, _fail_tree, _fail_marker) = world_with_failing_removals();
    (world, fail_unlink)
}

fn world_with_failing_swap_sync() -> SwapSyncWorld {
    let mut world = World::new();
    let fail_swap_sync = Arc::new(AtomicBool::new(false));
    let swap_calls = Arc::new(Mutex::new(Vec::new()));
    let mut ports = world.fakes.ports();
    ports.tree = Arc::new(FailingLinkTree {
        inner: Arc::clone(&world.fakes.tree),
        target: world.home.join("bin/orbit"),
        fail_unlink: Arc::new(AtomicBool::new(false)),
        fail_swap_sync: Arc::clone(&fail_swap_sync),
        swap_calls: Arc::clone(&swap_calls),
        tree: world.home.join("tools/orbit"),
        fail_tree: Arc::new(AtomicBool::new(false)),
        marker: world.home.join("tools/.orbit.uninstalling"),
        fail_marker: Arc::new(AtomicBool::new(false)),
    });
    let host = Host::new(
        Store::open(&world.home),
        world.runtime.state().machine().clone(),
        ports,
    );
    world.runtime = constellation_core::Runtime::new(&world.home, host);
    (world, fail_swap_sync, swap_calls)
}

fn world_with_failing_removals() -> FailingWorld {
    let mut world = World::new();
    let fail_unlink = Arc::new(AtomicBool::new(false));
    let fail_tree = Arc::new(AtomicBool::new(false));
    let fail_marker = Arc::new(AtomicBool::new(false));
    let mut ports = world.fakes.ports();
    ports.tree = Arc::new(FailingLinkTree {
        inner: Arc::clone(&world.fakes.tree),
        target: world.home.join("bin/orbit"),
        fail_unlink: Arc::clone(&fail_unlink),
        fail_swap_sync: Arc::new(AtomicBool::new(false)),
        swap_calls: Arc::new(Mutex::new(Vec::new())),
        tree: world.home.join("tools/orbit"),
        fail_tree: Arc::clone(&fail_tree),
        marker: world.home.join("tools/.orbit.uninstalling"),
        fail_marker: Arc::clone(&fail_marker),
    });
    let host = Host::new(
        Store::open(&world.home),
        world.runtime.state().machine().clone(),
        ports,
    );
    world.runtime = constellation_core::Runtime::new(&world.home, host);
    (world, fail_unlink, fail_tree, fail_marker)
}

#[test]
fn install_links_a_verified_release_and_a_second_run_changes_nothing() {
    let world = World::new();
    world.publish("0.60.0");
    let Outcome::Installed(report) = install(&world, None).unwrap() else {
        panic!()
    };
    assert_eq!(report.result, InstallResult::Installed);
    assert_eq!(report.completions, Some(CompletionsResult::Installed));
    assert_eq!(report.version.to_string(), "0.60.0");
    assert_eq!(report.verified_by.as_deref(), Some("fake-release-key"));
    assert_eq!(
        world
            .fakes
            .tree
            .file(&world.home.join("completions/zsh/_orbit"))
            .as_deref(),
        Some(b"# orbit 0.60.0 zsh completions\n".as_slice())
    );
    assert_eq!(
        world
            .fakes
            .tree
            .file(&world.home.join("completions/bash/orbit.bash"))
            .as_deref(),
        Some(b"# orbit 0.60.0 bash completions\n".as_slice())
    );
    assert_eq!(
        world
            .fakes
            .tree
            .file(&world.home.join("completions/fish/orbit.fish"))
            .as_deref(),
        Some(b"# orbit 0.60.0 fish completions\n".as_slice())
    );
    let binary = world.home.join("tools/orbit/0.60.0/orbit");
    assert_eq!(linked(&world), Some(format!("link {}", binary.display())));
    assert!(
        world
            .fakes
            .tree
            .file(&world.home.join("tools/orbit/0.60.0/receipt.json"))
            .is_some()
    );
    assert_no_attempts(&world);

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
        assert_no_attempts(&world);
    }
}

#[test]
fn a_wrong_reported_version_installs_nothing_and_leaves_no_staging() {
    let world = World::new();
    world.publish("0.59.0");
    install(&world, Some("0.59.0")).unwrap();
    let before = linked(&world);
    let rows = world.rows();
    world.publish("0.60.0");
    world
        .server
        .lock()
        .unwrap()
        .reports
        .insert(String::from("0.60.0"), String::from("0.59.9"));
    let err = install(&world, Some("0.60.0")).unwrap_err();
    assert_eq!(err.code(), "version_mismatch", "{err}");
    assert_eq!(
        err.to_string(),
        "the new orbit binary reported 0.59.9, not 0.60.0; \
         nothing was installed and the version in use is unchanged"
    );
    assert_eq!(linked(&world), before, "the link moved");
    assert_eq!(world.rows(), rows, "the registry changed");
    assert_eq!(
        world
            .fakes
            .tree
            .entry(&world.home.join("tools/orbit/0.60.0"))
            .unwrap(),
        Entry::Missing,
        "a version directory was published"
    );
    assert_no_attempts(&world);
}

fn assert_no_attempts(world: &World) {
    let names = world
        .fakes
        .tree
        .list(&world.home.join("tools/orbit"))
        .unwrap();
    for name in names {
        assert!(
            name != ".incoming" && !name.starts_with(".incoming-"),
            "leftover attempt {name}"
        );
    }
}

#[test]
fn cleanup_failure_does_not_hide_a_signature_refusal() {
    let (world, _, fail_tree, _) = world_with_failing_removals();
    world.publish("0.60.0");
    world.tamper("0.60.0", "orbit-checksums.txt.sig");
    fail_tree.store(true, Ordering::Relaxed);
    let error = install(&world, Some("0.60.0")).unwrap_err();
    assert_eq!(error.code(), "signature_invalid");
    let names = world
        .fakes
        .tree
        .list(&world.home.join("tools/orbit"))
        .unwrap();
    assert!(names.iter().any(|name| name.starts_with(".incoming-")));
}

#[test]
fn unknown_version_is_kept_on_install_and_upgrade() {
    for upgrade in [false, true] {
        let world = World::new();
        if upgrade {
            world.publish("0.59.0");
            install(&world, Some("0.59.0")).unwrap();
        }
        world.publish("0.60.0");
        let unknown = world.home.join("tools/orbit/0.60.0/notes");
        world.fakes.tree.put_file(&unknown, b"mine", false);
        let before = relative_tree(&world);
        let rows = world.rows();
        let err = if upgrade {
            run(
                &world,
                Command::Upgrade {
                    target: Target::One(Tool::Orbit),
                    confirm: false,
                    dry_run: false,
                },
            )
        } else {
            install(&world, Some("0.60.0"))
        }
        .unwrap_err();
        assert_eq!(err.code(), "path_occupied");
        assert_eq!(relative_tree(&world), before);
        assert_eq!(world.rows(), rows);
    }
}

#[test]
fn version_links_are_never_replaced_or_pruned() {
    for target in ["0.59.0", "missing"] {
        let world = World::new();
        let root = world.home.join("tools/orbit");
        world.publish("0.59.0");
        install(&world, Some("0.59.0")).unwrap();
        let tree = &world.fakes.tree;
        let link = root.join("0.60.0");
        tree.put_link(&link, &root.join(target));
        world.publish("0.60.0");
        let before = relative_tree(&world);
        let upgrade = Command::Upgrade {
            target: Target::One(Tool::Orbit),
            confirm: false,
            dry_run: false,
        };
        for result in [install(&world, Some("0.60.0")), run(&world, upgrade)] {
            assert_eq!(result.unwrap_err().code(), "path_occupied");
            assert_eq!(relative_tree(&world), before);
        }
        let alias = root.join("v0.59.0");
        tree.put_file(&alias.join("note"), b"mine", false);
        world.publish("0.61.0");
        let Outcome::Installed(report) = install(&world, Some("0.61.0")).unwrap() else {
            panic!()
        };
        assert!(report.kept.contains(&link));
        assert!(report.kept.contains(&alias));
        assert_eq!(tree.file(&alias.join("note")).unwrap(), b"mine");
        assert_eq!(
            tree.describe().get(&link),
            Some(&format!("link {}", root.join(target).display()))
        );
    }
}

#[test]
fn pruning_keeps_unknown_versions_and_extra_files() {
    let world = World::new();
    let root = world.home.join("tools/orbit");
    world.publish("0.58.0");
    install(&world, Some("0.58.0")).unwrap();
    for version in ["0.57.0", "0.58.0"] {
        world
            .fakes
            .tree
            .put_file(&root.join(version).join("notes"), b"mine", false);
    }
    for version in ["0.59.0", "0.60.0"] {
        world.publish(version);
        install(&world, Some(version)).unwrap();
    }
    for version in ["0.57.0", "0.58.0"] {
        assert_eq!(
            world
                .fakes
                .tree
                .file(&root.join(version).join("notes"))
                .unwrap(),
            b"mine"
        );
    }
}

#[test]
fn switching_leaves_the_previously_linked_version_out_of_kept() {
    let world = World::new();
    let root = world.home.join("tools/orbit");
    for version in ["0.59.0", "0.60.0"] {
        world.publish(version);
        install(&world, Some(version)).unwrap();
        world
            .fakes
            .tree
            .put_file(&root.join(version).join("notes"), b"mine", false);
    }
    world.publish("0.61.0");
    let Outcome::Installed(report) = install(&world, Some("0.61.0")).unwrap() else {
        panic!()
    };
    assert_eq!(
        report.previous.as_ref().map(ToString::to_string).as_deref(),
        Some("0.60.0")
    );
    assert!(report.kept.contains(&root.join("0.59.0")));
    assert!(!report.kept.contains(&root.join("0.60.0")));
    assert_eq!(
        world.fakes.tree.file(&root.join("0.60.0/notes")).unwrap(),
        b"mine"
    );
    assert_eq!(
        linked(&world),
        Some(format!("link {}", root.join("0.61.0/orbit").display()))
    );
}

#[test]
fn pruning_requires_a_complete_matching_inventory() {
    for change in [
        "none",
        "legacy",
        "missing",
        "modified",
        "symlink",
        "wrong tool",
        "wrong version",
        "incomplete",
        "broken",
    ] {
        let world = World::new();
        let root = world.home.join("tools/orbit");
        let old = root.join("0.58.0");
        let tree = &world.fakes.tree;
        for version in ["0.58.0", "0.59.0"] {
            world.publish(version);
            install(&world, Some(version)).unwrap();
        }
        let path = old.join("receipt.json");
        let mut receipt: serde_json::Value =
            serde_json::from_slice(&tree.file(&path).unwrap()).unwrap();
        assert_eq!(receipt["files"]["orbit"], receipt["digest"]);
        assert!(receipt["files"]["NOTICE"].is_string());
        match change {
            "legacy" => {
                receipt.as_object_mut().unwrap().remove("files");
                receipt.as_object_mut().unwrap().remove("tree");
            }
            "missing" => {
                tree.remove_file(&old.join("NOTICE")).unwrap();
            }
            "modified" => tree.put_file(&old.join("NOTICE"), b"changed", false),
            "symlink" => tree.put_link(&old.join("extra"), &root.join("0.59.0/orbit")),
            "wrong tool" => receipt["tool"] = serde_json::json!("canon"),
            "wrong version" => receipt["version"] = serde_json::json!("0.57.0"),
            "incomplete" => {
                receipt["files"].as_object_mut().unwrap().remove("NOTICE");
            }
            "broken" => receipt = serde_json::Value::Null,
            "none" => {}
            _ => unreachable!(),
        }
        tree.put_file(&path, &serde_json::to_vec_pretty(&receipt).unwrap(), false);
        let before = tree.walk(&old, &[]).unwrap();
        if !matches!(change, "none" | "legacy") {
            let err = install(&world, Some("0.58.0")).unwrap_err();
            assert_eq!(err.code(), "path_occupied", "{change}");
            assert_eq!(tree.walk(&old, &[]).unwrap(), before, "{change}");
        }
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
        let kept = &report.items[0].kept;
        if change == "none" {
            assert_eq!(tree.entry(&old).unwrap(), Entry::Missing);
            assert!(kept.is_empty());
        } else {
            assert_eq!(kept, std::slice::from_ref(&old), "{change}");
            assert_eq!(tree.walk(&old, &[]).unwrap(), before, "{change}");
        }
    }
}

#[test]
fn interruptions_before_publication_preserve_the_active_version_and_retry() {
    for step in ["unpack", "receipt", "publish"] {
        let world = World::new();
        world.publish("0.59.0");
        install(&world, Some("0.59.0")).unwrap();
        let root = world.home.join("tools/orbit");
        let leftover = root.join(".incoming-abandoned");
        world
            .fakes
            .tree
            .put_file(&leftover.join("partial"), b"unfinished", false);
        let before = relative_tree(&world);
        world.publish("0.60.0");
        world.runtime.state().interrupt_once(step);
        let failure = install(&world, Some("0.60.0")).unwrap_err();
        assert_eq!(failure.code(), "interrupted_step");
        assert_eq!(relative_tree(&world), before, "{step}");
        let Outcome::Installed(report) = install(&world, Some("0.60.0")).unwrap() else {
            panic!()
        };
        assert_eq!(report.kept, std::slice::from_ref(&leftover));
        assert_eq!(
            world.fakes.tree.file(&leftover.join("partial")).unwrap(),
            b"unfinished"
        );
        assert!(
            world
                .fakes
                .tree
                .file(&root.join("0.60.0/receipt.json"))
                .is_some()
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
    let interrupts = ["unpack", "receipt", "publish", "link", "registry", "prune"]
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
        report.items[0].completions,
        Some(CompletionsResult::Installed)
    );
    assert_eq!(
        world
            .fakes
            .tree
            .file(&world.home.join("completions/zsh/_orbit"))
            .as_deref(),
        Some(b"# orbit 0.60.0 zsh completions\n".as_slice())
    );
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
        world
            .fakes
            .tree
            .file(&world.home.join("completions/zsh/_orbit"))
            .as_deref(),
        Some(b"# orbit 0.59.0 zsh completions\n".as_slice())
    );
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
fn failed_completion_write_during_upgrade_repairs_on_retry_with_no_writes_in_plan_mode() {
    let world = World::new();
    world.publish("0.59.0");
    install(&world, Some("0.59.0")).unwrap();
    world.publish("0.60.0");

    // Fail the bash write after the link moved to 0.60.0 and zsh succeeded.
    world.runtime.state().interrupt_once("completions-bash");
    let err = run(
        &world,
        Command::Upgrade {
            target: Target::One(Tool::Orbit),
            confirm: false,
            dry_run: false,
        },
    )
    .unwrap_err();
    assert_eq!(err.code(), "interrupted_step");
    let active = world.home.join("tools/orbit/0.60.0/orbit");
    assert_eq!(linked(&world), Some(format!("link {}", active.display())));
    assert_eq!(
        world
            .fakes
            .tree
            .file(&world.home.join("completions/zsh/_orbit"))
            .as_deref(),
        Some(b"# orbit 0.60.0 zsh completions\n".as_slice())
    );
    assert_eq!(
        world
            .fakes
            .tree
            .file(&world.home.join("completions/bash/orbit.bash"))
            .as_deref(),
        Some(b"# orbit 0.59.0 bash completions\n".as_slice())
    );
    assert_eq!(
        world
            .fakes
            .tree
            .file(&world.home.join("completions/fish/orbit.fish"))
            .as_deref(),
        Some(b"# orbit 0.59.0 fish completions\n".as_slice())
    );

    // Plan modes must write nothing while completions are stale.
    let before_tree = world.fakes.tree.describe();
    let before_rows = world.rows();
    for command in [
        Command::Upgrade {
            target: Target::One(Tool::Orbit),
            confirm: false,
            dry_run: true,
        },
        Command::Upgrade {
            target: Target::All,
            confirm: false,
            dry_run: false,
        },
        Command::Upgrade {
            target: Target::All,
            confirm: true,
            dry_run: true,
        },
    ] {
        let Outcome::Upgraded(plan) = run(&world, command.clone()).unwrap() else {
            panic!()
        };
        assert!(!plan.applied, "{command:?}");
        assert_eq!(
            plan.items[0].action,
            UpgradeAction::WouldReconcileCompletions,
            "{command:?}"
        );
        assert_eq!(plan.items[0].completions, None, "{command:?}");
        assert_eq!(world.fakes.tree.describe(), before_tree, "{command:?}");
        assert_eq!(world.rows(), before_rows, "{command:?}");
    }

    // Repeating the upgrade converges all scripts to the active version.
    let Outcome::Upgraded(retried) = run(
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
    assert!(retried.applied);
    assert_eq!(retried.items[0].action, UpgradeAction::Unchanged);
    assert_eq!(
        retried.items[0].completions,
        Some(CompletionsResult::Installed)
    );
    for (rel, shell) in [
        ("completions/zsh/_orbit", "zsh"),
        ("completions/bash/orbit.bash", "bash"),
        ("completions/fish/orbit.fish", "fish"),
    ] {
        assert_eq!(
            world.fakes.tree.file(&world.home.join(rel)).as_deref(),
            Some(format!("# orbit 0.60.0 {shell} completions\n").as_bytes()),
            "{rel}"
        );
    }

    // Retry via `upgrade --all --confirm` also converges, and never downgrades
    // when `latest` is older than the active version.
    world.publish("0.61.0");
    world.server.lock().unwrap().latest = String::from("0.61.0");
    world.runtime.state().interrupt_once("completions-bash");
    run(
        &world,
        Command::Upgrade {
            target: Target::All,
            confirm: true,
            dry_run: false,
        },
    )
    .unwrap_err();
    world.server.lock().unwrap().latest = String::from("0.60.0");
    let Outcome::Upgraded(all_retried) = run(
        &world,
        Command::Upgrade {
            target: Target::All,
            confirm: true,
            dry_run: false,
        },
    )
    .unwrap() else {
        panic!()
    };
    assert!(all_retried.applied);
    assert_eq!(
        linked(&world),
        Some(format!(
            "link {}",
            world.home.join("tools/orbit/0.61.0/orbit").display()
        ))
    );
    for (rel, shell) in [
        ("completions/zsh/_orbit", "zsh"),
        ("completions/bash/orbit.bash", "bash"),
        ("completions/fish/orbit.fish", "fish"),
    ] {
        assert_eq!(
            world.fakes.tree.file(&world.home.join(rel)).as_deref(),
            Some(format!("# orbit 0.61.0 {shell} completions\n").as_bytes()),
            "{rel}"
        );
    }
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
fn uninstall_preserves_unverified_content_on_first_run_and_retry() {
    for retry in [true, false] {
        let (world, _, fail_tree, _) = world_with_failing_removals();
        world.publish("0.60.0");
        install(&world, None).unwrap();
        let root = world.home.join("tools/orbit");
        if retry {
            fail_tree.store(true, Ordering::Relaxed);
            assert_eq!(confirmed_uninstall(&world).unwrap_err().code(), "io_error");
            fail_tree.store(false, Ordering::Relaxed);
        }
        let notes = root.join("0.60.0/notes");
        let tree = &world.fakes.tree;
        tree.put_file(&notes, b"mine", false);
        let before = tree.walk(&root, &[]).unwrap();
        let before_rows = world.rows();
        let Outcome::Uninstalled(plan) = run(
            &world,
            Command::Uninstall {
                tool: Tool::Orbit,
                confirm: false,
                dry_run: true,
            },
        )
        .unwrap() else {
            panic!()
        };
        assert_eq!(plan.kept, [root.join("0.60.0")]);
        assert_eq!(tree.walk(&root, &[]).unwrap(), before);
        assert_eq!(world.rows(), before_rows);
        let Outcome::Uninstalled(report) = confirmed_uninstall(&world).unwrap() else {
            panic!()
        };
        assert_eq!(report.kept, plan.kept);
        assert_eq!(
            tree.file(&notes).as_deref(),
            Some(&b"mine"[..]),
            "retry={retry}"
        );
        assert_eq!(tree.walk(&root, &[]).unwrap(), before);
        assert_eq!(world.rows(), "[]");
        assert_eq!(linked(&world), None);
        assert_eq!(
            tree.entry(&world.home.join("tools/.orbit.uninstalling"))
                .unwrap(),
            Entry::Missing
        );
    }
}

#[test]
fn altered_install_error_explains_recovery_and_reinstall_succeeds_after_moving_version() {
    let world = World::new();
    world.publish("0.60.0");
    install(&world, Some("0.60.0")).unwrap();

    let version = world.home.join("tools/orbit/0.60.0");
    world
        .fakes
        .tree
        .put_file(&version.join("orbit"), b"altered binary", true);
    let error = install(&world, Some("0.60.0")).unwrap_err();
    assert_eq!(error.code(), "tool_altered");
    assert_eq!(
        error.to_string(),
        format!(
            "orbit at {} no longer matches its receipt; after approval, run `constellation tool uninstall orbit --confirm`, inspect the retained version directory, then run `constellation tool install orbit`; if another installation remains on PATH after unlink, reinstall refuses with tool_external before resolving the version or checking that directory, so follow the tool_external remedy first; when no external installation remains, move the retained directory aside first only if the reinstall selects its version, because an install to another version directory leaves it in place",
            version.join("orbit").display()
        )
    );

    let Outcome::Uninstalled(report) = confirmed_uninstall(&world).unwrap() else {
        panic!()
    };
    assert_eq!(report.kept.as_slice(), std::slice::from_ref(&version));

    let aside = world.home.join("tools/orbit/retained-0.60.0");
    assert_eq!(
        world.fakes.tree.publish_dir(&version, &aside).unwrap(),
        Change::Created
    );
    assert_eq!(world.fakes.tree.entry(&version).unwrap(), Entry::Missing);
    assert_eq!(world.fakes.tree.entry(&aside).unwrap(), Entry::Dir);

    let Outcome::Installed(report) = install(&world, Some("0.60.0")).unwrap() else {
        panic!()
    };
    assert_eq!(report.path, version.join("orbit"));
    assert_eq!(
        linked(&world),
        Some(format!("link {}", version.join("orbit").display()))
    );
}

#[test]
fn a_retained_altered_version_blocks_only_a_reinstall_of_that_version() {
    let world = World::new();
    world.publish("0.60.0");
    install(&world, Some("0.60.0")).unwrap();
    let tree = &world.fakes.tree;
    let retained = world.home.join("tools/orbit/0.60.0");
    tree.put_file(&retained.join("orbit"), b"altered binary", true);
    confirmed_uninstall(&world).unwrap();
    let before = tree.walk(&retained, &[]).unwrap();

    let error = install(&world, Some("0.60.0")).unwrap_err();
    assert_eq!(error.code(), "path_occupied");
    assert_eq!(
        error.to_string(),
        format!(
            "{} is occupied and was kept. Inspect it before retrying",
            retained.display()
        )
    );
    assert_eq!(tree.walk(&retained, &[]).unwrap(), before);
    assert_eq!(linked(&world), None);

    world.publish("0.61.0");
    let Outcome::Installed(report) = install(&world, Some("0.61.0")).unwrap() else {
        panic!()
    };
    assert_eq!(report.result, InstallResult::Installed);
    assert_eq!(report.kept.as_slice(), std::slice::from_ref(&retained));
    let binary = world.home.join("tools/orbit/0.61.0/orbit");
    assert_eq!(linked(&world), Some(format!("link {}", binary.display())));
    assert_eq!(tree.walk(&retained, &[]).unwrap(), before);
}

#[test]
fn a_retained_altered_version_refuses_with_tool_external_while_an_external_install_remains() {
    let world = World::new();
    world.publish("0.60.0");
    world.publish("0.61.0");
    install(&world, Some("0.60.0")).unwrap();
    let npm = world
        .user_home
        .join(".npm-global/lib/node_modules/@orbit-tools/cli/bin/orbit");
    let link = world.path_dir.join("orbit");
    world.put_program(&npm, Some(&link), "orbit 0.58.0");
    let retained = world.home.join("tools/orbit/0.60.0");
    let tree = &world.fakes.tree;
    tree.put_file(&retained.join("orbit"), b"altered binary", true);

    let Outcome::Uninstalled(removed) = confirmed_uninstall(&world).unwrap() else {
        panic!()
    };
    assert_eq!(removed.kept.as_slice(), std::slice::from_ref(&retained));
    assert_eq!(linked(&world), None);

    let retained_before = tree.walk(&retained, &[]).unwrap();
    let external_before = tree.file(&npm).unwrap();
    let link_before = tree.entry(&link).unwrap();
    let downloads = world.downloads();

    for version in ["0.60.0", "0.61.0"] {
        let error = install(&world, Some(version)).unwrap_err();
        assert_eq!(error.code(), "tool_external", "{version}: {error}");
        assert!(
            error.to_string().contains("npm"),
            "{version}: expected external owner in error: {error}"
        );
        assert_eq!(
            tree.walk(&retained, &[]).unwrap(),
            retained_before,
            "{version}"
        );
        assert_eq!(
            tree.file(&npm).as_deref(),
            Some(external_before.as_slice()),
            "{version}"
        );
        assert_eq!(tree.entry(&link).unwrap(), link_before, "{version}");
        assert_eq!(linked(&world), None, "{version}");
    }
    assert_eq!(world.downloads(), downloads);
}

#[test]
fn uninstall_keeps_each_uncertain_version_and_removes_verified_siblings() {
    for change in [
        "altered",
        "oversized receipt",
        "missing receipt",
        "link",
        "partial inventory",
    ] {
        let world = World::new();
        for version in ["0.59.0", "0.60.0"] {
            world.publish(version);
            install(&world, Some(version)).unwrap();
        }
        let root = world.home.join("tools/orbit");
        let version = root.join("0.60.0");
        let receipt = version.join("receipt.json");
        let tree = &world.fakes.tree;
        match change {
            "altered" => tree.put_file(&version.join("orbit"), b"changed", true),
            "oversized receipt" => tree.put_file(&receipt, &vec![b'x'; 70_000], false),
            "missing receipt" => {
                tree.remove_file(&receipt).unwrap();
            }
            "link" => tree.put_link(&version.join("extra"), &world.user_home),
            "partial inventory" => {
                let mut value: serde_json::Value =
                    serde_json::from_slice(&tree.file(&receipt).unwrap()).unwrap();
                value.as_object_mut().unwrap().remove("tree");
                tree.put_file(&receipt, &serde_json::to_vec(&value).unwrap(), false);
            }
            _ => unreachable!(),
        }
        let alias = root.join("v0.60.0");
        tree.put_file(&alias.join("mine"), b"mine", false);
        let before = tree.walk(&version, &[]).unwrap();
        let Outcome::Uninstalled(report) = confirmed_uninstall(&world).unwrap() else {
            panic!()
        };
        assert_eq!(tree.walk(&version, &[]).unwrap(), before, "{change}");
        assert_eq!(tree.entry(&root.join("0.59.0")).unwrap(), Entry::Missing);
        assert_eq!(tree.file(&alias.join("mine")).unwrap(), b"mine");
        assert_eq!(report.kept, [version, alias], "{change}");
        assert_eq!(world.rows(), "[]");
        assert_eq!(linked(&world), None);
    }
}

#[cfg(unix)]
#[test]
fn uninstall_reports_the_parent_of_a_non_utf8_entry() {
    use std::os::unix::ffi::OsStrExt;
    let world = World::new();
    world.publish("0.60.0");
    install(&world, None).unwrap();
    let root = world.home.join("tools/orbit");
    let tree = &world.fakes.tree;
    let note = root.join(std::ffi::OsStr::from_bytes(b"note-\xff"));
    tree.put_file(&note, b"mine", false);
    for dry_run in [true, false] {
        let Outcome::Uninstalled(report) = run(
            &world,
            Command::Uninstall {
                tool: Tool::Orbit,
                confirm: !dry_run,
                dry_run,
            },
        )
        .unwrap() else {
            panic!()
        };
        assert_eq!(report.kept, std::slice::from_ref(&root));
        assert_eq!(tree.file(&note).unwrap(), b"mine");
    }
    assert_eq!(tree.entry(&root.join("0.60.0")).unwrap(), Entry::Missing);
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
    for rel in [
        "completions/zsh/_orbit",
        "completions/bash/orbit.bash",
        "completions/fish/orbit.fish",
    ] {
        assert!(
            world.fakes.tree.file(&world.home.join(rel)).is_none(),
            "{rel} remained after uninstall"
        );
    }
    assert_eq!(world.rows(), "[]");
}

#[test]
fn interrupted_uninstall_retries_completion_cleanup_without_touching_external_files() {
    for legacy in [false, true] {
        let world = World::new();
        world.publish("0.60.0");
        install(&world, None).unwrap();
        let external = world.path_dir.join("orbit");
        world.put_program(&external, None, "orbit 0.58.0");
        let unrelated = world.home.join("completions/zsh/_other");
        world.fakes.tree.put_file(&unrelated, b"other", false);

        // A non-file at the first completion path makes removal fail. It models
        // a transient removal error at the real file-tree boundary.
        let zsh = world.home.join("completions/zsh/_orbit");
        world.fakes.tree.put_link(&zsh, &external);
        let command = |confirm, dry_run| Command::Uninstall {
            tool: Tool::Orbit,
            confirm,
            dry_run,
        };
        assert!(run(&world, command(true, false)).is_err());
        assert_ne!(world.rows(), "[]");
        assert!(linked(&world).is_some());

        // Recreate the state left by an older uninstall that removed the link and
        // tree before failing. An external install can take the vacated link.
        if legacy {
            world
                .fakes
                .tree
                .remove_link(&world.home.join("bin/orbit"))
                .unwrap();
            world
                .fakes
                .tree
                .remove_tree(&world.home.join("tools/orbit"))
                .unwrap();
            world
                .fakes
                .tree
                .put_link(&world.home.join("bin/orbit"), &external);
        }
        // Clear the failure and plan before applying the retry.
        world.fakes.tree.put_file(&zsh, b"old completion", false);
        let before_tree = world.fakes.tree.describe();
        let before_rows = world.rows();
        for confirm in [false, true] {
            let Outcome::Uninstalled(plan) = run(&world, command(confirm, true)).unwrap() else {
                panic!()
            };
            assert!(plan.dry_run);
            assert!(plan.removed);
            assert_eq!(world.fakes.tree.describe(), before_tree);
            assert_eq!(world.rows(), before_rows);
        }
        let Outcome::Uninstalled(report) = run(&world, command(true, false)).unwrap() else {
            panic!()
        };
        assert!(report.removed);
        assert_eq!(world.rows(), "[]");
        for rel in [
            "completions/zsh/_orbit",
            "completions/bash/orbit.bash",
            "completions/fish/orbit.fish",
        ] {
            assert!(
                world.fakes.tree.file(&world.home.join(rel)).is_none(),
                "{rel}"
            );
        }
        assert_eq!(
            world.fakes.tree.file(&unrelated).as_deref(),
            Some(b"other".as_slice())
        );
        assert_eq!(
            world.fakes.tree.file(&external).as_deref(),
            Some(b"#!/bin/sh\n".as_slice())
        );
        if legacy {
            assert_eq!(linked(&world), Some(format!("link {}", external.display())));
        } else {
            assert_eq!(linked(&world), None);
        }
    }
}

#[test]
fn stale_registry_row_does_not_authorize_removing_a_surviving_tree() {
    let world = World::new();
    world.publish("0.60.0");
    install(&world, None).unwrap();
    let external = world.path_dir.join("orbit");
    world.put_program(&external, None, "orbit 0.58.0");
    world
        .fakes
        .tree
        .put_link(&world.home.join("bin/orbit"), &external);
    let before_tree = world.fakes.tree.describe();
    let before_rows = world.rows();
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
    assert!(!report.removed);
    assert_eq!(world.fakes.tree.describe(), before_tree);
    assert_eq!(world.rows(), before_rows);
}

#[test]
fn uninstall_unlink_failure_keeps_command_runnable_until_cleared() {
    let (world, fail_unlink) = world_with_failing_unlink();

    world.publish("0.60.0");
    install(&world, None).unwrap();
    let data_dir = world.user_home.join(".orbit");
    world
        .fakes
        .tree
        .put_file(&data_dir.join("config.toml"), b"", false);
    let unrelated = world.home.join("completions/zsh/_other");
    world.fakes.tree.put_file(&unrelated, b"other", false);

    let binary = world.home.join("tools/orbit/0.60.0/orbit");
    let before_rows = world.rows();
    fail_unlink.store(true, Ordering::Relaxed);

    let err = run(
        &world,
        Command::Uninstall {
            tool: Tool::Orbit,
            confirm: true,
            dry_run: false,
        },
    )
    .unwrap_err();
    assert_eq!(err.code(), "io_error");
    assert_eq!(linked(&world), Some(format!("link {}", binary.display())));
    assert_eq!(
        world
            .fakes
            .tree
            .programs(&[world.home.join("bin")], "orbit")
            .into_iter()
            .map(|program| program.resolved)
            .collect::<Vec<_>>(),
        vec![binary.clone()]
    );
    let Outcome::Shown(status) = run(&world, Command::Show { tool: Tool::Orbit }).unwrap() else {
        panic!()
    };
    assert_eq!(status.state, ToolState::Ready);
    assert_eq!(status.source, Some(Source::Managed));
    assert_eq!(
        status.version.as_ref().map(ToString::to_string).as_deref(),
        Some("0.60.0")
    );
    assert_eq!(
        status
            .managed
            .as_ref()
            .map(|managed| (managed.altered, managed.runs)),
        Some((false, true))
    );
    let Outcome::Installed(reinstall) = install(&world, Some("0.60.0")).unwrap() else {
        panic!()
    };
    assert_eq!(reinstall.result, InstallResult::Unchanged);
    assert_eq!(world.rows(), before_rows);

    // Once the unlink failure clears, confirmed uninstall finishes cleanup
    // while leaving the tool's own data directory and unrelated files intact.
    fail_unlink.store(false, Ordering::Relaxed);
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
    assert_eq!(report.data_dir.as_deref(), Some(data_dir.as_path()));
    assert_eq!(linked(&world), None);
    assert!(
        !world
            .fakes
            .tree
            .describe()
            .keys()
            .any(|path| path.starts_with(world.home.join("tools/orbit")))
    );
    for rel in [
        "completions/zsh/_orbit",
        "completions/bash/orbit.bash",
        "completions/fish/orbit.fish",
    ] {
        assert!(
            world.fakes.tree.file(&world.home.join(rel)).is_none(),
            "{rel}"
        );
    }
    assert_eq!(world.rows(), "[]");
    assert_eq!(
        world
            .fakes
            .tree
            .file(&data_dir.join("config.toml"))
            .as_deref(),
        Some(b"".as_slice())
    );
    assert_eq!(
        world.fakes.tree.file(&unrelated).as_deref(),
        Some(b"other".as_slice())
    );
}

#[test]
fn uninstall_after_unlink_failure_leaves_replacement_external_link_intact() {
    let (world, fail_unlink) = world_with_failing_unlink();

    world.publish("0.60.0");
    install(&world, None).unwrap();
    fail_unlink.store(true, Ordering::Relaxed);
    assert!(
        run(
            &world,
            Command::Uninstall {
                tool: Tool::Orbit,
                confirm: true,
                dry_run: false,
            },
        )
        .is_err()
    );
    fail_unlink.store(false, Ordering::Relaxed);

    let external = world.path_dir.join("orbit");
    world.put_program(&external, None, "orbit 0.58.0");
    world
        .fakes
        .tree
        .put_link(&world.home.join("bin/orbit"), &external);
    let before_tree = world.fakes.tree.describe();
    let before_rows = world.rows();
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
    assert!(!report.removed);
    assert_eq!(world.fakes.tree.describe(), before_tree);
    assert_eq!(world.rows(), before_rows);
}

fn confirmed_uninstall(world: &World) -> Result<Outcome, Error> {
    run(
        world,
        Command::Uninstall {
            tool: Tool::Orbit,
            confirm: true,
            dry_run: false,
        },
    )
}

#[test]
fn uninstall_resumes_after_tree_removal_fails_once_the_link_is_gone() {
    for replacement in [false, true] {
        let (world, _fail_unlink, fail_tree, _fail_marker) = world_with_failing_removals();
        world.publish("0.60.0");
        install(&world, None).unwrap();
        let data_dir = world.user_home.join(".orbit");
        world
            .fakes
            .tree
            .put_file(&data_dir.join("config.toml"), b"", false);
        let unrelated = world.home.join("completions/zsh/_other");
        world.fakes.tree.put_file(&unrelated, b"other", false);

        fail_tree.store(true, Ordering::Relaxed);
        let err = confirmed_uninstall(&world).unwrap_err();
        assert_eq!(err.code(), "io_error");
        assert_eq!(linked(&world), None);
        assert_ne!(world.rows(), "[]");
        assert!(
            world
                .fakes
                .tree
                .describe()
                .keys()
                .any(|path| path.starts_with(world.home.join("tools/orbit/0.60.0")))
        );

        let external = world.path_dir.join("orbit");
        if replacement {
            world.put_program(&external, None, "orbit 0.58.0");
            world
                .fakes
                .tree
                .put_link(&world.home.join("bin/orbit"), &external);
        }
        fail_tree.store(false, Ordering::Relaxed);
        let Outcome::Uninstalled(report) = confirmed_uninstall(&world).unwrap() else {
            panic!()
        };
        assert!(report.removed);
        assert_eq!(world.rows(), "[]");
        assert!(
            !world
                .fakes
                .tree
                .describe()
                .keys()
                .any(|path| path.starts_with(world.home.join("tools/orbit"))
                    || path.starts_with(world.home.join("tools/.orbit.uninstalling")))
        );
        for rel in [
            "completions/zsh/_orbit",
            "completions/bash/orbit.bash",
            "completions/fish/orbit.fish",
        ] {
            assert!(
                world.fakes.tree.file(&world.home.join(rel)).is_none(),
                "{rel}"
            );
        }
        assert_eq!(
            world.fakes.tree.file(&unrelated).as_deref(),
            Some(b"other".as_slice())
        );
        assert_eq!(
            world
                .fakes
                .tree
                .file(&data_dir.join("config.toml"))
                .as_deref(),
            Some(b"".as_slice())
        );
        if replacement {
            assert_eq!(linked(&world), Some(format!("link {}", external.display())));
        } else {
            assert_eq!(linked(&world), None);
        }
    }
}

#[test]
fn stale_registry_row_without_a_link_does_not_authorize_removing_a_surviving_tree() {
    let world = World::new();
    world.publish("0.60.0");
    install(&world, None).unwrap();
    world
        .fakes
        .tree
        .remove_link(&world.home.join("bin/orbit"))
        .unwrap();
    let before_tree = world.fakes.tree.describe();
    let before_rows = world.rows();
    let Outcome::Uninstalled(report) = confirmed_uninstall(&world).unwrap() else {
        panic!()
    };
    assert!(!report.removed);
    assert_eq!(world.fakes.tree.describe(), before_tree);
    assert_eq!(world.rows(), before_rows);
}

#[test]
fn uninstall_resumes_after_registry_checkpoint_and_tree_removal_failures() {
    for stale_row in [false, true] {
        for replacement in [false, true] {
            let (world, _fail_unlink, fail_tree, _fail_marker) = world_with_failing_removals();
            if stale_row {
                world.publish("0.59.0");
                install(&world, Some("0.59.0")).unwrap();
            }
            world.publish("0.60.0");
            world.runtime.state().interrupt_once("registry");
            if stale_row {
                let err = run(
                    &world,
                    Command::Upgrade {
                        target: Target::One(Tool::Orbit),
                        confirm: false,
                        dry_run: false,
                    },
                )
                .unwrap_err();
                assert_eq!(err.code(), "interrupted_step");
                assert!(world.rows().contains("0.59.0"));
                assert!(!world.rows().contains("0.60.0"));
            } else {
                let err = install(&world, None).unwrap_err();
                assert_eq!(err.code(), "interrupted_step");
                assert_eq!(world.rows(), "[]");
            }
            let published = world.home.join("tools/orbit/0.60.0/orbit");
            assert_eq!(
                linked(&world),
                Some(format!("link {}", published.display()))
            );

            let data_dir = world.user_home.join(".orbit");
            world
                .fakes
                .tree
                .put_file(&data_dir.join("config.toml"), b"", false);
            let unrelated = world.home.join("completions/zsh/_other");
            world.fakes.tree.put_file(&unrelated, b"other", false);

            fail_tree.store(true, Ordering::Relaxed);
            let err = confirmed_uninstall(&world).unwrap_err();
            assert_eq!(err.code(), "io_error");
            assert_eq!(linked(&world), None);
            assert_eq!(
                world
                    .fakes
                    .tree
                    .file(&world.home.join("tools/.orbit.uninstalling"))
                    .as_deref(),
                Some(b"0.60.0".as_slice())
            );
            assert!(
                world
                    .fakes
                    .tree
                    .describe()
                    .keys()
                    .any(|path| path.starts_with(world.home.join("tools/orbit/0.60.0")))
            );
            if stale_row {
                assert!(
                    world
                        .fakes
                        .tree
                        .describe()
                        .keys()
                        .any(|path| path.starts_with(world.home.join("tools/orbit/0.59.0")))
                );
            }

            let external = world.path_dir.join("orbit");
            if replacement {
                world.put_program(&external, None, "orbit 0.58.0");
                world
                    .fakes
                    .tree
                    .put_link(&world.home.join("bin/orbit"), &external);
            }
            fail_tree.store(false, Ordering::Relaxed);

            let before_tree = world.fakes.tree.describe();
            let before_rows = world.rows();
            let Outcome::Uninstalled(plan) = run(
                &world,
                Command::Uninstall {
                    tool: Tool::Orbit,
                    confirm: false,
                    dry_run: true,
                },
            )
            .unwrap() else {
                panic!()
            };
            assert!(plan.dry_run);
            assert!(plan.removed);
            assert_eq!(plan.version.as_deref(), Some("0.60.0"));
            assert_eq!(world.fakes.tree.describe(), before_tree);
            assert_eq!(world.rows(), before_rows);

            let Outcome::Uninstalled(report) = confirmed_uninstall(&world).unwrap() else {
                panic!()
            };
            assert!(report.removed);
            assert_eq!(report.version.as_deref(), Some("0.60.0"));
            assert_eq!(world.rows(), "[]");
            assert!(
                !world
                    .fakes
                    .tree
                    .describe()
                    .keys()
                    .any(|path| path.starts_with(world.home.join("tools/orbit"))
                        || path.starts_with(world.home.join("tools/.orbit.uninstalling")))
            );
            for rel in [
                "completions/zsh/_orbit",
                "completions/bash/orbit.bash",
                "completions/fish/orbit.fish",
            ] {
                assert!(
                    world.fakes.tree.file(&world.home.join(rel)).is_none(),
                    "{rel}"
                );
            }
            assert_eq!(
                world.fakes.tree.file(&unrelated).as_deref(),
                Some(b"other".as_slice())
            );
            assert_eq!(
                world
                    .fakes
                    .tree
                    .file(&data_dir.join("config.toml"))
                    .as_deref(),
                Some(b"".as_slice())
            );
            if replacement {
                assert_eq!(linked(&world), Some(format!("link {}", external.display())));
            } else {
                assert_eq!(linked(&world), None);
            }
        }
    }
}

#[test]
fn invalid_uninstall_marker_leaves_surviving_tree_and_external_link_alone() {
    for replacement in [false, true] {
        for marker_kind in ["empty", "garbage", "prefixed", "symlink"] {
            let world = World::new();
            world.publish("0.60.0");
            install(&world, None).unwrap();
            let external = world.path_dir.join("orbit");
            if replacement {
                world.put_program(&external, None, "orbit 0.58.0");
                world
                    .fakes
                    .tree
                    .put_link(&world.home.join("bin/orbit"), &external);
            } else {
                world
                    .fakes
                    .tree
                    .remove_link(&world.home.join("bin/orbit"))
                    .unwrap();
            }
            let marker = world.home.join("tools/.orbit.uninstalling");
            match marker_kind {
                "empty" => world.fakes.tree.put_file(&marker, b"  \n", false),
                "garbage" => world.fakes.tree.put_file(&marker, b"not-a-version", false),
                "prefixed" => world.fakes.tree.put_file(&marker, b"v0.60.0", false),
                _ => world
                    .fakes
                    .tree
                    .put_link(&marker, &world.home.join("tools/orbit/0.60.0/orbit")),
            }
            let before_tree = world.fakes.tree.describe();
            let before_rows = world.rows();
            let Outcome::Uninstalled(report) = confirmed_uninstall(&world).unwrap() else {
                panic!()
            };
            assert!(!report.removed, "{marker_kind}");
            assert_eq!(world.fakes.tree.describe(), before_tree, "{marker_kind}");
            assert_eq!(world.rows(), before_rows, "{marker_kind}");
        }
    }
}

#[test]
fn uninstall_retry_retires_a_marker_whose_removal_failed_after_the_binary_and_row_were_gone() {
    let (world, _fail_unlink, _fail_tree, fail_marker) = world_with_failing_removals();
    world.publish("0.60.0");
    install(&world, None).unwrap();
    let data_dir = world.user_home.join(".orbit");
    world
        .fakes
        .tree
        .put_file(&data_dir.join("config.toml"), b"", false);
    let unrelated = world.home.join("completions/zsh/_other");
    world.fakes.tree.put_file(&unrelated, b"other", false);
    let marker = world.home.join("tools/.orbit.uninstalling");

    fail_marker.store(true, Ordering::Relaxed);
    let err = confirmed_uninstall(&world).unwrap_err();
    assert_eq!(err.code(), "io_error");
    // The link, tree and row are gone; only the marker remains.
    assert_eq!(linked(&world), None);
    assert_eq!(world.rows(), "[]");
    assert!(
        !world
            .fakes
            .tree
            .describe()
            .keys()
            .any(|path| path.starts_with(world.home.join("tools/orbit")))
    );
    assert_eq!(
        world.fakes.tree.file(&marker).as_deref(),
        Some(b"0.60.0".as_slice())
    );

    // A replacement external link appears before the retry.
    let external = world.path_dir.join("orbit");
    world.put_program(&external, None, "orbit 0.58.0");
    world
        .fakes
        .tree
        .put_link(&world.home.join("bin/orbit"), &external);

    fail_marker.store(false, Ordering::Relaxed);
    let Outcome::Uninstalled(report) = confirmed_uninstall(&world).unwrap() else {
        panic!()
    };
    assert!(report.removed);
    assert_eq!(
        report.version.as_ref().map(ToString::to_string).as_deref(),
        Some("0.60.0")
    );
    assert!(world.fakes.tree.file(&marker).is_none());
    assert_eq!(linked(&world), Some(format!("link {}", external.display())));
    assert_eq!(world.rows(), "[]");
    assert_eq!(
        world
            .fakes
            .tree
            .file(&data_dir.join("config.toml"))
            .as_deref(),
        Some(b"".as_slice())
    );
    assert_eq!(
        world.fakes.tree.file(&unrelated).as_deref(),
        Some(b"other".as_slice())
    );
}

#[test]
fn a_marker_left_by_a_finished_uninstall_does_not_authorize_removing_a_later_install() {
    let (world, _fail_unlink, _fail_tree, fail_marker) = world_with_failing_removals();
    world.publish("0.60.0");
    install(&world, None).unwrap();
    fail_marker.store(true, Ordering::Relaxed);
    assert_eq!(confirmed_uninstall(&world).unwrap_err().code(), "io_error");
    fail_marker.store(false, Ordering::Relaxed);

    // A later install writes its tree, then stops before the link switch.
    world.publish("0.61.0");
    world.runtime.state().interrupt_once("link");
    let err = install(&world, Some("0.61.0")).unwrap_err();
    assert_eq!(err.code(), "interrupted_step");
    assert!(
        world
            .fakes
            .tree
            .file(&world.home.join("tools/orbit/0.61.0/orbit"))
            .is_some()
    );
    let before_tree = world.fakes.tree.describe();
    let before_rows = world.rows();

    let Outcome::Uninstalled(report) = confirmed_uninstall(&world).unwrap() else {
        panic!()
    };
    assert!(!report.removed);
    assert_eq!(world.fakes.tree.describe(), before_tree);
    assert_eq!(world.rows(), before_rows);
}

#[test]
fn install_skips_and_reports_completions_when_tool_version_lacks_command() {
    let world = World::new();
    world.publish("0.59.0");
    world
        .server
        .lock()
        .unwrap()
        .no_completions
        .push(String::from("0.59.0"));
    let Outcome::Installed(report) = install(&world, Some("0.59.0")).unwrap() else {
        panic!()
    };
    assert_eq!(report.result, InstallResult::Installed);
    assert!(
        matches!(report.completions, Some(CompletionsResult::Skipped { .. })),
        "{report:?}"
    );
    for rel in [
        "completions/zsh/_orbit",
        "completions/bash/orbit.bash",
        "completions/fish/orbit.fish",
    ] {
        assert!(world.fakes.tree.file(&world.home.join(rel)).is_none());
    }

    // Upgrading to a version with completions writes them; rolling back to a
    // version without completions removes the stale scripts and skips cleanly.
    world.publish("0.60.0");
    let Outcome::Upgraded(upgraded) = run(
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
    assert_eq!(
        upgraded.items[0].completions,
        Some(CompletionsResult::Installed)
    );
    assert!(
        world
            .fakes
            .tree
            .file(&world.home.join("completions/zsh/_orbit"))
            .is_some()
    );

    let Outcome::Installed(rollback) = install(&world, Some("0.59.0")).unwrap() else {
        panic!()
    };
    assert_eq!(rollback.result, InstallResult::Relinked);
    assert!(matches!(
        rollback.completions,
        Some(CompletionsResult::Skipped { .. })
    ));
    for rel in [
        "completions/zsh/_orbit",
        "completions/bash/orbit.bash",
        "completions/fish/orbit.fish",
    ] {
        assert!(world.fakes.tree.file(&world.home.join(rel)).is_none());
    }
}

#[test]
fn an_unfinished_uninstall_survives_a_failed_download_but_not_a_failed_placement() {
    for (failure, resumable) in [("signature", true), ("publish", false)] {
        let (world, _fail_unlink, fail_tree, _fail_marker) = world_with_failing_removals();
        world.publish("0.60.0");
        install(&world, None).unwrap();
        fail_tree.store(true, Ordering::Relaxed);
        assert_eq!(confirmed_uninstall(&world).unwrap_err().code(), "io_error");
        fail_tree.store(false, Ordering::Relaxed);

        world.publish("0.61.0");
        let code = if resumable {
            world.tamper("0.61.0", "orbit-checksums.txt.sig");
            "signature_invalid"
        } else {
            world.runtime.state().interrupt_once(failure);
            "interrupted_step"
        };
        assert_eq!(
            install(&world, Some("0.61.0")).unwrap_err().code(),
            code,
            "{failure}"
        );
        let root = world.home.join("tools/orbit");
        let marker = world.home.join("tools/.orbit.uninstalling");
        assert_eq!(
            world.fakes.tree.file(&marker).is_some(),
            resumable,
            "{failure}"
        );

        let Outcome::Uninstalled(report) = confirmed_uninstall(&world).unwrap() else {
            panic!()
        };
        assert_eq!(report.removed, resumable, "{failure}");
        if !resumable {
            assert_eq!(report.kept, std::slice::from_ref(&root));
            assert_ne!(world.rows(), "[]");
            // Installing again makes the tool removable.
            install(&world, Some("0.61.0")).unwrap();
            confirmed_uninstall(&world).unwrap();
        }
        assert_eq!(world.rows(), "[]", "{failure}");
        assert_eq!(world.fakes.tree.entry(&root).unwrap(), Entry::Missing);
    }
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

#[test]
fn an_external_install_is_upgraded_from_a_source_of_this_project() {
    let cargo = |tool: Tool| {
        (
            String::from("make -C <checkout> install INSTALL_BIN_DIR=\"$HOME/.cargo/bin\""),
            Some(format!(
                "<checkout> is your clone of https://github.com/constellation-works/{tool}"
            )),
        )
    };
    let brew = |tool: Tool| match tool {
        Tool::Orbit => (
            String::from("brew upgrade constellation-works/tap/orbit"),
            None,
        ),
        Tool::Canon | Tool::Scribe | Tool::Formation => (
            String::from("brew upgrade <formula>"),
            Some(format!("constellation-works publishes none for {tool}")),
        ),
    };
    for tool in [Tool::Orbit, Tool::Canon, Tool::Scribe, Tool::Formation] {
        let world = World::new();
        let cargo_bin = world.user_home.join(".cargo/bin").join(tool.name());
        let cellar = PathBuf::from("/opt/homebrew/Cellar/tool/1.0.0/bin").join(tool.name());
        for (program, owner, (command, note)) in [
            (cargo_bin, "cargo", cargo(tool)),
            (cellar, "homebrew", brew(tool)),
        ] {
            let link = world.path_dir.join(tool.name());
            world.put_program(&program, Some(&link), &format!("{tool} 0.5.0"));
            let plan = Command::Upgrade {
                target: Target::All,
                confirm: false,
                dry_run: true,
            };
            let Outcome::Upgraded(report) = run(&world, plan).unwrap() else {
                panic!()
            };
            let item = report.items.iter().find(|item| item.tool == tool).unwrap();
            assert_eq!(
                item.action,
                UpgradeAction::SkippedExternal {
                    owner,
                    command,
                    note,
                },
                "{tool} from {owner}"
            );
        }
    }
}

#[test]
fn orbit_from_homebrew_is_removed_by_its_full_formula_name() {
    let world = World::new();
    let cellar = PathBuf::from("/opt/homebrew/Cellar/orbit/1.0.0/bin/orbit");
    world.put_program(&cellar, Some(&world.path_dir.join("orbit")), "orbit 0.5.0");

    let refusal = run(
        &world,
        Command::Uninstall {
            tool: Tool::Orbit,
            confirm: true,
            dry_run: false,
        },
    )
    .unwrap_err()
    .to_string();

    assert!(
        refusal.ends_with("run `brew uninstall constellation-works/tap/orbit`"),
        "{refusal}"
    );
}

fn refused_text_names_owner(text: &str) -> bool {
    text.contains("npm") && text.contains("npm install --global @orbit-tools/cli@latest")
}

#[test]
fn signed_binaries_install_and_upgrade_without_an_archive() {
    for tool in [Tool::Canon, Tool::Scribe, Tool::Formation] {
        let world = World::new();
        world.publish_binary(tool, "0.59.0");
        world.publish_binary(tool, "0.60.0");
        let Outcome::Installed(report) = run(
            &world,
            Command::Install {
                tool,
                version: Some(Version::from_str("0.59.0").unwrap()),
                dry_run: false,
            },
        )
        .unwrap() else {
            panic!()
        };
        assert_eq!(report.verified_by.as_deref(), Some("fake-release-key"));
        let Outcome::Upgraded(upgrade) = run(
            &world,
            Command::Upgrade {
                target: Target::One(tool),
                confirm: false,
                dry_run: false,
            },
        )
        .unwrap() else {
            panic!()
        };
        assert_eq!(upgrade.items[0].action, UpgradeAction::Upgraded);
        let dir = world.home.join(format!("tools/{tool}/0.60.0"));
        let binary = dir.join(tool.name());
        let tree = &world.fakes.tree;
        assert_eq!(
            tree.entry(&binary).unwrap(),
            Entry::File { executable: true }
        );
        assert_eq!(
            tree.file(&binary).unwrap(),
            format!("{tool} 0.60.0 binary").as_bytes()
        );
        assert_eq!(
            tree.describe()[&world.home.join(format!("bin/{tool}"))],
            format!("link {}", binary.display())
        );
        let receipt: serde_json::Value =
            serde_json::from_slice(&tree.file(&dir.join("receipt.json")).unwrap()).unwrap();
        assert_eq!(receipt["verified"], "signature");
        assert_eq!(receipt["key"], "fake-release-key");
        let target = world.runtime.state().machine().target().unwrap();
        assert_eq!(
            receipt["source_url"],
            format!(
                "https://github.com/constellation-works/{tool}/releases/download/v0.60.0/{tool}-{target}"
            )
        );
    }
}

#[test]
fn altered_lists_and_binaries_are_refused_before_execution_or_linking() {
    for tool in [Tool::Canon, Tool::Scribe, Tool::Formation] {
        let world = World::new();
        let target = world.runtime.state().machine().target().unwrap();
        world.publish_binary(tool, "0.59.0");
        run(
            &world,
            Command::Install {
                tool,
                version: Some(Version::from_str("0.59.0").unwrap()),
                dry_run: false,
            },
        )
        .unwrap();
        let rows = world.rows();
        let before = relative_tree(&world);
        let candidate = world.home.join(format!("tools/{tool}/0.60.0"));
        for (file, code) in [
            (format!("{tool}-checksums.txt"), "signature_invalid"),
            (format!("{tool}-{target}"), "checksum_mismatch"),
        ] {
            world.publish_binary(tool, "0.60.0");
            world.tamper("0.60.0", &file);
            let err = run(
                &world,
                Command::Install {
                    tool,
                    version: None,
                    dry_run: false,
                },
            )
            .unwrap_err();
            assert_eq!(err.code(), code, "{file}: {err}");
            assert!(
                !world
                    .calls()
                    .iter()
                    .any(|call| Path::new(&call.program).starts_with(&candidate))
            );
            assert_eq!(world.rows(), rows);
            assert_eq!(relative_tree(&world), before);
        }
    }
}

#[test]
fn a_failed_standalone_placement_publishes_nothing_and_retries_cleanly() {
    for tool in [Tool::Canon, Tool::Scribe, Tool::Formation] {
        for failed in ["write", "publish"] {
            let case = format!("{tool}: failed {failed}");
            let world = World::new();
            world.publish_binary(tool, "0.59.0");
            run(
                &world,
                Command::Install {
                    tool,
                    version: Some(Version::from_str("0.59.0").unwrap()),
                    dry_run: false,
                },
            )
            .unwrap();
            world.publish_binary(tool, "0.60.0");
            let tree = &world.fakes.tree;
            let tool_dir = world.home.join(format!("tools/{tool}"));
            tree.put_file(&tool_dir.join("notes"), b"not the installer's", false);
            let before = relative_tree(&world);
            let rows = world.rows();
            let command = || Command::Install {
                tool,
                version: Some(Version::from_str("0.60.0").unwrap()),
                dry_run: false,
            };

            let code = if failed == "write" {
                tree.tear_next_materialize();
                "io_error"
            } else {
                world.runtime.state().interrupt_once("publish");
                "interrupted_step"
            };
            let err = run(&world, command()).unwrap_err();
            assert_eq!(err.code(), code, "{case}: {err}");
            // The link, receipts, other files, version directories and
            // staging are all as they were.
            assert_eq!(relative_tree(&world), before, "{case}");
            assert_eq!(world.rows(), rows, "{case}: the registry changed");

            // A process killed while writing leaves its stage behind.
            tree.put_file(
                &tool_dir.join(".incoming/stage").join(tool.name()),
                b"torn",
                true,
            );
            let Outcome::Installed(report) = run(&world, command()).unwrap() else {
                panic!()
            };
            assert_eq!(report.result, InstallResult::Installed, "{case}");
            let binary = tool_dir.join("0.60.0").join(tool.name());
            assert_eq!(
                tree.file(&binary).unwrap(),
                format!("{tool} 0.60.0 binary").as_bytes(),
                "{case}"
            );
            assert_eq!(
                tree.describe()[&world.home.join(format!("bin/{tool}"))],
                format!("link {}", binary.display()),
                "{case}"
            );
            assert_eq!(
                tree.file(&tool_dir.join("notes")).unwrap(),
                b"not the installer's",
                "{case}"
            );
            assert_eq!(report.kept, [tool_dir.join(".incoming")], "{case}");
            assert_eq!(
                tree.file(&tool_dir.join(".incoming/stage").join(tool.name()))
                    .unwrap(),
                b"torn",
                "{case}"
            );
        }
    }
}

#[test]
fn a_file_at_a_standalone_version_directory_is_refused_and_kept() {
    let world = World::new();
    world.publish_binary(Tool::Canon, "0.60.0");
    let occupied = world.home.join("tools/canon/0.60.0");
    world.fakes.tree.put_file(&occupied, b"mine", false);
    let err = run(
        &world,
        Command::Install {
            tool: Tool::Canon,
            version: Some(Version::from_str("0.60.0").unwrap()),
            dry_run: false,
        },
    )
    .unwrap_err();
    assert_eq!(err.code(), "path_occupied", "{err}");
    assert_eq!(world.fakes.tree.file(&occupied).unwrap(), b"mine");
    assert!(
        !world
            .fakes
            .tree
            .describe()
            .contains_key(&world.home.join("bin/canon"))
    );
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

/// Child-side probe. The competing guard stays held until the mutation
/// returns, so the result cannot depend on when the worker is scheduled.
fn lock_probe(bypass: bool) {
    for command in mutations() {
        let mut world = World::new();
        world.publish("0.60.0");
        install(&world, Some("0.60.0")).unwrap();
        world.publish("0.61.0");
        world.server.lock().unwrap().latest = String::from("0.61.0");
        let store = constellation_store::Store::open(&world.home)
            .with_test_lock_wait(Duration::from_millis(100));
        let store = if bypass {
            store.with_test_bypassed_tool_lock()
        } else {
            store
        };
        let host = constellation_core::host::Host::new(
            store,
            world.runtime.state().machine().clone(),
            world.fakes.ports(),
        );
        world.runtime = constellation_core::Runtime::new(&world.home, host);
        let before_tree = world.fakes.tree.describe();
        let before_rows = world.rows();
        let guard = cw_fs::Lock::acquire(
            &world.home.join("tool-orbit.lock"),
            "test holder",
            Duration::from_secs(1),
        )
        .unwrap();
        let label = format!("{command:?}");
        let after_release = command.clone();
        // Separate threads avoid the lock library's same-thread reentrancy check.
        let result =
            std::thread::scope(|scope| scope.spawn(|| run(&world, command)).join().unwrap());
        let mut violations = Vec::new();
        if result.as_ref().err().map(Error::code) != Some("store_locked") {
            violations.push("mutation did not refuse the held lock");
        }
        if world.fakes.tree.describe() != before_tree {
            violations.push("file tree changed");
        }
        if world.rows() != before_rows {
            violations.push("registry changed");
        }
        if bypass {
            assert_eq!(
                violations,
                [
                    "mutation did not refuse the held lock",
                    "file tree changed",
                    "registry changed"
                ],
                "{label}: {result:?}"
            );
        } else {
            assert!(violations.is_empty(), "{label}: {violations:?}: {result:?}");
        }
        drop(guard);
        if !bypass {
            run(&world, after_release).unwrap();
        }
    }
}

/// Starts a long sleeper in the child's process group and records its id.
/// Written then renamed, so a parent never reads half a number.
fn start_grandchild() {
    // Keep the grandchild alive through the polite SIGTERM so the supervisor
    // must verify the final SIGKILL sweep. On macOS, signaling a process group
    // containing only its exited, unreaped leader can return EPERM even when
    // no child remains, which makes `Outcome::swept` unverified.
    let pid = Process::new("sh")
        .args(["-c", "trap '' TERM; exec sleep 30"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap()
        .id();
    let dir = std::env::temp_dir();
    std::fs::write(dir.join("grandchild.tmp"), pid.to_string()).unwrap();
    std::fs::rename(dir.join("grandchild.tmp"), dir.join(GRANDCHILD_PID)).unwrap();
}

/// This entry point is only invoked by the parent test in a disposable child.
#[test]
fn lock_probe_child() {
    match std::env::var("CONSTELLATION_LOCK_PROBE").as_deref() {
        Ok("real") => lock_probe(false),
        Ok("bypass") => lock_probe(true),
        Ok("hang") => {
            start_grandchild();
            std::thread::scope(|scope| {
                scope.spawn(std::thread::park);
            });
        }
        // Exits cleanly and leaves its grandchild behind.
        Ok("leak") => start_grandchild(),
        _ => {}
    }
}

/// Runs the probe child under the kit's supervisor: its own process group, a
/// deadline, SIGTERM then a bounded grace then SIGKILL, a sweep of the group
/// and a reap on every exit path, and a drop guard for an unwind (STD-03 R4,
/// R12, R13). The child owns the entire worker and its fixture, so a wedged
/// worker cannot trap a scoped join or fixture teardown in the parent.
fn supervise(
    temp: &cw_testkit::TempRoot,
    program: &Path,
    mode: &str,
    deadline: Duration,
) -> Result<cw_supervise::Outcome, cw_supervise::Error> {
    let mut command = temp.command(program);
    command
        .arg("--exact")
        .arg("lock_probe_child")
        .arg("--nocapture")
        .env("CONSTELLATION_LOCK_PROBE", mode)
        .env("TMPDIR", temp.path());
    cw_supervise::Run::new(command, deadline)
        .combined(cw_supervise::Cap::truncate(64 << 10))
        .grace(Duration::from_millis(200))
        .run()
}

/// How a probe ended, as the parent test's verdict.
fn verdict(mode: &str, outcome: &cw_supervise::Outcome) -> Result<(), String> {
    if !outcome.swept {
        return Err(format!("probe {mode} left its group unswept"));
    }
    match &outcome.end {
        cw_supervise::End::Exited(status) if status.success() => Ok(()),
        cw_supervise::End::Exited(status) => Err(format!(
            "probe {mode} failed: {status}\n{}",
            String::from_utf8_lossy(&outcome.stdout.bytes)
        )),
        cw_supervise::End::TimedOut => Err(format!("probe {mode} exceeded its deadline")),
        other @ (cw_supervise::End::OutputLimit | cw_supervise::End::Interrupted(_)) => {
            Err(format!("probe {mode} ended early: {other:?}"))
        }
    }
}

fn run_probe(mode: &str, deadline: Duration) -> Result<(), String> {
    let temp = cw_testkit::TempRoot::new("CONSTELLATION").unwrap();
    let executable = std::env::current_exe().unwrap();
    let outcome = supervise(&temp, &executable, mode, deadline)
        .map_err(|err| format!("probe {mode} could not run: {err}"))?;
    verdict(mode, &outcome)
}

/// The grandchild the probe recorded, if it got that far.
fn recorded_grandchild(temp: &cw_testkit::TempRoot) -> Option<u32> {
    std::fs::read_to_string(temp.path().join(GRANDCHILD_PID))
        .ok()?
        .trim()
        .parse()
        .ok()
}

/// Whether the process is running. A zombie is dead, and nothing may reap it
/// here if the host has no init that does.
fn is_alive(pid: u32) -> bool {
    let reply = Process::new("ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
        .unwrap();
    let state = String::from_utf8_lossy(&reply.stdout);
    let state = state.trim();
    !state.is_empty() && !state.starts_with('Z')
}

/// Waits a bounded time for a signalled process to disappear.
fn is_gone_soon(pid: u32) -> bool {
    let start = Instant::now();
    while is_alive(pid) {
        if start.elapsed() >= Duration::from_secs(5) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    true
}

/// Supervises `mode` until its grandchild is recorded. A first deadline too
/// short for a loaded host to start the child only retries with a longer one.
fn supervise_until_recorded(mode: &str, deadlines: &[Duration]) -> (cw_supervise::Outcome, u32) {
    for deadline in deadlines {
        let temp = cw_testkit::TempRoot::new("CONSTELLATION").unwrap();
        let executable = std::env::current_exe().unwrap();
        let outcome = supervise(&temp, &executable, mode, *deadline).unwrap();
        if let Some(pid) = recorded_grandchild(&temp) {
            return (outcome, pid);
        }
    }
    panic!("probe {mode} never recorded its grandchild");
}

#[test]
fn mutations_wait_for_the_tool_lock_before_touching_installed_state() {
    run_probe("real", Duration::from_secs(15)).unwrap();
}

#[test]
fn a_mutation_that_skips_the_lock_is_caught() {
    run_probe("bypass", Duration::from_secs(15)).unwrap();
}

#[test]
fn a_stuck_worker_is_terminated_with_its_child() {
    let deadlines = [
        Duration::from_millis(500),
        Duration::from_secs(2),
        Duration::from_secs(10),
    ];
    let (outcome, grandchild) = supervise_until_recorded("hang", &deadlines);
    assert_eq!(
        verdict("hang", &outcome).unwrap_err(),
        "probe hang exceeded its deadline"
    );
    assert!(
        is_gone_soon(grandchild),
        "the timeout left grandchild {grandchild} running"
    );
}

#[test]
fn a_probe_that_exits_early_leaves_nothing_behind() {
    let (outcome, grandchild) = supervise_until_recorded("leak", &[Duration::from_secs(15)]);
    verdict("leak", &outcome).unwrap();
    assert!(
        is_gone_soon(grandchild),
        "the early exit left grandchild {grandchild} running"
    );
}

#[test]
fn link_parent_flush_failure_blocks_registry_write_on_install_upgrade_and_retry() {
    let (world, fail_swap_sync, swap_calls) = world_with_failing_swap_sync();
    let link = world.home.join("bin/orbit");
    let v1 = world.home.join("tools/orbit/0.59.0/orbit");
    let v2 = world.home.join("tools/orbit/0.60.0/orbit");

    // Pre-existing bin/ directory: install still calls swap_link and a flush
    // error after the rename must prevent recording 0.59.0, including on retry.
    world
        .fakes
        .tree
        .ensure_dir(&world.home.join("bin"))
        .unwrap();
    world.publish("0.59.0");
    fail_swap_sync.store(true, Ordering::Relaxed);
    let err = install(&world, Some("0.59.0")).unwrap_err();
    assert_eq!(err.code(), "io_error", "install: {err}");
    assert_eq!(linked(&world), Some(format!("link {}", v1.display())));
    assert_eq!(world.rows(), "[]", "install flush failure wrote registry");
    assert_eq!(swap_calls.lock().unwrap().len(), 1);

    let retry_err = install(&world, Some("0.59.0")).unwrap_err();
    assert_eq!(retry_err.code(), "io_error", "install retry: {retry_err}");
    assert_eq!(
        world.rows(),
        "[]",
        "install retry flush failure wrote registry"
    );
    assert_eq!(swap_calls.lock().unwrap().len(), 2);

    fail_swap_sync.store(false, Ordering::Relaxed);
    install(&world, Some("0.59.0")).unwrap();
    let rows_v1 = world.rows();
    assert!(rows_v1.contains("0.59.0"), "rows: {rows_v1}");
    assert_eq!(swap_calls.lock().unwrap().len(), 3);

    // Upgrade with existing bin/: a flush error after the rename must keep
    // the registry on 0.59.0, including on retry when the link already names 0.60.0.
    world.publish("0.60.0");
    world.server.lock().unwrap().latest = String::from("0.60.0");
    fail_swap_sync.store(true, Ordering::Relaxed);
    let upgrade = Command::Upgrade {
        target: Target::One(Tool::Orbit),
        confirm: false,
        dry_run: false,
    };
    let err = run(&world, upgrade.clone()).unwrap_err();
    assert_eq!(err.code(), "io_error", "upgrade: {err}");
    assert_eq!(linked(&world), Some(format!("link {}", v2.display())));
    assert_eq!(
        world.rows(),
        rows_v1,
        "upgrade flush failure wrote registry"
    );
    assert_eq!(swap_calls.lock().unwrap().len(), 4);

    let retry_err = run(&world, upgrade.clone()).unwrap_err();
    assert_eq!(retry_err.code(), "io_error", "upgrade retry: {retry_err}");
    assert_eq!(
        world.rows(),
        rows_v1,
        "upgrade retry flush failure wrote registry"
    );
    assert_eq!(swap_calls.lock().unwrap().len(), 5);

    fail_swap_sync.store(false, Ordering::Relaxed);
    run(&world, upgrade).unwrap();
    assert!(world.rows().contains("0.60.0"), "rows: {}", world.rows());
    assert_eq!(swap_calls.lock().unwrap().last(), Some(&(link, v2)));
}

#[test]
fn a_probe_that_cannot_start_is_reported_without_panicking() {
    let temp = cw_testkit::TempRoot::new("CONSTELLATION").unwrap();
    let missing = temp.path().join("no-such-probe");
    let err = supervise(&temp, &missing, "real", Duration::from_secs(1)).unwrap_err();
    assert!(
        matches!(err, cw_supervise::Error::Spawn { .. }),
        "unexpected {err:?}"
    );
}
