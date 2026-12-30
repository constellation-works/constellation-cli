//! Resume every Hub and node setup boundary against the real registry.

#![allow(clippy::unwrap_used, reason = "fixture setup and expected outcomes")]
#![expect(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "staging recovery tests inspect real workspace files and spawn a child"
)]

mod support;

use constellation_core::Runtime;
use constellation_core::app::{hub, node, status, template};
use constellation_core::contract::{Digest, TemplateKind, Tool};
use constellation_core::fake::{self, Fakes};
use constellation_core::host::{Host, Machine};
use constellation_core::port::{FileTree, LocalTree};
use constellation_store::Store;
use constellation_store::digest::{self, TreeDigest};
use constellation_store::manifest::MANIFEST_LIMIT;
use constellation_store::tree::{self, Change, Entry, Program, TreeFile, Walk};
use cw_base::Clock;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Child, ExitStatus};
use std::sync::Arc;
use std::time::{Duration, Instant};
use time::macros::datetime;

use support::World;

/// Panic-safe child guard that terminates and reaps the child on drop (STD-03 R18).
struct ChildGuard {
    child: Option<Child>,
}

impl ChildGuard {
    fn new(child: Child) -> Self {
        Self { child: Some(child) }
    }

    fn wait_until(&mut self, deadline: Instant) -> ExitStatus {
        let child = self.child.as_mut().unwrap();
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                self.child = None;
                return status;
            }
            if Instant::now() >= deadline {
                child.kill().unwrap();
                child.wait().unwrap();
                self.child = None;
                panic!("interrupted setup child did not exit before the deadline");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// Real `LocalTree` wrapper that exits abruptly while staging one target file.
#[derive(Debug)]
struct InterruptingTree {
    target: PathBuf,
    phase: String,
}

impl FileTree for InterruptingTree {
    fn entry(&self, path: &Path) -> Result<Entry, cw_base::Error> {
        LocalTree.entry(path)
    }

    fn ensure_dir(&self, path: &Path) -> Result<Change, cw_base::Error> {
        LocalTree.ensure_dir(path)
    }

    fn read_file(&self, path: &Path, limit: u64) -> Result<Option<Vec<u8>>, cw_base::Error> {
        LocalTree.read_file(path, limit)
    }

    fn write_file(&self, path: &Path, bytes: &[u8]) -> Result<Change, cw_base::Error> {
        LocalTree.write_file(path, bytes)
    }

    fn create_file(&self, path: &Path, bytes: &[u8]) -> Result<Change, cw_base::Error> {
        LocalTree.create_file(path, bytes)
    }

    fn link(&self, link: &Path, target: &Path) -> Result<Change, cw_base::Error> {
        LocalTree.link(link, target)
    }

    fn swap_link(&self, link: &Path, target: &Path) -> Result<Change, cw_base::Error> {
        LocalTree.swap_link(link, target)
    }

    fn remove_link(&self, link: &Path) -> Result<Change, cw_base::Error> {
        LocalTree.remove_link(link)
    }

    fn remove_tree(&self, dir: &Path) -> Result<Change, cw_base::Error> {
        LocalTree.remove_tree(dir)
    }

    fn prune_empty(&self, dir: &Path) -> Result<(), cw_base::Error> {
        LocalTree.prune_empty(dir)
    }

    fn list(&self, dir: &Path) -> Result<Vec<String>, cw_base::Error> {
        LocalTree.list(dir)
    }

    fn unpack(&self, archive: &[u8], dest: &Path) -> Result<Change, cw_base::Error> {
        LocalTree.unpack(archive, dest)
    }

    fn file_digest(&self, path: &Path) -> Result<Digest, cw_base::Error> {
        LocalTree.file_digest(path)
    }

    fn tree_digest(&self, root: &Path, exclude: &[&str]) -> Result<TreeDigest, cw_base::Error> {
        LocalTree.tree_digest(root, exclude)
    }

    fn programs(&self, dirs: &[PathBuf], name: &str) -> Vec<Program> {
        LocalTree.programs(dirs, name)
    }

    fn materialize(&self, dest: &Path, files: &[TreeFile]) -> Result<Change, cw_base::Error> {
        LocalTree.materialize(dest, files)
    }

    fn publish_dir(&self, staged: &Path, dest: &Path) -> Result<Change, cw_base::Error> {
        LocalTree.publish_dir(staged, dest)
    }

    fn walk(&self, root: &Path, exclude: &[&str]) -> Result<Walk, cw_base::Error> {
        LocalTree.walk(root, exclude)
    }

    fn read_shared(&self, path: &Path, limit: u64) -> Result<Option<Vec<u8>>, cw_base::Error> {
        LocalTree.read_shared(path, limit)
    }

    fn write_shared(&self, path: &Path, bytes: &[u8]) -> Result<Change, cw_base::Error> {
        LocalTree.write_shared(path, bytes)
    }

    fn create_shared(
        &self,
        path: &Path,
        bytes: &[u8],
        executable: bool,
        journal: &Path,
    ) -> Result<Change, cw_base::Error> {
        if path == self.target {
            let phase = self.phase.clone();
            let _ = tree::create_shared_with_writer(
                path,
                bytes,
                executable,
                journal,
                move |file, _staged, contents, _mode| {
                    if phase == "write" {
                        file.write_all(&contents[..contents.len().min(7)]).unwrap();
                    }
                    std::process::exit(73);
                },
            );
            panic!("interrupted setup tree did not exit");
        }
        LocalTree.create_shared(path, bytes, executable, journal)
    }

    fn ensure_shared_dir(&self, path: &Path) -> Result<Change, cw_base::Error> {
        LocalTree.ensure_shared_dir(path)
    }

    fn link_shared(&self, link: &Path, target: &Path) -> Result<Change, cw_base::Error> {
        LocalTree.link_shared(link, target)
    }

    fn remove_file(&self, path: &Path) -> Result<Change, cw_base::Error> {
        LocalTree.remove_file(path)
    }

    fn canonical(&self, path: &Path) -> Result<Option<PathBuf>, cw_base::Error> {
        LocalTree.canonical(path)
    }

    fn store_snapshot(
        &self,
        from: &Path,
        dest: &Path,
        exclude: &[&str],
    ) -> Result<Change, cw_base::Error> {
        LocalTree.store_snapshot(from, dest, exclude)
    }
}

/// `FakeTree` wrapper that runs a one-shot hook immediately after the first
/// `read_shared` of `target`.
struct HubManifestFlipTree {
    inner: Arc<fake::FakeTree>,
    target: PathBuf,
    on_first_read: std::sync::Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl std::fmt::Debug for HubManifestFlipTree {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("HubManifestFlipTree")
            .field("target", &self.target)
            .finish_non_exhaustive()
    }
}

impl FileTree for HubManifestFlipTree {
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
        self.inner.swap_link(link, target)
    }

    fn remove_link(&self, link: &Path) -> Result<Change, cw_base::Error> {
        self.inner.remove_link(link)
    }

    fn remove_tree(&self, dir: &Path) -> Result<Change, cw_base::Error> {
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
        let result = self.inner.read_shared(path, limit)?;
        if path == self.target
            && let Some(action) = self
                .on_first_read
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take()
        {
            action();
        }
        Ok(result)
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

/// Real `LocalTree` wrapper that publishes a competing destination manifest
/// either immediately after the `N`th `read_shared` of `target` (window 1:
/// between initial path validation / dry preflight and `write_files`'s final
/// read) or right before `create_shared` / `write_shared` publishes `target`
/// (window 2: after `write_files`'s final read and before link publication).
struct DestinationRaceTree {
    target: PathBuf,
    read_count: std::sync::atomic::AtomicUsize,
    trigger_on_read: Option<usize>,
    trigger_before_publish: bool,
    inject: std::sync::Mutex<Option<Box<dyn FnOnce() + Send + Sync>>>,
}

impl DestinationRaceTree {
    fn take_inject(&self) -> Option<Box<dyn FnOnce() + Send + Sync>> {
        self.inject
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
    }
}

impl std::fmt::Debug for DestinationRaceTree {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("DestinationRaceTree")
            .field("target", &self.target)
            .field("trigger_on_read", &self.trigger_on_read)
            .field("trigger_before_publish", &self.trigger_before_publish)
            .finish_non_exhaustive()
    }
}

impl FileTree for DestinationRaceTree {
    fn entry(&self, path: &Path) -> Result<Entry, cw_base::Error> {
        LocalTree.entry(path)
    }

    fn ensure_dir(&self, path: &Path) -> Result<Change, cw_base::Error> {
        LocalTree.ensure_dir(path)
    }

    fn read_file(&self, path: &Path, limit: u64) -> Result<Option<Vec<u8>>, cw_base::Error> {
        LocalTree.read_file(path, limit)
    }

    fn write_file(&self, path: &Path, bytes: &[u8]) -> Result<Change, cw_base::Error> {
        LocalTree.write_file(path, bytes)
    }

    fn create_file(&self, path: &Path, bytes: &[u8]) -> Result<Change, cw_base::Error> {
        LocalTree.create_file(path, bytes)
    }

    fn link(&self, link: &Path, target: &Path) -> Result<Change, cw_base::Error> {
        LocalTree.link(link, target)
    }

    fn swap_link(&self, link: &Path, target: &Path) -> Result<Change, cw_base::Error> {
        LocalTree.swap_link(link, target)
    }

    fn remove_link(&self, link: &Path) -> Result<Change, cw_base::Error> {
        LocalTree.remove_link(link)
    }

    fn remove_tree(&self, dir: &Path) -> Result<Change, cw_base::Error> {
        LocalTree.remove_tree(dir)
    }

    fn prune_empty(&self, dir: &Path) -> Result<(), cw_base::Error> {
        LocalTree.prune_empty(dir)
    }

    fn list(&self, dir: &Path) -> Result<Vec<String>, cw_base::Error> {
        LocalTree.list(dir)
    }

    fn unpack(&self, archive: &[u8], dest: &Path) -> Result<Change, cw_base::Error> {
        LocalTree.unpack(archive, dest)
    }

    fn file_digest(&self, path: &Path) -> Result<Digest, cw_base::Error> {
        LocalTree.file_digest(path)
    }

    fn tree_digest(&self, root: &Path, exclude: &[&str]) -> Result<TreeDigest, cw_base::Error> {
        LocalTree.tree_digest(root, exclude)
    }

    fn programs(&self, dirs: &[PathBuf], name: &str) -> Vec<Program> {
        LocalTree.programs(dirs, name)
    }

    fn materialize(&self, dest: &Path, files: &[TreeFile]) -> Result<Change, cw_base::Error> {
        LocalTree.materialize(dest, files)
    }

    fn publish_dir(&self, staged: &Path, dest: &Path) -> Result<Change, cw_base::Error> {
        LocalTree.publish_dir(staged, dest)
    }

    fn walk(&self, root: &Path, exclude: &[&str]) -> Result<Walk, cw_base::Error> {
        LocalTree.walk(root, exclude)
    }

    fn read_shared(&self, path: &Path, limit: u64) -> Result<Option<Vec<u8>>, cw_base::Error> {
        let result = LocalTree.read_shared(path, limit)?;
        if path == self.target {
            let count = self
                .read_count
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
                + 1;
            if self.trigger_on_read == Some(count)
                && let Some(action) = self.take_inject()
            {
                action();
            }
        }
        Ok(result)
    }

    fn write_shared(&self, path: &Path, bytes: &[u8]) -> Result<Change, cw_base::Error> {
        if path == self.target
            && self.trigger_before_publish
            && let Some(action) = self.take_inject()
        {
            action();
        }
        LocalTree.write_shared(path, bytes)
    }

    fn create_shared(
        &self,
        path: &Path,
        bytes: &[u8],
        executable: bool,
        journal: &Path,
    ) -> Result<Change, cw_base::Error> {
        if path == self.target
            && self.trigger_before_publish
            && let Some(action) = self.take_inject()
        {
            let action = std::sync::Mutex::new(Some(action));
            return tree::create_shared_with_writer(
                path,
                bytes,
                executable,
                journal,
                move |file, _staged, contents, _mode| {
                    file.write_all(contents).unwrap();
                    file.sync_all().unwrap();
                    if let Some(inject) = action.lock().unwrap().take() {
                        inject();
                    }
                    Ok(())
                },
            );
        }
        LocalTree.create_shared(path, bytes, executable, journal)
    }

    fn ensure_shared_dir(&self, path: &Path) -> Result<Change, cw_base::Error> {
        LocalTree.ensure_shared_dir(path)
    }

    fn link_shared(&self, link: &Path, target: &Path) -> Result<Change, cw_base::Error> {
        LocalTree.link_shared(link, target)
    }

    fn remove_file(&self, path: &Path) -> Result<Change, cw_base::Error> {
        LocalTree.remove_file(path)
    }

    fn canonical(&self, path: &Path) -> Result<Option<PathBuf>, cw_base::Error> {
        LocalTree.canonical(path)
    }

    fn store_snapshot(
        &self,
        from: &Path,
        dest: &Path,
        exclude: &[&str],
    ) -> Result<Change, cw_base::Error> {
        LocalTree.store_snapshot(from, dest, exclude)
    }
}

#[derive(Clone, Copy)]
enum MoveCase {
    StandaloneHub,
    HubCommandOnHub,
    NodeCommandOnHub,
    NodeCommandOnNode,
}

#[derive(Clone, Copy)]
enum ArrivalWindow {
    Preflight,
    ApplyRead,
    LinkPublish,
}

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

fn register_again(
    world: &World,
    source: &str,
    revision: Option<&str>,
    digest: Option<Digest>,
) -> Result<template::Outcome, constellation_core::Error> {
    template::exec(
        &world.runtime,
        &World::origin(),
        template::Command::Register(Box::new(template::RegisterRequest {
            name: "pinned".parse().unwrap(),
            source: source.to_owned(),
            kind: Some(TemplateKind::Hub),
            summary: None,
            subdir: None,
            revision: revision.map(str::to_owned),
            refresh: false,
            digest,
            dry_run: false,
        })),
    )
    .settle()
    .0
}

fn template_rows(world: &World) -> Vec<constellation_store::contract::Template> {
    world
        .runtime
        .state()
        .store()
        .read()
        .unwrap()
        .templates()
        .all()
        .unwrap()
}

/// A registered name is not `unchanged` when `--digest` or `--revision`
/// asks for another snapshot: the refusal writes nothing.
#[test]
fn register_refuses_a_registered_name_pinned_elsewhere() {
    let world = World::new();
    let source: PathBuf = world.home.join("template-source");
    world
        .fakes
        .tree
        .put_file(&source.join("README.md"), b"hello\n", false);
    let source_text = source.display().to_string();
    let digest = register_template(&world, "pinned", &source_text);
    let other: Digest = format!("sha256:{}", "e".repeat(64)).parse().unwrap();
    assert_ne!(
        other, digest,
        "the asked digest differs from the registered one"
    );

    let tree_before = world.fakes.tree.describe();
    let rows_before = template_rows(&world);
    let err = register_again(&world, &source_text, None, Some(other.clone())).unwrap_err();
    assert_eq!(err.code(), "template_digest_mismatch", "{err}");
    assert_eq!(
        world.fakes.tree.describe(),
        tree_before,
        "nothing is written"
    );
    assert_eq!(template_rows(&world), rows_before, "the row is kept");
    assert!(
        matches!(
            register_again(&world, &source_text, None, Some(digest)).unwrap(),
            template::Outcome::Registered(template::RegisterReport {
                result: template::RegisterResult::Unchanged,
                ..
            })
        ),
        "the registered digest is still unchanged"
    );

    let recorded = "a".repeat(40);
    let git = "git+https://example.invalid/pinned.git";
    let mut row = rows_before
        .into_iter()
        .find(|row| row.name.as_str() == "pinned")
        .unwrap();
    row.source = git.to_owned();
    row.revision = Some(recorded.clone());
    world
        .runtime
        .state()
        .store()
        .write(|tx| tx.templates().put(&row))
        .unwrap();
    let tree_before = world.fakes.tree.describe();
    let rows_before = template_rows(&world);
    let err = register_again(&world, git, Some(&"b".repeat(40)), None).unwrap_err();
    assert_eq!(err.code(), "template_revision_differs", "{err}");
    assert_eq!(
        world.fakes.tree.describe(),
        tree_before,
        "nothing is written"
    );
    assert_eq!(template_rows(&world), rows_before, "the row is kept");
    assert!(
        matches!(
            register_again(&world, git, Some(&recorded), None).unwrap(),
            template::Outcome::Registered(template::RegisterReport {
                result: template::RegisterResult::Unchanged,
                ..
            })
        ),
        "the recorded commit is still unchanged"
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

#[cfg(unix)]
#[test]
fn setup_tool_and_commit_commands_keep_the_exact_workspace_path() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let cwd = Path::new(OsStr::from_bytes(b"/work/team's \xff $(uname)"));
    let world = World::with_machine(|machine| machine.with_cwd(cwd));
    for (name, version) in [("scribe", "scribe 1.0.0"), ("canon", "canon 1.0.0")] {
        world.put_program(&world.path_dir.join(name), None, version);
    }
    let hub::Outcome::Set(report) = hub::exec(
        &world.runtime,
        &World::origin(),
        hub::Command::Init(Box::new(hub::SetupRequest {
            name: Some("workshop".parse().unwrap()),
            tools: vec![Tool::Scribe, Tool::Canon],
            without_orbit: true,
            ..Default::default()
        })),
    )
    .settle()
    .0
    .unwrap() else {
        panic!("expected setup report");
    };
    let place = cwd.join("workshop");
    let place = place.as_os_str().as_bytes();
    let shell = r#"
git() { printf '%s\0' "$@"; }
scribe() { printf '%s\0' "$@"; }
cd() { printf '%s\0' "$@"; }
canon() { printf '%s\0' "$@"; }
constellation() { printf '%s\0' "$@"; }
"#;
    for (prefix, args) in [
        (
            "git -C",
            vec![
                b"-C".as_slice(),
                place,
                b"add",
                b"-A",
                b"-C",
                place,
                b"commit",
                b"-m",
                b"Start workshop",
            ],
        ),
        (
            "scribe init",
            vec![
                b"init".as_slice(),
                b"--provider",
                b"codex",
                b"--target",
                place,
            ],
        ),
        (
            "cd ",
            vec![
                place,
                b"adopt",
                b"STD-01",
                b"--canon-url",
                b"canon-url",
                b"sync",
                b"check",
            ],
        ),
        (
            "constellation hub init",
            vec![b"hub".as_slice(), b"init", b"workshop", b"--path", place],
        ),
    ] {
        let step = report
            .next
            .iter()
            .find(|step| step.command.starts_with(prefix))
            .unwrap_or_else(|| panic!("no {prefix} command: {:?}", report.next));
        let step = step
            .command
            .replace("<claude-code|codex>", "codex")
            .replace("<ids>", "STD-01")
            .replace("<url>", "canon-url");
        let mut command = world.temp.command("/bin/sh");
        command.args(["-c", &format!("{shell}\n{step}")]);
        let output = cw_supervise::Run::new(command, Duration::from_secs(10))
            .combined(cw_supervise::Cap::truncate(64 << 10))
            .run()
            .unwrap();
        assert!(
            matches!(output.end, cw_supervise::End::Exited(status) if status.success()),
            "`{step}`: {output:?}"
        );
        let words: Vec<_> = output
            .stdout
            .bytes
            .strip_suffix(b"\0")
            .unwrap()
            .split(|byte| *byte == 0)
            .collect();
        assert_eq!(words, args, "`{step}`");
    }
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

fn local_runtime(
    home: &Path,
    user_home: &Path,
    cwd: &Path,
    second_identity: bool,
    tree_port: Arc<dyn FileTree>,
) -> Runtime {
    let fakes = Fakes::new(|_call| Ok(fake::reply(0, "")));
    let mut ports = fakes.ports();
    ports.tree = tree_port;
    if second_identity {
        ports.entropy = Arc::new(fake::FixedEntropy([9; 10]));
    }
    let machine = Machine::new(home, Some(user_home), Vec::new()).with_cwd(cwd);
    let host = Host::new(Store::open(home), machine, ports);
    Runtime::new(home, host).with_clock(Clock::fixed(datetime!(2026-12-12 12:00 UTC)))
}

fn run_local_setup(runtime: &Runtime, workspace_dir: &Path, is_node: bool) -> hub::SetupReport {
    let request = Box::new(hub::SetupRequest {
        name: Some(
            if is_node { "toolkit" } else { "workshop" }
                .parse()
                .unwrap(),
        ),
        hub: is_node.then(|| String::from("workshop")),
        path: Some(workspace_dir.display().to_string()),
        without_orbit: true,
        ..Default::default()
    });
    if is_node {
        let node::Outcome::Set(report) =
            node::exec(runtime, &World::origin(), node::Command::Init(request))
                .settle()
                .0
                .unwrap()
        else {
            panic!("node init did not return setup report");
        };
        *report
    } else {
        let hub::Outcome::Set(report) =
            hub::exec(runtime, &World::origin(), hub::Command::Init(request))
                .settle()
                .0
                .unwrap()
        else {
            panic!("hub init did not return setup report");
        };
        *report
    }
}

fn stage_entries(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with(".cw-staged."))
        .collect();
    names.sort();
    names
}

#[test]
fn interrupted_setup_stage_child() {
    let Some(role) = std::env::var_os("CONSTELLATION_INTERRUPTED_SETUP_ROLE") else {
        return;
    };
    let home = PathBuf::from(std::env::var_os("CONSTELLATION_INTERRUPTED_SETUP_HOME").unwrap());
    let user_home =
        PathBuf::from(std::env::var_os("CONSTELLATION_INTERRUPTED_SETUP_USER_HOME").unwrap());
    let workspace_dir =
        PathBuf::from(std::env::var_os("CONSTELLATION_INTERRUPTED_SETUP_DIR").unwrap());
    let phase = std::env::var("CONSTELLATION_INTERRUPTED_SETUP_PHASE").unwrap();
    let is_node = role == "node";
    let real_workspace_parent = fs::canonicalize(workspace_dir.parent().unwrap()).unwrap();
    let real_workspace = real_workspace_parent.join(workspace_dir.file_name().unwrap());
    let runtime = local_runtime(
        &home,
        &user_home,
        &real_workspace_parent,
        is_node,
        Arc::new(InterruptingTree {
            target: real_workspace.join("README.md"),
            phase,
        }),
    );
    let _ = run_local_setup(&runtime, &workspace_dir, is_node);
    panic!("interrupted setup child did not exit");
}

#[test]
fn resumed_hub_and_node_setup_reclaim_abandoned_stages_and_preserve_others() {
    for is_node in [false, true] {
        for phase in ["create", "write"] {
            let temp = cw_testkit::TempRoot::new("CONSTELLATION").unwrap();
            let home = temp.path().join("constellation");
            let user_home = temp.path().join("user");
            let work = temp.path().join("work");
            fs::create_dir_all(&user_home).unwrap();
            fs::create_dir_all(&work).unwrap();

            if is_node {
                let hub_dir = work.join("workshop");
                let hub_runtime =
                    local_runtime(&home, &user_home, &work, false, Arc::new(LocalTree));
                run_local_setup(&hub_runtime, &hub_dir, false);
            }

            let workspace_dir = work.join(if is_node { "toolkit" } else { "workshop" });
            let child = temp
                .command(std::env::current_exe().unwrap())
                .arg("--exact")
                .arg("interrupted_setup_stage_child")
                .env(
                    "CONSTELLATION_INTERRUPTED_SETUP_ROLE",
                    if is_node { "node" } else { "hub" },
                )
                .env("CONSTELLATION_INTERRUPTED_SETUP_HOME", &home)
                .env("CONSTELLATION_INTERRUPTED_SETUP_USER_HOME", &user_home)
                .env("CONSTELLATION_INTERRUPTED_SETUP_DIR", &workspace_dir)
                .env("CONSTELLATION_INTERRUPTED_SETUP_PHASE", phase)
                .spawn()
                .unwrap();
            let mut guard = ChildGuard::new(child);
            let status = guard.wait_until(Instant::now() + Duration::from_secs(15));
            assert_eq!(status.code(), Some(73), "is_node={is_node}, phase={phase}");

            assert!(
                !workspace_dir.join("README.md").exists(),
                "is_node={is_node}, phase={phase}: README.md should not exist before retry"
            );
            let abandoned = stage_entries(&workspace_dir);
            assert_eq!(
                abandoned.len(),
                1,
                "is_node={is_node}, phase={phase}: expected one abandoned stage: {abandoned:?}"
            );

            // Seed unrelated, unowned, ambiguous, and live stage entries.
            let unrelated = workspace_dir.join("notes.txt");
            fs::write(&unrelated, b"keep my notes\n").unwrap();

            let unowned_stage = workspace_dir.join(".cw-staged.deadbeef.partial");
            fs::write(&unowned_stage, b"unowned stage bytes\n").unwrap();

            let journal = home.join("staging").join("template-files");
            let abandoned_record_path = fs::read_dir(&journal)
                .unwrap()
                .map(|entry| entry.unwrap().path())
                .find(|entry| entry.extension().and_then(|ext| ext.to_str()) == Some("stage"))
                .unwrap();
            let abandoned_record: serde_json::Value =
                serde_json::from_slice(&fs::read(&abandoned_record_path).unwrap()).unwrap();
            let real_sha256 = abandoned_record["expected_sha256"]
                .as_str()
                .unwrap()
                .to_owned();
            let real_len = abandoned_record["expected_len"].as_u64().unwrap();

            let real_workspace = fs::canonicalize(&workspace_dir).unwrap();
            let ambiguous_name = ".cw-staged.aaaa1111bbbb2222.partial";
            let ambiguous_stage = workspace_dir.join(ambiguous_name);
            fs::write(&ambiguous_stage, b"not-a-prefix").unwrap();
            let ambiguous_record = serde_json::json!({
                "schema": 1,
                "target_dir": real_workspace.to_str().unwrap(),
                "target_name": "README.md",
                "staged_name": ambiguous_name,
                "expected_sha256": real_sha256,
                "expected_len": real_len,
            });
            fs::write(
                journal.join("aaaa1111bbbb2222.stage"),
                serde_json::to_vec(&ambiguous_record).unwrap(),
            )
            .unwrap();

            let live_name = ".cw-staged.cccc3333dddd4444.partial";
            let live_stage = workspace_dir.join(live_name);
            fs::write(&live_stage, b"# ").unwrap();
            let live_record_path = journal.join("cccc3333dddd4444.stage");
            let live_record = serde_json::json!({
                "schema": 1,
                "target_dir": real_workspace.to_str().unwrap(),
                "target_name": "README.md",
                "staged_name": live_name,
                "expected_sha256": real_sha256,
                "expected_len": real_len,
            });
            fs::write(&live_record_path, serde_json::to_vec(&live_record).unwrap()).unwrap();
            let live_lock = fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(&live_record_path)
                .unwrap();
            live_lock.try_lock().unwrap();

            // Resume Hub or node setup with the real LocalTree.
            let runtime = local_runtime(&home, &user_home, &work, is_node, Arc::new(LocalTree));
            let report = run_local_setup(&runtime, &workspace_dir, is_node);
            assert!(
                report
                    .files
                    .iter()
                    .all(|file| !file.path.to_string_lossy().contains(".cw-staged.")),
                "file report must not include stage paths: {:?}",
                report.files
            );

            let readme = fs::read_to_string(workspace_dir.join("README.md")).unwrap();
            let expected_name = if is_node { "toolkit" } else { "workshop" };
            assert!(
                readme.contains(expected_name),
                "is_node={is_node}, phase={phase}: README should hold rendered template: {readme:?}"
            );
            assert!(
                !workspace_dir.join(&abandoned[0]).exists(),
                "is_node={is_node}, phase={phase}: abandoned stage {} must be removed",
                abandoned[0]
            );
            assert_eq!(fs::read(&unrelated).unwrap(), b"keep my notes\n");
            assert_eq!(fs::read(&unowned_stage).unwrap(), b"unowned stage bytes\n");
            assert_eq!(fs::read(&ambiguous_stage).unwrap(), b"not-a-prefix");
            assert_eq!(fs::read(&live_stage).unwrap(), b"# ");
            assert_eq!(
                stage_entries(&workspace_dir),
                vec![
                    String::from(ambiguous_name),
                    String::from(live_name),
                    String::from(".cw-staged.deadbeef.partial"),
                ],
                "is_node={is_node}, phase={phase}"
            );
            drop(live_lock);
        }
    }
}

#[test]
fn clean_resumed_hub_and_node_setup_leaves_zero_stage_files() {
    for is_node in [false, true] {
        for phase in ["create", "write"] {
            let temp = cw_testkit::TempRoot::new("CONSTELLATION").unwrap();
            let home = temp.path().join("constellation");
            let user_home = temp.path().join("user");
            let work = temp.path().join("work");
            fs::create_dir_all(&user_home).unwrap();
            fs::create_dir_all(&work).unwrap();

            if is_node {
                let hub_dir = work.join("workshop");
                let hub_runtime =
                    local_runtime(&home, &user_home, &work, false, Arc::new(LocalTree));
                run_local_setup(&hub_runtime, &hub_dir, false);
            }

            let workspace_dir = work.join(if is_node { "toolkit" } else { "workshop" });
            let child = temp
                .command(std::env::current_exe().unwrap())
                .arg("--exact")
                .arg("interrupted_setup_stage_child")
                .env(
                    "CONSTELLATION_INTERRUPTED_SETUP_ROLE",
                    if is_node { "node" } else { "hub" },
                )
                .env("CONSTELLATION_INTERRUPTED_SETUP_HOME", &home)
                .env("CONSTELLATION_INTERRUPTED_SETUP_USER_HOME", &user_home)
                .env("CONSTELLATION_INTERRUPTED_SETUP_DIR", &workspace_dir)
                .env("CONSTELLATION_INTERRUPTED_SETUP_PHASE", phase)
                .spawn()
                .unwrap();
            let mut guard = ChildGuard::new(child);
            let status = guard.wait_until(Instant::now() + Duration::from_secs(15));
            assert_eq!(status.code(), Some(73), "is_node={is_node}, phase={phase}");

            let runtime = local_runtime(&home, &user_home, &work, is_node, Arc::new(LocalTree));
            run_local_setup(&runtime, &workspace_dir, is_node);

            let walked = tree::walk(&workspace_dir, digest::TOOL_OWNED).unwrap();
            assert!(
                walked
                    .entries
                    .iter()
                    .all(|entry| !entry.path.contains(".cw-staged.")),
                "is_node={is_node}, phase={phase}: abandoned stage remained in tree: {:?}",
                walked.entries
            );
            assert_eq!(
                tree::entry(&home.join("staging").join("template-files")).unwrap(),
                Entry::Missing,
                "is_node={is_node}, phase={phase}: empty stage journal should be pruned"
            );
        }
    }
}

/// `hub init workshop` at `/work`, with Orbit unless `without_orbit`.
fn init_workshop(runtime: &Runtime, without_orbit: bool) -> Result<hub::SetupReport, String> {
    let request = Box::new(hub::SetupRequest {
        name: Some("workshop".parse().unwrap()),
        without_orbit,
        ..Default::default()
    });
    match hub::exec(runtime, &World::origin(), hub::Command::Init(request))
        .settle()
        .0
    {
        Ok(hub::Outcome::Set(report)) => Ok(*report),
        Ok(_) => panic!("hub init did not return setup report"),
        Err(err) => Err(err.code().to_owned()),
    }
}

#[test]
fn overlapping_node_registrations_keep_all_members_in_the_manifest_and_index() {
    let world = World::with_machine(|machine| machine.with_cwd(Path::new("/work")));
    let parent = init_workshop(&world.runtime, true).unwrap();
    let runtime = |seed| {
        let mut ports = world.fakes.ports();
        ports.entropy = Arc::new(fake::FixedEntropy([seed; 10]));
        let machine = Machine::new(
            &world.home,
            Some(&world.user_home),
            vec![world.path_dir.clone()],
        )
        .with_cwd(Path::new("/work"));
        Runtime::new(
            &world.home,
            Host::new(Store::open(&world.home), machine, ports),
        )
        .with_clock(Clock::fixed(datetime!(2026-12-12 12:00 UTC)))
    };
    let register = |runtime: &Runtime, name: &str| {
        let path = Path::new("/work/workshop").join(name);
        runtime.state().tree().ensure_shared_dir(&path).unwrap();
        let request = hub::SetupRequest {
            name: Some(name.parse().unwrap()),
            path: Some(path.display().to_string()),
            hub: Some("workshop".to_owned()),
            without_orbit: true,
            ..Default::default()
        };
        let command = node::Command::Register(Box::new(request));
        let node::Outcome::Set(report) = node::exec(runtime, &World::origin(), command)
            .settle()
            .0
            .unwrap()
        else {
            panic!("expected node setup report");
        };
        report.id
    };
    let original = register(&runtime(11), "original");
    let first = runtime(12);
    let rival = runtime(13);
    // Finish the rival after the first command has planned from the original file.
    first.state().before_setup_reserve(move |_| {
        register(&rival, "rival");
    });
    let resumed = register(&first, "resumed");

    let snapshot = world.runtime.state().store().read().unwrap();
    let members = snapshot.memberships().all().unwrap();
    assert_eq!(members.len(), 3);
    let rows = snapshot.workspaces().all().unwrap();
    let rival = &rows
        .iter()
        .find(|row| row.name.as_str() == "rival")
        .unwrap()
        .id;
    let expected = [
        ("original", &original),
        ("rival", rival),
        ("resumed", &resumed),
    ];
    for (_, id) in expected {
        assert!(
            members
                .iter()
                .any(|row| row.hub_id == parent.id && &row.node_id == id)
        );
    }
    let path = parent.path.join("constellation.toml");
    let manifest = constellation_store::manifest::parse_manifest(
        &path,
        &world.fakes.tree.file(&path).unwrap(),
    )
    .unwrap();
    let index = String::from_utf8(
        world
            .fakes
            .tree
            .file(&parent.path.join("INDEX.md"))
            .unwrap(),
    )
    .unwrap();
    assert_eq!(manifest.nodes.len(), expected.len());
    for (name, id) in expected {
        assert!(
            manifest
                .nodes
                .iter()
                .any(|node| &node.id == id && node.name.as_str() == name)
        );
        assert_eq!(index.matches(&format!("| {name} |")).count(), 1);
    }
}

#[test]
fn an_overlapping_retry_with_an_old_plan_leaves_a_ready_workspace_ready() {
    use constellation_store::contract::StepState;

    let world = World::with_machine(|machine| machine.with_cwd(Path::new("/work")));
    world.ready_orbit();
    let first = init_workshop(&world.runtime, true).unwrap();
    assert_eq!(first.state, StepState::Pending);

    // The first retry reads the pending row; before it reserves, a second
    // retry binds Orbit and marks the same workspace ready.
    let second = Arc::new(std::sync::Mutex::new(None));
    let recorded = Arc::clone(&second);
    let home = world.home.clone();
    let user_home = world.user_home.clone();
    let path_dir = world.path_dir.clone();
    let ports = world.fakes.ports();
    world.runtime.state().before_setup_reserve(move |_| {
        let machine =
            Machine::new(&home, Some(&user_home), vec![path_dir]).with_cwd(Path::new("/work"));
        let rival = Runtime::new(&home, Host::new(Store::open(&home), machine, ports))
            .with_clock(Clock::fixed(datetime!(2026-12-12 12:00 UTC)));
        *recorded.lock().unwrap() = Some(init_workshop(&rival, false).unwrap());
    });
    // The first retry then fails at Orbit, before its own final write.
    world.runtime.state().interrupt_once("orbit");
    assert_eq!(
        init_workshop(&world.runtime, false).unwrap_err(),
        "interrupted_step"
    );

    let Some(second) = second.lock().unwrap().take() else {
        panic!("the second retry ran");
    };
    assert_eq!(second.id, first.id);
    assert_eq!(second.state, StepState::Ready);
    let snapshot = world.runtime.state().store().read().unwrap();
    let rows = snapshot.workspaces().all().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, first.id);
    assert_eq!(rows[0].state, StepState::Ready);
}

#[test]
fn overlapping_unbound_retry_observes_binding_at_finalization() {
    use constellation_store::contract::StepState;

    let world = World::with_machine(|machine| machine.with_cwd(Path::new("/work")));
    world.ready_orbit();
    let first = init_workshop(&world.runtime, true).unwrap();
    assert_eq!(first.state, StepState::Pending);
    assert_eq!(first.orbit, None);
    {
        let snapshot = world.runtime.state().store().read().unwrap();
        let rows = snapshot.workspaces().all().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, first.id);
        assert_eq!(rows[0].state, StepState::Pending);
        assert!(snapshot.orbit_bindings().all().unwrap().is_empty());
    }

    let second = Arc::new(std::sync::Mutex::new(None));
    let recorded = Arc::clone(&second);
    let home = world.home.clone();
    let user_home = world.user_home.clone();
    let path_dir = world.path_dir.clone();
    let ports = world.fakes.ports();
    world.runtime.state().before_setup_ready(move |_| {
        let machine =
            Machine::new(&home, Some(&user_home), vec![path_dir]).with_cwd(Path::new("/work"));
        let rival = Runtime::new(&home, Host::new(Store::open(&home), machine, ports))
            .with_clock(Clock::fixed(datetime!(2026-12-12 12:00 UTC)));
        *recorded.lock().unwrap() = Some(init_workshop(&rival, false).unwrap());
    });
    let retry = init_workshop(&world.runtime, true).unwrap();
    let rival = second.lock().unwrap().take().unwrap();
    assert_eq!(retry.id, first.id);
    assert_eq!(rival.id, first.id);
    assert_eq!(rival.state, StepState::Ready);
    let snapshot = world.runtime.state().store().read().unwrap();
    let rows = snapshot.workspaces().all().unwrap();
    let bindings = snapshot.orbit_bindings().all().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, first.id);
    assert_eq!(rows[0].state, StepState::Ready);
    assert_eq!(bindings.len(), 1);
    assert_eq!(bindings[0].workspace_id, first.id);
    assert_eq!(retry.state, StepState::Ready);
    assert_eq!(retry.orbit, rival.orbit);
    assert_eq!(
        retry.orbit.as_deref(),
        Some(bindings[0].orbit_workspace.as_str())
    );
}

#[test]
fn node_register_id_source_reflects_the_loaded_hub_manifest_when_file_presence_flips() {
    let world = World::with_machine(|machine| machine.with_cwd(Path::new("/work")));
    let parent = init_workshop(&world.runtime, true).unwrap();
    let runtime_with_tree = |seed: u8, tree_port: Arc<dyn FileTree>| {
        let mut ports = world.fakes.ports();
        ports.entropy = Arc::new(fake::FixedEntropy([seed; 10]));
        ports.tree = tree_port;
        let machine = Machine::new(
            &world.home,
            Some(&world.user_home),
            vec![world.path_dir.clone()],
        )
        .with_cwd(Path::new("/work"));
        Runtime::new(
            &world.home,
            Host::new(Store::open(&world.home), machine, ports),
        )
        .with_clock(Clock::fixed(datetime!(2026-12-12 12:00 UTC)))
    };
    let register_node = |runtime: &Runtime, path: &Path| -> hub::SetupReport {
        runtime.state().tree().ensure_shared_dir(path).unwrap();
        let request = hub::SetupRequest {
            path: Some(path.display().to_string()),
            hub: Some("workshop".to_owned()),
            without_orbit: true,
            ..Default::default()
        };
        let node::Outcome::Set(report) = node::exec(
            runtime,
            &World::origin(),
            node::Command::Register(Box::new(request)),
        )
        .settle()
        .0
        .unwrap() else {
            panic!("expected node setup report");
        };
        *report
    };

    let adopted_dir = parent.path.join("adopted");
    let sibling_dir = parent.path.join("sibling");
    let adopted = register_node(
        &runtime_with_tree(11, Arc::clone(&world.fakes.tree) as Arc<dyn FileTree>),
        &adopted_dir,
    );
    register_node(
        &runtime_with_tree(12, Arc::clone(&world.fakes.tree) as Arc<dyn FileTree>),
        &sibling_dir,
    );

    let hub_manifest = parent.path.join("constellation.toml");
    let adopted_manifest = adopted_dir.join("constellation.toml");

    // 1. Missing at load (synthesized from registry), then restored by a
    // competing registration before any second check: id_source stays Registry.
    world.fakes.tree.remove_file(&adopted_manifest).unwrap();
    world.fakes.tree.remove_file(&hub_manifest).unwrap();
    let rival = runtime_with_tree(13, Arc::clone(&world.fakes.tree) as Arc<dyn FileTree>);
    let sibling_for_hook = sibling_dir.clone();
    let flip_restore = Arc::new(HubManifestFlipTree {
        inner: Arc::clone(&world.fakes.tree),
        target: hub_manifest.clone(),
        on_first_read: std::sync::Mutex::new(Some(Box::new(move || {
            register_node(&rival, &sibling_for_hook);
        }))),
    });
    let restored_report = register_node(&runtime_with_tree(14, flip_restore), &adopted_dir);
    assert_eq!(restored_report.id, adopted.id);
    assert_eq!(restored_report.id_source, hub::IdSource::Registry);
    assert!(world.fakes.tree.file(&hub_manifest).is_some());
    assert!(world.fakes.tree.file(&adopted_manifest).is_some());

    // 2. Present on disk at load, then removed immediately after: id_source
    // stays HubManifest because the selected entry came from the disk file.
    world.fakes.tree.remove_file(&adopted_manifest).unwrap();
    let tree_for_hook = Arc::clone(&world.fakes.tree);
    let hub_for_hook = hub_manifest.clone();
    let flip_remove = Arc::new(HubManifestFlipTree {
        inner: Arc::clone(&world.fakes.tree),
        target: hub_manifest.clone(),
        on_first_read: std::sync::Mutex::new(Some(Box::new(move || {
            tree_for_hook.remove_file(&hub_for_hook).unwrap();
        }))),
    });
    let removed_report = register_node(&runtime_with_tree(15, flip_remove), &adopted_dir);
    assert_eq!(removed_report.id, adopted.id);
    assert_eq!(removed_report.id_source, hub::IdSource::HubManifest);
    assert!(world.fakes.tree.file(&hub_manifest).is_some());
    assert!(world.fakes.tree.file(&adopted_manifest).is_some());
}

fn seeded_local_runtime(
    home: &Path,
    user_home: &Path,
    cwd: &Path,
    seed: u8,
    tree_port: Arc<dyn FileTree>,
) -> Runtime {
    let fakes = Fakes::new(|_call| Ok(fake::reply(0, "")));
    let mut ports = fakes.ports();
    ports.tree = tree_port;
    ports.entropy = Arc::new(fake::FixedEntropy([seed; 10]));
    let machine = Machine::new(home, Some(user_home), Vec::new()).with_cwd(cwd);
    let host = Host::new(Store::open(home), machine, ports);
    Runtime::new(home, host).with_clock(Clock::fixed(datetime!(2026-12-12 12:00 UTC)))
}

fn run_path_update(
    runtime: &Runtime,
    case: MoveCase,
    workspace: &str,
    dest: &Path,
    dry_run: bool,
) -> Result<hub::UpdateReport, constellation_core::Error> {
    let request = Box::new(hub::UpdateRequest {
        workspace: workspace.to_owned(),
        path: Some(dest.display().to_string()),
        dry_run,
        ..Default::default()
    });
    match case {
        MoveCase::StandaloneHub | MoveCase::HubCommandOnHub => {
            match hub::exec(runtime, &World::origin(), hub::Command::Update(request))
                .settle()
                .0
            {
                Ok(hub::Outcome::Updated(report)) => Ok(*report),
                Ok(_) => panic!("hub update did not return updated report"),
                Err(err) => Err(err),
            }
        }
        MoveCase::NodeCommandOnHub | MoveCase::NodeCommandOnNode => {
            match node::exec(runtime, &World::origin(), node::Command::Update(request))
                .settle()
                .0
            {
                Ok(node::Outcome::Updated(report)) => Ok(*report),
                Ok(_) => panic!("node update did not return updated report"),
                Err(err) => Err(err),
            }
        }
    }
}

#[test]
fn path_only_hub_and_node_moves_refuse_newly_arrived_destination_manifest() {
    for case in [
        MoveCase::StandaloneHub,
        MoveCase::HubCommandOnHub,
        MoveCase::NodeCommandOnHub,
        MoveCase::NodeCommandOnNode,
    ] {
        for window in [
            ArrivalWindow::Preflight,
            ArrivalWindow::ApplyRead,
            ArrivalWindow::LinkPublish,
        ] {
            let temp = cw_testkit::TempRoot::new("CONSTELLATION").unwrap();
            let home = temp.path().join("constellation");
            let user_home = temp.path().join("user");
            let work = temp.path().join("work");
            let rival_home = temp.path().join("rival-home");
            fs::create_dir_all(&user_home).unwrap();
            fs::create_dir_all(&work).unwrap();

            let rt = |seed: u8, tree_port: Arc<dyn FileTree>| {
                seeded_local_runtime(&home, &user_home, &work, seed, tree_port)
            };

            let init_hub = |seed: u8, name: &str, dir: &Path| {
                let req = Box::new(hub::SetupRequest {
                    name: Some(name.parse().unwrap()),
                    path: Some(dir.display().to_string()),
                    without_orbit: true,
                    ..Default::default()
                });
                hub::exec(
                    &rt(seed, Arc::new(LocalTree)),
                    &World::origin(),
                    hub::Command::Init(req),
                )
                .settle()
                .0
                .unwrap();
            };

            let parent_dir = work.join("parent");
            init_hub(1, "parent", &parent_dir);

            let moving_name = match case {
                MoveCase::StandaloneHub => {
                    let solo_dir = work.join("solo");
                    init_hub(2, "solo", &solo_dir);
                    "solo"
                }
                MoveCase::HubCommandOnHub | MoveCase::NodeCommandOnHub => {
                    let child_dir = work.join("child");
                    init_hub(2, "child", &child_dir);
                    let leaf_req = Box::new(hub::SetupRequest {
                        name: Some("leaf".parse().unwrap()),
                        hub: Some("child".to_owned()),
                        without_orbit: true,
                        ..Default::default()
                    });
                    node::exec(
                        &rt(3, Arc::new(LocalTree)),
                        &World::origin(),
                        node::Command::Init(leaf_req),
                    )
                    .settle()
                    .0
                    .unwrap();
                    let reg_req = Box::new(hub::SetupRequest {
                        path: Some(child_dir.display().to_string()),
                        hub: Some("parent".to_owned()),
                        without_orbit: true,
                        ..Default::default()
                    });
                    node::exec(
                        &rt(4, Arc::new(LocalTree)),
                        &World::origin(),
                        node::Command::Register(reg_req),
                    )
                    .settle()
                    .0
                    .unwrap();
                    "child"
                }
                MoveCase::NodeCommandOnNode => {
                    let node_req = Box::new(hub::SetupRequest {
                        name: Some("worker".parse().unwrap()),
                        hub: Some("parent".to_owned()),
                        without_orbit: true,
                        ..Default::default()
                    });
                    node::exec(
                        &rt(2, Arc::new(LocalTree)),
                        &World::origin(),
                        node::Command::Init(node_req),
                    )
                    .settle()
                    .0
                    .unwrap();
                    "worker"
                }
            };

            // Prepare a competing Hub manifest + INDEX.md in a separate home, then
            // move its files aside so the destination starts empty and the rival
            // writer can publish them into `destination` mid-update.
            let dest_dir = parent_dir.join("codebases").join("dest");
            fs::create_dir_all(&dest_dir).unwrap();
            let staging_rival = work.join("rival-source");
            let rival_rt =
                seeded_local_runtime(&rival_home, &user_home, &work, 99, Arc::new(LocalTree));
            hub::exec(
                &rival_rt,
                &World::origin(),
                hub::Command::Init(Box::new(hub::SetupRequest {
                    name: Some("foreign".parse().unwrap()),
                    path: Some(staging_rival.display().to_string()),
                    without_orbit: true,
                    ..Default::default()
                })),
            )
            .settle()
            .0
            .unwrap();
            let foreign_manifest_bytes =
                fs::read(staging_rival.join("constellation.toml")).unwrap();
            let foreign_index_bytes = fs::read(staging_rival.join("INDEX.md")).unwrap();

            let canonical_dest = fs::canonicalize(&dest_dir).unwrap();
            let target_manifest = canonical_dest.join("constellation.toml");
            let target_index = canonical_dest.join("INDEX.md");

            let parent_manifest_path = parent_dir.join("constellation.toml");
            let parent_index_path = parent_dir.join("INDEX.md");
            let parent_manifest_before = fs::read(&parent_manifest_path).unwrap();
            let parent_index_before = fs::read(&parent_index_path).unwrap();
            let rows_before = Store::open(&home)
                .read()
                .unwrap()
                .workspaces()
                .all()
                .unwrap();

            let manifest_for_hook = target_manifest.clone();
            let index_for_hook = target_index.clone();
            let manifest_bytes_for_hook = foreign_manifest_bytes.clone();
            let index_bytes_for_hook = foreign_index_bytes.clone();
            let (trigger_on_read, trigger_before_publish) = match window {
                ArrivalWindow::Preflight => (Some(1), false),
                ArrivalWindow::ApplyRead => (Some(3), false),
                ArrivalWindow::LinkPublish => (None, true),
            };
            let race_tree = Arc::new(DestinationRaceTree {
                target: target_manifest.clone(),
                read_count: std::sync::atomic::AtomicUsize::new(0),
                trigger_on_read,
                trigger_before_publish,
                inject: std::sync::Mutex::new(Some(Box::new(move || {
                    fs::write(&manifest_for_hook, &manifest_bytes_for_hook).unwrap();
                    fs::write(&index_for_hook, &index_bytes_for_hook).unwrap();
                }))),
            });

            let err = run_path_update(&rt(50, race_tree), case, moving_name, &dest_dir, false)
                .unwrap_err();
            assert_eq!(err.code(), "id_conflict", "unexpected error: {err}");
            assert_eq!(fs::read(&target_manifest).unwrap(), foreign_manifest_bytes);
            assert_eq!(fs::read(&target_index).unwrap(), foreign_index_bytes);
            assert!(stage_entries(&dest_dir).is_empty());
            assert_eq!(
                fs::read(&parent_manifest_path).unwrap(),
                parent_manifest_before
            );
            assert_eq!(fs::read(&parent_index_path).unwrap(), parent_index_before);
            let rows_after = Store::open(&home)
                .read()
                .unwrap()
                .workspaces()
                .all()
                .unwrap();
            assert_eq!(rows_after, rows_before);
        }
    }
}

#[test]
fn path_only_hub_and_node_moves_into_empty_dirs_and_dry_run_still_work() {
    for case in [
        MoveCase::StandaloneHub,
        MoveCase::HubCommandOnHub,
        MoveCase::NodeCommandOnHub,
        MoveCase::NodeCommandOnNode,
    ] {
        let temp = cw_testkit::TempRoot::new("CONSTELLATION").unwrap();
        let home = temp.path().join("constellation");
        let user_home = temp.path().join("user");
        let work = temp.path().join("work");
        fs::create_dir_all(&user_home).unwrap();
        fs::create_dir_all(&work).unwrap();

        let rt =
            |seed: u8| seeded_local_runtime(&home, &user_home, &work, seed, Arc::new(LocalTree));
        let init_hub = |seed: u8, name: &str, dir: &Path| {
            hub::exec(
                &rt(seed),
                &World::origin(),
                hub::Command::Init(Box::new(hub::SetupRequest {
                    name: Some(name.parse().unwrap()),
                    path: Some(dir.display().to_string()),
                    without_orbit: true,
                    ..Default::default()
                })),
            )
            .settle()
            .0
            .unwrap();
        };

        let parent_dir = work.join("parent");
        init_hub(1, "parent", &parent_dir);

        let (moving_name, expected_is_hub, has_parent) = match case {
            MoveCase::StandaloneHub => {
                let solo_dir = work.join("solo");
                init_hub(2, "solo", &solo_dir);
                ("solo", true, false)
            }
            MoveCase::HubCommandOnHub | MoveCase::NodeCommandOnHub => {
                let child_dir = work.join("child");
                init_hub(2, "child", &child_dir);
                node::exec(
                    &rt(3),
                    &World::origin(),
                    node::Command::Register(Box::new(hub::SetupRequest {
                        path: Some(child_dir.display().to_string()),
                        hub: Some("parent".to_owned()),
                        without_orbit: true,
                        ..Default::default()
                    })),
                )
                .settle()
                .0
                .unwrap();
                ("child", true, true)
            }
            MoveCase::NodeCommandOnNode => {
                node::exec(
                    &rt(2),
                    &World::origin(),
                    node::Command::Init(Box::new(hub::SetupRequest {
                        name: Some("worker".parse().unwrap()),
                        hub: Some("parent".to_owned()),
                        without_orbit: true,
                        ..Default::default()
                    })),
                )
                .settle()
                .0
                .unwrap();
                ("worker", false, true)
            }
        };

        let dest_dir = parent_dir.join("codebases").join("moved");
        fs::create_dir_all(&dest_dir).unwrap();
        let parent_manifest_before = fs::read(parent_dir.join("constellation.toml")).unwrap();
        let rows_before = Store::open(&home)
            .read()
            .unwrap()
            .workspaces()
            .all()
            .unwrap();

        let dry = run_path_update(&rt(10), case, moving_name, &dest_dir, true).unwrap();
        assert!(dry.dry_run);
        assert!(dry.files.iter().any(|file| {
            file.path
                == fs::canonicalize(&dest_dir)
                    .unwrap()
                    .join("constellation.toml")
                && file.change == hub::FileChange::WouldCreate
        }));
        assert!(!dest_dir.join("constellation.toml").exists());
        assert_eq!(
            fs::read(parent_dir.join("constellation.toml")).unwrap(),
            parent_manifest_before
        );
        assert_eq!(
            Store::open(&home)
                .read()
                .unwrap()
                .workspaces()
                .all()
                .unwrap(),
            rows_before
        );

        let applied = run_path_update(&rt(11), case, moving_name, &dest_dir, false).unwrap();
        assert!(!applied.dry_run);
        let written = fs::read_to_string(dest_dir.join("constellation.toml")).unwrap();
        assert!(written.contains(applied.id.as_str()), "{written}");
        assert_eq!(written.contains("[hub]"), expected_is_hub, "{written}");
        assert!(stage_entries(&dest_dir).is_empty());
        if has_parent {
            assert!(
                fs::read_to_string(parent_dir.join("constellation.toml"))
                    .unwrap()
                    .contains("path = \"codebases/moved\"")
            );
        }
    }
}

#[test]
fn path_only_hub_move_dry_run_and_non_manifest_late_arrival_refuse_without_overwrite() {
    for dry_run_read in [Some(1), Some(2)] {
        let temp = cw_testkit::TempRoot::new("CONSTELLATION").unwrap();
        let home = temp.path().join("constellation");
        let user_home = temp.path().join("user");
        let work = temp.path().join("work");
        let rival_home = temp.path().join("rival-home");
        fs::create_dir_all(&user_home).unwrap();
        fs::create_dir_all(&work).unwrap();

        let rt = |seed: u8, tree_port: Arc<dyn FileTree>| {
            seeded_local_runtime(&home, &user_home, &work, seed, tree_port)
        };
        let hub_dir = work.join("workshop");
        hub::exec(
            &rt(1, Arc::new(LocalTree)),
            &World::origin(),
            hub::Command::Init(Box::new(hub::SetupRequest {
                name: Some("workshop".parse().unwrap()),
                path: Some(hub_dir.display().to_string()),
                without_orbit: true,
                ..Default::default()
            })),
        )
        .settle()
        .0
        .unwrap();

        let rival_dir = work.join("rival");
        let rival_rt =
            seeded_local_runtime(&rival_home, &user_home, &work, 99, Arc::new(LocalTree));
        hub::exec(
            &rival_rt,
            &World::origin(),
            hub::Command::Init(Box::new(hub::SetupRequest {
                name: Some("foreign".parse().unwrap()),
                path: Some(rival_dir.display().to_string()),
                without_orbit: true,
                ..Default::default()
            })),
        )
        .settle()
        .0
        .unwrap();
        let foreign_bytes = fs::read(rival_dir.join("constellation.toml")).unwrap();

        let dest_dir = work.join("dest");
        fs::create_dir_all(&dest_dir).unwrap();
        let target_manifest = fs::canonicalize(&dest_dir)
            .unwrap()
            .join("constellation.toml");
        let manifest_for_hook = target_manifest.clone();
        let bytes_for_hook = foreign_bytes.clone();
        let race_tree = Arc::new(DestinationRaceTree {
            target: target_manifest.clone(),
            read_count: std::sync::atomic::AtomicUsize::new(0),
            trigger_on_read: dry_run_read,
            trigger_before_publish: false,
            inject: std::sync::Mutex::new(Some(Box::new(move || {
                fs::write(&manifest_for_hook, &bytes_for_hook).unwrap();
            }))),
        });
        let err = run_path_update(
            &rt(2, race_tree),
            MoveCase::StandaloneHub,
            "workshop",
            &dest_dir,
            true,
        )
        .unwrap_err();
        assert_eq!(err.code(), "id_conflict", "dry_run err: {err}");
        assert_eq!(fs::read(&target_manifest).unwrap(), foreign_bytes);
    }

    // Late arrival of an unreadable/malformed file at link-publish time is also left untouched.
    let temp = cw_testkit::TempRoot::new("CONSTELLATION").unwrap();
    let home = temp.path().join("constellation");
    let user_home = temp.path().join("user");
    let work = temp.path().join("work");
    fs::create_dir_all(&user_home).unwrap();
    fs::create_dir_all(&work).unwrap();
    let rt = |seed: u8, tree_port: Arc<dyn FileTree>| {
        seeded_local_runtime(&home, &user_home, &work, seed, tree_port)
    };
    hub::exec(
        &rt(1, Arc::new(LocalTree)),
        &World::origin(),
        hub::Command::Init(Box::new(hub::SetupRequest {
            name: Some("workshop".parse().unwrap()),
            path: Some(work.join("workshop").display().to_string()),
            without_orbit: true,
            ..Default::default()
        })),
    )
    .settle()
    .0
    .unwrap();
    let dest_dir = work.join("dest");
    fs::create_dir_all(&dest_dir).unwrap();
    let target_manifest = fs::canonicalize(&dest_dir)
        .unwrap()
        .join("constellation.toml");
    let manifest_for_hook = target_manifest.clone();
    let stray_bytes = b"not a valid toml manifest [".to_vec();
    let stray_for_hook = stray_bytes.clone();
    let race_tree = Arc::new(DestinationRaceTree {
        target: target_manifest.clone(),
        read_count: std::sync::atomic::AtomicUsize::new(0),
        trigger_on_read: None,
        trigger_before_publish: true,
        inject: std::sync::Mutex::new(Some(Box::new(move || {
            fs::write(&manifest_for_hook, &stray_for_hook).unwrap();
        }))),
    });
    let err = run_path_update(
        &rt(2, race_tree),
        MoveCase::StandaloneHub,
        "workshop",
        &dest_dir,
        false,
    )
    .unwrap_err();
    assert_eq!(err.code(), "manifest_invalid", "stray err: {err}");
    assert_eq!(fs::read(&target_manifest).unwrap(), stray_bytes);
    assert!(stage_entries(&dest_dir).is_empty());
}

#[test]
fn fake_tree_refuses_an_oversized_shared_read_as_file_too_large() {
    let tree = fake::FakeTree::default();
    let path = Path::new("/work/constellation.toml");
    tree.put_file(path, b"0123456789", false);

    let err = tree.read_shared(path, 4).unwrap_err();
    assert_eq!(err.kind(), cw_base::Kind::Refused);
    assert_eq!(err.code(), "file_too_large");
    assert_eq!(
        err.to_string(),
        format!("{} is larger than 4 bytes", path.display())
    );
    assert_eq!(
        tree.read_file(path, 4).unwrap_err().code(),
        "store_too_large"
    );
    assert_eq!(
        tree.read_shared(path, 10).unwrap(),
        Some(b"0123456789".to_vec())
    );
}

#[test]
fn an_oversized_hub_manifest_on_fakes_is_refused_as_file_too_large() {
    let world = World::new();
    let dir = world.user_home.join("workshop");
    let oversized = vec![b'#'; usize::try_from(MANIFEST_LIMIT).unwrap() + 1];
    world
        .fakes
        .tree
        .put_file(&dir.join("constellation.toml"), &oversized, false);

    let err = hub::exec(
        &world.runtime,
        &World::origin(),
        hub::Command::Register(Box::new(hub::SetupRequest {
            name: Some("workshop".parse().unwrap()),
            path: Some(dir.display().to_string()),
            without_orbit: true,
            ..Default::default()
        })),
    )
    .settle()
    .0
    .unwrap_err();
    assert_eq!(err.code(), "file_too_large", "got {err}");
}

#[test]
fn hub_init_and_show_emit_orbit_tool_command_when_orbit_is_ready() {
    let world = World::with_machine(|machine| machine.with_cwd(Path::new("/work")));
    world.ready_orbit();
    let made = init_workshop(&world.runtime, false).unwrap();
    let orbit_step = made
        .next
        .iter()
        .find(|step| step.command.contains("workspace init --mcp"))
        .unwrap_or_else(|| panic!("missing Orbit next step: {:?}", made.next));
    assert!(
        orbit_step.command.starts_with("cd ") && orbit_step.command.contains(" && orbit "),
        "unexpected Orbit step: {}",
        orbit_step.command
    );

    // Seed a pending Tool::Orbit row so hub update and status exercise their
    // tool_command callers for Tool::Orbit as well.
    world
        .runtime
        .state()
        .store()
        .write(|tx| {
            tx.workspaces().put_tool(
                &made.id,
                constellation_store::contract::WorkspaceTool {
                    tool: Tool::Orbit,
                    state: constellation_store::contract::StepState::Pending,
                },
            )
        })
        .unwrap();

    let status::Outcome::Shown(status_report) =
        status::exec(&world.runtime, &World::origin(), status::Command::Show)
            .settle()
            .0
            .unwrap();
    assert!(
        status_report
            .next
            .iter()
            .any(|step| step.command.contains("workspace init --mcp")),
        "missing Orbit step in status report: {:?}",
        status_report.next
    );

    let hub::Outcome::Updated(updated) = hub::exec(
        &world.runtime,
        &World::origin(),
        hub::Command::Update(Box::new(hub::UpdateRequest {
            workspace: String::from("workshop"),
            description: Some(String::from("updated")),
            ..Default::default()
        })),
    )
    .settle()
    .0
    .unwrap() else {
        panic!("hub update did not return updated report");
    };
    let update_step = updated
        .next
        .iter()
        .find(|step| step.command.contains("workspace init --mcp"))
        .unwrap_or_else(|| panic!("missing Orbit step in hub update: {:?}", updated.next));
    assert!(
        update_step.command.starts_with("cd ") && update_step.command.contains(" && orbit "),
        "unexpected Orbit update step: {}",
        update_step.command
    );
}

#[test]
fn hub_init_with_scoped_orbit_escapes_backticks_and_newlines() {
    let world = World::new();
    world.put_program(&world.path_dir.join("orbit"), None, "orbit 0.60.0");

    let hostile_home = world.home.join("tick`id`\nroot");
    let hostile_orbit = hostile_home.join("orbit");
    world
        .fakes
        .tree
        .put_file(&hostile_orbit.join("config.toml"), b"", false);
    let mut ports = world.fakes.ports();
    ports.entropy = Arc::new(fake::FixedEntropy([7; 10]));
    let machine = Machine::new(
        &hostile_home,
        Some(&world.user_home),
        vec![world.path_dir.clone()],
    )
    .with_cwd(Path::new("/work"))
    .with_root_flag();
    let runtime = Runtime::new(
        &hostile_home,
        Host::new(Store::open(&hostile_home), machine, ports),
    )
    .with_clock(Clock::fixed(datetime!(2026-12-12 12:00 UTC)));
    let made = init_workshop(&runtime, false).unwrap();
    let orbit_step = made
        .next
        .iter()
        .find(|step| {
            step.command.contains("workspace init --mcp") || step.command.contains("sh -c")
        })
        .unwrap_or_else(|| panic!("missing Orbit next step: {:?}", made.next));
    assert!(
        !orbit_step.command.contains('`') && !orbit_step.command.chars().any(char::is_control),
        "unescaped Orbit step: {}",
        orbit_step.command
    );
}
