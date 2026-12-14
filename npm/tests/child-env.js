'use strict';

const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');

// Give each child its own home, temporary files, product state and npm config.
function childEnv(t, overrides = {}) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'constellation-npm-child-'));
  t.after(() => fs.rmSync(root, { recursive: true, force: true }));
  return {
    PATH: process.env.PATH,
    HOME: root,
    TMPDIR: root,
    XDG_CACHE_HOME: path.join(root, 'cache'),
    CONSTELLATION_ROOT: path.join(root, 'constellation'),
    npm_config_cache: path.join(root, 'npm-cache'),
    npm_config_userconfig: path.join(root, 'user.npmrc'),
    npm_config_globalconfig: path.join(root, 'global.npmrc'),
    ...overrides,
  };
}

module.exports = { childEnv };
