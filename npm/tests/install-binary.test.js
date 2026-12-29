'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const http = require('node:http');
const crypto = require('node:crypto');
const { execFile } = require('node:child_process');
const { promisify } = require('node:util');
const { childEnv } = require('./child-env.js');

const pkg = require('../package.json');
const {
  BINARY_VERSION,
  TARGETS,
  install,
  installBinary,
  pinnedDigest,
  releaseUrls,
  resolveTarget,
  sha256,
  verifyBinary,
} = require('../scripts/install-binary.js');

const REPO = 'constellation-works/constellation-cli';
const PLATFORMS = [
  ['darwin', 'arm64', 'aarch64-apple-darwin'],
  ['darwin', 'x64', 'x86_64-apple-darwin'],
  ['linux', 'arm64', 'aarch64-unknown-linux-gnu'],
  ['linux', 'x64', 'x86_64-unknown-linux-gnu'],
];

function scratch(t, prefix = 'constellation-npm-') {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), prefix));
  t.after(() => fs.rmSync(root, { recursive: true, force: true }));
  return root;
}

// The digests a published package carries, for these binary contents.
function pinned(target, contents) {
  return { version: BINARY_VERSION, sha256: { [`constellation-${target}`]: sha256(Buffer.from(contents)) } };
}

// A fetch stand-in serving one release: the raw binary plus the unsigned
// sidecar published beside it, and the digests pinned in the package.
function releaseAssets(target, contents = `binary for ${target}`) {
  const { binaryUrl } = releaseUrls(REPO, BINARY_VERSION, target);
  const checksumUrl = `${binaryUrl}.sha256`;
  const assets = new Map([
    [binaryUrl, Buffer.from(contents)],
    [checksumUrl, Buffer.from(`${sha256(Buffer.from(contents))}\n`)],
  ]);
  const requested = [];
  const fetch = async (url) => {
    requested.push(url);
    if (!assets.has(url)) throw Object.assign(new Error(`HTTP 404 fetching ${url}`), { statusCode: 404 });
    return assets.get(url);
  };
  return { assets, requested, fetch, binaryUrl, checksumUrl, digests: pinned(target, contents) };
}

test('the package version is the release tag without its v', () => {
  assert.equal(BINARY_VERSION, `v${pkg.version}`);
});

test('all four supported platforms map to their release targets', () => {
  for (const [platform, arch, target] of PLATFORMS) {
    assert.equal(resolveTarget(platform, arch), target);
  }
  assert.deepEqual(Object.values(TARGETS).sort(), PLATFORMS.map((p) => p[2]).sort());
});

test('unsupported platforms and architectures are refused by name', () => {
  for (const [platform, arch] of [['win32', 'x64'], ['linux', 'ia32'], ['freebsd', 'x64'], ['darwin', 'ppc64']]) {
    assert.throws(() => resolveTarget(platform, arch), new RegExp(`unsupported platform/arch: ${platform}-${arch}`));
  }
});

test('release URLs name the exact tag and raw binary', () => {
  assert.deepEqual(releaseUrls(REPO, 'v0.1.0', 'x86_64-unknown-linux-gnu'), {
    asset: 'constellation-x86_64-unknown-linux-gnu',
    binaryUrl: `https://github.com/${REPO}/releases/download/v0.1.0/constellation-x86_64-unknown-linux-gnu`,
  });
  assert.equal(pkg.config.constellation.binaryRepo, REPO);
});

test('a pin must be one bare lowercase SHA-256 for this asset and release', () => {
  const digest = sha256(Buffer.from('x'));
  assert.equal(pinnedDigest({ version: 'v1.2.3', sha256: { a: digest } }, 'v1.2.3', 'a'), digest);
  for (const bad of [undefined, null, 7, '', 'abc', digest.toUpperCase(), `${digest}x`, `${digest}\n`, [digest]]) {
    assert.throws(() => pinnedDigest({ version: 'v1.2.3', sha256: { a: bad } }, 'v1.2.3', 'a'), /no valid pinned SHA-256 for a/);
  }
  for (const pins of [undefined, null, {}, { b: digest }]) {
    assert.throws(() => pinnedDigest({ version: 'v1.2.3', sha256: pins }, 'v1.2.3', 'a'), /no valid pinned SHA-256 for a/);
  }
  assert.throws(() => pinnedDigest({ version: 'v1.2.3', sha256: {} }, 'v1.2.3', 'constructor'), /no valid pinned/);
  for (const stale of [null, {}, { version: 'v1.2.2', sha256: { a: digest } }]) {
    assert.throws(() => pinnedDigest(stale, 'v1.2.3', 'a'), /not for release v1\.2\.3/);
  }
});

test('damaged bytes fail the digest check', () => {
  const good = Buffer.from('complete');
  verifyBinary('a', good, sha256(good));
  assert.throws(() => verifyBinary('a', Buffer.from('complete!'), sha256(good)), /SHA-256 mismatch for a/);
});

for (const [platform, arch, target] of PLATFORMS) {
  test(`install fetches the exact ${target} asset and installs an executable`, async (t) => {
    const binDir = path.join(scratch(t), 'binaries');
    const { requested, fetch, binaryUrl, digests } = releaseAssets(target);
    const dest = await install({ platform, arch, repo: REPO, binDir, fetch, digests });
    assert.deepEqual(requested, [binaryUrl]);
    assert.equal(dest, path.join(binDir, 'constellation'));
    assert.equal(fs.readFileSync(dest, 'utf8'), `binary for ${target}`);
    assert.equal(fs.statSync(dest).mode & 0o777, 0o755);
    assert.deepEqual(fs.readdirSync(binDir), ['constellation']);
  });
}

test('install refuses a replaced binary whose sidecar was forged to match, and keeps the previous one', async (t) => {
  const binDir = path.join(scratch(t), 'binaries');
  fs.mkdirSync(binDir);
  fs.writeFileSync(path.join(binDir, 'constellation'), 'previous binary');
  const { assets, fetch, binaryUrl, checksumUrl, digests } = releaseAssets('x86_64-unknown-linux-gnu');
  const forged = Buffer.from('forged binary');
  assets.set(binaryUrl, forged);
  assets.set(checksumUrl, Buffer.from(`${sha256(forged)}\n`));
  await assert.rejects(
    install({ platform: 'linux', arch: 'x64', repo: REPO, binDir, fetch, digests }),
    /SHA-256 mismatch for constellation-x86_64-unknown-linux-gnu/
  );
  assert.equal(fs.readFileSync(path.join(binDir, 'constellation'), 'utf8'), 'previous binary');
  assert.deepEqual(fs.readdirSync(binDir), ['constellation']);
});

test('install refuses a missing or foreign pin before any request', async (t) => {
  const binDir = path.join(scratch(t), 'binaries');
  const { requested, fetch, digests } = releaseAssets('aarch64-apple-darwin');
  const run = (pins) => install({ platform: 'darwin', arch: 'arm64', repo: REPO, binDir, fetch, digests: pins });
  await assert.rejects(run(pinned('x86_64-apple-darwin', 'other')), /no valid pinned SHA-256 for constellation-aarch64-apple-darwin/);
  await assert.rejects(run({ ...digests, version: 'v0.0.1' }), /pinned digests are for v0\.0\.1/);
  assert.deepEqual(requested, []);
  assert.equal(fs.existsSync(binDir), false);
});

test('install reports a missing release asset with its URL', async (t) => {
  const binDir = path.join(scratch(t), 'binaries');
  const { assets, fetch, binaryUrl, digests } = releaseAssets('x86_64-apple-darwin');
  assets.delete(binaryUrl);
  await assert.rejects(
    install({ platform: 'darwin', arch: 'x64', repo: REPO, binDir, fetch, digests }),
    new RegExp(`release asset constellation-x86_64-apple-darwin was not found at ${binaryUrl}`)
  );
  assert.equal(fs.existsSync(path.join(binDir, 'constellation')), false);
});

test('install refuses a version that is not a plain release tag', async (t) => {
  const binDir = path.join(scratch(t), 'binaries');
  for (const version of ['0.1.0', 'v0.1', 'v0.1.0-rc.1', 'latest', 'v01.0.0']) {
    await assert.rejects(
      install({ platform: 'linux', arch: 'x64', version, repo: REPO, binDir, fetch: async () => assert.fail() }),
      /invalid release version/
    );
  }
});

test('install reports an unsupported platform before any request', async (t) => {
  const binDir = path.join(scratch(t), 'binaries');
  await assert.rejects(
    install({ platform: 'win32', arch: 'x64', repo: REPO, binDir, fetch: async () => assert.fail() }),
    /unsupported platform\/arch: win32-x64/
  );
});

function failingFs(failure) {
  return {
    ...fs,
    writeFileSync(to, contents) {
      fs.writeFileSync(to, contents.subarray(0, 4));
      throw failure;
    },
  };
}

test('a failed write leaves the final path absent and the previous binary intact', (t) => {
  const binDir = scratch(t);
  const dest = path.join(binDir, 'constellation');
  const failure = Object.assign(new Error('no space left on device'), { code: 'ENOSPC' });
  assert.throws(() => installBinary(Buffer.from('complete binary'), dest, failingFs(failure)), failure);
  assert.deepEqual(fs.readdirSync(binDir), []);
  fs.writeFileSync(dest, 'previous binary');
  assert.throws(() => installBinary(Buffer.from('complete binary'), dest, failingFs(failure)), failure);
  assert.equal(fs.readFileSync(dest, 'utf8'), 'previous binary');
  assert.deepEqual(fs.readdirSync(binDir), ['constellation']);
});

// End to end: run the real postinstall entrypoint against a loopback server.
// Only the transport (and, for retries, the backoff timers) is replaced, so the
// production code carries no download or trust bypass.
// `digests` is the text of the packaged digests file; null leaves it out.
async function postinstall(t, { platform, arch, handler, digests, args = [], env: extra = {}, preload = [] }) {
  const root = scratch(t, 'constellation-npm-postinstall-');
  fs.mkdirSync(path.join(root, 'scripts'));
  fs.copyFileSync(path.resolve(__dirname, '../scripts/install-binary.js'), path.join(root, 'scripts/install-binary.js'));
  fs.copyFileSync(path.resolve(__dirname, '../scripts/cache-path.js'), path.join(root, 'scripts/cache-path.js'));
  fs.writeFileSync(path.join(root, 'package.json'), JSON.stringify(pkg));
  if (digests !== null) fs.writeFileSync(path.join(root, 'release-digests.json'), digests);
  const requests = [];
  const server = http.createServer((req, res) => {
    requests.push(req.url);
    handler(req, res, requests.length - 1);
  });
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  t.after(() => new Promise((resolve) => server.close(resolve)));
  fs.writeFileSync(path.join(root, 'transport.cjs'), `
const https = require('node:https');
const http = require('node:http');
Object.defineProperty(process, 'platform', { value: ${JSON.stringify(platform)} });
Object.defineProperty(process, 'arch', { value: ${JSON.stringify(arch)} });
https.get = (url, options, cb) => {
  const parsed = new URL(url);
  return http.get('http://127.0.0.1:${server.address().port}/' + parsed.hostname + parsed.pathname, options, cb);
};
const originalTimeout = global.setTimeout;
global.setTimeout = (fn, delay, ...args) =>
  [4000, 8000, 16000].includes(delay) ? originalTimeout(fn, 0, ...args) : originalTimeout(fn, delay, ...args);
`);
  const env = childEnv(t, extra);
  let outcome;
  try {
    outcome = await promisify(execFile)(
      process.execPath,
      [...preload.flatMap((file) => ['--require', file]), '--require', path.join(root, 'transport.cjs'), path.join(root, 'scripts/install-binary.js'), ...args],
      { env, timeout: 15000 }
    );
  } catch (err) {
    outcome = err;
  }
  return { root, requests, outcome, installed: path.join(root, 'binaries/constellation') };
}

// Serves one release. `tamper` replaces the binary and, as an attacker who can
// edit the release would, the sidecar beside it.
function serveRelease(target, contents, { tamper, redirect } = {}) {
  const asset = `constellation-${target}`;
  const prefix = `/github.com/${REPO}/releases/download/v${pkg.version}/`;
  const digest = sha256(Buffer.from(tamper ?? contents));
  return (req, res) => {
    if (req.url === `${prefix}${asset}.sha256`) return res.end(`${digest}\n`);
    if (req.url === `${prefix}${asset}`) {
      if (redirect) {
        res.writeHead(302, { location: 'https://release-assets.githubusercontent.com/blob/1' });
        return res.end();
      }
      return res.end(tamper ?? contents);
    }
    if (req.url === '/release-assets.githubusercontent.com/blob/1') return res.end(tamper ?? contents);
    res.writeHead(404);
    res.end('missing');
  };
}

for (const [platform, arch, target] of PLATFORMS) {
  test(`postinstall for ${platform}-${arch} follows the release redirect and installs ${target}`, async (t) => {
    const { requests, outcome, installed } = await postinstall(t, {
      platform,
      arch,
      digests: JSON.stringify(pinned(target, `binary for ${target}`)),
      handler: serveRelease(target, `binary for ${target}`, { redirect: true }),
    });
    assert.equal(outcome.code, undefined, outcome.stderr);
    assert.equal(fs.readFileSync(installed, 'utf8'), `binary for ${target}`);
    assert.equal(fs.statSync(installed).mode & 0o777, 0o755);
    assert.equal(requests.length, 2);
    assert.match(requests[0], new RegExp(`/v${pkg.version}/constellation-${target}$`));
  });
}

test('postinstall refuses a forged binary with a matching sidecar and installs nothing', async (t) => {
  const target = 'x86_64-unknown-linux-gnu';
  const { outcome, root, installed } = await postinstall(t, {
    platform: 'linux',
    arch: 'x64',
    digests: JSON.stringify(pinned(target, 'binary')),
    handler: serveRelease(target, 'binary', { tamper: 'forged binary' }),
  });
  assert.equal(outcome.code, 1);
  assert.match(outcome.stderr, /SHA-256 mismatch for constellation-x86_64-unknown-linux-gnu/);
  assert.equal(fs.existsSync(installed), false);
  assert.deepEqual(fs.existsSync(path.join(root, 'binaries')) ? fs.readdirSync(path.join(root, 'binaries')) : [], []);
});

test('postinstall refuses a package without usable digests and requests nothing', async (t) => {
  const target = 'x86_64-unknown-linux-gnu';
  for (const [digests, message] of [
    [null, /no pinned digests at .*release-digests\.json/],
    ['{', /release-digests\.json is not valid JSON/],
    ['null', /not for release/],
    [JSON.stringify({ version: BINARY_VERSION, sha256: {} }), /no valid pinned SHA-256/],
  ]) {
    const { outcome, requests, root } = await postinstall(t, {
      platform: 'linux',
      arch: 'x64',
      digests,
      handler: serveRelease(target, 'binary'),
    });
    assert.equal(outcome.code, 1);
    assert.match(outcome.stderr, message);
    assert.deepEqual(requests, []);
    assert.equal(fs.existsSync(path.join(root, 'binaries')), false);
  }
});

test('the publish check accepts only a digest for every target', async (t) => {
  const all = Object.fromEntries(PLATFORMS.map(([, , target]) => [`constellation-${target}`, sha256(Buffer.from(target))]));
  const { 'constellation-aarch64-apple-darwin': dropped, ...partial } = all;
  assert.ok(dropped);
  const check = async (digests) =>
    (await postinstall(t, { platform: 'linux', arch: 'x64', digests, args: ['--check-digests'], handler: (req, res) => res.end() })).outcome;
  assert.equal((await check(JSON.stringify({ version: BINARY_VERSION, sha256: all }))).code, undefined);
  assert.equal((await check(JSON.stringify({ version: BINARY_VERSION, sha256: partial }))).code, 1);
  assert.equal((await check(null)).code, 1);
  assert.equal(pkg.scripts.prepublishOnly, 'node scripts/install-binary.js --check-digests');
});

test('postinstall reports a missing release asset', async (t) => {
  const { outcome, requests, installed } = await postinstall(t, {
    platform: 'darwin',
    arch: 'arm64',
    digests: JSON.stringify(pinned('aarch64-apple-darwin', 'binary')),
    handler: (req, res) => {
      res.writeHead(404);
      res.end('missing');
    },
  });
  assert.equal(outcome.code, 1);
  assert.match(outcome.stderr, /release asset constellation-aarch64-apple-darwin was not found/);
  assert.equal(requests.length, 1, 'a permanent 404 is not retried');
  assert.equal(fs.existsSync(installed), false);
});

test('postinstall reports an unsupported platform without a request', async (t) => {
  const { outcome, requests } = await postinstall(t, {
    platform: 'win32',
    arch: 'x64',
    digests: null,
    handler: (req, res) => res.end(),
  });
  assert.equal(outcome.code, 1);
  assert.match(outcome.stderr, /unsupported platform\/arch: win32-x64/);
  assert.equal(requests.length, 0);
});

test('postinstall retries transient failures, then installs', async (t) => {
  const target = 'aarch64-unknown-linux-gnu';
  const serve = serveRelease(target, 'binary');
  const { outcome, requests, installed } = await postinstall(t, {
    platform: 'linux',
    arch: 'arm64',
    digests: JSON.stringify(pinned(target, 'binary')),
    handler: (req, res, index) => {
      if (index === 0) return res.writeHead(503).end('busy');
      if (index === 1) return req.socket.destroy();
      return serve(req, res);
    },
  });
  assert.equal(outcome.code, undefined, outcome.stderr);
  assert.equal(fs.readFileSync(installed, 'utf8'), 'binary');
  assert.equal(requests.length, 3);
});

// The lazy install the bin shim runs, into a cache under a private temp root.
async function lazyInstall(t, cache, options = {}) {
  const target = 'x86_64-unknown-linux-gnu';
  return postinstall(t, {
    platform: 'linux',
    arch: 'x64',
    digests: JSON.stringify(pinned(target, 'binary')),
    handler: serveRelease(target, 'binary'),
    args: ['--lazy'],
    ...options,
    env: { XDG_CACHE_HOME: cache, ...options.env },
  });
}

function cacheDirs(cache) {
  const dirs = [];
  let dir = cache;
  for (const level of ['constellation', 'npm', pkg.version, 'linux-x64']) {
    dir = path.join(dir, level);
    dirs.push(dir);
  }
  return dirs;
}

const mode = (file) => fs.statSync(file).mode & 0o777;

test('the lazy install leaves owner-only directories and binary, tightening readable ones', async (t) => {
  const cache = path.join(scratch(t), 'cache');
  const dirs = cacheDirs(cache);
  for (const existing of [false, true]) {
    if (existing) for (const dir of dirs) fs.chmodSync(dir, 0o755);
    const { outcome } = await lazyInstall(t, cache);
    assert.equal(outcome.code, undefined, outcome.stderr);
    assert.deepEqual(dirs.map(mode), [0o700, 0o700, 0o700, 0o700]);
    assert.equal(mode(path.join(dirs.at(-1), 'constellation')), 0o700);
  }
});

test('the lazy install checks resolved ancestors before download or creation', async (t) => {
  for (const suffix of ['', 'nested/cache']) {
    const root = scratch(t);
    const shared = path.join(root, 'shared');
    const alias = path.join(root, 'alias');
    fs.mkdirSync(shared);
    fs.symlinkSync(shared, alias);
    const cache = path.join(alias, suffix);
    fs.chmodSync(shared, 0o770);
    const { outcome, requests } = await lazyInstall(t, cache);
    assert.equal(outcome.code, 1, outcome.stderr);
    assert.match(outcome.stderr, /shared is writable by group without the sticky bit/);
    assert.deepEqual(requests, []);
    assert.deepEqual(fs.readdirSync(shared), []);
    fs.chmodSync(shared, 0o1770);
    const retry = await lazyInstall(t, cache);
    assert.equal(retry.outcome.code, undefined, retry.outcome.stderr);
    assert.equal(mode(cacheDirs(cache).at(-1)), 0o700);
  }
});

// Preload hook that simulates another OS user owning only the listed symlinks.
function foreignSymlinkHook(t, root, links) {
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

test('the lazy install checks symlink parent directories and multi-hop chains before download or creation', async (t) => {
  // Unsafe parent directory holding the cache-root symlink itself.
  for (const suffix of ['', 'nested/cache']) {
    const root = scratch(t);
    const unsafeParent = path.join(root, 'unsafe-parent');
    const target = path.join(root, 'safe-target');
    const link = path.join(unsafeParent, 'cache-link');
    fs.mkdirSync(unsafeParent);
    fs.mkdirSync(target, { mode: 0o700 });
    fs.symlinkSync(target, link);
    const cache = path.join(link, suffix);
    for (const badMode of [0o770, 0o777]) {
      fs.chmodSync(unsafeParent, badMode);
      const { outcome, requests } = await lazyInstall(t, cache);
      assert.equal(outcome.code, 1, outcome.stderr);
      assert.match(outcome.stderr, /unsafe-parent is writable by .* without the sticky bit/);
      assert.deepEqual(requests, []);
      assert.deepEqual(fs.readdirSync(target), []);
    }
    for (const stickyMode of [0o1770, 0o1777]) {
      fs.chmodSync(unsafeParent, stickyMode);
      const { outcome, requests } = await lazyInstall(t, cache);
      assert.equal(outcome.code, 1, outcome.stderr);
      assert.match(outcome.stderr, /cache-link is a symbolic link inside a directory writable by group or others/);
      assert.deepEqual(requests, []);
      assert.deepEqual(fs.readdirSync(target), []);
    }
    fs.chmodSync(unsafeParent, 0o755);
    const ok = await lazyInstall(t, cache);
    assert.equal(ok.outcome.code, undefined, ok.outcome.stderr);
    assert.equal(mode(cacheDirs(cache).at(-1)), 0o700);
  }

  // Multi-hop symlink chains (both absolute and relative) traversing an unsafe intermediate directory.
  for (const relative of [false, true]) {
    const root = scratch(t);
    const start = path.join(root, 'start');
    const middle = path.join(root, 'middle');
    const target = path.join(root, 'target');
    fs.mkdirSync(start, { mode: 0o700 });
    fs.mkdirSync(middle);
    fs.mkdirSync(target, { mode: 0o700 });
    const hop2 = path.join(middle, 'hop2');
    const hop1 = path.join(start, 'hop1');
    fs.symlinkSync(relative ? '../target' : target, hop2);
    fs.symlinkSync(relative ? '../middle/hop2' : hop2, hop1);
    for (const badMode of [0o770, 0o777]) {
      fs.chmodSync(middle, badMode);
      const { outcome, requests } = await lazyInstall(t, hop1);
      assert.equal(outcome.code, 1, outcome.stderr);
      assert.match(outcome.stderr, /middle is writable by .* without the sticky bit/);
      assert.deepEqual(requests, []);
      assert.deepEqual(fs.readdirSync(target), []);
    }
    for (const stickyMode of [0o1770, 0o1777]) {
      fs.chmodSync(middle, stickyMode);
      const { outcome, requests } = await lazyInstall(t, hop1);
      assert.equal(outcome.code, 1, outcome.stderr);
      assert.match(outcome.stderr, /hop2 is a symbolic link inside a directory writable by group or others/);
      assert.deepEqual(requests, []);
      assert.deepEqual(fs.readdirSync(target), []);
    }
    fs.chmodSync(middle, 0o755);
    const ok = await lazyInstall(t, hop1);
    assert.equal(ok.outcome.code, undefined, ok.outcome.stderr);
    assert.equal(mode(cacheDirs(hop1).at(-1)), 0o700);
  }

  // Symlink loops are refused before any request.
  {
    const root = scratch(t);
    const loopA = path.join(root, 'loop-a');
    const loopB = path.join(root, 'loop-b');
    const selfLoop = path.join(root, 'self-loop');
    fs.symlinkSync(loopB, loopA);
    fs.symlinkSync(loopA, loopB);
    fs.symlinkSync(selfLoop, selfLoop);
    for (const cache of [loopA, selfLoop]) {
      const { outcome, requests } = await lazyInstall(t, cache);
      assert.equal(outcome.code, 1, outcome.stderr);
      assert.match(outcome.stderr, /traverses too many symbolic links/);
      assert.deepEqual(requests, []);
    }
  }

  // Dangling symlinks (single-hop, multi-hop, and with a missing suffix) are refused without creating targets.
  {
    const root = scratch(t);
    const missing = path.join(root, 'missing');
    const dangling = path.join(root, 'dangling');
    const danglingHop = path.join(root, 'dangling-hop');
    fs.symlinkSync(missing, dangling);
    fs.symlinkSync(dangling, danglingHop);
    for (const cache of [dangling, danglingHop, path.join(dangling, 'nested')]) {
      const { outcome, requests } = await lazyInstall(t, cache);
      assert.equal(outcome.code, 1, outcome.stderr);
      assert.match(outcome.stderr, /is a dangling symbolic link/);
      assert.deepEqual(requests, []);
      assert.equal(fs.existsSync(missing), false);
    }
  }
});

test('the lazy install refuses symlinks inside sticky shared parents and foreign-owned symlinks before download, creation, or chmod', async (t) => {
  const root = scratch(t);
  const sticky = path.join(root, 'sticky');
  const start = path.join(root, 'start');
  const target = path.join(root, 'target');
  const existing = path.join(target, 'constellation');
  fs.mkdirSync(sticky, { mode: 0o1777 });
  fs.chmodSync(sticky, 0o1777);
  fs.mkdirSync(start, { mode: 0o700 });
  fs.mkdirSync(existing, { recursive: true });
  fs.chmodSync(target, 0o700);
  fs.chmodSync(existing, 0o755);

  const sharedLink = path.join(sticky, 'shared-link');
  const hop1 = path.join(start, 'hop1');
  fs.symlinkSync(target, sharedLink);
  fs.symlinkSync(sharedLink, hop1);
  const hook = foreignSymlinkHook(t, root, [sharedLink]);

  for (const cache of [sharedLink, hop1]) {
    const { outcome, requests } = await lazyInstall(t, cache);
    assert.equal(outcome.code, 1, outcome.stderr);
    assert.match(outcome.stderr, /shared-link is a symbolic link inside a directory writable by group or others/);
    assert.deepEqual(requests, []);
    assert.equal(mode(existing), 0o755);
    assert.deepEqual(fs.readdirSync(existing), []);
  }

  // In a non-shared directory, foreign-owned symlinks are still refused while
  // user-owned symlinks continue to work.
  fs.chmodSync(sticky, 0o755);
  for (const cache of [sharedLink, hop1]) {
    const { outcome, requests } = await lazyInstall(t, cache, { preload: [hook] });
    assert.equal(outcome.code, 1, outcome.stderr);
    assert.match(outcome.stderr, /shared-link is owned by another user/);
    assert.deepEqual(requests, []);
    assert.equal(mode(existing), 0o755);
    assert.deepEqual(fs.readdirSync(existing), []);
  }

  const ok = await lazyInstall(t, hop1);
  assert.equal(ok.outcome.code, undefined, ok.outcome.stderr);
  assert.equal(mode(existing), 0o700);
});

test('the lazy install refuses a writable or symlinked cache before any request', async (t) => {
  for (const [spoil, message] of [
    [(dirs) => fs.chmodSync(dirs[0], 0o770), /is writable by group or others/],
    [(dirs) => fs.chmodSync(dirs[3], 0o702), /is writable by group or others/],
    [(dirs, root) => {
      fs.renameSync(dirs[1], path.join(root, 'moved'));
      fs.symlinkSync(path.join(root, 'moved'), dirs[1]);
    }, /is a symbolic link/],
    [(dirs, root) => fs.symlinkSync(path.join(root, 'elsewhere'), path.join(dirs[3], 'constellation')), /is a symbolic link/],
  ]) {
    const root = scratch(t);
    const cache = path.join(root, 'cache');
    const dirs = cacheDirs(cache);
    fs.mkdirSync(dirs.at(-1), { recursive: true });
    fs.chmodSync(cache, 0o755);
    for (const dir of dirs) fs.chmodSync(dir, 0o700);
    spoil(dirs, root);
    const { outcome, requests } = await lazyInstall(t, cache);
    assert.equal(outcome.code, 1);
    assert.match(outcome.stderr, message);
    assert.deepEqual(requests, []);
    assert.equal(fs.existsSync(path.join(root, 'elsewhere')), false);
  }
});

test('postinstall honors the skip and local-binary overrides', async (t) => {
  for (const env of [{ CONSTELLATION_SKIP_DOWNLOAD: '1' }, { CONSTELLATION_BINARY: '/local/constellation' }]) {
    const { stderr } = await promisify(execFile)(
      process.execPath,
      [path.resolve(__dirname, '../scripts/install-binary.js')],
      { env: childEnv(t, env), timeout: 15000 }
    );
    assert.match(stderr, /skipping/);
  }
  assert.equal(fs.existsSync(path.resolve(__dirname, '../binaries')), false);
});
