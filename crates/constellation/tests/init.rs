//! `init` through the built binary: the home directory and the guide skill,
//! a second run whose setup steps are unchanged but which still appends
//! its audit start and outcome, the scope `--root` sets, a home
//! that cannot be written (STD-01 R5, R28, R31), and the `PATH` line that
//! `init` and `status` suggest, which POSIX `sh` keeps literal (STD-05 R28).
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
    reason = "tests inspect fixture files, set modes, and report the runner's capability"
)]

mod support;

use std::path::Path;

use support::Fixture;
use support::release::present;

/// Puts `path` back to owner-read/write if a test made it unreadable.
#[cfg(unix)]
struct RestoreMode {
    path: std::path::PathBuf,
}

#[cfg(unix)]
impl Drop for RestoreMode {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&self.path, std::fs::Permissions::from_mode(0o600));
    }
}

fn json(bytes: &[u8]) -> serde_json::Value {
    serde_json::from_slice(bytes).expect("one JSON document")
}

/// Every record of the audit log under `root`, one JSON object per line.
fn audit_records(root: &Path) -> Vec<serde_json::Value> {
    std::fs::read_to_string(root.join("audit.jsonl"))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn init_writes_the_home_and_the_guide_and_a_second_run_is_unchanged() {
    let fx = Fixture::new();
    let skills = fx.elsewhere("skills/.keep").parent().unwrap().to_path_buf();
    let skills_arg = skills.to_str().unwrap();
    let root = fx.root();
    let root_arg = root.to_str().unwrap();

    let out = fx.ok(&[
        "--root",
        root_arg,
        "init",
        "--skill-dir",
        skills_arg,
        "--json",
    ]);
    let report = json(&out.stdout);
    assert_eq!(report["dry_run"], false);
    assert!(support::text(&out.stderr).contains("export PATH="));
    for name in [
        "registry.db",
        "config.toml",
        "bin",
        "tools",
        "templates",
        "catalogs",
        "completions",
    ] {
        assert!(present(&root.join(name)), "{name} is missing");
    }
    for (rel, shell) in [
        ("completions/zsh/_constellation", "zsh"),
        ("completions/bash/constellation.bash", "bash"),
        ("completions/fish/constellation.fish", "fish"),
    ] {
        let written = std::fs::read(root.join(rel)).unwrap();
        let expected = fx.ok(&["completions", shell]).stdout;
        assert_eq!(
            written, expected,
            "{rel} differs from `constellation completions {shell}`"
        );
    }

    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../skills/constellation-guide");
    let written = root.join("skills/constellation-guide");
    for name in [
        "SKILL.md",
        "references/glossary.md",
        "references/setup.md",
        "references/recovery.md",
    ] {
        assert_eq!(
            std::fs::read(written.join(name)).unwrap(),
            std::fs::read(source.join(name)).unwrap(),
            "{name} differs from the skill's source"
        );
    }
    assert_eq!(
        std::fs::read_link(skills.join("constellation-guide")).unwrap(),
        written
    );
    let home: Vec<_> = std::fs::read_dir(fx.home()).unwrap().collect();
    assert!(home.is_empty(), "a scoped init wrote into HOME: {home:?}");

    let audit_before = audit_records(&root).len();
    let again = json(
        &fx.ok(&[
            "--root",
            root_arg,
            "init",
            "--skill-dir",
            skills_arg,
            "--json",
        ])
        .stdout,
    );
    for step in again["steps"].as_array().unwrap() {
        assert_eq!(step["result"], "unchanged", "{step}");
    }
    // The setup steps are unchanged, but a completed non-dry-run repeat
    // still appends its audit start and outcome (docs/usage.md, Audit log).
    let appended = audit_records(&root).split_off(audit_before);
    let [start, outcome] = appended.as_slice() else {
        panic!("expected a start and an outcome, got {appended:?}");
    };
    assert_eq!(start["phase"], "started", "{start}");
    assert_eq!(start["command"], "init", "{start}");
    assert_eq!(outcome["phase"], "outcome", "{outcome}");
    assert_eq!(outcome["id"], start["id"], "{outcome}");
    assert_eq!(outcome["command"], "init", "{outcome}");
    assert_eq!(outcome["status"], "success", "{outcome}");
    assert!(outcome["error_code"].is_null(), "{outcome}");

    let status = json(&fx.ok(&["--root", root_arg, "status", "--json"]).stdout);
    assert_eq!(status["home"]["state"], "ready");
}

#[test]
fn a_scoped_repeat_without_a_skill_dir_reports_the_link_as_skipped() {
    let fx = Fixture::new();
    let root = fx.root();
    let root_arg = root.to_str().unwrap();
    let init = ["--root", root_arg, "init", "--json"];

    fx.ok(&init);
    let again = json(&fx.ok(&init).stdout);

    assert_eq!(result_at(&again, &root.join("registry.db")), "unchanged");
    assert_eq!(
        result_at(&again, &root.join("skills/constellation-guide")),
        "skipped"
    );
}

#[test]
fn a_dry_run_writes_nothing() {
    let fx = Fixture::new();
    let out = fx.ok(&["init", "--dry-run", "--json"]);
    assert_eq!(json(&out.stdout)["dry_run"], true);
    assert!(!present(&fx.root()));
}

/// `init` refuses a path occupied by something else the same way in a
/// dry run and on apply (STD-04 R13): exit 1, no stdout, stderr JSON with
/// code `path_occupied` naming `obstructed` and what is there (`found`,
/// the store's word). `extra` holds any further `init` arguments, such as
/// `--skill-dir`. The dry run leaves the home unchanged.
fn assert_init_refuses_occupied(
    fx: &Fixture,
    root: &Path,
    obstructed: &Path,
    found: &str,
    extra: &[&str],
) {
    let root_arg = root.to_str().unwrap();
    let before = support::state_of(root);
    for dry_run in [true, false] {
        let mut args = vec!["--root", root_arg, "init"];
        if dry_run {
            args.push("--dry-run");
        }
        args.extend(extra.iter().copied());
        args.push("--json");
        let out = fx.run(&args);
        assert_eq!(
            out.status.code(),
            Some(1),
            "dry_run = {dry_run}: {}",
            support::text(&out.stderr)
        );
        assert!(out.stdout.is_empty(), "dry_run = {dry_run}");
        let err = json(&out.stderr);
        assert_eq!(err["code"], "path_occupied", "dry_run = {dry_run}: {err}");
        let message = err["error"].as_str().expect("error message");
        assert!(
            message.contains(obstructed.to_str().unwrap()),
            "dry_run = {dry_run}: {message}"
        );
        assert!(message.contains(found), "dry_run = {dry_run}: {message}");
        if dry_run {
            assert_eq!(
                support::state_of(root),
                before,
                "a dry run changed the home"
            );
        }
    }
}

/// A regular file at `<home>/bin` or `<home>/completions` refuses both a
/// dry run and apply with `path_occupied`, and the file is left alone.
#[test]
fn init_refuses_a_file_at_a_setup_directory_in_a_dry_run_and_on_apply() {
    for name in ["bin", "completions"] {
        let fx = Fixture::new();
        let root = fx.root();
        let root_arg = root.to_str().unwrap();
        fx.ok(&["--root", root_arg, "init", "--json"]);

        let obstructed = root.join(name);
        std::fs::remove_dir_all(&obstructed).unwrap();
        std::fs::write(&obstructed, "my own file").unwrap();

        assert_init_refuses_occupied(&fx, &root, &obstructed, "holds a file", &[]);
        assert_eq!(
            std::fs::read(&obstructed).unwrap(),
            b"my own file",
            "{name}"
        );
    }
}

/// A symlink to a directory at a required setup-directory path refuses
/// both a dry run and apply with `path_occupied` (`a link`), and the link
/// is left alone: `tree::inspect` uses `symlink_metadata`, so the link is
/// never followed.
#[cfg(unix)]
#[test]
fn init_refuses_a_link_at_a_setup_directory_in_a_dry_run_and_on_apply() {
    let fx = Fixture::new();
    let root = fx.root();
    let root_arg = root.to_str().unwrap();
    fx.ok(&["--root", root_arg, "init", "--json"]);

    let target = fx.elsewhere("mine/.keep").parent().unwrap().to_path_buf();
    let obstructed = root.join("bin");
    std::fs::remove_dir_all(&obstructed).unwrap();
    std::os::unix::fs::symlink(&target, &obstructed).unwrap();

    assert_init_refuses_occupied(&fx, &root, &obstructed, "holds a link", &[]);
    assert_eq!(std::fs::read_link(&obstructed).unwrap(), target);
}

/// `<home>/completions` stays a directory, but a shell subdir under it is
/// a regular file: both a dry run and apply refuse with `path_occupied`
/// naming the subdir, and the file is left alone.
#[test]
fn init_refuses_a_file_at_a_completion_subdirectory_in_a_dry_run_and_on_apply() {
    let fx = Fixture::new();
    let root = fx.root();
    let root_arg = root.to_str().unwrap();
    fx.ok(&["--root", root_arg, "init", "--json"]);

    let obstructed = root.join("completions/zsh");
    std::fs::remove_dir_all(&obstructed).unwrap();
    std::fs::write(&obstructed, "my own file").unwrap();

    assert_init_refuses_occupied(&fx, &root, &obstructed, "holds a file", &[]);
    assert_eq!(
        std::fs::read(&obstructed).unwrap(),
        b"my own file",
        "the obstructing file"
    );
}

/// A directory stands where a completion script belongs: both a dry run
/// and apply refuse with `path_occupied` naming the script path, and the
/// directory is left alone.
#[test]
fn init_refuses_a_directory_at_a_completion_script_in_a_dry_run_and_on_apply() {
    let fx = Fixture::new();
    let root = fx.root();
    let root_arg = root.to_str().unwrap();
    fx.ok(&["--root", root_arg, "init", "--json"]);

    let obstructed = root.join("completions/zsh/_constellation");
    std::fs::remove_file(&obstructed).unwrap();
    std::fs::create_dir(&obstructed).unwrap();

    assert_init_refuses_occupied(&fx, &root, &obstructed, "holds a directory", &[]);
    assert!(obstructed.is_dir(), "the obstructing directory");
}

/// The `--skill-dir` folder itself is a regular file: both a dry run and
/// apply refuse with `path_occupied` naming that folder (apply's
/// `ensure_dir` refusal), and the file is left alone.
#[test]
fn init_refuses_a_file_at_the_skill_dir_in_a_dry_run_and_on_apply() {
    let fx = Fixture::new();
    let root = fx.root();
    let root_arg = root.to_str().unwrap();
    let skills = fx.elsewhere("skills/.keep").parent().unwrap().to_path_buf();
    let skills_arg = skills.to_str().unwrap();
    fx.ok(&[
        "--root",
        root_arg,
        "init",
        "--skill-dir",
        skills_arg,
        "--json",
    ]);

    std::fs::remove_dir_all(&skills).unwrap();
    std::fs::write(&skills, "my own file").unwrap();

    assert_init_refuses_occupied(
        &fx,
        &root,
        &skills,
        "holds a file",
        &["--skill-dir", skills_arg],
    );
    assert_eq!(
        std::fs::read(&skills).unwrap(),
        b"my own file",
        "the obstructing file"
    );
}

/// A symlink stands at `config.toml`: both a dry run and apply refuse
/// with `path_occupied` naming it (`a link`), not the dry run's former
/// `store_symlink` from reading the config, and the link is left alone.
#[cfg(unix)]
#[test]
fn init_refuses_a_link_at_config_toml_in_a_dry_run_and_on_apply() {
    let fx = Fixture::new();
    let root = fx.root();
    let root_arg = root.to_str().unwrap();
    fx.ok(&["--root", root_arg, "init", "--json"]);

    let target = fx.elsewhere("mine/config.toml");
    std::fs::write(&target, "my own config").unwrap();
    let obstructed = root.join("config.toml");
    std::fs::remove_file(&obstructed).unwrap();
    std::os::unix::fs::symlink(&target, &obstructed).unwrap();

    assert_init_refuses_occupied(&fx, &root, &obstructed, "holds a link", &[]);
    assert_eq!(std::fs::read_link(&obstructed).unwrap(), target);
}

/// A dry run over an initialized home changes no file, with the database's
/// `-wal` and `-shm` present and after `drop_sidecars` removes them. The
/// strict read refuses the store lacking them rather than creating them
/// (STD-01 R31).
#[test]
fn a_dry_run_on_an_existing_home_changes_no_file() {
    let fx = Fixture::new();
    let root = fx.root();
    let root_arg = root.to_str().unwrap();
    let dry_run = ["--root", root_arg, "init", "--dry-run", "--json"];
    fx.ok(&["--root", root_arg, "init", "--json"]);
    assert!(present(&root.join("registry.db-wal")));
    assert!(present(&root.join("registry.db-shm")));

    let before = support::state_of(&root);
    assert_eq!(json(&fx.ok(&dry_run).stdout)["dry_run"], true);
    assert_eq!(
        support::state_of(&root),
        before,
        "a dry run changed the home"
    );

    support::drop_sidecars(&root);
    let before = support::state_of(&root);
    let out = fx.run(&dry_run);
    assert_eq!(out.status.code(), Some(1), "{}", support::text(&out.stderr));
    assert!(out.stdout.is_empty());
    assert_eq!(json(&out.stderr)["code"], "store_wal_unavailable");
    assert_eq!(
        support::state_of(&root),
        before,
        "a dry run created the sidecars"
    );
}

/// A zero-byte registry is an empty store before sidecars are considered, so
/// a dry run prints a plan and creates nothing (STD-04 R13).
#[test]
fn a_zero_byte_registry_without_sidecars_dry_runs_a_plan() {
    let fx = Fixture::new();
    let root = fx.root();
    std::fs::create_dir_all(&root).unwrap();
    support::make_private(&root);
    let db = root.join("registry.db");
    std::fs::write(&db, b"").unwrap();
    support::make_private(&db);
    let root_arg = root.to_str().unwrap();

    let before = support::state_of(&root);
    let report = json(
        &fx.ok(&["--root", root_arg, "init", "--dry-run", "--json"])
            .stdout,
    );
    assert_eq!(report["dry_run"], true);
    assert_eq!(result_at(&report, &db), "created");
    assert!(!present(&root.join("registry.db-wal")));
    assert!(!present(&root.join("registry.db-shm")));
    assert_eq!(
        support::state_of(&root),
        before,
        "a dry run changed the empty registry"
    );
}

/// A damaged main file with both sidecars gone reads differently by the
/// rollback journal beside it. Without a `registry.db-journal` the damage
/// check classifies the main file and reports `store_corrupt`. With one, the
/// check does not run, since the journal may restore the file, and the
/// missing sidecars report `store_wal_unavailable`. Each dry run prints no
/// plan and changes nothing (STD-04 R13, STD-01 R31).
#[test]
fn a_damaged_registry_without_sidecars_reads_by_rollback_journal() {
    for (journal, code) in [(false, "store_corrupt"), (true, "store_wal_unavailable")] {
        let fx = Fixture::new();
        let root = fx.root();
        let root_arg = root.to_str().unwrap();
        fx.ok(&["--root", root_arg, "init", "--json"]);
        support::corrupt_store(&root);
        if journal {
            let path = root.join("registry.db-journal");
            std::fs::write(&path, b"fixture").unwrap();
            support::make_private(&path);
        }
        assert!(!present(&root.join("registry.db-wal")));
        assert!(!present(&root.join("registry.db-shm")));

        let before = support::state_of(&root);
        let out = fx.run(&["--root", root_arg, "init", "--dry-run", "--json"]);
        assert_eq!(
            out.status.code(),
            Some(1),
            "journal = {journal}: {}",
            support::text(&out.stderr)
        );
        assert!(out.stdout.is_empty(), "journal = {journal}");
        assert_eq!(json(&out.stderr)["code"], code, "journal = {journal}");
        assert_eq!(
            support::state_of(&root),
            before,
            "journal = {journal}: a dry run changed the damaged registry"
        );
    }
}

/// Replace byte 100 of `registry.db` (the schema page header) so the file
/// keeps a valid SQLite header yet fails schema reads, and drop its sidecars.
fn damage_schema_page(root: &Path) {
    support::drop_sidecars(root);
    let db = root.join("registry.db");
    let mut bytes = std::fs::read(&db).expect("read registry.db");
    assert!(
        bytes.starts_with(b"SQLite format 3\0") && bytes.len() > 100,
        "expected an initialized SQLite database"
    );
    bytes[100] ^= 0xff;
    std::fs::write(&db, bytes).expect("write damaged registry.db");
    support::make_private(&db);
}

/// A damaged registry that still has a valid SQLite header, with no `-shm`
/// and no rollback journal, reads as `store_corrupt` when `registry.db-wal`
/// is empty and as `store_wal_unavailable` when `registry.db-wal` has
/// content. Each dry run prints no plan and changes nothing (STD-04 R13,
/// STD-01 R31).
#[test]
fn a_damaged_database_with_a_missing_shm_reads_by_wal_content() {
    for (wal_bytes, code) in [
        (b"".as_slice(), "store_corrupt"),
        (b"residual wal bytes".as_slice(), "store_wal_unavailable"),
    ] {
        let fx = Fixture::new();
        let root = fx.root();
        let root_arg = root.to_str().unwrap();
        fx.ok(&["--root", root_arg, "init", "--json"]);
        damage_schema_page(&root);
        let wal = root.join("registry.db-wal");
        std::fs::write(&wal, wal_bytes).unwrap();
        support::make_private(&wal);
        assert!(!present(&root.join("registry.db-shm")));
        assert!(!present(&root.join("registry.db-journal")));

        let before = support::state_of(&root);
        let out = fx.run(&["--root", root_arg, "init", "--dry-run", "--json"]);
        assert_eq!(
            out.status.code(),
            Some(1),
            "wal_len = {}: {}",
            wal_bytes.len(),
            support::text(&out.stderr)
        );
        assert!(out.stdout.is_empty(), "wal_len = {}", wal_bytes.len());
        assert_eq!(
            json(&out.stderr)["code"],
            code,
            "wal_len = {}",
            wal_bytes.len()
        );
        assert_eq!(
            support::state_of(&root),
            before,
            "wal_len = {}: a dry run changed the damaged registry",
            wal_bytes.len()
        );
    }
}

/// Without `--dry-run`, `init` on a damaged registry with both sidecars
/// absent and no rollback journal fails with `store_corrupt` and appends to
/// the audit log. When the file is still a database, it also creates
/// `registry.db-wal` and `registry.db-shm`; when the file is not a database,
/// neither sidecar is created (STD-04 R13).
#[test]
fn a_failed_init_on_a_damaged_registry_writes_audit_and_sidecars_for_a_database() {
    for still_database in [true, false] {
        let fx = Fixture::new();
        let root = fx.root();
        let root_arg = root.to_str().unwrap();
        fx.ok(&["--root", root_arg, "init", "--json"]);
        if still_database {
            damage_schema_page(&root);
        } else {
            support::corrupt_store(&root);
        }
        let audit_before = audit_records(&root).len();
        assert!(!present(&root.join("registry.db-wal")));
        assert!(!present(&root.join("registry.db-shm")));

        let out = fx.run(&["--root", root_arg, "init", "--json"]);
        assert_eq!(
            out.status.code(),
            Some(1),
            "still_database = {still_database}: {}",
            support::text(&out.stderr)
        );
        assert!(out.stdout.is_empty(), "still_database = {still_database}");
        assert_eq!(
            json(&out.stderr)["code"],
            "store_corrupt",
            "still_database = {still_database}"
        );
        assert_eq!(
            present(&root.join("registry.db-wal")),
            still_database,
            "still_database = {still_database}: registry.db-wal"
        );
        assert_eq!(
            present(&root.join("registry.db-shm")),
            still_database,
            "still_database = {still_database}: registry.db-shm"
        );
        let appended = audit_records(&root).split_off(audit_before);
        let [start, outcome] = appended.as_slice() else {
            panic!("expected a start and an outcome, got {appended:?}");
        };
        assert_eq!(start["phase"], "started", "{start}");
        assert_eq!(outcome["phase"], "outcome", "{outcome}");
        assert_eq!(outcome["error_code"], "store_corrupt", "{outcome}");
    }
}

/// Both sidecars exist, but the WAL cannot be read. The strict read still
/// reports `store_wal_unavailable` and writes nothing (STD-04 R13).
#[cfg(unix)]
#[test]
fn an_unreadable_wal_with_both_sidecars_is_store_wal_unavailable() {
    use std::io::{ErrorKind, Write};
    use std::os::unix::fs::PermissionsExt;

    let fx = Fixture::new();
    let root = fx.root();
    let root_arg = root.to_str().unwrap();
    fx.ok(&["--root", root_arg, "init", "--json"]);
    let wal = root.join("registry.db-wal");
    let shm = root.join("registry.db-shm");
    assert!(present(&wal) && present(&shm));
    let wal_bytes = std::fs::read(&wal).unwrap();
    let db_bytes = std::fs::read(root.join("registry.db")).unwrap();
    let shm_bytes = std::fs::read(&shm).unwrap();

    std::fs::set_permissions(&wal, std::fs::Permissions::from_mode(0o000)).unwrap();
    let _restore = RestoreMode { path: wal.clone() };
    match std::fs::File::open(&wal) {
        Ok(_) => {
            let reason =
                "this test requires file mode enforcement, but the runner can open a mode-000 WAL";
            assert!(
                std::env::var_os("CONSTELLATION_TEST_REQUIRE_UNREADABLE_WAL").is_none(),
                "{reason}"
            );
            writeln!(std::io::stderr().lock(), "SKIP: {reason}")
                .expect("report missing capability");
            return;
        }
        Err(error) if error.kind() == ErrorKind::PermissionDenied => {}
        Err(error) => panic!("unexpected error opening the mode-000 WAL: {error}"),
    }

    let out = fx.run(&["--root", root_arg, "init", "--dry-run", "--json"]);
    assert_eq!(out.status.code(), Some(1), "{}", support::text(&out.stderr));
    assert!(out.stdout.is_empty());
    assert_eq!(json(&out.stderr)["code"], "store_wal_unavailable");
    assert!(present(&wal) && present(&shm));
    assert_eq!(
        usize::try_from(std::fs::metadata(&wal).unwrap().len()).unwrap(),
        wal_bytes.len()
    );
    assert_eq!(std::fs::read(root.join("registry.db")).unwrap(), db_bytes);
    assert_eq!(std::fs::read(&shm).unwrap(), shm_bytes);
    drop(_restore);
    assert_eq!(std::fs::read(&wal).unwrap(), wal_bytes);
}

/// The command named by the `store_wal_unavailable` hint restores the missing
/// `-wal` and `-shm` sidecars and unblocks strict reads on the same home, while
/// a strict-read writing command refuses and leaves them missing.
#[test]
fn hint_command_restores_missing_sidecars_and_unblocks_reads() {
    let fx = Fixture::new();
    let root = fx.private_folder("team's home");
    let root_arg = root.to_str().unwrap();
    fx.ok(&["--root", root_arg, "init", "--json"]);
    assert!(present(&root.join("registry.db-wal")));
    assert!(present(&root.join("registry.db-shm")));

    support::drop_sidecars(&root);
    assert!(!present(&root.join("registry.db-wal")));
    assert!(!present(&root.join("registry.db-shm")));

    // A writing command that calls strict read first refuses without restoring sidecars.
    let refused = fx.run(&[
        "--root",
        root_arg,
        "template",
        "remove",
        "missing",
        "--confirm",
        "--json",
    ]);
    assert_eq!(
        refused.status.code(),
        Some(1),
        "{}",
        support::text(&refused.stderr)
    );
    assert_eq!(json(&refused.stderr)["code"], "store_wal_unavailable");
    assert!(!present(&root.join("registry.db-wal")));
    assert!(!present(&root.join("registry.db-shm")));

    // Extract the recovery command named in the `store_wal_unavailable` hint.
    let status_err = fx.run(&["--root", root_arg, "status", "--json"]);
    assert_eq!(status_err.status.code(), Some(1));
    assert!(status_err.stdout.is_empty());
    let err_doc = json(&status_err.stderr);
    assert_eq!(err_doc["code"], "store_wal_unavailable");
    let hint = err_doc["hint"]
        .as_str()
        .expect("store_wal_unavailable includes a hint");
    let quoted_command = hint
        .split('`')
        .nth(1)
        .unwrap_or_else(|| panic!("expected a backtick-quoted command in hint: {hint}"));
    std::os::unix::fs::symlink(support::BIN, fx.bin().join("constellation")).unwrap();
    let ran = fx.posix_sh(&format!("{quoted_command} --json"));
    assert!(ran.status.success(), "{}", support::text(&ran.stderr));
    assert!(present(&root.join("registry.db-wal")));
    assert!(present(&root.join("registry.db-shm")));

    let status = json(&fx.ok(&["--root", root_arg, "status", "--json"]).stdout);
    assert_eq!(status["home"]["state"], "ready");
}

#[cfg(unix)]
#[test]
fn a_home_that_cannot_be_written_fails_with_a_code_and_status_still_reads() {
    use std::os::unix::fs::PermissionsExt;
    let fx = Fixture::new();
    let parent = fx.elsewhere("locked/.keep").parent().unwrap().to_path_buf();
    std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o500)).unwrap();
    let root = parent.join("home");
    let root_arg = root.to_str().unwrap();

    let out = fx.run(&["--root", root_arg, "init", "--json"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    assert!(json(&out.stderr)["code"].is_string());
    assert!(!present(&root));

    let status = json(&fx.ok(&["--root", root_arg, "status", "--json"]).stdout);
    assert_eq!(status["home"]["state"], "absent");
    std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o700)).unwrap();
}

/// The `PATH` that POSIX `sh` holds after `line` runs in the fixture. A
/// substitution that `line` runs leaves `PWNED` behind, which fails here.
#[cfg(unix)]
fn path_after(fx: &Fixture, line: &str) -> Vec<u8> {
    let out = fx.posix_sh(&format!("{line}\nprintf '%s' \"$PATH\""));
    assert!(
        out.status.success(),
        "sh rejected `{line}`: {}",
        support::text(&out.stderr)
    );
    assert!(
        !fx.elsewhere("sh-cwd/PWNED").exists(),
        "sh ran a substitution in `{line}`"
    );
    out.stdout
}

/// The line `status` suggests for `PATH`, from its `next` steps.
#[cfg(unix)]
fn status_path_line(status: &serde_json::Value) -> String {
    status["next"]
        .as_array()
        .expect("next steps")
        .iter()
        .filter_map(|next| next["command"].as_str())
        .find(|command| command.starts_with("export PATH="))
        .expect("status suggests the PATH line")
        .to_owned()
}

#[cfg(unix)]
#[test]
fn the_path_line_keeps_a_hostile_root_literal_in_posix_sh() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    use support::CommandDeadline;

    for name in support::HOSTILE_NAMES.map(str::as_bytes).into_iter().chain(
        // A filesystem on macOS can reject non-UTF-8 paths before init.
        cfg!(target_os = "linux").then_some(b"team's \xff $(touch PWNED)".as_slice()),
    ) {
        let fx = Fixture::new();
        let root = fx.private_folder("private").join(OsStr::from_bytes(name));
        let bin = root.join("bin");
        let inherited = path_after(&fx, ":");

        let report = |verb| {
            let mut command = fx.cmd(&["--json", verb, "--root"]);
            command.arg(&root);
            if verb == "init" && root.to_str().is_none() {
                command.arg("--dry-run");
            }
            let out = command.output_with_deadline().unwrap();
            assert!(
                out.status.success(),
                "{verb}: {}",
                support::text(&out.stderr)
            );
            json(&out.stdout)
        };
        let status = report("status");
        let init = report("init");
        let lines = [
            status_path_line(&status),
            init["path_line"].as_str().unwrap().to_owned(),
        ];
        for line in lines {
            assert_eq!(
                path_after(&fx, &line),
                [bin.as_os_str().as_bytes(), b":", &inherited].concat(),
                "{name:?}: `{line}`"
            );
            for clear in ["PATH=\"\"", "unset PATH"] {
                let out = fx.posix_sh(&format!("{clear}\n{line}\nprintf '%s' \"$PATH\""));
                assert!(
                    out.status.success(),
                    "{name:?} ({clear}): sh rejected `{line}`: {}",
                    support::text(&out.stderr)
                );
                assert_eq!(
                    out.stdout,
                    bin.as_os_str().as_bytes(),
                    "{name:?} ({clear}): `{line}` left a trailing separator or altered bin"
                );
            }
        }
    }
}

#[cfg(unix)]
#[test]
fn a_root_containing_a_path_separator_refuses_to_export_path() {
    use support::CommandDeadline;

    for name in ["a:b", "a::b"] {
        let fx = Fixture::new();
        let root = fx.private_folder("private").join(name);
        let bin = root.join("bin");

        let report = |verb| {
            let mut command = fx.cmd(&["--json", verb, "--root"]);
            command.arg(&root);
            if verb == "init" {
                command.arg("--dry-run");
            }
            let out = command.output_with_deadline().unwrap();
            assert!(
                out.status.success(),
                "{verb}: {}",
                support::text(&out.stderr)
            );
            json(&out.stdout)
        };
        let status = report("status");
        let init = report("init");
        let status_line = status["next"]
            .as_array()
            .expect("next steps")
            .iter()
            .find(|next| {
                next["why"]
                    .as_str()
                    .is_some_and(|why| why.contains("not on PATH"))
            })
            .expect("status suggests the PATH step")["command"]
            .as_str()
            .expect("command string")
            .to_owned();
        let init_line = init["path_line"].as_str().unwrap().to_owned();
        for line in [status_line, init_line] {
            assert!(!line.contains("export PATH="), "{name}: `{line}`");
            let out = fx.posix_sh(&format!("{line} && printf exported"));
            assert_eq!(
                out.status.code(),
                Some(1),
                "{name}: `{line}` should fail before exporting"
            );
            assert!(
                out.stdout.is_empty(),
                "{name}: `{line}` wrote stdout: {}",
                support::text(&out.stdout)
            );
            assert_eq!(
                support::text(&out.stderr),
                format!("Cannot render a POSIX shell command for path {bin:?}\n"),
                "{name}: `{line}`"
            );
        }
    }
}

/// The `result` of the step for `path` in an `init --json` report.
fn result_at<'a>(report: &'a serde_json::Value, path: &Path) -> &'a str {
    report["steps"]
        .as_array()
        .expect("steps")
        .iter()
        .find(|step| step["path"].as_str() == path.to_str())
        .unwrap_or_else(|| panic!("no step for {}: {report}", path.display()))["result"]
        .as_str()
        .expect("result")
}

/// The bytes of every file directly in `dir`; none when it is missing.
fn files_in(dir: &Path) -> Vec<Vec<u8>> {
    std::fs::read_dir(dir).map_or_else(
        |_missing| Vec::new(),
        |entries| {
            entries
                .map(|entry| std::fs::read(entry.expect("entry").path()).expect("read"))
                .collect()
        },
    )
}

#[test]
fn a_repeat_init_keeps_added_guide_files_and_saves_an_edited_one() {
    let fx = Fixture::new();
    let root = fx.root();
    let root_arg = root.to_str().unwrap();
    let init = ["--root", root_arg, "init", "--json"];
    let plan = ["--root", root_arg, "init", "--dry-run", "--json"];
    fx.ok(&init);

    let guide = root.join("skills/constellation-guide");
    let saved = root.join("skills/constellation-guide.saved");
    let extra = guide.join("mine");
    let notes = extra.join("notes.md");
    std::fs::create_dir(&extra).unwrap();
    std::fs::write(&notes, "only copy of my notes").unwrap();
    let skill = guide.join("SKILL.md");
    let shipped = std::fs::read(&skill).unwrap();
    std::fs::write(&skill, "my own words").unwrap();

    let planned = json(&fx.ok(&plan).stdout);
    assert_eq!(result_at(&planned, &extra), "kept");
    assert_eq!(result_at(&planned, &skill), "replaced");
    assert_eq!(std::fs::read(&notes).unwrap(), b"only copy of my notes");
    assert_eq!(std::fs::read(&skill).unwrap(), b"my own words");
    assert!(!present(&saved), "a dry run saved a copy");

    let applied = json(&fx.ok(&init).stdout);
    assert_eq!(result_at(&applied, &extra), "kept");
    assert_eq!(result_at(&applied, &skill), "replaced");
    assert_eq!(std::fs::read(&notes).unwrap(), b"only copy of my notes");
    assert_eq!(std::fs::read(&skill).unwrap(), shipped);
    assert_eq!(files_in(&saved), [b"my own words".to_vec()]);

    let again = json(&fx.ok(&init).stdout);
    assert_eq!(result_at(&again, &extra), "kept");
    assert_eq!(result_at(&again, &skill), "unchanged");
    assert_eq!(files_in(&saved), [b"my own words".to_vec()]);
}

#[test]
fn init_keeps_a_file_at_a_shipped_directory_prefix_and_names_it_per_file() {
    let fx = Fixture::new();
    let root = fx.root();
    let root_arg = root.to_str().unwrap();
    let init = ["--root", root_arg, "init", "--json"];
    fx.ok(&init);

    let guide = root.join("skills/constellation-guide");
    let references = guide.join("references");
    std::fs::remove_dir_all(&references).unwrap();
    std::fs::write(&references, "my reference notes").unwrap();

    let report = json(&fx.ok(&init).stdout);
    assert_eq!(std::fs::read(&references).unwrap(), b"my reference notes");
    assert!(
        !report["steps"]
            .as_array()
            .expect("steps")
            .iter()
            .any(|step| step["path"] == references.to_str().expect("UTF-8 path")),
        "the obstruction should not get a separate extra-entry step: {report}"
    );
    for name in [
        "references/glossary.md",
        "references/setup.md",
        "references/recovery.md",
        "references/recovery-store.md",
        "references/recovery-tool-installs.md",
        "references/recovery-templates.md",
    ] {
        let path = guide.join(name);
        assert_eq!(result_at(&report, &path), "kept", "{name}");
        assert!(
            detail_at(&report, &path).contains(references.to_str().expect("UTF-8 path")),
            "{name}: {}",
            detail_at(&report, &path)
        );
    }
}

#[cfg(unix)]
#[test]
fn a_repeat_init_leaves_a_guide_path_it_cannot_safely_replace() {
    use std::os::unix::fs::PermissionsExt;
    let fx = Fixture::new();
    let root = fx.root();
    let root_arg = root.to_str().unwrap();
    let init = ["--root", root_arg, "init", "--json"];
    fx.ok(&init);

    let guide = root.join("skills/constellation-guide");
    let open = guide.join("SKILL.md");
    std::fs::write(&open, "shared with others").unwrap();
    std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o644)).unwrap();
    let linked = guide.join("references/setup.md");
    let target = fx.elsewhere("mine/setup.md");
    std::fs::write(&target, "my setup").unwrap();
    std::fs::remove_file(&linked).unwrap();
    std::os::unix::fs::symlink(&target, &linked).unwrap();

    let applied = json(&fx.ok(&init).stdout);
    assert_eq!(result_at(&applied, &open), "kept");
    assert_eq!(result_at(&applied, &linked), "kept");
    assert_eq!(std::fs::read(&open).unwrap(), b"shared with others");
    assert_eq!(std::fs::read_link(&linked).unwrap(), target);
    assert_eq!(std::fs::read(&target).unwrap(), b"my setup");
}

/// The `detail` of the step for `path` in an `init --json` report.
fn detail_at<'a>(report: &'a serde_json::Value, path: &Path) -> &'a str {
    report["steps"]
        .as_array()
        .expect("steps")
        .iter()
        .find(|step| step["path"].as_str() == path.to_str())
        .unwrap_or_else(|| panic!("no step for {}: {report}", path.display()))["detail"]
        .as_str()
        .expect("detail")
}

/// `<home>/skills/constellation-guide` is itself a link or a file: `init`
/// keeps each shipped guide file with the obstruction named, leaves that
/// entry as it was, and still links the skill and writes the completions
/// (`docs/usage.md`, rare cases).
#[cfg(unix)]
#[test]
fn a_guide_folder_that_is_a_link_or_a_file_keeps_the_guide_and_init_finishes() {
    for as_link in [true, false] {
        let fx = Fixture::new();
        let root = fx.root();
        let root_arg = root.to_str().unwrap();
        fx.ok(&["--root", root_arg, "init", "--json"]);

        let guide = root.join("skills/constellation-guide");
        std::fs::remove_dir_all(&guide).unwrap();
        std::fs::remove_dir_all(root.join("completions")).unwrap();
        let mine = fx.elsewhere("mine/notes.md");
        std::fs::write(&mine, "only copy of my notes").unwrap();
        if as_link {
            std::os::unix::fs::symlink(mine.parent().unwrap(), &guide).unwrap();
        } else {
            std::fs::write(&guide, "my own guide").unwrap();
        }
        let skills = fx.elsewhere("skills/.keep").parent().unwrap().to_path_buf();
        let skills_arg = skills.to_str().unwrap();

        let planned = json(
            &fx.ok(&[
                "--root",
                root_arg,
                "init",
                "--skill-dir",
                skills_arg,
                "--dry-run",
                "--json",
            ])
            .stdout,
        );
        assert!(
            !present(&root.join("completions/zsh/_constellation")),
            "a dry run wrote the completions"
        );
        assert!(
            !present(&skills.join("constellation-guide")),
            "a dry run linked the skill"
        );

        let applied = json(
            &fx.ok(&[
                "--root",
                root_arg,
                "init",
                "--skill-dir",
                skills_arg,
                "--json",
            ])
            .stdout,
        );
        for report in [&planned, &applied] {
            for name in [
                "SKILL.md",
                "references/glossary.md",
                "references/setup.md",
                "references/recovery.md",
            ] {
                let path = guide.join(name);
                assert_eq!(
                    result_at(report, &path),
                    "kept",
                    "{name}, as_link = {as_link}"
                );
                assert!(
                    detail_at(report, &path).starts_with(guide.to_str().unwrap()),
                    "{name}: {}",
                    detail_at(report, &path)
                );
            }
            assert_eq!(
                result_at(report, &skills.join("constellation-guide")),
                "created"
            );
            assert_eq!(
                result_at(report, &root.join("completions/zsh/_constellation")),
                "created"
            );
        }

        if as_link {
            assert_eq!(std::fs::read_link(&guide).unwrap(), mine.parent().unwrap());
        } else {
            assert_eq!(std::fs::read(&guide).unwrap(), b"my own guide");
        }
        assert_eq!(std::fs::read(&mine).unwrap(), b"only copy of my notes");
        assert!(present(&root.join("completions/zsh/_constellation")));
        assert_eq!(
            std::fs::read_link(skills.join("constellation-guide")).unwrap(),
            guide
        );
    }
}
