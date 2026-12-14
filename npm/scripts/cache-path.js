'use strict';

const os = require('node:os');
const path = require('node:path');
const pkg = require('../package.json');

// Separate releases and architectures so an upgrade never runs an old binary.
function cacheBinDir() {
  const configured = process.env.XDG_CACHE_HOME;
  const cacheRoot = configured && path.isAbsolute(configured) ? configured : path.join(os.homedir(), '.cache');
  return path.join(cacheRoot, 'constellation', 'npm', pkg.version, `${process.platform}-${process.arch}`);
}

module.exports = { cacheBinDir };
