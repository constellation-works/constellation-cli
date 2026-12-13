//! A template opened for use: found by name, its kind checked, a
//! registered one's snapshot hashed again before anything is read from it
//! (`template_corrupt`), and its files read with the manifest set apart.

use constellation_store::contract::{
    Digest, Template, TemplateKind, TemplateManifest, TemplateName,
};
use constellation_store::digest::{self, TOOL_OWNED};
use constellation_store::manifest::{self, MANIFEST_LIMIT, TEMPLATE_MANIFEST_FILE};
use constellation_store::tree::{Walked, WalkedKind};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use super::Error;
use super::builtin::{self, Builtin, Item};
use super::rule::{self, Values};
use crate::host::Host;

/// The most bytes one template file may hold.
pub(super) const FILE_LIMIT: u64 = 16 * 1024 * 1024;

/// One entry of a template, as it will be copied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Entry {
    /// A directory.
    Dir(String),
    /// A file and its bytes.
    File {
        /// Its path, `/`-separated.
        path: String,
        /// Its bytes.
        bytes: Vec<u8>,
        /// Whether it is executable.
        executable: bool,
    },
    /// A link inside the template.
    Link {
        /// Its path.
        path: String,
        /// Where it points, as written.
        target: String,
    },
}

/// A template ready to copy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Resolved {
    /// Its name.
    pub(crate) name: String,
    /// What it makes.
    pub(crate) kind: TemplateKind,
    /// The digest of its tree, checked just now.
    pub(crate) digest: Digest,
    /// Its manifest; the default when it has none.
    pub(crate) manifest: TemplateManifest,
    /// Every entry but the manifest, sorted by path.
    pub(crate) entries: Vec<Entry>,
}

impl Resolved {
    /// The entries with placeholders filled in the files the manifest names.
    pub(crate) fn filled(&self, values: &Values) -> Vec<Entry> {
        self.entries
            .iter()
            .map(|entry| match entry {
                Entry::File {
                    path,
                    bytes,
                    executable,
                } if self.manifest.substitute.contains(path) => {
                    let text = String::from_utf8_lossy(bytes);
                    Entry::File {
                        path: path.clone(),
                        bytes: rule::fill(&text, values).into_bytes(),
                        executable: *executable,
                    }
                }
                Entry::Dir(_) | Entry::File { .. } | Entry::Link { .. } => entry.clone(),
            })
            .collect()
    }

    /// The commands to print after `init`, placeholders filled.
    pub(crate) fn next(&self, values: &Values) -> Vec<String> {
        self.manifest
            .next
            .iter()
            .map(|command| rule::fill(command, values))
            .collect()
    }
}

/// The template `name` of `kind`, ready to copy.
///
/// # Errors
///
/// `template_unknown`, `template_kind_mismatch`, `template_corrupt`, and the
/// store's and the tree's errors.
pub(crate) fn resolve(host: &Host, name: &str, kind: TemplateKind) -> Result<Resolved, Error> {
    let known = |wanted: TemplateKind, rows: &[Template]| -> Vec<String> {
        builtin::ALL
            .iter()
            .filter(|found| found.kind == wanted)
            .map(|found| found.name.to_owned())
            .chain(
                rows.iter()
                    .filter(|row| row.kind == wanted)
                    .map(|row| row.name.to_string()),
            )
            .collect()
    };
    let rows = host.store().read()?.templates().all()?;
    if let Some(found) = builtin::ALL.iter().find(|found| found.name == name) {
        if found.kind != kind {
            return Err(Error::WrongKind {
                name: name.to_owned(),
                actual: found.kind,
                wanted: kind,
                known: known(kind, &rows),
            });
        }
        return Ok(open_builtin(found)?);
    }
    let Some(row) = rows.iter().find(|row| row.name.as_str() == name) else {
        return Err(Error::Unknown {
            name: name.to_owned(),
            kind,
            known: known(kind, &rows),
        });
    };
    if row.kind != kind {
        return Err(Error::WrongKind {
            name: name.to_owned(),
            actual: row.kind,
            wanted: kind,
            known: known(kind, &rows),
        });
    }
    open_snapshot(host, row)
}

/// The built-in template `found`.
pub(super) fn open_builtin(found: &Builtin) -> Result<Resolved, cw_base::Error> {
    let mut entries = Vec::new();
    let mut manifest = TemplateManifest::default();
    for item in found.items {
        match item {
            Item::Dir(path) => entries.push(Entry::Dir((*path).to_owned())),
            Item::File(path, text) if *path == TEMPLATE_MANIFEST_FILE => {
                manifest = manifest::parse_template_manifest(Path::new(path), text.as_bytes())?;
            }
            Item::File(path, text) => entries.push(Entry::File {
                path: (*path).to_owned(),
                bytes: text.as_bytes().to_vec(),
                executable: false,
            }),
        }
    }
    let mut dirs = BTreeSet::new();
    for entry in &entries {
        if let Entry::File { path, .. } = entry {
            let mut parent = Path::new(path).parent();
            while let Some(dir) = parent.filter(|dir| !dir.as_os_str().is_empty()) {
                dirs.insert(dir.to_string_lossy().into_owned());
                parent = dir.parent();
            }
        }
    }
    for dir in dirs {
        if !entries.contains(&Entry::Dir(dir.clone())) {
            entries.push(Entry::Dir(dir));
        }
    }
    entries.sort_by(|left, right| entry_path(left).cmp(entry_path(right)));
    Ok(Resolved {
        name: found.name.to_owned(),
        kind: found.kind,
        digest: builtin_digest(found),
        manifest,
        entries,
    })
}

/// The digest of a built-in template: the digest its tree would have on
/// disk, manifest included.
pub(super) fn builtin_digest(found: &Builtin) -> Digest {
    let mut walked = Vec::new();
    let mut dirs = BTreeSet::new();
    for item in found.items {
        let path = match item {
            Item::Dir(path) => {
                dirs.insert((*path).to_owned());
                continue;
            }
            Item::File(path, text) => {
                walked.push(Walked {
                    path: (*path).to_owned(),
                    kind: WalkedKind::File {
                        executable: false,
                        sha256: digest::sha256(text.as_bytes()),
                    },
                });
                *path
            }
        };
        let mut parent = Path::new(path).parent();
        while let Some(dir) = parent.filter(|dir| !dir.as_os_str().is_empty()) {
            dirs.insert(dir.to_string_lossy().into_owned());
            parent = dir.parent();
        }
    }
    walked.extend(dirs.into_iter().map(|path| Walked {
        path,
        kind: WalkedKind::Dir,
    }));
    digest::of_entries(walked)
}

/// A registered template's snapshot, hashed again before it is read.
fn open_snapshot(host: &Host, row: &Template) -> Result<Resolved, Error> {
    let dir = snapshot_dir(host, &row.digest);
    let found = host.tree().tree_digest(&dir, TOOL_OWNED)?;
    if found.digest != row.digest {
        return Err(Error::Corrupt {
            name: row.name.to_string(),
            expected: row.digest.clone(),
            actual: found.digest,
        });
    }
    let (manifest, entries) = read_tree(host, &dir)?;
    Ok(Resolved {
        name: row.name.to_string(),
        kind: row.kind,
        digest: row.digest.clone(),
        manifest: manifest.unwrap_or_default(),
        entries,
    })
}

/// The manifest and every other entry of the tree under `root`.
pub(super) fn read_tree(
    host: &Host,
    root: &Path,
) -> Result<(Option<TemplateManifest>, Vec<Entry>), Error> {
    let walk = host.tree().walk(root, TOOL_OWNED)?;
    let mut manifest = None;
    let mut entries = Vec::new();
    for walked in walk.entries {
        let path = walked.path;
        match walked.kind {
            WalkedKind::Dir => entries.push(Entry::Dir(path)),
            WalkedKind::Link { target } => entries.push(Entry::Link { path, target }),
            WalkedKind::File { executable, .. } => {
                let full = root.join(&path);
                let bytes = host
                    .tree()
                    .read_shared(&full, FILE_LIMIT)?
                    .unwrap_or_default();
                if path == TEMPLATE_MANIFEST_FILE {
                    let limit = usize::try_from(MANIFEST_LIMIT).unwrap_or(usize::MAX);
                    if bytes.len() <= limit {
                        manifest = Some(manifest::parse_template_manifest(&full, &bytes)?);
                    }
                    continue;
                }
                entries.push(Entry::File {
                    path,
                    bytes,
                    executable,
                });
            }
        }
    }
    entries.sort_by(|left, right| entry_path(left).cmp(entry_path(right)));
    Ok((manifest, entries))
}

/// The path of an entry.
pub(super) fn entry_path(entry: &Entry) -> &str {
    match entry {
        Entry::Dir(path) | Entry::File { path, .. } | Entry::Link { path, .. } => path,
    }
}

/// Where the snapshot of `digest` is kept: `templates/sha256-<hex>/`.
pub(super) fn snapshot_dir(host: &Host, digest: &Digest) -> PathBuf {
    host.machine()
        .templates_dir()
        .join(format!("sha256-{}", digest.hex()))
}

/// The record beside the snapshot of `digest`: `templates/sha256-<hex>.toml`.
pub(super) fn record_path(host: &Host, digest: &Digest) -> PathBuf {
    host.machine()
        .templates_dir()
        .join(format!("sha256-{}.toml", digest.hex()))
}

/// The built-in template named `name`, if one is.
pub(super) fn find_builtin(name: &TemplateName) -> Option<&'static Builtin> {
    builtin::ALL
        .iter()
        .find(|found| found.name == name.as_str())
}
