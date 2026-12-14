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
that whole group. On cancellation, the wrapper waits up to a 5 second grace
period before escalating to `SIGKILL` (set `CONSTELLATION_WRAPPER_GRACE_MS` to
a decimal integer number of milliseconds from 0 through 2147483647; invalid or
out-of-range values fall back to 5000). A signal that arrives before the
supervisor reports it is ready is held and sent as soon as it is ready, or
after one grace period if readiness is overdue. If the native executable did
not exist yet when that overdue signal went out, the signal is sent again once
the supervisor reports ready. The `SIGKILL` deadline runs from the polite
signal the native executable received, so it is never the first one sent; a
first signal therefore ends the invocation within one grace period after the
native executable is running, or at most three grace periods after the signal
when startup is overdue. A second signal sent to the wrapper skips the wait and
escalates at once, still sending any held polite signal first.

After the native executable ends on cancellation, the wrapper keeps the grace
period for any other process still in its group, whatever descriptors it
holds, and looks for them in the process table (`/proc`, or `ps` where there is
none). It sweeps as soon as only the supervisor is observed, or at the end of
the grace period. At a cancellation sweep, it tries to find descendants that
run in their own process groups and signal them first, then signals the native
job's group last while its supervisor is unreaped. This cleanup is best effort:
descendants can be missed if the process table cannot be read or their parent
links have already been lost, and a failed signal to a subordinate process or
group does not confirm that it exited. The wrapper exits with the native exit
code, or by the signal that ended it.
