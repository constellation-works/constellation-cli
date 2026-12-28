//! `template list` and `template show`: built-in templates first, then the
//! registered ones; a directory source compared by digest, a Git source
//! only when `show --check-source` asks, since that needs the network.

use constellation_store::contract::{
    Digest, Template, TemplateKind, TemplateManifest, TemplateName,
};
use constellation_store::digest::TOOL_OWNED;
use constellation_store::tree::Entry as TreeEntry;

use super::builtin;
use super::resolve::{self, Entry, open_builtin, read_tree, snapshot_dir};
use super::rule::{self, Source};
use super::{Error, TemplateDetail, TemplateFile, TemplateInfo, TemplateOrigin};
use crate::composition::Ctx;
use crate::host::Host;

/// How `show` treats a template's source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SourceCheck {
    /// Say only what the registry and a local directory show.
    Recorded,
    /// Read the source again, a Git one over the network.
    Check,
}

/// Every template, built-in first, then registered ones by name.
pub(super) fn list(
    host: &Host,
    kind: Option<TemplateKind>,
    snapshot: &constellation_store::Snapshot,
) -> Result<Vec<TemplateInfo>, Error> {
    let wanted = |found: TemplateKind| kind.is_none_or(|kind| kind == found);
    let mut out: Vec<TemplateInfo> = builtin::ALL
        .iter()
        .filter(|found| wanted(found.kind))
        .map(builtin_info)
        .collect::<Result<_, _>>()?;
    for row in snapshot.templates().all()? {
        if wanted(row.kind) {
            let source_changed = directory_changed(host, &row)?;
            out.push(registered_info(&row, source_changed));
        }
    }
    Ok(out)
}

/// One template in detail.
pub(super) fn show(
    ctx: &Ctx<'_>,
    name: &TemplateName,
    source: SourceCheck,
) -> Result<TemplateDetail, Error> {
    let check_source = source == SourceCheck::Check;
    let host = ctx.state();
    if let Some(found) = resolve::find_builtin(name) {
        let opened = open_builtin(found)?;
        return Ok(detail(
            builtin_info(found)?,
            None,
            true,
            &opened.manifest,
            &opened.entries,
            None,
        ));
    }
    let row = host
        .store()
        .read()?
        .templates()
        .get(name)?
        .ok_or_else(|| Error::NotFound { name: name.clone() })?;
    let dir = snapshot_dir(host, &row.digest);
    let found = host.tree().tree_digest(&dir, TOOL_OWNED)?.digest;
    let verified = found == row.digest;
    let (manifest, entries) = read_tree(host, &dir)?;
    let source_changed = if check_source {
        source_moved(ctx, &row)?
    } else {
        directory_changed(host, &row)?
    };
    Ok(detail(
        registered_info(&row, source_changed),
        Some(dir),
        verified,
        &manifest.unwrap_or_default(),
        &entries,
        check_source.then_some(source_changed).flatten(),
    ))
}

/// The detail of a template from its parts.
fn detail(
    info: TemplateInfo,
    snapshot: Option<std::path::PathBuf>,
    verified: bool,
    manifest: &TemplateManifest,
    entries: &[Entry],
    source_changed: Option<bool>,
) -> TemplateDetail {
    let mut file_list = Vec::new();
    for entry in entries {
        match entry {
            Entry::Dir(_) => {}
            Entry::File {
                path, executable, ..
            } => {
                let acts = rule::acts(path);
                file_list.push(TemplateFile {
                    path: path.clone(),
                    executable: *executable,
                    link: None,
                    ci_workflow: acts.ci_workflow,
                    agent_instructions: acts.agent_instructions,
                });
            }
            Entry::Link { path, target } => file_list.push(TemplateFile {
                path: path.clone(),
                executable: false,
                link: Some(target.clone()),
                ci_workflow: false,
                agent_instructions: false,
            }),
        }
    }
    TemplateDetail {
        info,
        snapshot,
        verified,
        file_count: file_list.len(),
        executables: file_list.iter().filter(|file| file.executable).count(),
        ci_workflows: file_list.iter().filter(|file| file.ci_workflow).count(),
        agent_files: file_list
            .iter()
            .filter(|file| file.agent_instructions)
            .count(),
        substitutes: manifest.substitute.clone(),
        next: manifest.next.clone(),
        files: Some(file_list),
        source_changed,
    }
}

/// A built-in template as `list` shows it.
fn builtin_info(found: &builtin::Builtin) -> Result<TemplateInfo, cw_base::Error> {
    let opened = open_builtin(found)?;
    Ok(TemplateInfo {
        name: found.name.to_owned(),
        kind: found.kind,
        origin: TemplateOrigin::BuiltIn,
        source: None,
        subdir: None,
        reference: None,
        revision: None,
        digest: opened.digest,
        summary: opened.manifest.summary,
        registered_at: None,
        source_changed: None,
    })
}

/// A registered template as `list` shows it.
fn registered_info(row: &Template, source_changed: Option<bool>) -> TemplateInfo {
    TemplateInfo {
        name: row.name.to_string(),
        kind: row.kind,
        origin: TemplateOrigin::Registered,
        source: Some(crate::remote::strip_credentials(&row.source)),
        subdir: row.subdir.clone(),
        reference: row.reference.clone(),
        revision: row.revision.clone(),
        digest: row.digest.clone(),
        summary: row.summary.clone(),
        registered_at: Some(row.registered_at),
        source_changed,
    }
}

/// For a directory source that is still there: whether its digest is no
/// longer the snapshot's.
pub(super) fn directory_changed(host: &Host, row: &Template) -> Result<Option<bool>, Error> {
    if row.source.starts_with(rule::GIT_PREFIX) {
        return Ok(None);
    }
    let base = std::path::PathBuf::from(&row.source);
    let root = match row.subdir.as_deref() {
        Some(subdir) => match super::register::contained_subdir(host, &base, subdir)? {
            Some(root) => root,
            None => return Ok(None),
        },
        None => base,
    };
    match host.tree().entry(&root)? {
        TreeEntry::Dir => Ok(Some(
            host.tree().tree_digest(&root, TOOL_OWNED)?.digest != row.digest,
        )),
        TreeEntry::Missing | TreeEntry::File { .. } | TreeEntry::Link { .. } | TreeEntry::Other => {
            Ok(None)
        }
    }
}

/// Read the source again, a Git one included, and say whether its digest
/// is no longer the snapshot's. Writes only a staged tree, removed after.
fn source_moved(ctx: &Ctx<'_>, row: &Template) -> Result<Option<bool>, Error> {
    let host = ctx.state();
    let Some(Source::Git { url, .. }) = rule::parse_source(&row.source, None, None) else {
        return directory_changed(host, row);
    };
    if crate::remote::has_credentials(&url) {
        return Err(Error::SourceInvalid);
    }
    let staging = host
        .machine()
        .staging_dir()
        .join("templates")
        .join(host.mint_id(ctx.now())?.as_str());
    // An occupied parent is refused here, before anything is staged or
    // pruned: its specific `path_occupied` is the answer, and nothing is touched.
    host.tree()
        .ensure_dir(staging.parent().unwrap_or(&staging))?;
    let outcome = (|| -> Result<Option<Digest>, Error> {
        super::register::stage_git(
            host,
            &staging,
            &url,
            row.reference.as_deref(),
            row.subdir.as_deref(),
        )?;
        let root = staging.join("tree");
        match host.tree().entry(&root)? {
            TreeEntry::Dir => Ok(Some(host.tree().tree_digest(&root, TOOL_OWNED)?.digest)),
            TreeEntry::Missing
            | TreeEntry::File { .. }
            | TreeEntry::Link { .. }
            | TreeEntry::Other => Ok(None),
        }
    })();
    if matches!(host.tree().entry(&staging)?, TreeEntry::Dir) {
        host.tree().remove_tree(&staging)?;
    }
    // The shared parents may predate this check or be used by another command.
    Ok(outcome?.map(|digest| digest != row.digest))
}
