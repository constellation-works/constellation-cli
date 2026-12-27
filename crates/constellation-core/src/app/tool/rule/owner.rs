//! Who owns a program the CLI did not install, from where it resolves.

use constellation_store::contract::Tool;
use std::path::Path;

use super::recipe::Recipe;
use crate::next::shell_quote;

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
    /// this project publishes. Where it publishes none, the command leaves the
    /// name to the user and says so after `#`.
    #[must_use]
    pub fn upgrade_command(self, recipe: &Recipe) -> String {
        let tool = recipe.tool.name();
        match self {
            Self::Npm => format!("npm install --global {}@latest", recipe.package),
            Self::Homebrew => match recipe.formula {
                Some(formula) => format!("brew upgrade {formula}"),
                None => format!(
                    "brew upgrade <formula>    # constellation-works publishes none for {tool}"
                ),
            },
            Self::Cargo => format!(
                "make install INSTALL_BIN_DIR=\"$HOME/.cargo/bin\"    # in your checkout of {}",
                recipe.repository()
            ),
            Self::Installer | Self::Other => match recipe.tool {
                Tool::Canon => String::from("reinstall Canon by the channel it came from"),
                Tool::Orbit | Tool::Scribe | Tool::Formation => format!("{tool} update"),
            },
        }
    }

    /// The owner's own command that removes `recipe`'s tool at `path`. A
    /// file path is one quoted operand after `--`, so a POSIX shell passes it
    /// literally (STD-05 R28).
    #[must_use]
    pub fn remove_command(self, recipe: &Recipe, path: &Path) -> String {
        let tool = recipe.tool.name();
        match self {
            Self::Npm => format!("npm uninstall --global {}", recipe.package),
            Self::Homebrew => format!("brew uninstall {tool}"),
            Self::Cargo => format!("cargo uninstall {tool}"),
            Self::Installer | Self::Other => {
                format!("rm -- {}", shell_quote(&path.display().to_string()))
            }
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
