# Constellation CLI

Install with `npm install --global @orbit-tools/constellation` and run
`constellation --help`. Requires Node.js 18 or later on macOS or glibc Linux
for x64 or arm64.

Installation downloads the matching native executable from the
[GitHub release](https://github.com/constellation-works/constellation-cli/releases)
and checks its SHA-256 sidecar. Both files come from GitHub. If install scripts
are disabled, the first invocation verifies and stores the executable in a
version- and platform-specific directory under `$XDG_CACHE_HOME/constellation`
(or `~/.cache/constellation` when `XDG_CACHE_HOME` is unset or relative).
The cache must be writable by the invoking user. To use a local build instead,
set `CONSTELLATION_BINARY` to its absolute path.
