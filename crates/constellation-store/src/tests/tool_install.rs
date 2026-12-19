//! The tool installs repository against a real database.

use std::str::FromStr;
use time::OffsetDateTime;

use crate::Store;
use crate::contract::{Digest, Tool, ToolInstall, Version};

fn install(version: &str) -> ToolInstall {
    ToolInstall {
        tool: Tool::Orbit,
        version: Version::from_str(version).unwrap(),
        path: format!("/home/tools/orbit/{version}/orbit").into(),
        digest: Digest::from_hex(&"ab".repeat(32)).unwrap(),
        source_url: String::from("https://example.test/orbit.tar.gz"),
        verified_by: String::from("orbit-release-key-3"),
        previous_version: None,
        installed_at: OffsetDateTime::UNIX_EPOCH,
    }
}

#[test]
fn an_install_is_put_replaced_read_and_deleted() {
    let temp = cw_testkit::TempRoot::new("CONSTELLATION").unwrap();
    let store = Store::open(temp.path().join("home"));
    store
        .write(|tx| tx.tool_installs().put(&install("0.59.0")))
        .unwrap();
    let mut newer = install("0.60.0");
    newer.previous_version = Some(Version::from_str("0.59.0").unwrap());
    store.write(|tx| tx.tool_installs().put(&newer)).unwrap();
    let snapshot = store.read().unwrap();
    assert_eq!(snapshot.tool_installs().all().unwrap(), vec![newer.clone()]);
    assert_eq!(snapshot.tool_installs().get(Tool::Scribe).unwrap(), None);
    drop(snapshot);
    assert!(
        store
            .write(|tx| tx.tool_installs().delete(Tool::Orbit))
            .unwrap()
    );
    assert!(
        !store
            .write(|tx| tx.tool_installs().delete(Tool::Orbit))
            .unwrap()
    );
}

#[test]
fn malformed_sqlite_cells_are_isolated_from_valid_siblings() {
    use crate::{Catalogs, PluginInstalls, Templates, ToolInstalls};
    use cw_sqlite::rusqlite::Connection;
    use std::path::Path;

    // Non-STRICT tables let the fixture exercise the actual SQLite storage
    // classes; the production schema normally refuses or coerces them.
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(
        "CREATE TABLE catalog (name, url, origin, revision, added_at, fetched_at);
         INSERT INTO catalog VALUES ('good', 'url', 'official', NULL, '1970-01-01T00:00:00Z', NULL);
         INSERT INTO catalog VALUES ('bad', x'75726c', 'official', NULL, '1970-01-01T00:00:00Z', NULL);
         CREATE TABLE plugin_install (catalog, name, namespace, tool, version, source, revision, digest, verified_at, installed_at);
         INSERT INTO plugin_install VALUES ('good', 'valid', 'valid', 'orbit', '1.0.0', 'url', 'rev', 'sha256:abababababababababababababababababababababababababababababababab', '1970-01-01T00:00:00Z', '1970-01-01T00:00:00Z');
         INSERT INTO plugin_install VALUES ('bad', 'invalid', 'invalid', 'orbit', '1.0.0', x'75726c', 'rev', 'sha256:abababababababababababababababababababababababababababababababab', '1970-01-01T00:00:00Z', '1970-01-01T00:00:00Z');
         CREATE TABLE tool_install (tool, version, path, digest, source_url, verified_by, previous_version, installed_at);
         INSERT INTO tool_install VALUES ('orbit', '1.0.0', '/bin/orbit', 'sha256:abababababababababababababababababababababababababababababababab', 'url', 'key', NULL, '1970-01-01T00:00:00Z');
         INSERT INTO tool_install VALUES ('scribe', '1.0.0', '/bin/scribe', 'sha256:abababababababababababababababababababababababababababababababab', x'75726c', 'key', NULL, '1970-01-01T00:00:00Z');
         CREATE TABLE template (name, kind, source, subdir, reference, revision, digest, summary, registered_at);
         INSERT INTO template VALUES ('good', 'hub', 'url', NULL, NULL, NULL, 'sha256:abababababababababababababababababababababababababababababababab', NULL, '1970-01-01T00:00:00Z');
         INSERT INTO template VALUES ('bad', 'hub', x'75726c', NULL, NULL, NULL, 'sha256:abababababababababababababababababababababababababababababababab', NULL, '1970-01-01T00:00:00Z');",
    ).unwrap();
    let path = Path::new("fixture.db");
    let catalogs = Catalogs::new(Some(&conn), path);
    let plugins = PluginInstalls::new(Some(&conn), path);
    let tools = ToolInstalls::new(Some(&conn), path);
    let templates = Templates::new(Some(&conn), path);
    assert_eq!(catalogs.all().unwrap().len(), 1);
    assert_eq!(catalogs.bad_records().unwrap().len(), 1);
    assert_eq!(plugins.all().unwrap().len(), 1);
    assert_eq!(plugins.bad_records().unwrap().len(), 1);
    assert_eq!(
        plugins.bad_records().unwrap()[0].locator,
        crate::RecordLocator::Key("bad/invalid".into())
    );
    assert_eq!(tools.all().unwrap().len(), 1);
    assert_eq!(tools.bad_records().unwrap().len(), 1);
    assert_eq!(templates.all().unwrap().len(), 1);

    for value in ["42", "1.5", "CAST(x'ff' AS TEXT)", "NULL"] {
        conn.execute_batch(&format!(
            "UPDATE catalog SET url = {value} WHERE name = 'bad'"
        ))
        .unwrap();
        assert_eq!(catalogs.all().unwrap().len(), 1, "{value}");
        assert_eq!(catalogs.bad_records().unwrap().len(), 1, "{value}");
    }
    conn.execute_batch("UPDATE plugin_install SET namespace = NULL WHERE catalog = 'bad'")
        .unwrap();
    assert_eq!(
        plugins.bad_records().unwrap()[0].reason,
        crate::BadRecordReason::InvalidField {
            field: "namespace",
            detail: "it is empty".into()
        }
    );
}

#[test]
fn catalogs_and_plugins_round_trip_and_snapshot_reports_rejections() {
    use crate::contract::{Catalog, CatalogOrigin, PluginInstall};
    let temp = cw_testkit::TempRoot::new("CONSTELLATION").unwrap();
    let store = Store::open(temp.path().join("home"));
    let catalog = Catalog {
        name: "acme".parse().unwrap(),
        url: "url".into(),
        origin: CatalogOrigin::ThirdParty,
        revision: None,
        added_at: OffsetDateTime::UNIX_EPOCH,
        fetched_at: None,
    };
    let plugin = PluginInstall {
        catalog: catalog.name.clone(),
        name: "plugin".parse().unwrap(),
        namespace: "plugin".parse().unwrap(),
        tool: Tool::Orbit,
        version: "1.0.0".parse().unwrap(),
        source: "url".into(),
        revision: "rev".into(),
        digest: Digest::from_hex(&"ab".repeat(32)).unwrap(),
        verified_at: OffsetDateTime::UNIX_EPOCH,
        installed_at: OffsetDateTime::UNIX_EPOCH,
    };
    let mut canon = install("1.0.0");
    canon.tool = Tool::Canon;
    let orbit = install("1.0.0");
    store
        .write(|tx| {
            tx.catalogs().put(&catalog)?;
            tx.plugin_installs().put(&plugin)?;
            tx.tool_installs().put(&canon)?;
            tx.tool_installs().put(&orbit)
        })
        .unwrap();
    let snapshot = store.read().unwrap();
    assert_eq!(snapshot.catalogs().all().unwrap(), vec![catalog.clone()]);
    assert_eq!(
        snapshot.plugin_installs().all().unwrap(),
        vec![plugin.clone()]
    );
    assert_eq!(snapshot.tool_installs().all().unwrap(), vec![orbit, canon]);
    assert!(snapshot.bad_records().unwrap().is_empty());
    drop(snapshot);
    let mut fetched = catalog;
    fetched.fetched_at = Some(OffsetDateTime::UNIX_EPOCH);
    store.write(|tx| tx.catalogs().put(&fetched)).unwrap();
    assert_eq!(
        store.read().unwrap().catalogs().all().unwrap(),
        vec![fetched]
    );
    let conn = cw_sqlite::rusqlite::Connection::open(store.path()).unwrap();
    conn.execute("UPDATE plugin_install SET namespace = NULL", ())
        .unwrap();
    let snapshot = store.read().unwrap();
    assert!(snapshot.plugin_installs().all().unwrap().is_empty());
    let rejected = snapshot.bad_records().unwrap();
    assert_eq!(rejected.len(), 1);
    assert_eq!(rejected[0].table, "plugin_install");
    assert_eq!(
        rejected[0].record.locator,
        crate::RecordLocator::Key("acme/plugin".into())
    );
    drop(snapshot);
    assert_eq!(
        store.write(|_| Ok(())).unwrap_err().code(),
        "store_bad_record"
    );
    drop(conn);
}
