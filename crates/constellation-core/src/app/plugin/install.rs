//! `plugin install` and `plugin upgrade`: the six steps. Check the digest
//! the user inspected; fetch the pinned source into `staging/`; compute its
//! digest and stop on a difference; refuse a build step or an incompatible
//! version; hand the verified directory to the tool; record it. The tool is
//! never called before the bytes are verified, and never asked to enable,
//! grant or build anything.

use constellation_store::catalog::{MANIFEST_FILE, PLUGIN_ROOT, parse_manifest};
use constellation_store::contract::{
    Platform, PluginInstall, PluginManifest, PluginRef, VersionRange,
};
use constellation_store::tree::TreeFile;
use std::path::Path;

use super::find::{self, Resolved};
use super::orbit::{self, HeldPlugin, Orbit};
use super::{Change, ChangeReport, ChangeResult, Detail, Error, NamespaceState, rule};
use crate::app::catalog;
use crate::app::tool;
use crate::composition::Ctx;
use crate::host::Host;
use crate::next::{render_path_command, shell_quote_path};

/// Which of the two commands runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    /// A plugin not yet installed.
    Install,
    /// A newer version of one installed.
    Upgrade,
}

/// `plugin install`.
pub(super) fn install(ctx: &Ctx<'_>, change: &Change) -> Result<ChangeReport, Error> {
    run(ctx, change, Mode::Install)
}

/// `plugin upgrade`.
pub(super) fn upgrade(ctx: &Ctx<'_>, change: &Change) -> Result<ChangeReport, Error> {
    run(ctx, change, Mode::Upgrade)
}

fn run(ctx: &Ctx<'_>, change: &Change, mode: Mode) -> Result<ChangeReport, Error> {
    let host = ctx.state();
    // This dedicated process lock covers resolution through Orbit handoff and
    // recording. It is always acquired before a registry transaction.
    let _guard = if change.confirm {
        Some(host.store().catalog_plugin_guard()?)
    } else {
        None
    };
    let plugin = &change.plugin;
    #[cfg(feature = "test-support")]
    ctx.state().checkpoint("inspect")?;
    let resolved = find::resolve(host, plugin)?;
    let record = host.store().read()?.plugin_installs().get(plugin)?;
    if mode == Mode::Upgrade && record.is_none() {
        return Err(Error::NotInstalled {
            plugin: plugin.to_string(),
            command: host.machine().command(&format!("plugin install {plugin}")),
        });
    }
    // Step 1, before the tool is asked anything: the digest the user
    // inspected is still the entry's.
    if let Some(given) = &change.digest {
        let installed = resolved.orbit.as_ref().map(|orbit| &orbit.version);
        let platform = rule::platform(host.machine().target());
        if let Some(version) = rule::choose(
            &resolved.entry,
            change.version.as_ref(),
            installed,
            platform,
        ) && given != &version.digest
        {
            return Err(Error::DigestChanged {
                plugin: format!("{plugin} {}", version.version),
                given: given.clone(),
                listed: version.digest.clone(),
            });
        }
    }
    let held = match &resolved.orbit {
        Some(orbit) => Some(orbit::held(host, orbit)?),
        None => None,
    };
    let mut detail = find::detail(
        host,
        plugin,
        &resolved,
        change.version.as_ref(),
        held.as_deref(),
    )?;
    if mode == Mode::Upgrade {
        // `plugin install` refuses a plugin that is installed at another
        // version, so an upgrade plan must print the upgrade command.
        detail.install_command = host.machine().command(&format!(
            "plugin upgrade {plugin} --version {} --digest {} --confirm",
            detail.version.version, detail.version.digest
        ));
    }
    let version = &detail.version;
    let holds = held.as_deref().map(|held| {
        held.iter()
            .any(|held| held.namespace == detail.entry.namespace.as_str())
    });
    let from = record.as_ref().map(|record| record.version.clone());
    if let Some(record) = &record {
        if record.version == version.version
            && record.digest == version.digest
            && holds != Some(false)
        {
            return Ok(report(detail, ChangeResult::Unchanged, Vec::new(), from));
        }
        if mode == Mode::Install && record.version != version.version {
            return Err(Error::Installed {
                plugin: format!("{plugin} {}", record.version),
                command: host.machine().command(&format!("plugin upgrade {plugin}")),
            });
        }
    }
    let staged = rule::staged_dir(host.machine().home(), plugin, &version.version);
    let use_upgrade = mode == Mode::Upgrade && holds == Some(true);
    let root = orbit::orbit_root(host)?;
    let scope = tool::orbit_scope(host, root.as_deref());
    let steps = steps(&detail, &staged, scope, use_upgrade);
    if !change.confirm {
        return Ok(report(detail, ChangeResult::Planned, steps, from));
    }
    if change.digest.is_none() {
        return Err(Error::DigestRequired {
            command: host.machine().command(&format!(
                "plugin show {plugin} --version {}",
                version.version
            )),
        });
    }
    let Some(orbit) = &resolved.orbit else {
        return Err(Error::ToolAbsent {
            tool: detail.entry.tool,
            command: host.machine().command("tool install orbit"),
        });
    };
    orbit::require_ready(host, orbit)?;
    if let Some(adopted) = adopt(ctx, &detail, &staged, held.as_deref(), record.is_none())? {
        return Ok(report(adopted, ChangeResult::Recorded, steps, from));
    }
    if let NamespaceState::Taken { by } = &detail.namespace {
        return Err(Error::NamespaceTaken {
            tool: detail.entry.tool,
            namespace: detail.entry.namespace.clone(),
            by: by.clone(),
        });
    }

    // Step 4, from the entry: refused before anything is fetched.
    refuse(&detail, &resolved)?;
    // Steps 2 and 3: fetch, compute the digest, and stop on a difference.
    #[cfg(feature = "test-support")]
    ctx.state().checkpoint("fetch")?;
    let files = stage(host, &detail, &staged)?;
    // Step 4 again, from the manifest the plugin itself carries.
    #[cfg(feature = "test-support")]
    ctx.state().checkpoint("manifest")?;
    let platform = rule::platform(host.machine().target());
    if let Err(err) = refuse_manifest(&detail, orbit, platform, &files) {
        host.tree().remove_tree(&staged)?;
        prune(host, &staged)?;
        return Err(err);
    }
    // Step 5: the tool installs the verified bytes.
    #[cfg(feature = "test-support")]
    ctx.state().checkpoint("handoff")?;
    let handed = if use_upgrade {
        orbit::upgrade(host, orbit, &detail.entry.namespace, &staged)
    } else {
        orbit::add(host, orbit, &staged)
    };
    host.tree().remove_tree(&staged)?;
    prune(host, &staged)?;
    handed?;
    #[cfg(feature = "test-support")]
    host.plugin_record_checkpoint();
    // Step 6: the record.
    #[cfg(feature = "test-support")]
    ctx.state().checkpoint("record")?;
    let row = row(ctx, &detail);
    host.store().write(|tx| tx.plugin_installs().put(&row))?;
    detail.installed = Some(row);
    detail.namespace = NamespaceState::Installed;
    let result = if use_upgrade {
        ChangeResult::Upgraded
    } else {
        ChangeResult::Installed
    };
    Ok(report(detail, result, steps, from))
}

/// The steps, as the plan prints them.
pub(super) fn steps(
    detail: &Detail,
    staged: &Path,
    scope: Option<&Path>,
    use_upgrade: bool,
) -> Vec<String> {
    let version = &detail.version;
    let command = render_path_command(shell_quote_path(staged).and_then(|place| {
        let args = if use_upgrade {
            format!("plugin upgrade {} {place}", detail.entry.namespace)
        } else {
            format!("plugin add {place}")
        };
        tool::try_orbit_command(scope, &args)
    }));
    let hand = if use_upgrade {
        format!("run `{command}`; Orbit disables it if it asks for more")
    } else {
        format!("run `{command}`")
    };
    vec![
        format!(
            "check the --digest you give equals the entry's {}",
            version.digest
        ),
        format!(
            "fetch {} at {} into {}",
            version.source,
            version.revision,
            staged.display()
        ),
        String::from("compute the fetched digest; on a difference delete the fetch and stop"),
        String::from("refuse it if it needs a build step or does not suit this machine"),
        hand,
        String::from("record it; it stays disabled until you enable it in Orbit with your grants"),
    ]
}

/// A report of `detail`.
pub(super) fn report(
    detail: Detail,
    result: ChangeResult,
    steps: Vec<String>,
    from: Option<constellation_store::contract::Version>,
) -> ChangeReport {
    let next = if detail.then.starts_with(find::CANNOT_RENDER_PREFIX) {
        detail.then.clone()
    } else {
        format!("then {}", detail.then)
    };
    ChangeReport {
        detail,
        result,
        steps,
        from,
        next,
    }
}

/// The record of an install Orbit finished and this CLI did not record:
/// Orbit holds the namespace from this plugin's staged directory.
fn adopt(
    ctx: &Ctx<'_>,
    detail: &Detail,
    staged: &Path,
    held: Option<&[HeldPlugin]>,
    unrecorded: bool,
) -> Result<Option<Detail>, Error> {
    let staged_text = staged.display().to_string();
    let ours = held.unwrap_or_default().iter().any(|held| {
        held.namespace == detail.entry.namespace.as_str()
            && held.version == detail.version.version.to_string()
            && held.source.as_deref() == Some(staged_text.as_str())
    });
    if !(unrecorded && ours) {
        return Ok(None);
    }
    let row = row(ctx, detail);
    ctx.state()
        .store()
        .write(|tx| tx.plugin_installs().put(&row))?;
    let mut adopted = detail.clone();
    adopted.installed = Some(row);
    adopted.namespace = NamespaceState::Installed;
    Ok(Some(adopted))
}

/// Refuse what the entry says needs a build or does not suit this machine.
fn refuse(detail: &Detail, resolved: &Resolved) -> Result<(), Error> {
    let plugin = &detail.plugin;
    let version = &detail.version.version;
    if detail.version.builds {
        return Err(Error::NeedsBuild {
            plugin: format!("{plugin} {version}"),
        });
    }
    if resolved.orbit.is_some() && detail.compatibility.compatible == Some(false) {
        return Err(Error::Incompatible {
            plugin: format!("{plugin} {version}"),
            reasons: detail.compatibility.reasons.clone(),
        });
    }
    Ok(())
}

/// Fetch the pinned source, check its digest, and write its plugin root
/// under `staged`. On a difference the fetch is deleted.
fn stage(host: &Host, detail: &Detail, staged: &Path) -> Result<Vec<TreeFile>, Error> {
    let version = &detail.version;
    let objects = rule::objects_dir(staged);
    host.tree().remove_tree(staged)?;
    host.tree().remove_tree(&objects)?;
    let fetched = catalog::fetch_source(host, &objects, &version.source, &version.revision);
    host.tree().remove_tree(&objects)?;
    let fetched = fetched?;
    #[cfg(feature = "test-support")]
    host.checkpoint("digest")?;
    if fetched.digest != version.digest {
        return Err(Error::DigestMismatch {
            plugin: format!("{} {}", detail.plugin, version.version),
            listed: version.digest.clone(),
            fetched: fetched.digest,
        });
    }
    if let Some(parent) = staged.parent() {
        host.tree().ensure_dir(parent)?;
    }
    host.tree()
        .materialize(&staged.join(PLUGIN_ROOT), &fetched.files)?;
    Ok(fetched.files)
}

/// Refuse what the plugin's own manifest says needs a build, names another
/// namespace than the entry, does not suit this Orbit or platform, or asks
/// for a permission the entry does not list. The catalog author chooses the
/// entry's digest, so the fetched manifest is checked against the entry
/// rather than trusted.
fn refuse_manifest(
    detail: &Detail,
    orbit: &Orbit,
    platform: Option<Platform>,
    files: &[TreeFile],
) -> Result<(), Error> {
    let plugin = &detail.plugin;
    let version = &detail.version.version;
    let incompatible = |reason: String| Error::Incompatible {
        plugin: format!("{plugin} {version}"),
        reasons: vec![reason],
    };
    let Some(file) = files.iter().find(|file| file.path == MANIFEST_FILE) else {
        return Err(incompatible(format!(
            "it has no {PLUGIN_ROOT}/{MANIFEST_FILE}"
        )));
    };
    let manifest: PluginManifest = parse_manifest(&file.bytes)
        .map_err(|reason| incompatible(format!("its manifest is unreadable: {}", reason.0)))?;
    if manifest.spec.build {
        return Err(Error::NeedsBuild {
            plugin: format!("{plugin} {version}"),
        });
    }
    let namespace = detail.entry.namespace.as_str();
    if manifest.metadata.name.as_deref() != Some(namespace) {
        return Err(incompatible(format!(
            "its manifest names {}, and the entry's namespace is {namespace}",
            manifest.metadata.name.as_deref().unwrap_or("no namespace")
        )));
    }
    if let Some(text) = &manifest.spec.requires.orbit {
        let range = text.parse::<VersionRange>().map_err(|_bad| {
            incompatible(format!("its manifest's orbit range {text:?} is unreadable"))
        })?;
        if !range.contains(&orbit.version) {
            return Err(incompatible(format!(
                "its manifest needs orbit {range}, and {} is installed",
                orbit.version
            )));
        }
    }
    let platforms = &manifest.spec.requires.platforms;
    if !platforms.is_empty()
        && !platform.is_some_and(|here| platforms.iter().any(|named| named == here.as_str()))
    {
        return Err(incompatible(format!(
            "its manifest runs on {} only",
            platforms.join(" and ")
        )));
    }
    let (_differences, unlisted) = rule::compare(&detail.entry, &detail.version, &manifest);
    if !unlisted.is_empty() {
        return Err(incompatible(format!(
            "its manifest asks for more than the entry lists: {}",
            unlisted.join(", ")
        )));
    }
    Ok(())
}

/// The record of `detail`'s version, verified and installed now.
fn row(ctx: &Ctx<'_>, detail: &Detail) -> PluginInstall {
    let now = ctx.now();
    let PluginRef { catalog, plugin } = detail.plugin.clone();
    PluginInstall {
        catalog,
        name: plugin,
        namespace: detail.entry.namespace.clone(),
        tool: detail.entry.tool,
        version: detail.version.version.clone(),
        source: detail.version.source.clone(),
        revision: detail.version.revision.clone(),
        digest: detail.version.digest.clone(),
        verified_at: now,
        installed_at: now,
    }
}

/// Leave other staged versions and other plugins alone.
pub(super) fn prune(host: &Host, staged: &Path) -> Result<(), Error> {
    for dir in staged.ancestors().skip(1).take(2) {
        host.tree().prune_empty(dir)?;
    }
    Ok(())
}
