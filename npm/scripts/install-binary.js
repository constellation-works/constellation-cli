#!/usr/bin/env node
'use strict';

const fs = require('node:fs');
const path = require('node:path');
const https = require('node:https');
const crypto = require('node:crypto');
const { assertNotLink, checkCacheDir } = require('./cache-path');

const PKG = require('../package.json');
const BINARY_REPO = PKG.config.constellation.binaryRepo;
// The npm version equals the Constellation release tag without its `v`: `0.1.0`
// installs the binaries of `v0.1.0`. A tag is never resolved any other way.
const BINARY_VERSION = `v${PKG.version}`;
const PKG_ROOT = path.resolve(__dirname, '..');
const BIN_DIR = path.join(PKG_ROOT, 'binaries');

// The SHA-256 of every release binary, shipped inside this package. The release
// workflow for npm writes it after checking each binary's build provenance, so
// the trust anchor never comes from the download it authenticates. A source
// checkout has no such file and therefore installs nothing.
const DIGESTS_FILE = path.join(PKG_ROOT, 'release-digests.json');

// Release assets are raw `constellation-<target>` executables.
const TARGETS = Object.freeze({
  'darwin-arm64': 'aarch64-apple-darwin',
  'darwin-x64': 'x86_64-apple-darwin',
  'linux-arm64': 'aarch64-unknown-linux-gnu',
  'linux-x64': 'x86_64-unknown-linux-gnu',
});
const MAX_BINARY_BYTES = 256 * 1024 * 1024;
const RETRY_DELAYS_MS = [4000, 8000, 16000];
const MAX_REDIRECTS = 5;
const SOCKET_TIMEOUT_MS = 30000;

function log(msg) {
  process.stderr.write(`constellation (npm): ${msg}\n`);
}

function fail(msg) {
  log(msg);
  process.exit(1);
}

function resolveTarget(platform, arch) {
  const target = TARGETS[`${platform}-${arch}`];
  if (!target) {
    throw new Error(
      `unsupported platform/arch: ${platform}-${arch}. Supported: ${Object.keys(TARGETS).join(', ')}`
    );
  }
  return target;
}

function releaseUrls(repo, version, target) {
  const asset = `constellation-${target}`;
  return { asset, binaryUrl: `https://github.com/${repo}/releases/download/${version}/${asset}` };
}

function fetchAttempt(url, maxBytes, redirectsLeft = MAX_REDIRECTS) {
  return new Promise((resolve, reject) => {
    const failure = (err, retryable) => reject(Object.assign(err, { retryable }));
    const request = https
      .get(url, { headers: { 'user-agent': 'constellation npm installer' } }, (res) => {
        if (res.statusCode >= 300 && res.statusCode < 400 && res.headers.location) {
          res.resume();
          if (redirectsLeft <= 0) return failure(new Error(`too many redirects fetching ${url}`), false);
          let next;
          try {
            next = new URL(res.headers.location, url);
          } catch (err) {
            return failure(err, false);
          }
          if (next.protocol !== 'https:') {
            return failure(new Error('release download redirected to a non-HTTPS URL'), false);
          }
          return resolve(fetchAttempt(next, maxBytes, redirectsLeft - 1));
        }
        if (res.statusCode !== 200) {
          res.resume();
          const retryable = res.statusCode === 429 || (res.statusCode >= 500 && res.statusCode <= 599);
          return failure(
            Object.assign(new Error(`HTTP ${res.statusCode} fetching ${url}`), { statusCode: res.statusCode }),
            retryable
          );
        }
        const chunks = [];
        let size = 0;
        res.on('data', (chunk) => {
          size += chunk.length;
          if (size > maxBytes) {
            res.destroy();
            return failure(new Error(`${url} is larger than ${maxBytes} bytes`), false);
          }
          chunks.push(chunk);
        });
        res.on('end', () => resolve(Buffer.concat(chunks)));
        res.on('error', (err) => failure(err, true));
      })
      .on('error', (err) => failure(err, true));
    request.setTimeout(SOCKET_TIMEOUT_MS, () => request.destroy(new Error(`download timed out fetching ${url}`)));
  });
}

// Four attempts per URL. Only network errors, HTTP 429 and 5xx are retried.
async function fetchBuffer(url, maxBytes, sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms))) {
  for (let attempt = 0; ; attempt += 1) {
    try {
      return await fetchAttempt(url, maxBytes);
    } catch (err) {
      if (!err.retryable || attempt >= RETRY_DELAYS_MS.length) throw err;
      const delay = RETRY_DELAYS_MS[attempt];
      log(`download failed (${err.message}); retrying in ${delay / 1000}s...`);
      await sleep(delay);
    }
  }
}

function sha256(buf) {
  return crypto.createHash('sha256').update(buf).digest('hex');
}

// Reads the digests packaged with this wrapper. Anything short of a readable
// file is an error: there is no unauthenticated fallback.
function readDigests(file = DIGESTS_FILE) {
  let text;
  try {
    text = fs.readFileSync(file, 'utf8');
  } catch (err) {
    throw new Error(
      `cannot authenticate the release binary: no pinned digests at ${file} (${err.code}). ` +
        'Reinstall the published package, or set CONSTELLATION_BINARY to a local constellation binary'
    );
  }
  try {
    return JSON.parse(text);
  } catch {
    throw new Error(`cannot authenticate the release binary: ${file} is not valid JSON`);
  }
}

// The pinned digest of one asset, for exactly this release.
function pinnedDigest(digests, version, asset) {
  if (digests?.version !== version) {
    throw new Error(`pinned digests are for ${digests?.version}, not for release ${version}`);
  }
  const pins = digests.sha256;
  const digest = pins && Object.hasOwn(pins, asset) ? pins[asset] : undefined;
  if (typeof digest !== 'string' || !/^[0-9a-f]{64}$/.test(digest)) {
    throw new Error(`no valid pinned SHA-256 for ${asset} in release ${version}`);
  }
  return digest;
}

function verifyBinary(asset, binary, expected) {
  const actual = sha256(binary);
  if (actual !== expected) {
    throw new Error(`SHA-256 mismatch for ${asset}: this package pins ${expected}, got ${actual}`);
  }
}

// Throws unless `binary` is this release's pinned asset for this machine.
function verifyPinned(binary) {
  const asset = `constellation-${resolveTarget(process.platform, process.arch)}`;
  verifyBinary(asset, binary, pinnedDigest(readDigests(), BINARY_VERSION, asset));
}

// Refuses a package that could not install on every supported platform.
function checkDigests(digests = readDigests(), version = BINARY_VERSION) {
  for (const target of Object.values(TARGETS)) pinnedDigest(digests, version, `constellation-${target}`);
}

// Stage the binary beside `destPath` and rename it into place so `destPath`
// only ever holds a complete, executable file. The bin shim treats an existing
// file as installed, so a partial write (ENOSPC, kill) must never land there.
function installBinary(contents, destPath, fsImpl = fs, mode = 0o755) {
  const tempPath = path.join(
    path.dirname(destPath),
    `.${path.basename(destPath)}.${process.pid}.${crypto.randomBytes(4).toString('hex')}.tmp`
  );
  try {
    fsImpl.writeFileSync(tempPath, contents, { flag: 'wx', mode });
    fsImpl.chmodSync(tempPath, mode);
    fsImpl.renameSync(tempPath, destPath);
  } catch (err) {
    fsImpl.rmSync(tempPath, { force: true });
    throw err;
  }
}

function describeFetchError(err, url, asset) {
  if (err.statusCode === 404) {
    return `release asset ${asset} was not found at ${url}; check that the release is published with its assets`;
  }
  return `failed to download ${url}: ${err.message}`;
}

// Downloads, authenticates and installs one platform binary. Every input is a
// parameter so tests can drive all four platforms without a network. The pin
// is resolved before any request and checked before anything is written. A
// `lazy` install goes to the user's cache, owner-only, instead of `binDir`.
async function install({
  platform = process.platform,
  arch = process.arch,
  version = BINARY_VERSION,
  repo = BINARY_REPO,
  binDir = BIN_DIR,
  lazy = false,
  fetch = fetchBuffer,
  digests,
} = {}) {
  if (!/^v(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/.test(version)) {
    throw new Error(`invalid release version: ${version}`);
  }
  const target = resolveTarget(platform, arch);
  const { asset, binaryUrl } = releaseUrls(repo, version, target);
  const expected = pinnedDigest(digests ?? readDigests(), version, asset);
  if (lazy) {
    const existing = checkCacheDir();
    if (existing) assertNotLink(path.join(existing, 'constellation'));
  }
  log(`installing constellation ${version} for ${target}...`);

  let binary;
  try {
    binary = await fetch(binaryUrl, MAX_BINARY_BYTES);
  } catch (err) {
    throw new Error(describeFetchError(err, binaryUrl, asset));
  }
  verifyBinary(asset, binary, expected);

  let destDir = binDir;
  if (lazy) destDir = checkCacheDir({ create: true });
  else fs.mkdirSync(destDir, { recursive: true, mode: 0o755 });
  const destPath = path.join(destDir, 'constellation');
  installBinary(binary, destPath, fs, lazy ? 0o700 : 0o755);
  log(`installed constellation binary at ${destPath}`);
  return destPath;
}

async function main() {
  // `prepublishOnly`: a package without usable digests must not be published.
  if (process.argv[2] === '--check-digests') {
    checkDigests();
    return;
  }
  if (process.env.CONSTELLATION_SKIP_DOWNLOAD === '1') {
    log('CONSTELLATION_SKIP_DOWNLOAD=1 set; skipping binary download.');
    return;
  }
  if (process.env.CONSTELLATION_BINARY) {
    log(`CONSTELLATION_BINARY=${process.env.CONSTELLATION_BINARY} set; skipping download (bin shim will use it directly).`);
    return;
  }
  await install({ lazy: process.argv[2] === '--lazy' });
}

if (require.main === module) {
  main().catch((err) => fail(err && err.message ? err.message : String(err)));
}

module.exports = {
  BINARY_VERSION,
  TARGETS,
  checkDigests,
  install,
  installBinary,
  pinnedDigest,
  releaseUrls,
  resolveTarget,
  sha256,
  verifyBinary,
  verifyPinned,
};
