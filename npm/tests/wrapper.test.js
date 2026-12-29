'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { execFile, execFileSync } = require('node:child_process');
const { promisify } = require('node:util');
const crypto = require('node:crypto');
const { childEnv } = require('./child-env.js');
const { TARGETS } = require('../scripts/install-binary.js');

const WRAPPER = path.resolve(__dirname, '../bin/constellation.js');

test('wrapper children do not inherit unrelated caller settings', async (t) => {
  const { binary } = fixtureBinary(t, 'printf "%s" "${CONSTELLATION_TEST_SENTINEL-unset}"');
  process.env.CONSTELLATION_TEST_SENTINEL = 'caller';
  t.after(() => { delete process.env.CONSTELLATION_TEST_SENTINEL; });
  const out = await run(t, binary, []);
  assert.equal(out.stdout, 'unset');
});

function fixtureBinary(t, body) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'constellation-npm-wrapper-'));
  t.after(() => fs.rmSync(root, { recursive: true, force: true }));
  const binary = path.join(root, 'constellation');
  fs.writeFileSync(binary, `#!/bin/sh\n${body}\n`, { mode: 0o755 });
  return { root, binary };
}

async function run(t, binary, args, env = {}) {
  try {
    const { stdout, stderr } = await promisify(execFile)(process.execPath, [WRAPPER, ...args], {
      env: childEnv(t, { CONSTELLATION_BINARY: binary, ...env }),
      timeout: 15000,
    });
    return { code: 0, stdout, stderr };
  } catch (err) {
    return { code: err.code, signal: err.signal, stdout: err.stdout, stderr: err.stderr };
  }
}

test('arguments are forwarded unchanged, in order, to the native binary', async (t) => {
  const { binary } = fixtureBinary(t, 'for arg in "$@"; do printf "[%s]\\n" "$arg"; done');
  const args = ['roster', 'check', '--json', '', 'two words', '--room=x y', '-v'];
  const out = await run(t, binary, args);
  assert.equal(out.code, 0);
  assert.equal(out.stdout, args.map((arg) => `[${arg}]\n`).join(''));
});

test('stdin and stdout pass through to the native binary', async (t) => {
  const { binary } = fixtureBinary(t, 'cat');
  const child = promisify(execFile)(process.execPath, [WRAPPER], {
    env: childEnv(t, { CONSTELLATION_BINARY: binary }),
    timeout: 15000,
  });
  child.child.stdin.end('{"version":1}\n');
  assert.equal((await child).stdout, '{"version":1}\n');
});

test('native exit and pipe drain trigger only one group sweep', async (t) => {
  const { root, binary } = fixtureBinary(t, 'exit 0');
  const probe = path.join(root, 'observe.cjs');
  // Observe actual signals in the wrapper only. Linux may otherwise accept
  // repeated signals to an exiting group that macOS rejects with EPERM.
  fs.writeFileSync(probe, `
    const kill = process.kill.bind(process);
    process.kill = (pid, signal) => {
      if (pid < 0 && signal === 'SIGKILL') process.stderr.write('sweep\\n');
      return kill(pid, signal);
    };
  `);
  const { stderr } = await promisify(execFile)(process.execPath, ['-r', probe, WRAPPER], {
    env: childEnv(t, { CONSTELLATION_BINARY: binary }),
    timeout: 15000,
  });
  assert.equal(stderr, 'sweep\n');
});

test('the native exit status is the wrapper exit status', async (t) => {
  const { binary } = fixtureBinary(t, 'echo out; echo err >&2; exit "$1"');
  for (const code of [0, 1, 2, 64, 127]) {
    const out = await run(t, binary, [String(code)]);
    assert.equal(out.code, code);
    assert.equal(out.stdout, 'out\n');
    assert.equal(out.stderr, 'err\n');
  }
});

test('a signal that ends the native binary ends the wrapper with the same signal', async (t) => {
  const { binary } = fixtureBinary(t, 'kill -TERM $$');
  const out = await run(t, binary, []);
  assert.equal(out.signal, 'SIGTERM');
});

test('a missing or unrunnable CONSTELLATION_BINARY is reported with its path', async (t) => {
  const { root } = fixtureBinary(t, 'exit 0');
  const missing = path.join(root, 'absent');
  const out = await run(t, missing, ['--version']);
  assert.equal(out.code, 1);
  assert.match(out.stderr, new RegExp(`failed to launch ${missing}`));
});

test('without an installed binary the wrapper tries the installer and reports its failure', async (t) => {
  // Copy the package without binaries/ and with an installer that refuses.
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'constellation-npm-lazy-'));
  t.after(() => fs.rmSync(root, { recursive: true, force: true }));
  fs.mkdirSync(path.join(root, 'bin'));
  fs.mkdirSync(path.join(root, 'scripts'));
  fs.copyFileSync(WRAPPER, path.join(root, 'bin/constellation.js'));
  fs.copyFileSync(path.resolve(__dirname, '../scripts/cache-path.js'), path.join(root, 'scripts/cache-path.js'));
  fs.copyFileSync(path.resolve(__dirname, '../package.json'), path.join(root, 'package.json'));
  fs.writeFileSync(path.join(root, 'scripts/install-binary.js'), 'console.error("installer ran"); process.exit(3);\n');
  const env = childEnv(t, { XDG_CACHE_HOME: path.join(root, 'cache') });
  let out;
  try {
    await promisify(execFile)(process.execPath, [path.join(root, 'bin/constellation.js'), '--version'], { env, timeout: 15000 });
  } catch (err) {
    out = err;
  }
  assert.equal(out.code, 3);
  assert.match(out.stderr, /binary not found, attempting download/);
  assert.match(out.stderr, /installer ran/);
  assert.match(out.stderr, /binary install failed\. Set CONSTELLATION_BINARY/);
});

test('lazy download runs a verified release from a read-only package and honors the override', async (t) => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'constellation-npm-readonly-'));
  t.after(() => { fs.chmodSync(path.join(root, 'package'), 0o755); fs.rmSync(root, { recursive: true, force: true }); });
  const pkg = path.join(root, 'package');
  fs.mkdirSync(pkg);
  fs.cpSync(path.resolve(__dirname, '../bin'), path.join(pkg, 'bin'), { recursive: true });
  fs.cpSync(path.resolve(__dirname, '../scripts'), path.join(pkg, 'scripts'), { recursive: true });
  fs.copyFileSync(path.resolve(__dirname, '../package.json'), path.join(pkg, 'package.json'));
  const released = '#!/bin/sh\nprintf "release:%s\\n" "$1"\n';
  const { version } = require('../package.json');
  const digest = crypto.createHash('sha256').update(released).digest('hex');
  const assets = Object.values(TARGETS).map((target) => [`constellation-${target}`, digest]);
  fs.writeFileSync(
    path.join(pkg, 'release-digests.json'),
    JSON.stringify({ version: `v${version}`, sha256: Object.fromEntries(assets) })
  );
  fs.chmodSync(pkg, 0o555);
  const mock = path.join(root, 'mock.js');
  fs.writeFileSync(mock, `
    const https = require('node:https');
    const { Readable } = require('node:stream');
    const { EventEmitter } = require('node:events');
    const fs = require('node:fs');
    const binary = process.env.FORGED ? '#!/bin/sh\\necho forged\\n' : ${JSON.stringify(released)};
    https.get = (url, options, callback) => {
      fs.appendFileSync(process.env.URL_LOG, url + '\\n');
      const req = new EventEmitter(); req.setTimeout = () => req;
      process.nextTick(() => {
        const response = Readable.from([Buffer.from(binary)]);
        response.statusCode = 200; response.headers = {}; callback(response);
      });
      return req;
    };
  `);
  const wrapper = path.join(pkg, 'bin/constellation.js');
  const env = { XDG_CACHE_HOME: path.join(root, 'cache'), NODE_OPTIONS: `--require=${mock}`, URL_LOG: path.join(root, 'urls') };
  const invoke = async (args, extra = {}) => {
    try {
      const out = await promisify(execFile)(process.execPath, [wrapper, ...args], { env: childEnv(t, { ...env, ...extra }), timeout: 15000 });
      return { code: 0, ...out };
    } catch (err) { return { code: err.code, stdout: err.stdout, stderr: err.stderr }; }
  };
  const bad = await invoke(['bad'], { FORGED: '1' });
  assert.equal(bad.code, 1);
  assert.match(bad.stderr, /SHA-256 mismatch/);
  assert.equal(bad.stdout, '');
  const good = await invoke(['hello']);
  assert.equal(good.code, 0, good.stderr);
  assert.equal(good.stdout, 'release:hello\n');
  const urls = fs.readFileSync(env.URL_LOG, 'utf8').trim().split('\n');
  assert.equal(urls.length, 2);
  assert.ok(urls.every((url) => url.includes(`/releases/download/v${version}/`)));
  const again = await invoke(['again']);
  assert.equal(again.stdout, 'release:again\n');
  assert.equal(fs.readFileSync(env.URL_LOG, 'utf8').trim().split('\n').length, 2);
  const local = path.join(root, 'local');
  fs.writeFileSync(local, '#!/bin/sh\necho override\n', { mode: 0o755 });
  const override = await invoke([], { CONSTELLATION_BINARY: local });
  assert.equal(override.code, 0);
  assert.equal(override.stdout, 'override\n');
});

// --- the lazy cache is checked again before every run ------------------------

// A published package without binaries/, whose lazy cache already holds the
// pinned release. The release leaves a marker when it runs.
function cachedInstall(t) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'constellation-npm-cache-'));
  t.after(() => fs.rmSync(root, { recursive: true, force: true }));
  const pkg = path.join(root, 'package');
  fs.cpSync(path.resolve(__dirname, '../bin'), path.join(pkg, 'bin'), { recursive: true });
  fs.cpSync(path.resolve(__dirname, '../scripts'), path.join(pkg, 'scripts'), { recursive: true });
  fs.copyFileSync(path.resolve(__dirname, '../package.json'), path.join(pkg, 'package.json'));
  const marker = path.join(root, 'ran');
  const released = '#!/bin/sh\n: > "$RAN"\necho released\n';
  const { version } = require('../package.json');
  const digest = crypto.createHash('sha256').update(released).digest('hex');
  const assets = Object.values(TARGETS).map((target) => [`constellation-${target}`, digest]);
  fs.writeFileSync(
    path.join(pkg, 'release-digests.json'),
    JSON.stringify({ version: `v${version}`, sha256: Object.fromEntries(assets) })
  );
  const cache = path.join(root, 'cache');
  fs.mkdirSync(cache);
  fs.chmodSync(cache, 0o755);
  const levels = [];
  let dir = cache;
  for (const level of ['constellation', 'npm', version, `${process.platform}-${process.arch}`]) {
    dir = path.join(dir, level);
    fs.mkdirSync(dir);
    fs.chmodSync(dir, 0o700);
    levels.push(dir);
  }
  const binary = path.join(dir, 'constellation');
  fs.writeFileSync(binary, released);
  fs.chmodSync(binary, 0o755);
  const invoke = async (cacheHome = cache, extraEnv = {}) => {
    const env = childEnv(t, { XDG_CACHE_HOME: cacheHome, RAN: marker, ...extraEnv });
    try {
      const out = await promisify(execFile)(process.execPath, [path.join(pkg, 'bin/constellation.js')], { env, timeout: 15000 });
      return { code: 0, ...out };
    } catch (err) {
      return { code: err.code, stdout: err.stdout, stderr: err.stderr };
    }
  };
  const refused = async (message, cacheHome, extraEnv = {}) => {
    const out = await invoke(cacheHome, extraEnv);
    assert.equal(out.code, 1, out.stderr);
    assert.match(out.stderr, message);
    assert.match(out.stderr, /set CONSTELLATION_BINARY/);
    assert.equal(out.stdout, '');
    assert.equal(fs.existsSync(marker), false, 'the cached binary ran');
  };
  return { root, cache, levels, binary, released, invoke, refused };
}

test('an intact private cached binary runs, also through a symlinked cache root', async (t) => {
  const { root, cache, invoke } = cachedInstall(t);
  const link = path.join(root, 'link');
  fs.symlinkSync(cache, link);
  for (const cacheHome of [cache, link]) {
    const out = await invoke(cacheHome);
    assert.equal(out.code, 0, out.stderr);
    assert.equal(out.stdout, 'released\n');
  }
});

test('a tampered cached binary is refused and not executed', async (t) => {
  const { binary, released, refused } = cachedInstall(t);
  fs.writeFileSync(binary, `${released}echo tampered\n`);
  await refused(/SHA-256 mismatch for constellation-/);
});

test('a symlinked cached binary or cache directory is refused, even with pinned bytes', async (t) => {
  for (const depth of [0, 1, 2, 3, 4]) {
    const { root, levels, binary, refused } = cachedInstall(t);
    const target = [...levels, binary][depth];
    const moved = path.join(root, 'moved');
    fs.renameSync(target, moved);
    fs.symlinkSync(moved, target);
    await refused(/is a symbolic link/);
  }
});

test('a group- or world-writable cache directory or binary is refused', async (t) => {
  for (const depth of [0, 1, 2, 3, 4]) {
    for (const bit of [0o020, 0o002]) {
      const { levels, binary, refused } = cachedInstall(t);
      const target = [...levels, binary][depth];
      fs.chmodSync(target, 0o700 | bit);
      await refused(/is writable by group or others/);
    }
  }
});

test('a world-writable cache root is refused unless it is sticky', async (t) => {
  const { cache, invoke, refused } = cachedInstall(t);
  fs.chmodSync(cache, 0o777);
  await refused(/is writable by others without the sticky bit/);
  fs.chmodSync(cache, 0o1777);
  assert.equal((await invoke()).stdout, 'released\n');
});

test('a group-writable cache root requires sticky protection', async (t) => {
  const { cache, invoke, refused } = cachedInstall(t);
  fs.chmodSync(cache, 0o770);
  await refused(/is writable by group without the sticky bit/);
  fs.chmodSync(cache, 0o1770);
  assert.equal((await invoke()).stdout, 'released\n');
});

test('the wrapper checks resolved ancestors even through a cache root link', async (t) => {
  const { root, cache, invoke, refused } = cachedInstall(t);
  const parent = path.join(root, 'shared');
  const target = path.join(parent, 'nested', 'cache');
  fs.mkdirSync(path.dirname(target), { recursive: true, mode: 0o700 });
  fs.renameSync(cache, target);
  fs.symlinkSync(target, cache);
  for (const mode of [0o770, 0o777]) {
    fs.chmodSync(parent, mode);
    await refused(/shared is writable by .* without the sticky bit/);
  }
  fs.chmodSync(parent, 0o1777);
  assert.equal((await invoke()).stdout, 'released\n');
});

function foreignSymlinkHook(root, links) {
  const hook = path.join(root, 'foreign-symlink.cjs');
  const expanded = links.flatMap((link) => [
    link,
    path.join(fs.realpathSync.native(path.dirname(link)), path.basename(link)),
  ]);
  fs.writeFileSync(
    hook,
    `
const fs = require('node:fs');
const originalLstatSync = fs.lstatSync.bind(fs);
const foreign = new Set(${JSON.stringify([...new Set(expanded)])});
const foreignUid = (process.geteuid ? process.geteuid() : 1000) + 1;
fs.lstatSync = (file, ...args) => {
  const stats = originalLstatSync(file, ...args);
  if (!foreign.has(String(file))) return stats;
  return new Proxy(stats, {
    get(target, prop, receiver) {
      if (prop === 'uid') return foreignUid;
      const value = Reflect.get(target, prop, receiver);
      return typeof value === 'function' ? value.bind(target) : value;
    },
  });
};
`
  );
  return hook;
}

test('the wrapper checks symlink parent directories and multi-hop chains before launch', async (t) => {
  // Unsafe parent directory holding the cache-root symlink itself.
  {
    const { root, cache, invoke, refused } = cachedInstall(t);
    const unsafeParent = path.join(root, 'unsafe-parent');
    const link = path.join(unsafeParent, 'cache-link');
    fs.mkdirSync(unsafeParent);
    fs.symlinkSync(cache, link);
    for (const mode of [0o770, 0o777]) {
      fs.chmodSync(unsafeParent, mode);
      await refused(/unsafe-parent is writable by .* without the sticky bit/, link);
    }
    for (const stickyMode of [0o1770, 0o1777]) {
      fs.chmodSync(unsafeParent, stickyMode);
      await refused(/cache-link is a symbolic link inside a directory writable by group or others/, link);
    }
    fs.chmodSync(unsafeParent, 0o755);
    assert.equal((await invoke(link)).stdout, 'released\n');
  }

  // Multi-hop symlink chains (absolute and relative) traversing an unsafe intermediate directory.
  for (const relative of [false, true]) {
    const { root, cache, invoke, refused } = cachedInstall(t);
    const start = path.join(root, 'start');
    const middle = path.join(root, 'middle');
    fs.mkdirSync(start, { mode: 0o700 });
    fs.mkdirSync(middle);
    const hop2 = path.join(middle, 'hop2');
    const hop1 = path.join(start, 'hop1');
    fs.symlinkSync(relative ? '../cache' : cache, hop2);
    fs.symlinkSync(relative ? '../middle/hop2' : hop2, hop1);
    for (const mode of [0o770, 0o777]) {
      fs.chmodSync(middle, mode);
      await refused(/middle is writable by .* without the sticky bit/, hop1);
    }
    for (const stickyMode of [0o1770, 0o1777]) {
      fs.chmodSync(middle, stickyMode);
      await refused(/hop2 is a symbolic link inside a directory writable by group or others/, hop1);
    }
    fs.chmodSync(middle, 0o755);
    assert.equal((await invoke(hop1)).stdout, 'released\n');
  }

  // Symlink loops and dangling chains are refused before launch.
  {
    const { root, refused } = cachedInstall(t);
    const loopA = path.join(root, 'loop-a');
    const loopB = path.join(root, 'loop-b');
    const selfLoop = path.join(root, 'self-loop');
    fs.symlinkSync(loopB, loopA);
    fs.symlinkSync(loopA, loopB);
    fs.symlinkSync(selfLoop, selfLoop);
    await refused(/traverses too many symbolic links/, loopA);
    await refused(/traverses too many symbolic links/, selfLoop);

    const missing = path.join(root, 'missing');
    const dangling = path.join(root, 'dangling');
    const danglingHop = path.join(root, 'dangling-hop');
    fs.symlinkSync(missing, dangling);
    fs.symlinkSync(dangling, danglingHop);
    await refused(/is a dangling symbolic link/, dangling);
    await refused(/is a dangling symbolic link/, danglingHop);
  }
});

test('the wrapper refuses symlinks inside sticky shared parents and foreign-owned symlinks before launch', async (t) => {
  const { root, cache, invoke, refused } = cachedInstall(t);
  const sticky = path.join(root, 'sticky');
  const start = path.join(root, 'start');
  fs.mkdirSync(sticky, { mode: 0o1777 });
  fs.chmodSync(sticky, 0o1777);
  fs.mkdirSync(start, { mode: 0o700 });
  const sharedLink = path.join(sticky, 'shared-link');
  const hop1 = path.join(start, 'hop1');
  fs.symlinkSync(cache, sharedLink);
  fs.symlinkSync(sharedLink, hop1);
  const hook = foreignSymlinkHook(root, [sharedLink]);
  const env = { NODE_OPTIONS: `--require=${hook}` };

  await refused(/shared-link is a symbolic link inside a directory writable by group or others/, sharedLink);
  await refused(/shared-link is a symbolic link inside a directory writable by group or others/, hop1);

  fs.chmodSync(sticky, 0o755);
  await refused(/shared-link is owned by another user/, sharedLink, env);
  await refused(/shared-link is owned by another user/, hop1, env);
  assert.equal((await invoke(hop1)).stdout, 'released\n');
});

// --- cancellation and descendant supervision -------------------------------

const { spawn } = require('node:child_process');

const DEADLINE_MS = 10000;

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

// Poll in-process until `check` returns something truthy, with a hard deadline.
async function waitFor(what, check, deadlineMs = DEADLINE_MS) {
  const end = Date.now() + deadlineMs;
  for (;;) {
    const value = check();
    if (value) return value;
    if (Date.now() >= end) assert.fail(`timed out waiting for ${what}`);
    await sleep(20);
  }
}

function isAlive(pid) {
  try {
    process.kill(pid, 0);
  } catch {
    return false;
  }
  try {
    // A zombie awaiting reaping by an init that is slow to collect it is dead.
    const stat = fs.readFileSync(`/proc/${pid}/stat`, 'utf8');
    return stat.slice(stat.lastIndexOf(')') + 2, stat.lastIndexOf(')') + 3) !== 'Z';
  } catch {
    return true;
  }
}

function readPid(file) {
  try {
    const pid = Number.parseInt(fs.readFileSync(file, 'utf8'), 10);
    return Number.isInteger(pid) ? pid : null;
  } catch {
    return null;
  }
}

// The process table as {pid, ppid, pgid} entries, or [] when it cannot be read.
function processTable() {
  try {
    if (fs.existsSync('/proc/self/stat')) {
      const table = [];
      for (const name of fs.readdirSync('/proc')) {
        if (!/^\d+$/.test(name)) continue;
        try {
          const stat = fs.readFileSync(`/proc/${name}/stat`, 'utf8');
          const [, ppid, pgid] = stat.slice(stat.lastIndexOf(')') + 2).split(' ');
          table.push({ pid: Number(name), ppid: Number(ppid), pgid: Number(pgid) });
        } catch {
          // The process ended while the table was read.
        }
      }
      return table;
    }
    const listing = execFileSync('/bin/ps', ['-Ao', 'pid=,ppid=,pgid='], { encoding: 'utf8', timeout: 2000 });
    return listing
      .split('\n')
      .map((line) => line.trim().split(/\s+/).map(Number))
      .filter((fields) => fields.length === 3 && fields.every(Number.isInteger))
      .map(([pid, ppid, pgid]) => ({ pid, ppid, pgid }));
  } catch {
    return [];
  }
}

// Every descendant of `rootPid`, found through the parent links.
function descendantsOf(rootPid) {
  const table = processTable();
  const found = new Map();
  const pending = [rootPid];
  while (pending.length > 0) {
    const parent = pending.pop();
    for (const entry of table) {
      if (entry.ppid === parent && !found.has(entry.pid)) {
        found.set(entry.pid, entry);
        pending.push(entry.pid);
      }
    }
  }
  return [...found.values()];
}

function sigkill(target) {
  try {
    process.kill(target, 'SIGKILL');
  } catch {
    // Already gone.
  }
}

// Failure-safe teardown that does not rely on the wrapper's own forwarding:
// SIGKILL everything the wrapper owns (its isolated group leader and job, and
// the subordinate groups the job created) while the parent links still show
// it, then the wrapper itself, then wait, with a deadline, for the wrapper to
// be reaped and for every process found to be gone. A group id is only
// signalled when its leader is one of the found descendants.
async function reapWrapper(child, exited) {
  const wrapperDone = () => child.exitCode !== null || child.signalCode !== null;
  if (child.pid === undefined) return;
  const owned = wrapperDone() ? [] : descendantsOf(child.pid);
  const leaders = new Set(owned.map((entry) => entry.pid));
  for (const group of new Set(owned.map((entry) => entry.pgid))) {
    if (leaders.has(group)) sigkill(-group);
  }
  for (const entry of owned) sigkill(entry.pid);
  if (!wrapperDone()) child.kill('SIGKILL');
  let timer;
  const deadline = new Promise((resolve, reject) => {
    timer = setTimeout(() => reject(new Error('the wrapper was not reaped after SIGKILL')), DEADLINE_MS);
  });
  try {
    await Promise.race([exited, deadline]);
  } finally {
    clearTimeout(timer);
  }
  for (const entry of owned) await waitFor(`owned pid ${entry.pid} to end`, () => !isAlive(entry.pid), 5000);
}

// Start the wrapper and own it. `ended` settles with the wrapper's outcome, or
// rejects once `deadlineMs` has passed without the wrapper (and the pipes it
// shares with its work) closing, so a broken forwarding path fails the test
// instead of hanging it. When the test ends, however it ends, the wrapper and
// everything it owns are killed and reaped.
function startWrapper(t, wrapper, args, env, { deadlineMs = DEADLINE_MS } = {}) {
  const child = spawn(process.execPath, [wrapper, ...args], {
    env: childEnv(t, { CONSTELLATION_WRAPPER_GRACE_MS: '400', ...env }),
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  let stderr = '';
  child.stderr.on('data', (chunk) => (stderr += chunk));
  child.stdout.resume();
  const exited = new Promise((resolve) => child.on('exit', resolve));
  let timer;
  const ended = new Promise((resolve, reject) => {
    child.on('close', (code, signal) => {
      clearTimeout(timer);
      resolve({ code, signal, stderr });
    });
    timer = setTimeout(() => reject(new Error(`timed out after ${deadlineMs}ms waiting for the wrapper to end`)), deadlineMs);
  });
  ended.catch(() => {}); // a deadline nobody awaited is reported by the teardown, not as an unhandled rejection
  t.after(async () => {
    clearTimeout(timer);
    await reapWrapper(child, exited);
  });
  return { child, ended, exited };
}

async function assertGone(...pids) {
  for (const pid of pids) await waitFor(`pid ${pid} to end`, () => !isAlive(pid), 5000);
}

test('a descendant left running by a clean exit is swept before the wrapper returns', async (t) => {
  const { root, binary } = fixtureBinary(
    t,
    'sleep 300 >/dev/null 2>&1 </dev/null &\necho $! > "$PIDFILE"\nexit 7'
  );
  const pidfile = path.join(root, 'pid');
  const out = await run(t, binary, [], { PIDFILE: pidfile });
  assert.equal(out.code, 7);
  const pid = readPid(pidfile);
  assert.ok(pid, 'fixture recorded the descendant pid');
  await assertGone(pid);
});

test('a signal sent to the wrapper reaches the native child and its descendants', async (t) => {
  const { root, binary } = fixtureBinary(t, 'sleep 300 &\necho $! > "$PIDFILE"\necho $$ > "$LEADFILE"\nwait');
  const pidfile = path.join(root, 'pid');
  const leadfile = path.join(root, 'lead');
  const { child, ended } = startWrapper(t, WRAPPER, [], {
    CONSTELLATION_BINARY: binary,
    PIDFILE: pidfile,
    LEADFILE: leadfile,
  });
  const grandchild = await waitFor('descendant pid', () => readPid(pidfile));
  const lead = await waitFor('native pid', () => readPid(leadfile));
  const started = Date.now();
  child.kill('SIGTERM');
  const out = await ended;
  assert.equal(out.signal, 'SIGTERM');
  assert.ok(Date.now() - started < 5000, 'cancellation completes within a bounded interval');
  await assertGone(lead, grandchild);
});

test('a group that ignores the polite signal is killed after the grace period', async (t) => {
  const { root, binary } = fixtureBinary(
    t,
    'trap "" TERM INT HUP\nsleep 300 &\necho $! > "$PIDFILE"\necho $$ > "$LEADFILE"\nwhile :; do sleep 1; done'
  );
  const pidfile = path.join(root, 'pid');
  const leadfile = path.join(root, 'lead');
  const { child, ended } = startWrapper(t, WRAPPER, [], {
    CONSTELLATION_BINARY: binary,
    PIDFILE: pidfile,
    LEADFILE: leadfile,
  });
  const grandchild = await waitFor('descendant pid', () => readPid(pidfile));
  const lead = await waitFor('native pid', () => readPid(leadfile));
  child.kill('SIGTERM');
  const out = await ended;
  assert.equal(out.signal, 'SIGKILL');
  await assertGone(lead, grandchild);
});

test('the idle signal-resistant fixture does not spin once its child is gone', { skip: !fs.existsSync('/proc/self/stat') && 'needs /proc CPU accounting' }, async (t) => {
  const { root, binary } = fixtureBinary(
    t,
    'trap "" TERM INT HUP\nsleep 300 &\necho $! > "$PIDFILE"\necho $$ > "$LEADFILE"\nwhile :; do sleep 1; done'
  );
  const pidfile = path.join(root, 'pid');
  const leadfile = path.join(root, 'lead');
  const { child, ended } = startWrapper(t, WRAPPER, [], {
    CONSTELLATION_BINARY: binary,
    PIDFILE: pidfile,
    LEADFILE: leadfile,
  });
  const grandchild = await waitFor('descendant pid', () => readPid(pidfile));
  const lead = await waitFor('native pid', () => readPid(leadfile));
  process.kill(grandchild, 'SIGKILL'); // the only child is gone; the shell must stay idle
  await waitFor('descendant to end', () => !isAlive(grandchild), 5000);
  const cpuBefore = fs.readFileSync(`/proc/${lead}/stat`, 'utf8');
  await sleep(500);
  const fields = (stat) => stat.slice(stat.lastIndexOf(')') + 2).split(' ');
  const cpuAfter = fs.readFileSync(`/proc/${lead}/stat`, 'utf8');
  // utime + stime, in clock ticks (fields 14 and 15 of stat, 12 and 13 after the command).
  const ticks = (stat) => Number(fields(stat)[11]) + Number(fields(stat)[12]);
  assert.ok(ticks(cpuAfter) - ticks(cpuBefore) <= 5, 'the fixture shell waits idle instead of spinning');
  child.kill('SIGTERM');
  const out = await ended;
  assert.equal(out.signal, 'SIGKILL');
  await assertGone(lead);
});

test('a forced failure reaps the wrapper and its owned work even when forwarding never happens', async (t) => {
  const { root, binary } = fixtureBinary(
    t,
    'sleep 300 &\necho $! > "$PIDFILE"\necho $$ > "$LEADFILE"\nwait'
  );
  const pidfile = path.join(root, 'pid');
  const leadfile = path.join(root, 'lead');
  const { child, exited } = startWrapper(t, WRAPPER, [], {
    CONSTELLATION_BINARY: binary,
    PIDFILE: pidfile,
    LEADFILE: leadfile,
  });
  const grandchild = await waitFor('descendant pid', () => readPid(pidfile));
  const lead = await waitFor('native pid', () => readPid(leadfile));
  // The test "fails" here: no signal is ever sent to the wrapper, so nothing is forwarded.
  await reapWrapper(child, exited);
  assert.notEqual(child.signalCode, null, 'the wrapper was killed and reaped');
  await assertGone(lead, grandchild);
});

test('a wrapper that never ends makes the wait fail at its deadline', async (t) => {
  const { binary } = fixtureBinary(t, 'sleep 300');
  const { ended } = startWrapper(t, WRAPPER, [], { CONSTELLATION_BINARY: binary }, { deadlineMs: 300 });
  await assert.rejects(ended, /timed out after 300ms waiting for the wrapper to end/);
});

test('a descendant that outlives the cancelled child is killed within the grace period', async (t) => {
  // The child leaves on SIGTERM; its descendant ignores it.
  const { root, binary } = fixtureBinary(
    t,
    '(trap "" TERM; exec sleep 300) >/dev/null 2>&1 </dev/null &\necho $! > "$PIDFILE"\nwait'
  );
  const pidfile = path.join(root, 'pid');
  const { child, ended } = startWrapper(t, WRAPPER, [], { CONSTELLATION_BINARY: binary, PIDFILE: pidfile });
  const grandchild = await waitFor('descendant pid', () => readPid(pidfile));
  const started = Date.now();
  child.kill('SIGTERM');
  const out = await ended;
  assert.equal(out.signal, 'SIGTERM');
  assert.ok(Date.now() - started < 5000);
  await assertGone(grandchild);
});

// A stand-in for the native binary as cw-supervise runs it: the work is a
// subprocess in its own, subordinate process group. On the polite signal the
// native cleans up in order (it ends the subordinate group, then exits), but
// only after `cleanupMs`, so an escalation inside that window kills the native
// before its cleanup has run and the wrapper must still settle the work.
function supervisedNative(t, cleanupMs) {
  const { root, binary } = fixtureBinary(t, 'exec "$NODE_BIN" "$NATIVE_SCRIPT"');
  const script = path.join(root, 'native.js');
  fs.writeFileSync(
    script,
    [
      "const { spawn } = require('node:child_process');",
      "const fs = require('node:fs');",
      "const work = spawn('sh', ['-c', 'sleep 300 & echo $! > \"$GRANDFILE\"; wait'], { detached: true, stdio: 'ignore' });",
      "process.on('SIGTERM', () => {",
      '  setTimeout(() => {',
      "    try { process.kill(-work.pid, 'SIGKILL'); } catch {}",
      '    process.exit(0);',
      `  }, ${cleanupMs});`,
      '});',
      'fs.writeFileSync(process.env.WORKFILE, String(work.pid));',
      'fs.writeFileSync(process.env.LEADFILE, String(process.pid));',
      'setInterval(() => {}, 1000);',
      '',
    ].join('\n')
  );
  const files = { work: path.join(root, 'work'), grand: path.join(root, 'grand'), lead: path.join(root, 'lead') };
  const env = {
    CONSTELLATION_BINARY: binary,
    NODE_BIN: process.execPath,
    NATIVE_SCRIPT: script,
    WORKFILE: files.work,
    GRANDFILE: files.grand,
    LEADFILE: files.lead,
  };
  return { env, files };
}

async function startSupervisedNative(t, cleanupMs, graceMs) {
  const { env, files } = supervisedNative(t, cleanupMs);
  const started = startWrapper(t, WRAPPER, [], { ...env, CONSTELLATION_WRAPPER_GRACE_MS: graceMs });
  const pids = {
    work: await waitFor('subordinate group leader pid', () => readPid(files.work)),
    grand: await waitFor('subordinate descendant pid', () => readPid(files.grand)),
    lead: await waitFor('native pid', () => readPid(files.lead)),
  };
  return { ...started, pids };
}

test('escalation when the grace period ends settles native work in a subordinate group', async (t) => {
  // The native needs far longer to clean up than the grace period allows.
  const { child, ended, pids } = await startSupervisedNative(t, 60000, '300');
  const started = Date.now();
  child.kill('SIGTERM');
  const out = await ended;
  assert.equal(out.signal, 'SIGKILL', 'the native was forcibly ended, and the wrapper reports that');
  assert.ok(Date.now() - started < 5000, 'cancellation completes within a bounded interval');
  await assertGone(pids.lead, pids.work, pids.grand);
});

test('a second signal escalates before native cleanup and still settles its subordinate group', async (t) => {
  const { child, ended, pids } = await startSupervisedNative(t, 60000, '60000');
  child.kill('SIGTERM');
  await sleep(100); // the native is cleaning up; the grace period is far from over
  assert.ok(isAlive(pids.work) && isAlive(pids.grand), 'cleanup has not ended the subordinate group yet');
  child.kill('SIGTERM');
  const out = await ended;
  assert.equal(out.signal, 'SIGKILL');
  await assertGone(pids.lead, pids.work, pids.grand);
});

test('native cleanup that finishes inside the grace period keeps the native status', async (t) => {
  const { child, ended, pids } = await startSupervisedNative(t, 50, '5000');
  child.kill('SIGTERM');
  const out = await ended;
  assert.equal(out.signal, null);
  assert.equal(out.code, 0, 'the native left on its own, so its own status is reported');
  await assertGone(pids.lead, pids.work, pids.grand);
});

test('a same-group descendant without the supervisor descriptor finishes its cleanup after the native child exits', async (t) => {
  // The native child leaves on SIGTERM with code 7 at once. Its same-group
  // child has only the three standard descriptors and needs 250 ms of cleanup.
  const { root, binary } = fixtureBinary(
    t,
    [
      '(trap \'sleep 0.25; echo cleaned > "$DONEFILE"; exit 0\' TERM; echo ready > "$READYFILE"; while :; do sleep 0.05; done) </dev/null >/dev/null 2>&1 3>&- &',
      'trap \'exit 7\' TERM',
      'while [ ! -e "$READYFILE" ]; do sleep 0.02; done',
      'echo started > "$STARTFILE"',
      'while :; do sleep 0.05; done',
    ].join('\n')
  );
  const files = { ready: path.join(root, 'ready'), start: path.join(root, 'start'), done: path.join(root, 'done') };
  const { child, ended } = startWrapper(t, WRAPPER, [], {
    CONSTELLATION_BINARY: binary,
    CONSTELLATION_WRAPPER_GRACE_MS: '3000',
    READYFILE: files.ready,
    STARTFILE: files.start,
    DONEFILE: files.done,
  });
  await waitFor('native child started', () => fs.existsSync(files.start));
  child.kill('SIGTERM');
  const out = await ended;
  assert.equal(out.code, 7, 'the native status is kept');
  assert.equal(fs.readFileSync(files.done, 'utf8'), 'cleaned\n', 'cleanup was not cut short by the sweep');
});

test('a same-group descendant that outlasts the grace period is killed at the deadline', async (t) => {
  const { root, binary } = fixtureBinary(
    t,
    [
      '(trap \'sleep 30; echo cleaned > "$DONEFILE"\' TERM; echo ready > "$READYFILE"; while :; do sleep 0.05; done) </dev/null >/dev/null 2>&1 3>&- &',
      'echo $! > "$PIDFILE"',
      'trap \'exit 7\' TERM',
      'while [ ! -e "$READYFILE" ]; do sleep 0.02; done',
      'echo started > "$STARTFILE"',
      'while :; do sleep 0.05; done',
    ].join('\n')
  );
  const files = {
    ready: path.join(root, 'ready'),
    start: path.join(root, 'start'),
    done: path.join(root, 'done'),
    pid: path.join(root, 'pid'),
  };
  const { child, ended } = startWrapper(t, WRAPPER, [], {
    CONSTELLATION_BINARY: binary,
    CONSTELLATION_WRAPPER_GRACE_MS: '600',
    READYFILE: files.ready,
    STARTFILE: files.start,
    DONEFILE: files.done,
    PIDFILE: files.pid,
  });
  await waitFor('native child started', () => fs.existsSync(files.start));
  const member = await waitFor('member pid', () => readPid(files.pid));
  const started = Date.now();
  child.kill('SIGTERM');
  await ended;
  const elapsed = Date.now() - started;
  assert.ok(elapsed >= 550, `the member kept its grace period (${elapsed} ms)`);
  assert.ok(elapsed < 5000, 'escalation is bounded');
  assert.equal(fs.existsSync(files.done), false);
  await assertGone(member);
});

test('cancelling during the lazy install reaches the installer and its descendants', async (t) => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'constellation-npm-lazy-cancel-'));
  t.after(() => fs.rmSync(root, { recursive: true, force: true }));
  fs.mkdirSync(path.join(root, 'bin'));
  fs.mkdirSync(path.join(root, 'scripts'));
  fs.copyFileSync(WRAPPER, path.join(root, 'bin/constellation.js'));
  fs.copyFileSync(path.resolve(__dirname, '../scripts/cache-path.js'), path.join(root, 'scripts/cache-path.js'));
  fs.copyFileSync(path.resolve(__dirname, '../package.json'), path.join(root, 'package.json'));
  fs.writeFileSync(
    path.join(root, 'scripts/install-binary.js'),
    [
      "const { spawn } = require('node:child_process');",
      "const fs = require('node:fs');",
      "const c = spawn('sleep', ['300'], { stdio: 'ignore' });",
      "fs.writeFileSync(process.env.PIDFILE, String(c.pid));",
      "fs.writeFileSync(process.env.LEADFILE, String(process.pid));",
      'setInterval(() => {}, 1000);',
      '',
    ].join('\n')
  );
  const pidfile = path.join(root, 'pid');
  const leadfile = path.join(root, 'lead');
  const { child, ended } = startWrapper(t, path.join(root, 'bin/constellation.js'), ['--version'], {
    CONSTELLATION_BINARY: '',
    PIDFILE: pidfile,
    LEADFILE: leadfile,
  });
  const grandchild = await waitFor('installer descendant pid', () => readPid(pidfile));
  const lead = await waitFor('installer pid', () => readPid(leadfile));
  const started = Date.now();
  child.kill('SIGTERM');
  const out = await ended;
  assert.equal(out.signal, 'SIGTERM');
  assert.doesNotMatch(out.stderr, /binary install failed/);
  assert.ok(Date.now() - started < 5000);
  await assertGone(lead, grandchild);
});

// Exercise the wrapper entry point with a controlled clock and a fake group
// leader. The fake records every signal with whether the leader was already
// reaped, so the ordering of cleanup against the release of the leader's
// identity can be asserted without real processes.
async function clockWrapper(grace, processes = [], { ready = true, eperm = [] } = {}) {
  const vm = require('node:vm');
  const { EventEmitter } = require('node:events');
  const fakeProcess = new EventEmitter();
  fakeProcess.env = { CONSTELLATION_BINARY: '/fixture', CONSTELLATION_WRAPPER_GRACE_MS: grace };
  fakeProcess.argv = ['node', WRAPPER];
  fakeProcess.pid = 1;
  fakeProcess.stderr = { write() {} };
  const exits = [];
  fakeProcess.exit = (code) => exits.push(code);
  const signals = [];
  let now = 0;
  let reaped = false;
  const selfSignals = [];
  fakeProcess.kill = (pid, signal) => {
    if (signal === 0) return;
    // Group signals are negative ids; a signal to the wrapper itself is how it ends like the job.
    (pid < 0 ? signals : selfSignals).push({ pid, signal, at: now, afterReap: reaped });
    if (eperm.includes(pid)) throw Object.assign(new Error('operation not permitted'), { code: 'EPERM' });
  };
  const child = new EventEmitter();
  child.pid = 42;
  const lines = new EventEmitter();
  child.stdio = [null, null, null, lines];
  // The process table the wrapper reads: [pid, ppid, pgid, state = 'S'] per process.
  const fakeFs = Object.create(fs);
  fakeFs.existsSync = (file) => file === '/proc/self/stat' || fs.existsSync(file);
  fakeFs.readdirSync = (dir, ...rest) =>
    dir === '/proc' ? processes.map(([pid]) => String(pid)) : fs.readdirSync(dir, ...rest);
  fakeFs.readFileSync = (file, ...rest) => {
    const entry = processes.find(([pid]) => `/proc/${pid}/stat` === file);
    return entry ? `${entry[0]} (fake (job) x) ${entry[3] || 'S'} ${entry[1]} ${entry[2]} 0 0` : fs.readFileSync(file, ...rest);
  };
  const timers = new Map();
  let nextId = 0;
  const context = {
    require: (name) => {
      if (name === 'node:child_process') return { spawn: () => child };
      if (name === 'node:fs') return fakeFs;
      return require(name);
    },
    __dirname: path.dirname(WRAPPER), process: fakeProcess,
    Date: class extends Date { static now() { return now; } },
    setTimeout: (callback, delay) => { const id = ++nextId; timers.set(id, { callback, at: now + delay }); return id; },
    clearTimeout: (id) => timers.delete(id),
  };
  vm.runInNewContext(fs.readFileSync(WRAPPER, 'utf8'), context, { filename: WRAPPER });
  await Promise.resolve(); // resolveBinary() completes and starts the supervised child
  const becomeReady = () => lines.emit('data', Buffer.from('ready\n'));
  if (ready) becomeReady();
  const settled = () => new Promise((resolve) => setImmediate(resolve));
  return {
    cancel: () => fakeProcess.emit('SIGTERM'),
    // The supervisor reports that it catches group signals.
    ready: becomeReady,
    // The job ended; the leader is still alive and holds the group identity.
    ended: (code, signal) => lines.emit('data', Buffer.from(`${JSON.stringify({ code, signal })}\n`)),
    // The pipe to the leader reaches EOF. It says nothing about group membership.
    pipeClosed: () => lines.emit('end'),
    // The process table the wrapper reads; entries may be removed as members leave.
    processes,
    // The leader is reaped by the wrapper's process; its id is free to be reused.
    reap: async (code, signal) => {
      reaped = true;
      child.emit('exit', code, signal);
      await settled();
    },
    signals,
    selfSignals,
    exits,
    advance(target) {
      for (;;) {
        const next = [...timers.entries()].sort((a, b) => a[1].at - b[1].at)[0];
        if (!next || next[1].at > target) break;
        timers.delete(next[0]);
        now = next[1].at;
        next[1].callback();
      }
      now = target;
    },
  };
}

const sigkills = (clock) => clock.signals.filter((entry) => entry.signal === 'SIGKILL');

test('a normal exit sweeps the group before the leader is reaped and keeps the native status', async () => {
  const clock = await clockWrapper('400');
  clock.ended(7, null);
  assert.deepEqual(clock.signals, [{ pid: -42, signal: 'SIGKILL', at: 0, afterReap: false }]);
  await clock.reap(null, 'SIGKILL'); // the sweep ends the leader too
  assert.equal(clock.signals.length, 1, 'no group signal once the leader is reaped');
  assert.deepEqual(clock.exits, [7]);
});

test('the wrapper ends like the job after the sweep', async () => {
  const clock = await clockWrapper('400', [[42, 1, 42]]);
  clock.cancel();
  clock.ended(null, 'SIGTERM');
  await clock.reap(null, 'SIGKILL');
  assert.deepEqual(clock.selfSignals.map((entry) => entry.signal), ['SIGTERM']);
});

test('cancellation sweeps within the grace period and signals nothing after the reap', async () => {
  const clock = await clockWrapper('400', [[42, 1, 42]]); // nothing but the leader survives the polite signal
  clock.cancel();
  clock.ended(null, 'SIGTERM');
  assert.deepEqual(clock.signals.map((entry) => [entry.signal, entry.afterReap]), [
    ['SIGTERM', false],
    ['SIGKILL', false],
  ]);
  await clock.reap(null, 'SIGKILL');
  clock.advance(10000);
  assert.equal(clock.signals.length, 2, 'the grace timer does not signal a reaped leader');
});

test('a leader reaped on its own is never signalled afterwards', async () => {
  const clock = await clockWrapper('400');
  clock.cancel();
  await clock.reap(null, 'SIGKILL');
  clock.advance(10000);
  assert.deepEqual(clock.signals.map((entry) => entry.signal), ['SIGTERM']);
  assert.equal(clock.signals.filter((entry) => entry.afterReap).length, 0);
});

test('late job exit keeps the original cancellation deadline', async () => {
  const clock = await clockWrapper('400', [[42, 1, 42], [44, 42, 42]]);
  clock.cancel();
  clock.advance(350);
  clock.ended(null, 'SIGTERM'); // the group still has other members
  clock.advance(399);
  assert.equal(sigkills(clock).length, 0);
  clock.advance(400);
  assert.deepEqual(sigkills(clock), [{ pid: -42, signal: 'SIGKILL', at: 400, afterReap: false }]);
  await clock.reap(null, 'SIGKILL');
  assert.equal(sigkills(clock).length, 1);
});

test('a surviving group member without the pipe keeps its grace, whatever the pipe does', async () => {
  const clock = await clockWrapper('1000', [[42, 1, 42], [44, 1, 42]]); // 44: same group, no fd 3
  clock.cancel();
  clock.ended(7, null); // the native job is gone; 44 is still cleaning up
  clock.pipeClosed(); // EOF does not mean the group is empty
  clock.advance(900);
  assert.equal(sigkills(clock).length, 0, 'the member is not killed while the grace period runs');
  clock.advance(999);
  assert.equal(sigkills(clock).length, 0);
  clock.advance(1000);
  assert.deepEqual(sigkills(clock), [{ pid: -42, signal: 'SIGKILL', at: 1000, afterReap: false }]);
  await clock.reap(null, 'SIGKILL');
  assert.equal(clock.signals.length, 2, 'SIGTERM and one SIGKILL, nothing after the reap');
  assert.deepEqual(clock.exits, [7]);
});

test('the sweep follows the last surviving member out of the group before the deadline', async () => {
  const clock = await clockWrapper('1000', [[42, 1, 42], [44, 1, 42], [45, 1, 42]]);
  clock.cancel();
  clock.ended(7, null);
  clock.advance(300);
  clock.processes.splice(1, 1); // 44 finishes its cleanup; 45 remains
  clock.advance(400);
  assert.equal(sigkills(clock).length, 0);
  clock.processes.splice(1, 1); // 45 leaves too
  clock.advance(500);
  assert.equal(sigkills(clock).length, 1);
  assert.ok(sigkills(clock)[0].at < 1000, 'swept as soon as the group emptied, not at the deadline');
});

test('a zombie is not a surviving member', async () => {
  const clock = await clockWrapper('1000', [[42, 1, 42], [44, 1, 42, 'Z']]);
  clock.cancel();
  clock.ended(7, null);
  assert.deepEqual(sigkills(clock), [{ pid: -42, signal: 'SIGKILL', at: 0, afterReap: false }]);
});

test('a process table that cannot be read does not prove the group empty', async () => {
  const clock = await clockWrapper('1000', []); // unreadable: the leader itself is missing
  clock.cancel();
  clock.ended(7, null);
  clock.advance(999);
  assert.equal(sigkills(clock).length, 0);
  clock.advance(1000);
  assert.equal(sigkills(clock).length, 1);
});

test('out-of-range cancellation grace falls back to five seconds', async () => {
  const clock = await clockWrapper('2147483648', [[42, 1, 42], [44, 42, 42]]);
  clock.cancel();
  clock.advance(350);
  clock.ended(null, 'SIGTERM');
  clock.advance(4999);
  assert.equal(sigkills(clock).length, 0);
  clock.advance(5000);
  assert.equal(sigkills(clock)[0].at, 5000);
});

test('grace override accepts timer bounds and rejects malformed values', async () => {
  for (const [value, expected] of [['0', 0], ['2147483647', 2147483647], ['-1', 5000], ['12ms', 5000]]) {
    const clock = await clockWrapper(value);
    clock.cancel();
    if (expected > 0) {
      clock.advance(expected - 1);
      assert.equal(sigkills(clock).length, 0, value);
    }
    clock.advance(expected);
    assert.equal(sigkills(clock)[0].at, expected, value);
  }
});

test('escalation signals what the job owns in subordinate groups first, and only that', async () => {
  const clock = await clockWrapper('400', [
    [42, 1, 42], // the group leader
    [43, 42, 42], // the native job, in the leader's group
    [50, 43, 50], // native work in its own subordinate group
    [51, 50, 50], // a member of that group
    [60, 51, 60], // a nested group below it
    [70, 43, 71], // a descendant in a group whose leader is not part of the tree
    [80, 1, 80], // unrelated
    [81, 80, 80],
  ]);
  clock.cancel();
  clock.advance(400);
  assert.deepEqual(
    clock.signals.map((entry) => [entry.pid, entry.signal]),
    [[-42, 'SIGTERM'], [-50, 'SIGKILL'], [-60, 'SIGKILL'], [-42, 'SIGKILL']]
  );
  await clock.reap(null, 'SIGKILL');
  clock.cancel();
  clock.advance(10000);
  assert.equal(clock.signals.length, 4, 'no group is signalled once the leader is reaped');
  assert.deepEqual(
    clock.selfSignals.filter((entry) => !entry.afterReap).map((entry) => [entry.pid, entry.signal]),
    [[70, 'SIGKILL']],
    'a lone descendant is signalled by pid before the reap, never afterwards'
  );
});

test('escalation still kills the job group when a subordinate kill fails with EPERM', async () => {
  const clock = await clockWrapper(
    '400',
    [[42, 1, 42], [43, 42, 42], [50, 43, 50], [60, 43, 60], [70, 43, 71]],
    { eperm: [-50, 70] } // a dying group and a dying lone descendant
  );
  clock.cancel();
  clock.advance(400); // must not throw out of the grace timer
  const killed = clock.signals.map((entry) => [entry.pid, entry.signal]);
  assert.deepEqual(killed[0], [-42, 'SIGTERM']);
  assert.deepEqual(killed.slice(1, -1).sort(), [[-50, 'SIGKILL'], [-60, 'SIGKILL']], 'every subordinate is tried');
  assert.deepEqual(killed.at(-1), [-42, 'SIGKILL'], 'the job group is still killed last');
  assert.deepEqual(clock.selfSignals.map((entry) => [entry.pid, entry.signal]), [[70, 'SIGKILL']]);
  await clock.reap(null, 'SIGKILL');
  assert.equal(clock.exits[0], 137, 'the wrapper reports SIGKILL, with no uncaught exception');
  assert.deepEqual(clock.selfSignals.at(-1), { pid: 1, signal: 'SIGKILL', at: 400, afterReap: true }, 'the wrapper reports SIGKILL');
});

test('a second signal escalates through an EPERM subordinate kill to the job group', async () => {
  const clock = await clockWrapper('60000', [[42, 1, 42], [43, 42, 42], [50, 43, 50]], { eperm: [-50] });
  clock.cancel();
  clock.cancel();
  assert.deepEqual(clock.signals.map((entry) => [entry.pid, entry.signal]), [
    [-42, 'SIGTERM'],
    [-50, 'SIGKILL'],
    [-42, 'SIGKILL'],
  ]);
});

test('a second signal escalates immediately and reaches subordinate groups', async () => {
  const clock = await clockWrapper('60000', [[42, 1, 42], [43, 42, 42], [50, 43, 50]]);
  clock.cancel();
  assert.deepEqual(clock.signals.map((entry) => entry.signal), ['SIGTERM']);
  clock.cancel();
  assert.deepEqual(clock.signals.map((entry) => [entry.pid, entry.signal]), [
    [-42, 'SIGTERM'],
    [-50, 'SIGKILL'],
    [-42, 'SIGKILL'],
  ]);
});

test('a job that ends normally is swept without searching for subordinate groups', async () => {
  const clock = await clockWrapper('400', [[42, 1, 42], [50, 42, 50]]);
  clock.ended(0, null);
  assert.deepEqual(clock.signals.map((entry) => [entry.pid, entry.signal]), [[-42, 'SIGKILL']]);
});

test('a cancellation before readiness is delivered politely before any SIGKILL', async () => {
  for (const grace of ['0', '400']) {
    const clock = await clockWrapper(grace, [[42, 1, 42]], { ready: false });
    clock.cancel();
    assert.deepEqual(clock.signals, [], `${grace}: nothing is sent before readiness`);
    const bound = Number(grace);
    if (bound > 0) {
      clock.advance(bound - 1);
      assert.deepEqual(clock.signals, [], `${grace}: nothing is sent while startup is within its bound`);
    }
    clock.advance(bound);
    // With zero grace both timers are due at once; the polite signal is still first.
    assert.deepEqual(clock.signals.map((entry) => [entry.pid, entry.signal, entry.at]), bound === 0
      ? [[-42, 'SIGTERM', 0], [-42, 'SIGKILL', 0]]
      : [[-42, 'SIGTERM', bound]], grace);
    clock.advance(bound * 2);
    assert.deepEqual(clock.signals.map((entry) => [entry.pid, entry.signal, entry.at]), [
      [-42, 'SIGTERM', bound],
      [-42, 'SIGKILL', bound * 2],
    ], grace);
    await clock.reap(null, 'SIGKILL');
    clock.advance(10000);
    assert.equal(clock.signals.length, 2, `${grace}: nothing is signalled after the reap`);
  }
});

test('readiness within the startup bound delivers the held signal, then runs the grace period', async () => {
  const clock = await clockWrapper('400', [[42, 1, 42]], { ready: false });
  clock.cancel();
  clock.advance(300);
  clock.ready();
  assert.deepEqual(clock.signals.map((entry) => [entry.signal, entry.at]), [['SIGTERM', 300]]);
  clock.advance(699);
  assert.equal(sigkills(clock).length, 0, 'the kill deadline runs from the polite signal');
  clock.advance(700);
  assert.deepEqual(sigkills(clock).map((entry) => entry.at), [700]);
  await clock.reap(null, 'SIGKILL');
  clock.advance(10000);
  assert.equal(clock.signals.length, 2);
});

test('a second signal before readiness still sends the polite one before SIGKILL', async () => {
  const clock = await clockWrapper('60000', [[42, 1, 42]], { ready: false });
  clock.cancel();
  clock.cancel();
  assert.deepEqual(clock.signals.map((entry) => entry.signal), ['SIGTERM', 'SIGKILL']);
  await clock.reap(null, 'SIGKILL');
  clock.advance(120000);
  assert.equal(clock.signals.length, 2, 'the cancelled timers do not fire after the reap');
});

test('a leader reaped before readiness leaves no timer that signals its group', async () => {
  const clock = await clockWrapper('400', [[42, 1, 42]], { ready: false });
  clock.cancel();
  await clock.reap(null, 'SIGTERM');
  clock.advance(10000);
  assert.deepEqual(clock.signals, []);
});

test('a job that starts after the overdue polite signal still receives it before any SIGKILL', async () => {
  const clock = await clockWrapper('400', [[42, 1, 42]], { ready: false }); // only the leader exists
  clock.cancel();
  clock.advance(400);
  assert.deepEqual(clock.signals.map((entry) => [entry.signal, entry.at]), [['SIGTERM', 400]]);
  clock.processes.push([43, 42, 42]); // the job starts, then the leader reports ready
  clock.advance(450);
  clock.ready();
  assert.deepEqual(
    clock.signals.map((entry) => [entry.signal, entry.at]),
    [['SIGTERM', 400], ['SIGTERM', 450]],
    'the polite signal is repeated once the job exists'
  );
  clock.advance(849);
  assert.equal(sigkills(clock).length, 0, 'the job keeps a full grace period from the signal it received');
  clock.advance(850);
  assert.deepEqual(sigkills(clock).map((entry) => entry.at), [850]);
  await clock.reap(null, 'SIGKILL');
  clock.advance(10000);
  assert.equal(clock.signals.length, 3);
});

test('a job already in the group at the overdue polite signal is not signalled twice', async () => {
  const clock = await clockWrapper('400', [[42, 1, 42], [43, 42, 42]], { ready: false });
  clock.cancel();
  clock.advance(400);
  clock.ready();
  assert.deepEqual(clock.signals.map((entry) => entry.signal), ['SIGTERM']);
  clock.advance(800);
  assert.deepEqual(sigkills(clock).map((entry) => entry.at), [800]);
});

test('a second signal after the overdue polite signal escalates at once and ready adds nothing', async () => {
  const clock = await clockWrapper('400', [[42, 1, 42]], { ready: false });
  clock.cancel();
  clock.advance(400);
  clock.cancel();
  assert.deepEqual(clock.signals.map((entry) => entry.signal), ['SIGTERM', 'SIGKILL']);
  clock.ready();
  clock.advance(10000);
  assert.equal(clock.signals.length, 2);
});

// A preload that holds the supervisor between installing its signal handlers
// and spawning the native command, as a loaded host can. It announces the stop
// through a file and holds the spawn until the test creates `RELEASE_FILE`,
// without blocking the leader's event loop: the leader must still be able to
// record the wrapper's overdue polite signal, which is how the test knows
// that signal went out before the native existed. The leader's "ready" report
// is likewise held until the fixture has installed its trap (LEADFILE), so a
// successful spawn alone never triggers the wrapper's re-sent signal early.
function pausedLeaderPreload(t) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'constellation-npm-pause-'));
  t.after(() => fs.rmSync(root, { recursive: true, force: true }));
  const preload = path.join(root, 'pause.js');
  const files = {
    paused: path.join(root, 'paused'),
    release: path.join(root, 'release'),
    overdue: path.join(root, 'overdue'),
  };
  fs.writeFileSync(
    preload,
    [
      "const cp = require('node:child_process');",
      "const fs = require('node:fs');",
      "const { EventEmitter } = require('node:events');",
      'const originalSpawn = cp.spawn;',
      'const originalWriteSync = fs.writeSync;',
      'let heldReady = false;',
      'let readyFlushed = false;',
      // Hold the supervisor's ready message until the fixture has installed
      // its trap. A successful spawn alone does not guarantee that. The line
      // is flushed by the poll below, not by blocking this thread, so signal
      // handlers keep running while the hold lasts.
      'fs.writeSync = function (fd, data, ...rest) {',
      "  if (fd === 3 && data === 'ready\\n' && !readyFlushed) {",
      '    heldReady = true;',
      "    return typeof data === 'string' ? Buffer.byteLength(data) : data.length;",
      '  }',
      '  return originalWriteSync.call(this, fd, data, ...rest);',
      '};',
      'cp.spawn = function (command, ...rest) {',
      '  if (command !== process.env.PAUSE_BEFORE) return originalSpawn.call(this, command, ...rest);',
      '  // Only the leader spawns the native command, so this is the leader:',
      '  // record any group signal it receives while the native does not exist.',
      '  for (const signal of [\'SIGINT\', \'SIGTERM\', \'SIGHUP\']) {',
      "    process.on(signal, () => { try { fs.writeFileSync(process.env.OVERDUE_FILE, signal); } catch {} });",
      '  }',
      "  fs.writeFileSync(process.env.PAUSED_FILE, 'paused');",
      '  const fake = new EventEmitter();',
      '  let spawned = false;',
      '  const poll = setInterval(() => {',
      '    try {',
      '      if (!spawned && fs.existsSync(process.env.RELEASE_FILE)) {',
      '        spawned = true;',
      '        const real = originalSpawn(command, ...rest);',
      "        real.on('error', (err) => fake.emit('error', err));",
      "        real.on('exit', (code, signal) => fake.emit('exit', code, signal));",
      '      }',
      '      if (heldReady && !readyFlushed && fs.existsSync(process.env.LEADFILE)) {',
      '        readyFlushed = true;',
      '        heldReady = false;',
      "        originalWriteSync.call(fs, 3, 'ready\\n');",
      '      }',
      '      if (readyFlushed) clearInterval(poll);',
      '    } catch {}',
      '  }, 10);',
      '  return fake;',
      '};',
      '',
    ].join('\n')
  );
  return { preload, ...files };
}

// The steps below are ordered by files, never by sleeping for a guessed
// duration: the supervisor is held before spawning, the test cancels the
// wrapper, waits until the leader itself records the overdue polite signal,
// and only then releases the supervisor. The wrapper's deadlines are real
// time, so this test guarantees a bounded claim, not independence from host
// speed without limit: with grace G, the native's explicit 3 s trap delay,
// its start-up, and the test's file reactions must fit inside G after the
// overdue signal, and the cleanup reaction must fit inside G after the
// re-sent signal. A host that stalls a step past its grace period receives
// the wrapper's SIGKILL, and this test fails with it.
test('cancelling while the supervisor is held before spawning the native still ends it politely', async (t) => {
  const grace = 12000;
  // The native installs its trap 3 s after the supervisor is released, then
  // records the polite signal, cleans up until the test lets it finish, and
  // leaves.
  const { root, binary } = fixtureBinary(
    t,
    'sleep 3\n' +
      'trap \'echo term > "$TERMFILE"; while [ ! -e "$CLEANUPFILE" ]; do sleep 0.02; done; exit 0\' TERM INT HUP\n' +
      'echo $$ > "$LEADFILE"\nwhile :; do sleep 0.05; done'
  );
  const { preload, paused, release, overdue } = pausedLeaderPreload(t);
  const termfile = path.join(root, 'term');
  const leadfile = path.join(root, 'lead');
  const cleanupfile = path.join(root, 'cleanup');
  const started = startWrapper(
    t,
    WRAPPER,
    [],
    {
      CONSTELLATION_BINARY: binary,
      CONSTELLATION_WRAPPER_GRACE_MS: String(grace),
      NODE_OPTIONS: `--require ${preload}`,
      PAUSE_BEFORE: binary,
      PAUSED_FILE: paused,
      RELEASE_FILE: release,
      OVERDUE_FILE: overdue,
      TERMFILE: termfile,
      CLEANUPFILE: cleanupfile,
      LEADFILE: leadfile,
    },
    { deadlineMs: 60000 }
  );
  await waitFor('the supervisor to stop before spawning', () => fs.existsSync(paused), 30000);
  started.child.kill('SIGTERM');
  // Release only once the leader has recorded the overdue polite signal, so
  // that signal demonstrably went out before the native existed, however
  // long the wrapper took to start its startup bound.
  await waitFor(
    'the leader to record the overdue polite signal',
    () => fs.existsSync(overdue) && fs.readFileSync(overdue, 'utf8'),
    grace + 15000
  );
  assert.equal(readPid(leadfile), null, 'the native does not exist while the supervisor is held');
  assert.equal(fs.existsSync(termfile), false);
  fs.writeFileSync(release, 'go');
  // Readiness arrives late, after the polite signal went out; it is delivered again.
  // The shell creates the file before it writes to it, so wait for the text.
  const seen = await waitFor(
    'the native to see the polite signal',
    () => fs.existsSync(termfile) && fs.readFileSync(termfile, 'utf8'),
    grace + 8000
  );
  const lead = readPid(leadfile);
  assert.ok(lead, 'the native started after the startup bound');
  assert.equal(seen, 'term\n', 'the native saw the polite signal');
  assert.ok(isAlive(lead), 'the native is still cleaning up, and nothing has killed it');
  fs.writeFileSync(cleanupfile, 'done');
  const out = await started.ended;
  assert.equal(out.signal, null, 'the native left on its own, not by SIGKILL');
  assert.equal(out.code, 0);
  await assertGone(lead);
});
