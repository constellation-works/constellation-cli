'use strict';

const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const pkg = require('../package.json');

// The user's cache directory, which may be a symlink of their own making.
function cacheRoot() {
  const configured = process.env.XDG_CACHE_HOME;
  return configured && path.isAbsolute(configured) ? configured : path.join(os.homedir(), '.cache');
}

// The package's directories below the cache root, outermost first. Separate
// releases and architectures so an upgrade never runs an old binary.
function cacheLevels() {
  return ['constellation', 'npm', pkg.version, `${process.platform}-${process.arch}`];
}

function cacheBinDir() {
  return path.join(cacheRoot(), ...cacheLevels());
}

function unsafe(file, problem) {
  return new Error(`refusing the binary cache: ${file} ${problem}`);
}

function lstatIfPresent(file) {
  try {
    return fs.lstatSync(file);
  } catch (err) {
    if (err.code === 'ENOENT') return null;
    throw err;
  }
}

// Refuses a path another local user could have placed or can change.
function assertPrivate(file, stats, kind) {
  if (stats.isSymbolicLink()) throw unsafe(file, 'is a symbolic link');
  if (kind === 'directory' ? !stats.isDirectory() : !stats.isFile()) throw unsafe(file, `is not a regular ${kind}`);
  if (process.geteuid && stats.uid !== process.geteuid()) throw unsafe(file, 'is owned by another user');
  if (stats.mode & 0o022) throw unsafe(file, 'is writable by group or others');
}

// Matches standard POSIX SYMLOOP_MAX so symlink chains terminate predictably.
const MAX_SYMLINK_HOPS = 40;

function assertRootOwner(file, stats) {
  if (process.geteuid && stats.uid !== process.geteuid() && stats.uid !== 0) {
    throw unsafe(file, 'is owned by another user');
  }
}

function assertRootDir(dir, stats) {
  if (!stats.isDirectory()) throw unsafe(dir, 'is not a directory');
  assertRootOwner(dir, stats);
  if (stats.mode & 0o1000) return; // The next entry must still pass its own ownership check.
  if (stats.mode & 0o002) throw unsafe(dir, 'is writable by others without the sticky bit');
  if (stats.mode & 0o020) throw unsafe(dir, 'is writable by group without the sticky bit');
}

// The cache root is shared with other programs, so it need not be private, but
// nobody else may be able to replace what this package keeps in it.
function assertRoot(dir) {
  const stats = fs.lstatSync(dir);
  assertRootDir(dir, stats);
  return stats;
}

function splitPath(target) {
  const root = path.parse(target).root;
  const names = target.slice(root.length).split(path.sep).filter(Boolean);
  return { root, names };
}

function makeDirectory(dir) {
  try {
    fs.mkdirSync(dir, { mode: 0o700 });
  } catch (err) {
    if (err.code !== 'EEXIST') throw err;
  }
}

// Walk and resolve the cache root one component at a time from the filesystem
// root, checking every traversed directory and symbolic-link owner before
// creating anything, then use only the resolved physical path.
function checkedRoot(create) {
  const raw = cacheRoot();
  const { root: startRoot, names: startNames } = splitPath(raw);
  if (!startRoot) throw unsafe(raw, 'cannot be resolved');
  let current = startRoot;
  let currentStats = assertRoot(current);
  const pending = startNames.map((name) => ({ name, fromLink: false }));
  let hops = 0;
  while (pending.length > 0) {
    const entry = pending.shift();
    if (entry.name === '.') continue;
    if (entry.name === '..') {
      current = path.dirname(current);
      currentStats = assertRoot(current);
      continue;
    }
    const next = path.join(current, entry.name);
    const stats = lstatIfPresent(next);
    if (!stats) {
      if (entry.fromLink) throw unsafe(next, 'is a dangling symbolic link');
      const missing = [entry.name, ...pending.map((item) => item.name)];
      for (const name of missing) {
        if (!name || name === '..' || name === '.') {
          throw unsafe(path.join(current, ...missing), 'cannot be resolved');
        }
      }
      if (!create) return null;
      for (const name of missing) {
        current = path.join(current, name);
        makeDirectory(current);
        currentStats = assertRoot(current);
      }
      return current;
    }
    if (stats.isSymbolicLink()) {
      if (currentStats.mode & 0o022) {
        throw unsafe(next, 'is a symbolic link inside a directory writable by group or others');
      }
      assertRootOwner(next, stats);
      hops += 1;
      if (hops > MAX_SYMLINK_HOPS) throw unsafe(next, 'traverses too many symbolic links');
      const target = fs.readlinkSync(next);
      const { root: targetRoot, names: targetNames } = splitPath(target);
      if (targetRoot) {
        currentStats = assertRoot(targetRoot);
        current = targetRoot;
      }
      pending.unshift(...targetNames.map((name) => ({ name, fromLink: true })));
      continue;
    }
    assertRootDir(next, stats);
    current = next;
    currentStats = stats;
  }
  return current;
}

// Package directories have stricter permissions than the shared cache root.
// Refuse unsafe entries before tightening permissions on an existing directory.
function checkCacheDir({ create = false } = {}) {
  let dir = checkedRoot(create);
  if (!dir) return null;
  for (const level of cacheLevels()) {
    dir = path.join(dir, level);
    if (create) makeDirectory(dir);
    const stats = lstatIfPresent(dir);
    if (!stats) return null;
    assertPrivate(dir, stats, 'directory');
    if (create) fs.chmodSync(dir, 0o700);
  }
  return dir;
}

// The bytes of a private regular file, read through one descriptor that does
// not follow a link, or null when there is no such file.
function readPrivateFile(file) {
  const found = lstatIfPresent(file);
  if (!found) return null;
  assertPrivate(file, found, 'file');
  const fd = fs.openSync(file, fs.constants.O_RDONLY | fs.constants.O_NOFOLLOW | fs.constants.O_NONBLOCK);
  try {
    assertPrivate(file, fs.fstatSync(fd), 'file');
    return fs.readFileSync(fd);
  } finally {
    fs.closeSync(fd);
  }
}

// Refuses a link where the binary is about to be written.
function assertNotLink(file) {
  if (lstatIfPresent(file)?.isSymbolicLink()) throw unsafe(file, 'is a symbolic link');
}

module.exports = { assertNotLink, cacheBinDir, checkCacheDir, readPrivateFile };
