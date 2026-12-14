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

The wrapper runs the native executable (and the lazy installer) in its own
process group. A `SIGINT`, `SIGTERM` or `SIGHUP` sent to the wrapper goes to
that whole group; anything still running after a 5 second grace period gets
`SIGKILL`. A signal that arrives before the supervisor reports it is ready is
held and sent as soon as it is ready, or after one grace period if readiness is
overdue. If the native executable did not exist yet when that overdue signal
went out, the signal is sent again once the supervisor reports ready, so the
native executable always receives a polite signal. The `SIGKILL` deadline runs
from the polite signal the native executable received, so it is never the first
one sent; a first signal therefore ends the invocation within one grace period
after the native executable is running, or at most three grace periods after the
signal when startup is overdue. A second signal sent to the wrapper skips the
wait and sends `SIGKILL` at once, still after any held polite signal (set `CONSTELLATION_WRAPPER_GRACE_MS` to a decimal integer number of
milliseconds from 0 through 2147483647; invalid or out-of-range values fall
back to 5000). That `SIGKILL` also ends processes the native executable
started in process groups of their own, found through their parents while it
still lives, so ending it early cannot leave them behind.
Processes left
behind by a finished invocation are killed before the wrapper exits. The group
is led by a small supervising Node process that stays unreaped until that sweep
is done, so the wrapper never signals a group whose leader it already reaped.
After the native executable has ended on cancellation, the wrapper keeps the
grace period for any other process still in the group, whatever descriptors it
holds, and looks for them in the process table (`/proc`, or `ps` where there
is none). It sweeps as soon as only the supervisor is left, and otherwise at
the end of the grace period. The wrapper exits with the native exit code, or by
the signal that ended it.
