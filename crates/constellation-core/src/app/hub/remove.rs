//! `hub remove` and `node remove`: forget registry records. Files, each
//! workspace's own `constellation.toml` and Orbit's workspace stay, so a
//! later `register` restores the same id. A removed node also leaves its
//! Hub's manifest and `INDEX.md`.

use super::book::Book;
use super::setup::hub_manifest_unchecked;
use super::{Error, FileReport, RemoveReport, Role, file};
use crate::composition::Ctx;

/// Forget the Hub or node `text`.
pub(crate) fn remove(
    ctx: &Ctx<'_>,
    role: Role,
    text: &str,
    dry_run: bool,
) -> Result<RemoveReport, Error> {
    let host = ctx.state();
    let book = Book::read(host)?;
    let row = book.find(text).cloned().ok_or_else(|| Error::Unknown {
        text: text.to_owned(),
        known: book.names(),
    })?;
    let is_hub = book.is_hub(&row.id);
    let hub = book.hub_of(&row.id).cloned();
    let mut forgotten = Vec::new();
    let mut files: Vec<FileReport> = Vec::new();
    match role {
        Role::Hub => {
            if !is_hub {
                return Err(Error::NotAHub {
                    name: row.name.to_string(),
                    known: book.hub_names(),
                });
            }
            forgotten.push(format!("workspace {} ({})", row.name, row.id));
            let members = book.members(&row.id);
            if !members.is_empty() {
                forgotten.push(format!(
                    "memberships of {}",
                    members
                        .iter()
                        .map(|found| found.name.to_string())
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
            if let Some(binding) = book.binding(&row.id) {
                forgotten.push(format!("orbit binding {}", binding.orbit_workspace));
            }
            if !dry_run {
                host.store().write(|tx| tx.workspaces().delete(&row.id))?;
            }
        }
        Role::Node => {
            let Some(hub) = &hub else {
                if is_hub {
                    return Err(Error::NotANode {
                        name: row.name.to_string(),
                    });
                }
                forgotten.push(format!("workspace {} ({})", row.name, row.id));
                if !dry_run {
                    host.store().write(|tx| tx.workspaces().delete(&row.id))?;
                }
                return Ok(report(role, &row, forgotten, files, dry_run));
            };
            // Read the Hub manifest and validate the one this removal will
            // write before forgetting any registry record, so a malformed or
            // unreadable manifest, or credentials in an entry that stays,
            // leave the node and its membership behind for a retry. The
            // node's own legacy entry goes with it.
            let mut found = hub_manifest_unchecked(host, &book, hub)?;
            let before = found.nodes.len();
            file::drop_node(&mut found.nodes, &row.id);
            file::check_credentials(&found)?;
            forgotten.push(format!("membership in {}", hub.name));
            if is_hub {
                if !dry_run {
                    host.store().write(|tx| tx.memberships().delete(&row.id))?;
                }
            } else {
                forgotten.push(format!("workspace {} ({})", row.name, row.id));
                if let Some(binding) = book.binding(&row.id) {
                    forgotten.push(format!("orbit binding {}", binding.orbit_workspace));
                }
                if !dry_run {
                    host.store().write(|tx| tx.workspaces().delete(&row.id))?;
                }
            }
            files.extend(file::write_hub(
                host,
                &hub.path,
                &found,
                file::HubWrite::Changed(found.nodes.len() != before),
                dry_run,
            )?);
        }
    }
    Ok(report(role, &row, forgotten, files, dry_run))
}

/// The report.
fn report(
    role: Role,
    row: &constellation_store::contract::Workspace,
    forgotten: Vec<String>,
    files: Vec<FileReport>,
    dry_run: bool,
) -> RemoveReport {
    RemoveReport {
        role,
        id: row.id.clone(),
        name: row.name.clone(),
        path: row.path.clone(),
        forgotten,
        files,
        dry_run,
    }
}
