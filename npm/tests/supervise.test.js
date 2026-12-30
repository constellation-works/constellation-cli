'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');
const { EventEmitter } = require('node:events');

const filename = require.resolve('../scripts/supervise');
const supervisorScript = new vm.Script(fs.readFileSync(filename, 'utf8'), { filename });

// Load the production module with a fake child, process table and clock.
// Every recorded signal includes whether the leader had already been reaped.
function clockSupervisor(grace, processes = [], { ready = true, eperm = [] } = {}) {
  const signals = [];
  const pidSignals = [];
  let now = 0;
  let reaped = false;
  const fakeProcess = {
    env: { CONSTELLATION_WRAPPER_GRACE_MS: grace },
    execPath: process.execPath,
    kill(pid, signal) {
      (pid < 0 ? signals : pidSignals).push({ pid, signal, at: now, afterReap: reaped });
      if (eperm.includes(pid)) {
        throw Object.assign(new Error('operation not permitted'), { code: 'EPERM' });
      }
    },
  };
  const child = new EventEmitter();
  child.pid = 42;
  const lines = new EventEmitter();
  child.stdio = [null, null, null, lines];
  // Each row is [pid, ppid, pgid, state = 'S'].
  const fakeFs = {
    existsSync: (file) => file === '/proc/self/stat',
    readdirSync: () => processes.map(([pid]) => String(pid)),
    readFileSync(file) {
      const [pid, ppid, pgid, state = 'S'] = processes.find(([pid]) => `/proc/${pid}/stat` === file);
      return `${pid} (fake (job) x) ${state} ${ppid} ${pgid} 0 0`;
    },
  };
  const timers = new Map();
  let nextId = 0;
  const module = { exports: {} };
  supervisorScript.runInNewContext({
    module,
    require(name) {
      if (name === 'node:child_process') return { spawn: () => child };
      if (name === 'node:fs') return fakeFs;
      return require(name);
    },
    process: fakeProcess,
    setTimeout(callback, delay) {
      const id = ++nextId;
      timers.set(id, { callback, at: now + delay });
      return id;
    },
    clearTimeout: (id) => timers.delete(id),
  });
  const supervisor = module.exports.createSupervisor();
  const outcome = supervisor.start('/fixture', []);
  const becomeReady = () => lines.emit('data', Buffer.from('ready\n'));
  if (ready) becomeReady();
  return {
    cancel: () => supervisor.cancel('SIGTERM'),
    cleanup: supervisor.cleanup,
    ready: becomeReady,
    // The native job ended while the leader still holds the group identity.
    ended: (code, signal) => lines.emit('data', Buffer.from(`${JSON.stringify({ code, signal })}\n`)),
    pipeClosed: () => lines.emit('end'),
    processes,
    reap(code, signal) {
      reaped = true;
      child.emit('exit', code, signal);
      return outcome;
    },
    signals,
    pidSignals,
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
  const clock = clockSupervisor('400');
  clock.ended(7, null);
  assert.deepEqual(clock.signals, [{ pid: -42, signal: 'SIGKILL', at: 0, afterReap: false }]);
  const outcome = await clock.reap(null, 'SIGKILL'); // the sweep ends the leader too
  assert.equal(clock.signals.length, 1, 'no group signal once the leader is reaped');
  assert.deepEqual({ ...outcome }, { code: 7, signal: null });
});

test('wrapper exit cleanup sweeps an active job only once', async () => {
  const clock = clockSupervisor('400', [[42, 1, 42], [43, 42, 42]]);
  clock.cancel();
  clock.cleanup();
  clock.cleanup();
  await clock.reap(null, 'SIGKILL');
  clock.advance(10000);
  assert.deepEqual(clock.signals, [
    { pid: -42, signal: 'SIGTERM', at: 0, afterReap: false },
    { pid: -42, signal: 'SIGKILL', at: 0, afterReap: false },
  ]);
});

test('the supervisor returns the job signal after the sweep', async () => {
  const clock = clockSupervisor('400', [[42, 1, 42]]);
  clock.cancel();
  clock.ended(null, 'SIGTERM');
  const outcome = await clock.reap(null, 'SIGKILL');
  assert.deepEqual({ ...outcome }, { code: null, signal: 'SIGTERM' });
});

test('cancellation sweeps within the grace period and signals nothing after the reap', async () => {
  const clock = clockSupervisor('400', [[42, 1, 42]]); // nothing but the leader survives the polite signal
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
  const clock = clockSupervisor('400');
  clock.cancel();
  await clock.reap(null, 'SIGKILL');
  clock.cancel();
  clock.cleanup();
  clock.ended(7, null); // a report arriving after the leader exited
  clock.advance(10000);
  assert.deepEqual(clock.signals.map((entry) => entry.signal), ['SIGTERM']);
  assert.equal(clock.signals.filter((entry) => entry.afterReap).length, 0);
});

test('late job exit keeps the original cancellation deadline', async () => {
  const clock = clockSupervisor('400', [[42, 1, 42], [44, 42, 42]]);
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
  const clock = clockSupervisor('1000', [[42, 1, 42], [44, 1, 42]]); // 44: same group, no fd 3
  clock.cancel();
  clock.ended(7, null); // the native job is gone; 44 is still cleaning up
  clock.pipeClosed(); // EOF does not mean the group is empty
  clock.advance(900);
  assert.equal(sigkills(clock).length, 0, 'the member is not killed while the grace period runs');
  clock.advance(999);
  assert.equal(sigkills(clock).length, 0);
  clock.advance(1000);
  assert.deepEqual(sigkills(clock), [{ pid: -42, signal: 'SIGKILL', at: 1000, afterReap: false }]);
  const outcome = await clock.reap(null, 'SIGKILL');
  assert.equal(clock.signals.length, 2, 'SIGTERM and one SIGKILL, nothing after the reap');
  assert.deepEqual({ ...outcome }, { code: 7, signal: null });
});

test('the sweep follows the last surviving member out of the group before the deadline', () => {
  const clock = clockSupervisor('1000', [[42, 1, 42], [44, 1, 42], [45, 1, 42]]);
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

test('a zombie is not a surviving member', () => {
  const clock = clockSupervisor('1000', [[42, 1, 42], [44, 1, 42, 'Z']]);
  clock.cancel();
  clock.ended(7, null);
  assert.deepEqual(sigkills(clock), [{ pid: -42, signal: 'SIGKILL', at: 0, afterReap: false }]);
});

test('a process table that cannot be read does not prove the group empty', () => {
  const clock = clockSupervisor('1000', []); // unreadable: the leader itself is missing
  clock.cancel();
  clock.ended(7, null);
  clock.advance(999);
  assert.equal(sigkills(clock).length, 0);
  clock.advance(1000);
  assert.equal(sigkills(clock).length, 1);
});

test('out-of-range cancellation grace falls back to five seconds', () => {
  const clock = clockSupervisor('2147483648', [[42, 1, 42], [44, 42, 42]]);
  clock.cancel();
  clock.advance(350);
  clock.ended(null, 'SIGTERM');
  clock.advance(4999);
  assert.equal(sigkills(clock).length, 0);
  clock.advance(5000);
  assert.equal(sigkills(clock)[0].at, 5000);
});

test('grace override accepts timer bounds and rejects malformed values', () => {
  for (const [value, expected] of [['0', 0], ['2147483647', 2147483647], ['-1', 5000], ['12ms', 5000]]) {
    const clock = clockSupervisor(value);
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
  const clock = clockSupervisor('400', [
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
    clock.pidSignals,
    [{ pid: 70, signal: 'SIGKILL', at: 400, afterReap: false }],
    'a lone descendant is signalled by pid before the reap, never afterwards'
  );
});

test('escalation still kills the job group when a subordinate kill fails with EPERM', async () => {
  const clock = clockSupervisor(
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
  assert.deepEqual(clock.pidSignals.map((entry) => [entry.pid, entry.signal]), [[70, 'SIGKILL']]);
  const outcome = await clock.reap(null, 'SIGKILL');
  assert.deepEqual({ ...outcome }, { code: null, signal: 'SIGKILL' });
});

test('a second signal escalates through an EPERM subordinate kill to the job group', () => {
  const clock = clockSupervisor('60000', [[42, 1, 42], [43, 42, 42], [50, 43, 50]], { eperm: [-50] });
  clock.cancel();
  clock.cancel();
  assert.deepEqual(clock.signals.map((entry) => [entry.pid, entry.signal]), [
    [-42, 'SIGTERM'],
    [-50, 'SIGKILL'],
    [-42, 'SIGKILL'],
  ]);
});

test('a second signal escalates immediately and reaches subordinate groups', () => {
  const clock = clockSupervisor('60000', [[42, 1, 42], [43, 42, 42], [50, 43, 50]]);
  clock.cancel();
  assert.deepEqual(clock.signals.map((entry) => entry.signal), ['SIGTERM']);
  clock.cancel();
  assert.deepEqual(clock.signals.map((entry) => [entry.pid, entry.signal]), [
    [-42, 'SIGTERM'],
    [-50, 'SIGKILL'],
    [-42, 'SIGKILL'],
  ]);
});

test('a job that ends normally is swept without searching for subordinate groups', () => {
  const clock = clockSupervisor('400', [[42, 1, 42], [50, 42, 50]]);
  clock.ended(0, null);
  assert.deepEqual(clock.signals.map((entry) => [entry.pid, entry.signal]), [[-42, 'SIGKILL']]);
});

test('a cancellation before readiness is delivered politely before any SIGKILL', async () => {
  for (const grace of ['0', '400']) {
    const clock = clockSupervisor(grace, [[42, 1, 42]], { ready: false });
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
  const clock = clockSupervisor('400', [[42, 1, 42]], { ready: false });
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
  const clock = clockSupervisor('60000', [[42, 1, 42]], { ready: false });
  clock.cancel();
  clock.cancel();
  assert.deepEqual(clock.signals.map((entry) => entry.signal), ['SIGTERM', 'SIGKILL']);
  await clock.reap(null, 'SIGKILL');
  clock.advance(120000);
  assert.equal(clock.signals.length, 2, 'the cancelled timers do not fire after the reap');
});

test('a leader reaped before readiness leaves no timer that signals its group', async () => {
  const clock = clockSupervisor('400', [[42, 1, 42]], { ready: false });
  clock.cancel();
  const outcome = await clock.reap(null, 'SIGTERM');
  clock.ready();
  clock.advance(10000);
  assert.deepEqual(clock.signals, []);
  assert.deepEqual({ ...outcome }, { code: null, signal: 'SIGTERM' });
});

test('a job that starts after the overdue polite signal still receives it before any SIGKILL', async () => {
  const clock = clockSupervisor('400', [[42, 1, 42]], { ready: false }); // only the leader exists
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

test('a job already in the group at the overdue polite signal is not signalled twice', () => {
  const clock = clockSupervisor('400', [[42, 1, 42], [43, 42, 42]], { ready: false });
  clock.cancel();
  clock.advance(400);
  clock.ready();
  assert.deepEqual(clock.signals.map((entry) => entry.signal), ['SIGTERM']);
  clock.advance(800);
  assert.deepEqual(sigkills(clock).map((entry) => entry.at), [800]);
});

test('a second signal after the overdue polite signal escalates at once and ready adds nothing', () => {
  const clock = clockSupervisor('400', [[42, 1, 42]], { ready: false });
  clock.cancel();
  clock.advance(400);
  clock.cancel();
  assert.deepEqual(clock.signals.map((entry) => entry.signal), ['SIGTERM', 'SIGKILL']);
  clock.ready();
  clock.advance(10000);
  assert.equal(clock.signals.length, 2);
});
