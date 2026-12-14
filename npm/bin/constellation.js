#!/usr/bin/env node
'use strict';

const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { spawn } = require('node:child_process');

const PKG_ROOT = path.resolve(__dirname, '..');
const DEFAULT_BIN = path.join(PKG_ROOT, 'binaries', 'constellation');
const FORWARDED = ['SIGINT', 'SIGTERM', 'SIGHUP'];
const POLL_MS = 25;
const MAX_TIMER_MS = 2147483647;

// Bounded wait between the polite signal and SIGKILL on cancellation.
function graceMs() {
  const value = process.env.CONSTELLATION_WRAPPER_GRACE_MS || '';
  const parsed = Number(value);
  return /^\d+$/.test(value) && parsed <= MAX_TIMER_MS ? parsed : 5000;
}

function fail(message, status = 1) {
  process.stderr.write(`constellation (npm): ${message}\n`);
  process.exit(status);
}

// The job being supervised (installer or native CLI), and the signal that
// cancelled this wrapper, if any.
let current = null;
let cancelledBy = null;

// Signal a whole process group. A group that is already gone is not an error.
function signalGroup(pgid, signal) {
  try {
    process.kill(-pgid, signal);
  } catch (err) {
    if (err.code !== 'ESRCH') throw err;
  }
}

// A probe that cannot answer counts as survival.
function groupAlive(pgid) {
  try {
    process.kill(-pgid, 0);
    return true;
  } catch (err) {
    return err.code !== 'ESRCH';
  }
}

// Run a child as the leader of its own process group so it and everything it
// starts can be signalled as one unit. Resolves once the child is reaped and
// its group swept, with how it actually ended.
function supervise(command, args) {
  return new Promise((resolve) => {
    const child = spawn(command, args, { stdio: 'inherit', detached: true });
    const job = { child, exited: false, cancelling: false, force: false, killTimer: null };

    job.cancel = (signal) => {
      if (job.exited) {
        job.force = true; // already reaped: only the sweep wait is left to cut short
        return;
      }
      if (job.cancelling) {
        signalGroup(child.pid, 'SIGKILL'); // a second signal escalates at once
        return;
      }
      job.cancelling = true;
      signalGroup(child.pid, signal);
      job.killTimer = setTimeout(() => {
        if (job.finish) job.finish();
        else signalGroup(child.pid, 'SIGKILL');
      }, graceMs());
    };

    child.on('error', (err) => {
      if (child.pid !== undefined) return;
      current = null;
      resolve({ error: err });
    });

    child.on('exit', (code, signal) => {
      job.exited = true;
      const pgid = child.pid;
      const finish = () => {
        clearTimeout(job.killTimer);
        clearTimeout(job.pollTimer);
        signalGroup(pgid, 'SIGKILL'); // sweep any survivor
        current = null;
        resolve({ code, signal });
      };
      job.finish = finish;
      if (!job.cancelling) return finish();
      // The original cancellation timer bounds the remaining group wait.
      const poll = () => {
        if (job.force || !groupAlive(pgid)) return finish();
        job.pollTimer = setTimeout(poll, POLL_MS);
      };
      poll();
    });

    current = job;
  });
}

// A terminal signal reaches only this process (the child leads its own group),
// so every signal sent to the wrapper is passed on to the child's whole group.
for (const signal of FORWARDED) {
  process.on(signal, () => {
    cancelledBy = cancelledBy || signal;
    if (current) current.cancel(signal);
  });
}

// Last resort when the wrapper dies before reaping its child.
process.on('exit', () => {
  if (current && !current.exited) signalGroup(current.child.pid, 'SIGKILL');
});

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

async function resolveBinary() {
  if (process.env.CONSTELLATION_BINARY) return process.env.CONSTELLATION_BINARY;
  if (fs.existsSync(DEFAULT_BIN)) return DEFAULT_BIN;
  // Lazy install path: handles `npm install --ignore-scripts` in a read-only prefix.
  const { cacheBinDir } = require('../scripts/cache-path');
  const cachedBinary = path.join(cacheBinDir(), 'constellation');
  if (fs.existsSync(cachedBinary)) return cachedBinary;
  if (cancelledBy) exitLike(cancelledBy);
  process.stderr.write('constellation (npm): binary not found, attempting download...\n');
  const installer = path.join(PKG_ROOT, 'scripts', 'install-binary.js');
  const result = await supervise(process.execPath, [installer, '--lazy']);
  if (cancelledBy) exitLike(cancelledBy);
  if (result.error) fail(`failed to run the installer: ${result.error.message}`);
  if (result.signal) exitLike(result.signal);
  if (result.code !== 0 || !fs.existsSync(cachedBinary)) {
    fail(
      'binary install failed. Set CONSTELLATION_BINARY to a local constellation binary, or reinstall the package.',
      result.code || 1
    );
  }
  return cachedBinary;
}

async function main() {
  const binary = await resolveBinary();
  if (cancelledBy) exitLike(cancelledBy);
  const result = await supervise(binary, process.argv.slice(2));
  if (result.error) fail(`failed to launch ${binary}: ${result.error.message}`);
  exitLike(result.signal, result.code);
}

main();
