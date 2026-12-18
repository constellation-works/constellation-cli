//! What `status` reports about the home directory, and the steps it
//! suggests. Reads only: it creates and changes nothing (STD-01 R31).

use constellation_store::config::{self, CONFIG_FILE};
use constellation_store::tree::Entry;

use super::{Error, HomeState, HomeStatus, skill};
use crate::composition::Ctx;
use crate::next::{Next, Rank};

/// The most bytes `config.toml` may hold.
pub(super) const CONFIG_LIMIT: u64 = 64 * 1024;

/// The home directory's state, and the steps that would complete it.
///
/// # Errors
///
/// The registry's refusals (a damaged database, a newer format).
pub(crate) fn inspect(ctx: &Ctx<'_>) -> Result<(HomeStatus, Vec<Next>), Error> {
    let host = ctx.state();
    let machine = host.machine();
    let home = machine.home();
    let format = host.store().read()?.format();
    let mut missing = Vec::new();

    if let Some(format) = format
        && format < constellation_store::current_format()
    {
        missing.push(format!(
            "registry.db is at format {format}; init migrates it"
        ));
    }
    let config_path = home.join(CONFIG_FILE);
    match host.tree().read_file(&config_path, CONFIG_LIMIT) {
        Ok(None) => missing.push(String::from("config.toml is missing")),
        Ok(Some(text)) => {
            if let Err(err) = config::parse_config(&config_path, &text) {
                missing.push(err.to_string());
            }
        }
        Err(err) => missing.push(err.to_string()),
    }
    if host.tree().entry(&machine.bin_dir())? != Entry::Dir {
        missing.push(String::from("bin/ is missing"));
    }
    let skill_home = super::init::skill_home(host);
    let current = skill::FILES.iter().all(|(name, text)| {
        host.tree()
            .read_file(&skill_home.join(name), skill::FILE_LIMIT)
            .is_ok_and(|held| held.as_deref() == Some(text.as_bytes()))
    });
    if !current {
        missing.push(String::from(
            "the guide skill is missing or differs from this version",
        ));
    }

    let state = match format {
        None => HomeState::Absent,
        Some(_) if missing.is_empty() => HomeState::Ready,
        Some(_) => HomeState::Incomplete,
    };
    let bin_on_path = super::bin_on_path(host);
    let mut next = Vec::new();
    match state {
        HomeState::Absent => {
            let why = match host.tree().entry(home)? {
                Entry::Missing => {
                    format!("there is no home directory at {}", home.display())
                }
                Entry::File { .. } | Entry::Dir | Entry::Link { .. } | Entry::Other => {
                    format!(
                        "the home directory at {} needs initialization",
                        home.display()
                    )
                }
            };
            next.push(Next::new(Rank::Home, machine.command("init"), why));
        }
        HomeState::Incomplete => {
            next.push(Next::new(
                Rank::Home,
                machine.command("init"),
                missing.join("; "),
            ));
        }
        HomeState::Ready => {}
    }
    if !bin_on_path {
        next.push(Next::new(
            Rank::Path,
            super::path_line(host),
            format!(
                "managed tools are linked in {}, which is not on PATH; add this line to your \
                 shell profile",
                machine.bin_dir().display()
            ),
        ));
    }

    Ok((
        HomeStatus {
            path: home.to_path_buf(),
            state,
            bin_on_path,
            missing,
        },
        next,
    ))
}
