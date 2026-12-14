//! `catalog add`: trust a publisher to describe plugins. Fetch the catalog
//! as data, check its own file, and record it under the user's name for it.
//! With `--dry-run`, fetch into scratch space instead, check every entry and
//! fetch each version's source to print the digest it should carry.

use constellation_store::catalog::entry_pins;
use constellation_store::contract::{Catalog, CatalogName, CatalogOrigin};
use std::path::Path;

use super::{AddReport, AddResult, CatalogState, DigestCheck, Error, data, rule, source};
use crate::composition::Ctx;
use crate::host::Host;

/// The scratch directory a dry run fetches into, under `staging/`.
const CHECK_DIR: &str = "catalog-check";

/// Add the catalog at `url` as `name`.
pub(super) fn add(
    ctx: &Ctx<'_>,
    name: CatalogName,
    url: &str,
    dry_run: bool,
) -> Result<AddReport, Error> {
    if name.is_official() {
        return Err(Error::NameReserved);
    }
    if let Some(reason) = rule::check_url(url) {
        return Err(Error::UrlInvalid {
            url: url.to_owned(),
            reason,
        });
    }
    let url = rule::git_url(url).to_owned();
    let host = ctx.state();
    let existing = host.store().read_before_write()?.catalogs().get(&name)?;
    if let Some(row) = &existing
        && rule::git_url(&row.url) != url
    {
        return Err(Error::Exists {
            name,
            url: row.url.clone(),
        });
    }
    if dry_run {
        return check(host, name, url);
    }
    if existing.is_some() {
        let status = super::list::show(host, &name)?;
        if let (CatalogState::Fetched, Some(contents)) = (status.state, status.contents) {
            return Ok(AddReport {
                name,
                url,
                result: AddResult::Unchanged,
                contents,
                digests: Vec::new(),
            });
        }
    }
    let home = host.machine().home();
    host.tree().ensure_dir(&rule::catalogs_dir(home))?;
    let store = rule::catalog_store(home, &name);
    let fetched = fetch_into(host, &name, &store, &url);
    let contents = match fetched.and_then(|revision| data::read(host, &store, &revision, false)) {
        Ok(contents) => contents,
        Err(err) => {
            if existing.is_none() {
                host.tree().remove_tree(&store)?;
            }
            return Err(err);
        }
    };
    let now = ctx.now();
    let row = Catalog {
        name: name.clone(),
        url: url.clone(),
        origin: CatalogOrigin::ThirdParty,
        revision: Some(contents.revision.clone()),
        added_at: existing.as_ref().map_or(now, |row| row.added_at),
        fetched_at: Some(now),
    };
    #[cfg(feature = "test-support")]
    host.catalog_write_checkpoint();
    host.store().write(|tx| {
        let mut row = row.clone();
        if let Some(current) = tx.catalogs().get(&name)? {
            if rule::git_url(&current.url) != url {
                return Err(Error::Exists {
                    name: name.clone(),
                    url: current.url,
                }
                .into());
            }
            row.added_at = current.added_at;
        }
        tx.catalogs().put(&row)
    })?;
    Ok(AddReport {
        name,
        url,
        result: AddResult::Added,
        contents,
        digests: Vec::new(),
    })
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

/// The dry run: everything `add` would check, and each version's digest,
/// fetched into scratch space that is removed again. Records nothing.
fn check(host: &Host, name: CatalogName, url: String) -> Result<AddReport, Error> {
    let scratch = source::staging_dir(host.machine().home())
        .join(CHECK_DIR)
        .join(name.as_str());
    host.tree().remove_tree(&scratch)?;
    host.tree().ensure_dir(&scratch)?;
    let result = check_in(host, &name, &url, &scratch);
    host.tree().remove_tree(&scratch)?;
    let (contents, digests) = result?;
    Ok(AddReport {
        name,
        url,
        result: AddResult::Checked,
        contents,
        digests,
    })
}

fn check_in(
    host: &Host,
    name: &CatalogName,
    url: &str,
    scratch: &Path,
) -> Result<(super::Contents, Vec<DigestCheck>), Error> {
    let store = scratch.join("catalog");
    let revision = fetch_into(host, name, &store, url)?;
    let contents = data::read(host, &store, &revision, false)?;
    let (_file, entries) = data::read_files(host, &store, &revision)?;
    let mut digests = Vec::new();
    for entry in entries {
        let pins: Vec<(String, String, String, _)> = match &entry.entry {
            Ok(plugin) => plugin
                .versions
                .iter()
                .map(|version| {
                    (
                        version.version.to_string(),
                        version.source.clone(),
                        version.revision.clone(),
                        Some(version.digest.clone()),
                    )
                })
                .collect(),
            Err(_) => entry_pins(&entry.bytes)
                .into_iter()
                .map(|pin| (pin.version, pin.source, pin.revision, None))
                .collect(),
        };
        for (index, (version, source_url, revision, listed)) in pins.into_iter().enumerate() {
            let objects = scratch
                .join("sources")
                .join(format!("{}-{index}", entry.file.replace('/', "-")));
            let computed = match rule::check_url(&source_url) {
                Some(reason) => Err(format!("its source cannot be fetched: {reason}")),
                None if !rule::is_commit(&revision) => {
                    Err(String::from("its revision is not a full commit id"))
                }
                None => source::fetch(host, &objects, &source_url, &revision)
                    .map(|fetched| fetched.digest)
                    .map_err(|err| err.to_string()),
            };
            digests.push(DigestCheck {
                file: entry.file.clone(),
                version,
                listed,
                computed,
            });
        }
    }
    Ok((contents, digests))
}
