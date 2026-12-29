---
type: policy
summary: How to report a security problem in constellation privately, what the report may cover, and the limits the tool knowingly has.
created_date: 2026-11-25
updated_date: 2026-12-27
---

# Security

## Reporting a problem

Report a vulnerability privately through GitHub's private vulnerability
reporting on this repository: the **Security** tab, then **Advisories**,
then **Report a vulnerability**. That button appears only once the owner
has enabled private reporting for the repository. If it is not there,
private reporting is not enabled yet, and no report can be filed; do not
open a public issue or pull request for it. Say what you ran, what
happened and what you expected; a report is answered in that form, and
the fix and any advisory are published once a release carries it.

## Scope

In scope: the code in this repository and what it builds.
That is the `constellation` binary and its crates, the files it keeps in its
data directory, and the MCP server it runs on stdin and stdout
(`constellation mcp`).

Out of scope, and reported where they live:

- the shared kit crates (`cw-*`), to `constellation-works/satellites`;
- third-party dependencies, to their own maintainers (`cargo deny` in CI
  checks the advisory database);
- the host itself: its accounts, its file permissions outside the data
  directory, and other programs running as the same user.

## Known limits

A change that knowingly leaves a limit lists it here in the same change.

- **One local user.** `constellation` acts with the authority of the user who
  runs it and trusts that user. It opens no network socket itself; a fetch or
  download runs `git` or `curl` as a child process. On Unix, its data
  directory is checked to be owner-only on every read and write; it is not
  built for a directory other users can write.
- **The npm wrapper launches the cached executable by path.** It checks
  ownership and Unix mode bits along the resolved path and verifies the
  executable against the package digest. The operating system reopens the
  path at launch. A process running as the same user or as root can replace
  the file between verification and launch. Use a local cache where access
  control lists do not grant additional write access to other users.
- **A signed release list is not tied to one version.** If the download is
  replaced with another signed Orbit release, the CLI notices only after
  running that program once for its version, and does not link it.
- **The trusted release keys are built in.** A withdrawn key is learned only by
  updating the CLI.
- **No encryption at rest.** The database and the audit log are plain
  files; anyone who can read the data directory can read them.
- **The MCP server trusts its client.** It serves whatever process launched
  it over stdio, with no authentication of its own, and every tool can do
  what the matching command can do, including the mutating ones. Give it
  only to a client you would let run the command line.
- **The audit log fails open after a command runs.** A mutating command whose
  start line cannot be written is refused before it runs; one whose outcome
  line cannot be appended still completes and prints a warning. The log
  records identifiers and error codes, never argument values.
