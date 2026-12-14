#!/usr/bin/env bash
# Require a stable workspace version from the integration branch.
set -euo pipefail
version=$(node -p 'require("./npm/package.json").version')
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
[[ "$GITHUB_REF" == "refs/tags/v$version" ]]
[[ $(git rev-parse HEAD) == "$(git rev-parse "refs/tags/v$version^{commit}")" ]]
git merge-base --is-ancestor HEAD origin/agent-main
cd dist
for target in {aarch64,x86_64}-{apple-darwin,unknown-linux-gnu}; do
  asset="constellation-$target"
  test -s "$asset"
  test "$(cat "$asset.sha256")" = "$(shasum -a 256 "$asset" | cut -d ' ' -f 1)"
done
[[ $(find . -type f | wc -l) -eq 8 ]]
