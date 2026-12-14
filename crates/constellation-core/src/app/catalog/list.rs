//! `catalog list` and `catalog show`: what each known catalog is and holds,
//! read from the registry and the fetched objects. Reads only.

use constellation_store::contract::{CatalogName, CatalogOrigin};
use constellation_store::tree::Entry;

use super::{CatalogState, CatalogStatus, Error, ListedRow, data, rule};
use crate::host::Host;
use crate::next::shell_quote;

/// Every known catalog: the official one first, then the others by name.
pub(super) fn list(host: &Host) -> Result<Vec<CatalogStatus>, Error> {
    let rows = super::rows(host)?;
    let official = CatalogName::official();
    let mut statuses = Vec::new();
    if !rows.iter().any(|row| row.name == official) {
        let fetch_command = super::fetch_command(host, &official);
        statuses.push(CatalogStatus {
            name: official,
            origin: CatalogOrigin::Official,
            url: String::from(rule::OFFICIAL_URL),
            revision: None,
            added_at: None,
            fetched_at: None,
            state: CatalogState::NotFetched,
            contents: None,
            fetch_command,
        });
    }
    for row in rows {
        let fetch_command = super::fetch_command(host, &row.name);
        let mut status = CatalogStatus {
            name: row.name,
            origin: row.origin,
            url: row.url,
            revision: row.revision,
            added_at: Some(row.added_at),
            fetched_at: row.fetched_at,
            state: CatalogState::NotFetched,
            contents: None,
            fetch_command,
        };
        read_into(host, &mut status)?;
        statuses.push(status);
    }
    statuses.sort_by_key(|status| (status.origin, status.name.clone()));
    Ok(statuses)
}

/// One known catalog.
pub(super) fn show(host: &Host, name: &CatalogName) -> Result<CatalogStatus, Error> {
    let statuses = list(host)?;
    let known = statuses
        .iter()
        .map(|status| status.name.to_string())
        .collect();
    statuses
        .into_iter()
        .find(|status| &status.name == name)
        .ok_or_else(|| Error::Unknown {
            name: name.clone(),
            known,
        })
}

/// The official catalog's directory of third-party catalogs.
pub(super) fn listed(host: &Host) -> Result<Vec<ListedRow>, Error> {
    let official = super::fetched(host, &CatalogName::official())?;
    let statuses = list(host)?;
    let listings = official
        .contents
        .and_then(|contents| contents.listed)
        .map(|listed| listed.catalogs)
        .unwrap_or_default();
    Ok(listings
        .into_iter()
        .map(|listing| {
            let added_as = statuses
                .iter()
                .find(|status| rule::git_url(&status.url) == rule::git_url(&listing.url))
                .map(|status| status.name.clone());
            let problem = rule::check_url(&listing.url);
            let command = match &problem {
                Some(_) => String::new(),
                None => host.machine().command(&format!(
                    "catalog add {} {}",
                    listing.name,
                    shell_quote(&listing.url)
                )),
            };
            ListedRow {
                listing,
                added_as,
                command,
                problem,
            }
        })
        .collect())
}

/// Read what `status`'s fetched commit holds into it.
fn read_into(host: &Host, status: &mut CatalogStatus) -> Result<(), Error> {
    let Some(revision) = status.revision.clone() else {
        return Ok(());
    };
    let store = rule::catalog_store(host.machine().home(), &status.name);
    if host.tree().entry(&store)? != Entry::Dir {
        status.state = CatalogState::Missing;
        return Ok(());
    }
    let official = status.origin == CatalogOrigin::Official;
    match data::read(host, &store, &revision, official) {
        Ok(contents) => {
            status.state = CatalogState::Fetched;
            status.contents = Some(contents);
        }
        Err(err) => status.state = CatalogState::Unreadable(err.to_string()),
    }
    Ok(())
}
