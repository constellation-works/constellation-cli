//! `tool upgrade`: the install steps for a newer version of a managed
//! tool. The previous version's directory is kept for a rollback; external
//! installs are left to their owners.

use constellation_store::contract::Tool;

use super::install::{self, Mode};
use super::rule;
use super::{Error, UpgradeAction, UpgradeItem, UpgradeReport};
use crate::composition::Ctx;

/// What to upgrade.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// One tool.
    One(Tool),
    /// Every managed tool; needs `--confirm` to act.
    All,
}

/// Upgrade one tool, or plan or apply `--all`.
pub(super) fn upgrade(
    ctx: &Ctx<'_>,
    target: Target,
    confirm: bool,
    mode: Mode,
) -> Result<UpgradeReport, Error> {
    match target {
        Target::One(tool) => {
            let item = upgrade_one(ctx, tool, mode)?;
            Ok(UpgradeReport {
                applied: mode == Mode::Apply,
                items: vec![item],
            })
        }
        Target::All => {
            let apply = confirm && mode == Mode::Apply;
            let mode = if apply { Mode::Apply } else { Mode::Plan };
            let mut items = Vec::new();
            for tool in Tool::ALL {
                items.push(plan_or_apply_all(ctx, tool, mode)?);
            }
            Ok(UpgradeReport {
                applied: apply,
                items,
            })
        }
    }
}

/// One named tool: it must be a managed install, unaltered.
fn upgrade_one(ctx: &Ctx<'_>, tool: Tool, mode: Mode) -> Result<UpgradeItem, Error> {
    let _guard = super::mutation_guard(ctx, tool, mode)?;
    upgrade_one_locked(ctx, tool, mode)
}

fn upgrade_one_locked(ctx: &Ctx<'_>, tool: Tool, mode: Mode) -> Result<UpgradeItem, Error> {
    let host = ctx.state();
    let recipe = rule::recipe(tool);
    let target = install::manageable(host, &recipe)?;
    super::ensure_managed_dirs(host)?;
    let status = super::probe::probe(host, tool)?;
    let Some(managed) = status.managed.clone() else {
        install::refuse_unowned(host, &recipe, &status)?;
        return Err(Error::NotInstalled { tool });
    };
    install::refuse_unowned(host, &recipe, &status)?;
    let latest = install::latest(host, &recipe)?;
    if latest <= managed.version {
        let report = install::put_version(ctx, &recipe, target, &status, &managed.version, mode)?;
        let action = if mode == Mode::Plan {
            if install::completions_stale(host, tool, &managed.path)? {
                UpgradeAction::WouldReconcileCompletions
            } else {
                UpgradeAction::Unchanged
            }
        } else {
            UpgradeAction::Unchanged
        };
        let mut unchanged = item(tool, Some(managed.version.to_string()), None, action);
        unchanged.kept = report.kept;
        unchanged.completions = report.completions;
        return Ok(unchanged);
    }
    let report = install::put_version(ctx, &recipe, target, &status, &latest, mode)?;
    let action = if mode == Mode::Apply {
        UpgradeAction::Upgraded
    } else {
        UpgradeAction::WouldUpgrade
    };
    let mut done = item(
        tool,
        Some(managed.version.to_string()),
        Some(report.version.to_string()),
        action,
    );
    done.follow_ups = recipe
        .follow_ups
        .iter()
        .map(|line| (*line).to_owned())
        .collect();
    done.kept = report.kept;
    done.completions = report.completions;
    Ok(done)
}

/// One tool of `--all`: a managed one is upgraded or planned; an external,
/// absent or unmanageable one is listed and skipped.
fn plan_or_apply_all(ctx: &Ctx<'_>, tool: Tool, mode: Mode) -> Result<UpgradeItem, Error> {
    let _guard = super::mutation_guard(ctx, tool, mode)?;
    let host = ctx.state();
    let recipe = rule::recipe(tool);
    super::ensure_managed_dirs(host)?;
    let status = super::probe::probe(host, tool)?;
    let version = status.version.as_ref().map(ToString::to_string);
    if status.managed.is_none() {
        let action = match super::probe::first_external(&status) {
            Some((_, owner)) => UpgradeAction::SkippedExternal {
                owner: owner.as_str(),
                command: owner.upgrade_command(&recipe),
                note: owner.upgrade_note(&recipe),
            },
            None => UpgradeAction::SkippedAbsent,
        };
        return Ok(item(tool, version, None, action));
    }
    upgrade_one_locked(ctx, tool, mode)
}

/// An item with no follow-ups.
fn item(
    tool: Tool,
    from: Option<String>,
    to: Option<String>,
    action: UpgradeAction,
) -> UpgradeItem {
    UpgradeItem {
        tool,
        from,
        to,
        action,
        follow_ups: Vec::new(),
        kept: Vec::new(),
        completions: None,
    }
}
