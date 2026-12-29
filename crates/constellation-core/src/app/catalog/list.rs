//! `catalog list` and `catalog show`: what each known catalog is and holds,
//! read from the registry and the fetched objects. Reads only.
//!
//! Internal lookups retain saved addresses for identity checks and fetch
//! validation. The list, listed-directory and show commands call
//! `CatalogStatus::into_report` or `ListedRow::into_report` before returning
//! their results.

use constellation_store::contract::{CatalogName, CatalogOrigin};
use constellation_store::tree::Entry;

use super::{CatalogState, CatalogStatus, Error, ListedRow, data, rule};
use crate::host::Host;
use crate::next::shell_quote;

/// Every known catalog: the official one first, then the others by name.
pub(super) fn list(host: &Host) -> Result<Vec<CatalogStatus>, Error> {
    let snapshot = host.store().read()?;
    list_in(host, &snapshot)
}

pub(super) fn list_in(
    host: &Host,
    snapshot: &constellation_store::Snapshot,
) -> Result<Vec<CatalogStatus>, Error> {
    let rows = snapshot.catalogs().all()?;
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
pub(super) fn listed(
    host: &Host,
    snapshot: &constellation_store::Snapshot,
) -> Result<Vec<ListedRow>, Error> {
    let statuses = list_in(host, snapshot)?;
    let official_name = CatalogName::official();
    let official = statuses
        .iter()
        .find(|status| status.name == official_name)
        .ok_or_else(|| Error::Unknown {
            name: official_name.clone(),
            known: statuses
                .iter()
                .map(|status| status.name.to_string())
                .collect(),
        })?;
    if official.contents.is_none() {
        return Err(Error::NotFetched {
            command: official.fetch_command.clone(),
            name: official_name,
        });
    }
    let listings = official
        .contents
        .as_ref()
        .and_then(|contents| contents.listed.as_ref())
        .map(|listed| listed.catalogs.clone())
        .unwrap_or_default();
    Ok(listings
        .into_iter()
        .map(|listing| {
            let added_as = statuses
                .iter()
                .find(|status| rule::git_url(&status.url) == rule::git_url(&listing.url))
                .map(|status| status.name.clone());
            let problem = if listing.name.is_official() {
                const RESERVED: &str = concat!(
                    "the name official belongs to the built-in catalog; ",
                    "add this one under a name of your own"
                );
                match rule::check_url(&listing.url) {
                    Some(reason) => Some(format!("{RESERVED}; {reason}")),
                    None => Some(String::from(RESERVED)),
                }
            } else {
                rule::check_url(&listing.url)
            };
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
    match data::read(host, &store, &revision, status.origin) {
        Ok(contents) => {
            status.state = CatalogState::Fetched;
            status.contents = Some(contents);
        }
        Err(err) => status.state = CatalogState::Unreadable(err.to_string()),
    }
    Ok(())
}
