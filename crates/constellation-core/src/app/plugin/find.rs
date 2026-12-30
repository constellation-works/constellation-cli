//! `plugin search` and `plugin show`: read the fetched catalogs. Nothing is
//! fetched and nothing is written, except by `show --source`, which fetches
//! the pinned source into `staging/` and reads its manifest as a file.

use constellation_store::catalog::{MANIFEST_FILE, PLUGIN_ROOT, parse_manifest};
use constellation_store::contract::{CatalogName, EntryVersion, PluginEntry, PluginRef, Version};
use std::path::Path;

use super::orbit::{self, HeldPlugin, Orbit};
use super::{
    Detail, Error, NamespaceState, SearchReport, SearchRow, SourceCheck, Unsearched, rule,
};
use crate::app::catalog::{self, CatalogState, CatalogStatus};
use crate::host::Host;
use crate::next::{render_path_command, shell_quote_path};

/// Prefix of the prose refusal emitted when `ORBIT_ROOT` cannot be rendered
/// in the follow-up commands.
pub(super) const CANNOT_RENDER_PREFIX: &str = "cannot render a POSIX shell command for path ";

/// What a plugin is resolved against: its catalog as fetched, its entry,
/// and the tool on this machine.
pub(super) struct Resolved {
    /// The catalog.
    pub(super) catalog: CatalogStatus,
    /// The catalog's commit.
    pub(super) revision: String,
    /// The entry.
    pub(super) entry: PluginEntry,
    /// The tool, when installed.
    pub(super) orbit: Option<Orbit>,
}

/// Every plugin of the fetched catalogs whose name, namespace or summary
/// holds `query`.
pub(super) fn search(
    host: &Host,
    query: Option<&str>,
    only: Option<&CatalogName>,
) -> Result<SearchReport, Error> {
    let catalogs = match only {
        Some(name) => vec![catalog::fetched(host, name)?],
        None => catalog::known(host)?,
    };
    let orbit = orbit::find(host)?;
    let installed = orbit.as_ref().map(|orbit| &orbit.version);
    let platform = rule::platform(host.machine().target());
    let needle = query.map(str::to_lowercase);
    let mut results = Vec::new();
    let mut unsearched = Vec::new();
    for status in catalogs {
        let Some(contents) = &status.contents else {
            let reason = match &status.state {
                CatalogState::Unreadable(reason) => format!("its data is unreadable: {reason}"),
                CatalogState::Fetched | CatalogState::NotFetched | CatalogState::Missing => {
                    format!("it is {}", status.state.as_str())
                }
            };
            let command = status.fetch_command.clone();
            unsearched.push(Unsearched {
                catalog: status.name,
                reason,
                command,
            });
            continue;
        };
        for entry in &contents.plugins {
            if let Some(needle) = &needle
                && ![
                    entry.name.as_str(),
                    entry.namespace.as_str(),
                    &entry.summary,
                ]
                .iter()
                .any(|text| text.to_lowercase().contains(needle.as_str()))
            {
                continue;
            }
            let Some(version) = rule::choose(entry, None, installed, platform) else {
                continue;
            };
            results.push(SearchRow {
                plugin: PluginRef {
                    catalog: status.name.clone(),
                    plugin: entry.name.clone(),
                },
                origin: status.origin,
                tool: entry.tool,
                version: version.version.clone(),
                compatible: rule::compatibility(entry, version, installed, platform).compatible,
                summary: entry.summary.clone(),
            });
        }
    }
    results.sort_by(|left, right| {
        (left.origin, &left.plugin.plugin, &left.plugin.catalog).cmp(&(
            right.origin,
            &right.plugin.plugin,
            &right.plugin.catalog,
        ))
    });
    Ok(SearchReport {
        results,
        unsearched,
    })
}

/// One plugin, and with `with_source` its pinned source checked too.
pub(super) fn show(
    host: &Host,
    plugin: &PluginRef,
    wanted: Option<&Version>,
    with_source: bool,
) -> Result<Detail, Error> {
    let resolved = resolve(host, plugin)?;
    let held = match &resolved.orbit {
        Some(orbit) => Some(orbit::held(host, orbit)?),
        None => None,
    };
    let mut detail = detail(host, plugin, &resolved, wanted, held.as_deref())?;
    if with_source {
        detail.source = Some(check_source(host, &detail)?);
    }
    Ok(detail)
}

/// The catalog and entry `plugin` names, and the tool.
pub(super) fn resolve(host: &Host, plugin: &PluginRef) -> Result<Resolved, Error> {
    let status = catalog::fetched(host, &plugin.catalog)?;
    let Some(contents) = &status.contents else {
        return Err(catalog::Error::NotFetched {
            command: status.fetch_command,
            name: status.name,
        }
        .into());
    };
    let Some(entry) = catalog::entry(contents, plugin.plugin.as_str()).cloned() else {
        let file = format!("plugins/{}.toml", plugin.plugin);
        if let Some(rejected) = contents.rejected.iter().find(|entry| entry.file == file) {
            return Err(Error::EntryRejected {
                catalog: plugin.catalog.clone(),
                plugin: plugin.plugin.clone(),
                reason: rejected.reason.clone(),
            });
        }
        return Err(Error::Unknown {
            catalog: plugin.catalog.clone(),
            plugin: plugin.plugin.clone(),
        });
    };
    let revision = contents.revision.clone();
    Ok(Resolved {
        catalog: status,
        revision,
        entry,
        orbit: orbit::find(host)?,
    })
}

/// The detail of `wanted` (or the version chosen) of a resolved plugin.
/// `held` is what the tool holds, when it was asked.
pub(super) fn detail(
    host: &Host,
    plugin: &PluginRef,
    resolved: &Resolved,
    wanted: Option<&Version>,
    held: Option<&[HeldPlugin]>,
) -> Result<Detail, Error> {
    let entry = &resolved.entry;
    let installed = resolved.orbit.as_ref().map(|orbit| &orbit.version);
    let platform = rule::platform(host.machine().target());
    let version = pick(plugin, entry, wanted, installed, platform)?;
    let record = host.store().read()?.plugin_installs().get(plugin)?;
    let namespace = namespace_state(host, plugin, entry, held)?;
    let install_command = host.machine().command(&format!(
        "plugin install {plugin} --version {} --digest {} --confirm",
        version.version, version.digest
    ));
    let follow_up = |prefix: &str| {
        format!(
            "{prefix}orbit plugin show {ns}, and {prefix}orbit plugin enable {ns} with the grants you choose",
            ns = entry.namespace
        )
    };
    let then = match (host.machine().scoped(), orbit::orbit_root(host)?) {
        (true, Some(root)) => match shell_quote_path(&root) {
            Ok(root) => follow_up(&format!("ORBIT_ROOT={root} ")),
            Err(path) => follow_up_refusal(path, entry.namespace.as_str()),
        },
        _ => follow_up(""),
    };
    Ok(Detail {
        plugin: plugin.clone(),
        origin: resolved.catalog.origin,
        catalog_url: resolved.catalog.url.clone(),
        catalog_revision: resolved.revision.clone(),
        entry: entry.clone(),
        version: version.clone(),
        tool_version: installed.cloned(),
        compatibility: rule::compatibility(entry, version, installed, platform),
        namespace,
        requested: rule::describe(&version.permissions),
        installed: record,
        install_command,
        then,
        source: None,
    })
}

/// Prose follow-up refusal when an `ORBIT_ROOT` path cannot be rendered as
/// a POSIX shell word, keeping the path separate from any command (STD-05 R28).
pub(super) fn follow_up_refusal(path: &Path, namespace: &str) -> String {
    format!(
        "{CANNOT_RENDER_PREFIX}{path:?}; run orbit plugin show {namespace} and \
         orbit plugin enable {namespace} with the grants you choose after setting ORBIT_ROOT"
    )
}

/// The version meant, or `plugin_version_unknown`.
fn pick<'a>(
    plugin: &PluginRef,
    entry: &'a PluginEntry,
    wanted: Option<&Version>,
    installed: Option<&Version>,
    platform: Option<constellation_store::contract::Platform>,
) -> Result<&'a EntryVersion, Error> {
    rule::choose(entry, wanted, installed, platform).ok_or_else(|| match wanted {
        Some(wanted) => Error::VersionUnknown {
            plugin: plugin.to_string(),
            version: wanted.to_string(),
            offered: entry
                .versions
                .iter()
                .map(|version| version.version.to_string())
                .collect(),
        },
        // A checked entry offers at least one version.
        None => Error::EntryRejected {
            catalog: plugin.catalog.clone(),
            plugin: plugin.plugin.clone(),
            reason: String::from("it offers no version"),
        },
    })
}

/// Who holds `entry`'s namespace: this CLI's record for this plugin, another
/// record, or a plugin the tool holds that no record names.
fn namespace_state(
    host: &Host,
    plugin: &PluginRef,
    entry: &PluginEntry,
    held: Option<&[HeldPlugin]>,
) -> Result<NamespaceState, Error> {
    let records = host.store().read()?.plugin_installs().all()?;
    if let Some(record) = records
        .iter()
        .find(|record| record.namespace == entry.namespace && record.tool == entry.tool)
    {
        let owner = record.plugin_ref();
        return Ok(if &owner == plugin {
            NamespaceState::Installed
        } else {
            NamespaceState::Taken {
                by: owner.to_string(),
            }
        });
    }
    let Some(held) = held else {
        return Ok(NamespaceState::Unknown);
    };
    Ok(
        match held
            .iter()
            .find(|held| held.namespace == entry.namespace.as_str())
        {
            Some(held) => NamespaceState::Taken {
                by: held.source.clone().map_or_else(
                    || String::from("a plugin installed outside this CLI"),
                    |source| format!("{source}, installed outside this CLI"),
                ),
            },
            None => NamespaceState::Free,
        },
    )
}

/// Fetch the pinned source into `staging/`, write its plugin root there,
/// and compare its manifest with the entry. The staged directory is kept so
/// the tool's validate command can read it.
fn check_source(host: &Host, detail: &Detail) -> Result<SourceCheck, Error> {
    let home = host.machine().home();
    let staged = rule::staged_dir(home, &detail.plugin, &detail.version.version);
    let objects = rule::objects_dir(&staged);
    host.tree().remove_tree(&staged)?;
    host.tree().remove_tree(&objects)?;
    let fetched = catalog::fetch_source(
        host,
        &objects,
        &detail.version.source,
        &detail.version.revision,
    );
    host.tree().remove_tree(&objects)?;
    let fetched = fetched?;
    host.tree()
        .ensure_dir(staged.parent().unwrap_or_else(|| std::path::Path::new("/")))?;
    host.tree()
        .materialize(&staged.join(PLUGIN_ROOT), &fetched.files)?;
    let manifest = fetched
        .files
        .iter()
        .find(|file| file.path == MANIFEST_FILE)
        .map(|file| parse_manifest(&file.bytes));
    let (differences, unlisted, manifest_problem) = match manifest {
        Some(Ok(manifest)) => {
            let (differences, unlisted) = rule::compare(&detail.entry, &detail.version, &manifest);
            (differences, unlisted, None)
        }
        Some(Err(reason)) => (Vec::new(), Vec::new(), Some(reason.0)),
        None => (
            Vec::new(),
            Vec::new(),
            Some(format!("{PLUGIN_ROOT}/{MANIFEST_FILE} is missing")),
        ),
    };
    let matches = fetched.digest == detail.version.digest;
    let validate_command = render_path_command(
        shell_quote_path(&staged).map(|place| format!("orbit plugin validate {place} --render")),
    );
    Ok(SourceCheck {
        staged,
        digest: fetched.digest,
        matches,
        differences,
        unlisted,
        manifest_problem,
        validate_command,
    })
}
