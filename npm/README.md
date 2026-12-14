# Constellation CLI

Install with `npm install --global @orbit-tools/constellation` and run
`constellation --help`. Requires Node.js 18 or later on macOS or glibc Linux
for x64 or arm64.

Installation downloads the matching native executable from the
[GitHub release](https://github.com/constellation-works/constellation-cli/releases)
and checks its SHA-256 sidecar. Both files come from GitHub. If install scripts
are disabled, the first invocation downloads the executable. To use a local
build instead, set `CONSTELLATION_BINARY` to its absolute path.
