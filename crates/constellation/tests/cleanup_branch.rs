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
    reason = "a test sets up fixture files and runs the script in a temp root"
)]

mod support;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};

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
        .stdin(Stdio::null())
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
        .find_map(|line| line.strip_prefix("Dirty worktree patches saved in: "))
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
        .find_map(|line| line.strip_prefix("Dirty worktree patches saved in: "))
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
        .stdin(Stdio::null())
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
        .stdin(Stdio::null())
        .output_with_deadline()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(0), "{label}: {stderr}");
    assert!(!fixture.wt_dirty.exists(), "{label}: dirty worktree kept");
    assert!(!fixture.wt_merged.exists(), "{label}: merged worktree kept");

    let stdout = String::from_utf8_lossy(&out.stdout);
    let patch_dir = stdout
        .lines()
        .find_map(|line| line.strip_prefix("Dirty worktree patches saved in: "))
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
        .stdin(Stdio::null())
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

    let out = run_cleanup(&fixture, &fixture.wt_invoking, &["--confirm"]);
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
