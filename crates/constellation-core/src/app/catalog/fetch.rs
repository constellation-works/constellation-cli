//! `catalog fetch`: fetch a catalog again, or every known one. A catalog
//! changes only here. A failed fetch keeps what was fetched before.

use constellation_store::contract::{Catalog, CatalogName, CatalogOrigin};

use super::{CatalogState, CatalogStatus, Error, FetchItem, FetchResult, add, data, list, rule};
use crate::composition::Ctx;

/// Fetch `name`, or every known catalog.
pub(super) fn fetch(
    ctx: &Ctx<'_>,
    name: Option<&CatalogName>,
    dry_run: bool,
) -> Result<Vec<FetchItem>, Error> {
    let host = ctx.state();
    let targets = match name {
        Some(name) => vec![list::show(host, name)?],
        None => list::list(host)?,
    };
    let mut items = Vec::new();
    let mut failures = Vec::new();
    for status in targets {
        if dry_run {
            items.push(FetchItem {
                name: status.name,
                url: status.url,
                from: status.revision.clone(),
                to: None,
                result: FetchResult::WouldFetch,
                contents: status.contents,
            });
            continue;
        }
        match fetch_one(ctx, &status) {
            Ok(item) => items.push(item),
            // One catalog named: its own error, nothing else was tried.
            Err(err) if name.is_some() => return Err(err),
            Err(err) => failures.push((status.name.clone(), err)),
        }
    }
    if failures.is_empty() {
        Ok(items)
    } else {
        Err(Error::FetchFailed {
            detail: format!(
                "{}{}",
                failures
                    .iter()
                    .map(|(name, err)| {
                        let detail = if let Error::FetchFailed { detail, .. } = err {
                            detail.clone()
                        } else {
                            err.to_string()
                        };
                        if failures.len() == 1 {
                            detail
                        } else {
                            format!("{name}: {detail}")
                        }
                    })
                    .collect::<Vec<_>>()
                    .join("; "),
                if items.is_empty() {
                    String::new()
                } else {
                    format!(
                        "; fetched: {}",
                        items
                            .iter()
                            .map(|item| item.name.to_string())
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                }
            ),
            names: failures
                .into_iter()
                .map(|(name, _)| name.to_string())
                .collect(),
        })
    }
}

/// Fetch one catalog and record the commit it is at.
fn fetch_one(ctx: &Ctx<'_>, status: &CatalogStatus) -> Result<FetchItem, Error> {
    let host = ctx.state();
    let home = host.machine().home();
    host.tree().ensure_dir(&rule::catalogs_dir(home))?;
    let store = rule::catalog_store(home, &status.name);
    let official = status.origin == CatalogOrigin::Official;
    let fetched = add::fetch_into(host, &status.name, &store, &status.url)
        .and_then(|revision| Ok((data::read(host, &store, &revision, official)?, revision)));
    let (contents, revision) = match fetched {
        Ok(fetched) => fetched,
        Err(err) => {
            // A first fetch that failed leaves nothing behind; a later one
            // keeps what was fetched before.
            if status.revision.is_none() {
                host.tree().remove_tree(&store)?;
            }
            return Err(err);
        }
    };
    let unchanged =
        status.state == CatalogState::Fetched && status.revision.as_deref() == Some(&revision);
    let now = ctx.now();
    let row = Catalog {
        name: status.name.clone(),
        url: status.url.clone(),
        origin: status.origin,
        revision: Some(revision.clone()),
        added_at: status.added_at.unwrap_or(now),
        fetched_at: Some(now),
    };
    #[cfg(feature = "test-support")]
    host.catalog_write_checkpoint();
    host.store().write(|tx| {
        let current = tx.catalogs().get(&status.name)?;
        match current {
            Some(current) if rule::git_url(&current.url) != rule::git_url(&status.url) => {
                return Err(Error::Exists {
                    name: status.name.clone(),
                    url: current.url,
                }
                .into());
            }
            None if status.added_at.is_some() || !status.name.is_official() => {
                let mut known = vec![CatalogName::official().to_string()];
                known.extend(
                    tx.catalogs()
                        .all()?
                        .into_iter()
                        .filter(|row| !row.name.is_official())
                        .map(|row| row.name.to_string()),
                );
                return Err(Error::Unknown {
                    name: status.name.clone(),
                    known,
                }
                .into());
            }
            Some(current) if Some(current.added_at) != status.added_at => {
                return Err(Error::Exists {
                    name: status.name.clone(),
                    url: current.url,
                }
                .into());
            }
            Some(_) | None => {}
        }
        tx.catalogs().put(&row)
    })?;
    Ok(FetchItem {
        name: status.name.clone(),
        url: status.url.clone(),
        from: status.revision.clone(),
        to: Some(revision),
        result: if unchanged {
            FetchResult::Unchanged
        } else {
            FetchResult::Fetched
        },
        contents: Some(contents),
    })
}
