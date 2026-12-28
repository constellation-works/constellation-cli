//! An in-memory file tree.

use constellation_store::contract::Digest;
use constellation_store::digest::{self, TreeDigest};
use constellation_store::tree::{Change, Entry, Program, TreeFile, Walk, Walked, WalkedKind};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use super::failure;
use crate::port::FileTree;

/// The first bytes of an [`archive`].
const ARCHIVE_MAGIC: &[u8] = b"fake-archive\n";

/// How many links a lookup follows before it gives up.
const LINK_HOPS: usize = 8;

/// One node of the tree.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Node {
    Dir,
    File { bytes: Vec<u8>, executable: bool },
    Link(PathBuf),
}

/// Files, directories and links in memory, keyed by absolute path. A file
/// or link needs its parent directory, as on disk.
#[derive(Debug, Default)]
pub struct FakeTree {
    nodes: Mutex<BTreeMap<PathBuf, Node>>,
    tear_materialize: AtomicBool,
}

impl FakeTree {
    /// Put a file at `path`, making its parents.
    pub fn put_file(&self, path: &Path, bytes: &[u8], executable: bool) {
        let mut nodes = self.nodes();
        make_parents(&mut nodes, path);
        nodes.insert(
            path.to_path_buf(),
            Node::File {
                bytes: bytes.to_vec(),
                executable,
            },
        );
    }

    /// Make the next `materialize` fail partway through its first file, as
    /// a full disk would, leaving what it had written.
    pub fn tear_next_materialize(&self) {
        self.tear_materialize.store(true, Ordering::Relaxed);
    }

    /// Put a link at `path` to `target`, making its parents.
    pub fn put_link(&self, path: &Path, target: &Path) {
        let mut nodes = self.nodes();
        make_parents(&mut nodes, path);
        nodes.insert(path.to_path_buf(), Node::Link(target.to_path_buf()));
    }

    /// The bytes of the file at `path`, if one is there.
    #[must_use]
    pub fn file(&self, path: &Path) -> Option<Vec<u8>> {
        match self.nodes().get(path) {
            Some(Node::File { bytes, .. }) => Some(bytes.clone()),
            Some(Node::Dir | Node::Link(_)) | None => None,
        }
    }

    /// Every path and what is there, as text: for a test that compares two
    /// trees.
    #[must_use]
    pub fn describe(&self) -> BTreeMap<PathBuf, String> {
        self.nodes()
            .iter()
            .map(|(path, node)| {
                let text = match node {
                    Node::Dir => String::from("dir"),
                    Node::File { bytes, executable } => {
                        format!("file {executable} {}", digest::bytes(bytes))
                    }
                    Node::Link(target) => format!("link {}", target.display()),
                };
                (path.clone(), text)
            })
            .collect()
    }

    /// The bytes of the file at `path`, or `None`. Past `limit`, the read is
    /// refused with `too_large`: the code of the port method that asked, so
    /// each read reports the code its contract names.
    fn read_capped(
        &self,
        path: &Path,
        limit: u64,
        too_large: &'static str,
    ) -> Result<Option<Vec<u8>>, cw_base::Error> {
        let nodes = self.nodes();
        match nodes.get(path) {
            None => Ok(None),
            Some(Node::File { bytes, .. }) => {
                if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > limit {
                    return Err(failure(
                        cw_base::Kind::Refused,
                        too_large,
                        format!("{} is larger than {limit} bytes", path.display()),
                    ));
                }
                Ok(Some(bytes.clone()))
            }
            Some(other) => Err(occupied(path, other)),
        }
    }

    fn nodes(&self) -> MutexGuard<'_, BTreeMap<PathBuf, Node>> {
        self.nodes.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl FileTree for FakeTree {
    fn entry(&self, path: &Path) -> Result<Entry, cw_base::Error> {
        Ok(entry_of(self.nodes().get(path)))
    }

    fn ensure_dir(&self, path: &Path) -> Result<Change, cw_base::Error> {
        let mut nodes = self.nodes();
        match nodes.get(path) {
            Some(Node::Dir) => Ok(Change::Unchanged),
            Some(other) => Err(occupied(path, other)),
            None => {
                make_parents(&mut nodes, path);
                nodes.insert(path.to_path_buf(), Node::Dir);
                Ok(Change::Created)
            }
        }
    }

    fn read_file(&self, path: &Path, limit: u64) -> Result<Option<Vec<u8>>, cw_base::Error> {
        self.read_capped(path, limit, "store_too_large")
    }

    fn write_file(&self, path: &Path, bytes: &[u8]) -> Result<Change, cw_base::Error> {
        let mut nodes = self.nodes();
        need_parent(&nodes, path)?;
        let change = match nodes.get(path) {
            None => Change::Created,
            Some(Node::File { bytes: held, .. }) if held == bytes => return Ok(Change::Unchanged),
            Some(Node::File { .. }) => Change::Replaced,
            Some(other) => return Err(occupied(path, other)),
        };
        nodes.insert(
            path.to_path_buf(),
            Node::File {
                bytes: bytes.to_vec(),
                executable: false,
            },
        );
        Ok(change)
    }

    fn create_file(&self, path: &Path, bytes: &[u8]) -> Result<Change, cw_base::Error> {
        let mut nodes = self.nodes();
        need_parent(&nodes, path)?;
        match nodes.get(path) {
            None => {
                nodes.insert(
                    path.to_path_buf(),
                    Node::File {
                        bytes: bytes.to_vec(),
                        executable: false,
                    },
                );
                Ok(Change::Created)
            }
            Some(Node::File { bytes: held, .. }) if held == bytes => Ok(Change::Unchanged),
            Some(Node::File { .. }) => Ok(Change::Kept),
            Some(other) => Err(occupied(path, other)),
        }
    }

    fn link(&self, link: &Path, target: &Path) -> Result<Change, cw_base::Error> {
        let mut nodes = self.nodes();
        need_parent(&nodes, link)?;
        match nodes.get(link) {
            None => {
                nodes.insert(link.to_path_buf(), Node::Link(target.to_path_buf()));
                Ok(Change::Created)
            }
            Some(Node::Link(held)) if held == target => Ok(Change::Unchanged),
            Some(_) => Ok(Change::Kept),
        }
    }

    fn swap_link(&self, link: &Path, target: &Path) -> Result<Change, cw_base::Error> {
        let mut nodes = self.nodes();
        need_parent(&nodes, link)?;
        let change = match nodes.get(link) {
            None => Change::Created,
            Some(Node::Link(held)) if held == target => return Ok(Change::Unchanged),
            Some(Node::Link(_)) => Change::Replaced,
            Some(other) => return Err(occupied(link, other)),
        };
        nodes.insert(link.to_path_buf(), Node::Link(target.to_path_buf()));
        Ok(change)
    }

    fn remove_link(&self, link: &Path) -> Result<Change, cw_base::Error> {
        let mut nodes = self.nodes();
        match nodes.get(link) {
            None => Ok(Change::Unchanged),
            Some(Node::Link(_)) => {
                nodes.remove(link);
                Ok(Change::Removed)
            }
            Some(other) => Err(occupied(link, other)),
        }
    }

    fn remove_tree(&self, dir: &Path) -> Result<Change, cw_base::Error> {
        let mut nodes = self.nodes();
        match nodes.get(dir) {
            None => Ok(Change::Unchanged),
            Some(Node::Dir) => {
                nodes.retain(|path, _| !path.starts_with(dir));
                Ok(Change::Removed)
            }
            Some(other) => Err(occupied(dir, other)),
        }
    }

    /// Remove a directory only if empty.
    ///
    /// # Errors
    ///
    /// Returns an I/O error when the directory cannot be removed.
    fn prune_empty(&self, dir: &Path) -> Result<(), cw_base::Error> {
        let mut nodes = self.nodes();
        if matches!(nodes.get(dir), Some(Node::Dir))
            && !nodes.keys().any(|path| path.parent() == Some(dir))
        {
            nodes.remove(dir);
        }
        Ok(())
    }

    fn list(&self, dir: &Path) -> Result<Vec<String>, cw_base::Error> {
        let nodes = self.nodes();
        match nodes.get(dir) {
            None => return Ok(Vec::new()),
            Some(Node::Dir) => {}
            Some(other) => return Err(occupied(dir, other)),
        }
        Ok(nodes
            .keys()
            .filter(|path| path.parent() == Some(dir))
            .filter_map(|path| path.file_name()?.to_str().map(str::to_owned))
            .collect())
    }

    fn unpack(&self, archive: &[u8], dest: &Path) -> Result<Change, cw_base::Error> {
        let entries = read_archive(archive).ok_or_else(|| {
            failure(
                cw_base::Kind::Corrupt,
                "archive_unreadable",
                String::from("the archive cannot be read"),
            )
        })?;
        if self.nodes().contains_key(dest) {
            return Err(failure(
                cw_base::Kind::Refused,
                "path_occupied",
                format!("{} holds something; it was left alone", dest.display()),
            ));
        }
        self.ensure_dir(dest)?;
        for (name, bytes, executable) in entries {
            self.put_file(&dest.join(name), &bytes, executable);
        }
        Ok(Change::Created)
    }

    fn materialize(&self, dest: &Path, files: &[TreeFile]) -> Result<Change, cw_base::Error> {
        if self.nodes().contains_key(dest) {
            return Err(failure(
                cw_base::Kind::Refused,
                "path_occupied",
                format!("{} holds something; it was left alone", dest.display()),
            ));
        }
        {
            let mut nodes = self.nodes();
            make_parents(&mut nodes, dest);
            nodes.insert(dest.to_path_buf(), Node::Dir);
        }
        let torn = self.tear_materialize.swap(false, Ordering::Relaxed);
        for file in files {
            let path = dest.join(&file.path);
            if torn {
                let half = &file.bytes[..file.bytes.len() / 2];
                self.put_file(&path, half, file.executable);
                return Err(failure(
                    cw_base::Kind::Io,
                    "io_error",
                    format!("cannot write {}: no space left", path.display()),
                ));
            }
            self.put_file(&path, &file.bytes, file.executable);
        }
        Ok(Change::Created)
    }

    fn publish_dir(&self, staged: &Path, dest: &Path) -> Result<Change, cw_base::Error> {
        let mut nodes = self.nodes();
        if nodes.contains_key(dest) {
            return Err(failure(
                cw_base::Kind::Refused,
                "path_occupied",
                format!("{} holds something; it was left alone", dest.display()),
            ));
        }
        need_parent(&nodes, dest)?;
        let moved: Vec<PathBuf> = nodes
            .keys()
            .filter(|path| path.starts_with(staged))
            .cloned()
            .collect();
        if moved.is_empty() {
            return Err(failure(
                cw_base::Kind::Io,
                "io_error",
                format!("cannot rename {}: it is missing", staged.display()),
            ));
        }
        for path in moved {
            if let (Ok(relative), Some(node)) = (path.strip_prefix(staged), nodes.remove(&path)) {
                let target = if relative.as_os_str().is_empty() {
                    dest.to_path_buf()
                } else {
                    dest.join(relative)
                };
                nodes.insert(target, node);
            }
        }
        Ok(Change::Created)
    }

    fn file_digest(&self, path: &Path) -> Result<Digest, cw_base::Error> {
        match self.nodes().get(path) {
            Some(Node::File { bytes, .. }) => Ok(digest::bytes(bytes)),
            other => Err(failure(
                cw_base::Kind::Refused,
                "path_occupied",
                format!("{} is not a file ({:?})", path.display(), entry_of(other)),
            )),
        }
    }

    fn tree_digest(&self, root: &Path, exclude: &[&str]) -> Result<TreeDigest, cw_base::Error> {
        let walk = self.walk(root, exclude)?;
        Ok(TreeDigest {
            digest: digest::of_entries(walk.entries),
            excluded: walk.excluded,
        })
    }

    fn programs(&self, dirs: &[PathBuf], name: &str) -> Vec<Program> {
        let nodes = self.nodes();
        let mut found: Vec<Program> = Vec::new();
        for dir in dirs {
            let path = dir.join(name);
            let Some(resolved) = resolve(&nodes, &path) else {
                continue;
            };
            let runs = matches!(
                nodes.get(&resolved),
                Some(Node::File {
                    executable: true,
                    ..
                })
            );
            if runs && !found.iter().any(|program| program.path == path) {
                found.push(Program { path, resolved });
            }
        }
        found
    }

    fn walk(&self, root: &Path, exclude: &[&str]) -> Result<Walk, cw_base::Error> {
        let left_out = |path: &Path| {
            path.strip_prefix(root)
                .ok()
                .and_then(|relative| relative.components().next())
                .and_then(|first| first.as_os_str().to_str())
                .filter(|first| exclude.contains(first))
                .map(str::to_owned)
        };
        let nodes = self.nodes();
        let mut excluded: Vec<String> = nodes.keys().filter_map(|path| left_out(path)).collect();
        excluded.sort();
        excluded.dedup();
        let entries = nodes
            .iter()
            .filter(|(path, _)| {
                path.starts_with(root) && path.as_path() != root && left_out(path).is_none()
            })
            .map(|(path, node)| Walked {
                path: path
                    .strip_prefix(root)
                    .map(|relative| relative.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                kind: match node {
                    Node::Dir => WalkedKind::Dir,
                    Node::File { bytes, executable } => WalkedKind::File {
                        executable: *executable,
                        sha256: digest::sha256(bytes),
                    },
                    Node::Link(target) => WalkedKind::Link {
                        target: target.to_string_lossy().into_owned(),
                    },
                },
            })
            .collect();
        Ok(Walk { entries, excluded })
    }

    fn read_shared(&self, path: &Path, limit: u64) -> Result<Option<Vec<u8>>, cw_base::Error> {
        self.read_capped(path, limit, "file_too_large")
    }

    fn write_shared(&self, path: &Path, bytes: &[u8]) -> Result<Change, cw_base::Error> {
        self.write_file(path, bytes)
    }

    fn create_shared(
        &self,
        path: &Path,
        bytes: &[u8],
        executable: bool,
        _journal: &Path,
    ) -> Result<Change, cw_base::Error> {
        let change = self.create_file(path, bytes)?;
        if change == Change::Created && executable {
            self.put_file(path, bytes, true);
        }
        Ok(change)
    }

    fn ensure_shared_dir(&self, path: &Path) -> Result<Change, cw_base::Error> {
        self.ensure_dir(path)
    }

    fn link_shared(&self, link: &Path, target: &Path) -> Result<Change, cw_base::Error> {
        self.link(link, target)
    }

    fn remove_file(&self, path: &Path) -> Result<Change, cw_base::Error> {
        let mut nodes = self.nodes();
        match nodes.get(path) {
            None => Ok(Change::Unchanged),
            Some(Node::File { .. }) => {
                nodes.remove(path);
                Ok(Change::Removed)
            }
            Some(other) => Err(occupied(path, other)),
        }
    }

    fn canonical(&self, path: &Path) -> Result<Option<PathBuf>, cw_base::Error> {
        Ok(resolve(&self.nodes(), path))
    }

    fn store_snapshot(
        &self,
        from: &Path,
        dest: &Path,
        exclude: &[&str],
    ) -> Result<Change, cw_base::Error> {
        if self.nodes().contains_key(dest) {
            return Ok(Change::Unchanged);
        }
        let walk = self.walk(from, exclude)?;
        let mut copies: Vec<(PathBuf, Node)> = Vec::new();
        {
            let nodes = self.nodes();
            for entry in &walk.entries {
                if let Some(node) = nodes.get(&from.join(&entry.path)) {
                    copies.push((dest.join(&entry.path), node.clone()));
                }
            }
        }
        let mut nodes = self.nodes();
        make_parents(&mut nodes, &dest.join("x"));
        for (path, node) in copies {
            make_parents(&mut nodes, &path);
            nodes.insert(path, node);
        }
        Ok(Change::Created)
    }
}

/// Bytes [`FakeTree::unpack`] reads as `entries`: each a name, its bytes
/// and whether it is executable.
#[must_use]
pub fn archive(entries: &[(&str, &[u8], bool)]) -> Vec<u8> {
    let mut bytes = ARCHIVE_MAGIC.to_vec();
    for (name, content, executable) in entries {
        bytes.extend_from_slice(name.as_bytes());
        bytes.push(0);
        bytes.push(u8::from(*executable));
        bytes.extend_from_slice(&u64::try_from(content.len()).unwrap_or(0).to_le_bytes());
        bytes.extend_from_slice(content);
    }
    bytes
}

/// The entries of an [`archive`], or `None` for other bytes.
fn read_archive(bytes: &[u8]) -> Option<Vec<(String, Vec<u8>, bool)>> {
    let mut rest = bytes.strip_prefix(ARCHIVE_MAGIC)?;
    let mut entries = Vec::new();
    while !rest.is_empty() {
        let end = rest.iter().position(|byte| *byte == 0)?;
        let name = String::from_utf8(rest[..end].to_vec()).ok()?;
        let executable = *rest.get(end + 1)? == 1;
        let length: [u8; 8] = rest.get(end + 2..end + 10)?.try_into().ok()?;
        let length = usize::try_from(u64::from_le_bytes(length)).ok()?;
        let content = rest.get(end + 10..end + 10 + length)?.to_vec();
        rest = &rest[end + 10 + length..];
        entries.push((name, content, executable));
    }
    Some(entries)
}

/// `path` after following links, if it leads to something.
fn resolve(nodes: &BTreeMap<PathBuf, Node>, path: &Path) -> Option<PathBuf> {
    let mut current = path.to_path_buf();
    for _hop in 0..LINK_HOPS {
        match nodes.get(&current)? {
            Node::Link(target) => {
                current = if target.is_absolute() {
                    target.clone()
                } else {
                    current.parent()?.join(target)
                };
            }
            Node::Dir | Node::File { .. } => return Some(current),
        }
    }
    None
}

/// What [`Entry`] a node is.
fn entry_of(node: Option<&Node>) -> Entry {
    match node {
        None => Entry::Missing,
        Some(Node::Dir) => Entry::Dir,
        Some(Node::File { executable, .. }) => Entry::File {
            executable: *executable,
        },
        Some(Node::Link(target)) => Entry::Link {
            target: target.clone(),
        },
    }
}

/// Every missing parent of `path`, as directories.
fn make_parents(nodes: &mut BTreeMap<PathBuf, Node>, path: &Path) {
    for ancestor in path.ancestors().skip(1) {
        if ancestor.as_os_str().is_empty() {
            break;
        }
        nodes.entry(ancestor.to_path_buf()).or_insert(Node::Dir);
    }
}

/// The refusal of a write whose parent directory is missing.
fn need_parent(nodes: &BTreeMap<PathBuf, Node>, path: &Path) -> Result<(), cw_base::Error> {
    match path.parent() {
        Some(parent) if matches!(nodes.get(parent), Some(Node::Dir)) => Ok(()),
        _ => Err(failure(
            cw_base::Kind::Io,
            "io_error",
            format!("cannot write {}: its directory is missing", path.display()),
        )),
    }
}

/// The refusal of what is at `path`.
fn occupied(path: &Path, node: &Node) -> cw_base::Error {
    failure(
        cw_base::Kind::Refused,
        "path_occupied",
        format!(
            "{} holds {:?}; it was left alone",
            path.display(),
            entry_of(Some(node))
        ),
    )
}
