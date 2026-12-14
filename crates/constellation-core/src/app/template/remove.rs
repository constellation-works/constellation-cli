//! `template remove`: forget a registered name and delete its snapshot when
//! no other name points at it. Workspaces made from it are untouched.

use constellation_store::contract::TemplateName;

use super::register::{forget, read_record};
use super::resolve::find_builtin;
use super::{Error, RemoveReport};
use crate::composition::Ctx;

/// Remove the registered template `name`.
pub(super) fn remove(
    ctx: &Ctx<'_>,
    name: &TemplateName,
    dry_run: bool,
) -> Result<RemoveReport, Error> {
    let host = ctx.state();
    if find_builtin(name).is_some() {
        return Err(Error::BuiltIn { name: name.clone() });
    }
    let rows = host.store().read()?.templates().all()?;
    let Some(row) = rows.iter().find(|row| &row.name == name) else {
        return Err(Error::NotFound { name: name.clone() });
    };
    if dry_run {
        let record_shared = read_record(host, &row.digest)?
            .map(|record| record.registrations)
            .unwrap_or_default()
            .iter()
            .any(|entry| entry.name != row.name);
        let row_shared = rows
            .iter()
            .any(|other| other.digest == row.digest && other.name != row.name);
        let shared = row_shared || record_shared;
        return Ok(RemoveReport {
            name: name.clone(),
            digest: row.digest.clone(),
            snapshot_removed: !shared,
            dry_run: true,
        });
    }
    host.store().write(|tx| tx.templates().delete(name))?;
    let snapshot_removed = forget(host, row)?;
    Ok(RemoveReport {
        name: name.clone(),
        digest: row.digest.clone(),
        snapshot_removed,
        dry_run: false,
    })
}
