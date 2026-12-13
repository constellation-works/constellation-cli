//! `catalog remove`: forget a third-party catalog and delete its fetched
//! data. Refused for the built-in catalog, and while plugins installed from
//! it are recorded.

use constellation_store::contract::CatalogName;

use super::{Error, RemoveReport, list, rule};
use crate::composition::Ctx;

/// Remove `name`.
pub(super) fn remove(
    ctx: &Ctx<'_>,
    name: &CatalogName,
    dry_run: bool,
) -> Result<RemoveReport, Error> {
    if name.is_official() {
        return Err(Error::Builtin);
    }
    let host = ctx.state();
    let status = list::show(host, name)?;
    let plugins: Vec<String> = host
        .store()
        .read()?
        .plugin_installs()
        .all()?
        .iter()
        .filter(|install| &install.catalog == name)
        .map(|install| install.plugin_ref().to_string())
        .collect();
    if !plugins.is_empty() {
        return Err(Error::InUse {
            name: name.clone(),
            plugins,
        });
    }
    if !dry_run {
        host.store()
            .write(|tx| tx.catalogs().delete(name).map(|_removed| ()))?;
        host.tree()
            .remove_tree(&rule::catalog_store(host.machine().home(), name))?;
    }
    Ok(RemoveReport {
        name: name.clone(),
        url: status.url,
        dry_run,
    })
}
