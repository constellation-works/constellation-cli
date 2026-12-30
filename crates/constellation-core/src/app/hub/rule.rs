//! The workspace rules, pure: cycles of Hubs and of dependencies, places
//! inside a Hub, the generated block of `INDEX.md`, and the commands the
//! next steps print.

use constellation_store::contract::{Dependency, ManifestNode, Membership, Tool, WorkspaceId};
use std::path::{Component, Path, PathBuf};

use crate::app::template::{is_commit, subdir_ok};
use crate::next::{render_path_command, shell_quote, shell_quote_path};
use crate::remote::check_url;

/// The line that opens `INDEX.md`'s generated block.
pub(super) const INDEX_BEGIN: &str = "<!-- constellation:nodes:begin -->";

/// The line that closes it.
pub(super) const INDEX_END: &str = "<!-- constellation:nodes:end -->";

/// The Formation house file, relative to a workspace.
pub(super) const FORMATION_HOUSE: &str = "docs/domain/formation-house.md";

/// What the Formation house file holds when the CLI writes it.
pub(super) const FORMATION_HOUSE_TEXT: &str = "# Formation house file\n\nThis workspace's own \
     choices for Formation shifts: who staffs them, how seats are named, the lessons kept. \
     Empty until the first one is recorded.\n";

/// The ids from `hub` up through its parents, `hub` first, stopping at a
/// repeat.
fn ancestors(memberships: &[Membership], hub: &WorkspaceId) -> Vec<WorkspaceId> {
    let mut chain = vec![hub.clone()];
    let mut current = hub.clone();
    while let Some(parent) = memberships
        .iter()
        .find(|membership| membership.node_id == current)
        .map(|membership| membership.hub_id.clone())
    {
        if chain.contains(&parent) {
            break;
        }
        chain.push(parent.clone());
        current = parent;
    }
    chain
}

/// When `node` joining `hub` would make a Hub its own ancestor: the chain
/// from `node` round to itself.
pub(super) fn hub_cycle(
    memberships: &[Membership],
    node: &WorkspaceId,
    hub: &WorkspaceId,
) -> Option<Vec<WorkspaceId>> {
    let up = ancestors(memberships, hub);
    let at = up.iter().position(|id| id == node)?;
    let mut chain = vec![node.clone()];
    chain.extend(up[..=at].iter().cloned());
    Some(chain)
}

/// When `from` needing `to` would close a cycle: the chain from `from`
/// round to itself.
pub(super) fn dependency_cycle(
    dependencies: &[Dependency],
    from: &WorkspaceId,
    to: &WorkspaceId,
) -> Option<Vec<WorkspaceId>> {
    if from == to {
        return Some(vec![from.clone(), to.clone()]);
    }
    let mut stack: Vec<Vec<WorkspaceId>> = vec![vec![to.clone()]];
    let mut seen: Vec<WorkspaceId> = Vec::new();
    while let Some(path) = stack.pop() {
        let Some(last) = path.last() else { continue };
        if last == from {
            let mut chain = vec![from.clone()];
            chain.extend(path);
            return Some(chain);
        }
        if seen.contains(last) {
            continue;
        }
        seen.push(last.clone());
        for next in dependencies
            .iter()
            .filter(|dependency| &dependency.workspace_id == last)
        {
            let mut longer = path.clone();
            longer.push(next.depends_on.clone());
            stack.push(longer);
        }
    }
    None
}

/// `path` relative to `hub`, `/`-separated, when it sits inside it.
pub(super) fn inside(hub: &Path, path: &Path) -> Option<String> {
    let relative = path.strip_prefix(hub).ok()?;
    if relative.as_os_str().is_empty() {
        return None;
    }
    let parts: Vec<String> = relative
        .components()
        .map(|part| match part {
            Component::Normal(name) => Some(name.to_string_lossy().into_owned()),
            Component::Prefix(_)
            | Component::RootDir
            | Component::CurDir
            | Component::ParentDir => None,
        })
        .collect::<Option<_>>()?;
    Some(parts.join("/"))
}

/// Where a manifest entry's relative `path` sits under `hub`, when it stays
/// inside it.
pub(super) fn under(hub: &Path, relative: &str) -> Option<PathBuf> {
    let path = Path::new(relative);
    path.components()
        .all(|part| matches!(part, Component::Normal(_) | Component::CurDir))
        .then(|| hub.join(path))
}

/// The generated block of `INDEX.md` for `nodes`, markers included. Each
/// node's text goes through [`cell`], so a node fills exactly one row and no
/// text can open or close the block.
pub(super) fn index_block(nodes: &[ManifestNode]) -> String {
    let mut block = format!("{INDEX_BEGIN}\n");
    if nodes.is_empty() {
        block.push_str("No nodes yet.\n");
    } else {
        block.push_str("| Node | Where | Remote |\n|---|---|---|\n");
        for node in nodes {
            let place = node.path.as_ref().map_or_else(
                || String::from("elsewhere"),
                |path| {
                    let path = cell(path);
                    format!("[{path}]({path})")
                },
            );
            let remote = node
                .remote
                .as_deref()
                .map_or_else(|| String::from("-"), cell);
            let name = cell(node.name.as_str());
            block.push_str(&format!("| {name} | {place} | {remote} |\n"));
        }
    }
    block.push_str(INDEX_END);
    block
}

/// `text` as the content of one table cell in the generated block, on one
/// line. Table pipes, link brackets, backslashes and backquotes are
/// backslash-escaped. `<` and `>` become `&lt;` and `&gt;`: a backslash
/// escape would leave `<!--` in the file, and the end marker is matched as
/// raw bytes. Control characters become spaces. `&` is left alone, since no
/// other character a node can supply is structural.
fn cell(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '|' | '\\' | '`' | '[' | ']' | '(' | ')' => {
                out.push('\\');
                out.push(ch);
            }
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\u{2028}' | '\u{2029}' => out.push(' '),
            _ if ch.is_control() => out.push(' '),
            _ => out.push(ch),
        }
    }
    out
}

/// `text` with its generated block replaced by `block`; `None` when it has
/// no complete pair of markers. Only the block's bytes change: every other
/// byte of `text` is kept, whether or not `text` is UTF-8.
pub(super) fn splice_index(text: &[u8], block: &str) -> Option<Vec<u8>> {
    let begin = find(text, INDEX_BEGIN.as_bytes())?;
    let end_at = begin + find(&text[begin..], INDEX_END.as_bytes())?;
    let end = end_at + INDEX_END.len();
    Some([&text[..begin], block.as_bytes(), &text[end..]].concat())
}

/// The first offset at which `needle` occurs in `haystack`.
fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// A new `INDEX.md` for the Hub `name`, holding `block`.
pub(super) fn new_index(name: &str, block: &str) -> String {
    format!(
        "# {name} index\n\nThe nodes of this Hub. The list between the markers is written by the \
         `constellation` command.\n\n{block}\n"
    )
}

/// `AGENTS.md` with a line naming the Formation house file added, or
/// `None` when it names it already. Every byte of `agents` is kept, whether
/// or not it is UTF-8.
pub(super) fn name_house_file(agents: &[u8]) -> Option<Vec<u8>> {
    if find(agents, FORMATION_HOUSE.as_bytes()).is_some() {
        return None;
    }
    let mut text = agents.to_vec();
    if !text.ends_with(b"\n") {
        text.push(b'\n');
    }
    text.extend_from_slice(
        format!(
            "\n## Formation\n\nThis workspace's Formation house file is [{FORMATION_HOUSE}]({FORMATION_HOUSE}).\n"
        )
        .as_bytes(),
    );
    Some(text)
}

/// The files that count a tool's workspace step done, any one of them.
pub(super) fn done_markers(tool: Tool) -> &'static [&'static str] {
    match tool {
        Tool::Orbit => &[],
        Tool::Scribe => &[".claude/scribe-init.json", ".codex/scribe-init.json"],
        Tool::Canon => &["canon.toml"],
        Tool::Formation => &[FORMATION_HOUSE],
    }
}

/// The command that does a tool's workspace step, for the user. It runs as
/// written in a shell that reads no comments: a step that must run in the
/// workspace enters it first.
///
/// `orbit_mcp` is Orbit's `workspace init --mcp` for the registry the run
/// selects, or the unrepresentable scope path that prevented rendering it.
pub(super) fn tool_command(
    tool: Tool,
    path: &Path,
    update: &str,
    orbit_mcp: Result<&str, &Path>,
) -> String {
    let command = match tool {
        Tool::Orbit => shell_quote_path(path)
            .and_then(|place| orbit_mcp.map(|command| format!("cd {place} && {command}"))),
        Tool::Scribe => shell_quote_path(path)
            .map(|place| format!("scribe init --provider <claude-code|codex> --target {place}")),
        Tool::Canon => shell_quote_path(path).map(|place| {
            format!(
                "cd {place} && canon adopt <ids> --canon-url <url> && canon sync && canon check"
            )
        }),
        Tool::Formation => return update.to_owned(),
    };
    render_path_command(command)
}

/// Why a manifest node's `remote` is not a Git address to clone from, or
/// `None` when it is: an address `catalog add` would take.
pub(super) fn remote_problem(remote: &str) -> Option<String> {
    check_url(remote)
}

/// The operands of `template add` for a manifest's `[[template]]`, each
/// one shell-quoted, or why they cannot be written safely.
///
/// A `./` source is read relative to the Hub and may not leave it; any other
/// source must be an address or an absolute path, the revision a full commit
/// id, and the subdirectory a place inside the source. `template add`
/// accepts a UTF-8 source, including when resolved relative to the Hub.
pub(super) fn template_operands(
    hub: &Path,
    source: &str,
    revision: Option<&str>,
    subdir: Option<&str>,
) -> Result<String, String> {
    let mut source = match source.strip_prefix("./") {
        Some(relative) if relative.is_empty() || subdir_ok(relative) => hub
            .join(relative)
            .into_os_string()
            .into_string()
            .map_err(|path| format!("template add requires a UTF-8 source, found {path:?}"))?,
        Some(_) => return Err(String::from("its source leaves the Hub or is not a place")),
        None => match check_url(source) {
            Some(reason) => return Err(format!("its source is refused: {reason}")),
            None => source.to_owned(),
        },
    };
    if let Some(revision) = revision {
        if !is_commit(revision) {
            return Err(String::from("its revision is not a full commit id"));
        }
        source = format!("{source}#{revision}");
    }
    let mut operands = shell_quote(&source);
    if let Some(subdir) = subdir {
        if !subdir_ok(subdir) || subdir.starts_with('-') || subdir.chars().any(char::is_control) {
            return Err(String::from(
                "its subdirectory is not a place inside the source",
            ));
        }
        operands = format!("{operands} --subdir {}", shell_quote(subdir));
    }
    Ok(operands)
}

/// `tools` without Orbit, which every workspace uses and none lists, in
/// order and without repeats.
pub(super) fn listed_tools(tools: impl IntoIterator<Item = Tool>) -> Vec<Tool> {
    let mut out: Vec<Tool> = Vec::new();
    for tool in tools {
        if tool != Tool::Orbit && !out.contains(&tool) {
            out.push(tool);
        }
    }
    out.sort_by_key(|tool| Tool::ALL.iter().position(|known| known == tool));
    out
}
