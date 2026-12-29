#!/usr/bin/env node
'use strict';

const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { spawn, execFileSync } = require('node:child_process');
const { StringDecoder } = require('node:string_decoder');

const PKG_ROOT = path.resolve(__dirname, '..');
const DEFAULT_BIN = path.join(PKG_ROOT, 'binaries', 'constellation');
const FORWARDED = ['SIGINT', 'SIGTERM', 'SIGHUP'];
const MAX_TIMER_MS = 2147483647;
// How often a cancelled group is re-examined for surviving members.
const POLL_MS = 25;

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

// The group leader the wrapper actually spawns. It runs the job as its own
// child inside the leader's group and reports on fd 3, a pipe only the leader
// holds. It then stays alive, unreaped, until the wrapper sweeps the group, so
// the group identity is never released before the sweep.
//   "ready\n"     the job is started and this leader catches the group signals
//   "<json>\n"    how the job ended: {code, signal} or {error}
// The pipe carries these reports only. It says nothing about the rest of the
// group: a descendant keeps its group without holding any descriptor, so the
// wrapper finds surviving members in the process table instead.
function groupLeader() {
  const fs = require('node:fs');
  const { spawn } = require('node:child_process');
  const [command, ...args] = process.argv.slice(1);
  const parent = process.ppid;
  const send = (line) => {
    try {
      fs.writeSync(3, `${line}\n`);
    } catch {
      // The wrapper is gone; nobody is left to inform.
    }
  };
  // Group signals reach this leader too; the job decides how to react.
  for (const signal of ['SIGINT', 'SIGTERM', 'SIGHUP']) process.on(signal, () => {});
  const child = spawn(command, args, { stdio: 'inherit' });
  let reported = false;
  const report = (outcome) => {
    if (reported) return;
    reported = true;
    send(JSON.stringify(outcome));
    try {
      fs.closeSync(3);
    } catch {
      // Already closed.
    }
    // Wait for the wrapper's sweep, but never outlive a wrapper that is gone.
    setInterval(() => {
      if (process.ppid !== parent) process.exit(1);
    }, 250);
  };
  child.on('error', (err) => {
    if (child.pid === undefined) report({ error: err.message });
  });
  child.on('exit', (code, signal) => report({ code, signal }));
  send('ready');
}

// Signal a whole process group. A group that is already gone is not an error.
// Callers only do this while the group's leader is spawned by this process
// and not yet reaped.
function signalGroup(pgid, signal) {
  try {
    process.kill(-pgid, signal);
  } catch (err) {
    if (err.code !== 'ESRCH') throw err;
  }
}

// The process table as {pid, ppid, pgid, zombie} entries, or [] when it cannot be read.
function processTable() {
  try {
    if (fs.existsSync('/proc/self/stat')) {
      const table = [];
      for (const name of fs.readdirSync('/proc')) {
        if (!/^\d+$/.test(name)) continue;
        try {
          // "pid (comm) state ppid pgrp ...": comm may hold spaces and parentheses.
          const stat = fs.readFileSync(`/proc/${name}/stat`, 'utf8');
          const [state, ppid, pgid] = stat.slice(stat.lastIndexOf(')') + 2).split(' ');
          table.push({ pid: Number(name), ppid: Number(ppid), pgid: Number(pgid), zombie: state === 'Z' });
        } catch {
          // The process ended while the table was read.
        }
      }
      return table;
    }
    const listing = execFileSync('/bin/ps', ['-Ao', 'pid=,ppid=,pgid=,stat='], { encoding: 'utf8', timeout: 2000 });
    return listing
      .split('\n')
      .map((line) => line.trim().split(/\s+/))
      .filter((fields) => fields.length === 4 && fields.slice(0, 3).every((field) => /^\d+$/.test(field)))
      .map(([pid, ppid, pgid, state]) => ({
        pid: Number(pid),
        ppid: Number(ppid),
        pgid: Number(pgid),
        zombie: state.startsWith('Z'),
      }));
  } catch {
    return [];
  }
}

// Whether any process other than the leader is still a live member of the
// leader's group. A zombie is gone for this purpose. A table that cannot be
// read (it always holds the leader itself) counts as survival, so the grace
// period still bounds the wait.
function groupHasMembers(leaderPid) {
  const table = processTable();
  if (table.length === 0) return true;
  return table.some((entry) => entry.pgid === leaderPid && entry.pid !== leaderPid && !entry.zombie);
}

// The native CLI runs its own work in subordinate process groups (cw-supervise
// gives each subprocess a new group), which a signal to the leader's group does
// not reach. Find what the job owns outside that group: every descendant of a
// member of the group whose group differs. A subordinate group whose leader is
// itself a descendant is one target; any other descendant is a target on its
// own, so a group id is only signalled when this tree provably created it.
// Descendants are found through their parents, so this must run while the job
// is still alive; a process already orphaned can no longer be attributed.
function subordinateTargets(rootPgid) {
  const table = processTable();
  const childrenOf = new Map();
  for (const entry of table) {
    if (!childrenOf.has(entry.ppid)) childrenOf.set(entry.ppid, []);
    childrenOf.get(entry.ppid).push(entry);
  }
  const owned = new Map();
  const pending = table.filter((entry) => entry.pgid === rootPgid);
  while (pending.length > 0) {
    const entry = pending.pop();
    if (owned.has(entry.pid)) continue;
    owned.set(entry.pid, entry);
    pending.push(...(childrenOf.get(entry.pid) || []));
  }
  const targets = [];
  const groups = new Set();
  for (const entry of owned.values()) {
    if (entry.pgid === rootPgid || entry.pid <= 1) continue;
    if (owned.has(entry.pgid) && entry.pgid > 1) {
      if (!groups.has(entry.pgid)) targets.push({ group: entry.pgid });
      groups.add(entry.pgid);
    } else {
      targets.push({ pid: entry.pid });
    }
  }
  return targets;
}

// SIGKILL a job's group together with everything it owns in subordinate
// groups. The subordinate groups go first, while the job still lives to own
// them; the job's group, including the unreaped leader, goes last. A
// subordinate that cannot be signalled (macOS answers EPERM for a group that
// is already dying) is skipped, so the job's own group is always signalled.
function killJob(pgid, subordinates) {
  if (subordinates) {
    for (const target of subordinateTargets(pgid)) {
      try {
        if (target.group) signalGroup(target.group, 'SIGKILL');
        else signalPid(target.pid, 'SIGKILL');
      } catch {
        // Best effort: the job's own group below must still be killed.
      }
    }
  }
  signalGroup(pgid, 'SIGKILL');
}

// Signal one process. A process that is already gone is not an error.
function signalPid(pid, signal) {
  try {
    process.kill(pid, signal);
  } catch (err) {
    if (err.code !== 'ESRCH') throw err;
  }
}

// Run a job inside a process group led by a leader this wrapper spawned, so the
// job and everything it starts can be signalled as one unit. Resolves once the
// leader is reaped, after the group was swept while the leader was still alive,
// with how the job actually ended. The group is never signalled after the
// leader has been reaped, because the numeric id no longer proves ownership.
function supervise(command, args) {
  return new Promise((resolve) => {
    const child = spawn(process.execPath, ['-e', `(${groupLeader})()`, '--', command, ...args], {
      stdio: ['inherit', 'inherit', 'inherit', 'pipe'],
      detached: true,
    });
    const job = {
      child,
      exited: false, // the leader was reaped: its id may be reused
      ready: false, // the leader catches group signals
      held: null, // a cancellation signal waiting for the leader to be ready
      unreached: null, // a polite signal sent while the group held only the leader
      outcome: null, // how the job ended, as the leader reported it
      cancelling: false,
      swept: false,
      killTimer: null,
      pollTimer: null, // the next look for surviving group members
    };

    // SIGKILL the group, which includes the unreaped leader, and on
    // cancellation also what the job owns in subordinate groups: the job may
    // be killed before its own cleanup has ended them. A no-op once the leader
    // is gone.
    const sweep = () => {
      // The outcome, pipe EOF and close can all arrive before child exit.
      // A second SIGKILL can hit an already dying group (EPERM on macOS).
      if (job.swept || job.exited || child.pid === undefined) return;
      job.swept = true;
      clearTimeout(job.killTimer);
      clearTimeout(job.pollTimer);
      killJob(child.pid, job.cancelling);
    };
    // Once the job has ended: sweep at once, or on cancellation wait, within
    // the grace period, until no member but the leader is left in the group.
    // Members are looked up in the process table, not inferred from a pipe,
    // because a descendant stays in the group whatever it holds open.
    const settle = () => {
      clearTimeout(job.pollTimer);
      if (!job.outcome || job.swept || job.exited) return;
      if (!job.cancelling || !groupHasMembers(child.pid)) sweep();
      else job.pollTimer = setTimeout(settle, POLL_MS);
    };

    // Deliver the cancellation signal that waited for the leader to catch group
    // signals. A no-op when none waits or the group was already swept.
    // Whether the polite signal found no job in the group yet: the leader is
    // overdue, so the job it is about to start was not there to receive it.
    const sendOverdue = () => {
      if (job.swept || job.exited || child.pid === undefined || !job.held) return;
      if (!groupHasMembers(child.pid)) job.unreached = job.held;
      deliverHeld();
      armKill();
    };
    const deliverHeld = () => {
      if (job.swept || job.exited || child.pid === undefined || !job.held) return;
      const signal = job.held;
      job.held = null;
      signalGroup(child.pid, signal);
    };
    // The grace period runs from the polite signal, so SIGKILL never comes first.
    const armKill = () => {
      clearTimeout(job.killTimer);
      job.killTimer = setTimeout(sweep, graceMs());
    };

    job.cancel = (signal) => {
      if (job.swept || job.exited || child.pid === undefined) return;
      if (job.cancelling) {
        deliverHeld(); // a signal still waiting for readiness is not skipped
        sweep(); // a second signal escalates at once
        return;
      }
      job.cancelling = true;
      if (job.ready) {
        signalGroup(child.pid, signal);
        armKill();
      } else {
        // Readiness is bounded by the grace period too: when it is overdue the
        // polite signal goes out anyway, and only then does the kill deadline run.
        job.held = signal;
        job.killTimer = setTimeout(sendOverdue, graceMs());
      }
      settle();
    };

    const onLine = (line) => {
      if (line === 'ready') {
        job.ready = true;
        if (job.held) {
          deliverHeld();
          armKill();
        } else if (job.unreached && !job.swept && !job.exited) {
          // The job started after the overdue polite signal went out, so that
          // signal never reached it. Send it now and run the grace period again
          // from here: the job must get its polite signal before any SIGKILL.
          const signal = job.unreached;
          job.unreached = null;
          signalGroup(child.pid, signal);
          armKill();
        }
        return;
      }
      if (job.outcome) return;
      try {
        job.outcome = JSON.parse(line);
      } catch {
        return;
      }
      settle();
    };
    const lines = child.stdio[3];
    if (lines) {
      const decoder = new StringDecoder('utf8');
      let buffered = '';
      lines.on('data', (chunk) => {
        buffered += decoder.write(chunk);
        for (let at = buffered.indexOf('\n'); at >= 0; at = buffered.indexOf('\n')) {
          onLine(buffered.slice(0, at));
          buffered = buffered.slice(at + 1);
        }
      });
      // The reports are all this pipe carries; its end says nothing about the group.
      lines.on('error', () => {});
    }

    child.on('error', (err) => {
      if (child.pid !== undefined) return;
      clearTimeout(job.killTimer);
      clearTimeout(job.pollTimer);
      current = null;
      resolve({ error: err });
    });

    child.on('exit', (code, signal) => {
      // Reaped: the id is released, so nothing below may signal it.
      job.exited = true;
      clearTimeout(job.killTimer);
      clearTimeout(job.pollTimer);
      current = null;
      const { outcome } = job;
      if (outcome && outcome.error) resolve({ error: new Error(outcome.error) });
      else if (outcome) resolve({ code: outcome.code, signal: outcome.signal });
      else resolve({ code, signal }); // the leader itself ended first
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
  if (current && !current.exited) killJob(current.child.pid, current.cancelling);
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
  const result = await supervise(process.execPath, [installer, '--lazy']);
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
  const result = await supervise(binary, process.argv.slice(2));
  if (result.error) fail(`failed to launch ${binary}: ${result.error.message}`);
  exitLike(result.signal, result.code);
}

main();
