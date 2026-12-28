//! `tool install`: put a signed release binary under the home directory,
//! verified before it is ever run, then point `bin/<tool>` at it.
//!
//! If a step fails before the link switch succeeds, the previous version
//! remains active. A later failure while recording the installation,
//! pruning old versions, or writing completion scripts is reported but
//! leaves the new version linked; rerun `tool upgrade <tool>` to reconcile
//! completions with the active version.

use constellation_store::contract::{Receipt, Tool, ToolInstall, Version};
use constellation_store::digest;
use constellation_store::receipt::{self, RECEIPT_FILE};
use constellation_store::tree::{Entry, TreeFile};
use constellation_system::Call;
use constellation_system::release;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::probe::{self, PROBE_DEADLINE};
use super::rule::{self, Recipe, ReleaseLayout};
use super::{CompletionsResult, Error, InstallReport, InstallResult, ToolStatus};
use crate::app::home::Shell;
use crate::composition::Ctx;
use crate::host::Host;

/// How long one download may take.
const DOWNLOAD_DEADLINE: Duration = Duration::from_secs(300);

/// The most bytes one download may hold.
const DOWNLOAD_LIMIT: usize = 256 * 1024 * 1024;

/// The most bytes a checksum list or signature may hold.
const SMALL_LIMIT: usize = 1024 * 1024;

/// Whether a step acts, or only says what it would do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mode {
    Apply,
    Plan,
}

/// Install `tool` at `version`, else its latest release.
pub(super) fn install(
    ctx: &Ctx<'_>,
    tool: Tool,
    version: Option<Version>,
    mode: Mode,
) -> Result<InstallReport, Error> {
    let _guard = super::mutation_guard(ctx, tool, mode)?;
    let host = ctx.state();
    let recipe = rule::recipe(tool);
    let target = manageable(host, &recipe)?;
    let status = probe::probe(host, tool)?;
    refuse_unowned(&recipe, &status)?;
    let version = match version {
        Some(version) => version,
        None => latest(host, &recipe)?,
    };
    put_version(ctx, &recipe, target, &status, &version, mode)
}

/// The release target, or the refusal of a tool the CLI cannot install
/// here.
pub(super) fn manageable(host: &Host, recipe: &Recipe) -> Result<&'static str, Error> {
    if !recipe.signed {
        return Err(Error::NotManageable {
            tool: recipe.tool,
            command: recipe.own_install(),
        });
    }
    host.machine()
        .target()
        .ok_or(Error::NoRelease { tool: recipe.tool })
}

/// Refuse when the tool is an altered managed install, or only an external
/// one: the CLI never replaces a binary it did not install.
pub(super) fn refuse_unowned(recipe: &Recipe, status: &ToolStatus) -> Result<(), Error> {
    if let Some(managed) = &status.managed {
        if managed.altered {
            return Err(Error::Altered {
                tool: recipe.tool,
                path: managed.path.clone(),
            });
        }
        return Ok(());
    }
    if let Some((external, owner)) = probe::first_external(status) {
        return Err(Error::External {
            tool: recipe.tool,
            path: external.path.clone(),
            version: status.version.as_ref().map(ToString::to_string),
            owner: owner.as_str(),
            command: owner.upgrade_command(recipe),
        });
    }
    Ok(())
}

/// The tool's latest release, from where `releases/latest` redirects.
pub(super) fn latest(host: &Host, recipe: &Recipe) -> Result<Version, Error> {
    let url = recipe.latest_url();
    let call = curl(PROBE_DEADLINE)
        .arg("--head")
        .arg("--output")
        .arg("/dev/null")
        .arg("--write-out")
        .arg("%{url_effective}")
        .arg(&url);
    let reply = host.runner().run(&call)?;
    let effective = String::from_utf8_lossy(&reply.stdout);
    if !reply.success() {
        return Err(Error::ReleaseUnresolved {
            tool: recipe.tool,
            detail: reply.first_error_line().to_owned(),
        });
    }
    rule::latest_from_url(&effective).ok_or_else(|| Error::ReleaseUnresolved {
        tool: recipe.tool,
        detail: format!("{url} led to {effective}, which names no release"),
    })
}

/// Make `version` the one `bin/<tool>` points at: unchanged when it already
/// is, relinked when its directory holds a matching receipt (a rollback),
/// else downloaded, verified, placed, run once and recorded.
pub(super) fn put_version(
    ctx: &Ctx<'_>,
    recipe: &Recipe,
    target: &str,
    status: &ToolStatus,
    version: &Version,
    mode: Mode,
) -> Result<InstallReport, Error> {
    let host = ctx.state();
    let tool = recipe.tool;
    let dir = host
        .machine()
        .tools_dir()
        .join(tool.name())
        .join(version.to_string());
    let binary = dir.join(tool.name());
    let current = status
        .managed
        .as_ref()
        .map(|managed| managed.version.clone());
    let asset = recipe.asset(target);
    let source_url = recipe.asset_url(version, &asset);
    let mut report = InstallReport {
        tool,
        version: version.clone(),
        previous: None,
        result: InstallResult::Unchanged,
        path: binary.clone(),
        source_url: source_url.clone(),
        verified_by: None,
        first_run: (status.state != super::ToolState::Ready).then(|| recipe.first_run.to_owned()),
        follow_ups: Vec::new(),
        completions: None,
    };

    if current.as_ref() == Some(version) {
        report.verified_by = status
            .managed
            .as_ref()
            .and_then(|managed| managed.verified_by.clone());
        report.previous = status
            .managed
            .as_ref()
            .and_then(|managed| managed.previous_version.clone());
        if mode == Mode::Apply {
            super::clear_uninstall_marker(host, tool)?;
            record(ctx, recipe, &report, &binary)?;
            report.completions = Some(install_completions(host, tool, &binary)?);
        }
        return Ok(report);
    }
    report.previous = current.clone();
    let kept = probe::receipt_matches(host, &dir, &binary)?;
    report.result = match (&kept, mode) {
        (Some(_), Mode::Plan) => InstallResult::WouldRelink,
        (None, Mode::Plan) => InstallResult::WouldInstall,
        (Some(_), Mode::Apply) => InstallResult::Relinked,
        (None, Mode::Apply) => InstallResult::Installed,
    };
    if mode == Mode::Plan {
        return Ok(report);
    }

    let key = match kept {
        Some(key) => key,
        None => fetch(ctx, recipe, &asset, version, &dir, &binary)?,
    };
    report.verified_by = Some(key);
    let bin_dir = host.machine().bin_dir();
    host.tree().ensure_dir(&bin_dir)?;
    #[cfg(feature = "test-support")]
    ctx.state().checkpoint("link")?;
    host.tree().swap_link(&bin_dir.join(tool.name()), &binary)?;
    super::clear_uninstall_marker(host, tool)?;
    #[cfg(feature = "test-support")]
    ctx.state().checkpoint("registry")?;
    record(ctx, recipe, &report, &binary)?;
    #[cfg(feature = "test-support")]
    ctx.state().checkpoint("prune")?;
    prune(host, tool, version, current.as_ref())?;
    report.completions = Some(install_completions(host, tool, &binary)?);
    Ok(report)
}

/// Generate zsh, bash and fish completion scripts from `binary` and write them
/// under `<home>/completions/`, replacing any previous scripts. A tool version
/// without a `completions` command is skipped and reported, never an install
/// failure; any earlier scripts for that tool are removed so none outlive it.
pub(super) fn install_completions(
    host: &Host,
    tool: Tool,
    binary: &Path,
) -> Result<CompletionsResult, Error> {
    let mut scripts = Vec::with_capacity(Shell::ALL.len());
    for shell in Shell::ALL {
        match run_completions(host, tool, binary, shell) {
            Ok(bytes) => scripts.push((shell, bytes)),
            Err(reason) => {
                remove_completions(host, tool)?;
                return Ok(CompletionsResult::Skipped { reason });
            }
        }
    }
    let dir = host.machine().completions_dir();
    for (shell, bytes) in scripts {
        let path = shell.script_path(&dir, tool.name());
        if let Some(parent) = path.parent() {
            host.tree().ensure_dir(parent)?;
        }
        #[cfg(feature = "test-support")]
        host.checkpoint(match shell {
            Shell::Zsh => "completions-zsh",
            Shell::Bash => "completions-bash",
            Shell::Fish => "completions-fish",
        })?;
        host.tree().write_file(&path, &bytes)?;
    }
    Ok(CompletionsResult::Installed)
}

/// Whether confirming would change `tool`'s completion scripts at `binary`'s
/// version: the scripts are missing, differ from what `binary` prints, or
/// would be removed because this version has no `completions` command.
/// Read-only: it runs `binary` and reads the scripts, and writes nothing.
pub(super) fn completions_stale(host: &Host, tool: Tool, binary: &Path) -> Result<bool, Error> {
    let mut scripts = Vec::with_capacity(Shell::ALL.len());
    for shell in Shell::ALL {
        match run_completions(host, tool, binary, shell) {
            Ok(bytes) => scripts.push((shell, bytes)),
            Err(_) => {
                let dir = host.machine().completions_dir();
                for shell in Shell::ALL {
                    let path = shell.script_path(&dir, tool.name());
                    if !matches!(host.tree().entry(&path)?, Entry::Missing) {
                        return Ok(true);
                    }
                }
                return Ok(false);
            }
        }
    }
    let dir = host.machine().completions_dir();
    for (shell, expected) in &scripts {
        let path = shell.script_path(&dir, tool.name());
        match host.tree().entry(&path)? {
            Entry::Missing => return Ok(true),
            Entry::File { .. } => {
                const SCRIPT_LIMIT: u64 = 1024 * 1024;
                let actual = host.tree().read_file(&path, SCRIPT_LIMIT)?;
                if actual.as_ref() != Some(expected) {
                    return Ok(true);
                }
            }
            Entry::Dir | Entry::Link { .. } | Entry::Other => return Ok(true),
        }
    }
    Ok(false)
}

/// Remove `tool`'s completion scripts from `<home>/completions/`, if any.
pub(super) fn remove_completions(host: &Host, tool: Tool) -> Result<(), Error> {
    let dir = host.machine().completions_dir();
    for shell in Shell::ALL {
        let path = shell.script_path(&dir, tool.name());
        host.tree().remove_file(&path)?;
    }
    Ok(())
}

/// Run `<binary> completions <shell>` and return the script, or the skip
/// reason when this version lacks a `completions` command.
fn run_completions(
    host: &Host,
    tool: Tool,
    binary: &Path,
    shell: Shell,
) -> Result<Vec<u8>, String> {
    let call = Call::new(binary.as_os_str(), PROBE_DEADLINE)
        .arg("completions")
        .arg(shell.name());
    let reply = host.runner().run(&call).map_err(|err| err.to_string())?;
    if !reply.success() {
        let detail = reply.first_error_line();
        return Err(if detail.is_empty() {
            format!("{tool} has no completions command")
        } else {
            format!("{tool} has no completions command ({detail})")
        });
    }
    if reply.stdout.iter().all(u8::is_ascii_whitespace) {
        return Err(format!("{tool} produced an empty completion script"));
    }
    Ok(reply.stdout)
}

/// Download the release into `tools/<tool>/.incoming/`, verify the
/// signature and the asset's digest, place it in `dir`, run the new
/// binary once and write its receipt. Returns the id of the key that
/// verified it. A failure before placement leaves nothing; a binary that
/// will not start or reports another version is left unlinked in `dir`.
fn fetch(
    ctx: &Ctx<'_>,
    recipe: &Recipe,
    asset: &str,
    version: &Version,
    dir: &Path,
    binary: &Path,
) -> Result<String, Error> {
    let host = ctx.state();
    let tool = recipe.tool;
    let tool_dir = host.machine().tools_dir().join(tool.name());
    let incoming = tool_dir.join(".incoming");
    host.tree().remove_tree(&incoming)?;
    host.tree().ensure_dir(&incoming)?;
    if host.tree().entry(dir)? != Entry::Missing {
        // An earlier attempt that never got a receipt: start it again.
        host.tree().remove_tree(dir)?;
    }

    let verified = download_and_verify(ctx, recipe, asset, version, &incoming);
    let (key, bytes) = match verified {
        Ok(verified) => verified,
        Err(err) => {
            host.tree().remove_tree(&incoming)?;
            return Err(err);
        }
    };
    #[cfg(feature = "test-support")]
    ctx.state().checkpoint("unpack")?;
    // An uninstall marker authorizes removing the whole tool directory, which
    // this install is about to write into. Clear it first, so a marker left by
    // a finished uninstall never reaches a tree this install created.
    let placed = super::clear_uninstall_marker(host, tool)
        .and_then(|()| place(ctx, recipe, bytes, &incoming, dir));
    host.tree().remove_tree(&incoming)?;
    placed?;

    if !matches!(host.tree().entry(binary)?, Entry::File { executable: true }) {
        host.tree().remove_tree(dir)?;
        return Err(Error::BinaryMissing {
            tool,
            archive: asset.to_owned(),
        });
    }
    let reported =
        probe::run_version(host, tool, binary).map_err(|detail| Error::VersionMismatch {
            tool,
            expected: version.to_string(),
            reported: detail,
        })?;
    if reported != *version {
        return Err(Error::VersionMismatch {
            tool,
            expected: version.to_string(),
            reported: reported.to_string(),
        });
    }

    #[cfg(feature = "test-support")]
    ctx.state().checkpoint("receipt")?;
    let receipt = Receipt {
        tool,
        version: version.clone(),
        digest: host.tree().file_digest(binary)?,
        source_url: recipe.asset_url(version, asset),
        verified: String::from("signature"),
        key: key.clone(),
        verified_at: ctx.now(),
    };
    host.tree()
        .write_file(&dir.join(RECEIPT_FILE), &receipt::render_receipt(&receipt)?)?;
    Ok(key)
}

/// Put the verified asset in `dir`, which appears only once it is whole.
/// Unpacking an archive stages its own sibling; a standalone binary is
/// written under `incoming`, which the caller removes, and then renamed.
fn place(
    ctx: &Ctx<'_>,
    recipe: &Recipe,
    bytes: Vec<u8>,
    incoming: &Path,
    dir: &Path,
) -> Result<(), Error> {
    let tree = ctx.state().tree();
    match recipe.layout {
        ReleaseLayout::TarGz => {
            tree.unpack(&bytes, dir)?;
        }
        ReleaseLayout::Binary => {
            let staged = incoming.join("stage");
            tree.materialize(
                &staged,
                &[TreeFile {
                    path: recipe.tool.name().to_owned(),
                    bytes,
                    executable: true,
                }],
            )?;
            #[cfg(feature = "test-support")]
            ctx.state().checkpoint("publish")?;
            tree.publish_dir(&staged, dir)?;
        }
    }
    Ok(())
}

/// Fetch the checksum list, its signature and the asset into `incoming`,
/// and check them: the signature against the compiled-in keys, the
/// asset's SHA-256 against the list. Returns the key's id and the
/// asset's bytes.
fn download_and_verify(
    ctx: &Ctx<'_>,
    recipe: &Recipe,
    asset: &str,
    version: &Version,
    incoming: &Path,
) -> Result<(String, Vec<u8>), Error> {
    let host = ctx.state();
    let list_name = recipe.checksum_list();
    let signature_name = format!("{list_name}.sig");
    let list = download(host, &recipe.asset_url(version, &list_name), SMALL_LIMIT)?;
    host.tree().write_file(&incoming.join(&list_name), &list)?;
    let signature = download(
        host,
        &recipe.asset_url(version, &signature_name),
        SMALL_LIMIT,
    )?;
    host.tree()
        .write_file(&incoming.join(&signature_name), &signature)?;
    let bytes = download(host, &recipe.asset_url(version, asset), DOWNLOAD_LIMIT)?;
    host.tree().write_file(&incoming.join(asset), &bytes)?;

    let key =
        host.verifier()
            .verify(recipe.tool, &list_name, &list, &signature, ctx.now().date())?;
    let expected =
        release::checksum_for(&String::from_utf8_lossy(&list), asset).ok_or_else(|| {
            Error::ChecksumMissing {
                asset: asset.to_owned(),
                list: list_name.clone(),
            }
        })?;
    let actual = digest::bytes(&bytes);
    if actual.hex() != expected {
        return Err(Error::ChecksumMismatch {
            asset: asset.to_owned(),
            expected,
            actual: actual.hex().to_owned(),
        });
    }
    Ok((key, bytes))
}

/// The bytes at `url`, through `curl`.
fn download(host: &Host, url: &str, limit: usize) -> Result<Vec<u8>, Error> {
    let call = curl(DOWNLOAD_DEADLINE).arg(url).stdout_limit(limit);
    let reply = host.runner().run(&call)?;
    if !reply.success() {
        return Err(Error::Download {
            url: url.to_owned(),
            detail: reply.first_error_line().to_owned(),
        });
    }
    Ok(reply.stdout)
}

/// `curl` with no configuration file, failing on an HTTP error, HTTPS
/// only. The caller appends its own options and then the address.
fn curl(deadline: Duration) -> Call {
    Call::new("curl", deadline)
        .arg("--disable")
        .arg("--fail")
        .arg("--silent")
        .arg("--show-error")
        .arg("--location")
        .arg("--proto")
        .arg("=https")
        .arg("--proto-redir")
        .arg("=https")
        .network()
}

/// Write the registry's row for the version `report` names.
fn record(
    ctx: &Ctx<'_>,
    recipe: &Recipe,
    report: &InstallReport,
    binary: &Path,
) -> Result<(), Error> {
    let host = ctx.state();
    let digest = host.tree().file_digest(binary)?;
    let row = ToolInstall {
        tool: recipe.tool,
        version: report.version.clone(),
        path: binary.to_path_buf(),
        digest,
        source_url: report.source_url.clone(),
        verified_by: report.verified_by.clone().unwrap_or_default(),
        previous_version: report.previous.clone(),
        installed_at: ctx.now(),
    };
    let snapshot = host.store().read_before_write()?;
    let held = snapshot.tool_installs().get(recipe.tool)?;
    drop(snapshot);
    let same = held.is_some_and(|held| {
        ToolInstall {
            installed_at: row.installed_at,
            ..held
        } == row
    });
    if !same {
        host.store().write(|tx| tx.tool_installs().put(&row))?;
    }
    Ok(())
}

/// Delete every version directory but `keep` and `previous`.
fn prune(host: &Host, tool: Tool, keep: &Version, previous: Option<&Version>) -> Result<(), Error> {
    let tool_dir = host.machine().tools_dir().join(tool.name());
    for name in host.tree().list(&tool_dir)? {
        let Ok(version) = name.parse::<Version>() else {
            continue;
        };
        if version != *keep && Some(&version) != previous {
            let dir: PathBuf = tool_dir.join(&name);
            host.tree().remove_tree(&dir)?;
        }
    }
    Ok(())
}
