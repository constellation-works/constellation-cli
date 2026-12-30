//! `init`: create the home directory, or finish what an earlier run left
//! undone. Each step checks before it acts, so a second run changes nothing.

use constellation_store::config::{self, CONFIG_FILE, DEFAULT_CONFIG};
use constellation_store::contract::Config;
use constellation_store::digest;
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

/// The most bytes a changed guide file may hold and still be saved and
/// replaced.
const SAVE_LIMIT: u64 = 1024 * 1024;

/// What the folder of saved guide files adds to the guide skill's name. It
/// is beside the skill's folder, so no provider link reaches it.
const SAVED_SUFFIX: &str = ".saved";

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
        Mode::Plan => planned_write_file(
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
            Mode::Plan => {
                if let Some(parent) = path.parent() {
                    planned_dir(host, parent)?;
                }
                planned_write_file(host, &path, &entry.script, StepResult::Replaced)?
            }
        };
        steps.push(step("completions", path, step_result));
    }
    Ok(steps)
}

/// The registry, created or migrated to this build's format. A dry run
/// observes it through the strict read, which changes no file; only an apply
/// reads it as a write's own check, which may repair its sidecars.
fn registry(host: &Host, mode: Mode) -> Result<Step, Error> {
    let store = host.store();
    let before = match mode {
        Mode::Plan => store.read()?.format(),
        Mode::Apply => store.read_before_write()?.format(),
    };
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
/// inside the binary. Nothing under the skill's directory is deleted. Each
/// listed extra entry is left in place and reported `kept`; a non-directory
/// entry at a directory prefix of a shipped path has no extra-entry step, and
/// each blocked shipped file is reported `kept` with the obstruction in its
/// detail. A shipped file's differing bytes are saved before it is replaced
/// (STD-03 R29). Links into the directory from provider folders are never
/// touched.
fn write_skill(host: &Host, skill_home: &Path, mode: Mode) -> Result<Vec<Step>, Error> {
    let extra = extra_skill_entries(host, skill_home)?;
    let mut steps = Vec::new();
    for (name, text) in skill::FILES {
        steps.push(write_guide_file(
            host,
            skill_home,
            name,
            text.as_bytes(),
            mode,
        )?);
    }
    steps.extend(extra.into_iter().map(|path| {
        let mut kept = step("skill", path, StepResult::Kept);
        kept.detail = Some(String::from(
            "not part of this version's guide; it is left alone",
        ));
        kept
    }));
    Ok(steps)
}

/// One shipped file. It is left alone when its bytes cannot be read or
/// saved, or when something other than a file or its folders is in the way.
fn write_guide_file(
    host: &Host,
    skill_home: &Path,
    name: &str,
    bytes: &[u8],
    mode: Mode,
) -> Result<Step, Error> {
    let skills = skill_home.parent().unwrap_or(skill_home);
    let path = skill_home.join(name);
    let (result, detail) = if let Some(found) = obstruction(host, skills, &path)? {
        let detail = format!("{} is in the way; it is left alone", found.display());
        (StepResult::Kept, Some(detail))
    } else {
        match host.tree().read_file(&path, SAVE_LIMIT) {
            Ok(None) => (StepResult::Created, None),
            Ok(Some(held)) if held == bytes => (StepResult::Unchanged, None),
            Ok(Some(held)) => {
                let copy = skills.join(format!("{}{SAVED_SUFFIX}", skill::NAME)).join(
                    // Named for the bytes, so no copy ever replaces another.
                    format!("{name}.{}", digest::bytes(&held).hex()),
                );
                if save_copy(host, skills, &copy, &held, mode)? {
                    let detail = format!("the previous bytes are saved in {}", copy.display());
                    (StepResult::Replaced, Some(detail))
                } else {
                    let detail = format!(
                        "its bytes cannot be saved in {}; it is left alone",
                        copy.display()
                    );
                    (StepResult::Kept, Some(detail))
                }
            }
            Err(err) => {
                let detail = format!("it cannot be read, so it is left alone: {err}");
                (StepResult::Kept, Some(detail))
            }
        }
    };
    if mode == Mode::Apply && matches!(result, StepResult::Created | StepResult::Replaced) {
        if let Some(parent) = path.parent() {
            host.tree().ensure_dir(parent)?;
        }
        host.tree().write_file(&path, bytes)?;
    }
    let mut written = step("skill", path, result);
    written.detail = detail;
    Ok(written)
}

/// Save `held` at `copy`, or say that it can be saved. `false` when
/// something else is there.
fn save_copy(
    host: &Host,
    skills: &Path,
    copy: &Path,
    held: &[u8],
    mode: Mode,
) -> Result<bool, Error> {
    if obstruction(host, skills, copy)?.is_some() {
        return Ok(false);
    }
    let saved = match mode {
        Mode::Apply => {
            if let Some(parent) = copy.parent() {
                host.tree().ensure_dir(parent)?;
            }
            result(host.tree().create_file(copy, held)?)
        }
        Mode::Plan => planned_file(host, copy, held, StepResult::Kept)?,
    };
    Ok(saved != StepResult::Kept)
}

/// The first entry below `root` on the way to `path` that keeps a file from
/// being written there: a folder that is not a directory, or a last entry
/// that is not a regular file. A link is never followed.
fn obstruction(host: &Host, root: &Path, path: &Path) -> Result<Option<PathBuf>, Error> {
    let mut chain: Vec<&Path> = path.ancestors().take_while(|at| *at != root).collect();
    chain.reverse();
    for at in chain {
        let fits = match host.tree().entry(at)? {
            Entry::Missing => return Ok(None),
            Entry::Dir => at != path,
            Entry::File { .. } => at == path,
            Entry::Link { .. } | Entry::Other => false,
        };
        if !fits {
            return Ok(Some(at.to_path_buf()));
        }
    }
    Ok(None)
}

/// Every entry under the skill's directory that this build does not ship:
/// the user's own, or a file an older build wrote. A directory holding no
/// shipped file is one entry, and a name that is not UTF-8 is not listed.
/// When the skill's directory is itself a link or a file there is nothing
/// under it to list; `write_guide_file` keeps each shipped file in its way.
fn extra_skill_entries(host: &Host, skill_home: &Path) -> Result<Vec<PathBuf>, Error> {
    let shipped: Vec<PathBuf> = skill::FILES
        .iter()
        .map(|(name, _text)| skill_home.join(name))
        .collect();
    let mut extra = Vec::new();
    let mut pending = Vec::new();
    if host.tree().entry(skill_home)? == Entry::Dir {
        pending.push(skill_home.to_path_buf());
    }
    while let Some(dir) = pending.pop() {
        for name in host.tree().list(&dir)? {
            let path = dir.join(name);
            if shipped.contains(&path) {
                continue;
            }
            if !shipped.iter().any(|file| file.starts_with(&path)) {
                extra.push(path);
            } else if host.tree().entry(&path)? == Entry::Dir {
                pending.push(path);
            }
        }
    }
    extra.sort();
    Ok(extra)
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
            Mode::Plan => {
                planned_dir(host, &folder)?;
                match host.tree().entry(&link)? {
                    Entry::Missing => StepResult::Created,
                    Entry::Link { target } if target == skill_home => StepResult::Unchanged,
                    Entry::Link { .. } | Entry::File { .. } | Entry::Dir | Entry::Other => {
                        StepResult::Kept
                    }
                }
            }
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

/// What ensuring the directory `path` would do. Something other than a
/// directory there is refused with `path_occupied`, as apply refuses it
/// through `tree::ensure_dir`, so a dry run reports the same results as
/// apply (STD-04 R13).
fn planned_dir(host: &Host, path: &Path) -> Result<StepResult, Error> {
    Ok(match host.tree().entry(path)? {
        Entry::Missing => StepResult::Created,
        Entry::Dir => StepResult::Unchanged,
        Entry::File { .. } => return Err(occupied(path, "a file")),
        Entry::Link { .. } => return Err(occupied(path, "a link")),
        Entry::Other => return Err(occupied(path, "a special file")),
    })
}

/// The refusal of `found` at `path`, with the store's `path_occupied`
/// code and wording.
fn occupied(path: &Path, found: &'static str) -> Error {
    Error::Failed(
        constellation_store::Error::Occupied {
            path: path.to_path_buf(),
            found,
        }
        .into(),
    )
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

/// What writing `bytes` to `path` would do, refusing what apply refuses:
/// a directory, a link or a special file at `path` is `path_occupied`, as
/// `tree::create_file` and `tree::write_file` refuse it, so a dry run
/// reports the same refusal as apply (STD-04 R13) instead of mapping the
/// unreadable path to `differs`.
fn planned_write_file(
    host: &Host,
    path: &Path,
    bytes: &[u8],
    differs: StepResult,
) -> Result<StepResult, Error> {
    match host.tree().entry(path)? {
        Entry::Missing | Entry::File { .. } => {}
        Entry::Dir => return Err(occupied(path, "a directory")),
        Entry::Link { .. } => return Err(occupied(path, "a link")),
        Entry::Other => return Err(occupied(path, "a special file")),
    }
    planned_file(host, path, bytes, differs)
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
