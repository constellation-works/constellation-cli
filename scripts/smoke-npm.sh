#!/usr/bin/env bash
# Install an actual tarball in an empty prefix. With no binary argument,
# exercise postinstall against the published GitHub assets.
set -euo pipefail
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
version=$(node -p 'require("./npm/package.json").version')
package=$(npm pack ./npm --ignore-scripts --silent --pack-destination "$work")
unset CONSTELLATION_BINARY
if [[ $# == 1 ]]; then
  export CONSTELLATION_BINARY="$1"
  npm install --offline --ignore-scripts --prefix "$work" "$work/$package"
else
  npm install --foreground-scripts --prefix "$work" "$work/$package"
fi
actual=$("$work/node_modules/.bin/constellation" --version)
echo "$actual"
[[ "$actual" == "constellation $version" ]]
