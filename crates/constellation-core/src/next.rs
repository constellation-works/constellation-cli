//! Defines one step of the `next` list and its order; imports no sibling modules.
//!
//! What `status` tells the user or agent to do next. Each subject's app
//! contributes its own steps with a [`Rank`]; `status` merges them and
//! orders them so what unblocks the most comes first. A new subject adds
//! a rank here and its steps in its own app, and `status` one line.

use std::path::Path;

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

/// Keep an already shell-quoted command copyable through a single-line error
/// renderer. The inner shell receives the original script, including any
/// control characters in its quoted arguments. Additional options typed
/// after the printed command are forwarded to it.
pub(crate) fn one_line_command(command: String) -> String {
    if !command.chars().any(escapes_in_error) {
        return command;
    }

    let mut encoded = String::new();
    for ch in command.chars() {
        if escapes_in_error(ch) {
            for byte in ch.encode_utf8(&mut [0; 4]).bytes() {
                encoded.push_str(&format!("\\0{byte:03o}"));
            }
        } else if ch == '\\' {
            encoded.push_str("\\\\");
        } else {
            encoded.push(ch);
        }
    }
    encoded.push_str(" \"$@\"");
    format!("sh -c \"$(printf '%b' {})\" sh", shell_quote(&encoded))
}

/// Characters escaped by the terminal's error renderer. Backticks also
/// need encoding because they delimit commands in the diagnostic.
fn escapes_in_error(ch: char) -> bool {
    ch.is_control()
        || matches!(ch, '`' | '\u{61c}' | '\u{200e}' | '\u{200f}')
        || matches!(ch, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// `path` as one POSIX shell word. A UTF-8 path is quoted as before; a path
/// that is not UTF-8 (a supported Unix spelling) keeps its exact bytes, so
/// `Path::display` never replaces a byte with U+FFFD in a command the user
/// is told to run (STD-05 R28). A path holding a NUL byte, or a non-UTF-8
/// path off Unix, is returned as unrepresentable so the caller can withhold
/// the command.
pub(crate) fn shell_quote_path(path: &Path) -> Result<String, &Path> {
    if let Some(text) = path.to_str() {
        if text.contains('\0') {
            return Err(path);
        }
        return Ok(shell_quote(text));
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;

        if path.as_os_str().as_bytes().contains(&0) {
            return Err(path);
        }
        Ok(shell_quote_non_utf8_path(path))
    }
    #[cfg(not(unix))]
    {
        Err(path)
    }
}

/// Finish a command after quoting its paths. When a path cannot be
/// represented, show its diagnostic spelling and fail without running
/// any part of the requested command.
pub(crate) fn render_path_command(command: Result<String, &Path>) -> String {
    command.unwrap_or_else(|path| {
        let message = shell_quote(&format!(
            "Cannot render a POSIX shell command for path {path:?}"
        ));
        one_line_command(format!("printf '%s\\n' {message} >&2 && false"))
    })
}

/// The non-UTF-8 spelling of `path` as one shell word: each run of valid
/// UTF-8 is shell-quoted and each invalid byte is a `printf` octal escape in
/// a command substitution, so a POSIX shell reads back the exact bytes. The
/// escapes hold only digits and backslashes, and the valid runs are quoted,
/// so no byte of the path reaches the shell unquoted.
#[cfg(unix)]
fn shell_quote_non_utf8_path(path: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;

    let bytes = path.as_os_str().as_bytes();
    let mut word = String::new();
    let mut segment_start = 0;
    let mut offset = 0;
    while offset < bytes.len() {
        let Err(error) = std::str::from_utf8(&bytes[offset..]) else {
            break;
        };
        let valid_end = offset + error.valid_up_to();
        push_shell_quoted(&mut word, &bytes[segment_start..valid_end]);
        let invalid_end = valid_end + error.error_len().unwrap_or(bytes.len() - valid_end);
        word.push_str("\"$(printf '");
        for byte in &bytes[valid_end..invalid_end] {
            word.push_str(&format!("\\{byte:03o}"));
        }
        word.push_str("')\"");
        offset = invalid_end;
        segment_start = offset;
    }
    push_shell_quoted(&mut word, &bytes[segment_start..]);
    word
}

/// Append the valid UTF-8 segment `valid` quoted as one shell word fragment.
#[cfg(unix)]
fn push_shell_quoted(word: &mut String, valid: &[u8]) {
    let Ok(text) = std::str::from_utf8(valid) else {
        return;
    };
    if !text.is_empty() {
        word.push_str(&shell_quote(text));
    }
}
