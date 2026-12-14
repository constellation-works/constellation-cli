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

const pkg = require('../package.json');
const {
  BINARY_VERSION,
  TARGETS,
  install,
  installBinary,
  parseChecksum,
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

// A fetch stand-in serving one release: raw binary plus its bare-digest sidecar.
function releaseAssets(target, contents = `binary for ${target}`) {
  const { binaryUrl, checksumUrl } = releaseUrls(REPO, BINARY_VERSION, target);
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
  return { assets, requested, fetch, binaryUrl, checksumUrl };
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

test('release URLs name the exact tag, raw binary and sidecar', () => {
  assert.deepEqual(releaseUrls(REPO, 'v0.1.0', 'x86_64-unknown-linux-gnu'), {
    asset: 'constellation-x86_64-unknown-linux-gnu',
    binaryUrl: `https://github.com/${REPO}/releases/download/v0.1.0/constellation-x86_64-unknown-linux-gnu`,
    checksumUrl: `https://github.com/${REPO}/releases/download/v0.1.0/constellation-x86_64-unknown-linux-gnu.sha256`,
  });
  assert.equal(pkg.config.constellation.binaryRepo, REPO);
});

test('the sidecar must be one bare lowercase SHA-256', () => {
  const digest = sha256(Buffer.from('x'));
  assert.equal(parseChecksum(`${digest}\n`, 'a'), digest);
  assert.equal(parseChecksum(digest, 'a'), digest);
  for (const bad of ['', 'abc', digest.toUpperCase(), `${digest}  constellation-a`, `${digest}x`, ` ${digest}`, `${digest}\n\nx`]) {
    assert.throws(() => parseChecksum(bad, 'a'), /invalid SHA-256 sidecar for a/);
  }
});

test('damaged bytes fail the digest check', () => {
  const good = Buffer.from('complete');
  const sidecar = `${sha256(good)}\n`;
  verifyBinary('a', good, sidecar);
  assert.throws(() => verifyBinary('a', Buffer.from('complete!'), sidecar), /SHA-256 mismatch for a/);
});

for (const [platform, arch, target] of PLATFORMS) {
  test(`install fetches the exact ${target} assets and installs an executable`, async (t) => {
    const binDir = path.join(scratch(t), 'binaries');
    const { requested, fetch, binaryUrl, checksumUrl } = releaseAssets(target);
    const dest = await install({ platform, arch, repo: REPO, binDir, fetch });
    assert.deepEqual(requested, [checksumUrl, binaryUrl]);
    assert.equal(dest, path.join(binDir, 'constellation'));
    assert.equal(fs.readFileSync(dest, 'utf8'), `binary for ${target}`);
    assert.equal(fs.statSync(dest).mode & 0o777, 0o755);
    assert.deepEqual(fs.readdirSync(binDir), ['constellation']);
  });
}

test('install refuses damaged bytes and keeps the previous binary', async (t) => {
  const binDir = path.join(scratch(t), 'binaries');
  fs.mkdirSync(binDir);
  fs.writeFileSync(path.join(binDir, 'constellation'), 'previous binary');
  const { assets, fetch, binaryUrl } = releaseAssets('x86_64-unknown-linux-gnu');
  assets.set(binaryUrl, Buffer.from('damaged bytes'));
  await assert.rejects(
    install({ platform: 'linux', arch: 'x64', repo: REPO, binDir, fetch }),
    /SHA-256 mismatch for constellation-x86_64-unknown-linux-gnu/
  );
  assert.equal(fs.readFileSync(path.join(binDir, 'constellation'), 'utf8'), 'previous binary');
  assert.deepEqual(fs.readdirSync(binDir), ['constellation']);
});

test('install refuses a malformed sidecar before downloading the binary', async (t) => {
  const binDir = path.join(scratch(t), 'binaries');
  const { assets, requested, fetch, checksumUrl } = releaseAssets('aarch64-apple-darwin');
  assets.set(checksumUrl, Buffer.from('not a digest\n'));
  await assert.rejects(
    install({ platform: 'darwin', arch: 'arm64', repo: REPO, binDir, fetch }),
    /invalid SHA-256 sidecar/
  );
  assert.deepEqual(requested, [checksumUrl]);
  assert.equal(fs.existsSync(path.join(binDir, 'constellation')), false);
});

test('install reports a missing release asset with its URL', async (t) => {
  const binDir = path.join(scratch(t), 'binaries');
  const { assets, fetch, binaryUrl, checksumUrl } = releaseAssets('x86_64-apple-darwin');
  assets.delete(binaryUrl);
  await assert.rejects(
    install({ platform: 'darwin', arch: 'x64', repo: REPO, binDir, fetch }),
    new RegExp(`release asset constellation-x86_64-apple-darwin was not found at ${binaryUrl}`)
  );
  assets.delete(checksumUrl);
  await assert.rejects(
    install({ platform: 'darwin', arch: 'x64', repo: REPO, binDir, fetch }),
    /release asset constellation-x86_64-apple-darwin\.sha256 was not found/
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
async function postinstall(t, { platform, arch, handler }) {
  const root = scratch(t, 'constellation-npm-postinstall-');
  fs.mkdirSync(path.join(root, 'scripts'));
  fs.copyFileSync(path.resolve(__dirname, '../scripts/install-binary.js'), path.join(root, 'scripts/install-binary.js'));
  fs.copyFileSync(path.resolve(__dirname, '../scripts/cache-path.js'), path.join(root, 'scripts/cache-path.js'));
  fs.writeFileSync(path.join(root, 'package.json'), JSON.stringify(pkg));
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
  const env = {
    ...process.env,
    HOME: root,
    TMPDIR: root,
    NODE_OPTIONS: '',
    CONSTELLATION_BINARY: '',
    CONSTELLATION_SKIP_DOWNLOAD: '',
  };
  let outcome;
  try {
    outcome = await promisify(execFile)(
      process.execPath,
      ['--require', path.join(root, 'transport.cjs'), path.join(root, 'scripts/install-binary.js')],
      { env, timeout: 15000 }
    );
  } catch (err) {
    outcome = err;
  }
  return { root, requests, outcome, installed: path.join(root, 'binaries/constellation') };
}

function serveRelease(target, contents, { sidecar, tamper, redirect } = {}) {
  const asset = `constellation-${target}`;
  const prefix = `/github.com/${REPO}/releases/download/v${pkg.version}/`;
  const digest = sha256(Buffer.from(contents));
  return (req, res) => {
    if (req.url === `${prefix}${asset}.sha256`) return res.end(sidecar ?? `${digest}\n`);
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
      handler: serveRelease(target, `binary for ${target}`, { redirect: true }),
    });
    assert.equal(outcome.code, undefined, outcome.stderr);
    assert.equal(fs.readFileSync(installed, 'utf8'), `binary for ${target}`);
    assert.equal(fs.statSync(installed).mode & 0o777, 0o755);
    assert.equal(requests.length, 3);
    assert.match(requests[0], new RegExp(`/v${pkg.version}/constellation-${target}\\.sha256$`));
  });
}

test('postinstall refuses damaged bytes and installs nothing', async (t) => {
  const target = 'x86_64-unknown-linux-gnu';
  const { outcome, root, installed } = await postinstall(t, {
    platform: 'linux',
    arch: 'x64',
    handler: serveRelease(target, 'binary', { tamper: 'binary-damaged' }),
  });
  assert.equal(outcome.code, 1);
  assert.match(outcome.stderr, /SHA-256 mismatch for constellation-x86_64-unknown-linux-gnu/);
  assert.equal(fs.existsSync(installed), false);
  assert.deepEqual(fs.existsSync(path.join(root, 'binaries')) ? fs.readdirSync(path.join(root, 'binaries')) : [], []);
});

test('postinstall reports a missing release asset', async (t) => {
  const { outcome, requests, installed } = await postinstall(t, {
    platform: 'darwin',
    arch: 'arm64',
    handler: (req, res) => {
      res.writeHead(404);
      res.end('missing');
    },
  });
  assert.equal(outcome.code, 1);
  assert.match(outcome.stderr, /release asset constellation-aarch64-apple-darwin\.sha256 was not found/);
  assert.equal(requests.length, 1, 'a permanent 404 is not retried');
  assert.equal(fs.existsSync(installed), false);
});

test('postinstall reports an unsupported platform without a request', async (t) => {
  const { outcome, requests } = await postinstall(t, {
    platform: 'win32',
    arch: 'x64',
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
    handler: (req, res, index) => {
      if (index === 0) return res.writeHead(503).end('busy');
      if (index === 1) return req.socket.destroy();
      return serve(req, res);
    },
  });
  assert.equal(outcome.code, undefined, outcome.stderr);
  assert.equal(fs.readFileSync(installed, 'utf8'), 'binary');
  assert.equal(requests.length, 4);
});

test('postinstall honors the skip and local-binary overrides', async (t) => {
  const root = scratch(t, 'constellation-npm-skip-');
  for (const env of [{ CONSTELLATION_SKIP_DOWNLOAD: '1' }, { CONSTELLATION_BINARY: '/local/constellation' }]) {
    const { stderr } = await promisify(execFile)(
      process.execPath,
      [path.resolve(__dirname, '../scripts/install-binary.js')],
      { env: { ...process.env, CONSTELLATION_SKIP_DOWNLOAD: '', CONSTELLATION_BINARY: '', ...env, HOME: root }, timeout: 15000 }
    );
    assert.match(stderr, /skipping/);
  }
  assert.equal(fs.existsSync(path.resolve(__dirname, '../binaries')), false);
});
