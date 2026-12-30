use serde::Serialize;
use std::path::Path;
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::Duration;

use crate::Store;
use crate::error::Error;

/// A write held by another thread until this is dropped, as
/// another process would hold it.
struct HeldElsewhere {
    release: Option<mpsc::SyncSender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for HeldElsewhere {
    fn drop(&mut self) {
        drop(self.release.take());
        if let Some(thread) = self.thread.take() {
            let deadline = std::time::Instant::now() + Duration::from_secs(30);
            while !thread.is_finished() {
                assert!(
                    std::time::Instant::now() < deadline,
                    "holder thread timed out"
                );
                std::thread::sleep(Duration::from_millis(10));
            }
            thread.join().unwrap();
        }
    }
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum RecoveryJournal {
    CleanPersist,
    HotRollback,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum SidecarState {
    Missing,
    Empty,
    Nonempty,
}

impl SidecarState {
    fn read(path: &Path) -> Self {
        if !cw_fs::inspect_file(path).unwrap() {
            return Self::Missing;
        }
        let cap = cw_fs::Cap::bytes(16 * 1024 * 1024);
        if cw_fs::read(path, cap).unwrap().is_empty() {
            Self::Empty
        } else {
            Self::Nonempty
        }
    }

    fn seed(self, path: &Path) {
        let bytes: &[u8] = match self {
            Self::Missing => return,
            Self::Empty => b"",
            Self::Nonempty => b"x", // Residue without any valid WAL frames.
        };
        cw_fs::create_new(path, bytes).unwrap();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
struct Sidecars {
    wal: SidecarState,
    shm: SidecarState,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum RecoveryRead {
    CurrentFormat,
    StoreWalUnavailable,
    StoreSqliteError,
}

impl RecoveryRead {
    fn observe(result: Result<crate::Snapshot, cw_base::Error>) -> Self {
        match result {
            Ok(snapshot) => {
                assert_eq!(snapshot.format(), Some(crate::current_format()));
                Self::CurrentFormat
            }
            Err(error) => match error.code() {
                "store_wal_unavailable" => Self::StoreWalUnavailable,
                "store_sqlite_error" => Self::StoreSqliteError,
                _ => panic!("unexpected registry read error: {error:?}"),
            },
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum RollbackReplay {
    NotNeeded,
    Replayed,
}

#[derive(Serialize)]
struct RecoveryObservation {
    journal: RecoveryJournal,
    initial: Sidecars,
    strict_read: RecoveryRead,
    read_before_write: RecoveryRead,
    rollback_replay: RollbackReplay,
    after_query: Sidecars,
    after_recovery: Sidecars,
}

/// A write transaction on the store at `root`, open in another thread.
fn hold_write_elsewhere(root: &Path) -> HeldElsewhere {
    let store = Store::open(root);
    held(move |taken, release| {
        store
            .write(|_tx| {
                taken.send(()).unwrap();
                let _ = release.recv_timeout(Duration::from_secs(30));
                Ok(())
            })
            .unwrap();
    })
}

fn held(
    hold: impl FnOnce(mpsc::SyncSender<()>, mpsc::Receiver<()>) + Send + 'static,
) -> HeldElsewhere {
    let (taken_tx, taken_rx) = mpsc::sync_channel(1);
    let (release_tx, release_rx) = mpsc::sync_channel::<()>(1);
    let thread = std::thread::spawn(move || hold(taken_tx, release_rx));
    taken_rx.recv_timeout(Duration::from_secs(30)).unwrap();
    HeldElsewhere {
        release: Some(release_tx),
        thread: Some(thread),
    }
}

/// One write that changes nothing, as an app's write would begin; `ran`
/// records whether its closure was reached.
fn write(store: &Store, ran: &mut bool) -> Result<(), cw_base::Error> {
    store.write(|_tx| {
        *ran = true;
        Ok(())
    })
}

#[test]
fn a_write_refuses_when_another_writer_holds_the_lock_and_runs_nothing() {
    let dir = private_tempdir();
    let store = Store::open(dir.path()).with_lock_wait(Duration::from_millis(60));
    let held = hold_write_elsewhere(dir.path());
    let mut ran = false;
    let err = write(&store, &mut ran).unwrap_err();
    assert_eq!(err.code(), "store_locked", "got {err:?}");
    assert!(matches!(
        err.downcast_ref::<Error>(),
        Some(Error::Sqlite(cw_sqlite::Error::Locked { .. }))
    ));
    drop(held);
    assert!(!ran, "a refused write runs nothing");
}

#[test]
fn a_catalog_object_guard_owns_one_catalog() {
    let dir = private_tempdir();
    let store = Store::open(dir.path()).with_lock_wait(Duration::from_millis(60));
    let acme: crate::contract::CatalogName = "acme".parse().unwrap();
    let other: crate::contract::CatalogName = "plugin".parse().unwrap();
    let held = store.catalog_object_guard(&acme).unwrap();
    // Another catalog, and the handoff lock, are not held by it.
    drop(store.catalog_object_guard(&other).unwrap());
    drop(store.catalog_plugin_guard().unwrap());
    let same = store.catalog_object_guard(&acme).unwrap_err();
    assert_eq!(same.code(), "store_lock_reentrant", "got {same:?}");
    let elsewhere = std::thread::scope(|scope| {
        scope
            .spawn(|| store.catalog_object_guard(&acme).map(drop))
            .join()
            .unwrap()
    });
    assert_eq!(elsewhere.unwrap_err().code(), "store_locked");
    drop(held);
    drop(store.catalog_object_guard(&acme).unwrap());
}

#[test]
fn hub_manifest_guard_serializes_only_the_same_hub() {
    use crate::contract::WorkspaceId;

    let dir = private_tempdir();
    let store = Store::open(dir.path()).with_lock_wait(Duration::from_millis(60));
    let hub = WorkspaceId::from_parts(1, [1; 10]).unwrap();
    let other = WorkspaceId::from_parts(1, [2; 10]).unwrap();
    let held = store.hub_manifest_guard(&hub).unwrap();
    drop(store.hub_manifest_guard(&other).unwrap());
    let result = std::thread::scope(|scope| {
        scope
            .spawn(|| store.hub_manifest_guard(&hub).map(drop))
            .join()
            .unwrap()
    });
    assert_eq!(result.unwrap_err().code(), "store_locked");
    drop(held);
    drop(store.hub_manifest_guard(&hub).unwrap());
}

/// A temporary directory that is owner-only whatever the umask, as a store
/// directory must be (STD-05 R9). The kit's temp root is `0700`.
fn private_tempdir() -> cw_testkit::TempRoot {
    cw_testkit::TempRoot::new("CONSTELLATION").unwrap()
}

/// Copy a store into rollback journal mode with an unfinished hot journal,
/// captured while a write transaction has flushed dirty pages to disk.
fn setup_hot_rollback_journal(dir: &Path) -> (Store, Vec<u8>) {
    use cw_sqlite::rusqlite::Connection;

    let setup = private_tempdir();
    let setup_store = Store::open(setup.path());
    setup_store.write(|_| Ok(())).unwrap();
    let conn = Connection::open(setup_store.path()).unwrap();
    let mode: String = conn
        .query_row("PRAGMA journal_mode = DELETE", [], |row| row.get(0))
        .unwrap();
    assert!(mode.eq_ignore_ascii_case("delete"), "got {mode}");
    conn.execute_batch(
        "CREATE TABLE rollback_probe (id INTEGER PRIMARY KEY, body TEXT NOT NULL);
         PRAGMA cache_size = 2;
         BEGIN IMMEDIATE;",
    )
    .unwrap();
    let payload = "x".repeat(4096);
    for id in 0..8 {
        conn.execute(
            "INSERT INTO rollback_probe (id, body) VALUES (?1, ?2)",
            (id, &payload),
        )
        .unwrap();
    }
    let journal_src = setup.path().join("registry.db-journal");
    let cap = cw_fs::Cap::bytes(16 * 1024 * 1024);
    let db_bytes = cw_fs::read(&setup_store.path(), cap).unwrap();
    let journal_bytes = cw_fs::read(&journal_src, cap).unwrap();
    assert!(
        !journal_bytes.is_empty(),
        "expected SQLite to flush a hot rollback journal"
    );
    drop(conn);

    cw_fs::create_new(&dir.join("registry.db"), &db_bytes).unwrap();
    cw_fs::create_new(&dir.join("registry.db-journal"), &journal_bytes).unwrap();
    (Store::open(dir), journal_bytes)
}

#[test]
fn hot_rollback_journal_matches_store_read_and_write_recovery() {
    let dir = private_tempdir();
    let (store, journal_bytes) = setup_hot_rollback_journal(dir.path());
    let journal_path = dir.path().join("registry.db-journal");
    let cap = cw_fs::Cap::bytes(16 * 1024 * 1024);

    // A strict read with missing sidecars reports store_wal_unavailable and
    // leaves both the journal and the missing sidecars untouched.
    let strict_err = store.read().unwrap_err();
    assert_eq!(
        strict_err.code(),
        "store_wal_unavailable",
        "got {strict_err:?}"
    );
    assert_eq!(strict_err.kind(), cw_base::Kind::Refused);
    assert_eq!(cw_fs::read(&journal_path, cap).unwrap(), journal_bytes);
    assert!(!cw_fs::inspect_file(&dir.path().join("registry.db-wal")).unwrap());
    assert!(!cw_fs::inspect_file(&dir.path().join("registry.db-shm")).unwrap());

    // An ordinary read (used by read_before_write) reports store_sqlite_error
    // for SQLITE_READONLY_ROLLBACK and preserves the journal.
    let read_err = store.read_before_write().unwrap_err();
    assert_eq!(read_err.code(), "store_sqlite_error", "got {read_err:?}");
    assert_eq!(read_err.kind(), cw_base::Kind::Io);
    assert_eq!(cw_fs::read(&journal_path, cap).unwrap(), journal_bytes);

    // Store::write permits SQLite to play back the hot journal and switch back to WAL.
    store.write(|_| Ok(())).unwrap();
    assert!(
        !cw_fs::inspect_file(&journal_path).unwrap(),
        "SQLite should recover and clear the hot journal"
    );
    let snapshot = store.read().unwrap();
    assert_eq!(snapshot.format(), Some(crate::current_format()));
}

#[test]
fn hot_rollback_journal_with_sidecars_reports_sqlite_error_on_strict_read() {
    let dir = private_tempdir();
    let (store, journal_bytes) = setup_hot_rollback_journal(dir.path());
    let journal_path = dir.path().join("registry.db-journal");
    cw_fs::create_new(&dir.path().join("registry.db-wal"), b"").unwrap();
    cw_fs::create_new(&dir.path().join("registry.db-shm"), b"").unwrap();

    let err = store.read().unwrap_err();
    assert_eq!(err.code(), "store_sqlite_error", "got {err:?}");
    assert_eq!(err.kind(), cw_base::Kind::Io);
    assert_eq!(
        cw_fs::read(&journal_path, cw_fs::Cap::bytes(16 * 1024 * 1024)).unwrap(),
        journal_bytes
    );
}

#[test]
fn hot_rollback_journal_user_version_recovery_preserves_existing_sidecars_until_store_write() {
    use cw_sqlite::rusqlite::Connection;

    let dir = private_tempdir();
    let (store, _) = setup_hot_rollback_journal(dir.path());
    let journal_path = dir.path().join("registry.db-journal");
    let wal_path = dir.path().join("registry.db-wal");
    let shm_path = dir.path().join("registry.db-shm");
    cw_fs::create_new(&wal_path, b"").unwrap();
    cw_fs::create_new(&shm_path, b"").unwrap();

    let conn = Connection::open(store.path()).unwrap();
    let _: i64 = conn
        .query_row("PRAGMA user_version;", [], |row| row.get(0))
        .unwrap();
    let mode: String = conn
        .query_row("PRAGMA journal_mode;", [], |row| row.get(0))
        .unwrap();
    assert!(mode.eq_ignore_ascii_case("delete"), "got {mode}");
    let rollback_rows: i64 = conn
        .query_row("SELECT COUNT(*) FROM rollback_probe", [], |row| row.get(0))
        .unwrap();
    assert_eq!(rollback_rows, 0, "the hot journal should be replayed");
    drop(conn);

    assert!(!cw_fs::inspect_file(&journal_path).unwrap());
    assert!(cw_fs::inspect_file(&wal_path).unwrap());
    assert!(cw_fs::inspect_file(&shm_path).unwrap());

    store.write(|_| Ok(())).unwrap();
    let conn = Connection::open(store.path()).unwrap();
    let mode: String = conn
        .query_row("PRAGMA journal_mode;", [], |row| row.get(0))
        .unwrap();
    assert!(mode.eq_ignore_ascii_case("wal"), "got {mode}");
    assert!(cw_fs::inspect_file(&wal_path).unwrap());
    assert!(cw_fs::inspect_file(&shm_path).unwrap());
}

#[test]
fn hot_rollback_journal_user_version_recovery_handles_sidecar_states_through_store_write() {
    use cw_sqlite::rusqlite::Connection;

    let cap = cw_fs::Cap::bytes(16 * 1024 * 1024);

    // Nonempty residual WAL with absent, empty, and nonempty SHM:
    // SQLite replays the hot journal, opens WAL mode for the query (creating
    // or opening SHM while open), removes both sidecars on close leaving the
    // database file in DELETE mode, and Store::write restores persisted WAL.
    let nonempty_wal_cases: [(&str, Option<&[u8]>); 3] = [
        ("absent_shm", None),
        ("empty_shm", Some(b"")),
        ("nonempty_shm", Some(b"s")),
    ];
    for (label, initial_shm) in nonempty_wal_cases {
        let dir = private_tempdir();
        let (store, _) = setup_hot_rollback_journal(dir.path());
        let journal_path = dir.path().join("registry.db-journal");
        let wal_path = dir.path().join("registry.db-wal");
        let shm_path = dir.path().join("registry.db-shm");
        cw_fs::create_new(&wal_path, b"w").unwrap();
        if let Some(bytes) = initial_shm {
            cw_fs::create_new(&shm_path, bytes).unwrap();
        }

        let conn = Connection::open(store.path()).unwrap();
        let _: i64 = conn
            .query_row("PRAGMA user_version;", [], |row| row.get(0))
            .unwrap();
        let rollback_rows: i64 = conn
            .query_row("SELECT COUNT(*) FROM rollback_probe", [], |row| row.get(0))
            .unwrap();
        assert_eq!(
            rollback_rows, 0,
            "{label}: the hot journal should be replayed"
        );
        let open_mode: String = conn
            .query_row("PRAGMA journal_mode;", [], |row| row.get(0))
            .unwrap();
        assert!(
            open_mode.eq_ignore_ascii_case("wal"),
            "{label}: expected wal while open with nonempty -wal, got {open_mode}"
        );
        assert!(!cw_fs::inspect_file(&journal_path).unwrap(), "{label}");
        assert!(cw_fs::inspect_file(&wal_path).unwrap(), "{label}");
        assert!(cw_fs::inspect_file(&shm_path).unwrap(), "{label}");
        assert!(
            !cw_fs::read(&shm_path, cap).unwrap().is_empty(),
            "{label}: expected SQLite to populate -shm while open"
        );
        drop(conn);

        assert!(!cw_fs::inspect_file(&journal_path).unwrap(), "{label}");
        assert!(
            !cw_fs::inspect_file(&wal_path).unwrap(),
            "{label}: expected SQLite to remove nonempty -wal on close"
        );
        assert!(
            !cw_fs::inspect_file(&shm_path).unwrap(),
            "{label}: expected SQLite to remove -shm on close"
        );

        let reopened = Connection::open(store.path()).unwrap();
        let closed_mode: String = reopened
            .query_row("PRAGMA journal_mode;", [], |row| row.get(0))
            .unwrap();
        assert!(
            closed_mode.eq_ignore_ascii_case("delete"),
            "{label}: expected database file to remain in delete mode, got {closed_mode}"
        );
        drop(reopened);

        let before = store.read_before_write().unwrap();
        assert_eq!(before.format(), Some(crate::current_format()), "{label}");
        drop(before);

        store.write(|_| Ok(())).unwrap();
        assert!(cw_fs::inspect_file(&wal_path).unwrap(), "{label}");
        assert!(cw_fs::inspect_file(&shm_path).unwrap(), "{label}");
        let snapshot = store.read().unwrap();
        assert_eq!(snapshot.format(), Some(crate::current_format()), "{label}");
    }

    // Absent or empty WAL with a nonempty SHM: SQLite treats a zero-length
    // WAL as absent, stays in DELETE mode, leaves existing sidecars untouched,
    // and Store::write still restores WAL mode and both sidecars.
    let no_wal_cases: [(&str, Option<&[u8]>); 2] = [("absent_wal", None), ("empty_wal", Some(b""))];
    for (label, initial_wal) in no_wal_cases {
        let dir = private_tempdir();
        let (store, _) = setup_hot_rollback_journal(dir.path());
        let journal_path = dir.path().join("registry.db-journal");
        let wal_path = dir.path().join("registry.db-wal");
        let shm_path = dir.path().join("registry.db-shm");
        if let Some(bytes) = initial_wal {
            cw_fs::create_new(&wal_path, bytes).unwrap();
        }
        cw_fs::create_new(&shm_path, b"s").unwrap();

        let conn = Connection::open(store.path()).unwrap();
        let _: i64 = conn
            .query_row("PRAGMA user_version;", [], |row| row.get(0))
            .unwrap();
        let open_mode: String = conn
            .query_row("PRAGMA journal_mode;", [], |row| row.get(0))
            .unwrap();
        assert!(
            open_mode.eq_ignore_ascii_case("delete"),
            "{label}: expected delete mode, got {open_mode}"
        );
        drop(conn);

        assert!(!cw_fs::inspect_file(&journal_path).unwrap(), "{label}");
        match initial_wal {
            None => assert!(!cw_fs::inspect_file(&wal_path).unwrap(), "{label}"),
            Some(bytes) => assert_eq!(cw_fs::read(&wal_path, cap).unwrap(), bytes, "{label}"),
        }
        assert_eq!(cw_fs::read(&shm_path, cap).unwrap(), b"s", "{label}");

        store.write(|_| Ok(())).unwrap();
        assert!(cw_fs::inspect_file(&wal_path).unwrap(), "{label}");
        assert!(cw_fs::inspect_file(&shm_path).unwrap(), "{label}");
        let snapshot = store.read().unwrap();
        assert_eq!(snapshot.format(), Some(crate::current_format()), "{label}");
    }

    // Rust caller recovery: Store::write with a no-op closure recovers a hot
    // journal with a nonempty residual WAL and missing SHM in one call.
    let dir = private_tempdir();
    let (store, _) = setup_hot_rollback_journal(dir.path());
    let journal_path = dir.path().join("registry.db-journal");
    let wal_path = dir.path().join("registry.db-wal");
    let shm_path = dir.path().join("registry.db-shm");
    cw_fs::create_new(&wal_path, b"w").unwrap();
    store.write(|_| Ok(())).unwrap();
    assert!(!cw_fs::inspect_file(&journal_path).unwrap());
    assert!(cw_fs::inspect_file(&wal_path).unwrap());
    assert!(cw_fs::inspect_file(&shm_path).unwrap());
    let snapshot = store.read().unwrap();
    assert_eq!(snapshot.format(), Some(crate::current_format()));
}

/// Copy a store after a clean committed transaction in SQLite `PERSIST` mode,
/// which leaves a non-empty zero-header `registry.db-journal` residue.
fn setup_clean_persist_journal(dir: &Path) -> (Store, Vec<u8>) {
    use cw_sqlite::rusqlite::Connection;

    let setup = private_tempdir();
    let setup_store = Store::open(setup.path());
    setup_store.write(|_| Ok(())).unwrap();
    let conn = Connection::open(setup_store.path()).unwrap();
    let mode: String = conn
        .query_row("PRAGMA journal_mode = PERSIST", [], |row| row.get(0))
        .unwrap();
    assert!(mode.eq_ignore_ascii_case("persist"), "got {mode}");
    conn.execute_batch(
        "CREATE TABLE persist_probe (id INTEGER PRIMARY KEY, body TEXT NOT NULL);
         INSERT INTO persist_probe (id, body) VALUES (1, 'clean');",
    )
    .unwrap();
    drop(conn);

    let journal_src = setup.path().join("registry.db-journal");
    let cap = cw_fs::Cap::bytes(16 * 1024 * 1024);
    let db_bytes = cw_fs::read(&setup_store.path(), cap).unwrap();
    let journal_bytes = cw_fs::read(&journal_src, cap).unwrap();
    assert!(
        journal_bytes.len() >= 28 && journal_bytes[..28].iter().all(|&byte| byte == 0),
        "expected SQLite PERSIST mode to leave a zero-header journal, got len={}",
        journal_bytes.len()
    );

    cw_fs::create_new(&dir.join("registry.db"), &db_bytes).unwrap();
    cw_fs::create_new(&dir.join("registry.db-journal"), &journal_bytes).unwrap();
    (Store::open(dir), journal_bytes)
}

#[test]
fn clean_persist_journal_restores_wal_without_hot_journal_recovery() {
    let dir = private_tempdir();
    let (store, journal_bytes) = setup_clean_persist_journal(dir.path());
    let journal_path = dir.path().join("registry.db-journal");
    let wal_path = dir.path().join("registry.db-wal");
    let shm_path = dir.path().join("registry.db-shm");
    let cap = cw_fs::Cap::bytes(16 * 1024 * 1024);

    // Strict read refuses for missing WAL sidecars and leaves the clean journal untouched.
    let strict_err = store.read().unwrap_err();
    assert_eq!(
        strict_err.code(),
        "store_wal_unavailable",
        "got {strict_err:?}"
    );
    assert_eq!(strict_err.kind(), cw_base::Kind::Refused);
    assert_eq!(cw_fs::read(&journal_path, cap).unwrap(), journal_bytes);
    assert!(!cw_fs::inspect_file(&wal_path).unwrap());
    assert!(!cw_fs::inspect_file(&shm_path).unwrap());

    // Unlike a hot journal, read_before_write succeeds directly on clean PERSIST residue.
    let before = store.read_before_write().unwrap();
    assert_eq!(before.format(), Some(crate::current_format()));
    drop(before);

    // Following read_before_write with Store::write restores WAL mode and both sidecars.
    store.write(|_| Ok(())).unwrap();
    assert!(cw_fs::inspect_file(&wal_path).unwrap());
    assert!(cw_fs::inspect_file(&shm_path).unwrap());
    assert!(
        !cw_fs::inspect_file(&journal_path).unwrap(),
        "switching back to WAL should remove clean PERSIST journal residue"
    );

    let snapshot = store.read().unwrap();
    assert_eq!(snapshot.format(), Some(crate::current_format()));
}

#[test]
fn read_query_distinguishes_clean_persist_journal_beside_populated_and_zero_page_database() {
    use cw_sqlite::rusqlite::Connection;

    let cap = cw_fs::Cap::bytes(16 * 1024 * 1024);

    // Populated registry: SQLite ignores the zero-header journal, so the
    // read query leaves the clean PERSIST residue byte-for-byte in place.
    let populated_dir = private_tempdir();
    let (populated_store, journal_bytes) = setup_clean_persist_journal(populated_dir.path());
    let populated_journal = populated_dir.path().join("registry.db-journal");
    let conn = Connection::open(populated_store.path()).unwrap();
    let _: i64 = conn
        .query_row("PRAGMA user_version;", [], |row| row.get(0))
        .unwrap();
    drop(conn);
    assert_eq!(
        cw_fs::read(&populated_journal, cap).unwrap(),
        journal_bytes,
        "a read query should leave clean PERSIST residue beside a populated registry"
    );

    // Zero-page database: the identical remnant journal bytes are removed
    // by the same read query.
    let zero_dir = private_tempdir();
    cw_fs::create_new(&zero_dir.path().join("registry.db"), b"").unwrap();
    let zero_journal = zero_dir.path().join("registry.db-journal");
    cw_fs::create_new(&zero_journal, &journal_bytes).unwrap();
    let conn = Connection::open(zero_dir.path().join("registry.db")).unwrap();
    let _: i64 = conn
        .query_row("PRAGMA user_version;", [], |row| row.get(0))
        .unwrap();
    drop(conn);
    assert!(
        !cw_fs::inspect_file(&zero_journal).unwrap(),
        "a read query should remove remnant journal bytes beside a zero-page database"
    );
}

fn observe_registry_recovery(journal: RecoveryJournal, initial: Sidecars) -> RecoveryObservation {
    use cw_sqlite::rusqlite::Connection;

    let dir = private_tempdir();
    let (store, journal_bytes) = match journal {
        RecoveryJournal::CleanPersist => setup_clean_persist_journal(dir.path()),
        RecoveryJournal::HotRollback => setup_hot_rollback_journal(dir.path()),
    };
    let journal_path = dir.path().join("registry.db-journal");
    let wal_path = dir.path().join("registry.db-wal");
    let shm_path = dir.path().join("registry.db-shm");
    let sidecars = || Sidecars {
        wal: SidecarState::read(&wal_path),
        shm: SidecarState::read(&shm_path),
    };
    initial.wal.seed(&wal_path);
    initial.shm.seed(&shm_path);
    assert_eq!(sidecars(), initial);

    let strict_read = RecoveryRead::observe(store.read());
    let read_before_write = RecoveryRead::observe(store.read_before_write());
    let cap = cw_fs::Cap::bytes(16 * 1024 * 1024);
    assert_eq!(cw_fs::read(&journal_path, cap).unwrap(), journal_bytes);
    assert_eq!(sidecars(), initial);

    let conn = Connection::open(store.path()).unwrap();
    let version: u32 = conn
        .query_row("PRAGMA user_version;", [], |row| row.get(0))
        .unwrap();
    assert_eq!(version, crate::current_format());
    drop(conn);
    let after_query = sidecars();

    let rollback_replay = if cw_fs::inspect_file(&journal_path).unwrap() {
        assert_eq!(cw_fs::read(&journal_path, cap).unwrap(), journal_bytes);
        RollbackReplay::NotNeeded
    } else {
        RollbackReplay::Replayed
    };

    // The registry part of init checks through the ordinary read, then writes.
    assert_eq!(
        store.read_before_write().unwrap().format(),
        Some(crate::current_format())
    );
    store.write(|_| Ok(())).unwrap();
    let after_recovery = sidecars();
    assert_eq!(
        store.read().unwrap().format(),
        Some(crate::current_format())
    );
    if matches!(rollback_replay, RollbackReplay::Replayed) {
        // The query cleared the journal before init. The uncommitted rows
        // must be gone too, so clearing the file alone cannot count as replay.
        let conn = Connection::open(store.path()).unwrap();
        let rows: i64 = conn
            .query_row("SELECT COUNT(*) FROM rollback_probe", [], |row| row.get(0))
            .unwrap();
        assert_eq!(rows, 0, "the user_version query should replay rollback");
    }

    RecoveryObservation {
        journal,
        initial,
        strict_read,
        read_before_write,
        rollback_replay,
        after_query,
        after_recovery,
    }
}

#[test]
fn registry_recovery_fixture_report_matches_bundled_sqlite() {
    use RecoveryJournal::{CleanPersist, HotRollback};
    use SidecarState::{Empty, Missing, Nonempty};

    let observed: Vec<_> = [
        (CleanPersist, Missing, Missing),
        (HotRollback, Missing, Missing),
        (HotRollback, Missing, Nonempty),
        (HotRollback, Empty, Empty),
        (HotRollback, Empty, Nonempty),
        (HotRollback, Nonempty, Missing),
        (HotRollback, Nonempty, Empty),
        (HotRollback, Nonempty, Nonempty),
    ]
    .into_iter()
    .map(|(journal, wal, shm)| observe_registry_recovery(journal, Sidecars { wal, shm }))
    .collect();
    let report: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/registry-recovery.json")).unwrap();
    assert!(
        report == serde_json::to_value(&observed).unwrap(),
        "registry-recovery.json differs from the bundled SQLite observations:\n{}",
        serde_json::to_string_pretty(&observed).unwrap()
    );
}
