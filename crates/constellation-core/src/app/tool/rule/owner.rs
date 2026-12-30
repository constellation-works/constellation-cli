//! Who owns a program the CLI did not install, from where it resolves.

use constellation_store::contract::Tool;
use std::path::Path;

use super::recipe::Recipe;
use crate::next::{one_line_command, render_path_command, shell_quote_path};

/// The channel an external program came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Owner {
    /// npm: its resolved path is under a `node_modules` folder.
    Npm,
    /// Homebrew: under a `Cellar`, `/opt/homebrew` or a Linuxbrew prefix.
    Homebrew,
    /// Cargo: under `~/.cargo/bin`.
    Cargo,
    /// The tool's own installer: under `~/.orbit/bin` or `~/.local/bin`.
    Installer,
    /// Anywhere else.
    Other,
}

impl Owner {
    /// The owner's name in output: `npm`, `homebrew`, `cargo`, `installer`,
    /// `other`.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Npm => "npm",
            Self::Homebrew => "homebrew",
            Self::Cargo => "cargo",
            Self::Installer => "installer",
            Self::Other => "other",
        }
    }

    /// The owner's own command that upgrades `recipe`'s tool, from a source
    /// this project publishes. Where only the user knows part of it, the
    /// command holds a placeholder and [`Self::upgrade_note`] says what goes
    /// there. It carries no shell comment: interactive zsh does not read one.
    #[must_use]
    pub fn upgrade_command(self, recipe: &Recipe) -> String {
        let tool = recipe.tool.name();
        match self {
            Self::Npm => format!("npm install --global {}@latest", recipe.package),
            Self::Homebrew => {
                format!("brew upgrade {}", recipe.formula.unwrap_or("<formula>"))
            }
            Self::Cargo => {
                String::from("make -C <checkout> install INSTALL_BIN_DIR=\"$HOME/.cargo/bin\"")
            }
            Self::Installer | Self::Other => match recipe.tool {
                Tool::Canon => String::from("reinstall Canon by the channel it came from"),
                Tool::Orbit | Tool::Scribe | Tool::Formation => format!("{tool} update"),
            },
        }
    }

    /// What the user has to know to run [`Self::upgrade_command`], kept
    /// outside the command; `None` when the command says it all.
    #[must_use]
    pub fn upgrade_note(self, recipe: &Recipe) -> Option<String> {
        match self {
            Self::Homebrew => recipe
                .formula
                .is_none()
                .then(|| format!("constellation-works publishes none for {}", recipe.tool)),
            Self::Cargo => Some(format!(
                "<checkout> is your clone of {}",
                recipe.repository()
            )),
            Self::Npm | Self::Installer | Self::Other => None,
        }
    }

    /// The command that removes `recipe`'s tool at `path`. A file is removed
    /// with `rm`, which works however it got there (`cargo uninstall` does
    /// not know a program that `make install` put in `~/.cargo/bin`). The
    /// path is one quoted operand after `--`, so a POSIX shell passes it
    /// literally (STD-05 R28).
    #[must_use]
    pub fn remove_command(self, recipe: &Recipe, path: &Path) -> String {
        match self {
            Self::Npm => format!("npm uninstall --global {}", recipe.package),
            Self::Homebrew => format!(
                "brew uninstall {}",
                recipe.formula.unwrap_or_else(|| recipe.tool.name())
            ),
            Self::Cargo | Self::Installer | Self::Other => one_line_command(render_path_command(
                shell_quote_path(path).map(|place| format!("rm -- {place}")),
            )),
        }
    }
}

/// Who owns the program that resolves to `resolved`, for a user whose home
/// is `user_home`.
#[must_use]
pub fn owner_of(resolved: &Path, user_home: Option<&Path>) -> Owner {
    let text = resolved.to_string_lossy();
    if text.contains("/node_modules/") {
        return Owner::Npm;
    }
    if text.contains("/Cellar/")
        || text.starts_with("/opt/homebrew/")
        || text.starts_with("/home/linuxbrew/")
        || text.starts_with("/usr/local/Homebrew/")
    {
        return Owner::Homebrew;
    }
    if let Some(home) = user_home {
        if resolved.starts_with(home.join(".cargo").join("bin")) {
            return Owner::Cargo;
        }
        if resolved.starts_with(home.join(".orbit").join("bin"))
            || resolved.starts_with(home.join(".local").join("bin"))
        {
            return Owner::Installer;
        }
    }
    Owner::Other
}
