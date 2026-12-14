'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { execFile } = require('node:child_process');
const { promisify } = require('node:util');

const WRAPPER = path.resolve(__dirname, '../bin/constellation.js');

function fixtureBinary(t, body) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'constellation-npm-wrapper-'));
  t.after(() => fs.rmSync(root, { recursive: true, force: true }));
  const binary = path.join(root, 'constellation');
  fs.writeFileSync(binary, `#!/bin/sh\n${body}\n`, { mode: 0o755 });
  return { root, binary };
}

async function run(binary, args, env = {}) {
  try {
    const { stdout, stderr } = await promisify(execFile)(process.execPath, [WRAPPER, ...args], {
      env: { ...process.env, CONSTELLATION_BINARY: binary, ...env },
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
  const out = await run(binary, args);
  assert.equal(out.code, 0);
  assert.equal(out.stdout, args.map((arg) => `[${arg}]\n`).join(''));
});

test('stdin and stdout pass through to the native binary', async (t) => {
  const { binary } = fixtureBinary(t, 'cat');
  const child = promisify(execFile)(process.execPath, [WRAPPER], {
    env: { ...process.env, CONSTELLATION_BINARY: binary },
    timeout: 15000,
  });
  child.child.stdin.end('{"version":1}\n');
  assert.equal((await child).stdout, '{"version":1}\n');
});

test('the native exit status is the wrapper exit status', async (t) => {
  const { binary } = fixtureBinary(t, 'echo out; echo err >&2; exit "$1"');
  for (const code of [0, 1, 2, 64, 127]) {
    const out = await run(binary, [String(code)]);
    assert.equal(out.code, code);
    assert.equal(out.stdout, 'out\n');
    assert.equal(out.stderr, 'err\n');
  }
});

test('a signal that ends the native binary ends the wrapper with the same signal', async (t) => {
  const { binary } = fixtureBinary(t, 'kill -TERM $$');
  const out = await run(binary, []);
  assert.equal(out.signal, 'SIGTERM');
});

test('a missing or unrunnable CONSTELLATION_BINARY is reported with its path', async (t) => {
  const { root } = fixtureBinary(t, 'exit 0');
  const missing = path.join(root, 'absent');
  const out = await run(missing, ['--version']);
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
  fs.writeFileSync(path.join(root, 'scripts/install-binary.js'), 'console.error("installer ran"); process.exit(3);\n');
  const env = { ...process.env, CONSTELLATION_BINARY: '' };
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
