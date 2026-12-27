//! Integration coverage for `scripts/cleanup-branches.sh` and its Makefile target.
#![cfg_attr(
    test,
    allow(
        clippy::expect_used,
        clippy::unwrap_used,
        reason = "integration tests assert fixture setup"
    )
)]
#![cfg(unix)]
#![expect(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "a test sets up fixture files and runs the script in a temp root"
)]

mod support;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

use support::CommandDeadline;
use support::script::{copy_script, repo_root};

struct RepoFixture {
    temp: cw_testkit::TempRoot,
    script: PathBuf,
    tmpdir: PathBuf,
    primary: PathBuf,
    wt_invoking: PathBuf,
    wt_agent: PathBuf,
    wt_dirty: PathBuf,
    wt_merged: PathBuf,
    wt_detached: PathBuf,
}

/// Restores directory permissions on drop so `TempRoot` cleanup succeeds even on panic.
struct ModeGuard(Vec<PathBuf>);

impl Drop for ModeGuard {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt as _;

        for path in &self.0 {
            let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o700));
        }
    }
}

fn git_in(temp: &cw_testkit::TempRoot, dir: &Path, args: &[&str]) -> Output {
    let output = temp
        .command("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "test")
        .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
        .env("GIT_COMMITTER_NAME", "test")
        .env("GIT_COMMITTER_EMAIL", "test@example.invalid")
        .output_with_deadline()
        .expect("run fixture git");
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

fn commit_file(temp: &cw_testkit::TempRoot, dir: &Path, name: &str, body: &str, message: &str) {
    fs::write(dir.join(name), body).unwrap();
    git_in(temp, dir, &["add", name]);
    git_in(temp, dir, &["commit", "-q", "-m", message]);
}

fn setup_repo_fixture() -> RepoFixture {
    let temp = cw_testkit::TempRoot::new("CONSTELLATION").unwrap();
    let root = temp.path();
    let script = copy_script("cleanup-branches.sh", root);
    let tmpdir = temp.elsewhere("tmp");
    fs::create_dir_all(&tmpdir).unwrap();
    let primary = temp.elsewhere("repo");
    fs::create_dir_all(&primary).unwrap();

    git_in(&temp, &primary, &["init", "-q", "-b", "main"]);
    commit_file(&temp, &primary, "README.md", "base\n", "initial");

    // Create agent-main ahead of main by one commit.
    git_in(&temp, &primary, &["checkout", "-q", "-b", "agent-main"]);
    commit_file(&temp, &primary, "agent.txt", "agent\n", "agent commit");
    git_in(&temp, &primary, &["checkout", "-q", "main"]);

    // Merged branch (at agent-main) and unmerged local branch (no worktree).
    git_in(&temp, &primary, &["branch", "merged-topic", "agent-main"]);
    git_in(
        &temp,
        &primary,
        &["branch", "orbit/branch-only", "agent-main"],
    );
    git_in(
        &temp,
        &primary,
        &["checkout", "-q", "-b", "unmerged-local", "agent-main"],
    );
    commit_file(&temp, &primary, "local.txt", "local\n", "unmerged local");
    git_in(&temp, &primary, &["checkout", "-q", "main"]);

    // Linked worktree from which we invoke the script (must be kept along with its branch).
    let wt_invoking = temp.elsewhere("wt-invoking");
    git_in(
        &temp,
        &primary,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "invoking-branch",
            wt_invoking.to_str().unwrap(),
            "agent-main",
        ],
    );

    // Linked worktree on agent-main (must be kept).
    let wt_agent = temp.elsewhere("wt-agent");
    git_in(
        &temp,
        &primary,
        &[
            "worktree",
            "add",
            "-q",
            wt_agent.to_str().unwrap(),
            "agent-main",
        ],
    );

    // Dirty unmerged Orbit worktree (must be marked DIRTY, UNMERGED, ORBIT and patch-backed-up).
    let wt_dirty = temp.elsewhere("wt-dirty");
    git_in(
        &temp,
        &primary,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "orbit/task-1",
            wt_dirty.to_str().unwrap(),
            "agent-main",
        ],
    );
    commit_file(&temp, &wt_dirty, "tracked.txt", "v1\n", "orbit work");
    fs::write(wt_dirty.join("tracked.txt"), "v2 uncommitted\n").unwrap();
    fs::write(wt_dirty.join("untracked.txt"), "brand new file\n").unwrap();

    // Clean merged worktree.
    let wt_merged = temp.elsewhere("wt-merged");
    git_in(
        &temp,
        &primary,
        &[
            "worktree",
            "add",
            "-q",
            wt_merged.to_str().unwrap(),
            "merged-topic",
        ],
    );

    // Detached unmerged worktree.
    let wt_detached = temp.elsewhere("wt-detached");
    git_in(
        &temp,
        &primary,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            wt_detached.to_str().unwrap(),
            "agent-main",
        ],
    );
    commit_file(&temp, &wt_detached, "detach.txt", "d\n", "detached commit");

    // Add tags matching protected branch names to verify %(refname:lstrip=2).
    git_in(&temp, &primary, &["tag", "main"]);
    git_in(&temp, &primary, &["tag", "agent-main"]);

    RepoFixture {
        temp,
        script,
        tmpdir,
        primary,
        wt_invoking,
        wt_agent,
        wt_dirty,
        wt_merged,
        wt_detached,
    }
}

fn list_branches(temp: &cw_testkit::TempRoot, dir: &Path) -> Vec<String> {
    let out = git_in(
        temp,
        dir,
        &[
            "for-each-ref",
            "--format=%(refname:lstrip=2)",
            "refs/heads/",
        ],
    );
    String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect()
}

fn list_worktree_paths(temp: &cw_testkit::TempRoot, dir: &Path) -> Vec<PathBuf> {
    let out = git_in(temp, dir, &["worktree", "list", "--porcelain"]);
    String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .filter_map(|line| line.strip_prefix("worktree ").map(PathBuf::from))
        .collect()
}

fn run_cleanup(fixture: &RepoFixture, cwd: &Path, args: &[&str]) -> Output {
    fixture
        .temp
        .command(&fixture.script)
        .args(args)
        .current_dir(cwd)
        .env("TMPDIR", &fixture.tmpdir)
        .output_with_deadline()
        .unwrap()
}

/// Drops every reflog entry and unreachable object, so that only what a ref
/// still reaches survives. A tip that outlived cleanup by luck would not.
fn expire_unreachable(fixture: &RepoFixture) {
    git_in(
        &fixture.temp,
        &fixture.primary,
        &["reflog", "expire", "--expire=now", "--all"],
    );
    git_in(
        &fixture.temp,
        &fixture.primary,
        &["gc", "-q", "--prune=now"],
    );
}

/// The base a saved patch line reports, as the operator reads it from stdout.
fn reported_base(stdout: &str, prefix: &str, worktree_hint: &str) -> String {
    stdout
        .lines()
        .find_map(|line| {
            let rest = line.strip_prefix(prefix)?;
            let (_, meta) = rest.split_once(" (worktree:")?;
            if !meta.contains(worktree_hint) {
                return None;
            }
            let base = meta.split_once("base: ")?.1.trim_end_matches(')');
            Some(base.to_string())
        })
        .unwrap_or_else(|| panic!("missing reported base for {worktree_hint} in:\n{stdout}"))
}

/// The ref and SHA a `Preserved unmerged tip:` line reports for `hint`.
fn reported_tip(stdout: &str, hint: &str) -> (String, String) {
    stdout
        .lines()
        .find_map(|line| {
            let rest = line.strip_prefix("Preserved unmerged tip: ")?;
            let (pair, meta) = rest.split_once(" (")?;
            if !meta.contains(hint) {
                return None;
            }
            let (git_ref, sha) = pair.split_once(' ')?;
            Some((git_ref.to_string(), sha.to_string()))
        })
        .unwrap_or_else(|| panic!("missing preserved tip for {hint} in:\n{stdout}"))
}

/// Checks out `rev` detached in a fresh worktree after every unreachable object
/// is gone, using only what the operator was told.
fn restore_detached(fixture: &RepoFixture, name: &str, rev: &str) -> PathBuf {
    expire_unreachable(fixture);
    let verify_wt = fixture.temp.elsewhere(name);
    git_in(
        &fixture.temp,
        &fixture.primary,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            verify_wt.to_str().unwrap(),
            rev,
        ],
    );
    verify_wt
}

#[test]
fn dry_run_reports_marks_and_changes_no_worktree_or_branch() {
    let fixture = setup_repo_fixture();
    let branches_before = list_branches(&fixture.temp, &fixture.primary);
    let worktrees_before = list_worktree_paths(&fixture.temp, &fixture.primary);

    let out = run_cleanup(&fixture, &fixture.wt_invoking, &[]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(0), "{stderr}");

    let stdout = String::from_utf8_lossy(&out.stdout);
    let dirty_line = stdout
        .lines()
        .find(|line| line.contains("wt-dirty"))
        .unwrap_or_else(|| panic!("missing wt-dirty line in:\n{stdout}"));
    assert!(dirty_line.contains("orbit/task-1"), "{dirty_line}");
    assert!(dirty_line.contains("DIRTY"), "{dirty_line}");
    assert!(dirty_line.contains("UNMERGED"), "{dirty_line}");
    assert!(dirty_line.contains("ORBIT"), "{dirty_line}");

    let merged_line = stdout
        .lines()
        .find(|line| line.contains("wt-merged"))
        .unwrap_or_else(|| panic!("missing wt-merged line in:\n{stdout}"));
    assert!(merged_line.contains("merged-topic"), "{merged_line}");
    assert!(merged_line.contains("clean"), "{merged_line}");

    let detached_line = stdout
        .lines()
        .find(|line| line.contains("wt-detached"))
        .unwrap_or_else(|| panic!("missing wt-detached line in:\n{stdout}"));
    assert!(detached_line.contains("detached"), "{detached_line}");
    assert!(detached_line.contains("UNMERGED"), "{detached_line}");

    // Protected worktrees and branches must not appear in removal lines.
    assert!(!stdout.contains("wt-invoking"), "{stdout}");
    assert!(!stdout.contains("wt-agent"), "{stdout}");
    assert!(!stdout.contains("invoking-branch"), "{stdout}");
    assert!(
        !stdout
            .lines()
            .any(|line| line.trim_start().starts_with("main ")),
        "{stdout}"
    );
    assert!(
        !stdout
            .lines()
            .any(|line| line.trim_start().starts_with("agent-main ")),
        "{stdout}"
    );

    // Selected local branches must appear with expected marks.
    let unmerged_branch_line = stdout
        .lines()
        .find(|line| line.trim_start().starts_with("unmerged-local "))
        .unwrap_or_else(|| panic!("missing unmerged-local line in:\n{stdout}"));
    assert!(
        unmerged_branch_line.contains("UNMERGED"),
        "{unmerged_branch_line}"
    );
    let orbit_branch_line = stdout
        .lines()
        .find(|line| line.trim_start().starts_with("orbit/branch-only "))
        .unwrap_or_else(|| panic!("missing orbit/branch-only line in:\n{stdout}"));
    assert!(orbit_branch_line.contains("ORBIT"), "{orbit_branch_line}");

    // Nothing was mutated.
    assert_eq!(
        branches_before,
        list_branches(&fixture.temp, &fixture.primary)
    );
    assert_eq!(
        worktrees_before,
        list_worktree_paths(&fixture.temp, &fixture.primary)
    );
    assert_eq!(
        fs::read_to_string(fixture.wt_dirty.join("tracked.txt")).unwrap(),
        "v2 uncommitted\n"
    );
    assert_eq!(
        fs::read_to_string(fixture.wt_dirty.join("untracked.txt")).unwrap(),
        "brand new file\n"
    );
    assert_eq!(fs::read_dir(&fixture.tmpdir).unwrap().count(), 0);
}

/// Gives every tracked file of `dir` an old mtime. The content is unchanged, but
/// the index's stat cache no longer matches the disk, so a status read has to
/// re-check the contents and may refresh the index.
fn make_stat_stale(temp: &cw_testkit::TempRoot, dir: &Path) {
    let out = git_in(temp, dir, &["ls-files", "-z"]);
    let names = String::from_utf8(out.stdout).unwrap();
    for name in names.split('\0').filter(|name| !name.is_empty()) {
        let touched = temp
            .command("touch")
            .args(["-t", "200101010000"])
            .arg(dir.join(name))
            .output_with_deadline()
            .expect("run touch");
        assert!(touched.status.success(), "touch failed for {name}");
    }
}

/// The index file of the checkout at `dir`. A linked worktree keeps its own
/// index under its git directory, not under the common one.
fn index_file(temp: &cw_testkit::TempRoot, dir: &Path) -> PathBuf {
    let git_dir =
        String::from_utf8(git_in(temp, dir, &["rev-parse", "--absolute-git-dir"]).stdout).unwrap();
    PathBuf::from(git_dir.trim()).join("index")
}

#[test]
fn dry_run_with_stale_stat_cache_reports_same_plan_and_changes_no_index() {
    let fixture = setup_repo_fixture();
    let fresh = run_cleanup(&fixture, &fixture.wt_invoking, &[]);
    let fresh_stderr = String::from_utf8_lossy(&fresh.stderr);
    assert_eq!(fresh.status.code(), Some(0), "{fresh_stderr}");

    let checkouts = [
        &fixture.primary,
        &fixture.wt_invoking,
        &fixture.wt_agent,
        &fixture.wt_dirty,
        &fixture.wt_merged,
        &fixture.wt_detached,
    ];
    for dir in checkouts {
        make_stat_stale(&fixture.temp, dir);
    }
    let indexes_before: Vec<(PathBuf, Vec<u8>)> = checkouts
        .iter()
        .map(|dir| {
            let index = index_file(&fixture.temp, dir);
            let bytes = fs::read(&index).unwrap();
            (index, bytes)
        })
        .collect();

    let stale = run_cleanup(&fixture, &fixture.wt_invoking, &[]);
    let stale_stderr = String::from_utf8_lossy(&stale.stderr);
    assert_eq!(stale.status.code(), Some(0), "{stale_stderr}");
    assert_eq!(
        stale.stdout, fresh.stdout,
        "a stale stat cache changed the reported plan"
    );
    for (index, before) in indexes_before {
        assert_eq!(
            fs::read(&index).unwrap(),
            before,
            "dry run rewrote the index at {}",
            index.display()
        );
    }
}

/// Modification time and bytes of a file, read without going through Git.
fn file_stamp(path: &Path) -> (std::time::SystemTime, Vec<u8>) {
    let mtime = fs::metadata(path).unwrap().modified().unwrap();
    (mtime, fs::read(path).unwrap())
}

#[test]
fn dry_run_with_split_index_reports_same_plan_and_keeps_index_files_untouched() {
    let fixture = setup_repo_fixture();
    let fresh = run_cleanup(&fixture, &fixture.wt_invoking, &[]);
    let fresh_stderr = String::from_utf8_lossy(&fresh.stderr);
    assert_eq!(fresh.status.code(), Some(0), "{fresh_stderr}");

    let split = [&fixture.wt_dirty, &fixture.wt_merged, &fixture.wt_detached];
    for dir in split {
        git_in(&fixture.temp, dir, &["update-index", "--split-index"]);
        make_stat_stale(&fixture.temp, dir);
    }

    // Resolve the shared index files first: asking Git for the path reads the
    // index, which is what freshens them. After aging them, no Git command
    // touches the checkouts until the script has run.
    let mut watched = Vec::new();
    for dir in split {
        let shared = git_in(
            &fixture.temp,
            dir,
            &["rev-parse", "--path-format=absolute", "--shared-index-path"],
        );
        let shared = String::from_utf8(shared.stdout).unwrap();
        let shared = PathBuf::from(shared.trim());
        assert!(shared.is_file(), "no shared index for {}", dir.display());
        let aged = fixture
            .temp
            .command("touch")
            .args(["-t", "200101010000"])
            .arg(&shared)
            .output_with_deadline()
            .expect("run touch");
        assert!(
            aged.status.success(),
            "touch failed for {}",
            shared.display()
        );
        watched.push(index_file(&fixture.temp, dir));
        watched.push(shared);
    }
    let before: Vec<_> = watched.iter().map(|path| file_stamp(path)).collect();

    let split_run = run_cleanup(&fixture, &fixture.wt_invoking, &[]);
    let split_stderr = String::from_utf8_lossy(&split_run.stderr);
    assert_eq!(split_run.status.code(), Some(0), "{split_stderr}");
    assert_eq!(
        split_run.stdout, fresh.stdout,
        "a split index changed the reported plan"
    );
    for (path, (mtime, bytes)) in watched.iter().zip(before) {
        let (mtime_after, bytes_after) = file_stamp(path);
        assert_eq!(
            mtime_after,
            mtime,
            "dry run changed the mtime of {}",
            path.display()
        );
        assert!(
            bytes_after == bytes,
            "dry run changed the bytes of {}",
            path.display()
        );
    }
}

#[test]
fn confirm_saves_dirty_worktree_patches_and_removes_selected_items() {
    let fixture = setup_repo_fixture();

    let out = run_cleanup(&fixture, &fixture.wt_invoking, &["--confirm"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(0), "{stderr}");

    let stdout = String::from_utf8_lossy(&out.stdout);
    let patch_dir = stdout
        .lines()
        .find_map(|line| line.strip_prefix("Worktree backups saved in: "))
        .map(PathBuf::from)
        .unwrap_or_else(|| panic!("missing reported patch dir in:\n{stdout}"));
    assert!(
        patch_dir.starts_with(&fixture.tmpdir),
        "patch dir {patch_dir:?} outside tmpdir"
    );
    assert!(
        patch_dir.is_dir(),
        "reported patch dir was deleted: {patch_dir:?}"
    );

    let patch_path = stdout
        .lines()
        .find_map(|line| {
            line.strip_prefix("Saved dirty worktree patch: ")
                .and_then(|rest| rest.split(" (worktree:").next())
        })
        .map(PathBuf::from)
        .unwrap_or_else(|| panic!("missing saved patch path in:\n{stdout}"));
    assert!(
        patch_path.is_file(),
        "saved patch file missing: {patch_path:?}"
    );

    // Selected worktrees and branches are gone.
    assert!(!fixture.wt_dirty.exists());
    assert!(!fixture.wt_merged.exists());
    assert!(!fixture.wt_detached.exists());

    // Primary, invoking, agent-main worktrees and protected branches remain.
    assert!(fixture.primary.exists());
    assert!(fixture.wt_invoking.exists());
    assert!(fixture.wt_agent.exists());
    let branches_after = list_branches(&fixture.temp, &fixture.primary);
    assert_eq!(
        branches_after,
        vec![
            "agent-main".to_string(),
            "invoking-branch".to_string(),
            "main".to_string(),
        ]
    );

    // Verify the saved patch restores both tracked and untracked changes on top
    // of the base commit the output reported, with no SHA taken before cleanup.
    let base = reported_base(&stdout, "Saved dirty worktree patch: ", "wt-dirty");
    let verify_wt = restore_detached(&fixture, "verify-patch", &base);
    git_in(
        &fixture.temp,
        &verify_wt,
        &["apply", patch_path.to_str().unwrap()],
    );
    assert_eq!(
        fs::read_to_string(verify_wt.join("tracked.txt")).unwrap(),
        "v2 uncommitted\n"
    );
    assert_eq!(
        fs::read_to_string(verify_wt.join("untracked.txt")).unwrap(),
        "brand new file\n"
    );
}

#[test]
fn rejects_unknown_flags_and_alternate_confirm_spellings() {
    let fixture = setup_repo_fixture();
    let branches_before = list_branches(&fixture.temp, &fixture.primary);
    let worktrees_before = list_worktree_paths(&fixture.temp, &fixture.primary);

    for bad_arg in ["--yes", "--force", "-y", "confirm"] {
        let out = run_cleanup(&fixture, &fixture.wt_invoking, &[bad_arg]);
        assert_eq!(
            out.status.code(),
            Some(2),
            "expected usage error exit 2 for {bad_arg}, got {:?}, stderr: {}",
            out.status.code(),
            String::from_utf8_lossy(&out.stderr)
        );
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains(bad_arg), "{stderr}");
        assert!(stderr.contains("--confirm"), "{stderr}");
    }

    assert_eq!(
        branches_before,
        list_branches(&fixture.temp, &fixture.primary)
    );
    assert_eq!(
        worktrees_before,
        list_worktree_paths(&fixture.temp, &fixture.primary)
    );
}

#[test]
fn makefile_wires_cleanup_branches_safely() {
    let temp = cw_testkit::TempRoot::new("CONSTELLATION").unwrap();
    let root = temp.path();
    fs::copy(repo_root().join("Makefile"), root.join("Makefile")).unwrap();
    copy_script("cleanup-branches.sh", root);

    let help_out = temp
        .command("make")
        .arg("help")
        .current_dir(root)
        .output_with_deadline()
        .unwrap();
    assert_eq!(help_out.status.code(), Some(0));
    let help_stdout = String::from_utf8_lossy(&help_out.stdout);
    let help_line = help_stdout
        .lines()
        .find(|line| line.contains("make cleanup-branches"))
        .unwrap_or_else(|| panic!("missing help line in:\n{help_stdout}"));
    assert!(help_line.ends_with("(DESTRUCTIVE)"), "{help_line}");
    assert!(help_line.contains("CONFIRM=1"), "{help_line}");
    assert!(
        help_line.to_lowercase().contains("orbit drain"),
        "{help_line}"
    );

    for non_confirm in [
        vec!["-n", "cleanup-branches"],
        vec!["-n", "cleanup-branches", "CONFIRM=0"],
        vec!["-n", "cleanup-branches", "CONFIRM=yes"],
    ] {
        let out = temp
            .command("make")
            .args(&non_confirm)
            .current_dir(root)
            .output_with_deadline()
            .unwrap();
        assert_eq!(out.status.code(), Some(0));
        let recipe = String::from_utf8_lossy(&out.stdout);
        assert_eq!(recipe.trim(), "./scripts/cleanup-branches.sh");
    }

    let confirm_out = temp
        .command("make")
        .args(["-n", "cleanup-branches", "CONFIRM=1"])
        .current_dir(root)
        .output_with_deadline()
        .unwrap();
    assert_eq!(confirm_out.status.code(), Some(0));
    let confirm_recipe = String::from_utf8_lossy(&confirm_out.stdout);
    assert_eq!(
        confirm_recipe.trim(),
        "./scripts/cleanup-branches.sh --confirm"
    );
}

#[test]
fn cleanup_branches_target_still_runs_beside_a_file_of_its_name() {
    let temp = cw_testkit::TempRoot::new("CONSTELLATION").unwrap();
    let root = temp.path();
    fs::copy(repo_root().join("Makefile"), root.join("Makefile")).unwrap();
    copy_script("cleanup-branches.sh", root);
    // Without `.PHONY`, make would find this file, report the target as up to
    // date and print no recipe.
    fs::write(root.join("cleanup-branches"), "stray file\n").unwrap();

    let out = temp
        .command("make")
        .args(["-n", "cleanup-branches"])
        .current_dir(root)
        .output_with_deadline()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    let recipe = String::from_utf8_lossy(&out.stdout);
    assert_eq!(recipe.trim(), "./scripts/cleanup-branches.sh");
}

#[test]
fn unreadable_worktree_is_marked_in_dry_run_and_kept_on_confirm() {
    let fixture = setup_repo_fixture();
    // Corrupt wt-dirty's .git pointer so status cannot be read.
    fs::write(fixture.wt_dirty.join(".git"), "gitdir: /nonexistent\n").unwrap();

    let dry_out = run_cleanup(&fixture, &fixture.wt_invoking, &[]);
    assert_eq!(dry_out.status.code(), Some(0));
    let dry_stdout = String::from_utf8_lossy(&dry_out.stdout);
    let dirty_line = dry_stdout
        .lines()
        .find(|line| line.contains("wt-dirty"))
        .unwrap_or_else(|| panic!("missing wt-dirty line in:\n{dry_stdout}"));
    assert!(dirty_line.contains("UNREADABLE"), "{dirty_line}");

    let confirm_out = run_cleanup(&fixture, &fixture.wt_invoking, &["--confirm"]);
    assert_eq!(confirm_out.status.code(), Some(1));
    let confirm_stderr = String::from_utf8_lossy(&confirm_out.stderr);
    assert!(confirm_stderr.contains("wt-dirty"), "{confirm_stderr}");
    // Unreadable worktree must NOT be deleted (STD-03 R29).
    assert!(fixture.wt_dirty.exists());
    // Other valid removable worktrees were still removed.
    assert!(!fixture.wt_merged.exists());
    assert!(!fixture.wt_detached.exists());
}

fn reported_patch_for(stdout: &str, prefix: &str, worktree_hint: &str) -> PathBuf {
    stdout
        .lines()
        .find_map(|line| {
            let rest = line.strip_prefix(prefix)?;
            let (path, meta) = rest.split_once(" (worktree:")?;
            meta.contains(worktree_hint).then(|| PathBuf::from(path))
        })
        .unwrap_or_else(|| panic!("missing `{prefix}` for {worktree_hint} in:\n{stdout}"))
}

fn head_rev(temp: &cw_testkit::TempRoot, dir: &Path) -> String {
    let out = git_in(temp, dir, &["rev-parse", "HEAD"]);
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

fn index_blob(temp: &cw_testkit::TempRoot, dir: &Path, path: &str) -> String {
    let spec = format!(":{path}");
    let out = git_in(temp, dir, &["show", &spec]);
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn confirm_preserves_staged_unstaged_and_untracked_changes_together() {
    let fixture = setup_repo_fixture();
    let wt = &fixture.wt_dirty;

    // Reset the default dirty setup on wt-dirty so we have a clean base with multiple files.
    git_in(&fixture.temp, wt, &["reset", "--hard", "-q", "HEAD"]);
    fs::remove_file(wt.join("untracked.txt")).unwrap();
    commit_file(
        &fixture.temp,
        wt,
        "staged_matching_head.txt",
        "head copy\n",
        "add staged_matching_head",
    );
    commit_file(
        &fixture.temp,
        wt,
        "staged_and_unstaged.txt",
        "base both\n",
        "add staged_and_unstaged",
    );
    commit_file(&fixture.temp, wt, "unstaged.txt", "u1\n", "add unstaged");
    let base_rev = head_rev(&fixture.temp, wt);

    // 1. Staged edit whose working-tree file is restored to match HEAD.
    fs::write(wt.join("staged_matching_head.txt"), "staged only text\n").unwrap();
    git_in(&fixture.temp, wt, &["add", "staged_matching_head.txt"]);
    fs::write(wt.join("staged_matching_head.txt"), "head copy\n").unwrap();

    // 2. Same file with distinct staged and unstaged edits.
    fs::write(wt.join("staged_and_unstaged.txt"), "staged both\n").unwrap();
    git_in(&fixture.temp, wt, &["add", "staged_and_unstaged.txt"]);
    fs::write(wt.join("staged_and_unstaged.txt"), "unstaged both\n").unwrap();

    // 3. Staged new file.
    fs::write(wt.join("staged_new.txt"), "brand new staged\n").unwrap();
    git_in(&fixture.temp, wt, &["add", "staged_new.txt"]);

    // 4. Unstaged-only edit and unrelated untracked file.
    fs::write(wt.join("unstaged.txt"), "u2\n").unwrap();
    fs::write(wt.join("untracked.txt"), "brand new file\n").unwrap();

    let out = run_cleanup(&fixture, &fixture.wt_invoking, &["--confirm"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(0), "{stderr}");
    assert!(!wt.exists());

    let stdout = String::from_utf8_lossy(&out.stdout);
    let staged_patch =
        reported_patch_for(&stdout, "Saved dirty worktree staged patch: ", "wt-dirty");
    let worktree_patch = reported_patch_for(&stdout, "Saved dirty worktree patch: ", "wt-dirty");
    assert!(staged_patch.is_file(), "{staged_patch:?}");
    assert!(worktree_patch.is_file(), "{worktree_patch:?}");

    let base = reported_base(&stdout, "Saved dirty worktree staged patch: ", "wt-dirty");
    assert_eq!(base, base_rev, "reported base must be the checkout's HEAD");
    let verify_wt = restore_detached(&fixture, "verify-staged-and-worktree", &base);
    git_in(
        &fixture.temp,
        &verify_wt,
        &["apply", "--index", staged_patch.to_str().unwrap()],
    );
    git_in(
        &fixture.temp,
        &verify_wt,
        &["apply", worktree_patch.to_str().unwrap()],
    );

    assert_eq!(
        index_blob(&fixture.temp, &verify_wt, "staged_matching_head.txt"),
        "staged only text\n"
    );
    assert_eq!(
        fs::read_to_string(verify_wt.join("staged_matching_head.txt")).unwrap(),
        "head copy\n"
    );

    assert_eq!(
        index_blob(&fixture.temp, &verify_wt, "staged_and_unstaged.txt"),
        "staged both\n"
    );
    assert_eq!(
        fs::read_to_string(verify_wt.join("staged_and_unstaged.txt")).unwrap(),
        "unstaged both\n"
    );

    assert_eq!(
        index_blob(&fixture.temp, &verify_wt, "staged_new.txt"),
        "brand new staged\n"
    );
    assert_eq!(
        fs::read_to_string(verify_wt.join("staged_new.txt")).unwrap(),
        "brand new staged\n"
    );

    assert_eq!(
        index_blob(&fixture.temp, &verify_wt, "unstaged.txt"),
        "u1\n"
    );
    assert_eq!(
        fs::read_to_string(verify_wt.join("unstaged.txt")).unwrap(),
        "u2\n"
    );

    let tracked_untracked = git_in(&fixture.temp, &verify_wt, &["ls-files", "untracked.txt"]);
    assert!(
        tracked_untracked.stdout.is_empty(),
        "untracked.txt should not be staged"
    );
    assert_eq!(
        fs::read_to_string(verify_wt.join("untracked.txt")).unwrap(),
        "brand new file\n"
    );
}

#[test]
fn confirm_preserves_staged_only_worktree_in_index() {
    let fixture = setup_repo_fixture();
    let wt = &fixture.wt_dirty;

    git_in(&fixture.temp, wt, &["reset", "--hard", "-q", "HEAD"]);
    fs::remove_file(wt.join("untracked.txt")).unwrap();
    let base_rev = head_rev(&fixture.temp, wt);

    fs::write(wt.join("tracked.txt"), "only staged\n").unwrap();
    git_in(&fixture.temp, wt, &["add", "tracked.txt"]);

    let out = run_cleanup(&fixture, &fixture.wt_invoking, &["--confirm"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(0), "{stderr}");
    assert!(!wt.exists());

    let stdout = String::from_utf8_lossy(&out.stdout);
    let patch_dir = stdout
        .lines()
        .find_map(|line| line.strip_prefix("Worktree backups saved in: "))
        .map(PathBuf::from)
        .unwrap_or_else(|| panic!("missing reported patch dir in:\n{stdout}"));
    let staged_patch =
        reported_patch_for(&stdout, "Saved dirty worktree staged patch: ", "wt-dirty");
    assert!(staged_patch.is_file(), "{staged_patch:?}");
    let entries: Vec<_> = fs::read_dir(&patch_dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(entries, vec![staged_patch.clone()]);

    let base = reported_base(&stdout, "Saved dirty worktree staged patch: ", "wt-dirty");
    assert_eq!(base, base_rev, "reported base must be the checkout's HEAD");
    let verify_wt = restore_detached(&fixture, "verify-staged-only", &base);
    git_in(
        &fixture.temp,
        &verify_wt,
        &["apply", "--index", staged_patch.to_str().unwrap()],
    );
    assert_eq!(
        index_blob(&fixture.temp, &verify_wt, "tracked.txt"),
        "only staged\n"
    );
    assert_eq!(
        fs::read_to_string(verify_wt.join("tracked.txt")).unwrap(),
        "only staged\n"
    );
}

#[test]
fn confirm_preserves_intent_to_add_files_without_duplicating_them_in_staged_patch() {
    let fixture = setup_repo_fixture();
    let wt_alone = &fixture.wt_dirty;

    // Worktree 1: intent-to-add file with content alone.
    git_in(&fixture.temp, wt_alone, &["reset", "--hard", "-q", "HEAD"]);
    fs::remove_file(wt_alone.join("untracked.txt")).unwrap();
    let alone_base = head_rev(&fixture.temp, wt_alone);
    fs::write(wt_alone.join("n.txt"), "new content\n").unwrap();
    git_in(&fixture.temp, wt_alone, &["add", "-N", "n.txt"]);
    make_stat_stale(&fixture.temp, wt_alone);

    // Worktree 2: intent-to-add file beside a staged edit, an unstaged edit, and an untracked file.
    let wt_mixed = fixture.temp.elsewhere("wt-ita-mixed");
    git_in(
        &fixture.temp,
        &fixture.primary,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "ita-mixed",
            wt_mixed.to_str().unwrap(),
            "refs/heads/agent-main",
        ],
    );
    commit_file(
        &fixture.temp,
        &wt_mixed,
        "unstaged.txt",
        "u1\n",
        "add unstaged",
    );
    let mixed_base = head_rev(&fixture.temp, &wt_mixed);
    fs::write(wt_mixed.join("README.md"), "staged edit\n").unwrap();
    git_in(&fixture.temp, &wt_mixed, &["add", "README.md"]);
    fs::write(wt_mixed.join("n.txt"), "new content\n").unwrap();
    git_in(&fixture.temp, &wt_mixed, &["add", "-N", "n.txt"]);
    fs::write(wt_mixed.join("unstaged.txt"), "u2\n").unwrap();
    fs::write(wt_mixed.join("untracked.txt"), "brand new file\n").unwrap();
    make_stat_stale(&fixture.temp, &wt_mixed);

    let indexes_before = [wt_alone, &wt_mixed].map(|dir| {
        let idx = index_file(&fixture.temp, dir);
        let bytes = fs::read(&idx).unwrap();
        (idx, bytes)
    });

    // Dry run marks both DIRTY (not UNSAVABLE) and leaves their indexes untouched.
    let dry = run_cleanup(&fixture, &fixture.wt_invoking, &[]);
    let dry_stderr = String::from_utf8_lossy(&dry.stderr);
    assert_eq!(dry.status.code(), Some(0), "{dry_stderr}");
    let dry_stdout = String::from_utf8_lossy(&dry.stdout);
    for hint in ["wt-dirty", "wt-ita-mixed"] {
        let line = dry_stdout
            .lines()
            .find(|line| line.contains(hint))
            .unwrap_or_else(|| panic!("missing {hint} line in:\n{dry_stdout}"));
        assert!(line.contains("DIRTY"), "{line}");
        assert!(!line.contains("UNSAVABLE"), "{line}");
    }
    for (idx, before) in &indexes_before {
        assert_eq!(
            &fs::read(idx).unwrap(),
            before,
            "dry run rewrote index {}",
            idx.display()
        );
    }

    let out = run_cleanup(&fixture, &fixture.wt_invoking, &["--confirm"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(0), "{stderr}");
    assert!(!wt_alone.exists());
    assert!(!wt_mixed.exists());

    let stdout = String::from_utf8_lossy(&out.stdout);

    // Alone: only a .patch is saved (no empty .staged.patch), and it restores n.txt.
    assert!(
        !stdout.lines().any(|line| {
            line.starts_with("Saved dirty worktree staged patch: ") && line.contains("wt-dirty")
        }),
        "intent-to-add alone should not save a .staged.patch:\n{stdout}"
    );
    let alone_patch = reported_patch_for(&stdout, "Saved dirty worktree patch: ", "wt-dirty");
    assert_eq!(
        reported_base(&stdout, "Saved dirty worktree patch: ", "wt-dirty"),
        alone_base
    );
    let verify_alone = restore_detached(&fixture, "verify-ita-alone", &alone_base);
    git_in(
        &fixture.temp,
        &verify_alone,
        &["apply", alone_patch.to_str().unwrap()],
    );
    assert_eq!(
        fs::read_to_string(verify_alone.join("n.txt")).unwrap(),
        "new content\n"
    );
    assert!(
        git_in(&fixture.temp, &verify_alone, &["ls-files", "n.txt"])
            .stdout
            .is_empty(),
        "n.txt should not be tracked after applying .patch"
    );

    // Mixed: applying .staged.patch with --index and then .patch succeeds and restores all files.
    let mixed_staged = reported_patch_for(
        &stdout,
        "Saved dirty worktree staged patch: ",
        "wt-ita-mixed",
    );
    let mixed_patch = reported_patch_for(&stdout, "Saved dirty worktree patch: ", "wt-ita-mixed");
    assert_eq!(
        reported_base(
            &stdout,
            "Saved dirty worktree staged patch: ",
            "wt-ita-mixed"
        ),
        mixed_base
    );
    let verify_mixed = restore_detached(&fixture, "verify-ita-mixed", &mixed_base);
    git_in(
        &fixture.temp,
        &verify_mixed,
        &["apply", "--index", mixed_staged.to_str().unwrap()],
    );
    git_in(
        &fixture.temp,
        &verify_mixed,
        &["apply", mixed_patch.to_str().unwrap()],
    );
    assert_eq!(
        index_blob(&fixture.temp, &verify_mixed, "README.md"),
        "staged edit\n"
    );
    assert_eq!(
        fs::read_to_string(verify_mixed.join("README.md")).unwrap(),
        "staged edit\n"
    );
    assert_eq!(
        fs::read_to_string(verify_mixed.join("n.txt")).unwrap(),
        "new content\n"
    );
    assert!(
        git_in(&fixture.temp, &verify_mixed, &["ls-files", "n.txt"])
            .stdout
            .is_empty(),
        "n.txt should not be tracked after applying .staged.patch then .patch"
    );
    assert_eq!(
        index_blob(&fixture.temp, &verify_mixed, "unstaged.txt"),
        "u1\n"
    );
    assert_eq!(
        fs::read_to_string(verify_mixed.join("unstaged.txt")).unwrap(),
        "u2\n"
    );
    assert_eq!(
        fs::read_to_string(verify_mixed.join("untracked.txt")).unwrap(),
        "brand new file\n"
    );
    assert!(
        git_in(&fixture.temp, &verify_mixed, &["ls-files", "untracked.txt"])
            .stdout
            .is_empty(),
        "untracked.txt should not be tracked"
    );

    // Also confirm --confirm does not rewrite a worktree's index while computing
    // patches: force save_worktree_ignored to fail after save_worktree_patch runs
    // so the worktree stays on disk for inspection.
    let kept_fixture = setup_repo_fixture();
    ignore(&kept_fixture, "*.local\n");
    let wt_kept = &kept_fixture.wt_dirty;
    git_in(
        &kept_fixture.temp,
        wt_kept,
        &["reset", "--hard", "-q", "HEAD"],
    );
    fs::remove_file(wt_kept.join("untracked.txt")).unwrap();
    fs::write(wt_kept.join("n.txt"), "new content\n").unwrap();
    git_in(&kept_fixture.temp, wt_kept, &["add", "-N", "n.txt"]);
    fs::write(wt_kept.join("big.local"), vec![b'x'; 200]).unwrap();
    make_stat_stale(&kept_fixture.temp, wt_kept);
    let kept_idx = index_file(&kept_fixture.temp, wt_kept);
    let kept_idx_before = fs::read(&kept_idx).unwrap();

    let kept_out = kept_fixture
        .temp
        .command(&kept_fixture.script)
        .arg("--confirm")
        .current_dir(&kept_fixture.wt_invoking)
        .env("TMPDIR", &kept_fixture.tmpdir)
        .env("CLEANUP_BRANCHES_IGNORED_MAX_BYTES", "100")
        .output_with_deadline()
        .unwrap();
    assert_eq!(
        kept_out.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&kept_out.stderr)
    );
    assert!(wt_kept.exists());
    assert_eq!(
        fs::read(&kept_idx).unwrap(),
        kept_idx_before,
        "--confirm rewrote the worktree index while computing patches"
    );
}

#[test]
fn confirm_omits_absent_intent_to_add_deletions_and_agrees_with_dry_run() {
    let fixture = setup_repo_fixture();
    let wt_only = &fixture.wt_dirty;

    // Worktree 1: only change is an intent-to-add entry whose file was removed from disk.
    git_in(&fixture.temp, wt_only, &["reset", "--hard", "-q", "HEAD"]);
    fs::remove_file(wt_only.join("untracked.txt")).unwrap();
    fs::write(wt_only.join("absent.txt"), "discarded\n").unwrap();
    git_in(&fixture.temp, wt_only, &["add", "-N", "absent.txt"]);
    make_stat_stale(&fixture.temp, wt_only);
    fs::remove_file(wt_only.join("absent.txt")).unwrap();

    // Worktree 2: absent intent-to-add file beside a staged edit, an unstaged edit,
    // an untracked file, an existing intent-to-add file, a real tracked deletion,
    // and a tracked file staged-removed then intent-to-added and removed from disk.
    let wt_mixed = fixture.temp.elsewhere("wt-ita-absent-mixed");
    git_in(
        &fixture.temp,
        &fixture.primary,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "ita-absent-mixed",
            wt_mixed.to_str().unwrap(),
            "refs/heads/agent-main",
        ],
    );
    commit_file(&fixture.temp, &wt_mixed, "keep.txt", "k1\n", "add keep");
    commit_file(
        &fixture.temp,
        &wt_mixed,
        "deleted.txt",
        "tracked deletion\n",
        "add deleted",
    );
    commit_file(
        &fixture.temp,
        &wt_mixed,
        "rm_then_ita.txt",
        "gone from base\n",
        "add rm_then_ita",
    );
    let mixed_base = head_rev(&fixture.temp, &wt_mixed);
    fs::write(wt_mixed.join("README.md"), "staged edit\n").unwrap();
    git_in(&fixture.temp, &wt_mixed, &["add", "README.md"]);
    fs::write(wt_mixed.join("absent.txt"), "temp\n").unwrap();
    git_in(&fixture.temp, &wt_mixed, &["add", "-N", "absent.txt"]);
    fs::write(wt_mixed.join("present_ita.txt"), "still here\n").unwrap();
    git_in(&fixture.temp, &wt_mixed, &["add", "-N", "present_ita.txt"]);
    fs::write(wt_mixed.join("keep.txt"), "k2\n").unwrap();
    fs::write(wt_mixed.join("untracked.txt"), "brand new\n").unwrap();
    git_in(&fixture.temp, &wt_mixed, &["rm", "-q", "rm_then_ita.txt"]);
    fs::write(wt_mixed.join("rm_then_ita.txt"), "readded\n").unwrap();
    git_in(&fixture.temp, &wt_mixed, &["add", "-N", "rm_then_ita.txt"]);
    make_stat_stale(&fixture.temp, &wt_mixed);
    fs::remove_file(wt_mixed.join("absent.txt")).unwrap();
    fs::remove_file(wt_mixed.join("deleted.txt")).unwrap();
    fs::remove_file(wt_mixed.join("rm_then_ita.txt")).unwrap();

    // Worktree 3: absent intent-to-add file replaced by a directory holding an untracked file,
    // beside a staged edit, an unstaged edit, and another untracked file.
    let wt_dir = fixture.temp.elsewhere("wt-ita-absent-dir");
    git_in(
        &fixture.temp,
        &fixture.primary,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "ita-absent-dir",
            wt_dir.to_str().unwrap(),
            "refs/heads/agent-main",
        ],
    );
    commit_file(&fixture.temp, &wt_dir, "keep.txt", "d1\n", "add keep");
    let dir_base = head_rev(&fixture.temp, &wt_dir);
    fs::write(wt_dir.join("README.md"), "staged dir edit\n").unwrap();
    git_in(&fixture.temp, &wt_dir, &["add", "README.md"]);
    fs::write(wt_dir.join("replaced"), "temp\n").unwrap();
    git_in(&fixture.temp, &wt_dir, &["add", "-N", "replaced"]);
    fs::write(wt_dir.join("keep.txt"), "d2\n").unwrap();
    fs::write(wt_dir.join("untracked.txt"), "beside dir\n").unwrap();
    make_stat_stale(&fixture.temp, &wt_dir);
    fs::remove_file(wt_dir.join("replaced")).unwrap();
    fs::create_dir(wt_dir.join("replaced")).unwrap();
    fs::write(wt_dir.join("replaced").join("child.txt"), "nested child\n").unwrap();

    // Worktree 4: outer worktree containing a removable inner worktree, where the outer
    // worktree's only change is an intent-to-add entry whose path lives inside the inner
    // worktree (exercises dry-run simulation via list_simulated_removed_index_deletions).
    let wt_outer = fixture.temp.elsewhere("wt-ita-outer");
    git_in(
        &fixture.temp,
        &fixture.primary,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "ita-outer",
            wt_outer.to_str().unwrap(),
            "refs/heads/agent-main",
        ],
    );
    let wt_inner = wt_outer.join("inner");
    fs::create_dir(&wt_inner).unwrap();
    fs::write(wt_inner.join("ephemeral.txt"), "inside inner\n").unwrap();
    git_in(
        &fixture.temp,
        &wt_outer,
        &["add", "-N", "inner/ephemeral.txt"],
    );
    fs::remove_dir_all(&wt_inner).unwrap();
    git_in(
        &fixture.temp,
        &fixture.primary,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "ita-inner",
            wt_inner.to_str().unwrap(),
            "refs/heads/agent-main",
        ],
    );
    assert_eq!(
        String::from_utf8(
            git_in(
                &fixture.temp,
                &wt_outer,
                &["ls-files", "inner/ephemeral.txt"]
            )
            .stdout
        )
        .unwrap()
        .trim(),
        "inner/ephemeral.txt"
    );
    make_stat_stale(&fixture.temp, &wt_outer);
    // `make_stat_stale` ran `touch` on `inner/ephemeral.txt`; remove it so `wt_inner` stays clean.
    fs::remove_file(wt_inner.join("ephemeral.txt")).unwrap();

    let indexes_before = [wt_only, &wt_mixed, &wt_dir, &wt_outer].map(|dir| {
        let idx = index_file(&fixture.temp, dir);
        let bytes = fs::read(&idx).unwrap();
        (idx, bytes)
    });

    // Dry run: wt-dirty (absent ITA only) and wt-ita-outer (ITA only under removable inner)
    // have nothing to save and are neither DIRTY nor UNSAVABLE; mixed and dir are DIRTY
    // and savable; none of the indexes are rewritten.
    let dry = run_cleanup(&fixture, &fixture.wt_invoking, &[]);
    let dry_stderr = String::from_utf8_lossy(&dry.stderr);
    assert_eq!(dry.status.code(), Some(0), "{dry_stderr}");
    let dry_stdout = String::from_utf8_lossy(&dry.stdout);

    let only_line = dry_stdout
        .lines()
        .find(|line| line.contains("wt-dirty"))
        .unwrap_or_else(|| panic!("missing wt-dirty line in:\n{dry_stdout}"));
    assert!(!only_line.contains("DIRTY"), "{only_line}");
    assert!(!only_line.contains("UNSAVABLE"), "{only_line}");

    let outer_line = dry_stdout
        .lines()
        .find(|line| line.contains("wt-ita-outer") && !line.contains("wt-ita-outer/inner"))
        .unwrap_or_else(|| panic!("missing wt-ita-outer line in:\n{dry_stdout}"));
    assert!(!outer_line.contains("DIRTY"), "{outer_line}");
    assert!(!outer_line.contains("UNSAVABLE"), "{outer_line}");
    assert!(!outer_line.contains("CONTAINS_KEPT"), "{outer_line}");
    assert!(outer_line.contains("[clean]"), "{outer_line}");

    for hint in ["wt-ita-absent-mixed", "wt-ita-absent-dir"] {
        let line = dry_stdout
            .lines()
            .find(|line| line.contains(hint))
            .unwrap_or_else(|| panic!("missing {hint} line in:\n{dry_stdout}"));
        assert!(line.contains("DIRTY"), "{line}");
        assert!(!line.contains("UNSAVABLE"), "{line}");
    }

    for branch in ["orbit/task-1", "ita-outer", "ita-inner"] {
        let branch_line = dry_stdout
            .lines()
            .find(|line| line.trim_start().starts_with(&format!("{branch} ")))
            .unwrap_or_else(|| panic!("missing branch {branch} in:\n{dry_stdout}"));
        assert!(!branch_line.contains("IN_KEPT_WORKTREE"), "{branch_line}");
    }

    for (idx, before) in &indexes_before {
        assert_eq!(
            &fs::read(idx).unwrap(),
            before,
            "dry run rewrote index {}",
            idx.display()
        );
    }

    // --confirm agrees with dry run: removes every selected worktree and reports no patch
    // for the absent-ITA-only worktrees.
    let out = run_cleanup(&fixture, &fixture.wt_invoking, &["--confirm"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(0), "{stderr}");
    for removed in [wt_only, &wt_mixed, &wt_dir, &wt_outer, &wt_inner] {
        assert!(
            !removed.exists(),
            "{} was not removed:\n{stderr}",
            removed.display()
        );
    }

    let stdout = String::from_utf8_lossy(&out.stdout);
    for no_patch_hint in ["wt-dirty", "wt-ita-outer"] {
        assert!(
            !stdout.lines().any(|line| {
                line.starts_with("Saved dirty worktree") && line.contains(no_patch_hint)
            }),
            "absent-ITA-only worktree {no_patch_hint} should not report a saved patch:\n{stdout}"
        );
    }

    // Verify wt-ita-absent-mixed restores every staged, unstaged, untracked, present-ITA,
    // real deletion, and staged-rm-then-absent-ITA change cleanly.
    let mixed_staged = reported_patch_for(
        &stdout,
        "Saved dirty worktree staged patch: ",
        "wt-ita-absent-mixed",
    );
    let mixed_patch = reported_patch_for(
        &stdout,
        "Saved dirty worktree patch: ",
        "wt-ita-absent-mixed",
    );
    assert_eq!(
        reported_base(
            &stdout,
            "Saved dirty worktree staged patch: ",
            "wt-ita-absent-mixed"
        ),
        mixed_base
    );
    let verify_mixed = restore_detached(&fixture, "verify-ita-absent-mixed", &mixed_base);
    git_in(
        &fixture.temp,
        &verify_mixed,
        &["apply", "--index", mixed_staged.to_str().unwrap()],
    );
    git_in(
        &fixture.temp,
        &verify_mixed,
        &["apply", mixed_patch.to_str().unwrap()],
    );
    assert_eq!(
        index_blob(&fixture.temp, &verify_mixed, "README.md"),
        "staged edit\n"
    );
    assert_eq!(
        fs::read_to_string(verify_mixed.join("README.md")).unwrap(),
        "staged edit\n"
    );
    assert_eq!(index_blob(&fixture.temp, &verify_mixed, "keep.txt"), "k1\n");
    assert_eq!(
        fs::read_to_string(verify_mixed.join("keep.txt")).unwrap(),
        "k2\n"
    );
    assert_eq!(
        fs::read_to_string(verify_mixed.join("untracked.txt")).unwrap(),
        "brand new\n"
    );
    assert_eq!(
        fs::read_to_string(verify_mixed.join("present_ita.txt")).unwrap(),
        "still here\n"
    );
    assert!(!verify_mixed.join("deleted.txt").exists());
    assert_eq!(
        index_blob(&fixture.temp, &verify_mixed, "deleted.txt"),
        "tracked deletion\n"
    );
    assert!(!verify_mixed.join("rm_then_ita.txt").exists());
    assert!(
        git_in(
            &fixture.temp,
            &verify_mixed,
            &["ls-files", "rm_then_ita.txt"]
        )
        .stdout
        .is_empty(),
        "rm_then_ita.txt should be deleted from the index by .staged.patch"
    );
    assert!(!verify_mixed.join("absent.txt").exists());
    assert!(
        git_in(&fixture.temp, &verify_mixed, &["ls-files", "absent.txt"])
            .stdout
            .is_empty(),
        "absent.txt should not be tracked"
    );

    // Verify wt-ita-absent-dir restores every change including the untracked file inside the
    // directory that replaced the absent intent-to-add path.
    let dir_staged = reported_patch_for(
        &stdout,
        "Saved dirty worktree staged patch: ",
        "wt-ita-absent-dir",
    );
    let dir_patch =
        reported_patch_for(&stdout, "Saved dirty worktree patch: ", "wt-ita-absent-dir");
    assert_eq!(
        reported_base(
            &stdout,
            "Saved dirty worktree staged patch: ",
            "wt-ita-absent-dir"
        ),
        dir_base
    );
    let verify_dir = restore_detached(&fixture, "verify-ita-absent-dir", &dir_base);
    git_in(
        &fixture.temp,
        &verify_dir,
        &["apply", "--index", dir_staged.to_str().unwrap()],
    );
    git_in(
        &fixture.temp,
        &verify_dir,
        &["apply", dir_patch.to_str().unwrap()],
    );
    assert_eq!(
        index_blob(&fixture.temp, &verify_dir, "README.md"),
        "staged dir edit\n"
    );
    assert_eq!(
        fs::read_to_string(verify_dir.join("README.md")).unwrap(),
        "staged dir edit\n"
    );
    assert_eq!(index_blob(&fixture.temp, &verify_dir, "keep.txt"), "d1\n");
    assert_eq!(
        fs::read_to_string(verify_dir.join("keep.txt")).unwrap(),
        "d2\n"
    );
    assert_eq!(
        fs::read_to_string(verify_dir.join("untracked.txt")).unwrap(),
        "beside dir\n"
    );
    assert_eq!(
        fs::read_to_string(verify_dir.join("replaced").join("child.txt")).unwrap(),
        "nested child\n"
    );
}

#[test]
fn unmerged_worktree_cannot_be_saved_and_is_kept_on_confirm() {
    let fixture = setup_repo_fixture();
    let wt = &fixture.wt_dirty;

    git_in(&fixture.temp, wt, &["reset", "--hard", "-q", "HEAD"]);
    fs::remove_file(wt.join("untracked.txt")).unwrap();

    // Create a diverging branch from agent-main and merge it to leave UU conflict markers.
    git_in(
        &fixture.temp,
        &fixture.primary,
        &["branch", "conflict-side", "refs/heads/agent-main"],
    );
    let wt_side = fixture.temp.elsewhere("wt-conflict-side");
    git_in(
        &fixture.temp,
        &fixture.primary,
        &[
            "worktree",
            "add",
            "-q",
            wt_side.to_str().unwrap(),
            "conflict-side",
        ],
    );
    commit_file(
        &fixture.temp,
        &wt_side,
        "tracked.txt",
        "side\n",
        "side work",
    );

    let merge_out = fixture
        .temp
        .command("git")
        .arg("-C")
        .arg(wt)
        .args(["merge", "--no-commit", "conflict-side"])
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "test")
        .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
        .env("GIT_COMMITTER_NAME", "test")
        .env("GIT_COMMITTER_EMAIL", "test@example.invalid")
        .output_with_deadline()
        .unwrap();
    assert!(!merge_out.status.success(), "expected merge conflict");

    let out = run_cleanup(&fixture, &fixture.wt_invoking, &["--confirm"]);
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("wt-dirty"), "{stderr}");
    assert!(wt.exists(), "unmerged worktree must be retained");
    assert!(!fixture.wt_merged.exists());
    assert!(!fixture.wt_detached.exists());
}

#[test]
fn saved_patches_stay_applicable_under_color_and_textconv_config() {
    let fixture = setup_repo_fixture();
    let wt = &fixture.wt_dirty;

    git_in(&fixture.temp, wt, &["reset", "--hard", "-q", "HEAD"]);
    fs::remove_file(wt.join("untracked.txt")).unwrap();
    commit_file(
        &fixture.temp,
        wt,
        ".gitattributes",
        "tracked.txt diff=rot\n",
        "add attributes",
    );
    let base_rev = head_rev(&fixture.temp, wt);

    fs::write(wt.join("tracked.txt"), "staged text\n").unwrap();
    git_in(&fixture.temp, wt, &["add", "tracked.txt"]);
    fs::write(wt.join("tracked.txt"), "worktree text\n").unwrap();

    // The user's own config must not leak color codes or textconv output into
    // the saved patches; both would make `git apply` reject them.
    let out = fixture
        .temp
        .command(&fixture.script)
        .arg("--confirm")
        .current_dir(&fixture.wt_invoking)
        .env("TMPDIR", &fixture.tmpdir)
        .env("GIT_CONFIG_COUNT", "3")
        .env("GIT_CONFIG_KEY_0", "color.ui")
        .env("GIT_CONFIG_VALUE_0", "always")
        .env("GIT_CONFIG_KEY_1", "color.diff")
        .env("GIT_CONFIG_VALUE_1", "always")
        .env("GIT_CONFIG_KEY_2", "diff.rot.textconv")
        .env("GIT_CONFIG_VALUE_2", "rev")
        .output_with_deadline()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(0), "{stderr}");
    assert!(!wt.exists());

    let stdout = String::from_utf8_lossy(&out.stdout);
    let staged_patch =
        reported_patch_for(&stdout, "Saved dirty worktree staged patch: ", "wt-dirty");
    let worktree_patch = reported_patch_for(&stdout, "Saved dirty worktree patch: ", "wt-dirty");

    let base = reported_base(&stdout, "Saved dirty worktree staged patch: ", "wt-dirty");
    assert_eq!(base, base_rev, "reported base must be the checkout's HEAD");
    let verify_wt = restore_detached(&fixture, "verify-color-textconv", &base);
    git_in(
        &fixture.temp,
        &verify_wt,
        &["apply", "--index", staged_patch.to_str().unwrap()],
    );
    git_in(
        &fixture.temp,
        &verify_wt,
        &["apply", worktree_patch.to_str().unwrap()],
    );

    assert_eq!(
        index_blob(&fixture.temp, &verify_wt, "tracked.txt"),
        "staged text\n"
    );
    assert_eq!(
        fs::read_to_string(verify_wt.join("tracked.txt")).unwrap(),
        "worktree text\n"
    );
}

#[test]
fn untracked_only_worktree_is_dirty_and_recoverable_when_untracked_status_is_hidden() {
    let fixture = setup_repo_fixture();
    let wt = &fixture.wt_dirty;

    // A user config that hides untracked files from `git status`. The worktree
    // then holds only the nonignored untracked file that setup wrote.
    git_in(
        &fixture.temp,
        &fixture.primary,
        &["config", "status.showUntrackedFiles", "no"],
    );
    git_in(&fixture.temp, wt, &["reset", "--hard", "-q", "HEAD"]);
    assert!(
        git_in(&fixture.temp, wt, &["status", "--porcelain"])
            .stdout
            .is_empty(),
        "status must look clean for this regression to mean anything"
    );
    assert!(wt.join("untracked.txt").is_file());

    let dry_out = run_cleanup(&fixture, &fixture.wt_invoking, &[]);
    assert_eq!(dry_out.status.code(), Some(0));
    let dry_stdout = String::from_utf8_lossy(&dry_out.stdout);
    let dirty_line = dry_stdout
        .lines()
        .find(|line| line.contains("wt-dirty"))
        .unwrap_or_else(|| panic!("missing wt-dirty line in:\n{dry_stdout}"));
    assert!(dirty_line.contains("DIRTY"), "{dirty_line}");

    let out = run_cleanup(&fixture, &fixture.wt_invoking, &["--confirm"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(0), "{stderr}");
    assert!(!wt.exists());

    let stdout = String::from_utf8_lossy(&out.stdout);
    let patch_path = reported_patch_for(&stdout, "Saved dirty worktree patch: ", "wt-dirty");
    assert!(patch_path.is_file(), "{patch_path:?}");

    let base = reported_base(&stdout, "Saved dirty worktree patch: ", "wt-dirty");
    let verify_wt = restore_detached(&fixture, "verify-untracked-only", &base);
    git_in(
        &fixture.temp,
        &verify_wt,
        &["apply", patch_path.to_str().unwrap()],
    );
    assert_eq!(
        fs::read_to_string(verify_wt.join("untracked.txt")).unwrap(),
        "brand new file\n"
    );
}

/// Runs `--confirm` with `tmpdir` as TMPDIR and checks that the reported backup
/// survives the removal of every selected worktree and still applies.
fn assert_backup_survives_tmpdir(fixture: &RepoFixture, tmpdir: &Path, label: &str) {
    let out = fixture
        .temp
        .command(&fixture.script)
        .arg("--confirm")
        .current_dir(&fixture.wt_invoking)
        .env("TMPDIR", tmpdir)
        .output_with_deadline()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(0), "{label}: {stderr}");
    assert!(!fixture.wt_dirty.exists(), "{label}: dirty worktree kept");
    assert!(!fixture.wt_merged.exists(), "{label}: merged worktree kept");

    let stdout = String::from_utf8_lossy(&out.stdout);
    let patch_dir = stdout
        .lines()
        .find_map(|line| line.strip_prefix("Worktree backups saved in: "))
        .map(PathBuf::from)
        .unwrap_or_else(|| panic!("{label}: missing reported patch dir in:\n{stdout}"));
    assert!(
        patch_dir.is_dir(),
        "{label}: backup dir gone: {patch_dir:?}"
    );
    let patch_path = reported_patch_for(&stdout, "Saved dirty worktree patch: ", "wt-dirty");
    assert!(patch_path.is_file(), "{label}: patch gone: {patch_path:?}");
    let leftovers: Vec<_> = fs::read_dir(&patch_dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .filter(|name| name.to_string_lossy().starts_with('.'))
        .collect();
    assert!(leftovers.is_empty(), "{label}: scratch left: {leftovers:?}");

    let base = reported_base(&stdout, "Saved dirty worktree patch: ", "wt-dirty");
    let verify_wt = restore_detached(fixture, "verify-surviving-backup", &base);
    git_in(
        &fixture.temp,
        &verify_wt,
        &["apply", patch_path.to_str().unwrap()],
    );
    assert_eq!(
        fs::read_to_string(verify_wt.join("tracked.txt")).unwrap(),
        "v2 uncommitted\n"
    );
    assert_eq!(
        fs::read_to_string(verify_wt.join("untracked.txt")).unwrap(),
        "brand new file\n"
    );
}

#[test]
fn backup_moves_out_of_a_selected_worktree_that_holds_tmpdir() {
    let fixture = setup_repo_fixture();
    // TMPDIR sits inside the dirty worktree, hidden from its Git status.
    let inside = fixture.wt_dirty.join("scratch-tmp");
    fs::create_dir_all(&inside).unwrap();
    let git_dir = String::from_utf8(
        git_in(
            &fixture.temp,
            &fixture.wt_dirty,
            &["rev-parse", "--git-path", "info/exclude"],
        )
        .stdout,
    )
    .unwrap();
    let exclude = fixture.wt_dirty.join(git_dir.trim());
    fs::create_dir_all(exclude.parent().unwrap()).unwrap();
    fs::write(&exclude, "scratch-tmp/\n").unwrap();
    assert_backup_survives_tmpdir(&fixture, &inside, "direct");
}

#[cfg(unix)]
#[test]
fn backup_moves_out_of_a_selected_worktree_reached_through_a_symlink() {
    let fixture = setup_repo_fixture();
    let inside = fixture.wt_merged.join("scratch-tmp");
    fs::create_dir_all(&inside).unwrap();
    let link = fixture.temp.elsewhere("tmp-link");
    std::os::unix::fs::symlink(&inside, &link).unwrap();
    // The clean worktree holds the link target; the dirty one is backed up.
    let git_dir = String::from_utf8(
        git_in(
            &fixture.temp,
            &fixture.wt_merged,
            &["rev-parse", "--git-path", "info/exclude"],
        )
        .stdout,
    )
    .unwrap();
    let exclude = fixture.wt_merged.join(git_dir.trim());
    fs::create_dir_all(exclude.parent().unwrap()).unwrap();
    fs::write(&exclude, "scratch-tmp/\n").unwrap();
    assert_backup_survives_tmpdir(&fixture, &link, "symlink");
}

#[test]
fn confirm_pins_unmerged_branch_tips_so_removed_commits_can_be_restored() {
    let fixture = setup_repo_fixture();
    let out = run_cleanup(&fixture, &fixture.wt_invoking, &["--confirm"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(0), "{stderr}");
    let stdout = String::from_utf8_lossy(&out.stdout);

    // A branch with no checkout, and one that was checked out in a removed worktree.
    let (local_ref, local_sha) = reported_tip(&stdout, "branch: unmerged-local");
    let (orbit_ref, orbit_sha) = reported_tip(&stdout, "branch: orbit/task-1");
    assert!(
        local_ref.starts_with("refs/cleanup-backups/"),
        "{local_ref}"
    );
    assert!(
        stdout.contains("Unmerged tips preserved under: refs/cleanup-backups/"),
        "{stdout}"
    );
    // The worktree and branch steps report the checked-out branch once.
    assert_eq!(
        stdout
            .lines()
            .filter(|line| line.starts_with("Preserved unmerged tip: "))
            .filter(|line| line.contains(&orbit_ref))
            .count(),
        1,
        "{stdout}"
    );
    // Merged branches stay reachable from agent-main and need no pin.
    let pinned: Vec<_> = stdout
        .lines()
        .filter(|line| line.starts_with("Preserved unmerged tip: "))
        .collect();
    assert!(
        pinned
            .iter()
            .all(|line| !line.contains("merged-topic") && !line.contains("orbit/branch-only")),
        "{stdout}"
    );
    assert!(!list_branches(&fixture.temp, &fixture.primary).contains(&"unmerged-local".into()));

    expire_unreachable(&fixture);
    for (git_ref, sha, subject) in [
        (&local_ref, &local_sha, "unmerged local"),
        (&orbit_ref, &orbit_sha, "orbit work"),
    ] {
        let resolved = String::from_utf8(
            git_in(
                &fixture.temp,
                &fixture.primary,
                &["rev-parse", &format!("{git_ref}^{{commit}}")],
            )
            .stdout,
        )
        .unwrap();
        assert_eq!(resolved.trim(), sha);
        let log = String::from_utf8(
            git_in(
                &fixture.temp,
                &fixture.primary,
                &["log", "-1", "--format=%s", git_ref],
            )
            .stdout,
        )
        .unwrap();
        assert_eq!(log.trim(), subject);
    }

    // The operator restores a branch from the reported ref alone.
    git_in(
        &fixture.temp,
        &fixture.primary,
        &["branch", "restored-local", &local_ref],
    );
    let restored = fixture.temp.elsewhere("restored-local");
    git_in(
        &fixture.temp,
        &fixture.primary,
        &[
            "worktree",
            "add",
            "-q",
            restored.to_str().unwrap(),
            "restored-local",
        ],
    );
    assert_eq!(
        fs::read_to_string(restored.join("local.txt")).unwrap(),
        "local\n"
    );
}

#[test]
fn confirm_pins_detached_worktree_tip_so_it_can_be_restored() {
    let fixture = setup_repo_fixture();
    let out = run_cleanup(&fixture, &fixture.wt_invoking, &["--confirm"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(0), "{stderr}");
    assert!(!fixture.wt_detached.exists());

    let stdout = String::from_utf8_lossy(&out.stdout);
    let (git_ref, sha) = reported_tip(&stdout, "detached HEAD");
    assert!(git_ref.contains("/detached/"), "{git_ref}");

    let restored = restore_detached(&fixture, "restored-detached", &sha);
    assert_eq!(
        fs::read_to_string(restored.join("detach.txt")).unwrap(),
        "d\n"
    );
    let via_ref =
        String::from_utf8(git_in(&fixture.temp, &fixture.primary, &["rev-parse", &git_ref]).stdout)
            .unwrap();
    assert_eq!(via_ref.trim(), sha);
}

#[test]
fn confirm_keeps_unmerged_items_when_their_tips_cannot_be_pinned() {
    let fixture = setup_repo_fixture();
    // A regular file where the recovery namespace must be created blocks every pin.
    let common = String::from_utf8(
        git_in(
            &fixture.temp,
            &fixture.primary,
            &["rev-parse", "--git-common-dir"],
        )
        .stdout,
    )
    .unwrap();
    let refs_dir = fixture.primary.join(common.trim()).join("refs");
    fs::write(refs_dir.join("cleanup-backups"), "not a directory\n").unwrap();

    let out = run_cleanup(&fixture, &fixture.wt_invoking, &["--confirm"]);
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("failed to pin unmerged tip"), "{stderr}");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(!stdout.contains("Preserved unmerged tip"), "{stdout}");

    // Unmerged work stays put; merged work is still cleaned up.
    assert!(fixture.wt_dirty.exists());
    assert!(fixture.wt_detached.exists());
    let branches = list_branches(&fixture.temp, &fixture.primary);
    assert!(
        branches.contains(&"unmerged-local".to_string()),
        "{branches:?}"
    );
    assert!(
        branches.contains(&"orbit/task-1".to_string()),
        "{branches:?}"
    );
    assert!(
        !branches.contains(&"merged-topic".to_string()),
        "{branches:?}"
    );
    assert!(!fixture.wt_merged.exists());
}

/// Runs `--confirm` with a `git` first on the PATH that, just before Git's own
/// `worktree prune`, runs `change` (a git argument list, run inside `target`).
/// The script has by then selected `target`, so this changes it after discovery.
fn run_cleanup_changing_after_discovery(
    fixture: &RepoFixture,
    target: &Path,
    change: &[&str],
) -> Output {
    let inherited = fixture
        .temp
        .command("true")
        .get_envs()
        .find(|(name, _)| *name == "PATH")
        .and_then(|(_, value)| value.map(ToOwned::to_owned))
        .unwrap_or_default();
    let real_git = std::env::split_paths(&inherited)
        .map(|dir| dir.join("git"))
        .find(|candidate| candidate.is_file())
        .expect("a git on the PATH");
    let shim = fixture.temp.elsewhere("shim/git");
    fs::create_dir_all(shim.parent().unwrap()).unwrap();
    let change_args: Vec<String> = change.iter().map(|arg| format!("'{arg}'")).collect();
    fs::write(
        &shim,
        format!(
            "#!/bin/sh\nif [ \"$1\" = worktree ] && [ \"$2\" = prune ]; then\n  '{real}' -C '{target}' {change} >&2 || exit 99\nfi\nexec '{real}' \"$@\"\n",
            real = real_git.display(),
            target = target.display(),
            change = change_args.join(" "),
        ),
    )
    .unwrap();
    fs::set_permissions(&shim, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let mut path = shim.parent().unwrap().as_os_str().to_owned();
    path.push(":");
    path.push(inherited);
    fixture
        .temp
        .command(&fixture.script)
        .arg("--confirm")
        .current_dir(&fixture.wt_invoking)
        .env("TMPDIR", &fixture.tmpdir)
        .env("PATH", &path)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "test")
        .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
        .env("GIT_COMMITTER_NAME", "test")
        .env("GIT_COMMITTER_EMAIL", "test@example.invalid")
        .output_with_deadline()
        .unwrap()
}

#[test]
fn confirm_keeps_a_checkout_that_became_protected_after_discovery() {
    let fixture = setup_repo_fixture();
    // wt-merged is selected on `merged-topic`; it holds `agent-main` by removal.
    let out = run_cleanup_changing_after_discovery(
        &fixture,
        &fixture.wt_merged,
        &["checkout", "-q", "--ignore-other-worktrees", "agent-main"],
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains("changed since discovery") && stderr.contains("protected branch"),
        "{stderr}"
    );
    assert!(stderr.contains("wt-merged"), "{stderr}");

    // The protected checkout survives, still registered and on agent-main.
    assert!(fixture.wt_merged.exists());
    // Git lists resolved paths; macOS reaches its temporary directory by a link.
    let registered = fixture.wt_merged.canonicalize().unwrap();
    assert!(
        list_worktree_paths(&fixture.temp, &fixture.primary).contains(&registered),
        "wt-merged lost its registration"
    );
    let head = git_in(&fixture.temp, &fixture.wt_merged, &["symbolic-ref", "HEAD"]);
    assert_eq!(
        String::from_utf8_lossy(&head.stdout).trim(),
        "refs/heads/agent-main"
    );
    assert!(list_branches(&fixture.temp, &fixture.primary).contains(&"agent-main".to_string()));

    // The other selected checkouts are still cleaned up.
    assert!(!fixture.wt_detached.exists());
}

#[test]
fn confirm_keeps_a_checkout_whose_branch_changed_after_discovery() {
    let fixture = setup_repo_fixture();

    let out = run_cleanup_changing_after_discovery(
        &fixture,
        &fixture.wt_merged,
        &["checkout", "-q", "--detach"],
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains("changed since discovery")
            && stderr.contains("branch changed from merged-topic to detached"),
        "{stderr}"
    );
    assert!(fixture.wt_merged.exists());
    assert!(!fixture.wt_detached.exists());
}

#[test]
fn confirm_keeps_dirty_worktree_with_untracked_symlink_to_directory() {
    let fixture = setup_repo_fixture();
    let wt = &fixture.wt_dirty;

    // A clean base, then an untracked symlink to an existing directory beside
    // another uncommitted change. Git cannot save the link to a directory as a
    // patch, so the worktree must be kept rather than deleted without it.
    git_in(&fixture.temp, wt, &["reset", "--hard", "-q", "HEAD"]);
    fs::remove_file(wt.join("untracked.txt")).unwrap();
    fs::write(wt.join("tracked.txt"), "v2 uncommitted\n").unwrap();
    fs::create_dir(wt.join("sub")).unwrap();
    fs::write(wt.join("sub").join("f.txt"), "in sub\n").unwrap();
    std::os::unix::fs::symlink("sub", wt.join("dir_link")).unwrap();
    let tip = head_rev(&fixture.temp, wt);

    let out = run_cleanup(&fixture, &fixture.wt_invoking, &["--confirm"]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("dir_link"), "{stderr}");
    assert!(wt.exists(), "dirty worktree was removed: {stderr}");
    assert_eq!(
        fs::read_link(wt.join("dir_link")).unwrap(),
        PathBuf::from("sub")
    );
    assert_eq!(
        fs::read_to_string(wt.join("tracked.txt")).unwrap(),
        "v2 uncommitted\n"
    );

    // The branch checked out in this late-kept UNSAVABLE worktree is kept and
    // counted as a failed removal without a second branch-step pin, while the
    // single heads/orbit/task-1 ref written during the worktree step remains.
    let kept_branch_tip = String::from_utf8(
        git_in(
            &fixture.temp,
            &fixture.primary,
            &["rev-parse", "refs/heads/orbit/task-1"],
        )
        .stdout,
    )
    .unwrap();
    assert_eq!(kept_branch_tip.trim(), tip, "{stderr}");
    assert!(
        stderr
            .lines()
            .any(|line| line.contains("keeping branch orbit/task-1: checked out in worktree")),
        "{stderr}"
    );
    assert!(
        stderr.lines().any(|line| line == "  branch: orbit/task-1"),
        "{stderr}"
    );
    let (pinned_ref, pinned_sha) = reported_tip(&stdout, "branch: orbit/task-1, worktree: ");
    assert!(
        pinned_ref.ends_with("/heads/orbit/task-1"),
        "unexpected backup ref: {pinned_ref}"
    );
    assert_eq!(pinned_sha, tip);
    let tip_lines: Vec<_> = stdout
        .lines()
        .filter(|line| {
            line.starts_with("Preserved unmerged tip: ") && line.contains("/heads/orbit/task-1 ")
        })
        .collect();
    assert_eq!(tip_lines.len(), 1, "expected one pin report:\n{stdout}");
    let matching_refs: Vec<_> = String::from_utf8(
        git_in(
            &fixture.temp,
            &fixture.primary,
            &[
                "for-each-ref",
                "--format=%(refname) %(objectname)",
                "refs/cleanup-backups/",
            ],
        )
        .stdout,
    )
    .unwrap()
    .lines()
    .filter(|line| line.contains("/heads/orbit/task-1 "))
    .map(str::to_string)
    .collect();
    assert_eq!(
        matching_refs,
        vec![format!("{pinned_ref} {tip}")],
        "expected only the worktree-phase pin for orbit/task-1\nstdout:\n{stdout}"
    );

    let help_out = run_cleanup(&fixture, &fixture.wt_invoking, &["--help"]);
    assert_eq!(help_out.status.code(), Some(0));
    let help_stdout = String::from_utf8_lossy(&help_out.stdout);
    assert!(
        help_stdout.contains("no backup ref written during the branch")
            && help_stdout.contains("heads/<branch> ref written")
            && help_stdout.contains("during the worktree step stays"),
        "help text omits worktree-phase pin exception:\n{help_stdout}"
    );

    // Other selected worktrees are still removed.
    assert!(!fixture.wt_merged.exists());
    assert!(!fixture.wt_detached.exists());
}

#[test]
fn confirm_saves_untracked_symlink_to_file_as_a_symlink() {
    let fixture = setup_repo_fixture();
    let wt = &fixture.wt_dirty;

    git_in(&fixture.temp, wt, &["reset", "--hard", "-q", "HEAD"]);
    fs::remove_file(wt.join("untracked.txt")).unwrap();
    fs::write(wt.join("tracked.txt"), "v2 uncommitted\n").unwrap();
    std::os::unix::fs::symlink("tracked.txt", wt.join("file_link")).unwrap();

    let out = run_cleanup(&fixture, &fixture.wt_invoking, &["--confirm"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(0), "{stderr}");
    assert!(!wt.exists());

    let stdout = String::from_utf8_lossy(&out.stdout);
    let patch_path = reported_patch_for(&stdout, "Saved dirty worktree patch: ", "wt-dirty");
    let base = reported_base(&stdout, "Saved dirty worktree patch: ", "wt-dirty");
    let verify_wt = restore_detached(&fixture, "verify-file-symlink", &base);
    git_in(
        &fixture.temp,
        &verify_wt,
        &["apply", patch_path.to_str().unwrap()],
    );
    assert_eq!(
        fs::read_link(verify_wt.join("file_link")).unwrap(),
        PathBuf::from("tracked.txt")
    );
    assert_eq!(
        fs::read_to_string(verify_wt.join("tracked.txt")).unwrap(),
        "v2 uncommitted\n"
    );
}

/// Makes Git ignore `patterns` in every worktree of the fixture.
fn ignore(fixture: &RepoFixture, patterns: &str) {
    fs::write(fixture.primary.join(".git/info/exclude"), patterns).unwrap();
}

/// Writes `body` to `path` below `dir`, with its parents.
fn write_below(dir: &Path, path: &str, body: &str) {
    let file = dir.join(path);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, body).unwrap();
}

/// What the dry run prints. A run costs seconds, so a test looks every line of one
/// state up in one plan.
fn dry_run_plan(fixture: &RepoFixture) -> String {
    let out = run_cleanup(fixture, &fixture.wt_invoking, &[]);
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// The line of `plan` for the worktree `name`.
fn listed<'plan>(plan: &'plan str, name: &str) -> &'plan str {
    plan.lines()
        .find(|line| line.contains(name))
        .unwrap_or_else(|| panic!("no line for {name} in:\n{plan}"))
}

#[test]
fn ignored_files_are_marked_saved_and_recoverable_but_build_output_is_not() {
    const TAG: &str = "Signature: 8a477f597d28d172789f06886806bc55\n";
    let fixture = setup_repo_fixture();
    ignore(&fixture, "*.local\n-odd\ntarget/\nbuilt/\n");
    let clean = &fixture.wt_merged;
    let clean_path = clean.canonicalize().unwrap();
    write_below(clean, "target/CACHEDIR.TAG", TAG);
    write_below(clean, "target/debug/out", "rebuildable\n");
    let plan = dry_run_plan(&fixture);
    let line = listed(&plan, "wt-merged");
    assert!(line.contains("[clean]"), "build output alone: {line}");

    let kept = [
        (".env.local", "secret\n"),
        ("notes/deep file\nname.local", "nested\n"),
        ("-odd", "a name like an option\n"),
        ("sub/target/data", "no tag\n"),
        ("built/CACHEDIR.TAG", "Signature: another\n"),
    ];
    for (path, body) in kept {
        write_below(clean, path, body);
    }
    write_below(&fixture.wt_dirty, "beside.local", "beside an edit\n");
    let plan = dry_run_plan(&fixture);
    let line = listed(&plan, "wt-merged");
    assert!(line.contains("[IGNORED]"), "{line}");
    let line = listed(&plan, "wt-dirty");
    assert!(line.contains("DIRTY, IGNORED"), "{line}");
    assert_eq!(fs::read_dir(&fixture.tmpdir).unwrap().count(), 0);

    let out = run_cleanup(&fixture, &fixture.wt_invoking, &["--confirm"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(0), "{stderr}");
    assert!(!clean.exists() && !fixture.wt_dirty.exists());
    let stdout = String::from_utf8_lossy(&out.stdout);
    let not_saved = format!("Not saving build output: {}/target", clean_path.display());
    assert!(stdout.lines().any(|line| line == not_saved), "{stdout}");

    let restored = fixture.temp.elsewhere("restored");
    fs::create_dir_all(&restored).unwrap();
    for hint in ["wt-merged", "wt-dirty"] {
        let archive = reported_patch_for(&stdout, "Saved ignored files: ", hint);
        let out = fixture
            .temp
            .command("tar")
            .arg("-xf")
            .arg(&archive)
            .current_dir(&restored)
            .output_with_deadline()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    }
    for (path, body) in kept {
        let found = fs::read_to_string(restored.join(path)).unwrap();
        assert_eq!(found, body, "{path}");
    }
    assert!(restored.join("beside.local").is_file());
    assert!(!restored.join("target").exists(), "build output was saved");
}

#[test]
fn confirm_keeps_a_worktree_whose_ignored_files_cannot_be_saved() {
    use std::os::unix::fs::PermissionsExt as _;

    let fixture = setup_repo_fixture();
    ignore(&fixture, "*.local\n");
    let large = fixture.wt_merged.join("large.local");
    fs::write(&large, vec![b'x'; 20_000]).unwrap();
    let unreadable = fixture.wt_detached.join("unreadable.local");
    fs::write(&unreadable, "mine\n").unwrap();
    fs::set_permissions(&unreadable, fs::Permissions::from_mode(0o000)).unwrap();

    let out = fixture
        .temp
        .command(&fixture.script)
        .arg("--confirm")
        .current_dir(&fixture.wt_invoking)
        .env("TMPDIR", &fixture.tmpdir)
        .env("CLEANUP_BRANCHES_IGNORED_MAX_BYTES", "15000")
        .output_with_deadline()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains("the .ignored.tar holds over 15000 bytes"),
        "{stderr}"
    );
    for (kept, file) in [
        (&fixture.wt_merged, &large),
        (&fixture.wt_detached, &unreadable),
    ] {
        let said = format!(
            "failed to save ignored files; keeping worktree: {}",
            kept.canonicalize().unwrap().display()
        );
        assert!(stderr.contains(&said), "{stderr}");
        assert!(file.exists(), "{file:?} is gone");
    }
    assert!(!fixture.wt_dirty.exists(), "a savable worktree was kept");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(!stdout.contains("Saved ignored files"), "{stdout}");
}

/// A repository to take as a submodule, holding one committed file, `f`.
fn submodule_source(fixture: &RepoFixture, name: &str) -> PathBuf {
    let source = fixture.temp.elsewhere(name);
    fs::create_dir_all(&source).unwrap();
    git_in(&fixture.temp, &source, &["init", "-q", "-b", "main"]);
    commit_file(&fixture.temp, &source, "f", "committed\n", "submodule base");
    source
}

/// Commits `source` as the submodule `m` of the checkout at `dir`, with its own
/// submodules populated, and returns its directory. Git ignores `*.local` there.
fn add_submodule(fixture: &RepoFixture, dir: &Path, source: &Path) -> PathBuf {
    const FILE_OK: &str = "protocol.file.allow=always";
    let temp = &fixture.temp;
    let source = source.to_str().unwrap();
    git_in(
        temp,
        dir,
        &["-c", FILE_OK, "submodule", "add", "-q", source, "m"],
    );
    git_in(
        temp,
        dir,
        &[
            "-c",
            FILE_OK,
            "submodule",
            "update",
            "-q",
            "--init",
            "--recursive",
        ],
    );
    git_in(temp, dir, &["commit", "-q", "-m", "add submodule"]);
    let module = dir.join("m");
    let nested = module.join("m");
    for repo in [&module, &nested] {
        if repo.join(".git").exists() {
            let path = git_in(temp, repo, &["rev-parse", "--git-path", "info/exclude"]);
            let path = String::from_utf8(path.stdout).unwrap();
            write_below(repo, path.trim(), "*.local\n");
        }
    }
    module
}

/// The dry run marks each of `held` and `--confirm` keeps it, naming the
/// submodule, while each of `removed` is still cleaned up.
fn assert_submodule_work_is_kept(fixture: &RepoFixture, held: &[(&Path, &str)], removed: &[&Path]) {
    let plan = dry_run_plan(fixture);
    for (wt, _) in held {
        let line = listed(&plan, wt.file_name().unwrap().to_str().unwrap());
        assert!(line.contains("SUBMODULE"), "{line}");
    }
    for wt in removed {
        let line = listed(&plan, wt.file_name().unwrap().to_str().unwrap());
        assert!(!line.contains("SUBMODULE"), "{line}");
    }
    let held: Vec<_> = held
        .iter()
        .map(|(wt, file)| (wt.canonicalize().unwrap(), *file))
        .collect();

    let out = run_cleanup(fixture, &fixture.wt_invoking, &["--confirm"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{stderr}");
    for (wt, file) in held {
        let (submodule, _) = file.rsplit_once('/').unwrap();
        let said = format!("submodule: {}/{submodule}", wt.display());
        assert!(stderr.lines().any(|line| line.ends_with(&said)), "{stderr}");
        assert!(wt.join(file).is_file(), "{file} is gone: {stderr}");
    }
    for wt in removed {
        assert!(!wt.exists(), "{} was kept: {stderr}", wt.display());
    }
}

#[test]
fn confirm_keeps_a_worktree_whose_submodule_holds_ignored_or_untracked_files() {
    let fixture = setup_repo_fixture();
    let source = submodule_source(&fixture, "sub-source");
    let (ignored, untracked, clean) = (&fixture.wt_merged, &fixture.wt_detached, &fixture.wt_dirty);
    write_below(
        &add_submodule(&fixture, ignored, &source),
        "secret.local",
        "s\n",
    );
    write_below(
        &add_submodule(&fixture, untracked, &source),
        "untracked.txt",
        "u\n",
    );
    add_submodule(&fixture, clean, &source);

    assert_submodule_work_is_kept(
        &fixture,
        &[(ignored, "m/secret.local"), (untracked, "m/untracked.txt")],
        &[clean],
    );
}

#[test]
fn confirm_keeps_a_worktree_whose_submodule_holds_edits_commits_or_nested_work() {
    let fixture = setup_repo_fixture();
    let source = submodule_source(&fixture, "sub-source");
    let outer = submodule_source(&fixture, "outer-source");
    add_submodule(&fixture, &outer, &source);
    let (edited, committed, nested) = (&fixture.wt_merged, &fixture.wt_detached, &fixture.wt_dirty);
    write_below(&add_submodule(&fixture, edited, &source), "f", "edited\n");
    // Clean to `git status`: only the commit itself would be lost.
    let module = add_submodule(&fixture, committed, &source);
    commit_file(&fixture.temp, &module, "f", "local\n", "local only");
    let module = add_submodule(&fixture, nested, &outer);
    write_below(&module, "m/secret.local", "s\n");

    assert_submodule_work_is_kept(
        &fixture,
        &[
            (edited, "m/f"),
            (committed, "m/f"),
            (nested, "m/m/secret.local"),
        ],
        &[],
    );
}

#[test]
fn confirm_keeps_a_worktree_with_files_in_an_unpopulated_submodule() {
    let fixture = setup_repo_fixture();
    let source = submodule_source(&fixture, "sub-source");
    let (stray, empty) = (&fixture.wt_merged, &fixture.wt_detached);
    for wt in [stray, empty] {
        add_submodule(&fixture, wt, &source);
        git_in(&fixture.temp, wt, &["submodule", "deinit", "-q", "-f", "m"]);
    }
    write_below(stray, "m/stray.txt", "s\n");

    assert_submodule_work_is_kept(&fixture, &[(stray, "m/stray.txt")], &[empty]);
}

/// Absolute git directory of `dir` (`.git/worktrees/<name>` for a linked worktree).
fn worktree_git_dir(temp: &cw_testkit::TempRoot, dir: &Path) -> PathBuf {
    let out = git_in(temp, dir, &["rev-parse", "--absolute-git-dir"]);
    PathBuf::from(String::from_utf8(out.stdout).unwrap().trim())
}

/// Commits an unpushed change on a new local branch in `repo`, then switches back to `main`.
fn commit_unpushed_on_branch(temp: &cw_testkit::TempRoot, repo: &Path, branch: &str) -> String {
    git_in(temp, repo, &["checkout", "-q", "-b", branch]);
    commit_file(temp, repo, "f", "local wip\n", "local wip");
    let sha = head_rev(temp, repo);
    git_in(temp, repo, &["checkout", "-q", "main"]);
    sha
}

#[test]
fn confirm_keeps_unpushed_submodule_commits_in_worktree_modules_gitdirs() {
    const FILE_OK: &str = "protocol.file.allow=always";
    let fixture = setup_repo_fixture();
    let source = submodule_source(&fixture, "sub-source");
    let outer = submodule_source(&fixture, "outer-source");
    add_submodule(&fixture, &outer, &source);

    // Put submodule `m` on `agent-main` so worktrees checked out there are merged (`[clean]`).
    add_submodule(&fixture, &fixture.wt_agent, &source);

    // 1. Plain `git submodule deinit m` after committing unpushed work on `local-wip`.
    let wt_deinit = &fixture.wt_merged;
    git_in(
        &fixture.temp,
        wt_deinit,
        &["merge", "-q", "--ff-only", "refs/heads/agent-main"],
    );
    git_in(
        &fixture.temp,
        wt_deinit,
        &[
            "-c",
            FILE_OK,
            "submodule",
            "update",
            "-q",
            "--init",
            "--recursive",
        ],
    );
    let deinit_sha = commit_unpushed_on_branch(&fixture.temp, &wt_deinit.join("m"), "local-wip");
    git_in(
        &fixture.temp,
        wt_deinit,
        &["submodule", "deinit", "-q", "m"],
    );
    assert!(!wt_deinit.join("m/.git").exists());

    // 2. `git checkout --recurse-submodules` to a branch without the submodule (`main`).
    let wt_absent = &fixture.wt_detached;
    git_in(
        &fixture.temp,
        wt_absent,
        &["checkout", "-q", "--detach", "refs/heads/agent-main"],
    );
    git_in(
        &fixture.temp,
        wt_absent,
        &[
            "-c",
            FILE_OK,
            "submodule",
            "update",
            "-q",
            "--init",
            "--recursive",
        ],
    );
    let absent_sha = commit_unpushed_on_branch(&fixture.temp, &wt_absent.join("m"), "local-work");
    git_in(
        &fixture.temp,
        wt_absent,
        &[
            "checkout",
            "-q",
            "--recurse-submodules",
            "--detach",
            "refs/heads/main",
        ],
    );
    assert!(!wt_absent.join("m").exists());

    // 3. Clean control: deinit'd submodule with no unpushed commits is still removed.
    // Set up before the nested submodule: `submodule add` of `outer` below rewrites
    // `submodule.m.url` in the repository's shared `.git/config`, so an update after it
    // would clone `outer`, which lacks the gitlink commit.
    let wt_clean = fixture.temp.elsewhere("wt-clean-deinit");
    git_in(
        &fixture.temp,
        &fixture.primary,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "clean-deinit",
            wt_clean.to_str().unwrap(),
            "refs/heads/agent-main",
        ],
    );
    git_in(
        &fixture.temp,
        &wt_clean,
        &[
            "-c",
            FILE_OK,
            "submodule",
            "update",
            "-q",
            "--init",
            "--recursive",
        ],
    );
    git_in(
        &fixture.temp,
        &wt_clean,
        &["submodule", "deinit", "-q", "m"],
    );

    // 4. Nested submodule unpushed commit preserved in `modules/m/modules/m` after checkout.
    let wt_nested = &fixture.wt_dirty;
    git_in(&fixture.temp, wt_nested, &["reset", "--hard", "-q", "HEAD"]);
    fs::remove_file(wt_nested.join("untracked.txt")).unwrap();
    git_in(
        &fixture.temp,
        wt_nested,
        &["checkout", "-q", "-b", "no-nested", "refs/heads/main"],
    );
    git_in(
        &fixture.temp,
        wt_nested,
        &["checkout", "-q", "--detach", "refs/heads/main"],
    );
    let nested_mod = add_submodule(&fixture, wt_nested, &outer);
    let nested_sha = commit_unpushed_on_branch(&fixture.temp, &nested_mod.join("m"), "nested-wip");
    git_in(
        &fixture.temp,
        wt_nested,
        &["checkout", "-q", "--recurse-submodules", "no-nested"],
    );
    assert!(!wt_nested.join("m").exists());

    let plan = dry_run_plan(&fixture);
    for wt in [wt_deinit, wt_absent, wt_nested] {
        let line = listed(&plan, wt.file_name().unwrap().to_str().unwrap());
        assert!(line.contains("[SUBMODULE]"), "{line}");
    }
    let clean_line = listed(&plan, "wt-clean-deinit");
    assert!(clean_line.contains("[clean]"), "{clean_line}");

    let deinit_gitdir = worktree_git_dir(&fixture.temp, wt_deinit).join("modules/m");
    let absent_gitdir = worktree_git_dir(&fixture.temp, wt_absent).join("modules/m");
    let nested_gitdir = worktree_git_dir(&fixture.temp, wt_nested).join("modules/m/modules/m");
    let held_cases = [
        (
            wt_deinit.canonicalize().unwrap(),
            "m",
            &deinit_gitdir,
            "local-wip",
            &deinit_sha,
        ),
        (
            wt_absent.canonicalize().unwrap(),
            "m",
            &absent_gitdir,
            "local-work",
            &absent_sha,
        ),
        (
            wt_nested.canonicalize().unwrap(),
            "m/m",
            &nested_gitdir,
            "nested-wip",
            &nested_sha,
        ),
    ];

    let out = run_cleanup(&fixture, &fixture.wt_invoking, &["--confirm"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{stderr}");

    for (wt, sub, mod_gitdir, branch, expected_sha) in held_cases {
        let said = format!("submodule: {}/{sub}", wt.display());
        assert!(stderr.lines().any(|line| line.ends_with(&said)), "{stderr}");
        assert!(wt.exists(), "{} was removed: {stderr}", wt.display());
        let resolved = git_in(
            &fixture.temp,
            &fixture.primary,
            &[
                "--git-dir",
                mod_gitdir.to_str().unwrap(),
                "rev-parse",
                "--verify",
                &format!("refs/heads/{branch}^{{commit}}"),
            ],
        );
        assert_eq!(
            String::from_utf8(resolved.stdout).unwrap().trim(),
            expected_sha
        );
    }
    assert!(
        !wt_clean.exists(),
        "clean deinit worktree was kept: {stderr}"
    );
}

#[test]
fn unreadable_module_gitdir_is_marked_unreadable_and_kept_on_confirm() {
    use std::os::unix::fs::PermissionsExt as _;

    const FILE_OK: &str = "protocol.file.allow=always";
    let fixture = setup_repo_fixture();
    let source = submodule_source(&fixture, "sub-source");
    add_submodule(&fixture, &fixture.wt_agent, &source);

    // 1. Unreadable module gitdir (`chmod 000 modules/m`) after `git submodule deinit`.
    let wt_chmod_dir = &fixture.wt_merged;
    git_in(
        &fixture.temp,
        wt_chmod_dir,
        &["merge", "-q", "--ff-only", "refs/heads/agent-main"],
    );
    git_in(
        &fixture.temp,
        wt_chmod_dir,
        &[
            "-c",
            FILE_OK,
            "submodule",
            "update",
            "-q",
            "--init",
            "--recursive",
        ],
    );
    git_in(
        &fixture.temp,
        wt_chmod_dir,
        &["submodule", "deinit", "-q", "m"],
    );
    let dir_mod_gitdir = worktree_git_dir(&fixture.temp, wt_chmod_dir).join("modules/m");

    // 2. Unreadable `refs/heads` inside a module gitdir after switching off the submodule.
    let wt_chmod_refs = &fixture.wt_detached;
    git_in(
        &fixture.temp,
        wt_chmod_refs,
        &["checkout", "-q", "--detach", "refs/heads/agent-main"],
    );
    git_in(
        &fixture.temp,
        wt_chmod_refs,
        &[
            "-c",
            FILE_OK,
            "submodule",
            "update",
            "-q",
            "--init",
            "--recursive",
        ],
    );
    commit_unpushed_on_branch(&fixture.temp, &wt_chmod_refs.join("m"), "hidden-wip");
    git_in(
        &fixture.temp,
        wt_chmod_refs,
        &[
            "checkout",
            "-q",
            "--recurse-submodules",
            "--detach",
            "refs/heads/main",
        ],
    );
    let refs_heads = worktree_git_dir(&fixture.temp, wt_chmod_refs).join("modules/m/refs/heads");

    // Clean `wt-dirty` so we confirm unrelated removable worktrees are still cleaned up.
    git_in(
        &fixture.temp,
        &fixture.wt_dirty,
        &["reset", "--hard", "-q", "HEAD"],
    );
    fs::remove_file(fixture.wt_dirty.join("untracked.txt")).unwrap();

    let _guard = ModeGuard(vec![dir_mod_gitdir.clone(), refs_heads.clone()]);
    fs::set_permissions(&dir_mod_gitdir, fs::Permissions::from_mode(0o000)).unwrap();
    fs::set_permissions(&refs_heads, fs::Permissions::from_mode(0o000)).unwrap();

    let plan = dry_run_plan(&fixture);
    for wt in [wt_chmod_dir, wt_chmod_refs] {
        let line = listed(&plan, wt.file_name().unwrap().to_str().unwrap());
        assert!(line.contains("UNREADABLE"), "{line}");
        assert!(!line.contains("[clean]"), "{line}");
    }

    let out = run_cleanup(&fixture, &fixture.wt_invoking, &["--confirm"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{stderr}");

    for wt in [wt_chmod_dir, wt_chmod_refs] {
        let expected = format!("{}/m", wt.canonicalize().unwrap().display());
        assert!(stderr.contains(&expected), "{stderr}");
        assert!(wt.exists(), "{} was removed: {stderr}", wt.display());
    }
    assert!(
        !fixture.wt_dirty.exists(),
        "clean worktree was kept: {stderr}"
    );
}

#[test]
fn missing_worktree_submodule_commits_and_unreadable_gitdirs_are_kept() {
    use std::os::unix::fs::PermissionsExt as _;

    const FILE_OK: &str = "protocol.file.allow=always";
    let fixture = setup_repo_fixture();
    let source = submodule_source(&fixture, "sub-source");

    // Put namespaced submodule `ns/one` on `agent-main` so worktrees on it are merged.
    git_in(
        &fixture.temp,
        &fixture.wt_agent,
        &[
            "-c",
            FILE_OK,
            "submodule",
            "add",
            "-q",
            source.to_str().unwrap(),
            "ns/one",
        ],
    );
    git_in(
        &fixture.temp,
        &fixture.wt_agent,
        &[
            "-c",
            FILE_OK,
            "submodule",
            "update",
            "-q",
            "--init",
            "--recursive",
        ],
    );
    git_in(
        &fixture.temp,
        &fixture.wt_agent,
        &["commit", "-q", "-m", "add namespaced submodule"],
    );

    // 1. Missing worktree with unpushed submodule commits in
    // `.git/worktrees/<name>/modules/ns/one`.
    let wt_sub = &fixture.wt_merged;
    let wt_sub_canon = wt_sub.canonicalize().unwrap();
    git_in(
        &fixture.temp,
        wt_sub,
        &["merge", "-q", "--ff-only", "refs/heads/agent-main"],
    );
    git_in(
        &fixture.temp,
        wt_sub,
        &[
            "-c",
            FILE_OK,
            "submodule",
            "update",
            "-q",
            "--init",
            "--recursive",
        ],
    );
    let sub_sha = commit_unpushed_on_branch(&fixture.temp, &wt_sub.join("ns/one"), "local-wip");
    let wt_sub_gitdir = worktree_git_dir(&fixture.temp, wt_sub);
    fs::remove_dir_all(wt_sub).unwrap();

    // 2. Missing worktree whose module gitdir cannot be read.
    let wt_unreadable = &fixture.wt_detached;
    let wt_unreadable_canon = wt_unreadable.canonicalize().unwrap();
    git_in(
        &fixture.temp,
        wt_unreadable,
        &["checkout", "-q", "--detach", "refs/heads/agent-main"],
    );
    git_in(
        &fixture.temp,
        wt_unreadable,
        &[
            "-c",
            FILE_OK,
            "submodule",
            "update",
            "-q",
            "--init",
            "--recursive",
        ],
    );
    let wt_unreadable_gitdir = worktree_git_dir(&fixture.temp, wt_unreadable);
    let unreadable_mod_gitdir = wt_unreadable_gitdir.join("modules/ns/one");
    fs::remove_dir_all(wt_unreadable).unwrap();

    // 3. Missing worktree with a clean (pushed) submodule and nothing to lose: still pruned.
    let wt_clean = fixture.temp.elsewhere("wt-missing-clean");
    git_in(
        &fixture.temp,
        &fixture.primary,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "missing-clean",
            wt_clean.to_str().unwrap(),
            "refs/heads/agent-main",
        ],
    );
    let wt_clean_canon = wt_clean.canonicalize().unwrap();
    git_in(
        &fixture.temp,
        &wt_clean,
        &[
            "-c",
            FILE_OK,
            "submodule",
            "update",
            "-q",
            "--init",
            "--recursive",
        ],
    );
    let wt_clean_gitdir = worktree_git_dir(&fixture.temp, &wt_clean);
    fs::remove_dir_all(&wt_clean).unwrap();

    let _guard = ModeGuard(vec![unreadable_mod_gitdir.clone()]);
    fs::set_permissions(&unreadable_mod_gitdir, fs::Permissions::from_mode(0o000)).unwrap();

    // Dry run marks MISSING + SUBMODULE / UNREADABLE / PRUNABLE accurately.
    let plan = dry_run_plan(&fixture);
    let sub_line = listed(&plan, "wt-merged");
    assert!(
        sub_line.contains("MISSING") && sub_line.contains("SUBMODULE"),
        "{sub_line}"
    );
    assert!(!sub_line.contains("PRUNABLE"), "{sub_line}");

    let unreadable_line = listed(&plan, "wt-detached");
    assert!(
        unreadable_line.contains("MISSING") && unreadable_line.contains("UNREADABLE"),
        "{unreadable_line}"
    );
    assert!(!unreadable_line.contains("PRUNABLE"), "{unreadable_line}");

    let clean_line = listed(&plan, "wt-missing-clean");
    assert!(
        clean_line.contains("MISSING") && clean_line.contains("PRUNABLE"),
        "{clean_line}"
    );
    assert!(
        !clean_line.contains("SUBMODULE") && !clean_line.contains("UNREADABLE"),
        "{clean_line}"
    );

    // --confirm keeps both protected gitdirs, names their submodules on stderr,
    // exits non-zero, and still prunes the clean missing worktree.
    let out = run_cleanup(&fixture, &fixture.wt_invoking, &["--confirm"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{stderr}");

    let sub_said = format!("submodule: {}/ns/one", wt_sub_canon.display());
    assert!(
        stderr.lines().any(|line| line.ends_with(&sub_said)),
        "{stderr}"
    );
    let unreadable_said = format!("{}/ns/one", wt_unreadable_canon.display());
    assert!(stderr.contains(&unreadable_said), "{stderr}");

    assert!(
        wt_sub_gitdir.is_dir(),
        "missing worktree gitdir with unpushed submodule commits was pruned: {stderr}"
    );
    let mod_gitdir = wt_sub_gitdir.join("modules/ns/one");
    let resolved = git_in(
        &fixture.temp,
        &fixture.primary,
        &[
            "-c",
            "core.bare=false",
            "--git-dir",
            mod_gitdir.to_str().unwrap(),
            "--work-tree",
            mod_gitdir.to_str().unwrap(),
            "rev-parse",
            "--verify",
            "refs/heads/local-wip^{commit}",
        ],
    );
    assert_eq!(String::from_utf8(resolved.stdout).unwrap().trim(), sub_sha);

    assert!(
        wt_unreadable_gitdir.is_dir(),
        "missing worktree gitdir with unreadable module gitdir was pruned: {stderr}"
    );

    assert!(
        !wt_clean_gitdir.exists(),
        "clean missing worktree gitdir was not pruned: {stderr}"
    );
    let registered = list_worktree_paths(&fixture.temp, &fixture.primary);
    assert!(registered.contains(&wt_sub_canon), "{registered:?}");
    assert!(registered.contains(&wt_unreadable_canon), "{registered:?}");
    assert!(!registered.contains(&wt_clean_canon), "{registered:?}");
}

#[test]
fn missing_detached_worktree_tip_is_pinned_before_pruning_and_clean_missing_is_pruned() {
    let fixture = setup_repo_fixture();
    let detached_sha = head_rev(&fixture.temp, &fixture.wt_detached);
    let wt_detached_canon = fixture.wt_detached.canonicalize().unwrap();
    let wt_detached_gitdir = worktree_git_dir(&fixture.temp, &fixture.wt_detached);
    let wt_merged_canon = fixture.wt_merged.canonicalize().unwrap();
    let wt_merged_gitdir = worktree_git_dir(&fixture.temp, &fixture.wt_merged);

    fs::remove_dir_all(&fixture.wt_detached).unwrap();
    fs::remove_dir_all(&fixture.wt_merged).unwrap();

    let plan = dry_run_plan(&fixture);
    let detached_line = listed(&plan, "wt-detached");
    assert!(
        detached_line.contains("MISSING")
            && detached_line.contains("PRUNABLE")
            && detached_line.contains("UNMERGED"),
        "{detached_line}"
    );
    let merged_line = listed(&plan, "wt-merged");
    assert!(
        merged_line.contains("MISSING") && merged_line.contains("PRUNABLE"),
        "{merged_line}"
    );
    assert!(!merged_line.contains("UNMERGED"), "{merged_line}");

    let out = run_cleanup(&fixture, &fixture.wt_invoking, &["--confirm"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(0), "{stderr}");

    let stdout = String::from_utf8_lossy(&out.stdout);
    let (git_ref, sha) = reported_tip(&stdout, "wt-detached");
    assert!(git_ref.starts_with("refs/cleanup-backups/"), "{git_ref}");
    assert!(git_ref.contains("/detached/"), "{git_ref}");
    assert_eq!(sha, detached_sha);
    assert!(
        stdout.contains("Unmerged tips preserved under: refs/cleanup-backups/"),
        "{stdout}"
    );

    assert!(!wt_detached_gitdir.exists());
    assert!(!wt_merged_gitdir.exists());
    let registered = list_worktree_paths(&fixture.temp, &fixture.primary);
    assert!(!registered.contains(&wt_detached_canon), "{registered:?}");
    assert!(!registered.contains(&wt_merged_canon), "{registered:?}");

    let restored = restore_detached(&fixture, "restored-missing-detached", &sha);
    assert_eq!(
        fs::read_to_string(restored.join("detach.txt")).unwrap(),
        "d\n"
    );
    let via_ref =
        String::from_utf8(git_in(&fixture.temp, &fixture.primary, &["rev-parse", &git_ref]).stdout)
            .unwrap();
    assert_eq!(via_ref.trim(), sha);
}

#[test]
fn missing_detached_worktree_is_kept_when_its_tip_cannot_be_pinned() {
    let fixture = setup_repo_fixture();
    let detached_sha = head_rev(&fixture.temp, &fixture.wt_detached);
    let wt_detached_canon = fixture.wt_detached.canonicalize().unwrap();
    let wt_detached_gitdir = worktree_git_dir(&fixture.temp, &fixture.wt_detached);
    let wt_merged_canon = fixture.wt_merged.canonicalize().unwrap();
    let wt_merged_gitdir = worktree_git_dir(&fixture.temp, &fixture.wt_merged);

    fs::remove_dir_all(&fixture.wt_detached).unwrap();
    fs::remove_dir_all(&fixture.wt_merged).unwrap();

    // Block creation of refs/cleanup-backups/* so the unmerged tip cannot be pinned.
    let common = String::from_utf8(
        git_in(
            &fixture.temp,
            &fixture.primary,
            &["rev-parse", "--git-common-dir"],
        )
        .stdout,
    )
    .unwrap();
    let refs_dir = fixture.primary.join(common.trim()).join("refs");
    fs::write(refs_dir.join("cleanup-backups"), "not a directory\n").unwrap();

    let out = run_cleanup(&fixture, &fixture.wt_invoking, &["--confirm"]);
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("failed to pin unmerged tip"), "{stderr}");
    assert!(stderr.contains("wt-detached"), "{stderr}");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(!stdout.contains("Preserved unmerged tip"), "{stdout}");

    assert!(
        wt_detached_gitdir.is_dir(),
        "missing detached worktree gitdir was pruned despite pin failure: {stderr}"
    );
    let resolved = git_in(
        &fixture.temp,
        &fixture.primary,
        &[
            "--git-dir",
            wt_detached_gitdir.to_str().unwrap(),
            "rev-parse",
            "--verify",
            "HEAD^{commit}",
        ],
    );
    assert_eq!(
        String::from_utf8(resolved.stdout).unwrap().trim(),
        detached_sha
    );

    assert!(
        !wt_merged_gitdir.exists(),
        "clean missing worktree was not pruned: {stderr}"
    );
    let registered = list_worktree_paths(&fixture.temp, &fixture.primary);
    assert!(registered.contains(&wt_detached_canon), "{registered:?}");
    assert!(!registered.contains(&wt_merged_canon), "{registered:?}");
}

#[test]
fn worktree_with_missing_git_file_keeps_detached_tip_and_submodule_gitdir() {
    const FILE_OK: &str = "protocol.file.allow=always";
    let fixture = setup_repo_fixture();
    let source = submodule_source(&fixture, "sub-source");

    // Put namespaced submodule `ns/one` on `agent-main` so worktrees on it are merged.
    git_in(
        &fixture.temp,
        &fixture.wt_agent,
        &[
            "-c",
            FILE_OK,
            "submodule",
            "add",
            "-q",
            source.to_str().unwrap(),
            "ns/one",
        ],
    );
    git_in(
        &fixture.temp,
        &fixture.wt_agent,
        &[
            "-c",
            FILE_OK,
            "submodule",
            "update",
            "-q",
            "--init",
            "--recursive",
        ],
    );
    git_in(
        &fixture.temp,
        &fixture.wt_agent,
        &["commit", "-q", "-m", "add namespaced submodule"],
    );

    // 1. Detached unmerged worktree whose directory remains while its `.git` file is gone.
    let detached_sha = head_rev(&fixture.temp, &fixture.wt_detached);
    let wt_detached_canon = fixture.wt_detached.canonicalize().unwrap();
    let wt_detached_gitdir = worktree_git_dir(&fixture.temp, &fixture.wt_detached);
    fs::remove_file(fixture.wt_detached.join(".git")).unwrap();

    // 2. Worktree whose directory remains without `.git` and whose
    // `.git/worktrees/<name>/modules/ns/one` holds unpushed submodule commits.
    let wt_sub = &fixture.wt_merged;
    let wt_sub_canon = wt_sub.canonicalize().unwrap();
    git_in(
        &fixture.temp,
        wt_sub,
        &["merge", "-q", "--ff-only", "refs/heads/agent-main"],
    );
    git_in(
        &fixture.temp,
        wt_sub,
        &[
            "-c",
            FILE_OK,
            "submodule",
            "update",
            "-q",
            "--init",
            "--recursive",
        ],
    );
    let sub_sha = commit_unpushed_on_branch(&fixture.temp, &wt_sub.join("ns/one"), "local-wip");
    let wt_sub_gitdir = worktree_git_dir(&fixture.temp, wt_sub);
    fs::remove_file(wt_sub.join(".git")).unwrap();

    // 3. Control: a clean truly-missing worktree is still pruned, and a healthy worktree is
    // still removed.
    let wt_missing_clean = fixture.temp.elsewhere("wt-missing-clean");
    git_in(
        &fixture.temp,
        &fixture.primary,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "missing-clean",
            wt_missing_clean.to_str().unwrap(),
            "refs/heads/agent-main",
        ],
    );
    let wt_missing_clean_gitdir = worktree_git_dir(&fixture.temp, &wt_missing_clean);
    fs::remove_dir_all(&wt_missing_clean).unwrap();

    let porcelain = String::from_utf8(
        git_in(
            &fixture.temp,
            &fixture.primary,
            &["worktree", "list", "--porcelain"],
        )
        .stdout,
    )
    .unwrap();
    assert!(
        porcelain.contains("prunable"),
        "expected missing-.git worktrees to be prunable:\n{porcelain}"
    );

    // Dry run inspects each damaged worktree from its own admin git directory.
    let plan = dry_run_plan(&fixture);
    let detached_line = listed(&plan, "wt-detached");
    assert!(
        detached_line.contains("UNREADABLE") && detached_line.contains("UNMERGED"),
        "{detached_line}"
    );
    assert!(
        !detached_line.contains("MISSING") && !detached_line.contains("[clean]"),
        "{detached_line}"
    );

    let sub_line = listed(&plan, "wt-merged");
    assert!(
        sub_line.contains("UNREADABLE") && sub_line.contains("SUBMODULE"),
        "{sub_line}"
    );
    assert!(
        !sub_line.contains("MISSING") && !sub_line.contains("UNMERGED"),
        "{sub_line}"
    );

    let out = run_cleanup(&fixture, &fixture.wt_invoking, &["--confirm"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{stderr}");

    // Detached worktree keeps its admin gitdir and tip (surviving aggressive gc).
    assert!(
        fixture.wt_detached.is_dir(),
        "wt-detached directory was removed: {stderr}"
    );
    assert!(
        wt_detached_gitdir.is_dir(),
        "wt-detached admin gitdir was pruned: {stderr}"
    );
    assert!(stderr.contains("wt-detached"), "{stderr}");
    let resolved_detached = git_in(
        &fixture.temp,
        &fixture.primary,
        &[
            "--git-dir",
            wt_detached_gitdir.to_str().unwrap(),
            "rev-parse",
            "--verify",
            "HEAD^{commit}",
        ],
    );
    assert_eq!(
        String::from_utf8(resolved_detached.stdout).unwrap().trim(),
        detached_sha
    );
    expire_unreachable(&fixture);
    let obj_type = git_in(
        &fixture.temp,
        &fixture.primary,
        &["cat-file", "-t", &detached_sha],
    );
    assert_eq!(String::from_utf8(obj_type.stdout).unwrap().trim(), "commit");
    let fsck = git_in(
        &fixture.temp,
        &fixture.primary,
        &["fsck", "--no-reflogs", "--unreachable"],
    );
    let fsck_out = String::from_utf8_lossy(&fsck.stdout);
    assert!(
        !fsck_out.contains(&detached_sha),
        "detached tip became unreachable:\n{fsck_out}"
    );

    // Submodule worktree keeps its admin gitdir and names the submodule on stderr.
    let sub_said = format!("submodule: {}/ns/one", wt_sub_canon.display());
    assert!(
        stderr.lines().any(|line| line.ends_with(&sub_said)),
        "{stderr}"
    );
    assert!(
        wt_sub_gitdir.is_dir(),
        "wt-merged admin gitdir with unpushed submodule commits was pruned: {stderr}"
    );
    let mod_gitdir = wt_sub_gitdir.join("modules/ns/one");
    let resolved_sub = git_in(
        &fixture.temp,
        &fixture.primary,
        &[
            "-c",
            "core.bare=false",
            "--git-dir",
            mod_gitdir.to_str().unwrap(),
            "--work-tree",
            mod_gitdir.to_str().unwrap(),
            "rev-parse",
            "--verify",
            "refs/heads/local-wip^{commit}",
        ],
    );
    assert_eq!(
        String::from_utf8(resolved_sub.stdout).unwrap().trim(),
        sub_sha
    );

    // Both damaged worktrees stay registered; healthy and clean-missing controls were cleaned.
    let registered = list_worktree_paths(&fixture.temp, &fixture.primary);
    assert!(registered.contains(&wt_detached_canon), "{registered:?}");
    assert!(registered.contains(&wt_sub_canon), "{registered:?}");
    assert!(!wt_missing_clean_gitdir.exists(), "{stderr}");
    assert!(!fixture.wt_dirty.exists(), "{stderr}");
}

#[test]
fn dry_run_reports_missing_git_file_worktree_from_own_git_dir_not_enclosing_repo() {
    let fixture = setup_repo_fixture();

    // 1. Detached unmerged worktree nested inside the clean, merged primary repository.
    // Ignore it in primary so primary itself stays clean.
    ignore(&fixture, "nested-detached/\n");
    let nested_detached = fixture.primary.join("nested-detached");
    git_in(
        &fixture.temp,
        &fixture.primary,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            nested_detached.to_str().unwrap(),
            "refs/heads/agent-main",
        ],
    );
    commit_file(
        &fixture.temp,
        &nested_detached,
        "only-here.txt",
        "nested detached\n",
        "nested detached commit",
    );
    let nested_detached_gitdir = worktree_git_dir(&fixture.temp, &nested_detached);
    fs::remove_file(nested_detached.join(".git")).unwrap();

    // 2. Merged worktree nested inside a separate enclosing repo that is dirty, has ignored
    // files, and has a HEAD commit unrelated to (unmerged with) primary's branches.
    let enclosing = fixture.temp.elsewhere("enclosing");
    fs::create_dir_all(&enclosing).unwrap();
    git_in(&fixture.temp, &enclosing, &["init", "-q", "-b", "main"]);
    commit_file(
        &fixture.temp,
        &enclosing,
        "enc.txt",
        "v1\n",
        "enclosing commit",
    );
    fs::write(enclosing.join(".git/info/exclude"), "*.local\n").unwrap();
    fs::write(enclosing.join("enc.txt"), "dirty enclosing\n").unwrap();
    fs::write(enclosing.join("secret.local"), "ignored in enclosing\n").unwrap();

    let nested_merged = enclosing.join("nested-merged");
    git_in(
        &fixture.temp,
        &fixture.primary,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "nested-merged-branch",
            nested_merged.to_str().unwrap(),
            "refs/heads/agent-main",
        ],
    );
    let nested_merged_gitdir = worktree_git_dir(&fixture.temp, &nested_merged);
    fs::remove_file(nested_merged.join(".git")).unwrap();

    // Confirm `git -C` really falls through to the enclosing repositories without the fix.
    let fell_through = String::from_utf8(
        git_in(
            &fixture.temp,
            &nested_detached,
            &["rev-parse", "--show-toplevel"],
        )
        .stdout,
    )
    .unwrap();
    assert_eq!(
        PathBuf::from(fell_through.trim()).canonicalize().unwrap(),
        fixture.primary.canonicalize().unwrap()
    );

    // Dry run must read each worktree's own admin gitdir, never the enclosing repo.
    let plan = dry_run_plan(&fixture);
    let detached_line = listed(&plan, "nested-detached");
    assert!(
        detached_line.contains("UNREADABLE") && detached_line.contains("UNMERGED"),
        "expected own UNMERGED state, not primary's clean/merged state: {detached_line}"
    );
    assert!(
        !detached_line.contains("DIRTY")
            && !detached_line.contains("IGNORED")
            && !detached_line.contains("[clean]"),
        "{detached_line}"
    );

    let merged_line = listed(&plan, "nested-merged");
    assert!(merged_line.contains("[UNREADABLE]"), "{merged_line}");
    assert!(
        !merged_line.contains("DIRTY")
            && !merged_line.contains("IGNORED")
            && !merged_line.contains("UNMERGED"),
        "enclosing repo state leaked into dry run: {merged_line}"
    );

    // Confirm keeps both admin gitdirs intact as well.
    let out = run_cleanup(&fixture, &fixture.wt_invoking, &["--confirm"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{stderr}");
    assert!(nested_detached_gitdir.is_dir(), "{stderr}");
    assert!(nested_merged_gitdir.is_dir(), "{stderr}");
}

#[test]
fn nested_worktree_with_missing_git_file_keeps_outer_and_inner_on_confirm() {
    let fixture = setup_repo_fixture();

    // 1. Exact reproduction: detached worktree whose `.git` file is gone, nested
    // untracked inside a selected detached worktree.
    let outer = fixture.temp.elsewhere("wt-outer");
    git_in(
        &fixture.temp,
        &fixture.primary,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            outer.to_str().unwrap(),
            "refs/heads/agent-main",
        ],
    );
    let inner = outer.join("inner");
    git_in(
        &fixture.temp,
        &fixture.primary,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            inner.to_str().unwrap(),
            "refs/heads/agent-main",
        ],
    );
    let inner_file = inner.join("unsaved.txt");
    fs::write(&inner_file, "keep inner\n").unwrap();
    let inner_canon = inner.canonicalize().unwrap();
    let outer_canon = outer.canonicalize().unwrap();
    let inner_gitdir = worktree_git_dir(&fixture.temp, &inner);
    fs::remove_file(inner.join(".git")).unwrap();

    // 2. Damaged worktree nested inside a selected worktree that gitignores it
    // (so `git status` in the outer worktree does not show it).
    ignore(&fixture, "ignored-inner/\n");
    let outer_ignored = fixture.temp.elsewhere("wt-outer-ignored");
    git_in(
        &fixture.temp,
        &fixture.primary,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            outer_ignored.to_str().unwrap(),
            "refs/heads/agent-main",
        ],
    );
    let inner_ignored = outer_ignored.join("ignored-inner");
    git_in(
        &fixture.temp,
        &fixture.primary,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            inner_ignored.to_str().unwrap(),
            "refs/heads/agent-main",
        ],
    );
    let inner_ignored_file = inner_ignored.join("unsaved-ignored.txt");
    fs::write(&inner_ignored_file, "keep ignored inner\n").unwrap();
    let inner_ignored_canon = inner_ignored.canonicalize().unwrap();
    let outer_ignored_canon = outer_ignored.canonicalize().unwrap();
    let inner_ignored_gitdir = worktree_git_dir(&fixture.temp, &inner_ignored);
    fs::remove_file(inner_ignored.join(".git")).unwrap();

    // 3. Control: a clean selected worktree whose path is a string prefix of a
    // sibling outer directory containing a damaged worktree must still be removed.
    let prefix_control = fixture.temp.elsewhere("wt-outer-pre");
    let prefix_holder = fixture.temp.elsewhere("wt-outer-pre-holder");
    git_in(
        &fixture.temp,
        &fixture.primary,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            prefix_control.to_str().unwrap(),
            "refs/heads/agent-main",
        ],
    );
    git_in(
        &fixture.temp,
        &fixture.primary,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            prefix_holder.to_str().unwrap(),
            "refs/heads/agent-main",
        ],
    );
    let prefix_inner = prefix_holder.join("inner");
    git_in(
        &fixture.temp,
        &fixture.primary,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            prefix_inner.to_str().unwrap(),
            "refs/heads/agent-main",
        ],
    );
    fs::write(prefix_inner.join("unsaved.txt"), "keep holder inner\n").unwrap();
    fs::remove_file(prefix_inner.join(".git")).unwrap();

    // The dry run marks each outer worktree that `--confirm` then keeps.
    let dry = run_cleanup(&fixture, &fixture.wt_invoking, &[]);
    let plan = String::from_utf8_lossy(&dry.stdout);
    for (path, marks) in [
        (&outer_canon, "DIRTY, CONTAINS_DAMAGED"),
        (&outer_ignored_canon, "IGNORED, CONTAINS_DAMAGED"),
        (&prefix_control.canonicalize().unwrap(), "clean"),
    ] {
        let line = format!("  {}  branch=detached  [{marks}]\n", path.display());
        assert!(plan.contains(&line), "missing {line:?} in:\n{plan}");
    }

    let out = run_cleanup(&fixture, &fixture.wt_invoking, &["--confirm"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{stderr}");

    // Both inner directories, their files, and their admin gitdirs survive.
    assert!(
        inner.is_dir(),
        "nested damaged worktree directory was deleted: {stderr}"
    );
    assert_eq!(fs::read_to_string(&inner_file).unwrap(), "keep inner\n");
    assert!(inner_gitdir.is_dir(), "{stderr}");
    assert!(outer.is_dir(), "outer worktree was deleted: {stderr}");
    assert!(
        stderr.contains(&format!("keeping: {}", outer_canon.display())),
        "outer worktree was not reported as kept:\n{stderr}"
    );
    assert!(
        stderr.contains(&format!("keeping: {}", inner_canon.display())),
        "inner worktree was not reported as kept:\n{stderr}"
    );

    assert!(
        inner_ignored.is_dir(),
        "gitignored nested damaged worktree directory was deleted: {stderr}"
    );
    assert_eq!(
        fs::read_to_string(&inner_ignored_file).unwrap(),
        "keep ignored inner\n"
    );
    assert!(inner_ignored_gitdir.is_dir(), "{stderr}");
    assert!(
        outer_ignored.is_dir(),
        "outer worktree ignoring damaged inner was deleted: {stderr}"
    );
    assert!(
        stderr.contains(&format!("keeping: {}", outer_ignored_canon.display())),
        "ignored outer worktree was not reported as kept:\n{stderr}"
    );
    assert!(
        stderr.contains(&format!("keeping: {}", inner_ignored_canon.display())),
        "ignored inner worktree was not reported as kept:\n{stderr}"
    );

    // Every kept worktree stays registered, while the sibling-prefix control
    // and unrelated healthy worktree are removed.
    let registered = list_worktree_paths(&fixture.temp, &fixture.primary);
    for kept in [
        &outer_canon,
        &inner_canon,
        &outer_ignored_canon,
        &inner_ignored_canon,
    ] {
        assert!(registered.contains(kept), "{registered:?}");
    }
    assert!(
        prefix_inner.is_dir() && prefix_holder.is_dir(),
        "prefix holder or its inner worktree was deleted: {stderr}"
    );
    assert!(
        !prefix_control.exists(),
        "sibling-prefix control worktree was wrongly kept: {stderr}"
    );
    assert!(!fixture.wt_merged.exists(), "{stderr}");
}

#[test]
fn confirm_keeps_a_worktree_containing_the_invoking_checkout() {
    let fixture = setup_repo_fixture();
    // The invoking checkout lies in an ignored directory of a selected worktree.
    ignore(&fixture, "ig/\n");
    let outer = fixture.temp.elsewhere("wt-outer");
    git_in(
        &fixture.temp,
        &fixture.primary,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            outer.to_str().unwrap(),
            "refs/heads/agent-main",
        ],
    );
    let invoking = outer.join("ig/invoking");
    git_in(
        &fixture.temp,
        &fixture.primary,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "nested-invoking",
            invoking.to_str().unwrap(),
            "refs/heads/agent-main",
        ],
    );
    fs::write(invoking.join("keep.txt"), "keep invoking\n").unwrap();
    let outer_canon = outer.canonicalize().unwrap();
    let invoking_canon = invoking.canonicalize().unwrap();
    let invoking_gitdir = worktree_git_dir(&fixture.temp, &invoking);

    let dry = run_cleanup(&fixture, &invoking, &[]);
    let plan = String::from_utf8_lossy(&dry.stdout);
    let outer_line = plan
        .lines()
        .find(|line| line.starts_with(&format!("  {}  ", outer_canon.display())))
        .unwrap_or_else(|| panic!("outer worktree is not listed:\n{plan}"));
    assert!(outer_line.contains("CONTAINS_INVOKING"), "{outer_line}");
    assert!(!outer_line.contains("[clean]"), "{outer_line}");

    let out = run_cleanup(&fixture, &invoking, &["--confirm"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{stderr}");
    assert!(outer.is_dir(), "outer worktree was deleted: {stderr}");
    assert!(
        stderr.contains(&format!("keeping: {}", outer_canon.display())),
        "outer worktree was not reported as kept:\n{stderr}"
    );
    assert!(
        invoking_gitdir.is_dir(),
        "invoking admin gitdir was pruned: {stderr}"
    );
    assert_eq!(
        fs::read_to_string(invoking.join("keep.txt")).unwrap(),
        "keep invoking\n"
    );
    let registered = list_worktree_paths(&fixture.temp, &fixture.primary);
    assert!(registered.contains(&outer_canon), "{registered:?}");
    assert!(registered.contains(&invoking_canon), "{registered:?}");
    // Control: an unrelated selected worktree is still removed.
    assert!(!fixture.wt_merged.exists(), "{stderr}");
}

#[test]
fn confirm_keeps_a_worktree_containing_an_agent_main_checkout() {
    let fixture = setup_repo_fixture();
    ignore(&fixture, "ig/\n");
    // A branch can be checked out in one worktree only, so the fixture's
    // agent-main checkout is removed and recreated under the ignored directory.
    git_in(
        &fixture.temp,
        &fixture.primary,
        &["worktree", "remove", fixture.wt_agent.to_str().unwrap()],
    );
    let outer = fixture.temp.elsewhere("wt-outer");
    git_in(
        &fixture.temp,
        &fixture.primary,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            outer.to_str().unwrap(),
            "refs/heads/agent-main",
        ],
    );
    let protected = outer.join("ig/protected");
    git_in(
        &fixture.temp,
        &fixture.primary,
        &[
            "worktree",
            "add",
            "-q",
            protected.to_str().unwrap(),
            "agent-main",
        ],
    );
    // Full ref: `--short` would print `heads/agent-main`, since the fixture tags agent-main too.
    let head = git_in(&fixture.temp, &protected, &["symbolic-ref", "HEAD"]);
    assert_eq!(
        String::from_utf8(head.stdout).unwrap().trim(),
        "refs/heads/agent-main"
    );
    fs::write(protected.join("keep.txt"), "keep protected\n").unwrap();
    let outer_canon = outer.canonicalize().unwrap();
    let protected_canon = protected.canonicalize().unwrap();
    let protected_gitdir = worktree_git_dir(&fixture.temp, &protected);

    let dry = run_cleanup(&fixture, &fixture.wt_invoking, &[]);
    let plan = String::from_utf8_lossy(&dry.stdout);
    let outer_line = plan
        .lines()
        .find(|line| line.starts_with(&format!("  {}  ", outer_canon.display())))
        .unwrap_or_else(|| panic!("outer worktree is not listed:\n{plan}"));
    assert!(outer_line.contains("CONTAINS_PROTECTED"), "{outer_line}");
    assert!(!outer_line.contains("[clean]"), "{outer_line}");

    let out = run_cleanup(&fixture, &fixture.wt_invoking, &["--confirm"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{stderr}");
    assert!(outer.is_dir(), "outer worktree was deleted: {stderr}");
    assert!(
        stderr.contains(&format!("keeping: {}", outer_canon.display())),
        "outer worktree was not reported as kept:\n{stderr}"
    );
    assert!(
        protected_gitdir.is_dir(),
        "agent-main admin gitdir was pruned: {stderr}"
    );
    assert_eq!(
        fs::read_to_string(protected.join("keep.txt")).unwrap(),
        "keep protected\n"
    );
    let registered = list_worktree_paths(&fixture.temp, &fixture.primary);
    assert!(registered.contains(&outer_canon), "{registered:?}");
    assert!(registered.contains(&protected_canon), "{registered:?}");
    // Control: an unrelated selected worktree is still removed.
    assert!(!fixture.wt_merged.exists(), "{stderr}");
}

#[test]
fn confirm_keeps_worktrees_with_skip_worktree_or_assume_unchanged_edits() {
    let fixture = setup_repo_fixture();
    let wt_skip = &fixture.wt_merged;
    let wt_assume = &fixture.wt_detached;

    // 1. Tracked file marked skip-worktree and edited.
    git_in(
        &fixture.temp,
        wt_skip,
        &["update-index", "--skip-worktree", "README.md"],
    );
    fs::write(wt_skip.join("README.md"), "hidden skip-worktree edit\n").unwrap();
    assert!(
        git_in(&fixture.temp, wt_skip, &["status", "--porcelain"])
            .stdout
            .is_empty(),
        "skip-worktree edit must be hidden from git status"
    );

    // 2. Tracked file marked assume-unchanged and edited.
    git_in(
        &fixture.temp,
        wt_assume,
        &["update-index", "--assume-unchanged", "detach.txt"],
    );
    fs::write(wt_assume.join("detach.txt"), "hidden assume edit\n").unwrap();
    assert!(
        git_in(&fixture.temp, wt_assume, &["status", "--porcelain"])
            .stdout
            .is_empty(),
        "assume-unchanged edit must be hidden from git status"
    );

    // 3. Absent file that is only assume-unchanged is a hidden deletion.
    let wt_deleted = fixture.temp.elsewhere("wt-assume-deleted");
    git_in(
        &fixture.temp,
        &fixture.primary,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            wt_deleted.to_str().unwrap(),
            "refs/heads/agent-main",
        ],
    );
    git_in(
        &fixture.temp,
        &wt_deleted,
        &["update-index", "--assume-unchanged", "README.md"],
    );
    fs::remove_file(wt_deleted.join("README.md")).unwrap();
    assert!(
        git_in(&fixture.temp, &wt_deleted, &["status", "--porcelain"])
            .stdout
            .is_empty(),
        "assume-unchanged deletion must be hidden from git status"
    );

    // 4. Control: unedited files carrying skip-worktree and assume-unchanged stay clean.
    let wt_unedited = fixture.temp.elsewhere("wt-flags-unedited");
    git_in(
        &fixture.temp,
        &fixture.primary,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            wt_unedited.to_str().unwrap(),
            "refs/heads/agent-main",
        ],
    );
    git_in(
        &fixture.temp,
        &wt_unedited,
        &["update-index", "--skip-worktree", "README.md"],
    );
    git_in(
        &fixture.temp,
        &wt_unedited,
        &["update-index", "--assume-unchanged", "agent.txt"],
    );

    // Dry run marks hidden edits (never [clean]) and leaves unedited flagged worktrees [clean].
    let plan = dry_run_plan(&fixture);
    for name in ["wt-merged", "wt-detached", "wt-assume-deleted"] {
        let line = listed(&plan, name);
        assert!(line.contains("HIDDEN_EDITS"), "{name}: {line}");
        assert!(!line.contains("[clean]"), "{name}: {line}");
    }
    let unedited_line = listed(&plan, "wt-flags-unedited");
    assert!(unedited_line.contains("[clean]"), "{unedited_line}");

    let wt_skip_canon = wt_skip.canonicalize().unwrap();
    let wt_assume_canon = wt_assume.canonicalize().unwrap();
    let wt_deleted_canon = wt_deleted.canonicalize().unwrap();

    let out = run_cleanup(&fixture, &fixture.wt_invoking, &["--confirm"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{stderr}");

    for kept in [&wt_skip_canon, &wt_assume_canon, &wt_deleted_canon] {
        assert!(kept.is_dir(), "{} was removed:\n{stderr}", kept.display());
        assert!(
            stderr.contains(&kept.display().to_string()),
            "{} not named in stderr:\n{stderr}",
            kept.display()
        );
    }
    assert_eq!(
        fs::read_to_string(wt_skip.join("README.md")).unwrap(),
        "hidden skip-worktree edit\n"
    );
    assert_eq!(
        fs::read_to_string(wt_assume.join("detach.txt")).unwrap(),
        "hidden assume edit\n"
    );
    assert!(
        !wt_unedited.exists(),
        "unedited flagged worktree was kept:\n{stderr}"
    );
}

#[test]
fn confirm_checks_hidden_mode_symlink_and_filtered_content() {
    use std::os::unix::fs::PermissionsExt as _;

    let fixture = setup_repo_fixture();
    git_in(
        &fixture.temp,
        &fixture.primary,
        &["config", "extensions.worktreeConfig", "true"],
    );

    // Prepare agent-main with a symlink, a raw-CRLF blob committed before text=auto,
    // and an eol=crlf file whose index stores LF while checkout writes CRLF.
    fs::write(fixture.wt_agent.join("crlf_raw.txt"), "raw crlf\r\n").unwrap();
    git_in(&fixture.temp, &fixture.wt_agent, &["add", "crlf_raw.txt"]);
    git_in(
        &fixture.temp,
        &fixture.wt_agent,
        &["commit", "-q", "-m", "add raw crlf before attributes"],
    );
    fs::write(
        fixture.wt_agent.join(".gitattributes"),
        "* text=auto\neol_lf.txt text eol=crlf\n",
    )
    .unwrap();
    fs::write(fixture.wt_agent.join("eol_lf.txt"), "stored lf\n").unwrap();
    std::os::unix::fs::symlink("README.md", fixture.wt_agent.join("link")).unwrap();
    git_in(
        &fixture.temp,
        &fixture.wt_agent,
        &["add", ".gitattributes", "eol_lf.txt", "link"],
    );
    git_in(
        &fixture.temp,
        &fixture.wt_agent,
        &["commit", "-q", "-m", "add attributes and symlink"],
    );

    let add_detached = |name: &str| {
        let dir = fixture.temp.elsewhere(name);
        git_in(
            &fixture.temp,
            &fixture.primary,
            &[
                "worktree",
                "add",
                "-q",
                "--detach",
                dir.to_str().unwrap(),
                "refs/heads/agent-main",
            ],
        );
        dir
    };

    // 1. Executable bit change detected when core.filemode=true.
    let wt_mode_kept = add_detached("wt-mode-kept");
    git_in(
        &fixture.temp,
        &wt_mode_kept,
        &["config", "--worktree", "core.filemode", "true"],
    );
    git_in(
        &fixture.temp,
        &wt_mode_kept,
        &["update-index", "--skip-worktree", "README.md"],
    );
    fs::set_permissions(
        wt_mode_kept.join("README.md"),
        fs::Permissions::from_mode(0o755),
    )
    .unwrap();

    // 2. Executable bit change ignored when core.filemode=false.
    let wt_mode_ignored = add_detached("wt-mode-ignored");
    git_in(
        &fixture.temp,
        &wt_mode_ignored,
        &["config", "--worktree", "core.filemode", "false"],
    );
    git_in(
        &fixture.temp,
        &wt_mode_ignored,
        &["update-index", "--skip-worktree", "README.md"],
    );
    fs::set_permissions(
        wt_mode_ignored.join("README.md"),
        fs::Permissions::from_mode(0o755),
    )
    .unwrap();

    // 3. Symlink target change detected when core.symlinks=true.
    let wt_link_kept = add_detached("wt-link-kept");
    git_in(
        &fixture.temp,
        &wt_link_kept,
        &["config", "--worktree", "core.symlinks", "true"],
    );
    git_in(
        &fixture.temp,
        &wt_link_kept,
        &["update-index", "--assume-unchanged", "link"],
    );
    fs::remove_file(wt_link_kept.join("link")).unwrap();
    std::os::unix::fs::symlink("agent.txt", wt_link_kept.join("link")).unwrap();

    // 4. Symlink replaced by regular file with same target bytes: kept under core.symlinks=true,
    // removed under core.symlinks=false.
    let wt_link_type_kept = add_detached("wt-link-type-kept");
    git_in(
        &fixture.temp,
        &wt_link_type_kept,
        &["config", "--worktree", "core.symlinks", "true"],
    );
    git_in(
        &fixture.temp,
        &wt_link_type_kept,
        &["update-index", "--skip-worktree", "link"],
    );
    fs::remove_file(wt_link_type_kept.join("link")).unwrap();
    fs::write(wt_link_type_kept.join("link"), "README.md").unwrap();

    let wt_no_symlinks = add_detached("wt-no-symlinks");
    git_in(
        &fixture.temp,
        &wt_no_symlinks,
        &["config", "--worktree", "core.symlinks", "false"],
    );
    git_in(
        &fixture.temp,
        &wt_no_symlinks,
        &["update-index", "--skip-worktree", "link"],
    );
    fs::remove_file(wt_no_symlinks.join("link")).unwrap();
    fs::write(wt_no_symlinks.join("link"), "README.md").unwrap();

    // 5. Filtered content (CRLF on disk matching LF in index) and raw content (raw CRLF in
    // index matching raw bytes on disk) are both accepted as unchanged; an actual edit is kept.
    let wt_filter_clean = add_detached("wt-filter-clean");
    assert_eq!(
        fs::read(wt_filter_clean.join("eol_lf.txt")).unwrap(),
        b"stored lf\r\n"
    );
    assert_eq!(
        fs::read(wt_filter_clean.join("crlf_raw.txt")).unwrap(),
        b"raw crlf\r\n"
    );
    git_in(
        &fixture.temp,
        &wt_filter_clean,
        &[
            "update-index",
            "--skip-worktree",
            "eol_lf.txt",
            "crlf_raw.txt",
        ],
    );

    let wt_filter_edited = add_detached("wt-filter-edited");
    git_in(
        &fixture.temp,
        &wt_filter_edited,
        &["update-index", "--skip-worktree", "eol_lf.txt"],
    );
    fs::write(wt_filter_edited.join("eol_lf.txt"), "edited text\r\n").unwrap();

    let plan = dry_run_plan(&fixture);
    for name in [
        "wt-mode-kept",
        "wt-link-kept",
        "wt-link-type-kept",
        "wt-filter-edited",
    ] {
        let line = listed(&plan, name);
        assert!(line.contains("HIDDEN_EDITS"), "{name}: {line}");
        assert!(!line.contains("[clean]"), "{name}: {line}");
    }
    for name in ["wt-mode-ignored", "wt-no-symlinks", "wt-filter-clean"] {
        let line = listed(&plan, name);
        assert!(line.contains("[clean]"), "{name}: {line}");
    }

    let out = run_cleanup(&fixture, &fixture.wt_invoking, &["--confirm"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{stderr}");

    for kept in [
        &wt_mode_kept,
        &wt_link_kept,
        &wt_link_type_kept,
        &wt_filter_edited,
    ] {
        assert!(kept.is_dir(), "{} was removed:\n{stderr}", kept.display());
    }
    for removed in [&wt_mode_ignored, &wt_no_symlinks, &wt_filter_clean] {
        assert!(
            !removed.exists(),
            "{} was wrongly kept:\n{stderr}",
            removed.display()
        );
    }
}

#[test]
fn confirm_keeps_worktree_with_hidden_edit_in_populated_submodule() {
    let fixture = setup_repo_fixture();
    let source = submodule_source(&fixture, "sub-source");
    let (wt_skip, wt_assume, wt_clean) =
        (&fixture.wt_merged, &fixture.wt_detached, &fixture.wt_dirty);

    // Clean wt_dirty so it serves as the unedited flagged-submodule control.
    git_in(&fixture.temp, wt_clean, &["reset", "--hard", "-q", "HEAD"]);
    fs::remove_file(wt_clean.join("untracked.txt")).unwrap();

    let mod_skip = add_submodule(&fixture, wt_skip, &source);
    git_in(
        &fixture.temp,
        &mod_skip,
        &["update-index", "--skip-worktree", "f"],
    );
    fs::write(mod_skip.join("f"), "hidden sub skip edit\n").unwrap();
    assert!(
        git_in(&fixture.temp, &mod_skip, &["status", "--porcelain"])
            .stdout
            .is_empty()
    );

    let mod_assume = add_submodule(&fixture, wt_assume, &source);
    git_in(
        &fixture.temp,
        &mod_assume,
        &["update-index", "--assume-unchanged", "f"],
    );
    fs::write(mod_assume.join("f"), "hidden sub assume edit\n").unwrap();
    assert!(
        git_in(&fixture.temp, &mod_assume, &["status", "--porcelain"])
            .stdout
            .is_empty()
    );

    let mod_clean = add_submodule(&fixture, wt_clean, &source);
    git_in(
        &fixture.temp,
        &mod_clean,
        &["update-index", "--skip-worktree", "f"],
    );

    assert_submodule_work_is_kept(
        &fixture,
        &[(wt_skip, "m/f"), (wt_assume, "m/f")],
        &[wt_clean],
    );
}

#[test]
fn sparse_checkout_with_absent_skip_worktree_files_is_removed() {
    let fixture = setup_repo_fixture();
    write_below(&fixture.wt_agent, "nested/sparse.txt", "sparse content\n");
    git_in(
        &fixture.temp,
        &fixture.wt_agent,
        &["add", "nested/sparse.txt"],
    );
    git_in(
        &fixture.temp,
        &fixture.wt_agent,
        &["commit", "-q", "-m", "add nested file for sparse checkout"],
    );

    // 1. Standard cone sparse checkout: nested/sparse.txt is absent and marked S.
    let wt_sparse = fixture.temp.elsewhere("wt-sparse");
    git_in(
        &fixture.temp,
        &fixture.primary,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            wt_sparse.to_str().unwrap(),
            "refs/heads/agent-main",
        ],
    );
    git_in(
        &fixture.temp,
        &wt_sparse,
        &["sparse-checkout", "init", "--cone"],
    );
    assert!(!wt_sparse.join("nested/sparse.txt").exists());
    let ls_sparse = String::from_utf8(
        git_in(
            &fixture.temp,
            &wt_sparse,
            &["ls-files", "-v", "--stage", "nested/sparse.txt"],
        )
        .stdout,
    )
    .unwrap();
    assert!(ls_sparse.starts_with("S "), "{ls_sparse}");

    // 2. Absent file carrying both skip-worktree and assume-unchanged (tag `s`) is still sparse.
    let wt_sparse_both = fixture.temp.elsewhere("wt-sparse-both");
    git_in(
        &fixture.temp,
        &fixture.primary,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            wt_sparse_both.to_str().unwrap(),
            "refs/heads/agent-main",
        ],
    );
    git_in(
        &fixture.temp,
        &wt_sparse_both,
        &["sparse-checkout", "init", "--cone"],
    );
    git_in(
        &fixture.temp,
        &wt_sparse_both,
        &["update-index", "--assume-unchanged", "nested/sparse.txt"],
    );
    let ls_both = String::from_utf8(
        git_in(
            &fixture.temp,
            &wt_sparse_both,
            &["ls-files", "-v", "--stage", "nested/sparse.txt"],
        )
        .stdout,
    )
    .unwrap();
    assert!(ls_both.starts_with("s "), "{ls_both}");

    // 3. Sparse checkout inside a populated submodule whose skip-worktree file is absent.
    let sub_source = submodule_source(&fixture, "sub-sparse-source");
    write_below(&sub_source, "deep/file.txt", "deep\n");
    git_in(&fixture.temp, &sub_source, &["add", "deep/file.txt"]);
    git_in(
        &fixture.temp,
        &sub_source,
        &["commit", "-q", "-m", "add deep file"],
    );
    let wt_sub_sparse = fixture.temp.elsewhere("wt-sub-sparse");
    git_in(
        &fixture.temp,
        &fixture.primary,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            wt_sub_sparse.to_str().unwrap(),
            "refs/heads/agent-main",
        ],
    );
    let mod_dir = add_submodule(&fixture, &wt_sub_sparse, &sub_source);
    git_in(
        &fixture.temp,
        &mod_dir,
        &["sparse-checkout", "init", "--cone"],
    );
    assert!(!mod_dir.join("deep/file.txt").exists());

    let plan = dry_run_plan(&fixture);
    for name in ["wt-sparse", "wt-sparse-both"] {
        let line = listed(&plan, name);
        assert!(line.contains("[clean]"), "{name}: {line}");
    }
    let sub_line = listed(&plan, "wt-sub-sparse");
    assert!(
        !sub_line.contains("SUBMODULE") && !sub_line.contains("HIDDEN_EDITS"),
        "{sub_line}"
    );

    let out = run_cleanup(&fixture, &fixture.wt_invoking, &["--confirm"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(0), "{stderr}");
    assert!(!wt_sparse.exists(), "sparse checkout was kept:\n{stderr}");
    assert!(
        !wt_sparse_both.exists(),
        "sparse checkout with s tag was kept:\n{stderr}"
    );
    assert!(
        !wt_sub_sparse.exists(),
        "sparse submodule worktree was kept:\n{stderr}"
    );
}

#[test]
fn confirm_keeps_detached_and_branch_worktrees_whose_head_moved_after_pin() {
    let fixture = setup_repo_fixture();
    ignore(&fixture, "*.local\n");

    // Put an ignored file in both a detached worktree and a branch worktree so `--confirm`
    // invokes `tar` AFTER pinning `wt_base` and BEFORE the last `selection_unchanged` check.
    write_below(&fixture.wt_detached, "note.local", "ignored detached\n");
    write_below(&fixture.wt_merged, "note.local", "ignored branch\n");

    let wt_detached_canon = fixture.wt_detached.canonicalize().unwrap();
    let wt_merged_canon = fixture.wt_merged.canonicalize().unwrap();
    let detached_before = head_rev(&fixture.temp, &fixture.wt_detached);
    let merged_before = head_rev(&fixture.temp, &fixture.wt_merged);

    let inherited = fixture
        .temp
        .command("true")
        .get_envs()
        .find(|(name, _)| *name == "PATH")
        .and_then(|(_, value)| value.map(ToOwned::to_owned))
        .unwrap_or_default();
    let find_on_path = |program: &str| {
        std::env::split_paths(&inherited)
            .map(|dir| dir.join(program))
            .find(|candidate| candidate.is_file())
            .unwrap_or_else(|| panic!("{program} must be on PATH"))
    };
    let real_tar = find_on_path("tar");
    let real_git = find_on_path("git");

    let shim_dir = fixture.temp.elsewhere("tar-shim");
    fs::create_dir_all(&shim_dir).unwrap();
    let detached_marker = shim_dir.join("detached-fired");
    let merged_marker = shim_dir.join("merged-fired");
    let tar_shim = shim_dir.join("tar");
    support::write_executable(
        &tar_shim,
        format!(
            "#!/bin/sh\n\
target=\"\"\n\
prev=\"\"\n\
for arg in \"$@\"; do\n\
  if [ \"$prev\" = \"-C\" ]; then\n\
    target=\"$arg\"\n\
    break\n\
  fi\n\
  prev=\"$arg\"\n\
done\n\
if [ \"$target\" = '{det}' ] && [ ! -e '{det_mark}' ]; then\n\
  : > '{det_mark}'\n\
  printf 'committed after pin\\n' > '{det}/after-pin.txt'\n\
  '{git}' -C '{det}' add after-pin.txt >&2 || exit 99\n\
  '{git}' -C '{det}' commit -q -m 'detached commit after pin' >&2 || exit 99\n\
elif [ \"$target\" = '{mrg}' ] && [ ! -e '{mrg_mark}' ]; then\n\
  : > '{mrg_mark}'\n\
  printf 'branch committed after pin\\n' > '{mrg}/branch-after-pin.txt'\n\
  '{git}' -C '{mrg}' add branch-after-pin.txt >&2 || exit 99\n\
  '{git}' -C '{mrg}' commit -q -m 'branch commit after pin' >&2 || exit 99\n\
fi\n\
exec '{tar}' \"$@\"\n",
            det = wt_detached_canon.display(),
            det_mark = detached_marker.display(),
            mrg = wt_merged_canon.display(),
            mrg_mark = merged_marker.display(),
            git = real_git.display(),
            tar = real_tar.display(),
        ),
    );

    let mut path = shim_dir.as_os_str().to_owned();
    path.push(":");
    path.push(&inherited);

    let out = fixture
        .temp
        .command(&fixture.script)
        .arg("--confirm")
        .current_dir(&fixture.wt_invoking)
        .env("TMPDIR", &fixture.tmpdir)
        .env("PATH", &path)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "test")
        .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
        .env("GIT_COMMITTER_NAME", "test")
        .env("GIT_COMMITTER_EMAIL", "test@example.invalid")
        .output_with_deadline()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        detached_marker.exists(),
        "tar wrapper did not fire for wt-detached:\n{stderr}"
    );
    assert!(
        merged_marker.exists(),
        "tar wrapper did not fire for wt-merged:\n{stderr}"
    );
    assert_eq!(out.status.code(), Some(1), "{stderr}");

    // Both worktrees must survive, stay registered, report the HEAD move, and keep the new commits.
    for (kept, before, file, body) in [
        (
            &wt_detached_canon,
            &detached_before,
            "after-pin.txt",
            "committed after pin\n",
        ),
        (
            &wt_merged_canon,
            &merged_before,
            "branch-after-pin.txt",
            "branch committed after pin\n",
        ),
    ] {
        assert!(kept.is_dir(), "{} was removed:\n{stderr}", kept.display());
        let after = head_rev(&fixture.temp, kept);
        assert_ne!(
            &after,
            before,
            "HEAD should have advanced in {}",
            kept.display()
        );
        assert!(
            stderr.contains("changed since discovery")
                && stderr.contains(&kept.display().to_string())
                && stderr.contains(before)
                && stderr.contains(&after),
            "expected HEAD-change report for {}:\n{stderr}",
            kept.display()
        );
        assert_eq!(fs::read_to_string(kept.join(file)).unwrap(), body);
    }

    let registered = list_worktree_paths(&fixture.temp, &fixture.primary);
    assert!(registered.contains(&wt_detached_canon), "{registered:?}");
    assert!(registered.contains(&wt_merged_canon), "{registered:?}");
    assert!(
        list_branches(&fixture.temp, &fixture.primary).contains(&"merged-topic".to_string()),
        "kept branch was deleted"
    );

    // Ensure the detached commit remains reachable even after pruning unreachable objects.
    let detached_after = head_rev(&fixture.temp, &wt_detached_canon);
    expire_unreachable(&fixture);
    let obj_type = git_in(
        &fixture.temp,
        &fixture.primary,
        &["cat-file", "-t", &detached_after],
    );
    assert_eq!(String::from_utf8(obj_type.stdout).unwrap().trim(), "commit");

    // Control: an unrelated selected worktree whose HEAD did not move is still removed.
    assert!(
        !fixture.wt_dirty.exists(),
        "wt-dirty was wrongly kept:\n{stderr}"
    );
}

#[test]
fn confirm_takes_contained_worktree_before_holding_worktree_and_saves_both() {
    const TAG: &str = "Signature: 8a477f597d28d172789f06886806bc55\n";
    let fixture = setup_repo_fixture();
    ignore(&fixture, "target/\n");

    // Outer worktree (named to sort before inner in `git worktree list`) with
    // its own unmerged commit, uncommitted edits, and a CACHEDIR.TAG build dir.
    let outer = fixture.temp.elsewhere("a-outer");
    git_in(
        &fixture.temp,
        &fixture.primary,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "outer-topic",
            outer.to_str().unwrap(),
            "refs/heads/agent-main",
        ],
    );
    commit_file(
        &fixture.temp,
        &outer,
        "outer-committed.txt",
        "outer commit\n",
        "outer work",
    );
    fs::write(outer.join("outer-committed.txt"), "outer tracked edit\n").unwrap();
    fs::write(outer.join("outer-untracked.txt"), "outer untracked\n").unwrap();
    write_below(&outer, "target/CACHEDIR.TAG", TAG);
    write_below(&outer, "target/debug/out", "rebuildable\n");

    // Middle selected worktree inside outer's build-output directory, also with
    // edits and its own build-output directory.
    let mid = outer.join("target/m-mid");
    git_in(
        &fixture.temp,
        &fixture.primary,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "mid-topic",
            mid.to_str().unwrap(),
            "refs/heads/agent-main",
        ],
    );
    commit_file(
        &fixture.temp,
        &mid,
        "mid-committed.txt",
        "mid commit\n",
        "mid work",
    );
    fs::write(mid.join("mid-committed.txt"), "mid tracked edit\n").unwrap();
    fs::write(mid.join("mid-untracked.txt"), "mid untracked\n").unwrap();
    write_below(&mid, "target/CACHEDIR.TAG", TAG);

    // Deepest selected worktree inside mid's build-output directory.
    let inner = mid.join("target/z-inner");
    git_in(
        &fixture.temp,
        &fixture.primary,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "inner-topic",
            inner.to_str().unwrap(),
            "refs/heads/agent-main",
        ],
    );
    commit_file(
        &fixture.temp,
        &inner,
        "inner-committed.txt",
        "inner commit\n",
        "inner work",
    );
    fs::write(inner.join("inner-committed.txt"), "inner tracked edit\n").unwrap();
    fs::write(inner.join("inner-untracked.txt"), "inner untracked\n").unwrap();

    let outer_canon = outer.canonicalize().unwrap();
    let mid_canon = mid.canonicalize().unwrap();
    let inner_canon = inner.canonicalize().unwrap();

    // Confirm Git itself lists outer before mid before inner so the test actually
    // exercises reordering rather than passing by coincidence.
    let listed_before = list_worktree_paths(&fixture.temp, &fixture.primary);
    let outer_pos = listed_before
        .iter()
        .position(|path| path == &outer_canon)
        .expect("outer listed");
    let mid_pos = listed_before
        .iter()
        .position(|path| path == &mid_canon)
        .expect("mid listed");
    let inner_pos = listed_before
        .iter()
        .position(|path| path == &inner_canon)
        .expect("inner listed");
    assert!(
        outer_pos < mid_pos && mid_pos < inner_pos,
        "expected outer before mid before inner in git worktree list: {listed_before:?}"
    );

    // Dry run lists all three for removal without any CONTAINS_* keep mark,
    // because --confirm removes inner before mid before outer.
    let dry = run_cleanup(&fixture, &fixture.wt_invoking, &[]);
    assert_eq!(
        dry.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&dry.stderr)
    );
    let plan = String::from_utf8_lossy(&dry.stdout);
    for (path, branch) in [
        (&outer_canon, "outer-topic"),
        (&mid_canon, "mid-topic"),
        (&inner_canon, "inner-topic"),
    ] {
        let prefix = format!("  {}  branch={branch}  [", path.display());
        let line = plan
            .lines()
            .find(|line| line.starts_with(&prefix))
            .unwrap_or_else(|| panic!("missing dry-run line {prefix:?} in:\n{plan}"));
        assert!(
            !line.contains("CONTAINS_"),
            "removable nested worktree unexpectedly marked kept: {line}"
        );
    }

    let out = run_cleanup(&fixture, &fixture.wt_invoking, &["--confirm"]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(
        out.status.code(),
        Some(0),
        "stdout:\n{stdout}\nstderr:\n{stderr}"
    );

    // One run removes all three worktrees and their branches.
    assert!(!inner.exists(), "inner still exists:\n{stdout}\n{stderr}");
    assert!(!mid.exists(), "mid still exists:\n{stdout}\n{stderr}");
    assert!(!outer.exists(), "outer still exists:\n{stdout}\n{stderr}");
    assert!(
        !stdout.contains("Pruning missing worktree:"),
        "contained worktree was pruned as missing:\n{stdout}"
    );
    let branches_after = list_branches(&fixture.temp, &fixture.primary);
    for gone in ["outer-topic", "mid-topic", "inner-topic"] {
        assert!(
            !branches_after.contains(&gone.to_string()),
            "{gone} was not deleted: {branches_after:?}"
        );
    }

    // Build output dirs were named and not saved, yet every worktree's edits
    // were saved in its own patch and restore cleanly against its reported base.
    let outer_not_saved = format!("Not saving build output: {}/target", outer_canon.display());
    assert!(
        stdout.lines().any(|line| line == outer_not_saved),
        "missing build output line for outer in:\n{stdout}"
    );
    assert!(
        !stdout.contains("Saved ignored files:"),
        "build output or already-removed contained worktree should not be archived:\n{stdout}"
    );

    // Verify deepest-first removal order: inner before mid before outer.
    let inner_remove_pos = stdout
        .find(&format!("Removing worktree: {} ", inner_canon.display()))
        .unwrap_or_else(|| panic!("missing inner removal line in:\n{stdout}"));
    let mid_remove_pos = stdout
        .find(&format!("Removing worktree: {} ", mid_canon.display()))
        .unwrap_or_else(|| panic!("missing mid removal line in:\n{stdout}"));
    let outer_remove_pos = stdout
        .find(&format!("Removing worktree: {} ", outer_canon.display()))
        .unwrap_or_else(|| panic!("missing outer removal line in:\n{stdout}"));
    assert!(
        inner_remove_pos < mid_remove_pos && mid_remove_pos < outer_remove_pos,
        "expected inner removed before mid before outer:\n{stdout}"
    );

    for (hint, name, tracked_file, tracked_body, untracked_file, untracked_body) in [
        (
            "branch: inner-topic,",
            "verify-inner",
            "inner-committed.txt",
            "inner tracked edit\n",
            "inner-untracked.txt",
            "inner untracked\n",
        ),
        (
            "branch: mid-topic,",
            "verify-mid",
            "mid-committed.txt",
            "mid tracked edit\n",
            "mid-untracked.txt",
            "mid untracked\n",
        ),
        (
            "branch: outer-topic,",
            "verify-outer",
            "outer-committed.txt",
            "outer tracked edit\n",
            "outer-untracked.txt",
            "outer untracked\n",
        ),
    ] {
        let patch = reported_patch_for(&stdout, "Saved dirty worktree patch: ", hint);
        let base = reported_base(&stdout, "Saved dirty worktree patch: ", hint);
        let verify_wt = restore_detached(&fixture, name, &base);
        git_in(
            &fixture.temp,
            &verify_wt,
            &["apply", patch.to_str().unwrap()],
        );
        assert_eq!(
            fs::read_to_string(verify_wt.join(tracked_file)).unwrap(),
            tracked_body
        );
        assert_eq!(
            fs::read_to_string(verify_wt.join(untracked_file)).unwrap(),
            untracked_body
        );
    }
}

#[test]
fn confirm_keeps_and_reports_outer_worktree_when_contained_worktree_is_kept() {
    const TAG: &str = "Signature: 8a477f597d28d172789f06886806bc55\n";
    let fixture = setup_repo_fixture();
    ignore(&fixture, "target/\n");

    // 1. Outer worktree with a build-output dir containing a selected worktree
    // that is kept for hidden edits (skip-worktree).
    let outer_hidden = fixture.temp.elsewhere("a-outer-hidden");
    git_in(
        &fixture.temp,
        &fixture.primary,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "outer-hidden-branch",
            outer_hidden.to_str().unwrap(),
            "refs/heads/agent-main",
        ],
    );
    fs::write(outer_hidden.join("README.md"), "outer hidden edit\n").unwrap();
    write_below(&outer_hidden, "target/CACHEDIR.TAG", TAG);

    let inner_hidden = outer_hidden.join("target/z-inner-hidden");
    git_in(
        &fixture.temp,
        &fixture.primary,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "inner-hidden-branch",
            inner_hidden.to_str().unwrap(),
            "refs/heads/agent-main",
        ],
    );
    git_in(
        &fixture.temp,
        &inner_hidden,
        &["update-index", "--skip-worktree", "README.md"],
    );
    fs::write(inner_hidden.join("README.md"), "keep inner hidden edit\n").unwrap();

    // 2. Three-level nesting where the deepest worktree is kept for unsaved
    // submodule work: both the middle and outer worktrees must be kept and reported.
    let sub_source = submodule_source(&fixture, "nested-sub-source");
    let outer_sub = fixture.temp.elsewhere("b-outer-sub");
    git_in(
        &fixture.temp,
        &fixture.primary,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            outer_sub.to_str().unwrap(),
            "refs/heads/agent-main",
        ],
    );
    write_below(&outer_sub, "target/CACHEDIR.TAG", TAG);

    let mid_sub = outer_sub.join("target/m-mid-sub");
    git_in(
        &fixture.temp,
        &fixture.primary,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            mid_sub.to_str().unwrap(),
            "refs/heads/agent-main",
        ],
    );
    write_below(&mid_sub, "target/CACHEDIR.TAG", TAG);

    let inner_sub = mid_sub.join("target/z-inner-sub");
    git_in(
        &fixture.temp,
        &fixture.primary,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            inner_sub.to_str().unwrap(),
            "refs/heads/agent-main",
        ],
    );
    let mod_dir = add_submodule(&fixture, &inner_sub, &sub_source);
    fs::write(mod_dir.join("unsaved.txt"), "keep submodule edit\n").unwrap();

    // 3. Outer worktree containing a locked inner worktree: dry run marks the
    // inner worktree LOCKED and the outer worktree CONTAINS_KEPT, and --confirm
    // keeps both without deleting either.
    let outer_locked = fixture.temp.elsewhere("c-outer-locked");
    git_in(
        &fixture.temp,
        &fixture.primary,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "outer-locked-branch",
            outer_locked.to_str().unwrap(),
            "refs/heads/agent-main",
        ],
    );
    write_below(&outer_locked, "target/CACHEDIR.TAG", TAG);

    let inner_locked = outer_locked.join("target/z-inner-locked");
    git_in(
        &fixture.temp,
        &fixture.primary,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "inner-locked-branch",
            inner_locked.to_str().unwrap(),
            "refs/heads/agent-main",
        ],
    );
    git_in(
        &fixture.temp,
        &fixture.primary,
        &["worktree", "lock", inner_locked.to_str().unwrap()],
    );

    // 4. Control: outer worktree containing a clean removable inner worktree.
    // Dry run must not add a CONTAINS_* keep mark, and --confirm removes both.
    let outer_removable = fixture.temp.elsewhere("d-outer-removable");
    git_in(
        &fixture.temp,
        &fixture.primary,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "outer-removable-branch",
            outer_removable.to_str().unwrap(),
            "refs/heads/agent-main",
        ],
    );
    write_below(&outer_removable, "target/CACHEDIR.TAG", TAG);

    let inner_removable = outer_removable.join("target/z-inner-removable");
    git_in(
        &fixture.temp,
        &fixture.primary,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "inner-removable-branch",
            inner_removable.to_str().unwrap(),
            "refs/heads/agent-main",
        ],
    );

    let outer_hidden_canon = outer_hidden.canonicalize().unwrap();
    let inner_hidden_canon = inner_hidden.canonicalize().unwrap();
    let outer_sub_canon = outer_sub.canonicalize().unwrap();
    let mid_sub_canon = mid_sub.canonicalize().unwrap();
    let inner_sub_canon = inner_sub.canonicalize().unwrap();
    let outer_locked_canon = outer_locked.canonicalize().unwrap();
    let inner_locked_canon = inner_locked.canonicalize().unwrap();
    let outer_removable_canon = outer_removable.canonicalize().unwrap();
    let inner_removable_canon = inner_removable.canonicalize().unwrap();

    // Dry run marks every outer (and intermediate) worktree that --confirm will
    // keep for a kept worktree inside it, marks the locked inner worktree
    // LOCKED, and leaves the removable pair without a CONTAINS_* mark.
    let dry = run_cleanup(&fixture, &fixture.wt_invoking, &[]);
    assert_eq!(
        dry.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&dry.stderr)
    );
    let plan = String::from_utf8_lossy(&dry.stdout);
    let line_for = |path: &Path| {
        let prefix = format!("  {}  ", path.display());
        plan.lines()
            .find(|line| line.starts_with(&prefix))
            .unwrap_or_else(|| panic!("missing dry-run line {prefix:?} in:\n{plan}"))
    };
    for (path, expected_mark) in [
        (&outer_hidden_canon, "CONTAINS_KEPT"),
        (&inner_hidden_canon, "HIDDEN_EDITS"),
        (&outer_sub_canon, "CONTAINS_KEPT"),
        (&mid_sub_canon, "CONTAINS_KEPT"),
        (&inner_sub_canon, "SUBMODULE"),
        (&outer_locked_canon, "CONTAINS_KEPT"),
        (&inner_locked_canon, "LOCKED"),
    ] {
        let line = line_for(path);
        assert!(
            line.contains(expected_mark),
            "expected {expected_mark} on dry-run line for {}: {line}",
            path.display()
        );
        assert!(!line.contains("[clean]"), "{line}");
    }
    let outer_removable_line = line_for(&outer_removable_canon);
    assert!(
        !outer_removable_line.contains("CONTAINS_"),
        "removable outer worktree unexpectedly marked kept: {outer_removable_line}"
    );
    let inner_removable_line = line_for(&inner_removable_canon);
    assert!(
        inner_removable_line.contains("[clean]"),
        "expected clean inner removable worktree: {inner_removable_line}"
    );

    let out = run_cleanup(&fixture, &fixture.wt_invoking, &["--confirm"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{stderr}");

    // Every kept inner and outer worktree survives with its edits intact.
    for kept in [
        &outer_hidden_canon,
        &inner_hidden_canon,
        &outer_sub_canon,
        &mid_sub_canon,
        &inner_sub_canon,
        &outer_locked_canon,
        &inner_locked_canon,
    ] {
        assert!(kept.is_dir(), "{} was removed:\n{stderr}", kept.display());
    }
    assert_eq!(
        fs::read_to_string(outer_hidden.join("README.md")).unwrap(),
        "outer hidden edit\n"
    );
    assert_eq!(
        fs::read_to_string(inner_hidden.join("README.md")).unwrap(),
        "keep inner hidden edit\n"
    );
    assert_eq!(
        fs::read_to_string(mod_dir.join("unsaved.txt")).unwrap(),
        "keep submodule edit\n"
    );

    // Each outer worktree (and the locked inner one) is reported as kept.
    for kept_path in [
        &outer_hidden_canon,
        &mid_sub_canon,
        &outer_sub_canon,
        &outer_locked_canon,
        &inner_locked_canon,
    ] {
        assert!(
            stderr.contains(&format!("keeping: {}", kept_path.display())),
            "worktree {} not reported as kept:\n{stderr}",
            kept_path.display()
        );
    }

    let registered = list_worktree_paths(&fixture.temp, &fixture.primary);
    for kept in [
        &outer_hidden_canon,
        &inner_hidden_canon,
        &outer_sub_canon,
        &mid_sub_canon,
        &inner_sub_canon,
        &outer_locked_canon,
        &inner_locked_canon,
    ] {
        assert!(registered.contains(kept), "{registered:?}");
    }
    let branches_after = list_branches(&fixture.temp, &fixture.primary);
    for kept_branch in [
        "outer-hidden-branch",
        "inner-hidden-branch",
        "outer-locked-branch",
        "inner-locked-branch",
    ] {
        assert!(
            branches_after.contains(&kept_branch.to_string()),
            "{kept_branch} was deleted: {branches_after:?}"
        );
    }

    // Control: the removable nested pair and unrelated selected worktree are removed.
    assert!(
        !inner_removable.exists() && !outer_removable.exists(),
        "removable nested worktree pair was wrongly kept:\n{stderr}"
    );
    for gone_branch in ["outer-removable-branch", "inner-removable-branch"] {
        assert!(
            !branches_after.contains(&gone_branch.to_string()),
            "{gone_branch} was not deleted: {branches_after:?}"
        );
    }
    assert!(
        !fixture.wt_merged.exists(),
        "unrelated worktree was wrongly kept:\n{stderr}"
    );
}

#[test]
fn dry_run_marks_unsavable_inner_worktrees_and_contains_kept_outer_worktrees() {
    const TAG: &str = "Signature: 8a477f597d28d172789f06886806bc55\n";
    let fixture = setup_repo_fixture();
    ignore(&fixture, "target/\n*.local\n");

    let add_wt = |path: &Path, branch: &str| {
        git_in(
            &fixture.temp,
            &fixture.primary,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                branch,
                path.to_str().unwrap(),
                "refs/heads/agent-main",
            ],
        );
    };

    // 1. Contained worktree whose .ignored.tar exceeds CLEANUP_BRANCHES_IGNORED_MAX_BYTES.
    let outer_big = fixture.temp.elsewhere("a-outer-big");
    add_wt(&outer_big, "outer-big-branch");
    write_below(&outer_big, "target/CACHEDIR.TAG", TAG);
    let inner_big = outer_big.join("target/z-inner-big");
    add_wt(&inner_big, "inner-big-branch");
    fs::write(inner_big.join("big.local"), vec![b'x'; 20_000]).unwrap();

    // 2. Contained worktree with an untracked symlink to a directory.
    let outer_symlink = fixture.temp.elsewhere("b-outer-symlink");
    add_wt(&outer_symlink, "outer-symlink-branch");
    write_below(&outer_symlink, "target/CACHEDIR.TAG", TAG);
    let inner_symlink = outer_symlink.join("target/z-inner-symlink");
    add_wt(&inner_symlink, "inner-symlink-branch");
    write_below(&inner_symlink, "sub/f.txt", "in sub\n");
    std::os::unix::fs::symlink("sub", inner_symlink.join("dir_link")).unwrap();

    // 3. Contained worktree with unmerged index entries (stages 1, 2, 3).
    let outer_unmerged = fixture.temp.elsewhere("c-outer-unmerged");
    add_wt(&outer_unmerged, "outer-unmerged-branch");
    write_below(&outer_unmerged, "target/CACHEDIR.TAG", TAG);
    let inner_unmerged = outer_unmerged.join("target/z-inner-unmerged");
    add_wt(&inner_unmerged, "inner-unmerged-branch");
    let blob_base = String::from_utf8(
        git_in(
            &fixture.temp,
            &inner_unmerged,
            &["rev-parse", "HEAD:README.md"],
        )
        .stdout,
    )
    .unwrap();
    let blob_base = blob_base.trim();
    let index_info_path = fixture.temp.elsewhere("unmerged-index-info");
    fs::write(
        &index_info_path,
        format!(
            "0 0000000000000000000000000000000000000000\tREADME.md\n\
             100644 {blob_base} 1\tREADME.md\n\
             100644 {blob_base} 2\tREADME.md\n\
             100644 {blob_base} 3\tREADME.md\n"
        ),
    )
    .unwrap();
    let idx_out = fixture
        .temp
        .command("sh")
        .args([
            "-c",
            "git -C \"$1\" update-index --index-info < \"$2\"",
            "sh",
            inner_unmerged.to_str().unwrap(),
            index_info_path.to_str().unwrap(),
        ])
        .output_with_deadline()
        .expect("run git update-index");
    assert!(
        idx_out.status.success(),
        "git update-index failed: {}",
        String::from_utf8_lossy(&idx_out.stderr)
    );
    let unmerged_check = git_in(&fixture.temp, &inner_unmerged, &["ls-files", "--unmerged"]);
    assert!(
        !unmerged_check.stdout.is_empty(),
        "expected unmerged index entries in inner_unmerged"
    );

    // 4. Control: contained worktree with saveable dirty changes and a within-limit ignored file.
    let outer_saveable = fixture.temp.elsewhere("d-outer-saveable");
    add_wt(&outer_saveable, "outer-saveable-branch");
    write_below(&outer_saveable, "target/CACHEDIR.TAG", TAG);
    let inner_saveable = outer_saveable.join("target/z-inner-saveable");
    add_wt(&inner_saveable, "inner-saveable-branch");
    fs::write(inner_saveable.join("README.md"), "saveable edit\n").unwrap();
    fs::write(inner_saveable.join("note.txt"), "saveable untracked\n").unwrap();
    std::os::unix::fs::symlink("README.md", inner_saveable.join("file_link")).unwrap();
    fs::write(inner_saveable.join("small.local"), "small ignored\n").unwrap();

    // 5. Control: contained clean worktree in an unignored path inside outer.
    let outer_unignored = fixture.temp.elsewhere("e-outer-unignored");
    add_wt(&outer_unignored, "outer-unignored-branch");
    let inner_unignored = outer_unignored.join("z-inner-unignored");
    add_wt(&inner_unignored, "inner-unignored-branch");

    let outer_big_canon = outer_big.canonicalize().unwrap();
    let inner_big_canon = inner_big.canonicalize().unwrap();
    let outer_symlink_canon = outer_symlink.canonicalize().unwrap();
    let inner_symlink_canon = inner_symlink.canonicalize().unwrap();
    let outer_unmerged_canon = outer_unmerged.canonicalize().unwrap();
    let inner_unmerged_canon = inner_unmerged.canonicalize().unwrap();
    let outer_saveable_canon = outer_saveable.canonicalize().unwrap();
    let inner_saveable_canon = inner_saveable.canonicalize().unwrap();
    let outer_unignored_canon = outer_unignored.canonicalize().unwrap();
    let inner_unignored_canon = inner_unignored.canonicalize().unwrap();

    let branches_before = list_branches(&fixture.temp, &fixture.primary);
    let worktrees_before = list_worktree_paths(&fixture.temp, &fixture.primary);
    let watched_indexes: Vec<(PathBuf, Vec<u8>)> = [
        &outer_big,
        &inner_big,
        &outer_symlink,
        &inner_symlink,
        &outer_unmerged,
        &inner_unmerged,
        &outer_saveable,
        &inner_saveable,
        &outer_unignored,
        &inner_unignored,
    ]
    .iter()
    .map(|dir| {
        let idx = index_file(&fixture.temp, dir);
        let bytes = fs::read(&idx).unwrap();
        (idx, bytes)
    })
    .collect();

    let dry = fixture
        .temp
        .command(&fixture.script)
        .current_dir(&fixture.wt_invoking)
        .env("TMPDIR", &fixture.tmpdir)
        .env("CLEANUP_BRANCHES_IGNORED_MAX_BYTES", "15000")
        .output_with_deadline()
        .unwrap();
    let dry_stderr = String::from_utf8_lossy(&dry.stderr);
    assert_eq!(dry.status.code(), Some(0), "{dry_stderr}");
    assert!(
        dry_stderr.is_empty(),
        "unexpected dry-run stderr:\n{dry_stderr}"
    );

    let plan = String::from_utf8_lossy(&dry.stdout);
    let line_for = |path: &Path| {
        let prefix = format!("  {}  ", path.display());
        plan.lines()
            .find(|line| line.starts_with(&prefix))
            .unwrap_or_else(|| panic!("missing dry-run line {prefix:?} in:\n{plan}"))
    };

    for (path, expected_marks) in [
        (&inner_big_canon, &["IGNORED", "UNSAVABLE"][..]),
        (&outer_big_canon, &["CONTAINS_KEPT"][..]),
        (&inner_symlink_canon, &["DIRTY", "UNSAVABLE"][..]),
        (&outer_symlink_canon, &["CONTAINS_KEPT"][..]),
        (&inner_unmerged_canon, &["DIRTY", "UNSAVABLE"][..]),
        (&outer_unmerged_canon, &["CONTAINS_KEPT"][..]),
    ] {
        let line = line_for(path);
        for mark in expected_marks {
            assert!(
                line.contains(mark),
                "expected {mark} on dry-run line for {}: {line}",
                path.display()
            );
        }
        assert!(!line.contains("[clean]"), "{line}");
    }

    let inner_saveable_line = line_for(&inner_saveable_canon);
    assert!(
        inner_saveable_line.contains("DIRTY")
            && inner_saveable_line.contains("IGNORED")
            && !inner_saveable_line.contains("UNSAVABLE"),
        "saveable inner worktree unexpectedly marked unsavable: {inner_saveable_line}"
    );
    let outer_saveable_line = line_for(&outer_saveable_canon);
    assert!(
        !outer_saveable_line.contains("CONTAINS_") && !outer_saveable_line.contains("UNSAVABLE"),
        "removable outer worktree unexpectedly marked kept: {outer_saveable_line}"
    );

    let inner_unignored_line = line_for(&inner_unignored_canon);
    assert!(
        inner_unignored_line.contains("[clean]"),
        "expected clean inner unignored worktree: {inner_unignored_line}"
    );
    let outer_unignored_line = line_for(&outer_unignored_canon);
    assert!(
        outer_unignored_line.contains("[clean]")
            && !outer_unignored_line.contains("CONTAINS_")
            && !outer_unignored_line.contains("UNSAVABLE"),
        "removable unignored outer worktree unexpectedly marked kept: {outer_unignored_line}"
    );

    // A branch stays with its kept worktree: Git refuses to delete it.
    for (branch, marks) in [
        ("outer-big-branch", "merged, IN_KEPT_WORKTREE"),
        ("inner-big-branch", "merged, IN_KEPT_WORKTREE"),
        ("outer-symlink-branch", "merged, IN_KEPT_WORKTREE"),
        ("inner-symlink-branch", "merged, IN_KEPT_WORKTREE"),
        ("outer-unmerged-branch", "merged, IN_KEPT_WORKTREE"),
        ("inner-unmerged-branch", "merged, IN_KEPT_WORKTREE"),
        ("outer-saveable-branch", "merged"),
        ("inner-saveable-branch", "merged"),
        ("outer-unignored-branch", "merged"),
        ("inner-unignored-branch", "merged"),
    ] {
        let expected = format!("  {branch}  [{marks}]");
        assert!(
            plan.lines().any(|line| line == expected),
            "missing dry-run branch line {expected:?} in:\n{plan}"
        );
    }

    // Dry run changed nothing on disk, in Git refs, in indexes, or in TMPDIR.
    assert_eq!(
        branches_before,
        list_branches(&fixture.temp, &fixture.primary)
    );
    assert_eq!(
        worktrees_before,
        list_worktree_paths(&fixture.temp, &fixture.primary)
    );
    assert_eq!(fs::read_dir(&fixture.tmpdir).unwrap().count(), 0);
    for (idx, before) in watched_indexes {
        assert_eq!(
            fs::read(&idx).unwrap(),
            before,
            "dry run modified index {}",
            idx.display()
        );
    }

    // Confirm keeps every unsavable inner worktree and its outer worktree,
    // while backing up and removing both removable pairs.
    let confirm = fixture
        .temp
        .command(&fixture.script)
        .arg("--confirm")
        .current_dir(&fixture.wt_invoking)
        .env("TMPDIR", &fixture.tmpdir)
        .env("CLEANUP_BRANCHES_IGNORED_MAX_BYTES", "15000")
        .output_with_deadline()
        .unwrap();
    let confirm_stderr = String::from_utf8_lossy(&confirm.stderr);
    assert_eq!(confirm.status.code(), Some(1), "{confirm_stderr}");

    for kept in [
        &outer_big_canon,
        &inner_big_canon,
        &outer_symlink_canon,
        &inner_symlink_canon,
        &outer_unmerged_canon,
        &inner_unmerged_canon,
    ] {
        assert!(
            kept.is_dir(),
            "{} was removed:\n{confirm_stderr}",
            kept.display()
        );
    }
    for outer in [
        &outer_big_canon,
        &outer_symlink_canon,
        &outer_unmerged_canon,
    ] {
        assert!(
            confirm_stderr.contains(&format!("keeping: {}", outer.display())),
            "outer {} not reported as kept:\n{confirm_stderr}",
            outer.display()
        );
    }
    assert!(
        !inner_saveable.exists() && !outer_saveable.exists(),
        "saveable nested pair was wrongly kept:\n{confirm_stderr}"
    );
    assert!(
        !inner_unignored.exists() && !outer_unignored.exists(),
        "unignored removable nested pair was wrongly kept:\n{confirm_stderr}"
    );
    let branches_after = list_branches(&fixture.temp, &fixture.primary);
    for kept_branch in [
        "outer-big-branch",
        "inner-big-branch",
        "outer-symlink-branch",
        "inner-symlink-branch",
        "outer-unmerged-branch",
        "inner-unmerged-branch",
    ] {
        assert!(
            branches_after.contains(&kept_branch.to_string()),
            "{kept_branch} was deleted: {branches_after:?}"
        );
    }
    for gone_branch in [
        "outer-saveable-branch",
        "inner-saveable-branch",
        "outer-unignored-branch",
        "inner-unignored-branch",
    ] {
        assert!(
            !branches_after.contains(&gone_branch.to_string()),
            "{gone_branch} was not deleted: {branches_after:?}"
        );
    }
}

#[test]
fn dry_run_marks_outer_worktree_dirty_when_removable_inner_replaces_tracked_files() {
    let fixture = setup_repo_fixture();
    // Commit tracked directories on agent-main so every outer worktree starts
    // merged and clean; any DIRTY/clean mismatch shows directly on the dry-run line.
    write_below(&fixture.wt_agent, "v/v.txt", "outer tracked\n");
    write_below(&fixture.wt_agent, "same/README.md", "base\n");
    write_below(&fixture.wt_agent, "sparse/README.md", "sparse outer\n");
    git_in(
        &fixture.temp,
        &fixture.wt_agent,
        &["add", "v/v.txt", "same/README.md", "sparse/README.md"],
    );
    git_in(
        &fixture.temp,
        &fixture.wt_agent,
        &["commit", "-q", "-m", "track nested fixture paths"],
    );

    let add_wt = |path: &Path, branch: &str, base: &str| {
        git_in(
            &fixture.temp,
            &fixture.primary,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                branch,
                path.to_str().unwrap(),
                base,
            ],
        );
    };

    // 1. Tracked file under v/ deleted from disk and replaced by a removable
    // inner worktree at v/ (the reproduction case).
    let outer_deleted = fixture.temp.elsewhere("a-outer-deleted");
    add_wt(
        &outer_deleted,
        "outer-deleted-branch",
        "refs/heads/agent-main",
    );
    fs::remove_dir_all(outer_deleted.join("v")).unwrap();
    let inner_deleted = outer_deleted.join("v");
    add_wt(&inner_deleted, "inner-deleted-branch", "refs/heads/main");

    // 2. Tracked file under same/ whose name and content match a file inside
    // the removable inner worktree: before removal disk matches index, after
    // removal the file is deleted and --confirm saves a dirty patch.
    let outer_same_file = fixture.temp.elsewhere("b-outer-same-file");
    add_wt(
        &outer_same_file,
        "outer-same-file-branch",
        "refs/heads/agent-main",
    );
    fs::remove_dir_all(outer_same_file.join("same")).unwrap();
    let inner_same_file = outer_same_file.join("same");
    add_wt(
        &inner_same_file,
        "inner-same-file-branch",
        "refs/heads/main",
    );

    // 3. Staged deletion (`git rm -r v`) under a removable inner worktree.
    let outer_staged_rm = fixture.temp.elsewhere("c-outer-staged-rm");
    add_wt(
        &outer_staged_rm,
        "outer-staged-rm-branch",
        "refs/heads/agent-main",
    );
    git_in(&fixture.temp, &outer_staged_rm, &["rm", "-qr", "v"]);
    let inner_staged_rm = outer_staged_rm.join("v");
    add_wt(
        &inner_staged_rm,
        "inner-staged-rm-branch",
        "refs/heads/main",
    );

    // 4. Control: outer worktree whose only difference is the contained
    // removable worktree directory at an untracked path stays [clean].
    let outer_clean = fixture.temp.elsewhere("d-outer-clean");
    add_wt(&outer_clean, "outer-clean-branch", "refs/heads/agent-main");
    let inner_clean = outer_clean.join("nested");
    add_wt(&inner_clean, "inner-clean-branch", "refs/heads/main");

    // 5. Control: sparse (`skip-worktree`) tracked file under a removable
    // inner worktree whose checkout holds a file with different content stays
    // [clean] (neither DIRTY nor HIDDEN_EDITS) once the inner tree is removed.
    let outer_sparse = fixture.temp.elsewhere("e-outer-sparse");
    add_wt(
        &outer_sparse,
        "outer-sparse-branch",
        "refs/heads/agent-main",
    );
    git_in(
        &fixture.temp,
        &outer_sparse,
        &["update-index", "--skip-worktree", "sparse/README.md"],
    );
    fs::remove_dir_all(outer_sparse.join("sparse")).unwrap();
    let inner_sparse = outer_sparse.join("sparse");
    add_wt(&inner_sparse, "inner-sparse-branch", "refs/heads/main");

    let outer_deleted_canon = outer_deleted.canonicalize().unwrap();
    let inner_deleted_canon = inner_deleted.canonicalize().unwrap();
    let outer_same_file_canon = outer_same_file.canonicalize().unwrap();
    let inner_same_file_canon = inner_same_file.canonicalize().unwrap();
    let outer_staged_rm_canon = outer_staged_rm.canonicalize().unwrap();
    let inner_staged_rm_canon = inner_staged_rm.canonicalize().unwrap();
    let outer_clean_canon = outer_clean.canonicalize().unwrap();
    let inner_clean_canon = inner_clean.canonicalize().unwrap();
    let outer_sparse_canon = outer_sparse.canonicalize().unwrap();
    let inner_sparse_canon = inner_sparse.canonicalize().unwrap();

    let branches_before = list_branches(&fixture.temp, &fixture.primary);
    let worktrees_before = list_worktree_paths(&fixture.temp, &fixture.primary);
    let watched_indexes: Vec<(PathBuf, Vec<u8>)> = [
        &outer_deleted,
        &inner_deleted,
        &outer_same_file,
        &inner_same_file,
        &outer_staged_rm,
        &inner_staged_rm,
        &outer_clean,
        &inner_clean,
        &outer_sparse,
        &inner_sparse,
    ]
    .iter()
    .map(|dir| {
        let idx = index_file(&fixture.temp, dir);
        let bytes = fs::read(&idx).unwrap();
        (idx, bytes)
    })
    .collect();

    let dry = run_cleanup(&fixture, &fixture.wt_invoking, &[]);
    let dry_stderr = String::from_utf8_lossy(&dry.stderr);
    assert_eq!(dry.status.code(), Some(0), "{dry_stderr}");
    assert!(
        dry_stderr.is_empty(),
        "unexpected dry-run stderr:\n{dry_stderr}"
    );

    let plan = String::from_utf8_lossy(&dry.stdout);
    let line_for = |path: &Path| {
        let prefix = format!("  {}  ", path.display());
        plan.lines()
            .find(|line| line.starts_with(&prefix))
            .unwrap_or_else(|| panic!("missing dry-run line {prefix:?} in:\n{plan}"))
    };

    for dirty_outer in [
        &outer_deleted_canon,
        &outer_same_file_canon,
        &outer_staged_rm_canon,
    ] {
        let line = line_for(dirty_outer);
        assert!(
            line.contains("[DIRTY]"),
            "expected [DIRTY] on dry-run line for {}: {line}",
            dirty_outer.display()
        );
    }

    for clean_wt in [
        &inner_deleted_canon,
        &inner_same_file_canon,
        &inner_staged_rm_canon,
        &outer_clean_canon,
        &inner_clean_canon,
        &outer_sparse_canon,
        &inner_sparse_canon,
    ] {
        let line = line_for(clean_wt);
        assert!(
            line.contains("[clean]"),
            "expected [clean] on dry-run line for {}: {line}",
            clean_wt.display()
        );
    }

    // Dry run changed nothing on disk, in Git refs, in indexes, or in TMPDIR.
    assert_eq!(
        branches_before,
        list_branches(&fixture.temp, &fixture.primary)
    );
    assert_eq!(
        worktrees_before,
        list_worktree_paths(&fixture.temp, &fixture.primary)
    );
    assert_eq!(fs::read_dir(&fixture.tmpdir).unwrap().count(), 0);
    for (idx, before) in watched_indexes {
        assert_eq!(
            fs::read(&idx).unwrap(),
            before,
            "dry run modified index {}",
            idx.display()
        );
    }

    // --confirm removes all inner and outer worktrees, saving patches for the
    // three dirty outer worktrees and none for the clean/sparse controls.
    let confirm = run_cleanup(&fixture, &fixture.wt_invoking, &["--confirm"]);
    let confirm_stderr = String::from_utf8_lossy(&confirm.stderr);
    assert_eq!(confirm.status.code(), Some(0), "{confirm_stderr}");
    let confirm_stdout = String::from_utf8_lossy(&confirm.stdout);

    for removed in [
        &outer_deleted,
        &inner_deleted,
        &outer_same_file,
        &inner_same_file,
        &outer_staged_rm,
        &inner_staged_rm,
        &outer_clean,
        &inner_clean,
        &outer_sparse,
        &inner_sparse,
    ] {
        assert!(
            !removed.exists(),
            "{} was not removed:\n{confirm_stderr}",
            removed.display()
        );
    }

    // Applying each saved patch against its reported base reproduces the tracked deletion.
    for (prefix, hint, deleted_rel, verify_name) in [
        (
            "Saved dirty worktree patch: ",
            "a-outer-deleted",
            "v/v.txt",
            "verify-outer-deleted",
        ),
        (
            "Saved dirty worktree patch: ",
            "b-outer-same-file",
            "same/README.md",
            "verify-outer-same-file",
        ),
        (
            "Saved dirty worktree staged patch: ",
            "c-outer-staged-rm",
            "v/v.txt",
            "verify-outer-staged-rm",
        ),
    ] {
        let patch = reported_patch_for(&confirm_stdout, prefix, hint);
        let base = reported_base(&confirm_stdout, prefix, hint);
        let verify_wt = restore_detached(&fixture, verify_name, &base);
        assert!(verify_wt.join(deleted_rel).is_file());
        git_in(
            &fixture.temp,
            &verify_wt,
            &["apply", patch.to_str().unwrap()],
        );
        assert!(
            !verify_wt.join(deleted_rel).exists(),
            "patch for {hint} did not delete {deleted_rel}"
        );
    }

    for clean_hint in ["d-outer-clean", "e-outer-sparse"] {
        assert!(
            !confirm_stdout.lines().any(|line| {
                line.starts_with("Saved dirty worktree") && line.contains(clean_hint)
            }),
            "unexpected patch saved for {clean_hint} in:\n{confirm_stdout}"
        );
    }
}

/// Runs a Git command that is meant to stop part way, as a rebase does on a
/// conflict or a failing `--exec`.
fn git_stops(temp: &cw_testkit::TempRoot, dir: &Path, args: &[&str]) {
    let output = temp
        .command("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_COMMITTER_NAME", "test")
        .env("GIT_COMMITTER_EMAIL", "test@example.invalid")
        .output_with_deadline()
        .expect("run fixture git");
    assert!(!output.status.success(), "git {args:?} did not stop");
}

#[test]
fn dry_run_marks_branches_held_by_a_rebase_or_bisect_in_a_checkout_that_stays() {
    let fixture = setup_repo_fixture();
    let add_wt = |branch: &str, base: &str| {
        let path = fixture.temp.elsewhere(format!("wt-{branch}"));
        git_in(
            &fixture.temp,
            &fixture.primary,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                branch,
                path.to_str().unwrap(),
                base,
            ],
        );
        path
    };
    let bisect = |dir: &Path| {
        git_in(&fixture.temp, dir, &["bisect", "start"]);
        git_in(&fixture.temp, dir, &["checkout", "-q", "--detach"]);
    };

    // Kept for unmerged index entries: a rebase of each backend stopped on a
    // conflict. The merge backend also holds the branch `--update-refs` moves.
    let merge_wt = add_wt("merge-rebase", "refs/heads/main");
    commit_file(&fixture.temp, &merge_wt, "agent.txt", "ours\n", "conflict");
    git_in(&fixture.temp, &merge_wt, &["branch", "stacked-below"]);
    commit_file(&fixture.temp, &merge_wt, "more.txt", "more\n", "more");
    git_stops(
        &fixture.temp,
        &merge_wt,
        &[
            "rebase",
            "--merge",
            "--update-refs",
            "refs/heads/agent-main",
        ],
    );
    let apply_wt = add_wt("apply-rebase", "refs/heads/main");
    commit_file(&fixture.temp, &apply_wt, "agent.txt", "ours\n", "conflict");
    git_stops(
        &fixture.temp,
        &apply_wt,
        &["rebase", "--apply", "refs/heads/agent-main"],
    );

    // Kept for a lock.
    let kept_bisect = add_wt("kept-bisect", "refs/heads/agent-main");
    bisect(&kept_bisect);
    git_in(
        &fixture.temp,
        &fixture.primary,
        &["worktree", "lock", kept_bisect.to_str().unwrap()],
    );

    // The primary and invoking checkouts always stay.
    git_in(
        &fixture.temp,
        &fixture.primary,
        &[
            "checkout",
            "-q",
            "-b",
            "primary-bisect",
            "refs/heads/agent-main",
        ],
    );
    bisect(&fixture.primary);
    git_stops(
        &fixture.temp,
        &fixture.wt_invoking,
        &["rebase", "--exec", "false", "refs/heads/main"],
    );

    // Removed by --confirm: a clean stopped rebase and a bisect.
    let gone_rebase = add_wt("gone-rebase", "refs/heads/agent-main");
    git_stops(
        &fixture.temp,
        &gone_rebase,
        &["rebase", "--exec", "false", "refs/heads/main"],
    );
    let gone_bisect = add_wt("gone-bisect", "refs/heads/agent-main");
    bisect(&gone_bisect);

    let held = [
        ("merge-rebase", "UNMERGED, IN_KEPT_WORKTREE"),
        ("stacked-below", "UNMERGED, IN_KEPT_WORKTREE"),
        ("apply-rebase", "UNMERGED, IN_KEPT_WORKTREE"),
        ("kept-bisect", "merged, IN_KEPT_WORKTREE"),
        ("primary-bisect", "merged, IN_KEPT_WORKTREE"),
        ("invoking-branch", "merged, IN_KEPT_WORKTREE"),
    ];
    let freed = ["gone-rebase", "gone-bisect"];

    let dry = run_cleanup(&fixture, &fixture.wt_invoking, &[]);
    let dry_stderr = String::from_utf8_lossy(&dry.stderr);
    assert_eq!(dry.status.code(), Some(0), "{dry_stderr}");
    let plan = String::from_utf8_lossy(&dry.stdout);
    for (branch, marks) in held
        .into_iter()
        .chain(freed.map(|branch| (branch, "merged")))
    {
        let expected = format!("  {branch}  [{marks}]");
        assert!(
            plan.lines().any(|line| line == expected),
            "missing dry-run branch line {expected:?} in:\n{plan}"
        );
    }

    // --confirm does what the dry run said: Git refuses exactly the held ones.
    let confirm = run_cleanup(&fixture, &fixture.wt_invoking, &["--confirm"]);
    let confirm_stderr = String::from_utf8_lossy(&confirm.stderr);
    assert_eq!(confirm.status.code(), Some(1), "{confirm_stderr}");
    let branches = list_branches(&fixture.temp, &fixture.primary);
    for (branch, _) in held {
        assert!(
            branches.iter().any(|name| name == branch),
            "{branch} was deleted:\n{confirm_stderr}"
        );
    }
    for branch in freed {
        assert!(
            !branches.iter().any(|name| name == branch),
            "{branch} was kept:\n{confirm_stderr}"
        );
    }
}

/// A fixture whose `agent-main` holds the submodule `m`, which holds the submodule `m/m`.
fn setup_nested_submodule_fixture() -> RepoFixture {
    let fixture = setup_repo_fixture();
    let leaf_source = submodule_source(&fixture, "sub-leaf-source");
    let outer_source = submodule_source(&fixture, "sub-outer-source");
    write_below(&outer_source, "tracked/item.txt", "tracked in submodule\n");
    git_in(&fixture.temp, &outer_source, &["add", "tracked/item.txt"]);
    git_in(
        &fixture.temp,
        &outer_source,
        &["commit", "-q", "-m", "track directory in submodule"],
    );
    add_submodule(&fixture, &outer_source, &leaf_source);
    add_submodule(&fixture, &fixture.wt_agent, &outer_source);
    fixture
}

/// Adds a merged outer worktree on the branch `outer-<name>`, with its submodules
/// populated if asked, and returns its directory.
fn add_outer(fixture: &RepoFixture, name: &str, populated: bool) -> PathBuf {
    let branch = format!("outer-{name}");
    let outer = fixture.temp.elsewhere(&branch);
    add_worktree(fixture, &outer, &branch, "refs/heads/agent-main");
    if populated {
        git_in(
            &fixture.temp,
            &outer,
            &[
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "update",
                "-q",
                "--init",
                "--recursive",
            ],
        );
        for module in [outer.join("m"), outer.join("m/m")] {
            let exclude = git_in(
                &fixture.temp,
                &module,
                &["rev-parse", "--git-path", "info/exclude"],
            );
            let exclude = String::from_utf8(exclude.stdout).unwrap();
            write_below(&module, exclude.trim(), "ign/\n*.local\n");
        }
    }
    outer
}

/// Adds a removable worktree at `inner` on the branch `inner-<name>`.
fn add_inner(fixture: &RepoFixture, name: &str, inner: PathBuf) -> PathBuf {
    add_worktree(fixture, &inner, &format!("inner-{name}"), "refs/heads/main");
    inner
}

fn add_worktree(fixture: &RepoFixture, dir: &Path, branch: &str, base: &str) {
    let dir = dir.to_str().unwrap();
    git_in(
        &fixture.temp,
        &fixture.primary,
        &["worktree", "add", "-q", "-b", branch, dir, base],
    );
}

/// The dry run marks each of `removed` clean and each of `kept` with its marks, for the
/// worktree and its branch, and changes nothing. `--confirm` then does what the plan says.
/// Returns the plan.
fn assert_plan_holds(
    fixture: &RepoFixture,
    removed: &[&Path],
    kept: &[(&Path, &[&str])],
) -> String {
    let branch_of = |dir: &Path| {
        let out = git_in(&fixture.temp, dir, &["symbolic-ref", "--short", "HEAD"]);
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    };
    let removed: Vec<(&Path, String)> = removed.iter().map(|dir| (*dir, branch_of(dir))).collect();
    let kept: Vec<(&Path, &[&str], String)> = kept
        .iter()
        .map(|(dir, marks)| (*dir, *marks, branch_of(dir)))
        .collect();

    let branches_before = list_branches(&fixture.temp, &fixture.primary);
    let worktrees_before = list_worktree_paths(&fixture.temp, &fixture.primary);
    let indexes_before: Vec<(PathBuf, Vec<u8>)> = removed
        .iter()
        .map(|(dir, _)| *dir)
        .chain(kept.iter().map(|(dir, ..)| *dir))
        .flat_map(|dir| [dir.to_path_buf(), dir.join("m"), dir.join("m/m")])
        .filter(|dir| dir.join(".git").exists())
        .map(|dir| {
            let index = index_file(&fixture.temp, &dir);
            let bytes = fs::read(&index).unwrap();
            (index, bytes)
        })
        .collect();

    let dry = run_cleanup(fixture, &fixture.wt_invoking, &[]);
    let stderr = String::from_utf8_lossy(&dry.stderr);
    assert_eq!(dry.status.code(), Some(0), "{stderr}");
    assert!(stderr.is_empty(), "unexpected dry-run stderr:\n{stderr}");
    let plan = String::from_utf8_lossy(&dry.stdout).into_owned();

    let line_for = |dir: &Path| {
        let prefix = format!("  {}  ", dir.canonicalize().unwrap().display());
        plan.lines()
            .find(|line| line.starts_with(&prefix))
            .unwrap_or_else(|| panic!("missing dry-run line {prefix:?} in:\n{plan}"))
    };
    let assert_branch = |branch: &str, marks: &str| {
        let expected = format!("  {branch}  [{marks}]");
        assert!(
            plan.lines().any(|line| line == expected),
            "missing dry-run branch line {expected:?} in:\n{plan}"
        );
    };
    for (dir, branch) in &removed {
        let line = line_for(dir);
        assert!(line.contains("[clean]"), "{line}");
        assert_branch(branch, "merged");
    }
    for (dir, marks, branch) in &kept {
        let line = line_for(dir);
        for mark in *marks {
            assert!(line.contains(mark), "expected {mark}: {line}");
        }
        assert!(!line.contains("[clean]"), "{line}");
        assert_branch(branch, "merged, IN_KEPT_WORKTREE");
    }

    assert_eq!(
        branches_before,
        list_branches(&fixture.temp, &fixture.primary)
    );
    assert_eq!(
        worktrees_before,
        list_worktree_paths(&fixture.temp, &fixture.primary)
    );
    assert_eq!(fs::read_dir(&fixture.tmpdir).unwrap().count(), 0);
    for (index, before) in indexes_before {
        assert_eq!(
            fs::read(&index).unwrap(),
            before,
            "dry run modified index {}",
            index.display()
        );
    }

    let confirm = run_cleanup(fixture, &fixture.wt_invoking, &["--confirm"]);
    let stderr = String::from_utf8_lossy(&confirm.stderr);
    let expected_code = i32::from(!kept.is_empty());
    assert_eq!(confirm.status.code(), Some(expected_code), "{stderr}");
    let branches_after = list_branches(&fixture.temp, &fixture.primary);
    for (dir, branch) in &removed {
        assert!(!dir.exists(), "{} was kept:\n{stderr}", dir.display());
        assert!(!branches_after.contains(branch), "{branch} was kept");
    }
    for (dir, _, branch) in &kept {
        assert!(dir.is_dir(), "{} was removed:\n{stderr}", dir.display());
        assert!(branches_after.contains(branch), "{branch} was deleted");
    }
    plan
}

#[test]
fn dry_run_ignores_removable_inner_worktrees_inside_submodules() {
    let fixture = setup_nested_submodule_fixture();

    // In a populated submodule, in an ignored directory of one, in a nested submodule,
    // and in a submodule that was never populated.
    let direct = add_outer(&fixture, "direct", true);
    let direct_in = add_inner(&fixture, "direct", direct.join("m/in"));
    let ignored_dir = add_outer(&fixture, "ignored-dir", true);
    let ignored_dir_in = add_inner(&fixture, "ignored-dir", ignored_dir.join("m/ign/in"));
    let nested = add_outer(&fixture, "nested", true);
    let nested_in = add_inner(&fixture, "nested", nested.join("m/m/in"));
    let unpopulated = add_outer(&fixture, "unpopulated", false);
    let unpopulated_in = add_inner(&fixture, "unpopulated", unpopulated.join("m/in"));

    assert_plan_holds(
        &fixture,
        &[
            &direct,
            &direct_in,
            &ignored_dir,
            &ignored_dir_in,
            &nested,
            &nested_in,
            &unpopulated,
            &unpopulated_in,
        ],
        &[],
    );
}

#[test]
fn files_beside_a_removable_inner_worktree_in_a_submodule_keep_the_outer_one() {
    let fixture = setup_nested_submodule_fixture();

    let untracked = add_outer(&fixture, "untracked", true);
    let untracked_in = add_inner(&fixture, "untracked", untracked.join("m/in"));
    write_below(&untracked, "m/extra.txt", "keep me\n");
    let ignored = add_outer(&fixture, "ignored", true);
    let ignored_in = add_inner(&fixture, "ignored", ignored.join("m/ign/in"));
    write_below(&ignored, "m/ign/secret.local", "keep ignored\n");
    let stray = add_outer(&fixture, "stray", false);
    let stray_in = add_inner(&fixture, "stray", stray.join("m/in"));
    write_below(&stray, "m/stray.txt", "stray\n");

    let plan = assert_plan_holds(
        &fixture,
        &[&untracked_in, &ignored_in, &stray_in],
        &[
            (&untracked, &["DIRTY", "SUBMODULE"]),
            (&ignored, &["SUBMODULE"]),
            (&stray, &["SUBMODULE"]),
        ],
    );
    let line = listed(&plan, "/outer-ignored  ");
    assert!(!line.contains("DIRTY"), "only ignored files: {line}");
}

#[test]
fn submodule_work_or_a_locked_inner_worktree_keeps_the_outer_one() {
    let fixture = setup_nested_submodule_fixture();

    // The inner worktree stands where the submodule tracks a directory.
    let replaced = add_outer(&fixture, "replaced", true);
    fs::remove_dir_all(replaced.join("m/tracked")).unwrap();
    let replaced_in = add_inner(&fixture, "replaced", replaced.join("m/tracked"));
    let unpushed = add_outer(&fixture, "unpushed", true);
    commit_file(
        &fixture.temp,
        &unpushed.join("m"),
        "f",
        "local submodule commit\n",
        "local unpushed",
    );
    let unpushed_in = add_inner(&fixture, "unpushed", unpushed.join("m/in"));
    let locked = add_outer(&fixture, "locked", true);
    let locked_in = add_inner(&fixture, "locked", locked.join("m/in"));
    git_in(
        &fixture.temp,
        &fixture.primary,
        &["worktree", "lock", locked_in.to_str().unwrap()],
    );

    assert_plan_holds(
        &fixture,
        &[&replaced_in, &unpushed_in],
        &[
            (&replaced, &["DIRTY", "SUBMODULE"]),
            (&unpushed, &["SUBMODULE"]),
            (&locked, &["SUBMODULE", "CONTAINS_KEPT"]),
            (&locked_in, &["LOCKED"]),
        ],
    );
}

/// Asserts that `--confirm` kept `branch`, still at `tip`, because the worktree
/// `holder` (which stays) holds it: the branch was not deleted, no backup ref was
/// written for it, it counts as one failed removal, and stderr names the holder.
fn assert_branch_kept_by_holder(
    fixture: &RepoFixture,
    holder: &Path,
    branch: &str,
    tip: &str,
    stderr: &str,
) {
    let holder = holder.canonicalize().unwrap();
    assert!(
        holder.is_dir(),
        "{} was removed:\n{stderr}",
        holder.display()
    );
    let branch_tip = String::from_utf8(
        git_in(
            &fixture.temp,
            &fixture.primary,
            &["rev-parse", &format!("refs/heads/{branch}")],
        )
        .stdout,
    )
    .unwrap();
    assert_eq!(
        branch_tip.trim(),
        tip,
        "{branch} moved or was deleted:\n{stderr}"
    );
    let backups = String::from_utf8(
        git_in(
            &fixture.temp,
            &fixture.primary,
            &[
                "for-each-ref",
                "--format=%(refname)",
                "refs/cleanup-backups/",
            ],
        )
        .stdout,
    )
    .unwrap();
    assert!(
        !backups
            .lines()
            .any(|name| name.ends_with(&format!("/heads/{branch}"))),
        "a backup ref was written for {branch}:\n{backups}"
    );
    assert!(
        stderr
            .lines()
            .any(|line| line == format!("  branch: {branch}")),
        "{branch} is not counted as a failed removal:\n{stderr}"
    );
    let kept = stderr
        .lines()
        .find(|line| line.contains(&format!("keeping branch {branch}:")))
        .unwrap_or_else(|| panic!("no keeping line for {branch} in:\n{stderr}"));
    assert!(kept.contains(holder.to_str().unwrap()), "{kept}");
}

#[test]
fn confirm_keeps_the_unmerged_branch_of_a_locked_worktree_without_pinning_it() {
    let fixture = setup_repo_fixture();
    let locked = fixture.temp.elsewhere("wt-locked");
    git_in(
        &fixture.temp,
        &fixture.primary,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "locked-topic",
            locked.to_str().unwrap(),
            "refs/heads/agent-main",
        ],
    );
    commit_file(
        &fixture.temp,
        &locked,
        "locked.txt",
        "locked\n",
        "locked work",
    );
    let tip = head_rev(&fixture.temp, &locked);
    git_in(
        &fixture.temp,
        &fixture.primary,
        &["worktree", "lock", locked.to_str().unwrap()],
    );

    let out = run_cleanup(&fixture, &fixture.wt_invoking, &["--confirm"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{stderr}");

    assert_branch_kept_by_holder(&fixture, &locked, "locked-topic", &tip, &stderr);
    assert_eq!(
        fs::read_to_string(locked.join("locked.txt")).unwrap(),
        "locked\n"
    );
    // The unrelated unmerged branch of a removed worktree is still pinned and deleted.
    assert!(!list_branches(&fixture.temp, &fixture.primary).contains(&"orbit/task-1".to_string()));
}

#[test]
fn confirm_keeps_branches_held_by_a_rebase_or_bisect_in_a_worktree_that_stays_without_pinning_them()
{
    let fixture = setup_repo_fixture();

    // A rebase stopped by `--exec false` leaves its branch held and the checkout clean.
    let rebasing = fixture.temp.elsewhere("wt-rebasing");
    git_in(
        &fixture.temp,
        &fixture.primary,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "rebasing-topic",
            rebasing.to_str().unwrap(),
            "refs/heads/main",
        ],
    );
    commit_file(
        &fixture.temp,
        &rebasing,
        "rebasing.txt",
        "r\n",
        "rebasing work",
    );
    let rebasing_tip = head_rev(&fixture.temp, &rebasing);
    git_stops(
        &fixture.temp,
        &rebasing,
        &["rebase", "--exec", "false", "refs/heads/agent-main"],
    );
    git_in(
        &fixture.temp,
        &fixture.primary,
        &["worktree", "lock", rebasing.to_str().unwrap()],
    );

    // A bisect started on its branch holds that branch while the checkout is detached.
    let bisecting = fixture.temp.elsewhere("wt-bisecting");
    git_in(
        &fixture.temp,
        &fixture.primary,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "bisect-topic",
            bisecting.to_str().unwrap(),
            "refs/heads/agent-main",
        ],
    );
    commit_file(
        &fixture.temp,
        &bisecting,
        "bisect.txt",
        "b\n",
        "bisect work",
    );
    let bisect_tip = head_rev(&fixture.temp, &bisecting);
    git_in(&fixture.temp, &bisecting, &["bisect", "start"]);
    git_in(&fixture.temp, &bisecting, &["checkout", "-q", "--detach"]);
    git_in(
        &fixture.temp,
        &fixture.primary,
        &["worktree", "lock", bisecting.to_str().unwrap()],
    );

    let out = run_cleanup(&fixture, &fixture.wt_invoking, &["--confirm"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{stderr}");

    assert_branch_kept_by_holder(
        &fixture,
        &rebasing,
        "rebasing-topic",
        &rebasing_tip,
        &stderr,
    );
    assert_branch_kept_by_holder(&fixture, &bisecting, "bisect-topic", &bisect_tip, &stderr);
}

#[test]
fn dry_run_marks_every_selected_branch_when_rebase_state_is_unreadable() {
    use std::os::unix::fs::PermissionsExt as _;

    let fixture = setup_repo_fixture();
    let stuck = fixture.temp.elsewhere("wt-unreadable-state");
    git_in(
        &fixture.temp,
        &fixture.primary,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "unreadable-topic",
            stuck.to_str().unwrap(),
            "refs/heads/main",
        ],
    );
    commit_file(&fixture.temp, &stuck, "stuck.txt", "s\n", "unreadable work");
    git_stops(
        &fixture.temp,
        &stuck,
        &["rebase", "--exec", "false", "refs/heads/agent-main"],
    );
    git_in(
        &fixture.temp,
        &fixture.primary,
        &["worktree", "lock", stuck.to_str().unwrap()],
    );
    git_in(
        &fixture.temp,
        &fixture.primary,
        &["worktree", "lock", fixture.wt_merged.to_str().unwrap()],
    );
    let head_name = worktree_git_dir(&fixture.temp, &stuck).join("rebase-merge/head-name");
    let _guard = ModeGuard(vec![head_name.clone()]);
    fs::set_permissions(&head_name, fs::Permissions::from_mode(0o000)).unwrap();

    let dry = run_cleanup(&fixture, &fixture.wt_invoking, &[]);
    let stderr = String::from_utf8_lossy(&dry.stderr);
    assert_eq!(dry.status.code(), Some(0), "{stderr}");
    let plan = String::from_utf8_lossy(&dry.stdout);
    for branch in [
        "unmerged-local",
        "merged-topic",
        "unreadable-topic",
        "orbit/branch-only",
        "orbit/task-1",
    ] {
        let line = plan
            .lines()
            .find(|line| line.starts_with(&format!("  {branch}  [")))
            .unwrap_or_else(|| panic!("missing branch {branch} in:\n{plan}"));
        assert!(line.contains("IN_KEPT_WORKTREE"), "{line}\n{plan}");
    }
}

#[test]
fn dry_run_marks_every_selected_branch_when_a_staying_worktree_git_dir_cannot_be_found() {
    use std::os::unix::fs::symlink;

    let fixture = setup_repo_fixture();
    let worktrees_dir = fixture.primary.join(".git/worktrees");
    let moved_worktrees_dir = fixture.primary.join(".git/worktrees-saved");
    fs::rename(&worktrees_dir, &moved_worktrees_dir).unwrap();
    symlink(&moved_worktrees_dir, &worktrees_dir).unwrap();

    let dry = run_cleanup(&fixture, &fixture.wt_invoking, &[]);
    let stderr = String::from_utf8_lossy(&dry.stderr);
    assert_eq!(dry.status.code(), Some(0), "{stderr}");
    let plan = String::from_utf8_lossy(&dry.stdout);
    for branch in [
        "unmerged-local",
        "merged-topic",
        "orbit/branch-only",
        "orbit/task-1",
    ] {
        let line = plan
            .lines()
            .find(|line| line.starts_with(&format!("  {branch}  [")))
            .unwrap_or_else(|| panic!("missing branch {branch} in:\n{plan}"));
        assert!(line.contains("IN_KEPT_WORKTREE"), "{line}\n{plan}");
    }
}

#[test]
fn confirm_pins_and_keeps_a_branch_whose_holder_state_cannot_be_read() {
    use std::os::unix::fs::PermissionsExt as _;

    let fixture = setup_repo_fixture();
    let stuck = fixture.temp.elsewhere("wt-unreadable-state");
    git_in(
        &fixture.temp,
        &fixture.primary,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "unreadable-topic",
            stuck.to_str().unwrap(),
            "refs/heads/main",
        ],
    );
    commit_file(&fixture.temp, &stuck, "stuck.txt", "s\n", "unreadable work");
    let tip = head_rev(&fixture.temp, &stuck);
    git_stops(
        &fixture.temp,
        &stuck,
        &["rebase", "--exec", "false", "refs/heads/agent-main"],
    );
    git_in(
        &fixture.temp,
        &fixture.primary,
        &["worktree", "lock", stuck.to_str().unwrap()],
    );
    // The rebase names its branch in this file; the script cannot tell which branch it holds.
    let head_name = worktree_git_dir(&fixture.temp, &stuck).join("rebase-merge/head-name");
    let _guard = ModeGuard(vec![head_name.clone()]);
    fs::set_permissions(&head_name, fs::Permissions::from_mode(0o000)).unwrap();

    let out = run_cleanup(&fixture, &fixture.wt_invoking, &["--confirm"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(1), "{stderr}");

    assert!(stuck.is_dir(), "the locked worktree was removed:\n{stderr}");
    let branch_tip = String::from_utf8(
        git_in(
            &fixture.temp,
            &fixture.primary,
            &["rev-parse", "refs/heads/unreadable-topic"],
        )
        .stdout,
    )
    .unwrap();
    assert_eq!(branch_tip.trim(), tip, "{stderr}");
    let (pinned_ref, pinned_sha) = reported_tip(&stdout, "branch: unreadable-topic");
    assert!(
        pinned_ref.starts_with("refs/cleanup-backups/"),
        "{pinned_ref}"
    );
    assert_eq!(pinned_sha, tip);
    assert!(
        stderr
            .lines()
            .any(|line| line.contains("keeping branch unreadable-topic: cannot establish")),
        "{stderr}"
    );
    assert!(
        stderr
            .lines()
            .any(|line| line == "  branch: unreadable-topic"),
        "{stderr}"
    );
}

#[test]
fn confirm_keeps_readable_update_refs_and_later_holders_despite_unreadable_head_name() {
    use std::os::unix::fs::PermissionsExt as _;

    let fixture = setup_repo_fixture();
    // Create the unreadable worktree first so its git-dir entry is scanned before wt-late.
    let early = fixture.temp.elsewhere("wt-01-unreadable");
    git_in(
        &fixture.temp,
        &fixture.primary,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "early-head",
            early.to_str().unwrap(),
            "refs/heads/main",
        ],
    );
    commit_file(&fixture.temp, &early, "agent.txt", "ours\n", "conflict");
    git_in(&fixture.temp, &early, &["branch", "early-stacked"]);
    let stacked_tip = head_rev(&fixture.temp, &early);
    commit_file(&fixture.temp, &early, "more.txt", "more\n", "more");
    let early_head_tip = head_rev(&fixture.temp, &early);
    git_stops(
        &fixture.temp,
        &early,
        &[
            "rebase",
            "--merge",
            "--update-refs",
            "refs/heads/agent-main",
        ],
    );
    git_in(
        &fixture.temp,
        &fixture.primary,
        &["worktree", "lock", early.to_str().unwrap()],
    );

    let late = fixture.temp.elsewhere("wt-02-known-late");
    git_in(
        &fixture.temp,
        &fixture.primary,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "late-known",
            late.to_str().unwrap(),
            "refs/heads/main",
        ],
    );
    commit_file(&fixture.temp, &late, "late.txt", "l\n", "late work");
    let late_tip = head_rev(&fixture.temp, &late);
    git_stops(
        &fixture.temp,
        &late,
        &["rebase", "--exec", "false", "refs/heads/agent-main"],
    );
    git_in(
        &fixture.temp,
        &fixture.primary,
        &["worktree", "lock", late.to_str().unwrap()],
    );

    let head_name = worktree_git_dir(&fixture.temp, &early).join("rebase-merge/head-name");
    let _guard = ModeGuard(vec![head_name.clone()]);
    fs::set_permissions(&head_name, fs::Permissions::from_mode(0o000)).unwrap();

    let out = run_cleanup(&fixture, &fixture.wt_invoking, &["--confirm"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(1), "{stderr}");

    // Readable update-refs in the unreadable worktree and the later worktree's rebase
    // are both identified as holders without writing backup refs.
    assert_branch_kept_by_holder(&fixture, &early, "early-stacked", &stacked_tip, &stderr);
    assert_branch_kept_by_holder(&fixture, &late, "late-known", &late_tip, &stderr);

    // The branch whose name is in the unreadable head-name remains unknown: pinned and kept.
    let (pinned_ref, pinned_sha) = reported_tip(&stdout, "branch: early-head");
    assert!(
        pinned_ref.starts_with("refs/cleanup-backups/"),
        "{pinned_ref}"
    );
    assert_eq!(pinned_sha, early_head_tip);
    assert!(
        stderr
            .lines()
            .any(|line| line.contains("keeping branch early-head: cannot establish")),
        "{stderr}"
    );
    assert!(
        stderr.lines().any(|line| line == "  branch: early-head"),
        "{stderr}"
    );
}

#[test]
fn confirm_keeps_later_holder_when_earlier_worktree_admin_dir_is_unlocatable() {
    let fixture = setup_repo_fixture();
    let unlocatable = fixture.temp.elsewhere("wt-01-unlocatable");
    git_in(
        &fixture.temp,
        &fixture.primary,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            unlocatable.to_str().unwrap(),
            "refs/heads/agent-main",
        ],
    );
    git_in(
        &fixture.temp,
        &fixture.primary,
        &["worktree", "lock", unlocatable.to_str().unwrap()],
    );
    // Duplicate its admin gitdir pointer so find_worktree_git_dir sees two matches and fails.
    let orig_git_dir = worktree_git_dir(&fixture.temp, &unlocatable);
    let dup_git_dir = orig_git_dir.parent().unwrap().join("wt-01-unlocatable-dup");
    fs::create_dir_all(&dup_git_dir).unwrap();
    fs::copy(orig_git_dir.join("gitdir"), dup_git_dir.join("gitdir")).unwrap();

    let late = fixture.temp.elsewhere("wt-02-late-bisect");
    git_in(
        &fixture.temp,
        &fixture.primary,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "late-bisect",
            late.to_str().unwrap(),
            "refs/heads/agent-main",
        ],
    );
    commit_file(&fixture.temp, &late, "bisect.txt", "b\n", "bisect work");
    let late_tip = head_rev(&fixture.temp, &late);
    git_in(&fixture.temp, &late, &["bisect", "start"]);
    git_in(&fixture.temp, &late, &["checkout", "-q", "--detach"]);
    git_in(
        &fixture.temp,
        &fixture.primary,
        &["worktree", "lock", late.to_str().unwrap()],
    );

    let unmerged_tip = String::from_utf8(
        git_in(
            &fixture.temp,
            &fixture.primary,
            &["rev-parse", "refs/heads/unmerged-local"],
        )
        .stdout,
    )
    .unwrap();
    let unmerged_tip = unmerged_tip.trim();

    let out = run_cleanup(&fixture, &fixture.wt_invoking, &["--confirm"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(1), "{stderr}");

    // The later worktree's bisect holder is still found without pinning a backup ref.
    assert_branch_kept_by_holder(&fixture, &late, "late-bisect", &late_tip, &stderr);

    // A branch with no known holder is still pinned and kept fail-closed.
    let (pinned_ref, pinned_sha) = reported_tip(&stdout, "branch: unmerged-local");
    assert!(
        pinned_ref.starts_with("refs/cleanup-backups/"),
        "{pinned_ref}"
    );
    assert_eq!(pinned_sha, unmerged_tip);
    assert!(
        stderr
            .lines()
            .any(|line| line.contains("keeping branch unmerged-local: cannot establish")),
        "{stderr}"
    );
}

#[test]
fn confirm_preserves_byte_0x01_in_worktree_paths_during_live_rechecks() {
    let fixture = setup_repo_fixture();
    let wt_soh_remove = fixture.temp.elsewhere("wt\x01remove");
    git_in(
        &fixture.temp,
        &fixture.primary,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "soh-remove",
            wt_soh_remove.to_str().unwrap(),
            "refs/heads/agent-main",
        ],
    );
    // Keep a locked worktree whose path also contains 0x01 so branch_holder
    // reports the holder path from the live registration recheck.
    let wt_soh_kept = fixture.temp.elsewhere("wt\x01kept");
    git_in(
        &fixture.temp,
        &fixture.primary,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "soh-kept",
            wt_soh_kept.to_str().unwrap(),
            "refs/heads/agent-main",
        ],
    );
    git_in(
        &fixture.temp,
        &fixture.primary,
        &["worktree", "lock", wt_soh_kept.to_str().unwrap()],
    );
    let wt_soh_kept_canon = wt_soh_kept.canonicalize().unwrap();

    let out = run_cleanup(&fixture, &fixture.wt_invoking, &["--confirm"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{stderr}");
    assert!(
        !stderr.contains("its registration is gone"),
        "0x01 path was truncated during registration recheck:\n{stderr}"
    );
    assert!(!wt_soh_remove.exists());
    assert!(
        !list_branches(&fixture.temp, &fixture.primary).contains(&"soh-remove".to_string()),
        "branch of eligible 0x01 worktree should be deleted:\n{stderr}"
    );
    let expected_holder = format!(
        "keeping branch soh-kept: checked out in worktree {}",
        wt_soh_kept_canon.display()
    );
    assert!(
        stderr.lines().any(|line| line.contains(&expected_holder)),
        "expected untruncated 0x01 holder path `{expected_holder}` in:\n{stderr}"
    );
    assert!(wt_soh_kept.exists());
}

#[test]
fn confirm_keeps_worktrees_when_registration_recheck_fails_after_output() {
    let fixture = setup_repo_fixture();
    let inherited = fixture
        .temp
        .command("true")
        .get_envs()
        .find(|(name, _)| *name == "PATH")
        .and_then(|(_, value)| value.map(ToOwned::to_owned))
        .unwrap_or_default();
    let real_git = std::env::split_paths(&inherited)
        .map(|dir| dir.join("git"))
        .find(|candidate| candidate.is_file())
        .expect("a git on the PATH");
    let shim_dir = fixture.temp.elsewhere("recheck-fail-shim");
    fs::create_dir_all(&shim_dir).unwrap();
    let marker = shim_dir.join("after-discovery");
    let git_shim = shim_dir.join("git");
    support::write_executable(
        &git_shim,
        format!(
            "#!/bin/sh\n\
if [ \"$1\" = worktree ] && [ \"$2\" = prune ]; then\n\
  : > '{marker}'\n\
elif [ -e '{marker}' ] && [ \"$1\" = worktree ] && [ \"$2\" = list ]; then\n\
  '{real}' \"$@\"\n\
  exit 128\n\
fi\n\
exec '{real}' \"$@\"\n",
            marker = marker.display(),
            real = real_git.display(),
        ),
    );
    let mut path = shim_dir.as_os_str().to_owned();
    path.push(":");
    path.push(&inherited);

    let out = fixture
        .temp
        .command(&fixture.script)
        .arg("--confirm")
        .current_dir(&fixture.wt_invoking)
        .env("TMPDIR", &fixture.tmpdir)
        .env("PATH", &path)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "test")
        .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
        .env("GIT_COMMITTER_NAME", "test")
        .env("GIT_COMMITTER_EMAIL", "test@example.invalid")
        .output_with_deadline()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains("cannot re-read worktree registrations"),
        "{stderr}"
    );
    assert!(fixture.wt_merged.exists());
    assert!(fixture.wt_detached.exists());
    assert!(fixture.wt_dirty.exists());
}

#[test]
fn confirm_keeps_worktrees_when_registration_listing_lacks_final_record_terminator() {
    let fixture = setup_repo_fixture();
    // Git ends each `-z` record with an empty NUL-terminated field. Dropping the
    // final NUL leaves the last record open while the producer still exits 0.
    let mut listing = git_in(
        &fixture.temp,
        &fixture.primary,
        &["worktree", "list", "--porcelain", "-z"],
    )
    .stdout;
    assert!(listing.ends_with(b"\0\0"), "{listing:?}");
    listing.truncate(listing.len() - 1);
    let inherited = fixture
        .temp
        .command("true")
        .get_envs()
        .find(|(name, _)| *name == "PATH")
        .and_then(|(_, value)| value.map(ToOwned::to_owned))
        .unwrap_or_default();
    let real_git = std::env::split_paths(&inherited)
        .map(|dir| dir.join("git"))
        .find(|candidate| candidate.is_file())
        .expect("a git on the PATH");
    let shim_dir = fixture.temp.elsewhere("truncated-listing-shim");
    fs::create_dir_all(&shim_dir).unwrap();
    let marker = shim_dir.join("after-discovery");
    let listing_file = shim_dir.join("listing.bin");
    fs::write(&listing_file, &listing).unwrap();
    let git_shim = shim_dir.join("git");
    support::write_executable(
        &git_shim,
        format!(
            "#!/bin/sh\n\
if [ \"$1\" = worktree ] && [ \"$2\" = prune ]; then\n\
  : > '{marker}'\n\
elif [ -e '{marker}' ] && [ \"$1\" = worktree ] && [ \"$2\" = list ]; then\n\
  cat '{listing}'\n\
  exit 0\n\
fi\n\
exec '{real}' \"$@\"\n",
            marker = marker.display(),
            listing = listing_file.display(),
            real = real_git.display(),
        ),
    );
    let mut path = shim_dir.as_os_str().to_owned();
    path.push(":");
    path.push(&inherited);

    let out = fixture
        .temp
        .command(&fixture.script)
        .arg("--confirm")
        .current_dir(&fixture.wt_invoking)
        .env("TMPDIR", &fixture.tmpdir)
        .env("PATH", &path)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "test")
        .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
        .env("GIT_COMMITTER_NAME", "test")
        .env("GIT_COMMITTER_EMAIL", "test@example.invalid")
        .output_with_deadline()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains("cannot re-read worktree registrations"),
        "a listing whose final record lacks its terminator must be unreadable:\n{stderr}"
    );
    assert!(fixture.wt_merged.exists());
    assert!(fixture.wt_detached.exists());
    assert!(fixture.wt_dirty.exists());
}
