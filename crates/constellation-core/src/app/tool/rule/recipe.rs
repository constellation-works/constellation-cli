//! Each tool's recipe: compiled in, never fetched.

use constellation_store::contract::{Tool, Version};

/// Where every tool's repository and releases are.
const RELEASES: &str = "https://github.com/constellation-works";

/// How a platform's executable is published.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReleaseLayout {
    /// A compressed tar archive containing the executable.
    TarGz,
    /// The executable itself.
    Binary,
}

/// What the CLI knows about one tool.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Recipe {
    /// Which tool.
    pub tool: Tool,
    /// The npm package its own install channel publishes.
    pub package: &'static str,
    /// Its formula in this project's Homebrew tap, by its full name; `None`
    /// when the tap has none.
    pub formula: Option<&'static str>,
    /// How to name and install the release asset.
    pub layout: ReleaseLayout,
    /// Whether the CLI can verify and install this tool's releases.
    pub signed: bool,
    /// The file in its home directory its first-run setup makes; `None`
    /// when the directory itself is the sign.
    pub ready_marker: Option<&'static str>,
    /// Its own first-run command, which the CLI names and never runs.
    pub first_run: &'static str,
    /// The tools it needs installed.
    pub needs: &'static [Tool],
    /// What to run after an upgrade, which the CLI prints and never runs.
    pub follow_ups: &'static [&'static str],
}

impl Recipe {
    /// Its own install command: what the user runs while the CLI cannot
    /// install it.
    #[must_use]
    pub fn own_install(&self) -> String {
        format!("npm install --global {}", self.package)
    }

    /// The address of its repository.
    #[must_use]
    pub fn repository(&self) -> String {
        format!("{RELEASES}/{}", self.tool)
    }

    /// The checksum list a release publishes.
    #[must_use]
    pub fn checksum_list(&self) -> String {
        format!("{}-checksums.txt", self.tool)
    }

    /// The release asset for `target`.
    #[must_use]
    pub fn asset(&self, target: &str) -> String {
        match self.layout {
            ReleaseLayout::TarGz => format!("{}-{target}.tar.gz", self.tool),
            ReleaseLayout::Binary => format!("{}-{target}", self.tool),
        }
    }

    /// The address of `asset` in the release `version`.
    #[must_use]
    pub fn asset_url(&self, version: &Version, asset: &str) -> String {
        format!(
            "{RELEASES}/{}/releases/download/{}/{asset}",
            self.tool,
            version.tag()
        )
    }

    /// The address that redirects to the latest release.
    #[must_use]
    pub fn latest_url(&self) -> String {
        format!("{RELEASES}/{}/releases/latest", self.tool)
    }
}

/// The recipe for `tool`.
#[must_use]
pub fn recipe(tool: Tool) -> Recipe {
    match tool {
        Tool::Orbit => Recipe {
            tool,
            package: "@orbit-tools/cli",
            formula: Some("constellation-works/tap/orbit"),
            layout: ReleaseLayout::TarGz,
            signed: true,
            ready_marker: Some("config.toml"),
            first_run: "orbit init --non-interactive --machine-name <name> --task-prefix <ABC>",
            needs: &[],
            follow_ups: &["orbit workspace sync --all", "orbit clock repair"],
        },
        Tool::Canon => Recipe {
            tool,
            package: "@orbit-tools/canon",
            formula: None,
            layout: ReleaseLayout::Binary,
            signed: true,
            ready_marker: None,
            first_run: "canon setup",
            needs: &[],
            follow_ups: &[],
        },
        Tool::Scribe => Recipe {
            tool,
            package: "@orbit-tools/scribe",
            formula: None,
            layout: ReleaseLayout::Binary,
            signed: true,
            ready_marker: None,
            first_run: "scribe init --provider <provider> --target <project>",
            needs: &[],
            follow_ups: &[],
        },
        Tool::Formation => Recipe {
            tool,
            package: "@orbit-tools/formation",
            formula: None,
            layout: ReleaseLayout::Binary,
            signed: true,
            ready_marker: Some("init.json"),
            first_run: "formation init",
            needs: &[Tool::Orbit],
            follow_ups: &[],
        },
    }
}
