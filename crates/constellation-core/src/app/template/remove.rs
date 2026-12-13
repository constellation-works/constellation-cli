//! `template remove`: forget a registered name and delete its snapshot when
//! no other name points at it. Workspaces made from it are untouched.

use constellation_store::contract::TemplateName;

use super::register::forget;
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
        let shared = rows
            .iter()
            .any(|other| other.digest == row.digest && other.name != row.name);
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
