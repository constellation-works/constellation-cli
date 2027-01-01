//! `template add`: read a source once, check it, and keep it as a
//! read-only snapshot named by its digest. A Git source is pinned to a full
//! commit. The source is read again only with `--refresh`.

use constellation_store::contract::{
    Digest, MANIFEST_SCHEMA, Registration, SnapshotRecord, Template, TemplateKind, TemplateManifest,
};
use constellation_store::digest::TOOL_OWNED;
use constellation_store::manifest::{self, MANIFEST_FILE, MANIFEST_LIMIT};
use constellation_store::tree::{Entry as TreeEntry, WalkedKind};
use std::path::{Path, PathBuf};

use super::resolve::{record_path, snapshot_dir};
use super::rule::{self, Source};
use super::{Error, RegisterReport, RegisterRequest, RegisterResult};
use crate::composition::Ctx;
use crate::host::Host;
use crate::next::shell_quote;

/// The tree read from a source, checked and hashed.
struct Read {
    /// Where the tree is now: the source directory, or a staged tree.
    root: PathBuf,
    /// The reference a Git source was resolved from.
    reference: Option<String>,
    /// The commit a Git source was pinned to.
    revision: Option<String>,
    /// What it makes.
    kind: TemplateKind,
    /// What it is for.
    summary: Option<String>,
    /// Its digest.
    digest: Digest,
    /// The top-level directories left out.
    excluded: Vec<String>,
}

/// Register `request.name` from `request.source`.
pub(super) fn register(ctx: &Ctx<'_>, request: RegisterRequest) -> Result<RegisterReport, Error> {
    let mut request = request;
    let host = ctx.state();
    if rule::reserved(request.name.as_str()) {
        return Err(Error::NameReserved { name: request.name });
    }
    if let Some(subdir) = &request.subdir
        && !rule::subdir_ok(subdir)
    {
        return Err(Error::BadSubdir {
            subdir: subdir.clone(),
        });
    }
    request.subdir = request.subdir.as_deref().and_then(rule::normalize_subdir);
    if let Some(revision) = &request.revision
        && !rule::is_commit(revision)
    {
        return Err(Error::BadRevision {
            revision: revision.clone(),
        });
    }
    let machine = host.machine();
    let source = rule::parse_source(&request.source, machine.cwd(), machine.user_home())
        .ok_or_else(|| Error::RelativeSource {
            source_text: request.source.clone(),
        })?;
    if let Source::Git { url, .. } = &source
        && crate::remote::has_credentials(url)
    {
        return Err(Error::SourceInvalid);
    }
    let recorded = source.recorded()?;
    let existing = host.store().read()?.templates().get(&request.name)?;
    if let Some(row) = &existing {
        let same_subdir = match row.subdir.as_deref() {
            None => request.subdir.is_none(),
            Some(subdir) => {
                rule::subdir_ok(subdir) && rule::normalize_subdir(subdir) == request.subdir
            }
        };
        if row.source != recorded || !same_subdir {
            let mut existing = crate::remote::strip_credentials(&row.source);
            if let Some(subdir) = &row.subdir {
                existing.push_str(&format!(" (--subdir {subdir})"));
            }
            return Err(Error::SourceDiffers {
                name: request.name,
                existing,
            });
        }
        if !request.refresh {
            pinned_as_asked(&request, row, &source)?;
            return unchanged(host, row, &source);
        }
    }

    let staging = host
        .machine()
        .staging_dir()
        .join("templates")
        .join(host.mint_id(ctx.now())?.as_str());
    let outcome = read_source(host, &source, &request, &staging)
        .and_then(|read| store(ctx, &request, existing.as_ref(), &recorded, read));
    if matches!(host.tree().entry(&staging)?, TreeEntry::Dir) {
        host.tree().remove_tree(&staging)?;
    }
    outcome
}

/// Refuse to report `unchanged` for a registered name whose digest or Git
/// commit is not the one `--digest` or `--revision` asked for: only
/// `--refresh` reads the source again.
fn pinned_as_asked(
    request: &RegisterRequest,
    row: &Template,
    source: &Source,
) -> Result<(), Error> {
    if let Some(expected) = &request.digest
        && *expected != row.digest
    {
        return Err(Error::DigestMismatch {
            expected: expected.clone(),
            actual: row.digest.clone(),
        });
    }
    if let (Source::Git { .. }, Some(given)) = (source, &request.revision)
        && row.revision.as_ref() != Some(given)
    {
        return Err(Error::RevisionDiffers {
            name: row.name.clone(),
            recorded: row.revision.clone().unwrap_or_default(),
            given: given.clone(),
        });
    }
    Ok(())
}

/// The report for a name already registered from this source: a directory
/// source is hashed to say whether it has moved on.
fn unchanged(host: &Host, row: &Template, source: &Source) -> Result<RegisterReport, Error> {
    let source_changed = match source {
        Source::Dir(dir) => {
            let root = match row.subdir.as_deref() {
                Some(subdir) => match contained_subdir(host, dir, subdir)? {
                    Some(root) => root,
                    None => return Ok(unchanged_report(host, row, None)),
                },
                None => dir.clone(),
            };
            match host.tree().entry(&root)? {
                TreeEntry::Dir => {
                    Some(host.tree().tree_digest(&root, TOOL_OWNED)?.digest != row.digest)
                }
                TreeEntry::Missing
                | TreeEntry::File { .. }
                | TreeEntry::Link { .. }
                | TreeEntry::Other => None,
            }
        }
        Source::Git { .. } => None,
    };
    Ok(unchanged_report(host, row, source_changed))
}

fn unchanged_report(host: &Host, row: &Template, source_changed: Option<bool>) -> RegisterReport {
    RegisterReport {
        name: row.name.clone(),
        kind: row.kind,
        source: row.source.clone(),
        subdir: row.subdir.clone(),
        reference: row.reference.clone(),
        revision: row.revision.clone(),
        digest: row.digest.clone(),
        snapshot: snapshot_dir(host, &row.digest),
        result: RegisterResult::Unchanged,
        source_changed,
        refresh_command: (source_changed == Some(true)).then(|| refresh_command(host, row)),
        excluded: Vec::new(),
    }
}

/// Resolve a local subdirectory before reading it, refusing final links and escapes.
pub(super) fn contained_subdir(
    host: &Host,
    base: &Path,
    subdir: &str,
) -> Result<Option<PathBuf>, Error> {
    if !rule::subdir_ok(subdir) {
        return Ok(None);
    }
    let mut root = base.to_path_buf();
    for component in Path::new(subdir).components() {
        if let std::path::Component::Normal(name) = component {
            root.push(name);
        }
    }
    if !matches!(host.tree().entry(&root)?, TreeEntry::Dir) {
        return Ok(None);
    }
    let Some(base) = host.tree().canonical(base)? else {
        return Ok(None);
    };
    let Some(root) = host.tree().canonical(&root)? else {
        return Ok(None);
    };
    Ok(root.starts_with(base).then_some(root))
}

/// `template add <name> <source> [--subdir <dir>] --refresh` for
/// `row`, each value shell-quoted and the run's `--root` kept, so the
/// command refreshes this registration as written (STD-02 R26, STD-01 R28).
fn refresh_command(host: &Host, row: &Template) -> String {
    let mut args = format!(
        "template add {} {}",
        shell_quote(row.name.as_str()),
        shell_quote(&row.source)
    );
    if let Some(subdir) = &row.subdir {
        // A value that starts with `-` is joined to its flag, so the parser
        // cannot read it as a flag of its own.
        let join = if subdir.starts_with('-') { '=' } else { ' ' };
        args.push_str(&format!(" --subdir{join}{}", shell_quote(subdir)));
    }
    args.push_str(" --refresh");
    host.machine().command(&args)
}

/// Read the source into a checked tree: a directory as it is, a Git
/// source read into `staging` at its pinned commit.
fn read_source(
    host: &Host,
    source: &Source,
    request: &RegisterRequest,
    staging: &Path,
) -> Result<Read, Error> {
    let (base, reference, revision) = match source {
        Source::Dir(dir) => (dir.clone(), None, None),
        Source::Git { url, reference } => {
            host.tree()
                .ensure_dir(staging.parent().unwrap_or(staging))?;
            let pinned = request
                .revision
                .clone()
                .or_else(|| reference.clone().filter(|named| rule::is_commit(named)));
            let commit = stage_git(
                host,
                staging,
                url,
                pinned.as_deref().or(reference.as_deref()),
                request.subdir.as_deref(),
            )?;
            if let Some(expected) = &pinned
                && *expected != commit
            {
                return Err(Error::BadRevision { revision: commit });
            }
            let reference = reference
                .clone()
                .filter(|named| Some(named) != pinned.as_ref());
            (staging.join("tree"), reference, Some(commit))
        }
    };
    let root = match request.subdir.as_ref().filter(|_| revision.is_none()) {
        Some(subdir) => contained_subdir(host, &base, subdir)?.ok_or_else(|| Error::BadSubdir {
            subdir: subdir.clone(),
        })?,
        None => base,
    };
    if !matches!(host.tree().entry(&root)?, TreeEntry::Dir) {
        return Err(Error::SourceMissing { path: root });
    }
    let walk = host.tree().walk(&root, TOOL_OWNED)?;
    let links: Vec<(String, String)> = walk
        .entries
        .iter()
        .filter_map(|entry| match &entry.kind {
            WalkedKind::Link { target } => Some((entry.path.clone(), target.clone())),
            WalkedKind::Dir | WalkedKind::File { .. } => None,
        })
        .collect();
    if let Some((entry, target)) = rule::escaping_link(&links) {
        return Err(Error::LinkEscapes {
            entry: entry.clone(),
            target: target.clone(),
        });
    }
    let mut declared: Option<TemplateManifest> = None;
    for entry in &walk.entries {
        if entry.path == MANIFEST_FILE {
            return Err(Error::HoldsIdentity {
                source_text: source.recorded()?,
            });
        }
        match &entry.kind {
            WalkedKind::File { .. } if entry.path == manifest::TEMPLATE_MANIFEST_FILE => {
                let path = root.join(&entry.path);
                let text = host
                    .tree()
                    .read_shared(&path, MANIFEST_LIMIT)?
                    .unwrap_or_default();
                declared = Some(manifest::parse_template_manifest(&path, &text)?);
            }
            WalkedKind::Dir | WalkedKind::File { .. } | WalkedKind::Link { .. } => {}
        }
    }
    let kind = match (request.kind, declared.as_ref().and_then(|found| found.kind)) {
        (Some(given), Some(declared)) if given != declared => {
            return Err(Error::KindConflict { given, declared });
        }
        (Some(kind), _) | (None, Some(kind)) => kind,
        (None, None) => return Err(Error::KindMissing),
    };
    let summary = request
        .summary
        .clone()
        .or_else(|| declared.and_then(|found| found.summary));
    let hashed = host.tree().tree_digest(&root, TOOL_OWNED)?;
    if let Some(expected) = &request.digest
        && expected != &hashed.digest
    {
        return Err(Error::DigestMismatch {
            expected: expected.clone(),
            actual: hashed.digest,
        });
    }
    Ok(Read {
        root,
        reference,
        revision,
        kind,
        summary,
        digest: hashed.digest,
        excluded: hashed.excluded,
    })
}

/// Keep the checked tree as a snapshot, record it beside the snapshot and
/// in the registry, and delete a snapshot the refresh orphaned.
fn store(
    ctx: &Ctx<'_>,
    request: &RegisterRequest,
    existing: Option<&Template>,
    recorded: &str,
    read: Read,
) -> Result<RegisterReport, Error> {
    let host = ctx.state();
    let dir = snapshot_dir(host, &read.digest);
    let refresh = existing.is_some();
    let report = RegisterReport {
        name: request.name.clone(),
        kind: read.kind,
        source: recorded.to_owned(),
        subdir: request.subdir.clone(),
        reference: read.reference.clone(),
        revision: read.revision.clone(),
        digest: read.digest.clone(),
        snapshot: dir.clone(),
        result: match (refresh, request.dry_run) {
            (false, false) => RegisterResult::Registered,
            (true, false) => RegisterResult::Refreshed,
            (false, true) => RegisterResult::WouldRegister,
            (true, true) => RegisterResult::WouldRefresh,
        },
        source_changed: existing.map(|row| row.digest != read.digest),
        refresh_command: None,
        excluded: read.excluded.clone(),
    };
    if request.dry_run {
        return Ok(report);
    }

    host.tree().ensure_dir(&host.machine().templates_dir())?;
    // A snapshot of this digest that no longer hashes to it is damaged:
    // this read replaces it.
    if matches!(host.tree().entry(&dir)?, TreeEntry::Dir)
        && host.tree().tree_digest(&dir, TOOL_OWNED)?.digest != read.digest
    {
        host.tree().remove_tree(&dir)?;
    }
    host.tree().store_snapshot(&read.root, &dir, TOOL_OWNED)?;
    let stored = host.tree().tree_digest(&dir, TOOL_OWNED)?.digest;
    if stored != read.digest {
        host.tree().remove_tree(&dir)?;
        return Err(Error::Corrupt {
            name: request.name.to_string(),
            expected: read.digest,
            actual: stored,
            command: host
                .machine()
                .command(&format!("template add {} <source> --refresh", request.name)),
        });
    }
    let now = ctx.now();
    let row = Template {
        name: request.name.clone(),
        kind: read.kind,
        source: recorded.to_owned(),
        subdir: request.subdir.clone(),
        reference: read.reference,
        revision: read.revision,
        digest: read.digest,
        summary: read.summary,
        registered_at: now,
    };
    write_record(host, &row)?;
    host.store().write(|tx| tx.templates().put(&row))?;
    if let Some(old) = existing
        && old.digest != row.digest
    {
        forget(host, old)?;
    }
    Ok(report)
}

/// Add `row`'s name to the record beside its snapshot.
fn write_record(host: &Host, row: &Template) -> Result<(), Error> {
    let path = record_path(host, &row.digest);
    let mut record = read_record(host, &row.digest)?.unwrap_or(SnapshotRecord {
        schema: MANIFEST_SCHEMA,
        digest: row.digest.clone(),
        registrations: Vec::new(),
    });
    record.registrations.retain(|entry| entry.name != row.name);
    record.registrations.push(Registration {
        name: row.name.clone(),
        kind: row.kind,
        source: row.source.clone(),
        subdir: row.subdir.clone(),
        reference: row.reference.clone(),
        revision: row.revision.clone(),
        summary: row.summary.clone(),
        registered_at: row.registered_at,
    });
    record
        .registrations
        .sort_by(|left, right| left.name.cmp(&right.name));
    let text = manifest::render_snapshot_record(&record)?;
    host.tree().write_file(&path, text.as_bytes())?;
    Ok(())
}

/// The record beside the snapshot of `digest`, if one is there.
pub(super) fn read_record(host: &Host, digest: &Digest) -> Result<Option<SnapshotRecord>, Error> {
    let path = record_path(host, digest);
    match host.tree().read_file(&path, MANIFEST_LIMIT)? {
        Some(text) => Ok(Some(manifest::parse_snapshot_record(&path, &text)?)),
        None => Ok(None),
    }
}

/// Take `old`'s name off the record beside its snapshot, and delete the
/// snapshot and its record when no name points at it any more. Returns
/// whether the snapshot was deleted.
pub(super) fn forget(host: &Host, old: &Template) -> Result<bool, Error> {
    let path = record_path(host, &old.digest);
    let others: Vec<Registration> = read_record(host, &old.digest)?
        .map(|record| record.registrations)
        .unwrap_or_default()
        .into_iter()
        .filter(|entry| entry.name != old.name)
        .collect();
    let still_named = !others.is_empty()
        || host
            .store()
            .read()?
            .templates()
            .all()?
            .iter()
            .any(|row| row.digest == old.digest && row.name != old.name);
    if still_named {
        let record = SnapshotRecord {
            schema: MANIFEST_SCHEMA,
            digest: old.digest.clone(),
            registrations: others,
        };
        let text = manifest::render_snapshot_record(&record)?;
        host.tree().write_file(&path, text.as_bytes())?;
        return Ok(false);
    }
    host.tree().remove_tree(&snapshot_dir(host, &old.digest))?;
    host.tree().remove_file(&path)?;
    Ok(true)
}

/// Read only the chosen subtree from Git objects. Materialize files before
/// links, so no write can traverse a link from the fetched tree.
pub(super) fn stage_git(
    host: &Host,
    staging: &Path,
    url: &str,
    reference: Option<&str>,
    subdir: Option<&str>,
) -> Result<String, Error> {
    use constellation_store::tree::TreeFile;
    use constellation_system::StoredKind;
    if crate::remote::has_credentials(url) {
        return Err(Error::SourceInvalid);
    }
    let dir = match subdir {
        Some(subdir) => {
            if !rule::subdir_ok(subdir) {
                return Err(Error::BadSubdir {
                    subdir: subdir.to_owned(),
                });
            }
            rule::normalize_subdir(subdir).unwrap_or_default()
        }
        None => String::new(),
    };
    let objects = staging.join("objects");
    let root = staging.join("tree");
    host.tree().ensure_dir(staging)?;
    let commit = host.repository().fetch(&objects, url, reference)?;
    let entries = host
        .repository()
        .files(&objects, &commit, &dir, 64 * 1024 * 1024)?;
    if entries.is_empty() && !dir.is_empty() {
        return Ok(commit);
    }
    let mut files = Vec::new();
    let mut links = Vec::new();
    for entry in entries {
        let path = entry.path;
        match entry.kind {
            StoredKind::File | StoredKind::Executable => files.push(TreeFile {
                path,
                bytes: entry.bytes,
                executable: entry.kind == StoredKind::Executable,
            }),
            StoredKind::Submodule => {
                return Err(Error::UnsupportedEntry {
                    entry: path,
                    reason: "submodules are not supported",
                });
            }
            StoredKind::Link => {
                let target =
                    String::from_utf8(entry.bytes).map_err(|_| Error::UnsupportedEntry {
                        entry: path.clone(),
                        reason: "link target is not UTF-8",
                    })?;
                if !rule::subdir_ok(&path) {
                    return Err(Error::LinkEscapes {
                        entry: path,
                        target,
                    });
                }
                links.push((path, target));
            }
        }
    }
    // Every link is judged against the whole set before anything is
    // written: a chain of links can leave the tree though each hop stays.
    if let Some((entry, target)) = rule::escaping_link(&links) {
        return Err(Error::LinkEscapes {
            entry: entry.clone(),
            target: target.clone(),
        });
    }
    host.tree().materialize(&root, &files)?;
    let links: Vec<(PathBuf, String)> = links
        .into_iter()
        .map(|(path, target)| (root.join(path), target))
        .collect();
    for (link, _) in &links {
        if let Some(parent) = link.parent() {
            host.tree().ensure_dir(parent)?;
        }
    }
    for (link, target) in links {
        if host.tree().link(&link, Path::new(&target))?
            != constellation_store::tree::Change::Created
        {
            return Err(Error::UnsupportedEntry {
                entry: link.display().to_string(),
                reason: "link path already occupied",
            });
        }
    }
    Ok(commit)
}
