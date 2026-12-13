//! Each tool's recipe: compiled in, never fetched.

use constellation_store::contract::{Tool, Version};

/// Where every tool's releases are published.
const RELEASES: &str = "https://github.com/constellation-works";

/// What the CLI knows about one tool.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Recipe {
    /// Which tool.
    pub tool: Tool,
    /// The npm package its own install channel publishes.
    pub package: &'static str,
    /// Whether its releases carry a signed checksum list, so the CLI can
    /// install it. A tool whose releases are not signed is `not yet
    /// manageable`.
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

    /// The checksum list a release publishes.
    #[must_use]
    pub fn checksum_list(&self) -> String {
        format!("{}-checksums.txt", self.tool)
    }

    /// The release archive for `target`.
    #[must_use]
    pub fn archive(&self, target: &str) -> String {
        format!("{}-{target}.tar.gz", self.tool)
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
            signed: true,
            ready_marker: Some("config.toml"),
            first_run: "orbit init --non-interactive --machine-name <name> --task-prefix <ABC>",
            needs: &[],
            follow_ups: &["orbit workspace sync --all", "orbit clock repair"],
        },
        Tool::Canon => Recipe {
            tool,
            package: "@orbit-tools/canon",
            signed: false,
            ready_marker: None,
            first_run: "canon setup",
            needs: &[],
            follow_ups: &[],
        },
        Tool::Scribe => Recipe {
            tool,
            package: "@orbit-tools/scribe",
            signed: false,
            ready_marker: None,
            first_run: "scribe init --provider <provider> --target <project>",
            needs: &[],
            follow_ups: &[],
        },
        Tool::Formation => Recipe {
            tool,
            package: "@orbit-tools/formation",
            signed: false,
            ready_marker: Some("init.json"),
            first_run: "formation init",
            needs: &[Tool::Orbit],
            follow_ups: &[],
        },
    }
}
