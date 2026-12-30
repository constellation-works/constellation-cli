#!/usr/bin/env node
'use strict';

const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { createSupervisor } = require('../scripts/supervise');

const PKG_ROOT = path.resolve(__dirname, '..');
const DEFAULT_BIN = path.join(PKG_ROOT, 'binaries', 'constellation');
const FORWARDED = ['SIGINT', 'SIGTERM', 'SIGHUP'];

const supervisor = createSupervisor();
let cancelledBy = null;

function fail(message, status = 1) {
  process.stderr.write(`constellation (npm): ${message}\n`);
  process.exit(status);
}

// A terminal signal reaches only this process (the child leads its own group),
// so every signal sent to the wrapper is passed on to the child's whole group.
for (const signal of FORWARDED) {
  process.on(signal, () => {
    cancelledBy = cancelledBy || signal;
    supervisor.cancel(signal);
  });
}

process.on('exit', supervisor.cleanup);

// End the wrapper the way the child ended: by the same signal, or its code.
function exitLike(signal, code) {
  if (signal) {
    process.removeAllListeners(signal);
    process.kill(process.pid, signal);
    // Not reached when the signal terminates this process.
    process.exit(128 + (os.constants.signals[signal] || 0));
  }
  process.exit(code === null || code === undefined ? 1 : code);
}

// The lazily downloaded binary, or null when there is none. It runs only from a
// checked physical path after verifying the pin. Launch reopens this path,
// so the directory checks must exclude replacement by other users (STD-05 R9, R29).
function cachedBinary() {
  const { cacheBinDir, checkCacheDir, readPrivateFile } = require('../scripts/cache-path');
  try {
    const dir = checkCacheDir();
    if (!dir) return null;
    const file = path.join(dir, 'constellation');
    const contents = readPrivateFile(file);
    if (!contents) return null;
    require('../scripts/install-binary').verifyPinned(contents);
    return file;
  } catch (err) {
    return fail(
      `${err.message}. Correct or remove the cached copy at ${cacheBinDir()}, or set CONSTELLATION_BINARY to a local constellation binary.`
    );
  }
}

async function resolveBinary() {
  if (process.env.CONSTELLATION_BINARY) return process.env.CONSTELLATION_BINARY;
  if (fs.existsSync(DEFAULT_BIN)) return DEFAULT_BIN;
  // Lazy install path: handles `npm install --ignore-scripts` in a read-only prefix.
  const cached = cachedBinary();
  if (cached) return cached;
  if (cancelledBy) exitLike(cancelledBy);
  process.stderr.write('constellation (npm): binary not found, attempting download...\n');
  const installer = path.join(PKG_ROOT, 'scripts', 'install-binary.js');
  const result = await supervisor.start(process.execPath, [installer, '--lazy']);
  if (cancelledBy) exitLike(cancelledBy);
  if (result.error) fail(`failed to run the installer: ${result.error.message}`);
  if (result.signal) exitLike(result.signal);
  const installed = result.code === 0 ? cachedBinary() : null;
  if (!installed) {
    fail(
      'binary install failed. Set CONSTELLATION_BINARY to a local constellation binary, or reinstall the package.',
      result.code || 1
    );
  }
  return installed;
}

async function main() {
  const binary = await resolveBinary();
  if (cancelledBy) exitLike(cancelledBy);
  const result = await supervisor.start(binary, process.argv.slice(2));
  if (result.error) fail(`failed to launch ${binary}: ${result.error.message}`);
  exitLike(result.signal, result.code);
}

main();
