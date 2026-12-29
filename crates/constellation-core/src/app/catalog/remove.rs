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
    // Match install: acquire the handoff lock before registry access. Then
    // own the object store until the row and the store are both gone, so a
    // competing add or fetch neither publishes into it nor loses it to this
    // cleanup.
    let _guards = if dry_run {
        None
    } else {
        let handoff = host.store().catalog_plugin_guard()?;
        Some((handoff, host.store().catalog_object_guard(name)?))
    };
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
        #[cfg(feature = "test-support")]
        host.catalog_write_checkpoint();
        host.store().write(|tx| {
            let Some(current) = tx.catalogs().get(name)? else {
                let mut known = vec![CatalogName::official().to_string()];
                known.extend(
                    tx.catalogs()
                        .all()?
                        .into_iter()
                        .filter(|row| !row.name.is_official())
                        .map(|row| row.name.to_string()),
                );
                return Err(Error::Unknown {
                    name: name.clone(),
                    known,
                }
                .into());
            };
            if rule::git_url(&current.url) != rule::git_url(&status.url)
                || Some(current.added_at) != status.added_at
            {
                return Err(Error::Changed {
                    name: name.clone(),
                    command: host.machine().command(&format!("catalog show {name}")),
                }
                .into());
            }
            let plugins: Vec<String> = tx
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
                }
                .into());
            }
            tx.catalogs().delete(name).map(|_removed| ())
        })?;
        #[cfg(feature = "test-support")]
        host.catalog_cleanup_checkpoint();
        host.tree()
            .remove_tree(&rule::catalog_store(host.machine().home(), name))?;
    }
    Ok(RemoveReport {
        name: name.clone(),
        url: status.into_report().url,
        dry_run,
    })
}
