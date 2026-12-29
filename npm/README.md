# Constellation CLI

`constellation` sets up a machine for Orbit, Canon, Scribe and Formation, and the
repositories your coding agents work in. It shows what is missing and which command
to run next.

```sh
npm install --global @orbit-tools/constellation
constellation init
constellation status
```

You need Node.js 18 or later, `git` and `curl`, on macOS or on Linux with glibc 2.35 or
later (Ubuntu 22.04 or newer), on x64 or arm64. The
[project page](https://github.com/constellation-works/constellation-cli) has the full
quick start.

To update, run `npm install --global @orbit-tools/constellation@latest`, then
`constellation init`, which refreshes the guide skill and the shell completions. The keys
that check a tool's signed release are part of the program, so an update is also how you get
a changed key. To remove the command, run `npm uninstall --global @orbit-tools/constellation`.
Your `~/.constellation` directory, with the tools installed there, stays until you delete it.

## How the install works

Installation downloads the matching native executable from the
[GitHub release](https://github.com/constellation-works/constellation-cli/releases)
and checks it against the SHA-256 for that executable in `release-digests.json`,
which ships inside this package. The digest never comes from the download, so
replacing a release asset, or its `.sha256` file, does not get other code
installed. A missing, malformed or mismatched digest stops the installation
before anything is written, and there is no option to skip the check. The
project's npm workflow writes the digests after it has verified each executable's
signed GitHub build provenance for the release tag, and the package is published
with them. What you trust is therefore this npm package, its publisher and the
workflow that wrote the digests. If install
scripts are disabled, the first invocation verifies and stores the executable in a
version- and platform-specific directory under `$XDG_CACHE_HOME/constellation`
(or `~/.cache/constellation` when `XDG_CACHE_HOME` is unset or relative).
The cache must be writable by the invoking user. That stored copy is checked
again before every run. The command refuses it, with a non-zero exit, when its
SHA-256 no longer matches the pin, or when the `constellation` directory in the
cache, a directory below it or the executable is a symbolic link, is not owned
by you, or is writable by your group or by others. The cache root, or a
directory along the way to it, may be a symbolic link. Before download,
directory creation, permission changes, or launch, the command walks the cache
root one component at a time from `/` through every directory and symbolic
link it traverses, including multi-hop link chains and their targets. Every
traversed directory must belong to you or root, and a directory writable by
your group or others also needs the sticky bit. Every traversed symbolic link
must belong to you or root and may not sit directly inside a directory writable
by your group or others (sticky or not); dangling symbolic links and link
chains exceeding 40 hops are refused. The stricter rules above still apply
inside `constellation`.

The wrapper leaves refused files in place. For a directory error, check the
named path or set `XDG_CACHE_HOME` to a safe absolute directory. For a digest
mismatch, remove the cached executable to download a fresh copy on the next
run. The download itself makes those
directories and the executable accessible to you alone. To use a local build
instead, set `CONSTELLATION_BINARY` to its absolute path.

## Signals and cancellation

The wrapper runs the native executable (and the lazy installer) in its own
process group. A `SIGINT`, `SIGTERM` or `SIGHUP` sent to the wrapper goes to
that whole group. On cancellation, the wrapper waits up to a 5 second grace
period before escalating to `SIGKILL` (set `CONSTELLATION_WRAPPER_GRACE_MS` to
a decimal integer number of milliseconds from 0 through 2147483647; invalid or
out-of-range values fall back to 5000). A signal that arrives before the
supervisor reports it is ready is held and sent as soon as it is ready, or
after one grace period if readiness is overdue. The `SIGKILL` deadline is one
grace period after the latest polite signal the wrapper sent to the group, so
on cancellation `SIGKILL` is never sent before a polite signal; a first signal
therefore ends the invocation within one grace period after the native
executable is running, or at most three grace periods after the signal when
startup is overdue. A second signal sent to the wrapper skips the wait and
escalates at once, still sending any held polite signal first.

When an overdue polite signal goes out, the wrapper reads the process table
first. If the table shows no live member of the group besides the supervisor,
the native executable did not exist yet. If the supervisor then reports ready
before the `SIGKILL` deadline, the signal is sent again and the deadline
restarts from that replay. If a member was already in the group, nothing is
replayed. If the table cannot be read, the wrapper cannot tell whether a native
executable exists, so it treats the group as occupied and does not replay. A
native executable that starts after an overdue signal in that case may never
receive a polite signal and is killed when the deadline passes. The wrapper
does not guarantee that a native executable starting late receives the polite
signal before `SIGKILL`.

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
