//! The template rules, pure: reserved names, reading a source, what a file
//! could do after setup, filling placeholders, and links that leave a tree.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};

use super::Error;
use crate::next::shell_quote;

/// The prefix that belongs to the built-in templates.
pub(crate) const RESERVED_PREFIX: &str = "constellation-";

/// The prefix of a Git source.
pub(crate) const GIT_PREFIX: &str = "git+";

/// The most links one resolution may follow before it is read as a cycle
/// (the kernel's own bound).
const LINK_HOPS: usize = 40;

/// Where a template is read from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Source {
    /// A directory on this machine, absolute.
    Dir(PathBuf),
    /// A Git repository, and the reference to resolve, if one was named.
    Git {
        /// The address, without `git+`.
        url: String,
        /// A branch, tag or commit named after `#`.
        reference: Option<String>,
    },
}

impl Source {
    /// How the registry and the manifest write the source: the absolute
    /// directory, or `git+<url>` without the reference, which is recorded
    /// on its own. A directory must fit the registry's UTF-8 field exactly.
    pub(crate) fn recorded(&self) -> Result<String, Error> {
        match self {
            Self::Dir(dir) => dir
                .to_str()
                .map(str::to_owned)
                .ok_or_else(|| Error::SourceNotUtf8 { path: dir.clone() }),
            Self::Git { url, .. } => Ok(format!("{GIT_PREFIX}{url}")),
        }
    }
}

/// What a file could do after setup, even though nothing runs during it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Acts {
    /// A CI workflow, which a forge runs.
    pub(crate) ci_workflow: bool,
    /// An agent instruction file, which an agent reads and follows.
    pub(crate) agent_instructions: bool,
}

/// The values placeholders are filled with.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Values {
    /// `{{name}}`.
    pub(crate) name: String,
    /// `{{id}}`.
    pub(crate) id: String,
    /// `{{description}}`.
    pub(crate) description: String,
    /// `{{branch}}`.
    pub(crate) branch: String,
    /// `{{hub}}`: the Hub's name; a Hub template's own.
    pub(crate) hub: String,
}

/// A command to present, and the values it could not safely hold.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Filled {
    /// The command. A placeholder whose value is in `apart` is left in it.
    pub(crate) command: String,
    /// Each such placeholder and its value, to present beside the command.
    pub(crate) apart: Vec<(&'static str, String)>,
}

/// Whether `name` is reserved for a built-in template.
pub(crate) fn reserved(name: &str) -> bool {
    name.starts_with(RESERVED_PREFIX)
}

/// `text` as a source: `git+<url>[#<reference>]`, else a directory, made
/// absolute against `cwd` and with a leading `~/` read as `home`. `None`
/// when a relative directory is given with no directory to read it against.
pub(crate) fn parse_source(text: &str, cwd: Option<&Path>, home: Option<&Path>) -> Option<Source> {
    if let Some(rest) = text.strip_prefix(GIT_PREFIX) {
        let (url, reference) = match rest.split_once('#') {
            Some((url, reference)) if !reference.is_empty() => {
                (url.to_owned(), Some(reference.to_owned()))
            }
            Some((url, _)) => (url.to_owned(), None),
            None => (rest.to_owned(), None),
        };
        return Some(Source::Git { url, reference });
    }
    absolute(text, cwd, home).map(Source::Dir)
}

/// `text` as an absolute, normalized path: made absolute against `cwd`,
/// a leading `~/` read as `home`, `.` and `..` folded. `None` when it is
/// relative and there is nothing to read it against.
pub(crate) fn absolute(text: &str, cwd: Option<&Path>, home: Option<&Path>) -> Option<PathBuf> {
    let raw = if let Some(rest) = text.strip_prefix("~/") {
        home?.join(rest)
    } else if text == "~" {
        home?.to_path_buf()
    } else {
        let path = Path::new(text);
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            cwd?.join(path)
        }
    };
    Some(normalize(&raw))
}

/// `path` with `.` dropped and `..` folded into its parent.
pub(crate) fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            Component::Prefix(_) | Component::RootDir | Component::Normal(_) => out.push(part),
        }
    }
    out
}

/// Whether `text` is a full commit id: 40 or 64 lowercase hex characters.
pub(crate) fn is_commit(text: &str) -> bool {
    matches!(text.len(), 40 | 64)
        && text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// Whether a subdirectory names a place inside the source: relative, with
/// no `..`.
pub(crate) fn subdir_ok(subdir: &str) -> bool {
    let path = Path::new(subdir);
    !subdir.is_empty()
        && path
            .components()
            .all(|part| matches!(part, Component::Normal(_) | Component::CurDir))
}

/// The canonical spelling of an already validated source-relative
/// subdirectory. `None` names the source root.
pub(crate) fn normalize_subdir(subdir: &str) -> Option<String> {
    let mut parts = Vec::new();
    for component in Path::new(subdir).components() {
        if let Component::Normal(name) = component {
            parts.push(name.to_str()?.to_owned());
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// The first of `links` (each `(entry, target)`, `entry` relative to the
/// template's root and `/`-separated) whose resolution leaves the template.
///
/// Each target is resolved component by component against the whole set,
/// so a link that goes through another link is followed, as the filesystem
/// will follow it once the tree is on disk. A target that does not exist is
/// resolved by its spelling. A cycle, or a chain longer than the kernel
/// follows, counts as leaving (STD-05 R6).
pub(crate) fn escaping_link(links: &[(String, String)]) -> Option<&(String, String)> {
    let by_path: HashMap<&str, &str> = links
        .iter()
        .map(|(entry, target)| (entry.as_str(), target.as_str()))
        .collect();
    links
        .iter()
        .find(|(entry, target)| link_escapes(&by_path, entry, target))
}

/// Whether the link at `entry` pointing at `target` leaves the template,
/// resolving through every link in `by_path`.
fn link_escapes(by_path: &HashMap<&str, &str>, entry: &str, target: &str) -> bool {
    let mut here: Vec<String> = Path::new(entry)
        .parent()
        .map(|parent| {
            parent
                .components()
                .filter_map(|part| match part {
                    Component::Normal(name) => Some(name.to_string_lossy().into_owned()),
                    Component::CurDir
                    | Component::ParentDir
                    | Component::Prefix(_)
                    | Component::RootDir => None,
                })
                .collect()
        })
        .unwrap_or_default();
    // The components still to walk, the next one last.
    let mut pending: Vec<String> = Vec::new();
    if !push_target(&mut pending, target) {
        return true;
    }
    let mut hops = 0;
    while let Some(part) = pending.pop() {
        match part.as_str() {
            "." | "" => {}
            ".." => {
                if here.pop().is_none() {
                    return true;
                }
            }
            name => {
                here.push(name.to_owned());
                if let Some(next) = by_path.get(here.join("/").as_str()) {
                    hops += 1;
                    if hops > LINK_HOPS {
                        return true;
                    }
                    here.pop();
                    if !push_target(&mut pending, next) {
                        return true;
                    }
                }
            }
        }
    }
    false
}

/// Put the components of the relative `target` on `stack`, its first
/// component on top. `false` when it is absolute or carries a prefix.
fn push_target(stack: &mut Vec<String>, target: &str) -> bool {
    let mut parts = Vec::new();
    for part in Path::new(target).components() {
        match part {
            Component::ParentDir => parts.push(String::from("..")),
            Component::Normal(name) => parts.push(name.to_string_lossy().into_owned()),
            Component::CurDir => {}
            Component::Prefix(_) | Component::RootDir => return false,
        }
    }
    stack.extend(parts.into_iter().rev());
    true
}

/// What the file at `path` (relative, `/`-separated) could do later.
pub(crate) fn acts(path: &str) -> Acts {
    let name = path.rsplit('/').next().unwrap_or(path);
    let ci_workflow = (path.starts_with(".github/workflows/")
        && (name.ends_with(".yml") || name.ends_with(".yaml")))
        || path == ".gitlab-ci.yml"
        || path.starts_with(".circleci/")
        || path == ".travis.yml"
        || path == "azure-pipelines.yml"
        || path == "Jenkinsfile";
    let agent_instructions = matches!(
        name,
        "AGENTS.md" | "CLAUDE.md" | "GEMINI.md" | "SKILL.md" | ".cursorrules" | ".windsurfrules"
    ) || path == ".github/copilot-instructions.md"
        || path.starts_with(".cursor/rules/");
    Acts {
        ci_workflow,
        agent_instructions,
    }
}

/// `text` with every placeholder filled, and each line that held one
/// trimmed at its end, so an empty value leaves no trailing space. A value
/// is put in as it is: a placeholder it spells is not filled again.
pub(crate) fn fill(text: &str, values: &Values) -> String {
    let pairs = [
        ("{{name}}", values.name.as_str()),
        ("{{id}}", values.id.as_str()),
        ("{{description}}", values.description.as_str()),
        ("{{branch}}", values.branch.as_str()),
        ("{{hub}}", values.hub.as_str()),
    ];
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let (body, end) = match line.strip_suffix('\n') {
            Some(body) => (body, "\n"),
            None => (line, ""),
        };
        let mut rest = body;
        let mut filled = String::with_capacity(body.len());
        let mut held = false;
        // The leftmost placeholder of what is left of the template's line.
        while let Some((at, placeholder, value)) = pairs
            .iter()
            .filter_map(|&(placeholder, value)| {
                rest.find(placeholder).map(|at| (at, placeholder, value))
            })
            .min_by_key(|&(at, ..)| at)
        {
            let (before, after) = rest.split_at(at);
            filled.push_str(before);
            filled.push_str(value);
            rest = &after[placeholder.len()..];
            held = true;
        }
        filled.push_str(rest);
        out.push_str(if held { filled.trim_end() } else { &filled });
        out.push_str(end);
    }
    out
}

/// `command` for a user to run in a POSIX shell, each value in it one
/// literal word or part of one (STD-05 R28).
///
/// `{{name}}`, `{{id}}` and `{{hub}}` are validated names and ids. A
/// description or a branch is free text: it goes in as it is when no shell
/// reads any of it specially, else single-quoted. It is presented apart when
/// quoting cannot be relied on: it holds a control character, or `command`
/// holds something under which a quoted word is not read as one (quotes, a
/// backslash, a substitution, a comment or a here-document).
pub(crate) fn fill_command(command: &str, values: &Values) -> Filled {
    let takes_words = !command.contains(['\'', '"', '\\', '`', '$', '#', '<']);
    let mut safe = values.clone();
    let mut apart = Vec::new();
    for (placeholder, value, slot) in [
        (
            "{{description}}",
            &values.description,
            &mut safe.description,
        ),
        ("{{branch}}", &values.branch, &mut safe.branch),
    ] {
        let quoted = shell_quote(value);
        if quoted == *value || !command.contains(placeholder) {
            continue;
        }
        if takes_words && !value.chars().any(char::is_control) {
            *slot = quoted;
        } else if !value.is_empty() {
            placeholder.clone_into(slot);
            apart.push((placeholder, value.clone()));
        }
    }
    Filled {
        command: fill(command, &safe),
        apart,
    }
}
