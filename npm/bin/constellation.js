#!/usr/bin/env node
'use strict';

const fs = require('node:fs');
const path = require('node:path');
const { spawn, spawnSync } = require('node:child_process');

const PKG_ROOT = path.resolve(__dirname, '..');
const DEFAULT_BIN = path.join(PKG_ROOT, 'binaries', 'constellation');

function fail(message, status = 1) {
  process.stderr.write(`constellation (npm): ${message}\n`);
  process.exit(status);
}

function resolveBinary() {
  if (process.env.CONSTELLATION_BINARY) return process.env.CONSTELLATION_BINARY;
  if (fs.existsSync(DEFAULT_BIN)) return DEFAULT_BIN;
  // Lazy install path: handles `npm install --ignore-scripts` in a read-only prefix.
  const { cacheBinDir } = require('../scripts/cache-path');
  const cachedBinary = path.join(cacheBinDir(), 'constellation');
  if (fs.existsSync(cachedBinary)) return cachedBinary;
  process.stderr.write('constellation (npm): binary not found, attempting download...\n');
  const installer = path.join(PKG_ROOT, 'scripts', 'install-binary.js');
  const result = spawnSync(process.execPath, [installer, '--lazy'], { stdio: 'inherit' });
  if (result.status !== 0 || !fs.existsSync(cachedBinary)) {
    fail(
      'binary install failed. Set CONSTELLATION_BINARY to a local constellation binary, or reinstall the package.',
      result.status || 1
    );
  }
  return cachedBinary;
}

const binary = resolveBinary();
const child = spawn(binary, process.argv.slice(2), { stdio: 'inherit' });

// A terminal signal reaches the whole foreground group already; one sent only
// to this process is passed on so the child can shut down.
for (const signal of ['SIGINT', 'SIGTERM', 'SIGHUP']) {
  process.on(signal, () => child.kill(signal));
}

child.on('exit', (code, signal) => {
  if (signal) {
    process.removeAllListeners(signal);
    process.kill(process.pid, signal);
  } else {
    process.exit(code === null ? 1 : code);
  }
});

child.on('error', (err) => {
  fail(`failed to launch ${binary}: ${err.message}`);
});
