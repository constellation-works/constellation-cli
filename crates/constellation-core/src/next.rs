//! Defines one step of the `next` list and its order; imports no sibling modules.
//!
//! What `status` tells the user or agent to do next. Each subject's app
//! contributes its own steps with a [`Rank`]; `status` merges them and
//! orders them so what unblocks the most comes first. A new subject adds
//! a rank here and its steps in its own app, and `status` one line.

/// One command to run next, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Next {
    /// The command, ready to run, or a placeholder for what only the user
    /// can choose (`<name>`).
    pub command: String,
    /// Why it comes next.
    pub why: String,
    /// Where it sorts: a lower rank unblocks more.
    pub rank: Rank,
}

impl Next {
    /// `command`, because `why`, at `rank`.
    #[must_use]
    pub fn new(rank: Rank, command: impl Into<String>, why: impl Into<String>) -> Self {
        Self {
            command: command.into(),
            why: why.into(),
            rank,
        }
    }
}

/// What a step unblocks, most first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[non_exhaustive]
pub enum Rank {
    /// The home directory: nothing else works without it.
    Home,
    /// Orbit's program: Hubs and its own setup need it.
    ToolProgram,
    /// The managed tools' links on `PATH`: a tool's own setup is a command
    /// run by the tool's name.
    Path,
    /// A tool's own first-run setup.
    ToolSetup,
    /// A plugin catalog's fetched data.
    Catalog,
    /// A workspace whose setup stopped part-way: resuming it binds Orbit
    /// and finishes.
    Workspace,
    /// A node or template a Hub's manifest lists that this machine lacks.
    Missing,
    /// A tool program a Hub can do without.
    OptionalTool,
    /// A tool's step in one workspace.
    WorkspaceTool,
    /// A new tree for the user to review and commit.
    Review,
}

/// `steps` ordered by rank, keeping each subject's own order within a rank,
/// with repeats dropped.
#[must_use]
pub fn ordered(mut steps: Vec<Next>) -> Vec<Next> {
    steps.sort_by_key(|step| step.rank);
    let mut seen: Vec<String> = Vec::new();
    steps.retain(|step| {
        let fresh = !seen.contains(&step.command);
        seen.push(step.command.clone());
        fresh
    });
    steps
}

/// `text` as one POSIX shell word: unchanged when it holds only characters
/// no shell reads specially, else in single quotes with each `'` written
/// `'\''`. A command in a step is run by the user or an agent, so a value
/// from a manifest or a listing never reaches it unquoted.
#[must_use]
pub fn shell_quote(text: &str) -> String {
    let plain = |ch: char| {
        ch.is_ascii_alphanumeric()
            || matches!(
                ch,
                '_' | '@' | '%' | '+' | '=' | ':' | ',' | '.' | '/' | '-' | '#'
            )
    };
    if !text.is_empty() && !text.starts_with('#') && text.chars().all(plain) {
        return text.to_owned();
    }
    format!("'{}'", text.replace('\'', "'\\''"))
}
