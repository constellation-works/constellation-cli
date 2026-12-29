//! `catalog fetch`: fetch a catalog again, or every known one. A catalog
//! changes only here. A failed fetch keeps what was fetched before.

use constellation_store::contract::{Catalog, CatalogName, CatalogOrigin};
use std::path::Path;
use time::OffsetDateTime;

use super::{
    CatalogState, CatalogStatus, Contents, Error, FetchItem, FetchResult, data, list, rule,
};
use crate::composition::Ctx;
use crate::host::Host;

/// Validation to preserve for each caller when recording a fetched catalog.
#[derive(Clone, Copy)]
pub(super) enum RecordMode<'a> {
    /// Adding may update an existing row if it still refers to the same URL.
    Add,
    /// Fetching requires the catalog row to remain consistent with its status.
    Fetch(&'a CatalogStatus),
}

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
        // A stored address with credentials is refused before a dry run
        // reports it or anything is fetched or written for it.
        if let Err(err) = refuse_credentials(&status.url) {
            if name.is_some() {
                return Err(err);
            }
            failures.push((status.name.clone(), err));
            continue;
        }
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
                if dry_run || items.is_empty() {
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
    let (contents, revision) = fetch_and_record(
        ctx,
        &status.name,
        &status.url,
        status.origin,
        status.added_at,
        RecordMode::Fetch(status),
    )?;
    let unchanged =
        status.state == CatalogState::Fetched && status.revision.as_deref() == Some(&revision);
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

/// Fetch the catalog at `url` into its store, read it and record the row
/// `name` has. The row keeps `added_at` when the caller has one, else it is
/// added now. Returns the catalog as read and the commit it was read at.
///
/// The catalog's object guard is held from the read that decides who owns
/// the store until the row is recorded, so no removal or other first fetch
/// changes the store meanwhile. A first fetch that fails leaves nothing
/// behind; a later one, and an add that retries an existing row, keeps what
/// the store held before.
pub(super) fn fetch_and_record(
    ctx: &Ctx<'_>,
    name: &CatalogName,
    url: &str,
    origin: CatalogOrigin,
    added_at: Option<OffsetDateTime>,
    record_mode: RecordMode<'_>,
) -> Result<(Contents, String), Error> {
    refuse_credentials(url)?;
    let host = ctx.state();
    let home = host.machine().home();
    let _guard = host.store().catalog_object_guard(name)?;
    // Under the guard, read who owns the store. A failed attempt removes the
    // store only when it created it: `add` has no row for the name, `fetch`
    // has none or one that never recorded a revision (a first fetch). An
    // existing row from `add` is a catalog whose directory this attempt did
    // not create, even when it records no revision, so a failure keeps it.
    let fresh = {
        let snapshot = host.store().read_before_write()?;
        let row = snapshot.catalogs().get(name)?;
        // A fetch of a row that existed when its targets were listed and is
        // gone now lost a removal. Refuse before the store is recreated, so
        // nothing is left at the path the removal deleted.
        if matches!(record_mode, RecordMode::Fetch(_))
            && row.is_none()
            && (added_at.is_some() || !name.is_official())
        {
            return Err(unknown(name, snapshot.catalogs().all()?));
        }
        match record_mode {
            RecordMode::Add => row.is_none(),
            RecordMode::Fetch(_) => row.is_none_or(|row| row.revision.is_none()),
        }
    };
    host.tree().ensure_dir(&rule::catalogs_dir(home))?;
    let store = rule::catalog_store(home, name);
    #[cfg(feature = "test-support")]
    host.catalog_fetch_checkpoint();
    let fetched = fetch_into(host, name, &store, url)
        .and_then(|revision| Ok((data::read(host, &store, &revision, origin)?, revision)));
    let (contents, revision) = match fetched {
        Ok(fetched) => fetched,
        Err(err) => {
            if fresh {
                host.tree().remove_tree(&store)?;
            }
            return Err(err);
        }
    };
    let now = ctx.now();
    let row = Catalog {
        name: name.clone(),
        url: url.to_owned(),
        origin,
        revision: Some(revision.clone()),
        added_at: added_at.unwrap_or(now),
        fetched_at: Some(now),
    };
    #[cfg(feature = "test-support")]
    host.catalog_write_checkpoint();
    host.store().write(|tx| {
        let mut row = row.clone();
        let current = tx.catalogs().get(name)?;
        match record_mode {
            RecordMode::Add => {
                if let Some(current) = current {
                    if rule::git_url(&current.url) != url {
                        return Err(Error::Exists {
                            name: name.clone(),
                            url: rule::strip_credentials(rule::git_url(&current.url)),
                        }
                        .into());
                    }
                    row.added_at = current.added_at;
                }
            }
            RecordMode::Fetch(status) => match current {
                Some(current) if rule::git_url(&current.url) != rule::git_url(url) => {
                    return Err(Error::Exists {
                        name: name.clone(),
                        url: rule::strip_credentials(rule::git_url(&current.url)),
                    }
                    .into());
                }
                None if added_at.is_some() || !name.is_official() => {
                    return Err(unknown(name, tx.catalogs().all()?).into());
                }
                Some(current)
                    if Some(current.added_at) != added_at
                        || current.revision != status.revision
                        || current.fetched_at != status.fetched_at =>
                {
                    return Err(Error::Changed {
                        name: name.clone(),
                        command: host.machine().command(&format!("catalog show {name}")),
                    }
                    .into());
                }
                Some(_) | None => {}
            },
        }
        tx.catalogs().put(&row)
    })?;
    Ok((contents, revision))
}

/// Refuse an address that carries credentials, such as one stored before
/// catalog addresses were checked. The error holds the address without them.
fn refuse_credentials(url: &str) -> Result<(), Error> {
    match rule::check_url(url) {
        Some(reason) if rule::has_credentials(url) => Err(Error::UrlInvalid {
            url: rule::strip_credentials(rule::git_url(url)),
            reason,
        }),
        Some(_) | None => Ok(()),
    }
}

/// `name` is not a known catalog: the official one and the rows in `rows`.
fn unknown(name: &CatalogName, rows: Vec<Catalog>) -> Error {
    let mut known = vec![CatalogName::official().to_string()];
    known.extend(
        rows.into_iter()
            .filter(|row| !row.name.is_official())
            .map(|row| row.name.to_string()),
    );
    Error::Unknown {
        name: name.clone(),
        known,
    }
}

/// Fetch the default branch of `url` into `store`.
pub(super) fn fetch_into(
    host: &Host,
    name: &CatalogName,
    store: &Path,
    url: &str,
) -> Result<String, Error> {
    // Made here, private, before Git initializes the object store in it.
    host.tree().ensure_dir(store)?;
    host.repository()
        .fetch(store, url, None)
        .map_err(|err| Error::FetchFailed {
            names: vec![name.to_string()],
            detail: err.to_string(),
        })
}
