'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { spawnSync, execFileSync } = require('node:child_process');
const { childEnv } = require('./child-env.js');

const { version, config } = require('../package.json');
const { TARGETS, sha256 } = require('../scripts/install-binary.js');

const REPO_ROOT = path.resolve(__dirname, '../..');
const ASSETS = Object.values(TARGETS).map((target) => `constellation-${target}`);

// A released checkout with its downloaded assets in dist/, and a `gh` that
// records its arguments and refuses the asset named in REFUSE.
function release(t) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'constellation-npm-pin-'));
  t.after(() => fs.rmSync(root, { recursive: true, force: true }));
  const repo = path.join(root, 'repo');
  const stubs = path.join(root, 'stubs');
  for (const dir of ['scripts', 'npm/scripts', 'dist']) fs.mkdirSync(path.join(repo, dir), { recursive: true });
  fs.mkdirSync(stubs);
  for (const file of [
    'scripts/pin-npm-digests.sh',
    'scripts/check-release.sh',
    'scripts/check-release-notes.sh',
    'scripts/extract-release-note.py',
    'npm/package.json',
    'npm/scripts/install-binary.js',
    'npm/scripts/cache-path.js',
  ]) {
    fs.copyFileSync(path.join(REPO_ROOT, file), path.join(repo, file));
  }
  fs.writeFileSync(path.join(repo, 'CHANGELOG.md'), `# Changelog\n\n## ${version} - 2026-01-01\n\n- Released.\n`);
  for (const asset of ASSETS) {
    fs.writeFileSync(path.join(repo, 'dist', asset), `binary ${asset}`);
    fs.writeFileSync(path.join(repo, 'dist', `${asset}.sha256`), `${sha256(Buffer.from(`binary ${asset}`))}\n`);
  }
  fs.writeFileSync(
    path.join(stubs, 'gh'),
    '#!/bin/sh\necho "$*" >>"$GH_LOG"\n[ "$3" != "dist/$REFUSE" ]\n',
    { mode: 0o755 }
  );
  const log = path.join(root, 'gh.log');
  const env = childEnv(t, {
    PATH: `${stubs}${path.delimiter}${process.env.PATH}`,
    GH_LOG: log,
    GITHUB_REF: `refs/tags/v${version}`,
    GIT_CONFIG_NOSYSTEM: '1',
  });
  const git = (...args) =>
    execFileSync('git', ['-c', 'user.name=t', '-c', 'user.email=t@example.invalid', ...args], {
      cwd: repo,
      env,
      encoding: 'utf8',
    }).trim();
  git('init', '--quiet');
  git('add', 'scripts', 'npm', 'CHANGELOG.md');
  git('commit', '--quiet', '--message', 'release');
  git('tag', `v${version}`);
  git('update-ref', 'refs/remotes/origin/agent-main', 'HEAD');
  const digests = path.join(repo, 'npm/release-digests.json');
  const pin = (extra = {}) =>
    spawnSync('bash', ['scripts/pin-npm-digests.sh'], { cwd: repo, env: { ...env, ...extra }, encoding: 'utf8', timeout: 30000 });
  return { repo, log, digests, pin, commit: git('rev-parse', 'HEAD') };
}

test('pinning requires provenance from the release workflow at this tag and commit', (t) => {
  const { log, digests, pin, commit } = release(t);
  const out = pin();
  assert.equal(out.status, 0, out.stderr);
  assert.deepEqual(JSON.parse(fs.readFileSync(digests, 'utf8')), {
    version: `v${version}`,
    sha256: Object.fromEntries(ASSETS.map((asset) => [asset, sha256(Buffer.from(`binary ${asset}`))])),
  });
  const repo = config.constellation.binaryRepo;
  assert.deepEqual(
    fs.readFileSync(log, 'utf8').trim().split('\n').sort(),
    ASSETS.map(
      (asset) =>
        `attestation verify dist/${asset} --repo ${repo} --signer-workflow ${repo}/.github/workflows/release.yml` +
        ` --source-ref refs/tags/v${version} --source-digest ${commit} --deny-self-hosted-runners`
    ).sort()
  );
});

test('one binary without provenance leaves no digests, not even earlier ones', (t) => {
  for (const asset of ASSETS) {
    const { digests, pin } = release(t);
    fs.writeFileSync(digests, 'earlier');
    assert.notEqual(pin({ REFUSE: asset }).status, 0);
    assert.equal(fs.existsSync(digests), false);
  }
});
