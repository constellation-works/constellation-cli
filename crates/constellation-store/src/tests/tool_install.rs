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
