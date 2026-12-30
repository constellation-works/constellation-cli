'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { execFileSync } = require('node:child_process');
const { childEnv } = require('./child-env.js');

const pkg = require('../package.json');

const REPO_ROOT = path.resolve(__dirname, '../..');
const NPM_ROOT = path.resolve(__dirname, '..');

function workspaceField(field) {
  const manifest = fs.readFileSync(path.join(REPO_ROOT, 'Cargo.toml'), 'utf8');
  const section = manifest.split('[workspace.package]')[1].split(/\n\[/)[0];
  const match = section.match(new RegExp(`^${field}\\s*=\\s*"([^"]+)"`, 'm'));
  assert.ok(match, `Cargo.toml [workspace.package] has no ${field}`);
  return match[1];
}

test('the package version equals the Constellation workspace version', () => {
  assert.equal(pkg.version, workspaceField('version'));
  assert.match(pkg.version, /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/);
});

test('the package takes its binaries from the workspace repository', () => {
  const repository = workspaceField('repository');
  assert.equal(`https://github.com/${pkg.config.constellation.binaryRepo}`, repository);
  assert.equal(pkg.repository.url, `git+${repository}.git`);
  assert.equal(pkg.license, workspaceField('license'));
});

test('the package exposes the constellation command and installs on postinstall', () => {
  assert.deepEqual(pkg.bin, { constellation: 'bin/constellation.js' });
  assert.equal(pkg.scripts.postinstall, 'node scripts/install-binary.js');
  assert.deepEqual(pkg.os, ['darwin', 'linux']);
  assert.deepEqual(pkg.cpu, ['x64', 'arm64']);
  assert.equal(pkg.publishConfig.access, 'public');
  assert.ok(fs.statSync(path.join(NPM_ROOT, 'bin/constellation.js')).mode & 0o100, 'wrapper must be executable');
});

test('the license file matches the repository license', () => {
  assert.equal(
    fs.readFileSync(path.join(NPM_ROOT, 'LICENSE'), 'utf8'),
    fs.readFileSync(path.join(REPO_ROOT, 'LICENSE'), 'utf8')
  );
});

test('the packed tarball holds exactly the runtime files and the pinned digests', (t) => {
  // Pack a copy: the digests exist only in a release, never in a checkout.
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'constellation-npm-pack-'));
  t.after(() => fs.rmSync(root, { recursive: true, force: true }));
  fs.cpSync(NPM_ROOT, root, { recursive: true });
  fs.writeFileSync(path.join(root, 'release-digests.json'), '{}\n');
  const stdout = execFileSync(
    'npm',
    ['pack', root, '--dry-run', '--ignore-scripts', '--json', '--offline'],
    { env: childEnv(t), encoding: 'utf8' }
  );
  const parsed = JSON.parse(stdout);
  // npm 11 prints an array of rows; npm 12 an object keyed by package name.
  const row = Array.isArray(parsed) ? parsed[0] : Object.values(parsed)[0];
  assert.equal(row.name, pkg.name);
  assert.equal(row.version, pkg.version);
  assert.deepEqual(
    row.files.map((file) => file.path).sort(),
    [
      'LICENSE',
      'README.md',
      'bin/constellation.js',
      'package.json',
      'release-digests.json',
      'scripts/cache-path.js',
      'scripts/install-binary.js',
      'scripts/supervise.js',
    ]
  );
});
