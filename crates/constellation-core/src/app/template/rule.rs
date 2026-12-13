//! The template rules, pure: reserved names, reading a source, what a file
//! could do after setup, filling placeholders, and links that leave a tree.

use std::path::{Component, Path, PathBuf};

/// The prefix that belongs to the built-in templates.
pub(crate) const RESERVED_PREFIX: &str = "constellation-";

/// The prefix of a Git source.
pub(crate) const GIT_PREFIX: &str = "git+";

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
    /// on its own.
    pub(crate) fn recorded(&self) -> String {
        match self {
            Self::Dir(dir) => dir.display().to_string(),
            Self::Git { url, .. } => format!("{GIT_PREFIX}{url}"),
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

/// Whether a link at `entry` (relative to the template's root) pointing at
/// `target` leaves the template.
pub(crate) fn link_escapes(entry: &str, target: &str) -> bool {
    let target = Path::new(target);
    if target.is_absolute() {
        return true;
    }
    let mut depth: i64 = Path::new(entry).parent().map_or(0, |parent| {
        i64::try_from(parent.components().count()).unwrap_or(i64::MAX)
    });
    for part in target.components() {
        match part {
            Component::ParentDir => depth -= 1,
            Component::Normal(_) => depth += 1,
            Component::CurDir => {}
            Component::Prefix(_) | Component::RootDir => return true,
        }
        if depth < 0 {
            return true;
        }
    }
    false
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
/// trimmed at its end, so an empty value leaves no trailing space.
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
        if pairs
            .iter()
            .any(|(placeholder, _)| body.contains(placeholder))
        {
            let mut filled = body.to_owned();
            for (placeholder, value) in pairs {
                filled = filled.replace(placeholder, value);
            }
            out.push_str(filled.trim_end());
        } else {
            out.push_str(body);
        }
        out.push_str(end);
    }
    out
}
