#!/usr/bin/env bash
# Write npm/release-digests.json, the trust anchor of the npm installer, from
# the release binaries in dist/. The GitHub release alone is not trusted: each
# binary must carry build provenance signed by release.yml for this exact tag
# and commit. Any failure leaves no digests, and npm then refuses to publish.
set -euo pipefail
digests=npm/release-digests.json
rm -f "$digests"
bash scripts/check-release.sh
repo=$(node -p 'require("./npm/package.json").config.constellation.binaryRepo')
commit=$(git rev-parse HEAD)
for target in {aarch64,x86_64}-{apple-darwin,unknown-linux-gnu}; do
  gh attestation verify "dist/constellation-$target" \
    --repo "$repo" \
    --signer-workflow "$repo/.github/workflows/release.yml" \
    --source-ref "$GITHUB_REF" \
    --source-digest "$commit" \
    --deny-self-hosted-runners
done
node - "$digests" <<'JS'
const fs = require('node:fs');
const { BINARY_VERSION, TARGETS, checkDigests, sha256 } = require('./npm/scripts/install-binary.js');
const assets = Object.values(TARGETS).map((target) => `constellation-${target}`).sort();
const digests = {
  version: BINARY_VERSION,
  sha256: Object.fromEntries(assets.map((asset) => [asset, sha256(fs.readFileSync(`dist/${asset}`))])),
};
checkDigests(digests);
fs.writeFileSync(process.argv[2], `${JSON.stringify(digests, null, 2)}\n`);
JS
