//! `init`: create the home directory, or finish what an earlier run left
//! undone. Each step checks before it acts, so a second run reports every
//! step `unchanged` and writes nothing new.

use constellation_store::config::{self, CONFIG_FILE, DEFAULT_CONFIG};
use constellation_store::contract::Config;
use constellation_store::tree::{Change, Entry};
use std::path::{Path, PathBuf};

use super::{CompletionScript, Error, InitReport, Step, StepResult, skill};
use crate::composition::Ctx;
use crate::host::{APP, CLAUDE_CONFIG_DIR, CODEX_HOME, Host};

/// The directories `init` makes under the home directory.
const DIRECTORIES: &[&str] = &[
    "bin",
    "tools",
    "templates",
    "catalogs",
    "staging",
    "completions",
];

/// The most bytes `config.toml` may hold.
const CONFIG_LIMIT: u64 = 64 * 1024;

/// Whether a step acts, or only says what it would do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Apply,
    Plan,
}

/// Run every step of `init` in order, or plan them.
pub(super) fn init(
    ctx: &Ctx<'_>,
    skill_dir: Option<&Path>,
    completions: &[CompletionScript],
    dry_run: bool,
) -> Result<InitReport, Error> {
    let host = ctx.state();
    let mode = if dry_run { Mode::Plan } else { Mode::Apply };
    let home = host.machine().home().to_path_buf();
    let mut steps = vec![registry(host, mode)?];

    for name in DIRECTORIES {
        let path = home.join(name);
        let result = match mode {
            Mode::Apply => result(host.tree().ensure_dir(&path)?),
            Mode::Plan => planned_dir(host, &path)?,
        };
        steps.push(step("directory", path, result));
    }

    let config_path = home.join(CONFIG_FILE);
    let config_result = match mode {
        Mode::Apply => result(
            host.tree()
                .create_file(&config_path, DEFAULT_CONFIG.as_bytes())?,
        ),
        Mode::Plan => planned_file(
            host,
            &config_path,
            DEFAULT_CONFIG.as_bytes(),
            StepResult::Kept,
        )?,
    };
    steps.push(step("config", config_path.clone(), config_result));
    let config = read_config(host, &config_path)?;

    let skill_home = skill_home(host);
    steps.extend(write_skill(host, &skill_home, mode)?);
    steps.extend(link_skill(host, &config, &skill_home, skill_dir, mode)?);
    steps.extend(write_completions(host, completions, mode)?);

    Ok(InitReport {
        home,
        dry_run,
        steps,
        path_line: super::path_line(host),
        bin_on_path: super::bin_on_path(host),
    })
}

/// `<home>/skills/constellation-guide`.
pub(super) fn skill_home(host: &Host) -> PathBuf {
    host.machine().home().join("skills").join(skill::NAME)
}

/// Write this CLI's own shell completion scripts under `<home>/completions/`,
/// replacing previous copies when they differ and leaving other tools' scripts
/// untouched.
fn write_completions(
    host: &Host,
    completions: &[CompletionScript],
    mode: Mode,
) -> Result<Vec<Step>, Error> {
    let dir = host.machine().completions_dir();
    let mut steps = Vec::with_capacity(completions.len());
    for entry in completions {
        let path = entry.shell.script_path(&dir, APP);
        let step_result = match mode {
            Mode::Apply => {
                if let Some(parent) = path.parent() {
                    host.tree().ensure_dir(parent)?;
                }
                result(host.tree().write_file(&path, &entry.script)?)
            }
            Mode::Plan => planned_file(host, &path, &entry.script, StepResult::Replaced)?,
        };
        steps.push(step("completions", path, step_result));
    }
    Ok(steps)
}

/// The registry, created or migrated to this build's format.
fn registry(host: &Host, mode: Mode) -> Result<Step, Error> {
    let store = host.store();
    let before = store.read_before_write()?.format();
    let current = constellation_store::current_format();
    let result = match (mode, before) {
        (Mode::Plan, None) => StepResult::Created,
        (Mode::Plan, Some(format)) if format < current => StepResult::Migrated,
        (Mode::Plan, Some(_)) => StepResult::Unchanged,
        (Mode::Apply, _) => {
            store.write(|_tx| Ok(()))?;
            match before {
                None => StepResult::Created,
                Some(format) if format < current => StepResult::Migrated,
                Some(_) => StepResult::Unchanged,
            }
        }
    };
    Ok(step("registry", store.path(), result))
}

/// The user's choices: the file as written, or the defaults when a dry run
/// found none.
fn read_config(host: &Host, path: &Path) -> Result<Config, Error> {
    match host.tree().read_file(path, CONFIG_LIMIT)? {
        Some(text) => Ok(config::parse_config(path, &text)?),
        None => Ok(Config::default()),
    }
}

/// The guide skill's files, each written when it differs from the copy
/// inside the binary. Anything else under the skill's directory is a file
/// an older binary shipped: the directory is the CLI's own, so it is
/// cleared and written again, and each such entry is reported `removed`.
/// Links into it from provider folders are never touched.
fn write_skill(host: &Host, skill_home: &Path, mode: Mode) -> Result<Vec<Step>, Error> {
    let stale = stale_skill_entries(host, skill_home)?;
    let mut planned = Vec::new();
    for (name, text) in skill::FILES {
        let path = skill_home.join(name);
        let before = planned_file(host, &path, text.as_bytes(), StepResult::Replaced)?;
        planned.push((path, *text, before));
    }
    if mode == Mode::Apply && !stale.is_empty() {
        host.tree().remove_tree(skill_home)?;
    }
    let mut steps = Vec::new();
    for (path, text, before) in planned {
        let result = match mode {
            Mode::Apply => {
                if let Some(parent) = path.parent() {
                    host.tree().ensure_dir(parent)?;
                }
                let written = result(host.tree().write_file(&path, text.as_bytes())?);
                // After a clear every file is new; report what it was
                // against the directory as found.
                if stale.is_empty() { written } else { before }
            }
            Mode::Plan => before,
        };
        steps.push(step("skill", path, result));
    }
    steps.extend(
        stale
            .into_iter()
            .map(|path| step("skill", path, StepResult::Removed)),
    );
    Ok(steps)
}

/// Every entry under the skill's directory that this build does not ship:
/// a file of another name, a directory holding no shipped file, a link.
fn stale_skill_entries(host: &Host, skill_home: &Path) -> Result<Vec<PathBuf>, Error> {
    let shipped: Vec<PathBuf> = skill::FILES
        .iter()
        .map(|(name, _text)| skill_home.join(name))
        .collect();
    let mut stale = Vec::new();
    let mut pending = vec![skill_home.to_path_buf()];
    while let Some(dir) = pending.pop() {
        for name in host.tree().list(&dir)? {
            let path = dir.join(name);
            let is_shipped = shipped.contains(&path);
            let holds_shipped = shipped
                .iter()
                .any(|file| file != &path && file.starts_with(&path));
            match host.tree().entry(&path)? {
                Entry::Dir if holds_shipped => pending.push(path),
                Entry::File { .. } if is_shipped => {}
                Entry::Missing => {}
                Entry::Dir | Entry::File { .. } | Entry::Link { .. } | Entry::Other => {
                    stale.push(path);
                }
            }
        }
    }
    stale.sort();
    Ok(stale)
}

/// The links to the guide skill: in `--skill-dir`, and in each detected
/// provider's skills folder unless the run is scoped or the config says no.
fn link_skill(
    host: &Host,
    config: &Config,
    skill_home: &Path,
    skill_dir: Option<&Path>,
    mode: Mode,
) -> Result<Vec<Step>, Error> {
    let mut folders: Vec<PathBuf> = skill_dir.map(Path::to_path_buf).into_iter().collect();
    let mut skipped = None;
    if host.machine().scoped() {
        if skill_dir.is_none() {
            skipped = Some("a scoped run links only into --skill-dir <dir>");
        }
    } else if !config.skill.link {
        skipped = Some("config.toml sets [skill] link = false");
    } else {
        let found = provider_folders(host)?;
        if found.is_empty() && skill_dir.is_none() {
            skipped = Some("no provider folder was found (~/.claude, ~/.codex)");
        }
        folders.extend(found);
    }

    let mut steps = Vec::new();
    if let Some(reason) = skipped {
        let mut skip = step("link", skill_home.to_path_buf(), StepResult::Skipped);
        skip.detail = Some(reason.to_owned());
        steps.push(skip);
    }
    for folder in folders {
        let link = folder.join(skill::NAME);
        let result = match mode {
            Mode::Apply => {
                host.tree().ensure_dir(&folder)?;
                result(host.tree().link(&link, skill_home)?)
            }
            Mode::Plan => match host.tree().entry(&link)? {
                Entry::Missing => StepResult::Created,
                Entry::Link { target } if target == skill_home => StepResult::Unchanged,
                Entry::Link { .. } | Entry::File { .. } | Entry::Dir | Entry::Other => {
                    StepResult::Kept
                }
            },
        };
        let mut linked = step("link", link, result);
        if result == StepResult::Kept {
            linked.detail = Some(String::from("something else is there; it was left alone"));
        }
        steps.push(linked);
    }
    Ok(steps)
}

/// The skills folders of the providers found on this machine: Claude
/// Code's `<CLAUDE_CONFIG_DIR or ~/.claude>/skills`, and `~/.agents/skills`
/// when Codex's folder exists.
fn provider_folders(host: &Host) -> Result<Vec<PathBuf>, Error> {
    let machine = host.machine();
    let mut folders = Vec::new();
    if let Some(claude) = machine.dir(&CLAUDE_CONFIG_DIR)
        && host.tree().entry(&claude)? == Entry::Dir
    {
        folders.push(claude.join("skills"));
    }
    if let Some(codex) = machine.dir(&CODEX_HOME)
        && host.tree().entry(&codex)? == Entry::Dir
        && let Some(user_home) = machine.user_home()
    {
        folders.push(user_home.join(".agents").join("skills"));
    }
    Ok(folders)
}

/// What ensuring the directory `path` would do.
fn planned_dir(host: &Host, path: &Path) -> Result<StepResult, Error> {
    Ok(match host.tree().entry(path)? {
        Entry::Missing => StepResult::Created,
        Entry::Dir | Entry::File { .. } | Entry::Link { .. } | Entry::Other => {
            StepResult::Unchanged
        }
    })
}

/// What writing `bytes` to `path` would do: `differs` when a different file
/// is there.
fn planned_file(
    host: &Host,
    path: &Path,
    bytes: &[u8],
    differs: StepResult,
) -> Result<StepResult, Error> {
    let limit = u64::try_from(bytes.len())
        .unwrap_or(u64::MAX)
        .saturating_add(1);
    Ok(match host.tree().read_file(path, limit) {
        Ok(None) => StepResult::Created,
        Ok(Some(held)) if held == bytes => StepResult::Unchanged,
        Ok(Some(_)) | Err(_) => differs,
    })
}

/// A step's result from what the tree did.
fn result(change: Change) -> StepResult {
    match change {
        Change::Created => StepResult::Created,
        Change::Unchanged => StepResult::Unchanged,
        Change::Replaced => StepResult::Replaced,
        Change::Kept => StepResult::Kept,
        Change::Removed => StepResult::Replaced,
    }
}

/// A step with no detail.
fn step(what: &'static str, path: PathBuf, result: StepResult) -> Step {
    Step {
        what,
        path,
        result,
        detail: None,
    }
}
