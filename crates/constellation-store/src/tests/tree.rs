//! The file tree and the tree digest against a real temporary directory.
#![expect(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "a test builds the tree it walks with std::fs"
)]

use std::cell::RefCell;
use std::ffi::OsString;
use std::fs;
use std::io::{self, Write as _};
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, ExitStatus};
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use crate::error::Error;
use crate::tree::{self, Change, Entry};
use crate::{digest, receipt};

/// Panic-safe child process guard that kills and reaps the child on drop (STD-03 R18).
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
                panic!("interrupted writer did not exit before the deadline");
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

/// Resets private-directory race hooks on drop so a panic or early error
/// cannot leak a hook into another test running on the same thread.
struct PrivateDirHookGuard;

impl Drop for PrivateDirHookGuard {
    fn drop(&mut self) {
        tree::BEFORE_PRIVATE_DIR_CREATE.with(|hook| *hook.borrow_mut() = None);
        tree::AFTER_PRIVATE_DIR_CREATE.with(|hook| *hook.borrow_mut() = None);
        tree::BEFORE_PRIVATE_DIR_CHMOD.with(|hook| *hook.borrow_mut() = None);
        tree::FLUSH_EVENTS.with(|events| events.borrow_mut().clear());
        tree::FINISH_FAILURE.with(|failure| failure.set(None));
    }
}

fn temp() -> cw_testkit::TempRoot {
    cw_testkit::TempRoot::new("CONSTELLATION").unwrap()
}

#[test]
fn ensure_dir_does_not_change_permissions_of_a_replacement() {
    let _guard = PrivateDirHookGuard;
    let temp = temp();
    let target = temp.path().join("target");
    let unrelated = temp.path().join("unrelated");
    let unrelated_file = unrelated.join("keep.txt");
    fs::create_dir(&unrelated).unwrap();
    fs::set_permissions(&unrelated, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(&unrelated_file, b"keep\n").unwrap();
    fs::set_permissions(&unrelated_file, fs::Permissions::from_mode(0o644)).unwrap();
    let hook_target = target.clone();
    let hook_unrelated = unrelated.clone();
    tree::AFTER_PRIVATE_DIR_CREATE.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || {
            fs::remove_dir(&hook_target).unwrap();
            std::os::unix::fs::symlink(&hook_unrelated, &hook_target).unwrap();
        }));
    });
    assert!(tree::ensure_dir(&target).is_err());
    assert_eq!(
        fs::metadata(&unrelated).unwrap().permissions().mode() & 0o777,
        0o755
    );
    assert_eq!(
        fs::metadata(&unrelated_file).unwrap().permissions().mode() & 0o777,
        0o644
    );
}

#[test]
fn ensure_dir_does_not_change_permissions_of_a_directory_replacement() {
    let _guard = PrivateDirHookGuard;
    let temp = temp();
    let target = temp.path().join("target");
    let unrelated = temp.path().join("unrelated");
    fs::create_dir(&unrelated).unwrap();
    fs::set_permissions(&unrelated, fs::Permissions::from_mode(0o755)).unwrap();
    let hook_target = target.clone();
    let hook_unrelated = unrelated.clone();
    tree::AFTER_PRIVATE_DIR_CREATE.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || {
            fs::remove_dir(&hook_target).unwrap();
            fs::rename(&hook_unrelated, &hook_target).unwrap();
        }));
    });
    assert!(tree::ensure_dir(&target).is_err());
    assert_eq!(
        fs::metadata(&target).unwrap().permissions().mode() & 0o777,
        0o755
    );
}

#[test]
fn ensure_dir_already_exists_refuses_symlink_and_preserves_existing_directory() {
    let _guard = PrivateDirHookGuard;
    let temp = temp();

    // Direct pre-existing real directory keeps its permissions.
    let existing = temp.path().join("existing");
    fs::create_dir(&existing).unwrap();
    fs::set_permissions(&existing, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(tree::ensure_dir(&existing).unwrap(), Change::Unchanged);
    assert_eq!(
        fs::metadata(&existing).unwrap().permissions().mode() & 0o777,
        0o755
    );

    // Concurrent AlreadyExists with a symlink to a directory is refused.
    let unrelated = temp.path().join("unrelated");
    fs::create_dir(&unrelated).unwrap();
    fs::set_permissions(&unrelated, fs::Permissions::from_mode(0o755)).unwrap();
    let raced_link = temp.path().join("raced-link");
    let hook_link = raced_link.clone();
    let hook_unrelated = unrelated.clone();
    tree::BEFORE_PRIVATE_DIR_CREATE.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || {
            std::os::unix::fs::symlink(&hook_unrelated, &hook_link).unwrap();
        }));
    });
    assert!(tree::ensure_dir(&raced_link).is_err());
    assert_eq!(
        fs::metadata(&unrelated).unwrap().permissions().mode() & 0o777,
        0o755
    );

    // Concurrent AlreadyExists with a legitimate real directory succeeds
    // without changing its permissions.
    let raced_dir = temp.path().join("raced-dir");
    let hook_dir = raced_dir.clone();
    tree::BEFORE_PRIVATE_DIR_CREATE.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || {
            fs::create_dir(&hook_dir).unwrap();
            fs::set_permissions(&hook_dir, fs::Permissions::from_mode(0o755)).unwrap();
        }));
    });
    assert_eq!(tree::ensure_dir(&raced_dir).unwrap(), Change::Created);
    assert_eq!(
        fs::metadata(&raced_dir).unwrap().permissions().mode() & 0o777,
        0o755
    );
}

#[test]
fn materialize_and_unpack_refuse_replaced_private_directories() {
    let _guard = PrivateDirHookGuard;
    let temp = temp();
    let unrelated = temp.path().join("unrelated");
    let unrelated_file = unrelated.join("keep.txt");
    fs::create_dir(&unrelated).unwrap();
    fs::set_permissions(&unrelated, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(&unrelated_file, b"keep\n").unwrap();
    fs::set_permissions(&unrelated_file, fs::Permissions::from_mode(0o644)).unwrap();

    // `materialize` entry point: symlink swapped onto newly created dest.
    let mat_dest = temp.path().join("mat-dest");
    let hook_mat = mat_dest.clone();
    let hook_unrelated = unrelated.clone();
    tree::AFTER_PRIVATE_DIR_CREATE.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || {
            fs::remove_dir(&hook_mat).unwrap();
            std::os::unix::fs::symlink(&hook_unrelated, &hook_mat).unwrap();
        }));
    });
    let files = [tree::TreeFile {
        path: String::from("plain.txt"),
        bytes: b"plain\n".to_vec(),
        executable: false,
    }];
    assert!(tree::materialize(&mat_dest, &files).is_err());
    assert_eq!(
        fs::metadata(&unrelated).unwrap().permissions().mode() & 0o777,
        0o755
    );
    assert_eq!(
        fs::metadata(&unrelated_file).unwrap().permissions().mode() & 0o777,
        0o644
    );

    // `unpack` entry point: symlink swapped onto newly created staging dir.
    let unpack_dest = temp.path().join("unpack-dest");
    let staging = temp.path().join("unpack-dest.partial");
    let hook_staging = staging.clone();
    let hook_unrelated = unrelated.clone();
    tree::AFTER_PRIVATE_DIR_CREATE.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || {
            fs::remove_dir(&hook_staging).unwrap();
            std::os::unix::fs::symlink(&hook_unrelated, &hook_staging).unwrap();
        }));
    });
    let bytes = archive(&[("plain.txt", b"plain\n", 0o644)]);
    assert!(tree::unpack(&bytes, &unpack_dest).is_err());
    assert_eq!(
        fs::metadata(&unrelated).unwrap().permissions().mode() & 0o777,
        0o755
    );
    assert_eq!(
        fs::metadata(&unrelated_file).unwrap().permissions().mode() & 0o777,
        0o644
    );
}

fn archive(entries: &[(&str, &[u8], u32)]) -> Vec<u8> {
    let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(
        Vec::new(),
        flate2::Compression::fast(),
    ));
    for (name, bytes, mode) in entries {
        let mut header = tar::Header::new_gnu();
        header.set_size(bytes.len() as u64);
        header.set_mode(*mode);
        header.set_entry_type(tar::EntryType::Regular);
        // `set_path` refuses `..`; write the raw name, as a hostile archive would.
        let name_field = &mut header.as_old_mut().name;
        name_field[..name.len()].copy_from_slice(name.as_bytes());
        header.set_cksum();
        builder.append(&header, *bytes).unwrap();
    }
    builder.into_inner().unwrap().finish().unwrap()
}

#[test]
fn the_tree_digest_matches_its_documented_encoding() {
    let temp = temp();
    let root = temp.path().join("tree");
    fs::create_dir_all(root.join("a")).unwrap();
    fs::write(root.join("a/b.txt"), "hello\n").unwrap();
    fs::write(root.join("run.sh"), "#!/bin/sh\n").unwrap();
    fs::set_permissions(root.join("run.sh"), fs::Permissions::from_mode(0o755)).unwrap();
    std::os::unix::fs::symlink("a/b.txt", root.join("l")).unwrap();
    // Computed independently from the encoding in `digest`'s documentation.
    assert_eq!(
        digest::tree(&root, &[]).unwrap().digest.to_string(),
        "sha256:d921a60b510a82d0c3b7c24b05587150cb04e6b1a0f85dad9c4061743dc5116c"
    );
    fs::create_dir_all(root.join(".git/objects")).unwrap();
    fs::write(root.join(".orbit"), "x").unwrap();
    fs::create_dir_all(root.join("a/.git")).unwrap();
    let left_out = digest::tree(&root, digest::TOOL_OWNED).unwrap();
    assert_eq!(left_out.excluded, vec![".git", ".orbit"]);
    assert_ne!(
        left_out.digest.to_string(),
        "sha256:d921a60b510a82d0c3b7c24b05587150cb04e6b1a0f85dad9c4061743dc5116c",
        "only top-level names are left out: a/.git counts"
    );
    fs::remove_dir_all(root.join("a/.git")).unwrap();
    assert_eq!(
        digest::tree(&root, digest::TOOL_OWNED)
            .unwrap()
            .digest
            .to_string(),
        "sha256:d921a60b510a82d0c3b7c24b05587150cb04e6b1a0f85dad9c4061743dc5116c",
        "a left-out entry is as if the tree did not hold it"
    );
    fs::set_permissions(root.join("run.sh"), fs::Permissions::from_mode(0o644)).unwrap();
    assert_ne!(
        digest::tree(&root, digest::TOOL_OWNED)
            .unwrap()
            .digest
            .to_string(),
        "sha256:d921a60b510a82d0c3b7c24b05587150cb04e6b1a0f85dad9c4061743dc5116c",
        "the executable bit is part of the digest"
    );
}

#[test]
fn an_in_memory_digest_equals_the_tree_digest_of_the_same_files_on_disk() {
    use crate::tree::TreeFile;
    let files = [
        TreeFile {
            path: String::from("a/b/c.txt"),
            bytes: b"hello\n".to_vec(),
            executable: false,
        },
        TreeFile {
            path: String::from("bin/run"),
            bytes: b"#!/bin/sh\n".to_vec(),
            executable: true,
        },
        TreeFile {
            path: String::from("top.txt"),
            bytes: Vec::new(),
            executable: false,
        },
    ];
    let temp = temp();
    let root = temp.path().join("tree");
    tree::materialize(&root, &files).unwrap();
    fs::create_dir_all(root.join("empty/inner")).unwrap();
    let on_disk = digest::tree(&root, &[]).unwrap().digest;
    assert_eq!(digest::of_files(&files, &["empty", "empty/inner"]), on_disk);
    assert_ne!(
        digest::of_files(&files, &[]),
        on_disk,
        "an explicit empty directory is part of the digest"
    );
    // A repeated directory, explicit or implied, is listed once.
    assert_eq!(
        digest::of_files(&files, &["a", "empty", "empty/inner", "empty"]),
        on_disk
    );
    assert_eq!(
        digest::implied_dirs(["a/b/c.txt", "a/x", "top.txt"]),
        ["a", "a/b"].into_iter().map(String::from).collect()
    );
}

#[test]
fn a_nested_empty_directory_lists_its_ancestors_in_memory_as_on_disk() {
    let temp = temp();
    let root = temp.path().join("tree");
    fs::create_dir_all(root.join("empty/inner/deep")).unwrap();
    let on_disk = digest::tree(&root, &[]).unwrap().digest;
    assert_eq!(
        digest::of_files(&[], &["empty/inner/deep"]),
        on_disk,
        "naming only the leaf implies its ancestors, as a disk walk lists them"
    );
    assert_eq!(
        digest::of_files(&[], &["empty/inner/deep", "empty/inner"]),
        on_disk,
        "an explicit ancestor is listed once with the implied ones"
    );
}

#[test]
fn bytes_digest_is_sha256() {
    assert_eq!(
        digest::bytes(b"").to_string(),
        "sha256:e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
}

#[test]
fn snapshots_are_owner_only_read_only_and_removable() {
    let temp = temp();
    let source = temp.path().join("source");
    fs::create_dir_all(&source).unwrap();
    fs::write(source.join("plain.txt"), b"plain").unwrap();
    let executable = source.join("run.sh");
    fs::write(&executable, b"#!/bin/sh\n").unwrap();
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o755)).unwrap();

    let snapshot = temp.path().join("snapshot");
    assert_eq!(
        tree::store_snapshot(&source, &snapshot, &[]).unwrap(),
        Change::Created
    );

    for (name, expected_mode) in [("plain.txt", 0o400), ("run.sh", 0o500)] {
        let mode = fs::metadata(snapshot.join(name))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, expected_mode, "unexpected mode for {name}");
        assert_eq!(mode & 0o077, 0, "group or other bits on {name}");
    }
    assert_eq!(
        tree::read_shared(&snapshot.join("plain.txt"), 100)
            .unwrap()
            .as_deref(),
        Some(&b"plain"[..])
    );
    assert_eq!(tree::remove_tree(&snapshot).unwrap(), Change::Removed);
    assert_eq!(tree::entry(&snapshot).unwrap(), Entry::Missing);
}

#[test]
fn unpack_keeps_execute_bits_and_lands_whole() {
    let temp = temp();
    let dest = temp.path().join("1.0.0");
    let bytes = archive(&[("orbit", b"#!/bin/sh\n", 0o755), ("NOTICE", b"n", 0o644)]);
    assert_eq!(tree::unpack(&bytes, &dest).unwrap(), Change::Created);
    assert_eq!(
        tree::entry(&dest.join("orbit")).unwrap(),
        Entry::File { executable: true }
    );
    assert_eq!(
        tree::entry(&dest.join("NOTICE")).unwrap(),
        Entry::File { executable: false }
    );
    assert_eq!(
        tree::unpack(&bytes, &dest).unwrap_err().code(),
        "path_occupied"
    );
}

#[test]
fn unpack_refuses_an_entry_that_leaves_the_directory_and_keeps_nothing() {
    let temp = temp();
    let dest = temp.path().join("1.0.0");
    let bytes = archive(&[("ok", b"x", 0o644), ("../escape", b"x", 0o644)]);
    assert_eq!(
        tree::unpack(&bytes, &dest).unwrap_err().code(),
        "archive_refused"
    );
    assert_eq!(tree::entry(&dest).unwrap(), Entry::Missing);
    assert_eq!(
        tree::entry(&temp.path().join("escape")).unwrap(),
        Entry::Missing
    );
    let partial = temp.path().join("1.0.0.partial");
    assert_eq!(tree::entry(&partial).unwrap(), Entry::Missing);
}

#[test]
fn unpack_refuses_bytes_that_are_not_an_archive() {
    let temp = temp();
    let err = tree::unpack(b"not gzip", &temp.path().join("x")).unwrap_err();
    assert_eq!(err.code(), "archive_unreadable");
}

#[test]
fn a_staged_directory_is_published_whole_and_never_over_anything() {
    let temp = temp();
    let staged = temp.path().join("stage");
    let file = tree::TreeFile {
        path: String::from("tool"),
        bytes: b"binary".to_vec(),
        executable: true,
    };
    tree::materialize(&staged, std::slice::from_ref(&file)).unwrap();
    fs::write(temp.path().join("unrelated"), "keep").unwrap();

    let taken = temp.path().join("taken");
    fs::write(&taken, "mine").unwrap();
    let empty = temp.path().join("empty");
    fs::create_dir(&empty).unwrap();
    let dangling = temp.path().join("dangling");
    std::os::unix::fs::symlink("nowhere", &dangling).unwrap();
    for dest in [&taken, &empty, &dangling] {
        let err = tree::publish_dir(&staged, dest).unwrap_err();
        assert_eq!(err.code(), "path_occupied", "{dest:?}: {err}");
        assert_eq!(fs::read(staged.join("tool")).unwrap(), b"binary");
    }
    assert_eq!(fs::read_to_string(&taken).unwrap(), "mine");
    assert_eq!(fs::read_dir(&empty).unwrap().count(), 0);
    assert_eq!(fs::read_link(&dangling).unwrap(), Path::new("nowhere"));

    let dest = temp.path().join("1.0.0");
    assert_eq!(tree::publish_dir(&staged, &dest).unwrap(), Change::Created);
    assert!(!staged.exists());
    assert_eq!(fs::read(dest.join("tool")).unwrap(), b"binary");
    for path in [dest.clone(), dest.join("tool")] {
        let mode = fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700, "{path:?}");
    }
    assert_eq!(
        fs::read_to_string(temp.path().join("unrelated")).unwrap(),
        "keep"
    );
}

#[test]
fn links_are_made_once_swapped_atomically_and_never_replace_a_file() {
    let temp = temp();
    let link = temp.path().join("bin-orbit");
    assert_eq!(
        tree::swap_link(&link, Path::new("one")).unwrap(),
        Change::Created
    );
    assert_eq!(
        tree::swap_link(&link, Path::new("one")).unwrap(),
        Change::Unchanged
    );
    assert_eq!(
        tree::swap_link(&link, Path::new("two")).unwrap(),
        Change::Replaced
    );
    assert_eq!(
        tree::entry(&link).unwrap(),
        Entry::Link {
            target: "two".into()
        }
    );
    assert_eq!(
        tree::link(&link, Path::new("two")).unwrap(),
        Change::Unchanged
    );
    assert_eq!(tree::link(&link, Path::new("other")).unwrap(), Change::Kept);
    let file = temp.path().join("file");
    fs::write(&file, "x").unwrap();
    assert_eq!(
        tree::swap_link(&file, Path::new("one")).unwrap_err().code(),
        "path_occupied"
    );
    assert_eq!(
        tree::remove_link(&file).unwrap_err().code(),
        "path_occupied"
    );
    assert_eq!(tree::remove_link(&link).unwrap(), Change::Removed);
    assert_eq!(tree::remove_link(&link).unwrap(), Change::Unchanged);
}

#[test]
fn files_are_written_when_they_differ_and_created_only_once() {
    let temp = temp();
    let path = temp.path().join("f");
    assert_eq!(tree::write_file(&path, b"a").unwrap(), Change::Created);
    assert_eq!(tree::write_file(&path, b"a").unwrap(), Change::Unchanged);
    assert_eq!(tree::write_file(&path, b"ab").unwrap(), Change::Replaced);
    assert_eq!(tree::create_file(&path, b"ab").unwrap(), Change::Unchanged);
    assert_eq!(tree::create_file(&path, b"other").unwrap(), Change::Kept);
    assert_eq!(
        tree::read_file(&path, 10).unwrap().as_deref(),
        Some(&b"ab"[..])
    );
}

fn sorted_names(dir: &Path) -> Vec<OsString> {
    let mut names: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    names.sort();
    names
}

fn spawn_interrupted_writer(
    temp: &cw_testkit::TempRoot,
    path: &Path,
    journal: &Path,
    phase: &str,
) -> ExitStatus {
    let child = temp
        .command(std::env::current_exe().unwrap())
        .arg("--exact")
        .arg("tests::tree::interrupted_template_writer_child")
        .env("CONSTELLATION_INTERRUPTED_TEMPLATE", path)
        .env("CONSTELLATION_INTERRUPTED_JOURNAL", journal)
        .env("CONSTELLATION_INTERRUPTED_PHASE", phase)
        .spawn()
        .unwrap();
    let mut guard = ChildGuard::new(child);
    guard.wait_until(Instant::now() + Duration::from_secs(10))
}

#[test]
fn a_failed_partial_template_write_is_removed_and_retry_creates_the_full_file() {
    let temp = temp();
    let path = temp.path().join("template.md");
    let journal = temp.path().join("journal");
    let bytes = b"complete template contents\n";
    let failed = tree::create_shared_with_writer(
        &path,
        bytes,
        false,
        &journal,
        |file, staged, contents, _mode| {
            file.write_all(&contents[..7])
                .map_err(|source| crate::tree::io_error("write", staged, source))?;
            Err(crate::tree::io_error(
                "write",
                staged,
                io::Error::other("simulated interrupted template write"),
            ))
        },
    );
    assert!(failed.is_err());
    assert_eq!(tree::entry(&path).unwrap(), Entry::Missing);

    assert_eq!(
        tree::create_shared(&path, bytes, false, &journal).unwrap(),
        Change::Created
    );
    assert_eq!(
        tree::read_shared(&path, 100).unwrap().as_deref(),
        Some(&bytes[..])
    );
    assert_eq!(
        tree::create_shared(&path, bytes, false, &journal).unwrap(),
        Change::Unchanged
    );
}

#[test]
fn create_shared_keeps_a_stage_shaped_destination_distinct_from_its_stage() {
    let temp = temp();
    let dir = temp.path().join("templates");
    fs::create_dir(&dir).unwrap();
    let path = dir.join(".cw-staged.0123456789abcdef0123456789abcdef.partial");
    let journal = temp.path().join("journal");
    let bytes = b"complete template contents\n";

    assert_eq!(
        tree::create_shared(&path, bytes, false, &journal).unwrap(),
        Change::Created
    );
    assert_eq!(
        tree::read_shared(&path, 100).unwrap().as_deref(),
        Some(&bytes[..])
    );
    assert_eq!(
        tree::create_shared(&path, bytes, false, &journal).unwrap(),
        Change::Unchanged
    );
    let names: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(names, [path.file_name().unwrap()]);
}

#[test]
fn interrupted_template_writer_child() {
    let Some(path) = std::env::var_os("CONSTELLATION_INTERRUPTED_TEMPLATE") else {
        return;
    };
    let journal = PathBuf::from(std::env::var_os("CONSTELLATION_INTERRUPTED_JOURNAL").unwrap());
    let phase = std::env::var("CONSTELLATION_INTERRUPTED_PHASE").unwrap();
    let path = PathBuf::from(path);
    let _ = tree::create_shared_with_writer(
        &path,
        b"complete template contents\n",
        false,
        &journal,
        |file, staged, contents, _| match phase.as_str() {
            "create" => std::process::exit(73),
            "write" => {
                file.write_all(&contents[..7])
                    .map_err(|source| crate::tree::io_error("write", staged, source))?;
                std::process::exit(73);
            }
            "after_link" => {
                file.write_all(contents)
                    .and_then(|()| file.sync_all())
                    .map_err(|source| crate::tree::io_error("write", staged, source))?;
                fs::hard_link(staged, &path)
                    .map_err(|source| crate::tree::io_error("link", &path, source))?;
                std::process::exit(73);
            }
            other => panic!("unexpected phase {other}"),
        },
    );
    panic!("the writer did not interrupt the child");
}

#[test]
fn an_abrupt_template_write_leaves_no_stage_after_retry() {
    let bytes = b"complete template contents\n";
    for (phase, expected_change) in [
        ("create", Change::Created),
        ("write", Change::Created),
        ("after_link", Change::Unchanged),
    ] {
        let temp = temp();
        let dir = temp.path().join("workspace");
        fs::create_dir(&dir).unwrap();
        let journal = temp.path().join("journal");
        let path = dir.join("template.md");

        let status = spawn_interrupted_writer(&temp, &path, &journal, phase);
        assert_eq!(status.code(), Some(73), "phase={phase}");

        let before_retry = sorted_names(&dir);
        assert!(
            before_retry
                .iter()
                .any(|name| name.to_string_lossy().starts_with(".cw-staged.")),
            "phase={phase} should leave an abandoned stage before retry: {before_retry:?}"
        );

        assert_eq!(
            tree::create_shared(&path, bytes, false, &journal).unwrap(),
            expected_change,
            "phase={phase}"
        );
        assert_eq!(fs::read(&path).unwrap(), bytes, "phase={phase}");
        assert_eq!(
            sorted_names(&dir),
            vec![OsString::from("template.md")],
            "phase={phase}"
        );
        assert_eq!(
            tree::entry(&journal).unwrap(),
            Entry::Missing,
            "phase={phase} should prune the empty journal"
        );
    }
}

#[test]
fn retry_preserves_unrelated_ambiguous_and_live_stages() {
    let temp = temp();
    let dir = temp.path().join("workspace");
    fs::create_dir(&dir).unwrap();
    let journal = temp.path().join("journal");
    let path = dir.join("template.md");
    let bytes = b"complete template contents\n";

    // Produce one genuinely abandoned stage via abrupt child exit.
    let status = spawn_interrupted_writer(&temp, &path, &journal, "write");
    assert_eq!(status.code(), Some(73));

    // Unrelated pre-existing user file.
    let unrelated = dir.join("notes.txt");
    fs::write(&unrelated, b"user notes\n").unwrap();

    // Unowned file matching the stage name pattern with no owner record.
    let unowned_stage = dir.join(".cw-staged.deadbeef.partial");
    fs::write(&unowned_stage, &bytes[..7]).unwrap();

    // Recorded stage whose bytes do not match a prefix of the template (ambiguous).
    let tampered_name = ".cw-staged.1111222233334444.partial";
    let tampered_stage = dir.join(tampered_name);
    fs::write(&tampered_stage, b"user edited content\n").unwrap();
    let real_dir = fs::canonicalize(&dir).unwrap();
    let expected_sha256 = digest::bytes(bytes).hex().to_owned();
    let tampered_record = serde_json::json!({
        "schema": 1,
        "target_dir": real_dir.to_str().unwrap(),
        "target_name": "template.md",
        "staged_name": tampered_name,
        "expected_sha256": expected_sha256,
        "expected_len": bytes.len(),
    });
    fs::write(
        journal.join("1111222233334444.stage"),
        serde_json::to_vec(&tampered_record).unwrap(),
    )
    .unwrap();

    // Even matching content cannot prove ownership with a mismatched record name.
    let mut mismatched = tampered_record.clone();
    mismatched["staged_name"] = serde_json::json!(".cw-staged.deadbeef.partial");
    fs::write(
        journal.join("badc0de.stage"),
        serde_json::to_vec(&mismatched).unwrap(),
    )
    .unwrap();

    // Recorded stage replaced by a symlink (ambiguous / not a regular file).
    let link_stage_name = ".cw-staged.5555666677778888.partial";
    let link_stage = dir.join(link_stage_name);
    std::os::unix::fs::symlink(&unrelated, &link_stage).unwrap();
    let link_record = serde_json::json!({
        "schema": 1,
        "target_dir": real_dir.to_str().unwrap(),
        "target_name": "template.md",
        "staged_name": link_stage_name,
        "expected_sha256": expected_sha256,
        "expected_len": bytes.len(),
    });
    fs::write(
        journal.join("5555666677778888.stage"),
        serde_json::to_vec(&link_record).unwrap(),
    )
    .unwrap();

    // Corrupt owner record in journal.
    fs::write(journal.join("corrupt.stage"), b"{not json").unwrap();

    // Concurrent live writer paused while holding its locks on the stage and owner record.
    let (entered_tx, entered_rx) = mpsc::sync_channel(1);
    let (release_tx, release_rx) = mpsc::sync_channel(1);
    let live_path = path.clone();
    let live_journal = journal.clone();
    let live_handle = std::thread::spawn(move || {
        tree::create_shared_with_writer(
            &live_path,
            bytes,
            false,
            &live_journal,
            |file, staged, contents, _| {
                file.write_all(&contents[..5])
                    .map_err(|source| crate::tree::io_error("write", staged, source))?;
                entered_tx.send(staged.to_path_buf()).unwrap();
                release_rx.recv().unwrap();
                file.write_all(&contents[5..])
                    .and_then(|()| file.sync_all())
                    .map_err(|source| crate::tree::io_error("write", staged, source))
            },
        )
    });

    let live_staged = entered_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("live writer did not enter staging");

    // Concurrent retry reconciles only the dead abandoned stage and publishes the template.
    assert_eq!(
        tree::create_shared(&path, bytes, false, &journal).unwrap(),
        Change::Created
    );
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert!(
        live_staged.exists(),
        "retry must not delete a live writer's active stage"
    );

    release_tx.send(()).unwrap();
    assert_eq!(live_handle.join().unwrap().unwrap(), Change::Unchanged);
    assert!(
        !live_staged.exists(),
        "live writer removes its own stage on completion"
    );

    let mut expected_names = vec![
        OsString::from(".cw-staged.1111222233334444.partial"),
        OsString::from(".cw-staged.5555666677778888.partial"),
        OsString::from(".cw-staged.deadbeef.partial"),
        OsString::from("notes.txt"),
        OsString::from("template.md"),
    ];
    expected_names.sort();
    assert_eq!(sorted_names(&dir), expected_names);
    assert_eq!(fs::read(&unrelated).unwrap(), b"user notes\n");
    assert_eq!(fs::read(&unowned_stage).unwrap(), &bytes[..7]);
    assert_eq!(fs::read(&tampered_stage).unwrap(), b"user edited content\n");
    assert_eq!(
        tree::entry(&link_stage).unwrap(),
        Entry::Link { target: unrelated }
    );
}

/// The owner record JSON for a stage of `template.md` in `dir`.
fn owner_record(dir: &Path, token: &str, bytes: &[u8]) -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({
        "schema": 1,
        "target_dir": fs::canonicalize(dir).unwrap().to_str().unwrap(),
        "target_name": "template.md",
        "staged_name": format!(".cw-staged.{token}.partial"),
        "expected_sha256": digest::bytes(bytes).hex(),
        "expected_len": bytes.len(),
    }))
    .unwrap()
}

#[test]
fn an_owner_record_interrupted_after_its_link_is_reclaimed_on_retry() {
    let bytes = b"complete template contents\n";
    let temp = temp();
    let dir = temp.path().join("workspace");
    fs::create_dir(&dir).unwrap();
    let journal = temp.path().join("journal");
    fs::create_dir(&journal).unwrap();
    fs::set_permissions(&journal, fs::Permissions::from_mode(0o700)).unwrap();
    let path = dir.join("template.md");

    // The attempt linked `.tmp.<token>` to `<token>.stage` and died before
    // unlinking the temporary name; no workspace stage exists yet.
    let linked = "00112233445566778899aabbccddeeff";
    fs::write(
        journal.join(format!(".tmp.{linked}")),
        owner_record(&dir, linked, bytes),
    )
    .unwrap();
    fs::hard_link(
        journal.join(format!(".tmp.{linked}")),
        journal.join(format!("{linked}.stage")),
    )
    .unwrap();
    // The attempt died before linking: only the temporary name exists.
    let unlinked = "ffeeddccbbaa99887766554433221100";
    fs::write(
        journal.join(format!(".tmp.{unlinked}")),
        owner_record(&dir, unlinked, bytes),
    )
    .unwrap();

    assert_eq!(
        tree::create_shared(&path, bytes, false, &journal).unwrap(),
        Change::Created
    );
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert_eq!(sorted_names(&dir), vec![OsString::from("template.md")]);
    assert_eq!(
        tree::entry(&journal).unwrap(),
        Entry::Missing,
        "both owned names are removed and the journal is pruned"
    );
}

#[test]
fn retry_preserves_live_unowned_and_ambiguous_temporary_owner_records() {
    let bytes = b"complete template contents\n";
    let temp = temp();
    let dir = temp.path().join("workspace");
    fs::create_dir(&dir).unwrap();
    let journal = temp.path().join("journal");
    fs::create_dir(&journal).unwrap();
    fs::set_permissions(&journal, fs::Permissions::from_mode(0o700)).unwrap();
    let path = dir.join("template.md");
    let tmp = |token: &str| journal.join(format!(".tmp.{token}"));

    // A live writer holds its lock on the temporary record.
    let live = "1000000000000000000000000000000a";
    fs::write(tmp(live), owner_record(&dir, live, bytes)).unwrap();
    let live_file = fs::File::open(tmp(live)).unwrap();
    live_file.lock().unwrap();

    // A record for another target belongs to another reconcile.
    let other = "2000000000000000000000000000000b";
    let mut foreign: serde_json::Value =
        serde_json::from_slice(&owner_record(&dir, other, bytes)).unwrap();
    foreign["target_name"] = serde_json::json!("other.md");
    fs::write(tmp(other), serde_json::to_vec(&foreign).unwrap()).unwrap();

    // Corrupt, empty and mismatched-name records prove no ownership.
    fs::write(tmp("3000000000000000000000000000000c"), b"{not json").unwrap();
    fs::write(tmp("4000000000000000000000000000000d"), b"").unwrap();
    let mismatched = "5000000000000000000000000000000e";
    fs::write(
        tmp(mismatched),
        owner_record(&dir, "6000000000000000000000000000000f", bytes),
    )
    .unwrap();

    // A second name that is not the committed record is ambiguous.
    let elsewhere = "70000000000000000000000000000010";
    fs::write(tmp(elsewhere), owner_record(&dir, elsewhere, bytes)).unwrap();
    fs::hard_link(tmp(elsewhere), journal.join("user-copy")).unwrap();

    // A workspace file under the staged name means a stage may exist.
    let staged = "80000000000000000000000000000011";
    fs::write(tmp(staged), owner_record(&dir, staged, bytes)).unwrap();
    fs::write(dir.join(format!(".cw-staged.{staged}.partial")), b"x").unwrap();

    let before = sorted_names(&journal);
    assert_eq!(
        tree::create_shared(&path, bytes, false, &journal).unwrap(),
        Change::Created
    );
    assert_eq!(sorted_names(&journal), before);
    drop(live_file);
}

/// An existing, empty, owner-only journal directory: the state a writer sees
/// when another writer has not yet pruned it.
fn empty_private_journal(temp: &cw_testkit::TempRoot) -> PathBuf {
    let journal = temp.path().join("journal");
    fs::create_dir(&journal).unwrap();
    fs::set_permissions(&journal, fs::Permissions::from_mode(0o700)).unwrap();
    journal
}

/// The operating system's kind for a failed listing of a journal, or `None`
/// when the error is anything else.
fn journal_listing_kind(err: &cw_base::Error) -> Option<io::ErrorKind> {
    let Some(Error::Io {
        action: "list",
        source,
        ..
    }) = err.downcast_ref::<crate::error::Error>()
    else {
        return None;
    };
    Some(source.kind())
}

#[test]
fn a_journal_pruned_after_inspection_does_not_fail_an_unrelated_create() {
    let temp = temp();
    let journal = empty_private_journal(&temp);
    let first_dir = temp.path().join("first");
    let second_dir = temp.path().join("second");
    fs::create_dir(&first_dir).unwrap();
    fs::create_dir(&second_dir).unwrap();
    let first = first_dir.join("template.md");
    let second = second_dir.join("template.md");
    let bytes = b"complete template contents\n";

    // Writer B creates its own template between writer A's inspection of the
    // journal and A's listing of it. B prunes the journal it leaves empty.
    let second_outcome: Rc<RefCell<Option<Result<Change, cw_base::Error>>>> =
        Rc::new(RefCell::new(None));
    let hook_outcome = Rc::clone(&second_outcome);
    let (hook_second, hook_journal) = (second.clone(), journal.clone());
    tree::BEFORE_JOURNAL_LIST.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || {
            *hook_outcome.borrow_mut() = Some(tree::create_shared(
                &hook_second,
                bytes,
                false,
                &hook_journal,
            ));
        }));
    });

    assert_eq!(
        tree::create_shared(&first, bytes, false, &journal).unwrap(),
        Change::Created
    );
    let second_result = second_outcome
        .borrow_mut()
        .take()
        .expect("the hook did not run before the journal was listed");
    assert_eq!(second_result.unwrap(), Change::Created);
    assert_eq!(
        tree::read_shared(&first, 100).unwrap().as_deref(),
        Some(&bytes[..])
    );
    assert_eq!(
        tree::read_shared(&second, 100).unwrap().as_deref(),
        Some(&bytes[..])
    );
    assert_eq!(tree::entry(&journal).unwrap(), Entry::Missing);
}

#[test]
fn a_journal_replaced_by_a_file_after_inspection_still_fails_the_create() {
    let temp = temp();
    let journal = empty_private_journal(&temp);
    let path = temp.path().join("template.md");
    let bytes = b"complete template contents\n";

    let hook_journal = journal.clone();
    tree::BEFORE_JOURNAL_LIST.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || {
            fs::remove_dir(&hook_journal).unwrap();
            fs::write(&hook_journal, b"not a directory\n").unwrap();
        }));
    });

    let err = tree::create_shared(&path, bytes, false, &journal).unwrap_err();
    assert_eq!(
        journal_listing_kind(&err),
        Some(io::ErrorKind::NotADirectory)
    );
    assert_eq!(tree::entry(&path).unwrap(), Entry::Missing);
    assert_eq!(fs::read(&journal).unwrap(), b"not a directory\n");
}

#[test]
fn an_unreadable_journal_after_inspection_still_fails_the_create() {
    let temp = temp();
    let journal = empty_private_journal(&temp);
    let path = temp.path().join("template.md");
    let bytes = b"complete template contents\n";

    // Inject the listing error at the filesystem boundary, independently of host privileges.
    tree::JOURNAL_LIST_DENIED.with(|failure| failure.set(true));
    let err = tree::create_shared(&path, bytes, false, &journal).unwrap_err();
    assert_eq!(
        journal_listing_kind(&err),
        Some(io::ErrorKind::PermissionDenied)
    );
    assert_eq!(tree::entry(&path).unwrap(), Entry::Missing);
}

#[test]
fn a_template_file_whose_name_fills_the_component_limit_is_created() {
    let temp = temp();
    let dir = temp.path().join("templates");
    fs::create_dir(&dir).unwrap();
    let journal = temp.path().join("journal");
    let path = dir.join("a".repeat(255));
    let bytes = b"long name template\n";
    assert_eq!(
        tree::create_shared(&path, bytes, false, &journal).unwrap(),
        Change::Created
    );
    assert_eq!(
        tree::read_shared(&path, 100).unwrap().as_deref(),
        Some(&bytes[..])
    );
    assert_eq!(
        tree::create_shared(&path, bytes, false, &journal).unwrap(),
        Change::Unchanged
    );
    assert_eq!(sorted_names(&dir), vec![path.file_name().unwrap()]);
}

#[test]
fn a_file_created_while_a_template_is_staged_is_kept() {
    let temp = temp();
    let path = temp.path().join("template.md");
    let journal = temp.path().join("journal");
    let result = tree::create_shared_with_writer(
        &path,
        b"template contents\n",
        false,
        &journal,
        |file, staged, contents, _mode| {
            file.write_all(contents)
                .map_err(|source| crate::tree::io_error("write", staged, source))?;
            fs::write(&path, b"concurrent user file\n")
                .map_err(|source| crate::tree::io_error("write", &path, source))
        },
    );

    assert_eq!(result.unwrap(), Change::Kept);
    assert_eq!(
        tree::read_shared(&path, 100).unwrap().as_deref(),
        Some(&b"concurrent user file\n"[..])
    );
}

#[test]
fn programs_are_found_in_order_and_resolved_through_links() {
    let temp = temp();
    let first = temp.path().join("first");
    let second = temp.path().join("second");
    fs::create_dir_all(&first).unwrap();
    fs::create_dir_all(&second).unwrap();
    fs::write(second.join("tool"), "#!/bin/sh\n").unwrap();
    fs::set_permissions(second.join("tool"), fs::Permissions::from_mode(0o755)).unwrap();
    std::os::unix::fs::symlink(second.join("tool"), first.join("tool")).unwrap();
    fs::write(first.join("plain"), "x").unwrap();
    let found = tree::programs(&[first.clone(), second.clone()], "tool".as_ref());
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].path, first.join("tool"));
    assert_eq!(
        found[0].resolved,
        fs::canonicalize(second.join("tool")).unwrap()
    );
    assert!(
        tree::programs(&[first], "plain".as_ref()).is_empty(),
        "not executable"
    );
}

#[test]
fn a_receipt_reads_back_as_written() {
    let text = concat!(
        r#"{"tool":"orbit","version":"0.60.0","#,
        r#""digest":"sha256:e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855","#,
        r#""source_url":"https://example.test/a.tar.gz","verified":"signature","key":"k","#,
        r#""verified_at":"2026-12-12T00:00:00Z"}"#
    )
    .as_bytes();
    let parsed = receipt::parse_receipt(Path::new("receipt.json"), text).unwrap();
    let again = receipt::render_receipt(&parsed).unwrap();
    assert_eq!(
        receipt::parse_receipt(Path::new("r"), &again).unwrap(),
        parsed
    );
    let err = receipt::parse_receipt(Path::new("r"), b"{}").unwrap_err();
    assert_eq!(err.code(), "receipt_invalid");
}

#[test]
fn temporary_record_inspection_errors_are_reported_and_preserved() {
    use std::sync::{Arc, Mutex};
    use tracing::field::{Field, Visit};
    use tracing::span::{Attributes, Id, Record};
    use tracing::{Event, Metadata, Subscriber};

    struct Capture(Arc<Mutex<Vec<String>>>);
    struct Fields(String);
    impl Visit for Fields {
        fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
            use std::fmt::Write as _;
            write!(self.0, "{}={value:?} ", field.name()).unwrap();
        }
    }
    impl Subscriber for Capture {
        fn enabled(&self, _: &Metadata<'_>) -> bool {
            true
        }
        fn new_span(&self, _: &Attributes<'_>) -> Id {
            Id::from_u64(1)
        }
        fn record(&self, _: &Id, _: &Record<'_>) {}
        fn record_follows_from(&self, _: &Id, _: &Id) {}
        fn event(&self, event: &Event<'_>) {
            let mut fields = Fields(String::new());
            event.record(&mut fields);
            self.0.lock().unwrap().push(fields.0);
        }
        fn enter(&self, _: &Id) {}
        fn exit(&self, _: &Id) {}
    }

    for operation in [
        "initial",
        "identity",
        "file",
        "file_final",
        "lock",
        "committed",
        "staged",
        "missing",
        "live",
    ] {
        let temp = temp();
        let dir = temp.path().join("workspace");
        let journal = temp.path().join("journal");
        fs::create_dir(&dir).unwrap();
        fs::create_dir(&journal).unwrap();
        fs::set_permissions(&journal, fs::Permissions::from_mode(0o700)).unwrap();
        let token = "00112233445566778899aabbccddeeff";
        let record = journal.join(format!(".tmp.{token}"));
        let bytes = b"template\n";
        let original = owner_record(&dir, token, bytes);
        fs::write(&record, &original).unwrap();
        let live_file = if operation == "live" {
            let file = fs::File::open(&record).unwrap();
            file.lock().unwrap();
            Some(file)
        } else {
            None
        };
        let events = Arc::new(Mutex::new(Vec::new()));
        let subscriber = Capture(Arc::clone(&events));
        tree::TMP_FAILURE.with(|failure| failure.set((operation != "live").then_some(operation)));
        let result = tracing::subscriber::with_default(subscriber, || {
            tree::create_shared(&dir.join("template.md"), bytes, false, &journal)
        });
        tree::TMP_FAILURE.with(|failure| failure.set(None));
        assert_eq!(result.unwrap(), Change::Created);
        assert_eq!(fs::read(&record).unwrap(), original);
        let events = events.lock().unwrap();
        if operation == "missing" || operation == "live" {
            assert!(events.is_empty(), "{operation}: {events:?}");
            drop(live_file);
            continue;
        }
        let cause = if operation == "lock" {
            "injected lock failure"
        } else {
            "injected inspection failure"
        };
        assert!(
            events
                .iter()
                .any(|event| event.contains(cause) && event.contains(record.to_str().unwrap())),
            "{operation}: {events:?}"
        );
    }
}

#[test]
fn unpack_and_materialize_keep_owner_only_modes_under_restrictive_umask() {
    let temp = temp();
    let root = temp.path();
    let output = temp
        .command("sh")
        .args(["-c", "umask 0400 && exec \"$@\"", "sh"])
        .arg(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "tests::tree::unpack_and_materialize_owner_only_under_restrictive_umask_child",
        ])
        .env("CONSTELLATION_UMASK_TEST_DIR", root)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "child failed ({}):\nstdout:\n{}\nstderr:\n{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    let unpacked = root.join("unpack-parent/nested/1.0.0");
    for dir in [
        root.join("unpack-parent"),
        root.join("unpack-parent/nested"),
        unpacked.clone(),
        unpacked.join("sub"),
        unpacked.join("sub/inner"),
        unpacked.join("bin"),
    ] {
        let mode = fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700, "unpack dir {}: got {mode:04o}", dir.display());
    }
    let exec_mode = fs::metadata(unpacked.join("bin/run"))
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(exec_mode, 0o700, "unpack executable: got {exec_mode:04o}");
    let plain_mode = fs::metadata(unpacked.join("sub/inner/plain.txt"))
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(plain_mode, 0o600, "unpack file: got {plain_mode:04o}");

    let materialized = root.join("mat-parent/nested/tree");
    for dir in [
        root.join("mat-parent"),
        root.join("mat-parent/nested"),
        materialized.clone(),
        materialized.join("sub"),
        materialized.join("bin"),
    ] {
        let mode = fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(
            mode,
            0o700,
            "materialize dir {}: got {mode:04o}",
            dir.display()
        );
    }
    let mat_exec_mode = fs::metadata(materialized.join("bin/run"))
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(
        mat_exec_mode, 0o700,
        "materialize executable: got {mat_exec_mode:04o}"
    );
    let mat_plain_mode = fs::metadata(materialized.join("sub/plain.txt"))
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(
        mat_plain_mode, 0o600,
        "materialize file: got {mat_plain_mode:04o}"
    );

    let existing_ancestor = root.join("existing-ancestor");
    assert_eq!(
        fs::metadata(&existing_ancestor)
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o755,
        "existing ancestor permissions must remain untouched"
    );
    for dir in [
        existing_ancestor.join("child"),
        existing_ancestor.join("child/leaf"),
    ] {
        let mode = fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(
            mode,
            0o700,
            "ensure_dir child {}: got {mode:04o}",
            dir.display()
        );
    }

    let unrelated = root.join("unrelated-umask");
    assert_eq!(
        fs::metadata(&unrelated).unwrap().permissions().mode() & 0o777,
        0o755,
        "unrelated dir replaced before chmod under restrictive umask must remain 0755"
    );
    assert_eq!(
        fs::metadata(unrelated.join("keep.txt"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o644,
        "unrelated file must remain 0644"
    );
}

#[test]
fn unpack_and_materialize_owner_only_under_restrictive_umask_child() {
    let Some(root) = std::env::var_os("CONSTELLATION_UMASK_TEST_DIR") else {
        return;
    };
    let _guard = PrivateDirHookGuard;
    let root = PathBuf::from(root);
    let bytes = archive(&[
        ("bin/run", b"#!/bin/sh\n", 0o755),
        ("sub/inner/plain.txt", b"plain\n", 0o644),
    ]);
    let unpacked = root.join("unpack-parent/nested/1.0.0");
    assert_eq!(tree::unpack(&bytes, &unpacked).unwrap(), Change::Created);

    let files = [
        tree::TreeFile {
            path: String::from("bin/run"),
            bytes: b"#!/bin/sh\n".to_vec(),
            executable: true,
        },
        tree::TreeFile {
            path: String::from("sub/plain.txt"),
            bytes: b"plain\n".to_vec(),
            executable: false,
        },
    ];
    let materialized = root.join("mat-parent/nested/tree");
    assert_eq!(
        tree::materialize(&materialized, &files).unwrap(),
        Change::Created
    );

    // Each file's flush must already see its final mode: the mode is part of
    // what the flush makes durable before the tree is published. Under this
    // umask the cleared bits would show here if the mode were set after it.
    let flushed = tree::FLUSHED_MODES.with(|modes| modes.borrow().clone());
    assert_eq!(
        flushed,
        [0o700_u32, 0o600, 0o700, 0o600],
        "unpack then materialize, per file"
    );

    let existing_ancestor = root.join("existing-ancestor");
    fs::create_dir(&existing_ancestor).unwrap();
    fs::set_permissions(&existing_ancestor, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(
        tree::ensure_dir(&existing_ancestor.join("child/leaf")).unwrap(),
        Change::Created
    );

    // Under umask 0400 the permission update actually executes; replacing the
    // directory right before chmod must leave the replacement untouched and
    // fail identity verification.
    let unrelated = root.join("unrelated-umask");
    fs::create_dir(&unrelated).unwrap();
    fs::set_permissions(&unrelated, fs::Permissions::from_mode(0o755)).unwrap();
    let keep = unrelated.join("keep.txt");
    fs::write(&keep, b"keep\n").unwrap();
    fs::set_permissions(&keep, fs::Permissions::from_mode(0o644)).unwrap();
    let raced = root.join("raced-before-chmod");
    let hook_raced = raced.clone();
    let hook_unrelated = unrelated.clone();
    tree::BEFORE_PRIVATE_DIR_CHMOD.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || {
            fs::remove_dir(&hook_raced).unwrap();
            std::os::unix::fs::symlink(&hook_unrelated, &hook_raced).unwrap();
        }));
    });
    assert!(tree::ensure_dir(&raced).is_err());
}

#[test]
fn a_file_mode_or_flush_failure_is_an_io_error_before_publication() {
    let temp = temp();
    let bytes = archive(&[("bin/run", b"#!/bin/sh\n", 0o755)]);
    let files = [tree::TreeFile {
        path: String::from("bin/run"),
        bytes: b"#!/bin/sh\n".to_vec(),
        executable: true,
    }];
    for step in ["mode", "sync"] {
        let dest = temp.path().join(format!("unpack-{step}/1.0.0"));
        let staging = temp.path().join(format!("unpack-{step}/1.0.0.partial"));
        tree::FINISH_FAILURE.with(|failure| failure.set(Some(step)));
        let err = tree::unpack(&bytes, &dest).unwrap_err();
        tree::FINISH_FAILURE.with(|failure| failure.set(None));
        assert_eq!(err.code(), "io_error", "unpack, failing {step}");
        assert_eq!(tree::entry(&dest).unwrap(), Entry::Missing, "{step}");
        assert_eq!(tree::entry(&staging).unwrap(), Entry::Missing, "{step}");

        let materialized = temp.path().join(format!("materialize-{step}"));
        tree::FINISH_FAILURE.with(|failure| failure.set(Some(step)));
        let err = tree::materialize(&materialized, &files).unwrap_err();
        tree::FINISH_FAILURE.with(|failure| failure.set(None));
        assert_eq!(err.code(), "io_error", "materialize, failing {step}");
    }
}

#[test]
fn ensure_dir_succeeds_under_search_bit_umasks_and_refuses_symlink_replacement() {
    for mask in ["0177", "0700"] {
        let temp = temp();
        let root = temp.path();
        let output = temp
            .command("sh")
            .args(["-c", &format!("umask {mask} && exec \"$@\""), "sh"])
            .arg(std::env::current_exe().unwrap())
            .args(["--exact", "tests::tree::ensure_dir_search_bit_umask_child"])
            .env("CONSTELLATION_SEARCH_UMASK_TEST_DIR", root)
            .env("CONSTELLATION_SEARCH_UMASK_VALUE", mask)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "umask {mask} child failed ({}):\nstdout:\n{}\nstderr:\n{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        for rel in ["a", "a/b", "a/b/c"] {
            let dir = root.join(rel);
            let mode = fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
            assert_eq!(
                mode,
                0o700,
                "umask {mask} dir {}: got {mode:04o}",
                dir.display()
            );
        }
        if mask == "0700" {
            let unrelated = root.join("unrelated-search-umask");
            assert_eq!(
                fs::metadata(&unrelated).unwrap().permissions().mode() & 0o777,
                0o755,
                "unrelated dir replaced before chmod under umask 0700 must remain 0755"
            );
            assert_eq!(
                fs::metadata(unrelated.join("keep.txt"))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o644,
                "unrelated file must remain 0644"
            );
        }
    }
}

#[test]
fn ensure_dir_search_bit_umask_child() {
    let Some(root) = std::env::var_os("CONSTELLATION_SEARCH_UMASK_TEST_DIR") else {
        return;
    };
    let mask = std::env::var("CONSTELLATION_SEARCH_UMASK_VALUE").unwrap_or_default();
    let _guard = PrivateDirHookGuard;
    let root = PathBuf::from(root);
    assert_eq!(
        tree::ensure_dir(&root.join("a/b/c")).unwrap(),
        Change::Created
    );

    if mask == "0700" {
        let unrelated = root.join("unrelated-search-umask");
        fs::create_dir(&unrelated).unwrap();
        fs::set_permissions(&unrelated, fs::Permissions::from_mode(0o755)).unwrap();
        let keep = unrelated.join("keep.txt");
        fs::write(&keep, b"keep\n").unwrap();
        fs::set_permissions(&keep, fs::Permissions::from_mode(0o644)).unwrap();
        let raced = root.join("raced-search-umask");
        let hook_raced = raced.clone();
        let hook_unrelated = unrelated.clone();
        tree::BEFORE_PRIVATE_DIR_CHMOD.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move || {
                fs::remove_dir(&hook_raced).unwrap();
                std::os::unix::fs::symlink(&hook_unrelated, &hook_raced).unwrap();
            }));
        });
        assert!(tree::ensure_dir(&raced).is_err());
    }
}

#[test]
fn ensure_dir_reports_error_when_parent_cannot_be_opened_for_sync() {
    struct RestoreMode(PathBuf);
    impl Drop for RestoreMode {
        fn drop(&mut self) {
            let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o700));
        }
    }

    let temp = temp();
    let ancestor = temp.path().join("ancestor-0300");
    fs::create_dir(&ancestor).unwrap();
    fs::set_permissions(&ancestor, fs::Permissions::from_mode(0o300)).unwrap();
    let _restore = RestoreMode(ancestor.clone());

    let err = tree::ensure_dir(&ancestor.join("child/leaf")).unwrap_err();
    assert_eq!(err.code(), "io_error");
}

#[test]
fn creating_directories_flushes_each_parent_and_reports_parent_sync_failure() {
    let _guard = PrivateDirHookGuard;
    let temp = temp();
    let tools = temp.path().join("tools");
    fs::create_dir(&tools).unwrap();
    let tool = tools.join("orbit");
    let incoming = tool.join(".incoming-test");

    tree::FLUSH_EVENTS.with(|events| events.borrow_mut().clear());
    assert_eq!(tree::ensure_dir(&incoming).unwrap(), Change::Created);
    let events = tree::FLUSH_EVENTS.with(|events| events.borrow().clone());
    let index = |path: &Path| {
        events
            .iter()
            .position(|event| {
                matches!(event, tree::FlushEvent::DirSync { path: synced, .. } if synced == path)
            })
            .unwrap_or_else(|| panic!("missing sync of {}: {events:?}", path.display()))
    };
    assert!(
        index(&tool) < index(&tools),
        "child before parent: {events:?}"
    );
    assert!(
        index(&tools) < index(&incoming),
        "parent flushed before next creation: {events:?}"
    );

    tree::FINISH_FAILURE.with(|failure| failure.set(Some("create_parent_dir_sync")));
    let err = tree::ensure_dir(&tools.join("other")).unwrap_err();
    assert_eq!(err.code(), "io_error");
}

#[test]
fn retry_after_parent_sync_failure_flushes_the_existing_ancestor_entry() {
    let _guard = PrivateDirHookGuard;
    let temp = temp();
    let tools = temp.path().join("tools");
    fs::create_dir(&tools).unwrap();
    let tool = tools.join("orbit");
    tree::FINISH_FAILURE.with(|failure| failure.set(Some("create_parent_dir_sync")));
    let err = tree::ensure_dir(&tool.join(".incoming-first")).unwrap_err();
    assert_eq!(err.code(), "io_error");
    assert_eq!(tree::entry(&tool).unwrap(), Entry::Dir);
    tree::FINISH_FAILURE.with(|failure| failure.set(None));

    tree::FLUSH_EVENTS.with(|events| events.borrow_mut().clear());
    assert_eq!(
        tree::ensure_dir(&tool.join(".incoming-retry")).unwrap(),
        Change::Created
    );
    let events = tree::FLUSH_EVENTS.with(|events| events.borrow().clone());
    let resolved_tools = fs::canonicalize(&tools).unwrap();
    assert!(
        events.iter().any(|event| matches!(event,
            tree::FlushEvent::DirSync { path, .. } if path == &resolved_tools
        )),
        "retry must flush the parent of the previously created tool directory: {events:?}"
    );

    tree::FLUSH_EVENTS.with(|events| events.borrow_mut().clear());
    assert_eq!(tree::ensure_dir(&tool).unwrap(), Change::Unchanged);
    assert!(
        tree::FLUSH_EVENTS.with(|events| events.borrow().iter().any(|event| matches!(event,
            tree::FlushEvent::DirSync { path, .. } if path == &resolved_tools
        )))
    );
    tree::FINISH_FAILURE.with(|failure| failure.set(Some("ancestor_dir_sync")));
    assert_eq!(tree::ensure_dir(&tool).unwrap_err().code(), "io_error");
}

#[test]
fn ensure_dir_succeeds_under_traverse_only_outer_ancestor() {
    struct RestoreMode(PathBuf);
    impl Drop for RestoreMode {
        fn drop(&mut self) {
            let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o700));
        }
    }

    let _guard = PrivateDirHookGuard;
    let temp = temp();
    let outer = temp.path().join("outer-0111");
    let root = outer.join("root");
    let existing = root.join("existing");
    let tools = root.join("tools");
    fs::create_dir_all(&existing).unwrap();
    fs::create_dir(&tools).unwrap();
    fs::set_permissions(&existing, fs::Permissions::from_mode(0o700)).unwrap();
    fs::set_permissions(&tools, fs::Permissions::from_mode(0o700)).unwrap();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
    let resolved_tools = fs::canonicalize(&tools).unwrap();
    let resolved_outer = fs::canonicalize(&outer).unwrap();
    fs::set_permissions(&outer, fs::Permissions::from_mode(0o111)).unwrap();
    let _restore = RestoreMode(outer.clone());

    assert_eq!(
        fs::File::open(&outer).unwrap_err().kind(),
        io::ErrorKind::PermissionDenied,
        "test precondition: traverse-only outer ancestor must refuse O_RDONLY"
    );

    let child = root.join("child");
    assert_eq!(tree::ensure_dir(&child).unwrap(), Change::Created);
    assert_eq!(tree::ensure_dir(&child).unwrap(), Change::Unchanged);
    assert_eq!(tree::ensure_dir(&existing).unwrap(), Change::Unchanged);
    assert_eq!(
        tree::ensure_dir(&root.join("nested/leaf")).unwrap(),
        Change::Created
    );

    // Retry after a failed creation parent flush still flushes required
    // managed ancestors beneath the traverse-only outer ancestor.
    let tool = tools.join("orbit");
    tree::FINISH_FAILURE.with(|failure| failure.set(Some("create_parent_dir_sync")));
    let err = tree::ensure_dir(&tool.join(".incoming-first")).unwrap_err();
    assert_eq!(err.code(), "io_error");
    assert_eq!(tree::entry(&tool).unwrap(), Entry::Dir);
    tree::FINISH_FAILURE.with(|failure| failure.set(None));

    tree::FLUSH_EVENTS.with(|events| events.borrow_mut().clear());
    assert_eq!(
        tree::ensure_dir(&tool.join(".incoming-retry")).unwrap(),
        Change::Created
    );
    let events = tree::FLUSH_EVENTS.with(|events| events.borrow().clone());
    assert!(
        events.iter().any(|event| matches!(event,
            tree::FlushEvent::DirSync { path, .. } if path == &resolved_tools
        )),
        "retry under traverse-only ancestor must still flush tools/: {events:?}"
    );
    assert!(
        !events.iter().any(|event| matches!(event,
            tree::FlushEvent::DirSync { path, .. } if path == &resolved_outer
        )),
        "traverse-only outer ancestor must not be synced: {events:?}"
    );
}

#[test]
fn ensure_dir_fails_closed_for_existing_child_under_writable_unreadable_parent() {
    struct RestoreMode(PathBuf);
    impl Drop for RestoreMode {
        fn drop(&mut self) {
            let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o700));
        }
    }

    let temp = temp();
    let parent = temp.path().join("parent-0300");
    let child = parent.join("child");
    fs::create_dir_all(&child).unwrap();
    fs::set_permissions(&child, fs::Permissions::from_mode(0o700)).unwrap();
    fs::set_permissions(&parent, fs::Permissions::from_mode(0o300)).unwrap();
    let _restore = RestoreMode(parent.clone());

    assert_eq!(
        fs::File::open(&parent).unwrap_err().kind(),
        io::ErrorKind::PermissionDenied,
        "test precondition: 0300 parent must refuse O_RDONLY"
    );
    let err = tree::ensure_dir(&child).unwrap_err();
    assert_eq!(err.code(), "io_error");
}

#[test]
fn unpack_flushes_every_directory_before_rename_and_parent_after_rename() {
    let _guard = PrivateDirHookGuard;
    let temp = temp();
    let dest = temp.path().join("1.0.0");
    let staging = temp.path().join("1.0.0.partial");
    let bytes = archive(&[
        ("bin/run", b"#!/bin/sh\n", 0o755),
        ("sub/inner/plain.txt", b"plain\n", 0o644),
    ]);

    tree::FLUSH_EVENTS.with(|events| events.borrow_mut().clear());
    assert_eq!(tree::unpack(&bytes, &dest).unwrap(), Change::Created);
    let events = tree::FLUSH_EVENTS.with(|events| events.borrow().clone());

    let rename_idx = events
        .iter()
        .position(|event| {
            matches!(
                event,
                tree::FlushEvent::Rename { from, to } if from == &staging && to == &dest
            )
        })
        .expect("expected rename event for unpack");

    for dir in [
        staging.clone(),
        staging.join("bin"),
        staging.join("sub"),
        staging.join("sub/inner"),
    ] {
        let dir_sync_idx = events[..rename_idx]
            .iter()
            .rposition(|event| {
                matches!(
                    event,
                    tree::FlushEvent::DirSync { path, mode } if path == &dir && *mode == 0o700
                )
            })
            .unwrap_or_else(|| {
                panic!(
                    "directory {} must be flushed with mode 0700 before rename: {events:?}",
                    dir.display()
                )
            });
        // Any file flushed directly inside this directory must precede the
        // directory's final flush so its entry is durable.
        for (idx, event) in events[..rename_idx].iter().enumerate() {
            if let tree::FlushEvent::FileSync { path, .. } = event
                && path.parent() == Some(dir.as_path())
            {
                assert!(
                    idx < dir_sync_idx,
                    "file {} flushed after its parent dir {}: {events:?}",
                    path.display(),
                    dir.display()
                );
            }
        }
    }

    // Deepest subdirectories must be flushed before their parent directories.
    let last_dir_sync = |target: &Path| {
        events[..rename_idx]
            .iter()
            .rposition(
                |event| matches!(event, tree::FlushEvent::DirSync { path, .. } if path == target),
            )
            .unwrap()
    };
    assert!(last_dir_sync(&staging.join("sub/inner")) < last_dir_sync(&staging.join("sub")));
    assert!(last_dir_sync(&staging.join("sub")) < last_dir_sync(&staging));
    assert!(last_dir_sync(&staging.join("bin")) < last_dir_sync(&staging));

    // Destination's parent directory must be flushed after the rename.
    let parent_flushed_after = events[rename_idx + 1..].iter().any(|event| {
        matches!(
            event,
            tree::FlushEvent::DirSync { path, .. } if path == temp.path()
        )
    });
    assert!(
        parent_flushed_after,
        "dest parent {} must be flushed after rename: {events:?}",
        temp.path().display()
    );
}

#[test]
fn publish_dir_flushes_every_directory_before_rename_and_parent_after_rename() {
    let _guard = PrivateDirHookGuard;
    let temp = temp();
    let staged = temp.path().join("stage");
    let dest = temp.path().join("1.0.0");
    let files = [
        tree::TreeFile {
            path: String::from("bin/run"),
            bytes: b"#!/bin/sh\n".to_vec(),
            executable: true,
        },
        tree::TreeFile {
            path: String::from("sub/inner/plain.txt"),
            bytes: b"plain\n".to_vec(),
            executable: false,
        },
    ];
    tree::materialize(&staged, &files).unwrap();
    tree::write_file(&staged.join("receipt.json"), b"{}\n").unwrap();

    tree::FLUSH_EVENTS.with(|events| events.borrow_mut().clear());
    assert_eq!(tree::publish_dir(&staged, &dest).unwrap(), Change::Created);
    let events = tree::FLUSH_EVENTS.with(|events| events.borrow().clone());

    let rename_idx = events
        .iter()
        .position(|event| {
            matches!(
                event,
                tree::FlushEvent::Rename { from, to } if from == &staged && to == &dest
            )
        })
        .expect("expected rename event for publish_dir");

    let last_dir_sync = |target: &Path| {
        events[..rename_idx]
            .iter()
            .rposition(|event| {
                matches!(
                    event,
                    tree::FlushEvent::DirSync { path, mode } if path == target && *mode == 0o700
                )
            })
            .unwrap_or_else(|| {
                panic!(
                    "directory {} must be flushed with mode 0700 before rename: {events:?}",
                    target.display()
                )
            })
    };
    let inner_idx = last_dir_sync(&staged.join("sub/inner"));
    let sub_idx = last_dir_sync(&staged.join("sub"));
    let bin_idx = last_dir_sync(&staged.join("bin"));
    let root_idx = last_dir_sync(&staged);
    assert!(inner_idx < sub_idx, "expected inner before sub: {events:?}");
    assert!(sub_idx < root_idx, "expected sub before root: {events:?}");
    assert!(bin_idx < root_idx, "expected bin before root: {events:?}");

    let parent_flushed_after = events[rename_idx + 1..].iter().any(|event| {
        matches!(
            event,
            tree::FlushEvent::DirSync { path, .. } if path == temp.path()
        )
    });
    assert!(
        parent_flushed_after,
        "dest parent {} must be flushed after rename: {events:?}",
        temp.path().display()
    );
}

#[test]
fn a_directory_flush_failure_is_an_io_error() {
    let _guard = PrivateDirHookGuard;
    let temp = temp();
    let bytes = archive(&[("bin/run", b"#!/bin/sh\n", 0o755)]);
    let files = [tree::TreeFile {
        path: String::from("bin/run"),
        bytes: b"#!/bin/sh\n".to_vec(),
        executable: true,
    }];

    // make_private_dir sync failure via ensure_dir.
    tree::FINISH_FAILURE.with(|failure| failure.set(Some("dir_sync")));
    let err = tree::ensure_dir(&temp.path().join("new-dir")).unwrap_err();
    tree::FINISH_FAILURE.with(|failure| failure.set(None));
    assert_eq!(err.code(), "io_error", "ensure_dir dir_sync");

    // make_private_dir sync failure via unpack.
    let dest = temp.path().join("unpack-create/1.0.0");
    let staging = temp.path().join("unpack-create/1.0.0.partial");
    tree::FINISH_FAILURE.with(|failure| failure.set(Some("dir_sync")));
    let err = tree::unpack(&bytes, &dest).unwrap_err();
    tree::FINISH_FAILURE.with(|failure| failure.set(None));
    assert_eq!(err.code(), "io_error", "unpack dir_sync");
    assert_eq!(tree::entry(&dest).unwrap(), Entry::Missing);
    assert_eq!(tree::entry(&staging).unwrap(), Entry::Missing);

    // Pre-rename tree dir sync failure via unpack cleans up staging.
    let dest = temp.path().join("unpack-tree/1.0.0");
    let staging = temp.path().join("unpack-tree/1.0.0.partial");
    tree::FINISH_FAILURE.with(|failure| failure.set(Some("tree_dir_sync")));
    let err = tree::unpack(&bytes, &dest).unwrap_err();
    tree::FINISH_FAILURE.with(|failure| failure.set(None));
    assert_eq!(err.code(), "io_error", "unpack tree_dir_sync");
    assert_eq!(tree::entry(&dest).unwrap(), Entry::Missing);
    assert_eq!(tree::entry(&staging).unwrap(), Entry::Missing);

    // Post-rename parent dir sync failure via unpack returns io_error after publish.
    let dest = temp.path().join("unpack-parent/1.0.0");
    let staging = temp.path().join("unpack-parent/1.0.0.partial");
    tree::FINISH_FAILURE.with(|failure| failure.set(Some("parent_dir_sync")));
    let err = tree::unpack(&bytes, &dest).unwrap_err();
    tree::FINISH_FAILURE.with(|failure| failure.set(None));
    assert_eq!(err.code(), "io_error", "unpack parent_dir_sync");
    assert_eq!(tree::entry(&dest).unwrap(), Entry::Dir);
    assert_eq!(tree::entry(&staging).unwrap(), Entry::Missing);

    // Pre-rename tree dir sync failure via publish_dir preserves staged.
    let staged = temp.path().join("stage-tree");
    let dest = temp.path().join("publish-tree-dest");
    tree::materialize(&staged, &files).unwrap();
    tree::FINISH_FAILURE.with(|failure| failure.set(Some("tree_dir_sync")));
    let err = tree::publish_dir(&staged, &dest).unwrap_err();
    tree::FINISH_FAILURE.with(|failure| failure.set(None));
    assert_eq!(err.code(), "io_error", "publish_dir tree_dir_sync");
    assert_eq!(tree::entry(&dest).unwrap(), Entry::Missing);
    assert_eq!(tree::entry(&staged).unwrap(), Entry::Dir);

    // Post-rename parent dir sync failure via publish_dir returns io_error after publish.
    let staged = temp.path().join("stage-parent");
    let dest = temp.path().join("publish-parent-dest");
    tree::materialize(&staged, &files).unwrap();
    tree::FINISH_FAILURE.with(|failure| failure.set(Some("parent_dir_sync")));
    let err = tree::publish_dir(&staged, &dest).unwrap_err();
    tree::FINISH_FAILURE.with(|failure| failure.set(None));
    assert_eq!(err.code(), "io_error", "publish_dir parent_dir_sync");
    assert_eq!(tree::entry(&dest).unwrap(), Entry::Dir);
    assert_eq!(tree::entry(&staged).unwrap(), Entry::Missing);
}

#[test]
fn directory_flushes_see_final_0700_mode_under_restrictive_umask() {
    let temp = temp();
    let root = temp.path();
    let output = temp
        .command("sh")
        .args(["-c", "umask 0400 && exec \"$@\"", "sh"])
        .arg(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "tests::tree::directory_flushes_under_restrictive_umask_child",
        ])
        .env("CONSTELLATION_DIR_SYNC_UMASK_DIR", root)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "child failed ({}):\nstdout:\n{}\nstderr:\n{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn directory_flushes_under_restrictive_umask_child() {
    let Some(root) = std::env::var_os("CONSTELLATION_DIR_SYNC_UMASK_DIR") else {
        return;
    };
    let _guard = PrivateDirHookGuard;
    let root = PathBuf::from(root);

    let dest = root.join("unpacked/1.0.0");
    let bytes = archive(&[("sub/inner/plain.txt", b"plain\n", 0o644)]);
    tree::FLUSH_EVENTS.with(|events| events.borrow_mut().clear());
    assert_eq!(tree::unpack(&bytes, &dest).unwrap(), Change::Created);
    let events = tree::FLUSH_EVENTS.with(|events| events.borrow().clone());
    let dir_modes: Vec<u32> = events
        .iter()
        .filter_map(|event| match event {
            tree::FlushEvent::DirSync { mode, .. } => Some(*mode),
            tree::FlushEvent::FileSync { .. } | tree::FlushEvent::Rename { .. } => None,
        })
        .collect();
    assert!(
        !dir_modes.is_empty(),
        "expected directory flushes under umask 0400: {events:?}"
    );
    assert!(
        dir_modes.iter().all(|mode| *mode == 0o700),
        "expected every flushed dir to already have mode 0700 under umask 0400: {events:?}"
    );
}

#[test]
fn swap_link_flushes_parent_directory_after_rename_and_reports_sync_failure() {
    let _guard = PrivateDirHookGuard;
    let temp = temp();
    let bin_dir = temp.path().join("managed/bin");
    fs::create_dir_all(&bin_dir).unwrap();
    let link = bin_dir.join("orbit");
    let staging = bin_dir.join("orbit.swap");

    let assert_rename_then_sync = |events: &[tree::FlushEvent], label: &str| {
        let rename_idx = events
            .iter()
            .position(|event| {
                matches!(
                    event,
                    tree::FlushEvent::Rename { from, to } if from == &staging && to == &link
                )
            })
            .unwrap_or_else(|| panic!("{label}: expected rename event for swap_link: {events:?}"));
        let parent_flushed_after = events[rename_idx + 1..].iter().any(|event| {
            matches!(
                event,
                tree::FlushEvent::DirSync { path, .. } if path == &bin_dir
            )
        });
        assert!(
            parent_flushed_after,
            "{label}: bin dir {} must be flushed after rename: {events:?}",
            bin_dir.display()
        );
    };

    // Creating a link inside an existing bin/ flushes bin/ after the rename.
    tree::FLUSH_EVENTS.with(|events| events.borrow_mut().clear());
    assert_eq!(
        tree::swap_link(&link, Path::new("one")).unwrap(),
        Change::Created
    );
    let events = tree::FLUSH_EVENTS.with(|events| events.borrow().clone());
    assert_rename_then_sync(&events, "create");

    // Replacing an existing link inside bin/ flushes bin/ after the rename.
    tree::FLUSH_EVENTS.with(|events| events.borrow_mut().clear());
    assert_eq!(
        tree::swap_link(&link, Path::new("two")).unwrap(),
        Change::Replaced
    );
    let events = tree::FLUSH_EVENTS.with(|events| events.borrow().clone());
    assert_rename_then_sync(&events, "replace");

    // Repeating with the same target still flushes bin/ so a retry after an
    // earlier failed post-rename flush makes the entry durable.
    tree::FLUSH_EVENTS.with(|events| events.borrow_mut().clear());
    assert_eq!(
        tree::swap_link(&link, Path::new("two")).unwrap(),
        Change::Unchanged
    );
    let events = tree::FLUSH_EVENTS.with(|events| events.borrow().clone());
    assert!(
        events.iter().any(|event| {
            matches!(event, tree::FlushEvent::DirSync { path, .. } if path == &bin_dir)
        }),
        "unchanged: bin dir {} must be flushed: {events:?}",
        bin_dir.display()
    );

    // An injected parent_dir_sync failure returns io_error after the rename
    // and keeps failing on unchanged-target retries until cleared.
    tree::FINISH_FAILURE.with(|failure| failure.set(Some("parent_dir_sync")));
    let err = tree::swap_link(&link, Path::new("three")).unwrap_err();
    assert_eq!(err.code(), "io_error", "replace parent_dir_sync");
    assert_eq!(
        tree::entry(&link).unwrap(),
        Entry::Link {
            target: PathBuf::from("three")
        }
    );
    let retry_err = tree::swap_link(&link, Path::new("three")).unwrap_err();
    assert_eq!(retry_err.code(), "io_error", "retry parent_dir_sync");
    tree::FINISH_FAILURE.with(|failure| failure.set(None));

    tree::FLUSH_EVENTS.with(|events| events.borrow_mut().clear());
    assert_eq!(
        tree::swap_link(&link, Path::new("three")).unwrap(),
        Change::Unchanged
    );
    let events = tree::FLUSH_EVENTS.with(|events| events.borrow().clone());
    assert!(
        events.iter().any(|event| {
            matches!(event, tree::FlushEvent::DirSync { path, .. } if path == &bin_dir)
        }),
        "retry after failure: bin dir {} must be flushed: {events:?}",
        bin_dir.display()
    );
}

#[test]
fn publication_refuses_a_symlinked_destination_parent_before_rename() {
    let temp = temp();
    let real = temp.path().join("real");
    fs::create_dir(&real).unwrap();
    let parent = temp.path().join("linked");
    std::os::unix::fs::symlink(&real, &parent).unwrap();
    let staged = temp.path().join("stage");
    fs::create_dir(&staged).unwrap();
    fs::write(staged.join("tool"), b"binary").unwrap();
    let dest = parent.join("version");
    assert_eq!(
        tree::publish_dir(&staged, &dest).unwrap_err().code(),
        "path_occupied"
    );
    assert!(!real.join("version").exists());
    assert_eq!(fs::read(staged.join("tool")).unwrap(), b"binary");
    let bytes = archive(&[("tool", b"binary", 0o755)]);
    assert_eq!(
        tree::unpack(&bytes, &dest).unwrap_err().code(),
        "path_occupied"
    );
    assert!(!real.join("version").exists());
    assert!(!real.join("version.partial").exists());
}

#[test]
fn publication_refuses_a_symlinked_destination_parent_to_a_non_directory() {
    let temp = temp();
    let target_file = temp.path().join("target-file");
    fs::write(&target_file, b"keep\n").unwrap();
    let parent = temp.path().join("linked");
    std::os::unix::fs::symlink(&target_file, &parent).unwrap();
    let staged = temp.path().join("stage");
    fs::create_dir(&staged).unwrap();
    fs::write(staged.join("tool"), b"binary").unwrap();
    let dest = parent.join("version");
    let err = tree::publish_dir(&staged, &dest).unwrap_err();
    assert_eq!(err.code(), "path_occupied", "{err}");
    assert!(
        err.to_string().contains(&parent.display().to_string()),
        "error should name the linked parent {}: {err}",
        parent.display()
    );
    assert_eq!(fs::read(staged.join("tool")).unwrap(), b"binary");
    assert_eq!(fs::read(&target_file).unwrap(), b"keep\n");
    assert_eq!(fs::read_link(&parent).unwrap(), target_file);
    let bytes = archive(&[("tool", b"binary", 0o755)]);
    let err = tree::unpack(&bytes, &dest).unwrap_err();
    assert_eq!(err.code(), "path_occupied", "{err}");
    assert!(
        err.to_string().contains(&parent.display().to_string()),
        "error should name the linked parent {}: {err}",
        parent.display()
    );
    assert_eq!(fs::read(&target_file).unwrap(), b"keep\n");
    assert_eq!(fs::read_link(&parent).unwrap(), target_file);
}
