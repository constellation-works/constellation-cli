//! `plugin list`: the plugins this CLI installed, beside what the tool
//! holds. Reads only.

use super::orbit;
use super::{Error, ListReport, ListRow};
use crate::host::Host;

/// Every recorded plugin, and every plugin the tool holds without a record.
pub(super) fn list(
    host: &Host,
    snapshot: &constellation_store::Snapshot,
) -> Result<ListReport, Error> {
    let records = snapshot.plugin_installs().all()?;
    let found = orbit::find_in(host, snapshot)?;
    let mut held = match &found {
        Some(orbit) => orbit::held(host, orbit)?,
        None => Vec::new(),
    };
    let installed = records
        .into_iter()
        .map(|install| {
            let index = held
                .iter()
                .position(|held| held.namespace == install.namespace.as_str());
            let held = index.map(|index| held.remove(index));
            ListRow { install, held }
        })
        .collect();
    held.sort_by(|left, right| left.namespace.cmp(&right.namespace));
    Ok(ListReport {
        installed,
        outside: held,
        tool_present: found.is_some(),
    })
}
